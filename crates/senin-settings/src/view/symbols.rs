use senin_ui::{Area, Canvas};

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
