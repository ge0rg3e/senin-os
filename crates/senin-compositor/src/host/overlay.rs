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
    geometry::{Point, Rectangle, Size},
    render::{Canvas, Glass, Scene},
    shell::{Panel, TaskId},
    state::Desktop,
    windows::{Corners, WindowId},
    Error,
};

use super::{compat, Host};

pub(super) struct SnapOverlay {
    window: u32,
    sibling: u32,
    bounds: Rectangle,
}

pub(super) struct DragOverlay {
    pub(super) id: WindowId,
    window: u32,
    revision: u64,
    size: Size,
    pub(super) retiring: bool,
    corners: Corners,
}

pub(super) struct Overlay {
    window: u32,
    backing: Option<u32>,
    bounds: Option<Rectangle>,
    appearance: u64,
    glass: Option<Glass>,
    sample: Option<Rectangle>,
}

impl Host {
    pub(super) fn invalidate_overlay_backdrops(&mut self) {
        for overlay in &mut self.shell_overlays {
            if overlay.glass.is_some() {
                overlay.appearance = 0;
            }
        }
    }

    pub(super) fn present_overlays(
        &mut self,
        desktop: &mut Desktop,
        omit: Option<WindowId>,
    ) -> Result<(), Error> {
        if self.login_background && desktop.reveal.is_none() {
            // Release both startup pixmaps once the desktop covers them.
            for window in [self.window, self.root] {
                self.connection.change_window_attributes(
                    window,
                    &ChangeWindowAttributesAux::new().background_pixmap(x11rb::NONE),
                )?;
            }
            self.login_background = false;
        }

        // Xorg exposes the root at the previous client location before the
        // change in geometry reaches us. Keep the wallpaper behind cutouts.
        if !self.external_frames.is_empty() && desktop.reveal.is_none() {
            if let Some(image) = desktop.wallpaper() {
                let key = (image.id, self.logical, self.size);
                if self.root_wallpaper != Some(key) {
                    let mut wallpaper = Canvas::new(self.logical);
                    wallpaper.wallpaper(image);
                    self.retain_background(&wallpaper)?;
                    self.root_wallpaper = Some(key);
                    self.invalidate_overlay_backdrops();
                }
            }
        }
        // Raising before painting exposes the previous desktop (often just
        // wallpaper) for a frame when restoring a minimized native window.
        let activate = desktop.take_desktop_activation();
        if activate {
            self.frames_below_desktop = self.external_frames.len();
        }
        if omit.is_none() || activate {
            self.shape_desktop(desktop, omit)?;
        }
        // Openbox stacks the shared desktop as a unit. Its shape keeps
        // other apps accessible around the picker without stealing focus.
        let above = desktop.picker_visible();
        if self.window_updates.is_some() && self.picker_above != above {
            compat::set_above(&self.connection, self.root, self.window, above)?;
            self.picker_above = above;
        }
        if activate {
            if let Err(error) = compat::focus(&self.connection, self.root, self.window) {
                tracing::debug!(%error, "could not focus the native desktop");
            }
        }
        self.present_snap(desktop, omit)?;
        if let Some(layer) = self.drag_overlay.as_mut().filter(|_| omit.is_none()) {
            // EGL can queue the swap. Leave the final drag pixels covering the
            // handoff until the desktop has presented at the new location.
            if layer.retiring || self.gpu.is_none() {
                self.connection.destroy_window(layer.window)?;
                self.drag_overlay = None;
            } else {
                layer.retiring = true;
                desktop.redraw = true;
            }
        }
        let output = Rectangle::from_size(self.logical);
        let glass = desktop.glass();
        let mut overlays = std::mem::take(&mut self.shell_overlays);
        let result = (|| {
            // EGL swaps and X11 map/unmap events can land on different refreshes.
            // Keep the opaque taskbar mapped throughout the X11 session, even
            // when the last external window is minimized. Native-only popups
            // still use the desktop renderer for translucent animations.
            // In glass mode the native taskbar already samples its backdrop.
            // A second copy above it would obscure that blur.
            let dock = desktop
                .input_shell()
                .and_then(|shell| shell.dock_bounds(self.logical));
            let mut panels = if !self.external_frames.is_empty() {
                desktop.panels(None)
            } else if self.window_updates.is_some() && desktop.glass().is_none() {
                desktop.taskbar().into_iter().collect()
            } else {
                Vec::new()
            };
            panels.retain(|p| p.opacity > 0 && p.bounds.intersection(output).is_some());
            while overlays.len() < panels.len() {
                overlays.push(self.new_overlay()?);
            }
            // The launcher and volume HUD slide *under* the taskbar. Keep
            // its mapped window intact when either inserts a panel before it.
            let mut reordered = false;
            if let Some(dock) = dock {
                let physical = dock.map_output(self.logical, self.size);
                let old = overlays.iter().position(|o| o.bounds == Some(physical));
                let new = panels.iter().position(|p| p.bounds == dock);
                if let (Some(from), Some(to)) = (old, new) {
                    reordered = from != to;
                    overlays.swap(from, to);
                }
            }
            let used = panels.len();
            // Stack new overlays before mapping them. During a slide, only
            // their position changes and the existing stacking stays intact.
            let visible = &overlays[..used];
            if reordered || visible.iter().any(|o| o.bounds.is_none()) {
                for overlay in visible {
                    self.connection.configure_window(
                        overlay.window,
                        &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                    )?;
                }
            }
            for (overlay, panel) in overlays.iter_mut().zip(panels) {
                self.place_overlay(overlay, panel, glass)?;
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
        if let Some(panel) = desktop
            .file_drag_panel()
            .filter(|_| desktop.drag_over_external())
        {
            let mut overlay = match self.file_drag_overlay.take() {
                Some(overlay) => overlay,
                None => {
                    let overlay = self.new_overlay()?;
                    self.connection.shape_rectangles(
                        SO::SET,
                        SK::INPUT,
                        ClipOrdering::UNSORTED,
                        overlay.window,
                        0,
                        0,
                        &[],
                    )?;
                    overlay
                }
            };
            if overlay.bounds.is_none() {
                self.connection.configure_window(
                    overlay.window,
                    &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                )?;
            }
            self.place_overlay(&mut overlay, panel, glass)?;
            self.file_drag_overlay = Some(overlay);
        } else if let Some(overlay) = &mut self.file_drag_overlay {
            if overlay.bounds.take().is_some() {
                self.connection.unmap_window(overlay.window)?;
            }
        }
        self.connection.flush()?;
        Ok(())
    }

    // Openbox raises the shared Senin surface as a single X11 window. Cut out
    // external frames underneath, then add native windows back. Shell
    // panels are separate override-redirect windows above both layers.
    // A bounding shape clips both pixels and pointer delivery.
    pub(super) fn shape_desktop(
        &mut self,
        desktop: &mut Desktop,
        omit: Option<WindowId>,
    ) -> Result<(), Error> {
        // Clip the undecorated Openbox frame, leaving the full Senin drawable
        // backed by Composite. Reshaping that drawable during a drag exposes
        // its cleared background between the shape change and the next swap.
        let Some(frame) = self.desktop_frame else {
            return Ok(());
        };
        // X already clips the desktop under higher siblings. Cutting those
        // out a second time exposes whatever is below Senin at the old bounds
        // between a move/resize and the next ConfigureNotify.
        let below = if desktop.picker_visible() {
            &self.external_frames[..]
        } else {
            &self.external_frames[..self.frames_below_desktop]
        };
        if below.is_empty() {
            if self.desktop_shape.is_some() {
                self.connection
                    .shape_mask(SO::SET, SK::BOUNDING, frame, 0, 0, x11rb::NONE)?;
                self.desktop_shape = None;
            }
            return Ok(());
        }
        let output = Rectangle::from_size(self.size);
        let mut regions = vec![output];
        // Build the mask in stacking order. An external window covers only
        // native clients below it, even after the host window itself is raised.
        let physical = |r: Rectangle| r.map_output(self.logical, self.size).intersection(output);
        for task in desktop.stack() {
            match task {
                TaskId::Native(id) if Some(id) != omit => {
                    regions.extend(desktop.native_regions(id).into_iter().filter_map(physical));
                }
                TaskId::X11(id) => {
                    if let Some(frame) = below.iter().find(|f| f.client == id) {
                        for cut in crate::windows::window_regions(frame.bounds, frame.radius) {
                            subtract(&mut regions, cut);
                        }
                    }
                }
                _ => {}
            }
        }
        if self.desktop_shape.as_ref() == Some(&regions) {
            return Ok(());
        }
        let rectangles: Vec<_> = regions.iter().copied().map(xrect).collect();
        self.connection.shape_rectangles(
            SO::SET,
            SK::BOUNDING,
            ClipOrdering::UNSORTED,
            frame,
            0,
            0,
            &rectangles,
        )?;
        self.desktop_shape = Some(regions);
        Ok(())
    }

    // A swap and a SHAPE request use independent X connections. Moving the
    // bitmap and its rounded mask together avoids showing the previous crop.
    pub(super) fn move_drag_overlay(
        &mut self,
        desktop: &Desktop,
    ) -> Result<Option<WindowId>, Error> {
        let Some((id, bounds, corners)) = desktop
            .drag_window()
            .filter(|_| !self.external_frames.is_empty())
        else {
            return Ok(None);
        };
        let revision = desktop.drag_revision().unwrap_or_default();
        let physical = bounds.map_output(self.logical, self.size);
        let size = physical.size;
        let c = &self.connection;
        if let Some(layer) = &mut self.drag_overlay {
            layer.retiring = false;
            if (layer.id, layer.size, layer.corners, layer.revision)
                == (id, size, corners, revision)
            {
                c.configure_window(
                    layer.window,
                    &ConfigureWindowAux::new()
                        .x(physical.loc.x)
                        .y(physical.loc.y),
                )?;
                return Ok(Some(id));
            }
        }
        let mut pixels = desktop.drag_layer(id).ok_or("lost drag surface")?;
        if pixels.size != size {
            let mut scaled = Canvas::new(size);
            scaled.scale_from(&pixels);
            pixels = scaled;
        }
        // Keep the backdrop frozen with the drag texture until the next
        // client revision, so moving it only needs an X11 configure request.
        if let Some(style) = desktop.glass() {
            let mut layer = self.overlay_backdrop(physical, style);
            let area = Rectangle::from_size(size);
            layer.surface_clipped(area, size, &pixels.pixels, area);
            pixels = layer;
        }
        let pixmap = c.generate_id()?;
        c.create_pixmap(self.depth, pixmap, self.root, size.w as u16, size.h as u16)?;
        self.upload(pixmap, &pixels, Point::default())?;
        let window = c.generate_id()?;
        c.create_window(
            self.depth,
            window,
            self.root,
            physical.loc.x as i16,
            physical.loc.y as i16,
            size.w as u16,
            size.h as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            COPY_FROM_PARENT,
            &CreateWindowAux::new()
                .override_redirect(1)
                .background_pixmap(pixmap),
        )?;
        c.free_pixmap(pixmap)?;
        let rows: Vec<_> = corners
            .regions(Rectangle::from_size(bounds.size))
            .into_iter()
            .map(|r| r.map_output(bounds.size, size))
            .map(xrect)
            .collect();
        c.shape_rectangles(
            SO::SET,
            SK::BOUNDING,
            ClipOrdering::UNSORTED,
            window,
            0,
            0,
            &rows,
        )?;
        c.shape_rectangles(
            SO::SET,
            SK::INPUT,
            ClipOrdering::UNSORTED,
            window,
            0,
            0,
            &[],
        )?;
        c.map_window(window)?;
        // A newly mapped drag surface starts above even the persistent taskbar.
        for overlay in &self.shell_overlays {
            if overlay.bounds.is_some() {
                c.configure_window(
                    overlay.window,
                    &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                )?;
            }
        }
        if let Some(old) = self.drag_overlay.replace(DragOverlay {
            retiring: false,
            id,
            window,
            revision,
            size,
            corners,
        }) {
            c.destroy_window(old.window)?;
        }
        Ok(Some(id))
    }

    // A native preview drawn into the desktop would be cut out wherever
    // an X11 frame is visible. Cache one input-transparent surface per target.
    fn present_snap(&mut self, desktop: &Desktop, omit: Option<WindowId>) -> Result<(), Error> {
        let target = if omit.is_some() {
            self.drag_overlay
                .as_ref()
                .zip(desktop.snap_bounds())
                .map(|(drag, bounds)| (drag.window, bounds.map_output(self.logical, self.size)))
        } else {
            self.external_snap
        };
        let c = &self.connection;
        if let Some(old) = &self.snap_overlay {
            if target == Some((old.sibling, old.bounds)) {
                return Ok(());
            }
            c.destroy_window(old.window)?;
            self.snap_overlay = None;
        }
        let Some((sibling, bounds)) = target else {
            return Ok(());
        };
        let mut pixels = self.sample_backdrop(bounds, Some(sibling));
        Desktop::paint_snap(&mut pixels, Rectangle::from_size(bounds.size));
        let pixmap = c.generate_id()?;
        let (w, h) = (bounds.size.w as u16, bounds.size.h as u16);
        c.create_pixmap(self.depth, pixmap, self.root, w, h)?;
        self.upload(pixmap, &pixels, Point::default())?;
        let window = c.generate_id()?;
        c.create_window(
            self.depth,
            window,
            self.root,
            bounds.loc.x as i16,
            bounds.loc.y as i16,
            w,
            h,
            0,
            WindowClass::INPUT_OUTPUT,
            COPY_FROM_PARENT,
            &CreateWindowAux::new()
                .override_redirect(1)
                .background_pixmap(pixmap),
        )?;
        c.free_pixmap(pixmap)?;
        c.shape_rectangles(
            SO::SET,
            SK::INPUT,
            ClipOrdering::UNSORTED,
            window,
            0,
            0,
            &[],
        )?;
        // The dragged app can disappear between the monitor update and this request.
        if c.configure_window(
            window,
            &ConfigureWindowAux::new()
                .sibling(sibling)
                .stack_mode(StackMode::BELOW),
        )?
        .check()
        .is_err()
        {
            c.destroy_window(window)?;
            return Ok(());
        }
        c.map_window(window)?;
        self.snap_overlay = Some(SnapOverlay {
            window,
            sibling,
            bounds,
        });
        Ok(())
    }

    pub(super) fn is_shell_overlay(&self, window: u32) -> bool {
        self.shell_overlays
            .iter()
            .any(|overlay| overlay.window == window)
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
            appearance: 0,
            glass: None,
            sample: None,
        })
    }

    fn place_overlay(
        &self,
        overlay: &mut Overlay,
        panel: Panel<'_>,
        glass: Option<Glass>,
    ) -> Result<(), Error> {
        let bounds = panel.bounds.map_output(self.logical, self.size);
        let size = bounds.size;
        let resize = overlay.bounds.is_none_or(|old| old.size != size);
        // X11 shapes have binary coverage. Slide the opaque image instead of
        // blending its opacity with an unrelated solid color or wallpaper.
        let appearance = panel.image.id;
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
            // Overlays are mapped in paint order. Raising a moving window every
            // frame would lift it above a stationary taskbar or another popup.
            let geometry = ConfigureWindowAux::new()
                .x(bounds.loc.x)
                .y(bounds.loc.y)
                .width(size.w as u32)
                .height(size.h as u32);
            self.connection
                .configure_window(overlay.window, &geometry)?;
        }
        // A slide only moves the X window. Keep its blurred pixmap anchored
        // to the final position instead of reading back every client per frame.
        let sample = glass.map(|_| {
            let resting = panel.resting_bounds().map_output(self.logical, self.size);
            Rectangle::new(resting.loc, size)
        });
        let backdrop_changed = overlay.glass != glass || overlay.sample != sample;
        if resize || overlay.appearance != appearance || backdrop_changed {
            let mut canvas = if let (Some(style), Some(area)) = (glass, sample) {
                self.overlay_backdrop(area, style)
            } else {
                Canvas::new(panel.bounds.size)
            };
            let drawing = Rectangle::from_size(canvas.size);
            canvas.fill(drawing, 0x121825);
            canvas.overlay(drawing, panel.image, 255);
            canvas.end_glass();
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
            self.shape_overlay(overlay.window, &panel)?;
            self.connection
                .clear_area(false, overlay.window, 0, 0, 0, 0)?;
        }
        if overlay.bounds.is_none() {
            self.connection.map_window(overlay.window)?;
        }
        overlay.bounds = Some(bounds);
        overlay.glass = glass;
        overlay.sample = sample;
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
        let size = panel.bounds.map_output(self.logical, self.size).size;
        let rows: Vec<_> = panel_shape(panel, size).into_iter().map(xrect).collect();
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

pub(super) fn xrect(r: Rectangle) -> XRect {
    XRect {
        x: r.loc.x as i16,
        y: r.loc.y as i16,
        width: r.size.w as u16,
        height: r.size.h as u16,
    }
}

// Use the same silhouette above and below the desktop. Transparent corners
// must leave the external client visible and clickable. Coalesce equal rows.
fn panel_shape(panel: &Panel<'_>, size: Size) -> Vec<Rectangle> {
    let image = panel.image;
    let mut strips: Vec<Rectangle> = Vec::new();
    for (y, row) in image
        .bgra
        .chunks_exact(image.size.w as usize * 4)
        .enumerate()
    {
        let visible = |p: &[u8]| p[3] >= 96;
        let Some(first) = row.chunks_exact(4).position(visible) else {
            continue;
        };
        let last = row.chunks_exact(4).rposition(visible).unwrap();
        let strip = Rectangle::new(
            (first as i32, y as i32).into(),
            ((last - first + 1) as i32, 1).into(),
        )
        .map_output(image.size, size);
        if strip.size.w == 0 || strip.size.h == 0 {
            continue;
        }
        if let Some(prev) = strips.last_mut() {
            if prev.loc.x == strip.loc.x
                && prev.size.w == strip.size.w
                && prev.loc.y + prev.size.h == strip.loc.y
            {
                prev.size.h += strip.size.h;
                continue;
            }
        }
        strips.push(strip);
    }
    strips
}

pub(super) fn subtract(regions: &mut Vec<Rectangle>, cut: Rectangle) {
    for i in (0..regions.len()).rev() {
        let r = regions[i];
        let Some(hole) = r.intersection(cut) else {
            continue;
        };
        regions.swap_remove(i);
        let (x, y) = (r.loc.x, r.loc.y);
        let (left, top) = (hole.loc.x, hole.loc.y);
        let (right, bottom) = (left + hole.size.w, top + hole.size.h);
        for (x, y, w, h) in [
            (x, y, r.size.w, top - y),
            (x, bottom, r.size.w, y + r.size.h - bottom),
            (x, top, left - x, hole.size.h),
            (right, top, x + r.size.w - right, hole.size.h),
        ] {
            if w > 0 && h > 0 {
                regions.push(Rectangle::new((x, y).into(), (w, h).into()));
            }
        }
    }
}

#[test]
fn scaled_menu_corners_leave_external_pixels_visible() {
    let size = (5, 4).into();
    let mut pixels = vec![255; 5 * 4 * 4];
    for i in [0, 4, 15, 19] {
        pixels[i * 4 + 3] = 0;
    }
    let image = crate::render::Image::new(size, pixels);
    let menu = Panel {
        bounds: Rectangle::from_size(size),
        image: &image,
        slide_y: 0,
        opacity: 255,
    };
    let strips = panel_shape(&menu, (10, 8).into());
    assert_eq!(strips.len(), 3);
    for y in 0..8 {
        for x in 0..10 {
            let corner = !(2..8).contains(&x) && !(2..6).contains(&y);
            assert_eq!(strips.iter().any(|r| r.contains((x, y))), !corner);
        }
    }
}

#[test]
fn overlapping_external_frames_leave_only_uncovered_pixels() {
    let output = Rectangle::from_size((24, 16).into());
    let cuts = [
        Rectangle::new((-3, 2).into(), (14, 9).into()),
        Rectangle::new((7, 6).into(), (20, 18).into()),
    ];
    let mut regions = vec![output];
    for cut in cuts {
        subtract(&mut regions, cut);
    }
    for x in 0..24 {
        for y in 0..16 {
            let count = regions.iter().filter(|r| r.contains((x, y))).count();
            assert_eq!(count, usize::from(!cuts.iter().any(|r| r.contains((x, y)))));
        }
    }
}
