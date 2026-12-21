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
        self.hardware.select_raptor(target);
        self.open_product(FAST);
    }
}

#[test]
fn opening_raptor_cards_preserves_the_active_profile_and_library() {
    let mut app = App::workspace(&Context::default());
    let profiles = app.library.products.entry(FAST).or_default();
    profiles
        .entries
        .insert("Evening".into(), Default::default());
    profiles.selected = "Evening".into();
    let before = app.library.clone();
    for usb in ["1-1", "1-2", "1-1"] {
        app.raptor_selected(Target { usb: usb.into() });
        assert_eq!(app.library, before);
        assert!(app.page == Screen::Product);
        assert_eq!(app.hardware.raptor.as_ref().unwrap().usb, usb);
    }
}
