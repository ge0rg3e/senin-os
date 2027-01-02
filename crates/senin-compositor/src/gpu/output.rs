use super::{Renderer, WindowContext};
use crate::{geometry::Size, state::Desktop, Error};
use gbm::{BufferObject, BufferObjectFlags, Device, Format, Surface};
use std::os::fd::{AsFd, OwnedFd};

/// GBM keeps this registration on the buffer across front-buffer locks.
/// The cloned fd shares the DRM file and stays valid during surface teardown.
pub(crate) struct Registration {
    pub card: OwnedFd,
    pub framebuffer: drm::control::framebuffer::Handle,
}

impl AsFd for Registration {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.card.as_fd()
    }
}
impl drm::Device for Registration {}
impl drm::control::Device for Registration {}
impl Drop for Registration {
    fn drop(&mut self) {
        use drm::control::Device;
        let _ = self.destroy_framebuffer(self.framebuffer);
    }
}

/// EGL must be torn down before the native surface, device and DRM file.
pub(crate) struct GbmOutput {
    renderer: Renderer,
    surface: Surface<Registration>,
    device: Device<OwnedFd>,
    scanout: bool,
}

impl GbmOutput {
    pub fn new(fd: impl AsFd, size: Size, scanout: bool) -> Result<Self, Error> {
        let device = Device::new(fd.as_fd().try_clone_to_owned()?)?;
        let surface = Self::surface(&device, size, scanout)?;
        let egl = WindowContext::gbm(&device, &surface)?;
        if egl.size()? != size {
            return Err("GBM and EGL output sizes disagree".into());
        }
        let renderer = Renderer::from_context(egl, false)?;
        Ok(Self {
            renderer,
            surface,
            device,
            scanout,
        })
    }

    fn surface(
        device: &Device<OwnedFd>,
        size: Size,
        scanout: bool,
    ) -> Result<Surface<Registration>, Error> {
        let mut usage = BufferObjectFlags::RENDERING;
        if scanout {
            usage |= BufferObjectFlags::SCANOUT;
        }
        let (w, h) = (size.w.try_into()?, size.h.try_into()?);
        let create = |flags| device.create_surface(w, h, Format::Xrgb8888, flags);
        let surface = match create(usage) {
            // NVIDIA 550 rejects explicit usage flags. Let GBM choose the
            // layout and validate it with DRM before any modeset or flip.
            Err(e) if e.kind() == std::io::ErrorKind::Unsupported => {
                create(BufferObjectFlags::empty())?
            }
            result => result?,
        };
        Ok(surface)
    }

    pub fn resize(
        &mut self,
        size: Size,
        commit: impl FnOnce() -> Result<(), Error>,
    ) -> Result<(), Error> {
        let surface = Self::surface(&self.device, size, self.scanout)?;
        self.renderer.egl.replace_gbm(&surface, size, commit)?;
        self.surface = surface;
        self.renderer.presented = 0;
        Ok(())
    }

    pub fn enable_dma(&self, server: &mut crate::wayland::Server) -> Result<(), Error> {
        server.enable_dma(
            super::import::Importer::new(&self.renderer)?,
            self.device.as_fd().try_clone_to_owned()?,
        )
    }

    // A seat opens a primary KMS node. Advertise the render node belonging
    // to this EGL display, never the privileged card descriptor.
    pub fn enable_scanout_dma(&self, server: &mut crate::wayland::Server) -> Result<(), Error> {
        self.renderer.enable_dma(server)
    }

    pub fn take_capture(&mut self) -> Option<crate::render::Canvas> {
        self.renderer.take_capture()
    }

    // A seat pause or suspend can lose video memory without losing the EGL
    // context. Keep client DMA-BUF imports alive and rebuild our own pixels.
    pub fn invalidate_after_resume(&mut self) {
        use glow::HasContext;
        let renderer = &mut self.renderer;
        unsafe {
            let gl = &renderer.gl;
            for (_, texture) in renderer.textures.drain() {
                gl.delete_texture(texture.name);
            }
            gl.bind_texture(glow::TEXTURE_2D, Some(renderer.white));
            super::upload(gl, (1, 1).into(), &[255; 4], true);
        }
        // Force a full repair and refresh every cached glass backdrop.
        renderer.viewport = (0, 0).into();
        renderer.history = Default::default();
    }

    pub fn name(&self) -> &str {
        &self.renderer.description
    }

    pub fn paint(
        &mut self,
        desktop: &mut Desktop,
        overlay: impl FnOnce(&mut Renderer),
    ) -> Result<BufferObject<Registration>, Error> {
        self.paint_with_copy(desktop, None, overlay)
    }

    pub fn paint_with_copy(
        &mut self,
        desktop: &mut Desktop,
        scanout: Option<&mut crate::render::Canvas>,
        overlay: impl FnOnce(&mut Renderer),
    ) -> Result<BufferObject<Registration>, Error> {
        if self.renderer.presented > 0 && !self.surface.has_free_buffers() {
            return Err("no free GBM back buffer".into());
        }
        let before = self.renderer.presented;
        self.renderer.draw_scene(desktop, None, scanout, overlay)?;
        if before == self.renderer.presented {
            return Err("GBM surface did not swap".into());
        }
        // One lock per successful EGL swap. The caller retains the returned
        // object through scanout, then Drop makes it reusable by EGL.
        let buffer = unsafe { self.surface.lock_front_buffer() }?;
        crate::latency::mark("gbm-lock");
        Ok(buffer)
    }
}

#[test]
#[ignore = "requires a hardware DRM render node with GBM/EGL"]
fn retained_window_across_gbm_swaps() {
    use crate::{
        geometry::Rectangle,
        render::{Scene, Surface as Pixels},
    };
    let node =
        std::env::var_os("SENIN_RENDER_NODE").unwrap_or_else(|| "/dev/dri/renderD128".into());
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(node)
        .unwrap();
    let size = (320, 240).into();
    let mut output = GbmOutput::new(file, size, true).unwrap();
    output.renderer.probe = Some([0; 4]);
    let dir = tempfile::tempdir().unwrap();
    let mut desktop = Desktop::new(dir.path().join("test"), None, size).unwrap();
    let mut pixels = Pixels {
        premultiplied: false,
        size: (100, 100).into(),
        pixels: vec![0x3377aa; 10000],
        revision: 1,
        patch: None,
        #[cfg(feature = "gbm-backend")]
        imported: None,
    };
    let mut front = None;
    for x in [100, 120, 0, 110] {
        let bounds = Rectangle::new((x, 60).into(), pixels.size);
        let back = output
            .paint(&mut desktop, |scene| {
                scene.request_capture();
                scene.surface(7, bounds, &pixels, bounds, 255)
            })
            .unwrap();
        assert_eq!(back.format(), Format::Xrgb8888);
        let frame = output.take_capture().unwrap();
        assert_eq!(frame.pixels[60 * 320 + x as usize], 0x3377aa);
        assert_eq!(frame.pixels[179 * 320 + x as usize], 0x171c25);
        assert!(output.take_capture().is_none());
        assert_eq!(
            output.renderer.probe.unwrap()[..3],
            if x == 0 { [23, 28, 37] } else { [51, 119, 170] }
        );
        assert_eq!(
            output.renderer.upload_bytes,
            if front.is_none() { 40000 } else { 0 }
        );
        front = Some(back);
    }
    // A narrow patch reaching the last row must respect the original stride.
    let bounds = Rectangle::new((100, 60).into(), pixels.size);
    pixels.patch = Some(Rectangle::new((80, 90).into(), (8, 10).into()));
    pixels.revision += 1;
    for y in 90..100 {
        pixels.pixels[y * 100 + 80..y * 100 + 88].fill(0xaabbcc);
    }
    let back = output
        .paint(&mut desktop, |scene| {
            scene.request_capture();
            scene.surface(7, bounds, &pixels, bounds, 255);
        })
        .unwrap();
    let frame = output.take_capture().unwrap();
    assert_eq!(frame.pixels[159 * 320 + 187], 0xaabbcc);
    assert_eq!(frame.pixels[159 * 320 + 188], 0x3377aa);
    assert_eq!(
        output.renderer.upload_bytes,
        if output.renderer.unpack_row_length {
            320
        } else {
            4000
        }
    );
    drop(back);
    // The local cursor remains visible when the remote requests hidden mode.
    let mut local = crate::render::Canvas::new(size);
    for embedded in [false, true] {
        let back = output
            .paint_with_copy(&mut desktop, Some(&mut local), |scene| {
                if embedded {
                    scene.request_capture();
                } else {
                    scene.capture_without_cursor();
                }
                scene.fill(Rectangle::new((158, 118).into(), (5, 5).into()), 0xff7733);
            })
            .unwrap();
        assert_eq!(output.renderer.probe.unwrap()[..3], [255, 119, 51]);
        assert_eq!(local.pixels[120 * 320 + 160], 0xff7733);
        assert_eq!(
            output.take_capture().unwrap().pixels[120 * 320 + 160],
            if embedded { 0xff7733 } else { 0x171c25 }
        );
        drop(front.replace(back));
    }
    let popup = Pixels {
        premultiplied: true,
        size: (3, 1).into(),
        pixels: vec![0, 0x80800000, 0xffabcdef],
        revision: 1,
        ..Default::default()
    };
    let bounds = Rectangle::new((10, 10).into(), popup.size);
    let _frame = output
        .paint(&mut desktop, |scene| {
            scene.request_capture();
            scene.fill(bounds, 0x112233);
            scene.surface(8, bounds, &popup, bounds, 255);
        })
        .unwrap();
    let frame = output.take_capture().unwrap();
    let start = 10 * 320 + 10;
    assert_eq!(
        &frame.pixels[start..start + 3],
        &[0x112233, 0x881119, 0xabcdef]
    );
}

#[cfg(test)]
impl GbmOutput {
    pub fn probe(&mut self) -> Option<[u8; 4]> {
        self.renderer.probe.replace([0; 4])
    }
}

#[test]
#[ignore = "requires a hardware DRM render node with GBM/EGL"]
fn resize_preserves_context_and_rolls_back_rejections() {
    let node =
        std::env::var_os("SENIN_RENDER_NODE").unwrap_or_else(|| "/dev/dri/renderD128".into());
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(node)
        .unwrap();
    let size = (640, 480).into();
    let mut output = GbmOutput::new(file, size, true).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut desktop = Desktop::new(dir.path().join("test"), None, size).unwrap();
    let mut front = Some(output.paint(&mut desktop, |_| {}).unwrap());
    assert!(output
        .resize((1280, 720).into(), || Err("rejected".into()))
        .is_err());
    assert_eq!(output.renderer.egl.size().unwrap(), size);
    for dims in [(640, 480), (1920, 1080), (1360, 768), (640, 480)] {
        let target = dims.into();
        if target != desktop.output {
            output
                .resize(target, || {
                    drop(front.take());
                    Ok(())
                })
                .unwrap();
            desktop.resize(target);
        }
        let next = output.paint(&mut desktop, |_| {}).unwrap();
        assert_eq!(
            (next.width(), next.height()),
            (dims.0 as u32, dims.1 as u32)
        );
        front = Some(next);
    }
}

#[test]
#[ignore = "requires a hardware DRM render node with GBM/EGL"]
fn resume_reuploads_unchanged_wallpaper_after_video_memory_loss() {
    use glow::HasContext;
    let node =
        std::env::var_os("SENIN_RENDER_NODE").unwrap_or_else(|| "/dev/dri/renderD128".into());
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(node)
        .unwrap();
    let size = (320, 240).into();
    let mut output = GbmOutput::new(file, size, true).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut desktop = Desktop::new(dir.path().join("test"), None, size).unwrap();
    let image = super::Image::new((2, 2).into(), [0xaa, 0x77, 0x33, 0xff].repeat(4));
    let render = |output: &mut GbmOutput, desktop: &mut Desktop| {
        let _frame = output
            .paint(desktop, |scene| {
                scene.wallpaper(&image);
                scene.request_capture();
            })
            .unwrap();
        output.take_capture().unwrap().pixels[120 * 320 + 160]
    };
    assert_eq!(render(&mut output, &mut desktop), 0x3377aa);
    let renderer = &output.renderer;
    let texture = &renderer.textures[&super::Key::Image(image.id)];
    unsafe {
        renderer
            .gl
            .bind_texture(glow::TEXTURE_2D, Some(texture.name));
        super::upload(&renderer.gl, image.size, &[0; 16], true);
    }
    desktop.redraw = true;
    assert_eq!(render(&mut output, &mut desktop), 0);
    output.invalidate_after_resume();
    desktop.redraw = false;
    assert_eq!(render(&mut output, &mut desktop), 0x3377aa);
    assert_eq!(output.renderer.upload_bytes, 16);
    assert_eq!(render(&mut output, &mut desktop), 0x3377aa);
    assert_eq!(output.renderer.upload_bytes, 0);
}

#[test]
#[ignore = "requires a hardware DRM render node with DMA-BUF import and export"]
fn titlebar_uses_imported_toolbar_and_matching_foreground() {
    use crate::{
        geometry::Rectangle,
        render::{Image, Scene, Surface},
    };
    use smithay::backend::allocator::dmabuf::{Dmabuf, DmabufFlags};
    let node =
        std::env::var_os("SENIN_RENDER_NODE").unwrap_or_else(|| "/dev/dri/renderD128".into());
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(node)
        .unwrap();
    let size = (320, 240).into();
    let mut output = GbmOutput::new(file, size, true).unwrap();
    let importer = super::import::Importer::new(&output.renderer).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut desktop = Desktop::new(dir.path().join("test"), None, size).unwrap();
    let bar = Rectangle::new((0, 0).into(), (320, 40).into());
    // Transparent left half, white/dark glyph samples on the right half.
    let mut mask = vec![0; 320 * 80 * 4];
    for (i, row) in mask.chunks_exact_mut(320 * 4).enumerate() {
        for pixel in row[160 * 4..].chunks_exact_mut(4) {
            pixel.copy_from_slice(if i < 40 { &[255; 4] } else { &[0, 0, 0, 255] });
        }
    }
    let image = Image::new((320, 80).into(), mask);
    for (color, ink) in [(0x1d1e20, 0xffffff), (0xf9f8f6, 0), (0xff8800, 0xffffff)] {
        let front = output
            .paint(&mut desktop, |scene| {
                scene.fill(Rectangle::from_size(size), color)
            })
            .unwrap();
        let mut builder = Dmabuf::builder(
            (size.w, size.h),
            front.format(),
            front.modifier(),
            DmabufFlags::empty(),
        );
        for i in 0..front.plane_count() as i32 {
            assert!(builder.add_plane(
                front.fd_for_plane(i).unwrap(),
                i as u32,
                front.offset(i),
                front.stride_for_plane(i)
            ));
        }
        let source = Surface {
            imported: Some(std::rc::Rc::new(
                importer.import(builder.build().unwrap(), false).unwrap(),
            )),
            size,
            ..Default::default()
        };
        let _back = output
            .paint(&mut desktop, |scene| {
                scene.request_capture();
                scene.titlebar(bar, &image, &source, 0x202020);
            })
            .unwrap();
        let frame = output.take_capture().unwrap();
        assert_eq!(
            frame.pixels[20 * 320 + 80],
            if color == 0xff8800 { 0x202020 } else { color }
        );
        assert_eq!(frame.pixels[20 * 320 + 240], ink);
    }
}
