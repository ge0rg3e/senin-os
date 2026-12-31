use std::{
    env,
    io::{self, Read, Write},
    path::PathBuf,
    sync::mpsc::{self, SyncSender},
    thread,
};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize};

use crate::{Error, Message};

pub(crate) struct Pty {
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    input: SyncSender<Vec<u8>>,
}

// Native clients receive the compatibility display separately. Programs
// inside the PTY use DISPLAY for X11 services such as image paste.
fn configure_display(command: &mut CommandBuilder) {
    if command
        .get_env("WAYLAND_DISPLAY")
        .is_some_and(|d| !d.is_empty())
    {
        for name in senin_display::launch::WAYLAND_UNSET {
            command.env_remove(name);
        }
        command.env("XDG_SESSION_TYPE", "wayland");
    } else if command.get_env("DISPLAY").is_none() {
        if let Some(display) = command
            .get_env("SENIN_X11_DISPLAY")
            .filter(|d| !d.is_empty())
        {
            let display = display.to_owned();
            command.env("DISPLAY", display);
        }
    }
}

impl Pty {
    pub fn spawn(id: u64, size: PtySize, events: SyncSender<Message>) -> Result<Self, Error> {
        let pair = portable_pty::native_pty_system().openpty(size)?;
        let mut reader = pair.master.try_clone_reader()?;
        let mut writer = pair.master.take_writer()?;
        let mut args = env::args_os().skip(1);
        let first = (id == 0).then(|| args.next()).flatten();
        let (mut command, directory) = if first.as_deref() == Some(std::ffi::OsStr::new("--exec")) {
            let program = args.next().ok_or("missing executable")?;
            let mut command = CommandBuilder::new(program);
            command.args(args);
            (command, None)
        } else {
            let shell = env::var_os("SHELL")
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "/bin/sh".into());
            let mut command = CommandBuilder::new(shell);
            command.arg("-i");
            (command, first)
        };
        configure_display(&mut command);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        if let Some(home) = directory
            .or_else(|| env::var_os("HOME"))
            .map(PathBuf::from)
            .filter(|path| path.is_dir())
        {
            command.cwd(home);
        }
        let child = pair.slave.spawn_command(command)?;
        drop(pair.slave);

        thread::spawn(move || {
            let mut buffer = [0; 8192];
            let result = loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break Ok(()),
                    Ok(size) => {
                        if events
                            .send(Message::Output(id, buffer[..size].to_vec()))
                            .is_err()
                        {
                            return;
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => break Err(error),
                }
            };
            let _ = events.send(Message::PtyClosed(id, result));
        });
        let (input, keys) = mpsc::sync_channel::<Vec<u8>>(256);
        thread::spawn(move || {
            while let Ok(bytes) = keys.recv() {
                if writer.write_all(&bytes).is_err() {
                    break;
                }
            }
        });

        Ok(Self {
            master: pair.master,
            child,
            input,
        })
    }

    pub fn process_title(&self) -> String {
        let Some(pid) = self.child.process_id() else {
            return "Terminal".into();
        };
        let mut active = pid;
        loop {
            let Ok(children) =
                std::fs::read_to_string(format!("/proc/{active}/task/{active}/children"))
            else {
                break;
            };
            let Some(child) = children
                .split_whitespace()
                .last()
                .and_then(|value| value.parse().ok())
            else {
                break;
            };
            active = child;
        }
        let name = std::fs::read_to_string(format!("/proc/{active}/comm"))
            .map(|name| name.trim().to_owned())
            .ok()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Terminal".into());
        if let Ok(path) = std::fs::read_link(format!("/proc/{active}/cwd")) {
            if let Some(dir) = path.file_name() {
                return format!("{name} · {}", dir.to_string_lossy());
            }
        }
        name
    }

    pub fn resize(&self, size: PtySize) -> Result<(), Error> {
        self.master.resize(size)?;
        Ok(())
    }

    pub fn send(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            // A foreground program can stop reading its PTY. Keep the UI responsive
            // and bound the backlog instead of blocking on that program.
            let _ = self.input.try_send(bytes);
        }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) && self.child.kill().is_ok() {
            let _ = self.child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn wayland_pty_does_not_restore_a_host_display() {
        let mut command = CommandBuilder::new("sh");
        command.env_clear();
        command.env("WAYLAND_DISPLAY", "wayland-test");
        command.env("SENIN_DISPLAY", "/private/native");
        command.env("DISPLAY", ":42");
        command.env("SENIN_X11_DISPLAY", ":17");
        command.env("WAYLAND_SOCKET", "12");
        configure_display(&mut command);
        assert_eq!(
            command.get_env("WAYLAND_DISPLAY"),
            Some(OsStr::new("wayland-test"))
        );
        assert_eq!(
            command.get_env("SENIN_DISPLAY"),
            Some(OsStr::new("/private/native"))
        );
        assert_eq!(
            command.get_env("XDG_SESSION_TYPE"),
            Some(OsStr::new("wayland"))
        );
        for name in senin_display::launch::WAYLAND_UNSET {
            assert!(command.get_env(name).is_none());
        }
    }

    #[test]
    fn pty_uses_the_session_display_only_when_needed() {
        let mut command = CommandBuilder::new("sh");
        command.env_clear();
        configure_display(&mut command);
        assert!(command.get_env("DISPLAY").is_none());

        command.env("SENIN_X11_DISPLAY", ":17");
        configure_display(&mut command);
        assert_eq!(command.get_env("DISPLAY"), Some(OsStr::new(":17")));

        command.env("DISPLAY", ":42");
        configure_display(&mut command);
        assert_eq!(command.get_env("DISPLAY"), Some(OsStr::new(":42")));
    }
}
