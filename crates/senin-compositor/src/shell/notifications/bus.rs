//! Small GDBus binding for the session notification service. All GIO callbacks
//! run on this worker's GLib context. Only owned, bounded text crosses threads.
use super::Message;
use libloading::Library;
use std::{
    ffi::{c_char, c_void, CStr},
    ptr::null_mut,
    sync::mpsc::SyncSender,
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
</interface></node>"#;

#[repr(C)]
struct Methods {
    call: unsafe extern "C" fn(Ptr, Str, Str, Str, Str, Ptr, Ptr, Ptr),
    unused: [usize; 10],
}

struct Service {
    tx: SyncSender<Message>,
    next: u32,
    get: unsafe extern "C" fn(Ptr, usize, Str, ...),
    new: unsafe extern "C" fn(Str, ...) -> Ptr,
    respond: unsafe extern "C" fn(Ptr, Ptr),
}

unsafe extern "C" fn call(
    _: Ptr,
    _: Str,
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
        CStr::from_ptr(value)
            .to_string_lossy()
            .chars()
            .take(240)
            .map(|c| if c.is_control() { ' ' } else { c })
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
            let _ = service
                .tx
                .try_send(Message::New(id, text(0), text(3), text(4)));
            (service.new)(c"(u)".as_ptr(), id)
        }
        b"CloseNotification" => {
            let _ = service.tx.try_send(Message::Close(number(0)));
            null_mut()
        }
        b"GetCapabilities" => {
            let values = [c"body".as_ptr(), std::ptr::null()];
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
        let mut service = Service {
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
        }
    }
}
