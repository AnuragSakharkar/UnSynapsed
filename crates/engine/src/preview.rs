//! Pure preview-frame geometry shared by screen capture backends.
//! A preview is a small RGB image of a screen area for the region picker and
//! is never saved.

pub const PREVIEW_MAX_W: u32 = 256;
pub const PREVIEW_MAX_H: u32 = 144;

/// A small RGB image of a screen area for the region picker. Never saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewFrame {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// Largest size that fits `rect_w`×`rect_h` into `max_w`×`max_h` without
/// changing the aspect ratio and without upscaling. Zero if either side is zero.
pub fn fit_preview_size(rect_w: u32, rect_h: u32, max_w: u32, max_h: u32) -> [u32; 2] {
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
