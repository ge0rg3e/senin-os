//! XDG FileChooser and ScreenCast backends. The portal broker owns sandbox permissions and
//! delivers responses. All GIO objects stay on this worker's GLib context.
mod cast;
// Only the direct DRM backend consumes frames.
#[cfg_attr(not(any(feature = "drm-backend", test)), allow(dead_code))]
pub(crate) mod stream;
use crate::gio::{Gio, Methods, Ptr, Str, Value};
use std::{
    ffi::{CStr, CString, OsStr, OsString},
    io::Read,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr::{null, null_mut},
    sync::mpsc::SyncSender,
    thread,
    time::{Duration, Instant},
};

use std::sync::atomic::{AtomicU32, Ordering};
static PICKER_PID: AtomicU32 = AtomicU32::new(0);
pub fn is_picker(pid: u32) -> bool {
    pid != 0 && PICKER_PID.load(Ordering::Acquire) == pid
}

const FILES: &CStr = c"org.freedesktop.FileManager1";
const FILES_PATH: &CStr = c"/org/freedesktop/FileManager1";
const BROKER: &CStr = c"org.freedesktop.portal.Desktop";
const NAME: &CStr = c"org.freedesktop.impl.portal.desktop.senin";
const INTERFACE: &CStr = c"org.freedesktop.impl.portal.FileChooser";
const REQUEST: &CStr = c"org.freedesktop.impl.portal.Request";
const PATH: &CStr = c"/org/freedesktop/portal/desktop";

struct Pending {
    sender: CString,
    handle: CString,
    id: u32,
    invocation: Ptr,
    child: Child,
    output: thread::JoinHandle<std::io::Result<Vec<u8>>>,
    names: Vec<OsString>,
}

pub(crate) struct Launch {
    pub at: Instant,
    pub desktop_file: PathBuf,
}

struct Backend {
    cast: Option<cast::Cast>,
    launches: Option<SyncSender<Launch>>,
    api: Gio,
    conn: Ptr,
    socket: PathBuf,
    request: Ptr,
    pending: Option<Pending>,
}

pub fn start(
    socket: PathBuf,
    launches: Option<SyncSender<Launch>>,
    output: Option<stream::Output>,
) {
    thread::spawn(move || {
        if let Err(error) = unsafe { run(socket, launches, output) } {
            tracing::warn!(%error,"File chooser portal unavailable");
        }
    });
}

fn uri(path: &Path) -> CString {
    use std::fmt::Write;
    let mut url = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            url.push(byte as char);
        } else {
            let _ = write!(url, "%{byte:02X}");
        }
    }
    CString::new(url).unwrap()
}

// The MIME launcher runs in the caller's environment, without SENIN_DISPLAY.
// Ask the desktop session to launch its own Files or Package Installer.
pub fn open_path(path: &Path, package: bool) -> Result<(), crate::Error> {
    let url = uri(&std::path::absolute(path)?);
    unsafe {
        let a = Gio::load()?;
        let conn = (a.g_bus_get_sync)(2, null_mut(), null_mut());
        if conn.is_null() {
            return Err("no session bus".into());
        }
        let urls = (a.g_variant_new_strv)(&url.as_ptr(), 1);
        let params = (a.g_variant_new)(c"(@ass)".as_ptr(), urls, c"".as_ptr());
        let ok = a
            .request(
                conn,
                (FILES, FILES_PATH),
                FILES,
                if package { c"OpenDeb" } else { c"ShowFolders" },
                params,
                c"()",
            )
            .is_some();
        (a.g_object_unref)(conn);
        if !ok {
            return Err("could not open path in Senin".into());
        }
    }
    Ok(())
}

fn local_path(a: &Gio, url: &CStr) -> Option<PathBuf> {
    unsafe {
        let mut host = null();
        let path = (a.g_filename_from_uri)(url.as_ptr(), &mut host, null_mut());
        let local = host.is_null()
            || CStr::from_ptr(host)
                .to_bytes()
                .eq_ignore_ascii_case(b"localhost");
        let result = (local && !path.is_null())
            .then(|| PathBuf::from(OsStr::from_bytes(CStr::from_ptr(path.cast()).to_bytes())));
        (a.g_free)(host.cast_mut().cast());
        (a.g_free)(path);
        result.filter(|p| p.is_absolute())
    }
}

unsafe fn show_files(b: &Backend, method: &CStr, params: Ptr) -> Option<()> {
    let a = &b.api;
    let urls = Value(a, (a.g_variant_get_child_value)(params, 0));
    let count = (a.g_variant_n_children)(urls.1);
    if !(1..=256).contains(&count) {
        return None;
    }
    if method == c"OpenDeb" {
        let path = local_path(a, &a.string(urls.1, 0))?;
        let ext = path.extension()?;
        if count != 1 || !(ext.eq_ignore_ascii_case("deb") || ext.eq_ignore_ascii_case("senin")) {
            return None;
        }
        crate::shell::App::Software.launch_with(
            b.socket.as_os_str(),
            [OsStr::new("--deb"), path.as_os_str()],
        );
        return Some(());
    }
    let mut folders = std::collections::BTreeMap::<PathBuf, Vec<PathBuf>>::new();
    for i in 0..count {
        let path = local_path(a, &a.string(urls.1, i))?;
        if method == c"ShowItems" && path.parent().is_some() {
            folders
                .entry(path.parent()?.to_owned())
                .or_default()
                .push(path);
        } else {
            folders.entry(path).or_default();
        }
    }
    if folders.len() > 16 {
        return None;
    }
    let files = std::env::current_exe().ok()?.with_file_name("senin-files");
    for (folder, items) in folders {
        let mut command = Command::new(&files);
        crate::native_client(&mut command, b.socket.as_os_str());
        let mut child = command
            .arg("--show-folder")
            .arg(folder)
            .args(items)
            .spawn()
            .ok()?;
        thread::spawn(move || {
            let _ = child.wait();
        });
    }
    Some(())
}

fn basename(name: &OsStr) -> bool {
    Path::new(name).file_name() == Some(name)
}

fn results(bytes: &[u8], names: &[OsString]) -> Vec<CString> {
    let paths = bytes
        .split(|&v| v == 0)
        .filter(|p| !p.is_empty())
        .map(|p| Path::new(OsStr::from_bytes(p)))
        .filter(|p| p.is_absolute());
    if names.is_empty() {
        return paths.map(uri).collect();
    }
    let Some(dir) = paths.into_iter().next() else {
        return vec![];
    };
    let mut files = Vec::new();
    for name in names {
        let mut path = dir.join(name);
        let mut n = 1;
        while path.symlink_metadata().is_ok() || files.contains(&path) {
            if n > 1000 {
                return vec![];
            }
            let mut next = OsString::from(format!("{n}-"));
            next.push(name);
            path = dir.join(next);
            n += 1;
        }
        files.push(path);
    }
    files.iter().map(|p| uri(p)).collect()
}

unsafe fn bytes(value: &Value<'_>) -> Option<OsString> {
    let mut len = 0;
    let data = (value.0.g_variant_get_fixed_array)(value.1, &mut len, 1);
    if data.is_null() || !(2..=4097).contains(&len) {
        return None;
    }
    let bytes = std::slice::from_raw_parts(data, len);
    Some(OsString::from_vec(
        CStr::from_bytes_with_nul(bytes).ok()?.to_bytes().to_vec(),
    ))
}

impl Backend {
    unsafe fn reply(&self, invocation: Ptr, code: u32, uris: &[CString]) {
        let a = &self.api;
        let dict = (a.g_variant_dict_new)(null_mut());
        if !uris.is_empty() {
            let ptrs: Vec<_> = uris.iter().map(|s| s.as_ptr()).collect();
            let strings = (a.g_variant_new_strv)(ptrs.as_ptr(), ptrs.len() as isize);
            (a.g_variant_dict_insert_value)(dict, c"uris".as_ptr(), strings);
        }
        let value = (a.g_variant_new)(c"(u@a{sv})".as_ptr(), code, (a.g_variant_dict_end)(dict));
        (a.g_variant_dict_unref)(dict);
        (a.g_dbus_method_invocation_return_value)(invocation, value);
    }

    unsafe fn is_broker(&self, sender: &CStr) -> bool {
        let a = &self.api;
        let dbus = c"org.freedesktop.DBus";
        let owner = a.request(
            self.conn,
            (dbus, c"/org/freedesktop/DBus"),
            dbus,
            c"GetNameOwner",
            (a.g_variant_new)(c"(s)".as_ptr(), BROKER.as_ptr()),
            c"(s)",
        );
        owner.is_some_and(|o| a.string(o.1, 0).as_c_str() == sender)
    }

    unsafe fn launch(
        &self,
        sender: &CStr,
        method: &CStr,
        params: Ptr,
        invocation: Ptr,
        data: Ptr,
    ) -> Option<Pending> {
        let a = &self.api;
        if !self.is_broker(sender) || self.pending.is_some() {
            return None;
        }
        let mut handle: Str = null();
        (a.g_variant_get_child)(params, 0, c"&o".as_ptr(), &mut handle);
        let handle = CStr::from_ptr(handle).to_owned();
        let options = Value(a, (a.g_variant_get_child_value)(params, 4));
        let flag = |key: &CStr| {
            options
                .lookup(key, c"b")
                .is_some_and(|v| (a.g_variant_get_boolean)(v.1) != 0)
        };
        let path = |key: &CStr| {
            options
                .lookup(key, c"ay")
                .and_then(|v| bytes(&v))
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        let current = path(c"current_file");
        let folder = path(c"current_folder")
            .or_else(|| current.as_ref()?.parent().map(Path::to_path_buf))
            .filter(|p| p.is_dir())
            .or_else(|| {
                std::env::home_dir()
                    .map(|h| h.join("Downloads"))
                    .filter(|p| p.is_dir())
            })
            .or_else(std::env::home_dir)?;
        let mut command = Command::new(std::env::current_exe().ok()?.with_file_name("senin-files"));
        crate::native_client(&mut command, self.socket.as_os_str());
        let mut names = vec![];
        match method.to_bytes() {
            b"OpenFile" => {
                let mode = match (flag(c"directory"), flag(c"multiple")) {
                    (true, true) => "--pick-folders",
                    (true, false) => "--pick-folder",
                    (false, true) => "--pick-files",
                    (false, false) => "--pick-file",
                };
                command.arg(mode);
                let mut patterns = Vec::new();
                if let Some(filters) = options.lookup(c"filters", c"a(sa(us))") {
                    for i in 0..(a.g_variant_n_children)(filters.1).min(24) {
                        let filter = filters.child(i);
                        let entries = filter.child(1);
                        for j in 0..(a.g_variant_n_children)(entries.1).min(64) {
                            let entry = entries.child(j);
                            let s = a.string(entry.1, 1);
                            if s.as_bytes().len() < 128 && patterns.len() < 128 {
                                patterns.push(s.to_string_lossy().into_owned());
                            }
                        }
                    }
                }
                command.env("SENIN_PICK_FILTERS", patterns.join("\n"));
            }
            b"SaveFile" => {
                let mut name = OsString::from(options.limited_text(c"current_name", 255));
                if !basename(&name) {
                    name = current
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .unwrap_or_default()
                        .into();
                }
                command.arg("--save-file").arg(name);
            }
            b"SaveFiles" => {
                let files = options.lookup(c"files", c"aay")?;
                let count = (a.g_variant_n_children)(files.1);
                if !(1..=128).contains(&count) {
                    return None;
                }
                for i in 0..count {
                    let name = bytes(&files.child(i))?;
                    if !basename(&name) {
                        return None;
                    }
                    names.push(name);
                }
                command.arg("--save-folder").arg(count.to_string());
            }
            _ => return None,
        }
        let id = (a.g_dbus_connection_register_object)(
            self.conn,
            handle.as_ptr(),
            self.request,
            &METHODS,
            data,
            null_mut(),
            null_mut(),
        );
        if id == 0 {
            return None;
        }
        let Ok(mut child) = command.arg(folder).stdout(Stdio::piped()).spawn() else {
            (a.g_dbus_connection_unregister_object)(self.conn, id);
            return None;
        };
        PICKER_PID.store(child.id(), Ordering::Release);
        let stdout = child.stdout.take()?;
        let output = thread::spawn(move || {
            let mut bytes = vec![];
            stdout.take(2 * 1024 * 1024).read_to_end(&mut bytes)?;
            Ok(bytes)
        });
        Some(Pending {
            sender: sender.to_owned(),
            handle,
            id,
            invocation,
            child,
            output,
            names,
        })
    }

    unsafe fn finish(&mut self, cancel: bool) {
        let Some(p) = &mut self.pending else {
            return;
        };
        if cancel {
            let _ = p.child.kill();
        }
        if matches!(p.child.try_wait(), Ok(None)) {
            return;
        }
        PICKER_PID.store(0, Ordering::Release);
        let mut p = self.pending.take().unwrap();
        let success = p.child.wait().is_ok_and(|s| s.success());
        let bytes = p
            .output
            .join()
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let uris = if !cancel && success && bytes.len() < 2 * 1024 * 1024 {
            results(&bytes, &p.names)
        } else {
            vec![]
        };
        (self.api.g_dbus_connection_unregister_object)(self.conn, p.id);
        self.reply(p.invocation, u32::from(uris.is_empty()), &uris);
    }
}

unsafe extern "C" fn call(
    _: Ptr,
    sender: Str,
    path: Str,
    interface: Str,
    method: Str,
    params: Ptr,
    invocation: Ptr,
    data: Ptr,
) {
    let b = &mut *data.cast::<Backend>();
    let sender = CStr::from_ptr(sender);
    let method = CStr::from_ptr(method);
    if CStr::from_ptr(interface) == cast::CAST {
        if b.cast_call(sender, method, params, invocation, data)
            .is_none()
        {
            b.reply(invocation, 2, &[]);
        }
    } else if CStr::from_ptr(path) == FILES_PATH {
        if show_files(b, method, params).is_some() {
            (b.api.g_dbus_method_invocation_return_value)(invocation, null_mut());
        } else {
            (b.api.g_dbus_method_invocation_return_dbus_error)(
                invocation,
                c"org.freedesktop.DBus.Error.Failed".as_ptr(),
                c"Cannot show these items in Senin Files".as_ptr(),
            );
        }
    } else if method == c"Close" {
        if !b.cast_close_request(sender, CStr::from_ptr(path))
            && b.pending.as_ref().is_some_and(|p| {
                p.handle.as_c_str() == CStr::from_ptr(path) && p.sender.as_c_str() == sender
            })
        {
            b.finish(true);
        }
        (b.api.g_dbus_method_invocation_return_value)(invocation, null_mut());
    } else if let Some(p) = b.launch(sender, method, params, invocation, data) {
        b.pending = Some(p);
    } else {
        b.reply(invocation, 2, &[]);
    }
}

unsafe extern "C" fn property(
    _: Ptr,
    _: Str,
    _: Str,
    interface: Str,
    name: Str,
    _: Ptr,
    data: Ptr,
) -> Ptr {
    let b = &*data.cast::<Backend>();
    let value = if CStr::from_ptr(interface) == cast::CAST {
        match CStr::from_ptr(name).to_bytes() {
            b"AvailableSourceTypes" => cast::SOURCES,
            b"AvailableCursorModes" => 3,
            _ => 3,
        }
    } else {
        4
    };
    (b.api.g_variant_new)(c"u".as_ptr(), value)
}

static METHODS: Methods = Methods {
    call,
    get: property,
    unused: [0; 9],
};

// gio open (including xdg-open on the GTK desktop) does not always
// propagate an activation token. Only read the launcher ID and URI count.
unsafe extern "C" fn launched(_: Ptr, _: Str, _: Str, _: Str, _: Str, params: Ptr, data: Ptr) {
    let backend = &*data.cast::<Backend>();
    let Some(sender) = &backend.launches else {
        return;
    };
    let api = &backend.api;
    if (api.g_variant_is_of_type)(params, c"(aysxasa{sv})".as_ptr()) == 0 {
        return;
    }
    let uris = Value(api, (api.g_variant_get_child_value)(params, 3));
    if (api.g_variant_n_children)(uris.1) == 0 {
        return;
    }
    let name = Value(api, (api.g_variant_get_child_value)(params, 0));
    if let Some(path) = bytes(&name) {
        let _ = sender.try_send(Launch {
            at: Instant::now(),
            desktop_file: path.into(),
        });
    }
}

unsafe fn run(
    socket: PathBuf,
    launches: Option<SyncSender<Launch>>,
    output: Option<stream::Output>,
) -> Result<(), Box<dyn std::error::Error>> {
    let api = Gio::load()?;
    let ctx = (api.g_main_context_new)();
    (api.g_main_context_push_thread_default)(ctx);
    let conn = (api.g_bus_get_sync)(2, null_mut(), null_mut());
    if conn.is_null() {
        return Err("no session bus".into());
    }
    (api.g_dbus_connection_set_exit_on_close)(conn, 0);
    let mut xml = String::from(
        r#"<node><interface name="org.freedesktop.impl.portal.FileChooser"><property name="version" type="u" access="read"/>"#,
    );
    for method in ["OpenFile", "SaveFile", "SaveFiles"] {
        xml.push_str(&format!(r#"<method name="{method}"><arg type="o"/><arg type="s"/><arg type="s"/><arg type="s"/><arg type="a{{sv}}"/><arg type="u" direction="out"/><arg type="a{{sv}}" direction="out"/></method>"#));
    }
    xml.push_str(r#"</interface><interface name="org.freedesktop.impl.portal.Request"><method name="Close"/></interface>
        <interface name="org.freedesktop.FileManager1">
        <method name="ShowItems"><arg type="as"/><arg type="s"/></method>
        <method name="OpenDeb"><arg type="as"/><arg type="s"/></method>
        <method name="ShowFolders"><arg type="as"/><arg type="s"/></method>
        </interface>"#);
    xml.push_str(include_str!("portal/cast.xml"));
    xml.push_str("</node>");
    let node = (api.g_dbus_node_info_new_for_xml)(CString::new(xml)?.as_ptr(), null_mut());
    if node.is_null() {
        return Err("invalid portal interface".into());
    }
    let iface = (api.g_dbus_node_info_lookup_interface)(node, INTERFACE.as_ptr());
    let request = (api.g_dbus_node_info_lookup_interface)(node, REQUEST.as_ptr());
    let session = (api.g_dbus_node_info_lookup_interface)(node, cast::SESSION.as_ptr());
    let mut backend = Backend {
        cast: output.map(|output| cast::Cast {
            output,
            session: None,
            interface: session,
        }),
        launches,
        api,
        conn,
        socket,
        request,
        pending: None,
    };
    let data = (&raw mut backend).cast();
    if backend.cast.is_some() {
        let interface = (backend.api.g_dbus_node_info_lookup_interface)(node, cast::CAST.as_ptr());
        if (backend.api.g_dbus_connection_register_object)(
            conn,
            PATH.as_ptr(),
            interface,
            &METHODS,
            data,
            null_mut(),
            null_mut(),
        ) == 0
        {
            tracing::warn!("cannot register ScreenCast portal");
        }
        (backend.api.g_dbus_connection_signal_subscribe)(
            conn,
            c"org.freedesktop.DBus".as_ptr(),
            c"org.freedesktop.DBus".as_ptr(),
            c"NameOwnerChanged".as_ptr(),
            c"/org/freedesktop/DBus".as_ptr(),
            BROKER.as_ptr(),
            0,
            cast::broker_changed,
            data,
            null_mut(),
        );
    }
    if backend.launches.is_some() {
        (backend.api.g_dbus_connection_signal_subscribe)(
            conn,
            null(),
            c"org.gtk.gio.DesktopAppInfo".as_ptr(),
            c"Launched".as_ptr(),
            c"/org/gtk/gio/DesktopAppInfo".as_ptr(),
            null(),
            0,
            launched,
            data,
            null_mut(),
        );
    }
    let files = (backend.api.g_dbus_node_info_lookup_interface)(node, FILES.as_ptr());
    for (name, path, interface) in [(NAME, PATH, iface), (FILES, FILES_PATH, files)] {
        if (backend.api.g_dbus_connection_register_object)(
            conn,
            path.as_ptr(),
            interface,
            &METHODS,
            data,
            null_mut(),
            null_mut(),
        ) == 0
        {
            tracing::warn!(?name, "cannot register desktop service");
            continue;
        }
        (backend.api.g_bus_own_name_on_connection)(
            conn,
            name.as_ptr(),
            4,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        );
    }
    loop {
        (backend.api.g_main_context_iteration)(
            ctx,
            i32::from(backend.pending.is_none() && !backend.casting()),
        );
        backend.finish(false);
        backend.poll_cast();
        if backend.pending.is_some() || backend.casting() {
            thread::sleep(Duration::from_millis(16));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires dbus-run-session, gdbus, gio and xdg-open"]
    fn link_launch_notification() {
        if std::env::var_os("SENIN_PRIVATE_LAUNCH_TEST").is_none() {
            assert!(Command::new("dbus-run-session")
                .arg("--")
                .arg(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "portal::tests::link_launch_notification",
                    "--ignored"
                ])
                .env("SENIN_PRIVATE_LAUNCH_TEST", "1")
                .status()
                .unwrap()
                .success());
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        std::fs::create_dir(home.join("applications")).unwrap();
        let probe = home.join("applications/probe.desktop");
        std::fs::write(&probe, "[Desktop Entry]\nType=Application\nName=Probe\nExec=/usr/bin/true %U\nMimeType=x-scheme-handler/senin-test;\n").unwrap();
        std::fs::write(
            home.join("mimeapps.list"),
            "[Default Applications]\nx-scheme-handler/senin-test=probe.desktop;\n",
        )
        .unwrap();
        let (tx, rx) = std::sync::mpsc::sync_channel(8);
        start(home.join("test.sock"), Some(tx), None);
        assert!(Command::new("gdbus")
            .args([
                "wait",
                "--session",
                "--timeout",
                "5",
                NAME.to_str().unwrap()
            ])
            .status()
            .unwrap()
            .success());
        for (program, args) in [
            ("gio", &["open", "--", "senin-test://link"][..]),
            ("xdg-open", &["senin-test://link"][..]),
        ] {
            assert!(Command::new(program)
                .args(args)
                .env("HOME", home)
                .env("XDG_DATA_HOME", home)
                .env("XDG_CONFIG_HOME", home)
                .env("XDG_CURRENT_DESKTOP", "Senin:GNOME")
                .env("GNOME_DESKTOP_SESSION_ID", "this-is-deprecated")
                .status()
                .unwrap()
                .success());
            assert_eq!(
                rx.recv_timeout(Duration::from_secs(3))
                    .unwrap()
                    .desktop_file,
                probe
            );
        }
    }

    use super::*;
    #[test]
    fn local_file_urls() {
        let api = unsafe { Gio::load().unwrap() };
        let path = Path::new("/a #%.é");
        assert_eq!(local_path(&api, &uri(path)).as_deref(), Some(path));
        assert_eq!(
            local_path(&api, c"file://localhost/tmp").unwrap(),
            Path::new("/tmp")
        );
        for url in [
            c"https://example.org/",
            c"file://remote/tmp",
            c"file:///tmp/%00",
        ] {
            assert!(local_path(&api, url).is_none());
        }
    }

    #[test]
    fn portal_paths() {
        assert_eq!(
            uri(Path::new("/a #%.é")).as_bytes(),
            b"file:///a%20%23%25.%C3%A9"
        );
        assert_eq!(results(b"/tmp/a\0/tmp/b", &[]).len(), 2);
        assert!(!basename(OsStr::new("../file")));
        assert!(!basename(OsStr::new("..")));
    }
}
