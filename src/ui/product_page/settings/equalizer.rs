mod stored;
use super::*;
use crate::catalog::{Change, Control, Value, speakers::Curve};
use crate::equalizer::Editor;

fn load_curve(eq: &mut Editor<'_>, live: Curve) -> bool {
    if !eq.select("", live.name()) {
        return false;
    }
    match live {
        Curve::Custom(g) => eq.set_curve(g.map(|n| (f32::from(n) / 10.).round() as i32).to_vec()),
        _ => {
            eq.reset();
            true
        }
    }
}
fn target(eq: &Editor<'_>, live: Curve) -> Option<Curve> {
    // Firmware presets are immutable. Editing a named curve uses the
    // custom bank without discarding the preset name in the local library.
    match (eq.title(), eq.changed()) {
        ("Game", false) => Some(Curve::Game),
        ("Music", false) => Some(Curve::Music),
        ("Movie", false) => Some(Curve::Movie),
        ("Custom", _) | ("Game" | "Music" | "Movie", true) => {
            let gains: [i32; 10] = eq.gains().try_into().ok()?;
            if gains.iter().any(|v| !(-6..=6).contains(v)) {
                return None;
            }
            let mut raw = gains.map(|n| (n * 10) as i8);
            if let Curve::Custom(before) = live {
                for (i, n) in before.into_iter().enumerate() {
                    if (f32::from(n) / 10.).round() as i32 == gains[i] {
                        raw[i] = n;
                    }
                }
            }
            Some(Curve::Custom(raw))
        }
        _ => None,
    }
}
fn use_device(eq: &mut Editor<'_>, live: Value) -> bool {
    match live {
        Value::SpeakerEq(v) => load_curve(eq, v),
        Value::MicEq(b) if eq.select("", b.name()) => {
            if let Some(g) = b.gains {
                eq.set_curve(g.map(i32::from).to_vec())
            } else {
                eq.reset();
                true
            }
        }
        Value::BandEq(b) if eq.select("", b.name()) => {
            if let Some(g) = b.gains {
                eq.set_curve(g.map(i32::from).to_vec())
            } else {
                eq.reset();
                true
            }
        }
        Value::HeadphoneEq(b) if eq.select("", b.name()) => {
            if let Some(g) = b.gains {
                eq.set_curve(g.map(i32::from).to_vec())
            } else {
                eq.reset();
                true
            }
        }
        _ => false,
    }
}
fn device_target(eq: &Editor<'_>, pid: u16, old: Value) -> Option<Value> {
    match old {
        Value::SpeakerEq(v) => target(eq, v).map(Value::SpeakerEq),
        Value::MicEq(_) => {
            crate::catalog::bands::mic::Bank::target(pid, eq.title(), eq.gains().try_into().ok()?)
                .map(Value::MicEq)
        }
        Value::BandEq(b) => b
            .target(pid, eq.title(), eq.gains().try_into().ok()?, eq.changed())
            .map(Value::BandEq),
        Value::HeadphoneEq(_) => {
            let levels: [i32; 10] = eq.gains().try_into().ok()?;
            if levels.iter().any(|n| !(-6..=6).contains(n)) {
                return None;
            }
            crate::catalog::valkyrie::Bank::named(pid, eq.title(), levels.map(|n| n as i8))
                .map(Value::HeadphoneEq)
        }
        _ => None,
    }
}
impl App {
    pub(super) fn equalizer_card(
        &mut self,
        ui: &mut Ui,
        p: &Product,
        form: &mut Form,
        section: &str,
        panel: &panels::Panel,
    ) {
        let Some(mut eq) = Editor::open(section, panel, |k| form.get(k)) else {
            return;
        };
        let control = if panel.title == Control::MicEq.label() {
            Control::MicEq
        } else {
            Control::PlaybackEq
        };
        let relevant = section == control.tab_for(p.pid)
            && panel.title == control.label()
            && p.controls.contains(&control);
        let online = relevant
            && self.hardware.selected == Some(p.pid)
            && self.hardware.connected.contains(&p.pid);
        let row = self
            .hardware
            .readings
            .iter()
            .find(|r| r.0 == control)
            .filter(|_| online);
        if let Some((_, Ok(Value::StoredEq(board)), _)) = row
            && !self.catalog_preview(p.pid)
        {
            let ready = self.hardware.reading.is_none()
                && self.pending.is_none()
                && self.confirmation.is_none();
            self.stored_eq(ui, p, form, eq, *board, ready);
            return;
        }
        let live = row.and_then(|(_, res, _)| match res {
            Ok(
                v @ (Value::SpeakerEq(_)
                | Value::HeadphoneEq(_)
                | Value::BandEq(_)
                | Value::MicEq(_)),
            ) => Some(*v),
            _ => None,
        });
        let ready = live.is_some()
            && !self.catalog_preview(p.pid)
            && self.hardware.reading.is_none()
            && self.pending.is_none()
            && self.confirmation.is_none();
        let mut from_device = false;
        let mut send = false;
        if let Some(live) = live {
            if !eq.preferences().keys().any(|k| form.get(k).is_some())
                || matches!(live,Value::SpeakerEq(Curve::Custom(_)) if eq.title()=="Custom" && !eq.changed())
                || matches!(live,Value::HeadphoneEq(b) if b.name()==eq.title() && b.gains.is_some() && !eq.changed())
                || matches!(live,Value::MicEq(b) if b.name()==eq.title() && b.gains.is_some() && !eq.changed())
                || matches!(live,Value::BandEq(b) if b.name()==eq.title() && b.gains.is_some() && !eq.changed())
            {
                use_device(&mut eq, live);
            }
            if let Value::BandEq(mut bank) = live
                && let Some(mut on) = bank.enabled
            {
                let response = ui
                    .add_enabled_ui(ready, |ui| field_switch(ui, &mut on, "Onboard EQ"))
                    .inner;
                if response.changed() && ready {
                    bank.enabled = Some(on);
                    self.send(Job::Change(Change {
                        pid: p.pid,
                        control,
                        previous: live,
                        next: Value::BandEq(bank),
                    }));
                    return;
                }
            }
            caption(ui, format!("On device · {}", live.display()));
            if matches!(live, Value::BandEq(_) | Value::MicEq(_))
                && device_target(&eq, p.pid, live).is_none()
            {
                caption(
                    ui,
                    "This preset is local. Select a device preset to change the onboard EQ.",
                );
            }
            if let Some(value) = device_target(&eq, p.pid, live)
                && value != live
            {
                ui.horizontal_wrapped(|ui| {
                    from_device = command(ui, "Use device curve").clicked();
                    send = primary(ui, "Write preview to device", ready);
                });
            }
        } else if relevant {
            if let Some((_, Err(e), _)) = row {
                caption(ui, e);
            }
            caption(
                ui,
                "Editing the local equalizer. Read the device to change its sound.",
            );
        } else if section == "Mic" && super::voice::has_preview(p) {
            caption(ui, "Listen to this equalizer in Mic Preview.");
        } else if section == "Sound" && crate::catalog::levels::surround::spatial::supported(p.pid)
        {
            caption(
                ui,
                "Listen to this equalizer in Demo or during local playback.",
            );
        } else {
            caption(
                ui,
                "Local profile only. This curve does not change your audio output.",
            );
        }
        let before = form.draft.clone();
        if from_device
            && let Some(live) = live
            && use_device(&mut eq, live)
        {
            for (name, value) in eq.preferences() {
                form.set(name, value);
            }
        }
        let chose_bank = ui
            .push_id((section, &panel.title), |ui| {
                if live.is_some() && !ready && !self.catalog_preview(p.pid) {
                    ui.disable();
                }
                form.equalizer(ui, &mut eq)
            })
            .inner;
        let profile = self.library.products.get(&p.model).map(|s| &s.selected);
        let id = ui
            .id()
            .with(("eq-gesture", p.pid, profile, section, &panel.title));
        // The read identity is part of the gesture. A device arriving during
        // an offline slider drag cannot turn its release into a write.
        let basis = live.filter(|_| ready);
        if let Some((start, _)) =
            hardware::completed_edit(ui, id, (before, basis), (form.draft.clone(), basis))
        {
            let changed = form
                .draft
                .iter()
                .filter(|(k, v)| start.get(*k) != Some(*v))
                .map(|(k, _)| k.clone())
                .collect::<Vec<_>>();
            if !self.save_completed_preferences(p, form, &changed) {
                return;
            }
            send = !from_device;
        }
        if ready
            && send
            && let Some(old) = live
            && let Some(value) = device_target(&eq, p.pid, old)
            && old != value
        {
            let value = match (old, value) {
                (Value::MicEq(a), Value::MicEq(b))
                    if a.name() != b.name() && (chose_bank || b.name() != "Custom") =>
                {
                    Value::MicEq(b.selection())
                }
                (Value::SpeakerEq(a), Value::SpeakerEq(Curve::Custom(_)))
                    if chose_bank && !matches!(a, Curve::Custom(_)) =>
                {
                    Value::SpeakerEq(Curve::RecallCustom)
                }
                (Value::BandEq(a), Value::BandEq(b)) if chose_bank && a.index != b.index => {
                    Value::BandEq(b.selection())
                }
                (Value::HeadphoneEq(a), Value::HeadphoneEq(b))
                    if chose_bank && a.index != b.index =>
                {
                    Value::HeadphoneEq(b.selection())
                }
                _ => value,
            };
            self.send(Job::Change(Change {
                pid: p.pid,
                control,
                previous: old,
                next: value,
            }));
        }
    }
}
impl Form {
    fn equalizer(&mut self, ui: &mut Ui, eq: &mut Editor<'_>) -> bool {
        let mut chose_bank = false;
        let start = (eq.mode, eq.index(), eq.gains().to_vec());
        if eq.spec.modes.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                for (i, group) in eq.spec.modes.iter().enumerate() {
                    ui.selectable_value(&mut eq.mode, i, &group.name);
                }
            });
        }
        chose_bank |= eq.mode != start.0;
        let group = eq.group();
        let selected = eq.index();
        if group.curves.len() <= 5 {
            let labels = group
                .curves
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>();
            if let Some(n) = option_strip(ui, &labels, selected) {
                chose_bank = true;
                eq.choose(n);
            }
        } else {
            ComboBox::from_id_salt(("eq", &group.name))
                .selected_text(eq.title())
                .width(196.)
                .show_ui(ui, |ui| {
                    for (i, (label, _)) in group.curves.iter().enumerate() {
                        if ui.selectable_label(eq.index() == i, label).clicked() {
                            chose_bank |= eq.index() != i;
                            eq.choose(i);
                        }
                    }
                });
        }
        chart(ui, eq);
        ui.horizontal_wrapped(|ui| {
            caption(ui, "Gain (dB)");
            if eq.changed() && command(ui, "Restore preset").clicked() {
                eq.reset();
            }
            if command(ui, "Reset bands").clicked() {
                eq.edit(vec![0; eq.bands.len()]);
            }
        });
        if (eq.mode, eq.index()) != (start.0, start.1) || eq.gains() != start.2 {
            for (name, value) in eq.preferences() {
                self.set(name, value);
            }
        }
        chose_bank
    }
}
fn chart(ui: &mut Ui, eq: &mut Editor<'_>) {
    let bands: Vec<_> = eq
        .bands
        .iter()
        .map(|f| (f.label.as_str(), f.min, f.max))
        .collect();
    let mut gains = eq.gains().to_vec();
    frequency_chart(ui, &bands, &mut gains);
    eq.edit(gains);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn room_presets_use_codes_and_an_edit_preserves_other_signed_tenths() {
        for pid in [0x570, 0x5a2, 0xf66] {
            let panel = panels::for_tab(pid, "Sound")
                .iter()
                .find(|p| p.title == "Audio Equalizer")
                .unwrap();
            let mut eq = Editor::open("Sound", panel, |_| None).unwrap();
            for preset in [
                Curve::Music,
                Curve::Game,
                Curve::Movie,
                Curve::Custom([-17; 10]),
            ] {
                assert!(load_curve(&mut eq, preset));
                assert_eq!(target(&eq, preset), Some(preset));
            }
            let mut gains = eq.gains().to_vec();
            gains[1] = 5;
            eq.edit(gains);
            let mut modified = [-17; 10];
            modified[1] = 50;
            assert_eq!(
                target(&eq, Curve::Custom([-17; 10])),
                Some(Curve::Custom(modified))
            );
            assert!(load_curve(&mut eq, Curve::Movie));
            eq.edit(vec![0; 10]);
            assert_eq!(target(&eq, Curve::Movie), Some(Curve::Custom([0; 10])));
        }
    }
}
