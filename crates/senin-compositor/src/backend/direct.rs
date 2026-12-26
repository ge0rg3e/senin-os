use crate::shell::history::Clip;
mod keyboard;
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
    render::{Canvas, Image},
    state::{
        capture::{Selection, Shortcut},
        ClipboardRequest, Desktop,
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
        let display = Scanout::open(seat)?;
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
    seat: SharedSeat,
    tty: Option<Console>,
    seat_fd: OwnedFd,
    events: mpsc::Receiver<SeatEvent>,
    size: Size,
    pointer: Point<f64>,
    resize_cursor: Option<ResizeCursor>,
    scroll: f64,
    clipboard: String,
    selection: Option<Selection>,
    stopping: Arc<AtomicBool>,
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
            seat,
            tty: Console::open().ok(),
            seat_fd,
            events,
            size,
            pointer: (f64::from(size.w) / 2.0, f64::from(size.h) / 2.0).into(),
            scroll: 0.0,
            resize_cursor: None,
            clipboard: String::new(),
            selection: None,
            stopping,
        })
    }

    fn point(&self) -> Point {
        (self.pointer.x.round() as i32, self.pointer.y.round() as i32).into()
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
        desktop.redraw |= position != before;
    }

    fn scroll(&mut self, desktop: &mut Desktop, lines: f64) {
        if self.selection.is_some() {
            return;
        }
        self.scroll += lines;
        let steps = self.scroll.trunc();
        self.scroll -= steps;
        desktop.scroll(steps as i32);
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
            let Some(event) = active.input.next() else {
                break;
            };
            drained = index < 255;
            match event {
                Event::Keyboard(KeyboardEvent::Key(event)) => {
                    let pressed = event.key_state() == KeyState::Pressed;
                    if event.seat_key_count() == u32::from(pressed) {
                        if !pressed && matches!(event.key(), 56 | 100) {
                            desktop.finish_switch(true);
                        }
                        match active.keyboard.key(event.key(), pressed) {
                            Some(Action::Key(
                                senin_display::Key::Named(senin_display::NamedKey::Escape),
                                _,
                            )) if self.selection.is_some() => {
                                self.selection = None;
                                desktop.redraw = true;
                            }
                            Some(Action::SwitchVt(vt)) => self.switch_vt(vt),
                            _ if self.selection.is_some() => {}
                            Some(Action::Capture(action)) => {
                                if desktop.can_capture() {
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
                            Some(Action::Key(key, mods)) => desktop.key(key, mods),
                            Some(Action::ToggleStart) => desktop.toggle_start(),
                            None => {}
                        }
                    }
                }
                Event::Pointer(PointerEvent::Motion(event)) => {
                    self.position(
                        desktop,
                        self.pointer.x + event.dx(),
                        self.pointer.y + event.dy(),
                    );
                }
                Event::Pointer(PointerEvent::MotionAbsolute(event)) => {
                    self.position(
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
                    self.scroll(desktop, -event.scroll_value_v120(Axis::Vertical) / 120.0)
                }
                Event::Pointer(PointerEvent::ScrollFinger(event)) => {
                    self.scroll(desktop, -event.scroll_value(Axis::Vertical) / 12.0)
                }
                Event::Pointer(PointerEvent::ScrollContinuous(event)) => {
                    self.scroll(desktop, -event.scroll_value(Axis::Vertical) / 12.0)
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

    fn draw_cursor(&self, canvas: &mut Canvas) {
        let point = self.point();
        for (row, (left, right)) in [
            (0, 0),
            (0, 1),
            (0, 2),
            (0, 3),
            (0, 4),
            (0, 5),
            (0, 6),
            (0, 7),
            (0, 8),
            (0, 9),
            (0, 10),
            (0, 7),
            (0, 6),
            (0, 6),
            (0, 7),
            (0, 7),
            (5, 8),
            (6, 8),
            (6, 7),
        ]
        .into_iter()
        .enumerate()
        {
            let y = point.y + row as i32;
            canvas.fill(
                Rectangle::new((point.x + left, y).into(), (right - left + 1, 1).into()),
                0x080c14,
            );
            if right - left > 1 && row != 10 {
                canvas.fill(
                    Rectangle::new((point.x + left + 1, y).into(), (right - left - 1, 1).into()),
                    0xf8fafc,
                );
            }
        }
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

impl Backend for Direct {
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
        "CPU/DRM/KMS"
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
        self.active
            .as_ref()
            .map_or(Duration::MAX, |active| active.keyboard.timeout())
    }

    fn poll(&mut self, desktop: &mut Desktop) -> Result<bool, Error> {
        if self.stopping.load(Ordering::Relaxed) {
            desktop.running = false;
            return Ok(true);
        }
        self.seat.borrow_mut().dispatch(0)?;
        while let Ok(event) = self.events.try_recv() {
            match event {
                SeatEvent::Enable if self.active.is_none() => {
                    let active = Active::open(&self.seat)?;
                    self.size = active.display.size();
                    desktop.resize(self.size);
                    desktop.speech_active(true);
                    desktop.redraw = true;
                    self.position(desktop, self.pointer.x, self.pointer.y);
                    self.active = Some(active);
                }
                SeatEvent::Disable => {
                    desktop.speech_active(false);
                    self.active.take();
                    self.selection = None;
                    desktop.stop_recording();
                    desktop.leave();
                    self.scroll = 0.0;
                    self.seat.borrow_mut().disable()?;
                }
                SeatEvent::Enable => {}
            }
        }
        if let Some(active) = &mut self.active {
            active.display.dispatch()?;
        }
        self.input(desktop)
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
        if canvas.size != self.size {
            *canvas = Canvas::new(self.size);
        }
        if let Some(selection) = &self.selection {
            selection.preview(canvas);
            desktop.redraw = false;
        } else {
            desktop.render(canvas, None);
        }
        if let Some(shape) = self.resize_cursor {
            let arrow = resize_pointer(shape);
            let origin = self.point() - (arrow.size.w / 2, arrow.size.h / 2).into();
            canvas.overlay(Rectangle::new(origin, arrow.size), arrow, 255);
        } else {
            self.draw_cursor(canvas);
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
