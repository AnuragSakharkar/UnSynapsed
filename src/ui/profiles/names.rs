//! Local names are aliases. Renaming a profile cannot rename or replace
//! a device slot. Keep the identity we last verified, including legacy slots.
use super::*;
use anyhow::{Context as _, Result, ensure};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    New,
    Duplicate,
    Rename,
}
impl Action {
    fn label(self) -> &'static str {
        match self {
            Self::New => "New",
            Self::Duplicate => "Duplicate",
            Self::Rename => "Rename",
        }
    }
}
pub(in crate::ui) struct Dialog {
    group: Group,
    old: String,
    op: Action,
    name: String,
    error: String,
    focus: bool,
}

impl Group {
    fn contains(self, lib: &Library, name: &str) -> bool {
        match self {
            Self::Dedicated(t) => lib
                .profiles
                .iter()
                .any(|p| p.target == t && p.name.eq_ignore_ascii_case(name)),
            Self::Catalog(m) => lib
                .products
                .get(&m)
                .is_some_and(|set| set.entries.keys().any(|n| n.eq_ignore_ascii_case(name))),
        }
    }
    fn change(self, lib: &mut Library, op: Action, old: &str, name: &str) -> Result<()> {
        ensure!(
            !name.trim().is_empty()
                && !name.chars().any(char::is_control)
                && name.chars().count() <= 128,
            "Use a name with 1 to 128 characters."
        );
        ensure!(
            !Profile::reserved_name(name),
            "That name identifies live settings. Choose another name."
        );
        let rename = op == Action::Rename;
        ensure!(
            !self.contains(lib, name) || (rename && old.eq_ignore_ascii_case(name) && old != name),
            "That profile already exists for this device."
        );
        match self {
            Self::Dedicated(t) => {
                let mut p = if op == Action::New {
                    Profile {
                        target: t,
                        ..Profile::default()
                    }
                } else {
                    lib.named_editor_mut(t, old)?.clone()
                };
                p.name = name.into();
                if rename {
                    *lib.named_editor_mut(t, old)? = p;
                    if let Some(selected) = lib.selected.get_mut(&t).filter(|n| *n == old) {
                        *selected = name.into();
                    }
                    if t == Target::Mouse {
                        for (&id, n) in &mut lib.onboard {
                            if n == old {
                                lib.stored_slots.entry(id).or_insert_with(|| {
                                    Slot::named(id, if id == 1 { "Default" } else { old })
                                });
                                *n = name.into();
                            }
                        }
                    }
                } else {
                    lib.profiles.push(p);
                }
            }
            Self::Catalog(m) => {
                let set = lib
                    .products
                    .get_mut(&m)
                    .context("This device no longer has a local profile.")?;
                if op == Action::New {
                    set.entries.insert(name.into(), Default::default());
                } else {
                    ensure!(
                        set.entries.contains_key(old),
                        "This profile was removed. Reopen Profiles."
                    );
                    let selected = std::mem::replace(&mut set.selected, old.into());
                    set.copy_active(name.into(), rename);
                    if !rename || selected != old {
                        set.selected = selected;
                    }
                }
            }
        }
        Ok(())
    }
}
impl Dialog {
    fn new(group: Group, old: &str, op: Action, lib: &Library) -> Self {
        let base = if op == Action::New {
            "New profile"
        } else {
            old
        };
        let mut name = base.to_owned();
        if op != Action::Rename {
            let mut i = 1;
            while group.contains(lib, &name) {
                name = format!("{base} ({i})");
                i += 1;
            }
        }
        Self {
            group,
            op,
            old: old.into(),
            name,
            error: String::new(),
            focus: true,
        }
    }
    pub(super) fn actions(
        ui: &mut Ui,
        group: Group,
        old: &str,
        lib: &Library,
        dialog: &mut Option<Dialog>,
    ) {
        for op in [Action::Rename, Action::Duplicate] {
            if small(ui, op.label()).clicked() {
                *dialog = Some(Self::new(group, old, op, lib));
            }
        }
    }
}
impl App {
    pub(in crate::ui) fn profile_actions(&mut self, ui: &mut Ui, target: Target) {
        let group = Group::Dedicated(target);
        let old = self.profile_label(target).to_owned();
        ui.horizontal_wrapped(|ui| {
            for op in [Action::New, Action::Duplicate, Action::Rename] {
                if (op == Action::New || group.contains(&self.library, &old))
                    && command(ui, op.label()).clicked()
                {
                    self.desk.more = false;
                    self.profile_name = Some(Dialog::new(group, &old, op, &self.library));
                }
            }
            self.profile_file_buttons(ui, Some(if target == Target::Dock { DOCK } else { WIRED }));
        });
    }
    pub(in crate::ui) fn profile_name_dialog(&mut self, ctx: &eframe::egui::Context) {
        if self.desk.message.is_some() {
            return;
        }
        let Some(mut d) = self.profile_name.take() else {
            return;
        };
        let mut submit = false;
        let mut close = false;
        let response = Modal::new(Id::new("local-profile-name")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 70.).clamp(240., 414.));
            heading(ui, &format!("{} profile", d.op.label()));
            let edit = ui.add(TextEdit::singleline(&mut d.name).desired_width(f32::INFINITY));
            if std::mem::take(&mut d.focus) {
                edit.request_focus();
            }
            caption(
                ui,
                match d.op {
                    Action::Rename => "Changes the local name. Linked slots and macros stay connected.",
                    Action::Duplicate => {
                        "Copies the settings and assignments locally. Both profiles use the same macro library."
                    }
                    Action::New => "Creates a local profile. Use Onboard profiles to store it on the device.",
                },
            );
            if !d.error.is_empty() {
                ui.colored_label(Color32::LIGHT_RED, &d.error);
            }
            ui.horizontal_wrapped(|ui| {
                close = command(ui, "Cancel").clicked();
                submit = self.pending.is_none()
                    && (primary(ui, d.op.label(), !d.name.trim().is_empty())
                        || (edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))));
            });
        });
        if close || response.should_close() {
            return;
        }
        if submit && self.save_profile_edits() {
            let name = d.name.trim().to_owned();
            let mut next = self.library.clone();
            match d.group.change(&mut next, d.op, &d.old, &name) {
                Err(e) => d.error = e.to_string(),
                Ok(()) if self.update_library(next) => {
                    match d.group {
                        Group::Dedicated(t) => {
                            if d.op == Action::Rename {
                                self.follow_mouse_settings(t, &d.old, Some(&name));
                                if t == Target::Mouse {
                                    self.follow_key_link(WIRED, &d.old, Some(&name));
                                } else if t == Target::Dock {
                                    self.follow_key_link(DOCK, &d.old, Some(&name));
                                }
                                let draft = if t == Target::Dock {
                                    &mut self.desk.dock
                                } else {
                                    &mut self.p
                                };
                                if draft.name == d.old {
                                    draft.name.clone_from(&name);
                                }
                                if let Some(n) = self.save_as.get_mut(&t).filter(|n| **n == d.old) {
                                    n.clone_from(&name);
                                }
                            } else {
                                let i = self
                                    .library
                                    .profiles
                                    .iter()
                                    .position(|p| p.target == t && p.name == name);
                                if i.is_some() {
                                    self.load_profile(t, i);
                                }
                            }
                        }
                        Group::Catalog(model) => {
                            if d.op == Action::Rename {
                                self.product.renamed_profile(model, &d.old, &name);
                                self.follow_key_link(model, &d.old, Some(&name));
                            }
                        }
                    }
                    self.msg = format!("Saved “{name}” on this computer.");
                    return;
                }
                Ok(()) => {}
            }
        }
        self.profile_name = Some(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rename_preserves_firmware_identity_and_duplicate_gets_no_slot() {
        let mut lib = Library::default();
        for t in [Target::Mouse, Target::Dock] {
            let p = Profile {
                target: t,
                name: "Desk".into(),
                ..Default::default()
            };
            lib.profiles.push(p);
            lib.selected.insert(t, "Desk".into());
        }
        lib.onboard.insert(2, "Desk".into());
        let group = Group::Dedicated(Target::Mouse);
        group
            .change(&mut lib, Action::Rename, "Desk", "Office")
            .unwrap();
        assert_eq!(lib.mouse_slot(2).unwrap().label, "Desk");
        assert_eq!(lib.onboard[&2], "Office");
        assert_eq!(lib.selected[&Target::Mouse], "Office");
        assert_eq!(lib.selected[&Target::Dock], "Desk");
        group
            .change(&mut lib, Action::Duplicate, "Office", "Second")
            .unwrap();
        assert_eq!(lib.onboard.len(), 1);
        assert_eq!(lib.profiles[2].name, "Second");
        assert!(
            group
                .change(&mut lib, Action::Rename, "Second", "OFFICE")
                .is_err()
        );
        assert!(group.change(&mut lib, Action::New, "", "On mouse").is_err());
    }
    #[test]
    fn renaming_an_inactive_catalog_profile_preserves_alias_and_selection() {
        let mut lib = Library::default();
        let model = 7;
        let p = lib.products.entry(model).or_default();
        p.entries.insert("Away".into(), Default::default());
        p.link_slot(2, Some(1), "Away".into());
        Group::Catalog(model)
            .change(&mut lib, Action::Rename, "Away", "Play")
            .unwrap();
        let p = &lib.products[&model];
        assert_eq!(p.stored_slots[&2].label, "Away");
        assert_eq!(p.keymaps[&2][&1], "Play");
        assert_eq!(p.selected, "Default");
    }
}
