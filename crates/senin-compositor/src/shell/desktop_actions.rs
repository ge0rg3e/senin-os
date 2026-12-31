use std::{
    ffi::{c_char, c_void, CStr, CString, OsStr},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
    sync::OnceLock,
};

use libloading::Library;

use super::{assets, App};

#[repr(C)]
struct GList {
    data: *mut c_void,
    next: *mut GList,
    prev: *mut GList,
}

pub(super) struct Installed {
    pub removable: bool,
    pub id: String,
    pub native: bool,
    pub class: Option<String>,
    pub aliases: Vec<String>,
    pub path: PathBuf,
    pub name: String,
    pub search: String,
    pub icon: Option<Vec<u8>>,
}

pub(super) struct DesktopAction {
    pub id: CString,
    pub name: String,
}

type LaunchManager = unsafe extern "C" fn(
    *mut c_void,
    *mut GList,
    *mut c_void,
    i32,
    Option<unsafe extern "C" fn(*mut c_void)>,
    *mut c_void,
    unsafe extern "C" fn(*mut c_void, libc::pid_t, *mut c_void),
    *mut c_void,
    *mut *mut c_void,
) -> i32;

struct Gio {
    launch_manager: LaunchManager,
    all: unsafe extern "C" fn() -> *mut GList,
    free_list: unsafe extern "C" fn(*mut GList),
    visible: unsafe extern "C" fn(*mut c_void) -> i32,
    id: unsafe extern "C" fn(*mut c_void) -> *const c_char,
    display_name: unsafe extern "C" fn(*mut c_void) -> *const c_char,
    boolean: unsafe extern "C" fn(*mut c_void, *const c_char) -> i32,
    startup_class: unsafe extern "C" fn(*mut c_void) -> *const c_char,
    filename: unsafe extern "C" fn(*mut c_void) -> *const c_char,
    new_info: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    new_info_from_filename: unsafe extern "C" fn(*const c_char) -> *mut c_void,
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
                    launch_manager: *library
                        .get(b"g_desktop_app_info_launch_uris_as_manager")
                        .ok()?,
                    all: *library.get(b"g_app_info_get_all").ok()?,
                    free_list: *library.get(b"g_list_free").ok()?,
                    visible: *library.get(b"g_app_info_should_show").ok()?,
                    id: *library.get(b"g_app_info_get_id").ok()?,
                    display_name: *library.get(b"g_app_info_get_display_name").ok()?,
                    boolean: *library.get(b"g_desktop_app_info_get_boolean").ok()?,
                    startup_class: *library
                        .get(b"g_desktop_app_info_get_startup_wm_class")
                        .ok()?,
                    filename: *library.get(b"g_desktop_app_info_get_filename").ok()?,
                    new_info: *library.get(b"g_desktop_app_info_new").ok()?,
                    new_info_from_filename: *library
                        .get(b"g_desktop_app_info_new_from_filename")
                        .ok()?,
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

    fn info_from_filename(&self, path: &std::path::Path) -> Option<AppInfo<'_>> {
        let path = CString::new(path.as_os_str().as_bytes()).ok()?;
        let value = unsafe { (self.new_info_from_filename)(path.as_ptr()) };
        (!value.is_null()).then(|| AppInfo { value, gio: self })
    }
}

struct AppInfo<'a> {
    value: *mut c_void,
    gio: &'a Gio,
}

impl AppInfo<'_> {
    fn installed(&self, external: bool) -> Option<Installed> {
        // GIO owns these strings until the AppInfo reference is released.
        unsafe {
            if (self.gio.visible)(self.value) == 0 {
                return None;
            }
            let native = (self.gio.boolean)(self.value, c"X-Senin-Native".as_ptr()) != 0;
            if !native && !external {
                return None;
            }
            let id = (self.gio.id)(self.value);
            let name = (self.gio.display_name)(self.value);
            let filename = (self.gio.filename)(self.value);
            if id.is_null() || name.is_null() || filename.is_null() {
                return None;
            }
            let id = CStr::from_ptr(id);
            if App::ALL.iter().any(|app| app.desktop_id() == id) {
                return None;
            }
            let path = PathBuf::from(OsStr::from_bytes(CStr::from_ptr(filename).to_bytes()));
            let id = id.to_str().ok()?.strip_suffix(".desktop")?;
            let name = CStr::from_ptr(name).to_string_lossy().into_owned();
            let class = (self.gio.startup_class)(self.value);
            let desktop = std::fs::read_to_string(&path).unwrap_or_default();
            Some(Installed {
                aliases: super::app_icons::aliases(&desktop, id),
                removable: false,
                id: id.to_owned(),
                native,
                class: (!class.is_null())
                    .then(|| CStr::from_ptr(class).to_string_lossy().into_owned()),
                path,
                search: format!("{name} {id}").to_lowercase(),
                name,
                icon: assets::launcher_icon(&desktop, id),
            })
        }
    }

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

pub(super) fn installed() -> Vec<Installed> {
    let mut apps = Vec::new();
    let external =
        super::WAYLAND_SESSION.get().is_some() || std::env::var_os("SENIN_X11_APPS").is_some();
    let Some(gio) = Gio::get() else {
        return apps;
    };
    // g_app_info_get_all transfers the list and one reference per item.
    unsafe {
        let list = (gio.all)();
        let mut node = list;
        while !node.is_null() {
            let info = AppInfo {
                value: (*node).data,
                gio,
            };
            if let Some(app) = info.installed(external) {
                apps.push(app);
            }
            node = (*node).next;
        }
        (gio.free_list)(list);
    }
    // Resolve package ownership on the existing launcher scan worker.
    let index = senin_software::removal::Installations::scan();
    for app in &mut apps {
        app.removable = index.resolve(&app.path).is_some();
    }
    apps.sort_by(|a, b| a.search.cmp(&b.search));
    apps
}

pub(super) fn actions(app: App) -> Vec<DesktopAction> {
    let Some(info) = Gio::get().and_then(|gio| gio.info(app)) else {
        return Vec::new();
    };
    action_list(&info)
}

pub(super) fn actions_for_path(path: &std::path::Path) -> Vec<DesktopAction> {
    let Some(info) = Gio::get().and_then(|gio| gio.info_from_filename(path)) else {
        return Vec::new();
    };
    action_list(&info)
}

fn action_list(info: &AppInfo<'_>) -> Vec<DesktopAction> {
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
    if app == App::Browser && super::WAYLAND_DISPLAY.get().is_some() {
        if info.ids().any(|entry| entry == id) {
            match id.to_bytes() {
                b"new-window" => app.launch_with(socket, ["--new-window"]),
                b"new-private-window" => app.launch_with(
                    socket,
                    [if super::BROWSER.executable == "/usr/bin/firefox-esr" {
                        "--private-window"
                    } else {
                        "--incognito"
                    }],
                ),
                _ => {}
            }
        }
        return;
    }
    launch_info(info, id, socket, app == App::Browser);
}

pub(crate) fn launch_external(path: &std::path::Path, id: &CStr) {
    let Some(info) = Gio::get().and_then(|gio| gio.info_from_filename(path)) else {
        return;
    };
    launch_info(info, id, OsStr::new(""), false);
}

fn launch_info(info: AppInfo<'_>, id: &CStr, socket: &OsStr, browser: bool) {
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
        if browser {
            (gio.unset_var)(context, c"SENIN_DISPLAY".as_ptr());
        } else {
            (gio.unset_var)(context, c"DISPLAY".as_ptr());
            if !socket.as_bytes().is_empty() {
                (gio.set_var)(context, c"SENIN_DISPLAY".as_ptr(), socket.as_ptr());
            } else {
                (gio.unset_var)(context, c"SENIN_DISPLAY".as_ptr());
            }
        }
        if let Some(display) = super::WAYLAND_DISPLAY.get() {
            let display = CString::new(display.as_str()).unwrap();
            (gio.set_var)(context, c"WAYLAND_DISPLAY".as_ptr(), display.as_ptr());
            (gio.set_var)(context, c"XDG_SESSION_TYPE".as_ptr(), c"wayland".as_ptr());
            for name in senin_display::launch::WAYLAND_UNSET {
                let name = CString::new(*name).unwrap();
                (gio.unset_var)(context, name.as_ptr());
            }
        }
        (gio.activate)(info.value, id.as_ptr(), context);
        (gio.unref)(context);
    }
}

// GIO expands desktop entry fields and handles D-Bus activation. Asking it
// for the actual child PID avoids reporting "gio launch" as the application.
fn launch_children(
    path: &std::path::Path,
    socket: Option<&std::path::Path>,
) -> std::io::Result<(String, Vec<libc::pid_t>)> {
    use std::{io, ptr};
    let gio = Gio::get().ok_or_else(|| io::Error::other("GIO unavailable"))?;
    let info = gio
        .info_from_filename(path)
        .ok_or_else(|| io::Error::other("Invalid desktop entry or missing program"))?;
    let mut children = Vec::new();
    unsafe extern "C" fn started(_: *mut c_void, pid: libc::pid_t, data: *mut c_void) {
        if pid > 0 {
            // GIO calls this synchronously during launch, once per child.
            unsafe {
                (*data.cast::<Vec<libc::pid_t>>()).push(pid);
            }
        }
    }
    let mut env = std::process::Command::new("gio");
    if let Some(socket) = socket {
        crate::native_client(&mut env, socket.as_os_str());
    } else {
        env.env_remove(senin_display::DISPLAY_ENV);
        if let Some(display) = super::WAYLAND_DISPLAY.get() {
            crate::wayland_client_env(&mut env, display);
        }
    }
    // The info owns its name. The launch context copies each environment
    // string, and the callback data remains live through the synchronous call.
    unsafe {
        let name = (gio.display_name)(info.value);
        let name = if name.is_null() {
            "Application".into()
        } else {
            CStr::from_ptr(name).to_string_lossy().into_owned()
        };
        let context = (gio.new_context)();
        for (key, value) in env.get_envs() {
            let key = CString::new(key.as_bytes()).unwrap();
            if let Some(value) = value {
                let value = CString::new(value.as_bytes()).unwrap();
                (gio.set_var)(context, key.as_ptr(), value.as_ptr());
            } else {
                (gio.unset_var)(context, key.as_ptr());
            }
        }
        const DO_NOT_REAP_CHILD: i32 = 1 << 1;
        const SEARCH_PATH: i32 = 1 << 2;
        let ok = (gio.launch_manager)(
            info.value,
            ptr::null_mut(),
            context,
            DO_NOT_REAP_CHILD | SEARCH_PATH,
            None,
            ptr::null_mut(),
            started,
            ptr::from_mut(&mut children).cast(),
            ptr::null_mut(),
        );
        (gio.unref)(context);
        if ok == 0 && children.is_empty() {
            return Err(io::Error::other("Desktop launcher failed"));
        }
        Ok((name, children))
    }
}

fn wait_child(pid: libc::pid_t) -> std::io::Result<std::process::ExitStatus> {
    use std::os::unix::process::ExitStatusExt;
    let mut status = 0;
    loop {
        // Only wait on the exact child returned by GIO, on a worker thread.
        if unsafe { libc::waitpid(pid, &mut status, 0) } == pid {
            return Ok(std::process::ExitStatus::from_raw(status));
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

pub(crate) fn launch_entry(path: &std::path::Path, socket: Option<&std::path::Path>) {
    use super::notifications::failure;
    match launch_children(path, socket) {
        Ok((name, children)) => {
            for pid in children {
                match wait_child(pid) {
                    Ok(status) => failure::exited(&name, pid as u32, status),
                    Err(error) => {
                        tracing::warn!(%error,pid,"could not read application exit status")
                    }
                }
            }
        }
        Err(error) => {
            let name = path
                .file_stem()
                .and_then(OsStr::to_str)
                .unwrap_or("Application");
            failure::launch_failed(name, &error);
            tracing::warn!(%error, name, "could not launch application");
        }
    }
}

#[test]
fn desktop_entry_reports_real_child_exit_status() {
    use std::os::unix::process::ExitStatusExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.desktop");
    for (command, expected) in [
        ("/bin/true", 0),
        ("/bin/false", 1),
        (
            "/bin/sh -c \"ulimit -c 0 && kill -ABRT \\\\$\\\\$\"",
            -libc::SIGABRT,
        ),
    ] {
        std::fs::write(
            &path,
            format!("[Desktop Entry]\nType=Application\nName=Probe\nExec={command}\n"),
        )
        .unwrap();
        let (name, children) = launch_children(&path, None).unwrap();
        assert_eq!(name, "Probe");
        assert_eq!(children.len(), 1);
        let status = wait_child(children[0]).unwrap();
        assert_eq!(
            status.code().unwrap_or_else(|| -status.signal().unwrap()),
            expected
        );
    }
}

#[test]
fn native_launcher_passes_the_selected_display_to_an_independent_app() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("test.sock");
    let program = dir.path().join("sdk-example");
    let path = dir.path().join("org.example.Test.desktop");
    std::fs::write(&program, "#!/bin/sh\ntest \"$SENIN_DISPLAY\" = \"$1\"\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(&path,format!(
        "[Desktop Entry]\nType=Application\nName=Test\nExec=\"{}\" \"{}\"\nX-Senin-Native=true\nStartupWMClass=sdk-example\n",
        program.display(),socket.display()
    )).unwrap();
    let info = Gio::get().unwrap().info_from_filename(&path).unwrap();
    let entry = info.installed(false).unwrap();
    assert!(entry.native);
    assert_eq!(entry.class.as_deref(), Some("sdk-example"));
    let (_, children) = launch_children(&path, Some(&socket)).unwrap();
    assert_eq!(children.len(), 1);
    assert!(wait_child(children[0]).unwrap().success());
}
