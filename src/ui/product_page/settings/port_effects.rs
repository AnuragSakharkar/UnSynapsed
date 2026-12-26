use super::*;
use crate::ui::studio::ambient_notice;
use crate::{
    catalog::{
        hanbo, oled,
        presets::{self, LINK_PORTS, port_key},
        speakers::v2,
        strips,
    },
    studio::{
        Output, Program,
        ambient::{FPS_DEFAULT, FPS_MAX, FPS_MIN},
        quick::{self, BLEND_KEY, FPS_KEY, SIZE_KEYS},
    },
    ui::{ambient_picker::AmbientPicker, preset::Editor},
};

fn additional(ui: &mut Ui, edit: &mut Editor, fill: bool, picker: &mut AmbientPicker) {
    match edit.name() {
        "Tidal" => {
            ui.horizontal_wrapped(|ui| {
                ui.vertical(|ui| edit.color(ui, "Color", [0, 255, 255], fill));
                ui.vertical(|ui| edit.color(ui, "Second Color", [0, 0, 255], fill));
            });
        }
        "Audio Meter" => {
            ui.collapsing(tr("Additional effect settings"), |ui| {
                edit.color(ui, "Color", [0, 255, 0], fill)
            });
            let mut gain = value(edit, "Color boost", 100);
            if ui
                .add(
                    Slider::new(&mut gain, 1..=200)
                        .text(tr("Color boost"))
                        .suffix("%"),
                )
                .changed()
            {
                edit.0.insert("Color boost", Preference::Number(gain));
            }
        }
        "Ambient" => {
            let mut rect = std::array::from_fn::<_, 4, _>(|i| {
                value(edit, SIZE_KEYS[i], if i < 2 { 0 } else { 100 }).clamp(0, 100) as u8
            });
            let before = rect;
            picker.show(ui, &mut rect);
            if rect != before {
                for (k, v) in SIZE_KEYS.into_iter().zip(rect) {
                    edit.0.insert(k, Preference::Number(i32::from(v)));
                }
            }
            let mut fps = value(edit, FPS_KEY, i32::from(FPS_DEFAULT))
                .clamp(i32::from(FPS_MIN), i32::from(FPS_MAX)) as u8;
            if ui
                .add(
                    Slider::new(&mut fps, FPS_MIN..=FPS_MAX)
                        .text(tr(FPS_KEY))
                        .suffix(" fps"),
                )
                .changed()
            {
                edit.0.insert(FPS_KEY, Preference::Number(i32::from(fps)));
            }
            let mut blend = value(edit, BLEND_KEY, 0).clamp(0, 100) as u8;
            if ui
                .add(
                    Slider::new(&mut blend, 0..=100)
                        .text(tr(BLEND_KEY))
                        .suffix("%"),
                )
                .on_hover_text(tr("Adjust how accurate the averaged color will be."))
                .changed()
            {
                edit.0
                    .insert(BLEND_KEY, Preference::Number(i32::from(blend)));
            }
        }
        _ => {}
    }
}
fn value(ed: &Editor, k: &str, default: i32) -> i32 {
    if let Some(Preference::Number(n)) = ed.0.get(k) {
        *n
    } else {
        default
    }
}
fn fields(
    ui: &mut Ui,
    p: &Product,
    form: &mut Form,
    ids: &[(u8, String)],
    picker: &mut AmbientPicker,
) {
    let k = port_key(None, LINK_PORTS);
    let mut global = p.pid == oled::RECEIVER || form.get(&k) != Some(&Preference::Toggle(false));
    let link_label = if v2::lighting(p.pid) {
        "Use the same effect on both speakers"
    } else {
        LINK_PORTS
    };
    if p.pid != oled::RECEIVER && ui.checkbox(&mut global, tr(link_label)).changed() {
        form.set(k, Preference::Toggle(global));
    }
    let mut zone = None;
    if !global {
        let id = ui.id().with(("port", p.pid));
        let mut current = ui
            .data(|d| d.get_temp::<u8>(id))
            .filter(|n| ids.iter().any(|(i, _)| i == n))
            .unwrap_or(ids[0].0);
        ui.horizontal_wrapped(|ui| {
            for (port, name) in ids {
                ui.selectable_value(&mut current, *port, name.as_str());
            }
        });
        ui.data_mut(|d| d.insert_temp(id, current));
        zone = Some(current);
    }
    let source = zone.filter(|_| form.get(&port_key(zone, "Quick Effect")).is_some());
    let get = |k: &str| form.get(&port_key(source, k));
    let mut ed = Editor::read(get);
    for k in SIZE_KEYS
        .into_iter()
        .chain([FPS_KEY, BLEND_KEY, "Color boost"])
    {
        if let Some(v) = get(k) {
            ed.0.insert(k, v.clone());
        }
    }
    let old = ed.clone();
    ui.push_id(zone, |ui| {
        ed.show_port(ui, presets::quick_field(p.pid));
        let fill = old.name() != ed.name();
        if presets::quick_field(p.pid).is_some_and(|f| f.options.iter().any(|v| v == ed.name())) {
            additional(ui, &mut ed, fill, picker);
        }
    });
    if old != ed {
        for (k, v) in ed.0 {
            form.set(port_key(zone, k), v);
        }
    }
}
fn zones(
    p: &Product,
    form: &Form,
    active: Option<&crate::studio::layout::Layout>,
) -> Vec<(u8, String)> {
    if p.pid == oled::RECEIVER {
        return vec![(0, tr("Headset").into())];
    }
    if v2::lighting(p.pid) {
        return vec![
            (17, tr("Left speaker").into()),
            (16, tr("Right speaker").into()),
        ];
    }
    if p.pid == hanbo::PID {
        return vec![
            (4, tr("Pump cap").into()),
            (129, tr("Fan 1").into()),
            (130, tr("Fan 2").into()),
        ];
    }
    let Some((_, count, _)) = strips::spec(p.pid) else {
        return Vec::new();
    };
    (0..count)
        .filter(|i| active.is_none_or(|m| m.cells.iter().any(|c| c.region == 26 + *i)))
        .map(|i| {
            let name = match form.get(strips::KEY) {
                Some(Preference::Wiring(w)) => w.0[i as usize].name.clone(),
                _ => String::new(),
            };
            (
                26 + i,
                if name.is_empty() {
                    trf!("Port {0}", i + 1)
                } else {
                    name
                },
            )
        })
        .collect()
}
impl App {
    pub(super) fn edit_port_effects(&mut self, ui: &mut Ui, p: &Product, form: &mut Form) {
        let target = Output::Product(p.model);
        let map = self
            .studio_map(target)
            .and_then(|m| m.frames.ok().and(m.ports));
        let items = zones(p, form, map.as_ref());
        if items.is_empty() {
            caption(ui, tr("Connect a strip or fan to edit effects."));
            return;
        }
        let before = form.saved.clone();
        let mut picker = std::mem::take(&mut self.product.ambient_picker);
        self.local_gesture(ui, p, form, |ui, form| {
            fields(ui, p, form, &items, &mut picker)
        });
        self.product.ambient_picker = picker;
        let started = self.playing_on(target);
        let ready = self.scene_ready();
        let can_play = self.can_play_target(target) && !self.catalog_preview(p.pid);
        if started && primary(ui, tr("Stop live effect"), ready) {
            self.stop_playing_on(target);
            return;
        }
        let ids = items.iter().map(|(n, _)| *n).collect::<Vec<_>>();
        let program = match quick::make(p.pid, &ids, map.as_ref(), |k| form.get(k)) {
            Ok(prog) => prog,
            Err(err) => {
                caption(ui, notice(err.to_string()));
                return;
            }
        };
        let ambient = matches!(&program,Program::Layers(t)if t.layers.iter().any(|l|l.quick.is_some_and(|v|v.screen.is_some())));
        if ambient {
            #[cfg(target_os = "linux")]
            let wayland = crate::foreground::LINUX_SESSION.wayland;
            #[cfg(not(target_os = "linux"))]
            let wayland = false;
            caption(ui, ambient_notice(wayland));
        } else if v2::lighting(p.pid) {
            caption(
                ui,
                tr(
                    "Keep UnSynapsed open to stream colors. Stop to return to the built-in cycle. Colors cannot be read back. Close other RGB apps first.",
                ),
            );
        } else {
            caption(
                ui,
                tr(
                    "Live effects run while UnSynapsed is open. Stop to restore the previous lighting.",
                ),
            );
        }
        if !can_play {
            if !self.catalog_preview(p.pid)
                && self.hardware.allows_lighting(p.pid)
                && self.studio.show_panel_error(ui, p.pid)
            {
                return;
            }
            caption(
                ui,
                tr("Connect the device and refresh its lighting controls to start playback."),
            );
            return;
        }
        if strips::spec(p.pid).is_some() && map.is_none() {
            caption(
                ui,
                tr("Check the connected strips and refresh to confirm the LED layout first."),
            );
            return;
        }
        if !self.scene_supported(&program, target) {
            if program.audio() && !crate::meter::AVAILABLE {
                caption(ui, tr("Audio Meter needs a compatible system audio meter."));
            } else {
                caption(
                    ui,
                    tr(
                        "The current device layout can’t play this effect. Refresh and check the connected ports.",
                    ),
                );
            }
            return;
        }
        let unsaved = form
            .draft
            .keys()
            .any(|k| k.starts_with("Lighting\u{1f}Effects\u{1f}"));
        // The Kraken needs a verified mode change on the hub. Editing a
        // saved color alone must never take control of the headset.
        let auto = (p.pid != oled::RECEIVER || started)
            && ready
            && !ambient
            && !unsaved
            && before != form.saved;
        if primary(
            ui,
            if ambient {
                tr("Start Ambient")
            } else if started {
                tr("Restart effect")
            } else {
                tr("Play effect")
            },
            ready && !unsaved,
        ) || auto
        {
            self.run_port_lighting(target, program);
        }
    }
}

#[test]
fn kraken_live_color_card_is_single_zone_and_waits_for_a_verified_hub() {
    let p = &PRODUCTS[&oled::RECEIVER];
    let ctx = Context::default();
    let mut app = App::workspace(&ctx);
    app.open_product(p.pid);
    app.load_error = Some("No library I/O in an offscreen test".into());
    let group = groups(&app, p, "Lighting")
        .into_iter()
        .find(|g| g.name == "Effects")
        .unwrap();
    let mut form = Form {
        saved: Preferences::from([
            (
                port_key(None, "Quick Effect"),
                Preference::Choice("Static".into()),
            ),
            (port_key(None, "Color"), Preference::Color([255, 0, 0])),
        ]),
        ..Default::default()
    };
    assert_eq!(zones(p, &form, None), [(0, tr("Headset").to_owned())]);
    for connected in [false, true] {
        if connected {
            app.hardware.connected.push(p.pid);
            app.hardware.selected = Some(p.pid);
        }
        let frame = crate::ui::offscreen_frame(&ctx, RawInput::default(), |ui| {
            ui.set_width(360.);
            app.render_group(ui, p, "Lighting", &group, &mut form, true);
        });
        let has_label = |label: &str| {
            frame
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == tr(label)))
        };
        assert!(has_label("Static"));
        assert!(has_label(
            "Connect the device and refresh its lighting controls to start playback."
        ));
        assert!(!has_label(LINK_PORTS));
        assert!(!has_label("Play effect"));
        assert!(form.draft.is_empty() && app.pending.is_none());
    }
}

#[test]
fn wayland_ambient_notice_wraps_and_localizes_without_opening_a_portal() {
    use crate::i18n::Language;
    let ctx = Context::default();
    let previous = Language::current();
    Language::English.activate();
    let english = ambient_notice(true);
    assert!(ambient_notice(false).contains("primary display"));
    for &language in Language::ALL {
        language.activate();
        crate::ui::style::configure_fonts(&ctx);
        let message = ambient_notice(true);
        assert_ne!(message, ambient_notice(false));
        if language != Language::English {
            assert_ne!(message, english, "{language:?}");
        }
        for (width, scale) in [(280., 1.5), (520., 1.)] {
            ctx.set_pixels_per_point(scale);
            let frame = crate::ui::offscreen_frame(&ctx, RawInput::default(), |ui| {
                ui.set_width(width);
                caption(ui, message);
            });
            assert!(
                frame
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape, Shape::Text(t)
                    if t.galley.text() == message && t.galley.size().x <= width + 1.)),
                "{language:?} at {width}"
            );
        }
    }
    previous.activate();
}

#[test]
fn ambient_frame_rate_slider_defaults_to_15_and_writes_the_selection() {
    let ctx = Context::default();
    let mut edit = Editor(BTreeMap::from([(
        "Quick Effect",
        Preference::Choice("Ambient".into()),
    )]));
    let mut picker = AmbientPicker::default();
    let draw = |picker: &mut AmbientPicker, edit: &mut Editor, events| {
        crate::ui::offscreen_frame(
            &ctx,
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600., 900.))),
                ..Default::default()
            },
            |ui| {
                ui.set_width(360.);
                additional(ui, edit, false, picker);
            },
        )
    };
    let frame = draw(&mut picker, &mut edit, vec![]);
    assert!(
        frame
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == tr(FPS_KEY)))
    );
    assert!(
        frame
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == "15"))
    );
    assert!(!edit.0.contains_key(FPS_KEY));
    let rail_point = |frame: &FullOutput, label: &str| {
        let y = frame
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == label => {
                    Some(t.visual_bounding_rect().center().y)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing {label} label"));
        let rail = frame
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Rect(r)
                    if r.rect.width() >= 24.
                        && r.rect.height() <= 10.
                        && (r.rect.center().y - y).abs() < 12. =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .max_by(|a, b| a.width().total_cmp(&b.width()))
            .unwrap_or_else(|| panic!("Missing {label} slider track"));
        pos2(rail.max.x - 1., rail.center().y)
    };
    let pos = rail_point(&frame, tr(FPS_KEY));
    let pointer = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    draw(
        &mut picker,
        &mut edit,
        vec![Event::PointerMoved(pos), pointer(pos, true)],
    );
    draw(&mut picker, &mut edit, vec![pointer(pos, false)]);
    assert_eq!(edit.0.get(FPS_KEY), Some(&Preference::Number(30)));
}

#[test]
fn ambient_blend_slider_defaults_to_0_and_writes_the_selection() {
    let ctx = Context::default();
    let mut edit = Editor(BTreeMap::from([(
        "Quick Effect",
        Preference::Choice("Ambient".into()),
    )]));
    let mut picker = AmbientPicker::default();
    let draw = |picker: &mut AmbientPicker, edit: &mut Editor, events| {
        crate::ui::offscreen_frame(
            &ctx,
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600., 900.))),
                ..Default::default()
            },
            |ui| {
                ui.set_width(360.);
                additional(ui, edit, false, picker);
            },
        )
    };
    let frame = draw(&mut picker, &mut edit, vec![]);
    let label_y = frame
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == tr(BLEND_KEY) => {
                Some(t.visual_bounding_rect().center().y)
            }
            _ => None,
        })
        .expect("Missing Blend label");
    assert!(
        frame
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == "0"))
    );
    assert!(!edit.0.contains_key(BLEND_KEY));
    let rail = frame
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Rect(r)
                if r.rect.width() >= 24.
                    && r.rect.height() <= 10.
                    && (r.rect.center().y - label_y).abs() < 12. =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .max_by(|a, b| a.width().total_cmp(&b.width()))
        .expect("Missing Blend slider track");
    let pos = pos2(rail.max.x - 1., rail.center().y);
    let pointer = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    draw(
        &mut picker,
        &mut edit,
        vec![Event::PointerMoved(pos), pointer(pos, true)],
    );
    draw(&mut picker, &mut edit, vec![pointer(pos, false)]);
    assert_eq!(edit.0.get(BLEND_KEY), Some(&Preference::Number(100)));
}

#[test]
fn ambient_quick_effect_picker_preset_writes_the_region_percentages() {
    let ctx = Context::default();
    let mut edit = Editor(BTreeMap::from([(
        "Quick Effect",
        Preference::Choice("Ambient".into()),
    )]));
    let mut picker = AmbientPicker::default();
    let draw = |picker: &mut AmbientPicker, edit: &mut Editor, events| {
        crate::ui::offscreen_frame(
            &ctx,
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600., 900.))),
                ..Default::default()
            },
            |ui| {
                ui.set_width(360.);
                additional(ui, edit, false, picker);
            },
        )
    };
    let frame = draw(&mut picker, &mut edit, vec![]);
    let mut icons: Vec<Rect> = frame
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Rect(r)
                if (r.rect.width() - 30.).abs() < 0.5 && (r.rect.height() - 20.).abs() < 0.5 =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .collect();
    icons.sort_by(|a, b| {
        (a.center().y.round() as i32, a.center().x.round() as i32)
            .cmp(&(b.center().y.round() as i32, b.center().x.round() as i32))
    });
    assert_eq!(icons.len(), 6, "six preset icons");
    let pos = icons[1].center(); // Left half
    let pointer = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    draw(
        &mut picker,
        &mut edit,
        vec![Event::PointerMoved(pos), pointer(pos, true)],
    );
    draw(&mut picker, &mut edit, vec![pointer(pos, false)]);
    for (key, expected) in SIZE_KEYS.into_iter().zip([0, 0, 50, 100]) {
        assert_eq!(
            edit.0.get(key),
            Some(&Preference::Number(expected)),
            "{key}"
        );
    }
}
