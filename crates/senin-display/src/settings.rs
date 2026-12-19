use std::io::{self, Write};

use crate::{header, invalid};

pub const DESKTOP_VERSION: u32 = 11;

pub fn hello_desktop(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&header(1, 4))?;
    stream.write_all(&DESKTOP_VERSION.to_le_bytes())
}

pub const INPUT_VERSION: u32 = 10;
pub const LAYOUTS: [(&str, &str, &str); 8] = [
    ("English (US)", "us", ""),
    ("English (UK)", "gb", ""),
    ("Romanian", "ro", "std"),
    ("Romanian (Programmers)", "ro", ""),
    ("German", "de", "nodeadkeys"),
    ("French", "fr", "nodeadkeys"),
    ("Spanish", "es", "nodeadkeys"),
    ("Italian", "it", ""),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputSettings {
    values: [u8; 5],
    mask: u8,
    pub failed: bool,
}
impl Default for InputSettings {
    fn default() -> Self {
        Self {
            values: [0, 1, 5, 0, 0],
            mask: 0,
            failed: false,
        }
    }
}
impl InputSettings {
    pub fn supports(self, setting: Setting) -> bool {
        setting
            .input_index()
            .is_some_and(|i| self.mask & (1 << i) != 0)
    }
    pub fn get(self, setting: Setting) -> u8 {
        setting.input_index().map_or(0, |i| self.values[i])
    }
    pub fn set(&mut self, setting: Setting, value: u8) {
        if let Some(i) = setting.input_index().filter(|_| setting.accepts(value)) {
            self.values[i] = value;
            self.mask |= 1 << i;
        }
    }
    fn decode(bytes: &[u8]) -> io::Result<Self> {
        let mut input = Self::default();
        if bytes[5] & !63 != 0 {
            return Err(invalid());
        }
        for (i, key) in Setting::INPUT.into_iter().enumerate() {
            if !key.accepts(bytes[i]) {
                return Err(invalid());
            }
            input.values[i] = bytes[i];
        }
        input.mask = bytes[5] & 31;
        input.failed = bytes[5] & 32 != 0;
        Ok(input)
    }
}

pub const SCALE_VERSION: u32 = 9;
pub const MODES_VERSION: u32 = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisplayStatus {
    pub scale: u8,
    pub resolution: bool,
    pub refresh: bool,
    pub seconds: u8,
    pub failed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum DisplayAction {
    Smaller,
    Larger,
    Slower,
    Faster,
    Keep,
    Revert,
    ScaleDown,
    ScaleUp,
    Select {
        width: u16,
        height: u16,
        rate: u16,
        scale: u8,
    },
}

impl DisplayAction {
    pub(crate) fn decode(value: u8) -> io::Result<Self> {
        [
            Self::Smaller,
            Self::Larger,
            Self::Slower,
            Self::Faster,
            Self::Keep,
            Self::Revert,
            Self::ScaleDown,
            Self::ScaleUp,
        ]
        .get(usize::from(value))
        .copied()
        .ok_or_else(invalid)
    }
    pub fn send(self, stream: &mut impl Write) -> io::Result<()> {
        let code = match self {
            Self::Select {
                width,
                height,
                rate,
                scale,
            } => {
                stream.write_all(&header(9, 7))?;
                for value in [width, height, rate] {
                    stream.write_all(&value.to_le_bytes())?;
                }
                return stream.write_all(&[scale]);
            }
            Self::Smaller => 0,
            Self::Larger => 1,
            Self::Slower => 2,
            Self::Faster => 3,
            Self::Keep => 4,
            Self::Revert => 5,
            Self::ScaleDown => 6,
            Self::ScaleUp => 7,
        };
        stream.write_all(&header(9, 1))?;
        stream.write_all(&[code])
    }
}

pub fn hello_with_input(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&header(1, 4))?;
    stream.write_all(&INPUT_VERSION.to_le_bytes())
}

pub const SETTINGS_VERSION: u32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Setting {
    LightTheme = 1,
    ReducedMotion,
    OpaquePanels,
    HighContrast,
    HideDesktopItems,
    Clock24Hour,
    Layout = 8,
    KeyRepeat,
    PointerSpeed,
    NaturalScroll,
    TapToClick,
    KeepDock,
    Accent,
    LargeText,
    QuickShortcut,
    NoticeShortcut,
    KeyboardShortcut,
    ZoomShortcut,
    DateFormat,
    ScreenReader,
    Compact,
    DisableShadows,
    LockMinutes,
    SleepMinutes,
}

impl Setting {
    pub const IDLE_MINUTES: [u8; 7] = [0, 1, 5, 10, 15, 30, 60];
    pub fn idle_index(self) -> Option<usize> {
        match self {
            Self::LockMinutes => Some(0),
            Self::SleepMinutes => Some(1),
            _ => None,
        }
    }

    pub const INPUT: [Self; 5] = [
        Self::Layout,
        Self::KeyRepeat,
        Self::PointerSpeed,
        Self::NaturalScroll,
        Self::TapToClick,
    ];
    pub const SHORTCUTS: [(Self, &'static str, char); 4] = [
        (Self::QuickShortcut, "Quick Settings", 'A'),
        (Self::NoticeShortcut, "Notification Center", 'N'),
        (Self::KeyboardShortcut, "On-Screen Keyboard", 'K'),
        (Self::ZoomShortcut, "Magnifier", 'Z'),
    ];
    pub fn shortcut_modifiers(self, value: u8) -> (bool, bool) {
        let index = if self == Self::ZoomShortcut {
            (value + 2) % 3
        } else {
            value
        };
        (index == 1, index == 2)
    }
    pub const DESKTOP: [Self; 8] = [
        Self::KeepDock,
        Self::Accent,
        Self::LargeText,
        Self::QuickShortcut,
        Self::NoticeShortcut,
        Self::KeyboardShortcut,
        Self::ZoomShortcut,
        Self::DateFormat,
    ];
    pub fn appearance_index(self) -> Option<usize> {
        match self {
            Self::Compact => Some(0),
            Self::DisableShadows => Some(1),
            _ => None,
        }
    }
    pub fn desktop_index(self) -> Option<usize> {
        (self as usize)
            .checked_sub(Self::KeepDock as usize)
            .filter(|i| *i < Self::DESKTOP.len())
    }
    pub fn input_index(self) -> Option<usize> {
        (self as usize)
            .checked_sub(Self::Layout as usize)
            .filter(|i| *i < Self::INPUT.len())
    }
    pub(crate) fn decode(value: u8) -> Option<Self> {
        if value == Self::LockMinutes as u8 {
            return Some(Self::LockMinutes);
        }
        if value == Self::SleepMinutes as u8 {
            return Some(Self::SleepMinutes);
        }
        if value == Self::Compact as u8 {
            return Some(Self::Compact);
        }
        if value == Self::DisableShadows as u8 {
            return Some(Self::DisableShadows);
        }
        if value == Self::ScreenReader as u8 {
            return Some(Self::ScreenReader);
        }
        if value >= Self::KeepDock as u8 {
            return Self::DESKTOP
                .get((value - Self::KeepDock as u8) as usize)
                .copied();
        }
        if value >= 8 {
            return Self::INPUT.get(usize::from(value - 8)).copied();
        }
        [
            Self::LightTheme,
            Self::ReducedMotion,
            Self::OpaquePanels,
            Self::HighContrast,
            Self::HideDesktopItems,
            Self::Clock24Hour,
        ]
        .get(usize::from(value.checked_sub(1)?))
        .copied()
    }

    pub fn accepts(self, value: u8) -> bool {
        match self {
            Self::Layout => usize::from(value) < LAYOUTS.len(),
            Self::PointerSpeed => value <= 10,
            Self::Accent => value < 6,
            Self::LargeText => value <= 2,
            Self::DateFormat => value < 5,
            Self::LockMinutes | Self::SleepMinutes => Self::IDLE_MINUTES.contains(&value),
            Self::QuickShortcut
            | Self::NoticeShortcut
            | Self::KeyboardShortcut
            | Self::ZoomShortcut => value < 3,
            _ => value <= 1,
        }
    }

    fn bit(self) -> u8 {
        if self == Self::ScreenReader {
            return 0x80;
        }
        1 << (self as u8 - 1)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    flags: u8,
    pub width: u16,
    pub height: u16,
    pub refresh_hz: u16,
    pub display: DisplayStatus,
    pub input: Option<InputSettings>,
    pub desktop: Option<[u8; 8]>,
    pub appearance: Option<[u8; 2]>,
    pub idle: Option<[u8; 2]>,
    pub available: bool,
    pub save_error: bool,
}

pub fn scale_fits((w, h): (u16, u16), scale: u8) -> bool {
    matches!(scale, 100 | 125 | 150 | 175 | 200)
        && u32::from(w) * 100 >= 640 * u32::from(scale)
        && u32::from(h) * 100 >= 480 * u32::from(scale)
}

impl Settings {
    pub fn can_scale(self, action: DisplayAction) -> bool {
        match action {
            DisplayAction::ScaleUp => {
                self.display.scale >= 100
                    && scale_fits(
                        (self.width, self.height),
                        self.display.scale.saturating_add(25),
                    )
            }
            DisplayAction::ScaleDown => self.display.scale > 100,
            _ => true,
        }
    }

    pub fn get(self, setting: Setting) -> u8 {
        if let Some(i) = setting.idle_index() {
            return self.idle.unwrap_or_default()[i];
        }
        if let Some(i) = setting.appearance_index() {
            return self.appearance.unwrap_or_default()[i];
        }
        if let Some(i) = setting.desktop_index() {
            return self.desktop.unwrap_or_default()[i];
        }
        if setting.input_index().is_some() {
            return self.input.unwrap_or_default().get(setting);
        }
        u8::from(self.flags & setting.bit() != 0)
    }

    pub fn set(&mut self, setting: Setting, value: u8) {
        if !setting.accepts(value) {
            return;
        }
        if let Some(i) = setting.idle_index() {
            self.desktop.get_or_insert_with(Default::default);
            self.appearance.get_or_insert_with(Default::default);
            self.idle.get_or_insert_with(Default::default)[i] = value;
            return;
        }
        if let Some(i) = setting.appearance_index() {
            self.desktop.get_or_insert_with(Default::default);
            self.appearance.get_or_insert_with(Default::default)[i] = value;
            return;
        }
        if setting == Setting::ScreenReader && value != 0 {
            self.desktop.get_or_insert_with(Default::default);
        }
        if let Some(i) = setting.desktop_index() {
            self.desktop.get_or_insert_with(Default::default)[i] = value;
            return;
        }
        if setting.input_index().is_some() {
            self.input
                .get_or_insert_with(Default::default)
                .set(setting, value);
            return;
        }
        let bit = setting.bit();
        self.flags = (self.flags & !bit) | (value * bit);
    }

    pub(crate) fn encode(self, bytes: &mut Vec<u8>) {
        bytes.extend([
            self.flags | (u8::from(self.display.failed) << 6),
            self.display.scale,
            u8::from(self.available)
                | (u8::from(self.save_error) << 1)
                | (u8::from(self.display.resolution) << 2)
                | (u8::from(self.display.refresh) << 3)
                | (self.display.seconds.min(15) << 4),
        ]);
        for value in [self.width, self.height, self.refresh_hz] {
            bytes.extend(value.to_le_bytes());
        }
        if self.input.is_some() || self.desktop.is_some() {
            let input = self.input.unwrap_or_default();
            bytes.extend(input.values);
            bytes.push(input.mask | (u8::from(input.failed) << 5));
            if let Some(values) = self.desktop {
                bytes.extend(values);
                if let Some(extra) = self.appearance {
                    bytes.extend(extra);
                    if let Some(idle) = self.idle {
                        bytes.extend(idle);
                    }
                }
            }
        }
    }

    pub(crate) fn decode(bytes: &[u8]) -> io::Result<Self> {
        let flags = bytes[0];
        let scale = bytes[1];
        let status = bytes[2];
        if (flags > 0x7f && bytes.len() < 23) || !matches!(scale, 0 | 100 | 125 | 150 | 175 | 200) {
            return Err(invalid());
        }
        Ok(Self {
            flags: flags & !64,
            idle: if bytes.len() == 27 {
                if !bytes[25..]
                    .iter()
                    .all(|n| Setting::IDLE_MINUTES.contains(n))
                {
                    return Err(invalid());
                }
                Some([bytes[25], bytes[26]])
            } else {
                None
            },
            appearance: if bytes.len() >= 25 {
                if bytes[23] > 1 || bytes[24] > 1 {
                    return Err(invalid());
                }
                Some([bytes[23], bytes[24]])
            } else {
                None
            },
            desktop: if bytes.len() >= 23 {
                let values: [u8; 8] = bytes[15..23].try_into().map_err(|_| invalid())?;
                for (key, value) in Setting::DESKTOP.into_iter().zip(values) {
                    if !key.accepts(value) {
                        return Err(invalid());
                    }
                }
                Some(values)
            } else {
                None
            },
            input: if bytes.len() >= 15 {
                Some(InputSettings::decode(&bytes[9..])?)
            } else {
                None
            },
            display: DisplayStatus {
                scale,
                resolution: status & 4 != 0,
                refresh: status & 8 != 0,
                seconds: status >> 4,
                failed: flags & 64 != 0,
            },
            width: u16::from_le_bytes([bytes[3], bytes[4]]),
            height: u16::from_le_bytes([bytes[5], bytes[6]]),
            refresh_hz: u16::from_le_bytes([bytes[7], bytes[8]]),
            available: status & 1 != 0,
            save_error: status & 2 != 0,
        })
    }
}

pub fn hello_settings(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&header(1, 4))?;
    stream.write_all(&SETTINGS_VERSION.to_le_bytes())
}

pub fn change_setting(stream: &mut impl Write, setting: Setting, value: u8) -> io::Result<()> {
    if !setting.accepts(value) {
        return Err(invalid());
    }
    stream.write_all(&header(7, 2))?;
    stream.write_all(&[setting as u8, value])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, Request, RequestReader};

    #[test]
    fn desktop_snapshot_keeps_older_settings_lengths() {
        let mut settings = Settings::default();
        assert_eq!(Event::Settings(settings).encode().len(), 14);
        settings.input = Some(InputSettings::default());
        assert_eq!(Event::Settings(settings).encode().len(), 20);
        settings.set(Setting::KeepDock, 1);
        let mut bytes = Event::Settings(settings).encode();
        assert_eq!(bytes.len(), 28);
        assert!(
            matches!(Event::read_from(&mut bytes.as_slice()),Ok(Event::Settings(s)) if s==settings)
        );
        bytes[20] = 2;
        assert!(Event::read_from(&mut bytes.as_slice()).is_err());
    }

    #[test]
    fn validates_input_snapshot() {
        let mut settings = Settings::default();
        settings.set(Setting::Layout, 2);
        settings.set(Setting::PointerSpeed, 10);
        settings.set(Setting::PointerSpeed, 11);
        assert_eq!(settings.get(Setting::PointerSpeed), 10);
        let mut bytes = Event::Settings(settings).encode();
        assert!(
            matches!(Event::read_from(&mut bytes.as_slice()),Ok(Event::Settings(s)) if s==settings)
        );
        bytes[14] = 255;
        assert!(Event::read_from(&mut bytes.as_slice()).is_err());
    }
    #[test]
    fn speech_has_a_separate_bit_from_the_display_error() {
        let mut settings = Settings::default();
        settings.display.failed = true;
        settings.set(Setting::ScreenReader, 1);
        let bytes = Event::Settings(settings).encode();
        let Event::Settings(mut snapshot) = Event::read_from(&mut bytes.as_slice()).unwrap() else {
            panic!()
        };
        assert_eq!(snapshot.get(Setting::ScreenReader), 1);
        snapshot.set(Setting::ScreenReader, 0);
        assert!(snapshot.display.failed);
        assert_eq!(snapshot.get(Setting::ScreenReader), 0);
        assert_eq!(Setting::decode(21), Some(Setting::ScreenReader));
    }

    #[test]
    fn idle_timers_are_optional_and_validated() {
        let mut settings = Settings::default();
        settings.set(Setting::LockMinutes, 10);
        settings.set(Setting::SleepMinutes, 60);
        let mut event = Event::Settings(settings).encode();
        let Event::Settings(s) = Event::read_from(&mut event.as_slice()).unwrap() else {
            panic!()
        };
        assert_eq!(s.idle, Some([10, 60]));
        assert_eq!(Setting::decode(24), Some(Setting::LockMinutes));
        assert_eq!(Setting::decode(25), Some(Setting::SleepMinutes));
        *event.last_mut().unwrap() = 7;
        assert!(Event::read_from(&mut event.as_slice()).is_err());
    }

    #[test]
    fn appearance_extension_is_optional_and_validated() {
        let mut settings = Settings::default();
        settings.set(Setting::DateFormat, 4);
        settings.set(Setting::Accent, 5);
        settings.set(Setting::Compact, 1);
        settings.set(Setting::DisableShadows, 1);
        let mut payload = Vec::new();
        settings.encode(&mut payload);
        assert_eq!(payload.len(), 25);
        let legacy = Settings::decode(&payload[..23]).unwrap();
        assert_eq!(legacy.appearance, None);
        assert_eq!(legacy.get(Setting::Compact), 0);
        let mut event = Event::Settings(settings).encode();
        let Event::Settings(received) = Event::read_from(&mut event.as_slice()).unwrap() else {
            panic!()
        };
        assert_eq!(received.appearance, Some([1, 1]));
        assert_eq!(received.get(Setting::DateFormat), 4);
        assert_eq!(received.get(Setting::Accent), 5);
        *event.last_mut().unwrap() = 2;
        assert!(Event::read_from(&mut event.as_slice()).is_err());
    }

    #[test]
    fn date_format_uses_last_desktop_byte() {
        let mut settings = Settings::default();
        settings.set(Setting::DateFormat, 3);
        settings.set(Setting::DateFormat, 5);
        let mut bytes = Event::Settings(settings).encode();
        let decoded = Event::read_from(&mut bytes.as_slice()).unwrap();
        assert!(matches!(decoded, Event::Settings(s) if s.get(Setting::DateFormat) == 3));
        *bytes.last_mut().unwrap() = 5;
        assert!(Event::read_from(&mut bytes.as_slice()).is_err());
    }

    #[test]
    fn round_trips_selected_display_mode() {
        let mode = DisplayAction::Select {
            width: 1920,
            height: 1080,
            rate: 144,
            scale: 125,
        };
        let mut bytes = Vec::new();
        mode.send(&mut bytes).unwrap();
        let mut reader = RequestReader::default();
        let mut budget = bytes.len();
        assert!(reader.receive(&mut bytes.as_slice(), &mut budget).unwrap());
        assert!(matches!(reader.request(),Ok(Request::Display(action)) if action==mode));
    }
    #[test]
    fn validates_display_actions() {
        let mut bytes = Vec::new();
        DisplayAction::Revert.send(&mut bytes).unwrap();
        for action in [5, 255] {
            bytes[5] = action;
            let mut reader = RequestReader::default();
            let mut budget = bytes.len();
            assert!(reader.receive(&mut bytes.as_slice(), &mut budget).unwrap());
            if action == 255 {
                assert!(reader.request().is_err());
            } else {
                assert!(matches!(
                    reader.request(),
                    Ok(Request::Display(DisplayAction::Revert))
                ));
            }
        }
    }

    #[test]
    fn validates_setting_identifiers_and_values() {
        let mut bytes = Vec::new();
        change_setting(&mut bytes, Setting::Clock24Hour, 1).unwrap();
        let valid = |mut bytes: &[u8]| {
            let mut reader = RequestReader::default();
            let mut budget = bytes.len();
            assert!(reader.receive(&mut bytes, &mut budget).unwrap());
            match reader.request() {
                Ok(Request::ChangeSetting(Setting::Clock24Hour, 1)) => true,
                Err(error) if error.kind() == io::ErrorKind::InvalidData => false,
                other => panic!("unexpected settings request {other:?}"),
            }
        };
        assert!(valid(&bytes));
        bytes[6] = 45;
        assert!(!valid(&bytes));
        bytes[5] = 0xff;
        bytes[6] = 1;
        assert!(!valid(&bytes));
    }

    #[test]
    fn round_trips_settings_snapshot() {
        let mut settings = Settings {
            width: 1920,
            height: 1080,
            refresh_hz: 75,
            display: super::DisplayStatus {
                scale: 100,
                resolution: true,
                refresh: true,
                seconds: 15,
                failed: false,
            },
            available: true,
            save_error: true,
            ..Settings::default()
        };
        settings.set(Setting::LightTheme, 1);
        settings.display.scale = 125;
        let message = Event::Settings(settings).encode();
        assert!(matches!(Event::read_from(&mut message.as_slice()).unwrap(),
            Event::Settings(received) if received == settings));
    }
}
