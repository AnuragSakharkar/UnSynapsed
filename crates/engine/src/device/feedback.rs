//! A dedicated edit's own final readings, before any display overrides.
//! Keep drafts, names, button reports and application lists out of receipts.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveResult {
    Matched,
    Stored(u8),
    Live,
    AppRule,
    AppOnly,
    Unconfirmed,
    Different(Difference),
}

impl SaveResult {
    /// A host-only preference can legitimately require no transfer. Keep
    /// that distinct from missing readback or a reported discrepancy.
    pub fn failed(self) -> bool {
        matches!(self, Self::Unconfirmed | Self::Different(_))
    }

    pub fn message(self) -> Option<&'static str> {
        use SaveResult::*;
        match self {
            Different(_) => Some("The device reported a different value."),
            Unconfirmed => {
                Some("Could not confirm the change. Check the device before trying again.")
            }
            AppRule => Some("Active while UnSynapsed is running."),
            AppOnly => Some("No device write needed."),
            _ => None,
        }
    }

    pub fn verified(self) -> bool {
        matches!(
            self,
            Self::Matched | Self::Stored(_) | Self::Live | Self::AppRule
        )
    }
}

/// Requested, reported. Brightness and threshold are percentages, sleep is
/// in seconds. Only pair a live rate with a reading from the same refresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Difference {
    Brightness(u8, u8),
    Threshold(u8, u8),
    Sleep(u16, u16),
    Dpi([u16; 2], [u16; 2]),
    Polling {
        requested: u16,
        live: u16,
        stored: Option<(u8, u16)>,
    },
    Other,
}

impl Difference {
    pub fn stages(want: &Profile, active: usize, actual: &[[u16; 2]]) -> Option<Self> {
        if let Some((&expected, &reported)) = want.stages.iter().zip(actual).find(|(a, b)| a != b) {
            return Some(Self::Dpi(expected, reported));
        }
        (want.active != active || want.stages.len() != actual.len()).then_some(Self::Other)
    }

    pub fn light(want: Light, have: Light) -> Option<Self> {
        if want.brightness() != have.brightness() {
            Some(Self::Brightness(want.brightness(), have.brightness()))
        } else {
            (!want.matches_effect(&have)).then_some(Self::Other)
        }
    }
}

/// Ephemeral expectations that cannot be reconstructed from the draft.
/// In particular, "saved setting" is resolved to an actual report only
/// during the transfer. Never return these bytes in a receipt.
#[derive(Default)]
pub struct Applied {
    pub(super) native_dim: bool,
    keys: Vec<(u16, [u8; 7])>,
}

impl Applied {
    pub(super) fn live_keys(&mut self, plan: &[KeyChange]) {
        self.keys
            .extend(plan.iter().map(|&(k, _, next)| (k, key_action(next))));
    }

    pub fn native_dim(&self) -> bool {
        self.native_dim
    }

    pub fn check_keys(&self, s: &Snapshot) -> SaveResult {
        let mut result = SaveResult::AppOnly;
        for &(key, want) in &self.keys {
            match s.bindings.get(&key) {
                None => result = SaveResult::Unconfirmed,
                Some(&have) if key_action(have) != want => {
                    return SaveResult::Different(Difference::Other);
                }
                Some(_) if result == SaveResult::AppOnly => result = SaveResult::Live,
                _ => {}
            }
        }
        result
    }
}

/// Exact mismatch after the last permitted verification read. Retain the
/// existing diagnostic, including its context, without parsing that text.
#[derive(Debug)]
pub struct Mismatch {
    pub difference: Difference,
    message: String,
}

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Mismatch {}

impl Link {
    pub(super) fn confirm_setting(
        &mut self,
        name: &str,
        mut compare: impl FnMut(&mut Link) -> Result<Option<Difference>>,
    ) -> Result<()> {
        let mut last = None;
        self.confirm(
            |l| {
                // A later read failure must supersede an earlier stale value.
                last = None;
                last = compare(l)?;
                Ok(last.is_none())
            },
            name,
        )
        .map_err(|error| match last {
            Some(difference) => anyhow::Error::new(Mismatch {
                difference,
                message: error.to_string(),
            }),
            None => error,
        })
    }
}
