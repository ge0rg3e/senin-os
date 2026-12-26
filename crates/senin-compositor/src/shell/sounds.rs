use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, SyncSender},
    thread,
    time::Duration,
};

use udev::{Event, MonitorBuilder};

const VERSIONED_SOUND_DIRECTORY: &str = "/usr/local/lib/senin/current/sounds";
const SHARED_SOUND_DIRECTORY: &str = "/usr/local/share/senin/sounds";
const TIMEOUT: &str = "/usr/bin/timeout";
const PLAYER: &str = "/usr/bin/pw-play";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sound {
    Welcome,
    Poweroff,
    Notification,
    Error,
    Warning,
    DeviceConnected,
    DeviceDisconnected,
    Screenshot,
}

impl Sound {
    fn filename(self) -> &'static str {
        match self {
            Self::Welcome => "startup.wav",
            Self::Poweroff => "poweroff.wav",
            Self::Notification => "notification.wav",
            Self::Error => "error.wav",
            Self::Warning => "warning.wav",
            Self::DeviceConnected => "device-connected.wav",
            Self::DeviceDisconnected => "device-disconnected.wav",
            Self::Screenshot => "screenshot.wav",
        }
    }

    fn path(self) -> PathBuf {
        let versioned = Path::new(VERSIONED_SOUND_DIRECTORY).join(self.filename());
        if versioned.is_file() {
            versioned
        } else {
            Path::new(SHARED_SOUND_DIRECTORY).join(self.filename())
        }
    }
}

enum Request {
    Play(Sound),
    PlayAndWait(Sound, SyncSender<()>),
}

#[derive(Clone)]
pub(crate) struct Player {
    queue: SyncSender<Request>,
}

impl Player {
    pub(crate) fn new() -> Self {
        let (queue, requests) = mpsc::sync_channel(16);
        thread::spawn(move || {
            while let Ok(request) = requests.recv() {
                let (sound, completed) = match request {
                    Request::Play(sound) => (sound, None),
                    Request::PlayAndWait(sound, completed) => (sound, Some(completed)),
                };
                play_blocking(sound);
                if let Some(completed) = completed {
                    let _ = completed.send(());
                }
            }
        });
        let player = Self { queue };
        player.watch_usb_storage();
        player
    }

    fn watch_usb_storage(&self) {
        let monitor = match MonitorBuilder::new()
            .and_then(|monitor| monitor.match_subsystem("usb"))
            .and_then(MonitorBuilder::listen)
        {
            Ok(monitor) => monitor,
            Err(error) => {
                tracing::warn!(%error, "could not monitor USB storage events");
                return;
            }
        };
        let player = self.clone();
        thread::spawn(move || {
            let mut storage_interfaces = HashSet::new();
            loop {
                let mut received = false;
                for event in monitor.iter() {
                    received = true;
                    if let Some(sound) = usb_storage_sound(&event, &mut storage_interfaces) {
                        player.play(sound);
                    }
                }
                if !received {
                    thread::sleep(Duration::from_millis(100));
                }
            }
        });
    }

    pub(crate) fn play(&self, sound: Sound) {
        if let Err(error) = self.queue.try_send(Request::Play(sound)) {
            tracing::warn!(?sound, %error, "could not queue system sound");
        }
    }

    pub(crate) fn play_and_wait(&self, sound: Sound) {
        let (completed, wait) = mpsc::sync_channel(0);
        if let Err(error) = self.queue.send(Request::PlayAndWait(sound, completed)) {
            tracing::warn!(?sound, %error, "could not queue system sound");
        } else if wait.recv().is_err() {
            tracing::warn!(?sound, "system sound playback worker stopped");
        }
    }
}

pub(crate) fn play_blocking(sound: Sound) {
    let path = sound.path();
    match Command::new(TIMEOUT)
        .args(["--kill-after=1", "4", PLAYER])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(status) if status.success() => {}
        Ok(status) => tracing::debug!(?sound, %status, "system sound playback failed"),
        Err(error) => tracing::debug!(?sound, %error, "could not play system sound"),
    }
}

fn usb_storage_sound(event: &Event, storage_interfaces: &mut HashSet<String>) -> Option<Sound> {
    usb_storage_sound_for(
        event.action().and_then(|value| value.to_str())?,
        event.devtype().and_then(|value| value.to_str())?,
        event
            .attribute_value("bInterfaceClass")
            .and_then(|value| value.to_str()),
        &event.devpath().to_string_lossy(),
        storage_interfaces,
    )
}

fn usb_storage_sound_for(
    action: &str,
    devtype: &str,
    interface_class: Option<&str>,
    device_path: &str,
    storage_interfaces: &mut HashSet<String>,
) -> Option<Sound> {
    match action {
        "add"
            if devtype == "usb_interface"
                && interface_class.is_some_and(|class| class.trim() == "08") =>
        {
            storage_interfaces
                .insert(device_path.to_owned())
                .then_some(Sound::DeviceConnected)
        }
        "remove" if storage_interfaces.remove(device_path) => Some(Sound::DeviceDisconnected),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_has_a_bundled_asset() {
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../distro/common/sounds");
        for sound in [
            Sound::Welcome,
            Sound::Poweroff,
            Sound::Notification,
            Sound::Error,
            Sound::Warning,
            Sound::DeviceConnected,
            Sound::DeviceDisconnected,
            Sound::Screenshot,
        ] {
            assert!(assets.join(sound.filename()).is_file(), "{sound:?}");
        }
    }

    #[test]
    fn usb_storage_add_and_remove_select_device_sounds() {
        let mut storage_interfaces = HashSet::new();
        assert_eq!(
            usb_storage_sound_for(
                "add",
                "usb_interface",
                Some("08"),
                "/devices/usb/interface0",
                &mut storage_interfaces
            ),
            Some(Sound::DeviceConnected)
        );
        assert_eq!(
            usb_storage_sound_for(
                "remove",
                "usb_interface",
                None,
                "/devices/usb/interface0",
                &mut storage_interfaces
            ),
            Some(Sound::DeviceDisconnected)
        );
    }

    #[test]
    fn unrelated_usb_events_do_not_select_device_sounds() {
        let mut storage_interfaces = HashSet::new();
        assert_eq!(
            usb_storage_sound_for(
                "change",
                "usb_interface",
                Some("08"),
                "/devices/usb/interface0",
                &mut storage_interfaces
            ),
            None
        );
        assert_eq!(
            usb_storage_sound_for(
                "add",
                "block",
                Some("08"),
                "/devices/usb/disk0",
                &mut storage_interfaces
            ),
            None
        );
        assert_eq!(
            usb_storage_sound_for(
                "add",
                "usb_interface",
                Some("03"),
                "/devices/usb/interface0",
                &mut storage_interfaces
            ),
            None
        );
        assert_eq!(
            usb_storage_sound_for(
                "remove",
                "usb_interface",
                None,
                "/devices/usb/interface0",
                &mut storage_interfaces
            ),
            None
        );
    }

    #[test]
    fn duplicate_storage_interface_adds_only_play_one_sound() {
        let mut storage_interfaces = HashSet::new();
        assert_eq!(
            usb_storage_sound_for(
                "add",
                "usb_interface",
                Some("08"),
                "/devices/usb/interface0",
                &mut storage_interfaces
            ),
            Some(Sound::DeviceConnected)
        );
        assert_eq!(
            usb_storage_sound_for(
                "add",
                "usb_interface",
                Some("08"),
                "/devices/usb/interface0",
                &mut storage_interfaces
            ),
            None
        );
    }
}
