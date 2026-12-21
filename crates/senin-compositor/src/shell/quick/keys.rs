use super::devices::{Devices, Level};
use crate::media_keys::MediaKey;
use senin_gio::mpris::Controller;
use std::sync::mpsc::{self, Receiver, SyncSender};

pub(crate) struct MediaKeys {
    sender: SyncSender<MediaKey>,
    levels: Receiver<(bool, Level)>,
}

impl MediaKeys {
    pub(crate) fn start() -> Self {
        let (sender, keys) = mpsc::sync_channel(32);
        let (output, levels) = mpsc::channel();
        std::thread::spawn(move || {
            let mut player = None;
            let mut pending = None;
            while let Some(key) = pending.take().or_else(|| keys.recv().ok()) {
                match key {
                    MediaKey::Playback(command) => {
                        if player.is_none() {
                            player = Controller::connect();
                        }
                        if let Some(player) = &mut player {
                            player.send(command);
                        }
                    }
                    _ => {
                        // A wheel may generate many steps while wpctl is busy.
                        // Preserve ordering around reversals, mute and playback.
                        let mut count = 1;
                        if key.repeats() {
                            while let Ok(next) = keys.try_recv() {
                                if next != key {
                                    pending = Some(next);
                                    break;
                                }
                                count += 1;
                            }
                        }
                        if let Some(result) = Devices::hardware_key(key, count) {
                            if output.send(result).is_err() {
                                break;
                            }
                        }
                    }
                }
            }
        });
        Self { sender, levels }
    }

    pub(crate) fn press(&self, key: MediaKey) {
        let _ = self.sender.try_send(key);
    }

    pub(crate) fn updates(&self) -> impl Iterator<Item = (bool, Level)> + '_ {
        self.levels.try_iter()
    }
}
