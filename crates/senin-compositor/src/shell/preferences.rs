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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Preferences {
    pub reduce_motion: bool,
    pub opaque_panels: bool,
    pub high_contrast: bool,
    unpinned_apps: u8,
    dock_order: [u8; App::ALL.len()],
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            reduce_motion: false,
            opaque_panels: false,
            high_contrast: false,
            unpinned_apps: 0,
            dock_order: App::ALL.map(|app| app as u8),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Setting {
    Motion,
    Transparency,
    Contrast,
}

impl Setting {
    pub const ALL: [Self; 3] = [Self::Motion, Self::Transparency, Self::Contrast];

    pub fn label(self) -> &'static str {
        match self {
            Self::Motion => "Reduce motion",
            Self::Transparency => "Opaque panels",
            Self::Contrast => "Increase contrast",
        }
    }

    pub(super) fn enabled(self, preferences: Preferences) -> bool {
        match self {
            Self::Motion => preferences.reduce_motion,
            Self::Transparency => preferences.opaque_panels,
            Self::Contrast => preferences.high_contrast,
        }
    }

    fn toggle(self, preferences: &mut Preferences) {
        let field = match self {
            Self::Motion => &mut preferences.reduce_motion,
            Self::Transparency => &mut preferences.opaque_panels,
            Self::Contrast => &mut preferences.high_contrast,
        };
        *field = !*field;
    }
}

impl Preferences {
    fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            if key == "unpinned_apps" {
                if let Ok(value) = value.trim().parse() {
                    settings.unpinned_apps = value;
                }
                continue;
            }
            if key == "dock_order" {
                let order: Option<Vec<u8>> = value
                    .trim()
                    .split(',')
                    .map(|item| item.parse().ok())
                    .collect();
                if let Some(order) = order {
                    if let Ok(order) = <[u8; App::ALL.len()]>::try_from(order) {
                        let mut sorted = order;
                        sorted.sort_unstable();
                        if sorted == App::ALL.map(|app| app as u8) {
                            settings.dock_order = order;
                        }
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
                "reduce_motion" => settings.reduce_motion = enabled,
                "opaque_panels" => settings.opaque_panels = enabled,
                "high_contrast" => settings.high_contrast = enabled,
                _ => {}
            }
        }
        settings
    }

    fn write(self, file: &mut File) -> io::Result<()> {
        writeln!(
            file,
            "reduce_motion={}\nopaque_panels={}\nhigh_contrast={}\nunpinned_apps={}\ndock_order={}",
            self.reduce_motion,
            self.opaque_panels,
            self.high_contrast,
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
    pub save_error: bool,
    sender: Option<Sender<Preferences>>,
    results: Receiver<bool>,
    worker: Option<JoinHandle<()>>,
}

impl Store {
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

    pub fn toggle(&mut self, setting: Setting) {
        setting.toggle(&mut self.current);
        self.enqueue_save();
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

    fn enqueue_save(&mut self) {
        if self
            .sender
            .as_ref()
            .is_none_or(|sender| sender.send(self.current).is_err())
        {
            self.save_error = true;
        }
    }

    pub fn poll(&mut self) -> bool {
        let Some(failed) = self.results.try_iter().last() else {
            return false;
        };
        let changed = failed != self.save_error;
        self.save_error = failed;
        changed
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
