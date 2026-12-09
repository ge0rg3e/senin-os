use std::{
    fs, io,
    os::fd::{AsFd, BorrowedFd},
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

pub(super) struct Scanout {
    card: Card,
    connector: connector::Handle,
    previous: crtc::Info,
    previous_connectors: Vec<connector::Handle>,
    mode: Mode,
    buffers: Vec<BufferSlot>,
    front: Option<usize>,
    flip: Option<(usize, Instant)>,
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
                        let (w, h) = mode.size();
                        (
                            mode.mode_type().contains(ModeTypeFlags::PREFERRED),
                            u32::from(w) * u32::from(h),
                            mode.vrefresh(),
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
            card,
            connector,
            previous,
            previous_connectors,
            mode,
            buffers: Vec::with_capacity(2),
            front: None,
            flip: None,
        };
        let (w, h) = mode.size();
        for _ in 0..2 {
            let pixels = scanout.card.create_dumb_buffer(
                (u32::from(w), u32::from(h)),
                DrmFourcc::Xrgb8888,
                32,
            )?;
            match scanout.card.add_framebuffer(&pixels, 24, 32) {
                Ok(framebuffer) => scanout.buffers.push(BufferSlot {
                    pixels,
                    framebuffer,
                }),
                Err(error) => {
                    let _ = scanout.card.destroy_dumb_buffer(pixels);
                    return Err(error.into());
                }
            }
        }
        tracing::info!(
            width = w,
            height = h,
            refresh_hz = mode.vrefresh(),
            "opened direct scanout"
        );
        Ok(scanout)
    }

    pub fn size(&self) -> Size {
        let (w, h) = self.mode.size();
        (i32::from(w), i32::from(h)).into()
    }

    pub fn refresh_hz(&self) -> u16 {
        u16::try_from(self.mode.vrefresh()).unwrap_or(u16::MAX)
    }

    pub fn can_present(&self) -> bool {
        self.flip.is_none()
    }

    pub fn dispatch(&mut self) -> io::Result<()> {
        let Some((next, started)) = self.flip else {
            return Ok(());
        };
        if poll(
            &mut [PollFd::new(&self.card, PollFlags::IN)],
            Some(&Timespec::default()),
        )? != 0
        {
            for event in self.card.receive_events()? {
                if matches!(event, Event::PageFlip(event) if event.crtc == self.previous.handle()) {
                    self.front = Some(next);
                    self.flip = None;
                }
            }
        }
        if self.flip.is_some() && started.elapsed() > Duration::from_secs(2) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "DRM page flip did not complete",
            ));
        }
        Ok(())
    }

    pub fn paint(&mut self, canvas: &Canvas) -> io::Result<()> {
        let back = self.front.map_or(0, |index| 1 - index);
        let slot = &mut self.buffers[back];
        let stride = slot.pixels.pitch() as usize;
        let width = canvas.size.w as usize * 4;
        {
            let mut mapping = self.card.map_dumb_buffer(&mut slot.pixels)?;
            let pixels = bytemuck::cast_slice::<u32, u8>(&canvas.pixels);
            for (dest, source) in mapping
                .chunks_exact_mut(stride)
                .zip(pixels.chunks_exact(width))
            {
                dest[..width].copy_from_slice(source);
            }
        }
        if self.front.is_none() {
            self.card.set_crtc(
                self.previous.handle(),
                Some(slot.framebuffer),
                (0, 0),
                &[self.connector],
                Some(self.mode),
            )?;
            self.front = Some(back);
        } else {
            self.card.page_flip(
                self.previous.handle(),
                slot.framebuffer,
                PageFlipFlags::EVENT,
                None,
            )?;
            self.flip = Some((back, Instant::now()));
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
        if self.front.is_some() {
            let _ = self.card.set_crtc(
                self.previous.handle(),
                self.previous.framebuffer(),
                self.previous.position(),
                &self.previous_connectors,
                self.previous.mode(),
            );
        }
        for slot in self.buffers.drain(..) {
            let _ = self.card.destroy_framebuffer(slot.framebuffer);
            let _ = self.card.destroy_dumb_buffer(slot.pixels);
        }
    }
}
