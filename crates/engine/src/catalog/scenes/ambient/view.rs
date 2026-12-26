//! UI-facing live screen preview for an explicit preview in the Studio
//! Ambient editor. Frames stay in memory and are never saved.
use super::*;
use crate::thumbnail::Thumbnail;
use anyhow::{Result, ensure};
use std::{
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

const SNAPSHOT_INTERVAL: Duration = Duration::from_millis(250);

type Snapshot = Box<dyn Fn(Area, Option<Monitor>) -> Result<Thumbnail> + Send + 'static>;

/// One open preview of a screen region. Dropping it releases the
/// registration; on Wayland a preview never keeps a player's session open.
pub struct ScreenPreview {
    source: Source,
    failed: bool,
}

enum Source {
    #[cfg(target_os = "linux")]
    Shared(crate::screencast::Subscription),
    Sampler(Sampler),
}

impl ScreenPreview {
    /// Open a preview of `area` on `monitor`, or on the primary monitor when
    /// `None`. On Wayland a preview attaches to (or opens) the shared
    /// ScreenCast session; elsewhere it polls the per-OS snapshot.
    pub fn open(area: Area, monitor: Option<Monitor>) -> Result<Self> {
        #[cfg(target_os = "linux")]
        if shared_session() {
            let subscription = crate::screencast::Subscription::preview(area)
                .map_err(|reason| anyhow::anyhow!("Ambient screen preview failed. {reason}"))?;
            return Ok(Self {
                source: Source::Shared(subscription),
                failed: false,
            });
        }
        ensure!(
            !crate::TEST_SUPPORT,
            "Ambient screen preview is unavailable in tests."
        );
        Ok(Self {
            source: Source::Sampler(Sampler::start(area, monitor, Box::new(snapshot))?),
            failed: false,
        })
    }

    /// The latest thumbnail once per generation, or `None` while waiting.
    pub fn poll(&mut self) -> Option<Thumbnail> {
        match &mut self.source {
            #[cfg(target_os = "linux")]
            Source::Shared(subscription) => match subscription.take_preview() {
                Ok(Some(frame)) => Some((*frame).clone()),
                Ok(None) => None,
                Err(_) => {
                    self.failed = true;
                    None
                }
            },
            Source::Sampler(sampler) => sampler.poll(),
        }
    }

    /// True after the shared ScreenCast session closed or failed.
    pub fn failed(&self) -> bool {
        self.failed
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn from_subscription(subscription: crate::screencast::Subscription) -> Self {
        Self {
            source: Source::Shared(subscription),
            failed: false,
        }
    }

    #[cfg(test)]
    pub(super) fn from_snapshot(
        area: Area,
        snapshot: impl Fn(Area, Option<Monitor>) -> Result<Thumbnail> + Send + 'static,
    ) -> Result<Self> {
        Ok(Self {
            source: Source::Sampler(Sampler::start(area, None, Box::new(snapshot))?),
            failed: false,
        })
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

struct SamplerState {
    stop: bool,
    generation: u64,
    frame: Option<Thumbnail>,
}

struct SharedState {
    state: Mutex<SamplerState>,
    wake: Condvar,
}

struct Sampler {
    shared: Arc<SharedState>,
    thread: Option<std::thread::JoinHandle<()>>,
    generation: u64,
}

impl Sampler {
    fn start(area: Area, monitor: Option<Monitor>, snapshot: Snapshot) -> Result<Self> {
        let shared = Arc::new(SharedState {
            state: Mutex::new(SamplerState {
                stop: false,
                generation: 0,
                frame: None,
            }),
            wake: Condvar::new(),
        });
        let worker = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("Ambient preview".into())
            .spawn(move || {
                loop {
                    if worker.state.lock().unwrap().stop {
                        break;
                    }
                    if let Ok(frame) = snapshot(area, monitor) {
                        let mut state = worker.state.lock().unwrap();
                        if state.stop {
                            break;
                        }
                        state.generation = state.generation.wrapping_add(1).max(1);
                        state.frame = Some(frame);
                        drop(state);
                    }
                    let state = worker.state.lock().unwrap();
                    if state.stop {
                        break;
                    }
                    let (state, _) = worker.wake.wait_timeout(state, SNAPSHOT_INTERVAL).unwrap();
                    let stop = state.stop;
                    drop(state);
                    if stop {
                        break;
                    }
                }
            })
            .map_err(|_| anyhow::anyhow!("Ambient screen preview could not start."))?;
        Ok(Self {
            shared,
            thread: Some(thread),
            generation: 0,
        })
    }

    fn poll(&mut self) -> Option<Thumbnail> {
        let state = self.shared.state.lock().unwrap();
        if state.generation == self.generation {
            return None;
        }
        self.generation = state.generation;
        state.frame.clone()
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        {
            let mut state = self.shared.state.lock().unwrap();
            state.stop = true;
            state.frame = None;
        }
        self.shared.wake.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn injected_sampler_preview_polls_and_stops_on_drop() {
        let area = Area([0, 0, 50, 50]);
        let calls = Arc::new(Mutex::new(0u32));
        let counter = Arc::clone(&calls);
        let mut preview = ScreenPreview::from_snapshot(area, move |_, _| {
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
            if let Some(frame) = preview.poll() {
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
    fn open_refuses_real_capture_in_tests() {
        assert!(ScreenPreview::open(Area([0, 0, 100, 100]), None).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn poll_returns_a_sampled_frame_once_per_generation() {
        use crate::screencast::Simulated;
        let area = Area([0, 0, 100, 100]);
        let (subscription, worker) = Simulated::preview(area);
        let mut preview = ScreenPreview::from_subscription(subscription);
        assert!(preview.poll().is_none());
        worker.frame([10, 20, 30]);
        let frame = preview.poll().expect("preview frame");
        assert_eq!((frame.width, frame.height), (1, 1));
        assert_eq!(frame.rgb, vec![10, 20, 30]);
        assert!(preview.poll().is_none());
        worker.frame([40, 50, 60]);
        let frame = preview.poll().expect("next generation");
        assert_eq!(frame.rgb, vec![40, 50, 60]);
        assert!(!preview.failed());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn dropping_a_preview_deregisters_it_and_releases_a_lone_session() {
        use crate::screencast::Simulated;
        let area = Area([10, 0, 60, 95]);
        let (subscription, mut worker) = Simulated::preview(area);
        let mut preview = ScreenPreview::from_subscription(subscription);
        assert_eq!(worker.preview_users(area), 1);
        worker.frame([1, 2, 3]);
        assert_eq!(preview.poll().unwrap().rgb, vec![1, 2, 3]);
        drop(preview);
        assert_eq!(worker.preview_users(area), 0);
        assert_eq!(worker.regions(), 0);
        assert!(worker.stopped());
    }
}
