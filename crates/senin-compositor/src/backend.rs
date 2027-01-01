use std::time::Duration;

use rustix::event::{PollFd, PollFlags};

use crate::{
    geometry::{Rectangle, Size},
    host::Host,
    render::Canvas,
    state::{ClipboardRequest, Desktop},
    Error,
};

#[cfg(feature = "drm-backend")]
mod direct;

// The direct backend can enter a nested lock loop during poll. Flush
// client releases before that loop parks the regular desktop.
pub(crate) type ReleaseInput<'a> = dyn FnMut() -> Result<(), Error> + 'a;

#[cfg(feature = "wayland-backend")]
pub(crate) struct Presentation {
    pub timestamp: Duration,
    pub sequence: u64,
    pub vsync: bool,
}

#[cfg(feature = "wayland-backend")]
impl Presentation {
    pub fn estimated() -> Self {
        let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
        Self {
            timestamp: Duration::new(now.tv_sec as u64, now.tv_nsec as u32),
            sequence: 0,
            vsync: false,
        }
    }
}

pub(crate) trait Backend {
    // Synchronous outputs finish inside paint. KMS reports completion later.
    #[cfg(feature = "wayland-backend")]
    fn take_presentation(&mut self) -> Option<Presentation> {
        Some(Presentation::estimated())
    }

    #[cfg(feature = "gbm-backend")]
    fn enable_dma(&mut self, _: &mut crate::wayland::Server) -> Result<(), Error> {
        Err("this backend cannot import DMA-BUFs".into())
    }
    fn size(&self) -> Size;
    fn frame_interval(&self) -> Duration;
    fn refresh_hz(&self) -> u16;
    fn renderer_name(&self) -> &str;
    fn poll_fds<'a>(&'a self, sources: &mut Vec<PollFd<'a>>);
    fn poll(&mut self, desktop: &mut Desktop, _: &mut ReleaseInput<'_>) -> Result<bool, Error>;
    fn paint(
        &mut self,
        desktop: &mut Desktop,
        canvas: &mut Canvas,
        damage: Option<Rectangle>,
    ) -> Result<(), Error>;
    fn update_clipboard(&mut self, desktop: &mut Desktop, requests: Vec<ClipboardRequest>);

    fn update_cursor(&mut self, desktop: &mut Desktop) -> Result<(), Error>;
    fn uses_egl(&self) -> bool {
        false
    }
    fn can_present(&self) -> bool {
        true
    }
    fn wait_timeout(&self) -> Duration {
        Duration::MAX
    }
    fn retain_login(&mut self, _: &Canvas) -> Result<(), Error> {
        Ok(())
    }
    fn focus_greeter(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

pub(crate) fn open(direct: bool, session: bool) -> Result<Box<dyn Backend>, Error> {
    if direct {
        #[cfg(feature = "drm-backend")]
        return Ok(Box::new(direct::Direct::new()?));
        #[cfg(not(feature = "drm-backend"))]
        return Err("the direct display backend requires the drm-backend Cargo feature".into());
    }
    Ok(Box::new(Host::new(session)?))
}

impl Backend for Host {
    #[cfg(feature = "gbm-backend")]
    fn enable_dma(&mut self, server: &mut crate::wayland::Server) -> Result<(), Error> {
        Host::enable_dma(self, server)
    }
    fn size(&self) -> Size {
        self.size
    }
    fn frame_interval(&self) -> Duration {
        self.frame_interval
    }
    fn refresh_hz(&self) -> u16 {
        self.refresh_hz
    }
    fn renderer_name(&self) -> &str {
        self.renderer_name()
    }
    fn poll_fds<'a>(&'a self, sources: &mut Vec<PollFd<'a>>) {
        sources.push(PollFd::from_borrowed_fd(self.fd(), PollFlags::IN));
    }
    fn poll(&mut self, desktop: &mut Desktop, _: &mut ReleaseInput<'_>) -> Result<bool, Error> {
        self.poll(desktop)
    }
    fn paint(
        &mut self,
        desktop: &mut Desktop,
        canvas: &mut Canvas,
        damage: Option<Rectangle>,
    ) -> Result<(), Error> {
        self.paint(desktop, canvas, damage)
    }
    fn update_clipboard(&mut self, desktop: &mut Desktop, requests: Vec<ClipboardRequest>) {
        self.update_clipboard(desktop, requests);
    }
    fn update_cursor(&mut self, desktop: &mut Desktop) -> Result<(), Error> {
        self.update_cursor(desktop)
    }
    fn uses_egl(&self) -> bool {
        self.uses_egl()
    }
    fn wait_timeout(&self) -> Duration {
        // X11 window geometry is monitored on a separate connection. There is
        // no pollable descriptor for its channel here, so wake the compositor
        // at the display cadence while compatibility windows are present.
        // Otherwise desktop cutouts can lag behind a moving external window
        // by the general idle timeout used by the main loop.
        if self.external_window_updates() {
            self.frame_interval
        } else {
            Duration::MAX
        }
    }
    fn retain_login(&mut self, frame: &Canvas) -> Result<(), Error> {
        self.retain_background(frame)
    }
    fn focus_greeter(&mut self) -> Result<(), Error> {
        self.focus_greeter()
    }
}

#[cfg(feature = "wayland-backend")]
pub(crate) struct Headless {
    drag: Option<DragTest>,
    #[cfg(feature = "gbm-backend")]
    gpu: Option<crate::gpu::GbmOutput>,
}

#[cfg(feature = "wayland-backend")]
struct DragTest {
    resize: bool,
    anchor: Option<crate::geometry::Point>,
    start: std::time::Instant,
    next: std::time::Instant,
}

#[cfg(feature = "wayland-backend")]
impl Headless {
    pub fn new(mode: Option<&str>, node: Option<std::ffi::OsString>) -> Result<Self, Error> {
        let mut output = Self {
            drag: None,
            #[cfg(feature = "gbm-backend")]
            gpu: None,
        };
        if let Some(node) = node {
            #[cfg(feature = "gbm-backend")]
            {
                let file = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(node)?;
                output.gpu = Some(crate::gpu::GbmOutput::new(file, output.size(), false)?);
            }
            #[cfg(not(feature = "gbm-backend"))]
            {
                let _ = node;
                return Err("SENIN_RENDER_NODE requires gbm-backend".into());
            }
        }
        let resize = match mode {
            Some("move") => false,
            Some("resize") => true,
            None => return Ok(output),
            _ => return Err("SENIN_HEADLESS_DRAG must be move or resize".into()),
        };
        let now = std::time::Instant::now();
        output.drag = Some(DragTest {
            resize,
            anchor: None,
            start: now,
            next: now,
        });
        Ok(output)
    }
}

#[cfg(feature = "wayland-backend")]
impl Backend for Headless {
    #[cfg(feature = "gbm-backend")]
    fn enable_dma(&mut self, server: &mut crate::wayland::Server) -> Result<(), Error> {
        self.gpu
            .as_ref()
            .ok_or("set SENIN_RENDER_NODE for DMA-BUF")?
            .enable_dma(server)
    }
    fn size(&self) -> Size {
        (1280, 720).into()
    }
    fn frame_interval(&self) -> Duration {
        Duration::from_nanos(1_000_000_000 / 60)
    }
    fn refresh_hz(&self) -> u16 {
        60
    }
    fn renderer_name(&self) -> &str {
        #[cfg(feature = "gbm-backend")]
        if let Some(gpu) = &self.gpu {
            return gpu.name();
        }
        "headless-shm"
    }
    fn poll_fds<'a>(&'a self, _: &mut Vec<PollFd<'a>>) {}
    fn poll(&mut self, desktop: &mut Desktop, _: &mut ReleaseInput<'_>) -> Result<bool, Error> {
        let interval = self.frame_interval();
        let Some(drag) = &mut self.drag else {
            return Ok(true);
        };
        let now = std::time::Instant::now();
        if now < drag.next {
            return Ok(true);
        }
        drag.next = now + interval;
        // A mixed desktop benchmark maps native Files before the browser.
        let Some(bounds) = desktop.focused_wayland_bounds() else {
            return Ok(true);
        };
        let anchor = *drag.anchor.get_or_insert_with(|| {
            let point = if drag.resize {
                bounds.loc + (2, bounds.size.h / 2).into()
            } else {
                bounds.loc + (bounds.size.w / 2, 16).into()
            };
            desktop.motion(point);
            if drag.resize {
                desktop.button(true);
            } else {
                // App title bars can contain tabs or buttons at any position.
                desktop.begin_test_move(point);
            }
            drag.start = now;
            point
        });
        // Use elapsed time so a delayed frame never causes an input burst.
        let phase = (now - drag.start).as_millis() as i32 % 2000;
        let dx = if drag.resize {
            (1000 - (phase - 1000).abs()) / 4
        } else {
            (500 - (phase - 1000).abs()) / 4
        };
        desktop.motion(anchor + (dx, 0).into());
        Ok(true)
    }
    fn wait_timeout(&self) -> Duration {
        self.drag.as_ref().map_or(Duration::MAX, |drag| {
            drag.next
                .saturating_duration_since(std::time::Instant::now())
        })
    }
    fn paint(
        &mut self,
        desktop: &mut Desktop,
        canvas: &mut Canvas,
        _: Option<Rectangle>,
    ) -> Result<(), Error> {
        #[cfg(feature = "gbm-backend")]
        if let Some(gpu) = &mut self.gpu {
            let _frame = gpu.paint(desktop, |_| {})?;
            return Ok(());
        }
        if canvas.size != self.size() {
            *canvas = Canvas::new(self.size());
        }
        desktop.render(canvas, None);
        Ok(())
    }
    fn update_clipboard(&mut self, _: &mut Desktop, _: Vec<ClipboardRequest>) {}
    fn update_cursor(&mut self, _: &mut Desktop) -> Result<(), Error> {
        Ok(())
    }
}
