//! Spotify's Linux X11 client requests server decorations. Cover only the
//! reserved title strip. Leave moving, resizing and double-clicks to Openbox.
use super::{close, minimize, property, window_request, Atoms, Client, Error, XRect};
use x11rb::protocol::xproto::{
    ConfigureWindowAux, CreateGCAux, CreateWindowAux, Point, Segment, WindowClass,
};
use x11rb::{
    connection::Connection,
    protocol::{
        shape::{ConnectionExt as _, SK, SO},
        xproto::{
            AtomEnum, ChangeGCAux, ClipOrdering, ConnectionExt as _, CoordMode, EventMask, Window,
        },
        Event,
    },
    rust_connection::RustConnection,
};

const BUTTON: u16 = 46;
const CONTROLS: u16 = BUTTON * 3;

pub(super) struct Bar {
    id: Window,
    width: u16,
    height: u16,
    maximized: bool,
    hover: Option<u16>,
    pressed: Option<u16>,
}

fn title_height(extents: &[u32]) -> Option<u16> {
    match extents {
        [_, _, top @ 20..=80, _] => Some(*top as u16),
        _ => None,
    }
}

fn dimensions(c: &RustConnection, a: &Atoms, cl: &Client) -> Result<Option<(u16, u16)>, Error> {
    if cl.frame == cl.window
        || cl.fullscreen
        || cl.skip
        || !cl
            .task
            .class
            .as_deref()
            .is_some_and(|class| class.eq_ignore_ascii_case("spotify"))
        || std::env::var_os("SENIN_SAFE_MODE").is_some()
        || property(c, cl.window, a.kind, AtomEnum::ATOM)?.first() != Some(&a.normal)
    {
        return Ok(None);
    }
    let Some(height) = title_height(&property(c, cl.window, a.extents, AtomEnum::CARDINAL)?) else {
        return Ok(None);
    };
    let frame = c.get_geometry(cl.frame)?.reply()?;
    Ok((frame.width >= CONTROLS + 80 && frame.height > height).then_some((frame.width, height)))
}

pub(super) fn sync(
    c: &RustConnection,
    a: &Atoms,
    cl: &mut Client,
    maximized: bool,
) -> Result<(), Error> {
    let Some((width, height)) = dimensions(c, a, cl)? else {
        if let Some(bar) = cl.bar.take() {
            c.destroy_window(bar.id)?;
        }
        return Ok(());
    };
    if cl.bar.is_none() {
        let id = c.generate_id()?;
        let events = EventMask::EXPOSURE
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION
            | EventMask::LEAVE_WINDOW
            | EventMask::ENTER_WINDOW;
        c.create_window(
            0,
            id,
            cl.frame,
            0,
            0,
            width,
            height,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new()
                .background_pixel(0)
                .override_redirect(1)
                .event_mask(events),
        )?
        .check()?;
        cl.bar = Some(Bar {
            id,
            width: 0,
            height: 0,
            maximized,
            hover: None,
            pressed: None,
        });
    }
    let bar = cl.bar.as_mut().unwrap();
    if (bar.width, bar.height, bar.maximized) == (width, height, maximized) {
        return Ok(());
    }
    c.configure_window(
        bar.id,
        &ConfigureWindowAux::new()
            .width(u32::from(width))
            .height(u32::from(height)),
    )?;
    // Pass input outside the controls through to the existing title bar.
    c.shape_rectangles(
        SO::SET,
        SK::INPUT,
        ClipOrdering::UNSORTED,
        bar.id,
        0,
        0,
        &[XRect {
            x: (width - CONTROLS) as i16,
            y: if maximized { 0 } else { 2 },
            width: CONTROLS,
            height,
        }],
    )?
    .check()?;
    bar.width = width;
    bar.height = height;
    bar.maximized = maximized;
    bar.hover = None;
    bar.pressed = None;
    c.map_window(bar.id)?;
    bar.draw(c)
}

impl Bar {
    fn hit(&self, x: i16, y: i16) -> Option<u16> {
        if x < 0 || y < 0 || y as u16 >= self.height || x as u16 >= self.width {
            return None;
        }
        let offset = self.width - 1 - x as u16;
        (offset < CONTROLS).then_some(offset / BUTTON)
    }

    fn draw(&self, c: &RustConnection) -> Result<(), Error> {
        let gc = c.generate_id()?;
        let y = self.height as i16 / 2;
        let x = self.width as i16 - BUTTON as i16 / 2;
        let mid = x - BUTTON as i16;
        let left = mid - BUTTON as i16;
        let bg = match self.hover {
            Some(0) => 0xe81123,
            Some(_) => 0x282828,
            None => 0,
        };
        c.create_gc(gc, self.id, &CreateGCAux::new().foreground(bg))?;
        c.clear_area(false, self.id, 0, 0, 0, 0)?;
        if let Some(i) = self.hover {
            c.poly_fill_rectangle(
                self.id,
                gc,
                &[XRect {
                    x: (self.width - (i + 1) * BUTTON) as i16,
                    y: 0,
                    width: BUTTON,
                    height: self.height,
                }],
            )?;
        }
        c.change_gc(gc, &ChangeGCAux::new().foreground(0xffffff))?;
        let line = |x1, y1, x2, y2| Segment { x1, y1, x2, y2 };
        c.poly_segment(
            self.id,
            gc,
            &[
                line(left - 5, y, left + 5, y),
                line(x - 5, y - 5, x + 5, y + 5),
                line(x - 5, y + 5, x + 5, y - 5),
            ],
        )?;
        let side = if self.maximized { 8 } else { 10 };
        c.poly_rectangle(
            self.id,
            gc,
            &[XRect {
                x: mid - 5,
                y: y + 5 - side as i16,
                width: side,
                height: side,
            }],
        )?;
        if self.maximized {
            let point = |dx, dy| Point {
                x: mid + dx,
                y: y + dy,
            };
            c.poly_line(
                CoordMode::ORIGIN,
                self.id,
                gc,
                &[
                    point(-3, -3),
                    point(-3, -5),
                    point(5, -5),
                    point(5, 3),
                    point(3, 3),
                ],
            )?;
        }
        c.free_gc(gc)?;
        c.flush()?;
        Ok(())
    }
}

pub(super) fn handle(
    c: &RustConnection,
    a: &Atoms,
    root: Window,
    clients: &mut [Client],
    event: &Event,
) -> Result<(), Error> {
    let (id, x, y) = match event {
        Event::Expose(e) if e.count == 0 => (e.window, 0, 0),
        Event::MotionNotify(e) => (e.event, e.event_x, e.event_y),
        Event::EnterNotify(e) => (e.event, e.event_x, e.event_y),
        Event::LeaveNotify(e) => (e.event, -1, -1),
        Event::ButtonPress(e) | Event::ButtonRelease(e) if e.detail == 1 => {
            (e.event, e.event_x, e.event_y)
        }
        _ => return Ok(()),
    };
    let Some(cl) = clients
        .iter_mut()
        .find(|cl| cl.bar.as_ref().is_some_and(|b| b.id == id))
    else {
        return Ok(());
    };
    let bar = cl.bar.as_mut().unwrap();
    if matches!(event, Event::Expose(_)) {
        return bar.draw(c);
    }
    let hit = bar.hit(x, y);
    if bar.hover != hit {
        bar.hover = hit;
        bar.draw(c)?;
    }
    match event {
        Event::ButtonPress(_) => bar.pressed = hit,
        Event::ButtonRelease(_) if bar.pressed.take() == hit => match hit {
            Some(0) => close(c, root, cl.window)?,
            Some(1) => window_request(
                c,
                root,
                cl.window,
                b"_NET_WM_STATE",
                [2, a.max_h, a.max_v, 2, 0],
            )?,
            Some(2) => {
                cl.capture_preview(c);
                minimize(c, root, cl.window)?;
            }
            _ => {}
        },
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_cover_a_reserved_title_bar() {
        assert_eq!(title_height(&[1, 1, 38, 1]), Some(38));
        for extents in [&[][..], &[0, 0, 0, 0], &[1, 1, 1, 1], &[0, 0, u32::MAX, 0]] {
            assert_eq!(title_height(extents), None);
        }
    }
}
