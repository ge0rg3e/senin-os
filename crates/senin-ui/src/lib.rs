use fontdue::Font;
use tiny_skia::{
    FilterQuality, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, PixmapPaint, Stroke,
    Transform,
};
mod context_menu;
mod window;
pub use context_menu::{ContextMenu, MenuInput, MenuItem};
pub use window::{WindowControls, HEADER_HEIGHT, WINDOW_GUTTER};

pub const BG: u32 = 0x181b20;
pub const BAR: u32 = 0x20242b;
pub const SIDE: u32 = 0x1c2026;
pub const LINE: u32 = 0x303743;
pub const WELL: u32 = 0x2a3039;
pub const HOVER: u32 = 0x353d49;
pub const SELECT: u32 = 0x263e50;
pub const TEAL: u32 = 0x9bd5ed;
pub const TEXT: u32 = 0xedf1f5;
pub const MUTED: u32 = 0xa9b3c1;

#[derive(Clone, Copy)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Area {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(self, point: (f32, f32)) -> bool {
        point.0 >= self.x
            && point.1 >= self.y
            && point.0 < self.x + self.w
            && point.1 < self.y + self.h
    }

    pub fn inset(self, inset: f32) -> Self {
        Self::new(
            self.x + inset,
            self.y + inset,
            self.w - 2.0 * inset,
            self.h - 2.0 * inset,
        )
    }
}

pub struct Fonts {
    regular: Font,
    bold: Font,
}

impl Fonts {
    pub fn advance(&self, ch: char, size: f32) -> f32 {
        self.regular.metrics(ch, size).advance_width
    }

    pub fn load() -> Result<Self, Box<dyn std::error::Error>> {
        Self::family("DejaVuSans")
    }

    pub fn monospace() -> Result<Self, Box<dyn std::error::Error>> {
        Self::family("DejaVuSansMono")
    }

    fn family(family: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let load = |name| -> Result<_, Box<dyn std::error::Error>> {
            Ok(Font::from_bytes(
                std::fs::read(format!("/usr/share/fonts/truetype/dejavu/{name}"))?,
                Default::default(),
            )?)
        };
        Ok(Self {
            regular: load(&format!("{family}.ttf"))?,
            bold: load(&format!("{family}-Bold.ttf"))?,
        })
    }
}

pub struct Canvas<'a> {
    pub pixels: Pixmap,
    scale: f32,
    large_text: bool,
    fonts: &'a Fonts,
}

impl<'a> Canvas<'a> {
    pub fn new(pixels: Pixmap, scale: f32, fonts: &'a Fonts) -> Self {
        Self {
            pixels,
            scale,
            large_text: false,
            fonts,
        }
    }

    pub fn set_large_text(&mut self, enabled: bool) {
        self.large_text = enabled;
    }

    pub fn set_fonts(&mut self, fonts: &'a Fonts) {
        self.fonts = fonts;
    }

    pub fn dim(&mut self, alpha: u8) {
        let mut paint = Paint::default();
        paint.set_color_rgba8(0, 0, 0, alpha);
        if let Some(rect) = tiny_skia::Rect::from_xywh(
            0.0,
            0.0,
            self.pixels.width() as f32,
            self.pixels.height() as f32,
        ) {
            self.pixels
                .fill_rect(rect, &paint, Transform::identity(), None);
        }
    }

    pub fn fill(&mut self, area: Area, radius: f32, color: u32) {
        self.fill_alpha(area, radius, color, 255);
    }

    pub fn fill_alpha(&mut self, area: Area, radius: f32, color: u32, alpha: u8) {
        if let Some(path) = rounded_path(area, radius) {
            self.pixels.fill_path(
                &path,
                &paint_alpha(color, alpha),
                tiny_skia::FillRule::Winding,
                Transform::from_scale(self.scale, self.scale),
                None,
            );
        }
    }

    pub fn outline_alpha(&mut self, area: Area, radius: f32, color: u32, alpha: u8) {
        if let Some(path) = rounded_path(area.inset(0.5), (radius - 0.5).max(0.0)) {
            self.pixels.stroke_path(
                &path,
                &paint_alpha(color, alpha),
                &Stroke::default(),
                Transform::from_scale(self.scale, self.scale),
                None,
            );
        }
    }

    pub fn stroke(&mut self, points: &[(f32, f32)], color: u32) {
        let mut path = PathBuilder::new();
        if let Some((&(x, y), rest)) = points.split_first() {
            path.move_to(x, y);
            for &(x, y) in rest {
                path.line_to(x, y);
            }
        }
        if let Some(path) = path.finish() {
            let stroke = Stroke {
                width: 1.65,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            self.pixels.stroke_path(
                &path,
                &paint(color),
                &stroke,
                Transform::from_scale(self.scale, self.scale),
                None,
            );
        }
    }

    pub fn text(
        &mut self,
        area: Area,
        text: &str,
        size: f32,
        color: u32,
        bold: bool,
        centered: bool,
    ) {
        let font = if bold {
            &self.fonts.bold
        } else {
            &self.fonts.regular
        };
        let size = if self.large_text {
            (size * 1.2).min(area.h)
        } else {
            size
        };
        let size = size * self.scale;
        let width = area.w * self.scale;
        let advance = |ch| font.metrics(ch, size).advance_width;
        let text_width: f32 = text.chars().map(advance).sum();
        let mut pen = area.x * self.scale;
        if centered {
            pen += (width - text_width.min(width)) * 0.5;
        }
        let limit = pen + width;
        let baseline = ((area.y + area.h * 0.5) * self.scale + size * 0.35).round() as i32;
        let stride = self.pixels.width() as usize;
        let height = self.pixels.height() as i32;
        let data = self.pixels.data_mut();
        let rgb = [(color >> 16) as u8, (color >> 8) as u8, color as u8];
        let ellipsis = advance('…');
        for original in text.chars() {
            let clipped = text_width > width && pen + advance(original) + ellipsis > limit;
            let ch = if clipped { '…' } else { original };
            let (glyph, mask) = font.rasterize(ch, size);
            let left = pen.round() as i32 + glyph.xmin;
            let top = baseline - glyph.ymin - glyph.height as i32;
            for (index, coverage) in mask
                .into_iter()
                .enumerate()
                .filter(|(_, alpha)| *alpha != 0)
            {
                let x = left + (index % glyph.width) as i32;
                let y = top + (index / glyph.width) as i32;
                if x < 0 || x >= stride as i32 || y < 0 || y >= height {
                    continue;
                }
                let index = (y as usize * stride + x as usize) * 4;
                let coverage = u16::from(coverage);
                let behind = 255 - coverage;
                for (channel, foreground) in data[index..index + 3].iter_mut().zip(rgb) {
                    *channel = ((u16::from(*channel) * behind + u16::from(foreground) * coverage)
                        / 255) as u8;
                }
                data[index + 3] = (coverage + u16::from(data[index + 3]) * behind / 255) as u8;
            }
            pen += glyph.advance_width;
            if clipped {
                break;
            }
        }
    }

    pub fn folder(&mut self, x: f32, y: f32, size: f32) {
        let sub = |px, py, w, h| Area::new(x + px * size, y + py * size, w * size, h * size);
        self.fill(sub(0.03, 0.08, 0.47, 0.34), size * 0.10, 0x397ca4);
        self.fill(sub(0.03, 0.18, 0.94, 0.61), size * 0.11, 0x79b8d7);
        self.fill(sub(0.03, 0.33, 0.94, 0.52), size * 0.11, 0x579fbe);
        self.fill(sub(0.12, 0.38, 0.72, 0.04), size * 0.02, 0x8bc4db);
    }

    pub fn file(&mut self, x: f32, y: f32, size: f32) {
        self.fill(
            Area::new(x + size * 0.15, y + size * 0.04, size * 0.70, size * 0.84),
            size * 0.11,
            0x718c89,
        );
        self.fill(
            Area::new(x + size * 0.27, y + size * 0.30, size * 0.42, size * 0.06),
            size * 0.02,
            0xd0e7e1,
        );
        self.fill(
            Area::new(x + size * 0.27, y + size * 0.47, size * 0.32, size * 0.06),
            size * 0.02,
            0xb1cec8,
        );
    }

    pub fn photo(&mut self, area: Area, photo: &Pixmap) {
        let dx = area.w * self.scale;
        let dy = area.h * self.scale;
        let ratio = (dx / photo.width() as f32).min(dy / photo.height() as f32);
        let x = area.x * self.scale + (dx - photo.width() as f32 * ratio) * 0.5;
        let y = area.y * self.scale + (dy - photo.height() as f32 * ratio) * 0.5;
        self.pixels.draw_pixmap(
            0,
            0,
            photo.as_ref(),
            &PixmapPaint {
                quality: FilterQuality::Bilinear,
                ..PixmapPaint::default()
            },
            Transform::from_scale(ratio, ratio).post_translate(x, y),
            None,
        );
    }
}

fn paint(color: u32) -> Paint<'static> {
    paint_alpha(color, 255)
}

fn paint_alpha(color: u32, alpha: u8) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8((color >> 16) as u8, (color >> 8) as u8, color as u8, alpha);
    paint
}

fn rounded_path(area: Area, radius: f32) -> Option<Path> {
    let (x, y, w, h) = (area.x, area.y, area.w, area.h);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = radius.min(w.min(h) / 2.0);
    let mut path = PathBuilder::new();
    path.move_to(x + r, y);
    path.line_to(x + w - r, y);
    path.quad_to(x + w, y, x + w, y + r);
    path.line_to(x + w, y + h - r);
    path.quad_to(x + w, y + h, x + w - r, y + h);
    path.line_to(x + r, y + h);
    path.quad_to(x, y + h, x, y + h - r);
    path.line_to(x, y + r);
    path.quad_to(x, y, x + r, y);
    path.close();
    path.finish()
}

/// RGB swatches shared by Settings and the shell, ordered by preference ID.
pub fn accents(light: bool) -> [u32; 5] {
    if light {
        [0x1261c9, 0x7d42cc, 0xc03068, 0xb55314, 0x087d65]
    } else {
        [0x358bff, 0xa579ff, 0xf55893, 0xf68b3d, 0x27bc9c]
    }
}
