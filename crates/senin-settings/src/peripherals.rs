// HID protocols, descriptors, lighting and model table adapted from
// https://github.com/ge0rg3e/openperipherals (01e1759000df6339beaa9e74eaebad493afa09cb,
// AGPL-3.0). Senin uses its own UI, worker and profiles, without the GPUI runtime.
mod hid;
pub mod keyfilter;
pub(super) use hid::{Action as Command, Fx, Kind};
use hid::{Device, Light, Stages};
use std::{
    env, fs,
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Refresh,
    Back,
    Hotplug,
    Lighting(bool),
    Select(usize),
    Slider(Slider),
    Color(u32),
    Effect(Fx),
    Speed(u8),
    Left(bool),
    Step(i32),
    Preset(u16),
    ApplyDpi,
    ApplyLight,
    Zone(Option<usize>),
    SaveZones,
    Custom,
    Keys,
    ToggleKey(&'static str),
    ResetKeys,
    SaveKeys,
    Send(Command),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Slider {
    Dpi,
    Brightness,
    Red,
    Green,
    Blue,
}

impl Kind {
    pub fn dpi(self) -> Option<(u16, u16)> {
        match self {
            Self::Mouse(_, max, ..) => Some((100, max)),
            Self::Sabre(max) => Some((50, max)),
            Self::Pulsar(vgn) => Some((50, if vgn { 26000 } else { 32000 })),
            _ => None,
        }
    }
}

#[derive(Default, Clone)]
pub struct Panel {
    pub devices: Vec<Device>,
    pub selected: usize,
    pub detail: bool,
    pub lighting: bool,
    pub status: String,
    pub message: String,
    pub light: Light,
    pub stages: Option<Stages>,
    pub zone: Option<usize>,
    shared: Light,
    zone_edits: [Option<Light>; 4],
    pub game: Option<bool>,
    pub dpi: u16,
    pub keys: Option<Vec<String>>,
    pub custom: bool,
    pub edit_keys: bool,
    pub applied: Vec<Command>,
}
impl Panel {
    fn reconcile(&mut self, devices: Vec<Device>) {
        if self.detail {
            if let Some(selected) = devices.iter().position(|d| Some(d) == self.device()) {
                self.selected = selected;
                self.devices = devices;
                return;
            }
        }
        *self = Self {
            devices,
            ..Default::default()
        };
    }

    pub fn device(&self) -> Option<&Device> {
        self.devices.get(self.selected)
    }
    fn load(&mut self) {
        let Some(d) = self.device().cloned() else {
            return;
        };
        if !d.access {
            self.message = "USB access unavailable. Reconnect the device.".into();
            return;
        }
        if let Some(id) = d.keyboard_id() {
            self.keys = keyfilter::read(&id).ok();
        }
        self.light = profile(&d);
        self.dpi = 800;
        let result = match d.kind {
            Kind::Sabre(_) => d.stages().map(|s| self.set_stages(s)),
            Kind::Keyboard(..) => {
                self.game = d.game_mode().ok();
                d.keyboard_brightness().map(|v| self.light.brightness = v)
            }
            Kind::Mouse(..) => d.mouse_status().map(|(dpi, status)| {
                self.dpi = dpi;
                self.status = status;
            }),
            Kind::Pulsar(_) => d.apply(Command::Status).map(|s| self.status = s),
            _ => Ok(()),
        };
        if let Err(e) = result {
            self.message = format!("Could not read settings: {e}")
        }
    }
    fn select_zone(&mut self, zone: Option<usize>) {
        let Some(s) = &self.stages else { return };
        if let Some(i) = self.zone {
            self.zone_edits[i] = Some(self.light)
        } else {
            self.shared = self.light
        }
        self.zone = zone;
        self.light = if let Some(i) = zone {
            self.zone_edits[i].unwrap_or_else(|| {
                let [r, g, b] = s.zones[i];
                Light {
                    color: u32::from_be_bytes([0, r, g, b]),
                    ..Light::default()
                }
            })
        } else {
            self.shared
        };
    }
    fn zone_colors(&self) -> Option<[[u8; 3]; 4]> {
        let mut colors = self.stages.as_ref()?.zones;
        if let Some(i) = self.zone {
            colors[i] = self.light.scaled()
        } else {
            colors.fill(self.light.scaled())
        }
        Some(colors)
    }
    fn set_stages(&mut self, s: Stages) {
        self.dpi = s.dpi[s.current];
        self.status = format!("Stage {}   ·   {} DPI", s.current, self.dpi);
        if self.zone.is_some() {
            self.light = self.shared
        }
        self.zone = None;
        self.zone_edits = [None; 4];
        self.stages = Some(s)
    }
    fn send(&mut self, cmd: Command) -> anyhow::Result<()> {
        use Command::*;
        let Some(d) = self.device().cloned() else {
            return Ok(());
        };
        let msg = d.apply(cmd)?;
        self.message = "Applied".into();
        match cmd {
            Light(l) => {
                if let Some(s) = &mut self.stages {
                    s.zones.fill(l.scaled());
                    self.zone_edits = [None; 4];
                }
                if save(&d, l).is_err() {
                    self.message = "Applied, but profile could not be saved.".into()
                }
            }
            Game(on) => self.game = Some(on),
            Stage(_) | Dpi(..) if matches!(d.kind, Kind::Sabre(_)) => {
                self.set_stages(d.stages()?);
            }
            Dpi(..) if matches!(d.kind, Kind::Mouse(..)) => self.status = msg,
            Hardware | Zones(_, true) => self.set_stages(d.stages()?),
            Zones(colors, false) => {
                if let Some(s) = &mut self.stages {
                    s.zones = colors
                }
            }
            _ => {
                self.applied.retain(|old| match (*old, cmd) {
                    (Option(a, _), Option(b, _)) => a != b,
                    _ => std::mem::discriminant(old) != std::mem::discriminant(&cmd),
                });
                self.applied.push(cmd);
            }
        }
        Ok(())
    }
    pub fn set_dpi(&mut self, value: i32) {
        let Some(kind) = self.device().map(|d| d.kind) else {
            return;
        };
        if let Some((lo, hi)) = kind.dpi() {
            let step = if value > 30000 && matches!(kind, Kind::Pulsar(_)) {
                100
            } else {
                50
            };
            self.dpi = (((value + step / 2) / step) * step).clamp(lo.into(), hi.into()) as u16;
        }
    }
    pub fn slider(&self, id: Slider) -> (u16, u16, u16) {
        use Slider::*;
        let [_, r, g, b] = self.light.color.to_be_bytes();
        match id {
            Dpi => {
                let (lo, hi) = self.device().and_then(|d| d.kind.dpi()).unwrap_or((0, 1));
                (self.dpi, lo, hi)
            }
            Brightness => (self.light.brightness.into(), 0, 100),
            Red => (r.into(), 0, 255),
            Green => (g.into(), 0, 255),
            Blue => (b.into(), 0, 255),
        }
    }
    pub fn adjust(&mut self, id: Slider, value: i32) {
        self.message.clear();
        let (_, lo, hi) = self.slider(id);
        let value = value.clamp(lo.into(), hi.into());
        match id {
            Slider::Dpi => self.set_dpi(value),
            Slider::Brightness => self.light.brightness = value as u8,
            channel => {
                let shift = match channel {
                    Slider::Red => 16,
                    Slider::Green => 8,
                    _ => 0,
                };
                self.light.color = (self.light.color & !(255 << shift)) | ((value as u32) << shift);
            }
        }
    }
}

fn config() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")))
}
fn name(d: &Device) -> String {
    let port = std::path::Path::new(&d.root)
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    format!("{:04x}-{:04x}-{port}.json", d.vendor, d.pid)
}
fn profile(d: &Device) -> Light {
    let Some(dir) = config() else {
        return Light::default();
    };
    let read = |path| {
        fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Light>(&b).ok())
    };
    read(dir.join("senin/peripherals").join(name(d)))
        .or_else(|| {
            let file = fs::read(dir.join("openperipherals.json")).ok()?;
            let json: serde_json::Value = serde_json::from_slice(&file).ok()?;
            let lights = &json["lighting"];
            let key = format!("{:04x}:{:04x}", d.vendor, d.pid);
            serde_json::from_value(lights["devices"][key]["light"].clone())
                .ok()
                .or_else(|| serde_json::from_value(lights["shared"].clone()).ok())
        })
        .filter(|l| {
            d.kind.effects().contains(&l.fx)
                && l.brightness <= 100
                && (1..=4).contains(&l.speed)
                && l.color <= 0xffffff
        })
        .unwrap_or_default()
}
fn save(d: &Device, l: Light) -> anyhow::Result<()> {
    let dir = config()
        .ok_or_else(|| anyhow::anyhow!("No config directory"))?
        .join("senin/peripherals");
    fs::create_dir_all(&dir)?;
    let dest = dir.join(name(d));
    let tmp = dest.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, serde_json::to_vec(&l)?)?;
    fs::rename(tmp, dest)?;
    Ok(())
}

#[derive(Default)]
pub struct Peripherals {
    pub panel: Panel,
    worker: Option<Receiver<Panel>>,
    pending: bool,
}
impl Peripherals {
    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.worker else { return false };
        match rx.try_recv() {
            Ok(panel) => self.panel = panel,
            Err(TryRecvError::Empty) => return false,
            Err(_) => self.panel.message = "Device operation failed. Reopen the device.".into(),
        }
        self.worker = None;
        if std::mem::take(&mut self.pending) {
            self.activate(Action::Hotplug);
        }
        true
    }
    pub fn activate(&mut self, a: Action) {
        if self.busy() {
            self.pending |= a == Action::Hotplug;
            return;
        }
        let p = &mut self.panel;
        if a != Action::Hotplug {
            p.message.clear();
        }
        use Action::*;
        let cmd = match a {
            Custom => {
                p.custom = !p.custom;
                return;
            }
            Keys => {
                p.edit_keys = !p.edit_keys;
                return;
            }
            ToggleKey(key) => {
                if let Some(keys) = &mut p.keys {
                    if keys.iter().any(|k| k == key) {
                        keys.retain(|k| k != key)
                    } else {
                        keys.push(key.into())
                    }
                }
                return;
            }
            ResetKeys => {
                if let Some(keys) = &mut p.keys {
                    keys.clear()
                }
                return;
            }
            Lighting(on) => {
                p.lighting = on;
                return;
            }
            Back => {
                p.detail = false;
                return;
            }
            SaveKeys | Refresh | Hotplug | Select(_) => None,
            Slider(_) => return,
            Effect(fx) => {
                if fx == Fx::Stars && matches!(p.device().map(|d| d.kind), Some(Kind::Keyboard(..)))
                {
                    p.light.speed = p.light.speed.min(3);
                }
                p.light.fx = fx;
                return;
            }
            Color(rgb) => {
                p.light.color = rgb;
                return;
            }
            Speed(n) => {
                p.light.speed = n;
                return;
            }
            Left(left) => {
                p.light.left = left;
                return;
            }
            Step(delta) => {
                p.set_dpi(i32::from(p.dpi) + delta);
                return;
            }
            Preset(value) => {
                p.set_dpi(value.into());
                return;
            }
            ApplyDpi => Some(Command::Dpi(p.dpi, p.stages.as_ref().map(|s| s.current))),
            Zone(zone) => {
                p.select_zone(zone);
                return;
            }
            ApplyLight if p.zone.is_none() => Some(Command::Light(p.light)),
            ApplyLight | SaveZones => {
                let Some(colors) = p.zone_colors() else {
                    return;
                };
                Some(Command::Zones(colors, a == SaveZones))
            }
            Send(cmd) => Some(cmd),
        };
        let mut next = p.clone();
        let (tx, rx) = mpsc::channel();
        self.worker = Some(rx);
        std::thread::spawn(move || {
            if a == SaveKeys {
                if let (Some(id), Some(keys)) =
                    (next.device().and_then(Device::keyboard_id), &next.keys)
                {
                    next.message = match keyfilter::save(&id, keys) {
                        Ok(()) => "Keyboard settings saved".into(),
                        Err(e) => format!("{e}"),
                    };
                }
            } else if let Some(cmd) = cmd {
                if let Err(e) = next.send(cmd) {
                    next.message = format!("Could not apply: {e}")
                }
            } else {
                if a == Hotplug {
                    next.reconcile(hid::scan());
                } else if a == Refresh {
                    next = Panel {
                        devices: hid::scan(),
                        ..Default::default()
                    };
                } else {
                    let selected = if let Select(i) = a { i } else { next.selected };
                    next = Panel {
                        devices: next.devices,
                        selected,
                        detail: true,

                        ..Default::default()
                    };
                    next.load();
                }
            }
            let _ = tx.send(next);
        });
    }
}

// Wake the event loop only on HID node changes, including seat ACL changes.
pub fn watch(mut notify: impl FnMut() -> bool + Send + 'static) -> rustix::io::Result<()> {
    use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
    let fd = inotify::init(CreateFlags::CLOEXEC)?;
    inotify::add_watch(
        &fd,
        "/dev",
        WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::ATTRIB
            | WatchFlags::MOVED_TO
            | WatchFlags::MOVED_FROM,
    )?;
    std::thread::spawn(move || {
        let mut buf = [std::mem::MaybeUninit::uninit(); 4096];
        let mut reader = inotify::Reader::new(fd, &mut buf);
        while let Ok(event) = reader.next() {
            if event
                .file_name()
                .is_some_and(|s| s.to_bytes().starts_with(b"hidraw"))
            {
                std::thread::sleep(std::time::Duration::from_millis(100));
                if !notify() {
                    break;
                }
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn panel(kind: Kind) -> Panel {
        Panel {
            devices: vec![Device {
                name: "Test device".into(),
                product: String::new(),
                root: String::new(),
                path: String::new(),
                kind,
                pid: 0,
                vendor: 0,
                access: true,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn dpi_respects_sensor_ranges_and_steps() {
        let mut p = panel(Kind::Sabre(6400));
        for (requested, expected) in [(-20, 50), (819, 800), (831, 850), (25000, 6400)] {
            p.set_dpi(requested);
            assert_eq!(p.dpi, expected);
        }
        let mut p = panel(Kind::Pulsar(false));
        p.set_dpi(30050);
        assert_eq!(p.dpi, 30100);
        p.set_dpi(29950);
        assert_eq!(p.dpi, 29950);
        let mut p = panel(Kind::Mouse(0, 35000, true, true, true));
        p.set_dpi(0);
        assert_eq!(p.dpi, 100);
    }

    #[test]
    fn color_and_key_edits_do_not_start_hardware_operations() {
        let mut state = Peripherals {
            panel: panel(Kind::Keyboard(2, 63, true)),
            ..Default::default()
        };
        state.panel.keys = Some(vec![]);
        state.activate(Action::ToggleKey("mute"));
        assert_eq!(state.panel.keys.as_ref().unwrap(), &["mute"]);
        state.activate(Action::ToggleKey("mute"));
        assert!(state.panel.keys.as_ref().unwrap().is_empty());
        state.activate(Action::Color(0x123456));
        state.panel.adjust(Slider::Green, 170);
        state.panel.adjust(Slider::Brightness, 200);
        assert_eq!(state.panel.light.color, 0x12aa56);
        assert_eq!(state.panel.light.brightness, 100);
        assert!(!state.busy());
    }

    #[test]
    fn zone_selection_is_local_and_preserves_other_colors() {
        let mut p = panel(Kind::Sabre(10000));
        p.set_stages(Stages {
            dpi: [800; 6],
            current: 1,
            mask: 2,
            zones: [[10, 20, 30]; 4],
        });
        p.select_zone(Some(1));
        assert_eq!(p.light.scaled(), [10, 20, 30]);
        p.light.color = 0xff0000;
        let mut expected = [[10, 20, 30]; 4];
        expected[1] = [255, 0, 0];
        assert_eq!(p.zone_colors(), Some(expected));
        p.select_zone(None);
        assert_eq!(p.zone_colors(), Some([[255; 3]; 4]));
    }
    #[test]
    fn hotplug_preserves_edits_until_the_selected_device_is_removed() {
        let mut p = panel(Kind::Sabre(10000));
        p.detail = true;
        p.dpi = 1200;
        let mut devices = panel(Kind::Keyboard(2, 63, true)).devices;
        devices.extend(p.devices.clone());
        p.reconcile(devices.clone());
        assert!(p.detail && p.selected == 1 && p.dpi == 1200);
        devices.pop();
        p.reconcile(devices);
        assert!(!p.detail);
    }

    #[test]
    fn overview_and_detail_never_share_input_targets() {
        use crate::{
            view::{Layout, Page, Target},
            App, Configure, Setting,
        };
        let mut app = App::new();
        app.page = Page::Input;
        app.settings.available = true;
        let mut input = senin_display::InputSettings::default();
        for setting in Setting::INPUT {
            input.set(setting, input.get(setting))
        }
        app.settings.input = Some(input);
        app.peripherals.panel = panel(Kind::Keyboard(2, 63, true));
        let second = panel(Kind::Sabre(10000)).devices.remove(0);
        app.peripherals.panel.devices.push(second);
        for width in [460, 707] {
            let config = Configure {
                width,
                height: 527,
                serial: 1,
            };
            let layout = Layout::new(&app, config);
            assert_eq!(layout.controls.len(), 2 + 4);
            assert!(!layout
                .controls
                .iter()
                .any(|(t, _)| matches!(t, Target::Value(Setting::KeyRepeat, _))));
            for &(target, _) in &layout.controls {
                app.pane_scroll = layout.reveal_control(target);
                let scrolled = Layout::new(&app, config);
                let bounds = scrolled
                    .controls
                    .iter()
                    .find(|(t, _)| *t == target)
                    .unwrap()
                    .1;
                let center = (bounds.x + bounds.w / 2., bounds.y + bounds.h / 2.);
                assert!(center.1 < 527. && scrolled.hit(center) == Some(target));
            }
            app.pane_scroll = 0;
            app.peripherals.panel.detail = true;
            app.peripherals.activate(Action::Lighting(true));
            let detail = Layout::new(&app, config);
            assert!(detail
                .controls
                .iter()
                .any(|(t, _)| *t == Target::Select(crate::select::Choice::Effect)));
            assert!(!detail.controls.iter().any(|(t, _)| matches!(
                t,
                Target::Value(..) | Target::Select(crate::select::Choice::Input(_))
            )));
            app.peripherals.activate(Action::Back);
            let back = Layout::new(&app, config);
            assert_eq!(back.controls.len(), layout.controls.len());
        }
    }

    #[test]
    fn device_controls_follow_capabilities() {
        use crate::{
            view::{Layout, Page, Target},
            App, Configure,
        };
        let mut app = App::new();
        app.page = Page::Input;
        app.settings.available = true;
        for kind in [
            Kind::Keyboard(2, 63, true),
            Kind::Pulsar(false),
            Kind::Mouse(0, 35000, true, true, true),
            Kind::G213,
        ] {
            app.peripherals.panel = panel(kind);
            app.peripherals.panel.detail = true;
            for width in [460, 707] {
                let layout = Layout::new(
                    &app,
                    Configure {
                        width,
                        height: 527,
                        serial: 1,
                    },
                );
                let has = |a: Action| {
                    layout
                        .controls
                        .iter()
                        .any(|(t, _)| *t == Target::Peripheral(a))
                };
                assert_eq!(has(Action::ApplyDpi), kind.dpi().is_some());
                assert_eq!(has(Action::Lighting(true)), !kind.effects().is_empty());
                assert_eq!(
                    has(Action::Send(Command::Game(true))),
                    matches!(kind, Kind::Keyboard(..))
                );
                assert_eq!(
                    has(Action::Send(Command::Option(171, 1))),
                    matches!(kind, Kind::Pulsar(_))
                );
                for (_, r) in &layout.controls {
                    assert!(r.x >= 0. && r.w > 0. && r.x + r.w <= width as f32);
                }
            }
        }
    }

    #[test]
    #[ignore = "Reads supported USB peripherals without applying any settings"]
    fn read_connected_devices() {
        let devices = hid::scan();
        assert!(!devices.is_empty());
        for selected in 0..devices.len() {
            let mut p = Panel {
                devices: devices.clone(),
                selected,
                ..Default::default()
            };
            p.load();
            let d = p.device().unwrap();
            println!(
                "{}: {} brightness={} game={:?} keys={:?}",
                d.name, p.status, p.light.brightness, p.game, p.keys
            );
            assert!(p.message.is_empty(), "{}", p.message);
        }
    }
}
