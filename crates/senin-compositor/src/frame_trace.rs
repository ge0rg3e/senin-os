//! Optional diagnostics. Never wait for the consumer on the frame path.
use std::{
    io::Write,
    sync::mpsc::{sync_channel, SyncSender},
    thread,
    time::Instant,
};

#[derive(Default)]
pub(crate) struct FrameFeedback {
    pub callbacks: usize,
    pub deferred: usize,
    pub waiting_ack: usize,
}

#[derive(Default)]
pub(crate) struct Traffic {
    pub native_bytes: u64,
    pub shm_bytes: u64,
    pub dma_frames: u64,
    pub upload_bytes: u64,
    pub wayland_commits: u64,
    pub feedback: FrameFeedback,
    pub popups: usize,
    pub superseded: u64,
}

struct Sample {
    id: u64,
    bounds: crate::geometry::Rectangle,
    start_us: u128,
    paint_us: u128,
    renderer: String,
    traffic: Traffic,
}

pub(crate) struct Trace {
    start: Instant,
    id: u64,
    sender: Option<SyncSender<Sample>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Trace {
    pub fn from_env() -> Option<Self> {
        std::env::var_os("SENIN_FRAME_TRACE")?;
        let (sender, receiver) = sync_channel::<Sample>(256);
        let worker = thread::spawn(move || {
            for s in receiver {
                let t = s.traffic;
                let line = format!(
                    "frame={} start_us={} paint_us={} renderer={} native_bytes={} \
                     shm_bytes={} dma_frames={} upload_bytes={} wayland_commits={} \
                     callbacks={} deferred={} waiting_ack={} superseded={} popups={} x={} y={} height={} width={}\n",
                    s.id,
                    s.start_us,
                    s.paint_us,
                    s.renderer,
                    t.native_bytes,
                    t.shm_bytes,t.dma_frames,
                    t.upload_bytes,
                    t.wayland_commits,
                    t.feedback.callbacks,
                    t.feedback.deferred,
                    t.feedback.waiting_ack,
                    t.superseded,
                    t.popups,
                    s.bounds.loc.x,
                    s.bounds.loc.y,
                    s.bounds.size.h,
                    s.bounds.size.w
                );
                let _ = std::io::stderr().write_all(line.as_bytes());
            }
        });
        Some(Self {
            start: Instant::now(),
            id: 0,
            sender: Some(sender),
            worker: Some(worker),
        })
    }
    pub fn record(
        &mut self,
        frame: Instant,
        bounds: crate::geometry::Rectangle,
        renderer: &str,
        traffic: Traffic,
    ) {
        self.id += 1;
        let _ = self.sender.as_ref().unwrap().try_send(Sample {
            id: self.id,
            bounds,
            start_us: frame.duration_since(self.start).as_micros(),
            paint_us: frame.elapsed().as_micros(),
            renderer: renderer.replace(char::is_whitespace, "_"),
            traffic,
        });
    }
}
impl Drop for Trace {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
