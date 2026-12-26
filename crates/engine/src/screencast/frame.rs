//! Pure frame geometry, buffer validation and mean-color sampling for screen
//! capture. Tests use synthetic pixels and require no PipeWire installation.

use crate::studio::{Rgb, layout::Layout, quick::Area};
use anyhow::{Result, bail, ensure};

pub const MAX_SAMPLE_POINTS: usize = 2000;
pub const PREVIEW_MAX_W: u32 = 160;
pub const PREVIEW_MAX_H: u32 = 90;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewFrame {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

pub fn fit_preview_size(w: u32, h: u32, max_w: u32, max_h: u32) -> [u32; 2] {
    if w == 0 || h == 0 || max_w == 0 || max_h == 0 {
        return [0, 0];
    }
    if w <= max_w && h <= max_h {
        [w, h]
    } else if u64::from(w) * u64::from(max_h) >= u64::from(h) * u64::from(max_w) {
        let ph = (((u64::from(h) * u64::from(max_w) + u64::from(w) / 2) / u64::from(w)) as u32)
            .clamp(1, max_h);
        [max_w, ph]
    } else {
        let pw = (((u64::from(w) * u64::from(max_h) + u64::from(h) / 2) / u64::from(h)) as u32)
            .clamp(1, max_w);
        [pw, max_h]
    }
}

impl PreviewFrame {
    fn valid(&self) -> bool {
        self.width > 0
            && self.height > 0
            && (self.width as usize)
                .checked_mul(self.height as usize)
                .and_then(|n| n.checked_mul(3))
                == Some(self.rgb.len())
    }

    #[inline]
    fn rgb_at(&self, x: u32, y: u32) -> Option<Rgb> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let off = ((u64::from(y) * u64::from(self.width) + u64::from(x)) * 3) as usize;
        let px = self.rgb.get(off..off + 3)?;
        Some([px[0], px[1], px[2]])
    }

    pub fn sample_mean(&self, area: Area, slice: Option<CanvasSlice>) -> Option<Rgb> {
        if !self.valid() {
            return None;
        }
        let area_r = area_rect(area, self.width, self.height).ok()?;
        let target = match slice {
            Some(s) => match s.sub_rect(area_r) {
                Some(sub) => sub,
                None => return Some([0; 3]),
            },
            None => area_r,
        };
        let Some(r) = target.intersect(Rect {
            x: 0,
            y: 0,
            w: self.width,
            h: self.height,
        }) else {
            return Some([0; 3]);
        };
        let cols = r.w.min(32);
        let rows = r.h.min(32);
        let mut sums = [0u64; 3];
        for iy in 0..rows {
            let y = r.y + ((2 * u64::from(iy) + 1) * u64::from(r.h) / (2 * u64::from(rows))) as u32;
            for ix in 0..cols {
                let x =
                    r.x + ((2 * u64::from(ix) + 1) * u64::from(r.w) / (2 * u64::from(cols))) as u32;
                let px = self.rgb_at(x, y)?;
                for (i, v) in px.into_iter().enumerate() {
                    sums[i] += u64::from(v);
                }
            }
        }
        let n = u64::from(cols) * u64::from(rows);
        Some(sums.map(|v| ((v + n / 2) / n) as u8))
    }

    pub fn sample_layout(
        &self,
        area: Area,
        layout: &Layout,
        slice: Option<CanvasSlice>,
    ) -> Vec<(u16, Rgb)> {
        if !self.valid() {
            return Vec::new();
        }
        let Ok(area_r) = area_rect(area, self.width, self.height) else {
            return Vec::new();
        };
        let dev = slice.map_or_else(|| DeviceRect::from_rect(area_r), |s| s.device_rect(area_r));
        let mut visible: Vec<_> = layout.visible().collect();
        visible.sort_by_key(|c| c.id);

        let [lw, lh] = layout.size;
        let dw = dev.x1 - dev.x0;
        let dh = dev.y1 - dev.y0;
        if lw == 0 || lh == 0 || dw <= 0 || dh <= 0 {
            return visible.into_iter().map(|c| (c.id, [0; 3])).collect();
        }

        let ax0 = i64::from(area_r.x);
        let ay0 = i64::from(area_r.y);
        let ax1 = ax0 + i64::from(area_r.w);
        let ay1 = ay0 + i64::from(area_r.h);
        let fw_i = i64::from(self.width);
        let fh_i = i64::from(self.height);
        let lw_i = i64::from(lw);
        let lh_i = i64::from(lh);

        let mut out = Vec::with_capacity(visible.len());
        for cell in visible {
            let [cx, cy, cw, ch] = cell.bounds;
            let cx0 = cx.saturating_sub(cw / 2);
            let cx1 = cx.saturating_add(cw.div_ceil(2)).min(lw);
            let cy0 = cy.saturating_sub(ch / 2);
            let cy1 = cy.saturating_add(ch.div_ceil(2)).min(lh);
            if cx0 >= cx1 || cy0 >= cy1 {
                out.push((cell.id, [0; 3]));
                continue;
            }
            let px0 = dev.x0 + (i64::from(cx0) * dw) / lw_i;
            let px1 = dev.x0 + (i64::from(cx1) * dw + lw_i - 1) / lw_i;
            let py0 = dev.y0 + (i64::from(cy0) * dh) / lh_i;
            let py1 = dev.y0 + (i64::from(cy1) * dh + lh_i - 1) / lh_i;

            let rx0 = px0.max(ax0).max(0);
            let rx1 = px1.min(ax1).min(fw_i);
            let ry0 = py0.max(ay0).max(0);
            let ry1 = py1.min(ay1).min(fh_i);
            if rx0 >= rx1 || ry0 >= ry1 {
                out.push((cell.id, [0; 3]));
                continue;
            }
            let mapped = Rect {
                x: rx0 as u32,
                y: ry0 as u32,
                w: (rx1 - rx0) as u32,
                h: (ry1 - ry0) as u32,
            };
            let s = mapped.w.min(mapped.h);
            let g = if s < 3 {
                1u32
            } else if s < 12 {
                3u32
            } else {
                5u32
            };
            let (mut r, mut gr, mut b) = (0u32, 0u32, 0u32);
            for iy in 0..g {
                let y = mapped.y
                    + ((2 * u64::from(iy) + 1) * u64::from(mapped.h) / (2 * u64::from(g))) as u32;
                for ix in 0..g {
                    let x = mapped.x
                        + ((2 * u64::from(ix) + 1) * u64::from(mapped.w) / (2 * u64::from(g)))
                            as u32;
                    if let Some(px) = self.rgb_at(x, y) {
                        r += u32::from(px[0]);
                        gr += u32::from(px[1]);
                        b += u32::from(px[2]);
                    }
                }
            }
            let n = g * g;
            let half = n / 2;
            out.push((
                cell.id,
                [
                    ((r + half) / n) as u8,
                    ((gr + half) / n) as u8,
                    ((b + half) / n) as u8,
                ],
            ));
        }
        out
    }
}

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

    pub fn intersects(self, other: Self) -> bool {
        self.intersect(other).is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceRect {
    pub x0: i64,
    pub y0: i64,
    pub x1: i64,
    pub y1: i64,
}

impl DeviceRect {
    pub fn from_rect(r: Rect) -> Self {
        Self {
            x0: i64::from(r.x),
            y0: i64::from(r.y),
            x1: i64::from(r.x) + i64::from(r.w),
            y1: i64::from(r.y) + i64::from(r.h),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VirtualRect {
    pub x0: i64,
    pub y0: i64,
    pub x1: i64,
    pub y1: i64,
}

impl VirtualRect {
    pub fn from_center_extent(pos: [i16; 2], extent: [u16; 2]) -> Self {
        let (cx, cy) = (i64::from(pos[0]) * 2, i64::from(pos[1]) * 2);
        let (w, h) = (i64::from(extent[0]), i64::from(extent[1]));
        Self {
            x0: cx - w,
            y0: cy - h,
            x1: cx + w,
            y1: cy + h,
        }
    }

    pub fn is_valid(self) -> bool {
        self.x0 < self.x1 && self.y0 < self.y1
    }

    pub fn union(rects: impl IntoIterator<Item = Self>) -> Option<Self> {
        rects
            .into_iter()
            .filter(|r| r.is_valid())
            .reduce(|a, b| Self {
                x0: a.x0.min(b.x0),
                y0: a.y0.min(b.y0),
                x1: a.x1.max(b.x1),
                y1: a.y1.max(b.y1),
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CanvasSlice {
    pub device: VirtualRect,
    pub canvas: VirtualRect,
}

impl CanvasSlice {
    pub fn is_full(&self) -> bool {
        self.device == self.canvas
    }

    pub fn device_rect(&self, area: Rect) -> DeviceRect {
        if !self.device.is_valid() || !self.canvas.is_valid() {
            return DeviceRect {
                x0: 0,
                y0: 0,
                x1: 0,
                y1: 0,
            };
        }
        if self.is_full() {
            return DeviceRect::from_rect(area);
        }
        let cw = i128::from(self.canvas.x1) - i128::from(self.canvas.x0);
        let ch = i128::from(self.canvas.y1) - i128::from(self.canvas.y0);
        let map_lo = |v: i64, c0: i64, den: i128, a0: u32, a_len: u32| -> i64 {
            let num = (i128::from(v) - i128::from(c0)) * i128::from(a_len);
            (i128::from(a0) + num.div_euclid(den)).clamp(i128::from(i64::MIN), i128::from(i64::MAX))
                as i64
        };
        let map_hi = |v: i64, c0: i64, den: i128, a0: u32, a_len: u32| -> i64 {
            let num = (i128::from(v) - i128::from(c0)) * i128::from(a_len) + den - 1;
            (i128::from(a0) + num.div_euclid(den)).clamp(i128::from(i64::MIN), i128::from(i64::MAX))
                as i64
        };
        DeviceRect {
            x0: map_lo(self.device.x0, self.canvas.x0, cw, area.x, area.w),
            y0: map_lo(self.device.y0, self.canvas.y0, ch, area.y, area.h),
            x1: map_hi(self.device.x1, self.canvas.x0, cw, area.x, area.w),
            y1: map_hi(self.device.y1, self.canvas.y0, ch, area.y, area.h),
        }
    }

    pub fn sub_rect(&self, area: Rect) -> Option<Rect> {
        let dev = self.device_rect(area);
        let ax0 = i64::from(area.x);
        let ay0 = i64::from(area.y);
        let ax1 = i64::from(area.x.saturating_add(area.w));
        let ay1 = i64::from(area.y.saturating_add(area.h));
        let x0 = dev.x0.max(ax0);
        let y0 = dev.y0.max(ay0);
        let x1 = dev.x1.min(ax1);
        let y1 = dev.y1.min(ay1);
        (x0 < x1 && y0 < y1).then(|| Rect {
            x: x0 as u32,
            y: y0 as u32,
            w: (x1 - x0) as u32,
            h: (y1 - y0) as u32,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellPlan {
    pub cell_id: u16,
    pub buffer_rect: Rect,
    pub start: u16,
    pub count: u8,
}

#[derive(Clone, Debug)]
pub struct SamplePlan {
    width: u32,
    height: u32,
    stride: u32,
    transform: Transform,
    cells: Vec<CellPlan>,
    offsets: Vec<usize>,
}

impl SamplePlan {
    pub fn build(
        layout: &Layout,
        area_rect: Rect,
        dev: DeviceRect,
        buf_w: u32,
        buf_h: u32,
        stride: u32,
        transform: Transform,
    ) -> Self {
        let mut visible: Vec<_> = layout.visible().collect();
        visible.sort_by_key(|c| c.id);

        let empty_rect = Rect {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        };
        let [lw, lh] = layout.size;
        let dw = dev.x1 - dev.x0;
        let dh = dev.y1 - dev.y0;
        let valid_geom = buf_w > 0
            && buf_h > 0
            && u64::from(stride) >= u64::from(buf_w) * 4
            && lw > 0
            && lh > 0
            && dw > 0
            && dh > 0;

        if !valid_geom {
            let cells = visible
                .into_iter()
                .map(|c| CellPlan {
                    cell_id: c.id,
                    buffer_rect: empty_rect,
                    start: 0,
                    count: 0,
                })
                .collect();
            return Self {
                width: buf_w,
                height: buf_h,
                stride,
                transform,
                cells,
                offsets: Vec::new(),
            };
        }

        let [fw, fh] = transform.logical_size(buf_w, buf_h);
        let ax0 = i64::from(area_rect.x);
        let ay0 = i64::from(area_rect.y);
        let ax1 = ax0 + i64::from(area_rect.w);
        let ay1 = ay0 + i64::from(area_rect.h);
        let fw_i = i64::from(fw);
        let fh_i = i64::from(fh);
        let lw_i = i64::from(lw);
        let lh_i = i64::from(lh);

        let mut mapped_rects: Vec<Option<Rect>> = Vec::with_capacity(visible.len());
        let mut grids: Vec<u8> = Vec::with_capacity(visible.len());
        let mut total_points: usize = 0;

        for cell in &visible {
            let [cx, cy, cw, ch] = cell.bounds;
            let cx0 = cx.saturating_sub(cw / 2);
            let cx1 = cx.saturating_add(cw.div_ceil(2)).min(lw);
            let cy0 = cy.saturating_sub(ch / 2);
            let cy1 = cy.saturating_add(ch.div_ceil(2)).min(lh);
            if cx0 >= cx1 || cy0 >= cy1 {
                mapped_rects.push(None);
                grids.push(0);
                continue;
            }
            let px0 = dev.x0 + (i64::from(cx0) * dw) / lw_i;
            let px1 = dev.x0 + (i64::from(cx1) * dw + lw_i - 1) / lw_i;
            let py0 = dev.y0 + (i64::from(cy0) * dh) / lh_i;
            let py1 = dev.y0 + (i64::from(cy1) * dh + lh_i - 1) / lh_i;

            let rx0 = px0.max(ax0).max(0);
            let rx1 = px1.min(ax1).min(fw_i);
            let ry0 = py0.max(ay0).max(0);
            let ry1 = py1.min(ay1).min(fh_i);
            if rx0 >= rx1 || ry0 >= ry1 {
                mapped_rects.push(None);
                grids.push(0);
                continue;
            }
            let mapped = Rect {
                x: rx0 as u32,
                y: ry0 as u32,
                w: (rx1 - rx0) as u32,
                h: (ry1 - ry0) as u32,
            };
            let s = mapped.w.min(mapped.h);
            let g = if s < 3 {
                1u8
            } else if s < 12 {
                3u8
            } else {
                5u8
            };
            mapped_rects.push(Some(mapped));
            grids.push(g);
            total_points += usize::from(g) * usize::from(g);
        }

        if total_points > MAX_SAMPLE_POINTS {
            let mut order: Vec<(u64, usize)> = mapped_rects
                .iter()
                .enumerate()
                .filter_map(|(i, r)| r.map(|m| (u64::from(m.w) * u64::from(m.h), i)))
                .collect();
            order.sort_unstable();
            for &(_, idx) in &order {
                if total_points <= MAX_SAMPLE_POINTS {
                    break;
                }
                if grids[idx] == 5 {
                    grids[idx] = 3;
                    total_points -= 16;
                }
            }
            for &(_, idx) in &order {
                if total_points <= MAX_SAMPLE_POINTS {
                    break;
                }
                if grids[idx] == 3 {
                    grids[idx] = 1;
                    total_points -= 8;
                }
            }
            if total_points > MAX_SAMPLE_POINTS {
                let mut kept = 0usize;
                for g in &mut grids {
                    if *g > 0 {
                        if kept < MAX_SAMPLE_POINTS {
                            kept += 1;
                        } else {
                            *g = 0;
                        }
                    }
                }
                total_points = kept;
            }
        }

        let mut cells = Vec::with_capacity(visible.len());
        let mut offsets = Vec::with_capacity(total_points);
        for ((cell, mapped), g) in visible.into_iter().zip(mapped_rects).zip(grids) {
            let Some(mapped) = mapped.filter(|_| g > 0) else {
                cells.push(CellPlan {
                    cell_id: cell.id,
                    buffer_rect: empty_rect,
                    start: 0,
                    count: 0,
                });
                continue;
            };
            let start = offsets.len() as u16;
            let g_u32 = u32::from(g);
            let mut min_bx = u32::MAX;
            let mut min_by = u32::MAX;
            let mut max_bx = 0u32;
            let mut max_by = 0u32;
            for iy in 0..g_u32 {
                let ly = mapped.y
                    + ((2 * u64::from(iy) + 1) * u64::from(mapped.h) / (2 * u64::from(g_u32)))
                        as u32;
                for ix in 0..g_u32 {
                    let lx = mapped.x
                        + ((2 * u64::from(ix) + 1) * u64::from(mapped.w) / (2 * u64::from(g_u32)))
                            as u32;
                    let [bx, by] = transform.to_buffer(lx, ly, buf_w, buf_h);
                    let off = (u64::from(by) * u64::from(stride) + u64::from(bx) * 4) as usize;
                    offsets.push(off);
                    min_bx = min_bx.min(bx);
                    min_by = min_by.min(by);
                    max_bx = max_bx.max(bx);
                    max_by = max_by.max(by);
                }
            }
            cells.push(CellPlan {
                cell_id: cell.id,
                buffer_rect: Rect {
                    x: min_bx,
                    y: min_by,
                    w: max_bx - min_bx + 1,
                    h: max_by - min_by + 1,
                },
                start,
                count: g * g,
            });
        }

        Self {
            width: buf_w,
            height: buf_h,
            stride,
            transform,
            cells,
            offsets,
        }
    }

    pub fn total_points(&self) -> usize {
        self.offsets.len()
    }

    pub fn cells(&self) -> &[CellPlan] {
        &self.cells
    }

    pub fn apply(&self, view: &FrameView<'_>, damage: Option<&[Rect]>, out: &mut Vec<(u16, Rgb)>) {
        if view.width() != self.width
            || view.height() != self.height
            || view.stride() != self.stride
            || view.transform() != self.transform
        {
            return;
        }
        let needs_init = out.len() != self.cells.len()
            || out
                .iter()
                .zip(&self.cells)
                .any(|(&(id, _), c)| id != c.cell_id);
        let damage = if needs_init {
            out.clear();
            out.extend(self.cells.iter().map(|c| (c.cell_id, [0; 3])));
            None
        } else {
            damage
        };
        if matches!(damage, Some([])) {
            return;
        }
        let (r_idx, b_idx) = view.format().channels();
        let bytes = view.data();
        for (slot, plan) in out.iter_mut().zip(&self.cells) {
            if plan.count == 0 {
                slot.1 = [0; 3];
                continue;
            }
            if let Some(rects) = damage
                && !rects.iter().any(|d| plan.buffer_rect.intersects(*d))
            {
                continue;
            }
            let start = usize::from(plan.start);
            let end = start + usize::from(plan.count);
            let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
            for &off in &self.offsets[start..end] {
                if let Some(px) = bytes.get(off..off + 4) {
                    r += u32::from(px[r_idx]);
                    g += u32::from(px[1]);
                    b += u32::from(px[b_idx]);
                }
            }
            let n = u32::from(plan.count);
            let half = n / 2;
            slot.1 = [
                ((r + half) / n) as u8,
                ((g + half) / n) as u8,
                ((b + half) / n) as u8,
            ];
        }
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

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn stride(&self) -> u32 {
        self.stride
    }

    pub fn format(&self) -> PixelFormat {
        self.format
    }

    pub fn transform(&self) -> Transform {
        self.transform
    }

    pub fn data(&self) -> &'a [u8] {
        self.data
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
        let [lw, lh] = self.logical_size();
        let Some(r) = rect.intersect(Rect {
            x: 0,
            y: 0,
            w: lw,
            h: lh,
        }) else {
            bail!("Could not read the selected screen region.");
        };
        let cols = r.w.min(32);
        let rows = r.h.min(32);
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

    pub fn downsample_rgb(&self, max_w: u32, max_h: u32, out: &mut Vec<u8>) -> [u32; 2] {
        let [lw, lh] = self.logical_size();
        let [pw, ph] = fit_preview_size(lw, lh, max_w, max_h);
        if pw == 0 || ph == 0 {
            out.clear();
            return [0, 0];
        }
        let bytes = (pw as usize) * (ph as usize) * 3;
        out.clear();
        if out.capacity() < bytes {
            out.reserve(bytes - out.len());
        }
        let (r_idx, b_idx) = self.format.channels();
        let lw_u64 = u64::from(lw);
        let lh_u64 = u64::from(lh);
        let pw_2 = 2 * u64::from(pw);
        let ph_2 = 2 * u64::from(ph);
        let stride = u64::from(self.stride);
        for py in 0..ph {
            let ly = ((2 * u64::from(py) + 1) * lh_u64 / ph_2) as u32;
            for px in 0..pw {
                let lx = ((2 * u64::from(px) + 1) * lw_u64 / pw_2) as u32;
                let [bx, by] = self.transform.to_buffer(lx, ly, self.width, self.height);
                let off = (u64::from(by) * stride + u64::from(bx) * 4) as usize;
                if let Some(p) = self.data.get(off..off + 4) {
                    out.extend_from_slice(&[p[r_idx], p[1], p[b_idx]]);
                } else {
                    out.extend_from_slice(&[0, 0, 0]);
                }
            }
        }
        [pw, ph]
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

    fn test_layout(size: [u16; 2], specs: &[(u16, [u16; 4])]) -> Layout {
        use crate::studio::layout::Cell;
        Layout {
            frames: true,
            rows: 1,
            cols: specs.len().min(255) as u8,
            cells: specs
                .iter()
                .map(|&(id, bounds)| Cell {
                    id,
                    region: 5,
                    key: None,
                    groups: 0,
                    bounds,
                    leds: vec![0],
                })
                .collect(),
            size,
            outline: 0,
            design_size: size[0],
        }
    }

    #[test]
    fn per_cell_plan_maps_quadrants_and_blacks_out_outside_cells() -> Result<()> {
        let (w, h) = (100u32, 100u32);
        let stride = w * 4;
        let mut buf = vec![0u8; (h * stride) as usize];
        for y in 0..h {
            for x in 0..w {
                let rgb = match (x >= 50, y >= 50) {
                    (false, false) => [255, 0, 0],
                    (true, false) => [0, 255, 0],
                    (false, true) => [0, 0, 255],
                    (true, true) => [255, 255, 255],
                };
                let off = (y * stride + x * 4) as usize;
                buf[off..off + 4].copy_from_slice(&encode_pixel(PixelFormat::Bgrx, rgb));
            }
        }
        let view = FrameView::new(&buf, w, h, stride, PixelFormat::Bgrx, Transform::Normal)?;
        let layout = test_layout(
            [1000, 1000],
            &[
                (40, [750, 750, 200, 200]), // bottom-right
                (10, [250, 250, 200, 200]), // top-left
                (20, [750, 250, 200, 200]), // top-right
                (30, [250, 750, 200, 200]), // bottom-left
                (50, [900, 250, 100, 100]), // top-right edge
            ],
        );

        // Full area samples all four quadrants accurately.
        let full = area_rect(Area([0, 0, 100, 100]), w, h)?;
        let plan = SamplePlan::build(
            &layout,
            full,
            DeviceRect::from_rect(full),
            w,
            h,
            stride,
            Transform::Normal,
        );
        let mut grid = Vec::new();
        plan.apply(&view, None, &mut grid);
        assert_eq!(
            grid,
            vec![
                (10, [255, 0, 0]),
                (20, [0, 255, 0]),
                (30, [0, 0, 255]),
                (40, [255, 255, 255]),
                (50, [0, 255, 0]),
            ]
        );

        // Cropped left-half area with device spanning the full screen:
        // left cells sample red/blue, right cells outside Area become black [0, 0, 0].
        let left_half = area_rect(Area([0, 0, 50, 100]), w, h)?;
        let cropped = SamplePlan::build(
            &layout,
            left_half,
            DeviceRect::from_rect(full),
            w,
            h,
            stride,
            Transform::Normal,
        );
        let mut cropped_grid = Vec::new();
        cropped.apply(&view, None, &mut cropped_grid);
        assert_eq!(
            cropped_grid,
            vec![
                (10, [255, 0, 0]),
                (20, [0, 0, 0]),
                (30, [0, 0, 255]),
                (40, [0, 0, 0]),
                (50, [0, 0, 0]),
            ]
        );
        Ok(())
    }

    #[test]
    fn cell_mapping_handles_1px_extremes_and_4096_bounds() -> Result<()> {
        let layout = test_layout(
            [4097, 4097],
            &[
                (1, [0, 0, 1, 1]),
                (2, [4096, 4096, 1, 1]),
                (3, [2048, 2048, 4096, 4096]),
            ],
        );

        for (bw, bh, expected_span_count) in [(1u32, 1u32, 1u8), (3, 3, 9), (5120, 2160, 25)] {
            let stride = bw * 4;
            let min_len = (u64::from(bh - 1) * u64::from(stride) + u64::from(bw) * 4) as usize;
            for tr in [
                Transform::Normal,
                Transform::Rotate90,
                Transform::Rotate180,
                Transform::Rotate270,
            ] {
                let [lw, lh] = tr.logical_size(bw, bh);
                let area = area_rect(Area([0, 0, 100, 100]), lw, lh)?;
                let plan = SamplePlan::build(
                    &layout,
                    area,
                    DeviceRect::from_rect(area),
                    bw,
                    bh,
                    stride,
                    tr,
                );
                assert!(plan.total_points() <= MAX_SAMPLE_POINTS);
                for &off in &plan.offsets {
                    assert!(off + 4 <= min_len, "offset {off} out of bounds {min_len}");
                }
                let c1 = plan.cells().iter().find(|c| c.cell_id == 1).unwrap();
                let c2 = plan.cells().iter().find(|c| c.cell_id == 2).unwrap();
                let c3 = plan.cells().iter().find(|c| c.cell_id == 3).unwrap();
                assert_eq!(c1.count, 1);
                assert_eq!(c2.count, 1);
                assert_eq!(c3.count, expected_span_count);
            }
        }
        Ok(())
    }

    #[test]
    fn sample_budget_never_exceeds_2000_points() -> Result<()> {
        let (bw, bh) = (5120u32, 2160u32);
        let stride = bw * 4;
        let area = area_rect(Area([0, 0, 100, 100]), bw, bh)?;
        let dev = DeviceRect::from_rect(area);

        for model in crate::studio::layout::models() {
            for (_, layout) in crate::studio::layout::variants(model) {
                let plan = SamplePlan::build(layout, area, dev, bw, bh, stride, Transform::Normal);
                assert!(
                    plan.total_points() <= MAX_SAMPLE_POINTS,
                    "model {model:04X} exceeded budget: {}",
                    plan.total_points()
                );
                for c in plan.cells() {
                    assert!(
                        c.count >= 1,
                        "model {model:04X} cell {} had 0 points",
                        c.cell_id
                    );
                }
            }
        }

        // Synthetic 900-cell (30x30) grid layout
        let mut specs = Vec::with_capacity(900);
        for y in 0..30u16 {
            for x in 0..30u16 {
                specs.push((y * 30 + x, [x * 100 + 50, y * 100 + 50, 90, 90]));
            }
        }
        let big = test_layout([3000, 3000], &specs);
        let plan = SamplePlan::build(&big, area, dev, bw, bh, stride, Transform::Normal);
        assert!(plan.total_points() <= MAX_SAMPLE_POINTS);
        assert_eq!(plan.cells().len(), 900);
        assert!(plan.cells().iter().all(|c| c.count >= 1));
        Ok(())
    }

    #[test]
    fn damage_recomputes_only_overlapping_cells() -> Result<()> {
        let (w, h) = (100u32, 100u32);
        let stride = w * 4;
        let mut buf = vec![0u8; (h * stride) as usize];
        let fill = |buf: &mut [u8], rect: Rect, rgb: Rgb| {
            for y in rect.y..rect.y + rect.h {
                for x in rect.x..rect.x + rect.w {
                    let off = (y * stride + x * 4) as usize;
                    buf[off..off + 4].copy_from_slice(&encode_pixel(PixelFormat::Rgbx, rgb));
                }
            }
        };

        fill(&mut buf, Rect { x: 0, y: 0, w, h }, [0, 0, 200]);
        let layout = test_layout(
            [1000, 1000],
            &[
                (1, [200, 200, 200, 200]), // top-left [10..30, 10..30]
                (2, [800, 800, 200, 200]), // bottom-right [70..90, 70..90]
            ],
        );
        let area = area_rect(Area([0, 0, 100, 100]), w, h)?;
        let plan = SamplePlan::build(
            &layout,
            area,
            DeviceRect::from_rect(area),
            w,
            h,
            stride,
            Transform::Normal,
        );
        let mut grid = Vec::new();
        {
            let view = FrameView::new(&buf, w, h, stride, PixelFormat::Rgbx, Transform::Normal)?;
            plan.apply(&view, None, &mut grid);
        }
        assert_eq!(grid, vec![(1, [0, 0, 200]), (2, [0, 0, 200])]);

        // Mutate both top-left and bottom-right to red.
        let top_left = Rect {
            x: 0,
            y: 0,
            w: 40,
            h: 40,
        };
        let bottom_right = Rect {
            x: 60,
            y: 60,
            w: 40,
            h: 40,
        };
        fill(&mut buf, top_left, [220, 0, 0]);
        fill(&mut buf, bottom_right, [220, 0, 0]);

        let view = FrameView::new(&buf, w, h, stride, PixelFormat::Rgbx, Transform::Normal)?;
        // Damage only top-left: cell 1 updates, cell 2 stays blue.
        plan.apply(&view, Some(&[top_left]), &mut grid);
        assert_eq!(grid, vec![(1, [220, 0, 0]), (2, [0, 0, 200])]);

        // Empty damage: zero cells change.
        plan.apply(&view, Some(&[]), &mut grid);
        assert_eq!(grid, vec![(1, [220, 0, 0]), (2, [0, 0, 200])]);

        // Absent damage (None): full recompute updates cell 2 to red.
        plan.apply(&view, None, &mut grid);
        assert_eq!(grid, vec![(1, [220, 0, 0]), (2, [220, 0, 0])]);
        Ok(())
    }

    #[test]
    fn union_mapping_splits_two_side_by_side_devices_into_left_and_right_halves() -> Result<()> {
        let (w, h) = (200u32, 100u32);
        let stride = w * 4;
        let mut buf = vec![0u8; (h * stride) as usize];
        for y in 0..h {
            for x in 0..w {
                let rgb = if x < 100 { [240, 0, 0] } else { [0, 0, 240] };
                let off = (y * stride + x * 4) as usize;
                buf[off..off + 4].copy_from_slice(&encode_pixel(PixelFormat::Rgbx, rgb));
            }
        }
        let view = FrameView::new(&buf, w, h, stride, PixelFormat::Rgbx, Transform::Normal)?;
        let area = Rect { x: 0, y: 0, w, h };

        let left_v = VirtualRect::from_center_extent([-200, 0], [400, 200]);
        let right_v = VirtualRect::from_center_extent([200, 0], [400, 200]);
        let canvas = VirtualRect::union([left_v, right_v]).unwrap();
        let left_slice = CanvasSlice {
            device: left_v,
            canvas,
        };
        let right_slice = CanvasSlice {
            device: right_v,
            canvas,
        };

        assert_eq!(
            left_slice.sub_rect(area),
            Some(Rect {
                x: 0,
                y: 0,
                w: 100,
                h: 100
            })
        );
        assert_eq!(
            right_slice.sub_rect(area),
            Some(Rect {
                x: 100,
                y: 0,
                w: 100,
                h: 100
            })
        );
        assert_eq!(
            view.mean_rect(left_slice.sub_rect(area).unwrap())?,
            [240, 0, 0]
        );
        assert_eq!(
            view.mean_rect(right_slice.sub_rect(area).unwrap())?,
            [0, 0, 240]
        );

        let layout = test_layout(
            [1000, 1000],
            &[(1, [250, 500, 400, 400]), (2, [750, 500, 400, 400])],
        );
        let left_plan = SamplePlan::build(
            &layout,
            area,
            left_slice.device_rect(area),
            w,
            h,
            stride,
            Transform::Normal,
        );
        let right_plan = SamplePlan::build(
            &layout,
            area,
            right_slice.device_rect(area),
            w,
            h,
            stride,
            Transform::Normal,
        );
        let mut left_out = Vec::new();
        let mut right_out = Vec::new();
        left_plan.apply(&view, None, &mut left_out);
        right_plan.apply(&view, None, &mut right_out);
        assert_eq!(left_out, vec![(1, [240, 0, 0]), (2, [240, 0, 0])]);
        assert_eq!(right_out, vec![(1, [0, 0, 240]), (2, [0, 0, 240])]);
        Ok(())
    }

    #[test]
    fn device_fully_outside_canvas_samples_black() -> Result<()> {
        let (w, h) = (100u32, 100u32);
        let stride = w * 4;
        let mut buf = vec![0u8; (h * stride) as usize];
        for px in buf.chunks_exact_mut(4) {
            px.copy_from_slice(&encode_pixel(PixelFormat::Rgbx, [200, 100, 50]));
        }
        let view = FrameView::new(&buf, w, h, stride, PixelFormat::Rgbx, Transform::Normal)?;
        let area = Rect { x: 0, y: 0, w, h };
        let canvas = VirtualRect {
            x0: 0,
            y0: 0,
            x1: 400,
            y1: 400,
        };
        let layout = test_layout(
            [1000, 1000],
            &[(1, [250, 500, 400, 400]), (2, [750, 500, 400, 400])],
        );

        for device in [
            VirtualRect {
                x0: -400,
                y0: 0,
                x1: -100,
                y1: 400,
            },
            VirtualRect {
                x0: 500,
                y0: 0,
                x1: 800,
                y1: 400,
            },
        ] {
            let slice = CanvasSlice { device, canvas };
            assert_eq!(slice.sub_rect(area), None);
            let plan = SamplePlan::build(
                &layout,
                area,
                slice.device_rect(area),
                w,
                h,
                stride,
                Transform::Normal,
            );
            let mut out = Vec::new();
            plan.apply(&view, None, &mut out);
            assert_eq!(out, vec![(1, [0, 0, 0]), (2, [0, 0, 0])]);
        }
        Ok(())
    }

    #[test]
    fn partial_overlap_and_single_device_identity() -> Result<()> {
        let (w, h) = (100u32, 100u32);
        let stride = w * 4;
        let mut buf = vec![0u8; (h * stride) as usize];
        for px in buf.chunks_exact_mut(4) {
            px.copy_from_slice(&encode_pixel(PixelFormat::Rgbx, [50, 180, 90]));
        }
        let view = FrameView::new(&buf, w, h, stride, PixelFormat::Rgbx, Transform::Normal)?;
        let area = Rect { x: 0, y: 0, w, h };
        let canvas = VirtualRect {
            x0: 0,
            y0: 0,
            x1: 400,
            y1: 400,
        };

        let full_slice = CanvasSlice {
            device: canvas,
            canvas,
        };
        assert!(full_slice.is_full());
        assert_eq!(full_slice.device_rect(area), DeviceRect::from_rect(area));
        assert_eq!(full_slice.sub_rect(area), Some(area));

        // Device spans [-200..200], so left half is outside canvas and right half overlaps [0..50].
        let partial = CanvasSlice {
            device: VirtualRect {
                x0: -200,
                y0: 0,
                x1: 200,
                y1: 400,
            },
            canvas,
        };
        assert_eq!(
            partial.sub_rect(area),
            Some(Rect {
                x: 0,
                y: 0,
                w: 50,
                h: 100
            })
        );
        let layout = test_layout(
            [1000, 1000],
            &[(1, [200, 500, 200, 200]), (2, [800, 500, 200, 200])],
        );
        let plan = SamplePlan::build(
            &layout,
            area,
            partial.device_rect(area),
            w,
            h,
            stride,
            Transform::Normal,
        );
        let mut out = Vec::new();
        plan.apply(&view, None, &mut out);
        assert_eq!(out, vec![(1, [0, 0, 0]), (2, [50, 180, 90])]);
        Ok(())
    }

    #[test]
    fn downsample_rgb_preserves_aspect_handles_transforms_and_reuses_buffer() -> Result<()> {
        let mut out = Vec::with_capacity((PREVIEW_MAX_W * PREVIEW_MAX_H * 3) as usize);
        let initial_ptr = out.as_ptr();
        let initial_cap = out.capacity();

        // 5120x2160 ultrawide -> 160x68
        let wide = vec![0u8; 5120 * 2160 * 4];
        let view_wide = FrameView::new(
            &wide,
            5120,
            2160,
            5120 * 4,
            PixelFormat::Bgrx,
            Transform::Normal,
        )?;
        assert_eq!(
            view_wide.downsample_rgb(PREVIEW_MAX_W, PREVIEW_MAX_H, &mut out),
            [160, 68]
        );
        assert_eq!(out.len(), 160 * 68 * 3);
        assert_eq!(out.as_ptr(), initial_ptr);
        assert_eq!(out.capacity(), initial_cap);
        drop(wide);

        // 1080x1920 portrait -> 51x90
        let tall = vec![0u8; 1080 * 1920 * 4];
        let view_tall = FrameView::new(
            &tall,
            1080,
            1920,
            1080 * 4,
            PixelFormat::Rgbx,
            Transform::Normal,
        )?;
        assert_eq!(
            view_tall.downsample_rgb(PREVIEW_MAX_W, PREVIEW_MAX_H, &mut out),
            [51, 90]
        );
        assert_eq!(out.len(), 51 * 90 * 3);
        assert_eq!(out.as_ptr(), initial_ptr);
        assert_eq!(out.capacity(), initial_cap);
        drop(tall);

        // 64x48 smaller than bounds -> kept 1:1, with padded stride and both formats
        for format in [PixelFormat::Bgrx, PixelFormat::Rgbx] {
            let (w, h) = (64u32, 48u32);
            let stride = w * 4 + 16;
            let mut buf = vec![0x55; ((h - 1) * stride + w * 4) as usize];
            for y in 0..h {
                for x in 0..w {
                    let rgb = [(x * 3) as u8, (y * 5) as u8, ((x + y) * 2) as u8];
                    let off = (y * stride + x * 4) as usize;
                    buf[off..off + 4].copy_from_slice(&encode_pixel(format, rgb));
                }
            }
            let view = FrameView::new(&buf, w, h, stride, format, Transform::Normal)?;
            assert_eq!(
                view.downsample_rgb(PREVIEW_MAX_W, PREVIEW_MAX_H, &mut out),
                [64, 48]
            );
            assert_eq!(out.len(), 64 * 48 * 3);
            assert_eq!(out.as_ptr(), initial_ptr);
            assert_eq!(out.capacity(), initial_cap);
            for y in 0..h {
                for x in 0..w {
                    let i = ((y * w + x) * 3) as usize;
                    assert_eq!(
                        &out[i..i + 3],
                        &[(x * 3) as u8, (y * 5) as u8, ((x + y) * 2) as u8]
                    );
                }
            }
        }

        // Rotate90: buffer 4x2 -> logical 2x4, verifying coordinate transform and BGRx decoding
        let (bw, bh) = (4u32, 2u32);
        let stride = bw * 4 + 8;
        let mut rot_buf = vec![0u8; ((bh - 1) * stride + bw * 4) as usize];
        for by in 0..bh {
            for bx in 0..bw {
                let rgb = [10 + bx as u8 * 40, 20 + by as u8 * 80, 200];
                let off = (by * stride + bx * 4) as usize;
                rot_buf[off..off + 4].copy_from_slice(&encode_pixel(PixelFormat::Bgrx, rgb));
            }
        }
        let rot_view = FrameView::new(
            &rot_buf,
            bw,
            bh,
            stride,
            PixelFormat::Bgrx,
            Transform::Rotate90,
        )?;
        assert_eq!(
            rot_view.downsample_rgb(PREVIEW_MAX_W, PREVIEW_MAX_H, &mut out),
            [2, 4]
        );
        for ly in 0..4u32 {
            for lx in 0..2u32 {
                let i = ((ly * 2 + lx) * 3) as usize;
                assert_eq!(
                    Some([out[i], out[i + 1], out[i + 2]]),
                    rot_view.rgb_at(lx, ly)
                );
            }
        }

        // Zero max bounds clear output and return [0, 0]
        assert_eq!(rot_view.downsample_rgb(0, PREVIEW_MAX_H, &mut out), [0, 0]);
        assert!(out.is_empty());
        assert_eq!(rot_view.downsample_rgb(PREVIEW_MAX_W, 0, &mut out), [0, 0]);
        assert!(out.is_empty());
        assert_eq!(out.as_ptr(), initial_ptr);
        assert_eq!(out.capacity(), initial_cap);
        Ok(())
    }

    #[test]
    fn preview_frame_samples_layout_and_mean_across_canvas_slice() {
        assert_eq!(fit_preview_size(5120, 2160, 160, 90), [160, 68]);
        assert_eq!(fit_preview_size(1080, 1920, 160, 90), [51, 90]);
        assert_eq!(fit_preview_size(64, 48, 160, 90), [64, 48]);
        assert_eq!(fit_preview_size(0, 100, 160, 90), [0, 0]);

        let (w, h) = (200u32, 100u32);
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for _y in 0..h {
            for x in 0..w {
                if x < 100 {
                    rgb.extend_from_slice(&[240, 0, 0]);
                } else {
                    rgb.extend_from_slice(&[0, 0, 240]);
                }
            }
        }
        let frame = PreviewFrame {
            width: w,
            height: h,
            rgb,
        };
        let layout = test_layout(
            [1000, 1000],
            &[(1, [250, 500, 400, 400]), (2, [750, 500, 400, 400])],
        );
        let left_v = VirtualRect::from_center_extent([-200, 0], [400, 200]);
        let right_v = VirtualRect::from_center_extent([200, 0], [400, 200]);
        let canvas = VirtualRect::union([left_v, right_v]).unwrap();
        let left_slice = CanvasSlice {
            device: left_v,
            canvas,
        };
        let right_slice = CanvasSlice {
            device: right_v,
            canvas,
        };
        let outside_slice = CanvasSlice {
            device: VirtualRect::from_center_extent([2000, 0], [200, 200]),
            canvas,
        };

        assert_eq!(
            frame.sample_mean(Area::FULL, Some(left_slice)),
            Some([240, 0, 0])
        );
        assert_eq!(
            frame.sample_mean(Area::FULL, Some(right_slice)),
            Some([0, 0, 240])
        );
        assert_eq!(
            frame.sample_mean(Area::FULL, Some(outside_slice)),
            Some([0, 0, 0])
        );
        assert_eq!(frame.sample_mean(Area::FULL, None), Some([120, 0, 120]));

        assert_eq!(
            frame.sample_layout(Area::FULL, &layout, Some(left_slice)),
            vec![(1, [240, 0, 0]), (2, [240, 0, 0])]
        );
        assert_eq!(
            frame.sample_layout(Area::FULL, &layout, Some(right_slice)),
            vec![(1, [0, 0, 240]), (2, [0, 0, 240])]
        );
        assert_eq!(
            frame.sample_layout(Area::FULL, &layout, Some(outside_slice)),
            vec![(1, [0, 0, 0]), (2, [0, 0, 0])]
        );
        assert_eq!(
            frame.sample_layout(Area::FULL, &layout, None),
            vec![(1, [240, 0, 0]), (2, [0, 0, 240])]
        );
    }
}
