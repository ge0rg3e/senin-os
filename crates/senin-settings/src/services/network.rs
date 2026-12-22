use super::{run, Action, Result, Row};

const NM: &str = "/usr/bin/nmcli";
const FIELDS: &str = "GENERAL.DEVICE,GENERAL.TYPE,GENERAL.STATE,GENERAL.CONNECTION,GENERAL.CON-UUID,IP4.ADDRESS,IP4.GATEWAY,IP4.DNS";

#[derive(Clone, PartialEq, Eq)]
enum Change {
    Ethernet(bool),
    Wifi(bool),
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Adapter {
    device: String,
    // Include the active profile in the service's pre-action recheck.
    profile: String,
    change: Option<Change>,
    pub fields: Vec<(&'static str, String)>,
}

impl Adapter {
    pub(super) fn apply(self) -> Result<String> {
        match self.change {
            Some(Change::Wifi(on)) => {
                run(NM, &["radio", "wifi", if on { "on" } else { "off" }])?;
            }
            Some(Change::Ethernet(connect)) => {
                let operation = if connect { "connect" } else { "disconnect" };
                run(NM, &["--wait", "15", "device", operation, &self.device])?;
            }
            None => return Err("Adapter unavailable".into()),
        }
        Ok("Network settings updated.".into())
    }
}

pub(super) fn list() -> Result<Vec<Row>> {
    let devices = run(
        NM,
        &["-t", "--escape", "no", "-f", FIELDS, "device", "show"],
    )?;
    let radio = if devices.lines().any(|line| line == "GENERAL.TYPE:wifi") {
        match run(NM, &["radio", "wifi"]).as_deref() {
            Ok("enabled") => Some(true),
            Ok("disabled") => Some(false),
            _ => None,
        }
    } else {
        None
    };
    Ok(parse(&devices, radio))
}

fn parse(devices: &str, radio: Option<bool>) -> Vec<Row> {
    devices
        .split("\n\n")
        .filter_map(|block| {
            let field = |key: &str| {
                block
                    .lines()
                    .filter_map(|line| line.split_once(':'))
                    .find(|(k, _)| *k == key)
                    .map_or("", |(_, v)| v.trim())
            };
            let device = field("GENERAL.DEVICE");
            if device.is_empty() || device.starts_with('-') || device.contains('/') {
                return None;
            }
            let state = field("GENERAL.STATE").split_whitespace().next()?;
            let (title, button, change) = match field("GENERAL.TYPE") {
                "ethernet" => match state {
                    "100" => ("Ethernet", "Disconnect", Some(Change::Ethernet(false))),
                    "30" => ("Ethernet", "Connect", Some(Change::Ethernet(true))),
                    _ => ("Ethernet", "", None),
                },
                "wifi" => match radio {
                    Some(true) => ("Wi-Fi", "Turn Off", Some(Change::Wifi(false))),
                    Some(false) => ("Wi-Fi", "Turn On", Some(Change::Wifi(true))),
                    None => ("Wi-Fi", "", None),
                },
                _ => return None,
            };
            let detail = match state {
                _ if title == "Wi-Fi" && radio == Some(false) => "Off",
                "100" => "Connected",
                "30" => "Disconnected",
                "10" => "Unmanaged",
                "20" => "Unavailable",
                "110" => "Disconnecting…",
                "120" => "Connection failed",
                "40" | "50" | "60" | "70" | "80" | "90" => "Connecting…",
                _ => "Unknown",
            };
            let mut fields = vec![("Interface", device.to_owned())];
            if state == "100" {
                for (label, key) in [
                    ("Connection", "GENERAL.CONNECTION"),
                    ("IPv4 address", "IP4.ADDRESS[1]"),
                    ("Gateway", "IP4.GATEWAY"),
                    ("DNS", "IP4.DNS[1]"),
                ] {
                    let value = field(key);
                    if !value.is_empty() && value != "--" {
                        fields.push((label, value.to_owned()));
                    }
                }
            }
            Some(Row {
                title: title.into(),
                detail: detail.into(),
                button,
                action: Action::Network(Adapter {
                    device: device.into(),
                    profile: field("GENERAL.CON-UUID").into(),
                    change,
                    fields,
                }),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_profile_names_and_only_exposes_physical_network_controls() {
        let data = "GENERAL.DEVICE:enp4s0\nGENERAL.TYPE:ethernet\nGENERAL.STATE:100 (connected)\nGENERAL.CONNECTION:Home: office\nGENERAL.CON-UUID:one\nIP4.ADDRESS[1]:192.0.2.1/24\n\nGENERAL.DEVICE:lo\nGENERAL.TYPE:loopback\nGENERAL.STATE:100 (connected)";
        let rows = parse(data, None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].button, "Disconnect");
        let fields = &rows[0].network().unwrap().fields;
        assert_eq!(fields[1].1, "Home: office");
        assert_eq!(fields[2].1, "192.0.2.1/24");
        assert!(rows[0].action != parse(&data.replace("UUID:one", "UUID:two"), None)[0].action);
    }

    #[test]
    fn wifi_switch_follows_radio_and_disconnected_ethernet_can_reconnect() {
        let data = "GENERAL.DEVICE:wlan0\nGENERAL.TYPE:wifi\nGENERAL.STATE:20 (unavailable)\n\nGENERAL.DEVICE:eth0\nGENERAL.TYPE:ethernet\nGENERAL.STATE:30 (disconnected)";
        let rows = parse(data, Some(false));
        assert_eq!(rows[0].button, "Turn On");
        assert_eq!(rows[1].button, "Connect");
        assert_eq!(parse(data, Some(true))[0].button, "Turn Off");
        assert_eq!(parse(data, None)[0].button, "");
    }
}
