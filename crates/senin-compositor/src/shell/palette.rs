use super::rounded;
use crate::geometry::Rectangle;

pub(super) const FALLBACK_TILE: [u8; 4] = [40, 47, 57, 255];

pub(super) enum Icon {
    Window,
    Power,
    Search,
    Network(bool),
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
        Icon::Network(connected) => {
            shape(2, 4, 14, 2, 1);
            shape(2, 6, 2, 7, 0);
            shape(14, 6, 2, 7, 0);
            shape(2, 12, 14, 2, 1);
            if connected {
                shape(8, 14, 2, 2, 0);
                shape(5, 16, 8, 1, 0);
            } else {
                shape(8, 7, 2, 4, 0);
            }
        }
    }
}
