//! Single-monitor XDG ScreenCast backend. No persistent grants or remote input.
use super::{
    stream::{Output, Producer},
    *,
};
use crate::geometry::Size;

pub(super) const CAST: &CStr = c"org.freedesktop.impl.portal.ScreenCast";
pub(super) const SESSION: &CStr = c"org.freedesktop.impl.portal.Session";

pub(super) struct Cast {
    pub output: Output,
    pub interface: Ptr,
    pub session: Option<Session>,
}

pub(super) struct Session {
    owner: CString,
    path: CString,
    registration: u32,
    size: Size,
    generation: u64,
    cursor: Option<bool>,
    start: Option<Start>,
    producer: Option<Producer>,
    deadline: Instant,
    closing: bool,
}

struct Start {
    request: CString,
    registration: u32,
    invocation: Ptr,
    dialog: Option<Child>,
}

unsafe fn path(api: &Gio, params: Ptr, index: usize) -> CString {
    let mut value: Str = null();
    (api.g_variant_get_child)(params, index, c"&o".as_ptr(), &mut value);
    CStr::from_ptr(value).to_owned()
}

unsafe fn option(options: &Value<'_>, name: &CStr, default: u32) -> u32 {
    let Some(value) = options.lookup(name, c"u") else {
        return default;
    };
    let mut number = 0u32;
    (options.0.g_variant_get)(value.1, c"u".as_ptr(), &mut number);
    number
}

unsafe fn streams(api: &Gio, invocation: Ptr, node: u32, size: Size) {
    let props = (api.g_variant_dict_new)(null_mut());
    for (name, value) in [
        (c"source_type", (api.g_variant_new)(c"u".as_ptr(), 1u32)),
        (
            c"position",
            (api.g_variant_new)(c"(ii)".as_ptr(), 0i32, 0i32),
        ),
        (
            c"size",
            (api.g_variant_new)(c"(ii)".as_ptr(), size.w, size.h),
        ),
    ] {
        (api.g_variant_dict_insert_value)(props, name.as_ptr(), value);
    }
    let item = (api.g_variant_new)(c"(u@a{sv})".as_ptr(), node, (api.g_variant_dict_end)(props));
    (api.g_variant_dict_unref)(props);
    let list = (api.g_variant_new_array)(null(), &item, 1);
    let results = (api.g_variant_dict_new)(null_mut());
    (api.g_variant_dict_insert_value)(results, c"streams".as_ptr(), list);
    let response = (api.g_variant_new)(
        c"(u@a{sv})".as_ptr(),
        0u32,
        (api.g_variant_dict_end)(results),
    );
    (api.g_variant_dict_unref)(results);
    (api.g_dbus_method_invocation_return_value)(invocation, response);
}

impl Backend {
    pub(super) unsafe fn cast_call(
        &mut self,
        sender: &CStr,
        method: &CStr,
        params: Ptr,
        invocation: Ptr,
        data: Ptr,
    ) -> Option<()> {
        if !self.is_broker(sender) {
            return None;
        }
        let api = &self.api;
        let cast = self.cast.as_mut()?;
        let handle = path(api, params, 1);
        let now = Instant::now();
        if method == c"CreateSession" {
            if cast.session.is_some() {
                return None;
            }
            let (size, generation) = cast.output.snapshot();
            if size.w <= 0 || size.h <= 0 {
                return None;
            }
            let registration = (api.g_dbus_connection_register_object)(
                self.conn,
                handle.as_ptr(),
                cast.interface,
                &METHODS,
                data,
                null_mut(),
                null_mut(),
            );
            if registration == 0 {
                return None;
            }
            cast.session = Some(Session {
                owner: sender.to_owned(),
                path: handle,
                registration,
                size,
                generation,
                cursor: None,
                start: None,
                producer: None,
                deadline: now + Duration::from_secs(120),
                closing: false,
            });
        } else {
            let session = cast.session.as_mut()?;
            if session.closing
                || session.owner.as_c_str() != sender
                || session.path != handle
                || session.start.is_some()
                || session.producer.is_some()
            {
                return None;
            }
            if method == c"SelectSources" && session.cursor.is_none() {
                let opts = Value(api, (api.g_variant_get_child_value)(params, 3));
                if option(&opts, c"types", 1) & 1 == 0 {
                    return None;
                }
                session.cursor = Some(match option(&opts, c"cursor_mode", 1) {
                    1 => false,
                    2 => true,
                    _ => return None,
                });
            } else if method == c"Start" && session.cursor.is_some() {
                let request = path(api, params, 0);
                let mut command = Command::new("/usr/bin/zenity");
                crate::session_child(&mut command);
                crate::wayland_client_env(&mut command, crate::shell::WAYLAND_DISPLAY.get()?);
                let app = api.string(params, 2);
                let app = app
                    .to_str()
                    .ok()?
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || ".-_".contains(*c))
                    .take(100)
                    .collect::<String>();
                let who = if app.is_empty() {
                    "An application"
                } else {
                    &app
                };
                let message = format!(
                    "--text={who} wants to see your entire screen, including notifications.\n\nPress Super+Shift+6 to stop sharing."
                );
                let mut dialog = command
                    .env("GDK_BACKEND", "wayland")
                    .env("GSK_RENDERER", "cairo")
                    .args([
                        "--question",
                        "--default-cancel",
                        "--no-markup",
                        "--title=Share your screen?",
                        "--ok-label=Share screen",
                        "--cancel-label=Cancel",
                    ])
                    .arg(message)
                    .spawn()
                    .ok()?;
                let registration = (api.g_dbus_connection_register_object)(
                    self.conn,
                    request.as_ptr(),
                    self.request,
                    &METHODS,
                    data,
                    null_mut(),
                    null_mut(),
                );
                if registration == 0 {
                    let _ = dialog.kill();
                    let _ = dialog.wait();
                    return None;
                }
                session.start = Some(Start {
                    request,
                    registration,
                    invocation,
                    dialog: Some(dialog),
                });
                session.deadline = now + Duration::from_secs(60);
                return Some(());
            } else {
                return None;
            }
        }
        self.reply(invocation, 0, &[]);
        Some(())
    }

    pub(super) unsafe fn close_cast(&mut self, notify: bool) {
        let Some(cast) = self.cast.as_mut() else {
            return;
        };
        let Some(mut session) = cast.session.take() else {
            return;
        };
        cast.output.clear();
        drop(session.producer.take());
        let api = &self.api;
        if let Some(start) = session.start.take() {
            if let Some(mut child) = start.dialog {
                let _ = child.kill();
                let _ = child.wait();
            }
            (api.g_dbus_connection_unregister_object)(self.conn, start.registration);
            let empty = (api.g_variant_dict_new)(null_mut());
            let reply =
                (api.g_variant_new)(c"(u@a{sv})".as_ptr(), 1u32, (api.g_variant_dict_end)(empty));
            (api.g_variant_dict_unref)(empty);
            (api.g_dbus_method_invocation_return_value)(start.invocation, reply);
            // A failed Start makes the broker call Session.Close. Retain the
            // endpoint briefly so the reply does not race its removal.
            if notify {
                session.closing = true;
                session.deadline = Instant::now() + Duration::from_secs(2);
                cast.session = Some(session);
                return;
            }
        }
        if notify {
            (api.g_dbus_connection_emit_signal)(
                self.conn,
                session.owner.as_ptr(),
                session.path.as_ptr(),
                SESSION.as_ptr(),
                c"Closed".as_ptr(),
                null_mut(),
                null_mut(),
            );
        }
        (api.g_dbus_connection_unregister_object)(self.conn, session.registration);
    }

    pub(super) unsafe fn cast_close_request(&mut self, sender: &CStr, path: &CStr) -> bool {
        let Some(session) = self.cast.as_ref().and_then(|c| c.session.as_ref()) else {
            return false;
        };
        let cancel = session
            .start
            .as_ref()
            .is_some_and(|s| s.request.as_c_str() == path);
        if sender == session.owner.as_c_str() && (cancel || path == session.path.as_c_str()) {
            self.close_cast(cancel);
            return true;
        }
        false
    }

    pub(super) fn casting(&self) -> bool {
        self.cast.as_ref().is_some_and(|c| c.session.is_some())
    }

    pub(super) unsafe fn poll_cast(&mut self) {
        let Some(cast) = self.cast.as_mut() else {
            return;
        };
        let Some(session) = cast.session.as_mut() else {
            return;
        };
        if session.closing {
            if Instant::now() >= session.deadline {
                self.close_cast(false);
            }
            return;
        }
        if (self.api.g_dbus_connection_is_closed)(self.conn) != 0
            || cast.output.snapshot().1 != session.generation
            || ((session.start.is_some() || session.producer.is_none())
                && Instant::now() >= session.deadline)
        {
            self.close_cast(true);
            return;
        }
        if let Some(start) = session.start.as_mut() {
            if let Some(child) = start.dialog.as_mut() {
                match child.try_wait() {
                    Ok(None) => return,
                    Ok(Some(status)) if status.success() => {}
                    _ => {
                        self.close_cast(true);
                        return;
                    }
                }
                start.dialog = None;
                match Producer::spawn(session.size, session.cursor.unwrap_or(false)) {
                    Ok(p) => session.producer = Some(p),
                    Err(error) => {
                        tracing::warn!(%error,"cannot start screen sharing");
                        self.close_cast(true);
                        return;
                    }
                }
                session.deadline = Instant::now() + Duration::from_secs(5);
            }
        }
        if let Some(producer) = &mut session.producer {
            if !producer.poll(&cast.output, session.generation) {
                self.close_cast(true);
                return;
            }
            if let Some(node) = producer.node {
                if let Some(start) = session.start.take() {
                    (self.api.g_dbus_connection_unregister_object)(self.conn, start.registration);
                    streams(&self.api, start.invocation, node, session.size);
                }
            }
        }
    }
}

pub(super) unsafe extern "C" fn broker_changed(
    _: Ptr,
    _: Str,
    _: Str,
    _: Str,
    _: Str,
    params: Ptr,
    data: Ptr,
) {
    let b = &mut *data.cast::<Backend>();
    if b.cast
        .as_ref()
        .and_then(|c| c.session.as_ref())
        .is_some_and(|s| s.owner == b.api.string(params, 1))
    {
        b.close_cast(false);
    }
}
