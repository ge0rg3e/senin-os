mod model;
mod motion;
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use std::time::{Duration, Instant};
mod view;
use chrono::{Datelike, Local, NaiveDate as Date};
use model::*;
use senin_calendar::{load, path, save, Category, Entry, CATEGORIES};
use senin_display::{self as display, Configure, Event, Key, NamedKey as K, Settings};
use senin_ui::{
    Area, ContextMenu, Fonts, MenuInput, MenuItem, TextInput, WindowControls, HEADER_HEIGHT,
};
use std::{io, os::unix::net::UnixStream, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    View(View),
    Filter(Category),
    Search,
    Clear,
    Day(Date),
    Add(Date),
    Edit(usize),
    Today,
    Step(bool),
    Field(usize),
    AllDay,
    ChooseCategory,
    ChooseTime(usize),
    ChooseDate,
    PickDate(Date),
    BrowseMonth(bool),
    Dismiss,
    Category(Category),
    Time(usize, usize),
    Save,
    Cancel,
    Delete,
}
struct App {
    motion: motion::Motion,
    editor_layer: Option<senin_ui::Pixmap>,
    editor_transform: view::EditorTransform,
    menu: Option<ContextMenu<Hit>>,
    date_picker: Option<Date>,
    viewport: Area,
    path: PathBuf,
    entries: Vec<Entry>,
    selected: Date,
    view: View,
    visible: [bool; 4],
    query: String,
    searching: bool,
    search: TextInput,
    draft: Option<Draft>,
    pending: Option<(Date, Option<u64>)>,
    field: usize,
    inputs: [TextInput; 4],
    settings: Settings,
    chrome: WindowControls,
    hits: Vec<(Area, Hit)>,
    pressed: Option<Hit>,
    hover: Option<Hit>,
    scroll: [usize; 2],
    limits: [usize; 2],
    sidebar: f32,
    pointer: (f32, f32),
}
impl App {
    fn new(path: PathBuf) -> io::Result<Self> {
        Ok(Self {
            motion: motion::Motion::default(),
            editor_layer: None,
            editor_transform: view::EditorTransform::default(),
            menu: None,
            date_picker: None,
            viewport: Area::new(0., 0., 0., 0.),
            entries: load(&path)?,
            path,
            selected: Local::now().date_naive(),
            view: View::Month,
            visible: [true; 4],
            query: String::new(),
            searching: false,
            search: TextInput::chars(100),
            draft: None,
            pending: None,
            field: 0,
            inputs: [100, 10, 5, 5].map(TextInput::chars),
            settings: Settings::default(),
            chrome: WindowControls::default(),
            hits: vec![],
            pressed: None,
            hover: None,
            scroll: [0; 2],
            limits: [0; 2],
            sidebar: 194.,
            pointer: (-1., -1.),
        })
    }
    fn show_date(&mut self, date: Date, event: Option<u64>) {
        if let Some(draft) = &mut self.draft {
            let original = Draft::new(self.selected, draft.index.map(|i| (i, &self.entries[i])));
            if draft.fields != original.fields
                || draft.all_day != original.all_day
                || draft.category != original.category
            {
                self.pending = Some((date, event));
                draft.error = "Save or cancel to open the selected date.";
                return;
            }
        }
        self.pending = None;
        self.draft = None;
        self.date_picker = None;
        self.menu = None;
        if let Ok(entries) = load(&self.path) {
            self.entries = entries
        }
        self.selected = date;
        self.view = View::Agenda;
        self.visible = [true; 4];
        self.clear_search();
        self.scroll = [0; 2];
        self.pressed = None;
        self.hover = None;
        match event {
            None => self.open(date, None),
            Some(id) => {
                if let Some(i) = self
                    .entries
                    .iter()
                    .position(|e| e.date == date && e.preview_id() == id)
                {
                    self.open(date, Some(i))
                }
            }
        }
    }

    fn finish_editor(&mut self) {
        self.draft = None;
        if let Some((date, event)) = self.pending.take() {
            self.show_date(date, event)
        }
    }
    fn open(&mut self, date: Date, index: Option<usize>) {
        self.draft = Some(Draft::new(date, index.map(|i| (i, &self.entries[i]))));
        self.field = 0;
        for input in &mut self.inputs {
            input.reset()
        }
        self.inputs[0].select_all();
    }
    fn commit(&mut self, delete: bool) {
        let Some(draft) = &mut self.draft else { return };
        let mut next = self.entries.clone();
        let mut selected = self.selected;
        if delete {
            let Some(i) = draft.index else { return };
            next.remove(i);
        } else {
            let entry = match draft.entry() {
                Ok(e) => e,
                Err(msg) => {
                    draft.error = msg;
                    return;
                }
            };
            selected = entry.date;
            if let Some(i) = draft.index {
                next[i] = entry
            } else {
                next.push(entry)
            }
        }
        next.sort_by_key(|e| (e.date, e.hours));
        if let Err(e) = save(&self.path, &self.entries, &next) {
            eprintln!("Calendar: {e}");
            draft.confirming = false;
            draft.error = "Could not save. Check storage or reopen Calendar.";
            return;
        }
        self.entries = next;
        self.selected = selected;
        self.visible[draft.category as usize] = true;
        self.clear_search();
        self.finish_editor();
    }
    fn clear_search(&mut self) {
        self.query.clear();
        self.search.reset();
        self.searching = false;
        self.scroll[0] = 0;
    }
    fn choices(&mut self, hit: Hit) {
        let d = self.draft.as_ref().unwrap();
        let a = self.hits.iter().find(|(_, h)| *h == hit).unwrap().0;
        let mut selected = 0;
        let options: Vec<_> = if let Hit::ChooseTime(i) = hit {
            (0..96)
                .map(|j| {
                    let text = format!("{:02}:{:02}", j / 4, j % 4 * 15);
                    if text == d.fields[i] {
                        selected = j
                    }
                    (Hit::Time(i, j), text)
                })
                .collect()
        } else {
            selected = d.category as usize;
            CATEGORIES
                .map(|cat| (Hit::Category(cat), format!("{cat:?}")))
                .to_vec()
        };
        let mut menu = ContextMenu::new(
            (a.x, a.y + a.h),
            options
                .into_iter()
                .enumerate()
                .map(|(i, (action, label))| MenuItem {
                    action,
                    label: label.into(),
                    icon: if i == selected { "tick" } else { "blank" },
                    image: None,
                    shortcut: "",
                    enabled: true,
                    starts_group: false,
                }),
        )
        .with_row_limit(6);
        menu.select_index(selected);
        menu.reveal_selected(menu.bounds(self.viewport));
        self.menu = Some(menu);
    }
    fn activate(&mut self, hit: Hit) {
        self.searching = false;
        self.scroll = [0; 2];
        self.hover = None;
        if let Some(d) = &mut self.draft {
            match hit {
                Hit::Cancel if d.confirming => d.confirming = false,
                Hit::Cancel => self.finish_editor(),
                Hit::AllDay => {
                    d.all_day = !d.all_day;
                    if self.field >= 2 {
                        self.field = 0
                    }
                    d.error = ""
                }
                Hit::ChooseCategory | Hit::ChooseTime(_) => self.choices(hit),
                Hit::ChooseDate => {
                    self.date_picker = Some(
                        d.fields[1]
                            .parse()
                            .ok()
                            .filter(|v: &Date| (1..=9999).contains(&v.year()))
                            .unwrap_or(self.selected),
                    )
                }
                Hit::BrowseMonth(next) => {
                    self.date_picker = self.date_picker.map(|date| step(date, View::Month, next))
                }
                Hit::Dismiss => self.date_picker = None,
                Hit::PickDate(date) => {
                    self.date_picker = None;
                    d.fields[1] = date.to_string();
                    self.inputs[1].reset();
                    d.error = ""
                }
                Hit::Time(i, j) => {
                    d.fields[i] = format!("{:02}:{:02}", j / 4, j % 4 * 15);
                    self.inputs[i].reset();
                    d.error = ""
                }
                Hit::Category(c) => d.category = c,
                Hit::Delete if d.confirming => self.commit(true),
                Hit::Delete => d.confirming = true,
                Hit::Save => self.commit(false),
                _ => {}
            }
            return;
        }
        match hit {
            Hit::View(v) => {
                self.view = v;
                self.clear_search()
            }
            Hit::Filter(c) => self.visible[c as usize] ^= true,
            Hit::Clear => self.clear_search(),
            Hit::Day(date)
                if date == self.selected || (self.sidebar == 0. && self.view == View::Month) =>
            {
                self.open(date, None)
            }
            Hit::Day(date) => self.selected = date,
            Hit::Today => self.selected = Local::now().date_naive(),
            Hit::Step(forward) => self.selected = step(self.selected, self.view, forward),
            Hit::Add(date) => self.open(date, None),
            Hit::Edit(i) => self.open(self.entries[i].date, Some(i)),
            _ => {}
        }
    }
    fn input(&mut self, stream: &mut impl io::Write, event: Event, width: f32) -> io::Result<bool> {
        let keyboard = matches!(event, Event::Key { .. });
        let dirty = self.handle(stream, event, width)?;
        let immediate = keyboard || self.settings.get(display::Setting::ReducedMotion) != 0;
        let running = self.motion.running();
        self.motion.update(
            Instant::now(),
            self.view,
            self.draft.is_some(),
            self.visible,
            immediate,
        );
        Ok(dirty || (running && !self.motion.running()))
    }
    fn handle(
        &mut self,
        stream: &mut impl io::Write,
        mut event: Event,
        width: f32,
    ) -> io::Result<bool> {
        if let Event::CalendarDate { date, event } = event {
            let Ok(date) = date.parse::<Date>() else {
                return Ok(false);
            };
            self.show_date(date, event);
            return Ok(true);
        }
        if let Event::Settings(s) = event {
            self.settings = s;
            return Ok(true);
        }
        if let Some(menu) = &mut self.menu {
            let bounds = menu.bounds(self.viewport);
            let result = match event {
                Event::Motion { x, y } => return Ok(menu.hover(bounds, (x as f32, y as f32))),
                Event::Button {
                    x,
                    y,
                    pressed: false,
                    ..
                } => menu.click(bounds, (x as f32, y as f32)),
                Event::Scroll { lines } => return Ok(menu.scroll(bounds, -lines)),
                Event::Key { key, .. } => menu.key(key),
                Event::Focus(false) => MenuInput::Dismiss,
                _ => return Ok(false),
            };
            match result {
                MenuInput::Activate(hit) => {
                    self.menu = None;
                    self.activate(hit)
                }
                MenuInput::Dismiss => self.menu = None,
                MenuInput::Updated => menu.reveal_selected(bounds),
                MenuInput::Ignored => return Ok(false),
            }
            return Ok(true);
        }
        if self.date_picker.is_some() && matches!(event, Event::Key { .. } | Event::Focus(false)) {
            self.date_picker = None;
            return Ok(true);
        }
        if self.draft.is_none() {
            if let Some(dirty) = self.chrome.input(
                stream,
                &event,
                Area::new(0., 0., width, HEADER_HEIGHT),
                width,
            )? {
                self.pressed = None;
                self.hover = None;
                return Ok(dirty);
            }
        }
        if let Event::Motion { x, y } | Event::Button { x, y, .. } = event {
            self.pointer = (x as f32, y as f32)
        }
        let hit = match event {
            Event::Button { x, y, .. } | Event::Motion { x, y } => self
                .hits
                .iter()
                .rev()
                .find(|(a, _)| a.contains((x as f32, y as f32)))
                .map(|(_, h)| *h),
            _ => None,
        };
        if let Some(d) = &mut self.draft {
            if !d.confirming && self.date_picker.is_none() {
                if let (Event::Button { pressed: true, .. }, Some(Hit::Field(i))) = (&event, hit) {
                    self.field = i
                }
                let input = &mut self.inputs[self.field];
                if let Event::Button { x, .. } | Event::Motion { x, .. } = &mut event {
                    *x = self.editor_transform.local_x(*x as f32).round() as i32;
                }
                if input.pointer(&event, hit == Some(Hit::Field(self.field))) {
                    return Ok(true);
                }
                match &event {
                    Event::ClipboardText(s) => {
                        input.paste(&mut d.fields[self.field], s);
                        return Ok(true);
                    }
                    Event::Key {
                        key: Key::Named(K::Tab),
                        modifiers,
                    } => {
                        let n = if d.all_day { 2 } else { 4 };
                        self.field = (self.field + if modifiers.shift { n - 1 } else { 1 }) % n;
                        self.inputs[self.field].select_all();
                        return Ok(true);
                    }
                    Event::Key { key, modifiers }
                        if !matches!(key, Key::Named(K::Enter | K::Escape)) =>
                    {
                        d.error = "";
                        return Ok(input.key(&mut d.fields[self.field], *key, *modifiers, stream));
                    }
                    _ => {}
                }
            }
        } else {
            if self.search.pointer(&event, hit == Some(Hit::Search)) {
                self.searching = true;
                return Ok(true);
            }
            if self.searching {
                if matches!(event, Event::Key { .. } | Event::ClipboardText(_)) {
                    self.scroll[0] = 0;
                }
                match &event {
                    Event::ClipboardText(s) => return Ok(self.search.paste(&mut self.query, s)),
                    Event::Key {
                        key: Key::Named(K::Escape),
                        ..
                    } => {
                        self.clear_search();
                        return Ok(true);
                    }
                    Event::Key { key, modifiers } => {
                        return Ok(self.search.key(&mut self.query, *key, *modifiers, stream))
                    }
                    _ => {}
                }
            }
        }
        match event {
            Event::Focus(false) => {
                self.pressed = None;
                self.hover = None
            }
            Event::Motion { .. } => return Ok(std::mem::replace(&mut self.hover, hit) != hit),
            Event::Button { pressed: true, .. } => self.pressed = hit,
            Event::Button { pressed: false, .. } => {
                if let Some(h) = self.pressed.take().filter(|h| Some(*h) == hit) {
                    self.activate(h)
                }
            }
            Event::Scroll { lines } if self.draft.is_none() => {
                let i = usize::from(self.pointer.0 >= self.sidebar);
                self.scroll[i] = self.scroll[i]
                    .saturating_add_signed(-(lines as isize))
                    .min(self.limits[i]);
            }
            Event::Key { key, modifiers } => {
                if let Some(d) = &self.draft {
                    match key {
                        Key::Named(K::Escape) => self.activate(Hit::Cancel),
                        Key::Named(K::Enter) => {
                            self.activate(if d.confirming { Hit::Delete } else { Hit::Save })
                        }
                        _ => {}
                    }
                } else {
                    match key {
                        Key::Text('n' | 'N') => self.activate(Hit::Add(self.selected)),
                        Key::Text('f' | 'F') if modifiers.ctrl => {
                            self.searching = true;
                            self.search.select_all()
                        }
                        Key::Text(c @ '1'..='3') => {
                            self.activate(Hit::View(VIEWS[c as usize - '1' as usize]))
                        }
                        Key::Named(K::Left | K::Right) => {
                            let i = (self.view as usize
                                + if key == Key::Named(K::Left) { 2 } else { 1 })
                                % 3;
                            self.activate(Hit::View(VIEWS[i]))
                        }
                        _ => return Ok(false),
                    }
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut stream = UnixStream::connect(
        std::env::var_os(display::DISPLAY_ENV).ok_or("Start Calendar from SeninOS")?,
    )?;
    let fonts = Fonts::load()?;
    let mut app = App::new(path()?)?;
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("--date") {
        let date = args.next().ok_or("Missing date")?.parse::<Date>()?;
        app.show_date(date, args.next().map(|value| value.parse()).transpose()?);
    }
    display::hello_calendar(&mut stream)?;
    display::title(&mut stream, "Calendar")?;
    let mut config: Option<Configure> = None;
    let mut next_frame = Instant::now();
    loop {
        // Wait indefinitely when idle. Keep a fixed deadline across pointer events.
        let tick = if app.motion.running() {
            let wait = next_frame.saturating_duration_since(Instant::now());
            let timeout = Timespec::try_from(wait).unwrap();
            let mut fds = [PollFd::new(&stream, PollFlags::IN)];
            match poll(&mut fds, Some(&timeout)) {
                Ok(ready) => ready == 0,
                Err(rustix::io::Errno::INTR) => continue,
                Err(e) => return Err(e.into()),
            }
        } else {
            false
        };
        if !tick {
            match Event::read_from(&mut stream)? {
                Event::Close => break,
                Event::Configure(cfg) => {
                    config = Some(cfg);
                    app.pressed = None;
                    app.hover = None;
                    app.motion.update(
                        Instant::now(),
                        app.view,
                        app.draft.is_some(),
                        app.visible,
                        true,
                    );
                }
                event => {
                    if !app.input(&mut stream, event, config.map_or(0., |c| c.width as f32))? {
                        continue;
                    }
                }
            }
        }
        if let Some(cfg) = config {
            let now = Instant::now();
            app.motion.advance(now);
            let hz = if app.settings.refresh_hz == 0 {
                60
            } else {
                app.settings.refresh_hz
            };
            next_frame = now + Duration::from_secs_f64(1. / f64::from(hz));
            let pixels = view::draw(&mut app, cfg, &fonts)?;
            display::present(&mut stream, cfg, pixels.data())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
