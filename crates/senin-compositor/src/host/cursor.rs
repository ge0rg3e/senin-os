use crate::{geometry::Point, windows::ResizeCursor, Error};
use x11rb::{
    connection::Connection,
    protocol::{
        shape::{ConnectionExt as _, SK, SO},
        xproto::{
            ChangeGCAux, ChangeWindowAttributesAux, ClipOrdering, ConfigureWindowAux,
            ConnectionExt as _, CoordMode, CreateGCAux, CreateWindowAux, Point as XPoint,
            PolyShape, Window, WindowClass,
        },
    },
    rust_connection::RustConnection,
    COPY_FROM_PARENT,
};

// QEMU can hide the host pointer and XSecureLock hides the server cursor.
// A shaped child follows the physical hotspot without repainting the login UI.
pub(crate) struct LoginCursor {
    window: Window,
    position: Option<Point>,
}

impl LoginCursor {
    pub fn new(c: &RustConnection, parent: Window, depth: u8) -> Result<Self, Error> {
        let version = c.shape_query_version()?.reply()?;
        if (version.major_version, version.minor_version) < (1, 1) {
            return Err("SHAPE 1.1 required".into());
        }
        let (w, h) = (17, 23);
        let arrow = |inset: i16| {
            [
                (inset, 2 * inset),
                (inset, 19 - 2 * inset),
                (5, 14 + inset),
                (9, 22 - inset),
                (13 - inset, 20),
                (10 + inset, 13 - inset),
                (17 - 2 * inset, 13 - inset),
            ]
            .map(|(x, y)| XPoint { x, y })
        };
        let area = [x11rb::protocol::xproto::Rectangle {
            x: 0,
            y: 0,
            width: w,
            height: h,
        }];
        let mask = c.generate_id()?;
        let gc = c.generate_id()?;
        c.create_pixmap(1, mask, parent, w, h)?;
        c.create_gc(gc, mask, &CreateGCAux::new().foreground(0))?;
        c.poly_fill_rectangle(mask, gc, &area)?;
        // Use the empty bitmap as the server cursor mask before drawing the arrow.
        let blank = c.generate_id()?;
        c.create_cursor(blank, mask, mask, 0, 0, 0, 0, 0, 0, 0, 0)?
            .check()?;
        c.change_gc(gc, &ChangeGCAux::new().foreground(1))?;
        c.fill_poly(mask, gc, PolyShape::NONCONVEX, CoordMode::ORIGIN, &arrow(0))?;
        c.free_gc(gc)?;

        let pixels = c.generate_id()?;
        let fill = c.generate_id()?;
        c.create_pixmap(depth, pixels, parent, w, h)?;
        c.create_gc(fill, pixels, &CreateGCAux::new().foreground(0x101523))?;
        c.poly_fill_rectangle(pixels, fill, &area)?;
        c.change_gc(fill, &ChangeGCAux::new().foreground(0xffffff))?;
        c.fill_poly(
            pixels,
            fill,
            PolyShape::NONCONVEX,
            CoordMode::ORIGIN,
            &arrow(1),
        )?;
        c.free_gc(fill)?;

        let window = c.generate_id()?;
        c.create_window(
            depth,
            window,
            parent,
            0,
            0,
            w,
            h,
            0,
            WindowClass::INPUT_OUTPUT,
            COPY_FROM_PARENT,
            &CreateWindowAux::new()
                .override_redirect(1)
                .background_pixmap(pixels),
        )?
        .check()?;
        c.free_pixmap(pixels)?;
        c.shape_mask(SO::SET, SK::BOUNDING, window, 0, 0, mask)?
            .check()?;
        c.free_pixmap(mask)?;
        // The entire arrow, including the tip, must pass clicks to the parent.
        c.shape_rectangles(
            SO::SET,
            SK::INPUT,
            ClipOrdering::UNSORTED,
            window,
            0,
            0,
            &[],
        )?
        .check()?;
        c.change_window_attributes(parent, &ChangeWindowAttributesAux::new().cursor(blank))?
            .check()?;
        c.free_cursor(blank)?;
        Ok(Self {
            window,
            position: None,
        })
    }

    pub fn move_to(&mut self, c: &RustConnection, point: Point) -> Result<(), Error> {
        if self.position == Some(point) {
            return Ok(());
        }
        c.configure_window(
            self.window,
            &ConfigureWindowAux::new().x(point.x).y(point.y),
        )?;
        if self.position.is_none() {
            c.map_window(self.window)?;
        }
        self.position = Some(point);
        c.flush()?;
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct ResizeCursors {
    horizontal: u32,
    vertical: u32,
    nwse: u32,
    nesw: u32,
    pointer: u32,
    current: u32,
}

impl ResizeCursors {
    pub fn new(c: &RustConnection, screen: usize) -> Result<Self, Error> {
        let resources = x11rb::resource_manager::new_from_default(c)?;
        let theme = x11rb::cursor::Handle::new(c, screen, &resources)?.reply()?;
        let load = |name, glyph| -> Result<u32, Error> {
            if let Ok(cursor) = theme.load_cursor(c, name) {
                if cursor != x11rb::NONE {
                    return Ok(cursor);
                }
            }
            // Minimal X servers may only provide the standard X cursor font.
            let font = c.generate_id()?;
            c.open_font(font, b"cursor")?.check()?;
            let cursor = c.generate_id()?;
            c.create_glyph_cursor(
                cursor,
                font,
                font,
                glyph,
                glyph + 1,
                0,
                0,
                0,
                u16::MAX,
                u16::MAX,
                u16::MAX,
            )?
            .check()?;
            c.close_font(font)?;
            Ok(cursor)
        };
        Ok(Self {
            horizontal: load("ew-resize", 108)?,
            vertical: load("ns-resize", 116)?,
            nwse: load("nwse-resize", 14)?,
            nesw: load("nesw-resize", 12)?,
            pointer: load("pointer", 60)?,
            current: x11rb::NONE,
        })
    }

    pub fn set(
        &mut self,
        c: &RustConnection,
        window: Window,
        shape: Option<ResizeCursor>,
        pointer: bool,
    ) -> Result<(), Error> {
        let cursor = match shape {
            Some(ResizeCursor::Horizontal) => self.horizontal,
            Some(ResizeCursor::Vertical) => self.vertical,
            Some(ResizeCursor::NwSe) => self.nwse,
            Some(ResizeCursor::NeSw) => self.nesw,
            None if pointer => self.pointer,
            None => x11rb::NONE,
        };
        if self.current != cursor {
            c.change_window_attributes(window, &ChangeWindowAttributesAux::new().cursor(cursor))?;
            c.flush()?;
            self.current = cursor;
        }
        Ok(())
    }
}
