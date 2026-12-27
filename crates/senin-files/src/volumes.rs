mod auth;
mod devices;
pub use auth::{Password, Prompt};
pub use devices::Device;
use rustix::event::{poll, PollFd, PollFlags};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use std::{
    collections::BTreeMap,
    ffi::{CString, OsString},
    fs::{self, File},
    io,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    sync::mpsc::Sender,
};

use super::Message;

const MOUNTS: &str = "/proc/self/mountinfo";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    ReadOnly,
    ReadWrite,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Storage {
    pub mounted: BTreeMap<PathBuf, Access>,
    pub devices: Vec<Device>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Space {
    pub available: u64,
    pub total: u64,
}

pub fn space(path: &Path) -> io::Result<Space> {
    let path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "Path contains a NUL byte"))?;
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let stats = unsafe { stats.assume_init() };
    let block_size = stats.f_frsize as u64;
    Ok(Space {
        available: block_size.saturating_mul(stats.f_bavail as u64),
        total: block_size.saturating_mul(stats.f_blocks as u64),
    })
}

pub fn watch(updates: Sender<Message>) -> io::Result<()> {
    // Open before the first snapshot so a concurrent mount cannot be missed.
    let changes = File::open(MOUNTS)?;
    let hotplug = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK).ok();
    let mut previous = Storage::default();
    loop {
        // udev updates its UUID links even for drives that aren't auto-mounted.
        if let Some(fd) = &hotplug {
            let flags = WatchFlags::CREATE
                | WatchFlags::DELETE
                | WatchFlags::MOVED_TO
                | WatchFlags::MOVED_FROM;
            if inotify::add_watch(fd, devices::UUIDS, flags).is_err() {
                let _ = inotify::add_watch(fd, "/dev/disk", flags);
            }
        }
        let current = Storage {
            mounted: parse(&fs::read(MOUNTS)?),
            devices: devices::list().unwrap_or_default(),
        };
        if current != previous {
            if updates.send(Message::Volumes(current.clone())).is_err() {
                return Ok(());
            }
            previous = current;
        }
        let mut fds = vec![PollFd::new(&changes, PollFlags::PRI)];
        if let Some(fd) = &hotplug {
            fds.push(PollFd::new(fd, PollFlags::IN));
        }
        while let Err(error) = poll(&mut fds, None) {
            if error != rustix::io::Errno::INTR {
                return Err(error.into());
            }
        }
        if let Some(fd) = &hotplug {
            while rustix::io::read(fd, &mut [0u8; 4096]).is_ok() {}
        }
    }
}

fn parse(data: &[u8]) -> BTreeMap<PathBuf, Access> {
    data.split(|&b| b == b'\n')
        .filter_map(mounted_storage)
        .collect()
}

fn mounted_storage(line: &[u8]) -> Option<(PathBuf, Access)> {
    let mut fields = line.split(|&b| b == b' ');
    let root = fields.nth(3)?;
    let path = unescape(fields.next()?);
    // Per-mount flags may differ from both the block device and the superblock.
    let access = if fields
        .next()?
        .split(|&b| b == b',')
        .any(|flag| flag == b"ro")
    {
        Access::ReadOnly
    } else {
        Access::ReadWrite
    };
    fields.find(|field| *field == b"-")?;
    let filesystem = fields.next()?;
    let source = fields.next()?;

    // Keep bind mounts and userspace filesystems in the usual media directories.
    if ["/media", "/run/media", "/mnt"]
        .iter()
        .any(|base| path.starts_with(base))
    {
        return Some((path, access));
    }
    // A data partition or network share can also be mounted at a custom path.
    // Avoid system partitions, individual bind-mounted files and snap images.
    if !path.is_absolute()
        || path == Path::new("/")
        || [
            "/boot",
            "/efi",
            "/dev",
            "/proc",
            "/sys",
            "/snap",
            "/usr",
            "/etc",
            "/var/lib",
            "/run/credentials",
        ]
        .iter()
        .any(|base| path.starts_with(base))
        || matches!(
            path.to_str(),
            Some("/home" | "/var" | "/tmp" | "/run" | "/opt" | "/root")
        )
    {
        return None;
    }
    let disk = source.starts_with(b"/dev/") && (root == b"/" || filesystem == b"btrfs");
    let share = matches!(
        filesystem,
        b"nfs"
            | b"nfs4"
            | b"cifs"
            | b"smb3"
            | b"fuse.sshfs"
            | b"fuse.rclone"
            | b"fuse.davfs"
            | b"9p"
            | b"virtiofs"
            | b"vboxsf"
            | b"zfs"
    );
    (disk || share).then_some((path, access))
}

pub fn active<'a>(paths: &'a BTreeMap<PathBuf, Access>, directory: &Path) -> Option<&'a PathBuf> {
    paths
        .keys()
        .filter(|path| directory.starts_with(path))
        .max_by_key(|path| path.as_os_str().len())
}

// Linux escapes whitespace and backslashes in mountinfo. Keep non-UTF8 paths
// intact for navigation and convert to display text only when painting.
fn unescape(mut field: &[u8]) -> PathBuf {
    let mut bytes = Vec::with_capacity(field.len());
    while let Some((&first, rest)) = field.split_first() {
        if let [b'\\', a @ b'0'..=b'3', b @ b'0'..=b'7', c @ b'0'..=b'7', tail @ ..] = field {
            bytes.push((a - b'0') * 64 + (b - b'0') * 8 + (c - b'0'));
            field = tail;
        } else {
            bytes.push(first);
            field = rest;
        }
    }
    OsString::from_vec(bytes).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_available_and_total_space_for_a_mounted_path() {
        let space = space(Path::new("/")).unwrap();
        assert!(space.total > 0);
        assert!(space.available <= space.total);
    }

    #[test]
    fn only_list_mounted_locations_once() {
        let data = b"1 0 8:0 / / rw - ext4 /dev/vda rw\n\
                     2 1 8:1 / /media/senin/My\\040USB rw - ext4 /dev/sda rw\n\
                     3 1 8:2 / /run/media/senin/Backup rw - vfat /dev/sdb rw\n\
                     4 1 8:3 / /mnt/Data rw - ext4 /dev/sdc rw\n\
                     5 1 8:4 / /mnt/Data rw - ext4 /dev/sdd rw\n\
                     6 1 0:5 / /mnt-other rw - tmpfs tmpfs rw\n";
        assert_eq!(
            parse(data).into_keys().collect::<Vec<_>>(),
            [
                PathBuf::from("/media/senin/My USB"),
                PathBuf::from("/mnt/Data"),
                PathBuf::from("/run/media/senin/Backup"),
            ]
        );
        assert_eq!(
            unescape(b"/mnt/a\\134040\xff")
                .as_os_str()
                .as_encoded_bytes(),
            b"/mnt/a\\040\xff"
        );
    }

    #[test]
    fn use_the_mount_access_mode_for_the_sidebar() {
        let mounts = parse(
            b"1 0 8:1 / /media/Data ro,nosuid shared:5 - ntfs3 /dev/sda1 rw\n\
                             2 0 8:2 / /run/senin-iso-123 ro,noexec - iso9660 /dev/sdc ro\n\
                             3 0 8:3 / /mnt/Work rw,nodev - ext4 /dev/sdd rw\n",
        );
        assert_eq!(mounts[Path::new("/media/Data")], Access::ReadOnly);
        assert_eq!(mounts[Path::new("/run/senin-iso-123")], Access::ReadOnly);
        assert_eq!(mounts[Path::new("/mnt/Work")], Access::ReadWrite);
    }

    #[test]
    fn discover_custom_mounts_and_ignore_system_filesystems() {
        let data = b"1 0 8:1 / /boot/efi rw - vfat /dev/sda1 rw\n\
                     2 0 8:2 / /data rw shared:3 - ext4 /dev/mapper/store rw\n\
                     3 0 0:3 / /home/me/Team\\040Share rw - cifs //server/share rw\n\
                     4 0 0:4 / /run/user/1000/doc rw - fuse.portal portal rw\n\
                     5 0 0:5 / /mnt rw - fuse.sshfs me@host:/ rw\n\
                     6 0 0:6 /@archive /data/archive rw - btrfs /dev/sdb rw\n\
                     7 0 8:1 /file /home/me/file rw - ext4 /dev/sda1 rw\n\
                     8 0 0:0 / /media/broken rw\n";
        let paths = parse(data);
        assert_eq!(
            paths.keys().cloned().collect::<Vec<_>>(),
            ["/data", "/data/archive", "/home/me/Team Share", "/mnt"].map(PathBuf::from)
        );
        assert_eq!(
            active(&paths, Path::new("/data/archive/2026")),
            Some(&PathBuf::from("/data/archive"))
        );
        assert_eq!(active(&paths, Path::new("/database")), None);
    }
}
