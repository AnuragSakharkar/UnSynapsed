//! Keep approval for each kind of shortcut distinct. In particular a
//! device action never authorizes sending input or launching a program.
use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Kind {
    Macro,
    Timeline { text: bool, pointer: bool },
    Media,
    Combined,
    Text,
    Mouse,
    Device,
    Launch,
    Record,
    Profile,
    Lighting,
}

pub(super) const KEYBOARD: u32 = 1;
pub(super) const POINTER: u32 = 2;

impl Kind {
    // XDG RemoteDesktop DeviceType bits. The grant is intersected again
    // with this exact action before a player can use it.
    pub(super) fn input(self) -> u32 {
        match self {
            Self::Media | Self::Text => KEYBOARD,
            Self::Mouse => POINTER,
            Self::Macro | Self::Timeline { .. } | Self::Combined => KEYBOARD | POINTER,
            _ => 0,
        }
    }
    pub(crate) fn remote(self) -> bool {
        self.input() != 0
    }

    pub(super) fn windowed(self) -> bool {
        self.remote() && self != Self::Media || self == Self::Record
    }

    pub(super) fn text(self) -> bool {
        matches!(self, Self::Text | Self::Timeline { text: true, .. })
    }
    pub(super) fn pointer(self) -> bool {
        matches!(self, Self::Timeline { pointer: true, .. })
    }

    pub fn accepts(self, key: Chord) -> bool {
        key.valid()
            && (!(self.remote() || self == Self::Record) || key.mods == 0)
            && (self != Self::Media || (58..=68).contains(&key.usage))
            && (self != Self::Mouse || (104..=115).contains(&key.usage))
    }

    pub(super) fn primary(self, key: Chord) -> Chord {
        if self == Self::Mouse {
            Chord { mods: 0, ..key }
        } else {
            key
        }
    }

    pub(super) fn id(self, key: Chord) -> String {
        let prefix = match self {
            Self::Macro => return key.label(),
            Self::Timeline {
                text: true,
                pointer: true,
            } => "macro_text_pointer",
            Self::Timeline { text: false, .. } => "macro_pointer",
            Self::Timeline { .. } => "macro_text",
            Self::Media => return format!("media_{}", key.usage),
            Self::Mouse => "mouse6",
            Self::Combined => "combined",
            Self::Text => "text",
            Self::Device => "device",
            Self::Launch => "launch",
            Self::Record => "record",
            Self::Profile => "profile",
            Self::Lighting => "lighting",
        };
        format!("{prefix}_{}_{}", key.mods, key.usage)
    }

    pub(super) fn description(self) -> &'static str {
        match self {
            Self::Macro => "macro",
            Self::Timeline {
                text: true,
                pointer: true,
            } => "macro with clipboard and pointer positions",
            Self::Timeline { text: false, .. } => "macro with pointer positions",
            Self::Timeline { .. } => "macro with clipboard",
            Self::Media => "multimedia key",
            Self::Mouse => "mouse button 6",
            Self::Combined => "key and mouse combination",
            Self::Text => "text shortcut",
            Self::Device => "device shortcut",
            Self::Launch => "launch shortcut",
            Self::Record => "record in game",
            Self::Profile => "profile shortcut",
            Self::Lighting => "lighting shortcut",
        }
    }
}

pub(super) fn expanded(keys: &Routes) -> Result<Routes> {
    let mut expanded = keys.clone();
    for (&key, &kind) in keys {
        if kind == Kind::Mouse {
            for mods in 1..16 {
                ensure!(
                    expanded.insert(Chord { mods, ..key }, kind).is_none(),
                    "Mouse Button 6 needs a free extended function key on Linux or macOS."
                );
            }
        }
    }
    Ok(expanded)
}

pub(super) fn require_all_modifiers(keys: &Routes, bound: &mut BTreeSet<Chord>) {
    for (&key, &kind) in keys {
        if kind == Kind::Mouse
            && key.mods == 0
            && !(0..16).all(|mods| bound.contains(&Chord { mods, ..key }))
        {
            bound.retain(|k| k.usage != key.usage);
        }
    }
}

impl State {
    pub(super) fn accepts_window(&self, original: Option<u64>, now: Option<u64>) -> bool {
        if now.is_some() || original.is_some() {
            self.window_seen.store(true, Ordering::Release);
        }
        // Never downgrade a lost native focus feed to cross-window input.
        match original {
            Some(_) => now == original,
            None => !self.window_seen.load(Ordering::Acquire),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_loss_is_not_a_portal_only_session() {
        let state = State::default();
        assert!(state.accepts_window(None, None));
        assert!(state.accepts_window(Some(4), Some(4)));
        assert!(!state.accepts_window(Some(4), Some(5)));
        assert!(!state.accepts_window(Some(4), None));
        assert!(!state.accepts_window(None, None));
        assert!(!state.accepts_window(None, Some(4)));
    }

    #[test]
    fn mouse_binding_needs_every_approved_modifier_and_cannot_consume_another_link() {
        let key = Chord {
            usage: 104,
            mods: 0,
        };
        let mut keys = Routes::from([(key, Kind::Mouse)]);
        let routes = expanded(&keys).unwrap();
        assert_eq!(routes.len(), 16);
        let ids: BTreeSet<_> = routes.iter().map(|(&key, k)| k.id(key)).collect();
        assert_eq!(ids.len(), 16);
        assert!(routes.iter().all(|(&other, k)| k.primary(other) == key));
        let mut bound = routes.keys().copied().collect();
        require_all_modifiers(&routes, &mut bound);
        assert_eq!(bound.len(), 16);
        let ctrl = Chord { mods: 1, ..key };
        bound.remove(&ctrl);
        require_all_modifiers(&routes, &mut bound);
        assert!(bound.is_empty());
        keys.insert(ctrl, Kind::Profile);
        assert!(expanded(&keys).is_err());
    }
}
