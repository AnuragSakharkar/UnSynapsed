//! Register only the user's explicit shortcuts with the desktop. A listener
//! receives shortcut IDs, never a stream of keystrokes or typed characters.
use crate::bindings::{ActionKind, Binding, key_name};
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::mpsc,
    time::{Duration, Instant},
};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
pub(crate) mod wayland;
#[cfg(target_os = "macos")]
use macos as platform;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct Chord {
    pub usage: u8,
    /// USB modifiers Ctrl, Shift, Alt, Super.
    pub mods: u8,
}
impl Chord {
    pub fn valid(self) -> bool {
        self.mods < 16
            && matches!(self.usage,4..=39|58..=68|104..=115)
            && (self.usage >= 58 || self.mods & 0b1101 != 0)
    }
    pub fn binding(self) -> Binding {
        Binding {
            kind: ActionKind::Shortcut,
            value: self.usage.into(),
            mods: self.mods,
            ..Default::default()
        }
    }
    pub fn label(self) -> String {
        let mut parts: Vec<_> = crate::bindings::MODS
            .iter()
            .take(4)
            .enumerate()
            .filter_map(|(i, &s)| (self.mods & (1 << i) != 0).then_some(s))
            .collect();
        parts.push(key_name(self.usage));
        parts.join(" + ")
    }
}

struct Events {
    ctx: Context,
    tx: mpsc::SyncSender<(Chord, Instant)>,
}
impl Events {
    fn notify(&self, key: Chord) {
        if self.tx.try_send((key, Instant::now())).is_ok() {
            self.ctx.request_repaint();
        }
    }
}
type Errors = BTreeMap<Chord, String>;

#[derive(Default)]
pub(crate) struct Registry {
    #[cfg(target_os = "linux")]
    portal: Option<wayland::Listener>,
    owner: Option<platform::Owner>,
    requested: BTreeSet<Chord>,
    input: Option<mpsc::Receiver<(Chord, Instant)>>,
    pub errors: Errors,
}
impl Registry {
    #[cfg(target_os = "linux")]
    pub fn prepare_portal(&mut self, ctx: &Context, keys: BTreeSet<Chord>) {
        if self.portal.as_ref().is_some_and(|p| p.keys == keys) {
            return;
        }
        self.portal = None;
        self.input = None;
        if !keys.is_empty() {
            let (tx, rx) = mpsc::sync_channel(16);
            self.portal = Some(wayland::Listener::start(
                keys,
                Events {
                    ctx: ctx.clone(),
                    tx,
                },
            ));
            self.input = Some(rx);
        }
    }
    #[cfg(target_os = "linux")]
    pub fn portal(&self, chord: Chord) -> Option<wayland::Access> {
        self.portal.as_ref()?.access(chord)
    }
    pub fn set(&mut self, ctx: &Context, keys: BTreeSet<Chord>) {
        #[cfg(target_os = "linux")]
        if wayland::session() {
            self.errors = keys
                .iter()
                .filter_map(|&c| {
                    if let Some(p) = &self.portal
                        && p.keys.contains(&c)
                    {
                        return p.error(c).map(|e| (c, e));
                    }
                    Some((
                        c,
                        "Only reviewed macro shortcuts can run on Wayland.".to_owned(),
                    ))
                })
                .collect();
            self.requested = keys;
            return;
        }
        if self.requested == keys {
            return;
        }
        self.owner = None;
        self.input = None;
        self.errors.clear();
        self.requested = keys;
        if self.requested.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::sync_channel(16);
        let keys = self
            .requested
            .iter()
            .copied()
            .filter(|&c| c.valid())
            .collect::<Vec<_>>();
        match platform::Owner::new(
            keys,
            Events {
                ctx: ctx.clone(),
                tx,
            },
        ) {
            Ok((owner, errors)) => {
                self.owner = Some(owner);
                self.errors = errors;
                self.input = Some(rx);
            }
            Err(e) => {
                self.errors = self.requested.iter().map(|k| (*k, e.to_string())).collect();
            }
        }
    }
    pub fn poll(&mut self) -> Option<Chord> {
        // Key-repeat suppression belongs to the desktop listener, where
        // releases and repeats can be distinguished. Never replay a backlog
        // into a new foreground application after a suspended UI.
        let rx = self.input.as_ref()?;
        while let Ok((key, at)) = rx.try_recv() {
            if at.elapsed() < Duration::from_millis(250) {
                return Some(key);
            }
        }
        None
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_taps_survive_but_old_notifications_expire() {
        let (tx, rx) = mpsc::sync_channel(4);
        let mut registry = Registry {
            input: Some(rx),
            ..Default::default()
        };
        let key = Chord { usage: 62, mods: 0 };
        for t in [
            Instant::now() - Duration::from_secs(1),
            Instant::now(),
            Instant::now(),
        ] {
            tx.send((key, t)).unwrap();
        }
        assert_eq!(registry.poll(), Some(key));
        assert_eq!(registry.poll(), Some(key));
        assert_eq!(registry.poll(), None);
    }
    #[test]
    fn printable_keys_need_a_modifier_and_debugger_key_is_reserved() {
        for (usage, mods, allowed) in [
            (4, 0, false),
            (4, 2, false),
            (30, 4, true),
            (69, 1, false),
            (104, 0, true),
            (104, 16, false),
        ] {
            assert_eq!(Chord { usage, mods }.valid(), allowed);
        }
        let key = Chord {
            usage: 104,
            mods: 3,
        };
        assert_eq!(key.label(), "Ctrl + Shift + F13");
        assert_eq!(&key.binding().encode().unwrap()[..4], &[2, 2, 3, 104]);
    }
}
