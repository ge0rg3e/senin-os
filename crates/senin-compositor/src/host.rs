use crate::shell::history::Clip;
use std::{
    os::fd::{AsFd, BorrowedFd},
    sync::mpsc::Receiver,
    time::{Duration, Instant, SystemTime},
};

use senin_display::{Key, Modifiers, NamedKey, MAX_HEIGHT, MAX_WIDTH};
use x11rb::{
    connection::{Connection, RequestConnection},
    protocol::{randr, xinput as xi, xproto::*, Event},
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
    COPY_FROM_PARENT,
};

use crate::{
    geometry::{Point, Rectangle, Size},
    state::{ClipboardRequest, Desktop, ExternalCommand},
    Error,
};

mod clipboard;
mod compat;
pub(crate) mod cursor;
use crate::gpu;
mod glass;
mod input;
mod modes;
mod overlay;
pub(crate) mod present;
mod screenshot;
pub(crate) mod window_menu;
mod xdnd;
use present::Presentation;

const DEFAULT_HZ: f64 = 60.0;

/// A nested test output. Native clients communicate only with Senin's socket.
pub(crate) struct Host {
    connection: RustConnection,
    window: u32,
    root: u32,
    gc: u32,
    depth: u8,
    menu_atom: Atom,
    protocols: Atom,
    delete: Atom,
    min_keycode: u8,
    keysyms_per_code: usize,
    keysyms: Vec<u32>,
    super_tap: crate::super_tap::SuperTap,
    history_focus: Option<Window>,
    randr: bool,
    modes: Option<modes::Modes>,
    input: Option<input::Devices>,
    gpu: Option<gpu::Renderer>,
    window_updates: Option<Receiver<compat::Windows>>,
    window_requests: Option<std::os::unix::net::UnixDatagram>,
    reduced_motion: std::sync::Arc<std::sync::atomic::AtomicBool>,
    clipboard: clipboard::Clipboard,
    xdnd: Option<xdnd::Source>,
    keyboard_focus: bool,
    login_background: bool,
    root_wallpaper: Option<(u64, Size, Size)>,
    login_cursor: Option<cursor::LoginCursor>,
    resize_cursors: cursor::ResizeCursors,
    selection: Option<screenshot::Overlay>,
    shortcut_keys: Vec<(u8, ModMask)>,
    last_release: Option<(u8, u32)>,
    shell_grab: bool,
    switch_pointer_grab: bool,
    tab_code: Option<u8>,
    manager_code: Option<u8>,
    shell_overlays: Vec<overlay::Overlay>,
    drag_overlay: Option<overlay::DragOverlay>,
    moving_frame: Option<Window>,
    external_snap: Option<(Window, Rectangle)>,
    snap_overlay: Option<overlay::SnapOverlay>,
    file_drag_overlay: Option<overlay::Overlay>,
    desktop_frame: Option<u32>,
    external_frames: Vec<compat::ExternalFrame>,
    frames_below_desktop: usize,
    picker_above: bool,
    desktop_shape: Option<Vec<Rectangle>>,
    last_poll: SystemTime,
    last_device_sound: Option<(crate::shell::Sound, Instant)>,
    pub frame_interval: Duration,
    pub refresh_hz: u16,
    presentation: Presentation,
    pub size: Size,
    logical: Size,
}

impl Host {
    pub(crate) fn external_window_updates(&self) -> bool {
        self.window_updates.is_some()
    }

    pub fn new(session: bool) -> Result<Self, Error> {
        let (connection, screen_number) = x11rb::connect(None)?;
        let setup = connection.setup();
        let screen = &setup.roots[screen_number];
        let depth = screen.root_depth;
        let order = if cfg!(target_endian = "little") {
            ImageOrder::LSB_FIRST
        } else {
            ImageOrder::MSB_FIRST
        };
        let supported_format = setup.pixmap_formats.iter().any(|format| {
            format.depth == depth && format.bits_per_pixel == 32 && format.scanline_pad == 32
        });
        let supported_visual = screen
            .allowed_depths
            .iter()
            .flat_map(|depth| &depth.visuals)
            .any(|visual| {
                visual.visual_id == screen.root_visual
                    && visual.class == VisualClass::TRUE_COLOR
                    && (visual.red_mask, visual.green_mask, visual.blue_mask)
                        == (0xff0000, 0x00ff00, 0x0000ff)
            });
        if !supported_format || !supported_visual || setup.image_byte_order != order {
            return Err(
                "the X11 preview requires a native-endian, 32-bit RGB framebuffer layout".into(),
            );
        }
        let size = if session {
            output_size(screen.width_in_pixels, screen.height_in_pixels)
        } else {
            output_size(
                screen.width_in_pixels.saturating_sub(48).clamp(1, 1200),
                screen.height_in_pixels.saturating_sub(80).clamp(1, 800),
            )
        };
        let window = connection.generate_id()?;
        let gc = connection.generate_id()?;
        connection
            .create_window(
                COPY_FROM_PARENT as u8,
                window,
                screen.root,
                0,
                0,
                size.w as u16,
                size.h as u16,
                0,
                WindowClass::INPUT_OUTPUT,
                COPY_FROM_PARENT,
                &CreateWindowAux::new()
                    .background_pixel(screen.black_pixel)
                    .event_mask(
                        EventMask::EXPOSURE
                            | EventMask::VISIBILITY_CHANGE
                            | EventMask::STRUCTURE_NOTIFY
                            | EventMask::FOCUS_CHANGE
                            | EventMask::ENTER_WINDOW
                            | EventMask::LEAVE_WINDOW
                            | EventMask::POINTER_MOTION
                            | EventMask::BUTTON_PRESS
                            | EventMask::BUTTON_RELEASE
                            | EventMask::KEY_PRESS
                            | EventMask::KEY_RELEASE,
                    ),
            )?
            .check()?;
        connection
            .create_gc(gc, window, &CreateGCAux::new().graphics_exposures(0))?
            .check()?;
        let atom = |name| -> Result<Atom, Error> {
            Ok(connection.intern_atom(false, name)?.reply()?.atom)
        };
        let menu_atom = atom(window_menu::MENU)?;
        let protocols = atom(b"WM_PROTOCOLS")?;
        let delete = atom(b"WM_DELETE_WINDOW")?;
        connection.change_property32(
            PropMode::REPLACE,
            window,
            protocols,
            AtomEnum::ATOM,
            &[delete],
        )?;
        connection.change_property32(
            PropMode::REPLACE,
            window,
            atom(b"_NET_WM_PID")?,
            AtomEnum::CARDINAL,
            &[std::process::id()],
        )?;
        if session {
            let motif = atom(b"_MOTIF_WM_HINTS")?;
            connection.change_property32(
                PropMode::REPLACE,
                window,
                motif,
                motif,
                &[2, 0, 0, 0, 0],
            )?;
        }
        connection.change_property8(
            PropMode::REPLACE,
            window,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            b"Senin Desktop",
        )?;
        connection.change_property8(
            PropMode::REPLACE,
            window,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            b"senin\0Senin\0",
        )?;
        let x11_apps = session && std::env::var_os("SENIN_X11_APPS").is_some();
        if x11_apps {
            if let Err(error) = compat::retain_window(&connection, window) {
                tracing::debug!(%error, "could not retain desktop pixels under X11 windows");
            }
        }
        let login_background = x11_apps && std::env::var_os("SENIN_LOGIN_DISPLAY").is_some();
        if login_background {
            // Paint exposed regions with the sign-in image until the first swap.
            let background = connection.generate_id()?;
            connection.create_pixmap(depth, background, window, size.w as u16, size.h as u16)?;
            connection.copy_area(
                screen.root,
                background,
                gc,
                0,
                0,
                0,
                0,
                size.w as u16,
                size.h as u16,
            )?;
            connection.change_window_attributes(
                window,
                &ChangeWindowAttributesAux::new().background_pixmap(background),
            )?;
            connection.free_pixmap(background)?;
        }
        connection.map_window(window)?.check()?;
        let renderer = std::env::var("SENIN_RENDERER");
        let gpu = match renderer.as_deref() {
            Ok("software") => None,
            mode => match gpu::Renderer::new(window, screen.root_visual, mode == Ok("egl")) {
                Ok(renderer) => Some(renderer),
                Err(error) => {
                    tracing::info!(%error, "using the CPU desktop renderer");
                    None
                }
            },
        };
        let min_keycode = setup.min_keycode;
        let root = screen.root;
        let mut host = Self {
            resize_cursors: cursor::ResizeCursors::new(&connection, screen_number).unwrap_or_else(
                |error| {
                    tracing::warn!(%error, "could not load resize cursors");
                    Default::default()
                },
            ),
            connection,
            window,
            root,
            gc,
            depth,
            menu_atom,
            protocols,
            delete,
            min_keycode,
            keysyms_per_code: 0,
            keysyms: Vec::new(),
            super_tap: Default::default(),
            history_focus: None,
            randr: false,
            input: None,
            modes: session.then(modes::Modes::default),
            gpu,
            window_updates: None,
            window_requests: None,
            reduced_motion: Default::default(),
            selection: None,
            shortcut_keys: Vec::new(),
            last_release: None,
            shell_grab: false,
            switch_pointer_grab: false,
            tab_code: None,
            manager_code: None,
            clipboard: clipboard::Clipboard::default(),
            xdnd: None,
            keyboard_focus: false,
            login_background,
            root_wallpaper: None,
            login_cursor: None,
            shell_overlays: Vec::new(),
            drag_overlay: None,
            moving_frame: None,
            external_snap: None,
            snap_overlay: None,
            file_drag_overlay: None,
            desktop_frame: None,
            external_frames: Vec::new(),
            frames_below_desktop: 0,
            picker_above: false,
            desktop_shape: None,
            last_poll: SystemTime::now(),
            last_device_sound: None,
            frame_interval: Duration::from_secs_f64(1.0 / DEFAULT_HZ),
            refresh_hz: 0,
            presentation: Presentation::default(),
            logical: size,
            size,
        };
        host.watch_outputs();
        host.refresh_output();
        if x11_apps {
            host.connection
                .set_selection_owner(window, menu_atom, x11rb::CURRENT_TIME)?
                .check()?;
            host.reserve_taskbar()?;
            let (updates, requests) = compat::start(window, host.reduced_motion.clone())?;
            host.window_updates = Some(updates);
            host.window_requests = Some(requests);
            if let Err(error) = host.clipboard.enable_x11(&host.connection, root, window) {
                tracing::warn!(%error, "could not enable the X11 clipboard");
            }
        }
        host.refresh_keys()?;
        Ok(host)
    }

    // Openbox expects the reserved edge in physical root coordinates.
    fn reserve_taskbar(&self) -> Result<(), Error> {
        let work = crate::shell::Shell::work_area(self.logical).map_output(self.logical, self.size);
        let bottom = (self.size.h - work.size.h).max(0) as u32;
        let strut = [
            0,
            0,
            0,
            bottom,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            (self.size.w - 1) as u32,
        ];
        for (name, count) in [("_NET_WM_STRUT", 4), ("_NET_WM_STRUT_PARTIAL", 12)] {
            let atom = self
                .connection
                .intern_atom(false, name.as_bytes())?
                .reply()?
                .atom;
            self.connection.change_property32(
                PropMode::REPLACE,
                self.window,
                atom,
                AtomEnum::CARDINAL,
                &strut[..count],
            )?;
        }
        Ok(())
    }

    pub fn update_clipboard(&mut self, desktop: &mut Desktop, requests: Vec<ClipboardRequest>) {
        self.clipboard.expire(&self.connection);
        for request in requests {
            let result = match request {
                ClipboardRequest::Image(png) => {
                    desktop.record_clip(Clip::Image(png.clone()));
                    self.clipboard
                        .copy_image(&self.connection, self.window, png)
                }
                _ if !self.keyboard_focus => continue,
                ClipboardRequest::Copy(text) => {
                    desktop.record_clip(Clip::Text(text.clone()));
                    self.clipboard.copy(&self.connection, self.window, text)
                }
                ClipboardRequest::Paste(client) => self
                    .clipboard
                    .paste(&self.connection, self.window, client)
                    .map(|text| {
                        if let Some(text) = text {
                            desktop.paste_text(client, text);
                        }
                    }),
            };
            if let Err(error) = result {
                tracing::debug!(%error, "clipboard request failed");
            }
        }
        if let Some(clip) = desktop.take_clipboard_pick() {
            if let Err(error) = self.activate_clip(desktop, clip) {
                tracing::warn!(%error,"clipboard selection failed")
            }
        }
        if !desktop.history_open() {
            self.history_focus = None;
        }
    }

    fn activate_clip(&mut self, desktop: &mut Desktop, clip: Clip) -> Result<(), Error> {
        let c = &self.connection;
        match &clip {
            Clip::Text(text) => self.clipboard.copy(c, self.window, text.clone())?,
            Clip::Image(png) => {
                self.clipboard.copy_image(c, self.window, png.clone())?;
                desktop.publish_image_file(png)?;
            }
        }
        desktop.record_clip(clip.clone());
        let focus = c.get_input_focus()?.reply()?.focus;
        if self.history_focus != Some(focus) {
            return Ok(());
        }
        if focus == self.window {
            if let (Some(client), Clip::Text(text)) = (desktop.focused_client(), clip) {
                desktop.paste_text(client, text)
            }
        } else if self.window_updates.is_some() && focus > 1 {
            // Keep focus on the original X11 input. Let the client request its preferred format.
            let code = |sym| {
                self.keysyms
                    .chunks(self.keysyms_per_code)
                    .position(|g| g[0] == sym)
                    .map(|i| self.min_keycode + i as u8)
            };
            if let (Some(ctrl), Some(v)) = (code(0xffe3), code(0x76)) {
                let mask = c.query_pointer(self.root)?.reply()?.mask;
                if mask.intersects(
                    KeyButMask::MOD4 | KeyButMask::CONTROL | KeyButMask::SHIFT | KeyButMask::MOD1,
                ) {
                    return Ok(());
                }
                for (kind, key) in [
                    (KEY_PRESS_EVENT, ctrl),
                    (KEY_PRESS_EVENT, v),
                    (KEY_RELEASE_EVENT, v),
                    (KEY_RELEASE_EVENT, ctrl),
                ] {
                    x11rb::protocol::xtest::fake_input(c, kind, key, 0, self.root, 0, 0, 0)?
                        .check()?;
                }
            }
        }
        Ok(())
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.connection.stream().as_fd()
    }

    pub fn retain_background(&self, frame: &crate::render::Canvas) -> Result<(), Error> {
        // Xorg holds a reference to the background after the client disconnects.
        let mut scaled;
        let frame = if frame.size == self.size {
            frame
        } else {
            scaled = crate::render::Canvas::new(self.size);
            scaled.scale_from(frame);
            &scaled
        };
        let c = &self.connection;
        let pixmap = c.generate_id()?;
        c.create_pixmap(
            self.depth,
            pixmap,
            self.root,
            frame.size.w as u16,
            frame.size.h as u16,
        )?
        .check()?;
        self.upload(pixmap, frame, Point::default())?;
        c.change_window_attributes(
            self.root,
            &ChangeWindowAttributesAux::new().background_pixmap(pixmap),
        )?
        .check()?;
        c.free_pixmap(pixmap)?.check()?;
        Ok(())
    }

    pub fn focus_greeter(&mut self) -> Result<(), Error> {
        match cursor::LoginCursor::new(&self.connection, self.window, self.depth) {
            Ok(mut cursor) => {
                let q = self.connection.query_pointer(self.window)?.reply()?;
                cursor.move_to(
                    &self.connection,
                    (i32::from(q.win_x), i32::from(q.win_y)).into(),
                )?;
                self.login_cursor = Some(cursor);
            }
            Err(error) => tracing::warn!(%error,"using the X11 cursor at login"),
        }
        self.connection
            .set_input_focus(InputFocus::PARENT, self.window, x11rb::CURRENT_TIME)?
            .check()?;
        Ok(())
    }

    #[cfg(feature = "gbm-backend")]
    pub fn enable_dma(&self, server: &mut crate::wayland::Server) -> Result<(), Error> {
        self.gpu
            .as_ref()
            .ok_or("DMA-BUF requires hardware EGL")?
            .enable_dma(server)
    }

    pub fn renderer_name(&self) -> &str {
        self.gpu
            .as_ref()
            .map_or("CPU/X11", |gpu| gpu.description.as_str())
    }

    pub fn uses_egl(&self) -> bool {
        self.gpu.is_some()
    }

    fn watch_outputs(&mut self) {
        let connection = &self.connection;
        let version = connection
            .extension_information(randr::X11_EXTENSION_NAME)
            .ok()
            .flatten()
            .and_then(|_| randr::query_version(connection, 1, 3).ok())
            .and_then(|request| request.reply().ok());
        if version.is_some_and(|version| (version.major_version, version.minor_version) >= (1, 3)) {
            self.randr = randr::select_input(
                connection,
                self.root,
                randr::NotifyMask::SCREEN_CHANGE
                    | randr::NotifyMask::CRTC_CHANGE
                    | randr::NotifyMask::OUTPUT_CHANGE,
            )
            .ok()
            .is_some_and(|request| request.check().is_ok());
        }
    }

    fn refresh_output(&mut self) {
        let refresh_hz = self.randr.then(|| self.output_hz()).flatten();
        self.refresh_hz = refresh_hz.map_or(0, |hz| hz.round() as u16);
        let hz = refresh_hz.unwrap_or(DEFAULT_HZ);
        self.frame_interval = Duration::from_secs_f64(1.0 / hz);
        tracing::debug!(
            hz,
            randr = refresh_hz.is_some(),
            "nested output frame target"
        );
    }

    fn output_hz(&self) -> Option<f64> {
        let connection = &self.connection;
        let origin = connection
            .translate_coordinates(self.window, self.root, 0, 0)
            .ok()?
            .reply()
            .ok()?;
        let bounds = Rectangle::new(
            (i32::from(origin.dst_x), i32::from(origin.dst_y)).into(),
            self.size,
        );
        let resources = randr::get_screen_resources_current(connection, self.root)
            .ok()?
            .reply()
            .ok()?;
        let active = resources
            .crtcs
            .into_iter()
            .filter_map(|crtc| {
                let info = randr::get_crtc_info(connection, crtc, resources.config_timestamp)
                    .ok()?
                    .reply()
                    .ok()?;
                let output = Rectangle::new(
                    (i32::from(info.x), i32::from(info.y)).into(),
                    (i32::from(info.width), i32::from(info.height)).into(),
                );
                let overlap = bounds.intersection(output)?;
                let mode = resources.modes.iter().find(|mode| mode.id == info.mode)?;
                Some((overlap.size.w * overlap.size.h, mode))
            })
            .max_by_key(|(overlap, _)| *overlap)?;
        mode_hz(active.1)
    }

    fn refresh_keys(&mut self) -> Result<(), Error> {
        let count = self.connection.setup().max_keycode - self.min_keycode + 1;
        let reply = self
            .connection
            .get_keyboard_mapping(self.min_keycode, count)?
            .reply()?;
        self.keysyms_per_code = usize::from(reply.keysyms_per_keycode);
        self.keysyms = reply.keysyms;
        if self.window_updates.is_some() {
            self.grab_shortcut_keys()?;
            let escape = self
                .keysyms
                .chunks(self.keysyms_per_code)
                .position(|group| group.first() == Some(&0xff1b))
                .map(|index| self.min_keycode + index as u8);
            if escape != self.manager_code {
                if let Some(old) = self.manager_code.take() {
                    self.connection.ungrab_key(old, self.root, ModMask::ANY)?;
                }
                self.manager_code = escape;
                if let Some(code) = escape {
                    for locks in [
                        ModMask::default(),
                        ModMask::LOCK,
                        ModMask::M2,
                        ModMask::LOCK | ModMask::M2,
                    ] {
                        if let Err(error) = self
                            .connection
                            .grab_key(
                                true,
                                self.root,
                                ModMask::CONTROL | ModMask::SHIFT | locks,
                                code,
                                GrabMode::ASYNC,
                                GrabMode::ASYNC,
                            )?
                            .check()
                        {
                            tracing::warn!(%error, "Ctrl+Shift+Esc unavailable for external windows");
                        }
                    }
                }
            }
            let code = self
                .keysyms
                .chunks(self.keysyms_per_code)
                .position(|group| group.first() == Some(&0xff09))
                .map(|index| self.min_keycode + index as u8);
            if code != self.tab_code {
                if let Some(old) = self.tab_code.take() {
                    self.connection.ungrab_key(old, self.root, ModMask::ANY)?;
                }
                self.tab_code = code;
                if let Some(tab) = code {
                    // Keep Alt+Tab available with Caps Lock or Num Lock enabled.
                    for locks in [
                        ModMask::default(),
                        ModMask::LOCK,
                        ModMask::M2,
                        ModMask::LOCK | ModMask::M2,
                    ] {
                        for modifiers in [ModMask::M1, ModMask::M1 | ModMask::SHIFT] {
                            if let Err(error) = self
                                .connection
                                .grab_key(
                                    true,
                                    self.root,
                                    modifiers | locks,
                                    tab,
                                    GrabMode::ASYNC,
                                    GrabMode::ASYNC,
                                )?
                                .check()
                            {
                                tracing::warn!(%error,"Alt+Tab unavailable for external windows");
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub fn update_cursor(&mut self, desktop: &Desktop) -> Result<(), Error> {
        if self.login_cursor.is_none() {
            let shape = if self.selection.is_some() {
                None
            } else {
                desktop.resize_cursor()
            };
            self.resize_cursors.set(
                &self.connection,
                self.window,
                shape,
                self.selection.is_none() && desktop.menu_pointer() == Some(true),
            )?;
        }
        Ok(())
    }

    pub fn poll(&mut self, desktop: &mut Desktop) -> Result<bool, Error> {
        self.reduced_motion.store(
            desktop.reduced_motion(),
            std::sync::atomic::Ordering::Relaxed,
        );
        // Wall time includes suspend on Linux. Repaint even if the driver sends
        // no Expose event after restoring scanout.
        let now = SystemTime::now();
        let resumed = now
            .duration_since(self.last_poll)
            .is_ok_and(|gap| gap >= Duration::from_secs(2));
        self.last_poll = now;
        if resumed {
            self.close_selection()?;
            desktop.redraw = true;
            if let Some(input) = &mut self.input {
                input.changed = true;
            }
            self.refresh_keys()?;
        }
        if self.modes.is_some() && desktop.input_shell().is_some() {
            let input = self.input.get_or_insert_with(input::Devices::default);
            if input.update(&self.connection, self.root, desktop) {
                self.refresh_keys()?;
            }
        }
        if let Some(windows) = self
            .window_updates
            .as_ref()
            .and_then(|updates| updates.try_iter().last())
        {
            if self.desktop_frame != windows.desktop_frame {
                self.desktop_frame = windows.desktop_frame;
                self.desktop_shape = None;
            }
            if self.external_frames != windows.external_frames
                || self.frames_below_desktop
                    != windows.external_frames.len() - windows.above_desktop.len()
            {
                self.invalidate_overlay_backdrops();
            }
            self.moving_frame = windows.moving_frame;
            self.external_frames = windows.external_frames;
            // QueryTree returns siblings bottom to top. The frames above the
            // desktop form a suffix, even when two windows have equal bounds.
            self.frames_below_desktop = self.external_frames.len() - windows.above_desktop.len();
            desktop.has_external_frames = !self.external_frames.is_empty();
            desktop.set_external_tasks(windows.tasks);
            desktop.set_external_windows(
                windows.above_desktop,
                self.external_frames
                    .iter()
                    .map(|f| (f.client, self.logical_rectangle(f.bounds), f.radius))
                    .collect(),
                windows.fullscreen,
            );
        }
        // Openbox grabs motion during an external move. Query only while its
        // placement tracker owns a drag, including when the frame hits a stop.
        let snap = if let Some(frame) = self.moving_frame {
            let p = self.connection.query_pointer(self.root)?.reply()?;
            let point = (i32::from(p.root_x), i32::from(p.root_y)).into();
            let work = desktop.usable().map_output(self.logical, self.size);
            crate::windows::Mode::edge(point, self.size, work)
                .filter(|_| p.mask.contains(KeyButMask::BUTTON1))
                .map(|mode| (frame, mode.placement(self.size, work)))
        } else {
            None
        };
        if self.external_snap != snap {
            self.external_snap = snap;
            desktop.redraw = true;
        }
        let raw_keys = self.input.as_ref().is_some_and(|devices| devices.raw_keys);
        let mut login_position = None;
        let mut motion: Option<Point> = None;
        let mut drained = false;
        // X11 sends no more motion to us while crossing an external client
        // between the taskbar and the preview's separate overlay window.
        let mut check_preview = desktop.crossing_preview_gap();
        let mut output_changed = resumed;
        for _ in 0..256 {
            let Some(event) = self.connection.poll_for_event()? else {
                drained = true;
                break;
            };
            if self.selection.is_some() && self.selection_event(desktop, &event)? {
                continue;
            }
            if self.login_cursor.is_some() {
                let at = |x: i16, y: i16| Some(Point::from((i32::from(x), i32::from(y))));
                login_position = match &event {
                    Event::MotionNotify(e) => at(e.event_x, e.event_y),
                    Event::EnterNotify(e) => at(e.event_x, e.event_y),
                    Event::ButtonPress(e) | Event::ButtonRelease(e) => at(e.event_x, e.event_y),
                    _ => login_position,
                };
            }
            if let Event::MotionNotify(event) = event {
                if event.event == self.window
                    && (desktop.drag_window().is_some()
                        || desktop.resizing()
                        || desktop.dragging_files())
                {
                    motion = Some(self.logical_point(event.event_x, event.event_y));
                    continue;
                }
            }
            if let Some(point) = motion.take() {
                desktop.motion(point);
            }
            if let Err(error) = xdnd::event(&self.connection, &mut self.xdnd, &event) {
                tracing::debug!(%error, "could not process XDND event");
            }
            match self.clipboard.event(&self.connection, &event) {
                Ok(Some((client, text))) if self.keyboard_focus => desktop.paste_text(client, text),
                Err(error) => tracing::debug!(%error, "could not transfer the X11 selection"),
                _ => {}
            }
            if let Some(clip) = self.clipboard.observed() {
                desktop.record_clip(clip)
            }
            match event {
                Event::Expose(_) => desktop.redraw = true,
                Event::MapNotify(event) if event.window == self.window => desktop.redraw = true,
                Event::VisibilityNotify(event)
                    if event.window == self.window && event.state != Visibility::FULLY_OBSCURED =>
                {
                    desktop.redraw = true;
                }
                Event::ConfigureNotify(event) if event.window == self.window => {
                    self.size = output_size(event.width, event.height);

                    output_changed = true;
                }
                Event::RandrNotify(_) | Event::RandrScreenChangeNotify(_) => output_changed = true,
                Event::ClientMessage(event)
                    if event.type_ == self.menu_atom
                        && event.format == 32
                        && event.window == self.window =>
                {
                    let [x, y, ..] = event.data.as_data32();
                    if let Err(error) = self.open_window_menu(desktop, x as i16, y as i16) {
                        tracing::debug!(%error, "could not open window menu");
                    }
                }
                Event::ClientMessage(event)
                    if event.type_ == self.protocols
                        && event.data.as_data32()[0] == self.delete =>
                {
                    desktop.running = false
                }
                Event::DestroyNotify(event) if event.window == self.window => {
                    desktop.running = false
                }
                Event::FocusIn(event)
                    if event.event == self.window
                        && !matches!(event.mode, NotifyMode::GRAB | NotifyMode::UNGRAB)
                        && event.detail != NotifyDetail::POINTER =>
                {
                    desktop.redraw = true;
                    self.keyboard_focus = true;
                    desktop.speech_active(true);
                }
                Event::FocusOut(event)
                    if event.event == self.window
                        && !matches!(event.mode, NotifyMode::GRAB | NotifyMode::UNGRAB)
                        && event.detail != NotifyDetail::POINTER =>
                {
                    if !raw_keys {
                        self.super_tap = Default::default();
                    }
                    self.keyboard_focus = false;
                    desktop.speech_active(false);
                    desktop.stop_recording();
                    if !desktop.pointer_grab_active() {
                        desktop.leave();
                    }
                }
                Event::LeaveNotify(event)
                    if event.mode != NotifyMode::GRAB
                        && (event.event == self.window || self.is_shell_overlay(event.event))
                        && desktop.tracking_preview()
                        && !desktop.pointer_grab_active() =>
                {
                    check_preview = true;
                }
                // Mapping the switcher over the pointer can itself produce LeaveNotify.
                Event::LeaveNotify(event)
                    if event.mode != NotifyMode::GRAB
                        && event.event == self.window
                        && desktop.drag_window().is_none()
                        && !desktop.pointer_grab_active()
                        && !desktop.switching() =>
                {
                    desktop.leave()
                }
                // Mapping the switcher under a stationary cursor must not
                // override the selection made with the keyboard.
                Event::EnterNotify(_) if desktop.switching() => {}
                Event::EnterNotify(event) => desktop.motion(self.point(
                    event.event,
                    event.event_x,
                    event.event_y,
                    event.root_x,
                    event.root_y,
                )),
                Event::MotionNotify(event) => desktop.motion(self.point(
                    event.event,
                    event.event_x,
                    event.event_y,
                    event.root_x,
                    event.root_y,
                )),
                Event::XinputRawKeyPress(event) => self.track_press(event.detail),
                Event::XinputRawKeyRelease(event) => {
                    if self.super_tap.release(event.detail) {
                        desktop.toggle_start();
                    }
                }
                Event::XinputRawButtonPress(_) => {
                    self.super_tap.cancel();
                    let pos = self.connection.query_pointer(self.root)?.reply()?;
                    // Context menus live in separate overlay windows. Let them
                    // handle their own clicks before dismissing outside panels.
                    if !self.is_shell_overlay(pos.child) {
                        desktop.external_pointer_press(self.logical_point(pos.root_x, pos.root_y));
                    }
                    if desktop.history_open() {
                        let p = self.logical_point(pos.root_x, pos.root_y);
                        let size = desktop.output;
                        if desktop.input_shell().is_some_and(|shell| {
                            shell.history.bounds(size).is_none_or(|b| !b.contains(p))
                        }) {
                            desktop.toggle_clipboard();
                        }
                    }
                }
                Event::XinputRawButtonRelease(event) if event.detail == 1 => {
                    // A drag that leaves the desktop window no longer produces a
                    // normal ButtonRelease for us. Use the raw release and the
                    // current root pointer position to finish the drag over an
                    // external X11 client.
                    if desktop.pointer_grab_active() {
                        let pos = self.connection.query_pointer(self.root)?.reply()?;
                        desktop.motion(self.logical_point(pos.root_x, pos.root_y));
                        desktop.button(false);
                    }
                }
                Event::ButtonPress(event) => {
                    self.super_tap.cancel();
                    desktop.modifiers = screenshot::modifiers(event.state);
                    // ButtonPress is the path used for clicks delivered to
                    // X11 clients. Raw button events are not guaranteed when
                    // an external window owns the pointer, so dismiss shell
                    // panels here as well.
                    if event.event == self.window {
                        desktop
                            .external_pointer_press(self.logical_point(event.root_x, event.root_y));
                    }
                    desktop.motion(self.point(
                        event.event,
                        event.event_x,
                        event.event_y,
                        event.root_x,
                        event.root_y,
                    ));
                    match event.detail {
                        1 => desktop.button(true),
                        2 => desktop.middle_click(),
                        3 => desktop.context_menu(),
                        4 => desktop.scroll(1),
                        5 => desktop.scroll(-1),
                        8 | 9 => desktop.navigation_button(event.detail == 9, true),
                        _ => {}
                    }
                }
                Event::ButtonRelease(event) if matches!(event.detail, 8 | 9) => {
                    desktop.navigation_button(event.detail == 9, false);
                }
                Event::ButtonRelease(event) if event.detail == 1 => {
                    desktop.modifiers = screenshot::modifiers(event.state);
                    desktop.motion(self.point(
                        event.event,
                        event.event_x,
                        event.event_y,
                        event.root_x,
                        event.root_y,
                    ));
                    desktop.button(false);
                }
                Event::KeyRelease(event) => {
                    #[cfg(feature = "wayland-backend")]
                    desktop.raw_key(event.detail, false);
                    self.last_release = Some((event.detail, event.time));
                    // X11 can omit raw releases during our shortcut grabs. The
                    // tracker consumes each release once even if both events arrive.
                    if self.super_tap.release(event.detail.into()) {
                        desktop.toggle_start();
                    }
                    if let Some(code) = event.detail.checked_sub(self.min_keycode) {
                        let offset = usize::from(code) * self.keysyms_per_code;
                        if self.keysyms.get(offset) == Some(&0xffbf) {
                            if let Some(greeter) = &mut desktop.greeter {
                                desktop.redraw |= greeter.reveal(false);
                            }
                        }
                        if matches!(self.keysyms.get(offset), Some(0xffe9 | 0xffea)) {
                            desktop.finish_switch(true);
                        }
                    }
                }
                Event::KeyPress(event) => {
                    self.track_press(event.detail.into());
                    if self.shortcut_key(desktop, event) {
                        continue;
                    }
                    if let Some((key, modifiers)) = self.key(event) {
                        desktop.key_with_code(key, modifiers, Some(event.detail));
                    } else {
                        #[cfg(feature = "wayland-backend")]
                        desktop.raw_key(event.detail, true);
                    }
                }
                Event::XinputHierarchy(event) => {
                    self.super_tap = Default::default();
                    if let Some(devices) = &mut self.input {
                        devices.changed = true;
                    }
                    if let Some(sound) = device_sound(event.flags) {
                        let now = Instant::now();
                        if should_play_device_sound(&mut self.last_device_sound, sound, now) {
                            desktop.play_sound(sound);
                        }
                    }
                }
                Event::MappingNotify(_) => self.refresh_keys()?,
                Event::Error(error) => return Err(format!("X11 request failed: {error:?}").into()),
                _ => {}
            }

            if !desktop.running {
                break;
            }
        }
        if let Some(point) = motion {
            desktop.motion(point);
        }
        if check_preview && desktop.tracking_preview() && !desktop.pointer_grab_active() {
            let pos = self.connection.query_pointer(self.root)?.reply()?;
            let point = self.logical_point(pos.root_x, pos.root_y);
            let output = desktop.output;
            if desktop.input_shell().is_some_and(|s| {
                s.preview_bridge(output, point.to_f64()) || s.pointer_over(output, point.to_f64())
            }) {
                desktop.motion(point);
            } else {
                desktop.leave();
            }
        }
        if output_changed {
            self.close_selection()?;
        }
        if let Some(overlay) = &mut self.selection {
            if let Err(error) = overlay.paint(&self.connection, self.gc, self.depth) {
                tracing::warn!(%error, "could not display screenshot selection");
                self.close_selection()?;
            }
        }
        if self.randr && desktop.running {
            if let Some(modes) = &mut self.modes {
                if modes.poll(&self.connection, self.root, desktop, output_changed) {
                    let screen = self.connection.get_geometry(self.root)?.reply()?;
                    let size = output_size(screen.width, screen.height);
                    if size != self.size {
                        self.connection
                            .configure_window(
                                self.window,
                                &ConfigureWindowAux::new()
                                    .width(size.w as u32)
                                    .height(size.h as u32),
                            )?
                            .check()?;
                    }
                    output_changed = true;
                }
            }
        }
        if output_changed && desktop.running {
            let (w, h) = modes::logical(
                (self.size.w as u16, self.size.h as u16),
                desktop.display_status.scale.max(100),
            );
            self.logical = (i32::from(w), i32::from(h)).into();
            if self.window_updates.is_some() {
                self.reserve_taskbar()?;
            }
            desktop.resize(self.logical);
            self.refresh_output();
        }
        if let (Some(cursor), Some(position)) = (&mut self.login_cursor, login_position) {
            cursor.move_to(&self.connection, position)?;
        }
        // A focus request raises every native window together. Route keys to
        // transient panels without changing the active X11 client or stacking.
        let panel_grab = desktop.shell_needs_keyboard_grab();
        if self.window_updates.is_some() && (desktop.switching() || panel_grab) && !self.shell_grab
        {
            if desktop.switching() {
                // Capture on the X11 monitor thread, once per Alt+Tab session.
                if let Some(requests) = &self.window_requests {
                    let _ = requests.send(&[]);
                }
            }
            self.shell_grab = self
                .connection
                .grab_keyboard(
                    false,
                    self.root,
                    x11rb::CURRENT_TIME,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )?
                .reply()?
                .status
                == GrabStatus::SUCCESS;
        }
        // The passive Tab grab ends when Tab goes up. Keep the switcher active
        // until Alt is released, even when an external client owns the focus.
        if self.window_updates.is_some()
            && desktop.switching()
            && (!self.shell_grab
                || !self
                    .connection
                    .query_pointer(self.root)?
                    .reply()?
                    .mask
                    .contains(KeyButMask::MOD1))
        {
            desktop.finish_switch(true);
        }
        // Openbox normally grabs Alt+left for moving a frame. Route mouse
        // input to the switcher only for the lifetime of the Alt+Tab HUD.
        if desktop.switching() && !self.switch_pointer_grab {
            self.switch_pointer_grab = self
                .connection
                .grab_pointer(
                    false,
                    self.window,
                    EventMask::POINTER_MOTION | EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                    x11rb::NONE,
                    x11rb::NONE,
                    x11rb::CURRENT_TIME,
                )?
                .reply()?
                .status
                == GrabStatus::SUCCESS;
        } else if self.switch_pointer_grab && !desktop.switching() {
            self.connection.ungrab_pointer(x11rb::CURRENT_TIME)?;
            self.switch_pointer_grab = false;
        }
        if self.shell_grab && !desktop.switching() && !panel_grab {
            self.connection.ungrab_keyboard(x11rb::CURRENT_TIME)?;
            self.shell_grab = false;
        }
        for command in desktop.external_commands() {
            let result = match command {
                ExternalCommand::Frame(id, action) => self.window_action(id, action),
                ExternalCommand::Focus(id) => compat::focus(&self.connection, self.root, id),
                ExternalCommand::Minimize(id) => {
                    if self
                        .window_requests
                        .as_ref()
                        .is_some_and(|socket| socket.send(&id.to_ne_bytes()).is_ok())
                    {
                        continue;
                    }
                    compat::minimize(&self.connection, self.root, id)
                }
                ExternalCommand::Close(id) => compat::close(&self.connection, self.root, id),
                ExternalCommand::RefreshPreviews => {
                    self.window_requests.as_ref().map_or(Ok(()), |socket| {
                        socket.send(&[]).map(|_| ()).map_err(Into::into)
                    })
                }
                ExternalCommand::DropFiles(point, paths) => {
                    match xdnd::start(&self.connection, self.root, self.window, point, &paths) {
                        Ok(source) => self.xdnd = source,
                        Err(error) => {
                            // A target can disappear while the pointer is over it. An XDND
                            // failure must cancel this drag, not terminate the compositor and
                            // close every native application in the session.
                            tracing::debug!(%error, "could not start XDND file drop");
                            self.xdnd = None;
                        }
                    }
                    Ok(())
                }
            };
            if let Err(error) = result {
                tracing::debug!(%error,"X11 window request failed");
            }
        }
        Ok(drained && !output_changed)
    }

    fn logical_point(&self, x: i16, y: i16) -> Point {
        (
            (i32::from(x) * self.logical.w).div_euclid(self.size.w),
            (i32::from(y) * self.logical.h).div_euclid(self.size.h),
        )
            .into()
    }

    fn logical_rectangle(&self, rectangle: Rectangle) -> Rectangle {
        let start = self.logical_point(rectangle.loc.x as i16, rectangle.loc.y as i16);
        let end = self.logical_point(
            (rectangle.loc.x + rectangle.size.w) as i16,
            (rectangle.loc.y + rectangle.size.h) as i16,
        );
        Rectangle::new(
            (start.x, start.y).into(),
            (end.x - start.x, end.y - start.y).into(),
        )
    }
    fn point(&self, source: u32, x: i16, y: i16, root_x: i16, root_y: i16) -> Point {
        if source == self.window {
            self.logical_point(x, y)
        } else {
            self.logical_point(root_x, root_y)
        }
    }

    fn track_press(&mut self, code: u32) {
        let symbol = u8::try_from(code)
            .ok()
            .and_then(|code| code.checked_sub(self.min_keycode))
            .and_then(|index| self.keysyms.get(usize::from(index) * self.keysyms_per_code))
            .copied()
            .unwrap_or_default();
        self.super_tap.press(code, symbol);
    }

    fn key(&self, event: KeyPressEvent) -> Option<(Key, Modifiers)> {
        let offset =
            usize::from(event.detail.checked_sub(self.min_keycode)?) * self.keysyms_per_code;
        let group = self.keysyms.get(offset..offset + self.keysyms_per_code)?;
        let group = if event.state.contains(KeyButMask::MOD5)
            && group.get(4).is_some_and(|&key| key != 0)
        {
            &group[4..]
        } else {
            group
        };
        let normal = *group.first()?;
        let modifiers = screenshot::modifiers(event.state);
        let caps =
            event.state.contains(KeyButMask::LOCK) && text(normal).is_some_and(char::is_alphabetic);
        let symbol = if modifiers.shift ^ caps {
            group
                .get(1)
                .copied()
                .filter(|symbol| *symbol != 0)
                .unwrap_or(normal)
        } else {
            normal
        };
        Some((
            named_key(symbol)
                .map(Key::Named)
                .or_else(|| text(symbol).map(Key::Text))?,
            modifiers,
        ))
    }
}

fn device_sound(flags: xi::HierarchyMask) -> Option<crate::shell::Sound> {
    if flags.contains(xi::HierarchyMask::SLAVE_ADDED)
        || flags.contains(xi::HierarchyMask::SLAVE_ATTACHED)
    {
        Some(crate::shell::Sound::DeviceConnected)
    } else if flags.contains(xi::HierarchyMask::SLAVE_REMOVED)
        || flags.contains(xi::HierarchyMask::SLAVE_DETACHED)
    {
        Some(crate::shell::Sound::DeviceDisconnected)
    } else {
        None
    }
}

fn should_play_device_sound(
    previous: &mut Option<(crate::shell::Sound, Instant)>,
    sound: crate::shell::Sound,
    now: Instant,
) -> bool {
    const DEBOUNCE: Duration = Duration::from_millis(900);
    if previous.is_some_and(|(last, at)| last == sound && now.duration_since(at) < DEBOUNCE) {
        return false;
    }
    *previous = Some((sound, now));
    true
}

pub(crate) fn named_key(symbol: u32) -> Option<NamedKey> {
    Some(match symbol {
        0xff1b => NamedKey::Escape,
        0xff0d | 0xff8d => NamedKey::Enter,
        0xff08 => NamedKey::Backspace,
        0xffff => NamedKey::Delete,
        0xff09 | 0xfe20 => NamedKey::Tab,
        0xff51 => NamedKey::Left,
        0xff53 => NamedKey::Right,
        0xff52 => NamedKey::Up,
        0xff54 => NamedKey::Down,
        0xff50 => NamedKey::Home,
        0xff57 => NamedKey::End,
        0xffc1 => NamedKey::F4,
        0xffbf => NamedKey::F2,
        0xffc2 => NamedKey::F5,
        0xffc8 => NamedKey::F11,
        _ => return None,
    })
}

fn output_size(width: u16, height: u16) -> Size {
    (
        i32::from(width).clamp(1, MAX_WIDTH as i32),
        i32::from(height).clamp(1, MAX_HEIGHT as i32),
    )
        .into()
}

fn mode_hz(mode: &randr::ModeInfo) -> Option<f64> {
    let pixels = f64::from(mode.htotal) * f64::from(mode.vtotal);
    let mut hz = f64::from(mode.dot_clock) / pixels;
    if mode.mode_flags.contains(randr::ModeFlag::INTERLACE) {
        hz *= 2.0;
    }
    if mode.mode_flags.contains(randr::ModeFlag::DOUBLE_SCAN) {
        hz /= 2.0;
    }
    (1.0..=1000.0).contains(&hz).then_some(hz)
}

fn text(symbol: u32) -> Option<char> {
    match symbol {
        0x1e3 => Some('\u{103}'),
        0x1c3 => Some('\u{102}'),
        0x20ac => Some('\u{20ac}'),
        0x20..=0x7e | 0xa0..=0xff => char::from_u32(symbol),
        0x01000100..=0x0110ffff => char::from_u32(symbol & 0x00ff_ffff),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_reported_refresh_timing_above_sixty_hz() {
        let mode = randr::ModeInfo {
            dot_clock: 297_000_000,
            htotal: 2200,
            vtotal: 1125,
            ..Default::default()
        };
        assert_eq!(mode_hz(&mode), Some(120.0));
        assert_eq!(mode_hz(&randr::ModeInfo::default()), None);
    }

    #[test]
    fn input_device_hierarchy_selects_connect_and_disconnect_sounds() {
        assert_eq!(
            device_sound(xi::HierarchyMask::SLAVE_ADDED),
            Some(crate::shell::Sound::DeviceConnected)
        );
        assert_eq!(
            device_sound(xi::HierarchyMask::SLAVE_REMOVED),
            Some(crate::shell::Sound::DeviceDisconnected)
        );
        assert_eq!(device_sound(xi::HierarchyMask::DEVICE_ENABLED), None);
    }

    #[test]
    fn duplicate_input_device_sounds_are_coalesced() {
        let now = Instant::now();
        let mut previous = None;
        let connected = crate::shell::Sound::DeviceConnected;
        let disconnected = crate::shell::Sound::DeviceDisconnected;
        assert!(should_play_device_sound(&mut previous, connected, now));
        assert!(!should_play_device_sound(
            &mut previous,
            connected,
            now + Duration::from_millis(100)
        ));
        assert!(should_play_device_sound(
            &mut previous,
            disconnected,
            now + Duration::from_millis(150)
        ));
        assert!(should_play_device_sound(
            &mut previous,
            connected,
            now + Duration::from_secs(1)
        ));
    }
}
