use super::devices::{Change, Devices};
use super::mixer::{Mixer, Setting};
use senin_display::{Key, NamedKey};
use std::thread::{self, JoinHandle};
use zeroize::Zeroizing;

pub(crate) struct Quick {
    pub open: bool,
    pub keyboard: bool,
    pub timers: Option<(u8, u8)>,
    pub lock_requested: bool,
    session: bool,
    pub(super) devices: Devices,
    pub(super) mixer: Mixer,
    job: Option<JoinHandle<(Devices, bool)>>,
    failed: bool,
    pending_audio: std::collections::VecDeque<Change>,
    pub(super) selected: usize,
    prompt: Option<(String, Zeroizing<String>)>,
}

impl Quick {
    pub(crate) fn muted(&self) -> bool {
        self.devices
            .speaker
            .as_ref()
            .is_some_and(|s| s.muted || s.volume == 0)
    }

    pub(crate) fn spoken_control(&self) -> String {
        if self.prompt.is_some() {
            return "Wi-Fi password field".into();
        }
        self.rows().get(self.selected).map_or_else(
            || "Sound & network".into(),
            |(action, label)| match action {
                Change::Volume { mic: true, .. } => format!("Microphone volume. {label}"),
                Change::Volume { mic: false, .. } => format!("Speaker volume. {label}"),
                Change::AppVolume(name) => format!("{name} volume. {label}"),
                Change::AppMute(name) => format!(
                    "{} {name}",
                    if self.mixer.find(name).is_some_and(|app| app.muted) {
                        "Unmute"
                    } else {
                        "Mute"
                    }
                ),
                _ => format!("Sound & network. {label}"),
            },
        )
    }

    pub fn new(session: bool) -> Self {
        Self {
            open: false,
            keyboard: false,
            timers: None,
            lock_requested: false,
            session,
            devices: Devices::default(),
            mixer: Mixer::default(),
            job: None,
            failed: false,
            pending_audio: Default::default(),
            selected: 0,
            prompt: None,
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        self.keyboard = false;
        self.prompt = None;
        self.selected = 0;
    }

    pub fn refresh_battery(&mut self) -> bool {
        if !self.open || !self.session {
            return false;
        }
        let value = super::devices::battery();
        if self.devices.battery == value {
            return false;
        }
        self.devices.battery = value;
        true
    }

    pub fn toggle(&mut self) {
        if self.open {
            self.close()
        } else {
            self.open = true;
            self.apply(Change::Load);
        }
    }

    pub fn adjust_volume(&mut self, up: bool) {
        self.adjust_audio(false, up);
    }

    pub(in crate::shell) fn adjust_audio(&mut self, mic: bool, up: bool) {
        if let Some(level) = self.devices.audio(mic) {
            let percent = if up {
                level.volume.saturating_add(5)
            } else {
                level.volume.saturating_sub(5)
            };
            self.set_audio(mic, percent);
        }
    }

    #[cfg(test)]
    pub(super) fn set_volume(&mut self, percent: u16) {
        self.set_audio(false, percent);
    }

    pub(super) fn set_audio(&mut self, mic: bool, percent: u16) {
        if !self.session || self.prompt.is_some() {
            return;
        }
        let Some(level) = self.devices.audio_mut(mic).as_mut() else {
            return;
        };
        let percent = percent.min(100);
        if level.volume == percent {
            return;
        }
        level.volume = percent;
        self.apply(Change::Volume { mic, percent });
    }

    // Only the most recent level for each endpoint matters. Two queued
    // mute toggles on the same endpoint cancel each other.
    fn queue_audio(&mut self, action: Change) {
        match action {
            Change::Volume { mic, .. } => self.pending_audio.retain(
                |pending| !matches!(pending, Change::Volume { mic: other, .. } if *other == mic),
            ),
            Change::Mute(_) => {
                if let Some(index) = self.pending_audio.iter().position(|a| a == &action) {
                    self.pending_audio.remove(index);
                    return;
                }
            }
            _ => return,
        }
        self.pending_audio.push_back(action);
    }

    pub(super) fn change_app(&mut self, name: &str, setting: Setting) {
        if let Some(i) = self.mixer.apps.iter().position(|app| app.name == name) {
            if !self.keyboard {
                self.selected = (self.device_rows() + i) * 2
                    + usize::from(matches!(setting, Setting::Volume(_)));
            }
            self.mixer.change(name, setting);
        }
    }

    pub(in crate::shell) fn adjust_app(&mut self, name: &str, up: bool) {
        if let Some(app) = self.mixer.find(name) {
            let percent = if up {
                app.volume.saturating_add(5)
            } else {
                app.volume.saturating_sub(5)
            };
            self.change_app(name, Setting::Volume(percent.min(100)));
        }
    }

    pub fn apply(&mut self, action: Change) {
        if let Change::AppMute(name) | Change::AppVolume(name) = &action {
            if let Some(app) = self.mixer.find(name) {
                self.change_app(name, Setting::Muted(!app.muted));
            }
            return;
        }
        if let Some((lock, sleep)) = self.timers.as_mut() {
            let next = |value: u8| match value {
                0 => 1,
                1 => 5,
                5 => 10,
                10 => 15,
                15 => 30,
                30 => 60,
                _ => 0,
            };
            match action {
                Change::Lock => {
                    self.lock_requested = true;
                    self.close();
                    return;
                }
                Change::LockTimeout => {
                    *lock = next(*lock);
                    return;
                }
                Change::SleepTimeout => {
                    *sleep = next(*sleep);
                    return;
                }
                _ => {}
            }
        }
        if !self.session {
            return;
        }
        if self.job.is_some() {
            self.queue_audio(action);
            return;
        }
        if let Change::Connect(id) = &action {
            let Some(network) = self.devices.networks.iter().find(|n| n.bssid == *id) else {
                return;
            };
            if !network.security.is_empty() && network.security != "--" && self.prompt.is_none() {
                self.prompt = Some((id.clone(), Zeroizing::new(String::with_capacity(65))));
                self.selected = 0;
                self.failed = false;
                return;
            }
        }
        if let Some(index) = self.rows().iter().position(|(id, _)| id == &action) {
            self.selected = index;
        }
        let secret = self.prompt.take().map(|(_, value)| value);
        self.start_job(action, secret);
    }

    fn start_job(&mut self, action: Change, secret: Option<Zeroizing<String>>) {
        let devices = self.devices.clone();
        self.failed = false;
        self.job = Some(thread::spawn(move || {
            devices.update(action, secret.as_deref().map(String::as_str))
        }));
    }

    pub fn poll(&mut self) -> bool {
        let selected = self
            .mixer
            .apps
            .get(self.selected.saturating_sub(self.device_rows() * 2) / 2)
            .filter(|_| self.selected >= self.device_rows() * 2)
            .map(|app| app.name.clone());
        let changed = self
            .mixer
            .poll(self.open && self.session && self.prompt.is_none());
        if changed {
            if let Some(name) = selected {
                let index = self.mixer.apps.iter().position(|app| app.name == name);
                self.selected =
                    index.map_or(0, |i| 2 * (self.device_rows() + i) + self.selected % 2);
            }
            self.selected = self.selected.min(self.rows().len().saturating_sub(1));
        }
        if !self.job.as_ref().is_some_and(JoinHandle::is_finished) {
            return changed;
        }
        let (devices, success) = self.job.take().unwrap().join().unwrap_or_default();
        self.devices = devices;
        self.failed = !success;
        // A completed worker carries an older snapshot. Keep both thumbs
        // at their requested positions until the final writes finish.
        for change in &self.pending_audio {
            if let Change::Volume { mic, percent } = *change {
                if let Some(level) = self.devices.audio_mut(mic) {
                    level.volume = percent;
                }
            }
        }
        if let Some(change) = self.pending_audio.pop_front() {
            self.start_job(change, None);
        }
        self.selected = self.selected.min(self.rows().len().saturating_sub(1));
        true
    }

    pub(super) fn rows(&self) -> Vec<(Change, String)> {
        let d = &self.devices;
        if !self.session {
            return vec![];
        }
        if let Some((id, _)) = &self.prompt {
            return vec![(Change::Connect(id.clone()), "Connect".into())];
        }
        let mut rows = Vec::new();
        for mic in [false, true] {
            let Some(level) = d.audio(mic) else { continue };
            let toggle = if level.muted { "Unmute" } else { "Mute" };
            rows.push((
                Change::Mute(mic),
                if mic {
                    format!("{toggle} microphone")
                } else {
                    toggle.into()
                },
            ));
            rows.push((
                Change::Volume {
                    mic,
                    percent: level.volume,
                },
                format!("{}%", level.volume),
            ));
        }
        for app in &self.mixer.apps {
            rows.push((Change::AppMute(app.name.clone()), app.name.clone()));
            rows.push((
                Change::AppVolume(app.name.clone()),
                format!("{}%", app.volume),
            ));
        }
        if d.outputs.len() > 1 {
            for (id, name, active) in &d.outputs {
                rows.push((
                    Change::Output(*id),
                    format!("{}  {name}", if *active { "✓" } else { "Output" }),
                ));
            }
        }
        if let Some(on) = d.wifi {
            rows.push((
                Change::Radio(!on),
                if on {
                    "Turn Wi-Fi off"
                } else {
                    "Turn Wi-Fi on"
                }
                .into(),
            ));
        }
        if let Some(light) = &d.brightness {
            rows.push((
                Change::Brightness(false),
                format!("Dimmer   {}%", light.percent),
            ));
            rows.push((Change::Brightness(true), "Brighter".into()));
        }
        if let Some((lock, sleep)) = self.timers {
            let time = |n: u8| {
                if n == 0 {
                    "Never".to_owned()
                } else {
                    format!("{n} min")
                }
            };
            rows.push((Change::Lock, "Lock screen    Super+L".into()));
            rows.push((
                Change::LockTimeout,
                format!("Lock after inactivity    {}", time(lock)),
            ));
            rows.push((
                Change::SleepTimeout,
                format!("Sleep after inactivity    {}", time(sleep)),
            ));
        }
        rows.push((Change::Refresh, "Refresh devices".into()));
        for n in &d.networks {
            if !n.active {
                let security = if n.security.is_empty() || n.security == "--" {
                    "Open"
                } else {
                    &n.security
                };
                rows.push((
                    Change::Connect(n.bssid.clone()),
                    format!("{security}   {}", n.name),
                ));
            }
        }
        rows
    }

    pub(super) fn device_rows(&self) -> usize {
        if self.prompt.is_some() {
            return 0;
        }
        usize::from(self.devices.speaker.is_some()) + usize::from(self.devices.microphone.is_some())
    }

    pub(super) fn audio_rows(&self) -> usize {
        if self.prompt.is_some() {
            0
        } else {
            self.device_rows() + self.mixer.apps.len()
        }
    }

    pub(super) fn row_index(&self, index: usize) -> usize {
        // Each audio row contains two focusable controls, mute and volume.
        let audio = self.audio_rows();
        if index < 2 * audio {
            index / 2
        } else {
            index - audio
        }
    }

    pub(super) fn row_count(&self) -> usize {
        // Bounds are also queried for every pointer motion. Avoid formatting all labels here.
        if !self.session {
            return 0;
        }
        if self.prompt.is_some() {
            return 1;
        }
        let d = &self.devices;
        1 + 3 * usize::from(self.timers.is_some())
            + 2 * usize::from(d.brightness.is_some())
            + self.audio_rows()
            + if d.outputs.len() > 1 {
                d.outputs.len()
            } else {
                0
            }
            + usize::from(d.wifi.is_some())
            + d.networks.iter().filter(|n| !n.active).count()
    }

    pub(super) fn scroll(&mut self, forward: bool, visible: usize) {
        let count = self.row_count();
        if count <= visible {
            return;
        }
        let current = self.row_index(self.selected);
        let row = if forward {
            (current + 1).max(visible).min(count - 1)
        } else {
            current.saturating_sub(1)
        };
        self.selected = row + row.min(self.audio_rows());
    }

    fn step(&mut self, forward: bool) {
        let count = self.rows().len();
        if count > 0 {
            self.selected = (self.selected + if forward { 1 } else { count - 1 }) % count;
        }
    }

    pub fn key(&mut self, key: Key, shift: bool) {
        self.keyboard = true;
        if key == Key::Named(NamedKey::Escape) {
            if self.prompt.take().is_none() {
                self.close()
            }
            return;
        }
        if let Some((_, secret)) = &mut self.prompt {
            match key {
                Key::Text(c) if !c.is_control() && secret.len() + c.len_utf8() <= 64 => {
                    secret.push(c)
                }
                Key::Named(NamedKey::Backspace) => {
                    secret.pop();
                }
                Key::Named(NamedKey::Enter) => {}
                _ => return,
            }
            if key != Key::Named(NamedKey::Enter) {
                return;
            }
        }
        match key {
            Key::Named(NamedKey::Tab) => self.step(!shift),
            Key::Named(NamedKey::Up) => self.step(false),
            Key::Named(NamedKey::Down) => self.step(true),
            Key::Named(NamedKey::Left | NamedKey::Right) => {
                let up = key == Key::Named(NamedKey::Right);
                match self.rows().get(self.selected) {
                    Some((Change::AppVolume(name) | Change::AppMute(name), _)) => {
                        self.adjust_app(name, up)
                    }
                    Some((Change::Volume { mic: true, .. } | Change::Mute(true), _)) => {
                        self.adjust_audio(true, up)
                    }
                    _ => self.adjust_volume(up),
                }
            }
            Key::Named(NamedKey::Enter) | Key::Text(' ') => {
                if let Some((action, _)) = self.rows().get(self.selected) {
                    if let Change::Volume { mic, .. } = action {
                        self.apply(Change::Mute(*mic))
                    } else {
                        self.apply(action.clone())
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn title(&self) -> &str {
        self.prompt
            .as_ref()
            .and_then(|(id, _)| self.devices.networks.iter().find(|n| n.bssid == *id))
            .map_or("Sound & network", |n| &n.name)
    }

    pub(super) fn status(&self, connected: bool) -> String {
        if !self.session {
            return "Preview · System controls disabled".into();
        }
        if self.failed {
            return "Request failed · Check device or permissions".into();
        }
        if let Some((_, secret)) = &self.prompt {
            return if secret.is_empty() {
                "Password or Enter for saved network".into()
            } else {
                "•".repeat(secret.chars().count())
            };
        }
        let network = if let Some(n) = self.devices.networks.iter().find(|n| n.active) {
            &n.name
        } else if connected {
            self.devices.address.as_deref().unwrap_or("Connected")
        } else if self.devices.wifi.is_none() {
            "No Wi-Fi adapter"
        } else {
            "Offline"
        };
        if let Some(battery) = &self.devices.battery {
            return format!("{network}   {battery}");
        }
        let audio = if self.devices.speaker.is_none() && self.job.is_none() {
            "No output · "
        } else {
            ""
        };
        format!("{audio}{network}")
    }
}

#[cfg(test)]
mod tests {
    use super::super::devices::Network;
    use super::*;

    #[test]
    fn preview_cannot_start_service_calls() {
        let mut panel = Quick::new(false);
        panel.toggle();
        assert!(panel.open && panel.rows().is_empty());
        panel.key(Key::Named(NamedKey::Enter), false);
        panel.apply(Change::Radio(false));
        assert!(panel.job.is_none());
        panel.key(Key::Named(NamedKey::Escape), false);
        assert!(!panel.open);
    }

    #[test]
    fn password_is_masked_and_cancellation_drops_input() {
        let mut panel = Quick::new(true);
        panel.open = true;
        panel.devices.networks.push(Network {
            bssid: "00:11:22:33:44:55".into(),
            name: "Test Wi-Fi".into(),
            security: "WPA2".into(),
            active: false,
        });
        panel.key(Key::Named(NamedKey::Down), false);
        panel.key(Key::Named(NamedKey::Enter), false);
        assert_eq!(panel.title(), "Test Wi-Fi");
        for ch in "abc xyz".chars() {
            panel.key(Key::Text(ch), false);
        }
        panel.key(Key::Named(NamedKey::Backspace), false);
        assert_eq!(panel.status(false), "\u{2022}".repeat(6));
        assert!(panel.job.is_none());
        panel.key(Key::Named(NamedKey::Escape), false);
        assert!(panel.open && panel.prompt.is_none());
        assert_eq!(panel.title(), "Sound & network");
    }

    #[test]
    fn scrolling_and_keyboard_stay_in_bounds() {
        let mut panel = Quick::new(true);
        panel.devices.outputs = (0..12)
            .map(|id| (id, format!("Device {id}"), false))
            .collect();
        panel.scroll(true, 8);
        assert_eq!(panel.selected, 8);
        for _ in 0..15 {
            panel.scroll(true, 8);
        }
        assert_eq!(panel.selected, 12);
        panel.key(Key::Named(NamedKey::Tab), false);
        assert_eq!(panel.selected, 0);
        panel.key(Key::Named(NamedKey::Tab), true);
        assert_eq!(panel.selected, 12);
    }

    #[test]
    fn pending_audio_tracks_the_latest_target_without_replacing_network_status() {
        let mut panel = Quick::new(true);
        panel.devices.speaker = super::super::devices::pipewire("Volume: 0.75");
        let devices = panel.devices.clone();
        panel.job = Some(thread::spawn(move || (devices, true)));
        panel.set_volume(40);
        panel.adjust_volume(true);
        panel.adjust_volume(true);
        assert_eq!(
            panel.pending_audio.back(),
            Some(&Change::Volume {
                mic: false,
                percent: 50
            })
        );
        assert_eq!(panel.devices.speaker.as_ref().unwrap().volume, 50);
        assert_eq!(panel.status(true), "Connected");
        panel.set_volume(200);
        assert_eq!(
            panel.pending_audio.back(),
            Some(&Change::Volume {
                mic: false,
                percent: 100
            })
        );
        panel.set_volume(0);
        panel.adjust_volume(false);
        assert_eq!(
            panel.pending_audio.back(),
            Some(&Change::Volume {
                mic: false,
                percent: 0
            })
        );
    }

    #[test]
    fn timer_controls_only_appear_in_sessions_with_a_locker() {
        let mut panel = Quick::new(true);
        assert_eq!(panel.row_count(), 1);
        panel.timers = Some((10, 0));
        assert_eq!(panel.row_count(), 4);
        panel.apply(Change::LockTimeout);
        panel.apply(Change::SleepTimeout);
        assert_eq!(panel.timers, Some((15, 1)));
        panel.open = true;
        panel.apply(Change::Lock);
        assert!(!panel.open && panel.lock_requested);
    }

    #[test]
    fn input_changes_do_not_unmute_or_replace_pending_output() {
        let mut panel = Quick::new(true);
        panel.devices.speaker = super::super::devices::pipewire("Volume: 0.73");
        panel.devices.microphone = super::super::devices::pipewire("Volume: 0.30 [MUTED]");
        let devices = panel.devices.clone();
        panel.job = Some(thread::spawn(move || (devices, true)));
        panel.set_audio(true, 60);
        panel.set_audio(false, 80);
        panel.selected = 3;
        assert!(panel.spoken_control().contains("Microphone volume"));
        panel.key(Key::Named(NamedKey::Right), false);
        assert_eq!(panel.pending_audio.len(), 2);
        assert_eq!(
            panel.pending_audio[0],
            Change::Volume {
                mic: false,
                percent: 80
            }
        );
        assert_eq!(
            panel.pending_audio[1],
            Change::Volume {
                mic: true,
                percent: 65
            }
        );
        assert!(panel.devices.microphone.as_ref().unwrap().muted);
        panel.key(Key::Text(' '), false);
        assert_eq!(panel.pending_audio.back(), Some(&Change::Mute(true)));
        panel.key(Key::Text(' '), false);
        assert_eq!(panel.pending_audio.len(), 2);
    }

    #[test]
    fn microphone_only_uses_the_first_row() {
        let mut panel = Quick::new(true);
        panel.devices.microphone = super::super::devices::pipewire("Volume: 0.42");
        assert_eq!(panel.row_index(0), 0);
        assert_eq!(panel.row_index(1), 0);
        assert_eq!(panel.row_index(2), 1);
        assert_eq!(
            panel.rows()[1].0,
            Change::Volume {
                mic: true,
                percent: 42
            }
        );
        panel.set_audio(false, 22);
        assert!(panel.job.is_none());
    }

    #[test]
    fn volume_buttons_share_one_row() {
        let mut panel = Quick::new(true);
        panel.devices.speaker = super::super::devices::pipewire("Volume: 0.75");
        panel.devices.microphone = super::super::devices::pipewire("Volume: 0.30 [MUTED]");
        panel.devices.wifi = Some(false);
        let controls = panel.rows();
        assert_eq!(controls.len(), 6);
        assert_eq!(panel.row_count(), 4);
        assert_eq!(panel.row_index(controls.len() - 1), 3);
        assert_eq!(controls[2].1, "Unmute microphone");
        assert_eq!(controls[3].1, "30%");
        assert_eq!(panel.row_index(3), 1);
        assert_eq!(controls[4].0, Change::Radio(true));
        panel.scroll(true, 3);
        assert_eq!(panel.selected, 5);
    }
}
