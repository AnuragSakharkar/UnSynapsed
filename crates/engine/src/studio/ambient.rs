//! Live Ambient geometry. Only a device's checked layout supplies cell
//! coordinates. The arrangement shifts those boxes, never their LED IDs.
//! The editor stores positions, but cannot save a capture request or colors.
use super::{Output, Rgb, layout::Layout};
use anyhow::{Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

pub const FPS_MIN: u8 = 5;
pub const FPS_MAX: u8 = 30;
pub const FPS_DEFAULT: u8 = 15;

/// Upper bounds. The lighting worker can skip a sample or run more slowly
/// when profile checks and USB transfers need the time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rate(u8);
impl Rate {
    pub fn new(fps: u8) -> Self {
        Self(fps.clamp(FPS_MIN, FPS_MAX))
    }
    pub fn fps(self) -> u32 {
        u32::from(self.0)
    }
    pub(crate) fn interval(self) -> Duration {
        Duration::from_millis(u64::from(1000 / self.fps()))
    }
}
impl Default for Rate {
    fn default() -> Self {
        Self::new(FPS_DEFAULT)
    }
}

/// Shared defaults for the Arrange tool and the live lighting selection.
pub fn origins(
    devices: &BTreeSet<Output>,
    positions: &BTreeMap<Output, [i16; 2]>,
) -> BTreeMap<Output, [i16; 2]> {
    let cols = devices.len().clamp(1, 4);
    let rows = devices.len().div_ceil(cols);
    let axis = |i: usize, n: usize| (((i as f32 + 0.5) / n as f32 - 0.5) * 2000.) as i16;
    devices
        .iter()
        .enumerate()
        .map(|(i, &out)| {
            (
                out,
                positions
                    .get(&out)
                    .copied()
                    .unwrap_or_else(|| [axis(i % cols, cols), axis(i / cols, rows)]),
            )
        })
        .collect()
}

pub(crate) const WIDTH: usize = 40;
pub(crate) const HEIGHT: usize = 24;
pub(crate) const TILES: usize = WIDTH * HEIGHT;

/// One transient downsample of the selected area, shared for one device
/// group. Retain only each LED's output color between lighting ticks.
pub(crate) struct Grid(pub(crate) [Rgb; TILES]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tile([usize; 4]);
impl Tile {
    fn color(self, grid: &Grid) -> Rgb {
        let [left, top, right, bottom] = self.0;
        let mut sum = [0u32; 3];
        let n = ((right - left) * (bottom - top)) as u32;
        for y in top..bottom {
            for pixel in &grid.0[y * WIDTH + left..y * WIDTH + right] {
                for (i, value) in pixel.iter().enumerate() {
                    sum[i] += u32::from(*value);
                }
            }
        }
        sum.map(|v| ((v + n / 2) / n) as u8)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct View {
    origin: [i64; 2],
    size: [i64; 2],
    union: [i64; 2],
}
impl View {
    pub(crate) const WHOLE: Self = Self {
        origin: [0, 0],
        size: [1, 1],
        union: [1, 1],
    };

    pub(crate) fn arrange(
        items: &BTreeMap<Output, ([i16; 2], [u16; 2])>,
    ) -> Result<BTreeMap<Output, Self>> {
        ensure!(
            (1..=512).contains(&items.len()),
            "Invalid Studio device position"
        );
        let span = 2000 / items.len().min(4) as i64;
        let mut views = BTreeMap::new();
        let mut min = [i64::MAX; 2];
        let mut max = [i64::MIN; 2];
        for (&out, &(center, size)) in items {
            ensure!(
                center.iter().all(|n| (-1000..=1000).contains(n)) && !size.contains(&0),
                "Invalid Studio device position"
            );
            // Give every device the same long edge. The known aspect ratio
            // then places the LED rectangles relative to its canvas center.
            let longest = i64::from(size[0].max(size[1]));
            let size = size.map(|n| (i64::from(n) * span / longest).max(1));
            let origin = std::array::from_fn(|k| i64::from(center[k]) - size[k] / 2);
            for k in 0..2 {
                min[k] = min[k].min(origin[k]);
                max[k] = max[k].max(origin[k] + size[k]);
            }
            views.insert(
                out,
                Self {
                    origin,
                    size,
                    union: [0; 2],
                },
            );
        }
        for v in views.values_mut() {
            for k in 0..2 {
                v.origin[k] -= min[k];
                v.union[k] = max[k] - min[k];
            }
        }
        Ok(views)
    }

    /// Clip the LED footprint to the measured layout. A sub-tile light
    /// always gets at least one sample inside its component of the area.
    fn tile(self, size: [u16; 2], bounds: Option<[u16; 4]>) -> Tile {
        let mut rect = [0; 4];
        for (k, limit) in [WIDTH, HEIGHT].into_iter().enumerate() {
            let extent = i64::from(size[k]) * 2;
            let (a, b) = if let Some(cell) = bounds {
                let c = 2 * i64::from(cell[k]);
                let d = i64::from(cell[k + 2]);
                ((c - d).max(0), (c + d).min(extent))
            } else {
                (0, extent)
            };
            let scale = |n| (self.origin[k] * extent + n * self.size[k]) * limit as i64;
            let total = self.union[k] * extent;
            rect[k] = ((scale(a) / total) as usize).min(limit - 1);
            rect[k + 2] = (((scale(b) + total - 1) / total) as usize).clamp(rect[k] + 1, limit);
        }
        Tile(rect)
    }
}

/// Mix the previous output with a new sample. Zero blend uses the sample
/// directly; 100 % keeps the previous colour. A missing previous colour
/// passes the first sample through unchanged.
pub(crate) fn mix(previous: Option<Rgb>, sample: Rgb, blend: u8) -> Rgb {
    let weight = f32::from(blend.min(100)) / 100.;
    match previous {
        Some(prev) if weight > 0. => std::array::from_fn(|i| {
            (f32::from(prev[i]) * weight + f32::from(sample[i]) * (1. - weight)).round() as u8
        }),
        _ => sample,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Projection {
    pub(crate) rate: Rate,
    pub(crate) blend: u8,
    device: Tile,
    device_color: Option<Rgb>,
    cells: BTreeMap<u16, (Tile, Option<Rgb>)>,
}
impl Projection {
    pub(crate) fn new(view: View, layout: &Layout, frames: bool, rate: Rate, blend: u8) -> Self {
        let cells = if frames {
            layout
                .visible()
                .map(|c| (c.id, (view.tile(layout.size, Some(c.bounds)), None)))
                .collect()
        } else {
            BTreeMap::new()
        };
        Self {
            rate,
            blend: blend.min(100),
            device: view.tile(layout.size, None),
            device_color: None,
            cells,
        }
    }

    pub(crate) fn apply(&mut self, grid: &Grid) -> Rgb {
        for (tile, color) in self.cells.values_mut() {
            let sample = tile.color(grid);
            *color = Some(mix(*color, sample, self.blend));
        }
        let sample = self.device.color(grid);
        let blended = mix(self.device_color, sample, self.blend);
        self.device_color = Some(blended);
        blended
    }

    pub(super) fn color(&self, cell: u16) -> Option<Rgb> {
        self.cells.get(&cell).and_then(|p| p.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::layout;

    #[test]
    fn arranged_devices_sample_their_side_of_a_shared_region() -> Result<()> {
        let a = Output::Product(0x26c);
        let b = Output::Product(0x228);
        let map = layout::find(0x26c, 1).unwrap();
        let first = origins(&[a, b].into(), &BTreeMap::new());
        let mut views =
            View::arrange(&[(a, (first[&a], map.size)), (b, (first[&b], map.size))].into())?;
        let grid = Grid(std::array::from_fn(|i| {
            if i % WIDTH < WIDTH / 2 {
                [255, 0, 0]
            } else {
                [0, 0, 255]
            }
        }));
        for (out, color) in [(a, [0, 0, 255]), (b, [255, 0, 0])] {
            let mut p = Projection::new(views.remove(&out).unwrap(), map, true, Rate::new(15), 0);
            assert_eq!(p.apply(&grid), color);
            assert!(map.visible().all(|c| p.color(c.id) == Some(color)));
        }
        let mut single = Projection::new(View::WHOLE, map, true, Rate::new(30), 0);
        assert_eq!(single.apply(&grid), [128, 0, 128]);
        for (key, rgb) in [(4, [255, 0, 0]), (89, [0, 0, 255])] {
            let cell = map.visible().find(|c| c.key == Some(key)).unwrap();
            assert_eq!(single.color(cell.id), Some(rgb));
        }
        Ok(())
    }

    #[test]
    fn moved_devices_use_live_aspect_ratios_and_clipped_small_cells() -> Result<()> {
        let wide = Output::Product(0x226);
        let tall = Output::Product(0x78);
        let moved = [(wide, [0, -500]), (tall, [0, 500])].into();
        let pos = origins(&[wide, tall].into(), &moved);
        assert_eq!(pos, moved);
        let views = View::arrange(
            &[
                (wide, (pos[&wide], [400, 100])),
                (tall, (pos[&tall], [100, 200])),
            ]
            .into(),
        )?;
        // At equal long edges the wide keyboard covers the top 250
        // units. The tall device occupies the bottom 1000 of 1625.
        let keyboard = views[&wide];
        assert_eq!(keyboard.tile([400, 100], None), Tile([0, 0, 40, 4]));
        assert_eq!(views[&tall].tile([100, 200], None), Tile([10, 9, 30, 24]));
        assert_eq!(
            keyboard.tile([400, 100], Some([400, 100, 1, 1])),
            Tile([39, 3, 40, 4])
        );
        assert_eq!(
            keyboard.tile([400, 100], Some([0, 0, 1, 1])),
            Tile([0, 0, 1, 1])
        );
        Ok(())
    }

    #[test]
    fn blend_tracks_smooths_and_clamps_without_touching_the_first_sample() -> Result<()> {
        let map = layout::find(0x26c, 1).unwrap();
        let whole = |left, right| {
            Grid(std::array::from_fn(|i| {
                if i % WIDTH < WIDTH / 2 { left } else { right }
            }))
        };
        let first = whole([255, 0, 0], [0, 0, 255]);
        let second = whole([0, 0, 0], [255, 255, 255]);
        let left = map.visible().find(|c| c.key == Some(4)).unwrap();
        let right = map.visible().find(|c| c.key == Some(89)).unwrap();

        let mut tracking = Projection::new(View::WHOLE, map, true, Rate::new(15), 0);
        assert_eq!(tracking.apply(&first), [128, 0, 128]);
        assert_eq!(tracking.apply(&second), [128, 128, 128]);
        assert_eq!(tracking.color(left.id), Some([0, 0, 0]));
        assert_eq!(tracking.color(right.id), Some([255, 255, 255]));

        let mut frozen = Projection::new(View::WHOLE, map, true, Rate::new(15), 100);
        assert_eq!(frozen.apply(&first), [128, 0, 128]);
        assert_eq!(frozen.apply(&second), [128, 0, 128]);
        assert_eq!(frozen.color(left.id), Some([255, 0, 0]));
        assert_eq!(frozen.color(right.id), Some([0, 0, 255]));

        let mut middle = Projection::new(View::WHOLE, map, true, Rate::new(15), 50);
        assert_eq!(middle.apply(&first), [128, 0, 128]);
        assert_eq!(middle.blend, 50);
        assert_eq!(middle.apply(&second), [128, 64, 128]);
        assert_eq!(middle.color(left.id), Some([128, 0, 0]));
        assert_eq!(middle.color(right.id), Some([128, 128, 255]));

        let mut clamped = Projection::new(View::WHOLE, map, true, Rate::new(15), 250);
        assert_eq!(clamped.blend, 100);
        assert_eq!(clamped.apply(&first), [128, 0, 128]);
        assert_eq!(clamped.apply(&second), [128, 0, 128]);
        Ok(())
    }

    #[test]
    fn malformed_arrangements_are_refused_and_rate_is_bounded() {
        let out = Output::Product(0x78);
        for (center, size) in [
            ([0, 0], [0, 256]),
            ([1001, 0], [80, 80]),
            ([0, -1001], [1, 1]),
        ] {
            assert!(View::arrange(&[(out, (center, size))].into()).is_err());
        }
        assert!(View::arrange(&BTreeMap::new()).is_err());
        assert!(
            View::arrange(
                &(0..513)
                    .map(|n| (Output::Product(n), ([0, 0], [1, 1])))
                    .collect()
            )
            .is_err()
        );
        assert_eq!(
            [5, 15, 30].map(|fps| Rate::new(fps).interval().as_millis()),
            [200, 66, 33]
        );
        assert_eq!(Rate::default().fps(), u32::from(FPS_DEFAULT));
        assert_eq!(Rate::new(0), Rate::new(FPS_MIN));
        assert_eq!(Rate::new(4), Rate::new(5));
        assert_eq!(Rate::new(31), Rate::new(FPS_MAX));
        assert_eq!(Rate::new(u8::MAX), Rate::new(30));
        assert_eq!(Rate::new(0).interval().as_millis(), 200);
        assert_eq!(Rate::new(u8::MAX).interval().as_millis(), 33);
    }
}
