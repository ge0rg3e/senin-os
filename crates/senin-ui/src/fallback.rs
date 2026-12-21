//! Fontconfig supplies the fallback order and coverage. Read it once, on
//! the first missing character, and only open fonts that cover that character.
use fontdue::{Font, Metrics};
use rustybuzz::ttf_parser::{Face, GlyphId, OutlineBuilder};
use std::{process::Command, sync::OnceLock};
use tiny_skia::{FillRule, Mask, PathBuilder, Transform};

struct Source {
    path: String,
    index: u32,
    ranges: Vec<(u32, u32)>,
    bytes: OnceLock<Option<Vec<u8>>>,
    face: OnceLock<Option<Face<'static>>>,
}

impl Source {
    fn parse(line: &str) -> Option<Self> {
        let mut fields = line.split('\t');
        let path = fields.next()?.to_owned();
        let index = fields.next()?.parse().ok()?;
        if fields.next()? != "True" {
            return None;
        }
        let ranges = fields
            .next()?
            .split_ascii_whitespace()
            .filter_map(|s| {
                let (lo, hi) = s.split_once('-').unwrap_or((s, s));
                Some((
                    u32::from_str_radix(lo, 16).ok()?,
                    u32::from_str_radix(hi, 16).ok()?,
                ))
            })
            .collect();
        Some(Self {
            path,
            index,
            ranges,
            bytes: OnceLock::new(),
            face: OnceLock::new(),
        })
    }

    fn glyph(&'static self, ch: char) -> Option<(&'static Face<'static>, GlyphId)> {
        let code = ch as u32;
        let i = self.ranges.partition_point(|&(_, end)| end < code);
        if self.ranges.get(i)?.0 > code {
            return None;
        }
        let face = self
            .face
            .get_or_init(|| {
                let bytes = self.bytes.get_or_init(|| std::fs::read(&self.path).ok());
                Face::parse(bytes.as_deref()?, self.index).ok()
            })
            .as_ref()?;
        Some((face, face.glyph_index(ch)?))
    }
}

fn lookup(ch: char) -> Option<(&'static Face<'static>, GlyphId)> {
    static SOURCES: OnceLock<Vec<Source>> = OnceLock::new();
    let sources = SOURCES.get_or_init(|| {
        let Ok(result) = Command::new("/usr/bin/fc-match")
            .args([
                "--sort",
                "--format",
                "%{file}\t%{index}\t%{outline}\t%{charset}\n",
                "sans-serif",
            ])
            .output()
        else {
            return Vec::new();
        };
        String::from_utf8_lossy(&result.stdout)
            .lines()
            .filter_map(Source::parse)
            .collect()
    });
    sources.iter().find_map(|s| s.glyph(ch))
}

pub(crate) fn advance(font: &Font, ch: char, size: f32) -> f32 {
    if !ch.is_ascii() && !font.has_glyph(ch) {
        if let Some((face, id)) = lookup(ch) {
            if let Some(width) = face.glyph_hor_advance(id) {
                return f32::from(width) * size / f32::from(face.units_per_em());
            }
        }
    }
    font.metrics(ch, size).advance_width
}

// fontdue builds every glyph when loading a font. For large CJK collections
// rasterize just the requested outline, using the existing UI path renderer.
#[derive(Default)]
struct Outline(PathBuilder);

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.quad_to(x1, y1, x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.cubic_to(x1, y1, x2, y2, x, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}

fn render(ch: char, size: f32, cell: Option<usize>) -> Option<(Metrics, Vec<u8>)> {
    let (face, id) = lookup(ch)?;
    let mut outline = Outline::default();
    let scale = size / f32::from(face.units_per_em());
    let advance_width = f32::from(face.glyph_hor_advance(id)?) * scale;
    if ch.is_whitespace() {
        return Some((
            Metrics {
                advance_width,
                ..Default::default()
            },
            Vec::new(),
        ));
    }
    let bounds = face.outline_glyph(id, &mut outline)?;
    let path = outline.0.finish()?;
    let x_min = f32::from(bounds.x_min);
    let x_max = f32::from(bounds.x_max);
    let (sx, left, width, xmin) = if let Some(span) = cell {
        // Align the ink inside the span, including fonts with negative bearings.
        let sx = scale.min(span as f32 / (x_max - x_min));
        let left = ((x_min + x_max) * sx - span as f32) / 2.;
        (sx, left, span as u32, 0)
    } else {
        let left = (x_min * scale).floor();
        (
            scale,
            left,
            ((x_max * scale).ceil() - left) as u32,
            left as i32,
        )
    };
    let bottom = (f32::from(bounds.y_min) * scale).floor();
    let top = (f32::from(bounds.y_max) * scale).ceil();
    let height = (top - bottom) as u32;
    if width > 1024 || height > 1024 {
        return None;
    }
    let mut mask = Mask::new(width, height)?;
    mask.fill_path(
        &path,
        FillRule::Winding,
        true,
        Transform::from_row(sx, 0., 0., -scale, -left, top),
    );
    let metrics = Metrics {
        xmin,
        ymin: bottom as i32,
        width: width as usize,
        height: height as usize,
        advance_width,
        ..Default::default()
    };
    Some((metrics, mask.data().to_vec()))
}

/// Keep the requested face when possible. A fixed grid can supply its actual
/// pixel span so a wide fallback outline never displaces the next character.
pub fn rasterize(font: &Font, ch: char, size: f32, cell: Option<usize>) -> (Metrics, Vec<u8>) {
    if !ch.is_ascii() && !font.has_glyph(ch) {
        if let Some(glyph) = render(ch, size, cell) {
            return glyph;
        }
    }
    font.rasterize(ch, size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Canvas, Fonts, Pixmap};

    #[test]
    fn fontconfig_ranges_include_endpoints_and_exclude_gaps() {
        let source = Source::parse("test.ttc\t2\tTrue\t20-7e 30fb 4e00-9fff").unwrap();
        assert_eq!(source.index, 2);
        assert_eq!(
            source.ranges,
            [(0x20, 0x7e), (0x30fb, 0x30fb), (0x4e00, 0x9fff)]
        );
        assert!(Source::parse("emoji.ttf\t0\tFalse\t1f601").is_none());
    }

    #[test]
    fn katakana_dot_uses_an_outline_and_preserves_editor_columns() {
        if !std::path::Path::new("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc").exists()
        {
            return;
        }
        let fonts = Fonts::load().unwrap();
        let mono = Fonts::monospace().unwrap();
        let size = 16.;
        let (dot, ink) = render('・', size, None).expect("Katakana middle dot");
        assert!(dot.width < 8 && dot.height < 8 && ink.iter().any(|&a| a > 128));
        assert_eq!(fonts.advance('・', size), dot.advance_width);
        let grid = Canvas::new(Pixmap::new(120, 32).unwrap(), 1., &mono);
        assert!((grid.label_width("A・雪B", size) - 4. * mono.advance('M', size)).abs() < 0.01);
        let font = &fonts.regular;
        assert_eq!(
            rasterize(font, 'A', size, None).1,
            font.rasterize('A', size).1
        );
    }
}
