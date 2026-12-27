//! A small in-memory image of the selected screen region for an explicit
//! screen preview. Pixels stay in memory and are never saved.

pub const MAX_W: u32 = 256;
pub const MAX_H: u32 = 144;

/// One bounded RGB image of a screen region. Never saved.
#[derive(Clone, PartialEq, Eq)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl std::fmt::Debug for Thumbnail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Thumbnail")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

impl Thumbnail {
    pub fn valid(&self) -> bool {
        (1..=MAX_W).contains(&self.width)
            && (1..=MAX_H).contains(&self.height)
            && self.rgb.len() == (self.width * self.height * 3) as usize
    }
}

/// Largest size that fits `rect_w` x `rect_h` into `max_w` x `max_h` without
/// changing the aspect ratio and without upscaling. Zero if either side is zero.
pub fn fit(rect_w: u32, rect_h: u32, max_w: u32, max_h: u32) -> [u32; 2] {
    if rect_w == 0 || rect_h == 0 || max_w == 0 || max_h == 0 {
        return [0, 0];
    }
    if rect_w <= max_w && rect_h <= max_h {
        [rect_w, rect_h]
    } else if u64::from(rect_w) * u64::from(max_h) >= u64::from(rect_h) * u64::from(max_w) {
        let height = (((u64::from(rect_h) * u64::from(max_w) + u64::from(rect_w) / 2)
            / u64::from(rect_w)) as u32)
            .clamp(1, max_h);
        [max_w, height]
    } else {
        let width = (((u64::from(rect_w) * u64::from(max_h) + u64::from(rect_h) / 2)
            / u64::from(rect_h)) as u32)
            .clamp(1, max_w);
        [width, max_h]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_aspect_and_never_upscales() {
        assert_eq!(fit(5120, 2160, MAX_W, MAX_H), [256, 108]);
        assert_eq!(fit(2160, 5120, MAX_W, MAX_H), [61, 144]);
        assert_eq!(fit(1080, 1920, MAX_W, MAX_H), [81, 144]);
        assert_eq!(fit(64, 48, MAX_W, MAX_H), [64, 48]);
        assert_eq!(fit(256, 144, MAX_W, MAX_H), [256, 144]);
        // Odd sizes round to the nearest pixel and stay inside the limit.
        assert_eq!(fit(1001, 777, MAX_W, MAX_H), [186, 144]);
        assert_eq!(fit(777, 1001, MAX_W, MAX_H), [112, 144]);
        // Extreme aspect ratios never collapse to zero height or width.
        assert_eq!(fit(100000, 1, MAX_W, MAX_H), [256, 1]);
        assert_eq!(fit(1, 100000, MAX_W, MAX_H), [1, 144]);
        assert_eq!(fit(0, 100, MAX_W, MAX_H), [0, 0]);
        assert_eq!(fit(100, 0, MAX_W, MAX_H), [0, 0]);
        assert_eq!(fit(100, 100, 0, MAX_H), [0, 0]);
        assert_eq!(fit(100, 100, MAX_W, 0), [0, 0]);
        for (w, h) in [(5120, 2160), (1001, 777), (777, 1001), (1920, 1200)] {
            let [pw, ph] = fit(w, h, MAX_W, MAX_H);
            assert!(pw <= MAX_W && ph <= MAX_H && pw > 0 && ph > 0);
            let aspect = u64::from(pw) * u64::from(h);
            let expected = u64::from(ph) * u64::from(w);
            assert!(aspect.abs_diff(expected) <= u64::from(w.max(h)));
        }
    }
}
