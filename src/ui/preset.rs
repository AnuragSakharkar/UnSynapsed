//! One editor for a quick effect, shared by the profile and individual zones.
//! Build companion fields only after an explicit selection or color edit.
use super::*;
use crate::panels::Field;
use crate::{
    catalog::{Value, presets},
    product::Preference,
};
use std::collections::BTreeMap;
mod colors;
pub(super) use colors::static_color;

const NAMES: &[(u16, &str)] = &[
    (0, "None"),
    (1, "Static"),
    (2, "Breathing"),
    (3, "Spectrum Cycling"),
    (4, "Wave"),
    (5, "Reactive"),
    (6, "Ripple"),
    (7, "Starlight"),
    (9, "Fire"),
    (12, "Wheel"),
];

#[derive(Default, PartialEq, Clone)]
pub(super) struct Editor(pub BTreeMap<&'static str, Preference>);
impl Editor {
    pub fn read<'a>(get: impl Fn(&str) -> Option<&'a Preference>) -> Self {
        Self(
            presets::FIELDS
                .into_iter()
                .filter_map(|k| get(k).cloned().map(|v| (k, v)))
                .collect(),
        )
    }
    pub(super) fn name(&self) -> &str {
        match self.0.get("Quick Effect") {
            Some(Preference::Choice(v)) => v,
            _ => "",
        }
    }
    fn mode(&self) -> &str {
        match self.0.get("Color Mode") {
            Some(Preference::Choice(v)) => v,
            _ if self.0.contains_key("Second Color")
                && self.0.get("Color") != self.0.get("Second Color") =>
            {
                "Two colors"
            }
            _ => "One color",
        }
    }
    pub(super) fn color(
        &mut self,
        ui: &mut Ui,
        label: &'static str,
        default: [u8; 3],
        choose: bool,
    ) {
        let known = match self.0.get(label) {
            Some(Preference::Color(c)) => Some(*c),
            _ => None,
        };
        let mut rgb = known.unwrap_or(default);
        ui.horizontal_wrapped(|ui| {
            ui.label(tr(label));
            if ui.color_edit_button_srgb(&mut rgb).changed()
                || known.is_none() && (choose || command(ui, tr("Use color")).clicked())
            {
                self.0.insert(label, Preference::Color(rgb));
            }
            let [r, g, b] = rgb;
            caption(ui, format!("#{r:02X}{g:02X}{b:02X}"));
        });
    }
    fn number(&mut self, ui: &mut Ui, label: &'static str, default: i32, choices: &[(i32, &str)]) {
        let current = match self.0.get(label) {
            Some(Preference::Number(v)) => *v,
            _ => default,
        };
        self.number_choices(ui, label, current, choices);
    }
    fn number_choices(
        &mut self,
        ui: &mut Ui,
        label: &'static str,
        current: i32,
        choices: &[(i32, &str)],
    ) {
        ui.horizontal_wrapped(|ui| {
            ui.label(tr(label));
            for &(value, title) in choices {
                if ui.selectable_label(current == value, tr(title)).clicked() {
                    self.0.insert(label, Preference::Number(value));
                }
            }
            if !choices.iter().any(|&(v, _)| v == current) {
                caption(ui, trf!("Device · {0}", current));
            }
        });
    }
    pub fn show(
        &mut self,
        ui: &mut Ui,
        field: Option<&Field>,
        mask: Option<u16>,
        zone: bool,
    ) -> bool {
        self.edit(ui, field, mask, zone, false)
    }
    fn edit(
        &mut self,
        ui: &mut Ui,
        field: Option<&Field>,
        mask: Option<u16>,
        zone: bool,
        fast: bool,
    ) -> bool {
        let choices = field
            .filter(|_| !zone)
            .map_or(&[][..], |f| f.options.as_slice());
        let dirs = field
            .filter(|f| !f.directions.is_empty() && (!zone || f.directions.len() == 2))
            .map_or(&[1, 2][..], |f| f.directions.as_slice());
        let prior = self.clone();
        let mut options = choices.iter().map(String::as_str).collect::<Vec<_>>();
        if let Some(mask) = mask {
            for &(id, name) in NAMES {
                if mask & (1 << id) != 0 && !options.contains(&name) {
                    options.push(name);
                }
            }
        }
        if options.is_empty() {
            return false;
        }
        let can_select_static = mask.map_or_else(|| options.contains(&"Static"), |m| m & 2 != 0);
        if fast && options.contains(&"Wave") {
            options.push("Fast Wave");
        }
        let fast_selected = fast
            && self.name() == "Wave"
            && self.0.get("Wave Rate") == Some(&Preference::Number(16));
        let text = if fast_selected {
            "Fast Wave"
        } else if self.name().is_empty() {
            "Select…"
        } else {
            self.name()
        };
        let mut picked = None;
        ComboBox::from_id_salt("preset")
            .selected_text(tr(text))
            .width(ui.available_width().min(260.))
            .truncate()
            .show_ui(ui, |ui| {
                for option in options {
                    if ui.selectable_label(text == option, tr(option)).clicked() {
                        picked = Some(option);
                    }
                }
            });
        if let Some(mut name) = picked {
            if fast && matches!(name, "Fast Wave" | "Wave") {
                self.0.insert(
                    "Wave Rate",
                    Preference::Number(if name == "Fast Wave" { 16 } else { 33 }),
                );
                name = "Wave";
            }
            self.0
                .insert("Quick Effect", Preference::Choice(name.into()));
            if name == "Static" {
                self.0
                    .entry("Color")
                    .or_insert(Preference::Color([0, 255, 0]));
            }
        }
        if can_select_static {
            let current = match (self.name(), self.0.get("Color")) {
                ("Static", Some(Preference::Color(c))) => Some(*c),
                _ => None,
            };
            if let Some(rgb) = static_color(ui, current) {
                self.0
                    .insert("Quick Effect", Preference::Choice("Static".into()));
                self.0.insert("Color", Preference::Color(rgb));
            }
        }
        let name = self.name().to_owned();
        let palette = matches!(name.as_str(), "Breathing" | "Starlight");
        let mut fill = picked.is_some();
        if palette {
            ui.horizontal_wrapped(|ui| {
                for mode in ["One color", "Two colors", "Random"] {
                    if ui.selectable_label(self.mode() == mode, tr(mode)).clicked() {
                        self.0.insert("Color Mode", Preference::Choice(mode.into()));
                        fill = true;
                    }
                }
            });
        }
        if palette && self.mode() != "Random"
            || matches!(name.as_str(), "Reactive" | "Ripple")
            || name == "Static" && !can_select_static
        {
            self.color(ui, "Color", [0, 255, 0], fill);
            if palette && self.mode() == "Two colors" {
                self.color(ui, "Second Color", [0, 0, 255], fill);
            }
        }
        if matches!(name.as_str(), "Breathing" | "Spectrum Cycling") {
            let speed = if name == "Breathing" {
                "Breathing Speed"
            } else {
                "Spectrum Speed"
            };
            if field.is_some_and(|f| f.effect_speed)
                || matches!(self.0.get(speed), Some(Preference::Number(1..=3)))
            {
                self.number(
                    ui,
                    speed,
                    0,
                    &[(0, "Default"), (3, "Slow"), (2, "Medium"), (1, "Fast")],
                );
            }
        }
        match name.as_str() {
            "Reactive" | "Starlight" => self.number(
                ui,
                "Duration",
                2,
                &[(1, "Short"), (2, "Medium"), (3, "Long")],
            ),
            "Wave" => {
                let choices = dirs
                    .iter()
                    .map(|&code| {
                        (
                            i32::from(code),
                            match code {
                                1 => "Left",
                                2 => "Right",
                                3 => "Up",
                                4 => "Down",
                                5 => "Outward",
                                6 => "Inward",
                                8 | 11 => "Clockwise",
                                7 | 12 => "Counterclockwise",
                                _ => "Device",
                            },
                        )
                    })
                    .collect::<Vec<_>>();
                let default = if dirs.contains(&2) { 2 } else { choices[0].0 };
                if picked.is_some() && !self.0.contains_key("Wave Direction") {
                    self.0.insert("Wave Direction", Preference::Number(default));
                }
                // A legacy two-way preference changes only when the user edits it.
                let current = match self.0.get("Wave Direction") {
                    Some(Preference::Number(code)) => presets::wave_option(*code, dirs),
                    _ => default,
                };
                self.number_choices(ui, "Wave Direction", current, &choices);
                if !fast || self.0.get("Wave Rate") != Some(&Preference::Number(16)) {
                    self.number(
                        ui,
                        "Wave Rate",
                        33,
                        &[
                            (33, "Default"),
                            (75, "1"),
                            (55, "2"),
                            (40, "3"),
                            (25, "4"),
                            (15, "5"),
                        ],
                    );
                }
            }
            "Wheel" => self.number(
                ui,
                "Wheel Direction",
                1,
                &[(1, "Clockwise"), (2, "Counterclockwise")],
            ),
            _ => {}
        }
        if *self != prior {
            // Write explicit palette mode and rate alongside the selection.
            // Otherwise a previous two-color profile can undo a one-color edit.
            if palette && !self.0.contains_key("Color Mode") {
                self.0
                    .insert("Color Mode", Preference::Choice(self.mode().into()));
            }
            if let Ok(Some(value)) = presets::from_preferences(|k| self.0.get(k)) {
                presets::show_effect(value, dirs, |k, v| {
                    self.0.insert(k, v);
                });
            }
        }
        *self != prior
    }
}

pub(super) fn zone(ui: &mut Ui, pid: u16, mask: u16, value: &mut Value) {
    effect_editor(ui, pid, mask, value, false);
}
pub(super) fn effect_editor(ui: &mut Ui, pid: u16, mask: u16, value: &mut Value, fast: bool) {
    let field = presets::quick_field(pid);
    let mut edit = Editor::default();
    presets::show_effect(*value, &[], |k, v| {
        edit.0.insert(k, v);
    });
    if edit.edit(ui, field, Some(mask), true, fast)
        && let Ok(Some(new)) = presets::from_preferences(|key| edit.0.get(key))
        && presets::supported_on(pid, mask, new, Some(*value))
    {
        *value = new;
    }
}

pub(super) fn headset(ui: &mut Ui, v: &mut crate::catalog::nxp::Effect) {
    use crate::catalog::{nxp::Effect::*, presets::Palette};
    let (a, b) = match *v {
        Static(c) => (Some(c), None),
        Breathing(p) => p.colors(),
        Frame(a, b) => (Some(a), Some(b)),
        _ => (None, None),
    };
    let first = a.unwrap_or([0, 255, 0]);
    let second = b.unwrap_or([0, 138, 255]);
    eframe::egui::ComboBox::from_id_salt("headset-effect")
        .selected_text(tr(v.label()))
        .show_ui(ui, |ui| {
            for fx in [
                Off,
                Static(first),
                Breathing(Palette::Single(first)),
                Spectrum,
                Meter(1),
                Frame(first, second),
            ] {
                let selected = v.label() == fx.label();
                if ui.selectable_label(selected, tr(fx.label())).clicked() && !selected {
                    *v = fx;
                }
            }
        });
    if let Some(rgb) = static_color(ui, if let Static(c) = *v { Some(c) } else { None }) {
        *v = Static(rgb);
    }
    if let Breathing(p) = v {
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(p, Palette::Random, tr("Random"));
            ui.selectable_value(p, Palette::Single(first), tr("One color"));
            ui.selectable_value(p, Palette::Pair(first, second), tr("Two colors"));
        });
    }
    let split = matches!(*v, Frame(..));
    ui.horizontal_wrapped(|ui| match v {
        Breathing(Palette::Single(c)) => {
            ui.color_edit_button_srgb(c);
        }
        Frame(a, b) | Breathing(Palette::Pair(a, b)) => {
            if split {
                ui.label(tr("Left"));
            }
            ui.color_edit_button_srgb(a);
            if split {
                ui.label(tr("Right"));
            }
            ui.color_edit_button_srgb(b);
        }
        _ => (),
    });
}
