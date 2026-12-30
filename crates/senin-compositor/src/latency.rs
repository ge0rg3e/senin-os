//! Keep the direct Wayland loop responsive during contention. These hints
//! are local to the session, optional, and require no elevated privileges.
use std::{
    io,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::RecvTimeoutError,
        Arc,
    },
    time::{Duration, Instant},
};

pub fn prepare() {
    if let Err(error) = short_slice() {
        tracing::debug!(%error, "using default scheduler slice");
    }
    if let Err(error) = keep_code() {
        tracing::debug!(%error, "using pageable compositor code");
    }
}

// Linux 6.12+ accepts a shorter fair-scheduler request. Preserve the nice
// value and policy. Reset on fork so apps launched by the shell do not
// compete with input handling using the same latency hint.
fn short_slice() -> io::Result<()> {
    // SAFETY: the kernel fills the supplied sched_attr for this thread.
    unsafe {
        let mut attr: libc::sched_attr = std::mem::zeroed();
        let size = std::mem::size_of_val(&attr);
        if libc::syscall(libc::SYS_sched_getattr, 0, &mut attr, size, 0) < 0 {
            return Err(io::Error::last_os_error());
        }
        if attr.sched_policy != libc::SCHED_OTHER as u32 || attr.sched_runtime <= 1_000_000 {
            return Ok(());
        }
        attr.size = size as u32;
        attr.sched_flags = libc::SCHED_FLAG_RESET_ON_FORK as u64;
        attr.sched_runtime = 1_000_000;
        if libc::syscall(libc::SYS_sched_setattr, 0, &attr, 0) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

// Protect only the executable mapping containing this loop, never client
// buffers, images or the heap. Fault in code on first use, within RLIMIT_MEMLOCK.
fn code_range(maps: &str, address: usize) -> Option<(usize, usize)> {
    maps.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let (start, end) = fields.next()?.split_once('-')?;
        if fields.next()? != "r-xp" {
            return None;
        }
        let start = usize::from_str_radix(start, 16).ok()?;
        let end = usize::from_str_radix(end, 16).ok()?;
        if !(start..end).contains(&address) || end - start > 8 * 1024 * 1024 {
            return None;
        }
        Some((start, end - start))
    })
}

fn keep_code() -> io::Result<()> {
    let maps = std::fs::read_to_string("/proc/self/maps")?;
    if let Some((start, len)) = code_range(&maps, prepare as *const () as usize) {
        // SAFETY: the range belongs to the running executable for its lifetime.
        if unsafe { libc::syscall(libc::SYS_mlock2, start, len, libc::MLOCK_ONFAULT) } < 0 {
            return Err(io::Error::last_os_error());
        }
        tracing::info!(len, "enabled on-demand residency for compositor code");
    }
    Ok(())
}

#[derive(Default, Clone, Copy)]
struct Usage {
    faults: libc::c_long,
    cpu_us: i64,
}

fn usage() -> Usage {
    // SAFETY: getrusage writes a single rusage and reads no input fields.
    unsafe {
        let mut stats = std::mem::zeroed();
        if libc::getrusage(libc::RUSAGE_THREAD, &mut stats) != 0 {
            return Usage::default();
        }
        let micros = |t: libc::timeval| t.tv_sec as i64 * 1_000_000 + t.tv_usec as i64;
        Usage {
            faults: stats.ru_majflt,
            cpu_us: micros(stats.ru_utime) + micros(stats.ru_stime),
        }
    }
}

// Keep only the longest stage in each loop. No per-frame allocations.
thread_local! {
    static STAGE: std::cell::Cell<Option<(Instant,&'static str,Duration)>> = const {std::cell::Cell::new(None)};
}

pub fn mark(label: &'static str) {
    STAGE.with(|slot| {
        if let Some((start, previous, longest)) = slot.get() {
            let now = Instant::now();
            let elapsed = now.duration_since(start);
            slot.set(Some(if elapsed > longest {
                (now, label, elapsed)
            } else {
                (now, previous, longest)
            }));
        }
    });
}

static LAST_STALL: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

pub fn record_stall(duration: Duration) {
    if duration >= Duration::from_secs(1) {
        *LAST_STALL.lock().unwrap() = Some(Instant::now());
    }
}

pub fn last_stall() -> Option<Instant> {
    *LAST_STALL.lock().unwrap()
}

static EVENTS: std::sync::OnceLock<std::sync::mpsc::SyncSender<String>> =
    std::sync::OnceLock::new();

// Only record process IDs and protocol metadata, never titles or command lines.
pub fn report(event: std::fmt::Arguments<'_>) {
    if let Some(sender) = EVENTS.get() {
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let _ = sender.try_send(format!("unix_ms={timestamp} {event}"));
    }
}

// Zero means the loop is idle. Sample only once per long frame from the
// existing writer thread so procfs reads never block the compositor.
#[derive(Clone)]
struct ActiveFrame {
    epoch: Instant,
    started: Arc<AtomicU64>,
}

impl ActiveFrame {
    fn now(&self) -> u64 {
        self.epoch.elapsed().as_micros() as u64 + 1
    }

    fn sample(&self, sampled: &mut u64) -> Option<String> {
        let start = self.started.load(Ordering::Relaxed);
        if start == 0 || start == *sampled {
            return None;
        }
        let elapsed = self.now().saturating_sub(start);
        if elapsed < 50_000 {
            return None;
        }
        // /proc/self refers to the process leader, not this writer thread.
        let channel = std::fs::read_to_string("/proc/self/wchan").ok()?;
        if self.started.load(Ordering::Relaxed) != start {
            return None;
        }
        *sampled = start;
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        Some(format!(
            "unix_ms={timestamp} event=frame-wait elapsed_us={elapsed} wchan={}",
            channel.trim()
        ))
    }
}

pub struct Monitor {
    active: ActiveFrame,
    last: Instant,
    before: Usage,
    sender: std::sync::mpsc::SyncSender<String>,
}

impl Monitor {
    pub fn new(socket: &std::path::Path) -> Option<Self> {
        use std::{
            fs::OpenOptions,
            io::{Seek, Write},
            os::unix::fs::OpenOptionsExt,
        };
        // The direct session's stderr is the VT. Keep a bounded, user-only
        // record in the runtime directory without writing from the frame loop.
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(socket.with_extension("stalls"))
            .ok()?;
        let (sender, receiver) = std::sync::mpsc::sync_channel::<String>(4);
        let active = ActiveFrame {
            epoch: Instant::now(),
            started: Arc::default(),
        };
        let watch = active.clone();
        std::thread::Builder::new()
            .name("frame-stats".into())
            .spawn(move || {
                let mut rows = 0;
                let mut sampled = 0;
                loop {
                    let line = match receiver.recv_timeout(Duration::from_millis(100)) {
                        Ok(line) => line,
                        Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) => match watch.sample(&mut sampled) {
                            Some(line) => line,
                            None => continue,
                        },
                    };
                    if rows == 128 {
                        if file.rewind().and_then(|_| file.set_len(0)).is_err() {
                            break;
                        }
                        rows = 0;
                    }
                    if writeln!(file, "{line}").is_err() {
                        break;
                    }
                    rows += 1;
                }
            })
            .ok()?;
        Some(Self {
            active,
            last: Instant::now(),
            before: Usage::default(),
            sender,
        })
    }

    pub fn register(&self) {
        let _ = EVENTS.set(self.sender.clone());
    }

    pub fn begin(&mut self) {
        self.active
            .started
            .store(self.active.now(), Ordering::Relaxed);
        self.before = usage();
        STAGE.set(Some((Instant::now(), "other", Duration::ZERO)));
    }

    pub fn observe(&mut self, start: Instant, input: Instant, render: Instant, paint: bool) {
        self.active.started.store(0, Ordering::Relaxed);
        mark("flush");
        let end = Instant::now();
        record_stall(end.duration_since(start));
        // Exclude the intentional poll sleep. Rate-limit logs during stalls.
        if end.duration_since(start) < Duration::from_millis(40)
            || end.duration_since(self.last) < Duration::from_secs(1)
        {
            return;
        }
        let current = usage();
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let (_, stage, duration) = STAGE.get().unwrap_or((end, "unknown", Duration::ZERO));
        let _=self.sender.try_send(format!(
            "unix_ms={timestamp} input_us={} clients_us={} present_us={} cpu_us={} major_faults={} paint={paint} longest={stage} stage_us={}",
            input.duration_since(start).as_micros(),render.duration_since(input).as_micros(),
            end.duration_since(render).as_micros(),current.cpu_us-self.before.cpu_us,current.faults-self.before.faults,duration.as_micros()));
        self.last = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sample_only_once_per_stalled_frame_and_never_while_idle() {
        let frame = ActiveFrame {
            epoch: Instant::now() - Duration::from_secs(2),
            started: Arc::default(),
        };
        let mut sampled = 0;
        assert!(frame.sample(&mut sampled).is_none());
        frame.started.store(1, Ordering::Relaxed);
        assert!(frame.sample(&mut sampled).unwrap().contains("wchan="));
        assert!(frame.sample(&mut sampled).is_none());
        frame.started.store(0, Ordering::Relaxed);
        assert!(frame.sample(&mut sampled).is_none());
    }

    #[test]
    fn stall_report_excludes_poll_sleep_and_limits_repeated_events() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("test.sock");
        let mut monitor = Monitor::new(&socket).unwrap();
        let now = Instant::now();
        monitor.last = now - Duration::from_secs(3);
        monitor.begin();
        monitor.observe(now, now, now, false);
        let start = now - Duration::from_millis(80);
        monitor.observe(start, start, now, true);
        monitor.observe(start, start, now, true);
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            let text = std::fs::read_to_string(socket.with_extension("stalls")).unwrap();
            if text.ends_with('\n') {
                assert!(text.contains("clients_us=80000") && text.contains("paint=true"));
                assert_eq!(text.lines().count(), 1);
                break;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    #[ignore = "requires Linux 6.12 fair scheduling and a memlock allowance"]
    fn verify_session_hints() {
        short_slice().unwrap();
        let sched = std::fs::read_to_string("/proc/thread-self/sched").unwrap();
        let slice = sched
            .lines()
            .find(|line| line.starts_with("se.slice"))
            .unwrap();
        assert!(
            slice
                .split_whitespace()
                .last()
                .unwrap()
                .parse::<u64>()
                .unwrap()
                <= 1_000_000,
            "{slice}"
        );
        let mut page = vec![0u8; 4096];
        assert_eq!(
            unsafe {
                libc::syscall(
                    libc::SYS_mlock2,
                    page.as_mut_ptr(),
                    page.len(),
                    libc::MLOCK_ONFAULT,
                )
            },
            0
        );
        assert_eq!(
            unsafe { libc::munlock(page.as_ptr().cast(), page.len()) },
            0
        );
    }

    #[test]
    fn only_lock_the_bounded_executable_containing_the_loop() {
        let maps = "1000-3000 rw-p\n3000-7000 r-xp\n7000-900000 r-xp";
        assert_eq!(code_range(maps, 0x1000), None);
        assert_eq!(code_range(maps, 0x3000), Some((0x3000, 0x4000)));
        assert_eq!(code_range(maps, 0x7000), None);
    }
}
