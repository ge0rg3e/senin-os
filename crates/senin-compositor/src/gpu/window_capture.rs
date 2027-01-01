//! Render a single client into a private framebuffer, never a desktop crop.
use super::*;
use crate::{portal::stream::Target, render::Canvas};

impl Renderer {
    pub fn request_window_capture(&mut self, target: Target) {
        self.capture = None;
        self.window_request = Some(target);
    }

    pub(super) fn read_window(&mut self, desktop: &Desktop, target: Target) -> Option<Canvas> {
        debug_assert!(self.commands.is_empty());
        if !desktop.draw_shared_window(self, target) {
            return None;
        }
        let commands = std::mem::take(&mut self.commands);
        let result = self.read_layer(target.size, &commands);
        self.commands = commands;
        self.commands.clear();
        match result {
            Ok(frame) => Some(frame),
            Err(error) => {
                tracing::warn!(%error, "Cannot capture window");
                None
            }
        }
    }

    fn read_layer(&mut self, size: Size, commands: &[Command]) -> Result<Canvas, Error> {
        let old_output = self.output;
        let old_viewport = self.viewport;
        unsafe {
            let buffer = self.gl.create_renderbuffer()?;
            let framebuffer = match self.gl.create_framebuffer() {
                Ok(fbo) => fbo,
                Err(error) => {
                    self.gl.delete_renderbuffer(buffer);
                    return Err(error.into());
                }
            };
            self.gl
                .bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            self.gl.bind_renderbuffer(glow::RENDERBUFFER, Some(buffer));
            self.gl
                .renderbuffer_storage(glow::RENDERBUFFER, glow::RGBA8, size.w, size.h);
            self.gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::RENDERBUFFER,
                Some(buffer),
            );
            let result = (|| {
                if self.gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE
                    || self.gl.get_error() != glow::NO_ERROR
                {
                    return Err("window framebuffer unavailable".into());
                }
                self.output = size;
                self.viewport = size;
                self.gl.viewport(0, 0, size.w, size.h);
                self.gl.clear_color(0., 0., 0., 1.);
                self.gl.clear(glow::COLOR_BUFFER_BIT);
                self.execute(commands, None)?;
                let mut frame = Canvas::new(size);
                Self::read_pixels(&self.gl, size, &mut frame)?;
                Ok(frame)
            })();
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            self.gl.bind_renderbuffer(glow::RENDERBUFFER, None);
            self.gl.delete_renderbuffer(buffer);
            self.gl.delete_framebuffer(framebuffer);
            self.viewport = old_viewport;
            self.output = old_output;
            self.gl.viewport(0, 0, old_viewport.w, old_viewport.h);
            result
        }
    }
}

#[test]
#[ignore = "requires a hardware DRM render node with GBM/EGL"]
fn private_window_capture_excludes_overlays_and_unknown_ids() {
    use crate::{geometry::Rectangle, peer::Peer};
    use std::os::unix::net::UnixStream;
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
    let (a, _b) = UnixStream::pair().unwrap();
    let mut peer = Peer::new(a).unwrap();
    peer.frame = Some(Surface {
        premultiplied: false,
        size: (100, 100).into(),
        pixels: vec![0x3377aa; 10000],
        revision: 1,
        patch: None,
        imported: None,
    });
    assert!(desktop.add_peer(peer));
    let target = Target {
        id: 1,
        size: (100, 100).into(),
    };
    let mut local = Canvas::new(size);
    for id in [1, 23, 1] {
        let back = output
            .paint_with_copy(&mut desktop, Some(&mut local), |scene| {
                scene.fill(Rectangle::from_size(size), 0xff4499);
                scene.request_window_capture(Target { id, ..target });
            })
            .unwrap();
        assert!(local.pixels.iter().all(|p| *p == 0xff4499));
        if id == 1 {
            let frame = output.take_capture().unwrap();
            assert_eq!(frame.size, target.size);
            assert!(frame.pixels.iter().all(|p| *p == 0x3377aa));
        } else {
            assert!(output.take_capture().is_none());
        }
        drop(back);
    }
}
