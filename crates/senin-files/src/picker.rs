//! Open/save modes share the ordinary Files window and its directory worker.
//! The caller receives NUL-separated paths only after an explicit selection.
use super::*;
use std::ffi::{OsStr, OsString};

#[derive(Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Browse,
    Picture,
    Open,
    Folder,
    Save,
}

#[derive(Default)]
pub(super) struct Picker {
    pub mode: Mode,
    pub chosen: Vec<PathBuf>,
    pub multiple: bool,
    pub loading: bool,
    pub filter: bool,
    pub document: bool,
    media: bool,
    patterns: Vec<String>,
    pub name: String,
    pub editing: bool,
    pub field: senin_ui::TextInput,
    pub overwrite: Option<PathBuf>,
    batch: Option<usize>,
}

impl Picker {
    pub fn parse(arg: Option<&OsStr>, args: &mut impl Iterator<Item = OsString>) -> Self {
        let mut p = Self::default();
        p.mode = match arg.and_then(OsStr::to_str) {
            Some("--pick-image") => Mode::Picture,
            Some("--pick-media") => {
                p.media = true;
                p.filter = true;
                Mode::Open
            }
            Some("--pick-file" | "--pick-files") => {
                p.patterns = env::var("SENIN_PICK_FILTERS")
                    .unwrap_or_default()
                    .lines()
                    .map(|s| s.to_ascii_lowercase())
                    .filter(|s| !matches!(s.as_str(), "*" | "*.*" | "application/octet-stream"))
                    .collect();
                p.filter = !p.patterns.is_empty();
                Mode::Open
            }
            Some("--pick-folder" | "--pick-folders") => Mode::Folder,
            Some("--save-folder") => {
                p.batch = args.next().and_then(|n| n.to_str()?.parse().ok());
                Mode::Folder
            }
            Some("--save-file" | "--save-document") => {
                p.document = arg == Some(OsStr::new("--save-document"));
                p.name = args
                    .next()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                p.editing = true;
                p.field = senin_ui::TextInput::bytes(255);
                p.field.select_all();
                Mode::Save
            }
            _ => Mode::Browse,
        };
        p.multiple = matches!(
            arg.and_then(OsStr::to_str),
            Some("--pick-files" | "--pick-folders")
        );
        p
    }
    pub fn active(&self) -> bool {
        self.mode != Mode::Browse
    }
    pub fn title(&self) -> &'static str {
        match self.mode {
            Mode::Picture => "Choose picture",
            Mode::Open if self.media => "Open media",
            Mode::Open if self.multiple => "Open files",
            Mode::Open => "Open file",
            Mode::Folder if self.batch.is_some() => "Save files",
            Mode::Folder if self.multiple => "Select folders",
            Mode::Folder => "Select folder",
            Mode::Save => "Save as",
            Mode::Browse => "Files",
        }
    }
    pub fn accepts(&self, path: &Path) -> bool {
        match self.mode {
            Mode::Folder => false,
            Mode::Picture => senin_files::wallpaper::supported(path),
            Mode::Open if self.filter && self.media => senin_files::media_kind(path).is_some(),
            Mode::Open if self.filter => {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_lowercase();
                let ext = path
                    .extension()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_lowercase();
                self.patterns.iter().any(|s| match s.as_str() {
                    "image/*" => matches!(
                        ext.as_str(),
                        "jpeg"
                            | "jpg"
                            | "png"
                            | "webp"
                            | "gif"
                            | "bmp"
                            | "avif"
                            | "svg"
                            | "heic"
                            | "tiff"
                    ),
                    "audio/*" => matches!(
                        ext.as_str(),
                        "mp3"
                            | "wav"
                            | "flac"
                            | "aac"
                            | "m4a"
                            | "oga"
                            | "ogg"
                            | "opus"
                            | "wma"
                            | "aiff"
                            | "aif"
                    ),
                    "video/*" => {
                        matches!(ext.as_str(), "webm" | "mp4" | "avi" | "mov" | "mkv" | "m4v")
                    }
                    "image/jpeg" => matches!(ext.as_str(), "jpg" | "jpeg"),
                    "text/plain" => ext == "txt",
                    _ if s.contains('/') => s.ends_with(&format!("/{ext}")),
                    _ => std::ffi::CString::new(s.as_str())
                        .ok()
                        .zip(std::ffi::CString::new(name.as_str()).ok())
                        .is_some_and(|(pat, value)| unsafe {
                            libc::fnmatch(pat.as_ptr(), value.as_ptr(), 0) == 0
                        }),
                })
            }
            _ => true,
        }
    }
}

impl Files {
    pub(super) fn pick_entry(&mut self, i: usize, double: bool) {
        if self.picker.loading {
            return;
        }
        let Some(e) = self.entries.get(i) else { return };
        if e.folder && double {
            self.show(e.path.clone());
            return;
        }
        self.status = None;
        if self.picker.multiple {
            if e.folder && self.picker.mode != Mode::Folder {
                return;
            }
            if double && !e.folder {
                self.choose();
                return;
            }
            if let Some(idx) = self.selection.iter().position(|p| p == &e.path) {
                self.selection.remove(idx);
            } else if self.selection.len() < 256 {
                self.selection.push(e.path.clone());
            } else {
                self.status = Some("Select up to 256 files".into());
            }
        } else if self.picker.mode == Mode::Save && !e.folder {
            self.picker.name = e.name.clone();
            self.picker.field.select_all();
            if double {
                self.choose();
            }
        } else if double {
            self.open_entry(i);
        }
    }

    pub(super) fn accept(&mut self, paths: Vec<PathBuf>) {
        self.picker.chosen = paths;
        self.finished = true;
    }

    pub(super) fn choose(&mut self) {
        if self.picker.loading {
            return;
        }
        if self.picker.multiple && !self.selection.is_empty() {
            let paths = self.selection.clone();
            if paths.iter().all(|p| {
                if self.picker.mode == Mode::Folder {
                    p.is_dir()
                } else {
                    p.is_file()
                }
            }) {
                self.accept(paths);
            } else {
                self.status = Some("Selection is no longer available".into());
            }
            return;
        }
        let entry = self.selected.and_then(|i| self.entries.get(i));
        match self.picker.mode {
            Mode::Folder => {
                let path = entry.map_or_else(|| self.directory().clone(), |e| e.path.clone());
                if path.is_dir() {
                    self.accept(vec![path]);
                }
            }
            Mode::Save => {
                if let Some(e) = entry.filter(|e| e.folder && !self.picker.editing) {
                    self.show(e.path.clone());
                    return;
                }
                let name = OsStr::new(&self.picker.name);
                if Path::new(name).file_name() != Some(name)
                    || name.len() > 255
                    || self.picker.name.chars().any(char::is_control)
                {
                    self.status = Some("Enter a valid filename".into());
                    return;
                }
                let path = self.directory().join(name);
                if path.is_dir() {
                    self.show(path);
                    return;
                }
                if path.symlink_metadata().is_ok() && self.picker.overwrite.as_ref() != Some(&path)
                {
                    self.picker.overwrite = Some(path);
                    self.status = Some("File exists".into());
                    return;
                }
                self.accept(vec![path]);
            }
            _ => {
                if let Some(i) = self.selected {
                    self.open_entry(i);
                }
            }
        }
    }

    pub(super) fn picker_key(
        &mut self,
        key: Key,
        mods: Modifiers,
        stream: &mut UnixStream,
    ) -> bool {
        if matches!(key, Key::Named(NamedKey::Enter)) {
            if self.picker.mode == Mode::Folder
                && self.selected.is_some()
                && self.selection.is_empty()
            {
                self.open_entry(self.selected.unwrap());
            } else if self.picker.multiple && self.selection.is_empty() && self.selected.is_none() {
                return true;
            } else {
                self.choose();
            }
            return true;
        }
        if self.picker.multiple && key == Key::Text(' ') {
            if let Some(i) = self.selected {
                self.pick_entry(i, false);
            }
            return true;
        }
        if self.picker.mode == Mode::Save && mods.ctrl && matches!(key, Key::Text('a' | 'A')) {
            self.picker.editing = true;
        }
        if !self.picker.editing {
            return false;
        }
        if !matches!(
            key,
            Key::Text(_)
                | Key::Named(
                    NamedKey::Left
                        | NamedKey::Right
                        | NamedKey::Home
                        | NamedKey::End
                        | NamedKey::Backspace
                        | NamedKey::Delete
                )
        ) {
            return false;
        }
        if key != Key::Text('/')
            && self
                .picker
                .field
                .key(&mut self.picker.name, key, mods, stream)
        {
            self.picker.overwrite = None;
            self.status = None;
        }
        true
    }

    pub(super) fn paint_picker(&self, view: &mut View<'_, '_>, side: f32, w: f32, h: f32) {
        let p = &self.picker;
        let selected = self.selected.and_then(|i| self.entries.get(i));
        let folder = selected.is_some_and(|e| e.folder);
        let enabled = !p.loading
            && match p.mode {
                Mode::Save => !p.name.is_empty() || folder,
                Mode::Folder => true,
                _ if p.multiple => !self.selection.is_empty() || folder,
                _ => selected.is_some(),
            };
        let label = match p.mode {
            Mode::Folder if p.batch.is_some() => "Save",
            Mode::Folder => "Select",
            Mode::Save if p.overwrite.is_some() => "Replace",
            Mode::Save if !folder || p.editing => "Save",
            _ => "Open",
        };
        let y = h - 39.;
        view.canvas
            .fill(Area::new(side, h - 48., w - side, 1.), 0., LINE);
        let mut left = side + 14.;
        if (p.media || !p.patterns.is_empty()) && w - side > 400. {
            view.button(
                Area::new(left, y, 100., 30.),
                if !p.filter {
                    "All files"
                } else if p.media {
                    "Media"
                } else {
                    "Matching"
                },
                Action::Filter,
                p.filter,
                true,
            );
            left += 112.;
        }
        if p.mode == Mode::Save {
            if let Some(status) = &self.status {
                view.canvas.text(
                    Area::new(left, y, 105., 30.),
                    status,
                    12.,
                    TEAL,
                    true,
                    false,
                );
                left += 110.;
            }
            let area = Area::new(left, y, (w - left - 196.).max(1.), 30.);
            view.canvas.fill(area, 8., WELL);
            p.field.paint(
                &mut view.canvas,
                area.inset(6.),
                &p.name,
                "File name",
                13.,
                p.editing && self.input.is_none(),
            );
            view.targets.push((area, Action::EditSaveName));
        } else {
            let info = if let Some(count) = p.batch {
                format!("Save {count} files here")
            } else if p.multiple && !self.selection.is_empty() {
                format!("{} selected", self.selection.len())
            } else if p.multiple && p.mode == Mode::Open {
                "Click files to select".into()
            } else if let Some(e) = selected {
                e.name.clone()
            } else {
                match p.mode {
                    Mode::Picture => "JPEG or PNG",
                    Mode::Folder => "Current folder",
                    _ => "Choose a file",
                }
                .into()
            };
            view.canvas.text(
                Area::new(left, y, (w - left - 198.).max(0.), 30.),
                self.status.as_deref().unwrap_or(&info),
                12.,
                MUTED,
                false,
                false,
            );
        }
        view.button(
            Area::new(w - 176., y, 76., 30.),
            "Cancel",
            Action::CancelPicker,
            false,
            true,
        );
        view.button(
            Area::new(w - 92., y, 80., 30.),
            label,
            Action::Choose,
            enabled,
            enabled,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn picker(args: &[&str]) -> Picker {
        let mut args = args.iter().map(OsString::from);
        let mode = args.next();
        Picker::parse(mode.as_deref(), &mut args)
    }

    #[test]
    fn supported_images_only() {
        let p = picker(&["--pick-image"]);
        for image in ["a.JPG", "photo.PNG", "a.Jpeg"] {
            assert!(p.accepts(Path::new(image)));
        }
        assert!(!p.accepts(Path::new("not.jpg.txt")));
        assert!(!p.accepts(Path::new("clip.mp4")));
    }

    #[test]
    fn native_modes_keep_portal_output_unchanged() {
        let mut p = picker(&["--pick-media"]);
        assert!(p.accepts(Path::new("IMG.TIF")));
        assert!(p.accepts(Path::new("clip.mkv")));
        assert!(p.accepts(Path::new("track.mp3")));
        assert!(p.accepts(Path::new("track.ogg")));
        assert!(p.accepts(Path::new("track.wav")));
        assert!(!p.accepts(Path::new("notes.txt")));
        p.filter = false;
        assert!(p.accepts(Path::new("notes.txt")));
        assert!(picker(&["--save-document", "note.txt"]).document);
        assert!(!picker(&["--save-file", "note.txt"]).document);
    }

    #[test]
    fn portal_filters() {
        let mut p = Picker {
            mode: Mode::Open,
            patterns: vec!["*.txt".into(), "image/*".into()],
            filter: true,
            ..Default::default()
        };
        assert!(p.accepts(Path::new("test.TXT")));
        assert!(p.accepts(Path::new("image.png")));
        assert!(!p.accepts(Path::new("file.pdf")));
        p.filter = false;
        assert!(p.accepts(Path::new("file.pdf")));
        assert!(!picker(&["--pick-folder"]).accepts(Path::new("file.pdf")));
        assert!(picker(&["--pick-files"]).multiple);
        assert_eq!(
            picker(&["--save-file", "hello world.html"]).name,
            "hello world.html"
        );
    }
}
