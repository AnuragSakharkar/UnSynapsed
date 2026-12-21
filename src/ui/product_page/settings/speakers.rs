//! The first endpoint must belong to this USB product. Endpoint names are
//! for display only. Recheck both identities when the switch is pressed.
use super::*;
use eframe::egui;
type Choices = [Option<crate::catalog::levels::outputs::Key>; 2];
use crate::catalog::levels::outputs::{Action, List, Pair, ROUTE};
pub(super) const TITLE: &str = "Toggle PC Audio Devices";

pub(super) fn handles(p: &Product, name: &str) -> bool {
    name == TITLE && crate::catalog::levels::outputs::supported(p.pid)
}

fn picker(ui: &mut Ui, list: &List, pid: u16, form: &mut Form, profile: &str) {
    let old = match form.get(ROUTE) {
        Some(Preference::SpeakerPair(p)) if p.pid == pid => Some(*p),
        _ => None,
    };
    let mut matching = list.available.iter().filter(|item| item.pid == Some(pid));
    let unique = matching
        .next()
        .filter(|_| matching.next().is_none())
        .map(|item| item.key);
    let id = ui.id().with(("speaker-device", pid, profile, old));
    let [mut first, mut second] = ui
        .data(|d| d.get_temp::<Choices>(id))
        .unwrap_or([old.map(|p| p.first).or(unique), old.map(|p| p.second)]);
    let before = (first, second);
    for (i, title, out) in [
        (0, "USB speaker", &mut first),
        (1, "Switch playback to", &mut second),
    ] {
        ui.label(title);
        egui::ComboBox::from_id_salt(("sound-route", pid, i))
            .width(ui.available_width().min(360.))
            .truncate()
            .selected_text(out.map_or("Select device", |k| list.label(k)))
            .show_ui(ui, |ui| {
                for item in &list.available {
                    if (item.pid == Some(pid)) == (i == 0) {
                        ui.selectable_value(out, Some(item.key), &item.label);
                    }
                }
            });
    }
    if before != (first, second) {
        ui.data_mut(|d| d.insert_temp(id, [first, second]));
        if let (Some(first), Some(second)) = (first, second) {
            let p = Pair { pid, first, second };
            if p.active(list) {
                form.set(ROUTE.into(), Preference::SpeakerPair(p));
                ui.data_mut(|d| d.remove::<Choices>(id));
            }
        }
    }
}

impl App {
    pub(super) fn speaker_card(&mut self, ui: &mut Ui, p: &Product, form: &mut Form) {
        caption(
            ui,
            "Switch between these playback devices using the speaker button while UnSynapsed is running.",
        );
        if self.output_list().is_none() {
            self.refresh_speakers();
        }
        let mut usable = false;
        match self.output_list() {
            None => caption(ui, "Reading playback devices…"),
            Some(Err(e)) => caption(ui, e),
            Some(Ok(list)) => {
                caption(ui, format!("Playing through {}", list.label(list.active)));
                let list = list.clone();
                let profile = self
                    .library
                    .products
                    .get(&p.model)
                    .map(|s| s.selected.clone())
                    .unwrap_or_default();
                self.local_gesture(ui, p, form, |ui, form| {
                    picker(ui, &list, p.pid, form, &profile)
                });
                usable = matches!(form.saved.get(ROUTE),Some(Preference::SpeakerPair(pair)) if pair.pid==p.pid && pair.active(&list));
                if !list.available.iter().any(|o| o.pid == Some(p.pid)) {
                    caption(ui, "Connect the USB speaker and refresh playback devices.");
                } else if !usable {
                    caption(
                        ui,
                        "Choose a different connected device as the second output.",
                    );
                }
            }
        }
        let pair = match form.saved.get(ROUTE) {
            Some(Preference::SpeakerPair(pair)) if pair.valid() && pair.pid == p.pid => Some(*pair),
            _ => None,
        };
        let mut armed = pair.is_some_and(|k| self.authorized_speakers().contains(&k));
        let can_switch = usable && pair.is_some() && self.hardware.connected.contains(&p.pid);
        if ui
            .add_enabled(
                armed || can_switch,
                egui::Checkbox::new(&mut armed, "Use speaker button on this computer"),
            )
            .changed()
        {
            self.speaker_consent(p.pid, if armed { pair } else { None });
        }
        if !armed
            && self.authorized_speakers().iter().any(|k| k.pid == p.pid)
            && command(ui, "Disable all saved pairs for this speaker").clicked()
        {
            self.speaker_consent(p.pid, None);
        }
        if let Some(k) = pair
            && let Some(error) = self.speaker_listener_error(k)
        {
            caption(ui, error);
            if command(ui, "Retry speaker button").clicked() {
                self.retry_speaker(p.pid);
            }
        }
        ui.horizontal_wrapped(|ui| {
            if primary(ui, "Switch now", can_switch && self.pending.is_none())
                && let Some(k) = pair
            {
                self.send(Job::Speakers(Some(Action::Speaker(k))));
            }
            if command(ui, "Refresh devices").clicked() {
                self.refresh_speakers();
                self.retry_speaker(p.pid);
            }
        });
    }
}
