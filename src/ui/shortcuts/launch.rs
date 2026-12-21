//! The chooser displays files only while a user is editing a shortcut.
//! No external application runs while selecting or verifying the target.
use super::*;
use crate::ui::file_browser::{Browser, Kind};
use std::{path::Path, sync::mpsc};

#[derive(Default)]
pub(super) struct Picker {
    web: bool,
    input: String,
    files: Browser,
    message: String,
    checking: Option<mpsc::Receiver<Result<Launch, String>>>,
}
impl Picker {
    pub(super) fn has_text(&self) -> bool {
        !self.input.is_empty()
    }
    pub(super) fn file(&mut self, path: &Path) {
        if self.checking.is_some() {
            return;
        }
        self.web = false;
        self.input = path.display().to_string();
        self.files.close();
        self.message.clear();
    }
    fn show(&mut self, ui: &mut Ui) -> Option<Launch> {
        if let Some(rx) = &self.checking {
            let result = match rx.try_recv() {
                Ok(r) => r,
                Err(mpsc::TryRecvError::Empty) => {
                    ui.spinner();
                    caption(ui, "Checking application…");
                    return None;
                }
                Err(mpsc::TryRecvError::Disconnected) => Err("Check interrupted.".into()),
            };
            self.checking = None;
            match result {
                Ok(action) => return Some(action),
                Err(e) => self.message = e,
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_value(&mut self.web, false, "Program")
                .changed()
                || ui
                    .selectable_value(&mut self.web, true, "Website")
                    .changed()
            {
                self.input.clear();
                self.message.clear();
                self.files.close();
            }
        });
        ui.add(
            TextEdit::singleline(&mut self.input)
                .desired_width(ui.available_width())
                .hint_text(if self.web {
                    "https://"
                } else if cfg!(windows) {
                    "Drop an .exe or .lnk, or enter its path"
                } else {
                    "Drop app or enter its full path"
                }),
        );
        if !self.web {
            if small(
                ui,
                if self.files.kind().is_some() {
                    "Cancel"
                } else {
                    "Browse…"
                },
            )
            .clicked()
            {
                self.files.toggle(
                    Kind::Launch,
                    Some(crate::ui::file_browser::input_path(&self.input)),
                );
            }
            if let Some(path) = self.files.show(ui) {
                self.file(&path);
            }
        }
        if !self.message.is_empty() {
            ui.colored_label(Color32::LIGHT_RED, &self.message);
        }
        caption(
            ui,
            if self.web {
                "The shortcut opens this address in your browser."
            } else if cfg!(windows) {
                "Use a local .exe or a Windows shortcut with no arguments. Review the executable before saving."
            } else {
                "The shortcut opens this application without arguments."
            },
        );
        if primary(ui, "Use target", !self.input.trim().is_empty()) {
            let (tx, rx) = mpsc::channel();
            let input = self.input.clone();
            let web = self.web;
            let ctx = ui.ctx().clone();
            self.checking = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(Launch::approve(&input, web).map_err(|e| format!("{e:#}")));
                ctx.request_repaint();
            });
        }
        None
    }
}

pub(super) fn choose(ui: &mut Ui, picker: &mut Option<Picker>) -> Option<Launch> {
    if picker.is_none() {
        if small(ui, "Launch…").clicked() {
            *picker = Some(Picker::default());
        }
        return None;
    }
    let choice = ui
        .push_id("choose-launch-target", |ui| picker.as_mut()?.show(ui))
        .inner;
    if choice.is_some() || small(ui, "Cancel launch").clicked() {
        *picker = None;
    }
    choice
}

#[derive(Default)]
pub(super) struct Running {
    rx: Option<mpsc::Receiver<Result<(), String>>>,
    last: Option<std::time::Instant>,
}
impl Running {
    pub fn start(&mut self, ctx: &Context, action: Launch) {
        if self.rx.is_some()
            || self
                .last
                .is_some_and(|t| t.elapsed() < Duration::from_millis(500))
        {
            return;
        }
        self.last = Some(std::time::Instant::now());
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(
                action
                    .open()
                    .map_err(|e| format!("{} · {e:#}", action.label())),
            );
            ctx.request_repaint();
        });
    }
    pub fn error(&mut self) -> Option<String> {
        let err = match self.rx.as_ref()?.try_recv() {
            Ok(r) => r.err(),
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some("Could not start the application.".into())
            }
        };
        self.rx = None;
        err
    }
}
