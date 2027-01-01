use super::*;

// Exercise the real protocol, including the distinction between an
// acknowledged decoration change and the commit which applies it.
#[test]
fn presentation_modes_and_title_bar_follow_the_client_commit() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("wayland");
    let listener =
        smithay::reexports::wayland_server::ListeningSocket::bind_absolute(socket.clone()).unwrap();
    let output = Headless::new(None, None).unwrap();
    let mut server = Server::bind("test".into(), listener, output.size(), 60).unwrap();
    let native_path = dir.path().join("native");
    let native = UnixListener::bind(&native_path).unwrap();
    native.set_nonblocking(true).unwrap();
    let mut desktop = Desktop::new(native_path, None, output.size()).unwrap();
    let (steps, received) = std::sync::mpsc::channel();
    let (resume, next) = std::sync::mpsc::channel();
    let client = thread::spawn(move || {
        let conn = Connection::from_socket(UnixStream::connect(socket).unwrap()).unwrap();
        let (globals, mut queue) = registry_queue_init::<Client>(&conn).unwrap();
        let q = &queue.handle();
        let compositor: wl_compositor::WlCompositor = globals.bind(q, 1..=4, ()).unwrap();
        let base: xdg_wm_base::XdgWmBase = globals.bind(q, 1..=2, ()).unwrap();
        let shm: wl_shm::WlShm = globals.bind(q, 1..=1, ()).unwrap();
        let manager: DecorationManager = globals.bind(q, 1..=1, ()).unwrap();
        let root = compositor.create_surface(q, ());
        let shell = base.get_xdg_surface(&root, q, ());
        let top = shell.get_toplevel(q, ());
        let decoration = manager.get_toplevel_decoration(&top, q, ());
        let mut state = Client::default();
        let file = tempfile::tempfile().unwrap();
        file.set_len(1280 * 720 * 4).unwrap();
        let pool = shm.create_pool(file.as_fd(), 1280 * 720 * 4, q, ());
        let checkpoint = |expected| {
            steps.send(expected).unwrap();
            next.recv_timeout(Duration::from_secs(5)).unwrap();
        };
        let draw = |client: &mut Client, queue: &mut wayland_client::EventQueue<Client>| {
            let (w, h) = client.requested;
            let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Xrgb8888, q, ());
            root.attach(Some(&buffer), 0, 0);
            root.damage(0, 0, w, h);
            root.frame(q, ());
            root.commit();
            let previous = client.frames;
            while client.frames == previous {
                queue.blocking_dispatch(client).unwrap();
            }
            buffer.destroy();
        };
        root.commit();
        while !state.configured {
            queue.blocking_dispatch(&mut state).unwrap();
        }
        assert_eq!(state.decoration, Some(DecorationMode::ServerSide));
        assert_eq!(state.requested, (898, 575));
        draw(&mut state, &mut queue);
        checkpoint(true);

        // A maximize inside fullscreen changes the mode used on restore.
        for (request, expected) in [
            (0, (1280, 720)),
            (1, (1280, 720)),
            (2, (1278, 675)),
            (3, (898, 575)),
        ] {
            queue.roundtrip(&mut state).unwrap();
            state.configured = false;
            match request {
                0 => top.set_fullscreen(None),
                1 => top.set_maximized(),
                2 => top.unset_fullscreen(),
                _ => top.unset_maximized(),
            }
            while !state.configured {
                queue.blocking_dispatch(&mut state).unwrap();
            }
            assert_eq!(state.requested, expected);
            draw(&mut state, &mut queue);
        }
        decoration.set_mode(DecorationMode::ClientSide);
        while state.decoration != Some(DecorationMode::ClientSide) {
            queue.blocking_dispatch(&mut state).unwrap();
        }
        queue.roundtrip(&mut state).unwrap();
        checkpoint(true);
        draw(&mut state, &mut queue);
        checkpoint(false);

        decoration.unset_mode();
        while state.decoration != Some(DecorationMode::ServerSide) {
            queue.blocking_dispatch(&mut state).unwrap();
        }
        draw(&mut state, &mut queue);
        checkpoint(true);
        // An app can set its ID after requesting a server decoration.
        // Wait for the client to commit its own toolbar before removing ours.
        top.set_app_id("com.discordapp.Discord".into());
        while state.decoration != Some(DecorationMode::ClientSide) {
            queue.blocking_dispatch(&mut state).unwrap();
        }
        checkpoint(true);
        draw(&mut state, &mut queue);
        checkpoint(false);

        // Spotify requests server decorations even when its navigation bar
        // is visible. Its Linux client does not supply the window buttons.
        top.set_app_id("com.spotify.Client".into());
        while state.decoration != Some(DecorationMode::ServerSide) {
            queue.blocking_dispatch(&mut state).unwrap();
        }
        draw(&mut state, &mut queue);
        checkpoint(true);
        decoration.destroy();
        draw(&mut state, &mut queue);
        checkpoint(false);
    });
    let started = Instant::now();
    let mut checks = 0;
    while !client.is_finished() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "timeout after {checks} mode checks"
        );
        server.dispatch(&mut desktop, true).unwrap();
        desktop.poll(&native).unwrap();
        if let Ok(expected) = received.try_recv() {
            assert_eq!(server.protocol.views[0].server_decorated(), expected);
            checks += 1;
            resume.send(()).unwrap();
        }
        let paint = desktop.needs_frame();
        if paint {
            server.begin_frame().unwrap();
        }
        server.flush(paint).unwrap();
        thread::sleep(Duration::from_millis(1));
    }
    client.join().unwrap();
    assert_eq!(checks, 8);
}
