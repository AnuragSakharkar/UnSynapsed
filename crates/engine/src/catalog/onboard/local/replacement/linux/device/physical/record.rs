//! One explicitly armed game take on native Wayland. Do not grab inputs,
//! resolve typed characters or consume a keyboard event stream. Sample
//! only the selected keys and mouse buttons, with optional wheel detents.
//! https://docs.kernel.org/input/event-codes.html#ev-rel
use super::*;
use crate::{catalog::PRODUCTS, controls::State, foreground::Target};

const MASK: libc::Ioctl = libc::_IOW::<libc::input_mask>(E, 0x93);
const BUTTONS: [u16; 5] = [0x110, 0x111, MIDDLE, 0x113, 0x114];
const ESC: u16 = 1;
const NO_MATCH: &str = "Linux did not expose all selected controls on this device.";
const AMBIGUOUS: &str = "More than one Linux input interface matches this control.";

#[derive(Debug, Clone, Copy, Default)]
pub struct Sources {
    pub keys: Option<units::Unit>,
    pub mouse: Option<units::Unit>,
}
impl Sources {
    pub fn eligible(unit: units::Unit, mouse: bool) -> bool {
        !unit.bluetooth
            && PRODUCTS.get(&unit.pid).is_some_and(|p| {
                !p.bluetooth
                    && if mouse {
                        p.family == "Mouse"
                    } else {
                        matches!(p.family, "Keyboard" | "Keypad" | "Laptop")
                    }
            })
    }
    pub fn validate(self, keys: &[u8], wheel: bool) -> Result<()> {
        ensure!(
            keys.len() <= 16
                && keys
                    .iter()
                    .all(|k| *k != 41 && crate::keycodes::code(*k).is_some())
                && (keys.is_empty() || self.keys.is_some_and(|u| Self::eligible(u, false))),
            "Select a USB keyboard for the chosen keys."
        );
        ensure!(
            (!wheel && self.mouse.is_none()) || self.mouse.is_some_and(|u| Self::eligible(u, true)),
            "Select a USB mouse for recording."
        );
        ensure!(
            !keys.is_empty() || self.mouse.is_some(),
            "Select controls to record."
        );
        Ok(())
    }
}

#[derive(Debug, Default)]
struct Channel {
    // evdev keycode to the corresponding bit in the approved list.
    codes: Vec<(u16, u16)>,
    mouse: bool,
    wheel: u32,
}
impl Channel {
    fn sample(&self, pressed: impl Fn(u16) -> bool) -> State {
        let mut state = State::default();
        if self.mouse {
            for (i, code) in BUTTONS.into_iter().enumerate() {
                if pressed(code) {
                    state.buttons |= 1 << i;
                }
            }
        } else {
            state.cancel = pressed(ESC);
            for &(key, bit) in &self.codes {
                if pressed(key) {
                    state.keys |= bit;
                }
            }
        }
        state
    }

    fn open(file: File, channel: Self) -> Result<Input> {
        let fd = file.as_raw_fd();
        let set = |kind, bits: u32| {
            let mask = libc::input_mask {
                type_: kind,
                codes_size: size_of_val(&bits) as u32,
                codes_ptr: std::ptr::addr_of!(bits) as u64,
            };
            // SAFETY: EVIOCSMASK copies this live u32. Type 0 is the event
            // class filter for this descriptor only, independent of EVIOCGKEY.
            check(unsafe { libc::ioctl(fd, MASK, &mask) })
        };
        set(0, 0)?;
        if channel.wheel != 0 {
            set(u32::from(REL), channel.wheel)?;
            // Discard events queued before the mask took effect.
            read_events(fd, |_| Ok(()))?;
            set(0, 1 << REL)?;
        }
        Ok(Input { file, channel })
    }
}

fn wheel_mask(relative: &[u16]) -> u32 {
    let preferred = |lo, hi| {
        if relative.contains(&hi) {
            1 << hi
        } else if relative.contains(&lo) {
            1 << lo
        } else {
            0
        }
    };
    preferred(WHEEL, WHEEL_HI) | preferred(HWHEEL, HWHEEL_HI)
}

#[derive(Debug)]
struct Input {
    file: File,
    channel: Channel,
}

impl Input {
    fn sample(&self, turns: &mut impl FnMut(bool, i64, i64)) -> Result<State> {
        let fd = self.file.as_raw_fd();
        let mut bits: Bits = [0; size_of::<Bits>()];
        // SAFETY: EVIOCGKEY fills our fixed-size bitmap. Project it immediately.
        check(unsafe { libc::ioctl(fd, STATE, bits.as_mut_ptr()) })?;
        let state = self
            .channel
            .sample(|k| bits[usize::from(k) / 8] & (1 << (k % 8)) != 0);
        if self.channel.wheel != 0 {
            read_events(fd, |e| {
                ensure!(
                    (e.type_, e.code) != (0, 3),
                    "Too many wheel turns to record reliably. Try a slower take."
                );
                if e.type_ == REL && e.code < 32 && self.channel.wheel & (1 << e.code) != 0 {
                    turns(
                        matches!(e.code, HWHEEL | HWHEEL_HI),
                        i64::from(e.value),
                        if matches!(e.code, WHEEL_HI | HWHEEL_HI) {
                            120
                        } else {
                            1
                        },
                    );
                }
                Ok(())
            })?;
        }
        Ok(state)
    }
}

#[derive(Debug)]
pub struct Sampler {
    window: Target,
    keyboard: Option<Input>,
    mouse: Option<Input>,
}

fn unique(mut candidates: impl Iterator<Item = (File, Caps, bool)>) -> Result<(File, Caps)> {
    let (file, caps, _) = candidates.next().context(NO_MATCH)?;
    ensure!(candidates.next().is_none(), AMBIGUOUS);
    Ok((file, caps))
}

impl Sampler {
    pub fn open(window: &Target, selection: Sources, keys: &[u8], wheel: bool) -> Result<Self> {
        selection.validate(keys, wheel)?;
        ensure!(
            crate::foreground::LINUX_SESSION.wayland && window.focused(),
            "The game window changed."
        );
        let keyboard = if let Some(unit) = selection.keys.filter(|_| !keys.is_empty()) {
            let codes = keys
                .iter()
                .enumerate()
                .map(|(i, &k)| Ok((crate::keycodes::code(k).context(NO_MATCH)?, 1u16 << i)))
                .collect::<Result<Vec<_>>>()?;
            let files = selection::matching(unit, |mask, _| {
                codes.iter().all(|&(k, _)| advertised(mask, k))
            })?;
            let (file, _) = unique(
                files
                    .into_iter()
                    .filter(|(_, c, _)| codes.iter().all(|&(k, _)| c.key.contains(&k))),
            )?;
            Some(Channel::open(
                file,
                Channel {
                    codes,
                    ..Default::default()
                },
            )?)
        } else {
            None
        };
        let mouse = if let Some(unit) = selection.mouse {
            let files = selection::matching(unit, |key, rel| {
                advertised(key, BUTTONS[0]) && advertised(rel, 0) && advertised(rel, 1)
            })?;
            let (file, caps) = unique(files.into_iter().filter(|(_, c, _)| {
                c.key.contains(&BUTTONS[0]) && c.rel.contains(&0) && c.rel.contains(&1)
            }))?;
            let mask = if wheel { wheel_mask(&caps.rel) } else { 0 };
            ensure!(!wheel || mask != 0, NO_MATCH);
            Some(Channel::open(
                file,
                Channel {
                    mouse: true,
                    wheel: mask,
                    ..Default::default()
                },
            )?)
        } else {
            None
        };
        ensure!(window.focused(), "The game window changed.");
        Ok(Self {
            window: window.clone(),
            keyboard,
            mouse,
        })
    }

    pub fn sample(&self, mut turns: impl FnMut(bool, i64, i64)) -> Result<State> {
        ensure!(self.window.focused(), "The game window changed.");
        let mut state = State::default();
        if let Some(input) = &self.keyboard {
            state = input.sample(&mut turns)?;
        }
        if let Some(input) = &self.mouse {
            state.buttons = input.sample(&mut turns)?.buttons;
        }
        ensure!(self.window.focused(), "The game window changed.");
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_selected_switches_and_requested_wheel_axes_reach_the_take() {
        let channel = Channel {
            codes: vec![(30, 1), (56, 2), (27, 0x8000)],
            ..Default::default()
        };
        let s = channel.sample(|k| [1, 56, 27, 0x111, 34].contains(&k));
        assert!(s.cancel);
        assert_eq!((s.keys, s.buttons), (0x8002, 0));
        let channel = Channel {
            mouse: true,
            ..Default::default()
        };
        let s = channel.sample(|k| [1, 56, 27, 0x111, 0x114].contains(&k));
        assert!(!s.cancel);
        assert_eq!((s.keys, s.buttons), (0, 0x12));
        assert_eq!(wheel_mask(&[0, 1]), 0);
        assert_eq!(
            wheel_mask(&[0, 1, WHEEL, WHEEL_HI, HWHEEL]),
            (1 << WHEEL_HI) | (1 << HWHEEL)
        );
    }

    #[test]
    fn game_sources_require_an_explicit_matching_usb_device() {
        let keyboard = units::Unit::new(0x0228, b"board", 1);
        let mouse = units::Unit::new(0x00a7, b"mouse", 1);
        let keys = [26];
        let mut s = Sources::default();
        assert!(s.validate(&keys, false).is_err());
        s.keys = Some(keyboard);
        s.validate(&keys, false).unwrap();
        assert!(s.validate(&keys, true).is_err());
        s.mouse = Some(keyboard);
        assert!(s.validate(&[], false).is_err());
        s.mouse = Some(mouse);
        s.validate(&[], true).unwrap();
        s.validate(&keys, true).unwrap();
        assert!(s.validate(&[41], false).is_err());
        assert!(s.validate(&[3; 17], false).is_err());
        s.keys = Some(units::Unit::paired(keyboard.pid, b"bt"));
        assert!(s.validate(&keys, false).is_err());
    }
}
