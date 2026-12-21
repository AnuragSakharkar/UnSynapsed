//! Exact-program links for keyboards with no onboard slots. Links are
//! preferences. Permission to run an action belongs only to this session.
use super::*;
use crate::{
    game_keys::assignments,
    games::{Game, LocalKeys},
    product::Profiles,
};
use anyhow::{Context as _, Result, ensure};
use std::collections::BTreeSet;

fn plan(
    p: &Product,
    profile: &str,
    set: &Profiles,
    macros: &[crate::bindings::Sequence],
) -> Result<Config> {
    ensure!(
        assignments::supported(p) && set.entries.contains_key(profile),
        "Choose a local input profile"
    );
    let mut selected = set.clone();
    selected.selected = profile.into();
    let c = Config::reviewed(p, Some(&selected), macros)?;
    ensure!(
        c.travel.is_none(),
        "Test analogue assignments on the device page"
    );
    ensure!(!c.empty(), "Save a key assignment or gaming rule first");
    Ok(c)
}

fn follow(game: &mut Game, model: u16, old: &str, new: Option<&str>) {
    for slot in [&mut game.keyboard, &mut game.mouse] {
        if let Some(link) = slot.as_mut()
            && link.model == model
            && link.profile == old
        {
            if let Some(new) = new {
                link.profile = new.into()
            } else {
                *slot = None;
            }
        }
    }
}

impl App {
    pub(in crate::ui) fn follow_key_link(&mut self, model: u16, old: &str, new: Option<&str>) {
        let mut games = self.game_links().clone();
        for game in games.values_mut() {
            follow(game, model, old, new);
        }
        if &games != self.game_links() && !self.save_game_links(games) {
            self.info("The profile changed. Check its links in Linked Games.");
        }
    }
    pub(in crate::ui) fn linkable_keys(&self, mouse: bool) -> Vec<LocalKeys> {
        let mut result = Vec::new();
        for (&model, set) in &self.library.products {
            if PRODUCTS.get(&model).is_some_and(|p| {
                if mouse {
                    assignments::mouse(p)
                } else {
                    assignments::board(p)
                }
            }) {
                for profile in set.entries.keys() {
                    result.push(LocalKeys {
                        model,
                        profile: profile.clone(),
                    });
                }
            }
        }
        result
    }
    fn input_plan(&self, key: &LocalKeys, mouse: bool) -> Result<(u16, Config)> {
        let mut ready = self
            .hardware
            .connected
            .iter()
            .filter_map(|pid| PRODUCTS.get(pid))
            .filter(|p| p.model == key.model);
        let p = ready.next().context(if mouse {
            "Connect the mouse first"
        } else {
            "Connect the keyboard first"
        })?;
        ensure!(
            assignments::mouse(p) == mouse,
            "Choose a matching device profile"
        );
        ensure!(ready.next().is_none(), "Keep one connection to this device");
        ensure!(
            !self.playback.contains_key(&p.pid),
            "Stop the other input session first"
        );
        let set = self
            .library
            .products
            .get(&key.model)
            .context("Choose another profile")?;
        let config = plan(p, &key.profile, set, &self.library.macros)?;
        if let Some(label) = self.conflicting_shortcut(&config) {
            anyhow::bail!("Disable the global shortcut {label} first")
        }
        Ok((p.pid, config))
    }
    fn linked_plan(&self, game: &Game) -> Result<(u16, Config)> {
        match (&game.keyboard, &game.mouse) {
            (Some(k), Some(m)) => {
                let (pid, keyboard) = self.input_plan(k, false)?;
                let (_, mouse) = self.input_plan(m, true)?;
                Ok((pid, keyboard.with_mouse(mouse)?))
            }
            (Some(k), None) => self.input_plan(k, false),
            (None, Some(m)) => self.input_plan(m, true),
            _ => anyhow::bail!("Choose an input profile first"),
        }
    }
    fn armed_key_link(&self, s: &Session) -> bool {
        let Some(g) = self
            .game_links()
            .get(&s.game)
            .filter(|g| !g.removed && g.program.as_ref() == Some(&s.path))
        else {
            return false;
        };
        self.linked_plan(g)
            .is_ok_and(|(pid, c)| pid == s.pid && s.config == c)
    }
    fn linked_permitted(&self) -> bool {
        self.game_keys.armed.is_none()
            && self.game_keys.tester.is_none()
            && self.recorder.is_none()
            && self.editor.game_take.is_none()
            && !self.closing
            && !self.stopped
    }
    pub(super) fn poll_linked_keys(&mut self, ctx: &Context) {
        if self.game_keys.linked.is_empty() {
            return;
        }
        let delay = Duration::from_millis(120);
        ctx.request_repaint_after(delay);
        let enabled = self.linked_permitted();
        if enabled && self.game_keys.check.is_some_and(|t| t.elapsed() < delay) {
            return;
        }
        self.game_keys.check = Some(Instant::now());
        let sessions = std::mem::take(&mut self.game_keys.linked);
        for mut s in sessions {
            if !enabled || !self.armed_key_link(&s) {
                if let Err(e) = s.stop() {
                    self.info(format!("Local key playback stopped. {e:#}"))
                }
            } else if let Err(e) = s.poll() {
                self.info(format!("Local key playback stopped. {e:#}"))
            } else {
                self.game_keys.linked.push(s);
            }
        }
    }
    pub(super) fn linked_key_status(&mut self, ui: &mut Ui) {
        let mut drop = None;
        for (i, s) in self.game_keys.linked.iter().enumerate() {
            let title = self
                .game_links()
                .get(&s.game)
                .map_or(s.game.as_str(), |g| g.title(&s.game));
            ui.push_id(("active-keys", i), |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(
                        GREEN,
                        format!(
                            "{} · {} · {}",
                            title,
                            s.profile,
                            if s.active() {
                                "On"
                            } else {
                                "Waiting for focus"
                            }
                        ),
                    );
                    if command(ui, "Stop").clicked() {
                        drop = Some(i);
                    }
                });
            });
        }
        if let Some(i) = drop
            && let Err(e) = self.game_keys.linked.remove(i).stop()
        {
            self.info(format!("Keyboard session ended. {e:#}"));
        }
    }
    pub(in crate::ui) fn linked_key_panel(&mut self, ui: &mut Ui) {
        if !self.linked_permitted() {
            return;
        }
        self.linked_key_status(ui);
        let waiting: Vec<_> = self
            .game_links()
            .iter()
            .filter(|(_, g)| !g.removed && g.local_inputs().next().is_some())
            .filter_map(|(id, g)| {
                Some((
                    id.clone(),
                    g.title(id).to_owned(),
                    g.clone(),
                    g.program.clone()?,
                ))
            })
            .filter(|(_, _, _, path)| {
                !self
                    .game_keys
                    .linked
                    .iter()
                    .any(|s| crate::games::same_path(&s.path, path))
            })
            .collect();
        if waiting.is_empty() {
            return;
        }
        let mut occupied = BTreeSet::new();
        CollapsingHeader::new(format!("Local input profiles  ·  {}", waiting.len()))
            .id_salt("review-inputs")
            .show(ui, |ui| {
                caption(
                    ui,
                    "Review the inputs for each program. Editing a rule or closing the app ends the session.",
                );
                for (id, title, game, path) in waiting {
                    if !occupied.insert(path.clone()) {
                        continue;
                    }
                    ui.push_id(("linked-input", &id), |ui| {
                        ui.separator();
                        ui.label(RichText::new(title).strong());
                        caption(ui, path.display().to_string());
                        for key in game.local_inputs() {
                            ui.label(format!(
                                "{}   ·   {}",
                                super::super::games::device_name(key.model),
                                key.profile
                            ));
                        }
                        let (pid, c) = match self.linked_plan(&game) {
                            Ok(v) => v,
                            Err(e) => {
                                caption(ui, e.to_string());
                                return;
                            }
                        };
                        caption(ui, c.warning(game.mouse.is_some()));
                        caption(ui, "Games using raw input may ignore these mappings.");
                        for desc in c.assigned() {
                            ui.label(desc);
                        }
                        for pair in &c.pairs {
                            ui.label(format!(
                                "Snap Tap   {} + {}",
                                crate::bindings::key_name(pair[0]),
                                crate::bindings::key_name(pair[1])
                            ));
                        }
                        #[cfg(windows)]
                        if let Some(desc) = c.blocked_labels() {
                            ui.label(format!("Disabled    {desc}"));
                        }
                        for skip in c.skipped() {
                            caption(ui, format!("Skipped    {skip}"));
                        }
                        if command(ui, "Enable for this session").clicked() {
                            let name = game
                                .local_inputs()
                                .map(|k| k.profile.as_str())
                                .collect::<Vec<_>>()
                                .join(" + ");
                            match Session::new(pid, name, id.clone(), path, c, &self.worker) {
                                Ok(s) => self.game_keys.linked.push(s),
                                Err(e) => self.info(format!("Could not enable local inputs. {e:#}")),
                            }
                        }
                    });
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_profile_can_be_played_without_changing_the_desktop_selection() -> Result<()> {
        let mut set = Profiles::default();
        let name = set.selected.clone();
        set.copy_active("Racing".into(), false);
        set.selected = name;
        set.entries.get_mut("Racing").unwrap()[0].insert(
            "KEY_A".into(),
            crate::product::Assignment {
                binding: Binding::new(ActionKind::Disabled),
                name: None,
            },
        );
        let p = &PRODUCTS[&0x203];
        assert!(plan(p, "Racing", &set, &[])?.uses(4));
        assert!(plan(p, &set.selected, &set, &[]).is_err());
        assert_ne!(set.selected, "Racing");
        Ok(())
    }
    #[test]
    fn links_require_a_path_and_track_only_matching_renames() {
        let key = LocalKeys {
            model: 0x203,
            profile: "Racing".into(),
        };
        let mut g = Game {
            keyboard: Some(key.clone()),
            ..Default::default()
        };
        assert!(!g.valid("race"));
        g.program = Some(std::env::temp_dir().join("race"));
        assert!(g.valid("race"));
        assert!(g.linked());
        follow(&mut g, 0x209, "Racing", None);
        assert_eq!(g.keyboard, Some(key));
        follow(&mut g, 0x203, "Racing", Some("Driving"));
        assert_eq!(g.keyboard.as_ref().unwrap().profile, "Driving");
        follow(&mut g, 0x203, "Driving", None);
        assert!(!g.linked());
    }
}
