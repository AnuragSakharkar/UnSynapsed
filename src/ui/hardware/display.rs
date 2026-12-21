use super::*;
use crate::catalog::display::{
    COLORS, CORNERS, FAST, Field, GAMES, Gaming, INPUTS, LAYOUTS, Panel,
};

fn choose(ui: &mut Ui, label: &str, v: &mut u8, items: &[&str]) {
    ui.horizontal_wrapped(|ui| {
        ui.label(label);
        ComboBox::from_id_salt(("display", label))
            .selected_text(items.get(*v as usize).copied().unwrap_or_default())
            .width(ui.available_width().min(195.))
            .show_ui(ui, |ui| {
                for (i, text) in items.iter().enumerate() {
                    ui.selectable_value(v, i as u8, *text);
                }
            });
    });
}
fn level(ui: &mut Ui, n: &mut u8, label: &str) {
    ui.label(label);
    amount(ui, label, n, 0..=100, 1, "%", true);
}

pub(super) fn editor(ui: &mut Ui, pid: u16, f: Field, v: &mut Panel) {
    match v {
        Panel::Gaming(g) => {
            let key = ui.id().with("custom-gaming");
            let last = *g;
            if last.preset == 5 {
                ui.data_mut(|d| d.insert_temp(key, last));
            }
            choose(ui, "Preset", &mut g.preset, &GAMES);
            if g.preset != last.preset {
                *g = if g.preset == 5 {
                    ui.data_mut(|d| d.get_temp::<Gaming>(key))
                        .unwrap_or(Gaming { preset: 5, ..last })
                } else {
                    Gaming::preset(pid, g.preset)
                };
            }
            let prev = *g;
            level(ui, &mut g.brightness, "Screen Brightness");
            level(ui, &mut g.contrast, "Screen Contrast");
            choose(
                ui,
                "Overdrive",
                &mut g.overdrive,
                &["Off", "Weak", "Strong"],
            );
            choose(ui, "Gamma", &mut g.gamma, &["1.4", "1.8", "2.2"]);
            if pid == FAST {
                choose(
                    ui,
                    "Color Gamut",
                    &mut g.gamut,
                    &["Native", "DCI-P3", "Rec. 709"],
                );
            }
            if prev != *g {
                g.preset = 5;
            }
        }
        Panel::Color { preset, gain } => {
            let key = ui.id().with("custom-gains");
            let was = *preset;
            if was == 5 {
                ui.data_mut(|d| d.insert_temp(key, *gain));
            }
            choose(ui, "Preset", preset, &COLORS);
            if was != *preset {
                *gain = if *preset == 5 {
                    ui.data_mut(|d| d.get_temp(key)).unwrap_or([50; 3])
                } else {
                    [50; 3]
                };
            }
            if *preset == 5 {
                for (level_name, n) in ["Red", "Green", "Blue"].into_iter().zip(gain.iter_mut()) {
                    level(ui, n, level_name);
                }
            }
        }
        Panel::Input(n) => choose(ui, "Input Source", n, &INPUTS),
        Panel::Counter(n) => {
            let mut enabled = *n > 0;
            field_switch(ui, &mut enabled, "Show refresh rate");
            if enabled {
                let mut index = n.saturating_sub(1);
                choose(ui, "Position", &mut index, &CORNERS);
                *n = index + 1;
            } else {
                *n = 0;
            }
        }
        Panel::Enabled(on) => {
            field_switch(
                ui,
                on,
                match f {
                    Field::Hdr => "Automatic HDR",
                    Field::Adaptive => "Enable Adaptive Sync",
                    _ => "Enable THX Cinema",
                },
            );
        }
        Panel::Dual {
            mode,
            input,
            size,
            position,
        } => {
            choose(ui, "Mode", mode, &LAYOUTS);
            if *mode != 0 {
                let mut src = input.saturating_sub(1);
                choose(ui, "Input Source", &mut src, &INPUTS[1..]);
                *input = src + 1;
                if *mode == 1 {
                    choose(ui, "Size", size, &["Small", "Medium", "Large"]);
                    choose(ui, "Position", position, &CORNERS);
                } else {
                    *size = 0;
                    *position = 3;
                }
            }
        }
    }
}
