use std::{
    fs, io,
    os::fd::{AsFd, AsRawFd, BorrowedFd},
    time::{Duration, Instant},
};

use drm::{
    buffer::{Buffer, DrmFourcc},
    control::{
        connector, crtc, dumbbuffer::DumbBuffer, framebuffer, Device as _, Event, Mode,
        ModeTypeFlags, PageFlipFlags,
    },
};
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use senin_display::{MAX_HEIGHT, MAX_WIDTH};

use crate::{geometry::Size, render::Canvas, Error};

use super::seat::{OpenedDevice, SharedSeat};

#[cfg(feature = "gbm-backend")]
mod gbm_frame;
mod modes;
mod submit;
pub(super) use modes::Modes;

enum Frame {
    Cpu(usize),
    #[cfg(feature = "gbm-backend")]
    Gpu(gbm_frame::GbmFrame),
}

// Only layout rejections can be addressed by changing framebuffer type.
// Busy flips keep their existing deadline. A lost seat or device must stop.
#[cfg(feature = "gbm-backend")]
fn layout_rejected(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::Unsupported
        || matches!(
            error.raw_os_error(),
            Some(libc::EINVAL | libc::ENOSPC | libc::EOPNOTSUPP)
        )
}

const FLIP_TIMEOUT: Duration = Duration::from_secs(2);

// A page flip completes outside the measured frame loop. Separate the
// kernel's presentation timestamp from delays in handling the event. Ignore
// zero or out-of-range timestamps from drivers using a different clock.
fn flip_delays(wait: Duration, event: Duration, now: Duration) -> Option<(Duration, Duration)> {
    if event.is_zero() {
        return None;
    }
    let delivery = now.checked_sub(event)?;
    Some((wait.checked_sub(delivery)?, delivery))
}

fn measured_delays(wait: Duration, event: Duration) -> Option<(Duration, Duration)> {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the kernel writes one timespec to our local variable.
    let ok = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) } == 0;
    let now = Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32);
    flip_delays(wait, event, now).filter(|_| ok)
}

fn report_slow_flip(wait: Duration, delays: Option<(Duration, Duration)>) {
    let wait_us = wait.as_micros();
    if let Some((present, delivery)) = delays {
        crate::latency::report(format_args!(
            "event=kms-delay wait_us={wait_us} present_us={} delivery_us={}",
            present.as_micros(),
            delivery.as_micros()
        ));
    } else {
        crate::latency::report(format_args!("event=kms-delay wait_us={wait_us}"));
    }
}

// Keep a rejected back buffer locked while the driver finishes a previous
// update. Only a successful submission may consume a page-flip event.
struct Retry<T> {
    frame: T,
    due: Instant,
    started: Instant,
    attempts: u8,
}

fn retry_busy<T>(
    frame: T,
    error: &io::Error,
    attempts: u8,
    started: Instant,
    now: Instant,
) -> Result<Retry<T>, T> {
    let deadline = started + FLIP_TIMEOUT;
    if error.raw_os_error() != Some(libc::EBUSY) || now >= deadline {
        return Err(frame);
    }
    Ok(Retry {
        frame,
        // Yield to the input loop between retries. Cap the delay at a
        // 60 Hz frame even when contention lasts hundreds of milliseconds.
        due: (now + Duration::from_millis(1 << attempts.min(4))).min(deadline),
        started,
        attempts: attempts.saturating_add(1),
    })
}

struct Card(OpenedDevice);

impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl drm::Device for Card {}
impl drm::control::Device for Card {}

struct BufferSlot {
    pixels: DumbBuffer,
    framebuffer: framebuffer::Handle,
}

fn copy_to_linear(
    card: &impl drm::control::Device,
    buffer: &mut DumbBuffer,
    canvas: &Canvas,
) -> io::Result<()> {
    if buffer.size() != (canvas.size.w as u32, canvas.size.h as u32) {
        return Err(io::Error::other("linear scanout size changed"));
    }
    let stride = buffer.pitch() as usize;
    let width = canvas.size.w as usize * 4;
    let mut mapping = card.map_dumb_buffer(buffer)?;
    let pixels = bytemuck::cast_slice::<u32, u8>(&canvas.pixels);
    for (dest, source) in mapping
        .chunks_exact_mut(stride)
        .zip(pixels.chunks_exact(width))
    {
        dest[..width].copy_from_slice(source);
    }
    Ok(())
}

// Timing starts at the driver call. The watchdog still starts when the seat
// learns that the call succeeded, even if the driver or event loop stalled.
#[derive(Clone, Copy)]
struct FlipClock {
    submitted: Instant,
    armed: Instant,
}

impl FlipClock {
    fn new(submitted: Instant) -> Self {
        Self {
            submitted,
            armed: Instant::now(),
        }
    }
}

#[derive(Default)]
struct MotionTiming {
    pending: Option<Instant>,
    submitted: Option<Instant>,
}

impl MotionTiming {
    // Retries resubmit the same pixels. Motion during a retry or in-flight
    // flip belongs to the next newly drawn buffer.
    fn submit(&mut self) {
        self.submitted = self.pending.take();
    }

    fn elapsed(&self, observed: Instant, delivery: Duration) -> Option<Duration> {
        observed
            .checked_duration_since(self.submitted?)?
            .checked_sub(delivery)
    }
}

pub(super) struct Scanout {
    connector: connector::Handle,
    previous: crtc::Info,
    previous_connectors: Vec<connector::Handle>,
    mode: Mode,
    buffers: Vec<BufferSlot>,
    front: Option<Frame>,
    worker: submit::Worker,
    submitting: Option<(Frame, u8, Option<Instant>)>,
    flip: Option<(Frame, FlipClock)>,
    #[cfg(feature = "wayland-backend")]
    pub(super) presentation: Option<crate::backend::Presentation>,
    motion: MotionTiming,
    retry: Option<Retry<Frame>>,
    #[cfg(feature = "gbm-backend")]
    gpu: Option<crate::gpu::GbmOutput>,
    #[cfg(feature = "gbm-backend")]
    gbm_rejected: bool,
    // Keep the device FD valid until the last locked buffer retires.
    #[cfg(feature = "gbm-backend")]
    retiring: Option<crate::gpu::GbmOutput>,
    card: Card,
}

fn startup_rank(
    saved: Option<(u16, u16, u16)>,
    size: (u16, u16),
    hz: u16,
    selectable: bool,
    preferred: bool,
) -> (bool, bool, u32, u16) {
    let (w, h) = size;
    (
        selectable && saved == Some((w, h, hz)),
        preferred,
        u32::from(w) * u32::from(h),
        hz,
    )
}

#[test]
fn login_prefers_exact_saved_timing_with_monitor_fallback() {
    let choose = |saved| {
        let options = [
            ((1360, 768), 60, true, true),
            ((1920, 1080), 24, true, false),
            ((1920, 1080), 60, true, false),
            ((1920, 1080), 50, false, false),
        ];
        options
            .into_iter()
            .max_by_key(|&(size, rate, usable, preferred)| {
                startup_rank(saved, size, rate, usable, preferred)
            })
            .unwrap()
    };
    assert_eq!(
        choose(Some((1920, 1080, 60))),
        ((1920, 1080), 60, true, false)
    );
    assert_eq!(choose(Some((1920, 1080, 24))).1, 24);
    for unavailable in [
        None,
        Some((3840, 2160, 60)),
        Some((1920, 1080, 50)),
        Some((1920, 1080, 144)),
    ] {
        assert_eq!(choose(unavailable).0, (1360, 768));
    }
}

// Mode names and type flags can differ between GETCRTC and connector modes.
// Compare the actual signal timings before reusing a running CRTC.
fn same_timing(a: Mode, b: Mode) -> bool {
    a.size() == b.size()
        && a.clock() == b.clock()
        && a.hsync() == b.hsync()
        && a.hskew() == b.hskew()
        && a.vsync() == b.vsync()
        && a.vscan() == b.vscan()
        && a.flags() == b.flags()
}

// DRM_IOCTL_MODE_CLOSEFB releases our reference without disabling scanout.
// The kernel frees the framebuffer when the next compositor replaces it.
fn close_login_fb(card: &impl AsFd, id: u32) -> io::Result<()> {
    let mut args = [id, 0u32];
    // SAFETY: drm_mode_closefb is two u32 fields (fb_id and zero padding).
    let request = libc::_IOWR::<[u32; 2]>(b'd' as u32, 0xd0);
    if unsafe { libc::ioctl(card.as_fd().as_raw_fd(), request, args.as_mut_ptr()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

impl Scanout {
    pub fn open(seat: &SharedSeat) -> Result<Self, Error> {
        if cfg!(target_endian = "big") {
            return Err("the direct backend requires little-endian XRGB pixels".into());
        }
        let mut paths: Vec<_> = fs::read_dir("/dev/dri")?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .and_then(|name| name.strip_prefix("card"))
                    .is_some_and(|suffix| suffix.parse::<u32>().is_ok())
            })
            .collect();
        paths.sort();
        for path in paths {
            let result = OpenedDevice::open(seat, &path)
                .map_err(Error::from)
                .and_then(|device| Self::configure(Card(device)));
            match result {
                Ok(scanout) => return Ok(scanout),
                Err(error) => {
                    tracing::debug!(card = %path.display(), %error, "could not use DRM card")
                }
            }
        }
        Err("no seat-accessible DRM card with a connected output and usable mode".into())
    }

    fn configure(card: Card) -> Result<Self, Error> {
        let resources = card.resource_handles()?;
        let connectors: Vec<_> = resources
            .connectors()
            .iter()
            .filter_map(|&id| card.get_connector(id, true).ok())
            .collect();
        let route = |connector: &connector::Info| {
            connector
                .current_encoder()
                .and_then(|id| card.get_encoder(id).ok())
                .and_then(|encoder| encoder.crtc())
        };
        let saved = crate::shell::startup_display();
        let (connector, mode, previous) = connectors
            .iter()
            .filter(|connector| connector.state() == connector::State::Connected)
            .find_map(|connector| {
                let mode = connector
                    .modes()
                    .iter()
                    .copied()
                    .filter(|mode| {
                        let (w, h) = mode.size();
                        w > 0 && h > 0 && u32::from(w) <= MAX_WIDTH && u32::from(h) <= MAX_HEIGHT
                    })
                    .max_by_key(|mode| {
                        startup_rank(
                            saved,
                            mode.size(),
                            modes::hz(*mode),
                            modes::selectable(*mode),
                            mode.mode_type().contains(ModeTypeFlags::PREFERRED),
                        )
                    })?;
                let crtc = route(connector).or_else(|| {
                    connector
                        .encoders()
                        .iter()
                        .filter_map(|&id| card.get_encoder(id).ok())
                        .flat_map(|encoder| resources.filter_crtcs(encoder.possible_crtcs()))
                        .find(|&crtc| connectors.iter().all(|other| route(other) != Some(crtc)))
                })?;
                Some((connector.handle(), mode, card.get_crtc(crtc).ok()?))
            })
            .ok_or("no compatible connected DRM output")?;
        let previous_connectors = connectors
            .iter()
            .filter(|connector| route(connector) == Some(previous.handle()))
            .map(connector::Info::handle)
            .collect();
        let mut scanout = Self {
            worker: submit::Worker::new(&card, previous.handle())?,
            submitting: None,
            card,
            connector,
            previous,
            previous_connectors,
            mode,
            buffers: Vec::with_capacity(2),
            front: None,
            flip: None,
            #[cfg(feature = "wayland-backend")]
            presentation: None,
            motion: MotionTiming::default(),
            retry: None,
            #[cfg(feature = "gbm-backend")]
            gpu: None,
            #[cfg(feature = "gbm-backend")]
            gbm_rejected: false,
            #[cfg(feature = "gbm-backend")]
            retiring: None,
        };
        let (w, h) = mode.size();
        #[cfg(feature = "gbm-backend")]
        if std::env::var("SENIN_RENDERER").as_deref() != Ok("software") {
            match crate::gpu::GbmOutput::new(&scanout.card, scanout.size(), true) {
                Ok(gpu) => scanout.gpu = Some(gpu),
                Err(error) => tracing::warn!(%error,"GBM unavailable, using CPU scanout"),
            }
        }
        if !scanout.accelerated() {
            scanout.ensure_cpu_buffers()?;
        }
        tracing::info!(
            width = w,
            height = h,
            refresh_hz = mode.vrefresh(),
            "opened direct scanout"
        );
        Ok(scanout)
    }

    pub fn accelerated(&self) -> bool {
        #[cfg(feature = "gbm-backend")]
        {
            self.gpu.is_some()
        }
        #[cfg(not(feature = "gbm-backend"))]
        {
            false
        }
    }

    pub fn renderer_name(&self) -> &str {
        #[cfg(feature = "gbm-backend")]
        if let Some(gpu) = &self.gpu {
            return gpu.name();
        }
        "CPU/DRM/KMS"
    }

    fn ensure_cpu_buffers(&mut self) -> io::Result<()> {
        let (w, h) = self.mode.size();
        while self.buffers.len() < 2 {
            let pixels = self.card.create_dumb_buffer(
                (u32::from(w), u32::from(h)),
                DrmFourcc::Xrgb8888,
                32,
            )?;
            match self.card.add_framebuffer(&pixels, 24, 32) {
                Ok(framebuffer) => self.buffers.push(BufferSlot {
                    pixels,
                    framebuffer,
                }),
                Err(error) => {
                    let _ = self.card.destroy_dumb_buffer(pixels);
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    pub fn size(&self) -> Size {
        let (w, h) = self.mode.size();
        (i32::from(w), i32::from(h)).into()
    }

    pub fn refresh_hz(&self) -> u16 {
        modes::hz(self.mode)
    }

    pub fn pointer_motion(&mut self, dispatched: Instant) {
        self.motion.pending = Some(dispatched);
    }

    pub fn can_present(&self) -> bool {
        self.submitting.is_none() && self.flip.is_none() && self.retry.is_none()
    }

    pub fn wait_timeout(&self) -> Duration {
        // A successful submission wakes poll via the DRM event. An ioctl
        // error has no event, so bound the delay before noticing a retry.
        if self.submitting.is_some() {
            return Duration::from_millis(16);
        }
        self.retry.as_ref().map_or(Duration::MAX, |r| {
            r.due.saturating_duration_since(Instant::now())
        })
    }

    // A rejected asynchronous flip produces no completion event. Ask the
    // desktop for a new frame even when all clients have stopped drawing.
    pub fn dispatch(&mut self) -> io::Result<bool> {
        if self.submitting.is_some() {
            let Some(result) = self.worker.poll()? else {
                return Ok(false);
            };
            let (frame, attempts, busy_since) = self.submitting.take().unwrap();
            #[cfg(feature = "gbm-backend")]
            if let (Frame::Gpu(_), Err(error)) = (&frame, &result) {
                if layout_rejected(error) {
                    self.reject_gbm(error);
                    return Ok(true);
                }
            }
            self.finish_submit(frame, attempts, busy_since, false, result)?;
        }
        if let Some(retry) = self.retry.take_if(|r| Instant::now() >= r.due) {
            self.try_submit(retry.frame, retry.attempts, Some(retry.started))?;
            return Ok(false);
        }
        let Some(clock) = self.flip.as_ref().map(|(_, clock)| *clock) else {
            return Ok(false);
        };
        if poll(
            &mut [PollFd::new(&self.card, PollFlags::IN)],
            Some(&Timespec::default()),
        )? != 0
        {
            for event in self.card.receive_events()? {
                let Event::PageFlip(event) = event else {
                    continue;
                };
                if event.crtc != self.previous.handle() {
                    continue;
                }
                let Some((next, _)) = self.flip.take() else {
                    break;
                };
                let observed = Instant::now();
                let wait = observed.duration_since(clock.submitted);
                #[cfg(feature = "wayland-backend")]
                {
                    let mut stamp = crate::backend::Presentation::estimated();
                    if flip_delays(wait, event.duration, stamp.timestamp).is_some() {
                        stamp.timestamp = event.duration;
                    }
                    stamp.sequence = u64::from(event.frame);
                    stamp.vsync = true;
                    self.presentation = Some(stamp);
                }
                let slow = wait >= Duration::from_millis(50);
                let delays = if slow || tracing::enabled!(tracing::Level::TRACE) {
                    measured_delays(wait, event.duration)
                } else {
                    None
                };
                if slow {
                    report_slow_flip(wait, delays);
                }
                if let Some(old) = self.front.replace(next) {
                    drop(old);
                }
                #[cfg(feature = "gbm-backend")]
                self.retiring.take();
                tracing::trace!(
                    present_us = delays.map(|(p, _)| p.as_micros() as u64),
                    delivery_us = delays.map(|(_, d)| d.as_micros() as u64),
                    motion_us = delays
                        .and_then(|(_, d)| self.motion.elapsed(observed, d))
                        .map(|d| d.as_micros() as u64),
                    sequence = event.frame,
                    kms_us = event.duration.as_micros() as u64,
                    wait_us = wait.as_micros() as u64,
                    "KMS page flip completed"
                );
            }
        }
        if self.flip.is_some() && clock.armed.elapsed() > FLIP_TIMEOUT {
            crate::latency::report(format_args!(
                "event=kms-timeout wait_us={}",
                clock.submitted.elapsed().as_micros()
            ));
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "DRM page flip did not complete",
            ));
        }
        Ok(false)
    }

    pub(super) fn invalidate_after_resume(&mut self) {
        #[cfg(feature = "gbm-backend")]
        if let Some(gpu) = &mut self.gpu {
            gpu.invalidate_after_resume();
        }
    }

    // logind preserves the open DRM file across a pause. Keep the GBM device
    // and EGL imports attached to it. Never show the old desktop on re-entry.
    pub fn resume_locked(&mut self) -> io::Result<()> {
        self.invalidate_after_resume();
        self.motion = MotionTiming::default();
        // Finish the old ioctl before replacing its framebuffer. Retain the
        // buffer through the synchronous modeset even if the flip succeeded.
        if let Some((frame, _, _)) = self.submitting.take() {
            self.worker.drain();
            self.flip = Some((frame, FlipClock::new(Instant::now())));
        }
        self.ensure_cpu_buffers()?;
        // A synchronous modeset retires any flip left in flight on the old VT.
        let mut blank = self.card.create_dumb_buffer(
            (self.size().w as u32, self.size().h as u32),
            DrmFourcc::Xrgb8888,
            32,
        )?;
        self.card.map_dumb_buffer(&mut blank)?.fill(0);
        let fb = self.card.add_framebuffer(&blank, 24, 32)?;
        self.card.set_crtc(
            self.previous.handle(),
            Some(fb),
            (0, 0),
            &[self.connector],
            Some(self.mode),
        )?;
        if let Some(retry) = self.retry.take() {
            drop(retry.frame);
        }
        if let Some((frame, _)) = self.flip.take() {
            drop(frame);
        }
        if let Some(front) = self.front.take() {
            drop(front);
        }
        let old = std::mem::replace(
            &mut self.buffers[0],
            BufferSlot {
                pixels: blank,
                framebuffer: fb,
            },
        );
        self.front = Some(Frame::Cpu(0));
        self.card.destroy_framebuffer(old.framebuffer)?;
        self.card.destroy_dumb_buffer(old.pixels)?;
        // A page-flip event from before the modeset must not retire the first
        // new frame before it reaches the screen.
        while poll(
            &mut [PollFd::new(&self.card, PollFlags::IN)],
            Some(&Timespec::default()),
        )? != 0
        {
            self.card.receive_events()?.for_each(drop);
        }
        Ok(())
    }

    fn finish_login_flip(&mut self) -> io::Result<()> {
        let until = Instant::now() + Duration::from_millis(120);
        while !self.can_present() {
            let remaining = until.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let wait = remaining.min(self.wait_timeout());
            let timeout = Timespec {
                tv_sec: 0,
                tv_nsec: wait.subsec_nanos().into(),
            };
            poll(
                &mut [PollFd::new(&self.card, PollFlags::IN)],
                Some(&timeout),
            )?;
            self.dispatch()?;
        }
        Ok(())
    }

    pub fn retain_login(&mut self, canvas: &Canvas) -> io::Result<()> {
        // Only a freshly rendered, credential-free sign-in frame may be
        // inherited by the next DRM master. Never retain the current UI.
        if canvas.size != self.size() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.finish_login_flip()?;
        self.paint(canvas)?;
        self.finish_login_flip()?;
        let index = match self.front {
            Some(Frame::Cpu(index)) => index,
            _ => return Err(io::Error::other("no login framebuffer")),
        };
        close_login_fb(&self.card, self.buffers[index].framebuffer.into())?;
        // Skip console restoration and RMFB only after CLOSEFB succeeded.
        // On unsupported kernels the regular Drop path remains intact.
        self.front = None;
        let slot = self.buffers.swap_remove(index);
        let _ = self.card.destroy_dumb_buffer(slot.pixels);
        Ok(())
    }

    pub fn paint(&mut self, canvas: &Canvas) -> io::Result<()> {
        self.ensure_cpu_buffers()?;
        let back = if matches!(self.front, Some(Frame::Cpu(0))) {
            1
        } else {
            0
        };
        copy_to_linear(&self.card, &mut self.buffers[back].pixels, canvas)?;
        self.submit(Frame::Cpu(back))
    }

    #[cfg(feature = "gbm-backend")]
    pub fn enable_dma(&self, server: &mut crate::wayland::Server) -> Result<(), Error> {
        self.gpu
            .as_ref()
            .ok_or("direct DMA-BUF requires accelerated GBM scanout")?
            .enable_scanout_dma(server)
    }

    #[cfg(feature = "gbm-backend")]
    pub fn take_capture(&mut self) -> Option<Canvas> {
        self.gpu.as_mut()?.take_capture()
    }

    #[cfg(feature = "gbm-backend")]
    fn reject_gbm(&mut self, error: &io::Error) {
        self.gbm_rejected = true;
        tracing::warn!(%error, "KMS rejected GBM framebuffer, switching to linear scanout");
        crate::latency::report(format_args!("event=kms-linear-fallback error={error}"));
    }

    #[cfg(feature = "gbm-backend")]
    fn retire_gpu(&mut self) {
        let gpu = self.gpu.take();
        if matches!(self.front, Some(Frame::Gpu(_))) {
            self.retiring = gpu;
        }
    }

    #[cfg(feature = "gbm-backend")]
    pub fn paint_gpu(
        &mut self,
        desktop: &mut crate::state::Desktop,
        canvas: &mut Canvas,
        require_gpu: bool,
        overlay: impl FnOnce(&mut crate::gpu::Renderer),
    ) -> Result<bool, Error> {
        let size = self.size();
        let Some(gpu) = &mut self.gpu else {
            return if require_gpu {
                Err("lost GBM scanout".into())
            } else {
                Ok(false)
            };
        };
        if self.gbm_rejected {
            if !require_gpu {
                self.retire_gpu();
                return Ok(false);
            }
            // Imported clients have no CPU pixels. Keep their EGL context and
            // copy only the completed scene into a linear KMS framebuffer.
            if canvas.size != size {
                *canvas = Canvas::new(size);
            }
            drop(gpu.paint_with_copy(desktop, Some(canvas), overlay)?);
            self.paint(canvas)?;
            return Ok(true);
        }
        let bo = match gpu.paint(desktop, overlay) {
            Ok(bo) => bo,
            Err(error) if require_gpu => return Err(error),
            Err(error) => {
                tracing::warn!(%error, "GPU rendering failed, switching to CPU");
                self.retire_gpu();
                desktop.redraw = true;
                return Ok(false);
            }
        };
        let result = gbm_frame::GbmFrame::new(&self.card, bo).and_then(|frame| {
            crate::latency::mark("framebuffer");
            self.submit(Frame::Gpu(frame))
        });
        if let Err(error) = result {
            if matches!(
                error.raw_os_error(),
                Some(libc::ENODEV | libc::EACCES | libc::EPERM | libc::EIO)
            ) {
                return Err(error.into());
            }
            if !require_gpu {
                tracing::warn!(%error, "GBM presentation failed, switching to CPU");
                self.retire_gpu();
                desktop.redraw = true;
                return Ok(false);
            }
            if !layout_rejected(&error) {
                return Err(error.into());
            }
            self.reject_gbm(&error);
            desktop.redraw = true;
            // The overlay was consumed before the rejected modeset. Render
            // again on the next iteration with readback enabled.
            return Ok(true);
        }
        crate::latency::mark("queue-flip");
        Ok(true)
    }

    fn submit(&mut self, frame: Frame) -> io::Result<()> {
        #[cfg(feature = "wayland-backend")]
        {
            // A rejected flip must never inherit the preceding timestamp.
            self.presentation = None;
        }
        self.motion.submit();
        self.try_submit(frame, 0, None)
    }

    fn try_submit(
        &mut self,
        frame: Frame,
        attempts: u8,
        busy_since: Option<Instant>,
    ) -> io::Result<()> {
        debug_assert!(self.can_present());
        let fb = match &frame {
            Frame::Cpu(index) => self.buffers[*index].framebuffer,
            #[cfg(feature = "gbm-backend")]
            Frame::Gpu(frame) => frame.framebuffer,
        };
        let initial = self.front.is_none();
        // Avoid retraining the display link during the greeter-to-desktop
        // transition. If the driver rejects the new buffer, modeset as usual.
        if initial
            && std::env::var_os("SENIN_LOGIN_ACTIVATION").is_some()
            && self.previous_connectors.as_slice() == [self.connector]
            && self.previous.position() == (0, 0)
            && self.previous.framebuffer().is_some()
            && self
                .previous
                .mode()
                .is_some_and(|old| same_timing(old, self.mode))
        {
            let submitted = Instant::now();
            match self
                .card
                .page_flip(self.previous.handle(), fb, PageFlipFlags::EVENT, None)
            {
                Ok(()) => {
                    self.flip = Some((frame, FlipClock::new(submitted)));
                    crate::latency::report(format_args!("event=login-display action=page-flip"));
                    return Ok(());
                }
                Err(error) => {
                    crate::latency::report(format_args!("event=login-flip-rejected error={error}"))
                }
            }
        }
        let result = if initial {
            crate::latency::report(format_args!(
                "event=login-display action=modeset previous={:?} target={:?}",
                self.previous.mode().map(|m| (m.size(), modes::hz(m))),
                (self.mode.size(), modes::hz(self.mode))
            ));
            let submitted = Instant::now();
            self.card
                .set_crtc(
                    self.previous.handle(),
                    Some(fb),
                    (0, 0),
                    &[self.connector],
                    Some(self.mode),
                )
                .map(|()| submitted)
        } else {
            self.worker.submit(fb)?;
            self.submitting = Some((frame, attempts, busy_since));
            return Ok(());
        };
        self.finish_submit(frame, attempts, busy_since, initial, result)
    }

    fn finish_submit(
        &mut self,
        frame: Frame,
        attempts: u8,
        busy_since: Option<Instant>,
        initial: bool,
        result: io::Result<Instant>,
    ) -> io::Result<()> {
        let submitted = match result {
            Ok(start) => start,
            Err(error) => {
                let frame = if initial {
                    frame
                } else {
                    let now = Instant::now();
                    match retry_busy(frame, &error, attempts, busy_since.unwrap_or(now), now) {
                        Ok(retry) => {
                            if retry.attempts == 6 {
                                crate::latency::report(format_args!(
                                    "event=kms-busy wait_us={}",
                                    now.duration_since(retry.started).as_micros()
                                ));
                            }
                            tracing::debug!(
                                attempt = retry.attempts,
                                "deferring busy KMS page flip"
                            );
                            self.retry = Some(retry);
                            return Ok(());
                        }
                        Err(frame) => frame,
                    }
                };
                crate::latency::report(format_args!(
                    "event=kms-failed initial={initial} attempts={attempts} error={error}"
                ));
                tracing::error!(initial, attempts, %error, "KMS submission failed");
                drop(frame);
                return Err(error);
            }
        };
        if let Some(started) = busy_since.filter(|_| attempts >= 6) {
            crate::latency::report(format_args!(
                "event=kms-recovered attempts={attempts} wait_us={}",
                started.elapsed().as_micros()
            ));
        }
        if initial {
            #[cfg(feature = "wayland-backend")]
            {
                self.presentation = Some(crate::backend::Presentation::estimated());
            }
            self.front = Some(frame);
        } else {
            self.flip = Some((frame, FlipClock::new(submitted)));
        }
        Ok(())
    }
}

impl AsFd for Scanout {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.card.as_fd()
    }
}

impl Drop for Scanout {
    fn drop(&mut self) {
        self.worker.shutdown();
        if self.front.is_some() {
            let _ = self.card.set_crtc(
                self.previous.handle(),
                self.previous.framebuffer(),
                self.previous.position(),
                &self.previous_connectors,
                self.previous.mode(),
            );
        }
        self.submitting.take();
        if let Some(retry) = self.retry.take() {
            drop(retry.frame);
        }
        if let Some((frame, _)) = self.flip.take() {
            drop(frame);
        }
        if let Some(frame) = self.front.take() {
            drop(frame);
        }
        for slot in self.buffers.drain(..) {
            let _ = self.card.destroy_framebuffer(slot.framebuffer);
            let _ = self.card.destroy_dumb_buffer(slot.pixels);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_is_tied_to_the_drawn_buffer_until_the_next_submission() {
        let ms = Duration::from_millis;
        let start = Instant::now();
        let mut motion = MotionTiming::default();
        motion.pending = Some(start);
        motion.pending = Some(start + ms(2));
        motion.submit();
        motion.pending = Some(start + ms(21));
        // A later input event arrived before the earlier flip was processed.
        assert_eq!(motion.elapsed(start + ms(24), ms(8)), Some(ms(14)));
        motion.submit();
        assert_eq!(motion.elapsed(start + ms(24), ms(8)), None);
        assert_eq!(motion.elapsed(start + ms(35), ms(3)), Some(ms(11)));
        motion.submit();
        assert_eq!(motion.elapsed(start + ms(50), ms(1)), None);
    }

    #[test]
    fn slow_flip_distinguishes_display_wait_from_late_event_delivery() {
        let ms = Duration::from_millis;
        assert_eq!(
            flip_delays(ms(100), ms(1016), ms(1100)),
            Some((ms(16), ms(84)))
        );
        assert_eq!(
            flip_delays(ms(100), ms(1099), ms(1100)),
            Some((ms(99), ms(1)))
        );
        for invalid in [ms(0), ms(999), ms(1101)] {
            assert_eq!(flip_delays(ms(100), invalid, ms(1100)), None);
        }
    }

    #[test]
    fn unsupported_closefb_returns_an_error_for_normal_cleanup() {
        let file = std::fs::File::open("/dev/null").unwrap();
        assert_eq!(
            close_login_fb(&file, 1).unwrap_err().raw_os_error(),
            Some(libc::ENOTTY)
        );
    }

    #[test]
    #[ignore = "requires a running DRM display and permission to allocate an offscreen framebuffer"]
    fn login_handoff_on_active_card_without_changing_scanout() -> Result<(), Error> {
        struct TestCard(std::fs::File);
        impl AsFd for TestCard {
            fn as_fd(&self) -> BorrowedFd<'_> {
                self.0.as_fd()
            }
        }
        impl drm::Device for TestCard {}
        impl drm::control::Device for TestCard {}
        let path = std::env::var_os("SENIN_TEST_DRM_CARD").ok_or("set SENIN_TEST_DRM_CARD")?;
        let card = TestCard(
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path)?,
        );
        // No modeset, page flip or master acquisition. Only close our own
        // small, unattached framebuffer, never the active compositor's.
        let pixels = card.create_dumb_buffer((64, 64), DrmFourcc::Xrgb8888, 32)?;
        let fb = card.add_framebuffer(&pixels, 24, 32)?;
        close_login_fb(&card, fb.into())?;
        card.destroy_dumb_buffer(pixels)?;
        for handle in card.resource_handles()?.connectors() {
            let connector = card.get_connector(*handle, false)?;
            let Some(encoder) = connector.current_encoder() else {
                continue;
            };
            let Some(crtc) = card.get_encoder(encoder)?.crtc() else {
                continue;
            };
            let Some(active) = card.get_crtc(crtc)?.mode() else {
                continue;
            };
            assert!(
                connector.modes().iter().any(|m| same_timing(active, *m)),
                "{active:?}"
            );
            for mode in connector.modes() {
                if active.size() != mode.size() || modes::hz(active) != modes::hz(*mode) {
                    assert!(!same_timing(active, *mode));
                }
            }
            return Ok(());
        }
        Err("no running display".into())
    }

    #[test]
    fn busy_flip_keeps_one_buffer_and_bounds_backoff() {
        let busy = io::Error::from_raw_os_error(libc::EBUSY);
        let start = Instant::now();
        let mut now = start;
        let mut buffer = Box::new(42);
        let address = std::ptr::from_ref(&*buffer);
        for n in 0..5 {
            let retry = retry_busy(buffer, &busy, n, start, now).unwrap();
            assert_eq!(retry.attempts, n + 1);
            assert!(retry.due > now);
            now = retry.due;
            buffer = retry.frame;
        }
        assert_eq!(now - start, Duration::from_millis(31));
        // A temporary stall beyond the original 31 ms retry window
        // must not disconnect the session or queue extra frames.
        let mut attempts = 5;
        while now < start + FLIP_TIMEOUT {
            let retry = retry_busy(buffer, &busy, attempts, start, now).unwrap();
            assert!(retry.due > now && retry.due <= now + Duration::from_millis(16));
            assert_eq!(retry.started, start);
            attempts = retry.attempts;
            now = retry.due;
            buffer = retry.frame;
        }
        assert_eq!(now, start + FLIP_TIMEOUT);
        let buffer = retry_busy(buffer, &busy, attempts, start, now)
            .err()
            .unwrap();
        assert_eq!(std::ptr::from_ref(&*buffer), address);
    }

    #[cfg(feature = "gbm-backend")]
    #[test]
    fn only_layout_errors_select_linear_scanout() {
        for code in [libc::EINVAL, libc::ENOSPC, libc::EOPNOTSUPP] {
            assert!(layout_rejected(&io::Error::from_raw_os_error(code)));
        }
        for code in [
            libc::EBUSY,
            libc::ENODEV,
            libc::EACCES,
            libc::EPERM,
            libc::EIO,
        ] {
            assert!(!layout_rejected(&io::Error::from_raw_os_error(code)));
        }
    }

    #[test]
    fn lost_device_and_permission_failures_are_never_retried() {
        for code in [libc::ENODEV, libc::EACCES, libc::EINVAL, libc::EIO] {
            assert!(retry_busy(
                42,
                &io::Error::from_raw_os_error(code),
                0,
                Instant::now(),
                Instant::now()
            )
            .is_err());
        }
    }
}
