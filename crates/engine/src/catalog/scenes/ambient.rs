//! Volatile, opt-in screen color sampling. Only the live effect picker can
//! construct an Area. No screen images are saved, sent or returned to the UI.
use crate::studio::{Program, Rgb, quick::Area};
use anyhow::{Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "linux")]
fn sample(area: Area) -> Result<Option<Rgb>> {
    linux::color(area)
}
#[cfg(target_os = "macos")]
fn sample(area: Area) -> Result<Option<Rgb>> {
    mac::color(area).map(Some)
}
#[cfg(windows)]
fn sample(area: Area) -> Result<Option<Rgb>> {
    windows::color(area).map(Some)
}

#[derive(Default)]
pub(super) struct Ambient {
    sampled: Option<Instant>,
    reported_error: bool,
}
impl Ambient {
    pub(super) fn refresh(&mut self, p: &mut Program) -> Result<()> {
        self.refresh_opt(p, sample)
    }

    #[cfg(test)]
    fn refresh_with(
        &mut self,
        p: &mut Program,
        mut sampler: impl FnMut(Area) -> Result<Rgb>,
    ) -> Result<()> {
        self.refresh_opt(p, |a| sampler(a).map(Some))
    }

    fn refresh_opt(
        &mut self,
        p: &mut Program,
        mut sampler: impl FnMut(Area) -> Result<Option<Rgb>>,
    ) -> Result<()> {
        let Program::Layers(t) = p else { return Ok(()) };
        if self
            .sampled
            .is_some_and(|s| s.elapsed() < Duration::from_millis(150))
        {
            return Ok(());
        }
        let areas: BTreeSet<Area> = t
            .layers
            .iter()
            .filter(|l| l.enabled())
            .filter_map(|l| l.quick.and_then(|q| q.screen))
            .collect();
        if areas.is_empty() {
            return Ok(());
        }
        let mut colors = BTreeMap::new();
        for area in areas {
            match sampler(area) {
                Ok(Some(rgb)) => {
                    self.reported_error = false;
                    colors.insert(area, rgb);
                }
                Ok(None) => {}
                Err(e) => {
                    if !self.reported_error {
                        self.reported_error = true;
                        crate::screencast::record_error(format!(
                            "Ambient screen capture failed. {e:#}"
                        ));
                    }
                }
            }
        }
        for l in t.layers.iter_mut().filter(|l| l.enabled()) {
            if let Some(a) = l.quick.and_then(|q| q.screen)
                && let Some(&rgb) = colors.get(&a)
            {
                for value in l.stops.values_mut() {
                    *value = rgb;
                }
            }
        }
        self.sampled = Some(Instant::now());
        Ok(())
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
#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::{Kind, Layer, Timeline, quick::Live};

    #[test]
    fn three_channels_are_averaged_separately() {
        assert!(mean(std::iter::empty()).is_err());
        assert_eq!(
            mean([[10, 20, 30], [20, 40, 50]].into_iter()).unwrap(),
            [15, 30, 40]
        );
    }

    #[test]
    fn capture_failure_reports_once_and_preserves_previous_color() -> Result<()> {
        let _ = crate::screencast::take_error();
        let mut layer = Layer::new(Kind::Static, 120_000);
        layer.quick = Some(Live {
            screen: Some(Area([0, 0, 100, 100])),
            random: false,
        });
        layer.stops = BTreeMap::from([(0, [0; 3]), (1000, [0; 3])]);
        let mut program = Program::Layers(Timeline {
            level: 100,
            length: 120_000,
            layers: vec![layer],
            ..Default::default()
        });
        let mut ambient = Ambient::default();

        ambient.refresh_with(&mut program, |_| Ok([12, 34, 56]))?;
        let Program::Layers(t) = &program else {
            unreachable!()
        };
        assert!(t.layers[0].stops.values().all(|&c| c == [12, 34, 56]));
        assert_eq!(crate::screencast::take_error(), None);

        ambient.sampled = Some(Instant::now() - Duration::from_millis(200));
        ambient.refresh_with(&mut program, |_| {
            Err(anyhow::anyhow!("Desktop permission denied or cancelled."))
        })?;
        let Program::Layers(t) = &program else {
            unreachable!()
        };
        assert!(t.layers[0].stops.values().all(|&c| c == [12, 34, 56]));
        assert_eq!(
            crate::screencast::take_error().as_deref(),
            Some("Ambient screen capture failed. Desktop permission denied or cancelled.")
        );

        ambient.sampled = Some(Instant::now() - Duration::from_millis(200));
        ambient.refresh_with(&mut program, |_| {
            Err(anyhow::anyhow!("Desktop permission denied or cancelled."))
        })?;
        let Program::Layers(t) = &program else {
            unreachable!()
        };
        assert!(t.layers[0].stops.values().all(|&c| c == [12, 34, 56]));
        assert_eq!(crate::screencast::take_error(), None);
        Ok(())
    }
}
