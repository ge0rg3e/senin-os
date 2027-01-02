//! Senin's native, local display protocol. The desktop owns all window geometry.

use std::io::{self, Read, Write};

pub mod launch;
mod settings;

pub use settings::{
    change_setting, hello_desktop, hello_settings, hello_with_input, scale_fits, DisplayAction,
    DisplayStatus, InputSettings, Setting, Settings, DESKTOP_VERSION, INPUT_VERSION, LAYOUTS,
    MODES_VERSION, SCALE_VERSION, SETTINGS_VERSION,
};

pub const DISPLAY_ENV: &str = "SENIN_DISPLAY";
pub const VERSION: u32 = 1;
pub const CLIENT_DECORATIONS_VERSION: u32 = 2;
pub const CONTEXT_MENU_VERSION: u32 = 3;
pub const FILE_DROP_VERSION: u32 = 4;
pub const CLIPBOARD_VERSION: u32 = 5;
pub const REGION_VERSION: u32 = 7;
pub const ACCESSIBILITY_VERSION: u32 = 12;
pub const APPEARANCE_VERSION: u32 = 13;
pub const IDLE_VERSION: u32 = 14;
pub const MIDDLE_CLICK_VERSION: u32 = 15;
pub const POINTER_MODIFIERS_VERSION: u32 = 16;
pub const COPY_DROP_VERSION: u32 = 17;
pub const MENU_CURSOR_VERSION: u32 = 18;
pub const TERMINAL_TABS_VERSION: u32 = 19;
pub const CALENDAR_VERSION: u32 = 20;
const MAX_TABS: usize = 256;
const MAX_TAB_BYTES: usize = MAX_TABS * (10 + MAX_TITLE);

/// Send a snapshot ordered like the tab strip. IDs survive reordering.
pub fn terminal_tabs(stream: &mut impl Write, tabs: &[(u64, String)]) -> io::Result<()> {
    let mut payload = Vec::new();
    for (id, name) in tabs.iter().take(MAX_TABS) {
        let name = &name[..name.floor_char_boundary(MAX_TITLE)];
        payload.extend(id.to_le_bytes());
        payload.extend((name.len() as u16).to_le_bytes());
        payload.extend(name.as_bytes());
    }
    stream.write_all(&header(14, payload.len()))?;
    stream.write_all(&payload)
}

fn decode_tabs(mut bytes: &[u8]) -> io::Result<Vec<(u64, String)>> {
    let mut tabs = Vec::new();
    while !bytes.is_empty() {
        let (prefix, rest) = bytes.split_at_checked(10).ok_or_else(invalid)?;
        let id = u64::from_le_bytes(prefix[..8].try_into().unwrap());
        let len = u16::from_le_bytes([prefix[8], prefix[9]]) as usize;
        if tabs.len() >= MAX_TABS || len > MAX_TITLE || tabs.iter().any(|(old, _)| *old == id) {
            return Err(invalid());
        }
        let (title, tail) = rest.split_at_checked(len).ok_or_else(invalid)?;
        let title = std::str::from_utf8(title).map_err(|_| invalid())?;
        if title.chars().any(char::is_control) {
            return Err(invalid());
        }
        tabs.push((id, title.to_owned()));
        bytes = tail;
    }
    Ok(tabs)
}

pub fn supports(version: u32) -> bool {
    std::env::var("SENIN_DISPLAY_VERSION")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .is_some_and(|v| v >= version)
}

/// None restores the normal surface cursor when a menu closes.
#[derive(Default)]
pub struct MenuCursor(Option<bool>);

impl MenuCursor {
    pub fn update(&mut self, stream: &mut impl Write, clickable: Option<bool>) -> io::Result<()> {
        if self.0 != clickable {
            self.0 = clickable;
            if supports(MENU_CURSOR_VERSION) {
                stream.write_all(&header(13, 1))?;
                stream.write_all(&[match clickable {
                    None => 0,
                    Some(false) => 1,
                    Some(true) => 2,
                }])?;
            }
        }
        Ok(())
    }
}
/// Picker role is independent of the protocol capabilities.
pub const PICKER_HELLO: u32 = POINTER_MODIFIERS_VERSION | (1 << 31);
pub const DRAG_WIDTH: u32 = 112;
pub const DRAG_HEIGHT: u32 = 96;
const DRAG_BYTES: usize = (DRAG_WIDTH * DRAG_HEIGHT * 4) as usize;
pub const MAX_DROP_BYTES: usize = 64 * 1024;
pub const MAX_CLIPBOARD_BYTES: usize = 1024 * 1024;
pub const MAX_WIDTH: u32 = 2560;
pub const MAX_HEIGHT: u32 = 1600;
pub const MAX_PAYLOAD: usize = 4 + MAX_WIDTH as usize * MAX_HEIGHT as usize * 4;
pub const MAX_TITLE: usize = 256;
const HEADER: usize = 5;
const REGION_HEADER: usize = 12;

#[derive(Clone, Copy, Debug, Default)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub logo: bool,
}

impl Modifiers {
    fn pack(self) -> u8 {
        u8::from(self.shift)
            | (u8::from(self.ctrl) << 1)
            | (u8::from(self.alt) << 2)
            | (u8::from(self.logo) << 3)
    }

    fn unpack(bits: u8) -> Self {
        Self {
            shift: bits & 1 != 0,
            ctrl: bits & 2 != 0,
            alt: bits & 4 != 0,
            logo: bits & 8 != 0,
        }
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NamedKey {
    Escape = 1,
    Enter,
    Backspace,
    Delete,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    F4,
    F5,
    F11,
    F2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Text(char),
    Named(NamedKey),
}

impl Key {
    fn encode(self) -> u32 {
        match self {
            Self::Text(ch) => ch.into(),
            Self::Named(key) => 0x110000 + u32::from(key as u8),
        }
    }

    fn decode(value: u32) -> io::Result<Self> {
        if let Some(ch) = char::from_u32(value).filter(|ch| !ch.is_control()) {
            return Ok(Self::Text(ch));
        }
        use NamedKey::*;
        [
            Escape, Enter, Backspace, Delete, Tab, Left, Right, Up, Down, Home, End, F4, F5, F11,
            F2,
        ]
        .into_iter()
        .map(Self::Named)
        .find(|key| key.encode() == value)
        .ok_or_else(invalid)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Configure {
    pub serial: u32,
    pub width: u32,
    pub height: u32,
}

impl Configure {
    pub fn byte_len(self) -> Option<usize> {
        (self.width > 0 && self.width <= MAX_WIDTH && self.height > 0 && self.height <= MAX_HEIGHT)
            .then(|| self.width as usize * self.height as usize * 4)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

impl Region {
    pub fn byte_len(self, config: Configure) -> Option<usize> {
        (self.width > 0
            && self.height > 0
            && u32::from(self.x) + u32::from(self.width) <= config.width
            && u32::from(self.y) + u32::from(self.height) <= config.height
            && config.byte_len().is_some())
        .then(|| usize::from(self.width) * usize::from(self.height) * 4)
    }

    fn decode(bytes: &[u8]) -> Self {
        Self {
            x: u16::from_le_bytes([bytes[0], bytes[1]]),
            y: u16::from_le_bytes([bytes[2], bytes[3]]),
            width: u16::from_le_bytes([bytes[4], bytes[5]]),
            height: u16::from_le_bytes([bytes[6], bytes[7]]),
        }
    }
}

#[derive(Debug)]
pub enum Request<'a> {
    Hello(u32),
    TrayPanel {
        width: u16,
        height: u16,
    },
    MenuCursor(Option<bool>),
    TerminalTabs(Vec<(u64, String)>),
    FocusLabel(&'a str),
    Title(&'a str),
    Present {
        serial: u32,
        pixels: &'a [u8],
    },
    Window(WindowAction),
    CopyText(&'a str),
    PasteText,
    FileDrag(Vec<Vec<u8>>),
    FileDragPreview {
        path: &'a [u8],
        hotspot: [u8; 2],
        rgba: &'a [u8],
    },
    ChangeSetting(Setting, u8),
    Display(DisplayAction),
    PresentRegion {
        serial: u32,
        region: Region,
        pixels: &'a [u8],
    },
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowAction {
    Move = 1,
    Minimize,
    Maximize,
    Close,
}

#[derive(Clone, Debug)]
pub enum Event {
    Configure(Configure),
    SelectTab(u64),
    CalendarDate {
        date: String,
        event: Option<u64>,
    },
    Focus(bool),
    Motion {
        x: i32,
        y: i32,
    },
    Button {
        x: i32,
        y: i32,
        pressed: bool,
        modifiers: Modifiers,
    },
    Scroll {
        lines: i32,
    },
    Key {
        key: Key,
        modifiers: Modifiers,
    },
    Close,
    ContextMenu {
        x: i32,
        y: i32,
    },
    MiddleClick {
        x: i32,
        y: i32,
    },
    FileDrop {
        copy_only: bool,
        x: i32,
        y: i32,
        paths: Vec<Vec<u8>>,
    },
    ClipboardText(String),
    Settings(Settings),
}

impl Event {
    pub fn encode(self) -> Vec<u8> {
        let mut bytes = vec![0; HEADER];
        let tag = match self {
            Self::CalendarDate { date, event } => {
                bytes.extend(date.as_bytes());
                if let Some(id) = event {
                    bytes.extend(id.to_le_bytes());
                }
                30
            }
            Self::SelectTab(id) => {
                bytes.extend(id.to_le_bytes());
                29
            }
            Self::Configure(config) => {
                for value in [config.serial, config.width, config.height] {
                    bytes.extend(value.to_le_bytes());
                }
                16
            }
            Self::Focus(focused) => {
                bytes.push(u8::from(focused));
                17
            }
            Self::Motion { x, y } => {
                bytes.extend(x.to_le_bytes());
                bytes.extend(y.to_le_bytes());
                18
            }
            Self::Button {
                x,
                y,
                pressed,
                modifiers,
            } => {
                bytes.extend(x.to_le_bytes());
                bytes.extend(y.to_le_bytes());
                bytes.push(u8::from(pressed));
                bytes.push(modifiers.pack());
                19
            }
            Self::Scroll { lines } => {
                bytes.extend(lines.to_le_bytes());
                20
            }
            Self::Key { key, modifiers } => {
                bytes.extend(key.encode().to_le_bytes());
                bytes.push(modifiers.pack());
                21
            }
            Self::Close => 22,
            Self::ContextMenu { x, y } => {
                bytes.extend(x.to_le_bytes());
                bytes.extend(y.to_le_bytes());
                23
            }
            Self::MiddleClick { x, y } => {
                bytes.extend(x.to_le_bytes());
                bytes.extend(y.to_le_bytes());
                27
            }
            Self::FileDrop {
                x,
                y,
                paths,
                copy_only,
            } => {
                bytes.extend(x.to_le_bytes());
                bytes.extend(y.to_le_bytes());
                bytes.extend(paths.join(&0));
                if copy_only {
                    28
                } else {
                    24
                }
            }
            Self::ClipboardText(text) => {
                bytes.extend(text.into_bytes());
                25
            }
            Self::Settings(settings) => {
                settings.encode(&mut bytes);
                26
            }
        };
        let length = bytes.len() - HEADER;
        bytes[..HEADER].copy_from_slice(&header(tag, length));
        bytes
    }

    pub fn read_from(stream: &mut impl Read) -> io::Result<Self> {
        let mut head = [0; HEADER];
        stream.read_exact(&mut head)?;
        let length = usize::try_from(number(&head[1..])?).map_err(|_| invalid())?;
        if head[0] == 25 {
            if length > MAX_CLIPBOARD_BYTES {
                return Err(invalid());
            }
            let mut payload = vec![0; length];
            stream.read_exact(&mut payload)?;
            return Ok(Self::ClipboardText(
                String::from_utf8(payload).map_err(|_| invalid())?,
            ));
        }
        if matches!(head[0], 24 | 28) {
            if !(9..=MAX_DROP_BYTES).contains(&length) {
                return Err(invalid());
            }
            let mut payload = vec![0; length];
            stream.read_exact(&mut payload)?;
            let paths: Vec<_> = payload[8..]
                .split(|byte| *byte == 0)
                .map(<[u8]>::to_vec)
                .collect();
            if paths.iter().any(Vec::is_empty) {
                return Err(invalid());
            }
            return Ok(Self::FileDrop {
                copy_only: head[0] == 28,
                x: signed(&payload[..4])?,
                y: signed(&payload[4..8])?,
                paths,
            });
        }
        let mut payload = [0; 27];
        let bytes = payload.get_mut(..length).ok_or_else(invalid)?;
        stream.read_exact(bytes)?;
        match (head[0], bytes.len()) {
            (30, 10 | 18) => {
                let date = std::str::from_utf8(&bytes[..10])
                    .map_err(|_| invalid())?
                    .to_owned();
                let event =
                    (length == 18).then(|| u64::from_le_bytes(bytes[10..].try_into().unwrap()));
                Ok(Self::CalendarDate { date, event })
            }
            (29, 8) => Ok(Self::SelectTab(u64::from_le_bytes(
                bytes.try_into().unwrap(),
            ))),
            (16, 12) => {
                let config = Configure {
                    serial: number(&bytes[..4])?,
                    width: number(&bytes[4..8])?,
                    height: number(&bytes[8..])?,
                };
                config.byte_len().ok_or_else(invalid)?;
                Ok(Self::Configure(config))
            }
            (17, 1) if bytes[0] <= 1 => Ok(Self::Focus(bytes[0] == 1)),
            (18, 8) => Ok(Self::Motion {
                x: signed(&bytes[..4])?,
                y: signed(&bytes[4..])?,
            }),
            (19, 9 | 10) if bytes[8] <= 1 => Ok(Self::Button {
                x: signed(&bytes[..4])?,
                y: signed(&bytes[4..8])?,
                pressed: bytes[8] == 1,
                modifiers: if bytes.len() == 10 && bytes[9] <= 15 {
                    Modifiers::unpack(bytes[9])
                } else if bytes.len() == 9 {
                    Modifiers::default()
                } else {
                    return Err(invalid());
                },
            }),
            (20, 4) => Ok(Self::Scroll {
                lines: signed(bytes)?,
            }),
            (21, 5) if bytes[4] <= 15 => Ok(Self::Key {
                key: Key::decode(number(&bytes[..4])?)?,
                modifiers: Modifiers::unpack(bytes[4]),
            }),
            (22, 0) => Ok(Self::Close),
            (23, 8) => Ok(Self::ContextMenu {
                x: signed(&bytes[..4])?,
                y: signed(&bytes[4..])?,
            }),
            (27, 8) => Ok(Self::MiddleClick {
                x: signed(&bytes[..4])?,
                y: signed(&bytes[4..])?,
            }),
            (26, 9 | 15 | 23 | 25 | 27) => Settings::decode(bytes).map(Self::Settings),
            _ => Err(invalid()),
        }
    }
}

pub struct RequestReader {
    bytes: Vec<u8>,
    filled: usize,
}

impl Default for RequestReader {
    fn default() -> Self {
        Self {
            bytes: vec![0; HEADER],
            filled: 0,
        }
    }
}

impl RequestReader {
    /// Reads at most the byte budget, retaining an incomplete message for the next turn.
    pub fn receive(&mut self, stream: &mut impl Read, budget: &mut usize) -> io::Result<bool> {
        loop {
            if self.filled == self.bytes.len() {
                if self.bytes.len() != HEADER {
                    return Ok(true);
                }
                let length = number(&self.bytes[1..HEADER])? as usize;
                let allowed = match self.bytes[0] {
                    1 | 15 => length == 4,
                    2 => (1..=MAX_TITLE).contains(&length),
                    3 => (8..=MAX_PAYLOAD).contains(&length) && length.is_multiple_of(4),
                    4 => length == 1,
                    9 => matches!(length, 1 | 7),
                    5 => (1..=MAX_CLIPBOARD_BYTES).contains(&length),
                    6 => length == 0,
                    7 => length == 2,
                    10 => length <= MAX_TITLE,
                    13 => length == 1,
                    14 => length <= MAX_TAB_BYTES,
                    8 => {
                        (REGION_HEADER + 4..=MAX_PAYLOAD + REGION_HEADER - 4).contains(&length)
                            && length.is_multiple_of(4)
                    }
                    11 => (1..=MAX_DROP_BYTES).contains(&length),
                    12 => (DRAG_BYTES + 3..=MAX_DROP_BYTES).contains(&length),
                    _ => false,
                };
                if !allowed {
                    return Err(invalid());
                }
                if length == 0 {
                    return Ok(true);
                }
                self.bytes.resize(HEADER + length, 0);
            }
            if *budget == 0 {
                return Ok(false);
            }
            let end = self.bytes.len().min(self.filled + *budget);
            match stream.read(&mut self.bytes[self.filled..end]) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(count) => {
                    self.filled += count;
                    *budget -= count;
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(false),
                Err(error) => return Err(error),
            }
        }
    }

    /// Call after `receive` returns true. The returned payload borrows the receive buffer.
    pub fn request(&self) -> io::Result<Request<'_>> {
        if self.filled != self.bytes.len() || self.filled < HEADER {
            return Err(invalid());
        }
        let bytes = &self.bytes[HEADER..self.filled];
        match self.bytes[0] {
            1 => Ok(Request::Hello(number(bytes)?)),
            15 => Ok(Request::TrayPanel {
                width: u16::from_le_bytes([bytes[0], bytes[1]]),
                height: u16::from_le_bytes([bytes[2], bytes[3]]),
            }),
            14 => decode_tabs(bytes).map(Request::TerminalTabs),
            13 => Ok(Request::MenuCursor(match bytes[0] {
                0 => None,
                1 => Some(false),
                2 => Some(true),
                _ => return Err(invalid()),
            })),
            10 => Ok(Request::FocusLabel(
                std::str::from_utf8(bytes).map_err(|_| invalid())?,
            )),
            2 => Ok(Request::Title(
                std::str::from_utf8(bytes).map_err(|_| invalid())?,
            )),
            3 => Ok(Request::Present {
                serial: number(&bytes[..4])?,
                pixels: &bytes[4..],
            }),
            4 => [
                WindowAction::Move,
                WindowAction::Minimize,
                WindowAction::Maximize,
                WindowAction::Close,
            ]
            .into_iter()
            .find(|action| *action as u8 == bytes[0])
            .map(Request::Window)
            .ok_or_else(invalid),
            5 => Ok(Request::CopyText(
                std::str::from_utf8(bytes).map_err(|_| invalid())?,
            )),
            6 => Ok(Request::PasteText),
            11 if (1..=MAX_DROP_BYTES).contains(&bytes.len()) => {
                let mut paths = bytes
                    .split(|byte| *byte == 0)
                    .map(<[u8]>::to_vec)
                    .collect::<Vec<_>>();
                // file_drag uses a trailing NUL to terminate the URI list.
                // Accept that terminator while still rejecting empty paths
                // between entries.
                if paths.last().is_some_and(Vec::is_empty) {
                    paths.pop();
                }
                if paths.is_empty() || paths.iter().any(Vec::is_empty) {
                    Err(invalid())
                } else {
                    Ok(Request::FileDrag(paths))
                }
            }
            12 => {
                let (rgba, path) = bytes[2..].split_at(DRAG_BYTES);
                let hotspot = [bytes[0], bytes[1]];
                validate_drag_preview(path, hotspot, rgba)?;
                Ok(Request::FileDragPreview {
                    path,
                    hotspot,
                    rgba,
                })
            }
            9 if bytes.len() == 7 => Ok(Request::Display(DisplayAction::Select {
                width: u16::from_le_bytes([bytes[0], bytes[1]]),
                height: u16::from_le_bytes([bytes[2], bytes[3]]),
                rate: u16::from_le_bytes([bytes[4], bytes[5]]),
                scale: bytes[6],
            })),
            9 => DisplayAction::decode(bytes[0]).map(Request::Display),
            7 => Setting::decode(bytes[0])
                .filter(|setting| setting.accepts(bytes[1]))
                .map(|setting| Request::ChangeSetting(setting, bytes[1]))
                .ok_or_else(invalid),
            8 => Ok(Request::PresentRegion {
                serial: number(&bytes[..4])?,
                region: Region::decode(&bytes[4..REGION_HEADER]),
                pixels: &bytes[REGION_HEADER..],
            }),
            _ => Err(invalid()),
        }
    }

    pub fn reset(&mut self) {
        self.bytes.truncate(HEADER);
        self.filled = 0;
    }
}

/// Initial request for a transient surface after a dock activation.
/// The host chooses the actual bounds and verifies the requesting process.
pub fn hello_tray_panel(stream: &mut impl Write, width: u16, height: u16) -> io::Result<()> {
    stream.write_all(&header(15, 4))?;
    stream.write_all(&width.to_le_bytes())?;
    stream.write_all(&height.to_le_bytes())
}

pub fn hello(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&header(1, 4))?;
    stream.write_all(&VERSION.to_le_bytes())
}

pub fn hello_decorated(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&header(1, 4))?;
    stream.write_all(&CLIENT_DECORATIONS_VERSION.to_le_bytes())
}

pub fn hello_context_menu(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&header(1, 4))?;
    stream.write_all(&CONTEXT_MENU_VERSION.to_le_bytes())
}

pub fn hello_file_drop(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&header(1, 4))?;
    stream.write_all(&FILE_DROP_VERSION.to_le_bytes())
}

pub fn hello_clipboard(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&header(1, 4))?;
    stream.write_all(&CLIPBOARD_VERSION.to_le_bytes())
}

pub fn hello_with_regions(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&header(1, 4))?;
    stream.write_all(&REGION_VERSION.to_le_bytes())
}

pub fn hello_middle_click(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&header(1, 4))?;
    stream.write_all(&MIDDLE_CLICK_VERSION.to_le_bytes())
}

pub fn hello_picker(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&header(1, 4))?;
    stream.write_all(&PICKER_HELLO.to_le_bytes())
}

pub fn hello_copy_drop(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&header(1, 4))?;
    stream.write_all(&COPY_DROP_VERSION.to_le_bytes())
}

pub fn hello_pointer_modifiers(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&header(1, 4))?;
    stream.write_all(&POINTER_MODIFIERS_VERSION.to_le_bytes())
}

pub fn hello_idle(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&header(1, 4))?;
    stream.write_all(&IDLE_VERSION.to_le_bytes())
}

pub fn hello_calendar(stream: &mut impl Write) -> io::Result<()> {
    if !supports(CALENDAR_VERSION) {
        return hello_appearance(stream);
    }
    stream.write_all(&header(1, 4))?;
    stream.write_all(&CALENDAR_VERSION.to_le_bytes())
}
pub fn hello_appearance(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&header(1, 4))?;
    stream.write_all(&APPEARANCE_VERSION.to_le_bytes())
}
pub fn hello_accessible(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&header(1, 4))?;
    stream.write_all(&ACCESSIBILITY_VERSION.to_le_bytes())
}

/// Send a short semantic description only while spoken feedback is enabled.
/// Clients must never include secrets or password fields.
#[derive(Default)]
pub struct FocusLabel {
    enabled: bool,
    focused: bool,
    last: String,
}

impl FocusLabel {
    pub fn event(&mut self, event: &Event) {
        match event {
            Event::Focus(active) => self.focused = *active,
            Event::Settings(s) => self.enabled = s.get(Setting::ScreenReader) != 0,
            _ => {}
        }
        if !self.enabled || !self.focused {
            self.last.clear();
        }
    }

    pub fn update(
        &mut self,
        stream: &mut impl Write,
        describe: impl FnOnce() -> String,
    ) -> io::Result<()> {
        if !self.enabled || !self.focused {
            return Ok(());
        }
        let mut label = describe();
        label.truncate(label.floor_char_boundary(MAX_TITLE));
        if label != self.last {
            stream.write_all(&header(10, label.len()))?;
            stream.write_all(label.as_bytes())?;
            self.last = label;
        }
        Ok(())
    }
}

fn validate_drag_preview(path: &[u8], [x, y]: [u8; 2], rgba: &[u8]) -> io::Result<()> {
    if path.first() != Some(&b'/')
        || path.contains(&0)
        || path.len() > MAX_DROP_BYTES - DRAG_BYTES - 2
        || u32::from(x) >= DRAG_WIDTH
        || u32::from(y) >= DRAG_HEIGHT
        || rgba.len() != DRAG_BYTES
    {
        return Err(invalid());
    }
    Ok(())
}

/// Send a single transparent, premultiplied RGBA tile once at drag start.
pub fn file_drag_preview(
    stream: &mut impl Write,
    path: &std::path::Path,
    hotspot: [u8; 2],
    rgba: &[u8],
) -> io::Result<()> {
    let path = path.as_os_str().as_encoded_bytes();
    validate_drag_preview(path, hotspot, rgba)?;
    stream.write_all(&header(12, 2 + rgba.len() + path.len()))?;
    stream.write_all(&hotspot)?;
    stream.write_all(rgba)?;
    stream.write_all(path)
}

pub fn file_drag(stream: &mut impl Write, paths: &[std::path::PathBuf]) -> io::Result<()> {
    let mut payload = Vec::new();
    for path in paths {
        if !path.is_absolute() {
            return Err(invalid());
        }
        // FileDrop replaces the final NUL with two i32 coordinates.
        let bytes = path.as_os_str().as_encoded_bytes();
        if payload.len() + bytes.len() + 8 > MAX_DROP_BYTES {
            return Err(invalid());
        }
        payload.extend(bytes);
        payload.push(0);
    }
    if payload.is_empty() {
        return Err(invalid());
    }
    stream.write_all(&header(11, payload.len()))?;
    stream.write_all(&payload)
}

pub fn copy_text(stream: &mut impl Write, text: &str) -> io::Result<()> {
    if !(1..=MAX_CLIPBOARD_BYTES).contains(&text.len()) {
        return Err(invalid());
    }
    stream.write_all(&header(5, text.len()))?;
    stream.write_all(text.as_bytes())
}

pub fn paste_text(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&header(6, 0))
}

pub fn window_action(stream: &mut impl Write, action: WindowAction) -> io::Result<()> {
    let mut message = [0; HEADER + 1];
    message[..HEADER].copy_from_slice(&header(4, 1));
    message[HEADER] = action as u8;
    stream.write_all(&message)
}

pub fn title(stream: &mut impl Write, title: &str) -> io::Result<()> {
    let title = title.trim();
    let end = title.floor_char_boundary(MAX_TITLE.min(title.len()));
    let text = if end == 0 {
        "Application"
    } else {
        &title[..end]
    };
    stream.write_all(&header(2, text.len()))?;
    stream.write_all(text.as_bytes())
}

pub fn present(stream: &mut impl Write, config: Configure, rgba: &[u8]) -> io::Result<()> {
    if Some(rgba.len()) != config.byte_len() {
        return Err(invalid());
    }
    stream.write_all(&header(3, 4 + rgba.len()))?;
    stream.write_all(&config.serial.to_le_bytes())?;
    stream.write_all(rgba)
}

pub fn present_region(
    stream: &mut impl Write,
    config: Configure,
    region: Region,
    rgba: &[u8],
) -> io::Result<()> {
    if Some(rgba.len()) != region.byte_len(config) {
        return Err(invalid());
    }
    let mut prefix = [0; HEADER + REGION_HEADER];
    prefix[..HEADER].copy_from_slice(&header(8, REGION_HEADER + rgba.len()));
    prefix[HEADER..HEADER + 4].copy_from_slice(&config.serial.to_le_bytes());
    for (field, bytes) in [region.x, region.y, region.width, region.height]
        .into_iter()
        .zip(prefix[HEADER + 4..].chunks_exact_mut(2))
    {
        bytes.copy_from_slice(&field.to_le_bytes());
    }
    stream.write_all(&prefix)?;
    stream.write_all(rgba)
}

fn header(tag: u8, size: usize) -> [u8; HEADER] {
    let mut bytes = [tag; HEADER];
    bytes[1..].copy_from_slice(&(size as u32).to_le_bytes());
    bytes
}

fn number(bytes: &[u8]) -> io::Result<u32> {
    Ok(u32::from_le_bytes(bytes.try_into().map_err(|_| invalid())?))
}

fn signed(bytes: &[u8]) -> io::Result<i32> {
    Ok(i32::from_le_bytes(bytes.try_into().map_err(|_| invalid())?))
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid Senin display message")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn file_drop_preserves_copy_intent() {
        for (copy_only, tag) in [(false, 24), (true, 28)] {
            let paths = vec![b"/tmp/a".to_vec(), b"/tmp/b".to_vec()];
            let bytes = Event::FileDrop {
                x: 10,
                y: 120,
                paths: paths.clone(),
                copy_only,
            }
            .encode();
            assert_eq!(bytes[0], tag);
            assert!(matches!(Event::read_from(&mut bytes.as_slice()).unwrap(),
                Event::FileDrop { x: 10, y: 120, paths: got, copy_only: copy } if got == paths && copy == copy_only));
        }
    }

    #[test]
    fn focus_labels_are_opt_in_bounded_and_deduplicated() {
        let mut label = FocusLabel::default();
        let mut bytes = vec![];
        label.event(&Event::Focus(true));
        label.update(&mut bytes, || panic!("disabled")).unwrap();
        let mut settings = Settings::default();
        settings.set(Setting::ScreenReader, 1);
        label.event(&Event::Settings(settings));
        for _ in 0..2 {
            label.update(&mut bytes, || "€".repeat(100)).unwrap();
        }
        assert_eq!(bytes.len(), HEADER + 255);
        label.event(&Event::Focus(false));
        label.update(&mut bytes, || panic!("unfocused")).unwrap();
        let mut reader = RequestReader::default();
        assert!(reader.receive(&mut bytes.as_slice(), &mut 1024).unwrap());
        assert!(matches!(reader.request(), Ok(Request::FocusLabel(text)) if text.len()==255));
    }

    #[test]
    fn accepts_fragmented_frames_and_rejects_oversized_headers() {
        let config = Configure {
            serial: 7,
            width: 1,
            height: 1,
        };
        let mut bytes = Vec::new();
        present(&mut bytes, config, &[10, 20, 30, 255]).unwrap();
        bytes.extend(header(3, MAX_PAYLOAD + 4));
        let mut stream = Cursor::new(bytes);
        let mut reader = RequestReader::default();
        while !reader.receive(&mut stream, &mut 2).unwrap() {}
        assert!(matches!(
            reader.request().unwrap(),
            Request::Present {
                serial: 7,
                pixels: [10, 20, 30, 255]
            }
        ));
        reader.reset();
        assert_eq!(
            reader.receive(&mut stream, &mut 32).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn round_trips_configure_and_signed_pointer_coordinates() {
        let config = Configure {
            serial: 77,
            width: 800,
            height: 520,
        };
        assert!(
            matches!(Event::read_from(&mut Event::Configure(config).encode().as_slice()).unwrap(), Event::Configure(got) if got == config)
        );
        let click = Event::MiddleClick { x: 237, y: -3 };
        assert!(matches!(
            Event::read_from(&mut click.encode().as_slice()).unwrap(),
            Event::MiddleClick { x: 237, y: -3 }
        ));
        let event = Event::Button {
            x: -18,
            y: 200,
            pressed: true,
            modifiers: Modifiers {
                ctrl: true,
                shift: true,
                ..Modifiers::default()
            },
        };
        assert!(matches!(
            Event::read_from(&mut event.clone().encode().as_slice()).unwrap(),
            Event::Button {
                x: -18,
                y: 200,
                pressed: true,
                modifiers
            } if modifiers.ctrl && modifiers.shift && !modifiers.alt
        ));
        let mut legacy = event.encode();
        legacy.pop();
        legacy[1..5].copy_from_slice(&9u32.to_le_bytes());
        assert!(matches!(
            Event::read_from(&mut legacy.as_slice()).unwrap(),
            Event::Button {
                x: -18,
                y: 200,
                pressed: true,
                modifiers
            } if !modifiers.ctrl && !modifiers.shift
        ));
    }

    #[test]
    fn reads_empty_paste_between_fragmented_requests() {
        let text = "Bună\nSenin";
        let mut bytes = Vec::new();
        paste_text(&mut bytes).unwrap();
        copy_text(&mut bytes, text).unwrap();
        let mut stream = Cursor::new(bytes);
        let mut reader = RequestReader::default();
        while !reader.receive(&mut stream, &mut 2).unwrap() {}
        assert!(matches!(reader.request().unwrap(), Request::PasteText));
        reader.reset();
        while !reader.receive(&mut stream, &mut 3).unwrap() {}
        assert!(matches!(reader.request().unwrap(), Request::CopyText(value) if value == text));
        let reply = Event::ClipboardText(text.to_owned()).encode();
        assert!(
            matches!(Event::read_from(&mut reply.as_slice()).unwrap(), Event::ClipboardText(value) if value == text)
        );
    }

    #[test]
    fn accepts_file_drag_requests() {
        let mut bytes = Vec::new();
        file_drag(&mut bytes, &[std::path::PathBuf::from("/tmp/example.txt")]).unwrap();
        let mut reader = RequestReader::default();
        assert!(reader.receive(&mut bytes.as_slice(), &mut 1024).unwrap());
        assert!(matches!(
            reader.request().unwrap(),
            Request::FileDrag(paths) if paths == vec![b"/tmp/example.txt".to_vec()]
        ));
    }

    #[test]
    fn drag_reserves_room_for_drop_coordinates() {
        let mut paths = vec![std::path::PathBuf::from("/a"); (MAX_DROP_BYTES - 7) / 3];
        let mut bytes = Vec::new();
        file_drag(&mut bytes, &paths).unwrap();
        paths.push("/b".into());
        bytes.clear();
        assert_eq!(
            file_drag(&mut bytes, &paths).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(bytes.is_empty());
    }

    #[test]
    fn drag_preview_keeps_pixels_and_grab_point() {
        let path = std::path::Path::new("/tmp/a.png");
        let tile = vec![128; DRAG_BYTES];
        let mut bytes = Vec::new();
        file_drag_preview(&mut bytes, path, [13, 30], &tile).unwrap();
        let mut reader = RequestReader::default();
        let mut stream = bytes.as_slice();
        while !reader.receive(&mut stream, &mut 512).unwrap() {}
        assert!(matches!(reader.request().unwrap(),
            Request::FileDragPreview { path: b"/tmp/a.png", hotspot: [13, 30], rgba } if rgba == tile));
        bytes[HEADER] = DRAG_WIDTH as u8;
        let mut reader = RequestReader::default();
        assert!(reader.receive(&mut bytes.as_slice(), &mut 65536).unwrap());
        assert!(reader.request().is_err());
        assert!(file_drag_preview(&mut bytes, path, [0, 0], &tile[4..]).is_err());
    }
}

#[test]
fn tab_snapshot_and_selection_round_trip() {
    let mut data = Vec::new();
    terminal_tabs(&mut data, &[(9, "Docs".into()), (4, "Ș".repeat(200))]).unwrap();
    let mut reader = RequestReader::default();
    let mut budget = data.len();
    assert!(reader.receive(&mut data.as_slice(), &mut budget).unwrap());
    let Request::TerminalTabs(tabs) = reader.request().unwrap() else {
        panic!()
    };
    assert_eq!(tabs, [(9, "Docs".into()), (4, "Ș".repeat(128))]);
    assert!(decode_tabs(&data[5..data.len() - 1]).is_err());
    assert!(decode_tabs(&[0; 20]).is_err());
    assert!(matches!(
        Event::read_from(&mut Event::SelectTab(9).encode().as_slice()).unwrap(),
        Event::SelectTab(9)
    ));
}

#[test]
fn calendar_targets_round_trip() {
    for event in [None, Some(1234)] {
        let bytes = Event::CalendarDate {
            date: "2028-02-29".into(),
            event,
        }
        .encode();
        assert!(
            matches!(Event::read_from(&mut bytes.as_slice()).unwrap(),Event::CalendarDate{date,event:id} if date=="2028-02-29"&&id==event)
        );
    }
}
