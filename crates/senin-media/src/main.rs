mod decode;
mod view;

use std::{
    env, io,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};

use decode::{Decode, Frame, Source, FRAME_TIME};
use senin_display::{Configure, Event, Key, Modifiers, NamedKey, DISPLAY_ENV};
use senin_ui::{Area, Fonts, WindowControls, HEADER_HEIGHT, WINDOW_GUTTER};
use tiny_skia::Pixmap;

type Error = Box<dyn std::error::Error>;
const DECODER_POLL: Duration = Duration::from_millis(8);

enum Update {
    Display(io::Result<Event>),
    Opened(u64, Result<Source, String>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Open,
    Toggle,
    Seek,
    Cancel,
    Submit,
}

struct Playback {
    decode: Decode,
    origin: Duration,
    displayed: bool,
    due: Instant,
    playing: bool,
}

struct Media {
    home: PathBuf,
    fonts: Fonts,
    source: Option<Source>,
    playback: Option<Playback>,
    position: Duration,
    decoded: Option<Pixmap>,
    audio_output: bool,
    ended: bool,
    open_id: u64,
    loading: bool,
    error: Option<String>,
    dialog: Option<String>,
    pointer: (f32, f32),
    pressed: Option<Action>,
    scrub: Option<Duration>,
    config: Option<Configure>,
    frame: Option<Pixmap>,
    chrome: WindowControls,
    requests: Sender<(u64, PathBuf)>,
}

impl Media {
    fn new(home: PathBuf, updates: Sender<Update>) -> Result<Self, Error> {
        let (requests, receiver) = mpsc::channel::<(u64, PathBuf)>();
        thread::spawn(move || {
            while let Ok(mut request) = receiver.recv() {
                if let Some(newest) = receiver.try_iter().last() {
                    request = newest;
                }
                let (id, path) = request;
                if updates
                    .send(Update::Opened(id, Source::probe(&path)))
                    .is_err()
                {
                    break;
                }
            }
        });
        Ok(Self {
            home,
            fonts: Fonts::load()?,
            source: None,
            playback: None,
            position: Duration::ZERO,
            decoded: None,
            audio_output: decode::has_output(),
            ended: false,
            open_id: 0,
            loading: false,
            error: None,
            dialog: None,
            pointer: (-1.0, -1.0),
            pressed: None,
            scrub: None,
            config: None,
            frame: None,
            chrome: WindowControls::default(),
            requests,
        })
    }

    fn title(&self) -> String {
        self.source.as_ref().map_or_else(
            || "Senin Media".into(),
            |source| format!("{} — Senin Media", source.name()),
        )
    }

    fn open(&mut self, path: PathBuf) {
        self.open_id += 1;
        self.playback = None;
        self.error = None;
        self.loading = self.requests.send((self.open_id, path)).is_ok();
        if !self.loading {
            self.error = Some("Could not open media.".into());
        }
    }

    fn opened(&mut self, id: u64, result: Result<Source, String>) -> bool {
        if id != self.open_id {
            return false;
        }
        self.loading = false;
        match result {
            Ok(source) => {
                self.source = Some(source);
                self.decoded = None;
                self.start(Duration::ZERO, false);
            }
            Err(error) => self.error = Some(error),
        }
        true
    }

    fn start(&mut self, position: Duration, playing: bool) {
        let Some(source) = &self.source else { return };
        self.playback = None;
        let position = source.duration.map_or(position, |duration| {
            position.min(duration.saturating_sub(FRAME_TIME))
        });
        let playing = playing && !source.still;
        self.position = position;
        self.ended = false;
        self.error = None;
        let stage = self.layout().map(|layout| layout.viewport());
        let size = stage.map_or_else(
            || source.fit(874.0, 447.0),
            |area| source.fit(area.w, area.h),
        );
        match Decode::start(
            source,
            size,
            position,
            playing,
            playing && self.audio_output && source.audio,
        ) {
            Ok(decode) => {
                self.playback = Some(Playback {
                    decode,
                    origin: position,
                    displayed: false,
                    due: Instant::now(),
                    playing,
                });
            }
            Err(error) => self.error = Some(format!("Could not start FFmpeg. {error}")),
        }
    }

    fn playing(&self) -> bool {
        self.playback
            .as_ref()
            .is_some_and(|playback| playback.playing)
    }

    fn tick(&mut self, now: Instant) -> bool {
        let Some(playback) = &mut self.playback else {
            return false;
        };
        if now < playback.due {
            return false;
        }
        match playback.decode.frame() {
            Frame::Ready(index, frame) => {
                self.position = playback.origin + FRAME_TIME * index;
                self.decoded = Some(frame);
                if playback.playing {
                    playback.due = now + FRAME_TIME;
                    playback.displayed = true;
                } else {
                    self.playback = None;
                }
                true
            }
            Frame::Pending => false,
            Frame::Ended => {
                let empty = !playback.displayed;
                if empty && playback.decode.audio {
                    let origin = playback.origin;
                    self.audio_output = false;
                    self.start(origin, true);
                } else {
                    self.playback = None;
                    self.ended = !empty;
                    if empty {
                        self.error = Some("Could not decode this image or clip.".into());
                    } else if let Some(duration) = self.duration() {
                        self.position = duration;
                    }
                }
                true
            }
        }
    }

    fn duration(&self) -> Option<Duration> {
        self.source
            .as_ref()
            .filter(|source| !source.still)?
            .duration
    }

    fn video(&self) -> bool {
        !self.loading && self.source.as_ref().is_some_and(|source| !source.still)
    }

    fn toggle(&mut self) {
        if self.playing() {
            self.playback = None;
        } else if self.video() {
            self.start(
                if self.ended {
                    Duration::ZERO
                } else {
                    self.position
                },
                true,
            );
        }
    }

    fn seek_position(&self) -> Option<Duration> {
        let area = self.layout()?.timeline;
        let fraction = ((self.pointer.0 - area.x) / area.w).clamp(0.0, 1.0);
        Some(self.duration()?.mul_f32(fraction))
    }

    fn action(&mut self, action: Action) {
        match action {
            Action::Open => {
                if self.playing() {
                    self.toggle();
                }
                self.error = None;
                self.dialog = Some(String::new());
            }
            Action::Toggle => self.toggle(),
            Action::Cancel => self.dialog = None,
            Action::Submit => {
                if let Some(value) = self
                    .dialog
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let path = Path::new(value);
                    let path = if path.is_absolute() {
                        path.to_path_buf()
                    } else {
                        self.home.join(path)
                    };
                    self.dialog = None;
                    self.open(path);
                }
            }
            Action::Seek => {
                self.scrub = None;
                if self.pointer != (-1.0, -1.0) {
                    if let Some(position) = self.seek_position() {
                        self.start(position, self.playing());
                    }
                }
            }
        }
    }

    fn key(&mut self, key: Key, mods: Modifiers) {
        if let Some(path) = &mut self.dialog {
            match key {
                Key::Named(NamedKey::Escape) => self.action(Action::Cancel),
                Key::Named(NamedKey::Enter) => self.action(Action::Submit),
                Key::Named(NamedKey::Backspace) => {
                    path.pop();
                }
                Key::Text('a' | 'A') if mods.ctrl => path.clear(),
                Key::Text(ch) if !mods.ctrl && !mods.alt && !mods.logo && path.len() < 4096 => {
                    path.push(ch)
                }
                _ => {}
            }
            return;
        }
        match key {
            Key::Text('o' | 'O') if mods.ctrl => self.action(Action::Open),
            Key::Text(' ') if !mods.ctrl && !mods.alt && !mods.logo => self.toggle(),
            Key::Named(NamedKey::Left | NamedKey::Right)
                if self.duration().is_some() && self.video() =>
            {
                let step = Duration::from_secs(5);
                let position = if key == Key::Named(NamedKey::Left) {
                    self.position.saturating_sub(step)
                } else {
                    self.position.saturating_add(step)
                };
                self.start(position, self.playing());
            }
            _ => {}
        }
    }

    fn event(&mut self, event: Event) -> bool {
        match event {
            Event::Configure(config) => self.config = Some(config),
            Event::Focus(false) => {
                self.pressed = None;
                self.scrub = None;
            }
            Event::Focus(true) => {}
            Event::Motion { x, y } => {
                let previous = self.hit();
                self.pointer = (x as f32, y as f32);
                if self.scrub.is_some() {
                    self.scrub = self.seek_position();
                } else {
                    return self.hit() != previous;
                }
            }
            Event::Button { x, y, pressed } => {
                self.pointer = (x as f32, y as f32);
                let hit = self.hit();
                if pressed {
                    self.pressed = hit;
                    if hit == Some(Action::Seek) {
                        self.scrub = self.seek_position();
                    }
                } else if let Some(action) = self.pressed.take() {
                    if action == Action::Seek || hit == Some(action) {
                        self.action(action);
                    }
                }
            }
            Event::Key { key, modifiers } => self.key(key, modifiers),
            _ => return false,
        }
        true
    }
}

fn display_updates(mut stream: UnixStream, sender: Sender<Update>) {
    thread::spawn(move || loop {
        let event = Event::read_from(&mut stream);
        let ended = event.is_err();
        if sender.send(Update::Display(event)).is_err() || ended {
            break;
        }
    });
}

fn run(stream: &mut UnixStream, media: &mut Media, receiver: Receiver<Update>) -> io::Result<()> {
    let mut title = media.title();
    senin_display::title(stream, &title)?;
    loop {
        let wait = if let Some(playback) = &media.playback {
            let until = playback.due.saturating_duration_since(Instant::now());
            receiver.recv_timeout(if until.is_zero() { DECODER_POLL } else { until })
        } else {
            receiver.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        let first = match wait {
            Ok(update) => Some(update),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        };
        let mut redraw = false;
        for update in first.into_iter().chain(receiver.try_iter().take(63)) {
            redraw |= match update {
                Update::Display(Ok(Event::Close)) => return Ok(()),
                Update::Display(event) => {
                    let event = event?;
                    let width = media.config.map_or(900.0, |config| config.width as f32);
                    let title = Area::new(0.0, 0.0, width - WINDOW_GUTTER - 115.0, HEADER_HEIGHT);
                    match media.chrome.input(stream, &event, title, width)? {
                        Some(repaint) => repaint,
                        None => media.event(event),
                    }
                }
                Update::Opened(id, result) => media.opened(id, result),
            };
        }
        let has_image = media.decoded.is_some();
        let frame_changed = media.tick(Instant::now());
        if redraw || frame_changed {
            let next_title = media.title();
            if title != next_title {
                senin_display::title(stream, &next_title)?;
                title = next_title;
            }
            media.present(stream, redraw || !has_image)?;
        }
    }
}

fn main() -> Result<(), Error> {
    let address = env::var_os(DISPLAY_ENV).ok_or("start Senin Media in a Senin desktop session")?;
    let mut stream = UnixStream::connect(address)?;
    senin_display::hello_decorated(&mut stream)?;
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or(env::current_dir()?);
    let (updates, receiver) = mpsc::channel();
    let mut media = Media::new(home, updates.clone())?;
    if let Some(path) = env::args_os().nth(1) {
        media.open(PathBuf::from(path));
    }
    display_updates(stream.try_clone()?, updates);
    match run(&mut stream, &mut media, receiver) {
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::UnexpectedEof
                    | io::ErrorKind::BrokenPipe
                    | io::ErrorKind::ConnectionReset
            ) =>
        {
            Ok(())
        }
        result => Ok(result?),
    }
}
