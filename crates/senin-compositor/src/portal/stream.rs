//! The portal owns the process. The renderer never waits on PipeWire or a pipe write.
use crate::geometry::Size;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

const PERIOD: Duration = Duration::from_nanos(1_000_000_000 / 30);

#[derive(Clone, Default)]
pub(crate) struct Output(Arc<Mutex<State>>);
#[derive(Default)]
struct State {
    size: Size,
    generation: u64,
    sink: Option<Sink>,
    windows: Vec<(Target, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub id: crate::windows::WindowId,
    pub size: Size,
}

#[derive(Clone)]
struct Sink {
    frames: SyncSender<Vec<u32>>,
    writable: Arc<AtomicBool>,
    cursor: bool,
    window: Option<Target>,
}

impl Output {
    pub fn reset(&self, size: Size) {
        let mut state = self.0.lock().unwrap();
        state.size = size;
        state.generation = state.generation.wrapping_add(1);
        state.windows.clear();
        state.sink = None;
    }

    pub fn update_windows<'a>(&self, windows: impl Iterator<Item = (Target, &'a str)>) {
        let mut state = self.0.lock().unwrap();
        if state.size == Size::default() {
            return;
        }
        let mut count = 0;
        for (target, title) in windows {
            if let Some((old, text)) = state.windows.get_mut(count) {
                *old = target;
                if text != title {
                    title.clone_into(text);
                }
            } else {
                state.windows.push((target, title.to_owned()));
            }
            count += 1;
        }
        state.windows.truncate(count);
    }

    pub(crate) fn windows(&self) -> Vec<(Target, String)> {
        self.0.lock().unwrap().windows.clone()
    }

    pub(super) fn clear(&self) {
        self.0.lock().unwrap().sink = None;
    }

    pub(super) fn snapshot(&self) -> (Size, u64) {
        let state = self.0.lock().unwrap();
        (state.size, state.generation)
    }
}

#[derive(Default)]
pub(crate) struct Renderer {
    pub output: Output,
    sink: Option<Sink>,
    next: Option<Instant>,
    dirty: bool,
}

impl Renderer {
    #[cfg(feature = "drm-backend")]
    pub fn skip_frame(&mut self) {
        self.dirty = false;
    }

    pub fn active(&self) -> bool {
        self.sink.is_some()
    }

    pub fn window(&self) -> Option<Target> {
        self.sink.as_ref()?.window
    }

    pub fn stop(&mut self, size: Size) {
        self.output.reset(size);
        self.sink = None;
        self.dirty = false;
    }

    pub fn poll(&mut self) -> bool {
        let active = self.active();
        self.sink = self.output.0.lock().unwrap().sink.clone();
        let changed = self.active() != active;
        changed || (self.dirty && self.due())
    }

    fn due(&self) -> bool {
        self.sink
            .as_ref()
            .is_some_and(|s| s.writable.load(Ordering::Acquire))
            && self.next.is_none_or(|t| Instant::now() >= t)
    }

    pub fn wait(&self) -> Duration {
        if self.dirty
            && self
                .sink
                .as_ref()
                .is_some_and(|s| s.writable.load(Ordering::Acquire))
        {
            self.next.map_or(Duration::ZERO, |t| {
                t.saturating_duration_since(Instant::now())
            })
        } else {
            Duration::MAX
        }
    }

    // Some(false) means the requesting application asked for a hidden cursor.
    pub fn begin(&mut self) -> Option<bool> {
        self.dirty = self.active();
        self.due().then(|| self.sink.as_ref().unwrap().cursor)
    }

    pub fn submit(&mut self, pixels: Vec<u32>) {
        let Some(sink) = &self.sink else { return };
        sink.writable.store(false, Ordering::Release);
        if sink.frames.try_send(pixels).is_ok() {
            self.next = Some(Instant::now() + PERIOD);
            self.dirty = false;
        }
    }
}

pub(super) struct Producer {
    child: Child,
    messages: Receiver<String>,
    sink: Sink,
    pub node: Option<u32>,
}

impl Producer {
    pub fn spawn(size: Size, cursor: bool, window: Option<Target>) -> std::io::Result<Self> {
        let mut command = Command::new("/usr/local/libexec/senin-screencast");
        crate::session_child(&mut command);
        let mut child = command
            .args([size.w.to_string(), size.h.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut writer = child.stdin.take().unwrap();
        let reader = BufReader::new(child.stdout.take().unwrap());
        let (tx, messages) = mpsc::channel();
        thread::spawn(move || {
            for line in reader.lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let (frames, rx) = mpsc::sync_channel::<Vec<u32>>(1);
        let writable = Arc::new(AtomicBool::new(true));
        let done = writable.clone();
        thread::spawn(move || {
            while let Ok(pixels) = rx.recv() {
                if writer.write_all(bytemuck::cast_slice(&pixels)).is_err() {
                    break;
                }
                done.store(true, Ordering::Release);
            }
        });
        Ok(Self {
            child,
            messages,
            node: None,
            sink: Sink {
                frames,
                writable,
                cursor,
                window,
            },
        })
    }

    pub fn poll(&mut self, output: &Output, generation: u64) -> bool {
        if !matches!(self.child.try_wait(), Ok(None)) {
            return false;
        }
        let mut state = output.0.lock().unwrap();
        if state.generation != generation
            || self
                .sink
                .window
                .is_some_and(|w| !state.windows.iter().any(|(t, _)| t.id == w.id))
        {
            return false;
        }
        for message in self.messages.try_iter() {
            match message.as_str() {
                "start" if self.node.is_some() => state.sink = Some(self.sink.clone()),
                "pause" => state.sink = None,
                _ if self.node.is_none() => {
                    let Ok(id) = message.parse::<u32>() else {
                        return false;
                    };
                    if id == 0 || id == u32::MAX {
                        return false;
                    }
                    self.node = Some(id);
                }
                _ => return false,
            }
        }
        true
    }
}

impl Drop for Producer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_consumer_does_not_accumulate_frames_or_survive_revocation() {
        let mut renderer = Renderer::default();
        let size = (2, 2).into();
        renderer.output.reset(size);
        let generation = renderer.output.snapshot().1;
        assert_eq!(renderer.begin(), None);
        let (frames, rx) = mpsc::sync_channel(1);
        let writable = Arc::new(AtomicBool::new(true));
        renderer.output.0.lock().unwrap().sink = Some(Sink {
            frames,
            writable: writable.clone(),
            cursor: false,
            window: None,
        });
        assert!(renderer.poll());
        assert_eq!(renderer.begin(), Some(false));
        renderer.submit(vec![0x112233; 4]);
        renderer.next = None;
        assert_eq!(renderer.begin(), None);
        assert_eq!(renderer.wait(), Duration::MAX);
        assert_eq!(rx.recv().unwrap(), vec![0x112233; 4]);
        writable.store(true, Ordering::Release);
        assert!(renderer.poll());
        renderer.stop(size);
        assert_ne!(renderer.output.snapshot().1, generation);
        assert!(!renderer.poll());
        assert_eq!(renderer.begin(), None);
        assert!(rx.try_recv().is_err());
    }
}
