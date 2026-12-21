use super::*;
use crate::update::{self, Offer, Staged};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

enum Event {
    Checked(Option<Offer>),
    Progress(u64),
    Ready(Staged),
    Failed(String),
}

#[derive(Default)]
pub(super) struct State {
    pub(super) install: Option<Sender<Staged>>,
    incoming: Option<Receiver<Event>>,
    offer: Option<Offer>,
    received: u64,
    status: String,
}

impl State {
    pub(super) fn modal(&self) -> bool {
        self.offer.is_some()
    }

    fn run(
        &mut self,
        ctx: &Context,
        task: impl FnOnce(&Sender<Event>) -> anyhow::Result<Event> + Send + 'static,
    ) {
        self.status.clear();
        self.received = 0;
        let (send, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let worker = std::thread::Builder::new()
            .name("release".into())
            .spawn(move || {
                let event = task(&send).unwrap_or_else(|e| Event::Failed(e.to_string()));
                let _ = send.send(event);
                ctx.request_repaint();
            });
        if worker.is_ok() {
            self.incoming = Some(rx);
        } else {
            self.cancel();
            self.status = "Could not start the update task.".into();
        }
    }

    pub(super) fn cancel(&mut self) {
        self.incoming = None;
        self.offer = None;
        self.status.clear();
    }

    fn poll(&mut self) -> Option<Staged> {
        let rx = self.incoming.as_ref()?;
        let event = loop {
            match rx.try_recv() {
                Ok(Event::Progress(done)) => self.received = done,
                Ok(event) => break event,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    break Event::Failed("Update interrupted.".into());
                }
            }
        };
        self.cancel();
        match event {
            Event::Checked(Some(offer)) => self.offer = Some(offer),
            Event::Checked(None) => self.status = "UnSynapsed is up to date.".into(),
            Event::Ready(staged) => return Some(staged),
            Event::Failed(reason) => self.status = reason,
            Event::Progress(_) => unreachable!(),
        }
        None
    }
}

impl App {
    pub(super) fn update_card(&mut self, left: &mut Ui) {
        card(left, |ui| {
            heading(ui, "Updates");
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("UnSynapsed {}", update::CURRENT));
                ui.add_space(8.);
                let busy = self.updates.incoming.is_some();
                if primary(ui, "Check for updates", update::enabled() && !busy) {
                    self.updates
                        .run(ui.ctx(), |_| update::check().map(Event::Checked));
                }
                if busy && !self.updates.modal() {
                    ui.spinner();
                    caption(ui, "Checking GitHub…");
                } else if update::enabled() {
                    self.website_link(ui, "View releases", update::RELEASES.into());
                }
            });
            if !self.updates.status.is_empty() {
                caption(ui, &self.updates.status);
            }
        });
    }

    fn restart_blocker(&self) -> Option<&'static str> {
        if self.dirty() || self.recorder.is_some() {
            Some("Save or discard your macro changes before installing.")
        } else if self.studio_dirty() {
            Some("Save or discard your lighting changes before installing.")
        } else if self.wifi.controlling_room() {
            Some("Stop Wi-Fi light overrides before installing.")
        } else if self.wifi.hue.streaming() {
            Some("Stop Hue Entertainment before installing.")
        } else if self.editor.loading
            || self.import_modal()
            || self.confirmation.is_some()
            || self.pending.is_some()
            || self.wifi.busy()
            || self.closing
        {
            Some("Wait for the current operation to finish before installing.")
        } else {
            None
        }
    }

    pub(super) fn poll_update(&mut self, ctx: &Context) {
        if self.page != Screen::Settings || self.closing {
            if self.updates.incoming.is_some() || self.updates.modal() {
                self.updates.cancel();
            }
            return;
        }
        if let Some(staged) = self.updates.poll() {
            if let Some(reason) = self.restart_blocker() {
                self.updates.status = reason.into();
            } else if self
                .updates
                .install
                .as_ref()
                .is_some_and(|tx| tx.send(staged).is_ok())
            {
                self.request_exit(ctx);
            } else {
                self.updates.status = "Could not schedule a restart.".into();
            }
        }
    }

    pub(super) fn update_dialog(&mut self, ctx: &Context) {
        let Some(offer) = &self.updates.offer else {
            return;
        };
        let downloading = self.updates.incoming.is_some();
        let blocker = self.restart_blocker();
        let mut yes = false;
        let mut cancel = false;
        let modal = Modal::new(Id::new("install-release")).show(ctx, |ui| {
            ui.set_width(410.);
            if downloading {
                heading(ui, "Downloading update");
                let fraction = self.updates.received as f32 / offer.size as f32;
                ui.add(ProgressBar::new(fraction).show_percentage().fill(GREEN));
                caption(ui, "UnSynapsed will restart after verifying the download.");
                cancel = command(ui, "Cancel").clicked();
                ctx.request_repaint_after(Duration::from_millis(100));
            } else {
                heading(ui, "Update available");
                ui.label(format!(
                    "Download and install UnSynapsed {} now?",
                    offer.version
                ));
                caption(
                    ui,
                    format!(
                        "Installed version {}  ·  {:.1} MB download",
                        update::CURRENT,
                        offer.size as f64 / 1_000_000.
                    ),
                );
                ui.add_space(6.);
                ui.label("UnSynapsed will restart. Unsaved device edits will be lost.");
                if let Some(reason) = blocker {
                    caption(ui, reason);
                }
                ui.add_space(10.);
                ui.horizontal(|ui| {
                    cancel = command(ui, "Not now").clicked();
                    yes = primary(ui, "Yes, install and restart", blocker.is_none());
                });
            }
        });
        if cancel || modal.should_close() {
            self.updates.cancel();
        } else if yes {
            let offer = offer.clone();
            self.updates.run(ctx, move |send| {
                offer
                    .download(|n| {
                        send.send(Event::Progress(n))
                            .map_err(|_| anyhow::anyhow!("Canceled"))
                    })
                    .map(Event::Ready)
            });
        }
    }
}
