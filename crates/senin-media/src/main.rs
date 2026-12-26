mod decode;
mod mpris;
mod photo;
mod view;

use senin_gio::mpris::Transport;

use std::{
    env, io,
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};

use decode::{Decode, Frame, Source, FRAME_TIME};
use senin_display::{Configure, Event, Key, Modifiers, NamedKey, DISPLAY_ENV};
use senin_ui::{Area, FilePicker, Fonts, Pick, WindowControls, HEADER_HEIGHT};
use tiny_skia::Pixmap;

type Error = Box<dyn std::error::Error>;
const DECODER_POLL: Duration = Duration::from_millis(8);

enum Update {
    Transport(Transport),
    Display(io::Result<Event>),
    Gallery(u64, Vec<PathBuf>),
    Thumb(u64, usize, Pixmap),
    Opened(u64, Result<Source, String>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Rotate,
    Zoom(i32),
    Fit,
    Pan,
    Expand,
    Previous,
    Next,
    At(usize),
    Open,
    Toggle,
    Seek,
}

struct Playback {
    decode: Decode,
    origin: Duration,
    started: Instant,
    displayed: bool,
    due: Instant,
    playing: bool,
}

struct Media {
    settings: senin_display::Settings,
    gallery: Vec<PathBuf>,
    thumbs: Vec<Option<Pixmap>>,
    index: usize,
    photo: photo::View,
    drag: Option<(f32, f32)>,
    expand: bool,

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
    resume_on_open: bool,
    error: Option<String>,
    picker: Option<FilePicker>,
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
            let mut pending = None;
            while let Some(mut request) = pending.take().or_else(|| receiver.recv().ok()) {
                if let Some(newest) = receiver.try_iter().last() {
                    request = newest;
                }
                let (id, path) = request;
                let probe = Source::probe(&path);
                let item = probe
                    .as_ref()
                    .ok()
                    .map(|s| (s.path.clone(), s.still, s.video));
                if updates.send(Update::Opened(id, probe)).is_err() {
                    break;
                }
                let Some((path, still, video)) = item else {
                    continue;
                };
                let Some(dir) = path.parent() else { continue };
                let kind = if still {
                    senin_files::MediaKind::Image
                } else if video {
                    senin_files::MediaKind::Video
                } else {
                    senin_files::MediaKind::Audio
                };
                let mut items: Vec<_> = dir
                    .read_dir()
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter(|f| f.file_type().is_ok_and(|t| t.is_file()))
                    .map(|f| f.path())
                    .filter(|p| p == &path || senin_files::media_kind(p) == Some(kind))
                    .collect();
                if !still {
                    items.sort();
                    if updates.send(Update::Gallery(id, items)).is_err() {
                        break;
                    }
                    continue;
                }
                let mut photos = items;
                photos.sort_by_cached_key(|p| {
                    std::cmp::Reverse(p.metadata().ok().and_then(|m| m.modified().ok()))
                });

                let Some(index) = photos.iter().position(|p| *p == path) else {
                    continue;
                };
                let first = index.saturating_sub(2).min(photos.len().saturating_sub(5));
                let visible: Vec<_> = photos
                    .iter()
                    .enumerate()
                    .skip(first)
                    .take(5)
                    .map(|(i, p)| (i, p.clone()))
                    .collect();
                if updates.send(Update::Gallery(id, photos)).is_err() {
                    break;
                }
                for (i, p) in visible {
                    // A new photo takes priority over the old strip's remaining thumbnails.
                    pending = receiver.try_iter().last();
                    if pending.is_some() {
                        break;
                    }
                    if let Some(pic) = senin_ui::thumbnail(&p, 112, 70) {
                        if updates.send(Update::Thumb(id, i, pic)).is_err() {
                            return;
                        }
                    }
                }
            }
        });
        Ok(Self {
            settings: Default::default(),
            gallery: vec![],
            thumbs: vec![],
            index: 0,
            photo: Default::default(),
            drag: None,
            expand: false,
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
            resume_on_open: false,
            error: None,
            picker: None,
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
        self.resume_on_open = false;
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
                self.photo = Default::default();
                self.drag = None;
                self.gallery.clear();
                self.thumbs.clear();
                self.index = 0;
                senin_ui::remember(&source.path);
                self.source = Some(source);
                self.decoded = None;
                self.start(Duration::ZERO, self.resume_on_open);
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
        let playing = playing && !source.still && (source.video || source.audio);
        self.position = position;
        self.ended = false;
        self.error = None;
        if !source.video && !playing {
            return;
        }
        if !source.video && !self.audio_output {
            self.error = Some("Audio output is not available.".into());
            return;
        }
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
                    started: Instant::now(),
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
        let audio_only = self
            .source
            .as_ref()
            .is_some_and(|source| !source.video && source.audio);
        if audio_only {
            let duration = self.duration();
            let Some(playback) = &mut self.playback else {
                return false;
            };
            if now < playback.due {
                return false;
            }
            match playback.decode.frame() {
                Frame::Pending => {
                    let elapsed = now.saturating_duration_since(playback.started);
                    self.position = duration.map_or(playback.origin + elapsed, |duration| {
                        (playback.origin + elapsed).min(duration)
                    });
                    playback.due = now + Duration::from_millis(100);
                    return true;
                }
                Frame::Ended => {
                    self.playback = None;
                    self.ended = true;
                    if let Some(duration) = duration {
                        self.position = duration;
                    }
                    return true;
                }
                Frame::Failed => {
                    self.playback = None;
                    self.error = Some("Could not play this audio file.".into());
                    return true;
                }
                Frame::Ready(..) => unreachable!("audio-only playback has no video frames"),
            }
        }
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
            Frame::Failed => {
                self.playback = None;
                self.error = Some("Could not play this audio file.".into());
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

    fn playable(&self) -> bool {
        !self.loading
            && self
                .source
                .as_ref()
                .is_some_and(|source| !source.still && (source.video || source.audio))
    }

    fn transport(&mut self, command: Transport) {
        if !self.playable() {
            return;
        }
        match command {
            Transport::Toggle => self.toggle(),
            Transport::Play if !self.playing() => self.toggle(),
            Transport::Pause if self.playing() => self.toggle(),
            Transport::Stop => {
                self.start(Duration::ZERO, false);
                self.ended = true;
            }
            Transport::Next | Transport::Previous if self.gallery.len() > 1 => {
                let playing = self.playing();
                self.action(if command == Transport::Next {
                    Action::Next
                } else {
                    Action::Previous
                });
                self.resume_on_open = playing;
            }
            _ => {}
        }
    }

    fn toggle(&mut self) {
        if self.playing() {
            self.playback = None;
        } else if self.playable() {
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

    fn photo_area(&self) -> Option<(Area, (u32, u32))> {
        let source = self.source.as_ref().filter(|s| s.still && !self.loading)?;
        Some((self.layout()?.viewport(), source.original))
    }

    fn action(&mut self, action: Action) {
        match action {
            Action::Rotate => {
                self.photo.rotate();
                if let Some((stage, size)) = self.photo_area() {
                    self.photo.clamp(stage, size);
                }
            }
            Action::Zoom(steps) => {
                if let Some((stage, size)) = self.photo_area() {
                    self.photo.zoom(stage, size, photo::center(stage), steps);
                }
            }
            Action::Fit => self.photo.fit(),
            Action::Pan => {}
            Action::Expand => self.expand = true,
            Action::Next | Action::Previous | Action::At(_) => {
                let n = self.gallery.len();
                if n == 0 {
                    return;
                }
                let i = match action {
                    Action::Next => (self.index + 1) % n,
                    Action::Previous => (self.index + n - 1) % n,
                    Action::At(i) => i,
                    _ => unreachable!(),
                };
                if let Some(p) = self.gallery.get(i) {
                    self.open(p.clone());
                }
            }
            Action::Open => {
                if self.picker.is_none() {
                    let directory = self
                        .source
                        .as_ref()
                        .and_then(|s| s.path.parent())
                        .unwrap_or(&self.home);
                    match FilePicker::launch(Pick::Media, directory) {
                        Ok(picker) => self.picker = Some(picker),
                        Err(error) => self.error = Some(format!("Could not open Files. {error}")),
                    }
                }
            }
            Action::Toggle => self.toggle(),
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
        if self.photo_area().is_some() && !mods.alt && !mods.logo {
            match key {
                Key::Text('+' | '=') => return self.action(Action::Zoom(1)),
                Key::Text('-' | '_') => return self.action(Action::Zoom(-1)),
                Key::Text('0') => return self.action(Action::Fit),
                Key::Text('1') => return self.action(Action::Zoom(0)),
                _ => {}
            }
        }
        match key {
            Key::Named(NamedKey::Left) if !self.playable() => self.action(Action::Previous),
            Key::Named(NamedKey::Right) if !self.playable() => self.action(Action::Next),
            Key::Text('o' | 'O') if mods.ctrl => self.action(Action::Open),
            Key::Text(' ') if !mods.ctrl && !mods.alt && !mods.logo => self.toggle(),
            Key::Named(NamedKey::Left | NamedKey::Right)
                if self.duration().is_some() && self.playable() =>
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
            Event::Settings(s) => self.settings = s,
            Event::Configure(config) => {
                self.config = Some(config);
                if let Some((stage, size)) = self.photo_area() {
                    self.photo.clamp(stage, size);
                }
            }
            Event::Focus(false) => {
                self.pressed = None;
                self.drag = None;
                self.scrub = None;
            }
            Event::Focus(true) => {}
            Event::Scroll { lines } => {
                let Some((stage, size)) = self.photo_area() else {
                    return false;
                };
                if !stage.contains(self.pointer) || lines == 0 {
                    return false;
                }
                self.photo.zoom(stage, size, self.pointer, lines);
            }
            Event::Motion { x, y } => {
                let previous = self.hit();
                self.pointer = (x as f32, y as f32);
                if let Some((x, y)) = self.drag {
                    if let Some((stage, size)) = self.photo_area() {
                        self.photo
                            .pan(stage, size, (self.pointer.0 - x, self.pointer.1 - y));
                        self.drag = Some(self.pointer);
                    }
                } else if self.scrub.is_some() {
                    self.scrub = self.seek_position();
                } else {
                    return self.hit() != previous;
                }
            }
            Event::Button { x, y, pressed, .. } => {
                self.pointer = (x as f32, y as f32);
                let hit = self.hit();
                if pressed {
                    self.pressed = hit;
                    if hit == Some(Action::Pan) {
                        self.drag = Some(self.pointer);
                    }
                    if hit == Some(Action::Seek) {
                        self.scrub = self.seek_position();
                    }
                } else if let Some(action) = self.pressed.take() {
                    self.drag = None;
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

fn run(
    stream: &mut UnixStream,
    media: &mut Media,
    receiver: Receiver<Update>,
    mut publisher: mpris::Publisher,
) -> io::Result<()> {
    let mut title = media.title();
    senin_display::title(stream, &title)?;
    loop {
        let wait = if let Some(playback) = &media.playback {
            let until = playback.due.saturating_duration_since(Instant::now());
            let timeout = if until.is_zero() { DECODER_POLL } else { until };
            receiver.recv_timeout(if media.picker.is_some() {
                timeout.min(FilePicker::POLL)
            } else {
                timeout
            })
        } else if media.picker.is_some() {
            receiver.recv_timeout(FilePicker::POLL)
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
                Update::Transport(command) => {
                    media.transport(command);
                    true
                }
                Update::Display(Ok(Event::Close)) => return Ok(()),
                Update::Display(event) => {
                    let event = event?;
                    let width = media.config.map_or(900.0, |config| config.width as f32);
                    let title = Area::new(0.0, 0.0, media.toolbar_left(width) - 1., HEADER_HEIGHT);
                    match media.chrome.input(stream, &event, title, width)? {
                        Some(repaint) => repaint,
                        None => media.event(event),
                    }
                }
                Update::Gallery(id, photos) if id == media.open_id => {
                    media.index = photos
                        .iter()
                        .position(|p| media.source.as_ref().is_some_and(|s| s.path == *p))
                        .unwrap_or_default();
                    if !media.playable() {
                        media.thumbs = vec![None; photos.len()];
                    }
                    media.gallery = photos;
                    true
                }
                Update::Thumb(id, i, image) if id == media.open_id && i < media.thumbs.len() => {
                    media.thumbs[i] = Some(image);
                    true
                }
                Update::Gallery(..) | Update::Thumb(..) => false,
                Update::Opened(id, result) => media.opened(id, result),
            };
        }
        if let Some(result) = media.picker.as_mut().and_then(FilePicker::poll) {
            media.picker = None;
            match result {
                Ok(Some(selection)) => media.open(selection.path),
                Ok(None) => (),
                Err(error) => media.error = Some(error.to_string()),
            }
            redraw = true;
        }
        if std::mem::take(&mut media.expand) {
            senin_display::window_action(stream, senin_display::WindowAction::Maximize)?;
        }
        let has_image = media.decoded.is_some();
        let frame_changed = media.tick(Instant::now());
        if redraw || frame_changed {
            if redraw || !media.playing() {
                publisher.update(media);
            }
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
    senin_display::hello_appearance(&mut stream)?;
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or(env::current_dir()?);
    let (updates, receiver) = mpsc::channel();
    let mut media = Media::new(home, updates.clone())?;
    if let Some(path) = env::args_os().nth(1) {
        media.open(PathBuf::from(path));
    }
    let publisher = mpris::Publisher::new(updates.clone());
    display_updates(stream.try_clone()?, updates);
    match run(&mut stream, &mut media, receiver, publisher) {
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
