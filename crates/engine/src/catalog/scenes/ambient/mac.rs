use super::*;
use crate::screencast::frame::{
    DeviceRect, FrameView, PREVIEW_MAX_H, PREVIEW_MAX_W, PixelFormat, PreviewFrame,
    Rect as FrameRect, SamplePlan, Transform, fit_preview_size,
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

fn grab_rgba_sized(area: Area, target: Option<(usize, usize)>) -> Result<(u32, u32, Vec<u8>)> {
    unsafe {
        ensure!(
            CGPreflightScreenCaptureAccess(),
            "Allow Screen Recording for UnSynapsed in Privacy & Security to use Ambient."
        );
        let d = CGMainDisplayID();
        let bounds = CGDisplayBounds(d);
        ensure!(
            bounds.w >= 1. && bounds.h >= 1.,
            "The display does not allow Ambient to read that region."
        );
        let rect_px = area.rect(bounds.w as u32, bounds.h as u32)?;
        let (dw, dh) = match target {
            Some((tw, th)) => (tw, th),
            None => {
                let [pw, ph] =
                    fit_preview_size(rect_px[2], rect_px[3], PREVIEW_MAX_W, PREVIEW_MAX_H);
                ensure!(
                    pw > 0 && ph > 0,
                    "Could not read the selected screen region."
                );
                (pw as usize, ph as usize)
            }
        };
        let [x, y, w, h] = rect_px.map(f64::from);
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
        let mut rgba = vec![0u8; dw * dh * 4];
        let ctx = CGBitmapContextCreate(rgba.as_mut_ptr().cast(), dw, dh, 8, dw * 4, space, 0x4001);
        CGColorSpaceRelease(space);
        if !ctx.is_null() {
            CGContextDrawImage(
                ctx,
                Rect {
                    x: 0.,
                    y: 0.,
                    w: dw as f64,
                    h: dh as f64,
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
        Ok((dw as u32, dh as u32, rgba))
    }
}

pub(super) fn color(area: Area, slice: Option<CanvasSlice>) -> Result<Rgb> {
    let (w, h, rgba) = grab_rgba_sized(area, Some((W, H)))?;
    let Some(slice) = slice else {
        return mean(rgba.chunks_exact(4).map(|p| [p[0], p[1], p[2]]));
    };
    let stride = w * 4;
    let view = FrameView::new(&rgba, w, h, stride, PixelFormat::Rgbx, Transform::Normal)?;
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
    let (w, h, rgba) = grab_rgba_sized(area, Some((W, H)))?;
    let stride = w * 4;
    let view = FrameView::new(&rgba, w, h, stride, PixelFormat::Rgbx, Transform::Normal)?;
    let full = FrameRect { x: 0, y: 0, w, h };
    let dev = slice.map_or_else(|| DeviceRect::from_rect(full), |s| s.device_rect(full));
    let plan = SamplePlan::build(layout, full, dev, w, h, stride, Transform::Normal);
    let mut out = Vec::new();
    plan.apply(&view, None, &mut out);
    Ok(out)
}

pub(super) fn preview_snapshot() -> Result<PreviewFrame> {
    let (width, height, rgba) = grab_rgba_sized(Area::FULL, None)?;
    let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
    for p in rgba.chunks_exact(4) {
        rgb.extend_from_slice(&[p[0], p[1], p[2]]);
    }
    Ok(PreviewFrame { width, height, rgb })
}
