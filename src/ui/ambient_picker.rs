//! Shared Ambient screen-region picker, Edit region modal, and opt-in
//! downscaled screen preview lifecycle used by both device pages and Studio.
use super::*;
use unsynapsed_engine::{
    catalog::scenes::ambient,
    screencast::frame::PreviewFrame,
    studio::quick::{FPS_KEY, FPS_MAX, FPS_MIN, SIZE_KEYS},
};

pub(in crate::ui) fn ambient_notice(wayland: bool) -> &'static str {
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

pub(in crate::ui) fn ambient_caption() -> &'static str {
    #[cfg(target_os = "linux")]
    let wayland = crate::foreground::LINUX_SESSION.wayland;
    #[cfg(not(target_os = "linux"))]
    let wayland = false;
    ambient_notice(wayland)
}

const PRESETS: [(&str, [u8; 4]); 6] = [
    ("Full screen", [0, 0, 100, 100]),
    ("Left half", [0, 0, 50, 100]),
    ("Top half", [0, 0, 100, 50]),
    ("Right half", [50, 0, 100, 100]),
    ("Bottom half", [0, 50, 100, 100]),
    ("Center", [25, 25, 75, 75]),
];

#[derive(Default)]
pub(in crate::ui) struct AmbientPreview {
    session: Option<ambient::PreviewSession>,
    texture: Option<TextureHandle>,
    frame: Option<PreviewFrame>,
    last_gen: u64,
    size: [u32; 2],
    seen: bool,
    modal_open: Option<Id>,
}

impl AmbientPreview {
    pub(in crate::ui) fn stop(&mut self) {
        self.session = None;
        self.texture = None;
        self.frame = None;
        self.last_gen = 0;
        self.size = [0, 0];
        self.seen = false;
        self.modal_open = None;
        ambient::set_preview_wanted(false);
    }

    pub(in crate::ui) fn end_frame(&mut self) {
        if !std::mem::take(&mut self.seen) {
            if self.session.is_some()
                || self.texture.is_some()
                || self.frame.is_some()
                || self.last_gen != 0
                || self.size != [0, 0]
                || self.modal_open.is_some()
            {
                self.session = None;
                self.texture = None;
                self.frame = None;
                self.last_gen = 0;
                self.size = [0, 0];
                self.modal_open = None;
            }
            ambient::set_preview_wanted(false);
        }
    }

    pub(in crate::ui) fn frame(&self) -> Option<&PreviewFrame> {
        self.frame.as_ref()
    }

    #[cfg(test)]
    pub(in crate::ui) fn open_for_test(&mut self) {
        self.session = Some(ambient::open_preview());
    }

    #[cfg(test)]
    pub(in crate::ui) fn set_last_gen_for_test(&mut self, generation: u64) {
        self.last_gen = generation;
    }

    #[cfg(test)]
    pub(in crate::ui) fn is_active(&self) -> bool {
        self.session.is_some()
    }

    #[cfg(test)]
    pub(in crate::ui) fn has_texture(&self) -> bool {
        self.texture.is_some()
    }

    #[cfg(test)]
    pub(in crate::ui) fn last_gen(&self) -> u64 {
        self.last_gen
    }
}

impl Drop for AmbientPreview {
    fn drop(&mut self) {
        ambient::set_preview_wanted(false);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum RegionDrag {
    Resize {
        left: bool,
        right: bool,
        top: bool,
        bottom: bool,
    },
    Move,
    #[default]
    Draw,
}

#[derive(Clone, Copy, Default)]
struct DragState {
    mode: RegionDrag,
    initial: [u8; 4],
    origin: Pos2,
}

fn pct_axis(val: f32, min: f32, size: f32) -> i32 {
    if size <= 0. {
        return 0;
    }
    (((val - min) / size).clamp(0., 1.) * 100.).round() as i32
}

pub(in crate::ui) fn drag_area(origin: Pos2, current: Pos2, bounds: Rect) -> [u8; 4] {
    let x0 = pct_axis(origin.x, bounds.left(), bounds.width());
    let x1 = pct_axis(current.x, bounds.left(), bounds.width());
    let y0 = pct_axis(origin.y, bounds.top(), bounds.height());
    let y1 = pct_axis(current.y, bounds.top(), bounds.height());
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
    [left as u8, top as u8, right as u8, bottom as u8]
}

pub(in crate::ui) fn hit_region_drag(pos: Pos2, area_rect: Rect) -> RegionDrag {
    const CORNER_R: f32 = 6.;
    const EDGE_R: f32 = 5.;

    let dl = (pos.x - area_rect.left()).abs();
    let dr = (pos.x - area_rect.right()).abs();
    let dt = (pos.y - area_rect.top()).abs();
    let db = (pos.y - area_rect.bottom()).abs();

    let mut near_l = dl <= CORNER_R;
    let mut near_r = dr <= CORNER_R;
    if near_l && near_r {
        if dl <= dr {
            near_r = false;
        } else {
            near_l = false;
        }
    }
    let mut near_t = dt <= CORNER_R;
    let mut near_b = db <= CORNER_R;
    if near_t && near_b {
        if dt <= db {
            near_b = false;
        } else {
            near_t = false;
        }
    }
    if (near_l || near_r) && (near_t || near_b) {
        return RegionDrag::Resize {
            left: near_l,
            right: near_r,
            top: near_t,
            bottom: near_b,
        };
    }

    let in_y = pos.y >= area_rect.top() - EDGE_R && pos.y <= area_rect.bottom() + EDGE_R;
    let in_x = pos.x >= area_rect.left() - EDGE_R && pos.x <= area_rect.right() + EDGE_R;
    let edge_l = in_y && dl <= EDGE_R;
    let edge_r = in_y && dr <= EDGE_R;
    if edge_l || edge_r {
        let left = edge_l && (!edge_r || dl <= dr);
        return RegionDrag::Resize {
            left,
            right: !left,
            top: false,
            bottom: false,
        };
    }
    let edge_t = in_x && dt <= EDGE_R;
    let edge_b = in_x && db <= EDGE_R;
    if edge_t || edge_b {
        let top = edge_t && (!edge_b || dt <= db);
        return RegionDrag::Resize {
            left: false,
            right: false,
            top,
            bottom: !top,
        };
    }

    if area_rect.contains(pos) {
        RegionDrag::Move
    } else {
        RegionDrag::Draw
    }
}

pub(in crate::ui) fn apply_region_drag(
    mode: RegionDrag,
    initial: [u8; 4],
    origin: Pos2,
    current: Pos2,
    bounds: Rect,
) -> [u8; 4] {
    match mode {
        RegionDrag::Draw => drag_area(origin, current, bounds),
        RegionDrag::Move => {
            let w = initial[2].saturating_sub(initial[0]).clamp(1, 100);
            let h = initial[3].saturating_sub(initial[1]).clamp(1, 100);
            let dx = if bounds.width() > 0. {
                ((current.x - origin.x) / bounds.width() * 100.).round() as i32
            } else {
                0
            };
            let dy = if bounds.height() > 0. {
                ((current.y - origin.y) / bounds.height() * 100.).round() as i32
            } else {
                0
            };
            let l = (i32::from(initial[0]) + dx).clamp(0, 100 - i32::from(w)) as u8;
            let t = (i32::from(initial[1]) + dy).clamp(0, 100 - i32::from(h)) as u8;
            [l, t, l + w, t + h]
        }
        RegionDrag::Resize {
            left,
            right,
            top,
            bottom,
        } => {
            let [mut l, mut t, mut r, mut b] = initial;
            let px = pct_axis(current.x, bounds.left(), bounds.width()) as u8;
            let py = pct_axis(current.y, bounds.top(), bounds.height()) as u8;
            if left {
                l = px.min(r.saturating_sub(1));
            }
            if right {
                r = px.max(l.saturating_add(1)).min(100);
            }
            if top {
                t = py.min(b.saturating_sub(1));
            }
            if bottom {
                b = py.max(t.saturating_add(1)).min(100);
            }
            [l, t, r, b]
        }
    }
}

fn drag_cursor(drag: RegionDrag, dragging: bool) -> CursorIcon {
    match drag {
        RegionDrag::Resize {
            left: true,
            top: true,
            ..
        }
        | RegionDrag::Resize {
            right: true,
            bottom: true,
            ..
        } => CursorIcon::ResizeNwSe,
        RegionDrag::Resize {
            right: true,
            top: true,
            ..
        }
        | RegionDrag::Resize {
            left: true,
            bottom: true,
            ..
        } => CursorIcon::ResizeNeSw,
        RegionDrag::Resize { left: true, .. } | RegionDrag::Resize { right: true, .. } => {
            CursorIcon::ResizeHorizontal
        }
        RegionDrag::Resize { top: true, .. } | RegionDrag::Resize { bottom: true, .. } => {
            CursorIcon::ResizeVertical
        }
        RegionDrag::Resize { .. } => CursorIcon::Default,
        RegionDrag::Move => {
            if dragging {
                CursorIcon::Grabbing
            } else {
                CursorIcon::Grab
            }
        }
        RegionDrag::Draw => CursorIcon::Crosshair,
    }
}

// Paint the monitor and its sampled area instead of relying on font glyphs.
fn screen_region_icon(ui: &mut Ui, selected: bool, label: &str, region: [u8; 4]) -> bool {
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

fn preview_toggle(ui: &mut Ui, preview: &mut AmbientPreview, preview_avail: bool) {
    if !preview_avail {
        return;
    }
    if preview.session.as_ref().is_some_and(|s| !s.is_alive()) {
        preview.session = None;
    }
    let capturing = ambient::preview_capturing();
    if preview.session.is_some() {
        if command(ui, tr("Stop preview")).clicked() {
            let open = preview.modal_open;
            preview.stop();
            preview.seen = true;
            preview.modal_open = open;
        }
    } else if !capturing && command(ui, tr("Enable Preview")).clicked() {
        let session = ambient::open_preview();
        if session.is_alive() {
            preview.session = Some(session);
        }
    }
}

fn preset_row(ui: &mut Ui, area: &mut [u8; 4], open_custom: Option<&mut bool>) {
    let is_custom = !PRESETS.iter().any(|(_, r)| r == area);
    ui.horizontal_wrapped(|ui| {
        for (label, region) in PRESETS {
            if screen_region_icon(ui, *area == region, tr(label), region) {
                *area = region;
            }
        }
        if let Some(open) = open_custom
            && ui.selectable_label(is_custom, tr("Custom")).clicked()
        {
            *open = true;
        }
    });
}

fn percent_fields(ui: &mut Ui, area: &mut [u8; 4]) {
    ui.horizontal_wrapped(|ui| {
        for (i, label) in SIZE_KEYS.iter().enumerate() {
            ui.label(tr(label));
            let range = if i < 2 {
                0..=area[i + 2].saturating_sub(1)
            } else {
                area[i - 2].saturating_add(1).min(100)..=100
            };
            ui.add(DragValue::new(&mut area[i]).range(range).suffix("%"));
        }
    });
}

fn region_canvas(
    ui: &mut Ui,
    area: &mut [u8; 4],
    preview: &AmbientPreview,
    max_w: f32,
    max_h: f32,
    active: bool,
    id_salt: &str,
) {
    let box_size = if preview.size[0] > 0 && preview.size[1] > 0 {
        let aspect = preview.size[0] as f32 / preview.size[1] as f32;
        if max_w / aspect <= max_h {
            vec2(max_w, (max_w / aspect).max(32.))
        } else {
            vec2((max_h * aspect).min(max_w).max(32.), max_h)
        }
    } else {
        let w = max_w;
        vec2(w, (w * 9. / 16.).min(max_h).max(32.))
    };
    let (r, response) = ui.allocate_exact_size(box_size, Sense::click_and_drag());
    let rect_for = |a: [u8; 4]| {
        let p0 = r.left_top() + r.size() * vec2(a[0] as f32 * 0.01, a[1] as f32 * 0.01);
        let p1 = r.left_top() + r.size() * vec2(a[2] as f32 * 0.01, a[3] as f32 * 0.01);
        Rect::from_two_pos(p0, p1)
    };
    let drag_id = ui.id().with(("ambient-region-drag", id_salt));
    let mut drag = ui.data(|d| d.get_temp::<DragState>(drag_id));

    if response.drag_started_by(PointerButton::Primary)
        && let Some(origin) = ui
            .input(|i| i.pointer.press_origin())
            .or(response.interact_pointer_pos())
    {
        let mode = hit_region_drag(origin, rect_for(*area));
        let state = DragState {
            mode,
            initial: *area,
            origin,
        };
        ui.data_mut(|d| d.insert_temp(drag_id, state));
        drag = Some(state);
    }
    if response.dragged()
        && let Some(state) = drag
        && let Some(current) = response.interact_pointer_pos()
    {
        *area = apply_region_drag(state.mode, state.initial, state.origin, current, r);
    }
    if !ui.input(|i| i.pointer.primary_down()) {
        ui.data_mut(|d| d.remove_temp::<DragState>(drag_id));
        drag = None;
    }

    let area_rect = rect_for(*area);
    let hover_mode = response.hover_pos().map(|p| hit_region_drag(p, area_rect));
    if let Some(state) = drag {
        ui.ctx().set_cursor_icon(drag_cursor(state.mode, true));
    } else if let Some(mode) = hover_mode {
        ui.ctx().set_cursor_icon(drag_cursor(mode, false));
    }
    response.on_hover_text(tr(
        "Drag handles to resize, drag inside to move, or drag outside to draw.",
    ));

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
            Rect::from_min_max(r.left_top(), pos2(r.right(), area_rect.top())),
            Rect::from_min_max(pos2(r.left(), area_rect.bottom()), r.right_bottom()),
            Rect::from_min_max(
                pos2(r.left(), area_rect.top()),
                pos2(area_rect.left(), area_rect.bottom()),
            ),
            Rect::from_min_max(
                pos2(area_rect.right(), area_rect.top()),
                pos2(r.right(), area_rect.bottom()),
            ),
        ] {
            if strip.width() > 0. && strip.height() > 0. {
                painter.rect_filled(strip, 0., dim);
            }
        }
    } else {
        painter.rect_filled(r, 3., Color32::from_gray(47));
        painter.rect_filled(area_rect, 2., GREEN.gamma_multiply(0.22));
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
    painter.rect_stroke(area_rect, 2., Stroke::new(1.5, GREEN), StrokeKind::Inside);

    // 8 corner and edge resize handles
    let handles = [
        area_rect.left_top(),
        area_rect.center_top(),
        area_rect.right_top(),
        area_rect.right_center(),
        area_rect.right_bottom(),
        area_rect.center_bottom(),
        area_rect.left_bottom(),
        area_rect.left_center(),
    ];
    for pt in handles {
        let h = Rect::from_center_size(pt, vec2(6., 6.));
        painter.rect_filled(h, 1., Color32::from_gray(22));
        painter.rect_stroke(h, 1., Stroke::new(1., GREEN), StrokeKind::Inside);
    }

    // Live % readout pill inside the selected box when it fits
    let [l, t, right, bottom] = *area;
    let readout = format!(
        "{l}%, {t}% · {}% × {}%",
        right.saturating_sub(l),
        bottom.saturating_sub(t)
    );
    let galley = painter.layout_no_wrap(readout, FontId::proportional(10.5), Color32::WHITE);
    let pad = vec2(6., 3.);
    let pill_size = galley.size() + pad * 2.;
    if area_rect.width() >= pill_size.x + 8. && area_rect.height() >= pill_size.y + 8. {
        let pill = Rect::from_center_size(area_rect.center(), pill_size);
        painter.rect_filled(pill, 3., Color32::from_black_alpha(150));
        painter.galley(pill.min + pad, galley, Color32::WHITE);
    }
}

pub(in crate::ui) fn show_ambient_controls(
    ui: &mut Ui,
    area: &mut [u8; 4],
    fps: &mut u8,
    blend: &mut u8,
    preview: &mut AmbientPreview,
    modal_id: Id,
) -> bool {
    preview.seen = true;
    if preview.session.as_ref().is_some_and(|s| !s.is_alive()) {
        preview.session = None;
    }
    let before_area = *area;
    let before_fps = *fps;
    let before_blend = *blend;

    let preview_avail = ambient::preview_available();
    let active = preview_avail && (preview.session.is_some() || ambient::preview_capturing());
    if active {
        ambient::set_preview_wanted(true);
        ui.ctx().request_repaint_after(Duration::from_millis(250));
        if let Some((generation, frame)) = ambient::take_preview(preview.last_gen) {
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
            preview.frame = Some(frame);
        }
    } else if preview.texture.is_some()
        || preview.frame.is_some()
        || preview.last_gen != 0
        || preview.size != [0, 0]
    {
        preview.texture = None;
        preview.frame = None;
        preview.last_gen = 0;
        preview.size = [0, 0];
    }

    let mut open_modal = false;
    ui.horizontal_wrapped(|ui| {
        preview_toggle(ui, preview, preview_avail);
        if command(ui, tr("Edit region")).clicked() {
            open_modal = true;
        }
    });

    ui.label(tr("Region"));
    preset_row(ui, area, Some(&mut open_modal));
    percent_fields(ui, area);

    let max_w = ui.available_width().clamp(1., 234.);
    region_canvas(ui, area, preview, max_w, 135., active, "inline");

    let mut smoothing = (*blend).clamp(0, 100);
    if ui
        .add(
            Slider::new(&mut smoothing, 0..=100)
                .text(tr("Blend"))
                .suffix("%"),
        )
        .on_hover_text(tr("Adjust how accurate the averaged color will be."))
        .changed()
    {
        *blend = smoothing;
    }

    let mut rate = (*fps).clamp(FPS_MIN, FPS_MAX);
    if ui
        .add(
            Slider::new(&mut rate, FPS_MIN..=FPS_MAX)
                .text(tr(FPS_KEY))
                .suffix(" fps"),
        )
        .changed()
    {
        *fps = rate;
    }

    if open_modal {
        preview.modal_open = Some(modal_id);
    }

    if preview.modal_open == Some(modal_id) {
        let mut close = false;
        let active_now =
            preview_avail && (preview.session.is_some() || ambient::preview_capturing());
        let modal = Modal::new(modal_id).show(ui.ctx(), |ui| {
            ui.set_width(580.);
            heading(ui, tr("Edit region"));
            ui.horizontal_wrapped(|ui| {
                preset_row(ui, area, None);
                preview_toggle(ui, preview, preview_avail);
            });
            region_canvas(ui, area, preview, 560., 315., active_now, "modal");
            percent_fields(ui, area);
            ui.horizontal(|ui| {
                if primary(ui, tr("Done"), true) {
                    close = true;
                }
            });
        });
        if close || modal.should_close() {
            preview.modal_open = None;
        }
    }

    *area != before_area || *fps != before_fps || *blend != before_blend
}

#[cfg(test)]
pub(in crate::ui) static PREVIEW_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    fn find_label(frame: &FullOutput, text: &str) -> Pos2 {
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

    fn click_events(pos: Pos2) -> [Vec<Event>; 2] {
        [
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        ]
    }

    #[test]
    fn region_drag_handles_resize_move_and_draw_within_bounds() {
        let bounds = Rect::from_min_size(pos2(0., 0.), vec2(200., 100.));
        let initial = [20u8, 20, 60, 60];
        let area_rect = Rect::from_min_max(pos2(40., 20.), pos2(120., 60.));

        // All 8 resize handles hit accurately.
        let expected_handles = [
            (pos2(40., 20.), (true, false, true, false)),
            (pos2(80., 20.), (false, false, true, false)),
            (pos2(120., 20.), (false, true, true, false)),
            (pos2(120., 40.), (false, true, false, false)),
            (pos2(120., 60.), (false, true, false, true)),
            (pos2(80., 60.), (false, false, false, true)),
            (pos2(40., 60.), (true, false, false, true)),
            (pos2(40., 40.), (true, false, false, false)),
        ];
        for (pt, (left, right, top, bottom)) in expected_handles {
            assert_eq!(
                hit_region_drag(pt, area_rect),
                RegionDrag::Resize {
                    left,
                    right,
                    top,
                    bottom,
                }
            );
        }

        // Resize left edge past right clamps to 1% min width.
        let mode_left = RegionDrag::Resize {
            left: true,
            right: false,
            top: false,
            bottom: false,
        };
        assert_eq!(
            apply_region_drag(mode_left, initial, pos2(40., 40.), pos2(180., 40.), bounds),
            [59, 20, 60, 60]
        );
        // Resize right edge past 100% clamps to 100.
        let mode_right = RegionDrag::Resize {
            left: false,
            right: true,
            top: false,
            bottom: false,
        };
        assert_eq!(
            apply_region_drag(
                mode_right,
                initial,
                pos2(120., 40.),
                pos2(260., 40.),
                bounds
            ),
            [20, 20, 100, 60]
        );
        // Resize top-left corner inward clamps both axes.
        let mode_tl = RegionDrag::Resize {
            left: true,
            right: false,
            top: true,
            bottom: false,
        };
        assert_eq!(
            apply_region_drag(mode_tl, initial, pos2(40., 20.), pos2(190., 95.), bounds),
            [59, 59, 60, 60]
        );
        // Resize bottom-right corner past top-left clamps to min 1% width/height.
        let mode_br = RegionDrag::Resize {
            left: false,
            right: true,
            top: false,
            bottom: true,
        };
        assert_eq!(
            apply_region_drag(mode_br, initial, pos2(120., 60.), pos2(10., 5.), bounds),
            [20, 20, 21, 21]
        );

        // Interior Move preserves exact (w=40, h=40) against edges.
        assert_eq!(hit_region_drag(pos2(80., 40.), area_rect), RegionDrag::Move);
        assert_eq!(
            apply_region_drag(
                RegionDrag::Move,
                initial,
                pos2(80., 40.),
                pos2(190., 95.),
                bounds,
            ),
            [60, 60, 100, 100]
        );
        assert_eq!(
            apply_region_drag(
                RegionDrag::Move,
                initial,
                pos2(80., 40.),
                pos2(-50., -50.),
                bounds,
            ),
            [0, 0, 40, 40]
        );

        // Exterior Draw creates a new normalized rectangle.
        assert_eq!(hit_region_drag(pos2(10., 10.), area_rect), RegionDrag::Draw);
        assert_eq!(
            apply_region_drag(
                RegionDrag::Draw,
                initial,
                pos2(160., 80.),
                pos2(20., 10.),
                bounds,
            ),
            [10, 10, 80, 80]
        );
    }

    #[test]
    fn customize_region_modal_and_preview_lifecycle() {
        let _guard = PREVIEW_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let ctx = Context::default();
        let mut area = [0u8, 0, 100, 100];
        let mut fps = 15u8;
        let mut blend = 0u8;
        let mut preview = AmbientPreview::default();
        let modal_id = Id::new("test-ambient-modal");

        let run = |area: &mut [u8; 4],
                   fps: &mut u8,
                   blend: &mut u8,
                   preview: &mut AmbientPreview,
                   events: Vec<Event>| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 700.))),
                events,
                ..Default::default()
            };
            crate::ui::offscreen_frame(&ctx, input, |ui| {
                show_ambient_controls(ui, area, fps, blend, preview, modal_id);
                preview.end_frame();
            })
        };

        let frame = run(&mut area, &mut fps, &mut blend, &mut preview, vec![]);
        let _ = find_label(&frame, "Region");
        let _ = find_label(&frame, "Blend");
        let customize = find_label(&frame, "Edit region");
        for ev in click_events(customize) {
            run(&mut area, &mut fps, &mut blend, &mut preview, ev);
        }
        assert_eq!(preview.modal_open, Some(modal_id));

        // Click the second preset icon ("Left half") inside the modal.
        let frame = run(&mut area, &mut fps, &mut blend, &mut preview, vec![]);
        let modal_presets: Vec<Pos2> = frame
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Rect(r)
                    if (r.rect.width() - 30.).abs() < 0.5
                        && (r.rect.height() - 20.).abs() < 0.5 =>
                {
                    Some(r.rect.center())
                }
                _ => None,
            })
            .collect();
        assert!(modal_presets.len() >= 12);
        let left_half = modal_presets[modal_presets.len() - 5];
        for ev in click_events(left_half) {
            run(&mut area, &mut fps, &mut blend, &mut preview, ev);
        }
        assert_eq!(area, [0, 0, 50, 100]);

        // Enable preview inside modal and click Done to close modal.
        let frame = run(&mut area, &mut fps, &mut blend, &mut preview, vec![]);
        let enable = find_label(&frame, "Enable Preview");
        for ev in click_events(enable) {
            run(&mut area, &mut fps, &mut blend, &mut preview, ev);
        }
        assert!(preview.is_active());
        assert!(ambient::preview_capturing());

        let frame = run(&mut area, &mut fps, &mut blend, &mut preview, vec![]);
        let done = find_label(&frame, "Done");
        for ev in click_events(done) {
            run(&mut area, &mut fps, &mut blend, &mut preview, ev);
        }
        assert_eq!(preview.modal_open, None);
        assert!(preview.is_active());

        // Leaving Ambient controls drops capture on end_frame.
        crate::ui::offscreen_frame(&ctx, RawInput::default(), |_| {
            preview.end_frame();
        });
        assert!(!preview.is_active());
        assert!(!ambient::preview_capturing());
    }
}
