//! Report only observed process outcomes. A closed surface is not a crash.
use super::{Message, Source, SESSION};
use std::{
    os::unix::process::ExitStatusExt,
    process::ExitStatus,
    sync::atomic::{AtomicU32, Ordering},
};

fn describe(status: ExitStatus) -> Option<(&'static str, String)> {
    let (title, reason) = match status.signal() {
        Some(libc::SIGSEGV) => ("crashed", "Invalid memory access (SIGSEGV)"),
        Some(libc::SIGABRT) => ("crashed", "The app aborted (SIGABRT)"),
        Some(libc::SIGBUS) => ("crashed", "Memory access error (SIGBUS)"),
        Some(libc::SIGILL) => ("crashed", "Invalid CPU instruction (SIGILL)"),
        Some(libc::SIGFPE) => ("crashed", "Arithmetic error (SIGFPE)"),
        Some(libc::SIGTRAP) => ("crashed", "Debug trap (SIGTRAP)"),
        Some(libc::SIGKILL) => ("was stopped", "Forced termination (SIGKILL)"),
        Some(libc::SIGTERM | libc::SIGHUP | libc::SIGINT) => return None,
        Some(signal) => return Some(("stopped", format!("Terminated by signal {signal}"))),
        None => {
            let code = status.code()?;
            return (code != 0).then(|| ("exited with an error", format!("Exit code {code}")));
        }
    };
    Some((title, reason.into()))
}

fn notice(name: &str, title: &str, body: String) -> Message {
    // Desktop updates reserve zero and the browser stall notice uses MAX.
    static NEXT: AtomicU32 = AtomicU32::new(u32::MAX - 1);
    Message::New(
        NEXT.fetch_sub(1, Ordering::Relaxed),
        Source {
            urgency: 2,
            category: "application.error".into(),
            ..Source::from(name)
        },
        format!("{name} {title}"),
        body,
    )
}

pub(crate) fn exited(name: &str, pid: u32, status: ExitStatus) {
    let Some((title, reason)) = describe(status) else {
        return;
    };
    crate::latency::report(format_args!("event=app-exit pid={pid} status={status}"));
    if let Some(tx) = SESSION.get() {
        let _ = tx.try_send(notice(name, title, reason));
    }
}

pub(crate) fn launch_failed(name: &str, error: &std::io::Error) {
    let reason = match error.kind() {
        std::io::ErrorKind::NotFound => "Program or dependency not found".into(),
        std::io::ErrorKind::PermissionDenied => "Permission denied".into(),
        _ => error.to_string(),
    };
    if let Some(tx) = SESSION.get() {
        let _ = tx.try_send(notice(name, "could not start", reason));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normal_close_and_session_termination_stay_quiet() {
        for raw in [0, libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            assert!(describe(ExitStatus::from_raw(raw)).is_none());
        }
    }

    #[test]
    fn signals_are_distinct_from_exit_codes() {
        for (raw, expected) in [
            (libc::SIGSEGV | 128, "SIGSEGV"),
            (libc::SIGABRT, "SIGABRT"),
            (libc::SIGKILL, "SIGKILL"),
            (139 << 8, "Exit code 139"),
        ] {
            let (_, body) = describe(ExitStatus::from_raw(raw)).unwrap();
            assert!(body.contains(expected), "{body}");
        }
    }

    #[test]
    fn two_failures_remain_in_notification_history() {
        let mut center = super::super::Center::new(false);
        let (tx, rx) = std::sync::mpsc::channel();
        center.inbox = rx;
        tx.send(notice(
            "Editor",
            "crashed",
            "Invalid memory access (SIGSEGV)".into(),
        ))
        .unwrap();
        tx.send(notice(
            "Files",
            "exited with an error",
            "Exit code 2".into(),
        ))
        .unwrap();
        center.poll(false);
        assert!(center.banner.is_some());
        assert_eq!(center.history.len(), 2);
        assert_eq!(center.history[0].title, "Files exited with an error");
        assert_eq!(center.history[1].body, "Invalid memory access (SIGSEGV)");
    }
}
