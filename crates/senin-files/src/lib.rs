pub mod icons;
pub mod thumbnails;
pub mod wallpaper;

use std::{
    env, fs,
    io::{self, ErrorKind, Read, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{symlink, DirBuilderExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use rustix::fs::{flock, renameat_with, FlockOperation, RenameFlags, CWD};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Video,
    Audio,
}

pub fn media_kind(path: &Path) -> Option<MediaKind> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "tif" | "tiff" | "avif" => {
            Some(MediaKind::Image)
        }
        "mp4" | "m4v" | "mkv" | "webm" | "mov" | "avi" | "mpeg" | "mpg" | "ogv" | "wmv" | "ts"
        | "m2ts" | "3gp" => Some(MediaKind::Video),
        "mp3" | "wav" | "flac" | "aac" | "m4a" | "oga" | "ogg" | "opus" | "wma" | "aiff"
        | "aif" => Some(MediaKind::Audio),
        _ => None,
    }
}

#[cfg(test)]
mod media_kind_tests {
    use super::{media_kind, MediaKind};
    use std::path::Path;

    #[test]
    fn recognizes_common_audio_formats_case_insensitively() {
        for path in [
            "track.mp3",
            "track.WAV",
            "track.flac",
            "track.aac",
            "track.m4a",
            "track.oga",
            "track.ogg",
            "track.opus",
            "track.wma",
            "track.aiff",
            "track.aif",
        ] {
            assert_eq!(
                media_kind(Path::new(path)),
                Some(MediaKind::Audio),
                "{path}"
            );
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Open,
    Properties,
    Rename,
    Cut,
    Copy,
    Paste,
    Trash,
    Restore,
    DeletePermanently,
    EmptyTrash,
    OpenTrash,
    NewFile,
    NewFolder,
    Refresh,
    Terminal,
    Wallpaper,
    ResetWallpaper,
    ChangeWallpaper,
    DisplaySettings,
    Print,
}

pub fn context_menu(
    anchor: (f32, f32),
    path: Option<&Path>,
    directory: &Path,
    socket: &Path,
    desktop: bool,
    trash: bool,
) -> senin_ui::ContextMenu<Command> {
    let target = path.is_some();
    let items = if trash {
        if target {
            &[Command::Open, Command::Restore, Command::DeletePermanently][..]
        } else {
            &[Command::Refresh, Command::EmptyTrash][..]
        }
    } else {
        commands(target)
    };
    let mut items = items.to_vec();
    if !trash && !can_paste(socket, path.filter(|p| p.is_dir()).unwrap_or(directory)) {
        items.retain(|action| *action != Command::Paste);
    }
    if !trash && path.is_some_and(wallpaper::supported) {
        let index = items
            .iter()
            .position(|command| *command == Command::Cut)
            .unwrap_or(items.len());
        items.insert(index, Command::Wallpaper);
    } else if desktop && !target && !trash {
        items.retain(|action| *action != Command::Properties);
        items.push(Command::ChangeWallpaper);
        if wallpaper::location().is_some_and(|p| p.is_file()) {
            items.push(Command::ResetWallpaper);
        }
        items.push(Command::DisplaySettings);
    }
    if !trash
        && !desktop
        && env::var_os("SENIN_SESSION").is_some()
        && path
            .and_then(Path::extension)
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "pdf" | "txt" | "jpeg" | "jpg" | "png"
                )
            })
    {
        let index = items
            .iter()
            .position(|command| *command == Command::Cut)
            .unwrap_or(items.len());
        items.insert(index, Command::Print);
    }
    file_menu(anchor, &items)
}

pub fn trash_sidebar_menu(anchor: (f32, f32)) -> senin_ui::ContextMenu<Command> {
    file_menu(anchor, &[Command::OpenTrash, Command::EmptyTrash])
}

pub fn selection_menu(anchor: (f32, f32)) -> senin_ui::ContextMenu<Command> {
    file_menu(anchor, &[Command::Cut, Command::Copy, Command::Trash])
}

pub fn trash_selection_menu(anchor: (f32, f32)) -> senin_ui::ContextMenu<Command> {
    file_menu(anchor, &[Command::DeletePermanently])
}

fn file_menu(anchor: (f32, f32), items: &[Command]) -> senin_ui::ContextMenu<Command> {
    senin_ui::ContextMenu::new(
        anchor,
        items
            .iter()
            .copied()
            .enumerate()
            .map(|(index, action)| senin_ui::MenuItem {
                action,
                label: action.label().into(),
                icon: match action {
                    Command::Open => "open",
                    Command::Properties => "info",
                    Command::Rename => "rename",
                    Command::Cut => "cut",
                    Command::Copy => "copy",
                    Command::Paste => "paste",
                    Command::Trash | Command::DeletePermanently | Command::EmptyTrash => "trash",
                    Command::OpenTrash => "open",
                    Command::Restore | Command::Refresh => "restart",
                    Command::NewFile => "doc",
                    Command::NewFolder => "folder",
                    Command::Terminal => "term",
                    Command::Wallpaper | Command::ChangeWallpaper | Command::ResetWallpaper => {
                        "photo"
                    }
                    Command::DisplaySettings => "desk",
                    Command::Print => "print",
                },
                image: None,
                shortcut: action.shortcut(),
                enabled: true,
                starts_group: index != 0
                    && match action {
                        Command::ChangeWallpaper
                        | Command::Cut
                        | Command::Rename
                        | Command::Trash
                        | Command::Refresh
                        | Command::DeletePermanently
                        | Command::EmptyTrash => true,
                        Command::Properties => items[index - 1] == Command::Refresh,
                        _ => false,
                    },
            }),
    )
}

pub fn shortcut(key: senin_display::Key, modifiers: senin_display::Modifiers) -> Option<Command> {
    use senin_display::{Key, NamedKey};
    if modifiers.alt || modifiers.logo {
        return None;
    }
    match (key, modifiers.ctrl, modifiers.shift) {
        (Key::Text('c' | 'C'), true, false) => Some(Command::Copy),
        (Key::Text('x' | 'X'), true, false) => Some(Command::Cut),
        (Key::Text('v' | 'V'), true, false) => Some(Command::Paste),
        (Key::Text('n' | 'N'), true, true) => Some(Command::NewFolder),
        (Key::Named(NamedKey::F2), false, false) => Some(Command::Rename),
        (Key::Named(NamedKey::F5), false, false) => Some(Command::Refresh),
        (Key::Named(NamedKey::Delete), false, false) => Some(Command::Trash),
        _ => None,
    }
}

pub fn commands(item: bool) -> &'static [Command] {
    use Command::*;
    if item {
        &[Open, Terminal, Cut, Copy, Paste, Rename, Properties, Trash]
    } else {
        &[NewFile, NewFolder, Terminal, Paste, Refresh, Properties]
    }
}

#[cfg(test)]
mod command_tests {
    use super::{commands, Command};

    #[test]
    fn only_desktop_background_replaces_properties_with_settings() {
        use std::path::Path;
        let dir = Path::new(".");
        for (desktop, path) in [(true, None), (false, None), (true, Some(dir))] {
            let mut menu = super::context_menu(
                (0., 0.),
                path,
                dir,
                Path::new("unused.sock"),
                desktop,
                false,
            );
            let actions: Vec<_> = (0..)
                .map_while(|i| {
                    menu.select_index(i);
                    menu.selected_action()
                })
                .collect();
            let background = desktop && path.is_none();
            assert_eq!(actions.contains(&Command::Properties), !background);
            assert_eq!(actions.contains(&Command::ChangeWallpaper), background);
            assert_eq!(actions.contains(&Command::DisplaySettings), background);
        }
    }

    #[test]
    fn item_menu_keeps_properties_next_to_trash() {
        use Command::*;
        assert!(commands(true).ends_with(&[Rename, Properties, Trash]));
    }
}

impl Command {
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Properties => "Properties",
            Self::Rename => "Rename…",
            Self::Cut => "Cut",
            Self::Copy => "Copy",
            Self::Paste => "Paste",
            Self::Trash => "Move to Trash",
            Self::Restore => "Restore",
            Self::DeletePermanently => "Delete permanently…",
            Self::EmptyTrash => "Empty Trash…",
            Self::OpenTrash => "Open Trash",
            Self::NewFile => "New File…",
            Self::NewFolder => "New Folder…",
            Self::Refresh => "Refresh",
            Self::Terminal => "Open in Terminal",
            Self::Wallpaper => "Set as Wallpaper",
            Self::ResetWallpaper => "Reset Wallpaper",
            Self::ChangeWallpaper => "Change wallpaper",
            Self::DisplaySettings => "Display settings",
            Self::Print => "Print to Default Printer",
        }
    }

    pub fn shortcut(self) -> &'static str {
        match self {
            Self::Open => "Enter",
            Self::Rename => "F2",
            Self::Cut => "Ctrl+X",
            Self::Copy => "Ctrl+C",
            Self::Paste => "Ctrl+V",
            Self::Trash | Self::DeletePermanently => "Delete",
            Self::Refresh => "F5",
            _ => "",
        }
    }
}

pub enum TrashDeletion {
    Items(Vec<PathBuf>),
    All,
}

pub enum Operation {
    Print(PathBuf),
    Wallpaper(Option<PathBuf>),
    Create {
        parent: PathBuf,
        name: String,
        folder: bool,
    },
    Rename {
        source: PathBuf,
        name: String,
    },
    Transfer {
        sources: Vec<PathBuf>,
        directory: PathBuf,
        cut: bool,
    },
    Mark {
        paths: Vec<PathBuf>,
        cut: bool,
    },
    Paste(PathBuf),
    Trash(Vec<PathBuf>),
    Restore(PathBuf),
    Delete(TrashDeletion),
}

/// Item counts refer to the selection, byte counts to the current regular file.
#[derive(Debug, Clone, Copy)]
pub enum Progress<'a> {
    Transfer {
        cut: bool,
    },
    Item {
        path: &'a Path,
        index: usize,
        total: usize,
    },
    Copy {
        path: &'a Path,
        bytes: u64,
        total: u64,
    },
    Failed(&'a Path),
}

type Report<'a> = dyn FnMut(Progress<'_>) + 'a;

/// Guard the data itself and folders whose removal would take it with them.
/// Resolve parent links only. Removing a shortcut must leave its target alone.
fn check_home_sources(home: &Path, paths: &[PathBuf]) -> io::Result<()> {
    let home = fs::canonicalize(home)?;
    let mut previous = None;
    for path in paths {
        let parent = path.parent().ok_or_else(invalid_path)?;
        if previous.as_ref().is_none_or(|(last, _)| *last != parent) {
            previous = Some((parent, fs::canonicalize(parent)?));
        }
        let source = previous
            .as_ref()
            .unwrap()
            .1
            .join(path.file_name().ok_or_else(invalid_path)?);
        if is_essential(&home, &source) {
            return Err(io::Error::other(
                "Files protects this location because it contains settings or app data.",
            ));
        }
    }
    Ok(())
}

pub fn is_essential(home: &Path, source: &Path) -> bool {
    let Ok(relative) = source.strip_prefix(home) else {
        return false;
    };
    if relative.as_os_str().is_empty() {
        return true;
    }
    const TREES: &[&str] = &[
        ".config/senin",
        ".config/dconf",
        ".config/BraveSoftware",
        ".config/chromium",
        ".config/google-chrome",
        ".config/mozilla",
        ".mozilla",
        ".local/share/keyrings",
        ".local/share/senin",
        ".local/state/senin",
        ".local/bin",
        ".local/share/applications",
        ".config/discord",
    ];
    const ROOTS: &[&str] = &[
        ".local/opt",
        ".local/share/Steam",
        ".steam",
        ".cache",
        ".var/app",
        ".config/mimeapps.list",
    ];
    TREES
        .iter()
        .any(|tree| relative.starts_with(tree) || Path::new(tree).starts_with(relative))
        || ROOTS
            .iter()
            .any(|root| Path::new(root).starts_with(relative))
}

fn check_sources(paths: &[PathBuf]) -> io::Result<()> {
    if let Some(home) = env::home_dir() {
        check_home_sources(&home, paths)?;
    }
    Ok(())
}

impl Operation {
    pub fn run(self, socket: &Path) -> io::Result<&'static str> {
        self.run_with_progress(socket, |_| {})
    }

    pub fn run_with_progress(
        self,
        socket: &Path,
        mut report: impl FnMut(Progress<'_>),
    ) -> io::Result<&'static str> {
        // Reject the whole selection before moving even the first item.
        match &self {
            Self::Trash(paths)
            | Self::Mark { paths, cut: true }
            | Self::Transfer {
                sources: paths,
                cut: true,
                ..
            } => check_sources(paths)?,
            Self::Rename { source, .. } => check_sources(std::slice::from_ref(source))?,
            _ => {}
        }
        match self {
            Self::Print(path) => {
                use std::os::unix::fs::OpenOptionsExt;
                let file = fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
                    .open(path)?;
                if !file.metadata()?.is_file() {
                    return Err(io::Error::other("Choose a regular file"));
                }
                let result = std::process::Command::new("/usr/bin/timeout")
                    .args(["30", "/usr/bin/lp", "-t", "Senin Files", "-"])
                    .stdin(file)
                    .output()?;
                if !result.status.success() {
                    return Err(io::Error::other(
                        "Printing failed. Check the default printer in Settings.",
                    ));
                }
                Ok("Sent to the default printer")
            }
            Self::Wallpaper(source) => wallpaper::set(source),
            Self::Create {
                parent,
                name,
                folder,
            } => {
                let path = named(&parent, &name)?;
                if folder {
                    fs::create_dir(path)?;
                    Ok("Folder created")
                } else {
                    fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(path)?;
                    Ok("File created")
                }
            }
            Self::Rename { source, name } => {
                let parent = source.parent().ok_or_else(invalid_path)?;
                let target = named(parent, &name)?;
                if target != source {
                    rename(&source, &target)?;
                }
                Ok("Renamed")
            }
            Self::Transfer {
                mut sources,
                directory,
                cut,
            } => apply_paths(&mut sources, &mut report, |path, report| {
                transfer(path, &directory, cut, report)
            }),
            Self::Mark { paths, cut } => clipboard(socket, |state| {
                write_clipboard(state, &paths, cut)?;
                Ok(if cut {
                    "Cut. Choose a destination and paste."
                } else {
                    "Copied"
                })
            }),
            Self::Paste(directory) => clipboard(socket, |state| {
                let (cut, mut paths) = read_clipboard(state)?;
                if cut {
                    check_sources(&paths)?;
                }
                let count = paths.len();
                report(Progress::Transfer { cut });
                let result = apply_paths(&mut paths, &mut report, |path, report| {
                    transfer(path, &directory, cut, report)
                });
                if cut && paths.len() < count {
                    if paths.is_empty() {
                        fs::remove_file(state)?;
                    } else {
                        write_clipboard(state, &paths, cut)?;
                    }
                }
                result
            }),
            Self::Trash(mut paths) => apply_paths(&mut paths, &mut report, |path, report| {
                trash(path, report).map(|()| "Moved to Trash")
            }),
            Self::Delete(deletion) => delete_from_trash(
                &trash_root().ok_or_else(invalid_path)?,
                deletion,
                &mut report,
            ),
            Self::Restore(source) => {
                report(Progress::Item {
                    path: &source,
                    index: 1,
                    total: 1,
                });
                restore(&source, &mut report)?;
                Ok("Restored")
            }
        }
    }
}

pub fn named(parent: &Path, name: &str) -> io::Result<PathBuf> {
    let name = name.trim();
    if name.contains('/')
        || !matches!(
            Path::new(name).components().next(),
            Some(std::path::Component::Normal(_))
        )
    {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "Enter a valid name",
        ));
    }
    Ok(parent.join(name))
}

pub fn discard_file_selection(socket: &Path) {
    // Keep the lock inode in place while the session is running.
    let _ = fs::remove_file(socket.with_extension("files-clipboard"));
}

pub fn clear_clipboard(socket: &Path) {
    for extension in ["files-clipboard", "files-clipboard-lock"] {
        let _ = fs::remove_file(socket.with_extension(extension));
    }
}

fn clipboard<T>(socket: &Path, access: impl FnOnce(&Path) -> io::Result<T>) -> io::Result<T> {
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(socket.with_extension("files-clipboard-lock"))?;
    flock(&lock, FlockOperation::LockExclusive)?;
    access(&socket.with_extension("files-clipboard"))
}

const MAX_CLIPBOARD: u64 = 1024 * 1024;

fn read_clipboard(state: &Path) -> io::Result<(bool, Vec<PathBuf>)> {
    let mut bytes = Vec::new();
    let file = fs::File::open(state).map_err(|err| {
        if err.kind() == ErrorKind::NotFound {
            io::Error::other("There is no file to paste")
        } else {
            err
        }
    })?;
    file.take(MAX_CLIPBOARD + 1).read_to_end(&mut bytes)?;
    if !(2..=MAX_CLIPBOARD as usize).contains(&bytes.len()) || bytes[0] > 1 {
        return Err(invalid_path());
    }
    let cut = bytes[0] == 1;
    let paths: Vec<PathBuf> = bytes[1..]
        .split(|&byte| byte == 0)
        .map(|path| std::ffi::OsStr::from_bytes(path).into())
        .collect();
    if paths.iter().any(|path| !path.is_absolute()) {
        return Err(invalid_path());
    }
    Ok((cut, paths))
}

// The writer publishes by atomic rename. Never wait for the transfer lock on the UI thread.
fn can_paste(socket: &Path, directory: &Path) -> bool {
    use rustix::fs::{access, Access};
    let state = socket.with_extension("files-clipboard");
    if !fs::symlink_metadata(&state).is_ok_and(|m| m.is_file()) {
        return false;
    }
    let Ok((cut, paths)) = read_clipboard(&state) else {
        return false;
    };
    let Ok(dir) = fs::canonicalize(directory) else {
        return false;
    };
    let writable = Access::WRITE_OK | Access::EXEC_OK;
    if !dir.is_dir() || access(&dir, writable).is_err() {
        return false;
    }
    paths.iter().any(|path| {
        let Ok(meta) = fs::symlink_metadata(path) else {
            return false;
        };
        if meta.is_dir() && fs::canonicalize(path).is_ok_and(|src| dir.starts_with(src)) {
            return false;
        }
        if cut {
            if !path
                .parent()
                .is_some_and(|parent| access(parent, writable).is_ok())
            {
                return false;
            }
        } else if !meta.is_symlink()
            && (!(meta.is_file() || meta.is_dir()) || access(path, Access::READ_OK).is_err())
        {
            return false;
        }
        let Ok(Some(target)) = transfer_target(path, &dir, cut) else {
            return false;
        };
        fs::symlink_metadata(target).is_err_and(|e| e.kind() == ErrorKind::NotFound)
    })
}

fn write_clipboard(state: &Path, paths: &[PathBuf], cut: bool) -> io::Result<()> {
    let mut bytes = vec![u8::from(cut)];
    for (index, path) in paths.iter().enumerate() {
        if index != 0 {
            bytes.push(0);
        }
        bytes.extend(path.as_os_str().as_bytes());
    }
    if bytes.len() < 2 || bytes.len() as u64 > MAX_CLIPBOARD {
        return Err(invalid_path());
    }
    let staging = Temporary::create(state.parent().ok_or_else(invalid_path)?)?;
    let entry = staging.0.join("clipboard");
    fs::write(&entry, bytes)?;
    fs::rename(entry, state)
}

fn apply_paths(
    paths: &mut Vec<PathBuf>,
    report: &mut Report,
    mut action: impl FnMut(&Path, &mut Report) -> io::Result<&'static str>,
) -> io::Result<&'static str> {
    let count = paths.len();
    let mut message = "No items selected";
    let mut failure = None;
    let mut index = 0;
    paths.retain(|path| {
        index += 1;
        report(Progress::Item {
            path,
            index,
            total: count,
        });
        match action(path, report) {
            Ok(status) => {
                message = status;
                false
            }
            Err(error) => {
                if failure.is_none() {
                    report(Progress::Failed(path));
                    failure = Some(error);
                }
                true
            }
        }
    });
    match failure {
        Some(error) if paths.len() < count => Err(io::Error::other(format!(
            "{} of {count} completed. {error}",
            count - paths.len()
        ))),
        Some(error) => Err(error),
        None => Ok(message),
    }
}

fn transfer_target(path: &Path, directory: &Path, cut: bool) -> io::Result<Option<PathBuf>> {
    let filename = path.file_name().ok_or_else(invalid_path)?;
    if directory != fs::canonicalize(path.parent().ok_or_else(invalid_path)?)? {
        return Ok(Some(directory.join(filename)));
    }
    if cut {
        return Ok(None);
    }
    let mut name = path.file_stem().unwrap_or(filename).to_os_string();
    name.push(" copy");
    if let Some(extension) = path.extension() {
        name.push(".");
        name.push(extension);
    }
    Ok(Some(directory.join(name)))
}

fn transfer(
    path: &Path,
    directory: &Path,
    cut: bool,
    report: &mut Report,
) -> io::Result<&'static str> {
    let Some(target) = transfer_target(path, &fs::canonicalize(directory)?, cut)? else {
        return Ok("Already in this folder");
    };
    if cut {
        move_path(path, &target, report)?;
        Ok("Moved")
    } else {
        copy_path(path, &target, report)?;
        Ok("Copied")
    }
}

fn rename(source: &Path, target: &Path) -> io::Result<()> {
    renameat_with(CWD, source, CWD, target, RenameFlags::NOREPLACE).map_err(Into::into)
}

fn move_path(source: &Path, target: &Path, report: &mut Report) -> io::Result<()> {
    match rename(source, target) {
        Err(error) if error.raw_os_error() == Some(libc::EXDEV) => {
            copy_path(source, target, report)?;
            let remove = if fs::symlink_metadata(source)?.is_dir() {
                fs::remove_dir_all(source)
            } else {
                fs::remove_file(source)
            };
            remove.map_err(|error| {
                io::Error::other(format!(
                    "The copy was saved. Could not remove the source: {error}"
                ))
            })
        }
        result => result,
    }
}

fn copy_path(source: &Path, target: &Path, report: &mut Report) -> io::Result<()> {
    let parent = fs::canonicalize(target.parent().ok_or_else(invalid_path)?)?;
    if fs::symlink_metadata(source)?.is_dir() && parent.starts_with(fs::canonicalize(source)?) {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "A folder cannot be copied into itself",
        ));
    }
    let temporary = Temporary::create(&parent)?;
    let staged = temporary.0.join("item");
    copy_tree(source, &staged, report)?;
    rename(
        &staged,
        &parent.join(target.file_name().ok_or_else(invalid_path)?),
    )
}

fn copy_tree(source: &Path, target: &Path, report: &mut Report) -> io::Result<()> {
    let metadata = fs::symlink_metadata(source)?;
    if metadata.is_symlink() {
        symlink(fs::read_link(source)?, target)?;
    } else if metadata.is_dir() {
        fs::create_dir(target)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_tree(&entry.path(), &target.join(entry.file_name()), report)?;
        }
        fs::set_permissions(
            target,
            fs::Permissions::from_mode(metadata.permissions().mode() & 0o777),
        )?;
    } else if metadata.is_file() {
        // Bound each copy so a single large file can report progress. Read
        // through EOF even if the source changes size while being copied.
        const CHUNK: u64 = 4 * 1024 * 1024;
        let total = metadata.len();
        report(Progress::Copy {
            path: source,
            bytes: 0,
            total,
        });
        if total <= CHUNK {
            fs::copy(source, target)?;
        } else {
            let mut input = fs::File::open(source)?;
            let mut output = fs::File::create_new(target)?;
            let mut bytes = 0;
            loop {
                let n = io::copy(&mut (&mut input).take(CHUNK), &mut output)?;
                bytes += n;
                report(Progress::Copy {
                    path: source,
                    bytes,
                    total,
                });
                if n < CHUNK {
                    break;
                }
            }
        }
        fs::set_permissions(
            target,
            fs::Permissions::from_mode(metadata.permissions().mode() & 0o777),
        )?;
    } else {
        return Err(io::Error::new(
            ErrorKind::Unsupported,
            "This file type cannot be copied",
        ));
    }
    Ok(())
}

struct Temporary(PathBuf);

impl Temporary {
    fn create(parent: &Path) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(".senin-transfer-{}-{n}", std::process::id()));
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            }
        }
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn trash_root() -> Option<PathBuf> {
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .map(|home| home.join("Trash"))
}

pub fn trash_directory(root: &Path) -> io::Result<PathBuf> {
    let files = root.join("files");
    for path in [&files, &root.join("info")] {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)?;
    }
    Ok(files)
}

fn trash(source: &Path, report: &mut Report) -> io::Result<()> {
    let filename = source.file_name().ok_or_else(invalid_path)?;
    let parent = fs::canonicalize(source.parent().ok_or_else(invalid_path)?)?;
    let absolute = parent.join(filename);
    let root = trash_root().ok_or_else(invalid_path)?;
    let files = trash_directory(&root)?;
    if absolute.starts_with(fs::canonicalize(&root)?) {
        return Err(io::Error::other("This item is already in Trash"));
    }
    let info = root.join("info");
    let mut escaped = String::new();
    for &byte in absolute.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            escaped.push(char::from(byte));
        } else {
            escaped.push_str(&format!("%{byte:02X}"));
        }
    }
    let date = deletion_date()?;
    for index in 0..10_000 {
        let bytes = filename.as_bytes();
        let mut name = std::ffi::OsString::from_vec(bytes[..bytes.len().min(236)].to_vec());
        if index != 0 {
            name.push(format!(".{index}"));
        }
        let mut record = name.clone();
        record.push(".trashinfo");
        let record = info.join(record);
        let mut file = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&record)
        {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        let target = files.join(name);
        let result = writeln!(file, "[Trash Info]\nPath={escaped}\nDeletionDate={date}")
            .and_then(|_| file.sync_all())
            .and_then(|_| move_path(&absolute, &target, report));
        match result {
            Ok(()) => return Ok(()),
            Err(error) => {
                if !target.exists() || error.kind() == ErrorKind::AlreadyExists {
                    let _ = fs::remove_file(&record);
                }
                if error.kind() != ErrorKind::AlreadyExists {
                    return Err(error);
                }
            }
        }
    }
    Err(io::Error::new(
        ErrorKind::AlreadyExists,
        "Trash has too many items with this name",
    ))
}

fn delete_from_trash(
    root: &Path,
    deletion: TrashDeletion,
    report: &mut Report,
) -> io::Result<&'static str> {
    let files = root.join("files");
    let info = root.join("info");
    // Never follow a redirected Trash directory or use a path from .trashinfo.
    for dir in [root, files.as_path(), info.as_path()] {
        match fs::symlink_metadata(dir) {
            Ok(m) if m.is_dir() => (),
            Ok(_) => return Err(invalid_path()),
            Err(e) if e.kind() == ErrorKind::NotFound && dir == info => (),
            Err(e) if e.kind() == ErrorKind::NotFound && matches!(deletion, TrashDeletion::All) => {
                return Ok("Trash is empty")
            }
            Err(e) => return Err(e),
        }
    }
    let mut paths = match deletion {
        TrashDeletion::Items(paths) => paths,
        TrashDeletion::All => fs::read_dir(&files)?
            .map(|e| e.map(|e| e.path()))
            .collect::<io::Result<Vec<_>>>()?,
    };
    apply_paths(&mut paths, report, |path, _| {
        let name = path.file_name().ok_or_else(invalid_path)?;
        if path != files.join(name) {
            return Err(invalid_path());
        }
        if fs::symlink_metadata(path)?.is_dir() {
            fs::remove_dir_all(path)?;
        } else {
            fs::remove_file(path)?;
        }
        let mut record = name.to_os_string();
        record.push(".trashinfo");
        if let Err(e) = fs::remove_file(info.join(record)) {
            if e.kind() != ErrorKind::NotFound {
                return Err(e);
            }
        }
        Ok("Deleted permanently")
    })
}

fn restore(source: &Path, report: &mut Report) -> io::Result<()> {
    let root = trash_root().ok_or_else(invalid_path)?;
    let files = fs::canonicalize(root.join("files"))?;
    if fs::canonicalize(source.parent().ok_or_else(invalid_path)?)? != files {
        return Err(invalid_path());
    }
    let mut name = source.file_name().ok_or_else(invalid_path)?.to_os_string();
    name.push(".trashinfo");
    let record = root.join("info").join(name);
    let mut metadata = String::new();
    fs::File::open(&record)?
        .take(8193)
        .read_to_string(&mut metadata)?;
    if metadata.len() > 8192 || metadata.lines().next() != Some("[Trash Info]") {
        return Err(io::Error::other("Trash location is missing or invalid"));
    }
    let encoded = metadata
        .lines()
        .find_map(|line| line.strip_prefix("Path="))
        .ok_or_else(invalid_path)?;
    let mut bytes = encoded.bytes();
    let mut decoded = Vec::new();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let high = bytes
                .next()
                .and_then(|byte| (byte as char).to_digit(16))
                .ok_or_else(invalid_path)?;
            let low = bytes
                .next()
                .and_then(|byte| (byte as char).to_digit(16))
                .ok_or_else(invalid_path)?;
            decoded.push((high * 16 + low) as u8);
        } else {
            decoded.push(byte);
        }
    }
    let target = PathBuf::from(std::ffi::OsString::from_vec(decoded));
    if target.file_name().is_none()
        || target
            .components()
            .any(|part| part == std::path::Component::ParentDir)
    {
        return Err(invalid_path());
    }
    let target = if target.is_absolute() {
        target
    } else {
        root.parent().ok_or_else(invalid_path)?.join(target)
    };
    move_path(source, &target, report)?;
    fs::remove_file(record)
}

fn deletion_date() -> io::Result<String> {
    let mut time = std::mem::MaybeUninit::uninit();
    let mut date = [0; 24];
    // Both libc calls write into the local buffers for this thread.
    let size = unsafe {
        let now = libc::time(std::ptr::null_mut());
        if libc::localtime_r(&now, time.as_mut_ptr()).is_null() {
            return Err(io::Error::last_os_error());
        }
        libc::strftime(
            date.as_mut_ptr().cast(),
            date.len(),
            c"%Y-%m-%dT%H:%M:%S".as_ptr(),
            time.as_ptr(),
        )
    };
    if size == 0 {
        return Err(io::Error::other("Could not format the deletion date"));
    }
    Ok(String::from_utf8_lossy(&date[..size]).into_owned())
}

fn invalid_path() -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, "Choose a valid file or folder")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permanent_deletion_is_scoped_to_trash_and_cleans_records() -> io::Result<()> {
        let temp = Temporary::create(&env::temp_dir())?;
        let root = temp.0.join("Trash");
        let files = trash_directory(&root)?;
        let outside = temp.0.join("keep");
        fs::write(&outside, b"keep")?;
        let item = files.join("one");
        let record = root.join("info/one.trashinfo");
        fs::write(&item, b"one")?;
        fs::write(&record, b"record")?;
        fs::create_dir(files.join(".hidden"))?;
        fs::write(files.join(".hidden/two"), b"two")?;
        symlink(&outside, files.join("link"))?;
        assert!(delete_from_trash(
            &root,
            TrashDeletion::Items(vec![outside.clone()]),
            &mut |_| {}
        )
        .is_err());
        delete_from_trash(&root, TrashDeletion::Items(vec![item.clone()]), &mut |_| {})?;
        assert!(!item.exists() && !record.exists() && files.join(".hidden/two").exists());
        let mut counts = Vec::new();
        delete_from_trash(&root, TrashDeletion::All, &mut |event| {
            if let Progress::Item { index, total, .. } = event {
                counts.push((index, total));
            }
        })?;
        assert_eq!(counts, [(1, 2), (2, 2)]);
        assert_eq!(fs::read_dir(&files)?.count(), 0);
        assert!(outside.exists());
        fs::remove_dir(&files)?;
        symlink(&temp.0, &files)?;
        assert!(delete_from_trash(&root, TrashDeletion::All, &mut |_| {}).is_err());
        assert!(outside.exists());
        Ok(())
    }

    #[test]
    fn transfer_reports_large_file_bytes_and_partial_failure() -> io::Result<()> {
        let temp = Temporary::create(&env::temp_dir())?;
        let source = temp.0.join("large");
        let target = temp.0.join("dest");
        fs::create_dir(&target)?;
        let size = 5 * 1024 * 1024;
        fs::File::create(&source)?.set_len(size)?;
        let missing = temp.0.join("missing");
        let mut bytes = vec![];
        let mut failed = false;
        let error = Operation::Transfer {
            sources: vec![source, missing.clone()],
            directory: target.clone(),
            cut: false,
        }
        .run_with_progress(&temp.0, |event| match event {
            Progress::Copy {
                bytes: n, total, ..
            } => {
                assert_eq!(total, size);
                bytes.push(n);
            }
            Progress::Failed(path) => failed = path == missing,
            _ => {}
        })
        .unwrap_err();
        assert_eq!(bytes, [0, 4 * 1024 * 1024, size]);
        assert!(failed && error.to_string().contains("1 of 2 completed"));
        assert_eq!(fs::metadata(target.join("large"))?.len(), size);
        Ok(())
    }

    #[test]
    fn names_stay_inside_the_destination() {
        for invalid in ["", ".", "..", "../outside", "/absolute", "subfolder/child"] {
            assert_eq!(
                named(Path::new("/unused"), invalid).unwrap_err().kind(),
                ErrorKind::InvalidInput
            );
        }
    }

    #[test]
    fn paste_only_appears_for_a_usable_file_clipboard() -> io::Result<()> {
        let workspace = Temporary::create(&env::temp_dir())?;
        let root = &workspace.0;
        let socket = root.join("senin.sock");
        let state = socket.with_extension("files-clipboard");
        let source = root.join("file");
        let folder = root.join("folder");
        fs::create_dir(&folder)?;
        fs::write(&source, "test")?;
        let has_paste = |path: Option<&Path>, desktop| {
            let mut menu = context_menu((0., 0.), path, root, &socket, desktop, false);
            (0..12).any(|i| {
                menu.select_index(i);
                menu.selected_action() == Some(Command::Paste)
            })
        };
        for desktop in [false, true] {
            assert!(!has_paste(None, desktop));
            fs::write(&state, b"invalid")?;
            assert!(!has_paste(Some(&folder), desktop));
            write_clipboard(&state, std::slice::from_ref(&source), true)?;
            assert!(!has_paste(None, desktop));
            assert!(has_paste(Some(&folder), desktop));
            write_clipboard(&state, std::slice::from_ref(&source), false)?;
            assert!(has_paste(None, desktop));
            write_clipboard(&state, std::slice::from_ref(&folder), false)?;
            assert!(!has_paste(Some(&folder), desktop));
            discard_file_selection(&socket);
        }
        write_clipboard(&state, std::slice::from_ref(&source), false)?;
        fs::remove_file(source)?;
        assert!(!has_paste(None, false));
        Ok(())
    }

    #[test]
    fn cut_and_paste_never_overwrite_an_existing_file() -> io::Result<()> {
        let workspace = Temporary::create(&env::temp_dir())?;
        let socket = workspace.0.join("senin.sock");
        let source = workspace.0.join("test.txt");
        let folder = workspace.0.join("folder");
        let target = folder.join("test.txt");
        fs::create_dir(&folder)?;
        fs::write(&source, "original")?;
        fs::write(&target, "existing")?;
        Operation::Mark {
            paths: vec![source.clone()],
            cut: true,
        }
        .run(&socket)?;
        assert_eq!(
            Operation::Paste(folder.clone())
                .run(&socket)
                .unwrap_err()
                .kind(),
            ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_to_string(&source)?, "original");
        assert_eq!(fs::read_to_string(&target)?, "existing");
        assert!(!can_paste(&socket, &folder));
        fs::remove_file(&target)?;
        assert!(can_paste(&socket, &folder));
        Operation::Paste(folder.clone()).run(&socket)?;
        assert!(!can_paste(&socket, &folder));
        assert_eq!(fs::read_to_string(&target)?, "original");
        assert!(!source.exists());
        Ok(())
    }

    #[test]
    fn folder_copies_reject_a_destination_inside_the_source() -> io::Result<()> {
        let workspace = Temporary::create(&env::temp_dir())?;
        let source = workspace.0.join("parent");
        let child = source.join("child");
        fs::create_dir_all(&child)?;
        assert_eq!(
            copy_path(&source, &child.join("parent"), &mut |_| {})
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidInput
        );
        assert_eq!(fs::read_dir(child)?.count(), 0);
        Ok(())
    }
}
