use std::{
    path::Path,
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

use x11rb::{
    connection::{Connection, RequestConnection},
    protocol::{
        composite::{self, ConnectionExt as _, Redirect},
        shape::{self, ConnectionExt as _, SK, SO},
        xproto::{
            Atom, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ClipOrdering,
            ConnectionExt as _, EventMask, MapState, Rectangle as XRect, Window,
        },
        Event,
    },
    rust_connection::RustConnection,
};

pub(super) fn retain_desktop(connection: &RustConnection, window: Window) -> Result<(), Error> {
    if connection
        .extension_information(composite::X11_EXTENSION_NAME)?
        .is_some()
    {
        connection.composite_query_version(0, 4)?.reply()?;
        // Keep the latest desktop pixels available while an X11 window covers them.
        connection
            .composite_redirect_window(window, Redirect::AUTOMATIC)?
            .check()?;
    }
    Ok(())
}

use crate::{
    geometry::Rectangle,
    windows::{window_regions, CLIENT_RADIUS},
    Error,
};

struct Atoms {
    clients: Atom,
    kind: Atom,
    normal: Atom,
    dialog: Atom,
    state: Atom,
    fullscreen: Atom,
    max_h: Atom,
    max_v: Atom,
    pid: Atom,
}

struct Client {
    window: Window,
    frame: Window,
    applied: Option<(u16, u16)>,
    brave: bool,
}

#[derive(Default, PartialEq, Eq)]
pub(super) struct Windows {
    pub brave: Option<Window>,
    pub above_desktop: Vec<Rectangle>,
}

pub(super) fn start(desktop: Window) -> Receiver<Windows> {
    let (updates, receiver) = mpsc::channel();
    thread::spawn(move || {
        if let Err(error) = monitor(desktop, updates) {
            tracing::debug!(%error, "X11 window shaping stopped");
        }
    });
    receiver
}

fn monitor(desktop: Window, updates: Sender<Windows>) -> Result<(), Error> {
    let (connection, screen) = x11rb::connect(None)?;
    if connection
        .extension_information(shape::X11_EXTENSION_NAME)?
        .is_none()
    {
        return Ok(());
    }
    let root = connection.setup().roots[screen].root;
    let atom =
        |name| -> Result<Atom, Error> { Ok(connection.intern_atom(false, name)?.reply()?.atom) };
    let atoms = Atoms {
        clients: atom(b"_NET_CLIENT_LIST")?,
        kind: atom(b"_NET_WM_WINDOW_TYPE")?,
        normal: atom(b"_NET_WM_WINDOW_TYPE_NORMAL")?,
        dialog: atom(b"_NET_WM_WINDOW_TYPE_DIALOG")?,
        state: atom(b"_NET_WM_STATE")?,
        fullscreen: atom(b"_NET_WM_STATE_FULLSCREEN")?,
        max_h: atom(b"_NET_WM_STATE_MAXIMIZED_HORZ")?,
        max_v: atom(b"_NET_WM_STATE_MAXIMIZED_VERT")?,
        pid: atom(b"_NET_WM_PID")?,
    };
    watch(
        &connection,
        root,
        EventMask::PROPERTY_CHANGE | EventMask::SUBSTRUCTURE_NOTIFY,
    )?;
    let mut clients = Vec::new();
    sync_clients(&connection, &atoms, root, desktop, &mut clients);
    let mut previous = Windows::default();
    loop {
        let current = Windows {
            brave: clients
                .iter()
                .rev()
                .find(|client| client.brave)
                .map(|client| client.window),
            above_desktop: overlapping_windows(&connection, root, desktop, &clients),
        };
        if current != previous {
            previous = Windows {
                brave: current.brave,
                above_desktop: current.above_desktop.clone(),
            };
            if updates.send(current).is_err() {
                return Ok(());
            }
        }
        let event = connection.wait_for_event()?;
        match event {
            Event::PropertyNotify(event) if event.window == root && event.atom == atoms.clients => {
                sync_clients(&connection, &atoms, root, desktop, &mut clients);
            }
            Event::ReparentNotify(event)
                if clients.iter().any(|client| client.window == event.window) =>
            {
                sync_clients(&connection, &atoms, root, desktop, &mut clients);
            }
            Event::PropertyNotify(event) if event.atom == atoms.state => {
                if let Some(client) = clients
                    .iter_mut()
                    .find(|client| client.window == event.window)
                {
                    let _ = apply(&connection, &atoms, client);
                }
            }
            Event::ConfigureNotify(event) => {
                if let Some(client) = clients
                    .iter_mut()
                    .find(|client| client.frame == event.window)
                {
                    if client.applied != Some((event.width, event.height)) {
                        let _ = apply(&connection, &atoms, client);
                    }
                }
            }
            Event::ShapeNotify(event) if event.shape_kind == SK::BOUNDING && !event.shaped => {
                if let Some(client) = clients
                    .iter_mut()
                    .find(|client| client.frame == event.affected_window)
                {
                    if client.applied.take().is_some() {
                        let _ = apply(&connection, &atoms, client);
                    }
                }
            }
            _ => {}
        }
    }
}

fn overlapping_windows(
    connection: &RustConnection,
    root: Window,
    desktop: Window,
    clients: &[Client],
) -> Vec<Rectangle> {
    if clients.is_empty() {
        return Vec::new();
    }
    let Some(desktop) = top_level(connection, root, desktop) else {
        return Vec::new();
    };
    let Ok(request) = connection.query_tree(root) else {
        return Vec::new();
    };
    let Ok(tree) = request.reply() else {
        return Vec::new();
    };
    tree.children
        .into_iter()
        .skip_while(|window| *window != desktop)
        .skip(1)
        .filter(|window| clients.iter().any(|client| client.frame == *window))
        .filter_map(|window| {
            let attributes = connection
                .get_window_attributes(window)
                .ok()?
                .reply()
                .ok()?;
            if attributes.map_state != MapState::VIEWABLE {
                return None;
            }
            let geometry = connection.get_geometry(window).ok()?.reply().ok()?;
            Some(Rectangle::new(
                (i32::from(geometry.x), i32::from(geometry.y)).into(),
                (i32::from(geometry.width), i32::from(geometry.height)).into(),
            ))
        })
        .collect()
}

fn watch(connection: &RustConnection, window: Window, mask: EventMask) -> Result<(), Error> {
    connection
        .change_window_attributes(window, &ChangeWindowAttributesAux::new().event_mask(mask))?
        .check()?;
    Ok(())
}

fn sync_clients(
    connection: &RustConnection,
    atoms: &Atoms,
    root: Window,
    desktop: Window,
    clients: &mut Vec<Client>,
) {
    let Ok(list) = property(connection, root, atoms.clients, AtomEnum::WINDOW) else {
        return;
    };
    clients.retain(|client| list.contains(&client.window));
    for window in list.into_iter().filter(|window| *window != desktop) {
        let Ok(types) = property(connection, window, atoms.kind, AtomEnum::ATOM) else {
            continue;
        };
        if !types.is_empty() && !types.contains(&atoms.normal) && !types.contains(&atoms.dialog) {
            continue;
        }
        let Some(frame) = top_level(connection, root, window) else {
            continue;
        };
        if clients
            .iter()
            .any(|client| client.window == window && client.frame == frame)
        {
            continue;
        }
        let watched = watch(
            connection,
            window,
            EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY,
        );
        if watched.is_err()
            || (frame != window && watch(connection, frame, EventMask::STRUCTURE_NOTIFY).is_err())
        {
            continue;
        }
        if let Ok(request) = connection.shape_select_input(frame, true) {
            let _ = request.check();
        }
        clients.retain(|client| client.window != window);
        let mut client = Client {
            window,
            frame,
            applied: None,
            brave: is_brave(connection, atoms, window),
        };
        let _ = apply(connection, atoms, &mut client);
        clients.push(client);
    }
}

fn is_brave(connection: &RustConnection, atoms: &Atoms, window: Window) -> bool {
    property(connection, window, atoms.pid, AtomEnum::CARDINAL)
        .ok()
        .and_then(|values| values.first().copied())
        .and_then(|pid| std::fs::read_link(format!("/proc/{pid}/exe")).ok())
        .is_some_and(|path| path == Path::new("/opt/brave.com/brave-origin/brave"))
}

pub(super) fn focus(
    connection: &RustConnection,
    root: Window,
    window: Window,
) -> Result<(), Error> {
    window_request(
        connection,
        root,
        window,
        b"_NET_ACTIVE_WINDOW",
        [2, 0, 0, 0, 0],
    )
}

pub(super) fn close(
    connection: &RustConnection,
    root: Window,
    window: Window,
) -> Result<(), Error> {
    window_request(
        connection,
        root,
        window,
        b"_NET_CLOSE_WINDOW",
        [0, 2, 0, 0, 0],
    )
}

fn window_request(
    connection: &RustConnection,
    root: Window,
    window: Window,
    message: &[u8],
    arguments: [u32; 5],
) -> Result<(), Error> {
    let atom = connection.intern_atom(false, message)?.reply()?.atom;
    let event = ClientMessageEvent::new(32, window, atom, arguments);
    connection
        .send_event(
            false,
            root,
            EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT,
            event,
        )?
        .check()?;
    Ok(())
}

fn top_level(connection: &RustConnection, root: Window, mut child: Window) -> Option<Window> {
    for _ in 0..8 {
        let parent = connection.query_tree(child).ok()?.reply().ok()?.parent;
        if parent == root {
            return Some(child);
        }
        child = parent;
    }
    None
}

fn property(
    connection: &RustConnection,
    window: Window,
    atom: Atom,
    kind: AtomEnum,
) -> Result<Vec<u32>, Error> {
    let reply = connection
        .get_property(false, window, atom, kind, 0, 256)?
        .reply()?;
    Ok(reply.value32().into_iter().flatten().collect())
}

fn apply(connection: &RustConnection, atoms: &Atoms, client: &mut Client) -> Result<(), Error> {
    let state = property(connection, client.window, atoms.state, AtomEnum::ATOM)?;
    let expanded = state.contains(&atoms.fullscreen)
        || (state.contains(&atoms.max_h) && state.contains(&atoms.max_v));
    if expanded {
        if client.applied.take().is_some() {
            connection
                .shape_mask(SO::SET, SK::BOUNDING, client.frame, 0, 0, x11rb::NONE)?
                .check()?;
        }
        return Ok(());
    }
    let geometry = connection.get_geometry(client.frame)?.reply()?;
    let size = (geometry.width, geometry.height);
    if client.applied == Some(size) {
        return Ok(());
    }
    let bounds = Rectangle::from_size((i32::from(size.0), i32::from(size.1)).into());
    let rectangles: Vec<_> = window_regions(bounds, CLIENT_RADIUS)
        .into_iter()
        .map(|rect| XRect {
            x: rect.loc.x as i16,
            y: rect.loc.y as i16,
            width: rect.size.w as u16,
            height: rect.size.h as u16,
        })
        .collect();
    connection
        .shape_rectangles(
            SO::SET,
            SK::BOUNDING,
            ClipOrdering::UNSORTED,
            client.frame,
            0,
            0,
            &rectangles,
        )?
        .check()?;
    client.applied = Some(size);
    Ok(())
}
