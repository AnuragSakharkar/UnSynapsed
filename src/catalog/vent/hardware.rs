//! A fan authority is the mode and the requested speed, never the measured
//! RPM. Re-read after switching modes before issuing a speed command.
use super::super::fan_ports;
use super::*;

const CLASS: u8 = 13;
const CORE_FAN: u8 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reading {
    Pad {
        software: bool,
        mode: u8,
        step: u8,
    },
    Core {
        manual: bool,
        low: u16,
        high: u16,
        rpm: u16,
    },
    Pwm {
        port: u8,
        mode: u8,
        duty: u8,
    },
}
impl Reading {
    pub fn title(self) -> String {
        match self {
            Self::Pad { mode: 6, .. } => "Fan off".into(),
            Self::Pad { mode, step, .. } => {
                let name = ["Low", "Medium", "High", "Quiet", "Balanced", "Performance"]
                    .get(usize::from(mode))
                    .copied()
                    .unwrap_or("Unknown");
                if step == 0 {
                    name.into()
                } else {
                    format!("{name} · {} RPM", u16::from(step) * 50)
                }
            }
            Self::Core { manual, rpm, .. } => {
                format!("{} · {rpm} RPM", if manual { "Manual" } else { "Auto" })
            }
            Self::Pwm { mode, duty, .. } => format!(
                "{} · {duty}%",
                match mode {
                    4 => "Manual",
                    5 => "Quiet",
                    6 => "Normal",
                    7 => "Performance",
                    _ => "Unknown",
                }
            ),
        }
    }
    pub fn initial(self, pid: u16) -> Program {
        let mut plan = Program::default_for(pid);
        match self {
            Self::Pad { mode: 6, .. } => plan.mode = Mode::Off,
            Self::Pad {
                mode: mode @ 0..=2,
                step,
                ..
            } => {
                plan.fixed = mode;
                if step >= 10 {
                    plan.levels[usize::from(mode)] = u16::from(step) * 50;
                }
            }
            Self::Pad { mode, .. } => {
                plan.mode = Mode::Auto;
                plan.index = mode.saturating_sub(3).min(2);
            }
            Self::Pwm { mode: 4, duty, .. } => {
                plan.mode = Mode::Fixed;
                plan.levels[0] = u16::from(duty.max(20));
            }
            Self::Pwm { mode, .. } => plan.index = mode.saturating_sub(5).min(2),
            Self::Core { .. } => (),
        }
        plan
    }
    // The controller may freely change real-time speed in its own presets.
    pub fn same(self, other: Self) -> bool {
        match (self, other) {
            (
                Self::Pad {
                    mode: a @ 3..=6,
                    software: s,
                    ..
                },
                Self::Pad {
                    mode: b,
                    software: t,
                    ..
                },
            ) => a == b && s == t,
            (
                Self::Core {
                    manual: false,
                    low: a,
                    high: b,
                    ..
                },
                Self::Core {
                    manual: false,
                    low: c,
                    high: d,
                    ..
                },
            ) => a == c && b == d,
            (
                Self::Pwm {
                    mode: a @ 5..=7,
                    port: x,
                    ..
                },
                Self::Pwm {
                    mode: b, port: y, ..
                },
            ) => a == b && x == y,
            _ => self == other,
        }
    }
    pub fn confirmable(self) -> bool {
        match self {
            Self::Pad {
                mode: 0..=2, step, ..
            } => (10..=54).contains(&step),
            Self::Pwm { mode: 4, duty, .. } => duty >= 20,
            Self::Core {
                manual: true,
                low,
                high,
                rpm,
            } => (low..=high).contains(&rpm),
            _ => true,
        }
    }
    pub fn target(self, p: &Program, speed: Option<u16>) -> Result<Self> {
        Ok(match self {
            Self::Pad { .. } => match p.mode {
                Mode::Off => Self::Pad {
                    software: false,
                    mode: 6,
                    step: 0,
                },
                Mode::Auto => Self::Pad {
                    software: false,
                    mode: 3 + p.index,
                    step: 0,
                },
                Mode::Curve => Self::Pad {
                    software: true,
                    mode: p.fixed,
                    step: (speed.context("No curve target")? / 50) as u8,
                },
                Mode::Fixed => Self::Pad {
                    software: true,
                    mode: p.fixed,
                    step: (p.levels[p.fixed as usize] / 50) as u8,
                },
            },
            Self::Pwm { port, duty, .. } => {
                if p.mode == Mode::Auto {
                    Self::Pwm {
                        port,
                        mode: 5 + p.index,
                        duty,
                    }
                } else {
                    Self::Pwm {
                        port,
                        mode: 4,
                        duty: speed.unwrap_or(p.levels[0]) as u8,
                    }
                }
            }
            Self::Core { low, high, rpm, .. } => Self::Core {
                manual: p.mode == Mode::Curve,
                low,
                high,
                rpm: speed.map_or(rpm, |t| t.clamp(low, high)),
            },
        })
    }
}
fn mode(l: &mut Link, tx: u8, class: u8, id: u8) -> Result<u8> {
    let m = l.request(tx, CLASS, 0x82, 4, &[class, id])?;
    ensure!(
        m.len() == 4 && m[..2] == [class, id] && m[3] == 0,
        "Fan mode selector changed or is not supported"
    );
    Ok(m[2])
}

fn active(port: u8, available: &[u8]) -> Result<u8> {
    ensure!(
        ports(PWM).contains(&port) && available.get(usize::from(port - 1)) == Some(&1),
        "No supported PWM fan on port {port}"
    );
    Ok(port + 4)
}
pub(in crate::catalog) fn pwm(l: &mut Link, port: u8, list: &[u8]) -> Result<Reading> {
    ensure!(l.pid == PWM, "Wrong fan controller");
    let id = active(port, list)?;
    let m = mode(l, port, 1, id)?;
    ensure!((4..=7).contains(&m), "Unknown fan mode");
    let level = l.request(port, CLASS, 0x8d, 3, &[1, id])?;
    ensure!(
        level.len() == 3 && level[..2] == [1, id] && level[2] <= 100,
        "Invalid fan duty cycle"
    );
    Ok(Reading::Pwm {
        port,
        mode: m,
        duty: level[2],
    })
}
pub(in crate::catalog) fn read(l: &mut Link, port: u8) -> Result<Reading> {
    ensure!(ports(l.pid).contains(&port), "Unsupported fan channel");
    match l.pid {
        PAD => {
            // There is no selector to echo. Byte zero is the current
            // control owner and can change from firmware to software.
            let b = l.request(31, CLASS, 0x90, 3, &[])?;
            ensure!(
                b.len() == 3 && b[0] <= 1 && b[1] <= 6 && b[2] <= 54,
                "Unknown cooling pad mode"
            );
            Ok(Reading::Pad {
                software: b[0] == 1,
                mode: b[1],
                step: b[2],
            })
        }
        CORE => {
            let info = l.request(0, CLASS, 0x83, 12, &[CORE_FAN])?;
            ensure!(
                info.len() == 12 && info[0] == CORE_FAN,
                "Unknown chassis fan"
            );
            let low = u16::from(info[6]) * 100;
            let high = u16::from(info[10]) * 100;
            ensure!(
                low > 0 && low < high && low <= 3000 && high >= 1000,
                "Invalid enclosure speed limits"
            );
            let m = mode(l, 0, 0, CORE_FAN)?;
            let b = l.request(0, CLASS, 0x81, 6, &[0, CORE_FAN])?;
            ensure!(
                m <= 1 && b.len() == 6 && b[..2] == [0, CORE_FAN],
                "Invalid chassis fan state"
            );
            let rpm = u16::from_be_bytes([b[2], b[3]]);
            ensure!(rpm <= high, "Invalid chassis speed");
            Ok(Reading::Core {
                manual: m == 1,
                low,
                high,
                rpm,
            })
        }
        PWM => {
            let list = fan_ports(l)?;
            pwm(l, port, &list)
        }
        _ => bail!("Unknown controller"),
    }
}
pub(super) fn chassis(l: &mut Link) -> Result<u16> {
    ensure!(l.pid == CORE, "Wrong enclosure");
    let data = l.request(0, CLASS, 0x85, 80, &[])?;
    ensure!(
        data.len() >= 2
            && data[0] > 0
            && usize::from(data[0]) < data.len()
            && (1..=110).contains(&data[1]),
        "Chassis temperature unavailable"
    );
    Ok(u16::from(data[1]) * 10)
}

// Keep the last confirmed result and the exact pending change separately.
// A timeout may mean a write succeeded. Never reset a channel that is now
// in somebody else's mode or has moved to a different speed.
pub(super) struct Driver {
    pub port: u8,
    start: Reading,
    current: Reading,
    pending: Option<Reading>,
    changed: bool,
}
impl Driver {
    pub fn new(port: u8, start: Reading) -> Self {
        Self {
            port,
            start,
            current: start,
            pending: None,
            changed: false,
        }
    }
    pub fn check(&mut self, l: &mut Link) -> Result<()> {
        let v = read(l, self.port)?;
        ensure!(
            self.current.same(v),
            "Fan {} changed outside UnSynapsed. Refresh before continuing.",
            self.port
        );
        self.current = v;
        Ok(())
    }
    pub fn apply(&mut self, l: &mut Link, p: &Program, n: Option<u16>) -> Result<Reading> {
        let target = self.start.target(p, n)?;
        self.check(l)?;
        self.write(l, target)?;
        Ok(self.current)
    }
    fn write(&mut self, l: &mut Link, target: Reading) -> Result<()> {
        if self.current.same(target) {
            return Ok(());
        }
        match (self.current, target) {
            (
                Reading::Pad { .. },
                Reading::Pad {
                    software,
                    mode,
                    step,
                },
            ) if l.pid == PAD && mode <= 6 && step <= 54 => {
                ensure!(mode >= 3 || step >= 10, "Invalid cooling pad target");
                let payload = [software as u8, mode, if mode < 3 { step } else { 0 }];
                self.pending = Some(target);
                self.changed = true;
                l.request(31, CLASS, 0x10, 3, &payload)?;
            }
            (
                Reading::Core {
                    manual: was,
                    low,
                    high,
                    rpm: previous_rpm,
                },
                Reading::Core {
                    manual,
                    low: a,
                    high: b,
                    rpm,
                },
            ) if l.pid == CORE && low == a && high == b => {
                ensure!(
                    !manual || (low..=high).contains(&rpm),
                    "Chassis speed is outside the reported range"
                );
                if manual != was {
                    self.changed = true;
                    // A lost reply here cannot mean we already sent the speed.
                    self.pending = Some(Reading::Core {
                        manual,
                        low,
                        high,
                        rpm: previous_rpm,
                    });
                    l.request(0, CLASS, 2, 6, &[0, CORE_FAN, u8::from(manual)])?;
                    let v = read(l, self.port)?;
                    ensure!(
                        matches!(
                            v,
                            Reading::Core { manual: m, low: x, high: y, .. }
                                if m == manual && x == low && y == high
                        ),
                        "The enclosure did not confirm fan control"
                    );
                    self.current = v;
                    self.pending = None;
                }
                if manual && !self.current.same(target) {
                    self.changed = true;
                    self.pending = Some(target);
                    let [hi, lo] = rpm.to_be_bytes();
                    l.request(0, CLASS, 1, 6, &[0, CORE_FAN, hi, lo])?;
                }
            }
            (
                Reading::Pwm {
                    port: k,
                    mode: was,
                    duty: previous_duty,
                },
                Reading::Pwm { port, mode, duty },
            ) if l.pid == PWM && port == self.port && k == port => {
                let id = port + 4;
                ensure!(
                    (4..=7).contains(&mode) && (mode != 4 || (20..=100).contains(&duty)),
                    "Invalid fan target"
                );
                if mode != was {
                    self.changed = true;
                    self.pending = Some(Reading::Pwm {
                        port,
                        mode,
                        duty: previous_duty,
                    });
                    l.request(port, CLASS, 2, 4, &[1, id, mode, 0])?;
                    let v = read(l, port)?;
                    ensure!(
                        matches!(v, Reading::Pwm { mode: m, .. } if m == mode),
                        "The controller did not confirm mode on fan {port}"
                    );
                    self.current = v;
                    self.pending = None;
                }
                if mode == 4 && !self.current.same(target) {
                    self.changed = true;
                    self.pending = Some(target);
                    l.request(port, CLASS, 13, 3, &[1, id, duty])?;
                }
            }
            _ => bail!("Fan connection changed"),
        }
        let observed = read(l, self.port)?;
        ensure!(
            target.same(observed),
            "Fan {} did not confirm its setting",
            self.port
        );
        self.current = observed;
        self.pending = None;
        Ok(())
    }
    pub fn restore(&mut self, l: &mut Link) -> Result<()> {
        if !self.changed {
            return Ok(());
        }
        let observed = read(l, self.port)?;
        if !self.start.same(observed) {
            ensure!(
                self.current.same(observed)
                    || self.pending.is_some_and(|pending| pending.same(observed)),
                "Fan {} changed externally. Check its current mode.",
                self.port
            );
            self.current = observed;
            self.write(l, self.start)?;
        }
        self.changed = false;
        Ok(())
    }
}
