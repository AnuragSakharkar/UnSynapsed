//! Pure frame geometry, buffer validation and mean-color sampling for screen
//! capture. Tests use synthetic pixels and require no PipeWire installation.

pub use crate::preview::{PREVIEW_MAX_H, PREVIEW_MAX_W, PreviewFrame, fit_preview_size};
use crate::studio::{
    Rgb,
    ambient::{Grid, HEIGHT, TILES, WIDTH},
    quick::Area,
};
use anyhow::{Result, bail, ensure};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    Bgrx, // BGRx or BGRA: [B, G, R, X/A]
    Rgbx, // RGBx or RGBA: [R, G, B, X/A]
}

impl PixelFormat {
    #[inline]
    pub const fn channels(self) -> (usize, usize) {
        match self {
            Self::Bgrx => (2, 0),
            Self::Rgbx => (0, 2),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Transform {
    #[default]
    Normal,
    Rotate90,
    Rotate180,
    Rotate270,
    Flipped,
    Flipped90,
    Flipped180,
    Flipped270,
}

impl Transform {
    pub const fn from_spa(raw: u32) -> Self {
        match raw {
            1 => Self::Rotate90,
            2 => Self::Rotate180,
            3 => Self::Rotate270,
            4 => Self::Flipped,
            5 => Self::Flipped90,
            6 => Self::Flipped180,
            7 => Self::Flipped270,
            _ => Self::Normal,
        }
    }

    pub const fn logical_size(self, buf_w: u32, buf_h: u32) -> [u32; 2] {
        match self {
            Self::Rotate90 | Self::Rotate270 | Self::Flipped90 | Self::Flipped270 => [buf_h, buf_w],
            Self::Normal | Self::Rotate180 | Self::Flipped | Self::Flipped180 => [buf_w, buf_h],
        }
    }

    #[inline]
    // SPA reports the transform applied to the original image. Map a logical
    // point into that buffer, flipping first, then rotating counter-clockwise.
    pub const fn to_buffer(self, lx: u32, ly: u32, buf_w: u32, buf_h: u32) -> [u32; 2] {
        match self {
            Self::Normal => [lx, ly],
            Self::Rotate90 => [ly, buf_h - 1 - lx],
            Self::Rotate180 => [buf_w - 1 - lx, buf_h - 1 - ly],
            Self::Rotate270 => [buf_w - 1 - ly, lx],
            Self::Flipped => [buf_w - 1 - lx, ly],
            Self::Flipped90 => [ly, lx],
            Self::Flipped180 => [lx, buf_h - 1 - ly],
            Self::Flipped270 => [buf_w - 1 - ly, buf_h - 1 - lx],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub fn intersect(self, other: Self) -> Option<Self> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self
            .x
            .saturating_add(self.w)
            .min(other.x.saturating_add(other.w));
        let y1 = self
            .y
            .saturating_add(self.h)
            .min(other.y.saturating_add(other.h));
        (x0 < x1 && y0 < y1).then(|| Self {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    }
}

/// More damage rects than this make a full grid resample cheaper.
pub(super) const MAX_DAMAGE_RECTS: usize = 32;

/// Screen areas changed since a grid was produced, in logical coordinates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Damage {
    #[default]
    Full,
    Partial(Vec<Rect>),
}

/// Accumulates damage across frames until a grid update consumes it.
/// Full updates and too many rects widen to [`Damage::Full`].
#[derive(Default)]
pub(super) struct PendingDamage {
    full: bool,
    rects: Vec<Rect>,
}

impl PendingDamage {
    pub(super) fn accumulate(&mut self, damage: &Damage) {
        if self.full {
            return;
        }
        match damage {
            Damage::Full => self.widen(),
            Damage::Partial(rects) => {
                self.rects.extend_from_slice(rects);
                if self.rects.len() > MAX_DAMAGE_RECTS {
                    self.widen();
                }
            }
        }
    }

    pub(super) fn widen(&mut self) {
        self.full = true;
        self.rects.clear();
    }

    pub(super) fn clear(&mut self) {
        self.full = false;
        self.rects.clear();
    }

    pub(super) fn is_full(&self) -> bool {
        self.full
    }

    pub(super) fn rects(&self) -> &[Rect] {
        &self.rects
    }

    /// Return the accumulated damage and reset the accumulator.
    pub(super) fn take(&mut self) -> Damage {
        let damage = if self.full {
            Damage::Full
        } else {
            Damage::Partial(std::mem::take(&mut self.rects))
        };
        self.full = false;
        damage
    }
}

impl Transform {
    /// Map a buffer-space point back into logical display coordinates.
    /// Inverse of [`Transform::to_buffer`].
    pub const fn to_logical(self, bx: u32, by: u32, buf_w: u32, buf_h: u32) -> [u32; 2] {
        match self {
            Self::Normal => [bx, by],
            Self::Rotate90 => [buf_h - 1 - by, bx],
            Self::Rotate180 => [buf_w - 1 - bx, buf_h - 1 - by],
            Self::Rotate270 => [by, buf_w - 1 - bx],
            Self::Flipped => [buf_w - 1 - bx, by],
            Self::Flipped90 => [by, bx],
            Self::Flipped180 => [bx, buf_h - 1 - by],
            Self::Flipped270 => [buf_h - 1 - by, buf_w - 1 - bx],
        }
    }

    /// Map a non-empty buffer-space rectangle into its logical bounding
    /// rectangle, or `None` when it leaves the buffer.
    pub fn buffer_rect(self, rect: Rect, buf_w: u32, buf_h: u32) -> Option<Rect> {
        if rect.w == 0
            || rect.h == 0
            || rect.x.checked_add(rect.w)? > buf_w
            || rect.y.checked_add(rect.h)? > buf_h
        {
            return None;
        }
        let corners = [
            (rect.x, rect.y),
            (rect.x + rect.w - 1, rect.y),
            (rect.x, rect.y + rect.h - 1),
            (rect.x + rect.w - 1, rect.y + rect.h - 1),
        ];
        let mut min = [u32::MAX; 2];
        let mut max = [0u32; 2];
        for (bx, by) in corners {
            let [lx, ly] = self.to_logical(bx, by, buf_w, buf_h);
            min = [min[0].min(lx), min[1].min(ly)];
            max = [max[0].max(lx), max[1].max(ly)];
        }
        Some(Rect {
            x: min[0],
            y: min[1],
            w: max[0] - min[0] + 1,
            h: max[1] - min[1] + 1,
        })
    }
}

pub struct FrameView<'a> {
    data: &'a [u8],
    width: u32,
    height: u32,
    stride: u32,
    format: PixelFormat,
    transform: Transform,
}

impl<'a> FrameView<'a> {
    pub fn new(
        data: &'a [u8],
        width: u32,
        height: u32,
        stride: u32,
        format: PixelFormat,
        transform: Transform,
    ) -> Result<Self> {
        ensure!(
            width > 0 && height > 0 && width <= 32767 && height <= 32767,
            "Could not read the selected screen region."
        );
        let row_bytes = u64::from(width) * 4;
        ensure!(
            u64::from(stride) >= row_bytes,
            "Could not read the selected screen region."
        );
        let min_len = u64::from(height - 1) * u64::from(stride) + row_bytes;
        ensure!(
            data.len() as u64 >= min_len,
            "Could not read the selected screen region."
        );
        Ok(Self {
            data,
            width,
            height,
            stride,
            format,
            transform,
        })
    }

    pub fn logical_size(&self) -> [u32; 2] {
        self.transform.logical_size(self.width, self.height)
    }

    pub(super) fn transform(&self) -> Transform {
        self.transform
    }

    pub fn rgb_at(&self, lx: u32, ly: u32) -> Option<Rgb> {
        let [lw, lh] = self.logical_size();
        if lx >= lw || ly >= lh {
            return None;
        }
        let [bx, by] = self.transform.to_buffer(lx, ly, self.width, self.height);
        let offset =
            usize::try_from(u64::from(by) * u64::from(self.stride) + u64::from(bx) * 4).ok()?;
        let px = self.data.get(offset..offset + 4)?;
        let (r, b) = self.format.channels();
        Some([px[r], px[1], px[b]])
    }

    pub fn mean_rect(&self, rect: Rect) -> Result<Rgb> {
        self.sample(rect, 32)
    }

    /// Average up to four samples per tile, regardless of monitor size.
    /// Use logical coordinates so rotation, mirroring and stride stay
    /// identical to the original single-color sampling path.
    pub(super) fn grid(&self, rect: Rect) -> Result<Grid> {
        let mut grid = Grid([[0; 3]; TILES]);
        self.update_grid(rect, None, &mut grid)?;
        Ok(grid)
    }

    /// Resample the tiles of `rect` whose logical rectangle intersects a
    /// damage rect and leave the rest of `grid` untouched. `None` damage
    /// resamples every tile. Returns whether any tile was resampled.
    pub(super) fn update_grid(
        &self,
        rect: Rect,
        damage: Option<&[Rect]>,
        grid: &mut Grid,
    ) -> Result<bool> {
        let [w, h] = self.logical_size();
        ensure!(
            rect.w > 0
                && rect.h > 0
                && rect.x.saturating_add(rect.w) <= w
                && rect.y.saturating_add(rect.h) <= h,
            "Could not read the selected screen region."
        );
        let span = |i: usize, n: usize, size: u32| {
            let start = i as u64 * u64::from(size) / n as u64;
            let end = ((i as u64 + 1) * u64::from(size)).div_ceil(n as u64);
            (start as u32, (end - start) as u32)
        };
        let mut updated = false;
        for (i, tile) in grid.0.iter_mut().enumerate() {
            let (x, tw) = span(i % WIDTH, WIDTH, rect.w);
            let (y, th) = span(i / WIDTH, HEIGHT, rect.h);
            let tile_rect = Rect {
                x: rect.x + x,
                y: rect.y + y,
                w: tw,
                h: th,
            };
            if let Some(rects) = damage
                && !rects.iter().any(|d| d.intersect(tile_rect).is_some())
            {
                continue;
            }
            *tile = self.sample(tile_rect, 2)?;
            updated = true;
        }
        Ok(updated)
    }

    /// Downscale `rect` (logical coordinates) into a bounded RGB preview.
    /// Each preview pixel averages up to four samples of its sub-rectangle,
    /// so the work is bounded by the preview size, not the monitor size.
    pub(super) fn preview(&self, rect: Rect, max_w: u32, max_h: u32) -> Result<PreviewFrame> {
        let [lw, lh] = self.logical_size();
        ensure!(
            rect.w > 0
                && rect.h > 0
                && rect.x.saturating_add(rect.w) <= lw
                && rect.y.saturating_add(rect.h) <= lh,
            "Could not read the selected screen region."
        );
        let [width, height] = fit_preview_size(rect.w, rect.h, max_w, max_h);
        ensure!(
            width > 0 && height > 0,
            "Could not read the selected screen region."
        );
        let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
        let span = |i: u32, n: u32, size: u32| {
            let start = u64::from(i) * u64::from(size) / u64::from(n);
            let end = ((u64::from(i) + 1) * u64::from(size)).div_ceil(u64::from(n));
            (start as u32, (end - start) as u32)
        };
        for y in 0..height {
            let (top, rows) = span(y, height, rect.h);
            for x in 0..width {
                let (left, cols) = span(x, width, rect.w);
                let pixel = self.sample(
                    Rect {
                        x: rect.x + left,
                        y: rect.y + top,
                        w: cols,
                        h: rows,
                    },
                    2,
                )?;
                rgb.extend_from_slice(&pixel);
            }
        }
        Ok(PreviewFrame { width, height, rgb })
    }

    fn sample(&self, rect: Rect, limit: u32) -> Result<Rgb> {
        let [lw, lh] = self.logical_size();
        let Some(r) = rect.intersect(Rect {
            x: 0,
            y: 0,
            w: lw,
            h: lh,
        }) else {
            bail!("Could not read the selected screen region.");
        };
        let cols = r.w.min(limit);
        let rows = r.h.min(limit);
        let mut sums = [0u64; 3];
        for iy in 0..rows {
            let ly =
                r.y + ((2 * u64::from(iy) + 1) * u64::from(r.h) / (2 * u64::from(rows))) as u32;
            for ix in 0..cols {
                let lx =
                    r.x + ((2 * u64::from(ix) + 1) * u64::from(r.w) / (2 * u64::from(cols))) as u32;
                let Some(px) = self.rgb_at(lx, ly) else {
                    bail!("Could not read the selected screen region.");
                };
                for (i, v) in px.into_iter().enumerate() {
                    sums[i] += u64::from(v);
                }
            }
        }
        let n = u64::from(cols) * u64::from(rows);
        Ok(sums.map(|v| ((v + n / 2) / n) as u8))
    }
}

pub fn area_rect(area: Area, logical_w: u32, logical_h: u32) -> Result<Rect> {
    let [x, y, w, h] = area.rect(logical_w, logical_h)?;
    Ok(Rect { x, y, w, h })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_pixel(format: PixelFormat, rgb: Rgb) -> [u8; 4] {
        match format {
            PixelFormat::Bgrx => [rgb[2], rgb[1], rgb[0], 0xff],
            PixelFormat::Rgbx => [rgb[0], rgb[1], rgb[2], 0xff],
        }
    }

    #[test]
    fn spatial_tiles_stay_inside_rotated_cropped_and_tiny_areas() -> Result<()> {
        for format in [PixelFormat::Bgrx, PixelFormat::Rgbx] {
            let mut buf = [0u8; 28];
            for (i, color) in [[1, 2, 3], [20, 30, 40], [51, 52, 53], [60, 70, 80]]
                .into_iter()
                .enumerate()
            {
                let offset = i / 2 * 16 + i % 2 * 4;
                buf[offset..offset + 4].copy_from_slice(&encode_pixel(format, color));
            }
            for raw in 0..=7 {
                let frame = FrameView::new(&buf, 2, 2, 16, format, Transform::from_spa(raw))?;
                let grid = frame.grid(area_rect(Area([0, 0, 100, 100]), 2, 2)?)?;
                for (index, tile) in grid.0.iter().enumerate() {
                    let x = 2 * (index % WIDTH) / WIDTH;
                    let y = 2 * (index / WIDTH) / HEIGHT;
                    assert_eq!(*tile, frame.rgb_at(x as u32, y as u32).unwrap());
                }
                let grid = frame.grid(area_rect(Area([50, 50, 100, 100]), 2, 2)?)?;
                assert!(grid.0.iter().all(|&c| Some(c) == frame.rgb_at(1, 1)));
                assert!(
                    frame
                        .grid(Rect {
                            x: 1,
                            y: 0,
                            w: 2,
                            h: 1
                        })
                        .is_err()
                );
            }
        }
        Ok(())
    }

    #[test]
    fn mean_rect_handles_formats_strides_and_odd_sizes() -> Result<()> {
        let width = 17u32;
        let height = 13u32;
        let stride = width * 4 + 20; // 88 bytes with 20-byte row padding
        let tight_len = ((height - 1) * stride + width * 4) as usize;

        for format in [PixelFormat::Bgrx, PixelFormat::Rgbx] {
            let mut buf = vec![0xaa; tight_len];
            let mut sums = [0u64; 3];
            for y in 0..height {
                for x in 0..width {
                    let rgb = [
                        ((x * 13 + y * 5) % 256) as u8,
                        ((x * 7 + y * 17) % 256) as u8,
                        ((x * 3 + y * 19) % 256) as u8,
                    ];
                    let off = (y * stride + x * 4) as usize;
                    buf[off..off + 4].copy_from_slice(&encode_pixel(format, rgb));
                    for i in 0..3 {
                        sums[i] += u64::from(rgb[i]);
                    }
                }
            }
            let view = FrameView::new(&buf, width, height, stride, format, Transform::Normal)?;
            assert_eq!(view.logical_size(), [width, height]);

            let n = u64::from(width * height);
            let expected = sums.map(|v| ((v + n / 2) / n) as u8);
            assert_eq!(
                view.mean_rect(Rect {
                    x: 0,
                    y: 0,
                    w: width,
                    h: height,
                })?,
                expected
            );
            assert_eq!(view.rgb_at(0, 0), Some([0, 0, 0]));
            assert_eq!(view.rgb_at(width, 0), None);
        }
        Ok(())
    }

    #[test]
    fn rejects_zero_dimensions_short_buffers_and_invalid_strides() {
        let buf = vec![0u8; 64];
        assert!(FrameView::new(&buf, 0, 4, 16, PixelFormat::Bgrx, Transform::Normal).is_err());
        assert!(FrameView::new(&buf, 4, 0, 16, PixelFormat::Bgrx, Transform::Normal).is_err());
        assert!(
            FrameView::new(
                &buf,
                32768,
                1,
                32768 * 4,
                PixelFormat::Bgrx,
                Transform::Normal
            )
            .is_err()
        );
        assert!(FrameView::new(&buf, 4, 4, 12, PixelFormat::Bgrx, Transform::Normal).is_err());
        // Tight length for 4x4 with stride 20 is 3*20 + 16 = 76; 75 must fail.
        let short = vec![0u8; 75];
        assert!(FrameView::new(&short, 4, 4, 20, PixelFormat::Bgrx, Transform::Normal).is_err());
        let exact = vec![0u8; 76];
        assert!(FrameView::new(&exact, 4, 4, 20, PixelFormat::Bgrx, Transform::Normal).is_ok());
        assert!(area_rect(Area([50, 50, 50, 100]), 1920, 1080).is_err());
        assert!(area_rect(Area([60, 10, 40, 90]), 1920, 1080).is_err());
    }

    #[test]
    fn area_scales_to_buffer_pixels_and_rotates_cleanly() -> Result<()> {
        // 5120x2160 physical buffer (e.g. 3413x1440 logical @ 150% scale)
        assert_eq!(
            area_rect(Area([25, 50, 75, 100]), 5120, 2160)?,
            Rect {
                x: 1280,
                y: 1080,
                w: 2560,
                h: 1080,
            }
        );

        // 4x2 quadrant buffer where each 2x1 quadrant has a distinct primary color:
        // (bx<2, by=0) -> R, (bx>=2, by=0) -> G, (bx<2, by=1) -> B, (bx>=2, by=1) -> W
        let (buf_w, buf_h) = (4u32, 2u32);
        let stride = buf_w * 4;
        let mut buf = vec![0u8; (buf_h * stride) as usize];
        let color_for = |bx: u32, by: u32| -> Rgb {
            match (bx >= 2, by >= 1) {
                (false, false) => [200, 0, 0],
                (true, false) => [0, 200, 0],
                (false, true) => [0, 0, 200],
                (true, true) => [200, 200, 200],
            }
        };
        for by in 0..buf_h {
            for bx in 0..buf_w {
                let off = (by * stride + bx * 4) as usize;
                buf[off..off + 4]
                    .copy_from_slice(&encode_pixel(PixelFormat::Rgbx, color_for(bx, by)));
            }
        }

        for raw in 0..8u32 {
            let tr = Transform::from_spa(raw);
            let view = FrameView::new(&buf, buf_w, buf_h, stride, PixelFormat::Rgbx, tr)?;
            let [lw, lh] = view.logical_size();
            // Check orientation against independent expected corners. A
            // full-frame mean alone cannot detect swapped rotations.
            let top_left = [
                (0, 0),
                (0, 1),
                (3, 1),
                (3, 0),
                (3, 0),
                (0, 0),
                (0, 1),
                (3, 1),
            ][raw as usize];
            assert_eq!(view.rgb_at(0, 0), Some(color_for(top_left.0, top_left.1)));
            let swapped = matches!(
                tr,
                Transform::Rotate90
                    | Transform::Rotate270
                    | Transform::Flipped90
                    | Transform::Flipped270
            );
            assert_eq!(
                [lw, lh],
                if swapped {
                    [buf_h, buf_w]
                } else {
                    [buf_w, buf_h]
                }
            );

            // Every logical pixel must map to a unique buffer pixel in-bounds.
            let mut seen = std::collections::BTreeSet::new();
            for ly in 0..lh {
                for lx in 0..lw {
                    let [bx, by] = tr.to_buffer(lx, ly, buf_w, buf_h);
                    assert!(bx < buf_w && by < buf_h);
                    assert!(seen.insert((bx, by)));
                    assert_eq!(view.rgb_at(lx, ly), Some(color_for(bx, by)));
                }
            }
            assert_eq!(seen.len(), (buf_w * buf_h) as usize);

            // Full-frame mean is invariant under all 8 transforms: ([200+0+0+200]/4 = 100, ...).
            assert_eq!(
                view.mean_rect(Rect {
                    x: 0,
                    y: 0,
                    w: lw,
                    h: lh,
                })?,
                [100, 100, 100]
            );
        }
        assert_eq!(Transform::from_spa(99), Transform::Normal);
        Ok(())
    }

    #[test]
    fn preview_size_keeps_aspect_and_never_upscales() {
        assert_eq!(fit_preview_size(5120, 2160, 256, 144), [256, 108]);
        assert_eq!(fit_preview_size(2160, 5120, 256, 144), [61, 144]);
        assert_eq!(fit_preview_size(1080, 1920, 256, 144), [81, 144]);
        assert_eq!(fit_preview_size(64, 48, 256, 144), [64, 48]);
        assert_eq!(fit_preview_size(256, 144, 256, 144), [256, 144]);
        // Odd sizes round to the nearest pixel and stay inside the limit.
        assert_eq!(fit_preview_size(1001, 777, 256, 144), [186, 144]);
        assert_eq!(fit_preview_size(777, 1001, 256, 144), [112, 144]);
        // Extreme aspect ratios never collapse to zero height or width.
        assert_eq!(fit_preview_size(100000, 1, 256, 144), [256, 1]);
        assert_eq!(fit_preview_size(1, 100000, 256, 144), [1, 144]);
        assert_eq!(fit_preview_size(0, 100, 256, 144), [0, 0]);
        assert_eq!(fit_preview_size(100, 0, 256, 144), [0, 0]);
        assert_eq!(fit_preview_size(100, 100, 0, 144), [0, 0]);
        assert_eq!(fit_preview_size(100, 100, 256, 0), [0, 0]);
        for (w, h) in [(5120, 2160), (1001, 777), (777, 1001), (1920, 1200)] {
            let [pw, ph] = fit_preview_size(w, h, 256, 144);
            assert!(pw <= 256 && ph <= 144 && pw > 0 && ph > 0);
            let aspect = u64::from(pw) * u64::from(h);
            let expected = u64::from(ph) * u64::from(w);
            assert!(aspect.abs_diff(expected) <= u64::from(w.max(h)));
        }
    }

    #[test]
    fn preview_honours_formats_strides_and_odd_sizes() -> Result<()> {
        // 17x13 with 20 bytes of stride padding: no downscale, so every
        // preview pixel must equal its logical source pixel exactly.
        let width = 17u32;
        let height = 13u32;
        let stride = width * 4 + 20;
        let tight_len = ((height - 1) * stride + width * 4) as usize;
        for format in [PixelFormat::Bgrx, PixelFormat::Rgbx] {
            let mut buf = vec![0xaa; tight_len];
            let mut expected = Vec::new();
            for y in 0..height {
                for x in 0..width {
                    let rgb = [
                        ((x * 13 + y * 5) % 256) as u8,
                        ((x * 7 + y * 17) % 256) as u8,
                        ((x * 3 + y * 19) % 256) as u8,
                    ];
                    let off = (y * stride + x * 4) as usize;
                    buf[off..off + 4].copy_from_slice(&encode_pixel(format, rgb));
                    expected.extend_from_slice(&rgb);
                }
            }
            let view = FrameView::new(&buf, width, height, stride, format, Transform::Normal)?;
            let frame = view.preview(
                Rect {
                    x: 0,
                    y: 0,
                    w: width,
                    h: height,
                },
                PREVIEW_MAX_W,
                PREVIEW_MAX_H,
            )?;
            assert_eq!((frame.width, frame.height), (width, height));
            assert_eq!(frame.rgb, expected);
        }
        Ok(())
    }

    #[test]
    fn preview_downscales_area_rects_and_follows_transforms() -> Result<()> {
        // 4x4 frame split into a red left half and blue right half.
        let mut buf = vec![0u8; 4 * 4 * 4];
        let color = |x: usize| -> Rgb { if x < 2 { [255, 0, 0] } else { [0, 0, 255] } };
        for y in 0..4 {
            for x in 0..4 {
                let off = y * 16 + x * 4;
                buf[off..off + 4].copy_from_slice(&encode_pixel(PixelFormat::Rgbx, color(x)));
            }
        }
        let view = FrameView::new(&buf, 4, 4, 16, PixelFormat::Rgbx, Transform::Normal)?;
        let frame = view.preview(
            Rect {
                x: 0,
                y: 0,
                w: 4,
                h: 4,
            },
            2,
            2,
        )?;
        assert_eq!((frame.width, frame.height), (2, 2));
        assert_eq!(frame.rgb, vec![255, 0, 0, 0, 0, 255, 255, 0, 0, 0, 0, 255]);
        // A sub-rect that lies entirely in the red half is uniform red.
        let frame = view.preview(
            Rect {
                x: 0,
                y: 0,
                w: 2,
                h: 4,
            },
            16,
            16,
        )?;
        assert_eq!((frame.width, frame.height), (2, 4));
        assert!(frame.rgb.chunks_exact(3).all(|p| p == [255, 0, 0]));
        // Odd size keeps aspect when downscaled.
        let mut odd = vec![0u8; 101 * 57 * 4];
        for pixel in odd.chunks_exact_mut(4) {
            pixel.copy_from_slice(&[7, 8, 9, 0xff]);
        }
        let view = FrameView::new(&odd, 101, 57, 101 * 4, PixelFormat::Rgbx, Transform::Normal)?;
        let frame = view.preview(
            Rect {
                x: 0,
                y: 0,
                w: 101,
                h: 57,
            },
            256,
            144,
        )?;
        assert_eq!((frame.width, frame.height), (101, 57));
        assert_eq!(frame.rgb.len(), 101 * 57 * 3);
        let frame = view.preview(
            Rect {
                x: 0,
                y: 0,
                w: 101,
                h: 57,
            },
            16,
            16,
        )?;
        assert_eq!((frame.width, frame.height), (16, 9));
        assert_eq!(frame.rgb.len(), 16 * 9 * 3);
        assert!(frame.rgb.chunks_exact(3).all(|p| p == [7, 8, 9]));

        // 2x2 quadrant frame: all 8 transforms and the 1x1 average.
        let (bw, bh) = (2u32, 2u32);
        let stride = bw * 4 + 8;
        let mut quad = vec![0u8; (bh * stride) as usize];
        let colors = [[200, 0, 0], [0, 200, 0], [0, 0, 200], [200, 200, 200]];
        for (i, c) in colors.into_iter().enumerate() {
            let off = i / 2 * 16 + i % 2 * 4;
            quad[off..off + 4].copy_from_slice(&encode_pixel(PixelFormat::Rgbx, c));
        }
        for raw in 0..=7 {
            let transform = Transform::from_spa(raw);
            let view = FrameView::new(&quad, bw, bh, stride, PixelFormat::Rgbx, transform)?;
            let [lw, lh] = view.logical_size();
            let full = Rect {
                x: 0,
                y: 0,
                w: lw,
                h: lh,
            };
            let frame = view.preview(full, 8, 8)?;
            assert_eq!((frame.width, frame.height), (lw, lh));
            for y in 0..lh {
                for x in 0..lw {
                    let off = ((y * lw + x) * 3) as usize;
                    assert_eq!(
                        &frame.rgb[off..off + 3],
                        view.rgb_at(x, y).unwrap().as_slice()
                    );
                }
            }
            let one = view.preview(full, 1, 1)?;
            assert_eq!((one.width, one.height), (1, 1));
            assert_eq!(one.rgb, vec![100, 100, 100]);
        }
        Ok(())
    }

    #[test]
    fn pending_damage_merges_rects_and_widens_when_exhausted() {
        let one = Rect {
            x: 0,
            y: 0,
            w: 1,
            h: 1,
        };
        let other = Rect {
            x: 2,
            y: 0,
            w: 1,
            h: 1,
        };
        let mut pending = PendingDamage::default();
        pending.accumulate(&Damage::Partial(vec![]));
        assert_eq!(pending.take(), Damage::Partial(vec![]));
        pending.accumulate(&Damage::Partial(vec![one]));
        pending.accumulate(&Damage::Partial(vec![other]));
        assert_eq!(pending.rects(), &[one, other]);
        assert_eq!(pending.take(), Damage::Partial(vec![one, other]));
        assert!(pending.rects().is_empty());
        for _ in 0..=MAX_DAMAGE_RECTS {
            pending.accumulate(&Damage::Partial(vec![one]));
        }
        assert!(pending.is_full());
        assert_eq!(pending.take(), Damage::Full);
        assert!(!pending.is_full());
        pending.accumulate(&Damage::Full);
        assert!(pending.is_full());
        pending.clear();
        assert!(!pending.is_full() && pending.rects().is_empty());
    }

    #[test]
    fn buffer_damage_rects_map_back_through_every_transform() {
        let (buf_w, buf_h) = (5u32, 3u32);
        for raw in 0..=7u32 {
            let tr = Transform::from_spa(raw);
            let [lw, lh] = tr.logical_size(buf_w, buf_h);
            // Every buffer pixel walks to a unique in-bounds logical pixel.
            let mut seen = std::collections::BTreeSet::new();
            for by in 0..buf_h {
                for bx in 0..buf_w {
                    let [lx, ly] = tr.to_logical(bx, by, buf_w, buf_h);
                    assert!(lx < lw && ly < lh);
                    assert_eq!(tr.to_buffer(lx, ly, buf_w, buf_h), [bx, by]);
                    assert!(seen.insert((lx, ly)));
                }
            }
            // A buffer rectangle maps to the bounding box of its logical image.
            for rect in [
                Rect {
                    x: 0,
                    y: 0,
                    w: 1,
                    h: 1,
                },
                Rect {
                    x: 1,
                    y: 0,
                    w: 3,
                    h: 1,
                },
                Rect {
                    x: 0,
                    y: 1,
                    w: 2,
                    h: 2,
                },
                Rect {
                    x: 2,
                    y: 1,
                    w: 3,
                    h: 2,
                },
                Rect {
                    x: 0,
                    y: 0,
                    w: buf_w,
                    h: buf_h,
                },
            ] {
                let mut min = [u32::MAX; 2];
                let mut max = [0u32; 2];
                for by in rect.y..rect.y + rect.h {
                    for bx in rect.x..rect.x + rect.w {
                        let [lx, ly] = tr.to_logical(bx, by, buf_w, buf_h);
                        min = [min[0].min(lx), min[1].min(ly)];
                        max = [max[0].max(lx), max[1].max(ly)];
                    }
                }
                let expected = Rect {
                    x: min[0],
                    y: min[1],
                    w: max[0] - min[0] + 1,
                    h: max[1] - min[1] + 1,
                };
                assert_eq!(tr.buffer_rect(rect, buf_w, buf_h), Some(expected));
            }
            // Empty and out-of-bounds rectangles are rejected.
            for rect in [
                Rect {
                    x: 0,
                    y: 0,
                    w: 0,
                    h: 1,
                },
                Rect {
                    x: buf_w,
                    y: 0,
                    w: 1,
                    h: 1,
                },
                Rect {
                    x: 0,
                    y: buf_h,
                    w: 1,
                    h: 1,
                },
                Rect {
                    x: u32::MAX,
                    y: 0,
                    w: 1,
                    h: 1,
                },
            ] {
                assert_eq!(tr.buffer_rect(rect, buf_w, buf_h), None);
            }
        }
    }

    #[test]
    fn damage_resamples_only_tiles_intersecting_a_rect() -> Result<()> {
        // Use one buffer pixel per tile so each tile color is a pixel.
        let (w, h) = (WIDTH as u32, HEIGHT as u32);
        let stride = w * 4;
        let mut buf = vec![0u8; (h * stride) as usize];
        let paint = |buf: &mut [u8], x: u32, y: u32, rgb: Rgb| {
            let off = (y * stride + x * 4) as usize;
            buf[off..off + 4].copy_from_slice(&encode_pixel(PixelFormat::Rgbx, rgb));
        };
        for y in 0..h {
            for x in 0..w {
                paint(&mut buf, x, y, [10, 20, 30]);
            }
        }
        let area = Rect { x: 0, y: 0, w, h };
        let view = FrameView::new(&buf, w, h, stride, PixelFormat::Rgbx, Transform::Normal)?;
        let mut grid = view.grid(area)?;
        assert!(grid.0.iter().all(|&c| c == [10, 20, 30]));

        paint(&mut buf, 1, 0, [200, 0, 0]);
        let missed = 2 * WIDTH + 3;
        paint(&mut buf, 3, 2, [0, 200, 0]);
        let view = FrameView::new(&buf, w, h, stride, PixelFormat::Rgbx, Transform::Normal)?;
        let damage = Rect {
            x: 0,
            y: 0,
            w: 2,
            h: 1,
        };
        assert!(view.update_grid(area, Some(&[damage]), &mut grid)?);
        assert_eq!(grid.0[0], [10, 20, 30]);
        assert_eq!(grid.0[1], [200, 0, 0]);
        assert_eq!(
            grid.0[missed],
            [10, 20, 30],
            "tile outside damage unchanged"
        );

        // A damage rect outside the area resamples nothing.
        let outside = Rect {
            x: w + 1,
            y: 0,
            w: 1,
            h: 1,
        };
        assert!(!view.update_grid(area, Some(&[outside]), &mut grid)?);
        // `None` damage refreshes every tile, including the missed one.
        assert!(view.update_grid(area, None, &mut grid)?);
        assert_eq!(grid.0[missed], [0, 200, 0]);
        Ok(())
    }

    #[test]
    fn preview_rejects_rects_outside_the_logical_frame() -> Result<()> {
        let buf = vec![0u8; 16];
        let view = FrameView::new(&buf, 2, 2, 8, PixelFormat::Rgbx, Transform::Normal)?;
        assert!(
            view.preview(
                Rect {
                    x: 1,
                    y: 0,
                    w: 2,
                    h: 1
                },
                8,
                8
            )
            .is_err()
        );
        assert!(
            view.preview(
                Rect {
                    x: 0,
                    y: 0,
                    w: 0,
                    h: 2
                },
                8,
                8
            )
            .is_err()
        );
        Ok(())
    }
}
