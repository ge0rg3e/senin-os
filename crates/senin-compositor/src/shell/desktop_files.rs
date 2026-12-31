use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs, io,
    os::unix::{ffi::OsStrExt, fs::DirEntryExt},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};

use super::{rounded, LabelStyle, Panel, Shell};
use crate::{
    geometry::{Point, Rectangle, Size},
    render::{Image, Scene},
};
use senin_display::{Key, Modifiers, NamedKey};
use senin_files::{Command, Operation};
use senin_ui::{Area, Canvas, ContextMenu, Fonts, MenuInput, MenuItem};

use senin_files::{icons::IconSize as FileSize, thumbnails};

mod labels;
use labels::{LINE, WIDTH};
const ART_TOP: i32 = 3;

type GridCell = (usize, usize);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum IconSize {
    Small,
    Medium,
    #[default]
    Large,
    ExtraLarge,
}

impl IconSize {
    const ALL: [Self; 4] = [Self::Small, Self::Medium, Self::Large, Self::ExtraLarge];

    fn artwork(self) -> FileSize {
        [
            FileSize::Small,
            FileSize::Medium,
            FileSize::Large,
            FileSize::ExtraLarge,
        ][self as usize]
    }

    fn pixels(self) -> i32 {
        self.artwork().pixels() as i32
    }

    fn label(self) -> &'static str {
        ["Small", "Medium", "Large", "Extra large"][self as usize]
    }

    fn menu(self, anchor: (f32, f32)) -> ContextMenu<DesktopAction> {
        let back = MenuItem {
            action: DesktopAction::Back,
            label: "Icon size".into(),
            icon: "left",
            image: None,
            shortcut: "",
            enabled: true,
            starts_group: false,
        };
        let choices = Self::ALL.into_iter().map(|size| MenuItem {
            action: DesktopAction::Resize(size),
            label: size.label().into(),
            icon: if size == self { "tick" } else { "blank" },
            image: None,
            shortcut: ["32 px", "40 px", "48 px", "64 px"][size as usize],
            enabled: true,
            starts_group: size == Self::Small,
        });
        let mut menu = ContextMenu::new(anchor, std::iter::once(back).chain(choices));
        menu.select_index(1 + self as usize);
        menu
    }

    fn load(config: &Path) -> Self {
        fs::read_to_string(config)
            .ok()
            .and_then(|value| value.trim().parse::<i32>().ok())
            .and_then(|pixels| Self::ALL.into_iter().find(|size| size.pixels() == pixels))
            .unwrap_or_default()
    }

    fn tile(self) -> Size {
        (WIDTH + 8, self.pixels() + ART_TOP + 2 * LINE + 2).into()
    }

    fn grid(self, size: Size) -> Grid {
        // Spread unused space across the gaps, keeping the outer margins
        // balanced even when the work area is not a multiple of the tile.
        fn axis(length: i32, tile: i32) -> (usize, i32, i32) {
            let count = ((length - 32) / tile).max(i32::from(length >= tile));
            let spare = length - count * tile;
            let gap = if count > 1 {
                (spare - 32) / (count - 1)
            } else {
                0
            };
            (count as usize, (spare - gap * (count - 1)) / 2, tile + gap)
        }
        let area = Shell::work_area(size);
        let tile = self.tile();
        let (columns, x, dx) = axis(area.size.w, tile.w);
        let (rows, y, dy) = axis(area.size.h, tile.h);
        Grid {
            origin: area.loc + (x, y).into(),
            stride: (dx, dy).into(),
            tile,
            rows,
            columns,
        }
    }
}

#[derive(Clone, Copy)]
struct Grid {
    origin: Point,
    stride: Size,
    tile: Size,
    rows: usize,
    columns: usize,
}

impl Grid {
    fn offset(self, index: usize) -> Point {
        (
            (index / self.rows) as i32 * self.stride.w,
            (index % self.rows) as i32 * self.stride.h,
        )
            .into()
    }

    fn entry_bounds(self, index: usize) -> Rectangle {
        Rectangle::new(
            self.origin + self.offset(index) + (2, 1).into(),
            (self.tile.w - 4, self.tile.h - 2).into(),
        )
    }

    fn cell(self, point: Point) -> GridCell {
        let local = point - self.origin;
        let nearest = |p: i32, step: i32, tile: i32, count: usize| {
            ((p + (step - tile) / 2) / step).clamp(0, count as i32 - 1) as usize
        };
        (
            nearest(local.x, self.stride.w, self.tile.w, self.columns),
            nearest(local.y, self.stride.h, self.tile.h, self.rows),
        )
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Entry {
    inode: u64,
    path: PathBuf,
    label: String,
    folder: bool,
    media: Option<thumbnails::Source>,
}

#[derive(Clone, Copy)]
enum DesktopAction {
    File(Command),
    IconSize,
    Resize(IconSize),
    Back,
}

struct Popup {
    view: ContextMenu<DesktopAction>,
    parent: Option<ContextMenu<DesktopAction>>,
    anchor: (f32, f32),
    target: Option<PathBuf>,
    image: Option<(Rectangle, Image)>,
}

struct NameEdit {
    path: PathBuf,
    text: String,
    field: senin_ui::TextInput,
}

struct Landing {
    path: PathBuf,
    image: Image,
    from: Point,
    to: Rectangle,
    start: Instant,
    progress: f32,
}

impl Landing {
    fn panel(&self) -> Panel<'_> {
        let remaining = (1. - self.progress).powi(3);
        let lerp = |from: i32, to: i32| to + ((from - to) as f32 * remaining).round() as i32;
        let loc = (
            lerp(self.from.x, self.to.loc.x),
            lerp(self.from.y, self.to.loc.y),
        );
        let size = (
            lerp(self.image.size.w, self.to.size.w),
            lerp(self.image.size.h, self.to.size.h),
        );
        Panel {
            bounds: Rectangle::new(loc.into(), size.into()),
            image: &self.image,
            slide_y: 0,
            opacity: (230. * ((1. - self.progress) * 4.).min(1.)) as u8,
        }
    }
}

pub(crate) struct DesktopFiles {
    previews: thumbnails::Previews,
    updates: Receiver<(Vec<Entry>, thumbnails::Warm)>,
    monitor: Sender<Option<Instant>>,
    outgoing: BTreeMap<PathBuf, Instant>,
    incoming: Option<(PathBuf, GridCell)>,
    landing: Option<Landing>,
    directory: Option<PathBuf>,
    entries: Vec<Entry>,
    visible: bool,
    selected: Vec<PathBuf>,
    selection_box: Option<Rectangle>,
    icon_size: IconSize,
    positions: BTreeMap<PathBuf, GridCell>,
    positions_dirty: bool,
    create_cell: Option<GridCell>,
    name: Option<NameEdit>,
    name_after_create: Option<PathBuf>,
    rename_to: Option<PathBuf>,
    last_click: Option<(PathBuf, Instant)>,
    offset: usize,
    image: Option<(Rectangle, Image)>,
    clipped: Vec<(Rectangle, PathBuf)>,
    hover: Option<(PathBuf, Instant)>,
    expanded: Option<(PathBuf, Rectangle, Image)>,
    drag: Option<Vec<(Rectangle, Image)>>,
    menu: Option<Popup>,
    operations: Receiver<io::Result<&'static str>>,
    results: Sender<io::Result<&'static str>>,
    busy: bool,
    notice: Option<(String, Instant, Option<Image>)>,
    notice_sound: Option<super::Sound>,
}

impl DesktopFiles {
    pub(super) fn open() -> Self {
        let (sender, updates) = mpsc::channel();
        let (monitor, lifetime) = mpsc::channel();
        let directory = env::var_os("HOME").map(|home| PathBuf::from(home).join("Desktop"));
        if let Some(directory) = directory.clone() {
            thread::spawn(move || {
                let mut previous = Vec::new();
                let mut watch_until = None;
                loop {
                    let entries = read_entries(&directory);
                    if previous != entries {
                        let warm = thumbnails::Warm::load(
                            entries.iter().map(|e| (e.path.as_path(), e.media)),
                        );
                        if sender.send((entries.clone(), warm)).is_err() {
                            break;
                        }
                        previous = entries;
                    }
                    let timeout = if watch_until.is_some_and(|end| Instant::now() < end) {
                        Duration::from_millis(32)
                    } else {
                        Duration::from_secs(1)
                    };
                    match lifetime.recv_timeout(timeout) {
                        Ok(Some(end)) => watch_until = Some(end),
                        Ok(None) | Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            });
        }
        let (results, operations) = mpsc::channel();
        let positions = directory.as_deref().map(load_positions).unwrap_or_default();
        Self {
            previews: thumbnails::Previews::default(),
            updates,
            monitor,
            outgoing: BTreeMap::new(),
            incoming: None,
            landing: None,
            directory,
            entries: Vec::new(),
            visible: true,
            selected: Vec::new(),
            selection_box: None,
            icon_size: desktop_config("desktop-icon-size")
                .as_deref()
                .map(IconSize::load)
                .unwrap_or_default(),
            positions,
            positions_dirty: false,
            create_cell: None,
            name: None,
            name_after_create: None,
            rename_to: None,
            last_click: None,
            offset: 0,
            image: None,
            clipped: Vec::new(),
            hover: None,
            expanded: None,
            drag: None,
            menu: None,
            operations,
            results,
            busy: false,
            notice: None,
            notice_sound: None,
        }
    }

    pub fn hover_label(&mut self, point: Option<Point>, now: Instant) -> bool {
        let hovered = point
            .filter(|_| {
                self.visible
                    && !self.dragging()
                    && !self.has_menu()
                    && !self.editing_name()
                    && self.selection_box.is_none()
            })
            .and_then(|p| self.clipped.iter().find(|(rect, _)| rect.contains(p)))
            .map(|(_, path)| path);
        if self.hover.as_ref().map(|(path, _)| path) != hovered {
            self.hover = hovered.map(|path| (path.clone(), now + Duration::from_millis(500)));
        }
        self.expanded.as_ref().map(|(path, ..)| path) != self.expansion(now).map(|(_, path)| path)
    }

    fn expansion(&self, now: Instant) -> Option<&(Rectangle, PathBuf)> {
        let target = self
            .hover
            .as_ref()
            .filter(|(_, deadline)| now >= *deadline)
            .map(|(path, _)| path.as_path())
            .or_else(|| self.selected())?;
        self.clipped.iter().find(|(_, path)| path == target)
    }

    pub(super) fn poll(&mut self) -> bool {
        let mut changed = self.poll_directory();
        if self.previews.poll() {
            self.image = None;
            changed = true;
        }
        changed
    }

    fn poll_directory(&mut self) -> bool {
        let mut changed = false;
        let now = Instant::now();
        let pending = self.outgoing.len();
        self.outgoing.retain(|_, deadline| now < *deadline);
        if pending != self.outgoing.len() {
            self.image = None;
            changed = true;
        }
        if let Ok(result) = self.operations.try_recv() {
            self.busy = false;
            if let Some((path, cell)) = self.incoming.take() {
                if result.is_ok() {
                    self.positions.insert(path, cell);
                    self.remember_positions();
                    self.image = None;
                } else {
                    self.landing = None;
                }
            }
            if let Some(target) = self.rename_to.take() {
                if result.is_ok() {
                    if let Some(edit) = self.name.take() {
                        if let Some(position) = self.positions.remove(&edit.path) {
                            self.positions.insert(target.clone(), position);
                            self.remember_positions();
                        }
                        if let Some(entry) = self
                            .entries
                            .iter_mut()
                            .find(|entry| entry.path == edit.path)
                        {
                            entry.path = target.clone();
                            entry.label = target
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned();
                        }
                        self.select(Some(target));
                    }
                }
                self.image = None;
            }
            if let Err(error) = result {
                self.name_after_create = None;
                self.notify_error(error.to_string());
            }
            self.refresh();
            changed = true;
        }
        if self
            .notice
            .as_ref()
            .is_some_and(|(_, expires, _)| Instant::now() >= *expires)
        {
            self.notice = None;
            self.notice_sound = None;
            changed = true;
        }
        let Some((entries, warm)) = self.updates.try_iter().last() else {
            return changed;
        };
        self.selected
            .retain(|path| entries.iter().any(|entry| &entry.path == path));
        self.outgoing
            .retain(|path, _| entries.iter().any(|entry| &entry.path == path));
        // A rename made outside the desktop shell should keep the old cell too.
        let current: BTreeSet<_> = entries.iter().map(|e| &e.path).collect();
        let removed: BTreeMap<_, _> = self
            .entries
            .iter()
            .filter(|e| !current.contains(&e.path))
            .filter_map(|e| Some((e.inode, *self.positions.get(&e.path)?)))
            .collect();
        for entry in &entries {
            if let Some(cell) = removed.get(&entry.inode) {
                self.positions.entry(entry.path.clone()).or_insert(*cell);
            }
        }
        self.previews.warm(warm);
        self.entries = entries;
        self.positions_dirty = true;
        if self
            .name_after_create
            .as_ref()
            .is_some_and(|path| self.entries.iter().any(|entry| &entry.path == path))
        {
            let path = self.name_after_create.take().unwrap();
            self.begin_rename(path);
        }
        self.image = None;
        true
    }

    pub fn directory(&self) -> Option<&Path> {
        self.directory.as_deref()
    }

    pub fn refresh(&self) {
        let _ = self.monitor.send(None);
    }

    // Keep lifted icons off the desktop while Files starts the move. If Files
    // refuses the drop, the deadline restores any paths still present.
    pub fn sent_to_files(&mut self) {
        let until = Instant::now() + Duration::from_millis(400);
        self.outgoing
            .extend(self.selected.iter().cloned().map(|path| (path, until)));
        self.select(None);
        self.image = None;
        let _ = self.monitor.send(Some(until));
    }

    pub fn receive_files(
        &mut self,
        socket: PathBuf,
        sources: Vec<PathBuf>,
        size: Size,
        point: Point,
        preview: Option<(Point, Image)>,
    ) {
        let Some(directory) = self.directory.clone().filter(|_| !self.busy) else {
            return;
        };
        if let [source] = sources.as_slice() {
            if let Some(name) = source.file_name() {
                self.incoming = self
                    .free_cell(size, point)
                    .map(|cell| (directory.join(name), cell));
            } else {
                self.incoming = None;
            }
        } else {
            self.incoming = None;
        }
        if let (Some((path, (column, row))), Some((anchor, image))) = (&self.incoming, preview) {
            let tile = self.icon_size.tile();
            let grid = self.icon_size.grid(size);
            let cell = grid.origin + grid.offset(*column * grid.rows + *row);
            // Align the preview label with the desktop label before the handoff.
            let height = image.size.h * tile.h / IconSize::default().tile().h;
            let width = image.size.w * tile.h / IconSize::default().tile().h;
            self.landing = Some(Landing {
                path: path.clone(),
                from: point - anchor,
                to: Rectangle::new(
                    cell + ((tile.w - width) / 2, (tile.h - height) / 2).into(),
                    (width, height).into(),
                ),
                start: Instant::now(),
                progress: 0.,
                image,
            });
        }
        self.perform(
            socket,
            Operation::Transfer {
                sources,
                directory,
                cut: true,
            },
        );
    }

    pub fn landing_active(&self) -> bool {
        // While waiting for the decoded frame, directory and thumbnail updates
        // wake us. Avoid repainting a stationary drag tile at the refresh rate.
        self.landing.as_ref().is_some_and(|landing| {
            landing.progress != 0.75 || landing.start.elapsed() >= Duration::from_secs(1)
        })
    }

    pub fn landing(&self) -> Option<Panel<'_>> {
        self.landing.as_ref().map(Landing::panel)
    }

    pub fn advance_landing(&mut self, now: Instant, immediate: bool) -> bool {
        let Some(landing) = &mut self.landing else {
            return false;
        };
        let elapsed = now.saturating_duration_since(landing.start);
        let progress = elapsed.as_secs_f32() / 0.14;
        // A moved video may still be decoding. Keep the source preview in
        // place until the desktop has a frame or an explicit decode failure.
        if !immediate
            && progress >= 0.75
            && elapsed < Duration::from_secs(1)
            && self
                .entries
                .iter()
                .find(|entry| entry.path == landing.path)
                .is_none_or(|entry| {
                    entry
                        .media
                        .is_some_and(|source| !self.previews.resolved(&entry.path, source))
                })
        {
            let changed = landing.progress != 0.75;
            landing.progress = 0.75;
            return changed;
        }
        // Reveal the stationary tile under the final fade.
        if landing.progress <= 0.75 && (immediate || progress > 0.75) {
            self.image = None;
        }
        if immediate || progress >= 1. {
            self.landing = None;
        } else {
            landing.progress = progress;
        }
        true
    }

    fn free_cell(&self, size: Size, point: Point) -> Option<GridCell> {
        let Grid { rows, columns, .. } = self.icon_size.grid(size);
        if rows == 0 || columns == 0 || !Shell::work_area(size).contains(point) {
            return None;
        }
        let (column, row) = self.icon_size.grid(size).cell(point);
        if let Some((_, _, slots)) = self.layout(size) {
            if slots.get(column * rows + row).is_some_and(Option::is_some) {
                return None;
            }
        }
        Some((column, row))
    }

    pub fn perform(&mut self, socket: PathBuf, operation: Operation) {
        if self.busy {
            return;
        }
        self.busy = true;
        let results = self.results.clone();
        thread::spawn(move || {
            let _ = results.send(operation.run(&socket));
        });
    }

    pub fn create(&mut self, socket: PathBuf, folder: bool) {
        if self.busy || self.name_after_create.is_some() {
            return;
        }
        let Some(parent) = self.directory.clone() else {
            return;
        };
        if let Err(error) = fs::create_dir_all(&parent) {
            self.notify_error(error.to_string());
            return;
        }
        let base = if folder { "New Folder" } else { "New File" };
        let name = std::iter::once(base.to_owned())
            .chain((2..).map(|number| format!("{base} {number}")))
            .find(|name| fs::symlink_metadata(parent.join(name)).is_err())
            .unwrap();
        let path = parent.join(&name);
        self.incoming = self.create_cell.take().map(|cell| (path.clone(), cell));
        self.name_after_create = Some(path);
        self.perform(
            socket,
            Operation::Create {
                parent,
                name,
                folder,
            },
        );
    }

    pub fn begin_rename(&mut self, path: PathBuf) {
        let Some(entry) = self.entries.iter().find(|entry| entry.path == path) else {
            return;
        };
        let text = entry.label.clone();
        let mut field = senin_ui::TextInput::bytes(255);
        field.select_all();
        self.select(Some(path.clone()));
        self.name = Some(NameEdit { path, text, field });
        self.image = None;
    }

    pub fn name_input(&mut self) -> Option<(&mut senin_ui::TextInput, &mut String)> {
        let edit = self.name.as_mut().filter(|_| !self.busy)?;
        self.image = None;
        Some((&mut edit.field, &mut edit.text))
    }

    pub fn name_press(&mut self, size: Size, point: Point) -> bool {
        let origin = self.icon_size.grid(size).origin;
        let Some(edit) = self.name.as_mut() else {
            return false;
        };
        let p = point - origin;
        if !edit.field.contains(p.x as f32, p.y as f32) {
            return false;
        }
        edit.field.press_at(p.x as f32, p.y as f32);
        self.image = None;
        true
    }

    pub fn drag_name(&mut self, size: Size, point: Point) -> bool {
        let origin = self.icon_size.grid(size).origin;
        if self.name.as_mut().is_some_and(|e| {
            e.field
                .drag_at((point.x - origin.x) as f32, (point.y - origin.y) as f32)
        }) {
            self.image = None;
            return true;
        }
        false
    }

    pub fn release_name(&mut self) -> bool {
        self.name.as_mut().is_some_and(|e| e.field.release())
    }

    pub fn editing_name(&self) -> bool {
        self.name.is_some()
    }

    pub fn name_key(&mut self, key: Key, mods: Modifiers, socket: &Path) {
        if self.busy {
            return;
        }
        let Some(edit) = &mut self.name else { return };
        match key {
            Key::Named(NamedKey::Escape) => self.name = None,
            Key::Named(NamedKey::Enter) => {
                let name = edit.text.clone();
                let Some(parent) = edit.path.parent() else {
                    return;
                };
                let target = match senin_files::named(parent, &name) {
                    Ok(path) => path,
                    Err(error) => {
                        self.notify_error(error.to_string());
                        return;
                    }
                };
                let source = edit.path.clone();
                if source == target {
                    self.name = None;
                } else {
                    self.rename_to = Some(target);
                    self.perform(socket.to_path_buf(), Operation::Rename { source, name });
                }
            }
            _ => {
                edit.field.edit(&mut edit.text, key, mods);
            }
        }
        self.image = None;
    }

    pub fn notify(&mut self, message: String) {
        self.notice = Some((message, Instant::now() + Duration::from_secs(4), None));
        self.notice_sound = None;
    }

    pub fn notify_error(&mut self, message: String) {
        self.notify(message);
        self.notice_sound = Some(super::Sound::Error);
    }

    pub fn notify_warning(&mut self, message: String) {
        self.notify(message);
        self.notice_sound = Some(super::Sound::Warning);
    }

    pub fn take_notice_sound(&mut self) -> Option<super::Sound> {
        self.notice_sound.take()
    }

    pub fn has_menu(&self) -> bool {
        self.menu.is_some()
    }

    pub fn close_menu(&mut self) {
        self.menu = None;
    }

    pub fn open_menu(&mut self, size: Size, point: Point, socket: &Path) {
        let Some(directory) = self.directory.clone() else {
            return;
        };
        self.create_cell = self.free_cell(size, point);
        let target = self.path_at(size, point).map(Path::to_path_buf);
        if target
            .as_ref()
            .is_none_or(|path| !self.selected.contains(path))
        {
            self.select(target.clone());
        }
        let anchor = (point.x as f32, point.y as f32);
        let mut view = if self.selected.len() > 1 {
            senin_files::selection_menu(anchor)
        } else {
            senin_files::context_menu(anchor, target.as_deref(), &directory, socket, true, false)
        }
        .map_actions(DesktopAction::File);
        if target.is_none() {
            view.push(MenuItem {
                action: DesktopAction::IconSize,
                label: "Icon size".into(),
                icon: "apps",
                image: None,
                shortcut: ["Small  ›", "Medium  ›", "Large  ›", "Extra large  ›"]
                    [self.icon_size as usize],
                enabled: true,
                starts_group: true,
            });
        }
        let bounds = view.bounds(menu_viewport(size));
        self.menu = Some(Popup {
            view,
            anchor: (bounds.x, bounds.y),
            parent: None,
            target,
            image: None,
        });
    }

    pub fn menu_pointer(&self, size: Size, point: Point) -> Option<bool> {
        let menu = self.menu.as_ref()?;
        Some(menu.view.clickable(
            menu.view.bounds(menu_viewport(size)),
            (point.x as f32, point.y as f32),
        ))
    }

    pub fn menu_motion(&mut self, size: Size, point: Point) -> bool {
        let Some(menu) = &mut self.menu else {
            return false;
        };
        let changed = menu.view.hover(
            menu.view.bounds(menu_viewport(size)),
            (point.x as f32, point.y as f32),
        );
        if changed {
            menu.image = None;
        }
        changed
    }

    pub fn menu_click(&mut self, size: Size, point: Point) -> Option<(Command, Option<PathBuf>)> {
        let menu = self.menu.as_ref()?;
        let input = menu.view.click(
            menu.view.bounds(menu_viewport(size)),
            (point.x as f32, point.y as f32),
        );
        self.menu_action(input)
    }

    pub fn menu_key(&mut self, key: senin_display::Key) -> Option<(Command, Option<PathBuf>)> {
        let menu = self.menu.as_mut()?;
        let input = match key {
            Key::Named(NamedKey::Left | NamedKey::Escape) if menu.parent.is_some() => {
                MenuInput::Activate(DesktopAction::Back)
            }
            Key::Named(NamedKey::Right)
                if matches!(menu.view.selected_action(), Some(DesktopAction::IconSize)) =>
            {
                MenuInput::Activate(DesktopAction::IconSize)
            }
            _ => menu.view.key(key),
        };
        self.menu_action(input)
    }

    fn menu_action(
        &mut self,
        input: MenuInput<DesktopAction>,
    ) -> Option<(Command, Option<PathBuf>)> {
        match input {
            MenuInput::Activate(DesktopAction::File(command)) => {
                self.menu.take().map(|menu| (command, menu.target))
            }
            MenuInput::Activate(DesktopAction::IconSize) => {
                let menu = self.menu.as_mut()?;
                menu.parent = Some(std::mem::replace(
                    &mut menu.view,
                    self.icon_size.menu(menu.anchor),
                ));
                menu.image = None;
                None
            }
            MenuInput::Activate(DesktopAction::Back) => {
                let menu = self.menu.as_mut()?;
                menu.view = menu.parent.take()?;
                menu.image = None;
                None
            }
            MenuInput::Activate(DesktopAction::Resize(size)) => {
                self.close_menu();
                if self.icon_size != size {
                    self.icon_size = size;
                    self.offset = 0;
                    self.invalidate();
                    if let Some(path) = desktop_config("desktop-icon-size") {
                        if let Err(error) = save_config(&path, size.pixels().to_string().as_bytes())
                        {
                            self.notify_error(format!("Could not save icon size. {error}"));
                        }
                    }
                }
                None
            }
            MenuInput::Dismiss => {
                self.close_menu();
                None
            }
            MenuInput::Updated => {
                self.menu.as_mut()?.image = None;
                None
            }
            MenuInput::Ignored => None,
        }
    }

    pub(super) fn context_panel(
        &mut self,
        size: Size,
        fonts: &Fonts,
        settings: senin_display::Settings,
    ) -> Option<Panel<'_>> {
        let menu = self.menu.as_mut()?;
        context_panel(
            &menu.view,
            &mut menu.image,
            menu_viewport(size),
            fonts,
            settings,
        )
    }

    pub(super) fn notice_panel(&mut self, size: Size, font: &fontdue::Font) -> Option<Panel<'_>> {
        let (text, _, cached) = self.notice.as_mut()?;
        let bounds = Rectangle::new(
            (20, size.h - 108).into(),
            ((size.w - 40).clamp(1, 352), 36).into(),
        );
        if cached
            .as_ref()
            .is_none_or(|image| image.size != bounds.size)
        {
            let mut canvas = crate::render::Canvas::new(bounds.size);
            canvas.pixels.fill(0x1b2533);
            canvas.label(
                font,
                Rectangle::new((14, 0).into(), (bounds.size.w - 28, 36).into()),
                text,
                0xf0f4f9,
                13.0,
            );
            let bgra = canvas
                .pixels
                .iter()
                .flat_map(|pixel| {
                    let [_, r, g, b] = pixel.to_be_bytes();
                    [b, g, r, 248]
                })
                .collect();
            *cached = Some(Image::new(bounds.size, bgra));
        }
        Some(Panel {
            bounds,
            image: cached.as_ref()?,
            slide_y: 0,
            opacity: 255,
        })
    }

    fn settle_positions(&mut self, size: Size) {
        if !self.positions_dirty || !self.visible || self.busy {
            return;
        }
        let Grid { rows, columns, .. } = self.icon_size.grid(size);
        if rows == 0 || columns == 0 {
            return;
        }
        self.positions_dirty = false;
        if assign_cells(&self.entries, &mut self.positions, rows) {
            self.remember_positions();
        }
        // Keep the visible page stable when new names sort ahead of existing ones.
        if self.entries.len() > rows * columns {
            self.entries.sort_by_key(|e| self.positions[&e.path]);
        }
        self.image = None;
    }

    fn layout(&self, size: Size) -> Option<(Rectangle, usize, Vec<Option<usize>>)> {
        let Grid {
            origin,
            stride,
            rows,
            columns,
            tile,
        } = self.icon_size.grid(size);
        let capacity = rows * columns;
        if !self.visible || capacity == 0 || self.entries.is_empty() {
            return None;
        }
        let offset = self.offset.min(self.entries.len().saturating_sub(capacity));
        let mut slots = vec![None; capacity];
        let mut unplaced = Vec::new();
        for (index, entry) in self.entries.iter().enumerate().skip(offset).take(capacity) {
            if let Some(&(x, y)) = self.positions.get(&entry.path) {
                if x < columns && y < rows && slots[x * rows + y].is_none() {
                    slots[x * rows + y] = Some(index);
                    continue;
                }
            }
            unplaced.push(index);
        }
        for (slot, index) in slots.iter_mut().filter(|slot| slot.is_none()).zip(unplaced) {
            *slot = Some(index);
        }
        // Preserve the other tiles' positions until the directory update arrives.
        if !self.outgoing.is_empty() {
            for slot in &mut slots {
                if slot.is_some_and(|i| self.outgoing.contains_key(&self.entries[i].path)) {
                    *slot = None;
                }
            }
        }
        slots.truncate(slots.iter().rposition(Option::is_some)? + 1);
        let used_columns = slots.len().div_ceil(rows) as i32;
        let used_rows = slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.is_some())
            .map(|(index, _)| index % rows + 1)
            .max()? as i32;
        let bounds = Rectangle::new(
            origin,
            (
                (used_columns - 1) * stride.w + tile.w,
                (used_rows - 1) * stride.h + tile.h,
            )
                .into(),
        );
        Some((bounds, rows, slots))
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        if !visible {
            self.select(None);
            self.clear_selection_box();
            self.end_drag();
            self.name = None;
            self.name_after_create = None;
            self.invalidate();
        }
    }

    pub fn visible(&self) -> bool {
        self.visible
    }

    pub fn path_at(&self, size: Size, point: Point) -> Option<&Path> {
        let (bounds, rows, slots) = self.layout(size)?;
        if !bounds.contains(point) {
            return None;
        }
        let grid = self.icon_size.grid(size);
        let (column, row) = grid.cell(point);
        let index = column * rows + row;
        if !grid.entry_bounds(index).contains(point) {
            return None;
        }
        Some(self.entries[(*slots.get(index)?)?].path.as_path())
    }

    pub fn reposition(&mut self, size: Size, path: &Path, point: Point) {
        if let Some(updates) = self.drop_positions(size, path, point) {
            self.positions.extend(updates);
            self.remember_positions();
            self.image = None;
        }
    }

    fn drop_positions(
        &self,
        size: Size,
        path: &Path,
        point: Point,
    ) -> Option<Vec<(PathBuf, GridCell)>> {
        if !Shell::work_area(size).contains(point) {
            return None;
        }
        let (_, rows, slots) = self.layout(size)?;
        let columns = self.icon_size.grid(size).columns;
        let (column, row) = self.icon_size.grid(size).cell(point);
        let (column, row) = (column as i32, row as i32);
        let anchor = slots
            .iter()
            .position(|slot| slot.is_some_and(|index| self.entries[index].path == path))?;
        let delta = (
            column - (anchor / rows) as i32,
            row - (anchor % rows) as i32,
        );
        let mut updates = Vec::new();
        for (slot, index) in slots
            .iter()
            .enumerate()
            .filter_map(|(slot, index)| index.map(|index| (slot, index)))
        {
            let path = &self.entries[index].path;
            if !self.selected.contains(path) {
                continue;
            }
            let x = (slot / rows) as i32 + delta.0;
            let y = (slot % rows) as i32 + delta.1;
            if !(0..columns as i32).contains(&x) || !(0..rows as i32).contains(&y) {
                return None;
            }
            let occupied = slots.get(x as usize * rows + y as usize).copied().flatten();
            if occupied.is_some_and(|other| !self.selected.contains(&self.entries[other].path)) {
                return None;
            }
            updates.push((path.clone(), (x as usize, y as usize)));
        }
        Some(updates)
    }

    pub(crate) fn drag_panel(&self, start: Point, pointer: Point) -> Option<Panel<'_>> {
        let (bounds, image) = self
            .drag
            .as_ref()?
            .iter()
            .find(|(bounds, _)| bounds.contains(start))?;
        Some(Panel {
            bounds: Rectangle::new(bounds.loc + (pointer - start), bounds.size),
            image,
            slide_y: 0,
            opacity: 230,
        })
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn end_drag(&mut self) -> bool {
        if self.drag.take().is_none() {
            return false;
        }
        self.image = None;
        true
    }

    fn remember_positions(&mut self) {
        let Some(config) = desktop_config("desktop-positions") else {
            return;
        };
        let mut data = Vec::new();
        for (path, (x, y)) in &self.positions {
            if let Some(name) = path.file_name() {
                data.extend_from_slice(format!("{x} {y}\0").as_bytes());
                data.extend_from_slice(name.as_bytes());
                data.push(0);
            }
        }
        if let Err(error) = save_config(&config, &data) {
            self.notify_error(error.to_string());
        }
    }

    pub fn select(&mut self, path: Option<PathBuf>) {
        self.set_selection(path.into_iter().collect());
    }

    fn set_selection(&mut self, paths: Vec<PathBuf>) {
        if self.selected != paths {
            self.selected = paths;
            self.last_click = None;
            self.image = None;
        }
    }

    pub fn selected(&self) -> Option<&Path> {
        match self.selected.as_slice() {
            [path] => Some(path),
            _ => None,
        }
    }

    pub fn selection(&self) -> &[PathBuf] {
        &self.selected
    }

    pub fn selection_box(&self) -> Option<Rectangle> {
        self.selection_box
    }

    pub fn clear_selection_box(&mut self) {
        self.selection_box = None;
    }

    pub fn drag_selection(&mut self, size: Size, start: Point, point: Point) {
        let delta = point - start;
        if self.selection_box.is_none() && delta.x.abs().max(delta.y.abs()) < 4 {
            return;
        }
        let box_bounds = Rectangle::new(
            (start.x.min(point.x), start.y.min(point.y)).into(),
            (delta.x.abs() + 1, delta.y.abs() + 1).into(),
        );
        self.selection_box = box_bounds.intersection(Shell::work_area(size));
        let mut selected = Vec::new();
        if let (Some(selection), Some((_, _, slots))) = (self.selection_box, self.layout(size)) {
            selected.extend(
                slots
                    .into_iter()
                    .enumerate()
                    .filter(|(index, _)| {
                        self.icon_size
                            .grid(size)
                            .entry_bounds(*index)
                            .intersection(selection)
                            .is_some()
                    })
                    .filter_map(|(_, index)| index.map(|index| self.entries[index].path.clone())),
            );
        }
        self.set_selection(selected);
    }

    pub(super) fn invalidate(&mut self) {
        self.image = None;
    }

    pub fn double_click(&mut self, path: PathBuf) -> Option<PathBuf> {
        let now = Instant::now();
        if self.last_click.take().is_some_and(|(previous, time)| {
            path == previous && now.duration_since(time) < Duration::from_millis(450)
        }) {
            return Some(path);
        }
        self.last_click = Some((path, now));
        None
    }

    pub fn scroll(&mut self, size: Size, point: Point, lines: i32) -> bool {
        let Some((bounds, rows, _)) = self.layout(size) else {
            return false;
        };
        if !bounds.contains(point) {
            return false;
        }
        let columns = self.icon_size.grid(size).columns;
        let last = self.entries.len().saturating_sub(rows * columns);
        let step = (lines.unsigned_abs() as usize).div_ceil(3) * rows;
        let next = if lines < 0 {
            (self.offset + step).min(last)
        } else {
            self.offset.saturating_sub(step)
        };
        if next == self.offset {
            return false;
        }
        self.offset = next;
        self.image = None;
        true
    }
}

pub(super) fn context_panel<'a, A: Copy>(
    view: &ContextMenu<A>,
    cached: &'a mut Option<(Rectangle, Image)>,
    viewport: Area,
    fonts: &Fonts,
    settings: senin_display::Settings,
) -> Option<Panel<'a>> {
    let area = view.bounds(viewport);
    let bounds = Rectangle::new(
        (area.x as i32, area.y as i32).into(),
        (area.w as i32, area.h as i32).into(),
    );
    if cached
        .as_ref()
        .is_none_or(|(previous, _)| *previous != bounds)
    {
        let pixmap = tiny_skia::Pixmap::new(bounds.size.w as u32, bounds.size.h as u32)?;
        let mut canvas = Canvas::new(pixmap, 1.0, fonts);
        canvas.appearance(settings);
        view.paint(&mut canvas, Area::new(0.0, 0.0, area.w, area.h));
        let mut pixels = canvas.pixels.take();
        for color in pixels.chunks_exact_mut(4) {
            color.swap(0, 2);
        }
        *cached = Some((bounds, Image::new(bounds.size, pixels)));
    }
    Some(Panel {
        bounds,
        image: &cached.as_ref()?.1,
        slide_y: 0,
        opacity: 255,
    })
}

fn menu_viewport(size: Size) -> Area {
    Area::new(
        6.0,
        6.0,
        (size.w - 12).max(0) as f32,
        (Shell::work_area(size).size.h - 12).max(0) as f32,
    )
}

fn save_config(config: &Path, data: &[u8]) -> io::Result<()> {
    let temporary = config.with_extension(format!("tmp-{}", std::process::id()));
    if let Some(parent) = config.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&temporary, data)?;
    fs::rename(temporary, config)
}

fn desktop_config(name: &str) -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .map(|config| config.join("senin").join(name))
}

// Reserve every existing cell before placing new icons. Keep off-screen
// positions so a temporary resolution change never rewrites the saved layout.
fn assign_cells(
    entries: &[Entry],
    positions: &mut BTreeMap<PathBuf, GridCell>,
    rows: usize,
) -> bool {
    let mut occupied = BTreeSet::new();
    let mut placed = BTreeMap::new();
    for entry in entries {
        if let Some(&cell) = positions.get(&entry.path) {
            if occupied.insert(cell) {
                placed.insert(entry.path.clone(), cell);
            }
        }
    }
    let mut free = (0..)
        .map(|i| (i / rows, i % rows))
        .filter(|cell| !occupied.contains(cell));
    for entry in entries {
        if !placed.contains_key(&entry.path) {
            placed.insert(entry.path.clone(), free.next().unwrap());
        }
    }
    if *positions == placed {
        return false;
    }
    *positions = placed;
    true
}

fn load_positions(directory: &Path) -> BTreeMap<PathBuf, (usize, usize)> {
    let Some(config) = desktop_config("desktop-positions") else {
        return BTreeMap::new();
    };
    if !config
        .metadata()
        .is_ok_and(|info| info.is_file() && info.len() <= 1024 * 1024)
    {
        return BTreeMap::new();
    }
    let Ok(data) = fs::read(config) else {
        return BTreeMap::new();
    };
    let records: Vec<_> = data.split(|byte| *byte == 0).collect();
    records
        .chunks_exact(2)
        .filter_map(|record| {
            let (x, y) = std::str::from_utf8(record[0]).ok()?.split_once(' ')?;
            let name = Path::new(std::ffi::OsStr::from_bytes(record[1]));
            if name.file_name()? != name.as_os_str() {
                return None;
            }
            Some((directory.join(name), (x.parse().ok()?, y.parse().ok()?)))
        })
        .collect()
}

impl Shell {
    fn drag_icon(&self, entry: &Entry) -> Image {
        let tile = self.desktop_files.icon_size.tile();
        let mut bgra = vec![0; (tile.w * tile.h * 4) as usize];
        self.draw_desktop_entry(&mut bgra, tile.w, Point::default(), entry, None, false);
        Image::new(tile, bgra)
    }

    pub(crate) fn legacy_drag_icon(&self, paths: &[Vec<u8>]) -> Option<(Point, Image)> {
        let path = PathBuf::from(std::ffi::OsStr::from_bytes(paths.first()?));
        let mut label = path.file_name()?.to_string_lossy().into_owned();
        if paths.len() > 1 {
            label.push_str(&format!(" (+{})", paths.len() - 1));
        }
        let image = self.drag_icon(&Entry {
            inode: 0,
            label,
            folder: path.is_dir(),
            path,
            media: None,
        });
        Some((
            (
                image.size.w / 2,
                ART_TOP + self.desktop_files.icon_size.pixels() / 2,
            )
                .into(),
            image,
        ))
    }

    pub(crate) fn begin_desktop_drag(&mut self, size: Size) -> bool {
        let Some((bounds, _, slots)) = self.desktop_files.layout(size) else {
            return false;
        };
        let tile = self.desktop_files.icon_size.tile();
        let items: Vec<_> = slots
            .into_iter()
            .enumerate()
            .filter_map(|(slot, entry)| {
                let entry = &self.desktop_files.entries[entry?];
                if !self.desktop_files.selected.contains(&entry.path) {
                    return None;
                }
                let at = Rectangle::new(
                    bounds.loc + self.desktop_files.icon_size.grid(size).offset(slot),
                    tile,
                );
                Some((at, self.drag_icon(entry)))
            })
            .collect();
        if items.is_empty() {
            return false;
        }
        self.desktop_files.landing = None;
        self.desktop_files.drag = Some(items);
        self.desktop_files.image = None;
        true
    }

    pub(crate) fn draw_desktop_drag(&self, scene: &mut impl Scene, offset: Point) {
        if let Some(items) = &self.desktop_files.drag {
            for (bounds, image) in items {
                scene.overlay(Rectangle::new(bounds.loc + offset, bounds.size), image, 230);
            }
        }
    }

    fn label_lines(&self, name: &str, width: i32, compact: bool) -> (Vec<String>, bool) {
        let px = self.label_size(12., LINE);
        labels::lines(name, (width - 6) as f32, compact, |s| {
            senin_ui::emoji::symbols(s)
                .map(|symbol| symbol.advance(&self.font, px, 1.))
                .sum()
        })
    }

    pub(crate) fn expanded_label(&mut self, size: Size) -> Option<Panel<'_>> {
        let Some((cell, path)) = self.desktop_files.expansion(Instant::now()) else {
            self.desktop_files.expanded = None;
            return None;
        };
        if self
            .desktop_files
            .expanded
            .as_ref()
            .is_none_or(|(p, ..)| p != path)
        {
            let name = path.file_name()?.to_string_lossy();
            let area = Shell::work_area(size).size;
            let mut width = WIDTH;
            let lines = loop {
                let (lines, _) = self.label_lines(&name, width, false);
                if lines.len() as i32 * LINE + 8 <= area.h || width >= area.w - 8 {
                    break lines;
                }
                width = (width * 2).min(area.w - 8);
            };
            let h = (lines.len() as i32 * LINE + 8).min(area.h);
            let w = width + 4;
            let x = (cell.loc.x + (cell.size.w - w) / 2).clamp(0, area.w - w);
            let y = (cell.loc.y + cell.size.h - 2 * LINE - 4).min(area.h - h);
            let bounds = Rectangle::new((x, y).into(), (w, h).into());
            let mut pixels = vec![0; (w * h * 4) as usize];
            let selected = self.desktop_files.selected.contains(path);
            rounded(
                &mut pixels,
                w,
                Rectangle::from_size(bounds.size),
                8,
                if selected {
                    [42, 70, 102, 255]
                } else {
                    [27, 34, 46, 255]
                },
            );
            for (i, line) in lines.iter().enumerate() {
                if 4 + (i as i32 + 1) * LINE > h {
                    break;
                }
                self.draw_text(
                    &mut pixels,
                    w,
                    Rectangle::new((2, 4 + i as i32 * LINE).into(), (width, LINE).into()),
                    line,
                    LabelStyle {
                        size: 12.,
                        centered: true,
                        color: [244, 247, 251, 255],
                    },
                );
            }
            self.desktop_files.expanded =
                Some((path.clone(), bounds, Image::new(bounds.size, pixels)));
        }
        let (_, bounds, image) = self.desktop_files.expanded.as_ref()?;
        Some(Panel {
            bounds: *bounds,
            image,
            slide_y: 0,
            opacity: 255,
        })
    }

    pub(crate) fn desktop_items(&mut self, size: Size) -> Option<Panel<'_>> {
        self.desktop_files.settle_positions(size);
        let Some((bounds, _, slots)) = self.desktop_files.layout(size) else {
            self.desktop_files.clipped.clear();
            self.desktop_files.expanded = None;
            return None;
        };
        let entries = &self.desktop_files.entries;
        self.desktop_files.previews.request(
            slots
                .iter()
                .flatten()
                .map(|&i| (entries[i].path.as_path(), entries[i].media)),
        );
        if self
            .desktop_files
            .image
            .as_ref()
            .is_none_or(|(cached, _)| *cached != bounds)
        {
            self.desktop_files.expanded = None;
            let mut clipped = Vec::new();
            let width = bounds.size.w;
            let mut bgra = vec![0; (width * bounds.size.h * 4) as usize];
            for (index, entry) in slots.into_iter().enumerate().filter_map(|(index, slot)| {
                slot.map(|slot| (index, &self.desktop_files.entries[slot]))
            }) {
                let selected = self.desktop_files.selected.contains(&entry.path);
                if self
                    .desktop_files
                    .landing
                    .as_ref()
                    .is_some_and(|l| l.progress <= 0.75 && l.path == entry.path)
                    || (selected && self.desktop_files.dragging())
                {
                    continue;
                }
                let edit = self
                    .desktop_files
                    .name
                    .as_ref()
                    .filter(|edit| edit.path == entry.path);
                if self.draw_desktop_entry(
                    &mut bgra,
                    width,
                    self.desktop_files.icon_size.grid(size).offset(index),
                    entry,
                    edit,
                    selected,
                ) {
                    clipped.push((
                        self.desktop_files.icon_size.grid(size).entry_bounds(index),
                        entry.path.clone(),
                    ));
                }
            }
            self.desktop_files.clipped = clipped;
            self.desktop_files.image = Some((bounds, Image::new(bounds.size, bgra)));
        }
        Some(Panel {
            bounds,
            image: &self.desktop_files.image.as_ref()?.1,
            slide_y: 0,
            opacity: 255,
        })
    }
    fn draw_desktop_entry(
        &self,
        bgra: &mut [u8],
        width: i32,
        origin: Point,
        entry: &Entry,
        edit: Option<&NameEdit>,
        selected: bool,
    ) -> bool {
        let icon = self.desktop_files.icon_size;
        let size = icon.pixels();
        let cell = icon.tile();
        let Point { x, y } = origin;
        let (lines, clipped) = self.label_lines(&entry.label, WIDTH, true);
        let label_y = y + ART_TOP + size + 1;
        if selected {
            let count = if edit.is_some() {
                2
            } else {
                lines.len() as i32
            };
            // Leave room for two-line names and the rename field. Short labels
            // share a compact minimum width so adjacent folders line up.
            let highlight = if count == 1 {
                let px = self.label_size(12., LINE);
                let text: f32 = senin_ui::emoji::symbols(&lines[0])
                    .map(|symbol| symbol.advance(&self.font, px, 1.))
                    .sum();
                (text.ceil() as i32 + 16).clamp((size + 24).max(80), cell.w - 4)
            } else {
                cell.w - 4
            };
            rounded(
                bgra,
                width,
                Rectangle::new(
                    (x + (cell.w - highlight) / 2, y).into(),
                    (highlight, label_y - y + count * LINE + 1).into(),
                ),
                10,
                self.material([42, 70, 102, 210]),
            );
        }
        let style = LabelStyle {
            size: 12.,
            color: [244, 247, 251, 255],
            centered: true,
        };
        if let Some(edit) = edit {
            let bounds = Rectangle::new((x + 4, label_y).into(), (WIDTH, 2 * LINE).into());
            self.draw_input(
                bgra,
                width,
                bounds,
                &edit.field,
                &edit.text,
                "",
                style,
                true,
                false,
            );
        } else {
            for (i, line) in lines.iter().enumerate() {
                let loc = Point::from((x + 4, label_y + i as i32 * LINE));
                let size = (WIDTH, LINE).into();
                for (offset, color) in [(1, [16, 11, 8, 210]), (0, style.color)] {
                    self.draw_text(
                        bgra,
                        width,
                        Rectangle::new(loc + (0, offset).into(), size),
                        line,
                        LabelStyle { color, ..style },
                    );
                }
            }
        }
        let image = self.desktop_files.previews.artwork(
            &entry.path,
            entry.folder,
            entry.media,
            icon.artwork(),
        );
        let top = ART_TOP + (size - image.rgba().height() as i32) / 2;
        let w = image.rgba().width() as i32;
        super::assets::draw(bgra, width, x + (cell.w - w) / 2, y + top, w, image.bgra());
        clipped && edit.is_none()
    }
}

fn read_entries(directory: &Path) -> Vec<Entry> {
    let Ok(items) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut entries: Vec<_> = items
        .flatten()
        .filter_map(|item| {
            let label = item.file_name().to_string_lossy().into_owned();
            if label.starts_with('.') {
                return None;
            }
            let kind = item.file_type().ok()?;
            let path = item.path();
            let folder = kind.is_dir() || (kind.is_symlink() && path.is_dir());
            (folder || kind.is_file() || kind.is_symlink()).then_some(Entry {
                inode: item.ino(),
                media: if kind.is_file() {
                    thumbnails::Source::new(&path)
                } else {
                    None
                },
                path,
                label,
                folder,
            })
        })
        .collect();
    entries.sort_by(|a, b| {
        b.folder
            .cmp(&a.folder)
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
            .then_with(|| a.path.cmp(&b.path))
    });
    entries
}

#[test]
fn desktop_changes_leave_existing_icons_in_place() {
    let entry = |name: &str| Entry {
        inode: 0,
        path: name.into(),
        label: name.into(),
        folder: false,
        media: None,
    };
    let mut positions = BTreeMap::new();
    let mut entries = vec![entry("b"), entry("c"), entry("d")];
    assert!(assign_cells(&entries, &mut positions, 4));
    entries.remove(0);
    assert!(assign_cells(&entries, &mut positions, 4));
    assert_eq!(positions[Path::new("c")], (0, 1));
    assert_eq!(positions[Path::new("d")], (0, 2));
    entries.insert(0, entry("a"));
    positions.insert("d".into(), (7, 3));
    assert!(assign_cells(&entries, &mut positions, 4));
    assert_eq!(positions[Path::new("a")], (0, 0));
    assert_eq!(positions[Path::new("c")], (0, 1));
    assert_eq!(positions[Path::new("d")], (7, 3));
    assert!(!assign_cells(&entries, &mut positions, 2));
}

#[test]
fn landing_eases_from_the_grab_to_the_desktop_tile() {
    let mut landing = Landing {
        path: "example".into(),
        image: Image::new((112, 96).into(), vec![0; 112 * 96 * 4]),
        from: (58, 24).into(),
        to: Rectangle::new((18, 56).into(), (98, 84).into()),
        start: Instant::now(),
        progress: 0.,
    };
    assert_eq!(landing.panel().bounds.loc, landing.from);
    assert_eq!(landing.panel().bounds.size, landing.image.size);
    landing.progress = 0.5;
    assert_eq!(landing.panel().bounds.loc, (23, 52).into());
    assert_eq!(landing.panel().opacity, 230);
    landing.progress = 1.;
    assert_eq!(landing.panel().bounds, landing.to);
    assert_eq!(landing.panel().opacity, 0);
}

#[test]
fn desktop_size_round_trips_and_invalid_values_use_the_original_grid() {
    let path = env::temp_dir().join(format!("senin-icon-size-{}", std::process::id()));
    assert_eq!(IconSize::load(&path).tile(), (128, 87).into());
    for size in IconSize::ALL {
        save_config(&path, size.pixels().to_string().as_bytes()).unwrap();
        assert_eq!(IconSize::load(&path), size);
    }
    save_config(&path, b"99999").unwrap();
    assert_eq!(IconSize::load(&path), IconSize::default());
    fs::remove_file(path).unwrap();
}

#[test]
fn desktop_sizes_keep_artwork_inside_the_correct_hit_target() {
    for size in IconSize::ALL {
        let tile = size.tile();
        let (w, h) = thumbnails::dimensions(size.artwork());
        let preview = Size::from((w as i32, h as i32));
        let grid = size.grid((1920, 1080).into());
        let index = grid.rows + 2;
        let origin = grid.origin + grid.offset(index);
        assert_eq!(grid.cell(origin), (1, 2));
        let target = grid.entry_bounds(index);
        let x = (tile.w - preview.w) / 2;
        assert!(target.contains(origin + (x, 8).into()));
        assert!(target.contains(origin + (x + preview.w - 1, 7 + preview.h).into()));
        assert!(target.contains(origin + (tile.w / 2, tile.h - 16).into()));
        assert!(!target.contains(origin + (tile.w / 2, tile.h).into()));
    }
}

#[test]
fn desktop_size_menu_keeps_active_choice_and_all_rows_at_screen_edge() {
    let area = Area::new(6., 6., 788., 542.);
    for size in IconSize::ALL {
        let menu = size.menu((799., 599.));
        assert!(
            matches!(menu.selected_action(), Some(DesktopAction::Resize(active)) if active == size)
        );
        let bounds = menu.bounds(area);
        assert!(bounds.x + bounds.w <= area.x + area.w);
        assert!(bounds.y + bounds.h <= area.y + area.h);
        let mut choices = Vec::new();
        for y in 0..bounds.h as i32 {
            if let MenuInput::Activate(DesktopAction::Resize(hit)) =
                menu.click(bounds, (bounds.x + 45., bounds.y + y as f32))
            {
                if choices.last() != Some(&hit) {
                    choices.push(hit);
                }
            }
        }
        assert_eq!(choices, IconSize::ALL);
    }
}

#[test]
fn desktop_grid_balances_margins_and_round_trips_drop_targets() {
    for size in [(1920, 1080), (1366, 768), (640, 480), (2560, 1440)] {
        let area = Shell::work_area(size.into());
        for icon in IconSize::ALL {
            let grid = icon.grid(size.into());
            let last = grid.offset(grid.rows * grid.columns - 1);
            let right = area.size.w - grid.origin.x - last.x - grid.tile.w;
            let bottom = area.size.h - grid.origin.y - last.y - grid.tile.h;
            assert!((right - grid.origin.x).abs() <= 1 && right >= 16);
            assert!((bottom - grid.origin.y).abs() <= 1 && bottom >= 16);
            for index in 0..grid.rows * grid.columns {
                let target = grid.entry_bounds(index);
                for p in [
                    target.loc,
                    target.loc + (target.size.w - 1, target.size.h - 1).into(),
                ] {
                    assert_eq!(grid.cell(p), (index / grid.rows, index % grid.rows));
                }
            }
        }
    }
}
