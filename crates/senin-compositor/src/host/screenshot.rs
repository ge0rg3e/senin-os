use super::{Desktop, Error, Host, Modifiers, Point, Rectangle};
use crate::{
    render::Canvas,
    state::capture::{shortcut, Selection, Shortcut},
};
use x11rb::{
    connection::Connection,
    protocol::{xproto::*, Event},
    rust_connection::RustConnection,
    CURRENT_TIME, NONE,
};

pub(super) fn modifiers(state: KeyButMask) -> Modifiers {
    Modifiers {
        shift: state.contains(KeyButMask::SHIFT),
        ctrl: state.contains(KeyButMask::CONTROL),
        alt: state.contains(KeyButMask::MOD1),
        logo: state.contains(KeyButMask::MOD4),
    }
}

pub(super) struct Overlay {
    window: Window,
    selection: Selection,
    preview: Canvas,
    dirty: bool,
}

impl Overlay {
    pub fn paint(&mut self, c: &RustConnection, gc: Gcontext, depth: u8) -> Result<(), Error> {
        if self.dirty {
            self.selection.preview(&mut self.preview);
            super::present::upload(c, gc, depth, self.window, &self.preview, Point::default())?;
            c.flush()?;
            self.dirty = false;
        }
        Ok(())
    }
}

impl Host {
    pub(super) fn grab_shortcut_keys(&mut self) -> Result<(), Error> {
        let mut keys = Vec::new();
        for (i, group) in self.keysyms.chunks(self.keysyms_per_code).enumerate() {
            let mods = match group[0] {
                0xff61 => ModMask::default(),
                sym if crate::media_keys::MediaKey::from_symbol(sym).is_some() => {
                    ModMask::default()
                }
                0x73 | 0x53 => ModMask::M4 | ModMask::SHIFT,
                0x76 | 0x56 | 0xff51..=0xff54 => ModMask::M4,
                _ => continue,
            };
            for locks in [
                ModMask::default(),
                ModMask::LOCK,
                ModMask::M2,
                ModMask::LOCK | ModMask::M2,
            ] {
                keys.push((self.min_keycode + i as u8, mods | locks));
                if matches!(group[0], 0xff52 | 0xff54) {
                    keys.push((self.min_keycode + i as u8, mods | ModMask::CONTROL | locks));
                }
            }
        }
        if keys != self.shortcut_keys {
            for (code, mods) in self.shortcut_keys.drain(..) {
                self.connection.ungrab_key(code, self.root, mods)?;
            }
            for &(code, mods) in &keys {
                if let Err(error) = self
                    .connection
                    .grab_key(
                        true,
                        self.root,
                        mods,
                        code,
                        GrabMode::ASYNC,
                        GrabMode::ASYNC,
                    )?
                    .check()
                {
                    tracing::warn!(%error,"desktop shortcut unavailable in external windows");
                }
            }
            self.shortcut_keys = keys;
        }
        Ok(())
    }

    pub(super) fn shortcut_key(&mut self, desktop: &mut Desktop, event: KeyPressEvent) -> bool {
        let Some(index) = event.detail.checked_sub(self.min_keycode) else {
            return false;
        };
        let Some(&symbol) = self.keysyms.get(usize::from(index) * self.keysyms_per_code) else {
            return false;
        };
        let key_modifiers = modifiers(event.state);
        if key_modifiers.logo
            && !key_modifiers.alt
            && !key_modifiers.shift
            && !self.shell_grab
            && desktop.external_active()
        {
            if let Some(code) = super::compat::placement::shortcut(symbol, key_modifiers.ctrl) {
                if let Some(requests) = &self.window_requests {
                    let _ = requests.send(&[code]);
                }
                return true;
            }
        }
        if let Some(key) = crate::media_keys::MediaKey::from_symbol(symbol) {
            // X11 auto-repeat emits a release and press with the same timestamp.
            let repeat = self.last_release.take() == Some((event.detail, event.time));
            if (key.repeats() || !repeat)
                && !key_modifiers.ctrl
                && !key_modifiers.alt
                && !key_modifiers.logo
            {
                if let Some(shell) = desktop.input_shell() {
                    shell.media_key(key);
                }
            }
            return true;
        }
        if matches!(symbol, 0x76 | 0x56)
            && key_modifiers.logo
            && !key_modifiers.shift
            && !key_modifiers.ctrl
            && !key_modifiers.alt
        {
            if !desktop.history_open() {
                self.history_focus = self
                    .connection
                    .get_input_focus()
                    .ok()
                    .and_then(|r| r.reply().ok())
                    .map(|r| r.focus);
                if let Ok(cookie) = self.connection.query_pointer(self.window) {
                    if let Ok(pos) = cookie.reply() {
                        desktop.motion(self.logical_point(pos.win_x, pos.win_y));
                    }
                }
            }
            desktop.toggle_clipboard();
            return true;
        }
        let Some(action) = shortcut(symbol, key_modifiers) else {
            return false;
        };
        if desktop.can_capture() {
            if let Err(error) = self.begin_capture(desktop, action) {
                tracing::warn!(%error,"screenshot unavailable");
                let _ = self.close_selection();
                desktop.play_sound(crate::shell::Sound::Error);
                desktop.capture_notice("Could not capture screen");
            }
        }
        true
    }

    fn begin_capture(&mut self, desktop: &mut Desktop, action: Shortcut) -> Result<(), Error> {
        // Read the physical output, including external windows and GPU-rendered content.
        // Nested previews must never capture the surrounding host desktop.
        let c = &self.connection;
        let session = self.modes.is_some();
        let source = if session { self.root } else { self.window };
        let (w, h) = (self.size.w as u16, self.size.h as u16);
        let image = c
            .get_image(ImageFormat::Z_PIXMAP, source, 0, 0, w, h, u32::MAX)?
            .reply()?;
        let mut frame = Canvas::new(self.size);
        let dest: &mut [u8] = bytemuck::cast_slice_mut(&mut frame.pixels);
        if image.data.len() != dest.len() || image.depth != self.depth {
            return Err("unsupported screenshot format".into());
        }
        dest.copy_from_slice(&image.data);
        if action == Shortcut::Screen {
            desktop.save_screenshot(frame, Rectangle::from_size(self.size));
            return Ok(());
        }
        let window = c.generate_id()?;
        let events =
            EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION;
        c.create_window(
            self.depth,
            window,
            source,
            0,
            0,
            w,
            h,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new()
                .override_redirect(1)
                .event_mask(events | EventMask::EXPOSURE),
        )?
        .check()?;
        self.selection = Some(Overlay {
            window,
            selection: Selection::new(frame),
            preview: Canvas::new(self.size),
            dirty: true,
        });
        c.map_window(window)?.check()?;
        // Both grabs end automatically when the overlay is destroyed.
        if c.grab_keyboard(
            false,
            window,
            CURRENT_TIME,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
        )?
        .reply()?
        .status
            != GrabStatus::SUCCESS
            || c.grab_pointer(
                false,
                window,
                events,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
                window,
                NONE,
                CURRENT_TIME,
            )?
            .reply()?
            .status
                != GrabStatus::SUCCESS
        {
            return Err("could not grab screenshot input".into());
        }
        Ok(())
    }

    pub(super) fn close_selection(&mut self) -> Result<Option<Selection>, Error> {
        let Some(overlay) = self.selection.take() else {
            return Ok(None);
        };
        self.connection.destroy_window(overlay.window)?;
        self.connection.flush()?;
        Ok(Some(overlay.selection))
    }

    pub(super) fn selection_event(
        &mut self,
        desktop: &mut Desktop,
        event: &Event,
    ) -> Result<bool, Error> {
        let escape = matches!(event,Event::KeyPress(e) if self.key(*e).is_some_and(|(key,_)|key==senin_display::Key::Named(senin_display::NamedKey::Escape)));
        let Some(overlay) = &mut self.selection else {
            return Ok(false);
        };
        let point = |x: i16, y: i16| Point::from((i32::from(x), i32::from(y)));
        match event {
            Event::KeyPress(_) if escape => {
                self.close_selection()?;
            }
            Event::KeyPress(_) => {}
            Event::Expose(e) if e.window == overlay.window => overlay.dirty = true,
            Event::ButtonPress(e) if e.detail == 1 => {
                overlay.selection.anchor = Some(point(e.event_x, e.event_y));
            }
            Event::ButtonPress(e) if e.detail == 3 => {
                self.close_selection()?;
            }
            Event::ButtonRelease(e) if e.detail == 1 => {
                if let Some(selection) = self.close_selection()? {
                    selection.finish(desktop, point(e.event_x, e.event_y));
                }
            }
            Event::MotionNotify(e) => {
                let previous = overlay.selection.area;
                overlay.selection.drag(point(e.event_x, e.event_y));
                overlay.dirty |= previous != overlay.selection.area;
            }
            Event::ButtonPress(_)
            | Event::ButtonRelease(_)
            | Event::EnterNotify(_)
            | Event::LeaveNotify(_) => {}
            _ => return Ok(false),
        }
        Ok(true)
    }
}
