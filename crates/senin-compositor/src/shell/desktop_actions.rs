use std::{
    ffi::{c_char, c_void, CStr, CString, OsStr},
    os::unix::ffi::OsStrExt,
    sync::OnceLock,
};

use libloading::Library;

use super::App;

pub(super) struct DesktopAction {
    pub id: CString,
    pub name: String,
}

struct Gio {
    new_info: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    list: unsafe extern "C" fn(*mut c_void) -> *const *const c_char,
    name: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_char,
    activate: unsafe extern "C" fn(*mut c_void, *const c_char, *mut c_void),
    new_context: unsafe extern "C" fn() -> *mut c_void,
    set_var: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char),
    unset_var: unsafe extern "C" fn(*mut c_void, *const c_char),
    unref: unsafe extern "C" fn(*mut c_void),
    free: unsafe extern "C" fn(*mut c_void),
    _library: Library,
}

impl Gio {
    fn get() -> Option<&'static Self> {
        static GIO: OnceLock<Option<Gio>> = OnceLock::new();
        GIO.get_or_init(|| {
            // These are the GLib/GIO 2 public ABI symbols. Keep the handle alive with the pointers.
            unsafe {
                let library = Library::new("libgio-2.0.so.0").ok()?;
                Some(Self {
                    new_info: *library.get(b"g_desktop_app_info_new").ok()?,
                    list: *library.get(b"g_desktop_app_info_list_actions").ok()?,
                    name: *library.get(b"g_desktop_app_info_get_action_name").ok()?,
                    activate: *library.get(b"g_desktop_app_info_launch_action").ok()?,
                    new_context: *library.get(b"g_app_launch_context_new").ok()?,
                    set_var: *library.get(b"g_app_launch_context_setenv").ok()?,
                    unset_var: *library.get(b"g_app_launch_context_unsetenv").ok()?,
                    unref: *library.get(b"g_object_unref").ok()?,
                    free: *library.get(b"g_free").ok()?,
                    _library: library,
                })
            }
        })
        .as_ref()
    }

    fn info(&self, app: App) -> Option<AppInfo<'_>> {
        let value = unsafe { (self.new_info)(app.desktop_id().as_ptr()) };
        (!value.is_null()).then(|| AppInfo { value, gio: self })
    }
}

struct AppInfo<'a> {
    value: *mut c_void,
    gio: &'a Gio,
}

impl AppInfo<'_> {
    fn ids(&self) -> impl Iterator<Item = &CStr> {
        // GIO lends a terminated array of C strings for the lifetime of this app info.
        let mut next = unsafe { (self.gio.list)(self.value) };
        std::iter::from_fn(move || unsafe {
            let id = *next;
            if id.is_null() {
                return None;
            }
            next = next.add(1);
            Some(CStr::from_ptr(id))
        })
    }
}

impl Drop for AppInfo<'_> {
    fn drop(&mut self) {
        unsafe { (self.gio.unref)(self.value) };
    }
}

pub(super) fn actions(app: App) -> Vec<DesktopAction> {
    let Some(info) = Gio::get().and_then(|gio| gio.info(app)) else {
        return Vec::new();
    };
    info.ids()
        .filter_map(|id| {
            let name = unsafe { (info.gio.name)(info.value, id.as_ptr()) };
            if name.is_null() {
                return None;
            }
            let label = unsafe { CStr::from_ptr(name) }
                .to_string_lossy()
                .trim()
                .to_owned();
            unsafe { (info.gio.free)(name.cast()) };
            (!label.is_empty()).then(|| DesktopAction {
                id: id.to_owned(),
                name: label,
            })
        })
        .collect()
}

pub(crate) fn launch(app: App, id: &CStr, socket: &OsStr) {
    let Some(info) = Gio::get().and_then(|gio| gio.info(app)) else {
        return;
    };
    if !info.ids().any(|entry| entry == id) {
        return;
    }
    let Ok(socket) = CString::new(socket.as_bytes()) else {
        return;
    };
    let gio = info.gio;
    // Apply the same display isolation as the normal launcher to this launch only.
    unsafe {
        let context = (gio.new_context)();
        for variable in [c"WAYLAND_DISPLAY", c"WAYLAND_SOCKET"] {
            (gio.unset_var)(context, variable.as_ptr());
        }
        if app == App::BraveOrigin {
            (gio.unset_var)(context, c"SENIN_DISPLAY".as_ptr());
        } else {
            (gio.unset_var)(context, c"DISPLAY".as_ptr());
            (gio.set_var)(context, c"SENIN_DISPLAY".as_ptr(), socket.as_ptr());
        }
        (gio.activate)(info.value, id.as_ptr(), context);
        (gio.unref)(context);
    }
}
