use fontdue::Font;
pub use tiny_skia::Pixmap;
use tiny_skia::{
    FilterQuality, LineCap, LineJoin, Paint, Path, PathBuilder, PixmapPaint, Stroke, Transform,
};
mod context_menu;
pub mod emoji;
pub mod fallback;
mod input;
pub use input::{InputLayout, TextInput, WrappedInputLayout, WrappedLine};
mod mark;
mod navigation;
pub use navigation::{navigation_direction, Navigation};
mod picker;
pub use picker::{FilePicker, Pick, Selection};
mod symbols;
mod window;
pub use context_menu::{ContextMenu, MenuInput, MenuItem};
pub use mark::Mark;
pub use window::{WindowControls, HEADER_HEIGHT, WINDOW_GUTTER};

/// Critically damped Senin window and control motion, in inverse seconds.
pub const SPRING_RATE: f32 = 32.0;

/// Return displacement from the target and velocity after elapsed seconds.
pub fn spring_response(offset: f32, velocity: f32, seconds: f32) -> (f32, f32) {
    let decay = (-SPRING_RATE * seconds).exp();
    let slope = velocity + SPRING_RATE * offset;
    (
        (offset + slope * seconds) * decay,
        (velocity - SPRING_RATE * slope * seconds) * decay,
    )
}

pub const BG: u32 = 0x1c1d1f;
pub const BAR: u32 = 0x1c1d1f;
pub const SIDE: u32 = 0x232426;
pub const LINE: u32 = 0x2d2e30;
pub const WELL: u32 = 0x252527;
pub const HOVER: u32 = 0x323335;
pub const SELECT: u32 = 0x3c362e;
pub const TEAL: u32 = 0xf7bd65;
pub const TEXT: u32 = 0xf1f0eb;
pub const MUTED: u32 = 0xb3b4b6;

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
    monospace: bool,
}

impl Fonts {
    /// Break at whitespace when possible, keeping each grapheme intact even
    /// when a URL or another single word is wider than the available space.
    pub fn wrap_text<'a>(&self, text: &'a str, width: f32, size: f32, bold: bool) -> Vec<&'a str> {
        use unicode_segmentation::UnicodeSegmentation;
        let mut lines = Vec::new();
        for paragraph in text.lines() {
            let mut rest = paragraph.trim();
            if rest.is_empty() {
                lines.push("");
            }
            while !rest.is_empty() {
                let mut used = 0.;
                let mut space = None;
                let mut end = rest.len();
                for (i, cluster) in rest.grapheme_indices(true) {
                    if cluster.trim().is_empty() {
                        space = Some(i);
                    }
                    for symbol in emoji::symbols(cluster) {
                        used += self.symbol_width(symbol, size, bold);
                    }
                    if used > width && i > 0 {
                        end = space.filter(|&s| s > 0).unwrap_or(i);
                        break;
                    }
                }
                lines.push(rest[..end].trim_end());
                rest = rest[end..].trim_start();
            }
        }
        lines
    }

    pub fn advance(&self, ch: char, size: f32) -> f32 {
        if self.monospace {
            self.regular.metrics(ch, size).advance_width
        } else {
            fallback::advance(&self.regular, ch, size)
        }
    }

    fn symbol_width(&self, symbol: emoji::Symbol, size: f32, bold: bool) -> f32 {
        // Editor hit testing and selections count Unicode scalars, even when
        // several of them form a single emoji.
        if self.monospace {
            match symbol {
                emoji::Symbol::Color(_, columns) => {
                    return self.advance('M', size) * columns as f32
                }
                emoji::Symbol::Text(ch) if !ch.is_ascii() && !self.regular.has_glyph(ch) => {
                    return self.advance('M', size)
                }
                _ => {}
            }
        }
        if bold {
            symbol.advance(&self.bold, size, 0.9)
        } else {
            symbol.advance(&self.regular, size, 1.)
        }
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
            monospace: family == "DejaVuSansMono",
            regular: load(&format!("{family}.ttf"))?,
            bold: load(&format!("{family}-Bold.ttf"))?,
        })
    }
}

pub fn text_scale(choice: u8) -> f32 {
    match choice {
        1 => 1.1,
        2 => 0.9,
        _ => 1.,
    }
}

pub struct Canvas<'a> {
    pub pixels: Pixmap,
    scale: f32,
    text_scale: f32,
    light: bool,
    accent: u32,
    fonts: &'a Fonts,
}

impl<'a> Canvas<'a> {
    pub fn new(pixels: Pixmap, scale: f32, fonts: &'a Fonts) -> Self {
        Self {
            pixels,
            scale,
            text_scale: 1.,
            light: false,
            accent: TEAL,
            fonts,
        }
    }

    pub fn appearance(&mut self, settings: senin_display::Settings) {
        use senin_display::Setting;
        self.light = settings.get(Setting::LightTheme) != 0;
        self.accent = accents(self.light)[settings.get(Setting::Accent) as usize];
        self.set_text_size(settings.get(Setting::LargeText));
    }
    fn ink(&self, color: u32) -> u32 {
        if color == TEAL {
            return self.accent;
        }
        if !self.light {
            return color;
        }
        match color {
            BG => 0xf6f6f7,
            SIDE => 0xeaeaec,
            LINE | 0x343537 | 0x404143 => 0xdadade,
            WELL => 0xffffff,
            HOVER => 0xe0e0e3,
            SELECT | 0x363027 | 0x463b2d => 0xe4ded3,
            TEXT => 0x232326,
            MUTED => 0x50515a,
            0xffffff => 0x202124,
            _ => color,
        }
    }
    pub fn set_large_text(&mut self, enabled: bool) {
        self.text_scale = if enabled { 1.1 } else { 1. };
    }

    pub fn set_text_size(&mut self, choice: u8) {
        self.text_scale = text_scale(choice);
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

    pub fn image(&mut self, x: f32, y: f32, size: f32, image: &Pixmap) {
        let scale = size / image.width().max(image.height()) as f32;
        self.pixels.draw_pixmap(
            0,
            0,
            image.as_ref(),
            &PixmapPaint::default(),
            Transform::from_scale(scale, scale).post_translate(
                self.scale * (x - image.width() as f32 * scale / 2.),
                self.scale * (y - image.height() as f32 * scale / 2.),
            ),
            None,
        );
    }

    pub fn fill(&mut self, area: Area, radius: f32, color: u32) {
        self.fill_alpha(area, radius, color, 255);
    }

    pub fn fill_alpha(&mut self, area: Area, radius: f32, color: u32, alpha: u8) {
        if let Some(path) = rounded_path(area, radius) {
            self.pixels.fill_path(
                &path,
                &paint_alpha(self.ink(color), alpha),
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
                &paint_alpha(self.ink(color), alpha),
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
                &paint(self.ink(color)),
                &stroke,
                Transform::from_scale(self.scale, self.scale),
                None,
            );
        }
    }

    pub fn label_width(&self, label: &str, size: f32) -> f32 {
        let size = size * self.text_scale * self.scale;
        emoji::symbols(label)
            .map(|s| self.fonts.symbol_width(s, size, false))
            .sum::<f32>()
            / self.scale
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
        let size = (size * self.text_scale).min(area.h);
        let size = size * self.scale;
        let width = area.w * self.scale;
        if area.w <= 0. || area.h <= 0. {
            return;
        }
        let advance = |s| self.fonts.symbol_width(s, size, bold);
        let text_width: f32 = emoji::symbols(text).map(advance).sum();
        let mut pen = area.x * self.scale;
        if centered {
            pen += (width - text_width.min(width)) * 0.5;
        }
        let limit = pen + width;
        let baseline = ((area.y + area.h * 0.5) * self.scale + size * 0.35 + 1.0).round() as i32;
        let stride = self.pixels.width() as usize;
        let height = self.pixels.height() as i32;
        let color = self.ink(color);
        let data = self.pixels.data_mut();
        let rgb = [(color >> 16) as u8, (color >> 8) as u8, color as u8];
        let ellipsis = emoji::Symbol::Text('…');
        for original in emoji::symbols(text) {
            let clipped = text_width > width && pen + advance(original) + advance(ellipsis) > limit;
            let symbol = if clipped { ellipsis } else { original };
            let step = advance(symbol);
            let (left, base, glyph_size) =
                if self.fonts.monospace && matches!(symbol, emoji::Symbol::Color(..)) {
                    let side = size.min(step);
                    (
                        pen + (step - side) * 0.5,
                        baseline - ((size - side) * 0.35).round() as i32,
                        side,
                    )
                } else {
                    (pen, baseline, size)
                };
            symbol.paint_in(
                font,
                glyph_size,
                rgb,
                self.fonts.monospace.then_some(step.round() as usize),
                |dx, dy, [r, g, b, a]| {
                    let x = left.round() as i32 + dx;
                    let y = base + dy;
                    if x < 0 || x >= stride as i32 || y < 0 || y >= height {
                        return;
                    }
                    let index = (y as usize * stride + x as usize) * 4;
                    let coverage = u16::from(a);
                    let behind = 255 - coverage;
                    for (channel, foreground) in data[index..index + 3].iter_mut().zip([r, g, b]) {
                        *channel = ((u16::from(*channel) * behind
                            + u16::from(foreground) * coverage)
                            / 255) as u8;
                    }
                    data[index + 3] = (coverage + u16::from(data[index + 3]) * behind / 255) as u8;
                },
            );
            pen += step;
            if clipped {
                break;
            }
        }
    }

    pub fn folder(&mut self, x: f32, y: f32, size: f32) {
        let sub = |px, py, w, h| Area::new(x + px * size, y + py * size, w * size, h * size);
        self.fill(sub(0.03, 0.10, 0.42, 0.4), size * 0.1, 0x5384b3);
        self.fill(sub(0.03, 0.19, 0.94, 0.5), size * 0.06, 0x5384b3);
        self.fill(sub(0.04, 0.24, 0.92, 0.38), size * 0.06, 0xe5edfc);
        let front = sub(0., 0.28, 1., 0.59);
        if let Some(path) = rounded_path(front, size * 0.13) {
            let brush = Paint {
                shader: tiny_skia::LinearGradient::new(
                    tiny_skia::Point::from_xy(x, front.y),
                    tiny_skia::Point::from_xy(x, front.y + front.h),
                    vec![
                        tiny_skia::GradientStop::new(
                            0.,
                            tiny_skia::Color::from_rgba8(153, 204, 250, 255),
                        ),
                        tiny_skia::GradientStop::new(
                            1.,
                            tiny_skia::Color::from_rgba8(104, 166, 224, 255),
                        ),
                    ],
                    tiny_skia::SpreadMode::Pad,
                    Transform::identity(),
                )
                .unwrap(),
                ..Default::default()
            };
            self.pixels.fill_path(
                &path,
                &brush,
                tiny_skia::FillRule::Winding,
                Transform::from_scale(self.scale, self.scale),
                None,
            );
        }
    }
    pub fn file(&mut self, x: f32, y: f32, size: f32) {
        let mut path = PathBuilder::new();
        let k = size / 41.;
        let mut shape = |px: f32, py: f32, first| {
            if first {
                path.move_to(x + px * k, y + py * k);
            } else {
                path.line_to(x + px * k, y + py * k);
            }
        };
        shape(8., 1., true);
        shape(24., 1., false);
        shape(33., 10., false);
        shape(33., 37., false);
        shape(8., 37., false);
        path.close();
        if let Some(path) = path.finish() {
            let transform = Transform::from_scale(self.scale, self.scale);
            self.pixels.fill_path(
                &path,
                &paint(0xe9eff5),
                tiny_skia::FillRule::Winding,
                transform,
                None,
            );
            self.pixels.stroke_path(
                &path,
                &paint(0x90a5ba),
                &Stroke {
                    width: 1.65 * k,
                    ..Stroke::default()
                },
                transform,
                None,
            );
        }
        let point = |px: f32, py: f32| (x + px * k, y + py * k);
        self.stroke(
            &[point(24., 1.), point(24., 10.), point(33., 10.)],
            0x90a5ba,
        );
        for row in [19., 26.] {
            self.stroke(&[point(15., row), point(26., row)], 0x90a5ba);
        }
    }

    pub fn photo_rounded(&mut self, area: Area, photo: &Pixmap, radius: f32) {
        let ratio = (area.w / photo.width() as f32).max(area.h / photo.height() as f32);
        self.photo_cropped(area, ratio, photo, radius);
    }
    pub fn photo_cropped(&mut self, area: Area, ratio: f32, photo: &Pixmap, radius: f32) {
        let Some(path) = rounded_path(area, radius) else {
            return;
        };
        let transform = Transform::from_scale(ratio, ratio).post_translate(
            area.x + (area.w - photo.width() as f32 * ratio) / 2.,
            area.y + (area.h - photo.height() as f32 * ratio) / 2.,
        );
        let paint = Paint {
            shader: tiny_skia::Pattern::new(
                photo.as_ref(),
                tiny_skia::SpreadMode::Pad,
                FilterQuality::Bilinear,
                1.,
                transform,
            ),
            ..Default::default()
        };
        self.pixels.fill_path(
            &path,
            &paint,
            tiny_skia::FillRule::Winding,
            Transform::from_scale(self.scale, self.scale),
            None,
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
pub fn accents(light: bool) -> [u32; 6] {
    if light {
        [0x874b03, 0x046450, 0x0d51ab, 0x6a34b4, 0xa42056, 0x414f58]
    } else {
        [0xf7bd65, 0x76d4b8, 0x7db5ff, 0xb69ef6, 0xf38695, 0xafb8be]
    }
}

/// Geometry is shared by painting and hit testing. Keep the active tab visible.
pub fn tabs(
    start: f32,
    end: f32,
    count: usize,
    active: usize,
    max_width: f32,
) -> Vec<(usize, Area)> {
    let space = (end - start - 34.).max(0.);
    let visible = count.min((space / 78.).floor().max(1.) as usize);
    if visible == 0 || space < 55. {
        return Vec::new();
    }
    let step = (space / visible as f32).min(max_width + 5.);
    let first = (active + 1).saturating_sub(visible);
    (0..visible)
        .map(|i| {
            (
                first + i,
                Area::new(start + i as f32 * step, 8., step - 5., 28.),
            )
        })
        .collect()
}

#[test]
fn wrapping_preserves_paragraphs_and_never_splits_a_grapheme() {
    let fonts = Fonts::load().unwrap();
    assert_eq!(
        fonts.wrap_text("First line\r\n\nNext", 200., 13., false),
        ["First line", "", "Next"]
    );
    let cluster = "a\u{306}👩‍💻";
    assert_eq!(fonts.wrap_text(cluster, 1., 13., true), ["a\u{306}", "👩‍💻"]);
    let url = "https://example.com/".to_owned() + &"ă".repeat(300);
    for bold in [true, false] {
        let lines = fonts.wrap_text(&url, 110., 14., bold);
        assert_eq!(lines.concat(), url);
        for line in lines {
            let width: f32 = emoji::symbols(line)
                .map(|s| fonts.symbol_width(s, 14., bold))
                .sum();
            assert!(width <= 110.);
        }
    }
}

#[test]
fn overflow_keeps_active_tab_and_space_for_add_button() {
    assert!(tabs(40., 100., 1, 0, 130.).is_empty());
    assert!(tabs(40., 380., 0, 0, 130.).is_empty());
    for active in 0..20 {
        let strip = tabs(40., 380., 20, active, 130.);
        assert!(strip.iter().any(|(i, _)| *i == active));
        assert!(strip.iter().all(|(_, a)| a.x >= 40. && a.x + a.w <= 346.));
        assert!(strip.windows(2).all(|p| p[0].1.x + p[0].1.w < p[1].1.x));
    }
}

/// Most recently opened local documents. Never write paths outside the user's private state directory.
pub fn recent_dir() -> Option<std::path::PathBuf> {
    let root = std::env::var_os("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/state"))
        })?;
    Some(root.join("senin/recent"))
}
#[cfg(unix)]
pub fn remember(path: &std::path::Path) {
    use std::{
        fs,
        hash::{DefaultHasher, Hash, Hasher},
        os::unix::{ffi::OsStrExt, fs::DirBuilderExt},
    };
    let Some(dir) = recent_dir() else { return };
    let Ok(path) = path.canonicalize() else {
        return;
    };
    if fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .is_err()
    {
        return;
    }
    let mut hasher = DefaultHasher::new();
    path.hash(&mut hasher);
    let tmp = dir.join(format!(".{}", std::process::id()));
    if fs::write(&tmp, path.as_os_str().as_bytes()).is_ok() {
        let _ = fs::rename(tmp, dir.join(format!("{:016x}", hasher.finish())));
    }
    if let Ok(files) = dir.read_dir() {
        let mut files: Vec<_> = files
            .flatten()
            .filter(|e| e.file_name().len() == 16)
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .collect();
        files.sort_unstable_by(|a, b| b.cmp(a));
        for (_, path) in files.into_iter().skip(32) {
            let _ = fs::remove_file(path);
        }
    }
}

/// Decode one local frame off the UI thread, bounded by a timeout and pixel limit.
#[cfg(unix)]
pub fn thumbnail(path: &std::path::Path, width: u32, height: u32) -> Option<Pixmap> {
    if width > 512 || height > 512 || !path.is_file() {
        return None;
    }
    let filter = format!("scale={width}:{height}:force_original_aspect_ratio=decrease,format=rgba,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:color=black@0");
    let output = std::process::Command::new("/usr/bin/timeout")
        .args([
            "-k",
            "1",
            "8",
            "/usr/bin/ffmpeg",
            "-nostdin",
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-threads",
            "1",
            "-filter_threads",
            "1",
            "-max_pixels",
            "67108864",
            "-i",
        ])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-frames:v",
            "1",
            "-vf",
            &filter,
            "-threads",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "pipe:1",
        ])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let mut pixels = output.stdout;
    if !output.status.success() || pixels.len() != (width * height * 4) as usize {
        return None;
    }
    // FFmpeg emits straight alpha. tiny-skia composites premultiplied RGBA.
    for pixel in pixels.chunks_exact_mut(4) {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = (u16::from(*channel) * alpha / 255) as u8;
        }
    }
    Pixmap::from_vec(pixels, tiny_skia::IntSize::from_wh(width, height)?)
}

/// Build the framed tile once, including the video badge, before caching it.
pub fn frame_thumbnail(frame: &Pixmap, video: bool) -> Pixmap {
    use tiny_skia::{FillRule, Pattern, SpreadMode};
    let mut tile = Pixmap::new(frame.width() + 2, frame.height() + 2).unwrap();
    let (w, h) = (tile.width() as f32, tile.height() as f32);
    let mut fill = |path: &Path, paint: &Paint<'_>| {
        tile.fill_path(path, paint, FillRule::Winding, Transform::identity(), None);
    };
    let outer = Area::new(0., 0., w, h);
    fill(&rounded_path(outer, 7.).unwrap(), &paint(0xafb9c4));
    let inside = rounded_path(outer.inset(1.), 6.).unwrap();
    fill(&inside, &paint(0x1c2027));
    let photo = Paint {
        shader: Pattern::new(
            frame.as_ref(),
            SpreadMode::Pad,
            FilterQuality::Nearest,
            1.,
            Transform::from_translate(1., 1.),
        ),
        ..Default::default()
    };
    fill(&inside, &photo);
    if video {
        let (x, y) = (w - 15., h - 15.);
        fill(
            &PathBuilder::from_circle(x, y, 10.).unwrap(),
            &paint(0x10141b),
        );
        let mut play = PathBuilder::new();
        play.move_to(x - 2.5, y - 5.);
        play.line_to(x + 5., y);
        play.line_to(x - 2.5, y + 5.);
        play.close();
        fill(&play.finish().unwrap(), &paint(0xffffff));
    }
    tile
}
