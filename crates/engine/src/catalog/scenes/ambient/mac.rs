use super::*;
use crate::screencast::frame::{
    DeviceRect, FrameView, PixelFormat, Rect as FrameRect, SamplePlan, Transform,
};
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

const W: usize = 40;
const H: usize = 24;

fn grab_rgba(area: Area) -> Result<[[u8; 4]; W * H]> {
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
        Ok(rgba)
    }
}

pub(super) fn color(area: Area, slice: Option<CanvasSlice>) -> Result<Rgb> {
    let rgba = grab_rgba(area)?;
    let Some(slice) = slice else {
        return mean(rgba.iter().map(|p| [p[0], p[1], p[2]]));
    };
    let (w, h) = (W as u32, H as u32);
    let stride = w * 4;
    let view = FrameView::new(
        rgba.as_flattened(),
        w,
        h,
        stride,
        PixelFormat::Rgbx,
        Transform::Normal,
    )?;
    let full = FrameRect { x: 0, y: 0, w, h };
    match slice.sub_rect(full) {
        Some(sub) => view.mean_rect(sub),
        None => Ok([0; 3]),
    }
}

pub(super) fn cells(
    area: Area,
    layout: &Layout,
    slice: Option<CanvasSlice>,
) -> Result<Vec<(u16, Rgb)>> {
    let rgba = grab_rgba(area)?;
    let (w, h) = (W as u32, H as u32);
    let stride = w * 4;
    let view = FrameView::new(
        rgba.as_flattened(),
        w,
        h,
        stride,
        PixelFormat::Rgbx,
        Transform::Normal,
    )?;
    let full = FrameRect { x: 0, y: 0, w, h };
    let dev = slice.map_or_else(|| DeviceRect::from_rect(full), |s| s.device_rect(full));
    let plan = SamplePlan::build(layout, full, dev, w, h, stride, Transform::Normal);
    let mut out = Vec::new();
    plan.apply(&view, None, &mut out);
    Ok(out)
}
