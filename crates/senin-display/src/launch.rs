//! Display selection shared by native clients launching other applications.
use std::{ffi::OsStr, process::Command};

/// A nested compositor keeps its host environment. Only children receive the
/// selected socket. In particular WAYLAND_SOCKET is an inherited file descriptor
/// and takes precedence over WAYLAND_DISPLAY in libwayland.
pub const WAYLAND_UNSET: &[&str] = &[
    "DISPLAY",
    "XAUTHORITY",
    "WAYLAND_SOCKET",
    "SENIN_X11_APPS",
    "SENIN_X11_DISPLAY",
    "SENIN_LOGIN_DISPLAY",
    "SESSION_MANAGER",
    "GDK_BACKEND",
    "QT_QPA_PLATFORM",
    "SDL_VIDEODRIVER",
    "MOZ_ENABLE_WAYLAND",
    "ELECTRON_OZONE_PLATFORM_HINT",
];

pub fn wayland_client(command: &mut Command, display: impl AsRef<OsStr>) {
    for name in WAYLAND_UNSET {
        command.env_remove(name);
    }
    command
        .env("WAYLAND_DISPLAY", display)
        .env("XDG_SESSION_TYPE", "wayland");
}

pub fn wayland_display() -> Option<std::ffi::OsString> {
    std::env::var_os("WAYLAND_DISPLAY").filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_uses_only_the_chosen_display_and_keeps_native_access() {
        let mut command = Command::new("child");
        command.env(crate::DISPLAY_ENV, "/private/native");
        for name in WAYLAND_UNSET {
            command.env(name, "stale");
        }
        wayland_client(&mut command, "private-wayland");
        let env: std::collections::HashMap<_, _> = command.get_envs().collect();
        for name in WAYLAND_UNSET {
            assert_eq!(env[OsStr::new(name)], None);
        }
        for (name, value) in [
            ("WAYLAND_DISPLAY", "private-wayland"),
            ("XDG_SESSION_TYPE", "wayland"),
            (crate::DISPLAY_ENV, "/private/native"),
        ] {
            assert_eq!(env[OsStr::new(name)], Some(OsStr::new(value)));
        }
    }
}
