use senin_software::{apt, catalog, desktop, drivers};
mod assets;
mod photo;
#[cfg(test)]
mod tests;
mod view;

use apt::Task;
use catalog::{Package, DRIVERS, PAGES};
use desktop::{Desktop, Status};
use senin_display::{Configure, Event, Key, NamedKey as K, Settings};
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
    ScanDrivers,
    InstallDriver(usize),
    CheckDesktop,
    UpdateDesktop,
    RollbackDesktop,
    Confirm,
    Cancel,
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
    search: bool,
    scroll: i32,
    limit: i32,
    previous: i32,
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
    desktop: Desktop,
    drivers: Option<io::Result<Vec<drivers::Card>>>,
    scanning: bool,
}

impl App {
    fn new() -> Self {
        Self {
            busy: true,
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
        self.drivers = None;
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
    fn activate(&mut self, h: Hit) {
        self.search = matches!(h, Hit::Search | Hit::Clear);
        match h {
            Hit::Page(n) => {
                self.reset();
                self.page = n;
                if n == DRIVERS {
                    self.drivers = None;
                }
                self.query.clear()
            }
            Hit::Search => {
                if self.page == DRIVERS {
                    self.activate(Hit::Page(0));
                    self.search = true;
                }
            }
            Hit::Clear => {
                self.reset();
                self.query.clear()
            }
            Hit::Open(i) => {
                self.previous = self.scroll;
                self.reset();
                self.detail = Some(i);
                self.photos = self.packages[i]
                    .shots
                    .iter()
                    .map(|(_, png)| photo::Photo::decode(png))
                    .collect();
            }
            Hit::Back => {
                self.reset();
                self.scroll = self.previous;
            }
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
            Hit::ScanDrivers => {
                if !self.busy && !self.scanning {
                    self.drivers = None;
                    self.scroll = 0;
                }
            }
            Hit::InstallDriver(i) => {
                if self.page == DRIVERS && !self.busy && !self.scanning {
                    self.confirm = self
                        .drivers
                        .as_ref()
                        .and_then(|result| result.as_ref().ok())
                        .and_then(|cards| cards.get(i))
                        .and_then(|card| card.install)
                        .map(Task::Driver);
                }
            }
            Hit::CheckDesktop => {
                if self.desktop.can_check() {
                    self.desktop.status = Status::Idle;
                }
            }
            Hit::UpdateDesktop => {
                if !self.busy && matches!(self.desktop.status, Status::Available(_)) {
                    self.confirm = Some(Task::UpdateDesktop);
                }
            }
            Hit::RollbackDesktop => {
                if !self.busy && self.desktop.can_check() && self.desktop.previous.is_some() {
                    self.confirm = Some(Task::RollbackDesktop);
                }
            }
            Hit::Refresh => {
                if self.page == 2 && self.confirm.is_none() && self.desktop.can_check() {
                    self.desktop.status = Status::Idle;
                }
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
                    if task.is_desktop() {
                        self.desktop.status = Status::Applying;
                    }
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
    fn key(&mut self, key: Key, ctrl: bool) {
        if self.confirm.is_some() {
            match key {
                Key::Named(K::Escape) => self.confirm = None,
                Key::Named(K::Enter) => self.activate(Hit::Confirm),
                _ => {}
            }
            return;
        }
        if key == Key::Named(K::F5) && !self.zoom {
            self.activate(Hit::Refresh);
            return;
        }
        if self.page == DRIVERS && matches!(key, Key::Text(_)) {
            self.activate(Hit::Search);
        }
        if self.zoom || self.detail.is_some() && !self.search {
            match key {
                Key::Named(K::Escape) if self.zoom => self.zoom = false,
                Key::Named(K::Escape | K::Backspace) => self.activate(Hit::Back),
                Key::Named(K::Left) => self.step(-1),
                Key::Named(K::Right) => self.step(1),
                Key::Named(K::Enter) if !self.photos.is_empty() => self.zoom = !self.zoom,
                Key::Text('f') if ctrl && !self.zoom => self.search = true,
                _ => {}
            }
            return;
        }
        match key {
            Key::Text('f') if ctrl => self.search = true,
            Key::Text(ch) if !ctrl && !ch.is_control() && self.query.len() < 100 => {
                self.reset();
                self.search = true;
                self.query.push(ch)
            }
            Key::Named(K::Backspace) => {
                self.reset();
                self.query.pop();
            }
            Key::Named(K::Escape) => {
                self.search = false;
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
            Event::Key { key, modifiers } => self.key(key, modifiers.ctrl),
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
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args
        .first()
        .is_some_and(|s| s == "--apt" || s == "--desktop")
    {
        return Ok(apt::interactive(&args, "Software")?);
    }
    let mut stream = UnixStream::connect(
        std::env::var_os(senin_display::DISPLAY_ENV).ok_or("Start Software from Senin")?,
    )?;
    let fonts = Fonts::load()?;
    senin_display::hello_appearance(&mut stream)?;
    senin_display::title(&mut stream, "Software")?;
    let mut reader = stream.try_clone()?;
    enum Message {
        Input(Event),
        Icons(assets::Icons),
        Photos(String, Vec<photo::Photo>),
        Loaded(io::Result<Vec<Package>>),
        Desktop(Desktop),
        Drivers(io::Result<Vec<drivers::Card>>),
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
    let checks = tx.clone();
    let (submit, work) = mpsc::channel::<Task>();
    thread::spawn(move || {
        let mut result = catalog::load();
        while tx.send(Message::Loaded(result)).is_ok() {
            let Ok(task) = work.recv() else { break };
            result = task.execute().and_then(|_| catalog::load());
        }
    });
    let mut app = App::new();
    if args == ["--updates"] {
        app.activate(Hit::Page(2));
    } else if args == ["--drivers"] {
        app.activate(Hit::Page(DRIVERS));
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
                Message::Drivers(result) => {
                    app.scanning = false;
                    app.drivers = Some(result);
                    app.hover = None;
                    app.pressed = None;
                    dirty = true;
                }
                Message::Desktop(desktop) => {
                    app.desktop = desktop;
                    dirty = true;
                }
                Message::Loaded(result) => {
                    if app.desktop.status == Status::Applying {
                        app.desktop.finish(senin_update::current());
                    }
                    app.reload(result);
                    dirty = true;
                    break;
                }
            }
            if let Some(task) = app.request.take() {
                submit.send(task)?;
            }
            // Rebuild hit regions before accepting another click on a changed view.
            if dirty && app.pressed.is_none() {
                break;
            }
        }
        if app.page == DRIVERS && !app.busy && !app.scanning && app.drivers.is_none() {
            app.scanning = true;
            let tx = checks.clone();
            thread::spawn(move || {
                let _ = tx.send(Message::Drivers(drivers::scan()));
            });
        }
        if app.page == 2 && app.desktop.status == Status::Idle {
            app.desktop.status = Status::Checking;
            let tx = checks.clone();
            thread::spawn(move || {
                let _ = tx.send(Message::Desktop(Desktop::check()));
            });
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
