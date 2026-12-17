use crate::view::Page;
use std::{
    process::Command,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};
mod audio;
mod bluetooth;
mod defaults;
mod printers;
mod storage;
mod users;
#[cfg(test)]
pub(super) use defaults::handlers;
pub(super) use defaults::TYPES;
#[cfg(test)]
pub(super) use storage::parse as parse_drives;
pub(super) use users::account_task;

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, PartialEq, Eq)]
enum Action {
    Audio(audio::Device, &'static str, u16),
    Level(audio::Device, u8),
    AddUser,
    Password(u32, String),
    Handler(usize, String),
    DefaultPrinter(String),
    Bluetooth(&'static str, String),
    Storage {
        operation: &'static str,
        device: String,
        identity: String,
    },
}

pub(super) struct Row {
    pub title: String,
    pub detail: String,
    pub button: &'static str,
    action: Action,
}

impl Row {
    pub fn handler(&self) -> Option<(usize, &str)> {
        match &self.action {
            Action::Handler(kind, id) => Some((*kind, id.trim_end_matches(".desktop"))),
            _ => None,
        }
    }

    pub fn shares_drive(&self, other: &Self) -> bool {
        matches!((&self.action, &other.action),
            (Action::Storage { operation: "mount", identity, .. },
             Action::Storage { operation: "power-off", identity: drive, .. }) if identity == drive)
    }
}

fn run(program: &str, args: &[&str]) -> Result<String> {
    let out = Command::new("/usr/bin/timeout")
        .args(["-k", "2", "25", program])
        .args(args)
        .env("LC_ALL", "C.UTF-8")
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout)
            .trim_end_matches('\n')
            .to_owned());
    }
    let error = String::from_utf8_lossy(&out.stderr);
    Err(error
        .lines()
        .next()
        .unwrap_or("The request failed or timed out")
        .chars()
        .take(180)
        .collect())
}

fn list(page: Page) -> Result<Vec<Row>> {
    match page {
        Page::Sound => Ok(audio::list()),
        Page::Bluetooth => bluetooth::list(),
        Page::Printers => printers::list(),
        Page::Defaults => defaults::list(),
        Page::Storage => storage::list(),
        Page::Users => users::list(),
        _ => Ok(Vec::new()),
    }
}

// Volume is chosen after enumeration. Recheck that the same device still exists,
// without requiring a dynamically chosen level to equal the mute command.
fn matches_device_or_action(current: &Action, requested: &Action) -> bool {
    match (current, requested) {
        (Action::Audio(device, ..), Action::Level(target, percent)) => {
            device == target && *percent <= 100
        }
        (Action::Audio(device, op, _), Action::Audio(target, task, _)) => {
            device == target && op == task
        }
        _ => current == requested,
    }
}
#[test]
fn volume_requires_a_matching_device() {
    use audio::Device::Alsa;
    let playback = Action::Audio(Alsa("Master"), "toggle", 65);
    assert!(matches_device_or_action(
        &playback,
        &Action::Level(Alsa("Master"), 35)
    ));
    assert!(!matches_device_or_action(
        &playback,
        &Action::Level(Alsa("Capture"), 35)
    ));
    assert!(!matches_device_or_action(
        &playback,
        &Action::Level(Alsa("Master"), 105)
    ));
}

fn perform(page: Page, action: Action) -> Result<String> {
    if std::env::var_os("SENIN_SESSION").is_none() {
        return Err("This action requires a desktop session".into());
    }
    if !list(page)?
        .iter()
        .any(|row| matches_device_or_action(&row.action, &action))
    {
        return Err("The list changed. Refresh and try again.".into());
    }
    match action {
        Action::Level(target, value) => audio::apply(target, &format!("{value}%")),
        Action::Audio(target, op, _) => audio::apply(target, op),
        Action::AddUser | Action::Password(..) => users::open(action),
        Action::Handler(kind, id) => defaults::apply(kind, &id),
        Action::DefaultPrinter(name) => {
            run("/usr/bin/lpoptions", &["-d", &name])?;
            Ok("Default printer saved".into())
        }
        Action::Bluetooth(operation, id) => bluetooth::apply(operation, &id),
        Action::Storage {
            operation, device, ..
        } => {
            run(
                "/usr/bin/udisksctl",
                &[operation, "--no-user-interaction", "-b", &device],
            )?;
            Ok(match operation {
                "power-off" => "Drive ejected. It is safe to disconnect.",
                "mount" => "Volume mounted.",
                _ => "Volume unmounted. Eject the drive before disconnecting.",
            }
            .into())
        }
    }
}

struct Response {
    rows: Result<Vec<Row>>,
    status: String,
}

#[derive(Default)]
pub(super) struct Services {
    pub rows: Vec<Row>,
    pub offset: usize,
    pub status: String,
    pending: Option<Receiver<Response>>,
    pub unavailable: bool,
    pub confirm: Option<usize>,
    pub expanded: Option<usize>,
}

impl Services {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn activate(&mut self, page: Page, index: Option<usize>) {
        if self.busy() {
            return;
        }
        if page != Page::Sound && index.is_some() && self.confirm != index {
            self.confirm = index;
            return;
        }
        let action = index
            .and_then(|i| self.rows.get(i))
            .map(|row| row.action.clone());
        self.start(page, action);
    }

    pub fn volume(&self, index: usize) -> Option<u16> {
        if let Action::Audio(_, _, level) = self.rows.get(index)?.action {
            Some(level)
        } else {
            None
        }
    }

    pub fn set_volume(&mut self, index: usize, level: u8) {
        if let Some(Action::Audio(device, ..)) = self.rows.get(index).map(|r| &r.action) {
            self.start(Page::Sound, Some(Action::Level(*device, level.min(100))));
        }
    }

    fn start(&mut self, page: Page, action: Option<Action>) {
        self.confirm = None;
        self.offset = 0;
        self.expanded = None;
        self.unavailable = false;
        self.status.clear();
        self.rows.clear();
        let (sender, receiver) = mpsc::channel();
        self.pending = Some(receiver);
        thread::spawn(move || {
            let status = action
                .map(|op| perform(page, op).unwrap_or_else(|e| e))
                .unwrap_or_default();
            let _ = sender.send(Response {
                rows: list(page),
                status,
            });
        });
    }

    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.pending else {
            return false;
        };
        match rx.try_recv() {
            Ok(Response {
                rows: Ok(rows),
                status,
            }) => {
                self.rows = rows;
                self.status = status;
            }
            Err(TryRecvError::Empty) => return false,
            Ok(Response {
                rows: Err(message), ..
            }) => {
                self.status = message;
                self.unavailable = true;
            }
            Err(TryRecvError::Disconnected) => {
                self.status = "Service unavailable".into();
                self.unavailable = true;
            }
        }
        self.pending = None;
        true
    }
}
