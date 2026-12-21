use std::{
    io::Write,
    process::{Command, Stdio},
};

fn connect(bssid: &str, secret: Option<&str>) -> Option<()> {
    // Feed the NetworkManager agent through a private pipe, never argv or the environment.
    let mut cmd = Command::new(NM);
    if secret.is_some_and(|s| !s.is_empty()) {
        cmd.arg("--ask");
    }
    let mut child = cmd
        .args(["-w", "25", "device", "wifi", "connect", bssid])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    if let Some(mut input) = child.stdin.take() {
        if let Some(password) = secret.filter(|s| !s.is_empty()) {
            let _ = input
                .write_all(password.as_bytes())
                .and_then(|_| input.write_all(b"\n"));
        }
    }
    child.wait().ok()?.success().then_some(())
}

const WP: &str = "/usr/bin/wpctl";
const ALSA: &str = "/usr/bin/amixer";
const NM: &str = "/usr/bin/nmcli";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Brightness(bool),
    Load,
    Refresh,
    Volume { mic: bool, percent: u16 },
    Mute(bool), // true for the microphone
    AppVolume(String),
    AppMute(String),
    Output(u32),
    Radio(bool),
    Connect(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Level {
    pub volume: u16,
    pub muted: bool,
    alsa: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Network {
    pub bssid: String,
    pub name: String,
    pub security: String,
    pub active: bool,
}

#[derive(Clone, Default)]
pub struct Devices {
    pub address: Option<String>,
    pub battery: Option<String>,
    pub brightness: Option<Backlight>,
    pub speaker: Option<Level>,
    pub microphone: Option<Level>,
    pub outputs: Vec<(u32, String, bool)>,
    pub wifi: Option<bool>,
    pub networks: Vec<Network>,
}

#[derive(Clone)]
pub struct Backlight {
    name: String,
    maximum: u32,
    pub percent: u32,
}

fn brightness() -> Option<Backlight> {
    std::fs::read_dir("/sys/class/backlight")
        .ok()?
        .flatten()
        .find_map(|device| {
            let read = |field: &str| {
                std::fs::read_to_string(device.path().join(field))
                    .ok()?
                    .trim()
                    .parse::<u32>()
                    .ok()
            };
            let maximum = read("max_brightness")?;
            if maximum == 0 {
                return None;
            }
            let current = read("brightness")?;
            Some(Backlight {
                name: device.file_name().into_string().ok()?,
                maximum,
                percent: ((u64::from(current) * 100 + u64::from(maximum) / 2) / u64::from(maximum))
                    .min(100) as u32,
            })
        })
}

pub(super) fn battery() -> Option<String> {
    std::fs::read_dir("/sys/class/power_supply")
        .ok()?
        .flatten()
        .find_map(|device| {
            let read = |field: &str| {
                std::fs::read_to_string(device.path().join(field))
                    .ok()
                    .map(|s| s.trim().to_owned())
            };
            if read("type")? != "Battery" || read("scope").as_deref() == Some("Device") {
                return None;
            }
            let capacity = read("capacity")?.parse::<u8>().ok()?;
            let state = if read("status").as_deref() == Some("Charging") {
                "Charging"
            } else {
                "Battery"
            };
            Some(format!("{state} {capacity}%"))
        })
}

fn run(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program)
        .args(args)
        .env("LC_ALL", "C.UTF-8")
        .output()
        .ok()?;
    output.status.success().then(|| {
        String::from_utf8_lossy(&output.stdout)
            .trim_end_matches(['\r', '\n'])
            .to_owned()
    })
}

pub(super) fn pipewire(text: &str) -> Option<Level> {
    let volume: f32 = text
        .strip_prefix("Volume: ")?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    Some(Level {
        volume: (volume * 100.).round() as u16,
        muted: text.contains("[MUTED]"),
        alsa: false,
    })
}

fn alsa(text: &str) -> Option<Level> {
    let volume = text
        .split('[')
        .find_map(|s| s.split_once("%]")?.0.parse().ok())?;
    Some(Level {
        volume,
        muted: text.contains("[off]"),
        alsa: true,
    })
}

fn outputs(status: &str) -> Vec<(u32, String, bool)> {
    let Some((_, sinks)) = status.split_once("Sinks:") else {
        return vec![];
    };
    sinks
        .lines()
        .skip(1)
        .take_while(|line| !line.trim_end().ends_with(':'))
        .filter_map(|line| {
            let (prefix, name) = line.split_once(". ")?;
            let id = prefix.split_whitespace().next_back()?.parse().ok()?;
            let name = name.split("[vol:").next()?.trim();
            Some((id, name.to_owned(), prefix.contains('*')))
        })
        .collect()
}

fn networks(text: &str) -> Vec<Network> {
    // IN-USE:SECURITY:BSSID:SSID with escaping disabled. SSIDs can contain colons.
    let mut list = Vec::new();
    for line in text.lines() {
        let Some((active, rest)) = line.split_once(':') else {
            continue;
        };
        let Some((security, rest)) = rest.split_once(':') else {
            continue;
        };
        let Some((bssid, name)) = rest.split_at_checked(17) else {
            continue;
        };
        let Some(name) = name.strip_prefix(':').filter(|s| !s.is_empty()) else {
            continue;
        };
        if !bssid.bytes().enumerate().all(|(i, b)| {
            if i % 3 == 2 {
                b == b':'
            } else {
                b.is_ascii_hexdigit()
            }
        }) {
            continue;
        }
        let active = active == "*";
        if !active
            && list
                .iter()
                .any(|n: &Network| n.name == name && n.security == security)
        {
            continue;
        }
        if active {
            list.retain(|n| n.name != name || n.security != security);
        }
        list.push(Network {
            bssid: bssid.into(),
            name: name.into(),
            security: security.into(),
            active,
        });
    }
    list.sort_by_key(|n| !n.active);
    list
}

fn target(mic: bool) -> &'static str {
    if mic {
        "@DEFAULT_AUDIO_SOURCE@"
    } else {
        "@DEFAULT_AUDIO_SINK@"
    }
}

fn mixer(mic: bool) -> &'static str {
    if mic {
        "Capture"
    } else {
        "Master"
    }
}

fn level(mic: bool) -> Option<Level> {
    run(WP, &["get-volume", target(mic)])
        .as_deref()
        .and_then(pipewire)
        .or_else(|| alsa(&run(ALSA, &["sget", mixer(mic)])?))
}

impl Devices {
    // Read the default endpoint at press time. The quick panel may never
    // have been opened, or a USB headset may have replaced the old sink.
    pub(super) fn hardware_key(
        key: crate::media_keys::MediaKey,
        count: u16,
    ) -> Option<(bool, Level)> {
        use crate::media_keys::MediaKey;
        let mic = matches!(key, MediaKey::Mute { mic: true });
        let current = level(mic)?;
        let mut devices = Self::default();
        *devices.audio_mut(mic) = Some(current.clone());
        match key {
            MediaKey::Mute { .. } => {
                devices.change(&Change::Mute(mic), None).then_some(())?;
            }
            MediaKey::Volume(up) => {
                let step = count.saturating_mul(5);
                let percent = if up {
                    current.volume.saturating_add(step)
                } else {
                    current.volume.saturating_sub(step)
                }
                .min(100);
                if current.volume != percent {
                    devices
                        .change(&Change::Volume { mic, percent }, None)
                        .then_some(())?;
                }
                if up && current.muted {
                    devices.change(&Change::Mute(false), None).then_some(())?;
                }
            }
            MediaKey::Playback(_) => return None,
        }
        Some((mic, level(mic)?))
    }

    pub(super) fn audio(&self, mic: bool) -> Option<&Level> {
        if mic {
            self.microphone.as_ref()
        } else {
            self.speaker.as_ref()
        }
    }

    pub(super) fn audio_mut(&mut self, mic: bool) -> &mut Option<Level> {
        if mic {
            &mut self.microphone
        } else {
            &mut self.speaker
        }
    }

    fn read(rescan: bool) -> Self {
        let speaker = level(false);
        let microphone = level(true);
        let outputs = if speaker.as_ref().is_some_and(|s| !s.alsa) {
            outputs(&run(WP, &["status"]).unwrap_or_default())
        } else {
            vec![]
        };
        let wifi = run(NM, &["-t", "-f", "TYPE", "device", "status"])
            .filter(|s| s.lines().any(|l| l == "wifi"))
            .and_then(|_| match run(NM, &["radio", "wifi"])?.as_str() {
                "enabled" => Some(true),
                "disabled" => Some(false),
                _ => None,
            });
        let networks = if wifi == Some(true) {
            networks(
                &run(
                    NM,
                    &[
                        "-w",
                        "5",
                        "-t",
                        "-e",
                        "no",
                        "-f",
                        "IN-USE,SECURITY,BSSID,SSID",
                        "device",
                        "wifi",
                        "list",
                        "--rescan",
                        if rescan { "yes" } else { "no" },
                    ],
                )
                .unwrap_or_default(),
            )
        } else {
            vec![]
        };
        Self {
            address: run(
                "/usr/sbin/ip",
                &["-o", "-4", "addr", "show", "up", "scope", "global"],
            )
            .and_then(|s| {
                let mut fields = s.lines().next()?.split_whitespace();
                let interface = fields.nth(1)?;
                let ip = fields.nth(1)?.split('/').next()?;
                Some(format!("{interface}  ·  {ip}"))
            }),
            battery: battery(),
            brightness: brightness(),
            speaker,
            microphone,
            outputs,
            wifi,
            networks,
        }
    }

    pub fn update(mut self, action: Change, secret: Option<&str>) -> (Self, bool) {
        let success = self.change(&action, secret);
        match action {
            Change::Volume { mic, .. } | Change::Mute(mic) => {
                *self.audio_mut(mic) = level(mic);
            }
            Change::Brightness(_) => self.brightness = brightness(),
            _ => self = Self::read(matches!(action, Change::Refresh | Change::Radio(true))),
        }
        (self, success)
    }

    fn change(&self, action: &Change, secret: Option<&str>) -> bool {
        match action {
            Change::Brightness(up) => {
                let Some(device) = &self.brightness else {
                    return false;
                };
                let percent = if *up {
                    (device.percent + 10).min(100)
                } else {
                    device.percent.saturating_sub(10).max(1)
                };
                let value = ((u64::from(device.maximum) * u64::from(percent) + 50) / 100).max(1);
                run(
                    "/usr/bin/busctl",
                    &[
                        "--system",
                        "--timeout=3s",
                        "--allow-interactive-authorization=no",
                        "call",
                        "org.freedesktop.login1",
                        "/org/freedesktop/login1/session/auto",
                        "org.freedesktop.login1.Session",
                        "SetBrightness",
                        "ssu",
                        "backlight",
                        &device.name,
                        &value.to_string(),
                    ],
                )
            }
            Change::AppVolume(_) | Change::AppMute(_) => return false,
            Change::Load | Change::Refresh => return true,
            Change::Volume { mic, percent } => {
                let value = format!("{}%", (*percent).min(100));
                let Some(device) = self.audio(*mic) else {
                    return false;
                };
                if device.alsa {
                    run(ALSA, &["sset", mixer(*mic), &value])
                } else {
                    run(WP, &["set-volume", target(*mic), &value])
                }
            }
            Change::Mute(mic) => match self.audio(*mic) {
                Some(level) if level.alsa => run(
                    ALSA,
                    &[
                        "sset",
                        mixer(*mic),
                        if !*mic {
                            "toggle"
                        } else if level.muted {
                            "cap"
                        } else {
                            "nocap"
                        },
                    ],
                ),
                Some(_) => run(WP, &["set-mute", target(*mic), "toggle"]),
                None => None,
            },
            Change::Output(id) => run(WP, &["set-default", &id.to_string()]),
            Change::Radio(on) => run(NM, &["radio", "wifi", if *on { "on" } else { "off" }]),
            Change::Connect(bssid) => return connect(bssid, secret).is_some(),
        }
        .is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn audio_status() {
        let speaker = pipewire("Volume: 0.53 [MUTED]").unwrap();
        assert_eq!((speaker.volume, speaker.muted), (53, true));
        assert_eq!(
            alsa("Front Left: Playback 58 [78%] [-6dB] [on]")
                .unwrap()
                .volume,
            78
        );
        assert!(alsa("no device").is_none());
        assert_eq!(
            outputs("Audio\n Sinks:\n * 41. USB Audio [vol: 0.53]\n Sources:\n 42. Mic"),
            vec![(41, "USB Audio".into(), true)]
        );
    }
    #[test]
    fn scan_preserves_names_and_prefers_active_access_point() {
        let list=networks(":WPA2:00:11:22:33:44:55:Home:5G\n*:WPA2:00:11:22:33:44:56:Home:5G\n::11:22:33:44:55:66:Cafe\n::malformed");
        assert_eq!(list.len(), 2);
        assert!(list[0].active);
        assert_eq!(list[0].name, "Home:5G");
        assert_eq!(list[1].name, "Cafe");
    }
}
