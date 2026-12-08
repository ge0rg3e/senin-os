use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use rustix::fs::{self as unix, Mode, OFlags, RenameFlags, CWD};

use crate::buffer::MAX_BYTES;

static TEMP_ID: AtomicU64 = AtomicU64::new(0);

pub(crate) struct OpenFile {
    pub path: PathBuf,
    original: Vec<u8>,
    crlf: bool,
}

impl OpenFile {
    pub fn load(path: &Path) -> io::Result<(Self, String)> {
        let path = path.canonicalize()?;
        let original = read(&path)?;
        let raw = std::str::from_utf8(&original)
            .ok()
            .filter(|text| !text.contains('\0'))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Editor can open UTF-8 text files",
                )
            })?;
        let crlf = raw.contains("\r\n")
            && raw
                .as_bytes()
                .iter()
                .enumerate()
                .all(|(i, byte)| *byte != b'\n' || (i != 0 && raw.as_bytes()[i - 1] == b'\r'));
        let text = raw.replace("\r\n", "\n");
        Ok((
            Self {
                path,
                original,
                crlf,
            },
            text,
        ))
    }

    pub fn save(&mut self, text: &str) -> io::Result<()> {
        let fd = unix::open(
            &self.path,
            OFlags::WRONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let metadata = File::from(fd).metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Select a regular file",
            ));
        }
        let original = if self.crlf {
            text.replace('\n', "\r\n").into_bytes()
        } else {
            text.as_bytes().to_vec()
        };
        validate_size(original.len())?;
        commit(
            &self.path,
            &original,
            metadata.mode() & 0o777,
            Some(&self.original),
        )?;
        self.original = original;
        Ok(())
    }

    pub fn create(path: &Path, text: &str) -> io::Result<Self> {
        let name = path
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Enter a file name"))?;
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let parent = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        let path = parent.canonicalize()?.join(name);
        let original = text.as_bytes().to_vec();
        validate_size(original.len())?;
        commit(&path, &original, 0o644, None)?;
        Ok(Self {
            path,
            original,
            crlf: false,
        })
    }
}

fn validate_size(length: usize) -> io::Result<()> {
    if length > MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Editor supports files up to 1 MiB",
        ));
    }
    Ok(())
}

fn read(path: &Path) -> io::Result<Vec<u8>> {
    let fd = unix::open(
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let file = File::from(fd);
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Select a regular file",
        ));
    }
    validate_size(metadata.len() as usize)?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    validate_size(bytes.len())?;
    Ok(bytes)
}

fn commit(path: &Path, bytes: &[u8], mode: u32, original: Option<&[u8]>) -> io::Result<()> {
    let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
    let temporary = path.with_file_name(format!(".senin-editor-{}-{id}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&temporary)?;
    let result = (|| {
        if original.is_some() {
            file.set_permissions(fs::Permissions::from_mode(mode))?;
        }
        file.write_all(bytes)?;
        file.sync_all()?;
        if let Some(original) = original {
            if read(path)? != original {
                return Err(io::Error::other(
                    "The file changed on disk. Save a copy to keep your changes.",
                ));
            }
            fs::rename(&temporary, path)?;
        } else {
            unix::renameat_with(CWD, &temporary, CWD, path, RenameFlags::NOREPLACE)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}
