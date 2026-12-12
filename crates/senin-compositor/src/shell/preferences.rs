use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
};

use super::App;
use senin_display::{Setting as SessionSetting, Settings};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Preferences {
    pub input: senin_display::InputSettings,
    pub lock_minutes: u8,
    pub sleep_minutes: u8,
    desktop: [u8; 8],
    pub quiet: bool,
    pub screen_reader: bool,
    pub reduce_motion: bool,
    pub opaque_panels: bool,
    pub high_contrast: bool,
    pub light_theme: bool,
    pub clock_24_hour: bool,
    hide_desktop_items: bool,
    unpinned_apps: u8,
    dock_order: [u8; App::ALL.len()],
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            input: Default::default(),
            lock_minutes: 10,
            sleep_minutes: 0,
            desktop: [0; 8],
            quiet: false,
            screen_reader: false,
            reduce_motion: false,
            opaque_panels: false,
            high_contrast: false,
            light_theme: false,
            clock_24_hour: false,
            hide_desktop_items: false,
            unpinned_apps: 1 << App::Settings as u8,
            dock_order: App::ALL.map(|app| app as u8),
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
    pub fn value(self, key: SessionSetting) -> u8 {
        self.desktop[key.desktop_index().expect("desktop setting")]
    }

    fn setting_mut(&mut self, setting: SessionSetting) -> Option<&mut bool> {
        Some(match setting {
            SessionSetting::LightTheme => &mut self.light_theme,
            SessionSetting::ReducedMotion => &mut self.reduce_motion,
            SessionSetting::OpaquePanels => &mut self.opaque_panels,
            SessionSetting::HighContrast => &mut self.high_contrast,
            SessionSetting::HideDesktopItems => &mut self.hide_desktop_items,
            SessionSetting::Clock24Hour => &mut self.clock_24_hour,
            SessionSetting::ScreenReader => &mut self.screen_reader,
            _ => return None,
        })
    }

    fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        let mut legacy_order = false;
        let mut pins = settings.unpinned_apps;
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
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
                let legacy = order.len() == App::ALL.len() - 1;
                if legacy {
                    order.push(App::Settings as u8);
                }
                if let Ok(order) = <[u8; App::ALL.len()]>::try_from(order) {
                    let mut sorted = order;
                    sorted.sort_unstable();
                    if sorted == App::ALL.map(|app| app as u8) {
                        settings.dock_order = order;
                        legacy_order = legacy;
                    }
                }
                continue;
            }
            if matches!(key, "lock_minutes" | "sleep_minutes") {
                if let Ok(minutes @ (0 | 1 | 5 | 10 | 15 | 30 | 60)) = value.trim().parse::<u8>() {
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
                "opaque_panels" => settings.opaque_panels = enabled,
                "high_contrast" => settings.high_contrast = enabled,
                "light_theme" => settings.light_theme = enabled,
                "hide_desktop_items" => settings.hide_desktop_items = enabled,
                "clock_24_hour" => settings.clock_24_hour = enabled,
                _ => {}
            }
        }
        settings.unpinned_apps = pins
            | if legacy_order {
                1 << App::Settings as u8
            } else {
                0
            };
        settings
    }

    fn write(self, file: &mut File) -> io::Result<()> {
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
            "reduce_motion={}\nopaque_panels={}\nhigh_contrast={}\nlight_theme={}\nhide_desktop_items={}\nclock_24_hour={}\nunpinned_apps={}\ndock_order={}",
            self.reduce_motion,
            self.opaque_panels,
            self.high_contrast,
            self.light_theme,
            self.hide_desktop_items,
            self.clock_24_hour,
            self.unpinned_apps,
            self.dock_order.map(|index| index.to_string()).join(",")
        )
    }

    pub fn pinned(self, app: App) -> bool {
        self.unpinned_apps & (1 << app as u8) == 0
    }

    pub fn dock_order(self) -> impl Iterator<Item = App> {
        self.dock_order
            .into_iter()
            .map(|index| App::ALL[usize::from(index)])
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
        let current = self.current;
        let mut settings = Settings::default();
        for (setting, enabled) in [
            (SessionSetting::LightTheme, current.light_theme),
            (SessionSetting::ReducedMotion, current.reduce_motion),
            (SessionSetting::OpaquePanels, current.opaque_panels),
            (SessionSetting::HighContrast, current.high_contrast),
            (SessionSetting::HideDesktopItems, current.hide_desktop_items),
            (SessionSetting::Clock24Hour, current.clock_24_hour),
            (SessionSetting::ScreenReader, current.screen_reader),
        ] {
            settings.set(setting, enabled.into());
        }
        settings.desktop = Some(current.desktop);
        settings.available = true;
        settings.save_error = self.save_error;
        settings
    }

    pub fn change_setting(&mut self, setting: SessionSetting, value: u8) -> bool {
        if !setting.accepts(value) || self.settings().get(setting) == value {
            return false;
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

    pub fn open() -> Self {
        let (reports, results) = mpsc::channel();
        let Some(path) = config_path() else {
            return Self {
                current: Preferences::default(),
                save_error: true,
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
        let worker = thread::spawn(move || {
            let mut sequence = 0u64;
            while let Ok(settings) = updates.recv() {
                let settings = updates.try_iter().last().unwrap_or(settings);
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

    pub fn move_dock_app(&mut self, app: App, target: App) {
        let order = &mut self.current.dock_order;
        let Some(from) = order.iter().position(|&entry| entry == app as u8) else {
            return;
        };
        let Some(to) = order.iter().position(|&entry| entry == target as u8) else {
            return;
        };
        if from < to {
            order[from..=to].rotate_left(1);
        } else if from > to {
            order[to..=from].rotate_right(1);
        } else {
            return;
        }
        self.enqueue_save();
    }

    pub(super) fn enqueue_save(&mut self) {
        if self
            .sender
            .as_ref()
            .is_none_or(|sender| sender.send(self.current).is_err())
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
    if !metadata.is_file() || metadata.len() > 4096 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid appearance settings file",
        ));
    }
    let mut text = String::new();
    File::open(path)?.take(4096).read_to_string(&mut text)?;
    Ok(Preferences::parse(&text))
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
