use super::{bytes, dirs, number, ratio, sensor, show, text, Resource};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

#[derive(Default)]
pub(super) struct Disks(BTreeMap<u64, [u64; 3]>);

fn kind(name: &str, rotational: Option<&str>, usb: bool) -> &'static str {
    if name.starts_with("nvme") {
        "NVMe SSD"
    } else if name.starts_with("mmcblk") {
        "MMC/SD"
    } else if name.starts_with("sr") {
        "Optical"
    } else if usb {
        "USB"
    } else {
        match rotational {
            Some("1") => "HDD",
            Some("0") => "SSD",
            _ => "Disk",
        }
    }
}

// Map partitions to their parent disk, counting bind mounts only once.
fn mounted(data: &str) -> BTreeMap<String, (f64, f64)> {
    let mut totals = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for line in data.lines() {
        let mut fields = line.split_whitespace();
        let Some(dev) = fields.nth(2) else { continue };
        let Some(path) = fields.nth(1) else { continue };
        if dev.starts_with("0:") || seen.contains(dev) {
            continue;
        }
        let Ok(node) = fs::canonicalize(format!("/sys/dev/block/{dev}")) else {
            continue;
        };
        let disk = if node.join("partition").exists() {
            node.parent().unwrap_or(&node)
        } else {
            &node
        };
        let Some(name) = disk.file_name().and_then(|v| v.to_str()) else {
            continue;
        };
        let Ok(stat) = rustix::fs::statvfs(&unescape_mount(path)) else {
            continue;
        };
        seen.insert(dev);
        let unit = stat.f_frsize as f64;
        let (used, total) = totals.entry(name.to_string()).or_insert((0., 0.));
        *used += stat.f_blocks.saturating_sub(stat.f_bfree) as f64 * unit;
        *total += stat.f_blocks as f64 * unit;
    }
    totals
}
fn unescape_mount(path: &str) -> String {
    path.replace(r"\040", " ")
        .replace(r"\011", "\t")
        .replace(r"\012", "\n")
        .replace(r"\134", "\\")
}
fn counters(stat: &str) -> Option<[u64; 3]> {
    let mut f = stat.split_whitespace();
    Some([
        f.nth(2)?.parse().ok()?,
        f.nth(3)?.parse().ok()?,
        f.nth(2)?.parse().ok()?,
    ])
}
fn disk_info(dir: &Path) -> Option<(u64, Resource)> {
    let name = dir.file_name()?.to_str()?;
    if !dir.join("device").exists() || name.contains("boot") || name.ends_with("rpmb") {
        return None;
    }
    let size = number(dir.join("size"))? * 512.;
    if size <= 0. {
        return None;
    }
    let dev = text(dir.join("dev"))?;
    // diskseq changes even if the kernel reuses a removed drive's device node.
    let id = text(dir.join("diskseq"))
        .and_then(|s| s.parse().ok())
        .or_else(|| {
            let (major, minor) = dev.split_once(':')?;
            Some((1u64 << 63) | (major.parse::<u64>().ok()? << 32) | minor.parse::<u64>().ok()?)
        })?;
    let udev = text(format!("/run/udev/data/b{dev}")).unwrap_or_default();
    let model = udev
        .lines()
        .find_map(|s| s.strip_prefix("E:ID_MODEL="))
        .map(|s| s.replace('_', " "))
        .or_else(|| text(dir.join("device/model")))
        .or_else(|| text(dir.join("device/name")))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| name.into());
    let ty = kind(
        name,
        text(dir.join("queue/rotational")).as_deref(),
        udev.lines().any(|s| s == "E:ID_BUS=usb"),
    );
    let temperature = fs::canonicalize(dir.join("device"))
        .ok()
        .and_then(|device| sensor(&["nvme", "drivetemp"], &device.join("hwmon")));
    Some((
        id,
        Resource {
            name: model,
            model: format!("{ty}  ·  /dev/{name}  ·  {}", bytes(size)),
            short: format!("{ty} · {name}"),
            temperature,
            ..Default::default()
        },
    ))
}
impl Disks {
    pub(super) fn read(&mut self, dt: f64) -> BTreeMap<u64, Resource> {
        let volumes = mounted(&text("/proc/self/mountinfo").unwrap_or_default());
        let previous = std::mem::take(&mut self.0);
        let mut disks = BTreeMap::new();
        for dir in dirs("/sys/block") {
            let Some((id, mut r)) = disk_info(&dir) else {
                continue;
            };
            if let Some(&(used, total)) = volumes
                .get(dir.file_name().unwrap().to_str().unwrap_or_default())
                .filter(|(_, t)| *t > 0.)
            {
                r.capacity = Some(("Mounted", used, total));
            }
            let mut delta = [None; 3];
            if let Some(current) = text(dir.join("stat")).and_then(|s| counters(&s)) {
                self.0.insert(id, current);
                if let Some(old) = previous.get(&id).filter(|_| dt > 0.) {
                    delta = std::array::from_fn(|i| {
                        current[i].checked_sub(old[i]).map(|v| v as f64 / dt)
                    });
                }
            }
            // Linux reports sectors of 512 bytes and milliseconds spent doing I/O.
            r.usage = delta[2].and_then(|ms| ratio(ms, 1000.));
            let rate = |i: usize| delta[i].map_or_else(|| "—".into(), |v| bytes(v * 512.) + "/s");
            r.stats = vec![
                ("Read", rate(0)),
                ("Write", rate(1)),
                ("Active time", show(r.usage, "%")),
                ("Temperature", show(r.temperature, " °C")),
            ];
            disks.insert(id, r);
        }
        disks
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_whole_disk_counters_and_types() {
        assert_eq!(counters("1 2 3 4 5 6 7 8 9 10 11"), Some([3, 7, 10]));
        assert_eq!(kind("sda", Some("1"), false), "HDD");
        assert_eq!(kind("sdb", Some("0"), false), "SSD");
        assert_eq!(kind("nvme0n1", Some("0"), false), "NVMe SSD");
        assert_eq!(unescape_mount(r"/media/Local\040Disk"), "/media/Local Disk");
    }
}
