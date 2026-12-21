//! The tab strip and missing-photo fallback share the same family glyphs.
//! Shapes use a 24 point view box so a high-DPI window keeps sharp outlines.
use super::*;

impl Artwork {
    pub fn device_symbol(&self, ui: &Ui, family: &str, c: Pos2, size: f32) {
        let k = size / 24.;
        let pos = |x: f32, y: f32| c + vec2(x - 12., y - 12.) * k;
        let p = ui.painter();
        let ink = Color32::from_gray(213);
        let pen = Stroke::new(1.85 * k, ink);
        let ring = |x, y, r: f32| {
            p.circle_stroke(pos(x, y), r * k, pen);
        };
        let dot = |x, y, r: f32| {
            p.circle_filled(pos(x, y), r * k, ink);
        };
        let line = |coords: &[(i8, i8)]| {
            p.add(eframe::egui::Shape::line(
                coords
                    .iter()
                    .map(|&(x, y)| pos(x.into(), y.into()))
                    .collect(),
                pen,
            ));
        };
        let outline = |x, y, w: f32, h: f32, r: f32| {
            p.rect_stroke(
                Rect::from_min_size(pos(x, y), vec2(w, h) * k),
                (r * k).round() as u8,
                pen,
                eframe::egui::StrokeKind::Middle,
            );
        };
        let grid = |x: f32, y: f32, cols: u8, rows: u8, dx: f32, dy: f32, r: f32| {
            for i in 0..cols {
                for j in 0..rows {
                    dot(x + f32::from(i) * dx, y + f32::from(j) * dy, r);
                }
            }
        };
        match family {
            "Mouse" => self.symbol(ui, "mouse", c, size),
            "Audio" => {
                let points = (0..=20)
                    .map(|i| {
                        let t = i as f32 * std::f32::consts::PI / 20.;
                        pos(12. + 9.5 * t.cos(), 12. - 9.5 * t.sin())
                    })
                    .collect();
                p.add(eframe::egui::Shape::line(points, pen));
                outline(2.5, 11., 5., 9., 2.);
                outline(16.5, 11., 5., 9., 2.);
            }
            "Keyboard" | "Keypad" => {
                outline(1., 5., 22., 14., 2.);
                grid(5., 9., 5, 2, 3.5, 3., 0.9);
                line(&[(7, 16), (17, 16)]);
            }
            "Gamepad" | "Arcade controller" => {
                line(&[
                    (2, 15),
                    (3, 9),
                    (6, 6),
                    (18, 6),
                    (21, 9),
                    (22, 15),
                    (21, 19),
                    (19, 19),
                    (15, 15),
                    (9, 15),
                    (5, 19),
                    (3, 19),
                    (2, 15),
                ]);
                line(&[(5, 11), (11, 11)]);
                line(&[(8, 8), (8, 14)]);
                dot(15., 12., 1.2);
                dot(18., 10., 1.2);
            }
            "Earbuds" | "Audio earphones" => {
                for x in [6., 18.] {
                    ring(x, 8., 4.2);
                    outline(x - 1.4, 12., 2.8, 8.5, 1.3);
                }
            }
            "Microphone" => {
                outline(8.5, 2., 7., 12., 3.5);
                line(&[
                    (5, 10),
                    (5, 13),
                    (8, 17),
                    (12, 18),
                    (16, 17),
                    (19, 13),
                    (19, 10),
                ]);
                line(&[(12, 18), (12, 22)]);
                line(&[(8, 22), (16, 22)]);
            }
            "Speaker" => {
                outline(5., 1.5, 14., 21., 2.);
                ring(12., 14.7, 4.);
                dot(12., 6., 1.5);
            }
            "Monitor" | "Laptop" | "Iot key light" => {
                let laptop = family == "Laptop";
                let l = if laptop { 3. } else { 1.5 };
                outline(l, 4., 24. - l * 2., 13., 2.);
                if !laptop {
                    line(&[(12, 17), (12, 21)]);
                    line(&[(6, 21), (18, 21)]);
                } else {
                    line(&[(1, 20), (23, 20)]);
                }
            }
            "Camera" | "Game capture card" => {
                outline(1., 4.5, 22., 13., 4.);
                ring(12., 11., 4.);
                dot(19., 9., 1.);
                line(&[(12, 18), (12, 21)]);
                line(&[(6, 21), (18, 21)]);
            }
            "Mouse mat" => {
                outline(1., 4., 22., 16., 3.);
                outline(12., 7., 7., 10., 3.5);
                line(&[(15, 7), (15, 11)]);
            }
            "Mixer" => {
                for (x, y) in [(4, 9), (12, 15), (20, 7)] {
                    line(&[(x, 3), (x, y - 3)]);
                    line(&[(x, y + 3), (x, 21)]);
                    ring(x.into(), y.into(), 2.5);
                }
            }
            "Mainboard" | "Argb controller" => {
                outline(5., 5., 14., 14., 2.);
                outline(9., 9., 6., 6., 1.);
                for i in [8, 12, 16] {
                    line(&[(i, 2), (i, 5)]);
                    line(&[(2, i), (5, i)]);
                    line(&[(19, i), (22, i)]);
                    line(&[(i, 19), (i, 22)]);
                }
            }
            "Case" | "eGPU" => {
                outline(5., 1.5, 14., 21., 2.);
                line(&[(8, 6), (16, 6)]);
                line(&[(8, 10), (16, 10)]);
                dot(12., 17., 1.8);
            }
            "Stream controller" => {
                outline(1.5, 3.5, 21., 17., 3.);
                grid(6., 8., 4, 3, 4., 4., 1.25);
            }
            "Iot strip" => {
                outline(2., 2., 20., 20., 7.);
                grid(7., 7., 3, 1, 5., 0., 1.3);
                grid(7., 17., 3, 1, 5., 0., 1.3);
                dot(17., 12., 1.3);
                dot(7., 12., 1.3);
            }
            "Hue" | "Iot bulb" | "Iot lamp" => {
                ring(12., 9., 7.1);
                line(&[(8, 18), (16, 18)]);
                line(&[(10, 21), (14, 21)]);
            }
            "Chair" => {
                outline(6., 2., 12., 12., 4.);
                line(&[(3, 12), (3, 17), (21, 17), (21, 12)]);
                line(&[(12, 17), (12, 22)]);
                line(&[(6, 22), (18, 22)]);
            }
            "Fan controller" | "Liquid controller" => {
                ring(12., 12., 10.);
                dot(12., 12., 1.9);
                for i in 0..4 {
                    let a = i as f32 * std::f32::consts::FRAC_PI_2;
                    let at = |d: f32, r: f32| c + vec2((a + d).cos(), (a + d).sin()) * (r * k);
                    p.add(eframe::egui::Shape::convex_polygon(
                        vec![at(0., 1.), at(-0.2, 6.), at(0.4, 8.), at(0.8, 6.)],
                        ink,
                        Stroke::NONE,
                    ));
                }
            }
            "Receiver" => {
                outline(6., 9., 12., 13., 2.);
                outline(8., 2., 8., 7., 0.);
                dot(12., 16., 1.7);
            }
            _ => self.symbol(ui, "usb", c, size),
        }
    }
}
