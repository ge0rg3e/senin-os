use super::{Canvas, Desktop, Point, Rectangle, Scene};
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
    saving: Option<Receiver<io::Result<Screenshot>>>,
    recording: Option<(SyncSender<Canvas>, Instant)>,
    encoder: Option<Receiver<io::Result<()>>>,
}

fn destination(
    folder: &str,
    prefix: &str,
    extension: &str,
) -> io::Result<(File, std::path::PathBuf)> {
    let home = env::home_dir()
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("No home directory"))?;
    let directory = home.join(folder);
    fs::create_dir_all(&directory)?;
    let now = SystemTime::now();
    let millis = now
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_millis();
    let seconds = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let date = unsafe {
        let mut tm = std::mem::zeroed();
        let time = seconds as libc::time_t;
        libc::localtime_r(&time, &mut tm);
        let mut buffer = [0u8; 32];
        let length = libc::strftime(
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            c"%Y-%m-%d-%H-%M-%S".as_ptr(),
            &tm,
        );
        std::str::from_utf8(&buffer[..length as usize])
            .unwrap_or("screenshot")
            .to_owned()
    };
    let path = directory.join(format!("{prefix}-{date}-{millis:03}.{extension}"));
    let file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&path)?;
    Ok((file, path))
}

struct Screenshot {
    png: Vec<u8>,
    saved: bool,
}

fn encode_png(scene: Canvas, area: Rectangle) -> io::Result<Vec<u8>> {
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
    image.encode_png().map_err(io::Error::other)
}

fn encode(size: crate::geometry::Size, frames: Receiver<Canvas>) -> io::Result<()> {
    let (output, _) = destination("Videos", "Recording", "mkv")?;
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

    pub(crate) fn capture_notice(&mut self, message: &str) {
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
        self.save_screenshot(scene, area);
    }

    pub(crate) fn can_capture(&self) -> bool {
        self.greeter.is_none()
            && self.shell.is_some()
            && self.grab.is_none()
            && !self.switching()
            && self.capture.saving.is_none()
    }

    pub(crate) fn save_screenshot(&mut self, scene: Canvas, area: Rectangle) {
        let (tx, rx) = mpsc::sync_channel(1);
        self.capture.saving = Some(rx);
        let socket = self.socket.clone();
        thread::spawn(move || {
            let result = encode_png(scene, area).map(|png| {
                // The native file manager can paste the saved file. Image consumers
                // get the same PNG bytes, even if the destination isn't writable.
                let saved = destination("Pictures/Screenshots", "Screenshot", "png")
                    .and_then(|(mut file, path)| {
                        if let Err(error) = file.write_all(&png) {
                            let _ = fs::remove_file(path);
                            return Err(error);
                        }
                        let _ = senin_files::Operation::Mark {
                            paths: vec![path],
                            cut: false,
                        }
                        .run(&socket);
                        Ok(())
                    })
                    .is_ok();
                Screenshot { png, saved }
            });
            let _ = tx.send(result);
        });
    }

    pub(super) fn poll_capture(&mut self) -> Option<Vec<u8>> {
        self.poll_video();
        let result = self.capture.saving.as_ref()?.try_recv();
        if matches!(result, Err(TryRecvError::Empty)) {
            return None;
        }
        self.capture.saving = None;
        match result {
            Ok(Ok(shot)) => {
                if !shot.saved {
                    tracing::warn!("could not save screenshot");
                    self.play_sound(crate::shell::Sound::Error);
                } else {
                    self.play_sound(crate::shell::Sound::Screenshot);
                }
                Some(shot.png)
            }
            _ => {
                self.play_sound(crate::shell::Sound::Error);
                self.capture_notice("Could not capture screen");
                None
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shortcut {
    Screen,
    Region,
}

pub(crate) fn shortcut(symbol: u32, mods: senin_display::Modifiers) -> Option<Shortcut> {
    if mods.ctrl || mods.alt {
        return None;
    }
    match (symbol, mods.logo, mods.shift) {
        (0xff61, false, false) => Some(Shortcut::Screen), // XK_Print
        (0x53 | 0x73, true, true) => Some(Shortcut::Region),
        _ => None,
    }
}

/// A frozen physical frame. Preview marks are never written to the source.
pub(crate) struct Selection {
    pub frame: Canvas,
    pub anchor: Option<Point>,
    pub area: Option<Rectangle>,
}

impl Selection {
    pub fn new(frame: Canvas) -> Self {
        Self {
            frame,
            anchor: None,
            area: None,
        }
    }

    pub fn drag(&mut self, end: Point) {
        let Some(start) = self.anchor else { return };
        let corner = (start.x.min(end.x), start.y.min(end.y)).into();
        let size = ((start.x - end.x).abs(), (start.y - end.y).abs()).into();
        self.area =
            Rectangle::new(corner, size).intersection(Rectangle::from_size(self.frame.size));
    }

    pub fn finish(mut self, desktop: &mut Desktop, point: Point) {
        self.drag(point);
        if let Some(area) = self.area {
            desktop.save_screenshot(self.frame, area);
        }
    }

    pub fn preview(&self, canvas: &mut Canvas) {
        let bounds = Rectangle::from_size(self.frame.size);
        canvas.copy_region_from(&self.frame, bounds);
        canvas.fill_translucent(bounds, 0x071120, 120);
        if let Some(area) = self.area {
            canvas.surface_clipped(bounds, self.frame.size, &self.frame.pixels, area);
            let (x, y, w, h) = (area.loc.x, area.loc.y, area.size.w, area.size.h);
            for (x, y, w, h) in [
                (x, y, w, 1),
                (x, y + h - 1, w, 1),
                (x, y, 1, h),
                (x + w - 1, y, 1, h),
            ] {
                canvas.fill(Rectangle::new((x, y).into(), (w, h).into()), 0xffffff);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reverse_drag_clips_and_excludes_preview() {
        let mut shot = Selection::new(Canvas::new((4, 3).into()));
        shot.frame.pixels[5] = 0x123456;
        shot.anchor = Some((3, 3).into());
        shot.drag((3, 1).into());
        assert_eq!(shot.area, None);
        shot.drag((-2, 1).into());
        let area = shot.area.unwrap();
        assert_eq!(area, Rectangle::new((0, 1).into(), (3, 2).into()));
        let mut preview = Canvas::new(Default::default());
        shot.preview(&mut preview);
        let bytes = encode_png(shot.frame, area).unwrap();
        let image = tiny_skia::Pixmap::decode_png(&bytes).unwrap();
        assert_eq!((image.width(), image.height()), (3, 2));
        assert_eq!(&image.data()[4..8], &[0x12, 0x34, 0x56, 0xff]);
    }
}
