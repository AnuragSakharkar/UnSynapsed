use super::*;
use std::ffi::c_void;
type Ref = *mut c_void;
#[repr(C)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGMainDisplayID() -> u32;
    fn CGDisplayBounds(d: u32) -> Rect;
    fn CGDisplayCreateImageForRect(d: u32, rect: Rect) -> Ref;
    fn CGColorSpaceCreateDeviceRGB() -> Ref;
    fn CGBitmapContextCreate(
        data: Ref,
        w: usize,
        h: usize,
        bits: usize,
        stride: usize,
        space: Ref,
        flags: u32,
    ) -> Ref;
    fn CGContextDrawImage(ctx: Ref, rect: Rect, image: Ref);
    fn CGColorSpaceRelease(c: Ref);
    fn CGImageRelease(i: Ref);
    fn CGContextRelease(ctx: Ref);
}
pub(super) fn color(area: Area, grid: Option<&mut Grid>) -> Result<Rgb> {
    const W: usize = WIDTH;
    const H: usize = HEIGHT;
    unsafe {
        ensure!(
            CGPreflightScreenCaptureAccess(),
            "Allow Screen Recording for UnSynapsed in Privacy & Security to use Ambient."
        );
        let d = CGMainDisplayID();
        let bounds = CGDisplayBounds(d);
        let [x, y, w, h] = area.rect(bounds.w as u32, bounds.h as u32)?.map(f64::from);
        let image = CGDisplayCreateImageForRect(d, Rect { x, y, w, h });
        ensure!(
            !image.is_null(),
            "The display does not allow Ambient to read that region."
        );
        let space = CGColorSpaceCreateDeviceRGB();
        if space.is_null() {
            CGImageRelease(image);
            anyhow::bail!("Missing RGB color space")
        }
        let mut rgba = [[0u8; 4]; W * H];
        let ctx = CGBitmapContextCreate(rgba.as_mut_ptr().cast(), W, H, 8, W * 4, space, 0x4001);
        CGColorSpaceRelease(space);
        if !ctx.is_null() {
            CGContextDrawImage(
                ctx,
                Rect {
                    x: 0.,
                    y: 0.,
                    w: W as f64,
                    h: H as f64,
                },
                image,
            );
            CGContextRelease(ctx);
        }
        CGImageRelease(image);
        ensure!(
            !ctx.is_null(),
            "Unable to read RGB values from this display."
        );
        if let Some(grid) = grid {
            for (tile, pixel) in grid.0.iter_mut().zip(&rgba) {
                *tile = [pixel[0], pixel[1], pixel[2]];
            }
        }
        mean(rgba.iter().map(|p| [p[0], p[1], p[2]]))
    }
}

pub(super) fn preview_snapshot(area: Area) -> Result<PreviewFrame> {
    unsafe {
        ensure!(
            CGPreflightScreenCaptureAccess(),
            "Allow Screen Recording for UnSynapsed in Privacy & Security to use Ambient."
        );
        let d = CGMainDisplayID();
        let bounds = CGDisplayBounds(d);
        let [x, y, w, h] = area.rect(bounds.w as u32, bounds.h as u32)?;
        let image = CGDisplayCreateImageForRect(
            d,
            Rect {
                x: f64::from(x),
                y: f64::from(y),
                w: f64::from(w),
                h: f64::from(h),
            },
        );
        ensure!(
            !image.is_null(),
            "The display does not allow Ambient to read that region."
        );
        let [pw, ph] = fit_preview_size(w, h, PREVIEW_MAX_W, PREVIEW_MAX_H);
        ensure!(
            pw > 0 && ph > 0,
            "Could not read the selected screen region."
        );
        let space = CGColorSpaceCreateDeviceRGB();
        if space.is_null() {
            CGImageRelease(image);
            anyhow::bail!("Missing RGB color space")
        }
        let mut rgba = vec![[0u8; 4]; (pw * ph) as usize];
        let ctx = CGBitmapContextCreate(
            rgba.as_mut_ptr().cast(),
            pw as usize,
            ph as usize,
            8,
            pw as usize * 4,
            space,
            0x4001,
        );
        CGColorSpaceRelease(space);
        if !ctx.is_null() {
            CGContextDrawImage(
                ctx,
                Rect {
                    x: 0.,
                    y: 0.,
                    w: f64::from(pw),
                    h: f64::from(ph),
                },
                image,
            );
            CGContextRelease(ctx);
        }
        CGImageRelease(image);
        ensure!(
            !ctx.is_null(),
            "Unable to read RGB values from this display."
        );
        let mut rgb = Vec::with_capacity((pw * ph * 3) as usize);
        for p in &rgba {
            rgb.extend_from_slice(&[p[0], p[1], p[2]]);
        }
        Ok(PreviewFrame {
            width: pw,
            height: ph,
            rgb,
        })
    }
}
