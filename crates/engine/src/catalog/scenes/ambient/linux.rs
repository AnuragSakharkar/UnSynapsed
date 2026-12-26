use super::*;
use crate::screencast::frame::{
    DeviceRect, FrameView, PREVIEW_MAX_H, PREVIEW_MAX_W, PixelFormat, PreviewFrame, Rect,
    SamplePlan, Transform, fit_preview_size,
};
use anyhow::Context;
use x11rb::{
    connection::Connection,
    protocol::{
        randr::ConnectionExt as _,
        xproto::{ConnectionExt as _, ImageFormat, ImageOrder},
    },
};

fn grab_x11_rgbx(area: Area) -> Result<(u32, u32, Vec<u8>)> {
    ensure!(
        !crate::foreground::LINUX_SESSION.wayland,
        "Ambient requires access to the display. Choose an X11 session to use this effect."
    );
    let display = std::env::var("DISPLAY").unwrap_or_default();
    ensure!(
        display.starts_with(':') || display.starts_with("unix:"),
        "Ambient requires a local display."
    );
    let (c, index) = x11rb::connect(None).context("Ambient requires a local X11 desktop.")?;
    let setup = c.setup();
    let root = &setup.roots[index];
    let view = root
        .allowed_depths
        .iter()
        .flat_map(|m| m.visuals.iter())
        .find(|v| v.visual_id == root.root_visual)
        .context("Cannot read the desktop colors")?;
    let masks = [view.red_mask, view.green_mask, view.blue_mask];
    ensure!(
        masks.iter().all(|m| *m != 0)
            && setup
                .pixmap_formats
                .iter()
                .any(|f| f.depth == root.root_depth && f.bits_per_pixel == 32),
        "This screen uses an unsupported pixel format."
    );
    let info = c.randr_get_monitors(root.root, true)?.reply()?;
    let monitor = info
        .monitors
        .iter()
        .find(|m| m.primary)
        .or_else(|| info.monitors.first())
        .context("No monitor connected")?;
    let [x, y, w, h] = area.rect(monitor.width.into(), monitor.height.into())?;
    let x = i32::from(monitor.x) + x as i32;
    let y = i32::from(monitor.y) + y as i32;
    ensure!(
        x >= 0
            && y >= 0
            && x + w as i32 <= root.width_in_pixels.into()
            && y + h as i32 <= root.height_in_pixels.into(),
        "Selected region outside the desktop"
    );
    // Only read evenly spaced scan lines inside the chosen region.
    let rows = h.min(24);
    let mut requests = Vec::new();
    for i in 0..rows {
        requests.push(c.get_image(
            ImageFormat::Z_PIXMAP,
            root.root,
            x.try_into()?,
            (y + ((2 * i + 1) * h / (rows * 2)) as i32).try_into()?,
            w as u16,
            1,
            u32::MAX,
        )?);
    }
    c.flush()?;
    let mut rgbx = Vec::with_capacity((rows as usize) * (w as usize) * 4);
    for req in requests {
        let r = req.reply()?;
        ensure!(
            r.depth == root.root_depth && r.data.len() == w as usize * 4,
            "Display changed while sampling"
        );
        for p in r.data.chunks_exact(4) {
            let b = [p[0], p[1], p[2], p[3]];
            let value = if setup.image_byte_order == ImageOrder::LSB_FIRST {
                u32::from_le_bytes(b)
            } else {
                u32::from_be_bytes(b)
            };
            let [rc, gc, bc] = masks.map(|m| ((u64::from(value & m) * 255) / u64::from(m)) as u8);
            rgbx.extend_from_slice(&[rc, gc, bc, 0xff]);
        }
    }
    Ok((w, rows, rgbx))
}

pub(super) fn color(area: Area, slice: Option<CanvasSlice>) -> Result<Rgb> {
    let (w, h, rgbx) = grab_x11_rgbx(area)?;
    let Some(slice) = slice else {
        return mean(rgbx.chunks_exact(4).map(|p| [p[0], p[1], p[2]]));
    };
    let stride = w * 4;
    let view = FrameView::new(&rgbx, w, h, stride, PixelFormat::Rgbx, Transform::Normal)?;
    let full = Rect { x: 0, y: 0, w, h };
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
    let (w, h, rgbx) = grab_x11_rgbx(area)?;
    let stride = w * 4;
    let view = FrameView::new(&rgbx, w, h, stride, PixelFormat::Rgbx, Transform::Normal)?;
    let full = Rect { x: 0, y: 0, w, h };
    let dev = slice.map_or_else(|| DeviceRect::from_rect(full), |s| s.device_rect(full));
    let plan = SamplePlan::build(layout, full, dev, w, h, stride, Transform::Normal);
    let mut out = Vec::new();
    plan.apply(&view, None, &mut out);
    Ok(out)
}

pub(super) fn preview_snapshot() -> Result<PreviewFrame> {
    let display = std::env::var("DISPLAY").unwrap_or_default();
    ensure!(
        display.starts_with(':') || display.starts_with("unix:"),
        "Ambient requires a local display."
    );
    let (c, index) = x11rb::connect(None).context("Ambient requires a local X11 desktop.")?;
    let setup = c.setup();
    let root = &setup.roots[index];
    let view = root
        .allowed_depths
        .iter()
        .flat_map(|m| m.visuals.iter())
        .find(|v| v.visual_id == root.root_visual)
        .context("Cannot read the desktop colors")?;
    let masks = [view.red_mask, view.green_mask, view.blue_mask];
    ensure!(
        masks.iter().all(|m| *m != 0)
            && setup
                .pixmap_formats
                .iter()
                .any(|f| f.depth == root.root_depth && f.bits_per_pixel == 32),
        "This screen uses an unsupported pixel format."
    );
    let info = c.randr_get_monitors(root.root, true)?.reply()?;
    let monitor = info
        .monitors
        .iter()
        .find(|m| m.primary)
        .or_else(|| info.monitors.first())
        .context("No monitor connected")?;
    let w = u32::from(monitor.width);
    let h = u32::from(monitor.height);
    let x = i32::from(monitor.x);
    let y = i32::from(monitor.y);
    ensure!(
        w > 0
            && h > 0
            && x >= 0
            && y >= 0
            && x + w as i32 <= root.width_in_pixels.into()
            && y + h as i32 <= root.height_in_pixels.into(),
        "Selected region outside the desktop"
    );
    let [pw, ph] = fit_preview_size(w, h, PREVIEW_MAX_W, PREVIEW_MAX_H);
    ensure!(
        pw > 0 && ph > 0,
        "Could not read the selected screen region."
    );
    let mut requests = Vec::with_capacity(ph as usize);
    for iy in 0..ph {
        let sy = y + ((2 * u64::from(iy) + 1) * u64::from(h) / (2 * u64::from(ph))) as i32;
        requests.push(c.get_image(
            ImageFormat::Z_PIXMAP,
            root.root,
            x.try_into()?,
            sy.try_into()?,
            w as u16,
            1,
            u32::MAX,
        )?);
    }
    c.flush()?;
    let mut rgb = Vec::with_capacity((pw as usize) * (ph as usize) * 3);
    for req in requests {
        let r = req.reply()?;
        ensure!(
            r.depth == root.root_depth && r.data.len() == w as usize * 4,
            "Display changed while sampling"
        );
        for ix in 0..pw {
            let sx = ((2 * u64::from(ix) + 1) * u64::from(w) / (2 * u64::from(pw))) as usize;
            let off = sx * 4;
            let b = [
                r.data[off],
                r.data[off + 1],
                r.data[off + 2],
                r.data[off + 3],
            ];
            let value = if setup.image_byte_order == ImageOrder::LSB_FIRST {
                u32::from_le_bytes(b)
            } else {
                u32::from_be_bytes(b)
            };
            let [rc, gc, bc] = masks.map(|m| ((u64::from(value & m) * 255) / u64::from(m)) as u8);
            rgb.extend_from_slice(&[rc, gc, bc]);
        }
    }
    Ok(PreviewFrame {
        width: pw,
        height: ph,
        rgb,
    })
}
