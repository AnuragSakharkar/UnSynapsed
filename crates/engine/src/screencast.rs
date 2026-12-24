//! One nonpersistent Wayland ScreenCast session shared by live Ambient players.
//! Only the players own the session. A worker holds its own sample table and
//! cancellation receiver, so an old worker can never update a new session.
#[cfg(target_os = "linux")]
mod desktop;
pub mod frame;
#[cfg(target_os = "linux")]
mod pipewire;
#[cfg(target_os = "linux")]
mod portal;

pub type LayoutKey = (u16, u8, [u16; 2]);

#[cfg(any(test, feature = "test-support"))]
std::thread_local! {
    static TEST_AVAILABLE: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// Override desktop screen-capture availability on the current thread during tests.
#[cfg(any(test, feature = "test-support"))]
pub fn set_test_available(value: bool) -> bool {
    TEST_AVAILABLE.with(|cell| cell.replace(value))
}

/// RAII guard restoring the previous thread-local test availability on drop.
#[cfg(any(test, feature = "test-support"))]
pub struct TestAvailableGuard(bool);

#[cfg(any(test, feature = "test-support"))]
impl TestAvailableGuard {
    pub fn new(value: bool) -> Self {
        Self(set_test_available(value))
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Drop for TestAvailableGuard {
    fn drop(&mut self) {
        set_test_available(self.0);
    }
}

pub(crate) fn test_available() -> bool {
    #[cfg(any(test, feature = "test-support"))]
    {
        TEST_AVAILABLE.with(std::cell::Cell::get)
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        true
    }
}

pub fn available() -> bool {
    if crate::TEST_SUPPORT {
        return test_available();
    }
    #[cfg(target_os = "linux")]
    {
        crate::foreground::LINUX_SESSION.wayland
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::{LayoutKey, desktop, frame, pipewire, portal};
    use crate::studio::{Rgb, layout::Layout, quick::Area};
    use anyhow::{Result, ensure};
    use std::{
        collections::{BTreeMap, BTreeSet},
        sync::{Arc, Mutex, Weak},
        time::{Duration, Instant},
    };
    use tokio::sync::oneshot;

    pub(super) const CLOSED: &str = "The desktop closed the session.";
    pub(super) const REGION: &str = "Could not read the selected screen region.";
    pub(super) const PORTAL: &str = "This desktop needs the ScreenCast portal";
    const PIPEWIRE: &str = "Wayland Ambient requires PipeWire 0.3.50 or later.";
    pub(super) const DESKTOP: &str =
        "Wayland Ambient needs an unlocked, active desktop session with logind.";
    pub(super) const FRAME_TIMEOUT: Duration = Duration::from_secs(10);
    const PREVIEW_INTERVAL: Duration = Duration::from_millis(250);

    pub(super) type Outcome<T> = Result<T, &'static str>;
    pub(crate) type AreaKey = (Area, Option<frame::CanvasSlice>);
    pub(super) type LayoutEntryKey = (Area, Option<frame::CanvasSlice>, LayoutKey);
    type Colors = BTreeMap<AreaKey, Rgb>;
    type CellUpdates = BTreeMap<AreaKey, Option<Vec<(u16, Rgb)>>>;

    #[derive(Clone, Copy, PartialEq, Eq)]
    pub(super) struct PlanGeom {
        width: u32,
        height: u32,
        stride: u32,
        transform: frame::Transform,
        layout_rev: u64,
    }

    #[derive(Default)]
    struct Region {
        users: usize,
        color: Option<Rgb>,
    }

    struct LayoutRegion {
        users: usize,
        layout: Layout,
        layout_rev: u64,
        generation: u64,
        cells: Option<Vec<(u16, Rgb)>>,
    }

    fn layout_changed(a: &Layout, b: &Layout) -> bool {
        a.size != b.size
            || a.cells.len() != b.cells.len()
            || a.cells
                .iter()
                .zip(&b.cells)
                .any(|(x, y)| x.id != y.id || x.bounds != y.bounds)
    }

    pub(super) struct Samples {
        areas: BTreeMap<AreaKey, Region>,
        layouts: BTreeMap<LayoutEntryKey, LayoutRegion>,
        preview_users: usize,
        preview_wanted: bool,
        preview_last: Option<Instant>,
        preview_gen: u64,
        preview_buf: Vec<u8>,
        preview_size: [u32; 2],
        pub(super) requested: bool,
        received: bool,
        last_poll: Instant,
        failure: Option<&'static str>,
    }

    pub(super) type Shared = Arc<Mutex<Samples>>;

    impl Samples {
        fn new() -> Self {
            Self {
                areas: BTreeMap::new(),
                layouts: BTreeMap::new(),
                preview_users: 0,
                preview_wanted: false,
                preview_last: None,
                preview_gen: 0,
                preview_buf: Vec::new(),
                preview_size: [0, 0],
                requested: true,
                received: false,
                last_poll: Instant::now(),
                failure: None,
            }
        }

        fn is_empty(&self) -> bool {
            self.areas.is_empty() && self.layouts.is_empty() && self.preview_users == 0
        }

        pub(super) fn wants_preview(&self) -> bool {
            self.failure.is_none()
                && self.preview_wanted
                && self
                    .preview_last
                    .is_none_or(|t| t.elapsed() >= PREVIEW_INTERVAL)
        }

        pub(super) fn needs_frame(&self) -> bool {
            self.failure.is_none() && (self.requested || self.wants_preview())
        }

        fn fail(&mut self, reason: &'static str) {
            self.failure.get_or_insert(reason);
            self.areas.clear();
            self.layouts.clear();
            self.preview_users = 0;
            self.preview_wanted = false;
            self.preview_last = None;
            self.preview_buf.clear();
            self.preview_size = [0, 0];
            self.requested = false;
        }

        fn unregister(&mut self, area: &AreaKey) {
            if let Some(region) = self.areas.get_mut(area) {
                region.users -= 1;
                if region.users == 0 {
                    self.areas.remove(area);
                }
            }
        }

        fn unregister_layout(&mut self, key: &LayoutEntryKey) {
            if let Some(region) = self.layouts.get_mut(key) {
                region.users -= 1;
                if region.users == 0 {
                    self.layouts.remove(key);
                }
            }
        }

        pub(super) fn sample_with_plans(
            &mut self,
            view: &frame::FrameView<'_>,
            damage: Option<&[frame::Rect]>,
            plans: &mut BTreeMap<LayoutEntryKey, (PlanGeom, frame::SamplePlan)>,
        ) -> Result<()> {
            if self.failure.is_some() {
                return Ok(());
            }
            let do_sample = self.requested;
            let want_preview = self.wants_preview();
            if !do_sample && !want_preview {
                return Ok(());
            }
            if do_sample {
                let [w, h] = view.logical_size();
                for (&key, region) in &mut self.areas {
                    let (area, canvas_slice) = key;
                    if matches!(damage, Some([])) && region.color.is_some() {
                        continue;
                    }
                    let rect = frame::area_rect(area, w, h)?;
                    region.color = Some(match canvas_slice {
                        Some(s) => match s.sub_rect(rect) {
                            Some(sub) => view.mean_rect(sub)?,
                            None => [0; 3],
                        },
                        None => view.mean_rect(rect)?,
                    });
                }
                plans.retain(|k, _| self.layouts.contains_key(k));
                for (&key, entry) in &mut self.layouts {
                    let (area, canvas_slice, _) = key;
                    let rect = frame::area_rect(area, w, h)?;
                    let geom = PlanGeom {
                        width: view.width(),
                        height: view.height(),
                        stride: view.stride(),
                        transform: view.transform(),
                        layout_rev: entry.layout_rev,
                    };
                    let rebuilt = !plans.get(&key).is_some_and(|(g, _)| *g == geom);
                    if rebuilt {
                        let dev = canvas_slice.map_or_else(
                            || frame::DeviceRect::from_rect(rect),
                            |s| s.device_rect(rect),
                        );
                        let plan = frame::SamplePlan::build(
                            &entry.layout,
                            rect,
                            dev,
                            view.width(),
                            view.height(),
                            view.stride(),
                            view.transform(),
                        );
                        plans.insert(key, (geom, plan));
                    }
                    if !rebuilt && entry.cells.is_some() && matches!(damage, Some([])) {
                        continue;
                    }
                    if let Some((_, plan)) = plans.get(&key) {
                        let eff_damage = if rebuilt || entry.cells.is_none() {
                            None
                        } else {
                            damage
                        };
                        let cells = entry.cells.get_or_insert_with(Vec::new);
                        plan.apply(view, eff_damage, cells);
                        entry.generation = entry.generation.wrapping_add(1).max(1);
                    }
                }
                self.received = true;
                self.requested = false;
            }
            if want_preview {
                let size = view.downsample_rgb(
                    frame::PREVIEW_MAX_W,
                    frame::PREVIEW_MAX_H,
                    &mut self.preview_buf,
                );
                if size[0] > 0 && size[1] > 0 {
                    self.preview_size = size;
                    self.preview_gen = self.preview_gen.wrapping_add(1).max(1);
                    self.preview_last = Some(Instant::now());
                    self.received = true;
                }
            }
            Ok(())
        }

        #[cfg(test)]
        fn sample(&mut self, view: &frame::FrameView<'_>) -> Result<()> {
            self.sample_with_plans(view, None, &mut BTreeMap::new())
        }
    }

    struct Session {
        samples: Shared,
        // Dropping the last player wakes the worker, even during a portal prompt.
        cancel: oneshot::Sender<()>,
        #[cfg(any(test, feature = "test-support"))]
        _test_keep: Option<oneshot::Receiver<()>>,
    }

    impl Session {
        fn is_live(&self) -> bool {
            let samples = self.samples.lock().unwrap();
            !self.cancel.is_closed() && samples.failure.is_none() && !samples.is_empty()
        }
    }

    static CURRENT: Mutex<Weak<Session>> = Mutex::new(Weak::new());

    fn acquire_session(
        current: &Mutex<Weak<Session>>,
    ) -> (
        std::sync::MutexGuard<'_, Weak<Session>>,
        Arc<Session>,
        Option<oneshot::Receiver<()>>,
    ) {
        let current = current.lock().unwrap();
        let existing = current.upgrade().filter(|s| s.is_live());
        let mut launch = None;
        let session = existing.unwrap_or_else(|| {
            let (cancel, stopped) = oneshot::channel();
            launch = Some(stopped);
            Arc::new(Session {
                samples: Arc::new(Mutex::new(Samples::new())),
                cancel,
                #[cfg(any(test, feature = "test-support"))]
                _test_keep: None,
            })
        });
        (current, session, launch)
    }

    #[derive(Debug)]
    pub struct PreviewHandle {
        session: Option<Arc<Session>>,
    }

    impl std::fmt::Debug for Session {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("Session").finish_non_exhaustive()
        }
    }

    impl PreviewHandle {
        pub fn is_alive(&self) -> bool {
            self.session.as_ref().is_some_and(|s| s.is_live())
        }
    }

    impl Drop for PreviewHandle {
        fn drop(&mut self) {
            if let Some(session) = self.session.take() {
                let mut samples = session.samples.lock().unwrap();
                samples.preview_users = samples.preview_users.saturating_sub(1);
                if samples.preview_users == 0 {
                    samples.preview_wanted = false;
                }
            }
        }
    }

    pub fn preview_available() -> bool {
        super::available()
    }

    pub fn capturing() -> bool {
        CURRENT
            .lock()
            .unwrap()
            .upgrade()
            .is_some_and(|s| s.is_live())
    }

    pub fn set_preview_wanted(wanted: bool) {
        if let Some(session) = CURRENT.lock().unwrap().upgrade() {
            let mut samples = session.samples.lock().unwrap();
            if samples.failure.is_none() {
                samples.preview_wanted = wanted;
            }
        }
    }

    pub fn take_preview(last_gen: u64) -> Option<(u64, frame::PreviewFrame)> {
        let session = CURRENT.lock().unwrap().upgrade()?;
        let mut samples = session.samples.lock().unwrap();
        if session.cancel.is_closed() {
            samples.fail(CLOSED);
        }
        if samples.failure.is_some() || samples.is_empty() {
            return None;
        }
        samples.last_poll = Instant::now();
        let expected_len = (samples.preview_size[0] as usize)
            .checked_mul(samples.preview_size[1] as usize)?
            .checked_mul(3)?;
        if samples.preview_gen == last_gen
            || expected_len == 0
            || samples.preview_buf.len() != expected_len
        {
            return None;
        }
        Some((
            samples.preview_gen,
            frame::PreviewFrame {
                width: samples.preview_size[0],
                height: samples.preview_size[1],
                rgb: samples.preview_buf.clone(),
            },
        ))
    }

    pub fn open_preview() -> PreviewHandle {
        #[cfg(any(test, feature = "test-support"))]
        if crate::TEST_SUPPORT {
            let mut current = CURRENT.lock().unwrap();
            let session = current
                .upgrade()
                .filter(|s| s.is_live())
                .unwrap_or_else(|| {
                    let (cancel, stopped) = oneshot::channel();
                    let s = Arc::new(Session {
                        samples: Arc::new(Mutex::new(Samples::new())),
                        cancel,
                        _test_keep: Some(stopped),
                    });
                    *current = Arc::downgrade(&s);
                    s
                });
            {
                let mut samples = session.samples.lock().unwrap();
                samples.preview_users += 1;
                samples.preview_wanted = true;
                samples.last_poll = Instant::now();
            }
            return PreviewHandle {
                session: Some(session),
            };
        }
        if !crate::foreground::LINUX_SESSION.wayland {
            return PreviewHandle { session: None };
        }
        let (mut current, session, launch) = acquire_session(&CURRENT);
        {
            let mut samples = session.samples.lock().unwrap();
            samples.preview_users += 1;
            samples.preview_wanted = true;
            samples.last_poll = Instant::now();
        }
        if let Some(stopped) = launch {
            if start_worker(Arc::clone(&session.samples), stopped).is_err() {
                let mut samples = session.samples.lock().unwrap();
                samples.preview_users = samples.preview_users.saturating_sub(1);
                samples.preview_wanted = false;
                return PreviewHandle { session: None };
            }
            *current = Arc::downgrade(&session);
        }
        PreviewHandle {
            session: Some(session),
        }
    }

    pub(crate) struct Subscription {
        session: Arc<Session>,
        areas: BTreeSet<AreaKey>,
        layouts: BTreeSet<LayoutEntryKey>,
        changed: Instant,
    }

    impl Subscription {
        pub(crate) fn start(areas: BTreeSet<AreaKey>) -> Result<Self> {
            ensure!(
                !crate::TEST_SUPPORT && crate::foreground::LINUX_SESSION.wayland,
                "{PORTAL}"
            );
            Self::subscribe(&CURRENT, areas, start_worker)
        }

        pub(crate) fn start_layout(
            areas: BTreeSet<AreaKey>,
            layout_key: LayoutKey,
            layout: &Layout,
        ) -> Result<Self> {
            ensure!(
                !crate::TEST_SUPPORT && crate::foreground::LINUX_SESSION.wayland,
                "{PORTAL}"
            );
            Self::subscribe_layout(&CURRENT, areas, layout_key, layout, start_worker)
        }

        fn subscribe(
            current: &Mutex<Weak<Session>>,
            areas: BTreeSet<AreaKey>,
            start: impl FnOnce(Shared, oneshot::Receiver<()>) -> Result<()>,
        ) -> Result<Self> {
            ensure!(!areas.is_empty(), "{REGION}");
            let (mut current, session, launch) = acquire_session(current);
            let mut user = Self {
                session,
                areas: BTreeSet::new(),
                layouts: BTreeSet::new(),
                changed: Instant::now(),
            };
            user.set_areas(areas);
            if let Some(stopped) = launch {
                start(Arc::clone(&user.session.samples), stopped)?;
                *current = Arc::downgrade(&user.session);
            }
            Ok(user)
        }

        fn subscribe_layout(
            current: &Mutex<Weak<Session>>,
            areas: BTreeSet<AreaKey>,
            layout_key: LayoutKey,
            layout: &Layout,
            start: impl FnOnce(Shared, oneshot::Receiver<()>) -> Result<()>,
        ) -> Result<Self> {
            ensure!(!areas.is_empty(), "{REGION}");
            let (mut current, session, launch) = acquire_session(current);
            let mut user = Self {
                session,
                areas: BTreeSet::new(),
                layouts: BTreeSet::new(),
                changed: Instant::now(),
            };
            user.set_layout(areas, layout_key, layout);
            if let Some(stopped) = launch {
                start(Arc::clone(&user.session.samples), stopped)?;
                *current = Arc::downgrade(&user.session);
            }
            Ok(user)
        }

        pub(crate) fn set_areas(&mut self, areas: BTreeSet<AreaKey>) {
            if self.areas == areas && self.layouts.is_empty() {
                return;
            }
            let mut samples = self.session.samples.lock().unwrap();
            if samples.failure.is_none() {
                for key in &self.layouts {
                    samples.unregister_layout(key);
                }
                for area in self.areas.difference(&areas) {
                    samples.unregister(area);
                }
                for &area in areas.difference(&self.areas) {
                    samples.areas.entry(area).or_default().users += 1;
                }
                samples.requested = true;
            }
            self.layouts.clear();
            self.areas = areas;
            self.changed = Instant::now();
        }

        pub(crate) fn set_layout(
            &mut self,
            areas: BTreeSet<AreaKey>,
            layout_key: LayoutKey,
            layout: &Layout,
        ) {
            let next: BTreeSet<_> = areas.into_iter().map(|(a, s)| (a, s, layout_key)).collect();
            let mut samples = self.session.samples.lock().unwrap();
            let mut geometry_changed = false;
            if samples.failure.is_none() {
                for &key in next.intersection(&self.layouts) {
                    if let Some(entry) = samples.layouts.get_mut(&key)
                        && layout_changed(&entry.layout, layout)
                    {
                        entry.layout = layout.clone();
                        entry.cells = None;
                        entry.layout_rev = entry.layout_rev.wrapping_add(1).max(1);
                        geometry_changed = true;
                    }
                }
            }
            if self.layouts == next && self.areas.is_empty() {
                if geometry_changed {
                    samples.requested = true;
                    self.changed = Instant::now();
                }
                return;
            }
            if samples.failure.is_none() {
                for area in &self.areas {
                    samples.unregister(area);
                }
                for key in self.layouts.difference(&next) {
                    samples.unregister_layout(key);
                }
                for &key in next.difference(&self.layouts) {
                    match samples.layouts.entry(key) {
                        std::collections::btree_map::Entry::Vacant(e) => {
                            e.insert(LayoutRegion {
                                users: 1,
                                layout: layout.clone(),
                                layout_rev: 1,
                                generation: 0,
                                cells: None,
                            });
                        }
                        std::collections::btree_map::Entry::Occupied(mut e) => {
                            let entry = e.get_mut();
                            entry.users += 1;
                            if layout_changed(&entry.layout, layout) {
                                entry.layout = layout.clone();
                                entry.cells = None;
                                entry.layout_rev = entry.layout_rev.wrapping_add(1).max(1);
                            }
                        }
                    }
                }
                samples.requested = true;
            }
            self.areas.clear();
            self.layouts = next;
            self.changed = Instant::now();
        }

        /// A frame is usable only when every selected area has a measured color.
        pub(crate) fn read(&self) -> Outcome<Option<Colors>> {
            let mut samples = self.session.samples.lock().unwrap();
            if self.session.cancel.is_closed() {
                samples.fail(CLOSED);
            }
            if let Some(reason) = samples.failure {
                return Err(reason);
            }
            samples.last_poll = Instant::now();
            samples.requested = true;
            let colors: Option<Colors> = self
                .areas
                .iter()
                .map(|a| Some((*a, samples.areas.get(a)?.color?)))
                .collect();
            // Static desktops can stop producing frames. If a new region can't
            // be sampled, end only this request. Keep existing colors usable.
            if colors.is_none() && samples.received && self.changed.elapsed() >= FRAME_TIMEOUT {
                return Err(REGION);
            }
            Ok(colors)
        }

        /// A per-LED frame is usable only when every selected layout region has
        /// measured cells. Entries whose generation matches `last_gen` return
        /// `None` so callers skip unchanged clones.
        pub(crate) fn read_cells(
            &self,
            last_gen: &mut BTreeMap<AreaKey, u64>,
        ) -> Outcome<Option<CellUpdates>> {
            let mut samples = self.session.samples.lock().unwrap();
            if self.session.cancel.is_closed() {
                samples.fail(CLOSED);
            }
            if let Some(reason) = samples.failure {
                return Err(reason);
            }
            samples.last_poll = Instant::now();
            samples.requested = true;
            let mut grids = CellUpdates::new();
            for key in &self.layouts {
                let Some(entry) = samples.layouts.get(key) else {
                    return if samples.received && self.changed.elapsed() >= FRAME_TIMEOUT {
                        Err(REGION)
                    } else {
                        Ok(None)
                    };
                };
                let Some(cells) = &entry.cells else {
                    return if samples.received && self.changed.elapsed() >= FRAME_TIMEOUT {
                        Err(REGION)
                    } else {
                        Ok(None)
                    };
                };
                let area_key = (key.0, key.1);
                let prev = last_gen.get(&area_key).copied().unwrap_or(0);
                if entry.generation != prev {
                    last_gen.insert(area_key, entry.generation);
                    grids.insert(area_key, Some(cells.clone()));
                } else {
                    grids.insert(area_key, None);
                }
            }
            Ok(Some(grids))
        }
    }

    impl Drop for Subscription {
        fn drop(&mut self) {
            self.set_areas(BTreeSet::new());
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
        pub(crate) fn start(area: AreaKey) -> (Subscription, Self) {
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
            self.samples.lock().unwrap().sample(&frame).unwrap();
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
        const FULL: AreaKey = (Area([0, 0, 100, 100]), None);
        const LEFT: AreaKey = (Area([0, 0, 50, 100]), None);
        const RIGHT: AreaKey = (Area([50, 0, 100, 100]), None);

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
            worker.samples.lock().unwrap().sample(&frame)?;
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
                let area = (Area([x, 0, x + 1, 100]), None);
                user.set_areas([area].into());
                assert_eq!(user.read(), Ok(None));
                worker.frame([x, 2, 3]);
                assert_eq!(user.read(), Ok(Some([(area, [x, 2, 3])].into())));
                assert_eq!(worker.samples.lock().unwrap().areas.len(), 1);
            }
            user.set_areas((0..100).map(|x| (Area([x, 0, x + 1, 100]), None)).collect());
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

        #[test]
        fn layout_generation_skip_and_geometry_invalidation_work_on_shared_session() -> Result<()> {
            use crate::studio::layout::Cell;
            let make_layout = |x: u16| Layout {
                frames: true,
                rows: 1,
                cols: 1,
                cells: vec![Cell {
                    id: 1,
                    region: 5,
                    key: None,
                    groups: 0,
                    bounds: [x, 500, 200, 200],
                    leds: vec![0],
                }],
                size: [1000, 1000],
                outline: 0,
                design_size: 1000,
            };
            let (first, mut worker) = Simulated::start(FULL);
            let current = Mutex::new(Arc::downgrade(&first.session));
            let key = (0x0226, 0, [1000, 1000]);
            let left = make_layout(200);
            let mut second =
                Subscription::subscribe_layout(&current, [FULL].into(), key, &left, |_, _| {
                    panic!("second portal")
                })?;
            let frame = frame::FrameView::new(
                &[200, 0, 0, 0, 0, 0, 200, 0],
                2,
                1,
                8,
                frame::PixelFormat::Rgbx,
                frame::Transform::Normal,
            )?;
            let mut plans = BTreeMap::new();
            worker
                .samples
                .lock()
                .unwrap()
                .sample_with_plans(&frame, None, &mut plans)?;
            let mut last_gen = BTreeMap::new();
            assert_eq!(
                second.read_cells(&mut last_gen).unwrap().unwrap()[&FULL],
                Some(vec![(1, [200, 0, 0])])
            );
            // Empty damage does not advance generation, so read_cells skips cloning.
            worker
                .samples
                .lock()
                .unwrap()
                .sample_with_plans(&frame, Some(&[]), &mut plans)?;
            assert_eq!(
                second.read_cells(&mut last_gen).unwrap().unwrap()[&FULL],
                None
            );
            // Editing cell bounds under the same LayoutKey invalidates cached cells and plan.
            let right = make_layout(800);
            second.set_layout([FULL].into(), key, &right);
            assert_eq!(second.read_cells(&mut last_gen), Ok(None));
            worker
                .samples
                .lock()
                .unwrap()
                .sample_with_plans(&frame, None, &mut plans)?;
            assert_eq!(
                second.read_cells(&mut last_gen).unwrap().unwrap()[&FULL],
                Some(vec![(1, [0, 0, 200])])
            );
            drop(first);
            assert!(!worker.stopped());
            drop(second);
            assert!(worker.stopped());
            Ok(())
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) use imp::Simulated;
#[cfg(target_os = "linux")]
pub(crate) use imp::Subscription;
#[cfg(target_os = "linux")]
use imp::{
    CLOSED, DESKTOP, FRAME_TIMEOUT, LayoutEntryKey, Outcome, PORTAL, PlanGeom, REGION, Shared,
};
#[cfg(target_os = "linux")]
pub use imp::{
    PreviewHandle, capturing, open_preview, preview_available, set_preview_wanted, take_preview,
};

#[cfg(not(target_os = "linux"))]
#[derive(Debug)]
pub struct PreviewHandle(());

#[cfg(not(target_os = "linux"))]
impl PreviewHandle {
    pub fn is_alive(&self) -> bool {
        false
    }
}

#[cfg(not(target_os = "linux"))]
pub fn preview_available() -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub fn capturing() -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub fn set_preview_wanted(_wanted: bool) {}

#[cfg(not(target_os = "linux"))]
pub fn take_preview(_last_gen: u64) -> Option<(u64, frame::PreviewFrame)> {
    None
}

#[cfg(not(target_os = "linux"))]
pub fn open_preview() -> PreviewHandle {
    PreviewHandle(())
}
