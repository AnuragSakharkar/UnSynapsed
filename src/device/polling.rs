//! Receiver polling uses the live selector on the dock. Direct connections
//! store a rate per onboard profile, even when two profiles have the same Hz.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Polling {
    route: u16,
    selector: u8,
    pub hz: u16,
}

impl Polling {
    pub(crate) fn from_snapshot(pid: u16, s: &Snapshot) -> Option<Self> {
        let selector = if route(pid).paired().is_some() {
            0
        } else if (1..=5).contains(&s.slot) {
            s.slot
        } else {
            return None;
        };
        Some(Self {
            route: pid,
            selector,
            hz: s.hz?,
        })
    }

    pub(super) fn matches_slot(self, slot: u8) -> bool {
        self.selector == 0 || self.selector == slot
    }
}

impl Link {
    pub(crate) fn polling(&mut self) -> Result<Polling> {
        let r = route(self.pid);
        let (selector, base, divisor) = if r.paired().is_some() {
            (0, 8000, cmd::DOCK_POLL_RATE.byte(self, 2, &[0], 1)?)
        } else {
            let slot = self.slot()?;
            let reply = cmd::POLL_RATE.read(self, 2, &[slot])?;
            let [echo, divisor] = reply[..] else {
                bail!("Malformed polling reply")
            };
            ensure!(
                echo == slot && self.slot()? == slot,
                "Polling profile changed"
            );
            (slot, 1000, divisor)
        };
        ensure!(divisor.is_power_of_two(), "Invalid polling code");
        let hz = base / u16::from(divisor);
        ensure!(r.rates.contains(&hz), "Unexpected rate {hz}");
        Ok(Polling {
            route: self.pid,
            selector,
            hz,
        })
    }

    pub(crate) fn set_rate(&mut self, before: Polling, hz: u16) -> Result<Polling> {
        ensure!(self.pid == before.route, "Device connection changed");
        ensure!(
            route(self.pid).rates.contains(&hz),
            "Rate unsupported on this receiver"
        );
        self.verify()?;
        ensure!(
            self.polling()? == before,
            "Polling rate or onboard profile changed. Refresh the mouse"
        );
        if before.hz == hz {
            return Ok(before);
        }
        // Do not select a new write destination if the user cycles profiles.
        if before.selector == 0 {
            self.check_polling_link(hz)?;
            cmd::DOCK_POLL_RATE.write(self, 2, &[0, (8000 / hz) as u8])?
        } else {
            cmd::POLL_RATE.write(self, 2, &[before.selector, (1000 / hz) as u8])?
        }
        let expected = Polling { hz, ..before };
        self.confirm(|l| Ok(l.polling()? == expected), "polling rate")?;
        Ok(expected)
    }
}
