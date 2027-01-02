use std::{
    io::{self, Write},
    os::unix::net::UnixStream,
    time::{Duration, Instant},
};

use rustix::event::{PollFd, PollFlags};
use senin_display::{
    Configure, DisplayAction, Event, Request, RequestReader, Setting, Settings, WindowAction,
    CLIENT_DECORATIONS_VERSION, CLIPBOARD_VERSION, CONTEXT_MENU_VERSION, FILE_DROP_VERSION,
    MAX_CLIPBOARD_BYTES, MAX_DROP_BYTES, MODES_VERSION, REGION_VERSION, SCALE_VERSION,
    SETTINGS_VERSION, VERSION,
};

use crate::{
    geometry::{Point, Rectangle, Size},
    render::{rgb, Image, Surface},
    shell::App,
};

const MAX_PENDING_EVENTS: usize = 8192 + MAX_DROP_BYTES + MAX_CLIPBOARD_BYTES;
const READ_BUDGET: usize = 1024 * 1024;

pub(crate) enum Action {
    #[cfg(feature = "wayland-backend")]
    Resize(crate::windows::Edges),
    Window(WindowAction),
    TrayPanel(u32, Size),
    CopyText(String),
    PasteText,
    FileDrag(Vec<Vec<u8>>, Option<(Point, Image)>),
    ChangeSetting(Setting, u8),
    Display(DisplayAction),
}

enum Transport {
    Native(UnixStream),
    #[cfg(feature = "wayland-backend")]
    Wayland(crate::wayland::View),
}

pub(crate) struct Peer {
    transport: Transport,
    reader: RequestReader,
    connected: Instant,
    events: Vec<u8>,
    sent: usize,
    dropped: bool,
    pub title: String,
    pub tabs: std::sync::Arc<[(u64, String)]>,
    pub menu_cursor: Option<bool>,
    pub portal_picker: bool,
    pub tray_anchor: Option<i32>,
    pub picker: bool,
    pub focus_label: String,
    accessible: bool,
    appearance: bool,
    pub calendar_dates: bool,
    idle: bool,
    pub app: Option<App>,
    pub class: Option<String>,
    pub decorated: bool,
    pub context_input: bool,
    pub middle_click: bool,
    pub file_drop: bool,
    pub copy_drop: bool,
    pointer_modifiers: bool,
    clipboard: bool,
    settings_client: bool,
    modes: bool,
    scaling: bool,
    input: bool,
    desktop_settings: bool,
    regions: bool,
    last_settings: Option<Settings>,
    presented_serial: Option<u32>,
    pub damage: Option<Rectangle>,
    pub config: Option<Configure>,
    pub frame: Option<Surface>,
    pub native_bytes: u64,
}

impl Peer {
    pub fn poll_fd(&self) -> Option<PollFd<'_>> {
        let mut flags = PollFlags::IN;
        if self.sent < self.events.len() {
            flags |= PollFlags::OUT;
        }
        match &self.transport {
            Transport::Native(stream) => Some(PollFd::new(stream, flags)),
            #[cfg(feature = "wayland-backend")]
            Transport::Wayland(_) => None,
        }
    }

    pub fn new(stream: UnixStream) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        let credentials = rustix::net::sockopt::socket_peercred(&stream).ok();
        let portal_picker = credentials
            .as_ref()
            .is_some_and(|p| crate::portal::is_picker(p.pid.as_raw_pid() as u32));
        let executable = credentials.and_then(|peer| {
            std::fs::read_link(format!("/proc/{}/exe", peer.pid.as_raw_pid())).ok()
        });
        let name = executable.as_ref().and_then(|p| p.file_name());
        let app = name.and_then(App::from_native_executable);
        // Match third-party native windows to the same desktop entries as the
        // launcher. Use the peer executable, never the mutable window title.
        let class = name
            .filter(|_| app.is_none())
            .and_then(|n| n.to_str())
            .map(|n| n.strip_suffix(" (deleted)").unwrap_or(n).to_owned());
        Ok(Self::from_transport(
            Transport::Native(stream),
            app,
            class,
            portal_picker,
        ))
    }

    #[cfg(feature = "wayland-backend")]
    pub fn wayland(view: crate::wayland::View) -> Self {
        let mut peer = Self::from_transport(Transport::Wayland(view), None, None, false);
        peer.context_input = true;
        peer.middle_click = true;
        peer
    }

    fn from_transport(
        transport: Transport,
        app: Option<App>,
        class: Option<String>,
        portal_picker: bool,
    ) -> Self {
        Self {
            transport,
            reader: RequestReader::default(),
            connected: Instant::now(),
            events: Vec::new(),
            sent: 0,
            dropped: false,
            title: "Application".into(),
            tabs: Default::default(),
            menu_cursor: None,
            portal_picker,
            picker: portal_picker,
            tray_anchor: None,
            focus_label: String::new(),
            accessible: false,
            appearance: false,
            calendar_dates: false,
            idle: false,
            app,
            class,
            decorated: false,
            context_input: false,
            middle_click: false,
            file_drop: false,
            copy_drop: false,
            pointer_modifiers: false,
            clipboard: false,
            settings_client: false,
            modes: false,
            scaling: false,
            input: false,
            desktop_settings: false,
            regions: false,
            last_settings: None,
            presented_serial: None,
            damage: None,
            config: None,
            frame: None,
            native_bytes: 0,
        }
    }

    #[cfg(feature = "wayland-backend")]
    pub fn raw_key(&self, code: u8, pressed: bool) -> bool {
        if let Transport::Wayland(view) = &self.transport {
            view.key(code, pressed);
            true
        } else {
            false
        }
    }

    pub fn dismiss_panel(&mut self) {
        self.send(Event::Close);
        let _ = self.flush();
        self.dropped = true;
    }

    pub fn send(&mut self, event: Event) {
        if matches!(event, Event::Focus(false)) {
            self.focus_label.clear();
        }
        #[cfg(feature = "wayland-backend")]
        if let Transport::Wayland(view) = &self.transport {
            return view.send(event);
        }
        let legacy_button = !self.pointer_modifiers && matches!(event, Event::Button { .. });
        let mut bytes = event.encode();
        if legacy_button {
            // Older clients decode the tag-19 event as nine payload bytes.
            bytes.pop();
            bytes[1..5].copy_from_slice(&9u32.to_le_bytes());
        }
        if self.events.len() + bytes.len() > MAX_PENDING_EVENTS {
            self.dropped = true;
        } else {
            self.events.extend(bytes);
        }
    }

    #[cfg(feature = "wayland-backend")]
    pub fn wayland_view(&self) -> Option<&crate::wayland::View> {
        match &self.transport {
            Transport::Wayland(view) => Some(view),
            _ => None,
        }
    }

    pub fn is_wayland(&self) -> bool {
        !matches!(self.transport, Transport::Native(_))
    }

    pub fn has_current_frame(&self) -> bool {
        self.config
            .is_some_and(|c| self.presented_serial == Some(c.serial))
    }

    pub fn configure(&mut self, size: Size) {
        let (width, height) = (size.w as u32, size.h as u32);
        if self
            .config
            .is_some_and(|config| (config.width, config.height) == (width, height))
        {
            return;
        }
        let serial = self
            .config
            .map_or(1, |config| config.serial.wrapping_add(1));
        let config = Configure {
            serial,
            width,
            height,
        };
        self.config = Some(config);
        self.send(Event::Configure(config));
    }

    pub fn update_settings(&mut self, mut settings: Settings) {
        if !self.idle {
            settings.idle = None;
        }
        if !self.appearance {
            settings.appearance = None;
            for (key, max) in [
                (Setting::Accent, 4),
                (Setting::DateFormat, 3),
                (Setting::LargeText, 1),
            ] {
                if settings.get(key) > max {
                    settings.set(key, 0);
                }
            }
        }
        if !self.accessible {
            settings.set(Setting::ScreenReader, 0);
        }
        if settings.get(Setting::ScreenReader) == 0 {
            self.focus_label.clear();
        }
        if !self.desktop_settings {
            settings.desktop = None;
        }
        if !self.input {
            settings.input = None;
        }
        if !self.scaling {
            settings.display.scale = 0;
        }
        if !self.modes {
            settings.display = Default::default();
        }
        if self.settings_client && self.last_settings != Some(settings) {
            self.last_settings = Some(settings);
            self.send(Event::Settings(settings));
        }
    }

    pub fn poll(&mut self, size: Size, client_size: Size) -> io::Result<(bool, Option<Action>)> {
        #[cfg(feature = "wayland-backend")]
        if let Transport::Wayland(view) = &self.transport {
            let view = view.clone();
            if self.config.is_none() {
                self.configure(size);
            }
            let changed = view.update(&mut self.frame, &mut self.title, &mut self.class)?;
            self.app = self.class.as_deref().and_then(App::from_wayland_id);
            return Ok((changed, view.take_action()));
        }
        if self.dropped
            || (self.config.is_none() && self.connected.elapsed() > Duration::from_secs(5))
        {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.flush()?;
        let mut changed = false;
        let mut action = None;
        let mut budget = READ_BUDGET;
        for _ in 0..64 {
            let stream = match &mut self.transport {
                Transport::Native(stream) => stream,
                #[cfg(feature = "wayland-backend")]
                Transport::Wayland(_) => unreachable!(),
            };
            if !self.reader.receive(stream, &mut budget)? {
                break;
            }
            match (self.config, self.reader.request()?) {
                (None, Request::TrayPanel { width, height }) => {
                    let pid = rustix::net::sockopt::socket_peercred(&*stream)?
                        .pid
                        .as_raw_pid() as u32;
                    self.decorated = true;
                    self.appearance = true;
                    self.settings_client = true;
                    self.accessible = true;
                    self.context_input = true;
                    action = Some(Action::TrayPanel(
                        pid,
                        (i32::from(width), i32::from(height)).into(),
                    ));
                }
                (None, Request::Hello(VERSION)) => self.configure(size),
                (
                    None,
                    Request::Hello(
                        version @ (CLIENT_DECORATIONS_VERSION
                        | CONTEXT_MENU_VERSION
                        | FILE_DROP_VERSION
                        | CLIPBOARD_VERSION
                        | SETTINGS_VERSION
                        | REGION_VERSION
                        | MODES_VERSION
                        | SCALE_VERSION
                        | senin_display::INPUT_VERSION
                        | senin_display::DESKTOP_VERSION
                        | senin_display::ACCESSIBILITY_VERSION
                        | senin_display::MIDDLE_CLICK_VERSION
                        | senin_display::IDLE_VERSION
                        | senin_display::APPEARANCE_VERSION
                        | senin_display::POINTER_MODIFIERS_VERSION
                        | senin_display::CALENDAR_VERSION
                        | senin_display::COPY_DROP_VERSION
                        | senin_display::PICKER_HELLO),
                    ),
                ) => {
                    let version = if version == senin_display::PICKER_HELLO {
                        self.picker = self.app == Some(App::Files);
                        senin_display::POINTER_MODIFIERS_VERSION
                    } else {
                        version
                    };
                    self.decorated = true;
                    self.middle_click = version >= senin_display::MIDDLE_CLICK_VERSION;
                    self.pointer_modifiers = version >= senin_display::POINTER_MODIFIERS_VERSION;
                    self.idle = version >= senin_display::IDLE_VERSION;
                    self.calendar_dates = version == senin_display::CALENDAR_VERSION;
                    self.appearance = version >= senin_display::APPEARANCE_VERSION;
                    self.accessible = version >= senin_display::ACCESSIBILITY_VERSION;
                    self.context_input = version >= CONTEXT_MENU_VERSION;
                    self.file_drop = version >= FILE_DROP_VERSION;
                    self.copy_drop = version >= senin_display::COPY_DROP_VERSION;
                    self.clipboard = version >= CLIPBOARD_VERSION;
                    self.settings_client = version >= SETTINGS_VERSION;
                    self.desktop_settings = version >= senin_display::DESKTOP_VERSION;
                    self.input = version >= senin_display::INPUT_VERSION;
                    self.scaling = version >= SCALE_VERSION;
                    self.modes = version >= MODES_VERSION;
                    self.regions = version >= REGION_VERSION;
                    self.configure(client_size);
                }
                (Some(_), Request::FocusLabel(text)) if self.accessible => {
                    self.focus_label = text.chars().filter(|ch| !ch.is_control()).collect();
                }
                (Some(_), Request::MenuCursor(cursor)) if self.context_input => {
                    self.menu_cursor = cursor;
                    changed = true;
                }
                (Some(_), Request::TerminalTabs(tabs)) if self.app == Some(App::Terminal) => {
                    self.tabs = tabs.into();
                    changed = true;
                }
                (Some(_), Request::Title(title)) => {
                    self.title = title.chars().filter(|ch| !ch.is_control()).collect();
                    changed = true;
                }
                (Some(config), Request::Present { serial, pixels }) if serial == config.serial => {
                    if Some(pixels.len()) != config.byte_len() {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    let frame = self.frame.get_or_insert_with(Default::default);
                    frame.size = (config.width as i32, config.height as i32).into();
                    self.native_bytes += pixels.len() as u64;
                    frame.revision = frame.revision.wrapping_add(1);
                    frame.patch = None;
                    frame.pixels.clear();
                    frame
                        .pixels
                        .extend(pixels.chunks_exact(4).map(|p| rgb(p[0], p[1], p[2])));
                    self.presented_serial = Some(serial);
                    changed = true;
                }
                (Some(config), Request::Present { serial, .. })
                    if config.serial.wrapping_sub(serial) < u32::MAX / 2 => {}
                (
                    Some(config),
                    Request::PresentRegion {
                        serial,
                        region,
                        pixels,
                    },
                ) if self.regions && serial == config.serial => {
                    if self.presented_serial != Some(serial)
                        || Some(pixels.len()) != region.byte_len(config)
                    {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    let frame = self.frame.as_mut().ok_or(io::ErrorKind::InvalidData)?;
                    let stride = config.width as usize;
                    let width = usize::from(region.width);
                    let x = usize::from(region.x);
                    let y = usize::from(region.y);
                    for (row, source) in pixels.chunks_exact(width * 4).enumerate() {
                        let start = (y + row) * stride + x;
                        for (pixel, p) in frame.pixels[start..start + width]
                            .iter_mut()
                            .zip(source.chunks_exact(4))
                        {
                            *pixel = rgb(p[0], p[1], p[2]);
                        }
                    }
                    self.native_bytes += pixels.len() as u64;
                    frame.revision = frame.revision.wrapping_add(1);
                    let damage = Rectangle::new(
                        (i32::from(region.x), i32::from(region.y)).into(),
                        (i32::from(region.width), i32::from(region.height)).into(),
                    );
                    frame.patch = Some(damage);
                    self.damage = Some(self.damage.map_or(damage, |old| old.union(damage)));
                }
                (Some(config), Request::PresentRegion { serial, .. })
                    if self.regions && config.serial.wrapping_sub(serial) < u32::MAX / 2 => {}
                (Some(_), Request::Window(command)) if self.decorated => {
                    action = Some(Action::Window(command));
                }
                (Some(_), Request::CopyText(text)) if self.clipboard => {
                    action = Some(Action::CopyText(text.to_owned()));
                }
                (Some(_), Request::PasteText) if self.clipboard => action = Some(Action::PasteText),
                (Some(_), Request::FileDrag(paths)) if self.file_drop => {
                    action = Some(Action::FileDrag(paths, None))
                }
                (
                    Some(_),
                    Request::FileDragPreview {
                        path,
                        hotspot,
                        rgba,
                    },
                ) if self.file_drop => {
                    let mut pixels = rgba.to_vec();
                    for pixel in pixels.chunks_exact_mut(4) {
                        pixel.swap(0, 2);
                    }
                    let size = (
                        senin_display::DRAG_WIDTH as i32,
                        senin_display::DRAG_HEIGHT as i32,
                    )
                        .into();
                    let anchor = (i32::from(hotspot[0]), i32::from(hotspot[1])).into();
                    action = Some(Action::FileDrag(
                        vec![path.to_vec()],
                        Some((anchor, Image::new(size, pixels))),
                    ))
                }
                (Some(_), Request::Display(request))
                    if self.modes
                        && (self.scaling
                            || !matches!(
                                request,
                                DisplayAction::ScaleUp
                                    | DisplayAction::ScaleDown
                                    | DisplayAction::Select { .. }
                            )) =>
                {
                    action = Some(Action::Display(request));
                }
                (Some(_), Request::ChangeSetting(setting, value))
                    if self.settings_client
                        && (self.idle || setting.idle_index().is_none())
                        && (self.appearance || setting.appearance_index().is_none())
                        && (self.accessible || setting != Setting::ScreenReader)
                        && (self.desktop_settings || setting.desktop_index().is_none())
                        && (self.input || setting.input_index().is_none()) =>
                {
                    action = Some(Action::ChangeSetting(setting, value));
                }
                _ => return Err(io::ErrorKind::InvalidData.into()),
            }
            self.reader.reset();
            if action.is_some() {
                break;
            }
        }
        self.flush()?;
        Ok((changed, action))
    }

    fn flush(&mut self) -> io::Result<()> {
        while self.sent < self.events.len() {
            let stream = match &mut self.transport {
                Transport::Native(stream) => stream,
                #[cfg(feature = "wayland-backend")]
                Transport::Wayland(_) => unreachable!(),
            };
            match stream.write(&self.events[self.sent..]) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => self.sent += n,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(error) => return Err(error),
            }
        }
        self.events.clear();
        self.sent = 0;
        Ok(())
    }
}
