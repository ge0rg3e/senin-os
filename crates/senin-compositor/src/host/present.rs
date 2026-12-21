use std::time::Instant;

use x11rb::{
    connection::{Connection, RequestConnection},
    protocol::xproto::{ConnectionExt, ImageFormat},
};

use crate::{
    geometry::{Point, Rectangle, Size},
    render::Canvas,
    state::Desktop,
    windows::{outside, paint_shadow, shadow_area, Corners, WindowId, SHADOW},
    Error,
};

use super::Host;

pub(super) struct Presentation {
    back: Option<(u32, Size)>,
    drag: Option<DragLayers>,
    patch: Canvas,
}

impl Default for Presentation {
    fn default() -> Self {
        Self {
            back: None,
            drag: None,
            patch: Canvas::new(Size::default()),
        }
    }
}

struct DragLayers {
    id: WindowId,
    background: u32,
    window: u32,
    layer: Canvas,
    corners: Corners,
    previous: Rectangle,
    first_motion_frame: Option<Instant>,
    reused: u32,
    last_frame: Instant,
}

impl Host {
    pub(crate) fn paint(
        &mut self,
        desktop: &mut Desktop,
        scene: &mut Canvas,
        motion_damage: Option<Rectangle>,
    ) -> Result<(), Error> {
        let previous = self
            .drag_overlay
            .as_ref()
            .filter(|layer| !layer.retiring)
            .map(|layer| layer.id);
        let omit = self.move_drag_overlay(desktop)?;
        if omit.is_some() && (previous != omit || desktop.redraw || motion_damage.is_some()) {
            // Queue the old cutout removal with the drag window map. The GPU
            // can then repaint the scene behind it without exposing wallpaper.
            self.shape_desktop(desktop, omit)?;
            self.connection.flush()?;
        }
        if previous != omit {
            desktop.redraw = true;
        } else if omit.is_some() && !desktop.redraw && motion_damage.is_none() {
            desktop.drag_moved = false;
            self.connection.flush()?;
            return Ok(());
        }
        if let Some(renderer) = &mut self.gpu {
            match renderer.present(desktop, omit) {
                Ok(()) => return self.present_overlays(desktop, omit),
                Err(error) => {
                    tracing::warn!(%error, "EGL presentation failed, switching to the CPU desktop renderer");
                    self.gpu = None;
                    desktop.redraw = true;
                }
            }
        }
        let target = self.back_buffer()?;
        let output = Rectangle::from_size(self.size);
        if desktop.output != self.size || omit.is_some() {
            self.clear_drag()?;
            if scene.size != desktop.output {
                *scene = Canvas::new(desktop.output);
            }
            desktop.render(scene, omit);
            desktop.drag_moved = false;
            if desktop.output == self.size {
                self.upload(target, scene, output.loc)?;
                self.copy(target, self.window, output, output.loc)?;
                self.retain_external_frame(scene)?;
                return self.present_overlays(desktop, omit);
            }
            if self.presentation.patch.size != self.size {
                self.presentation.patch = Canvas::new(self.size);
            }
            self.presentation.patch.scale_from(scene);
            self.upload(target, &self.presentation.patch, output.loc)?;
            self.copy(target, self.window, output, output.loc)?;
            self.retain_external_frame(&self.presentation.patch)?;
            return self.present_overlays(desktop, omit);
        }
        let partial = !desktop.redraw && !desktop.drag_moved && scene.size == self.size;
        if scene.size != self.size {
            *scene = Canvas::new(self.size);
        }
        if let Some((id, bounds, corners)) = desktop.drag_window() {
            let rebuild = desktop.redraw
                || self.presentation.drag.as_ref().is_none_or(|drag| {
                    drag.id != id || drag.corners != corners || drag.layer.size != bounds.size
                });
            if rebuild {
                self.clear_drag()?;
                let layer = desktop
                    .drag_layer(id)
                    .ok_or("the dragged window left the scene")?;
                desktop.render(scene, Some(id));
                let background = self.pixmap(self.size)?;
                let window = self.pixmap(layer.size)?;
                self.upload(background, scene, Point::default())?;
                self.upload(window, &layer, Point::default())?;
                let now = Instant::now();
                self.presentation.drag = Some(DragLayers {
                    id,
                    background,
                    window,
                    layer,
                    corners,
                    previous: bounds,
                    first_motion_frame: None,
                    reused: 0,
                    last_frame: now,
                });
            }
            let drag = self.presentation.drag.as_ref().unwrap();
            let damage = if rebuild {
                Some(output)
            } else {
                shadow_area(drag.previous.union(bounds)).intersection(output)
            };
            if let Some(damage) = damage {
                self.copy(drag.background, target, damage, damage.loc)?;
                let lift = desktop.drag_lift();
                if lift > 0 {
                    // The cached scene already holds everything below the dragged window.
                    // Update the narrow shadow strips without re-uploading that scene.
                    for strip in outside(bounds, SHADOW) {
                        if let Some(area) = strip.intersection(output) {
                            let patch = &mut self.presentation.patch;
                            patch.copy_region_from(scene, area);
                            paint_shadow(
                                patch,
                                Rectangle::new(bounds.loc - area.loc, bounds.size),
                                lift,
                                corners,
                            );
                            self.upload(target, &self.presentation.patch, area.loc)?;
                        }
                    }
                }
                let regions = corners.regions(bounds);
                for visible in regions
                    .iter()
                    .filter_map(|region| region.intersection(output))
                {
                    let from = Rectangle::new(visible.loc - bounds.loc, visible.size);
                    self.copy(drag.window, target, from, visible.loc)?;
                }
                if let Some(visible) = bounds.intersection(output) {
                    // Shell panels sit above application windows. Repaint only the
                    // panel pixels that overlap the translated window.
                    for panel in desktop.panels(Some(visible)) {
                        if let Some(area) = panel
                            .bounds
                            .intersection(visible)
                            .filter(|_| panel.opacity > 0)
                        {
                            for overlap in regions
                                .iter()
                                .filter_map(|region| region.intersection(area))
                            {
                                let patch = &mut self.presentation.patch;
                                patch.copy_region_from(
                                    &drag.layer,
                                    Rectangle::new(overlap.loc - bounds.loc, overlap.size),
                                );
                                patch.overlay(
                                    Rectangle::new(
                                        panel.bounds.loc - overlap.loc,
                                        panel.bounds.size,
                                    ),
                                    panel.image,
                                    panel.opacity,
                                );
                                self.upload(target, &self.presentation.patch, overlap.loc)?;
                            }
                        }
                    }
                }
                self.copy(target, self.window, damage, damage.loc)?;
            }
            if let Some(drag) = &mut self.presentation.drag {
                drag.previous = bounds;
                if !rebuild && damage.is_some() {
                    let now = Instant::now();
                    drag.first_motion_frame.get_or_insert(now);
                    drag.reused += 1;
                    drag.last_frame = now;
                }
            }
            desktop.drag_moved = false;
        } else {
            self.clear_drag()?;
            if let Some(area) = motion_damage
                .filter(|_| partial)
                .and_then(|area| area.intersection(output))
            {
                desktop.render_region(scene, area);
                self.presentation.patch.copy_region_from(scene, area);
                self.upload(target, &self.presentation.patch, area.loc)?;
                self.copy(target, self.window, area, area.loc)?;
            } else {
                desktop.render(scene, None);
                self.upload(target, scene, Point::default())?;
                self.copy(target, self.window, output, output.loc)?;
            }
        }
        self.retain_external_frame(scene)?;
        self.present_overlays(desktop, omit)
    }

    fn retain_external_frame(&self, scene: &Canvas) -> Result<(), Error> {
        if !self.external_frames.is_empty() {
            // A shaped desktop exposes the root while an external X11 window
            // moves. Keep the latest complete desktop frame underneath the
            // cutout so native application pixels do not flash as wallpaper.
            self.retain_background(scene)?;
        }
        Ok(())
    }

    fn back_buffer(&mut self) -> Result<u32, Error> {
        if let Some((id, size)) = self.presentation.back {
            if size == self.size {
                return Ok(id);
            }
            self.clear_drag()?;
            self.connection.free_pixmap(id)?;
        }
        let id = self.pixmap(self.size)?;
        self.presentation.back = Some((id, self.size));
        Ok(id)
    }

    fn clear_drag(&mut self) -> Result<(), Error> {
        if let Some(drag) = self.presentation.drag.take() {
            if let Some(first_frame) = drag.first_motion_frame {
                let elapsed = drag.last_frame.duration_since(first_frame);
                tracing::debug!(
                    frames = drag.reused,
                    elapsed_ms = elapsed.as_secs_f64() * 1000.0,
                    "presented window motion from cached X11 layers"
                );
            }
            self.connection.free_pixmap(drag.window)?;
            self.connection.free_pixmap(drag.background)?;
        }
        Ok(())
    }

    fn pixmap(&self, size: Size) -> Result<u32, Error> {
        let id = self.connection.generate_id()?;
        self.connection
            .create_pixmap(self.depth, id, self.window, size.w as u16, size.h as u16)?;
        Ok(id)
    }

    fn copy(
        &self,
        source: u32,
        target: u32,
        rect: Rectangle,
        destination: Point,
    ) -> Result<(), Error> {
        self.connection.copy_area(
            source,
            target,
            self.gc,
            rect.loc.x as i16,
            rect.loc.y as i16,
            destination.x as i16,
            destination.y as i16,
            rect.size.w as u16,
            rect.size.h as u16,
        )?;
        Ok(())
    }

    pub(super) fn upload(
        &self,
        target: u32,
        canvas: &Canvas,
        destination: Point,
    ) -> Result<(), Error> {
        upload(
            &self.connection,
            self.gc,
            self.depth,
            target,
            canvas,
            destination,
        )
    }
}

pub(crate) fn upload(
    connection: &x11rb::rust_connection::RustConnection,
    gc: u32,
    depth: u8,
    target: u32,
    canvas: &Canvas,
    destination: Point,
) -> Result<(), Error> {
    let width = canvas.size.w as usize;
    let available = connection
        .maximum_request_bytes()
        .min(256 * 1024)
        .saturating_sub(64);
    let rows = available / (width * 4);
    if rows == 0 {
        return Err("X11 request limit is smaller than one output scanline".into());
    }
    for (index, stripe) in canvas.pixels.chunks(rows * width).enumerate() {
        connection.put_image(
            ImageFormat::Z_PIXMAP,
            target,
            gc,
            width as u16,
            (stripe.len() / width) as u16,
            destination.x as i16,
            (destination.y + (index * rows) as i32) as i16,
            0,
            depth,
            bytemuck::cast_slice(stripe),
        )?;
    }
    Ok(())
}
