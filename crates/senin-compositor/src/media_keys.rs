use senin_gio::mpris::Transport;
use xkeysym::key;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaKey {
    Volume(bool),
    Mute { mic: bool },
    Playback(Transport),
}

impl MediaKey {
    pub(crate) fn from_symbol(symbol: u32) -> Option<Self> {
        Some(match symbol {
            key::XF86_AudioLowerVolume => Self::Volume(false),
            key::XF86_AudioRaiseVolume => Self::Volume(true),
            key::XF86_AudioMute => Self::Mute { mic: false },
            key::XF86_AudioMicMute => Self::Mute { mic: true },
            // XKB maps the combined play/pause key to AudioPlay.
            key::XF86_AudioPlay => Self::Playback(Transport::Toggle),
            key::XF86_AudioPause => Self::Playback(Transport::Pause),
            key::XF86_AudioStop => Self::Playback(Transport::Stop),
            key::XF86_AudioPrev => Self::Playback(Transport::Previous),
            key::XF86_AudioNext => Self::Playback(Transport::Next),
            _ => return None,
        })
    }

    pub(crate) fn repeats(self) -> bool {
        matches!(self, Self::Volume(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_volume_steps_repeat() {
        for symbol in [0x1008ff11, 0x1008ff13] {
            assert!(MediaKey::from_symbol(symbol).unwrap().repeats());
        }
        for symbol in [
            0x1008ff12, 0x1008ff14, 0x1008ff15, 0x1008ff16, 0x1008ff17, 0x1008ff31, 0x1008ffb2,
        ] {
            assert!(!MediaKey::from_symbol(symbol).unwrap().repeats());
        }
        assert_eq!(
            MediaKey::from_symbol(0x1008ff14),
            Some(MediaKey::Playback(Transport::Toggle))
        );
        assert_eq!(MediaKey::from_symbol(0x20), None);
    }
}
