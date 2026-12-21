//! State for one auxiliary HID collection. KMDF serializes the short calls
//! under the collection's own lock. No allocation, waiting or file I/O.
use super::protocol::*;

// KeQueryInterruptTime uses 100 ns units. The app normally polls every 3 ms.
// Checking this on *each input*, not just on polling, covers stalled clients.
pub const LEASE: u64 = 10_000_000;

pub const PAD: [u16; 21] = [
    2, 3, 4, 5, 6, 0x0f, 0x10, 0x11, 0x12, 0x13, 0x3a, 0x1e, 0x1f, 0x20, 0x21, 0x2a, 0x2c, 0x2d,
    0x2e, 0x39, 0x38,
];
pub const ARROWS: [u16; 4] = [0x4b, 0x4d, 0x48, 0x50]; // Left, right, up, down.

/// Only accept complete, unversioned hardware IDs from the HID PDO's list.
/// A compatible class ID or a substring in a device path is insufficient.
pub fn identify(id: &[u16]) -> Option<Source> {
    fn matches_wide(wide: &[u16], ascii: &[u8]) -> bool {
        wide.len() == ascii.len()
            && wide
                .iter()
                .zip(ascii)
                .all(|(&w, &b)| w <= 0x7f && b.eq_ignore_ascii_case(&(w as u8)))
    }
    const PREFIX: &[u8] = br"HID\VID_1532&PID_";
    let (prefix, rest) = id.split_at_checked(PREFIX.len())?;
    if !matches_wide(prefix, PREFIX) {
        return None;
    }
    let (digits, rest) = rest.split_at_checked(4)?;
    let mut pid = 0u16;
    for &v in digits {
        let digit = match v {
            48..=57 => v - 48,
            65..=70 => v - 55,
            97..=102 => v - 87,
            _ => return None,
        };
        pid = (pid << 4) | digit;
    }
    let (marker, tail) = rest.split_at_checked(4)?;
    if !matches_wide(marker, b"&MI_") {
        return None;
    }
    let port = PORTS
        .iter()
        .position(|p| matches_wide(tail, p.as_bytes()))?;
    let source = Source::new(pid, port as u16);
    (source.allowed() != 0).then_some(source)
}

#[repr(C)]
pub struct State {
    deadline: u64,
    mask: u32,
    sequence: u32,
    count: u32,
    // A press delivered to Windows must also be released to Windows. A
    // replaced press must never turn into a stray modifier release.
    held: u32,
    replaced: u32,
    events: [Event; CAPACITY],
}

impl State {
    pub const IDLE: Self = Self {
        deadline: 0,
        mask: 0,
        sequence: 0,
        count: 0,
        held: 0,
        replaced: 0,
        events: Reply::EMPTY.events,
    };

    pub fn stop(&mut self) {
        self.deadline = 0;
        self.mask = 0;
        self.sequence = 0;
        self.count = 0;
        self.events = Reply::EMPTY.events;
    }

    fn expire(&mut self, now: u64) {
        if self.mask != 0 && now >= self.deadline {
            self.stop();
        }
    }

    pub fn exchange(
        &mut self,
        source: Source,
        request: Request,
        now: u64,
        reply: &mut Reply,
    ) -> bool {
        if request.version != VERSION || source != request.source || source.allowed() == 0 {
            return false;
        }
        self.expire(now);
        match request.action {
            PROBE if self.mask == 0 && request.mask == 0 && request.sequence == 0 => (),
            BEGIN
                if self.mask == 0
                    && request.sequence == 0
                    && source.accepts(request.mask)
                    && self.held & request.mask == 0 =>
            {
                self.mask = request.mask;
            }
            POLL if self.mask != 0
                && self.mask == request.mask
                && self.sequence == request.sequence => {}
            END if self.mask == request.mask && self.sequence == request.sequence => self.stop(),
            _ => return false,
        }
        if self.mask != 0 {
            self.deadline = now.saturating_add(LEASE);
            self.sequence = self.sequence.wrapping_add(1);
        }
        reply.version = VERSION;
        reply.source = source;
        reply.mask = self.mask;
        reply.sequence = self.sequence;
        reply.count = self.count;
        reply.reserved = 0;
        reply.events = self.events;
        if self.count != 0 {
            self.count = 0;
            self.events = Reply::EMPTY.events;
        }
        true
    }

    fn emit(&mut self, position: u32, value: u32, tick: u64) -> bool {
        let Some(slot) = self.events.get_mut(self.count as usize) else {
            // Never hide additional presses when the client has fallen behind.
            self.stop();
            return false;
        };
        *slot = Event {
            position,
            value,
            tick,
        };
        self.count += 1;
        true
    }

    fn edge(&mut self, position: u32, down: bool, now: u64) -> bool {
        self.expire(now);
        let bit = 1u32 << position;
        if !down {
            self.held &= !bit;
            if self.replaced & bit == 0 {
                return false;
            }
            self.replaced &= !bit;
            if self.mask & bit != 0 {
                self.emit(position, 0, now);
            }
            return true;
        }
        if self.held & bit != 0 {
            return self.replaced & bit != 0;
        }
        self.held |= bit;
        if self.mask & bit == 0 || !self.emit(position, 1, now) {
            return false;
        }
        self.replaced |= bit;
        true
    }

    /// The driver never attaches this branch to a normal typing keyboard.
    /// The two mice expose a number pad with at most 7 or 12 positions.
    pub fn button(&mut self, source: Source, make: u16, flags: u16, now: u64) -> bool {
        let position = match (source.pid(), source.port(), flags & !1) {
            (0x0050, 1 | 2, 0) if (2..=8).contains(&make) => Some(make - 2),
            (0x0053, 1 | 2, 0) if (2..=13).contains(&make) => Some(make - 2),
            (0x022b | 0x0244, 0 | 1, 0) => PAD.iter().position(|&b| b == make).map(|n| n as u16),
            (0x022b | 0x0244, 0 | 1, 2) => ARROWS
                .iter()
                .position(|&b| b == make)
                .map(|n| n as u16 + DIRECTIONS as u16),
            _ => None,
        };
        position.is_some_and(|p| self.edge(p as u32, flags & 1 == 0, now))
    }

    /// The wheel and middle switch can share one packet. Return only the
    /// flag bits that were consumed, leaving all other actions intact.
    pub fn mouse_flags(&mut self, source: Source, flags: u16, delta: i16, now: u64) -> u16 {
        const VERTICAL: u16 = 0x400;
        const HORIZONTAL: u16 = 0x800;
        let mut taken = 0;
        for edge in [0x10, 0x20] {
            if flags & edge != 0 && self.wheel(source, edge, 0, now) {
                taken |= edge;
            }
        }
        if flags & VERTICAL != 0 {
            if flags & HORIZONTAL != 0 || delta == 0 {
                // ButtonData has only one delta. Do not guess which axis.
                if self.mask & ROTATION != 0 {
                    self.stop();
                }
            } else if self.wheel(source, VERTICAL, delta, now) {
                taken |= VERTICAL;
            }
        }
        taken
    }

    pub fn wheel(&mut self, source: Source, flags: u16, delta: i16, now: u64) -> bool {
        let allowed = source.allowed();
        if allowed & ROTATION == 0 {
            return false;
        }
        self.expire(now);
        match flags {
            0x10 | 0x20 if allowed == KEYPAD_WHEEL && delta == 0 => {
                self.edge(CLICK, flags == 0x10, now)
            }
            0x400 if delta != 0 => {
                let position = if delta > 0 { UP } else { DOWN };
                if self.mask & (1 << position) == 0 {
                    return false;
                }
                let steps = (delta as i32).unsigned_abs();
                if !steps.is_multiple_of(120) || steps > MAX_STEPS as u32 * 120 {
                    self.stop();
                    return false;
                }
                self.emit(position, steps / 120, now)
            }
            _ => false,
        }
    }
}

#[cfg(test)]
#[path = "policy_tests.rs"]
mod tests;
