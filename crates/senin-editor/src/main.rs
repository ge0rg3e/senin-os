mod buffer;
mod disk;
mod view;

use std::{
    env, io,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};

use buffer::{Buffer, Move};
use disk::OpenFile;
use senin_display::{Configure, Event, Key, Modifiers, NamedKey, DISPLAY_ENV};
use senin_ui::{Area, FilePicker, Fonts, Pick, Selection, WindowControls};
use tiny_skia::Pixmap;

type Error = Box<dyn std::error::Error>;

#[derive(Clone, Copy)]
enum Next {
    CloseTab,
    Close,
}

enum FileAction {
    Open,
    Save(Option<Next>),
}

enum Dialog {
    Find(String),
    Confirm(Next),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Tab(usize),
    CloseTab(usize),
    NewTab,
    Find,
    Open,
    Save,
    SaveAndContinue,
    Cancel,
    Discard,
    Submit,
}

struct Button {
    area: Area,
    label: &'static str,
    action: Action,
    primary: bool,
}

struct Document {
    buffer: Buffer,
    file: Option<OpenFile>,
    saved: String,
    top: usize,
    left: usize,
}
struct Editor {
    settings: senin_display::Settings,
    tabs: Vec<Option<Document>>,
    active: usize,
    home: PathBuf,
    buffer: Buffer,
    file: Option<OpenFile>,
    saved: String,
    status: Option<(String, bool)>,
    dialog: Option<Dialog>,
    picker: Option<(FilePicker, FileAction)>,
    top: usize,
    left: usize,
    position: (f32, f32),
    pressed: Option<Action>,
    selecting: bool,
    focused: bool,
    running: bool,
    cell: f32,
    config: Option<Configure>,
    fonts: Fonts,
    mono: Fonts,
    frame: Option<Pixmap>,
    chrome: WindowControls,
}

impl Editor {
    fn new(home: PathBuf) -> Result<Self, Error> {
        let mono = Fonts::monospace()?;
        let cell = mono.advance('M', view::TEXT_SIZE);
        Ok(Self {
            home,
            settings: Default::default(),
            tabs: vec![None],
            active: 0,
            buffer: Buffer::new(String::new()),
            file: None,
            saved: String::new(),
            status: None,
            dialog: None,
            picker: None,
            top: 0,
            left: 0,
            position: (-1.0, -1.0),
            pressed: None,
            selecting: false,
            focused: false,
            running: true,
            cell,
            config: None,
            fonts: Fonts::load()?,
            mono,
            frame: None,
            chrome: WindowControls::default(),
        })
    }

    fn activate(&mut self, i: usize) {
        if i == self.active {
            return;
        }
        let doc = self.tabs[i].take().unwrap();
        self.tabs[self.active] = Some(Document {
            buffer: std::mem::replace(&mut self.buffer, doc.buffer),
            file: std::mem::replace(&mut self.file, doc.file),
            saved: std::mem::replace(&mut self.saved, doc.saved),
            top: self.top,
            left: self.left,
        });
        self.active = i;
        self.top = doc.top;
        self.left = doc.left;
        self.status = None;
        self.dialog = None;
        self.reveal_cursor();
    }
    fn remove_tab(&mut self) {
        let i = self.active;
        self.activate(if i == 0 { 1 } else { i - 1 });
        self.tabs.remove(i);
        if self.active > i {
            self.active -= 1;
        }
    }
    fn dirty(&self) -> bool {
        self.buffer.text() != self.saved
    }

    fn title(&self) -> String {
        let name = self
            .file
            .as_ref()
            .and_then(|file| file.path.file_name())
            .map_or_else(|| "Untitled".into(), |name| name.to_string_lossy());
        format!(
            "{}{name} — Senin Editor",
            if self.dirty() { "• " } else { "" }
        )
    }

    fn load(&mut self, path: &Path) {
        match OpenFile::load(path) {
            Ok((file, text)) => {
                if self.file.is_some() || self.dirty() {
                    self.action(Action::NewTab);
                }
                senin_ui::remember(path);
                self.saved = text.clone();
                self.buffer = Buffer::new(text);
                self.file = Some(file);
                self.top = 0;
                self.left = 0;
                self.dialog = None;
                self.status = None;
            }
            Err(error) => self.status = Some((format!("Could not open file. {error}"), true)),
        }
    }

    fn pick(&mut self, action: FileAction) {
        if self.picker.is_some() {
            return;
        }
        let current = self.file.as_ref().map(|f| f.path.as_path());
        let directory = current.and_then(Path::parent).unwrap_or(&self.home);
        let mode = match action {
            FileAction::Open => Pick::File,
            FileAction::Save(_) => Pick::Save(
                current
                    .and_then(Path::file_name)
                    .unwrap_or("Untitled.txt".as_ref()),
            ),
        };
        self.status = None;
        self.dialog = None;
        match FilePicker::launch(mode, directory) {
            Ok(picker) => self.picker = Some((picker, action)),
            Err(error) => self.status = Some((format!("Could not open Files. {error}"), true)),
        }
    }

    fn picked(&mut self, action: FileAction, selection: io::Result<Option<Selection>>) {
        let selection = match selection {
            Ok(Some(selection)) => selection,
            Ok(None) => return,
            Err(error) => {
                self.status = Some((error.to_string(), true));
                return;
            }
        };
        let path = &selection.path;
        let FileAction::Save(after) = action else {
            self.load(path);
            return;
        };
        // Keep the original snapshot when Save As points at the current file.
        if selection.replace
            && self
                .file
                .as_ref()
                .is_some_and(|file| path.canonicalize().is_ok_and(|p| p == file.path))
        {
            self.save(after);
            return;
        }
        let result = if selection.replace {
            OpenFile::load(path).and_then(|(mut file, _)| {
                file.save(self.buffer.text())?;
                Ok(file)
            })
        } else {
            OpenFile::create(path, self.buffer.text())
        };
        match result {
            Ok(file) => {
                self.file = Some(file);
                self.saved(after);
            }
            Err(error) => self.status = Some((format!("Could not save file. {error}"), true)),
        }
    }

    fn save(&mut self, after: Option<Next>) {
        if self.file.is_some() && !self.dirty() {
            self.saved(after);
            return;
        }
        let Some(file) = &mut self.file else {
            self.pick(FileAction::Save(after));
            return;
        };
        match file.save(self.buffer.text()) {
            Ok(()) => self.saved(after),
            Err(error) => self.status = Some((format!("Could not save file. {error}"), true)),
        }
    }

    fn saved(&mut self, after: Option<Next>) {
        if let Some(file) = &self.file {
            senin_ui::remember(&file.path);
        }
        self.saved = self.buffer.text().into();
        self.dialog = None;
        self.status = Some(("Saved".into(), false));
        if let Some(next) = after {
            self.complete(next);
        }
    }

    fn submit(&mut self) {
        if let Some(Dialog::Find(q)) = &self.dialog {
            if q.is_empty() {
                return;
            }
            for line in 0..self.buffer.lines() {
                let s = self.buffer.line(line);
                if let Some(index) = s.find(q) {
                    let pos = s[..index].chars().count();
                    self.buffer.place(line, pos, false);
                    self.buffer.place(line, pos + q.chars().count(), true);
                    self.reveal_cursor();
                    self.dialog = None;
                    self.status = None;
                    return;
                }
            }
            self.status = Some(("No matches".into(), true));
        }
    }

    fn request(&mut self, next: Next) {
        self.status = None;
        if self.dirty() {
            self.dialog = Some(Dialog::Confirm(next));
        } else {
            self.complete(next);
        }
    }

    fn complete(&mut self, next: Next) {
        match next {
            Next::CloseTab if self.tabs.len() > 1 => self.remove_tab(),
            Next::CloseTab => self.running = false,
            Next::Close => {
                self.dialog = None;
                if let Some(i) = self.tabs.iter().position(|tab| {
                    tab.as_ref()
                        .is_some_and(|doc| doc.buffer.text() != doc.saved)
                }) {
                    let old = self.active;
                    self.remove_tab();
                    self.activate(if i > old { i - 1 } else { i });
                    self.request(Next::Close);
                } else {
                    self.running = false
                }
            }
        }
    }

    fn action(&mut self, action: Action) {
        match action {
            Action::Tab(i) | Action::CloseTab(i) if i >= self.tabs.len() => (),
            Action::Tab(i) => self.activate(i),
            Action::NewTab => {
                self.tabs.push(Some(Document {
                    buffer: Buffer::new(String::new()),
                    file: None,
                    saved: String::new(),
                    top: 0,
                    left: 0,
                }));
                self.activate(self.tabs.len() - 1);
            }
            Action::CloseTab(i) => {
                self.activate(i);
                self.request(Next::CloseTab);
            }
            Action::Find => self.dialog = Some(Dialog::Find(String::new())),
            Action::Open => self.pick(FileAction::Open),
            Action::Save => self.save(None),
            Action::SaveAndContinue => {
                if let Some(Dialog::Confirm(next)) = self.dialog {
                    self.save(Some(next));
                }
            }
            Action::Cancel => {
                self.dialog = None;
                self.status = None;
            }
            Action::Discard => {
                if let Some(Dialog::Confirm(next)) = self.dialog {
                    self.complete(next);
                }
            }
            Action::Submit => self.submit(),
        }
    }

    fn key(&mut self, key: Key, mods: Modifiers) {
        if let Some(dialog) = &mut self.dialog {
            match (key, dialog) {
                (Key::Named(NamedKey::Escape), _) => self.action(Action::Cancel),
                (Key::Named(NamedKey::Enter), Dialog::Find(_)) => self.submit(),
                (Key::Named(NamedKey::Enter), Dialog::Confirm(_)) => {
                    self.action(Action::SaveAndContinue)
                }
                (Key::Named(NamedKey::Backspace), Dialog::Find(value)) => {
                    value.pop();
                    self.status = None;
                }
                (Key::Text('a' | 'A'), Dialog::Find(value)) if mods.ctrl => {
                    value.clear();
                    self.status = None;
                }
                (Key::Text(ch), Dialog::Find(value))
                    if !mods.ctrl && !mods.alt && !mods.logo && value.len() < 4096 =>
                {
                    value.push(ch);
                    self.status = None;
                }
                _ => {}
            }
            return;
        }
        if mods.ctrl && !mods.alt && !mods.logo {
            match key {
                Key::Named(NamedKey::Tab) => self.activate((self.active + 1) % self.tabs.len()),
                Key::Text('t' | 'T' | 'n' | 'N') => self.action(Action::NewTab),
                Key::Text('w' | 'W') => self.request(Next::CloseTab),
                Key::Text('f' | 'F') => self.action(Action::Find),
                Key::Text('s' | 'S') if mods.shift => self.pick(FileAction::Save(None)),
                Key::Text('s' | 'S') => self.save(None),
                Key::Text('o' | 'O') => self.pick(FileAction::Open),
                Key::Text('a' | 'A') => self.buffer.select_all(),
                Key::Text('z' | 'Z' | 'y' | 'Y') => {
                    if mods.shift || matches!(key, Key::Text('y' | 'Y')) {
                        self.buffer.redo();
                    } else {
                        self.buffer.undo();
                    }
                    self.status = None;
                }
                _ => {}
            }
        }
        if mods.alt || mods.logo {
            return;
        }
        match key {
            Key::Named(NamedKey::Backspace) if !mods.ctrl => self.delete(true),
            Key::Named(NamedKey::Delete) if !mods.ctrl => self.delete(false),
            Key::Named(NamedKey::Enter) if !mods.ctrl => self.insert("\n"),
            Key::Named(NamedKey::Tab) if !mods.ctrl => self.insert("    "),
            Key::Named(NamedKey::Left) => self.buffer.move_cursor(Move::Left, mods.shift),
            Key::Named(NamedKey::Right) => self.buffer.move_cursor(Move::Right, mods.shift),
            Key::Named(NamedKey::Up) => self.buffer.move_cursor(Move::Up, mods.shift),
            Key::Named(NamedKey::Down) => self.buffer.move_cursor(Move::Down, mods.shift),
            Key::Named(NamedKey::Home) => self.buffer.move_cursor(
                if mods.ctrl {
                    Move::Start
                } else {
                    Move::LineStart
                },
                mods.shift,
            ),
            Key::Named(NamedKey::End) => self.buffer.move_cursor(
                if mods.ctrl { Move::End } else { Move::LineEnd },
                mods.shift,
            ),
            Key::Text(ch) if !mods.ctrl => self.insert(ch.encode_utf8(&mut [0; 4])),
            _ => {}
        }
        self.reveal_cursor();
    }

    fn insert(&mut self, text: &str) {
        self.status =
            (!self.buffer.insert(text)).then(|| ("Editor supports files up to 1 MiB".into(), true));
    }

    fn delete(&mut self, backward: bool) {
        self.buffer.delete(backward);
        self.status = None;
    }

    fn reveal_cursor(&mut self) {
        let layout = self.layout();
        let (row, column) = self.buffer.cursor();
        if row < self.top {
            self.top = row;
        }
        if row >= self.top + layout.rows {
            self.top = row + 1 - layout.rows;
        }
        if column < self.left {
            self.left = column;
        }
        if column >= self.left + layout.columns {
            self.left = column + 1 - layout.columns;
        }
    }

    fn point_body(&mut self, selecting: bool) {
        let layout = self.layout();
        let column = ((self.position.0 - layout.body.x) / self.cell)
            .round()
            .max(0.0) as usize;
        let row = ((self.position.1 - layout.body.y) / view::LINE_HEIGHT)
            .floor()
            .max(0.0) as usize;
        self.buffer
            .place(self.top + row, self.left + column, selecting);
    }

    fn button(&mut self, pressed: bool) {
        let layout = self.layout();
        let action = self
            .buttons(layout)
            .into_iter()
            .find(|button| button.area.contains(self.position))
            .map(|button| button.action);
        if pressed {
            self.pressed = action;
            self.selecting =
                self.dialog.is_none() && action.is_none() && layout.body.contains(self.position);
            if self.selecting {
                self.point_body(false);
            }
        } else {
            self.selecting = false;
            if let Some(original) = self
                .pressed
                .take()
                .filter(|original| action == Some(*original))
            {
                self.action(original);
            }
        }
    }

    fn event(&mut self, event: Event, stream: &mut UnixStream) -> io::Result<()> {
        match event {
            Event::Settings(s) => {
                self.settings = s;
                self.cell = self.mono.advance(
                    'M',
                    view::TEXT_SIZE
                        * match s.get(senin_display::Setting::LargeText) {
                            1 => 1.1,
                            2 => 0.9,
                            _ => 1.,
                        },
                );
                self.reveal_cursor();
            }
            Event::Configure(config) => {
                self.config = Some(config);
                self.reveal_cursor();
            }
            Event::Focus(focused) => {
                self.focused = focused;
                if !focused {
                    self.pressed = None;
                    self.selecting = false;
                }
            }
            Event::Close => {
                self.picker = None;
                self.request(Next::Close);
            }
            // Keep the pending selection bound to this tab until Files returns.
            _ if self.picker.is_some() => {}
            Event::Motion { x, y } => {
                self.position = (x as f32, y as f32);
                if self.selecting && x >= 0 && y >= 0 {
                    self.point_body(true);
                }
            }
            Event::Button { x, y, pressed } => {
                self.position = (x as f32, y as f32);
                self.button(pressed);
            }
            Event::Scroll { lines } if self.dialog.is_none() => {
                self.top = self
                    .top
                    .saturating_add_signed(lines.saturating_mul(-3) as isize)
                    .min(self.buffer.lines().saturating_sub(self.layout().rows));
            }
            Event::Key { key, modifiers } => {
                if modifiers.ctrl && !modifiers.alt && !modifiers.logo {
                    match key {
                        Key::Text('c' | 'C' | 'x' | 'X') if self.dialog.is_none() => {
                            if let Some(text) = self.buffer.selected_text() {
                                senin_display::copy_text(stream, text)?;
                                if matches!(key, Key::Text('x' | 'X')) {
                                    self.delete(false);
                                    self.reveal_cursor();
                                }
                            }
                            return Ok(());
                        }
                        Key::Text('v' | 'V')
                            if !matches!(self.dialog, Some(Dialog::Confirm(_))) =>
                        {
                            return senin_display::paste_text(stream);
                        }
                        _ => {}
                    }
                }
                self.key(key, modifiers);
            }
            Event::ClipboardText(text) if self.focused && !text.is_empty() => {
                match &mut self.dialog {
                    Some(Dialog::Find(value)) => {
                        let line = text.lines().next().unwrap_or_default();
                        let available = 4096usize.saturating_sub(value.len());
                        let length = line.floor_char_boundary(line.len().min(available));
                        value.push_str(&line[..length]);
                        self.status = None;
                    }
                    Some(Dialog::Confirm(_)) => {}
                    None => {
                        self.insert(&text);
                        self.reveal_cursor();
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn main() -> Result<(), Error> {
    let address =
        env::var_os(DISPLAY_ENV).ok_or("start Senin Editor in a Senin desktop session")?;
    let mut stream = UnixStream::connect(address)?;
    senin_display::hello_appearance(&mut stream)?;
    let mut speech = senin_display::FocusLabel::default();
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or(env::current_dir()?);
    let mut editor = Editor::new(home)?;
    if let Some(path) = env::args_os().nth(1) {
        editor.load(Path::new(&path));
    }
    let mut title = editor.title();
    senin_display::title(&mut stream, &title)?;
    let mut input = stream.try_clone()?;
    let (events, receiver) = mpsc::sync_channel(64);
    thread::spawn(move || loop {
        let event = Event::read_from(&mut input);
        let ended = event.is_err();
        if events.send(event).is_err() || ended {
            break;
        }
    });
    loop {
        let event = if editor.picker.is_some() {
            match receiver.recv_timeout(FilePicker::POLL) {
                Ok(event) => Some(event),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => None,
            }
        } else {
            let Ok(event) = receiver.recv() else { break };
            Some(event)
        };
        if let Some(result) = editor.picker.as_mut().and_then(|(picker, _)| picker.poll()) {
            let (_, action) = editor.picker.take().unwrap();
            editor.picked(action, result);
            if !editor.running {
                return Ok(());
            }
        } else if event.is_none() {
            continue;
        }
        for event in event.into_iter().chain(receiver.try_iter().take(63)) {
            match event {
                Ok(event) => {
                    speech.event(&event);
                    let width = editor.config.map_or(900.0, |config| config.width as f32);
                    let layout = editor.layout();
                    let mut title = layout.title;
                    if let Event::Button { x, y, .. } = &event {
                        if editor
                            .buttons(layout)
                            .iter()
                            .any(|b| b.area.contains((*x as f32, *y as f32)))
                        {
                            title.w = 0.;
                        }
                    }
                    if editor
                        .chrome
                        .input(&mut stream, &event, title, width)?
                        .is_none()
                    {
                        editor.event(event, &mut stream)?;
                    }
                }
                Err(error) if disconnected(&error) => return Ok(()),
                Err(error) => return Err(error.into()),
            }
            if !editor.running {
                return Ok(());
            }
        }
        let next_title = editor.title();
        let draw = (|| {
            speech.update(&mut stream, || {
                if editor.dialog.is_some() {
                    return "File dialog".into();
                }
                let (row, column) = editor.buffer.cursor();
                let line: String = editor.buffer.line(row).chars().take(180).collect();
                format!("Line {}, column {}. {line}", row + 1, column + 1)
            })?;
            if title != next_title {
                senin_display::title(&mut stream, &next_title)?;
                title = next_title;
            }
            editor.present(&mut stream)
        })();
        if let Err(error) = draw {
            if disconnected(&error) {
                return Ok(());
            }
            return Err(error.into());
        }
    }
    Ok(())
}

fn disconnected(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::UnexpectedEof | io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
    )
}

#[test]
fn closing_checks_each_dirty_document_and_cancel_keeps_text() {
    let mut editor = Editor::new(std::env::temp_dir()).unwrap();
    editor.insert("first");
    editor.action(Action::NewTab);
    editor.insert("second");
    editor.action(Action::CloseTab(10));
    assert!(editor.dialog.is_none());
    editor.request(Next::Close);
    assert!(matches!(editor.dialog, Some(Dialog::Confirm(Next::Close))));
    editor.action(Action::Cancel);
    assert_eq!(editor.buffer.text(), "second");
    editor.request(Next::Close);
    editor.action(Action::Discard);
    assert!(editor.running);
    assert_eq!(editor.buffer.text(), "first");
    assert!(matches!(editor.dialog, Some(Dialog::Confirm(Next::Close))));
    editor.action(Action::Cancel);
    assert!(editor.dirty());
}

#[test]
fn save_on_close_requires_a_successful_selection_and_write() {
    use std::fs;
    let home = env::temp_dir();
    let path = home.join(format!("senin-picker-{}.txt", std::process::id()));
    let mut editor = Editor::new(home).unwrap();
    editor.insert("typed");
    let save = || FileAction::Save(Some(Next::Close));
    editor.picked(save(), Ok(None));
    assert!(editor.running && editor.dirty());
    let select = |replace| {
        Ok(Some(Selection {
            path: path.clone(),
            replace,
        }))
    };
    fs::write(&path, "original").unwrap();
    editor.picked(save(), select(false));
    assert!(editor.running && editor.dirty());
    assert_eq!(fs::read_to_string(&path).unwrap(), "original");
    editor.picked(save(), select(true));
    assert!(!editor.running);
    assert_eq!(fs::read_to_string(&path).unwrap(), "typed");
    fs::remove_file(path).unwrap();
}

#[test]
fn save_as_current_path_detects_edits_on_disk() {
    use std::fs;
    let home = env::temp_dir();
    let path = home.join(format!("senin-modified-{}.txt", std::process::id()));
    fs::write(&path, "old").unwrap();
    let mut editor = Editor::new(home).unwrap();
    editor.load(&path);
    editor.insert("typed");
    fs::write(&path, "external").unwrap();
    editor.picked(
        FileAction::Save(None),
        Ok(Some(Selection {
            path: path.clone(),
            replace: true,
        })),
    );
    assert!(editor.dirty());
    assert_eq!(fs::read_to_string(&path).unwrap(), "external");
    fs::remove_file(path).unwrap();
}
