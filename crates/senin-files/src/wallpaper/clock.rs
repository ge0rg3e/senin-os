//! Shared by the wallpaper chooser, desktop and lock screen.
use std::{
    fs, io,
    sync::{Arc, OnceLock},
};
use tiny_skia::{FillRule, Mask, PathBuilder, Transform};
use ttf_parser::{Face, GlyphId, OutlineBuilder};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub mode: u16,
    pub show: u16,
    pub x: u16,
    pub y: u16,
    pub size: u16,
    pub font: u16,
    pub color: u16,
    pub red: u16,
    pub green: u16,
    pub blue: u16,
    pub opacity: u16,
    pub depth: u16,
    pub date: u16,
    pub format: u16,
    pub motion: u16,
    pub speed: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Mode,
    Show,
    X,
    Y,
    Size,
    Font,
    Color,
    Red,
    Green,
    Blue,
    Opacity,
    Depth,
    Date,
    Format,
    Motion,
    Speed,
}
impl Control {
    pub const ALL: [Self; 16] = [
        Self::Mode,
        Self::Show,
        Self::X,
        Self::Y,
        Self::Size,
        Self::Font,
        Self::Color,
        Self::Red,
        Self::Green,
        Self::Blue,
        Self::Opacity,
        Self::Depth,
        Self::Date,
        Self::Format,
        Self::Motion,
        Self::Speed,
    ];
    pub fn name(self) -> &'static str {
        use Control::*;
        match self {
            Mode => "Clock",
            Show => "Show on",
            X => "Horizontal",
            Y => "Vertical",
            Size => "Size",
            Font => "Font",
            Color => "Color",
            Red => "Red",
            Green => "Green",
            Blue => "Blue",
            Opacity => "Opacity",
            Depth => "Overlap",
            Date => "Date",
            Format => "Time",
            Motion => "Desktop motion",
            Speed => "Duration",
        }
    }
    pub fn choices(self) -> &'static [&'static str] {
        use Control::*;
        match self {
            Mode => &["Depth", "Simple", "Off"],
            Show => &["Both", "Desktop", "Lock screen"],
            Font => &[
                "Bold",
                "Regular",
                "Serif",
                "Bold serif",
                "Mono",
                "Bold mono",
                "Tall",
            ],
            Color => &[
                "Auto",
                "White",
                "Black",
                "Cream",
                "Ice",
                "Rose",
                "Custom RGB",
            ],
            Date => &["Show", "Hide"],
            Format => &["24 hours", "12 hours"],
            Motion => &["None", "Fade", "Rise", "Zoom"],
            _ => &[],
        }
    }
    pub fn range(self) -> (u16, u16) {
        use Control::*;
        match self {
            Red | Green | Blue => (0, 255),
            Size => (20, 150),
            Speed => (100, 1600),
            Opacity => (5, 100),
            Depth => (1, 40),
            X | Y => (0, 100),
            _ => (0, self.choices().len() as u16 - 1),
        }
    }
    fn field(self, o: &mut Options) -> &mut u16 {
        use Control::*;
        match self {
            Mode => &mut o.mode,
            Show => &mut o.show,
            X => &mut o.x,
            Y => &mut o.y,
            Size => &mut o.size,
            Font => &mut o.font,
            Color => &mut o.color,
            Red => &mut o.red,
            Green => &mut o.green,
            Blue => &mut o.blue,
            Opacity => &mut o.opacity,
            Depth => &mut o.depth,
            Date => &mut o.date,
            Format => &mut o.format,
            Motion => &mut o.motion,
            Speed => &mut o.speed,
        }
    }
    pub fn value(self, mut o: Options) -> u16 {
        *self.field(&mut o)
    }
    pub fn set(self, o: &mut Options, n: u16) {
        let (lo, hi) = self.range();
        *self.field(o) = n.clamp(lo, hi);
    }
    pub fn label(self, o: Options) -> String {
        let n = self.value(o);
        match self {
            Self::Red | Self::Green | Self::Blue => n.to_string(),
            Self::Speed => format!("{n} ms"),
            Self::Y if n == 0 => "Auto".into(),
            _ => self
                .choices()
                .get(n as usize)
                .map_or_else(|| format!("{n}%"), |s| s.to_string()),
        }
    }
}
impl Default for Options {
    fn default() -> Self {
        Self {
            mode: 0,
            show: 0,
            x: 50,
            y: 0,
            size: 100,
            font: 0,
            color: 0,
            red: 255,
            green: 255,
            blue: 255,
            opacity: 100,
            depth: 30,
            date: 0,
            format: 0,
            motion: 2,
            speed: 800,
        }
    }
}
impl Options {
    pub fn glass() -> Self {
        Self {
            font: 6,
            opacity: 82,
            ..Self::default()
        }
    }

    pub fn path() -> Option<std::path::PathBuf> {
        super::location().map(|p| p.with_file_name("depth-clock.conf"))
    }
    pub(super) fn parse(text: &str) -> Self {
        let mut o = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            if let (Some(k), Ok(n)) = (
                Control::ALL.into_iter().find(|k| k.name() == key),
                value.parse(),
            ) {
                if k != Control::Depth || n != 0 {
                    k.set(&mut o, n);
                }
            }
        }
        // Older versions saved the flat clock as mode 1. Keep explicit Off (2).
        if o.mode == 1 {
            o.mode = 0;
            o.y = 0;
        }
        o
    }
    pub fn load() -> Self {
        Self::path()
            .and_then(|path| fs::read_to_string(path).ok())
            .map(|s| Self::parse(&s))
            .unwrap_or_default()
    }
    pub fn save(self) -> io::Result<()> {
        let path = Self::path().ok_or_else(|| io::Error::other("No configuration folder"))?;
        let parent = path.parent().unwrap();
        fs::create_dir_all(parent)?;
        let stage = super::Temporary::create(parent)?;
        let copy = stage.0.join("clock");
        let text = self.encode();
        fs::write(&copy, &text)?;
        fs::rename(copy, path)?;
        let _ = super::login::clock(&text);
        Ok(())
    }
    pub(super) fn encode(self) -> String {
        Control::ALL
            .into_iter()
            .map(|k| format!("{}={}\n", k.name(), k.value(self)))
            .collect()
    }
}

// Hand-traced coordinates in a 960 x 540 reference. See distro/common/depth/CREDITS.md.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Photo {
    Fuji,
    Lavaredo,
    Monument,
    Custom(Arc<Horizon>),
}

impl Photo {
    // Files copies the selected JPEG to the user's wallpaper path. Match the
    // actual photo, so replacing it with a different image drops the mask.
    pub fn identify(bytes: &[u8]) -> Option<Self> {
        match (bytes.len(), crc32fast::hash(bytes)) {
            (532765, 0x86604597) => Some(Self::Fuji),
            (2300849, 0x43760bf6) => Some(Self::Lavaredo),
            (1857239, 0x89c404c9) => Some(Self::Monument),
            _ => None,
        }
    }

    pub fn fits(&self, (w, h): (i32, i32)) -> bool {
        h >= 540 && w >= h && w * 9 <= h * 20
    }

    fn ridge(&self) -> &'static [(i32, i32)] {
        match self {
            Self::Custom(_) => &[],
            Self::Fuji => &[
                (0, 400),
                (340, 240),
                (366, 226),
                (390, 211),
                (406, 202),
                (425, 193),
                (446, 180),
                (453, 175),
                (458, 178),
                (482, 175),
                (494, 177),
                (503, 174),
                (518, 178),
                (530, 181),
                (544, 190),
                (550, 191),
                (559, 198),
                (582, 207),
                (601, 217),
                (637, 239),
                (960, 400),
            ],
            Self::Lavaredo => &[
                (0, 290),
                (190, 240),
                (203, 226),
                (208, 206),
                (213, 204),
                (219, 214),
                (223, 222),
                (229, 213),
                (232, 214),
                (235, 206),
                (241, 206),
                (244, 196),
                (256, 190),
                (263, 189),
                (268, 202),
                (271, 243),
                (287, 248),
                (292, 221),
                (303, 209),
                (318, 187),
                (327, 179),
                (328, 174),
                (334, 168),
                (338, 167),
                (344, 154),
                (349, 151),
                (350, 147),
                (354, 147),
                (356, 142),
                (361, 141),
                (367, 143),
                (370, 141),
                (376, 143),
                (380, 148),
                (382, 160),
                (388, 160),
                (391, 168),
                (392, 176),
                (396, 177),
                (402, 171),
                (405, 174),
                (409, 190),
                (415, 195),
                (416, 199),
                (421, 201),
                (425, 246),
                (452, 244),
                (466, 221),
                (473, 217),
                (474, 210),
                (484, 202),
                (486, 190),
                (492, 186),
                (502, 185),
                (507, 188),
                (519, 186),
                (532, 189),
                (538, 194),
                (541, 206),
                (548, 211),
                (559, 216),
                (578, 245),
                (960, 330),
            ],
            Self::Monument => &[
                (0, 315),
                (228, 236),
                (229, 194),
                (232, 175),
                (235, 165),
                (239, 163),
                (243, 162),
                (246, 159),
                (254, 160),
                (258, 163),
                (270, 164),
                (278, 163),
                (290, 165),
                (295, 168),
                (303, 170),
                (306, 180),
                (307, 201),
                (313, 202),
                (315, 206),
                (320, 207),
                (322, 180),
                (327, 179),
                (328, 201),
                (332, 230),
                (339, 251),
                (495, 249),
                (515, 233),
                (519, 222),
                (525, 211),
                (535, 206),
                (548, 204),
                (558, 211),
                (562, 240),
                (736, 247),
                (742, 196),
                (751, 194),
                (754, 187),
                (763, 183),
                (764, 178),
                (775, 176),
                (795, 173),
                (825, 175),
                (829, 181),
                (839, 187),
                (840, 192),
                (846, 194),
                (851, 236),
                (960, 279),
            ],
        }
    }

    fn edge(&self, x: f32) -> f32 {
        let points = self.ridge();
        let i = points
            .partition_point(|p| p.0 as f32 <= x)
            .clamp(1, points.len() - 1);
        let (a, b) = points[i - 1];
        let (c, d) = points[i];
        b as f32 + (x - a as f32) * (d - b) as f32 / (c - a) as f32
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Horizon {
    width: i32,
    height: i32,
    rows: Vec<u16>,
    traced: Option<Photo>,
    light: Vec<u8>,
}

impl Horizon {
    // Trace a continuous, high-contrast seam across the photo. The score
    // penalizes jumps so texture and isolated clouds don't dominate the ridge.
    fn detect((width, height): (i32, i32), rgb: &[u8], traced: Option<Photo>) -> Self {
        const W: usize = 480;
        const H: usize = 270;
        let sample = |x: usize, y: usize| {
            let at = 3 * ((y * height as usize / H) * width as usize + x * width as usize / W);
            &rgb[at..at + 3]
        };
        // A small luminance map follows the cover crop, including when the clock moves.
        let mut light = Vec::with_capacity(96 * 54);
        for y in 0..54 {
            for x in 0..96 {
                let p = sample(x * 5 + 2, y * 5 + 2);
                light.push(
                    ((54 * u32::from(p[0]) + 183 * u32::from(p[1]) + 19 * u32::from(p[2])) / 256)
                        as u8,
                );
            }
        }
        let mut profile = Self {
            width,
            height,
            traced,
            light,
            rows: Vec::new(),
        };
        if profile.traced.is_some() {
            return profile;
        }
        let mut cost = [0i32; H];
        let mut prev = vec![0u16; W * H];

        let mut strength = 0;
        for x in 0..W {
            let mut next = [i32::MIN / 2; H];
            for y in 2..H - 2 {
                let top = sample(x, y - 2);
                let bottom = sample(x, y + 1);

                let delta = top
                    .iter()
                    .zip(bottom)
                    .map(|(a, b)| i32::from(a.abs_diff(*b)))
                    .sum::<i32>();
                let (score, source) = (y.saturating_sub(6)..=(y + 6).min(H - 1))
                    .map(|j| (cost[j] - 12 * y.abs_diff(j) as i32, j))
                    .max()
                    .unwrap();
                next[y] = score + delta.min(420) - y.abs_diff(95) as i32 / 4;
                prev[x * H + y] = source as u16;
            }
            cost = next;
        }
        let mut y = (0..H).max_by_key(|&y| cost[y]).unwrap();
        let mut rows = vec![0; W];
        for x in (0..W).rev() {
            let contrast = sample(x, y - 2)
                .iter()
                .zip(sample(x, y + 1))
                .map(|(a, b)| i32::from(a.abs_diff(*b)))
                .sum::<i32>();
            strength += contrast;
            rows[x] = y as u16;
            y = prev[x * H + y] as usize;
        }
        if strength < 30 * W as i32 {
            return profile;
        }
        // Refine only a narrow band around the coarse seam at source resolution.
        // This keeps fine rock edges without running a full 4K path search.
        let (sw, sh) = (width as usize, height as usize);
        let radius = (2 * sh).div_ceil(H);
        let band = 2 * radius + 1;
        let mut back = vec![0u16; sw * band];
        let mut scores = vec![0i32; sh];
        let mut next = vec![0i32; sh];
        let mut previous = 0..sh;
        for x in 0..sw {
            let u = x * W / sw;
            let v = (u + 1).min(W - 1);
            let f = x * W % sw;
            let estimate = (rows[u] as usize * (sw - f) + rows[v] as usize * f) * sh / (sw * H);
            let lo = estimate.saturating_sub(radius).max(1);
            let hi = (estimate + radius + 1).min(sh);
            for y in lo..hi {
                let at = (y * sw + x) * 3;
                let contrast = (0..3)
                    .map(|c| i32::from(rgb[at + c].abs_diff(rgb[at + c - sw * 3])))
                    .sum::<i32>();
                let (score, source) = previous
                    .clone()
                    .map(|j| (scores[j] - 32 * y.abs_diff(j) as i32, j))
                    .max()
                    .unwrap();
                next[y] =
                    score + contrast.min(255) - 24 * y.abs_diff(estimate) as i32 / radius as i32;
                back[x * band + y % band] = source as u16;
            }
            previous = lo..hi;
            std::mem::swap(&mut scores, &mut next);
        }
        let mut y = previous.max_by_key(|&j| scores[j]).unwrap();
        profile.rows.resize(sw, 0);
        for x in (0..sw).rev() {
            profile.rows[x] = y as u16;
            y = back[x * band + y % band] as usize;
        }
        profile
    }
    fn brightness(&self, w: f32, h: f32, left: f32, top: f32, tw: f32, th: f32) -> f32 {
        let (sw, sh) = (self.width as f32, self.height as f32);
        let scale = (w / sw).max(h / sh);
        let mut total = 0.;
        for j in 0..8 {
            for i in 0..24 {
                let x = left + tw * (i as f32 + 0.5) / 24.;
                let y = top + th * (j as f32 + 0.5) / 8.;
                let u = ((x - w / 2.) / (scale * sw) + 0.5) * 96.;
                let v = ((y - h / 2.) / (scale * sh) + 0.5) * 54.;
                total += self.light[(v as usize).min(53) * 96 + (u as usize).min(95)] as f32;
            }
        }
        total / 192.
    }
    fn edge(&self, x: f32, w: f32, h: f32) -> f32 {
        if let Some(photo) = &self.traced {
            let scale = (w / 960.).max(h / 540.);
            return h / 2. + (photo.edge(480. + (x - w / 2.) / scale) - 270.) * scale;
        }
        if self.rows.is_empty() {
            return h;
        }
        let sw = self.width as f32;
        let sh = self.height as f32;
        let scale = (w / sw).max(h / sh);
        let u = (((x - w / 2.) / (scale * sw) + 0.5) * sw - 0.5).clamp(0., sw - 1.);
        let a = self.rows[u as usize] as f32;
        let b = self.rows[u.ceil() as usize] as f32;
        h / 2. + ((a + (b - a) * u.fract()) / sh - 0.5) * sh * scale
    }
}

// A separable 1-2-1 filter softens large numerals by less than a pixel.
// Keep only three rows of coverage, even at 4K.
fn smooth_ink(mask: &mut Mask, x: std::ops::Range<usize>, y: std::ops::Range<usize>) {
    let stride = mask.width() as usize;
    if x.len() < 3 || y.len() < 3 {
        return;
    }
    let mut rows = vec![0u16; 3 * x.len()];
    let pixels = mask.data_mut();
    for (n, j) in y.enumerate() {
        let src = &pixels[j * stride + x.start..j * stride + x.end];
        let row = &mut rows[n % 3 * x.len()..][..x.len()];
        for (p, w) in row[1..].iter_mut().zip(src.windows(3)) {
            *p = u16::from(w[0]) + 2 * u16::from(w[1]) + u16::from(w[2]);
        }
        if n < 2 {
            continue;
        }
        let line = |delta: usize| &rows[((n - delta) % 3) * x.len()..][..x.len()];
        let (a, b, c) = (line(2), line(1), line(0));
        let out = &mut pixels[(j - 1) * stride + x.start..(j - 1) * stride + x.end];
        for i in 1..x.len() - 1 {
            out[i] = ((a[i] + 2 * b[i] + c[i] + 8) >> 4) as u8;
        }
    }
}

// Keep the original curves until the final scale and fractional position are known.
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

struct Lettering {
    font: Face<'static>,
    scale: f32,
    stretch: f32,
}
impl Lettering {
    fn new(index: u16, size: f32, stretch: f32) -> Option<Self> {
        let font = face(index)?;
        let scale = size / f32::from(font.units_per_em());
        Some(Self {
            font,
            scale,
            stretch,
        })
    }
    fn glyph(&self, ch: char) -> GlyphId {
        self.font.glyph_index(ch).unwrap_or(GlyphId(0))
    }
    fn width(&self, ch: char) -> f32 {
        f32::from(
            self.font
                .glyph_hor_advance(self.glyph(ch))
                .unwrap_or_default(),
        ) * self.scale
            * self.stretch
    }
    fn draw(&self, mask: &mut Mask, ch: char, x: f32, y: f32) {
        let mut outline = Outline(PathBuilder::new());
        self.font.outline_glyph(self.glyph(ch), &mut outline);
        if let Some(path) = outline.0.finish() {
            let transform =
                Transform::from_row(self.scale * self.stretch, 0., 0., -self.scale, x, y);
            mask.fill_path(&path, FillRule::Winding, true, transform);
        }
    }
}
fn face(index: u16) -> Option<Face<'static>> {
    static FONTS: [OnceLock<Option<Vec<u8>>>; 6] = [const { OnceLock::new() }; 6];
    let index = if index == 6 { 1 } else { index as usize };
    let file = [
        "DejaVuSans-Bold",
        "DejaVuSans",
        "DejaVuSerif",
        "DejaVuSerif-Bold",
        "DejaVuSansMono",
        "DejaVuSansMono-Bold",
    ]
    .get(index)?;
    let bytes = FONTS[index]
        .get_or_init(|| fs::read(format!("/usr/share/fonts/truetype/dejavu/{file}.ttf")).ok())
        .as_ref()?;
    Face::parse(bytes, 0).ok()
}

#[derive(Clone, Copy, Debug)]
pub struct Placement {
    horizontal: f32,
    vertical: f32,
    y: f32,
}
impl Placement {
    pub fn moved(self, mut o: Options, dx: f32, dy: f32) -> Options {
        if dx != 0. {
            o.x = (o.x as f32 + 100. * dx / self.horizontal)
                .round()
                .clamp(0., 100.) as u16;
        }
        if dy != 0. {
            o.y = (1. + 99. * (self.y + dy) / self.vertical)
                .round()
                .clamp(1., 100.) as u16;
        }
        o
    }
}
impl Photo {
    pub fn from_rgb(bytes: &[u8], size: (i32, i32), rgb: &[u8]) -> Option<Self> {
        Self::from_pixels(Self::identify(bytes), size, rgb)
    }
    pub(super) fn from_pixels(trace: Option<Self>, size: (i32, i32), rgb: &[u8]) -> Option<Self> {
        if size.0 <= 0 || size.1 <= 0 || rgb.len() != size.0 as usize * size.1 as usize * 3 {
            return None;
        }
        Some(Self::Custom(Arc::new(Horizon::detect(size, rgb, trace))))
    }

    fn style(&self) -> (f32, u32) {
        match self {
            Self::Fuji => (218., 0xfff9ee),
            Self::Lavaredo => (183., 0xfff5df),
            Self::Monument => (199., 0x602638),
            Self::Custom(h) if h.traced.is_some() => h.traced.as_ref().unwrap().style(),
            Self::Custom(_) => (204., 0xffffff),
        }
    }

    // Create a premultiplied BGRA overlay for both rendering backends.
    pub fn layer(
        &self,
        size: (i32, i32),
        o: Options,
        time: &str,
        date: &str,
        lock: bool,
    ) -> Option<(i32, Vec<u8>)> {
        self.preview_layer(size, o, time, date, lock)
            .map(|(height, pixels, _)| (height, pixels))
    }
    // Return the rendered position and available travel for direct manipulation.

    pub fn preview_layer(
        &self,
        (width, height): (i32, i32),
        o: Options,
        time: &str,
        date: &str,
        lock: bool,
    ) -> Option<(i32, Vec<u8>, Placement)> {
        if width <= 0 || height <= 0 || o.mode == 2 || o.show == if lock { 1 } else { 2 } {
            return None;
        }
        let (w, h) = (width as f32, height as f32);
        let (base, auto) = self.style();
        let scale = (w / 960.).max(h / 540.);
        let top = h * 0.5 - 270. * scale;
        let normal = (top + scale * base).clamp(h * 0.28, h * 0.45);
        let stretch = if o.font == 6 { 0.64 } else { 1. };
        let factor = o.size as f32 / 100.;
        let size = (((normal - 0.096 * h) / 0.75).min(0.224 * w) * factor)
            .min(h * if lock { 0.44 } else { 0.68 })
            .min(w * 0.30 / stretch);
        let time = if o.format == 1 {
            let (hh, mm) = time.split_once(':')?;
            format!("{:02}:{mm}", (hh.parse::<u32>().ok()? + 11) % 12 + 1)
        } else {
            time.to_owned()
        };
        let mut edge: Vec<f32> = (0..width)
            .map(|x| {
                let x = x as f32 + 0.5;
                match self {
                    Self::Custom(profile) => profile.edge(x, w, h),
                    _ => top + scale * self.edge(480. + (x - w * 0.5) / scale),
                }
            })
            .collect();
        let mut digits = Lettering::new(o.font, size, stretch)?;
        let tracking = if o.font == 6 { -0.045 } else { -0.07 };
        let natural_width = time.chars().map(|ch| digits.width(ch)).sum::<f32>()
            + tracking * size * stretch * time.chars().count().saturating_sub(1) as f32;
        let measure = |tw: f32| {
            let left = w * 0.035 + (w * 0.93 - tw) * o.x as f32 / 100.;
            let ridge = edge[left.max(0.) as usize..((left + tw).ceil() as usize).min(edge.len())]
                .iter()
                .copied()
                .fold(h, f32::min);
            (left, ridge)
        };
        let px = (h * 0.031 * factor.sqrt()).min(w * 0.045);
        let date_margin = if o.date == 0 { px * 1.95 } else { 0. };
        let overlap_fraction = 0.75 * (o.depth.min(40) as f32 / 100.);
        // Fit the digits and date together above the highest point under the clock.
        // Narrowing the span can only move that point down, so one pass suffices.
        let (_, peak) = measure(natural_width);
        let fit = if peak >= 0.105 * h && peak < h {
            ((peak - h * 0.025) / (size * (0.76 - overlap_fraction) + date_margin)).clamp(0.25, 1.)
        } else {
            1.
        };
        digits.scale *= fit;
        let size = size * fit;
        let px = px * fit;
        let tw = natural_width * fit;
        let advance = |c| digits.width(c) + tracking * size * stretch;
        let (left, ridge) = measure(tw);
        let center = left + tw / 2.;
        let min_y = h * 0.025 + size * 0.76 + date_margin * fit;
        let max_y = (if lock { h * 0.44 } else { h * 0.94 }).max(min_y);
        let overlap = size * overlap_fraction;
        let depth = ridge < h;
        let max_y = if depth {
            max_y.min(ridge + overlap).max(min_y)
        } else {
            max_y
        };
        let baseline = if o.y != 0 {
            min_y + (max_y - min_y) * (o.y - 1) as f32 / 99.
        } else if depth && ridge >= h * 0.105 && ridge < max_y {
            ridge + overlap.min(size * 0.18)
        } else {
            normal
        }
        .clamp(min_y, max_y);
        let placement = Placement {
            horizontal: ((w * 0.93 - tw) / w).max(0.001),
            vertical: ((max_y - min_y) / h).max(0.001),
            y: (baseline - min_y) / h,
        };
        if baseline - ridge > overlap + 1. {
            edge.fill(h);
        }
        let auto = match self {
            Self::Custom(profile) if o.color == 0 => {
                let light = profile.brightness(w, h, left, baseline - size * 0.75, tw, size * 0.65);
                if light >= 204. {
                    0x101c30
                } else {
                    0xfffcf6
                }
            }
            _ => auto,
        };
        let ink = match o.color {
            1 => 0xffffff,
            2 => 0x080a12,
            3 => 0xffefd0,
            4 => 0xb9e8ff,
            5 => 0xffbcc9,
            6 => u32::from_be_bytes([0, o.red as u8, o.green as u8, o.blue as u8]),
            _ => auto,
        };
        let [_, r, g, b] = ink.to_be_bytes();
        let bottom = if lock {
            height
        } else {
            ((baseline + size * 0.05).ceil() as i32)
                .max(height / 2)
                .min(height)
        };
        let mut mask = Mask::new(width as u32, bottom as u32)?;
        let mut pen = left;
        for ch in time.chars() {
            if ch == ':' {
                let mut dots = PathBuilder::new();
                for offset in [0.535, 0.294] {
                    dots.push_circle(
                        pen + digits.width(ch) / 2.,
                        baseline - size * offset,
                        size * 0.068 * stretch,
                    );
                }
                mask.fill_path(
                    &dots.finish()?,
                    FillRule::Winding,
                    true,
                    Transform::identity(),
                );
            } else {
                digits.draw(&mut mask, ch, pen, baseline);
            }
            pen += advance(ch);
        }
        // Smooth only the digit coverage, leaving the photograph and date untouched.
        if size >= 100. {
            let x0 = (left - 4.).max(0.) as usize;
            let x1 = ((left + tw + 4.).ceil() as usize).min(width as usize);
            let y0 = (baseline - size * 0.82 - 4.).max(0.) as usize;
            let y1 = ((baseline + size * 0.05 + 4.).ceil() as usize).min(bottom as usize);
            smooth_ink(&mut mask, x0..x1, y0..y1);
        }
        // Clip the antialiased time to the skyline before drawing the date.
        for (y, row) in mask
            .data_mut()
            .chunks_exact_mut(width as usize)
            .enumerate()
            .skip(ridge as usize)
            .take((baseline + size * 0.06 - ridge).ceil() as usize)
        {
            for (alpha, &cut) in row.iter_mut().zip(&edge) {
                if *alpha != 0 {
                    *alpha = (f32::from(*alpha) * (cut - y as f32).clamp(0., 1.)).round() as u8;
                }
            }
        }
        if o.date == 0 {
            let label = Lettering::new(0, px, 1.)?;
            let length = date.chars().map(|ch| label.width(ch)).sum::<f32>();
            let mut x = (center - length / 2.).clamp(0., (w - length).max(0.));
            let y = baseline - size * 0.76 - px * 0.75;
            for ch in date.chars() {
                label.draw(&mut mask, ch, x, y);
                x += label.width(ch);
            }
        }
        let mask = mask.data();
        let mut pixels = Vec::with_capacity(mask.len() * 4);
        for &coverage in mask {
            let a = u32::from(coverage) * u32::from(o.opacity) / 100;
            let channel = |v: u8| ((u32::from(v) * a + 127) / 255) as u8;
            pixels.extend([channel(b), channel(g), channel(r), a as u8]);
        }
        Some((bottom, pixels, placement))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn photo_detection_tracks_a_ridge_and_ignores_flat_images() {
        let mut rgb = vec![235; 480 * 270 * 3];
        let Photo::Custom(flat) = Photo::from_rgb(&[], (480, 270), &rgb).unwrap() else {
            panic!()
        };
        assert!(flat.rows.is_empty());
        for (i, p) in rgb.chunks_exact_mut(3).enumerate() {
            if i / 480 >= 80 + (i % 480).abs_diff(240) / 4 {
                p.fill(25);
            }
        }
        let Photo::Custom(profile) = Photo::from_rgb(&[], (480, 270), &rgb).unwrap() else {
            panic!()
        };
        assert!((profile.edge(480., 960., 540.) - 160.).abs() < 6.);
        assert!((profile.edge(0., 960., 540.) - 280.).abs() < 6.);
        for photo in [Photo::Fuji, Photo::Lavaredo, Photo::Monument] {
            assert!(photo.ridge().windows(2).all(|p| p[0].0 < p[1].0));
        }
    }
    #[test]
    fn auto_fit_keeps_high_custom_peaks_in_front_of_the_time() {
        let mut rgb = vec![175; 480 * 270 * 3];
        for (i, p) in rgb.chunks_exact_mut(3).enumerate() {
            if i / 480 >= 53 + (i % 480).abs_diff(258) / 3 {
                p.fill(25);
            }
        }
        let photo = Photo::from_rgb(&[], (480, 270), &rgb).unwrap();
        let Photo::Custom(horizon) = &photo else {
            panic!()
        };
        for o in [Options::default(), Options::glass()] {
            for lock in [false, true] {
                let (_, pixels) = photo
                    .layer((960, 540), o, "21:07", "Thursday", lock)
                    .unwrap();
                let mut ink = 0;
                let mut contact = 0;
                for (i, p) in pixels.chunks_exact(4).enumerate() {
                    if p[3] == 0 {
                        continue;
                    }
                    let distance =
                        horizon.edge((i % 960) as f32 + 0.5, 960., 540.) - (i / 960) as f32;
                    assert!(distance >= 0.);
                    if distance < 2. {
                        contact += 1;
                    }
                    ink += 1;
                }
                assert!(
                    ink > 2000 && contact > 5,
                    "{ink} visible, {contact} at foreground"
                );
            }
        }
    }

    #[test]
    fn large_digits_have_soft_edges_and_opaque_interiors() {
        let mut mask = Mask::new(32, 16).unwrap();
        for row in mask.data_mut().chunks_exact_mut(32) {
            row[12..].fill(255);
        }
        smooth_ink(&mut mask, 0..32, 0..16);
        let edge = &mask.data()[8 * 32 + 9..8 * 32 + 15];
        assert_eq!(edge, &[0, 0, 64, 191, 255, 255]);
    }

    #[test]
    fn fuji_never_splits_digits_at_the_overlap_limit() {
        let o = Options {
            font: 1,
            x: 58,
            y: 6,
            size: 102,
            ..Default::default()
        };
        let (_, pixels) = Photo::Fuji
            .layer((960, 540), o, "20:42", "Thursday", false)
            .unwrap();
        let mut visible = 0;
        for (i, p) in pixels.chunks_exact(4).enumerate() {
            if p[3] > 0 {
                visible += 1;
                assert!((i / 960) as f32 <= Photo::Fuji.edge((i % 960) as f32 + 0.5));
            }
        }
        assert!(visible > 10000);
    }

    #[test]
    fn auto_color_follows_the_clock_across_a_split_photo() {
        let mut rgb = vec![0; 480 * 270 * 3];
        for (i, p) in rgb.chunks_exact_mut(3).enumerate() {
            if i % 480 >= 240 {
                p.fill(255)
            }
        }
        let photo = Photo::from_rgb(&[], (480, 270), &rgb).unwrap();
        for x in [0, 100] {
            let o = Options {
                size: 40,
                x,
                ..Default::default()
            };
            let (_, pixels) = photo
                .layer((480, 270), o, "10:42", "Sunday", false)
                .unwrap();
            let ink = pixels.chunks_exact(4).find(|p| p[3] == 255).unwrap();
            assert_eq!(ink[2] > 200, x == 0);
        }
    }

    #[test]
    fn only_clock_ink_changes_wallpaper_pixels() {
        for lock in [false, true] {
            let (_, pixels) = Photo::Fuji
                .layer((960, 540), Options::glass(), "20:55", "Thursday", lock)
                .unwrap();
            let mut ink = 0;
            let mut outline = 0;
            for (i, p) in pixels.chunks_exact(4).enumerate() {
                if !(270..690).contains(&(i % 960)) || i / 960 > 225 {
                    assert_eq!(p, [0; 4]);
                }
                if p[3] > 0 {
                    ink += 1;
                }
                if (1..209).contains(&p[3]) {
                    outline += 1;
                }
            }
            assert!(ink > 5000 && outline > 500);
        }
    }

    #[test]
    fn legacy_flat_clocks_use_depth_but_off_stays_off() {
        let o = Options::parse("Clock=1\nVertical=27\nOverlap=0");
        assert_eq!((o.mode, o.y, o.depth), (0, 0, 30));
        assert_eq!(Options::parse("Clock=2").mode, 2);
    }

    #[test]
    fn settings_are_bounded_and_scope_both_screens() {
        let mut o = Options::parse("Clock=0\nShow on=2\nRed=500\nSize=0\nOpacity=bad\nUnknown=3");
        assert_eq!((o.red, o.size, o.opacity), (255, 20, 100));
        let render = |o, lock| Photo::Fuji.layer((480, 270), o, "17:32", "Sunday", lock);
        assert!(render(o, false).is_none());
        assert!(render(o, true).is_some());
        o.show = 1;
        assert!(render(o, true).is_none());
        for font in 0..=6 {
            o.font = font;
            o.format = 1;
            o.size = 150;
            o.y = 100;
            o.x = 100;
            let (_, pixels) = render(o, false).unwrap();
            assert!(pixels.chunks_exact(4).any(|p| p[3] > 200));
            assert!(pixels
                .chunks_exact(4)
                .all(|p| p[..3].iter().all(|v| *v <= p[3])));
        }
        o.mode = 2;
        assert!(render(o, false).is_none());
    }
}
