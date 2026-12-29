mod view;
use senin_display::{Configure, Event, Key, NamedKey as K, Settings};
use senin_task_manager::{
    process::{self, Id, Processes, Task},
    Device, Sampler, Snapshot,
};
use senin_ui::{Area, Fonts, WindowControls};
use std::{
    collections::VecDeque,
    io,
    os::unix::net::UnixStream,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Page(bool),
    Device(Device),
    Pause,
    Interval,
    Search,
    Clear,
    Column(usize),
    Row(Id),
    End,
    Cancel,
    Confirm,
    Rate(u64),
}
struct Target {
    id: Id,
    name: String,
    path: String,
}
struct App {
    config: Option<Configure>,
    settings: Settings,
    chrome: WindowControls,
    snapshots: VecDeque<Snapshot>,
    tasks: Vec<Task>,
    order: Vec<usize>,
    history: senin_ui::Navigation<bool>,
    processes: bool,
    device: Device,
    device_scroll: usize,
    device_rows: usize,
    paused: bool,
    interval: u64,
    popup: bool,
    sort: usize,
    desc: bool,
    selected: Option<Id>,
    searching: bool,
    query: String,
    query_input: senin_ui::TextInput,
    scroll: usize,
    core_scroll: usize,
    rows: usize,
    cols: usize,
    visible_cores: usize,
    hits: Vec<(Area, Hit)>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    pointer: (f32, f32),
    confirm: Option<Target>,
    notice: String,
}
impl Default for App {
    fn default() -> Self {
        Self {
            config: None,
            settings: Settings::default(),
            chrome: WindowControls::default(),
            snapshots: VecDeque::new(),
            tasks: vec![],
            order: vec![],
            history: Default::default(),
            processes: false,
            device: Device::Cpu,
            device_scroll: 0,
            device_rows: 1,
            paused: false,
            interval: 1,
            popup: false,
            sort: 2,
            desc: true,
            selected: None,
            searching: false,
            query: String::new(),
            query_input: senin_ui::TextInput::bytes(160),
            scroll: 0,
            core_scroll: 0,
            rows: 1,
            cols: 1,
            visible_cores: 1,
            hits: vec![],
            hover: None,
            pressed: None,
            pointer: (-1., -1.),
            confirm: None,
            notice: String::new(),
        }
    }
}
impl App {
    fn has_gpu(&self) -> bool {
        self.snapshots.back().is_some_and(|s| {
            let gpu = &s.resources[1];
            gpu.usage.is_some() || gpu.capacity.is_some() || gpu.temperature.is_some()
        })
    }

    fn devices(&self) -> Vec<Device> {
        let mut devices = vec![Device::Cpu];
        if self.has_gpu() {
            devices.push(Device::Gpu);
        }
        devices.push(Device::Memory);
        if let Some(snapshot) = self.snapshots.back() {
            devices.extend(snapshot.disks.keys().copied().map(Device::Disk));
        }
        devices.push(Device::Network);
        devices
    }

    fn process_columns(&self, width: f32) -> &'static [usize] {
        if width < 670. {
            &[0, 1, 2, 3]
        } else if !self.has_gpu() {
            &[0, 1, 2, 3, 6]
        } else if width < 785. {
            &[0, 1, 2, 3, 4, 6]
        } else {
            &[0, 1, 2, 3, 4, 5, 6]
        }
    }

    fn sample(&mut self, snapshot: Snapshot, tasks: Vec<Task>) {
        if snapshot.resource(self.device).is_none() {
            self.device = Device::Cpu;
            self.device_scroll = 0;
        }
        self.snapshots.push_back(snapshot);
        if self.snapshots.len() > 60 {
            self.snapshots.pop_front();
        }
        let mut resort = !tasks.is_empty();
        if !self.has_gpu() {
            if self.device == Device::Gpu {
                self.device = Device::Cpu;
            }
            if matches!(self.sort, 4 | 5) {
                self.sort = 2;
                self.desc = true;
                resort = true;
            }
        }
        if !tasks.is_empty() {
            self.tasks = tasks;
        }
        if resort {
            self.sorted();
        }
    }

    fn sorted(&mut self) {
        let q = self.query.to_lowercase();
        self.order = self
            .tasks
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                q.is_empty()
                    || t.name.to_lowercase().contains(&q)
                    || t.id.pid.to_string().contains(&q)
                    || t.path.to_lowercase().contains(&q)
            })
            .map(|(i, _)| i)
            .collect();
        self.order.sort_by(|&a, &b| {
            let (a, b) = (&self.tasks[a], &self.tasks[b]);
            let cmp = match self.sort {
                0 => a.name.cmp(&b.name),
                1 => a.id.pid.cmp(&b.id.pid),
                k => match (a.usage[k - 2], b.usage[k - 2]) {
                    (Some(x), Some(y)) => x.total_cmp(&y),
                    (x, y) => return y.is_some().cmp(&x.is_some()).then(a.id.cmp(&b.id)),
                },
            };
            (if self.desc { cmp.reverse() } else { cmp }).then(a.id.cmp(&b.id))
        });
        if !self
            .order
            .iter()
            .any(|&i| Some(self.tasks[i].id) == self.selected)
        {
            self.selected = None;
        }
        self.scroll = self.scroll.min(self.order.len().saturating_sub(self.rows));
    }
    fn hit(&self) -> Option<Hit> {
        self.hits
            .iter()
            .rev()
            .find(|(area, _)| area.contains(self.pointer))
            .map(|p| p.1)
    }
    fn filter(&mut self) {
        self.scroll = 0;
        self.selected = None;
        self.notice.clear();
        self.sorted()
    }
    fn activate(&mut self, hit: Hit) {
        self.searching = hit == Hit::Search || hit == Hit::Clear;
        self.popup = hit == Hit::Interval && !self.popup;
        match hit {
            Hit::Page(p) => {
                if p != self.processes {
                    self.history.leaving(self.processes);
                    self.processes = p;
                }
            }
            Hit::Device(i) => {
                self.device = i;
                self.core_scroll = 0;
            }
            Hit::Pause => self.paused = !self.paused,
            Hit::Rate(rate) => {
                if rate != self.interval {
                    self.interval = rate;
                    if let Some(latest) = self.snapshots.pop_back() {
                        self.snapshots.clear();
                        self.snapshots.push_back(latest);
                    }
                }
            }
            Hit::Column(k) => {
                self.desc = if self.sort == k { !self.desc } else { k > 1 };
                self.sort = k;
                self.scroll = 0;
                self.sorted()
            }
            Hit::Row(id) => {
                self.selected = Some(id);
                self.notice.clear();
            }
            Hit::Clear => {
                self.query_input.reset();
                self.query.clear();
                self.filter()
            }
            Hit::End => {
                if let Some(t) = self
                    .tasks
                    .iter()
                    .find(|t| Some(t.id) == self.selected && t.allowed)
                {
                    self.confirm = Some(Target {
                        id: t.id,
                        name: t.name.clone(),
                        path: t.path.clone(),
                    });
                }
            }
            Hit::Cancel => self.confirm = None,
            Hit::Confirm => {
                if let Some(t) = self.confirm.take() {
                    self.notice = match process::terminate(t.id, &t.path) {
                        Ok(()) => {
                            format!("Termination requested for {} (PID {})", t.name, t.id.pid)
                        }
                        Err(e) => format!("Could not end process · {e}"),
                    };
                    self.selected = None;
                    self.paused = false;
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, key: Key, mods: senin_display::Modifiers, stream: &mut impl io::Write) {
        let ctrl = mods.ctrl;
        if self.confirm.is_some() {
            match key {
                Key::Named(K::Escape) => self.activate(Hit::Cancel),
                Key::Named(K::Enter) => self.activate(Hit::Confirm),
                _ => {}
            }
            return;
        }
        if self.popup {
            self.popup = false;
            return;
        }
        if let Some(forward) = senin_ui::navigation_direction(key, mods) {
            if let Some(page) = self.history.go(forward, self.processes) {
                self.searching = false;
                self.processes = page;
            }
            return;
        }
        if key == Key::Named(K::Tab) {
            self.activate(Hit::Page(!self.processes));
            return;
        }
        if ctrl && matches!(key, Key::Text('f' | 'F')) {
            self.activate(Hit::Page(true));
            self.searching = true;
            self.query_input.select_all();
            return;
        }
        if key == Key::Named(K::F5) {
            self.paused = false;
            return;
        }
        if self.processes {
            match key {
                Key::Named(K::Escape) => {
                    self.query_input.reset();
                    self.query.clear();
                    self.searching = false;
                    self.filter()
                }
                Key::Text(_) if !ctrl && !mods.alt && !mods.logo => {
                    self.searching = true;
                    if self.query_input.key(&mut self.query, key, mods, stream) {
                        self.filter();
                    }
                }
                Key::Text(_)
                | Key::Named(K::Backspace | K::Delete | K::Home | K::End | K::Left | K::Right)
                    if self.searching =>
                {
                    if self.query_input.key(&mut self.query, key, mods, stream) {
                        self.filter();
                    }
                }
                Key::Named(K::Delete) if !self.searching => self.activate(Hit::End),
                Key::Named(K::Down | K::Up | K::Enter) if !self.order.is_empty() => {
                    let current = self
                        .order
                        .iter()
                        .position(|&i| Some(self.tasks[i].id) == self.selected);
                    let j = current.map_or(0, |n| {
                        n.saturating_add_signed(if key == Key::Named(K::Up) {
                            -1
                        } else if key == Key::Named(K::Down) {
                            1
                        } else {
                            0
                        })
                        .min(self.order.len() - 1)
                    });
                    self.activate(Hit::Row(self.tasks[self.order[j]].id));
                    self.scroll = self.scroll.clamp((j + 1).saturating_sub(self.rows), j);
                }
                _ => {}
            }
        } else {
            match key {
                Key::Named(K::Up | K::Down) => {
                    let devices = self.devices();
                    let row = devices
                        .iter()
                        .position(|&id| id == self.device)
                        .unwrap_or(0);
                    let delta = if key == Key::Named(K::Up) { -1 } else { 1 };
                    if let Some(&next) = devices.get(row.saturating_add_signed(delta)) {
                        let index = row.saturating_add_signed(delta);
                        self.device_scroll = self
                            .device_scroll
                            .clamp((index + 1).saturating_sub(self.device_rows), index);
                        self.activate(Hit::Device(next));
                    }
                }
                Key::Text(' ') => self.activate(Hit::Pause),
                _ => {}
            }
        }
    }
    fn input(&mut self, stream: &mut UnixStream, event: Event) -> io::Result<bool> {
        if let Event::Configure(config) = event {
            self.config = Some(config);
            self.pressed = None;
            return Ok(true);
        }
        if let Event::Settings(s) = event {
            self.settings = s;
            return Ok(true);
        }
        if let Event::Motion { x, y } | Event::Button { x, y, .. } = event {
            self.pointer = (x as f32, y as f32)
        }
        let hit = self.hit();
        if self.confirm.is_none() && !self.popup && self.processes {
            if self.query_input.pointer(&event, hit == Some(Hit::Search)) {
                self.searching = true;
                self.pressed = None;
                return Ok(true);
            }
            match &event {
                Event::ClipboardText(value) if self.searching => {
                    if self.query_input.paste(&mut self.query, value) {
                        self.filter();
                    }
                    return Ok(true);
                }
                _ => {}
            }
        }
        if let Some(cfg) = self.config.filter(|_| self.confirm.is_none()) {
            let w = cfg.width as f32;
            let drag = if hit.is_none() {
                Area::new(0., 0., w, senin_ui::HEADER_HEIGHT)
            } else {
                Area::new(0., 0., 0., 0.)
            };
            if let Some(changed) = self.chrome.input(stream, &event, drag, w)? {
                self.pressed = None;
                self.hover = None;
                return Ok(changed);
            }
        }
        match event {
            Event::Motion { .. } => return Ok(std::mem::replace(&mut self.hover, hit) != hit),
            Event::Focus(false) => {
                self.popup = false;
                self.pressed = None;
                self.hover = None
            }
            Event::Button { pressed: true, .. } => {
                if self.popup && !matches!(hit, Some(Hit::Rate(_) | Hit::Interval)) {
                    self.popup = false;
                    self.pressed = None
                } else {
                    self.pressed = hit;
                }
            }
            Event::Button { pressed: false, .. } => {
                if let Some(action) = self.pressed.take().filter(|a| Some(*a) == hit) {
                    self.activate(action)
                }
            }
            Event::Key { key, modifiers } => self.key(key, modifiers, stream),
            Event::Scroll { lines } if self.confirm.is_none() => {
                if self.processes {
                    self.scroll = self
                        .scroll
                        .saturating_add_signed(-(lines as isize) * 3)
                        .min(self.order.len().saturating_sub(self.rows))
                } else if self.config.is_some_and(|cfg| {
                    self.pointer.0 < view::sidebar_width(cfg.width as f32, cfg.height as f32)
                }) {
                    self.device_scroll = self
                        .device_scroll
                        .saturating_add_signed(-(lines as isize))
                        .min(self.devices().len().saturating_sub(self.device_rows));
                } else if self.device == Device::Cpu {
                    self.core_scroll = self
                        .core_scroll
                        .saturating_add_signed(-(lines as isize) * self.cols as isize);
                }
            }
            _ => {}
        }
        Ok(true)
    }
}
enum Message {
    Input(Event),
    Sample(Box<Snapshot>, Vec<Task>),
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut stream = UnixStream::connect(
        std::env::var_os(senin_display::DISPLAY_ENV).ok_or("Start Task Manager from Senin")?,
    )?;
    let fonts = Fonts::load()?;
    senin_display::hello_appearance(&mut stream)?;
    senin_display::title(&mut stream, "Task Manager")?;
    let mut reader = stream.try_clone()?;
    let (tx, rx) = mpsc::sync_channel(64);
    let input = tx.clone();
    thread::spawn(move || loop {
        let event = Event::read_from(&mut reader).unwrap_or(Event::Close);
        let done = matches!(event, Event::Close);
        if input.send(Message::Input(event)).is_err() || done {
            break;
        }
    });
    let (request, work) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut sampler = Sampler::default();
        let mut list = Processes::default();
        while let Ok(processes) = work.recv() {
            let snapshot = sampler.read();
            let tasks = if processes {
                list.read(sampler.cpu_ticks())
            } else {
                vec![]
            };
            if tx.send(Message::Sample(Box::new(snapshot), tasks)).is_err() {
                break;
            }
        }
    });
    let mut app = App::default();
    let mut next = Instant::now();
    let mut pending = false;
    let mut first = true;
    'app: loop {
        let now = Instant::now();
        if !pending && now >= next && (!app.paused || app.snapshots.is_empty()) {
            request.send(app.processes)?;
            pending = true;
            next = now
                + if first {
                    Duration::from_millis(300)
                } else {
                    Duration::from_secs(app.interval)
                };
            first = false;
        }
        let timeout = if pending || app.paused {
            Duration::from_secs(60)
        } else {
            next.saturating_duration_since(Instant::now())
        };
        let msg = match rx.recv_timeout(timeout) {
            Ok(m) => m,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => break,
        };
        let mut dirty = false;
        for message in std::iter::once(msg).chain(rx.try_iter()).take(32) {
            match message {
                Message::Input(Event::Close) => break 'app,
                Message::Input(e) => {
                    let old = (
                        app.processes,
                        app.interval,
                        app.paused,
                        app.confirm.is_some(),
                    );
                    dirty |= app.input(&mut stream, e)?;
                    if old
                        != (
                            app.processes,
                            app.interval,
                            app.paused,
                            app.confirm.is_some(),
                        )
                    {
                        if !old.0 && app.processes && app.tasks.is_empty() {
                            app.paused = false;
                        }
                        next = Instant::now();
                    }
                }
                Message::Sample(s, tasks) => {
                    pending = false;
                    if !app.paused || app.snapshots.is_empty() {
                        app.sample(*s, tasks);
                        dirty = true;
                    }
                }
            }
        }
        if let Some(config) = app.config.filter(|_| dirty) {
            let pixels = view::draw(&mut app, config, &fonts)?;
            senin_display::present(&mut stream, config, pixels.data())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_selection_follows_the_device_across_hotplug() {
        let mut app = App::default();
        for ids in [vec![3, 4], vec![1, 4], vec![1]] {
            let mut snap = Snapshot::default();
            for id in ids {
                snap.disks.insert(id, Default::default());
            }
            app.sample(snap, vec![]);
            if app.devices().contains(&Device::Disk(3)) {
                app.activate(Hit::Device(Device::Disk(4)));
            }
            if app.devices().contains(&Device::Disk(4)) {
                assert_eq!(app.device, Device::Disk(4));
            }
        }
        assert_eq!(app.device, Device::Cpu);
    }

    #[test]
    fn unavailable_gpu_is_skipped_in_both_tabs() {
        let mut app = App::default();
        let mut vm = Snapshot::default();
        vm.resources[1].model = "virtio_gpu".into();
        app.sample(vm, vec![]);
        assert_eq!(
            app.devices(),
            &[Device::Cpu, Device::Memory, Device::Network]
        );
        for w in [700., 1024.] {
            assert_eq!(app.process_columns(w), &[0, 1, 2, 3, 6]);
        }
        app.key(Key::Named(K::Down), Default::default(), &mut Vec::new());
        assert_eq!(app.device, Device::Memory);
        app.key(Key::Named(K::Up), Default::default(), &mut Vec::new());
        assert_eq!(app.device, Device::Cpu);
    }

    #[test]
    fn idle_gpu_is_visible_and_disconnect_resets_selection_and_sort() {
        let mut app = App::default();
        let mut idle = Snapshot::default();
        idle.resources[1].usage = Some(0.);
        app.sample(idle, vec![]);
        app.key(Key::Named(K::Down), Default::default(), &mut Vec::new());
        assert_eq!(app.device, Device::Gpu);
        assert_eq!(app.process_columns(1024.), &[0, 1, 2, 3, 4, 5, 6]);
        app.activate(Hit::Column(5));
        assert_eq!(app.sort, 5);
        app.sample(Snapshot::default(), vec![]);
        assert_eq!((app.device, app.sort, app.desc), (Device::Cpu, 2, true));
    }
}

#[test]
fn navigation_revisits_the_processes_tab() {
    let mut app = App::default();
    let mods = senin_display::Modifiers {
        alt: true,
        ..Default::default()
    };
    app.activate(Hit::Page(true));
    app.key(Key::Named(K::Left), mods, &mut Vec::new());
    assert!(!app.processes);
    app.key(Key::Named(K::Right), mods, &mut Vec::new());
    assert!(app.processes);
}
