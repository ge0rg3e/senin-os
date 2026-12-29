//! Popups belong to one toplevel. They share the parent's stacking order,
//! never join the task list, and have independent buffers and callbacks.
use super::*;
use crate::{geometry::Point, render::Scene};
use std::cell::Cell;

#[derive(Default)]
pub(super) struct Tree {
    origin: Cell<Point>,
    dirty: Cell<bool>,
    pressed: Cell<bool>,
    child_press: RefCell<Option<WlSurface>>,
    items: RefCell<Vec<Popup>>,
    children: RefCell<Vec<Child>>,
}

// Chromium draws its fullscreen security notice on a wl_subsurface.
// It needs its own buffer lifetime and its own frame callbacks.
struct Child {
    surface: WlSurface,
    state: Rc<RefCell<Pending>>,
    frame: Option<Surface>,
    offset: Point,
    id: u64,
}

struct Popup {
    role: PopupSurface,
    parent: WlSurface,
    state: Rc<RefCell<Pending>>,
    frame: Option<Surface>,
    offset: Point,
    id: u64,
    grabbed: bool,
}

impl Popup {
    fn layout(&self, origin: Point) -> Option<(Rectangle, Rectangle)> {
        let size = self.frame.as_ref()?.size;
        let full = Rectangle::from_size(size);
        let geometry = self
            .state
            .borrow()
            .geometry
            .unwrap_or(full)
            .intersection(full)?;
        let clip = Rectangle::new(origin + self.offset, geometry.size);
        Some((Rectangle::new(clip.loc - geometry.loc, size), clip))
    }
}

impl Protocol {
    pub(super) fn place_popup(
        &self,
        role: PopupSurface,
        positioner: PositionerState,
        token: Option<u32>,
    ) {
        let Some(parent) = role.get_parent_surface() else {
            role.send_popup_done();
            return;
        };
        for view in &self.views {
            let mut items = view.popups.items.borrow_mut();
            let base = if view.top.wl_surface() == &parent {
                Point::default()
            } else if let Some(p) = items.iter().find(|p| p.role.wl_surface() == &parent) {
                p.offset
            } else {
                continue;
            };
            let origin = view.popups.origin.get() + base;
            let target = smithay::utils::Rectangle::new(
                (self.work.loc.x - origin.x, self.work.loc.y - origin.y).into(),
                (self.work.size.w, self.work.size.h).into(),
            );
            let geometry = positioner.get_unconstrained_geometry(target);
            role.with_pending_state(|state| {
                state.positioner = positioner;
                state.geometry = geometry;
            });
            let offset = base + (geometry.loc.x, geometry.loc.y).into();
            if let Some(token) = token {
                if let Some(item) = items.iter_mut().find(|item| item.role == role) {
                    item.offset = offset;
                    role.send_repositioned(token);
                    item.state.borrow_mut().metadata = true;
                }
            } else {
                // Bound lookup and resource usage for a single popup chain.
                if items.len() >= 32 {
                    role.send_popup_done();
                    return;
                }
                static NEXT: std::sync::atomic::AtomicU64 =
                    std::sync::atomic::AtomicU64::new(1 << 63);
                items.push(Popup {
                    id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                    parent,
                    role,
                    offset,
                    frame: None,
                    state: Default::default(),
                    grabbed: false,
                });
            }
            return;
        }
        role.send_popup_done();
    }
}

impl Tree {
    pub(super) fn child(&self, surface: &WlSurface) -> Option<Rc<RefCell<Pending>>> {
        let mut children = self.children.borrow_mut();
        if let Some(child) = children.iter().find(|c| c.surface == *surface) {
            return Some(child.state.clone());
        }
        if children.len() >= 32 {
            return None;
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1 << 62);
        let state = Rc::new(RefCell::new(Pending::default()));
        children.push(Child {
            surface: surface.clone(),
            state: state.clone(),
            frame: None,
            offset: Point::default(),
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        });
        Some(state)
    }

    pub(super) fn lookup(
        &self,
        surface: &WlSurface,
    ) -> Option<(Rc<RefCell<Pending>>, PopupSurface)> {
        self.items
            .borrow()
            .iter()
            .find(|p| p.role.wl_surface() == surface)
            .map(|p| (p.state.clone(), p.role.clone()))
    }
    pub(super) fn grab(&self, role: &PopupSurface, valid: bool) -> bool {
        let mut items = self.items.borrow_mut();
        let Some(index) = items.iter().position(|p| &p.role == role) else {
            return false;
        };
        if valid {
            items[index].grabbed = true;
        } else {
            items.remove(index);
            role.send_popup_done();
            self.dirty.set(true);
        }
        true
    }
    pub(super) fn dismiss(&self) {
        for p in self.items.borrow_mut().drain(..).rev() {
            self.dirty.set(true);
            if p.role.alive() {
                p.role.send_popup_done();
            }
        }
    }
    pub(super) fn update(
        &self,
        desktop: &mut Desktop,
        sample: bool,
        #[cfg(feature = "gbm-backend")] dma: &mut Option<dma::Dma>,
    ) {
        desktop.redraw |= self.dirty.replace(false);
        let mut update =
            |surface: &WlSurface, state: &mut Pending, frame: &mut Option<Surface>, alive: bool| {
                if !alive || state.removed {
                    desktop.redraw |= frame.is_some();
                    return false;
                }
                if !state.ready {
                    return true;
                }
                state.registered = true;
                Server::prepare(
                    state,
                    surface,
                    sample,
                    desktop,
                    #[cfg(feature = "gbm-backend")]
                    dma,
                );
                desktop.redraw |= std::mem::take(&mut state.metadata);
                if sample && !state.blocked {
                    match state.apply(surface, frame, true) {
                        Ok(changed) => desktop.redraw |= changed,
                        Err(_) => {
                            desktop.redraw = true;
                            return false;
                        }
                    }
                }
                true
            };
        self.items.borrow_mut().retain_mut(|p| {
            update(
                p.role.wl_surface(),
                &mut p.state.borrow_mut(),
                &mut p.frame,
                p.role.alive() && p.parent.is_alive(),
            )
        });
        self.children.borrow_mut().retain_mut(|child| {
            use smithay::wayland::compositor::{get_parent, SubsurfaceCachedState};
            let alive = child.surface.is_alive() && get_parent(&child.surface).is_some();
            let mut state = child.state.borrow_mut();
            if alive {
                let pos = with_states(&child.surface, |s| {
                    s.cached_state
                        .get::<SubsurfaceCachedState>()
                        .current()
                        .location
                });
                let offset = (pos.x, pos.y).into();
                state.metadata |= child.offset != offset;
                child.offset = offset;
            }
            update(&child.surface, &mut state, &mut child.frame, alive)
        });
    }

    fn each_state(&self, mut f: impl FnMut(&mut Pending)) {
        for item in self.items.borrow().iter() {
            f(&mut item.state.borrow_mut());
        }
        for child in self.children.borrow().iter() {
            f(&mut child.state.borrow_mut());
        }
    }
    #[cfg(feature = "gbm-backend")]
    pub(super) fn leases(&self, leases: &mut Vec<Rc<dma::Lease>>) {
        self.each_state(|state| leases.extend(state.active_dma.clone()));
    }
    pub(super) fn send_frame_callbacks(&self, time: u32) {
        self.each_state(|state| {
            if state.mapped && !state.blocked {
                for cb in state.callbacks.drain(..) {
                    cb.done(time);
                }
            }
        });
    }
    pub(super) fn mapped(&self) -> usize {
        self.items
            .borrow()
            .iter()
            .filter(|p| p.frame.is_some())
            .count()
    }
    pub(super) fn collect_bytes(&self) -> u64 {
        let mut bytes = 0;
        self.each_state(|state| bytes += std::mem::take(&mut state.copied));
        bytes
    }
}

pub(crate) enum PointerAction {
    Motion,
    Button(bool),
    Scroll(i32),
    Wheel(i32),
    Context,
    Middle,
}

impl View {
    // Coordinates here are already in the root surface's coordinate system,
    // including the xdg geometry offset. Follow paint order and respect empty
    // input regions on overlays such as Chromium's fullscreen notice.
    pub(super) fn pointer_surface(&self, event: &mut Input) -> WlSurface {
        let root = self.top.wl_surface();
        let pressed = match event {
            Input::Pointer(Event::Button { pressed, .. }) => Some(*pressed),
            _ => None,
        };
        let (x, y) = match event {
            Input::Pointer(
                Event::Motion { x, y }
                | Event::Button { x, y, .. }
                | Event::MiddleClick { x, y }
                | Event::ContextMenu { x, y },
            )
            | Input::Wheel { x, y, .. } => (x, y),
            _ => return root.clone(),
        };
        let point = Point::from((*x, *y));
        let mut grab = self.popups.child_press.borrow_mut();
        let children = self.popups.children.borrow();
        let child = children.iter().rev().find(|child| {
            if let Some(owner) = grab.as_ref() {
                return owner == &child.surface && owner.is_alive();
            }
            let local = point - child.offset;
            child
                .frame
                .as_ref()
                .is_some_and(|frame| Rectangle::from_size(frame.size).contains(local))
                && child.surface.is_alive()
                && with_states(&child.surface, |s| {
                    s.cached_state
                        .get::<SurfaceAttributes>()
                        .current()
                        .input_region
                        .as_ref()
                        .is_none_or(|region| region.contains((local.x, local.y)))
                })
        });
        let surface = if let Some(child) = child {
            *x -= child.offset.x;
            *y -= child.offset.y;
            &child.surface
        } else {
            root
        };
        if let Some(down) = pressed {
            *grab = down.then(|| surface.clone());
        }
        surface.clone()
    }

    pub fn draw_children(&self, scene: &mut impl Scene, origin: Point, clip: Rectangle) {
        for child in self.popups.children.borrow().iter() {
            if let Some(frame) = &child.frame {
                let bounds = Rectangle::new(origin + child.offset, frame.size);
                if let Some(visible) = clip.intersection(bounds) {
                    scene.surface(child.id, bounds, frame, visible, 255);
                }
            }
        }
    }

    pub fn draw_popups(&self, scene: &mut impl Scene, origin: Point) {
        self.popups.origin.set(origin);
        for p in self.popups.items.borrow().iter() {
            if let (Some((bounds, clip)), Some(frame)) = (p.layout(origin), p.frame.as_ref()) {
                scene.surface(p.id, bounds, frame, clip, 255);
            }
        }
    }

    pub fn popup_pointer(&self, point: Point, action: PointerAction) -> bool {
        let released =
            matches!(action, PointerAction::Button(false)) && self.popups.pressed.replace(false);
        let items = self.popups.items.borrow();
        if items.is_empty() && !released {
            return false;
        }
        let origin = self.popups.origin.get();
        let hit = items.iter().rev().find_map(|p| {
            let (bounds, clip) = p.layout(origin)?;
            clip.contains(point)
                .then_some((p.role.wl_surface().clone(), point - bounds.loc))
        });
        // Release the implicit pointer grab even when the client removed its
        // popup on press or the pointer crossed the popup edge.
        let hit =
            hit.or_else(|| released.then(|| (self.top.wl_surface().clone(), (-1, -1).into())));
        let Some((surface, Point { x, y })) = hit else {
            if matches!(
                action,
                PointerAction::Button(true) | PointerAction::Context | PointerAction::Middle
            ) {
                let grabbed = items.iter().any(|p| p.grabbed);
                drop(items);
                self.popups.dismiss();
                return grabbed;
            }
            return false;
        };
        if matches!(action, PointerAction::Button(true)) {
            self.popups.pressed.set(true);
        }
        let event = match action {
            PointerAction::Motion => Event::Motion { x, y },
            PointerAction::Button(pressed) => Event::Button {
                x,
                y,
                pressed,
                modifiers: Default::default(),
            },
            PointerAction::Middle => Event::MiddleClick { x, y },
            PointerAction::Context => Event::ContextMenu { x, y },
            PointerAction::Wheel(v120) => {
                self.events
                    .borrow_mut()
                    .push((surface, Input::Wheel { x, y, v120 }));
                return true;
            }
            PointerAction::Scroll(lines) => Event::Scroll { lines },
        };
        self.events
            .borrow_mut()
            .push((surface, Input::Pointer(event)));
        true
    }
}
