use crate::services::run;
use std::{
    fs,
    net::{IpAddr, Ipv4Addr},
};

const NM: &str = "/usr/bin/nmcli";
const FIELDS: &str = "GENERAL.DEVICE,GENERAL.TYPE,GENERAL.STATE,GENERAL.CONNECTION,GENERAL.CON-UUID,GENERAL.HWADDR,GENERAL.MTU,GENERAL.DRIVER,GENERAL.PRODUCT,GENERAL.AUTOCONNECT,CONNECTIONS.AVAILABLE-CONNECTIONS,IP4.ADDRESS,IP4.GATEWAY,IP4.DNS,IP6.ADDRESS,IP6.GATEWAY,IP6.DNS";
const PROFILE: &str = "connection.autoconnect,ipv4.method,ipv4.addresses,ipv4.gateway,ipv4.dns,ipv4.ignore-auto-dns,ipv6.method,ipv6.dns,ipv6.ignore-auto-dns";
type Result<T> = std::result::Result<T, String>;

fn field<'a>(block: &'a str, key: &str) -> &'a str {
    block
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(k, _)| *k == key)
        .map_or("", |(_, v)| v.trim())
}

fn valid_device(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && !matches!(name, "." | "..")
        && !name.contains(['/', ':'])
        && !name.chars().any(char::is_whitespace)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub uuid: String,
    pub name: String,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Adapter {
    pub device: String,
    pub kind: String,
    pub title: String,
    pub state: u16,
    pub active: String,
    pub mac: String,
    pub profiles: Vec<Profile>,
    pub details: Vec<(&'static str, String)>,
    pub hardware: Vec<(&'static str, String)>,
    pub enabled: bool,
    pub physical: bool,
}

impl Adapter {
    pub fn connected(&self) -> bool {
        self.state == 100
    }
    pub fn status(&self) -> &'static str {
        match self.state {
            100 => "Connected",
            30 if !self.enabled => "Disabled",
            30 => "Disconnected",
            10 => "Unmanaged",
            20 => "Unavailable",
            110 => "Disconnecting…",
            120 => "Connection failed",
            40..=90 => "Connecting…",
            _ => "System interface",
        }
    }
    pub fn toggleable(&self) -> bool {
        self.physical && matches!(self.state, 30 | 100 | 120)
    }
    pub fn configurable(&self) -> bool {
        self.state > 10 && self.kind != "loopback" && !self.profiles.is_empty()
    }
    fn mtu_key(&self) -> Option<&'static str> {
        match self.kind.as_str() {
            "ethernet" => Some("802-3-ethernet.mtu"),
            "wifi" => Some("802-11-wireless.mtu"),
            _ => None,
        }
    }
}

#[derive(Default, PartialEq, Eq)]
pub struct Inventory {
    pub adapters: Vec<Adapter>,
    pub radio: Option<bool>,
    pub warning: String,
}

fn parse(data: &str) -> Vec<Adapter> {
    data.split("\n\n")
        .filter_map(|block| {
            let get = |key| field(block, key);
            let device = get("GENERAL.DEVICE");
            if !valid_device(device) {
                return None;
            }
            let kind = get("GENERAL.TYPE");
            let title = match kind {
                "ethernet" => "Ethernet",
                "wifi" => "Wi-Fi",
                "loopback" => "Loopback",
                "bridge" => "Bridge",
                "vlan" => "VLAN",
                "wireguard" => "WireGuard",
                "bond" => "Bond",
                "tun" => "Tunnel",
                "vpn" => "VPN",
                "gsm" | "cdma" => "Mobile broadband",
                "bt" => "Bluetooth",
                "wifi-p2p" => "Wi-Fi Direct",
                "veth" => "Virtual Ethernet",
                "dummy" => "Virtual interface",
                "infiniband" => "InfiniBand",
                "" | "generic" => "Network interface",
                other => other,
            };
            let state = get("GENERAL.STATE")
                .split_whitespace()
                .next()?
                .parse()
                .ok()?;
            let active = get("GENERAL.CON-UUID");
            let mut profiles = vec![];
            if !active.is_empty() && active != "--" {
                profiles.push(Profile {
                    uuid: active.into(),
                    name: get("GENERAL.CONNECTION").into(),
                });
            }
            let mut details = vec![];
            for (k, v) in block.lines().filter_map(|line| line.split_once(':')) {
                if v.is_empty() || v == "--" {
                    continue;
                }
                if k.starts_with("CONNECTIONS.AVAILABLE-CONNECTIONS[") {
                    if let Some((uuid, name)) = v.split_once(" | ") {
                        if uuid != active && !uuid.is_empty() {
                            profiles.push(Profile {
                                uuid: uuid.into(),
                                name: name.into(),
                            });
                        }
                    }
                }
            }
            let mut hardware = vec![];
            for (key, label) in [
                ("IP4.ADDRESS", "IPv4 address"),
                ("IP4.GATEWAY", "Gateway"),
                ("IP4.DNS", "DNS server"),
                ("IP6.ADDRESS", "IPv6 address"),
                ("IP6.GATEWAY", "IPv6 gateway"),
                ("IP6.DNS", "IPv6 DNS"),
                ("GENERAL.HWADDR", "MAC address"),
                ("GENERAL.MTU", "MTU"),
                ("GENERAL.DRIVER", "Driver"),
                ("GENERAL.PRODUCT", "Hardware"),
            ] {
                for (k, v) in block.lines().filter_map(|line| line.split_once(':')) {
                    if k.split('[').next() == Some(key) && !v.is_empty() && v != "--" {
                        if key.starts_with("GENERAL.") {
                            hardware.push((label, v.into()));
                        } else {
                            details.push((label, v.into()));
                        }
                    }
                }
            }
            Some(Adapter {
                device: device.into(),
                kind: kind.into(),
                title: title.into(),
                state,
                mac: get("GENERAL.HWADDR").into(),
                active: active.into(),
                profiles,
                details,
                hardware,
                enabled: state == 100 || get("GENERAL.AUTOCONNECT") != "no",
                physical: matches!(kind, "ethernet" | "wifi" | "gsm" | "cdma" | "infiniband"),
            })
        })
        .collect()
}

fn devices() -> Result<Vec<Adapter>> {
    let output = run(
        NM,
        &["-t", "--escape", "no", "-f", FIELDS, "device", "show"],
    )?;
    let mut list = parse(&output);
    for a in &mut list {
        // NetworkManager can classify software devices as Ethernet. Disconnecting
        // a software device can remove it, so only expose physical switches.
        let path = std::path::Path::new("/sys/class/net").join(&a.device);
        if path.exists() && !path.join("device").exists() && a.kind == "ethernet" {
            a.physical = false;
        }
        if a.kind == "ethernet" && a.connected() {
            if let Some(speed) = fs::read_to_string(path.join("speed"))
                .ok()
                .and_then(|v| v.trim().parse::<u32>().ok())
                .filter(|v| *v > 0)
            {
                a.hardware
                    .insert(0, ("Link speed", format!("{speed} Mbps")));
            }
        }
    }
    Ok(list)
}

fn radio() -> Option<bool> {
    match run(NM, &["radio", "wifi"]).as_deref() {
        Ok("enabled") => Some(true),
        Ok("disabled") => Some(false),
        _ => None,
    }
}

pub fn inventory() -> Inventory {
    let mut out = Inventory::default();
    match devices() {
        Ok(list) => out.adapters = list,
        Err(_) => out.warning = "NetworkManager unavailable. Showing system interfaces.".into(),
    }
    // Include kernel interfaces that NetworkManager does not enumerate.
    for entry in fs::read_dir("/sys/class/net")
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        if out.adapters.iter().any(|d| d.device == name) {
            continue;
        }
        let details = [
            ("operstate", "Link"),
            ("address", "MAC address"),
            ("mtu", "MTU"),
        ]
        .into_iter()
        .filter_map(|(file, label)| {
            Some((
                label,
                fs::read_to_string(entry.path().join(file))
                    .ok()?
                    .trim()
                    .into(),
            ))
        })
        .collect();
        out.adapters.push(Adapter {
            device: name,
            title: "System interface".into(),
            details,
            ..Default::default()
        });
    }
    if out.adapters.iter().any(|d| d.kind == "wifi") {
        out.radio = radio();
    }
    out.adapters
        .sort_by_key(|d| (!d.physical, !d.connected(), d.kind == "loopback"));
    out
}

fn verify(a: &Adapter, profile: Option<&Profile>) -> Result<()> {
    let matches = devices()?.into_iter().any(|d| {
        d.device == a.device
            && d.kind == a.kind
            && d.mac == a.mac
            && d.active == a.active
            && d.state == a.state
            && d.enabled == a.enabled
            && d.physical == a.physical
            && profile.is_none_or(|p| d.profiles.contains(p))
    });
    if matches {
        Ok(())
    } else {
        Err("Adapter changed. Refresh and try again.".into())
    }
}

fn session() -> Result<()> {
    std::env::var_os("SENIN_SESSION")
        .map(|_| ())
        .ok_or_else(|| "A desktop session is required.".into())
}

pub fn set_radio(on: bool) -> Result<String> {
    session()?;
    if radio() != Some(!on) {
        return Err("Wi-Fi state changed. Refresh and try again.".into());
    }
    run(NM, &["radio", "wifi", if on { "on" } else { "off" }])?;
    Ok(String::new())
}

pub fn toggle(a: &Adapter, preferred: Option<&Profile>) -> Result<String> {
    session()?;
    verify(a, preferred)?;
    if !a.toggleable() {
        return Err("This interface is managed by the system.".into());
    }
    if a.connected() {
        run(NM, &["--wait", "15", "device", "disconnect", &a.device])?;
    } else if let Some(p) = preferred {
        run(
            NM,
            &[
                "--wait",
                "15",
                "connection",
                "up",
                "uuid",
                &p.uuid,
                "ifname",
                &a.device,
            ],
        )?;
    } else {
        run(NM, &["--wait", "15", "device", "connect", &a.device])?;
    }
    Ok(String::new())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    Dns,
    Address,
    Gateway,
    Mtu,
}
impl Field {
    pub const ALL: [Self; 4] = [Self::Dns, Self::Address, Self::Gateway, Self::Mtu];
    pub fn title(self) -> &'static str {
        match self {
            Self::Dns => "DNS servers",
            Self::Address => "Address / prefix",
            Self::Gateway => "Gateway",
            Self::Mtu => "MTU",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Self::Dns => "1.1.1.1, 1.0.0.1",
            Self::Address => "192.168.1.20/24",
            Self::Gateway => "Optional",
            Self::Mtu => "Automatic",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Config {
    pub autoconnect: bool,
    pub manual_ip: bool,
    pub manual_dns: bool,
    pub values: [String; 4],
}

#[derive(Clone)]
pub struct Editor {
    pub adapter: Adapter,
    pub profile: Profile,
    raw: String,
    pub original: Config,
    pub draft: Config,
}

fn read_profile(a: &Adapter, p: &Profile) -> Result<String> {
    let mut keys = PROFILE.to_string();
    if let Some(mtu) = a.mtu_key() {
        keys.push(',');
        keys.push_str(mtu);
    }
    run(
        NM,
        &[
            "-t",
            "--escape",
            "no",
            "-f",
            &keys,
            "connection",
            "show",
            "uuid",
            &p.uuid,
        ],
    )
}

pub fn edit(a: Adapter, p: Profile) -> Result<Editor> {
    verify(&a, Some(&p))?;
    let raw = read_profile(&a, &p)?;
    Editor::new(a, p, raw)
}

fn usable(ip: IpAddr) -> bool {
    !ip.is_unspecified() && !ip.is_multicast() && ip != IpAddr::V4(Ipv4Addr::BROADCAST)
}

impl Editor {
    fn new(adapter: Adapter, profile: Profile, raw: String) -> Result<Self> {
        let get = |key| field(&raw, key);
        if !matches!(get("connection.autoconnect"), "yes" | "no") {
            return Err("Could not read the connection profile.".into());
        }
        let dns = [get("ipv4.dns"), get("ipv6.dns")]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let mtu = adapter
            .mtu_key()
            .map(get)
            .filter(|v| !matches!(*v, "auto" | "0"))
            .unwrap_or("");
        let original = Config {
            autoconnect: get("connection.autoconnect") == "yes",
            manual_ip: get("ipv4.method") == "manual",
            manual_dns: !dns.is_empty()
                || get("ipv4.ignore-auto-dns") == "yes"
                || get("ipv6.ignore-auto-dns") == "yes",
            values: [
                dns,
                get("ipv4.addresses").into(),
                get("ipv4.gateway").into(),
                mtu.into(),
            ],
        };
        Ok(Self {
            adapter,
            profile,
            raw,
            draft: original.clone(),
            original,
        })
    }
    pub fn ip_editable(&self) -> bool {
        matches!(field(&self.raw, "ipv4.method"), "manual" | "auto")
    }
    pub fn has_mtu(&self) -> bool {
        self.adapter.mtu_key().is_some()
    }
    pub fn changes(&self) -> Result<Vec<(&'static str, String)>> {
        let d = &self.draft;
        let old = &self.original;
        let mut out = vec![];
        let yes = |v: bool| {
            if v {
                "yes".to_string()
            } else {
                "no".to_string()
            }
        };
        if d.autoconnect != old.autoconnect {
            out.push(("connection.autoconnect", yes(d.autoconnect)));
        }
        let [dns, addr, gateway, mtu] = &d.values;
        if d.manual_dns != old.manual_dns || (d.manual_dns && dns != &old.values[0]) {
            let mut v4 = vec![];
            let mut v6 = vec![];
            if d.manual_dns {
                for part in dns.split([',', ';', ' ']).filter(|s| !s.is_empty()) {
                    let ip = part
                        .parse::<IpAddr>()
                        .ok()
                        .filter(|ip| usable(*ip))
                        .ok_or("Enter valid DNS server addresses.")?;
                    if ip.is_ipv4() {
                        v4.push(ip.to_string());
                    } else {
                        v6.push(ip.to_string());
                    }
                }
                if v4.is_empty() && v6.is_empty() {
                    return Err("Enter at least one DNS server.".into());
                }
            }
            for (method, servers, key, ignore) in [
                ("ipv4.method", v4, "ipv4.dns", "ipv4.ignore-auto-dns"),
                ("ipv6.method", v6, "ipv6.dns", "ipv6.ignore-auto-dns"),
            ] {
                if matches!(
                    field(&self.raw, method),
                    "" | "ignore" | "disabled" | "link-local" | "shared"
                ) {
                    if !servers.is_empty() {
                        return Err("DNS address family is disabled on this profile.".into());
                    }
                    continue;
                }
                out.push((key, servers.join(",")));
                out.push((ignore, yes(d.manual_dns)));
            }
        }
        if self.ip_editable()
            && (d.manual_ip != old.manual_ip
                || (d.manual_ip && (addr != &old.values[1] || gateway != &old.values[2])))
        {
            let mut addresses = vec![];
            let mut gw = String::new();
            if d.manual_ip {
                for entry in addr.split(',') {
                    let (ip, prefix) = entry
                        .trim()
                        .split_once('/')
                        .ok_or("Use an address with a prefix, e.g. 192.168.1.20/24.")?;
                    let ip = ip
                        .parse::<Ipv4Addr>()
                        .ok()
                        .filter(|ip| usable((*ip).into()))
                        .ok_or("Enter a valid IPv4 address.")?;
                    let prefix = prefix
                        .parse::<u8>()
                        .ok()
                        .filter(|n| (1..=32).contains(n))
                        .ok_or("Use a prefix between 1 and 32.")?;
                    addresses.push(format!("{ip}/{prefix}"));
                }
                if !gateway.trim().is_empty() {
                    gw = gateway
                        .trim()
                        .parse::<Ipv4Addr>()
                        .ok()
                        .filter(|ip| usable((*ip).into()))
                        .ok_or("Enter a valid IPv4 gateway.")?
                        .to_string();
                }
            }
            out.push((
                "ipv4.method",
                if d.manual_ip {
                    "manual".into()
                } else {
                    "auto".into()
                },
            ));
            out.push(("ipv4.addresses", addresses.join(",")));
            out.push(("ipv4.gateway", gw));
        }
        if let Some(key) = self.adapter.mtu_key().filter(|_| mtu != &old.values[3]) {
            let value = if mtu.trim().is_empty() {
                "0".into()
            } else {
                mtu.trim()
                    .parse::<u16>()
                    .ok()
                    .filter(|n| *n >= 576)
                    .ok_or("MTU must be between 576 and 65535.")?
                    .to_string()
            };
            out.push((key, value));
        }
        Ok(out)
    }
    pub fn save(self) -> Result<String> {
        session()?;
        let changes = self.changes()?;
        if changes.is_empty() {
            return Ok("No changes.".into());
        }
        let a = &self.adapter;
        let p = &self.profile;
        verify(a, Some(p))?;
        if read_profile(a, p)? != self.raw {
            return Err("Profile changed. Reopen it before saving.".into());
        }
        let mut args = vec!["connection", "modify", "uuid", &p.uuid];
        for (key, value) in &changes {
            args.extend([*key, value.as_str()]);
        }
        run(NM, &args)?;
        if p.uuid == a.active
            && changes.iter().any(|(k, _)| *k != "connection.autoconnect")
            && (verify(a, Some(p)).is_err() || run(NM, &["device", "reapply", &a.device]).is_err())
        {
            return Ok("Saved. Reconnect to apply all changes.".into());
        }
        Ok("Settings saved.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const WIRED:&str="GENERAL.DEVICE:eth0\nGENERAL.TYPE:ethernet\nGENERAL.STATE:100 (connected)\nGENERAL.CONNECTION:Home: office\nGENERAL.CON-UUID:first\nCONNECTIONS.AVAILABLE-CONNECTIONS[1]:first | Home: office\nCONNECTIONS.AVAILABLE-CONNECTIONS[2]:second | Studio\nIP4.ADDRESS[1]:192.0.2.1/24\nIP6.ADDRESS[1]:2001:db8::1/64\nIP4.DNS[1]:192.0.2.2\nIP4.DNS[2]:192.0.2.3";
    const AUTO:&str="connection.autoconnect:yes\nipv4.method:auto\nipv4.dns:\nipv4.ignore-auto-dns:no\nipv6.method:auto\nipv6.ignore-auto-dns:no\n802-3-ethernet.mtu:auto";
    fn editor(settings: &str) -> Editor {
        let a = parse(WIRED).pop().unwrap();
        let profile = a.profiles[0].clone();
        Editor::new(a, profile, settings.into()).unwrap()
    }
    #[test]
    fn list_includes_virtual_and_unmanaged_adapters_without_unsafe_switches() {
        let data=format!("{WIRED}\n\nGENERAL.DEVICE:lo\nGENERAL.TYPE:loopback\nGENERAL.STATE:100 (connected)\n\nGENERAL.DEVICE:br0\nGENERAL.TYPE:bridge\nGENERAL.STATE:100 (connected)\n\nGENERAL.DEVICE:wlan1\nGENERAL.TYPE:wifi\nGENERAL.STATE:10 (unmanaged)");
        let list = parse(&data);
        assert_eq!(list.len(), 4);
        assert!(list[0].toggleable());
        assert!(list[1..].iter().all(|a| !a.toggleable()));
        assert_eq!(list[0].profiles.len(), 2);
        assert_eq!(list[0].profiles[0].name, "Home: office");
        assert_eq!(list[0].details[3].1, "2001:db8::1/64");
        assert_eq!(
            list[0]
                .details
                .iter()
                .filter(|(k, _)| *k == "DNS server")
                .count(),
            2
        );
        assert!(parse(&WIRED.replace("eth0", "../invalid")).is_empty());
    }
    #[test]
    fn dns_changes_leave_address_mtu_and_autoconnect_untouched() {
        let mut e = editor(AUTO);
        assert!(e.changes().unwrap().is_empty());
        e.draft.manual_dns = true;
        for value in ["", "bad.ip", "0.0.0.0", "ff02::1", "1.1.1.1, 257.1.1.1"] {
            e.draft.values[0] = value.into();
            assert!(e.changes().is_err());
        }
        e.draft.values[0] = "192.0.2.1, 2001:db8::1 192.0.2.2".into();
        assert_eq!(
            e.changes().unwrap(),
            [
                ("ipv4.dns", "192.0.2.1,192.0.2.2".into()),
                ("ipv4.ignore-auto-dns", "yes".into()),
                ("ipv6.dns", "2001:db8::1".into()),
                ("ipv6.ignore-auto-dns", "yes".into())
            ]
        );
    }
    #[test]
    fn reset_dns_and_ipv4_only_changes_requested_properties() {
        let mut e=editor("connection.autoconnect:no\nipv4.method:manual\nipv4.addresses:192.0.2.12/24\nipv4.gateway:192.0.2.1\nipv4.dns:192.0.2.3\nipv4.ignore-auto-dns:yes\nipv6.method:disabled");
        assert!(e.changes().unwrap().is_empty());
        e.draft.manual_dns = false;
        assert_eq!(
            e.changes().unwrap(),
            [
                ("ipv4.dns", "".into()),
                ("ipv4.ignore-auto-dns", "no".into())
            ]
        );
        e.draft.manual_dns = true;
        e.draft.manual_ip = false;
        assert_eq!(
            e.changes().unwrap(),
            [
                ("ipv4.method", "auto".into()),
                ("ipv4.addresses", "".into()),
                ("ipv4.gateway", "".into())
            ]
        );
    }
    #[test]
    fn malformed_static_address_gateway_and_mtu_block_the_whole_save() {
        let mut e = editor(AUTO);
        e.draft.manual_ip = true;
        for value in ["192.0.2.24", "192.0.2.24/33", "::1/24", "0.0.0.0/8"] {
            e.draft.values[1] = value.into();
            assert!(e.changes().is_err());
        }
        e.draft.values[1] = "192.0.2.24/24".into();
        e.draft.values[2] = "not an IP".into();
        assert!(e.changes().is_err());
        e.draft.values[2] = "192.0.2.1".into();
        e.draft.values[3] = "10".into();
        assert!(e.changes().is_err());
        e.draft.values[3] = "1450".into();
        assert_eq!(
            e.changes().unwrap().last(),
            Some(&("802-3-ethernet.mtu", "1450".into()))
        );
    }
}
