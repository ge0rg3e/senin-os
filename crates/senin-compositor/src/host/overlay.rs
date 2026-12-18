use x11rb::{
    connection::{Connection, RequestConnection},
    protocol::{
        shape::{self, ConnectionExt as _, SK, SO},
        xproto::{
            ChangeWindowAttributesAux, ClipOrdering, ConfigureWindowAux, ConnectionExt as _,
            CreateWindowAux, EventMask, Rectangle as XRect, StackMode, WindowClass,
        },
    },
    COPY_FROM_PARENT,
};

use crate::{
    geometry::{Point, Rectangle},
    render::Canvas,
    shell::Panel,
    state::Desktop,
    Error,
};

use super::Host;

pub(super) struct Overlay {
    window: u32,
    backing: Option<u32>,
    bounds: Option<Rectangle>,
    appearance: (u64, u8),
}

impl Host {
    pub(super) fn present_overlays(&mut self, desktop: &mut Desktop) -> Result<(), Error> {
        let output = Rectangle::from_size(self.logical);
        let mut overlays = std::mem::take(&mut self.shell_overlays);
        let result = (|| {
            let mut used = 0;
            // EGL swaps and X11 map/unmap events can land on different refreshes.
            // Keep the opaque taskbar mapped throughout the X11 session, even
            // when the last external window is minimized. Native-only popups
            // still use the desktop renderer for translucent animations.
            let panels = if desktop.external_dock_blocked() || desktop.external_active() {
                desktop.panels(None)
            } else if self.window_updates.is_some() {
                desktop.taskbar().into_iter().collect()
            } else {
                Vec::new()
            };
            for panel in panels
                .into_iter()
                .filter(|panel| panel.opacity > 0 && panel.bounds.intersection(output).is_some())
            {
                if used == overlays.len() {
                    overlays.push(self.new_overlay()?);
                }
                self.place_overlay(&mut overlays[used], panel)?;
                used += 1;
            }
            for overlay in &mut overlays[used..] {
                if overlay.bounds.take().is_some() {
                    self.connection.unmap_window(overlay.window)?;
                }
            }
            Ok::<_, Error>(())
        })();
        self.shell_overlays = overlays;
        result?;
        self.connection.flush()?;
        Ok(())
    }

    fn new_overlay(&self) -> Result<Overlay, Error> {
        let window = self.connection.generate_id()?;
        self.connection
            .create_window(
                COPY_FROM_PARENT as u8,
                window,
                self.root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_OUTPUT,
                COPY_FROM_PARENT,
                &CreateWindowAux::new().override_redirect(1).event_mask(
                    EventMask::POINTER_MOTION
                        | EventMask::ENTER_WINDOW
                        | EventMask::LEAVE_WINDOW
                        | EventMask::BUTTON_PRESS
                        | EventMask::BUTTON_RELEASE,
                ),
            )?
            .check()?;
        Ok(Overlay {
            window,
            backing: None,
            bounds: None,
            appearance: (0, 0),
        })
    }

    fn place_overlay(&self, overlay: &mut Overlay, panel: Panel<'_>) -> Result<(), Error> {
        let bounds = panel.bounds.map_output(self.logical, self.size);
        let size = bounds.size;
        let resize = overlay.bounds.is_none_or(|old| old.size != size);
        let appearance = (panel.image.id, panel.opacity);
        if resize {
            if let Some(old) = overlay.backing.take() {
                self.connection.free_pixmap(old)?;
            }
            let pixmap = self.connection.generate_id()?;
            self.connection.create_pixmap(
                self.depth,
                pixmap,
                overlay.window,
                size.w as u16,
                size.h as u16,
            )?;
            overlay.backing = Some(pixmap);
        }
        if overlay.bounds != Some(bounds) {
            self.connection.configure_window(
                overlay.window,
                &ConfigureWindowAux::new()
                    .x(bounds.loc.x)
                    .y(bounds.loc.y)
                    .width(size.w as u32)
                    .height(size.h as u32)
                    .stack_mode(StackMode::ABOVE),
            )?;
        }
        if resize || overlay.appearance != appearance {
            let drawing = Rectangle::from_size(panel.bounds.size);
            let mut canvas = Canvas::new(panel.bounds.size);
            canvas.fill(drawing, 0x121825);
            canvas.overlay(drawing, panel.image, panel.opacity);
            if size != canvas.size {
                let mut scaled = Canvas::new(size);
                scaled.scale_from(&canvas);
                canvas = scaled;
            }
            let pixmap = overlay
                .backing
                .ok_or("shell overlay has no backing pixmap")?;
            self.upload(pixmap, &canvas, Point::default())?;
            self.connection.change_window_attributes(
                overlay.window,
                &ChangeWindowAttributesAux::new().background_pixmap(pixmap),
            )?;
            if resize || overlay.appearance.0 != appearance.0 {
                self.shape_overlay(overlay.window, &panel)?;
            }
            self.connection
                .clear_area(false, overlay.window, 0, 0, 0, 0)?;
        }
        if overlay.bounds.is_none() {
            self.connection.map_window(overlay.window)?;
        }
        overlay.bounds = Some(bounds);
        overlay.appearance = appearance;
        Ok(())
    }

    fn shape_overlay(&self, window: u32, panel: &Panel<'_>) -> Result<(), Error> {
        if self
            .connection
            .extension_information(shape::X11_EXTENSION_NAME)?
            .is_none()
        {
            return Ok(());
        }
        let width = panel.image.size.w as usize;
        let rows: Vec<_> = panel
            .image
            .bgra
            .chunks_exact(width * 4)
            .enumerate()
            .filter_map(|(y, row)| {
                let first = row.chunks_exact(4).position(|pixel| pixel[3] >= 96)?;
                let last = row.chunks_exact(4).rposition(|pixel| pixel[3] >= 96)?;
                let row = Rectangle::new(
                    (first as i32, y as i32).into(),
                    ((last - first + 1) as i32, 1).into(),
                )
                .map_output(
                    panel.image.size,
                    panel.bounds.map_output(self.logical, self.size).size,
                );
                Some(XRect {
                    x: row.loc.x as i16,
                    y: row.loc.y as i16,
                    width: row.size.w as u16,
                    height: row.size.h as u16,
                })
            })
            .collect();
        self.connection.shape_rectangles(
            SO::SET,
            SK::BOUNDING,
            ClipOrdering::Y_SORTED,
            window,
            0,
            0,
            &rows,
        )?;
        Ok(())
    }
}
