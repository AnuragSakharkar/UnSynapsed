//! Read the requested settings before the worker can allocate macros, stop
//! lighting automation, or commit any part of a profile. Still recheck at SET.
use super::*;

/// A settings edit authorizes only the changed fields. A section or profile
/// apply authorizes every field in that section, as before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Fields {
    /// Route a deliberate wheel or button edit to its linked active slot.
    pub persistent: bool,
    pub dpi: bool,
    pub rate: bool,
    pub policy: bool,
    pub sleep: bool,
    pub low: bool,
    pub cap: bool,
    pub mode: bool,
    pub modes: bool,
    pub reel: bool,
    pub sensitivity: bool,
    pub accel: bool,
    pub speed: bool,
    pub zones: u32,
    pub dim: bool,
    pub baseline: Option<[(u8, Light); 4]>,
    pub native_dim: Option<(bool, usize)>,
}

impl Fields {
    fn for_area(area: Area) -> Self {
        let sensor = matches!(area, Area::Sensor | Area::All);
        let power = matches!(area, Area::Power | Area::All);
        let wheel = matches!(area, Area::Wheel | Area::All);
        Self {
            dpi: sensor,
            rate: sensor,
            policy: sensor,
            sleep: power,
            low: power,
            cap: power,
            mode: wheel,
            modes: wheel,
            reel: wheel,
            sensitivity: wheel,
            accel: wheel,
            speed: wheel,
            dim: matches!(area, Area::Lights | Area::All),
            ..Self::default()
        }
    }

    fn valid_edit(self, area: Area) -> bool {
        if area != Area::Lights && (self.zones != 0 || self.dim) {
            return false;
        }
        let sensor = self.dpi || self.rate || self.policy;
        let power = self.sleep || self.low || self.cap;
        let wheel =
            self.mode || self.modes || self.reel || self.sensitivity || self.accel || self.speed;
        match area {
            Area::Sensor => sensor && !power && !wheel,
            Area::Power => power && !sensor && !wheel,
            Area::Wheel => wheel && !sensor && !power,
            Area::Lights => !sensor && !power && !wheel,
            Area::Keys | Area::All => false,
        }
    }
}

pub(crate) struct ApplyCheck {
    pub(super) area: Area,
    pub(super) automatic: bool,
    pub(crate) fields: Fields,
    route: u16,
    pub(crate) slot: Option<u8>,
    pub(crate) polling: Option<Polling>,
    pub(super) tracking: Option<Tracking>,
}
impl ApplyCheck {
    pub(super) fn verify_slot(&self, l: &mut Link) -> Result<()> {
        if let Some(slot) = self.slot {
            ensure!(
                l.slot()? == slot,
                "Onboard profile changed. Refresh the mouse"
            );
        }
        Ok(())
    }
    pub(crate) fn verify(&self, l: &mut Link) -> Result<()> {
        ensure!(self.route == l.pid, "Device connection changed");
        l.verify()?;
        self.verify_slot(l)
    }
}
impl Link {
    pub(crate) fn prepare_apply(&mut self, area: Area, p: &Profile) -> Result<ApplyCheck> {
        self.prepare(area, p, Fields::for_area(area), None)
    }

    pub(crate) fn prepare_edit(
        &mut self,
        area: Area,
        p: &Profile,
        fields: Fields,
        pid: u16,
        slot: u8,
    ) -> Result<ApplyCheck> {
        ensure!(
            pid == self.pid,
            "Device connection changed. Refresh the mouse"
        );
        ensure!(
            (1..=5).contains(&slot),
            "Refresh the current onboard profile"
        );
        ensure!(fields.valid_edit(area), "Invalid settings edit");
        if area == Area::Lights {
            let mut available = 0u32;
            for &id in p.lights.keys() {
                ensure!(
                    id < 32 && (id == DOCK_ZONE) == (p.target == Target::Dock),
                    "Lighting target changed. Refresh the device"
                );
                available |= 1 << id;
            }
            ensure!(
                fields.zones & !available == 0 && (!fields.dim || p.target == Target::Mouse),
                "Lighting selection changed. Refresh the device"
            );
        }
        self.prepare(area, p, fields, Some(slot))
    }

    fn prepare(
        &mut self,
        area: Area,
        p: &Profile,
        fields: Fields,
        expected_slot: Option<u8>,
    ) -> Result<ApplyCheck> {
        let r = route(self.pid);
        ensure!(
            p.target == Target::Mouse
                || (p.target == Target::Dock
                    && area == Area::Lights
                    && r.paired().is_some()
                    && p.lights.keys().all(|&id| id == DOCK_ZONE)),
            "Wrong target for this profile"
        );
        p.validate(r)?;
        if matches!(area, Area::Keys | Area::All) {
            p.device_keys_ready()?;
        }
        self.verify()?;
        let mut check = ApplyCheck {
            area,
            automatic: expected_slot.is_some(),
            fields,
            route: self.pid,
            slot: expected_slot,
            polling: None,
            tracking: None,
        };
        if expected_slot.is_some() {
            check.verify_slot(self)?;
        } else if matches!(area, Area::All | Area::Lights | Area::Keys | Area::Sensor) {
            check.slot = Some(self.slot()?);
        }
        if fields.rate || fields.policy || (fields.cap || fields.low) && p.eco {
            if fields.rate || fields.policy {
                self.check_polling_link(if fields.policy && p.smart {
                    p.hz.max(p.game_hz)
                } else {
                    p.hz
                })?;
            }
            let rate = self.polling().context("Cannot verify polling")?;
            ensure!(
                check.slot.is_none_or(|slot| rate.matches_slot(slot)),
                "Polling profile changed. Refresh the mouse"
            );
            check.polling = Some(rate);
        }
        if matches!(area, Area::All | Area::Lights) {
            self.check_lights(p, &check)?;
        }
        if area == Area::All {
            if p.has_tracking {
                check.tracking = Some(
                    self.read_tracking()
                        .context("Cannot verify saved sensor calibration")?,
                );
            }
            self.read_stages(check.slot.context("Missing DPI profile")?)
                .context("Cannot read sensitivity stages")?;
            self.read_dpi()?;
            if r.model.wheel {
                for (command, limit) in [
                    (cmd::WHEEL_MODE, 2),
                    (cmd::WHEEL_STAGES, 7),
                    (cmd::WHEEL_SENSITIVITY, 4),
                    (cmd::SMART_REEL, 1),
                    (cmd::WHEEL_SPEED, 4),
                    (cmd::WHEEL_ACCELERATION, 1),
                ] {
                    let value = command
                        .byte(self, 2, &[0], 1)
                        .context("Cannot read wheel settings")?;
                    ensure!(value <= limit, "Unrecognized wheel setting");
                }
            }
            if r.model.wireless {
                let sleep = cmd::SLEEP.read(self, 2, &[])?;
                ensure!(
                    (60..=900).contains(&word(&sleep, 0)?),
                    "Unrecognized sleep interval"
                );
                self.threshold()?;
            }
        }
        check.verify_slot(self)?;
        Ok(check)
    }
}
