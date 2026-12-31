mod activity;
use activity::Activity;
mod details;
mod disk;
mod mount_dialog;
use mount_dialog::MountDialog;
mod picker;
use picker::{Mode, Picker};
mod preferences;
mod properties;
use properties::Properties;
mod volumes;

use std::{
    env, io,
    os::unix::{ffi::OsStringExt, net::UnixStream, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::{self, Sender},
    thread,
    time::{Duration, Instant},
};

use disk::Entry;
use senin_display::{Configure, Event, Key, Modifiers, NamedKey, DISPLAY_ENV};
use senin_files::{
    icons::{FileIcon, IconSize},
    thumbnails::{Previews, Warm},
    Command as FileCommand, Operation, TrashDeletion,
};
use senin_ui::{
    Area, Canvas, ContextMenu, Fonts, MenuInput, WindowControls, BAR, BG, HEADER_HEIGHT, HOVER,
    LINE, MUTED, SELECT, SIDE, TEAL, TEXT, WELL, WINDOW_GUTTER,
};
use tiny_skia::Pixmap;

fn draw_entry_icon(
    canvas: &mut Canvas<'_>,
    tile: Area,
    entry: &Entry,
    previews: &Previews,
    list: bool,
) {
    let size = if list {
        IconSize::List
    } else {
        IconSize::Large
    };
    let image = previews
        .artwork(&entry.path, entry.folder, entry.media, size)
        .rgba();
    let (cx, cy) = if list {
        (tile.x + 23., tile.y + tile.h / 2.)
    } else {
        (tile.x + tile.w / 2., tile.y + 38.)
    };
    let (w, h) = (image.width() as f32, image.height() as f32);
    canvas.photo(
        Area::new((cx - w / 2.).round(), (cy - h / 2.).round(), w, h),
        image,
    );
}

#[derive(Clone, Copy)]
enum Visit {
    New,
    History(usize),
    Refresh,
}

struct DragStart {
    preview: PathBuf,
    paths: Vec<PathBuf>,
    start: (f32, f32),
    modifiers: Modifiers,
}

struct Marquee {
    start: (f32, f32),
    current: (f32, f32),
    additive: bool,
    base: Vec<PathBuf>,
    active: bool,
}

struct Request {
    id: u64,
    path: PathBuf,
    hidden: bool,
    visit: Visit,
}

enum Message {
    ListSize(std::sync::Weak<()>, usize, String),
    FolderSize(std::sync::Weak<()>, String),
    Volumes(volumes::Storage),
    Password(u64, volumes::Prompt, Sender<volumes::Password>),
    Mounted(u64, io::Result<PathBuf>),
    Directory(
        Request,
        disk::DirectoryWatch,
        io::Result<(Vec<Entry>, Warm)>,
    ),
    OpenFailed(u64, io::Error),
    Display(io::Result<Event>),
    Operation {
        origin: PathBuf,
        refresh: bool,
        retry: Option<Input>,
        result: io::Result<&'static str>,
    },
}

#[derive(Clone, Copy)]
enum MenuAction {
    File(FileCommand),
    ToggleHidden,
}

#[derive(Clone)]
enum Action {
    Choose,
    EditSaveName,
    Filter,
    CancelPicker,
    Open(PathBuf),
    Mount(volumes::Device),
    ConfirmMount,
    CancelMount,
    Back,
    Forward,
    Up,
    Location,
    NewTab,
    Tab(usize),
    CloseTab(usize),
    Search,
    SubmitInput,
    CancelInput,
    ToggleView,
    Entry(usize),
    CloseProperties,
    CopyPropertyPath,
    OpenTrash,
    EmptyTrash,
    DismissActivity,
    ConfirmDeletion,
    CancelDeletion,
}

#[derive(Clone)]
enum Input {
    Search(String),
    Path(String),
    Name {
        parent: PathBuf,
        source: Option<PathBuf>,
        folder: bool,
        value: String,
    },
}

impl Input {
    fn value(&mut self) -> &mut String {
        match self {
            Self::Search(value) | Self::Path(value) | Self::Name { value, .. } => value,
        }
    }
}

struct Files {
    picker: Picker,
    finished: bool,
    settings: senin_display::Settings,
    home: PathBuf,
    storage: volumes::Storage,
    mounting: Option<volumes::Device>,
    mount_dialog: Option<MountDialog>,
    sidebar_scroll: usize,
    tabs: Vec<(Vec<PathBuf>, usize)>,
    active: usize,
    history: Vec<PathBuf>,
    history_index: usize,
    entries: Vec<Entry>,
    thumbnails: Previews,
    selected: Option<usize>,
    selection: Vec<PathBuf>,
    selection_anchor: Option<usize>,
    marquee: Option<Marquee>,
    last_click: Option<(usize, Instant)>,
    sizes: details::FolderSizes,
    list_view: bool,
    hidden: bool,
    columns: usize,
    scroll: usize,
    visible_rows: usize,
    pointer: (f32, f32),
    grid_area: Area,
    targets: Vec<(Area, Action)>,
    input: Option<Input>,
    field: senin_ui::TextInput,
    status: Option<String>,
    request_id: u64,
    reveal: Vec<PathBuf>,
    requests: Sender<Request>,
    updates: Sender<Message>,
    fonts: Fonts,
    config: Option<Configure>,
    frame: Option<Pixmap>,
    properties: Option<Properties>,
    deletion: Option<Deletion>,
    chrome: WindowControls,
    menu_started: Option<Instant>,
    menu: Option<(ContextMenu<MenuAction>, Vec<PathBuf>)>,
    socket: PathBuf,
    busy: bool,
    activity: Option<Activity>,
    drag: Option<DragStart>,
    directory_watch: Option<disk::DirectoryWatch>,
    next_directory_check: Instant,
}

impl Files {
    fn spoken_focus(&self) -> String {
        if self.mount_dialog.is_some() {
            return "Mount drive. Authentication required.".into();
        }
        if let Some(deletion) = &self.deletion {
            return format!(
                "{} {} Escape to cancel.",
                deletion.title(),
                deletion.warning()
            );
        }
        if let Some(properties) = &self.properties {
            return properties.spoken_focus(self.settings);
        }
        if self.input.is_some() {
            return "Text field".into();
        }
        if !self.picker.active() && self.selection.len() > 1 {
            return format!("{} items selected", self.selection.len());
        }
        if let Some((index, entry)) = self
            .selected
            .and_then(|i| self.entries.get(i).map(|entry| (i, entry)))
        {
            let kind = if entry.folder { "Folder" } else { "File" };
            return format!(
                "{kind}. {}. {} of {}",
                entry.name,
                index + 1,
                self.entries.len()
            );
        }
        match self.entries.len() {
            1 => "1 item".into(),
            count => format!("{count} items"),
        }
    }

    fn new(home: PathBuf, socket: PathBuf, updates: Sender<Message>, fonts: Fonts) -> Self {
        let (requests, receiver) = mpsc::channel::<Request>();
        let mount_updates = updates.clone();
        thread::spawn(move || {
            if let Err(error) = volumes::watch(mount_updates) {
                eprintln!("Could not watch mounted volumes: {error}");
            }
        });
        let directory_updates = updates.clone();
        thread::spawn(move || {
            while let Ok(mut request) = receiver.recv() {
                if let Some(newest) = receiver.try_iter().last() {
                    request = newest;
                }
                let watch = disk::DirectoryWatch::open(&request.path);
                let result = disk::list(&request.path, request.hidden).map(|entries| {
                    let warm = Warm::load(entries.iter().map(|e| (e.path.as_path(), e.media)));
                    (entries, warm)
                });
                if directory_updates
                    .send(Message::Directory(request, watch, result))
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            picker: Picker::default(),
            finished: false,
            settings: Default::default(),
            tabs: vec![(vec![], 0)],
            active: 0,
            history: vec![home.clone()],
            home,
            storage: volumes::Storage::default(),
            mounting: None,
            mount_dialog: None,
            sidebar_scroll: 0,
            history_index: 0,
            entries: Vec::new(),
            thumbnails: Previews::default(),
            selected: None,
            selection: Vec::new(),
            selection_anchor: None,
            marquee: None,
            last_click: None,
            sizes: details::FolderSizes::new(updates.clone()),
            list_view: preferences::list_view(),
            hidden: false,
            columns: 1,
            scroll: 0,
            visible_rows: 1,
            pointer: (-1.0, -1.0),
            grid_area: Area::new(0., 0., 0., 0.),
            targets: Vec::new(),
            input: None,
            field: senin_ui::TextInput::bytes(1024),
            status: None,
            request_id: 0,
            reveal: Vec::new(),
            requests,
            updates,
            fonts,
            config: None,
            frame: None,
            properties: None,
            deletion: None,
            chrome: WindowControls::default(),
            menu: None,
            menu_started: None,
            socket,
            busy: false,
            activity: None,
            drag: None,
            directory_watch: None,
            next_directory_check: Instant::now(),
        }
    }

    fn poll_external_directory(&mut self) -> bool {
        if self.busy
            || self.mounting.is_some()
            || self.drag.is_some()
            || self.input.is_some()
            || self.menu.is_some()
            || Instant::now() < self.next_directory_check
        {
            return false;
        }
        self.next_directory_check = Instant::now() + Duration::from_millis(250);
        if self
            .directory_watch
            .as_ref()
            .is_some_and(|watch| watch.changed(self.directory()))
        {
            self.request(self.directory().clone(), Visit::Refresh);
            self.status = None;
            return true;
        }
        false
    }

    fn directory(&self) -> &PathBuf {
        &self.history[self.history_index]
    }

    fn select_single(&mut self, index: usize) {
        let Some(entry) = self.entries.get(index) else {
            return;
        };
        self.selection.clear();
        self.selection.push(entry.path.clone());
        self.selection_anchor = Some(index);
        self.selected = Some(index);
    }

    fn select_range(&mut self, anchor: usize, index: usize) {
        if self.entries.is_empty() {
            return;
        }
        let anchor = anchor.min(self.entries.len() - 1);
        let index = index.min(self.entries.len() - 1);
        let (start, end) = if anchor <= index {
            (anchor, index)
        } else {
            (index, anchor)
        };
        self.selection = self.entries[start..=end]
            .iter()
            .map(|entry| entry.path.clone())
            .collect();
        self.selected = Some(index);
    }

    fn select_all(&mut self) {
        if self.picker.loading {
            return;
        }
        if self.picker.active() && !self.picker.multiple {
            return;
        }
        let protect_home = !self.picker.active() && self.directory() == &self.home;
        let mut paths: Vec<PathBuf> = self
            .entries
            .iter()
            .filter(|entry| !protect_home || !entry.name.starts_with('.'))
            .filter(|entry| {
                !self.picker.active()
                    || (if self.picker.mode == Mode::Folder {
                        entry.folder
                    } else {
                        !entry.folder
                    })
            })
            .map(|entry| entry.path.clone())
            .collect();
        if protect_home && paths.len() < self.entries.len() {
            self.status = Some("Skipped hidden files and folders in Home".into());
        }
        if self.picker.multiple && paths.len() > 256 {
            paths.truncate(256);
            self.status = Some("Select up to 256 files".into());
        }
        self.selection = paths;
        if self.selection.is_empty() {
            self.selected = None;
            self.selection_anchor = None;
        } else {
            let index = self
                .selected
                .filter(|index| {
                    self.entries
                        .get(*index)
                        .is_some_and(|entry| self.selection.iter().any(|path| path == &entry.path))
                })
                .or_else(|| {
                    self.selection
                        .iter()
                        .find_map(|path| self.entries.iter().position(|entry| &entry.path == path))
                })
                .unwrap_or(0);
            self.selected = Some(index);
            self.selection_anchor = Some(index);
        }
    }

    fn press_entry(&mut self, index: usize, modifiers: Modifiers) {
        let Some(path) = self.entries.get(index).map(|entry| entry.path.clone()) else {
            return;
        };
        if self.picker.active() {
            self.selected = Some(index);
            self.drag = Some(DragStart {
                preview: path,
                paths: Vec::new(),
                start: self.pointer,
                modifiers,
            });
            return;
        }
        if modifiers.shift && !modifiers.ctrl {
            let anchor = self.selection_anchor.or(self.selected).unwrap_or(index);
            self.select_range(anchor, index);
            self.selection_anchor = Some(anchor);
            self.last_click = None;
            self.drag = Some(DragStart {
                preview: path,
                paths: self.selection.clone(),
                start: self.pointer,
                modifiers,
            });
        } else if modifiers.ctrl {
            if let Some(position) = self.selection.iter().position(|selected| selected == &path) {
                self.selection.remove(position);
                self.selected = self.selection.last().and_then(|selected| {
                    self.entries
                        .iter()
                        .position(|entry| &entry.path == selected)
                });
            } else {
                self.selection.push(path.clone());
                self.selected = Some(index);
            }
            self.selection_anchor = Some(index);
            self.last_click = None;
            if self.selection.contains(&path) {
                self.drag = Some(DragStart {
                    preview: path,
                    paths: self.selection.clone(),
                    start: self.pointer,
                    modifiers,
                });
            }
        } else {
            if !self.selection.contains(&path) {
                self.selection.clear();
                self.selection.push(path.clone());
                self.selection_anchor = Some(index);
            }
            self.selected = Some(index);
            self.drag = Some(DragStart {
                preview: path,
                paths: self.selection.clone(),
                start: self.pointer,
                modifiers,
            });
        }
    }

    fn begin_marquee(&mut self, modifiers: Modifiers) {
        let additive = modifiers.ctrl;
        let base = if additive {
            self.selection.clone()
        } else {
            self.selection.clear();
            self.selection_anchor = None;
            self.selected = None;
            self.last_click = None;
            Vec::new()
        };
        self.drag = None;
        self.marquee = Some(Marquee {
            start: self.pointer,
            current: self.pointer,
            additive,
            base,
            active: false,
        });
    }

    fn drag_marquee(&mut self) -> bool {
        let Some(marquee) = self.marquee.as_mut() else {
            return false;
        };
        marquee.current = self.pointer;
        if !marquee.active {
            let delta_x = (marquee.current.0 - marquee.start.0).abs();
            let delta_y = (marquee.current.1 - marquee.start.1).abs();
            if delta_x.max(delta_y) < 4.0 {
                return false;
            }
            marquee.active = true;
        }
        let start = marquee.start;
        let current = marquee.current;
        let base = marquee.base.clone();
        let clip = self.grid_area;
        let mut rect = box_area(start, current);
        rect = intersect_area(rect, clip);
        let mut paths = base;
        if rect.w > 0.0 && rect.h > 0.0 {
            for (tile, action) in &self.targets {
                let Action::Entry(index) = action else {
                    continue;
                };
                if !areas_intersect(*tile, rect) {
                    continue;
                }
                let Some(entry) = self.entries.get(*index) else {
                    continue;
                };
                if self.picker.active()
                    && (if self.picker.mode == Mode::Folder {
                        !entry.folder
                    } else {
                        entry.folder
                    })
                {
                    continue;
                }
                if !paths.contains(&entry.path) {
                    paths.push(entry.path.clone());
                }
            }
        }
        if self.picker.multiple && paths.len() > 256 {
            paths.truncate(256);
            self.status = Some("Select up to 256 files".into());
        }
        self.selection = paths;
        self.selected = self
            .selection
            .first()
            .and_then(|path| self.entries.iter().position(|entry| &entry.path == path));
        self.selection_anchor = self.selected;
        self.last_click = None;
        true
    }

    fn finish_marquee(&mut self) {
        if let Some(marquee) = self.marquee.take() {
            if !marquee.active && !marquee.additive {
                self.selection.clear();
                self.selection_anchor = None;
                self.selected = None;
            }
        }
    }

    fn request(&mut self, path: PathBuf, visit: Visit) {
        self.request_listing(path, visit, self.hidden && matches!(visit, Visit::Refresh));
    }

    fn request_listing(&mut self, path: PathBuf, visit: Visit, hidden: bool) {
        self.menu = None;
        self.drag = None;
        self.marquee = None;
        if !matches!(visit, Visit::Refresh) {
            self.selection.clear();
            self.selection_anchor = None;
        }
        if self.picker.active() {
            self.picker.loading = true;
            self.picker.overwrite = None;
        }
        self.directory_watch = None;
        if !matches!(visit, Visit::Refresh) {
            self.properties = None;
        }
        self.sizes.cancel();
        self.reveal.clear();
        self.request_id += 1;
        self.status = None;
        let request = Request {
            id: self.request_id,
            path,
            hidden,
            visit,
        };
        if self.requests.send(request).is_err() {
            self.picker.loading = false;
            self.status = Some("Could not read the folder".into());
        }
    }

    fn show(&mut self, path: PathBuf) {
        if self.directory() != &path {
            self.request(path, Visit::New);
        }
    }

    fn open_entry(&mut self, index: usize) {
        let Some(entry) = self.entries.get(index) else {
            return;
        };
        let path = entry.path.clone();
        if entry.folder {
            self.show(path);
        } else {
            self.open_file(path);
        }
    }

    fn open_file(&mut self, path: PathBuf) {
        if self.picker.active() {
            if self.picker.mode == Mode::Save {
                if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
                    self.picker.name = name.to_string_lossy().into_owned();
                    self.picker.editing = true;
                    self.picker.field.select_all();
                    self.picker.overwrite = None;
                    self.selected = None;
                    self.selection.clear();
                    self.selection_anchor = None;
                    self.show(parent.to_path_buf());
                }
            } else if path.is_absolute() && self.picker.accepts(&path) && path.is_file() {
                self.accept(vec![path]);
            } else {
                self.status = Some("Choose a supported file".into());
            }
            return;
        }
        let id = self.request_id;
        let updates = self.updates.clone();
        self.status = None;
        thread::spawn(move || {
            let result = disk::document_command(&path).and_then(|mut command| command.status());
            let error = match result {
                Ok(status) if status.success() => return,
                Ok(_) => io::Error::other("The application exited unsuccessfully"),
                Err(error) => error,
            };
            let _ = updates.send(Message::OpenFailed(id, error));
        });
    }

    fn step(&mut self, action: Action, stream: &mut UnixStream) {
        match action {
            Action::Choose => self.choose(),
            Action::EditSaveName => {
                self.picker.editing = true;
                self.picker.field.select_all();
                self.input = None;
            }
            Action::Filter => {
                self.picker.filter = !self.picker.filter;
                self.selected = None;
                self.selection.clear();
                self.selection_anchor = None;
                self.request(self.directory().clone(), Visit::Refresh);
            }
            Action::CancelPicker => self.finished = true,
            Action::Tab(i) | Action::CloseTab(i) if i >= self.tabs.len() => (),
            Action::NewTab => {
                self.tabs.push((vec![self.home.clone()], 0));
                self.step(Action::Tab(self.tabs.len() - 1), stream);
            }
            Action::CloseTab(i) if self.tabs.len() > 1 => {
                if i == self.active {
                    self.step(Action::Tab(if i == 0 { 1 } else { i - 1 }), stream);
                }
                self.tabs.remove(i);
                if self.active > i {
                    self.active -= 1;
                }
            }
            Action::CloseTab(_) => self.finished = true,
            Action::Tab(i) => {
                if i != self.active {
                    self.tabs[self.active] =
                        (std::mem::take(&mut self.history), self.history_index);
                    (self.history, self.history_index) = std::mem::take(&mut self.tabs[i]);
                    self.active = i;
                    self.hidden = false;
                    self.entries.clear();
                    self.selected = None;
                    self.selection.clear();
                    self.selection_anchor = None;
                    self.input = None;
                    self.request(self.directory().clone(), Visit::Refresh);
                }
            }
            Action::Search => {
                self.field.reset();
                self.input = Some(Input::Search(String::new()));
            }
            Action::Open(path) => self.show(path),
            Action::Mount(device) => {
                if self.mounting.is_some() {
                    return;
                }
                self.status = Some(format!("Mounting {}…", device.title));
                self.mounting = Some(device.clone());
                let updates = self.updates.clone();
                let request = self.request_id;
                thread::spawn(move || {
                    let result = device.mount(&mut |prompt| {
                        let (reply, password) = mpsc::channel();
                        let _ = updates.send(Message::Password(request, prompt, reply));
                        password.recv_timeout(Duration::from_secs(90)).map_err(
                            |error| match error {
                                mpsc::RecvTimeoutError::Disconnected => {
                                    io::ErrorKind::Interrupted.into()
                                }
                                mpsc::RecvTimeoutError::Timeout => {
                                    io::Error::other("Password prompt expired")
                                }
                            },
                        )
                    });
                    let _ = updates.send(Message::Mounted(request, result));
                });
            }
            Action::ConfirmMount => {
                if let Some(dialog) = &mut self.mount_dialog {
                    dialog.submit();
                }
            }
            Action::CancelMount => self.mount_dialog = None,
            Action::Back if self.history_index > 0 => {
                let index = self.history_index - 1;
                self.request(self.history[index].clone(), Visit::History(index));
            }
            Action::Forward if self.history_index + 1 < self.history.len() => {
                let index = self.history_index + 1;
                self.request(self.history[index].clone(), Visit::History(index));
            }
            Action::Back | Action::Forward => {}
            Action::Up => {
                if let Some(parent) = self.directory().parent() {
                    self.show(parent.to_path_buf());
                }
            }
            Action::Location => {
                self.field.reset();
                self.field.select_all();
                self.input = Some(Input::Path(self.directory().to_string_lossy().into()))
            }

            Action::DismissActivity => self.activity = None,
            Action::OpenTrash => self.open_trash(),
            Action::EmptyTrash => self.file_command(FileCommand::EmptyTrash, Vec::new()),
            Action::CancelDeletion => self.deletion = None,
            Action::ConfirmDeletion => {
                if let Some(deletion) = self.deletion.take() {
                    match deletion {
                        Deletion::Protected(paths) => {
                            self.run_operation(Operation::Trash(paths), true, None)
                        }
                        Deletion::Permanent(items) => {
                            self.perform(Operation::Delete(items), self.showing_trash(), None)
                        }
                    }
                }
            }
            Action::SubmitInput => self.submit_input(),
            Action::CancelInput => self.cancel_input(),
            Action::ToggleView => {
                self.list_view = !self.list_view;
                if let Err(error) = preferences::save_list_view(self.list_view) {
                    self.status = Some(format!("Could not save view: {error}"));
                }
                self.scroll = 0;
            }
            Action::Entry(index) => {
                self.selected = Some(index);
                let double = self.last_click.is_some_and(|(previous, when)| {
                    previous == index && when.elapsed() < Duration::from_millis(380)
                });
                self.last_click = (!double).then(|| (index, Instant::now()));
                if self.picker.active() {
                    self.pick_entry(index, double);
                    return;
                }
                if double {
                    self.open_entry(index);
                }
            }
            Action::CloseProperties => self.properties = None,
            Action::CopyPropertyPath => {
                if let Some(properties) = &mut self.properties {
                    properties.copy_path(stream);
                }
            }
        }
    }

    fn launch_app(&mut self, executable: &str, name: &str, path: &Path) {
        match Command::new(bundled_program(executable)).arg(path).spawn() {
            Ok(mut child) => {
                thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            Err(error) => {
                self.status = Some(format!("Could not open {name}. {error}"));
            }
        }
    }

    fn submit_input(&mut self) {
        match self.input.take() {
            Some(Input::Search(query)) => {
                let q = query.to_lowercase();
                if let Some(i) = self
                    .entries
                    .iter()
                    .position(|e| e.name.to_lowercase().contains(&q))
                {
                    self.select_single(i);
                    self.status = None;
                    self.scroll = i / self.columns.max(1);
                } else {
                    self.status = Some("No matching files".into());
                }
            }
            Some(Input::Path(path)) => {
                let path = PathBuf::from(path.trim());
                let path = if path.is_absolute() {
                    path
                } else {
                    self.directory().join(path)
                };
                if self.picker.active() && path.is_file() {
                    self.open_file(path);
                } else {
                    self.show(path);
                }
            }
            Some(input @ Input::Name { .. }) => {
                let Input::Name {
                    parent,
                    source,
                    folder,
                    value,
                    ..
                } = input.clone()
                else {
                    unreachable!()
                };
                let operation = match source {
                    Some(source) => Operation::Rename {
                        source,
                        name: value,
                    },
                    None => Operation::Create {
                        parent,
                        name: value,
                        folder,
                    },
                };
                self.perform(operation, true, Some(input));
            }
            None => {}
        }
    }

    fn cancel_input(&mut self) {
        self.input = None;
        self.field.reset();
        self.status = None;
    }

    fn key(&mut self, key: Key, mods: Modifiers, stream: &mut UnixStream) {
        if self.busy && matches!(self.input, Some(Input::Name { .. })) {
            return;
        }
        if let Some((menu, _)) = &mut self.menu {
            let action = menu.key(key);
            self.menu_input(action);
            return;
        }
        if mods.ctrl && self.input.is_none() {
            match key {
                Key::Named(NamedKey::Tab) => {
                    return self.step(Action::Tab((self.active + 1) % self.tabs.len()), stream)
                }
                Key::Text('t' | 'T') => return self.step(Action::NewTab, stream),
                Key::Text('w' | 'W') => return self.step(Action::CloseTab(self.active), stream),
                Key::Text('f' | 'F') => return self.step(Action::Search, stream),
                Key::Text('a' | 'A') if !self.picker.active() || self.picker.multiple => {
                    self.select_all();
                    return;
                }
                _ => {}
            }
        }
        if let Some(mut input) = self.input.take() {
            match key {
                Key::Named(NamedKey::Escape) => self.status = None,
                Key::Named(NamedKey::Enter) => {
                    self.input = Some(input);
                    self.submit_input();
                }
                _ => {
                    self.field.key(input.value(), key, mods, stream);
                    self.input = Some(input);
                }
            }
            return;
        }

        if self.picker.active() && self.picker_key(key, mods, stream) {
            return;
        }
        if self.picker.active() && matches!(key, Key::Named(NamedKey::Escape)) {
            self.finished = true;
            return;
        }
        if let Some(command) = senin_files::shortcut(key, mods) {
            if self.picker.active() && !matches!(command, FileCommand::Open | FileCommand::Refresh)
            {
                return;
            }
            let targets = if matches!(
                command,
                FileCommand::Paste
                    | FileCommand::NewFolder
                    | FileCommand::NewFile
                    | FileCommand::Refresh
                    | FileCommand::EmptyTrash
                    | FileCommand::OpenTrash
            ) {
                Vec::new()
            } else {
                self.command_targets()
            };
            self.file_command(command, targets);
            return;
        }

        match key {
            Key::Text('l' | 'L') if mods.ctrl => self.step(Action::Location, stream),
            Key::Text('h' | 'H') if mods.ctrl => self.toggle_hidden(),
            Key::Named(NamedKey::Left) if mods.alt => self.step(Action::Back, stream),
            Key::Named(NamedKey::Right) if mods.alt => self.step(Action::Forward, stream),
            Key::Named(NamedKey::Up) if mods.alt => self.step(Action::Up, stream),
            Key::Named(NamedKey::Enter) => {
                if let Some(index) = self.selected {
                    self.open_entry(index);
                }
            }
            Key::Named(NamedKey::Right | NamedKey::Left | NamedKey::Down | NamedKey::Up)
                if !self.entries.is_empty() =>
            {
                let index = self
                    .selected
                    .map_or(0, |current| match key {
                        Key::Named(NamedKey::Right) => current + 1,
                        Key::Named(NamedKey::Left) => current.saturating_sub(1),
                        Key::Named(NamedKey::Down) => current + self.columns,
                        _ => current.saturating_sub(self.columns),
                    })
                    .min(self.entries.len() - 1);
                if self.picker.active() {
                    self.selected = Some(index);
                } else {
                    self.select_single(index);
                }
                let row = index / self.columns;
                if row < self.scroll {
                    self.scroll = row;
                }
                if row >= self.scroll + self.visible_rows {
                    self.scroll = row + 1 - self.visible_rows;
                }
            }
            _ => {}
        }
    }

    fn start_name(&mut self, parent: PathBuf, source: Option<PathBuf>, folder: bool) {
        self.status = None;
        let value = source
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.field.reset();
        if source.is_some() {
            self.field.select_all();
            if let Some(index) = source
                .as_ref()
                .and_then(|path| self.entries.iter().position(|entry| &entry.path == path))
            {
                let row = index / self.columns.max(1);
                if row < self.scroll {
                    self.scroll = row;
                } else if row >= self.scroll + self.visible_rows {
                    self.scroll = row + 1 - self.visible_rows.max(1);
                }
            }
        }
        self.input = Some(Input::Name {
            parent,

            source,
            folder,
            value,
        });
    }

    fn open_trash(&mut self) {
        if let Some(root) = senin_files::trash_root() {
            match senin_files::trash_directory(&root) {
                Ok(files) => self.show(files),
                Err(error) => self.status = Some(error.to_string()),
            }
        }
    }

    fn command_targets(&self) -> Vec<PathBuf> {
        if !self.picker.active() {
            return self.selection.clone();
        }
        self.selected
            .and_then(|index| self.entries.get(index))
            .map(|entry| vec![entry.path.clone()])
            .unwrap_or_default()
    }

    fn file_command(&mut self, command: FileCommand, targets: Vec<PathBuf>) {
        if command == FileCommand::OpenTrash {
            self.open_trash();
            return;
        }
        if command == FileCommand::EmptyTrash {
            if !self.busy && !self.picker.active() {
                self.deletion = Some(Deletion::Permanent(TrashDeletion::All));
            }
            return;
        }
        if self.showing_trash()
            && matches!(command, FileCommand::Trash | FileCommand::DeletePermanently)
        {
            if !self.busy && !self.picker.active() && !targets.is_empty() {
                self.deletion = Some(Deletion::Permanent(TrashDeletion::Items(targets)));
            }
            return;
        }
        if self.showing_trash()
            && !matches!(
                command,
                FileCommand::Open | FileCommand::Restore | FileCommand::Refresh | FileCommand::Copy
            )
        {
            return;
        }
        let directory = self.directory().clone();
        let target = if targets.len() > 1 {
            self.selected
                .and_then(|index| self.entries.get(index))
                .map(|entry| entry.path.clone())
        } else {
            targets.first().cloned()
        };
        match command {
            FileCommand::Properties => self.show_properties(target.unwrap_or(directory)),
            FileCommand::Print => {
                if let Some(path) = target {
                    self.perform(Operation::Print(path), false, None);
                }
            }
            FileCommand::Wallpaper => {
                if let Some(path) = target {
                    self.perform(Operation::Wallpaper(path), false, None);
                }
            }
            FileCommand::Open => {
                if let Some(path) = target {
                    if path.is_dir() {
                        self.show(path);
                    } else {
                        self.open_file(path);
                    }
                }
            }
            FileCommand::Rename => {
                if let Some(path) = target {
                    self.start_name(directory, Some(path), false);
                }
            }
            FileCommand::NewFile | FileCommand::NewFolder => {
                self.start_name(directory, None, command == FileCommand::NewFolder)
            }
            FileCommand::Cut | FileCommand::Copy if !targets.is_empty() => self.perform(
                Operation::Mark {
                    paths: targets,
                    cut: command == FileCommand::Cut,
                },
                false,
                None,
            ),
            FileCommand::Paste => self.perform(
                Operation::Paste(target.filter(|path| path.is_dir()).unwrap_or(directory)),
                true,
                None,
            ),
            FileCommand::Trash if !targets.is_empty() => {
                self.perform(Operation::Trash(targets), true, None)
            }
            FileCommand::Restore => {
                if let Some(path) = target {
                    self.perform(Operation::Restore(path), true, None);
                }
            }
            FileCommand::Refresh => self.request(directory, Visit::Refresh),
            FileCommand::Terminal => {
                let path = target
                    .as_deref()
                    .filter(|path| path.is_dir())
                    .unwrap_or(&directory);
                self.launch_app("senin-terminal", "Terminal", path);
            }
            _ => {}
        }
    }

    fn show_properties(&mut self, path: PathBuf) {
        match Properties::read(path, self.updates.clone()) {
            Ok(properties) => {
                self.properties = Some(properties);
            }
            Err(error) => self.status = Some(format!("Could not read properties: {error}")),
        }
    }

    fn showing_trash(&self) -> bool {
        senin_files::trash_root().is_some_and(|root| self.directory() == &root.join("files"))
    }

    fn perform(&mut self, operation: Operation, refresh: bool, retry: Option<Input>) {
        if let Operation::Trash(paths) = &operation {
            if paths
                .iter()
                .any(|path| senin_files::is_essential(&self.home, path))
            {
                self.status =
                    Some("Files protects settings and app data. Nothing was moved.".into());
                return;
            }
            if !self.busy
                && paths
                    .iter()
                    .any(|path| protected_home_path(&self.home, path))
            {
                self.deletion = Some(Deletion::Protected(paths.clone()));
                return;
            }
        }
        self.run_operation(operation, refresh, retry);
    }

    fn run_operation(&mut self, operation: Operation, refresh: bool, retry: Option<Input>) {
        if self.busy {
            self.status = Some("A file operation is already in progress".into());
            self.input = retry;
            return;
        }
        self.busy = true;
        let tracker = Activity::start(&operation).map(|activity| {
            let tracker = activity.tracker();
            self.activity = Some(activity);
            tracker
        });
        if retry.is_some() {
            self.input = retry.clone();
        }
        self.status = None;
        let origin = self.directory().clone();
        let updates = self.updates.clone();
        let socket = self.socket.clone();
        thread::spawn(move || {
            let result = match tracker {
                Some(tracker) => {
                    operation.run_with_progress(&socket, |event| tracker.record(event))
                }
                None => operation.run(&socket),
            };
            let _ = updates.send(Message::Operation {
                origin,
                refresh,
                retry,
                result,
            });
        });
    }

    fn rename_visible_entry(&mut self, input: Option<&Input>) {
        let Some(Input::Name {
            source: Some(source),
            value,
            ..
        }) = input
        else {
            return;
        };
        let Some(parent) = source.parent() else {
            return;
        };
        let Ok(path) = senin_files::named(parent, value) else {
            return;
        };
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.path == *source) {
            entry.path = path.clone();
            entry.name = value.trim().to_owned();
        }
        for selected in &mut self.selection {
            if selected == source {
                *selected = path.clone();
            }
        }
        self.last_click = None;
    }

    fn menu_viewport(&self) -> Area {
        let (width, height) = self
            .config
            .map_or((900., 620.), |c| (c.width as f32, c.height as f32));
        Area::new(
            4.0,
            HEADER_HEIGHT,
            width - 8.0,
            height - HEADER_HEIGHT - 4.0,
        )
    }

    fn toggle_hidden(&mut self) {
        self.hidden = !self.hidden;
        self.request(self.directory().clone(), Visit::Refresh);
    }

    fn menu_input(&mut self, input: MenuInput<MenuAction>) {
        match input {
            MenuInput::Activate(MenuAction::ToggleHidden) => self.toggle_hidden(),
            MenuInput::Activate(MenuAction::File(action)) => {
                let targets = self.menu.take().map_or_else(Vec::new, |(_, paths)| paths);
                self.file_command(action, targets);
            }
            MenuInput::Dismiss => self.menu = None,
            _ => {}
        }
    }

    fn target_at(&self, point: (f32, f32)) -> Option<Action> {
        self.targets
            .iter()
            .rev()
            .find(|(area, _)| area.contains(point))
            .map(|(_, action)| action.clone())
    }

    fn open_menu(&mut self, point: (f32, f32)) {
        if self.input.is_some() || point.1 < HEADER_HEIGHT {
            return;
        }
        let hit = self.target_at(point);
        let trash_sidebar = matches!(hit, Some(Action::OpenTrash));
        let target = match hit {
            Some(Action::Entry(index)) => {
                let path = self.entries.get(index).map(|entry| entry.path.clone());
                if let Some(path) = &path {
                    if !self.selection.contains(path) {
                        self.select_single(index);
                    } else {
                        self.selected = Some(index);
                    }
                }
                path
            }
            _ => {
                self.selection.clear();
                self.selection_anchor = None;
                self.selected = None;
                None
            }
        };
        let multi = !self.picker.active() && self.selection.len() > 1;
        let targets = if multi {
            self.selection.clone()
        } else {
            target.clone().into_iter().collect()
        };
        self.last_click = None;
        self.drag = None;
        self.marquee = None;
        self.pointer = point;
        self.menu_started =
            (self.settings.get(senin_display::Setting::ReducedMotion) == 0).then(Instant::now);
        let trash = self.showing_trash();
        let mut menu = if multi {
            if trash {
                senin_files::trash_selection_menu(point)
            } else {
                senin_files::selection_menu(point)
            }
        } else if trash_sidebar && !trash {
            senin_files::trash_sidebar_menu(point)
        } else {
            senin_files::context_menu(
                point,
                target.as_deref(),
                self.directory(),
                &self.socket,
                false,
                trash,
            )
        }
        .map_actions(MenuAction::File);
        if !trash && !trash_sidebar {
            menu.push(senin_ui::MenuItem {
                action: MenuAction::ToggleHidden,
                label: if self.hidden {
                    "Hide hidden files"
                } else {
                    "See all hidden files"
                }
                .into(),
                icon: if self.hidden { "eye-off" } else { "eye" },
                image: None,
                shortcut: "Ctrl+H",
                enabled: true,
                starts_group: true,
            });
        }
        self.menu = Some((menu, targets));
    }

    fn start_drag(
        &self,
        stream: &mut UnixStream,
        path: &Path,
        paths: &[PathBuf],
        start: (f32, f32),
    ) -> io::Result<()> {
        use senin_display::{DRAG_HEIGHT, DRAG_WIDTH};
        let Some((tile, entry)) = self.targets.iter().find_map(|(tile, action)| {
            let Action::Entry(index) = action else {
                return None;
            };
            self.entries
                .get(*index)
                .filter(|entry| entry.path == path)
                .map(|entry| (*tile, entry))
        }) else {
            return Ok(());
        };
        let pixels = Pixmap::new(DRAG_WIDTH, DRAG_HEIGHT).unwrap();
        let mut canvas = Canvas::new(pixels, 1., &self.fonts);
        let width = DRAG_WIDTH as f32;
        draw_entry_icon(
            &mut canvas,
            Area::new(0., 0., width, DRAG_HEIGHT as f32),
            entry,
            &self.thumbnails,
            false,
        );
        for (dy, color) in [(1., 0x080b10), (0., 0xf4f7fb)] {
            canvas.text(
                Area::new(11., 65. + dy, width - 22., 20.),
                &entry.name,
                12.,
                color,
                false,
                true,
            );
        }
        let hotspot = if self.list_view {
            [DRAG_WIDTH as u8 / 2, 38]
        } else {
            let x = start.0 - tile.x + (width - tile.w) / 2.;
            let y = start.1 - tile.y;
            [
                (x.round() as u8).min(DRAG_WIDTH as u8 - 1),
                (y.round() as u8).min(DRAG_HEIGHT as u8 - 1),
            ]
        };
        if paths.is_empty() {
            senin_display::file_drag(stream, &[path.to_path_buf()])?;
        } else {
            senin_display::file_drag(stream, paths)?;
        }
        senin_display::file_drag_preview(stream, path, hotspot, canvas.pixels.data())
    }

    fn frame(&mut self, stream: &mut UnixStream) -> io::Result<()> {
        let Some(config) = self.config else {
            return Ok(());
        };
        let width = config.width as f32;
        let height = config.height as f32;
        let pixmap = self
            .frame
            .take()
            .filter(|frame| frame.width() == config.width && frame.height() == config.height)
            .or_else(|| Pixmap::new(config.width, config.height))
            .ok_or_else(|| io::Error::other("could not allocate file manager frame"))?;
        let mut canvas = Canvas::new(pixmap, 1.0, &self.fonts);
        canvas.appearance(self.settings);
        let mut view = View {
            canvas: &mut canvas,
            targets: Vec::new(),
            pointer: self.pointer,
        };
        self.paint(&mut view, width, height);
        self.sidebar_scroll = self.paint_sidebar(&mut view, sidebar(width), height);
        let compact = self.settings.get(senin_display::Setting::Compact) != 0;
        let mut content_top = HEADER_HEIGHT + 40. + if compact { 2. } else { 8. };
        let side = sidebar(width);
        let content = width - side - 24.0;
        self.columns = if self.list_view {
            1
        } else {
            (content / if compact { 100. } else { 119. })
                .floor()
                .max(1.0) as usize
        };
        let tile_width = content / self.columns as f32;
        let details = self
            .list_view
            .then(|| details::Layout::new(tile_width - 15.));
        let tile_height = if let Some(layout) = &details {
            layout.header(view.canvas, side + 12., content_top, tile_width - 15.);
            content_top += details::HEADER;
            layout.row_height(compact)
        } else if compact {
            98.
        } else {
            109.
        };
        let footer = if self.picker.active() {
            52.
        } else {
            self.activity.as_ref().map_or(32., Activity::height) + 5.
        };
        self.visible_rows = ((height - content_top - footer) / tile_height)
            .floor()
            .max(1.0) as usize;
        self.grid_area = Area::new(
            side + 4.0,
            content_top - 4.0,
            (width - side - 8.0).max(0.0),
            (height - content_top - footer + 4.0).max(0.0),
        );
        // Wait for both the directory listing and the actual window geometry.
        if self.directory_watch.is_some() && !self.reveal.is_empty() {
            let paths = std::mem::take(&mut self.reveal);
            self.selection = self
                .entries
                .iter()
                .filter(|e| paths.contains(&e.path))
                .map(|e| e.path.clone())
                .collect();
            self.selected = self
                .entries
                .iter()
                .position(|e| self.selection.first() == Some(&e.path));
            self.selection_anchor = self.selected;
            if let Some(index) = self.selected {
                self.scroll = (index / self.columns).saturating_sub(self.visible_rows / 2);
            }
        }
        let rows = self.entries.len().div_ceil(self.columns);
        self.scroll = self.scroll.min(rows.saturating_sub(self.visible_rows));
        if self.entries.is_empty() {
            view.canvas.text(
                Area::new(side + 20.0, content_top + 24.0, content, 30.0),
                "This folder is empty",
                15.0,
                MUTED,
                false,
                false,
            );
        }
        let visible = self.visible_rows * self.columns;
        if self.list_view && self.directory_watch.is_some() {
            self.sizes.request(&self.entries, self.scroll, visible);
        } else {
            self.sizes.cancel();
        }
        self.thumbnails.request(
            self.entries
                .iter()
                .skip(self.scroll * self.columns)
                .take(visible)
                .map(|entry| (entry.path.as_path(), entry.media)),
        );
        for (cell, (index, entry)) in self
            .entries
            .iter()
            .enumerate()
            .skip(self.scroll * self.columns)
            .take(visible)
            .enumerate()
        {
            let x = side + 12.0 + (cell % self.columns) as f32 * tile_width;
            let y = content_top + (cell / self.columns) as f32 * tile_height;
            let gap = if self.list_view || compact { 4. } else { 10. };
            let tile = Area::new(x, y, tile_width - 15.0, tile_height - gap);
            let selected = if self.picker.multiple || !self.picker.active() {
                self.selection.contains(&entry.path)
            } else {
                self.selected == Some(index)
            };
            if selected || tile.contains(self.pointer) {
                view.canvas
                    .fill(tile, 12.0, if selected { 0x906c39 } else { LINE });
                view.canvas.fill(
                    tile.inset(1.0),
                    11.0,
                    if selected { 0x363027 } else { WELL },
                );
            }
            draw_entry_icon(view.canvas, tile, entry, &self.thumbnails, self.list_view);
            let editing = match &self.input {
                Some(Input::Name {
                    source: Some(source),
                    value,
                    ..
                }) if source == &entry.path => Some((&self.field, value.as_str())),
                _ => None,
            };
            if let Some(layout) = &details {
                layout.row(view.canvas, tile, entry, self.settings, editing);
            } else {
                let label_y = if compact { 62. } else { 65. };
                let label = Area::new(x + 7.0, y + label_y, tile.w - 14.0, 17.0);
                if let Some((field, value)) = editing {
                    field.paint(view.canvas, label, value, "Name", 13., true);
                } else {
                    view.canvas
                        .text(label, &entry.name, 13.0, TEXT, false, true);
                }
                if !entry.folder {
                    if let Some(size) = &entry.size {
                        view.canvas.text(
                            Area::new(x + 3., y + label_y + 17., tile.w - 6., 15.),
                            size,
                            11.,
                            MUTED,
                            false,
                            true,
                        );
                    }
                }
            }
            view.targets.push((tile, Action::Entry(index)));
        }
        if let Some(marquee) = &self.marquee {
            if marquee.active {
                let rect = intersect_area(box_area(marquee.start, marquee.current), self.grid_area);
                if rect.w > 0.0 && rect.h > 0.0 {
                    view.canvas.fill_alpha(rect, 0.0, 0x579eff, 50);
                    view.canvas.outline_alpha(rect, 0.0, 0x8ec5ff, 255);
                }
            }
        }
        if rows > self.visible_rows {
            let length = height - content_top - footer - 8.;
            let thumb = (length * self.visible_rows as f32 / rows as f32).max(15.0);
            let position =
                (length - thumb) * self.scroll as f32 / (rows - self.visible_rows) as f32;
            view.canvas.fill(
                Area::new(width - 10.0, content_top + position, 4.0, thumb),
                2.0,
                MUTED,
            );
        }
        if let Some(Input::Name {
            value: name,
            folder,
            ..
        }) = self.input.as_ref().filter(|input| {
            !matches!(
                input,
                Input::Name {
                    source: Some(_),
                    ..
                }
            )
        }) {
            let x = (width - 360.0) / 2.0;
            let y = (height - 180.0) / 2.0;
            let modal = Area::new(x, y, 360.0, 180.0);
            view.targets.clear();
            view.canvas
                .fill(Area::new(x + 5.0, y + 8.0, 360.0, 180.0), 16.0, BG);
            view.canvas.fill(modal, 16.0, MUTED);
            view.canvas.fill(modal.inset(1.0), 15.0, BAR);
            view.canvas.text(
                Area::new(x + 20.0, y + 13.0, 320.0, 35.0),
                if *folder { "New folder" } else { "New file" },
                18.0,
                TEXT,
                true,
                false,
            );
            let field = Area::new(x + 20.0, y + 56.0, 320.0, 38.0);
            view.canvas.fill(field, 9.0, TEAL);
            view.canvas.fill(field.inset(1.0), 8.0, BG);
            self.field.paint(
                &mut view.canvas,
                Area::new(x + 32., y + 56., 298., 38.),
                name,
                if *folder { "Folder name" } else { "File name" },
                14.,
                true,
            );
            if let Some(error) = &self.status {
                view.canvas.text(
                    Area::new(x + 20.0, y + 97.0, 320.0, 23.0),
                    error,
                    12.0,
                    0xf0b19f,
                    false,
                    false,
                );
            }
            view.button(
                Area::new(x + 148.0, y + 125.0, 92.0, 34.0),
                "Cancel",
                Action::CancelInput,
                false,
                true,
            );
            view.button(
                Area::new(x + 248.0, y + 125.0, 92.0, 34.0),
                "Create",
                Action::SubmitInput,
                true,
                !name.trim().is_empty(),
            );
        }
        if let Some((menu, _)) = &self.menu {
            let bounds = menu.bounds(Area::new(
                4.0,
                HEADER_HEIGHT,
                width - 8.0,
                height - HEADER_HEIGHT - 4.0,
            ));
            let mut shown = bounds;
            if let Some(start) = self.menu_started {
                let t = (start.elapsed().as_secs_f32() / 0.14).min(1.);
                if t >= 1. {
                    self.menu_started = None;
                }
                shown.y += 7. * (1. - t).powi(3);
            }
            menu.paint(view.canvas, shown);
        }
        if let (Some(dialog), Some(device)) = (&self.mount_dialog, &self.mounting) {
            dialog.paint(&mut view, width, height, &device.title);
        } else if let Some(properties) = &self.properties {
            properties.paint(&mut view, width, height, self.settings);
        } else if let Some(deletion) = &self.deletion {
            view.paint_deletion(width, height, deletion);
        }
        self.targets = view.targets;
        self.chrome.paint(
            canvas.pixels.data_mut(),
            config.width,
            config.height,
            senin_ui::Mark::Files,
            self.settings.get(senin_display::Setting::LightTheme) != 0,
        );
        senin_display::present(stream, config, canvas.pixels.data())?;
        self.frame = Some(canvas.pixels);
        Ok(())
    }

    fn paint(&self, view: &mut View<'_, '_>, w: f32, h: f32) {
        let side = sidebar(w);
        let folder_name = self
            .directory()
            .file_name()
            .map(|name| name.to_string_lossy())
            .unwrap_or_else(|| "/".into());
        let title = if self.showing_trash() {
            "Trash"
        } else if self.directory() == &self.home {
            "Home"
        } else {
            &folder_name
        };

        let c = &mut view.canvas;
        c.fill(Area::new(0., 0., w, h), 0., BG);
        c.fill(Area::new(0., 0., side, h), 0., SIDE);
        c.fill(Area::new(side, 0., 1., h), 0., 0x343537);
        c.text(
            Area::new(45., 0., side - 48., HEADER_HEIGHT),
            self.picker.title(),
            14.,
            TEXT,
            true,
            false,
        );
        let mut plus = side + 12.;
        for (i, a) in senin_ui::tabs(plus, w - WINDOW_GUTTER, self.tabs.len(), self.active, 139.) {
            let path = if i == self.active {
                self.directory()
            } else {
                &self.tabs[i].0[self.tabs[i].1]
            };
            let name = if path == &self.home {
                "Home"
            } else {
                path.file_name().and_then(|x| x.to_str()).unwrap_or("/")
            };
            c.tab(
                a,
                if name == "Home" {
                    "home"
                } else if name == "Documents" {
                    "doc"
                } else {
                    "folder"
                },
                name,
                i == self.active,
                a.contains(self.pointer),
            );
            view.targets.push((a, Action::Tab(i)));
            view.targets.push((
                Area::new(a.x + a.w - 26., a.y, 26., a.h),
                Action::CloseTab(i),
            ));
            plus = a.x + a.w + 5.;
        }
        let a = Area::new(plus, 8., 30., 28.);
        if plus + 30. < w - WINDOW_GUTTER {
            c.icon(plus + 15., HEADER_HEIGHT / 2., 16., "plus", MUTED);
            view.targets.push((a, Action::NewTab));
        }
        let end = w - 12.;
        let middle = HEADER_HEIGHT + 20.;
        for (x, name, action, on, enabled) in [
            (
                side + 12.,
                "left",
                Action::Back,
                false,
                self.history_index > 0,
            ),
            (
                side + 44.,
                "right",
                Action::Forward,
                false,
                self.history_index + 1 < self.history.len(),
            ),
            (
                side + 76.,
                "up",
                Action::Up,
                false,
                self.directory().parent().is_some(),
            ),
            (
                end - 62.,
                "apps",
                Action::ToggleView,
                !self.list_view,
                self.list_view,
            ),
            (
                end - 30.,
                "list",
                Action::ToggleView,
                self.list_view,
                !self.list_view,
            ),
        ] {
            let a = Area::new(x, middle - 15., 30., 30.);
            if on || enabled && a.contains(self.pointer) {
                c.fill(a, 9., HOVER);
            }
            c.icon(
                x + 15.,
                middle,
                16.,
                name,
                if on {
                    TEXT
                } else if enabled {
                    MUTED
                } else {
                    0x595a5c
                },
            );
            if enabled {
                view.targets.push((a, action));
            }
        }
        let sw = (w - side - 360.).clamp(31., 148.);
        let search = Area::new(end - 70. - sw, middle - 15., sw, 30.);
        let path = Area::new(side + 114., middle - 15., search.x - side - 122., 30.);
        for (a, action, symbol) in [
            (
                path,
                Action::Location,
                if title == "Home" { "home" } else { "folder" },
            ),
            (search, Action::Search, "search"),
        ] {
            if a.w <= 0. {
                continue;
            }
            let value = match (&action, &self.input) {
                (Action::Search, Some(Input::Search(s)))
                | (Action::Location, Some(Input::Path(s))) => Some(s),
                _ => None,
            };
            c.fill(a, 10., WELL);
            c.outline_alpha(
                a,
                10.,
                if value.is_some() { TEAL } else { 0xffffff },
                if value.is_some() { 200 } else { 20 },
            );
            c.icon(a.x + 18., middle, 16., symbol, MUTED);
            let label = if matches!(action, Action::Search) {
                format!("Search {title}")
            } else {
                if value.is_none() {
                    let end = a.x + 35. + c.label_width(title, 12.5);
                    if end + 24. < a.x + a.w {
                        c.icon(end + 14., middle, 13., "right", MUTED);
                    }
                }
                title.to_string()
            };
            if a.w > 50. {
                let area = Area::new(a.x + 35., a.y, a.w - 42., a.h);
                if let Some(value) = value {
                    self.field.paint(c, area, value, &label, 12.5, true);
                } else {
                    c.text(area, &label, 12.5, TEXT, false, false);
                }
            }
            view.targets.push((a, action));
        }
        if self.picker.active() {
            self.paint_picker(view, side, w, h);
            return;
        }
        let trash = self.showing_trash();
        if let Some(activity) = &self.activity {
            let height = activity.height();
            let reserve = if trash && !self.busy && w - side > 410. {
                120.
            } else {
                0.
            };
            activity.paint(
                view,
                Area::new(side, h - height, w - side - reserve, height),
                self.settings.get(senin_display::Setting::ReducedMotion) != 0,
            );
            if reserve > 0. {
                view.button(
                    Area::new(w - 123., h - 31., 111., 28.),
                    "Empty Trash",
                    Action::EmptyTrash,
                    false,
                    true,
                );
            }
            return;
        }
        c.fill(Area::new(side, h - 33., w - side, 1.), 0., LINE);
        let count = self.entries.len();
        let mut status = self
            .status
            .clone()
            .or_else(|| self.directory_watch.is_none().then(|| "Loading…".into()))
            .unwrap_or_else(|| format!("{count} item{}", if count == 1 { "" } else { "s" }));
        if self.status.is_none() && self.directory_watch.is_some() {
            if self.selection.len() > 1 {
                status.push_str(&format!("   │   {} items selected", self.selection.len()));
            } else if let Some(e) = self.selected.and_then(|i| self.entries.get(i)) {
                status.push_str(&format!("   │   {}", e.name));
                if let Some(size) = &e.size {
                    status.push_str(&format!(" · {size}"));
                }
            }
        }
        c.text(
            Area::new(
                side + 12.,
                h - 32.,
                w - side - 24. - if self.showing_trash() { 116. } else { 0. },
                32.,
            ),
            &status,
            12.,
            MUTED,
            false,
            false,
        );
        if self.showing_trash() {
            view.button(
                Area::new(w - 123., h - 31., 111., 28.),
                "Empty Trash",
                Action::EmptyTrash,
                false,
                !self.busy,
            );
        }
    }

    fn paint_sidebar(&self, view: &mut View<'_, '_>, side: f32, h: f32) -> usize {
        let mut rows = vec![("Places".to_string(), "", None, false, None)];
        for name in [
            "Home",
            "Desktop",
            "Documents",
            "Downloads",
            "Pictures",
            "Music",
            "Videos",
        ] {
            let path = if name == "Home" {
                self.home.clone()
            } else {
                self.home.join(name)
            };
            let active = &path == self.directory();
            rows.push((name.into(), "", Some(Action::Open(path)), active, None));
        }
        if senin_files::trash_root().is_some() {
            rows.push((
                "Trash".into(),
                "trash",
                Some(Action::OpenTrash),
                self.showing_trash(),
                None,
            ));
        }
        let storage_start = rows.len();
        rows.push(("Storage".into(), "", None, false, None));
        let mounted = volumes::active(&self.storage.mounted, self.directory());
        for path in
            std::iter::once(Path::new("/")).chain(self.storage.mounted.keys().map(PathBuf::as_path))
        {
            let device = self
                .storage
                .devices
                .iter()
                .find(|d| d.mounted.as_deref() == Some(path));
            let (title, active) = if path == Path::new("/") {
                ("File System".into(), self.directory() == path)
            } else {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                (
                    device.map_or_else(|| name.into_owned(), |d| d.title.clone()),
                    mounted.is_some_and(|p| p == path),
                )
            };
            let access = self.storage.mounted.get(path).copied();
            let mounted = path == Path::new("/") || access.is_some();
            let detail = if mounted {
                match volumes::space(path) {
                    Ok(space) => {
                        let available = properties::short_size(space.available);
                        if access == Some(volumes::Access::ReadOnly) {
                            format!("Read-only · {available} free")
                        } else {
                            format!("{available} free")
                        }
                    }
                    Err(_) => {
                        if access == Some(volumes::Access::ReadOnly) {
                            "Read-only · Space unavailable".into()
                        } else {
                            "Space unavailable".into()
                        }
                    }
                }
            } else {
                device.map_or_else(|| path.to_string_lossy().into_owned(), |d| d.detail())
            };
            rows.push((
                title,
                "disk",
                Some(Action::Open(path.into())),
                active,
                Some(detail),
            ));
        }
        for d in self.storage.devices.iter().filter(|d| d.mounted.is_none()) {
            let verb = if self.mounting.as_ref() == Some(d) {
                "Mounting…"
            } else {
                "Mount"
            };
            let detail = format!("{verb} · {}", d.detail());
            rows.push((
                d.title.clone(),
                "disk",
                Some(Action::Mount(d.clone())),
                false,
                Some(detail),
            ));
        }

        // Storage rows have a second line. Scroll by whole rows and allow
        // the last one to be fully visible even in a short picker window.
        let row_height = |i| if i < storage_start { 30. } else { 45. };
        let available = h - HEADER_HEIGHT - 4.;
        let total: f32 = (0..rows.len()).map(row_height).sum();
        let mut offset = 0;
        let mut skipped = 0.;
        while offset < self.sidebar_scroll && total - skipped > available && offset + 1 < rows.len()
        {
            skipped += row_height(offset);
            offset += 1;
        }
        let c = &mut view.canvas;
        if total > available {
            let scale = available / total;
            let top = skipped.min(total - available) * scale;
            c.fill(
                Area::new(side - 5., HEADER_HEIGHT + top, 3., available * scale),
                1.5,
                MUTED,
            );
        }
        let mut y = HEADER_HEIGHT;
        for (i, (name, icon, action, active, detail)) in rows.into_iter().enumerate().skip(offset) {
            if y + row_height(i) > h {
                break;
            }
            if i == storage_start {
                c.fill(Area::new(19., y + 10., side - 38., 1.), 0., 0x343537);
                y += 15.;
            }
            let height = if detail.is_some() { 43. } else { 28. };
            let a = Area::new(8., y, side - 16., height);
            if let Some(action) = action {
                if active || a.contains(self.pointer) {
                    c.fill(a, 9., if active { SELECT } else { HOVER });
                }
                let place = match &action {
                    Action::Open(path) if i < storage_start => Some(FileIcon::for_path(path, true)),
                    Action::OpenTrash => Some(FileIcon::place("user-trash")),
                    _ => None,
                };
                if let Some(place) = place {
                    c.photo(
                        Area::new(14., y + 4., 20., 20.),
                        place.image(IconSize::List).rgba(),
                    );
                } else {
                    c.icon(
                        24.,
                        y + height / 2.,
                        16.,
                        icon,
                        if active { TEAL } else { MUTED },
                    );
                }
                c.text(
                    Area::new(41., y, side - 50., if detail.is_some() { 24. } else { 28. }),
                    &name,
                    12.5,
                    if active { TEAL } else { TEXT },
                    active,
                    false,
                );
                if let Some(detail) = detail {
                    c.text(
                        Area::new(41., y + 21., side - 50., 18.),
                        &detail,
                        11.,
                        MUTED,
                        false,
                        false,
                    );
                }
                view.targets.push((a, action));
            } else {
                c.text(
                    Area::new(18., y, side - 28., 28.),
                    &name,
                    12.,
                    MUTED,
                    false,
                    false,
                );
            }
            y += height + 2.;
        }
        offset
    }

    fn update(&mut self, message: Message, stream: &mut UnixStream) -> io::Result<bool> {
        if let Message::Display(Ok(event)) = &message {
            if let Some(dialog) = &mut self.mount_dialog {
                if dialog.pointer(event) {
                    return Ok(true);
                }
            } else if self.deletion.is_none() && self.properties.is_none() && self.menu.is_none() {
                let target = match event {
                    Event::Button {
                        x,
                        y,
                        pressed: true,
                        ..
                    } => self.target_at((*x as f32, *y as f32)),
                    _ => None,
                };
                let input_hit = self.input.as_ref().is_some_and(|input| {
                    matches!(
                        (input, &target),
                        (Input::Search(_), Some(Action::Search))
                            | (Input::Path(_), Some(Action::Location))
                    )
                });
                let rename_hit = matches!(
                    event,
                    Event::Button {
                        x, y, pressed: true, ..
                    } if self.field.contains(*x as f32, *y as f32)
                );
                if let Some(input) = &mut self.input {
                    if !(self.busy && matches!(input, Input::Name { .. })) {
                        if self.field.pointer(event, input_hit)
                            || (matches!(input, Input::Name { .. })
                                && self.field.pointer_inside(event))
                        {
                            return Ok(true);
                        }
                        if let Event::ClipboardText(value) = event {
                            return Ok(self.field.paste(input.value(), value));
                        }
                    }
                } else if self.picker.mode == Mode::Save {
                    if self
                        .picker
                        .field
                        .pointer(event, matches!(target, Some(Action::EditSaveName)))
                    {
                        self.picker.editing = true;
                        return Ok(true);
                    }
                    if let Event::ClipboardText(value) = event {
                        if self.picker.editing
                            && !value.contains('/')
                            && self.picker.field.paste(&mut self.picker.name, value)
                        {
                            self.picker.overwrite = None;
                            self.status = None;
                            return Ok(true);
                        }
                    }
                }
                if matches!(event, Event::Button { pressed: true, .. })
                    && self.input.as_ref().is_some_and(|input| match input {
                        Input::Search(_) | Input::Path(_) => !input_hit,
                        Input::Name {
                            source: Some(_), ..
                        } if !self.busy => !rename_hit,
                        Input::Name {
                            source: Some(_), ..
                        } => false,
                        Input::Name { source: None, .. } => false,
                    })
                {
                    self.cancel_input();
                }
            }
            let width = self.config.map_or(900.0, |c| c.width as f32);
            let hit = matches!(event,Event::Button{x,y,..}if self.target_at((*x as f32,*y as f32)).is_some());
            let title = Area::new(
                0.,
                0.,
                if hit { 0. } else { width - WINDOW_GUTTER },
                HEADER_HEIGHT,
            );
            if let Some(redraw) = self.chrome.input(stream, event, title, width)? {
                return Ok(redraw);
            }
            if self.deletion.is_some() && self.mount_dialog.is_none() {
                match event {
                    Event::Key {
                        key: Key::Named(NamedKey::Escape),
                        ..
                    } => {
                        self.deletion = None;
                        return Ok(true);
                    }
                    Event::Button { x, y, pressed, .. } => {
                        self.pointer = (*x as f32, *y as f32);
                        if *pressed {
                            if let Some(
                                action @ (Action::CancelDeletion | Action::ConfirmDeletion),
                            ) = self.target_at(self.pointer)
                            {
                                self.step(action, stream);
                            }
                        }
                        return Ok(true);
                    }
                    Event::Key { .. }
                    | Event::FileDrop { .. }
                    | Event::Scroll { .. }
                    | Event::ContextMenu { .. } => return Ok(false),
                    _ => {}
                }
            }
            if self.mount_dialog.is_some() || self.properties.is_some() {
                match event {
                    Event::Key { key, modifiers } => {
                        let action = match &mut self.mount_dialog {
                            Some(dialog) => dialog.key(*key, *modifiers),
                            None => Properties::key(*key, *modifiers),
                        };
                        if let Some(action) = action {
                            self.step(action, stream);
                        }
                        return Ok(true);
                    }
                    Event::Button { x, y, pressed, .. } => {
                        self.pointer = (*x as f32, *y as f32);
                        if *pressed {
                            let hit = self.target_at(self.pointer);
                            // The targets can still belong to the previous frame.
                            match (self.mount_dialog.is_some(), hit) {
                                (
                                    true,
                                    Some(action @ (Action::ConfirmMount | Action::CancelMount)),
                                )
                                | (
                                    false,
                                    Some(
                                        action @ (Action::CloseProperties
                                        | Action::CopyPropertyPath),
                                    ),
                                ) => self.step(action, stream),
                                _ => {}
                            }
                        }
                        return Ok(true);
                    }
                    Event::ContextMenu { .. } | Event::FileDrop { .. } | Event::Scroll { .. } => {
                        return Ok(false)
                    }
                    _ => {}
                }
            }
        }
        match message {
            Message::ListSize(scan, index, size) => {
                if scan.strong_count() == 0 {
                    return Ok(false);
                }
                self.entries[index].size = Some(size);
            }
            Message::FolderSize(scan, size) => {
                if scan.strong_count() == 0 {
                    return Ok(false);
                }
                if let Some(properties) = &mut self.properties {
                    properties.size = size;
                }
            }
            Message::Password(request, prompt, reply) => {
                if request == self.request_id
                    && self
                        .mounting
                        .as_ref()
                        .is_some_and(|d| self.storage.devices.contains(d))
                {
                    self.menu = None;
                    self.drag = None;
                    self.mount_dialog = Some(MountDialog::new(prompt, reply));
                }
            }
            Message::Mounted(request, result) => {
                self.mount_dialog = None;
                self.mounting = None;
                // Don't pull the user back if they navigated elsewhere during authentication.
                if request == self.request_id {
                    match result {
                        Ok(path) => self.show(path),
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                            self.status = None
                        }
                        Err(error) => self.status = Some(error.to_string()),
                    }
                }
            }
            Message::Volumes(storage) => {
                let removed = volumes::active(&self.storage.mounted, self.directory())
                    .is_some_and(|path| !storage.mounted.contains_key(path));
                if removed
                    || self
                        .mounting
                        .as_ref()
                        .is_some_and(|d| !storage.devices.contains(d))
                {
                    self.mount_dialog = None;
                }
                self.storage = storage;
                if removed {
                    self.input = None;
                    self.entries.clear();
                    self.selected = None;
                    self.selection.clear();
                    self.selection_anchor = None;
                    self.request(self.home.clone(), Visit::New);
                }
            }
            Message::Directory(request, watch, result) if request.id == self.request_id => {
                self.picker.loading = false;
                match result {
                    Ok((mut entries, warm)) => {
                        self.thumbnails.warm(warm);
                        if self.picker.active() {
                            entries.retain(|e| e.folder || self.picker.accepts(&e.path));
                            self.picker.overwrite = None;
                        }
                        let selected_path = if matches!(request.visit, Visit::Refresh) {
                            self.selected
                                .and_then(|index| self.entries.get(index))
                                .map(|entry| entry.path.clone())
                        } else {
                            None
                        };
                        match request.visit {
                            Visit::New => {
                                self.history.truncate(self.history_index + 1);
                                self.history.push(request.path);
                                self.history_index += 1;
                            }
                            Visit::History(index) => self.history_index = index,
                            Visit::Refresh => {}
                        }
                        if self.picker.mode == Mode::Save && !self.picker.editing {
                            self.picker.editing = true;
                            self.picker.field.select_all();
                        }
                        self.directory_watch = Some(watch);
                        self.hidden = request.hidden;
                        self.entries = entries;
                        self.selected = selected_path.and_then(|path| {
                            self.entries.iter().position(|entry| entry.path == path)
                        });
                        if self.picker.active() || !matches!(request.visit, Visit::Refresh) {
                            self.selection.clear();
                            self.selection_anchor = None;
                        } else {
                            if !self.selection.is_empty() {
                                let present: std::collections::HashSet<_> = self
                                    .entries
                                    .iter()
                                    .map(|entry| entry.path.as_path())
                                    .collect();
                                self.selection
                                    .retain(|path| present.contains(path.as_path()));
                            }
                            if self.selected.is_none() {
                                self.selected = self.selection.first().and_then(|path| {
                                    self.entries.iter().position(|entry| &entry.path == path)
                                });
                            }
                            self.selection_anchor = self.selected;
                        }
                        self.last_click = None;
                        if !matches!(request.visit, Visit::Refresh) {
                            self.scroll = 0;
                        }
                        let name = self
                            .directory()
                            .file_name()
                            .map_or_else(|| "/".into(), |name| name.to_string_lossy());
                        senin_display::title(stream, &format!("{name} — Senin Files"))?;
                    }
                    Err(error) => self.status = Some(format!("Could not open folder: {error}")),
                }
            }
            Message::OpenFailed(id, error) if id == self.request_id => {
                self.status = Some(format!("Could not open file. {error}"));
            }
            Message::Operation {
                origin,
                refresh,
                retry,
                result,
            } => {
                self.busy = false;
                let tracked = self.activity.as_mut().filter(|a| a.running());
                let reporting = tracked.is_some();
                if let Some(activity) = tracked {
                    activity.finish(&result);
                }
                if self.directory() == &origin {
                    match result {
                        Ok(_) => {
                            self.rename_visible_entry(retry.as_ref());
                            if retry.is_some() {
                                self.input = None;
                            }
                            if refresh {
                                self.request(origin, Visit::Refresh);
                            }
                            self.status = None;
                        }
                        Err(error) => {
                            if !reporting {
                                self.status = Some(error.to_string());
                            }
                            if refresh && reporting {
                                self.request(origin, Visit::Refresh);
                            }
                            if self.input.is_none() {
                                self.input = retry;
                            }
                        }
                    }
                }
            }
            Message::Display(Ok(Event::Settings(s))) => self.settings = s,
            Message::Display(Ok(Event::Configure(config))) => self.config = Some(config),
            Message::Display(Ok(Event::Motion { x, y })) => {
                self.pointer = (x as f32, y as f32);
                if self.marquee.is_some() && self.drag_marquee() {
                    return Ok(true);
                }
                if let Some(drag) = self.drag.as_ref() {
                    if (drag.start.0 - self.pointer.0).hypot(drag.start.1 - self.pointer.1) >= 8.0
                        && !self.picker.active()
                    {
                        let preview = drag.preview.clone();
                        let paths = drag.paths.clone();
                        let start = drag.start;
                        match self.start_drag(stream, &preview, &paths, start) {
                            Ok(()) => {
                                self.drag = None;
                                self.pointer = (-1., -1.);
                            }
                            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                                self.drag = None;
                                self.status = Some("Too many selected files to drag".into());
                            }
                            Err(error) => return Err(error),
                        }
                    }
                }
                let viewport = self.menu_viewport();
                if let Some((menu, _)) = &mut self.menu {
                    menu.hover(menu.bounds(viewport), self.pointer);
                }
            }
            Message::Display(Ok(Event::ContextMenu { .. } | Event::FileDrop { .. }))
                if self.picker.active() =>
            {
                return Ok(false)
            }
            Message::Display(Ok(Event::ContextMenu { x, y })) => {
                self.open_menu((x as f32, y as f32))
            }
            Message::Display(Ok(Event::FileDrop {
                x,
                y,
                paths,
                copy_only,
            })) => {
                let sources: Vec<_> = paths
                    .into_iter()
                    .map(|path| PathBuf::from(std::ffi::OsString::from_vec(path)))
                    .collect();
                if self.input.is_some()
                    || self.busy
                    || sources.iter().any(|path| !path.is_absolute())
                {
                    return Ok(false);
                }
                self.menu = None;
                let target = self.target_at((x as f32, y as f32));
                let operation = match target {
                    Some(Action::OpenTrash) if !copy_only => Operation::Trash(sources),
                    Some(Action::Open(directory)) if directory.is_dir() => Operation::Transfer {
                        sources,
                        directory,
                        cut: !copy_only,
                    },
                    Some(Action::Entry(_)) | None if y >= 111 && !self.showing_trash() => {
                        let directory = match target {
                            Some(Action::Entry(index)) => self
                                .entries
                                .get(index)
                                .filter(|entry| entry.folder)
                                .map(|entry| entry.path.clone()),
                            _ => None,
                        }
                        .unwrap_or_else(|| self.directory().clone());
                        Operation::Transfer {
                            sources,
                            directory,
                            cut: !copy_only,
                        }
                    }
                    Some(Action::Entry(_)) | None
                        if !copy_only && y >= 111 && self.showing_trash() =>
                    {
                        Operation::Trash(sources)
                    }
                    _ => return Ok(false),
                };
                self.perform(operation, true, None);
            }
            Message::Display(Ok(Event::Button {
                x,
                y,
                pressed,
                modifiers,
            })) => {
                if !pressed && (x, y) == (-1, -1) {
                    // The compositor finished a drag. Check for the move on the
                    // next frame, before the ordinary idle refresh.
                    self.next_directory_check = Instant::now() + Duration::from_millis(16);
                }
                self.pointer = (x as f32, y as f32);
                if self.busy && matches!(self.input, Some(Input::Name { .. })) {
                    return Ok(false);
                }
                let hit = self.target_at(self.pointer);
                if pressed {
                    if self.picker.active() && !matches!(hit, Some(Action::Choose)) {
                        self.picker.editing = false;
                        self.picker.overwrite = None;
                        self.status = None;
                    }
                    if let Some((menu, _)) = &self.menu {
                        self.menu_input(
                            menu.click(menu.bounds(self.menu_viewport()), self.pointer),
                        );
                    } else if let Some(Action::Entry(index)) = hit {
                        self.marquee = None;
                        self.press_entry(index, modifiers);
                    } else if let Some(action) = hit {
                        self.drag = None;
                        self.marquee = None;
                        self.step(action, stream);
                    } else if self.input.is_none()
                        && self.grid_area.contains(self.pointer)
                        && (!self.picker.active() || self.picker.multiple)
                    {
                        self.begin_marquee(modifiers);
                    } else {
                        self.drag = None;
                        self.marquee = None;
                    }
                } else if self.marquee.is_some() {
                    self.finish_marquee();
                } else if let Some(drag) = self.drag.take() {
                    let moved =
                        (drag.start.0 - self.pointer.0).hypot(drag.start.1 - self.pointer.1) >= 8.0;
                    if moved && !self.picker.active() && !self.showing_trash() {
                        let destination = match hit {
                            Some(Action::Entry(index)) => self
                                .entries
                                .get(index)
                                .filter(|entry| entry.folder)
                                .map(|entry| entry.path.clone()),
                            Some(Action::Open(directory)) if directory.is_dir() => Some(directory),
                            Some(Action::OpenTrash) => {
                                self.perform(Operation::Trash(drag.paths), true, None);
                                return Ok(true);
                            }
                            _ => None,
                        };
                        if let Some(directory) =
                            destination.filter(|directory| !drag.paths.contains(directory))
                        {
                            self.perform(
                                Operation::Transfer {
                                    sources: drag.paths,
                                    directory,
                                    cut: true,
                                },
                                true,
                                None,
                            );
                        }
                    } else if !moved {
                        if let Some(Action::Entry(index)) = hit {
                            if self
                                .entries
                                .get(index)
                                .is_some_and(|entry| entry.path == drag.preview)
                            {
                                if !self.picker.active()
                                    && !drag.modifiers.ctrl
                                    && !drag.modifiers.shift
                                {
                                    self.select_single(index);
                                }
                                self.step(Action::Entry(index), stream);
                            }
                        }
                    }
                }
            }
            Message::Display(Ok(Event::Key { key, modifiers })) => self.key(key, modifiers, stream),
            Message::Display(Ok(Event::Scroll { lines })) => {
                let step = lines.saturating_neg();
                if self.pointer.0 >= 0.0
                    && self
                        .config
                        .is_some_and(|c| self.pointer.0 < sidebar(c.width as f32))
                {
                    self.sidebar_scroll = self.sidebar_scroll.saturating_add_signed(step as isize);
                } else {
                    self.scroll = self.scroll.saturating_add_signed(step as isize);
                }
            }
            Message::Display(Ok(Event::Focus(false))) => {
                self.pointer = (-1.0, -1.0);
                self.menu = None;
                self.drag = None;
                self.marquee = None;
                self.cancel_input();
            }
            Message::Display(Ok(Event::Focus(true))) => {}
            Message::Display(Err(error)) => return Err(error),
            _ => return Ok(false),
        }
        Ok(true)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--sync-login-appearance")) {
        senin_files::wallpaper::login::sync()?;
        return Ok(());
    }
    let address =
        env::var_os(DISPLAY_ENV).ok_or("start Senin Files from a Senin desktop session")?;
    let mut args = env::args_os().skip(1);
    let first = args.next();
    let picker = Picker::parse(first.as_deref(), &mut args);
    let picking = picker.active();
    let prompt = match first.as_deref().and_then(std::ffi::OsStr::to_str) {
        Some("--new-file") => Some(FileCommand::NewFile),
        Some("--new-folder") => Some(FileCommand::NewFolder),
        Some("--rename") => Some(FileCommand::Rename),
        Some("--properties") => Some(FileCommand::Properties),
        _ => None,
    };
    // A folder request must never execute a document, even if the directory
    // was replaced between the request and startup.
    let folder = first.as_deref() == Some(std::ffi::OsStr::new("--show-folder"));
    let initial_path = if prompt.is_some() || picking || folder {
        args.next()
    } else {
        first
    }
    .map(PathBuf::from)
    .map(|path| {
        if path.is_absolute() {
            Ok(path)
        } else {
            env::current_dir().map(|cwd| cwd.join(path))
        }
    })
    .transpose()?;
    let initial_file = initial_path
        .as_deref()
        .filter(|_| !picking && !folder)
        .filter(|path| match prompt {
            Some(FileCommand::Rename | FileCommand::Properties) => true,
            None => !path.is_dir(),
            _ => false,
        });
    // A desktop launch should open just the associated app. Keep Files available
    // to show the error if the document cannot be opened.
    let open_error =
        initial_file
            .filter(|_| prompt.is_none())
            .map(|path| match disk::document_command(path) {
                Ok(mut command) => command.exec(),
                Err(error) => error,
            });
    let mut stream = UnixStream::connect(&address)?;
    if picking {
        senin_display::hello_picker(&mut stream)?;
    } else if env::var("SENIN_DISPLAY_VERSION")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .is_some_and(|version| version >= senin_display::COPY_DROP_VERSION)
    {
        senin_display::hello_copy_drop(&mut stream)?;
    } else {
        // A running session may still use the compositor from before an update.
        senin_display::hello_pointer_modifiers(&mut stream)?;
    }
    let mut speech = senin_display::FocusLabel::default();
    senin_display::title(&mut stream, "Senin Files")?;
    let mut reader = stream.try_clone()?;
    let (updates, receiver) = mpsc::channel();
    let display = updates.clone();
    thread::spawn(move || loop {
        let event = Event::read_from(&mut reader);
        let finished = event.is_err() || matches!(event, Ok(Event::Close));
        if display.send(Message::Display(event)).is_err() || finished {
            break;
        }
    });
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or(env::current_dir()?);
    let mut files = Files::new(home, address.into(), updates, Fonts::load()?);
    files.picker = picker;
    if picking {
        files.chrome = WindowControls::dialog();
    }
    let reveal: Vec<PathBuf> = if folder {
        args.map(PathBuf::from).collect()
    } else {
        Vec::new()
    };
    let reveal_hidden = reveal.iter().any(|p| {
        p.file_name()
            .is_some_and(|n| n.as_encoded_bytes().starts_with(b"."))
    });
    let initial_directory = if let Some(path) = initial_file {
        path.parent()
    } else {
        initial_path.as_deref()
    };
    if let Some(directory) = initial_directory.filter(|path| *path != files.home) {
        files.request_listing(directory.to_path_buf(), Visit::New, reveal_hidden);
    } else {
        files.request_listing(files.home.clone(), Visit::Refresh, reveal_hidden);
    }
    files.reveal = reveal;
    if prompt == Some(FileCommand::Properties) {
        if let Some(path) = initial_file {
            files.show_properties(path.to_path_buf());
        }
    } else if let Some(command) = prompt {
        let parent = initial_directory.unwrap_or(&files.home).to_path_buf();
        files.start_name(
            parent,
            initial_file.map(Path::to_path_buf),
            command == FileCommand::NewFolder,
        );
    } else if let Some(error) = open_error {
        files.status = Some(format!("Could not open file. {error}"));
    }
    let mut menu_cursor = senin_display::MenuCursor::default();
    loop {
        let animating = files.menu.is_some() && files.menu_started.is_some();
        let wait = files
            .next_directory_check
            .saturating_duration_since(Instant::now());
        let wait = if files.activity.as_ref().is_some_and(Activity::running) {
            Duration::from_millis(120)
        } else {
            wait
        };
        let first = match receiver.recv_timeout(if animating || files.thumbnails.pending() {
            Duration::from_millis(16)
        } else if wait.is_zero() {
            Duration::from_millis(250)
        } else {
            wait
        }) {
            Ok(message) => Some(message),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => None,
        };
        let mut redraw = files.thumbnails.poll() || animating || files.poll_external_directory();
        redraw |= Activity::tick(&mut files.activity, Instant::now());
        for message in first.into_iter().chain(receiver.try_iter().take(127)) {
            if let Message::Display(Ok(event)) = &message {
                speech.event(event);
            }
            if matches!(message, Message::Display(Ok(Event::Close))) {
                return Ok(());
            }
            match files.update(message, &mut stream) {
                Ok(_) if files.finished => break,
                Ok(changed) => redraw |= changed,
                Err(error) if disconnected(&error) => return Ok(()),
                Err(error) => return Err(error.into()),
            }
        }
        if files.finished {
            use std::io::Write;
            let mut out = io::stdout().lock();
            for (i, path) in files.picker.chosen.iter().enumerate() {
                if i != 0 {
                    out.write_all(&[0])?;
                }
                out.write_all(path.as_os_str().as_encoded_bytes())?;
                // Only the native editor opts in to a trailing NUL for confirmed replacement.
                if files.picker.document && files.picker.overwrite.as_ref() == Some(path) {
                    out.write_all(&[0])?;
                }
            }
            return Ok(());
        }
        menu_cursor.update(
            &mut stream,
            files
                .menu
                .as_ref()
                .map(|(menu, _)| menu.clickable(menu.bounds(files.menu_viewport()), files.pointer)),
        )?;
        speech.update(&mut stream, || files.spoken_focus())?;
        if redraw {
            if let Err(error) = files.frame(&mut stream) {
                if disconnected(&error) {
                    return Ok(());
                }
                return Err(error.into());
            }
        }
    }
    Ok(())
}

fn bundled_program(executable: &str) -> PathBuf {
    env::current_exe()
        .ok()
        .map(|path| path.with_file_name(executable))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(executable))
}

fn disconnected(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::UnexpectedEof | io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
    )
}

fn sidebar(width: f32) -> f32 {
    if width < 580.0 {
        126.0
    } else {
        184.0
    }
}

fn box_area(start: (f32, f32), end: (f32, f32)) -> Area {
    Area::new(
        start.0.min(end.0),
        start.1.min(end.1),
        (start.0 - end.0).abs().max(1.0),
        (start.1 - end.1).abs().max(1.0),
    )
}

fn intersect_area(a: Area, b: Area) -> Area {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let right = (a.x + a.w).min(b.x + b.w);
    let bottom = (a.y + a.h).min(b.y + b.h);
    Area::new(x, y, (right - x).max(0.0), (bottom - y).max(0.0))
}

fn areas_intersect(a: Area, b: Area) -> bool {
    let intersection = intersect_area(a, b);
    intersection.w > 0.0 && intersection.h > 0.0
}

struct View<'a, 'b> {
    canvas: &'a mut Canvas<'b>,
    targets: Vec<(Area, Action)>,
    pointer: (f32, f32),
}

fn protected_home_path(home: &Path, path: &Path) -> bool {
    path.strip_prefix(home).is_ok_and(|relative| {
        relative
            .components()
            .next()
            .is_none_or(|first| first.as_os_str().as_encoded_bytes().starts_with(b"."))
    })
}

#[test]
fn protect_home_and_hidden_trees_only() {
    let home = Path::new("/home/test");
    for relative in [
        "",
        ".config",
        ".config/senin/settings",
        ".mozilla/profile",
        ".local/share",
    ] {
        assert!(protected_home_path(home, &home.join(relative)));
    }
    for path in [
        "/home/test/Documents",
        "/home/test/Documents/.git",
        "/home/other/.config",
    ] {
        assert!(!protected_home_path(home, Path::new(path)));
    }
}

enum Deletion {
    Protected(Vec<PathBuf>),
    Permanent(TrashDeletion),
}

impl Deletion {
    fn title(&self) -> String {
        match self {
            Self::Protected(paths) if paths.len() == 1 => format!(
                "Move “{}” to Trash?",
                paths[0].file_name().unwrap_or_default().to_string_lossy()
            ),
            Self::Protected(paths) => format!("Move {} items to Trash?", paths.len()),
            Self::Permanent(TrashDeletion::All) => "Empty Trash?".into(),
            Self::Permanent(TrashDeletion::Items(paths)) if paths.len() == 1 => format!(
                "Delete “{}” permanently?",
                paths[0].file_name().unwrap_or_default().to_string_lossy()
            ),
            Self::Permanent(TrashDeletion::Items(paths)) => {
                format!("Delete {} items permanently?", paths.len())
            }
        }
    }

    fn warning(&self) -> &'static str {
        match self {
            Self::Protected(_) => "You could lose settings or browser sessions.",
            Self::Permanent(_) => "This cannot be undone.",
        }
    }
}

impl View<'_, '_> {
    fn paint_deletion(&mut self, width: f32, height: f32, deletion: &Deletion) {
        self.targets.clear();
        let (detail, confirm_label) = match deletion {
            Deletion::Protected(_) => (
                "The selection includes hidden data in Home.",
                "Move to Trash".into(),
            ),
            Deletion::Permanent(TrashDeletion::All) => (
                "All items in Trash will be permanently deleted.",
                "Empty Trash".into(),
            ),
            Deletion::Permanent(TrashDeletion::Items(paths)) if paths.len() > 1 => (
                "These items will be permanently deleted.",
                format!("Delete {} items", paths.len()),
            ),
            Deletion::Permanent(_) => ("This item will be permanently deleted.", "Delete".into()),
        };
        let w = 412_f32.min(width - 24.);
        let x = ((width - w) / 2.).round();
        let y = ((height - 162.) / 2.).round().max(HEADER_HEIGHT);
        let panel = Area::new(x, y, w, 162.);
        let c = &mut self.canvas;
        c.dim(115);
        c.fill(panel, 16., LINE);
        c.fill(panel.inset(1.), 15., BG);
        c.icon(x + 30., y + 31., 20., "trash", TEXT);
        c.text(
            Area::new(x + 50., y + 14., w - 66., 32.),
            &deletion.title(),
            16.,
            TEXT,
            true,
            false,
        );
        c.text(
            Area::new(x + 20., y + 51., w - 40., 22.),
            detail,
            13.,
            TEXT,
            false,
            false,
        );
        c.text(
            Area::new(x + 20., y + 73., w - 40., 21.),
            deletion.warning(),
            13.,
            MUTED,
            false,
            false,
        );
        self.button(
            Area::new(x + w - 244., y + 110., 94., 34.),
            "Cancel",
            Action::CancelDeletion,
            false,
            true,
        );
        let confirm = Area::new(x + w - 142., y + 110., 122., 34.);
        self.canvas.fill(
            confirm,
            9.,
            if confirm.contains(self.pointer) {
                0xb42b35
            } else {
                0xc53440
            },
        );
        self.canvas
            .text(confirm, &confirm_label, 13., 0xffffff, true, true);
        self.targets.push((confirm, Action::ConfirmDeletion));
    }

    fn button(&mut self, area: Area, label: &str, action: Action, active: bool, enabled: bool) {
        let hover = enabled && area.contains(self.pointer);
        self.canvas.fill(
            area,
            9.0,
            if active {
                SELECT
            } else if hover {
                HOVER
            } else {
                WELL
            },
        );
        let x = area.x + area.w * 0.5;
        let y = area.y + area.h * 0.5;
        let color = if enabled { TEXT } else { MUTED };
        match label {
            "‹" => self.canvas.stroke(
                &[(x + 3.0, y - 5.0), (x - 3.0, y), (x + 3.0, y + 5.0)],
                color,
            ),
            "›" => self.canvas.stroke(
                &[(x - 3.0, y - 5.0), (x + 3.0, y), (x - 3.0, y + 5.0)],
                color,
            ),
            "↑" => {
                self.canvas.stroke(
                    &[(x - 4.0, y - 1.0), (x, y - 5.0), (x + 4.0, y - 1.0)],
                    color,
                );
                self.canvas.stroke(&[(x, y - 5.0), (x, y + 5.0)], color);
            }
            _ => self
                .canvas
                .text(area.inset(3.0), label, 14.0, color, false, true),
        }

        if enabled {
            self.targets.push((area, action));
        }
    }
}
