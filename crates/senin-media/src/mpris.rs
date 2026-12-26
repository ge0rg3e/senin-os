//! A per-window playback endpoint. GIO callbacks only enqueue transport
//! commands; playback and decoding remain owned by the Media event loop.
use super::{Media, Update};
use senin_gio::{
    mpris::{Transport, PATH, PLAYER},
    Gio, Methods, Ptr, Str,
};
use std::{
    ffi::{CStr, CString},
    ptr::{null, null_mut},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    time::Duration,
};

const ROOT: &CStr = c"org.mpris.MediaPlayer2";
const XML: &CStr = c"<node>
<interface name='org.mpris.MediaPlayer2'>
  <property name='Identity' type='s' access='read'/>
  <property name='CanQuit' type='b' access='read'/>
  <property name='CanRaise' type='b' access='read'/>
  <property name='HasTrackList' type='b' access='read'/>
</interface>
<interface name='org.mpris.MediaPlayer2.Player'>
  <method name='PlayPause'/><method name='Play'/><method name='Pause'/>
  <method name='Stop'/><method name='Next'/><method name='Previous'/>
  <property name='PlaybackStatus' type='s' access='read'/>
  <property name='Metadata' type='a{sv}' access='read'/>
  <property name='CanControl' type='b' access='read'/>
  <property name='CanPlay' type='b' access='read'/>
  <property name='CanPause' type='b' access='read'/>
  <property name='CanGoNext' type='b' access='read'/>
  <property name='CanGoPrevious' type='b' access='read'/>
  <property name='CanSeek' type='b' access='read'/>
</interface>
</node>";

#[derive(Default, PartialEq, Eq, Clone)]
struct State {
    title: Option<CString>,
    playing: bool,
    stopped: bool,
    siblings: bool,
}

pub(super) struct Publisher {
    events: Sender<Update>,
    sender: Option<Sender<State>>,
    last: State,
}

impl Publisher {
    pub fn new(events: Sender<Update>) -> Self {
        Self {
            events,
            sender: None,
            last: State::default(),
        }
    }

    pub fn update(&mut self, media: &Media) {
        let state = if media.playable() {
            State {
                title: media
                    .source
                    .as_ref()
                    .and_then(|s| CString::new(s.name()).ok()),
                playing: media.playing(),
                stopped: media.ended,
                siblings: media.gallery.len() > 1,
            }
        } else {
            State::default()
        };
        if self.last == state {
            return;
        }
        self.last = state.clone();
        let tx = self.sender.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel();
            let events = self.events.clone();
            std::thread::spawn(move || unsafe { serve(events, rx) });
            tx
        });
        let _ = tx.send(state);
    }
}

struct Service {
    api: Gio,
    events: Sender<Update>,
    state: State,
}

impl Service {
    unsafe fn property(&self, name: &CStr) -> Ptr {
        let api = &self.api;
        let enabled = self.state.title.is_some();
        let boolean = |value: bool| (api.g_variant_new)(c"b".as_ptr(), i32::from(value));
        let string = |value: &CStr| (api.g_variant_new)(c"s".as_ptr(), value.as_ptr());
        match name.to_bytes() {
            b"Identity" => string(c"Senin Media"),
            b"PlaybackStatus" => string(if self.state.playing {
                c"Playing"
            } else if !enabled || self.state.stopped {
                c"Stopped"
            } else {
                c"Paused"
            }),
            b"Metadata" => {
                let dict = (api.g_variant_dict_new)(null_mut());
                if let Some(title) = &self.state.title {
                    (api.g_variant_dict_insert_value)(dict, c"xesam:title".as_ptr(), string(title));
                }
                let value = (api.g_variant_dict_end)(dict);
                (api.g_variant_dict_unref)(dict);
                value
            }
            b"CanGoNext" | b"CanGoPrevious" => boolean(self.state.siblings),
            b"CanControl" | b"CanPlay" | b"CanPause" => boolean(enabled),
            _ => boolean(false),
        }
    }

    unsafe fn notify(&self, conn: Ptr) {
        let api = &self.api;
        let dict = (api.g_variant_dict_new)(null_mut());
        for key in [
            c"PlaybackStatus",
            c"Metadata",
            c"CanGoNext",
            c"CanGoPrevious",
            c"CanControl",
            c"CanPlay",
            c"CanPause",
        ] {
            (api.g_variant_dict_insert_value)(dict, key.as_ptr(), self.property(key));
        }
        let params = (api.g_variant_new)(
            c"(s@a{sv}@as)".as_ptr(),
            PLAYER.as_ptr(),
            (api.g_variant_dict_end)(dict),
            (api.g_variant_new_strv)(null(), 0),
        );
        (api.g_variant_dict_unref)(dict);
        (api.g_dbus_connection_emit_signal)(
            conn,
            null(),
            PATH.as_ptr(),
            c"org.freedesktop.DBus.Properties".as_ptr(),
            c"PropertiesChanged".as_ptr(),
            params,
            null_mut(),
        );
    }
}

unsafe extern "C" fn get(_: Ptr, _: Str, _: Str, _: Str, name: Str, _: Ptr, data: Ptr) -> Ptr {
    let service = &*data.cast::<Service>();
    service.property(CStr::from_ptr(name))
}

unsafe extern "C" fn call(
    _: Ptr,
    _: Str,
    _: Str,
    _: Str,
    name: Str,
    _: Ptr,
    invocation: Ptr,
    data: Ptr,
) {
    let service = &*data.cast::<Service>();
    let action = [
        Transport::Toggle,
        Transport::Play,
        Transport::Pause,
        Transport::Stop,
        Transport::Next,
        Transport::Previous,
    ]
    .into_iter()
    .find(|action| action.method() == CStr::from_ptr(name));
    if let Some(action) = action {
        let _ = service.events.send(Update::Transport(action));
    }
    (service.api.g_dbus_method_invocation_return_value)(invocation, null_mut());
}

static METHODS: Methods = Methods {
    get,
    call,
    unused: [0; 9],
};

unsafe fn serve(events: Sender<Update>, rx: Receiver<State>) {
    let Ok(api) = Gio::load() else {
        return;
    };
    let conn = (api.g_bus_get_sync)(2, null_mut(), null_mut());
    if conn.is_null() {
        return;
    }
    (api.g_dbus_connection_set_exit_on_close)(conn, 0);
    let node = (api.g_dbus_node_info_new_for_xml)(XML.as_ptr(), null_mut());
    if node.is_null() {
        (api.g_object_unref)(conn);
        return;
    }
    let ctx = (api.g_main_context_new)();
    (api.g_main_context_push_thread_default)(ctx);
    let mut service = Service {
        api,
        events,
        state: State::default(),
    };
    let data = (&raw mut service).cast();
    let api = &service.api;
    // The callbacks borrow service on this thread. Unregister both
    // interfaces before the worker drops that state.
    let mut registrations = Vec::new();
    for name in [ROOT, PLAYER] {
        let info = (api.g_dbus_node_info_lookup_interface)(node, name.as_ptr());
        let id = (api.g_dbus_connection_register_object)(
            conn,
            PATH.as_ptr(),
            info,
            &METHODS,
            data,
            null_mut(),
            null_mut(),
        );
        if id == 0 {
            break;
        }
        registrations.push(id);
    }
    (api.g_dbus_node_info_unref)(node);
    if registrations.len() == 2 {
        let name = CString::new(format!(
            "org.mpris.MediaPlayer2.senin.instance{}",
            std::process::id()
        ))
        .unwrap();
        let owner = (api.g_bus_own_name_on_connection)(
            conn,
            name.as_ptr(),
            4,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        );
        loop {
            match rx.recv_timeout(Duration::from_millis(32)) {
                Ok(state) => {
                    service.state = state;
                    service.notify(conn);
                }
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
            for _ in 0..32 {
                if (api.g_main_context_iteration)(ctx, 0) == 0 {
                    break;
                }
            }
        }
        (api.g_bus_unown_name)(owner);
    }
    for id in registrations {
        (api.g_dbus_connection_unregister_object)(conn, id);
    }
    (api.g_main_context_pop_thread_default)(ctx);
    (api.g_main_context_unref)(ctx);
    (api.g_object_unref)(conn);
}
