//! One nonpersistent Wayland ScreenCast session shared by live Ambient players.
//! Players own the session; a preview user attaches to it but never keeps it
//! open once the last player drops. A worker holds its own sample table and
//! cancellation receiver, so an old worker can never update a new session.
mod desktop;
pub(crate) mod frame;
mod pipewire;
mod portal;

use crate::studio::{Rgb, ambient::Grid, quick::Area};
use anyhow::{Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

const CLOSED: &str = "The desktop closed the session.";
const REGION: &str = "Could not read the selected screen region.";
const PORTAL: &str = "This desktop needs the ScreenCast portal";
const PIPEWIRE: &str = "Wayland Ambient requires PipeWire 0.3.50 or later.";
const DESKTOP: &str = "Wayland Ambient needs an unlocked, active desktop session with logind.";
const FRAME_TIMEOUT: Duration = Duration::from_secs(10);

type Outcome<T> = Result<T, &'static str>;
type Colors = BTreeMap<Area, Rgb>;

#[derive(Default)]
struct Region {
    users: usize,
    color: Option<Rgb>,
    need_color: bool,
    spatial: usize,
    grid: Option<Arc<Grid>>,
    grid_gen: u64,
    grid_rect: Option<frame::Rect>,
    damage: frame::PendingDamage,
    need_grid: bool,
    preview_users: usize,
    preview: Option<(u64, Arc<frame::PreviewFrame>)>,
    preview_gen: u64,
    need_preview: bool,
}

impl Region {
    fn request(&mut self, spatial: bool) {
        if spatial {
            self.need_grid = true;
        } else {
            self.need_color = true;
        }
    }

    fn discard_unused(&mut self) {
        if self.users == self.spatial {
            self.color = None;
            self.need_color = false;
        }
        if self.spatial == 0 {
            self.grid = None;
            self.grid_rect = None;
            self.damage.clear();
            self.need_grid = false;
        }
        if self.preview_users == 0 {
            self.preview = None;
            self.need_preview = false;
        }
    }
}

struct Samples {
    areas: BTreeMap<Area, Region>,
    requested: bool,
    received: bool,
    last_poll: Instant,
    failure: Option<&'static str>,
}

type Shared = Arc<Mutex<Samples>>;

impl Samples {
    fn new() -> Self {
        Self {
            areas: BTreeMap::new(),
            requested: true,
            received: false,
            last_poll: Instant::now(),
            failure: None,
        }
    }

    fn fail(&mut self, reason: &'static str) {
        self.failure.get_or_insert(reason);
        self.areas.clear();
        self.requested = false;
    }

    fn unregister(&mut self, area: &Area, spatial: bool) {
        if let Some(region) = self.areas.get_mut(area) {
            region.users -= 1;
            if spatial {
                region.spatial -= 1;
            }
            region.discard_unused();
            if region.users == 0 && region.preview_users == 0 {
                self.areas.remove(area);
            }
        }
    }

    fn unregister_preview(&mut self, area: &Area) {
        if let Some(region) = self.areas.get_mut(area) {
            region.preview_users = region.preview_users.saturating_sub(1);
            region.discard_unused();
            if region.users == 0 && region.preview_users == 0 {
                self.areas.remove(area);
            }
        }
    }

    fn sample(&mut self, view: &frame::FrameView<'_>, damage: &frame::Damage) -> Result<()> {
        if !self.requested || self.failure.is_some() {
            return Ok(());
        }
        // Every region remembers damage until its own grid consumes it, so a
        // slower consumer never misses a change that arrived between polls.
        for region in self.areas.values_mut() {
            region.damage.accumulate(damage);
        }
        let [w, h] = view.logical_size();
        for (&area, region) in &mut self.areas {
            // A faster output must not read another region more often,
            // or refresh the LED grid for a slower output on the same area.
            if !region.need_color && !region.need_grid && !region.need_preview {
                continue;
            }
            let rect = frame::area_rect(area, w, h)?;
            if region.need_preview && region.preview_users > 0 {
                let frame = view.preview(rect, frame::PREVIEW_MAX_W, frame::PREVIEW_MAX_H)?;
                region.preview_gen = region.preview_gen.wrapping_add(1).max(1);
                region.preview = Some((region.preview_gen, Arc::new(frame)));
            }
            if region.need_color && region.users > region.spatial {
                region.color = Some(view.mean_rect(rect)?);
            }
            if region.need_grid && region.spatial > 0 {
                refresh_grid(region, view, rect)?;
            }
            region.need_color = false;
            region.need_grid = false;
            region.need_preview = false;
        }
        self.received = true;
        self.requested = false;
        Ok(())
    }
}

/// Refresh a region's tile grid using the damage accumulated since the last
/// grid was produced. No damage keeps the cached grid and its generation;
/// partial damage resamples only the intersecting tiles; full damage, a first
/// sample or a changed area rectangle resamples every tile.
fn refresh_grid(region: &mut Region, view: &frame::FrameView<'_>, rect: frame::Rect) -> Result<()> {
    let full = region.grid.is_none() || region.grid_rect != Some(rect) || region.damage.is_full();
    if full {
        region.grid = Some(Arc::new(view.grid(rect)?));
        region.grid_rect = Some(rect);
        region.grid_gen = region.grid_gen.wrapping_add(1).max(1);
        region.damage.clear();
        return Ok(());
    }
    if region.damage.rects().is_empty() {
        return Ok(());
    }
    let cached = region.grid.as_ref().expect("checked above");
    let mut grid = Grid(cached.0);
    if view.update_grid(rect, Some(region.damage.rects()), &mut grid)? {
        region.grid = Some(Arc::new(grid));
        region.grid_gen = region.grid_gen.wrapping_add(1).max(1);
    }
    region.damage.clear();
    Ok(())
}

/// Player handles own the session. Preview handles attach to it but never
/// keep it open once the last player has gone.
struct Owners {
    players: usize,
    previews: usize,
    stop: Option<oneshot::Sender<()>>,
}

struct Session {
    samples: Shared,
    owners: Mutex<Owners>,
}

impl Session {
    fn new(samples: Shared, stop: oneshot::Sender<()>) -> Self {
        Self {
            samples,
            owners: Mutex::new(Owners {
                players: 0,
                previews: 0,
                stop: Some(stop),
            }),
        }
    }

    fn closed(&self) -> bool {
        let owners = self.owners.lock().unwrap();
        match owners.stop.as_ref() {
            Some(stop) => stop.is_closed(),
            None => true,
        }
    }

    fn attach(&self, preview: bool) {
        let mut owners = self.owners.lock().unwrap();
        if preview {
            owners.previews += 1;
        } else {
            owners.players += 1;
        }
    }

    fn release(&self, preview: bool) {
        let stop = {
            let mut owners = self.owners.lock().unwrap();
            if preview {
                owners.previews = owners.previews.saturating_sub(1);
            } else {
                owners.players = owners.players.saturating_sub(1);
            }
            let close = if preview {
                owners.players == 0 && owners.previews == 0
            } else {
                owners.players == 0
            };
            if close { owners.stop.take() } else { None }
        };
        // Dropping the sender wakes the worker outside the lock.
        drop(stop);
    }
}

static CURRENT: Mutex<Weak<Session>> = Mutex::new(Weak::new());

pub(crate) struct Subscription {
    session: Arc<Session>,
    areas: BTreeSet<Area>,
    changed: Instant,
    spatial: bool,
    preview: bool,
    last_preview_gen: u64,
    last_grid_gen: u64,
}

impl Subscription {
    pub(crate) fn start(areas: BTreeSet<Area>) -> Result<Self> {
        ensure!(
            !crate::TEST_SUPPORT && crate::foreground::LINUX_SESSION.wayland,
            "{PORTAL}"
        );
        Self::subscribe(&CURRENT, areas, start_worker)
    }

    /// Register a preview user for `area` on the process-wide session. A
    /// preview can open a session on its own, but never keeps a player session
    /// open: when the last player drops, the session closes as before.
    pub(crate) fn preview(area: Area) -> Result<Self> {
        ensure!(
            !crate::TEST_SUPPORT && crate::foreground::LINUX_SESSION.wayland,
            "{PORTAL}"
        );
        Self::subscribe_preview(&CURRENT, area, start_worker)
    }

    fn subscribe(
        current: &Mutex<Weak<Session>>,
        areas: BTreeSet<Area>,
        start: impl FnOnce(Shared, oneshot::Receiver<()>) -> Result<()>,
    ) -> Result<Self> {
        ensure!(!areas.is_empty(), "{REGION}");
        let mut current = current.lock().unwrap();
        let existing = current.upgrade().filter(|s| {
            let samples = s.samples.lock().unwrap();
            !s.closed() && samples.failure.is_none() && !samples.areas.is_empty()
        });
        let mut launch = None;
        let session = existing.unwrap_or_else(|| {
            let (cancel, stopped) = oneshot::channel();
            launch = Some(stopped);
            Arc::new(Session::new(Arc::new(Mutex::new(Samples::new())), cancel))
        });
        let mut user = Self {
            session,
            areas: BTreeSet::new(),
            changed: Instant::now(),
            spatial: false,
            preview: false,
            last_preview_gen: 0,
            last_grid_gen: 0,
        };
        user.session.attach(false);
        user.set_areas(areas);
        if let Some(stopped) = launch {
            start(Arc::clone(&user.session.samples), stopped)?;
            *current = Arc::downgrade(&user.session);
        }
        Ok(user)
    }

    fn subscribe_preview(
        current: &Mutex<Weak<Session>>,
        area: Area,
        start: impl FnOnce(Shared, oneshot::Receiver<()>) -> Result<()>,
    ) -> Result<Self> {
        let mut current = current.lock().unwrap();
        let existing = current.upgrade().filter(|s| {
            let samples = s.samples.lock().unwrap();
            !s.closed() && samples.failure.is_none() && !samples.areas.is_empty()
        });
        let mut launch = None;
        let session = existing.unwrap_or_else(|| {
            let (cancel, stopped) = oneshot::channel();
            launch = Some(stopped);
            Arc::new(Session::new(Arc::new(Mutex::new(Samples::new())), cancel))
        });
        let user = Self {
            session,
            areas: [area].into(),
            changed: Instant::now(),
            spatial: false,
            preview: true,
            last_preview_gen: 0,
            last_grid_gen: 0,
        };
        user.session.attach(true);
        {
            let mut samples = user.session.samples.lock().unwrap();
            if samples.failure.is_none() {
                let region = samples.areas.entry(area).or_default();
                region.preview_users += 1;
                region.need_preview = true;
                samples.requested = true;
            }
        }
        if let Some(stopped) = launch {
            start(Arc::clone(&user.session.samples), stopped)?;
            *current = Arc::downgrade(&user.session);
        }
        Ok(user)
    }

    pub(crate) fn set_areas(&mut self, areas: BTreeSet<Area>) {
        if self.areas == areas {
            return;
        }
        let mut samples = self.session.samples.lock().unwrap();
        if samples.failure.is_none() {
            for area in self.areas.difference(&areas) {
                samples.unregister(area, self.spatial);
            }
            for &area in areas.difference(&self.areas) {
                let region = samples.areas.entry(area).or_default();
                region.users += 1;
                region.spatial += usize::from(self.spatial);
                region.request(self.spatial);
            }
            samples.requested = true;
        }
        self.areas = areas;
        self.changed = Instant::now();
    }

    /// A frame is usable only when every selected area has a measured color.
    pub(crate) fn read(&self) -> Outcome<Option<Colors>> {
        self.latest(|r| r.color)
    }

    /// The Studio group covers just one explicitly selected area. Keep
    /// tile averages only while at least one spatial consumer needs them.
    /// A cached grid with no new damage since it was produced is a cache hit
    /// and returns `None`, so the runtime sees no new sample.
    pub(crate) fn grid(&mut self) -> Outcome<Option<Arc<Grid>>> {
        if self.areas.len() != 1 {
            return Err(REGION);
        }
        let area = *self.areas.first().ok_or(REGION)?;
        if !self.spatial {
            let mut samples = self.session.samples.lock().unwrap();
            if let Some(reason) = samples.failure {
                return Err(reason);
            }
            let region = samples.areas.get_mut(&area).ok_or(REGION)?;
            region.spatial += 1;
            region.discard_unused();
            self.spatial = true;
            self.changed = Instant::now();
        }
        let mut samples = self.session.samples.lock().unwrap();
        if self.session.closed() {
            samples.fail(CLOSED);
        }
        if let Some(reason) = samples.failure {
            return Err(reason);
        }
        samples.last_poll = Instant::now();
        samples.requested = true;
        let received = samples.received;
        let region = samples.areas.get_mut(&area).ok_or(REGION)?;
        region.request(true);
        if let Some(grid) = &region.grid
            && region.grid_gen != self.last_grid_gen
        {
            self.last_grid_gen = region.grid_gen;
            return Ok(Some(Arc::clone(grid)));
        }
        // Static desktops can stop producing frames. If a new region can't
        // be sampled, end only this request. Keep existing grids usable.
        if region.grid.is_none() && received && self.changed.elapsed() >= FRAME_TIMEOUT {
            return Err(REGION);
        }
        Ok(None)
    }

    /// Latest preview frame for this subscription's area, once per generated
    /// frame. Asking again requests the next frame from the worker.
    pub(crate) fn take_preview(&mut self) -> Option<Arc<frame::PreviewFrame>> {
        let mut samples = self.session.samples.lock().unwrap();
        if self.session.closed() {
            samples.fail(CLOSED);
        }
        if samples.failure.is_some() {
            return None;
        }
        samples.last_poll = Instant::now();
        samples.requested = true;
        let area = *self.areas.first()?;
        let region = samples.areas.get_mut(&area)?;
        if region.preview_users == 0 {
            return None;
        }
        region.need_preview = true;
        match &region.preview {
            Some((generation, frame)) if *generation != self.last_preview_gen => {
                self.last_preview_gen = *generation;
                Some(Arc::clone(frame))
            }
            _ => None,
        }
    }

    fn latest<T>(
        &self,
        value: impl Fn(&Region) -> Option<T>,
    ) -> Outcome<Option<BTreeMap<Area, T>>> {
        let mut samples = self.session.samples.lock().unwrap();
        if self.session.closed() {
            samples.fail(CLOSED);
        }
        if let Some(reason) = samples.failure {
            return Err(reason);
        }
        samples.last_poll = Instant::now();
        samples.requested = true;
        for area in &self.areas {
            samples
                .areas
                .get_mut(area)
                .ok_or(REGION)?
                .request(self.spatial);
        }
        let colors: Option<_> = self
            .areas
            .iter()
            .map(|a| Some((*a, value(samples.areas.get(a)?)?)))
            .collect();
        // Static desktops can stop producing frames. If a new region can't
        // be sampled, end only this request. Keep existing colors usable.
        if colors.is_none() && samples.received && self.changed.elapsed() >= FRAME_TIMEOUT {
            return Err(REGION);
        }
        Ok(colors)
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if self.preview {
            let mut samples = self.session.samples.lock().unwrap();
            for area in &self.areas {
                samples.unregister_preview(area);
            }
        } else {
            self.set_areas(BTreeSet::new());
        }
        self.session.release(self.preview);
    }
}

fn start_worker(samples: Shared, mut stopped: oneshot::Receiver<()>) -> Result<()> {
    std::thread::Builder::new()
        .name("Wayland Ambient".into())
        .spawn(move || {
            let outcome = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|_| REGION)
                .and_then(|rt| rt.block_on(capture(&samples, &mut stopped)));
            if let Err(reason) = outcome {
                samples.lock().unwrap().fail(reason);
            }
        })
        .map_err(|_| anyhow::anyhow!("{REGION}"))?;
    Ok(())
}

async fn capture(samples: &Shared, stopped: &mut oneshot::Receiver<()>) -> Outcome<()> {
    kodecs_pipewire::load().map_err(|_| PIPEWIRE)?;
    let mut portal = None;
    let result = tokio::select! {
        biased;
        _ = stopped => Ok(()),
        _ = abandoned(samples) => Err(CLOSED),
        result = desktop::while_unlocked(async {
            let opened = tokio::time::timeout(Duration::from_secs(5), portal::Portal::open())
                .await.ok().and_then(Result::ok).ok_or(PORTAL)?;
            let active = portal.insert(opened);
            let (target, fd) = active.start_session().await?;
            tokio::select! {
                biased;
                _ = active.wait_closed() => Err(CLOSED),
                _ = pipewire::stream(fd, target, Arc::clone(samples)) => Err(REGION),
            }
        }) => result,
    };
    // Stop accepting samples before waiting for any D-Bus cleanup.
    if let Err(reason) = result {
        samples.lock().unwrap().fail(reason);
    }
    if let Some(portal) = portal {
        portal.close().await;
    }
    result
}

// The device worker may be tied up in a pairing operation or a slow transport.
// Don't leave a screen share running indefinitely just because a player exists.
async fn abandoned(samples: &Shared) {
    loop {
        let deadline = samples.lock().unwrap().last_poll + Duration::from_secs(3);
        if Instant::now() >= deadline {
            return;
        }
        tokio::time::sleep_until(deadline.into()).await;
    }
}

#[cfg(test)]
pub(crate) struct Simulated {
    samples: Shared,
    stopped: oneshot::Receiver<()>,
}

#[cfg(test)]
impl Simulated {
    pub(crate) fn start(area: Area) -> (Subscription, Self) {
        let mut worker = None;
        let user = Subscription::subscribe(
            &Mutex::new(Weak::new()),
            [area].into(),
            |samples, stopped| {
                worker = Some(Self { samples, stopped });
                Ok(())
            },
        )
        .unwrap();
        (user, worker.unwrap())
    }

    fn observe(&self, view: &frame::FrameView<'_>, damage: &frame::Damage) {
        self.samples.lock().unwrap().sample(view, damage).unwrap();
    }

    pub(crate) fn frame(&self, rgb: Rgb) {
        let data = [rgb[0], rgb[1], rgb[2], 255];
        let frame = frame::FrameView::new(
            &data,
            1,
            1,
            4,
            frame::PixelFormat::Rgbx,
            frame::Transform::Normal,
        )
        .unwrap();
        // A simulated frame carries no damage metadata, so it means a full
        // update just like a real buffer without `VideoDamage`.
        self.observe(&frame, &frame::Damage::Full);
    }

    pub(crate) fn preview(area: Area) -> (Subscription, Self) {
        let mut worker = None;
        let user =
            Subscription::subscribe_preview(&Mutex::new(Weak::new()), area, |samples, stopped| {
                worker = Some(Self { samples, stopped });
                Ok(())
            })
            .unwrap();
        (user, worker.unwrap())
    }

    pub(crate) fn attach_preview(user: &Subscription, area: Area) -> Subscription {
        let current = Mutex::new(Arc::downgrade(&user.session));
        Subscription::subscribe_preview(&current, area, |_, _| panic!("second portal")).unwrap()
    }

    pub(crate) fn preview_users(&self, area: Area) -> usize {
        self.samples
            .lock()
            .unwrap()
            .areas
            .get(&area)
            .map_or(0, |r| r.preview_users)
    }

    pub(crate) fn regions(&self) -> usize {
        self.samples.lock().unwrap().areas.len()
    }

    pub(crate) fn fail(&self, reason: &'static str) {
        self.samples.lock().unwrap().fail(reason);
    }

    pub(crate) fn stopped(&mut self) -> bool {
        self.stopped.try_recv() == Err(oneshot::error::TryRecvError::Closed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const FULL: Area = Area([0, 0, 100, 100]);
    const LEFT: Area = Area([0, 0, 50, 100]);
    const RIGHT: Area = Area([50, 0, 100, 100]);

    #[test]
    fn spatial_and_average_consumers_share_the_portal_and_release_tiles_separately() -> Result<()> {
        let (mut spatial, mut worker) = Simulated::start(FULL);
        let current = Mutex::new(Arc::downgrade(&spatial.session));
        let plain =
            Subscription::subscribe(&current, [FULL].into(), |_, _| panic!("second portal"))?;
        assert!(spatial.grid().unwrap().is_none());
        let mut other =
            Subscription::subscribe(&current, [FULL].into(), |_, _| panic!("second portal"))?;
        assert!(other.grid().unwrap().is_none());
        let pixels = [5, 10, 15, 0, 95, 90, 85, 0];
        let frame = frame::FrameView::new(
            &pixels,
            2,
            1,
            8,
            frame::PixelFormat::Rgbx,
            frame::Transform::Normal,
        )?;
        worker
            .samples
            .lock()
            .unwrap()
            .sample(&frame, &frame::Damage::Full)?;
        assert_eq!(plain.read().unwrap().unwrap()[&FULL], [50, 50, 50]);
        let grid = spatial.grid().unwrap().unwrap();
        assert!(Arc::ptr_eq(&grid, &other.grid().unwrap().unwrap()));
        assert_eq!(grid.0[0], [5, 10, 15]);
        assert_eq!(grid.0.last(), Some(&[95, 90, 85]));
        drop(grid);
        drop(spatial);
        assert!(worker.samples.lock().unwrap().areas[&FULL].grid.is_some());
        drop(other);
        assert!(worker.samples.lock().unwrap().areas[&FULL].grid.is_none());
        assert!(!worker.stopped());
        drop(plain);
        assert!(worker.stopped());
        Ok(())
    }

    #[test]
    fn faster_readers_do_not_refresh_unrequested_areas_or_grids() -> Result<()> {
        let (mut slow, worker) = Simulated::start(LEFT);
        let current = Mutex::new(Arc::downgrade(&slow.session));
        let mut fast =
            Subscription::subscribe(&current, [RIGHT].into(), |_, _| panic!("second portal"))?;
        let plain =
            Subscription::subscribe(&current, [LEFT].into(), |_, _| panic!("second portal"))?;
        assert!(slow.grid().unwrap().is_none() && fast.grid().unwrap().is_none());
        worker.frame([10, 20, 30]);
        assert_eq!(fast.grid().unwrap().unwrap().0[0], [10, 20, 30]);
        worker.frame([40, 50, 60]);
        assert_eq!(fast.grid().unwrap().unwrap().0[0], [40, 50, 60]);
        // A subsequent average-only request must leave LEFT's grid alone.
        assert_eq!(plain.read().unwrap().unwrap()[&LEFT], [10, 20, 30]);
        worker.frame([70, 80, 90]);
        assert_eq!(plain.read().unwrap().unwrap()[&LEFT], [70, 80, 90]);
        drop(plain);
        assert!(worker.samples.lock().unwrap().areas[&LEFT].color.is_none());
        assert_eq!(slow.grid().unwrap().unwrap().0[0], [10, 20, 30]);
        worker.frame([100, 110, 120]);
        assert_eq!(slow.grid().unwrap().unwrap().0[0], [100, 110, 120]);
        Ok(())
    }

    #[test]
    fn overlapping_consumers_share_a_single_session_and_only_keep_live_areas() -> Result<()> {
        let (mut first, mut worker) = Simulated::start(FULL);
        let current = Mutex::new(Arc::downgrade(&first.session));
        first.set_areas([FULL, LEFT].into());
        let second = Subscription::subscribe(&current, [FULL, RIGHT].into(), |_, _| {
            panic!("second portal")
        })?;
        assert_eq!(first.read(), Ok(None));
        let frame = frame::FrameView::new(
            &[4, 5, 6, 0, 80, 85, 90, 0],
            2,
            1,
            8,
            frame::PixelFormat::Rgbx,
            frame::Transform::Normal,
        )?;
        worker
            .samples
            .lock()
            .unwrap()
            .sample(&frame, &frame::Damage::Full)?;
        let colors = first.read().unwrap().unwrap();
        assert_eq!(colors, [(FULL, [42, 45, 48]), (LEFT, [4, 5, 6])].into());
        assert_eq!(second.read().unwrap().unwrap()[&RIGHT], [80, 85, 90]);
        first.set_areas([LEFT].into());
        drop(first);
        assert!(!worker.stopped());
        {
            let samples = worker.samples.lock().unwrap();
            assert_eq!(samples.areas.len(), 2);
            assert!(!samples.areas.contains_key(&LEFT));
            assert_eq!(samples.areas[&FULL].users, 1);
        }
        drop(second);
        assert!(worker.stopped());
        assert!(worker.samples.lock().unwrap().areas.is_empty());
        assert!(current.lock().unwrap().upgrade().is_none());
        Ok(())
    }

    #[test]
    fn changing_regions_does_not_retain_colors_or_starve_later_areas() {
        let (mut user, worker) = Simulated::start(FULL);
        for x in 0..100 {
            let area = Area([x, 0, x + 1, 100]);
            user.set_areas([area].into());
            assert_eq!(user.read(), Ok(None));
            worker.frame([x, 2, 3]);
            assert_eq!(user.read(), Ok(Some([(area, [x, 2, 3])].into())));
            assert_eq!(worker.samples.lock().unwrap().areas.len(), 1);
        }
        user.set_areas((0..100).map(|x| Area([x, 0, x + 1, 100])).collect());
        worker.frame([1, 2, 3]);
        assert_eq!(user.read().unwrap().unwrap().len(), 100);
    }

    #[test]
    fn stalled_new_region_does_not_end_another_players_static_frame() -> Result<()> {
        let (mut first, old) = Simulated::start(FULL);
        first.changed -= FRAME_TIMEOUT;
        assert_eq!(first.read(), Ok(None)); // Still choosing a monitor.
        old.frame([5, 6, 7]);
        let current = Mutex::new(Arc::downgrade(&first.session));
        let mut second =
            Subscription::subscribe(&current, [LEFT].into(), |_, _| panic!("second portal"))?;
        assert_eq!(second.read(), Ok(None));
        second.changed -= FRAME_TIMEOUT;
        assert_eq!(second.read(), Err(REGION));
        drop(second);
        assert_eq!(first.read().unwrap().unwrap()[&FULL], [5, 6, 7]);
        drop(old);
        assert_eq!(first.read(), Err(CLOSED)); // Unexpected worker exit.
        Ok(())
    }

    #[test]
    fn failure_is_terminal_for_existing_players_and_explicit_retry_is_isolated() -> Result<()> {
        let (first, old) = Simulated::start(FULL);
        let current = Mutex::new(Arc::downgrade(&first.session));
        old.frame([1, 2, 3]);
        old.fail(CLOSED);
        old.fail(REGION);
        for _ in 0..3 {
            assert_eq!(first.read(), Err(CLOSED));
        }
        assert!(old.samples.lock().unwrap().areas.is_empty());
        let mut new = None;
        let retry = Subscription::subscribe(&current, [FULL].into(), |samples, stopped| {
            new = Some(Simulated { samples, stopped });
            Ok(())
        })?;
        let mut new = new.unwrap();
        old.frame([200, 200, 200]);
        assert_eq!(retry.read(), Ok(None));
        drop(first);
        assert!(!new.stopped());
        new.frame([4, 5, 6]);
        assert_eq!(retry.read(), Ok(Some([(FULL, [4, 5, 6])].into())));
        drop(retry);
        assert!(new.stopped());
        Ok(())
    }

    #[tokio::test]
    async fn abandoned_player_and_last_drop_cancel_even_before_the_first_sample() {
        let (user, worker) = Simulated::start(FULL);
        worker.samples.lock().unwrap().last_poll = Instant::now() - Duration::from_secs(4);
        tokio::time::timeout(Duration::from_millis(100), abandoned(&worker.samples))
            .await
            .unwrap();
        drop(user);
        assert!(worker.stopped.await.is_err());
    }

    #[test]
    fn preview_frames_arrive_once_per_generation() {
        let (mut preview, worker) = Simulated::preview(FULL);
        assert!(preview.take_preview().is_none());
        worker.frame([10, 20, 30]);
        let frame = preview.take_preview().expect("first preview");
        assert_eq!((frame.width, frame.height), (1, 1));
        assert_eq!(frame.rgb, vec![10, 20, 30]);
        assert!(preview.take_preview().is_none());
        worker.frame([40, 50, 60]);
        let frame = preview.take_preview().expect("next generation");
        assert_eq!(frame.rgb, vec![40, 50, 60]);
        assert!(preview.take_preview().is_none());
    }

    #[test]
    fn dropped_preview_deregisters_without_closing_a_player_session() -> Result<()> {
        let (player, mut worker) = Simulated::start(FULL);
        let preview = Simulated::attach_preview(&player, FULL);
        assert_eq!(worker.preview_users(FULL), 1);
        {
            let samples = worker.samples.lock().unwrap();
            assert_eq!(samples.areas[&FULL].users, 1);
        }
        drop(preview);
        assert_eq!(worker.preview_users(FULL), 0);
        {
            let samples = worker.samples.lock().unwrap();
            assert!(samples.areas[&FULL].preview.is_none());
            assert_eq!(samples.areas[&FULL].users, 1);
        }
        assert!(!worker.stopped());
        assert_eq!(player.read(), Ok(None));
        worker.frame([1, 2, 3]);
        assert_eq!(player.read().unwrap().unwrap()[&FULL], [1, 2, 3]);
        drop(player);
        assert!(worker.stopped());
        assert!(worker.samples.lock().unwrap().areas.is_empty());
        Ok(())
    }

    #[test]
    fn preview_alone_cannot_keep_a_player_session_open() -> Result<()> {
        let (player, mut worker) = Simulated::start(FULL);
        let mut preview = Simulated::attach_preview(&player, FULL);
        worker.frame([7, 8, 9]);
        assert_eq!(preview.take_preview().unwrap().rgb, vec![7, 8, 9]);
        drop(player);
        assert!(worker.stopped());
        assert!(preview.take_preview().is_none());
        drop(preview);
        assert!(worker.samples.lock().unwrap().areas.is_empty());
        Ok(())
    }

    #[test]
    fn lone_preview_closes_its_own_session_when_dropped() {
        let (preview, mut worker) = Simulated::preview(FULL);
        assert!(!worker.stopped());
        drop(preview);
        assert!(worker.stopped());
        assert!(worker.samples.lock().unwrap().areas.is_empty());
    }

    #[test]
    fn preview_does_not_change_grid_or_color_samples() -> Result<()> {
        let (mut spatial, mut worker) = Simulated::start(FULL);
        assert!(spatial.grid().unwrap().is_none());
        let mut preview = Simulated::attach_preview(&spatial, FULL);
        let mut left = Simulated::attach_preview(&spatial, LEFT);
        let pixels = [5, 10, 15, 0, 95, 90, 85, 0];
        let frame = frame::FrameView::new(
            &pixels,
            2,
            1,
            8,
            frame::PixelFormat::Rgbx,
            frame::Transform::Normal,
        )?;
        worker
            .samples
            .lock()
            .unwrap()
            .sample(&frame, &frame::Damage::Full)?;
        let grid = spatial.grid().unwrap().unwrap();
        assert_eq!(grid.0[0], [5, 10, 15]);
        assert_eq!(grid.0.last(), Some(&[95, 90, 85]));
        let full = preview.take_preview().unwrap();
        assert_eq!((full.width, full.height), (2, 1));
        assert_eq!(full.rgb, vec![5, 10, 15, 95, 90, 85]);
        assert_eq!(left.take_preview().unwrap().rgb, vec![5, 10, 15]);
        // No new frame has arrived, so the grid generation is unchanged.
        assert!(spatial.grid().unwrap().is_none());
        {
            let samples = worker.samples.lock().unwrap();
            let again = samples.areas[&FULL].grid.as_ref().unwrap();
            assert!(Arc::ptr_eq(&grid, again));
        }
        drop(preview);
        drop(left);
        assert!(!worker.stopped());
        worker.frame([70, 80, 90]);
        assert_eq!(spatial.grid().unwrap().unwrap().0[0], [70, 80, 90]);
        Ok(())
    }

    fn solid(width: u32, height: u32, rgb: Rgb) -> Vec<u8> {
        let mut buf = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..width * height {
            buf.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
        buf
    }

    fn paint(buf: &mut [u8], stride: u32, x: u32, y: u32, rgb: Rgb) {
        let off = (y * stride + x * 4) as usize;
        buf[off..off + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
    }

    #[test]
    fn no_damage_frame_reuses_the_cached_grid_without_a_new_generation() -> Result<()> {
        let (w, h) = (
            crate::studio::ambient::WIDTH as u32,
            crate::studio::ambient::HEIGHT as u32,
        );
        let stride = w * 4;
        let (mut spatial, worker) = Simulated::start(FULL);
        let mut buf = solid(w, h, [0, 0, 200]);
        assert!(spatial.grid().unwrap().is_none());
        let view = frame::FrameView::new(
            &buf,
            w,
            h,
            stride,
            frame::PixelFormat::Rgbx,
            frame::Transform::Normal,
        )?;
        worker.observe(&view, &frame::Damage::Full);
        let first = spatial.grid().unwrap().expect("first grid");
        assert!(first.0.iter().all(|&c| c == [0, 0, 200]));
        let generation = worker.samples.lock().unwrap().areas[&FULL].grid_gen;

        // The pixels changed, but the metadata reports no damage at all.
        paint(&mut buf, stride, 0, 0, [220, 0, 0]);
        let view = frame::FrameView::new(
            &buf,
            w,
            h,
            stride,
            frame::PixelFormat::Rgbx,
            frame::Transform::Normal,
        )?;
        worker.observe(&view, &frame::Damage::Partial(Vec::new()));
        assert!(
            spatial.grid().unwrap().is_none(),
            "a cache hit is not a new sample"
        );
        let samples = worker.samples.lock().unwrap();
        let region = &samples.areas[&FULL];
        assert_eq!(region.grid_gen, generation);
        let cached = region.grid.as_ref().unwrap();
        assert!(Arc::ptr_eq(cached, &first));
        assert!(cached.0.iter().all(|&c| c == [0, 0, 200]));
        Ok(())
    }

    #[test]
    fn partial_damage_resamples_only_overlapping_tiles() -> Result<()> {
        let (w, h) = (
            crate::studio::ambient::WIDTH as u32,
            crate::studio::ambient::HEIGHT as u32,
        );
        let stride = w * 4;
        let (mut spatial, worker) = Simulated::start(FULL);
        let mut buf = solid(w, h, [0, 0, 200]);
        assert!(spatial.grid().unwrap().is_none());
        let view = frame::FrameView::new(
            &buf,
            w,
            h,
            stride,
            frame::PixelFormat::Rgbx,
            frame::Transform::Normal,
        )?;
        worker.observe(&view, &frame::Damage::Full);
        let first = spatial.grid().unwrap().expect("first grid");
        let generation = worker.samples.lock().unwrap().areas[&FULL].grid_gen;

        paint(&mut buf, stride, 0, 0, [220, 0, 0]);
        paint(&mut buf, stride, 1, 0, [0, 220, 0]);
        let missed = 5 * crate::studio::ambient::WIDTH + 7;
        paint(&mut buf, stride, 7, 5, [255, 255, 0]);
        let view = frame::FrameView::new(
            &buf,
            w,
            h,
            stride,
            frame::PixelFormat::Rgbx,
            frame::Transform::Normal,
        )?;
        let damage = frame::Rect {
            x: 0,
            y: 0,
            w: 2,
            h: 1,
        };
        worker.observe(&view, &frame::Damage::Partial(vec![damage]));
        let second = spatial
            .grid()
            .unwrap()
            .expect("partial update is a new sample");
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(second.0[0], [220, 0, 0]);
        assert_eq!(second.0[1], [0, 220, 0]);
        assert_eq!(
            second.0[missed],
            [0, 0, 200],
            "tile outside damage keeps its old color"
        );
        for (i, &color) in second.0.iter().enumerate() {
            if i != 0 && i != 1 {
                assert_eq!(color, [0, 0, 200], "tile {i}");
            }
        }
        assert_eq!(
            worker.samples.lock().unwrap().areas[&FULL].grid_gen,
            generation + 1
        );

        // Damage outside the area resamples nothing and is not a new sample.
        let outside = frame::Rect {
            x: w + 1,
            y: 0,
            w: 1,
            h: 1,
        };
        let view = frame::FrameView::new(
            &buf,
            w,
            h,
            stride,
            frame::PixelFormat::Rgbx,
            frame::Transform::Normal,
        )?;
        worker.observe(&view, &frame::Damage::Partial(vec![outside]));
        assert!(spatial.grid().unwrap().is_none());
        assert_eq!(
            worker.samples.lock().unwrap().areas[&FULL].grid_gen,
            generation + 1
        );
        Ok(())
    }

    #[test]
    fn full_damage_recomputes_every_tile() -> Result<()> {
        let (w, h) = (
            crate::studio::ambient::WIDTH as u32,
            crate::studio::ambient::HEIGHT as u32,
        );
        let stride = w * 4;
        let (mut spatial, worker) = Simulated::start(FULL);
        let mut buf = solid(w, h, [0, 0, 200]);
        assert!(spatial.grid().unwrap().is_none());
        let view = frame::FrameView::new(
            &buf,
            w,
            h,
            stride,
            frame::PixelFormat::Rgbx,
            frame::Transform::Normal,
        )?;
        worker.observe(&view, &frame::Damage::Full);
        let first = spatial.grid().unwrap().expect("first grid");

        let target = 5 * crate::studio::ambient::WIDTH + 7;
        paint(&mut buf, stride, 7, 5, [255, 255, 0]);
        let view = frame::FrameView::new(
            &buf,
            w,
            h,
            stride,
            frame::PixelFormat::Rgbx,
            frame::Transform::Normal,
        )?;
        worker.observe(&view, &frame::Damage::Full);
        let second = spatial.grid().unwrap().expect("full update");
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(second.0[target], [255, 255, 0]);
        assert!(
            second
                .0
                .iter()
                .enumerate()
                .all(|(i, &c)| i == target || c == [0, 0, 200])
        );
        Ok(())
    }

    #[test]
    fn damage_is_kept_for_a_region_until_that_region_polls() -> Result<()> {
        let (w, h) = (
            crate::studio::ambient::WIDTH as u32,
            crate::studio::ambient::HEIGHT as u32,
        );
        let stride = w * 4;
        let (mut slow, worker) = Simulated::start(LEFT);
        let current = Mutex::new(Arc::downgrade(&slow.session));
        let mut fast =
            Subscription::subscribe(&current, [RIGHT].into(), |_, _| panic!("second portal"))?;
        assert!(slow.grid().unwrap().is_none() && fast.grid().unwrap().is_none());
        let mut buf = solid(w, h, [0, 0, 200]);
        let view = frame::FrameView::new(
            &buf,
            w,
            h,
            stride,
            frame::PixelFormat::Rgbx,
            frame::Transform::Normal,
        )?;
        worker.observe(&view, &frame::Damage::Full);
        let _ = slow.grid().unwrap().expect("left first");
        let _ = fast.grid().unwrap().expect("right first");

        // No damage: both pending grid requests clear without resampling.
        let view = frame::FrameView::new(
            &buf,
            w,
            h,
            stride,
            frame::PixelFormat::Rgbx,
            frame::Transform::Normal,
        )?;
        worker.observe(&view, &frame::Damage::Partial(Vec::new()));

        // Only the fast (RIGHT) consumer polls. The changed pixel is inside
        // LEFT, so RIGHT resamples nothing and LEFT keeps the damage.
        paint(&mut buf, stride, 1, 1, [220, 0, 0]);
        assert!(fast.grid().unwrap().is_none());
        let view = frame::FrameView::new(
            &buf,
            w,
            h,
            stride,
            frame::PixelFormat::Rgbx,
            frame::Transform::Normal,
        )?;
        let damage = frame::Rect {
            x: 1,
            y: 1,
            w: 1,
            h: 1,
        };
        worker.observe(&view, &frame::Damage::Partial(vec![damage]));
        assert!(fast.grid().unwrap().is_none());
        assert!(slow.grid().unwrap().is_none());

        // A frame with no new damage refreshes LEFT from its kept damage.
        let view = frame::FrameView::new(
            &buf,
            w,
            h,
            stride,
            frame::PixelFormat::Rgbx,
            frame::Transform::Normal,
        )?;
        worker.observe(&view, &frame::Damage::Partial(Vec::new()));
        let left = slow.grid().unwrap().expect("left picks up the kept damage");
        assert_eq!(left.0[crate::studio::ambient::WIDTH + 2], [220, 0, 0]);
        assert!(fast.grid().unwrap().is_none());
        Ok(())
    }

    #[test]
    fn simulations_never_open_a_portal_or_use_a_real_screen() {
        assert!(Subscription::start([FULL].into()).is_err());
        let current = Mutex::new(Weak::new());
        assert!(
            Subscription::subscribe(&current, BTreeSet::new(), |_, _| panic!("empty capture"))
                .is_err()
        );
        assert!(
            Subscription::subscribe(&current, [LEFT].into(), |_, _| anyhow::bail!(
                "spawn failed"
            ))
            .is_err()
        );
        assert!(current.lock().unwrap().upgrade().is_none());
    }
}
