use super::*;
use wayland_protocols::wp::{
    pointer_constraints::zv1::client::{
        zwp_confined_pointer_v1::{self as confine, ZwpConfinedPointerV1 as Confine},
        zwp_locked_pointer_v1::{self as lock, ZwpLockedPointerV1 as Lock},
        zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1 as Constraints},
    },
    relative_pointer::zv1::client::{
        zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1 as Manager,
        zwp_relative_pointer_v1::{self as relative_pointer, ZwpRelativePointerV1 as Relative},
    },
};
#[derive(Clone, Copy)]
pub(super) enum Capture {
    Menu,
    Lock,
    Confine,
}
impl Capture {
    pub(super) fn verify(self, events: Events) {
        if !matches!(self, Self::Menu) {
            assert_eq!(events.locks, vec![true, false]);
        }
        match self {
            Self::Menu => {
                assert_eq!(events.motion, vec![(3., 0., 2., 0., 1234)]);
                assert_eq!(events.before_motion, vec![2]);
            }
            Self::Lock => assert_eq!(
                events.motion,
                vec![
                    (5120., -37., 4096., -24., 1234567),
                    (-8., 4., -7., 3., 1234568)
                ]
            ),
            Self::Confine => assert_eq!(events.motion.len(), 2),
        }
    }
}
#[derive(Default)]
pub(super) struct Events {
    pub before_motion: Vec<usize>,
    pub locks: Vec<bool>,
    pub motion: Vec<(f64, f64, f64, f64, u64)>,
}
delegate_noop!(Client: ignore Constraints);
delegate_noop!(Client: ignore Manager);
impl Dispatch<Confine, ()> for Client {
    fn event(
        s: &mut Self,
        _: &Confine,
        event: confine::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        s.relative
            .locks
            .push(matches!(event, confine::Event::Confined));
    }
}
impl Dispatch<Lock, ()> for Client {
    fn event(
        s: &mut Self,
        _: &Lock,
        event: lock::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        s.relative.locks.push(matches!(event, lock::Event::Locked));
    }
}
impl Dispatch<Relative, ()> for Client {
    fn event(
        s: &mut Self,
        _: &Relative,
        event: relative_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let relative_pointer::Event::RelativeMotion {
            utime_hi,
            utime_lo,
            dx,
            dy,
            dx_unaccel,
            dy_unaccel,
        } = event
        {
            s.relative.before_motion.push(s.wheel[0].len());
            s.relative.motion.push((
                dx,
                dy,
                dx_unaccel,
                dy_unaccel,
                (u64::from(utime_hi) << 32) | u64::from(utime_lo),
            ));
        }
    }
}
pub(super) fn bind(
    globals: &wayland_client::globals::GlobalList,
    q: &QueueHandle<Client>,
    surface: &wl_surface::WlSurface,
    capture: Capture,
) {
    let seat: wl_seat::WlSeat = globals.bind(q, 7..=7, ()).unwrap();
    let pointer = seat.get_pointer(q, 0usize);
    let manager: Manager = globals.bind(q, 1..=1, ()).unwrap();
    let constraints: Constraints = globals.bind(q, 1..=1, ()).unwrap();
    manager.get_relative_pointer(&pointer, q, ());
    match capture {
        Capture::Menu => {}
        Capture::Lock => {
            constraints.lock_pointer(surface, &pointer, None, Lifetime::Oneshot, q, ());
        }
        Capture::Confine => {
            constraints.confine_pointer(surface, &pointer, None, Lifetime::Oneshot, q, ());
        }
    }
}
#[test]
fn menu_motion_after_pending_enter_shares_one_pointer_frame() {
    with_input_client(
        "game",
        282,
        None,
        Some(Capture::Menu),
        |desktop, server, bounds| {
            let anchor = bounds.loc + (100, 100).into();
            desktop.motion(anchor);
            let next = anchor + (3, 0).into();
            assert!(!desktop.relative_motion((3., 0.), (2., 0.), 1234, next));
            desktop.motion(next);
            server.flush_input().unwrap();
        },
    );
}

#[test]
fn locked_mouse_crosses_screen_edges_and_releases_on_pause() {
    with_input_client(
        "game",
        282,
        None,
        Some(Capture::Lock),
        |desktop, server, bounds| {
            let anchor = bounds.loc + (100, 100).into();
            desktop.motion(anchor);
            server.flush_input().unwrap();
            server.dispatch(desktop, true).unwrap();
            assert!(desktop.relative_motion(
                (5120., -37.),
                (4096., -24.),
                1234567,
                anchor + (5120, -37).into()
            ));
            desktop.button(true);
            assert!(desktop.relative_motion(
                (-8., 4.),
                (-7., 3.),
                1234568,
                anchor + (-8, 4).into()
            ));
            desktop.button(false);
            server.pause_input().unwrap();
            assert!(!server.protocol.sync_constraint(true));
        },
    );
}

#[test]
fn confined_mouse_moves_inside_and_releases_on_focus_loss() {
    with_input_client(
        "game",
        282,
        None,
        Some(Capture::Confine),
        |desktop, server, bounds| {
            let anchor = bounds.loc + (100, 100).into();
            desktop.motion(anchor);
            server.flush_input().unwrap();
            server.dispatch(desktop, true).unwrap();
            assert!(!desktop.relative_motion((2., 0.), (1., 0.), 1, anchor + (2, 0).into()));
            assert!(desktop.relative_motion((900., 0.), (800., 0.), 2, anchor + (900, 0).into()));
            server.protocol.views[0].queue(super::super::Input::Focus(false));
            server.flush_input().unwrap();
            assert!(!server.protocol.sync_constraint(true));
        },
    );
}

#[test]
#[ignore = "set SENIN_MOUSE_FIXTURE to a program that grabs the pointer on an isolated Wayland display"]
fn external_mouse_capture() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("wayland");
    let listener =
        smithay::reexports::wayland_server::ListeningSocket::bind_absolute(socket.clone()).unwrap();
    let size = (1280, 720).into();
    let mut server = Server::bind("test".into(), listener, size, 60).unwrap();
    server.enable_relative_pointer();
    let path = dir.path().join("native");
    let native = UnixListener::bind(&path).unwrap();
    native.set_nonblocking(true).unwrap();
    let mut desktop = Desktop::new(path, None, size).unwrap();
    let mut child = std::process::Command::new(std::env::var_os("SENIN_MOUSE_FIXTURE").unwrap())
        .env("XDG_RUNTIME_DIR", dir.path())
        .env("WAYLAND_DISPLAY", socket)
        .env_remove("DISPLAY")
        .spawn()
        .unwrap();
    let start = Instant::now();
    let mut captured = false;
    let mut held = false;
    let mut entered = false;
    let mut hover_batches = 0;
    while start.elapsed() < Duration::from_secs(8) && child.try_wait().unwrap().is_none() {
        server.dispatch(&mut desktop, true).unwrap();
        desktop.poll(&native).unwrap();
        if let Some(bounds) = desktop.focused_wayland_bounds() {
            let x = if captured {
                100
            } else {
                100 + (start.elapsed().as_millis() / 10 % 100) as i32
            };
            let point = bounds.loc + (x, 100).into();
            if !entered {
                desktop.motion(point);
                desktop.button(true);
                desktop.button(false);
                entered = true;
            }
            let press = captured && start.elapsed().as_millis() % 600 < 250;
            if held != press {
                desktop.button(press);
                held = press;
            }
            // Hovering a window before keyboard focus sends only positions.
            // Reproduce this before SDL switches from menu to camera input.
            hover_batches += 1;
            // Simulate a 1000 Hz mouse with input drained once per 10 ms.
            let now = super::super::relative::monotonic_us();
            for offset in (0..10).rev() {
                let locked = hover_batches > 20
                    && desktop.relative_motion(
                        (12., 0.),
                        (10., 0.),
                        now - offset * 1000,
                        point + (12, 0).into(),
                    );
                if !locked {
                    desktop.motion(point + (offset as i32, 0).into());
                }
                captured |= locked;
            }
        }
        server.flush_input().unwrap();
        server.begin_frame().unwrap();
        server.flush(true).unwrap();
        thread::sleep(Duration::from_millis(10));
    }
    let _ = child.kill();
    assert!(child.wait().unwrap().success());
    assert!(captured);
}
