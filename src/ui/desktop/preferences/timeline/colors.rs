//! One draggable gradient on the same 0–1000 scale as the timeline.
use super::*;

const NEUTRAL_SHADE: u8 = 50;
pub(super) const MAX_SWATCHES: usize = 8;
pub(super) fn add_swatch(swatches: &mut Vec<Rgb>, rgb: Rgb) -> bool {
    if swatches.contains(&rgb) {
        return false;
    }
    if swatches.len() >= MAX_SWATCHES {
        swatches.remove(0);
    }
    swatches.push(rgb);
    true
}
pub(super) fn remove_swatch(swatches: &mut Vec<Rgb>, index: usize) {
    if index < swatches.len() {
        swatches.remove(index);
    }
}
fn shaded(base: Rgb, value: u8) -> Rgb {
    let t = f32::from(value.abs_diff(NEUTRAL_SHADE)) / 50.;
    let target = if value < NEUTRAL_SHADE { 0. } else { 255. };
    std::array::from_fn(|i| {
        let c = f32::from(base[i]);
        (c + (target - c) * t).round().clamp(0., 255.) as u8
    })
}
#[derive(Clone, Copy)]
struct Shade {
    base: Rgb,
    value: u8,
}
#[derive(Default)]
pub(super) struct Stops {
    selected: u16,
    dragging: bool,
    layer: Option<usize>,
    shades: BTreeMap<u16, Shade>,
    eyedropper: bool,
}
impl Stops {
    pub(super) fn eyedropper_armed(&self) -> bool {
        self.eyedropper
    }
    fn color_key(&self, l: &Layer) -> Option<u16> {
        match l.kind {
            Kind::Battery => None,
            Kind::Reactive | Kind::Static if l.kind == Kind::Reactive && l.motion.random_color => {
                None
            }
            Kind::Reactive | Kind::Static => Some(0),
            Kind::Fire | Kind::Tidal | Kind::Audio if !l.motion.palette => Some(0),
            _ if l.kind.has_gradient() && !l.motion.palette => None,
            _ => Some(self.selected),
        }
    }
    pub(super) fn active_color(&self, l: &Layer) -> Option<Rgb> {
        let key = self.color_key(l)?;
        if l.kind == Kind::Reactive {
            Some(l.gradient(0))
        } else {
            l.stops.get(&key).copied()
        }
    }
    /// Set the active palette entry, exactly as editing the colour field does.
    pub(super) fn apply_picked(&mut self, l: &mut Layer, rgb: Rgb) -> bool {
        if self.color_key(l).is_none() {
            return false;
        }
        if l.kind == Kind::Reactive {
            self.shades.remove(&0);
            let changed = l.stops.get(&0) != Some(&rgb) || l.stops.get(&1000) != Some(&rgb);
            if changed {
                l.stops = BTreeMap::from([(0, rgb), (1000, rgb)]);
            }
            return changed;
        }
        let key = if l.kind == Kind::Static
            || matches!(l.kind, Kind::Fire | Kind::Tidal | Kind::Audio) && !l.motion.palette
        {
            0
        } else {
            if !l.stops.contains_key(&self.selected) {
                self.selected = 0;
            }
            self.selected
        };
        self.shades.remove(&key);
        let changed = l.stops.get(&key) != Some(&rgb);
        if changed {
            l.stops.insert(key, rgb);
        }
        changed
    }
    fn eyedropper_row(&mut self, ui: &mut Ui, preview_open: bool) {
        if !preview_open {
            self.eyedropper = false;
        }
        ui.horizontal_wrapped(|ui| {
            let response = ui.add_enabled(
                preview_open,
                Button::new(tr("Eyedropper")).selected(self.eyedropper),
            );
            let response = if preview_open {
                response.on_hover_text(tr("Click the preview to pick a color."))
            } else {
                response
                    .on_disabled_hover_text(tr("Open the Ambient preview to use the eyedropper."))
            };
            if preview_open && response.clicked() {
                self.eyedropper = !self.eyedropper;
            }
        });
        if !preview_open {
            caption(ui, tr("Open the Ambient preview to use the eyedropper."));
        } else if self.eyedropper {
            caption(ui, tr("Click the preview to pick a color."));
        }
    }
    fn swatch_row(&mut self, ui: &mut Ui, l: &mut Layer, swatches: &mut Vec<Rgb>) {
        let active = self.active_color(l);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            ui.label(tr("Swatches"));
            if ui
                .add_enabled(active.is_some(), Button::new("+").small())
                .on_hover_text(tr("Save the active color as a swatch."))
                .clicked()
                && let Some(rgb) = active
            {
                add_swatch(swatches, rgb);
            }
            let mut remove = None;
            let mut select = None;
            for (i, &rgb) in swatches.iter().enumerate() {
                let (rect, response) = ui.allocate_exact_size(vec2(20., 20.), Sense::click());
                let selected = active == Some(rgb);
                let painter = ui.painter();
                painter.circle_filled(rect.center(), 8., swatch(rgb));
                painter.circle_stroke(
                    rect.center(),
                    8.,
                    Stroke::new(
                        if selected { 2. } else { 1. },
                        if selected {
                            GREEN
                        } else if response.hovered() {
                            INK
                        } else {
                            SOFT
                        },
                    ),
                );
                let response = response.on_hover_text(tr(
                    "Click a swatch to use its color. Right-click to remove it.",
                ));
                if response.secondary_clicked() {
                    remove = Some(i);
                } else if response.clicked() {
                    select = Some(rgb);
                }
            }
            if let Some(i) = remove {
                remove_swatch(swatches, i);
            } else if let Some(rgb) = select {
                self.apply_picked(l, rgb);
            }
        });
    }
    fn sync_shade(&mut self, key: u16, rgb: Rgb) -> u8 {
        let state = self.shades.entry(key).or_insert(Shade {
            base: rgb,
            value: NEUTRAL_SHADE,
        });
        if shaded(state.base, state.value) != rgb {
            state.base = rgb;
            state.value = NEUTRAL_SHADE;
        }
        state.value
    }
    fn set_shade(&mut self, key: u16, rgb: &mut Rgb, value: u8) -> bool {
        self.sync_shade(key, *rgb);
        let state = self.shades.entry(key).or_insert(Shade {
            base: *rgb,
            value: NEUTRAL_SHADE,
        });
        state.value = value;
        let next = shaded(state.base, value);
        let changed = next != *rgb;
        *rgb = next;
        changed
    }
    fn shade_slider(&mut self, ui: &mut Ui, key: u16, rgb: &mut Rgb) -> bool {
        let mut value = self.sync_shade(key, *rgb);
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label(tr("Shade"));
            if ui
                .add(Slider::new(&mut value, 0..=100))
                .on_hover_text(tr(
                    "Drag to darken or lighten the active color. 50 keeps the selected color.",
                ))
                .changed()
            {
                changed = self.set_shade(key, rgb, value);
            }
        });
        changed
    }
    fn insert(&mut self, l: &mut Layer, x: u16) {
        if l.stops.len() < 64 && !l.stops.contains_key(&x) {
            l.stops.insert(x, l.gradient(x));
        }
        if l.stops.contains_key(&x) {
            self.selected = x;
        }
    }
    fn move_to(&mut self, l: &mut Layer, x: u16) {
        if !matches!(self.selected, 0 | 1000)
            && !l.stops.contains_key(&x)
            && let Some(c) = l.stops.remove(&self.selected)
        {
            l.stops.insert(x, c);
            self.selected = x;
        }
    }
    fn bar(&mut self, ui: &mut Ui, l: &mut Layer) {
        let (r, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 40.), Sense::click_and_drag());
        let strip = r.shrink2(vec2(7., 0.));
        let y = strip.top() + 21.;
        let x = |a: u16| strip.left() + strip.width() * a as f32 * 0.001;
        let time = |px: f32| {
            ((px - strip.left()) / strip.width() * 1000.)
                .round()
                .clamp(0., 1000.) as u16
        };
        if response.drag_started() || response.clicked() {
            let origin = ui
                .input(|i| i.pointer.press_origin())
                .or(response.interact_pointer_pos());
            if let Some(p) = origin
                && let Some(&k) = l
                    .stops
                    .keys()
                    .min_by_key(|&&k| ((x(k) - p.x).abs() * 10.) as i32)
            {
                if (x(k) - p.x).abs() <= 6. {
                    self.selected = k;
                } else {
                    self.insert(l, time(p.x));
                }
                self.dragging =
                    !matches!(self.selected, 0 | 1000) && (x(self.selected) - p.x).abs() <= 6.;
            }
        }
        if self.dragging
            && response.dragged()
            && let Some(p) = response.interact_pointer_pos()
        {
            self.move_to(l, time(p.x));
        }
        if !ui.input(|i| i.pointer.primary_down()) {
            self.dragging = false;
        }
        let p = ui.painter();
        let mut mesh = Mesh::default();
        for (i, (&stop, &color)) in l.stops.iter().enumerate() {
            mesh.colored_vertex(pos2(x(stop), strip.top() + 2.), swatch(color));
            mesh.colored_vertex(pos2(x(stop), y), swatch(color));
            let i = (i * 2) as u32;
            if i > 0 {
                mesh.add_triangle(i - 2, i - 1, i);
                mesh.add_triangle(i, i - 1, i + 1);
            }
        }
        p.add(Shape::mesh(mesh));
        for (&stop, &c) in &l.stops {
            let a = pos2(x(stop), y + 8.);
            let color = if stop == self.selected { GREEN } else { SOFT };
            p.circle_filled(a, 6., Color32::BLACK);
            p.circle_filled(a, 3.5, swatch(c));
            p.circle_stroke(a, 6., Stroke::new(1.5, color));
        }
        response
            .on_hover_and_drag_cursor(CursorIcon::PointingHand)
            .on_hover_text(tr(
                "Click to add a color stop. Drag an interior stop to move it.",
            ));
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        l: &mut Layer,
        position: u32,
        layer: usize,
        swatches: &mut Vec<Rgb>,
        preview_open: bool,
    ) {
        if self.layer != Some(layer) {
            self.layer = Some(layer);
            self.shades.clear();
        }
        if l.kind == Kind::Reactive {
            ui.add_enabled_ui(!l.motion.random_color, |ui| {
                let mut color = l.gradient(0);
                let picked = ui
                    .horizontal(|ui| {
                        ui.label(tr("Color"));
                        ui.color_edit_button_srgb(&mut color).changed()
                    })
                    .inner;
                if picked {
                    self.shades.remove(&0);
                }
                if picked || self.shade_slider(ui, 0, &mut color) {
                    l.stops = BTreeMap::from([(0, color), (1000, color)]);
                }
                self.eyedropper_row(ui, preview_open);
                self.swatch_row(ui, l, swatches);
            });
            return;
        }
        if l.kind == Kind::Battery || l.kind.has_gradient() && !l.motion.palette {
            return;
        }
        if l.kind == Kind::Static
            || matches!(l.kind, Kind::Fire | Kind::Tidal | Kind::Audio) && !l.motion.palette
        {
            let picked = ui
                .horizontal(|ui| {
                    ui.label(tr("Color"));
                    let mut picked = false;
                    if let Some(rgb) = l.stops.get_mut(&0) {
                        picked = ui.color_edit_button_srgb(rgb).changed();
                    }
                    picked
                })
                .inner;
            if picked {
                self.shades.remove(&0);
            }
            if let Some(rgb) = l.stops.get_mut(&0) {
                self.shade_slider(ui, 0, rgb);
            }
            if l.kind != Kind::Static {
                let mut alt = l.gradient(500);
                let picked = ui
                    .horizontal(|ui| ui.color_edit_button_srgb(&mut alt).changed())
                    .inner;
                if picked {
                    self.shades.remove(&500);
                }
                if picked || self.shade_slider(ui, 500, &mut alt) {
                    l.stops.insert(500, alt);
                }
            }
            self.eyedropper_row(ui, preview_open);
            self.swatch_row(ui, l, swatches);
            return;
        }
        if !l.stops.contains_key(&self.selected) {
            self.selected = 0;
        }
        ui.label(tr("Color"));
        self.bar(ui, l);
        let selected = self.selected;
        ui.horizontal(|ui| {
            if let Some(c) = l.stops.get_mut(&selected)
                && ui.color_edit_button_srgb(c).changed()
            {
                self.shades.remove(&selected);
            }
            let editable = !matches!(selected, 0 | 1000);
            let mut value = selected as f32 / 10.;
            if ui
                .add_enabled(
                    editable,
                    DragValue::new(&mut value)
                        .range(0.0..=100.)
                        .fixed_decimals(1)
                        .speed(0.1)
                        .suffix("%"),
                )
                .changed()
            {
                self.move_to(l, (value * 10.).round() as u16);
            }
            if ui
                .add_enabled(editable, Button::new(tr("Remove")))
                .clicked()
            {
                l.stops.remove(&selected);
                self.selected = 0;
            }
        });
        let key = self.selected;
        if let Some(c) = l.stops.get_mut(&key) {
            self.shade_slider(ui, key, c);
        }
        self.eyedropper_row(ui, preview_open);
        self.swatch_row(ui, l, swatches);
        let t = ((position.saturating_sub(l.start) as u64 * 1000) / (l.end - l.start) as u64)
            .min(1000) as u16;
        if ui
            .add_enabled(
                l.stops.len() < 64 && !l.stops.contains_key(&t),
                Button::new(tr("Add color at playhead")),
            )
            .clicked()
        {
            self.insert(l, t);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::ambient_picker::sample_preview;
    use unsynapsed_engine::catalog::scenes::ambient::PreviewFrame;

    fn draw_panel(
        ctx: &Context,
        stops: &mut Stops,
        layer: &mut Layer,
        swatches: &mut Vec<Rgb>,
        preview_open: bool,
        events: Vec<Event>,
    ) -> FullOutput {
        crate::ui::offscreen_frame(
            ctx,
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320., 700.))),
                events,
                ..Default::default()
            },
            |ui| {
                ui.set_width(300.);
                stops.show(ui, layer, 0, 0, swatches, preview_open);
            },
        )
    }
    fn pointer(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }
    fn text_pos(frame: &FullOutput, text: &str) -> Pos2 {
        frame
            .shapes
            .iter()
            .rev()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == text => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing label {text:?}"))
    }
    fn has_text(frame: &FullOutput, text: &str) -> bool {
        frame
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == text))
    }
    #[allow(clippy::too_many_arguments)]
    fn click(
        ctx: &Context,
        stops: &mut Stops,
        layer: &mut Layer,
        swatches: &mut Vec<Rgb>,
        preview_open: bool,
        pos: Pos2,
        button: PointerButton,
    ) {
        draw_panel(
            ctx,
            stops,
            layer,
            swatches,
            preview_open,
            vec![Event::PointerMoved(pos), pointer(pos, button, true)],
        );
        draw_panel(
            ctx,
            stops,
            layer,
            swatches,
            preview_open,
            vec![pointer(pos, button, false)],
        );
    }
    fn swatch_center(frame: &FullOutput, rgb: Rgb) -> Pos2 {
        frame
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Circle(c) if c.fill == swatch(rgb) => Some(c.center),
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing swatch {rgb:?}"))
    }
    fn draw_picker(
        ctx: &Context,
        picker: &mut crate::ui::ambient_picker::AmbientPicker,
        area: &mut [u8; 4],
        armed: bool,
        events: Vec<Event>,
    ) -> (FullOutput, Option<Rgb>, bool) {
        let mut picked = None;
        let mut changed = false;
        let out = crate::ui::offscreen_frame(
            ctx,
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 700.))),
                events,
                ..Default::default()
            },
            |ui| {
                let (c, p) = picker.show_picking(ui, area, armed);
                changed = c;
                picked = p;
            },
        );
        (out, picked, changed)
    }

    #[test]
    fn swatch_book_dedupes_caps_and_removes() {
        let mut sw: Vec<Rgb> = Vec::new();
        assert!(add_swatch(&mut sw, [1, 2, 3]));
        assert!(add_swatch(&mut sw, [4, 5, 6]));
        assert!(!add_swatch(&mut sw, [1, 2, 3]), "duplicate is ignored");
        assert_eq!(sw, vec![[1, 2, 3], [4, 5, 6]]);
        for i in 10..(10 + MAX_SWATCHES as u8 + 2) {
            assert!(add_swatch(&mut sw, [i, i, i]));
        }
        assert_eq!(sw.len(), MAX_SWATCHES);
        assert_eq!(sw[0], [12, 12, 12], "oldest swatches are dropped");
        assert_eq!(sw[MAX_SWATCHES - 1], [19, 19, 19]);
        remove_swatch(&mut sw, 0);
        assert_eq!(sw.len(), MAX_SWATCHES - 1);
        assert_eq!(sw[0], [13, 13, 13]);
        remove_swatch(&mut sw, 99);
        assert_eq!(sw.len(), MAX_SWATCHES - 1);
    }

    #[test]
    fn swatch_row_adds_uses_and_removes_swatches() {
        let ctx = Context::default();
        let mut stops = Stops::default();
        let mut layer = Layer::new(Kind::Static, 4000);
        layer.stops = BTreeMap::from([(0, [10, 20, 30]), (1000, [10, 20, 30])]);
        let mut swatches: Vec<Rgb> = Vec::new();
        let frame = draw_panel(&ctx, &mut stops, &mut layer, &mut swatches, false, vec![]);
        let plus = text_pos(&frame, "+");
        click(
            &ctx,
            &mut stops,
            &mut layer,
            &mut swatches,
            false,
            plus,
            PointerButton::Primary,
        );
        assert_eq!(swatches, vec![[10, 20, 30]]);
        // Adding the same colour again does not duplicate it.
        click(
            &ctx,
            &mut stops,
            &mut layer,
            &mut swatches,
            false,
            plus,
            PointerButton::Primary,
        );
        assert_eq!(swatches, vec![[10, 20, 30]]);
        // Selecting the swatch restores the active colour.
        layer.stops.insert(0, [200, 100, 50]);
        let frame = draw_panel(&ctx, &mut stops, &mut layer, &mut swatches, false, vec![]);
        let chip = swatch_center(&frame, [10, 20, 30]);
        click(
            &ctx,
            &mut stops,
            &mut layer,
            &mut swatches,
            false,
            chip,
            PointerButton::Primary,
        );
        assert_eq!(layer.stops[&0], [10, 20, 30]);
        // Secondary-click removes the swatch.
        let frame = draw_panel(&ctx, &mut stops, &mut layer, &mut swatches, false, vec![]);
        let chip = swatch_center(&frame, [10, 20, 30]);
        click(
            &ctx,
            &mut stops,
            &mut layer,
            &mut swatches,
            false,
            chip,
            PointerButton::Secondary,
        );
        assert!(swatches.is_empty());
    }

    #[test]
    fn eyedropper_disables_without_preview_and_toggles_when_open() {
        let ctx = Context::default();
        let mut stops = Stops::default();
        let mut layer = Layer::new(Kind::Static, 4000);
        let mut swatches: Vec<Rgb> = Vec::new();
        let frame = draw_panel(&ctx, &mut stops, &mut layer, &mut swatches, false, vec![]);
        assert!(has_text(
            &frame,
            tr("Open the Ambient preview to use the eyedropper.")
        ));
        let button = text_pos(&frame, tr("Eyedropper"));
        click(
            &ctx,
            &mut stops,
            &mut layer,
            &mut swatches,
            false,
            button,
            PointerButton::Primary,
        );
        assert!(!stops.eyedropper_armed(), "disabled without a preview");
        draw_panel(&ctx, &mut stops, &mut layer, &mut swatches, true, vec![]);
        let frame = draw_panel(&ctx, &mut stops, &mut layer, &mut swatches, true, vec![]);
        let button = text_pos(&frame, tr("Eyedropper"));
        click(
            &ctx,
            &mut stops,
            &mut layer,
            &mut swatches,
            true,
            button,
            PointerButton::Primary,
        );
        assert!(stops.eyedropper_armed());
        let frame = draw_panel(&ctx, &mut stops, &mut layer, &mut swatches, true, vec![]);
        assert!(has_text(&frame, tr("Click the preview to pick a color.")));
        let button = text_pos(&frame, tr("Eyedropper"));
        click(
            &ctx,
            &mut stops,
            &mut layer,
            &mut swatches,
            true,
            button,
            PointerButton::Primary,
        );
        assert!(!stops.eyedropper_armed());
        click(
            &ctx,
            &mut stops,
            &mut layer,
            &mut swatches,
            true,
            button,
            PointerButton::Primary,
        );
        assert!(stops.eyedropper_armed());
        draw_panel(&ctx, &mut stops, &mut layer, &mut swatches, false, vec![]);
        assert!(
            !stops.eyedropper_armed(),
            "closing the preview disarms the eyedropper"
        );
    }

    #[test]
    fn armed_eyedropper_picks_a_pixel_from_the_preview_frame_without_capture() {
        let ctx = Context::default();
        let preview = PreviewFrame {
            width: 2,
            height: 2,
            rgb: vec![10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120],
        };
        assert_eq!(sample_preview(&preview, 0., 0.), Some([10, 20, 30]));
        assert_eq!(sample_preview(&preview, 1., 1.), Some([100, 110, 120]));
        assert_eq!(
            sample_preview(
                &PreviewFrame {
                    width: 0,
                    height: 0,
                    rgb: vec![]
                },
                0.,
                0.
            ),
            None
        );
        let mut picker = crate::ui::ambient_picker::AmbientPicker::default();
        picker.preview_frame_for_test(preview);
        let mut area = [0u8, 0, 100, 100];
        let (out, picked, _) = draw_picker(&ctx, &mut picker, &mut area, false, vec![]);
        assert!(picked.is_none());
        assert!(picker.preview_open(), "a delivered frame enables picking");
        let bounds = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Mesh(m) => Some(m.calc_bounds()),
                _ => None,
            })
            .expect("preview image");
        let mut stops = Stops::default();
        let mut layer = Layer::new(Kind::Static, 4000);
        layer.stops = BTreeMap::from([(0, [0, 0, 0]), (1000, [0, 0, 0])]);
        let mut swatches: Vec<Rgb> = Vec::new();
        let frame = draw_panel(
            &ctx,
            &mut stops,
            &mut layer,
            &mut swatches,
            picker.preview_open(),
            vec![],
        );
        let eye = text_pos(&frame, tr("Eyedropper"));
        click(
            &ctx,
            &mut stops,
            &mut layer,
            &mut swatches,
            true,
            eye,
            PointerButton::Primary,
        );
        assert!(stops.eyedropper_armed());
        // One unarmed-event frame so the canvas widget is registered for hit testing.
        draw_picker(
            &ctx,
            &mut picker,
            &mut area,
            stops.eyedropper_armed(),
            vec![],
        );
        let target = bounds.min + bounds.size() * vec2(0.75, 0.75);
        let (_, picked, changed) = draw_picker(
            &ctx,
            &mut picker,
            &mut area,
            stops.eyedropper_armed(),
            vec![
                Event::PointerMoved(target),
                pointer(target, PointerButton::Primary, true),
            ],
        );
        assert_eq!(picked, Some([100, 110, 120]));
        assert!(!changed);
        assert_eq!(
            area,
            [0, 0, 100, 100],
            "armed picking does not edit the region"
        );
        assert!(
            stops.apply_picked(&mut layer, picked.unwrap()),
            "picking changes the active color"
        );
        assert_eq!(layer.stops[&0], [100, 110, 120]);
        let (_, picked, _) = draw_picker(
            &ctx,
            &mut picker,
            &mut area,
            stops.eyedropper_armed(),
            vec![pointer(target, PointerButton::Primary, false)],
        );
        assert!(picked.is_none(), "releasing does not pick again");
        assert_eq!(picker.opens(), 0, "the Color Picker never requests capture");
    }

    #[test]
    fn picked_colors_apply_to_the_active_stop_for_each_color_kind() {
        let mut stops = Stops::default();
        let mut reactive = Layer::new(Kind::Reactive, 4000);
        assert!(stops.apply_picked(&mut reactive, [7, 8, 9]));
        assert_eq!(reactive.stops[&0], [7, 8, 9]);
        assert_eq!(reactive.stops[&1000], [7, 8, 9]);
        let mut static_layer = Layer::new(Kind::Static, 4000);
        assert!(stops.apply_picked(&mut static_layer, [4, 5, 6]));
        assert_eq!(static_layer.stops[&0], [4, 5, 6]);
        let mut wave = Layer::new(Kind::Wave, 4000);
        assert!(!stops.apply_picked(&mut wave, [1, 2, 3]), "no colour UI");
        wave.motion.palette = true;
        stops.selected = 500;
        assert!(stops.apply_picked(&mut wave, [1, 2, 3]));
        assert_eq!(wave.stops[&500], [1, 2, 3]);
        assert_eq!(wave.stops[&0], [68, 240, 30]);
    }

    #[test]
    fn shade_darkens_and_lightens_from_the_selected_color() {
        let base = [68, 240, 30];
        assert_eq!(shaded(base, 50), base);
        assert_eq!(shaded(base, 0), [0, 0, 0]);
        assert_eq!(shaded(base, 100), [255, 255, 255]);
        assert!(shaded(base, 25)[1] < base[1]);
        assert!(shaded(base, 75)[1] > base[1]);
        let mut stops = Stops::default();
        let mut rgb = base;
        assert!(!stops.set_shade(0, &mut rgb, 50));
        assert_eq!(rgb, base);
        assert!(stops.set_shade(0, &mut rgb, 100));
        assert_eq!(rgb, [255, 255, 255]);
        assert!(stops.set_shade(0, &mut rgb, 25));
        assert_eq!(rgb, shaded(base, 25));
        // A new swatch from the colour field becomes the new base.
        rgb = [10, 20, 30];
        assert_eq!(stops.sync_shade(0, rgb), 50);
        assert!(stops.set_shade(0, &mut rgb, 75));
        assert_eq!(rgb, shaded([10, 20, 30], 75));
    }
    #[test]
    fn add_and_drag_preserve_endpoint_colors_and_never_overwrite_a_stop() {
        let mut l = Layer::new(Kind::Gradient, 4000);
        let mut s = Stops::default();
        let c = l.gradient(250);
        s.insert(&mut l, 250);
        s.move_to(&mut l, 1000);
        s.move_to(&mut l, 500);
        assert_eq!(s.selected, 250);
        s.move_to(&mut l, 710);
        assert_eq!(l.stops[&710], c);
        assert!(!l.stops.contains_key(&250));
        assert!(l.stops.contains_key(&1000));
    }
}
