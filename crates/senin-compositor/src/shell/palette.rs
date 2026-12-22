use super::{network::Network, rounded};
use crate::geometry::Rectangle;

pub(super) const FALLBACK_TILE: [u8; 4] = [40, 47, 57, 255];

pub(crate) enum Icon {
    Window,
    Power,
    Search,
    Network(Network),
    Speaker(bool),
}

pub(crate) fn icon(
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
                Network::Offline | Network::Limited => {
                    path.push_circle(9., 9., 7.5);
                    path.move_to(1.5, 9.);
                    path.line_to(16.5, 9.);
                    for x in [2., 16.] {
                        path.move_to(9., 1.5);
                        path.quad_to(x, 9., 9., 16.5);
                    }
                }
                Network::Wired => {
                    // Leave the bottom right corner of the monitor open for the plug.
                    path.move_to(15.5, 4.5);
                    path.line_to(15.5, 2.);
                    path.line_to(1.5, 2.);
                    path.line_to(1.5, 12.);
                    path.line_to(8., 12.);
                    path.move_to(7., 12.);
                    path.line_to(7., 15.5);
                    path.move_to(4., 15.5);
                    path.line_to(9.5, 15.5);
                    path.push_rect(tiny_skia::Rect::from_xywh(10.5, 9.5, 6., 4.).unwrap());
                    for x in [12., 15.] {
                        path.move_to(x, 6.75);
                        path.line_to(x, 9.5);
                    }
                    path.move_to(13.5, 13.5);
                    path.line_to(13.5, 16.5);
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
            let draw = |mask: &mut tiny_skia::Mask, path: tiny_skia::PathBuilder| {
                if let Some(outline) = path.finish().and_then(|p| p.stroke(&stroke, 1.)) {
                    mask.fill_path(
                        &outline,
                        tiny_skia::FillRule::Winding,
                        true,
                        tiny_skia::Transform::identity(),
                    );
                }
            };
            draw(&mut mask, path);
            if matches!(state, Network::Offline | Network::Limited) {
                // Cut a transparent gap around the mark, including on translucent panels.
                let mut mark = tiny_skia::PathBuilder::new();
                if state == Network::Offline {
                    for (i, alpha) in mask.data_mut().iter_mut().enumerate() {
                        if (i % 18).abs_diff(i / 18) <= 3 {
                            *alpha = 0;
                        }
                    }
                    mark.move_to(2., 2.);
                    mark.line_to(16., 16.);
                } else {
                    for row in mask.data_mut().chunks_exact_mut(18).skip(7) {
                        row[12..].fill(0);
                    }
                    mark.move_to(14.5, 9.);
                    mark.line_to(14.5, 13.);
                    mark.push_circle(14.5, 16., 0.35);
                }
                draw(&mut mask, mark);
            }
            for (i, &alpha) in mask.data().iter().enumerate() {
                let px = x + i as i32 % 18;
                let py = y + i as i32 / 18;
                if alpha == 0 || !(0..stride).contains(&px) || py < 0 {
                    continue;
                }
                let start = ((py * stride + px) * 4) as usize;
                if let Some(dest) = pixels.get_mut(start..start + 4) {
                    for (dst, src) in dest.iter_mut().zip(color) {
                        let a = u32::from(alpha);
                        *dst = ((u32::from(*dst) * (255 - a) + u32::from(src) * a) / 255) as u8;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_glyph_covers_transparent_login_background() {
        let mut pixels = [0; 18 * 18 * 4];
        icon(
            &mut pixels,
            18,
            (0, 0),
            Icon::Network(Network::Wired),
            [255; 4],
        );
        assert!(pixels.chunks_exact(4).any(|p| p[3] > 0));
        assert!(pixels.chunks_exact(4).all(|p| p[0] == p[3]));
    }

    #[test]
    fn network_icons_are_distinct_on_both_themes() {
        for (bg, fg) in [(25, 240), (235, 29)] {
            let mut seen = Vec::new();
            for state in [
                Network::Wired,
                Network::Limited,
                Network::Offline,
                Network::Wifi,
            ] {
                let mut pixels = vec![bg; 18 * 18 * 4];
                icon(&mut pixels, 18, (0, 0), Icon::Network(state), [fg; 4]);
                assert!(pixels.contains(&fg));
                assert!(!seen.contains(&pixels));
                seen.push(pixels);
            }
        }
    }
}
