mod assets;
mod installer;
mod photo;
#[cfg(test)]
mod tests;
mod view;

use apt::Task;
use catalog::{Package, PAGES};
use senin_display::{Configure, Event, Key, NamedKey as K, Settings};
use senin_software::{apt, catalog};
use senin_ui::{Area, Fonts, WindowControls};
use std::{io, os::unix::net::UnixStream, sync::mpsc, thread};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    Page(usize),
    Search,
    Clear,
    Open(usize),
    Action(usize),
    Remove(usize),
    All,
    Back,
    Photo(usize),
    Zoom,
    Step(i32),
    Refresh,
    Confirm,
    Cancel,
}

struct Location {
    page: usize,
    query: String,
    package: Option<String>,
    scroll: i32,
}

#[derive(Default)]
struct App {
    config: Option<Configure>,
    settings: Settings,
    chrome: WindowControls,
    hits: Vec<(Area, Hit)>,
    pressed: Option<Hit>,
    hover: Option<Hit>,
    page: usize,
    query: String,
    query_input: senin_ui::TextInput,
    search: bool,
    scroll: i32,
    limit: i32,
    history: senin_ui::Navigation<Location>,
    detail: Option<usize>,
    icons: assets::Icons,
    photos: Vec<photo::Photo>,
    shot: usize,
    zoom: bool,
    confirm: Option<Task>,
    request: Option<Task>,
    busy: bool,
    refreshing: bool,
    error: Option<String>,
    packages: Vec<Package>,
}

impl App {
    fn new() -> Self {
        Self {
            busy: true,
            query_input: senin_ui::TextInput::bytes(100),
            ..Self::default()
        }
    }
    fn filtered(&self) -> Vec<usize> {
        let q = self.query.to_lowercase();
        self.packages
            .iter()
            .enumerate()
            .filter(|(_, p)| p.matches(self.page, &q))
            .map(|(i, _)| i)
            .collect()
    }
    fn reload(&mut self, result: io::Result<Vec<Package>>) {
        self.busy = false;
        self.refreshing = false;
        self.hover = None;
        self.pressed = None;
        match result {
            Ok(packages) => {
                let id = self.detail.map(|i| self.packages[i].id.clone());
                self.packages = packages;
                self.detail = id.and_then(|id| self.packages.iter().position(|p| p.id == id));
                if self.detail.is_none() {
                    self.photos.clear();
                    self.zoom = false
                }
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }
    fn reset(&mut self) {
        self.detail = None;
        self.photos.clear();
        self.shot = 0;
        self.zoom = false;
        self.confirm = None;
        self.scroll = 0;
        self.hover = None;
        self.pressed = None;
    }
    fn step(&mut self, delta: i32) {
        if !self.photos.is_empty() {
            self.shot = (self.shot as i32 + delta).rem_euclid(self.photos.len() as i32) as usize;
        }
    }
    fn location(&self) -> Location {
        Location {
            page: self.page,
            query: self.query.clone(),
            package: self.detail.map(|i| self.packages[i].id.clone()),
            scroll: self.scroll,
        }
    }

    fn detail_page(&mut self, i: usize) {
        self.detail = Some(i);
        self.photos = self.packages[i]
            .shots
            .iter()
            .map(|(_, png)| photo::Photo::decode(png))
            .collect();
    }

    fn navigate(&mut self, forward: bool) {
        let Some(location) = self.history.go(forward, self.location()) else {
            return;
        };
        self.reset();
        self.search = false;
        self.query_input.reset();
        self.page = location.page;
        self.query = location.query;
        self.scroll = location.scroll;
        // A catalog refresh can reorder or remove packages.
        if let Some(id) = location.package {
            if let Some(i) = self.packages.iter().position(|p| p.id == id) {
                self.detail_page(i);
            }
        }
    }

    fn activate(&mut self, h: Hit) {
        self.search = matches!(h, Hit::Search | Hit::Clear);
        match h {
            Hit::Page(n) => {
                if self.page != n || self.detail.is_some() || !self.query.is_empty() {
                    self.history.leaving(self.location());
                }
                self.reset();
                self.page = n;
                self.query_input.reset();
                self.query.clear()
            }
            Hit::Search => {}
            Hit::Clear => {
                self.reset();
                self.query_input.reset();
                self.query.clear()
            }
            Hit::Open(i) => {
                self.history.leaving(self.location());
                self.reset();
                self.detail_page(i);
            }
            Hit::Back => self.navigate(false),
            Hit::Action(i) => {
                let p = &self.packages[i];
                if p.installed.is_some() && self.detail.is_none() && !p.pending {
                    self.activate(Hit::Open(i));
                } else if !self.busy {
                    self.confirm = if p.pending {
                        Some(Task::Upgrade(vec![p.id.clone()]))
                    } else if p.installed.is_none() {
                        Some(Task::Install(p.id.clone()))
                    } else if p.removable() {
                        Some(Task::Remove(p.id.clone()))
                    } else {
                        None
                    };
                }
            }
            Hit::Remove(i) => {
                let p = &self.packages[i];
                if self.detail == Some(i) && !self.busy && p.removable() {
                    self.confirm = Some(Task::Remove(p.id.clone()));
                }
            }
            Hit::Refresh => {
                if !self.busy {
                    self.busy = true;
                    self.refreshing = true;
                    self.error = None;
                    self.request = Some(Task::Refresh);
                }
            }
            Hit::All => {
                if !self.busy {
                    let ids: Vec<_> = self
                        .filtered()
                        .into_iter()
                        .filter(|&i| self.packages[i].pending)
                        .map(|i| self.packages[i].id.clone())
                        .collect();
                    if !ids.is_empty() {
                        self.confirm = Some(Task::Upgrade(ids))
                    }
                }
            }
            Hit::Confirm => {
                if let Some(task) = self.confirm.take() {
                    self.busy = true;
                    self.error = None;
                    self.request = Some(task);
                }
            }
            Hit::Photo(n) => self.shot = n,
            Hit::Zoom => self.zoom = !self.zoom,
            Hit::Step(n) => self.step(n),
            Hit::Cancel => self.confirm = None,
        }
        self.hover = None;
    }
    fn key(&mut self, key: Key, mods: senin_display::Modifiers, stream: &mut impl io::Write) {
        let ctrl = mods.ctrl;
        if self.confirm.is_some() {
            match key {
                Key::Named(K::Escape) => self.confirm = None,
                Key::Named(K::Enter) => self.activate(Hit::Confirm),
                _ => {}
            }
            return;
        }
        if let Some(forward) = senin_ui::navigation_direction(key, mods) {
            if self.zoom {
                self.zoom = false;
            } else {
                self.navigate(forward);
            }
            return;
        }
        if key == Key::Named(K::F5) && !self.zoom {
            self.activate(Hit::Refresh);
            return;
        }
        if self.zoom || self.detail.is_some() && !self.search {
            match key {
                Key::Named(K::Escape) if self.zoom => self.zoom = false,
                Key::Named(K::Escape | K::Backspace) => self.activate(Hit::Back),
                Key::Named(K::Left) => self.step(-1),
                Key::Named(K::Right) => self.step(1),
                Key::Named(K::Enter) if !self.photos.is_empty() => self.zoom = !self.zoom,
                Key::Text('f' | 'F') if ctrl && !self.zoom => {
                    self.search = true;
                    self.query_input.select_all()
                }
                _ => {}
            }
            return;
        }
        match key {
            Key::Text('f' | 'F') if ctrl => {
                self.search = true;
                self.query_input.select_all()
            }
            Key::Text(_) if !ctrl && !mods.alt && !mods.logo => {
                self.search = true;
                if self.query_input.key(&mut self.query, key, mods, stream) {
                    self.reset();
                }
            }
            Key::Text(_)
            | Key::Named(K::Backspace | K::Delete | K::Home | K::End | K::Left | K::Right)
                if self.search =>
            {
                if self.query_input.key(&mut self.query, key, mods, stream) {
                    self.reset();
                }
            }
            Key::Named(K::Escape) => {
                self.search = false;
                self.query_input.reset();
                self.query.clear();
                self.scroll = 0
            }
            Key::Named(K::Enter) if self.search && !self.query.is_empty() => {
                if let Some(i) = self.filtered().first().copied() {
                    self.activate(Hit::Open(i))
                }
            }
            Key::Named(K::Up) => self.activate(Hit::Page(self.page.saturating_sub(1))),
            Key::Named(K::Down) => self.activate(Hit::Page((self.page + 1).min(PAGES.len() - 1))),
            _ => {}
        }
    }
    fn input(&mut self, stream: &mut UnixStream, event: Event) -> io::Result<bool> {
        let hit = match event {
            Event::Motion { x, y } | Event::Button { x, y, .. } => self
                .hits
                .iter()
                .rev()
                .find(|(a, _)| a.contains((x as f32, y as f32)))
                .map(|(_, h)| *h),
            _ => None,
        };
        if self.confirm.is_none() && !self.zoom {
            if self.query_input.pointer(&event, hit == Some(Hit::Search)) {
                self.search = true;
                self.pressed = None;
                return Ok(true);
            }
            match &event {
                Event::ClipboardText(value) if self.search => {
                    if self.query_input.paste(&mut self.query, value) {
                        self.reset();
                    }
                    return Ok(true);
                }
                _ => {}
            }
        }
        if let Some(cfg) = self.config.filter(|_| !self.zoom && self.confirm.is_none()) {
            let w = cfg.width as f32;
            let drag = Area::new(
                0.,
                0.,
                if hit.is_none() { w } else { 0. },
                senin_ui::HEADER_HEIGHT,
            );
            if let Some(changed) = self.chrome.input(stream, &event, drag, w)? {
                self.pressed = None;
                self.hover = None;
                return Ok(changed);
            }
        }
        match event {
            Event::Configure(cfg) => {
                self.config = Some(cfg);
                self.pressed = None;
            }
            Event::Settings(s) => self.settings = s,
            Event::Motion { .. } => return Ok(std::mem::replace(&mut self.hover, hit) != hit),
            Event::Focus(false) => {
                self.hover = None;
                self.pressed = None;
            }
            Event::Button { pressed: true, .. } => {
                self.pressed = hit;
                if hit != Some(Hit::Search) {
                    self.search = false;
                }
            }
            Event::Button { pressed: false, .. } => {
                if let Some(h) = self.pressed.take().filter(|h| Some(*h) == hit) {
                    self.activate(h)
                }
            }
            Event::Key { key, modifiers } => self.key(key, modifiers, stream),
            Event::Scroll { lines } if self.confirm.is_none() => {
                if self.zoom {
                    self.step(-lines.signum())
                } else {
                    self.scroll = (self.scroll - lines.clamp(-30, 30) * 40).clamp(0, self.limit);
                    self.hover = None;
                }
            }
            _ => {}
        }
        Ok(true)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "--deb") {
        let path = std::env::args_os().nth(2).ok_or("Missing package file")?;
        return installer::run(path.into());
    }
    let args: Vec<_> = std::env::args().skip(1).collect();
    // Existing desktop shortcuts and notifications may still use the old entry point.
    if args == ["--updates"] || args == ["--drivers"] {
        use std::os::unix::process::CommandExt;
        return Err(std::process::Command::new(
            std::env::current_exe()?.with_file_name("senin-settings"),
        )
        .args(args)
        .exec()
        .into());
    }
    if args
        .first()
        .is_some_and(|s| s == "--apt" || s == "--desktop")
    {
        return Ok(apt::interactive(&args, "App Center")?);
    }
    let uninstall = match args.as_slice() {
        [flag, path] if flag == "--uninstall" => Some(
            senin_software::removal::Installations::scan()
                .resolve(std::path::Path::new(path))
                .ok_or("Unknown or protected application")?,
        ),
        _ => None,
    };
    let mut stream = UnixStream::connect(
        std::env::var_os(senin_display::DISPLAY_ENV).ok_or("Start App Center from Senin")?,
    )?;
    let fonts = Fonts::load()?;
    senin_display::hello_appearance(&mut stream)?;
    senin_display::title(&mut stream, "App Center")?;
    let mut reader = stream.try_clone()?;
    enum Message {
        Input(Event),
        Icons(assets::Icons),
        Photos(String, Vec<photo::Photo>),
        Loaded(io::Result<Vec<Package>>),
    }
    let (tx, rx) = mpsc::sync_channel(64);
    let input = tx.clone();
    thread::spawn(move || {
        while let Ok(e) = Event::read_from(&mut reader) {
            if input.send(Message::Input(e)).is_err() {
                return;
            }
        }
        let _ = input.send(Message::Input(Event::Close));
    });
    let logos = tx.clone();
    thread::spawn(move || {
        let _ = logos.send(Message::Icons(assets::icons()));
    });
    let images = tx.clone();
    let (select, selection) = mpsc::channel::<Option<String>>();
    thread::spawn(move || {
        let mut next = None;
        while let Some(mut item) = next.take().or_else(|| selection.recv().ok()) {
            for newer in selection.try_iter() {
                item = newer;
            }
            let Some(id) = item else { continue };
            let photos = assets::photos(&id, || {
                next = selection.try_recv().ok();
                next.is_none()
            });
            if next.is_none() && images.send(Message::Photos(id, photos)).is_err() {
                break;
            }
        }
    });
    let mut selected = None;
    let (submit, work) = mpsc::channel::<Task>();
    let mut standalone = uninstall.is_some();
    thread::spawn(move || {
        let mut result = if standalone {
            let Ok(task) = work.recv() else { return };
            task.execute().map(|_| Vec::new())
        } else {
            catalog::load()
        };
        while tx.send(Message::Loaded(result)).is_ok() {
            let Ok(task) = work.recv() else { break };
            result = task.execute().and_then(|_| catalog::load());
        }
    });
    let mut app = App::new();
    if let Some(target) = uninstall {
        app.busy = false;
        app.confirm = Some(Task::Uninstall(target));
    }
    if args == ["--app-updates"] {
        app.activate(Hit::Page(2));
    }
    'events: while let Ok(first) = rx.recv() {
        let mut dirty = false;
        for message in std::iter::once(first).chain(rx.try_iter()).take(32) {
            match message {
                Message::Input(Event::Close) => break 'events,
                Message::Input(e) => dirty |= app.input(&mut stream, e)?,
                Message::Icons(icons) => {
                    app.icons = icons;
                    dirty = true;
                }
                Message::Photos(id, photos) => {
                    if selected.as_ref() == Some(&id) && !photos.is_empty() {
                        app.photos = photos;
                        app.shot = 0;
                        dirty = true;
                    }
                }
                Message::Loaded(result) => {
                    if standalone && result.is_ok() {
                        break 'events;
                    }
                    standalone = false;
                    app.reload(result);
                    dirty = true;
                    break;
                }
            }
            if standalone && app.confirm.is_none() && !app.busy && app.error.is_none() {
                break 'events;
            }
            if let Some(task) = app.request.take() {
                submit.send(task)?;
            }
            // Rebuild hit regions before accepting another click on a changed view.
            if dirty && app.pressed.is_none() {
                break;
            }
        }
        let detail = app
            .detail
            .map(|i| &app.packages[i])
            .filter(|p| p.desktop && !p.native())
            .map(|p| &p.id);
        if detail != selected.as_ref() {
            selected = detail.cloned();
            let _ = select.send(selected.clone());
        }
        if let Some(cfg) = app.config.filter(|_| dirty) {
            let frame = view::draw(&mut app, cfg, &fonts)?;
            senin_display::present(&mut stream, cfg, frame.data())?;
        }
    }
    Ok(())
}
