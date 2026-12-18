use super::{field, ratio, text, Value};
use rustix::process::{getuid, pidfd_open, pidfd_send_signal, Pid, PidfdFlags, Signal};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    time::Instant,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Id {
    pub pid: i32,
    start: u64,
}
#[derive(Default)]
struct Counters {
    cpu: u64,
    disk: Option<u64>,
    engines: BTreeMap<String, u64>,
}
pub struct Task {
    pub id: Id,
    pub name: String,
    pub path: String,
    pub allowed: bool,
    // CPU %, resident bytes, busiest reported GPU engine %, VRAM bytes, storage bytes/s
    pub usage: [Value; 5],
}
#[derive(Default)]
pub struct Processes {
    previous: BTreeMap<Id, Counters>,
    last: Option<(Instant, u64)>,
}

fn stat(pid: i32, data: &str) -> Option<(Id, String, u64)> {
    let (name, fields) = data.split_once('(')?.1.rsplit_once(')')?;
    let mut parts = fields.split_whitespace();
    let user = parts.nth(11)?.parse::<u64>().ok()?;
    let sys = parts.next()?.parse::<u64>().ok()?;
    let start = parts.nth(6)?.parse().ok()?;
    Some((
        Id { pid, start },
        name.replace(['\n', '\r'], " "),
        user + sys,
    ))
}
fn allowed(id: Id, root: &Path, path: &str) -> bool {
    if id.pid <= 1 || id.pid == std::process::id() as i32 || path.is_empty() {
        return false;
    }
    let exe = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if matches!(
        exe,
        "senin-compositor"
            | "senin-display"
            | "openbox"
            | "Xorg"
            | "systemd"
            | "dbus-daemon"
            | "senin-session"
            | "Xwayland"
    ) {
        return false;
    }
    text(root.join("status")).and_then(|s| {
        field(&s, "Uid")?
            .split_whitespace()
            .next()?
            .parse::<u32>()
            .ok()
    }) == Some(getuid().as_raw())
}
fn path(root: &Path) -> String {
    fs::read_link(root.join("exe"))
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}
pub fn terminate(id: Id, expected: &str) -> Result<(), String> {
    let pid = Pid::from_raw(id.pid)
        .filter(|_| id.pid > 1)
        .ok_or("Invalid PID")?;
    let fd = pidfd_open(pid, PidfdFlags::empty()).map_err(|e| e.to_string())?;
    // Pin the recipient before rechecking identity. A recycled PID must never receive SIGTERM.
    let root = std::path::PathBuf::from(format!("/proc/{}", id.pid));
    let current = text(root.join("stat"))
        .and_then(|s| stat(id.pid, &s))
        .map(|row| row.0);
    if current != Some(id) || path(&root) != expected {
        return Err("Process changed or already exited".into());
    }
    if !allowed(id, &root, expected) {
        return Err("Protected process".into());
    }
    pidfd_send_signal(fd, Signal::TERM).map_err(|e| e.to_string())
}
fn gpu_info(root: &Path, c: &mut Counters) -> Value {
    let mut vram = None;
    let mut seen = BTreeSet::new();
    for fd in fs::read_dir(root.join("fd")).ok()?.flatten() {
        if !fs::read_link(fd.path()).is_ok_and(|p| p.starts_with("/dev/dri")) {
            continue;
        }
        let Some(info) = text(root.join("fdinfo").join(fd.file_name())) else {
            continue;
        };
        let Some(id) = field(&info, "drm-client-id") else {
            continue;
        };
        let device = field(&info, "drm-pdev")
            .or_else(|| field(&info, "drm-driver"))
            .unwrap_or("");
        if !seen.insert((device.to_owned(), id.to_owned())) {
            continue;
        }
        for line in info.lines() {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let mut parts = value.split_whitespace();
            let Some(n) = parts.next().and_then(|s| s.parse::<u64>().ok()) else {
                continue;
            };
            match parts.next() {
                Some("KiB") if key == "drm-memory-vram" => {
                    *vram.get_or_insert(0.) += n as f64 * 1024.
                }
                Some("ns") if key.starts_with("drm-engine-") => {
                    c.engines.insert(format!("{device}/{id}/{key}"), n);
                }
                _ => {}
            }
        }
    }
    vram
}
fn read_task(
    pid: i32,
    root: &Path,
    prev: &BTreeMap<Id, Counters>,
    elapsed: Option<(f64, u64)>,
    graphics: bool,
) -> Option<(Task, Counters)> {
    let (id, mut name, cpu) = stat(pid, &text(root.join("stat"))?)?;
    let path = path(root);
    if let Some(exe) = Path::new(&path).file_name().and_then(|n| n.to_str()) {
        if exe.starts_with("senin-") || exe.starts_with(&name) {
            name = exe.to_owned();
        }
    }
    let allowed = allowed(id, root, &path);
    let mem = text(root.join("statm"))
        .and_then(|s| s.split_whitespace().nth(1)?.parse::<f64>().ok())
        .map(|pages| pages * rustix::param::page_size() as f64);
    let disk = text(root.join("io")).and_then(|s| {
        field(&s, "read_bytes")?
            .parse::<u64>()
            .ok()?
            .checked_add(field(&s, "write_bytes")?.parse().ok()?)
    });
    let mut c = Counters {
        cpu,
        disk,
        ..Default::default()
    };
    let vram = if graphics {
        gpu_info(root, &mut c)
    } else {
        None
    };
    let mut usage = [None, mem, None, vram, None];
    if let (Some(old), Some((dt, total))) = (prev.get(&id), elapsed) {
        usage[0] = cpu
            .checked_sub(old.cpu)
            .and_then(|n| ratio(n as f64, total as f64));
        usage[4] = disk
            .zip(old.disk)
            .and_then(|(a, b)| a.checked_sub(b))
            .map(|n| n as f64 / dt);
        let mut engines = BTreeMap::new();
        for (key, n) in &c.engines {
            if let Some(delta) = old.engines.get(key).and_then(|v| n.checked_sub(*v)) {
                *engines.entry(key.rsplit('/').next()).or_insert(0_u64) += delta;
            }
        }
        usage[2] = engines
            .values()
            .max()
            .and_then(|n| ratio(*n as f64, dt * 1e9));
    }
    Some((
        Task {
            id,
            name,
            path,
            allowed,
            usage,
        },
        c,
    ))
}
impl Processes {
    pub fn read(&mut self, total: u64) -> Vec<Task> {
        let now = Instant::now();
        let elapsed = self
            .last
            .replace((now, total))
            .and_then(|(t, n)| Some((now.duration_since(t).as_secs_f64(), total.checked_sub(n)?)))
            .filter(|(dt, _)| *dt > 0.);
        let prev = std::mem::take(&mut self.previous);
        let graphics = Path::new("/dev/dri").is_dir();
        let mut tasks = Vec::new();
        for p in fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(pid) = p.file_name().to_str().and_then(|n| n.parse().ok()) else {
                continue;
            };
            if let Some((task, c)) = read_task(pid, &p.path(), &prev, elapsed, graphics) {
                self.previous.insert(task.id, c);
                tasks.push(task);
            }
        }
        tasks
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn process_names_can_contain_parentheses() {
        let (id, name, cpu) = stat(
            5,
            "5 (name ) test) R 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22",
        )
        .unwrap();
        assert_eq!((id.start, cpu, name.as_str()), (22, 29, "name ) test"));
    }
    #[test]
    fn terminate_only_confirmed_child() {
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("6")
            .spawn()
            .unwrap();
        let proc = Processes::default()
            .read(1)
            .into_iter()
            .find(|t| t.id.pid == child.id() as i32)
            .unwrap();
        let mut stale = proc.id;
        stale.start += 1;
        assert!(terminate(stale, &proc.path).is_err());
        assert!(child.try_wait().unwrap().is_none());
        terminate(proc.id, &proc.path).unwrap();
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(child.wait().unwrap().signal(), Some(15));
    }
}
