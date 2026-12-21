//! Minimal XDND source support for dropping files into external X11 clients.
use crate::geometry::Point;
use x11rb::COPY_FROM_PARENT;
use x11rb::{
    connection::Connection,
    protocol::{xproto::*, Event},
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
    CURRENT_TIME, NONE,
};

pub(crate) const URI_LIST: &str = "text/uri-list";
pub(crate) const XDND_PROTOCOL: u32 = 5;

pub(crate) struct Source {
    pub window: Window,
    pub target: Window,
    pub selection: Atom,
    pub uri_atom: Atom,
    pub finished: Atom,
    pub status: Atom,
    pub drop: Atom,
    pub time: u32,
    pub data: Vec<u8>,
}

fn atom(conn: &RustConnection, name: &[u8]) -> Result<Atom, x11rb::errors::ReplyOrIdError> {
    Ok(conn.intern_atom(false, name)?.reply()?.atom)
}

pub(crate) fn start(
    conn: &RustConnection,
    root: Window,
    _owner: Window,
    _point: Point,
    paths: &[Vec<u8>],
) -> Result<Option<Source>, Box<dyn std::error::Error>> {
    let aware = atom(conn, b"XdndAware")?;
    let pointer = conn.query_pointer(root)?.reply()?;
    let child = pointer.child;
    let Some(target) = xdnd_target(conn, root, child, aware)? else {
        return Ok(None);
    };
    let selection = atom(conn, b"XdndSelection")?;
    let enter = atom(conn, b"XdndEnter")?;
    let position = atom(conn, b"XdndPosition")?;
    let drop = atom(conn, b"XdndDrop")?;
    let status = atom(conn, b"XdndStatus")?;
    let finished = atom(conn, b"XdndFinished")?;
    let uri_atom = atom(conn, URI_LIST.as_bytes())?;
    let mut data = Vec::new();
    for path in paths {
        if path.is_empty() || !path.starts_with(b"/") {
            return Err("XDND path must be absolute".into());
        }
        data.extend_from_slice(format!("file://{}\r\n", percent_encode(path)).as_bytes());
    }
    if data.is_empty() {
        return Ok(None);
    }
    let source = conn.generate_id()?;
    conn.create_window(
        COPY_FROM_PARENT as u8,
        source,
        root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        COPY_FROM_PARENT,
        &CreateWindowAux::new()
            .event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY),
    )?
    .check()?;
    conn.set_selection_owner(source, selection, CURRENT_TIME)?
        .check()?;
    send(
        conn,
        target,
        enter,
        [source, XDND_PROTOCOL << 24, uri_atom, 0, 0],
    )?;
    let packed = ((i32::from(pointer.root_x).clamp(0, 65535) as u32) << 16)
        | i32::from(pointer.root_y).clamp(0, 65535) as u32;
    send(conn, target, position, [source, 0, packed, CURRENT_TIME, 0])?;
    conn.flush()?;
    Ok(Some(Source {
        window: source,
        target,
        selection,
        uri_atom,
        finished,
        status,
        drop,
        time: CURRENT_TIME,
        data,
    }))
}

fn xdnd_target(
    conn: &RustConnection,
    root: Window,
    window: Window,
    aware: Atom,
) -> Result<Option<Window>, Box<dyn std::error::Error>> {
    // The root query returns the window-manager frame. Descend through the
    // child windows first, then walk back up so reparented clients and their
    // toolkit child windows both resolve to the XDND-aware client.
    let mut window = window;
    for _ in 0..16 {
        if window == NONE || window == root {
            return Ok(None);
        }
        let child = conn.query_pointer(window)?.reply()?.child;
        if child == NONE || child == window {
            break;
        }
        window = child;
    }
    for _ in 0..16 {
        if window == NONE || window == root {
            return Ok(None);
        }
        let version = conn
            .get_property(false, window, aware, AtomEnum::ANY, 0, 1)?
            .reply()?;
        if version.value32().and_then(|mut v| v.next()).unwrap_or(0) >= XDND_PROTOCOL {
            return Ok(Some(window));
        }
        window = conn.query_tree(window)?.reply()?.parent;
    }
    Ok(None)
}

fn send(
    conn: &RustConnection,
    target: Window,
    ty: Atom,
    data: [u32; 5],
) -> Result<(), Box<dyn std::error::Error>> {
    conn.send_event(
        false,
        target,
        EventMask::NO_EVENT,
        ClientMessageEvent {
            response_type: CLIENT_MESSAGE_EVENT,
            format: 32,
            sequence: 0,
            window: target,
            type_: ty,
            data: ClientMessageData::from(data),
        },
    )?
    .check()?;
    Ok(())
}

pub(crate) fn event(
    conn: &RustConnection,
    source: &mut Option<Source>,
    event: &Event,
) -> Result<bool, Box<dyn std::error::Error>> {
    let Some(active) = source.as_ref() else {
        return Ok(false);
    };
    match event {
        Event::SelectionRequest(request) if request.selection == active.selection => {
            let property = if request.property == NONE {
                request.target
            } else {
                request.property
            };
            let delivered = request.target == active.uri_atom
                && conn
                    .change_property8(
                        PropMode::REPLACE,
                        request.requestor,
                        property,
                        active.uri_atom,
                        &active.data,
                    )?
                    .check()
                    .is_ok();
            conn.send_event(
                false,
                request.requestor,
                EventMask::NO_EVENT,
                SelectionNotifyEvent {
                    response_type: SELECTION_NOTIFY_EVENT,
                    sequence: 0,
                    time: request.time,
                    requestor: request.requestor,
                    selection: request.selection,
                    target: request.target,
                    property: if delivered { property } else { NONE },
                },
            )?
            .ignore_error();
            conn.flush()?;
            Ok(true)
        }
        Event::ClientMessage(message)
            if message.type_ == active.status && message.window == active.window =>
        {
            if message.data.as_data32()[1] & 1 != 0 {
                send(
                    conn,
                    active.target,
                    active.drop,
                    [active.window, 0, active.time, 0, 0],
                )?;
                conn.flush()?;
            } else {
                conn.destroy_window(active.window)?.ignore_error();
                *source = None;
            }
            Ok(true)
        }
        Event::ClientMessage(message)
            if message.type_ == active.finished && message.window == active.window =>
        {
            conn.destroy_window(active.window)?.ignore_error();
            conn.flush()?;
            *source = None;
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn percent_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    for &byte in bytes {
        if matches!(byte, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/')
        {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(char::from(b"0123456789ABCDEF"[(byte >> 4) as usize]));
            out.push(char::from(b"0123456789ABCDEF"[(byte & 15) as usize]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encodes_spaces() {
        assert_eq!(percent_encode(b"/tmp/a b"), "/tmp/a%20b");
    }
}
