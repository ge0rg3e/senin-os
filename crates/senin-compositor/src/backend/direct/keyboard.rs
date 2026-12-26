use std::time::{Duration, Instant};

use senin_display::{Key, Modifiers};
use xkbcommon::xkb;

use crate::{host::named_key, Error};

const REPEAT_DELAY: Duration = Duration::from_millis(450);
const REPEAT_INTERVAL: Duration = Duration::from_millis(34);

pub(super) enum Action {
    Key(Key, Modifiers),
    Media(crate::media_keys::MediaKey),
    SwitchVt(i32),
    ToggleStart,
    Capture(crate::state::capture::Shortcut),
}

pub(super) struct Keyboard {
    keymap: xkb::Keymap,
    pub(super) super_tap: crate::super_tap::SuperTap,
    state: xkb::State,
    repeat: Option<(xkb::Keycode, Instant)>,
}

impl Keyboard {
    pub fn new() -> Result<Self, Error> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_names(
            &context,
            "",
            "",
            "",
            "",
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .ok_or("could not load the XKB keyboard configuration")?;
        let state = xkb::State::new(&keymap);
        Ok(Self {
            keymap,
            state,
            repeat: None,
            super_tap: Default::default(),
        })
    }

    pub fn key(&mut self, code: u32, pressed: bool) -> Option<Action> {
        // XKB assigns evdev keycodes starting at eight.
        let code = xkb::Keycode::new(code.checked_add(8)?);
        if !pressed {
            self.state.update_key(code, xkb::KeyDirection::Up);
            if self.repeat.is_some_and(|(key, _)| code == key) {
                self.repeat = None;
            }
            return self
                .super_tap
                .release(code.raw())
                .then_some(Action::ToggleStart);
        }
        self.state.update_key(code, xkb::KeyDirection::Down);
        let modifiers = self.modifiers();
        let symbol = self.state.key_get_one_sym(code);
        self.super_tap.press(code.raw(), symbol.raw());
        if let Some(key) = crate::media_keys::MediaKey::from_symbol(symbol.raw()) {
            self.repeat = None;
            if modifiers.ctrl || modifiers.alt || modifiers.logo {
                return None;
            }
            self.repeat = key.repeats().then(|| (code, Instant::now() + REPEAT_DELAY));
            return Some(Action::Media(key));
        }
        if let Some(action) = crate::state::capture::shortcut(symbol.raw(), modifiers) {
            self.repeat = None;
            return Some(Action::Capture(action));
        }
        let vt = match symbol.raw() {
            sym @ 0x1008fe01..=0x1008fe0c => Some(sym - 0x1008fe00),
            sym @ 0xffbe..=0xffc9 if modifiers.ctrl && modifiers.alt => Some(sym - 0xffbd),
            _ => None,
        };
        if let Some(vt) = vt {
            self.repeat = None;
            return Some(Action::SwitchVt(vt as i32));
        }
        let key = Self::decode(symbol)?;
        self.repeat = (!modifiers.logo && self.keymap.key_repeats(code))
            .then(|| (code, Instant::now() + REPEAT_DELAY));
        Some(Action::Key(key, modifiers))
    }

    pub fn repeat(&mut self) -> Option<Action> {
        let (key, deadline) = self.repeat?;
        let now = Instant::now();
        if now < deadline {
            return None;
        }
        self.repeat = Some((key, now + REPEAT_INTERVAL));
        let symbol = self.state.key_get_one_sym(key);
        if let Some(media) = crate::media_keys::MediaKey::from_symbol(symbol.raw()) {
            return media.repeats().then_some(Action::Media(media));
        }
        Some(Action::Key(Self::decode(symbol)?, self.modifiers()))
    }

    pub fn timeout(&self) -> Duration {
        self.repeat.map_or(Duration::MAX, |(_, deadline)| {
            deadline.saturating_duration_since(Instant::now())
        })
    }

    pub(super) fn modifiers(&self) -> Modifiers {
        let active = |name| {
            self.state
                .mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE)
        };
        Modifiers {
            ctrl: active(xkb::MOD_NAME_CTRL),
            shift: active(xkb::MOD_NAME_SHIFT),
            alt: active(xkb::MOD_NAME_ALT),
            logo: active(xkb::MOD_NAME_LOGO),
        }
    }

    fn decode(symbol: xkb::Keysym) -> Option<Key> {
        named_key(symbol.raw()).map(Key::Named).or_else(|| {
            char::from_u32(xkb::keysym_to_utf32(symbol))
                .filter(|value| !value.is_control())
                .map(Key::Text)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consumer_keys_repeat_only_for_volume() {
        let mut keyboard = Keyboard::new().unwrap();
        for code in [113, 114, 115, 163, 164, 165, 166] {
            assert!(
                matches!(keyboard.key(code, true), Some(Action::Media(_))),
                "{code}"
            );
            assert_eq!(keyboard.repeat.is_some(), matches!(code, 114 | 115));
            assert!(keyboard.key(code, false).is_none());
            assert!(keyboard.repeat.is_none());
        }
    }

    #[test]
    fn either_windows_key_toggles_start_on_release() {
        let mut keyboard = Keyboard::new().unwrap();
        for code in [125, 126] {
            assert!(keyboard.key(code, true).is_none());
            assert!(matches!(
                keyboard.key(code, false),
                Some(Action::ToggleStart)
            ));
        }
    }

    #[test]
    fn super_v_does_not_repeat_or_open_start() {
        let mut keyboard = Keyboard::new().unwrap();
        keyboard.key(125, true);
        assert!(
            matches!(keyboard.key(47,true),Some(Action::Key(Key::Text('v'),mods)) if mods.logo)
        );
        assert!(keyboard.repeat.is_none());
        assert!(keyboard.key(47, false).is_none());
        assert!(keyboard.key(125, false).is_none());
    }

    #[test]
    fn control_alt_function_key_requests_a_vt_switch() {
        let mut keyboard = Keyboard::new().unwrap();
        keyboard.key(29, true); // KEY_LEFTCTRL
        keyboard.key(56, true); // KEY_LEFTALT
        assert!(matches!(keyboard.key(60, true), Some(Action::SwitchVt(2))));
        keyboard.key(60, false);
        keyboard.key(56, false);
        keyboard.key(29, false);
        assert!(matches!(
            keyboard.key(60, true),
            Some(Action::Key(Key::Named(senin_display::NamedKey::F2), _))
        ));
    }
}
