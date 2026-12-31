use std::{
    fs::{self, File},
    io::{self, Error, ErrorKind, Read},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    time::UNIX_EPOCH,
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
    pub size: Option<String>,
    pub modified: Option<i64>,
    pub created: Option<i64>,
    pub media: Option<Source>,
}

pub(crate) fn document_command(path: &Path) -> io::Result<Command> {
    let display = senin_display::launch::wayland_display()
        .map(Display::Wayland)
        .or_else(|| std::env::var_os("SENIN_X11_DISPLAY").map(Display::X11));
    command_for(path, display)
}

#[derive(Clone)]
enum Display {
    X11(std::ffi::OsString),
    Wayland(std::ffi::OsString),
}

fn command_for(path: &Path, display: Option<Display>) -> io::Result<Command> {
    let native = |program| {
        let mut command = Command::new(super::bundled_program(program));
        command.arg(path);
        command
    };
    if senin_files::media_kind(path).is_some() {
        return Ok(native("senin-media"));
    }
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(Error::new(ErrorKind::InvalidInput, "Select a regular file"));
    }
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    if extension.eq_ignore_ascii_case("deb") || extension.eq_ignore_ascii_case("senin") {
        let mut command = Command::new(super::bundled_program("senin-software"));
        command.arg("--deb").arg(path);
        return Ok(command);
    }
    let external = display.is_some()
        && matches!(
            extension.to_ascii_lowercase().as_str(),
            "pdf" | "html" | "htm"
        );
    if !external {
        // Match the native Editor's UTF-8 and size limits, including extensionless files.
        const EDITOR_LIMIT: u64 = 1024 * 1024;
        if metadata.len() <= EDITOR_LIMIT {
            let mut bytes = Vec::new();
            File::open(path)?
                .take(EDITOR_LIMIT + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 <= EDITOR_LIMIT
                && !bytes.contains(&0)
                && std::str::from_utf8(&bytes).is_ok()
            {
                return Ok(native("senin-editor"));
            }
        }
    }
    let display = display.ok_or_else(|| {
        Error::new(
            ErrorKind::InvalidData,
            "Editor supports UTF-8 text files up to 1 MiB",
        )
    })?;
    let mut command = Command::new("/usr/bin/gio");
    command
        .args(["open", "--"])
        .arg(path)
        .env_remove(senin_display::DISPLAY_ENV)
        .env_remove("SENIN_X11_DISPLAY");
    match display {
        Display::X11(name) => {
            command.env("DISPLAY", name).env_remove("WAYLAND_DISPLAY");
        }
        Display::Wayland(name) => {
            senin_display::launch::wayland_client(&mut command, name);
        }
    }
    Ok(command)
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
        let info = dir_entry.metadata().ok();
        let file = info.as_ref().filter(|m| m.is_file());
        // Only real directories need a walk. Report the link's own size,
        // as Properties does, without following it into another directory.
        let size = info
            .as_ref()
            .filter(|m| !m.is_dir())
            .map(|m| super::properties::short_size(m.len()));
        let media = file.and_then(|m| Source::from_metadata(&path, m));
        let modified = info.as_ref().map(MetadataExt::mtime);
        // Unix ctime describes metadata changes, not creation.
        let created = info.as_ref().and_then(|m| m.created().ok()).map(|t| {
            match t.duration_since(UNIX_EPOCH) {
                Ok(d) => d.as_secs() as i64,
                Err(e) => {
                    -(e.duration().as_secs() as i64) - i64::from(e.duration().subsec_nanos() != 0)
                }
            }
        });
        entries.push(Entry {
            modified,
            created,
            size,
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

#[test]
fn documents_open_in_their_associated_app() -> io::Result<()> {
    let dir = std::env::temp_dir().join(format!("senin-open-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let display = Some(Display::X11(":1".into()));
    let note = dir.join("notes with spaces");
    for content in [
        Vec::new(),
        "Café".as_bytes().to_vec(),
        vec![b'x'; 150 * 1024],
    ] {
        fs::write(&note, content)?;
        for session in [None, display.clone()] {
            let cmd = command_for(&note, session)?;
            assert!(Path::new(cmd.get_program()).ends_with("senin-editor"));
            assert_eq!(cmd.get_args().collect::<Vec<_>>(), [note.as_os_str()]);
        }
    }
    fs::write(&note, b"binary\0data")?;
    assert!(command_for(&note, None).is_err());
    assert_eq!(
        command_for(&note, display.clone())?.get_program(),
        "/usr/bin/gio"
    );
    for name in ["My App.DEB", "My App.Senin"] {
        let deb = dir.join(name);
        fs::write(&deb, b"invalid archive")?;
        for session in [None, display.clone()] {
            let cmd = command_for(&deb, session)?;
            assert!(Path::new(cmd.get_program()).ends_with("senin-software"));
            assert_eq!(
                cmd.get_args().collect::<Vec<_>>(),
                [std::ffi::OsStr::new("--deb"), deb.as_os_str()]
            );
        }
    }
    let page = dir.join("page.HTML");
    fs::write(&page, "<p>Example</p>")?;
    assert_eq!(command_for(&page, display)?.get_program(), "/usr/bin/gio");
    let cmd = command_for(&page, Some(Display::Wayland("wayland-senin".into())))?;
    assert_eq!(cmd.get_program(), "/usr/bin/gio");
    let env = cmd.get_envs().collect::<std::collections::HashMap<_, _>>();
    assert_eq!(
        env[std::ffi::OsStr::new("WAYLAND_DISPLAY")],
        Some(std::ffi::OsStr::new("wayland-senin"))
    );
    for name in senin_display::launch::WAYLAND_UNSET {
        assert_eq!(env[std::ffi::OsStr::new(name)], None);
    }
    assert_eq!(env[std::ffi::OsStr::new(senin_display::DISPLAY_ENV)], None);
    assert!(
        Path::new(command_for(&dir.join("video.mkv"), None)?.get_program())
            .ends_with("senin-media")
    );
    fs::remove_dir_all(dir)
}

#[test]
fn list_distinguishes_modified_and_created_times() -> io::Result<()> {
    use std::time::Duration;
    let dir = std::env::temp_dir().join(format!("senin-details-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let file = File::create(dir.join("notes.txt"))?;
    file.set_len(1234)?;
    file.set_modified(UNIX_EPOCH + Duration::from_secs(1234567890))?;
    let created = file
        .metadata()?
        .created()
        .ok()
        .map(|t| t.duration_since(UNIX_EPOCH).unwrap().as_secs() as i64);
    fs::create_dir(dir.join("folder"))?;
    let entries = list(&dir, false)?;
    fs::remove_dir_all(dir)?;
    assert!(entries[0].folder);
    assert!(entries[0].modified.is_some());
    assert_eq!(entries[0].size, None);
    assert_eq!(entries[1].size.as_deref(), Some("1.2 KiB"));
    assert_eq!(entries[1].modified, Some(1234567890));
    assert_eq!(entries[1].created, created);
    Ok(())
}
