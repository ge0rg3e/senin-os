mod damage;
mod keyboard;
mod links;
mod pty;
mod render;
mod split;

use std::{
    env, io,
    ops::Range,
    os::unix::net::UnixStream,
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use senin_display::{Configure, Event, Key, NamedKey, DISPLAY_ENV};
use senin_ui::{Area, WindowControls, HEADER_HEIGHT};

use crate::{
    pty::Pty,
    render::{CellSize, Grid, Renderer},
};

type Error = Box<dyn std::error::Error>;
const HISTORY_LINES: usize = 2000;
const FRAME_INTERVAL: Duration = Duration::from_millis(16);

enum Message {
    Display(io::Result<Event>),
    Output(u64, Vec<u8>),
    PtyClosed(u64, io::Result<()>),
}

enum Update {
    Keep,
    Repaint,
    Close,
}

fn clean_title(text: &str) -> String {
    let mut name: String = text
        .trim()
        .chars()
        .filter(|ch| !ch.is_control())
        .map(|ch| if ch == '\u{2014}' { '-' } else { ch })
        .take(senin_display::MAX_TITLE)
        .collect();
    name.truncate(name.floor_char_boundary(senin_display::MAX_TITLE));
    name
}

struct Session {
    title: String,
    title_dirty: bool,
    split: Option<split::Split>,
    id: u64,
    pty: Pty,
    parser: vt100::Parser<Replies>,
}
impl Session {
    fn open(
        id: u64,
        config: Configure,
        size: CellSize,
        tx: mpsc::SyncSender<Message>,
    ) -> Result<Self, Error> {
        let grid = Grid::from_config(config, size);
        Ok(Self {
            id,
            split: None,
            title: String::new(),
            title_dirty: true,
            pty: Pty::spawn(id, grid.pty_size(), tx)?,
            parser: vt100::Parser::new_with_callbacks(
                grid.rows,
                grid.cols,
                HISTORY_LINES,
                Replies::default(),
            ),
        })
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Tab(usize),
    Close(usize),
    New,
    Split(bool),
    Search,
    Copy,
}
#[derive(PartialEq, Eq)]
enum Click {
    Open(links::Link),
    Application(links::Cell),
}

struct Terminal {
    size: CellSize,
    settings: senin_display::Settings,
    config: Configure,
    sessions: Vec<Session>,
    active: usize,
    next: u64,
    tx: mpsc::SyncSender<Message>,
    search: Option<String>,
    find: senin_ui::TextInput,
    focused: bool,
    chrome: WindowControls,
    selection: Option<((u16, u16), (u16, u16))>,
    selecting: bool,
    click: Option<Click>,
    pointer: (i32, i32),
    tab_drag: Option<(usize, i32)>,
    resizing: bool,
}

impl Terminal {
    fn refresh_titles(&mut self) {
        for tab in &mut self.sessions {
            if !std::mem::take(&mut tab.title_dirty) {
                continue;
            }
            let title = &tab.parser.callbacks().title;
            tab.title = if title.is_empty() {
                clean_title(&tab.pty.process_title())
            } else {
                title.clone()
            };
            if tab.title.is_empty() {
                tab.title = "Terminal".into();
            }
        }
    }

    fn click_at(&self, point: (i32, i32)) -> Option<Click> {
        let pane = self.pane(self.active);
        let cell = pane.grid(self.size).link_cell(pane.local(point))?;
        let parser = &self.sessions[self.active].parser;
        let screen = parser.screen();
        if let Some(link) = parser.callbacks().links.at(screen, cell) {
            return Some(Click::Open(link));
        }
        reports_clicks(screen).then_some(Click::Application(cell))
    }

    fn hovered_link(&self) -> Option<links::Link> {
        if self.selecting || self.search.is_some() {
            return None;
        }
        match self.click_at(self.pointer) {
            Some(Click::Open(link)) => Some(link),
            _ => None,
        }
    }

    fn drop_target(&self) -> Option<usize> {
        let (from, start) = self.tab_drag?;
        if start.abs_diff(self.pointer.0) < 6 {
            return None;
        }
        self.tools().into_iter().find_map(|(a, tool)| match tool {
            Tool::Tab(i)
                if i != from
                    && self.pair(i).is_none()
                    && a.contains((self.pointer.0 as f32, self.pointer.1 as f32)) =>
            {
                Some(i)
            }
            _ => None,
        })
    }

    fn tab_space(&self) -> (f32, f32) {
        let w = self.config.width as f32;
        let start = if w < 590. { 44. } else { 123. };
        let end = w - if w >= 422. { 206. } else { 138. };
        (start, end)
    }

    fn split_hover(&self, point: (i32, i32)) -> Option<Tool> {
        if point.1 >= HEADER_HEIGHT as i32 || point.1 < 0 {
            return None;
        }
        self.tools().into_iter().find_map(|(a, tool)| {
            (matches!(tool, Tool::Split(_)) && a.contains((point.0 as f32, point.1 as f32)))
                .then_some(tool)
        })
    }

    fn tools(&self) -> Vec<(Area, Tool)> {
        let w = self.config.width as f32;
        let mut items = Vec::new();
        if w >= 422. {
            items.push((Area::new(w - 202., 6., 32., 32.), Tool::Split(false)));
            items.push((Area::new(w - 168., 6., 32., 32.), Tool::Split(true)));
        }
        let (mut x, end) = self.tab_space();
        // Keep both members of the active pair in the visible tab strip.
        let anchor = self
            .pair(self.active)
            .filter(|_| end - x >= 190.)
            .map_or(self.active, |(left, _)| left + 1);
        for (i, a) in senin_ui::tabs(x, end, self.sessions.len(), anchor, 136.) {
            items.push((Area::new(a.x + a.w - 26., a.y, 26., a.h), Tool::Close(i)));
            items.push((a, Tool::Tab(i)));
            x = a.x + a.w + 5.;
        }
        if x + 30. < end + 4. {
            items.push((Area::new(x, 8., 30., 28.), Tool::New));
        }
        items
    }
    fn tool(&mut self, tool: Tool, stream: &mut UnixStream) -> Result<Update, Error> {
        self.click = None;
        self.tab_drag = None;
        self.resizing = false;
        match tool {
            Tool::Split(stacked) => self.toggle_split(stacked)?,
            Tool::Tab(i) => self.active = i,
            Tool::New => {
                let tab = Session::open(self.next, self.config, self.size, self.tx.clone())?;
                self.next += 1;
                self.active = self.sessions.len();
                self.sessions.push(tab);
            }
            Tool::Close(i) => {
                if self.sessions.len() == 1 {
                    return Ok(Update::Close);
                }
                if let Some((left, _)) = self.pair(i) {
                    self.sessions[left].split = None;
                    if self.active == i {
                        self.active = left;
                    }
                }
                self.sessions.remove(i);
                if self.active > i || self.active == self.sessions.len() {
                    self.active -= 1;
                }
                self.layout()?;
            }
            Tool::Search => {
                self.find.reset();
                self.search = if self.search.is_some() {
                    None
                } else {
                    Some(String::new())
                };
                return Ok(Update::Repaint);
            }
            Tool::Copy => {
                let screen = self.sessions[self.active].parser.screen();
                let text = if let Some(r) = self.selection().filter(|r| !r.is_empty()) {
                    screen.contents_between(r.start.0, r.start.1, r.end.0, r.end.1)
                } else {
                    screen.contents()
                };
                if !text.is_empty() {
                    senin_display::copy_text(stream, &text)?;
                }
                return Ok(Update::Keep);
            }
        }
        self.search = None;
        self.selection = None;
        self.selecting = false;
        Ok(Update::Repaint)
    }
    fn find(&mut self) {
        let Some(q) = &self.search else { return };
        if q.is_empty() {
            return;
        }
        let screen = self.sessions[self.active].parser.screen_mut();
        let (rows, cols) = screen.size();
        let old = screen.scrollback();
        for offset in (0..=screen.scrollback_len())
            .step_by(rows.get() as usize)
            .chain(std::iter::once(screen.scrollback_len()))
        {
            screen.set_scrollback(offset);
            for row in 0..rows.get() {
                let line = screen.contents_between(row, 0, row, cols.get());
                if let Some(n) = line.find(q) {
                    let col = line[..n].chars().count() as u16;
                    self.selection = Some(((row, col), (row, col + q.chars().count() as u16)));
                    return;
                }
            }
        }
        screen.set_scrollback(old);
        self.selection = None;
    }
    fn selection(&self) -> Option<Range<(u16, u16)>> {
        let (start, end) = self.selection?;
        Some(start.min(end)..start.max(end))
    }

    fn update(&mut self, message: Message, stream: &mut UnixStream) -> Result<Update, Error> {
        let previous = self.pointer;
        if let Message::Display(Ok(event)) = &message {
            if let Event::MiddleClick { x, y } = *event {
                if self.search.is_none() && !self.resizing && self.tab_drag.is_none() {
                    for (area, tool) in self.tools() {
                        if let Tool::Tab(i) = tool {
                            if area.contains((x as f32, y as f32)) {
                                return self.tool(Tool::Close(i), stream);
                            }
                        }
                    }
                }
                return Ok(Update::Keep);
            }
            if self.search.is_some() && self.find.pointer_inside(event) {
                return Ok(Update::Repaint);
            }
            if matches!(
                event,
                Event::Configure(_)
                    | Event::Focus(false)
                    | Event::Scroll { .. }
                    | Event::Key { .. }
                    | Event::Button { pressed: true, .. }
            ) {
                self.click = None;
            }
            if let Event::Motion { x, y } | Event::Button { x, y, .. } = event {
                self.pointer = (*x, *y);
            }
            if matches!(
                event,
                Event::Configure(_) | Event::Focus(false) | Event::Key { .. }
            ) {
                self.tab_drag = None;
                self.resizing = false;
            }
            if self.resizing {
                match event {
                    Event::Motion { x, y } if *x >= 0 && *y >= 0 => {
                        self.move_divider((*x, *y))?;
                        return Ok(Update::Repaint);
                    }
                    Event::Button { pressed: false, .. } => {
                        self.resizing = false;
                        return Ok(Update::Repaint);
                    }
                    _ => {}
                }
            }
            if let Some((from, _)) = self.tab_drag {
                match event {
                    Event::Button { pressed: false, .. } => {
                        let target = self.drop_target();
                        self.tab_drag = None;
                        if let Some(to) = target {
                            self.join(from, to, false)?;
                        }
                        return Ok(Update::Repaint);
                    }
                    Event::Motion { .. } => return Ok(Update::Repaint),
                    _ => {}
                }
            }
            if let Event::Button {
                x,
                y,
                pressed: true,
                ..
            } = event
            {
                if let Some((_, tool)) = self
                    .tools()
                    .into_iter()
                    .find(|(a, _)| a.contains((*x as f32, *y as f32)))
                {
                    let update = self.tool(tool, stream)?;
                    if let Tool::Tab(i) = tool {
                        if self.pair(i).is_none() {
                            self.tab_drag = Some((i, *x));
                        }
                    }
                    return Ok(update);
                }
            }
            let header = Area::new(0.0, 0.0, self.config.width as f32, HEADER_HEIGHT);
            if let Some(repaint) =
                self.chrome
                    .input(stream, event, header, self.config.width as f32)?
            {
                return Ok(if repaint {
                    Update::Repaint
                } else {
                    Update::Keep
                });
            }
        }
        match message {
            Message::Display(Ok(Event::Settings(s))) => self.settings = s,
            Message::Display(Ok(Event::Configure(config))) => {
                let changed =
                    (config.width, config.height) != (self.config.width, self.config.height);
                self.config = config;
                if changed {
                    self.layout()?;
                }
            }
            Message::Display(Ok(Event::Focus(focused))) => {
                self.focused = focused;
                self.selecting &= focused;
            }
            Message::Display(Ok(Event::Button { x, y, pressed, .. })) => {
                self.selecting = pressed && y >= HEADER_HEIGHT as i32;
                if self.selecting {
                    if self
                        .pair(self.active)
                        .is_some_and(|(_, s)| s.on_divider(self.config, (x, y)))
                    {
                        self.selecting = false;
                        self.resizing = true;
                        return Ok(Update::Repaint);
                    }
                    if let Some(i) = self.visible().find(|&i| self.pane(i).contains((x, y))) {
                        if i != self.active {
                            self.search = None;
                        }
                        self.active = i;
                    }
                    let pane = self.pane(self.active);
                    let (local_x, local_y) = pane.local((x, y));
                    let start = pane.grid(self.size).text_position(local_x, local_y);
                    self.selection = Some((start, start));
                    self.click = self.click_at((x, y));
                } else if let Some(action) = self.click.take() {
                    // Defer both application mouse reports until release. A
                    // drag belongs to terminal selection, even over a link.
                    if self.click_at((x, y)).as_ref() == Some(&action) {
                        match action {
                            Click::Open(link) => link.target.open(),
                            Click::Application((row, col)) => {
                                let session = &self.sessions[self.active];
                                session
                                    .pty
                                    .send(click_report(session.parser.screen(), row, col));
                            }
                        }
                    }
                }
            }
            Message::Display(Ok(Event::Motion { x, y })) => {
                let pane = self.pane(self.active);
                let grid = pane.grid(self.size);
                let (local_x, local_y) = pane.local((x, y));
                let changed =
                    grid.link_cell(pane.local(previous)) != grid.link_cell((local_x, local_y));
                if changed {
                    self.click = None;
                }
                if self.selecting && x >= 0 && y >= 0 {
                    if let Some((_, end)) = &mut self.selection {
                        *end = grid.text_position(local_x, local_y);
                    }
                } else if self.split_hover(previous) != self.split_hover((x, y))
                    || self.pair(self.active).is_some_and(|(_, s)| {
                        s.on_divider(self.config, previous) != s.on_divider(self.config, (x, y))
                    })
                {
                    return Ok(Update::Repaint);
                } else if !changed
                    || (!matches!(self.click_at(previous), Some(Click::Open(_)))
                        && self.hovered_link().is_none())
                {
                    return Ok(Update::Keep);
                }
            }
            Message::Display(Ok(Event::Scroll { lines })) => {
                self.selection = None;
                self.selecting = false;
                let i = self
                    .visible()
                    .find(|&i| self.pane(i).contains(self.pointer))
                    .unwrap_or(self.active);
                let pane = self.pane(i);
                let cell = pane.grid(self.size).mouse_cell(pane.local(self.pointer));
                let session = &mut self.sessions[i];
                if let Some(bytes) = scroll(session.parser.screen_mut(), lines, cell) {
                    session.pty.send(bytes);
                }
            }
            Message::Display(Ok(Event::SelectTab(id))) => {
                if let Some(i) = self.sessions.iter().position(|tab| tab.id == id) {
                    return self.tool(Tool::Tab(i), stream);
                }
                return Ok(Update::Keep);
            }
            Message::Display(Ok(Event::Key { key, modifiers })) => {
                if let Some(size) = self.size.zoom(key, modifiers) {
                    if self.size == size {
                        return Ok(Update::Keep);
                    }
                    self.size = size;
                    self.layout()?;
                    return Ok(Update::Repaint);
                }
                if let Some(i) = keyboard::tab_index(key, modifiers, self.sessions.len()) {
                    return self.tool(Tool::Tab(i), stream);
                }
                if let Some(q) = &mut self.search {
                    match key {
                        Key::Named(NamedKey::Escape) => self.search = None,
                        Key::Named(NamedKey::Enter) => self.find(),
                        _ => {
                            self.find.key(q, key, modifiers, stream);
                        }
                    }
                    return Ok(Update::Repaint);
                }
                if modifiers.ctrl && modifiers.shift && !modifiers.alt && !modifiers.logo {
                    match key {
                        Key::Named(NamedKey::Tab) => {
                            return self
                                .tool(Tool::Tab((self.active + 1) % self.sessions.len()), stream)
                        }
                        Key::Text('d' | 'D') => return self.tool(Tool::Split(false), stream),
                        Key::Text('e' | 'E') => return self.tool(Tool::Split(true), stream),
                        Key::Text('c' | 'C') => return self.tool(Tool::Copy, stream),
                        Key::Text('f' | 'F') => return self.tool(Tool::Search, stream),
                        Key::Text('t' | 'T') => return self.tool(Tool::New, stream),
                        Key::Text('w' | 'W') => return self.tool(Tool::Close(self.active), stream),
                        Key::Text('v' | 'V') => {
                            senin_display::paste_text(stream)?;
                            return Ok(Update::Keep);
                        }
                        _ => {}
                    }
                }
                let cleared_selection = self.selection.take().is_some();
                self.selecting = false;
                let screen = self.sessions[self.active].parser.screen_mut();
                if modifiers.shift && !modifiers.ctrl && !modifiers.alt && !modifiers.logo {
                    match key {
                        Key::Named(NamedKey::Home) => {
                            screen.set_scrollback(screen.scrollback_len());
                            return Ok(Update::Repaint);
                        }
                        Key::Named(NamedKey::End) => {
                            screen.set_scrollback(0);
                            return Ok(Update::Repaint);
                        }
                        _ => {}
                    }
                }
                let bytes = keyboard::encode(key, modifiers, screen.application_cursor());
                let keep = screen.scrollback() == 0 && !cleared_selection;
                screen.set_scrollback(0);
                self.sessions[self.active].pty.send(bytes);
                if keep {
                    return Ok(Update::Keep);
                }
            }
            Message::Display(Ok(Event::ClipboardText(text)))
                if self.focused && !text.is_empty() =>
            {
                if let Some(q) = &mut self.search {
                    self.find.paste(q, &text);
                    return Ok(Update::Repaint);
                }
                let screen = self.sessions[self.active].parser.screen_mut();
                let bytes = keyboard::paste(&text, screen.bracketed_paste());
                screen.set_scrollback(0);
                self.sessions[self.active].pty.send(bytes);
                self.selection = None;
                self.selecting = false;
            }
            Message::Output(id, bytes) => {
                let Some(tab) = self.sessions.iter_mut().find(|s| s.id == id) else {
                    return Ok(Update::Keep);
                };
                tab.parser.callbacks_mut().light =
                    self.settings.get(senin_display::Setting::LightTheme) != 0;
                tab.parser.process(&bytes);
                let changed = std::mem::take(&mut tab.parser.callbacks_mut().title_changed);
                tab.title_dirty = true;
                for reply in tab.parser.callbacks_mut().replies.drain(..) {
                    tab.pty.send(reply);
                }
                if id != self.sessions[self.active].id {
                    return Ok(
                        if changed || self.visible().any(|i| self.sessions[i].id == id) {
                            Update::Repaint
                        } else {
                            Update::Keep
                        },
                    );
                }
                self.selection = None;
                self.selecting = false;
            }
            Message::PtyClosed(id, result) => {
                if let Some(i) = self.sessions.iter().position(|s| s.id == id) {
                    result?;
                    return self.tool(Tool::Close(i), stream);
                }
                return Ok(Update::Keep);
            }
            Message::Display(Ok(Event::Close)) => return Ok(Update::Close),
            Message::Display(Err(error)) if disconnected(&error) => return Ok(Update::Close),
            Message::Display(Err(error)) => return Err(error.into()),
            _ => return Ok(Update::Keep),
        }
        Ok(Update::Repaint)
    }
}

fn reports_clicks(screen: &vt100::Screen) -> bool {
    screen.scrollback() == 0
        && screen.mouse_protocol_mode() != vt100::MouseProtocolMode::None
        && screen.mouse_protocol_encoding() == vt100::MouseProtocolEncoding::Sgr
}

fn click_report(screen: &vt100::Screen, row: u16, col: u16) -> Vec<u8> {
    let (x, y) = (col + 1, row + 1);
    let mut report = format!("\x1b[<0;{x};{y}M");
    if screen.mouse_protocol_mode() != vt100::MouseProtocolMode::Press {
        report.push_str(&format!("\x1b[<0;{x};{y}m"));
    }
    report.into_bytes()
}

// Full-screen applications such as Codex own their transcript.
fn scroll(screen: &mut vt100::Screen, lines: i32, (col, row): (u16, u16)) -> Option<Vec<u8>> {
    if screen.alternate_screen() && reports_clicks(screen) {
        let button = if lines > 0 { 64 } else { 65 };
        let report = format!("\x1b[<{button};{col};{row}M");
        return Some(
            report
                .repeat(lines.unsigned_abs().min(64) as usize)
                .into_bytes(),
        );
    }
    let offset = screen
        .scrollback()
        .saturating_add_signed(lines.saturating_mul(3) as isize);
    screen.set_scrollback(offset);
    None
}

#[derive(Default)]
struct Replies {
    title_changed: bool,
    title: String,
    light: bool,
    replies: Vec<Vec<u8>>,
    links: links::Links,
}

impl vt100::Callbacks for Replies {
    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        let title = clean_title(&String::from_utf8_lossy(title));
        self.title_changed |= self.title != title;
        self.title = title;
    }

    fn unhandled_osc(&mut self, screen: &mut vt100::Screen, params: &[&[u8]]) {
        // Preserve semicolons in OSC 0 and OSC 2 titles split by the parser.
        if let [b"0" | b"2", parts @ ..] = params {
            self.set_window_title(screen, &parts.join(&b';'));
            return;
        }
        // TUI clients query the default colors before choosing a theme.
        if let [code @ (b"10" | b"11"), b"?"] = params {
            if self.replies.len() < 32 {
                let (fg, bg) = render::defaults(self.light);
                let [r, g, b] = if *code == b"10" { fg } else { bg };
                let n = if *code == b"10" { 10 } else { 11 };
                self.replies.push(
                    format!("\x1b]{n};rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}\x1b\\")
                        .into_bytes(),
                );
            }
            return;
        }
        self.links.osc(screen, params);
    }

    fn on_scroll(&mut self, _: vt100::capture::RowContents<'_>, alternate: bool) {
        self.links.discarded(alternate);
    }

    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        first: Option<u8>,
        second: Option<u8>,
        params: &[&[u16]],
        command: char,
    ) {
        if first.is_some() || second.is_some() || params.len() > 1 || self.replies.len() >= 32 {
            return;
        }
        let param = params
            .first()
            .and_then(|values| values.first())
            .copied()
            .unwrap_or(0);
        let reply = match (command, param) {
            ('c', 0) => b"\x1b[?1;2c".to_vec(),
            ('n', 5) => b"\x1b[0n".to_vec(),
            ('n', 6) => {
                let (row, col) = screen.cursor_position();
                format!("\x1b[{};{}R", row + 1, col + 1).into_bytes()
            }
            ('t', 18) => {
                let (rows, cols) = screen.size();
                format!("\x1b[8;{rows};{cols}t").into_bytes()
            }
            _ => return,
        };
        self.replies.push(reply);
    }
}

fn main() -> Result<(), Error> {
    let address =
        env::var_os(DISPLAY_ENV).ok_or("start Senin Terminal from a Senin desktop session")?;
    let connect = |middle_click: bool| -> io::Result<_> {
        let mut stream = UnixStream::connect(&address)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        if middle_click {
            senin_display::hello_middle_click(&mut stream)?;
        } else {
            senin_display::hello_appearance(&mut stream)?;
        }
        senin_display::title(&mut stream, "Senin Terminal")?;
        let initial = Event::read_from(&mut stream)?;
        Ok((stream, initial))
    };
    // A previous compositor closes the socket on unknown protocol versions.
    // Retry before launching a shell so updating Terminal never starts it twice.
    let (mut stream, initial) = match connect(true) {
        Err(err) if disconnected(&err) => connect(false)?,
        result => result?,
    };
    let config = match initial {
        Event::Configure(config) => config,
        Event::Close => return Ok(()),
        _ => return Err("expected the initial terminal window configuration".into()),
    };
    stream.set_read_timeout(None)?;
    let mut reader = stream.try_clone()?;
    let mut renderer = Renderer::new()?;
    let (events, receiver) = mpsc::sync_channel(64);
    let size = CellSize::default();
    let mut terminal = Terminal {
        size,
        settings: Default::default(),
        config,
        tx: events.clone(),
        active: 0,
        next: 1,
        sessions: vec![Session::open(0, config, size, events.clone())?],
        search: None,
        find: senin_ui::TextInput::bytes(128),
        focused: false,
        chrome: WindowControls::default(),
        selection: None,
        selecting: false,
        click: None,
        pointer: (0, 0),
        tab_drag: None,
        resizing: false,
    };
    thread::spawn(move || loop {
        let event = Event::read_from(&mut reader);
        let closed = event.is_err() || matches!(event, Ok(Event::Close));
        if events.send(Message::Display(event)).is_err() || closed {
            break;
        }
    });

    let supports_tabs = senin_display::supports(senin_display::TERMINAL_TABS_VERSION);
    let mut last_title = String::new();
    let mut last_tabs = Vec::new();
    let mut previous = damage::PreviousFrame::default();
    let mut dirty = true;
    let mut next_frame = Instant::now();
    loop {
        if dirty && Instant::now() >= next_frame {
            terminal.refresh_titles();
            let title = &terminal.sessions[terminal.active].title;
            if title != &last_title {
                senin_display::title(&mut stream, title)?;
                last_title.clone_from(title);
            }
            if supports_tabs
                && (last_tabs.len() != terminal.sessions.len()
                    || terminal
                        .sessions
                        .iter()
                        .zip(&last_tabs)
                        .any(|(tab, (id, name))| tab.id != *id || tab.title != *name))
            {
                last_tabs = terminal
                    .sessions
                    .iter()
                    .map(|tab| (tab.id, tab.title.clone()))
                    .collect();
                senin_display::terminal_tabs(&mut stream, &last_tabs)?;
            }
            let frame = renderer.draw(&terminal);
            if let Err(error) = previous.present(&mut stream, terminal.config, frame) {
                if disconnected(&error) {
                    return Ok(());
                }
                return Err(error.into());
            }
            dirty = false;
            next_frame = Instant::now() + FRAME_INTERVAL;
        }
        let message = if dirty {
            match receiver.recv_timeout(next_frame.saturating_duration_since(Instant::now())) {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        } else if let Ok(message) = receiver.recv() {
            message
        } else {
            return Ok(());
        };
        for message in std::iter::once(message).chain(receiver.try_iter().take(31)) {
            match terminal.update(message, &mut stream)? {
                Update::Keep => {}
                Update::Repaint => dirty = true,
                Update::Close => return Ok(()),
            }
        }
    }
}

fn disconnected(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::UnexpectedEof | io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU16;

    #[test]
    fn tab_titles_follow_program_requests_and_clear() {
        let mut parser = vt100::Parser::new_with_callbacks(
            4.try_into().unwrap(),
            20.try_into().unwrap(),
            0,
            Replies::default(),
        );
        parser.process(b"\x1b]0;Build; debug\x07");
        assert_eq!(parser.callbacks().title, "Build; debug");
        parser.process("A\x1b]2;Codex \u{2014} proiect\x07".as_bytes());
        assert_eq!(parser.callbacks().title, "Codex - proiect");
        parser.process(b"\x1b]2;\x07");
        assert!(parser.callbacks().title.is_empty());
    }

    #[test]
    fn reports_theme_colors_on_request() {
        let mut parser = vt100::Parser::new_with_callbacks(
            1.try_into().unwrap(),
            10.try_into().unwrap(),
            0,
            Replies::default(),
        );
        parser.process(b"\x1b]11;?\x07");
        assert_eq!(
            parser.callbacks().replies[0],
            b"\x1b]11;rgb:1c1c/1d1d/1f1f\x1b\\"
        );
        parser.callbacks_mut().light = true;
        parser.process(b"\x1b]10;?\x1b\\\x1b]11;?\x07");
        assert_eq!(
            parser.callbacks().replies[1],
            b"\x1b]10;rgb:2323/2323/2626\x1b\\"
        );
        assert_eq!(
            parser.callbacks().replies[2],
            b"\x1b]11;rgb:f6f6/f6f6/f7f7\x1b\\"
        );
    }

    #[test]
    fn codex_click_reports_use_one_based_cells_and_ignore_padding() {
        let grid = Grid {
            size: CellSize::default(),
            rows: NonZeroU16::new(4).unwrap(),
            cols: NonZeroU16::new(20).unwrap(),
        };
        let mut parser = vt100::Parser::new(grid.rows, grid.cols, HISTORY_LINES);
        assert!(!reports_clicks(parser.screen()));
        parser.process(b"\x1b[?1049h\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006h");
        assert!(reports_clicks(parser.screen()));
        assert_eq!(grid.link_cell((0, 60)), None);
        assert_eq!(grid.link_cell((19, 12)), None);
        assert_eq!(grid.link_cell((192, 60)), None);
        let (row, col) = grid.link_cell((38, 74)).unwrap();
        assert_eq!(
            click_report(parser.screen(), row, col),
            b"\x1b[<0;3;2M\x1b[<0;3;2m"
        );
        parser.process(b"\x1b[?1006l");
        assert!(!reports_clicks(parser.screen()));
    }

    #[test]
    fn codex_wheel_reports_follow_mouse_mode_and_screen_changes() {
        let grid = Grid {
            size: CellSize::default(),
            rows: NonZeroU16::new(4).unwrap(),
            cols: NonZeroU16::new(20).unwrap(),
        };
        let mut parser = vt100::Parser::new(grid.rows, grid.cols, HISTORY_LINES);
        parser.process(b"one\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix\r\nseven");
        let cell = grid.mouse_cell((30, HEADER_HEIGHT as i32 + 30));
        assert_eq!(cell, (3, 2));
        assert_eq!(grid.mouse_cell((0, 0)), (1, 1));
        assert_eq!(grid.mouse_cell((1000, 1000)), (20, 4));
        parser.process(b"\x1b[?1049h\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006h");
        assert_eq!(
            scroll(parser.screen_mut(), 2, cell).unwrap(),
            b"\x1b[<64;3;2M\x1b[<64;3;2M"
        );
        assert_eq!(
            scroll(parser.screen_mut(), -1, cell).unwrap(),
            b"\x1b[<65;3;2M"
        );
        parser.process(b"\x1b[?1003l");
        assert_eq!(scroll(parser.screen_mut(), 1, cell), None);
        parser.process(b"\x1b[?1006l\x1b[?1049l");
        assert_eq!(scroll(parser.screen_mut(), 1, cell), None);
        assert_eq!(parser.screen().scrollback(), 3);
        assert!(parser.screen().contents().starts_with("one"));
        assert_eq!(scroll(parser.screen_mut(), -1, cell), None);
        assert_eq!(parser.screen().scrollback(), 0);
    }
}
