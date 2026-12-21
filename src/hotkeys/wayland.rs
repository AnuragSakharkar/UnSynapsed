//! Only approved macro accelerators are registered. Both input and output
//! belong to XDG desktop sessions. No raw keyboard, XWayland or screen access.
use super::*;
mod keymap;
use anyhow::{Context as _, Result, bail, ensure};
use futures_lite::{StreamExt, future};
use keymap::Keymap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, Ordering},
};
use zbus::{
    Connection, MatchRule, Message, MessageStream,
    message::Type,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

const SERVICE: &str = "org.freedesktop.portal.Desktop";
pub(crate) const NOTICE: &str = "On Wayland, approve the suggested function key and keyboard and pointer control. Playback follows focus, even if you switch windows. No screen sharing is needed.";
pub(crate) const PENDING: &str = "Waiting for Wayland shortcut and input approval.";
const ROOT: &str = "/org/freedesktop/portal/desktop";
const GLOBAL: &str = "org.freedesktop.portal.GlobalShortcuts";
const REMOTE: &str = "org.freedesktop.portal.RemoteDesktop";
const SESSION: &str = "org.freedesktop.portal.Session";
const REQUEST: &str = "org.freedesktop.portal.Request";
type Options<'a> = std::collections::HashMap<&'a str, Value<'a>>;
type Fields = std::collections::HashMap<String, OwnedValue>;
type Path = OwnedObjectPath;

pub(crate) fn session() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|s| s.eq_ignore_ascii_case("wayland"))
}

fn bit(c: Chord) -> u32 {
    match (c.mods, c.usage) {
        (0, 58..=68) => 1 << (c.usage - 58),
        (0, 104..=115) => 1 << (c.usage - 104 + 11),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn activation_is_edge_triggered_and_release_is_independent() {
        let state = State::default();
        for usage in (58..=68).chain(104..=115) {
            let key = Chord { usage, mods: 0 };
            assert!(state.update(key, true));
            assert!(!state.update(key, true));
            assert!(!state.update(Chord { mods: 1, ..key }, true));
        }
        assert_eq!(state.held.load(Ordering::SeqCst).count_ones(), 23);
        let key = Chord {
            usage: 104,
            mods: 0,
        };
        assert!(!state.update(key, false));
        assert_eq!(state.held.load(Ordering::SeqCst).count_ones(), 22);
        assert!(state.update(key, true));
    }
    #[test]
    fn require_the_approved_function_key_and_the_requested_id() {
        let keys = BTreeSet::from([Chord {
            usage: 104,
            mods: 0,
        }]);
        for (id, description, accepted) in [
            ("F13", "F13", true),
            ("F14", "F13", false),
            ("F13", "Ctrl+F13", false),
            ("F13", "", false),
        ] {
            let values = Fields::from([(
                "trigger_description".into(),
                Value::from(description).try_to_owned().unwrap(),
            )]);
            assert_eq!(
                matching(&Keymap::default(), &keys, vec![(id.into(), values)]) == keys,
                accepted
            );
        }
        assert!(matching(&Keymap::default(), &keys, vec![]).is_empty());
        assert!(matches_trigger("XF86Tools", "Tools"));
        assert!(matches_trigger("XF86Launch5", "Launch (5)"));
        assert!(!matches_trigger("XF86Tools", "Ctrl+Tools"));
    }
}

#[derive(Default)]
struct State {
    held: AtomicU32,
    closed: AtomicBool,
    status: Mutex<Option<Result<Access, String>>>,
}
impl State {
    fn update(&self, key: Chord, down: bool) -> bool {
        let mask = bit(key);
        if down {
            mask != 0 && self.held.fetch_or(mask, Ordering::SeqCst) & mask == 0
        } else {
            self.held.fetch_and(!mask, Ordering::SeqCst);
            false
        }
    }
}

pub(super) struct Listener {
    pub(super) keys: BTreeSet<Chord>,
    state: Arc<State>,
    _cancel: tokio::sync::oneshot::Sender<()>,
}
impl Listener {
    pub(super) fn start(keys: BTreeSet<Chord>, events: Events) -> Self {
        let (send, stop) = tokio::sync::oneshot::channel();
        let state = Arc::new(State::default());
        let listener = Self {
            keys: keys.clone(),
            state: state.clone(),
            _cancel: send,
        };
        let started = std::thread::Builder::new()
            .name("Wayland macro shortcuts".into())
            .spawn(move || {
                let result = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(anyhow::Error::from)
                    .and_then(|rt| {
                        rt.block_on(future::race(
                            async {
                                let _ = stop.await;
                                Ok(())
                            },
                            listen(&keys, &events, &state),
                        ))
                    });
                state.closed.store(true, Ordering::SeqCst);
                if let Err(e) = result {
                    *state.status.lock().unwrap() =
                        Some(Err(format!("Wayland macro access failed. {e:#}")));
                    events.ctx.request_repaint();
                }
            });
        if let Err(e) = started {
            *listener.state.status.lock().unwrap() = Some(Err(e.to_string()));
        }
        listener
    }
    pub(super) fn error(&self, chord: Chord) -> Option<String> {
        match &*self.state.status.lock().unwrap() {
            Some(Ok(a)) if a.bound.contains(&chord) && a.active() => None,
            Some(Ok(_)) => Some(format!(
                "Assign {} in the desktop shortcut prompt.",
                chord.label()
            )),
            Some(Err(e)) => Some(e.clone()),
            None => Some(PENDING.into()),
        }
    }
    pub(super) fn access(&self, chord: Chord) -> Option<Access> {
        let status = self.state.status.lock().ok()?;
        let access = status.as_ref()?.as_ref().ok()?;
        (access.active() && access.bound.contains(&chord)).then(|| access.clone())
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.state.closed.store(true, Ordering::SeqCst);
    }
}

#[derive(Clone)]
pub(crate) struct Access {
    state: std::sync::Weak<State>,
    bound: Arc<BTreeSet<Chord>>,
    bus: Connection,
    owner: String,
    remote: Path,
}
impl Access {
    pub fn active(&self) -> bool {
        self.state
            .upgrade()
            .is_some_and(|s| !s.closed.load(Ordering::SeqCst))
    }
    pub fn same(&self, other: &Self) -> bool {
        self.state.ptr_eq(&other.state)
    }
    pub fn pressed(&self, chord: Chord) -> bool {
        self.state
            .upgrade()
            .is_some_and(|s| s.held.load(Ordering::SeqCst) & bit(chord) != 0)
    }
    // Called on the playback worker, never on the UI or D-Bus thread.
    fn notify(&self, method: &str, body: &(Path, Options<'_>, i32, u32)) -> Result<()> {
        let bus = zbus::blocking::Connection::from(self.bus.clone());
        bus.call_method(Some(self.owner.as_str()), ROOT, Some(REMOTE), method, body)?;
        Ok(())
    }
    pub fn key(&self, code: u16, down: bool) -> Result<()> {
        self.notify(
            "NotifyKeyboardKeycode",
            &(
                self.remote.clone(),
                Options::new(),
                i32::from(code),
                u32::from(down),
            ),
        )
    }
    pub fn mouse(&self, id: u8, down: bool) -> Result<()> {
        let code = match id {
            1..=5 => 0x110 + i32::from(id - 1),
            9 | 10 | 104 | 105 => {
                if down {
                    let axis = u32::from(id >= 104);
                    let steps: i32 = if matches!(id, 9 | 104) { -1 } else { 1 };
                    let bus = zbus::blocking::Connection::from(self.bus.clone());
                    bus.call_method(
                        Some(self.owner.as_str()),
                        ROOT,
                        Some(REMOTE),
                        "NotifyPointerAxisDiscrete",
                        &(&self.remote, Options::new(), axis, steps),
                    )?;
                }
                return Ok(());
            }
            _ => bail!("Unsupported mouse button"),
        };
        self.notify(
            "NotifyPointerButton",
            &(self.remote.clone(), Options::new(), code, u32::from(down)),
        )
    }
}

struct Portal {
    bus: Connection,
    owner: String,
    stream: MessageStream,
}
impl Portal {
    async fn open() -> Result<Self> {
        ensure!(
            std::env::var("DBUS_SESSION_BUS_ADDRESS")
                .is_ok_and(|s| s.starts_with("unix:") && !s.contains(';')),
            "A local session bus is required."
        );
        let bus = zbus::connection::Builder::session()?
            .method_timeout(Duration::from_secs(3))
            .build()
            .await?;
        let version = bus
            .call_method(
                Some(SERVICE),
                ROOT,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(GLOBAL, "version"),
            )
            .await
            .context("This desktop needs the GlobalShortcuts portal")?;
        let owner = version
            .header()
            .sender()
            .context("Missing portal sender")?
            .to_string();
        // Subscribe before any requests. A portal can respond before the method returns.
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(owner.as_str())?
            .path_namespace(ROOT)?
            .build();
        let stream = MessageStream::for_match_rule(rule, &bus, Some(64)).await?;
        Ok(Self { bus, owner, stream })
    }
    async fn signal(&mut self) -> Result<Message> {
        loop {
            let msg = self
                .stream
                .next()
                .await
                .context("Desktop portal disconnected")??;
            let hdr = msg.header();
            if hdr.sender().is_some_and(|s| s.as_str() == self.owner) {
                return Ok(msg);
            }
        }
    }
    async fn response(&mut self, request: Path) -> Result<Fields> {
        loop {
            let msg = self.signal().await?;
            let hdr = msg.header();
            if hdr.interface().is_some_and(|v| v == SESSION)
                && hdr.member().is_some_and(|v| v == "Closed")
            {
                bail!("The desktop closed the session.");
            }
            if hdr.path().is_some_and(|p| p == &*request)
                && hdr.interface().is_some_and(|i| i == REQUEST)
                && hdr.member().is_some_and(|m| m == "Response")
            {
                let (result, values): (u32, Fields) = msg.body().deserialize()?;
                ensure!(result == 0, "Desktop permission denied or cancelled.");
                return Ok(values);
            }
        }
    }
    async fn request<B: serde::Serialize + zbus::zvariant::DynamicType>(
        &mut self,
        interface: &str,
        method: &str,
        args: &B,
    ) -> Result<Fields> {
        let reply = self
            .bus
            .call_method(
                Some(self.owner.as_str()),
                ROOT,
                Some(interface),
                method,
                args,
            )
            .await
            .with_context(|| format!("This desktop could not start {interface}.{method}"))?;
        let path = reply.body().deserialize::<Path>()?;
        tokio::time::timeout(Duration::from_secs(120), self.response(path)).await?
    }
    async fn create(&mut self, interface: &str, token: &str) -> Result<Path> {
        let options = Options::from([("session_handle_token", Value::from(token))]);
        let mut fields = self
            .request(interface, "CreateSession", &(options,))
            .await?;
        let value = fields
            .remove("session_handle")
            .context("Missing desktop session handle")?;
        let handle = match &*value {
            Value::Str(s) => s.to_string(),
            Value::ObjectPath(p) => p.to_string(),
            _ => bail!("Invalid desktop session handle"),
        };
        Ok(Path::try_from(handle)?)
    }
}

fn matches_trigger(symbol: &str, display: &str) -> bool {
    let short = symbol.strip_prefix("XF86").unwrap_or(symbol);
    display.eq_ignore_ascii_case(symbol)
        || display.eq_ignore_ascii_case(short)
        || short
            .strip_prefix("Launch")
            .is_some_and(|n| display == format!("Launch ({n})"))
}
fn matching(
    map: &Keymap,
    keys: &BTreeSet<Chord>,
    entries: Vec<(String, Fields)>,
) -> BTreeSet<Chord> {
    keys.iter()
        .copied()
        .filter(|c| {
            entries.iter().any(|(id, props)| {
                id == &c.label()
                    && props
                        .get("trigger_description")
                        .and_then(|v| <&str>::try_from(v).ok())
                        .is_some_and(|s| matches_trigger(&map.trigger(*c), s))
            })
        })
        .collect()
}

async fn listen(keys: &BTreeSet<Chord>, events: &Events, state: &Arc<State>) -> Result<()> {
    ensure!(
        keys.iter().all(|&k| bit(k) != 0),
        "Use unmodified function keys for Wayland macros."
    );
    let map = Keymap::current();
    let mut portal = Portal::open().await?;
    let session = portal.create(GLOBAL, "macros").await?;
    let labels = keys
        .iter()
        .map(|c| {
            (
                c.label(),
                format!("UnSynapsed macro · {}", c.label()),
                map.trigger(*c),
            )
        })
        .collect::<Vec<_>>();
    let shortcuts = labels
        .iter()
        .map(|(key, label, symbol)| {
            (
                key.as_str(),
                Options::from([
                    ("description", Value::from(label.as_str())),
                    ("preferred_trigger", Value::from(symbol.as_str())),
                ]),
            )
        })
        .collect::<Vec<_>>();
    let mut fields = portal
        .request(
            GLOBAL,
            "BindShortcuts",
            &(&session, shortcuts, "", Options::new()),
        )
        .await?;
    let list = fields
        .remove("shortcuts")
        .context("Missing approved shortcuts")?;
    let bound = matching(&map, keys, Vec::<(String, Fields)>::try_from(list)?);
    ensure!(
        !bound.is_empty(),
        "Approve the requested function keys unchanged in the desktop shortcut prompt."
    );
    let remote = portal.create(REMOTE, "playback").await?;
    // Keyboard and pointer only. Never request a screen stream or persistent token.
    let options = Options::from([("types", Value::from(3u32))]);
    portal
        .request(REMOTE, "SelectDevices", &(&remote, options))
        .await?;
    let fields = portal
        .request(REMOTE, "Start", &(&remote, "", Options::new()))
        .await?;
    let devices = fields
        .get("devices")
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or_default();
    ensure!(
        devices & 3 == 3,
        "Approve keyboard and pointer input for macro playback."
    );
    let access = Access {
        state: Arc::downgrade(state),
        bound: Arc::new(bound.clone()),
        bus: portal.bus.clone(),
        owner: portal.owner.clone(),
        remote: remote.clone(),
    };
    *state.status.lock().unwrap() = Some(Ok(access));
    events.ctx.request_repaint();
    loop {
        let msg = portal.signal().await?;
        let hdr = msg.header();
        let member = hdr.member().map(|m| m.as_str());
        if hdr.interface().is_some_and(|i| i == SESSION)
            && hdr.path().is_some_and(|p| p == &*session || p == &*remote)
            && member == Some("Closed")
        {
            bail!("Desktop access ended. Enable the shortcut again to reconnect.");
        }
        if hdr.interface().is_none_or(|i| i != GLOBAL) || hdr.path().is_none_or(|p| p != ROOT) {
            continue;
        }
        if member == Some("ShortcutsChanged") {
            let (path, list): (Path, Vec<(String, Fields)>) = msg.body().deserialize()?;
            ensure!(
                path != session || matching(&map, keys, list) == bound,
                "The desktop shortcuts changed. Review the function keys."
            );
        }
        if matches!(member, Some("Activated" | "Deactivated")) {
            let (path, id, _, _): (Path, String, u64, Fields) = msg.body().deserialize()?;
            if path == session
                && let Some(&key) = bound.iter().find(|k| k.label() == id)
                && state.update(key, member == Some("Activated"))
            {
                events.notify(key);
            }
        }
    }
}
