//! Shell panels above X11 apps use their own windows. Sample the retained
//! surfaces underneath a panel without redirecting the entire X11 session.
use x11rb::{
    connection::Connection,
    protocol::{
        composite::ConnectionExt as _,
        xproto::{ConnectionExt as _, ImageFormat, Window},
    },
};

use super::{compat, Host};
use crate::{
    geometry::Rectangle,
    render::{Canvas, Glass, Scene},
    Error,
};

impl Host {
    pub(super) fn overlay_backdrop(&self, bounds: Rectangle, style: Glass) -> Canvas {
        let mut canvas = self.sample_backdrop(bounds, None);
        canvas.begin_glass(Rectangle::from_size(bounds.size), style);
        canvas
    }

    pub(super) fn sample_backdrop(&self, bounds: Rectangle, omit: Option<Window>) -> Canvas {
        let mut canvas = Canvas::new(bounds.size);
        canvas.pixels.fill(0x121825);
        let output = Rectangle::from_size(self.size);
        // Composite frames below Senin, the shaped desktop, then frames above
        // it. Never read the root, which already includes the overlay itself.
        let (below, above) = self.external_frames.split_at(self.frames_below_desktop);
        let frames = |canvas: &mut Canvas, entries: &[compat::ExternalFrame]| {
            for frame in entries.iter().filter(|f| Some(f.frame) != omit) {
                // A client may have closed or resized since the last update.
                let _ =
                    self.sample_layer(canvas, bounds, frame.frame, frame.bounds, &[frame.bounds]);
            }
        };
        frames(&mut canvas, below);
        let clips = self
            .desktop_shape
            .as_deref()
            .unwrap_or(std::slice::from_ref(&output));
        let _ = self.sample_layer(&mut canvas, bounds, self.window, output, clips);
        frames(&mut canvas, above);
        canvas
    }

    fn sample_layer(
        &self,
        canvas: &mut Canvas,
        bounds: Rectangle,
        window: Window,
        frame: Rectangle,
        clips: &[Rectangle],
    ) -> Result<(), Error> {
        let Some(area) = bounds.intersection(frame) else {
            return Ok(());
        };
        let c = &self.connection;
        let pixmap = c.generate_id()?;
        c.composite_name_window_pixmap(window, pixmap)?.check()?;
        let source = area.loc - frame.loc;
        let request = c.get_image(
            ImageFormat::Z_PIXMAP,
            pixmap,
            source.x as i16,
            source.y as i16,
            area.size.w as u16,
            area.size.h as u16,
            u32::MAX,
        )?;
        c.free_pixmap(pixmap)?;
        let image = request.reply()?;
        let pixels =
            bytemuck::try_cast_slice::<u8, u32>(&image.data).map_err(|_| "invalid X11 pixels")?;
        if !matches!(image.depth, 24 | 32) || pixels.len() != (area.size.w * area.size.h) as usize {
            return Err("unsupported X11 backdrop".into());
        }
        let dest = Rectangle::new(area.loc - bounds.loc, area.size);
        for clip in clips {
            canvas.surface_clipped(
                dest,
                area.size,
                pixels,
                Rectangle::new(clip.loc - bounds.loc, clip.size),
            );
        }
        Ok(())
    }
}
