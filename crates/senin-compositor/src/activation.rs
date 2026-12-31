//! Publish only an authenticated session's socket to D-Bus activated applications.
use std::process::Command;

pub(super) struct Activation;

const SESSION_KEYS: &[&str] = &["WAYLAND_DISPLAY", "XDG_CURRENT_DESKTOP", "XDG_SESSION_TYPE"];

impl Activation {
    pub fn publish(display: &str) -> Self {
        Self::clear_manager();
        if Self::update(Some(display)) {
            // The broker can survive logout while its GTK backend loses the
            // old display. Queue a start even if that unit previously failed.
            // Waiting for GTK here would deadlock its Wayland handshake.
            let result = Command::new("/usr/bin/systemctl")
                .args([
                    "--user",
                    "--no-block",
                    "start",
                    "xdg-desktop-portal-gtk.service",
                ])
                .status();
            if !matches!(result, Ok(status) if status.success()) {
                tracing::warn!("could not queue the GTK settings portal");
            }
        }
        Self
    }

    fn clear_manager() {
        let result = Command::new("/usr/bin/systemctl")
            .args(["--user", "unset-environment"])
            .args(senin_display::launch::WAYLAND_UNSET)
            .args(SESSION_KEYS)
            .arg(senin_display::DISPLAY_ENV)
            .status();
        if !matches!(result, Ok(status) if status.success()) {
            tracing::warn!("could not clear the user manager display environment");
        }
    }

    fn command(display: Option<&str>) -> Command {
        // D-Bus can replace a value but cannot unset a variable. Never
        // publish WAYLAND_SOCKET, even empty, since it names an inherited fd.
        let mut command = Command::new("/usr/bin/dbus-update-activation-environment");
        command.args(["--systemd", "DISPLAY=", "XAUTHORITY=", "SENIN_X11_DISPLAY="]);
        if let Some(display) = display {
            command
                .arg(format!("WAYLAND_DISPLAY={display}"))
                .args(["XDG_SESSION_TYPE=wayland", "XDG_CURRENT_DESKTOP"]);
        } else {
            command.args(SESSION_KEYS.iter().map(|name| format!("{name}=")));
        }
        command
    }

    fn update(display: Option<&str>) -> bool {
        let result = Self::command(display).status();
        if !matches!(result, Ok(status) if status.success()) {
            tracing::warn!("could not update the D-Bus activation environment");
            return false;
        }
        true
    }
}

impl Drop for Activation {
    fn drop(&mut self) {
        Self::update(None);
        Self::clear_manager();
    }
}

#[test]
fn logout_clears_all_published_session_keys() {
    let login = Activation::command(Some("wayland-test"));
    let logout = Activation::command(None);
    assert!(login
        .get_args()
        .any(|arg| arg == "WAYLAND_DISPLAY=wayland-test"));
    for key in SESSION_KEYS {
        assert!(logout
            .get_args()
            .any(|arg| arg == std::ffi::OsStr::new(&format!("{key}="))));
    }
    for command in [login, logout] {
        assert!(!command
            .get_args()
            .any(|arg| arg.to_string_lossy().starts_with("WAYLAND_SOCKET")));
    }
}

#[cfg(feature = "wayland-backend")]
#[test]
#[ignore = "changes the disposable guest's user manager and D-Bus environment"]
fn activation_follows_listener_lifetime_in_disposable_vm() {
    use std::{os::unix::net::UnixStream, path::PathBuf};
    assert_eq!(std::env::var("SENIN_DISPOSABLE_VM").as_deref(), Ok("1"));
    assert!(Command::new("systemd-detect-virt")
        .arg("--vm")
        .status()
        .unwrap()
        .success());
    assert_eq!(
        std::env::var("XDG_CURRENT_DESKTOP").as_deref(),
        Ok("Senin:GNOME")
    );
    let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap());
    let environment = || {
        let output = Command::new("systemd-run")
            .args(["--user", "--pipe", "--wait", "--quiet", "/usr/bin/env"])
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap()
    };
    assert!(Command::new("systemctl")
        .args([
            "--user",
            "set-environment",
            "DISPLAY=:77",
            "WAYLAND_SOCKET=42",
            "GDK_BACKEND=x11",
            "WAYLAND_DISPLAY=stale"
        ])
        .status()
        .unwrap()
        .success());
    assert!(environment().lines().any(|v| v == "DISPLAY=:77"));
    let server = crate::wayland::Server::new((1280, 720).into(), 60).unwrap();
    let socket = runtime.join(&server.name);
    let activation = Activation::publish(&server.name);
    let active = environment();
    for expected in [
        format!("WAYLAND_DISPLAY={}", server.name),
        "XDG_CURRENT_DESKTOP=Senin:GNOME".into(),
        "XDG_SESSION_TYPE=wayland".into(),
    ] {
        assert!(
            active.lines().any(|line| line == expected),
            "missing {expected}"
        );
    }
    for key in senin_display::launch::WAYLAND_UNSET {
        assert!(
            !active
                .lines()
                .filter_map(|line| line.split_once('='))
                .any(|(name, value)| name == *key && !value.is_empty()),
            "stale {key}"
        );
    }
    UnixStream::connect(&socket).unwrap();
    drop(activation);
    drop(server);
    let after = environment();
    for key in SESSION_KEYS
        .iter()
        .chain(senin_display::launch::WAYLAND_UNSET)
    {
        assert!(
            !after
                .lines()
                .any(|line| line.starts_with(&format!("{key}="))),
            "leaked {key}"
        );
    }
    assert!(!socket.exists());
}
