//! Linux resource counters. An absent value means the kernel did not provide it.
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

pub mod process;

pub type Value = Option<f64>;
pub const NAMES: [&str; 5] = ["CPU", "GPU", "Memory", "Storage", "Network"];
pub const COLORS: [u32; 5] = [0xf7bd65, 0x71d8bf, 0xb59afa, 0x81b9ff, 0x78d1ec];
#[derive(Clone, Default)]
pub struct Resource {
    pub model: String,
    pub usage: Value,
    pub throughput: Value,
    pub temperature: Value,
    pub stats: Vec<(&'static str, String)>,
    pub capacity: Option<(&'static str, f64, f64)>,
    pub short: String,
}
impl Resource {
    fn capacity(&mut self, label: &'static str, used: f64, total: f64) {
        if total > 0. && used <= total {
            self.capacity = Some((label, used, total));
            if label != "VRAM" {
                self.usage = ratio(used, total);
                self.short = bytes(used);
            }
        }
    }
}
#[derive(Default)]
pub struct Snapshot {
    pub at: Option<Instant>,
    pub resources: [Resource; 5],
    pub cores: BTreeMap<String, Value>,
}
#[derive(Default)]
pub struct Sampler {
    cpu: BTreeMap<String, (u64, u64)>,
    net: Option<(String, u64, u64)>,
    disk: Option<(String, u64, u64)>,
    last: Option<Instant>,
}
fn text(p: impl AsRef<Path>) -> Option<String> {
    Some(fs::read_to_string(p).ok()?.trim().to_owned())
}
fn number(p: impl AsRef<Path>) -> Value {
    text(p)?.parse().ok()
}
fn dirs(p: impl AsRef<Path>) -> Vec<PathBuf> {
    let mut paths: Vec<_> = fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .map(|d| d.path())
        .collect();
    paths.sort();
    paths
}
pub fn bytes(n: f64) -> String {
    for (unit, factor) in [("TB", 1e12), ("GB", 1e9), ("MB", 1e6), ("KB", 1e3)] {
        if n >= factor {
            return format!("{:.1} {unit}", n / factor);
        }
    }
    format!("{n:.0} B")
}
pub fn show(v: Value, unit: &str) -> String {
    v.map_or_else(|| "—".into(), |v| format!("{v:.0}{unit}"))
}
fn ratio(v: f64, total: f64) -> Value {
    (total > 0.).then(|| (v * 100. / total).clamp(0., 100.))
}
fn field<'a>(data: &'a str, name: &str) -> Option<&'a str> {
    data.lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(k, _)| k.trim() == name)
        .map(|(_, v)| v.trim())
}
fn ticks(line: &str) -> Option<(String, (u64, u64))> {
    let mut f = line.split_whitespace();
    let name = f.next()?.strip_prefix("cpu")?;
    let v = f
        .take(8)
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    Some((
        name.into(),
        (
            v.iter().sum(),
            *v.get(3)? + v.get(4).copied().unwrap_or_default(),
        ),
    ))
}
fn usage(old: (u64, u64), new: (u64, u64)) -> Value {
    let all = new.0.checked_sub(old.0)?;
    let idle = new.1.checked_sub(old.1)?;
    ratio(all.saturating_sub(idle) as f64, all as f64)
}
fn sensor(names: &[&str], root: &Path) -> Value {
    dirs(root)
        .iter()
        .filter(|p| text(p.join("name")).is_some_and(|id| names.contains(&id.as_str())))
        .filter_map(|p| number(p.join("temp1_input")))
        .map(|v| v / 1000.)
        .find(|v| (-50.0..=180.).contains(v))
}
fn processor(out: &mut Snapshot, old: &mut BTreeMap<String, (u64, u64)>) {
    let data = text("/proc/stat").unwrap_or_default();
    let next: BTreeMap<_, _> = data.lines().filter_map(ticks).collect();
    let r = &mut out.resources[0];
    for (id, &v) in &next {
        let percent = old.get(id).and_then(|&a| usage(a, v));
        if id.is_empty() {
            r.usage = percent
        } else {
            out.cores.insert(id.clone(), percent);
        }
    }
    *old = next;
    let info = text("/proc/cpuinfo").unwrap_or_default();
    r.model = field(&info, "model name").unwrap_or("Processor").into();
    r.temperature = sensor(
        &["coretemp", "k10temp", "zenpower", "cpu_thermal"],
        Path::new("/sys/class/hwmon"),
    );
    let speed = field(&info, "cpu MHz")
        .and_then(|v| v.parse::<f64>().ok())
        .map_or_else(|| "—".into(), |mhz| format!("{:.2} GHz", mhz / 1000.));
    r.short = if r.temperature.is_some() {
        show(r.temperature, " °C")
    } else {
        speed.clone()
    };
    let cores = info
        .split("\n\n")
        .filter_map(|p| Some((field(p, "physical id")?, field(p, "core id")?)))
        .collect::<std::collections::BTreeSet<_>>();
    r.stats = vec![
        ("Speed", speed),
        ("Temperature", show(r.temperature, " °C")),
        (
            "Cores",
            if cores.is_empty() {
                "—".into()
            } else {
                cores.len().to_string()
            },
        ),
        ("Threads", out.cores.len().to_string()),
    ];
}
fn memory(r: &mut Resource) {
    let data = text("/proc/meminfo").unwrap_or_default();
    let get = |key| -> Value {
        Some(
            field(&data, key)?
                .split_whitespace()
                .next()?
                .parse::<f64>()
                .ok()?
                * 1024.,
        )
    };
    r.model = "System RAM".into();
    r.temperature = sensor(&["jc42", "spd5118"], Path::new("/sys/class/hwmon"));
    if let (Some(total), Some(free)) = (get("MemTotal"), get("MemAvailable")) {
        r.capacity("RAM", (total - free).max(0.), total);
        r.stats = vec![
            ("In use", bytes(total - free)),
            ("Available", bytes(free)),
            ("Cached", get("Cached").map_or("—".into(), bytes)),
            ("Temperature", show(r.temperature, " °C")),
        ];
    }
}
// The proprietary driver exposes these counters through its own utility.
fn nvidia_stats(csv: &str) -> Option<Resource> {
    let mut fields = csv.lines().next()?.rsplitn(5, ',').map(str::trim);
    let read = |s: &str| s.parse::<f64>().ok().filter(|v| v.is_finite());
    let temperature = read(fields.next()?).filter(|v| (-50.0..=180.0).contains(v));
    let total = read(fields.next()?);
    let used = read(fields.next()?);
    let usage = read(fields.next()?).filter(|v| (0.0..=100.0).contains(v));
    let mut r = Resource {
        model: fields.next()?.into(),
        usage,
        temperature,
        ..Resource::default()
    };
    if let (Some(u), Some(t)) = (used, total) {
        if u >= 0. && u <= t && t > 0. {
            r.capacity("VRAM", u * 1048576., t * 1048576.);
            r.short = bytes(u * 1048576.);
        }
    }
    Some(r)
}

fn nvidia_device(dev: &Path) -> Option<Resource> {
    use std::process::{Command, Stdio};
    use std::time::Duration;
    let pci = fs::canonicalize(dev).ok()?;
    let mut child = Command::new("/usr/bin/nvidia-smi")
        .arg("-i")
        .arg(pci.file_name()?)
        .args([
            "--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu",
            "--format=csv,noheader,nounits",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                let out = child.wait_with_output().ok()?;
                return nvidia_stats(std::str::from_utf8(&out.stdout).ok()?);
            }
            Ok(Some(_)) => return None,
            Ok(None) if start.elapsed() < Duration::from_millis(650) => {
                std::thread::sleep(Duration::from_millis(10))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn graphics(r: &mut Resource) {
    let mut best = 0;
    r.model = "No DRM adapter detected".into();
    for p in dirs("/sys/class/drm") {
        let Some(card) = p.file_name().and_then(|s| s.to_str()).filter(|s| {
            s.strip_prefix("card")
                .and_then(|v| v.parse::<u32>().ok())
                .is_some()
        }) else {
            continue;
        };
        let dev = p.join("device");
        let driver = text(dev.join("uevent"))
            .and_then(|s| {
                s.lines()
                    .find_map(|s| s.strip_prefix("DRIVER=").map(str::to_owned))
            })
            .unwrap_or_else(|| "DRM".into());
        let busy = number(dev.join("gpu_busy_percent")).filter(|v| (0.0..=100.0).contains(v));
        let total = number(dev.join("mem_info_vram_total"));
        let mut candidate = Resource {
            model: format!("{driver} · {card}"),
            usage: busy,
            temperature: sensor(
                &["amdgpu", "nouveau", "i915", "xe", "radeon"],
                &dev.join("hwmon"),
            ),
            ..Resource::default()
        };
        if let (Some(used), Some(total)) = (number(dev.join("mem_info_vram_used")), total) {
            candidate.capacity("VRAM", used, total);
            candidate.short = bytes(used);
        }
        if driver == "nvidia" {
            if let Some(stats) = nvidia_device(&dev) {
                candidate.model = stats.model;
                candidate.usage = stats.usage.or(candidate.usage);
                candidate.temperature = stats.temperature.or(candidate.temperature);
                if stats.capacity.is_some() {
                    candidate.capacity = stats.capacity;
                    candidate.short = stats.short;
                }
            }
        }
        let rank =
            1 + u8::from(candidate.capacity.is_some()) + 2 * u8::from(candidate.usage.is_some());
        if rank <= best {
            continue;
        }
        best = rank;
        *r = candidate;
        r.stats = vec![
            ("GPU usage", show(r.usage, "%")),
            ("Temperature", show(r.temperature, " °C")),
            (
                "VRAM",
                show(r.capacity.and_then(|(_, u, t)| ratio(u, t)), "%"),
            ),
            ("Adapter", card.into()),
        ];
    }
}
type Counters = Option<(String, u64, u64)>;
fn rates(last: &mut Counters, now: Counters, dt: f64) -> (Value, Value) {
    let mut values = (None, None);
    if let (Some((a, x, y)), Some((b, u, v))) = (&*last, &now) {
        if a == b && dt > 0. {
            values = (
                u.checked_sub(*x).map(|n| n as f64 / dt),
                v.checked_sub(*y).map(|n| n as f64 / dt),
            );
        }
    }
    *last = now;
    values
}
fn storage(r: &mut Resource, last: &mut Counters, dt: f64) {
    use std::os::unix::fs::MetadataExt;
    // A single statvfs("/") misses mounted data disks and removable volumes.
    // Read mountinfo and aggregate each mounted block device once, keeping
    // bind mounts and multiple views of the same volume from being counted twice.
    let mut volumes = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    if let Some(data) = text("/proc/self/mountinfo") {
        for line in data.lines() {
            let Some((before, after)) = line.split_once(" - ") else {
                continue;
            };
            let mut fields = before.split_whitespace();
            let mount = fields.nth(4).map(unescape_mount);
            let mut source_fields = after.split_whitespace();
            let filesystem = source_fields.next();
            let source = source_fields.next().unwrap_or_default();
            let Some(mount) = mount else { continue };
            if filesystem.is_none()
                || !source.starts_with("/dev/")
                || source.starts_with("/dev/loop")
            {
                continue;
            }
            let Ok(meta) = fs::metadata(&mount) else {
                continue;
            };
            if !seen.insert(meta.dev()) {
                continue;
            }
            let Ok(stat) = rustix::fs::statvfs(&mount) else {
                continue;
            };
            let unit = stat.f_frsize as f64;
            let used = stat.f_blocks.saturating_sub(stat.f_bfree) as f64 * unit;
            let total = stat.f_blocks as f64 * unit;
            if total > 0. {
                volumes.push((source.to_owned(), mount, used, total));
            }
        }
    }
    // Keep a useful result on minimal systems where mountinfo is unavailable.
    if volumes.is_empty() {
        if let Ok(stat) = rustix::fs::statvfs("/") {
            let unit = stat.f_frsize as f64;
            let used = stat.f_blocks.saturating_sub(stat.f_bfree) as f64 * unit;
            let total = stat.f_blocks as f64 * unit;
            volumes.push(("/".into(), "/".into(), used, total));
        }
    }
    let used: f64 = volumes.iter().map(|(_, _, used, _)| used).sum();
    let total: f64 = volumes.iter().map(|(_, _, _, total)| total).sum();
    if total > 0. {
        r.capacity("Storage", used, total);
    }
    let disks = dirs("/sys/block")
        .into_iter()
        .filter(|p| {
            let name = p.file_name().and_then(|v| v.to_str()).unwrap_or_default();
            !["loop", "ram", "fd", "zram", "dm-"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
                && number(p.join("size")).is_some_and(|size| size > 0.)
        })
        .collect::<Vec<_>>();
    let disk_names = disks
        .iter()
        .filter_map(|p| p.file_name().and_then(|v| v.to_str()))
        .collect::<Vec<_>>();
    r.model = if disk_names.is_empty() {
        format!("{} mounted volumes", volumes.len())
    } else {
        format!(
            "{} disks · {} volumes · {}",
            disk_names.len(),
            volumes.len(),
            disk_names.join(" · ")
        )
    };
    let counts = (|| {
        let id = fs::metadata("/").ok()?.dev();
        let dir = fs::canonicalize(format!(
            "/sys/dev/block/{}:{}",
            rustix::fs::major(id),
            rustix::fs::minor(id)
        ))
        .ok()?;
        let name = dir.file_name()?.to_str()?;
        r.temperature = dir.ancestors().find_map(|a| {
            if a.starts_with("/sys/devices") && a.join("hwmon").is_dir() {
                sensor(&["nvme", "drivetemp"], &a.join("hwmon"))
            } else {
                None
            }
        });
        let stat = text(dir.join("stat"))?;
        let mut parts = stat.split_whitespace();
        Some((
            name.into(),
            parts.nth(2)?.parse().ok()?,
            parts.nth(3)?.parse().ok()?,
        ))
    })();
    let (read, write) = rates(last, counts, dt);
    let format = |n: Value| n.map_or("—".into(), |v| bytes(v * 512.) + "/s");
    r.stats = vec![
        ("Read", format(read)),
        ("Write", format(write)),
        ("Temperature", show(r.temperature, " °C")),
        ("Volumes", volumes.len().to_string()),
    ];
}
fn unescape_mount(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let bytes = value.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 3 < bytes.len() && bytes[i] == b'\\' {
            let code = &value[i + 1..i + 4];
            let replacement = match code {
                "040" => Some(' '),
                "011" => Some('\t'),
                "134" => Some('\\'),
                _ => None,
            };
            if let Some(ch) = replacement {
                out.push(ch);
                i += 4;
                continue;
            }
        }
        let ch = value[i..].chars().next().unwrap();
        i += ch.len_utf8();
        out.push(ch);
    }
    out
}
fn network(r: &mut Resource, last: &mut Counters, dt: f64) {
    let default = text("/proc/net/route").and_then(|s| {
        s.lines().find_map(|l| {
            let mut f = l.split_whitespace();
            let name = f.next()?;
            (f.next()? == "00000000").then(|| name.to_owned())
        })
    });
    r.model = "Offline".into();
    let mut speed = None;
    let counts = (|| {
        let p = dirs("/sys/class/net")
            .into_iter()
            .filter(|p| {
                p.file_name().unwrap() != "lo" && text(p.join("operstate")).as_deref() == Some("up")
            })
            .max_by_key(|p| p.file_name().and_then(|s| s.to_str()) == default.as_deref())?;
        let name = p.file_name()?.to_str()?.to_owned();
        r.model = name.clone();
        speed = number(p.join("speed")).filter(|s| *s > 0.);
        Some((
            name,
            text(p.join("statistics/rx_bytes"))?.parse().ok()?,
            text(p.join("statistics/tx_bytes"))?.parse().ok()?,
        ))
    })();
    let (rx, tx) = rates(last, counts, dt);
    if let (Some(a), Some(b)) = (rx, tx) {
        r.throughput = Some(a.max(b));
        r.usage = speed.and_then(|s| ratio(a.max(b) * 8., s * 1e6));
    }
    let rate = |n: Value| n.map_or("—".into(), |v| bytes(v) + "/s");
    r.short = rate(r.throughput);
    r.stats = vec![
        ("Download", rate(rx)),
        ("Upload", rate(tx)),
        ("Link speed", show(speed, " Mbps")),
        ("Temperature", "—".into()),
    ];
}
impl Sampler {
    pub fn cpu_ticks(&self) -> u64 {
        self.cpu.get("").map_or(0, |v| v.0)
    }
    pub fn read(&mut self) -> Snapshot {
        let now = Instant::now();
        let dt = self
            .last
            .replace(now)
            .map_or(0., |t| now.duration_since(t).as_secs_f64());
        let mut out = Snapshot {
            at: Some(now),
            ..Snapshot::default()
        };
        processor(&mut out, &mut self.cpu);
        graphics(&mut out.resources[1]);
        memory(&mut out.resources[2]);
        storage(&mut out.resources[3], &mut self.disk, dt);
        network(&mut out.resources[4], &mut self.net, dt);
        out
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exclude_guest_and_iowait() {
        let v = ticks("cpu1 20 0 10 50 20 0 0 0 14 2").unwrap();
        assert_eq!(v.1, (100, 70));
        assert_eq!(usage((0, 0), v.1), Some(30.));
        assert_eq!(usage(v.1, v.1), None);
    }
    #[test]
    fn counter_reset_or_replacement() {
        let mut last = Some(("sda".into(), 10, 10));
        assert_eq!(
            rates(&mut last, Some(("sda".into(), 20, 6)), 2.),
            (Some(5.), None)
        );
        assert_eq!(
            rates(&mut last, Some(("sdb".into(), 30, 40)), 1.),
            (None, None)
        );
    }
    #[test]
    fn nvidia_mib_and_unsupported_counters() {
        let r = nvidia_stats("GPU, 41, 128, 4096, 48").unwrap();
        assert_eq!(r.capacity, Some(("VRAM", 134217728., 4294967296.)));
        assert_eq!((r.usage, r.temperature), (Some(41.), Some(48.)));
        let r = nvidia_stats("GPU, N/A, [Not Supported], 4096, N/A").unwrap();
        assert_eq!((r.capacity, r.usage, r.temperature), (None, None, None));
        assert!(nvidia_stats("unavailable").is_none());
    }
    #[test]
    fn missing_is_not_idle() {
        assert_eq!(show(None, "%"), "—");
        assert_eq!(show(Some(0.), "%"), "0%");
    }
}
