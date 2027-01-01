//! Shared PipeWire mixer for Sound settings and the quick panel.
//! Resolve node IDs from a fresh graph before each batch of writes.
mod icons;
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    process::Command,
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Output,
    Input,
}

impl Direction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Output => "Output",
            Self::Input => "Input",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Id {
    Node(u64), // object.serial is not reused when a device is unplugged.
    Alsa(Direction),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub id: Id,
    pub name: String,
    pub detail: String,
    pub volume: u16,
    pub muted: bool,
    pub direction: Option<Direction>,
    pub default: bool,
    pub icon: Option<Arc<tiny_skia::Pixmap>>,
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

fn device_name(props: &Value) -> Option<String> {
    let description = props["node.description"]
        .as_str()
        .or_else(|| props["node.name"].as_str())?;
    // Avoid losing the connector at the end of long PCI controller names.
    let nick = props["node.nick"].as_str().unwrap_or(description);
    let name = if description.len() > 48 && !nick.is_empty() && nick != description {
        nick
    } else {
        description
            .strip_suffix(" Analog Stereo")
            .unwrap_or(description)
    };
    Some(if description.contains("HDMI") && !name.contains("HDMI") {
        format!("{name} (HDMI)")
    } else {
        name.to_string()
    })
}

#[derive(Default)]
struct Snapshot {
    started: Option<Instant>,
    apps: Vec<Channel>,
    devices: Vec<Channel>,
}

fn parse(data: &[u8]) -> Option<Snapshot> {
    let graph: Vec<Value> = serde_json::from_slice(data).ok()?;
    let mut groups = BTreeMap::new();
    let mut devices = vec![];
    let mut defaults = Vec::new();
    for node in graph {
        if node["type"] == "PipeWire:Interface:Metadata" {
            for entry in node["metadata"].as_array().into_iter().flatten() {
                if entry["subject"] == 0
                    && matches!(
                        entry["key"].as_str(),
                        Some("default.audio.sink" | "default.audio.source")
                    )
                {
                    if let Some(name) = entry["value"]["name"].as_str() {
                        defaults.push(name.to_owned());
                    }
                }
            }
        }
        if node["type"] != "PipeWire:Interface:Node" {
            continue;
        }
        let info = &node["info"];
        let props = &info["props"];
        let direction = match props["media.class"].as_str() {
            Some("Audio/Sink") => Some(Direction::Output),
            Some("Audio/Source" | "Audio/Source/Virtual") => Some(Direction::Input),
            Some("Stream/Output/Audio") => None,
            _ => continue,
        };
        let Some(id) = node["id"].as_u64().and_then(|v| u32::try_from(v).ok()) else {
            continue;
        };
        let level = &info["params"]["Props"][0];
        let linear = level["channelVolumes"]
            .as_array()
            .and_then(|channels| channels.iter().filter_map(Value::as_f64).reduce(f64::max))
            .or_else(|| level["volume"].as_f64());
        let Some(linear) = linear else { continue };
        let volume = (linear.cbrt() * 100.).round() as u16;
        let muted = level["mute"].as_bool().unwrap_or(false);
        let mut channel = Channel {
            id: Id::Node(props["object.serial"].as_u64().unwrap_or(id.into())),
            name: String::new(),
            detail: String::new(),
            volume,
            muted,
            direction,
            default: false,
            icon: None,
            nodes: vec![id],
        };
        if direction.is_some() {
            let Some(name) = device_name(props) else {
                continue;
            };
            channel.name = name;
            let channels = match level["channelVolumes"].as_array().map(Vec::len) {
                Some(1) => "Mono".into(),
                Some(2) => "Stereo".into(),
                Some(n) if n > 2 => format!("{n} channels"),
                _ => String::new(),
            };
            let node_name = props["node.name"].as_str().unwrap_or_default();
            let kind = if node_name.contains("bluez") {
                "Bluetooth"
            } else if node_name.contains("usb") {
                "USB"
            } else if node_name.contains("hdmi") {
                "HDMI"
            } else if node_name.contains("iec958") {
                "Digital"
            } else if node_name.contains("analog") {
                "Analog"
            } else {
                "PipeWire"
            };
            channel.detail = if channels.is_empty() {
                kind.to_string()
            } else {
                format!("{kind} · {channels}")
            };
            if let Some(rate) = info["params"]["Format"][0]["rate"]
                .as_u64()
                .filter(|r| *r > 0)
            {
                channel
                    .detail
                    .push_str(&format!(" · {} kHz", rate as f64 / 1000.));
            }
            devices.push((node_name.to_string(), channel));
        } else if let Some(name) = application(props) {
            channel.name = name.clone();
            channel.detail = [
                "application.icon-name",
                "application.id",
                "application.process.binary",
            ]
            .iter()
            .find_map(|k| props[*k].as_str().filter(|v| !v.is_empty()))
            .unwrap_or_default()
            .into();
            groups
                .entry(name)
                .and_modify(|app: &mut Channel| {
                    app.volume = app.volume.max(volume);
                    app.muted &= muted;
                    app.nodes.push(id);
                })
                .or_insert(channel);
        }
    }
    let devices = devices
        .into_iter()
        .map(|(name, mut d)| {
            d.default = defaults.contains(&name);
            d
        })
        .collect();
    Some(Snapshot {
        started: None,
        apps: groups.into_values().collect(),
        devices,
    })
}

fn run(program: &str, args: &[&str]) -> Option<Vec<u8>> {
    let output = Command::new("/usr/bin/timeout")
        .args(["-k", "1", "2", program])
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    output.status.success().then_some(output.stdout)
}

fn alsa_name(direction: Direction) -> &'static str {
    match direction {
        Direction::Input => "Capture",
        Direction::Output => "Master",
    }
}

fn alsa(direction: Direction, info: &str) -> Option<Channel> {
    let volume = info
        .split('[')
        .find_map(|s| s.split_once("%]")?.0.parse().ok())?;
    Some(Channel {
        id: Id::Alsa(direction),
        name: if direction == Direction::Input {
            "Microphone"
        } else {
            "Speakers"
        }
        .into(),
        detail: "ALSA".into(),
        volume,
        muted: info.contains("[off]"),
        direction: Some(direction),
        default: true,
        icon: None,
        nodes: vec![],
    })
}

fn read(devices: bool) -> Option<Snapshot> {
    let started = Instant::now();
    let graph = run("/usr/bin/pw-dump", &["-N"]).and_then(|data| parse(&data));
    if !devices {
        return graph;
    }
    let mut result = graph.unwrap_or_default();
    for dir in [Direction::Output, Direction::Input] {
        if result.devices.iter().any(|d| d.direction == Some(dir)) {
            continue;
        }
        if let Some(d) = run("/usr/bin/amixer", &["sget", alsa_name(dir)])
            .and_then(|b| alsa(dir, &String::from_utf8_lossy(&b)))
        {
            result.devices.push(d);
        }
    }
    result.started = Some(started);
    Some(result)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Volume(u16),
    Muted(bool),
    Default,
}

impl Setting {
    fn preview(self, channel: &mut Channel) {
        match self {
            Self::Volume(v) => channel.volume = v.min(100),
            Self::Muted(v) => channel.muted = v,
            Self::Default => channel.default = true,
        }
    }

    fn send(self, channel: &Channel) -> bool {
        if let Id::Alsa(direction) = channel.id {
            let op = match self {
                Self::Volume(v) => format!("{}%", v.min(100)),
                Self::Muted(mute) => match (direction, mute) {
                    (Direction::Input, true) => "nocap",
                    (Direction::Input, false) => "cap",
                    (_, true) => "mute",
                    (_, false) => "unmute",
                }
                .into(),
                Self::Default => return false,
            };
            return run("/usr/bin/amixer", &["sset", alsa_name(direction), &op]).is_some();
        }
        let mut ok = true;
        for node in &channel.nodes {
            let id = node.to_string();
            let result = match self {
                Self::Volume(v) => run(
                    "/usr/bin/wpctl",
                    &[
                        "set-volume",
                        "--limit",
                        "1.0",
                        &id,
                        &format!("{}%", v.min(100)),
                    ],
                ),
                Self::Muted(v) => run(
                    "/usr/bin/wpctl",
                    &["set-mute", &id, if v { "1" } else { "0" }],
                ),
                Self::Default if channel.direction.is_some() => {
                    run("/usr/bin/wpctl", &["set-default", &id])
                }
                Self::Default => return false,
            };
            ok &= result.is_some();
        }
        ok
    }
}

#[derive(Default)]
pub struct Mixer {
    pub apps: Vec<Channel>,
    pub devices: Vec<Channel>,
    pending: VecDeque<(Id, Setting)>,
    worker: Option<JoinHandle<Option<(Snapshot, bool)>>>,
    next: Option<Instant>,
    pub failed: bool,
    pub loaded: bool,
    with_devices: bool,
    last_read: Option<Instant>,
}

impl Mixer {
    pub fn with_devices() -> Self {
        Self {
            with_devices: true,
            ..Self::default()
        }
    }
    pub fn busy(&self) -> bool {
        self.worker.is_some() || !self.pending.is_empty()
    }
    pub fn find(&self, name: &str) -> Option<&Channel> {
        self.apps.iter().find(|app| app.name == name)
    }
    pub fn channel(&self, id: Id) -> Option<&Channel> {
        self.devices.iter().chain(&self.apps).find(|d| d.id == id)
    }
    /// Start of the last completed device query. A later write supersedes it.
    pub fn device_read_started(&self) -> Option<Instant> {
        self.last_read
    }

    pub fn current(&self, dir: Direction) -> Option<&Channel> {
        self.devices
            .iter()
            .find(|d| d.direction == Some(dir) && d.default)
    }
    pub fn change(&mut self, name: &str, setting: Setting) {
        if let Some(app) = self.find(name) {
            self.set(app.id, setting);
        }
    }
    fn preview(&mut self, id: Id, setting: Setting) {
        if setting == Setting::Default {
            let Some(dir) = self.channel(id).and_then(|c| c.direction) else {
                return;
            };
            for d in &mut self.devices {
                if d.direction == Some(dir) {
                    d.default = d.id == id
                }
            }
        } else if let Some(c) = self
            .devices
            .iter_mut()
            .chain(&mut self.apps)
            .find(|c| c.id == id)
        {
            setting.preview(c);
        }
    }
    pub fn set(&mut self, id: Id, setting: Setting) {
        let Some(channel) = self.channel(id) else {
            return;
        };
        if setting == Setting::Default && (channel.direction.is_none() || matches!(id, Id::Alsa(_)))
        {
            return;
        }
        self.preview(id, setting);
        self.pending.retain(|(target, old)| {
            id != *target || std::mem::discriminant(old) != std::mem::discriminant(&setting)
        });
        self.pending.push_back((id, setting));
    }

    pub fn poll(&mut self, open: bool) -> bool {
        let mut changed = false;
        if let Some(worker) = &self.worker {
            if !worker.is_finished() {
                return false;
            }
            let result = self.worker.take().unwrap().join().ok().flatten();
            let (snapshot, ok) = result.unwrap_or_default();
            let failed = !ok;
            changed = !self.loaded
                || self.failed != failed
                || self.devices != snapshot.devices
                || self.apps != snapshot.apps;
            self.failed = failed;
            self.loaded = true;
            self.last_read = snapshot.started;
            self.devices = snapshot.devices;
            self.apps = snapshot.apps;
            for (id, setting) in self.pending.clone() {
                self.preview(id, setting);
            }
        }
        if !open {
            self.next = None
        }
        if !self.pending.is_empty() || (open && self.next.is_none_or(|t| Instant::now() >= t)) {
            self.next = Some(Instant::now() + Duration::from_secs(1));
            let requests = std::mem::take(&mut self.pending);
            let devices = self.with_devices;
            let previous = self.apps.clone();
            self.worker = Some(thread::spawn(move || {
                let mut snapshot = read(devices)?;
                let mut ok = true;
                for (id, setting) in &requests {
                    let channel = snapshot
                        .devices
                        .iter()
                        .chain(&snapshot.apps)
                        .find(|c| c.id == *id);
                    ok &= channel.is_some_and(|c| setting.send(c));
                }
                if !requests.is_empty() {
                    snapshot = read(devices)?;
                }
                for app in &mut snapshot.apps {
                    app.icon = match previous
                        .iter()
                        .find(|c| c.name == app.name && c.detail == app.detail)
                    {
                        Some(prev) => prev.icon.clone(),
                        None => icons::load(&app.name, &app.detail),
                    };
                }
                Some((snapshot, ok))
            }));
        }
        changed
    }
}

#[cfg(test)]
mod tests;
