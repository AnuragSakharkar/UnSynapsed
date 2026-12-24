//! Wayland ScreenCast portal (`org.freedesktop.portal.ScreenCast`) session
//! handshake over `zbus`. Zero `unsafe`.

use anyhow::{Context as _, Result, bail, ensure};
use futures_lite::StreamExt;
use std::{
    collections::HashMap,
    os::fd::OwnedFd,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use zbus::{
    Connection, MatchRule, Message, MessageStream,
    message::Type,
    zvariant::{OwnedFd as ZbusOwnedFd, OwnedObjectPath, OwnedValue, Value},
};

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const ROOT: &str = "/org/freedesktop/portal/desktop";
const SCREENCAST: &str = "org.freedesktop.portal.ScreenCast";
const SESSION: &str = "org.freedesktop.portal.Session";
const REQUEST: &str = "org.freedesktop.portal.Request";
const DBUS: &str = "org.freedesktop.DBus";

type Options<'a> = HashMap<&'a str, Value<'a>>;
type Fields = HashMap<String, OwnedValue>;
type Path = OwnedObjectPath;

static TOKEN_COUNTER: AtomicU64 = AtomicU64::new(1);

fn next_token(kind: &str) -> String {
    let n = TOKEN_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("unsynapsed_sc_{kind}_{n}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamTarget {
    Serial(u64),
    NodeId(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartedSession {
    pub target: StreamTarget,
    pub restore_token: Option<String>,
}

pub fn select_sources_options<'a>(
    handle_token: &'a str,
    restore_token: Option<&'a str>,
) -> Options<'a> {
    let mut options = Options::from([
        ("handle_token", Value::from(handle_token)),
        ("types", Value::from(1u32)),
        ("multiple", Value::from(true)),
        ("cursor_mode", Value::from(1u32)),
        ("persist_mode", Value::from(2u32)),
    ]);
    if let Some(tok) = restore_token
        && !tok.is_empty()
    {
        options.insert("restore_token", Value::from(tok));
    }
    options
}

pub fn parse_start_response(portal_version: u32, fields: &mut Fields) -> Result<StartedSession> {
    let restore_token = fields.remove("restore_token").and_then(|v| {
        let s = match &*v {
            Value::Str(s) => s.to_string(),
            _ => return None,
        };
        (!s.is_empty()).then_some(s)
    });
    let streams_val = fields.remove("streams").context("No monitor connected")?;
    let streams = Vec::<(u32, Fields)>::try_from(streams_val).context("No monitor connected")?;
    ensure!(!streams.is_empty(), "No monitor connected");
    let (node_id, props) = &streams[0];
    let target = if portal_version >= 6
        && let Some(serial) = props.get("pipewire-serial").and_then(|v| {
            u64::try_from(v)
                .ok()
                .or_else(|| i64::try_from(v).ok().and_then(|n| u64::try_from(n).ok()))
        }) {
        StreamTarget::Serial(serial)
    } else {
        StreamTarget::NodeId(*node_id)
    };
    Ok(StartedSession {
        target,
        restore_token,
    })
}

fn owner_lost(msg: &Message, owner: &str) -> Result<bool> {
    if msg.header().sender().is_none_or(|s| s.as_str() != DBUS) {
        return Ok(false);
    }
    let body = msg.body();
    let (name, old, new): (&str, &str, &str) = body.deserialize()?;
    Ok(name == SERVICE && old == owner && new != owner)
}

pub(super) struct Portal {
    bus: Connection,
    owner: String,
    version: u32,
    owners: MessageStream,
    stream: MessageStream,
}

impl Portal {
    pub(super) async fn open() -> Result<Self> {
        ensure!(!crate::TEST_SUPPORT, "A local session bus is required.");
        ensure!(
            std::env::var("DBUS_SESSION_BUS_ADDRESS")
                .is_ok_and(|s| s.starts_with("unix:") && !s.contains(';')),
            "A local session bus is required."
        );
        let bus = zbus::connection::Builder::session()?
            .method_timeout(Duration::from_secs(3))
            .build()
            .await?;
        let changes = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(DBUS)?
            .interface(DBUS)?
            .path("/org/freedesktop/DBus")?
            .member("NameOwnerChanged")?
            .add_arg(SERVICE)?
            .build();
        let owners = MessageStream::for_match_rule(changes, &bus, Some(8)).await?;
        let version_reply = bus
            .call_method(
                Some(SERVICE),
                ROOT,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(SCREENCAST, "version"),
            )
            .await
            .context("This desktop needs the ScreenCast portal")?;
        let version_val: OwnedValue = version_reply
            .body()
            .deserialize()
            .context("This desktop needs the ScreenCast portal")?;
        let version =
            u32::try_from(&version_val).context("This desktop needs the ScreenCast portal")?;
        let owner = version_reply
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
        Ok(Self {
            bus,
            owner,
            version,
            owners,
            stream,
        })
    }

    async fn signal(&mut self) -> Result<Message> {
        loop {
            let msg = tokio::select! {
                biased;
                event = self.owners.next() => {
                    let change = event.context("Desktop portal disconnected")??;
                    if owner_lost(&change, &self.owner)? {
                        bail!("Desktop portal disconnected");
                    }
                    continue;
                }
                msg = self.stream.next() => msg.context("Desktop portal disconnected")??,
            };
            if msg
                .header()
                .sender()
                .is_some_and(|s| s.as_str() == self.owner)
            {
                return Ok(msg);
            }
        }
    }

    async fn response(&mut self, request: Path, session: Option<&Path>) -> Result<Fields> {
        loop {
            let msg = self.signal().await?;
            let hdr = msg.header();
            if hdr.interface().is_some_and(|v| v == SESSION)
                && hdr.member().is_some_and(|v| v == "Closed")
                && session.is_none_or(|s| hdr.path().is_some_and(|p| p == &**s))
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
        method: &str,
        args: &B,
        timeout: Duration,
        session: Option<&Path>,
    ) -> Result<Fields> {
        let reply = self
            .bus
            .call_method(
                Some(self.owner.as_str()),
                ROOT,
                Some(SCREENCAST),
                method,
                args,
            )
            .await
            .with_context(|| format!("This desktop could not start {SCREENCAST}.{method}"))?;
        let path = reply.body().deserialize::<Path>()?;
        tokio::time::timeout(timeout, self.response(path, session)).await?
    }

    pub(super) async fn start_session(
        &mut self,
        restore_token: Option<&str>,
        mut on_started: impl FnMut(&StartedSession),
    ) -> Result<(Path, StartedSession, OwnedFd)> {
        let create_tok = next_token("create");
        let session_tok = next_token("session");
        let create_opts = Options::from([
            ("handle_token", Value::from(create_tok.as_str())),
            ("session_handle_token", Value::from(session_tok.as_str())),
        ]);
        let mut created = self
            .request(
                "CreateSession",
                &(create_opts,),
                Duration::from_secs(15),
                None,
            )
            .await?;
        let handle_val = created
            .remove("session_handle")
            .context("Missing desktop session handle")?;
        let handle_str = match &*handle_val {
            Value::Str(s) => s.to_string(),
            Value::ObjectPath(p) => p.to_string(),
            _ => bail!("Invalid desktop session handle"),
        };
        let session = Path::try_from(handle_str).context("Invalid desktop session handle")?;

        let select_tok = next_token("select");
        let select_opts = select_sources_options(&select_tok, restore_token);
        self.request(
            "SelectSources",
            &(&session, select_opts),
            Duration::from_secs(15),
            Some(&session),
        )
        .await?;

        let start_tok = next_token("start");
        let start_opts = Options::from([("handle_token", Value::from(start_tok.as_str()))]);
        let mut started_fields = self
            .request(
                "Start",
                &(&session, "", start_opts),
                Duration::from_secs(120),
                Some(&session),
            )
            .await?;
        let started = parse_start_response(self.version, &mut started_fields)?;
        on_started(&started);

        let reply = self
            .bus
            .call_method(
                Some(self.owner.as_str()),
                ROOT,
                Some(SCREENCAST),
                "OpenPipeWireRemote",
                &(&session, Options::new()),
            )
            .await
            .context(
                "This desktop could not start org.freedesktop.portal.ScreenCast.OpenPipeWireRemote",
            )?;
        let pw_fd: ZbusOwnedFd = reply.body().deserialize()?;
        Ok((session, started, OwnedFd::from(pw_fd)))
    }

    pub(super) async fn wait_closed(&mut self, session: &Path) -> Result<()> {
        loop {
            let msg = self.signal().await?;
            let hdr = msg.header();
            if hdr.interface().is_some_and(|v| v == SESSION)
                && hdr.member().is_some_and(|v| v == "Closed")
                && hdr.path().is_some_and(|p| p == &**session)
            {
                bail!("The desktop closed the session.");
            }
        }
    }

    pub(super) async fn close_session(&self, session: &Path) {
        let _ = self
            .bus
            .call_method(
                Some(self.owner.as_str()),
                session.as_str(),
                Some(SESSION),
                "Close",
                &(),
            )
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_sources_options_enforce_monitor_hidden_cursor_and_optional_token() {
        for absent in [None, Some("")] {
            let opts = select_sources_options("tok_1", absent);
            assert_eq!(opts.get("handle_token"), Some(&Value::from("tok_1")));
            assert_eq!(opts.get("types"), Some(&Value::from(1u32)));
            assert_eq!(opts.get("multiple"), Some(&Value::from(true)));
            assert_eq!(opts.get("cursor_mode"), Some(&Value::from(1u32)));
            assert_eq!(opts.get("persist_mode"), Some(&Value::from(2u32)));
            assert!(!opts.contains_key("restore_token"));
        }

        let with_tok = select_sources_options("tok_2", Some("tok_abc"));
        assert_eq!(with_tok.get("restore_token"), Some(&Value::from("tok_abc")));
    }

    #[test]
    fn start_response_prefers_pipewire_serial_on_v6_and_rotates_token() -> Result<()> {
        let make_fields = |serial: Option<OwnedValue>, token: Option<&str>| -> Result<Fields> {
            let mut props = Fields::new();
            if let Some(s) = serial {
                props.insert("pipewire-serial".into(), s);
            }
            let streams = vec![(42u32, props)];
            let mut fields = Fields::new();
            fields.insert("streams".into(), Value::from(streams).try_to_owned()?);
            if let Some(t) = token {
                fields.insert("restore_token".into(), Value::from(t).try_to_owned()?);
            }
            Ok(fields)
        };

        // Portal v6 with u64 pipewire-serial prefers Serial and rotates token.
        let mut f6 = make_fields(Some(Value::from(98765u64).try_to_owned()?), Some("new_tok"))?;
        let s6 = parse_start_response(6, &mut f6)?;
        assert_eq!(s6.target, StreamTarget::Serial(98765));
        assert_eq!(s6.restore_token.as_deref(), Some("new_tok"));

        // Portal v6 also accepts non-negative i64 pipewire-serial.
        let mut f6_i64 = make_fields(Some(Value::from(12345i64).try_to_owned()?), Some(""))?;
        let s6_i64 = parse_start_response(6, &mut f6_i64)?;
        assert_eq!(s6_i64.target, StreamTarget::Serial(12345));
        assert_eq!(s6_i64.restore_token, None);

        // Portal v5 ignores pipewire-serial and falls back to NodeId.
        let mut f5 = make_fields(Some(Value::from(98765u64).try_to_owned()?), None)?;
        let s5 = parse_start_response(5, &mut f5)?;
        assert_eq!(s5.target, StreamTarget::NodeId(42));
        assert_eq!(s5.restore_token, None);

        // Portal v6 without pipewire-serial falls back to NodeId.
        let mut f6_none = make_fields(None, Some("tok2"))?;
        let s6_none = parse_start_response(6, &mut f6_none)?;
        assert_eq!(s6_none.target, StreamTarget::NodeId(42));
        assert_eq!(s6_none.restore_token.as_deref(), Some("tok2"));

        // Empty streams list returns Err.
        let mut empty = Fields::new();
        empty.insert(
            "streams".into(),
            Value::from(Vec::<(u32, Fields)>::new()).try_to_owned()?,
        );
        assert!(parse_start_response(6, &mut empty).is_err());
        Ok(())
    }
}
