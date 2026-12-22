mod art;
mod auth;
mod controls;
use controls::{Controls, Tool};
mod selection;
use selection::{hit, Selection};
pub(crate) mod unlock;

use std::{
    fs,
    path::PathBuf,
    sync::mpsc::TryRecvError,
    time::{Duration, Instant},
};

use fontdue::Font;
use senin_display::{Key, Modifiers, NamedKey};
use zeroize::Zeroizing;

use crate::{
    geometry::{Point, Rectangle, Size},
    render::{Canvas, Image, Scene},
    shell::Clock,
    Error,
};

use self::auth::{Auth, Command, Status};

#[derive(Clone)]
struct Account {
    username: String,
    label: String,
}

fn accounts(only_uid: Option<u32>) -> Vec<Account> {
    let uid_min = fs::read_to_string("/etc/login.defs")
        .ok()
        .and_then(|text| {
            text.lines().find_map(|line| {
                let mut fields = line.split_whitespace();
                (fields.next()? == "UID_MIN").then(|| fields.next()?.parse::<u32>().ok())?
            })
        })
        .unwrap_or(1000);
    fs::read_to_string("/etc/passwd")
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let fields: Vec<_> = line.split(':').collect();
            let [username, _, uid, _, gecos, _, shell] = fields.as_slice() else {
                return None;
            };
            let uid = uid.parse::<u32>().ok()?;
            if only_uid.is_some_and(|id| id != uid)
                || !(uid_min..65534).contains(&uid)
                || shell.ends_with("/nologin")
                || shell.ends_with("/false")
            {
                return None;
            }
            let full_name = gecos.split(',').next().unwrap_or_default().trim();
            Some(Account {
                username: (*username).to_owned(),
                label: if full_name.is_empty() || full_name == *username {
                    (*username).to_owned()
                } else {
                    format!("{username} · {full_name}")
                },
            })
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Account,
    Tool(Tool),
    Name,
    Reveal,
    Answer,
    Submit,
}

struct Layout {
    name_size: f32,
    name: Rectangle,
    account: Rectangle,
    output: Size,
    footer_y: i32,
    pad: i32,
    field: Rectangle,
    answer: Rectangle,
    reveal: Rectangle,
    submit: Rectangle,
    message: Rectangle,
}

impl Layout {
    fn new(output: Size, font: &Font, account: Option<&Account>) -> Self {
        let pad = (output.w / 40).clamp(16, 36);
        let width = (output.w - 2 * pad).clamp(100, 308);
        let x = (output.w - width) / 2;
        let (name_h, gap, field_h) = (38, 14, 44);
        let y = (output.h - name_h - gap - field_h) / 2;
        let field_y = y + name_h + gap;

        // Keep the text itself centered even when the account picker is available.
        let name = account.map_or("", |a| a.username.as_str());
        let available = (output.w - 2 * (pad + 24)).max(1);
        let mut name_size = 27.;
        let mut name_width = text_width(font, name, name_size);
        if name_width > available {
            name_size = (name_size * available as f32 / name_width as f32).max(16.);
            name_width = text_width(font, name, name_size).min(available);
        }
        let name_x = (output.w - name_width) / 2;
        Self {
            output,
            pad,
            footer_y: output.h - pad - 30,
            name_size,
            name: rect(name_x, y, name_width, name_h),
            account: rect(name_x - 24, y, name_width + 48, name_h),
            field: rect(x, field_y, width, field_h),
            answer: rect(x, field_y, width - 72, field_h),
            reveal: rect(x + width - 72, field_y + 5, 34, 34),
            submit: rect(x + width - 36, field_y + 7, 30, 30),
            message: rect(pad, field_y + field_h + 8, output.w - 2 * pad, 24),
        }
    }
}

pub(crate) struct Greeter {
    accounts: Vec<Account>,
    selected: usize,
    answer: Zeroizing<String>,
    selection: senin_ui::TextInput,
    name_selection: Selection,
    reveal_key: bool,
    revealed_until: Option<Instant>,
    controls: Controls,
    status: Option<Status>,
    denied: bool,
    focus: Target,
    pressed: Option<Target>,
    clock: Option<Clock>,
    auth: Auth,
    socket: Option<PathBuf>,
}

impl Greeter {
    pub fn new() -> Result<Self, Error> {
        let socket =
            PathBuf::from(std::env::var_os("GREETD_SOCK").ok_or("GREETD_SOCK is required")?);
        let mut greeter =
            Self::with_auth(accounts(None), Auth::spawn(socket.clone()), Some(socket));
        greeter.select();
        Ok(greeter)
    }

    fn with_auth(accounts: Vec<Account>, auth: Auth, socket: Option<PathBuf>) -> Self {
        Self {
            accounts,
            selected: 0,
            answer: Zeroizing::new(String::with_capacity(1028)),
            selection: senin_ui::TextInput::password(1024),
            name_selection: Selection::default(),
            reveal_key: false,
            revealed_until: None,
            controls: Controls::new(socket.is_some()),
            status: None,
            denied: false,
            focus: Target::Answer,
            pressed: None,
            clock: Clock::now(),
            auth,
            socket,
        }
    }

    pub fn poll(&mut self) -> (bool, bool) {
        let clock = Clock::now();
        let expired = self.expire_reveal(Instant::now());
        let changed = self.controls.poll();
        let clock_changed = clock != self.clock || expired || changed;
        self.clock = clock;
        let status = match self.auth.status.try_recv() {
            Ok(status) => status,
            Err(TryRecvError::Disconnected) if self.status.is_none() => Status::Unavailable,
            Err(_) => return (clock_changed, false),
        };
        match status {
            Status::Started => return (true, true),
            Status::Denied => {
                self.denied = true;
                self.select();
            }
            status => self.status = Some(status),
        }
        (true, false)
    }

    pub fn waiting(&self) -> bool {
        self.status.is_none() && !self.accounts.is_empty()
    }

    fn masked(&self) -> bool {
        matches!(self.status, Some(Status::Prompt { masked: true, .. }))
    }

    fn expire_reveal(&mut self, now: Instant) -> bool {
        if self.revealed_until.is_some_and(|end| now >= end) {
            self.revealed_until = None;
            return true;
        }
        false
    }

    fn showing(&self) -> bool {
        self.reveal_key || self.revealed_until.is_some()
    }

    fn input_layout(&self, font: &Font, bounds: Rectangle) -> senin_ui::InputLayout<'_> {
        self.selection
            .set_revealed(!self.masked() || self.showing());
        self.selection.layout(
            senin_ui::Area::new(
                bounds.loc.x as f32,
                bounds.loc.y as f32,
                bounds.size.w as f32,
                bounds.size.h as f32,
            ),
            &self.answer,
            self.focus == Target::Answer,
            21.,
            |g| {
                senin_ui::emoji::symbols(g)
                    .map(|s| s.advance(font, 16., 1.))
                    .sum()
            },
        )
    }

    pub fn reveal(&mut self, held: bool) -> bool {
        let show =
            held && self.masked() && self.focus == Target::Answer && self.controls.menu.is_none();
        let changed = self.reveal_key != show;
        self.reveal_key = show;
        changed
    }

    fn reset_input(&mut self) {
        self.answer = Zeroizing::new(String::with_capacity(1024));
        self.selection.reset();
        self.name_selection = Selection::default();
        self.leave();
        self.focus = Target::Answer;
    }

    pub fn key(&mut self, key: Key, mods: Modifiers) {
        if self.menu_key(key) {
            return;
        }
        match key {
            Key::Named(NamedKey::F2) => {
                self.reveal(true);
            }
            Key::Named(NamedKey::Tab) => {
                self.leave();
                self.name_selection = Selection::default();
                self.focus = match (self.focus, mods.shift, self.accounts.len() > 1) {
                    (Target::Answer, false, _) | (Target::Account, true, _) => Target::Submit,
                    (Target::Submit, false, true) | (Target::Answer, true, true) => Target::Account,
                    _ => Target::Answer,
                };
            }
            Key::Named(NamedKey::Left | NamedKey::Right) if self.focus == Target::Account => {
                self.switch(if key == Key::Named(NamedKey::Left) {
                    -1
                } else {
                    1
                });
            }
            Key::Named(NamedKey::Enter) if self.focus == Target::Account => {
                self.focus = Target::Answer
            }
            Key::Named(NamedKey::Enter) => self.submit(),
            Key::Named(NamedKey::Escape) => self.reset_input(),
            Key::Text('a' | 'A') if mods.ctrl && self.focus == Target::Name => {
                if let Some(account) = self.accounts.get(self.selected) {
                    self.name_selection = Selection {
                        anchor: 0,
                        cursor: account.username.chars().count(),
                    };
                }
            }
            _ if matches!(self.focus, Target::Answer | Target::Name)
                && matches!(self.status, Some(Status::Prompt { .. })) =>
            {
                self.focus = Target::Answer;
                self.name_selection = Selection::default();
                // Keep deleted password bytes out of the live buffer's spare capacity.
                let mut next = Zeroizing::new(String::with_capacity(1024));
                next.push_str(&self.answer);
                if self.selection.edit(&mut next, key, mods) {
                    use zeroize::Zeroize;
                    self.answer.zeroize();
                    self.answer.push_str(&next);
                }
                if self.answer.is_empty() {
                    self.revealed_until = None;
                } else if self.revealed_until.is_some() {
                    self.revealed_until = Some(Instant::now() + Duration::from_secs(15));
                }
                if matches!(key, Key::Text(_)) {
                    self.denied = false;
                }
            }
            _ => {}
        }
    }

    fn select_at(&mut self, font: &Font, layout: &Layout, point: Point, extend: bool) {
        match self.pressed {
            Some(Target::Answer) => {
                if extend {
                    self.selection.drag(point.x as f32);
                } else {
                    self.selection.press(point.x as f32);
                }
            }
            Some(Target::Name) => {
                if let Some(account) = self.accounts.get(self.selected) {
                    self.name_selection.place(
                        hit(
                            font,
                            &account.username,
                            layout.name_size,
                            point.x - layout.name.loc.x,
                        ),
                        extend,
                    );
                }
            }
            _ => {}
        }
    }

    pub fn button(&mut self, font: &Font, size: Size, point: Point, pressed: bool) {
        let layout = Layout::new(size, font, self.accounts.get(self.selected));
        if pressed {
            self.name_selection = Selection::default();
            if let Some(tool) = self.tool_at(&layout, point) {
                self.reveal_key = false;
                self.revealed_until = None;
                self.pressed = Some(Target::Tool(tool));
                return;
            }
            if self.controls.menu.is_some() {
                self.leave();
                return;
            }
            self.pressed = if layout.submit.contains(point) {
                Some(Target::Submit)
            } else if layout.reveal.contains(point) && self.masked() {
                Some(Target::Reveal)
            } else if self.accounts.len() > 1 && layout.account.contains(point) {
                Some(Target::Account)
            } else if layout.name.contains(point) {
                Some(Target::Name)
            } else if layout.answer.contains(point) {
                Some(Target::Answer)
            } else {
                None
            };
            if !matches!(self.pressed, Some(Target::Answer | Target::Reveal)) {
                self.revealed_until = None;
                self.reveal_key = false;
            }
            if let Some(target) = self.pressed {
                self.focus = if target == Target::Reveal {
                    Target::Answer
                } else {
                    target
                };
                if self.focus != Target::Answer {
                    self.reveal_key = false;
                }
                self.select_at(font, &layout, point, false);
            }
        } else {
            self.selection.release();
            match self.pressed.take() {
                Some(Target::Submit) if layout.submit.contains(point) => self.submit(),
                Some(Target::Reveal) if self.masked() && layout.reveal.contains(point) => {
                    self.revealed_until = if self.revealed_until.is_some() {
                        None
                    } else {
                        Some(Instant::now() + Duration::from_secs(15))
                    };
                }
                Some(Target::Account) if layout.account.contains(point) => {
                    self.open_menu(controls::Menu::Accounts)
                }
                Some(Target::Tool(tool)) if self.tool_at(&layout, point) == Some(tool) => {
                    self.activate_tool(tool)
                }
                _ => {}
            }
        }
    }

    pub fn leave(&mut self) {
        self.pressed = None;
        self.reveal_key = false;
        self.revealed_until = None;
        self.controls.close();
    }

    pub fn hover_changed(&mut self, font: &Font, size: Size, previous: Point, next: Point) -> bool {
        let layout = Layout::new(size, font, self.accounts.get(self.selected));
        if let Some(Target::Tool(Tool::Level(_))) = self.pressed {
            if let Some(Tool::Level(level)) = self.tool_at(&layout, next) {
                self.activate_tool(Tool::Level(level));
            }
            return true;
        }
        if matches!(self.pressed, Some(Target::Answer | Target::Name)) {
            self.select_at(font, &layout, next, true);
            return true;
        }
        if self.pressed == Some(Target::Reveal) && !layout.reveal.contains(next) {
            self.pressed = None;
            return true;
        }
        let changed = |bounds: Rectangle| bounds.contains(previous) != bounds.contains(next);
        (self.masked() && changed(layout.reveal))
            || (self.status.is_some() && changed(layout.submit))
            || (self.accounts.len() > 1 && changed(layout.account))
            || self.tool_at(&layout, previous) != self.tool_at(&layout, next)
    }

    fn switch(&mut self, delta: isize) {
        if self.accounts.len() < 2 || self.waiting() {
            return;
        }
        self.selected =
            (self.selected as isize + delta).rem_euclid(self.accounts.len() as isize) as usize;
        self.denied = false;
        self.select();
    }

    fn select(&mut self) {
        let Some(account) = self.accounts.get(self.selected) else {
            return;
        };
        let command = Command::Select(account.username.clone());
        if let Err(failed) = self.auth.commands.send(command) {
            self.auth = match &self.socket {
                Some(path) => Auth::spawn(path.clone()),
                None => unlock::auth(),
            };
            let _ = self.auth.commands.send(failed.0);
        }
        self.reset_input();
        self.status = None;
    }

    fn submit(&mut self) {
        if matches!(self.status, Some(Status::Unavailable)) {
            self.select();
            return;
        }
        if matches!(self.status, Some(Status::Prompt { .. } | Status::Ready)) {
            let command = Command::Submit(std::mem::take(&mut self.answer));
            self.reset_input();
            self.status = self
                .auth
                .commands
                .send(command)
                .err()
                .map(|_| Status::Unavailable);
            self.focus = Target::Answer;
        }
    }

    // Never transfer the input buffer, password pixels or a screen capture.
    pub fn handoff(&self, wallpaper: &Image, font: &Font, output: Size) -> Canvas {
        signing_in(wallpaper, font, output, self.accounts.get(self.selected))
    }

    pub fn draw(&self, scene: &mut impl Scene, font: &Font, output: Size, pointer: Point) {
        let prompt = match &self.status {
            Some(Status::Prompt { text, .. })
                if text.trim().trim_end_matches(':') == "Password" =>
            {
                "Password"
            }
            Some(Status::Prompt { text, .. }) => text.trim().trim_end_matches(':'),
            Some(Status::Ready) => "Continue to desktop",
            Some(Status::Unavailable) => "Unavailable. Enter to retry.",
            _ if self.accounts.is_empty() => "No local accounts available",
            _ => "Signing in…",
        };
        draw(
            scene,
            font,
            output,
            &View {
                account: self.accounts.get(self.selected),
                multiple: self.accounts.len() > 1,
                editor: Some(self),
                prompt,
                error: self.denied,
                enabled: self.status.is_some() && !self.accounts.is_empty(),
                editing: matches!(self.status, Some(Status::Prompt { .. })),
                focus: Some(self.focus),
                pointer,
                pressed: self.pressed == Some(Target::Submit),
                clock: self.clock,
            },
        );
    }
}

fn signing_in(wallpaper: &Image, font: &Font, output: Size, account: Option<&Account>) -> Canvas {
    let mut canvas = Canvas::new(output);
    canvas.wallpaper(wallpaper);
    dim(&mut canvas, output);
    draw(
        &mut canvas,
        font,
        output,
        &View {
            account,
            multiple: false,
            editor: None,
            prompt: "Signing in…",
            error: false,
            enabled: false,
            editing: false,
            focus: None,
            pointer: (-1, -1).into(),
            pressed: false,
            clock: Clock::now(),
        },
    );
    canvas
}

pub(crate) struct Reveal {
    account: Option<Account>,
    frame: Option<Image>,
    start: Option<Instant>,
    progress: f64,
}

impl Reveal {
    const DURATION: Duration = Duration::from_millis(440);

    pub fn new() -> Self {
        let username = std::env::var("USER").unwrap_or_default();
        Self {
            account: accounts(None)
                .into_iter()
                .find(|account| account.username == username),
            frame: None,
            start: None,
            progress: 0.0,
        }
    }

    pub fn presented(&mut self) {
        self.start.get_or_insert_with(Instant::now);
    }

    pub fn advance(&mut self, now: Instant, reduced_motion: bool) -> bool {
        let duration = if reduced_motion {
            Duration::from_millis(120)
        } else {
            Self::DURATION
        };
        self.progress = self.start.map_or(0.0, |start| {
            now.saturating_duration_since(start).as_secs_f64() / duration.as_secs_f64()
        });
        self.progress < 1.0
    }

    pub fn draw(
        &mut self,
        scene: &mut impl Scene,
        wallpaper: &Image,
        font: &Font,
        output: Size,
        reduced_motion: bool,
    ) {
        if self.frame.as_ref().is_none_or(|frame| frame.size != output) {
            let canvas = signing_in(wallpaper, font, output, self.account.as_ref());
            let pixels = canvas
                .pixels
                .into_iter()
                .flat_map(|pixel| (pixel | 0xff000000).to_le_bytes())
                .collect();
            self.frame = Some(Image::new(output, pixels));
        }
        if let Some(frame) = &self.frame {
            let t = self.progress.clamp(0., 1.);
            let progress = t * t * (3. - 2. * t);
            let y = if reduced_motion {
                0
            } else {
                -(progress * f64::from(output.h)).round() as i32
            };
            let alpha = if reduced_motion {
                (255.0 * (1.0 - progress)).round() as u8
            } else {
                255
            };
            let bounds = Rectangle::new((0, y).into(), output);
            if reduced_motion {
                scene.overlay(bounds, frame, alpha);
            } else {
                scene.opaque_image(bounds, frame);
            }
        }
    }
}

struct View<'a> {
    account: Option<&'a Account>,
    multiple: bool,
    editor: Option<&'a Greeter>,
    prompt: &'a str,
    error: bool,
    enabled: bool,
    editing: bool,
    focus: Option<Target>,
    pointer: Point,
    pressed: bool,
    clock: Option<Clock>,
}

pub(crate) fn dim(scene: &mut impl Scene, output: Size) {
    scene.fill_translucent(Rectangle::from_size(output), 0x080b1b, 138);
}

fn draw(scene: &mut impl Scene, font: &Font, output: Size, view: &View<'_>) {
    use art::{paint, AMBER, WHITE};
    let layout = Layout::new(output, font, view.account);
    art::footer(scene, &layout, view.clock);
    if let Some(account) = view.account {
        if let Some(editor) = view.editor {
            selection::highlight(
                scene,
                font,
                &account.username,
                layout.name,
                layout.name_size,
                editor.name_selection,
            );
        }
        let hot = view.multiple
            && (layout.account.contains(view.pointer) || view.focus == Some(Target::Account));
        scene.label(
            font,
            layout.name,
            &account.username,
            if hot { AMBER } else { WHITE },
            layout.name_size,
        );
        if view.multiple {
            let end = layout.name.loc.x + layout.name.size.w;
            paint(
                scene,
                rect(end + 4, layout.name.loc.y + 9, 20, 20),
                |c, _| c.icon(10., 10., 17., "chevdown", if hot { AMBER } else { WHITE }),
            );
        }
    }

    paint(scene, layout.field, |c, a| {
        c.fill_alpha(a, 11., 0x191a20, 200);
        let (color, alpha) = if view.error {
            (0xff9a8b, 255)
        } else if view.editing && view.focus == Some(Target::Answer) {
            (AMBER, 192)
        } else {
            (WHITE, 90)
        };
        c.outline_alpha(a, 11., color, alpha);
    });
    let area = layout.answer;
    let input_bounds = rect(
        area.loc.x + 14,
        area.loc.y,
        (area.size.w - 18).max(1),
        area.size.h,
    );
    let input = view.editor.map(|e| e.input_layout(font, input_bounds));
    if let Some(field) = input.as_ref().filter(|f| !f.text.is_empty()) {
        if let Some(r) = field.highlight {
            scene.fill(
                rect(
                    r.x.round() as i32,
                    r.y.round() as i32,
                    r.w.round() as i32,
                    r.h.round() as i32,
                ),
                0x805a32,
            );
        }
        scene.label(font, input_bounds, &field.text, 0xf6f7ff, 16.);
    } else {
        let hint = rect(
            input_bounds.loc.x + 5,
            input_bounds.loc.y,
            (input_bounds.size.w - 5).max(1),
            input_bounds.size.h,
        );
        scene.label(font, hint, view.prompt, 0xd3d7e5, 14.);
    }
    if view.editing {
        if let Some(r) = input.and_then(|f| f.caret) {
            scene.fill(rect(r.x.round() as i32, area.loc.y + 13, 1, 18), AMBER);
        }
    }

    if let Some(editor) = view.editor.filter(|editor| editor.masked()) {
        let active = editor.showing();
        let hover = layout.reveal.contains(view.pointer);
        paint(scene, layout.reveal, |c, a| {
            if hover {
                c.fill_alpha(a, 10., WHITE, 25);
            }
            c.icon(
                17.,
                17.,
                18.,
                if active { "eye-off" } else { "eye" },
                if active { AMBER } else { 0xd7dbe8 },
            );
        });
        if hover && !view.error && editor.controls.menu.is_none() {
            let hint = if editor.revealed_until.is_some() {
                "Click to hide password"
            } else {
                "Click to show password  ·  Hold F2"
            };
            paint(scene, layout.message, |c, a| {
                c.text(a, hint, 13., WHITE, false, true)
            });
        }
    }
    let input_present = view.editor.is_some_and(|e| !e.answer.is_empty());
    paint(scene, layout.submit, |c, a| {
        let hover = view.focus == Some(Target::Submit) || layout.submit.contains(view.pointer);
        let active = view.enabled && (hover || input_present);
        let background = if view.pressed {
            0xe7a652
        } else if hover {
            0xffd69a
        } else {
            AMBER
        };
        if active {
            c.fill(a, 7., background);
        } else {
            c.fill_alpha(a, 7., WHITE, 28);
        }
        c.icon(
            15.,
            15.,
            18.,
            "arrow-right",
            if active { 0x1a1b1e } else { WHITE },
        );
    });
    if view.error {
        paint(scene, layout.message, |c, a| {
            c.text(
                a,
                "Sign-in failed. Check your password.",
                13.,
                0xffc2b9,
                false,
                true,
            );
        });
    }
    if let Some(editor) = view.editor {
        editor.draw_controls(scene, &layout, view.pointer);
    }
}

fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle {
    Rectangle::new((x, y).into(), (w, h).into())
}

fn text_width(font: &Font, label: &str, size: f32) -> i32 {
    senin_ui::emoji::symbols(label)
        .map(|s| s.advance(font, size, 1.0))
        .sum::<f32>()
        .ceil() as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn prompt() -> Greeter {
        let auth = Auth {
            commands: mpsc::channel().0,
            status: mpsc::channel().1,
        };
        let mut g = Greeter::with_auth(
            vec![Account {
                username: "test".into(),
                label: "Test".into(),
            }],
            auth,
            None,
        );
        g.status = Some(Status::Prompt {
            masked: true,
            text: "Password".into(),
        });
        for ch in "abcș".chars() {
            g.key(Key::Text(ch), Modifiers::default());
        }
        g
    }

    #[test]
    fn login_group_stays_centered_with_room_for_feedback() {
        let font =
            Font::from_bytes(fs::read(crate::shell::FONT).unwrap(), Default::default()).unwrap();
        for username in ["test", "long-account-name-for-testing"] {
            let account = Account {
                username: username.into(),
                label: "Full Name".into(),
            };
            for (w, h) in [(320, 320), (640, 480), (1365, 767), (1920, 1080)] {
                let layout = Layout::new((w, h).into(), &font, Some(&account));
                for bounds in [layout.name, layout.field, layout.message] {
                    assert!((w - 2 * bounds.loc.x - bounds.size.w).abs() <= 1);
                }
                assert!(
                    (h - layout.name.loc.y - layout.field.loc.y - layout.field.size.h).abs() <= 1
                );
                assert!(layout.account.loc.x >= layout.pad);
                assert!(layout.account.intersection(layout.field).is_none());
                assert!(layout.message.loc.y + layout.message.size.h <= layout.footer_y);
                for button in [layout.reveal, layout.submit] {
                    assert_eq!(layout.field.intersection(button), Some(button));
                    assert!(layout.answer.intersection(button).is_none());
                }
            }
        }
    }

    #[test]
    fn reveal_waits_for_first_presentation() {
        let mut reveal = Reveal::new();
        assert!(reveal.advance(Instant::now() + Duration::from_secs(3), false));
        assert_eq!(reveal.progress, 0.);
        reveal.presented();
        let start = reveal.start.unwrap();
        reveal.presented();
        assert!(reveal.advance(start + Reveal::DURATION / 2, false));
        assert_eq!(reveal.progress, 0.5);
        assert!(!reveal.advance(start + Reveal::DURATION, false));
        assert!(!reveal.advance(start + Duration::from_millis(120), true));
    }

    #[test]
    fn click_toggles_and_drag_cancels() {
        let mut g = prompt();
        let font =
            Font::from_bytes(fs::read(crate::shell::FONT).unwrap(), Default::default()).unwrap();
        for size in [(640, 480), (1600, 900), (1920, 1080)] {
            let size = size.into();
            let eye = Layout::new(size, &font, g.accounts.first()).reveal;
            let p = (eye.loc.x + 18, eye.loc.y + 19).into();
            let outside = (0, 0).into();
            g.button(&font, size, p, true);
            assert!(!g.showing());
            g.hover_changed(&font, size, p, outside);
            g.button(&font, size, p, false);
            assert!(!g.showing());
            for expected in ["abcș", "••••"] {
                g.button(&font, size, p, true);
                g.button(&font, size, p, false);
                g.hover_changed(&font, size, p, outside);
                assert_eq!(g.input_layout(&font, rect(0, 0, 320, 40)).text, expected);
            }
        }
        assert!(g.reveal(true));
        assert_eq!(g.input_layout(&font, rect(0, 0, 320, 40)).text, "abcș");
        assert!(g.reveal(false));
        assert!(!g.showing());
    }

    #[test]
    fn revealed_password_is_transient() {
        let font =
            Font::from_bytes(fs::read(crate::shell::FONT).unwrap(), Default::default()).unwrap();
        let mut g = prompt();
        let now = Instant::now();
        g.revealed_until = Some(now + Duration::from_secs(15));
        assert!(!g.expire_reveal(now));
        assert!(g.expire_reveal(now + Duration::from_secs(15)));
        assert_eq!(g.input_layout(&font, rect(0, 0, 320, 40)).text, "••••");
        for key in [NamedKey::Tab, NamedKey::Escape, NamedKey::Enter] {
            let mut g = prompt();
            g.revealed_until = Some(now + Duration::from_secs(15));
            g.key(Key::Named(key), Modifiers::default());
            assert!(!g.showing());
        }
        g.revealed_until = Some(now + Duration::from_secs(15));
        g.leave();
        assert!(!g.showing());
        g.open_menu(controls::Menu::Power);
        assert!(g.controls.menu.is_none());
    }
}
