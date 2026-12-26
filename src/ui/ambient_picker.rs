//! Shared Ambient screen-region picker and opt-in live screen preview used by
//! the Studio Ambient panel and the quick-effect Ambient settings. The picker
//! holds percentages and at most one open preview subscription; capture
//! starts only from the Preview button and stops when it is pressed again or
//! the picker leaves the frame. Frames stay in memory and are never saved.
use super::*;
use unsynapsed_engine::{
    catalog::scenes::ambient::{PreviewFrame, preview},
    studio::quick::{Area, SIZE_KEYS},
};

const PRESETS: [(&str, [u8; 4]); 6] = [
    ("Full screen", [0, 0, 100, 100]),
    ("Left half", [0, 0, 50, 100]),
    ("Top half", [0, 0, 100, 50]),
    ("Right half", [50, 0, 100, 100]),
    ("Bottom half", [0, 50, 100, 100]),
    ("Center", [25, 25, 75, 75]),
];
const PREVIEW_POLL: Duration = Duration::from_millis(250);
const FALLBACK: &str = "Screen preview is unavailable. Drag to choose the region instead.";

#[derive(Default)]
pub(in crate::ui) struct AmbientPicker {
    preview: Option<preview::Preview>,
    frame: Option<PreviewFrame>,
    texture: Option<TextureHandle>,
    size: [u32; 2],
    failed: bool,
    modal_open: Option<Id>,
    drawn: bool,
    #[cfg(test)]
    opens: u32,
    #[cfg(test)]
    pending: Option<PreviewFrame>,
}

impl AmbientPicker {
    #[cfg(test)]
    pub(in crate::ui) fn opens(&self) -> u32 {
        self.opens
    }

    #[cfg(test)]
    pub(in crate::ui) fn has_texture(&self) -> bool {
        self.texture.is_some()
    }

    /// Whether a delivered preview frame is available for sampling.
    pub(in crate::ui) fn preview_open(&self) -> bool {
        self.frame.is_some()
    }

    #[cfg(test)]
    pub(in crate::ui) fn preview_frame_for_test(&mut self, frame: PreviewFrame) {
        self.pending = Some(frame);
    }

    #[cfg(test)]
    pub(in crate::ui) fn modal_for_test(&self) -> Option<Id> {
        self.modal_open
    }

    /// Stop capture and close the modal. Used when the window is hidden or
    /// the page that owns the picker goes away.
    pub(in crate::ui) fn stop(&mut self) {
        self.stop_preview();
        self.modal_open = None;
        self.drawn = false;
    }

    /// Drop capture when the picker was not drawn this frame.
    pub(in crate::ui) fn end_frame(&mut self) {
        if self.drawn {
            self.drawn = false;
        } else {
            self.stop();
        }
    }

    fn stop_preview(&mut self) {
        self.preview = None;
        self.frame = None;
        self.texture = None;
        self.size = [0, 0];
        self.failed = false;
    }

    fn start_preview(&mut self) -> bool {
        self.failed = false;
        #[cfg(test)]
        {
            self.opens += 1;
        }
        match preview::Preview::open(Area([0, 0, 100, 100])) {
            Ok(open) => {
                self.preview = Some(open);
                self.frame = None;
                self.texture = None;
                self.size = [0, 0];
                true
            }
            Err(_) => {
                self.preview = None;
                self.failed = true;
                false
            }
        }
    }

    fn next_frame(&mut self) -> Option<PreviewFrame> {
        #[cfg(test)]
        if let Some(frame) = self.pending.take() {
            return Some(frame);
        }
        self.preview.as_mut().and_then(preview::Preview::poll)
    }

    fn apply_frame(&mut self, ctx: &Context, frame: PreviewFrame) {
        let pixels = usize::try_from(frame.width)
            .ok()
            .and_then(|w| usize::try_from(frame.height).ok().map(|h| (w, h)));
        let Some((width, height)) = pixels else {
            return;
        };
        if width == 0 || height == 0 || frame.rgb.len() != width * height * 3 {
            return;
        }
        let image = ColorImage::from_rgb([width, height], &frame.rgb);
        self.size = [frame.width, frame.height];
        self.frame = Some(frame);
        if let Some(texture) = &mut self.texture {
            texture.set(image, TextureOptions::LINEAR);
        } else {
            self.texture = Some(ctx.load_texture("ambient-preview", image, TextureOptions::LINEAR));
        }
    }

    fn preview_toggle(&mut self, ui: &mut Ui) {
        if self.preview.is_some() {
            if command(ui, tr("Stop preview")).clicked() {
                self.stop_preview();
            }
        } else if command(ui, tr("Preview")).clicked() && self.start_preview() {
            ui.ctx().request_repaint_after(PREVIEW_POLL);
        }
    }

    /// Draw the region picker. Returns true when the selection changed.
    pub(in crate::ui) fn show(&mut self, ui: &mut Ui, area: &mut [u8; 4]) -> bool {
        self.show_picking(ui, area, false).0
    }

    /// Draw the region picker. When the eyedropper is armed, pressing the
    /// preview canvas samples the delivered frame under the pointer instead
    /// of editing the region. Returns (selection changed, picked color).
    pub(in crate::ui) fn show_picking(
        &mut self,
        ui: &mut Ui,
        area: &mut [u8; 4],
        eyedropper: bool,
    ) -> (bool, Option<crate::studio::Rgb>) {
        self.drawn = true;
        *area = clamp_area(*area);
        let before = *area;
        let modal_id = ui.id().with("ambient-edit-region");
        #[cfg(test)]
        let active = self.preview.is_some() || self.pending.is_some();
        #[cfg(not(test))]
        let active = self.preview.is_some();
        if self.preview.is_some() {
            ui.ctx().request_repaint_after(PREVIEW_POLL);
        }
        if active && let Some(frame) = self.next_frame() {
            self.apply_frame(ui.ctx(), frame);
        }
        let eye_frame = if eyedropper { self.frame.take() } else { None };

        let mut open_modal = false;
        ui.horizontal_wrapped(|ui| {
            self.preview_toggle(ui);
            if command(ui, tr("Edit region")).clicked() {
                open_modal = true;
            }
        });
        if self.failed {
            caption(ui, tr(FALLBACK));
        }
        ui.label(tr("Screen region"));
        preset_row(ui, area, Some(&mut open_modal));
        percent_fields(ui, area);
        let max_w = ui.available_width().clamp(1., 208.);
        let mut picked = region_canvas(
            ui,
            area,
            self.texture.as_ref(),
            self.size,
            max_w,
            112.,
            active,
            "inline",
            eye_frame.as_ref(),
        );

        if open_modal {
            self.modal_open = Some(modal_id);
        }
        if self.modal_open == Some(modal_id) {
            let mut close = false;
            let screen = ui.ctx().input(|i| i.content_rect().width());
            let width = (screen - 32.).clamp(248., 580.);
            let modal = Modal::new(modal_id).show(ui.ctx(), |ui| {
                ui.set_width(width);
                heading(ui, tr("Edit region"));
                ui.horizontal_wrapped(|ui| {
                    self.preview_toggle(ui);
                });
                if self.failed {
                    caption(ui, tr(FALLBACK));
                }
                preset_row(ui, area, None);
                let canvas_w = ui.available_width().clamp(1., 560.);
                let canvas_h = (canvas_w * 9. / 16.).clamp(96., 315.);
                if let Some(pick) = region_canvas(
                    ui,
                    area,
                    self.texture.as_ref(),
                    self.size,
                    canvas_w,
                    canvas_h,
                    active,
                    "modal",
                    eye_frame.as_ref(),
                ) {
                    picked = Some(pick);
                }
                percent_fields(ui, area);
                ui.horizontal(|ui| {
                    if primary(ui, tr("Done"), true) {
                        close = true;
                    }
                });
            });
            if close || modal.should_close() {
                self.modal_open = None;
            }
        }
        if eye_frame.is_some() {
            self.frame = eye_frame;
        }
        (*area != before, picked)
    }
}

/// Sample a preview frame at normalized coordinates inside the image.
pub(in crate::ui) fn sample_preview(
    frame: &PreviewFrame,
    rel_x: f32,
    rel_y: f32,
) -> Option<crate::studio::Rgb> {
    let width = usize::try_from(frame.width).ok().filter(|&w| w > 0)?;
    let height = usize::try_from(frame.height).ok().filter(|&h| h > 0)?;
    if frame.rgb.len() != width * height * 3 {
        return None;
    }
    let x = ((rel_x.clamp(0., 1.) * frame.width as f32) as usize).min(width - 1);
    let y = ((rel_y.clamp(0., 1.) * frame.height as f32) as usize).min(height - 1);
    let i = (y * width + x) * 3;
    Some([frame.rgb[i], frame.rgb[i + 1], frame.rgb[i + 2]])
}

fn clamp_area([left, top, right, bottom]: [u8; 4]) -> [u8; 4] {
    let left = left.min(99);
    let top = top.min(99);
    [
        left,
        top,
        right.clamp(left + 1, 100),
        bottom.clamp(top + 1, 100),
    ]
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum RegionDrag {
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

fn pct_axis(val: f32, min: f32, size: f32) -> u8 {
    if size <= 0. {
        return 0;
    }
    ((((val - min) / size).clamp(0., 1.) * 100.).round() as u8).min(100)
}

fn drag_area(origin: Pos2, current: Pos2, bounds: Rect) -> [u8; 4] {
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
    [left, top, right, bottom]
}

fn hit_region_drag(pos: Pos2, area_rect: Rect) -> RegionDrag {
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

fn apply_region_drag(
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
            let px = pct_axis(current.x, bounds.left(), bounds.width());
            let py = pct_axis(current.y, bounds.top(), bounds.height());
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
    let response = response.on_hover_text(tr(label));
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

fn preset_row(ui: &mut Ui, area: &mut [u8; 4], open_custom: Option<&mut bool>) {
    let is_custom = !PRESETS.iter().any(|(_, r)| r == area);
    ui.horizontal_wrapped(|ui| {
        for (label, region) in PRESETS {
            if screen_region_icon(ui, *area == region, label, region) {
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
        *area = clamp_area(*area);
    });
}

#[allow(clippy::too_many_arguments)]
fn region_canvas(
    ui: &mut Ui,
    area: &mut [u8; 4],
    texture: Option<&TextureHandle>,
    size: [u32; 2],
    max_w: f32,
    max_h: f32,
    active: bool,
    id_salt: &str,
    eyedropper: Option<&PreviewFrame>,
) -> Option<crate::studio::Rgb> {
    let box_size = if texture.is_some() && size[0] > 0 && size[1] > 0 {
        let aspect = size[0] as f32 / size[1] as f32;
        if max_w / aspect <= max_h {
            vec2(max_w, (max_w / aspect).max(32.))
        } else {
            vec2((max_h * aspect).min(max_w).max(32.), max_h)
        }
    } else {
        vec2(max_w, max_h)
    };
    let (r, response) = ui.allocate_exact_size(box_size, Sense::click_and_drag());
    let rect_for = |a: [u8; 4]| {
        let p0 = r.left_top() + r.size() * vec2(a[0] as f32 * 0.01, a[1] as f32 * 0.01);
        let p1 = r.left_top() + r.size() * vec2(a[2] as f32 * 0.01, a[3] as f32 * 0.01);
        Rect::from_two_pos(p0, p1)
    };
    let drag_id = ui.id().with(("ambient-region-drag", id_salt));
    let mut drag = ui.data(|d| d.get_temp::<DragState>(drag_id));

    if eyedropper.is_none() {
        if response.drag_started_by(PointerButton::Primary)
            && let Some(origin) = ui
                .input(|i| i.pointer.press_origin())
                .or(response.interact_pointer_pos())
        {
            let mut mode = hit_region_drag(origin, rect_for(*area));
            // A full-screen selection has no room to move, so dragging inside it
            // draws a new region instead of doing nothing.
            if *area == [0, 0, 100, 100] && mode == RegionDrag::Move {
                mode = RegionDrag::Draw;
            }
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
    } else {
        drag = None;
    }

    let mut picked = None;
    if let Some(frame) = eyedropper
        && response.is_pointer_button_down_on()
        && let Some(p) = response.interact_pointer_pos()
        && r.contains(p)
    {
        picked = sample_preview(
            frame,
            (p.x - r.left()) / r.width().max(1.),
            (p.y - r.top()) / r.height().max(1.),
        );
    }

    let area_rect = rect_for(*area);
    let hover_mode = response.hover_pos().map(|p| hit_region_drag(p, area_rect));
    if eyedropper.is_some() {
        if response.hovered() || response.is_pointer_button_down_on() {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
    } else if let Some(state) = drag {
        ui.ctx().set_cursor_icon(drag_cursor(state.mode, true));
    } else if let Some(mode) = hover_mode {
        ui.ctx().set_cursor_icon(drag_cursor(mode, false));
    }
    if eyedropper.is_some() {
        response.on_hover_text(tr("Click the preview to pick a color."));
    } else {
        response.on_hover_text(tr(
            "Drag to draw a region, drag handles to resize, or drag inside to move.",
        ));
    }

    let painter = ui.painter();
    if let Some(tex) = texture {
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
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find_text(frame: &FullOutput, text: &str) -> Option<Rect> {
        frame.shapes.iter().rev().find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == text => Some(t.visual_bounding_rect()),
            _ => None,
        })
    }

    fn label(frame: &FullOutput, text: &str) -> Pos2 {
        find_text(frame, text)
            .unwrap_or_else(|| panic!("Missing label {text:?}"))
            .center()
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

    fn screen_rects(frame: &FullOutput) -> Vec<Rect> {
        let mut rects: Vec<Rect> = frame
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Rect(r)
                    if (r.rect.width() - 30.).abs() < 0.5
                        && (r.rect.height() - 20.).abs() < 0.5 =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .collect();
        rects.sort_by(|a, b| {
            (a.center().y.round() as i32, a.center().x.round() as i32)
                .cmp(&(b.center().y.round() as i32, b.center().x.round() as i32))
        });
        rects
    }

    fn draw(
        ctx: &Context,
        picker: &mut AmbientPicker,
        frame_area: &mut [u8; 4],
        events: Vec<Event>,
    ) -> FullOutput {
        crate::ui::offscreen_frame(
            ctx,
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 700.))),
                events,
                ..Default::default()
            },
            |ui| {
                picker.show(ui, frame_area);
            },
        )
    }

    fn draw_at_width(
        ctx: &Context,
        picker: &mut AmbientPicker,
        frame_area: &mut [u8; 4],
        width: f32,
        events: Vec<Event>,
    ) -> FullOutput {
        crate::ui::offscreen_frame(
            ctx,
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 1300.))),
                events,
                ..Default::default()
            },
            |ui| {
                ui.set_width(width - 20.);
                picker.show(ui, frame_area);
            },
        )
    }

    #[test]
    fn region_drag_handles_resize_move_and_draw_within_bounds() {
        let bounds = Rect::from_min_size(pos2(0., 0.), vec2(200., 100.));
        let initial = [20u8, 20, 60, 60];
        let area_rect = Rect::from_min_max(pos2(40., 20.), pos2(120., 60.));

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
        assert_eq!(
            clamp_area([50, 10, 20, 10]),
            [50, 10, 51, 11],
            "degenerate areas keep a positive size"
        );
        assert_eq!(clamp_area([0, 0, 100, 100]), [0, 0, 100, 100]);
        assert_eq!(clamp_area([100, 100, 120, 0]), [99, 99, 100, 100]);
    }

    #[test]
    fn presets_set_the_expected_areas() {
        let ctx = Context::default();
        let mut picker = AmbientPicker::default();
        let mut area = [10u8, 10, 60, 60];
        for (index, (_, expected)) in PRESETS.iter().enumerate() {
            let frame = draw(&ctx, &mut picker, &mut area, vec![]);
            let icons = screen_rects(&frame);
            assert_eq!(icons.len(), 6, "six inline preset icons");
            let icon = icons[index].center();
            for events in click_events(icon) {
                draw(&ctx, &mut picker, &mut area, events);
            }
            assert_eq!(area, *expected, "preset {index}");
            assert_eq!(picker.opens(), 0, "presets never request capture");
        }
    }

    #[test]
    fn percent_fields_clamp_inside_the_display() {
        let ctx = Context::default();
        let mut picker = AmbientPicker::default();
        let mut area = [10u8, 10, 60, 60];
        let frame = draw(&ctx, &mut picker, &mut area, vec![]);
        let left = find_text(&frame, tr("Left")).expect("Left label");
        let field = frame
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t)
                    if (t.visual_bounding_rect().center().y - left.center().y).abs() < 8. =>
                {
                    let r = t.visual_bounding_rect();
                    (r.left() > left.right()).then_some(r)
                }
                _ => None,
            })
            .min_by(|a, b| a.left().partial_cmp(&b.left()).unwrap())
            .expect("Left percent field");
        let start = field.center();
        let pointer = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        // Drag the Left field far right: it clamps one percent below Right.
        for events in [
            vec![Event::PointerMoved(start), pointer(start, true)],
            vec![Event::PointerMoved(start + vec2(600., 0.))],
            vec![pointer(start + vec2(600., 0.), false)],
        ] {
            draw(&ctx, &mut picker, &mut area, events);
        }
        assert_eq!(area, [59, 10, 60, 60]);

        // Drag the Left field far left: it clamps at zero.
        let frame = draw(&ctx, &mut picker, &mut area, vec![]);
        let left = find_text(&frame, tr("Left")).expect("Left label");
        let field = frame
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t)
                    if (t.visual_bounding_rect().center().y - left.center().y).abs() < 8. =>
                {
                    let r = t.visual_bounding_rect();
                    (r.left() > left.right()).then_some(r)
                }
                _ => None,
            })
            .min_by(|a, b| a.left().partial_cmp(&b.left()).unwrap())
            .expect("Left percent field");
        let start = field.center();
        for events in [
            vec![Event::PointerMoved(start), pointer(start, true)],
            vec![Event::PointerMoved(start - vec2(600., 0.))],
            vec![pointer(start - vec2(600., 0.), false)],
        ] {
            draw(&ctx, &mut picker, &mut area, events);
        }
        assert_eq!(area, [0, 10, 60, 60]);
    }

    #[test]
    fn edit_region_modal_opens_and_closes_without_starting_capture() {
        let ctx = Context::default();
        let mut picker = AmbientPicker::default();
        let mut area = [0u8, 0, 100, 100];
        let frame = draw(&ctx, &mut picker, &mut area, vec![]);
        let edit = label(&frame, tr("Edit region"));
        for events in click_events(edit) {
            draw(&ctx, &mut picker, &mut area, events);
        }
        assert!(picker.modal_for_test().is_some(), "modal opened");
        assert_eq!(
            picker.opens(),
            0,
            "opening the modal never requests capture"
        );

        let frame = draw(&ctx, &mut picker, &mut area, vec![]);
        assert!(
            frame
                .shapes
                .iter()
                .filter(|s| matches!(&s.shape, Shape::Rect(r)
                    if (r.rect.width() - 30.).abs() < 0.5 && (r.rect.height() - 20.).abs() < 0.5))
                .count()
                >= 12,
            "inline and modal preset rows are both drawn"
        );
        let done = label(&frame, tr("Done"));
        for events in click_events(done) {
            draw(&ctx, &mut picker, &mut area, events);
        }
        assert_eq!(picker.modal_for_test(), None, "modal closed");
        assert_eq!(picker.opens(), 0);
    }

    #[test]
    fn preview_is_requested_only_by_the_preview_button_and_falls_back() {
        let ctx = Context::default();
        let mut picker = AmbientPicker::default();
        let mut area = [0u8, 0, 100, 100];
        for _ in 0..3 {
            let frame = draw(&ctx, &mut picker, &mut area, vec![]);
            assert_eq!(
                picker.opens(),
                0,
                "drawing the panel never requests capture"
            );
            assert!(
                !frame
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape, Shape::Text(t)
                if t.galley.text() == tr(FALLBACK)))
            );
        }
        let frame = draw(&ctx, &mut picker, &mut area, vec![]);
        let preview_button = label(&frame, tr("Preview"));
        for events in click_events(preview_button) {
            draw(&ctx, &mut picker, &mut area, events);
        }
        assert_eq!(
            picker.opens(),
            1,
            "the Preview button is the explicit action"
        );
        let frame = draw(&ctx, &mut picker, &mut area, vec![]);
        assert_eq!(picker.opens(), 1, "a failed preview is not retried");
        assert!(
            frame
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, Shape::Text(t)
                if t.galley.text() == tr(FALLBACK))),
            "fallback caption is shown"
        );
        assert!(
            frame
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, Shape::Rect(r)
                if r.fill == Color32::from_gray(47) && r.rect.height() == 112.)),
            "the plain drag rectangle still draws"
        );
        let frame = draw(&ctx, &mut picker, &mut area, vec![]);
        let edit = label(&frame, tr("Edit region"));
        for events in click_events(edit) {
            draw(&ctx, &mut picker, &mut area, events);
        }
        assert_eq!(
            picker.opens(),
            1,
            "opening Edit region never requests capture"
        );
        // Leaving the panel drops the preview state, so a later draw asks again.
        picker.end_frame();
        picker.end_frame();
        assert_eq!(picker.opens(), 1);
    }

    #[test]
    fn injected_preview_frame_uploads_a_texture_without_panicking_on_bad_frames() {
        let ctx = Context::default();
        let mut picker = AmbientPicker::default();
        let mut area = [0u8, 0, 100, 100];
        picker.preview_frame_for_test(PreviewFrame {
            width: 2,
            height: 1,
            rgb: vec![10, 20, 30, 40, 50, 60],
        });
        let frame = draw(&ctx, &mut picker, &mut area, vec![]);
        assert!(picker.has_texture(), "preview frame became a texture");
        assert!(
            frame
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, Shape::Mesh(_)))
        );
        assert!(
            !frame
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, Shape::Rect(r)
            if r.fill == Color32::from_gray(47) && r.rect.height() == 112.))
        );
        assert_eq!(picker.opens(), 0);

        let mut bad = AmbientPicker::default();
        bad.preview_frame_for_test(PreviewFrame {
            width: 2,
            height: 2,
            rgb: vec![1, 2, 3],
        });
        let frame = draw(&ctx, &mut bad, &mut area, vec![]);
        assert!(!bad.has_texture(), "short frame is ignored");
        assert!(
            frame
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, Shape::Rect(r)
            if r.fill == Color32::from_gray(47) && r.rect.height() == 112.))
        );
    }

    #[test]
    fn translated_picker_controls_fit_narrow_windows_without_starting_capture() {
        let ctx = Context::default();
        let old = Language::current();
        for &lang in Language::ALL {
            lang.activate();
            crate::ui::style::configure_fonts(&ctx);
            ctx.set_pixels_per_point(1.5);
            let mut picker = AmbientPicker::default();
            let mut area = [0u8, 0, 100, 100];
            let out = draw_at_width(&ctx, &mut picker, &mut area, 300., vec![]);
            for text in [
                tr("Screen region"),
                tr("Preview"),
                tr("Edit region"),
                tr("Left"),
                tr("Top"),
                tr("Right"),
                tr("Bottom"),
                tr("Custom"),
            ] {
                assert!(
                    out.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t)
                        if t.galley.text() == text && t.galley.size().x <= 281.)),
                    "{lang:?} {text}"
                );
            }
            assert_eq!(picker.opens(), 0);
            // The fallback caption appears only after the explicit Preview
            // action fails, and it still fits the narrow window.
            let frame = draw_at_width(&ctx, &mut picker, &mut area, 300., vec![]);
            let preview_button = label(&frame, tr("Preview"));
            for events in click_events(preview_button) {
                draw_at_width(&ctx, &mut picker, &mut area, 300., events);
            }
            assert_eq!(picker.opens(), 1, "{lang:?}");
            let out = draw_at_width(&ctx, &mut picker, &mut area, 300., vec![]);
            let caption = tr(FALLBACK);
            assert!(
                out.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t)
                    if t.galley.text() == caption && t.galley.size().x <= 281.)),
                "{lang:?} {caption}"
            );
        }
        old.activate();
    }
}
