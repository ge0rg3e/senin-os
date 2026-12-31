use crate::{geometry::Point, render::Image};
use std::collections::HashMap;

#[derive(Clone)]
pub(super) struct Cursor {
    pub image: Image,
    pub hotspot: Point,
}

pub(super) struct Theme {
    theme: xcursor::CursorTheme,
    size: u32,
    cache: HashMap<&'static str, Option<Cursor>>,
}

impl Theme {
    pub fn new() -> Self {
        let name = std::env::var("XCURSOR_THEME").unwrap_or_else(|_| "default".into());
        let size = std::env::var("XCURSOR_SIZE")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(24u32)
            .clamp(16, 96);
        Self {
            theme: xcursor::CursorTheme::load(&name),
            size,
            cache: HashMap::new(),
        }
    }

    pub fn get(&mut self, name: &'static str) -> Option<Cursor> {
        self.cache
            .entry(name)
            .or_insert_with(|| {
                let path = self.theme.load_icon(name)?;
                let bytes = std::fs::read(path).ok()?;
                let frame = xcursor::parser::parse_xcursor(&bytes)?
                    .into_iter()
                    .filter(|f| {
                        f.width <= 256 && f.height <= 256 && f.xhot < f.width && f.yhot < f.height
                    })
                    .min_by_key(|f| f.size.abs_diff(self.size))?;
                // Xcursor files store little-endian premultiplied ARGB pixels.
                Some(Cursor {
                    image: Image::new(
                        (frame.width as i32, frame.height as i32).into(),
                        frame.pixels_rgba,
                    ),
                    hotspot: (frame.xhot as i32, frame.yhot as i32).into(),
                })
            })
            .clone()
    }
}

#[cfg(feature = "wayland-backend")]
mod legacy {
    use super::*;
    // Xwayland sends legacy X cursor-font glyphs as unnamed ARGB surfaces.
    // Match the complete glyph and hotspot. Games can still hide the cursor
    // or supply their own artwork, including small monochrome sprites.
    const LEFT_PTR: [&[u8; 10]; 16] = [
        b"oo........",
        b"o#o.......",
        b"o##o......",
        b"o###o.....",
        b"o####o....",
        b"o#####o...",
        b"o######o..",
        b"o#######o.",
        b"o########o",
        b"o#####oooo",
        b"o##o##o...",
        b"o#o.o##o..",
        b"oo..o##o..",
        b".....o##o.",
        b".....o##o.",
        b"......oo..",
    ];
    const HAND2: [&[u8; 16]; 16] = [
        b".oooooooo.......",
        b"o########o......",
        b"#oooooooo#o.....",
        b"o######ooo#o....",
        b".oo#ooooooo#o...",
        b"...o###oooo#o...",
        b"..o#ooooooo#o...",
        b"...o###ooo#o#o..",
        b"..o#ooooo#ooo#o.",
        b"...o##oo#ooooo#o",
        b"....oo##ooooo#o.",
        b".....o#oo#oo#o..",
        b"......o#ooo#o...",
        b".......o#o#o....",
        b"........o#o.....",
        b".........o......",
    ];
    const XTERM: [&[u8; 9]; 16] = [
        b"oooo.oooo",
        b"o###o###o",
        b"ooo###ooo",
        b"..oo#oo..",
        b"...o#o...",
        b"...o#o...",
        b"...o#o...",
        b"...o#o...",
        b"...o#o...",
        b"...o#o...",
        b"...o#o...",
        b"...o#o...",
        b"..oo#oo..",
        b"ooo###ooo",
        b"o###o###o",
        b"oooo.oooo",
    ];
    const HAND1: [&[u8; 13]; 16] = [
        b"..........o##",
        b"........o####",
        b"......o####o.",
        b".....o####o..",
        b"....o####o...",
        b"...o######o..",
        b".oo########o.",
        b"o#o#######oo.",
        b"###########o.",
        b"#o#########o.",
        b"oooo######o..",
        b"oooo#####o...",
        b"#oo#o#ooo....",
        b"##ooo#o......",
        b"o##o#o.......",
        b".o##o........",
    ];

    pub(in crate::backend::direct) fn legacy_shape(
        image: &Image,
        hotspot: Point,
    ) -> Option<&'static str> {
        fn matches<const W: usize>(image: &Image, rows: &[&[u8; W]; 16]) -> bool {
            image.bgra.len() == W * 16 * 4
                && image
                    .bgra
                    .chunks_exact(4)
                    .zip(rows.iter().flat_map(|row| row.iter()))
                    .all(|(pixel, code)| match code {
                        b'.' => pixel == [0; 4],
                        b'#' => pixel == [0, 0, 0, 255],
                        _ => pixel == [255; 4],
                    })
        }
        match (image.size.w, image.size.h, hotspot.x, hotspot.y) {
            (10, 16, 1, 1) if matches(image, &LEFT_PTR) => Some("default"),
            (16, 16, 0, 1) if matches(image, &HAND2) => Some("pointer"),
            (13, 16, 12, 0) if matches(image, &HAND1) => Some("pointer"),
            (9, 16, 4, 8) if matches(image, &XTERM) => Some("text"),
            _ => None,
        }
    }

    #[test]
    fn legacy_arrow_requires_exact_pixels_and_hotspot() {
        let mut pixels = Vec::new();
        for row in LEFT_PTR {
            for byte in row {
                pixels.extend(match byte {
                    b'.' => [0; 4],
                    b'#' => [0, 0, 0, 255],
                    _ => [255; 4],
                });
            }
        }
        let image = Image::new((10, 16).into(), pixels.clone());
        assert_eq!(legacy_shape(&image, (1, 1).into()), Some("default"));
        assert_eq!(legacy_shape(&image, (0, 0).into()), None);
        pixels[0] = 0;
        assert_eq!(
            legacy_shape(&Image::new((10, 16).into(), pixels), (1, 1).into()),
            None
        );
    }
}
#[cfg(feature = "wayland-backend")]
pub(super) use legacy::legacy_shape;
