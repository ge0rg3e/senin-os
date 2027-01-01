//! Small GDBus binding for the session notification service. All GIO callbacks
//! run on this worker's GLib context. Only owned, bounded data crosses threads.
use super::{Message, Source};
use libloading::Library;
use std::{
    ffi::{c_char, c_void, CStr, CString},
    ptr::null_mut,
    sync::mpsc::{self, SyncSender},
};

type Ptr = *mut c_void;
type Str = *const c_char;
const NAME: &CStr = c"org.freedesktop.Notifications";
const PATH: &CStr = c"/org/freedesktop/Notifications";
const XML: &CStr = cr#"<node><interface name="org.freedesktop.Notifications">
<method name="GetCapabilities"><arg type="as" direction="out"/></method>
<method name="GetServerInformation"><arg type="s" direction="out"/><arg type="s" direction="out"/><arg type="s" direction="out"/><arg type="s" direction="out"/></method>
<method name="Notify"><arg type="s"/><arg type="u"/><arg type="s"/><arg type="s"/><arg type="s"/><arg type="as"/><arg type="a{sv}"/><arg type="i"/><arg type="u" direction="out"/></method>
<method name="CloseNotification"><arg type="u"/></method>
<signal name="ActionInvoked"><arg type="u"/><arg type="s"/></signal>
<signal name="NotificationClosed"><arg type="u"/><arg type="u"/></signal>
</interface></node>"#;

#[repr(C)]
struct Methods {
    call: unsafe extern "C" fn(Ptr, Str, Str, Str, Str, Ptr, Ptr, Ptr),
    unused: [usize; 10],
}

pub(super) struct Reply {
    sender: CString,
    pub default: bool,
    queue: SyncSender<(CString, u32, u32)>,
    wake: unsafe extern "C" fn(Ptr),
}

impl Reply {
    pub fn close(&self, id: u32, reason: u32) {
        // Zero denotes a click with a default action. Keep GDBus calls on the worker.
        if self
            .queue
            .try_send((self.sender.clone(), id, reason))
            .is_ok()
        {
            // The worker retains libgio for its entire lifetime.
            unsafe { (self.wake)(null_mut()) };
        }
    }
}

struct Service {
    queue: SyncSender<(CString, u32, u32)>,
    wake: unsafe extern "C" fn(Ptr),
    child: unsafe extern "C" fn(Ptr, usize) -> Ptr,
    count: unsafe extern "C" fn(Ptr) -> usize,
    lookup: unsafe extern "C" fn(Ptr, Str, Str, ...) -> i32,
    unref: unsafe extern "C" fn(Ptr),
    tx: SyncSender<Message>,
    next: u32,
    get: unsafe extern "C" fn(Ptr, usize, Str, ...),
    new: unsafe extern "C" fn(Str, ...) -> Ptr,
    respond: unsafe extern "C" fn(Ptr, Ptr),
}

unsafe extern "C" fn call(
    _: Ptr,
    sender: Str,
    _: Str,
    _: Str,
    method: Str,
    args: Ptr,
    invocation: Ptr,
    data: Ptr,
) {
    // GDBus checks the tuple signature against XML before dispatch. Borrowed
    // strings live through the invocation and never escape this callback.
    let service = &mut *data.cast::<Service>();
    let text = |index| {
        let mut value: Str = std::ptr::null();
        (service.get)(args, index, c"&s".as_ptr(), &mut value);
        // Keep metadata small, but allow multi-paragraph summaries and bodies.
        let message = matches!(index, 3 | 4);
        CStr::from_ptr(value)
            .to_string_lossy()
            .chars()
            .take(if message { 8192 } else { 240 })
            .map(|c| match c {
                '\n' if message => '\n',
                c if c.is_control() => ' ',
                c => c,
            })
            .collect::<String>()
    };
    let number = |index| {
        let mut id = 0u32;
        (service.get)(args, index, c"u".as_ptr(), &mut id);
        id
    };
    let response = match CStr::from_ptr(method).to_bytes() {
        b"Notify" => {
            let mut id = number(1);
            if id == 0 {
                service.next = service.next.wrapping_add(1).max(1);
                id = service.next;
            }
            let actions = (service.child)(args, 5);
            let default = (0..(service.count)(actions).min(128) / 2).any(|i| {
                let mut key: Str = std::ptr::null();
                (service.get)(actions, i * 2, c"&s".as_ptr(), &mut key);
                CStr::from_ptr(key) == c"default"
            });
            (service.unref)(actions);
            let hints = (service.child)(args, 6);
            let hint = |key: &CStr| {
                let mut value: Str = std::ptr::null();
                if (service.lookup)(hints, key.as_ptr(), c"&s".as_ptr(), &mut value) != 0 {
                    CStr::from_ptr(value)
                        .to_string_lossy()
                        .chars()
                        .take(240)
                        .collect()
                } else {
                    String::new()
                }
            };
            let desktop = hint(c"desktop-entry");
            let category = hint(c"category");
            let mut urgency = 1u8;
            (service.lookup)(hints, c"urgency".as_ptr(), c"y".as_ptr(), &mut urgency);
            let mut icon = text(2);
            if icon.is_empty() {
                icon = hint(c"image-path");
            }
            (service.unref)(hints);
            let reply = Reply {
                sender: CStr::from_ptr(sender).to_owned(),
                default,
                queue: service.queue.clone(),
                wake: service.wake,
            };
            let source = Source {
                app: text(0),
                desktop,
                icon: super::assets::notification_icon(&icon),
                reply: Some(reply),
                urgency,
                category,
            };
            let _ = service
                .tx
                .try_send(Message::New(id, source, text(3), text(4)));
            (service.new)(c"(u)".as_ptr(), id)
        }
        b"CloseNotification" => {
            let _ = service.tx.try_send(Message::Close(number(0)));
            null_mut()
        }
        b"GetCapabilities" => {
            let values = [c"body".as_ptr(), c"actions".as_ptr(), std::ptr::null()];
            (service.new)(c"(^as)".as_ptr(), values.as_ptr())
        }
        _ => (service.new)(
            c"(ssss)".as_ptr(),
            c"Senin".as_ptr(),
            c"Senin".as_ptr(),
            c"0.1".as_ptr(),
            c"1.2".as_ptr(),
        ),
    };
    (service.respond)(invocation, response);
}

pub(super) fn listen(tx: SyncSender<Message>) -> Result<(), Box<dyn std::error::Error>> {
    // The session process owns the worker, library and callback data for the
    // life of the event loop. Null GError outputs discard optional details.
    unsafe {
        let gio = Library::new("libgio-2.0.so.0")?;
        let (queue, replies) = mpsc::sync_channel(128);
        let emit = gio.get::<unsafe extern "C" fn(Ptr, Str, Str, Str, Str, Ptr, Ptr) -> i32>(
            b"g_dbus_connection_emit_signal",
        )?;
        let mut service = Service {
            queue,
            wake: *gio.get(b"g_main_context_wakeup")?,
            child: *gio.get(b"g_variant_get_child_value")?,
            count: *gio.get(b"g_variant_n_children")?,
            lookup: *gio.get(b"g_variant_lookup")?,
            unref: *gio.get(b"g_variant_unref")?,
            tx,
            next: 0,
            get: *gio.get(b"g_variant_get_child")?,
            new: *gio.get(b"g_variant_new")?,
            respond: *gio.get(b"g_dbus_method_invocation_return_value")?,
        };
        let connect = gio.get::<unsafe extern "C" fn(i32, Ptr, Ptr) -> Ptr>(b"g_bus_get_sync")?;
        let parse =
            gio.get::<unsafe extern "C" fn(Str, Ptr) -> Ptr>(b"g_dbus_node_info_new_for_xml")?;
        let lookup =
            gio.get::<unsafe extern "C" fn(Ptr, Str) -> Ptr>(b"g_dbus_node_info_lookup_interface")?;
        let register =
            gio.get::<unsafe extern "C" fn(Ptr, Str, Ptr, *const Methods, Ptr, Ptr, Ptr) -> u32>(
                b"g_dbus_connection_register_object",
            )?;
        let own = gio.get::<unsafe extern "C" fn(Ptr, Str, u32, Ptr, Ptr, Ptr, Ptr) -> u32>(
            b"g_bus_own_name_on_connection",
        )?;
        let iterate =
            gio.get::<unsafe extern "C" fn(Ptr, i32) -> i32>(b"g_main_context_iteration")?;
        let conn = connect(2, null_mut(), null_mut());
        let node = parse(XML.as_ptr(), null_mut());
        if conn.is_null() || node.is_null() {
            return Err("Session bus unavailable".into());
        }
        let interface = lookup(node, NAME.as_ptr());
        let methods = Methods {
            call,
            unused: [0; 10],
        };
        if interface.is_null()
            || register(
                conn,
                PATH.as_ptr(),
                interface,
                &methods,
                (&raw mut service).cast(),
                null_mut(),
                null_mut(),
            ) == 0
        {
            return Err("Cannot register notification service".into());
        }
        own(
            conn,
            NAME.as_ptr(),
            4,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        );
        loop {
            iterate(null_mut(), 1);
            for (sender, id, reason) in replies.try_iter() {
                let signal = |name: &CStr, args| {
                    emit(
                        conn,
                        sender.as_ptr(),
                        PATH.as_ptr(),
                        NAME.as_ptr(),
                        name.as_ptr(),
                        args,
                        null_mut(),
                    );
                };
                if reason == 0 {
                    signal(
                        c"ActionInvoked",
                        (service.new)(c"(us)".as_ptr(), id, c"default".as_ptr()),
                    );
                }
                signal(
                    c"NotificationClosed",
                    (service.new)(c"(uu)".as_ptr(), id, if reason == 0 { 2 } else { reason }),
                );
            }
        }
    }
}
