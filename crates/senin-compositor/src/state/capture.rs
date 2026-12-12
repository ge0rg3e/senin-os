use super::{Canvas, Desktop, Rectangle};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Default)]
pub(super) struct Capture {
    saving: Option<Receiver<io::Result<()>>>,
    recording: Option<(SyncSender<Canvas>, Instant)>,
    encoder: Option<Receiver<io::Result<()>>>,
}

fn destination(folder: &str, prefix: &str, extension: &str) -> io::Result<File> {
    let home = env::home_dir()
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("No home directory"))?;
    let directory = home.join(folder);
    fs::create_dir_all(&directory)?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(directory.join(format!("{prefix}-{timestamp}.{extension}")))
}

fn save_png(scene: Canvas, area: Rectangle) -> io::Result<()> {
    let mut image = tiny_skia::Pixmap::new(area.size.w as u32, area.size.h as u32)
        .ok_or_else(|| io::Error::other("Invalid capture size"))?;
    for (row, bytes) in image
        .data_mut()
        .chunks_exact_mut(area.size.w as usize * 4)
        .enumerate()
    {
        let start = ((row as i32 + area.loc.y) * scene.size.w + area.loc.x) as usize;
        for (dst, src) in bytes.chunks_exact_mut(4).zip(&scene.pixels[start..]) {
            let [_, r, g, b] = src.to_be_bytes();
            dst.copy_from_slice(&[r, g, b, 255]);
        }
    }
    let bytes = image.encode_png().map_err(io::Error::other)?;
    destination("Pictures/Screenshots", "Screenshot", "png")?.write_all(&bytes)
}

fn encode(size: crate::geometry::Size, frames: Receiver<Canvas>) -> io::Result<()> {
    let output = destination("Videos", "Recording", "mkv")?;
    let mut child = Command::new("/usr/bin/ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "rawvideo",
            "-pixel_format",
            if cfg!(target_endian = "little") {
                "bgr0"
            } else {
                "0rgb"
            },
            "-video_size",
            &format!("{}x{}", size.w, size.h),
            "-framerate",
            "20",
            "-use_wallclock_as_timestamps",
            "1",
            "-i",
            "pipe:0",
            "-fps_mode",
            "vfr",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-threads",
            "2",
            "-f",
            "matroska",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(output)
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let result = frames
        .iter()
        .try_for_each(|frame| input.write_all(bytemuck::cast_slice(&frame.pixels)));
    drop(input);
    let status = child.wait()?;
    result?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other("Video encoding failed"))
    }
}

impl Desktop {
    pub(crate) fn stop_recording(&mut self) {
        self.redraw |= self.capture.recording.take().is_some();
    }

    pub(super) fn toggle_recording(&mut self) {
        if self.capture.recording.is_some() {
            self.stop_recording();
        } else if self.capture.encoder.is_none() {
            let (tx, frames) = mpsc::sync_channel(1);
            let (done, status) = mpsc::sync_channel(1);
            let size = self.output;
            self.capture.recording = Some((tx, Instant::now()));
            self.capture.encoder = Some(status);
            thread::spawn(move || {
                let _ = done.send(encode(size, frames));
            });
            self.redraw = true;
        }
    }

    pub(super) fn recording(&self) -> bool {
        self.capture.recording.is_some()
    }

    fn poll_video(&mut self) {
        if let Some(result) = self.capture.encoder.as_ref().map(Receiver::try_recv) {
            if !matches!(result, Err(TryRecvError::Empty)) {
                self.stop_recording();
                self.capture.encoder = None;
                self.capture_notice(if matches!(result, Ok(Ok(()))) {
                    "Recording saved in Videos"
                } else {
                    "Could not record screen"
                });
                return;
            }
        }
        let Some((sender, deadline)) = &mut self.capture.recording else {
            return;
        };
        let now = Instant::now();
        if now < *deadline {
            return;
        }
        *deadline = now + Duration::from_millis(50);
        let sender = sender.clone();
        let mut scene = Canvas::new(self.output);
        self.render(&mut scene, None);
        self.redraw = true;
        let _ = sender.try_send(scene);
    }

    fn capture_notice(&mut self, message: &str) {
        if let Some(shell) = &mut self.shell {
            shell.desktop_files.notify(message.to_owned());
            self.redraw = true;
        }
    }

    pub(super) fn screenshot(&mut self, focused: bool) {
        if self.capture.saving.is_some() {
            return;
        }
        let output = Rectangle::from_size(self.output);
        let area = if focused {
            let Some(area) = self
                .top()
                .filter(|w| Some(w.id) == self.focused)
                .and_then(|w| w.bounds.intersection(output))
            else {
                self.capture_notice("Select a window first");
                return;
            };
            area
        } else {
            output
        };
        let mut scene = Canvas::new(self.output);
        self.render(&mut scene, None);
        self.redraw = true;
        let (tx, rx) = mpsc::sync_channel(1);
        self.capture.saving = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(save_png(scene, area));
        });
    }

    pub(super) fn poll_capture(&mut self) {
        self.poll_video();
        if let Some(result) = self.capture.saving.as_ref().map(Receiver::try_recv) {
            let message = match result {
                Err(TryRecvError::Empty) => return,
                Ok(Ok(())) => "Screenshot saved in Pictures/Screenshots",
                _ => "Could not save screenshot",
            };
            self.capture.saving = None;
            self.capture_notice(message);
        }
    }
}
