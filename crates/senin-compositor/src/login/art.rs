use super::{rect, Clock, Image, Layout, Rectangle, Scene};
use senin_ui::{Area, Canvas, Fonts};
use std::sync::OnceLock;
use tiny_skia::{Paint, PathBuilder, Pixmap, Stroke, Transform};

pub(super) const WHITE: u32 = 0xf7f8ff;
pub(super) const AMBER: u32 = 0xffc270;

pub(super) fn paint(
    scene: &mut impl Scene,
    bounds: Rectangle,
    draw: impl FnOnce(&mut Canvas<'_>, Area),
) {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    let fonts = FONTS.get_or_init(|| Fonts::load().expect("login UI fonts"));
    let size = bounds.size;
    let Some(pixmap) = Pixmap::new(size.w as u32, size.h as u32) else {
        return;
    };
    let mut canvas = Canvas::new(pixmap, 1., fonts);
    draw(&mut canvas, Area::new(0., 0., size.w as f32, size.h as f32));
    scene.overlay(bounds, &crate::shell::ui_image(size, canvas), 255);
}

// Thin, fixed-height numerals for the clock, independent of installed font weights.
fn digit(p: &mut PathBuilder, d: char, x: f32) {
    let mut line = |points: &[(f32, f32)]| {
        p.move_to(x + points[0].0, points[0].1);
        for &(a, b) in &points[1..] {
            p.line_to(x + a, b);
        }
    };
    match d {
        '0' => {
            p.move_to(x + 25., 2.);
            p.cubic_to(x - 7., 2., x - 7., 90., x + 25., 90.);
            p.cubic_to(x + 57., 90., x + 57., 2., x + 25., 2.);
            p.close();
        }
        '1' => line(&[(3., 20.), (27., 3.), (27., 91.)]),
        '2' => {
            p.move_to(x + 2., 16.);
            p.cubic_to(x + 24., -13., x + 68., 7., x + 38., 45.);
            p.line_to(x + 2., 88.);
            p.line_to(x + 51., 88.);
        }
        '3' => {
            p.move_to(x + 3., 10.);
            p.cubic_to(x + 50., -18., x + 65., 42., x + 15., 43.);
            p.cubic_to(x + 72., 40., x + 50., 111., x + 1., 84.);
        }
        '4' => {
            line(&[(43., 91.), (43., 3.), (41., 3.), (1., 65.), (59., 65.)]);
        }
        '5' => {
            line(&[(48., 4.), (9., 4.), (6., 41.)]);
            p.cubic_to(x + 61., 21., x + 65., 110., x + 1., 85.);
        }
        '6' | '9' => {
            let turn = |a: f32, b: f32| {
                if d == '6' {
                    (x + a, b)
                } else {
                    (x + 50. - a, 92. - b)
                }
            };
            let (a, b) = turn(45., 5.);
            p.move_to(a, b);
            for [(a, b), (c, d), (e, f)] in [
                [(-4., -13.), (-12., 88.), (25., 90.)],
                [(56., 91.), (58., 36.), (27., 37.)],
                [(13., 37.), (2., 47.), (2., 60.)],
            ] {
                let (a, b) = turn(a, b);
                let (c, d) = turn(c, d);
                let (e, f) = turn(e, f);
                p.cubic_to(a, b, c, d, e, f);
            }
        }
        '7' => line(&[(0., 4.), (50., 4.), (12., 91.)]),
        '8' => {
            p.move_to(x + 25., 43.);
            p.cubic_to(x - 32., 27., x + 24., -19., x + 43., 12.);
            p.cubic_to(x + 56., 35., x + 24., 42., x + 13., 49.);
            p.cubic_to(x - 18., 67., x + 14., 104., x + 41., 85.);
            p.cubic_to(x + 60., 71., x + 46., 49., x + 25., 43.);
            p.close();
        }
        _ => {
            p.push_circle(x + 5., 31., 3.);
            p.push_circle(x + 5., 85., 3.);
        }
    }
}

pub(super) fn clock(scene: &mut impl Scene, layout: &Layout, clock: Clock) {
    let h = layout.output.h;
    let bottom = layout.avatar.loc.y - if h <= 650 { 41 } else { 111 };
    let height = (h / 10).min(116).min(bottom - layout.pad - 72);
    if height < 32 {
        return;
    }
    let s = height as f32 / 92.;
    let left = layout.avatar.loc.x;
    paint(
        scene,
        rect(
            left - 3,
            bottom - height - 48,
            (280. * s).ceil() as i32,
            height + 6,
        ),
        |c, _| {
            let mut path = PathBuilder::new();
            let mut x = 3.;
            for ch in clock.time_24h().chars() {
                digit(&mut path, ch, x);
                x += match ch {
                    ':' => 22.,
                    '1' => 43.,
                    '4' => 63.,
                    _ => 60.,
                };
            }
            let mut ink = Paint::default();
            ink.set_color_rgba8(247, 248, 255, 255);
            c.pixels.stroke_path(
                &path.finish().unwrap(),
                &ink,
                &Stroke {
                    width: 5.5,
                    ..Stroke::default()
                },
                Transform::from_scale(s, s).post_translate(3., 3.),
                None,
            );
        },
    );
    paint(scene, rect(left, bottom - 30, 354, 30), |c, a| {
        c.text(
            a,
            &clock.login_date(),
            if h <= 650 { 16. } else { 19. },
            WHITE,
            false,
            false,
        )
    });
}

pub(super) fn avatar() -> &'static Image {
    static AVATAR: OnceLock<Image> = OnceLock::new();
    AVATAR.get_or_init(|| {
        let mut pixels = Vec::with_capacity(54 * 54 * 4);
        for y in 0..54 {
            for x in 0..54 {
                let mut sum = [0u32; 4];
                for j in 0..4 {
                    for i in 0..4 {
                        let coord = |n: i32| (n as f32 + 0.5) * 100. / 216.;
                        let (x, y) = (coord(x * 4 + i), coord(y * 4 + j));
                        let r = (x - 50.).hypot(y - 50.);
                        if r > 50. {
                            continue;
                        }
                        let color = if r > 49. { 0xb6a09d } else { sunset(x, y) };
                        for (index, value) in sum[..3].iter_mut().enumerate() {
                            *value += (color >> (8 * index)) & 255;
                        }
                        sum[3] += 255;
                    }
                }
                pixels.extend(sum.map(|v| (v / 16) as u8));
            }
        }
        Image::new((54, 54).into(), pixels)
    })
}

fn sunset(x: f32, y: f32) -> u32 {
    const PINES: [(i32, i32, i32); 10] = [
        (15, 45, 24),
        (23, 40, 33),
        (31, 55, 18),
        (36, 57, 20),
        (41, 66, 13),
        (75, 65, 13),
        (81, 58, 18),
        (88, 52, 21),
        (92, 47, 25),
        (8, 43, 24),
    ];
    if y > (56. + 0.38 * x).min(93. - 0.26 * x)
        || PINES.iter().any(|&(center, top, h)| {
            let dy = y - top as f32;
            dy > 0. && dy < h as f32 && (x - center as f32).abs() < dy * 0.19
        })
    {
        return 0x211f2b;
    }
    if y > 72. - 0.24 * x {
        return 0x482d3b;
    }
    if y > 44. + 0.28 * x {
        return 0x924248;
    }
    if y > 51. - (x - 40.).abs() * 0.22 {
        return 0xd06d4d;
    }
    if (x - 60.).hypot(y - 37.) < 15. {
        return 0xfff0bc;
    }
    let mix = |a: f32, b: f32| (a + (b - a) * y / 65.) as u32;
    (mix(206., 255.) << 16) | (mix(121., 204.) << 8) | mix(98., 131.)
}
