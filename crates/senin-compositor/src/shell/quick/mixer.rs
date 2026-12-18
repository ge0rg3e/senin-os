//! Playback streams only. PipeWire node IDs are transient, so the UI holds
//! an application name and resolves its current nodes on the worker thread.
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    process::Command,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct App {
    pub name: String,
    pub volume: u16,
    pub muted: bool,
    nodes: Vec<u32>,
}

fn application(props: &Value) -> Option<String> {
    let name = [
        "application.name",
        "application.process.binary",
        "node.name",
    ]
    .iter()
    .filter_map(|key| props[*key].as_str())
    .map(str::trim)
    .find(|s| !s.is_empty())?;
    let name = name
        .strip_prefix("PipeWire ALSA [")
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(name);
    let name = match name {
        "Brave Browser" | "brave-browser" | "brave-origin" => "Brave",
        "discord" => "Discord",
        _ => name,
    };
    Some(name.to_string())
}

fn parse(data: &[u8]) -> Option<Vec<App>> {
    let graph: Vec<Value> = serde_json::from_slice(data).ok()?;
    let mut groups = BTreeMap::new();
    for node in graph {
        let info = &node["info"];
        let props = &info["props"];
        if node["type"] != "PipeWire:Interface:Node"
            || props["media.class"] != "Stream/Output/Audio"
        {
            continue;
        }
        let Some(id) = node["id"].as_u64().and_then(|id| u32::try_from(id).ok()) else {
            continue;
        };
        let Some(name) = application(props) else {
            continue;
        };
        let level = &info["params"]["Props"][0];
        let Some(linear) = level["channelVolumes"]
            .as_array()
            .and_then(|channels| channels.iter().filter_map(Value::as_f64).reduce(f64::max))
            .or_else(|| level["volume"].as_f64())
        else {
            continue;
        };
        // wpctl exposes cubic volume. Use the loudest channel of the group.
        let volume = (linear.cbrt() * 100.).round() as u16;
        let app = groups.entry(name.clone()).or_insert_with(|| App {
            name,
            volume,
            muted: true,
            nodes: vec![],
        });
        app.volume = app.volume.max(volume);
        app.muted &= level["mute"].as_bool().unwrap_or(false);
        app.nodes.push(id);
    }
    Some(groups.into_values().collect())
}

fn playback() -> Option<Vec<App>> {
    let out = Command::new("/usr/bin/timeout")
        .args(["-k", "1", "2", "/usr/bin/pw-dump", "-N"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse(&out.stdout)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Setting {
    Volume(u16),
    Muted(bool),
}

impl Setting {
    fn preview(self, app: &mut App) {
        match self {
            Self::Volume(v) => app.volume = v,
            Self::Muted(v) => app.muted = v,
        }
    }

    fn send(self, app: &App) -> bool {
        let (op, value) = match self {
            Self::Volume(v) => ("set-volume", format!("{v}%")),
            Self::Muted(v) => ("set-mute", u8::from(v).to_string()),
        };
        let mut ok = true;
        for node in &app.nodes {
            ok &= Command::new("/usr/bin/timeout")
                .args([
                    "-k",
                    "1",
                    "2",
                    "/usr/bin/wpctl",
                    op,
                    &node.to_string(),
                    &value,
                ])
                .output()
                .is_ok_and(|output| output.status.success());
        }
        ok
    }
}

#[derive(Default)]
pub(super) struct Mixer {
    pub apps: Vec<App>,
    pending: VecDeque<(String, Setting)>,
    worker: Option<JoinHandle<Option<Vec<App>>>>,
    next: Option<Instant>,
    pub failed: bool,
}

impl Mixer {
    pub fn find(&self, name: &str) -> Option<&App> {
        self.apps.iter().find(|app| app.name == name)
    }

    pub fn change(&mut self, name: &str, setting: Setting) {
        let Some(app) = self.apps.iter_mut().find(|app| app.name == name) else {
            return;
        };
        setting.preview(app);
        self.pending.retain(|(n, old)| {
            n != name || std::mem::discriminant(old) != std::mem::discriminant(&setting)
        });
        self.pending.push_back((name.to_owned(), setting));
    }

    pub fn poll(&mut self, open: bool) -> bool {
        let mut changed = false;
        if let Some(worker) = &self.worker {
            if !worker.is_finished() {
                return false;
            }
            let result = self.worker.take().unwrap().join().ok().flatten();
            changed = self.failed != result.is_none();
            self.failed = result.is_none();
            let mut apps = result.unwrap_or_default();
            for (name, setting) in &self.pending {
                if let Some(app) = apps.iter_mut().find(|app| app.name == *name) {
                    setting.preview(app);
                }
            }
            changed |= self.apps != apps;
            self.apps = apps;
        }
        if !open {
            self.next = None;
        }
        if !self.pending.is_empty() || (open && self.next.is_none_or(|t| Instant::now() >= t)) {
            self.next = Some(Instant::now() + Duration::from_secs(1));
            let requests = std::mem::take(&mut self.pending);
            self.worker = Some(thread::spawn(move || {
                let mut apps = playback()?;
                for (name, setting) in requests {
                    if let Some(app) = apps.iter_mut().find(|app| app.name == name) {
                        if !setting.send(app) {
                            return playback();
                        }
                        setting.preview(app);
                    }
                }
                Some(apps)
            }));
        }
        changed
    }
}
