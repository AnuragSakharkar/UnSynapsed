//! The keypad has two independent selectors. The profile chooses a bank,
//! then the action selects a map within that bank.
use super::*;
type Maps = BTreeMap<u8, String>;

pub(in crate::ui) fn editor(ui: &mut Ui, action: &mut MapAction, names: &Maps, hold: bool) {
    for step in MapAction::STEPS {
        ui.radio_value(action, step, step.label());
    }
    let target = match *action {
        MapAction::Select(id) | MapAction::Hold(id) => Some(id),
        _ => None,
    };
    if ui
        .add_enabled(
            !names.is_empty(),
            eframe::egui::RadioButton::new(target.is_some(), "Specific keymap"),
        )
        .clicked()
        && target.is_none()
        && let Some(id) = names.keys().next()
    {
        *action = MapAction::Select(*id)
    }
    if let Some(mut id) = target {
        let mut temporary = matches!(action, MapAction::Hold(_));
        let label = |id: &u8| {
            names.get(id).map_or_else(
                || format!("Keymap {id} · Missing"),
                |s| format!("{id} · {s}"),
            )
        };
        ComboBox::from_id_salt("which-map")
            .width(ui.available_width())
            .selected_text(label(&id))
            .show_ui(ui, |ui| {
                for &i in names.keys() {
                    ui.selectable_value(&mut id, i, label(&i));
                }
            });
        if hold {
            ui.checkbox(&mut temporary, "Switch back on release");
        }
        *action = if temporary && hold {
            MapAction::Hold(id)
        } else {
            MapAction::Select(id)
        };
    }
}

#[derive(Default)]
pub(super) struct Picker {
    slot: Option<u8>,
    choice: Option<MapAction>,
}
impl Picker {
    pub(super) fn changed(&self) -> bool {
        self.choice.is_some()
    }
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        profiles: Option<&crate::product::Profiles>,
        existing: Option<&Destination>,
    ) -> Option<Destination> {
        let pid = crate::catalog::onboard::joystick::PID;
        let Some(profiles) =
            profiles.filter(|p| p.keymaps.keys().any(|id| p.stored_slots.contains_key(id)))
        else {
            caption(ui, "Save a keypad map in Onboard profiles first.");
            return None;
        };
        let keys = profiles
            .keymaps
            .iter()
            .filter_map(|(id, maps)| Some((profiles.stored_slots.get(id)?, maps)))
            .collect::<Vec<_>>();
        if self.slot.is_none() {
            if let Some(Destination::Keymap { slot, action, .. }) = existing
                && keys.iter().any(|(k, _)| k.matches(slot))
            {
                self.slot = Some(slot.id);
                self.choice = Some(*action);
            } else {
                self.slot = keys
                    .iter()
                    .find(|(_, m)| m.values().any(|s| s == &profiles.selected))
                    .map(|(k, _)| k.id);
            }
        }
        let mut i = keys
            .iter()
            .position(|(s, _)| Some(s.id) == self.slot)
            .unwrap_or(0);
        let title = |i: usize| format!("Slot {} · {}", keys[i].0.id, keys[i].0.label);
        if keys.len() > 1 {
            ComboBox::from_id_salt("map-profile")
                .width(ui.available_width())
                .selected_text(title(i))
                .show_ui(ui, |ui| {
                    for n in 0..keys.len() {
                        if ui.selectable_value(&mut i, n, title(n)).changed() {
                            self.choice = None;
                        }
                    }
                });
        } else {
            caption(ui, title(0));
        }
        let (slot, names) = keys[i];
        self.slot = Some(slot.id);
        let mut action = self.choice.unwrap_or(MapAction::CycleUp);
        editor(ui, &mut action, names, true);
        if self.choice.is_some() || action != MapAction::CycleUp {
            self.choice = Some(action);
        }
        ui.separator();
        caption(
            ui,
            "UnSynapsed switches maps in the active standalone profile.",
        );
        let valid = match action {
            MapAction::Select(id) | MapAction::Hold(id) => names.contains_key(&id),
            _ => true,
        };
        primary(ui, "Use keymap", valid).then(|| Destination::Keymap {
            pid,
            slot: slot.clone(),
            action,
        })
    }
}
