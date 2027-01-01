//! Opt-in xdg-shell frontend. The desktop owns placement, stacking and drawing.
//! Only the protocol thread touches views. Keep one pending SHM attachment per view.
use crate::{
    frame_trace::FrameFeedback,
    geometry::{Rectangle, Size},
    peer::Peer,
    render::Surface,
    state::{Desktop, Scroll},
    Error,
};
use rustix::event::{PollFd, PollFlags};
use senin_display::Event;
use smithay::{
    backend::input::{Axis, AxisSource, ButtonState, KeyState},
    delegate_compositor, delegate_data_device, delegate_output, delegate_seat, delegate_shm,
    delegate_xdg_activation, delegate_xdg_shell,
    input::{
        keyboard::FilterResult,
        pointer::{AxisFrame, ButtonEvent, MotionEvent},
        Seat, SeatHandler, SeatState,
    },
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{
            backend::{ClientData, ClientId, DisconnectReason},
            protocol::{
                wl_buffer::WlBuffer,
                wl_callback::WlCallback,
                wl_output::{Transform, WlOutput},
                wl_seat::WlSeat,
                wl_shm::Format,
                wl_surface::WlSurface,
            },
            Client, Display, DisplayHandle, ListeningSocket, Resource,
        },
    },
    utils::{Serial, SERIAL_COUNTER},
    wayland::{
        buffer::BufferHandler,
        compositor::{
            with_states, BufferAssignment, CompositorClientState, CompositorHandler,
            CompositorState, Damage, RegionAttributes, SurfaceAttributes,
        },
        output::OutputHandler,
        presentation::{
            PresentationFeedbackCachedState as Presentations, PresentationState, Refresh,
        },
        selection::data_device::{
            set_data_device_focus, ClientDndGrabHandler, DataDeviceHandler, DataDeviceState,
            ServerDndGrabHandler,
        },
        shell::xdg::{
            Configure, PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler,
            XdgShellState, XdgToplevelSurfaceData,
        },
        shm::{with_buffer_contents, ShmHandler, ShmState},
        xdg_activation::{
            XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
        },
    },
};
use std::{cell::RefCell, io, rc::Rc, sync::Arc, time::Instant};

mod clipboard;
mod decoration;
#[cfg(feature = "gbm-backend")]
mod dma;
mod file_drop;
mod popup;
mod receive;
mod relative;
pub(crate) use popup::PointerAction;

#[derive(Default)]
struct Connection {
    compositor: CompositorClientState,
    control: bool,
    pid: i32,
    xwayland: bool,
    #[cfg(feature = "gbm-backend")]
    brave: bool,
}
impl ClientData for Connection {
    fn disconnected(&self, _: ClientId, reason: DisconnectReason) {
        match reason {
            DisconnectReason::ConnectionClosed => {
                crate::latency::report(format_args!("event=wayland-disconnect pid={}", self.pid))
            }
            DisconnectReason::ProtocolError(e) => crate::latency::report(format_args!(
                "event=wayland-protocol-error pid={} interface={} code={}",
                self.pid, e.object_interface, e.code
            )),
        }
    }
}

#[derive(Default)]
pub(crate) struct ModeRequest {
    pub fullscreen: Option<bool>,
    pub maximized: Option<bool>,
}

#[derive(Clone, Copy, Debug)]
struct ResizeConfigure {
    serial: Serial,
    size: Size,
}

// An ack allows another configure, but the client may still skip this size.
// Only a buffer attached after the ack can settle the floating geometry.
#[derive(Default)]
enum Resize {
    #[default]
    Idle,
    AwaitAck(ResizeConfigure),
    AwaitBuffer(ResizeConfigure),
    AwaitSample(ResizeConfigure),
}

#[derive(Default)]
struct Pending {
    mode: ModeRequest,
    respond_to_mode: bool,
    action: Option<crate::peer::Action>,
    geometry: Option<Rectangle>,
    input_region: Option<RegionAttributes>,
    commit_pending: bool,
    ready: bool,
    sample: bool,
    minimized_at: Option<Instant>,
    mapped: bool,
    copied: u64,
    registered: bool,
    removed: bool,
    buffer: Option<WlBuffer>,
    #[cfg(feature = "gbm-backend")]
    pending_dma: Option<Rc<dma::Lease>>,
    #[cfg(feature = "gbm-backend")]
    active_dma: Option<Rc<dma::Lease>>,
    blocked: bool,
    damage: Option<Rectangle>,
    callbacks: Vec<WlCallback>,
    presentation: Presentations,
    metadata: bool,
    limits: (Size, Size),
    // At most one size request awaiting acknowledgement and one latest target.
    server_decorated: bool,
    decoration_destroyed: bool,
    requested_decoration: Option<decoration::Mode>,
    committed_decoration: Option<bool>,
    interactive: bool,
    resize: Resize,
    target: Option<(i32, i32)>,
}
impl Pending {
    fn send_callbacks(
        &mut self,
        time: u32,
        feedback: &mut FrameFeedback,
        submitted: &mut Presentations,
    ) {
        if !self.mapped || self.blocked {
            feedback.deferred += self.callbacks.len();
            return;
        }
        if self.minimized_at.is_none() && self.sample && !self.removed {
            submitted.callbacks.append(&mut self.presentation.callbacks);
        } else {
            self.presentation = Presentations::default();
        }
        feedback.callbacks += self.callbacks.len();
        for callback in self.callbacks.drain(..) {
            callback.done(time);
        }
    }

    fn release(&mut self) {
        if let Some(buffer) = self.buffer.take() {
            #[cfg(feature = "gbm-backend")]
            if self.pending_dma.take().is_some() {
                return;
            }
            buffer.release();
        }
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.release();
    }
}

enum Input {
    Relative(smithay::input::pointer::RelativeMotionEvent),
    Pointer(Event),
    Navigation(u32, bool),
    Scroll { x: i32, y: i32, scroll: Scroll },
    Focus(bool),
    Key(u8, bool),
}
type Events = Rc<RefCell<Vec<(WlSurface, Input)>>>;
// Retain only the event queue and a surface handle while a side button
// is held. Smithay owns the implicit pointer grab until release.
pub(crate) struct NavigationPress(Events, WlSurface, u32);
impl NavigationPress {
    pub fn release(self) {
        self.0
            .borrow_mut()
            .push((self.1, Input::Navigation(self.2, false)));
    }
}

#[derive(Clone)]
pub(crate) struct View {
    pointer: smithay::input::pointer::PointerHandle<Protocol>,
    top: ToplevelSurface,
    popups: Rc<popup::Tree>,
    state: Rc<RefCell<Pending>>,
    events: Events,
}
impl View {
    fn configure_target(&self, state: &mut Pending) -> bool {
        let Some(size) = state.target.take() else {
            return false;
        };
        self.top.with_pending_state(|s| s.size = Some(size.into()));
        let serial = if std::mem::take(&mut state.respond_to_mode) {
            Some(self.top.send_configure())
        } else {
            self.top.send_pending_configure()
        };
        if let Some(serial) = serial {
            state.resize = Resize::AwaitAck(ResizeConfigure {
                serial,
                size: size.into(),
            });
        }
        serial.is_some()
    }

    fn close(&self, reason: &'static str) {
        let pid = self
            .top
            .wl_surface()
            .client()
            .and_then(|c| c.get_data::<Connection>().map(|c| c.pid))
            .unwrap_or_default();
        crate::latency::report(format_args!(
            "event=wayland-close pid={pid} reason={reason}"
        ));
        self.top.send_close();
    }

    pub fn set_minimized(&self, minimized: bool) {
        let mut state = self.state.borrow_mut();
        state.minimized_at = minimized.then(Instant::now);
        if minimized {
            state.sample = false;
        }
    }

    pub fn limits(&self) -> (Size, Size) {
        self.state.borrow().limits
    }

    pub fn interactive_resize(&self, active: bool, size: Size) -> bool {
        let mut pending = self.state.borrow_mut();
        if pending.interactive == active {
            return false;
        }
        pending.interactive = active;
        self.top.with_pending_state(|s| {
            if active {
                s.states.set(xdg_toplevel::State::Resizing);
            } else {
                s.states.unset(xdg_toplevel::State::Resizing);
            }
        });
        pending.target = Some((size.w, size.h));
        true
    }

    pub fn take_action(&self) -> Option<crate::peer::Action> {
        self.state.borrow_mut().action.take()
    }
    pub fn geometry(&self, size: Size) -> Option<Rectangle> {
        self.state
            .borrow()
            .geometry?
            .intersection(Rectangle::from_size(size))
    }
    pub fn settled_size(&self, buffer: Size) -> Option<Size> {
        let state = self.state.borrow();
        // An older frame can still be visible while the client is handling
        // a compositor resize. Never use that frame to undo the resize.
        if state.interactive || !matches!(state.resize, Resize::Idle) || state.target.is_some() {
            return None;
        }
        // A one-pixel backing surface can be a placeholder for a popup.
        if buffer.w == 1 && buffer.h == 1 && state.geometry.is_none() {
            return None;
        }
        Some(self.geometry(buffer).map_or(buffer, |g| g.size))
    }

    pub fn take_mode_request(&self) -> Option<ModeRequest> {
        let mut state = self.state.borrow_mut();
        if state.mode.fullscreen.is_none() && state.mode.maximized.is_none() {
            return None;
        }
        state.respond_to_mode = self.top.is_initial_configure_sent();
        Some(std::mem::take(&mut state.mode))
    }

    pub fn set_mode(&self, mode: crate::windows::Mode, size: Size) {
        use crate::windows::Mode;
        use xdg_toplevel::State;
        let changed = self.top.with_pending_state(|s| {
            let mut changed = false;
            for (flag, enabled) in [
                (State::Maximized, mode == Mode::Maximized),
                (State::Fullscreen, mode == Mode::Fullscreen),
            ] {
                changed |= if enabled {
                    s.states.set(flag)
                } else {
                    s.states.unset(flag)
                };
            }
            changed
        });
        let mut state = self.state.borrow_mut();
        // State-only transitions also require a configure, even when the
        // output and work area happen to have identical dimensions.
        if self.top.is_initial_configure_sent() && (changed || state.respond_to_mode) {
            state.target = Some((size.w, size.h));
        }
    }
    fn queue(&self, mut event: Input) {
        let surface = self.pointer_surface(&mut event);
        self.events.borrow_mut().push((surface, event));
    }
    pub fn navigation_press(&self, forward: bool) -> NavigationPress {
        let button = if forward { 0x114 } else { 0x113 };
        let surface = self.top.wl_surface().clone();
        self.events
            .borrow_mut()
            .push((surface.clone(), Input::Navigation(button, true)));
        NavigationPress(self.events.clone(), surface, button)
    }

    pub fn scroll(&self, point: crate::geometry::Point, scroll: Scroll) {
        self.queue(Input::Scroll {
            x: point.x,
            y: point.y,
            scroll,
        });
    }

    pub fn key(&self, code: u8, pressed: bool) {
        self.queue(Input::Key(code, pressed));
    }
    pub fn send(&self, event: Event) {
        match event {
            Event::Configure(config) => {
                let size = (config.width as i32, config.height as i32);
                if self.top.is_initial_configure_sent() {
                    self.state.borrow_mut().target = Some(size);
                } else {
                    self.top.with_pending_state(|s| s.size = Some(size.into()));
                    self.top.send_configure();
                }
            }
            Event::Close => self.close("requested"),
            Event::Focus(active) => {
                if !active {
                    self.popups.dismiss();
                }
                self.queue(Input::Focus(active));
                self.top.with_pending_state(|s| {
                    if active {
                        s.states.set(xdg_toplevel::State::Activated);
                    } else {
                        s.states.unset(xdg_toplevel::State::Activated);
                    }
                });
                self.top.send_pending_configure();
            }
            Event::Motion { .. }
            | Event::Button { .. }
            | Event::Scroll { .. }
            | Event::MiddleClick { .. }
            | Event::ContextMenu { .. } => self.queue(Input::Pointer(event)),
            _ => {}
        }
    }

    pub fn update(
        &self,
        frame: &mut Option<Surface>,
        title: &mut String,
        class: &mut Option<String>,
    ) -> io::Result<bool> {
        let mut state = self.state.borrow_mut();
        if !self.top.alive() || state.removed {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let mut changed = false;
        if std::mem::take(&mut state.metadata) {
            with_states(self.top.wl_surface(), |states| {
                if let Some(data) = states.data_map.get::<XdgToplevelSurfaceData>() {
                    let role = data.lock().unwrap();
                    *title = role.title.clone().unwrap_or_else(|| "Application".into());
                    class.clone_from(&role.app_id);
                }
            });
            changed = frame.is_some();
        }
        if state.sample && !state.blocked && (state.mapped || state.buffer.is_some()) {
            if let Some(server) = state.committed_decoration.take() {
                changed |= state.server_decorated != server;
                state.server_decorated = server;
            }
        }
        changed |= state.apply(self.top.wl_surface(), frame)?;
        if state.sample && !state.blocked {
            if let Resize::AwaitSample(ack) = state.resize {
                // A floating client is free to commit a different size.
                // Keep its geometry distinct from the configure it answered.
                tracing::trace!(serial = ?ack.serial, acknowledged = ?ack.size,
                    geometry = ?state.geometry, buffer = ?frame.as_ref().map(|f| f.size),
                    "sampled resize");
                state.resize = Resize::Idle;
            }
        }
        Ok(changed)
    }
}

impl Pending {
    #[cfg(feature = "gbm-backend")]
    fn check_acquire(&mut self, surface: &WlSurface, dma: &mut dma::Dma) {
        self.blocked = match &self.pending_dma {
            Some(lease) => match dma.available(lease) {
                Ok(ready) => !ready,
                Err(_) => {
                    surface.post_error(0u32, "failed acquire fence");
                    true
                }
            },
            None => false,
        };
    }

    fn apply(&mut self, wl_surface: &WlSurface, frame: &mut Option<Surface>) -> io::Result<bool> {
        let mut changed = false;
        if !self.sample || self.blocked {
            return Ok(false);
        }
        // A newer commit can already be in Smithay while its acquire fence
        // keeps the previous image on screen. Sample all surface state here,
        // including commits that only change the input region or size limits.
        if std::mem::take(&mut self.commit_pending) {
            with_states(wl_surface, |states| {
                self.input_region = states
                    .cached_state
                    .get::<SurfaceAttributes>()
                    .current()
                    .input_region
                    .clone();
                let mut cached = states
                    .cached_state
                    .get::<smithay::wayland::shell::xdg::SurfaceCachedState>();
                let xdg = cached.current();
                let geometry = xdg.geometry.map(|g| {
                    Rectangle::new((g.loc.x, g.loc.y).into(), (g.size.w, g.size.h).into())
                });
                let limits = (
                    (xdg.min_size.w, xdg.min_size.h).into(),
                    (xdg.max_size.w, xdg.max_size.h).into(),
                );
                changed |= geometry != self.geometry || self.limits != limits;
                self.geometry = geometry;
                self.limits = limits;
            });
        }
        if let Some(buffer) = self.buffer.take() {
            #[cfg(feature = "gbm-backend")]
            {
                self.active_dma = self.pending_dma.take();
                if let Some(lease) = &self.active_dma {
                    let surface = frame.get_or_insert_with(Default::default);
                    surface.premultiplied = lease.texture.has_alpha();
                    surface.size = lease.texture.size;
                    surface.imported = Some(lease.texture.clone());
                    surface.pixels = Vec::new();
                    // Unique even when a client remaps or GL reuses a name.
                    use std::sync::atomic::{AtomicU64, Ordering};
                    static NEXT_IMPORT: AtomicU64 = AtomicU64::new(1);
                    surface.revision = NEXT_IMPORT.fetch_add(1, Ordering::Relaxed);
                    surface.patch = None;
                    self.mapped = true;
                    return Ok(true);
                }
                if frame.as_ref().is_some_and(|f| f.imported.is_some()) {
                    *frame = None;
                }
            }
            let result = copy_buffer(
                &buffer,
                frame.get_or_insert_with(Default::default),
                self.damage.take(),
                8192,
            );
            buffer.release();
            let Some(bytes) = result else {
                wl_surface.post_error(0u32, "Unsupported SHM buffer");
                return Err(io::ErrorKind::InvalidData.into());
            };
            self.mapped = true;
            self.copied += bytes;
            changed = true;
        }
        Ok(changed)
    }
}

fn copy_buffer(
    buffer: &WlBuffer,
    frame: &mut Surface,
    damage: Option<Rectangle>,
    limit: i32,
) -> Option<u64> {
    with_buffer_contents(buffer, |ptr, len, b| {
        if !matches!(b.format, Format::Xrgb8888 | Format::Argb8888)
            || b.offset < 0
            || b.width <= 0
            || b.height <= 0
            || b.width > limit
            || b.height > limit
            || b.stride < b.width * 4
        {
            return None;
        }
        let (w, h, start, stride) = (
            b.width as usize,
            b.height as usize,
            b.offset as usize,
            b.stride as usize,
        );
        if w * h > 4096 * 2160
            || (h - 1)
                .checked_mul(stride)
                .and_then(|n| n.checked_add(start))
                .and_then(|n| n.checked_add(w * 4))
                .is_none_or(|end| end > len)
        {
            return None;
        }
        let size = (b.width, b.height).into();
        let full = Rectangle::from_size(size);
        let premultiplied = b.format == Format::Argb8888;
        let area = damage
            .filter(|_| frame.size == size && frame.premultiplied == premultiplied)
            .and_then(|rect| rect.intersection(full))
            .unwrap_or(full);
        let x = area.loc.x as usize;
        let width = area.size.w as usize;
        frame.pixels.resize(w * h, 0);
        for y in area.loc.y as usize..(area.loc.y + area.size.h) as usize {
            let row = &mut frame.pixels[y * w + x..y * w + x + width];
            // The pool can change under us. Copy bytes from the checked range
            // without forming references to shared storage or assuming alignment.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    ptr.add(start + y * stride + x * 4),
                    row.as_mut_ptr().cast(),
                    width * 4,
                );
            }
            if !premultiplied {
                for pixel in row {
                    *pixel &= 0x00ff_ffff;
                }
            }
        }
        frame.premultiplied = premultiplied;
        frame.size = size;
        frame.revision = frame.revision.wrapping_add(1);
        frame.patch = (area != full).then_some(area);
        Some(width as u64 * area.size.h as u64 * 4)
    })
    .ok()
    .flatten()
}

// Bound client coordinates before union to avoid overflowing on INT_MAX damage.
// The SHM import above enforces this same per-axis limit.
fn damage_bounds(damage: &[Damage]) -> Option<Rectangle> {
    damage
        .iter()
        .filter_map(|d| {
            let (x, y, w, h) = match d {
                Damage::Surface(r) => (r.loc.x, r.loc.y, r.size.w, r.size.h),
                Damage::Buffer(r) => (r.loc.x, r.loc.y, r.size.w, r.size.h),
            };
            let right = x.saturating_add(w).min(8192);
            let bottom = y.saturating_add(h).min(8192);
            let (x, y) = (x.max(0), y.max(0));
            (right > x && bottom > y)
                .then(|| Rectangle::new((x, y).into(), (right - x, bottom - y).into()))
        })
        .reduce(Rectangle::union)
}

// Cursor surfaces may be committed before wl_pointer.set_cursor. Cache the
// bounded SHM image on its surface, and read the hotspot at selection time.
type CursorPixels = std::sync::Mutex<Option<crate::render::Image>>;

fn cursor_bitmap(surface: &WlSurface) -> Option<(crate::render::Image, crate::geometry::Point)> {
    with_states(surface, |states| {
        let hotspot = states
            .data_map
            .get::<smithay::input::pointer::CursorImageSurfaceData>()?
            .lock()
            .ok()?
            .hotspot;
        let image = states
            .data_map
            .get::<CursorPixels>()?
            .lock()
            .ok()?
            .clone()?;
        Some((
            image,
            (hotspot.x.clamp(-256, 256), hotspot.y.clamp(-256, 256)).into(),
        ))
    })
}

fn cursor_pixels(buffer: &WlBuffer, scale: i32) -> Option<crate::render::Image> {
    let mut frame = Surface::default();
    copy_buffer(buffer, &mut frame, None, 256)?;
    let size = frame.size;
    if scale < 1 || size.w % scale != 0 || size.h % scale != 0 {
        return None;
    }
    let mut bgra = Vec::new();
    for row in frame
        .pixels
        .chunks_exact(size.w as usize)
        .step_by(scale as usize)
    {
        for &pixel in row.iter().step_by(scale as usize) {
            let alpha = if frame.premultiplied { 0 } else { 0xff000000 };
            bgra.extend_from_slice(&(pixel | alpha).to_le_bytes());
        }
    }
    Some(crate::render::Image::new(
        (size.w / scale, size.h / scale).into(),
        bgra,
    ))
}

struct Protocol {
    cursor: smithay::input::pointer::CursorImageStatus,
    cursor_callbacks: Vec<WlCallback>,
    clipboard: clipboard::Clipboard,
    drops: file_drop::Drops,
    dragging: bool,
    destination: Option<receive::Target>,
    dropped: Option<receive::Target>,
    #[cfg(feature = "gbm-backend")]
    dma: Option<dma::Dma>,
    compositor: CompositorState,
    shell: XdgShellState,
    shm: ShmState,
    _presentation: PresentationState,
    seats: SeatState<Self>,
    data: DataDeviceState,
    control: clipboard::Control,
    handle: DisplayHandle,
    seat: Seat<Self>,
    output: Output,
    work: Rectangle,
    last_press: Option<(WlSurface, Serial, Instant)>,
    activation: XdgActivationState,
    activate: Option<WlSurface>,
    views: Vec<View>,
    events: Events,
    commits: u64,
    superseded: u64,
}

impl CompositorHandler for Protocol {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor
    }
    fn client_compositor_state<'a>(&self, c: &'a Client) -> &'a CompositorClientState {
        &c.get_data::<Connection>().unwrap().compositor
    }
    fn commit(&mut self, surface: &WlSurface) {
        self.commits += 1;
        let (buffer, mut callbacks, damage, mut presentation) = with_states(surface, |states| {
            let mut cached = states.cached_state.get::<SurfaceAttributes>();
            let attrs = cached.current();
            let delta = attrs.buffer_delta.take();
            let damage = if attrs.buffer_scale == 1
                && attrs.buffer_transform == Transform::Normal
                && delta.is_none_or(|p| p.x == 0 && p.y == 0)
            {
                damage_bounds(&attrs.damage)
            } else {
                None
            };
            attrs.damage.clear();
            (
                attrs.buffer.take(),
                std::mem::take(&mut attrs.frame_callbacks),
                damage,
                std::mem::take(states.cached_state.get::<Presentations>().current()),
            )
        });
        #[cfg(feature = "gbm-backend")]
        let points = with_states(surface, dma::Points::take);
        let release_unused = |buffer: WlBuffer| {
            #[cfg(feature = "gbm-backend")]
            if points.explicit() {
                return;
            }
            buffer.release();
        };
        // xdg-shell methods lock the surface too. Call them outside with_states.
        let top = self
            .views
            .iter_mut()
            .find(|v| v.top.wl_surface() == surface);
        let (pending, configured) = if let Some(view) = top {
            let configured = !matches!(buffer, Some(BufferAssignment::NewBuffer(_)))
                || view.top.ensure_configured();
            let decoration = view.committed_decoration();
            view.state.borrow_mut().committed_decoration = Some(decoration);
            let pending = view.state.clone();
            if matches!(buffer, Some(BufferAssignment::Removed)) {
                view.popups.dismiss();
                view.state = Default::default();
                view.popups = Default::default();
                self.output.leave(surface);
                view.top.reset_initial_configure_sent();
            }
            (pending, configured)
        } else if let Some((state, role)) = self.views.iter().find_map(|v| v.popups.lookup(surface))
        {
            if !role.is_initial_configure_sent() && buffer.is_none() {
                if role.send_configure().is_err() {
                    role.send_popup_done();
                    return;
                }
                self.output.enter(surface);
            }
            (
                state,
                !matches!(buffer, Some(BufferAssignment::NewBuffer(_))) || role.ensure_configured(),
            )
        } else if let Some(state) = smithay::wayland::compositor::get_parent(surface)
            .and_then(|parent| self.views.iter().find(|v| v.top.wl_surface() == &parent))
            .and_then(|view| view.popups.child(surface))
        {
            (state, true)
        } else {
            let role = smithay::wayland::compositor::get_role(surface);
            if role == Some(smithay::wayland::seat::CURSOR_IMAGE_ROLE) || role.is_none() {
                if let Some(assignment) = &buffer {
                    let scale = with_states(surface, |states| {
                        states
                            .cached_state
                            .get::<SurfaceAttributes>()
                            .current()
                            .buffer_scale
                    });
                    let pixels = match assignment {
                        BufferAssignment::NewBuffer(b) => cursor_pixels(b, scale),
                        BufferAssignment::Removed => None,
                    };
                    with_states(surface, |states| {
                        states
                            .data_map
                            .insert_if_missing_threadsafe(CursorPixels::default);
                        *states
                            .data_map
                            .get::<CursorPixels>()
                            .unwrap()
                            .lock()
                            .unwrap() = pixels;
                    });
                }
                self.cursor_callbacks.append(&mut callbacks);
            }
            if let Some(BufferAssignment::NewBuffer(b)) = buffer {
                release_unused(b);
            }
            return;
        };
        let mut state = pending.borrow_mut();
        state.ready = true;
        state.commit_pending = true;
        state.metadata |= !state.registered;
        state.callbacks.append(&mut callbacks);
        // Unlike wl_surface.frame, feedback belongs to one content update.
        // Smithay sends discarded when an unpresented batch is dropped.
        if buffer.is_some() {
            state.presentation = Presentations::default();
        }
        if configured
            && !matches!(buffer, Some(BufferAssignment::Removed))
            && (buffer.is_some() || state.mapped || state.buffer.is_some())
        {
            state
                .presentation
                .callbacks
                .append(&mut presentation.callbacks);
        }
        if let Some(assignment) = buffer {
            // Damage is relative to the preceding commit. If it was skipped,
            // refresh the entire attachment to avoid stale pixels.
            state.damage = if state.buffer.is_some() { None } else { damage };
            self.superseded += u64::from(state.buffer.is_some());
            state.release();
            match assignment {
                BufferAssignment::NewBuffer(b) => {
                    if configured {
                        #[cfg(feature = "gbm-backend")]
                        if let Some(texture) = self.dma.as_ref().and_then(|d| d.textures.get(&b)) {
                            match dma::Lease::new(texture.clone(), b.clone(), points) {
                                Ok(lease) => state.pending_dma = Some(lease),
                                Err(_) => {
                                    surface.post_error(0u32, "invalid acquire fence");
                                    return;
                                }
                            }
                        }
                        if let Resize::AwaitBuffer(ack) = state.resize {
                            state.resize = Resize::AwaitSample(ack);
                        }
                        state.removed = false;
                        state.buffer = Some(b);
                    } else {
                        release_unused(b);
                    }
                }
                BufferAssignment::Removed => {
                    state.removed = true;
                }
            }
        }
    }
}
impl Protocol {
    fn release_keys(&mut self, time: u32) {
        let keyboard = self.seat.get_keyboard().unwrap();
        for key in keyboard.pressed_keys() {
            keyboard.input::<(), _>(
                self,
                key,
                KeyState::Released,
                SERIAL_COUNTER.next_serial(),
                time,
                |_, _, _| FilterResult::Forward,
            );
        }
    }

    fn request_mode(&self, top: ToplevelSurface, update: impl FnOnce(&mut ModeRequest)) {
        if let Some(view) = self.views.iter().find(|view| view.top == top) {
            update(&mut view.state.borrow_mut().mode);
        }
    }
    fn request(&self, top: ToplevelSurface, action: crate::peer::Action) {
        if let Some(view) = self.views.iter().find(|view| view.top == top) {
            view.state.borrow_mut().action = Some(action);
        }
    }
}

impl Protocol {
    fn owns_pointer_grab(&self, top: &ToplevelSurface, seat: &WlSeat, serial: Serial) -> bool {
        Seat::<Self>::from_resource(seat) == Some(self.seat.clone())
            && self.seat.get_pointer().is_some_and(|p| {
                p.has_grab(serial) && p.current_focus().as_ref() == Some(top.wl_surface())
            })
    }
}

impl XdgShellHandler for Protocol {
    fn resize_request(
        &mut self,
        top: ToplevelSurface,
        seat: WlSeat,
        serial: Serial,
        edge: xdg_toplevel::ResizeEdge,
    ) {
        if self.owns_pointer_grab(&top, &seat, serial) {
            if let Some(edges) = crate::windows::Edges::from_wayland(edge) {
                self.request(top, crate::peer::Action::Resize(edges));
            }
        }
    }
    fn move_request(&mut self, top: ToplevelSurface, seat: WlSeat, serial: Serial) {
        if self.owns_pointer_grab(&top, &seat, serial) {
            self.request(
                top,
                crate::peer::Action::Window(senin_display::WindowAction::Move),
            );
        }
    }
    fn maximize_request(&mut self, top: ToplevelSurface) {
        self.request_mode(top, |mode| mode.maximized = Some(true));
    }
    fn unmaximize_request(&mut self, top: ToplevelSurface) {
        self.request_mode(top, |mode| mode.maximized = Some(false));
    }
    fn fullscreen_request(&mut self, top: ToplevelSurface, _: Option<WlOutput>) {
        self.request_mode(top, |mode| mode.fullscreen = Some(true));
    }
    fn unfullscreen_request(&mut self, top: ToplevelSurface) {
        self.request_mode(top, |mode| mode.fullscreen = Some(false));
    }
    fn minimize_request(&mut self, top: ToplevelSurface) {
        self.request(
            top,
            crate::peer::Action::Window(senin_display::WindowAction::Minimize),
        );
    }
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.shell
    }
    fn new_toplevel(&mut self, top: ToplevelSurface) {
        self.views.push(View {
            pointer: self.seat.get_pointer().unwrap(),
            top,
            popups: Default::default(),
            state: Default::default(),
            events: self.events.clone(),
        });
    }
    fn ack_configure(&mut self, surface: WlSurface, config: Configure) {
        let Configure::Toplevel(config) = config else {
            return;
        };
        if let Some(view) = self
            .views
            .iter()
            .find(|view| view.top.wl_surface() == &surface)
        {
            let mut state = view.state.borrow_mut();
            if let Resize::AwaitAck(request) = state.resize {
                if config.serial.is_no_older_than(&request.serial) {
                    // A later state-only configure may supersede this request.
                    state.resize = Resize::AwaitBuffer(ResizeConfigure {
                        serial: config.serial,
                        size: config
                            .state
                            .size
                            .map_or(request.size, |s| (s.w, s.h).into()),
                    });
                }
            }
        }
    }
    fn title_changed(&mut self, top: ToplevelSurface) {
        if let Some(view) = self.views.iter().find(|v| v.top == top) {
            view.state.borrow_mut().metadata = true;
        }
    }
    fn app_id_changed(&mut self, top: ToplevelSurface) {
        self.refresh_decoration(&top);
        self.title_changed(top);
    }
    fn new_popup(&mut self, role: PopupSurface, positioner: PositionerState) {
        self.place_popup(role, positioner, None);
    }
    fn grab(&mut self, role: PopupSurface, seat: WlSeat, serial: Serial) {
        let focused = self.seat.get_keyboard().and_then(|k| k.current_focus());
        let valid_seat = Seat::<Self>::from_resource(&seat) == Some(self.seat.clone());
        for v in &self.views {
            let valid = valid_seat
                && focused.as_ref() == Some(v.top.wl_surface())
                && self.last_press.as_ref().is_some_and(|(source, press, _)| {
                    *press == serial
                        && (source == v.top.wl_surface() || v.popups.lookup(source).is_some())
                });
            if v.popups.grab(&role, valid) {
                break;
            }
        }
    }
    fn reposition_request(&mut self, role: PopupSurface, positioner: PositionerState, token: u32) {
        self.place_popup(role, positioner, Some(token));
    }
}
impl XdgActivationHandler for Protocol {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.activation
    }

    fn token_created(&mut self, _: XdgActivationToken, data: XdgActivationTokenData) -> bool {
        self.activation
            .retain_tokens(|_, d| d.timestamp.elapsed().as_secs() < 5);
        let Some((source, serial, when)) = &self.last_press else {
            return false;
        };
        let Some(focus) = self.seat.get_keyboard().and_then(|k| k.current_focus()) else {
            return false;
        };
        // A focused app can delegate one recent user action to another
        // process. Some toolkits omit the optional surface and serial.
        when.elapsed().as_secs() < 3
            && source.id().same_client_as(&focus.id())
            && focus
                .client()
                .is_some_and(|c| Some(c.id()) == data.client_id)
            && data
                .surface
                .as_ref()
                .is_none_or(|s| s.id().same_client_as(&focus.id()))
            && data.serial.as_ref().is_none_or(|(s, seat)| {
                *s == *serial && Seat::<Self>::from_resource(seat) == Some(self.seat.clone())
            })
            && self.activation.tokens().count() < 64
    }

    fn request_activation(
        &mut self,
        token: XdgActivationToken,
        data: XdgActivationTokenData,
        target: WlSurface,
    ) {
        if self.activation.remove_token(&token) && data.timestamp.elapsed().as_secs() < 5 {
            self.activate = Some(target);
        }
    }
}
delegate_xdg_activation!(Protocol);

impl OutputHandler for Protocol {}
impl ShmHandler for Protocol {
    fn shm_state(&self) -> &ShmState {
        &self.shm
    }
}
impl BufferHandler for Protocol {
    fn buffer_destroyed(&mut self, _buffer: &WlBuffer) {
        #[cfg(feature = "gbm-backend")]
        if let Some(dma) = &mut self.dma {
            dma.textures.remove(_buffer);
        }
    }
}
impl DataDeviceHandler for Protocol {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data
    }
}
impl ClientDndGrabHandler for Protocol {
    fn started(
        &mut self,
        source: Option<smithay::reexports::wayland_server::protocol::wl_data_source::WlDataSource>,
        _: Option<WlSurface>,
        _: Seat<Self>,
    ) {
        self.dragging = source.is_some();
        self.destination = None;
    }
    fn dropped(&mut self, _: Option<WlSurface>, validated: bool, _: Seat<Self>) {
        if self.dragging && validated {
            self.dropped = self.destination.take();
        }
        self.dragging = false;
    }
}
impl ServerDndGrabHandler for Protocol {
    fn send(&mut self, _: String, _: std::os::fd::OwnedFd, _: Seat<Self>) {}
}
delegate_data_device!(Protocol);
impl smithay::wayland::tablet_manager::TabletSeatHandler for Protocol {}
smithay::delegate_cursor_shape!(Protocol);
// Keep libinput's native sign and fractional detents. Smithay emits
// axis_discrete for pointer versions 5–7 and axis_value120 from version 8.
fn scroll_frame(time: u32, scroll: Scroll) -> AxisFrame {
    let frame = AxisFrame::new(time);
    match scroll {
        Scroll::Wheel {
            horizontal,
            vertical,
        } => {
            let mut frame = frame.source(AxisSource::Wheel);
            for (axis, units) in [(Axis::Horizontal, horizontal), (Axis::Vertical, vertical)] {
                if units != 0 {
                    frame = frame.v120(axis, units).value(axis, f64::from(units) / 8.);
                }
            }
            frame
        }
        #[cfg(any(feature = "drm-backend", test))]
        Scroll::Finger {
            horizontal,
            vertical,
        }
        | Scroll::Continuous {
            horizontal,
            vertical,
        } => {
            let mut frame = frame.source(if matches!(scroll, Scroll::Finger { .. }) {
                AxisSource::Finger
            } else {
                AxisSource::Continuous
            });
            for (axis, value) in [(Axis::Horizontal, horizontal), (Axis::Vertical, vertical)] {
                frame = match value {
                    Some(0.) => frame.stop(axis),
                    Some(distance) => frame.value(axis, distance),
                    None => frame,
                };
            }
            frame
        }
    }
}

#[test]
fn wheel_direction_matches_native_clients() {
    for (steps, distance) in [(-120, -15.), (240, 30.), (30, 3.75)] {
        let frame = scroll_frame(
            1,
            Scroll::Wheel {
                horizontal: 0,
                vertical: steps,
            },
        );
        assert!(matches!(frame.source, Some(AxisSource::Wheel)));
        assert_eq!(frame.axis, (0., distance));
        assert_eq!(frame.v120, Some((0, steps)));
    }
}

impl SeatHandler for Protocol {
    fn cursor_image(&mut self, _: &Seat<Self>, image: smithay::input::pointer::CursorImageStatus) {
        self.cursor = image;
    }
    fn focus_changed(&mut self, seat: &Seat<Self>, focus: Option<&WlSurface>) {
        set_data_device_focus(&self.handle, seat, focus.and_then(Resource::client));
    }
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;
    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seats
    }
}
delegate_compositor!(Protocol);
delegate_shm!(Protocol);
smithay::delegate_presentation!(Protocol);
delegate_xdg_shell!(Protocol);
delegate_seat!(Protocol);
delegate_output!(Protocol);

pub(crate) struct Server {
    pub name: String,
    pub sampled: bool,
    submitted: Presentations,
    socket: ListeningSocket,
    display: Display<Protocol>,
    protocol: Protocol,
    receiver: receive::Receiver,
}
impl Server {
    pub fn new(size: Size, hz: u16) -> Result<Self, Error> {
        let name = format!("wayland-senin-{}", std::process::id());
        let socket = ListeningSocket::bind(&name)?;
        Self::bind(name, socket, size, hz)
    }
    fn bind(name: String, socket: ListeningSocket, size: Size, hz: u16) -> Result<Self, Error> {
        let mut display = Display::new()?;
        let dh = display.handle();
        smithay::wayland::shell::xdg::decoration::XdgDecorationState::new::<Protocol>(&dh);
        let mut seats = SeatState::new();
        let mut seat = seats.new_wl_seat(&dh, "seat0");
        seat.add_pointer();
        seat.add_keyboard(Default::default(), 400, 30)?;
        let output = Output::new(
            "Senin-1".into(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "Senin".into(),
                model: "Preview".into(),
            },
        );
        let mode = Mode {
            size: (size.w, size.h).into(),
            refresh: i32::from(hz) * 1000,
        };
        output.change_current_state(Some(mode), None, None, Some((0, 0).into()));
        output.set_preferred(mode);
        output.create_global::<Protocol>(&dh);
        smithay::wayland::cursor_shape::CursorShapeManagerState::new::<Protocol>(&dh);
        let mut protocol = Protocol {
            cursor: smithay::input::pointer::CursorImageStatus::default_named(),
            cursor_callbacks: Vec::new(),
            clipboard: Default::default(),
            drops: Default::default(),
            dragging: false,
            destination: None,
            dropped: None,
            #[cfg(feature = "gbm-backend")]
            dma: None,
            compositor: CompositorState::new::<Protocol>(&dh),
            shell: XdgShellState::new::<Protocol>(&dh),
            shm: ShmState::new::<Protocol>(&dh, vec![]),
            _presentation: PresentationState::new::<Protocol>(&dh, libc::CLOCK_MONOTONIC as u32),
            seats,
            data: DataDeviceState::new::<Protocol>(&dh),
            control: clipboard::Control::new(&dh),
            handle: dh.clone(),
            seat,
            output,
            work: Rectangle::from_size(size),
            last_press: None,
            activation: XdgActivationState::new::<Protocol>(&dh),
            activate: None,
            views: Vec::new(),
            events: Default::default(),
            commits: 0,
            superseded: 0,
        };
        let receiver = receive::Receiver::new(&mut display, &mut protocol)?;
        Ok(Self {
            receiver,
            name,
            sampled: false,
            submitted: Presentations::default(),
            socket,
            display,
            protocol,
        })
    }
    pub fn poll_fds<'a>(&'a self, sources: &mut Vec<PollFd<'a>>) {
        self.receiver.poll_fds(sources);
        self.protocol.clipboard.poll_fds(sources);
        #[cfg(feature = "gbm-backend")]
        if let Some(dma) = &self.protocol.dma {
            dma.poll_fds(sources);
        }
        sources.push(PollFd::new(&self.socket, PollFlags::IN));
        sources.push(PollFd::new(&self.display, PollFlags::IN));
    }
    pub fn dispatch(&mut self, desktop: &mut Desktop, sample: bool) -> Result<(), Error> {
        #[cfg(feature = "gbm-backend")]
        if let Some(dma) = &mut self.protocol.dma {
            dma.retire()?;
        }
        #[cfg(feature = "gbm-backend")]
        let sample = sample && !self.gpu_busy();
        self.sampled = sample;
        for _ in 0..12 {
            let Some(stream) = self.socket.accept()? else {
                break;
            };
            let control = clipboard::terminal_peer(&stream);
            let pid = rustix::net::sockopt::socket_peercred(&stream)
                .map_or(0, |p| p.pid.as_raw_nonzero().get());
            let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok();
            let xwayland = exe.as_deref().is_some_and(|path| {
                path.ends_with("xwayland-satellite") || path.ends_with("Xwayland")
            });
            self.display.handle().insert_client(
                stream,
                Arc::new(Connection {
                    control,
                    pid,
                    xwayland,
                    #[cfg(feature = "gbm-backend")]
                    brave: exe.as_deref().is_some_and(dma::brave_executable),
                    ..Default::default()
                }),
            )?;
        }
        let mode = Mode {
            size: (desktop.output.w, desktop.output.h).into(),
            refresh: i32::from(desktop.refresh_hz) * 1000,
        };
        let output = &self.protocol.output;
        if mode.refresh > 0 && output.current_mode() != Some(mode) {
            output.set_preferred(mode);
            output.change_current_state(Some(mode), None, None, None);
        }
        self.protocol.work = desktop.popup_area();
        self.receiver
            .dispatch(desktop, self.protocol.dropped.take())?;
        self.display.dispatch_clients(&mut self.protocol)?;
        if let Some(target) = self.protocol.activate.take() {
            desktop.activate_wayland(|view| view.top.wl_surface() == &target);
        }
        use smithay::input::pointer::CursorImageStatus;
        let focus = self
            .protocol
            .seat
            .get_pointer()
            .and_then(|p| p.current_focus());
        let mut bitmap = None;
        let locked = self
            .protocol
            .sync_constraint(desktop.allows_pointer_capture());
        let cursor = match (&self.protocol.cursor, focus) {
            _ if locked => None,
            (_, None) => Some("default"),
            (CursorImageStatus::Hidden, _) => None,
            (CursorImageStatus::Named(icon), _) => Some(icon.name()),
            (CursorImageStatus::Surface(surface), Some(target)) => {
                if surface.is_alive() && surface.client() == target.client() {
                    bitmap = cursor_bitmap(surface);
                }
                Some("default")
            }
        };
        let key = |bitmap: &Option<(crate::render::Image, crate::geometry::Point)>| {
            bitmap.as_ref().map(|(image, hotspot)| (image.id, *hotspot))
        };
        if desktop.cursor_name != cursor || key(&desktop.cursor_bitmap) != key(&bitmap) {
            desktop.cursor_name = cursor;
            desktop.cursor_bitmap = bitmap;
            desktop.redraw = true;
        }
        desktop.traffic.wayland_commits += std::mem::take(&mut self.protocol.commits);
        desktop.traffic.superseded += std::mem::take(&mut self.protocol.superseded);
        self.protocol.views.retain(|v| v.top.alive());
        for v in &self.protocol.views {
            let mut state = v.state.borrow_mut();

            if state.ready && !state.registered {
                if desktop.add_peer(Peer::wayland(v.clone())) {
                    state.registered = true;
                    self.protocol.output.enter(v.top.wl_surface());
                } else {
                    v.close("capacity");
                    state.ready = false;
                }
            }
            // Keep at most one fresh preview per second. Protocol dispatch,
            // close requests and superseded buffer release continue normally.
            // Throttle the entire surface tree, including video subsurfaces.
            if state
                .minimized_at
                .is_some_and(|last| last.elapsed() < std::time::Duration::from_secs(1))
            {
                state.sample = false;
                continue;
            }
            #[cfg(feature = "gbm-backend")]
            if let Some(dma) = &mut self.protocol.dma {
                state.check_acquire(v.top.wl_surface(), dma);
                v.popups.check_acquires(&mut state, dma);
            }
            Self::prepare(&mut state, sample, desktop);
            let parent_blocked = state.blocked;
            drop(state);
            v.popups.update(desktop, sample, parent_blocked);
        }
        Ok(())
    }
    fn prepare(state: &mut Pending, sample: bool, desktop: &mut Desktop) {
        #[cfg(feature = "gbm-backend")]
        if sample && !state.blocked && state.pending_dma.is_some() {
            desktop.traffic.dma_frames += 1;
        }
        state.sample = sample;
        desktop.redraw |= state.registered
            && !state.blocked
            && (state.buffer.is_some()
                || (!sample && state.commit_pending)
                || (state.target.is_some() && !matches!(state.resize, Resize::AwaitAck(_)))
                || (state.mapped
                    && (!state.callbacks.is_empty()
                        || !state.presentation.callbacks.is_empty()
                        || state
                            .committed_decoration
                            .is_some_and(|mode| mode != state.server_decorated))));
    }
    // Give clients a chance to process input while this frame is drawn.
    // Input can arrive even when there is no frame to draw.
    pub fn flush_input(&mut self) -> Result<(), Error> {
        let input = !self.protocol.events.borrow().is_empty();
        if input {
            self.send_input();
        }
        // Between frames, give the client the rest of the interval to render
        // a new size. Only start from Idle so further motion coalesces until
        // the next sample. Frame callbacks still wait for begin_frame.
        let mut configured = false;
        if !self.sampled {
            for view in &self.protocol.views {
                let mut state = view.state.borrow_mut();
                if state.interactive
                    && state.mapped
                    && !state.blocked
                    && matches!(state.resize, Resize::Idle)
                {
                    configured |= view.configure_target(&mut state);
                }
            }
        }
        if input || configured {
            self.display.flush_clients()?;
        }
        Ok(())
    }

    pub fn pause_input(&mut self) -> Result<(), Error> {
        self.submitted = Presentations::default();
        // A release can occur on another VT or in the isolated lock prompt.
        // Drain queued presses first, then release the keys Smithay actually
        // forwarded. A cancelled drag must not drop on the last Files target.
        self.protocol.destination = None;
        self.protocol.dragging = false;
        self.send_input();
        self.protocol.release_keys(relative::time_ms());
        self.protocol.sync_constraint(false);
        self.protocol.last_press = None;
        self.display.flush_clients()?;
        Ok(())
    }

    fn send_input(&mut self) {
        let time = relative::time_ms();
        let p = &mut self.protocol;
        let events = std::mem::take(&mut *p.events.borrow_mut());
        let keyboard = p.seat.get_keyboard().unwrap();
        if let Some(pointer) = p.seat.get_pointer() {
            let mut events = events.into_iter().peekable();
            let mut paired_motion = false;
            while let Some((surface, input)) = events.next() {
                let has_delta = std::mem::take(&mut paired_motion);
                let event = match input {
                    Input::Relative(event) => {
                        if pointer.current_focus().as_ref() == Some(&surface)
                            && keyboard.current_focus().as_ref() == Some(&surface)
                        {
                            // Xwayland uses one relative device only when both parts
                            // of the same sample arrive before wl_pointer.frame. A
                            // separate absolute device can poison SDL's axis cache.
                            paired_motion = matches!(
                                events.peek(),
                                Some((target, Input::Pointer(Event::Motion { x, y })))
                                    if target == &surface && *x >= 0 && *y >= 0
                            );
                            pointer.relative_motion(p, Some((surface, (0., 0.).into())), &event);
                            if !paired_motion {
                                pointer.frame(p);
                            }
                        }
                        continue;
                    }
                    Input::Focus(active) => {
                        if !active {
                            if keyboard.current_focus() != Some(surface.clone()) {
                                continue;
                            }
                            p.sync_constraint(false);
                            p.release_keys(time);
                        }
                        keyboard.set_focus(
                            p,
                            active.then_some(surface),
                            SERIAL_COUNTER.next_serial(),
                        );
                        continue;
                    }
                    Input::Key(code, pressed) => {
                        // XKB Escape is evdev KEY_ESC plus eight.
                        if p.dragging && code == 9 && pressed {
                            p.dragging = false;
                            p.destination = None;
                            pointer.motion(
                                p,
                                None,
                                &MotionEvent {
                                    location: pointer.current_location(),
                                    serial: SERIAL_COUNTER.next_serial(),
                                    time,
                                },
                            );
                        }
                        let code = u32::from(code).into();
                        if keyboard.current_focus().as_ref() == Some(&surface)
                            && keyboard.pressed_keys().contains(&code) != pressed
                        {
                            let serial = SERIAL_COUNTER.next_serial();
                            if pressed {
                                p.last_press = Some((surface, serial, Instant::now()));
                            }
                            keyboard.input::<(), _>(
                                p,
                                code,
                                if pressed {
                                    KeyState::Pressed
                                } else {
                                    KeyState::Released
                                },
                                serial,
                                time,
                                |_, _, _| FilterResult::Forward,
                            );
                        }
                        continue;
                    }
                    Input::Scroll { x, y, scroll } => {
                        // A window or popup can move under a stationary mouse.
                        let location = (f64::from(x), f64::from(y)).into();
                        if pointer.current_focus().as_ref() != Some(&surface)
                            || (pointer.current_location() != location
                                && !relative::locked(&pointer, &surface))
                        {
                            relative::pair_reposition(p, &pointer, &surface);
                            pointer.motion(
                                p,
                                Some((surface, (0., 0.).into())),
                                &MotionEvent {
                                    location,
                                    serial: SERIAL_COUNTER.next_serial(),
                                    time,
                                },
                            );
                            pointer.frame(p);
                        }
                        pointer.axis(p, scroll_frame(time, scroll));
                        pointer.frame(p);
                        continue;
                    }
                    Input::Navigation(button, pressed) => {
                        pointer.button(
                            p,
                            &ButtonEvent {
                                button,
                                state: if pressed {
                                    ButtonState::Pressed
                                } else {
                                    ButtonState::Released
                                },
                                serial: SERIAL_COUNTER.next_serial(),
                                time,
                            },
                        );
                        pointer.frame(p);
                        continue;
                    }
                    Input::Pointer(event) => event,
                };
                match event {
                    Event::Motion { x, y }
                    | Event::Button { x, y, .. }
                    | Event::MiddleClick { x, y }
                    | Event::ContextMenu { x, y } => {
                        let focus = if p.dragging && p.destination.is_some() {
                            Some((self.receiver.surface.clone(), (0., 0.).into()))
                        } else {
                            (x >= 0 && y >= 0).then_some((surface.clone(), (0., 0.).into()))
                        };
                        // A click at the current position must not generate a
                        // standalone absolute sample before or during capture.
                        let location = (f64::from(x), f64::from(y)).into();
                        if focus.as_ref().is_none_or(|(target, _)| {
                            pointer.current_focus().as_ref() != Some(target)
                                || (!relative::locked(&pointer, target)
                                    && pointer.current_location() != location)
                        }) {
                            if !has_delta {
                                if let Some((target, _)) = &focus {
                                    relative::pair_reposition(p, &pointer, target);
                                }
                            }
                            pointer.motion(
                                p,
                                focus,
                                &MotionEvent {
                                    location,
                                    serial: SERIAL_COUNTER.next_serial(),
                                    time,
                                },
                            );
                        }
                        let mut send_button = |button, pressed| {
                            let serial = SERIAL_COUNTER.next_serial();
                            if pressed {
                                p.last_press = Some((surface.clone(), serial, Instant::now()));
                            }
                            pointer.button(
                                p,
                                &ButtonEvent {
                                    button,
                                    state: if pressed {
                                        ButtonState::Pressed
                                    } else {
                                        ButtonState::Released
                                    },
                                    serial,
                                    time,
                                },
                            );
                        };
                        match event {
                            Event::MiddleClick { .. } => {
                                send_button(0x112, true);
                                send_button(0x112, false);
                            }
                            Event::ContextMenu { .. } => {
                                send_button(0x111, true);
                                send_button(0x111, false);
                            }
                            Event::Button { pressed, .. } => send_button(0x110, pressed),
                            _ => {}
                        }
                    }
                    Event::Scroll { lines } => pointer.axis(
                        p,
                        AxisFrame::new(time).value(
                            smithay::backend::input::Axis::Vertical,
                            -f64::from(lines) * 15.0,
                        ),
                    ),
                    _ => {}
                }
                pointer.frame(p);
            }
        }
    }

    // Once the current buffers have been sampled, let clients prepare the
    // next frame in parallel with composition. A frame callback never grants
    // permission to reuse a buffer. GPU leases retire only after submission.
    pub fn begin_frame(&mut self) -> Result<FrameFeedback, Error> {
        let mut feedback = FrameFeedback::default();
        debug_assert!(self.sampled);
        let time = relative::time_ms();
        let p = &mut self.protocol;
        for callback in p.cursor_callbacks.drain(..) {
            callback.done(time);
        }
        for v in &p.views {
            let mut state = v.state.borrow_mut();
            if !state.sample {
                continue;
            }
            if let Some(last) = &mut state.minimized_at {
                *last = Instant::now();
            }
            v.popups
                .send_frame_callbacks(time, &mut feedback, &mut self.submitted);
            if matches!(state.resize, Resize::AwaitAck(_)) {
                feedback.waiting_ack += 1;
            } else {
                v.configure_target(&mut state);
            }
            state.send_callbacks(time, &mut feedback, &mut self.submitted);
        }
        self.display.flush_clients()?;
        Ok(feedback)
    }

    // The backend accepts one frame at a time. Keep presentation feedback
    // separate from callbacks that let clients start rendering the next frame.
    pub fn finish_presentation(&mut self, host: &mut dyn crate::backend::Backend) {
        use smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::Kind;
        if self.submitted.callbacks.is_empty() || !host.can_present() {
            return;
        }
        let Some(stamp) = host.take_presentation() else {
            self.submitted = Presentations::default();
            return;
        };
        let refresh = Refresh::fixed(std::time::Duration::from_secs_f64(
            1.0 / f64::from(host.refresh_hz().max(1)),
        ));
        let flags = if stamp.vsync {
            Kind::Vsync
        } else {
            Kind::empty()
        };
        for callback in self.submitted.callbacks.drain(..) {
            callback.presented(
                &self.protocol.output,
                stamp.timestamp,
                refresh,
                stamp.sequence,
                flags,
            );
        }
    }

    pub fn flush(&mut self, painted: bool) -> Result<(), Error> {
        if !self.protocol.events.borrow().is_empty() {
            self.send_input();
        }
        #[cfg(feature = "gbm-backend")]
        if painted {
            let p = &mut self.protocol;
            if let Some(dma) = &mut p.dma {
                let mut leases = Vec::new();
                for v in &p.views {
                    leases.extend(v.state.borrow().active_dma.clone());
                    v.popups.leases(&mut leases);
                }
                dma.submitted(leases)?;
            }
        }
        #[cfg(not(feature = "gbm-backend"))]
        let _ = painted;
        Ok(self.display.flush_clients()?)
    }
    pub fn popup_count(&self) -> usize {
        self.protocol
            .views
            .iter()
            .map(|view| view.popups.mapped())
            .sum()
    }
    pub fn collect_bytes(&self) -> u64 {
        self.protocol
            .views
            .iter()
            .map(|v| std::mem::take(&mut v.state.borrow_mut().copied) + v.popups.collect_bytes())
            .sum()
    }
}

#[cfg(test)]
pub(crate) mod tests;
