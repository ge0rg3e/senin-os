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
