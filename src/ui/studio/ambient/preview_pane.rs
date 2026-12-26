//! The inline image pane of the Ambient editor. One small in-memory
//! thumbnail of the selected display is held only while the preview is
//! explicitly open.
use super::*;
use crate::catalog::scenes::ambient::{Monitor, ScreenPreview, Thumbnail};
use crate::studio::Rgb;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(250);
pub(super) const STALE_AFTER: Duration = Duration::from_secs(1);
const WHOLE: Area = Area([0, 0, 100, 100]);

/// One explicitly opened preview. Dropping it releases the capture.
pub(super) struct Pane {
    preview: Option<ScreenPreview>,
    texture: Option<TextureHandle>,
    frame: Option<Thumbnail>,
    opened: Option<Monitor>,
    last: Instant,
    failed: bool,
}

impl Pane {
    pub(super) fn start(monitor: Option<Monitor>) -> Self {
        let last = Instant::now();
        match ScreenPreview::open(WHOLE, monitor) {
            Ok(preview) => Self {
                preview: Some(preview),
                texture: None,
                frame: None,
                opened: monitor,
                last,
                failed: false,
            },
            Err(_) => Self {
                preview: None,
                texture: None,
                frame: None,
                opened: monitor,
                last,
                failed: true,
            },
        }
    }

    pub(super) fn failed(&self) -> bool {
        self.failed
    }

    pub(super) fn display(&self) -> Option<Monitor> {
        self.opened
    }

    /// A delivered frame is available for the eyedropper to sample.
    pub(super) fn has_frame(&self) -> bool {
        self.frame.is_some()
    }

    /// True after the editor was hidden long enough that the capture was
    /// released even though the pane could not draw.
    pub(super) fn stale(&self) -> bool {
        self.last.elapsed() > STALE_AFTER
    }

    pub(super) fn touch(&mut self) {
        self.last = Instant::now();
    }

    /// Draw the selected region. When `armed`, a primary click on the image
    /// returns the sampled pixel. The pane never opens capture by itself.
    pub(super) fn show(&mut self, ui: &mut Ui, area: [i32; 4], armed: bool) -> Option<Rgb> {
        if let Some(preview) = &mut self.preview {
            if let Some(frame) = preview.poll() {
                self.texture = Some(upload(ui.ctx(), &frame));
                self.frame = Some(frame);
            }
            if preview.failed() {
                self.failed = true;
                self.preview = None;
                self.texture = None;
                self.frame = None;
            }
        }
        let [x0, y0, x1, y1] = area_uv(area);
        let (sw, sh) = self
            .texture
            .as_ref()
            .map(TextureHandle::size)
            .map(|[w, h]| (w as f32, h as f32))
            .unwrap_or((16., 9.));
        let aspect = (sw * (x1 - x0)).max(1.) / (sh * (y1 - y0)).max(1.);
        let available = ui.available_width().clamp(36., 264.);
        let width = (available.min(200. * aspect)).max(36.);
        let height = (width / aspect).clamp(36., 200.);
        let sense = if armed {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (rect, response) = ui.allocate_exact_size(vec2(width, height), sense);
        ui.ctx().request_repaint_after(POLL);
        let mut picked = None;
        if ui.is_rect_visible(rect) {
            if let Some(texture) = &self.texture {
                let uv = Rect::from_min_max(pos2(x0, y0), pos2(x1, y1));
                ui.painter().image(texture.id(), rect, uv, Color32::WHITE);
            } else {
                ui.painter().rect_filled(rect, 2., Color32::from_gray(24));
                ui.painter()
                    .rect_stroke(rect, 2., Stroke::new(1., SOFT), StrokeKind::Inside);
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    tr("Waiting for screen preview…"),
                    TextStyle::Small.resolve(ui.style()),
                    ui.visuals().weak_text_color(),
                );
            }
            if armed
                && response.clicked()
                && let Some(pos) = response.interact_pointer_pos()
                && let Some(frame) = &self.frame
            {
                picked = sample_at(rect, area, frame, pos);
            }
        }
        if armed && response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
        picked
    }
}

fn upload(ctx: &Context, frame: &Thumbnail) -> TextureHandle {
    let image = ColorImage::from_rgb([frame.width as usize, frame.height as usize], &frame.rgb);
    ctx.load_texture("ambient-screen-preview", image, TextureOptions::LINEAR)
}

/// The selected region in texture coordinates, from 0 to 1 on both axes.
fn area_uv([x, y, right, bottom]: [i32; 4]) -> [f32; 4] {
    let unit = |v: i32| (v as f32 / 100.).clamp(0., 1.);
    [unit(x), unit(y), unit(right), unit(bottom)]
}

/// Sample one pixel from the in-memory frame. `u` and `v` run from 0 to 1.
pub(super) fn sample_preview(frame: &Thumbnail, u: f32, v: f32) -> Option<Rgb> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    if w == 0 || h == 0 || frame.rgb.len() != w.checked_mul(h)?.checked_mul(3)? {
        return None;
    }
    let x = ((u.clamp(0., 1.) * w as f32) as usize).min(w - 1);
    let y = ((v.clamp(0., 1.) * h as f32) as usize).min(h - 1);
    let i = (y * w + x) * 3;
    Some([frame.rgb[i], frame.rgb[i + 1], frame.rgb[i + 2]])
}

/// Map a click inside the drawn preview back to the frame, accounting for
/// the cropped region shown in the image.
fn sample_at(rect: Rect, area: [i32; 4], frame: &Thumbnail, pos: Pos2) -> Option<Rgb> {
    if !rect.contains(pos) {
        return None;
    }
    let t = (pos - rect.min) / rect.size();
    let [x0, y0, x1, y1] = area_uv(area);
    let u = x0 + t.x.clamp(0., 1.) * (x1 - x0);
    let v = y0 + t.y.clamp(0., 1.) * (y1 - y0);
    sample_preview(frame, u, v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Thumbnail {
        Thumbnail {
            width: 2,
            height: 2,
            rgb: vec![10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120],
        }
    }

    #[test]
    fn region_percentages_map_to_texture_coordinates() {
        assert_eq!(area_uv([0, 0, 100, 100]), [0., 0., 1., 1.]);
        assert_eq!(area_uv([25, 25, 75, 75]), [0.25, 0.25, 0.75, 0.75]);
        assert_eq!(area_uv([0, 0, 50, 100]), [0., 0., 0.5, 1.]);
        assert_eq!(area_uv([-10, 0, 150, 100]), [0., 0., 1., 1.]);
    }

    #[test]
    fn start_reports_unavailable_capture_in_tests() {
        let pane = Pane::start(None);
        assert!(pane.failed());
        assert!(pane.preview.is_none());
        assert!(!pane.has_frame());
    }

    #[test]
    fn sample_preview_reads_corners_and_rejects_empty_frames() {
        let f = frame();
        assert_eq!(sample_preview(&f, 0., 0.), Some([10, 20, 30]));
        assert_eq!(sample_preview(&f, 1., 1.), Some([100, 110, 120]));
        assert_eq!(sample_preview(&f, 0.75, 0.75), Some([100, 110, 120]));
        assert_eq!(sample_preview(&f, 0.25, 0.25), Some([10, 20, 30]));
        let empty = Thumbnail {
            width: 0,
            height: 0,
            rgb: vec![],
        };
        assert_eq!(sample_preview(&empty, 0., 0.), None);
        let short = Thumbnail {
            width: 2,
            height: 2,
            rgb: vec![1, 2, 3],
        };
        assert_eq!(sample_preview(&short, 0., 0.), None);
    }

    #[test]
    fn armed_click_samples_the_drawn_region_without_starting_capture() {
        let ctx = Context::default();
        let mut pane = Pane {
            preview: None,
            texture: None,
            frame: Some(frame()),
            opened: None,
            last: Instant::now(),
            failed: false,
        };
        let draw = |pane: &mut Pane, area, armed, events| {
            let mut picked = None;
            let out = crate::ui::offscreen_frame(
                &ctx,
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400., 400.))),
                    events,
                    ..Default::default()
                },
                |ui| picked = pane.show(ui, area, armed),
            );
            (out, picked)
        };
        let pointer = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let click = |pane: &mut Pane, area, target| {
            draw(pane, area, true, vec![]);
            draw(pane, area, true, vec![Event::PointerMoved(target)]);
            draw(pane, area, true, vec![pointer(target, true)]);
            draw(pane, area, true, vec![pointer(target, false)]).1
        };
        let rect_for = |pane: &mut Pane, area| {
            let (out, picked) = draw(pane, area, false, vec![]);
            assert_eq!(picked, None, "an unarmed click never picks");
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Rect(r) if r.fill == Color32::from_gray(24) => Some(r.rect),
                    _ => None,
                })
                .expect("preview image area")
        };
        let rect = rect_for(&mut pane, [0, 0, 100, 100]);
        let target = rect.min + rect.size() * vec2(0.75, 0.75);
        assert_eq!(
            click(&mut pane, [0, 0, 100, 100], target),
            Some([100, 110, 120])
        );
        // With the region cropped to the left half, a click at three
        // quarters across the image samples the left column of the frame.
        let rect = rect_for(&mut pane, [0, 0, 50, 100]);
        let target = rect.min + rect.size() * vec2(0.75, 0.75);
        assert_eq!(
            click(&mut pane, [0, 0, 50, 100], target),
            Some([70, 80, 90])
        );
        assert!(pane.preview.is_none(), "the picker never requests capture");
    }
}
