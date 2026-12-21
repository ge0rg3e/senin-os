use std::{
    ffi::OsString,
    fs, io,
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
    process::Command,
};

use super::auth::{self, Outcome, Password, Prompt, Session};

pub(super) const UDISKS: &str = "/usr/bin/udisksctl";
pub(super) const UUIDS: &str = "/dev/disk/by-uuid";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub title: String,
    pub capacity: String,
    pub mounted: Option<PathBuf>,
    node: PathBuf,
    uuid: String,
    ntfs: bool,
    iso_disk: bool,
}

pub(super) fn list() -> io::Result<Vec<Device>> {
    let output = Command::new("/usr/bin/lsblk")
        .args([
            "-brpno",
            "PATH,TYPE,FSTYPE,LABEL,MOUNTPOINT,SIZE,PARTTYPE,UUID",
        ])
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other("Could not list storage devices"));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(device)
        .collect())
}

// lsblk raw output escapes whitespace, backslashes and unsafe bytes as \xHH.
fn decode(value: &str) -> OsString {
    let mut bytes = value.as_bytes();
    let mut result = Vec::with_capacity(bytes.len());
    while let Some((&first, rest)) = bytes.split_first() {
        if let [b'\\', b'x', a, b, tail @ ..] = bytes {
            if let (Some(a), Some(b)) = ((*a as char).to_digit(16), (*b as char).to_digit(16)) {
                result.push((a * 16 + b) as u8);
                bytes = tail;
                continue;
            }
        }
        result.push(first);
        bytes = rest;
    }
    OsString::from_vec(result)
}

fn device(line: &str) -> Option<Device> {
    let [node, kind, fs, label, mount, size, partition, uuid]: [&str; 8] =
        line.split(' ').collect::<Vec<_>>().try_into().ok()?;
    if !matches!(kind, "part" | "disk" | "rom" | "crypt" | "lvm")
        || !node.starts_with("/dev/")
        || node.starts_with("/dev/fd")
        || uuid.is_empty()
        || !uuid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || !matches!(
            fs,
            "ext2"
                | "ext3"
                | "ext4"
                | "vfat"
                | "exfat"
                | "ntfs"
                | "xfs"
                | "btrfs"
                | "f2fs"
                | "iso9660"
                | "udf"
                | "hfsplus"
        )
        || matches!(
            partition,
            "0xef"
                | "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"
                | "de94bba4-06d1-4d40-a16a-bfd50179d6ac"
        )
    {
        return None;
    }
    let bytes = size.parse::<u64>().ok()?;
    let capacity = if bytes >= 1_000_000_000_000 {
        format!("{:.1} TB", bytes as f64 / 1e12)
    } else if bytes >= 1_000_000_000 {
        format!("{:.0} GB", bytes as f64 / 1e9)
    } else {
        format!("{:.0} MB", bytes as f64 / 1e6)
    };
    let title = if label.is_empty() {
        format!("{} Drive", fs.to_uppercase())
    } else {
        decode(label).to_string_lossy().into_owned()
    };
    let node = PathBuf::from(node);
    Some(Device {
        title,
        capacity,
        mounted: (!mount.is_empty()).then(|| decode(mount).into()),
        node,
        uuid: uuid.into(),
        ntfs: fs == "ntfs",
        iso_disk: kind == "disk" && fs == "iso9660",
    })
}

impl Device {
    pub fn detail(&self) -> String {
        let name = self.node.file_name().unwrap_or_default().to_string_lossy();
        format!("{} · {name}", self.capacity)
    }

    fn checked_id(&self) -> io::Result<PathBuf> {
        // A newly attached disk can reuse the same /dev/sdX name.
        let id = Path::new(UUIDS).join(&self.uuid);
        if fs::canonicalize(&id)? != fs::canonicalize(&self.node)? {
            return Err(io::Error::other("The drive has changed"));
        }
        Ok(id)
    }

    fn needs_iso_mount(&self, error: &str) -> bool {
        self.iso_disk && error.trim_end().ends_with("is not a mountable filesystem.")
    }

    fn try_mount(&self, read_only: bool, session: &mut Session<'_>) -> io::Result<Outcome> {
        let id = self.checked_id()?;
        let mut command = Command::new(UDISKS);
        command
            .env("LC_ALL", "C")
            .args(["mount", "--no-user-interaction"]);
        if read_only {
            command.args(["-o", "ro"]);
        }
        let output = command.arg("-b").arg(&id).output()?;
        if output.status.success() {
            return Ok(Outcome::Mounted);
        }
        let error = String::from_utf8_lossy(&output.stderr);
        if self.needs_iso_mount(&error) {
            return auth::iso(&id, &self.uuid, session);
        }
        if error.contains("NotAuthorizedCanObtain") {
            return auth::udisks(&id, read_only, session);
        }
        if error.contains("org.freedesktop.UDisks2.Error.Failed:") {
            return Ok(Outcome::FilesystemFailure);
        }
        Err(io::Error::other(if error.contains("NotAuthorized") {
            "Mount permission was not granted".to_owned()
        } else if error.contains("DeviceBusy") {
            "The drive is busy".to_owned()
        } else {
            error.trim().to_owned()
        }))
    }

    pub fn mount(
        &self,
        ask: &mut dyn FnMut(Prompt) -> io::Result<Password>,
    ) -> io::Result<PathBuf> {
        let result = {
            let mut session = Session { ask, answer: None };
            mount_with_fallback(self.ntfs, |read_only| {
                self.try_mount(read_only, &mut session)
            })
        };
        if result
            .as_ref()
            .is_err_and(|e| e.kind() == io::ErrorKind::Interrupted)
        {
            return Err(io::ErrorKind::Interrupted.into());
        }
        // Use the actual mount point, independent of locale or a concurrent mount.
        if let Some(path) = list()?
            .into_iter()
            .find(|d| d.uuid == self.uuid && d.node == self.node)
            .and_then(|d| d.mounted)
            .filter(|path| path.is_absolute())
        {
            return Ok(path);
        }
        result?;
        Err(io::Error::other("The drive was not mounted"))
    }
}

fn mount_with_fallback(
    ntfs: bool,
    mut attempt: impl FnMut(bool) -> io::Result<Outcome>,
) -> io::Result<()> {
    let mut result = attempt(false)?;
    if ntfs && result == Outcome::FilesystemFailure {
        result = attempt(true)?;
    }
    match result {
        Outcome::Mounted => Ok(()),
        Outcome::FilesystemFailure => Err(io::Error::other("Could not mount the filesystem")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_labels_and_paths_without_changing_escaped_bytes() {
        let d = device(
            r"/dev/sda1 part ntfs Local\x20Disk /media/me/Local\x20Disk 160038912000  1234-ABCD",
        )
        .unwrap();
        assert_eq!(d.title, "Local Disk");
        assert_eq!(d.detail(), "160 GB · sda1");
        assert_eq!(
            d.mounted.as_deref(),
            Some(Path::new("/media/me/Local Disk"))
        );
        let usb = device(r"/dev/sdc disk iso9660 Senin\x20OS  31042043904  2026-12-20").unwrap();
        assert_eq!(usb.title, "Senin OS");
        assert!(usb.mounted.is_none());
        assert_eq!(decode(r"a\x5cx20\xff").as_encoded_bytes(), b"a\\x20\xff");
    }

    #[test]
    fn only_offer_an_iso_mount_for_an_unrecognized_whole_disk_image() {
        let message =
            "Object /org/freedesktop/UDisks2/block_devices/sdc is not a mountable filesystem.\n";
        let iso = device("/dev/sdc disk iso9660 Senin  31042043904  2026-12-20").unwrap();
        assert!(iso.needs_iso_mount(message));
        assert!(!iso.needs_iso_mount("org.freedesktop.UDisks2.Error.NotAuthorized"));
        let data = device("/dev/sda disk ntfs Data  31042043904  ABCD").unwrap();
        assert!(!data.needs_iso_mount(message));
        let part = device("/dev/sdc1 part iso9660 Senin  31042043904  2026-12-20").unwrap();
        assert!(!part.needs_iso_mount(message));
    }

    #[test]
    fn only_retry_a_failed_ntfs_mount_once() {
        let mut attempts = Vec::new();
        mount_with_fallback(true, |ro| {
            attempts.push(ro);
            Ok(if ro {
                Outcome::Mounted
            } else {
                Outcome::FilesystemFailure
            })
        })
        .unwrap();
        assert_eq!(attempts, [false, true]);
        for ntfs in [false, true] {
            let mut attempts = 0;
            assert!(mount_with_fallback(ntfs, |_| {
                attempts += 1;
                Ok(Outcome::FilesystemFailure)
            })
            .is_err());
            assert_eq!(attempts, if ntfs { 2 } else { 1 });
        }
        assert!(mount_with_fallback(true, |ro| {
            assert!(!ro);
            Err(io::Error::other("Authentication canceled"))
        })
        .is_err());
    }

    #[test]
    fn exclude_boot_partitions_and_non_filesystems() {
        for line in [
            "/dev/sdc2 part vfat   3407872 c12a7328-f81f-11d2-ba4b-00a0c93ec93b 6B28-21EC",
            "/dev/sdb3 part swap  [SWAP] 6196035584  4321",
            "/dev/loop0 loop ext4   4000000  1234",
            "/dev/sda disk LVM2_member   100000000  1234",
            "/dev/sda1 part ext4   100000000  ../bad",
        ] {
            assert!(device(line).is_none());
        }
    }
}
