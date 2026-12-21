//! Freyja USB receiver only. Synapse product 3909 middleware
//! main.8fa89726bde463da34f0.js, module 69427 (zone previews) and
//! setInterhapticsStreamFrame. The frame length overrides the command's
//! default. Each preview ends by itself. Never switch modes or write gain.
use super::{Link, PRODUCTS, Value, accessory, levels::surround::spectrum::Meter};
use anyhow::{Result, ensure};
use std::{
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

pub const PID: u16 = 0x0f45;
const SAMPLE: Duration = Duration::from_millis(40);
const GAP: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Zone {
    UpperBack,
    LowerBack,
    LeftLeg,
    RightLeg,
}
impl Zone {
    pub const ALL: [Self; 4] = [
        Self::UpperBack,
        Self::LowerBack,
        Self::LeftLeg,
        Self::RightLeg,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::UpperBack => "Upper back",
            Self::LowerBack => "Lower back",
            Self::LeftLeg => "Left leg",
            Self::RightLeg => "Right leg",
        }
    }

    // The four Synapse preview frames share a zero tail.
    // Keep them fixed. In particular, these are not raw PCM samples.
    pub(crate) fn frame(self) -> [u8; 51] {
        let mut frame = [0; 51];
        frame[..24].copy_from_slice(match self {
            Self::UpperBack => &[
                1, 61, 255, 255, 255, 207, 255, 255, 254, 64, 0, 0, 2, 0, 0, 0, 16, 0, 0, 0, 128,
                0, 0, 0,
            ],
            Self::LowerBack => &[
                1, 61, 0, 0, 0, 8, 0, 0, 0, 127, 255, 255, 243, 255, 255, 255, 144, 0, 0, 0, 128,
                0, 0, 0,
            ],
            Self::LeftLeg => &[
                1, 61, 0, 0, 0, 8, 0, 0, 0, 64, 0, 0, 2, 0, 0, 0, 16, 0, 0, 0, 255, 255, 255, 28,
            ],
            Self::RightLeg => &[
                1, 61, 0, 0, 0, 8, 0, 0, 0, 64, 0, 0, 2, 0, 0, 0, 31, 255, 255, 252, 128, 0, 0, 0,
            ],
        });
        frame
    }
}

// The UI owns the sole permit. Stop, tray hide and shutdown revoke both
// pending requests and an active monitor even if the job queue is busy.
#[derive(Default)]
pub struct Playback {
    permit: Option<Arc<()>>,
    test: Option<Instant>,
}
pub struct Request {
    permit: Weak<()>,
    zone: Option<Zone>,
    created: Instant,
}
impl Playback {
    pub fn request(&mut self, zone: Option<Zone>) -> Request {
        let permit = Arc::new(());
        let request = Request {
            permit: Arc::downgrade(&permit),
            zone,
            created: Instant::now(),
        };
        self.permit = Some(permit);
        self.test = zone.map(|_| request.created);
        request
    }
    pub fn ready(&self) -> bool {
        self.test.is_none_or(|t| t.elapsed() >= GAP)
    }
    pub fn active(&self) -> bool {
        self.test.is_none()
            && self
                .permit
                .as_ref()
                .is_some_and(|p| Arc::weak_count(p) != 0)
    }
    pub fn stop(&mut self) {
        self.permit = None;
    }
}

// Trigger on low-frequency attacks, not on every loud sample. The meter
// returns relative dB levels over a 60 dB range. Decay the peak by 3 dB
// per tick so sustained audio and a stalled monitor cannot retrigger.
#[derive(Default)]
struct Beats {
    peak: u8,
    next: usize,
}
impl Beats {
    fn sample(&mut self, low: u8, ready: bool) -> Option<Zone> {
        let attack = low >= 30 && low >= self.peak.saturating_add(8);
        self.peak = low.max(self.peak.saturating_sub(3));
        if !ready || !attack {
            return None;
        }
        let zone = Zone::ALL[self.next];
        self.next = (self.next + 1) % Zone::ALL.len();
        Some(zone)
    }
}

struct Monitor {
    permit: Weak<()>,
    source: Meter,
    link: Link,
    beats: Beats,
    next: Instant,
}
#[derive(Default)]
pub struct Player {
    monitor: Option<Monitor>,
    last: Option<Instant>,
}

fn enabled(link: &mut Link) -> Result<()> {
    ensure!(link.pid == PID, "Freyja USB receiver required");
    ensure!(
        matches!(accessory::read(link)?, Value::Haptics { enabled: true, .. }),
        "Haptic intensity is off. Enable it on the device first."
    );
    Ok(())
}

fn pulse(link: &mut Link, zone: Zone, permit: &Weak<()>, last: &mut Option<Instant>) -> Result<()> {
    ensure!(
        last.is_none_or(|t| t.elapsed() >= GAP),
        "Wait a moment before testing again."
    );
    enabled(link)?;
    ensure!(permit.strong_count() != 0, "Haptic request cancelled.");
    *last = Some(Instant::now());
    link.freyja_pulse(zone)
}

impl Player {
    pub fn start(&mut self, request: Request) -> Result<&'static str> {
        self.monitor = None;
        ensure!(
            request.permit.strong_count() != 0
                && request.created.elapsed() < Duration::from_secs(2),
            "Haptic request expired."
        );
        let mut link = PRODUCTS[&PID].open_controls()?;
        if let Some(zone) = request.zone {
            pulse(&mut link, zone, &request.permit, &mut self.last)?;
            return Ok("Sent one haptic test pulse.");
        }
        enabled(&mut link)?;
        ensure!(
            request.permit.strong_count() != 0,
            "Haptic request cancelled."
        );
        self.monitor = Some(Monitor {
            permit: request.permit,
            source: Meter::start()?,
            link,
            beats: Beats::default(),
            next: Instant::now() + SAMPLE,
        });
        Ok("Started monitoring the default audio output.")
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.monitor.as_ref().map(|m| m.next)
    }
    pub fn tick(&mut self, usb: &[u16], pairing: bool) -> Result<()> {
        // Only put the session back if the route and meter stay valid.
        let Some(mut monitor) = self.monitor.take() else {
            return Ok(());
        };
        if monitor.permit.strong_count() == 0 {
            return Ok(());
        }
        ensure!(!pairing, "Receiver pairing started.");
        ensure!(usb.contains(&PID), "Freyja disconnected.");
        let now = Instant::now();
        if now >= monitor.next {
            monitor.next = now + SAMPLE;
            if let Some(levels) = monitor.source.levels()?
                && let Some(zone) = monitor.beats.sample(
                    levels.bars(60)[0],
                    self.last.is_none_or(|t| t.elapsed() >= GAP),
                )
            {
                pulse(&mut monitor.link, zone, &monitor.permit, &mut self.last)?;
            }
        }
        self.monitor = Some(monitor);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::Transport;
    use std::{cell::RefCell, rc::Rc};

    #[derive(Default)]
    struct Receiver {
        gain: u8,
        waiting: bool,
        frames: Rc<RefCell<Vec<[u8; 90]>>>,
    }
    impl Transport for Receiver {
        fn send(&mut self, packet: &[u8; 90]) -> Result<()> {
            assert!(!self.waiting);
            match packet[7] {
                0x88 => {
                    assert_eq!(&packet[5..11], &[3, 22, 136, 0, 0, 0]);
                    self.waiting = true;
                }
                0x0e => self.frames.borrow_mut().push(*packet),
                _ => panic!("Unexpected control write"),
            }
            Ok(())
        }
        fn recv(&mut self) -> Result<[u8; 90]> {
            assert!(
                std::mem::take(&mut self.waiting),
                "Stream frames have no reply"
            );
            let mut response = [0; 90];
            response[0] = 2;
            response[5..8].copy_from_slice(&[5, 22, 136]);
            response[12] = self.gain;
            response[88] = 5 ^ 22 ^ 136 ^ self.gain;
            Ok(response)
        }
    }
    #[test]
    fn fixed_reports_are_single_shot_and_never_change_gain() -> Result<()> {
        let receiver = Receiver {
            gain: 67,
            ..Default::default()
        };
        let frames = receiver.frames.clone();
        let mut link = Link {
            pid: PID,
            io: Box::new(receiver),
        };
        let mut ui = Playback::default();
        for zone in Zone::ALL {
            let request = ui.request(Some(zone));
            let mut last = None;
            pulse(&mut link, zone, &request.permit, &mut last)?;
            assert!(pulse(&mut link, zone, &request.permit, &mut last).is_err());
        }
        let reports = frames.borrow();
        assert_eq!(reports.len(), 4);
        for (p, checksum) in reports.iter().zip([0x0b, 0x7c, 0xae, 0x3e]) {
            assert_eq!(&p[..10], &[0, 0, 0, 0, 0, 51, 22, 14, 1, 61]);
            assert!(p[32..88].iter().all(|&b| b == 0));
            assert_eq!(&p[88..], &[checksum, 0]);
        }
        Ok(())
    }
    #[test]
    fn off_unknown_bluetooth_and_cancelled_requests_cannot_pulse() {
        let mut ui = Playback::default();
        let request = ui.request(None);
        assert!(ui.active());
        for (pid, gain) in [(PID, 0), (PID, 5), (0x0f46, 100), (PID, 100)] {
            if pid == PID && gain == 100 {
                ui.stop();
                assert!(!ui.active());
            }
            let receiver = Receiver {
                gain,
                ..Default::default()
            };
            let frames = receiver.frames.clone();
            let mut link = Link {
                pid,
                io: Box::new(receiver),
            };
            assert!(pulse(&mut link, Zone::LowerBack, &request.permit, &mut None).is_err());
            assert!(frames.borrow().is_empty());
        }
    }
    #[test]
    fn only_new_bass_hits_rotate_zones_and_no_hits_queue_during_cooldown() {
        let mut beats = Beats::default();
        assert_eq!(beats.sample(0, true), None);
        assert_eq!(beats.sample(18, true), None);
        for expected in Zone::ALL {
            assert_eq!(beats.sample(40, true), Some(expected));
            assert_eq!(beats.sample(60, false), None);
            for _ in 0..25 {
                assert_eq!(beats.sample(60, true), None);
            }
            for _ in 0..17 {
                assert_eq!(beats.sample(0, true), None);
            }
        }
    }
}
