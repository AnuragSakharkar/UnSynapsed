//! User-started screen effects only. The editor holds percentages and
//! physical output selections; a preview image exists only while the user
//! keeps the explicit preview or Edit region dialog open.
use super::*;
use crate::studio::{
    ambient::{FPS_MAX, FPS_MIN, Rate},
    quick::Area,
};
use crate::ui::ambient_picker::AmbientPicker;

pub(super) struct Controls {
    checked: BTreeMap<Output, Unit>,
    area: [u8; 4],
    spatial: bool,
    rate: Rate,
    blend: u8,
    picker: AmbientPicker,
}
impl Default for Controls {
    fn default() -> Self {
        Self {
            checked: BTreeMap::new(),
            area: [0, 0, 100, 100],
            spatial: true,
            rate: Rate::default(),
            blend: 0,
            picker: AmbientPicker::default(),
        }
    }
}

pub(in crate::ui) fn ambient_notice(wayland: bool) -> &'static str {
    if wayland {
        tr(
            "On Wayland, choose one monitor for all Ambient effects, including in the tray. UnSynapsed uses only average colors and saves no images or permissions.",
        )
    } else {
        tr(
            "Ambient samples the selected area of your primary display while running, including in the tray. Only average colors are used. No images are saved.",
        )
    }
}

impl Controls {
    pub(super) fn preview_open(&self) -> bool {
        self.picker.preview_open()
    }

    #[cfg(test)]
    fn draw(
        &mut self,
        ui: &mut Ui,
        choices: &BTreeMap<Output, (Unit, usize)>,
        ready: bool,
        wayland: bool,
    ) -> bool {
        self.draw_picking(ui, choices, ready, wayland, false).0
    }

    fn draw_picking(
        &mut self,
        ui: &mut Ui,
        choices: &BTreeMap<Output, (Unit, usize)>,
        ready: bool,
        wayland: bool,
        eyedropper: bool,
    ) -> (bool, Option<crate::studio::Rgb>) {
        self.checked.retain(|target, unit| {
            choices
                .get(target)
                .is_some_and(|(current, _)| current == unit)
        });
        ui.label(tr("Devices"));
        for (&target, &(unit, lights)) in choices {
            let mut enabled = self.checked.contains_key(&target);
            ui.horizontal_wrapped(|ui| {
                if ui.checkbox(&mut enabled, output_name(target)).changed() {
                    if enabled {
                        self.checked.insert(target, unit);
                    } else {
                        self.checked.remove(&target);
                    }
                }
                if lights == 0 {
                    ui.weak(tr("Zones"));
                } else {
                    ui.weak(format!("{} · {lights}", tr("LEDs")));
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.spatial, true, tr("Map colors to LEDs"));
            ui.selectable_value(&mut self.spatial, false, tr("One color"));
        });
        if self.spatial {
            caption(
                ui,
                tr("Use Move to arrange the devices. Devices limited to zones show one color."),
            );
        }
        let (_, picked) = self.picker.show_picking(ui, &mut self.area, eyedropper);
        let mut fps = self.rate.fps() as u8;
        let label = tr("Refresh Rate");
        let rail = slider_rail(ui, label, &format!("{} fps", FPS_MAX));
        let changed = ui
            .scope(|ui| {
                ui.spacing_mut().slider_width = rail;
                ui.add(
                    Slider::new(&mut fps, FPS_MIN..=FPS_MAX)
                        .text(label)
                        .suffix(" fps"),
                )
                .changed()
            })
            .inner;
        if changed {
            self.rate = Rate::new(fps);
        }
        let blend_label = tr("Blend");
        let rail = slider_rail(ui, blend_label, "100%");
        ui.scope(|ui| {
            ui.spacing_mut().slider_width = rail;
            ui.add(
                Slider::new(&mut self.blend, 0..=100)
                    .text(blend_label)
                    .suffix("%"),
            )
        })
        .inner
        .on_hover_text(tr("Adjust how accurate the averaged color will be."));
        caption(ui, ambient_notice(wayland));
        let start = primary(ui, tr("Start Ambient"), ready && !self.checked.is_empty());
        (start, picked)
    }

    pub(super) fn end_frame(&mut self) {
        self.picker.end_frame();
    }
}

fn slider_rail(ui: &Ui, label: &str, value: &str) -> f32 {
    let font = TextStyle::Body.resolve(ui.style());
    let text_width = |text: &str| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), font.clone(), Color32::PLACEHOLDER)
            .size()
            .x
    };
    let spacing = ui.spacing().item_spacing.x;
    let padding = ui.spacing().button_padding.x * 2.;
    let reserve = text_width(label) + text_width(value) + padding + spacing * 2. + 2.;
    (ui.available_width() - reserve).clamp(24., ui.spacing().slider_width)
}

impl App {
    pub(in crate::ui) fn studio_ambient(
        &mut self,
        ui: &mut Ui,
        positions: &BTreeMap<Output, [i16; 2]>,
        eyedropper: bool,
    ) -> Option<crate::studio::Rgb> {
        if self.hardware.lighting_disabled
            || !positions.keys().any(|o| matches!(o, Output::Product(_)))
        {
            return None;
        }
        let mut picked = None;
        ui.collapsing(tr("Ambient"), |ui| {
            let mut choices = BTreeMap::new();
            let mut targets = BTreeMap::new();
            for (&target, &position) in positions {
                if let Output::Product(model) = target
                    && self.can_play_target(target)
                    && let Some(panel) = self.prepared_panel(model)
                    && !self.catalog_preview(panel.pid)
                    && let Some(unit) = self.hardware.arrival(panel.pid)
                    && let Some(n) = panel.ambient_lights()
                {
                    choices.insert(target, (unit, n));
                    targets.insert(target, (panel, position));
                }
            }
            if choices.is_empty() {
                self.studio.ambient.checked.clear();
                caption(
                    ui,
                    tr("Connect the device and refresh its lighting controls to start playback."),
                );
                return;
            }
            #[cfg(target_os = "linux")]
            let wayland = crate::foreground::LINUX_SESSION.wayland;
            #[cfg(not(target_os = "linux"))]
            let wayland = false;
            let ready = self.scene_ready();
            let controls = &mut self.studio.ambient;
            let (start, pick) = controls.draw_picking(ui, &choices, ready, wayland, eyedropper);
            picked = pick;
            if !start {
                return;
            }
            targets.retain(|t, _| controls.checked.contains_key(t));
            let area = Area(controls.area);
            match scenes::ambient_plan(
                &targets,
                area,
                controls.rate,
                controls.spatial,
                controls.blend,
            ) {
                Ok(programs) => self.start_scene(tr("Ambient").into(), programs, false),
                Err(e) => self.info(format!("{e:#}")),
            }
        });
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::{Kind, Layer, Timeline, quick::Live};

    fn point(out: &FullOutput, name: &str) -> Pos2 {
        out.shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == name => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing label {name}"))
    }

    #[test]
    fn only_the_start_button_can_request_capture_and_a_replacement_needs_reselection() {
        let ctx = Context::default();
        let pid = 0x026c;
        let target = Output::Product(pid);
        let current = Unit::new(pid, b"test", 1);
        let replacement = Unit::new(pid, b"test", 2);
        let mut controls = Controls::default();
        assert_eq!(controls.rate.fps(), 15);
        assert_eq!(controls.blend, 0);
        let draw = |state: &mut Controls, unit, ready, events| {
            let mut start = false;
            let choices = [(target, (unit, 104))].into();
            let frame = crate::ui::offscreen_frame(
                &ctx,
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600., 1200.))),
                    events,
                    ..Default::default()
                },
                |ui| start |= state.draw(ui, &choices, ready, false),
            );
            (frame, start)
        };
        let slider_point = |frame: &FullOutput, label: &str| {
            let y = point(frame, label).y;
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
        let pointer = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let click = |state: &mut Controls, unit, ready, label| {
            let (frame, start) = draw(state, unit, ready, vec![]);
            assert!(!start);
            let pos = point(&frame, label);
            assert!(
                !draw(
                    state,
                    unit,
                    ready,
                    vec![Event::PointerMoved(pos), pointer(pos, true)]
                )
                .1
            );
            draw(state, unit, ready, vec![pointer(pos, false)]).1
        };
        assert!(!click(&mut controls, current, true, "Start Ambient"));
        assert!(!click(&mut controls, current, true, output_name(target)));
        assert_eq!(controls.checked.get(&target), Some(&current));
        let frame = draw(&mut controls, current, true, vec![]).0;
        let pos = slider_point(&frame, tr("Refresh Rate"));
        assert!(
            !draw(
                &mut controls,
                current,
                true,
                vec![Event::PointerMoved(pos), pointer(pos, true)]
            )
            .1
        );
        assert!(!draw(&mut controls, current, true, vec![pointer(pos, false)]).1);
        assert_eq!(controls.rate, Rate::new(FPS_MAX));
        let frame = draw(&mut controls, current, true, vec![]).0;
        let pos = slider_point(&frame, tr("Blend"));
        assert!(
            !draw(
                &mut controls,
                current,
                true,
                vec![Event::PointerMoved(pos), pointer(pos, true)]
            )
            .1
        );
        assert!(!draw(&mut controls, current, true, vec![pointer(pos, false)]).1);
        assert_eq!(controls.blend, 100);
        assert!(!click(&mut controls, current, true, "One color"));
        assert!(!controls.spatial);
        let frame = draw(&mut controls, current, true, vec![]).0;
        let area = frame
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Rect(r) if r.fill == Color32::from_gray(47) && r.rect.height() == 112. => {
                    Some(r.rect)
                }
                _ => None,
            })
            .unwrap();
        let start = area.min + area.size() * 0.75;
        let end = area.min + area.size() * 0.25;
        for events in [
            vec![Event::PointerMoved(start), pointer(start, true)],
            vec![Event::PointerMoved(end)],
            vec![pointer(end, false)],
        ] {
            assert!(!draw(&mut controls, current, true, events).1);
        }
        assert_eq!(controls.area, [25, 25, 75, 75]);
        assert!(!click(&mut controls, current, false, "Start Ambient"));
        assert!(click(&mut controls, current, true, "Start Ambient"));
        assert!(!click(&mut controls, replacement, true, "Start Ambient"));
        assert!(controls.checked.is_empty());
    }

    fn ambient() -> Program {
        let mut layer = Layer::new(Kind::Static, 4000);
        layer.quick = Some(Live {
            screen: Some(Area([0, 0, 100, 100])),
            ..Default::default()
        });
        Program::Layers(Timeline {
            layers: vec![layer],
            ..Default::default()
        })
    }

    #[test]
    fn replacing_one_target_and_a_failed_stop_keep_other_captures_visible() {
        let ctx = Context::default();
        let mut app = App::workspace(&ctx);
        let [a, b] = [0x26c, 0x78].map(Output::Product);
        for (token, targets) in [
            (1, [(a, ambient()), (b, ambient())].into()),
            (2, [(a, ambient())].into()),
        ] {
            app.studio.started(
                token,
                Run {
                    title: tr("Ambient").into(),
                    targets,
                    routes: BTreeMap::new(),
                    game: false,
                    start: Instant::now(),
                },
            );
        }
        app.studio.pending = Some(Pending::Stop(1, None));
        app.scene_result(Err("Check live brightness before continuing".into()));
        let frame = crate::ui::offscreen_frame(&ctx, RawInput::default(), |ui| {
            app.scene_stop_controls(ui);
        });
        for target in [a, b] {
            point(&frame, &format!("{} · {}", target.name(), tr("Ambient")));
        }
        app.studio.tokens(&[(a, 2)].into());
        assert!(app.studio.running(b).is_none());
        assert_eq!(app.studio.running(a).unwrap().0, 2);
    }

    #[test]
    fn linked_games_cannot_resume_screen_capture() {
        let mut state = State::default();
        let target = Output::Product(0x26c);
        for (token, program, game) in [
            (1, ambient(), false),
            (2, Program::Preset(Light::default()), true),
        ] {
            state.started(
                token,
                Run {
                    title: String::new(),
                    targets: [(target, program)].into(),
                    routes: BTreeMap::new(),
                    game,
                    start: Instant::now(),
                },
            );
        }
        assert!(state.paused.is_empty());
        assert_eq!(state.running(target).unwrap().0, 2);
    }

    #[test]
    fn translated_ambient_controls_fit_narrow_windows_without_starting_capture() {
        let ctx = Context::default();
        let old = Language::current();
        let mut controls = Controls::default();
        let target = Output::Product(0x78);
        let choices = [(target, (Unit::new(0x78, b"test", 1), 0))].into();
        for &lang in Language::ALL {
            lang.activate();
            crate::ui::style::configure_fonts(&ctx);
            ctx.set_pixels_per_point(1.5);
            for wayland in [false, true] {
                let out = crate::ui::offscreen_frame(
                    &ctx,
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300., 1300.))),
                        ..Default::default()
                    },
                    |ui| {
                        ui.set_width(280.);
                        assert!(!controls.draw(ui, &choices, true, wayland));
                    },
                );
                for label in [
                    ambient_notice(wayland),
                    tr("Refresh Rate"),
                    tr("Blend"),
                    tr("Map colors to LEDs"),
                    tr("Start Ambient"),
                    tr("Use Move to arrange the devices. Devices limited to zones show one color."),
                ] {
                    assert!(
                        out.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t)
                        if t.galley.text() == label && t.galley.size().x <= 281.)),
                        "{lang:?} {label}"
                    );
                }
            }
        }
        old.activate();
    }
}
