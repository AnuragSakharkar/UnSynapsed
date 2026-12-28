//! Absolute RemoteDesktop motion is relative to the one selected display.
//! Use its logical extent, never PipeWire video pixels or a monitor index.
//! Never open a stream, read frames or request a persistent grant.
//! https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.RemoteDesktop.html
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Display {
    node: u32,
    size: [i32; 2],
    origin: Option<[i32; 2]>,
}

impl Display {
    pub(super) async fn select(portal: &mut Portal, remote: &Path) -> Result<()> {
        let options = Options::from([
            ("types", Value::from(1u32)),
            ("multiple", Value::from(false)),
        ]);
        portal
            .request(
                "org.freedesktop.portal.ScreenCast",
                "SelectSources",
                &(remote, options),
            )
            .await?;
        Ok(())
    }
    pub(super) fn parse(fields: &mut Fields) -> Option<Self> {
        let streams = Vec::<(u32, Fields)>::try_from(fields.remove("streams")?).ok()?;
        let [(node, props)] = streams.as_slice() else {
            return None;
        };
        if matches!(*node, 0 | u32::MAX)
            || props
                .get("source_type")
                .is_some_and(|v| u32::try_from(v).ok() != Some(1))
        {
            return None;
        }
        let pair = |key| {
            <(i32, i32)>::try_from(props.get(key)?.try_clone().ok()?)
                .ok()
                .map(|(x, y)| [x, y])
        };
        let size = pair("size")?;
        size.iter()
            .all(|v| (1..=131_072).contains(v))
            .then(|| Self {
                node: *node,
                size,
                origin: pair("position"),
            })
    }
    fn coordinates(self, x: u16, y: u16) -> [f64; 2] {
        let point = |p: u16, len: i32| f64::from(p) * f64::from(len - 1) / 65535.;
        [point(x, self.size[0]), point(y, self.size[1])]
    }
}

impl Access {
    pub(crate) fn check_pointer(&self, relative: bool) -> Result<()> {
        let d = self
            .display
            .context("Choose one monitor for pointer playback.")?;
        if relative {
            // The compositor must agree about the selected output and
            // focused surface before converting desktop-relative actions.
            // The opt-in helper answers on its next tick. Do not block
            // the UI and never start the first key while waiting.
            let started = Instant::now();
            let geometry = loop {
                ensure!(
                    self.has_window(),
                    "This action needs a window-aware desktop."
                );
                match crate::pointer::current() {
                    Ok(g) => break g,
                    Err(e) if started.elapsed() >= Duration::from_millis(400) => return Err(e),
                    _ => std::thread::sleep(Duration::from_millis(8)),
                }
            };
            ensure!(
                self.has_window() && d.size == geometry.screen && d.origin == Some(geometry.origin),
                "Choose the display with the active window."
            );
        }
        Ok(())
    }
    pub(crate) fn motion(&self, x: u16, y: u16) -> Result<()> {
        let d = self
            .display
            .context("Choose one monitor for pointer playback.")?;
        let [x, y] = d.coordinates(x, y);
        self.check(true)?;
        let bus = zbus::blocking::Connection::from(self.bus.clone());
        bus.call_method(
            Some(self.owner.as_str()),
            ROOT,
            Some(REMOTE),
            "NotifyPointerMotionAbsolute",
            &(&self.remote, Options::new(), d.node, x, y),
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(node: u32, source: u32, size: (i32, i32), count: usize) -> Option<Display> {
        let props = Fields::from([
            ("size".into(), Value::from(size).try_to_owned().ok()?),
            (
                "source_type".into(),
                Value::from(source).try_to_owned().ok()?,
            ),
            (
                "position".into(),
                Value::from((-1920i32, 6i32)).try_to_owned().ok()?,
            ),
        ]);
        let streams = vec![(node, props); count];
        Display::parse(&mut Fields::from([(
            "streams".into(),
            Value::from(streams).try_to_owned().ok()?,
        )]))
    }

    #[test]
    fn motion_stays_in_the_one_approved_logical_display() {
        let size = (1920, 1080);
        let d = offer(7, 1, size, 1).unwrap();
        assert_eq!(d.origin, Some([-1920, 6]));
        assert_eq!(d.coordinates(0, 0), [0., 0.]);
        assert_eq!(d.coordinates(u16::MAX, u16::MAX), [1919., 1079.]);
        for rejected in [
            offer(0, 1, size, 1),
            offer(6, 2, size, 1),
            offer(6, 1, size, 2),
            offer(6, 1, (0, 500), 1),
            offer(6, 1, (-1, 1080), 1),
        ] {
            assert!(rejected.is_none());
        }
    }
}
