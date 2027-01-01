use super::*;
use smithay::{
    input::pointer::{PointerHandle, RelativeMotionEvent},
    utils::{Logical, Point},
    wayland::{
        pointer_constraints::{
            with_pointer_constraint, PointerConstraint, PointerConstraintsHandler,
            PointerConstraintsState,
        },
        relative_pointer::RelativePointerManagerState,
    },
};

// libinput reports CLOCK_MONOTONIC microseconds. Xwayland also receives
// millisecond timestamps from wl_pointer and wl_keyboard on this seat.
pub(super) fn monotonic_us() -> u64 {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    now.tv_sec as u64 * 1_000_000 + now.tv_nsec as u64 / 1_000
}

pub(super) fn time_ms() -> u32 {
    (monotonic_us() / 1000) as u32
}

pub(super) fn locked(pointer: &PointerHandle<Protocol>, surface: &WlSurface) -> bool {
    pointer.current_focus().as_ref() == Some(surface)
        && with_pointer_constraint(surface, pointer, |c| {
            c.is_some_and(|c| c.is_active() && matches!(&*c, PointerConstraint::Locked(_)))
        })
}

impl Server {
    pub fn enable_relative_pointer(&self) {
        let handle = self.display.handle();
        RelativePointerManagerState::new::<Protocol>(&handle);
        PointerConstraintsState::new::<Protocol>(&handle);
    }
}

smithay::delegate_relative_pointer!(Protocol);
smithay::delegate_pointer_constraints!(Protocol);

impl PointerConstraintsHandler for Protocol {
    fn new_constraint(&mut self, _: &WlSurface, _: &PointerHandle<Self>) {
        // Evaluate the committed region and both focus owners after dispatch.
    }
    fn cursor_position_hint(
        &mut self,
        _: &WlSurface,
        _: &PointerHandle<Self>,
        _: Point<f64, Logical>,
    ) {
    }
}

impl Protocol {
    pub(super) fn sync_constraint(&self, allow: bool) -> bool {
        let Some(pointer) = self.seat.get_pointer() else {
            return false;
        };
        let Some(surface) = pointer.current_focus() else {
            return false;
        };
        let focused = allow
            && self
                .seat
                .get_keyboard()
                .and_then(|k| k.current_focus())
                .as_ref()
                == Some(&surface);
        let location = pointer.current_location().to_i32_floor();
        with_pointer_constraint(&surface, &pointer, |constraint| {
            let Some(c) = constraint else { return false };
            if !focused || c.region().is_some_and(|r| !r.contains(location)) {
                if c.is_active() {
                    c.deactivate();
                }
                return false;
            }
            if !c.is_active() {
                c.activate();
            }
            matches!(&*c, PointerConstraint::Locked(_))
        })
    }
}

impl View {
    pub(crate) fn pointer_locked(&self) -> bool {
        locked(&self.pointer, self.top.wl_surface())
    }
    pub(crate) fn queue_relative(&self, delta: (f64, f64), raw: (f64, f64), utime: u64) {
        self.queue(Input::Relative(RelativeMotionEvent {
            delta: delta.into(),
            delta_unaccel: raw.into(),
            utime,
        }));
    }

    pub(crate) fn relative_motion(
        &self,
        delta: (f64, f64),
        raw: (f64, f64),
        utime: u64,
        next: crate::geometry::Point,
        inside: bool,
    ) -> bool {
        let surface = self.top.wl_surface();
        // An enter can still be queued ahead of this sample. send_input
        // validates both focus owners in delivery order.
        self.queue_relative(delta, raw, utime);
        if self.pointer.current_focus().as_ref() != Some(surface) {
            return false;
        }
        with_pointer_constraint(surface, &self.pointer, |constraint| {
            let Some(c) = constraint.filter(|c| c.is_active()) else {
                return false;
            };
            match &*c {
                PointerConstraint::Locked(_) => true,
                PointerConstraint::Confined(_) => {
                    !inside || c.region().is_some_and(|r| !r.contains((next.x, next.y)))
                }
            }
        })
    }
}

// Xwayland switches the master device to absolute axes on a standalone
// wl_pointer.motion. SDL can cache those axes even for games started later.
// A position update without physical movement has zero raw displacement.
pub(super) fn pair_reposition(
    p: &mut Protocol,
    pointer: &PointerHandle<Protocol>,
    surface: &WlSurface,
) {
    if pointer.current_focus().as_ref() == Some(surface)
        && surface
            .client()
            .is_some_and(|c| c.get_data::<Connection>().is_some_and(|c| c.xwayland))
    {
        pointer.relative_motion(
            p,
            Some((surface.clone(), (0., 0.).into())),
            &RelativeMotionEvent {
                delta: (0., 0.).into(),
                delta_unaccel: (0., 0.).into(),
                utime: monotonic_us(),
            },
        );
    }
}
