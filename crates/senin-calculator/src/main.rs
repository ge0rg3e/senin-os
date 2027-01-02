mod model;
mod view;

use model::Calculator;
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use senin_display::{self as display, Event, Key, NamedKey as K, Setting, Settings};
use senin_ui::{Area, Fonts, WindowControls, HEADER_HEIGHT};
use std::{
    io,
    os::unix::net::UnixStream,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    Key(char),
    History,
    Copy,
    Back,
    Clear,
    Recall(usize),
}

#[derive(Default)]
struct App {
    calc: Calculator,
    chrome: WindowControls,
    settings: Settings,
    hits: Vec<(Area, Hit)>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    flash: Option<(Hit, Instant)>,
    copied: Option<Instant>,
    history: bool,
    opening: Option<Instant>,
    offset: usize,
    limit: usize,
}

impl App {
    fn activate(&mut self, hit: Hit, stream: &mut impl io::Write) -> io::Result<()> {
        match hit {
            Hit::Key(k) => self.calc.input(k),
            Hit::Copy => {
                display::copy_text(stream, &self.calc.value)?;
                self.copied = Some(Instant::now() + Duration::from_millis(1100));
            }
            Hit::History => {
                self.history = true;
                self.offset = 0;
                if self.settings.get(Setting::ReducedMotion) == 0 {
                    self.opening = Some(Instant::now())
                }
            }
            Hit::Clear => {
                self.calc.history.clear();
                self.offset = 0;
            }
            Hit::Back | Hit::Recall(_) => {
                if let Hit::Recall(i) = hit {
                    self.calc.recall(i)
                }
                self.history = false;
                self.opening = None;
            }
        }
        if self.history || hit == Hit::Back || matches!(hit, Hit::Recall(_)) {
            self.hover = None
        }
        Ok(())
    }

    fn input(&mut self, stream: &mut impl io::Write, event: Event, width: f32) -> io::Result<bool> {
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
        match event {
            Event::Settings(s) => self.settings = s,
            Event::Focus(false) => {
                self.pressed = None;
                self.hover = None
            }
            Event::Motion { x, y } | Event::Button { x, y, .. } => {
                let hit = self
                    .hits
                    .iter()
                    .find(|(a, _)| a.contains((x as f32, y as f32)))
                    .map(|(_, h)| *h);
                let changed = hit != self.hover;
                self.hover = hit;
                match event {
                    Event::Button { pressed: true, .. } => self.pressed = hit,
                    Event::Button { pressed: false, .. } => {
                        if let Some(target) = self.pressed.take().filter(|h| Some(*h) == hit) {
                            self.activate(target, stream)?
                        }
                    }
                    _ => return Ok(changed),
                }
            }
            Event::Scroll { lines } if self.history => self.scroll(-(lines as isize)),
            Event::Key { key, modifiers } if !modifiers.alt && !modifiers.logo => {
                if self.history {
                    match key {
                        Key::Named(K::Escape) => self.activate(Hit::Back, stream)?,
                        Key::Named(K::Up) => self.scroll(-1),
                        Key::Named(K::Down) => self.scroll(1),
                        _ => return Ok(false),
                    }
                } else if modifiers.ctrl {
                    if key != Key::Text('c') {
                        return Ok(false);
                    }
                    self.activate(Hit::Copy, stream)?
                } else {
                    let k = match key {
                        Key::Named(K::Enter) => '=',
                        Key::Named(K::Backspace) => '⌫',
                        Key::Named(K::Escape | K::Delete) => 'C',
                        Key::Text(
                            c @ ('0'..='9' | '.' | '+' | '%' | '=' | '±' | '÷' | '×' | '−'),
                        ) => c,
                        Key::Text(',') => '.',
                        Key::Text('-') => '−',
                        Key::Text('/') => '÷',
                        Key::Text('*') => '×',
                        _ => return Ok(false),
                    };
                    self.activate(Hit::Key(k), stream)?;
                    self.flash = Some((Hit::Key(k), Instant::now() + Duration::from_millis(100)));
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
    fn scroll(&mut self, delta: isize) {
        self.offset = self.offset.saturating_add_signed(delta).min(self.limit);
        self.hover = None;
        self.pressed = None;
    }
    fn deadline(&self) -> Option<Instant> {
        [
            self.flash.map(|(_, end)| end),
            self.copied,
            self.opening
                .map(|_| Instant::now() + Duration::from_millis(16)),
        ]
        .into_iter()
        .flatten()
        .min()
    }
    fn tick(&mut self, now: Instant) {
        self.flash = self.flash.filter(|(_, end)| *end > now);
        self.copied = self.copied.filter(|end| *end > now);
        self.opening = self
            .opening
            .filter(|start| now.duration_since(*start) < Duration::from_millis(180));
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut stream = UnixStream::connect(
        std::env::var_os(display::DISPLAY_ENV).ok_or("Start Calculator from SeninOS")?,
    )?;
    let fonts = Fonts::load()?;
    let mut app = App::default();
    display::hello_appearance(&mut stream)?;
    display::title(&mut stream, "Calculator")?;
    let mut config = None;
    loop {
        let timer = if let Some(deadline) = app.deadline() {
            let timeout = Timespec::try_from(deadline.saturating_duration_since(Instant::now()))?;
            match poll(&mut [PollFd::new(&stream, PollFlags::IN)], Some(&timeout)) {
                Ok(n) => n == 0,
                Err(rustix::io::Errno::INTR) => continue,
                Err(e) => return Err(e.into()),
            }
        } else {
            false
        };
        if !timer {
            match Event::read_from(&mut stream)? {
                Event::Close => break,
                Event::Configure(cfg) => {
                    config = Some(cfg);
                    app.hover = None;
                    app.pressed = None;
                }
                event => {
                    if !app.input(&mut stream, event, config.map_or(0., |c| c.width as f32))? {
                        continue;
                    }
                }
            }
        }
        app.tick(Instant::now());
        if let Some(cfg) = config {
            let pixels = view::draw(&mut app, cfg, &fonts)?;
            display::present(&mut stream, cfg, pixels.data())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use display::Configure;
    #[test]
    fn native_controls_clipboard_and_history() {
        let mut app = App::default();
        let fonts = Fonts::load().unwrap();
        let mut cfg = Configure {
            width: 360,
            height: 526,
            serial: 1,
        };
        let mut stream = Vec::new();
        let frame = |app: &mut App, cfg, name: &str| {
            let image = view::draw(app, cfg, &fonts).unwrap();
            if let Some(dir) = std::env::var_os("SENIN_CALCULATOR_TEST_FRAMES") {
                image
                    .save_png(std::path::PathBuf::from(dir).join(format!("{name}.png")))
                    .unwrap();
            }
        };
        let click = |app: &mut App, stream: &mut Vec<u8>, x, y| {
            for pressed in [true, false] {
                app.input(
                    stream,
                    Event::Button {
                        x,
                        y,
                        pressed,
                        modifiers: Default::default(),
                    },
                    360.,
                )
                .unwrap();
            }
        };
        frame(&mut app, cfg, "initial");
        assert_eq!(app.hits.len(), 22);
        click(&mut app, &mut stream, 54, 410);
        assert_eq!(app.calc.value, "1");
        for ch in "28*24=".chars() {
            app.input(
                &mut stream,
                Event::Key {
                    key: Key::Text(ch),
                    modifiers: Default::default(),
                },
                360.,
            )
            .unwrap();
        }
        app.tick(Instant::now() + Duration::from_secs(1));
        app.hover = None;
        assert_eq!(app.calc.value, "3072");
        frame(&mut app, cfg, "result");
        click(&mut app, &mut stream, 68, 78);
        assert_eq!(stream, b"\x05\x04\0\0\x003072");
        click(&mut app, &mut stream, 33, 78);
        app.tick(Instant::now() + Duration::from_secs(2));
        frame(&mut app, cfg, "history");
        assert!(app.history);
        click(&mut app, &mut stream, 150, 115);
        assert!(!app.history);
        assert_eq!(app.calc.value, "3072");
        cfg.height = 285;
        app.settings.set(Setting::LightTheme, 1);
        frame(&mut app, cfg, "compact");
        for (area, _) in &app.hits {
            assert!(area.y >= HEADER_HEIGHT && area.y + area.h <= 285.)
        }
    }
}
