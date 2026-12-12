use rustix::event::{poll, PollFd, PollFlags};
use std::{
    ffi::OsString,
    fs::{self, File},
    io,
    os::unix::ffi::OsStringExt,
    path::PathBuf,
    sync::mpsc::Sender,
};

use super::Message;

const MOUNTS: &str = "/proc/self/mountinfo";

pub fn watch(updates: Sender<Message>) -> io::Result<()> {
    // Open before the first snapshot so a concurrent mount cannot be missed.
    let changes = File::open(MOUNTS)?;
    let mut previous = Vec::new();
    loop {
        let current = parse(&fs::read(MOUNTS)?);
        if current != previous {
            if updates.send(Message::Volumes(current.clone())).is_err() {
                return Ok(());
            }
            previous = current;
        }
        let mut fds = [PollFd::new(&changes, PollFlags::PRI)];
        while let Err(error) = poll(&mut fds, None) {
            if error != rustix::io::Errno::INTR {
                return Err(error.into());
            }
        }
    }
}

fn parse(data: &[u8]) -> Vec<PathBuf> {
    let mut paths: Vec<_> = data
        .split(|&b| b == b'\n')
        .filter_map(|line| line.split(|&b| b == b' ').nth(4))
        .filter(|field| {
            [b"/media/".as_slice(), b"/run/media/", b"/mnt/"]
                .iter()
                .any(|prefix| field.starts_with(prefix))
        })
        .map(unescape)
        .collect();
    paths.sort();
    paths.dedup();
    paths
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
    fn only_list_mounted_locations_once() {
        let data = b"1 0 8:0 / / rw - ext4 /dev/vda rw\n\
                     2 1 8:1 / /media/senin/My\\040USB rw - ext4 /dev/sda rw\n\
                     3 1 8:2 / /run/media/senin/Backup rw - vfat /dev/sdb rw\n\
                     4 1 8:3 / /mnt/Data rw - ext4 /dev/sdc rw\n\
                     5 1 8:4 / /mnt/Data rw - ext4 /dev/sdd rw\n\
                     6 1 8:5 / /mnt-other rw - ext4 /dev/sde rw\n";
        assert_eq!(
            parse(data),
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
}
