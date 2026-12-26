//! Layered lighting. The editor, game links and live effects all sample the
//! same timeline. No HID requests or configuration I/O occur in this module.
mod layers;
mod motion;
mod reactive;
pub use reactive::{Press, REACTIVE_DURATIONS};
pub mod quick;
use motion::Motion;
pub mod exchange;
pub mod layout;
use crate::model::{Light, Target};
use anyhow::{Result, ensure};
pub use layers::Folder;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub type Rgb = [u8; 3];
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Blend {
    #[default]
    Normal,
    Add,
    Multiply,
    Screen,
    Lighten,
    Darken,
}
impl Blend {
    pub const ALL: [Self; 6] = [
        Self::Normal,
        Self::Add,
        Self::Multiply,
        Self::Screen,
        Self::Lighten,
        Self::Darken,
    ];
    fn composite(self, a: Rgb, b: Rgb, opacity: u8) -> Rgb {
        let c = std::array::from_fn(|i| {
            let (x, y) = (a[i] as u16, b[i] as u16);
            (match self {
                Self::Normal => y,
                Self::Add => (x + y).min(255),
                Self::Multiply => (x * y + 127) / 255,
                Self::Screen => 255 - ((255 - x) * (255 - y) + 127) / 255,
                Self::Lighten => x.max(y),
                Self::Darken => x.min(y),
            }) as u8
        });
        lerp(a, c, opacity as f32 / 100.)
    }
}
fn lerp(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| {
        (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t.clamp(0., 1.)).round() as u8
    })
}
pub(crate) fn rainbow(phase: f32) -> Rgb {
    const HUES: [Rgb; 7] = [
        [255, 0, 0],
        [255, 255, 0],
        [0, 255, 0],
        [0, 255, 255],
        [0, 0, 255],
        [255, 0, 255],
        [255, 0, 0],
    ];
    let t = phase.rem_euclid(1.) * 6.;
    let i = (t as usize).min(5);
    lerp(HUES[i], HUES[i + 1], t.fract())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    Gradient,
    Static,
    Breathing,
    Spectrum,
    Wave,
    Wheel,
    Ambient,
    Reactive,
    Ripple,
    Starlight,
    Fire,
    Tidal,
    Battery,
    Audio,
}
impl Kind {
    pub const ALL: [Self; 14] = [
        Self::Gradient,
        Self::Static,
        Self::Breathing,
        Self::Spectrum,
        Self::Wave,
        Self::Wheel,
        Self::Ambient,
        Self::Reactive,
        Self::Ripple,
        Self::Starlight,
        Self::Fire,
        Self::Tidal,
        Self::Battery,
        Self::Audio,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Gradient => "Gradient",
            Self::Static => "Static",
            Self::Breathing => "Breathing",
            Self::Spectrum => "Spectrum Cycling",
            Self::Wave => "Wave",
            Self::Wheel => "Wheel",
            Self::Ambient => "Ambient Awareness",
            Self::Reactive => "Reactive",
            Self::Ripple => "Ripple",
            Self::Starlight => "Starlight",
            Self::Fire => "Fire",
            Self::Tidal => "Tidal",
            Self::Battery => "Battery Level",
            Self::Audio => "Audio Meter",
        }
    }
    /// Built-in names stored by earlier versions, still treated as unnamed.
    pub fn legacy_label(self) -> Option<&'static str> {
        match self {
            Self::Ambient => Some("Ambient"),
            Self::Spectrum => Some("Spectrum"),
            _ => None,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layer {
    pub name: String,
    pub kind: Kind,
    /// Temporary device effects are constructed by an explicit gesture, never deserialized.
    #[serde(skip)]
    pub quick: Option<quick::Live>,
    /// Runtime per-cell screen samples sorted by `cell.id`. Never serialized.
    #[serde(skip)]
    pub screen_cells: Vec<(u16, Rgb)>,
    pub visible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<Folder>,
    pub opacity: u8,
    pub blend: Blend,
    /// Empty applies to all zones of the selected device(s).
    pub mask: BTreeSet<u8>,
    // Two products can have the same numeric zone with different meanings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Output>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixels: Option<layout::Selection>,
    #[serde(default)]
    pub angle: u16,
    #[serde(default, skip_serializing_if = "Motion::plain")]
    pub motion: Motion,
    pub start: u32,
    pub end: u32,
    pub reverse: bool,
    /// Locally normalized to 0..1000, so trimming a layer keeps its stops.
    pub stops: BTreeMap<u16, Rgb>,
}
impl Layer {
    pub fn new(kind: Kind, end: u32) -> Self {
        Self {
            name: kind.label().into(),
            kind,
            quick: None,
            screen_cells: Vec::new(),
            visible: true,
            folder: None,
            target: None,
            pixels: None,
            angle: 0,
            motion: if kind == Kind::Reactive {
                Motion {
                    period: Some(1500),
                    ..Default::default()
                }
            } else {
                Motion::default()
            },
            opacity: 100,
            blend: Blend::Normal,
            mask: Default::default(),
            start: 0,
            end,
            reverse: false,
            stops: if kind == Kind::Reactive {
                BTreeMap::from([(0, [0, 255, 0]), (1000, [0, 255, 0])])
            } else if kind == Kind::Ambient {
                BTreeMap::from([(0, [0; 3]), (1000, [0; 3])])
            } else if kind == Kind::Fire {
                BTreeMap::from([
                    (0, [215, 32, 0]),
                    (500, [255, 170, 8]),
                    (1000, [215, 32, 0]),
                ])
            } else {
                BTreeMap::from([
                    (0, [68, 240, 30]),
                    (500, [0, 150, 255]),
                    (1000, [68, 240, 30]),
                ])
            },
        }
    }
    pub fn enabled(&self) -> bool {
        self.visible && self.folder.as_ref().is_none_or(|f| f.visible)
    }
    pub fn contains(&self, zone: u8) -> bool {
        self.enabled() && (self.mask.is_empty() || self.mask.contains(&zone))
    }
    pub fn screen_area(&self) -> Option<quick::Area> {
        self.quick
            .and_then(|q| q.screen)
            .or_else(|| (self.kind == Kind::Ambient).then_some(self.motion.screen))
    }
    pub fn screen_fps(&self) -> Option<u8> {
        self.quick
            .filter(|q| q.screen.is_some())
            .map(|q| q.fps)
            .or_else(|| (self.kind == Kind::Ambient).then_some(self.motion.fps))
    }
    pub fn screen_blend(&self) -> Option<u8> {
        (self.kind == Kind::Ambient || self.quick.is_some_and(|q| q.screen.is_some()))
            .then_some(self.motion.blend)
    }
    pub fn screen_pixel(&self, cell_id: u16) -> Rgb {
        if self.screen_cells.is_empty() {
            return self.gradient(0);
        }
        self.screen_cells
            .binary_search_by_key(&cell_id, |&(id, _)| id)
            .map_or([0; 3], |ix| self.screen_cells[ix].1)
    }
    pub fn gradient(&self, t: u16) -> Rgb {
        let (&x, &a) = self.stops.range(..=t).next_back().unwrap_or((&0, &[0; 3]));
        let Some((&y, &b)) = self.stops.range(t..).next() else {
            return a;
        };
        if x == y {
            return a;
        }
        lerp(a, b, (t - x) as f32 / (y - x) as f32)
    }
    pub fn sample(&self, phase: f32, index: usize, battery: Option<u8>, peak: f32) -> Result<Rgb> {
        let p = if self.reverse { 1. - phase } else { phase };
        let t = (p * 1000.).round() as u16;
        let wave = p * std::f32::consts::TAU;
        let g = if self.quick.is_some_and(|q| q.random) {
            rainbow(phase + index as f32 * 0.011)
        } else {
            self.gradient(t)
        };
        let mut light = Light {
            rgb: self.gradient(0),
            alt: self.gradient(500),
            ..Default::default()
        };
        let result = match self.kind {
            // The timeline strip shows the configured color. Actual playback
            // requires a key press or the device's own Reactive effect.
            Kind::Static | Kind::Reactive | Kind::Ambient => self.gradient(0),
            Kind::Gradient => g,
            Kind::Breathing => lerp([0; 3], g, 0.5 - 0.5 * wave.cos()),
            Kind::Spectrum => self.spectrum(p),
            Kind::Wheel | Kind::Wave => self.spectrum(p - self.spread(index as f32 / 4.)),
            Kind::Fire => {
                let t = p * std::f32::consts::TAU / 1.35;
                let flicker =
                    0.5 + 0.26 * (t * 11.).sin() + 0.18 * (t * 19.).sin() + 0.13 * (t * 7.).cos();
                lerp(self.gradient(0), self.gradient(500), flicker.clamp(0., 1.))
            }
            Kind::Audio if self.motion.palette => {
                self.gradient((self.audio_level(peak) * 1000.).round() as u16)
            }
            Kind::Ripple => lerp(
                [0; 3],
                g,
                (wave - index as f32 * 1.15).cos().max(0.).powi(3),
            ),
            Kind::Starlight => {
                let seed = index as f32 * 3.35;
                let pulse = ((wave * 3. + seed).sin() * (wave * 7. + seed * 2.).cos())
                    .abs()
                    .powi(6);
                let pulse = (pulse * f32::from(self.motion.density)).min(1.);
                lerp([0; 3], g, pulse)
            }
            k => {
                light.effect = match k {
                    Kind::Battery => 7,
                    Kind::Tidal => 9,
                    Kind::Audio => 10,
                    _ => unreachable!(),
                };
                crate::live_effects::color(
                    light,
                    p * std::f32::consts::TAU / 1.35,
                    battery,
                    self.audio_level(peak),
                )?
            }
        };
        Ok(result)
    }
}

pub const EXTENT_MIN: u16 = 50;
pub const EXTENT_MAX: u16 = 2000;
pub const DEFAULT_EXTENT_LONG_EDGE: u16 = 400;

pub fn extent_from_size(size: [u16; 2]) -> [u16; 2] {
    let [w, h] = size;
    let long = w.max(h);
    if long == 0 {
        return [DEFAULT_EXTENT_LONG_EDGE; 2];
    }
    let scale = |v: u16| -> u16 {
        ((u32::from(v) * u32::from(DEFAULT_EXTENT_LONG_EDGE) + u32::from(long) / 2)
            / u32::from(long)) as u16
    };
    [
        scale(w).clamp(EXTENT_MIN, EXTENT_MAX),
        scale(h).clamp(EXTENT_MIN, EXTENT_MAX),
    ]
}

pub fn default_positions(ids: &BTreeSet<Output>) -> BTreeMap<Output, [i16; 2]> {
    let n = ids.len();
    if n == 0 {
        return BTreeMap::new();
    }
    let cols = n.min(4);
    let rows = n.div_ceil(cols);
    let axis = |i: usize, count: usize| (((i as f32 + 0.5) / count as f32 - 0.5) * 2000.) as i16;
    ids.iter()
        .enumerate()
        .map(|(rank, &id)| (id, [axis(rank % cols, cols), axis(rank / cols, rows)]))
        .collect()
}

pub fn default_extent(output: Output) -> [u16; 2] {
    let model = match output {
        Output::Mouse => crate::model::WIRED,
        Output::Dock => crate::model::DOCK,
        Output::Product(id) => id,
    };
    layout::variants(model)
        .next()
        .map_or([DEFAULT_EXTENT_LONG_EDGE; 2], |(_, m)| {
            extent_from_size(m.size)
        })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timeline {
    pub length: u32,
    pub level: u8,
    /// Visually topmost layer first. Compositing starts at the bottom.
    pub layers: Vec<Layer>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub positions: BTreeMap<Output, [i16; 2]>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extents: BTreeMap<Output, [u16; 2]>,
    /// Runtime virtual-canvas slice populated by `select_output`. Never serialized.
    #[serde(skip)]
    pub canvas_slice: Option<crate::screencast::frame::CanvasSlice>,
}
impl Default for Timeline {
    fn default() -> Self {
        Self {
            length: 4000,
            level: 35,
            layers: vec![Layer::new(Kind::Gradient, 4000)],
            positions: BTreeMap::new(),
            extents: BTreeMap::new(),
            canvas_slice: None,
        }
    }
}
impl Timeline {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (100..=300000).contains(&self.length)
                && self.level <= 100
                && (1..=32).contains(&self.layers.len()),
            "Choose a duration of 0.1 to 300 seconds and 1 to 32 layers."
        );
        ensure!(
            self.layers.iter().any(Layer::enabled),
            "Enable at least one layer."
        );
        ensure!(
            self.positions.len() <= 512
                && self
                    .positions
                    .values()
                    .flatten()
                    .all(|x| (-1000..=1000).contains(x)),
            "Invalid Studio device position"
        );
        ensure!(
            self.extents.len() <= 512
                && self
                    .extents
                    .values()
                    .flatten()
                    .all(|x| (EXTENT_MIN..=EXTENT_MAX).contains(x)),
            "Invalid Studio device size"
        );
        layers::check(&self.layers)?;
        layout::validate(&self.layers)?;
        for l in &self.layers {
            l.motion.validate(l.kind)?;
            ensure!(l.angle < 360, "Choose a lighting angle below 360 degrees.");
            ensure!(
                l.start < l.end && l.end <= self.length && l.opacity <= 100 && l.name.len() <= 256,
                "Check the timing, opacity and name of each layer."
            );
            ensure!(
                (2..=64).contains(&l.stops.len())
                    && l.stops.contains_key(&0)
                    && l.stops.last_key_value().map(|p| *p.0) == Some(1000),
                "Invalid color stops"
            );
        }
        Ok(())
    }
    pub fn arranged_rect(&self, target: Output) -> crate::screencast::frame::VirtualRect {
        let pos = self.positions.get(&target).copied().unwrap_or([0, 0]);
        let ext = self
            .extents
            .get(&target)
            .copied()
            .unwrap_or_else(|| default_extent(target));
        crate::screencast::frame::VirtualRect::from_center_extent(pos, ext)
    }
    pub fn virtual_canvas(&self) -> Option<crate::screencast::frame::VirtualRect> {
        let outputs: BTreeSet<Output> = self
            .positions
            .keys()
            .chain(self.extents.keys())
            .copied()
            .collect();
        crate::screencast::frame::VirtualRect::union(
            outputs.into_iter().map(|o| self.arranged_rect(o)),
        )
    }
    pub fn canvas_slice_for(
        &self,
        target: Output,
    ) -> Option<crate::screencast::frame::CanvasSlice> {
        let outputs: BTreeSet<Output> = self
            .positions
            .keys()
            .chain(self.extents.keys())
            .copied()
            .collect();
        if outputs.len() <= 1 || !outputs.contains(&target) {
            return None;
        }
        let canvas = crate::screencast::frame::VirtualRect::union(
            outputs.into_iter().map(|o| self.arranged_rect(o)),
        )?;
        Some(crate::screencast::frame::CanvasSlice {
            device: self.arranged_rect(target),
            canvas,
        })
    }
    fn select_output(&mut self, target: Output) {
        self.canvas_slice = self.canvas_slice_for(target);
        self.layers.retain(|l| l.target.is_none_or(|t| t == target));
        self.positions.retain(|&t, _| t == target);
        self.extents.retain(|&t, _| t == target);
    }
    pub fn selected(&self, target: Output) -> std::borrow::Cow<'_, Self> {
        if self
            .layers
            .iter()
            .all(|l| l.target.is_none_or(|t| t == target))
            && self.positions.keys().all(|&t| t == target)
            && self.extents.keys().all(|&t| t == target)
        {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut selected = self.clone();
        selected.select_output(target);
        std::borrow::Cow::Owned(selected)
    }
    fn phase(&self, l: &Layer, phase: f32) -> f32 {
        let Some(&[x, y]) = self.positions.values().next() else {
            return phase;
        };
        if !matches!(l.kind, Kind::Wave | Kind::Tidal | Kind::Ripple | Kind::Fire) {
            return phase;
        }
        let (s, c) = (l.angle as f32).to_radians().sin_cos();
        let offset = if l.kind == Kind::Ripple {
            (x as f32).hypot(y as f32)
        } else {
            x as f32 * c + y as f32 * s
        };
        (phase - offset / 1250.).rem_euclid(1.)
    }
    /// Use only on a timeline filtered to one output.
    pub fn matrix_layout(&self) -> Option<u8> {
        self.layers
            .iter()
            .filter(|l| l.enabled())
            .find_map(|l| l.pixels.as_ref().map(|p| p.layout))
    }
    pub fn screen(&self) -> bool {
        self.layers
            .iter()
            .any(|l| l.enabled() && l.screen_area().is_some())
    }
    pub fn frame_interval(&self) -> std::time::Duration {
        self.layers
            .iter()
            .filter(|l| l.enabled())
            .filter_map(Layer::screen_fps)
            .map(|fps| {
                let fps = fps.clamp(quick::FPS_MIN, quick::FPS_MAX);
                std::time::Duration::from_millis(1000 / u64::from(fps))
            })
            .min()
            .unwrap_or(crate::live_effects::FRAME)
    }
    /// Identical compositing for the editor and device. The normal zone
    /// layers form the backdrop for layers painted onto individual keys.
    pub fn pixel(
        &self,
        ms: u32,
        zone: u8,
        layout: &layout::Layout,
        cell: &layout::Cell,
        peak: f32,
    ) -> Result<Rgb> {
        self.pixel_with_press(ms, zone, layout, cell, peak, None)
    }
    pub fn pixel_with_press(
        &self,
        ms: u32,
        zone: u8,
        layout: &layout::Layout,
        cell: &layout::Cell,
        peak: f32,
        press: Option<Press>,
    ) -> Result<Rgb> {
        let now = ms % self.length.max(1);
        let [x, y, _, _] = cell.bounds;

        let mut rgb = [0; 3];
        for l in self.layers.iter().rev() {
            if !l.contains(zone)
                || !(l.start..l.end).contains(&now)
                || l.pixels
                    .as_ref()
                    .is_some_and(|s| !s.cells.contains(&cell.id))
            {
                continue;
            }
            if l.kind == Kind::Reactive {
                if let Some(press) = press {
                    rgb = l.react(rgb, press, now, self.length);
                }
                continue;
            }
            let Some(elapsed) = l.progress(now) else {
                continue;
            };
            let next = if l.screen_area().is_some() {
                l.screen_pixel(cell.id)
            } else {
                let phase = self.phase(l, elapsed);
                let p = if l.reverse { 1. - phase } else { phase };
                let [cx, cy] = l.motion.center;
                let x = (x as f32 - layout.size[0] as f32 * cx as f32 / 1000.) / 4096.;
                let y = (y as f32 - layout.size[1] as f32 * cy as f32 / 1000.) / 4096.;
                match l.kind {
                    Kind::Wheel => l.spectrum(p - y.atan2(x) / std::f32::consts::TAU),
                    Kind::Wave | Kind::Tidal => {
                        let (s, c) = (l.angle as f32).to_radians().sin_cos();
                        let offset = (p - l.spread(x * c + y * s)).rem_euclid(1.);
                        if l.kind == Kind::Wave {
                            l.spectrum(offset)
                        } else {
                            lerp(
                                l.gradient(0),
                                l.gradient(500),
                                0.5 - 0.5 * (offset * std::f32::consts::TAU).cos(),
                            )
                        }
                    }
                    Kind::Ripple => lerp(
                        [0; 3],
                        l.gradient((p * 1000.).round() as u16),
                        ((p - 1.7 * l.spread(x.hypot(y))) * std::f32::consts::TAU)
                            .cos()
                            .max(0.)
                            .powi(3),
                    ),
                    Kind::Audio => {
                        if l.audio_level(peak)
                            < 1. - cell.bounds[1] as f32 / layout.size[1].max(1) as f32
                        {
                            [0; 3]
                        } else {
                            l.sample(phase, 0, None, peak)?
                        }
                    }
                    Kind::Fire => {
                        let (s, c) = (l.angle as f32).to_radians().sin_cos();
                        l.sample(
                            (phase + (x * c + y * s) * 1.7 + (y * c - x * s) * 0.4).rem_euclid(1.),
                            0,
                            None,
                            peak,
                        )?
                    }
                    _ => l.sample(phase, cell.id as usize, None, peak)?,
                }
            };
            rgb = l.blend.composite(rgb, next, l.opacity);
        }
        Ok(rgb)
    }
    pub fn uses(&self, id: u8) -> bool {
        self.layers.iter().any(|l| l.contains(id))
    }
    pub fn sample(
        &self,
        ms: u32,
        id: u8,
        index: usize,
        battery: Option<u8>,
        peak: f32,
    ) -> Result<Rgb> {
        let now = ms % self.length.max(1);
        let mut rgb = [0; 3];
        for l in self.layers.iter().rev() {
            if l.kind == Kind::Reactive
                || l.pixels.is_some()
                || !l.contains(id)
                || !(l.start..l.end).contains(&now)
            {
                continue;
            }
            let Some(elapsed) = l.progress(now) else {
                continue;
            };
            let phase = self.phase(l, elapsed);
            rgb = l
                .blend
                .composite(rgb, l.sample(phase, index, battery, peak)?, l.opacity);
        }
        Ok(rgb)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Program {
    Preset(Light),
    Layers(Timeline),
    /// Exact live profile fields. Unlike a Studio preset, a profile can
    /// address only a subset of zones or omit brightness altogether.
    Catalog(crate::catalog::scenes::ProfileLighting),
    Zones(BTreeMap<u8, Light>),
}
impl Program {
    pub fn for_output(&self, target: Output) -> std::borrow::Cow<'_, Self> {
        if let Self::Layers(t) = self
            && let std::borrow::Cow::Owned(selected) = t.selected(target)
        {
            return std::borrow::Cow::Owned(Self::Layers(selected));
        }
        std::borrow::Cow::Borrowed(self)
    }
    pub fn audio(&self) -> bool {
        match self {
            // Profile lighting never opens a loopback or screen capture.
            Self::Catalog(_) | Self::Zones(_) => false,
            Self::Preset(l) => l.effect == 10,
            Self::Layers(t) => t
                .layers
                .iter()
                .any(|l| l.enabled() && l.kind == Kind::Audio),
        }
    }
    pub fn screen(&self) -> bool {
        matches!(self, Self::Layers(t) if t.screen())
    }
    pub fn frame_interval(&self) -> std::time::Duration {
        match self {
            Self::Layers(t) => t.frame_interval(),
            _ => crate::live_effects::FRAME,
        }
    }
    pub fn supports(&self, dock: bool) -> bool {
        match self {
            Self::Catalog(_) => false,
            Self::Zones(zones) => {
                !zones.is_empty()
                    && zones.iter().all(|(&id, light)| {
                        (id == crate::model::DOCK_ZONE) == dock
                            && light.effect != 10
                            && Light::available(light.effect, dock)
                            && light.level <= 100
                            && (1..=3).contains(&light.speed)
                    })
            }
            Self::Preset(l) => {
                Light::available(l.effect, dock) && l.level <= 100 && (1..=3).contains(&l.speed)
            }
            Self::Layers(t) => {
                t.validate().is_ok()
                    && (!self.audio() || crate::meter::AVAILABLE)
                    && (!self.screen() || crate::catalog::scenes::ambient_available())
                    && (!t.reactive() || (!dock && t.native_reactive().is_some()))
            }
        }
    }
}
// Stable model keys survive a change of cable or receiver. A playback
// request also carries the exact current connection for revalidation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub enum Output {
    Mouse,
    Dock,
    Product(u16),
}
impl From<Output> for String {
    fn from(t: Output) -> Self {
        match t {
            Output::Mouse => "Mouse".into(),
            Output::Dock => "Dock".into(),
            Output::Product(id) => format!("Product-{id:04X}"),
        }
    }
}
impl TryFrom<String> for Output {
    type Error = &'static str;
    fn try_from(name: String) -> Result<Self, Self::Error> {
        match name.as_str() {
            "Mouse" => Ok(Self::Mouse),
            "Dock" => Ok(Self::Dock),
            s => s
                .strip_prefix("Product-")
                .filter(|s| s.len() == 4)
                .and_then(|s| u16::from_str_radix(s, 16).ok())
                .filter(|id| *id > 0)
                .map(Self::Product)
                .ok_or("Unknown lighting destination"),
        }
    }
}
impl Output {
    pub fn model(id: u16) -> Self {
        match id {
            crate::model::WIRED => Self::Mouse,
            crate::model::DOCK => Self::Dock,
            id => Self::Product(id),
        }
    }
    pub fn dedicated(self) -> Option<Target> {
        match self {
            Self::Mouse => Some(Target::Mouse),
            Self::Dock => Some(Target::Dock),
            Self::Product(_) => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Mouse => "Mouse",
            Self::Dock => "Dock",
            Self::Product(model) => crate::catalog::PRODUCTS
                .get(&model)
                .filter(|p| p.model == model)
                .map_or("Disconnected device", |p| p.name),
        }
    }
}
#[derive(Clone, Debug)]
pub struct Group {
    pub pid: u16,
    pub slot: u8,
    pub token: u64,
    pub targets: BTreeMap<Output, Program>,
    pub replacing: BTreeMap<Output, u64>,
    pub panels: BTreeMap<u16, crate::catalog::scenes::Panel>,
    pub start: std::time::Instant,
}
impl Group {
    pub fn route(&mut self) -> Result<()> {
        let group_outputs: BTreeSet<Output> = self.targets.keys().copied().collect();
        let default_pos = (group_outputs.len() > 1).then(|| default_positions(&group_outputs));
        let default_canvas = default_pos.as_ref().and_then(|pos| {
            crate::screencast::frame::VirtualRect::union(pos.iter().map(|(&id, &xy)| {
                crate::screencast::frame::VirtualRect::from_center_extent(xy, default_extent(id))
            }))
        });
        for (&target, p) in &mut self.targets {
            if let Program::Layers(t) = p {
                let unarranged = t.positions.is_empty() && t.extents.is_empty();
                t.select_output(target);
                if t.canvas_slice.is_none()
                    && unarranged
                    && t.screen()
                    && let Some(pos) = default_pos.as_ref().and_then(|m| m.get(&target).copied())
                    && let Some(canvas) = default_canvas
                {
                    t.canvas_slice = Some(crate::screencast::frame::CanvasSlice {
                        device: crate::screencast::frame::VirtualRect::from_center_extent(
                            pos,
                            default_extent(target),
                        ),
                        canvas,
                    });
                }
                t.validate()?;
            }
        }
        Ok(())
    }
    pub fn dedicated(&self) -> Option<Request> {
        let targets: BTreeMap<_, _> = self
            .targets
            .iter()
            .filter_map(|(o, program)| Some((o.dedicated()?, program.clone())))
            .collect();
        (!targets.is_empty()).then(|| Request {
            pid: self.pid,
            slot: self.slot,
            token: self.token,
            start: self.start,
            targets,
            replacing: self
                .replacing
                .iter()
                .filter_map(|(o, id)| Some((o.dedicated()?, *id)))
                .collect(),
        })
    }
}
#[derive(Clone, Debug)]
pub struct Request {
    pub pid: u16,
    pub slot: u8,
    pub token: u64,
    pub targets: BTreeMap<Target, Program>,
    pub replacing: BTreeMap<Target, u64>,
    // Shared start for synchronized mouse and receiver effects.
    pub start: std::time::Instant,
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layer_routes_distinguish_equal_zone_ids_without_mutating_the_source() {
        let mut t = Timeline::default();
        let outputs = [Output::Product(1), Output::Product(2)];
        t.layers.clear();
        for (output, color) in outputs.into_iter().zip([[5, 6, 7], [1, 2, 3]]) {
            let mut l = Layer::new(Kind::Static, t.length);
            l.target = Some(output);
            l.mask.insert(4);
            l.stops.insert(0, color);
            t.layers.push(l);
        }
        let round: Timeline = serde_json::from_slice(&serde_json::to_vec(&t).unwrap()).unwrap();
        assert_eq!(round, t);
        assert_eq!(
            round
                .selected(outputs[0])
                .sample(0, 4, 0, None, 0.)
                .unwrap(),
            [5, 6, 7]
        );
        assert_eq!(
            round
                .selected(outputs[1])
                .sample(0, 4, 0, None, 0.)
                .unwrap(),
            [1, 2, 3]
        );
        assert!(round.selected(Output::Mouse).validate().is_err());
        assert_eq!(round.layers.len(), 2);
    }
    #[test]
    fn top_layer_mask_blend_window_and_wrap_agree() {
        let mut t = Timeline::default();
        let mut layer = Layer::new(Kind::Static, 3000);
        layer.mask.insert(4);
        layer.start = 1000;
        layer.stops.insert(0, [255, 0, 0]);
        layer.opacity = 50;
        t.layers.insert(0, layer);
        t.validate().unwrap();
        let at = |ms, id| t.sample(ms, id, 0, None, 0.).unwrap();
        assert_eq!(at(2000, 4), [128, 75, 128]);
        assert_eq!(at(2000, 1), [0, 150, 255]);
        assert_eq!(at(0, 1), at(4000, 1));
        assert_eq!(at(3000, 4), at(3000, 1));
        assert_eq!(at(1000, 4), at(5000, 4));
        assert_ne!(at(1000, 4), at(1000, 1));
    }
    #[test]
    fn malformed_timelines_fail_before_playback() {
        let mut t = Timeline {
            length: 0,
            ..Timeline::default()
        };
        assert!(t.validate().is_err());
        t.length = 5000;
        t.layers[0].stops.insert(1001, [0; 3]);
        assert!(t.validate().is_err());
    }

    #[test]
    fn screen_layer_composites_per_cell_with_blend_and_opacity() -> Result<()> {
        let mut screen = Layer::new(Kind::Static, 4000);
        screen.quick = Some(quick::Live {
            screen: Some(quick::Area([0, 0, 100, 100])),
            ..Default::default()
        });
        screen.screen_cells = vec![(10, [200, 0, 0]), (500, [0, 200, 0])];
        screen.opacity = 50;
        screen.blend = Blend::Add;

        let mut base = Layer::new(Kind::Static, 4000);
        base.stops = BTreeMap::from([(0, [0, 0, 100]), (1000, [0, 0, 100])]);

        let timeline = Timeline {
            length: 4000,
            level: 100,
            layers: vec![screen, base],
            ..Default::default()
        };
        let cell = |id| layout::Cell {
            id,
            region: 5,
            key: None,
            groups: 0,
            bounds: [100, 100, 100, 100],
            leds: vec![0],
        };
        let map = layout::Layout {
            frames: true,
            rows: 1,
            cols: 3,
            cells: vec![cell(10), cell(500), cell(999)],
            size: [1000, 1000],
            outline: 0,
            design_size: 1000,
        };
        assert_eq!(
            timeline.pixel_with_press(0, 5, &map, &map.cells[0], 0., None)?,
            [100, 0, 100]
        );
        assert_eq!(
            timeline.pixel_with_press(0, 5, &map, &map.cells[1], 0., None)?,
            [0, 100, 100]
        );
        assert_eq!(
            timeline.pixel_with_press(0, 5, &map, &map.cells[2], 0., None)?,
            [0, 0, 100]
        );
        Ok(())
    }

    #[test]
    fn extents_serde_default_and_validation_bounds() -> Result<()> {
        let mut legacy = Timeline::default();
        legacy.positions.insert(Output::Mouse, [-200, 0]);
        legacy.positions.insert(Output::Dock, [200, 0]);
        let json = serde_json::to_string(&legacy)?;
        assert!(!json.contains("\"extents\""));
        assert!(!json.contains("canvas_slice"));
        let round: Timeline = serde_json::from_str(&json)?;
        assert_eq!(round, legacy);
        assert!(round.extents.is_empty());
        assert_eq!(round.canvas_slice, None);
        round.validate()?;
        assert!(!serde_json::to_string(&round)?.contains("\"extents\""));

        let mut ok = Timeline::default();
        ok.extents.insert(Output::Mouse, [EXTENT_MIN, EXTENT_MAX]);
        ok.validate()?;

        for bad in [[EXTENT_MIN - 1, 200], [200, EXTENT_MAX + 1]] {
            let mut t = Timeline::default();
            t.extents.insert(Output::Mouse, bad);
            let err = t.validate().unwrap_err();
            assert!(
                err.to_string().contains("Invalid Studio device size"),
                "{err:#}"
            );
        }

        let mut too_many = Timeline::default();
        for id in 1..=513u16 {
            too_many.extents.insert(Output::Product(id), [400, 400]);
        }
        let err = too_many.validate().unwrap_err();
        assert!(
            err.to_string().contains("Invalid Studio device size"),
            "{err:#}"
        );
        Ok(())
    }

    #[test]
    fn default_extent_derives_from_layout_aspect_at_shared_scale() {
        assert_eq!(extent_from_size([4096, 1536]), [400, 150]);
        assert_eq!(extent_from_size([2048, 4096]), [200, 400]);
        assert_eq!(extent_from_size([4096, 128]), [400, 50]);
        assert_eq!(extent_from_size([0, 0]), [400, 400]);
        for size in [[4096, 1536], [2048, 4096], [4096, 128], [0, 0], [100, 100]] {
            let [w, h] = extent_from_size(size);
            assert!((EXTENT_MIN..=EXTENT_MAX).contains(&w));
            assert!((EXTENT_MIN..=EXTENT_MAX).contains(&h));
        }
        // Layout-less product gets default square extent.
        assert_eq!(default_extent(Output::Product(0xFFFE)), [400, 400]);
    }

    #[test]
    fn select_output_preserves_canvas_slice_and_keeps_legacy_wave_unchanged() -> Result<()> {
        let mut t = Timeline::default();
        t.layers[0].kind = Kind::Wave;
        let left = Output::Product(0x026B);
        let right = Output::Product(0x026C);
        t.positions.insert(left, [-200, 0]);
        t.positions.insert(right, [200, 0]);
        t.extents.insert(left, [400, 200]);
        t.extents.insert(right, [400, 200]);

        let expected_canvas = t.virtual_canvas().unwrap();
        let mut group = Group {
            pid: 0,
            slot: 0,
            token: 1,
            targets: BTreeMap::from([
                (left, Program::Layers(t.clone())),
                (right, Program::Layers(t.clone())),
            ]),
            replacing: BTreeMap::new(),
            panels: BTreeMap::new(),
            start: std::time::Instant::now(),
        };
        group.route()?;

        let Program::Layers(left_t) = &group.targets[&left] else {
            unreachable!()
        };
        let Program::Layers(right_t) = &group.targets[&right] else {
            unreachable!()
        };
        assert_eq!(
            left_t.canvas_slice,
            Some(crate::screencast::frame::CanvasSlice {
                device: crate::screencast::frame::VirtualRect::from_center_extent(
                    [-200, 0],
                    [400, 200],
                ),
                canvas: expected_canvas,
            })
        );
        assert_eq!(
            right_t.canvas_slice,
            Some(crate::screencast::frame::CanvasSlice {
                device: crate::screencast::frame::VirtualRect::from_center_extent(
                    [200, 0],
                    [400, 200],
                ),
                canvas: expected_canvas,
            })
        );
        assert_eq!(left_t.positions.len(), 1);
        assert_eq!(left_t.extents.len(), 1);
        assert_eq!(right_t.positions.len(), 1);
        assert_eq!(right_t.extents.len(), 1);

        // Legacy timeline without extents keeps identical Wave sample() output.
        let mut legacy = Timeline::default();
        legacy.layers[0].kind = Kind::Wave;
        legacy.positions.insert(left, [-200, 0]);
        legacy.positions.insert(right, [200, 0]);
        assert_eq!(
            legacy.selected(left).sample(750, 1, 0, None, 0.)?,
            left_t.sample(750, 1, 0, None, 0.)?
        );
        assert_eq!(
            legacy.selected(right).sample(750, 1, 0, None, 0.)?,
            right_t.sample(750, 1, 0, None, 0.)?
        );

        // Single-device timeline has canvas_slice == None.
        let mut single = Timeline::default();
        single.positions.insert(left, [100, 0]);
        single.extents.insert(left, [400, 200]);
        assert_eq!(single.canvas_slice_for(left), None);
        assert_eq!(single.selected(left).canvas_slice, None);
        // Unarranged target also gets canvas_slice == None.
        assert_eq!(t.canvas_slice_for(Output::Mouse), None);
        Ok(())
    }

    #[test]
    fn ambient_kind_serde_validation_and_frame_interval() -> Result<()> {
        assert_eq!(Kind::ALL[6], Kind::Ambient);
        assert_eq!(Kind::Ambient.label(), "Ambient Awareness");
        assert_eq!(Kind::Spectrum.label(), "Spectrum Cycling");
        let mut legacy = Layer::new(Kind::Ambient, 4000);
        legacy.name = "Ambient".into();
        legacy.change(Kind::Static);
        assert_eq!(legacy.name, "Static");

        let mut t = Timeline {
            layers: vec![Layer::new(Kind::Ambient, 4000)],
            ..Default::default()
        };
        t.validate()?;
        assert!(t.screen());
        assert_eq!(t.frame_interval(), std::time::Duration::from_millis(66));
        assert_eq!(t.layers[0].screen_area(), Some(quick::Area::FULL));
        assert_eq!(t.layers[0].screen_fps(), Some(quick::DEFAULT_FPS));
        assert_eq!(t.layers[0].screen_blend(), Some(0));

        // Default full-screen 15 fps omits "motion" in JSON.
        let default_json = serde_json::to_string(&t)?;
        assert!(!default_json.contains("\"motion\""));
        assert!(!default_json.contains("\"screen\""));
        assert!(!default_json.contains("\"fps\""));
        let round: Timeline = serde_json::from_str(&default_json)?;
        assert_eq!(round, t);

        // Custom region, fps and blend persist cleanly.
        t.layers[0].motion.screen = quick::Area([10, 20, 80, 90]);
        t.layers[0].motion.fps = 25;
        t.layers[0].motion.blend = 40;
        t.validate()?;
        assert_eq!(t.frame_interval(), std::time::Duration::from_millis(40));
        let custom_json = serde_json::to_string(&t)?;
        assert!(custom_json.contains("\"screen\""));
        assert!(custom_json.contains("\"fps\""));
        assert!(custom_json.contains("\"blend\":40"));
        let round_custom: Timeline = serde_json::from_str(&custom_json)?;
        assert_eq!(round_custom, t);
        assert_eq!(
            round_custom.layers[0].screen_area(),
            Some(quick::Area([10, 20, 80, 90]))
        );
        assert_eq!(round_custom.layers[0].screen_fps(), Some(25));
        assert_eq!(round_custom.layers[0].screen_blend(), Some(40));

        // Invalid region fails with expected message.
        for bad_area in [
            quick::Area([50, 0, 50, 100]),
            quick::Area([80, 10, 20, 90]),
            quick::Area([0, 0, 101, 100]),
        ] {
            let mut bad = t.clone();
            bad.layers[0].motion.screen = bad_area;
            let err = bad.validate().unwrap_err().to_string();
            assert!(
                err.contains("Choose a screen region with a positive width and height."),
                "{err}"
            );
        }

        // Invalid fps fails with expected message.
        for bad_fps in [4u8, 31] {
            let mut bad = t.clone();
            bad.layers[0].motion.fps = bad_fps;
            let err = bad.validate().unwrap_err().to_string();
            assert!(err.contains("Invalid lighting frame rate"), "{err}");
        }

        // Invalid blend fails with the motion range message.
        for bad_blend in [101u8, 255] {
            let mut bad = t.clone();
            bad.layers[0].motion.blend = bad_blend;
            let err = bad.validate().unwrap_err().to_string();
            assert!(
                err.contains("Check the effect speed, timing, width, gain and center point."),
                "{err}"
            );
        }
        Ok(())
    }

    #[test]
    fn group_route_assigns_default_grid_canvas_slice_for_unarranged_ambient() -> Result<()> {
        let left = Output::Mouse;
        let right = Output::Product(0x026B);

        let ambient = Timeline {
            layers: vec![Layer::new(Kind::Ambient, 4000)],
            ..Default::default()
        };
        let mut group = Group {
            pid: 0,
            slot: 0,
            token: 1,
            targets: BTreeMap::from([
                (left, Program::Layers(ambient.clone())),
                (right, Program::Layers(ambient)),
            ]),
            replacing: BTreeMap::new(),
            panels: BTreeMap::new(),
            start: std::time::Instant::now(),
        };
        group.route()?;

        let expected_pos = default_positions(&BTreeSet::from([left, right]));
        assert_eq!(expected_pos[&left], [-500, 0]);
        assert_eq!(expected_pos[&right], [500, 0]);

        let Program::Layers(left_t) = &group.targets[&left] else {
            unreachable!()
        };
        let Program::Layers(right_t) = &group.targets[&right] else {
            unreachable!()
        };
        assert!(left_t.positions.is_empty());
        assert!(right_t.positions.is_empty());
        let left_slice = left_t.canvas_slice.expect("left default-grid canvas slice");
        let right_slice = right_t
            .canvas_slice
            .expect("right default-grid canvas slice");
        assert_eq!(left_slice.canvas, right_slice.canvas);
        assert!(left_slice.device.x1 <= right_slice.device.x0);

        // Non-Ambient Wave timeline stays unmutated with canvas_slice == None.
        let mut wave = Timeline::default();
        wave.layers[0].kind = Kind::Wave;
        let mut wave_group = Group {
            pid: 0,
            slot: 0,
            token: 2,
            targets: BTreeMap::from([
                (left, Program::Layers(wave.clone())),
                (right, Program::Layers(wave)),
            ]),
            replacing: BTreeMap::new(),
            panels: BTreeMap::new(),
            start: std::time::Instant::now(),
        };
        wave_group.route()?;
        let Program::Layers(wl) = &wave_group.targets[&left] else {
            unreachable!()
        };
        let Program::Layers(wr) = &wave_group.targets[&right] else {
            unreachable!()
        };
        assert_eq!(wl.canvas_slice, None);
        assert_eq!(wr.canvas_slice, None);
        assert!(wl.positions.is_empty());
        assert!(wr.positions.is_empty());
        Ok(())
    }
}
