mod bus;
pub(super) mod failure;
use super::{assets, Action, App, Image, Key, NamedKey, Panel, Point, Rectangle, Shell, Size};
use std::{
    collections::VecDeque,
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

const BANNER_TOP: i32 = 16;
const BANNER_HEIGHT: i32 = 74;
pub(super) const BANNER_TRAVEL: i32 = -(BANNER_TOP + BANNER_HEIGHT);

enum Message {
    New(u32, Source, String, String),
    Close(u32),
}

#[derive(Default)]
struct Source {
    app: String,
    desktop: String,
    icon: Option<Vec<u8>>,
    reply: Option<bus::Reply>,
    urgency: u8,
    category: String,
}

impl From<&str> for Source {
    fn from(app: &str) -> Self {
        Self {
            app: app.into(),
            urgency: 1,
            ..Default::default()
        }
    }
}

impl Source {
    fn keys(&self) -> impl Iterator<Item = &str> {
        let desktop = self
            .desktop
            .strip_suffix(".desktop")
            .unwrap_or(&self.desktop);
        [
            desktop,
            self.app.as_str(),
            desktop.rsplit('.').next().unwrap_or_default(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
    }
}

struct Notice {
    id: u32,
    title: String,
    body: String,
    source: Source,
    when: Instant,
}

impl Notice {
    fn close(&self, reason: u32) {
        if let Some(reply) = &self.source.reply {
            reply.close(self.id, reason);
        }
    }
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

static SESSION: std::sync::OnceLock<mpsc::SyncSender<Message>> = std::sync::OnceLock::new();

// Some browser launch scripts return success even when their child was
// terminated. Report the timing without inferring the cause of the exit.
fn exit_reason(
    success: bool,
    launched: Instant,
    stall: Option<Instant>,
    now: Instant,
) -> Option<&'static str> {
    if !success {
        return Some("exited with an error");
    }
    let stall = stall?;
    // Ignore short-lived invocations that forward URLs to an existing browser.
    (stall.saturating_duration_since(launched) >= Duration::from_secs(5)
        && now.saturating_duration_since(stall) <= Duration::from_secs(15))
    .then_some("closed after a display stall")
}

pub(super) fn browser_exit(name: &str, success: bool, launched: Instant) {
    let Some(tx) = SESSION.get() else { return };
    if let Some(reason) = exit_reason(
        success,
        launched,
        crate::latency::last_stall(),
        Instant::now(),
    ) {
        let _ = tx.try_send(Message::New(
            u32::MAX,
            name.into(),
            format!("{name} {reason}"),
            "Reopen the browser to restore your tabs.".into(),
        ));
    }
}

#[test]
fn distinguish_browser_exit_from_url_forwarding_and_normal_quit() {
    let start = Instant::now();
    let stall = start + Duration::from_secs(30);
    let now = stall + Duration::from_secs(7);
    assert!(exit_reason(true, start, Some(stall), now).is_some());
    assert!(exit_reason(true, stall, Some(stall), now).is_none());
    assert!(exit_reason(true, start, Some(stall), now + Duration::from_secs(20)).is_none());
    assert!(exit_reason(true, start, None, now).is_none());
    assert!(exit_reason(false, start, None, now).is_some());
}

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
        if session {
            let _ = SESSION.set(tx.clone());
        }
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

    pub(super) fn poll(&mut self, quiet: bool) -> (bool, Option<super::Sound>) {
        let mut changed = self
            .banner
            .take_if(|until| *until <= Instant::now())
            .is_some();
        let mut sound = None;
        for message in self.inbox.try_iter().take(32) {
            changed = true;
            match message {
                Message::New(id, source, summary, body) => {
                    if !quiet && id != DESKTOP_UPDATE {
                        if let Some(next) =
                            Self::notification_sound(source.urgency, &source.category)
                        {
                            if sound.is_none_or(|current| {
                                Self::sound_priority(next) > Self::sound_priority(current)
                            }) {
                                sound = Some(next);
                            }
                        }
                    }
                    self.history.retain(|n| n.id != id);
                    let title = if summary.is_empty() {
                        source.app.clone()
                    } else {
                        summary
                    };
                    self.history.push_front(Notice {
                        id,
                        title,
                        body,
                        source,
                        when: Instant::now(),
                    });
                    if self.history.len() > 50 {
                        if let Some(old) = self.history.pop_back() {
                            old.close(1);
                        }
                    }
                    self.offset = 0;
                    self.banner =
                        (!quiet && !self.open).then(|| Instant::now() + Duration::from_secs(5));
                }
                Message::Close(id) => {
                    if self.history.front().is_some_and(|n| n.id == id) {
                        self.banner = None;
                    }
                    if let Some(i) = self.history.iter().position(|n| n.id == id) {
                        self.history.remove(i).unwrap().close(3);
                    }
                    self.offset = self.offset.min(self.history.len().saturating_sub(1));
                }
            }
        }
        if changed {
            self.image = None;
        }
        (changed, sound)
    }

    pub(super) fn bounds(&self, size: Size) -> Option<Rectangle> {
        if (!self.open && self.banner.is_none()) || size.w < 320 || size.h < 240 {
            return None;
        }
        let width = (size.w - 24).min(if self.open { 390 } else { 356 });
        let height = if self.open {
            HEADER + self.visible(size) * ROW + Self::calendar_height(size)
        } else {
            BANNER_HEIGHT
        };
        Some(Rectangle::new(
            (
                size.w - 12 - width,
                if self.open {
                    size.h - 60 - height
                } else {
                    BANNER_TOP
                },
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

    fn notification_sound(urgency: u8, category: &str) -> Option<super::Sound> {
        let category = category.to_ascii_lowercase();
        if category.contains("error") {
            return Some(super::Sound::Error);
        }
        if category.contains("warning") {
            return Some(super::Sound::Warning);
        }
        match urgency {
            0 => None,
            1 => Some(super::Sound::Notification),
            _ => Some(super::Sound::Warning),
        }
    }

    fn sound_priority(sound: super::Sound) -> u8 {
        match sound {
            super::Sound::Notification => 1,
            super::Sound::Warning => 2,
            super::Sound::Error => 3,
            _ => 0,
        }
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
        for n in self.center.history.drain(..) {
            n.close(2);
        }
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
            self.activate_notice(0);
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
                    self.center.history.remove(i).unwrap().close(2);
                    self.center.offset = self
                        .center
                        .offset
                        .min(self.center.history.len().saturating_sub(1));
                } else {
                    self.activate_notice(i);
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
        self.center.image = self.banner_image(size);
    }

    fn notice_target(&self, source: &Source) -> Option<Action> {
        source.keys().find_map(|key| {
            let matches = |s: &str| s.eq_ignore_ascii_case(key);
            if let Some(app) = App::ALL.into_iter().find(|app| {
                matches(app.name())
                    || matches(app.executable())
                    || (*app == App::Browser
                        && super::BROWSER
                            .name
                            .split_whitespace()
                            .next()
                            .is_some_and(matches))
            }) {
                return Some(Action::App(app));
            }
            if let Some(entry) = self.installed.iter().find(|app| {
                matches(&app.id) || matches(&app.name) || app.class.as_deref().is_some_and(matches)
            }) {
                return Some(Action::External(entry.path.clone()));
            }
            self.tasks
                .iter()
                .rev()
                .find(|task| task.class.as_deref().is_some_and(matches))
                .map(|task| Action::Window(task.window))
        })
    }

    fn activate_notice(&mut self, i: usize) {
        let Some(n) = self.center.history.get(i) else {
            return;
        };
        let default = n.source.reply.as_ref().is_some_and(|r| r.default);
        let action = if n.id == DESKTOP_UPDATE {
            Some(Action::DesktopUpdates)
        } else {
            self.notice_target(&n.source).and_then(|target| {
                // Focus an existing window without toggling it or launching a second copy.
                if let Some(task) = self.grouped_tasks(&target).last() {
                    Some(Action::Window(task.window))
                } else if default && !matches!(target, Action::Window(_)) {
                    None
                } else {
                    Some(target)
                }
            })
        };
        if !default && action.is_none() {
            if !self.center.open {
                self.toggle_center();
            }
            return;
        }
        n.close(if default { 0 } else { 2 });
        self.center.history.remove(i);
        self.center.banner = None;
        self.center.close();
        self.dock = None;
        self.center.activated = action;
    }

    fn notice_icon(&self, c: &mut senin_ui::Canvas<'_>, n: &Notice, area: senin_ui::Area) {
        use senin_ui::TEAL;
        let tile = match self.notice_target(&n.source) {
            Some(action @ Action::App(_)) => assets::tile(&action, self.browser_icon.as_deref()),
            Some(Action::External(path)) => self
                .installed
                .iter()
                .find(|a| a.path == path)
                .and_then(|a| a.icon.as_deref()),
            Some(Action::Window(id)) => self
                .tasks
                .iter()
                .find(|t| t.window == id)
                .and_then(|t| t.icon.as_deref()),
            _ => None,
        };
        if let Some(icon) = tile
            .or(n.source.icon.as_deref())
            .and_then(assets::tile_pixmap)
        {
            c.photo(area, &icon);
        } else {
            c.fill_alpha(area, 9., TEAL, 35);
            let initial = n
                .source
                .app
                .chars()
                .next()
                .unwrap_or('?')
                .to_uppercase()
                .to_string();
            c.text(area, &initial, 15., TEAL, true, true);
        }
    }

    fn banner_image(&self, size: Size) -> Option<Image> {
        use senin_ui::{Area, Canvas, BG, MUTED, TEXT};
        let (w, h) = (size.w as f32, size.h as f32);
        let mut c = Canvas::new(
            tiny_skia::Pixmap::new(size.w as u32, size.h as u32)?,
            1.,
            self.menu_fonts.as_ref()?,
        );
        c.appearance(self.settings());
        let n = self.center.history.front()?;
        let card = Area::new(0., 0., w, h);
        c.fill(card, 18., BG);
        c.outline_alpha(card, 18., TEXT, 34);
        self.notice_icon(&mut c, n, Area::new(16., 18., 38., 38.));
        let y = if n.body.is_empty() { 26. } else { 15. };
        c.text(
            Area::new(67., y, w - 126., 22.),
            &n.title,
            13.5,
            TEXT,
            true,
            false,
        );
        c.text(
            Area::new(w - 46., y, 34., 22.),
            "Now",
            11.,
            MUTED,
            false,
            false,
        );
        if !n.body.is_empty() {
            c.text(
                Area::new(67., 36., w - 83., 22.),
                &n.body,
                12.5,
                TEXT,
                false,
                false,
            );
        }
        Some(super::start::image(size, c))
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
        use senin_ui::{Area, Canvas, BG, HOVER, LINE, MUTED, TEAL, TEXT};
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
            self.notice_icon(&mut c, n, Area::new(19., y + 9., 32., 32.));
            c.text(
                Area::new(63., y + 5., w - 155., 21.),
                &n.title,
                12.5,
                TEXT,
                true,
                false,
            );
            c.text(
                Area::new(63., y + 25., w - 86., 20.),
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
    fn closing_banner_keeps_moving_until_it_clears_the_screen() {
        let now = Instant::now();
        let size = (1280, 720).into();
        let mut center = Center::new(false);
        center.banner = Some(now + Duration::from_secs(5));
        let resting = center.bounds(size).unwrap();
        center.image = Some(Image::new(resting.size, vec![]));
        let mut popup = super::super::motion::Popup::default();
        popup.advance_banner(true, now, true);
        popup
            .present_edge(center.panel(size), BANNER_TRAVEL)
            .unwrap();
        popup.advance_banner(false, now, false);
        let mut y = resting.loc.y;
        for i in 1..=35 {
            // A stalled first frame must not skip the whole exit.
            popup.advance_banner(false, now + Duration::from_millis(150 + i * 16), false);
            let Some(frame) = popup.present_edge(None, BANNER_TRAVEL) else {
                break;
            };
            assert_eq!(frame.resting_bounds(), resting);
            assert!(frame.bounds.loc.y <= y);
            assert_eq!(frame.opacity, 255);
            y = frame.bounds.loc.y;
            if i == 1 {
                assert!(y > -BANNER_HEIGHT);
            }
        }
        assert_eq!(y + BANNER_HEIGHT, 0);
        assert!(!popup.active(false));
    }

    #[test]
    fn prefer_desktop_entry_over_display_name() {
        let source = Source {
            desktop: "com.discordapp.Discord.desktop".into(),
            ..Source::from("Chat")
        };
        assert_eq!(
            source.keys().collect::<Vec<_>>(),
            ["com.discordapp.Discord", "Chat", "Discord"]
        );
    }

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
            assert!(center.poll(true).0);
            assert!(center.banner.is_none());
            assert_eq!(center.history.len(), 1);
            assert_eq!(center.history[0].title, version);
        }
        tx.send(Message::Close(DESKTOP_UPDATE)).unwrap();
        assert!(center.poll(false).0);
        assert!(center.history.is_empty());
    }

    #[test]
    fn notification_sound_uses_urgency_and_category() {
        assert_eq!(Center::notification_sound(0, ""), None);
        assert_eq!(
            Center::notification_sound(1, ""),
            Some(super::super::Sound::Notification)
        );
        assert_eq!(
            Center::notification_sound(2, ""),
            Some(super::super::Sound::Warning)
        );
        assert_eq!(
            Center::notification_sound(1, "transfer.error"),
            Some(super::super::Sound::Error)
        );
        assert_eq!(
            Center::notification_sound(1, "device.warning"),
            Some(super::super::Sound::Warning)
        );
    }

    #[test]
    fn polling_notifications_respects_quiet_mode_for_sound() {
        for (quiet, expected) in [
            (false, Some(super::super::Sound::Notification)),
            (true, None),
        ] {
            let mut center = Center::new(false);
            let (tx, inbox) = mpsc::sync_channel(1);
            center.inbox = inbox;
            tx.send(Message::New(
                1,
                Source::from("Chat"),
                "Message".into(),
                String::new(),
            ))
            .unwrap();
            assert_eq!(center.poll(quiet).1, expected);
        }
    }

    #[test]
    fn polling_a_batch_keeps_the_highest_priority_sound() {
        let mut center = Center::new(false);
        let (tx, inbox) = mpsc::sync_channel(2);
        center.inbox = inbox;
        tx.send(Message::New(
            1,
            Source::from("Chat"),
            "Message".into(),
            String::new(),
        ))
        .unwrap();
        tx.send(Message::New(
            2,
            Source {
                urgency: 2,
                ..Source::from("System")
            },
            "Attention".into(),
            String::new(),
        ))
        .unwrap();
        assert_eq!(center.poll(false).1, Some(super::super::Sound::Warning));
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
