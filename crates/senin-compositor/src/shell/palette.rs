use super::{desktop::Network, rounded};
use crate::geometry::Rectangle;

pub(super) const FALLBACK_TILE: [u8; 4] = [40, 47, 57, 255];

pub(super) enum Icon {
    Window,
    Power,
    Search,
    Network(Network),
    Speaker(bool),
}

pub(super) fn icon(
    pixels: &mut [u8],
    stride: i32,
    origin: (i32, i32),
    glyph: Icon,
    color: [u8; 4],
) {
    let (x, y) = origin;
    let mut shape = |left, top, width, height, radius| {
        rounded(
            pixels,
            stride,
            Rectangle::new((x + left, y + top).into(), (width, height).into()),
            radius,
            color,
        );
    };
    match glyph {
        Icon::Speaker(muted) => {
            shape(1, 6, 4, 6, 1);
            for i in 0..4 {
                shape(5 + i, 6 - i, 1, 6 + 2 * i, 0);
            }
            if muted {
                for i in 0..5 {
                    shape(11 + i, 7 + i, 1, 1, 0);
                    shape(11 + i, 11 - i, 1, 1, 0);
                }
            } else {
                for i in [0, 3] {
                    shape(11 + i, 6 - i / 3, 1, 2, 0);
                    shape(12 + i, 8 - i / 3, 1, 2 + 2 * (i / 3), 0);
                    shape(11 + i, 10 + i / 3, 1, 2, 0);
                }
            }
        }
        Icon::Window => {
            shape(1, 2, 16, 5, 1);
            shape(1, 7, 2, 9, 0);
            shape(15, 7, 2, 9, 0);
            shape(1, 15, 16, 2, 0);
        }
        Icon::Power => {
            shape(8, 1, 2, 8, 1);
            shape(2, 5, 2, 8, 1);
            shape(14, 5, 2, 8, 1);
            shape(3, 12, 3, 3, 1);
            shape(12, 12, 3, 3, 1);
            shape(5, 14, 8, 2, 1);
        }
        Icon::Search => {
            shape(4, 2, 6, 2, 1);
            shape(4, 11, 6, 2, 1);
            shape(2, 4, 2, 7, 1);
            shape(10, 4, 2, 7, 1);
            shape(11, 11, 2, 2, 0);
            shape(13, 13, 2, 2, 0);
            shape(15, 15, 2, 2, 0);
        }
        Icon::Network(state) => {
            // 18 px line icons. Even without a link, keep a recognizable globe.
            let mut path = tiny_skia::PathBuilder::new();
            match state {
                Network::Offline => {
                    path.push_circle(9., 9., 7.);
                    path.move_to(2., 9.);
                    path.line_to(16., 9.);
                    for x in [2., 16.] {
                        path.move_to(9., 2.);
                        path.quad_to(x, 9., 9., 16.);
                    }
                }
                Network::Wired => {
                    path.push_rect(tiny_skia::Rect::from_xywh(1.5, 2.5, 15., 10.).unwrap());
                    path.move_to(9., 13.);
                    path.line_to(9., 15.5);
                    path.move_to(5.5, 15.5);
                    path.line_to(12.5, 15.5);
                }
                Network::Wifi => {
                    for (left, top) in [(1.5, 6.), (4., 9.), (6.5, 12.)] {
                        path.move_to(left, top);
                        path.quad_to(9., top - (9. - left), 18. - left, top);
                    }
                    path.push_circle(9., 14.5, 0.65);
                }
            }
            let mut mask = tiny_skia::Mask::new(18, 18).unwrap();
            let stroke = tiny_skia::Stroke {
                width: 1.5,
                line_cap: tiny_skia::LineCap::Round,
                line_join: tiny_skia::LineJoin::Round,
                ..Default::default()
            };
            if let Some(outline) = path.finish().unwrap().stroke(&stroke, 1.) {
                mask.fill_path(
                    &outline,
                    tiny_skia::FillRule::Winding,
                    true,
                    tiny_skia::Transform::identity(),
                );
            }
            for (i, &alpha) in mask.data().iter().enumerate() {
                let px = x + i as i32 % 18;
                let py = y + i as i32 / 18;
                if alpha == 0 || !(0..stride).contains(&px) || py < 0 {
                    continue;
                }
                let start = ((py * stride + px) * 4) as usize;
                if let Some(dest) = pixels.get_mut(start..start + 3) {
                    for (dst, src) in dest.iter_mut().zip(color) {
                        let a = u32::from(alpha);
                        *dst = ((u32::from(*dst) * (255 - a) + u32::from(src) * a) / 255) as u8;
                    }
                }
            }
        }
    }
}
