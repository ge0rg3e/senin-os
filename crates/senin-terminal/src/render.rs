use std::{collections::HashMap, fs, num::NonZeroU16};

use crate::{Terminal, Tool};
use fontdue::{Font, Metrics};
use portable_pty::PtySize;
use senin_display::Configure;
use senin_ui::{Area, Canvas, Fonts, BG, HEADER_HEIGHT, MUTED, TEAL, TEXT};
use vt100::{Color, CursorStyle};

use crate::Error;

type Rgb = [u8; 3];
const BACKGROUND: Rgb = [28, 29, 31];
const LIGHT_BACKGROUND: Rgb = [246, 246, 247];
const FOREGROUND: Rgb = [241, 240, 235];

pub(super) fn defaults(light: bool) -> (Rgb, Rgb) {
    if light {
        ([35, 35, 38], LIGHT_BACKGROUND)
    } else {
        (FOREGROUND, BACKGROUND)
    }
}

const SELECTION: Rgb = [90, 70, 44];
const INSET: usize = 12;
const TOP: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct CellSize {
    font: usize,
    width: usize,
    height: usize,
    descent: usize,
}

impl Default for CellSize {
    fn default() -> Self {
        Self::new(15)
    }
}

impl CellSize {
    fn new(font: usize) -> Self {
        let font = font.clamp(9, 40);
        Self {
            font,
            width: (font * 3 + 2) / 5,
            height: (font * 3).div_ceil(2),
            descent: (font + 1) / 3,
        }
    }

    pub fn zoom(self, key: senin_display::Key, mods: senin_display::Modifiers) -> Option<Self> {
        use senin_display::Key;
        if !mods.ctrl || mods.alt || mods.logo {
            return None;
        }
        match key {
            Key::Text('+' | '=') => Some(Self::new(self.font + 1)),
            Key::Text('-') => Some(Self::new(self.font - 1)),
            Key::Text('0') => Some(Self::default()),
            _ => None,
        }
    }
}

const HEADER: usize = HEADER_HEIGHT as usize;

pub(crate) struct Grid {
    pub size: CellSize,
    pub rows: NonZeroU16,
    pub cols: NonZeroU16,
}

impl Grid {
    pub fn from_config(config: Configure, size: CellSize) -> Self {
        let length = |pixels: u32, cell, minimum| {
            let cells = ((pixels as usize).saturating_sub(INSET * 2) / cell) as u16;
            NonZeroU16::new(cells.max(minimum)).unwrap()
        };
        Self {
            size,
            rows: length(config.height.saturating_sub(HEADER as u32), size.height, 1),
            cols: length(config.width, size.width, 2),
        }
    }

    pub fn pty_size(&self) -> PtySize {
        PtySize {
            rows: self.rows.get(),
            cols: self.cols.get(),
            pixel_width: self.cols.get() * self.size.width as u16,
            pixel_height: self.rows.get() * self.size.height as u16,
        }
    }

    // Mouse reports use one-based cell coordinates. Selection positions
    // instead round to the nearest boundary between characters.
    pub fn mouse_cell(&self, (x, y): (i32, i32)) -> (u16, u16) {
        let col = x.saturating_sub(INSET as i32) / self.size.width as i32;
        let row = y.saturating_sub((HEADER + TOP) as i32) / self.size.height as i32;
        (
            col.clamp(0, i32::from(self.cols.get() - 1)) as u16 + 1,
            row.clamp(0, i32::from(self.rows.get() - 1)) as u16 + 1,
        )
    }

    // Reject the header and padding instead of clamping them onto a link.
    pub fn link_cell(&self, point: (i32, i32)) -> Option<crate::links::Cell> {
        let (x, y) = point;
        if !(INSET..INSET + self.cols.get() as usize * self.size.width).contains(&(x as usize))
            || !(HEADER + TOP..HEADER + TOP + self.rows.get() as usize * self.size.height)
                .contains(&(y as usize))
        {
            return None;
        }
        let (col, row) = self.mouse_cell(point);
        Some((row - 1, col - 1))
    }

    pub fn text_position(&self, x: i32, y: i32) -> (u16, u16) {
        let column = ((x - INSET as i32 + self.size.width as i32 / 2) / self.size.width as i32)
            .clamp(0, i32::from(self.cols.get()));
        let row = ((y - (HEADER + TOP) as i32) / self.size.height as i32)
            .clamp(0, i32::from(self.rows.get() - 1));
        (row as u16, column as u16)
    }
}

// vt100 can split flags, skin tones and joined sequences over multiple
// cells. Shape them together without changing the PTY's cursor positions.
fn cell_emoji(screen: &vt100::Screen, row: u16, col: u16) -> Option<(senin_ui::emoji::Emoji, u16)> {
    let first = screen.cell(row, col)?;
    let text = first.contents();
    if text.is_ascii() {
        return None;
    }
    let mut cluster = std::borrow::Cow::Borrowed(text);
    let mut span = if first.is_wide() { 2 } else { 1 };
    while let Some(next) = screen.cell(row, col + span) {
        let Some(ch) = next.contents().chars().next() else {
            break;
        };
        let regional = |c: char| matches!(c, '\u{1f1e6}'..='\u{1f1ff}');
        let flag_pair = regional(ch) && cluster.len() == 4 && cluster.starts_with(regional);
        if cluster.len() >= 128
            || !(cluster.ends_with('\u{200d}')
                || flag_pair
                || matches!(ch, '\u{1f3fb}'..='\u{1f3ff}'))
        {
            break;
        }
        cluster.to_mut().push_str(next.contents());
        span += if next.is_wide() { 2 } else { 1 };
    }
    senin_ui::emoji::lookup(&cluster).map(|emoji| (emoji, span))
}

const TIP_HEIGHT: usize = 30;

fn tooltip_position(
    w: usize,
    h: usize,
    pointer_x: usize,
    row: usize,
    cell_height: usize,
    desired: usize,
) -> Option<(usize, usize, usize)> {
    let margin = 6;
    let width = desired.min(w.saturating_sub(2 * margin));
    if width < 32 {
        return None;
    }
    let x = (pointer_x + 10).min(w - margin - width);
    let below = row + cell_height + margin;
    let y = if below + TIP_HEIGHT + margin <= h {
        below
    } else {
        row.checked_sub(TIP_HEIGHT + margin)?
    };
    (y >= HEADER + margin && y + TIP_HEIGHT <= h).then_some((x, y, width))
}

pub(crate) struct Renderer {
    ui: Fonts,
    fonts: [Font; 4],
    glyphs: HashMap<(char, usize, usize, usize), (Metrics, Vec<u8>)>,
    frame: Frame,
}

impl Renderer {
    pub fn new() -> Result<Self, Error> {
        let load = |suffix| -> Result<_, Error> {
            let path = format!("/usr/share/fonts/truetype/dejavu/DejaVuSansMono{suffix}.ttf");
            Ok(Font::from_bytes(fs::read(path)?, Default::default())?)
        };
        Ok(Self {
            ui: Fonts::load()?,
            fonts: [
                load("")?,
                load("-Bold")?,
                load("-Oblique")?,
                load("-BoldOblique")?,
            ],
            glyphs: HashMap::new(),
            frame: Frame::default(),
        })
    }

    pub fn draw(&mut self, terminal: &Terminal) -> &[u8] {
        let config = terminal.config;
        let chrome = &terminal.chrome;
        let hovered = terminal.hovered_link();
        let light = terminal.settings.get(senin_display::Setting::LightTheme) != 0;
        let (_, background) = defaults(light);
        let [_, r, g, b] = senin_ui::accents(light)
            [terminal.settings.get(senin_display::Setting::Accent) as usize]
            .to_be_bytes();
        let cursor_rgb = [r, g, b];
        self.frame.w = config.width as usize;
        self.frame.h = config.height as usize;
        self.frame
            .pixels
            .resize(self.frame.w * self.frame.h, rgba(background));
        self.frame.pixels.fill(rgba(background));
        for i in terminal.visible() {
            self.draw_pane(terminal, i, hovered.as_ref(), cursor_rgb);
        }
        let pair = terminal.pair(terminal.active);
        if let Some((_, split)) = pair {
            let right = split.panes(config)[1];
            let line = if terminal.resizing || split.on_divider(config, terminal.pointer) {
                cursor_rgb
            } else if light {
                [187, 188, 193]
            } else {
                [69, 70, 75]
            };
            let active = terminal.pane(terminal.active);
            if split.stacked {
                self.frame.rect(0, right.y as usize, self.frame.w, 1, line);
                self.frame
                    .rect(0, active.y as usize, 2, active.h as usize, cursor_rgb);
            } else {
                self.frame
                    .rect(right.x as usize, HEADER, 1, self.frame.h, line);
                self.frame
                    .rect(active.x as usize, HEADER, active.w as usize, 2, cursor_rgb);
            }
        }
        let mut header = Canvas::new(
            senin_ui::Pixmap::new(config.width, HEADER as u32).unwrap(),
            1.,
            &self.ui,
        );
        header.appearance(terminal.settings);
        header.fill(
            Area::new(0., 0., config.width as f32, HEADER_HEIGHT),
            0.,
            BG,
        );
        let (start, end) = terminal.tab_space();
        if start > 44. {
            header.text(
                Area::new(45., 0., 73., HEADER_HEIGHT),
                "Terminal",
                13.5,
                TEXT,
                true,
                false,
            );
        }
        header.fill(
            Area::new(config.width as f32 - 126., 14., 1., 17.),
            0.,
            0x404143,
        );
        let target = terminal.drop_target();
        for (a, tool) in terminal.tools() {
            match tool {
                Tool::Tab(i) => {
                    let paired = terminal.pair(i).is_some();
                    header.tab(
                        a,
                        if paired { "split" } else { "term" },
                        &terminal.sessions[i].pty.process_title(),
                        terminal.active == i,
                        terminal.visible().contains(&i) || target == Some(i),
                    );
                    if target == Some(i) {
                        header.outline_alpha(a, 10., TEAL, 255);
                    }
                }
                Tool::Split(stacked) => {
                    let enabled = pair.is_some_and(|(_, s)| s.stacked == stacked);
                    let over = a.contains((terminal.pointer.0 as f32, terminal.pointer.1 as f32));
                    if enabled || over {
                        header.fill(a, 8., senin_ui::HOVER);
                    }
                    let ink = if enabled { TEAL } else { MUTED };
                    let (x, y) = (a.x + 16., a.y + 16.);
                    if stacked {
                        header.outline_alpha(Area::new(x - 7., y - 6., 14., 12.), 1.5, ink, 255);
                        header.fill(Area::new(x - 6., y, 12., 1.), 0., ink);
                    } else {
                        header.icon(x, y, 18., "split", ink);
                    }
                }
                Tool::Close(_) => {}
                Tool::New => header.icon(a.x + 16., HEADER_HEIGHT / 2., 17., "plus", MUTED),
                Tool::Copy | Tool::Search => {} // Keyboard shortcuts only.
            }
        }
        if let Some(q) = &terminal.search {
            let a = Area::new(start, 8., (end - start - 4.).max(40.), 28.);
            header.fill(a, 9., senin_ui::HOVER);
            header.outline_alpha(a, 9., TEAL, 220);
            terminal.find.paint(
                &mut header,
                Area::new(a.x + 8., a.y, a.w - 16., a.h),
                q,
                "Find in terminal",
                13.,
                true,
            );
        }
        let n = self.frame.h.min(HEADER) * self.frame.w * 4;
        bytemuck::cast_slice_mut::<_, u8>(&mut self.frame.pixels)[..n]
            .copy_from_slice(&header.pixels.data()[..n]);
        if let Some(link) = hovered {
            let label = link.target.label();
            let top = terminal.pane(terminal.active).y as usize + TOP;
            let (x, y) = terminal.pointer;
            let height = terminal.size.height;
            let row = top + (y as usize - top) / height * height;
            let width = header.label_width(label, 12.).ceil() as usize + 22;
            if let Some((x, y, w)) =
                tooltip_position(self.frame.w, self.frame.h, x as usize, row, height, width)
            {
                let mut tip = Canvas::new(
                    senin_ui::Pixmap::new(w as u32, TIP_HEIGHT as u32).unwrap(),
                    1.,
                    &self.ui,
                );
                tip.appearance(terminal.settings);
                // Preserve the terminal contents under the rounded corners.
                let start = y * self.frame.w + x;
                let rows = self.frame.pixels[start..]
                    .chunks_mut(self.frame.w)
                    .take(TIP_HEIGHT);
                for (line, dst) in rows.zip(tip.pixels.data_mut().chunks_exact_mut(w * 4)) {
                    dst.copy_from_slice(bytemuck::cast_slice(&line[..w]));
                }
                let area = Area::new(0., 0., w as f32, TIP_HEIGHT as f32);
                tip.fill(area, 7., senin_ui::WELL);
                tip.outline_alpha(area, 7., MUTED, 110);
                tip.text(
                    Area::new(10., 0., area.w - 20., area.h),
                    label,
                    12.,
                    TEXT,
                    false,
                    false,
                );
                for (line, src) in self.frame.pixels[start..]
                    .chunks_mut(self.frame.w)
                    .zip(tip.pixels.data().chunks_exact(w * 4))
                {
                    line[..w].copy_from_slice(bytemuck::cast_slice(src));
                }
            }
        }
        chrome.paint(
            bytemuck::cast_slice_mut(&mut self.frame.pixels),
            config.width,
            config.height,
            senin_ui::Mark::Terminal,
            light,
        );
        bytemuck::cast_slice(&self.frame.pixels)
    }

    fn draw_pane(
        &mut self,
        terminal: &Terminal,
        i: usize,
        hovered: Option<&crate::links::Link>,
        cursor_rgb: Rgb,
    ) {
        let light = terminal.settings.get(senin_display::Setting::LightTheme) != 0;
        let (foreground, background) = defaults(light);
        let size = terminal.size;
        let active = terminal.active == i;
        let focused = active && terminal.focused;
        let selection = terminal.selection().filter(|_| active);
        let hovered = hovered.filter(|_| active);
        let screen = terminal.sessions[i].parser.screen();
        let pane = terminal.pane(i);
        let mut last_text = None;
        let (rows, cols) = screen.size();
        let style = screen.cursor_style();
        let cursor = (active && !screen.hide_cursor() && screen.scrollback() == 0)
            .then(|| screen.cursor_position());
        for row in 0..rows.get() {
            let mut covered_until = 0;
            for col in 0..cols.get() {
                if col < covered_until {
                    continue;
                }
                let Some(cell) = screen.cell(row, col) else {
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let x = pane.x as usize + INSET + usize::from(col) * size.width;
                let y = pane.y as usize + TOP + usize::from(row) * size.height;
                let emoji = cell_emoji(screen, row, col);
                let span = emoji.map_or(if cell.is_wide() { 2 } else { 1 }, |(_, span)| span);
                covered_until = col + span;
                let width = size.width * usize::from(span);
                let mut fg = color(cell.fgcolor(), foreground);
                let mut bg = color(cell.bgcolor(), background);
                if cell.inverse() {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if cell.dim() {
                    fg = blend(bg, fg, 165);
                }
                if selection
                    .as_ref()
                    .is_some_and(|text| text.contains(&(row, col)))
                {
                    bg = SELECTION;
                    fg = FOREGROUND;
                }
                let at_cursor = cursor == Some((row, col));
                let cursor_block = at_cursor
                    && focused
                    && matches!(
                        style,
                        CursorStyle::Default | CursorStyle::BlinkBlock | CursorStyle::SteadyBlock
                    );
                if cursor_block {
                    (fg, bg) = (background, cursor_rgb);
                }
                if bg != background {
                    self.frame.rect(x, y, width, size.height, bg);
                }
                // Leave block art, emoji and explicitly concealed text untouched.
                let graphics = cell
                    .contents()
                    .starts_with(|ch| matches!(ch, '\u{2580}'..='\u{259f}'));
                let concealed = fg == bg
                    && cell.fgcolor() != Color::Default
                    && cell.bgcolor() != Color::Default;
                if !graphics
                    && !concealed
                    && emoji.is_none()
                    && (cell.has_contents() || cell.underline())
                {
                    let key = (fg, bg, cell.dim());
                    fg = match last_text {
                        Some((previous, ink)) if previous == key => ink,
                        _ => {
                            let ink = readable_text(fg, bg, cell.dim());
                            last_text = Some((key, ink));
                            ink
                        }
                    };
                }
                if let Some((emoji, _)) = emoji {
                    let side = width.min(size.height - 2);
                    let left = x + (width - side) / 2;
                    let top = y + (size.height - side) / 2;
                    emoji.paint(side, |dx, dy, [r, g, b, a]| {
                        let frame = &mut self.frame;
                        if left + dx < frame.w && top + dy < frame.h {
                            let alpha = if cell.dim() {
                                a.saturating_sub(a / 3)
                            } else {
                                a
                            };
                            frame.pixels[(top + dy) * frame.w + left + dx] =
                                rgba(blend(bg, [r, g, b], alpha));
                        }
                    });
                } else {
                    let face = usize::from(cell.bold()) + 2 * usize::from(cell.italic());
                    for ch in cell
                        .contents()
                        .chars()
                        .filter(|ch| !matches!(ch, '\u{fe0f}' | '\u{fe0e}' | '\u{200d}'))
                    {
                        if let Some((top, height)) = block_rows(ch, size) {
                            self.frame.rect(x, y + top, width, height, fg);
                            continue;
                        }
                        let key = (ch, face, width, size.font);
                        if self.glyphs.len() >= 2048 && !self.glyphs.contains_key(&key) {
                            self.glyphs.clear();
                        }
                        let glyph = self.glyphs.entry(key).or_insert_with(|| match ch {
                            '\u{2800}'..='\u{28ff}' => braille_glyph(ch as u8, size),
                            _ => senin_ui::fallback::rasterize(
                                &self.fonts[face],
                                ch,
                                size.font as f32,
                                Some(width),
                            ),
                        });
                        self.frame.glyph((x, y), width, glyph, fg, size);
                    }
                }
                if cell.underline()
                    || hovered
                        .as_ref()
                        .is_some_and(|link| link.cells.contains(&(row, col)))
                {
                    self.frame.rect(x, y + size.height - 3, width, 1, fg);
                }
                if at_cursor && !cursor_block {
                    if focused
                        && matches!(
                            style,
                            CursorStyle::BlinkVerticalBar | CursorStyle::SteadyVerticalBar
                        )
                    {
                        self.frame.rect(x, y + 2, 2, size.height - 4, cursor_rgb);
                    } else {
                        self.frame
                            .rect(x, y + size.height - 2, width, 2, cursor_rgb);
                    }
                }
            }
        }
        let offset = screen.scrollback();
        if offset != 0 {
            let history = screen.scrollback_len().max(offset);
            let height = (pane.h as usize).saturating_sub(INSET * 2);
            let total = history + usize::from(rows.get());
            let thumb = (height * usize::from(rows.get()) / total)
                .max(10)
                .min(height);
            let y = pane.y as usize + TOP + (height - thumb) * (history - offset) / history;
            self.frame.rect(
                ((pane.x + pane.w) as usize).saturating_sub(6),
                y,
                2,
                thumb,
                [81, 117, 110],
            );
        }
    }
}

// Block elements cover the cell including line spacing. Split the odd
// middle row consistently so upper and lower halves are complementary.
fn block_rows(ch: char, size: CellSize) -> Option<(usize, usize)> {
    match ch {
        '▀' => Some((0, size.height / 2)),
        '▁'..='█' => {
            let eighths = ch as usize - '▀' as usize;
            let height = (size.height * eighths + 4) / 8;
            Some((size.height - height, height))
        }
        _ => None,
    }
}

// Braille patterns are a 2 by 4 dot grid. Keep the same pitch between
// cells as within them, independent of the font face and its line spacing.
fn braille_glyph(pattern: u8, size: CellSize) -> (Metrics, Vec<u8>) {
    // Unicode numbers dots down each column, then adds dots 7 and 8 below.
    const BITS: [[u8; 2]; 4] = [[1, 8], [2, 16], [4, 32], [64, 128]];
    let metrics = Metrics {
        width: size.width,
        height: size.height,
        ymin: -(size.descent as i32),
        ..Default::default()
    };
    let mut mask = vec![0; size.width * size.height];
    let dx = size.width as f32 / 2.0;
    let dy = size.height as f32 / 4.0;
    for (i, alpha) in mask.iter_mut().enumerate() {
        let x = (i % size.width) as f32 + 0.5;
        let y = (i / size.width) as f32 + 0.5;
        let col = (x / dx) as usize;
        let row = (y / dy) as usize;
        if pattern & BITS[row][col] != 0 {
            let u = x / dx - col as f32 - 0.5;
            let v = y / dy - row as f32 - 0.5;
            let distance = (u * u + v * v).sqrt();
            let coverage = (0.5 + (0.40 - distance) * dx.min(dy)).clamp(0.0, 1.0);
            *alpha = (coverage * 255.0).round() as u8;
        }
    }
    (metrics, mask)
}

#[derive(Default)]
struct Frame {
    w: usize,
    h: usize,
    pixels: Vec<[u8; 4]>,
}

impl Frame {
    fn rect(&mut self, x: usize, y: usize, w: usize, h: usize, color: Rgb) {
        let right = (x + w).min(self.w);
        if x >= right {
            return;
        }
        for row in y..(y + h).min(self.h) {
            self.pixels[row * self.w + x..row * self.w + right].fill(rgba(color));
        }
    }

    fn glyph(
        &mut self,
        (x, y): (usize, usize),
        width: usize,
        glyph: &(Metrics, Vec<u8>),
        color: Rgb,
        size: CellSize,
    ) {
        let (metrics, mask) = glyph;
        let left = x as i32 + metrics.xmin;
        let top = (y + size.height - size.descent) as i32 - metrics.ymin - metrics.height as i32;
        let right = (x + width).min(self.w) as i32;
        for (index, &coverage) in mask.iter().enumerate().filter(|(_, alpha)| **alpha != 0) {
            let gx = left + (index % metrics.width) as i32;
            let gy = top + (index / metrics.width) as i32;
            if gx >= x as i32
                && gx < right
                && gy >= y as i32
                && gy < (y + size.height).min(self.h) as i32
            {
                let pixel = &mut self.pixels[gy as usize * self.w + gx as usize];
                *pixel = rgba(blend([pixel[0], pixel[1], pixel[2]], color, coverage));
            }
        }
    }
}

fn color(color: Color, default: Rgb) -> Rgb {
    const ANSI: [Rgb; 16] = [
        [24, 31, 33],
        [224, 120, 115],
        [150, 200, 145],
        [225, 185, 112],
        [135, 174, 226],
        [194, 149, 220],
        [135, 202, 195],
        [213, 223, 220],
        [119, 133, 134],
        [246, 155, 149],
        [180, 226, 172],
        [247, 215, 150],
        [168, 201, 246],
        [221, 181, 243],
        [172, 230, 219],
        [242, 247, 245],
    ];
    match color {
        Color::Default => default,
        Color::Rgb(r, g, b) => [r, g, b],
        Color::Idx(index @ 0..=15) => ANSI[usize::from(index)],
        Color::Idx(index @ 16..=231) => {
            let cube = index - 16;
            let levels = [0, 95, 135, 175, 215, 255];
            [cube / 36, (cube / 6) % 6, cube % 6].map(|component| levels[usize::from(component)])
        }
        Color::Idx(index) => [8 + (index - 232) * 10; 3],
    }
}

// Linear sRGB luminance. Compute the transfer function once, outside the
// per-glyph path. Runs of text typically share a single foreground/background.
fn luminance(rgb: Rgb) -> f32 {
    static LINEAR: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    let table = LINEAR.get_or_init(|| {
        std::array::from_fn(|i| {
            let c = i as f32 / 255.;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
    });
    let [r, g, b] = rgb.map(|c| table[c as usize]);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn readable_text(fg: Rgb, bg: Rgb, dim: bool) -> Rgb {
    let base = luminance(bg) + 0.05;
    // Leave headroom for the compositor tinting a theme background.
    let ratio = match (dim, bg == BACKGROUND || bg == LIGHT_BACKGROUND) {
        (true, true) => 4.,
        (true, false) => 3.,
        (false, true) => 5.75,
        (false, false) => 4.5,
    };
    let readable = |rgb| {
        let ink = luminance(rgb) + 0.05;
        ink.max(base) >= ratio * ink.min(base)
    };
    if readable(fg) {
        return fg;
    }
    // Preserve the application's background, nudging the text only as far
    // toward black or white as necessary for this cell.
    let target = if base / 0.05 > 1.05 / base {
        [0; 3]
    } else {
        [255; 3]
    };
    for alpha in (16..=240).step_by(16) {
        let candidate = blend(fg, target, alpha);
        if readable(candidate) {
            return candidate;
        }
    }
    target
}

fn rgba([r, g, b]: Rgb) -> [u8; 4] {
    [r, g, b, 255]
}

fn blend(background: Rgb, foreground: Rgb, alpha: u8) -> Rgb {
    let alpha = u16::from(alpha);
    std::array::from_fn(|index| {
        ((u16::from(background[index]) * (255 - alpha) + u16::from(foreground[index]) * alpha)
            / 255) as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_tooltip_avoids_tabs_and_the_hovered_row() {
        let top = HEADER + TOP;
        assert_eq!(
            tooltip_position(800, 600, 40, top, 23, 120),
            Some((50, top + 29, 120))
        );
        assert_eq!(
            tooltip_position(800, 600, 790, 560, 23, 120),
            Some((674, 524, 120))
        );
        assert_eq!(
            tooltip_position(240, 600, 220, top, 23, 900),
            Some((6, top + 29, 228))
        );
        assert_eq!(tooltip_position(800, top + 25, 40, top, 23, 120), None);
        assert_eq!(tooltip_position(30, 600, 10, top, 23, 120), None);
    }

    #[test]
    fn terminal_text_adapts_to_the_actual_cell_background() {
        for light in [false, true] {
            let (default, background) = defaults(light);
            assert_eq!(readable_text(default, background, false), default);
            for bg in [background, [68; 3], [118; 3]] {
                for fg in [default, [255, 215, 150], [255, 124, 160], [100, 220, 200]] {
                    for dim in [false, true] {
                        let ink = luminance(readable_text(fg, bg, dim)) + 0.05;
                        let base = luminance(bg) + 0.05;
                        assert!(ink.max(base) / ink.min(base) >= if dim { 3. } else { 4.5 });
                    }
                }
            }
        }
    }

    #[test]
    fn emoji_clusters_keep_the_following_cell_aligned() {
        if senin_ui::emoji::lookup("😀").is_none() {
            assert!(std::env::var_os("SENIN_TEST_EMOJI").is_none());
            return;
        }
        for cluster in ["🇷🇴", "👍🏽", "👩‍💻", "❤️", "😀", "🏳️‍🌈"] {
            let mut parser = vt100::Parser::new(1.try_into().unwrap(), 40.try_into().unwrap(), 0);
            parser.process(format!("{cluster}X").as_bytes());
            let screen = parser.screen();
            let (glyph, span) = cell_emoji(screen, 0, 0).unwrap_or_else(|| panic!("{cluster}"));
            assert_eq!(Some(glyph), senin_ui::emoji::lookup(cluster));
            assert_eq!(screen.cell(0, span).unwrap().contents(), "X");
        }
    }

    #[test]
    fn zoom_shortcuts_are_bounded_and_resettable() {
        use senin_display::{Key, Modifiers};
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let base = CellSize::default();
        let larger = base
            .zoom(
                Key::Text('+'),
                Modifiers {
                    shift: true,
                    ..ctrl
                },
            )
            .unwrap();
        assert_eq!(larger.font, 16);
        assert_eq!(base.zoom(Key::Text('='), ctrl), Some(larger));
        assert_eq!(larger.zoom(Key::Text('-'), ctrl), Some(base));
        assert_eq!(larger.zoom(Key::Text('0'), ctrl), Some(base));
        assert_eq!(base.zoom(Key::Text('+'), Default::default()), None);
        assert_eq!(
            base.zoom(Key::Text('-'), Modifiers { alt: true, ..ctrl }),
            None
        );
        for (limit, ch) in [(9, '-'), (40, '+')] {
            let size = CellSize::new(limit);
            assert_eq!(size.zoom(Key::Text(ch), ctrl), Some(size));
        }
    }

    #[test]
    fn zoom_keeps_pty_and_mouse_coordinates_aligned() {
        let config = Configure {
            serial: 1,
            width: 900,
            height: 600,
        };
        let mut previous = u16::MAX;
        for font in 9..=40 {
            let size = CellSize::new(font);
            let grid = Grid::from_config(config, size);
            let pty = grid.pty_size();
            assert!(pty.rows <= previous);
            previous = pty.rows;
            assert_eq!(pty.pixel_width, pty.cols * size.width as u16);
            assert_eq!(pty.pixel_height, pty.rows * size.height as u16);
            let x = (INSET + 3 * size.width) as i32;
            let y = (HEADER + TOP + 2 * size.height) as i32;
            assert_eq!(grid.mouse_cell((x, y)), (4, 3));
            assert_eq!(grid.link_cell((x, y)), Some((2, 3)));
            assert_eq!(grid.text_position(x, y), (2, 3));
        }
    }

    #[test]
    fn fallback_symbols_fit_their_terminal_cells() {
        let size = CellSize::default();
        let renderer = Renderer::new().unwrap();
        for (ch, path) in [
            (
                '・',
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            ),
            (
                '⭘',
                "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf",
            ),
            ('\u{e0b0}', "/usr/share/fonts/opentype/PowerlineSymbols.otf"),
        ] {
            if !std::path::Path::new(path).exists() {
                continue;
            }
            let mut parser = vt100::Parser::new(1.try_into().unwrap(), 10.try_into().unwrap(), 0);
            parser.process(format!("{ch}X").as_bytes());
            let screen = parser.screen();
            let span = if screen.cell(0, 0).unwrap().is_wide() {
                2
            } else {
                1
            };
            assert_eq!(screen.cell(0, span).unwrap().contents(), "X");
            let width = usize::from(span) * size.width;
            for font in &renderer.fonts {
                let (metrics, mask) =
                    senin_ui::fallback::rasterize(font, ch, size.font as f32, Some(width));
                assert!(mask.iter().any(|&v| v != 0), "{ch}");
                assert_ne!(
                    mask,
                    font.rasterize('\u{10ffff}', size.font as f32).1,
                    "{ch}"
                );
                assert!(
                    metrics.xmin >= 0 && metrics.width + metrics.xmin as usize <= width,
                    "{ch}"
                );
            }
        }
    }

    #[test]
    fn vertical_blocks_cover_the_cell_without_gaps() {
        let size = CellSize::default();
        assert_eq!(block_rows('█', size), Some((0, size.height)));
        let (_, top) = block_rows('▀', size).unwrap();
        assert_eq!(block_rows('▄', size), Some((top, size.height - top)));
        let mut previous = 0;
        for ch in "▁▂▃▄▅▆▇█".chars() {
            let (start, height) = block_rows(ch, size).unwrap();
            assert!(height > previous);
            assert_eq!(start + height, size.height);
            previous = height;
        }
        assert_eq!(block_rows('A', size), None);
    }

    #[test]
    fn braille_matches_all_unicode_patterns_in_one_cell() {
        let size = CellSize::default();
        // Pixel centers for dots 1 through 8 in the terminal's 9 by 23 grid.
        let centers = [
            (2, 2),
            (2, 8),
            (2, 14),
            (6, 2),
            (6, 8),
            (6, 14),
            (2, 20),
            (6, 20),
        ];
        for pattern in 0..=u8::MAX {
            let glyph = braille_glyph(pattern, size);
            let mut frame = Frame {
                w: size.width + 2,
                h: size.height + 2,
                pixels: vec![rgba(BACKGROUND); (size.width + 2) * (size.height + 2)],
            };
            frame.glyph((1, 1), size.width, &glyph, FOREGROUND, size);
            for (bit, (x, y)) in centers.iter().enumerate() {
                let pixel = frame.pixels[(1 + y) * frame.w + 1 + x];
                let lit = pattern & (1 << bit) != 0;
                assert_eq!(pixel, rgba(if lit { FOREGROUND } else { BACKGROUND }));
            }
            if pattern == 0 {
                assert!(frame.pixels.iter().all(|pixel| *pixel == rgba(BACKGROUND)));
            }
        }
    }
}
