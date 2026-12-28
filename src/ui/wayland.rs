//! Share USB source identity and labels between the recorder and the
//! optional device-specific shortcut session. Never persist an arrival.
use super::*;
use crate::catalog::{PRODUCTS, onboard::local::physical::record::Sources, units::Unit};

pub(super) fn input_choice(
    ui: &mut Ui,
    label: &str,
    selected: &mut Option<Unit>,
    choices: &[(Unit, String)],
) {
    let shown = selected.map_or(tr("None"), |unit| {
        choices
            .iter()
            .find(|(u, _)| *u == unit)
            .map_or(tr("Device unavailable"), |(_, name)| name.as_str())
    });
    ui.label(label);
    ComboBox::from_id_salt(("wayland-input", label))
        .width(218.)
        .truncate()
        .selected_text(shown)
        .show_ui(ui, |ui| {
            ui.selectable_value(selected, None, tr("None"));
            for (unit, name) in choices {
                ui.selectable_value(selected, Some(*unit), name);
            }
        })
        .response
        .on_hover_text(shown);
}

pub(super) fn receiver_notice(ui: &mut Ui, sources: impl IntoIterator<Item = Option<Unit>>) {
    if sources.into_iter().flatten().any(Sources::receiver) {
        caption(
            ui,
            tr("Any device on this receiver can send the selected inputs."),
        );
    }
}
impl App {
    pub(super) fn usb_inputs(&self, mouse: bool) -> Vec<(Unit, String)> {
        if !self.hardware.inventory_current {
            return Vec::new();
        }
        // Radio children sharing a dock are not separate USB event devices.
        // Disambiguate twins in the same order as their device tabs.
        let units = self
            .hardware
            .arrivals
            .values()
            .chain(&self.hardware.units)
            .copied()
            .filter(|u| Sources::eligible(*u, mouse))
            .collect::<Vec<_>>();
        units
            .iter()
            .enumerate()
            .map(|(i, &unit)| {
                let name = PRODUCTS[&unit.pid].name;
                let same = |u: &&Unit| u.pid == unit.pid;
                let suffix = if units.iter().filter(same).count() > 1 {
                    format!(" ({})", units[..=i].iter().filter(same).count())
                } else {
                    String::new()
                };
                (unit, format!("{name}{suffix}  ·  {:04X}", unit.pid))
            })
            .collect()
    }
}
