mod auth;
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
    shell::{login_logo, rounded, Clock},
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
                label: if full_name.is_empty() {
                    *username
                } else {
                    full_name
                }
                .to_owned(),
            })
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Account,
    Answer,
    Submit,
}

struct Layout {
    avatar: Rectangle,
    name: Rectangle,
    previous: Rectangle,
    next: Rectangle,
    field: Rectangle,
    answer: Rectangle,
    submit: Rectangle,
    message: Rectangle,
}

impl Layout {
    fn new(output: Size) -> Self {
        let center = output.w / 2;
        let diameter = (output.h * 15 / 100).clamp(64, 148);
        let y = (output.h / 2 - diameter - 14).max(0);
        let name_y = y + diameter + 18;
        let field_y = name_y + 52;
        let width = (output.w - 24).clamp(52, 272);
        let field_x = center - width / 2;
        let button_size = 34;
        let message_width = output.w.clamp(1, 440);
        Self {
            avatar: rect(center - diameter / 2, y, diameter, diameter),
            name: rect(center - message_width / 2, name_y, message_width, 36),
            previous: rect(center - diameter / 2 - 60, y + diameter / 2 - 19, 38, 38),
            next: rect(center + diameter / 2 + 22, y + diameter / 2 - 19, 38, 38),
            field: rect(field_x, field_y, width, 46),
            answer: rect(field_x, field_y, width - button_size - 10, 46),
            submit: rect(
                field_x + width - button_size - 6,
                field_y + 6,
                button_size,
                button_size,
            ),
            message: rect(center - message_width / 2, field_y + 57, message_width, 24),
        }
    }
}

pub(crate) struct Greeter {
    accounts: Vec<Account>,
    selected: usize,
    answer: Zeroizing<String>,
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
        let clock_changed = clock != self.clock;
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

    pub fn key(&mut self, key: Key, mods: Modifiers) {
        match key {
            Key::Named(NamedKey::Tab) => {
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
            Key::Named(NamedKey::Escape) => {
                self.answer = Zeroizing::new(String::with_capacity(1028))
            }
            Key::Named(NamedKey::Backspace) if self.focus == Target::Answer => {
                self.answer.pop();
            }
            Key::Text(ch)
                if self.focus == Target::Answer
                    && matches!(self.status, Some(Status::Prompt { .. }))
                    && !mods.ctrl
                    && !mods.logo
                    && !ch.is_control()
                    && self.answer.len() < 1024 =>
            {
                self.answer.push(ch);
                self.denied = false;
            }
            _ => {}
        }
    }

    pub fn button(&mut self, size: Size, point: Point, pressed: bool) {
        let layout = Layout::new(size);
        if pressed {
            self.pressed = if layout.submit.contains(point) {
                Some(Target::Submit)
            } else if layout.answer.contains(point) {
                Some(Target::Answer)
            } else if self.accounts.len() > 1
                && (layout.previous.contains(point) || layout.next.contains(point))
            {
                Some(Target::Account)
            } else {
                None
            };
            if let Some(target) = self.pressed {
                self.focus = target;
            }
        } else {
            match self.pressed.take() {
                Some(Target::Submit) if layout.submit.contains(point) => self.submit(),
                Some(Target::Account) if layout.previous.contains(point) => self.switch(-1),
                Some(Target::Account) if layout.next.contains(point) => self.switch(1),
                _ => {}
            }
        }
    }

    pub fn leave(&mut self) {
        self.pressed = None;
    }

    pub fn hover_changed(&self, size: Size, previous: Point, next: Point) -> bool {
        let layout = Layout::new(size);
        let changed = |bounds: Rectangle| bounds.contains(previous) != bounds.contains(next);
        (self.status.is_some() && changed(layout.submit))
            || (self.accounts.len() > 1 && (changed(layout.previous) || changed(layout.next)))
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
        self.answer = Zeroizing::new(String::with_capacity(1028));
        self.status = None;
    }

    fn submit(&mut self) {
        if matches!(self.status, Some(Status::Unavailable)) {
            self.select();
            return;
        }
        if matches!(self.status, Some(Status::Prompt { .. } | Status::Ready)) {
            let command = Command::Submit(std::mem::take(&mut self.answer));
            self.status = self
                .auth
                .commands
                .send(command)
                .err()
                .map(|_| Status::Unavailable);
            self.focus = Target::Answer;
        }
    }

    pub fn draw(&self, scene: &mut impl Scene, font: &Font, output: Size, pointer: Point) {
        let prompt = match &self.status {
            Some(Status::Prompt { text, .. })
                if text.trim().trim_end_matches(':') == "Password" =>
            {
                "Enter password"
            }
            Some(Status::Prompt { text, .. }) => text.trim().trim_end_matches(':'),
            Some(Status::Ready) => "Continue to desktop",
            Some(Status::Unavailable) => "Sign-in unavailable. Retry with Enter.",
            _ if self.accounts.is_empty() => "No local accounts available",
            _ => "Signing in…",
        };
        let input = match self.status {
            Some(Status::Prompt { masked: true, .. }) => {
                "•".repeat(self.answer.chars().count().min(24))
            }
            Some(Status::Prompt { masked: false, .. }) => self
                .answer
                .chars()
                .rev()
                .take(24)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect(),
            _ => String::new(),
        };
        draw(
            scene,
            font,
            output,
            &View {
                account: self.accounts.get(self.selected),
                multiple: self.accounts.len() > 1,
                input: &input,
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

pub(crate) struct Reveal {
    account: Option<Account>,
    frame: Option<Image>,
    start: Option<Instant>,
    progress: f64,
}

impl Reveal {
    const DURATION: Duration = Duration::from_millis(380);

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
            let mut canvas = Canvas::new(output);
            canvas.wallpaper(wallpaper);
            dim(&mut canvas, output);
            draw(
                &mut canvas,
                font,
                output,
                &View {
                    account: self.account.as_ref(),
                    multiple: false,
                    input: "",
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
            let pixels = canvas
                .pixels
                .into_iter()
                .flat_map(|pixel| (pixel | 0xff000000).to_le_bytes())
                .collect();
            self.frame = Some(Image::new(output, pixels));
        }
        self.start.get_or_insert_with(Instant::now);
        if let Some(frame) = &self.frame {
            let progress = 1.0 - (1.0 - self.progress.clamp(0.0, 1.0)).powi(3);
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
    input: &'a str,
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
    scene.fill_translucent(Rectangle::from_size(output), 0x070b1f, 78);
}

fn draw(scene: &mut impl Scene, font: &Font, output: Size, view: &View<'_>) {
    let layout = Layout::new(output);
    scene.overlay(rect(30, 30, 20, 20), login_logo(), 255);
    scene.label(font, rect(61, 26, 160, 28), "SeninOS", 0xf6f7ff, 17.0);
    if let Some(clock) = view.clock.filter(|_| output.w >= 320) {
        let label = clock.time_24h();
        let width = text_width(font, &label, 17.0) + 2;
        scene.label(
            font,
            rect(output.w - 30 - width, 26, width, 28),
            &label,
            0xf6f7ff,
            17.0,
        );
    }

    if let Some(account) = view.account {
        let initials: String = account
            .label
            .split_whitespace()
            .filter_map(|name| name.chars().next())
            .take(2)
            .flat_map(char::to_uppercase)
            .collect();
        let avatar = layout.avatar;
        let radius = avatar.size.w / 2;
        let shadow = rect(avatar.loc.x, avatar.loc.y + 5, avatar.size.w, avatar.size.h);
        rounded_fill(scene, shadow, radius, [4, 8, 24, 76]);
        rounded_fill(scene, avatar, radius, [162, 191, 248, 210]);
        rounded_fill(scene, inset(avatar, 1), radius - 1, [56, 83, 148, 240]);
        centered(
            scene,
            font,
            avatar,
            &initials,
            0xf6f7ff,
            avatar.size.w as f32 * 0.37,
        );
        let name_shadow = rect(
            layout.name.loc.x,
            layout.name.loc.y + 2,
            layout.name.size.w,
            36,
        );
        centered(scene, font, name_shadow, &account.label, 0x0b1021, 25.0);
        centered(scene, font, layout.name, &account.label, 0xf6f7ff, 25.0);
        if view.multiple {
            for (bounds, label) in [(layout.previous, "‹"), (layout.next, "›")] {
                let color = if bounds.contains(view.pointer) || view.focus == Some(Target::Account)
                {
                    [122, 153, 212, 176]
                } else {
                    [51, 71, 125, 179]
                };
                rounded_fill(scene, bounds, bounds.size.h / 2, color);
                centered(scene, font, bounds, label, 0xe7eeff, 21.0);
            }
        }
    }

    let border = if view.focus == Some(Target::Answer) && view.editing {
        [156, 190, 255, 255]
    } else {
        [149, 166, 218, 112]
    };
    rounded_fill(scene, layout.field, 23, border);
    rounded_fill(scene, inset(layout.field, 1), 22, [23, 35, 67, 239]);
    let area = layout.answer;
    let input_bounds = rect(
        area.loc.x + 17,
        area.loc.y,
        (area.size.w - 21).max(1),
        area.size.h,
    );
    if view.input.is_empty() {
        let hint = rect(
            input_bounds.loc.x + 5,
            input_bounds.loc.y,
            (input_bounds.size.w - 5).max(1),
            input_bounds.size.h,
        );
        scene.label(font, hint, view.prompt, 0xd3ddf8, 15.0);
    } else {
        scene.label(font, input_bounds, view.input, 0xf6f7ff, 16.0);
    }
    if view.focus == Some(Target::Answer) && view.editing {
        let width = text_width(font, view.input, 16.0).clamp(0, input_bounds.size.w - 1);
        scene.fill(
            rect(input_bounds.loc.x + width, area.loc.y + 15, 1, 17),
            0xb5d2ff,
        );
    }

    let action_color = if !view.enabled {
        [66, 83, 128, 255]
    } else if view.pressed {
        [116, 160, 244, 255]
    } else if view.focus == Some(Target::Submit) || layout.submit.contains(view.pointer) {
        [185, 210, 255, 255]
    } else {
        [154, 189, 255, 255]
    };
    rounded_fill(scene, layout.submit, layout.submit.size.h / 2, action_color);
    centered(
        scene,
        font,
        layout.submit,
        "→",
        if view.enabled { 0x10213e } else { 0xb2bde0 },
        22.0,
    );
    if view.error {
        centered(
            scene,
            font,
            layout.message,
            "Sign-in failed. Check your password.",
            0xffb7ac,
            14.0,
        );
    }
}

fn inset(bounds: Rectangle, pixels: i32) -> Rectangle {
    rect(
        bounds.loc.x + pixels,
        bounds.loc.y + pixels,
        bounds.size.w - pixels * 2,
        bounds.size.h - pixels * 2,
    )
}

fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle {
    Rectangle::new((x, y).into(), (w, h).into())
}

fn text_width(font: &Font, label: &str, size: f32) -> i32 {
    label
        .chars()
        .map(|ch| font.metrics(ch, size).advance_width)
        .sum::<f32>()
        .ceil() as i32
}

fn centered(
    scene: &mut impl Scene,
    font: &Font,
    bounds: Rectangle,
    text: &str,
    color: u32,
    size: f32,
) {
    let offset = ((bounds.size.w - text_width(font, text, size)) / 2).max(0);
    scene.label(
        font,
        rect(
            bounds.loc.x + offset,
            bounds.loc.y,
            bounds.size.w - offset,
            bounds.size.h,
        ),
        text,
        color,
        size,
    );
}

fn rounded_fill(scene: &mut impl Scene, bounds: Rectangle, radius: i32, rgba: [u8; 4]) {
    let mut pixels = vec![0; (bounds.size.w * bounds.size.h * 4) as usize];
    rounded(
        &mut pixels,
        bounds.size.w,
        Rectangle::from_size(bounds.size),
        radius,
        rgba,
    );
    scene.overlay(bounds, &Image::new(bounds.size, pixels), 255);
}
