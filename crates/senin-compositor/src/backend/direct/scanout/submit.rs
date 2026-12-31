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
    results: Receiver<io::Result<Instant>>,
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
                    if replies.send(result.map(|()| start)).is_err() {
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

    pub fn poll(&self) -> io::Result<Option<io::Result<Instant>>> {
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
fn successful_flip_reports_the_start_of_the_driver_call() {
    let (entered, waiting) = sync_channel(1);
    let worker = Worker::spawn(move |_| {
        entered.send(Instant::now()).unwrap();
        Ok(())
    })
    .unwrap();
    let before = Instant::now();
    worker
        .submit(framebuffer::Handle::from(
            std::num::NonZeroU32::new(1).unwrap(),
        ))
        .unwrap();
    let inside = waiting.recv_timeout(Duration::from_secs(2)).unwrap();
    let start = worker
        .results
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .unwrap();
    assert!(before <= start && start <= inside);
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

#[cfg(feature = "gbm-backend")]
#[test]
#[ignore = "requires GBM and permission to allocate an unattached DRM framebuffer"]
fn rejected_flip_can_copy_gpu_scene_to_linear_buffer() -> Result<(), Error> {
    use crate::{geometry::Rectangle, gpu::GbmOutput, render::Scene, state::Desktop};
    use std::fs::OpenOptions;

    // The worker simulates a layout rejection. Never submit to a real CRTC.
    let card = FlipCard(
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(std::env::var_os("SENIN_TEST_DRM_CARD").ok_or("set SENIN_TEST_DRM_CARD")?)?
            .into(),
    );
    let node =
        std::env::var_os("SENIN_RENDER_NODE").unwrap_or_else(|| "/dev/dri/renderD128".into());
    let size = (317, 239).into();
    let mut gpu = GbmOutput::new(
        OpenOptions::new().read(true).write(true).open(node)?,
        size,
        true,
    )?;
    let dir = tempfile::tempdir()?;
    let mut desktop = Desktop::new(dir.path().join("test"), None, size)?;
    let front = gpu.paint(&mut desktop, |_| {})?;
    let worker = Worker::spawn(|_| Err(io::Error::from_raw_os_error(libc::EINVAL)))?;
    worker.submit(framebuffer::Handle::from(
        std::num::NonZeroU32::new(1).unwrap(),
    ))?;
    let result = worker.results.recv_timeout(Duration::from_secs(2))?;
    assert!(layout_rejected(&result.unwrap_err()));

    // Exercise padded pitch and row orientation while the old front stays locked.
    let mut local = Canvas::new(size);
    drop(
        gpu.paint_with_copy(&mut desktop, Some(&mut local), |scene| {
            scene.fill(Rectangle::new((0, 0).into(), (317, 1).into()), 0xff7733);
            scene.fill(Rectangle::new((0, 238).into(), (317, 1).into()), 0x2266bb);
        })?,
    );
    let mut pixels = card.create_dumb_buffer((317, 239), DrmFourcc::Xrgb8888, 32)?;
    let fb = card.add_framebuffer(&pixels, 24, 32)?;
    copy_to_linear(&card, &mut pixels, &local)?;
    let pitch = pixels.pitch() as usize;
    {
        let map = card.map_dumb_buffer(&mut pixels)?;
        for (row, color) in [(0, 0xff7733u32), (1, 0x171c25), (238, 0x2266bb)] {
            let end = row * pitch + 317 * 4;
            assert_eq!(&map[end - 4..end], &color.to_ne_bytes());
        }
    }
    card.destroy_framebuffer(fb)?;
    card.destroy_dumb_buffer(pixels)?;
    drop(front);
    Ok(())
}
