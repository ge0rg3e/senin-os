use std::{
    env,
    ffi::OsStr,
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Command,
    thread,
};

use super::App;

const PROGRAM: &str = "/usr/local/libexec/senin-live/senin-installer";
pub(crate) const ENTRY: &str = "/usr/share/applications/debian-installer-launcher.desktop";

fn live() -> bool {
    env::var_os("SENIN_LIVE_INSTALLER").as_deref() == Some(OsStr::new("1"))
        && Path::new(PROGRAM).is_file()
}

pub(crate) fn start_session(socket: &OsStr) {
    if !live() {
        return;
    }
    if let Some(home) = env::var_os("HOME") {
        let desktop = PathBuf::from(home).join("Desktop");
        let link = desktop.join("Install Senin OS.desktop");
        if let Err(e) = fs::create_dir_all(&desktop).and_then(|_| symlink(ENTRY, link)) {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                tracing::warn!(%e,"could not create installer shortcut");
            }
        }
    }
    launch(socket);
}

// Never parse or execute arbitrary .desktop files from the user's directory.
pub(super) fn shortcut(path: &Path) -> bool {
    live() && fs::read_link(path).is_ok_and(|p| p == Path::new(ENTRY))
}

pub(crate) fn open(socket: &OsStr, path: &Path) {
    if shortcut(path) {
        launch(socket)
    } else {
        App::Files.launch(socket, Some(path))
    }
}

pub(crate) fn launch(socket: &OsStr) {
    if !live() {
        return;
    }
    match crate::native_client(&mut Command::new(PROGRAM), socket).spawn() {
        Ok(mut child) => {
            thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => tracing::warn!(%e,"could not start Senin Installer"),
    }
}
