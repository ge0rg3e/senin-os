use senin_gio::{Gio, Ptr};
use std::{fs, ptr::null_mut, sync::mpsc, thread, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Network {
    Offline,
    Limited,
    Wired,
    Wifi,
}

pub(crate) fn network_connected() -> bool {
    link() != Network::Offline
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

fn status(link: Network, connectivity: u32, primary: &str) -> Network {
    // NMConnectivityState: none, portal and limited all have no general Internet access.
    match (link, connectivity, primary) {
        (Network::Offline, _, _) => Network::Offline,
        (_, 1..=3, _) => Network::Limited,
        (_, _, "802-3-ethernet") => Network::Wired,
        (_, _, "802-11-wireless") => Network::Wifi,
        _ => link,
    }
}

pub(super) fn watch() -> mpsc::Receiver<Network> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        // Read NetworkManager's cached result off the render thread. Only the
        // system service runs connectivity checks, following the user's policy.
        let api = unsafe { Gio::load() }.ok();
        let mut bus = None;
        loop {
            let link = link();
            let state = if link == Network::Offline {
                link
            } else {
                if bus.is_none() {
                    bus = api.as_ref().and_then(SystemBus::connect);
                }
                bus.as_ref()
                    .and_then(|b| b.network(link))
                    .unwrap_or_else(|| {
                        bus = None;
                        link
                    })
            };
            if tx.send(state).is_err() {
                break;
            }
            thread::sleep(Duration::from_secs(2));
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

    fn network(&self, link: Network) -> Option<Network> {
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
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{status, Network::*};

    #[test]
    fn link_loss_overrides_stale_network_manager_state() {
        assert_eq!(status(Offline, 4, "802-3-ethernet"), Offline);
        for state in 1..=3 {
            assert_eq!(status(Wired, state, "802-3-ethernet"), Limited);
            assert_eq!(status(Wifi, state, "802-11-wireless"), Limited);
        }
    }

    #[test]
    fn online_uses_primary_transport_with_link_fallback() {
        assert_eq!(status(Wifi, 4, "802-3-ethernet"), Wired);
        assert_eq!(status(Wifi, 4, "802-11-wireless"), Wifi);
        assert_eq!(status(Wired, 4, "vpn"), Wired);
        assert_eq!(status(Wifi, 0, ""), Wifi);
    }
}
