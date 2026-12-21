//! Native, unprivileged entry point for the live ISO. Debian Installer owns
//! device discovery, partitioning and the final write confirmation.
use senin_display::{Configure, Event, Key, NamedKey, WindowAction};
use senin_ui::{
    Area as A, Canvas, Fonts, Pixmap, BG, HOVER, LINE, MUTED, SELECT, SIDE, TEAL, TEXT, WELL,
};
use std::{
    env, fs, io,
    os::unix::net::UnixStream,
    path::Path,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

mod debconf;
#[cfg(test)]
mod tests;
use debconf::{Message, Progress, Question};
const STEPS: [(&str, &str); 12] = [
    ("apps", "Welcome"),
    ("globe", "Region & time"),
    ("keys", "Keyboard"),
    ("wifi", "Network"),
    ("desk", "Computer"),
    ("user", "User account"),
    ("disk", "Disk & partitions"),
    ("lock", "Encryption"),
    ("package", "Software"),
    ("doc", "Review"),
    ("down", "Installation"),
    ("tick", "Finish"),
];

fn stage(tag: &str) -> usize {
    match tag.split('/').next().unwrap_or_default() {
        "debian-installer" if tag.starts_with("debian-installer/main-menu") => 10,
        "debian-installer" | "localechooser" | "clock-setup" | "time" | "tzsetup" => 1,
        "keyboard-configuration" | "console-setup" | "keymap" => 2,
        "netcfg" if tag.contains("hostname") || tag.contains("domain") => 4,
        "netcfg" | "ethdetect" | "hw-detect" => 3,
        "passwd" | "user-setup" => 5,
        "partman-crypto" | "partman-crypto-dm" => 7,
        s if s.starts_with("partman") && tag.contains("confirm") => 9,
        s if s.starts_with("partman") || s == "disk-detect" => 6,
        "apt-setup" | "mirror" | "pkgsel" | "tasksel" | "popularity-contest" => 8,
        "finish-install" | "debian-installer-exit" => 11,
        _ => 10,
    }
}

// Only collapse routine prompts. Unknown questions, warnings and storage
// operations must keep their context even when they offer a list of choices.
fn optional_help(q: &Question) -> bool {
    if q.detail.trim().is_empty() || q.label.trim().is_empty() {
        return false;
    }
    match q.kind.as_str() {
        "select" => {
            matches!(stage(&q.tag), 1 | 2)
                || matches!(q.tag.as_str(), "netcfg/choose_interface" | "mirror/country")
        }
        "string" => matches!(
            q.tag.as_str(),
            "netcfg/get_hostname"
                | "netcfg/get_domain"
                | "passwd/user-fullname"
                | "passwd/username"
        ),
        _ => false,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    Details,
    Close,
    Continue,
    Back,
    Choice(usize),
    Up,
    Down,
    Reveal,
}
type Answer = mpsc::Sender<Option<Vec<Question>>>;

#[derive(Default)]
struct Wizard {
    step: usize,
    running: bool,
    done: Option<bool>,
    progress: Progress,
    questions: Vec<Question>,
    index: usize,
    back: bool,
    answer: Option<Answer>,
    scroll: usize,
    max_scroll: usize,
    cursor: usize,
    reveal_selection: bool,
    reveal: bool,
    details: bool,
    search: String,
    field: senin_ui::TextInput,
    hits: Vec<(Button, A)>,
    hover: Option<Button>,
    pressed: Option<Button>,
}

fn wrap(c: &Canvas<'_>, text: &str, width: f32) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut buf = String::new();
        for word in line.split_whitespace() {
            if !buf.is_empty() && c.label_width(&format!("{buf} {word}"), 14.) > width {
                out.push(std::mem::take(&mut buf));
            }
            if !buf.is_empty() {
                buf.push(' ');
            }
            for ch in word.chars() {
                buf.push(ch);
                if c.label_width(&buf, 14.) >= width {
                    out.push(std::mem::take(&mut buf));
                }
            }
        }
        out.push(buf);
    }
    out
}

impl Wizard {
    fn question(&self) -> Option<&Question> {
        self.questions.get(self.index)
    }
    fn reset(&mut self) {
        self.scroll = 0;
        self.max_scroll = 0;
        self.reveal = false;
        self.field = if self.question().is_some_and(|q| q.kind == "password") {
            senin_ui::TextInput::password(512)
        } else {
            senin_ui::TextInput::bytes(512)
        };
        self.details = false;
        self.search.clear();
        self.pressed = None;
        self.hover = None;
        if let Some(q) = self.question() {
            let pos = q
                .keys
                .iter()
                .position(|v| v == &q.value)
                .unwrap_or_default();
            if q.kind != "error" {
                self.step = stage(&q.tag);
            }
            self.cursor = pos;
            self.reveal_selection = true;
        }
    }
    fn button(&mut self, c: &mut Canvas<'_>, b: Button, a: A, label: &str, primary: bool) {
        self.hits.push((b, a));
        c.fill(
            a,
            10.,
            if self.hover == Some(b) {
                HOVER
            } else if primary {
                SELECT
            } else {
                WELL
            },
        );
        c.outline_alpha(
            a,
            10.,
            if primary { TEAL } else { TEXT },
            if primary { 65 } else { 22 },
        );
        c.text(
            a,
            label,
            13.5,
            if primary { TEAL } else { TEXT },
            false,
            true,
        );
    }
    fn draw(&mut self, cfg: Configure, fonts: &Fonts, icon: &Pixmap) -> io::Result<Pixmap> {
        self.hits.clear();
        let (w, h) = (cfg.width as f32, cfg.height as f32);
        let mut c = Canvas::new(
            Pixmap::new(cfg.width, cfg.height).ok_or(io::ErrorKind::InvalidInput)?,
            1.,
            fonts,
        );
        c.fill(A::new(0., 0., w, h), 0., BG);
        let side = if w >= 650. { 205. } else { 0. };
        if side > 0. {
            c.fill(A::new(0., 0., side, h), 0., SIDE);
            c.fill(A::new(side - 1., 0., 1., h), 0., LINE);
            c.photo(A::new(19., 19., 22., 22.), icon);
            c.text(
                A::new(52., 0., 150., 60.),
                "Senin Installer",
                15.,
                TEXT,
                true,
                false,
            );
            let spacing = ((h - 108.) / STEPS.len() as f32).clamp(23., 36.);
            for (i, (glyph, name)) in STEPS.iter().enumerate() {
                let y = 64. + i as f32 * spacing;
                if y + 34. > h - 36. {
                    break;
                }
                if i == self.step {
                    c.fill(
                        A::new(10., y + 18. - spacing / 2., 184., spacing - 2.),
                        9.,
                        SELECT,
                    );
                }
                let color = if i == self.step { TEAL } else { MUTED };
                c.icon(30., y + 17., 16., glyph, color);
                c.text(
                    A::new(50., y, 140., 34.),
                    name,
                    13.5,
                    color,
                    i == self.step,
                    false,
                );
            }
            c.text(
                A::new(23., h - 43., 150., 30.),
                "Live session",
                12.5,
                MUTED,
                false,
                false,
            );
        }
        let x = side + 25.;
        let width = w - x - 25.;
        c.text(
            A::new(x, 0., width - 32., 60.),
            STEPS[self.step].1,
            18.,
            TEXT,
            true,
            false,
        );

        let footer = h - 65.;
        if !self.running || self.done.is_some() {
            let a = A::new(w - 47., 13., 36., 34.);
            self.hits.push((Button::Close, a));
            if self.hover == Some(Button::Close) {
                c.fill(a, 8., 0xb44445);
            }
            c.icon(a.x + 18., 30., 18., "close", TEXT);
        }
        let mut action = Some("Continue");
        if !self.running {
            let mut y = 66.;
            let gap = ((h - 265.) / 6.).clamp(25., 43.);
            for (heading, lines) in [
                (
                    "Try Senin OS",
                    [
                        "Close this window to explore the live desktop.",
                        "Double-click Install Senin OS to return.",
                    ],
                ),
                (
                    "Install Senin OS",
                    [
                        "Choose your language, account and storage settings.",
                        "Review the disk changes before you confirm them.",
                    ],
                ),
                (
                    "System",
                    [
                        "Senin OS  ·  Debian 13  ·  amd64",
                        if Path::new("/sys/firmware/efi").exists() {
                            "Boot mode  ·  UEFI"
                        } else {
                            "Boot mode  ·  BIOS"
                        },
                    ],
                ),
            ] {
                if y + gap * 2. > h - 67. {
                    break;
                }
                c.text(A::new(x, y, width, 20.), heading, 14., TEXT, true, false);
                let line = c.label_width(heading, 14.) + 16.;
                if width > line {
                    c.fill(A::new(x + line, y + 10., width - line, 1.), 0., LINE);
                }
                for line in lines {
                    y += gap;
                    c.text(A::new(x, y, width, 21.), line, 13.5, TEXT, false, false);
                }
                y += gap + 11.;
            }
        } else if let Some(ok) = self.done {
            let (headline, detail) = if ok {
                (
                    "Senin OS is installed",
                    "Shut down, remove the installation medium and start your computer to sign in.",
                )
            } else {
                (
                    "Installation stopped",
                    "Installation did not finish. Check the installation medium and try again.",
                )
            };
            c.text(
                A::new(x, 75., width, 28.),
                headline,
                16.,
                if ok { TEAL } else { TEXT },
                true,
                false,
            );
            for (i, s) in wrap(&c, detail, width).iter().enumerate() {
                c.text(
                    A::new(x, 119. + i as f32 * 22., width, 22.),
                    s,
                    14.,
                    TEXT,
                    false,
                    false,
                );
            }
            action = Some("Close");
        } else if self.question().is_some() {
            self.form(&mut c, x, width, footer);
            let q = self.question().unwrap();
            if q.network_failure() {
                action = Some("Continue offline");
            } else if q.dangerous() && q.value == "true" {
                action = Some("Write changes");
            }
            if self.back || self.index > 0 {
                self.button(
                    &mut c,
                    Button::Back,
                    A::new(w - 249., footer + 14., 84., 34.),
                    "Back",
                    false,
                );
            }
        } else {
            let p = &self.progress;
            let mut y = 74.;
            for s in wrap(
                &c,
                if p.title.is_empty() {
                    "Preparing installation…"
                } else {
                    &p.title
                },
                width,
            ) {
                c.text(A::new(x, y, width, 23.), &s, 14., TEXT, true, false);
                y += 23.;
            }
            y += 18.;
            if let Some(f) = p.fraction() {
                c.fill(A::new(x, y, width, 7.), 4., WELL);
                if f > 0. {
                    c.fill(A::new(x, y, width * f, 7.), 4., TEAL);
                }
                c.text(
                    A::new(x, footer + 14., 90., 34.),
                    &format!("{:.0}%", f * 100.),
                    13.5,
                    MUTED,
                    false,
                    false,
                );
                y += 24.;
            }
            for s in wrap(&c, &p.info, width) {
                if y + 22. > footer {
                    break;
                }
                c.text(A::new(x, y, width, 22.), &s, 13.5, MUTED, false, false);
                y += 22.;
            }
            action = None;
        }
        c.fill(A::new(x, footer, width, 1.), 0., LINE);
        if let Some(label) = action {
            let bw = match label {
                "Write changes" => 132.,
                "Continue offline" => 156.,
                _ => 102.,
            };
            self.button(
                &mut c,
                Button::Continue,
                A::new(w - 25. - bw, footer + 14., bw, 34.),
                label,
                true,
            );
        }
        Ok(c.pixels)
    }

    fn form(&mut self, c: &mut Canvas<'_>, x: f32, width: f32, footer: f32) {
        let q = &self.questions[self.index];
        let input = matches!(q.kind.as_str(), "string" | "password");
        let help = optional_help(q);
        let label = match q.label.as_str() {
            "" => &q.tag,
            "Country, territory or area:" => "Country or region",
            "Full name for the new user:" => "Full name",
            "Username for your account:" => "Username",
            "Select your time zone:" => "Time zone",
            label => label,
        };
        let heading = wrap(c, label, width - if help { 112. } else { 18. });
        let mut top = 68.;
        let color = if q.kind == "error" || q.dangerous() {
            TEAL
        } else {
            TEXT
        };
        let mut lines = Vec::new();
        for s in heading {
            if top + 125. < footer {
                c.text(
                    A::new(x, top, width - 14., 21.),
                    &s,
                    14.,
                    color,
                    true,
                    false,
                );
                top += 21.;
            } else {
                lines.push(s);
            }
        }
        top += 10.;
        if !help || self.details {
            lines.extend(wrap(c, &q.detail, width - 18.));
        }
        let display = |s: &str| s.replace('\t', "  ");
        if let Some(selected) = q.choices.get(self.cursor) {
            if c.label_width(selected, 13.5) > width - 49. {
                lines.extend(wrap(c, &display(selected), width - 18.));
            }
        }
        let bottom = footer - if input { 65. } else { 10. };
        let rows = (((bottom - top) / 32.) as usize).max(1);
        let text_rows = (lines.len() * 21).div_ceil(32);
        let count = q.choices.len();
        self.max_scroll = (text_rows + count).saturating_sub(rows);
        // Keep short explanations visible while scrolling long option lists.
        let pinned = if text_rows + 3 <= rows { text_rows } else { 0 };
        if self.reveal_selection && pinned == text_rows && count > 0 {
            self.scroll = (text_rows + self.cursor + 1).saturating_sub(rows);
        }
        self.reveal_selection = false;
        self.scroll = self.scroll.min(self.max_scroll);
        let mut y = top;
        for (i, s) in lines.iter().enumerate() {
            let offset = if pinned > 0 {
                0.
            } else {
                self.scroll as f32 * 32.
            };
            let yy = top + i as f32 * 21. - offset;
            if yy >= top - 8. && yy + 21. <= bottom {
                c.text(
                    A::new(x, yy, width - 14., 21.),
                    s,
                    13.5,
                    MUTED,
                    false,
                    false,
                );
            }
        }
        y += text_rows as f32 * 32. - self.scroll as f32 * 32.;
        for (i, s) in q.choices.iter().enumerate() {
            let yy = y + i as f32 * 32.;
            if yy < top + pinned as f32 * 32. || yy + 30. > bottom {
                continue;
            }
            let b = Button::Choice(i);
            let a = A::new(x, yy, width - 14., 30.);
            self.hits.push((b, a));
            let on = q.selected(i);
            c.fill(
                a,
                8.,
                if on {
                    SELECT
                } else if self.hover == Some(b) {
                    HOVER
                } else {
                    BG
                },
            );
            if q.kind == "multiselect" && i == self.cursor {
                c.outline_alpha(a, 8., TEAL, 100);
            }
            let color = if on { TEAL } else { TEXT };
            if on {
                c.icon(x + 15., yy + 15., 14., "tick", color);
            }
            c.text(
                A::new(x + 30., yy, width - 49., 30.),
                &display(s),
                13.5,
                color,
                on,
                false,
            );
        }
        if input {
            let pw = q.kind == "password";
            let a = A::new(x, footer - 53., width - if pw { 78. } else { 0. }, 36.);
            c.fill(a, 9., WELL);
            c.outline_alpha(a, 9., TEAL, 140);
            self.field.paint(
                c,
                A::new(x + 12., a.y, a.w - 18., 36.),
                &q.value,
                "",
                14.,
                true,
            );
            if pw {
                self.button(
                    c,
                    Button::Reveal,
                    A::new(x + width - 70., a.y, 70., 36.),
                    if self.reveal { "Hide" } else { "Show" },
                    false,
                );
            }
        }
        if self.max_scroll > 0 {
            let track = bottom - top;
            let thumb = (track * rows as f32 / (rows + self.max_scroll) as f32).max(14.);
            c.fill(
                A::new(
                    x + width - 5.,
                    top + (track - thumb) * self.scroll as f32 / self.max_scroll as f32,
                    5.,
                    thumb,
                ),
                2.5,
                MUTED,
            );
            self.button(c, Button::Up, A::new(x, footer + 14., 34., 34.), "↑", false);
            self.button(
                c,
                Button::Down,
                A::new(x + 40., footer + 14., 34., 34.),
                "↓",
                false,
            );
        }
        if help {
            let a = A::new(x + width - 96., 63., 96., 30.);
            self.hits.push((Button::Details, a));
            if self.hover == Some(Button::Details) {
                c.fill(a, 8., HOVER);
            }
            c.text(
                a,
                if self.details {
                    "Hide details"
                } else {
                    "Details"
                },
                13.5,
                TEAL,
                false,
                true,
            );
        }
    }
    fn key(
        &mut self,
        key: Key,
        mods: senin_display::Modifiers,
        stream: &mut impl io::Write,
    ) -> Option<Button> {
        use NamedKey::*;
        if key == Key::Named(Escape) {
            return Some(if self.running && self.done.is_none() {
                Button::Back
            } else {
                Button::Close
            });
        }
        if key == Key::Named(Enter) {
            if self
                .question()
                .is_some_and(|q| q.dangerous() && q.value == "true")
            {
                return None;
            }
            return Some(Button::Continue);
        }
        let q = self.questions.get_mut(self.index)?;
        if matches!(q.kind.as_str(), "password" | "string") {
            match key {
                Key::Text('u') if mods.ctrl => {
                    q.value.clear();
                    self.field.reset();
                }
                Key::Named(Up) => return Some(Button::Up),
                Key::Named(Down) => return Some(Button::Down),
                _ if q.kind == "password" => {
                    self.field.edit(&mut q.value, key, mods);
                }
                _ => {
                    self.field.key(&mut q.value, key, mods, stream);
                }
            }
        } else if !q.keys.is_empty() {
            let last = q.keys.len() - 1;
            let next = match key {
                Key::Named(Up | Left) => self.cursor.saturating_sub(1),
                Key::Named(Down | Right) => self.cursor.saturating_add(1).min(last),
                Key::Named(Home) => 0,
                Key::Named(End) => last,
                Key::Text(' ') if q.kind == "multiselect" => {
                    return Some(Button::Choice(self.cursor))
                }
                Key::Named(Backspace) => {
                    self.search.pop();
                    return None;
                }
                Key::Text(ch) => {
                    self.search.push(ch.to_ascii_lowercase());
                    let find = |s: &str| {
                        q.choices
                            .iter()
                            .position(|v| v.trim_start().to_lowercase().starts_with(s))
                    };
                    if let Some(i) = find(&self.search) {
                        i
                    } else {
                        self.search = ch.to_lowercase().collect();
                        find(&self.search)?
                    }
                }
                _ => return None,
            };
            if matches!(key, Key::Named(_)) {
                self.search.clear();
            }
            self.cursor = next;
            self.reveal_selection = true;
            self.scroll = (self.max_scroll + next + 1).saturating_sub(q.keys.len());
            if q.kind != "multiselect" {
                q.choose(next);
            }
        } else if key == Key::Named(Down) {
            return Some(Button::Down);
        } else if key == Key::Named(Up) {
            return Some(Button::Up);
        }
        None
    }
    fn act(&mut self, b: Button, tx: &mpsc::Sender<Message>) -> bool {
        match b {
            Button::Close => return !self.running || self.done.is_some(),
            Button::Continue if self.done.is_some() => return true,
            Button::Continue if !self.running => {
                self.running = true;
                self.step = 1;
                debconf::start(tx.clone());
            }
            Button::Back if self.index > 0 => {
                self.index -= 1;
                self.reset();
            }
            Button::Continue if self.index + 1 < self.questions.len() => {
                self.index += 1;
                self.reset();
            }
            Button::Continue | Button::Back => {
                if b == Button::Back && !self.back {
                    return false;
                }
                if let Some(answer) = self.answer.take() {
                    let items = std::mem::take(&mut self.questions);
                    let _ = answer.send(if b == Button::Continue {
                        Some(items)
                    } else {
                        None
                    });
                    self.index = 0;
                    self.progress = Progress::default();
                    self.reset();
                }
            }
            Button::Reveal => {
                self.reveal = !self.reveal;
                self.field.set_revealed(self.reveal);
            }
            Button::Details => {
                self.details = !self.details;
                self.scroll = 0;
                self.reveal_selection = !self.details;
            }
            Button::Choice(i) => {
                self.cursor = i;
                self.questions[self.index].choose(i);
            }
            Button::Up => self.scroll = self.scroll.saturating_sub(1),
            Button::Down => self.scroll = (self.scroll + 1).min(self.max_scroll),
        }
        false
    }
    fn hit(&self, x: i32, y: i32) -> Option<Button> {
        self.hits
            .iter()
            .find(|(_, a)| a.contains((x as f32, y as f32)))
            .map(|(b, _)| *b)
    }
}
fn main() -> io::Result<()> {
    let lock = fs::File::create(
        Path::new(&env::var_os("XDG_RUNTIME_DIR").ok_or(io::ErrorKind::NotFound)?)
            .join("senin-installer.lock"),
    )?;
    match lock.try_lock() {
        Ok(()) => (),
        Err(fs::TryLockError::WouldBlock) => return Ok(()),
        Err(fs::TryLockError::Error(e)) => return Err(e),
    }
    let mut stream = UnixStream::connect(
        env::var_os(senin_display::DISPLAY_ENV).ok_or(io::ErrorKind::NotConnected)?,
    )?;
    let fonts = Fonts::load().map_err(|e| io::Error::other(e.to_string()))?;
    let icon = Pixmap::load_png("/usr/local/libexec/senin-live/installer.png")
        .map_err(io::Error::other)?;
    senin_display::hello_decorated(&mut stream)?;
    senin_display::title(&mut stream, "Install Senin OS")?;
    let mut config: Option<Configure> = None;

    let mut ui = Wizard::default();
    let (tx, rx) = mpsc::channel();
    let input = tx.clone();
    let mut reader = stream.try_clone()?;
    thread::spawn(move || loop {
        let event = Event::read_from(&mut reader);
        let stop = event.is_err();
        if input.send(Message::Display(event)).is_err() || stop {
            break;
        }
    });
    let mut drawn = Instant::now();
    while let Ok(message) = rx.recv() {
        let mut clicked = None;
        match message {
            Message::Ask(q, back, answer) => {
                ui.questions = q;
                ui.back = back;
                ui.answer = Some(answer);
                ui.index = 0;
                ui.reset();
            }
            Message::Progress(p) => {
                if ui.answer.is_some() || ui.done.is_some() {
                    continue;
                }
                // Component retrieval is part of the keyboard transition.
                // Keep that step selected until cdebconf sends the next
                // question, so the sidebar does not jump to Installation.
                ui.step = 2;
                ui.progress = p;
                if drawn.elapsed() < Duration::from_millis(65) && ui.progress.fraction().is_some() {
                    continue;
                }
            }
            Message::End(ok) => {
                ui = Wizard {
                    running: true,
                    done: Some(ok),
                    step: if ok { 11 } else { ui.step },
                    ..Default::default()
                };
            }
            Message::Display(event) => match event? {
                Event::Configure(cfg) => {
                    config = Some(cfg);
                    ui.pressed = None;
                }
                Event::Close => clicked = Some(Button::Close),
                Event::Key { key, modifiers } => clicked = ui.key(key, modifiers, &mut stream),
                Event::ClipboardText(text) => {
                    if let Some(q) = ui
                        .questions
                        .get_mut(ui.index)
                        .filter(|q| q.kind == "string")
                    {
                        ui.field.paste(&mut q.value, &text);
                    }
                }
                ref event
                    if ui
                        .question()
                        .is_some_and(|q| matches!(q.kind.as_str(), "password" | "string"))
                        && ui.field.pointer_inside(event) => {}
                Event::Motion { x, y } => {
                    let next = ui.hit(x, y);
                    if ui.hover == next {
                        continue;
                    }
                    ui.hover = next;
                }
                Event::Button {
                    x,
                    y,
                    pressed: true,
                } => {
                    ui.pressed = ui.hit(x, y);
                    if ui.pressed.is_none() && y < 60 {
                        senin_display::window_action(&mut stream, WindowAction::Move)?;
                    }
                    continue;
                }
                Event::Button {
                    x,
                    y,
                    pressed: false,
                } => clicked = ui.pressed.take().filter(|b| Some(*b) == ui.hit(x, y)),
                Event::Scroll { lines } => {
                    ui.scroll = ui
                        .scroll
                        .saturating_add_signed(-(lines as isize))
                        .min(ui.max_scroll);
                }
                Event::Focus(false) => {
                    ui.pressed = None;
                    ui.hover = None;
                    ui.reveal = false;
                }
                _ => continue,
            },
        }
        if let Some(b) = clicked {
            if ui.act(b, &tx) {
                break;
            }
        }
        if let Some(cfg) = config {
            senin_display::present(&mut stream, cfg, ui.draw(cfg, &fonts, &icon)?.data())?;
            drawn = Instant::now();
        }
    }
    Ok(())
}
