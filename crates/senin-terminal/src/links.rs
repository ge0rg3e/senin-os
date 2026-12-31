use std::{
    collections::VecDeque,
    env,
    ops::Range,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
};

use vt100::Screen;

pub type Cell = (u16, u16);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub cells: Range<Cell>,
    pub target: Target,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Web(String),
    File(PathBuf),
}

impl Target {
    fn parse(text: &str) -> Option<Self> {
        if text.len() > 4096 || text.chars().any(char::is_control) {
            return None;
        }
        if let Some((scheme, rest)) = text.split_once("://") {
            if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http") {
                let host = rest.split(['/', '?', '#']).next()?;
                if host.is_empty() || text.chars().any(char::is_whitespace) {
                    return None;
                }
                return Some(Self::Web(text.into()));
            }
            if scheme.eq_ignore_ascii_case("file") {
                let (host, path) = rest.split_once('/')?;
                if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
                    return None;
                }
                let path = path.split(['?', '#']).next()?;
                let mut bytes = path.bytes();
                let mut decoded = vec![b'/'];
                while let Some(byte) = bytes.next() {
                    let byte = if byte == b'%' {
                        let high = (bytes.next()? as char).to_digit(16)?;
                        let low = (bytes.next()? as char).to_digit(16)?;
                        (high * 16 + low) as u8
                    } else {
                        byte
                    };
                    decoded.push(byte);
                }
                let path = String::from_utf8(decoded).ok()?;
                return (!path.chars().any(char::is_control)).then(|| Self::File(path.into()));
            }
            return None;
        }
        if let Some(rest) = text.strip_prefix("~/") {
            return Some(Self::File(env::home_dir()?.join(rest)));
        }
        text.starts_with('/').then(|| Self::File(text.into()))
    }

    pub fn label(&self) -> &str {
        match self {
            Self::Web(url) => url,
            Self::File(path) => path.to_str().unwrap_or("Local file"),
        }
    }

    pub fn open(self) {
        // Never feed terminal output to a shell. Only open explicit web links
        // and local paths, and keep the native display for Files and Media.
        thread::spawn(move || {
            let mut command = match self {
                Self::Web(url) => {
                    let mut cmd = Command::new("/usr/bin/gio");
                    if let Some(display) = senin_display::launch::wayland_display() {
                        senin_display::launch::wayland_client(&mut cmd, display);
                    } else if let Some(display) = env::var_os("SENIN_X11_DISPLAY") {
                        cmd.env("DISPLAY", display);
                    }
                    cmd.env_remove(senin_display::DISPLAY_ENV)
                        .env_remove("SENIN_X11_DISPLAY")
                        .args(["open", "--", &url]);
                    cmd
                }
                Self::File(path) => {
                    if !path.is_file() && !path.is_dir() {
                        return;
                    }
                    let Ok(exe) = env::current_exe() else { return };
                    let mut cmd = Command::new(exe.with_file_name("senin-files"));
                    cmd.arg(path);
                    cmd
                }
            };
            if let Err(error) = command.stdin(Stdio::null()).status() {
                eprintln!("Could not open link: {error}");
            }
        });
    }
}

// vt100 exposes OSC 8 through callbacks but doesn't store link attributes.
// Track spans in scrollback coordinates, separately for the two screens.
#[derive(Default)]
pub struct Links {
    discarded: [usize; 2],
    active: Option<(bool, usize, u16, Target)>,
    spans: VecDeque<Span>,
}

struct Span {
    alternate: bool,
    line: usize,
    columns: Range<u16>,
    label: String,
    target: Target,
}

impl Links {
    pub fn discarded(&mut self, alternate: bool) {
        self.discarded[alternate as usize] += 1;
    }

    pub fn osc(&mut self, screen: &mut Screen, params: &[&[u8]]) {
        let [b"8", _, parts @ ..] = params else {
            return;
        };
        let alternate = screen.alternate_screen();
        let base = self.discarded[alternate as usize] + screen.scrollback_len();
        let (row, col) = screen.cursor_position();
        let line = base + usize::from(row);
        if let Some((alt, start, first, target)) = self.active.take() {
            if alt == alternate && start <= line {
                let offset = screen.scrollback();
                screen.set_scrollback(0);
                let width = screen.size().1.get();
                for n in start.max(base)..=line {
                    let row = (n - base) as u16;
                    let left = if n == start { first } else { 0 };
                    let right = if n == line { col } else { width };
                    if left >= right {
                        continue;
                    }
                    let label = screen.contents_between(row, left, row, right);
                    if label.is_empty() {
                        continue;
                    }
                    if self.spans.len() >= 512 {
                        self.spans.pop_front();
                    }
                    self.spans.push_back(Span {
                        alternate,
                        line: n,
                        columns: left..right,
                        label,
                        target: target.clone(),
                    });
                }
                screen.set_scrollback(offset);
            }
        }
        let bytes = parts.join(&b';');
        if let Ok(uri) = std::str::from_utf8(&bytes) {
            self.active = Target::parse(uri).map(|target| (alternate, line, col, target));
        }
    }

    pub fn at(&self, screen: &Screen, (row, col): Cell) -> Option<Link> {
        let alternate = screen.alternate_screen();
        let line = self.discarded[alternate as usize] + screen.scrollback_len()
            - screen.scrollback()
            + usize::from(row);
        if let Some(span) = self
            .spans
            .iter()
            .rev()
            .find(|s| s.alternate == alternate && s.line == line && s.columns.contains(&col))
        {
            let (left, right) = (span.columns.start, span.columns.end);
            if right <= screen.size().1.get()
                && screen.contents_between(row, left, row, right) == span.label
            {
                return Some(Link {
                    cells: (row, left)..(row, right),
                    target: span.target.clone(),
                });
            }
        }
        plain_link(screen, (row, col))
    }
}

// Walk a single token, joining only lines that the terminal soft-wrapped.
// Column positions are measured in terminal cells, not UTF-8 bytes.
fn plain_link(screen: &Screen, cell: Cell) -> Option<Link> {
    let (rows, cols) = screen.size();
    let width = cols.get();
    let word = |row, col| {
        screen.cell(row, col).is_some_and(|c| {
            c.is_wide_continuation()
                || (!c.contents().is_empty() && !c.contents().contains(char::is_whitespace))
        })
    };
    let (mut row, mut col) = cell;
    if !word(row, col) {
        return None;
    }
    loop {
        let prev = if col > 0 {
            (row, col - 1)
        } else if row > 0 && screen.row_wrapped(row - 1) {
            (row - 1, width - 1)
        } else {
            break;
        };
        if !word(prev.0, prev.1) {
            break;
        }
        (row, col) = prev;
    }
    let start = (row, col);
    let mut text = String::new();
    while word(row, col) {
        text.push_str(screen.cell(row, col)?.contents());
        if text.len() > 4096 {
            return None;
        }
        col += 1;
        if col == width {
            if row + 1 == rows.get() || !screen.row_wrapped(row) {
                break;
            }
            row += 1;
            col = 0;
        }
    }
    let token = text.trim_start_matches(['(', '[', '<', '"', '\'']);
    let mut end = token.trim_end_matches(['.', ',', '!', '?', ';', ':', '>', '"', '\'']);
    for (open, close) in [('(', ')'), ('[', ']')] {
        while end.ends_with(close) && end.matches(close).count() > end.matches(open).count() {
            end = &end[..end.len() - 1];
        }
    }
    let target = Target::parse(end)?;
    let index = |(r, c): Cell| usize::from(r) * usize::from(width) + usize::from(c);
    let position = |n: usize| {
        (
            (n / usize::from(width)) as u16,
            (n % usize::from(width)) as u16,
        )
    };
    let cells = position(index(start) + text.len() - token.len())
        ..position(index((row, col)) - (token.len() - end.len()));
    cells.contains(&cell).then_some(Link { cells, target })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Replies;
    use std::num::NonZeroU16;

    fn terminal(width: u16) -> vt100::Parser<Replies> {
        vt100::Parser::new_with_callbacks(
            NonZeroU16::new(4).unwrap(),
            NonZeroU16::new(width).unwrap(),
            3,
            Replies::default(),
        )
    }

    fn link(p: &vt100::Parser<Replies>, row: u16, col: u16) -> Option<Link> {
        p.callbacks().links.at(p.screen(), (row, col))
    }

    #[test]
    fn labelled_file_uri_handles_split_input_and_utf8() {
        let mut p = terminal(60);
        let seq = b"\x1b]8;id=4;file:///tmp/one%20two%3B%C3%A9.mp4\x1b\\Watch the updated demo\x1b]8;;\x1b\\ end";
        for part in seq.chunks(3) {
            p.process(part);
        }
        let label = link(&p, 0, 7).unwrap();
        assert_eq!(label.target, Target::File("/tmp/one two;é.mp4".into()));
        assert_eq!(label.cells, (0, 0)..(0, 22));
        assert!(link(&p, 0, 22).is_none());
        p.process(b"\r\x1b[2Kordinary text");
        assert!(link(&p, 0, 7).is_none());
    }

    #[test]
    fn wrapped_osc_label_follows_history_and_keeps_uri_semicolons() {
        let mut p = terminal(10);
        p.process(
            b"one\r\ntwo\r\nthree\r\n\x1b]8;;https://example.test/a;b\x07A long label\x1b]8;;\x07",
        );
        let target = Target::Web("https://example.test/a;b".into());
        assert_eq!(link(&p, 2, 0).unwrap().target, target);
        assert_eq!(link(&p, 3, 1).unwrap().target, target);
        p.process(b"\r\nnew\r\nmore\r\nlast");
        p.screen_mut().set_scrollback(2);
        assert_eq!(link(&p, 1, 0).unwrap().target, target);
        p.process(b"\x1b[?1049h\x1b[2;1HA long lab");
        assert!(link(&p, 1, 0).is_none());
    }

    #[test]
    fn plain_text_uses_cell_coordinates_and_excludes_surrounding_punctuation() {
        let mut p = terminal(16);
        p.process("語 (https://example.test/wiki/a_(b)).".as_bytes());
        let url = link(&p, 1, 4).unwrap();
        assert_eq!(url.target.label(), "https://example.test/wiki/a_(b)");
        assert_eq!(url.cells.start, (0, 4));
        assert!(link(&p, 0, 3).is_none());
        assert!(link(&p, 2, 4).is_none());
        p.process(b"\r\n/tmp/movie.mp4");
        assert_eq!(link(&p, 3, 4).unwrap().target.label(), "/tmp/movie.mp4");
    }

    #[test]
    fn unsupported_targets_are_not_commands() {
        for target in [
            "javascript:alert(1)",
            "file://elsewhere/tmp/foo",
            "file:///a%00b",
            "file:///a%0Ab",
            "file:///bad%xx",
            "http://",
            "data:text/html,hi",
            "echo hello",
        ] {
            assert!(Target::parse(target).is_none(), "{target}");
        }
    }
}
