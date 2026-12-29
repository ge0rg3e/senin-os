//! Publish only an authenticated session's socket to D-Bus activated applications.
use std::process::Command;

pub(super) struct Activation;

impl Activation {
    pub fn publish(display: &str) -> Self {
        Self::update(display, "wayland");
        Self
    }

    fn update(display: &str, session_type: &str) {
        let result = Command::new("/usr/bin/dbus-update-activation-environment")
            .args([
                "--systemd",
                "DISPLAY=",
                "XAUTHORITY=",
                "XDG_CURRENT_DESKTOP",
            ])
            .arg(format!("WAYLAND_DISPLAY={display}"))
            .arg(format!("XDG_SESSION_TYPE={session_type}"))
            .status();
        if !matches!(result, Ok(status) if status.success()) {
            tracing::warn!("could not update the D-Bus activation environment");
        }
    }
}

impl Drop for Activation {
    fn drop(&mut self) {
        Self::update("", "");
        let _ = Command::new("/usr/bin/systemctl")
            .args([
                "--user",
                "unset-environment",
                "WAYLAND_DISPLAY",
                "WAYLAND_SOCKET",
                "XDG_SESSION_TYPE",
            ])
            .status();
    }
}
