//! The inline image pane of the Ambient editor. One small in-memory
//! thumbnail of the selected display is held only while the preview is
//! explicitly open.
use super::*;
use crate::catalog::scenes::ambient::{Monitor, ScreenPreview, Thumbnail};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(250);
pub(super) const STALE_AFTER: Duration = Duration::from_secs(1);
const WHOLE: Area = Area([0, 0, 100, 100]);

/// One explicitly opened preview. Dropping it releases the capture.
pub(super) struct Pane {
    preview: Option<ScreenPreview>,
    texture: Option<TextureHandle>,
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
                opened: monitor,
                last,
                failed: false,
            },
            Err(_) => Self {
                preview: None,
                texture: None,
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

    /// True after the editor was hidden long enough that the capture was
    /// released even though the pane could not draw.
    pub(super) fn stale(&self) -> bool {
        self.last.elapsed() > STALE_AFTER
    }

    pub(super) fn touch(&mut self) {
        self.last = Instant::now();
    }

    pub(super) fn show(&mut self, ui: &mut Ui, area: [i32; 4]) {
        if let Some(preview) = &mut self.preview {
            if let Some(frame) = preview.poll() {
                self.texture = Some(upload(ui.ctx(), &frame));
            }
            if preview.failed() {
                self.failed = true;
                self.preview = None;
                self.texture = None;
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
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        ui.ctx().request_repaint_after(POLL);
        if !ui.is_rect_visible(rect) {
            return;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
