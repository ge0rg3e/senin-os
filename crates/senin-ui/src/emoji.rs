//! Shared color glyphs for Senin's RGBA and BGRA text renderers.
use fontdue::Font;
use rustybuzz::{ttf_parser::GlyphId, BufferFlags, Face, UnicodeBuffer};
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::OnceLock};
use unicode_properties::emoji::{EmojiStatus, UnicodeEmoji};
use unicode_segmentation::UnicodeSegmentation;

const FONT: &str = "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf";

fn face() -> Option<&'static Face<'static>> {
    static DATA: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    static FACE: OnceLock<Option<Face<'static>>> = OnceLock::new();
    FACE.get_or_init(|| {
        let data = DATA.get_or_init(|| {
            std::fs::read(FONT).ok().or_else(|| {
                let root = std::env::var_os("XDG_DATA_HOME")
                    .map(std::path::PathBuf::from)
                    .or_else(|| std::env::home_dir().map(|p| p.join(".local/share")))?;
                std::fs::read(root.join("fonts/truetype/noto/NotoColorEmoji.ttf")).ok()
            })
        });
        Face::from_slice(data.as_deref()?, 0)
    })
    .as_ref()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Emoji(GlyphId);

#[derive(Clone, Copy)]
pub enum Symbol {
    Text(char),
    Color(Emoji, usize),
}

#[derive(Default)]
struct Cache {
    shapes: HashMap<String, Option<Emoji>>,
    bitmaps: HashMap<(Emoji, u16), Rc<Vec<[u8; 4]>>>,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

pub fn lookup(cluster: &str) -> Option<Emoji> {
    let first = cluster.chars().next()?;
    if cluster.is_ascii() || cluster.len() > 128 || cluster.contains('\u{fe0e}') {
        return None;
    }
    use EmojiStatus::*;
    let default_color = matches!(
        first.emoji_status(),
        EmojiPresentation
            | EmojiPresentationAndModifierBase
            | EmojiPresentationAndEmojiComponent
            | EmojiPresentationAndModifierAndEmojiComponent
    );
    let sequence = cluster.len() > first.len_utf8() && first.is_emoji_char();
    if !(default_color || sequence) {
        return None;
    }
    let font = face()?;
    CACHE.with_borrow_mut(|cache| {
        if let Some(hit) = cache.shapes.get(cluster) {
            return *hit;
        }
        let mut input = UnicodeBuffer::new();
        input.push_str(cluster);
        input.set_flags(BufferFlags::REMOVE_DEFAULT_IGNORABLES);
        let shaped = rustybuzz::shape(font, &[], input);
        let emoji = match shaped.glyph_infos() {
            [glyph] if glyph.glyph_id != 0 => {
                let id = GlyphId(glyph.glyph_id as u16);
                font.glyph_raster_image(id, u16::MAX).map(|_| Emoji(id))
            }
            _ => None,
        };
        if cache.shapes.len() >= 1024 {
            cache.shapes.clear();
        }
        cache.shapes.insert(cluster.into(), emoji);
        emoji
    })
}

// Keep text presentation for digits, punctuation, and unqualified symbols.
// The fallback path also works on installations without the optional font.
pub fn symbols(text: &str) -> impl Iterator<Item = Symbol> + '_ {
    text.graphemes(true).flat_map(|cluster| {
        let emoji = lookup(cluster);
        let rest = if emoji.is_some() { "" } else { cluster };
        emoji
            .map(|glyph| Symbol::Color(glyph, cluster.chars().count()))
            .into_iter()
            .chain(
                rest.chars()
                    .filter(|ch| !matches!(ch, '\u{fe0f}' | '\u{fe0e}' | '\u{200d}'))
                    .map(Symbol::Text),
            )
    })
}

impl Emoji {
    // Average premultiplied samples before converting to straight RGBA.
    // Noto's bitmap strikes are much larger than most terminal cells.
    fn rasterize(self, side: usize) -> Option<Vec<[u8; 4]>> {
        let image = face()?.glyph_raster_image(self.0, u16::MAX)?;
        let src = tiny_skia::Pixmap::decode_png(image.data).ok()?;
        let (w, h) = (src.width() as usize, src.height() as usize);
        let mut out = vec![[0; 4]; side * side];
        for (i, pixel) in out.iter_mut().enumerate() {
            let (x, y) = (i % side, i / side);
            let mut sum = [0u32; 4];
            let mut count = 0;
            for sy in y * h / side..((y + 1) * h / side).max(y * h / side + 1) {
                for sx in x * w / side..((x + 1) * w / side).max(x * w / side + 1) {
                    let offset = (sy * w + sx) * 4;
                    for (dst, val) in sum.iter_mut().zip(&src.data()[offset..offset + 4]) {
                        *dst += u32::from(*val);
                    }
                    count += 1;
                }
            }
            if sum[3] != 0 {
                for c in 0..3 {
                    pixel[c] = ((sum[c] * 255 + sum[3] / 2) / sum[3]) as u8;
                }
                pixel[3] = ((sum[3] + count / 2) / count) as u8;
            }
        }
        Some(out)
    }

    pub fn paint(self, side: usize, mut put: impl FnMut(usize, usize, [u8; 4])) {
        let side = side.clamp(1, 128);
        let bitmap = CACHE.with_borrow_mut(|cache| {
            let key = (self, side as u16);
            if let Some(hit) = cache.bitmaps.get(&key) {
                return Some(Rc::clone(hit));
            }
            let pixels = Rc::new(self.rasterize(side)?);
            if cache.bitmaps.len() >= 256 {
                cache.bitmaps.clear();
            }
            cache.bitmaps.insert(key, Rc::clone(&pixels));
            Some(pixels)
        });
        if let Some(bitmap) = bitmap {
            for (i, &rgba) in bitmap.iter().enumerate() {
                if rgba[3] != 0 {
                    put(i % side, i / side, rgba);
                }
            }
        }
    }
}

impl Symbol {
    pub fn advance(self, font: &Font, size: f32, spacing: f32) -> f32 {
        match self {
            Self::Text(ch) => crate::fallback::advance(font, ch, size) * spacing,
            Self::Color(..) => size.round(),
        }
    }

    // Pixel offsets are relative to the same baseline as fontdue.
    pub fn paint(self, font: &Font, size: f32, rgb: [u8; 3], put: impl FnMut(i32, i32, [u8; 4])) {
        self.paint_in(font, size, rgb, None, put);
    }

    pub(crate) fn paint_in(
        self,
        font: &Font,
        size: f32,
        rgb: [u8; 3],
        cell: Option<usize>,
        mut put: impl FnMut(i32, i32, [u8; 4]),
    ) {
        match self {
            Self::Color(emoji, _) => {
                let top = -(size * 0.85).round() as i32;
                emoji.paint(size.round() as usize, |x, y, p| {
                    put(x as i32, top + y as i32, p)
                });
            }
            Self::Text(ch) => {
                let (glyph, mask) = crate::fallback::rasterize(font, ch, size, cell);
                let top = -glyph.ymin - glyph.height as i32;
                for (i, alpha) in mask.into_iter().enumerate() {
                    if alpha != 0 {
                        put(
                            glyph.xmin + (i % glyph.width) as i32,
                            top + (i / glyph.width) as i32,
                            [rgb[0], rgb[1], rgb[2], alpha],
                        );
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
    fn text_remains_text() {
        for s in ["a", "#", "1", "⣿", "♥", "❤︎", "▶", "©"] {
            assert_eq!(lookup(s), None, "{s}");
        }
        assert_eq!(symbols("OK 123 # ⣿").count(), 10);
    }

    #[test]
    fn renders_color_sequences() {
        if !std::path::Path::new(FONT).is_file() && std::env::var_os("SENIN_TEST_EMOJI").is_none() {
            return;
        }
        for s in ["😀", "🫠", "🚀", "🇷🇴", "👍🏽", "👩‍💻", "❤️", "1️⃣", "🏳️‍🌈"]
        {
            assert_eq!(symbols(s).count(), 1, "{s}");
            let emoji = lookup(s).unwrap_or_else(|| panic!("missing emoji {s}"));
            let mut opaque = 0;
            let mut color = false;
            emoji.paint(20, |x, y, [r, g, b, a]| {
                assert!(x < 20 && y < 20);
                if a > 128 {
                    opaque += 1;
                    color |= r != g || g != b;
                }
            });
            assert!(color && opaque > 32, "{s}");
        }
        assert_ne!(lookup("👍🏿"), lookup("👍🏻"));

        let mono = crate::Fonts::monospace().unwrap();
        let grid = crate::Canvas::new(crate::Pixmap::new(120, 32).unwrap(), 1., &mono);
        let text = "a😀👩‍💻b";
        let expected = text.chars().count() as f32 * mono.advance('M', 13.);
        assert!((grid.label_width(text, 13.) - expected).abs() < 0.01);

        let fonts = crate::Fonts::load().unwrap();
        let mut canvas = crate::Canvas::new(crate::Pixmap::new(120, 32).unwrap(), 1., &fonts);
        assert_eq!(canvas.label_width("🇷🇴👩‍💻", 20.), 40.);
        canvas.text(
            crate::Area::new(0., 0., 120., 32.),
            "A❤️👍🏽",
            20.,
            0xffffff,
            false,
            false,
        );
        assert!(canvas
            .pixels
            .pixels()
            .iter()
            .any(|p| p.red() > 150 && p.blue() < 90));
        assert!(canvas
            .pixels
            .pixels()
            .iter()
            .all(|p| p.red().max(p.green()).max(p.blue()) <= p.alpha()));
    }
}
