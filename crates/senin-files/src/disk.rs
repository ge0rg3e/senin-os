use std::{
    fs::{self, File},
    io::{self, Error, ErrorKind, Read},
    path::{Path, PathBuf},
};

use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use senin_files::thumbnails::Source;

// Watch before listing so a recording that finishes during the scan gets a
// new thumbnail. Writing an existing file doesn't change the directory mtime.
pub(crate) enum DirectoryWatch {
    Events(std::os::fd::OwnedFd),
    Modified(Option<std::time::SystemTime>),
}

impl DirectoryWatch {
    pub fn open(path: &Path) -> Self {
        let flags = WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::MOVED_FROM
            | WatchFlags::MOVED_TO
            | WatchFlags::CLOSE_WRITE;
        if let Ok(fd) = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK) {
            if inotify::add_watch(&fd, path, flags).is_ok() {
                return Self::Events(fd);
            }
        }
        Self::Modified(fs::metadata(path).and_then(|m| m.modified()).ok())
    }

    pub fn changed(&self, path: &Path) -> bool {
        match self {
            // A refresh replaces this watch, so one queued event is enough.
            Self::Events(fd) => rustix::io::read(fd, &mut [0u8; 4096]).is_ok(),
            Self::Modified(stamp) => fs::metadata(path)
                .and_then(|m| m.modified())
                .is_ok_and(|new| Some(new) != *stamp),
        }
    }
}

pub(crate) struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub folder: bool,
    pub bytes: Option<u64>,
    pub media: Option<Source>,
}

pub(crate) fn open_document(path: &Path) -> io::Result<Option<String>> {
    let Some(display) = std::env::var_os("SENIN_X11_DISPLAY") else {
        return preview(path).map(Some);
    };
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    if !matches!(
        extension.to_ascii_lowercase().as_str(),
        "pdf" | "html" | "htm"
    ) {
        match preview(path) {
            Ok(text) => return Ok(Some(text)),
            Err(error) if error.kind() == ErrorKind::InvalidData => {}
            Err(error) => return Err(error),
        }
    }
    let status = std::process::Command::new("/usr/bin/gio")
        .args(["open", "--"])
        .arg(path)
        .env("DISPLAY", display)
        .env_remove(senin_display::DISPLAY_ENV)
        .env_remove("SENIN_X11_DISPLAY")
        .status()?;
    if !status.success() {
        return Err(Error::other(
            "Could not open this file with its default application",
        ));
    }
    Ok(None)
}

fn preview(path: &Path) -> Result<String, Error> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(Error::new(ErrorKind::InvalidInput, "Select a regular file"));
    }
    const LIMIT: u64 = 128 * 1024;
    let mut bytes = Vec::new();
    File::open(path)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "Text previews are limited to 128 KiB",
        ));
    }
    let text = String::from_utf8(bytes)
        .ok()
        .filter(|text| !text.contains('\0'))
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "Files can preview UTF-8 text"))?;
    Ok(text)
}

pub(crate) fn list(path: &Path, show_hidden: bool) -> Result<Vec<Entry>, Error> {
    let mut entries = Vec::new();
    for dir_entry in fs::read_dir(path)? {
        let dir_entry = dir_entry?;
        let name = dir_entry.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let path = dir_entry.path();
        let kind = dir_entry.file_type()?;
        let folder = kind.is_dir() || (kind.is_symlink() && path.is_dir());
        let info = kind.is_file().then(|| dir_entry.metadata().ok()).flatten();
        let bytes = info.as_ref().map(fs::Metadata::len);
        let media = info.as_ref().and_then(|m| Source::from_metadata(&path, m));
        entries.push(Entry {
            bytes,
            path,
            name,
            folder,
            media,
        });
    }
    let home = std::env::var_os("HOME").is_some_and(|p| path == Path::new(&p));
    let rank = |e: &Entry| {
        if !home {
            0
        } else if e.folder {
            [
                "Desktop",
                "Documents",
                "Downloads",
                "Pictures",
                "Music",
                "Videos",
                "Public",
                "Templates",
            ]
            .iter()
            .position(|&n| e.name == n)
            .unwrap_or(8)
        } else {
            usize::from(!is_jpeg(&e.path))
        }
    };
    entries.sort_by(|a, b| {
        b.folder
            .cmp(&a.folder)
            .then_with(|| rank(a).cmp(&rank(b)))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.path.cmp(&b.path))
    });
    Ok(entries)
}

fn is_jpeg(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg"))
}
