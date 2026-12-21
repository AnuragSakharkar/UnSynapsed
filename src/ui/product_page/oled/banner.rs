//! Render using the app's installed fonts. Measure the ink bounds first,
//! including negative bearings, then center in whole OLED screen widths.
mod fonts;
mod form;
use super::*;
pub(super) use form::Panel;
#[derive(Default, Clone, Copy, Eq, PartialEq)]
struct Style {
    bold: bool,
    italic: bool,
    underline: bool,
    vertical: bool,
}
impl Style {
    fn slope(self, height: usize) -> usize {
        if self.italic { height / 5 } else { 0 }
    }
    fn extra(self, height: usize) -> usize {
        usize::from(self.bold) + self.slope(height)
    }
}
use anyhow::{Result, ensure};

pub(super) fn render(ui: &Ui, pid: u16, text: &str, size: f32) -> Result<Picture> {
    ensure!(!text.trim().is_empty(), "Enter a message first.");
    draw_text(ui, pid, text, size, HEIGHT, false, Style::default())
}

/// Render the track only on a title change. A separate context keeps this
/// off the main UI thread and isolates it from zoom and monitor changes.
pub(super) fn title(pid: u16, text: &str, height: usize) -> Result<Picture> {
    ensure!(matches!(height, 20 | HEIGHT), "Unsupported title height");
    if text.trim().is_empty() {
        return Picture::line(pid, WIDTH, height, &vec![0; WIDTH * height]);
    }
    let ctx = Context::default();
    let mut output = None;
    crate::ui::offscreen_frame(&ctx, RawInput::default(), |ui| {
        output = Some(draw_text(
            ui,
            pid,
            text,
            14.,
            height,
            true,
            Style::default(),
        ));
    });
    output.ok_or_else(|| anyhow::anyhow!("Cannot draw the track"))?
}
fn draw_text(
    ui: &Ui,
    pid: u16,
    text: &str,
    size: f32,
    rows: usize,
    ellipsize: bool,
    style: Style,
) -> Result<Picture> {
    let ppp = ui.ctx().pixels_per_point();
    let (galley, image) = ui.fonts_mut(|fonts| {
        let mut layout = |s: String| {
            let font = FontId::proportional(size / ppp);
            if style.vertical {
                let limit = WIDTH as f32 - size * 0.25 - 7.;
                fonts.layout(s, font, Color32::WHITE, limit / ppp)
            } else {
                fonts.layout_no_wrap(s, font, Color32::WHITE)
            }
        };
        let mut galley = layout(text.to_owned());
        if ellipsize && galley.size().x * ppp > (4 * WIDTH - 6) as f32 {
            let mut size = text.chars().count();
            while size > 0 {
                size = size * 7 / 8;
                let mut shorter = text.chars().take(size).collect::<String>();
                shorter.push('…');
                galley = layout(shorter);
                if galley.size().x * ppp <= (4 * WIDTH - 6) as f32 {
                    break;
                }
            }
        }
        (galley, fonts.image())
    });
    let glyphs = galley
        .rows
        .iter()
        .flat_map(|r| {
            r.glyphs.iter().map(move |g| {
                let uv = g.uv_rect;
                let pos = (r.pos.to_vec2() + g.pos.to_vec2() + uv.offset) * ppp;
                (pos.x.round() as i32, pos.y.round() as i32, uv)
            })
        })
        .filter(|(_, _, uv)| !uv.is_nothing())
        .collect::<Vec<_>>();
    ensure!(!glyphs.is_empty(), "There is no visible text.");
    let left = glyphs.iter().map(|(x, _, _)| *x).min().unwrap();
    let top = glyphs.iter().map(|(_, y, _)| *y).min().unwrap();
    let right = glyphs
        .iter()
        .map(|(x, _, u)| x + i32::from(u.max[0] - u.min[0]))
        .max()
        .unwrap();
    let bottom = glyphs
        .iter()
        .map(|(_, y, u)| y + i32::from(u.max[1] - u.min[1]))
        .max()
        .unwrap();
    let ink = (bottom - top) as usize;
    let height = ink + if style.underline { 2 } else { 0 };
    let width = (right - left) as usize + style.extra(ink.min(size.ceil() as usize));
    let rows = if style.vertical {
        ensure!(
            rows > 0 && height <= 4 * rows && width <= WIDTH,
            "Use a smaller size or a shorter vertical banner."
        );
        height.div_ceil(rows).max(1) * rows
    } else {
        rows
    };
    ensure!(
        width <= 4 * WIDTH && height <= rows,
        "Choose a smaller size or shorten the message."
    );
    let canvas = width.max(1).div_ceil(WIDTH) * WIDTH;
    let mut samples = vec![0; canvas * rows];
    for (x, y, u) in glyphs {
        let dst_x = (x - left) as usize + (canvas - width) / 2;
        let dst_y = (y - top) as usize + (rows - height) / 2;
        let glyph_height = usize::from(u.max[1] - u.min[1]);
        let extra = width - (right - left) as usize - usize::from(style.bold);
        for (row, j) in (u.min[1]..u.max[1]).enumerate() {
            let shift = style.slope(glyph_height - row).min(extra);
            for (col, i) in (u.min[0]..u.max[0]).enumerate() {
                let alpha = image[(usize::from(i), usize::from(j))].a();
                let at = (dst_y + row) * canvas + dst_x + shift + col;
                samples[at] = samples[at].max(alpha);
                if style.bold {
                    samples[at + 1] = samples[at + 1].max(alpha);
                }
            }
        }
    }
    if style.underline {
        let y = (rows - height) / 2 + height - 1;
        let x = (canvas - width) / 2;
        samples[y * canvas + x..y * canvas + x + width].fill(255);
    }
    if rows == HEIGHT {
        Picture::banner(pid, canvas, &samples)
    } else {
        Picture::line(pid, canvas, rows, &samples)
    }
}
#[test]
fn banner_uses_measured_text_and_rejects_clipping() {
    for scale in [1., 1.5, 2.] {
        let ctx = Context::default();
        ctx.set_pixels_per_point(scale);
        crate::ui::offscreen_frame(&ctx, RawInput::default(), |ui| {
            let p = render(ui, 691, "Play", 36.).unwrap();
            assert_eq!(p.width, WIDTH);
            assert!(p.frame(0).filter(|&g| g > 127).count() > 100);
            assert!(render(ui, 691, &"W".repeat(60), 44.).is_err());
        });
    }
}

#[test]
fn track_strip_and_full_screen_are_bounded_and_support_long_unicode_titles() {
    for rows in [20, HEIGHT] {
        for text in ["", "Concert – Adagio", &"𝄞 W".repeat(170)] {
            let p = title(691, text, rows).unwrap();
            assert_eq!(p.height, rows);
            assert!(p.width.is_multiple_of(WIDTH) && p.width <= 4 * WIDTH);
            assert_eq!(p.frame(0).any(|v| v != 0), !text.is_empty());
        }
    }
    assert!(title(691, "bad height", 65).is_err());
}
