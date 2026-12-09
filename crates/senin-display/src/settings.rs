use std::io::{self, Write};

use crate::{header, invalid};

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
    FrameLimit,
}

impl Setting {
    pub(crate) fn decode(value: u8) -> Option<Self> {
        [
            Self::LightTheme,
            Self::ReducedMotion,
            Self::OpaquePanels,
            Self::HighContrast,
            Self::HideDesktopItems,
            Self::Clock24Hour,
            Self::FrameLimit,
        ]
        .get(usize::from(value.checked_sub(1)?))
        .copied()
    }

    pub fn accepts(self, value: u8) -> bool {
        match self {
            Self::FrameLimit => matches!(value, 0 | 30 | 60),
            _ => value <= 1,
        }
    }

    fn bit(self) -> u8 {
        1 << (self as u8 - 1)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    flags: u8,
    pub frame_limit: u8,
    pub width: u16,
    pub height: u16,
    pub refresh_hz: u16,
    pub available: bool,
    pub save_error: bool,
}

impl Settings {
    pub fn get(self, setting: Setting) -> u8 {
        match setting {
            Setting::FrameLimit => self.frame_limit,
            _ => u8::from(self.flags & setting.bit() != 0),
        }
    }

    pub fn set(&mut self, setting: Setting, value: u8) {
        if !setting.accepts(value) {
            return;
        }
        match setting {
            Setting::FrameLimit => self.frame_limit = value,
            _ => {
                let bit = setting.bit();
                self.flags = (self.flags & !bit) | (value * bit);
            }
        }
    }

    pub(crate) fn encode(self, bytes: &mut Vec<u8>) {
        bytes.extend([
            self.flags,
            self.frame_limit,
            u8::from(self.available) | (u8::from(self.save_error) << 1),
        ]);
        for value in [self.width, self.height, self.refresh_hz] {
            bytes.extend(value.to_le_bytes());
        }
    }

    pub(crate) fn decode(bytes: &[u8]) -> io::Result<Self> {
        let flags = bytes[0];
        let frame_limit = bytes[1];
        let status = bytes[2];
        if flags > 0x3f || status > 3 || !Setting::FrameLimit.accepts(frame_limit) {
            return Err(invalid());
        }
        Ok(Self {
            flags,
            frame_limit,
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
    fn validates_setting_identifiers_and_values() {
        let mut bytes = Vec::new();
        change_setting(&mut bytes, Setting::FrameLimit, 30).unwrap();
        let valid = |mut bytes: &[u8]| {
            let mut reader = RequestReader::default();
            let mut budget = bytes.len();
            assert!(reader.receive(&mut bytes, &mut budget).unwrap());
            match reader.request() {
                Ok(Request::ChangeSetting(Setting::FrameLimit, 30)) => true,
                Err(error) if error.kind() == io::ErrorKind::InvalidData => false,
                other => panic!("unexpected settings request {other:?}"),
            }
        };
        assert!(valid(&bytes));
        bytes[6] = 45;
        assert!(!valid(&bytes));
        bytes[5] = 0xff;
        bytes[6] = 30;
        assert!(!valid(&bytes));
    }

    #[test]
    fn round_trips_settings_snapshot() {
        let mut settings = Settings {
            width: 1920,
            height: 1080,
            refresh_hz: 75,
            available: true,
            save_error: true,
            ..Settings::default()
        };
        settings.set(Setting::LightTheme, 1);
        settings.set(Setting::FrameLimit, 60);
        let message = Event::Settings(settings).encode();
        assert!(matches!(Event::read_from(&mut message.as_slice()).unwrap(),
            Event::Settings(received) if received == settings));
    }
}
