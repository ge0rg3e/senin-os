use std::time::{Duration, Instant};

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use x11rb::{
    connection::Connection,
    protocol::{
        composite::ConnectionExt as _,
        render::{ConnectionExt as _, CreatePictureAux, PictOp, Transform},
        shape::{ConnectionExt as _, SK, SO},
        xproto::{
            ClipOrdering, ConfigureWindowAux, ConnectionExt as _, CreateWindowAux, StackMode,
            Window, WindowClass,
        },
        Event,
    },
    rust_connection::RustConnection,
    COPY_FROM_PARENT,
};

use super::{set_shape, viewable_bounds, Client, Error, Rectangle, Windows};

const OPEN: Duration = Duration::from_millis(190);
const CLOSE: Duration = Duration::from_millis(165);
// Give a newly tiled client time to repaint before exposing its new pixels.
const RESIZE_HOLD: Duration = Duration::from_millis(50);
const INTERVAL: Duration = Duration::from_micros(16_667);

// Keep the X11 client's logical geometry and input surface stable while
// XRender samples its named Composite pixmap at the presentation size.
fn restore(c: &RustConnection, clients: &[Client], frame: Window) -> Result<(), Error> {
    if let Some((w, h, r)) = clients
        .iter()
        .find(|cl| cl.frame == frame)
        .and_then(|cl| cl.applied)
    {
        set_shape(
            c,
            frame,
            Rectangle::from_size((i32::from(w), i32::from(h)).into()),
            r,
        )?;
    }
    Ok(())
}

fn aperture(mut b: Rectangle, amount: f32) -> Rectangle {
    let (x, y) = (
        (b.size.w as f32 * 0.024 * amount).round() as i32,
        (b.size.h as f32 * 0.024 * amount).round() as i32,
    );
    b.loc.x += x;
    b.loc.y += y + (10. * amount).round().min(y as f32) as i32;
    b.size.w -= 2 * x;
    b.size.h -= 2 * y;
    b
}

struct Layer {
    client: Window,
    frame: Window,
    window: Window,
    src: u32,
    dst: u32,
    bounds: Rectangle,
    radius: i32,
    opening: Option<Instant>,
}

impl Layer {
    fn create(
        c: &RustConnection,
        root: Window,
        format: u32,
        cl: &Client,
        bounds: Rectangle,
        opening: bool,
    ) -> Result<Self, Error> {
        let (window, pixmap, src, dst) = (
            c.generate_id()?,
            c.generate_id()?,
            c.generate_id()?,
            c.generate_id()?,
        );
        let radius = cl.applied.map_or(0, |(_, _, r)| r);
        c.composite_name_window_pixmap(cl.frame, pixmap)?.check()?;
        let source = c
            .render_create_picture(src, pixmap, format, &CreatePictureAux::default())?
            .check();
        if let Err(e) = source {
            c.free_pixmap(pixmap)?;
            return Err(e.into());
        }
        let created = c
            .create_window(
                COPY_FROM_PARENT as u8,
                window,
                root,
                bounds.loc.x as i16,
                bounds.loc.y as i16,
                bounds.size.w as u16,
                bounds.size.h as u16,
                0,
                WindowClass::INPUT_OUTPUT,
                COPY_FROM_PARENT,
                &CreateWindowAux::new()
                    .override_redirect(1)
                    .background_pixmap(pixmap),
            )?
            .check();
        c.free_pixmap(pixmap)?;
        if let Err(e) = created {
            c.render_free_picture(src)?;
            return Err(e.into());
        }
        if let Err(e) = c
            .render_create_picture(dst, window, format, &CreatePictureAux::default())?
            .check()
        {
            c.destroy_window(window)?;
            c.render_free_picture(src)?;
            return Err(e.into());
        }
        let layer = Self {
            window,
            frame: cl.frame,
            client: cl.window,
            src,
            dst,
            bounds,
            radius,
            opening: opening.then(Instant::now),
        };
        c.shape_rectangles(
            SO::SET,
            SK::INPUT,
            ClipOrdering::UNSORTED,
            window,
            0,
            0,
            &[],
        )?;
        c.render_set_picture_filter(src, b"bilinear", &[])?;
        if opening {
            if let Err(err) = layer.place(c) {
                layer.destroy(c);
                return Err(err);
            }
        }
        Ok(layer)
    }

    // Keep only the named pixmap alive between animations. A mapped copy
    // under the client trails behind when Openbox moves its frame.
    fn place(&self, c: &RustConnection) -> Result<(), Error> {
        c.configure_window(
            self.window,
            &ConfigureWindowAux::new()
                .sibling(self.frame)
                .stack_mode(StackMode::ABOVE)
                .x(self.bounds.loc.x)
                .y(self.bounds.loc.y),
        )?
        .check()?;
        Ok(())
    }

    fn destroy(&self, c: &RustConnection) {
        let _ = c.destroy_window(self.window);
        let _ = c.render_free_picture(self.src);
        let _ = c.render_free_picture(self.dst);
    }

    fn paint(&self, c: &RustConnection, amount: f32) -> Result<(), Error> {
        let b = aperture(Rectangle::from_size(self.bounds.size), amount);
        self.draw(c, b, false)
    }

    fn cover_resize(&self, c: &RustConnection, target: Rectangle) -> Result<(), Error> {
        c.configure_window(
            self.window,
            &ConfigureWindowAux::new()
                .sibling(self.frame)
                .stack_mode(StackMode::ABOVE)
                .x(target.loc.x)
                .y(target.loc.y)
                .width(target.size.w as u32)
                .height(target.size.h as u32),
        )?
        .check()?;
        self.draw(c, Rectangle::from_size(target.size), true)
    }

    fn draw(&self, c: &RustConnection, b: Rectangle, map: bool) -> Result<(), Error> {
        let ratio = |a: i32, b: i32| ((i64::from(a) << 16) / i64::from(b.max(1))) as i32;
        c.render_set_picture_transform(
            self.src,
            Transform {
                matrix11: ratio(self.bounds.size.w, b.size.w),
                matrix22: ratio(self.bounds.size.h, b.size.h),
                matrix33: 1 << 16,
                ..Default::default()
            },
        )?;
        set_shape(c, self.window, b, self.radius)?;
        if map {
            c.map_window(self.window)?;
        }
        c.render_composite(
            PictOp::SRC,
            self.src,
            x11rb::NONE,
            self.dst,
            0,
            0,
            0,
            0,
            b.loc.x as i16,
            b.loc.y as i16,
            b.size.w as u16,
            b.size.h as u16,
        )?;
        Ok(())
    }
}

pub(super) struct Effects {
    format: Option<u32>,
    backing: Option<Layer>,
    closing: Option<(Layer, Instant)>,
    resizing: Option<(Layer, Rectangle, Instant)>,
    last: Option<Instant>,
    desktop: Option<Window>,
}

impl Effects {
    pub fn new(c: &RustConnection, screen: usize) -> Self {
        let visual = c.setup().roots[screen].root_visual;
        let format = c
            .render_query_pict_formats()
            .ok()
            .and_then(|r| r.reply().ok())
            .and_then(|r| {
                r.screens
                    .get(screen)?
                    .depths
                    .iter()
                    .flat_map(|d| &d.visuals)
                    .find(|v| v.visual == visual)
                    .map(|v| v.format)
            });
        Self {
            format,
            backing: None,
            closing: None,
            resizing: None,
            last: None,
            desktop: None,
        }
    }

    pub fn track(
        &mut self,
        c: &RustConnection,
        clients: &[Client],
        active: Option<Window>,
        current: &Windows,
        root: Window,
        immediate: bool,
    ) {
        self.desktop = current.desktop_frame;
        let Some(format) = self.format else { return };
        // Openbox can keep the parent mapped briefly after client withdrawal.
        // Never acquire a second copy of the same closing frame.
        if self
            .closing
            .as_ref()
            .is_some_and(|(b, _)| Some(b.client) == active)
        {
            return;
        }
        let next = clients
            .iter()
            .find(|cl| {
                Some(cl.window) == active
                    && !cl.skip
                    && !cl.fullscreen
                    && !cl.task.minimized
                    && !immediate
            })
            .and_then(|cl| Some((cl, *current.above_desktop.last()?)));
        if self.resizing.as_ref().is_some_and(|(layer, target, _)| {
            next.is_none_or(|(cl, bounds)| {
                cl.frame != layer.frame || (bounds != *target && bounds != layer.bounds)
            })
        }) {
            self.finish_resize(c);
        }
        if let Some(old) = &mut self.backing {
            if let Some((cl, b)) = &next {
                if old.frame == cl.frame
                    && old.bounds.size == b.size
                    && old.radius == cl.applied.map_or(0, |(_, _, r)| r)
                {
                    if old.bounds.loc != b.loc {
                        old.bounds.loc = b.loc;
                        if old.opening.is_some() {
                            let _ = old.place(c);
                        }
                    }
                    return;
                }
            }
        }
        if let Some(old) = self.backing.take() {
            if !immediate && viewable_bounds(c, old.frame).is_none() {
                self.retire(c, old);
            } else {
                if old.opening.is_some() {
                    let _ = restore(c, clients, old.frame);
                }
                old.destroy(c);
            }
        }
        let Some((cl, b)) = next else {
            let _ = c.flush();
            return;
        };
        if viewable_bounds(c, cl.frame) != Some(b) {
            return;
        }
        let open = cl
            .opening
            .is_some_and(|t| t.elapsed() < Duration::from_millis(450));
        if let Ok(layer) = Layer::create(c, root, format, cl, b, open) {
            if open {
                let _ = set_shape(
                    c,
                    cl.frame,
                    aperture(Rectangle::from_size(b.size), 1.),
                    layer.radius,
                );
                let _ = c.map_window(layer.window);
                let _ = layer.paint(c, 1.);
            }
            self.backing = Some(layer);
        }
        let _ = c.flush();
    }

    // Map the retained pixels before asking Openbox to resize. Waiting
    // for ConfigureNotify exposes the client's unpainted background first.
    pub fn prepare_resize(&mut self, c: &RustConnection, frame: Window, target: Rectangle) {
        self.finish_resize(c);
        let Some(layer) = self.backing.as_ref().filter(|layer| {
            layer.frame == frame && layer.opening.is_none() && layer.bounds.size != target.size
        }) else {
            return;
        };
        if layer.cover_resize(c, target).is_ok() {
            self.resizing = self
                .backing
                .take()
                .map(|layer| (layer, target, Instant::now()));
        }
    }

    fn finish_resize(&mut self, c: &RustConnection) {
        if let Some((layer, _, _)) = self.resizing.take() {
            layer.destroy(c);
        }
    }

    pub fn prepare_minimize(&mut self, c: &RustConnection, clients: &[Client], window: Window) {
        self.finish_resize(c);
        let Some(layer) = self.backing.as_ref().filter(|b| b.client == window) else {
            return;
        };
        if viewable_bounds(c, layer.frame) != Some(layer.bounds) || layer.place(c).is_err() {
            return;
        }
        let mut layer = self.backing.take().unwrap();
        if let Some((old, _)) = self.closing.take() {
            old.destroy(c);
        }
        if layer.opening.take().is_some() {
            let _ = restore(c, clients, layer.frame);
        }
        let _ = c.map_window(layer.window);
        let _ = layer.paint(c, 0.);
        self.closing = Some((layer, Instant::now()));
    }

    fn retire(&mut self, c: &RustConnection, mut layer: Layer) {
        if let Some((old, _)) = self.closing.take() {
            old.destroy(c);
        }
        // Openbox raises the desktop on unmap. Stay immediately above it,
        // below any new dialog, lock window or application.
        if let Some(desktop) = self.desktop {
            let _ = c.configure_window(
                layer.window,
                &ConfigureWindowAux::new()
                    .sibling(desktop)
                    .stack_mode(StackMode::ABOVE),
            );
        }
        layer.opening = None;
        let _ = c.configure_window(
            layer.window,
            &ConfigureWindowAux::new()
                .x(layer.bounds.loc.x)
                .y(layer.bounds.loc.y),
        );
        let _ = c.map_window(layer.window);
        let _ = layer.paint(c, 0.);
        let _ = c.flush();
        self.closing = Some((layer, Instant::now()));
    }

    pub fn unmapped(&mut self, c: &RustConnection, frame: Window, immediate: bool) {
        if self
            .backing
            .as_ref()
            .is_some_and(|b| b.client == frame || b.frame == frame)
        {
            let b = self.backing.take().unwrap();
            if immediate {
                b.destroy(c);
            } else {
                self.retire(c, b);
            }
        }
    }

    pub fn update(
        &mut self,
        c: &RustConnection,
        clients: &[Client],
        immediate: bool,
    ) -> Result<(), Error> {
        let now = Instant::now();
        if !immediate && self.last.is_some_and(|t| now.duration_since(t) < INTERVAL) {
            return Ok(());
        }
        self.last = Some(now);
        if self
            .resizing
            .as_ref()
            .is_some_and(|(_, _, start)| immediate || now.duration_since(*start) >= RESIZE_HOLD)
        {
            self.finish_resize(c);
        }
        if let Some(b) = &mut self.backing {
            if let Some(start) = b.opening {
                let t = now.saturating_duration_since(start).as_secs_f32() / OPEN.as_secs_f32();
                if immediate || t >= 1. {
                    let _ = restore(c, clients, b.frame);
                    c.unmap_window(b.window)?;
                    b.opening = None;
                } else {
                    b.paint(c, (1. - t).powi(3))?;
                }
            }
        }
        if let Some((b, start)) = &self.closing {
            let t = now.saturating_duration_since(*start).as_secs_f32() / CLOSE.as_secs_f32();
            if immediate || t >= 1. {
                b.destroy(c);
                self.closing = None;
            } else {
                b.paint(c, t * t * (2. - t))?;
            }
        }
        c.flush()?;
        Ok(())
    }

    pub fn next_event(
        &self,
        c: &RustConnection,
        requests: &std::os::unix::net::UnixDatagram,
    ) -> Result<Option<Event>, Error> {
        let animating = self.resizing.is_some()
            || self.closing.is_some()
            || self.backing.as_ref().is_some_and(|b| b.opening.is_some());
        if let Some(event) = c.poll_for_event()? {
            return Ok(Some(event));
        }
        let remaining = self
            .last
            .map_or(INTERVAL, |last| INTERVAL.saturating_sub(last.elapsed()));
        let mut fds = [
            PollFd::new(c.stream(), PollFlags::IN),
            PollFd::new(requests, PollFlags::IN),
        ];
        let timeout = Timespec {
            tv_sec: 0,
            tv_nsec: remaining.as_nanos() as _,
        };
        if let Err(e) = poll(&mut fds, animating.then_some(&timeout)) {
            if e != rustix::io::Errno::INTR {
                return Err(e.into());
            }
        }
        Ok(c.poll_for_event()?)
    }
}
