//! Openbox owns the title-bar bindings. Forward their invocation to the
//! running shell so menus share its scale, theme, input and overlay stack.
use super::{compat, Desktop, Error, Host};
use crate::shell::FrameAction;
use x11rb::{
    connection::Connection,
    protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask, Window},
    rust_connection::RustConnection,
};

pub(super) const MENU: &[u8] = b"_SENIN_WINDOW_MENU";

fn atom(c: &RustConnection, name: &[u8]) -> Result<u32, Error> {
    Ok(c.intern_atom(false, name)?.reply()?.atom)
}

pub(crate) fn request() -> Result<(), Error> {
    let (c, screen) = x11rb::connect(None)?;
    let root = c.setup().roots[screen].root;
    let menu = atom(&c, MENU)?;
    let owner = c.get_selection_owner(menu)?.reply()?.owner;
    if owner == x11rb::NONE {
        return Ok(());
    }
    let pointer = c.query_pointer(root)?.reply()?;
    let data = [pointer.root_x as u32, pointer.root_y as u32, 0, 0, 0];
    let event = ClientMessageEvent::new(32, owner, menu, data);
    c.send_event(false, owner, EventMask::NO_EVENT, event)?
        .check()?;
    Ok(())
}

impl Host {
    pub(super) fn open_window_menu(
        &self,
        desktop: &mut Desktop,
        x: i16,
        y: i16,
    ) -> Result<(), Error> {
        let c = &self.connection;
        let active = compat::property(
            c,
            self.root,
            atom(c, b"_NET_ACTIVE_WINDOW")?,
            AtomEnum::WINDOW,
        )?;
        let Some(frame) = self
            .external_frames
            .iter()
            .find(|f| Some(&f.client) == active.first())
        else {
            return Ok(());
        };
        let id = frame.client;
        let allowed =
            compat::property(c, id, atom(c, b"_NET_WM_ALLOWED_ACTIONS")?, AtomEnum::ATOM)?;
        let states = compat::property(c, id, atom(c, b"_NET_WM_STATE")?, AtomEnum::ATOM)?;
        let can = |name| -> Result<bool, Error> { Ok(allowed.contains(&atom(c, name)?)) };
        let has = |name| -> Result<bool, Error> { Ok(states.contains(&atom(c, name)?)) };
        let maximized =
            has(b"_NET_WM_STATE_MAXIMIZED_HORZ")? && has(b"_NET_WM_STATE_MAXIMIZED_VERT")?;
        let mut rows = Vec::new();
        use FrameAction::*;
        if can(b"_NET_WM_ACTION_MINIMIZE")? {
            rows.push(Minimize);
        }
        if can(b"_NET_WM_ACTION_MAXIMIZE_HORZ")? && can(b"_NET_WM_ACTION_MAXIMIZE_VERT")? {
            rows.push(Maximize(maximized));
        }
        if !maximized && can(b"_NET_WM_ACTION_MOVE")? {
            rows.push(Move);
        }
        if !maximized && can(b"_NET_WM_ACTION_RESIZE")? {
            rows.push(Resize);
        }
        if can(b"_NET_WM_ACTION_ABOVE")? {
            rows.push(Above(has(b"_NET_WM_STATE_ABOVE")?));
        }
        if can(b"_NET_WM_ACTION_BELOW")? {
            rows.push(Below(has(b"_NET_WM_STATE_BELOW")?));
        }
        if can(b"_NET_WM_ACTION_SHADE")? {
            rows.push(Shade(has(b"_NET_WM_STATE_SHADED")?));
        }
        if can(b"_OB_WM_ACTION_UNDECORATE")? {
            rows.push(Decorations(has(b"_OB_WM_STATE_UNDECORATED")?));
        }
        if can(b"_NET_WM_ACTION_CLOSE")? {
            rows.push(Close);
        }
        if rows.is_empty() {
            return Ok(());
        }
        let point = if frame.bounds.contains((i32::from(x), i32::from(y))) {
            self.logical_point(x, y)
        } else {
            self.logical_rectangle(frame.bounds).loc + (12, 38).into()
        };
        if let Some(shell) = desktop.input_shell() {
            shell.open_window_menu(point, id, rows);
            desktop.redraw = true;
        }
        Ok(())
    }

    pub(super) fn window_action(&self, id: Window, action: FrameAction) -> Result<(), Error> {
        use FrameAction::*;
        let c = &self.connection;
        let change = |state: &[u8], current: bool, second| {
            compat::window_request(
                c,
                self.root,
                id,
                b"_NET_WM_STATE",
                [u32::from(!current), atom(c, state)?, second, 2, 0],
            )
        };
        match action {
            Minimize => compat::minimize(c, self.root, id),
            Close => compat::close(c, self.root, id),
            Maximize(on) => change(
                b"_NET_WM_STATE_MAXIMIZED_HORZ",
                on,
                atom(c, b"_NET_WM_STATE_MAXIMIZED_VERT")?,
            ),
            Above(on) => change(b"_NET_WM_STATE_ABOVE", on, 0),
            Below(on) => change(b"_NET_WM_STATE_BELOW", on, 0),
            Shade(on) => change(b"_NET_WM_STATE_SHADED", on, 0),
            Decorations(off) => change(b"_OB_WM_STATE_UNDECORATED", off, 0),
            Move | Resize => {
                let p = c.query_pointer(self.root)?.reply()?;
                let direction = if matches!(action, Move) { 10 } else { 9 };
                compat::window_request(
                    c,
                    self.root,
                    id,
                    b"_NET_WM_MOVERESIZE",
                    [p.root_x as u32, p.root_y as u32, direction, 0, 2],
                )
            }
        }
    }
}
