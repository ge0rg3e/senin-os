//! Monitor and single-window XDG ScreenCast backend. No persistent grants or remote input.
use super::{
    stream::{Output, Producer, Target},
    *,
};
use crate::geometry::Size;

const MONITOR: u32 = 1;
const WINDOW: u32 = 2;
pub(super) const SOURCES: u32 = MONITOR | WINDOW;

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
    types: u32,
    window: Option<Target>,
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
    choices: Vec<Option<Target>>,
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

unsafe fn streams(api: &Gio, invocation: Ptr, node: u32, size: Size, source: u32) {
    let props = (api.g_variant_dict_new)(null_mut());
    for (name, value) in [
        (c"source_type", (api.g_variant_new)(c"u".as_ptr(), source)),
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

// Titles come from clients. Keep them on one line and out of Zenity options
// and markup. Only the numeric selection maps back to a compositor ID.
fn window_label(id: u64, title: &str) -> String {
    let name: String = title
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '<' | '>' | '&' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(120)
        .collect();
    format!("Window {id} · {name}")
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
                types: 0,
                window: None,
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
                session.types = option(&opts, c"types", MONITOR) & SOURCES;
                if session.types == 0 {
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
                let mut choices = Vec::new();
                let mut rows = String::new();
                command
                    .env("GDK_BACKEND", "wayland")
                    .env("GSK_RENDERER", "cairo")
                    .arg("--cancel-label=Cancel");
                if session.types == MONITOR {
                    command.args(["--question", "--default-cancel", "--no-markup",
                        "--title=Share your screen?", "--ok-label=Share screen"])
                        .arg(format!("--text={who} wants to see your entire screen, including notifications.\n\nPress Super+Shift+6 to stop sharing."));
                } else {
                    command.args(["--list", "--title=Choose what to share", "--ok-label=Share",
                        "--width=560", "--height=420", "--column=ID", "--column=Source",
                        "--hide-column=1", "--print-column=1"])
                        .arg(format!("--text={who} wants to capture a source. Select one to share.\nPress Super+Shift+6 to stop sharing."))
                        .stdin(Stdio::piped()).stdout(Stdio::piped());
                    if session.types & MONITOR != 0 {
                        rows.push_str("0\nEntire screen (includes notifications)\n");
                        choices.push(None);
                    }
                    for (target, title) in cast.output.windows().into_iter().take(128) {
                        let label = window_label(target.id, &title);
                        rows.push_str(&format!("{}\n{label}\n", choices.len()));
                        choices.push(Some(target));
                    }
                    if choices.is_empty() {
                        return None;
                    }
                }
                let mut dialog = command.spawn().ok()?;
                // Window titles must not be visible in the process command line.
                if let Some(mut input) = dialog.stdin.take() {
                    thread::spawn(move || {
                        use std::io::Write;
                        let _ = input.write_all(rows.as_bytes());
                    });
                }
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
                    choices,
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
                if !start.choices.is_empty() {
                    let mut answer = String::new();
                    let selected = child
                        .stdout
                        .take()
                        .and_then(|out| out.take(32).read_to_string(&mut answer).ok())
                        .and_then(|_| answer.trim().parse::<usize>().ok())
                        .and_then(|index| start.choices.get(index));
                    let Some(&target) = selected else {
                        self.close_cast(true);
                        return;
                    };
                    session.window = target;
                    if let Some(window) = target {
                        session.size = window.size;
                    }
                }
                start.dialog = None;
                match Producer::spawn(
                    session.size,
                    session.cursor.unwrap_or(false),
                    session.window,
                ) {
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
                    streams(
                        &self.api,
                        start.invocation,
                        node,
                        session.size,
                        if session.window.is_some() {
                            WINDOW
                        } else {
                            MONITOR
                        },
                    );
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

#[test]
fn window_labels_stay_on_one_row_and_cannot_supply_a_selection() {
    assert_eq!(
        window_label(7, "--test\n0\r<fake>&"),
        "Window 7 · --test0fake"
    );
    assert_eq!(
        window_label(1, &"é".repeat(200)),
        format!("Window 1 · {}", "é".repeat(120))
    );
}
