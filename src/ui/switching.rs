//! Shared selector for the device header, tray, shortcuts and linked games.
//! Selecting a stored slot never applies a local draft.
use super::*;
use crate::{
    catalog::{PRODUCTS, Product, onboard},
    worker::profiles::{Active, Switch, Switched},
};
use std::collections::VecDeque;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Origin {
    Manual,
    Shortcut(crate::studio::Output, String),
    Physical,
    Game(String),
    Restore,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Selection {
    pub model: u16,
    pub pid: u16,
    pub name: String,
    pub slot: Slot,
    pub from: Option<Slot>,
    pub origin: Origin,
}
#[derive(Default)]
pub(super) struct State {
    queue: VecDeque<Selection>,
    active: Option<Selection>,
    cycle: Option<(u16, bool)>,
    scene: Option<(Selection, std::time::Instant)>,
    pub(super) observed: std::collections::BTreeMap<u16, u8>,
    pub(super) identities: std::collections::BTreeMap<u16, Slot>,
    last_menu: Option<std::time::Instant>,
}

impl State {
    pub(super) fn observe(&mut self, pid: u16, id: u8, key: Option<Slot>) -> bool {
        let changed =
            self.observed.insert(pid, id) != Some(id) || self.identities.get(&pid) != key.as_ref();
        if let Some(key) = key.filter(|k| k.id == id) {
            self.identities.insert(pid, key);
        } else {
            self.identities.remove(&pid);
        }
        changed
    }
    pub(super) fn disconnect(&mut self, pid: u16) {
        self.observed.remove(&pid);
        self.identities.remove(&pid);
        self.queue.retain(|item| item.pid != pid);
        if self.scene.as_ref().is_some_and(|(s, _)| s.pid == pid) {
            self.scene = None;
        }
    }
}
pub(super) fn relative(choices: &[Selection], active: Slot, backward: bool) -> Option<Selection> {
    let first = choices.first()?;
    if choices.len() < 2
        || choices.windows(2).any(|w| {
            w[0].slot.id >= w[1].slot.id || w[0].pid != w[1].pid || w[0].model != w[1].model
        })
    {
        return None;
    }
    let i = choices.iter().position(|s| s.slot.matches(&active))?;
    let mut next = if backward {
        choices.get(i.wrapping_sub(1)).or_else(|| choices.last())?
    } else {
        choices.get(i + 1).unwrap_or(first)
    }
    .clone();
    next.from = Some(active);
    Some(next)
}
impl App {
    pub(super) fn cycle_profiles(&mut self, model: u16, backward: bool) {
        if self.pending.is_some() || self.switching_busy() {
            return;
        }
        let choices = self
            .stored_choices()
            .into_iter()
            .filter(|s| s.model == model)
            .collect::<Vec<_>>();
        if model == WIRED {
            if let Some(s) = self
                .current_mouse_slot()
                .and_then(|slot| relative(&choices, slot, backward))
            {
                self.request_switch(s);
            } else {
                self.info("Choose a stored profile before cycling.");
            }
        } else if let Some(first) = choices.first() {
            // A catalog page can be closed or monitoring another product.
            // Inspect the actual slot first. The switch will recheck it.
            self.send(Job::Memory(onboard::Request::Inspect(first.pid)));
            if self.pending.is_some() {
                self.switching.cycle = Some((first.pid, backward));
            }
        } else {
            self.info("Connect the device and store two profiles before cycling.");
        }
    }
    pub(super) fn finish_cycle(
        &mut self,
        pid: u16,
        result: &Result<onboard::Response, String>,
    ) -> bool {
        let Some((target, backward)) = self.switching.cycle.take() else {
            return false;
        };
        if target != pid {
            return false;
        }
        if self.hardware.selected == Some(pid) {
            self.hardware.readings.clear();
            self.product.invalidate_live();
        }
        match result {
            Ok(onboard::Response::Inventory(inv)) if inv.pid == pid && !inv.driver => {
                self.switching
                    .observe(pid, inv.active, inv.key(inv.active).ok());
                let choices = self
                    .stored_choices()
                    .into_iter()
                    .filter(|s| s.pid == pid && s.model != WIRED)
                    .collect::<Vec<_>>();
                if let Some(s) = inv
                    .key(inv.active)
                    .ok()
                    .and_then(|active| relative(&choices, active, backward))
                {
                    self.request_switch(s);
                } else {
                    self.info("Choose a linked onboard profile before cycling.");
                }
            }
            Err(e) => self.info(e),
            _ => self.info("Use Onboard profiles to enable standalone switching first."),
        }
        true
    }
    pub(super) fn mouse_selection(&self, index: usize) -> Option<Selection> {
        let profile = self.library.profiles.get(index)?;
        if !self.online || profile.target != Target::Mouse {
            return None;
        }
        let id = self
            .library
            .onboard
            .iter()
            .find_map(|(id, n)| (n == &profile.name).then_some(*id))?;
        Some(Selection {
            model: WIRED,
            pid: self.pid,
            name: profile.name.clone(),
            slot: self.library.mouse_slot(id)?,
            from: self.current_mouse_slot(),
            origin: Origin::Manual,
        })
    }

    pub(super) fn current_mouse_slot(&self) -> Option<Slot> {
        if !self.online {
            return None;
        }
        self.snap.active_key()
    }

    // A local profile can have copies in several slots. Keep the verified
    // active copy when selecting its name in the menu or a linked game.
    pub(super) fn catalog_profile_slot(&self, p: &Product, name: &str) -> Option<u8> {
        let links = &self.library.products.get(&p.model)?.onboard;
        self.linked_catalog_slot(p.pid)
            .filter(|id| links.get(id).is_some_and(|n| n == name))
            .or_else(|| links.iter().find_map(|(id, n)| (n == name).then_some(*id)))
    }

    pub(super) fn catalog_selection(&self, p: &Product, name: &str) -> Option<Selection> {
        if !self.hardware.connected.contains(&p.pid)
            || !(onboard::spec(p.pid).is_some_and(|s| s.slots > 1) || onboard::bluetooth(p.pid))
        {
            return None;
        }
        let set = self.library.products.get(&p.model)?;
        let id = self.catalog_profile_slot(p, name)?;
        let slot = if onboard::bluetooth(p.pid) {
            Slot::named(id, &format!("Profile {id}"))
        } else {
            set.stored_slots
                .get(&id)
                .filter(|s| s.id == id)
                .cloned()
                .unwrap_or_else(|| Slot::named(id, if id == 1 { "Default" } else { name }))
        };
        Some(Selection {
            model: p.model,
            pid: p.pid,
            name: name.into(),
            slot,
            from: None,
            origin: Origin::Manual,
        })
    }

    pub(super) fn choose_mouse(&mut self, index: usize) {
        if let Some(p) = self.mouse_selection(index) {
            self.request_switch(p);
        }
    }
    pub(super) fn select_catalog_profile(&mut self, p: &Product, name: &str) {
        if let Some(choice) = self.catalog_selection(p, name) {
            self.request_switch(choice);
            return;
        }
        if self.hardware.connected.contains(&p.pid)
            && let Some(profiles) = self.library.products.get(&p.model)
        {
            use crate::catalog::buttons::live::{Plan, Request};
            match Plan::manual(
                p,
                profiles,
                name,
                self.hardware.plates.get(&p.pid).copied(),
                self.active_catalog_slot(p.pid),
            ) {
                Ok(Some(plan)) => {
                    self.confirmation = Some(Job::LiveButtons(Request { plan, focus: None }));
                    return;
                }
                Err(e) => {
                    self.info(format!("{e:#}"));
                    return;
                }
                Ok(None) => {}
            }
        }
        self.load_catalog_editor(p, name, false);
    }
    pub(super) fn live_buttons_applied(&mut self, plan: crate::catalog::buttons::live::Plan) {
        if self.product.opened(plan.pid) {
            self.product.invalidate_live();
        }
        if let Some(name) = plan.selection() {
            self.load_catalog_editor(&PRODUCTS[&plan.pid], name, false);
            self.msg = format!(
                "{name} · {} live side button assignments verified",
                plan.len()
            );
        }
    }
    pub(super) fn preview_catalog_profile(&mut self, p: &Product, name: &str) {
        self.load_catalog_editor(p, name, true);
    }
    fn load_catalog_editor(&mut self, p: &Product, name: &str, edit_locally: bool) {
        let mut next = self.library.clone();
        let profiles = next.products.entry(p.model).or_default();
        if !profiles.entries.contains_key(name) {
            return;
        }
        profiles.selected = name.into();
        if next == self.library || self.update_library(next) {
            self.stop_playback(p.pid);
            self.product.preview = true;
            self.product.edit_locally = edit_locally;
            self.product.selected_catalog_profile();
        }
    }
    pub(super) fn follow_mouse_rules(&mut self) {
        self.games.manual(WIRED);
        self.switching.queue.retain(|s| s.model != WIRED);
        if self.online
            && self.linked_mouse()
            && let Some(key) = self.library.mouse_slot(self.snap.slot)
            && let Some(p) = self.selected_profile(Target::Mouse)
            && (p.smart
                || p.eco
                || (self.snap.hz.is_some()
                    && route(self.pid).paired().is_some()
                    && self.snap.hz != Some(p.hz)))
        {
            self.request_switch(Selection {
                model: WIRED,
                pid: self.pid,
                name: p.name.clone(),
                slot: key,
                from: self.current_mouse_slot(),
                origin: Origin::Physical,
            })
        }
    }
    pub(super) fn request_switch(&mut self, choice: Selection) {
        if self
            .switching
            .scene
            .as_ref()
            .is_some_and(|(s, _)| s.model == choice.model)
        {
            self.switching.scene = None;
        }
        if matches!(choice.origin, Origin::Manual | Origin::Shortcut(..)) {
            self.games.manual(choice.model);
        }
        self.switching.queue.retain(|s| s.model != choice.model);
        self.switching.queue.push_back(choice);
    }
    fn ticket(&self, s: &Selection) -> Option<Switch> {
        let mouse = s.model == WIRED;
        if s.origin == Origin::Restore && s.name.is_empty() && s.from.is_some() {
            return Some(Switch {
                pid: s.pid,
                target: s.slot.clone(),
                from: s.from.clone(),
                mouse,
                resume_only: false,
                rule: None,
            });
        }
        let rule = if mouse {
            if !self.online
                || self.pid != s.pid
                || self.library.onboard.get(&s.slot.id) != Some(&s.name)
                || !self.library.mouse_slot(s.slot.id)?.matches(&s.slot)
            {
                return None;
            }
            let saved = self
                .library
                .profiles
                .iter()
                .find(|p| p.target == Target::Mouse && p.name == s.name)?;
            Some(Box::new(saved.clone()))
        } else {
            let current = self.catalog_selection(PRODUCTS.get(&s.pid)?, &s.name)?;
            if current.model != s.model || !current.slot.matches(&s.slot) {
                return None;
            }
            None
        };
        Some(Switch {
            pid: s.pid,
            target: s.slot.clone(),
            from: s.from.clone(),
            mouse,
            resume_only: s.origin == Origin::Physical,
            rule,
        })
    }
    pub(super) fn switching_busy(&self) -> bool {
        self.switching.cycle.is_some()
            || !self.switching.queue.is_empty()
            || self.switching.active.is_some()
    }
    fn poll_profile_lighting(&mut self, ctx: &Context) {
        let Some((s, since)) = self.switching.scene.as_ref() else {
            return;
        };
        if self.closing || self.stopped || since.elapsed() > Duration::from_secs(4) {
            self.switching.scene = None;
            return;
        }
        if !self.scene_ready() {
            ctx.request_repaint_after(Duration::from_millis(75));
            return;
        }
        let matched = if s.model == WIRED {
            self.pid == s.pid
                && self
                    .current_mouse_slot()
                    .is_some_and(|actual| s.slot.matches(&actual))
        } else {
            self.hardware.connected.contains(&s.pid)
                && self.linked_catalog_slot(s.pid) == Some(s.slot.id)
                && self
                    .switching
                    .identities
                    .get(&s.pid)
                    .is_some_and(|actual| s.slot.matches(actual))
        };
        let Some((s, _)) = self.switching.scene.take() else {
            return;
        };
        if matched && let Origin::Shortcut(target, title) = s.origin {
            self.play_profile_scene(target, title);
        }
    }
    pub(super) fn poll_switches(&mut self, ctx: &Context) {
        self.poll_profile_lighting(ctx);
        if self.closing
            || self.stopped
            || self.switching.queue.is_empty()
            || self.assignment_pending()
        {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        if self.pending.is_some()
            || self.recorder.is_some()
            || self.writes.in_progress()
            || self.confirmation.is_some()
            || self.onboard.is_some()
            || self.macro_update_open()
            || self.import_modal()
            || self.profile_removal.is_some()
            || self.profile_name.is_some()
            || self.pair.busy()
            || self.updates.modal()
            || ctx.input(|i| i.pointer.primary_down())
        {
            return;
        }
        let Some(s) = self.switching.queue.pop_front() else {
            return;
        };
        if self.games.still_requested(&s) {
            self.begin_switch(s);
        }
    }
    pub(super) fn begin_switch(&mut self, s: Selection) {
        if !self.save_profile_edits() {
            return;
        }
        let Some(ticket) = self.ticket(&s) else {
            if s.origin != Origin::Physical {
                self.info("The profile or device changed. Choose a stored profile again.");
            }
            return;
        };
        self.send(Job::Switch(ticket));
        if self.pending.is_some() {
            self.msg = format!("Switching to “{}”…", s.name);
            self.switching.active = Some(s);
        }
    }
    pub(super) fn switched(&mut self, result: Result<Switched, String>) {
        let Some(s) = self.switching.active.take() else {
            return;
        };
        let result = match result {
            Ok(r) => r,
            Err(e) => {
                self.msg = e.clone();
                if s.origin != Origin::Physical {
                    self.info(e);
                }
                return;
            }
        };
        if !s.slot.matches(&result.selected) {
            self.info("The active slot did not match the requested profile.");
            return;
        }
        if result.selected != result.previous
            && matches!(s.origin, Origin::Game(_) | Origin::Restore)
        {
            self.studio.switching();
        }
        self.games.confirmed(&s, &result);
        let mut next = self.library.clone();
        match result.active {
            Active::Mouse(snap) => {
                if !self.online || self.pid != s.pid {
                    return;
                }
                if matches!(s.origin, Origin::Manual | Origin::Shortcut(..))
                    && next.onboard.get(&s.slot.id) == Some(&s.name)
                {
                    next.selected.insert(Target::Mouse, s.name.clone());
                    next.stored_slots.insert(s.slot.id, result.selected.clone());
                }
                if next != self.library {
                    self.update_library(next);
                }
                self.slot_changed(*snap);
            }
            Active::Catalog(inv) => {
                if let Some(set) = next.products.get_mut(&s.model)
                    && set.onboard.get(&s.slot.id) == Some(&s.name)
                    && set.entries.contains_key(&s.name)
                {
                    set.selected = s.name.clone();
                    set.stored_slots.insert(s.slot.id, result.selected.clone());
                }
                if next != self.library {
                    self.update_library(next);
                }
                if self.product.opened(s.pid) {
                    self.product.preview = false;
                    self.product.edit_locally = false;
                    self.product.selected_catalog_profile();
                }
                self.catalog_slot(s.pid, inv.active, inv.key(inv.active).ok());
                self.hardware.queue_read(s.pid);
            }
        }
        self.msg = format!(
            "{} · Active in slot {}",
            if s.name.is_empty() {
                &result.selected.label
            } else {
                &s.name
            },
            result.selected.id
        );
        if matches!(s.origin, Origin::Shortcut(..))
            && !self
                .switching
                .queue
                .iter()
                .any(|queued| queued.model == s.model)
        {
            self.switching.scene = Some((s, std::time::Instant::now()));
        }
    }
}

impl App {
    pub(super) fn tray_choices(&mut self) {
        use crate::tray::Item;
        let Some(tray) = &self.tray else { return };
        if let Some(choice) = tray.take_item() {
            if let Some(key) = choice.key {
                if let Some(selection) = self.stored_choices().into_iter().find(|s| {
                    (s.pid == choice.pid
                        || (s.model == WIRED && matches!(choice.pid, WIRED | DONGLE)))
                        && s.slot == key
                        && s.name == choice.title
                }) {
                    self.request_switch(selection);
                } else {
                    self.msg = "Tray selection expired. Reopen the menu.".into();
                }
            } else if choice.pid == WIRED || choice.pid == DONGLE {
                self.go(Screen::Customize);
            } else if choice.pid == DOCK {
                self.go(Screen::Pairing);
            } else if self.hardware.connected.contains(&choice.pid) {
                self.open_product(choice.pid);
            }
        }
        if self
            .switching
            .last_menu
            .is_some_and(|t| t.elapsed() < Duration::from_millis(500))
        {
            return;
        }
        self.switching.last_menu = Some(std::time::Instant::now());
        let mut items = vec![];
        let choices = self.stored_choices();
        for pid in self.hardware.connected_models() {
            let Some(p) = PRODUCTS.get(&pid) else {
                continue;
            };
            let mouse = matches!(pid, WIRED | DONGLE) && self.online;
            let charge = if mouse {
                self.snap.battery.map(|n| (n, self.snap.charging))
            } else {
                self.hardware.catalog_charge(pid)
            };
            let mut device = p.name.to_string();
            if let Some((level, charging)) = charge {
                device.push_str(&format!(
                    " · {level}%{}",
                    if charging { " · Charging" } else { "" }
                ));
            }
            let connection = if mouse { self.pid } else { pid };
            let active = if mouse {
                Some(self.snap.slot)
            } else {
                self.linked_catalog_slot(pid)
            };
            items.push(Item {
                pid,
                device: device.clone(),
                title: "Open device".into(),
                checked: false,
                key: None,
            });
            for s in choices
                .iter()
                .filter(|s| s.pid == connection && (s.model == WIRED) == mouse)
            {
                items.push(Item {
                    pid,
                    device: device.clone(),
                    title: s.name.clone(),
                    key: Some(s.slot.clone()),
                    checked: active == Some(s.slot.id),
                });
            }
        }
        if let Some(t) = &self.tray {
            t.set_items(items);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pick(id: u8) -> Selection {
        let name = format!("Game {id}");
        Selection {
            model: 10,
            pid: 11,
            slot: Slot::named(id, &name),
            name,
            from: None,
            origin: Origin::Manual,
        }
    }
    #[test]
    fn selecting_a_profile_with_two_copies_preserves_the_verified_active_slot() {
        let mut app = App::workspace(&Context::default());
        let p = &PRODUCTS[&0x0a74];
        app.hardware.connected.push(p.pid);
        let set = app.library.products.entry(p.model).or_default();
        let name = set.selected.clone();
        for id in [1, 4] {
            set.link_slot(id, None, name.clone());
            set.stored_slots
                .insert(id, Slot::named(id, &format!("Profile {id}")));
        }
        let fourth = set.stored_slots[&4].clone();
        app.switching.observe(p.pid, 4, Some(fourth.clone()));
        assert_eq!(app.catalog_selection(p, &name).unwrap().slot, fourth);
        app.switching
            .observe(p.pid, 4, Some(Slot::named(4, "Other")));
        assert_eq!(app.catalog_selection(p, &name).unwrap().slot.id, 1);
    }
    #[test]
    fn relative_selection_wraps_across_linked_slots_and_rejects_stale_or_ambiguous_devices() {
        let mut choices = [pick(1), pick(3), pick(5)];
        for (from, back, to) in [(5, false, 1), (1, true, 5), (1, false, 3), (5, true, 3)] {
            let s = relative(&choices, pick(from).slot, back).unwrap();
            assert_eq!(s.slot.id, to);
            assert_eq!(s.from, Some(pick(from).slot));
        }
        assert!(relative(&choices, pick(4).slot, false).is_none());
        assert!(relative(&choices, Slot::named(1, "Other"), false).is_none());
        choices[1].pid = 12;
        assert!(relative(&choices, pick(1).slot, false).is_none());
    }
}
