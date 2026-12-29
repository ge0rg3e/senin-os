//! Listen only to logind's own session and sleep signals. PAM is the sole
//! unlock authority. A delay inhibitor covers the first lock-screen flip.
use senin_gio::{Gio, Ptr, Str};
use std::{
    ffi::{CStr, CString},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};

const SERVICE: &CStr = c"org.freedesktop.login1";
const MANAGER: &CStr = c"org.freedesktop.login1.Manager";
const ROOT: &CStr = c"/org/freedesktop/login1";
const SESSION: &CStr = c"org.freedesktop.login1.Session";

pub(super) struct Monitor {
    requested: Arc<AtomicBool>,
    updates: mpsc::Sender<bool>,
}

impl Monitor {
    pub fn start() -> Option<Self> {
        let session = CString::new(std::env::var("XDG_SESSION_ID").ok()?).ok()?;
        let requested = Arc::new(AtomicBool::new(false));
        let flag = requested.clone();
        let (updates, rx) = mpsc::channel();
        std::thread::spawn(move || {
            // The context and its subscriptions live for the entire session.
            if let Err(error) = unsafe { watch(session, flag, rx) } {
                tracing::warn!(%error, "logind lock notifications unavailable");
            }
        });
        Some(Self { requested, updates })
    }
    pub fn requested(&self) -> bool {
        self.requested.swap(false, Ordering::AcqRel)
    }
    pub fn presented(&self, locked: bool) {
        let _ = self.updates.send(locked);
    }
}

struct Watch {
    gio: Gio,
    requested: Arc<AtomicBool>,
    sleeping: bool,
}

unsafe extern "C" fn signal(_: Ptr, _: Str, _: Str, _: Str, member: Str, params: Ptr, data: Ptr) {
    let watch = &mut *data.cast::<Watch>();
    if CStr::from_ptr(member) == c"PrepareForSleep" {
        let mut before: i32 = 0;
        (watch.gio.g_variant_get)(params, c"(b)".as_ptr(), &mut before);
        watch.sleeping = before != 0;
        if !watch.sleeping {
            return;
        }
    }
    watch.requested.store(true, Ordering::Release);
}

// GUnixFDList owns the inhibitor FD. Unref it only once the seat is covered.
unsafe fn inhibit(gio: &Gio, bus: Ptr) -> Ptr {
    let args = (gio.g_variant_new)(
        c"(ssss)".as_ptr(),
        c"sleep".as_ptr(),
        c"Senin".as_ptr(),
        c"Lock the desktop before suspend".as_ptr(),
        c"delay".as_ptr(),
    );
    let mut list = null_mut();
    let result = (gio.g_dbus_connection_call_with_unix_fd_list_sync)(
        bus,
        SERVICE.as_ptr(),
        ROOT.as_ptr(),
        MANAGER.as_ptr(),
        c"Inhibit".as_ptr(),
        args,
        c"(h)".as_ptr(),
        0,
        1000,
        null_mut(),
        &mut list,
        null_mut(),
        null_mut(),
    );
    if !result.is_null() {
        (gio.g_variant_unref)(result);
    }
    if list.is_null() {
        tracing::warn!("logind sleep delay unavailable");
    }
    list
}

unsafe fn watch(
    session: CString,
    requested: Arc<AtomicBool>,
    updates: mpsc::Receiver<bool>,
) -> Result<(), crate::Error> {
    let gio = Gio::load()?;
    let ctx = (gio.g_main_context_new)();
    (gio.g_main_context_push_thread_default)(ctx);
    let bus = (gio.g_bus_get_sync)(1, null_mut(), null_mut());
    if bus.is_null() {
        return Err("system bus unavailable".into());
    }
    (gio.g_dbus_connection_set_exit_on_close)(bus, 0);
    let path = {
        let reply = gio
            .request(
                bus,
                (SERVICE, ROOT),
                MANAGER,
                c"GetSession",
                (gio.g_variant_new)(c"(s)".as_ptr(), session.as_ptr()),
                c"(o)",
            )
            .ok_or("unknown logind session")?;
        let mut path: Str = null();
        (gio.g_variant_get)(reply.1, c"(&o)".as_ptr(), &mut path);
        CStr::from_ptr(path).to_owned()
    };
    let mut state = Box::new(Watch {
        gio,
        requested,
        sleeping: false,
    });
    let data = (&mut *state as *mut Watch).cast();
    let subscriptions = [
        (SESSION, c"Lock", path.as_c_str()),
        (MANAGER, c"PrepareForSleep", ROOT),
    ]
    .map(|(interface, member, object)| {
        (state.gio.g_dbus_connection_signal_subscribe)(
            bus,
            SERVICE.as_ptr(),
            interface.as_ptr(),
            member.as_ptr(),
            object.as_ptr(),
            null(),
            0,
            signal,
            data,
            null_mut(),
        )
    });
    let mut inhibitor = inhibit(&state.gio, bus);
    let mut locked = false;
    let mut sleeping = false;
    loop {
        for _ in 0..16 {
            if (state.gio.g_main_context_iteration)(ctx, 0) == 0 {
                break;
            }
        }
        let update = match updates.recv_timeout(Duration::from_millis(50)) {
            Ok(value) => {
                locked = value;
                true
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(_) => false,
        };
        if !update && sleeping == state.sleeping {
            continue;
        }
        sleeping = state.sleeping;
        if locked && !inhibitor.is_null() {
            (state.gio.g_object_unref)(inhibitor);
            inhibitor = null_mut();
        } else if !sleeping && !locked && inhibitor.is_null() {
            inhibitor = inhibit(&state.gio, bus);
        }
        if update {
            state.gio.request(
                bus,
                (SERVICE, &path),
                SESSION,
                c"SetLockedHint",
                (state.gio.g_variant_new)(c"(b)".as_ptr(), i32::from(locked)),
                c"()",
            );
        }
    }
    if !inhibitor.is_null() {
        (state.gio.g_object_unref)(inhibitor);
    }
    for id in subscriptions {
        (state.gio.g_dbus_connection_signal_unsubscribe)(bus, id);
    }
    (state.gio.g_object_unref)(bus);
    (state.gio.g_main_context_pop_thread_default)(ctx);
    (state.gio.g_main_context_unref)(ctx);
    Ok(())
}
