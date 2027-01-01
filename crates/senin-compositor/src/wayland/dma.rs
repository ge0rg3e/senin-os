//! Cached wl_buffer imports, per-commit acquire points and per-paint retirement.
use super::{Connection, Protocol, Server};
use crate::{
    gpu::import::{Importer, Texture},
    Error,
};
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use smithay::{
    backend::{
        allocator::{dmabuf::Dmabuf, Format, Modifier},
        drm::DrmDeviceFd,
    },
    delegate_dmabuf, delegate_drm_syncobj,
    reexports::wayland_server::{protocol::wl_buffer::WlBuffer, Client, Resource},
    wayland::{
        compositor::SurfaceData,
        dmabuf::{DmabufFeedbackBuilder, DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        drm_syncobj::{
            supports_syncobj_eventfd, DrmSyncPoint, DrmSyncobjCachedState, DrmSyncobjHandler,
            DrmSyncobjState,
        },
    },
};
use std::{
    collections::{HashMap, VecDeque},
    io,
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::fs::MetadataExt,
    },
    rc::Rc,
    sync::Arc,
};

const MAX_IMPORTS: usize = 64;
const MAX_IN_FLIGHT: usize = 3;

pub(super) struct Dma {
    importer: Importer,
    globals: DmabufState,
    implicit: Option<DmabufGlobal>,
    sync: Option<DrmSyncobjState>,
    pub textures: HashMap<WlBuffer, Rc<Texture>>,
    waiting: Vec<(Rc<Lease>, usize)>,
    flights: VecDeque<(OwnedFd, Vec<Rc<Lease>>)>,
}

#[derive(Default)]
pub(super) struct Points {
    acquire: Option<DrmSyncPoint>,
    release: Option<DrmSyncPoint>,
}
impl Points {
    pub fn explicit(&self) -> bool {
        self.release.is_some()
    }
    pub fn take(states: &SurfaceData) -> Self {
        let mut cache = states.cached_state.get::<DrmSyncobjCachedState>();
        let current = cache.current();
        Self {
            acquire: current.acquire_point.take(),
            release: current.release_point.take(),
        }
    }
}
impl Drop for Points {
    fn drop(&mut self) {
        if let Some(point) = self.release.take() {
            if let Err(error) = point.signal() {
                tracing::warn!(%error,"DMA-BUF release failed");
            }
        }
    }
}

pub(super) struct Lease {
    pub texture: Rc<Texture>,
    buffer: WlBuffer,
    points: Points,
    acquire: Option<Arc<OwnedFd>>,
}

impl Lease {
    #[cfg(test)]
    pub(super) fn set_test_acquire(&mut self, fd: OwnedFd) {
        self.acquire = Some(Arc::new(fd));
    }

    pub fn new(texture: Rc<Texture>, buffer: WlBuffer, points: Points) -> io::Result<Rc<Self>> {
        let acquire = points
            .acquire
            .as_ref()
            .map(DrmSyncPoint::eventfd)
            .transpose()?;
        Ok(Rc::new(Self {
            texture,
            buffer,
            points,
            acquire,
        }))
    }
    fn fd(&self, index: usize) -> BorrowedFd<'_> {
        match &self.acquire {
            Some(fd) => fd.as_fd(),
            None => self.texture.buffer.handles().nth(index).unwrap(),
        }
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        // Explicit clients receive timeline signals instead of wl_buffer.release.
        if self.points.release.is_none() && self.buffer.is_alive() {
            self.buffer.release();
        }
    }
}

fn ready(fd: BorrowedFd<'_>) -> io::Result<bool> {
    let mut fds = [PollFd::from_borrowed_fd(fd, PollFlags::IN)];
    poll(&mut fds, Some(&Timespec::default()))?;
    let events = fds[0].revents();
    if events.intersects(PollFlags::ERR | PollFlags::NVAL | PollFlags::HUP) {
        return Err(io::Error::other("invalid DMA-BUF fence"));
    }
    Ok(events.contains(PollFlags::IN))
}

pub(super) fn brave_executable(path: &std::path::Path) -> bool {
    path == std::path::Path::new("/opt/brave.com/brave/brave")
        || path == std::path::Path::new("/opt/brave.com/brave-origin/brave")
}

fn brave_client(client: &Client) -> bool {
    client.get_data::<Connection>().is_some_and(|c| c.brave)
}

fn implicit_layouts(formats: &[Format]) -> Vec<Format> {
    let mut implicit = Vec::new();
    for format in formats {
        let layout = Format {
            code: format.code,
            modifier: Modifier::Invalid,
        };
        if !implicit.contains(&layout) {
            implicit.push(layout);
        }
    }
    implicit
}

impl Server {
    pub fn enable_dma(&mut self, importer: Importer, fd: OwnedFd) -> Result<(), Error> {
        let file = std::fs::File::from(fd);
        let id = file.metadata()?.rdev();
        if libc::major(id) != 226 || !(128..192).contains(&libc::minor(id)) {
            return Err("DMA-BUF preview requires a DRM render node".into());
        }
        let feedback = DmabufFeedbackBuilder::new(id, importer.formats.iter().copied()).build()?;
        let mut globals = DmabufState::new();
        let dh = self.display.handle();
        // NVIDIA 550.163.01 fails to export Brave's download popup buffers
        // when Chromium probes explicit modifiers. Let GBM choose the layout
        // for this client only. Keep the actual buffer import checks below.
        let driver = std::fs::read_to_string(format!(
            "/sys/dev/char/226:{}/device/driver/module/version",
            libc::minor(id)
        ))
        .unwrap_or_default();
        let implicit = if driver.trim() == "550.163.01" {
            let auto =
                DmabufFeedbackBuilder::new(id, implicit_layouts(&importer.formats)).build()?;
            globals.create_global_with_filter_and_default_feedback::<Protocol, _>(
                &dh,
                &feedback,
                |client| !brave_client(client),
            );
            Some(
                globals.create_global_with_filter_and_default_feedback::<Protocol, _>(
                    &dh,
                    &auto,
                    brave_client,
                ),
            )
        } else {
            globals.create_global_with_default_feedback::<Protocol>(&dh, &feedback);
            None
        };
        let device = DrmDeviceFd::new(OwnedFd::from(file).into());
        let sync = supports_syncobj_eventfd(&device)
            .then(|| DrmSyncobjState::new::<Protocol>(&dh, device));
        tracing::info!(
            formats = importer.formats.len(),
            explicit_sync = sync.is_some(),
            "Wayland DMA-BUF enabled"
        );
        self.protocol.dma = Some(Dma {
            importer,
            globals,
            implicit,
            sync,
            textures: HashMap::new(),
            waiting: Vec::new(),
            flights: VecDeque::new(),
        });
        Ok(())
    }
    pub fn gpu_busy(&self) -> bool {
        self.protocol
            .dma
            .as_ref()
            .is_some_and(|d| d.flights.len() >= MAX_IN_FLIGHT)
    }
}

impl Dma {
    pub fn poll_fds<'a>(&'a self, fds: &mut Vec<PollFd<'a>>) {
        if let Some((fd, _)) = self.flights.front() {
            fds.push(PollFd::new(fd, PollFlags::IN));
        }
        for (lease, index) in &self.waiting {
            fds.push(PollFd::from_borrowed_fd(lease.fd(*index), PollFlags::IN));
        }
    }
    pub fn retire(&mut self) -> io::Result<()> {
        self.waiting.clear();
        while let Some((fd, _)) = self.flights.front() {
            if !ready(fd.as_fd())? {
                break;
            }
            self.flights.pop_front();
        }
        Ok(())
    }
    pub fn available(&mut self, lease: &Rc<Lease>) -> io::Result<bool> {
        let count = if lease.acquire.is_some() {
            1
        } else {
            lease.texture.buffer.num_planes()
        };
        for i in 0..count {
            if !ready(lease.fd(i))? {
                self.waiting.push((lease.clone(), i));
                return Ok(false);
            }
        }
        Ok(true)
    }
    pub fn submitted(&mut self, leases: Vec<Rc<Lease>>) -> Result<(), Error> {
        if !leases.is_empty() {
            self.flights
                .push_back((self.importer.completion()?, leases));
        }
        Ok(())
    }
}

impl DmabufHandler for Protocol {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dma.as_mut().unwrap().globals
    }
    fn dmabuf_imported(&mut self, global: &DmabufGlobal, buffer: Dmabuf, notifier: ImportNotifier) {
        let dma = self.dma.as_mut().unwrap();
        if dma.textures.len() >= MAX_IMPORTS {
            crate::latency::report(format_args!("event=dmabuf-rejected reason=capacity"));
            notifier.failed();
            return;
        }
        match dma.importer.import(buffer, dma.implicit == Some(*global)) {
            Ok(texture) => {
                if let Ok(wl) = notifier.successful::<Self>() {
                    dma.textures.insert(wl, Rc::new(texture));
                }
            }
            Err(error) => {
                crate::latency::report(format_args!("event=dmabuf-rejected reason=import"));
                tracing::warn!(%error,"DMA-BUF import failed");
                notifier.failed();
            }
        }
    }
}
impl DrmSyncobjHandler for Protocol {
    fn drm_syncobj_state(&mut self) -> Option<&mut DrmSyncobjState> {
        self.dma.as_mut()?.sync.as_mut()
    }
}
delegate_dmabuf!(Protocol);
delegate_drm_syncobj!(Protocol);

#[test]
fn acquire_readiness_does_not_wait() {
    let fd = rustix::event::eventfd(0, rustix::event::EventfdFlags::NONBLOCK).unwrap();
    assert!(!ready(fd.as_fd()).unwrap());
    rustix::io::write(&fd, &1u64.to_ne_bytes()).unwrap();
    assert!(ready(fd.as_fd()).unwrap());
}

#[test]
fn brave_feedback_preserves_only_supported_pixel_formats() {
    use smithay::backend::allocator::Fourcc;
    assert!(brave_executable("/opt/brave.com/brave/brave".as_ref()));
    assert!(brave_executable(
        "/opt/brave.com/brave-origin/brave".as_ref()
    ));
    assert!(!brave_executable("/usr/bin/Xwayland".as_ref()));
    assert!(!brave_executable("/tmp/brave".as_ref()));
    let rgb = Format {
        code: Fourcc::Xrgb8888,
        modifier: Modifier::Invalid,
    };
    let alpha = Format {
        code: Fourcc::Abgr8888,
        modifier: Modifier::Invalid,
    };
    assert_eq!(
        implicit_layouts(&[
            rgb,
            Format {
                modifier: Modifier::Linear,
                ..rgb
            },
            alpha
        ]),
        vec![rgb, alpha]
    );
}
