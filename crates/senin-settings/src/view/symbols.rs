use senin_ui::{Area, Canvas};

use super::Page;

const WHITE: u32 = 0xffffff;

pub(super) fn category(canvas: &mut Canvas<'_>, kind: usize, x: f32, y: f32) {
    let color = match kind {
        0 => 0x167fee,
        1 => 0x168db9,
        _ => 0xd0494d,
    };
    let rect = |left, top, w, h| Area::new(x + left, y + top, w, h);
    canvas.fill(rect(0., 0., 24., 24.), 6., color);
    match kind {
        0 => {
            canvas.outline_alpha(rect(4., 4., 16., 16.), 8., WHITE, 255);
            canvas.outline_alpha(rect(8., 4., 8., 16.), 4., WHITE, 255);
            canvas.fill(rect(4., 11.5, 16., 1.), 0., WHITE);
        }
        1 => {
            canvas.outline_alpha(rect(4., 6., 16., 12.), 2., WHITE, 255);
            canvas.stroke(
                &[(x + 4.5, y + 7.), (x + 12., y + 13.), (x + 19.5, y + 7.)],
                WHITE,
            );
        }
        _ => {
            canvas.fill(rect(6., 4., 12., 16.), 1.8, WHITE);
            canvas.fill(rect(8., 8., 8., 1.), 0., color);
            canvas.fill(rect(8., 11., 8., 1.), 0., color);
            canvas.fill(rect(8., 14., 5., 1.), 0., color);
        }
    }
}

pub(super) fn search(canvas: &mut Canvas<'_>, x: f32, y: f32, color: u32) {
    canvas.outline_alpha(Area::new(x - 5.0, y - 5.0, 10.0, 10.0), 5.0, color, 255);
    canvas.stroke(&[(x + 3.2, y + 3.2), (x + 6.0, y + 6.0)], color);
}

pub(super) fn badge(canvas: &mut Canvas<'_>, page: Page, x: f32, y: f32) {
    badge_at(canvas, page, x, y, 21.);
}

pub(super) fn badge_at(canvas: &mut Canvas<'_>, page: Page, x: f32, y: f32, size: f32) {
    let color = match page {
        Page::Input => 0x7554cb,
        Page::Shortcuts => 0x575ecb,
        Page::General | Page::Desktop => 0x8c8d92,
        Page::Bluetooth => 0x107ff1,
        Page::Printers => 0x687d98,
        Page::Defaults => 0x7754d7,
        Page::Storage => 0x148b82,
        Page::Region => 0x188aba,
        Page::Users => 0x5367cf,
        Page::Appearance => 0x171719,
        Page::Displays | Page::Account => 0x1183f5,
    };
    let s = size / 21.;
    canvas.fill(Area::new(x, y, size, size), 5.5 * s, color);
    let area = |left, top, w, h| Area::new(x + s * left, y + s * top, s * w, s * h);
    let line = |canvas: &mut Canvas<'_>, points: &[(f32, f32)]| {
        let points: Vec<_> = points
            .iter()
            .map(|&(left, top)| (x + s * left, y + s * top))
            .collect();
        canvas.stroke(&points, WHITE);
    };
    match page {
        Page::Users => {
            for dx in [4., 11.] {
                canvas.fill(area(dx + 0.5, 4.5, 5., 5.), 2.5 * s, WHITE);
                canvas.fill(area(dx - 0.5, 10.5, 7., 5.5), 2.6 * s, WHITE);
            }
        }
        Page::Region => {
            canvas.outline_alpha(area(3.5, 3.5, 14., 14.), 7. * s, WHITE, 255);
            canvas.outline_alpha(area(7., 3.5, 7., 14.), 3.5 * s, WHITE, 255);
            line(canvas, &[(4., 10.5), (17., 10.5)]);
        }
        Page::Shortcuts => {
            for dx in [4., 12.5] {
                for dy in [4., 12.5] {
                    canvas.outline_alpha(area(dx, dy, 4.5, 4.5), 2., WHITE, 255);
                }
            }
            canvas.outline_alpha(area(8.5, 8.5, 4., 4.), 0., WHITE, 255);
        }
        Page::Input => {
            canvas.outline_alpha(area(3.0, 5.5, 15.0, 10.0), 2.0, WHITE, 255);
            for row in [8.0, 10.3] {
                for col in 0..5 {
                    canvas.fill(area(5.1 + 2.35 * col as f32, row, 1.3, 1.3), 0.3, WHITE);
                }
            }
            canvas.fill(area(7.0, 12.7, 7.0, 1.1), 0.4, WHITE);
        }
        Page::General => {
            canvas.outline_alpha(area(5.8, 5.8, 9.4, 9.4), 4.7, WHITE, 255);
            canvas.outline_alpha(area(8.5, 8.5, 4.0, 4.0), 2.0, WHITE, 255);
            for i in 0..8 {
                let angle = i as f32 * std::f32::consts::FRAC_PI_4;
                let (sine, cosine) = angle.sin_cos();
                line(
                    canvas,
                    &[
                        (10.5 + 4.5 * cosine, 10.5 + 4.5 * sine),
                        (10.5 + 6.1 * cosine, 10.5 + 6.1 * sine),
                    ],
                );
            }
        }
        Page::Appearance => {
            canvas.outline_alpha(area(4.5, 4.5, 12.0, 12.0), 6.0, WHITE, 255);
            for (dx, dy) in [
                (7.1, 8.0),
                (9.5, 6.6),
                (12.6, 7.6),
                (6.8, 11.0),
                (10.2, 13.0),
            ] {
                canvas.fill(area(dx, dy, 1.7, 1.7), 0.85, WHITE);
            }
            canvas.fill(area(12.5, 12.0, 4.0, 4.0), 1.5, color);
        }
        Page::Bluetooth => {
            line(
                canvas,
                &[
                    (6., 6.5),
                    (14., 14.),
                    (10., 17.5),
                    (10., 3.5),
                    (14., 7.),
                    (6., 14.5),
                ],
            );
        }
        Page::Printers => {
            canvas.fill(area(6., 3.5, 9., 3.5), 0.6 * s, WHITE);
            canvas.outline_alpha(area(3.5, 7., 14., 7.), 1.8 * s, WHITE, 255);
            canvas.fill(area(5., 11., 11., 5.), 0., color);
            canvas.fill(area(6., 11.5, 9., 6.), 0.7 * s, WHITE);
            canvas.fill(area(14., 8.5, 1.5, 1.5), 0.75 * s, WHITE);
            canvas.fill(area(7.5, 13.5, 6., 0.8), 0., color);
            canvas.fill(area(7.5, 15.2, 4., 0.8), 0., color);
        }
        Page::Defaults => {
            for (dx, dy) in [(4., 4.), (11.5, 4.), (4., 11.5)] {
                canvas.fill(area(dx, dy, 5.5, 5.5), 1.5 * s, WHITE);
            }
            line(canvas, &[(11.7, 14.3), (14., 16.6), (18., 11.8)]);
        }
        Page::Storage => {
            line(canvas, &[(3.5, 12.), (6., 5.), (15., 5.), (17.5, 12.)]);
            canvas.outline_alpha(area(3.5, 11., 14., 5.5), 1.8 * s, WHITE, 255);
            canvas.fill(area(13.5, 12.8, 1.9, 1.9), s, WHITE);
        }
        Page::Desktop => {
            canvas.outline_alpha(area(4.6, 5.0, 11.8, 11.2), 1.2, WHITE, 255);
            line(canvas, &[(5.4, 8.0), (15.6, 8.0)]);
            line(canvas, &[(9.0, 8.6), (9.0, 15.0)]);
        }
        Page::Displays => {
            canvas.outline_alpha(area(7.5, 7.5, 6.0, 6.0), 3.0, WHITE, 255);
            for i in 0..8 {
                let angle = i as f32 * std::f32::consts::FRAC_PI_4;
                let (sine, cosine) = angle.sin_cos();
                line(
                    canvas,
                    &[
                        (10.5 + 4.5 * cosine, 10.5 + 4.5 * sine),
                        (10.5 + 6.0 * cosine, 10.5 + 6.0 * sine),
                    ],
                );
            }
        }
        Page::Account => unreachable!(),
    }
}
