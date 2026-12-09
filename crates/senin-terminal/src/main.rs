mod keyboard;
mod pty;
mod render;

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
    render::{Grid, Renderer},
};

type Error = Box<dyn std::error::Error>;
const HISTORY_LINES: usize = 2000;
const FRAME_INTERVAL: Duration = Duration::from_millis(16);

enum Message {
    Display(io::Result<Event>),
    Output(Vec<u8>),
    PtyClosed(io::Result<()>),
}

enum Update {
    Keep,
    Repaint,
    Close,
}

struct Terminal {
    config: Configure,
    pty: Pty,
    parser: vt100::Parser<Replies>,
    focused: bool,
    chrome: WindowControls,
    selection: Option<((u16, u16), (u16, u16))>,
    selecting: bool,
}

impl Terminal {
    fn selection(&self) -> Option<Range<(u16, u16)>> {
        let (start, end) = self.selection?;
        Some(start.min(end)..start.max(end))
    }

    fn update(&mut self, message: Message, stream: &mut UnixStream) -> Result<Update, Error> {
        if let Message::Display(Ok(event)) = &message {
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
            Message::Display(Ok(Event::Configure(config))) => {
                if (config.width, config.height) != (self.config.width, self.config.height) {
                    self.selection = None;
                    self.selecting = false;
                    let grid = Grid::from_config(config);
                    self.parser.set_size(grid.rows, grid.cols);
                    self.pty.resize(grid.pty_size())?;
                }
                self.config = config;
            }
            Message::Display(Ok(Event::Focus(focused))) => {
                self.focused = focused;
                self.selecting &= focused;
            }
            Message::Display(Ok(Event::Button { x, y, pressed })) => {
                self.selecting = pressed && y >= HEADER_HEIGHT as i32;
                if self.selecting {
                    let start = Grid::from_config(self.config).text_position(x, y);
                    self.selection = Some((start, start));
                }
            }
            Message::Display(Ok(Event::Motion { x, y })) if self.selecting && x >= 0 && y >= 0 => {
                if let Some((_, end)) = &mut self.selection {
                    *end = Grid::from_config(self.config).text_position(x, y);
                }
            }
            Message::Display(Ok(Event::Scroll { lines })) => {
                self.selection = None;
                self.selecting = false;
                let screen = self.parser.screen_mut();
                let offset = screen
                    .scrollback()
                    .saturating_add_signed(lines.saturating_mul(3) as isize);
                screen.set_scrollback(offset);
            }
            Message::Display(Ok(Event::Key { key, modifiers })) => {
                if modifiers.ctrl && modifiers.shift && !modifiers.alt && !modifiers.logo {
                    match key {
                        Key::Text('c' | 'C') => {
                            if let Some(range) = self.selection() {
                                let text = self.parser.screen().contents_between(
                                    range.start.0,
                                    range.start.1,
                                    range.end.0,
                                    range.end.1,
                                );
                                if !text.is_empty() {
                                    senin_display::copy_text(stream, &text)?;
                                }
                            }
                            return Ok(Update::Keep);
                        }
                        Key::Text('v' | 'V') => {
                            senin_display::paste_text(stream)?;
                            return Ok(Update::Keep);
                        }
                        _ => {}
                    }
                }
                let cleared_selection = self.selection.take().is_some();
                self.selecting = false;
                let screen = self.parser.screen_mut();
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
                self.pty.send(keyboard::encode(
                    key,
                    modifiers,
                    screen.application_cursor(),
                ));
                if screen.scrollback() == 0 && !cleared_selection {
                    return Ok(Update::Keep);
                }
                screen.set_scrollback(0);
            }
            Message::Display(Ok(Event::ClipboardText(text)))
                if self.focused && !text.is_empty() =>
            {
                let screen = self.parser.screen_mut();
                let bytes = keyboard::paste(&text, screen.bracketed_paste());
                self.pty.send(bytes);
                screen.set_scrollback(0);
                self.selection = None;
                self.selecting = false;
            }
            Message::Output(bytes) => {
                self.selection = None;
                self.selecting = false;
                self.parser.process(&bytes);
                for reply in self.parser.callbacks_mut().0.drain(..) {
                    self.pty.send(reply);
                }
            }
            Message::Display(Ok(Event::Close)) | Message::PtyClosed(Ok(())) => {
                return Ok(Update::Close)
            }
            Message::Display(Err(error)) if disconnected(&error) => return Ok(Update::Close),
            Message::Display(Err(error)) | Message::PtyClosed(Err(error)) => {
                return Err(error.into())
            }
            _ => return Ok(Update::Keep),
        }
        Ok(Update::Repaint)
    }
}

#[derive(Default)]
struct Replies(Vec<Vec<u8>>);

impl vt100::Callbacks for Replies {
    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        first: Option<u8>,
        second: Option<u8>,
        params: &[&[u16]],
        command: char,
    ) {
        if first.is_some() || second.is_some() || params.len() > 1 || self.0.len() >= 32 {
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
        self.0.push(reply);
    }
}

fn main() -> Result<(), Error> {
    let address =
        env::var_os(DISPLAY_ENV).ok_or("start Senin Terminal from a Senin desktop session")?;
    let mut stream = UnixStream::connect(address)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    senin_display::hello_clipboard(&mut stream)?;
    senin_display::title(&mut stream, "Senin Terminal")?;
    let config = match Event::read_from(&mut stream)? {
        Event::Configure(config) => config,
        Event::Close => return Ok(()),
        _ => return Err("expected the initial terminal window configuration".into()),
    };
    stream.set_read_timeout(None)?;
    let mut reader = stream.try_clone()?;
    let mut renderer = Renderer::new()?;
    let grid = Grid::from_config(config);
    let (events, receiver) = mpsc::sync_channel(64);
    let mut terminal = Terminal {
        config,
        pty: Pty::spawn(grid.pty_size(), events.clone())?,
        parser: vt100::Parser::new_with_callbacks(
            grid.rows,
            grid.cols,
            HISTORY_LINES,
            Replies::default(),
        ),
        focused: false,
        chrome: WindowControls::default(),
        selection: None,
        selecting: false,
    };
    thread::spawn(move || loop {
        let event = Event::read_from(&mut reader);
        let closed = event.is_err() || matches!(event, Ok(Event::Close));
        if events.send(Message::Display(event)).is_err() || closed {
            break;
        }
    });

    let mut dirty = true;
    let mut next_frame = Instant::now();
    loop {
        if dirty && Instant::now() >= next_frame {
            let frame = renderer.draw(
                terminal.config,
                terminal.parser.screen(),
                terminal.focused,
                &terminal.chrome,
                terminal.selection(),
            );
            if let Err(error) = senin_display::present(&mut stream, terminal.config, frame) {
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
