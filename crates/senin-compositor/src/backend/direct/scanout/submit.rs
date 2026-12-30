//! A driver ioctl may sleep under storage pressure. Pass only the framebuffer
//! handle across threads. GBM buffers and the DRM event queue stay on the seat.
use super::*;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TryRecvError};

struct FlipCard(std::os::fd::OwnedFd);
impl AsFd for FlipCard {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}
impl drm::Device for FlipCard {}
impl drm::control::Device for FlipCard {}

pub(super) struct Worker {
    requests: Option<SyncSender<framebuffer::Handle>>,
    results: Receiver<io::Result<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Worker {
    pub fn new(card: &Card, crtc: crtc::Handle) -> io::Result<Self> {
        let card = FlipCard(card.as_fd().try_clone_to_owned()?);
        Self::spawn(move |fb| card.page_flip(crtc, fb, PageFlipFlags::EVENT, None))
    }

    fn spawn(
        flip: impl Fn(framebuffer::Handle) -> io::Result<()> + Send + 'static,
    ) -> io::Result<Self> {
        let (requests, jobs) = sync_channel(1);
        let (replies, results) = sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("senin-kms".into())
            .spawn(move || {
                while let Ok(fb) = jobs.recv() {
                    let start = Instant::now();
                    let result = flip(fb);
                    let elapsed = start.elapsed();
                    if replies.send(result).is_err() {
                        break;
                    }
                    crate::latency::record_stall(elapsed);
                    if elapsed >= Duration::from_millis(45) {
                        crate::latency::report(format_args!(
                            "event=kms-submit wait_us={}",
                            elapsed.as_micros()
                        ));
                    }
                }
            })?;
        Ok(Self {
            requests: Some(requests),
            results,
            thread: Some(thread),
        })
    }

    pub fn submit(&self, fb: framebuffer::Handle) -> io::Result<()> {
        self.requests
            .as_ref()
            .unwrap()
            .try_send(fb)
            .map_err(|_| io::Error::other("KMS worker unavailable"))
    }

    pub fn poll(&self) -> io::Result<Option<io::Result<()>>> {
        match self.results.try_recv() {
            Ok(result) => Ok(Some(result)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(io::Error::other("KMS worker exited")),
        }
    }

    pub fn drain(&self) {
        let _ = self.results.recv();
    }

    pub fn shutdown(&mut self) {
        self.requests.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[test]
fn blocked_driver_keeps_event_loop_available_and_preserves_busy_error() {
    let (release, gate) = sync_channel(1);
    let (entered, waiting) = sync_channel(1);
    let worker = Worker::spawn(move |_| {
        entered.send(()).unwrap();
        gate.recv_timeout(Duration::from_secs(2)).unwrap();
        Err(io::Error::from_raw_os_error(libc::EBUSY))
    })
    .unwrap();
    let fb = framebuffer::Handle::from(std::num::NonZeroU32::new(1).unwrap());
    worker.submit(fb).unwrap();
    waiting.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(worker.poll().unwrap().is_none());
    release.send(()).unwrap();
    let error = worker
        .results
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::EBUSY));
}
