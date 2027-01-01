use crate::shell::history::Clip;
mod cursor;
mod keyboard;
mod lock;
mod logind;
mod scanout;
mod seat;

use std::{
    cell::RefCell,
    os::fd::OwnedFd,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

use input::{
    event::{
        keyboard::{KeyState, KeyboardEvent, KeyboardEventTrait},
        pointer::{Axis, ButtonState, PointerEvent, PointerScrollEvent},
        Event,
    },
    Libinput,
};
use libseat::{Seat, SeatEvent};
use rustix::event::{PollFd, PollFlags};

use crate::{
    geometry::{Point, Rectangle, Size},
    render::{Canvas, Image, Scene},
    state::{
        capture::{Selection, Shortcut},
        ClipboardRequest, Desktop, Scroll,
    },
    windows::ResizeCursor,
    Error,
};

use super::Backend;
use keyboard::{Action, Keyboard};
use scanout::Scanout;
use seat::{Console, InputDevices, SharedSeat};

struct Active {
    display: Scanout,
    input: Libinput,
    keyboard: Keyboard,
}

impl Active {
    fn open(seat: &SharedSeat) -> Result<Self, Error> {
        Self::with_display(seat, Scanout::open(seat)?)
    }

    fn with_display(seat: &SharedSeat, display: Scanout) -> Result<Self, Error> {
        let name = seat.borrow_mut().name().to_owned();
        let mut input = Libinput::new_with_udev(InputDevices::new(seat));
        input
            .udev_assign_seat(&name)
            .map_err(|()| "could not assign input devices to the active seat")?;
        let keyboard = Keyboard::new()?;
        Ok(Self {
            display,
            input,
            keyboard,
        })
    }
}

pub(super) struct Direct {
    active: Option<Active>,
    paused: Option<Scanout>,
    modes: scanout::Modes,
    dma_enabled: bool,
    disable_on_exit: bool,
    switch_on_exit: Option<i32>,
    seat: SharedSeat,
    tty: Option<Console>,
    seat_fd: OwnedFd,
    events: mpsc::Receiver<SeatEvent>,
    size: Size,
    pointer: Point<f64>,
    theme: cursor::Theme,
    resize_cursor: Option<ResizeCursor>,
    scroll: f64,
    clipboard: String,
    selection: Option<Selection>,
    pending_capture: Option<Shortcut>,
    stopping: Arc<AtomicBool>,
    last_input: Instant,
    monitor: Option<logind::Monitor>,
}

impl Direct {
    pub fn new() -> Result<Self, Error> {
        let stopping = Arc::new(AtomicBool::new(false));
        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            signal_hook::flag::register(signal, Arc::clone(&stopping))?;
        }
        let (sender, events) = mpsc::channel();
        let mut seat = Seat::open(move |_, event| {
            let _ = sender.send(event);
        })?;
        let seat_fd = seat.get_fd()?.try_clone_to_owned()?;
        let seat = Rc::new(RefCell::new(seat));
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            seat.borrow_mut().dispatch(100)?;
            if events
                .try_iter()
                .any(|event| matches!(event, SeatEvent::Enable))
            {
                break;
            }
            if stopping.load(Ordering::Relaxed) || Instant::now() >= deadline {
                return Err("the direct backend requires an active local seat".into());
            }
        }
        let active = Active::open(&seat)?;
        let size = active.display.size();
        Ok(Self {
            active: Some(active),
            paused: None,
            modes: Default::default(),
            dma_enabled: false,
            disable_on_exit: false,
            switch_on_exit: None,
            seat,
            tty: Console::open().ok(),
            seat_fd,
            events,
            size,
            pointer: (f64::from(size.w) / 2.0, f64::from(size.h) / 2.0).into(),
            scroll: 0.0,
            theme: cursor::Theme::new(),
            resize_cursor: None,
            clipboard: String::new(),
            selection: None,
            pending_capture: None,
            stopping,
            last_input: Instant::now(),
            monitor: None,
        })
    }

    fn point(&self) -> Point {
        (self.pointer.x.round() as i32, self.pointer.y.round() as i32).into()
    }

    fn pointer_motion(&mut self, desktop: &mut Desktop, x: f64, y: f64) {
        let before = self.point();
        self.position(desktop, x, y);
        if self.point() != before {
            if let Some(active) = &mut self.active {
                active.display.pointer_motion(self.last_input);
            }
        }
    }

    fn position(&mut self, desktop: &mut Desktop, x: f64, y: f64) {
        let before = self.point();
        self.pointer = (
            x.clamp(0.0, f64::from(self.size.w - 1)),
            y.clamp(0.0, f64::from(self.size.h - 1)),
        )
            .into();
        let position = self.point();
        if let Some(selection) = &mut self.selection {
            selection.drag(position);
        } else {
            desktop.motion(position);
        }
        // The renderer tracks both the old and new cursor rectangles. A
        // motion alone must not force a full repaint of every client.
        if self.selection.is_some() || desktop.greeter.is_some() {
            desktop.redraw |= position != before;
        } else {
            desktop.cursor_moved |= position != before;
        }
    }

    fn scroll(&mut self, desktop: &mut Desktop, scroll: Scroll) {
        if self.selection.is_some() {
            return;
        }
        let lines = match scroll {
            Scroll::Wheel { vertical, .. } => -f64::from(vertical) / 120.,
            Scroll::Finger { vertical, .. } | Scroll::Continuous { vertical, .. } => {
                if vertical == Some(0.) {
                    self.scroll = 0.;
                }
                -vertical.unwrap_or_default() / 12.
            }
        };
        self.scroll += lines;
        let steps = self.scroll.trunc();
        self.scroll -= steps;
        desktop.scroll_input(steps as i32, scroll);
    }

    fn input(&mut self, desktop: &mut Desktop) -> Result<bool, Error> {
        let Some(active) = &mut self.active else {
            return Ok(true);
        };
        active.input.dispatch()?;
        let mut drained = true;
        for index in 0..256 {
            let Some(active) = &mut self.active else {
                break;
            };
            if desktop.input_shell().is_some_and(|s| s.lock_requested) {
                return Ok(false);
            }
            let Some(event) = active.input.next() else {
                break;
            };
            drained = index < 255;
            if matches!(event, Event::Keyboard(_) | Event::Pointer(_)) {
                self.last_input = Instant::now();
            }
            match event {
                Event::Keyboard(KeyboardEvent::Key(event)) => {
                    let pressed = event.key_state() == KeyState::Pressed;
                    if event.seat_key_count() == u32::from(pressed) {
                        if !pressed && matches!(event.key(), 56 | 100) {
                            desktop.finish_switch(true);
                        }
                        // libinput reports evdev codes. Smithay and XKB use an offset of 8.
                        let code = u8::try_from(event.key() + 8).ok();
                        #[cfg(feature = "wayland-backend")]
                        if !pressed {
                            if let Some(code) = code {
                                desktop.raw_key(code, false);
                            }
                        }
                        match active.keyboard.key(event.key(), pressed) {
                            Some(Action::Key(
                                senin_display::Key::Named(senin_display::NamedKey::Escape),
                                _,
                            )) if self.selection.is_some() => {
                                self.selection = None;
                                desktop.redraw = true;
                            }
                            Some(Action::SwitchVt(vt))
                                if self.dma_enabled
                                    && crate::shell::WAYLAND_SESSION.get().is_none() =>
                            {
                                // No further GL or KMS work after a preview VT request.
                                // Release all client textures and scanout before switching.
                                if std::fs::read_to_string("/sys/class/tty/tty0/active")
                                    .is_ok_and(|name| name.trim() == format!("tty{vt}"))
                                {
                                    continue;
                                }
                                self.switch_on_exit = Some(vt);
                                desktop.running = false;
                                return Ok(true);
                            }
                            Some(Action::SwitchVt(vt)) => self.switch_vt(vt),
                            Some(Action::Key(senin_display::Key::Text('l' | 'L'), mods))
                                if mods.logo
                                    && desktop.input_shell().is_some_and(|s| s.direct_lock) =>
                            {
                                desktop.input_shell().unwrap().lock();
                                return Ok(false);
                            }
                            _ if self.selection.is_some() => {}
                            Some(Action::Capture(action)) => {
                                if self.dma_enabled && desktop.can_capture() {
                                    self.pending_capture = Some(action);
                                    desktop.redraw = true;
                                } else if desktop.can_capture() {
                                    let mut frame = Canvas::new(self.size);
                                    desktop.render(&mut frame, None);
                                    match action {
                                        Shortcut::Screen => desktop.save_screenshot(
                                            frame,
                                            Rectangle::from_size(self.size),
                                        ),
                                        Shortcut::Region => {
                                            self.selection = Some(Selection::new(frame))
                                        }
                                    }
                                    desktop.redraw = true;
                                }
                            }
                            Some(Action::Media(key)) => {
                                if let Some(shell) = desktop.input_shell() {
                                    shell.media_key(key);
                                }
                            }
                            Some(Action::Key(key, mods)) => desktop.key_with_code(key, mods, code),
                            Some(Action::ToggleStart) => desktop.toggle_start(),
                            None =>
                            {
                                #[cfg(feature = "wayland-backend")]
                                if pressed {
                                    if let Some(code) = code {
                                        desktop.raw_key(code, true);
                                    }
                                }
                            }
                        }
                    }
                }
                Event::Pointer(PointerEvent::Motion(event)) => {
                    let x = self.pointer.x + event.dx();
                    let y = self.pointer.y + event.dy();
                    #[cfg(feature = "wayland-backend")]
                    if self.selection.is_none() {
                        use input::event::pointer::PointerEventTrait;
                        if desktop.relative_motion(
                            (event.dx(), event.dy()),
                            (event.dx_unaccelerated(), event.dy_unaccelerated()),
                            event.time_usec(),
                            (x.round() as i32, y.round() as i32).into(),
                        ) {
                            continue;
                        }
                    }
                    self.pointer_motion(desktop, x, y);
                }
                Event::Pointer(PointerEvent::MotionAbsolute(event)) => {
                    self.pointer_motion(
                        desktop,
                        event.absolute_x_transformed(self.size.w as u32),
                        event.absolute_y_transformed(self.size.h as u32),
                    );
                }
                Event::Pointer(PointerEvent::Button(event)) => {
                    active.keyboard.super_tap.cancel();
                    desktop.modifiers = active.keyboard.modifiers();
                    let point = self.point();
                    if let Some(mut selection) = self.selection.take() {
                        match (event.button(), event.button_state()) {
                            (0x110, ButtonState::Released) => selection.finish(desktop, point),
                            (0x111, ButtonState::Pressed) => {}
                            (button, state) => {
                                if button == 0x110 && state == ButtonState::Pressed {
                                    selection.anchor = Some(point);
                                }
                                self.selection = Some(selection);
                            }
                        }
                        desktop.redraw = true;
                        continue;
                    }
                    desktop.motion(point);
                    match event.button() {
                        0x110 => desktop.button(event.button_state() == ButtonState::Pressed),
                        // BTN_SIDE / BTN_EXTRA and mice reporting BTN_BACK / BTN_FORWARD.
                        button @ 0x113..=0x116 => desktop.navigation_button(
                            matches!(button, 0x114 | 0x115),
                            event.button_state() == ButtonState::Pressed,
                        ),
                        0x112 if event.button_state() == ButtonState::Pressed => {
                            desktop.middle_click()
                        }
                        0x111 if event.button_state() == ButtonState::Pressed => {
                            desktop.context_menu()
                        }
                        _ => {}
                    }
                }
                Event::Pointer(PointerEvent::ScrollWheel(event)) => {
                    let value = |axis| {
                        if event.has_axis(axis) {
                            event.scroll_value_v120(axis).round() as i32
                        } else {
                            0
                        }
                    };
                    self.scroll(
                        desktop,
                        Scroll::Wheel {
                            horizontal: value(Axis::Horizontal),
                            vertical: value(Axis::Vertical),
                        },
                    );
                }
                Event::Pointer(PointerEvent::ScrollFinger(event)) => {
                    let value = |axis| event.has_axis(axis).then(|| event.scroll_value(axis));
                    self.scroll(
                        desktop,
                        Scroll::Finger {
                            horizontal: value(Axis::Horizontal),
                            vertical: value(Axis::Vertical),
                        },
                    );
                }
                Event::Pointer(PointerEvent::ScrollContinuous(event)) => {
                    let value = |axis| event.has_axis(axis).then(|| event.scroll_value(axis));
                    self.scroll(
                        desktop,
                        Scroll::Continuous {
                            horizontal: value(Axis::Horizontal),
                            vertical: value(Axis::Vertical),
                        },
                    );
                }
                _ => {}
            }
        }
        if let Some(action) = self
            .active
            .as_mut()
            .and_then(|active| active.keyboard.repeat())
        {
            if self.selection.is_none() {
                match action {
                    Action::Key(key, mods) => desktop.key(key, mods),
                    Action::Media(key) => {
                        if let Some(shell) = desktop.input_shell() {
                            shell.media_key(key);
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(drained)
    }

    fn switch_vt(&self, vt: i32) {
        if let Err(error) = self.seat.borrow_mut().switch_session(vt) {
            // Minimal logind installations can lack the session-switch policy
            // service. The kernel also accepts requests from the controlling VT.
            if self.tty.as_ref().is_some_and(|tty| tty.activate(vt)) {
                tracing::debug!(vt, "switched using the controlling VT");
            } else {
                tracing::warn!(vt, %error, "could not switch virtual terminal");
            }
        }
    }

    fn cursor(&mut self, desktop: &mut Desktop) -> Option<cursor::Cursor> {
        if let Some(shape) = self.resize_cursor {
            let name = match shape {
                ResizeCursor::Horizontal => "ew-resize",
                ResizeCursor::Vertical => "ns-resize",
                ResizeCursor::NwSe => "nwse-resize",
                ResizeCursor::NeSw => "nesw-resize",
            };
            return self.theme.get(name).or_else(|| {
                let image = resize_pointer(shape).clone();
                Some(cursor::Cursor {
                    hotspot: (image.size.w / 2, image.size.h / 2).into(),
                    image,
                })
            });
        }
        let name = if self.selection.is_some() {
            "crosshair"
        } else if let Some(name) = desktop.shell_cursor() {
            name
        } else {
            #[cfg(feature = "wayland-backend")]
            if let Some((image, hotspot)) = &desktop.cursor_bitmap {
                if let Some(cursor) =
                    cursor::legacy_shape(image, *hotspot).and_then(|name| self.theme.get(name))
                {
                    return Some(cursor);
                }
                return Some(cursor::Cursor {
                    image: image.clone(),
                    hotspot: *hotspot,
                });
            }
            desktop.cursor_name?
        };
        self.theme
            .get(name)
            .or_else(|| self.theme.get("left_ptr"))
            .or_else(|| Some(fallback_cursor()))
    }

    fn draw_cursor(canvas: &mut impl Scene, point: Point, cursor: Option<&cursor::Cursor>) {
        if let Some(cursor) = cursor {
            canvas.overlay(
                Rectangle::new(point - cursor.hotspot, cursor.image.size),
                &cursor.image,
                255,
            );
        }
    }
}

fn fallback_cursor() -> cursor::Cursor {
    use tiny_skia::{FillRule, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};
    static ARROW: std::sync::OnceLock<Image> = std::sync::OnceLock::new();
    let image = ARROW.get_or_init(|| {
        let mut path = PathBuilder::new();
        path.move_to(3., 2.);
        for (x, y) in [
            (3., 18.),
            (7., 14.),
            (10.5, 21.),
            (14., 19.5),
            (10.5, 12.5),
            (16., 12.5),
        ] {
            path.line_to(x, y);
        }
        path.close();
        let path = path.finish().unwrap();
        let mut pixels = Pixmap::new(24, 24).unwrap();
        let mut paint = Paint::default();
        paint.set_color_rgba8(255, 255, 255, 255);
        pixels.stroke_path(
            &path,
            &paint,
            &Stroke {
                width: 2.5,
                line_join: LineJoin::Round,
                ..Default::default()
            },
            Transform::identity(),
            None,
        );
        paint.set_color_rgba8(24, 24, 24, 255);
        pixels.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
        Image::new((24, 24).into(), pixels.take())
    });
    cursor::Cursor {
        image: image.clone(),
        hotspot: (3, 2).into(),
    }
}

// The direct backend owns the pointer pixels. Rasterize each orientation
// once, with the hotspot at the middle of the double arrow.
fn resize_pointer(shape: ResizeCursor) -> &'static Image {
    use std::sync::OnceLock;
    use tiny_skia::{FillRule, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};
    static CURSORS: [OnceLock<Image>; 4] = [const { OnceLock::new() }; 4];
    CURSORS[shape as usize].get_or_init(|| {
        let angle = match shape {
            ResizeCursor::Horizontal => 0.,
            ResizeCursor::Vertical => 90.,
            ResizeCursor::NwSe => 45.,
            ResizeCursor::NeSw => -45.,
        };
        let mut path = PathBuilder::new();
        path.move_to(2., 12.);
        for (x, y) in [
            (8., 6.),
            (8., 10.5),
            (16., 10.5),
            (16., 6.),
            (22., 12.),
            (16., 18.),
            (16., 13.5),
            (8., 13.5),
            (8., 18.),
        ] {
            path.line_to(x, y);
        }
        path.close();
        let path = path.finish().unwrap();
        let mut pixels = Pixmap::new(24, 24).unwrap();
        let rotation = Transform::from_rotate_at(angle, 12., 12.);
        let mut paint = Paint::default();
        paint.set_color_rgba8(12, 12, 12, 255);
        let outline = Stroke {
            width: 2.,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        pixels.stroke_path(&path, &paint, &outline, rotation, None);
        paint.set_color_rgba8(250, 250, 250, 255);
        pixels.fill_path(&path, &paint, FillRule::Winding, rotation, None);
        Image::new((24, 24).into(), pixels.take())
    })
}

impl Drop for Direct {
    fn drop(&mut self) {
        if let Some(vt) = self.switch_on_exit.take() {
            self.active.take();
            tracing::info!(vt, "released direct preview devices before VT switch");
            self.switch_vt(vt);
        } else if self.disable_on_exit {
            self.active.take();
            if let Err(error) = self.seat.borrow_mut().disable() {
                tracing::warn!(%error, "could not acknowledge seat disable");
            }
        }
    }
}

impl Backend for Direct {
    fn retain_login(&mut self, frame: &Canvas) -> Result<(), Error> {
        if let Some(active) = &mut self.active {
            active.display.retain_login(frame)?;
        }
        Ok(())
    }

    #[cfg(feature = "gbm-backend")]
    fn enable_dma(&mut self, server: &mut crate::wayland::Server) -> Result<(), Error> {
        self.active
            .as_ref()
            .ok_or("inactive DRM seat")?
            .display
            .enable_dma(server)?;
        self.dma_enabled = true;
        Ok(())
    }

    fn size(&self) -> Size {
        self.size
    }

    fn frame_interval(&self) -> Duration {
        // The outstanding KMS flip controls pacing on this backend.
        Duration::ZERO
    }

    fn refresh_hz(&self) -> u16 {
        self.active
            .as_ref()
            .map_or(0, |active| active.display.refresh_hz())
    }

    fn renderer_name(&self) -> &str {
        self.active
            .as_ref()
            .map_or("inactive", |a| a.display.renderer_name())
    }

    fn uses_egl(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.display.accelerated())
    }

    #[cfg(feature = "wayland-backend")]
    fn take_presentation(&mut self) -> Option<super::Presentation> {
        self.active.as_mut()?.display.presentation.take()
    }

    fn can_present(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| active.display.can_present())
    }

    fn poll_fds<'a>(&'a self, sources: &mut Vec<PollFd<'a>>) {
        sources.push(PollFd::new(&self.seat_fd, PollFlags::IN));
        if let Some(active) = &self.active {
            sources.push(PollFd::new(&active.display, PollFlags::IN));
            sources.push(PollFd::new(&active.input, PollFlags::IN));
        }
    }

    fn wait_timeout(&self) -> Duration {
        self.active.as_ref().map_or(Duration::MAX, |active| {
            active.keyboard.timeout().min(active.display.wait_timeout())
        })
    }

    fn poll(
        &mut self,
        desktop: &mut Desktop,
        release_input: &mut super::ReleaseInput<'_>,
    ) -> Result<bool, Error> {
        if self.stopping.load(Ordering::Relaxed) {
            desktop.running = false;
            return Ok(true);
        }
        self.seat.borrow_mut().dispatch(0).inspect_err(|error| {
            tracing::error!(%error, "seat dispatch failed");
        })?;
        while let Ok(event) = self.events.try_recv() {
            match event {
                SeatEvent::Enable if self.active.is_none() => {
                    let active = if let Some(display) = self.paused.as_mut() {
                        display.resume_locked()?;
                        Active::with_display(&self.seat, self.paused.take().unwrap())?
                    } else {
                        Active::open(&self.seat)?
                    };
                    self.size = active.display.size();
                    desktop.resize(self.size);
                    desktop.speech_active(true);
                    desktop.redraw = true;
                    self.position(desktop, self.pointer.x, self.pointer.y);
                    self.active = Some(active);
                }
                SeatEvent::Disable => {
                    desktop.speech_active(false);
                    if let Some(shell) = desktop.input_shell().filter(|s| s.direct_lock) {
                        shell.lock();
                    }
                    if crate::shell::WAYLAND_SESSION.get().is_some() {
                        if let Some(active) = self.active.take() {
                            self.paused = Some(active.display);
                        }
                    } else if self.dma_enabled {
                        // Imported textures cannot cross an EGL context change.
                        // Let main drop clients before releasing the seat in Drop.
                        self.disable_on_exit = true;
                        desktop.running = false;
                        tracing::info!("ending direct DMA-BUF preview on seat disable");
                        return Ok(true);
                    }
                    self.active.take();
                    self.selection = None;
                    desktop.share.stop(desktop.output);
                    desktop.stop_recording();
                    desktop.pause_seat();
                    release_input()?;
                    self.scroll = 0.0;
                    self.seat.borrow_mut().disable()?;
                }
                SeatEvent::Enable => {}
            }
        }
        if let Some(active) = &mut self.active {
            desktop.redraw |= active.display.dispatch().inspect_err(|error| {
                tracing::error!(%error, "KMS event dispatch failed");
            })?;
        }
        if let Some(active) = &mut self.active {
            if desktop.greeter.is_none()
                && active.display.can_present()
                && self.selection.is_none()
                && self.modes.poll(&mut active.display, desktop)
            {
                self.size = active.display.size();
                desktop.resize(self.size);
                self.position(desktop, self.pointer.x, self.pointer.y);
                desktop.redraw = true;
            }
        }
        self.check_lock(desktop, release_input)?;
        if !desktop.running {
            return Ok(true);
        }
        let drained = self.input(desktop).inspect_err(|error| {
            tracing::error!(%error, "direct input dispatch failed");
        })?;
        self.check_lock(desktop, release_input)?;
        Ok(drained)
    }

    fn update_cursor(&mut self, desktop: &mut Desktop) -> Result<(), Error> {
        let shape = desktop.resize_cursor().filter(|_| self.selection.is_none());
        if shape != self.resize_cursor {
            self.resize_cursor = shape;
            desktop.redraw = true;
        }
        Ok(())
    }

    fn paint(
        &mut self,
        desktop: &mut Desktop,
        canvas: &mut Canvas,
        _: Option<Rectangle>,
    ) -> Result<(), Error> {
        let point = self.point();
        let cursor = self.cursor(desktop);
        let share = if self.selection.is_none() && desktop.greeter.is_none() {
            desktop.share.begin()
        } else {
            desktop.share.skip_frame();
            None
        };
        let window = share.and_then(|_| desktop.share.window());
        let submit_capture = |desktop: &mut Desktop, mut frame: Canvas| {
            if let Some(position) = window
                .filter(|_| share == Some(true))
                .and_then(|target| desktop.shared_cursor(target, point))
            {
                Self::draw_cursor(&mut frame, position, cursor.as_ref());
            }
            desktop.share.submit(frame.pixels);
        };
        #[cfg(feature = "gbm-backend")]
        if self.selection.is_none() && desktop.greeter.is_none() {
            if let Some(active) = &mut self.active {
                let capture = self
                    .pending_capture
                    .take()
                    .filter(|_| desktop.can_capture());
                if active
                    .display
                    .paint_gpu(desktop, canvas, self.dma_enabled, |scene| {
                        if capture.is_some() {
                            scene.request_capture();
                        } else {
                            match (window, share) {
                                (Some(target), _) => scene.request_window_capture(target),
                                (None, Some(true)) => scene.request_capture(),
                                (None, Some(false)) => scene.capture_without_cursor(),
                                _ => {}
                            }
                            Self::draw_cursor(scene, point, cursor.as_ref())
                        }
                    })?
                {
                    if let Some(action) = capture {
                        if let Some(frame) = active.display.take_capture() {
                            match action {
                                Shortcut::Screen => {
                                    desktop.save_screenshot(frame, Rectangle::from_size(self.size))
                                }
                                Shortcut::Region => self.selection = Some(Selection::new(frame)),
                            }
                        }
                        desktop.redraw = true;
                    } else if share.is_some() {
                        if let Some(frame) = active.display.take_capture() {
                            submit_capture(desktop, frame);
                        } else {
                            desktop.share.stop(desktop.output);
                            desktop.redraw = true;
                        }
                    }
                    return Ok(());
                }
            }
        }
        if canvas.size != self.size {
            *canvas = Canvas::new(self.size);
        }
        if let Some(selection) = &self.selection {
            selection.preview(canvas);
            desktop.redraw = false;
        } else {
            desktop.render(canvas, None);
        }
        if let Some(target) = window {
            let mut frame = Canvas::new(target.size);
            if desktop.draw_shared_window(&mut frame, target) {
                submit_capture(desktop, frame);
            } else {
                desktop.share.stop(desktop.output);
            }
        } else if share == Some(false) {
            desktop.share.submit(canvas.pixels.clone());
        }
        Self::draw_cursor(canvas, point, cursor.as_ref());
        if window.is_none() && share == Some(true) {
            desktop.share.submit(canvas.pixels.clone());
        }
        if let Some(active) = &mut self.active {
            active.display.paint(canvas)?;
        }
        Ok(())
    }

    fn update_clipboard(&mut self, desktop: &mut Desktop, requests: Vec<ClipboardRequest>) {
        if self.active.is_some() {
            for request in requests {
                match request {
                    ClipboardRequest::Copy(text) => {
                        self.clipboard = text.clone();
                        desktop.record_clip(Clip::Text(text));
                    }
                    // Native file paste uses the screenshot path published by capture.
                    ClipboardRequest::Image(png) => {
                        self.clipboard.clear();
                        desktop.record_clip(Clip::Image(png));
                    }
                    ClipboardRequest::Paste(client) => {
                        desktop.paste_text(client, self.clipboard.clone())
                    }
                }
            }
            if let Some(clip) = desktop.take_clipboard_pick() {
                match &clip {
                    Clip::Text(t) => {
                        self.clipboard = t.clone();
                        if let Some(id) = desktop.focused_client() {
                            desktop.paste_text(id, t.clone());
                        }
                    }
                    Clip::Image(p) => {
                        self.clipboard.clear();
                        if let Err(error) = desktop.publish_image_file(p) {
                            tracing::warn!(%error,"clipboard file unavailable");
                        }
                    }
                }
                desktop.record_clip(clip);
            }
        }
    }
}

#[test]
fn resize_arrows_cross_the_hotspot_in_the_drag_direction() {
    use ResizeCursor::*;
    for (shape, dx, dy) in [
        (Horizontal, 7, 0),
        (Vertical, 0, 7),
        (NwSe, 5, 5),
        (NeSw, -5, 5),
    ] {
        let arrow = resize_pointer(shape);
        let alpha = |x: i32, y: i32| arrow.bgra[((y + 12) * 24 + x + 12) as usize * 4 + 3];
        assert_eq!(alpha(0, 0), 255);
        assert!(alpha(dx, dy) > 0 && alpha(-dx, -dy) > 0);
        assert_eq!(alpha(-dy, dx), 0);
    }
}

#[test]
#[ignore = "requires installed desktop fonts and wallpaper"]
fn keyboard_overlays_override_hidden_client_cursor() {
    use crate::shell::{Shell, Task, TaskId};
    let size = (1280, 720).into();
    let mut shell = Shell::new(
        std::path::Path::new("../../distro/common/background.png"),
        false,
    )
    .unwrap();
    let id = TaskId::X11(1);
    shell.update_tasks(
        vec![Task {
            tabs: Default::default(),
            window: id,
            preview: None,
            app: None,
            title: "Test".into(),
            class: None,
            icon: None,
            minimized: false,
            active: true,
        }],
        &[],
        size,
    );
    let dir = tempfile::tempdir().unwrap();
    let mut desktop = Desktop::new(dir.path().join("native"), Some(shell), size).unwrap();
    desktop.cursor_name = None;
    desktop.input_shell().unwrap().show_switcher(id, size, &[]);
    assert_eq!(
        desktop.shell_cursor().or(desktop.cursor_name),
        Some("default")
    );
    desktop.finish_switch(false);
    assert_eq!(desktop.shell_cursor().or(desktop.cursor_name), None);
    desktop.toggle_clipboard();
    assert_eq!(
        desktop.shell_cursor().or(desktop.cursor_name),
        Some("default")
    );
    desktop.toggle_clipboard();
    assert_eq!(desktop.shell_cursor().or(desktop.cursor_name), None);
}
