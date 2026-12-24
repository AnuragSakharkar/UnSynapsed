use super::*;
use crate::{
    catalog::{
        hanbo,
        presets::{self, LINK_PORTS, port_key},
        speakers::v2,
        strips,
    },
    studio::{
        Output,
        quick::{self, AMBIENT_KEYS, DEFAULT_FPS, FPS_KEY, FPS_MAX, FPS_MIN, SIZE_KEYS},
    },
    ui::preset::Editor,
};

#[derive(Default)]
pub(in crate::ui) struct AmbientPreview {
    handle: Option<unsynapsed_engine::screencast::PreviewHandle>,
    texture: Option<TextureHandle>,
    last_gen: u64,
    size: [u32; 2],
    seen: bool,
}

impl AmbientPreview {
    pub(in crate::ui) fn stop(&mut self) {
        self.handle = None;
        self.texture = None;
        self.last_gen = 0;
        self.size = [0, 0];
        self.seen = false;
        unsynapsed_engine::screencast::set_preview_wanted(false);
    }

    pub(in crate::ui) fn end_frame(&mut self) {
        if !std::mem::take(&mut self.seen) {
            if self.handle.is_some()
                || self.texture.is_some()
                || self.last_gen != 0
                || self.size != [0, 0]
            {
                self.handle = None;
                self.texture = None;
                self.last_gen = 0;
                self.size = [0, 0];
            }
            unsynapsed_engine::screencast::set_preview_wanted(false);
        }
    }
}

impl Drop for AmbientPreview {
    fn drop(&mut self) {
        unsynapsed_engine::screencast::set_preview_wanted(false);
    }
}

pub(super) fn drag_area(origin: Pos2, current: Pos2, bounds: Rect) -> [i32; 4] {
    let pct = |val: f32, min: f32, size: f32| -> i32 {
        if size <= 0. {
            return 0;
        }
        (((val - min) / size).clamp(0., 1.) * 100.).round() as i32
    };
    let x0 = pct(origin.x, bounds.left(), bounds.width());
    let x1 = pct(current.x, bounds.left(), bounds.width());
    let y0 = pct(origin.y, bounds.top(), bounds.height());
    let y1 = pct(current.y, bounds.top(), bounds.height());
    let (mut left, mut right) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
    let (mut top, mut bottom) = if y0 <= y1 { (y0, y1) } else { (y1, y0) };
    if left >= right {
        if right < 100 {
            right = left + 1;
        } else {
            left = 99;
            right = 100;
        }
    }
    if top >= bottom {
        if bottom < 100 {
            bottom = top + 1;
        } else {
            top = 99;
            bottom = 100;
        }
    }
    [left, top, right, bottom]
}

// Paint the monitor and its sampled area instead of relying on font glyphs.
fn screen_region_icon(ui: &mut Ui, selected: bool, label: &str, region: [i32; 4]) -> bool {
    let (bounds, response) = ui.allocate_exact_size(vec2(42., 34.), Sense::click());
    let response = response.on_hover_text(label);
    let painter = ui.painter();
    let fg = if selected {
        GREEN
    } else {
        ui.visuals().text_color()
    };
    if selected || response.hovered() || response.has_focus() {
        painter.rect_filled(
            bounds,
            3.,
            if selected {
                GREEN.gamma_multiply(0.18)
            } else {
                Color32::from_gray(55)
            },
        );
        painter.rect_stroke(
            bounds,
            3.,
            Stroke::new(1., if selected { GREEN } else { fg }),
            StrokeKind::Inside,
        );
    }
    let screen = Rect::from_center_size(bounds.center() - vec2(0., 2.), vec2(30., 20.));
    painter.rect_stroke(screen, 1., Stroke::new(1., fg), StrokeKind::Inside);
    let inner = screen.shrink(3.);
    let point = |i: usize| {
        inner.left_top() + inner.size() * vec2(region[i] as f32 / 100., region[i + 1] as f32 / 100.)
    };
    painter.rect_filled(Rect::from_two_pos(point(0), point(2)), 0., fg);
    let foot = screen.center_bottom();
    painter.line_segment([foot, foot + vec2(0., 4.)], Stroke::new(1., fg));
    painter.line_segment(
        [foot + vec2(-5., 4.), foot + vec2(5., 4.)],
        Stroke::new(1., fg),
    );
    response.clicked()
}

pub(super) fn ambient_controls(ui: &mut Ui, edit: &mut Editor, preview: &mut AmbientPreview) {
    preview.seen = true;
    if preview.handle.as_ref().is_some_and(|h| !h.is_alive()) {
        preview.handle = None;
    }
    let preview_avail = unsynapsed_engine::screencast::preview_available();
    if preview_avail {
        let capturing = unsynapsed_engine::screencast::capturing();
        ui.horizontal_wrapped(|ui| {
            if preview.handle.is_some() {
                if command(ui, tr("Stop preview")).clicked() {
                    preview.stop();
                    preview.seen = true;
                }
            } else if !capturing && command(ui, tr("Enable Preview")).clicked() {
                let handle = unsynapsed_engine::screencast::open_preview();
                if handle.is_alive() {
                    preview.handle = Some(handle);
                }
            }
        });
    }
    let active =
        preview_avail && (preview.handle.is_some() || unsynapsed_engine::screencast::capturing());
    if active {
        unsynapsed_engine::screencast::set_preview_wanted(true);
        ui.ctx().request_repaint_after(Duration::from_millis(250));
        if let Some((generation, frame)) =
            unsynapsed_engine::screencast::take_preview(preview.last_gen)
        {
            preview.last_gen = generation;
            preview.size = [frame.width, frame.height];
            let image =
                ColorImage::from_rgb([frame.width as usize, frame.height as usize], &frame.rgb);
            if let Some(tex) = &mut preview.texture {
                tex.set(image, TextureOptions::LINEAR);
            } else {
                preview.texture = Some(ui.ctx().load_texture(
                    "ambient-preview",
                    image,
                    TextureOptions::LINEAR,
                ));
            }
        }
    } else if preview.texture.is_some() || preview.last_gen != 0 || preview.size != [0, 0] {
        preview.texture = None;
        preview.last_gen = 0;
        preview.size = [0, 0];
    }

    ui.label(tr("Screen region"));
    let mut rect = std::array::from_fn::<_, 4, _>(|i| {
        value(edit, SIZE_KEYS[i], if i < 2 { 0 } else { 100 }).clamp(0, 100)
    });
    let before = rect;
    ui.horizontal_wrapped(|ui| {
        for (label, region) in [
            ("Full screen", [0, 0, 100, 100]),
            ("Left half", [0, 0, 50, 100]),
            ("Top half", [0, 0, 100, 50]),
            ("Right half", [50, 0, 100, 100]),
            ("Bottom half", [0, 50, 100, 100]),
            ("Center", [25, 25, 75, 75]),
        ] {
            if screen_region_icon(ui, rect == region, tr(label), region) {
                rect = region;
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        for (i, label) in SIZE_KEYS.iter().enumerate() {
            ui.label(tr(label));
            let range = if i < 2 {
                0..=(rect[i + 2] - 1).max(0)
            } else {
                (rect[i - 2] + 1).min(100)..=100
            };
            ui.add(DragValue::new(&mut rect[i]).range(range).suffix("%"));
        }
    });

    let box_size = if preview.size[0] > 0 && preview.size[1] > 0 {
        let max_w = ui.available_width().clamp(1., 240.);
        let max_h = 135.;
        let aspect = preview.size[0] as f32 / preview.size[1] as f32;
        if max_w / aspect <= max_h {
            vec2(max_w, (max_w / aspect).max(32.))
        } else {
            vec2((max_h * aspect).min(max_w).max(32.), max_h)
        }
    } else {
        let w = ui.available_width().clamp(1., 208.);
        vec2(w, w * 117. / 208.)
    };
    let (r, response) = ui.allocate_exact_size(box_size, Sense::click_and_drag());
    let response = response
        .on_hover_cursor(CursorIcon::Crosshair)
        .on_hover_text(tr("Drag to select the sampled screen region."));
    if response.dragged()
        && let (Some(origin), Some(current)) = (
            ui.input(|i| i.pointer.press_origin()),
            response.interact_pointer_pos(),
        )
    {
        rect = drag_area(origin, current, r);
    }

    let pos =
        |i: usize| r.left_top() + r.size() * vec2(rect[i] as f32 * 0.01, rect[i + 1] as f32 * 0.01);
    let area = Rect::from_two_pos(pos(0), pos(2));
    let painter = ui.painter();
    if let Some(tex) = &preview.texture {
        painter.image(
            tex.id(),
            r,
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            Color32::WHITE,
        );
        let dim = Color32::from_black_alpha(110);
        for strip in [
            Rect::from_min_max(r.left_top(), pos2(r.right(), area.top())),
            Rect::from_min_max(pos2(r.left(), area.bottom()), r.right_bottom()),
            Rect::from_min_max(pos2(r.left(), area.top()), pos2(area.left(), area.bottom())),
            Rect::from_min_max(
                pos2(area.right(), area.top()),
                pos2(r.right(), area.bottom()),
            ),
        ] {
            if strip.width() > 0. && strip.height() > 0. {
                painter.rect_filled(strip, 0., dim);
            }
        }
    } else {
        painter.rect_filled(r, 3., Color32::from_gray(47));
        painter.rect_filled(area, 2., GREEN.gamma_multiply(0.22));
        if active {
            let galley = painter.layout(
                tr("Waiting for screen preview…").into(),
                FontId::proportional(11.),
                Color32::LIGHT_GRAY,
                (r.width() - 16.).max(32.),
            );
            painter.galley(
                r.center() - galley.size() * 0.5,
                galley,
                Color32::LIGHT_GRAY,
            );
        }
    }
    painter.rect_stroke(area, 2., Stroke::new(1., GREEN), StrokeKind::Inside);

    if rect != before {
        for (k, v) in SIZE_KEYS.into_iter().zip(rect) {
            edit.0.insert(k, Preference::Number(v));
        }
    }
    let mut fps =
        value(edit, FPS_KEY, i32::from(DEFAULT_FPS)).clamp(i32::from(FPS_MIN), i32::from(FPS_MAX));
    if ui
        .add(
            Slider::new(&mut fps, i32::from(FPS_MIN)..=i32::from(FPS_MAX))
                .text(tr(FPS_KEY))
                .suffix(" fps"),
        )
        .changed()
    {
        edit.0.insert(FPS_KEY, Preference::Number(fps));
    }
}

fn additional(ui: &mut Ui, edit: &mut Editor, fill: bool, preview: &mut AmbientPreview) {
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
        "Ambient" => ambient_controls(ui, edit, preview),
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
    preview: &mut AmbientPreview,
) {
    let k = port_key(None, LINK_PORTS);
    let mut global = form.get(&k) != Some(&Preference::Toggle(false));
    let link_label = if v2::lighting(p.pid) {
        "Use the same effect on both speakers"
    } else {
        LINK_PORTS
    };
    if ui.checkbox(&mut global, tr(link_label)).changed() {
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
    for k in AMBIENT_KEYS.into_iter().chain(["Color boost"]) {
        if let Some(v) = get(k) {
            ed.0.insert(k, v.clone());
        }
    }
    let old = ed.clone();
    ui.push_id(zone, |ui| {
        ed.show_port(ui, presets::quick_field(p.pid));
        let fill = old.name() != ed.name();
        if ed.name() == "Ambient"
            || presets::quick_field(p.pid).is_some_and(|f| f.options.iter().any(|v| v == ed.name()))
        {
            additional(ui, &mut ed, fill, preview);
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
fn ambient_notice(wayland: bool) -> &'static str {
    if wayland {
        tr(
            "On Wayland, choose one monitor for all Ambient effects, including in the tray. UnSynapsed uses only average colors and saves no images or permissions.",
        )
    } else {
        tr(
            "Ambient samples the selected area of your primary display while the effect runs, including in the tray. Only the average color is used. No images are saved.",
        )
    }
}

pub(super) fn ambient_caption() -> &'static str {
    #[cfg(target_os = "linux")]
    let wayland = crate::foreground::LINUX_SESSION.wayland;
    #[cfg(not(target_os = "linux"))]
    let wayland = false;
    ambient_notice(wayland)
}

impl App {
    pub(super) fn edit_port_effects(&mut self, ui: &mut Ui, p: &Product, form: &mut Form) {
        let target = Output::Product(p.model);
        let map = self
            .studio_map(target)
            .and_then(|(_, frames, m)| frames.then_some(m).flatten());
        let items = zones(p, form, map.as_ref());
        if items.is_empty() {
            caption(ui, tr("Connect a strip or fan to edit effects."));
            return;
        }
        let before = form.saved.clone();
        let before_draft = form.draft.clone();
        fields(ui, p, form, &items, &mut self.product.ambient_preview);
        self.finish_local_gesture(ui, p, form, before_draft);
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
        let ambient = program.screen();
        if ambient {
            caption(ui, ambient_caption());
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
            } else if program.screen() && !crate::catalog::scenes::ambient_available() {
                caption(
                    ui,
                    tr("Ambient needs a compatible desktop screen capture service."),
                );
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
        let auto = ready && !ambient && !unsaved && before != form.saved;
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn drag_area_clamps_normalizes_and_enforces_positive_extent() {
        let bounds = Rect::from_min_size(pos2(10., 20.), vec2(200., 100.));
        assert_eq!(
            drag_area(pos2(60., 45.), pos2(160., 95.), bounds),
            [25, 25, 75, 75]
        );
        // Reversed drag direction normalizes min/max.
        assert_eq!(
            drag_area(pos2(160., 95.), pos2(60., 45.), bounds),
            [25, 25, 75, 75]
        );
        // Out-of-bounds coordinates clamp to 0..=100.
        assert_eq!(
            drag_area(pos2(-50., -10.), pos2(400., 300.), bounds),
            [0, 0, 100, 100]
        );
        // Zero-width/height drag enforces positive extent, including at both edges.
        assert_eq!(
            drag_area(pos2(10., 20.), pos2(10., 20.), bounds),
            [0, 0, 1, 1]
        );
        assert_eq!(
            drag_area(pos2(210., 120.), pos2(210., 120.), bounds),
            [99, 99, 100, 100]
        );
        assert_eq!(
            drag_area(pos2(110., 70.), pos2(110., 70.), bounds),
            [50, 50, 51, 51]
        );
    }

    #[test]
    fn ambient_preview_stops_when_controls_leave_frame() {
        let ctx = Context::default();
        let mut preview = AmbientPreview::default();
        preview.last_gen = 7;
        let mut editor = Editor::read(|_| None);
        preview.handle = Some(unsynapsed_engine::screencast::open_preview());
        #[cfg(target_os = "linux")]
        assert!(unsynapsed_engine::screencast::capturing());

        // While ambient_controls renders this frame, end_frame keeps the preview alive.
        crate::ui::offscreen_frame(&ctx, RawInput::default(), |ui| {
            ambient_controls(ui, &mut editor, &mut preview);
            preview.end_frame();
        });
        assert!(preview.handle.is_some());
        #[cfg(target_os = "linux")]
        assert!(unsynapsed_engine::screencast::capturing());

        // Once ambient_controls is no longer drawn, end_frame immediately releases it.
        crate::ui::offscreen_frame(&ctx, RawInput::default(), |_| {
            preview.end_frame();
        });
        assert!(preview.handle.is_none());
        assert!(preview.texture.is_none());
        assert_eq!(preview.last_gen, 0);
        #[cfg(target_os = "linux")]
        assert!(!unsynapsed_engine::screencast::capturing());
    }
}
