use super::{Action, Message, View};
use senin_display::{Key, Modifiers, NamedKey, Setting, Settings};
use senin_files::icons::{FileIcon, IconSize};
use senin_ui::{Area, BG, HEADER_HEIGHT, LINE, MUTED, TEXT};
use std::{
    fs, io,
    os::unix::{fs::MetadataExt, net::UnixStream},
    path::PathBuf,
    sync::{mpsc::Sender, Arc, Weak},
};

pub(super) struct Properties {
    path: PathBuf,
    title: &'static str,
    icon: FileIcon,
    pub(super) size: String,
    // Dropping the dialog cancels the walk and invalidates queued results.
    _scan: Arc<()>,
    modified: i64,
    permissions: String,
    copy_label: &'static str,
}

impl Properties {
    pub fn read(path: PathBuf, updates: Sender<Message>) -> io::Result<Self> {
        let metadata = fs::symlink_metadata(&path)?;
        let title = if metadata.is_dir() {
            "Folder properties"
        } else if metadata.is_symlink() {
            "Symbolic link properties"
        } else {
            "File properties"
        };
        let scan = Arc::new(());
        let size = if metadata.is_dir() {
            let token = Arc::downgrade(&scan);
            let root = path.clone();
            if std::thread::Builder::new()
                .name("folder-size".into())
                .spawn(move || {
                    if let Some(size) = folder_size(root, &token) {
                        let _ = updates.send(Message::FolderSize(token, size));
                    }
                })
                .is_ok()
            {
                "Calculating…".into()
            } else {
                "Unavailable".into()
            }
        } else {
            format_size(metadata.len())
        };
        Ok(Self {
            title,
            icon: FileIcon::for_path(&path, metadata.is_dir()),
            path,
            size,
            _scan: scan,
            modified: metadata.mtime(),
            permissions: format!("{:04o}", metadata.mode() & 0o7777),
            copy_label: "Copy Full Path",
        })
    }

    pub fn key(key: Key, mods: Modifiers) -> Option<Action> {
        match key {
            Key::Named(NamedKey::Escape | NamedKey::Enter) => Some(Action::CloseProperties),
            Key::Text('c' | 'C') if mods.ctrl => Some(Action::CopyPropertyPath),
            _ => None,
        }
    }

    pub fn copy_path(&mut self, stream: &mut UnixStream) {
        self.copy_label = match senin_display::copy_text(stream, &self.path.to_string_lossy()) {
            Ok(()) => "Path Copied",
            Err(_) => "Copy Failed",
        };
    }

    pub fn spoken_focus(&self, settings: Settings) -> String {
        format!(
            "{}. {}. Size {}. Modified {}. Permissions {}.",
            self.title,
            self.path.display(),
            self.size,
            modified_date(self.modified, settings),
            self.permissions
        )
    }

    pub fn paint(&self, view: &mut View<'_, '_>, width: f32, height: f32, settings: Settings) {
        view.targets.clear();
        let c = &mut view.canvas;
        c.dim(110);
        let w = 448_f32.min(width - 24.);
        let x = ((width - w) / 2.).round();
        let value_w = w - 144.;
        let path = self.path.to_string_lossy();
        let rows = 4.;
        // Window controls are painted above the dialog, even at minimum size.
        let available = height - HEADER_HEIGHT - 8.;
        let pad = if available < 280. { 8. } else { 16. };
        let header = 48. + 2. * pad;
        let footer = 36. + 2. * pad;
        let row_h = ((available - header - footer - 4.) / rows).clamp(23., 32.);
        let base = header + 4. + row_h * rows + footer;
        let max_lines = 1 + ((available - base) / 18.) as usize;
        let lines = wrap_path(&path, max_lines.min(3), |s| {
            c.label_width(s, 13.) <= value_w
        });
        let h = base + (lines.len() - 1) as f32 * 18.;
        let y = ((height - h) / 2.).round().max(HEADER_HEIGHT);
        let bounds = Area::new(x, y, w, h);
        c.fill_alpha(Area::new(x - 3., y + 5., w + 6., h + 4.), 18., 0, 60);
        c.fill(bounds, 16., LINE);
        c.fill(bounds.inset(1.), 15., BG);
        c.photo(
            Area::new(x + 20., y + pad, 48., 48.),
            self.icon.image(IconSize::Large).rgba(),
        );
        let name = self
            .path
            .file_name()
            .unwrap_or(self.path.as_os_str())
            .to_string_lossy();
        c.text(
            Area::new(x + 80., y + pad - 1., w - 100., 26.),
            &name,
            17.,
            TEXT,
            true,
            false,
        );
        c.text(
            Area::new(x + 80., y + pad + 24., w - 100., 20.),
            self.title,
            13.,
            MUTED,
            false,
            false,
        );
        c.fill(Area::new(x + 20., y + header, w - 40., 1.), 0., LINE);
        let mut top = y + header + 4.;
        let mut row = |label: &str, value: &str, step: f32| {
            c.text(
                Area::new(x + 20., top, 100., row_h),
                label,
                13.,
                MUTED,
                false,
                false,
            );
            c.text(
                Area::new(x + 124., top, value_w, row_h),
                value,
                13.,
                TEXT,
                false,
                false,
            );
            top += step;
        };
        for (i, line) in lines.iter().enumerate() {
            row(
                if i == 0 { "Location" } else { "" },
                line,
                if i + 1 == lines.len() { row_h } else { 18. },
            );
        }
        row("Size", &self.size, row_h);
        row("Modified", &modified_date(self.modified, settings), row_h);
        row("Permissions", &self.permissions, row_h);
        view.button(
            Area::new(x + 20., y + h - pad - 34., 136., 34.),
            self.copy_label,
            Action::CopyPropertyPath,
            false,
            true,
        );
        view.button(
            Area::new(x + w - 112., y + h - pad - 34., 92., 34.),
            "Close",
            Action::CloseProperties,
            true,
            true,
        );
    }
}

fn folder_size(root: PathBuf, token: &Weak<()>) -> Option<String> {
    measure_folder(root, token, false)
}

pub(super) fn list_size(root: PathBuf, token: &Weak<()>) -> Option<String> {
    // Don't automatically enumerate kernel objects or device nodes.
    if ["/proc", "/sys", "/dev"]
        .iter()
        .any(|base| root.starts_with(base))
    {
        return Some("—".into());
    }
    measure_folder(root, token, true)
}

fn measure_folder(root: PathBuf, token: &Weak<()>, compact: bool) -> Option<String> {
    let mut pending = vec![root];
    let mut seen = std::collections::HashSet::new();
    let mut bytes = 0u64;
    let mut partial = false;
    while let Some(path) = pending.pop() {
        if token.strong_count() == 0 {
            return None;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            partial = true;
            continue;
        };
        if !meta.is_dir() || !seen.insert((meta.dev(), meta.ino())) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&path) else {
            if seen.len() == 1 {
                return Some("Unavailable".into());
            }
            partial = true;
            continue;
        };
        for entry in entries {
            if token.strong_count() == 0 {
                return None;
            }
            // DirEntry::metadata does not follow symbolic links.
            let Ok((entry, meta)) = entry.and_then(|e| e.metadata().map(|m| (e, m))) else {
                partial = true;
                continue;
            };
            if meta.is_dir() {
                pending.push(entry.path());
            } else if meta.is_file() && (meta.nlink() == 1 || seen.insert((meta.dev(), meta.ino())))
            {
                bytes = bytes.saturating_add(meta.len());
            }
        }
    }
    if compact {
        let size = short_size(bytes);
        return Some(if partial { format!("≥ {size}") } else { size });
    }
    let size = format_size(bytes);
    Some(if partial {
        format!("Partial · {size}")
    } else {
        size
    })
}

fn modified_date(timestamp: libc::time_t, settings: Settings) -> String {
    date_parts(timestamp, settings).map_or_else(
        || "Unavailable".into(),
        |(day, time)| format!("{day}, {time}"),
    )
}

pub(super) fn date_parts(timestamp: libc::time_t, settings: Settings) -> Option<(String, String)> {
    let date = match settings.get(Setting::DateFormat) {
        1 => c"%d.%m.%Y",
        2 => c"%d/%m/%Y",
        3 => c"%Y-%m-%d",
        4 => c"%-d %b %Y",
        _ => c"%-m/%-d/%Y",
    };
    let clock = if settings.get(Setting::Clock24Hour) != 0 {
        c"%H:%M"
    } else {
        c"%-I:%M %p"
    };
    let mut time = std::mem::MaybeUninit::uninit();
    // localtime_r initializes our own tm on success, and strftime writes at most buf.len() bytes.
    if unsafe { libc::localtime_r(&timestamp, time.as_mut_ptr()) }.is_null() {
        return None;
    }
    let format = |fmt: &std::ffi::CStr| {
        let mut buf = [0; 32];
        let n = unsafe {
            libc::strftime(
                buf.as_mut_ptr().cast(),
                buf.len(),
                fmt.as_ptr(),
                time.as_ptr(),
            )
        };
        String::from_utf8_lossy(&buf[..n]).into_owned()
    };
    Some((format(date), format(clock)))
}

fn format_size(bytes: u64) -> String {
    let short = short_size(bytes);
    if bytes < 1024 {
        short
    } else {
        format!("{short} ({bytes} bytes)")
    }
}

pub(super) fn short_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

// Prefer breaks between path components. Leave the last line to the canvas
// so it can add an ellipsis when the full path won't fit.
fn wrap_path(mut path: &str, limit: usize, fits: impl Fn(&str) -> bool) -> Vec<&str> {
    let mut lines = Vec::new();
    while lines.len() + 1 < limit && !fits(path) {
        let Some(end) = path
            .char_indices()
            .skip(1)
            .map(|(i, _)| i)
            .take_while(|&i| fits(&path[..i]))
            .last()
        else {
            break;
        };
        let split = path[..end]
            .rfind('/')
            .filter(|&i| i > 0)
            .map_or(end, |i| i + 1);
        lines.push(&path[..split]);
        path = &path[split..];
    }
    lines.push(path);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_paths_wrap_on_folders_and_preserve_unicode() {
        let path = "/home/🎼/résumé.txt";
        let lines = wrap_path(path, 3, |s| s.chars().count() <= 7);
        assert_eq!(lines, ["/home/", "🎼/", "résumé.txt"]);
        assert_eq!(wrap_path(path, 1, |_| false), [path]);
        assert_eq!(wrap_path("abcdef", 2, |s| s.len() <= 3), ["abc", "def"]);
    }

    #[test]
    fn modified_time_uses_desktop_preferences() {
        let mut settings = Settings::default();
        settings.set(Setting::DateFormat, 3);
        settings.set(Setting::Clock24Hour, 1);
        let date = modified_date(1797844564, settings);
        assert!(date.starts_with("2026-12-"));
        assert_eq!(date.len(), "2026-12-21, 12:34".len());
        settings.set(Setting::Clock24Hour, 0);
        let date = modified_date(1797844564, settings);
        assert!(date.ends_with(" AM") || date.ends_with(" PM"));
    }

    #[test]
    fn recursive_size_handles_hidden_files_links_and_cancellation() {
        let root = std::env::temp_dir().join(format!("senin-folder-size-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let token = Arc::new(());
        let scan = Arc::downgrade(&token);
        assert_eq!(folder_size(root.clone(), &scan).unwrap(), "0 B");
        fs::create_dir(root.join("sub")).unwrap();
        fs::write(root.join(".hidden"), b"abc").unwrap();
        fs::write(root.join("sub/file"), b"1234").unwrap();
        fs::hard_link(root.join("sub/file"), root.join("duplicate")).unwrap();
        std::os::unix::fs::symlink(&root, root.join("sub/loop")).unwrap();
        assert_eq!(folder_size(root.clone(), &scan).unwrap(), "7 B");
        assert_eq!(list_size(root.clone(), &scan).unwrap(), "7 B");
        fs::write(root.join("extra"), [0; 2041]).unwrap();
        assert_eq!(list_size(root.clone(), &scan).unwrap(), "2.0 KiB");
        drop(token);
        assert!(list_size(root.clone(), &scan).is_none());
        assert_eq!(folder_size(root.clone(), &scan), None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn file_and_folder_properties() {
        let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let (tx, rx) = std::sync::mpsc::channel();
        let folder = Properties::read(file.parent().unwrap().into(), tx.clone()).unwrap();
        assert_eq!(folder.icon, FileIcon::place("folder"));
        assert_eq!(folder.size, "Calculating…");
        let Ok(Message::FolderSize(token, result)) =
            rx.recv_timeout(std::time::Duration::from_secs(5))
        else {
            panic!("missing size")
        };
        assert!(result.contains("bytes"));
        drop(folder);
        assert_eq!(token.strong_count(), 0);
        let info = Properties::read(file.clone(), tx).unwrap();
        assert_eq!(info.size, format_size(fs::metadata(file).unwrap().len()));
        assert_eq!(format_size(113134), "110.5 KiB (113134 bytes)");
    }
}
