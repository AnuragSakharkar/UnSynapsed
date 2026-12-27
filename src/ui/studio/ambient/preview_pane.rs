//! The inline image pane of the Ambient editor. One small in-memory
//! thumbnail of the selected region is held only while the preview is
//! explicitly open.
use super::*;
use crate::catalog::scenes::ambient::{Monitor, ScreenPreview, Thumbnail};
use crate::studio::Rgb;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(250);
pub(super) const STALE_AFTER: Duration = Duration::from_secs(1);

/// One explicitly opened preview. Dropping it releases the capture.
pub(super) struct Pane {
    preview: Option<ScreenPreview>,
    texture: Option<TextureHandle>,
    frame: Option<Thumbnail>,
    owner: Id,
    opened: Option<Monitor>,
    area: Area,
    drawn: bool,
    last: Instant,
    failed: bool,
}

impl Pane {
    pub(super) fn start(owner: Id, monitor: Option<Monitor>, bounds: [i32; 4]) -> Option<Self> {
        let area = region(bounds)?;
        let preview = ScreenPreview::open(area, monitor).ok()?;
        Some(Self {
            preview: Some(preview),
            texture: None,
            frame: None,
            owner,
            opened: monitor,
            area,
            // The first frame scrolls the image into view. Only subsequent
            // visible frames keep the request alive.
            drawn: true,
            last: Instant::now(),
            failed: false,
        })
    }

    pub(super) fn was_drawn(&mut self) -> bool {
        std::mem::take(&mut self.drawn)
    }

    pub(super) fn failed(&self) -> bool {
        self.failed
    }

    pub(super) fn belongs_to(&self, owner: Id) -> bool {
        self.owner == owner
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

    fn clear(&mut self) {
        self.frame = None;
        self.texture = None;
    }

    fn fail(&mut self) {
        self.failed = true;
        self.preview = None;
        self.clear();
    }

    /// Sample the image that was on screen at the time of the click, even
    /// when the worker has a newer thumbnail waiting for this frame.
    pub(super) fn show(&mut self, ui: &mut Ui, bounds: [i32; 4], armed: bool) -> Option<Rgb> {
        let Some(area) = region(bounds) else {
            self.fail();
            return None;
        };
        if self.area != area {
            self.area = area;
            self.clear();
        }
        let aspect = self
            .frame
            .as_ref()
            .map(|f| f.width as f32 / f.height as f32)
            .unwrap_or(16. / 9.);
        let size = image_size(ui, aspect * 9., 9.);
        let sense = if armed {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (rect, response) = ui.allocate_exact_size(size, sense);
        if !ui.is_rect_visible(rect) || ui.input(|i| i.viewport().minimized == Some(true)) {
            return None;
        }
        self.drawn = true;
        self.last = Instant::now();
        ui.ctx().request_repaint_after(POLL);
        let picked = if armed
            && response.clicked()
            && let (Some(frame), Some(pos)) = (&self.frame, response.interact_pointer_pos())
        {
            sample_at(rect, frame, pos)
        } else {
            None
        };
        if let Some(preview) = &mut self.preview {
            match preview.poll(area) {
                Ok(Some(frame)) if frame.valid() => {
                    self.texture = Some(upload(ui.ctx(), &frame));
                    self.frame = Some(frame);
                }
                Ok(None) => (),
                _ => {
                    self.fail();
                    return None;
                }
            }
        }
        if let Some(texture) = &self.texture {
            let uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
            ui.painter().image(texture.id(), rect, uv, Color32::WHITE);
        } else {
            ui.painter().rect_filled(rect, 2., Color32::from_gray(24));
            ui.painter()
                .rect_stroke(rect, 2., Stroke::new(1., SOFT), StrokeKind::Inside);
            let text = ui.painter().layout(
                tr("Waiting for screen preview…").to_owned(),
                TextStyle::Small.resolve(ui.style()),
                ui.visuals().weak_text_color(),
                (size.x - 12.).max(1.),
            );
            ui.painter()
                .with_clip_rect(rect)
                .galley(rect.center() - text.size() / 2., text, SOFT);
        }
        if armed && response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
        picked
    }
}

fn region(bounds: [i32; 4]) -> Option<Area> {
    if !bounds.iter().all(|v| (0..=100).contains(v)) {
        return None;
    }
    let area = Area(bounds.map(|value| value as u8));
    area.rect(100, 100).ok().map(|_| area)
}

fn upload(ctx: &Context, frame: &Thumbnail) -> TextureHandle {
    let image = ColorImage::from_rgb([frame.width as usize, frame.height as usize], &frame.rgb);
    ctx.load_texture("ambient-screen-preview", image, TextureOptions::LINEAR)
}

/// The empty Region preview box shown before capture is requested.
pub(super) fn placeholder(ui: &mut Ui, area: [i32; 4]) -> Rect {
    let _ = area;
    let size = image_size(ui, 16., 9.);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, 2., Color32::from_gray(24));
        ui.painter()
            .rect_stroke(rect, 2., Stroke::new(1., SOFT), StrokeKind::Inside);
    }
    rect
}

fn image_size(ui: &Ui, sw: f32, sh: f32) -> Vec2 {
    let aspect = sw.max(1.) / sh.max(1.);
    let available = ui.available_width().clamp(36., 264.);
    let width = (available.min(200. * aspect)).max(36.);
    let height = (width / aspect).clamp(36., 200.);
    vec2(width, height)
}

/// Sample one pixel from the in-memory frame. `u` and `v` run from 0 to 1.
pub(super) fn sample_preview(frame: &Thumbnail, u: f32, v: f32) -> Option<Rgb> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    if !u.is_finite() || !v.is_finite() || !frame.valid() {
        return None;
    }
    let x = ((u.clamp(0., 1.) * w as f32) as usize).min(w - 1);
    let y = ((v.clamp(0., 1.) * h as f32) as usize).min(h - 1);
    let i = (y * w + x) * 3;
    Some([frame.rgb[i], frame.rgb[i + 1], frame.rgb[i + 2]])
}

/// The frame is already cropped to the selected region.
fn sample_at(rect: Rect, frame: &Thumbnail, pos: Pos2) -> Option<Rgb> {
    if !rect.contains(pos) || !rect.is_positive() {
        return None;
    }
    let t = (pos - rect.min) / rect.size();
    sample_preview(frame, t.x, t.y)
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
    fn invalid_regions_never_wrap_or_fall_back_to_the_whole_display() {
        assert_eq!(region([25, 25, 75, 75]), Some(Area([25, 25, 75, 75])));
        assert_eq!(region([-1, 0, 50, 100]), None);
        assert_eq!(region([0, 0, 300, 100]), None);
        assert_eq!(region([50, 20, 50, 90]), None);
    }

    #[test]
    fn start_reports_unavailable_capture_in_tests() {
        assert!(Pane::start(Id::NULL, None, [0, 0, 100, 100]).is_none());
    }

    #[test]
    fn sample_preview_reads_corners_and_rejects_empty_frames() {
        let f = frame();
        assert_eq!(sample_preview(&f, f32::NAN, 0.), None);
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

    fn fixture(owner: Id) -> Pane {
        Pane {
            preview: None,
            texture: None,
            frame: Some(frame()),
            owner,
            opened: None,
            area: Area([0, 0, 100, 100]),
            drawn: false,
            last: Instant::now(),
            failed: false,
        }
    }

    #[test]
    fn the_visible_preview_cannot_follow_a_different_tab_preset_or_hidden_window() {
        let ctx = Context::default();
        let full = [0, 0, 100, 100];
        for change in ["tab", "preset", "hidden", "expired", "display", "closed"] {
            let mut state = State::default();
            let pass = |first: bool, state: &mut State| {
                crate::ui::offscreen_frame(&ctx, RawInput::default(), |ui| {
                    if first {
                        let owner = ui.id().with(Some(full));
                        state.ambient.preview = Some(fixture(owner));
                    } else if change == "hidden" {
                        ui.set_clip_rect(Rect::NOTHING);
                    } else if change == "expired" {
                        state.ambient.preview.as_mut().unwrap().last -= STALE_AFTER;
                    } else if change == "display" {
                        state.ambient.preview.as_mut().unwrap().opened =
                            Some(Monitor::simulated(1, true, [1920, 1080]));
                    } else if change == "closed" {
                        return;
                    }
                    let bounds = if first || change != "preset" {
                        full
                    } else {
                        [25, 25, 75, 75]
                    };
                    let mode = (first || change != "tab").then_some(false);
                    assert_eq!(state.ambient.screen_preview(ui, false, bounds, mode), None);
                });
                state.finish_preview_frame();
            };
            pass(true, &mut state);
            assert!(state.ambient_preview_open(), "{change}");
            pass(false, &mut state);
            assert!(
                !state.ambient_preview_open() && state.ambient.preview.is_none(),
                "{change}"
            );
        }
    }

    #[test]
    fn armed_click_samples_the_drawn_region_without_starting_capture() {
        let ctx = Context::default();
        let mut pane = fixture(Id::NULL);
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
        // A click on a new region cannot pick the old image, even if
        // the new capture hasn't delivered a frame yet.
        assert!(pane.was_drawn());
        assert!(!pane.was_drawn());
        let area = [0, 0, 50, 100];
        let rect = rect_for(&mut pane, area);
        let target = rect.min + rect.size() * vec2(0.75, 0.75);
        assert_eq!(click(&mut pane, area, target), None);
        assert!(!pane.has_frame());
        pane.frame = Some(frame());
        let rect = rect_for(&mut pane, area);
        let target = rect.min + rect.size() * vec2(0.75, 0.75);
        assert_eq!(click(&mut pane, area, target), Some([100, 110, 120]));
        assert!(pane.preview.is_none(), "the picker never requests capture");
    }
}
