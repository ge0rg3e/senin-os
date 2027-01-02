mod decorations;
mod relative;
use super::Server;
use crate::{
    backend::{Backend, Headless},
    render::Canvas,
    state::Desktop,
};
use std::{
    io::Write,
    os::{
        fd::AsFd,
        unix::net::{UnixListener, UnixStream},
    },
    thread,
    time::{Duration, Instant},
};
use wayland_client::{
    delegate_noop,
    globals::{registry_queue_init, GlobalListContents},
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_pointer, wl_region, wl_registry, wl_seat, wl_shm,
        wl_shm_pool, wl_subcompositor, wl_subsurface, wl_surface,
    },
    Connection, Dispatch, QueueHandle,
};
use wayland_protocols::wp::presentation_time::client::{wp_presentation, wp_presentation_feedback};
use wayland_protocols::xdg::{
    decoration::zv1::client::{
        zxdg_decoration_manager_v1::ZxdgDecorationManagerV1 as DecorationManager,
        zxdg_toplevel_decoration_v1::{
            self as decoration, Mode as DecorationMode, ZxdgToplevelDecorationV1 as Decoration,
        },
    },
    shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base},
};

#[derive(Default)]
struct Client {
    close_requests: usize,
    relative: relative::Events,
    activation: Option<String>,
    decoration: Option<DecorationMode>,
    configured: bool,
    requested: (i32, i32),
    awaiting: Option<xdg_surface::XdgSurface>,
    frames: usize,
    discarded: usize,
    presented: usize,
    releases: usize,
    wheel: [Vec<wl_pointer::Event>; 2],
}
delegate_noop!(Client: ignore DecorationManager);
impl Dispatch<Decoration, ()> for Client {
    fn event(
        s: &mut Self,
        _: &Decoration,
        event: decoration::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let decoration::Event::Configure { mode } = event {
            s.decoration = Some(mode.into_result().unwrap());
        }
    }
}

delegate_noop!(Client: ignore wl_seat::WlSeat);
impl Dispatch<wl_pointer::WlPointer, usize> for Client {
    fn event(
        s: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        s.wheel[*index].push(event);
    }
}

fn check_wheel_events(client: &Client) {
    use wayland_client::WEnum;
    use wl_pointer::Event::*;
    for (index, events) in client.wheel.iter().enumerate() {
        let buttons: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                Button {
                    button,
                    state: WEnum::Value(state),
                    ..
                } => Some((*button, *state)),
                _ => None,
            })
            .collect();
        use wl_pointer::ButtonState::{Pressed, Released};
        assert_eq!(
            buttons,
            [
                (0x113, Pressed),
                (0x113, Released),
                (0x114, Pressed),
                (0x114, Released)
            ]
        );
        let frames: Vec<_> = events
            .split(|e| matches!(e, Frame))
            .filter(|f| f.iter().any(|e| matches!(e, Axis { .. } | AxisStop { .. })))
            .collect();
        assert_eq!(frames.len(), 8, "{events:?}");
        use wl_pointer::Axis::{HorizontalScroll as H, VerticalScroll as V};
        use wl_pointer::AxisSource::{Continuous, Finger, Wheel};
        let horizontal = frames[3];
        assert!(horizontal.iter().any(|e| matches!(
            e,
            AxisSource {
                axis_source: WEnum::Value(Wheel)
            }
        )));
        assert!(horizontal.iter().any(|e| matches!(
            e,
            Axis {
                axis: WEnum::Value(H),
                value: -15.,
                ..
            }
        )));
        assert!(horizontal.iter().any(|e| match index {
            0 => matches!(
                e,
                AxisDiscrete {
                    axis: WEnum::Value(H),
                    discrete: -1
                }
            ),
            _ => matches!(
                e,
                AxisValue120 {
                    axis: WEnum::Value(H),
                    value120: -120
                }
            ),
        }));
        for (frame, (source, expected)) in frames[4..].iter().zip([
            (Finger, vec![(H, Some(0.5)), (V, Some(-1.25))]),
            (Finger, vec![(H, None), (V, Some(-0.25))]),
            (Finger, vec![(V, None)]),
            (Continuous, vec![(H, Some(-2.75))]),
        ]) {
            assert!(frame
                .iter()
                .any(|e| matches!(e, AxisSource {axis_source: WEnum::Value(s)} if *s == source)));
            assert!(!frame
                .iter()
                .any(|e| matches!(e, AxisDiscrete { .. } | AxisValue120 { .. })));
            let received: Vec<_> = frame
                .iter()
                .filter_map(|e| match e {
                    Axis {
                        axis: WEnum::Value(axis),
                        value,
                        ..
                    } => Some((*axis, Some(*value))),
                    AxisStop {
                        axis: WEnum::Value(axis),
                        ..
                    } => Some((*axis, None)),
                    _ => None,
                })
                .collect();
            assert_eq!(received.len(), expected.len());
            assert!(
                expected.iter().all(|v| received.contains(v)),
                "{received:?}"
            );
        }
        for (frame, units) in frames.iter().zip([30, 90, -120]) {
            assert!(frame.iter().any(|e| matches!(
                e,
                AxisSource {
                    axis_source: WEnum::Value(wl_pointer::AxisSource::Wheel)
                }
            )));
            assert!(frame
                .iter()
                .any(|e| matches!(e, Axis {value, ..} if *value == f64::from(units)/8.)));
            if index == 0 {
                let step = frame.iter().find_map(|e| match e {
                    AxisDiscrete { discrete, .. } => Some(*discrete),
                    _ => None,
                });
                assert_eq!(
                    step,
                    match units {
                        30 => None,
                        90 => Some(1),
                        _ => Some(-1),
                    }
                );
            } else {
                assert!(frame
                    .iter()
                    .any(|e| matches!(e, AxisValue120 {value120,..} if *value120 == units)));
            }
        }
    }
}

delegate_noop!(Client: ignore wl_compositor::WlCompositor);
delegate_noop!(Client: ignore wl_region::WlRegion);
delegate_noop!(Client: ignore wl_surface::WlSurface);
delegate_noop!(Client: ignore wl_subcompositor::WlSubcompositor);
delegate_noop!(Client: ignore wl_subsurface::WlSubsurface);
delegate_noop!(Client: ignore wl_shm::WlShm);
delegate_noop!(Client: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Client: ignore xdg_wm_base::XdgWmBase);
impl Dispatch<xdg_toplevel::XdgToplevel, ()> for Client {
    fn event(
        s: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_toplevel::Event::Configure { width, height, .. } = event {
            s.requested = (width, height);
        } else if let xdg_toplevel::Event::Close = event {
            s.close_requests += 1;
        }
    }
}
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Client {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<xdg_surface::XdgSurface, ()> for Client {
    fn event(
        s: &mut Self,
        x: &xdg_surface::XdgSurface,
        e: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = e {
            x.ack_configure(serial);
            if s.awaiting.as_ref() == Some(x) {
                s.awaiting = None;
            }
            s.configured = true;
        }
    }
}
impl Dispatch<wl_buffer::WlBuffer, ()> for Client {
    fn event(
        s: &mut Self,
        _: &wl_buffer::WlBuffer,
        _: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        s.releases += 1;
    }
}
impl Dispatch<wp_presentation::WpPresentation, ()> for Client {
    fn event(
        _: &mut Self,
        _: &wp_presentation::WpPresentation,
        e: wp_presentation::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_presentation::Event::ClockId { clk_id } = e {
            assert_eq!(clk_id, libc::CLOCK_MONOTONIC as u32);
        }
    }
}

impl Dispatch<wp_presentation_feedback::WpPresentationFeedback, bool> for Client {
    fn event(
        s: &mut Self,
        _: &wp_presentation_feedback::WpPresentationFeedback,
        e: wp_presentation_feedback::Event,
        superseded: &bool,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wp_presentation_feedback::Event;
        match e {
            Event::Discarded => {
                assert!(*superseded);
                s.discarded += 1;
            }
            Event::Presented {
                tv_nsec, refresh, ..
            } => {
                assert!(!superseded);
                assert!(tv_nsec < 1_000_000_000);
                assert_eq!(refresh, 16_666_667);
                s.presented += 1;
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for Client {
    fn event(
        s: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        s.frames += 1;
    }
}

#[test]
fn mixed_scene_without_x11() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("wayland");
    let listener =
        smithay::reexports::wayland_server::ListeningSocket::bind_absolute(socket.clone()).unwrap();
    let mut output = Headless::new(None, None).unwrap();
    let mut server = Server::bind("test".into(), listener, output.size(), 60).unwrap();
    let path = dir.path().join("native");
    let native = UnixListener::bind(&path).unwrap();
    native.set_nonblocking(true).unwrap();
    let mut desktop = Desktop::new(path.clone(), None, output.size()).unwrap();
    let mut scene = Canvas::new(Default::default());
    let (submitted, next_buffer) = std::sync::mpsc::channel();
    let (painted, wait_for_native) = std::sync::mpsc::channel();
    let client = thread::spawn(move || {
        let mut stream = UnixStream::connect(path).unwrap();
        senin_display::hello(&mut stream).unwrap();
        let senin_display::Event::Configure(c) =
            senin_display::Event::read_from(&mut stream).unwrap()
        else {
            panic!()
        };
        senin_display::present(
            &mut stream,
            c,
            &[0x11, 0x22, 0x33, 255].repeat((c.width * c.height) as usize),
        )
        .unwrap();
        let conn = Connection::from_socket(UnixStream::connect(socket).unwrap()).unwrap();
        let (globals, mut queue) = registry_queue_init::<Client>(&conn).unwrap();
        let q = &queue.handle();
        let compositor: wl_compositor::WlCompositor = globals.bind(q, 1..=4, ()).unwrap();
        let base: xdg_wm_base::XdgWmBase = globals.bind(q, 1..=2, ()).unwrap();
        let shm: wl_shm::WlShm = globals.bind(q, 1..=1, ()).unwrap();
        let presentation: wp_presentation::WpPresentation = globals.bind(q, 1..=2, ()).unwrap();
        let old: wl_seat::WlSeat = globals.bind(q, 7..=7, ()).unwrap();
        let new: wl_seat::WlSeat = globals.bind(q, 9..=9, ()).unwrap();
        let _old_pointer = old.get_pointer(q, 0usize);
        let new_pointer = new.get_pointer(q, 1usize);
        let surface = compositor.create_surface(q, ());
        let shell = base.get_xdg_surface(&surface, q, ());
        let top = shell.get_toplevel(q, ());
        top.set_title("Wayland fixture".into());
        let mut file = tempfile::tempfile().unwrap();
        // Nonzero pool offset and row padding must never reach the scene.
        file.write_all(&[0; 4]).unwrap();
        for _ in 0..128 {
            file.write_all(&[0x66, 0x55, 0x44, 0xff].repeat(128))
                .unwrap();
            file.write_all(&[0; 4]).unwrap();
        }
        let pool = shm.create_pool(file.as_fd(), 4 + 516 * 128, q, ());
        let buffer = pool.create_buffer(4, 128, 128, 516, wl_shm::Format::Xrgb8888, q, ());
        let older = pool.create_buffer(4, 128, 128, 516, wl_shm::Format::Argb8888, q, ());
        let mut state = Client::default();
        let mut enter = None;
        for i in 1..=2 {
            top.set_min_size(470, 0);
            top.set_max_size(940, 0);
            surface.commit();
            while !state.configured {
                queue.blocking_dispatch(&mut state).unwrap();
            }
            shell.set_window_geometry(4, 4, 120, 120);
            presentation.feedback(&surface, q, true);
            surface.attach(Some(&older), 0, 0);
            surface.commit();
            queue.roundtrip(&mut state).unwrap();
            presentation.feedback(&surface, q, false);
            surface.attach(Some(&buffer), 0, 0);
            surface.damage(0, 0, 128, 128);
            surface.frame(q, ());
            surface.commit();
            while state.frames < i * 2 - 1 {
                queue.blocking_dispatch(&mut state).unwrap();
            }
            // The server waits for our next commit before painting this frame.
            assert_eq!((state.discarded, state.presented), (i, i - 1));
            check_wheel_events(&state);
            enter = state.wheel[1]
                .iter()
                .rev()
                .find_map(|event| match event {
                    wl_pointer::Event::Enter { serial, .. } => Some(*serial),
                    _ => None,
                })
                .or(enter);
            let serial = enter.expect("pointer enter");
            state.wheel = Default::default();
            assert_eq!(state.releases, i * 4 - 2);
            // Exercise both commit orders used by pointer clients.
            let cursor = compositor.create_surface(q, ());
            let icon = pool.create_buffer(4, 32, 32, 516, wl_shm::Format::Argb8888, q, ());
            if i == 1 {
                new_pointer.set_cursor(serial, Some(&cursor), 2, 3);
            }
            cursor.set_buffer_scale(2);
            cursor.attach(Some(&icon), 0, 0);
            cursor.commit();
            if i == 2 {
                new_pointer.set_cursor(serial, Some(&cursor), 2, 3);
            }
            // Only these six pixels changed. The stride includes padding.
            use std::os::unix::fs::FileExt;
            let patch = if i == 1 { 0x778899_u32 } else { 0x8899aa };
            for y in 9..11 {
                file.write_all_at(
                    &(patch | 0xff000000).to_le_bytes().repeat(3),
                    4 + y * 516 + 4 * 7,
                )
                .unwrap();
            }
            surface.attach(Some(&buffer), 0, 0);
            surface.damage_buffer(7, 9, 3, 2);
            surface.frame(q, ());
            surface.commit();
            conn.flush().unwrap();
            submitted.send(patch).unwrap();
            while state.frames < i * 2 {
                queue.blocking_dispatch(&mut state).unwrap();
            }
            assert_eq!(state.presented, i);
            assert_eq!(state.releases, i * 4);
            if i == 1 {
                surface.attach(None, 0, 0);
                surface.commit();
                queue.roundtrip(&mut state).unwrap();
                state.configured = false;
            }
        }
        // Leave the Wayland window mapped without reading any more
        // events while the native client submits another frame.
        let mut present = |color: [u8; 4]| {
            senin_display::present(&mut stream, c, &color.repeat((c.width * c.height) as usize))
                .unwrap();
            wait_for_native
                .recv_timeout(Duration::from_secs(3))
                .unwrap();
        };
        present([0x19, 0x7b, 0xde, 255]);
        // A protocol error must disconnect only the offending client.
        surface.set_buffer_scale(0);
        let error = queue.roundtrip(&mut state).unwrap_err();
        assert!(
            matches!(error,
                wayland_client::DispatchError::Backend(wayland_client::backend::WaylandError::Protocol(ref e))
                if e.object_interface == "wl_surface" && e.code == wl_surface::Error::InvalidScale as u32
            ),
            "{error:?}"
        );
        present([0x32, 0xc8, 0x51, 255]);
    });
    let start = Instant::now();
    let mut mixed = false;
    let mut copied = 0;
    let mut expecting_patch = false;
    let mut next_color = 0;
    let mut frames = 0;
    while frames < 4 {
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "timeout after {} commits",
            desktop.traffic.wayland_commits
        );
        // Hold the fake refresh until both commits have arrived, even when
        // the client roundtrips between them.
        let sample = server
            .protocol
            .views
            .iter()
            .any(|view| !view.state.borrow().callbacks.is_empty());
        server.dispatch(&mut desktop, sample).unwrap();
        desktop.poll(&native).unwrap();
        let paint = sample && desktop.needs_frame();
        if paint && !expecting_patch {
            // The client is blocked waiting on its callback. Drag the right
            // border twice before it can possibly acknowledge another size.
            let id = desktop.focused_client().unwrap();
            let extent = |desktop: &Desktop| {
                desktop
                    .native_regions(id)
                    .into_iter()
                    .reduce(crate::geometry::Rectangle::union)
                    .unwrap()
            };
            let original = extent(&desktop);
            let x = original.loc.x + original.size.w - 2;
            let y = original.loc.y + original.size.h / 2;
            desktop.motion((x, y).into());
            desktop.button(true);
            for delta in [-40, -80, 600, -700, -80] {
                desktop.motion((x + delta, y).into());
                assert_eq!(
                    extent(&desktop).size.w,
                    (original.size.w + delta).clamp(470, 940)
                );
            }
            desktop.button(false);
            desktop.motion(original.loc + (100, 100).into());
            for forward in [false, true] {
                desktop.navigation_button(forward, true);
                desktop.motion((0, 0).into());
                desktop.navigation_button(forward, false);
                desktop.motion(original.loc + (100, 100).into());
            }
            use crate::state::Scroll;
            desktop.scroll_input(
                0,
                Scroll::Wheel {
                    horizontal: 0,
                    vertical: 30,
                },
            );
            desktop.scroll_input(
                -1,
                Scroll::Wheel {
                    horizontal: 0,
                    vertical: 90,
                },
            );
            desktop.scroll(1);
            desktop.scroll_input(
                0,
                Scroll::Wheel {
                    horizontal: -120,
                    vertical: 0,
                },
            );
            desktop.scroll_input(
                0,
                Scroll::Finger {
                    horizontal: Some(0.5),
                    vertical: Some(-1.25),
                },
            );
            desktop.scroll_input(
                0,
                Scroll::Finger {
                    horizontal: Some(0.),
                    vertical: Some(-0.25),
                },
            );
            desktop.scroll_input(
                0,
                Scroll::Finger {
                    horizontal: None,
                    vertical: Some(0.),
                },
            );
            desktop.scroll_input(
                0,
                Scroll::Continuous {
                    horizontal: Some(-2.75),
                    vertical: None,
                },
            );
            server.flush_input().unwrap();
            assert!(server.protocol.events.borrow().is_empty());
            server.begin_frame().unwrap();
            // The client must be able to submit its next frame even if paint
            // stalls. Its rewritten SHM must not leak into this sampled frame.
            next_color = next_buffer.recv_timeout(Duration::from_secs(3)).unwrap();
            output.paint(&mut desktop, &mut scene, None).unwrap();
            assert!(!scene.pixels.contains(&next_color));
            // Free corners are clipped. At screen edges the client keeps
            // every pixel, including the first row of its own title bar.
            let bounds = extent(&desktop);
            let shape = desktop.native_regions(id);
            assert!(shape.len() > 1);
            for x in [bounds.loc.x, bounds.loc.x + bounds.size.w - 1] {
                for y in [bounds.loc.y, bounds.loc.y + bounds.size.h - 1] {
                    let inside = shape.iter().any(|r| r.contains((x, y)));
                    assert_eq!(
                        scene.pixels[(y * scene.size.w + x) as usize] == 0x445566,
                        inside
                    );
                }
            }
            let top = bounds.loc.y * scene.size.w + bounds.loc.x + bounds.size.w / 2;
            assert_eq!(scene.pixels[top as usize], 0x445566);
            mixed |= scene.pixels.contains(&0x112233) && scene.pixels.contains(&0x445566);
        } else if paint {
            let (image, hotspot) = desktop.cursor_bitmap.as_ref().unwrap();
            assert_eq!(image.size, (16, 16).into());
            assert_eq!(*hotspot, (2, 3).into());
            assert_eq!(&image.bgra[..4], &[0x66, 0x55, 0x44, 0xff]);
            server.begin_frame().unwrap();
            output.paint(&mut desktop, &mut scene, None).unwrap();
            assert!(scene.pixels.contains(&next_color));
        }
        let bytes = server.collect_bytes();
        if paint {
            assert_eq!(
                bytes,
                if expecting_patch {
                    6 * 4
                } else {
                    128 * 128 * 4
                }
            );
            expecting_patch = !expecting_patch;
            frames += 1;
        }
        server.finish_presentation(&mut output);
        copied += bytes;
        server.flush(paint).unwrap();
        thread::sleep(Duration::from_millis(1));
    }
    for (expected, mapped) in [(0x197bde, true), (0x32c851, false)] {
        let start = Instant::now();
        loop {
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "native frame {expected:x}"
            );
            server.dispatch(&mut desktop, true).unwrap();
            desktop.poll(&native).unwrap();
            let paint = desktop.needs_frame();
            if paint {
                server.begin_frame().unwrap();
                output.paint(&mut desktop, &mut scene, None).unwrap();
            }
            server.flush(paint).unwrap();
            if paint && scene.pixels.contains(&expected) {
                assert_eq!(server.protocol.views.len(), usize::from(mapped));
                assert_eq!(scene.pixels.contains(&next_color), mapped);
                painted.send(()).unwrap();
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }
    }
    client.join().unwrap();
    assert_eq!(desktop.traffic.superseded, 2);
    assert_eq!(copied, 2 * (128 * 128 + 6) * 4);
    assert!(desktop.traffic.native_bytes > 0);
    assert!(mixed, "both protocols must contribute pixels to one frame");
}

#[cfg(feature = "gbm-backend")]
mod gpu {
    use super::*;
    use crate::{geometry::Rectangle, gpu::GbmOutput, render::Scene};
    use wayland_protocols::wp::linux_dmabuf::zv1::client::{
        zwp_linux_buffer_params_v1 as params, zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
    };

    delegate_noop!(Client: ignore ZwpLinuxDmabufV1);
    delegate_noop!(Client: ignore params::ZwpLinuxBufferParamsV1);

    #[test]
    #[ignore = "requires a hardware DRM render node with DMA-BUF import and export"]
    fn dma_roundtrip() {
        check_dma(false, Target::Window, false);
    }

    #[test]
    #[ignore = "requires GBM scanout allocation and EGL render-node discovery"]
    fn dma_roundtrip_scanout() {
        check_dma(true, Target::Window, false);
    }

    #[test]
    #[ignore = "requires hardware DMA-BUF import and export"]
    fn dma_roundtrip_popup() {
        check_dma(false, Target::Popup, false);
    }

    #[test]
    #[ignore = "requires GBM/EGL and installed desktop assets"]
    fn dma_roundtrip_previews() {
        check_dma(false, Target::Window, true);
    }

    fn check_previews(desktop: &mut Desktop, output: &mut GbmOutput) {
        use senin_display::{Key, Modifiers, NamedKey};
        // Minimize the source so none of its pixels can come from the desktop.
        desktop.key(
            Key::Named(NamedKey::Down),
            Modifiers {
                logo: true,
                ..Default::default()
            },
        );
        desktop.advance_shell(Instant::now() + Duration::from_secs(1));
        assert!(desktop.focused_client().is_none());
        desktop.key(
            Key::Named(NamedKey::Tab),
            Modifiers {
                alt: true,
                ..Default::default()
            },
        );
        assert!(desktop.switching());
        for group in [false, true] {
            if group {
                desktop.finish_switch(false);
                for x in (0..640).step_by(5) {
                    desktop.motion((x, 460).into());
                    if desktop.tracking_preview() {
                        break;
                    }
                }
                assert!(desktop.tracking_preview());
                let now = Instant::now() + Duration::from_secs(2);
                desktop.advance_shell(now);
                desktop.input_shell().unwrap().advance_panel(now, true);
            }
            let panel = desktop
                .panels(None)
                .into_iter()
                .find(|p| p.image.previews.is_some())
                .expect("GPU preview card");
            let slots = panel.image.previews.as_ref().unwrap();
            assert_eq!(slots.len(), 1);
            let area = slots[0].1;
            let center = panel.bounds.loc + area.loc + (area.size.w / 2, area.size.h / 2).into();
            let _frame = output
                .paint(desktop, |scene| scene.request_capture())
                .unwrap();
            let capture = output.take_capture().unwrap();
            for dx in [-42, 0, 42] {
                assert_eq!(
                    capture.pixels[(center.y * 640 + center.x + dx) as usize],
                    0x2266bb,
                    "group={group}"
                );
            }
        }
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Target {
        Window,
        Popup,
        DelayedPopup,
        DelayedParent,
        DelayedChild,
        IndependentChild,
    }

    #[test]
    #[ignore = "requires hardware DMA-BUF import and export"]
    fn delayed_popup_keeps_pixels_geometry_and_input_until_acquire() {
        check_dma(false, Target::DelayedPopup, false);
    }

    #[test]
    #[ignore = "requires hardware DMA-BUF import and export"]
    fn delayed_parent_allows_desynchronized_child_to_draw_in_place() {
        check_dma(false, Target::IndependentChild, false);
    }

    #[test]
    #[ignore = "requires hardware DMA-BUF import and export"]
    fn delayed_parent_keeps_synchronized_child() {
        check_dma(false, Target::DelayedParent, false);
    }

    #[test]
    #[ignore = "requires hardware DMA-BUF import and export"]
    fn delayed_child_keeps_synchronized_parent() {
        check_dma(false, Target::DelayedChild, false);
    }

    fn check_dma(scanout: bool, target_kind: Target, previews: bool) {
        let delayed_popup = target_kind == Target::DelayedPopup;
        let as_popup = delayed_popup || target_kind == Target::Popup;
        let independent = target_kind == Target::IndependentChild;
        let delayed =
            independent || matches!(target_kind, Target::DelayedParent | Target::DelayedChild);
        let node =
            std::env::var_os("SENIN_RENDER_NODE").unwrap_or_else(|| "/dev/dri/renderD128".into());
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(node)
            .unwrap();
        let size = (640, 480).into();
        let mut output = GbmOutput::new(file, size, scanout).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("native");
        let native = UnixListener::bind(&path).unwrap();
        native.set_nonblocking(true).unwrap();
        let shell = previews.then(|| {
            crate::shell::Shell::new(
                std::path::Path::new("../../distro/common/background.png"),
                false,
            )
            .unwrap()
        });
        let mut desktop = Desktop::new(path, shell, size).unwrap();
        let socket = dir.path().join("wayland");
        let listener =
            smithay::reexports::wayland_server::ListeningSocket::bind_absolute(socket.clone())
                .unwrap();
        let mut server = Server::bind("test".into(), listener, size, 60).unwrap();
        if scanout {
            output.enable_scanout_dma(&mut server).unwrap();
        } else {
            output.enable_dma(&mut server).unwrap();
        }
        output.probe();
        let bo = output
            .paint(&mut desktop, |scene| {
                scene.fill(Rectangle::from_size(size), 0x2266bb)
            })
            .unwrap();
        assert_eq!(output.probe().unwrap()[..3], [0x22, 0x66, 0xbb]);
        let modifier = u64::from(bo.modifier());
        let planes = (0..bo.plane_count() as i32)
            .map(|i| {
                (
                    bo.fd_for_plane(i).unwrap(),
                    bo.offset(i),
                    bo.stride_for_plane(i),
                )
            })
            .collect::<Vec<_>>();
        let client = thread::spawn(move || {
            let conn = Connection::from_socket(UnixStream::connect(socket).unwrap()).unwrap();
            let (globals, mut queue) = registry_queue_init::<Client>(&conn).unwrap();
            let q = &queue.handle();
            let compositor: wl_compositor::WlCompositor = globals.bind(q, 1..=4, ()).unwrap();
            let base: xdg_wm_base::XdgWmBase = globals.bind(q, 3..=3, ()).unwrap();
            let dma: ZwpLinuxDmabufV1 = globals.bind(q, 3..=3, ()).unwrap();
            let surface = compositor.create_surface(q, ());
            let shell = base.get_xdg_surface(&surface, q, ());
            let top = shell.get_toplevel(q, ());
            let params = dma.create_params(q, ());
            for (i, (fd, offset, stride)) in planes.iter().enumerate() {
                params.add(
                    fd.as_fd(),
                    i as u32,
                    *offset,
                    *stride,
                    (modifier >> 32) as u32,
                    modifier as u32,
                );
            }
            let buffer = params.create_immed(
                size.w,
                size.h,
                gbm::Format::Xrgb8888 as u32,
                params::Flags::empty(),
                q,
                (),
            );
            params.destroy();
            let mut state = Client::default();
            surface.commit();
            while !state.configured {
                queue.blocking_dispatch(&mut state).unwrap();
            }
            let shm: wl_shm::WlShm = globals.bind(q, 1..=1, ()).unwrap();
            let solid = |w: i32, h: i32, color: u32| {
                let mut file = tempfile::tempfile().unwrap();
                let pixels = color.to_ne_bytes().repeat((w * h) as usize);
                file.write_all(&pixels).unwrap();
                let pool = shm.create_pool(file.as_fd(), pixels.len() as i32, q, ());
                pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Xrgb8888, q, ())
            };
            if delayed {
                let subs: wl_subcompositor::WlSubcompositor = globals.bind(q, 1..=1, ()).unwrap();
                let child = compositor.create_surface(q, ());
                let role = subs.get_subsurface(&child, &surface, q, ());
                role.set_position(320, 0);
                child.attach(Some(&solid(640, 480, 0x993311)), 0, 0);
                child.commit();
                surface.attach(Some(&solid(640, 480, 0x113399)), 0, 0);
                surface.frame(q, ());
                surface.commit();
                while state.frames < 1 {
                    queue.blocking_dispatch(&mut state).unwrap();
                }
                assert_eq!(state.releases, 2);
                let next = solid(640, 480, 0x33aa11);
                let (parent_buffer, child_buffer) = if target_kind == Target::DelayedChild {
                    (&next, &buffer)
                } else {
                    (&buffer, &next)
                };
                if independent {
                    role.set_desync();
                }
                let region = compositor.create_region(q, ());
                region.add(0, 0, 100, 480);
                child.set_input_region(Some(&region));
                region.destroy();
                let root_region = compositor.create_region(q, ());
                root_region.add(0, 0, 80, 480);
                surface.set_input_region(Some(&root_region));
                root_region.destroy();
                top.set_min_size(120, 80);
                role.set_position(160, 0);
                child.attach(Some(child_buffer), 0, 0);
                child.frame(q, ());
                child.commit();
                surface.attach(Some(parent_buffer), 0, 0);
                surface.frame(q, ());
                surface.commit();
                while state.frames < 3 {
                    queue.blocking_dispatch(&mut state).unwrap();
                }
                assert_eq!(state.releases, 3);
                child.attach(None, 0, 0);
                child.commit();
                surface.attach(None, 0, 0);
                surface.commit();
                while state.releases < 4 {
                    queue.blocking_dispatch(&mut state).unwrap();
                }
                assert_eq!(state.releases, 4);
                buffer.destroy();
                queue.roundtrip(&mut state).unwrap();
                return;
            }
            let target = if as_popup {
                let bg = if delayed_popup {
                    solid(640, 480, 0x112233)
                } else {
                    solid(1, 1, 0x112233)
                };
                surface.attach(Some(&bg), 0, 0);
                surface.frame(q, ());
                surface.commit();
                while state.frames == 0 {
                    queue.blocking_dispatch(&mut state).unwrap();
                }
                assert_eq!(state.releases, 1);
                let child = compositor.create_surface(q, ());
                let menu = base.get_xdg_surface(&child, q, ());
                let position = |x, y, w, h| {
                    let pos = base.create_positioner(q, ());
                    pos.set_size(w, h);
                    pos.set_anchor_rect(x, y, 1, 1);
                    pos.set_anchor(xdg_positioner::Anchor::TopLeft);
                    pos.set_gravity(xdg_positioner::Gravity::BottomRight);
                    pos
                };
                let pos = if delayed_popup {
                    position(40, 40, 120, 100)
                } else {
                    position(0, 0, size.w, size.h)
                };
                let popup = menu.get_popup(Some(&shell), &pos, q, ());
                pos.destroy();
                state.configured = false;
                child.commit();
                while !state.configured {
                    queue.blocking_dispatch(&mut state).unwrap();
                }
                if delayed_popup {
                    child.attach(Some(&solid(120, 100, 0x993311)), 0, 0);
                    child.frame(q, ());
                    child.commit();
                    while state.frames < 2 {
                        queue.blocking_dispatch(&mut state).unwrap();
                    }
                    assert_eq!(state.releases, 2);
                    state.configured = false;
                    let pos = position(320, 40, 160, 100);
                    popup.reposition(&pos, 1);
                    pos.destroy();
                    while !state.configured {
                        queue.blocking_dispatch(&mut state).unwrap();
                    }
                    menu.set_window_geometry(10, 10, 160, 100);
                    let region = compositor.create_region(q, ());
                    region.add(30, 0, 40, 110);
                    child.set_input_region(Some(&region));
                    region.destroy();
                }
                child
            } else {
                surface.clone()
            };
            let releases = state.releases + usize::from(delayed_popup);
            let frames = state.frames + 1 + usize::from(delayed_popup);
            if delayed_popup {
                // A blocked menu must not stall a new parent frame.
                surface.attach(Some(&solid(640, 480, 0x33aa11)), 0, 0);
                surface.frame(q, ());
                surface.commit();
            }
            target.attach(Some(&buffer), 0, 0);
            target.frame(q, ());
            target.commit();
            while state.frames < frames {
                queue.blocking_dispatch(&mut state).unwrap();
            }
            assert_eq!(state.releases, releases);
            target.attach(None, 0, 0);
            target.commit();
            while state.releases == releases {
                queue.blocking_dispatch(&mut state).unwrap();
            }
            assert_eq!(state.releases, releases + 1);
            buffer.destroy();
            queue.roundtrip(&mut state).unwrap();
        });
        let start = Instant::now();
        let mut verified = false;
        let mut local = Canvas::new(size);
        let mut initial = false;
        let mut gate = None;
        let mut held = 0;
        while !client.is_finished() {
            assert!(start.elapsed() < Duration::from_secs(8));
            if (delayed || delayed_popup) && initial && gate.is_none() {
                // Ingest the second commit without sampling it. Simulate an
                // unsignalled acquire fence on the imported GPU buffer.
                server.dispatch(&mut desktop, false).unwrap();
                let view = &server.protocol.views[0];
                let pending = if delayed_popup {
                    let role = &server.protocol.shell.popup_surfaces()[0];
                    view.popups.lookup(role.wl_surface()).unwrap().0
                } else if target_kind == Target::DelayedChild {
                    let children =
                        smithay::wayland::compositor::get_children(view.top.wl_surface());
                    view.popups.child(&children[0]).unwrap()
                } else {
                    view.state.clone()
                };
                let mut state = pending.borrow_mut();
                let Some(lease) = &mut state.pending_dma else {
                    server.flush(false).unwrap();
                    continue;
                };
                server.protocol.dma.as_mut().unwrap().retire().unwrap();
                let fd = rustix::event::eventfd(0, rustix::event::EventfdFlags::NONBLOCK).unwrap();
                std::rc::Rc::get_mut(lease)
                    .unwrap()
                    .set_test_acquire(fd.try_clone().unwrap());
                gate = Some(fd);
            }
            server.dispatch(&mut desktop, true).unwrap();
            desktop.poll(&native).unwrap();
            let holding = gate.is_some() && held < 3;
            let paint = server.sampled && (desktop.needs_frame() || holding);
            if paint {
                let feedback = server.begin_frame().unwrap();
                let _frame = output
                    .paint_with_copy(
                        &mut desktop,
                        (scanout || delayed || delayed_popup).then_some(&mut local),
                        |_| {},
                    )
                    .unwrap();
                if delayed_popup && server.popup_count() == 1 && !verified {
                    let view = &server.protocol.views[0];
                    let ready = gate.is_some() && !holding;
                    let origin = desktop.focused_wayland_bounds().unwrap().loc;
                    let point = |x| origin + (x, 80).into();
                    let at = |x| {
                        let p = point(x);
                        local.pixels[(p.y * size.w + p.x) as usize]
                    };
                    let hit =
                        |x| view.popup_pointer(point(x), crate::wayland::PointerAction::Motion);
                    assert_eq!(hit(80), !ready);
                    assert!(!hit(339));
                    assert_eq!(hit(340), ready);
                    assert_eq!(hit(379), ready);
                    assert!(!hit(380));
                    if ready {
                        assert_eq!(
                            [at(80), at(319), at(320), at(479), at(480)],
                            [0x33aa11, 0x33aa11, 0x2266bb, 0x2266bb, 0x33aa11]
                        );
                        assert_eq!((feedback.callbacks, feedback.deferred), (1, 0));
                        verified = true;
                    } else {
                        let bg = if holding { 0x33aa11 } else { 0x112233 };
                        assert_eq!(
                            [at(39), at(40), at(159), at(160), at(340)],
                            [bg, 0x993311, 0x993311, bg, bg]
                        );
                        initial = true;
                        if holding {
                            assert_eq!(
                                (feedback.callbacks, feedback.deferred),
                                (usize::from(held == 0), 1)
                            );
                        }
                    }
                }
                if delayed && desktop.focused_client().is_some() && !verified {
                    use smithay::reexports::wayland_server::Resource;
                    let view = &server.protocol.views[0];
                    let hits_child = |x| {
                        let mut event =
                            crate::wayland::Input::Pointer(senin_display::Event::Motion {
                                x,
                                y: 240,
                            });
                        view.pointer_surface(&mut event).id() != view.top.wl_surface().id()
                    };
                    let ready = gate.is_some() && !holding;
                    assert_eq!(view.limits().0.w, if ready { 120 } else { 0 });
                    assert!(view.accepts_input((79, 240).into()));
                    assert_eq!(view.accepts_input((80, 240).into()), !ready);
                    // An input-enabled child still accepts events in a hole
                    // in its parent's region.
                    assert!(view.accepts_input((259, 240).into()));
                    assert_eq!(view.accepts_input((260, 240).into()), !ready);
                    if gate.is_none() || holding {
                        assert_eq!(hits_child(500), !(holding && independent));
                    } else {
                        assert!(hits_child(259));
                        assert!(!hits_child(260));
                    }
                    let at = |x: usize| local.pixels[240 * 640 + x];
                    if holding {
                        assert_eq!(feedback.callbacks, usize::from(independent && held == 0));
                        assert_eq!(feedback.deferred, if independent { 1 } else { 2 });
                    }
                    if holding && independent {
                        assert_eq!([at(80), at(240), at(400)], [0x113399, 0x113399, 0x33aa11]);
                    } else if gate.is_none() || holding {
                        assert_eq!([at(80), at(240), at(400)], [0x113399, 0x113399, 0x993311]);
                        initial = true;
                    } else {
                        assert_eq!(feedback.callbacks, if independent { 1 } else { 2 });
                        let (parent, child) = if target_kind == Target::DelayedChild {
                            (0x33aa11, 0x2266bb)
                        } else {
                            (0x2266bb, 0x33aa11)
                        };
                        assert_eq!([at(80), at(240), at(400)], [parent, child, child]);
                        verified = true;
                    }
                }
                if holding {
                    assert_eq!(desktop.traffic.dma_frames, 0);
                    held += 1;
                    if held == 3 {
                        rustix::io::write(gate.as_ref().unwrap(), &1u64.to_ne_bytes()).unwrap();
                    }
                }
                if !delayed_popup
                    && desktop.focused_client().is_some()
                    && desktop.traffic.dma_frames == 1
                    && !verified
                {
                    assert_eq!(output.probe().unwrap()[..3], [0x22, 0x66, 0xbb]);
                    if scanout {
                        assert_eq!(local.pixels[240 * 640 + 320], 0x2266bb);
                        assert!(output.take_capture().is_none());
                    }
                    if previews {
                        drop(_frame);
                        check_previews(&mut desktop, &mut output);
                    }
                    verified = true;
                }
            }
            server.flush(paint).unwrap();
            thread::sleep(Duration::from_millis(1));
        }
        client.join().unwrap();
        assert!(verified);
        assert_eq!(desktop.traffic.dma_frames, 1);
        if delayed || delayed_popup {
            assert_eq!(held, 3);
        } else {
            assert_eq!(server.collect_bytes(), if as_popup { 4 } else { 0 });
        }
        assert!(server.protocol.dma.as_ref().unwrap().textures.is_empty());
    }
}

use wayland_protocols::xdg::shell::client::{xdg_popup, xdg_positioner};
delegate_noop!(Client: ignore xdg_positioner::XdgPositioner);
delegate_noop!(Client: ignore xdg_popup::XdgPopup);

#[test]
fn popup_outside_parent_is_drawn_and_dismissed_without_a_window() {
    let mut output = Headless::new(None, None).unwrap();
    check_popup_reposition(output.size(), |desktop, canvas| {
        output.paint(desktop, canvas, None).unwrap();
    });
}

#[cfg(feature = "gbm-backend")]
#[test]
#[ignore = "requires a hardware DRM render node with GBM/EGL"]
fn popup_reposition_across_gbm_swaps() {
    with_gbm(|size, paint| check_popup_reposition(size, paint));
}

fn check_popup_reposition(
    size: crate::geometry::Size,
    mut render: impl FnMut(&mut Desktop, &mut Canvas),
) {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("wayland");
    let listener =
        smithay::reexports::wayland_server::ListeningSocket::bind_absolute(socket.clone()).unwrap();
    let mut server = Server::bind("test".into(), listener, size, 60).unwrap();
    let path = dir.path().join("native");
    let native = UnixListener::bind(&path).unwrap();
    native.set_nonblocking(true).unwrap();
    let mut desktop = Desktop::new(path, None, size).unwrap();
    let mut scene = Canvas::new(size);
    let client = thread::spawn(move || {
        let conn = Connection::from_socket(UnixStream::connect(socket).unwrap()).unwrap();
        let (globals, mut queue) = registry_queue_init::<Client>(&conn).unwrap();
        let q = &queue.handle();
        let compositor: wl_compositor::WlCompositor = globals.bind(q, 1..=4, ()).unwrap();
        let base: xdg_wm_base::XdgWmBase = globals.bind(q, 3..=3, ()).unwrap();
        let shm: wl_shm::WlShm = globals.bind(q, 1..=1, ()).unwrap();
        let mut file = tempfile::tempfile().unwrap();
        let mut parent_pixels = vec![0xff222222u32; 64 * 64];
        // An explicitly transparent strip in the toplevel must reveal the
        // desktop. XRGB would instead force these pixels to opaque black.
        parent_pixels[24 * 64..40 * 64].fill(0);
        file.write_all(bytemuck::cast_slice(&parent_pixels))
            .unwrap();
        let mut menu_pixels = vec![0xffabcdefu32; 64 * 64];
        // First pixels inside the menu geometry overlap the parent window.
        menu_pixels[2 * 64 + 2] = 0;
        menu_pixels[2 * 64 + 3] = 0x80800000;
        file.write_all(bytemuck::cast_slice(&menu_pixels)).unwrap();
        let pool = shm.create_pool(file.as_fd(), 2 * 64 * 64 * 4, q, ());
        let mut state = Client::default();
        let root = compositor.create_surface(q, ());
        let shell = base.get_xdg_surface(&root, q, ());
        let top = shell.get_toplevel(q, ());
        let menu = compositor.create_surface(q, ());
        let menu_shell = base.get_xdg_surface(&menu, q, ());
        let mut popup = None;
        for (index, surface) in [&root, &menu].into_iter().enumerate() {
            if index == 1 {
                let positioner = base.create_positioner(q, ());
                positioner.set_size(60, 60);
                positioner.set_anchor_rect(362, 20, 1, 1);
                positioner.set_anchor(xdg_positioner::Anchor::TopLeft);
                positioner.set_gravity(xdg_positioner::Gravity::BottomRight);
                popup = Some(menu_shell.get_popup(Some(&shell), &positioner, q, ()));
                positioner.destroy();
            }
            state.configured = false;
            surface.commit();
            while !state.configured {
                queue.blocking_dispatch(&mut state).unwrap();
            }
            let buffer = pool.create_buffer(
                index as i32 * 64 * 64 * 4,
                64,
                64,
                256,
                wl_shm::Format::Argb8888,
                q,
                (),
            );
            if index == 1 {
                menu_shell.set_window_geometry(2, 2, 60, 60);
                let region = compositor.create_region(q, ());
                region.add(22, 16, 10, 10);
                menu.set_input_region(Some(&region));
                region.destroy();
            } else {
                top.set_min_size(372, 299);
                top.set_max_size(372, 299);
            }
            surface.attach(Some(&buffer), 0, 0);
            surface.frame(q, ());
            surface.commit();
            while state.frames <= index {
                queue.blocking_dispatch(&mut state).unwrap();
            }
        }
        let popup = popup.unwrap();
        // A submenu must follow its parent without needing its own redraw.
        let sub = compositor.create_surface(q, ());
        let sub_shell = base.get_xdg_surface(&sub, q, ());
        let positioner = base.create_positioner(q, ());
        positioner.set_size(64, 64);
        positioner.set_anchor_rect(0, 70, 1, 1);
        positioner.set_anchor(xdg_positioner::Anchor::TopLeft);
        positioner.set_gravity(xdg_positioner::Gravity::BottomRight);
        let submenu = sub_shell.get_popup(Some(&menu_shell), &positioner, q, ());
        positioner.destroy();
        state.configured = false;
        sub.commit();
        while !state.configured {
            queue.blocking_dispatch(&mut state).unwrap();
        }
        let pixels = pool.create_buffer(64 * 64 * 4, 64, 64, 256, wl_shm::Format::Argb8888, q, ());
        sub.attach(Some(&pixels), 0, 0);
        sub.commit();

        // Let two parent frames pass after acknowledging reposition requests.
        // Neither request takes effect until the menu itself commits.
        for (index, x) in [262, 162].into_iter().enumerate() {
            let positioner = base.create_positioner(q, ());
            positioner.set_size(60, 60);
            positioner.set_anchor_rect(x, 20, 1, 1);
            positioner.set_anchor(xdg_positioner::Anchor::TopLeft);
            positioner.set_gravity(xdg_positioner::Gravity::BottomRight);
            state.configured = false;
            popup.reposition(&positioner, index as u32 + 1);
            positioner.destroy();
            while !state.configured {
                queue.blocking_dispatch(&mut state).unwrap();
            }
            root.frame(q, ());
            root.commit();
            while state.frames < 3 + index {
                queue.blocking_dispatch(&mut state).unwrap();
            }
        }
        // A position-only commit can reuse the previous buffer.
        menu.frame(q, ());
        menu.commit();
        while state.frames < 5 {
            queue.blocking_dispatch(&mut state).unwrap();
        }
        submenu.destroy();
        sub_shell.destroy();
        sub.destroy();
        popup.destroy();
        menu_shell.destroy();
        menu.destroy();
        root.frame(q, ());
        root.commit();
        while state.frames < 6 {
            queue.blocking_dispatch(&mut state).unwrap();
        }
    });
    let start = Instant::now();
    let mut callbacks = 0;
    let mut shown = false;
    let mut removed = false;
    while !client.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(8));
        server.dispatch(&mut desktop, true).unwrap();
        desktop.poll(&native).unwrap();
        let paint = desktop.needs_frame();
        if paint {
            callbacks += server.begin_frame().unwrap().callbacks;
            render(&mut desktop, &mut scene);
            if let Some(parent) = desktop.focused_wayland_bounds() {
                assert_eq!(parent.size, (372, 299).into());
                let pos = parent.loc + (382, 34).into();
                let color = scene.pixels[(pos.y * scene.size.w + pos.x) as usize];
                assert_eq!(server.protocol.views.len(), 1);
                let moved = pos - (200, 0).into();
                let moved_color = scene.pixels[(moved.y * scene.size.w + moved.x) as usize];
                if (3..=5).contains(&callbacks) {
                    let view = &server.protocol.views[0];
                    let committed = callbacks == 5;
                    for (point, hit) in [
                        (pos, !committed),
                        (pos - (100, 0).into(), false),
                        (moved, committed),
                    ] {
                        for target in [point, point + (0, 70).into()] {
                            let pixel = scene.pixels[(target.y * scene.size.w + target.x) as usize];
                            assert_eq!(
                                pixel == 0xabcdef,
                                hit,
                                "callback {callbacks}, point {target:?}"
                            );
                            assert_eq!(
                                view.popup_pointer(target, super::PointerAction::Motion),
                                hit
                            );
                        }
                    }
                }
                if color == 0xabcdef && !shown {
                    assert!(!parent.contains(pos));
                    let y = parent.loc.y + parent.size.h / 2;
                    let x = parent.loc.x + parent.size.w / 2;
                    assert_eq!(
                        scene.pixels[(y * scene.size.w + x) as usize],
                        scene.pixels[(y * scene.size.w) as usize]
                    );
                    let corner = parent.loc + (362, 20).into();
                    let i = (corner.y * scene.size.w + corner.x) as usize;
                    assert_eq!(scene.pixels[i], 0x222222);
                    // The CPU truncates 34 * 127 / 255, GLES rounds to nearest.
                    assert!(matches!(scene.pixels[i + 1], 0x901010 | 0x911111));
                    // Dark, neutral pixels would pick up the bright desktop
                    // if the shell applied its glass effect to this client.
                    let mut bright = Canvas::new(scene.size);
                    bright.pixels.fill(0xffffff);
                    desktop.render_windows(
                        &mut bright,
                        None,
                        Some(crate::render::Glass {
                            light: false,
                            amount: 255,
                        }),
                        0,
                    );
                    assert_eq!(bright.pixels[i], 0x222222);
                    assert_eq!(bright.pixels[(y * scene.size.w + x) as usize], 0xffffff);
                    assert!(!server.protocol.views[0]
                        .popup_pointer(pos - (1, 0).into(), super::PointerAction::Motion));
                    desktop.motion(pos);
                    desktop.button(true);
                    desktop.button(false);
                    let events = server.protocol.events.borrow();
                    assert!(events.iter().any(|(s, event)| s
                        != server.protocol.views[0].top.wl_surface()
                        && matches!(
                            event,
                            super::Input::Pointer(senin_display::Event::Button {
                                x: 22,
                                y: 16,
                                pressed: true,
                                ..
                            })
                        )));
                    shown = true;
                } else if shown && callbacks == 6 && color != 0xabcdef && moved_color != 0xabcdef {
                    removed = true;
                }
            }
        }
        server.flush(paint).unwrap();
        thread::sleep(Duration::from_millis(1));
    }
    client.join().unwrap();
    assert!(shown && removed);
}

#[test]
fn compact_client_keeps_its_committed_size_when_moved() {
    check_floating_geometry("compact", 282);
}

#[test]
fn steam_keeps_a_tall_narrow_friends_window() {
    check_floating_geometry("steam", 650);
}

fn check_floating_geometry(app_id: &'static str, height: i32) {
    with_floating_client(app_id, height, |desktop, _, bounds| {
        assert_eq!(bounds.size, (350, height).into());
        let anchor = bounds.loc + (100, 30).into();
        desktop.motion(anchor);
        desktop.begin_test_move(anchor);
        desktop.motion(anchor + (60, 50).into());
        desktop.button(false);
        let moved = desktop.focused_wayland_bounds().unwrap();
        assert_eq!(moved.loc, bounds.loc + (60, 50).into());
        assert_eq!(moved.size, bounds.size);
    });
}

#[test]
fn seat_pause_releases_modifiers_and_navigation_grabs() {
    with_floating_client("pause", 282, |desktop, server, bounds| {
        let keyboard = server.protocol.seat.get_keyboard().unwrap();
        let pointer = server.protocol.seat.get_pointer().unwrap();
        let point = bounds.loc + (100, 100).into();
        for _ in 0..2 {
            desktop.motion(point);
            desktop.raw_key(37, true); // Left Ctrl
            desktop.navigation_button(false, true);
            server.flush_input().unwrap();
            assert!(keyboard.modifier_state().ctrl);
            assert!(pointer.is_grabbed());
            // Alt can still be queued when Ctrl+Alt+Fn switches the VT.
            desktop.raw_key(64, true);
            desktop.pause_seat();
            server.pause_input().unwrap();
            assert!(!keyboard.modifier_state().alt);
            assert!(server.protocol.events.borrow().is_empty());
            assert!(keyboard.pressed_keys().is_empty());
            assert!(!keyboard.modifier_state().ctrl);
            assert!(!pointer.is_grabbed());
            assert!(server.protocol.last_press.is_none());
        }
    });
}

#[test]
fn closing_during_a_drag_releases_the_pointer() {
    for drag in ["move", "resize", "client"] {
        with_floating_client(drag, 282, |desktop, _, bounds| {
            let x = if drag == "resize" { 1 } else { 100 };
            let anchor = bounds.loc + (x, 100).into();
            desktop.motion(anchor);
            if drag == "move" {
                desktop.begin_test_move(anchor);
            } else {
                desktop.button(true);
            }
            desktop.motion(anchor + (40, 0).into());
            assert!(desktop.pointer_grab_active(), "{drag}");
            // The test client disconnects on the frame callback, before
            // the compositor receives a physical button release.
        });
    }
}

#[test]
fn interactive_resize_can_start_between_frames_without_releasing_callbacks() {
    with_floating_client("early", 282, |desktop, server, bounds| {
        let anchor = bounds.loc + (1, 100).into();
        desktop.motion(anchor);
        desktop.button(true);
        // Desktop::poll normally forwards the grab state before flush_input.
        server.protocol.views[0].interactive_resize(true, bounds.size);
        server.dispatch(desktop, false).unwrap();
        desktop.motion(anchor - (10, 0).into());
        server.flush_input().unwrap();
        let serial = {
            let state = server.protocol.views[0].state.borrow();
            assert!(state.target.is_none());
            let super::Resize::AwaitAck(request) = state.resize else {
                panic!("expected a configure before the frame");
            };
            assert_eq!(request.size, (360, 282).into());
            request.serial
        };
        for step in [20, 30] {
            desktop.motion(anchor - (step, 0).into());
            server.flush_input().unwrap();
            let state = server.protocol.views[0].state.borrow();
            assert!(matches!(state.resize, super::Resize::AwaitAck(s) if s.serial == serial));
            assert_eq!(state.target, Some((350 + step, 282)));
            assert_eq!(state.callbacks.len(), 1);
        }
        server.dispatch(desktop, true).unwrap();
        assert_eq!(server.begin_frame().unwrap().callbacks, 1);
        desktop.button(false);
    });
}

#[test]
fn stalled_resize_keeps_only_the_latest_target() {
    with_floating_client("stalled", 282, |desktop, server, bounds| {
        let anchor = bounds.loc + (1, 100).into();
        desktop.motion(anchor);
        desktop.button(true);
        for step in 1..=100 {
            desktop.motion(anchor - (step, 0).into());
            let feedback = server.begin_frame().unwrap();
            assert_eq!(feedback.callbacks, usize::from(step == 1));
            if step > 1 {
                assert_eq!(feedback.waiting_ack, 1);
                let state = server.protocol.views[0].state.borrow();
                assert_eq!(state.target, Some((350 + step, 282)));
            }
            let current = desktop.focused_wayland_bounds().unwrap();
            assert_eq!(current.size.w, 350 + step);
            assert_eq!(current.loc.x + current.size.w, bounds.loc.x + 350);
        }
        desktop.button(false);
        assert!(!desktop.pointer_grab_active());
    });
}

pub(crate) fn with_floating_client(
    app_id: &'static str,
    height: i32,
    check: impl FnOnce(&mut Desktop, &mut Server, crate::geometry::Rectangle),
) -> usize {
    with_decoration(app_id, height, None, check)
}

#[test]
fn server_title_bar_moves_and_minimizes_a_wayland_window() {
    with_decoration(
        "spotify",
        282,
        Some(DecorationMode::ServerSide),
        |desktop, server, bounds| {
            assert!(server.protocol.views[0].server_decorated());
            assert_eq!(bounds.size, (352, 327).into());
            let anchor = bounds.loc + (100, 20).into();
            desktop.motion(anchor);
            desktop.button(true);
            desktop.motion(anchor + (40, 30).into());
            desktop.button(false);
            let moved = desktop.focused_wayland_bounds().unwrap();
            assert_eq!(moved.loc, bounds.loc + (40, 30).into());
            assert_eq!(moved.size, bounds.size);
            let click = |desktop: &mut Desktop, x| {
                desktop.motion(moved.loc + (x, 20).into());
                desktop.button(true);
                desktop.button(false);
            };
            click(desktop, moved.size.w - 95);
            assert!(desktop.focused_wayland_bounds().is_none());
            desktop.activate_wayland(|_| true);
            assert_eq!(desktop.focused_wayland_bounds(), Some(moved));
            // Minimize suppresses callbacks until the first sample after restore.
            server.dispatch(desktop, true).unwrap();
        },
    );
}

#[test]
fn client_title_bar_does_not_get_an_extra_frame() {
    with_decoration(
        "client",
        282,
        Some(DecorationMode::ClientSide),
        |desktop, server, bounds| {
            assert!(!server.protocol.views[0].server_decorated());
            assert_eq!(bounds.size, (350, 282).into());
            let anchor = bounds.loc + (100, 20).into();
            desktop.motion(anchor);
            desktop.button(true);
            desktop.motion(anchor + (40, 30).into());
            desktop.button(false);
            assert_eq!(desktop.focused_wayland_bounds(), Some(bounds));
        },
    );
}

fn with_decoration(
    app_id: &'static str,
    height: i32,
    mode: Option<DecorationMode>,
    check: impl FnOnce(&mut Desktop, &mut Server, crate::geometry::Rectangle),
) -> usize {
    with_input_client(app_id, height, mode, None, check)
}

fn with_input_client(
    app_id: &'static str,
    height: i32,
    mode: Option<DecorationMode>,
    relative: Option<relative::Capture>,
    check: impl FnOnce(&mut Desktop, &mut Server, crate::geometry::Rectangle),
) -> usize {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("wayland");
    let listener =
        smithay::reexports::wayland_server::ListeningSocket::bind_absolute(socket.clone()).unwrap();
    let output = Headless::new(None, None).unwrap();
    let mut server = Server::bind("test".into(), listener, output.size(), 60).unwrap();
    if relative.is_some() {
        server.enable_relative_pointer();
    }
    let path = dir.path().join("native");
    let native = UnixListener::bind(&path).unwrap();
    native.set_nonblocking(true).unwrap();
    let mut desktop = Desktop::new(path, None, output.size()).unwrap();
    let (resume, paused) = std::sync::mpsc::channel();
    let client = thread::spawn(move || {
        let conn = Connection::from_socket(UnixStream::connect(socket).unwrap()).unwrap();
        let (globals, mut queue) = registry_queue_init::<Client>(&conn).unwrap();
        let q = &queue.handle();
        let compositor: wl_compositor::WlCompositor = globals.bind(q, 1..=4, ()).unwrap();
        let base: xdg_wm_base::XdgWmBase = globals.bind(q, 1..=2, ()).unwrap();
        let shm: wl_shm::WlShm = globals.bind(q, 1..=1, ()).unwrap();
        let root = compositor.create_surface(q, ());
        let shell = base.get_xdg_surface(&root, q, ());
        let top = shell.get_toplevel(q, ());
        top.set_app_id(app_id.into());
        let decoration = mode.map(|mode| {
            let manager: DecorationManager = globals.bind(q, 1..=1, ()).unwrap();
            let d = manager.get_toplevel_decoration(&top, q, ());
            d.set_mode(mode);
            d
        });
        if let Some(capture) = relative {
            relative::bind(&globals, q, &root, capture);
        }
        let mut state = Client::default();
        root.commit();
        while !state.configured {
            queue.blocking_dispatch(&mut state).unwrap();
        }
        assert_eq!(state.decoration, mode);
        if mode == Some(DecorationMode::ServerSide) {
            assert_eq!(state.requested, (898, 575));
        }
        let file = tempfile::tempfile().unwrap();
        let bytes = 360 * (height + 10) * 4;
        file.set_len(bytes as u64).unwrap();
        let pool = shm.create_pool(file.as_fd(), bytes, q, ());
        let buffer = pool.create_buffer(0, 360, height + 10, 1440, wl_shm::Format::Argb8888, q, ());
        shell.set_window_geometry(5, 5, 350, height);
        root.attach(Some(&buffer), 0, 0);
        root.frame(q, ());
        root.commit();
        conn.flush().unwrap();
        // Keep the connection alive without reading or acknowledging configures.
        paused.recv_timeout(Duration::from_secs(5)).unwrap();
        while state.frames == 0 {
            queue.blocking_dispatch(&mut state).unwrap();
        }
        if let Some(capture) = relative {
            if matches!(capture, relative::Capture::Menu) {
                use wl_pointer::Event::*;
                assert!(
                    matches!(
                        state.wheel[0].as_slice(),
                        [Enter { .. }, Frame, Motion { .. }, Frame]
                    ),
                    "{:?}",
                    state.wheel[0]
                );
            }
            if matches!(capture, relative::Capture::Lock) {
                let events = &state.wheel[0];
                assert_eq!(
                    events
                        .iter()
                        .filter(|e| matches!(e, wl_pointer::Event::Button { .. }))
                        .count(),
                    2
                );
                assert!(
                    !events
                        .iter()
                        .any(|e| matches!(e, wl_pointer::Event::Motion { .. })),
                    "{events:?}"
                );
            }
            capture.verify(state.relative);
        }
        if let Some(decoration) = decoration {
            decoration.destroy();
        }
        state.close_requests
    });
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < Duration::from_secs(5));
        server.dispatch(&mut desktop, true).unwrap();
        desktop.poll(&native).unwrap();
        if let Some(bounds) = desktop.focused_wayland_bounds() {
            check(&mut desktop, &mut server, bounds);
            server.begin_frame().unwrap();
            server.flush(true).unwrap();
            resume.send(()).unwrap();
            break;
        }
        server.flush(false).unwrap();
        thread::sleep(Duration::from_millis(1));
    }
    let start = Instant::now();
    while !client.is_finished() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "missing callback for {app_id}"
        );
        thread::sleep(Duration::from_millis(1));
    }
    let close_requests = client.join().unwrap();
    let start = Instant::now();
    while desktop.focused_client().is_some() {
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "disconnect {app_id}"
        );
        server.dispatch(&mut desktop, true).unwrap();
        desktop.poll(&native).unwrap();
    }
    assert!(!desktop.pointer_grab_active(), "stale grab after {app_id}");
    close_requests
}

#[test]
fn delayed_resize_keeps_the_anchor_until_the_new_buffer_arrives() {
    let mut output = Headless::new(None, None).unwrap();
    check_delayed_resize(output.size(), |desktop, canvas| {
        output.paint(desktop, canvas, None).unwrap();
    });
}

#[cfg(feature = "gbm-backend")]
#[test]
#[ignore = "requires a hardware DRM render node with GBM/EGL"]
fn delayed_resize_keeps_the_pattern_across_gbm_swaps() {
    with_gbm(|size, paint| check_delayed_resize(size, paint));
}

#[cfg(feature = "gbm-backend")]
fn with_gbm(check: impl FnOnce(crate::geometry::Size, &mut dyn FnMut(&mut Desktop, &mut Canvas))) {
    let size = Headless::new(None, None).unwrap().size();
    let node =
        std::env::var_os("SENIN_RENDER_NODE").unwrap_or_else(|| "/dev/dri/renderD128".into());
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(node)
        .unwrap();
    let mut output = crate::gpu::GbmOutput::new(file, size, false).unwrap();
    let mut front = None;
    // The locked buffer must be dropped before its GBM surface.
    check(size, &mut |desktop, canvas| {
        // Keep the previous buffer locked through the next swap, as on KMS.
        let back = output
            .paint_with_copy(desktop, Some(canvas), |_| {})
            .unwrap();
        drop(front.replace(back));
    });
}

fn check_delayed_resize(
    size: crate::geometry::Size,
    mut paint: impl FnMut(&mut Desktop, &mut Canvas),
) {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("wayland");
    let listener =
        smithay::reexports::wayland_server::ListeningSocket::bind_absolute(socket.clone()).unwrap();
    let mut server = Server::bind("test".into(), listener, size, 60).unwrap();
    let path = dir.path().join("native");
    let native = UnixListener::bind(&path).unwrap();
    native.set_nonblocking(true).unwrap();
    let mut desktop = Desktop::new(path, None, size).unwrap();
    let client = thread::spawn(move || {
        let conn = Connection::from_socket(UnixStream::connect(socket).unwrap()).unwrap();
        let (globals, mut queue) = registry_queue_init::<Client>(&conn).unwrap();
        let q = &queue.handle();
        let compositor: wl_compositor::WlCompositor = globals.bind(q, 1..=4, ()).unwrap();
        let base: xdg_wm_base::XdgWmBase = globals.bind(q, 1..=2, ()).unwrap();
        let shm: wl_shm::WlShm = globals.bind(q, 1..=1, ()).unwrap();
        let root = compositor.create_surface(q, ());
        let subs: wl_subcompositor::WlSubcompositor = globals.bind(q, 1..=1, ()).unwrap();
        let overlay = compositor.create_surface(q, ());
        let child = subs.get_subsurface(&overlay, &root, q, ());
        let shell = base.get_xdg_surface(&root, q, ());
        let top = shell.get_toplevel(q, ());
        let mut state = Client::default();
        root.commit();
        while !state.configured {
            queue.blocking_dispatch(&mut state).unwrap();
        }
        // Acknowledge every configure but skip drawing all intermediate sizes.
        for step in 0..=103 {
            if step == 0 || step == 103 {
                let (width, generation) = if step == 0 {
                    (480, 0x44u32)
                } else {
                    assert_eq!(state.requested, (600, 320));
                    (state.requested.0 as usize, 0xbbu32)
                };
                let mut file = tempfile::tempfile().unwrap();
                // Encode the generation, row and column separately. A solid
                // fill would conceal duplicated rows and stretched edge strips.
                let mut pixels: Vec<u32> = (0..width * 320)
                    .map(|i| {
                        let row = (i / width) as u32 & 255;
                        let col = (i % width) as u32 * 73 & 255;
                        generation << 16 | row << 8 | col
                    })
                    .collect();
                // Synchronize a contrasting child with each parent generation.
                let offset = pixels.len() * 4;
                let child_width = width / 5;
                pixels.resize(pixels.len() + child_width * 48, generation << 16 | 0xfe55);
                let pixels = bytemuck::cast_slice(&pixels);
                file.write_all(pixels).unwrap();
                let pool = shm.create_pool(file.as_fd(), pixels.len() as i32, q, ());
                let w = width as i32;
                let buffer = pool.create_buffer(0, w, 320, w * 4, wl_shm::Format::Xrgb8888, q, ());
                let overlay_buffer = pool.create_buffer(
                    offset as i32,
                    child_width as i32,
                    48,
                    child_width as i32 * 4,
                    wl_shm::Format::Xrgb8888,
                    q,
                    (),
                );
                child.set_position(w * 3 / 5, 80);
                overlay.attach(Some(&overlay_buffer), 0, 0);
                overlay.damage(0, 0, child_width as i32, 48);
                overlay.commit();
                // Force the server to process the synchronized child before
                // the parent commit arrives in a separate dispatch.
                queue.roundtrip(&mut state).unwrap();
                root.attach(Some(&buffer), 0, 0);
                root.damage(0, 0, w, 320);
            }
            if step == 102 {
                // Commit only a region against the old 480-pixel image. The
                // hole should be scaled to [200, 300) in the 600-pixel view.
                let region = compositor.create_region(q, ());
                region.add(0, 0, 480, 320);
                region.subtract(160, 0, 80, 320);
                root.set_input_region(Some(&region));
                region.destroy();
            } else if step == 103 {
                root.set_input_region(None);
            }
            // Metadata alone must never let the old frame undo the drag.
            top.set_title(format!("Frame {step}"));
            root.frame(q, ());
            root.commit();
            while state.frames <= step {
                queue.blocking_dispatch(&mut state).unwrap();
            }
        }
    });
    let mut scene = Canvas::new(size);
    let mut left = 0;
    for step in 0..=103 {
        let start = Instant::now();
        loop {
            assert!(start.elapsed() < Duration::from_secs(5), "step {step}");
            server.dispatch(&mut desktop, true).unwrap();
            desktop.poll(&native).unwrap();
            if server
                .protocol
                .views
                .iter()
                .any(|v| !v.state.borrow().callbacks.is_empty())
            {
                break;
            }
            server.flush(false).unwrap();
            thread::yield_now();
        }
        let bounds = desktop.focused_wayland_bounds().unwrap();
        let y = bounds.loc.y + 160;
        if step == 0 {
            assert_eq!(bounds.size.w, 480);
            left = bounds.loc.x;
            desktop.motion((left + 1, y).into());
            desktop.button(true);
        }
        if step <= 100 {
            let delta = if step % 2 == 0 { 120 } else { -40 };
            desktop.motion((left + 1 - delta, y).into());
        } else if step == 101 {
            desktop.button(false);
        }
        desktop.poll(&native).unwrap();
        let bounds = desktop.focused_wayland_bounds().unwrap();
        assert_eq!(bounds.loc.x + bounds.size.w, left + 480, "step {step}");
        assert_eq!(
            bounds.size.w,
            if step < 100 && step % 2 == 1 {
                440
            } else {
                600
            },
            "step {step}"
        );
        if step == 102 || step == 103 {
            let view = &server.protocol.views[0];
            if step == 102 {
                let state = view.state.borrow();
                let super::Resize::AwaitBuffer(ack) = state.resize else {
                    panic!("expected an ack without the replacement buffer");
                };
                assert_eq!(ack.size, (600, 320).into());
                assert!(state.target.is_none());
            } else {
                assert!(matches!(view.state.borrow().resize, super::Resize::Idle));
            }
            // Check both edges before and after the final buffer replaces
            // the scaled one. The pointer must follow the painted child.
            let pointer = server.protocol.seat.get_pointer().unwrap();
            let root = server.protocol.views[0].top.wl_surface().clone();
            for x in [199, 200, 299, 300] {
                desktop.motion(bounds.loc + (x, 100).into());
                server.flush_input().unwrap();
                let hole = step == 102 && (200..300).contains(&x);
                assert_eq!(
                    pointer.current_focus().as_ref(),
                    (!hole).then_some(&root),
                    "step {step}, x {x}"
                );
            }
            for (x, on_child) in [(359, false), (360, true), (479, true), (480, false)] {
                desktop.motion(bounds.loc + (x, 100).into());
                server.flush_input().unwrap();
                let focus = pointer.current_focus().expect("pointer focus");
                if on_child {
                    assert_eq!(
                        smithay::wayland::compositor::get_parent(&focus).as_ref(),
                        Some(&root)
                    );
                } else {
                    assert_eq!(focus, root);
                }
            }
        }
        let feedback = server.begin_frame().unwrap();
        assert_eq!(feedback.callbacks, 1, "step {step}");
        assert_eq!(feedback.deferred, 0, "step {step}");
        paint(&mut desktop, &mut scene);
        let (source, generation) = if step == 103 {
            (600, 0xbb)
        } else {
            (480, 0x44)
        };
        let w = bounds.size.w;
        let h = bounds.size.h;
        assert_eq!(h, 320);
        // Independent floating-point reference for horizontal bilinear scaling.
        let columns: Vec<_> = (0..w)
            .map(|x| {
                let at = ((x as f64 + 0.5) * source as f64 / w as f64 - 0.5)
                    .clamp(0., (source - 1) as f64);
                let left = at.floor() as u32;
                let a = ((left * 73) & 255) as f64;
                let b = (((left + 1) * 73) & 255) as f64;
                (a + (b - a) * at.fract()).floor() as u32
            })
            .collect();
        for row in 0..h {
            // Corners blend with the desktop and have separate coverage tests.
            let radius = crate::windows::CLIENT_RADIUS;
            let inset = if row < radius || row >= h - radius {
                radius
            } else {
                0
            };
            let begin = ((bounds.loc.y + row) * scene.size.w + bounds.loc.x) as usize;
            for x in inset as usize..(w - inset) as usize {
                let pixel = scene.pixels[begin + x];
                if (80..128).contains(&row) && (w * 3 / 5..w * 4 / 5).contains(&(x as i32)) {
                    assert_eq!(
                        pixel,
                        generation << 16 | 0xfe55,
                        "child at step {step}, {x},{row}"
                    );
                    continue;
                }
                assert_eq!(
                    pixel >> 8,
                    (generation << 8) | (row as u32 & 255),
                    "step {step} at {x},{row}"
                );
                assert!(
                    (pixel & 255).abs_diff(columns[x]) <= 1,
                    "column {x} at step {step}, row {row}"
                );
            }
        }
        server.flush(true).unwrap();
    }
    client.join().unwrap();
}

#[test]
fn browser_windows_do_not_exhaust_native_connections() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("wayland");
    let listener =
        smithay::reexports::wayland_server::ListeningSocket::bind_absolute(socket.clone()).unwrap();
    let size = (1280, 720).into();
    let mut server = Server::bind("test".into(), listener, size, 60).unwrap();
    let path = dir.path().join("native");
    let native = UnixListener::bind(&path).unwrap();
    native.set_nonblocking(true).unwrap();
    let mut desktop = Desktop::new(path, None, size).unwrap();
    let client = thread::spawn(move || {
        let conn = Connection::from_socket(UnixStream::connect(socket).unwrap()).unwrap();
        let (globals, mut queue) = registry_queue_init::<Client>(&conn).unwrap();
        let q = &queue.handle();
        let compositor: wl_compositor::WlCompositor = globals.bind(q, 1..=4, ()).unwrap();
        let base: xdg_wm_base::XdgWmBase = globals.bind(q, 1..=2, ()).unwrap();
        for _ in 0..13 {
            let surface = compositor.create_surface(q, ());
            let shell = base.get_xdg_surface(&surface, q, ());
            let _top = shell.get_toplevel(q, ());
            surface.commit();
        }
        let mut state = Client::default();
        queue.roundtrip(&mut state).unwrap();
        queue.roundtrip(&mut state).unwrap();
    });
    let start = Instant::now();
    let mut registered = false;
    while !client.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(8));
        server.dispatch(&mut desktop, true).unwrap();
        desktop.poll(&native).unwrap();
        if server.protocol.views.len() == 13 && !registered {
            assert!(server
                .protocol
                .views
                .iter()
                .all(|v| v.state.borrow().registered));
            let (socket, _other) = UnixStream::pair().unwrap();
            assert!(desktop.add_peer(crate::peer::Peer::new(socket).unwrap()));
            registered = true;
        }
        server.begin_frame().unwrap();
        server.flush(true).unwrap();
        thread::sleep(Duration::from_millis(1));
    }
    client.join().unwrap();
    assert!(registered);
}

use wayland_protocols::xdg::activation::v1::client::{
    xdg_activation_token_v1 as token, xdg_activation_v1 as activation,
};
delegate_noop!(Client: ignore activation::XdgActivationV1);
impl Dispatch<token::XdgActivationTokenV1, ()> for Client {
    fn event(
        s: &mut Self,
        _: &token::XdgActivationTokenV1,
        event: token::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let token::Event::Done { token } = event {
            s.activation = Some(token);
        }
    }
}

#[test]
fn existing_toplevel_requires_a_recent_one_use_activation() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("wayland");
    let listener =
        smithay::reexports::wayland_server::ListeningSocket::bind_absolute(socket.clone()).unwrap();
    let size = (1280, 720).into();
    let mut server = Server::bind("test".into(), listener, size, 60).unwrap();
    let path = dir.path().join("native");
    let native = UnixListener::bind(&path).unwrap();
    native.set_nonblocking(true).unwrap();
    let mut desktop = Desktop::new(path, None, size).unwrap();
    let launches = desktop.listen_to_launches();
    let (send, recv) = std::sync::mpsc::channel();
    let (step, wait) = std::sync::mpsc::channel();
    let client = thread::spawn(move || {
        let conn = Connection::from_socket(UnixStream::connect(socket).unwrap()).unwrap();
        let (globals, mut queue) = registry_queue_init::<Client>(&conn).unwrap();
        let q = &queue.handle();
        let compositor: wl_compositor::WlCompositor = globals.bind(q, 1..=4, ()).unwrap();
        let base: xdg_wm_base::XdgWmBase = globals.bind(q, 1..=2, ()).unwrap();
        let shm: wl_shm::WlShm = globals.bind(q, 1..=1, ()).unwrap();
        let manager: activation::XdgActivationV1 = globals.bind(q, 1..=1, ()).unwrap();
        let mut state = Client::default();
        let file = tempfile::tempfile().unwrap();
        file.set_len(400 * 300 * 4).unwrap();
        let pool = shm.create_pool(file.as_fd(), 400 * 300 * 4, q, ());
        let mut views = Vec::new();
        for index in 0..2 {
            let surface = compositor.create_surface(q, ());
            let shell = base.get_xdg_surface(&surface, q, ());
            let top = shell.get_toplevel(q, ());
            top.set_app_id(
                if index == 0 {
                    "brave-browser"
                } else {
                    "source"
                }
                .into(),
            );
            state.awaiting = Some(shell.clone());
            surface.commit();
            while state.awaiting.is_some() {
                queue.blocking_dispatch(&mut state).unwrap();
            }
            let buffer = pool.create_buffer(0, 400, 300, 1600, wl_shm::Format::Xrgb8888, q, ());
            surface.attach(Some(&buffer), 0, 0);
            surface.commit();
            queue.roundtrip(&mut state).unwrap();
            views.push((surface, shell, top, buffer));
            send.send(index).unwrap();
            wait.recv().unwrap();
        }
        let mut saved = String::new();
        for i in 2..5 {
            if i < 4 {
                let t = manager.get_activation_token(q, ());
                t.set_surface(&views[1].0);
                t.commit();
                while state.activation.is_none() {
                    queue.blocking_dispatch(&mut state).unwrap();
                }
                saved = state.activation.take().unwrap();
                t.destroy();
            }
            manager.activate(saved.clone(), &views[0].0);
            queue.roundtrip(&mut state).unwrap();
            send.send(i).unwrap();
            wait.recv().unwrap();
        }
    });
    let start = Instant::now();
    let mut first = None;
    let mut second = None;
    loop {
        assert!(start.elapsed() < Duration::from_secs(5));
        server.dispatch(&mut desktop, true).unwrap();
        desktop.poll(&native).unwrap();
        server.flush_input().unwrap();
        server.begin_frame().unwrap();
        server.flush(true).unwrap();
        if let Ok(n) = recv.try_recv() {
            let focused = desktop.focused_client();
            match n {
                0 => {
                    first = focused;
                    assert!(first.is_some());
                }
                1 => {
                    second = focused;
                    assert!(second.is_some() && first != second);
                }
                2 => {
                    assert_eq!(focused, second);
                    let center = desktop.focused_bounds().unwrap().loc + (90, 100).into();
                    desktop.motion(center);
                    desktop.button(true);
                    desktop.button(false);
                    server.flush_input().unwrap();
                }
                3 => {
                    assert_eq!(focused, first);
                    desktop.activate_wayland(|v| v.top == server.protocol.views[1].top);
                }
                4 => {
                    assert_eq!(focused, second);
                    desktop.minimize(first.unwrap());
                    let launch = |at| {
                        launches
                            .send(crate::portal::Launch {
                                at,
                                desktop_file: "/usr/share/applications/brave-browser.desktop"
                                    .into(),
                            })
                            .unwrap()
                    };
                    launch(start);
                    desktop.poll(&native).unwrap();
                    assert_eq!(desktop.focused_client(), second);
                    desktop.button(true);
                    launch(Instant::now());
                    desktop.poll(&native).unwrap();
                    assert_eq!(desktop.focused_client(), second);
                    desktop.button(false);
                    desktop.poll(&native).unwrap();
                    assert_eq!(desktop.focused_client(), first);
                    assert!(desktop.focused_bounds().is_some());
                }
                _ => unreachable!(),
            }
            step.send(()).unwrap();
            if n == 4 {
                break;
            }
        }
        thread::sleep(Duration::from_millis(1));
    }
    client.join().unwrap();
}
