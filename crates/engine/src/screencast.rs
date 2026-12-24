//! Process-wide Wayland screen capture coordinator and cross-platform error
//! channel for Ambient screen sampling. No frame bytes are cached or saved.

pub mod frame;
#[cfg(target_os = "linux")]
mod pipewire;
#[cfg(target_os = "linux")]
pub mod portal;

use std::sync::Mutex;

static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);

/// Record a user-facing screen capture failure for the device worker to drain.
pub fn record_error(message: String) {
    *LAST_ERROR.lock().unwrap() = Some(message);
    #[cfg(target_os = "linux")]
    CAPTURE.wake();
}

/// Drain a pending user-facing capture error once.
pub fn take_error() -> Option<String> {
    LAST_ERROR.lock().unwrap().take()
}

#[cfg(target_os = "linux")]
mod imp {
    use super::{pipewire, portal, record_error};
    use crate::{
        studio::{Rgb, quick::Area},
        wake::Wake,
    };
    use anyhow::Result;
    use std::{
        collections::{BTreeMap, BTreeSet},
        sync::{
            Arc, LazyLock, Mutex,
            atomic::{AtomicBool, Ordering},
        },
    };

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    enum Phase {
        #[default]
        Idle,
        Starting {
            retried: bool,
        },
        Active {
            retried: bool,
        },
        Lost {
            retried: bool,
        },
        Failed,
    }

    #[derive(Default)]
    pub(super) struct State {
        phase: Phase,
        restore_token: Option<String>,
        token_dirty: bool,
        wake: Wake,
        pub(super) areas: BTreeSet<Area>,
        pub(super) colors: BTreeMap<Area, Rgb>,
    }

    #[derive(Default)]
    pub(super) struct Shared {
        pub(super) need_sample: AtomicBool,
        pub(super) state: Mutex<State>,
    }

    impl Shared {
        pub(super) fn wake(&self) {
            let wake = self.state.lock().unwrap().wake.clone();
            wake.now();
        }
    }

    pub(super) static CAPTURE: LazyLock<Arc<Shared>> =
        LazyLock::new(|| Arc::new(Shared::default()));

    pub fn available() -> bool {
        crate::foreground::LINUX_SESSION.wayland
    }

    pub fn configure(restore_token: Option<String>, wake: Wake) {
        let mut state = CAPTURE.state.lock().unwrap();
        if !state.token_dirty && state.restore_token.is_none() {
            state.restore_token = restore_token;
        }
        state.wake = wake;
    }

    pub fn take_restore_token_update() -> Option<Option<String>> {
        let mut state = CAPTURE.state.lock().unwrap();
        if state.token_dirty {
            state.token_dirty = false;
            Some(state.restore_token.clone())
        } else {
            None
        }
    }

    pub fn sample_mean(area: Area) -> Option<Rgb> {
        if crate::TEST_SUPPORT {
            return None;
        }
        let spawn = {
            let mut state = CAPTURE.state.lock().unwrap();
            if state.areas.len() < 64 {
                state.areas.insert(area);
            }
            CAPTURE.need_sample.store(true, Ordering::Release);
            match state.phase {
                Phase::Idle => {
                    state.phase = Phase::Starting { retried: false };
                    Some((state.restore_token.clone(), false))
                }
                Phase::Lost { retried: false } => {
                    state.phase = Phase::Starting { retried: true };
                    Some((state.restore_token.clone(), true))
                }
                Phase::Lost { retried: true } => {
                    state.phase = Phase::Failed;
                    drop(state);
                    record_error(
                        "Ambient screen capture failed. The desktop closed the session.".into(),
                    );
                    return None;
                }
                Phase::Starting { .. } | Phase::Active { .. } | Phase::Failed => None,
            }
        };

        if let Some((token, retried)) = spawn {
            start_worker(token, retried);
        }

        CAPTURE.state.lock().unwrap().colors.get(&area).copied()
    }

    fn start_worker(restore_token: Option<String>, retried: bool) {
        let shared = Arc::clone(&CAPTURE);
        let spawned = std::thread::Builder::new()
            .name("Wayland screencast".into())
            .spawn(move || {
                let outcome = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(anyhow::Error::from)
                    .and_then(|rt| {
                        rt.block_on(run_session(restore_token.as_deref(), retried, &shared))
                    });
                match outcome {
                    Ok(SessionEnd::Lost(reason)) => {
                        let mut state = shared.state.lock().unwrap();
                        state.colors.clear();
                        if retried {
                            state.phase = Phase::Failed;
                            drop(state);
                            record_error(format!("Ambient screen capture failed. {reason}"));
                        } else {
                            state.phase = Phase::Lost { retried: false };
                        }
                    }
                    Err(e) => {
                        let mut state = shared.state.lock().unwrap();
                        state.colors.clear();
                        state.phase = Phase::Failed;
                        drop(state);
                        record_error(format!("Ambient screen capture failed. {e:#}"));
                    }
                }
            });
        if let Err(e) = spawned {
            let mut state = CAPTURE.state.lock().unwrap();
            state.phase = Phase::Failed;
            drop(state);
            record_error(format!("Ambient screen capture failed. {e}"));
        }
    }

    enum SessionEnd {
        Lost(String),
    }

    async fn run_session(
        restore_token: Option<&str>,
        retried: bool,
        shared: &Arc<Shared>,
    ) -> Result<SessionEnd> {
        let mut portal = portal::Portal::open().await?;
        let (session, started, pw_fd) = portal
            .start_session(restore_token, |started| {
                let mut state = shared.state.lock().unwrap();
                if state.restore_token != started.restore_token {
                    state.restore_token = started.restore_token.clone();
                    state.token_dirty = true;
                    let wake = state.wake.clone();
                    drop(state);
                    wake.now();
                }
            })
            .await?;

        let (running, pw_exit) = pipewire::start_stream(pw_fd, started.target, Arc::clone(shared))?;
        {
            let mut state = shared.state.lock().unwrap();
            state.phase = Phase::Active { retried };
        }
        shared.need_sample.store(true, Ordering::Release);

        let result = tokio::select! {
            closed = portal.wait_closed(&session) => {
                running.stop();
                let reason = closed
                    .err()
                    .map_or_else(|| "The desktop closed the session.".into(), |e| format!("{e:#}"));
                Ok(SessionEnd::Lost(reason))
            }
            outcome = pw_exit => {
                running.stop();
                portal.close_session(&session).await;
                match outcome {
                    Ok(exit) if exit.had_stream => {
                        let reason = exit
                            .error
                            .unwrap_or_else(|| "The desktop closed the session.".into());
                        Ok(SessionEnd::Lost(reason))
                    }
                    Ok(exit) => Err(anyhow::anyhow!(
                        "{}",
                        exit.error
                            .unwrap_or_else(|| "Could not read the selected screen region.".into())
                    )),
                    Err(_) => Ok(SessionEnd::Lost("The desktop closed the session.".into())),
                }
            }
        };
        result
    }
}

#[cfg(target_os = "linux")]
use imp::{CAPTURE, Shared};
#[cfg(target_os = "linux")]
pub use imp::{available, configure, sample_mean, take_restore_token_update};

#[cfg(not(target_os = "linux"))]
pub fn available() -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub fn configure(_restore_token: Option<String>, _wake: crate::wake::Wake) {}

#[cfg(not(target_os = "linux"))]
pub fn take_restore_token_update() -> Option<Option<String>> {
    None
}

#[cfg(not(target_os = "linux"))]
pub fn sample_mean(_area: crate::studio::quick::Area) -> Option<crate::studio::Rgb> {
    None
}
