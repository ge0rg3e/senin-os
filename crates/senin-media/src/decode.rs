use std::{
    fs, io,
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use tiny_skia::{IntSize, Pixmap};

pub const FPS: u32 = 24;
pub const FRAME_TIME: Duration = Duration::from_nanos(1_000_000_000 / FPS as u64);

pub struct Source {
    pub path: PathBuf,
    aspect: f64,
    pub original: (u32, u32),
    pub still: bool,
    pub duration: Option<Duration>,
    pub audio: bool,
}

fn field<'a>(section: &'a str, name: &str) -> Option<&'a str> {
    section.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key == name).then_some(value)
    })
}

impl Source {
    pub fn probe(path: &Path) -> Result<Self, String> {
        let path = fs::canonicalize(path).map_err(|error| error.to_string())?;
        if !path.is_file() {
            return Err("Choose a media file.".into());
        }
        let output = Command::new("ffprobe")
            .args([
                "-v", "error", "-protocol_whitelist", "file",
                "-show_entries",
                "stream=codec_type,width,height,sample_aspect_ratio,duration:stream_disposition=attached_pic:stream_side_data=rotation:format=duration,format_name:format_tags=major_brand",
                "-of", "default",
            ])
            .arg(&path)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("Could not start FFprobe. {error}"))?;
        if !output.status.success() {
            return Err("Could not read this media file.".into());
        }
        let output = String::from_utf8_lossy(&output.stdout);
        let mut streams = output
            .split("[STREAM]")
            .skip(1)
            .filter_map(|stream| stream.split_once("[/STREAM]").map(|(section, _)| section));
        let audio = streams
            .clone()
            .any(|stream| field(stream, "codec_type") == Some("audio"));
        let video = streams
            .find(|stream| {
                field(stream, "codec_type") == Some("video")
                    && field(stream, "DISPOSITION:attached_pic") != Some("1")
            })
            .ok_or("This file has no image or video stream.")?;
        let dimension = |name| -> Result<u32, String> {
            field(video, name)
                .and_then(|value| value.parse::<u32>().ok())
                .filter(|value| *value > 0)
                .ok_or_else(|| "Invalid media dimensions.".into())
        };
        let aspect = field(video, "sample_aspect_ratio")
            .and_then(|value| value.split_once(':'))
            .and_then(|(a, b)| {
                Some(f64::from(a.parse::<u32>().ok()?) / f64::from(b.parse::<u32>().ok()?))
            })
            .filter(|ratio| ratio.is_finite() && *ratio > 0.0)
            .unwrap_or(1.0);
        let mut original = (dimension("width")?, dimension("height")?);
        let (mut width, mut height) = (f64::from(original.0) * aspect, f64::from(original.1));
        if field(video, "rotation")
            .and_then(|value| value.parse::<i32>().ok())
            .is_some_and(|angle| angle.rem_euclid(180) == 90)
        {
            std::mem::swap(&mut width, &mut height);
            original = (original.1, original.0);
        }
        let format = output
            .split_once("[FORMAT]")
            .map_or("", |(_, section)| section);
        let still = field(format, "format_name").is_some_and(|name| {
            name.ends_with("_pipe") || matches!(name, "image2" | "image2pipe" | "ico")
        }) || field(format, "TAG:major_brand") == Some("avif");
        let duration = [video, format].into_iter().find_map(|section| {
            let seconds = field(section, "duration")?.parse::<f64>().ok()?;
            (seconds > 0.0)
                .then(|| Duration::try_from_secs_f64(seconds).ok())
                .flatten()
        });
        Ok(Self {
            path,
            aspect: width / height,
            original,
            still,
            duration,
            audio,
        })
    }

    pub fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into()
    }

    pub fn fit(&self, width: f32, height: f32) -> IntSize {
        if self.still {
            return still_size(self.original);
        }
        let (max_width, max_height) = (960.0, 540.0);
        let width = f64::from(width).floor().clamp(1.0, max_width);
        let height = f64::from(height).floor().clamp(1.0, max_height);
        let height = height.min(width / self.aspect);
        IntSize::from_wh(
            (height * self.aspect).round().max(1.0) as u32,
            height.round().max(1.0) as u32,
        )
        .expect("bounded viewport size")
    }
}

// Keep source pixels for zoom. Bound still frames to 128 MiB and limit extreme panoramas.
fn still_size((w, h): (u32, u32)) -> IntSize {
    let (w, h) = (f64::from(w), f64::from(h));
    let scale = 1.0_f64
        .min(32768. / w.max(h))
        .min((33_554_432. / (w * h)).sqrt());
    IntSize::from_wh(
        (w * scale).floor().max(1.) as u32,
        (h * scale).floor().max(1.) as u32,
    )
    .unwrap()
}

// FFmpeg emits straight RGBA. Pixmap expects premultiplied channels.
fn premultiply(rgba: &mut [u8]) {
    for pixel in rgba.chunks_exact_mut(4) {
        let alpha = u16::from(pixel[3]);
        if alpha != 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
            }
        }
    }
}

pub struct Decode {
    child: Child,
    frames: Arc<Mutex<Frames>>,
    pub audio: bool,
}

#[derive(Default)]
struct Frames {
    latest: Option<(u32, Pixmap)>,
    finished: bool,
}

pub enum Frame {
    Pending,
    Ready(u32, Pixmap),
    Ended,
}

impl Decode {
    pub fn start(
        source: &Source,
        size: IntSize,
        position: Duration,
        playing: bool,
        audio: bool,
    ) -> io::Result<Self> {
        let mut command = Command::new("ffmpeg");
        command.args([
            "-v",
            "error",
            "-nostdin",
            "-protocol_whitelist",
            "file",
            "-threads",
            "2",
            "-filter_threads",
            "1",
        ]);
        if playing {
            command.arg("-re");
        }
        if !position.is_zero() {
            command.args(["-ss", &format!("{:.6}", position.as_secs_f64())]);
        }
        let mut scale = format!(
            "scale={}:{}:flags=fast_bilinear",
            size.width(),
            size.height()
        );
        if source.still {
            scale = format!("scale={}:{}:flags=lanczos", size.width(), size.height());
        }
        if !source.still {
            scale.push_str(",format=rgb24");
        }
        let filter = if playing {
            format!("fps={FPS},{scale}")
        } else {
            scale
        };
        command.arg("-i").arg(&source.path).args([
            "-map",
            "0:V:0",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            &filter,
            "-pix_fmt",
            "rgba",
            "-threads:v",
            "1",
        ]);
        if !playing {
            command.args(["-frames:v", "1"]);
        }
        command.args(["-f", "rawvideo", "pipe:1"]);
        if audio {
            command.env(
                "PIPEWIRE_PROPS",
                "{ application.name = Media node.name = senin-media }",
            );
            command.args([
                "-map",
                "0:a:0",
                "-vn",
                "-sn",
                "-dn",
                "-ac",
                "2",
                "-ar",
                "48000",
                "-c:a",
                "pcm_s16le",
                "-f",
                "alsa",
                "default",
            ]);
        }
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut output = child.stdout.take().expect("piped media output");
        let frames = Arc::new(Mutex::new(Frames::default()));
        let decoded = Arc::clone(&frames);
        let still = source.still;
        thread::spawn(move || {
            let bytes = size.width() as usize * size.height() as usize * 4;
            for index in 0.. {
                let mut rgba = vec![0; bytes];
                if output.read_exact(&mut rgba).is_err() {
                    break;
                }
                if still {
                    premultiply(&mut rgba);
                }
                let frame = Pixmap::from_vec(rgba, size).expect("validated frame size");
                decoded.lock().expect("frame queue").latest = Some((index, frame));
            }
            decoded.lock().expect("frame queue").finished = true;
        });
        Ok(Self {
            child,
            frames,
            audio,
        })
    }

    pub fn frame(&self) -> Frame {
        let mut frames = self.frames.lock().expect("frame queue");
        match frames.latest.take() {
            Some((index, pixels)) => Frame::Ready(index, pixels),
            None if frames.finished => Frame::Ended,
            None => Frame::Pending,
        }
    }
}

impl Drop for Decode {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn has_output() -> bool {
    fs::read_dir("/dev/snd").is_ok_and(|mut devices| {
        devices.any(|device| {
            device.is_ok_and(|device| {
                let name = device.file_name();
                name.to_str()
                    .is_some_and(|name| name.starts_with("pcm") && name.ends_with('p'))
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn still_decode_keeps_native_pixels_within_memory_budget() {
        for size in [(246, 138), (1, 1), (3840, 2160), (3200, 4800)] {
            let frame = still_size(size);
            assert_eq!((frame.width(), frame.height()), size);
        }
        for size in [(65535, 65535), (1, 1000000)] {
            let frame = still_size(size);
            assert!(frame.width() * frame.height() <= 33_554_432);
            assert!(frame.height() <= 32768);
        }
    }

    #[test]
    fn preserve_rgba_for_compositing() {
        let mut pixels = [27, 90, 110, 255, 255, 100, 0, 128, 255, 255, 255, 0];
        premultiply(&mut pixels);
        assert_eq!(pixels, [27, 90, 110, 255, 128, 50, 0, 128, 0, 0, 0, 0]);
    }
}
