//! Volatile, opt-in screen color sampling. Only the live effect picker can
//! construct an Area. No screen images are saved, sent or returned to the UI.
use crate::{
    screencast::{
        LayoutKey,
        frame::{CanvasSlice, PreviewFrame},
    },
    studio::{Program, Rgb, layout::Layout, quick::Area},
};
use anyhow::{Result, ensure};
use std::{
    collections::BTreeMap,
    sync::{Condvar, LazyLock, Mutex},
    time::{Duration, Instant},
};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod windows;

pub fn available() -> bool {
    if crate::TEST_SUPPORT {
        return crate::screencast::test_available();
    }
    #[cfg(target_os = "linux")]
    {
        if crate::foreground::LINUX_SESSION.wayland {
            crate::screencast::available()
        } else {
            std::env::var("DISPLAY").is_ok_and(|d| d.starts_with(':') || d.starts_with("unix:"))
        }
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        true
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        false
    }
}

#[cfg(target_os = "linux")]
use linux::{cells as sample_layout, color as sample};
#[cfg(target_os = "macos")]
use mac::{cells as sample_layout, color as sample};
#[cfg(windows)]
use windows::{cells as sample_layout, color as sample};

#[cfg(target_os = "linux")]
fn platform_preview_snapshot() -> Result<PreviewFrame> {
    linux::preview_snapshot()
}
#[cfg(target_os = "macos")]
fn platform_preview_snapshot() -> Result<PreviewFrame> {
    mac::preview_snapshot()
}
#[cfg(windows)]
fn platform_preview_snapshot() -> Result<PreviewFrame> {
    windows::preview_snapshot()
}
#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn platform_preview_snapshot() -> Result<PreviewFrame> {
    anyhow::bail!("Ambient screen preview is unavailable on this platform.")
}

fn use_wayland_preview() -> bool {
    #[cfg(target_os = "linux")]
    {
        crate::foreground::LINUX_SESSION.wayland
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

#[derive(Default)]
struct PollPreviewState {
    consumers: usize,
    session_id: u64,
    wanted: bool,
    generation: u64,
    frame: Option<PreviewFrame>,
}

#[derive(Default)]
struct PollPreview {
    state: Mutex<PollPreviewState>,
    wake: Condvar,
}

static POLL_PREVIEW: LazyLock<PollPreview> = LazyLock::new(PollPreview::default);

const PREVIEW_POLL_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Debug)]
pub struct PreviewSession {
    #[cfg(target_os = "linux")]
    wayland: Option<crate::screencast::PreviewHandle>,
    poll: bool,
}

impl PreviewSession {
    pub fn is_alive(&self) -> bool {
        if self.poll {
            return true;
        }
        #[cfg(target_os = "linux")]
        if let Some(handle) = &self.wayland {
            return handle.is_alive();
        }
        false
    }
}

impl Drop for PreviewSession {
    fn drop(&mut self) {
        if self.poll {
            let mut state = POLL_PREVIEW.state.lock().unwrap();
            state.consumers = state.consumers.saturating_sub(1);
            if state.consumers == 0 {
                state.session_id = state.session_id.wrapping_add(1);
                state.wanted = false;
                state.generation = 0;
                state.frame = None;
                POLL_PREVIEW.wake.notify_all();
            }
        }
    }
}

pub fn preview_available() -> bool {
    if use_wayland_preview() {
        crate::screencast::preview_available()
    } else {
        available()
    }
}

pub fn preview_capturing() -> bool {
    if use_wayland_preview() {
        crate::screencast::capturing()
    } else {
        POLL_PREVIEW.state.lock().unwrap().consumers > 0
    }
}

pub fn set_preview_wanted(wanted: bool) {
    if use_wayland_preview() {
        crate::screencast::set_preview_wanted(wanted);
    } else {
        let mut state = POLL_PREVIEW.state.lock().unwrap();
        if state.wanted != wanted {
            state.wanted = wanted;
            if wanted {
                POLL_PREVIEW.wake.notify_all();
            }
        }
    }
}

pub fn take_preview(last_gen: u64) -> Option<(u64, PreviewFrame)> {
    if use_wayland_preview() {
        crate::screencast::take_preview(last_gen)
    } else {
        let state = POLL_PREVIEW.state.lock().unwrap();
        if state.consumers == 0 || state.generation == last_gen {
            return None;
        }
        state.frame.clone().map(|f| (state.generation, f))
    }
}

pub fn open_preview() -> PreviewSession {
    if use_wayland_preview() {
        #[cfg(target_os = "linux")]
        return PreviewSession {
            wayland: Some(crate::screencast::open_preview()),
            poll: false,
        };
    }
    let spawn_id = {
        let mut state = POLL_PREVIEW.state.lock().unwrap();
        state.consumers += 1;
        state.wanted = true;
        if state.consumers == 1 {
            state.session_id = state.session_id.wrapping_add(1).max(1);
            Some(state.session_id)
        } else {
            None
        }
    };
    if let Some(my_id) = spawn_id
        && !crate::TEST_SUPPORT
    {
        let _ = std::thread::Builder::new()
            .name("Ambient preview".into())
            .spawn(move || {
                loop {
                    let wanted = {
                        let state = POLL_PREVIEW.state.lock().unwrap();
                        if state.consumers == 0 || state.session_id != my_id {
                            break;
                        }
                        state.wanted
                    };
                    if wanted && let Ok(frame) = platform_preview_snapshot() {
                        let mut state = POLL_PREVIEW.state.lock().unwrap();
                        if state.consumers == 0 || state.session_id != my_id {
                            break;
                        }
                        state.generation = state.generation.wrapping_add(1).max(1);
                        state.frame = Some(frame);
                    }
                    let state = POLL_PREVIEW.state.lock().unwrap();
                    if state.consumers == 0 || state.session_id != my_id {
                        break;
                    }
                    let _ = POLL_PREVIEW
                        .wake
                        .wait_timeout(state, PREVIEW_POLL_INTERVAL)
                        .unwrap();
                }
            });
    }
    PreviewSession {
        #[cfg(target_os = "linux")]
        wayland: None,
        poll: true,
    }
}

#[cfg(target_os = "linux")]
#[derive(Default)]
enum Capture {
    #[default]
    Idle,
    Sharing(crate::screencast::Subscription),
    Stopped(Option<&'static str>),
}

#[derive(Default)]
pub(crate) struct Ambient {
    sampled: Option<Instant>,
    #[cfg(target_os = "linux")]
    capture: Capture,
    #[cfg(target_os = "linux")]
    last_gen: BTreeMap<(Area, Option<CanvasSlice>), u64>,
}

fn layer_key(
    layer: &crate::studio::Layer,
    canvas_slice: Option<CanvasSlice>,
) -> Option<(Area, Option<CanvasSlice>)> {
    let area = layer.screen_area()?;
    let slice = if layer.target.is_some() {
        None
    } else {
        canvas_slice
    };
    Some((area, slice))
}

impl Ambient {
    /// A controller writes all its ports together. Wait for the first complete
    /// sample instead of sending placeholder colors during the consent dialog.
    pub(crate) fn refresh(
        &mut self,
        p: &mut Program,
        layout: Option<(LayoutKey, &Layout)>,
    ) -> Result<bool> {
        let interval = p.frame_interval();
        let Program::Layers(t) = p else {
            #[cfg(target_os = "linux")]
            self.interrupt();
            return Ok(true);
        };
        #[cfg(target_os = "linux")]
        if !matches!(self.capture, Capture::Idle)
            || (!crate::TEST_SUPPORT && crate::foreground::LINUX_SESSION.wayland)
        {
            return self.wayland(t, interval, layout);
        }
        if crate::TEST_SUPPORT {
            return Ok(true);
        }
        if let Some((_, map)) = layout {
            self.refresh_cells_with(t, interval, |a, s| sample_layout(a, map, s))?;
        } else {
            self.refresh_opt_with(t, interval, sample)?;
        }
        Ok(true)
    }

    fn refresh_cells_with(
        &mut self,
        t: &mut crate::studio::Timeline,
        interval: Duration,
        mut sampler: impl FnMut(Area, Option<CanvasSlice>) -> Result<Vec<(u16, Rgb)>>,
    ) -> Result<()> {
        if self.recent(interval) {
            return Ok(());
        }
        let canvas_slice = t.canvas_slice;
        let mut grids = BTreeMap::new();
        for l in t.layers.iter_mut().filter(|l| l.enabled()) {
            if let Some(key) = layer_key(l, canvas_slice) {
                if let std::collections::btree_map::Entry::Vacant(e) = grids.entry(key) {
                    e.insert(sampler(key.0, key.1)?);
                }
                let sample = &grids[&key];
                let amount = if self.sampled.is_some() {
                    l.screen_blend().unwrap_or(0)
                } else {
                    0
                };
                let next = sample
                    .iter()
                    .map(|&(id, rgb)| {
                        let previous = l
                            .screen_cells
                            .iter()
                            .find(|&&(cell, _)| cell == id)
                            .map(|&(_, color)| color);
                        (id, mix(previous, rgb, amount))
                    })
                    .collect();
                l.screen_cells = next;
            }
        }
        self.sampled = Some(Instant::now());
        Ok(())
    }

    fn refresh_opt_with(
        &mut self,
        t: &mut crate::studio::Timeline,
        interval: Duration,
        mut sampler: impl FnMut(Area, Option<CanvasSlice>) -> Result<Rgb>,
    ) -> Result<()> {
        if self.recent(interval) {
            return Ok(());
        }
        let canvas_slice = t.canvas_slice;
        let mut colors = BTreeMap::new();
        for l in t.layers.iter_mut().filter(|l| l.enabled()) {
            if let Some(key) = layer_key(l, canvas_slice) {
                if let std::collections::btree_map::Entry::Vacant(e) = colors.entry(key) {
                    e.insert(sampler(key.0, key.1)?);
                }
                let sample = colors[&key];
                let amount = if self.sampled.is_some() {
                    l.screen_blend().unwrap_or(0)
                } else {
                    0
                };
                let previous =
                    (amount > 0).then(|| l.stops.values().next().copied().unwrap_or(sample));
                let mixed = mix(previous, sample, amount);
                for value in l.stops.values_mut() {
                    *value = mixed;
                }
            }
        }
        self.sampled = Some(Instant::now());
        Ok(())
    }

    fn recent(&self, interval: Duration) -> bool {
        self.sampled.is_some_and(|s| s.elapsed() < interval)
    }

    #[cfg(target_os = "linux")]
    fn wayland(
        &mut self,
        t: &mut crate::studio::Timeline,
        interval: Duration,
        layout: Option<(LayoutKey, &Layout)>,
    ) -> Result<bool> {
        let canvas_slice = t.canvas_slice;
        let keys: std::collections::BTreeSet<_> = t
            .layers
            .iter()
            .filter(|l| l.enabled())
            .filter_map(|l| layer_key(l, canvas_slice))
            .collect();
        if keys.is_empty() {
            self.interrupt();
            return Ok(true);
        }
        match &mut self.capture {
            Capture::Idle => {
                let user = match layout {
                    Some((key, map)) => {
                        crate::screencast::Subscription::start_layout(keys, key, map)
                    }
                    None => crate::screencast::Subscription::start(keys),
                }
                .map_err(|e| anyhow::anyhow!("Ambient screen capture failed. {e}"))?;
                self.capture = Capture::Sharing(user);
            }
            Capture::Sharing(user) => match layout {
                Some((key, map)) => user.set_layout(keys, key, map),
                None => user.set_areas(keys),
            },
            Capture::Stopped(_) => {
                ensure!(
                    self.sampled.is_some(),
                    "Ambient screen capture failed. The desktop closed the session."
                );
                return Ok(true);
            }
        }
        if self.recent(interval) {
            return Ok(true);
        }
        let Capture::Sharing(user) = &self.capture else {
            unreachable!()
        };
        if layout.is_some() {
            let grids = match user.read_cells(&mut self.last_gen) {
                Ok(Some(grids)) => grids,
                Ok(None) => return Ok(false),
                Err(reason) => {
                    self.capture = Capture::Stopped(Some(reason));
                    ensure!(
                        self.sampled.is_some(),
                        "Ambient screen capture failed. {reason}"
                    );
                    return Ok(true);
                }
            };
            for layer in t.layers.iter_mut().filter(|l| l.enabled()) {
                if let Some(key) = layer_key(layer, canvas_slice)
                    && let Some(Some(cells)) = grids.get(&key)
                {
                    let amount = if self.sampled.is_some() {
                        layer.screen_blend().unwrap_or(0)
                    } else {
                        0
                    };
                    let next = cells
                        .iter()
                        .map(|&(id, rgb)| {
                            let previous = layer
                                .screen_cells
                                .iter()
                                .find(|&&(cell, _)| cell == id)
                                .map(|&(_, color)| color);
                            (id, mix(previous, rgb, amount))
                        })
                        .collect();
                    layer.screen_cells = next;
                }
            }
        } else {
            let colors = match user.read() {
                Ok(Some(colors)) => colors,
                Ok(None) => return Ok(false),
                Err(reason) => {
                    // Once a row has been displayed keep its last measured colors
                    // and other effects live. Another Start Ambient gets a new player.
                    self.capture = Capture::Stopped(Some(reason));
                    ensure!(
                        self.sampled.is_some(),
                        "Ambient screen capture failed. {reason}"
                    );
                    return Ok(true);
                }
            };
            for layer in t.layers.iter_mut().filter(|l| l.enabled()) {
                if let Some(key) = layer_key(layer, canvas_slice) {
                    let sample = colors[&key];
                    let amount = if self.sampled.is_some() {
                        layer.screen_blend().unwrap_or(0)
                    } else {
                        0
                    };
                    let previous = (amount > 0)
                        .then(|| layer.stops.values().next().copied().unwrap_or(sample));
                    let mixed = mix(previous, sample, amount);
                    for value in layer.stops.values_mut() {
                        *value = mixed;
                    }
                }
            }
        }
        self.sampled = Some(Instant::now());
        Ok(true)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn interrupt(&mut self) {
        self.last_gen.clear();
        if matches!(self.capture, Capture::Sharing(_))
            || (matches!(self.capture, Capture::Idle) && crate::foreground::LINUX_SESSION.wayland)
        {
            self.capture = Capture::Stopped(None);
        }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn take_warning(&mut self) -> Option<anyhow::Error> {
        let Capture::Stopped(reason) = &mut self.capture else {
            return None;
        };
        let reason = reason.take()?;
        Some(anyhow::anyhow!("Ambient screen capture failed. {reason}"))
    }
}
fn mean(it: impl Iterator<Item = Rgb>) -> Result<Rgb> {
    let mut sums = [0u64; 3];
    let mut n = 0;
    for pixel in it {
        for (i, v) in pixel.into_iter().enumerate() {
            sums[i] += u64::from(v)
        }
        n += 1;
    }
    ensure!(n > 0, "Could not read the selected screen region.");
    Ok(sums.map(|v| ((v + n / 2) / n) as u8))
}
/// Mix the previous output with a new sample. A zero blend uses the sample at
/// full weight and 100 % keeps the previous output unchanged.
fn mix(previous: Option<Rgb>, sample: Rgb, blend: u8) -> Rgb {
    let weight = f32::from(blend.min(100)) / 100.;
    match previous {
        Some(prev) if weight > 0. => std::array::from_fn(|i| {
            (f32::from(prev[i]) * weight + f32::from(sample[i]) * (1. - weight)).round() as u8
        }),
        _ => sample,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::{Kind, Layer, Output, Timeline};

    #[test]
    fn three_channels_are_averaged_separately() {
        assert!(mean(std::iter::empty()).is_err());
        assert_eq!(
            mean([[10, 20, 30], [20, 40, 50]].into_iter()).unwrap(),
            [15, 30, 40]
        );
    }

    #[test]
    fn ambient_blend_mixes_previous_output_with_new_sample() -> Result<()> {
        let mut timeline = Timeline {
            level: 100,
            length: 4000,
            layers: vec![Layer::new(Kind::Ambient, 4000)],
            ..Default::default()
        };
        timeline.layers[0].motion.blend = 50;
        let mut ambient = Ambient::default();
        let interval = timeline.frame_interval();
        ambient.refresh_opt_with(&mut timeline, interval, |_, _| Ok([100, 200, 0]))?;
        assert_eq!(timeline.layers[0].gradient(0), [100, 200, 0]);
        ambient.sampled = Some(Instant::now() - Duration::from_secs(1));
        ambient.refresh_opt_with(&mut timeline, interval, |_, _| Ok([0, 0, 100]))?;
        assert_eq!(timeline.layers[0].gradient(0), [50, 100, 50]);

        timeline.layers[0].motion.blend = 0;
        ambient.sampled = Some(Instant::now() - Duration::from_secs(1));
        ambient.refresh_opt_with(&mut timeline, interval, |_, _| Ok([7, 8, 9]))?;
        assert_eq!(timeline.layers[0].gradient(0), [7, 8, 9]);

        timeline.layers[0].motion.blend = 100;
        ambient.sampled = Some(Instant::now() - Duration::from_secs(1));
        ambient.refresh_opt_with(&mut timeline, interval, |_, _| Ok([250, 250, 250]))?;
        assert_eq!(timeline.layers[0].gradient(0), [7, 8, 9]);
        Ok(())
    }

    #[test]
    fn ambient_blend_smooths_per_cell_samples_after_the_first_sample() -> Result<()> {
        let mut timeline = Timeline {
            level: 100,
            length: 4000,
            layers: vec![Layer::new(Kind::Ambient, 4000)],
            ..Default::default()
        };
        timeline.layers[0].motion.blend = 100;
        let mut ambient = Ambient::default();
        let interval = timeline.frame_interval();
        ambient.refresh_cells_with(&mut timeline, interval, |_, _| {
            Ok(vec![(1, [10, 20, 30]), (2, [40, 50, 60])])
        })?;
        assert_eq!(
            timeline.layers[0].screen_cells,
            vec![(1, [10, 20, 30]), (2, [40, 50, 60])]
        );
        ambient.sampled = Some(Instant::now() - Duration::from_secs(1));
        ambient.refresh_cells_with(&mut timeline, interval, |_, _| {
            Ok(vec![(1, [200, 200, 200]), (2, [0, 0, 0])])
        })?;
        assert_eq!(
            timeline.layers[0].screen_cells,
            vec![(1, [10, 20, 30]), (2, [40, 50, 60])]
        );
        timeline.layers[0].motion.blend = 50;
        ambient.sampled = Some(Instant::now() - Duration::from_secs(1));
        ambient.refresh_cells_with(&mut timeline, interval, |_, _| {
            Ok(vec![(1, [200, 200, 200]), (2, [0, 0, 0])])
        })?;
        assert_eq!(
            timeline.layers[0].screen_cells,
            vec![(1, [105, 110, 115]), (2, [20, 25, 30])]
        );
        Ok(())
    }

    #[test]
    fn targeted_ambient_layer_uses_full_area_while_all_devices_layer_uses_canvas_slice()
    -> Result<()> {
        use crate::screencast::frame::VirtualRect;

        let slice = CanvasSlice {
            device: VirtualRect::from_center_extent([-500, 0], [400, 200]),
            canvas: VirtualRect::from_center_extent([0, 0], [1400, 200]),
        };
        let mut targeted = Layer::new(Kind::Ambient, 4000);
        targeted.target = Some(Output::Product(0x026B));
        let all_devices = Layer::new(Kind::Ambient, 4000);

        let mut timeline = Timeline {
            level: 100,
            length: 4000,
            layers: vec![targeted, all_devices],
            canvas_slice: Some(slice),
            ..Default::default()
        };

        let mut seen_opt = Vec::new();
        let mut ambient = Ambient::default();
        let interval = timeline.frame_interval();
        ambient.refresh_opt_with(&mut timeline, interval, |area, s| {
            seen_opt.push((area, s));
            Ok(if s.is_some() {
                [10, 20, 30]
            } else {
                [200, 100, 50]
            })
        })?;
        assert!(seen_opt.contains(&(Area::FULL, None)));
        assert!(seen_opt.contains(&(Area::FULL, Some(slice))));
        assert_eq!(timeline.layers[0].gradient(0), [200, 100, 50]);
        assert_eq!(timeline.layers[1].gradient(0), [10, 20, 30]);

        ambient.sampled = None;
        let mut seen_cells = Vec::new();
        ambient.refresh_cells_with(&mut timeline, interval, |area, s| {
            seen_cells.push((area, s));
            Ok(vec![(1, if s.is_some() { [1, 2, 3] } else { [9, 8, 7] })])
        })?;
        assert!(seen_cells.contains(&(Area::FULL, None)));
        assert!(seen_cells.contains(&(Area::FULL, Some(slice))));
        assert_eq!(timeline.layers[0].screen_cells, vec![(1, [9, 8, 7])]);
        assert_eq!(timeline.layers[1].screen_cells, vec![(1, [1, 2, 3])]);
        Ok(())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod wayland_tests {
    use super::*;
    use crate::{
        catalog::{
            Value,
            scenes::{Bank, Panel, Player, tests::fixture},
        },
        screencast::Simulated,
        studio::{Output, quick::Live},
    };

    fn playing() -> Result<(Panel, Player, Simulated)> {
        let (_, panel, mut player) = fixture()?;
        let Program::Layers(t) = &mut player.program else {
            unreachable!()
        };
        let area = Area([0, 0, 100, 100]);
        t.layers[0].quick = Some(Live {
            screen: Some(area),
            ..Default::default()
        });
        let (user, worker) = Simulated::start((area, None));
        player.ambient.capture = Capture::Sharing(user);
        Ok((panel, player, worker))
    }

    #[test]
    fn pending_and_denied_capture_do_not_write_placeholder_colors() -> Result<()> {
        let (panel, mut player, mut worker) = playing()?;
        let region = panel.zones[&26];
        let before = region.read(&mut player.link)?;
        player.frame()?;
        assert_eq!(region.read(&mut player.link)?, before);
        worker.fail("Desktop permission denied or cancelled.");
        let error = player.frame().unwrap_err();
        assert_eq!(
            error.to_string(),
            "Ambient screen capture failed. Desktop permission denied or cancelled."
        );
        assert_eq!(region.read(&mut player.link)?, before);
        assert!(worker.stopped());
        Ok(())
    }

    #[test]
    fn pending_stop_and_lost_permission_never_overwrite_external_changes() -> Result<()> {
        for pending in [true, false] {
            let (panel, mut player, mut worker) = playing()?;
            let region = panel.zones[&26];
            if !pending {
                worker.frame([25, 40, 50]);
            }
            player.frame()?;
            let level = region.read(&mut player.link)?.level;
            let changed = Value::Brightness(230);
            region
                .level()
                .write_at(&mut player.link, 0, level, changed)?;
            if pending {
                player.scale = 0;
            } else {
                player.ambient.sampled = Some(Instant::now() - Duration::from_secs(1));
                worker.fail("The desktop closed the session.");
            }
            assert_eq!(player.frame().is_err(), pending);
            assert!(worker.stopped());
            assert_eq!(region.read(&mut player.link)?.level, changed);
        }
        Ok(())
    }

    #[test]
    fn lost_permission_freezes_only_screen_colors_reports_once_and_never_reopens() -> Result<()> {
        let (panel, mut player, mut worker) = playing()?;
        let target = Output::Product(panel.pid);
        let Program::Layers(t) = &mut player.program else {
            unreachable!()
        };
        let mut unrelated = t.layers[0].clone();
        unrelated.quick = None;
        unrelated.mask = [28].into();
        let saved = unrelated.stops.clone();
        t.layers.push(unrelated);

        worker.frame([12, 34, 56]);
        player.frame()?;
        let Program::Layers(t) = &player.program else {
            unreachable!()
        };
        assert!(t.layers[0].stops.values().all(|&c| c == [12, 34, 56]));
        assert_eq!(t.layers[1].stops, saved);
        player.ambient.sampled = Some(Instant::now() - Duration::from_secs(1));
        worker.fail("The desktop closed the session.");
        let mut bank = Bank::default();
        bank.0.insert(target, player);
        assert_eq!(
            bank.tick().unwrap_err().to_string(),
            "Ambient screen capture failed. The desktop closed the session."
        );
        assert!(worker.stopped());
        worker.frame([220, 220, 220]);
        bank.tick()?;
        let Program::Layers(t) = &bank.0[&target].program else {
            unreachable!()
        };
        assert!(t.layers[0].stops.values().all(|&c| c == [12, 34, 56]));
        assert_eq!(t.layers[1].stops, saved);
        assert!(matches!(
            bank.0[&target].ambient.capture,
            Capture::Stopped(None)
        ));
        Ok(())
    }

    #[test]
    fn stop_disable_removal_and_hidden_layers_release_pending_user() -> Result<()> {
        for action in ["stop", "disable", "unplug", "hidden"] {
            let (panel, player, mut worker) = playing()?;
            let mut bank = Bank::default();
            let target = Output::Product(panel.pid);
            bank.0.insert(target, player);
            bank.stop(Some(22), Some(target), None)?;
            assert!(!worker.stopped());
            match action {
                "stop" => bank.stop(Some(7), Some(target), None)?,
                "disable" => bank.relinquish(),
                "unplug" => bank.retain(&[]),
                _ => {
                    let player = bank.0.get_mut(&target).unwrap();
                    let Program::Layers(t) = &mut player.program else {
                        unreachable!()
                    };
                    t.layers[0].visible = false;
                    let interval = t.frame_interval();
                    assert!(player.ambient.wayland(t, interval, None)?);
                }
            }
            assert!(worker.stopped(), "{action}");
        }
        Ok(())
    }

    #[test]
    fn darkening_the_player_ends_capture_until_a_new_explicit_start() -> Result<()> {
        let (_, mut player, mut worker) = playing()?;
        worker.frame([1, 2, 3]);
        player.frame()?;
        player.scale = 0;
        player.frame()?;
        assert!(worker.stopped());
        player.scale = 100;
        player.frame()?;
        assert!(matches!(player.ambient.capture, Capture::Stopped(None)));
        Ok(())
    }
}
