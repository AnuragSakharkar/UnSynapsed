use super::*;
use crate::catalog::display::{FAST, Target};

impl App {
    pub(super) fn open_raptor(&mut self, index: usize) {
        let Some(usb) = self.hardware.raptors.usb.get(index).cloned() else {
            return;
        };
        if self.pending.is_some()
            || self.confirmation.is_some()
            || self.writes.in_progress()
            || self.pair.busy()
        {
            self.info("Finish the current operation before switching monitors.");
            return;
        }
        self.send(Job::SelectRaptor(Target { usb }));
    }

    pub(super) fn raptor_selected(&mut self, target: Target) {
        let mut next = self.library.clone();
        let profiles = next.products.entry(FAST).or_default();
        select_profile(profiles, &target.usb);
        self.hardware.select_raptor(target);
        if next != self.library && !self.update_library(next) {
            self.go(Screen::Dashboard);
            return;
        }
        self.product.selected_catalog_profile();
        self.open_product(FAST);
    }
}
fn select_profile(profiles: &mut crate::product::Profiles, usb: &str) {
    let name = format!("Raptor USB {usb}");
    profiles.entries.entry(name.clone()).or_default();
    profiles.selected = name;
}

#[test]
fn raptor_profiles_do_not_share_edits() {
    let mut profiles = crate::product::Profiles::default();
    select_profile(&mut profiles, "1-1");
    let first = profiles.selected.clone();
    profiles
        .preferences
        .entry(first.clone())
        .or_default()
        .insert("test".into(), crate::product::Preference::Toggle(true));
    select_profile(&mut profiles, "1-2");
    assert_ne!(profiles.selected, first);
    assert!(!profiles.preferences.contains_key(&profiles.selected));
    select_profile(&mut profiles, "1-1");
    assert_eq!(profiles.selected, first);
    assert!(profiles.preferences[&first].contains_key("test"));
}
