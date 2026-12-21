//! Bridge the system's tty password prompts to a single in-window dialog.
//! Only the fixed mount helpers below run on this private PTY.
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use std::{
    io::{self, Read, Write},
    path::Path,
};
use zeroize::Zeroizing;

pub type Password = Zeroizing<String>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Prompt {
    Mount,
    ReadOnly,
    Retry,
}

// Scoped to one mount request. A successful authorization may be needed
// again for the same NTFS volume's immediate read-only fallback.
pub(super) struct Session<'a> {
    pub ask: &'a mut dyn FnMut(Prompt) -> io::Result<Password>,
    pub answer: Option<Password>,
}

impl Session<'_> {
    fn password(&mut self, prompt: Prompt) -> io::Result<&str> {
        if prompt != Prompt::ReadOnly || self.answer.is_none() {
            self.answer = None;
            self.answer = Some((self.ask)(prompt)?);
        }
        Ok(self.answer.as_ref().unwrap())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Mounted,
    FilesystemFailure,
}

pub(super) fn iso(id: &Path, uuid: &str, session: &mut Session<'_>) -> io::Result<Outcome> {
    let mut command = CommandBuilder::new("/usr/bin/sudo");
    command.args([
        "-p",
        "Password: ",
        "/usr/bin/mount",
        "--mkdir",
        "-t",
        "iso9660",
        "-o",
        "ro,nosuid,nodev,noexec",
    ]);
    command.arg(id);
    command.arg(format!("/run/senin-iso-{uuid}"));
    run(command, Prompt::ReadOnly, session)
}

pub(super) fn udisks(id: &Path, read_only: bool, session: &mut Session<'_>) -> io::Result<Outcome> {
    let mut command = CommandBuilder::new(super::devices::UDISKS);
    command.arg("mount");
    if read_only {
        command.args(["-o", "ro"]);
    }
    command.arg("-b");
    command.arg(id);
    run(
        command,
        if read_only {
            Prompt::ReadOnly
        } else {
            Prompt::Mount
        },
        session,
    )
}

fn run(
    mut command: CommandBuilder,
    mut prompt: Prompt,
    session: &mut Session<'_>,
) -> io::Result<Outcome> {
    command.env("LC_ALL", "C.UTF-8");
    command.env("TERM", "dumb");
    // sudo can prompt again on the same tty. Polkit terminates the agent on
    // a rejected password, so a fresh challenge needs a new process.
    for _ in 0..3 {
        let pair = native_pty_system()
            .openpty(PtySize::default())
            .map_err(io::Error::other)?;
        let mut reader = pair.master.try_clone_reader().map_err(io::Error::other)?;
        let mut writer = pair.master.take_writer().map_err(io::Error::other)?;
        let mut child = pair
            .slave
            .spawn_command(command.clone())
            .map_err(io::Error::other)?;
        drop(pair.slave);
        let result = converse(&*pair.master, &mut reader, &mut writer, prompt, session);
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait()?;
        let (output, answered) = result?;
        if status.success() {
            return Ok(Outcome::Mounted);
        }
        if answered && output.contains("AUTHENTICATION FAILED") {
            prompt = Prompt::Retry;
            continue;
        }
        if output.contains("org.freedesktop.UDisks2.Error.Failed:") {
            return Ok(Outcome::FilesystemFailure);
        }
        if output.contains("DeviceBusy") {
            return Err(io::Error::other("The drive is busy"));
        }
        if output.contains("NotAuthorized") || output.contains("incorrect password") {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Authentication failed",
            ));
        }
        return Err(io::Error::other("Could not mount the drive"));
    }
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        "Authentication failed",
    ))
}

fn converse(
    master: &dyn MasterPty,
    reader: &mut dyn Read,
    writer: &mut dyn Write,
    initial: Prompt,
    session: &mut Session<'_>,
) -> io::Result<(String, bool)> {
    let mut output = Vec::new();
    let mut answered = false;
    let mut buf = [0; 1024];
    loop {
        // Avoid leaving Files stuck on an unsupported challenge or a stalled helper.
        let fd = master
            .as_raw_fd()
            .ok_or_else(|| io::Error::other("Missing authentication tty"))?;
        // SAFETY: master owns the descriptor for the whole poll call.
        let fd = unsafe { std::os::fd::BorrowedFd::borrow_raw(fd) };
        let mut fds = [rustix::event::PollFd::new(
            &fd,
            rustix::event::PollFlags::IN,
        )];
        let timeout = rustix::event::Timespec {
            tv_sec: 30,
            tv_nsec: 0,
        };
        if rustix::event::poll(&mut fds, Some(&timeout))? == 0 {
            return Err(io::Error::other("Authentication timed out"));
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            return Ok((String::from_utf8_lossy(&output).into_owned(), answered));
        }
        output.extend_from_slice(&buf[..n]);
        if output.len() > 16384 {
            return Err(io::Error::other("Unexpected authentication response"));
        }
        let line = output
            .rsplit(|&b| b == b'\n')
            .next()
            .unwrap_or_default()
            .trim_ascii();
        if line != b"Password:" {
            continue;
        }
        let password = session.password(if answered { Prompt::Retry } else { initial })?;
        // Never type a secret into a visible or expired prompt.
        if master
            .get_termios()
            .is_none_or(|t| t.local_flags.bits() & libc::ECHO != 0)
        {
            return Err(io::Error::other("Password prompt expired"));
        }
        writer.write_all(password.as_bytes())?;
        writer.write_all(b"\n")?;
        writer.flush()?;
        answered = true;
        output.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn helper(script: &str) -> CommandBuilder {
        let mut command = CommandBuilder::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn read_only_fallback_uses_only_this_mounts_successful_answer() {
        let mut prompts = Vec::new();
        let mut ask = |prompt| {
            prompts.push(prompt);
            Ok(Password::new(
                if prompt == Prompt::Retry {
                    "example"
                } else {
                    "wrong"
                }
                .into(),
            ))
        };
        let mut session = Session {
            ask: &mut ask,
            answer: None,
        };
        let script = r#"
            stty -echo
            printf 'Password: '
            read -r answer
            if [ "$answer" != example ]; then
                echo 'AUTHENTICATION FAILED'
                exit 1
            fi
        "#;
        let failed =
            format!("{script}\necho 'org.freedesktop.UDisks2.Error.Failed: mounting'; exit 1");
        assert_eq!(
            run(helper(&failed), Prompt::Mount, &mut session).unwrap(),
            Outcome::FilesystemFailure
        );
        assert_eq!(
            run(helper(script), Prompt::ReadOnly, &mut session).unwrap(),
            Outcome::Mounted
        );
        drop(session);
        assert_eq!(prompts, [Prompt::Mount, Prompt::Retry]);
    }

    #[test]
    fn cancel_stops_the_waiting_helper() {
        let mut ask = |_| Err(io::ErrorKind::Interrupted.into());
        let mut session = Session {
            ask: &mut ask,
            answer: None,
        };
        let command = helper("stty -echo; printf 'Password: '; read -r answer");
        let err = run(command, Prompt::Mount, &mut session).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn never_write_to_an_echoing_prompt() {
        let mut ask = |_| Ok(Password::new("example".into()));
        let mut session = Session {
            ask: &mut ask,
            answer: None,
        };
        let command = helper("stty echo; printf 'Password: '; read -r answer");
        let err = run(command, Prompt::Mount, &mut session).unwrap_err();
        assert_eq!(err.to_string(), "Password prompt expired");
    }
}
