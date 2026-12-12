use super::Shell;
use std::{
    io::Write,
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const ENGINE: &str = "/usr/bin/espeak-ng";

pub(super) fn available() -> bool {
    Path::new(ENGINE).is_file()
}

#[derive(Default)]
pub(super) struct Reader {
    paused: bool,
    last: String,
    pending: Option<Instant>,
    voice: Option<Child>,
}

impl Reader {
    fn stop(&mut self) {
        self.pending = None;
        if let Some(mut voice) = self.voice.take() {
            let _ = voice.kill();
            let _ = voice.wait();
        }
    }

    pub(super) fn repeat(&mut self) {
        self.last.clear();
    }

    fn update(&mut self, mut text: String) -> std::io::Result<()> {
        text.truncate(text.floor_char_boundary(512));
        if text != self.last {
            self.stop();
            self.last = text;
            // Coalesce intermediate choices when the user holds an arrow key.
            self.pending = Some(Instant::now() + Duration::from_millis(85));
        }
        if let Some(child) = &mut self.voice {
            if let Some(status) = child.try_wait()? {
                self.voice = None;
                if !status.success() {
                    return Err(std::io::Error::other("Speech playback failed"));
                }
            }
        }
        if self.pending.is_some_and(|when| Instant::now() >= when) {
            self.pending = None;
            let mut voice = Command::new(ENGINE)
                .arg("--stdin")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            let mut input = voice.stdin.take().unwrap();
            self.voice = Some(voice);
            input.write_all(self.last.as_bytes())?;
        }
        Ok(())
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Shell {
    pub(crate) fn speech_active(&mut self, active: bool) {
        self.speech.paused = !active;
        if !active {
            self.speech.stop();
            self.speech.last.clear();
        }
    }

    pub(crate) fn read_focus(&mut self, space: u8, window: Option<(&str, &str)>) {
        if self.speech.paused || !self.preferences.current.screen_reader {
            self.speech.stop();
            self.speech.last.clear();
            return;
        }
        let text = if let Some(id) = self.selection() {
            self.tasks
                .iter()
                .find(|task| task.window == id)
                .map_or_else(|| "Window switcher".into(), |task| task.title.clone())
        } else if self.launcher.open {
            if let Some(power) = self.power.focus {
                power.label().into()
            } else {
                self.results().get(self.launcher.selected).map_or_else(
                    || "No results".into(),
                    |(_, label)| format!("Start. {label}"),
                )
            }
        } else if self.quick.open {
            self.quick.spoken_control()
        } else if let Some(label) = self.center.spoken_control() {
            label
        } else if let Some((title, label)) = window {
            if label.is_empty() {
                title.into()
            } else {
                format!("{title}. {label}")
            }
        } else if let Some(file) = self
            .desktop_files
            .selection()
            .first()
            .and_then(|path| path.file_name())
        {
            format!("Desktop. {}", file.to_string_lossy())
        } else {
            format!("Desktop {}", space + 1)
        };
        if self.speech.update(text).is_err() {
            self.desktop_files
                .notify("Check the speech engine and audio output".into());
        }
    }
}
