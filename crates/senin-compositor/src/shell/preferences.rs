use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
};

use super::{App, DockKey};
use senin_display::{Setting as SessionSetting, Settings};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Preferences {
    pub display: Option<(u16, u16, u16, u8)>,
    pub input: senin_display::InputSettings,
    pub lock_minutes: u8,
    pub sleep_minutes: u8,
    desktop: [u8; 8],
    pub appearance: [u8; 2],
    pub quiet: bool,
    pub screen_reader: bool,
    pub reduce_motion: bool,
    /// Transparency for native windows and panels. Keep the existing on-disk key.
    pub liquid_glass: bool,
    pub opaque_panels: bool,
    pub high_contrast: bool,
    pub light_theme: bool,
    pub clock_24_hour: bool,
    hide_desktop_items: bool,
    pub start_pins: Vec<String>,
    pub external_pins: Vec<String>,
    pub tray_order: Vec<String>,
    // Number of built-in slots preceding each external pin, including hidden apps.
    external_slots: Vec<usize>,
    unpinned_apps: u16,
    dock_order: [u8; App::ALL.len()],
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            display: None,
            input: Default::default(),
            lock_minutes: 10,
            sleep_minutes: 0,
            desktop: [0; 8],
            appearance: [0; 2],
            quiet: false,
            screen_reader: false,
            reduce_motion: false,
            liquid_glass: false,
            opaque_panels: false,
            high_contrast: false,
            light_theme: false,
            clock_24_hour: false,
            hide_desktop_items: false,
            start_pins: [
                App::Files,
                App::Terminal,
                App::Editor,
                App::Media,
                App::Settings,
            ]
            .map(|app| format!("app:{}", app.executable()))
            .to_vec(),
            external_pins: Vec::new(),
            tray_order: Vec::new(),
            external_slots: Vec::new(),
            unpinned_apps: (1 << App::Browser as u8)
                | (1 << App::Calendar as u8)
                | (1 << App::Calculator as u8)
                | (1 << App::Software as u8)
                | (1 << App::TaskManager as u8)
                | (1 << App::Editor as u8)
                | (1 << App::Media as u8),
            dock_order: [1, 0, 2, 3, 5, 4, 6, 7, 8, 9],
        }
    }
}

const DESKTOP_KEYS: [&str; SessionSetting::DESKTOP.len()] = [
    "keep_dock",
    "accent",
    "large_text",
    "shortcut_quick",
    "shortcut_notifications",
    "shortcut_keyboard",
    "shortcut_zoom",
    "date_format",
];
const INPUT_KEYS: [&str; 5] = [
    "keyboard_layout",
    "key_repeat",
    "pointer_speed",
    "natural_scroll",
    "tap_to_click",
];
impl Preferences {
    pub fn value(&self, key: SessionSetting) -> u8 {
        self.desktop[key.desktop_index().expect("desktop setting")]
    }

    fn setting_mut(&mut self, setting: SessionSetting) -> Option<&mut bool> {
        Some(match setting {
            SessionSetting::LightTheme => &mut self.light_theme,
            SessionSetting::ReducedMotion => &mut self.reduce_motion,
            SessionSetting::OpaquePanels => &mut self.liquid_glass,
            SessionSetting::HighContrast => &mut self.high_contrast,
            SessionSetting::HideDesktopItems => &mut self.hide_desktop_items,
            SessionSetting::Clock24Hour => &mut self.clock_24_hour,
            SessionSetting::ScreenReader => &mut self.screen_reader,
            _ => return None,
        })
    }

    fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        let mut custom_start = false;
        let mut added_pins = 0;
        let mut pins = settings.unpinned_apps;
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            if let Some(i) = ["compact", "disable_shadows"]
                .iter()
                .position(|&k| k == key)
            {
                settings.appearance[i] = u8::from(value.trim() == "1");
                continue;
            }
            if let Some(i) = DESKTOP_KEYS.iter().position(|&name| key == name) {
                if let Ok(value) = value.trim().parse() {
                    if SessionSetting::DESKTOP[i].accepts(value) {
                        settings.desktop[i] = value;
                    }
                }
                continue;
            }
            if let Some(i) = INPUT_KEYS.iter().position(|&name| key == name) {
                if let Ok(value) = value.trim().parse() {
                    settings.input.set(SessionSetting::INPUT[i], value);
                }
                continue;
            }
            if key == "start_pin" {
                if !custom_start {
                    settings.start_pins.clear();
                    custom_start = true;
                }
                settings.pin_start(value);
                continue;
            }
            if key == "tray_item" {
                if settings.tray_order.len() < super::tray::ORDER_LIMIT
                    && super::tray::persistent_key(value)
                    && !settings.tray_order.iter().any(|id| id == value)
                {
                    settings.tray_order.push(value.to_owned());
                }
                continue;
            }
            if key == "external_pin" {
                settings.pin_external(value);
                continue;
            }
            if key == "external_slots" {
                if let Some(slots) = value
                    .split(',')
                    .map(|s| s.parse().ok())
                    .collect::<Option<Vec<usize>>>()
                {
                    if slots.len() <= 64
                        && slots.is_sorted()
                        && slots.last().is_none_or(|&n| n <= App::ALL.len())
                    {
                        settings.external_slots = slots;
                    }
                }
                continue;
            }
            if key == "display" {
                if let Ok([width, height, rate, scale]) =
                    <[&str; 4]>::try_from(value.split(',').collect::<Vec<_>>())
                {
                    if let (Ok(w), Ok(h), Ok(hz), Ok(scale)) =
                        (width.parse(), height.parse(), rate.parse(), scale.parse())
                    {
                        if hz > 0 && senin_display::scale_fits((w, h), scale) {
                            settings.display = Some((w, h, hz, scale));
                        }
                    }
                }
                continue;
            }
            if key == "unpinned_apps" {
                if let Ok(value) = value.trim().parse() {
                    pins = value;
                }
                continue;
            }
            if key == "dock_order" {
                let Some(mut order) = value
                    .trim()
                    .split(',')
                    .map(|item| item.parse().ok())
                    .collect::<Option<Vec<u8>>>()
                else {
                    continue;
                };
                // Extend saved orders without pinning newly introduced apps.
                let mut missing = 0;
                for app in [
                    App::Settings,
                    App::TaskManager,
                    App::Software,
                    App::Calendar,
                    App::Calculator,
                ] {
                    if order.len() == app as usize {
                        order.push(app as u8);
                        missing |= 1 << app as u8;
                    }
                }
                if let Ok(order) = <[u8; App::ALL.len()]>::try_from(order) {
                    let mut sorted = order;
                    sorted.sort_unstable();
                    if sorted == App::ALL.map(|app| app as u8) {
                        settings.dock_order = order;
                        added_pins = missing;
                    }
                }
                continue;
            }
            if matches!(key, "lock_minutes" | "sleep_minutes") {
                if let Some(minutes) = value
                    .trim()
                    .parse::<u8>()
                    .ok()
                    .filter(|n| SessionSetting::IDLE_MINUTES.contains(n))
                {
                    if key == "lock_minutes" {
                        settings.lock_minutes = minutes;
                    } else {
                        settings.sleep_minutes = minutes;
                    }
                }
                continue;
            }
            let enabled = match value.trim() {
                "true" => true,
                "false" => false,
                _ => continue,
            };
            match key.trim() {
                "quiet" => settings.quiet = enabled,
                "screen_reader" => settings.screen_reader = enabled,
                "reduce_motion" => settings.reduce_motion = enabled,
                "liquid_glass" => settings.liquid_glass = enabled,
                "opaque_panels" => settings.opaque_panels = enabled,
                "high_contrast" => settings.high_contrast = enabled,
                "light_theme" => settings.light_theme = enabled,
                "hide_desktop_items" => settings.hide_desktop_items = enabled,
                "clock_24_hour" => settings.clock_24_hour = enabled,
                _ => {}
            }
        }
        settings
            .external_slots
            .resize(settings.external_pins.len(), App::ALL.len());
        settings.unpinned_apps = pins | added_pins;
        settings
    }

    pub fn pin_start(&mut self, key: &str) -> bool {
        if key.is_empty()
            || key.len() > 263
            || key.contains(['/', '\n', '\r'])
            || self.start_pins.len() >= 64
            || self.start_pins.iter().any(|entry| entry == key)
        {
            return false;
        }
        self.start_pins.push(key.to_owned());
        true
    }

    pub fn pin_external(&mut self, id: &str) -> bool {
        if id.is_empty()
            || id.len() > 255
            || id.contains(['/', '\n', '\r'])
            || self.external_pins.len() >= 64
            || self.external_pins.iter().any(|entry| entry == id)
        {
            return false;
        }
        self.external_pins.push(id.to_owned());
        true
    }

    fn write(self, file: &mut File) -> io::Result<()> {
        // An explicit empty list must not bring back the defaults at login.
        if self.start_pins.is_empty() {
            writeln!(file, "start_pin=")?;
        }
        for key in &self.start_pins {
            writeln!(file, "start_pin={key}")?;
        }
        for key in &self.tray_order {
            if super::tray::persistent_key(key) {
                writeln!(file, "tray_item={key}")?;
            }
        }
        for id in &self.external_pins {
            writeln!(file, "external_pin={id}")?;
        }
        if !self.external_slots.is_empty() {
            writeln!(
                file,
                "external_slots={}",
                self.external_slots
                    .iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            )?;
        }
        if let Some((w, h, rate, scale)) = self.display {
            writeln!(file, "display={w},{h},{rate},{scale}")?;
        }
        for (name, value) in ["compact", "disable_shadows"]
            .into_iter()
            .zip(self.appearance)
        {
            writeln!(file, "{name}={value}")?;
        }
        for (name, value) in DESKTOP_KEYS.into_iter().zip(self.desktop) {
            writeln!(file, "{name}={value}")?;
        }
        writeln!(file, "quiet={}", self.quiet)?;
        writeln!(file, "screen_reader={}", self.screen_reader)?;
        for (name, key) in INPUT_KEYS.into_iter().zip(SessionSetting::INPUT) {
            if self.input.supports(key) {
                writeln!(file, "{name}={}", self.input.get(key))?;
            }
        }
        writeln!(
            file,
            "lock_minutes={}\nsleep_minutes={}",
            self.lock_minutes, self.sleep_minutes
        )?;
        writeln!(
            file,
            "reduce_motion={}\nliquid_glass={}\nopaque_panels={}\nhigh_contrast={}\nlight_theme={}\nhide_desktop_items={}\nclock_24_hour={}\nunpinned_apps={}\ndock_order={}",
            self.reduce_motion,
            self.liquid_glass,
            self.opaque_panels,
            self.high_contrast,
            self.light_theme,
            self.hide_desktop_items,
            self.clock_24_hour,
            self.unpinned_apps,
            self.dock_order.map(|index| index.to_string()).join(",")
        )
    }

    pub fn pinned(&self, app: App) -> bool {
        self.unpinned_apps & (1 << app as u8) == 0
    }

    pub fn dock_order(&self) -> Vec<DockKey> {
        let mut order: Vec<_> = self
            .dock_order
            .iter()
            .map(|&index| DockKey::App(App::ALL[usize::from(index)]))
            .collect();
        for (i, id) in self.external_pins.iter().enumerate() {
            let slot = self
                .external_slots
                .get(i)
                .copied()
                .unwrap_or(App::ALL.len());
            order.insert(slot + i, DockKey::External(id.clone()));
        }
        order
    }

    // Only built-ins and explicit pins survive a restart. Never persist window IDs.
    pub fn set_dock_order(&mut self, order: &[DockKey]) -> bool {
        let mut apps = self.dock_order;
        let mut pins = Vec::new();
        let mut slots = Vec::new();
        let mut native = 0;
        for key in order {
            match key {
                DockKey::App(app) => {
                    apps[native] = *app as u8;
                    native += 1;
                }
                DockKey::External(id) if self.external_pins.contains(id) => {
                    pins.push(id.clone());
                    slots.push(native);
                }
                _ => {}
            }
        }
        if self.dock_order == apps && self.external_pins == pins && self.external_slots == slots {
            return false;
        }
        self.dock_order = apps;
        self.external_pins = pins;
        self.external_slots = slots;
        true
    }
}

pub(super) struct Store {
    pub current: Preferences,
    save_error: bool,
    sender: Option<Sender<Preferences>>,
    results: Receiver<bool>,
    worker: Option<JoinHandle<()>>,
}

impl Store {
    pub fn settings(&self) -> Settings {
        let current = &self.current;
        let mut settings = Settings::default();
        for (setting, enabled) in [
            (SessionSetting::LightTheme, current.light_theme),
            (SessionSetting::ReducedMotion, current.reduce_motion),
            (SessionSetting::OpaquePanels, current.liquid_glass),
            (SessionSetting::HighContrast, current.high_contrast),
            (SessionSetting::HideDesktopItems, current.hide_desktop_items),
            (SessionSetting::Clock24Hour, current.clock_24_hour),
            (SessionSetting::ScreenReader, current.screen_reader),
        ] {
            settings.set(setting, enabled.into());
        }
        settings.desktop = Some(current.desktop);
        settings.appearance = Some(current.appearance);
        settings.idle = Some([current.lock_minutes, current.sleep_minutes]);
        settings.available = true;
        settings.save_error = self.save_error;
        settings
    }

    pub fn change_setting(&mut self, setting: SessionSetting, value: u8) -> bool {
        if !setting.accepts(value) || self.settings().get(setting) == value {
            return false;
        }
        if let Some(i) = setting.idle_index() {
            if i == 0 {
                self.current.lock_minutes = value;
            } else {
                self.current.sleep_minutes = value;
            }
            self.enqueue_save();
            return true;
        }
        if let Some(i) = setting.appearance_index() {
            self.current.appearance[i] = value;
            self.enqueue_save();
            return true;
        }
        if let Some(i) = setting.desktop_index() {
            self.current.desktop[i] = value;
            self.enqueue_save();
            return true;
        }
        let Some(field) = self.current.setting_mut(setting) else {
            return false;
        };
        *field = value != 0;
        self.enqueue_save();
        true
    }

    pub fn open(publish_session: bool) -> Self {
        let (reports, results) = mpsc::channel();
        let safe = env::var_os("SENIN_SAFE_MODE").is_some();
        let Some(path) = config_path().filter(|_| !safe) else {
            return Self {
                current: Preferences::default(),
                save_error: !safe,
                sender: None,
                results,
                worker: None,
            };
        };
        let (current, save_error) = match load(&path) {
            Ok(settings) => (settings, false),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                (Preferences::default(), false)
            }
            Err(error) => {
                tracing::warn!(%error, "could not read appearance settings");
                (Preferences::default(), true)
            }
        };
        let (sender, updates) = mpsc::channel::<Preferences>();
        let initial_light = current.light_theme;
        let initial_display = current.display;
        let worker = thread::spawn(move || {
            // The GTK settings portal forwards this preference to Wayland
            // clients. Keep D-Bus and process startup off the display thread.
            let mut published = None;
            let mut sync_theme = |light| {
                if publish_session && published != Some(light) {
                    match theme_command(light).status() {
                        Ok(status) if status.success() => published = Some(light),
                        Ok(status) => {
                            tracing::warn!(%status, "could not publish desktop color scheme")
                        }
                        Err(error) => tracing::warn!(%error, "could not run gsettings"),
                    }
                }
            };
            sync_theme(initial_light);
            let mut last_display = None;
            let mut sync_display = |display| {
                if publish_session && last_display != display {
                    if let Some((w, h, hz, _)) = display {
                        // Only the saved preference reaches this worker, never
                        // the temporary mode under the confirmation countdown.
                        match write_login_mode(Path::new(LOGIN_MODE), w, h, hz) {
                            Ok(()) => last_display = display,
                            Err(error) => tracing::warn!(%error, "could not save login resolution"),
                        }
                    }
                }
            };
            sync_display(initial_display);
            let mut sequence = 0u64;
            while let Ok(settings) = updates.recv() {
                let settings = updates.try_iter().last().unwrap_or(settings);
                sync_theme(settings.light_theme);
                sync_display(settings.display);
                sequence += 1;
                let result = save(&path, settings, sequence);
                if let Err(error) = &result {
                    tracing::warn!(%error, "could not save appearance settings");
                }
                let _ = reports.send(result.is_err());
            }
        });
        Self {
            current,
            save_error,
            sender: Some(sender),
            results,
            worker: Some(worker),
        }
    }

    pub fn set_pinned(&mut self, app: App, pinned: bool) {
        let bit = 1 << app as u8;
        if pinned {
            self.current.unpinned_apps &= !bit;
        } else {
            self.current.unpinned_apps |= bit;
        }
        self.enqueue_save();
    }

    pub(super) fn enqueue_save(&mut self) {
        if self
            .sender
            .as_ref()
            .is_none_or(|sender| sender.send(self.current.clone()).is_err())
        {
            self.save_error = true;
        }
    }

    pub fn poll(&mut self) {
        if let Some(failed) = self.results.try_iter().last() {
            self.save_error = failed;
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn theme_command(light: bool) -> std::process::Command {
    let mut command = std::process::Command::new("/usr/bin/gsettings");
    command.args([
        "set",
        "org.gnome.desktop.interface",
        "color-scheme",
        if light { "prefer-light" } else { "prefer-dark" },
    ]);
    command
}

#[test]
#[ignore = "requires gsettings and the desktop interface schema"]
fn desktop_theme_round_trips_without_changing_user_settings() {
    let config = tempfile::tempdir().unwrap();
    let isolated = |command: &mut std::process::Command| {
        command
            .env("GSETTINGS_BACKEND", "keyfile")
            .env("XDG_CONFIG_HOME", config.path())
            .output()
            .unwrap()
    };
    for (light, expected) in [
        (false, "'prefer-dark'"),
        (true, "'prefer-light'"),
        (false, "'prefer-dark'"),
    ] {
        assert!(isolated(&mut theme_command(light)).status.success());
        let read = isolated(std::process::Command::new("/usr/bin/gsettings").args([
            "get",
            "org.gnome.desktop.interface",
            "color-scheme",
        ]));
        assert!(read.status.success());
        assert_eq!(String::from_utf8(read.stdout).unwrap().trim(), expected);
    }
}

const LOGIN_MODE: &str = "/var/lib/senin-wayland/login-mode";

fn write_login_mode(path: &Path, width: u16, height: u16, hz: u16) -> io::Result<()> {
    use std::io::Write;
    // The session hook provisions this file in a root-owned directory.
    let mut file = OpenOptions::new()
        .write(true)
        .truncate(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    writeln!(file, "display={width},{height},{hz},100")
}

#[cfg(feature = "drm-backend")]
pub(crate) fn startup_display() -> Option<(u16, u16, u16)> {
    if env::var_os("SENIN_SAFE_MODE").is_some() {
        return None;
    }
    let path = if env::var_os("SENIN_DIRECT_LOGIN").is_some() {
        PathBuf::from(LOGIN_MODE)
    } else if env::var_os("SENIN_LOGIN_ACTIVATION").is_some() {
        config_path()?
    } else {
        return None;
    };
    let (w, h, hz, _) = load(&path).ok()?.display?;
    Some((w, h, hz))
}

#[test]
fn login_mode_contains_only_the_saved_resolution_and_rate() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("login-mode");
    assert!(write_login_mode(&path, 1920, 1080, 60).is_err());
    fs::write(&path, "old contents that should be replaced").unwrap();
    write_login_mode(&path, 1920, 1080, 60).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "display=1920,1080,60,100\n"
    );
    assert_eq!(load(&path).unwrap().display, Some((1920, 1080, 60, 100)));
    fs::write(&path, "display=1920,1080,0,100").unwrap();
    assert_eq!(load(&path).unwrap().display, None);
}

fn config_path() -> Option<PathBuf> {
    let absolute = |name| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    absolute("XDG_CONFIG_HOME")
        .or_else(|| absolute("HOME").map(|home| home.join(".config")))
        .map(|config| config.join("senin/appearance.conf"))
}

fn load(path: &Path) -> io::Result<Preferences> {
    let metadata = path.metadata()?;
    if !metadata.is_file() || metadata.len() > 65536 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid appearance settings file",
        ));
    }
    let mut text = String::new();
    File::open(path)?.take(65536).read_to_string(&mut text)?;
    Ok(Preferences::parse(&text))
}

#[cfg(test)]
#[test]
fn liquid_glass_is_a_persisted_preference() {
    let enabled = Preferences::parse("liquid_glass=true\n");
    assert!(enabled.liquid_glass);
    assert!(!Preferences::parse("").liquid_glass);
}

#[cfg(test)]
#[test]
fn editor_and_media_are_optional_taskbar_pins() {
    let defaults = Preferences::parse("");
    let custom = Preferences::parse("unpinned_apps=0");
    for app in [App::Editor, App::Media] {
        assert!(!defaults.pinned(app));
        assert!(custom.pinned(app));
    }
    assert!(defaults.pinned(App::Files));
    assert!(defaults.pinned(App::Terminal));
}

#[cfg(test)]
#[test]
fn older_dock_orders_keep_their_pins() {
    let previous = Preferences::parse("unpinned_apps=0\ndock_order=4,1,0,2,3,5,6");
    assert!(previous.pinned(App::TaskManager));
    assert!(!previous.pinned(App::Software));
    assert_eq!(previous.dock_order, [4, 1, 0, 2, 3, 5, 6, 7, 8, 9]);
    for old in ["1,0,2,3,4", "1,0,2,3,4,5"] {
        let prefs = Preferences::parse(&format!("unpinned_apps=0\ndock_order={old}"));
        assert!(!prefs.pinned(App::TaskManager));
        assert_eq!(prefs.pinned(App::Settings), old.ends_with('5'));
        assert!(!prefs.pinned(App::Software));
        assert!(!prefs.pinned(App::Calendar));
        assert!(!prefs.pinned(App::Calculator));
        assert_eq!(prefs.dock_order().len(), App::ALL.len());
    }
}

#[cfg(test)]
#[test]
fn external_pins_keep_mixed_order_without_saving_temporary_windows() {
    let mut prefs = Preferences::parse("external_pin=one\nexternal_pin=two\n");
    let mut order = prefs.dock_order();
    assert!(order[App::ALL.len()] == DockKey::External("one".into()));
    let second = order.pop().unwrap();
    order.insert(0, second);
    let first = order.pop().unwrap();
    order.insert(2, first);
    let saved = order.clone();
    order.insert(0, DockKey::Window(super::TaskId::X11(42)));
    order.insert(2, DockKey::External("unpinned".into()));
    assert!(prefs.set_dock_order(&order));
    assert!(prefs.dock_order() == saved);
    assert!(!prefs.set_dock_order(&order));
    assert_eq!(prefs.external_pins, ["two", "one"]);
    assert_eq!(prefs.external_slots, [0, 1]);
    let restored = Preferences::parse("external_slots=0,1\nexternal_pin=two\nexternal_pin=one");
    assert_eq!(prefs, restored);
    for invalid in ["4,2", "0,255", "x,1"] {
        let prefs = Preferences::parse(&format!(
            "external_pin=a\nexternal_pin=b\nexternal_slots={invalid}"
        ));
        assert_eq!(prefs.external_slots, [App::ALL.len(); 2]);
    }
}

#[cfg(test)]
#[test]
fn display_preferences_reject_unusable_scales() {
    let valid = Preferences::parse("display=1920,1080,144,150\n");
    assert_eq!(valid.display, Some((1920, 1080, 144, 150)));
    for bad in ["800,600,60,200", "1280,720,60,110", "1920,1080,0,100", "x"] {
        let prefs = Preferences::parse(&format!("display={bad}\nlight_theme=true"));
        assert_eq!(prefs.display, None);
        assert!(prefs.light_theme);
    }
}

fn save(path: &Path, settings: Preferences, sequence: u64) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension(format!("tmp-{}-{sequence}", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    let result = settings
        .write(&mut file)
        .and_then(|_| file.sync_all())
        .and_then(|_| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

#[test]
fn start_pins_remember_order_and_empty_lists_independently_of_taskbar() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("appearance.conf");
    let mut prefs = Preferences::parse("external_pin=chat");
    assert_eq!(prefs.start_pins.len(), 5);
    prefs.start_pins.clear();
    save(&path, prefs.clone(), 1).unwrap();
    assert_eq!(load(&path).unwrap(), prefs);
    assert!(prefs.pin_start("desktop:chat"));
    assert!(prefs.pin_start("app:senin-files"));
    assert!(!prefs.pin_start("desktop:chat"));
    assert!(!prefs.pin_start("desktop:foo\nexternal_pin=test"));
    save(&path, prefs.clone(), 2).unwrap();
    assert_eq!(load(&path).unwrap(), prefs);
}

#[cfg(test)]
#[test]
fn tray_order_round_trips_only_persistent_items() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("appearance.conf");
    let mut prefs = Preferences::parse("tray_item=0:senin-panel:org.example.Test\ntray_item=0:test\ntray_item=0:test\ntray_item=session:71\ntray_item=99:bad\n");
    let expected = ["0:senin-panel:org.example.Test", "0:test"];
    assert_eq!(prefs.tray_order, expected);
    prefs.tray_order.push("session:9".into());
    save(&path, prefs, 1).unwrap();
    assert_eq!(load(&path).unwrap().tray_order, expected);
}
