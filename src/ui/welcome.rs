//! A first-run import is read-only until the user accepts the preview.
use super::*;
use crate::synapse;
use anyhow::{Result, ensure};
use imports::Pending;
use std::path::{Path, PathBuf};

struct Review {
    before: Library,
    after: Library,
    report: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    None,
    Skip,
    Read,
    Back,
    Save,
    Done,
}

pub(super) struct Welcome {
    detected: Option<PathBuf>,
    manual: bool,
    path: String,
    profiles: bool,
    macros: bool,
    pending: Option<Pending<Review>>,
    review: Option<Review>,
    error: Option<String>,
}

fn is_export(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("xml") || ext.eq_ignore_ascii_case("json"))
}

fn stage(path: &Path, before: Library, profiles: bool, macros: bool) -> Result<Review> {
    ensure!(profiles || macros, "Select profiles, macros or both.");
    let (after, report) = if path.join("CURRENT").is_file() {
        synapse::profiles::welcome(path, &before, profiles, macros)?
    } else {
        ensure!(
            !profiles,
            "Profiles require a Synapse 4 database folder containing CURRENT. For a macro export, select only Macros."
        );
        ensure!(
            path.is_dir() || (path.is_file() && is_export(path)),
            "Drop a macro XML or JSON file, an XML folder, or a copied Synapse database."
        );
        synapse::merge_preview(&before, synapse::read_group(&[path.to_owned()])?)?
    };
    Ok(Review {
        before,
        after,
        report,
    })
}

impl Welcome {
    pub(super) fn new() -> Self {
        let detected = synapse::default_store()
            .ok()
            .filter(|p| p.join("CURRENT").is_file());
        Self {
            manual: detected.is_none(),
            detected,
            profiles: true,
            macros: true,
            path: String::new(),
            pending: None,
            review: None,
            error: None,
        }
    }

    fn source(&self) -> Option<PathBuf> {
        if self.manual {
            let path = file_browser::input_path(&self.path);
            (!path.as_os_str().is_empty()).then(|| path.to_owned())
        } else {
            self.detected.clone()
        }
    }

    fn drop_file(&mut self, path: &Path) {
        self.manual = true;
        self.error = None;
        self.path = path.to_string_lossy().into_owned();
        if is_export(path) {
            self.profiles = false;
            self.macros = true;
        }
    }

    fn read(&mut self, lib: &Library) {
        let Some(source) = self.source() else { return };
        let before = lib.clone();
        let (profiles, macros) = (self.profiles, self.macros);
        self.error = None;
        match Pending::spawn(move || stage(&source, before, profiles, macros)) {
            Ok(task) => self.pending = Some(task),
            Err(e) => self.error = Some(format!("Could not start import. {e}")),
        }
    }

    fn poll(&mut self, ctx: &Context) {
        let Some(result) = self.pending.as_ref().and_then(|task| task.poll(ctx)) else {
            return;
        };
        self.pending = None;
        match result {
            Ok(review) => self.review = Some(review),
            Err(e) => self.error = Some(format!("Could not read this source. {e:#}")),
        }
    }

    fn show(&mut self, ctx: &Context, load_error: Option<&str>) -> Action {
        self.poll(ctx);
        if self.pending.is_none() && self.review.is_none() {
            ctx.input(|i| match i.raw.dropped_files.as_slice() {
                [one] => self.drop_file(one.path()),
                [] => {}
                _ => {
                    self.error =
                        Some("Drop one file or a folder containing your XML exports.".into())
                }
            });
        }
        let mut action = Action::None;
        let available = ctx.content_rect();
        Modal::new(Id::new("welcome"))
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .corner_radius(7)
                    .inner_margin(26)
                    .stroke(Stroke::new(1., EDGE)),
            )
            .backdrop_color(Color32::from_black_alpha(172))
            .show(ctx, |ui| {
                ui.set_width((available.width() - 86.).clamp(270., 514.));
                ui.horizontal(|ui| {
                    let (icon, _) = ui.allocate_exact_size(Vec2::splat(38.), Sense::hover());
                    ui.painter().circle_filled(icon.center(), 18., GREEN);
                    text(ui, icon.center(), Align2::CENTER_CENTER, "US", 16., BLACK);
                    ui.add_space(4.);
                    ui.label(
                        RichText::new(format!("Welcome to {}", crate::APP_NAME))
                            .size(24.)
                            .color(INK),
                    );
                });
                ui.add_space(12.);
                let mut allow = false;
                ScrollArea::vertical()
                    .id_salt(("setup-body", self.review.is_some()))
                    .max_height((available.height() - 210.).max(130.))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        allow = self.body(ui, load_error);
                    });
                ui.add_space(14.);
                ui.separator();
                ui.add_space(8.);
                action = self.buttons(ui, allow, load_error.is_none());
            });
        action
    }

    fn body(&mut self, ui: &mut Ui, load_error: Option<&str>) -> bool {
        let mut allow = false;
        if let Some(review) = &self.review {
            if review.before == review.after {
                heading(ui, "No new changes");
                ui.label(
                    "Your local library is unchanged. Check the details below for skipped items.",
                );
            } else {
                heading(ui, "Review your import");
                ui.label("Only your local library will change. Your devices and the original files will stay as they are.");
            }
            ui.add_space(8.);
            Frame::new()
                .fill(BG)
                .corner_radius(4)
                .inner_margin(13)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(&review.report);
                });
        } else if self.pending.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Checking profiles and macros…");
            });
            caption(ui, "Nothing has been saved yet.");
        } else {
            ui.label("Would you like to import your settings and macros from Razer Synapse 4?");
            ui.add_space(10.);
            self.choose_source(ui);
            ui.add_space(9.);
            option(
                ui,
                &mut self.profiles,
                "Device profiles",
                "Settings, button assignments and the macros they use.",
            );
            ui.add_space(6.);
            option(
                ui,
                &mut self.macros,
                "Macros",
                "Supported macros, including their names and delays.",
            );
            ui.add_space(10.);
            caption(
                ui,
                "Review skipped items before saving. Matching profiles can gain missing settings. Conflicting edits are kept in separate copies.",
            );
            allow =
                load_error.is_none() && (self.profiles || self.macros) && self.source().is_some();
        }
        if let Some(error) = load_error.or(self.error.as_deref()) {
            ui.add_space(8.);
            ui.colored_label(Color32::from_rgb(255, 178, 105), error);
        }
        allow
    }

    fn buttons(&self, ui: &mut Ui, allow: bool, can_save: bool) -> Action {
        let mut action = Action::None;
        ui.horizontal(|ui| {
            if self.pending.is_some() || self.review.is_some() {
                if command(
                    ui,
                    if self.pending.is_some() {
                        "Cancel"
                    } else {
                        "Back"
                    },
                )
                .clicked()
                {
                    action = Action::Back;
                }
            } else if command(ui, "Skip for now").clicked() {
                action = Action::Skip;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(review) = &self.review {
                    if review.before == review.after {
                        if primary(ui, "Done", true) {
                            action = Action::Done;
                        }
                    } else if primary(ui, "Import", can_save && self.error.is_none()) {
                        action = Action::Save;
                    }
                } else if self.pending.is_none() && primary(ui, "Review import", allow) {
                    action = Action::Read;
                }
            });
        });
        action
    }

    fn choose_source(&mut self, ui: &mut Ui) {
        if let Some(path) = &self.detected {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(GREEN, "Synapse 4 detected")
                    .on_hover_text(path.display().to_string());
                ui.separator();
                if ui
                    .link(
                        RichText::new(if self.manual {
                            "Use detected database"
                        } else {
                            "Use a backup"
                        })
                        .underline(),
                    )
                    .clicked()
                {
                    self.manual = !self.manual;
                    self.error = None;
                }
            });
        } else {
            caption(ui, "No local Synapse 4 database detected.");
        }
        if self.manual {
            caption(
                ui,
                "Drop a copied database folder or a macro export (XML or JSON), or paste its path.",
            );
            if ui
                .add(
                    TextEdit::singleline(&mut self.path)
                        .desired_width(f32::INFINITY)
                        .hint_text("Local file or folder"),
                )
                .changed()
            {
                self.error = None;
                if is_export(file_browser::input_path(&self.path)) {
                    self.profiles = false;
                    self.macros = true;
                }
            }
        }
    }
}

fn option(ui: &mut Ui, value: &mut bool, label: &str, detail: &str) {
    Frame::new()
        .fill(BG)
        .corner_radius(4)
        .inner_margin(12)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.checkbox(value, RichText::new(label).size(16.).color(INK));
            ui.indent(label, |ui| caption(ui, detail));
        });
}

impl App {
    pub(super) fn welcome_screen(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.welcome.take() else {
            return;
        };
        match dialog.show(ctx, self.load_error.as_deref()) {
            Action::None => {}
            Action::Read => {
                dialog.read(&self.library);
                ctx.request_repaint();
            }
            Action::Back => {
                dialog.pending = None;
                dialog.review = None;
                dialog.error = None;
            }
            Action::Done | Action::Skip => {
                self.finish_welcome();
                return;
            }
            Action::Save => {
                let review = dialog.review.as_ref().unwrap();
                if review.before != self.library {
                    dialog.error =
                        Some("Your library changed. Go back and review the import again.".into());
                } else if let Err(e) = self.commit_library(review.after.clone()) {
                    dialog.error = Some(format!("Could not save the import. {e:#}"));
                } else {
                    self.restore_imported_profiles(&review.before);
                    if review.before.macros.is_empty()
                        && !self.library.macros.is_empty()
                        && !self.dirty()
                    {
                        self.first_macro();
                    }
                    if self.finish_welcome() {
                        self.info("Import complete. Your selections were saved locally. Device settings are unchanged.");
                    }
                    return;
                }
            }
        }
        self.welcome = Some(dialog);
    }
}
