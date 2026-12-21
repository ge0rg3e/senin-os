//! Run blocking MPRIS calls on a worker, never on the display thread.
use crate::{Gio, Ptr};
use std::ffi::{CStr, CString};
use std::ptr::null_mut;

pub const PATH: &CStr = c"/org/mpris/MediaPlayer2";
pub const PLAYER: &CStr = c"org.mpris.MediaPlayer2.Player";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Toggle,
    Play,
    Pause,
    Stop,
    Next,
    Previous,
}

impl Transport {
    pub fn method(self) -> &'static CStr {
        match self {
            Self::Toggle => c"PlayPause",
            Self::Play => c"Play",
            Self::Pause => c"Pause",
            Self::Stop => c"Stop",
            Self::Next => c"Next",
            Self::Previous => c"Previous",
        }
    }

    fn capability(self, playing: bool) -> &'static CStr {
        match self {
            Self::Next => c"CanGoNext",
            Self::Previous => c"CanGoPrevious",
            Self::Stop => c"CanControl",
            Self::Pause => c"CanPause",
            Self::Toggle if playing => c"CanPause",
            _ => c"CanPlay",
        }
    }
}

pub struct Controller {
    api: Gio,
    connection: Ptr,
    last: Option<CString>,
}

impl Controller {
    pub fn connect() -> Option<Self> {
        unsafe {
            let api = Gio::load().ok()?;
            let connection = (api.g_bus_get_sync)(2, null_mut(), null_mut());
            if connection.is_null() {
                return None;
            }
            (api.g_dbus_connection_set_exit_on_close)(connection, 0);
            Some(Self {
                api,
                connection,
                last: None,
            })
        }
    }

    pub fn send(&mut self, command: Transport) -> bool {
        let api = &self.api;
        let conn = self.connection;
        unsafe {
            let Some(reply) = api.request(
                conn,
                (c"org.freedesktop.DBus", c"/org/freedesktop/DBus"),
                c"org.freedesktop.DBus",
                c"ListNames",
                null_mut(),
                c"(as)",
            ) else {
                return false;
            };
            let names = reply.child(0);
            let mut candidates = Vec::new();
            for index in 0..(api.g_variant_n_children)(names.1) {
                let name = api.string(names.1, index);
                if !name.as_bytes().starts_with(b"org.mpris.MediaPlayer2.") {
                    continue;
                }
                let params = (api.g_variant_new)(c"(s)".as_ptr(), PLAYER.as_ptr());
                let Some(properties) = api.request(
                    conn,
                    (&name, PATH),
                    c"org.freedesktop.DBus.Properties",
                    c"GetAll",
                    params,
                    c"(a{sv})",
                ) else {
                    continue;
                };
                let props = properties.child(0);
                let rank = match props.text(c"PlaybackStatus").as_str() {
                    "Playing" => 3,
                    "Paused" => 2,
                    "Stopped" => 1,
                    _ => continue,
                };
                if !props.flag(c"CanControl", true) {
                    continue;
                }
                let allowed = props.flag(command.capability(rank == 3), true);
                let recent = self.last.as_ref() == Some(&name);
                candidates.push(((rank, recent, allowed), name));
            }
            // Never skip an unrelated paused player when the playing one
            // has no next track. Send at most one command for each press.
            let Some(((_, _, true), name)) = candidates.into_iter().max_by_key(|(score, _)| *score)
            else {
                return false;
            };
            if api
                .request(
                    conn,
                    (&name, PATH),
                    PLAYER,
                    command.method(),
                    null_mut(),
                    c"()",
                )
                .is_none()
            {
                return false;
            }
            self.last = Some(name);
            true
        }
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        unsafe {
            (self.api.g_object_unref)(self.connection);
        }
    }
}
