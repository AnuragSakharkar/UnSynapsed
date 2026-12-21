//! Windows maps both standard grab icons to its four-way move arrow.
//! Use a native bitmap for the grip, with a fixed hotspot in the palm.
use super::*;

// Outlines in a 24-point square. Draw the fingers and thumb as part of
// the silhouette so the wrist stays in the same place between states.
type Point = (f32, f32);
#[rustfmt::skip]
const OPEN: &[Point] = &[
    (9.,22.),(9.,20.3),(6.9,18.3),(2.,12.8),(1.8,11.6),(2.4,10.8),(3.4,10.5),
    (4.5,10.8),(7.,13.),(4.7,5.8),(4.9,4.7),(5.8,4.),(6.9,4.),(7.8,4.8),(10.,10.4),
    (9.6,3.2),(10.,2.2),(10.9,1.7),(12.,1.8),(12.9,2.6),(13.4,10.),
    (14.8,4.),(15.4,3.1),(16.5,2.9),(17.5,3.4),(17.9,4.4),(16.8,11.),
    (19.4,6.8),(20.3,6.3),(21.4,6.6),(22.,7.5),(21.8,8.6),(19.7,14.),
    (19.2,17.),(17.5,20.2),(17.5,22.),(9.,22.)
];
#[rustfmt::skip]
const CLOSED: &[Point] = &[
    (9.,22.),(9.,20.),(6.,16.8),(3.7,13.),(3.7,11.2),(4.5,10.4),(5.6,10.4),
    (6.9,11.7),(7.4,13.2),(6.4,10.),(6.6,8.6),(7.6,7.8),(9.1,7.8),(10.1,8.6),
    (10.4,11.2),(10.1,8.6),(10.6,7.5),(11.5,7.),(12.8,7.),(13.8,7.6),(14.,8.6),
    (14.,11.),(14.,8.6),(14.9,7.9),(16.3,7.9),(17.5,8.7),(17.6,9.8),(17.4,11.8),
    (17.6,9.8),(18.6,9.2),(19.8,9.5),(20.5,10.5),(20.1,15.6),
    (19.2,17.6),(17.5,20.),(17.5,22.),(9.,22.)
];

fn raster(path: &[Point], size: u16) -> CustomCursorImage {
    let edges: Vec<_> = path
        .windows(2)
        .map(|w| {
            let a = pos2(w[0].0, w[0].1);
            let d = pos2(w[1].0, w[1].1) - a;
            (a, d, 1. / d.length_sq())
        })
        .collect();
    let mut rgba = Vec::with_capacity(size as usize * size as usize * 4);
    for y in 0..size {
        for x in 0..size {
            let mut coverage = 0u32;
            let mut white = 0;
            // Sample the inside and the dark contour separately for straight RGBA.
            for sy in 0..4 {
                for sx in 0..4 {
                    let p = pos2(
                        x as f32 + (sx as f32 + 0.5) / 4.,
                        y as f32 + (sy as f32 + 0.5) / 4.,
                    ) * (24. / size as f32);
                    let mut inside = false;
                    let mut border = false;
                    for &(a, d, inv) in &edges {
                        let v = p - a;
                        if (v - d * (v.dot(d) * inv).clamp(0., 1.)).length_sq() <= 0.65 * 0.65 {
                            border = true;
                            break;
                        }
                        if (a.y > p.y) != (a.y + d.y > p.y) && v.x < d.x * v.y / d.y {
                            inside = !inside;
                        }
                    }
                    coverage += u32::from(inside || border);
                    white += u32::from(inside && !border);
                }
            }
            let gray = (16 + 239 * white / coverage.max(1)) as u8;
            rgba.extend([gray, gray, gray, ((coverage * 255 + 8) / 16) as u8]);
        }
    }
    CustomCursorImage {
        rgba: rgba.into(),
        size: [size; 2],
        hotspot: [size / 2; 2],
    }
}

pub(super) fn show(ctx: &Context, closed: bool) {
    let size = (24. * ctx.native_pixels_per_point().unwrap_or(1.))
        .round()
        .clamp(24., 72.) as u16;
    let id = Id::new(("timeline-hand", size, closed));
    let image = ctx.data_mut(|data| {
        data.get_temp_mut_or_insert_with(id, || raster(if closed { CLOSED } else { OPEN }, size))
            .clone()
    });
    // The symbolic icon is only used by backends without bitmap support.
    ctx.set_cursor_icon(if closed {
        CursorIcon::Grabbing
    } else {
        CursorIcon::Grab
    });
    ctx.set_cursor_image(Some(image));
}
