// Senin backend for GPUI 0.2.2. The Linux event loop and font system are shared
// with HeadlessClient. The compositor negotiates size and owns placement.
use super::HeadlessClient;
use crate::platform::blade::{BladeContext, BladeRenderer};
use crate::{
    AnyWindowHandle, Bounds, Capslock, Decorations, DevicePixels, DispatchEventResult, DisplayId,
    GpuSpecs, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseExitEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformAtlas, PlatformDisplay,
    PlatformInput, PlatformInputHandler, PlatformWindow, Point, PromptButton, PromptLevel,
    RequestFrameOptions, Scene, ScrollDelta, ScrollWheelEvent, Size, Tiling, TouchPhase,
    WindowAppearance, WindowBackgroundAppearance, WindowBounds, WindowControlArea,
    WindowDecorations, WindowParams, point, px, size,
};
use calloop::{
    channel,
    timer::{TimeoutAction, Timer},
};
use raw_window_handle as raw;
use senin_display::{self as wire, Configure, Event, WindowAction};
use std::{
    cell::{Cell, RefCell},
    net::Shutdown,
    os::unix::net::UnixStream,
    path::PathBuf,
    rc::{Rc, Weak},
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Debug)]
struct Display(Size<Pixels>);

impl PlatformDisplay for Display {
    fn id(&self) -> DisplayId {
        DisplayId(0)
    }
    fn uuid(&self) -> anyhow::Result<uuid::Uuid> {
        Ok(uuid::Uuid::nil())
    }
    fn bounds(&self) -> Bounds<Pixels> {
        Bounds::new(Point::default(), self.0)
    }
}

pub(super) struct Session {
    socket: PathBuf,
    screen: Rc<Display>,
    windows: Vec<Weak<State>>,
}

impl Session {
    pub(super) fn display(&self) -> Rc<dyn PlatformDisplay> {
        self.screen.clone()
    }
    pub(super) fn active_window(&self) -> Option<AnyWindowHandle> {
        self.windows
            .iter()
            .filter_map(Weak::upgrade)
            .find(|w| w.active.get())
            .map(|w| w.handle)
    }
}

impl HeadlessClient {
    pub(crate) fn new_senin() -> Self {
        let client = Self::new();
        let socket = PathBuf::from(std::env::var_os(wire::DISPLAY_ENV).unwrap());
        let dimensions = std::fs::read_to_string(socket.with_extension("modes"))
            .ok()
            .and_then(|text| {
                let mut fields = text.lines().next()?.split_whitespace();
                let w: u16 = fields.next()?.parse().ok()?;
                let h: u16 = fields.next()?.parse().ok()?;
                Some(size(px(w as f32), px(h as f32)))
            })
            .unwrap_or(size(px(900.), px(620.)));
        client.0.borrow_mut().senin = Some(Session {
            socket,
            screen: Rc::new(Display(dimensions)),
            windows: Vec::new(),
        });
        client
    }

    pub(super) fn open_senin_window(
        &self,
        handle: AnyWindowHandle,
        params: WindowParams,
    ) -> anyhow::Result<Box<dyn PlatformWindow>> {
        let mut client = self.0.borrow_mut();
        let event_loop = client.loop_handle.clone();
        let session = client.senin.as_mut().unwrap();
        let context = BladeContext::new()?;
        let mut stream = UnixStream::connect(&session.socket)?;
        let timeout = Some(Duration::from_secs(5));
        stream.set_read_timeout(timeout)?;
        stream.set_write_timeout(timeout)?;
        let decorated = params.senin_decorations == WindowDecorations::Client;
        if decorated {
            wire::hello_with_regions(&mut stream)?;
        } else {
            wire::hello(&mut stream)?;
        }
        let title = params
            .titlebar
            .and_then(|bar| bar.title)
            .map(|s| s.to_string())
            .unwrap_or_else(|| "GPUI".into());
        wire::title(&mut stream, &title)?;
        let Event::Configure(config) = Event::read_from(&mut stream)? else {
            anyhow::bail!("Expected Senin window configuration");
        };
        stream.set_read_timeout(None)?;
        let renderer = BladeRenderer::new_senin(
            &context,
            blade_graphics::Extent {
                width: config.width,
                height: config.height,
                depth: 1,
            },
        )?;
        let mut reader = stream.try_clone()?;
        let state = Rc::new(State {
            handle,
            stream,
            decorated,
            config: Cell::new(config),
            pending_size: Cell::new(None),
            screen: session.screen.clone(),
            renderer: RefCell::new(renderer),
            frame: RefCell::default(),
            title: RefCell::new(title),
            active: Cell::new(false),
            hovered: Cell::new(false),
            pressed: Cell::new(false),
            mouse: Cell::default(),
            modifiers: Cell::default(),
            handler: RefCell::default(),
            callbacks: RefCell::default(),
            last_click: Cell::default(),
            clicks: Cell::new(1),
            maximized: Cell::new(false),
        });
        // Keep partial socket reads off the UI thread. A weak reference lets
        // dropping the GPUI window shut down both ends of our local stream.
        let (tx, rx) = channel::sync_channel(128);
        let weak = Rc::downgrade(&state);
        event_loop
            .insert_source(rx, move |event, _, client| match event {
                channel::Event::Msg(Event::Configure(config)) => {
                    // Collapse a burst of pointer-driven sizes before reallocating
                    // Vulkan targets. Present at the end of this dispatch instead
                    // of waiting another refresh interval for the frame timer.
                    if let Some(window) = weak.upgrade()
                        && window.pending_size.replace(Some(config)).is_none()
                    {
                        let weak = Rc::downgrade(&window);
                        client.0.borrow().loop_handle.insert_idle(move |_| {
                            if let Some(window) = weak.upgrade()
                                && window.pending_size.get().is_some()
                            {
                                window.refresh();
                            }
                        });
                    }
                }
                channel::Event::Msg(event) => {
                    if let Some(window) = weak.upgrade() {
                        window.event(event);
                    }
                }
                channel::Event::Closed => {
                    if let Some(window) = weak.upgrade() {
                        window.close(true);
                    }
                    let mut client = client.0.borrow_mut();
                    let session = client.senin.as_mut().unwrap();
                    session.windows.retain(|w| w.strong_count() > 0);
                    if session.windows.is_empty() {
                        client.common.signal.stop();
                    }
                }
            })
            .map_err(|e| e.error)?;
        let weak = Rc::downgrade(&state);
        event_loop
            .insert_source(Timer::immediate(), move |_, _, _| {
                let next = Instant::now() + Duration::from_micros(16667);
                let Some(window) = weak.upgrade() else {
                    return TimeoutAction::Drop;
                };
                window.refresh();
                TimeoutAction::ToInstant(next)
            })
            .map_err(|e| e.error)?;
        std::thread::Builder::new()
            .name("senin-events".into())
            .spawn(move || {
                while let Ok(event) = Event::read_from(&mut reader) {
                    if tx.send(event).is_err() {
                        break;
                    }
                }
            })?;
        session.windows.push(Rc::downgrade(&state));
        Ok(Box::new(NativeWindow(state)))
    }
}

#[derive(Default)]
struct Callbacks {
    frame: Option<Box<dyn FnMut(RequestFrameOptions)>>,
    input: Option<Box<dyn FnMut(PlatformInput) -> DispatchEventResult>>,
    focus: Option<Box<dyn FnMut(bool)>>,
    hover: Option<Box<dyn FnMut(bool)>>,
    resize: Option<Box<dyn FnMut(Size<Pixels>, f32)>>,
    should_close: Option<Box<dyn FnMut() -> bool>>,
    close: Option<Box<dyn FnOnce()>>,
}

// Region updates are relative to the last successfully sent frame. A new
// configure serial always needs a full frame, even at unchanged dimensions.
#[derive(Default)]
struct Frame {
    config: Option<Configure>,
    previous: Vec<u8>,
    packed: Vec<u8>,
}

impl Frame {
    fn present(&mut self, state: &State, pixels: &[u8]) -> std::io::Result<()> {
        let config = state.config.get();
        let mut stream = &state.stream;
        if !state.decorated {
            return wire::present(&mut stream, config, pixels);
        }
        if self.config != Some(config) {
            wire::present(&mut stream, config, pixels)?;
            self.previous.clear();
            self.previous.extend_from_slice(pixels);
            self.config = Some(config);
            return Ok(());
        }
        let stride = config.width as usize * 4;
        let mut left = stride;
        let mut right = 0;
        let mut top = config.height as usize;
        let mut bottom = 0;
        for (y, (current, old)) in pixels
            .chunks_exact(stride)
            .zip(self.previous.chunks_exact(stride))
            .enumerate()
        {
            if current == old {
                continue;
            }
            top = top.min(y);
            bottom = y + 1;
            // Expand horizontally in blocks of 16 RGBA pixels.
            let mut blocks = current
                .chunks(64)
                .zip(old.chunks(64))
                .enumerate()
                .filter(|(_, (a, b))| a != b);
            if let Some((first, _)) = blocks.next() {
                let last = blocks.next_back().map_or(first, |(x, _)| x);
                left = left.min(first * 64);
                right = right.max(((last + 1) * 64).min(stride));
            }
        }
        if bottom == 0 {
            return Ok(());
        }
        if left == 0 && right == stride && top == 0 && bottom == config.height as usize {
            wire::present(&mut stream, config, pixels)?;
            self.previous.copy_from_slice(pixels);
            return Ok(());
        }
        let region = wire::Region {
            x: (left / 4) as u16,
            y: top as u16,
            width: ((right - left) / 4) as u16,
            height: (bottom - top) as u16,
        };
        self.packed.clear();
        for row in top..bottom {
            self.packed
                .extend_from_slice(&pixels[row * stride + left..row * stride + right]);
        }
        wire::present_region(&mut stream, config, region, &self.packed)?;
        self.previous[top * stride..bottom * stride]
            .copy_from_slice(&pixels[top * stride..bottom * stride]);
        Ok(())
    }
}

struct State {
    handle: AnyWindowHandle,
    stream: UnixStream,
    config: Cell<Configure>,
    pending_size: Cell<Option<Configure>>,
    screen: Rc<Display>,
    renderer: RefCell<BladeRenderer>,
    frame: RefCell<Frame>,
    decorated: bool,
    title: RefCell<String>,
    active: Cell<bool>,
    hovered: Cell<bool>,
    pressed: Cell<bool>,
    mouse: Cell<Point<Pixels>>,
    modifiers: Cell<Modifiers>,
    handler: RefCell<Option<PlatformInputHandler>>,
    callbacks: RefCell<Callbacks>,
    last_click: Cell<Option<(Instant, i32, i32)>>,
    clicks: Cell<usize>,
    maximized: Cell<bool>,
}

impl Drop for State {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Both);
        self.renderer.get_mut().destroy();
    }
}

impl State {
    fn action(&self, action: WindowAction) {
        if self.decorated {
            self.written(wire::window_action(&mut &self.stream, action));
        }
    }

    fn written(&self, result: std::io::Result<()>) {
        if let Err(error) = result {
            log::error!("Senin display disconnected: {error}");
            let _ = self.stream.shutdown(Shutdown::Both);
        }
    }

    fn close(&self, disconnected: bool) {
        let mut cb = self.callbacks.borrow_mut();
        if disconnected || cb.should_close.as_mut().is_none_or(|f| f()) {
            if let Some(close) = cb.close.take() {
                drop(cb);
                close();
            }
        }
    }

    fn input(&self, event: PlatformInput) -> bool {
        self.callbacks
            .borrow_mut()
            .input
            .as_mut()
            .is_none_or(|f| f(event).propagate)
    }

    fn button(&self, x: i32, y: i32, button: MouseButton, down: bool) {
        let position = point(px(x as f32), px(y as f32));
        self.mouse.set(position);
        if button == MouseButton::Left {
            self.pressed.set(down);
        }
        if down {
            let now = Instant::now();
            let double = self
                .last_click
                .replace(Some((now, x, y)))
                .is_some_and(|(t, a, b)| {
                    now.duration_since(t) < Duration::from_millis(400)
                        && x.abs_diff(a) < 5
                        && y.abs_diff(b) < 5
                });
            self.clicks
                .set(if double { self.clicks.get() + 1 } else { 1 });
            self.input(PlatformInput::MouseDown(MouseDownEvent {
                position,
                button,
                click_count: self.clicks.get(),
                ..Default::default()
            }));
        } else {
            self.input(PlatformInput::MouseUp(MouseUpEvent {
                position,
                button,
                click_count: self.clicks.get(),
                ..Default::default()
            }));
        }
    }

    fn refresh(&self) {
        let pending = self.pending_size.take();
        if let Some(c) = pending {
            self.config.set(c);
            self.renderer.borrow_mut().update_drawable_size(size(
                DevicePixels(c.width as i32),
                DevicePixels(c.height as i32),
            ));
            if let Some(f) = &mut self.callbacks.borrow_mut().resize {
                f(self.size(), 1.);
            }
        }
        if let Some(refresh) = &mut self.callbacks.borrow_mut().frame {
            refresh(RequestFrameOptions {
                force_render: pending.is_some(),
                ..Default::default()
            });
        }
    }

    fn event(&self, event: Event) {
        match event {
            Event::Focus(active) => {
                self.active.set(active);
                if !active {
                    self.pressed.set(false);
                }
                if let Some(f) = &mut self.callbacks.borrow_mut().focus {
                    f(active);
                }
            }
            Event::Motion { x, y } => {
                let position = point(px(x as f32), px(y as f32));
                self.mouse.set(position);
                let inside = x >= 0
                    && y >= 0
                    && (x as u32) < self.config.get().width
                    && (y as u32) < self.config.get().height;
                if self.hovered.replace(inside) != inside {
                    if let Some(f) = &mut self.callbacks.borrow_mut().hover {
                        f(inside);
                    }
                }
                let pressed_button = self.pressed.get().then_some(MouseButton::Left);
                if inside || pressed_button.is_some() {
                    self.input(PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button,
                        modifiers: Modifiers::default(),
                    }));
                } else {
                    self.input(PlatformInput::MouseExited(MouseExitEvent {
                        position,
                        pressed_button,
                        modifiers: Modifiers::default(),
                    }));
                }
            }
            Event::Button {
                x,
                y,
                pressed,
                ..
            } => self.button(x, y, MouseButton::Left, pressed),
            Event::ContextMenu { x, y } => {
                self.button(x, y, MouseButton::Right, true);
                self.button(x, y, MouseButton::Right, false);
            }
            Event::Scroll { lines } => {
                self.input(PlatformInput::ScrollWheel(ScrollWheelEvent {
                    position: self.mouse.get(),
                    delta: ScrollDelta::Lines(point(0., lines as f32)),
                    modifiers: Modifiers::default(),
                    touch_phase: TouchPhase::Moved,
                }));
            }
            Event::Key { key, modifiers: m } => {
                let modifiers = Modifiers {
                    control: m.ctrl,
                    alt: m.alt,
                    platform: m.logo,
                    shift: m.shift,
                    function: false,
                };
                self.modifiers.set(modifiers);
                let (key, key_char) = match key {
                    wire::Key::Text(c) => (
                        if c == ' ' {
                            "space".into()
                        } else {
                            c.to_ascii_lowercase().to_string()
                        },
                        Some(c.to_string()),
                    ),
                    wire::Key::Named(n) => (format!("{n:?}").to_lowercase(), None),
                };
                let keystroke = Keystroke {
                    key,
                    modifiers,
                    key_char,
                };
                if self.input(PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                })) && modifiers.is_subset_of(&Modifiers::shift())
                    && let Some(text) = &keystroke.key_char
                {
                    let handler = self.handler.take();
                    if let Some(mut handler) = handler {
                        handler.replace_text_in_range(None, text);
                        self.handler.replace(Some(handler));
                    }
                }
                self.input(PlatformInput::KeyUp(KeyUpEvent { keystroke }));
                self.modifiers.set(Modifiers::default());
            }
            Event::Close => self.close(false),
            _ => {}
        }
    }

    fn size(&self) -> Size<Pixels> {
        let c = self.config.get();
        size(px(c.width as f32), px(c.height as f32))
    }
}

struct NativeWindow(Rc<State>);

impl raw::HasWindowHandle for NativeWindow {
    fn window_handle(&self) -> Result<raw::WindowHandle<'_>, raw::HandleError> {
        Err(raw::HandleError::NotSupported)
    }
}
impl raw::HasDisplayHandle for NativeWindow {
    fn display_handle(&self) -> Result<raw::DisplayHandle<'_>, raw::HandleError> {
        Err(raw::HandleError::NotSupported)
    }
}

impl PlatformWindow for NativeWindow {
    fn bounds(&self) -> Bounds<Pixels> {
        Bounds::new(Point::default(), self.0.size())
    }
    fn is_maximized(&self) -> bool {
        self.0.maximized.get()
    }
    fn window_bounds(&self) -> WindowBounds {
        if self.is_maximized() {
            WindowBounds::Maximized(self.bounds())
        } else {
            WindowBounds::Windowed(self.bounds())
        }
    }
    fn content_size(&self) -> Size<Pixels> {
        self.0.size()
    }
    fn resize(&mut self, _: Size<Pixels>) {} // Senin owns geometry.
    fn scale_factor(&self) -> f32 {
        1.
    }
    fn appearance(&self) -> WindowAppearance {
        WindowAppearance::Dark
    }
    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        Some(self.0.screen.clone())
    }
    fn mouse_position(&self) -> Point<Pixels> {
        self.0.mouse.get()
    }
    fn modifiers(&self) -> Modifiers {
        self.0.modifiers.get()
    }
    fn capslock(&self) -> Capslock {
        Capslock::default()
    }
    fn set_input_handler(&mut self, handler: PlatformInputHandler) {
        self.0.handler.replace(Some(handler));
    }
    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.0.handler.take()
    }
    fn prompt(
        &self,
        _: PromptLevel,
        _: &str,
        _: Option<&str>,
        _: &[PromptButton],
    ) -> Option<futures::channel::oneshot::Receiver<usize>> {
        None
    }
    fn activate(&self) {}
    fn is_active(&self) -> bool {
        self.0.active.get()
    }
    fn is_hovered(&self) -> bool {
        self.0.hovered.get()
    }
    fn set_title(&mut self, title: &str) {
        self.0.title.replace(title.to_owned());
        self.0.written(wire::title(&mut &self.0.stream, title));
    }
    fn get_title(&self) -> String {
        self.0.title.borrow().clone()
    }
    fn set_background_appearance(&self, _: WindowBackgroundAppearance) {}
    fn minimize(&self) {
        self.0.action(WindowAction::Minimize);
    }
    fn zoom(&self) {
        if self.0.decorated {
            self.0.maximized.set(!self.is_maximized());
            self.0.action(WindowAction::Maximize);
        }
    }
    fn start_window_move(&self) {
        self.0.action(WindowAction::Move);
    }
    fn window_decorations(&self) -> Decorations {
        if self.0.decorated {
            Decorations::Client {
                tiling: Tiling::default(),
            }
        } else {
            Decorations::Server
        }
    }
    fn toggle_fullscreen(&self) {}
    fn is_fullscreen(&self) -> bool {
        false
    }
    fn on_request_frame(&self, f: Box<dyn FnMut(RequestFrameOptions)>) {
        self.0.callbacks.borrow_mut().frame = Some(f);
    }
    fn on_input(&self, f: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {
        self.0.callbacks.borrow_mut().input = Some(f);
    }
    fn on_active_status_change(&self, f: Box<dyn FnMut(bool)>) {
        self.0.callbacks.borrow_mut().focus = Some(f);
    }
    fn on_hover_status_change(&self, f: Box<dyn FnMut(bool)>) {
        self.0.callbacks.borrow_mut().hover = Some(f);
    }
    fn on_resize(&self, f: Box<dyn FnMut(Size<Pixels>, f32)>) {
        self.0.callbacks.borrow_mut().resize = Some(f);
    }
    fn on_moved(&self, _: Box<dyn FnMut()>) {}
    fn on_should_close(&self, f: Box<dyn FnMut() -> bool>) {
        self.0.callbacks.borrow_mut().should_close = Some(f);
    }
    fn on_hit_test_window_control(&self, _: Box<dyn FnMut() -> Option<WindowControlArea>>) {}
    fn on_close(&self, f: Box<dyn FnOnce()>) {
        self.0.callbacks.borrow_mut().close = Some(f);
    }
    fn on_appearance_changed(&self, _: Box<dyn FnMut()>) {}
    fn draw(&self, scene: &Scene) {
        let mut renderer = self.0.renderer.borrow_mut();
        renderer.draw(scene);
        self.0.written(
            self.0
                .frame
                .borrow_mut()
                .present(&self.0, renderer.pixels()),
        );
    }
    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.0.renderer.borrow().sprite_atlas().clone()
    }
    fn gpu_specs(&self) -> Option<GpuSpecs> {
        Some(self.0.renderer.borrow().gpu_specs())
    }
    fn update_ime_position(&self, _: Bounds<Pixels>) {}
}
