//! GDBus callbacks and item discovery run on a private GLib context. The
//! compositor only exchanges owned snapshots and clicks with this worker.
mod menu;
use super::{Item, Layout, Request, LIMIT};
use crate::gio::{Gio, Methods, Ptr, Str, Value};
use menu::MenuValue;
use std::{
    ffi::{c_void, CStr, CString},
    ptr::{null, null_mut},
    sync::mpsc::{Receiver, SyncSender, TrySendError},
    time::{Duration, Instant},
};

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

trait IconValue {
    unsafe fn pixels(&self, key: &CStr, size: i32) -> Option<Vec<u8>>;
}
impl IconValue for Value<'_> {
    unsafe fn pixels(&self, key: &CStr, size: i32) -> Option<Vec<u8>> {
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
            let diff = width.abs_diff(size);
            if pixels.is_null() || diff >= distance || len > 512 * 512 * 4 {
                continue;
            }
            if let Some(icon) = super::assets::argb_icon(
                width,
                height,
                std::slice::from_raw_parts(pixels, len),
                size,
            ) {
                best = Some(icon);
                distance = diff;
            }
        }
        best
    }
}

trait Announce {
    unsafe fn announce(&self, conn: Ptr, key: &CStr, signal: &CStr);
}
impl Announce for Gio {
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
        let owner_pid = api
            .request(
                self.conn,
                (DAEMON, c"/org/freedesktop/DBus"),
                DAEMON,
                c"GetConnectionUnixProcessID",
                (api.g_variant_new)(c"(s)".as_ptr(), owner.as_ptr()),
                c"(u)",
            )
            .map(|reply| {
                let mut pid = 0u32;
                (api.g_variant_get)(reply.1, c"(u)".as_ptr(), &mut pid);
                pid
            })
            .filter(|pid| *pid != 0);
        self.entries.push(Entry {
            owner: owner.into(),
            service: service.into(),
            path: path.into(),
            key,
            interface: ITEMS[usize::from(interface == WATCHERS[1])],
            item: Item {
                id: self.next,
                app_id: String::new(),
                owner_pid,
                title: String::new(),
                label: String::new(),
                artwork: None,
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
        entry.item.app_id = data.text(c"Id");
        entry.item.title = [c"Title", c"Id", c"IconName"]
            .iter()
            .map(|name| data.text(name))
            .find(|name| !name.is_empty())
            .unwrap_or_else(|| "Application".into());
        entry.item.pixels = if entry.item.attention {
            data.pixels(c"AttentionIconPixmap", super::assets::STATUS_SIZE)
        } else {
            None
        }
        .or_else(|| data.pixels(c"IconPixmap", super::assets::STATUS_SIZE))
        .or_else(|| {
            super::assets::status_icon(&data.text(c"IconName"), &data.text(c"IconThemePath"))
        });
        entry.item.menu_only = data.flag(c"ItemIsMenu", false);
        entry.item.label = data.limited_text(c"XAyatanaLabel", 7).trim().to_owned();
        entry.item.artwork = if entry.item.menu_only && !entry.item.label.is_empty() {
            data.pixels(c"IconPixmap", 64)
        } else {
            None
        };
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
                let method = if !menu && e.item.app_id.starts_with("senin-panel:") {
                    c"SecondaryActivate"
                } else if menu || e.item.menu_only {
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
