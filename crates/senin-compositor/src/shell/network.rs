use senin_gio::{Gio, Ptr};
use std::{
    fs,
    net::{IpAddr, Ipv4Addr, TcpStream},
    process::{Command, Stdio},
    ptr::null_mut,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Network {
    Offline,
    Limited,
    Wired,
    Wifi,
}

// A bridge, VPN or container interface can remain up after unplugging Ethernet.
pub(super) fn link() -> Network {
    let mut result = Network::Offline;
    if let Ok(interfaces) = fs::read_dir("/sys/class/net") {
        for entry in interfaces.flatten() {
            let path = entry.path();
            if !path.join("device").exists()
                || !fs::read_to_string(path.join("operstate")).is_ok_and(|s| s.trim() == "up")
            {
                continue;
            }
            if path.join("wireless").is_dir() || path.join("phy80211").exists() {
                return Network::Wifi;
            }
            result = Network::Wired;
        }
    }
    result
}

fn status(link: Network, connectivity: u32, primary: &str, reachable: Option<bool>) -> Network {
    // A portal may allow ICMP and DNS while still requiring sign-in.
    match (link, connectivity, reachable) {
        (Network::Offline, _, _) => Network::Offline,
        (_, 2, _) | (_, _, Some(false)) | (_, 1..=3, None) => Network::Limited,
        _ => match primary {
            "802-3-ethernet" => Network::Wired,
            "802-11-wireless" => Network::Wifi,
            _ => link,
        },
    }
}

const CLOUDFLARE: IpAddr = IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1));
const GOOGLE: IpAddr = IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8));

fn targets(config: &str) -> [IpAddr; 2] {
    // A local stub or router can keep replying during an upstream outage.
    let primary = config
        .lines()
        .find_map(|line| {
            let mut f = line.split_whitespace();
            if f.next()? != "nameserver" {
                return None;
            }
            let addr = f.next()?.parse::<IpAddr>().ok()?;
            let public = match addr {
                IpAddr::V4(v) => {
                    !v.is_private()
                        && !v.is_loopback()
                        && !v.is_link_local()
                        && (v.octets()[0] != 100 || !(64..=127).contains(&v.octets()[1]))
                        && !v.is_unspecified()
                        && !v.is_multicast()
                        && !v.is_broadcast()
                }
                IpAddr::V6(v) => v.segments()[0] & 0xe000 == 0x2000,
            };
            public.then_some(addr)
        })
        .unwrap_or(CLOUDFLARE);
    [
        primary,
        if primary == CLOUDFLARE {
            GOOGLE
        } else {
            CLOUDFLARE
        },
    ]
}

fn reachable() -> bool {
    let [primary, backup] = targets(&fs::read_to_string("/etc/resolv.conf").unwrap_or_default());
    // Use a different protocol for the fallback on networks that filter ICMP.
    let ping = Command::new("/usr/bin/ping")
        .args(["-n", "-c", "1", "-W", "0.5", "-w", "1"])
        .arg(primary.to_string())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let timeout = Duration::from_millis(450);
    ping.map_or_else(
        |_| TcpStream::connect_timeout(&(primary, 53).into(), timeout).is_ok(),
        |s| s.success(),
    ) || TcpStream::connect_timeout(&(backup, 443).into(), timeout).is_ok()
}

pub(super) fn watch(active: bool) -> mpsc::Receiver<Network> {
    let (tx, rx) = mpsc::sync_channel(1);
    // Only one probe can be in flight. A cable change invalidates its result.
    let (requests, work) = mpsc::channel();
    let (results, updates) = mpsc::channel();
    thread::spawn(move || {
        let api = unsafe { Gio::load() }.ok();
        let mut bus = None;
        while let Ok((generation, transport)) = work.recv() {
            if bus.is_none() {
                bus = api.as_ref().and_then(SystemBus::connect);
            }
            let online = active.then(reachable);
            let state = bus
                .as_ref()
                .and_then(|b| b.network(transport, online))
                .unwrap_or_else(|| {
                    bus = None;
                    status(transport, 0, "", online)
                });
            if results.send((generation, state)).is_err() {
                break;
            }
        }
    });
    thread::spawn(move || {
        let mut transport = Network::Offline;
        let mut generation = 0u64;
        let mut state = Network::Offline;
        let mut pending = false;
        let mut next = Instant::now();
        loop {
            let current = link();
            let now = Instant::now();
            if current != transport {
                generation += 1;
                transport = current;
                state = if current == Network::Offline {
                    Network::Offline
                } else {
                    Network::Limited
                };
                next = now;
            }
            if let Ok((id, value)) = updates.try_recv() {
                pending = false;
                if id == generation {
                    state = value;
                }
            }
            if transport != Network::Offline && !pending && now >= next {
                if requests.send((generation, transport)).is_err() {
                    break;
                }
                pending = true;
                next = now + Duration::from_millis(1500);
            }
            if matches!(tx.try_send(state), Err(mpsc::TrySendError::Disconnected(_))) {
                break;
            }
            thread::sleep(Duration::from_millis(300));
        }
    });
    rx
}

// The connection and all variants stay on the worker. Losing the system
// bus must never terminate the display server.
struct SystemBus<'a> {
    api: &'a Gio,
    conn: Ptr,
}

impl Drop for SystemBus<'_> {
    fn drop(&mut self) {
        unsafe { (self.api.g_object_unref)(self.conn) };
    }
}

impl<'a> SystemBus<'a> {
    fn connect(api: &'a Gio) -> Option<Self> {
        unsafe {
            // G_BUS_TYPE_SYSTEM
            let conn = (api.g_bus_get_sync)(1, null_mut(), null_mut());
            if conn.is_null() {
                return None;
            }
            (api.g_dbus_connection_set_exit_on_close)(conn, 0);
            Some(Self { api, conn })
        }
    }

    fn network(&self, link: Network, reachable: Option<bool>) -> Option<Network> {
        let api = self.api;
        let manager = c"org.freedesktop.NetworkManager";
        unsafe {
            let reply = api.request(
                self.conn,
                (manager, c"/org/freedesktop/NetworkManager"),
                c"org.freedesktop.DBus.Properties",
                c"GetAll",
                (api.g_variant_new)(c"(s)".as_ptr(), manager.as_ptr()),
                c"(a{sv})",
            )?;
            let props = reply.child(0);
            let value = props.lookup(c"Connectivity", c"u")?;
            let mut connectivity = 0u32;
            (api.g_variant_get)(value.1, c"u".as_ptr(), &mut connectivity as *mut u32);
            Some(status(
                link,
                connectivity,
                &props.text(c"PrimaryConnectionType"),
                reachable,
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{status, Network::*};

    #[test]
    fn live_probes_correct_stale_results_but_respect_portals() {
        assert_eq!(status(Wired, 4, "", Some(false)), Limited);
        assert_eq!(status(Wifi, 3, "", Some(true)), Wifi);
        assert_eq!(status(Wifi, 2, "", Some(true)), Limited);
        assert_eq!(status(Offline, 4, "", Some(true)), Offline);
    }

    #[test]
    fn fallback_is_independent_and_skips_local_dns() {
        use super::{targets, CLOUDFLARE, GOOGLE};
        assert_eq!(
            targets("nameserver 127.0.0.53\nnameserver 192.168.1.1"),
            [CLOUDFLARE, GOOGLE]
        );
        assert_eq!(targets("nameserver 1.1.1.1"), [CLOUDFLARE, GOOGLE]);
        assert_eq!(targets("nameserver 8.8.8.8"), [GOOGLE, CLOUDFLARE]);
    }

    #[test]
    fn link_loss_overrides_stale_network_manager_state() {
        assert_eq!(status(Offline, 4, "802-3-ethernet", None), Offline);
        for state in 1..=3 {
            assert_eq!(status(Wired, state, "802-3-ethernet", None), Limited);
            assert_eq!(status(Wifi, state, "802-11-wireless", None), Limited);
        }
    }

    #[test]
    fn online_uses_primary_transport_with_link_fallback() {
        assert_eq!(status(Wifi, 4, "802-3-ethernet", None), Wired);
        assert_eq!(status(Wifi, 4, "802-11-wireless", None), Wifi);
        assert_eq!(status(Wired, 4, "vpn", None), Wired);
        assert_eq!(status(Wifi, 0, "", None), Wifi);
    }
}

#[test]
#[ignore = "requires a live internet connection"]
fn live_connectivity_check() {
    let rx = watch(true);
    for _ in 0..12 {
        let value = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        println!("received {value:?}");
        if matches!(value, Network::Wifi | Network::Wired) {
            return;
        }
    }
    panic!("no online result");
}
