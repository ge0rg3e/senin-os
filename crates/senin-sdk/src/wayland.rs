use super::{Event, Input, Result, Ui};
use senin_ui::{Fonts, Pixmap};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm, delegate_xdg_shell, delegate_xdg_window,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        xdg::{
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
            XdgShell,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{
        wl_keyboard::WlKeyboard,
        wl_output::{Transform, WlOutput},
        wl_pointer::WlPointer,
        wl_seat::WlSeat,
        wl_shm::Format,
        wl_surface::WlSurface,
    },
    Connection, Proxy, QueueHandle,
};

struct Client {
    registry: RegistryState,
    outputs: OutputState,
    seats: SeatState,
    shm: Shm,
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
    size: (u32, u32),
    configured: bool,
    dirty: bool,
    closed: bool,
    events: Vec<Event>,
}

pub(super) fn run<S>(id: &str, title: &str, mut state: S, view: impl Fn(&S, &mut Ui<S>)) -> Result {
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Client>(&conn)?;
    let q = queue.handle();
    let compositor = CompositorState::bind(&globals, &q)?;
    let shell = XdgShell::bind(&globals, &q)?;
    let window = shell.create_window(
        compositor.create_surface(&q),
        WindowDecorations::RequestServer,
        &q,
    );
    window.set_title(title);
    window.set_app_id(id);

    let mut client = Client {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &q),
        seats: SeatState::new(&globals, &q),
        shm: Shm::bind(&globals, &q)?,
        pointer: None,
        keyboard: None,
        size: (480, 320),
        configured: false,
        dirty: false,
        closed: false,
        events: vec![],
    };
    let fonts = Fonts::load()?;
    let mut pool = SlotPool::new(480 * 320 * 4, &client.shm)?;
    let mut input = Input::default();
    let mut ui = Ui::new(client.size.0);
    view(&state, &mut ui);
    window.set_min_size(Some((240, ui.y as u32 + 10)));
    window.commit();
    loop {
        queue.blocking_dispatch(&mut client)?;
        if client.closed {
            return Ok(());
        }
        if !client.configured {
            continue;
        }
        let (w, h) = client.size;
        if client.dirty {
            ui = Ui::new(w);
            view(&state, &mut ui);
        }
        let before = input;
        for event in client.events.drain(..) {
            if let Some(i) = input.handle(event, &ui) {
                if let Some(action) = ui.actions.get(i) {
                    action(&mut state);
                    ui = Ui::new(w);
                    view(&state, &mut ui);
                    input.focus = input.focus.filter(|&i| i < ui.actions.len());
                    client.dirty = true;
                }
            }
        }
        if !client.dirty && input == before {
            continue;
        }
        client.dirty = false;
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 4096 * 8192 {
            return Err("unsupported window dimensions".into());
        }
        window.set_min_size(Some((240, ui.y as u32 + 10)));
        let pixels = ui.draw(
            Pixmap::new(w, h).ok_or("invalid surface dimensions")?,
            &fonts,
            &input,
        );
        let (buffer, data) =
            pool.create_buffer(w as i32, h as i32, w as i32 * 4, Format::Xrgb8888)?;
        for (src, dst) in pixels.data().chunks_exact(4).zip(data.chunks_exact_mut(4)) {
            dst.copy_from_slice(&u32::from_be_bytes([255, src[0], src[1], src[2]]).to_ne_bytes());
        }
        let surface = window.wl_surface();
        buffer.attach_to(surface)?;
        surface.damage(0, 0, w as i32, h as i32);
        window.commit();
    }
}

type Q = QueueHandle<Client>;
impl WindowHandler for Client {
    fn request_close(&mut self, _: &Connection, _: &Q, _: &Window) {
        self.closed = true;
    }
    fn configure(&mut self, _: &Connection, _: &Q, _: &Window, c: WindowConfigure, _: u32) {
        if let Some(w) = c.new_size.0 {
            self.size.0 = w.get();
        }
        if let Some(h) = c.new_size.1 {
            self.size.1 = h.get();
        }
        self.configured = true;
        self.dirty = true;
    }
}

impl PointerHandler for Client {
    fn pointer_frame(&mut self, _: &Connection, _: &Q, _: &WlPointer, events: &[PointerEvent]) {
        use PointerEventKind::*;
        for e in events {
            let motion = Event::Motion(e.position.0 as f32, e.position.1 as f32);
            match e.kind {
                Enter { .. } | Motion { .. } => self.events.push(motion),
                Leave { .. } => self.events.push(Event::Leave),
                Press { button: 0x110, .. } => self.events.extend([motion, Event::Down]),
                Release { button: 0x110, .. } => self.events.extend([motion, Event::Up]),
                _ => {}
            }
        }
    }
}

impl KeyboardHandler for Client {
    fn press_key(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, _: u32, e: KeyEvent) {
        match e.keysym {
            Keysym::Tab => self.events.push(Event::Next(false)),
            Keysym::ISO_Left_Tab => self.events.push(Event::Next(true)),
            Keysym::Return | Keysym::KP_Enter | Keysym::space => self.events.push(Event::Activate),
            _ => {}
        }
    }
    fn leave(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, _: &WlSurface, _: u32) {
        self.events.push(Event::Blur);
    }
    fn enter(
        &mut self,
        _: &Connection,
        _: &Q,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }
    fn release_key(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, _: u32, _: KeyEvent) {}
    fn repeat_key(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, _: u32, _: KeyEvent) {}
    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &Q,
        _: &WlKeyboard,
        _: u32,
        _: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
    }
}

impl SeatHandler for Client {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }
    fn new_seat(&mut self, _: &Connection, _: &Q, _: WlSeat) {}
    fn remove_seat(&mut self, _: &Connection, _: &Q, _: WlSeat) {}
    fn new_capability(&mut self, _: &Connection, q: &Q, seat: WlSeat, c: Capability) {
        match c {
            Capability::Pointer if self.pointer.is_none() => {
                self.pointer = self.seats.get_pointer(q, &seat).ok()
            }
            Capability::Keyboard if self.keyboard.is_none() => {
                self.keyboard = self.seats.get_keyboard(q, &seat, None).ok()
            }
            _ => {}
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &Q, _: WlSeat, c: Capability) {
        match c {
            Capability::Pointer => {
                if let Some(p) = self.pointer.take() {
                    if p.version() >= 3 {
                        p.release();
                    }
                    self.events.push(Event::Leave);
                }
            }
            Capability::Keyboard => {
                if let Some(k) = self.keyboard.take() {
                    if k.version() >= 3 {
                        k.release();
                    }
                    self.events.push(Event::Blur);
                }
            }
            _ => {}
        }
    }
}

impl CompositorHandler for Client {
    fn frame(&mut self, _: &Connection, _: &Q, _: &WlSurface, _: u32) {}
    fn scale_factor_changed(&mut self, _: &Connection, _: &Q, _: &WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &Q, _: &WlSurface, _: Transform) {}
    fn surface_enter(&mut self, _: &Connection, _: &Q, _: &WlSurface, _: &WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &Q, _: &WlSurface, _: &WlOutput) {}
}
impl OutputHandler for Client {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &Q, _: WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &Q, _: WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &Q, _: WlOutput) {}
}
impl ShmHandler for Client {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}
impl ProvidesRegistryState for Client {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}
delegate_compositor!(Client);
delegate_output!(Client);
delegate_shm!(Client);
delegate_seat!(Client);
delegate_keyboard!(Client);
delegate_pointer!(Client);
delegate_xdg_shell!(Client);
delegate_xdg_window!(Client);
delegate_registry!(Client);
