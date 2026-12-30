mod package;
mod view;

use package::Package;
use senin_display::{Configure, Event, Key, NamedKey, Settings};
use senin_ui::{Area, Fonts, TextInput, WindowControls, HEADER_HEIGHT};
use std::{
    io,
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{
        mpsc::{self, Sender},
        Arc,
    },
    thread,
};
use zeroize::Zeroizing;

type Password = Zeroizing<String>;

enum Message {
    Input(Event),
    Inspected(Arc<Package>),
    Plan(io::Result<String>),
    Authenticate(Sender<Password>),
    Progress(String, f32),
    Finished(io::Result<()>),
}

enum State {
    Reading,
    Checking,
    Ready,
    Installing,
    Password(Sender<Password>),
    Failed,
    Done,
}

#[derive(Clone, Copy, PartialEq)]
enum Button {
    Cancel,
    Primary,
}

struct Installer {
    worker: Option<thread::JoinHandle<()>>,
    file: String,
    package: Option<Arc<Package>>,
    state: State,
    plan: String,
    error: Option<String>,
    progress: Option<(String, f32)>,
    field: TextInput,
    secret: Password,
    config: Option<Configure>,
    settings: Settings,
    chrome: WindowControls,
    buttons: Vec<(Button, Area)>,
    pressed: Option<Button>,
    hover: Option<Button>,
    scroll: i32,
    limit: i32,
}

impl Installer {
    fn new(file: String) -> Self {
        Self {
            worker: None,
            file,
            package: None,
            state: State::Reading,
            plan: String::new(),
            error: None,
            progress: None,
            field: TextInput::password(512),
            secret: Password::new(String::with_capacity(512)),
            config: None,
            settings: Settings::default(),
            chrome: WindowControls::default(),
            buttons: Vec::new(),
            pressed: None,
            hover: None,
            scroll: 0,
            limit: 0,
        }
    }

    fn update(&mut self, message: Message) {
        let retry = matches!(message, Message::Finished(_));
        self.pressed = None;
        match message {
            Message::Inspected(package) => {
                self.package = Some(package);
                self.state = State::Checking;
            }
            Message::Plan(Ok(plan)) => {
                self.plan = plan;
                self.state = State::Ready;
            }
            Message::Authenticate(reply) => {
                self.state = State::Password(reply);
                self.field.reset();
            }
            Message::Progress(text, n) => self.progress = Some((text, n)),
            Message::Finished(Ok(())) => {
                self.state = State::Done;
                self.scroll = 0;
            }
            Message::Plan(Err(e)) | Message::Finished(Err(e)) => {
                self.error = Some(e.to_string());
                self.scroll = 0;
                self.secret = Password::default();
                self.state = if retry { State::Ready } else { State::Failed };
            }
            Message::Input(_) => unreachable!(),
        }
    }

    fn click(&mut self, button: Button, tx: &Sender<Message>) -> bool {
        if button == Button::Cancel {
            if matches!(self.state, State::Password(_)) {
                self.secret = Password::default();
                self.state = State::Installing;
                return false;
            }
            return !matches!(self.state, State::Installing);
        }
        match &self.state {
            State::Ready => {
                let package = self.package.clone().unwrap();
                self.state = State::Installing;
                self.progress = None;
                self.error = None;
                let tx = tx.clone();
                self.worker = Some(thread::spawn(move || {
                    let result = package.install(&tx);
                    let _ = tx.send(Message::Finished(result));
                }));
            }
            State::Password(reply) if !self.secret.is_empty() => {
                let _ = reply.send(std::mem::take(&mut self.secret));
                self.state = State::Installing;
            }
            _ => {}
        }
        false
    }

    fn input(
        &mut self,
        stream: &mut UnixStream,
        event: Event,
        tx: &Sender<Message>,
    ) -> io::Result<bool> {
        if let Some(cfg) = self.config {
            let w = cfg.width as f32;
            if self
                .chrome
                .input(stream, &event, Area::new(0., 0., w, HEADER_HEIGHT), w)?
                .is_some()
            {
                self.pressed = None;
                return Ok(false);
            }
        }
        match event {
            Event::Configure(cfg) => self.config = Some(cfg),
            Event::Settings(s) => self.settings = s,
            Event::Focus(false) => {
                self.pressed = None;
                self.hover = None;
            }
            Event::Motion { x, y } | Event::Button { x, y, .. } => {
                self.hover = self
                    .buttons
                    .iter()
                    .find(|(_, a)| a.contains((x as f32, y as f32)))
                    .map(|(b, _)| *b);
                if let Event::Button { pressed, .. } = event {
                    if pressed {
                        self.pressed = self.hover;
                    } else if let Some(b) = self.pressed.take().filter(|b| Some(*b) == self.hover) {
                        return Ok(self.click(b, tx));
                    }
                }
            }
            Event::Key {
                key: Key::Named(NamedKey::Escape),
                ..
            } => return Ok(self.click(Button::Cancel, tx)),
            Event::Key { key, modifiers } if matches!(self.state, State::Password(_)) => {
                if key == Key::Named(NamedKey::Enter) {
                    self.click(Button::Primary, tx);
                } else {
                    self.field.edit(&mut self.secret, key, modifiers);
                }
            }
            Event::Scroll { lines } => {
                self.scroll = (self.scroll - lines.clamp(-30, 30) * 32).clamp(0, self.limit)
            }
            _ => {}
        }
        Ok(false)
    }
}

pub(super) fn run(path: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let mut stream = UnixStream::connect(
        std::env::var_os(senin_display::DISPLAY_ENV)
            .ok_or_else(|| io::Error::other("Open this package in Senin Files"))?,
    )?;
    senin_display::hello_appearance(&mut stream)?;
    senin_display::title(&mut stream, "Package Installer")?;
    let fonts = Fonts::load()?;
    let mut app = Installer::new(
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into(),
    );
    let (tx, rx) = mpsc::channel();
    let mut reader = stream.try_clone()?;
    let input = tx.clone();
    thread::spawn(move || {
        while let Ok(event) = Event::read_from(&mut reader) {
            if input.send(Message::Input(event)).is_err() {
                return;
            }
        }
        let _ = input.send(Message::Input(Event::Close));
    });
    let worker = tx.clone();
    app.worker = Some(thread::spawn(move || {
        let result = Package::inspect(&path).and_then(|package| {
            let package = Arc::new(package);
            let _ = worker.send(Message::Inspected(package.clone()));
            package.plan()
        });
        let _ = worker.send(Message::Plan(result));
    }));
    let result = (|| {
        while let Ok(msg) = rx.recv() {
            match msg {
                Message::Input(Event::Close) => break,
                Message::Input(e) => {
                    if app.input(&mut stream, e, &tx)? {
                        break;
                    }
                }
                msg => app.update(msg),
            }
            if let Some(cfg) = app.config {
                let frame = app.draw(cfg, &fonts)?;
                senin_display::present(&mut stream, cfg, frame.data())?;
            }
        }
        Ok(())
    })();
    // Closing a window cancels an outstanding prompt but must not interrupt
    // dpkg or discard the staged file while APT still has it open.
    drop(rx);
    let worker = app.worker.take();
    drop(app);
    if let Some(worker) = worker {
        let _ = worker.join();
    }
    result
}

#[test]
fn password_cancel_and_progress_never_offer_install() {
    let mut app = Installer::new("example.deb".into());
    let fonts = Fonts::load().unwrap();
    let cfg = Configure {
        serial: 1,
        width: 480,
        height: 380,
    };
    let (tx, _) = mpsc::channel();
    let (reply, password) = mpsc::channel();
    app.update(Message::Authenticate(reply));
    app.secret.push_str("example");
    app.draw(cfg, &fonts).unwrap();
    assert_eq!(app.buttons.len(), 2);
    assert!(!app.click(Button::Cancel, &tx));
    assert!(password.recv().is_err());
    assert!(app.secret.is_empty());
    app.update(Message::Progress("Unpacking".into(), 40.));
    app.draw(cfg, &fonts).unwrap();
    assert!(app.buttons.is_empty());
    app.update(Message::Finished(Ok(())));
    app.draw(cfg, &fonts).unwrap();
    assert!(app
        .buttons
        .iter()
        .all(|(button, _)| *button == Button::Cancel));
}
