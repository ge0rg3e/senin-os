//! Keep the direct Wayland loop responsive during contention. These hints
//! are local to the session, optional, and require no elevated privileges.
use std::{
    io,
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

pub struct Monitor {
    last: Instant,
    faults: libc::c_long,
}

fn faults() -> libc::c_long {
    // SAFETY: getrusage writes a single rusage and reads no input fields.
    unsafe {
        let mut stats = std::mem::zeroed();
        if libc::getrusage(libc::RUSAGE_THREAD, &mut stats) == 0 {
            stats.ru_majflt
        } else {
            0
        }
    }
}

impl Monitor {
    pub fn new() -> Self {
        Self {
            last: Instant::now(),
            faults: faults(),
        }
    }

    pub fn observe(&mut self, start: Instant, input: Instant, render: Instant, paint: bool) {
        let end = Instant::now();
        // Exclude the intentional poll sleep. Rate-limit logs during stalls.
        if end.duration_since(start) < Duration::from_millis(40)
            || end.duration_since(self.last) < Duration::from_secs(5)
        {
            return;
        }
        let current = faults();
        tracing::warn!(
            input_us = input.duration_since(start).as_micros() as u64,
            clients_us = render.duration_since(input).as_micros() as u64,
            present_us = end.duration_since(render).as_micros() as u64,
            major_faults_since_report = current.saturating_sub(self.faults),
            paint,
            "slow Wayland event loop"
        );
        self.faults = current;
        self.last = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
