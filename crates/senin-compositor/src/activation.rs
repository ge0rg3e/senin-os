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
