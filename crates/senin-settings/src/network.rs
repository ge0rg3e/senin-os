mod backend;
pub use backend::{Adapter, Field};
use backend::{Editor, Inventory, Profile};
use senin_ui::TextInput;
use std::{
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Refresh,
    Select(usize),
    Toggle(usize),
    Radio,
    Confirm,
    Cancel,
    Hardware,
    Configure,
    Back,
    AutoConnect,
    Dns(bool),
    Ip(bool),
    Input(Field),
    Save,
}

enum Reply {
    Devices(Inventory, String),
    Edit(Box<Editor>),
}

#[derive(Default)]
pub struct Network {
    pub data: Inventory,
    pub selected: usize,
    pub profile: usize,
    pub confirm: Option<Action>,
    pub editor: Option<Box<Editor>>,
    pub inputs: [TextInput; 4],
    pub status: String,
    pub error: bool,
    pub hardware: bool,
    scan: Option<JoinHandle<Inventory>>,
    next_scan: Option<Instant>,
    pending: Option<JoinHandle<Result<Reply, String>>>,
}

impl Network {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn current(&self) -> Option<&Adapter> {
        self.data.adapters.get(self.selected)
    }
    pub fn profiles(&self) -> &[Profile] {
        self.current().map_or(&[], |a| &a.profiles)
    }
    pub fn refresh(&mut self) {
        if !self.busy() && self.editor.is_none() {
            self.confirm = None;
            self.scan = None;
            self.pending = Some(thread::spawn(|| {
                Ok(Reply::Devices(backend::inventory(), String::new()))
            }));
        }
    }
    fn change(&mut self, job: impl FnOnce() -> Result<String, String> + Send + 'static) {
        self.pending = Some(thread::spawn(move || {
            let status = job()?;
            Ok(Reply::Devices(backend::inventory(), status))
        }));
    }
    fn replace(&mut self, data: Inventory) {
        let adapter = self.current().map(|d| &d.device);
        let profile = self.profiles().get(self.profile).map(|p| &p.uuid);
        let next = data
            .adapters
            .iter()
            .position(|a| Some(&a.device) == adapter);
        let selected = next.unwrap_or_default();
        self.profile = data
            .adapters
            .get(selected)
            .and_then(|d| d.profiles.iter().position(|p| Some(&p.uuid) == profile))
            .unwrap_or_default();
        if next.is_none() {
            self.hardware = false;
        }
        self.selected = selected;
        self.data = data;
    }

    pub fn poll(&mut self, visible: bool) -> bool {
        // Refresh in the background without interrupting field edits or a pending confirmation.
        if self.pending.is_none() {
            if !visible || self.editor.is_some() || self.confirm.is_some() {
                return false;
            }
            if self.scan.as_ref().is_some_and(|job| job.is_finished()) {
                self.next_scan = Some(Instant::now() + Duration::from_secs(5));
                if let Ok(data) = self.scan.take().unwrap().join() {
                    if data != self.data {
                        if self.status == self.data.warning || self.status.is_empty() {
                            self.status = data.warning.clone();
                        }
                        self.replace(data);
                        return true;
                    }
                }
            } else if self.scan.is_none() && self.next_scan.is_none_or(|t| Instant::now() >= t) {
                self.scan = Some(thread::spawn(backend::inventory));
            }
            return false;
        }
        if !self.pending.as_ref().unwrap().is_finished() {
            return false;
        }
        self.next_scan = Some(Instant::now() + Duration::from_secs(5));
        self.scan = None;
        let result = self
            .pending
            .take()
            .unwrap()
            .join()
            .unwrap_or_else(|_| Err("Network service stopped.".into()));
        self.status.clear();
        self.error = false;
        match result {
            Err(message) => {
                self.error = true;
                self.status = message;
            }
            Ok(Reply::Devices(data, message)) => {
                self.editor = None;
                self.status = if message.is_empty() {
                    data.warning.clone()
                } else {
                    message
                };
                self.replace(data);
            }
            Ok(Reply::Edit(editor)) => {
                self.editor = Some(editor);
                self.inputs = std::array::from_fn(|_| TextInput::chars(512));
            }
        }
        true
    }

    pub fn label(&self, action: Action) -> String {
        use Action::*;
        match action {
            Refresh => "Refresh",
            Radio => "Wi-Fi radio",
            Configure => "Configure",
            Hardware => "Hardware details",
            Back => "Back",
            Cancel => "Cancel",
            Confirm => {
                if self.confirm == Some(Radio) {
                    "Turn off"
                } else {
                    "Disable"
                }
            }
            Select(i) | Toggle(i) => {
                let Some(a) = self.data.adapters.get(i) else {
                    return String::new();
                };
                let op = if matches!(action, Select(_)) {
                    "Select"
                } else if a.connected() {
                    "Disable"
                } else {
                    "Enable"
                };
                return format!("{op} {} {}. {}", a.title, a.device, a.status());
            }
            Dns(true) => "Manual DNS",
            Dns(false) => "Automatic DNS",
            Ip(true) => "Manual IPv4",
            Ip(false) => "Automatic IPv4",
            AutoConnect => "Connect automatically",
            Input(field) => field.title(),
            Save => "Apply",
        }
        .into()
    }
    pub fn changed(&mut self) {
        self.status.clear();
        self.error = false;
    }
    pub fn activate(&mut self, action: Action) {
        use Action::*;
        if self.busy() {
            return;
        }
        self.changed();
        let confirmed = self.confirm.take().filter(|_| action == Confirm);
        let action = if action == Confirm {
            let Some(a) = confirmed else { return };
            a
        } else {
            action
        };
        match action {
            Refresh => self.refresh(),
            Cancel => {}
            Hardware => self.hardware = !self.hardware,
            Select(i) => {
                self.hardware = false;
                self.selected = i;
                self.profile = 0;
            }
            Radio => {
                if let Some(on) = self.data.radio {
                    if on && confirmed != Some(Radio) {
                        self.confirm = Some(Radio);
                        return;
                    }
                    self.change(move || backend::set_radio(!on));
                }
            }
            Toggle(i) => {
                let Some(a) = self.data.adapters.get(i).cloned() else {
                    return;
                };
                if a.connected() && confirmed != Some(Toggle(i)) {
                    self.confirm = Some(action);
                    return;
                }
                let p = if i == self.selected && !a.connected() {
                    a.profiles.get(self.profile).cloned()
                } else {
                    None
                };
                self.change(move || backend::toggle(&a, p.as_ref()));
            }
            Configure => {
                let Some(a) = self.current().cloned() else {
                    return;
                };
                let Some(p) = a.profiles.get(self.profile).cloned() else {
                    return;
                };
                self.pending = Some(thread::spawn(move || {
                    backend::edit(a, p).map(|e| Reply::Edit(Box::new(e)))
                }));
            }
            Back => {
                self.editor = None;
            }
            Save => {
                if let Some(e) = &self.editor {
                    match e.changes() {
                        Err(msg) => {
                            self.error = true;
                            self.status = msg;
                        }
                        Ok(changes) if changes.is_empty() => self.status = "No changes.".into(),
                        Ok(_) => {
                            let e = e.clone();
                            self.change(move || e.save());
                        }
                    }
                }
            }
            AutoConnect | Ip(_) | Dns(_) => {
                if let Some(e) = &mut self.editor {
                    match action {
                        AutoConnect => e.draft.autoconnect = !e.draft.autoconnect,
                        Ip(v) => e.draft.manual_ip = v,
                        Dns(v) => e.draft.manual_dns = v,
                        _ => unreachable!(),
                    }
                }
            }
            Input(_) | Confirm => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn adapter(device: &str) -> Adapter {
        Adapter {
            device: device.into(),
            state: 100,
            physical: true,
            profiles: vec![
                Profile {
                    uuid: "a".into(),
                    name: "First".into(),
                },
                Profile {
                    uuid: "b".into(),
                    name: "Second".into(),
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn hotplug_retains_the_selected_interface_and_profile_by_identity() {
        let mut n = Network::default();
        n.data.adapters.push(adapter("eth1"));
        n.profile = 1;
        let mut d = adapter("eth1");
        d.profiles.reverse();
        n.replace(Inventory {
            adapters: vec![adapter("eth0"), d],
            ..Default::default()
        });
        assert_eq!(n.selected, 1);
        assert_eq!(n.profile, 0);
        n.replace(Inventory::default());
        assert!(n.current().is_none());
    }
    #[test]
    fn disconnect_and_radio_require_explicit_confirmation() {
        let mut n = Network::default();
        n.data.adapters.push(adapter("eth0"));
        n.data.radio = Some(true);
        for action in [Action::Toggle(0), Action::Radio] {
            n.activate(action);
            n.activate(action);
            assert_eq!(n.confirm, Some(action));
            n.activate(Action::Cancel);
            assert!(!n.busy());
            assert!(n.confirm.is_none());
        }
    }
}
