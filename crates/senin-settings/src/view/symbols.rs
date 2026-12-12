use senin_ui::{Area, Canvas};

use super::Page;

const WHITE: u32 = 0xffffff;

pub(super) fn search(canvas: &mut Canvas<'_>, x: f32, y: f32, color: u32) {
    canvas.outline_alpha(Area::new(x - 5.0, y - 5.0, 10.0, 10.0), 5.0, color, 255);
    canvas.stroke(&[(x + 3.2, y + 3.2), (x + 6.0, y + 6.0)], color);
}

pub(super) fn badge(canvas: &mut Canvas<'_>, page: Page, x: f32, y: f32) {
    let color = match page {
        Page::Input | Page::Shortcuts => 0x7554cb,
        Page::General
        | Page::Bluetooth
        | Page::Printers
        | Page::Defaults
        | Page::Storage
        | Page::Desktop => 0x8c8d92,
        Page::Appearance => 0x171719,
        Page::Displays | Page::Account => 0x1183f5,
    };
    canvas.fill(Area::new(x, y, 21.0, 21.0), 6.0, color);
    let area = |left, top, w, h| Area::new(x + left, y + top, w, h);
    let line = |canvas: &mut Canvas<'_>, points: &[(f32, f32)]| {
        let points: Vec<_> = points
            .iter()
            .map(|&(left, top)| (x + left, y + top))
            .collect();
        canvas.stroke(&points, WHITE);
    };
    match page {
        Page::Input | Page::Shortcuts => {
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
        Page::Bluetooth | Page::Printers | Page::Defaults | Page::Storage => {
            canvas.outline_alpha(area(4., 4., 13., 13.), 3., WHITE, 255);
            line(canvas, &[(5., 12.), (16., 12.)]);
            canvas.fill(area(12., 13.5, 2., 2.), 1., WHITE);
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
