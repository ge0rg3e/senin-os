use std::io::{self, Write};

use crate::{header, invalid};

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
        stream.write_all(&header(9, 1))?;
        stream.write_all(&[self as u8])
    }
}

pub fn hello_with_modes(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&header(1, 4))?;
    stream.write_all(&SCALE_VERSION.to_le_bytes())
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
        ]
        .get(usize::from(value.checked_sub(1)?))
        .copied()
    }

    pub fn accepts(self, value: u8) -> bool {
        value <= 1
    }

    fn bit(self) -> u8 {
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
        u8::from(self.flags & setting.bit() != 0)
    }

    pub fn set(&mut self, setting: Setting, value: u8) {
        if !setting.accepts(value) {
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
    }

    pub(crate) fn decode(bytes: &[u8]) -> io::Result<Self> {
        let flags = bytes[0];
        let scale = bytes[1];
        let status = bytes[2];
        if flags > 0x7f || !matches!(scale, 0 | 100 | 125 | 150 | 175 | 200) {
            return Err(invalid());
        }
        Ok(Self {
            flags: flags & 0x3f,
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
    fn validates_display_actions() {
        let mut bytes = Vec::new();
        DisplayAction::Revert.send(&mut bytes).unwrap();
        for action in [DisplayAction::Revert as u8, 255] {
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
