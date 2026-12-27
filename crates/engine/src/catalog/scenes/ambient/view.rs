//! A temporary thumbnail for the inline Studio editor. Only a visible
//! pane requests images. A missed heartbeat releases the screen share
//! even if the UI has stopped running frames.
use super::*;
use crate::thumbnail::Thumbnail;
use anyhow::{Context, Result, ensure};
use std::{
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

const SNAPSHOT_INTERVAL: Duration = Duration::from_millis(250);
const EXPIRY: Duration = Duration::from_secs(1);

enum Source {
    #[cfg(target_os = "linux")]
    Shared(crate::screencast::Subscription),
    Native(Option<Thumbnail>),
}

struct State {
    source: Option<Source>,
    area: Area,
    visible: Instant,
    requested: bool,
    next: Instant,
}

struct Worker {
    state: Mutex<State>,
    wake: Condvar,
}

/// Owns just the preview. Stopping it cannot stop a running light effect.
pub struct ScreenPreview(Arc<Worker>);

impl ScreenPreview {
    pub fn open(area: Area, monitor: Option<Monitor>) -> Result<Self> {
        ensure!(
            !crate::TEST_SUPPORT,
            "Ambient screen preview is unavailable in tests."
        );
        area.rect(100, 100)?;
        #[cfg(target_os = "linux")]
        if shared_session() {
            return Self::shared(area, crate::screencast::Subscription::preview(area)?);
        }
        Self::start(area, Source::Native(None), move |region| {
            snapshot(region, monitor)
        })
    }

    #[cfg(target_os = "linux")]
    fn shared(area: Area, subscription: crate::screencast::Subscription) -> Result<Self> {
        Self::start(area, Source::Shared(subscription), |_| {
            anyhow::bail!("A shared preview cannot open a second capture.")
        })
    }

    fn start(
        area: Area,
        source: Source,
        capture: impl Fn(Area) -> Result<Thumbnail> + Send + 'static,
    ) -> Result<Self> {
        let now = Instant::now();
        let shared = Arc::new(Worker {
            state: Mutex::new(State {
                source: Some(source),
                area,
                visible: now,
                requested: false,
                next: now,
            }),
            wake: Condvar::new(),
        });
        let worker = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("Ambient preview".into())
            .spawn(move || worker.run(capture))
            .context("Ambient screen preview could not start.")?;
        Ok(Self(shared))
    }

    /// Poll only from the visible pane. A region change discards the old
    /// image, including any in-flight sample of the previous region.
    pub fn poll(&mut self, area: Area) -> Result<Option<Thumbnail>> {
        let mut state = self.0.state.lock().unwrap();
        if state.visible.elapsed() >= EXPIRY || area.rect(100, 100).is_err() {
            state.source = None;
        }
        let changed = state.area != area;
        state.area = area;
        let now = Instant::now();
        state.visible = now;
        match state
            .source
            .as_mut()
            .context("Ambient screen preview stopped.")?
        {
            #[cfg(target_os = "linux")]
            Source::Shared(subscription) => {
                if changed {
                    subscription.preview_area(area)?;
                }
                subscription
                    .take_preview()
                    .map(|f| f.map(|image| (*image).clone()))
                    .map_err(anyhow::Error::msg)
            }
            Source::Native(frame) => {
                let previous = frame.take().filter(|_| !changed);
                if now >= state.next {
                    state.next = now + SNAPSHOT_INTERVAL;
                    state.requested = true;
                    self.0.wake.notify_one();
                }
                Ok(previous)
            }
        }
    }
}

impl Worker {
    fn run(&self, capture: impl Fn(Area) -> Result<Thumbnail>) {
        let mut s = self.state.lock().unwrap();
        while s.source.is_some() {
            let remaining = EXPIRY.saturating_sub(s.visible.elapsed());
            if remaining.is_zero() {
                break;
            }
            if !std::mem::take(&mut s.requested) {
                (s, _) = self.wake.wait_timeout(s, remaining).unwrap();
                continue;
            }
            // Never hold the lock across an OS call. Leaving Studio can
            // cancel the request without blocking the UI on a display.
            let area = s.area;
            drop(s);
            let result = capture(area);
            s = self.state.lock().unwrap();
            if s.area == area
                && let Some(Source::Native(frame)) = &mut s.source
            {
                let Ok(image) = result else { break };
                *frame = Some(image);
            }
        }
        s.source = None;
    }
}

impl Drop for ScreenPreview {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().source = None;
        self.0.wake.notify_one();
    }
}

#[cfg(target_os = "linux")]
fn shared_session() -> bool {
    crate::foreground::LINUX_SESSION.wayland && !crate::TEST_SUPPORT
}

#[cfg(target_os = "linux")]
fn snapshot(area: Area, monitor: Option<Monitor>) -> Result<Thumbnail> {
    super::linux::preview_snapshot(area, monitor)
}
#[cfg(target_os = "macos")]
fn snapshot(area: Area, monitor: Option<Monitor>) -> Result<Thumbnail> {
    super::mac::preview_snapshot(area, monitor)
}
#[cfg(windows)]
fn snapshot(area: Area, monitor: Option<Monitor>) -> Result<Thumbnail> {
    super::windows::preview_snapshot(area, monitor)
}
#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn snapshot(_area: Area, _monitor: Option<Monitor>) -> Result<Thumbnail> {
    anyhow::bail!("Ambient screen preview is unavailable on this platform.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn injected_sampler_preview_polls_and_stops_on_drop() {
        let area = Area([0, 0, 50, 50]);
        let calls = Arc::new(Mutex::new(0u32));
        let counter = Arc::clone(&calls);
        let mut preview = ScreenPreview::start(area, Source::Native(None), move |_| {
            let mut count = counter.lock().unwrap();
            *count += 1;
            Ok(Thumbnail {
                width: 1,
                height: 1,
                rgb: vec![*count as u8, 0, 0],
            })
        })
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let frame = loop {
            if let Some(frame) = preview.poll(area).unwrap() {
                break frame;
            }
            assert!(Instant::now() < deadline, "no sampler preview arrived");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!((frame.width, frame.height), (1, 1));
        assert!(frame.rgb[0] >= 1);
        drop(preview);
        let after_drop = *calls.lock().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(*calls.lock().unwrap(), after_drop);
    }

    #[test]
    fn sampler_stops_requesting_pixels_without_a_visible_editor() {
        let area = Area([0, 0, 40, 55]);
        let (tx, rx) = std::sync::mpsc::channel();
        let mut preview = ScreenPreview::start(area, Source::Native(None), move |region| {
            tx.send(region).unwrap();
            Ok(Thumbnail {
                width: 1,
                height: 1,
                rgb: vec![1, 2, 3],
            })
        })
        .unwrap();
        assert!(preview.poll(area).unwrap().is_none());
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), area);
        // No more polls. The worker must drop the frame and capture
        // closure on its own, even while the UI still holds a handle.
        assert_eq!(
            rx.recv_timeout(EXPIRY * 3),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        );
        assert!(preview.poll(area).is_err());
    }

    #[test]
    fn a_failed_capture_stops_and_drops_its_last_frame() {
        let area = Area([10, 20, 70, 95]);
        let calls = std::sync::atomic::AtomicBool::new(false);
        let mut preview = ScreenPreview::start(area, Source::Native(None), move |_| {
            if calls.swap(true, std::sync::atomic::Ordering::Relaxed) {
                anyhow::bail!("display gone");
            }
            Ok(Thumbnail {
                width: 1,
                height: 1,
                rgb: vec![7, 8, 9],
            })
        })
        .unwrap();
        let mut seen = false;
        let deadline = Instant::now() + Duration::from_secs(3);
        while let Ok(frame) = preview.poll(area) {
            seen |= frame.is_some();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(seen);
        assert!(preview.poll(area).is_err());
    }

    #[test]
    fn moving_the_region_cannot_reveal_an_in_flight_image_or_block_drop() {
        let left = Area([0, 0, 50, 100]);
        let right = Area([50, 0, 100, 100]);
        let (tx, rx) = std::sync::mpsc::channel();
        let (proceed, done) = std::sync::mpsc::channel();
        let mut preview = ScreenPreview::start(left, Source::Native(None), move |region| {
            tx.send(region).unwrap();
            done.recv_timeout(Duration::from_secs(3)).unwrap();
            Ok(Thumbnail {
                width: 1,
                height: 1,
                rgb: vec![20, 30, 40],
            })
        })
        .unwrap();
        assert!(preview.poll(left).unwrap().is_none());
        let wait = Duration::from_secs(2);
        assert_eq!(rx.recv_timeout(wait).unwrap(), left);
        assert!(preview.poll(right).unwrap().is_none());
        proceed.send(()).unwrap();
        let start = Instant::now();
        while rx.try_recv().is_err() {
            assert!(start.elapsed() < wait);
            assert!(preview.poll(right).unwrap().is_none());
            std::thread::sleep(Duration::from_millis(10));
        }
        let state = Arc::clone(&preview.0);
        drop(preview);
        assert!(state.state.lock().unwrap().source.is_none());
        proceed.send(()).unwrap();
        assert!(matches!(
            rx.recv_timeout(wait),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        ));
    }

    #[test]
    fn open_refuses_real_capture_in_tests() {
        assert!(ScreenPreview::open(Area([0, 0, 100, 100]), None).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn poll_returns_a_sampled_frame_once_per_generation() {
        use crate::screencast::Simulated;
        let area = Area([0, 0, 100, 100]);
        let (subscription, worker) = Simulated::preview(area);
        let mut preview = ScreenPreview::shared(area, subscription).unwrap();
        assert!(preview.poll(area).unwrap().is_none());
        worker.frame([10, 20, 30]);
        let frame = preview.poll(area).unwrap().expect("preview frame");
        assert_eq!((frame.width, frame.height), (1, 1));
        assert_eq!(frame.rgb, vec![10, 20, 30]);
        assert!(preview.poll(area).unwrap().is_none());
        worker.frame([40, 50, 60]);
        let frame = preview.poll(area).unwrap().expect("next generation");
        assert_eq!(frame.rgb, vec![40, 50, 60]);
        assert!(preview.poll(area).unwrap().is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn changing_a_wayland_region_releases_the_old_pixels_and_expiry_ends_the_share() {
        use crate::screencast::Simulated;
        let left = Area([0, 0, 50, 100]);
        let right = Area([50, 0, 100, 100]);
        let (subscription, mut worker) = Simulated::preview(left);
        let mut preview = ScreenPreview::shared(left, subscription).unwrap();
        let pixels = [[1, 2, 3], [4, 5, 6]];
        worker.row(&pixels);
        assert_eq!(preview.poll(left).unwrap().unwrap().rgb, pixels[0]);
        assert!(preview.poll(right).unwrap().is_none());
        assert_eq!(worker.preview_users(left), 0);
        assert_eq!(worker.preview_users(right), 1);
        worker.row(&pixels);
        assert_eq!(preview.poll(right).unwrap().unwrap().rgb, pixels[1]);
        let deadline = Instant::now() + EXPIRY * 3;
        while !worker.stopped() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(worker.regions(), 0);
        assert!(preview.poll(right).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn dropping_a_preview_deregisters_it_and_releases_a_lone_session() {
        use crate::screencast::Simulated;
        let area = Area([10, 0, 60, 95]);
        let (subscription, mut worker) = Simulated::preview(area);
        let mut preview = ScreenPreview::shared(area, subscription).unwrap();
        assert_eq!(worker.preview_users(area), 1);
        worker.frame([1, 2, 3]);
        assert_eq!(preview.poll(area).unwrap().unwrap().rgb, vec![1, 2, 3]);
        drop(preview);
        assert_eq!(worker.preview_users(area), 0);
        assert_eq!(worker.regions(), 0);
        assert!(worker.stopped());
    }
}
