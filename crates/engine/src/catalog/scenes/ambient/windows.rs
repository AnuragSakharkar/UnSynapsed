use super::*;
use crate::screencast::frame::{
    DeviceRect, FrameView, PREVIEW_MAX_H, PREVIEW_MAX_W, PixelFormat, PreviewFrame, Rect,
    SamplePlan, Transform, fit_preview_size,
};
use std::ptr::null_mut;
use windows_sys::Win32::{
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN},
};

const W: i32 = 40;
const H: i32 = 24;

fn grab_bgrx_sized(a: Area, target: Option<(i32, i32)>) -> Result<(u32, u32, Vec<u8>)> {
    // The source DC belongs to this thread. Downscale straight into a tiny
    // 32-bit DIB and finish all GDI work before touching its memory.
    unsafe {
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        ensure!(sw > 0 && sh > 0, "Couldn’t read the primary display.");
        let rect_px = a.rect(sw as u32, sh as u32)?;
        let (dw, dh) = match target {
            Some((tw, th)) => (tw, th),
            None => {
                let [pw, ph] =
                    fit_preview_size(rect_px[2], rect_px[3], PREVIEW_MAX_W, PREVIEW_MAX_H);
                ensure!(
                    pw > 0 && ph > 0,
                    "Could not read the selected screen region."
                );
                (pw as i32, ph as i32)
            }
        };
        let [x, y, w, h] = rect_px.map(|n| n as i32);
        let display = GetDC(null_mut());
        ensure!(!display.is_null(), "Couldn’t read the primary display.");
        let dc = CreateCompatibleDC(display);
        let mut data = null_mut();
        let meta = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: dw,
                biHeight: -dh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let dib = CreateDIBSection(display, &meta, DIB_RGB_COLORS, &mut data, null_mut(), 0);
        let result = (|| {
            ensure!(
                !dc.is_null() && !dib.is_null() && !data.is_null(),
                "Couldn’t sample the display."
            );
            let old = SelectObject(dc, dib);
            ensure!(
                !old.is_null() && old as isize != -1,
                "Display sampling failed"
            );
            let ready = SetStretchBltMode(dc, HALFTONE) != 0
                && SetBrushOrgEx(dc, 0, 0, null_mut()) != 0
                && StretchBlt(dc, 0, 0, dw, dh, display, x, y, w, h, SRCCOPY) != 0
                && GdiFlush() != 0;
            SelectObject(dc, old);
            ensure!(
                ready,
                "Ambient couldn’t read this screen. Try again on your normal desktop."
            );
            let bytes = std::slice::from_raw_parts(data.cast::<u8>(), (dw * dh * 4) as usize);
            Ok((dw as u32, dh as u32, bytes.to_vec()))
        })();
        if !dc.is_null() {
            DeleteDC(dc);
        }
        if !dib.is_null() {
            DeleteObject(dib);
        }
        ReleaseDC(null_mut(), display);
        result
    }
}

pub(super) fn color(a: Area, slice: Option<CanvasSlice>) -> Result<Rgb> {
    let (w, h, bytes) = grab_bgrx_sized(a, Some((W, H)))?;
    let Some(slice) = slice else {
        return mean(bytes.chunks_exact(4).map(|p| [p[2], p[1], p[0]]));
    };
    let stride = w * 4;
    let view = FrameView::new(&bytes, w, h, stride, PixelFormat::Bgrx, Transform::Normal)?;
    let full = Rect { x: 0, y: 0, w, h };
    match slice.sub_rect(full) {
        Some(sub) => view.mean_rect(sub),
        None => Ok([0; 3]),
    }
}

pub(super) fn cells(
    a: Area,
    layout: &Layout,
    slice: Option<CanvasSlice>,
) -> Result<Vec<(u16, Rgb)>> {
    let (w, h, bytes) = grab_bgrx_sized(a, Some((W, H)))?;
    let stride = w * 4;
    let view = FrameView::new(&bytes, w, h, stride, PixelFormat::Bgrx, Transform::Normal)?;
    let full = Rect { x: 0, y: 0, w, h };
    let dev = slice.map_or_else(|| DeviceRect::from_rect(full), |s| s.device_rect(full));
    let plan = SamplePlan::build(layout, full, dev, w, h, stride, Transform::Normal);
    let mut out = Vec::new();
    plan.apply(&view, None, &mut out);
    Ok(out)
}

pub(super) fn preview_snapshot() -> Result<PreviewFrame> {
    let (width, height, bytes) = grab_bgrx_sized(Area::FULL, None)?;
    let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
    for p in bytes.chunks_exact(4) {
        rgb.extend_from_slice(&[p[2], p[1], p[0]]);
    }
    Ok(PreviewFrame { width, height, rgb })
}
