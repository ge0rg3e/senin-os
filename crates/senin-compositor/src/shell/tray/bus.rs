//! GDBus callbacks and item discovery run on a private GLib context. The
//! compositor only exchanges owned snapshots and clicks with this worker.
mod menu;
use super::{Item, Layout, Request, LIMIT};
use libloading::Library;
use std::{
    ffi::{c_char, c_void, CStr, CString},
    ptr::{null, null_mut},
    sync::mpsc::{Receiver, SyncSender, TrySendError},
    time::{Duration, Instant},
};

type Ptr = *mut c_void;
type Str = *const c_char;
type Signal = unsafe extern "C" fn(Ptr, Str, Str, Str, Str, Ptr, Ptr);
#[repr(C)]
struct Methods {
    call: unsafe extern "C" fn(Ptr, Str, Str, Str, Str, Ptr, Ptr, Ptr),
    get: unsafe extern "C" fn(Ptr, Str, Str, Str, Str, Ptr, Ptr) -> Ptr,
    unused: [usize; 9],
}

macro_rules! bindings {
    ($($name:ident: $ty:ty),+ $(,)?) => {
        struct Gio { $($name: $ty,)+ _library: Library }
        impl Gio {
            unsafe fn load() -> Result<Self, libloading::Error> {
                let lib = Library::new("libgio-2.0.so.0")?;
                Ok(Self { $($name: *lib.get(stringify!($name).as_bytes())?,)+ _library: lib })
            }
        }
    };
}

bindings! {
    g_main_context_new: unsafe extern "C" fn() -> Ptr,
    g_main_context_push_thread_default: unsafe extern "C" fn(Ptr),
    g_main_context_iteration: unsafe extern "C" fn(Ptr,i32) -> i32,
    g_bus_get_sync: unsafe extern "C" fn(i32,Ptr,Ptr) -> Ptr,
    g_dbus_connection_set_exit_on_close: unsafe extern "C" fn(Ptr,i32),
    g_bus_own_name_on_connection: unsafe extern "C" fn(Ptr,Str,u32,Ptr,Ptr,Ptr,Ptr) -> u32,
    g_dbus_node_info_new_for_xml: unsafe extern "C" fn(Str,Ptr)->Ptr,
    g_dbus_node_info_lookup_interface: unsafe extern "C" fn(Ptr,Str)->Ptr,
    g_dbus_connection_register_object: unsafe extern "C" fn(Ptr,Str,Ptr,*const Methods,Ptr,Ptr,Ptr)->u32,
    g_dbus_connection_signal_subscribe: unsafe extern "C" fn(Ptr,Str,Str,Str,Str,Str,u32,Signal,Ptr,Ptr)->u32,
    g_dbus_connection_call_sync: unsafe extern "C" fn(Ptr,Str,Str,Str,Str,Ptr,Str,u32,i32,Ptr,Ptr)->Ptr,
    g_dbus_connection_emit_signal: unsafe extern "C" fn(Ptr,Str,Str,Str,Str,Ptr,Ptr)->i32,
    g_dbus_method_invocation_return_value: unsafe extern "C" fn(Ptr,Ptr),
    g_dbus_method_invocation_return_dbus_error: unsafe extern "C" fn(Ptr,Str,Str),
    g_dbus_is_name: unsafe extern "C" fn(Str)->i32,
    g_variant_is_object_path: unsafe extern "C" fn(Str)->i32,
    g_variant_get_child: unsafe extern "C" fn(Ptr,usize,Str,...),
    g_variant_get: unsafe extern "C" fn(Ptr,Str,...),
    g_variant_new: unsafe extern "C" fn(Str,...)->Ptr,
    g_variant_new_strv: unsafe extern "C" fn(*const Str,isize)->Ptr,
    g_variant_get_child_value: unsafe extern "C" fn(Ptr,usize)->Ptr,
    g_variant_is_of_type: unsafe extern "C" fn(Ptr,Str)->i32,
    g_variant_get_int32: unsafe extern "C" fn(Ptr)->i32,
    g_variant_get_boolean: unsafe extern "C" fn(Ptr)->i32,
    g_variant_lookup_value: unsafe extern "C" fn(Ptr,Str,Str)->Ptr,
    g_variant_get_fixed_array: unsafe extern "C" fn(Ptr,*mut usize,usize)->*const u8,
    g_variant_n_children: unsafe extern "C" fn(Ptr)->usize,
    g_variant_unref: unsafe extern "C" fn(Ptr),
}

const PATH: &CStr = c"/StatusNotifierWatcher";
const DAEMON: &CStr = c"org.freedesktop.DBus";
const MENU: &CStr = c"com.canonical.dbusmenu";
const WATCHERS: [&CStr; 2] = [
    c"org.kde.StatusNotifierWatcher",
    c"org.freedesktop.StatusNotifierWatcher",
];
const ITEMS: [&CStr; 2] = [
    c"org.kde.StatusNotifierItem",
    c"org.freedesktop.StatusNotifierItem",
];
const XML: &str = r#"<node><interface name="WATCHER">
<method name="RegisterStatusNotifierItem"><arg type="s"/></method>
<method name="RegisterStatusNotifierHost"><arg type="s"/></method>
<property name="RegisteredStatusNotifierItems" type="as" access="read"/>
<property name="IsStatusNotifierHostRegistered" type="b" access="read"/>
<property name="ProtocolVersion" type="i" access="read"/>
<signal name="StatusNotifierItemRegistered"><arg type="s"/></signal>
<signal name="StatusNotifierItemUnregistered"><arg type="s"/></signal>
<signal name="StatusNotifierHostRegistered"/>
</interface></node>"#;

struct Entry {
    service: CString,
    owner: CString,
    path: CString,
    interface: &'static CStr,
    key: CString,
    item: Item,
    passive: bool,
    menu: Option<CString>,
    dirty: bool,
    retry: Option<Instant>,
}

struct Watcher {
    api: Gio,
    conn: Ptr,
    entries: Vec<Entry>,
    next: u64,
    changed: bool,
}

// Keep owned GVariant references scoped to the worker. Borrowed strings
// returned by "&s" must be copied before their containing variant is dropped.
struct Value<'a>(&'a Gio, Ptr);
impl Drop for Value<'_> {
    fn drop(&mut self) {
        unsafe { (self.0.g_variant_unref)(self.1) }
    }
}

impl Value<'_> {
    unsafe fn child(&self, index: usize) -> Value<'_> {
        Value(self.0, (self.0.g_variant_get_child_value)(self.1, index))
    }

    unsafe fn lookup(&self, key: &CStr, kind: &CStr) -> Option<Value<'_>> {
        let value = (self.0.g_variant_lookup_value)(self.1, key.as_ptr(), kind.as_ptr());
        if value.is_null() {
            None
        } else {
            Some(Value(self.0, value))
        }
    }

    unsafe fn text(&self, key: &CStr) -> String {
        let Some(value) = self.lookup(key, c"s") else {
            return String::new();
        };
        let mut ptr: Str = null();
        (self.0.g_variant_get)(value.1, c"&s".as_ptr(), &mut ptr);
        CStr::from_ptr(ptr)
            .to_string_lossy()
            .chars()
            .filter(|ch| !ch.is_control())
            .take(96)
            .collect()
    }

    unsafe fn pixels(&self, key: &CStr) -> Option<Vec<u8>> {
        let icons = self.lookup(key, c"a(iiay)")?;
        let mut best = None;
        let mut distance = u32::MAX;
        for i in 0..(self.0.g_variant_n_children)(icons.1).min(16) {
            let entry = icons.child(i);
            let (mut width, mut height, mut bytes) = (0i32, 0i32, null_mut::<c_void>());
            (self.0.g_variant_get)(
                entry.1,
                c"(ii@ay)".as_ptr(),
                &mut width,
                &mut height,
                &mut bytes,
            );
            let data = Value(self.0, bytes);
            let mut len = 0usize;
            let pixels = (self.0.g_variant_get_fixed_array)(data.1, &mut len, 1);
            let diff = width.abs_diff(super::assets::STATUS_SIZE);
            if pixels.is_null() || diff >= distance || len > 512 * 512 * 4 {
                continue;
            }
            if let Some(icon) = super::icon(width, height, std::slice::from_raw_parts(pixels, len))
            {
                best = Some(icon);
                distance = diff;
            }
        }
        best
    }
}

impl Gio {
    unsafe fn request(
        &self,
        conn: Ptr,
        (service, path): (&CStr, &CStr),
        interface: &CStr,
        method: &CStr,
        params: Ptr,
        reply: &CStr,
    ) -> Option<Value<'_>> {
        let value = (self.g_dbus_connection_call_sync)(
            conn,
            service.as_ptr(),
            path.as_ptr(),
            interface.as_ptr(),
            method.as_ptr(),
            params,
            reply.as_ptr(),
            1,
            750,
            null_mut(),
            null_mut(),
        );
        if value.is_null() {
            None
        } else {
            Some(Value(self, value))
        }
    }

    unsafe fn string(&self, params: Ptr, index: usize) -> CString {
        let mut value: Str = null();
        (self.g_variant_get_child)(params, index, c"&s".as_ptr(), &mut value);
        CStr::from_ptr(value).to_owned()
    }

    unsafe fn announce(&self, conn: Ptr, key: &CStr, signal: &CStr) {
        for interface in WATCHERS {
            (self.g_dbus_connection_emit_signal)(
                conn,
                null(),
                PATH.as_ptr(),
                interface.as_ptr(),
                signal.as_ptr(),
                (self.g_variant_new)(c"(s)".as_ptr(), key.as_ptr()),
                null_mut(),
            );
        }
    }
}

impl Watcher {
    unsafe fn register(&mut self, owner: &CStr, arg: &CStr, interface: &CStr) -> bool {
        let api = &self.api;
        if arg.to_bytes().len() > 512 {
            return false;
        }
        let (service, path) = if (api.g_variant_is_object_path)(arg.as_ptr()) != 0 {
            (owner, arg)
        } else {
            if (api.g_dbus_is_name)(arg.as_ptr()) == 0 {
                return false;
            }
            let Some(result) = api.request(
                self.conn,
                (DAEMON, c"/org/freedesktop/DBus"),
                DAEMON,
                c"GetNameOwner",
                (api.g_variant_new)(c"(s)".as_ptr(), arg.as_ptr()),
                c"(s)",
            ) else {
                return false;
            };
            if api.string(result.1, 0).as_c_str() != owner {
                return false;
            }
            (arg, c"/StatusNotifierItem")
        };
        if self
            .entries
            .iter()
            .any(|e| e.owner.as_c_str() == owner && e.path.as_c_str() == path)
        {
            return true;
        }
        if self.entries.len() >= LIMIT {
            return false;
        }
        self.next += 1;
        let key = CString::new([service.to_bytes(), path.to_bytes()].concat()).unwrap();
        api.announce(self.conn, &key, c"StatusNotifierItemRegistered");
        self.entries.push(Entry {
            owner: owner.into(),
            service: service.into(),
            path: path.into(),
            key,
            interface: ITEMS[usize::from(interface == WATCHERS[1])],
            item: Item {
                id: self.next,
                title: String::new(),
                pixels: None,
                attention: false,
                menu_only: false,
                menu_version: None,
            },
            passive: true,
            menu: None,
            dirty: true,
            retry: None,
        });
        true
    }

    unsafe fn refresh(&mut self) {
        let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.dirty || e.retry.is_some_and(|t| Instant::now() >= t))
        else {
            return;
        };
        let first = entry.dirty;
        entry.dirty = false;
        entry.retry = None;
        let api = &self.api;
        let Some(reply) = api.request(
            self.conn,
            (&entry.owner, &entry.path),
            c"org.freedesktop.DBus.Properties",
            c"GetAll",
            (api.g_variant_new)(c"(s)".as_ptr(), entry.interface.as_ptr()),
            c"(a{sv})",
        ) else {
            // Some applications export their object just after registration.
            if first {
                entry.retry = Some(Instant::now() + Duration::from_millis(300));
            }
            return;
        };
        let data = reply.child(0);
        let status = data.text(c"Status");
        entry.passive = status == "Passive";
        entry.item.attention = status == "NeedsAttention";
        entry.item.title = [c"Title", c"Id", c"IconName"]
            .iter()
            .map(|name| data.text(name))
            .find(|name| !name.is_empty())
            .unwrap_or_else(|| "Application".into());
        entry.item.pixels = if entry.item.attention {
            data.pixels(c"AttentionIconPixmap")
        } else {
            None
        }
        .or_else(|| data.pixels(c"IconPixmap"))
        .or_else(|| super::assets::status_icon(&data.text(c"IconName")));
        entry.item.menu_only = data.flag(c"ItemIsMenu", false);
        let menu = data.menu_path();
        if entry.menu != menu {
            entry.menu = menu;
            self.next += 1;
            entry.item.menu_version = entry.menu.as_ref().map(|_| self.next);
        }
        self.changed = true;
    }

    unsafe fn handle(&self, request: Request) {
        let id = match &request {
            Request::Click { id, .. } | Request::Layout { id, .. } | Request::Invoke { id, .. } => {
                *id
            }
        };
        let Some(e) = self.entries.iter().find(|e| e.item.id == id && !e.passive) else {
            return;
        };
        match request {
            Request::Layout {
                parent,
                opening,
                reply,
                ..
            } => {
                if let Some(version) = e.item.menu_version {
                    if let Some(rows) = self.layout(e, parent, opening) {
                        let _ = reply.try_send(Layout { version, rows });
                    }
                }
            }
            Request::Invoke {
                version, action, ..
            } => {
                if e.item.menu_version == Some(version) {
                    self.invoke(e, action);
                }
            }
            Request::Click { menu, x, y, .. } => {
                let method = if menu || e.item.menu_only {
                    c"ContextMenu"
                } else {
                    c"Activate"
                };
                let _ = self.api.request(
                    self.conn,
                    (&e.owner, &e.path),
                    e.interface,
                    method,
                    (self.api.g_variant_new)(c"(ii)".as_ptr(), x, y),
                    c"()",
                );
            }
        }
    }
}

unsafe extern "C" fn call(
    _: Ptr,
    sender: Str,
    _: Str,
    interface: Str,
    method: Str,
    params: Ptr,
    invocation: Ptr,
    data: Ptr,
) {
    let w = &mut *data.cast::<Watcher>();
    let accepted = !sender.is_null()
        && !interface.is_null()
        && (CStr::from_ptr(method) == c"RegisterStatusNotifierHost"
            || w.register(
                CStr::from_ptr(sender),
                &w.api.string(params, 0),
                CStr::from_ptr(interface),
            ));
    if accepted {
        (w.api.g_dbus_method_invocation_return_value)(invocation, null_mut());
    } else {
        (w.api.g_dbus_method_invocation_return_dbus_error)(
            invocation,
            c"org.freedesktop.DBus.Error.InvalidArgs".as_ptr(),
            c"Invalid or unowned status item".as_ptr(),
        );
    }
}

unsafe extern "C" fn property(_: Ptr, _: Str, _: Str, _: Str, name: Str, _: Ptr, data: Ptr) -> Ptr {
    let w = &*data.cast::<Watcher>();
    match CStr::from_ptr(name).to_bytes() {
        b"RegisteredStatusNotifierItems" => {
            let names: Vec<_> = w.entries.iter().map(|e| e.key.as_ptr()).collect();
            (w.api.g_variant_new_strv)(names.as_ptr(), names.len() as isize)
        }
        b"ProtocolVersion" => (w.api.g_variant_new)(c"i".as_ptr(), 0i32),
        _ => (w.api.g_variant_new)(c"b".as_ptr(), 1i32),
    }
}

unsafe extern "C" fn signal(
    _: Ptr,
    sender: Str,
    path: Str,
    interface: Str,
    _: Str,
    params: Ptr,
    data: Ptr,
) {
    let w = &mut *data.cast::<Watcher>();
    if sender.is_null() || interface.is_null() || path.is_null() {
        return;
    }
    if CStr::from_ptr(interface) == DAEMON {
        let name = w.api.string(params, 0);
        let old = w.api.string(params, 1);
        let new = w.api.string(params, 2);
        w.entries.retain(|entry| {
            if (entry.service == name || entry.owner == name)
                && entry.owner == old
                && entry.owner != new
            {
                w.api
                    .announce(w.conn, &entry.key, c"StatusNotifierItemUnregistered");
                w.changed = true;
                false
            } else {
                true
            }
        });
    } else {
        for e in &mut w.entries {
            if e.owner.as_c_str() != CStr::from_ptr(sender) {
                continue;
            }
            if CStr::from_ptr(interface) == MENU {
                if e.menu.as_deref() == Some(CStr::from_ptr(path)) {
                    w.next += 1;
                    e.item.menu_version = Some(w.next);
                    w.changed = true;
                }
            } else if e.path.as_c_str() == CStr::from_ptr(path) {
                e.dirty = true;
            }
        }
    }
}

pub(super) fn watch(
    tx: SyncSender<Vec<Item>>,
    rx: Receiver<Request>,
) -> Result<(), Box<dyn std::error::Error>> {
    // All callback data and the GLib context live for the desktop process.
    // This context is iterated only on this thread. No callback enters it
    // recursively, and no GIO pointer is ever sent to the render thread.
    unsafe {
        let api = Gio::load()?;
        let conn = (api.g_bus_get_sync)(2, null_mut(), null_mut());
        if conn.is_null() {
            return Err("Session bus unavailable".into());
        }
        // A lost session bus must not terminate the display server.
        (api.g_dbus_connection_set_exit_on_close)(conn, 0);
        let context = (api.g_main_context_new)();
        (api.g_main_context_push_thread_default)(context);
        let methods = Methods {
            call,
            get: property,
            unused: [0; 9],
        };
        let mut watcher = Watcher {
            api,
            conn,
            entries: Vec::new(),
            next: 0,
            changed: false,
        };
        let ptr = (&raw mut watcher).cast();
        for name in WATCHERS {
            let xml = CString::new(XML.replace("WATCHER", &name.to_string_lossy()))?;
            let node = (watcher.api.g_dbus_node_info_new_for_xml)(xml.as_ptr(), null_mut());
            if node.is_null() {
                continue;
            }
            let iface = (watcher.api.g_dbus_node_info_lookup_interface)(node, name.as_ptr());
            if !iface.is_null()
                && (watcher.api.g_dbus_connection_register_object)(
                    conn,
                    PATH.as_ptr(),
                    iface,
                    &methods,
                    ptr,
                    null_mut(),
                    null_mut(),
                ) != 0
            {
                (watcher.api.g_bus_own_name_on_connection)(
                    conn,
                    name.as_ptr(),
                    4,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                );
            }
        }
        for (sender, interface, member) in [
            (DAEMON.as_ptr(), DAEMON, c"NameOwnerChanged".as_ptr()),
            (null(), ITEMS[0], null()),
            (null(), ITEMS[1], null()),
            (null(), MENU, c"LayoutUpdated".as_ptr()),
            (null(), MENU, c"ItemsPropertiesUpdated".as_ptr()),
            (
                null(),
                c"org.freedesktop.DBus.Properties",
                c"PropertiesChanged".as_ptr(),
            ),
        ] {
            (watcher.api.g_dbus_connection_signal_subscribe)(
                conn,
                sender,
                interface.as_ptr(),
                member,
                null(),
                null(),
                0,
                signal,
                ptr,
                null_mut(),
            );
        }
        loop {
            for _ in 0..32 {
                if (watcher.api.g_main_context_iteration)(context, 0) == 0 {
                    break;
                }
            }
            if let Ok(request) = rx.try_recv() {
                watcher.handle(request);
            }
            watcher.refresh();
            if watcher.changed {
                let visible = watcher
                    .entries
                    .iter()
                    .filter(|e| !e.passive)
                    .map(|e| e.item.clone())
                    .collect();
                watcher.changed = matches!(tx.try_send(visible), Err(TrySendError::Full(_)));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
