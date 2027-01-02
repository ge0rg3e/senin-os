mod bus;
use senin_calendar::{grid_date, Date, Schedule};
use senin_ui::Area;
pub(super) mod failure;
use super::{assets, Action, App, Image, Key, NamedKey, Panel, Point, Rectangle, Shell, Size};
use std::{
    collections::VecDeque,
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

const BANNER_TOP: i32 = 16;
const BANNER_PADDING: i32 = 16;
const LINE_HEIGHT: i32 = 21;
const HEADER: i32 = 52;
const CAL: i32 = 274;

#[derive(Clone, Copy, PartialEq)]
struct Layout {
    agenda: bool,
    width: i32,
    text_size: u8,
}

impl Layout {
    fn style(self, title: bool) -> (f32, f32, f32) {
        // Left edge, usable width (reserve room for the timestamp), font size.
        let w = self.width as f32;
        match (self.agenda, title) {
            (true, true) => (63., w - 155., 12.5),
            (true, false) => (63., w - 86., 12.),
            (false, true) => (67., w - 126., 13.5),
            (false, false) => (67., w - 83., 12.5),
        }
    }
}

#[derive(Default)]
struct Wrapped {
    layout: Option<Layout>,
    lines: Vec<String>,
    title_lines: usize,
}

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
    wrapped: Wrapped,
}

impl Notice {
    fn wrap(&mut self, layout: Layout, fonts: &senin_ui::Fonts) {
        if self.wrapped.layout == Some(layout) {
            return;
        }
        let mut lines = Vec::new();
        let mut title_lines = 0;
        for (text, title) in [(&self.title, true), (&self.body, false)] {
            let (_, width, size) = layout.style(title);
            let scaled = size * senin_ui::text_scale(layout.text_size);
            lines.extend(
                fonts
                    .wrap_text(text, width, scaled, title)
                    .into_iter()
                    .map(str::to_owned),
            );
            if title {
                title_lines = lines.len();
            }
        }
        self.wrapped = Wrapped {
            layout: Some(layout),
            lines,
            title_lines,
        };
    }

    fn height(&self) -> i32 {
        // One extra line of breathing room between notifications.
        self.wrapped.lines.len().max(2) as i32 + 1
    }

    fn close(&self, reason: u32) {
        if let Some(reply) = &self.source.reply {
            reply.close(self.id, reason);
        }
    }
}

// Calendar atomically replaces its data file. Watch only while the panel is
// open, off the compositor thread. Dropping the sender stops the worker.
struct CalendarWatch {
    updates: Receiver<Schedule>,
    _stop: mpsc::Sender<()>,
}
impl CalendarWatch {
    fn start(path: std::path::PathBuf) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;
        let (send, updates) = mpsc::channel();
        let (stop, closed) = mpsc::channel();
        std::thread::Builder::new()
            .name("calendar-events".into())
            .spawn(move || {
                let mut last = None;
                loop {
                    let stamp = path
                        .metadata()
                        .ok()
                        .filter(|m| m.is_file())
                        .map(|m| (m.ino(), m.mtime(), m.mtime_nsec()));
                    if last != Some(stamp) {
                        let dots = stamp
                            .and_then(|_| Schedule::read(&path).ok())
                            .unwrap_or_default();
                        if send.send(dots).is_err() {
                            break;
                        }
                        last = Some(stamp);
                    }
                    if !matches!(
                        closed.recv_timeout(Duration::from_secs(1)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            updates,
            _stop: stop,
        })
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
    events: Schedule,
    watch: Option<CalendarWatch>,
    day_hover: Option<i32>,
    event_hover: Option<usize>,
    first_event: usize,
    offset: i32,
    banner_hovered: bool,
    pub(super) image: Option<Image>,
}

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
            self.rows()
                .find(|(_, n, y)| y + n.height() > 0)
                .map_or_else(
                    || "Notification Center. No notifications".into(),
                    |(_, notice, _)| {
                        format!("Notification Center. {}. {}", notice.title, notice.body)
                    },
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
            events: Schedule::default(),
            watch: None,
            day_hover: None,
            event_hover: None,
            first_event: 0,
            offset: 0,
            banner_hovered: false,
            image: None,
        }
    }

    // Use the same line offsets for rendering, pointer hits and scrolling.
    fn rows(&self) -> impl Iterator<Item = (usize, &Notice, i32)> {
        self.history
            .iter()
            .enumerate()
            .scan(-self.offset, |y, (i, n)| {
                let start = *y;
                *y += n.height();
                Some((i, n, start))
            })
    }

    fn row(&self, size: Size, point: Point<f64>) -> Option<(usize, bool)> {
        let bounds = self.bounds(size)?;
        if !self.open || !bounds.to_f64().contains(point) {
            return None;
        }
        let local = point - bounds.loc.to_f64();
        let y = local.y.floor() as i32 - HEADER;
        if y < 0 || y >= self.visible(size) * LINE_HEIGHT {
            return None;
        }
        self.rows().find_map(|(i, n, start)| {
            let dy = y - start * LINE_HEIGHT;
            let dismiss = start >= 0 && local.x > f64::from(bounds.size.w - 45) && dy < 26;
            (0..n.height() * LINE_HEIGHT)
                .contains(&dy)
                .then_some((i, dismiss))
        })
    }
    pub(super) fn hover(
        &mut self,
        size: Size,
        point: Point<f64>,
        clock: Option<super::Clock>,
    ) -> bool {
        let over_banner = !self.open
            && self
                .bounds(size)
                .is_some_and(|b| b.to_f64().contains(point));
        if self.banner_hovered && !over_banner {
            if let Some(until) = &mut self.banner {
                *until = (*until).max(Instant::now() + Duration::from_secs(3));
            }
        }
        self.banner_hovered = over_banner;
        let mut next = self.row(size, point).map(|(i, _)| i);
        let mut day = None;
        let mut event = None;
        if self.open && Self::calendar_height(size) > 0 {
            if let (Some(bounds), Some(clock)) = (self.bounds(size), clock) {
                let local = point - bounds.loc.to_f64();
                let pt = (local.x as f32, local.y as f32);
                let cal = Month::new(clock.year, clock.month, self.month);
                if let Some(card) = self
                    .card(&cal, bounds.size)
                    .filter(|card| card.area.contains(pt))
                {
                    day = self.day_hover;
                    event = card.index(pt.1);
                    next = None;
                } else {
                    day = cal.hit(bounds.size, pt);
                }
            }
        }
        if (self.hovered, self.day_hover, self.event_hover) == (next, day, event) {
            return false;
        }
        if day != self.day_hover {
            self.first_event = 0;
        }
        self.hovered = next;
        self.day_hover = day;
        self.event_hover = event;
        self.image = None;
        true
    }
    pub(super) fn close(&mut self) {
        self.hovered = None;
        self.open = false;
        self.watch = None;
        self.events = Schedule::default();
        self.day_hover = None;
        self.event_hover = None;
        self.first_event = 0;
        self.banner_hovered = false;
        self.offset = 0;
        self.image = None;
    }

    pub(super) fn poll(&mut self, quiet: bool) -> (bool, Option<super::Sound>) {
        let mut changed = self
            .banner
            .take_if(|until| !self.banner_hovered && *until <= Instant::now())
            .is_some();
        if let Some(events) = self
            .watch
            .as_ref()
            .and_then(|watch| watch.updates.try_iter().last())
        {
            changed |= self.events != events;
            self.events = events;
            self.first_event = 0;
            self.event_hover = None;
        }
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
                        wrapped: Wrapped::default(),
                    });
                    if self.history.len() > 50 {
                        if let Some(old) = self.history.pop_back() {
                            old.close(1);
                        }
                    }
                    self.offset = 0;
                    self.hovered = None;
                    self.banner_hovered = false;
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
                    self.hovered = None;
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
            HEADER + self.visible(size) * LINE_HEIGHT + Self::calendar_height(size)
        } else {
            BANNER_PADDING * 2 + self.visible(size) * LINE_HEIGHT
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

    fn prepare(&mut self, size: Size, layout: Layout, fonts: &senin_ui::Fonts) {
        let count = if self.open { self.history.len() } else { 1 };
        for notice in self.history.iter_mut().take(count) {
            notice.wrap(layout, fonts);
        }
        self.offset = self.offset.min(self.total() - self.visible(size));
    }

    fn total(&self) -> i32 {
        if self.open {
            self.history.iter().map(Notice::height).sum::<i32>().max(3)
        } else {
            self.history.front().map_or(2, |n| n.height() - 1)
        }
    }

    fn visible(&self, size: Size) -> i32 {
        let available = if self.open {
            (size.h - 72 - HEADER - Self::calendar_height(size)) / LINE_HEIGHT
        } else {
            (size.h - 72 - BANNER_TOP - BANNER_PADDING * 2) / LINE_HEIGHT
        };
        self.total()
            .min(available.clamp(2, if self.open { 12 } else { 10 }))
    }

    pub(super) fn scroll(&mut self, direction: bool, size: Size) {
        let max = self.total() - self.visible(size);
        self.offset = (self.offset + if direction { 3 } else { -3 }).clamp(0, max);
        self.hovered = None;
        self.image = None;
    }

    fn scrollbar(&self, c: &mut senin_ui::Canvas<'_>, output: Size, y: f32, w: f32) {
        let visible = self.visible(output);
        let total = self.total();
        if total > visible {
            let track = (visible * LINE_HEIGHT) as f32;
            let thumb = (track * visible as f32 / total as f32).max(16.);
            let top = y + (track - thumb) * self.offset as f32 / (total - visible) as f32;
            c.fill_alpha(
                senin_ui::Area::new(w - 8., top, 3., thumb),
                1.5,
                senin_ui::MUTED,
                128,
            );
        }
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
        if open {
            self.center.watch = senin_calendar::path().ok().and_then(CalendarWatch::start);
        }
        self.center.month = 0;
        self.center.day_hover = None;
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
        if self.center.open && Center::calendar_height(size) > 0 {
            if let Some(clock) = self.clock {
                let cal = Month::new(clock.year, clock.month, self.center.month);
                let pt = (local.x as f32, local.y as f32);
                if let Some(card) = self
                    .center
                    .card(&cal, bounds.size)
                    .filter(|card| card.area.contains(pt))
                {
                    if let Some(i) = card.index(pt.1) {
                        self.center.activated = Some(Action::CalendarDate(
                            card.date,
                            Some(self.center.events.entries(card.date)[i].preview_id()),
                        ));
                    }
                    return true;
                }
                if let Some(day) = cal.hit(bounds.size, pt) {
                    let date = cal.date(day);
                    let entries = self.center.events.entries(date);
                    let cell = cal.cell(bounds.size, day);
                    let count = entries.len().min(3);
                    let dx = pt.0 - (cell.x + cell.w / 2.);
                    let event = if count > 0
                        && pt.1 >= cell.y + cell.h / 2. + 4.
                        && dx.abs() <= count as f32 * 3. + 3.
                    {
                        let i = (dx / 6. + count as f32 / 2.).floor() as usize;
                        Some(entries[i.min(count - 1)].preview_id())
                    } else {
                        None
                    };
                    self.center.activated = Some(Action::CalendarDate(date, event));
                    return true;
                }
            }
        }
        if !self.center.open {
            self.activate_notice(0);
        } else {
            let w = f64::from(bounds.size.w);
            let y = local.y - f64::from(bounds.size.h - CAL);
            if local.y < f64::from(HEADER) {
                if local.x > w - 48. {
                    self.quiet();
                } else if local.x > w - 115. {
                    self.clear_history();
                }
            } else if let Some((i, dismiss)) = self.center.row(size, point) {
                if dismiss {
                    self.center.history.remove(i).unwrap().close(2);
                    self.center.hovered = None;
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
                    self.center.day_hover = None;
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
        if self
            .center
            .image
            .as_ref()
            .is_some_and(|img| img.size == bounds.size)
        {
            return;
        }
        let Some(fonts) = self.menu_fonts.as_ref() else {
            return;
        };
        let layout = Layout {
            agenda: self.center.open,
            width: bounds.size.w,
            text_size: self.settings().get(senin_display::Setting::LargeText),
        };
        self.center.prepare(output, layout, fonts);
        let Some(bounds) = self.center.bounds(output) else {
            return;
        };
        let size = bounds.size;
        if self.center.open {
            self.center.image = self.agenda(output, size);
            return;
        }
        self.center.image = self.banner_image(output, size);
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
        if let Some(icon) = n
            .source
            .icon
            .as_deref()
            .or_else(|| {
                self.notice_target(&n.source)
                    .and_then(|action| self.artwork(&action))
            })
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

    fn draw_lines(c: &mut senin_ui::Canvas<'_>, n: &Notice, start: i32, visible: i32, y: f32) {
        use senin_ui::{Area, TEXT};
        let Some(layout) = n.wrapped.layout else {
            return;
        };
        let single = !layout.agenda && n.wrapped.lines.len() == 1;
        let y = if single { y + 10. } else { y };
        let skip = (-start).max(0) as usize;
        for (i, line) in n.wrapped.lines.iter().enumerate().skip(skip) {
            let row = start + i as i32;
            if row >= visible {
                break;
            }
            let title = i < n.wrapped.title_lines;
            let (x, width, size) = layout.style(title);
            let area = Area::new(x, y + (row * LINE_HEIGHT) as f32, width, LINE_HEIGHT as f32);
            c.text(area, line, size, TEXT, title, false);
        }
    }

    fn banner_image(&self, output: Size, size: Size) -> Option<Image> {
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
        let top = BANNER_PADDING as f32;
        Self::draw_lines(
            &mut c,
            n,
            -self.center.offset,
            self.center.visible(output),
            top,
        );
        if self.center.offset == 0 {
            let y = if n.wrapped.lines.len() == 1 {
                top + 10.
            } else {
                top
            };
            c.text(
                Area::new(w - 46., y, 34., 21.),
                "Now",
                11.,
                MUTED,
                false,
                false,
            );
        }
        self.center.scrollbar(&mut c, output, top, w);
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
    fn date(&self, day: i32) -> Date {
        grid_date(self.year, self.number, day).expect("calendar navigation is bounded to 100 years")
    }
    fn cell(&self, panel: Size, day: i32) -> Area {
        let i = day + self.start - 1;
        let step = (panel.w as f32 - 34.) / 7.;
        Area::new(
            17. + (i % 7) as f32 * step + (step - 36.) / 2.,
            (panel.h - CAL) as f32 + 85. + (i / 7) as f32 * self.pitch(),
            36.,
            self.pitch() - 2.,
        )
    }
    fn hit(&self, panel: Size, (x, y): (f32, f32)) -> Option<i32> {
        let col = ((x - 17.) / ((panel.w as f32 - 34.) / 7.)).floor() as i32;
        let row = ((y - (panel.h - CAL) as f32 - 84.) / self.pitch()).floor() as i32;
        ((0..7).contains(&col) && (0..if self.pitch() < 35. { 6 } else { 5 }).contains(&row))
            .then_some(row * 7 + col + 1 - self.start)
    }
    fn pitch(&self) -> f32 {
        if self.days + self.start > 35 {
            29.
        } else {
            35.
        }
    }
}
const EVENT_ROW: f32 = 42.;
const MAX_EVENTS: usize = 3;
struct EventCard {
    date: Date,
    area: Area,
    first: usize,
    count: usize,
}
impl EventCard {
    fn index(&self, y: f32) -> Option<usize> {
        let row = ((y - self.area.y - 5.) / EVENT_ROW).floor() as usize;
        (y >= self.area.y + 5. && row < self.count).then_some(self.first + row)
    }
}
impl Center {
    fn card(&self, cal: &Month, panel: Size) -> Option<EventCard> {
        let day = self.day_hover?;
        let date = cal.date(day);
        let len = self.events.entries(date).len();
        if len == 0 {
            return None;
        }
        let count = len.min(MAX_EVENTS);
        let first = self.first_event.min(len - count);
        let cell = cal.cell(panel, day);
        let height = EVENT_ROW * count as f32 + 10.;
        let width = 238.;
        let x = (cell.x + (cell.w - width) * 0.5).clamp(8., panel.w as f32 - width - 8.);
        let y = if cell.y - height >= 8. {
            cell.y - height - 1.
        } else {
            cell.y + cell.h + 1.
        };
        Some(EventCard {
            date,
            area: Area::new(x, y, width, height),
            first,
            count,
        })
    }
    pub(super) fn scroll_events(&mut self, clock: Option<super::Clock>, down: bool) -> bool {
        let (Some(clock), Some(day)) = (clock, self.day_hover) else {
            return false;
        };
        let date = Month::new(clock.year, clock.month, self.month).date(day);
        let len = self.events.entries(date).len();
        if len <= MAX_EVENTS {
            return false;
        }
        self.first_event = self
            .first_event
            .saturating_add_signed(if down { 1 } else { -1 })
            .min(len - MAX_EVENTS);
        self.image = None;
        true
    }
    fn draw_card(
        &self,
        c: &mut senin_ui::Canvas,
        cal: &Month,
        size: Size,
        light: bool,
        clock24: bool,
    ) {
        use senin_ui::{HOVER, MUTED, SIDE, TEXT};
        let Some(card) = self.card(cal, size) else {
            return;
        };
        let a = card.area;
        c.fill_alpha(
            Area::new(a.x - 2., a.y - 1., a.w + 4., a.h + 5.),
            13.,
            0x000000,
            45,
        );
        c.fill(a, 11., SIDE);
        c.outline_alpha(a, 11., MUTED, 70);
        let entries = self.events.entries(card.date);
        for (row, i) in (card.first..card.first + card.count).enumerate() {
            let e = &entries[i];
            let y = a.y + 5. + row as f32 * EVENT_ROW;
            if self.event_hover == Some(i) {
                c.fill(Area::new(a.x + 5., y, a.w - 10., EVENT_ROW), 7., HOVER);
            }
            c.fill(
                Area::new(a.x + 12., y + 6., 3., 30.),
                1.5,
                e.category.color(light),
            );
            c.text(
                Area::new(a.x + 24., y + 2., a.w - 54., 19.),
                &e.title,
                12.,
                TEXT,
                true,
                false,
            );
            c.text(
                Area::new(a.x + 24., y + 20., a.w - 54., 17.),
                &e.duration(clock24),
                11.,
                MUTED,
                false,
                false,
            );
            c.icon(a.x + a.w - 19., y + 21., 14., "right", MUTED);
        }
        if entries.len() > card.count {
            let unit = (a.h - 16.) / entries.len() as f32;
            c.fill(
                Area::new(
                    a.x + a.w - 6.,
                    a.y + 8. + unit * card.first as f32,
                    3.,
                    unit * card.count as f32,
                ),
                1.5,
                MUTED,
            );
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
        let visible = self.center.visible(output);
        for (i, n, start) in self.center.rows() {
            if start >= visible {
                break;
            }
            if start + n.height() <= 0 {
                continue;
            }
            let y = (HEADER + start * LINE_HEIGHT) as f32;
            if start > 0 {
                c.fill(Area::new(1., y - 5., w - 12., 1.), 0., LINE);
            }
            Self::draw_lines(&mut c, n, start, visible, HEADER as f32 + 3.);
            if start < 0 {
                continue;
            }
            if start + 2 <= visible {
                self.notice_icon(&mut c, n, Area::new(19., y + 9., 32., 32.));
            }
            if self.center.hovered == Some(i) {
                c.icon(w - 31., y + 15., 17., "close", TEXT);
            } else {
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
        }
        self.center.scrollbar(&mut c, output, HEADER as f32, w);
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
                let a = cal.cell(size, day);
                let current = self.center.month == 0 && day == clock.day;
                if current {
                    c.fill(a, 10., TEAL);
                }
                if self.center.day_hover == Some(day) {
                    if !current {
                        c.fill(a, 10., HOVER)
                    }
                    c.outline_alpha(a, 10., if current { TEXT } else { TEAL }, 200);
                }
                let events = self.center.events.entries(cal.date(day));
                let dots = &events[..events.len().min(3)];
                let mut text = a;
                text.y -= 2.;
                if !dots.is_empty() {
                    let x = (a.x + (a.w - 4. - 6. * (dots.len() - 1) as f32) * 0.5).round();
                    let y = a.y + a.h * 0.5 + 5.;
                    for (n, event) in dots.iter().enumerate() {
                        let ink = if current {
                            BG
                        } else {
                            event.category.color(self.preferences.current.light_theme)
                        };
                        c.fill_alpha(
                            Area::new(x + n as f32 * 6., y.round(), 4., 4.),
                            2.,
                            ink,
                            if outside { 155 } else { 255 },
                        );
                    }
                }
                c.text(
                    text,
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
            self.center.draw_card(
                &mut c,
                &cal,
                size,
                self.preferences.current.light_theme,
                self.preferences.current.clock_24_hour,
            );
        }
        Some(super::start::image(size, c))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn with_notice(body: &str) -> Center {
        let mut center = Center::new(false);
        let (tx, inbox) = mpsc::sync_channel(2);
        center.inbox = inbox;
        for (id, body) in [(1, "Previous"), (2, body)] {
            tx.send(Message::New(id, "app".into(), "title".into(), body.into()))
                .unwrap();
        }
        center.poll(false);
        center
    }

    fn prepare(center: &mut Center, size: Size) {
        let layout = Layout {
            agenda: center.open,
            width: center.bounds(size).unwrap().size.w,
            text_size: 1,
        };
        center.prepare(size, layout, &senin_ui::Fonts::load().unwrap());
    }

    #[test]
    fn wrapped_rows_keep_their_own_actions_and_leave_calendar_clickable() {
        let size = (1280, 720).into();
        let body = ["abcé"; 16].join(" ");
        let mut center = with_notice(&body);
        prepare(&mut center, size);
        assert!(center.bounds(size).unwrap().size.h > 74);
        for agenda in [false, true] {
            center.open = agenda;
            prepare(&mut center, size);
            let wrapped = &center.history[0].wrapped;
            assert!(wrapped.lines.len() > 2);
            assert_eq!(wrapped.lines[wrapped.title_lines..].join(" "), body);
        }
        let bounds = center.bounds(size).unwrap();
        let next = HEADER + center.history[0].height() * LINE_HEIGHT;
        let hit = |y: i32| {
            center.row(
                size,
                (
                    f64::from(bounds.loc.x + bounds.size.w - 30),
                    f64::from(bounds.loc.y + y),
                )
                    .into(),
            )
        };
        assert_eq!(hit(HEADER + 15), Some((0, true)));
        assert_eq!(hit(HEADER + 40), Some((0, false)));
        assert_eq!(hit(next + 15), Some((1, true)));
        assert_eq!(hit(bounds.size.h - CAL), None);
    }

    #[test]
    fn long_notices_scroll_to_the_end_on_small_screens_and_pause_on_hover() {
        let size = (320, 480).into();
        let mut center = with_notice(&"abcé\n".repeat(40));
        prepare(&mut center, size);
        center.hover(size, (100., 60.).into(), None);
        center.banner = Some(Instant::now());
        assert!(!center.poll(false).0);
        center.hover(size, (0., 0.).into(), None);
        assert!(center.banner.unwrap() > Instant::now());
        for agenda in [false, true] {
            center.open = agenda;
            prepare(&mut center, size);
            let bounds = center.bounds(size).unwrap();
            assert!(bounds.loc.y >= 12 && bounds.loc.y + bounds.size.h <= size.h - 60);
            assert!(center.visible(size) < center.total());
            for _ in 0..50 {
                center.scroll(true, size);
            }
            assert_eq!(center.offset + center.visible(size), center.total());
            for _ in 0..50 {
                center.scroll(false, size);
            }
            assert_eq!(center.offset, 0);
        }
    }

    #[test]
    fn closing_banner_keeps_moving_until_it_clears_the_screen() {
        let now = Instant::now();
        let size = (1280, 720).into();
        let mut center = with_notice("Line 1\nLine 2\nLine 3");
        prepare(&mut center, size);
        let resting = center.bounds(size).unwrap();
        center.image = Some(Image::new(resting.size, vec![]));
        let mut popup = super::super::motion::Popup::default();
        popup.advance_banner(true, now, true);
        popup.present_banner(center.panel(size)).unwrap();
        popup.advance_banner(false, now, false);
        let mut y = resting.loc.y;
        for i in 1..=35 {
            // A stalled first frame must not skip the whole exit.
            popup.advance_banner(false, now + Duration::from_millis(150 + i * 16), false);
            let Some(frame) = popup.present_banner(None) else {
                break;
            };
            assert_eq!(frame.resting_bounds(), resting);
            assert!(frame.bounds.loc.y <= y);
            assert_eq!(frame.opacity, 255);
            y = frame.bounds.loc.y;
            if i == 1 {
                assert!(y > -resting.size.h);
            }
        }
        assert_eq!(y + resting.size.h, 0);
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
    fn calendar_markers_follow_replaced_files_and_month_boundaries() {
        use senin_calendar::{save, Category::*, Entry};
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("events.json");
        let watch = CalendarWatch::start(path.clone()).unwrap();
        let read = || watch.updates.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(read().entries(grid_date(2027, 1, 2).unwrap()).is_empty());
        let entries = [
            ("2026-12-31", Work),
            ("2027-01-02", Personal),
            ("2027-01-02", Work),
            ("2027-01-02", Family),
            ("2027-01-02", Fitness),
            ("2027-02-01", Fitness),
            ("2028-02-29", Family),
        ]
        .map(|(date, category)| Entry {
            date: date.parse().unwrap(),
            title: "Private".into(),
            hours: None,
            category,
        });
        save(&path, &[], &entries).unwrap();
        let schedule = read();
        let categories = |year, month, day| {
            schedule
                .entries(grid_date(year, month, day).unwrap())
                .iter()
                .map(|e| e.category)
                .collect::<Vec<_>>()
        };
        assert_eq!(categories(2027, 1, 0), [Work]);
        assert_eq!(categories(2027, 1, 2), [Personal, Work, Family, Fitness]);
        assert_eq!(categories(2027, 1, 32), [Fitness]);
        assert_eq!(categories(2028, 3, 0), [Family]);
        save(&path, &entries, &[]).unwrap();
        assert!(read().entries(grid_date(2027, 1, 2).unwrap()).is_empty());
    }

    #[test]
    #[ignore = "requires installed desktop fonts and wallpaper"]
    fn calendar_marker_preview() {
        let mut shell = Shell::new(
            std::path::Path::new("../../distro/common/background.png"),
            false,
        )
        .unwrap();
        shell.menu_fonts = Some(senin_ui::Fonts::load().unwrap());
        shell.center.open = true;
        let clock = shell.clock.as_mut().unwrap();
        clock.year = 2027;
        clock.month = 1;
        clock.day = 2;
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("events.json");
        std::fs::write(&path,r#"[{"hours":null,"title":"Book club","date":"2027-01-02","category":"Personal"},{"hours":["09:00:00","10:00:00"],"title":"Team sync","date":"2027-01-05","category":"Work"},{"hours":null,"title":"Book club","date":"2027-01-05","category":"Family"},{"hours":null,"title":"Book club","date":"2027-01-13","category":"Fitness"},{"hours":null,"title":"Book club","date":"2027-01-22","category":"Personal"}]"#).unwrap();
        let size = (1280, 720).into();
        let panel = shell.center.bounds(size).unwrap().size;
        let empty = shell.agenda(size, panel).unwrap();
        shell.center.events = Schedule::read(&path).unwrap();
        let dots = shell.agenda(size, panel).unwrap();
        assert_ne!(empty.bgra.as_slice(), dots.bgra.as_slice());
        let origin = shell.center.bounds(size).unwrap().loc.to_f64();
        let point = |x: f32, y: f32| origin + Point::from((x as f64, y as f64));
        let cal = Month::new(2027, 1, 0);
        let cell = cal.cell(panel, 5);
        let number = point(cell.x + 18., cell.y + 12.);
        shell.center.hover(size, number, shell.clock);
        let card = shell.center.card(&cal, panel).unwrap();
        assert_eq!(card.count, 2);
        let row = point(card.area.x + 55., card.area.y + 20.);
        shell.center.hover(size, row, shell.clock);
        assert_eq!(shell.center.event_hover, Some(0));
        let img = shell.agenda(size, panel).unwrap();
        let id = shell.center.events.entries(card.date)[0].preview_id();
        assert!(
            matches!(shell.click(size,row,true,true),(true,Some(Action::CalendarDate(d,Some(i)))) if d==card.date&&i==id)
        );
        assert!(!shell.center.open);
        shell.center.open = true;
        assert!(
            matches!(shell.click(size,number,true,true),(true,Some(Action::CalendarDate(d,None))) if d==card.date)
        );
        let prev = cal.cell(panel, -3);
        shell.center.open = true;
        assert!(
            matches!(shell.click(size,point(prev.x+18.,prev.y+12.),true,true),(true,Some(Action::CalendarDate(d,None))) if d.to_string()=="2026-12-28")
        );
        if let Some(dir) = std::env::var_os("SENIN_CALENDAR_TEST_FRAMES") {
            let mut pixels = tiny_skia::Pixmap::new(panel.w as u32, panel.h as u32).unwrap();
            pixels.data_mut().copy_from_slice(&img.bgra);
            for px in pixels.data_mut().chunks_exact_mut(4) {
                px.swap(0, 2)
            }
            pixels
                .save_png(std::path::PathBuf::from(dir).join("taskbar.png"))
                .unwrap();
        }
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
