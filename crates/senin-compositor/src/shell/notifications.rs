mod bus;
use super::{rounded, Image, Key, LabelStyle, NamedKey, Panel, Point, Rectangle, Shell, Size};
use std::{
    collections::VecDeque,
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

enum Message {
    New(u32, String, String, String),
    Close(u32),
}

struct Notice {
    id: u32,
    title: String,
    body: String,
    app: String,
    when: Instant,
}

pub(super) struct Center {
    inbox: Receiver<Message>,
    history: VecDeque<Notice>,
    banner: Option<Instant>,
    pub(super) open: bool,
    pub(super) activated: Option<super::Action>,
    hovered: Option<usize>,
    month: i32,
    selected: Option<i32>,
    offset: usize,
    pub(super) image: Option<Image>,
}

const HEADER: i32 = 52;
const CAL: i32 = 274;
const ROW: i32 = 63;
pub(super) const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

// D-Bus allocates nonzero IDs. Reserve zero for the desktop update notice.
const DESKTOP_UPDATE: u32 = 0;

fn watch_updates(tx: mpsc::SyncSender<Message>) {
    let mut last = None;
    std::thread::sleep(Duration::from_secs(45));
    loop {
        let delay = match senin_update::check() {
            Ok(available) => {
                if available != last {
                    let message = match &available {
                        Some(version) => Message::New(
                            DESKTOP_UPDATE,
                            "Settings".into(),
                            format!("Senin Desktop {version} available"),
                            "Open Settings to review the update.".into(),
                        ),
                        None => Message::Close(DESKTOP_UPDATE),
                    };
                    if tx.send(message).is_err() {
                        return;
                    }
                    last = available;
                }
                6 * 60 * 60
            }
            Err(error) => {
                tracing::debug!(%error, "Could not check for desktop updates");
                30 * 60
            }
        };
        std::thread::sleep(Duration::from_secs(delay));
    }
}

impl Center {
    pub(super) fn spoken_control(&self) -> Option<String> {
        self.open.then(|| {
            self.history.get(self.offset).map_or_else(
                || "Notification Center. No notifications".into(),
                |notice| format!("Notification Center. {}", notice.title),
            )
        })
    }

    pub(super) fn new(session: bool) -> Self {
        let (tx, inbox) = mpsc::sync_channel(32);
        if session
            && std::env::var_os("SENIN_SAFE_MODE").is_none()
            && senin_update::configured()
            && !senin_update::live_session()
        {
            let updates = tx.clone();
            std::thread::spawn(move || watch_updates(updates));
        }
        if session || std::env::var_os("SENIN_TEST_NOTIFICATIONS").is_some() {
            std::thread::spawn(move || {
                if let Err(error) = bus::listen(tx) {
                    tracing::warn!(%error, "Application notifications unavailable");
                }
            });
        }
        Self {
            inbox,
            history: VecDeque::new(),
            banner: None,
            open: false,
            activated: None,
            hovered: None,
            month: 0,
            selected: None,
            offset: 0,
            image: None,
        }
    }

    fn row(&self, size: Size, point: Point<f64>) -> Option<usize> {
        let bounds = self.bounds(size)?;
        if !self.open || !bounds.to_f64().contains(point) {
            return None;
        }
        let local = point - bounds.loc.to_f64();
        if local.y < 48. || local.y >= f64::from(bounds.size.h - Self::calendar_height(size)) {
            return None;
        }
        let i = self.offset + ((local.y - 48.) as usize / ROW as usize);
        (i < self.history.len()).then_some(i)
    }
    pub(super) fn hover(&mut self, size: Size, point: Point<f64>) -> bool {
        let next = self.row(size, point);
        if self.hovered == next {
            return false;
        }
        self.hovered = next;
        self.image = None;
        true
    }
    pub(super) fn close(&mut self) {
        self.hovered = None;
        self.open = false;
        self.offset = 0;
        self.image = None;
    }

    pub(super) fn poll(&mut self, quiet: bool) -> bool {
        let mut changed = self
            .banner
            .take_if(|until| *until <= Instant::now())
            .is_some();
        for message in self.inbox.try_iter().take(32) {
            changed = true;
            match message {
                Message::New(id, app, summary, body) => {
                    self.history.retain(|n| n.id != id);
                    let title = if summary.is_empty() {
                        app.clone()
                    } else {
                        summary
                    };
                    self.history.push_front(Notice {
                        id,
                        title,
                        body,
                        app,
                        when: Instant::now(),
                    });
                    self.history.truncate(50);
                    self.offset = 0;
                    self.banner =
                        (!quiet && !self.open).then(|| Instant::now() + Duration::from_secs(5));
                }
                Message::Close(id) => {
                    if self.history.front().is_some_and(|n| n.id == id) {
                        self.banner = None;
                    }
                    self.history.retain(|n| n.id != id);
                    self.offset = self.offset.min(self.history.len().saturating_sub(1));
                }
            }
        }
        if changed {
            self.image = None;
        }
        changed
    }

    pub(super) fn bounds(&self, size: Size) -> Option<Rectangle> {
        if (!self.open && self.banner.is_none()) || size.w < 320 || size.h < 240 {
            return None;
        }
        let width = (size.w - 24).min(390);
        let height = if self.open {
            HEADER + self.visible(size) * ROW + Self::calendar_height(size)
        } else {
            80
        };
        Some(Rectangle::new(
            (
                size.w - 12 - width,
                if self.open { size.h - 60 - height } else { 16 },
            )
                .into(),
            (width, height).into(),
        ))
    }
    fn calendar_height(size: Size) -> i32 {
        if size.h >= 480 {
            CAL
        } else {
            0
        }
    }
    fn visible(&self, size: Size) -> i32 {
        ((size.h - 72 - HEADER - Self::calendar_height(size)) / ROW)
            .clamp(1, 2)
            .min(self.history.len().max(1) as i32)
    }
    pub(super) fn scroll(&mut self, direction: bool, size: Size) {
        let Some(bounds) = self.bounds(size).filter(|_| self.open) else {
            return;
        };
        let count = ((bounds.size.h - HEADER - Self::calendar_height(size)) / ROW) as usize;
        self.offset = if direction {
            (self.offset + 1).min(self.history.len().saturating_sub(count))
        } else {
            self.offset.saturating_sub(1)
        };
        self.image = None;
    }

    pub(super) fn panel(&self, size: Size) -> Option<Panel<'_>> {
        Some(Panel {
            bounds: self.bounds(size)?,
            image: self.image.as_ref()?,
            slide_y: 0,
            opacity: 255,
        })
    }
}

impl Shell {
    pub(super) fn toggle_center(&mut self) {
        self.keyboard = Default::default();
        let open = !self.center.open;
        self.close_panels();
        self.center.open = open;
        self.center.month = 0;
        self.center.selected = None;
        self.center.banner = None;
    }

    fn quiet(&mut self) {
        let current = &mut self.preferences.current;
        current.quiet = !current.quiet;
        self.preferences.enqueue_save();
        self.center.image = None;
    }

    pub(super) fn center_key(&mut self, key: Key) -> bool {
        if !self.center.open {
            return false;
        }
        match key {
            Key::Named(NamedKey::Escape) => self.center.close(),
            Key::Named(NamedKey::Down | NamedKey::Up) => self
                .center
                .scroll(key == Key::Named(NamedKey::Down), self.size),
            Key::Text('d' | 'D') => self.quiet(),
            Key::Named(NamedKey::Delete) => self.clear_history(),
            _ => {}
        }
        true
    }

    fn clear_history(&mut self) {
        self.center.history.clear();
        self.center.offset = 0;
        self.center.image = None;
    }

    pub(super) fn center_press(&mut self, size: Size, point: Point<f64>) -> bool {
        if point.y >= f64::from(size.h - super::HEIGHT)
            && point.x >= f64::from(size.w - super::CLOCK_WIDTH - super::SHOW_DESKTOP_WIDTH)
            && point.x < f64::from(size.w - super::SHOW_DESKTOP_WIDTH)
            && self.dock_bounds(size).is_some()
        {
            self.toggle_center();
            return true;
        }
        let Some(bounds) = self
            .center
            .bounds(size)
            .filter(|b| b.to_f64().contains(point))
        else {
            if self.center.open {
                self.dock = None;
            }
            self.center.close();
            return false;
        };
        let local = point - bounds.loc.to_f64();
        if !self.center.open {
            if self
                .center
                .history
                .front()
                .is_some_and(|n| n.id == DESKTOP_UPDATE)
            {
                self.center.banner = None;
                self.center.activated = Some(super::Action::DesktopUpdates);
            } else {
                self.toggle_center();
            }
        } else {
            let w = f64::from(bounds.size.w);
            let y = local.y - f64::from(bounds.size.h - CAL);
            if local.y < 48. {
                if local.x > w - 48. {
                    self.quiet();
                } else if local.x > w - 115. {
                    self.clear_history();
                }
            } else if let Some(i) = self.center.row(size, point) {
                if local.x > w - 45. {
                    self.center.history.remove(i);
                    self.center.offset = self
                        .center
                        .offset
                        .min(self.center.history.len().saturating_sub(1));
                } else {
                    let notice = &self.center.history[i];
                    self.center.activated = if notice.id == DESKTOP_UPDATE {
                        Some(super::Action::DesktopUpdates)
                    } else {
                        super::App::ALL
                            .into_iter()
                            .find(|a| {
                                notice.app.eq_ignore_ascii_case(a.name())
                                    || notice.app.eq_ignore_ascii_case(a.executable())
                            })
                            .map(super::Action::App)
                    };
                }
                self.center.image = None;
            } else if Center::calendar_height(size) > 0 && y >= 0. {
                if y < 50. && local.x > w - 140. {
                    self.center.month = if local.x > w - 48. {
                        self.center.month + 1
                    } else if local.x > w - 78. {
                        self.center.month - 1
                    } else {
                        0
                    }
                    .clamp(-1200, 1200);
                    self.center.selected = None;
                } else if let Some(clock) = self.clock {
                    let cal = Month::new(clock.year, clock.month, self.center.month);
                    let col = ((local.x - 17.) / ((w - 34.) / 7.)).floor() as i32;
                    let row = ((y - 84.) / cal.pitch() as f64).floor() as i32;
                    let date = row * 7 + col + 1 - cal.start;
                    if (0..7).contains(&col)
                        && (0..if cal.pitch() < 35. { 6 } else { 5 }).contains(&row)
                    {
                        let (delta, day) = if date < 1 {
                            (-1, cal.previous + date)
                        } else if date > cal.days {
                            (1, date - cal.days)
                        } else {
                            (0, date)
                        };
                        self.center.month = (self.center.month + delta).clamp(-1200, 1200);
                        self.center.selected = Some(day);
                    }
                }
                self.center.image = None;
            }
        }
        true
    }

    pub(super) fn draw_center(&mut self, output: Size) {
        let Some(bounds) = self.center.bounds(output) else {
            return;
        };
        let size = bounds.size;
        if self
            .center
            .image
            .as_ref()
            .is_some_and(|img| img.size == size)
        {
            return;
        }
        if self.center.open {
            self.center.image = self.agenda(output, size);
            return;
        }
        let w = size.w;
        let mut pixels = self.glass(size);
        let label = |pixels: &mut [u8], x, y, width, text: &str, pt, color| {
            self.draw_text(
                pixels,
                w,
                Rectangle::new((x, y).into(), (width, 23).into()),
                text,
                LabelStyle {
                    size: pt,
                    color: self.dock_ink(color),
                    centered: false,
                },
            );
        };
        let main = [246, 248, 255, 255];
        let sub = [190, 201, 218, 255];
        let mut y = 10;
        for item in self.center.history.iter().skip(self.center.offset) {
            if y + 60 > size.h {
                break;
            }
            rounded(
                &mut pixels,
                w,
                Rectangle::new((10, y).into(), (w - 20, 59).into()),
                13,
                self.dock_material([50, 55, 66, 235]),
            );
            label(&mut pixels, 22, y + 6, w - 40, &item.title, 14., main);
            label(&mut pixels, 22, y + 29, w - 40, &item.body, 13., sub);
            y += ROW;
        }
        self.center.image = Some(Image::new(size, pixels));
    }
}

struct Month {
    year: i32,
    number: i32,
    start: i32,
    days: i32,
    previous: i32,
}
impl Month {
    fn new(year: i32, month: i32, delta: i32) -> Self {
        let offset = month - 1 + delta;
        let year = year + offset.div_euclid(12);
        let number = offset.rem_euclid(12) + 1;
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let lengths = [
            31,
            if leap { 29 } else { 28 },
            31,
            30,
            31,
            30,
            31,
            31,
            30,
            31,
            30,
            31,
        ];
        let i = (number - 1) as usize;
        let y = year - 1;
        let start = (y + y / 4 - y / 100 + y / 400 + lengths[..i].iter().sum::<i32>()) % 7;
        Self {
            year,
            number,
            start,
            days: lengths[i],
            previous: lengths[(i + 11) % 12],
        }
    }
    fn pitch(&self) -> f32 {
        if self.days + self.start > 35 {
            29.
        } else {
            35.
        }
    }
}
impl Shell {
    fn agenda(&self, output: Size, size: Size) -> Option<Image> {
        use senin_ui::{Area, Canvas, Mark, BG, HOVER, LINE, MUTED, TEAL, TEXT};
        let w = size.w as f32;
        let h = size.h as f32;
        let bottom = h - Center::calendar_height(output) as f32;
        let mut c = Canvas::new(
            tiny_skia::Pixmap::new(size.w as u32, size.h as u32)?,
            1.,
            self.menu_fonts.as_ref()?,
        );
        c.appearance(self.settings());
        super::start::panel(&mut c, w, h, bottom);
        c.text(
            Area::new(22., 14., 145., 32.),
            "Notifications",
            13.,
            TEXT,
            true,
            false,
        );
        c.text(
            Area::new(110., 15., 50., 32.),
            &self.center.history.len().to_string(),
            12.,
            MUTED,
            false,
            false,
        );
        c.text(
            Area::new(w - 104., 14., 64., 32.),
            "Clear all",
            11.5,
            TEXT,
            false,
            false,
        );
        c.icon(
            w - 32.,
            31.,
            16.,
            "moon",
            if self.preferences.current.quiet {
                TEAL
            } else {
                MUTED
            },
        );
        if self.center.history.is_empty() {
            c.text(
                Area::new(22., 52., w - 44., 53.),
                "No notifications",
                13.,
                MUTED,
                false,
                false,
            );
        }
        for (i, n) in self
            .center
            .history
            .iter()
            .skip(self.center.offset)
            .take(self.center.visible(output) as usize)
            .enumerate()
        {
            let y = 52. + i as f32 * 63.;
            if i > 0 {
                c.fill(Area::new(1., y - 5., w - 2., 1.), 0., LINE);
            }
            let name = n.app.to_lowercase();
            let mark = if name.contains("editor") {
                Mark::Editor
            } else if name.contains("media") {
                Mark::Media
            } else if name.contains("files") {
                Mark::Files
            } else {
                Mark::Settings
            };
            c.photo(Area::new(21., y + 10., 26., 26.), mark.image());
            c.text(
                Area::new(59., y + 5., w - 155., 21.),
                &n.title,
                12.5,
                TEXT,
                true,
                false,
            );
            c.text(
                Area::new(59., y + 25., w - 78., 20.),
                &n.body,
                12.,
                TEXT,
                false,
                false,
            );
            if self.center.hovered == Some(i + self.center.offset) {
                c.icon(w - 31., y + 21., 17., "close", TEXT);
                continue;
            }
            let elapsed = super::start::age(n.when.elapsed().as_secs() / 60);
            c.text(
                Area::new(w - 91., y + 6., 80., 18.),
                &elapsed,
                11.,
                MUTED,
                false,
                true,
            );
        }
        if bottom < h {
            let clock = self.clock?;
            let cal = Month::new(clock.year, clock.month, self.center.month);
            let month = format!("{} {}", MONTHS[(cal.number - 1) as usize], cal.year);
            c.text(
                Area::new(24., bottom + 12., w - 162., 36.),
                &month,
                14.,
                TEXT,
                true,
                false,
            );
            let today = Area::new(w - 135., bottom + 17., 51., 29.);
            c.fill(today, 9., HOVER);
            c.text(today, "Today", 11.5, TEXT, false, true);
            c.icon(w - 63., bottom + 31., 16., "left", MUTED);
            c.icon(w - 32., bottom + 31., 16., "right", MUTED);
            let step = (w - 34.) / 7.;
            for (i, s) in ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
                .iter()
                .enumerate()
            {
                c.text(
                    Area::new(17. + i as f32 * step, bottom + 52., step, 32.),
                    s,
                    11.5,
                    MUTED,
                    false,
                    true,
                );
            }
            let pitch = cal.pitch();
            for i in 0..if pitch < 35. { 42 } else { 35 } {
                let day = i + 1 - cal.start;
                let outside = day < 1 || day > cal.days;
                let label = if day < 1 {
                    cal.previous + day
                } else if day > cal.days {
                    day - cal.days
                } else {
                    day
                };
                let a = Area::new(
                    17. + (i % 7) as f32 * step + (step - 36.) / 2.,
                    bottom + 85. + (i / 7) as f32 * pitch,
                    36.,
                    pitch - 2.,
                );
                let current = self.center.month == 0 && day == clock.day;
                if current {
                    c.fill(a, 10., TEAL);
                }
                if self.center.selected == Some(day) {
                    c.outline_alpha(a, 10., TEAL, 255);
                }
                c.text(
                    a,
                    &label.to_string(),
                    12.,
                    if current {
                        BG
                    } else if outside {
                        0x808183
                    } else {
                        TEXT
                    },
                    false,
                    true,
                );
            }
        }
        Some(super::start::image(size, c))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_notice_replaces_old_version_and_respects_quiet_mode() {
        let mut center = Center::new(false);
        let (tx, inbox) = mpsc::sync_channel(3);
        center.inbox = inbox;
        for version in ["1.0.0", "1.1.0"] {
            tx.send(Message::New(
                DESKTOP_UPDATE,
                "Settings".into(),
                version.into(),
                String::new(),
            ))
            .unwrap();
            assert!(center.poll(true));
            assert!(center.banner.is_none());
            assert_eq!(center.history.len(), 1);
            assert_eq!(center.history[0].title, version);
        }
        tx.send(Message::Close(DESKTOP_UPDATE)).unwrap();
        assert!(center.poll(false));
        assert!(center.history.is_empty());
    }

    #[test]
    fn month_boundaries() {
        let dec = Month::new(2026, 12, 0);
        assert_eq!((dec.start, dec.days), (1, 31));
        let feb = Month::new(2025, 1, -11);
        assert_eq!((feb.year, feb.number, feb.days), (2024, 2, 29));
        assert_eq!(Month::new(2100, 2, 0).days, 28);
        assert_eq!(Month::new(2026, 8, 0).pitch(), 29.);
    }
}
