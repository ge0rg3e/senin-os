use std::{
    ffi::OsStr,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

use fontdue::{Font, FontSettings};
use senin_display::{Key, Modifiers, NamedKey};

use crate::{
    geometry::{Point, Rectangle, Size},
    render::Image,
    windows::{Window, WindowId},
};

mod app_icons;
mod assets;
pub(crate) use assets::{argb_icon, tile_pixmap, TILE_SIZE};
mod desktop;
mod desktop_actions;
mod desktop_files;
mod dock_menu;
pub(crate) mod history;
mod hud;
mod input;
mod keyboard;
mod launcher;
mod start;
pub(crate) use hud::Preview;
mod locker;
mod motion;
pub(crate) use motion::Slide;
pub(crate) const CONTEXT_TRAVEL: i32 = 7;
mod network;
mod notifications;
mod palette;
mod power;
mod preferences;
#[cfg(feature = "drm-backend")]
pub(crate) use preferences::startup_display;
mod quick;
mod sounds;
mod speech;
mod tray;
pub(crate) use network::Network;
pub(crate) use power::{Power, PowerMenu};
pub(crate) use quick::{Change as AudioChange, Quick};
pub(crate) use sounds::{Player, Sound};
pub(crate) use start::image as ui_image;

pub(crate) use desktop::Clock;
pub(crate) use desktop_actions::{
    launch as launch_desktop_action, launch_entry,
    launch_external as launch_external_desktop_action,
};
use desktop_files::DesktopFiles;
pub(crate) use dock_menu::{DockCommand, FrameAction};
use launcher::Launcher;
pub(crate) use palette::{icon, Icon};
use preferences::Store;

const HEIGHT: i32 = 44;
const LAUNCHER_GAP: i32 = 12;
const INSET: i32 = 10;
const BUTTON_HEIGHT: i32 = 38;
const APP_SLOT: i32 = 38;
const START_WIDTH: i32 = APP_SLOT + GAP;
const GAP: i32 = 6;
const CLOCK_WIDTH: i32 = 72;
const NETWORK_WIDTH: i32 = 52;
const QUICK_WIDTH: i32 = NETWORK_WIDTH + CLOCK_WIDTH;
const SHOW_DESKTOP_WIDTH: i32 = 10;
const PREVIEW_DELAY: Duration = Duration::from_millis(380);
const STATUS_WIDTH: i32 = QUICK_WIDTH + SHOW_DESKTOP_WIDTH;
const TRAY_WIDTH: i32 = GAP + QUICK_WIDTH;
const MENU_HEADER: i32 = 68;
const MENU_FOOTER: i32 = 56;
const ROW_HEIGHT: i32 = 106;
const COLUMNS: usize = 3;
const AMBER: [u8; 4] = [222, 185, 122, 255];
const PANEL: [u8; 4] = [16, 20, 23, 219];
const MENU: [u8; 4] = [28, 29, 31, 255];

pub(crate) const FONT: &str = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf";

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum App {
    Files,
    Terminal,
    Editor,
    Media,
    Browser,
    Settings,
    TaskManager,
    Software,
}

pub(crate) struct Browser {
    executable: &'static str,
    name: &'static str,
    desktop: &'static std::ffi::CStr,
    pub(crate) process: &'static str,
}

// Set only from the server we bound, never from a parent compositor.
pub(crate) static WAYLAND_SESSION: std::sync::OnceLock<()> = std::sync::OnceLock::new();
pub(crate) static WAYLAND_DISPLAY: std::sync::OnceLock<String> = std::sync::OnceLock::new();

pub(crate) static BROWSER: std::sync::LazyLock<Browser> = std::sync::LazyLock::new(|| {
    if Path::new("/usr/bin/brave-origin").is_file() {
        Browser {
            executable: "/usr/bin/brave-origin",
            name: "Brave Origin",
            desktop: c"brave-origin.desktop",
            process: "/opt/brave.com/brave-origin/brave",
        }
    } else if WAYLAND_DISPLAY.get().is_some() && Path::new("/usr/bin/brave-browser").is_file() {
        Browser {
            executable: "/usr/bin/brave-browser",
            name: "Brave",
            desktop: c"brave-browser.desktop",
            process: "/opt/brave.com/brave/brave",
        }
    } else {
        Browser {
            executable: "/usr/bin/firefox-esr",
            name: "Firefox ESR",
            desktop: c"firefox-esr.desktop",
            process: "/usr/lib/firefox-esr/firefox-esr",
        }
    }
});

fn configure_wayland_brave(command: &mut Command, nvidia_version: Option<&str>) {
    command.arg("--ozone-platform=wayland");
    // On 550.163.01, showing the download UI can fail GBM's PrimeHandleToFD
    // and kill Brave's GPU process. Keep WebGL and Canvas acceleration available.
    if nvidia_version.map(str::trim) == Some("550.163.01") {
        command.arg("--disable-gpu-compositing");
    }
}

impl Browser {
    fn command(&self, display: Option<&str>, runtime: &Path) -> Command {
        let mut command = Command::new(self.executable);
        command.env_remove(senin_display::DISPLAY_ENV);
        if let Some(display) = display {
            crate::session_child(&mut command);
            crate::wayland_client_env(&mut command, display);
            if WAYLAND_SESSION.get().is_some() {
                if self.executable == "/usr/bin/firefox-esr" {
                    command.env("MOZ_ENABLE_WAYLAND", "1");
                } else {
                    let version = std::fs::read_to_string("/sys/module/nvidia/version").ok();
                    configure_wayland_brave(&mut command, version.as_deref());
                }
                return command;
            }
            // Separate the preview from an already running host browser.
            let profile = runtime.join("senin-browser-preview");
            if self.executable == "/usr/bin/firefox-esr" {
                command
                    .env("MOZ_ENABLE_WAYLAND", "1")
                    .args(["--no-remote", "--profile"])
                    .arg(profile);
            } else {
                let mut flag = std::ffi::OsString::from("--user-data-dir=");
                flag.push(profile);
                command.arg(flag).args([
                    "--ozone-platform=wayland",
                    "--no-first-run",
                    "--no-default-browser-check",
                    "--disable-sync",
                ]);
            }
        } else if self.executable == "/usr/bin/brave-origin" {
            command.arg("--ozone-platform=x11");
        } else {
            command.env("MOZ_ENABLE_WAYLAND", "0");
        }
        command
    }
}

impl App {
    #[cfg(feature = "wayland-backend")]
    pub(crate) fn from_wayland_id(id: &str) -> Option<Self> {
        [
            "brave-browser",
            "brave-browser-stable",
            "brave-origin",
            "com.brave.browser",
            "firefox",
            "firefox-esr",
            "org.mozilla.firefox",
        ]
        .iter()
        .any(|known| id.eq_ignore_ascii_case(known))
        .then_some(Self::Browser)
    }

    const ALL: [Self; 8] = [
        Self::Files,
        Self::Terminal,
        Self::Editor,
        Self::Media,
        Self::Browser,
        Self::Settings,
        Self::TaskManager,
        Self::Software,
    ];

    fn desktop_id(self) -> &'static std::ffi::CStr {
        match self {
            Self::Files => c"senin-files.desktop",
            Self::Terminal => c"senin-terminal.desktop",
            Self::Editor => c"senin-editor.desktop",
            Self::Media => c"senin-media.desktop",
            Self::Browser => BROWSER.desktop,
            Self::Settings => c"senin-settings.desktop",
            Self::Software => c"senin-software.desktop",
            Self::TaskManager => c"senin-task-manager.desktop",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Files => "Files",
            Self::Terminal => "Terminal",
            Self::Editor => "Editor",
            Self::Media => "Media",
            Self::Browser => BROWSER.name,
            Self::Settings => "Settings",
            Self::Software => "App Center",
            Self::TaskManager => "Task Manager",
        }
    }

    fn executable(self) -> &'static str {
        match self {
            Self::Files => "senin-files",
            Self::Terminal => "senin-terminal",
            Self::Editor => "senin-editor",
            Self::Media => "senin-media",
            Self::Browser => BROWSER.executable,
            Self::Settings => "senin-settings",
            Self::Software => "senin-software",
            Self::TaskManager => "senin-task-manager",
        }
    }

    pub(crate) fn from_native_executable(executable: &std::ffi::OsStr) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|app| *app != Self::Browser && executable == app.executable())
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
        let mut command = if self == Self::Browser {
            let runtime = Path::new(socket).parent().unwrap_or_else(|| Path::new("."));
            if WAYLAND_DISPLAY.get().is_some() && WAYLAND_SESSION.get().is_none() {
                if let Err(error) = std::fs::create_dir_all(runtime.join("senin-browser-preview")) {
                    tracing::warn!(%error, "could not prepare browser preview profile");
                    return;
                }
            }
            BROWSER.command(WAYLAND_DISPLAY.get().map(String::as_str), runtime)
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
                let browser = self == Self::Browser;
                let launched = Instant::now();
                let pid = child.id();
                if browser {
                    crate::latency::report(format_args!("event=browser-launch pid={pid}"));
                }
                std::thread::spawn(move || {
                    if let Ok(status) = child.wait() {
                        notifications::failure::exited(self.name(), pid, status);
                        if browser {
                            if status.success() && WAYLAND_SESSION.get().is_some() {
                                notifications::browser_exit(
                                    BROWSER.name,
                                    status.success(),
                                    launched,
                                );
                            }
                            crate::latency::report(format_args!(
                                "event=browser-exit pid={pid} status={status}"
                            ));
                        }
                    }
                });
            }
            Err(error) => {
                notifications::failure::launch_failed(self.name(), &error);
                tracing::warn!(%error, executable, "could not launch application");
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Action {
    Magnify,
    Keyboard(usize),
    Type(Key, bool),
    ToggleApps,
    AllApps,
    StartPage(usize),
    PowerMenu,
    OpenPath(App, std::path::PathBuf),
    ToggleQuick,
    ShowDesktop,
    Clock,
    Tray(u64),
    Quick(quick::Change),
    App(App),
    DesktopUpdates,
    SoundSettings,
    NetworkSettings,
    External(std::path::PathBuf),
    DockApp(App),
    Window(TaskId),
    CloseWindow(TaskId),
    ToggleWindow(TaskId),
    CycleWindows { backwards: bool },
    CloseFocused,
    Power(Power),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TaskId {
    Native(WindowId),
    X11(u32),
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Task {
    pub tabs: std::sync::Arc<[(u64, String)]>,
    pub window: TaskId,
    pub preview: Option<std::sync::Arc<Preview>>,
    pub class: Option<String>,
    pub icon: Option<std::sync::Arc<[u8]>>,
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

#[derive(Clone, Copy)]
struct LabelStyle {
    size: f32,
    color: [u8; 4],
    centered: bool,
}

// An external launcher changes its action when a window opens, but its
// taskbar position should stay put. Extra windows get independent slots.
#[derive(Clone, PartialEq, Eq)]
enum DockKey {
    App(App),
    External(String),
    Window(TaskId),
}

struct DockButton {
    key: DockKey,
    action: Action,
    label: String,
}

struct DockDrag {
    action: Action,
    origin: Rectangle,
    start: Point<f64>,
    offset: Point,
    image: Option<Image>,
}

pub(crate) struct Panel<'a> {
    pub bounds: Rectangle,
    pub image: &'a Image,
    // Vertical distance from the resting position used to sample the glass backdrop.
    pub slide_y: i32,
    pub opacity: u8,
}

impl Panel<'_> {
    pub fn resting_bounds(&self) -> Rectangle {
        let mut resting = self.bounds;
        resting.loc.y -= self.slide_y;
        resting
    }
}

pub struct Shell {
    speech: speech::Reader,
    tray: tray::Tray,
    font: Font,
    wallpaper: Image,
    custom: Option<Image>,
    pub(crate) clock_options: crate::login::depth::Options,
    clock_updates: std::sync::mpsc::Receiver<crate::login::depth::Options>,
    backgrounds: std::sync::mpsc::Receiver<Option<Image>>,
    dock: Option<Image>,
    pub(crate) desktop_files: DesktopFiles,
    menu_fonts: Option<senin_ui::Fonts>,
    dock_menu: Option<dock_menu::DockMenu>,
    dock_drag: Option<DockDrag>,
    clock: Option<Clock>,
    desktop_clock: crate::login::depth::DesktopClock,
    clock_check: Instant,
    network: network::Network,
    network_updates: std::sync::mpsc::Receiver<network::Network>,
    menu: Option<Image>,
    size: Size<i32>,
    tasks: Vec<Task>,
    // Most-recently-used order for Alt+Tab. Task button order is intentionally
    // stable, so it cannot also describe the focus history.
    switcher_recent: Vec<TaskId>,
    starting: Vec<(Action, Instant)>,
    dock_order: Vec<DockKey>,
    task_buttons: Vec<DockButton>,
    keyboard: keyboard::Keyboard,
    hud: Option<hud::Hud>,
    center: notifications::Center,
    sounds: sounds::Player,
    launcher: Launcher,
    recent: start::Recent,
    installed: Vec<desktop_actions::Installed>,
    app_icons: app_icons::Cache,
    scan: Option<std::sync::mpsc::Receiver<Vec<desktop_actions::Installed>>>,
    browser_available: bool,
    browser_icon: Option<Vec<u8>>,
    preferences: Store,
    transparency: Slide,
    launcher_slide: Slide,
    preview_motion: motion::Popup,
    quick_motion: motion::Popup,
    calendar_motion: motion::Popup,
    banner_motion: motion::Popup,
    volume_motion: motion::Popup,
    session_motion: motion::Popup,
    tray_motion: Vec<motion::Popup>,
    context_motion: motion::Popup,
    dock_menu_motion: motion::Popup,
    power_image: Option<Image>,
    hover_slide: Slide,
    group_hover_since: Option<(Action, Instant)>,
    last_hover: Option<Action>,
    hover: Option<Action>,
    pressed: Option<Action>,
    captures_button: bool,
    locker: Option<locker::Locker>,
    pub(crate) direct_lock: bool,
    pub(crate) lock_requested: bool,
    pub(crate) suspend_after_lock: bool,
    quick: quick::Quick,
    media_keys: Option<quick::MediaKeys>,
    quick_image: Option<Image>,
    power: power::PowerMenu,
    pub history: history::History,
}

pub(crate) fn load_wallpaper(wallpaper: &Path) -> Result<Image, crate::Error> {
    let bytes = senin_files::wallpaper::read(wallpaper)?;
    let (dimensions, rgb) = senin_files::wallpaper::decode(&bytes)?;
    let mut image = wallpaper_pixels(dimensions, &rgb);
    image.depth = crate::login::depth::Photo::from_rgb(&bytes, dimensions, &rgb);
    Ok(image)
}

pub(crate) fn wallpaper_pixels(dimensions: (i32, i32), rgb: &[u8]) -> Image {
    let bgra: Vec<u8> = rgb
        .chunks_exact(3)
        .flat_map(|pixel| [pixel[2], pixel[1], pixel[0], 255])
        .collect();
    Image::new(dimensions.into(), bgra)
}

impl Shell {
    pub fn new(wallpaper: &Path, session: bool) -> Result<Self, crate::Error> {
        // Prepare the shared menu fonts alongside the wallpaper. A cold font
        // load on the first shortcut can delay mapping the popup past a click.
        let menu_fonts = session.then(|| std::thread::spawn(|| senin_ui::Fonts::load().ok()));
        let font = Font::from_bytes(std::fs::read(FONT)?, FontSettings::default())?;
        let wallpaper = load_wallpaper(wallpaper)?;
        let (sender, backgrounds) = std::sync::mpsc::sync_channel(1);
        use crate::login::depth::Options;
        let clock_options = Options::load();
        let (send_clock, clock_updates) = std::sync::mpsc::channel();
        let mut custom = None;
        if let Some(path) = senin_files::wallpaper::location()
            .filter(|_| std::env::var_os("SENIN_SAFE_MODE").is_none())
        {
            use std::os::unix::fs::MetadataExt;
            let stamp = |path: &Path| {
                path.metadata()
                    .ok()
                    .map(|m| (m.ino(), m.mtime(), m.mtime_nsec()))
            };
            let mut previous = stamp(&path);
            let config = Options::path().unwrap();
            let mut last = stamp(&config);
            if previous.is_some() {
                custom = load_wallpaper(&path).ok();
            }
            if session && WAYLAND_SESSION.get().is_some() {
                std::thread::spawn(|| {
                    let _ = senin_files::wallpaper::login::sync();
                });
            }
            std::thread::spawn(move || loop {
                let updated = stamp(&config);
                if updated != last {
                    last = updated;
                    if send_clock.send(Options::load()).is_err() {
                        break;
                    }
                }
                let current = stamp(&path);
                if current != previous {
                    previous = current;
                    let image = current.and_then(|_| load_wallpaper(&path).ok());
                    if sender.send(image).is_err() {
                        break;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(350));
            });
        }
        let browser_available = (WAYLAND_DISPLAY.get().is_some()
            || std::env::var_os("SENIN_X11_APPS").is_some())
            && Path::new(BROWSER.executable).is_file();
        let preferences = Store::open(session && WAYLAND_SESSION.get().is_some());
        let mut desktop_files = DesktopFiles::open();
        desktop_files.set_visible(
            preferences
                .settings()
                .get(senin_display::Setting::HideDesktopItems)
                == 0,
        );
        let mut shell = Self {
            speech: Default::default(),
            tray: tray::Tray::new(session),
            font,
            wallpaper,
            clock_options,
            clock_updates,
            backgrounds,
            custom,
            dock: None,
            desktop_files,
            menu_fonts: menu_fonts.and_then(|worker| worker.join().ok().flatten()),
            dock_menu: None,
            dock_drag: None,
            clock: Clock::now(),
            desktop_clock: Default::default(),
            clock_check: Instant::now(),
            network: network::link(),
            network_updates: network::watch(session),
            menu: None,
            size: (0, 0).into(),
            tasks: Vec::new(),
            switcher_recent: Vec::new(),
            starting: Vec::new(),
            dock_order: preferences.current.dock_order(),
            task_buttons: Vec::new(),
            keyboard: Default::default(),
            hud: None,
            center: notifications::Center::new(session),
            sounds: sounds::Player::new(),
            launcher: Launcher::new(),
            recent: Default::default(),
            installed: Vec::new(),
            app_icons: Default::default(),
            scan: None,
            browser_available,
            browser_icon: browser_available
                .then(|| {
                    assets::desktop_icon(
                        BROWSER
                            .desktop
                            .to_str()
                            .unwrap()
                            .trim_end_matches(".desktop"),
                    )
                })
                .flatten(),
            preferences,
            transparency: Slide::default(),
            launcher_slide: Slide::default(),
            preview_motion: Default::default(),
            quick_motion: Default::default(),
            calendar_motion: Default::default(),
            banner_motion: Default::default(),
            volume_motion: Default::default(),
            session_motion: Default::default(),
            tray_motion: Vec::new(),
            context_motion: Default::default(),
            dock_menu_motion: Default::default(),
            power_image: None,
            hover_slide: Default::default(),
            group_hover_since: None,
            last_hover: None,
            hover: None,
            pressed: None,
            captures_button: false,
            locker: None,
            direct_lock: false,
            lock_requested: false,
            suspend_after_lock: false,
            quick: quick::Quick::new(session),
            media_keys: session.then(quick::MediaKeys::start),
            quick_image: None,
            power: power::PowerMenu::new(session),
            history: history::History::load(),
        };
        shell.retarget_transparency(true);
        shell.update_task_buttons();
        shell.refresh_apps();
        Ok(shell)
    }

    fn invalidate(&mut self) {
        self.power_image = None;
        self.keyboard.image = None;
        self.center.image = None;
        self.quick_image = None;
        self.dock = None;
        self.menu = None;
        self.history.image = None;
    }

    fn running(&self, action: &Action) -> bool {
        self.tasks.iter().any(|task| match action {
            Action::DockApp(app) => task.app == Some(*app),
            Action::External(path) => self
                .installed_for(task)
                .is_some_and(|app| app.path == *path),
            _ => false,
        })
    }

    pub fn mark_starting(&mut self, action: &Action) {
        let button = match action {
            Action::App(App::Browser) => Action::DockApp(App::Browser),
            Action::External(_) => action.clone(),
            _ => return,
        };
        if !self.running(&button) && !self.starting.iter().any(|(a, _)| *a == button) {
            self.starting.push((button, Instant::now()));
            self.update_task_buttons();
            self.dock = None;
        }
    }

    pub fn update_tasks(
        &mut self,
        tasks: Vec<Task>,
        windows: &[crate::windows::Window],
        output: Size,
    ) {
        let task_ids: Vec<_> = tasks.iter().map(|task| task.window).collect();
        self.switcher_recent
            .retain(|id| task_ids.iter().any(|task_id| task_id == id));
        for id in &task_ids {
            if !self.switcher_recent.contains(id) {
                self.switcher_recent.push(*id);
            }
        }
        if let Some(active) = tasks
            .iter()
            .find(|task| task.active)
            .map(|task| task.window)
        {
            if let Some(index) = self.switcher_recent.iter().position(|id| *id == active) {
                self.switcher_recent.remove(index);
            }
            self.switcher_recent.insert(0, active);
        }
        // Preserve the order of task buttons as windows move through the stacking order.
        let mut tasks = tasks;
        tasks.sort_by_key(|task| {
            self.tasks
                .iter()
                .position(|old| task.window == old.window)
                .unwrap_or(usize::MAX)
        });
        if self.tasks != tasks {
            if self
                .tasks
                .iter()
                .any(|old| !tasks.iter().any(|task| task.window == old.window))
            {
                self.close_dock_menu();
                if self
                    .selection()
                    .is_some_and(|id| !tasks.iter().any(|task| task.window == id))
                {
                    self.take_selection();
                }
            }
            self.tasks = tasks;
            self.update_icons();
            self.refresh_task_previews(output, windows);
            let mut starting = std::mem::take(&mut self.starting);
            starting.retain(|(action, _)| !self.running(action));
            self.starting = starting;
            self.update_task_buttons();
            self.invalidate();
        }
    }

    pub(crate) fn refresh_task_previews(
        &mut self,
        output: Size,
        windows: &[crate::windows::Window],
    ) {
        self.refresh_group_preview(output, windows);
        if let Some(selected) = self.selection() {
            self.show_switcher(selected, output, windows);
        }
    }

    pub fn next_window(&self, focused: Option<TaskId>, backwards: bool) -> Option<TaskId> {
        let order: Vec<_> = self
            .switcher_recent
            .iter()
            .copied()
            .filter(|id| self.tasks.iter().any(|task| task.window == *id))
            .collect();
        let order = if order.is_empty() {
            self.tasks.iter().map(|task| task.window).collect()
        } else {
            order
        };
        let count = order.len();
        if count == 0 {
            return None;
        }
        let current = focused.and_then(|window| order.iter().position(|id| *id == window));
        let next = match (current, backwards) {
            (Some(index), true) => (index + count - 1) % count,
            (Some(index), false) => (index + 1) % count,
            (None, true) => count - 1,
            (None, false) => 0,
        };
        Some(order[next])
    }

    pub fn work_area(size: Size<i32>) -> Rectangle {
        let bottom = if Self::shell_fits(size) { HEIGHT } else { 0 };
        Rectangle::new(Point::default(), (size.w, (size.h - bottom).max(1)).into())
    }

    fn shell_fits(size: Size) -> bool {
        size.w >= 300 && size.h >= 2 * HEIGHT
    }

    fn installed_for(&self, task: &Task) -> Option<&desktop_actions::Installed> {
        let class = task.class.as_deref()?;
        self.installed
            .iter()
            .find(|app| {
                app.class
                    .as_ref()
                    .is_some_and(|name| name.eq_ignore_ascii_case(class))
            })
            .or_else(|| {
                self.installed
                    .iter()
                    .find(|app| app.id.eq_ignore_ascii_case(class))
            })
    }

    fn external_item_exists(&self, items: &[DockButton], app: &desktop_actions::Installed) -> bool {
        items.iter().any(|item| match &item.action {
            Action::External(path) => self
                .installed
                .iter()
                .find(|candidate| &candidate.path == path)
                .is_some_and(|candidate| {
                    candidate.path == app.path
                        || candidate
                            .class
                            .as_ref()
                            .zip(app.class.as_ref())
                            .is_some_and(|(left, right)| left.eq_ignore_ascii_case(right))
                }),
            _ => false,
        })
    }

    // Taskbar order is stable across focus changes. Select the most recently
    // focused member of a group, including a window we just minimized.
    fn recent_task(&self, matches: impl Fn(&Task) -> bool) -> Option<TaskId> {
        self.switcher_recent.iter().copied().find(|id| {
            self.tasks
                .iter()
                .any(|task| task.window == *id && matches(task))
        })
    }

    pub(crate) fn external_window(&self, path: &Path) -> Option<TaskId> {
        self.recent_task(|task| self.installed_for(task).is_some_and(|app| app.path == path))
    }

    fn grouped_tasks(&self, action: &Action) -> Vec<Task> {
        match action {
            Action::DockApp(app) | Action::App(app) => self
                .tasks
                .iter()
                .filter(|task| task.app == Some(*app))
                .cloned()
                .collect(),
            Action::External(path) => self
                .tasks
                .iter()
                .filter(|task| {
                    self.installed_for(task)
                        .is_some_and(|app| &app.path == path)
                })
                .cloned()
                .collect(),
            Action::ToggleWindow(id) => self
                .tasks
                .iter()
                .filter(|t| t.window == *id)
                .cloned()
                .collect(),
            _ => Vec::new(),
        }
    }

    fn dock_buttons(&self, size: Size) -> &[DockButton] {
        let available = size.w - self.tray.width(size) - TRAY_WIDTH - START_WIDTH - 4 * INSET;
        let capacity = ((available + GAP) / (APP_SLOT + GAP)).max(0) as usize;
        &self.task_buttons[..self.task_buttons.len().min(capacity)]
    }

    fn update_task_buttons(&mut self) {
        let mut items = Vec::new();
        for app in App::ALL {
            let action = Action::DockApp(app);
            if (app != App::Browser || self.browser_available)
                && (self.preferences.current.pinned(app)
                    || self.starting.iter().any(|(a, _)| *a == action)
                    || self.running(&action))
            {
                items.push(DockButton {
                    key: DockKey::App(app),
                    action,
                    label: app.name().into(),
                });
            }
        }
        for task in self.tasks.iter().filter(|task| task.app.is_none()) {
            let (key, action, label) = if let Some(app) = self.installed_for(task) {
                let key = DockKey::External(app.id.clone());
                // One taskbar button represents all windows from this desktop
                // entry. The popup below exposes each individual window.
                if self.external_item_exists(&items, app) {
                    continue;
                }
                (key, Action::External(app.path.clone()), app.name.clone())
            } else {
                (
                    DockKey::Window(task.window),
                    Action::ToggleWindow(task.window),
                    task.title.clone(),
                )
            };
            items.push(DockButton { key, action, label });
        }
        let pinned = &self.preferences.current.external_pins;
        for app in &self.installed {
            if pinned.contains(&app.id)
                || self
                    .starting
                    .iter()
                    .any(|(a, _)| matches!(a, Action::External(p) if *p == app.path))
            {
                let key = DockKey::External(app.id.clone());
                if !self.external_item_exists(&items, app) {
                    items.push(DockButton {
                        key,
                        action: Action::External(app.path.clone()),
                        label: app.name.clone(),
                    });
                }
            }
        }
        // Keep hidden app slots, discard closed windows, and append new tasks.
        self.dock_order.retain(|key| {
            matches!(key, DockKey::App(_))
                || matches!(key, DockKey::External(id) if pinned.contains(id))
                || items.iter().any(|item| item.key == *key)
        });
        for item in &items {
            if !self.dock_order.contains(&item.key) {
                self.dock_order.push(item.key.clone());
            }
        }
        items.sort_by_cached_key(|item| self.dock_order.iter().position(|key| *key == item.key));
        self.task_buttons = items;
    }

    fn move_dock_button(&mut self, source: &Action, target: &Action) {
        let position = |action: &Action| {
            let item = self
                .task_buttons
                .iter()
                .find(|item| item.action == *action)?;
            self.dock_order.iter().position(|key| *key == item.key)
        };
        let (Some(from), Some(to)) = (position(source), position(target)) else {
            return;
        };
        if from == to {
            return;
        }
        let key = self.dock_order.remove(from);
        self.dock_order.insert(to, key);
        self.update_task_buttons();
        if self.preferences.current.set_dock_order(&self.dock_order) {
            self.preferences.enqueue_save();
        }
    }

    pub fn dock_bounds(&self, size: Size<i32>) -> Option<Rectangle<i32>> {
        Self::shell_fits(size)
            .then(|| Rectangle::new((0, size.h - HEIGHT).into(), (size.w, HEIGHT).into()))
    }

    fn taskbar_start(&self, size: Size) -> i32 {
        let buttons = 1 + self.dock_buttons(size).len();
        let width = buttons as i32 * (APP_SLOT + GAP) - GAP;
        let right = size.w - STATUS_WIDTH - self.tray.width(size) - GAP;
        ((size.w - width) / 2).min(right - width).max(INSET)
    }

    fn artwork(&self, action: &Action) -> Option<&[u8]> {
        match action {
            Action::External(path) => {
                let app = self.installed.iter().find(|app| &app.path == path)?;
                app.icon
                    .as_deref()
                    .or_else(|| {
                        self.tasks
                            .iter()
                            .find(|task| self.installed_for(task).is_some_and(|a| a.path == *path))
                            .and_then(|task| self.task_artwork(task))
                    })
                    .or_else(|| self.app_icons.get(&app.id))
            }
            Action::ToggleWindow(id) | Action::Window(id) => self
                .tasks
                .iter()
                .find(|task| task.window == *id)
                .and_then(|task| self.task_artwork(task)),
            _ => assets::tile(action, self.browser_icon.as_deref()),
        }
    }

    fn dock_button_bounds(start: i32, index: usize) -> Rectangle {
        let x = start + START_WIDTH + index as i32 * (APP_SLOT + GAP);
        Rectangle::new(
            (x, (HEIGHT - BUTTON_HEIGHT) / 2).into(),
            (APP_SLOT, BUTTON_HEIGHT).into(),
        )
    }

    fn dock_controls(&self, size: Size) -> Vec<Control> {
        let start = self.taskbar_start(size);
        let top = (HEIGHT - BUTTON_HEIGHT) / 2;
        let mut controls: Vec<_> = self
            .dock_buttons(size)
            .iter()
            .enumerate()
            .map(|(index, item)| Control {
                action: item.action.clone(),
                bounds: Self::dock_button_bounds(start, index),
                label: item.label.clone(),
                active: matches!(item.action, Action::ToggleWindow(_))
                    || self.running(&item.action),
            })
            .collect();
        controls.push(Control {
            action: Action::ToggleApps,
            bounds: Rectangle::new((start, top).into(), (APP_SLOT, BUTTON_HEIGHT).into()),
            label: "Senin".into(),
            active: self.launcher.open,
        });
        self.tray_controls(size, &mut controls);
        controls.push(Control {
            action: Action::ShowDesktop,
            bounds: Rectangle::new(
                (size.w - SHOW_DESKTOP_WIDTH, 2).into(),
                (SHOW_DESKTOP_WIDTH, HEIGHT - 4).into(),
            ),
            label: "Show desktop".into(),
            active: false,
        });
        controls
    }

    fn results(&self) -> Vec<(Action, String)> {
        let query = self.launcher.query.trim().to_lowercase();
        if self.start_home(self.size) {
            return self.home_results();
        }
        let mut results = Vec::new();
        if !query.is_empty() {
            results.extend(self.recent.matches(&query));
            if let Some(home) = std::env::var_os("HOME") {
                let home = std::path::PathBuf::from(home);
                for name in [
                    "Home",
                    "Desktop",
                    "Documents",
                    "Downloads",
                    "Music",
                    "Pictures",
                    "Videos",
                ] {
                    if name.to_lowercase().contains(&query) {
                        let p = if name == "Home" {
                            home.clone()
                        } else {
                            home.join(name)
                        };
                        results.push((Action::OpenPath(App::Files, p), name.into()));
                    }
                }
            }
        }
        for app in App::ALL {
            if app == App::Browser && !self.browser_available {
                continue;
            }
            if app == App::Settings
                && query.len() >= 2
                && [
                    "updates",
                    "system updates",
                    "desktop updates",
                    "operating system",
                    "drivers",
                    "firmware",
                ]
                .iter()
                .any(|keyword| keyword.starts_with(&query))
            {
                results.push((Action::DesktopUpdates, "Updates".into()));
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
                    "accent color",
                    "text size",
                    "transparency",
                    "reduce motion",
                    "spacing",
                ]
                .iter()
                .any(|keyword| keyword.contains(&query));
            if app.name().to_lowercase().contains(&query)
                || app.executable().contains(&query)
                || (app == App::Software
                    && ["install", "store", "packages"]
                        .iter()
                        .any(|keyword| keyword.contains(&query)))
                || (app == App::TaskManager
                    && [
                        "taskmanager",
                        "processes",
                        "performance",
                        "cpu",
                        "gpu",
                        "ram",
                    ]
                    .iter()
                    .any(|keyword| keyword.contains(&query)))
                || settings_match
            {
                results.push((Action::App(app), app.name().into()));
            }
        }
        results.extend(
            self.installed
                .iter()
                .filter(|app| app.search.contains(&query))
                .map(|app| (Action::External(app.path.clone()), app.name.clone())),
        );
        results
    }

    pub fn is_native_entry(&self, path: &Path) -> bool {
        self.installed
            .iter()
            .any(|app| app.native && app.path == path)
    }

    fn refresh_apps(&mut self) {
        if self.scan.is_some() {
            return;
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        self.scan = Some(receiver);
        std::thread::spawn(move || {
            let _ = sender.send(desktop_actions::installed());
        });
    }

    pub fn poll_apps(&mut self) -> bool {
        let icons_changed = self.app_icons.poll();
        if icons_changed {
            self.invalidate();
        }
        let Some(scan) = &self.scan else {
            return icons_changed;
        };
        match scan.try_recv() {
            Ok(apps) => {
                self.installed = apps;
                self.app_icons.reset();
                self.update_icons();
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return icons_changed,
            Err(_) => tracing::warn!("application scan failed"),
        }
        self.scan = None;
        self.update_task_buttons();
        self.invalidate();
        if self.launcher.open {
            self.launcher
                .fit(self.results().len(), Self::visible_rows(self.size));
        }
        true
    }

    pub fn panel_needs_keys(&self) -> bool {
        self.launcher.open
            || self.quick.open
            || self.dock_menu_open()
            || self.desktop_files.has_menu()
    }

    fn visible_rows(size: Size<i32>) -> usize {
        ((size.h - HEIGHT - MENU_HEADER - MENU_FOOTER - 4 * INSET) / ROW_HEIGHT).clamp(0, 4)
            as usize
            * COLUMNS
    }

    fn menu_bounds(&self, size: Size<i32>) -> Option<Rectangle<i32>> {
        let taskbar = self.dock_bounds(size)?;
        let rows = Self::visible_rows(size);
        if rows == 0 {
            return None;
        }
        if self.start_panel(size) {
            return Some(Rectangle::new(
                ((size.w - 548) / 2, taskbar.loc.y - 435 - LAUNCHER_GAP).into(),
                (548, 435).into(),
            ));
        }
        let height = MENU_HEADER
            + self.results().len().clamp(1, rows).div_ceil(COLUMNS) as i32 * ROW_HEIGHT
            + MENU_FOOTER;
        let width = (size.w - 2 * INSET).min(570);
        Some(Rectangle::new(
            ((size.w - width) / 2, taskbar.loc.y - height - LAUNCHER_GAP).into(),
            (width, height).into(),
        ))
    }

    fn panel_bounds(&self, size: Size) -> Option<Rectangle> {
        let bounds = self.menu_bounds(size)?;
        let travel = bounds.size.h + LAUNCHER_GAP;
        Some(Rectangle::new(
            bounds.loc + (0, self.launcher_slide.edge_offset(travel)).into(),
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

    fn popups_moving(&self) -> bool {
        self.preview_motion.active(self.group_open())
            || self.quick_motion.active(self.quick.open)
            || self
                .calendar_motion
                .active(self.center.open && self.center.bounds(self.size).is_some())
            || self
                .banner_motion
                .active(!self.center.open && self.center.bounds(self.size).is_some())
            || self
                .volume_motion
                .active(self.hud.as_ref().is_some_and(|h| h.volume))
            || self.session_motion.active(self.power_popup_open())
            || self
                .context_motion
                .active(self.desktop_files.has_menu() || self.pointer_menu_open())
            || self.tray_levels() > self.tray_motion.len()
            || self
                .tray_motion
                .iter()
                .enumerate()
                .any(|(i, m)| m.active(i < self.tray_levels()))
            || self.dock_menu_motion.active(
                self.dock_menu.is_some() && !self.pointer_menu_open() && self.tray_levels() == 0,
            )
    }

    pub fn motion_active(&self) -> bool {
        self.transparency.active()
            || self.launcher_slide.active()
            || self.desktop_clock.moving()
            || self.popups_moving()
            || self.hover_slide.active()
            || self
                .group_hover_since
                .as_ref()
                .is_some_and(|(_, deadline)| Instant::now() >= *deadline)
            || self.history.moving()
    }

    pub fn advance_group_preview(&mut self, now: Instant, windows: &[Window]) -> bool {
        let Some((action, deadline)) = self.group_hover_since.as_ref() else {
            return false;
        };
        if now < *deadline {
            return false;
        }
        if self.hover.as_ref() != Some(action) || self.hud.is_some() {
            self.group_hover_since = None;
            return false;
        }
        let group = self.grouped_tasks(action);
        if group.is_empty() {
            self.group_hover_since = None;
            return false;
        }
        self.group_hover_since = None;
        self.show_group_preview(&group, self.size, windows);
        true
    }

    pub fn advance_panel(&mut self, now: Instant, immediate: bool) -> Option<Rectangle> {
        let instant = immediate || self.reduce_motion();
        let other =
            self.desktop_clock.moving() || self.popups_moving() || self.transparency.active();
        self.desktop_clock.advance(now, instant);
        self.transparency.advance_fade(now, self.reduce_motion());
        let history_damage = self.history.advance(now, instant);
        self.preview_motion
            .advance_preview(self.group_open(), now, instant);
        self.quick_motion
            .advance_taskbar(self.quick.open, now, instant);
        let visible = self.center.bounds(self.size).is_some();
        self.calendar_motion
            .advance_taskbar(visible && self.center.open, now, instant);
        self.banner_motion
            .advance_banner(visible && !self.center.open, now, instant);
        self.volume_motion.advance_banner(
            self.hud.as_ref().is_some_and(|h| h.volume),
            now,
            instant,
        );
        self.session_motion
            .advance(self.power_popup_open(), now, instant);
        self.context_motion.advance(
            self.desktop_files.has_menu() || self.pointer_menu_open(),
            now,
            instant,
        );
        let levels = self.tray_levels();
        self.tray_motion
            .resize_with(levels.max(self.tray_motion.len()), Default::default);
        for (i, popup) in self.tray_motion.iter_mut().enumerate() {
            popup.advance_taskbar(i < levels, now, instant);
        }
        while self.tray_motion.len() > levels
            && self.tray_motion.last().is_some_and(|p| !p.active(false))
        {
            self.tray_motion.pop();
        }
        self.dock_menu_motion.advance_taskbar(
            self.dock_menu.is_some() && !self.pointer_menu_open() && levels == 0,
            now,
            instant,
        );
        let fade = self.hover_slide.active();
        if fade {
            self.hover_slide.advance(now, instant);
            self.dock = None;
            if !self.hover_slide.active() {
                self.last_hover = None;
            }
        }
        let old = self.visible_launcher(self.size);
        self.launcher_slide.advance_fade(now, instant);
        let new = self.visible_launcher(self.size);
        if other {
            return Some(Rectangle::from_size(self.size));
        }
        let damage = match (old, new) {
            (Some(old), Some(new)) => Some(old.union(new)),
            _ => old.or(new),
        }
        .map(crate::windows::panel_shadow_area);
        let damage = match (damage, history_damage) {
            (Some(a), Some(b)) => Some(a.union(b)),
            _ => damage.or(history_damage),
        };
        if fade {
            if let Some(bar) = self.dock_bounds(self.size) {
                return Some(damage.map_or(bar, |r| r.union(bar)));
            }
        }
        damage
    }

    pub fn enable_lock(&mut self, wallpaper: &Path) {
        match locker::Locker::start(self, wallpaper) {
            Ok(locker) => {
                self.locker = Some(locker);
            }
            Err(error) => tracing::warn!(%error,"screen locking is unavailable"),
        }
    }

    pub fn lock(&mut self) {
        if self.direct_lock {
            self.close_panels();
            self.lock_requested = true;
            return;
        }
        if let Some(locker) = &self.locker {
            if let Err(error) = locker.lock_now() {
                tracing::warn!(%error, "could not lock the screen");
            }
        }
    }

    fn poll_lock(&mut self) -> bool {
        let Some(locker) = &mut self.locker else {
            return false;
        };
        if !locker.active() {
            self.locker = None;

            self.desktop_files
                .notify_warning("Screen locking is unavailable".into());
            self.invalidate();
            return true;
        }
        let current = &self.preferences.current;
        match locker.poll(current.lock_minutes, current.sleep_minutes) {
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
                    .notify_error("Could not update screen lock".into());
                true
            }
        }
    }

    pub(crate) fn poll_network(&mut self) -> Network {
        while let Ok(network) = self.network_updates.try_recv() {
            self.network = network;
        }
        self.network
    }

    pub fn poll_preferences(&mut self) -> bool {
        let lock_changed = self.poll_lock();
        let (power_changed, error) = self.power.poll();
        if power_changed {
            self.invalidate();
        }
        if let Some(message) = error {
            self.desktop_files.notify_error(message);
        }
        let mut changed = self.desktop_files.poll() || power_changed || lock_changed;
        if let Some(sound) = self.desktop_files.take_notice_sound() {
            self.sounds.play(sound);
        }
        if self.recent.poll() {
            self.menu = None;
            changed = true;
        }
        changed |= self.expire_hud();
        let (center_changed, sound) = self.center.poll(self.preferences.current.quiet);
        changed |= center_changed;
        if let Some(sound) = sound {
            self.sounds.play(sound);
        }
        if self.tray.poll() {
            self.invalidate();
            changed = true;
        }
        changed |= self.poll_tray_menu();
        if self.quick.poll() {
            self.invalidate();
            changed = true;
        }
        let now = Instant::now();
        changed |= self.poll_media_keys();
        // Some launchers hand off to another process or never create a window.
        let pending = self.starting.len();
        self.starting
            .retain(|(_, since)| now.duration_since(*since).as_secs() < 30);
        if self.starting.len() != pending {
            self.update_task_buttons();
            self.dock = None;
            changed = true;
        }
        let previous = self.network;
        if self.poll_network() != previous {
            self.quick_image = None;
            self.dock = None;
            changed = true;
        }
        if now >= self.clock_check {
            self.clock_check = now + std::time::Duration::from_secs(2);
            if self.quick.refresh_battery() {
                self.quick_image = None;
                changed = true;
            }
            let clock = Clock::now();
            if self.clock != clock {
                self.clock = clock;
                self.center.image = None;
                self.menu = None;
                self.quick_image = None;
                self.dock = None;
                changed = true;
            }
        }
        self.preferences.poll();
        changed
    }

    fn retarget_transparency(&mut self, immediate: bool) {
        let p = &self.preferences.current;
        self.transparency.set_visible(
            p.liquid_glass && !p.high_contrast,
            Instant::now(),
            immediate || p.reduce_motion || p.high_contrast,
        );
    }

    pub fn glass_style(&self) -> Option<crate::render::Glass> {
        let p = &self.preferences.current;
        let amount = self.transparency.opacity();
        (amount > 0 && !p.high_contrast).then_some(crate::render::Glass {
            amount,
            light: p.light_theme,
        })
    }

    pub fn shadows(&self) -> bool {
        false
    }
    pub fn reduce_motion(&self) -> bool {
        self.preferences.current.reduce_motion
    }

    pub fn saved_display(&self) -> Option<(u16, u16, u16, u8)> {
        self.preferences.current.display
    }

    pub fn save_display(&mut self, size: (u16, u16), rate: u16, scale: u8) {
        self.preferences.current.display = Some((size.0, size.1, rate, scale));
        self.preferences.enqueue_save();
    }

    pub fn saved_input(&self) -> senin_display::InputSettings {
        self.preferences.current.input
    }
    pub fn save_input(&mut self, setting: senin_display::Setting, value: u8) {
        self.preferences.current.input.set(setting, value);
        self.preferences.enqueue_save();
    }

    pub fn settings(&self) -> senin_display::Settings {
        let mut settings = self.preferences.settings();
        if self.locker.is_none() && !self.direct_lock {
            settings.idle = None;
        }
        settings
    }

    pub fn change_setting(&mut self, setting: senin_display::Setting, value: u8) {
        if setting.idle_index().is_some() && self.locker.is_none() && !self.direct_lock {
            return;
        }
        if setting == senin_display::Setting::ScreenReader && value != 0 && !speech::available() {
            self.desktop_files
                .notify_warning("Install espeak-ng to use Screen Reader".into());
            return;
        }
        if self.preferences.change_setting(setting, value) {
            use senin_display::Setting;
            if matches!(
                setting,
                Setting::OpaquePanels | Setting::HighContrast | Setting::ReducedMotion
            ) {
                self.retarget_transparency(setting != Setting::OpaquePanels);
            }
            if setting == senin_display::Setting::HideDesktopItems {
                self.desktop_files.set_visible(value == 0);
            }
            self.quick_image = None;
            self.retarget_panel();
        }
    }

    fn menu_controls(&self, size: Size<i32>, panel: Size) -> Vec<Control> {
        if self.start_panel(size) {
            return self.home_controls(panel);
        }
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

    #[cfg(feature = "drm-backend")]
    pub(crate) fn idle_minutes(&self) -> (u8, u8) {
        let prefs = &self.preferences.current;
        (prefs.lock_minutes, prefs.sleep_minutes)
    }

    #[cfg(feature = "drm-backend")]
    pub(crate) fn suspend_locked(&mut self) {
        self.power.run(Power::Suspend, self.sounds.clone());
    }

    pub fn request_power(&mut self, action: Power) {
        if self.direct_lock && action == Power::Suspend {
            self.suspend_after_lock = true;
            self.lock();
            return;
        }
        self.power.run(action, self.sounds.clone());
    }

    pub(crate) fn play_sound(&self, sound: Sound) {
        self.sounds.play(sound);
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
                        Power::Suspend if self.locker.is_none() && !self.direct_lock => {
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
            self.history.bounds(size),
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
            self.history.bounds(size),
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

    #[cfg(feature = "drm-backend")]
    pub fn panel_cursor(&mut self, size: Size, point: Point<f64>) -> &'static str {
        if self
            .panel_input(size, point)
            .is_some_and(|(field, x, y)| field.contains(x, y))
        {
            "text"
        } else if self.action_at(size, point).is_some() {
            "pointer"
        } else {
            "default"
        }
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
            .filter(|bounds| {
                bounds.to_f64().contains(point) && Self::work_area(size).to_f64().contains(point)
            })
        {
            if let Some(popup) = self.power_popup_bounds() {
                return if popup.to_f64().contains(point) {
                    self.power_at(popup, point)
                } else {
                    Some(Action::PowerMenu)
                };
            }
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
        if point.x >= f64::from(dock.loc.x + dock.size.w - SHOW_DESKTOP_WIDTH) {
            return Some(Action::ShowDesktop);
        }
        if point.x >= f64::from(dock.loc.x + dock.size.w - SHOW_DESKTOP_WIDTH - CLOCK_WIDTH) {
            return Some(Action::Clock);
        }
        if point.x >= f64::from(dock.loc.x + dock.size.w - SHOW_DESKTOP_WIDTH - QUICK_WIDTH) {
            return Some(Action::ToggleQuick);
        }
        self.dock_controls(size)
            .into_iter()
            .find(|item| item.bounds.to_f64().contains(point - dock.loc.to_f64()))
            .map(|item| item.action)
    }

    pub fn motion(&mut self, size: Size<i32>, point: Point<f64>) -> bool {
        if let Some((field, x, _)) = self.panel_input(size, point) {
            if field.drag(x) {
                self.invalidate();
                return true;
            }
        }
        if self.dragging_volume() {
            self.drag_volume(size, point.x);
            return true;
        }
        if let Some(mut drag) = self.dock_drag.take() {
            let delta = point - drag.start;
            if drag.image.is_none() && delta.x.abs().max(delta.y.abs()) < 6.0 {
                self.dock_drag = Some(drag);
                return false;
            }
            if drag.image.is_none() {
                let artwork = self.artwork(&drag.action);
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
            self.dock_drag = Some(drag);
            return true;
        }
        if self.quick.keyboard {
            self.quick.keyboard = false;
            self.quick_image = None;
        }
        let mut notice_changed = self.center.hover(size, point);
        notice_changed |= self.highlight_preview(size, point);
        let hover = self.action_at(size, point);
        if Shell::hud_panel(&self.hud, size)
            .is_some_and(|panel| panel.bounds.to_f64().contains(point))
        {
            return notice_changed;
        }
        if self.group_open() {
            if self.hover == hover && hover.is_some() || self.preview_bridge(size, point) {
                return notice_changed;
            }
            self.dismiss_preview();
            self.invalidate();
        }
        if self.launcher.navigating && hover.is_some() {
            self.launcher.navigating = false;
            self.menu = None;
        } else if self.hover == hover {
            return notice_changed;
        }
        if matches!(
            hover,
            Some(
                Action::ToggleQuick
                    | Action::ShowDesktop
                    | Action::Clock
                    | Action::ToggleApps
                    | Action::DockApp(_)
                    | Action::ToggleWindow(_)
                    | Action::Tray(_)
            )
        ) || matches!(
            self.hover,
            Some(
                Action::ToggleQuick
                    | Action::ShowDesktop
                    | Action::Clock
                    | Action::ToggleApps
                    | Action::DockApp(_)
                    | Action::ToggleWindow(_)
                    | Action::Tray(_)
            )
        ) {
            self.last_hover = self.hover.take();
            self.hover_slide = Slide::default();
            self.hover_slide
                .set_visible(true, Instant::now(), self.reduce_motion());
        }
        self.hover = hover.clone();
        self.group_hover_since = hover
            .filter(|action| self.dock_buttons(size).iter().any(|b| b.action == *action))
            .and_then(|action| {
                (!self.grouped_tasks(&action).is_empty())
                    .then(|| (action, Instant::now() + PREVIEW_DELAY))
            });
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
        self.dismiss_preview();
        self.center.close();
        self.quick.close();
        self.launcher.open = false;
        self.launcher.power_menu = false;
        self.history.open = false;
        self.power.reset();
        self.retarget_panel();
    }

    pub(crate) fn close_app_panels(&mut self) {
        self.close_panels();
    }

    pub fn toggle_start(&mut self) {
        self.history.open = false;
        if Self::visible_rows(self.size) != 0 {
            self.activate(Action::ToggleApps);
        }
    }

    fn activate(&mut self, action: Action) -> Option<Action> {
        match action {
            Action::Tray(id) => {
                if let Some(dock) = self.dock_bounds(self.size) {
                    let x = self
                        .dock_controls(self.size)
                        .iter()
                        .find(|c| c.action == action)
                        .map_or(dock.size.w / 2, |c| c.bounds.loc.x + c.bounds.size.w / 2);
                    return self.tray_click(id, false, (dock.loc.x + x, dock.loc.y).into());
                } else {
                    self.close_panels();
                }
                None
            }
            Action::Keyboard(index) => self.keyboard.activate(index),
            Action::Clock => None,
            Action::ToggleQuick => {
                self.center.close();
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
            Action::StartPage(page) => {
                self.launcher.pin_page = page.min(self.pin_pages() - 1);
                self.launcher.selected = 0;
                self.launcher.navigating = false;
                self.invalidate();
                None
            }
            Action::AllApps => {
                if self.launcher.query.is_empty() {
                    self.launcher.all = !self.launcher.all;
                } else {
                    self.launcher.query.clear();
                    self.launcher.field.reset();
                }
                self.launcher.navigating = false;
                self.launcher.selected = 0;
                self.launcher.offset = 0;
                self.launcher.list_offset = 0;
                self.invalidate();
                None
            }
            Action::PowerMenu => {
                self.launcher.power_menu = !self.launcher.power_menu;
                self.power.reset();
                self.invalidate();
                None
            }
            Action::ToggleApps => {
                self.keyboard = Default::default();
                self.quick.close();
                self.center.close();
                if self.launcher.open {
                    self.close_panels();
                } else {
                    self.power.reset();
                    self.launcher.close();
                    self.recent.refresh();
                    self.refresh_apps();
                    self.launcher.open = true;
                    self.retarget_panel();
                }
                None
            }
            Action::Power(action) => {
                if !self.power.select(action) {
                    self.invalidate();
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
        self.launcher.field.release();
        self.quick.field.release();
        self.desktop_files.release_name();
        self.dock_drag = None;
        self.hud = None;
        self.group_hover_since = None;
        self.last_hover = None;
        self.hover_slide = Slide::default();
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
        if !pressed {
            self.launcher.field.release();
            self.quick.field.release();
        } else if let Some((field, x, y)) = self.panel_input(size, point) {
            if field.contains(x, y) {
                field.press(x);
                self.launcher.navigating = false;
                self.power.reset();
                self.captures_button = true;
                self.pressed = None;
                self.invalidate();
                return (true, None);
            }
        }
        if pressed && self.center_press(size, point) {
            self.captures_button = true;
            self.pressed = None;
            let action = self.center.activated.take();
            if action.is_some() {
                self.close_panels();
            }
            return (true, action);
        }
        if self.hud.is_some()
            && Shell::hud_panel(&self.hud, size)
                .is_some_and(|panel| panel.bounds.to_f64().contains(point))
        {
            let hit = self.hud_hit(size, point);
            if pressed {
                self.pressed = hit;
            } else if let Some(action) = self.pressed.take().filter(|a| Some(a) == hit.as_ref()) {
                self.hud = None;
                return (true, Some(action));
            }
            return (true, None);
        }
        let action = self.action_at(size, point);
        if pressed {
            self.dismiss_preview();
            self.dock_drag = self
                .dock_bounds(size)
                .filter(|dock| dock.to_f64().contains(point))
                .and_then(|dock| {
                    let button = action.as_ref()?;
                    let index = self
                        .dock_buttons(size)
                        .iter()
                        .position(|item| item.action == *button)?;
                    let bounds = Self::dock_button_bounds(self.taskbar_start(size), index);
                    Some(DockDrag {
                        action: button.clone(),
                        origin: Rectangle::new(dock.loc + bounds.loc, bounds.size),
                        start: point,
                        offset: Point::default(),
                        image: None,
                    })
                });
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
        let taskbar = self.dock_drag.is_some();
        if let Some(drag) = self.dock_drag.take().filter(|drag| drag.image.is_some()) {
            if let Some(target) = action {
                self.move_dock_button(&drag.action, &target);
            }
            self.invalidate();
            return (true, None);
        }
        self.invalidate();
        (
            consumed,
            action
                .filter(|action| Some(action) == original.as_ref())
                .map(|action| match &action {
                    Action::External(path) if taskbar => self
                        .external_window(path)
                        .map(Action::ToggleWindow)
                        .unwrap_or(action),
                    _ => action,
                })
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
            self.center.hover(size, point);
            return true;
        }
        if self
            .quick_bounds(size)
            .is_some_and(|b| b.to_f64().contains(point))
        {
            match self.action_at(size, point) {
                Some(Action::Quick(quick::Change::Volume { mic, .. })) => {
                    self.quick.adjust_audio(mic, amount < 0.);
                    self.invalidate();
                }
                Some(Action::Quick(quick::Change::AppVolume(name))) => {
                    self.quick.adjust_app(&name, amount < 0.);
                    self.invalidate();
                }
                _ => self.quick_scroll(amount),
            }
            return true;
        }
        if !self.launcher.open
            || !Self::work_area(size).to_f64().contains(point)
            || !self
                .panel_bounds(size)
                .is_some_and(|bounds| bounds.to_f64().contains(point))
        {
            return false;
        }
        if self.start_panel(size) {
            if !self.start_home(size) {
                self.launcher.scroll_list(self.results().len(), amount > 0.);
                self.hover = self.action_at(size, point);
                self.invalidate();
            } else if self.pin_pages() > 1 {
                let page = self
                    .pin_page()
                    .saturating_add_signed(if amount > 0. { 1 } else { -1 });
                self.activate(Action::StartPage(page));
                self.hover = self.action_at(size, point);
                self.invalidate();
            }
            return true;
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
            self.dock = None;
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
            if !modifiers.alt && !modifiers.logo && (!modifiers.ctrl || self.password_prompt()) {
                self.quick.key(key, modifiers);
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
        if self.power_popup_open() {
            self.invalidate();
            self.hover = None;
            match key {
                Key::Named(NamedKey::Escape | NamedKey::Tab) => {
                    return Some(self.activate(Action::PowerMenu))
                }
                Key::Named(NamedKey::Enter) | Key::Text(' ') => {
                    return Some(
                        self.power
                            .focus
                            .and_then(|p| self.activate(Action::Power(p))),
                    )
                }
                Key::Named(NamedKey::Up | NamedKey::Down | NamedKey::Left | NamedKey::Right) => {
                    let forward = matches!(key, Key::Named(NamedKey::Down | NamedKey::Right));
                    if self.power.confirmation.is_some() {
                        return Some(self.activate(Action::PowerMenu));
                    }
                    if self.power.focus.is_some() {
                        self.power.step(forward);
                    } else {
                        self.power.focus = if forward {
                            self.power.options.first()
                        } else {
                            self.power.options.last()
                        }
                        .copied();
                    }
                }
                _ => {}
            }
            return Some(None);
        }
        if key == Key::Named(NamedKey::Escape) {
            self.close_panels();
            return Some(None);
        }
        self.invalidate();
        let allow_input = !modifiers.ctrl && !modifiers.alt && !modifiers.logo;
        if key == Key::Named(NamedKey::Tab) && allow_input {
            let enter = self.power.focus.is_none();
            self.launcher.power_menu = enter;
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
        if !self.launcher.query.is_empty()
            && matches!(key, Key::Named(NamedKey::Left | NamedKey::Right))
        {
            self.launcher.navigating = false;
            self.launcher
                .field
                .edit(&mut self.launcher.query, key, modifiers);
            return Some(None);
        }
        self.launcher.navigating = matches!(
            key,
            Key::Named(NamedKey::Left | NamedKey::Right | NamedKey::Up | NamedKey::Down)
        );
        if self.launcher.navigating {
            self.hover = None;
        }
        if self.start_panel(self.size) && !self.start_home(self.size) && self.launcher.navigating {
            let delta = if matches!(key, Key::Named(NamedKey::Up | NamedKey::Left)) {
                -1
            } else {
                1
            };
            self.launcher.selected = self
                .launcher
                .selected
                .saturating_add_signed(delta)
                .min(matches.len().saturating_sub(1));
            return Some(None);
        }
        if self.start_home(self.size) && self.launcher.navigating {
            let n = self.launcher.selected;
            let pins = matches
                .iter()
                .take_while(|a| !matches!(a, Action::OpenPath(..)))
                .count();
            let page = self.pin_page();
            if key == Key::Named(NamedKey::Right) && n + 1 == pins && page + 1 < self.pin_pages() {
                self.launcher.pin_page = page + 1;
                self.launcher.selected = 0;
                return Some(None);
            }
            if key == Key::Named(NamedKey::Left) && n == 0 && page > 0 {
                self.launcher.pin_page = page - 1;
                self.launcher.selected = 4;
                return Some(None);
            }
            self.launcher.selected = match key {
                Key::Named(NamedKey::Down) => {
                    if n < pins {
                        pins
                    } else {
                        n + 1
                    }
                }
                Key::Named(NamedKey::Right) => n + 1,
                _ => n.saturating_sub(1),
            }
            .min(matches.len().saturating_sub(1));
            return Some(None);
        }
        self.launcher.power_menu = false;
        let action = self
            .launcher
            .key(key, &matches, Self::visible_rows(self.size), modifiers);
        self.launcher
            .fit(self.results().len(), Self::visible_rows(self.size));
        Some(action.and_then(|action| self.activate(action)))
    }

    pub fn poll_wallpaper(&mut self) -> bool {
        let options = self.clock_updates.try_iter().last();
        if let Some(o) = options {
            self.clock_options = o;
        }
        if let Ok(image) = self.backgrounds.try_recv() {
            self.custom = image;
            return true;
        }
        options.is_some()
    }

    pub(crate) fn desktop_clock(&mut self, size: Size) -> Option<(&Image, Rectangle, u8)> {
        let photo = self.wallpaper().depth.clone();
        let reduced = self.reduce_motion();
        self.desktop_clock
            .layer(photo, size, self.clock, self.clock_options, reduced)
    }

    pub fn login_wallpaper(&self) -> &Image {
        &self.wallpaper
    }

    pub fn wallpaper(&self) -> &Image {
        self.custom.as_ref().unwrap_or(&self.wallpaper)
    }

    pub fn taskbar(&self, size: Size) -> Option<Panel<'_>> {
        Some(Panel {
            bounds: self.dock_bounds(size)?,
            image: self.dock.as_ref()?,
            slide_y: 0,
            opacity: 255,
        })
    }

    pub fn panels(&mut self, size: Size<i32>) -> Vec<Panel<'_>> {
        let tray_menu = self.tray_levels() > 0;
        let pointer_menu = self.pointer_menu_open();
        if self.size != size {
            self.size = size;
            if self.quick_bounds(size).is_none() {
                self.quick.close();
            }
            self.invalidate();
        }
        self.launcher
            .fit(self.results().len(), Self::visible_rows(size));
        if (self.quick.open
            || self.visible_launcher(size).is_some()
            || self.center.bounds(size).is_some())
            && self.menu_fonts.is_none()
        {
            self.menu_fonts = senin_ui::Fonts::load().ok();
        }
        self.prepare_history(size);
        self.draw_keyboard(size);
        self.draw_center(size);
        let settings = self.settings();
        let popup = self.power_popup_bounds();
        let mut panels = Vec::new();
        if let Some(dock) = self.dock_bounds(size) {
            if self.dock.is_none() {
                self.dock = Some(self.paint(dock.size, self.dock_controls(size), false));
            }
            panels.push(Panel {
                bounds: dock,
                image: self.dock.as_ref().unwrap(),
                slide_y: 0,
                opacity: 255,
            });
        }
        if let Some(bounds) = self.visible_launcher(size) {
            if self.menu.is_none() {
                self.menu =
                    Some(self.paint(bounds.size, self.menu_controls(size, bounds.size), true));
            }
            // Draw the launcher below the taskbar throughout its slide.
            panels.insert(
                0,
                Panel {
                    bounds,
                    image: self.menu.as_ref().unwrap(),
                    slide_y: self
                        .launcher_slide
                        .edge_offset(bounds.size.h + LAUNCHER_GAP),
                    opacity: 255,
                },
            );
        }
        let power = if let Some(bounds) = popup {
            if self.power_image.is_none() {
                self.power_image = self.power_popup_image(bounds.size);
            }
            self.power_image.as_ref().map(|image| Panel {
                bounds,
                image,
                slide_y: 0,
                opacity: 255,
            })
        } else {
            None
        };
        let quick = if let Some(bounds) = self.quick_bounds(size) {
            if self.quick_image.is_none() {
                self.quick_image = self.paint_quick(bounds.size);
            }
            self.quick_image.as_ref().map(|image| Panel {
                bounds,
                image,
                slide_y: 0,
                opacity: 255,
            })
        } else {
            None
        };
        if (self.desktop_files.has_menu() || self.dock_menu_open()) && self.menu_fonts.is_none() {
            self.menu_fonts = senin_ui::Fonts::load().ok();
        }
        let dock_viewport = self.dock_menu_viewport(size);
        panels.extend(self.session_motion.present(power, 9));
        // Slide behind the taskbar, keeping the glass sample fixed like Start.
        let bar_y = size.h - HEIGHT;
        if let Some(panel) = self.quick_motion.present_taskbar(quick, bar_y) {
            panels.insert(0, panel);
        }
        let dock_open = self.dock_menu.is_some();
        let mut submenus = Vec::new();
        let dock_context =
            if let (Some(menu), Some(fonts)) = (&mut self.dock_menu, &self.menu_fonts) {
                menu.panels(dock_viewport, fonts, settings, &mut submenus)
            } else {
                None
            };
        let mut dock_context = dock_context;
        let mut pages = dock_context
            .take_if(|_| tray_menu)
            .into_iter()
            .chain(submenus);
        // Keep each level's last image while it fades out, even after input closes.
        let tray_panels = self
            .tray_motion
            .iter_mut()
            .filter_map(|motion| motion.present_taskbar(pages.next(), bar_y))
            .collect::<Vec<_>>();
        // Start and window menus appear above their parent at the pointer.
        let (dock_context, frame_context) = if pointer_menu {
            (None, dock_context)
        } else {
            (dock_context, None)
        };
        if let Some(panel) = self.dock_menu_motion.present_taskbar(dock_context, bar_y) {
            panels.insert(0, panel);
        }
        panels.splice(0..0, tray_panels);
        let context = if self.desktop_files.has_menu() {
            self.menu_fonts
                .as_ref()
                .and_then(|fonts| self.desktop_files.context_panel(size, fonts, settings))
        } else {
            if !dock_open {
                panels.extend(self.desktop_files.notice_panel(size, &self.font));
            }
            None
        };
        panels.extend(
            self.context_motion
                .present(frame_context.or(context), CONTEXT_TRAVEL),
        );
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
                    slide_y: 0,
                    opacity: 234,
                });
            }
        }
        panels.extend(self.keyboard.panel(size));
        let calendar = self.center.panel(size).filter(|_| self.center.open);
        if let Some(panel) = self.calendar_motion.present_taskbar(calendar, bar_y) {
            panels.insert(0, panel);
        }
        panels.extend(
            self.banner_motion
                .present_banner(self.center.panel(size).filter(|_| !self.center.open)),
        );
        let volume = self.hud.as_ref().is_some_and(|h| h.volume);
        let hud = Self::hud_panel(&self.hud, size);
        // Paint behind the taskbar so it masks the lower edge during travel.
        if let Some(panel) = self.volume_motion.present_edge(
            Self::hud_panel(&self.hud, size).filter(|_| volume),
            hud::VOLUME_TRAVEL,
        ) {
            panels.insert(0, panel);
        }
        if self.hud.as_ref().is_some_and(|h| !h.group && !h.volume) {
            panels.extend(hud);
        } else {
            panels.extend(
                self.preview_motion
                    .present(hud.filter(|_| !volume), hud::PREVIEW_TRAVEL),
            );
        }
        panels.extend(self.history.panel(size));
        panels
    }

    fn material(&self, mut color: [u8; 4]) -> [u8; 4] {
        let preferences = &self.preferences.current;
        // The glass pass supplies translucency after composition. Keeping a
        // solid base here prevents unfiltered detail leaking through HUD panels.
        if preferences.high_contrast || preferences.opaque_panels || preferences.liquid_glass {
            color[3] = 255;
        }
        color
    }

    fn task_hover(&self, action: &Action, active: bool) -> Option<[u8; 4]> {
        let progress = self.hover_slide.opacity() as u16;
        let level = if self.hover.as_ref() == Some(action) {
            if self.pressed.as_ref() == Some(action) {
                360
            } else {
                progress
            }
        } else if self.last_hover.as_ref() == Some(action) {
            255 - progress
        } else {
            0
        };
        let level = if active { level.max(255) } else { level };
        if level == 0 {
            return None;
        }
        let delta = (18 * level / 255) as u8;
        Some(if self.preferences.current.light_theme {
            [245 - delta, 244 - delta, 243 - delta, 255]
        } else {
            [21 + delta, 22 + delta, 24 + delta, 255]
        })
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
        } else if self.preferences.current.liquid_glass {
            [170, 196, 226, 190]
        } else {
            [108, 116, 128, 115]
        }
    }

    fn paint(&self, size: Size<i32>, controls: Vec<Control>, menu: bool) -> Image {
        if menu && self.start_panel(self.size) {
            if let Some(image) = self.start_image(size, &controls) {
                return image;
            }
        }
        let width = size.w;
        let mut pixels = vec![0; (width * size.h * 4) as usize];
        if menu {
            rounded(
                &mut pixels,
                width,
                Rectangle::from_size(size),
                20,
                self.panel_border(),
            );
            rounded(
                &mut pixels,
                width,
                Rectangle::new((1, 1).into(), (width - 2, size.h - 2).into()),
                19,
                self.dock_material(MENU),
            );
        } else {
            rounded(
                &mut pixels,
                width,
                Rectangle::from_size(size),
                0,
                self.dock_material([21, 22, 24, 255]),
            );
            rounded(
                &mut pixels,
                width,
                Rectangle::new((0, 0).into(), (width, 1).into()),
                0,
                self.dock_material([52, 53, 55, 255]),
            );
        }
        if menu {
            let field = Rectangle::new((18, 15).into(), (width - 36, 36).into());
            rounded(
                &mut pixels,
                width,
                field,
                10,
                self.dock_material([50, 51, 53, 255]),
            );
            icon(
                &mut pixels,
                width,
                (32, 24),
                Icon::Search,
                self.dock_ink([185, 197, 212, 255]),
            );
            self.draw_input(
                &mut pixels,
                width,
                Rectangle::new((57, 15).into(), (width - 76, 36).into()),
                &self.launcher.field,
                &self.launcher.query,
                "Search apps and settings",
                LabelStyle {
                    size: 14.,
                    color: self.dock_ink([235, 244, 241, 255]),
                    centered: false,
                },
                true,
                false,
            );
            if controls
                .iter()
                .all(|control| matches!(control.action, Action::Power(_)))
            {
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
            let status_x = width - STATUS_WIDTH;
            for (action, active, left, len) in [
                (
                    Action::ToggleQuick,
                    self.quick.open,
                    status_x,
                    NETWORK_WIDTH,
                ),
                (
                    Action::Clock,
                    self.center.open,
                    status_x + NETWORK_WIDTH + 2,
                    CLOCK_WIDTH - 2,
                ),
            ] {
                if let Some(color) = self.task_hover(&action, active) {
                    rounded(
                        &mut pixels,
                        width,
                        Rectangle::new(
                            (left, (HEIGHT - BUTTON_HEIGHT) / 2).into(),
                            (len, BUTTON_HEIGHT).into(),
                        ),
                        10,
                        color,
                    );
                }
            }
            if let Some(clock) = self.clock {
                let line_height = 16;
                let x = status_x + NETWORK_WIDTH + 1;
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
                    let y = top + line as i32 * line_height + 1;
                    self.draw_text(
                        &mut pixels,
                        width,
                        Rectangle::new((x, y).into(), (CLOCK_WIDTH - 2, line_height).into()),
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
                (status_x + 5, (size.h - 18) / 2),
                Icon::Network(self.network),
                self.dock_ink([240, 240, 240, 255]),
            );
            icon(
                &mut pixels,
                width,
                (status_x + 27, (size.h - 18) / 2),
                Icon::Speaker(self.quick.muted()),
                self.dock_ink([240, 240, 240, 255]),
            );
        }
        for item in controls {
            if !menu
                && self
                    .dock_drag
                    .as_ref()
                    .is_some_and(|drag| drag.image.is_some() && item.action == drag.action)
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
            let focused = !menu
                && match item.action {
                    Action::DockApp(app) => {
                        self.tasks.iter().any(|t| t.app == Some(app) && t.active)
                    }
                    Action::ToggleWindow(id) => {
                        self.tasks.iter().any(|t| t.window == id && t.active)
                    }
                    Action::External(ref path) => self.tasks.iter().any(|task| {
                        self.installed_for(task)
                            .is_some_and(|app| app.path == *path && task.active)
                    }),
                    Action::ToggleApps => self.launcher.open,
                    _ => false,
                };
            if menu && item.active {
                rounded(
                    &mut pixels,
                    width,
                    bounds,
                    10,
                    self.dock_material([118, 148, 193, 225]),
                );
                rounded(
                    &mut pixels,
                    width,
                    Rectangle::new((x + 1, y + 1).into(), (w - 2, h - 2).into()),
                    9,
                    color,
                );
            } else if menu && self.hover.as_ref() == Some(&item.action) {
                rounded(
                    &mut pixels,
                    width,
                    bounds,
                    8,
                    self.dock_material([50, 51, 53, 255]),
                );
            } else if let Some(fill) = self.task_hover(&item.action, focused) {
                rounded(&mut pixels, width, bounds, 10, fill);
            }
            let artwork = self.artwork(&item.action);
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
                if let Some(image) = artwork {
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
                        self.dock_material(palette::FALLBACK_TILE),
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
                if item.action == Action::ShowDesktop {
                    rounded(
                        &mut pixels,
                        width,
                        Rectangle::new((x + w - 2, y + 4).into(), (1, h - 8).into()),
                        1,
                        self.dock_ink([132, 145, 162, 190]),
                    );
                } else if let Action::Tray(id) = item.action {
                    if let Some(entry) = self.tray.items.iter().find(|entry| entry.id == id) {
                        let d = assets::STATUS_SIZE;
                        let slot = w.min(30);
                        if w > slot {
                            self.draw_label(
                                &mut pixels,
                                width,
                                Rectangle::new((x + slot, y).into(), (w - slot, h).into()),
                                &entry.label,
                                true,
                            );
                        }
                        if let Some(icon) = &entry.pixels {
                            assets::draw(
                                &mut pixels,
                                width,
                                x + (slot - d) / 2,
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
                                    (x + (slot - d) / 2, y + (h - d) / 2).into(),
                                    (d, d).into(),
                                ),
                                7,
                                self.dock_material(palette::FALLBACK_TILE),
                            );
                            self.draw_label(
                                &mut pixels,
                                width,
                                Rectangle::new((x, y).into(), (slot, h).into()),
                                &letter.to_string(),
                                true,
                            );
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
                        assets::start_logo(self.preferences.current.light_theme),
                    );
                } else if let Some(image) = artwork {
                    assets::task_icon(
                        &mut pixels,
                        width,
                        x + (w - 26) / 2,
                        y + (h - 26) / 2,
                        image,
                    );
                } else {
                    let badge = Rectangle::new((x + 4, y + 2).into(), (w - 8, h - 4).into());
                    rounded(
                        &mut pixels,
                        width,
                        badge,
                        10,
                        self.dock_material(palette::FALLBACK_TILE),
                    );
                    icon(
                        &mut pixels,
                        width,
                        (x + (w - 18) / 2, y + (h - 18) / 2),
                        Icon::Window,
                        [175, 202, 186, 255],
                    );
                }
                if self.starting.iter().any(|(a, _)| *a == item.action) {
                    for dx in [-5, 0, 5] {
                        rounded(
                            &mut pixels,
                            width,
                            Rectangle::new((x + w / 2 + dx - 1, size.h - 6).into(), (3, 3).into()),
                            1,
                            self.accent(),
                        );
                    }
                } else if item.active
                    && matches!(
                        item.action,
                        Action::DockApp(_) | Action::ToggleWindow(_) | Action::External(_)
                    )
                {
                    rounded(
                        &mut pixels,
                        width,
                        Rectangle::new(
                            (x + (w - if focused { 16 } else { 6 }) / 2, size.h - 5).into(),
                            (if focused { 16 } else { 6 }, 2).into(),
                        ),
                        2,
                        if focused {
                            self.accent()
                        } else {
                            self.dock_ink([174, 174, 174, 255])
                        },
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
        let prefs = &self.preferences.current;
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

    fn label_size(&self, size: f32, height: i32) -> f32 {
        (size
            * match self
                .preferences
                .current
                .value(senin_display::Setting::LargeText)
            {
                1 => 1.1,
                2 => 0.9,
                _ => 1.,
            })
        .min(height as f32)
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
        let mut size = self.label_size(size, bounds.size.h);
        let available = bounds.size.w as f32 - 6.0;
        // Keep the entire date visible, including with larger labels enabled.
        if bounds.size.w >= CLOCK_WIDTH - 2 && bounds.size.h == 16 && centered {
            let width: f32 = label
                .chars()
                .map(|ch| self.font.metrics(ch, size).advance_width)
                .sum();
            let padded = available;
            if width > padded {
                size *= (padded - 1.) / width;
            }
        }
        use senin_ui::emoji::{symbols, Symbol};
        let advance = |s: Symbol| s.advance(&self.font, size, 1.0);
        let label_width: f32 = symbols(label).map(advance).sum();
        let ellipsis = Symbol::Text('…');
        let mut count = usize::MAX;
        let text_width = if label_width > available {
            let mut used = advance(ellipsis);
            count = 0;
            for symbol in symbols(label) {
                let next = used + advance(symbol);
                if next > available {
                    break;
                }
                used = next;
                count += 1;
            }
            used
        } else {
            label_width
        };
        let offset = if centered {
            (bounds.size.w as f32 - text_width) / 2.0
        } else {
            0.0
        };
        let mut pen = bounds.loc.x as f32 + offset;
        let baseline = bounds.loc.y + bounds.size.h / 2 + (size * 0.35).round() as i32;
        let [b, g, r, opacity] = color;
        for symbol in symbols(label)
            .take(count)
            .chain((label_width > available).then_some(ellipsis))
        {
            symbol.paint(&self.font, size, [r, g, b], |dx, dy, [r, g, b, a]| {
                let x = pen.round() as i32 + dx;
                let y = baseline + dy;
                if !bounds.contains((x, y)) {
                    return;
                }
                let index = ((y * stride + x) * 4) as usize;
                let coverage = u16::from(a);
                for (channel, foreground) in pixels[index..index + 4]
                    .iter_mut()
                    .zip([b, g, r, opacity].map(u16::from))
                {
                    *channel = ((u16::from(*channel) * (255 - coverage) + foreground * coverage)
                        / 255) as u8;
                }
            });
            pen += advance(symbol);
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
    fn grouped_taskbar_click_targets_recent_window_not_last_icon() {
        let mut shell = Shell::new(Path::new("../../distro/common/background.png"), false).unwrap();
        let size = (1280, 720).into();
        shell.size = size;
        let path = std::path::PathBuf::from("/test/example.desktop");
        shell.installed.push(desktop_actions::Installed {
            removable: false,
            aliases: Vec::new(),
            id: "example".into(),
            native: false,
            class: None,
            path: path.clone(),
            name: "Example".into(),
            search: "example".into(),
            icon: None,
        });
        let mut tasks: Vec<_> = [1, 2]
            .into_iter()
            .map(|id| Task {
                tabs: Default::default(),
                window: TaskId::Native(id),
                class: Some("example".into()),
                app: None,
                title: format!("Example {id}"),
                active: id == 1,
                minimized: false,
                preview: None,
                icon: None,
            })
            .collect();
        for hidden in [false, true] {
            tasks[0].active = !hidden;
            tasks[0].minimized = hidden;
            shell.update_tasks(tasks.clone(), &[], size);
            let button = shell
                .dock_controls(size)
                .into_iter()
                .find(|c| c.action == Action::External(path.clone()))
                .unwrap();
            let point =
                (shell.dock_bounds(size).unwrap().loc + button.bounds.loc + (15, 15).into())
                    .to_f64();
            assert!(shell.click(size, point, true, true).0);
            assert!(matches!(
                shell.click(size, point, false, true),
                (true, Some(Action::ToggleWindow(TaskId::Native(1))))
            ));
        }
    }

    #[test]
    fn wayland_brave_limits_compositing_workaround_to_affected_driver() {
        for version in [
            None,
            Some("550.163.02"),
            Some("570.86.16"),
            Some("550.163.01\n"),
        ] {
            let mut command = Command::new("brave-browser");
            configure_wayland_brave(&mut command, version);
            let mut expected = vec!["--ozone-platform=wayland"];
            if version == Some("550.163.01\n") {
                expected.push("--disable-gpu-compositing");
            }
            assert!(command.get_args().eq(expected), "{version:?}");
        }
    }

    #[test]
    fn preview_browser_uses_its_own_display_and_profile() {
        let brave = Browser {
            name: "Brave",
            executable: "/usr/bin/brave-browser",
            desktop: c"brave-browser.desktop",
            process: "/opt/brave.com/brave/brave",
        };
        let command = brave.command(Some("test-wayland"), Path::new("/private runtime"));
        let env: std::collections::HashMap<_, _> = command.get_envs().collect();
        for name in [
            "DISPLAY",
            "SENIN_X11_DISPLAY",
            "WAYLAND_SOCKET",
            "SENIN_DISPLAY",
        ] {
            assert_eq!(env[OsStr::new(name)], None);
        }
        assert_eq!(
            env[OsStr::new("WAYLAND_DISPLAY")],
            Some(OsStr::new("test-wayland"))
        );
        assert!(command
            .get_args()
            .any(|arg| arg == "--ozone-platform=wayland"));
        assert!(command
            .get_args()
            .any(|arg| arg == "--user-data-dir=/private runtime/senin-browser-preview"));
    }

    #[cfg(feature = "wayland-backend")]
    #[test]
    fn wayland_desktop_ids_group_browser_windows_only() {
        for id in ["brave-browser", "com.brave.Browser", "firefox-esr"] {
            assert!(App::from_wayland_id(id) == Some(App::Browser));
        }
        assert!(App::from_wayland_id("not-brave-browser").is_none());
    }

    #[test]
    #[ignore = "requires installed desktop fonts and wallpaper"]
    fn launcher_closes_below_the_taskbar() {
        let mut shell = Shell::new(Path::new("../../distro/common/background.png"), false).unwrap();
        let size = (1280, 720).into();
        shell.size = size;
        let bar = shell.dock_bounds(size).unwrap();
        let resting = shell.menu_bounds(size).unwrap();
        shell.toggle_start();
        shell.advance_panel(Instant::now(), true);
        shell.toggle_start();
        let start = Instant::now();
        let mut y = resting.loc.y;
        for frame in 1..=40 {
            shell.advance_panel(start + Duration::from_millis(frame * 16), false);
            let panels = shell.panels(size);
            if panels[0].bounds == bar {
                break;
            }
            assert_eq!(panels[1].bounds, bar);
            assert_eq!(panels[0].resting_bounds(), resting);
            assert!(panels[0].bounds.loc.y >= y);
            y = panels[0].bounds.loc.y;
        }
        assert_eq!(y, bar.loc.y);
        assert!(shell.visible_launcher(size).is_none());
    }

    #[test]
    #[ignore = "requires installed desktop fonts and wallpaper"]
    fn quick_settings_and_calendar_slide_behind_taskbar() {
        let mut shell = Shell::new(Path::new("../../distro/common/background.png"), false).unwrap();
        let size = (1280, 720).into();
        shell.size = size;
        let bar = shell.dock_bounds(size).unwrap();
        let mut now = Instant::now();
        for calendar in [false, true] {
            if calendar {
                shell.toggle_center();
            } else {
                shell.quick.toggle();
            }
            shell.advance_panel(now, false);
            let panels = shell.panels(size);
            assert_eq!(panels[1].bounds, bar);
            assert_eq!(panels[0].bounds.loc.y, bar.loc.y);
            let resting = panels[0].resting_bounds();
            let id = panels[0].image.id;
            let mut y = bar.loc.y;
            for _ in 0..40 {
                now += Duration::from_millis(16);
                shell.advance_panel(now, false);
                let panels = shell.panels(size);
                assert_eq!(panels[1].bounds, bar);
                assert_eq!(panels[0].resting_bounds(), resting);
                assert_eq!(panels[0].image.id, id);
                assert!(panels[0].bounds.loc.y <= y);
                y = panels[0].bounds.loc.y;
            }
            assert_eq!(y, resting.loc.y);
            shell.close_panels();
            shell.advance_panel(now, true);
            assert_eq!(shell.panels(size)[0].bounds, bar);
        }
    }

    #[test]
    #[ignore = "requires installed desktop fonts and wallpaper"]
    fn taskbar_context_menu_slides_in_both_directions() {
        let mut shell = Shell::new(Path::new("../../distro/common/background.png"), false).unwrap();
        let size = (1280, 720).into();
        shell.size = size;
        let bar = shell.dock_bounds(size).unwrap();
        assert!(shell.open_dock_menu(size, (40, bar.loc.y + 20).into()));
        let mut now = Instant::now();
        shell.advance_panel(now, false);
        let panels = shell.panels(size);
        let resting = panels[0].resting_bounds();
        let id = panels[0].image.id;
        let mut y = bar.loc.y;
        assert_eq!(panels[0].bounds.loc.y, y);
        for opening in [true, false] {
            if !opening {
                shell.close_dock_menu();
            }
            let mut steps = 0;
            for _ in 0..40 {
                now += Duration::from_millis(16);
                shell.advance_panel(now, false);
                let panels = shell.panels(size);
                if panels[0].bounds == bar {
                    assert!(!opening);
                    break;
                }
                assert_eq!(panels[1].bounds, bar);
                assert_eq!(panels[0].resting_bounds(), resting);
                assert_eq!(panels[0].image.id, id);
                let next = panels[0].bounds.loc.y;
                assert!(if opening { next <= y } else { next >= y });
                steps += usize::from(next != y);
                y = next;
            }
            assert!(steps > 7);
            assert_eq!(y, if opening { resting.loc.y } else { bar.loc.y });
        }
    }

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
