use std::{
    os::unix::net::UnixDatagram,
    path::Path,
    sync::mpsc::{self, Receiver, Sender},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Instant,
};

use x11rb::{
    connection::{Connection, RequestConnection},
    protocol::{
        composite::{self, ConnectionExt as _, Redirect},
        shape::{self, ConnectionExt as _, SK, SO},
        xproto::{
            Atom, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ClipOrdering,
            ConnectionExt as _, EventMask, ImageFormat, MapState, Rectangle as XRect, Window,
        },
        Event,
    },
    rust_connection::RustConnection,
};

pub(super) fn retain_window(connection: &RustConnection, window: Window) -> Result<(), Error> {
    if connection
        .extension_information(composite::X11_EXTENSION_NAME)?
        .is_some()
    {
        connection.composite_query_version(0, 4)?.reply()?;
        // Keep obscured pixels ready for the next move, even for slow clients.
        connection
            .composite_redirect_window(window, Redirect::AUTOMATIC)?
            .check()?;
    }
    Ok(())
}

use crate::{
    geometry::Rectangle,
    shell::{argb_icon, App, Preview, Task, TaskId, TILE_SIZE},
    windows::window_regions,
    Error,
};

// A client that draws its own tabs or controls needs more room at the corners.
fn frame_radius(top: u32) -> i32 {
    if top >= 28 {
        12
    } else {
        8
    }
}

struct Atoms {
    clients: Atom,
    extents: Atom,
    kind: Atom,
    normal: Atom,
    dialog: Atom,
    state: Atom,
    fullscreen: Atom,
    allowed: Atom,
    buttons: [Atom; 4],
    max_h: Atom,
    max_v: Atom,
    moveresize: Atom,
    workarea: Atom,
    support: Atom,
    pid: Atom,
    active: Atom,
    title: Atom,
    icon: Atom,
    hidden: Atom,
    skip: Atom,
}

mod animation;
pub(super) mod placement;
mod titlebar;

struct Client {
    bar: Option<titlebar::Bar>,
    window: Window,
    frame: Window,
    applied: Option<(u16, u16, i32)>,
    placement: placement::Placement,
    opening: Option<Instant>,
    task: Task,
    skip: bool,
    fullscreen: bool,
}

impl Client {
    fn capture_preview(&mut self, c: &RustConnection) {
        if let Ok(preview) = self.preview(c) {
            self.task.preview = Some(Arc::new(preview));
        }
    }

    fn preview(&self, c: &RustConnection) -> Result<Preview, Error> {
        // The redirected frame includes decorations and remains valid when
        // another window covers it. Never read a rectangle from the root.
        let pixmap = c.generate_id()?;
        c.composite_name_window_pixmap(self.frame, pixmap)?
            .check()?;
        let result = (|| {
            let g = c.get_geometry(pixmap)?.reply()?;
            let len = usize::from(g.width) * usize::from(g.height);
            if !matches!(g.depth, 24 | 32) || len == 0 || len > 4096 * 2160 {
                return Err("unsupported preview geometry".into());
            }
            let image = c
                .get_image(
                    ImageFormat::Z_PIXMAP,
                    pixmap,
                    0,
                    0,
                    g.width,
                    g.height,
                    u32::MAX,
                )?
                .reply()?;
            let pixels = bytemuck::try_cast_slice::<u8, u32>(&image.data)
                .map_err(|_| "invalid X11 pixels")?;
            if pixels.len() != len {
                return Err("unsupported preview format".into());
            }
            Ok(Preview::new(
                (i32::from(g.width), i32::from(g.height)).into(),
                pixels,
            ))
        })();
        c.free_pixmap(pixmap)?;
        result
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ExternalFrame {
    pub client: Window,
    pub frame: Window,
    pub bounds: Rectangle,
    pub radius: i32,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Windows {
    pub tasks: Vec<Task>,
    pub fullscreen: bool,
    pub above_desktop: Vec<Rectangle>,
    pub desktop_frame: Option<Window>,
    pub external_frames: Vec<ExternalFrame>,
    pub moving_frame: Option<Window>,
}

pub(super) fn start(
    desktop: Window,
    reduced: Arc<AtomicBool>,
) -> Result<(Receiver<Windows>, UnixDatagram), Error> {
    let (commands, requests) = UnixDatagram::pair()?;
    commands.set_nonblocking(true)?;
    requests.set_nonblocking(true)?;
    let (updates, receiver) = mpsc::channel();
    thread::spawn(move || {
        if let Err(error) = monitor(desktop, updates, reduced, requests) {
            tracing::debug!(%error, "X11 window shaping stopped");
        }
    });
    Ok((receiver, commands))
}

fn monitor(
    desktop: Window,
    updates: Sender<Windows>,
    reduced: Arc<AtomicBool>,
    requests: UnixDatagram,
) -> Result<(), Error> {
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
        extents: atom(b"_NET_FRAME_EXTENTS")?,
        kind: atom(b"_NET_WM_WINDOW_TYPE")?,
        normal: atom(b"_NET_WM_WINDOW_TYPE_NORMAL")?,
        dialog: atom(b"_NET_WM_WINDOW_TYPE_DIALOG")?,
        state: atom(b"_NET_WM_STATE")?,
        fullscreen: atom(b"_NET_WM_STATE_FULLSCREEN")?,
        allowed: atom(b"_NET_WM_ALLOWED_ACTIONS")?,
        buttons: [
            atom(b"_NET_WM_ACTION_CLOSE")?,
            atom(b"_NET_WM_ACTION_MINIMIZE")?,
            atom(b"_NET_WM_ACTION_MAXIMIZE_HORZ")?,
            atom(b"_NET_WM_ACTION_MAXIMIZE_VERT")?,
        ],
        max_h: atom(b"_NET_WM_STATE_MAXIMIZED_HORZ")?,
        max_v: atom(b"_NET_WM_STATE_MAXIMIZED_VERT")?,
        moveresize: atom(b"_NET_WM_MOVERESIZE")?,
        workarea: atom(b"_NET_WORKAREA")?,
        support: atom(b"_NET_SUPPORTING_WM_CHECK")?,
        pid: atom(b"_NET_WM_PID")?,
        active: atom(b"_NET_ACTIVE_WINDOW")?,
        title: atom(b"_NET_WM_NAME")?,
        icon: atom(b"_NET_WM_ICON")?,
        hidden: atom(b"_NET_WM_STATE_HIDDEN")?,
        skip: atom(b"_NET_WM_STATE_SKIP_TASKBAR")?,
    };
    watch(
        &connection,
        root,
        EventMask::PROPERTY_CHANGE | EventMask::SUBSTRUCTURE_NOTIFY,
    )?;
    // Openbox and Senin start concurrently. Its grab window can appear
    // after the initial client scan or be replaced on a WM restart.
    let watch_manager = || {
        let id = property(&connection, root, atoms.support, AtomEnum::WINDOW)
            .ok()?
            .first()
            .copied()?;
        watch(&connection, id, EventMask::FOCUS_CHANGE).ok()?;
        // Existing installations may still start Openbox with four desktops.
        window_request(
            &connection,
            root,
            root,
            b"_NET_NUMBER_OF_DESKTOPS",
            [1, 0, 0, 0, 0],
        )
        .ok();
        Some(id)
    };
    let mut manager = watch_manager();
    let mut clients = Vec::new();
    sync_clients(&connection, &atoms, root, desktop, &mut clients, false);
    let mut animation = animation::Effects::new(&connection, screen);
    let mut previous = Windows::default();
    let active_window = || {
        property(&connection, root, atoms.active, AtomEnum::WINDOW)
            .ok()
            .and_then(|values| values.first().copied())
    };
    let mut active = active_window();
    'monitor: loop {
        let immediate = reduced.load(Ordering::Relaxed);
        animation.update(&connection, &clients, immediate)?;
        for client in &mut clients {
            let focused = active == Some(client.window);
            if client.task.active != focused {
                client.task.active = focused;
                let _ = titlebar::redraw(&connection, client);
            }
        }
        let mut current = Windows {
            tasks: clients
                .iter()
                .filter(|client| !client.skip)
                .map(|client| client.task.clone())
                .collect(),
            fullscreen: clients
                .iter()
                .any(|c| active == Some(c.window) && c.fullscreen),
            ..Windows::default()
        };
        overlapping_windows(&connection, root, desktop, &clients, &mut current);
        animation.track(&connection, &clients, active, &current, root, immediate);
        for cl in &mut clients {
            if Some(cl.window) == active && !current.above_desktop.is_empty() {
                cl.opening = None;
            }
        }
        if current != previous {
            previous = current.clone();
            if updates.send(current).is_err() {
                return Ok(());
            }
        }
        let event = loop {
            // Prepare the transition on the same connection that requests
            // minimization so Openbox cannot hide the frame first.
            let mut id = [0; 4];
            if let Ok(len) = requests.recv(&mut id) {
                // Empty datagrams request an Alt+Tab refresh. Keep the last
                // thumbnail for minimized clients whose pixmap is no longer mapped.
                if len == 0 {
                    for client in clients
                        .iter_mut()
                        .filter(|cl| !cl.skip && !cl.task.minimized)
                    {
                        client.capture_preview(&connection);
                    }
                    continue 'monitor;
                }
                // One byte addresses the focused X11 window. Four bytes
                // carry the explicit XID used for taskbar minimization.
                if len == 1 {
                    let focused = active_window();
                    if let Some(client) = clients.iter_mut().find(|cl| Some(cl.window) == focused) {
                        if let Err(error) = placement::shortcut_window(
                            &connection,
                            &atoms,
                            root,
                            client,
                            &mut animation,
                            id[0],
                        ) {
                            tracing::debug!(%error,"external placement failed");
                        }
                    }
                    continue 'monitor;
                }
                let window = u32::from_ne_bytes(id);
                if let Some(client) = clients.iter_mut().find(|cl| cl.window == window) {
                    client.capture_preview(&connection);
                }
                if !reduced.load(Ordering::Relaxed) {
                    animation.prepare_minimize(&connection, &clients, window);
                }
                if let Err(error) = minimize(&connection, root, window) {
                    tracing::debug!(%error, "could not minimize X11 window");
                }
            }
            match animation.next_event(&connection, &requests)? {
                Some(Event::ShapeNotify(e)) if e.shaped => {}
                Some(e) => break e,
                None => {}
            }
            animation.update(&connection, &clients, reduced.load(Ordering::Relaxed))?;
        };
        if let Event::UnmapNotify(unmap) = &event {
            animation.unmapped(&connection, unmap.window, reduced.load(Ordering::Relaxed));
        }
        if let Err(error) = titlebar::handle(&connection, &atoms, root, &mut clients, &event) {
            tracing::debug!(%error, "X11 window control failed");
        }
        if let Err(error) = placement::handle(
            &connection,
            &atoms,
            root,
            manager,
            &mut clients,
            &mut animation,
            &event,
        ) {
            tracing::debug!(%error,"external move failed");
        }
        match event {
            Event::PropertyNotify(event) if event.window == root && event.atom == atoms.support => {
                manager = watch_manager();
            }
            Event::PropertyNotify(event) if event.window == root && event.atom == atoms.clients => {
                sync_clients(
                    &connection,
                    &atoms,
                    root,
                    desktop,
                    &mut clients,
                    !reduced.load(Ordering::Relaxed),
                );
            }
            Event::ReparentNotify(event)
                if clients.iter().any(|client| client.window == event.window) =>
            {
                sync_clients(
                    &connection,
                    &atoms,
                    root,
                    desktop,
                    &mut clients,
                    !reduced.load(Ordering::Relaxed),
                );
            }
            Event::PropertyNotify(event) if event.window == root && event.atom == atoms.active => {
                active = active_window();
            }
            Event::PropertyNotify(event)
                if event.atom == atoms.title
                    || event.atom == Atom::from(AtomEnum::WM_NAME)
                    || event.atom == atoms.icon =>
            {
                if let Some(client) = clients
                    .iter_mut()
                    .find(|client| client.window == event.window)
                {
                    if event.atom == atoms.icon {
                        client.task.icon = window_icon(&connection, &atoms, event.window);
                    } else {
                        client.task.title = title(&connection, &atoms, event.window);
                    }
                    let _ = titlebar::redraw(&connection, client);
                }
            }
            Event::PropertyNotify(event) if event.atom == Atom::from(AtomEnum::WM_CLASS) => {
                if let Some(client) = clients
                    .iter_mut()
                    .find(|client| client.window == event.window)
                {
                    client.task.class = window_class(&connection, event.window);
                    let _ = titlebar::redraw(&connection, client);
                }
            }
            Event::PropertyNotify(event)
                if event.atom == atoms.state
                    || event.atom == atoms.allowed
                    || event.atom == atoms.extents
                    || event.atom == atoms.kind =>
            {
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
                    if client.applied.map(|(w, h, _)| (w, h)) != Some((event.width, event.height)) {
                        let _ = apply(&connection, &atoms, client);
                    }
                }
            }
            Event::ShapeNotify(event) if event.shape_kind == SK::BOUNDING => {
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
    result: &mut Windows,
) {
    result.desktop_frame = top_level(connection, root, desktop);
    let Some(desktop) = result.desktop_frame.filter(|_| !clients.is_empty()) else {
        return;
    };
    let Ok(request) = connection.query_tree(root) else {
        return;
    };
    let Ok(tree) = request.reply() else { return };
    let Some(index) = tree.children.iter().position(|w| *w == desktop) else {
        return;
    };
    for (i, frame) in tree.children.into_iter().enumerate() {
        let Some(client) = clients.iter().find(|c| c.frame == frame) else {
            continue;
        };
        let Some(bounds) = viewable_bounds(connection, frame) else {
            continue;
        };
        if client
            .placement
            .drag
            .is_some_and(|start| start.size == bounds.size)
        {
            result.moving_frame = Some(frame);
        }
        if i > index {
            result.above_desktop.push(bounds);
        }
        // Keep both sides in stacking order for hit testing and focus changes.
        result.external_frames.push(ExternalFrame {
            client: client.window,
            frame,
            bounds,
            radius: client.applied.map_or(0, |(_, _, radius)| radius),
        });
    }
}

fn viewable_bounds(connection: &RustConnection, window: Window) -> Option<Rectangle> {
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
    animate: bool,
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
        // Preserve the entire frame (including client-side decorations)
        // so moving a native surface reveals valid pixels immediately.
        if let Err(error) = retain_window(connection, frame) {
            tracing::debug!(%error, "could not retain X11 frame pixels");
        }
        clients.retain(|client| client.window != window);
        let mut client = Client {
            bar: None,
            window,
            frame,
            applied: None,
            placement: Default::default(),
            opening: animate.then(Instant::now),
            skip: false,
            fullscreen: false,
            task: Task {
                tabs: Default::default(),
                window: TaskId::X11(window),
                preview: None,
                class: window_class(connection, window),
                app: is_browser(connection, atoms, window).then_some(App::Browser),
                title: title(connection, atoms, window),
                icon: window_icon(connection, atoms, window),
                minimized: false,
                active: false,
            },
        };
        let _ = apply(connection, atoms, &mut client);
        clients.push(client);
    }
}

fn window_class(connection: &RustConnection, window: Window) -> Option<String> {
    let reply = connection
        .get_property(false, window, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256)
        .ok()?
        .reply()
        .ok()?;
    String::from_utf8_lossy(&reply.value)
        .split(char::from(0))
        .rfind(|name| !name.is_empty())
        .map(str::to_owned)
}

fn title(connection: &RustConnection, atoms: &Atoms, window: Window) -> String {
    for atom in [
        atoms.title,
        AtomEnum::WM_NAME.into(),
        AtomEnum::WM_CLASS.into(),
    ] {
        if let Some(reply) = connection
            .get_property(false, window, atom, AtomEnum::ANY, 0, 256)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        {
            let text = String::from_utf8_lossy(&reply.value);
            if let Some(name) = text
                .split(char::from(0))
                .map(str::trim)
                .find(|name| !name.is_empty())
            {
                return name.to_owned();
            }
        }
    }
    "Window".into()
}

fn window_icon(
    connection: &RustConnection,
    atoms: &Atoms,
    window: Window,
) -> Option<std::sync::Arc<[u8]>> {
    // Limit the property read to 2 MiB even if a client offers many icon sizes.
    let reply = connection
        .get_property(false, window, atoms.icon, AtomEnum::CARDINAL, 0, 524288)
        .ok()?
        .reply()
        .ok()?;
    let words: Vec<_> = reply.value32()?.collect();
    let mut rest = words.as_slice();
    let mut best = None;
    let mut distance = u32::MAX;
    while let [width, height, pixels @ ..] = rest {
        let Some(len) = width.checked_mul(*height) else {
            break;
        };
        let Some((image, next)) = pixels.split_at_checked(len as usize) else {
            break;
        };
        rest = next;
        let delta = width.max(height).abs_diff(TILE_SIZE as u32);
        if delta < distance && (1..=512).contains(width) && (1..=512).contains(height) {
            best = Some((*width, *height, image));
            distance = delta;
        }
    }
    let (width, height, image) = best?;
    let bytes: Vec<_> = image.iter().flat_map(|word| word.to_be_bytes()).collect();
    argb_icon(width as i32, height as i32, &bytes, TILE_SIZE).map(Into::into)
}

fn is_browser(connection: &RustConnection, atoms: &Atoms, window: Window) -> bool {
    let process = property(connection, window, atoms.pid, AtomEnum::CARDINAL)
        .ok()
        .and_then(|values| values.first().copied())
        .and_then(|pid| std::fs::read_link(format!("/proc/{pid}/exe")).ok())
        .is_some_and(|path| path == Path::new(crate::shell::BROWSER.process));
    if !process {
        return false;
    }
    // Chromium PWAs use the browser executable but advertise their own
    // StartupWMClass. Keep those windows attached to their desktop entry.
    window_class(connection, window).is_none_or(|class| {
        matches!(
            class.to_ascii_lowercase().as_str(),
            "brave-browser" | "brave-origin" | "firefox" | "firefox-esr"
        )
    })
}

pub(super) fn set_above(
    connection: &RustConnection,
    root: Window,
    window: Window,
    above: bool,
) -> Result<(), Error> {
    let atom = connection
        .intern_atom(false, b"_NET_WM_STATE_ABOVE")?
        .reply()?
        .atom;
    window_request(
        connection,
        root,
        window,
        b"_NET_WM_STATE",
        [u32::from(above), atom, 0, 1, 0],
    )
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

pub(super) fn minimize(
    connection: &RustConnection,
    root: Window,
    window: Window,
) -> Result<(), Error> {
    // ICCCM IconicState.
    window_request(
        connection,
        root,
        window,
        b"WM_CHANGE_STATE",
        [3, 0, 0, 0, 0],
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

pub(super) fn window_request(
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

pub(super) fn property(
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
    client.skip = state.contains(&atoms.skip);
    client.task.minimized = state.contains(&atoms.hidden);
    client.fullscreen = state.contains(&atoms.fullscreen);
    let expanded =
        client.fullscreen || (state.contains(&atoms.max_h) && state.contains(&atoms.max_v));
    if let Err(error) = titlebar::sync(connection, atoms, client, expanded) {
        tracing::debug!(%error, "could not style X11 frame");
    }
    if expanded {
        client.opening = None;
        if client.applied.take().is_some() {
            connection
                .shape_mask(SO::SET, SK::BOUNDING, client.frame, 0, 0, x11rb::NONE)?
                .check()?;
        }
        return Ok(());
    }
    let geometry = connection.get_geometry(client.frame)?.reply()?;
    let extents = property(connection, client.window, atoms.extents, AtomEnum::CARDINAL)?;
    let radius = frame_radius(extents.get(2).copied().unwrap_or_default());
    let size = (geometry.width, geometry.height, radius);
    if client.applied == Some(size) {
        return Ok(());
    }
    client.applied = Some(size);
    if let Err(error) = set_shape(
        connection,
        client.frame,
        Rectangle::from_size((i32::from(size.0), i32::from(size.1)).into()),
        radius,
    ) {
        client.applied = None;
        return Err(error);
    }
    Ok(())
}

fn set_shape(
    connection: &RustConnection,
    frame: Window,
    bounds: Rectangle,
    radius: i32,
) -> Result<(), Error> {
    let rectangles: Vec<_> = window_regions(bounds, radius)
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
            frame,
            0,
            0,
            &rectangles,
        )?
        .check()?;
    Ok(())
}
