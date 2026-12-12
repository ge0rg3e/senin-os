use std::{ffi::OsStr, path::Path, process::Command, time::Instant};

use fontdue::{Font, FontSettings};
use senin_display::{Key, Modifiers, NamedKey};

use crate::{
    geometry::{Point, Rectangle, Size},
    render::Image,
    windows::WindowId,
};

mod assets;
mod desktop;
mod desktop_actions;
mod desktop_files;
mod dock_menu;
mod hud;
mod keyboard;
mod launcher;
pub(crate) use hud::SPACES;
mod locker;
mod motion;
mod notifications;
mod palette;
mod power;
mod preferences;
mod quick;
mod speech;
mod tray;
pub(crate) use power::Power;

pub(crate) use desktop::Clock;
pub(crate) use desktop_actions::launch as launch_desktop_action;
use desktop_files::DesktopFiles;
pub(crate) use dock_menu::DockCommand;
use launcher::Launcher;
use motion::Slide;
use palette::{icon, Icon};
use preferences::Store;

const HEIGHT: i32 = 54;
const DOCK_CLEARANCE: i32 = 14;
const REVEAL_EDGE: i32 = 6;
const INSET: i32 = 10;
const BUTTON_HEIGHT: i32 = 40;
const APP_SLOT: i32 = 44;
const START_WIDTH: i32 = APP_SLOT + GAP;
const TASK_GAP: i32 = 14;
const GAP: i32 = 6;
const CLOCK_WIDTH: i32 = 76;
const TRAY_ICON_WIDTH: i32 = 22;
const TRAY_WIDTH: i32 = GAP + TRAY_ICON_WIDTH + CLOCK_WIDTH;
const MENU_HEADER: i32 = 68;
const MENU_FOOTER: i32 = 56;
const ROW_HEIGHT: i32 = 106;
const COLUMNS: usize = 3;
const AMBER: [u8; 4] = [222, 185, 122, 255];
const PANEL: [u8; 4] = [16, 20, 23, 219];
const MENU: [u8; 4] = [23, 25, 27, 216];

pub(crate) const FONT: &str = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf";

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum App {
    Files,
    Terminal,
    Editor,
    Media,
    BraveOrigin,
    Settings,
}

impl App {
    const ALL: [Self; 6] = [
        Self::Files,
        Self::Terminal,
        Self::Editor,
        Self::Media,
        Self::BraveOrigin,
        Self::Settings,
    ];
    const BRAVE: &str = "/usr/bin/brave-origin";

    fn desktop_id(self) -> &'static std::ffi::CStr {
        match self {
            Self::Files => c"senin-files.desktop",
            Self::Terminal => c"senin-terminal.desktop",
            Self::Editor => c"senin-editor.desktop",
            Self::Media => c"senin-media.desktop",
            Self::BraveOrigin => c"brave-origin.desktop",
            Self::Settings => c"senin-settings.desktop",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Files => "Files",
            Self::Terminal => "Terminal",
            Self::Editor => "Editor",
            Self::Media => "Media",
            Self::BraveOrigin => "Brave Origin",
            Self::Settings => "Settings",
        }
    }

    fn executable(self) -> &'static str {
        match self {
            Self::Files => "senin-files",
            Self::Terminal => "senin-terminal",
            Self::Editor => "senin-editor",
            Self::Media => "senin-media",
            Self::BraveOrigin => Self::BRAVE,
            Self::Settings => "senin-settings",
        }
    }

    pub(crate) fn from_native_executable(executable: &std::ffi::OsStr) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|app| *app != Self::BraveOrigin && executable == app.executable())
    }

    pub(crate) fn launch(self, socket: &OsStr, path: Option<&Path>) {
        self.launch_with(socket, path.map(Path::as_os_str));
    }

    pub(crate) fn launch_with(
        self,
        socket: &OsStr,
        args: impl IntoIterator<Item = impl AsRef<OsStr>>,
    ) {
        let executable = self.executable();
        let mut command = if self == Self::BraveOrigin {
            let mut command = Command::new(executable);
            command
                .arg("--ozone-platform=x11")
                .env_remove(senin_display::DISPLAY_ENV);
            command
        } else {
            let bundled = std::env::current_exe()
                .ok()
                .map(|exe| exe.with_file_name(executable));
            let mut command = Command::new(
                bundled
                    .as_deref()
                    .filter(|p| p.is_file())
                    .unwrap_or_else(|| Path::new(executable)),
            );
            crate::native_client(&mut command, socket);
            command
        };
        match command.args(args).spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            Err(error) => tracing::warn!(%error, executable, "could not launch application"),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Action {
    Magnify,
    Keyboard(usize),
    Type(Key, bool),
    ToggleApps,
    ToggleQuick,
    Tray(u64),
    Quick(quick::Change),
    App(App),
    DockApp(App),
    Window(WindowId),
    ToggleWindow(WindowId),
    CycleWindows { backwards: bool },
    CloseFocused,
    Power(Power),
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Task {
    pub window: WindowId,
    pub app: Option<App>,
    pub title: String,
    pub active: bool,
    pub minimized: bool,
}

struct Control {
    action: Action,
    bounds: Rectangle<i32>,
    label: String,
    active: bool,
}

struct LabelStyle {
    size: f32,
    color: [u8; 4],
    centered: bool,
}

struct DockDrag {
    app: App,
    origin: Rectangle,
    start: Point<f64>,
    offset: Point,
    image: Option<Image>,
}

pub(crate) struct Panel<'a> {
    pub bounds: Rectangle,
    pub image: &'a Image,
    pub opacity: u8,
}

pub struct Shell {
    speech: speech::Reader,
    tray: tray::Tray,
    font: Font,
    wallpaper: Image,
    custom: Option<Image>,
    backgrounds: std::sync::mpsc::Receiver<Option<Image>>,
    dock: Option<Image>,
    pub(crate) desktop_files: DesktopFiles,
    menu_fonts: Option<senin_ui::Fonts>,
    dock_menu: Option<dock_menu::DockMenu>,
    dock_drag: Option<DockDrag>,
    dock_slide: Slide,
    edge_reveal: bool,
    clock: Option<Clock>,
    clock_check: Instant,
    network_connected: bool,
    menu: Option<Image>,
    size: Size<i32>,
    tasks: Vec<Task>,
    keyboard: keyboard::Keyboard,
    hud: Option<hud::Hud>,
    center: notifications::Center,
    launcher: Launcher,
    brave_available: bool,
    brave_running: bool,
    brave_icon: Option<Vec<u8>>,
    preferences: Store,
    launcher_slide: Slide,
    hover: Option<Action>,
    pressed: Option<Action>,
    captures_button: bool,
    locker: Option<locker::Locker>,
    quick: quick::Quick,
    quick_image: Option<Image>,
    power: power::PowerMenu,
}

pub(crate) fn load_wallpaper(wallpaper: &Path) -> Result<Image, crate::Error> {
    let bytes = senin_files::wallpaper::read(wallpaper)?;
    let (dimensions, rgb) = senin_files::wallpaper::decode(&bytes)?;
    let bgra: Vec<u8> = rgb
        .chunks_exact(3)
        .flat_map(|pixel| [pixel[2], pixel[1], pixel[0], 255])
        .collect();
    Ok(Image::new(dimensions.into(), bgra))
}

impl Shell {
    pub fn new(wallpaper: &Path, session: bool) -> Result<Self, crate::Error> {
        let font = Font::from_bytes(std::fs::read(FONT)?, FontSettings::default())?;
        let wallpaper = load_wallpaper(wallpaper)?;
        let (sender, backgrounds) = std::sync::mpsc::sync_channel(1);
        if let Some(path) = senin_files::wallpaper::location() {
            std::thread::spawn(move || {
                use std::os::unix::fs::MetadataExt;
                let mut previous = None;
                loop {
                    let current = path
                        .metadata()
                        .ok()
                        .map(|m| (m.ino(), m.mtime(), m.mtime_nsec()));
                    if current != previous {
                        previous = current;
                        let image = current.and_then(|_| load_wallpaper(&path).ok());
                        if sender.send(image).is_err() {
                            break;
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
            });
        }
        let brave_available =
            std::env::var_os("SENIN_X11_APPS").is_some() && Path::new(App::BRAVE).is_file();
        let preferences = Store::open();
        let mut desktop_files = DesktopFiles::open();
        desktop_files.set_visible(
            preferences
                .settings()
                .get(senin_display::Setting::HideDesktopItems)
                == 0,
        );
        Ok(Self {
            speech: Default::default(),
            tray: tray::Tray::new(session),
            font,
            wallpaper,
            backgrounds,
            custom: None,
            dock: None,
            desktop_files,
            menu_fonts: None,
            dock_menu: None,
            dock_drag: None,
            dock_slide: Slide::shown(),
            edge_reveal: false,
            clock: Clock::now(),
            clock_check: Instant::now(),
            network_connected: desktop::network_connected(),
            menu: None,
            size: (0, 0).into(),
            tasks: Vec::new(),
            keyboard: Default::default(),
            hud: None,
            center: notifications::Center::new(session),
            launcher: Launcher::default(),
            brave_available,
            brave_running: false,
            brave_icon: brave_available
                .then(|| assets::desktop_icon("brave-origin"))
                .flatten(),
            preferences,
            launcher_slide: Slide::default(),
            hover: None,
            pressed: None,
            captures_button: false,
            locker: None,
            quick: quick::Quick::new(session),
            quick_image: None,
            power: power::PowerMenu::new(session),
        })
    }

    fn invalidate(&mut self) {
        self.keyboard.image = None;
        self.center.image = None;
        self.quick_image = None;
        self.dock = None;
        self.menu = None;
    }

    pub fn update_tasks(&mut self, tasks: Vec<Task>) {
        // Preserve the order of task buttons as windows move through the stacking order.
        let mut tasks = tasks;
        tasks.sort_by_key(|task| {
            self.tasks
                .iter()
                .position(|old| task.window == old.window)
                .unwrap_or(usize::MAX)
        });
        if self.tasks != tasks {
            self.tasks = tasks;
            self.invalidate();
        }
    }

    pub fn next_window(&self, focused: Option<WindowId>, backwards: bool) -> Option<WindowId> {
        let count = self.tasks.len();
        if count == 0 {
            return None;
        }
        let current =
            focused.and_then(|window| self.tasks.iter().position(|task| task.window == window));
        let next = match (current, backwards) {
            (Some(index), true) => (index + count - 1) % count,
            (Some(index), false) => (index + 1) % count,
            (None, true) => count - 1,
            (None, false) => 0,
        };
        Some(self.tasks[next].window)
    }

    pub fn work_area(size: Size<i32>) -> Rectangle {
        let bottom = if Self::shell_fits(size) {
            HEIGHT + 2 * INSET
        } else {
            0
        };
        Rectangle::new(Point::default(), (size.w, (size.h - bottom).max(1)).into())
    }

    fn shell_fits(size: Size) -> bool {
        size.w >= 300 && size.h >= 2 * HEIGHT
    }

    fn dock_apps(&self, size: Size) -> impl Iterator<Item = App> {
        let visible = ((size.w - self.tray.width(size) - TRAY_WIDTH - START_WIDTH - 4 * INSET
            + GAP)
            / (APP_SLOT + GAP))
            .max(0) as usize;
        self.preferences
            .current
            .dock_order()
            .filter({
                let apps = App::ALL.map(|app| {
                    (app != App::BraveOrigin || self.brave_available)
                        && (self.preferences.current.pinned(app)
                            || self.tasks.iter().any(|task| task.app == Some(app))
                            || (app == App::BraveOrigin && self.brave_running))
                });
                move |app| apps[*app as usize]
            })
            .take(visible)
    }

    fn pins_width(&self, size: Size) -> i32 {
        let apps = self.dock_apps(size).count() as i32;
        apps * APP_SLOT + (apps - 1).max(0) * GAP
    }

    fn dock_tasks(&self, size: Size) -> usize {
        let available = size.w
            - self.tray.width(size)
            - self.pins_width(size)
            - START_WIDTH
            - TRAY_WIDTH
            - 4 * INSET
            - TASK_GAP;
        let capacity = ((available + GAP) / (APP_SLOT + GAP)).max(0) as usize;
        self.tasks
            .iter()
            .filter(|task| task.app.is_none())
            .count()
            .min(capacity)
    }

    fn dock_home(&self, size: Size<i32>) -> Option<Rectangle<i32>> {
        let tasks = self.dock_tasks(size) as i32;
        let apps_width = self.pins_width(size);
        let task_width = if tasks == 0 {
            0
        } else {
            tasks * (APP_SLOT + GAP) - GAP + if apps_width > 0 { TASK_GAP } else { 0 }
        };
        let width =
            2 * INSET + START_WIDTH + apps_width + task_width + TRAY_WIDTH + self.tray.width(size);
        Self::shell_fits(size).then(|| {
            Rectangle::new(
                ((size.w - width) / 2, size.h - HEIGHT - INSET).into(),
                (width, HEIGHT).into(),
            )
        })
    }

    pub fn dock_bounds(&self, size: Size) -> Option<Rectangle> {
        let mut dock = self.dock_home(size)?;
        dock.loc.y += self.dock_slide.offset(HEIGHT + INSET);
        (dock.loc.y < size.h).then_some(dock)
    }

    pub fn dock_clearance(&self, size: Size) -> Option<Rectangle> {
        let home = self.dock_home(size)?;
        Some(Rectangle::new(
            (home.loc.x - DOCK_CLEARANCE, home.loc.y - DOCK_CLEARANCE).into(),
            (
                home.size.w + 2 * DOCK_CLEARANCE,
                HEIGHT + INSET + DOCK_CLEARANCE,
            )
                .into(),
        ))
    }

    pub fn update_dock(
        &mut self,
        size: Size,
        blocked: bool,
        pointer: Point,
        dragging: bool,
    ) -> bool {
        let Some(zone) = self.dock_clearance(size) else {
            return false;
        };
        let edge = Rectangle::new(
            (0, size.h - REVEAL_EDGE).into(),
            (size.w, REVEAL_EDGE).into(),
        );
        self.edge_reveal =
            !dragging && (edge.contains(pointer) || (self.edge_reveal && zone.contains(pointer)));
        let holding = self.captures_button
            || self.dock_menu.is_some()
            || self.launcher.open
            || self.quick.open;
        let visible = !blocked
            || self.edge_reveal
            || holding
            || self
                .preferences
                .current
                .value(senin_display::Setting::KeepDock)
                != 0;
        if self.dock_slide.showing() == visible {
            return false;
        }
        self.hover = None;
        self.dock = None;
        self.dock_slide
            .set_visible(visible, Instant::now(), self.reduce_motion());
        self.reduce_motion()
    }

    fn dock_controls(&self, size: Size) -> Vec<Control> {
        let top = (HEIGHT - BUTTON_HEIGHT) / 2;
        let mut controls: Vec<_> = self
            .dock_apps(size)
            .enumerate()
            .map(|(index, app)| Control {
                action: Action::DockApp(app),
                bounds: Rectangle::new(
                    (INSET + START_WIDTH + index as i32 * (APP_SLOT + GAP), top).into(),
                    (APP_SLOT, BUTTON_HEIGHT).into(),
                ),
                label: app.name().into(),
                active: self.tasks.iter().any(|task| task.app == Some(app))
                    || (app == App::BraveOrigin && self.brave_running),
            })
            .collect();
        let apps_width = self.pins_width(size);
        let task_start =
            INSET + START_WIDTH + apps_width + if apps_width > 0 { TASK_GAP } else { 0 };
        for (index, task) in self
            .tasks
            .iter()
            .filter(|task| task.app.is_none())
            .take(self.dock_tasks(size))
            .enumerate()
        {
            controls.push(Control {
                action: Action::ToggleWindow(task.window),
                bounds: Rectangle::new(
                    (task_start + index as i32 * (APP_SLOT + GAP), top).into(),
                    (APP_SLOT, BUTTON_HEIGHT).into(),
                ),
                label: task.title.clone(),
                active: true,
            });
        }
        controls.push(Control {
            action: Action::ToggleApps,
            bounds: Rectangle::new((INSET, top).into(), (APP_SLOT, BUTTON_HEIGHT).into()),
            label: "Senin".into(),
            active: self.launcher.open,
        });
        self.tray_controls(size, &mut controls);
        controls
    }

    pub(crate) fn set_brave_running(&mut self, running: bool) {
        if self.brave_running != running {
            self.brave_running = running;
            self.dock = None;
        }
    }

    fn results(&self) -> Vec<(Action, String)> {
        let query = self.launcher.query.trim().to_lowercase();
        let mut results = Vec::new();
        for app in App::ALL {
            if app == App::BraveOrigin && !self.brave_available {
                continue;
            }
            let settings_match = app == App::Settings
                && [
                    "appearance",
                    "theme",
                    "display",
                    "keyboard",
                    "mouse",
                    "pointer",
                    "touchpad",
                    "scroll",
                    "layout",
                    "account",
                    "reduced motion",
                ]
                .iter()
                .any(|keyword| keyword.contains(&query));
            if app.name().to_lowercase().contains(&query)
                || app.executable().contains(&query)
                || settings_match
            {
                results.push((Action::App(app), app.name().into()));
            }
        }
        for task in &self.tasks {
            if task.title.to_lowercase().contains(&query) {
                let label = if task.minimized {
                    format!("{} · Minimized", task.title)
                } else {
                    task.title.clone()
                };
                results.push((Action::Window(task.window), label));
            }
        }
        for item in &self.tray.items {
            let label = format!("{} · Tray", item.title);
            if label.to_lowercase().contains(&query) {
                results.push((Action::Tray(item.id), label));
            }
        }
        results
    }

    fn visible_rows(size: Size<i32>) -> usize {
        ((size.h - HEIGHT - MENU_HEADER - MENU_FOOTER - 4 * INSET) / ROW_HEIGHT).clamp(0, 4)
            as usize
            * COLUMNS
    }

    fn menu_bounds(&self, size: Size<i32>) -> Option<Rectangle<i32>> {
        let taskbar = self.dock_home(size)?;
        let rows = Self::visible_rows(size);
        if rows == 0 {
            return None;
        }
        let height = MENU_HEADER
            + self.results().len().clamp(1, rows).div_ceil(COLUMNS) as i32 * ROW_HEIGHT
            + MENU_FOOTER;
        let width = (size.w - 2 * INSET).min(570);
        Some(Rectangle::new(
            (
                taskbar.loc.x.clamp(INSET, size.w - width - INSET),
                taskbar.loc.y - height - 12,
            )
                .into(),
            (width, height).into(),
        ))
    }

    fn panel_bounds(&self, size: Size) -> Option<Rectangle> {
        let bounds = self.menu_bounds(size)?;
        Some(Rectangle::new(
            bounds.loc + (0, self.launcher_slide.offset(7)).into(),
            bounds.size,
        ))
    }

    fn visible_launcher(&self, size: Size) -> Option<Rectangle> {
        if self.launcher.open || self.launcher_slide.active() {
            self.panel_bounds(size)
        } else {
            None
        }
    }

    pub fn motion_active(&self) -> bool {
        self.launcher_slide.active() || self.dock_slide.active()
    }

    pub fn advance_panel(&mut self, now: Instant, immediate: bool) -> Option<Rectangle> {
        let old_dock = self.dock_bounds(self.size);
        self.dock_slide.advance(now, self.reduce_motion());
        let new_dock = self.dock_bounds(self.size);
        let old = self.visible_launcher(self.size);
        self.launcher_slide
            .advance(now, immediate || self.preferences.current.reduce_motion);
        let new = self.visible_launcher(self.size);
        let panel_damage = match (old, new) {
            (Some(old), Some(new)) => Some(old.union(new)),
            _ => old.or(new),
        };
        let dock_damage = if old_dock == new_dock {
            None
        } else {
            match (old_dock, new_dock) {
                (Some(old), Some(new)) => Some(old.union(new)),
                _ => old_dock.or(new_dock),
            }
        };
        match (panel_damage, dock_damage) {
            (Some(panel), Some(dock)) => Some(panel.union(dock)),
            _ => panel_damage.or(dock_damage),
        }
    }

    pub fn enable_lock(&mut self, wallpaper: &Path) {
        match locker::Locker::start(self, wallpaper) {
            Ok(locker) => {
                self.locker = Some(locker);
                let current = self.preferences.current;
                self.quick.timers = Some((current.lock_minutes, current.sleep_minutes));
            }
            Err(error) => tracing::warn!(%error,"screen locking is unavailable"),
        }
    }

    fn poll_lock(&mut self) -> bool {
        let (Some(locker), Some((lock, sleep))) = (&mut self.locker, self.quick.timers) else {
            return false;
        };
        if !locker.active() {
            self.locker = None;
            self.quick.timers = None;
            self.desktop_files
                .notify("Screen locking is unavailable".into());
            self.invalidate();
            return true;
        }
        let current = &mut self.preferences.current;
        if (lock, sleep) != (current.lock_minutes, current.sleep_minutes) {
            current.lock_minutes = lock;
            current.sleep_minutes = sleep;
            self.preferences.enqueue_save();
        }
        match locker.poll(std::mem::take(&mut self.quick.lock_requested), lock, sleep) {
            Ok((manual, suspend)) => {
                if manual || suspend {
                    self.close_panels();
                }
                if suspend && self.power.options.contains(&Power::Suspend) {
                    self.request_power(Power::Suspend);
                }
                manual || suspend
            }
            Err(error) => {
                tracing::warn!(%error,"could not update screen lock");
                self.desktop_files
                    .notify("Could not update screen lock".into());
                true
            }
        }
    }

    pub fn poll_preferences(&mut self) -> bool {
        let lock_changed = self.poll_lock();
        let (power_changed, error) = self.power.poll();
        if power_changed {
            self.invalidate();
        }
        if let Some(message) = error {
            self.desktop_files.notify(message);
        }
        let mut changed = self.desktop_files.poll() || power_changed || lock_changed;
        changed |= self.expire_hud();
        changed |= self.center.poll(self.preferences.current.quiet);
        if self.tray.poll() {
            self.invalidate();
            changed = true;
        }
        if self.quick.poll() {
            self.invalidate();
            changed = true;
        }
        let now = Instant::now();
        if now >= self.clock_check {
            self.clock_check = now + std::time::Duration::from_secs(2);
            if self.quick.refresh_battery() {
                self.quick_image = None;
                changed = true;
            }
            let clock = Clock::now();
            let connected = desktop::network_connected();
            if self.clock != clock || self.network_connected != connected {
                self.clock = clock;
                self.network_connected = connected;
                self.quick_image = None;
                self.dock = None;
                changed = true;
            }
        }
        self.preferences.poll();
        changed
    }

    pub fn reduce_motion(&self) -> bool {
        self.preferences.current.reduce_motion
    }

    pub fn saved_input(&self) -> senin_display::InputSettings {
        self.preferences.current.input
    }
    pub fn save_input(&mut self, setting: senin_display::Setting, value: u8) {
        self.preferences.current.input.set(setting, value);
        self.preferences.enqueue_save();
    }

    pub fn settings(&self) -> senin_display::Settings {
        self.preferences.settings()
    }

    pub fn change_setting(&mut self, setting: senin_display::Setting, value: u8) {
        if setting == senin_display::Setting::ScreenReader && value != 0 && !speech::available() {
            self.desktop_files
                .notify("Install espeak-ng to use Screen Reader".into());
            return;
        }
        if self.preferences.change_setting(setting, value) {
            if setting == senin_display::Setting::HideDesktopItems {
                self.desktop_files.set_visible(value == 0);
            }
            self.quick_image = None;
            self.retarget_panel();
        }
    }

    fn menu_controls(&self, size: Size<i32>, panel: Size) -> Vec<Control> {
        let tile = (panel.w - 36 - 2 * GAP) / COLUMNS as i32;
        self.results()
            .into_iter()
            .enumerate()
            .skip(self.launcher.offset)
            .take(Self::visible_rows(size))
            .enumerate()
            .map(|(cell, (index, (action, label)))| Control {
                action,
                bounds: Rectangle::new(
                    (
                        18 + (cell % COLUMNS) as i32 * (tile + GAP),
                        MENU_HEADER + (cell / COLUMNS) as i32 * ROW_HEIGHT,
                    )
                        .into(),
                    (tile, ROW_HEIGHT - 8).into(),
                ),
                label,
                active: self.power.focus.is_none() && self.launcher.selected == index,
            })
            .chain(self.power_controls(panel))
            .collect()
    }

    pub fn request_power(&mut self, action: Power) {
        self.power.run(action);
    }

    fn power_controls(&self, panel: Size) -> Vec<Control> {
        let options = self.power.confirmation.as_slice();
        let options = if options.is_empty() {
            &self.power.options[..]
        } else {
            options
        };
        let width =
            ((panel.w - 32) / options.len() as i32).min(if self.power.confirmation.is_some() {
                212
            } else {
                150
            });
        let start = panel.w - 16 - width * options.len() as i32;
        options
            .iter()
            .enumerate()
            .map(|(i, &action)| Control {
                action: Action::Power(action),
                bounds: Rectangle::new(
                    (start + i as i32 * width, panel.h - 46).into(),
                    (width, 36).into(),
                ),
                label: if self.power.confirmation.is_some() {
                    match action {
                        Power::Suspend if self.locker.is_none() => {
                            "Suspend without locking?".into()
                        }
                        _ => format!("Confirm {}", action.label().to_lowercase()),
                    }
                } else {
                    action.label().into()
                },
                active: self.power.focus == Some(action),
            })
            .collect()
    }

    pub fn pointer_over(&self, size: Size<i32>, point: Point<f64>) -> bool {
        [
            self.keyboard.bounds(size),
            self.center.bounds(size),
            Self::hud_panel(&self.hud, size).map(|p| p.bounds),
            self.dock_bounds(size),
            self.quick_bounds(size),
            self.launcher
                .open
                .then(|| self.panel_bounds(size))
                .flatten(),
        ]
        .into_iter()
        .flatten()
        .any(|bounds| bounds.to_f64().contains(point))
    }

    pub fn panels_intersect(&self, size: Size, area: Rectangle) -> bool {
        [
            self.keyboard.bounds(size),
            self.center.bounds(size),
            Self::hud_panel(&self.hud, size).map(|p| p.bounds),
            self.dock_bounds(size),
            self.visible_launcher(size),
            self.quick_bounds(size),
        ]
        .into_iter()
        .flatten()
        .any(|panel| panel.intersection(area).is_some())
    }

    fn action_at(&self, size: Size<i32>, point: Point<f64>) -> Option<Action> {
        if let Some(bounds) = self
            .keyboard
            .bounds(size)
            .filter(|b| b.to_f64().contains(point))
        {
            return self.keyboard.hit(bounds, point);
        }
        if let Some(bounds) = self
            .quick_bounds(size)
            .filter(|b| b.to_f64().contains(point))
        {
            return self.quick_at(bounds, point);
        }
        if let Some(bounds) = self
            .launcher
            .open
            .then(|| self.panel_bounds(size))
            .flatten()
            .filter(|bounds| bounds.to_f64().contains(point))
        {
            return self
                .menu_controls(size, bounds.size)
                .into_iter()
                .find(|item| item.bounds.to_f64().contains(point - bounds.loc.to_f64()))
                .map(|item| item.action);
        }
        let dock = self.dock_bounds(size)?;
        if !dock.to_f64().contains(point) {
            return None;
        }
        if point.x >= f64::from(dock.loc.x + dock.size.w - INSET - TRAY_WIDTH) {
            return Some(Action::ToggleQuick);
        }
        self.dock_controls(size)
            .into_iter()
            .find(|item| item.bounds.to_f64().contains(point - dock.loc.to_f64()))
            .map(|item| item.action)
    }

    pub fn motion(&mut self, size: Size<i32>, point: Point<f64>) -> bool {
        if self.dragging_volume() {
            self.drag_volume(size, point.x);
            return true;
        }
        if let Some(drag) = &mut self.dock_drag {
            let delta = point - drag.start;
            if drag.image.is_none() && delta.x.abs().max(delta.y.abs()) < 6.0 {
                return false;
            }
            if drag.image.is_none() {
                let artwork = assets::tile(&Action::DockApp(drag.app), self.brave_icon.as_deref());
                if let Some(pixels) = artwork {
                    drag.image = Some(Image::new(
                        (assets::TILE_SIZE, assets::TILE_SIZE).into(),
                        pixels.to_vec(),
                    ));
                } else {
                    let mut pixels = vec![0; (assets::TILE_SIZE * assets::TILE_SIZE * 4) as usize];
                    icon(
                        &mut pixels,
                        assets::TILE_SIZE,
                        (11, 11),
                        Icon::Window,
                        [175, 202, 186, 255],
                    );
                    drag.image = Some(Image::new(
                        (assets::TILE_SIZE, assets::TILE_SIZE).into(),
                        pixels,
                    ));
                }
                self.dock = None;
            }
            drag.offset = (delta.x.round() as i32, delta.y.round() as i32).into();
            return true;
        }
        let hover = self.action_at(size, point);
        if self.hover == hover {
            return false;
        }
        self.hover = hover;
        self.invalidate();
        true
    }

    fn retarget_panel(&mut self) {
        self.launcher_slide.set_visible(
            self.launcher.open,
            Instant::now(),
            self.preferences.current.reduce_motion,
        );
        self.invalidate();
    }

    fn close_panels(&mut self) {
        self.center.close();
        self.quick.close();
        self.launcher.open = false;
        self.power.reset();
        self.retarget_panel();
    }

    pub(crate) fn close_app_panels(&mut self) {
        self.close_panels();
    }

    fn activate(&mut self, action: Action) -> Option<Action> {
        match action {
            Action::Tray(id) => {
                if let Some(dock) = self.dock_home(self.size) {
                    let x = self
                        .dock_controls(self.size)
                        .iter()
                        .find(|c| c.action == action)
                        .map_or(dock.size.w / 2, |c| c.bounds.loc.x + c.bounds.size.w / 2);
                    self.tray.click(id, false, dock.loc.x + x, dock.loc.y);
                }
                self.close_panels();
                None
            }
            Action::Keyboard(index) => self.keyboard.activate(index),
            Action::ToggleQuick => {
                self.keyboard = Default::default();
                if self.launcher.open {
                    self.close_panels();
                }
                self.quick.toggle();
                if self.quick_bounds(self.size).is_none() {
                    self.quick.close();
                }
                self.invalidate();
                None
            }
            Action::Quick(change) => {
                self.quick.apply(change);
                self.invalidate();
                None
            }
            Action::ToggleApps => {
                self.keyboard = Default::default();
                self.quick.close();
                if self.launcher.open {
                    self.close_panels();
                } else {
                    self.power.reset();
                    if !self.launcher_slide.active() {
                        self.launcher.close();
                    }
                    self.launcher.open = true;
                    self.retarget_panel();
                }
                None
            }
            Action::Power(action) => {
                if !self.power.select(action) {
                    return None;
                }
                self.close_panels();
                Some(Action::Power(action))
            }
            action => {
                self.close_panels();
                Some(action)
            }
        }
    }

    pub fn reset_pointer(&mut self) {
        self.dock_drag = None;
        self.hover = None;
        self.pressed = None;
        self.captures_button = false;
        self.invalidate();
    }

    pub fn click(
        &mut self,
        size: Size<i32>,
        point: Point<f64>,
        pressed: bool,
        primary: bool,
    ) -> (bool, Option<Action>) {
        let over = self.pointer_over(size, point);
        if !primary {
            return (over, None);
        }
        if pressed && self.center_press(size, point) {
            self.captures_button = true;
            self.pressed = None;
            return (true, None);
        }
        let action = self.action_at(size, point);
        if pressed {
            if let Some(Action::DockApp(app)) = action {
                if let Some(dock) = self.dock_bounds(size) {
                    if let Some(control) = self
                        .dock_controls(size)
                        .into_iter()
                        .find(|control| control.action == Action::DockApp(app))
                    {
                        self.dock_drag = Some(DockDrag {
                            app,
                            origin: Rectangle::new(
                                dock.loc + control.bounds.loc,
                                control.bounds.size,
                            ),
                            start: point,
                            offset: Point::default(),
                            image: None,
                        });
                    }
                }
            }
            self.pressed = action;
            if self.dragging_volume() {
                self.drag_volume(size, point.x);
            }
            self.captures_button = over;
            if !over {
                self.close_panels();
            }
            self.invalidate();
            return (over, None);
        }
        let consumed = self.captures_button;
        self.captures_button = false;
        if self.dragging_volume() {
            self.drag_volume(size, point.x);
            self.pressed = None;
            self.invalidate();
            return (true, None);
        }
        let original = self.pressed.take();
        if let Some(drag) = self.dock_drag.take().filter(|drag| drag.image.is_some()) {
            if let Some(Action::DockApp(target)) = action {
                self.preferences.move_dock_app(drag.app, target);
            }
            self.invalidate();
            return (true, None);
        }
        self.invalidate();
        (
            consumed,
            action
                .filter(|action| Some(action) == original.as_ref())
                .and_then(|action| self.activate(action)),
        )
    }

    pub fn scroll(&mut self, size: Size<i32>, point: Point<f64>, amount: f64) -> bool {
        if self
            .center
            .bounds(size)
            .is_some_and(|b| b.to_f64().contains(point))
        {
            self.center.scroll(amount > 0., size);
            return true;
        }
        if self
            .quick_bounds(size)
            .is_some_and(|b| b.to_f64().contains(point))
        {
            if matches!(
                self.action_at(size, point),
                Some(Action::Quick(quick::Change::Volume(_)))
            ) {
                self.quick.adjust_volume(amount < 0.);
                self.invalidate();
            } else {
                self.quick_scroll(amount);
            }
            return true;
        }
        if !self.launcher.open
            || !self
                .panel_bounds(size)
                .is_some_and(|bounds| bounds.to_f64().contains(point))
        {
            return false;
        }
        if amount > 0.0 {
            self.launcher.selected += COLUMNS;
        } else if amount < 0.0 {
            self.launcher.selected = self.launcher.selected.saturating_sub(COLUMNS);
        }
        self.launcher
            .fit(self.results().len(), Self::visible_rows(size));
        self.invalidate();
        true
    }

    pub fn key(
        &mut self,
        key: Key,
        modifiers: Modifiers,
        shell_visible: bool,
    ) -> Option<Option<Action>> {
        if modifiers.logo && modifiers.alt && !modifiers.ctrl && !modifiers.shift {
            match key {
                Key::Text('s' | 'S') => {
                    let enable = !self.preferences.current.screen_reader;
                    self.change_setting(senin_display::Setting::ScreenReader, u8::from(enable));
                    if self.preferences.current.screen_reader == enable {
                        self.desktop_files.notify(
                            if enable {
                                "Screen Reader on"
                            } else {
                                "Screen Reader off"
                            }
                            .into(),
                        );
                    }
                    return Some(None);
                }
                Key::Text('r' | 'R') if self.preferences.current.screen_reader => {
                    self.speech.repeat();
                    return Some(None);
                }
                _ => {}
            }
        }
        if key == Key::Named(NamedKey::Escape) && self.dock_drag.is_some() {
            self.reset_pointer();
            return Some(None);
        }
        if let Key::Text(letter) = key {
            if modifiers.logo && !modifiers.ctrl {
                use senin_display::Setting;
                for (setting, _, symbol) in Setting::SHORTCUTS {
                    if letter.to_ascii_uppercase() != symbol
                        || setting.shortcut_modifiers(self.preferences.current.value(setting))
                            != (modifiers.shift, modifiers.alt)
                    {
                        continue;
                    }
                    match setting {
                        Setting::NoticeShortcut if shell_visible => self.toggle_center(),
                        Setting::KeyboardShortcut => {
                            self.close_panels();
                            self.keyboard.toggle();
                        }
                        Setting::QuickShortcut if shell_visible => {
                            return Some(self.activate(Action::ToggleQuick))
                        }
                        Setting::ZoomShortcut => return Some(Some(Action::Magnify)),
                        _ => continue,
                    }
                    return Some(None);
                }
            }
        }
        if self.center_key(key) {
            return Some(None);
        }
        let window_action = if modifiers.alt && !modifiers.ctrl && !modifiers.logo {
            match key {
                Key::Named(NamedKey::Tab) => Some(Action::CycleWindows {
                    backwards: modifiers.shift,
                }),
                Key::Named(NamedKey::F4) if !modifiers.shift => Some(Action::CloseFocused),
                _ => None,
            }
        } else {
            None
        };
        if let Some(action) = window_action {
            self.close_panels();
            return Some(Some(action));
        }
        if !shell_visible {
            return None;
        }
        if self.quick.open {
            self.invalidate();
            if !modifiers.ctrl && !modifiers.alt && !modifiers.logo {
                self.quick.key(key, modifiers.shift);
            }
            return Some(None);
        }
        let shortcut = modifiers.ctrl
            && modifiers.shift
            && key == Key::Text(' ')
            && Self::visible_rows(self.size) != 0;
        if shortcut {
            return Some(self.activate(Action::ToggleApps));
        }
        if !self.launcher.open {
            return None;
        }
        if key == Key::Named(NamedKey::Escape) {
            self.close_panels();
            return Some(None);
        }
        self.invalidate();
        let allow_input = !modifiers.ctrl && !modifiers.alt && !modifiers.logo;
        if key == Key::Named(NamedKey::Tab) && allow_input {
            let enter = self.power.focus.is_none();
            self.power.reset();
            if enter {
                self.power.focus = Some(Power::Logout);
            }
            return Some(None);
        }
        if let Some(action) = self.power.focus.filter(|_| allow_input) {
            match key {
                Key::Named(NamedKey::Enter) | Key::Text(' ') => {
                    return Some(self.activate(Action::Power(action)));
                }
                Key::Named(NamedKey::Left | NamedKey::Right) => {
                    self.power.step(key == Key::Named(NamedKey::Right));
                    return Some(None);
                }
                _ => {}
            }
        }
        self.power.reset();
        let matches: Vec<_> = self
            .results()
            .into_iter()
            .map(|(action, _)| action)
            .collect();
        let action = self.launcher.key(
            key,
            &matches,
            Self::visible_rows(self.size),
            !modifiers.ctrl && !modifiers.alt && !modifiers.logo,
        );
        self.launcher
            .fit(self.results().len(), Self::visible_rows(self.size));
        Some(action.and_then(|action| self.activate(action)))
    }

    pub fn poll_wallpaper(&mut self) -> bool {
        if let Ok(image) = self.backgrounds.try_recv() {
            self.custom = image;
            return true;
        }
        false
    }

    pub fn wallpaper(&self) -> &Image {
        self.custom.as_ref().unwrap_or(&self.wallpaper)
    }

    pub fn panels(&mut self, size: Size<i32>) -> Vec<Panel<'_>> {
        if self.size != size {
            self.size = size;
            if self.quick_bounds(size).is_none() {
                self.quick.close();
            }
            self.invalidate();
        }
        self.launcher
            .fit(self.results().len(), Self::visible_rows(size));
        self.draw_keyboard(size);
        self.draw_center(size);
        let mut panels = Vec::new();
        if let Some(dock) = self.dock_bounds(size) {
            if self.dock.is_none() {
                self.dock = Some(self.paint(dock.size, self.dock_controls(size), false));
            }
            panels.push(Panel {
                bounds: dock,
                image: self.dock.as_ref().unwrap(),
                opacity: 255,
            });
        }
        if let Some(bounds) = self.visible_launcher(size) {
            if self.menu.is_none() {
                self.menu =
                    Some(self.paint(bounds.size, self.menu_controls(size, bounds.size), true));
            }
            panels.push(Panel {
                bounds,
                image: self.menu.as_ref().unwrap(),
                opacity: self.launcher_slide.opacity(),
            });
        }
        if let Some(bounds) = self.quick_bounds(size) {
            if self.quick_image.is_none() {
                self.quick_image = Some(self.paint_quick(bounds.size));
            }
            panels.push(Panel {
                bounds,
                image: self.quick_image.as_ref().unwrap(),
                opacity: 255,
            });
        }
        if (self.desktop_files.has_menu() || self.dock_menu_open()) && self.menu_fonts.is_none() {
            self.menu_fonts = senin_ui::Fonts::load().ok();
        }
        let dock_viewport = self.dock_menu_viewport(size);
        if let (Some(menu), Some(fonts)) = (&mut self.dock_menu, &self.menu_fonts) {
            if let Some(panel) = menu.panel(dock_viewport, fonts) {
                panels.push(panel);
            }
        }
        if self.desktop_files.has_menu() {
            if let Some(fonts) = &self.menu_fonts {
                if let Some(popup) = self.desktop_files.context_panel(size, fonts) {
                    panels.push(popup);
                }
            }
        } else if let Some(notice) = self.desktop_files.notice_panel(size, &self.font) {
            panels.push(notice);
        }
        if let Some(drag) = &self.dock_drag {
            if let Some(image) = &drag.image {
                let center = (
                    (drag.origin.size.w - image.size.w) / 2,
                    (drag.origin.size.h - image.size.h) / 2,
                );
                panels.push(Panel {
                    bounds: Rectangle::new(
                        drag.origin.loc + drag.offset + center.into(),
                        image.size,
                    ),
                    image,
                    opacity: 234,
                });
            }
        }
        panels.extend(self.keyboard.panel(size));
        panels.extend(self.center.panel(size));
        panels.extend(Self::hud_panel(&self.hud, size));
        panels
    }

    fn material(&self, mut color: [u8; 4]) -> [u8; 4] {
        if self.preferences.current.high_contrast || self.preferences.current.opaque_panels {
            color[3] = 255;
        }
        color
    }

    fn dock_material(&self, mut color: [u8; 4]) -> [u8; 4] {
        if self.preferences.current.light_theme {
            for channel in &mut color[..3] {
                *channel = 255 - *channel / 2;
            }
        }
        self.material(color)
    }

    fn panel_border(&self) -> [u8; 4] {
        if self.preferences.current.high_contrast {
            [190, 202, 217, 255]
        } else {
            [108, 116, 128, 115]
        }
    }

    fn paint(&self, size: Size<i32>, controls: Vec<Control>, menu: bool) -> Image {
        let width = size.w;
        let mut pixels = vec![0; (width * size.h * 4) as usize];
        let radius = if menu { 20 } else { 17 };
        rounded(
            &mut pixels,
            width,
            Rectangle::from_size(size),
            radius,
            self.panel_border(),
        );
        rounded(
            &mut pixels,
            width,
            Rectangle::new((1, 1).into(), (width - 2, size.h - 2).into()),
            radius - 1,
            self.dock_material(if menu { MENU } else { PANEL }),
        );
        if menu {
            let field = Rectangle::new((18, 15).into(), (width - 36, 36).into());
            rounded(
                &mut pixels,
                width,
                field,
                10,
                self.dock_material([47, 53, 62, 241]),
            );
            icon(
                &mut pixels,
                width,
                (32, 24),
                Icon::Search,
                self.dock_ink([185, 197, 212, 255]),
            );
            let query = if self.launcher.query.is_empty() {
                "Search apps and windows"
            } else {
                &self.launcher.query
            };
            self.draw_label(
                &mut pixels,
                width,
                Rectangle::new((57, 15).into(), (width - 76, 36).into()),
                query,
                false,
            );
            if controls.len() == 1 {
                self.draw_label(
                    &mut pixels,
                    width,
                    Rectangle::new((21, MENU_HEADER).into(), (width - 42, 42).into()),
                    "No matches",
                    false,
                );
            }
            rounded(
                &mut pixels,
                width,
                Rectangle::new((16, size.h - MENU_FOOTER).into(), (width - 32, 1).into()),
                0,
                self.panel_border(),
            );
        } else {
            let status_x = width - INSET - TRAY_ICON_WIDTH - CLOCK_WIDTH;
            rounded(
                &mut pixels,
                width,
                Rectangle::new((status_x - 4, 13).into(), (1, size.h - 26).into()),
                0,
                self.panel_border(),
            );
            if self.quick.open || self.hover == Some(Action::ToggleQuick) {
                rounded(
                    &mut pixels,
                    width,
                    Rectangle::new((status_x - 2, 7).into(), (TRAY_WIDTH, 40).into()),
                    10,
                    self.dock_material([56, 74, 93, 255]),
                );
            }
            if let Some(clock) = self.clock {
                let line_height = 16;
                let x = status_x + TRAY_ICON_WIDTH;
                let top = size.h / 2 - line_height;
                for (line, label) in clock
                    .taskbar(
                        self.preferences.current.clock_24_hour,
                        self.preferences
                            .current
                            .value(senin_display::Setting::DateFormat),
                    )
                    .iter()
                    .enumerate()
                {
                    let y = top + line as i32 * line_height;
                    self.draw_text(
                        &mut pixels,
                        width,
                        Rectangle::new((x, y).into(), (CLOCK_WIDTH, line_height).into()),
                        label,
                        LabelStyle {
                            size: 12.0,
                            color: self.dock_ink([231, 236, 241, 255]),
                            centered: true,
                        },
                    );
                }
            }
            icon(
                &mut pixels,
                width,
                (status_x + 4, (size.h - 18) / 2),
                Icon::Network(self.network_connected),
                self.dock_ink([166, 198, 226, 255]),
            );
        }
        for item in controls {
            if !menu
                && self.dock_drag.as_ref().is_some_and(|drag| {
                    drag.image.is_some() && item.action == Action::DockApp(drag.app)
                })
            {
                continue;
            }
            let color = self.dock_material(
                match (
                    self.pressed.as_ref() == Some(&item.action),
                    self.hover.as_ref() == Some(&item.action),
                    item.active,
                    &item.action,
                ) {
                    (true, true, _, _) => [70, 91, 124, 255],
                    (_, true, _, _) => [57, 66, 81, 246],
                    (_, _, true, _) => [47, 59, 76, 246],
                    _ => PANEL,
                },
            );
            let bounds = item.bounds;
            let x = bounds.loc.x;
            let y = bounds.loc.y;
            let w = bounds.size.w;
            let h = bounds.size.h;
            if menu && item.active {
                rounded(&mut pixels, width, bounds, 10, [118, 148, 193, 225]);
                rounded(
                    &mut pixels,
                    width,
                    Rectangle::new((x + 1, y + 1).into(), (w - 2, h - 2).into()),
                    9,
                    color,
                );
            } else if self.hover.as_ref() == Some(&item.action) {
                rounded(&mut pixels, width, bounds, 10, color);
            }
            let artwork = assets::tile(&item.action, self.brave_icon.as_deref());
            if let Action::Power(action) = item.action {
                let show_icon = action != Power::Suspend
                    && w >= 140
                    && (action == Power::Logout || self.power.confirmation.is_some());
                if show_icon {
                    icon(
                        &mut pixels,
                        width,
                        (x + 12, y + (h - 18) / 2),
                        Icon::Power,
                        self.dock_ink(AMBER),
                    );
                }
                let inset = if show_icon { 34 } else { 0 };
                self.draw_label(
                    &mut pixels,
                    width,
                    Rectangle::new((x + inset, y).into(), (w - inset, h).into()),
                    &item.label,
                    true,
                );
            } else if menu {
                let badge = (x + (w - 44) / 2, y + 10);
                let tray_icon = if let Action::Tray(id) = item.action {
                    self.tray
                        .items
                        .iter()
                        .find(|e| e.id == id)
                        .and_then(|e| e.pixels.as_deref())
                } else {
                    None
                };
                if let Some(image) = tray_icon {
                    assets::draw(
                        &mut pixels,
                        width,
                        badge.0 + 12,
                        badge.1 + 12,
                        assets::STATUS_SIZE,
                        image,
                    );
                } else if let Some(image) = artwork {
                    assets::draw(
                        &mut pixels,
                        width,
                        badge.0 + 2,
                        badge.1 + 2,
                        assets::TILE_SIZE,
                        image,
                    );
                } else {
                    rounded(
                        &mut pixels,
                        width,
                        Rectangle::new(badge.into(), (44, 44).into()),
                        12,
                        palette::FALLBACK_TILE,
                    );
                    icon(
                        &mut pixels,
                        width,
                        (badge.0 + 13, badge.1 + 13),
                        Icon::Window,
                        [175, 202, 186, 255],
                    );
                }
                self.draw_label(
                    &mut pixels,
                    width,
                    Rectangle::new((x + 5, y + 57).into(), (w - 10, 25).into()),
                    &item.label,
                    true,
                );
            } else {
                if let Action::Tray(id) = item.action {
                    if let Some(entry) = self.tray.items.iter().find(|entry| entry.id == id) {
                        let d = assets::STATUS_SIZE;
                        if let Some(icon) = &entry.pixels {
                            assets::draw(
                                &mut pixels,
                                width,
                                x + (w - d) / 2,
                                y + (h - d) / 2,
                                d,
                                icon,
                            );
                        } else {
                            let letter = item
                                .label
                                .chars()
                                .next()
                                .unwrap_or('?')
                                .to_ascii_uppercase();
                            rounded(
                                &mut pixels,
                                width,
                                Rectangle::new(
                                    (x + (w - d) / 2, y + (h - d) / 2).into(),
                                    (d, d).into(),
                                ),
                                7,
                                palette::FALLBACK_TILE,
                            );
                            self.draw_label(&mut pixels, width, bounds, &letter.to_string(), true);
                        }
                        if entry.attention {
                            rounded(
                                &mut pixels,
                                width,
                                Rectangle::new((x + w - 8, y + 5).into(), (6, 6).into()),
                                3,
                                AMBER,
                            );
                        }
                    }
                } else if item.action == Action::ToggleApps {
                    let icon_size = assets::STATUS_SIZE;
                    assets::draw(
                        &mut pixels,
                        width,
                        x + (w - icon_size) / 2,
                        y + (h - icon_size) / 2,
                        icon_size,
                        assets::LOGO,
                    );
                } else if let Some(image) = artwork {
                    assets::draw(
                        &mut pixels,
                        width,
                        x + (w - assets::TILE_SIZE) / 2,
                        y + (h - assets::TILE_SIZE) / 2,
                        assets::TILE_SIZE,
                        image,
                    );
                } else {
                    let badge = Rectangle::new((x + 4, y + 2).into(), (w - 8, h - 4).into());
                    rounded(&mut pixels, width, badge, 10, palette::FALLBACK_TILE);
                    icon(
                        &mut pixels,
                        width,
                        (x + (w - 18) / 2, y + (h - 18) / 2),
                        Icon::Window,
                        [175, 202, 186, 255],
                    );
                }
                if item.active
                    && matches!(item.action, Action::DockApp(_) | Action::ToggleWindow(_))
                {
                    rounded(
                        &mut pixels,
                        width,
                        Rectangle::new((x + (w - 4) / 2, size.h - 6).into(), (4, 4).into()),
                        2,
                        [231, 240, 250, 235],
                    );
                }
            }
        }
        Image::new(size, pixels)
    }

    fn draw_label(
        &self,
        pixels: &mut [u8],
        stride: i32,
        bounds: Rectangle<i32>,
        label: &str,
        centered: bool,
    ) {
        let size = if bounds.size.w < 75 { 12.0 } else { 14.0 };
        let color = if self.preferences.current.high_contrast {
            [255; 4]
        } else {
            [235, 244, 241, 255]
        };
        self.draw_text(
            pixels,
            stride,
            bounds,
            label,
            LabelStyle {
                size,
                color: self.dock_ink(color),
                centered,
            },
        );
    }

    fn accent(&self) -> [u8; 4] {
        let prefs = self.preferences.current;
        let rgb = senin_ui::accents(prefs.light_theme)
            [prefs.value(senin_display::Setting::Accent) as usize];
        let [_, r, g, b] = rgb.to_be_bytes();
        [r, g, b, 255]
    }

    fn dock_ink(&self, color: [u8; 4]) -> [u8; 4] {
        if self.preferences.current.light_theme {
            [29, 34, 41, color[3]]
        } else {
            color
        }
    }

    fn draw_text(
        &self,
        pixels: &mut [u8],
        stride: i32,
        bounds: Rectangle,
        label: &str,
        style: LabelStyle,
    ) {
        let LabelStyle {
            size,
            color,
            centered,
        } = style;
        let mut size = if self
            .preferences
            .current
            .value(senin_display::Setting::LargeText)
            != 0
        {
            (size * 1.2).min(bounds.size.h as f32)
        } else {
            size
        };
        let available = bounds.size.w as f32 - 6.0;
        // Keep the entire date visible, including with larger labels enabled.
        if bounds.size.w == CLOCK_WIDTH && bounds.size.h == 16 && centered {
            let width: f32 = label
                .chars()
                .map(|ch| self.font.metrics(ch, size).advance_width)
                .sum();
            if width > available {
                size *= (available - 1.) / width;
            }
        }
        let advance = |ch| self.font.metrics(ch, size).advance_width;
        let label_width: f32 = label.chars().map(advance).sum();
        let clipped;
        let (label, text_width) = if label_width > available {
            let ellipsis = advance('…');
            let mut used = 0.0;
            clipped = label
                .chars()
                .take_while(|ch| {
                    used += advance(*ch);
                    used + ellipsis <= available
                })
                .chain(std::iter::once('…'))
                .collect::<String>();
            let width = clipped.chars().map(advance).sum::<f32>();
            (clipped.as_str(), width)
        } else {
            (label, label_width)
        };
        let offset = if centered {
            (bounds.size.w as f32 - text_width) / 2.0
        } else {
            0.0
        };
        let mut pen = bounds.loc.x as f32 + offset;
        let baseline = bounds.loc.y + bounds.size.h / 2 + (size * 0.35).round() as i32;
        for ch in label.chars() {
            let (glyph, mask) = self.font.rasterize(ch, size);
            let origin = (
                pen.round() as i32 + glyph.xmin,
                baseline - glyph.ymin - glyph.height as i32,
            );
            for (index, coverage) in mask.into_iter().enumerate() {
                let x = origin.0 + (index % glyph.width) as i32;
                let y = origin.1 + (index / glyph.width) as i32;
                if !bounds.contains((x, y)) {
                    continue;
                }
                let index = ((y * stride + x) * 4) as usize;
                let coverage = u16::from(coverage);
                for (channel, foreground) in pixels[index..index + 4]
                    .iter_mut()
                    .zip(color.map(u16::from))
                {
                    *channel = ((u16::from(*channel) * (255 - coverage) + foreground * coverage)
                        / 255) as u8;
                }
            }
            pen += glyph.advance_width;
        }
    }
}

pub(crate) fn login_logo() -> &'static Image {
    static LOGO: std::sync::OnceLock<Image> = std::sync::OnceLock::new();
    LOGO.get_or_init(|| Image::new((20, 20).into(), assets::LOGO.to_vec()))
}

pub(crate) fn rounded(
    pixels: &mut [u8],
    stride: i32,
    bounds: Rectangle<i32>,
    radius: i32,
    rgba: [u8; 4],
) {
    let (w, h) = (bounds.size.w, bounds.size.h);
    let radius = radius.min(w / 2).min(h / 2);
    let premul = |channel: u8| (u16::from(channel) * u16::from(rgba[3]) / 255) as u8;
    let fill = [premul(rgba[2]), premul(rgba[1]), premul(rgba[0]), rgba[3]];
    for y in 0..h {
        let dy = radius - y.min(h - 1 - y);
        for x in 0..w {
            let dx = radius - x.min(w - 1 - x);
            let coverage = corner_coverage(radius, dx, dy);
            if coverage == 0 {
                continue;
            }
            let index = (((bounds.loc.y + y) * stride + bounds.loc.x + x) * 4) as usize;
            let pixel = &mut pixels[index..index + 4];
            if coverage == 255 {
                pixel.copy_from_slice(&fill);
            } else {
                for (under, over) in pixel.iter_mut().zip(fill) {
                    *under =
                        ((u16::from(*under) * (255 - coverage) + u16::from(over) * coverage + 127)
                            / 255) as u8;
                }
            }
        }
    }
}

fn corner_coverage(radius: i32, dx: i32, dy: i32) -> u16 {
    let squared = |x, y| x * x + y * y;
    if dx <= 0 || dy <= 0 || squared(dx, dy) <= radius * radius {
        return 255;
    }
    if squared(dx - 1, dy - 1) >= radius * radius {
        return 0;
    }

    // Sample the partial pixels only. Straight edges and corner interiors use exact coverage.
    let mut inside = 0;
    for sub_y in [1, 3, 5, 7] {
        for sub_x in [1, 3, 5, 7] {
            inside += u16::from(squared(dx * 8 - sub_x, dy * 8 - sub_y) <= (radius * 8).pow(2));
        }
    }
    (inside * 255 + 8) / 16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_fill_blends_edges_and_preserves_a_translucent_interior() {
        let mut pixels = [0; 8 * 8 * 4];
        let bounds = Rectangle::from_size((8, 8).into());
        rounded(&mut pixels, 8, bounds, 4, [20, 40, 60, 160]);
        let alpha = |x: usize, y: usize| pixels[(y * 8 + x) * 4 + 3];
        assert_eq!(alpha(0, 0), 0);
        assert!((1..160).contains(&alpha(1, 0)));
        assert_eq!(alpha(1, 0), alpha(6, 0));
        assert_eq!(alpha(4, 4), 160);
    }
}
