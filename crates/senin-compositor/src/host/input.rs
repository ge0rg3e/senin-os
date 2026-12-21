use super::{Desktop, Error, RustConnection};
use senin_display::{InputSettings, Setting, LAYOUTS};
use std::{path::Path, process::Command};
use x11rb::protocol::{xinput as xi, xproto::*};

const SETXKBMAP: &str = "/usr/bin/setxkbmap";

#[derive(Default)]
pub(super) struct Devices {
    started: bool,
    pub changed: bool,
    pub raw_keys: bool,
    properties: Vec<Property>,
}

struct Property {
    device: u16,
    atom: Atom,
    kind: Atom,
    setting: Setting,
    value: u8,
}

impl Property {
    fn write(&self, c: &RustConnection, value: u8) -> Result<(), Error> {
        let items = if self.setting == Setting::PointerSpeed {
            xi::XIChangePropertyAux::Data32(vec![((f32::from(value) - 5.0) / 5.0).to_bits()])
        } else {
            xi::XIChangePropertyAux::Data8(vec![value])
        };
        xi::xi_change_property(
            c,
            self.device,
            PropMode::REPLACE,
            self.atom,
            self.kind,
            1,
            &items,
        )?
        .check()?;
        Ok(())
    }
}

fn pointers(c: &RustConnection) -> Result<Vec<Property>, Error> {
    let mut props = Vec::new();
    let float = c.intern_atom(true, b"FLOAT")?.reply()?.atom;
    let devices = xi::xi_query_device(c, 0u16)?.reply()?;
    for (setting, name) in [
        (Setting::PointerSpeed, "libinput Accel Speed"),
        (Setting::NaturalScroll, "libinput Natural Scrolling Enabled"),
        (Setting::TapToClick, "libinput Tapping Enabled"),
    ] {
        let atom = c.intern_atom(true, name.as_bytes())?.reply()?.atom;
        if atom == 0 {
            continue;
        }
        for device in devices
            .infos
            .iter()
            .filter(|d| d.enabled && d.type_ == xi::DeviceType::SLAVE_POINTER)
        {
            let Ok(reply) =
                xi::xi_get_property(c, device.deviceid, false, atom, 0u32, 0, 1)?.reply()
            else {
                continue;
            };
            if reply.num_items != 1 || reply.bytes_after != 0 {
                continue;
            }
            let value = match reply.items {
                xi::XIGetPropertyItems::Data32(v)
                    if setting == Setting::PointerSpeed && reply.type_ == float =>
                {
                    ((f32::from_bits(v[0]) + 1.0) * 5.0)
                        .round()
                        .clamp(0.0, 10.0) as u8
                }
                xi::XIGetPropertyItems::Data8(v)
                    if setting != Setting::PointerSpeed
                        && reply.type_ == u32::from(AtomEnum::INTEGER) =>
                {
                    v[0]
                }
                _ => continue,
            };
            props.push(Property {
                device: device.deviceid,
                atom,
                kind: reply.type_,
                setting,
                value,
            });
        }
    }
    Ok(props)
}

pub(super) fn current_layout(c: &RustConnection, root: u32) -> Option<u8> {
    let atom = c
        .intern_atom(true, b"_XKB_RULES_NAMES")
        .ok()?
        .reply()
        .ok()?
        .atom;
    if atom == 0 {
        return None;
    }
    let names = c
        .get_property(false, root, atom, AtomEnum::STRING, 0, 256)
        .ok()?
        .reply()
        .ok()?;
    let mut parts = names.value.split(|&v| v == 0);
    let code = parts.nth(2)?;
    let variant = parts.next().unwrap_or_default();
    LAYOUTS
        .iter()
        .position(|&(_, key, v)| code == key.as_bytes() && variant == v.as_bytes())
        .map(|i| i as u8)
}

impl Devices {
    pub(super) fn apply(
        &mut self,
        c: &RustConnection,
        setting: Setting,
        value: u8,
    ) -> Result<(), Error> {
        match setting {
            Setting::Layout => {
                let (_, layout, variant) = LAYOUTS[usize::from(value)];
                if !Command::new(SETXKBMAP)
                    .args(["-layout", layout, "-variant", variant])
                    .status()?
                    .success()
                {
                    return Err("layout rejected".into());
                }
            }
            Setting::KeyRepeat => {
                let repeat = if value == 0 {
                    AutoRepeatMode::OFF
                } else {
                    AutoRepeatMode::ON
                };
                c.change_keyboard_control(
                    &ChangeKeyboardControlAux::new().auto_repeat_mode(repeat),
                )?
                .check()?;
            }
            _ => {
                let targets: Vec<_> = self
                    .properties
                    .iter()
                    .filter(|p| p.setting == setting)
                    .collect();
                if targets.is_empty() {
                    return Err("device unavailable".into());
                }
                for (i, p) in targets.iter().enumerate() {
                    if let Err(error) = p.write(c, value) {
                        for old in &targets[..i] {
                            let _ = old.write(c, old.value);
                        }
                        return Err(error);
                    }
                }
                for p in self.properties.iter_mut().filter(|p| p.setting == setting) {
                    p.value = value;
                }
            }
        }
        Ok(())
    }

    pub fn update(&mut self, c: &RustConnection, root: u32, desktop: &mut Desktop) -> bool {
        let mut refresh = false;
        if !self.started || self.changed {
            let saved = desktop.input_shell().unwrap().saved_input();
            let mut input = InputSettings::default();
            if Path::new(SETXKBMAP).is_file() {
                input.set(Setting::Layout, current_layout(c, root).unwrap_or_default());
            }
            if let Some(reply) = c.get_keyboard_control().ok().and_then(|v| v.reply().ok()) {
                input.set(
                    Setting::KeyRepeat,
                    u8::from(reply.global_auto_repeat == AutoRepeatMode::ON),
                );
            }
            if !self.started {
                match watch_devices(c, root) {
                    Ok(()) => self.raw_keys = true,
                    Err(error) => {
                        tracing::debug!(%error,"input device notifications unavailable");
                    }
                }
            }
            self.properties = pointers(c).unwrap_or_default();
            for p in &self.properties {
                if !input.supports(p.setting) {
                    input.set(p.setting, p.value);
                }
            }
            for key in Setting::INPUT {
                if saved.supports(key) && input.supports(key) {
                    let value = saved.get(key);
                    if !self.started
                        || self
                            .properties
                            .iter()
                            .any(|p| p.setting == key && p.value != value)
                    {
                        if let Err(error) = self.apply(c, key, value) {
                            tracing::warn!(%error,"could not restore input preference");
                            input.failed = true;
                            continue;
                        }
                        refresh |= key == Setting::Layout;
                        input.set(key, value);
                    }
                }
            }
            desktop.input_status = input;
            self.started = true;
            self.changed = false;
        }
        if let Some((key, value)) = desktop.input_request.take() {
            match self.apply(c, key, value) {
                Ok(()) => {
                    desktop.input_status.set(key, value);
                    desktop.input_status.failed = false;
                    desktop.input_shell().unwrap().save_input(key, value);
                    refresh |= key == Setting::Layout;
                }
                Err(error) => {
                    tracing::warn!(%error,"input change rejected");
                    desktop.input_status.failed = true;
                }
            }
        }
        refresh
    }
}

fn watch_devices(c: &RustConnection, root: u32) -> Result<(), Error> {
    xi::xi_query_version(c, 2, 1)?.reply()?;
    xi::xi_select_events(
        c,
        root,
        &[
            xi::EventMask {
                deviceid: 0,
                mask: vec![xi::XIEventMask::HIERARCHY],
            },
            xi::EventMask {
                // Observe shortcuts across X11 windows without grabbing Super from applications.
                deviceid: 1, // XIAllMasterDevices
                mask: vec![
                    xi::XIEventMask::RAW_KEY_PRESS
                        | xi::XIEventMask::RAW_KEY_RELEASE
                        | xi::XIEventMask::RAW_BUTTON_PRESS
                        | xi::XIEventMask::RAW_BUTTON_RELEASE,
                ],
            },
        ],
    )?
    .check()?;
    Ok(())
}
