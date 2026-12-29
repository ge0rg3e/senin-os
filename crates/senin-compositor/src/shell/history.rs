use super::{Image, Panel, Point, Rectangle, Shell, Size};
use senin_display::{Key, NamedKey, MAX_CLIPBOARD_BYTES};
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
};

// Keep the pointer fixed as the menu grows from 95% to full size.
const SHRINK: f64 = 0.05;
const ROW: i32 = 64;
const TOP: i32 = 58;
const PIN_WIDTH: i32 = 84;
const PIN_RIGHT: i32 = 12;
const LIMIT: usize = 30;
const BUDGET: usize = 64 << 20;
pub(crate) const PNG_LIMIT: usize = 32 << 20;

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Clip {
    Text(String),
    Image(Vec<u8>),
}
impl Clip {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Text(t) => t.as_bytes(),
            Self::Image(p) => p,
        }
    }
    fn valid(&self) -> bool {
        match self {
            Self::Text(t) => !t.is_empty() && t.len() <= MAX_CLIPBOARD_BYTES,
            Self::Image(p) => p.len() <= PNG_LIMIT && dimensions(p).is_some(),
        }
    }
}
fn dimensions(p: &[u8]) -> Option<(u32, u32)> {
    if !p.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
        return None;
    }
    let w = u32::from_be_bytes(p.get(16..20)?.try_into().ok()?);
    let h = u32::from_be_bytes(p.get(20..24)?.try_into().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}
pub(crate) struct Item {
    clip: Clip,
    pinned: bool,
    label: String,
    thumb: Option<tiny_skia::Pixmap>,
}
impl Item {
    #[cfg(feature = "wayland-backend")]
    pub(crate) fn external_png(bytes: Vec<u8>) -> Option<Self> {
        let clip = Clip::Image(bytes);
        if !clip.valid() {
            return None;
        }
        // Only accept images we successfully decoded within the thumbnail budget.
        let item = Self::new(clip, false);
        item.thumb.as_ref()?;
        Some(item)
    }

    fn new(clip: Clip, pinned: bool) -> Self {
        let mut thumb = None;
        let label = match &clip {
            Clip::Text(t) => t
                .chars()
                .take(128)
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect(),
            Clip::Image(p) => {
                let (w, h) = dimensions(p).unwrap();
                if u64::from(w) * u64::from(h) <= 10_000_000 {
                    if let Ok(image) = tiny_skia::Pixmap::decode_png(p) {
                        let scale = (76. / w as f32).min(44. / h as f32);
                        let mut small = tiny_skia::Pixmap::new(
                            ((w as f32 * scale) as u32).max(1),
                            ((h as f32 * scale) as u32).max(1),
                        )
                        .unwrap();
                        small.draw_pixmap(
                            0,
                            0,
                            image.as_ref(),
                            &Default::default(),
                            tiny_skia::Transform::from_scale(scale, scale),
                            None,
                        );
                        thumb = Some(small);
                    }
                }
                format!("{w} × {h}  PNG")
            }
        };
        Self {
            clip,
            pinned,
            label,
            thumb,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Clear,
    Paste(usize),
    Pin(usize),
}

impl Target {
    fn row(self) -> Option<usize> {
        match self {
            Self::Clear => None,
            Self::Paste(i) | Self::Pin(i) => Some(i),
        }
    }
}

fn clear_button(width: i32) -> senin_ui::Area {
    senin_ui::Area::new(width as f32 - 86., 10., 74., 32.)
}

#[derive(Default)]
pub(crate) struct History {
    pub open: bool,
    motion: super::motion::Popup,
    anchor: Point,
    items: Vec<Item>,
    offset: usize,
    selected: Option<usize>,
    pressed: Option<Target>,
    clear_hover: bool,
    pub image: Option<Image>,
    path: Option<PathBuf>,
    error: bool,
}
impl History {
    pub fn load() -> Self {
        let absolute = |key| {
            std::env::var_os(key)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        let path = absolute("XDG_STATE_HOME")
            .or_else(|| absolute("HOME").map(|p| p.join(".local/state")))
            .map(|p| p.join("senin/clipboard-pins"));
        let mut history = Self {
            path,
            ..Default::default()
        };
        if let Some(path) = &history.path {
            if path
                .metadata()
                .is_ok_and(|m| m.len() <= (BUDGET + 5 * LIMIT) as u64)
            {
                if let Ok(data) = fs::read(path) {
                    history.restore(&data)
                }
            }
        }
        history
    }
    fn restore(&mut self, mut data: &[u8]) {
        while data.len() >= 5 && self.items.len() < LIMIT {
            let len = u32::from_le_bytes(data[1..5].try_into().unwrap()) as usize;
            let Some(bytes) = data.get(5..5 + len) else {
                break;
            };
            let clip = match data[0] {
                0 => Clip::Text(String::from_utf8(bytes.to_vec()).unwrap_or_default()),
                1 => Clip::Image(bytes.to_vec()),
                _ => break,
            };
            if clip.valid() {
                self.items.push(Item::new(clip, true))
            }
            data = &data[5 + len..];
        }
    }
    fn save(&self) -> io::Result<()> {
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| io::Error::other("missing user state directory"))?;
        fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
        let mut f = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        let result = (|| {
            for item in self.items.iter().filter(|i| i.pinned) {
                let bytes = item.clip.bytes();
                f.write_all(&[matches!(item.clip, Clip::Image(_)) as u8])?;
                f.write_all(&(bytes.len() as u32).to_le_bytes())?;
                f.write_all(bytes)?;
            }
            f.sync_all()?;
            fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
    fn pin(&mut self, index: usize) {
        self.items[index].pinned ^= true;
        self.error = self.save().is_err();
        if self.error {
            self.items[index].pinned ^= true
        }
        self.image = None;
    }
    pub fn record(&mut self, clip: Clip) {
        if !clip.valid() {
            return;
        }
        let item = if let Some(i) = self.items.iter().position(|v| v.clip == clip) {
            self.items.remove(i)
        } else {
            Item::new(clip, false)
        };
        self.insert(item);
    }
    #[cfg(feature = "wayland-backend")]
    pub(crate) fn record_image(&mut self, mut item: Item) {
        if let Some(i) = self.items.iter().position(|v| v.clip == item.clip) {
            item.pinned = self.items.remove(i).pinned;
        }
        self.insert(item);
    }
    fn insert(&mut self, item: Item) {
        self.items.insert(0, item);
        while self.items.len() > LIMIT
            || self
                .items
                .iter()
                .map(|i| i.clip.bytes().len())
                .sum::<usize>()
                > BUDGET
        {
            let Some(i) = self.items.iter().rposition(|i| !i.pinned) else {
                break;
            };
            self.items.remove(i);
        }
        self.offset = 0;
        self.clear_hover = false;
        self.pressed = None;
        self.selected = None;
        self.image = None;
    }
    pub fn toggle(&mut self, point: Point) {
        self.open = !self.open;
        if self.open && self.motion.last_bounds().is_none() {
            self.anchor = point;
        }
        self.clear_hover = false;
        self.pressed = None;
        self.selected = None;
        self.offset = 0;
        self.image = None;
    }
    fn rows(&self, size: Size) -> usize {
        ((size.h - TOP - 10 - 16) / ROW).clamp(1, 6) as usize
    }
    pub fn moving(&self) -> bool {
        self.motion.active(self.open)
    }

    pub fn advance(&mut self, now: std::time::Instant, immediate: bool) -> Option<Rectangle> {
        if !self.moving() {
            return None;
        }
        // Include the final frame of dismissal, when advance drops the cached image.
        let damage = self.motion.last_bounds();
        self.motion.advance(self.open, now, immediate);
        damage.map(crate::windows::panel_shadow_area)
    }

    pub fn bounds(&self, size: Size) -> Option<Rectangle> {
        Some(Self::scaled_bounds(
            self.resting_bounds(size)?,
            self.anchor,
            self.motion.opacity(),
        ))
    }

    fn scaled_bounds(bounds: Rectangle, anchor: Point, opacity: u8) -> Rectangle {
        let shrink = SHRINK * f64::from(255 - opacity) / 255.0;
        let inset = |v: i32| (f64::from(v) * shrink).round() as i32;
        let origin = anchor - bounds.loc;
        let Size { w, h } = bounds.size;
        Rectangle::new(
            bounds.loc + (inset(origin.x.clamp(0, w)), inset(origin.y.clamp(0, h))).into(),
            (w - inset(w), h - inset(h)).into(),
        )
    }

    fn resting_bounds(&self, size: Size) -> Option<Rectangle> {
        if !self.open || size.w < 200 || size.h < TOP + ROW + 26 {
            return None;
        }
        let w = 390.min(size.w - 16);
        let h = TOP + 10 + ROW * self.items.len().clamp(1, self.rows(size)) as i32;
        Some(Rectangle::new(
            (
                self.anchor.x.clamp(8, size.w - w - 8),
                self.anchor.y.clamp(8, size.h - h - 8),
            )
                .into(),
            (w, h).into(),
        ))
    }
    fn can_clear(&self) -> bool {
        self.items.iter().any(|item| !item.pinned)
    }

    fn hit(&self, size: Size, p: Point) -> Option<Target> {
        let b = self.bounds(size)?;
        let original = self.resting_bounds(size)?.size;
        let mut q = p - b.loc;
        q.x = q.x * original.w / b.size.w;
        q.y = q.y * original.h / b.size.h;
        if clear_button(original.w).contains((q.x as f32, q.y as f32)) {
            return self.can_clear().then_some(Target::Clear);
        }
        if q.x < 10
            || q.x >= original.w - 10
            || q.y < TOP
            || q.y >= original.h - 10
            || (q.y - TOP) % ROW >= ROW - 6
        {
            return None;
        }
        let i = self.offset + ((q.y - TOP) / ROW) as usize;
        (i < self.items.len()).then_some(if q.x >= original.w - PIN_RIGHT - PIN_WIDTH {
            Target::Pin(i)
        } else {
            Target::Paste(i)
        })
    }
    pub fn motion(&mut self, size: Size, p: Point) -> bool {
        let target = self.hit(size, p);
        let i = target.and_then(Target::row);
        let clear = target == Some(Target::Clear);
        if self.selected == i && self.clear_hover == clear {
            return false;
        }
        self.clear_hover = clear;
        self.selected = i;
        self.image = None;
        true
    }
    pub fn scroll(&mut self, size: Size, lines: i32) {
        self.offset = (self.offset as i32 - lines)
            .clamp(0, self.items.len().saturating_sub(self.rows(size)) as i32)
            as usize;
        self.clear_hover = false;
        self.pressed = None;
        self.selected = None;
        self.image = None;
    }
    pub fn press(&mut self, size: Size, p: Point) {
        self.pressed = self.hit(size, p);
        self.selected = self.pressed.and_then(Target::row);
        self.clear_hover = self.pressed == Some(Target::Clear);
        self.image = None;
    }

    pub fn click(&mut self, size: Size, p: Point) -> Option<Clip> {
        let pressed = self.pressed.take();
        self.image = None;
        let b = self.bounds(size)?;
        if !b.contains(p) {
            self.open = false;
            return None;
        }
        let target = self.hit(size, p)?;
        if pressed != Some(target) {
            return None;
        }
        match target {
            Target::Clear => {
                self.items.retain(|item| item.pinned);
                self.offset = 0;
                self.selected = None;
                self.clear_hover = false;
            }
            Target::Pin(i) => self.pin(i),
            Target::Paste(i) => {
                self.open = false;
                return Some(self.items[i].clip.clone());
            }
        }
        None
    }
    pub fn key(&mut self, size: Size, key: Key) -> Option<Clip> {
        self.image = None;
        match key {
            Key::Named(NamedKey::Escape) => self.open = false,
            Key::Named(NamedKey::Up | NamedKey::Down) if !self.items.is_empty() => {
                let i = self.selected.map_or(self.offset, |i| {
                    if key == Key::Named(NamedKey::Up) {
                        i.saturating_sub(1)
                    } else {
                        (i + 1).min(self.items.len() - 1)
                    }
                });
                self.offset = self
                    .offset
                    .clamp((i + 1).saturating_sub(self.rows(size)), i);
                self.selected = Some(i)
            }
            Key::Named(NamedKey::Enter) => {
                self.open = false;
                return self
                    .items
                    .get(self.selected.unwrap_or(self.offset))
                    .map(|i| i.clip.clone());
            }
            _ => {}
        }
        None
    }
}
impl Shell {
    pub(crate) fn prepare_history(&mut self, size: Size) {
        let Some(bounds) = self.history.resting_bounds(size) else {
            return;
        };
        if self
            .history
            .image
            .as_ref()
            .is_none_or(|i| i.size != bounds.size)
        {
            if self.menu_fonts.is_none() {
                self.menu_fonts = senin_ui::Fonts::load().ok();
            }
            self.history.image = self.paint_history(bounds.size);
        }
    }
}
impl History {
    pub(crate) fn panel(&mut self, size: Size) -> Option<Panel<'_>> {
        let panel = self.resting_bounds(size).and_then(|bounds| {
            Some(Panel {
                bounds,
                image: self.image.as_ref()?,
                slide_y: 0,
                opacity: 255,
            })
        });
        let mut panel = self.motion.present(panel, 0)?;
        panel.bounds = Self::scaled_bounds(panel.bounds, self.anchor, panel.opacity);
        Some(panel)
    }
}
impl Shell {
    fn paint_history(&self, size: Size) -> Option<Image> {
        use senin_ui::{Area, Canvas, Pixmap, HOVER, LINE, MUTED, SELECT, TEAL, TEXT};
        let w = size.w as f32;
        let mut c = Canvas::new(
            Pixmap::new(size.w as u32, size.h as u32)?,
            1.,
            self.menu_fonts.as_ref()?,
        );
        c.appearance(self.settings());
        super::start::panel(&mut c, w, size.h as f32, TOP as f32 - 5.);
        let history = &self.history;
        c.text(
            Area::new(22., 10., 78., 32.),
            "Clipboard",
            13.,
            TEXT,
            true,
            false,
        );
        c.text(
            Area::new(96., 11., 32., 32.),
            &history.items.len().to_string(),
            12.,
            MUTED,
            false,
            false,
        );
        let clear = clear_button(size.w);
        if history.clear_hover {
            c.fill(
                clear,
                9.,
                if history.pressed == Some(Target::Clear) {
                    SELECT
                } else {
                    HOVER
                },
            );
        }
        c.text(
            clear,
            "Clear all",
            11.5,
            if history.can_clear() { TEXT } else { MUTED },
            false,
            true,
        );
        if history.error {
            c.text(
                Area::new(122., 10., clear.x - 124., 32.),
                "Pin save failed",
                11.5,
                MUTED,
                false,
                true,
            );
        }
        if history.items.is_empty() {
            c.text(
                Area::new(22., TOP as f32, w - 44., 56.),
                "Copy text or an image to get started",
                13.,
                MUTED,
                false,
                false,
            );
        }

        let pin_x = w - (PIN_RIGHT + PIN_WIDTH) as f32;
        for (row, (i, item)) in history
            .items
            .iter()
            .enumerate()
            .skip(history.offset)
            .take(((size.h - TOP) / ROW) as usize)
            .enumerate()
        {
            let y = (TOP + row as i32 * ROW) as f32;
            let active = history.selected == Some(i);
            let pressed = active && history.pressed.and_then(Target::row) == Some(i);
            if row > 0 {
                c.fill(Area::new(22., y - 3., w - 44., 1.), 0., LINE);
            }
            if active {
                let area = Area::new(9., y, w - 18., (ROW - 6) as f32);
                c.fill(area, 10., SELECT);
                if pressed {
                    c.fill_alpha(area, 10., TEAL, 32);
                }
            }
            let center = y + (ROW - 6) as f32 / 2.;
            let color = if active { TEAL } else { MUTED };
            let x = if let Some(pic) = &item.thumb {
                let (pw, ph) = (pic.width() as f32, pic.height() as f32);
                let scale = (68. / pw).min(42. / ph);
                let (tw, th) = (pw * scale, ph * scale);
                c.photo_rounded(
                    Area::new(56. - tw / 2., center - th / 2., tw, th),
                    pic,
                    5_f32.min(tw.min(th) / 2.),
                );
                104.
            } else {
                let icon = if matches!(item.clip, Clip::Text(_)) {
                    "doc"
                } else {
                    "photo"
                };
                c.icon(31., center, 18., icon, color);
                52.
            };
            c.text(
                Area::new(x, center - 15., pin_x - x - 8., 30.),
                &item.label,
                13.,
                TEXT,
                false,
                false,
            );
            let button = Area::new(pin_x + 4., center - 15., PIN_WIDTH as f32 - 8., 30.);
            let (label, ink) = if item.pinned {
                c.fill(button, 9., TEAL);
                ("Unpin", senin_ui::BG)
            } else {
                c.fill(button, 9., HOVER);
                ("Pin", TEXT)
            };
            let label_width = c.label_width(label, 11.5);
            let start = button.x + (button.w - label_width - 20.) / 2.;
            c.icon(start + 7., center, 15., "pin", ink);
            c.text(
                Area::new(start + 20., button.y, label_width + 2., button.h),
                label,
                11.5,
                ink,
                false,
                false,
            );
        }
        Some(super::start::image(size, c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_and_closing_animate_without_holding_input() {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let size = Size::from((640, 480));
        let mut history = History::default();
        history.toggle((30, 40).into());
        let resting = history.resting_bounds(size).unwrap();
        history.image = Some(Image::new(
            resting.size,
            vec![0; (resting.size.w * resting.size.h * 4) as usize],
        ));
        history.advance(now, false);
        assert_eq!(history.panel(size).unwrap().opacity, 0);
        history.advance(now + Duration::from_millis(55), false);
        let hit = history.bounds(size).unwrap();
        let opening = history.panel(size).unwrap();
        assert_eq!(opening.bounds, hit);
        assert_eq!(hit.loc, resting.loc);
        assert!(hit.size.w < resting.size.w && (1..255).contains(&opening.opacity));
        let settled = now + Duration::from_secs(1);
        history.advance(settled, false);
        assert_eq!(history.panel(size).unwrap().opacity, 255);
        assert_eq!(history.bounds(size), Some(resting));
        history.key(size, Key::Named(NamedKey::Escape));
        history.image = None;
        history.advance(settled, false);
        history.advance(settled + Duration::from_millis(55), false);
        assert!(history.bounds(size).is_none());
        assert!((1..255).contains(&history.panel(size).unwrap().opacity));
        assert!(history
            .advance(settled + Duration::from_secs(1), false)
            .is_some());
        assert!(history.panel(size).is_none());
        assert!(!history.moving());
        history.toggle((30, 40).into());
        history.advance(Instant::now(), true);
        assert!(!history.moving());
        assert_eq!(history.bounds(size), Some(resting));
    }

    #[test]
    fn reversal_keeps_the_anchor_and_scaled_click_targets() {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let size = Size::from((640, 480));
        let mut h = History::default();
        for row in 0..6 {
            h.record(Clip::Text(row.to_string()));
        }
        h.toggle((639, 479).into());
        let full = h.resting_bounds(size).unwrap();
        h.image = Some(Image::new(full.size, Vec::new()));
        h.advance(now, true);
        h.panel(size).unwrap();
        h.toggle((120, 120).into());
        h.advance(now, false);
        let middle = now + Duration::from_millis(70);
        h.advance(middle, false);
        let closing = h.panel(size).unwrap();
        let (bounds, opacity) = (closing.bounds, closing.opacity);
        assert!(bounds.size.w < full.size.w);
        assert_eq!(bounds.loc.x + bounds.size.w, size.w - 8);
        assert_eq!(bounds.loc.y + bounds.size.h, size.h - 8);
        h.toggle((120, 120).into());
        h.advance(middle, false);
        assert_eq!(h.bounds(size), Some(bounds));
        assert_eq!(h.panel(size).unwrap().opacity, opacity);
        let row = bounds.loc + Point::from((40, TOP + 2));
        let pin = bounds.loc + Point::from((bounds.size.w - 42, TOP + 2));
        assert_eq!(h.hit(size, row), Some(Target::Paste(0)));
        assert_eq!(h.hit(size, pin), Some(Target::Pin(0)));
        h.press(size, pin);
        assert!(h.click(size, row).is_none());
        assert!(h.open);
        h.press(size, row);
        assert!(h.click(size, row) == Some(Clip::Text("5".into())));
    }

    #[test]
    fn clear_all_preserves_pins_and_resets_scroll_without_pasting() {
        let size = Size::from((640, 480));
        let mut history = History::default();
        for n in 0..10 {
            history.record(Clip::Text(n.to_string()));
        }
        history.items[8].pinned = true;
        history.toggle((639, 479).into());
        history.advance(std::time::Instant::now(), true);
        history.scroll(size, -10);
        let bounds = history.bounds(size).unwrap();
        let clear = bounds.loc + Point::from((bounds.size.w - 48, 26));
        history.press(size, clear);
        history.click(size, bounds.loc + Point::from((30, 26)));
        assert_eq!(history.items.len(), 10);
        history.press(size, clear);
        assert!(history.click(size, clear).is_none());
        assert!(history.open && !history.can_clear());
        assert_eq!(history.offset, 0);
        assert_eq!(history.items.len(), 1);
        assert_eq!(history.items[0].label, "1");
        assert!(history.items[0].pinned);
    }

    #[test]
    fn recopy_and_eviction_keep_pins() {
        let mut history = History::default();
        let pinned = Clip::Text("pinned".into());
        history.record(pinned.clone());
        history.items[0].pinned = true;
        for i in 0..LIMIT + 3 {
            history.record(Clip::Text(i.to_string()));
        }
        assert_eq!(history.items.len(), LIMIT);
        history.record(pinned.clone());
        assert_eq!(history.items.len(), LIMIT);
        assert!(history.items[0].pinned && history.items[0].clip == pinned);
    }

    #[test]
    fn popup_fits_at_edges_and_scrolls_to_oldest() {
        let mut history = History::default();
        for i in 0..10 {
            history.record(Clip::Text(i.to_string()));
        }
        let size = Size::from((640, 480));
        history.toggle((639, 479).into());
        let bounds = history.bounds(size).unwrap();
        assert_eq!(
            bounds.intersection(Rectangle::from_size(size)),
            Some(bounds)
        );
        history.scroll(size, -100);
        let point = bounds.loc + Point::from((20, bounds.size.h - 30));
        history.press(size, point);
        assert!(history.click(size, point) == Some(Clip::Text("0".into())));
        assert!(!history.open);
    }
}
