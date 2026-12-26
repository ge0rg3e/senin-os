//! Window placement runs on the X11 monitor connection. Openbox owns the
//! frames, including the saved geometry for a maximized client.
use super::{property, viewable_bounds, window_request, Atoms, Client, Error, Rectangle};
use crate::{
    geometry::Point,
    windows::{Mode, Row},
};
use x11rb::{
    protocol::{
        xproto::{AtomEnum, ConnectionExt, KeyButMask, NotifyMode, Window},
        Event,
    },
    rust_connection::RustConnection,
};

pub(in crate::host) fn shortcut(symbol: u32, ctrl: bool) -> Option<u8> {
    Some(match (symbol, ctrl) {
        (0xff51, false) => b'L',
        (0xff53, false) => b'R',
        (0xff52, false) => b'U',
        (0xff54, false) => b'D',
        (0xff52, true) => b'T',
        (0xff54, true) => b'B',
        _ => return None,
    })
}

#[derive(Default)]
pub(super) struct Placement {
    tile: Option<(Rectangle, Rectangle)>, // floating and tiled frame bounds
    pending: Option<Pending>,
    pub(super) drag: Option<Rectangle>,
}
enum Pending {
    Tile(Mode),
    Drag(Point, Rectangle),
    Restore,
}

struct Manager<'a> {
    c: &'a RustConnection,
    a: &'a Atoms,
    root: Window,
    client: &'a mut Client,
    effects: &'a mut super::animation::Effects,
}
impl Manager<'_> {
    fn work(&self) -> Result<Rectangle, Error> {
        let area = property(self.c, self.root, self.a.workarea, AtomEnum::CARDINAL)?;
        let [x, y, w, h, ..] = area[..] else {
            return Err("no work area".into());
        };
        if !(1..=65535).contains(&w) || !(1..=65535).contains(&h) {
            return Err("invalid work area".into());
        }
        Ok(Rectangle::new(
            (x as i32, y as i32).into(),
            (w as i32, h as i32).into(),
        ))
    }
    fn bounds(&self) -> Result<Rectangle, Error> {
        viewable_bounds(self.c, self.client.frame).ok_or_else(|| "window disappeared".into())
    }
    fn state(&self) -> Result<Mode, Error> {
        let state = property(self.c, self.client.window, self.a.state, AtomEnum::ATOM)?;
        Ok(if state.contains(&self.a.fullscreen) {
            Mode::Fullscreen
        } else if state.contains(&self.a.max_h) && state.contains(&self.a.max_v) {
            Mode::Maximized
        } else {
            Mode::Floating
        })
    }
    fn maximize(&mut self, on: bool) -> Result<(), Error> {
        if on {
            if let Ok(work) = self.work() {
                self.effects.prepare_resize(self.c, self.client.frame, work);
            }
        }
        window_request(
            self.c,
            self.root,
            self.client.window,
            b"_NET_WM_STATE",
            [on as u32, self.a.max_h, self.a.max_v, 2, 0],
        )
    }
    fn extents(&self) -> Result<[i32; 4], Error> {
        let e = property(
            self.c,
            self.client.window,
            self.a.extents,
            AtomEnum::CARDINAL,
        )?;
        Ok(match e[..] {
            [l, r, t, b] => [l as i32, r as i32, t as i32, b as i32],
            _ => [0; 4],
        })
    }
    fn place(&mut self, frame: Rectangle) -> Result<(), Error> {
        let [l, r, t, b] = self.extents()?;
        // NorthWest gravity uses frame coordinates but client dimensions.
        window_request(
            self.c,
            self.root,
            self.client.window,
            b"_NET_MOVERESIZE_WINDOW",
            [
                0x2f01,
                frame.loc.x as u32,
                frame.loc.y as u32,
                (frame.size.w - l - r).max(1) as u32,
                (frame.size.h - t - b).max(1) as u32,
            ],
        )
    }
    fn finish(&mut self, pending: Pending) -> Result<(), Error> {
        let bounds = self.bounds()?;
        let original = self.client.placement.tile.map_or(bounds, |t| t.0);
        match pending {
            Pending::Tile(mode) => {
                let work = self.work()?;
                let target = mode.placement(work.size, work);
                self.effects
                    .prepare_resize(self.c, self.client.frame, target);
                self.place(target)?;
                self.client.placement.tile = Some((original, target));
            }
            Pending::Restore => {
                if self.client.placement.tile.take().is_some() {
                    self.effects
                        .prepare_resize(self.c, self.client.frame, original);
                    self.place(original)?;
                }
            }
            Pending::Drag(start, previous) => {
                self.client.placement.tile = None;
                let p = self.c.query_pointer(self.root)?.reply()?;
                let now = Point::from((i32::from(p.root_x), i32::from(p.root_y)));
                let mut frame = original;
                let work = self.work()?;
                if frame.size.w >= work.size.w && frame.size.h >= work.size.h {
                    frame.size = (work.size.w * 3 / 4, work.size.h * 3 / 4).into();
                }
                let offset = start - previous.loc;
                frame.loc = now
                    - (
                        (i64::from(offset.x.clamp(0, previous.size.w)) * i64::from(frame.size.w)
                            / i64::from(previous.size.w.max(1))) as i32,
                        offset.y.clamp(0, 40),
                    )
                        .into();
                self.place(frame)?;
                if self
                    .c
                    .query_pointer(self.root)?
                    .reply()?
                    .mask
                    .contains(KeyButMask::BUTTON1)
                {
                    self.client.placement.drag = Some(frame);
                    window_request(
                        self.c,
                        self.root,
                        self.client.window,
                        b"_NET_WM_MOVERESIZE",
                        [now.x as u32, now.y as u32, 8, 1, 2],
                    )?;
                }
            }
        }
        Ok(())
    }
    fn begin(&mut self, pending: Pending, mode: Mode) -> Result<(), Error> {
        if mode == Mode::Maximized {
            // Frame extents and restored dimensions are valid only once the WM
            // has processed the state change.
            self.maximize(false)?;
            self.client.placement.pending = Some(pending);
            Ok(())
        } else {
            self.finish(pending)
        }
    }
}

pub(super) fn shortcut_window(
    c: &RustConnection,
    a: &Atoms,
    root: Window,
    client: &mut Client,
    effects: &mut super::animation::Effects,
    key: u8,
) -> Result<(), Error> {
    let mut m = Manager {
        c,
        a,
        root,
        client,
        effects,
    };
    let mode = m.state()?;
    if mode == Mode::Fullscreen {
        return Ok(());
    }
    let bounds = m.bounds()?;
    if mode == Mode::Floating
        && m.client
            .placement
            .tile
            .is_some_and(|(_, target)| target != bounds)
    {
        m.client.placement.tile = None;
    }
    m.client.placement.pending = None;
    let pending = match key {
        b'U' => return m.maximize(true),
        b'D' if mode == Mode::Floating && m.client.placement.tile.is_none() => {
            return super::minimize(c, root, m.client.window)
        }
        b'D' => Pending::Restore,
        b'L' | b'R' => Pending::Tile(Mode::Tiled {
            right: key == b'R',
            row: Row::Full,
        }),
        b'T' | b'B'
            if mode == Mode::Floating
                && m.client.placement.tile.is_some()
                && Mode::quarters_fit(m.work()?) =>
        {
            Pending::Tile(Mode::Tiled {
                right: bounds.loc.x > m.work()?.loc.x,
                row: if key == b'T' { Row::Top } else { Row::Bottom },
            })
        }
        _ => return Ok(()),
    };
    m.begin(pending, mode)
}

pub(super) fn handle(
    c: &RustConnection,
    a: &Atoms,
    root: Window,
    manager: Option<Window>,
    clients: &mut [Client],
    effects: &mut super::animation::Effects,
    event: &Event,
) -> Result<(), Error> {
    let (window, anchor) = match event {
        Event::FocusOut(e) if Some(e.event) == manager && e.mode == NotifyMode::UNGRAB => {
            let Some(client) = clients.iter_mut().find(|cl| cl.placement.drag.is_some()) else {
                return Ok(());
            };
            let before = client.placement.drag.take().unwrap();
            let p = c.query_pointer(root)?.reply()?;
            // Escape and our own cancel/restart sequence release the grab
            // while the mouse is still held.
            if p.mask.contains(KeyButMask::BUTTON1) {
                return Ok(());
            }
            let mut m = Manager {
                c,
                a,
                root,
                client,
                effects,
            };
            let work = m.work()?;
            let g = c.get_geometry(root)?.reply()?;
            let output = (i32::from(g.width), i32::from(g.height)).into();
            let point = (i32::from(p.root_x), i32::from(p.root_y)).into();
            let Some(target) = Mode::edge(point, output, work) else {
                return Ok(());
            };
            if m.state()? != Mode::Floating {
                return Ok(());
            }
            let bounds = m.bounds()?;
            if bounds.size != before.size {
                return Ok(());
            }
            // Restore to the pre-drag position, not the off-screen drop point.
            m.client.placement.tile = Some((before, target.placement(output, work)));
            if target == Mode::Maximized {
                m.maximize(true)?;
            } else {
                m.finish(Pending::Tile(target))?;
            }
            return Ok(());
        }
        Event::UnmapNotify(e) => {
            if let Some(cl) = clients
                .iter_mut()
                .find(|cl| cl.frame == e.window || cl.window == e.window)
            {
                cl.placement.drag = None;
            }
            return Ok(());
        }
        Event::ConfigureNotify(e) => {
            let Some(client) = clients
                .iter_mut()
                .find(|cl| cl.window == e.window && cl.placement.pending.is_some())
            else {
                return Ok(());
            };
            let mut m = Manager {
                c,
                a,
                root,
                client,
                effects,
            };
            if m.state()? == Mode::Floating {
                let pending = m.client.placement.pending.take().unwrap();
                m.finish(pending)?;
            }
            return Ok(());
        }
        // Client-drawn titlebars (Chromium, GTK) explicitly request a move.
        Event::ClientMessage(e) if e.type_ == a.moveresize && e.format == 32 => {
            let [x, y, direction, button, source] = e.data.as_data32();
            // Chromium leaves the button field at zero. Verify the actual
            // pointer state below and ignore moves initiated by us (source 2).
            if direction != 8 || button > 1 || source == 2 {
                return Ok(());
            }
            (e.window, Some(Point::from((x as i32, y as i32))))
        }
        // Openbox grabs the keyboard when its own decoration begins a move.
        Event::FocusIn(e) if Some(e.event) == manager && e.mode == NotifyMode::GRAB => {
            let p = c.query_pointer(root)?.reply()?;
            if !p.mask.contains(KeyButMask::BUTTON1) {
                return Ok(());
            }
            let Some(cl) = clients.iter().find(|cl| cl.frame == p.child) else {
                return Ok(());
            };
            (cl.window, None)
        }
        _ => return Ok(()),
    };
    let Some(client) = clients
        .iter_mut()
        .find(|cl| cl.window == window && cl.placement.pending.is_none())
    else {
        return Ok(());
    };
    let mut m = Manager {
        c,
        a,
        root,
        client,
        effects,
    };
    let mode = m.state()?;
    if mode == Mode::Fullscreen {
        return Ok(());
    }
    let p = c.query_pointer(root)?.reply()?;
    if !p.mask.contains(KeyButMask::BUTTON1) {
        return Ok(());
    }
    let frame = m.bounds()?;
    let start = if let Some(point) = anchor {
        point
    } else {
        let point = Point::from((i32::from(p.root_x), i32::from(p.root_y)));
        if !frame.contains(point) || point.y - frame.loc.y >= m.extents()?[2] {
            return Ok(());
        }
        point
    };
    if !frame.contains(start) {
        return Ok(());
    }
    if mode == Mode::Floating {
        let tiled = m
            .client
            .placement
            .tile
            .is_some_and(|(_, target)| target.size == frame.size);
        if !tiled {
            m.client.placement.tile = None;
            m.client.placement.drag = Some(frame);
            return Ok(());
        }
    }
    // Cancel the original move before it can reapply maximized geometry.
    window_request(c, root, window, b"_NET_WM_MOVERESIZE", [0, 0, 11, 1, 2])?;
    m.begin(Pending::Drag(start, frame), mode)
}
