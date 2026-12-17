use std::{
    io::{self, BufRead, BufReader, Read, Write},
    path::Path,
    process::{Command as Process, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use x11rb::{
    connection::Connection,
    protocol::{xproto::*, Event},
};
use zeroize::{Zeroize, Zeroizing};

use super::{
    accounts,
    auth::{Auth, Command, Status},
    Greeter,
};
use crate::{
    geometry::{Point, Size},
    host::present::upload,
    render::Canvas,
    shell, Error,
};
use senin_display::{Key, Modifiers, NamedKey};

fn prompt() -> Status {
    Status::Prompt {
        text: "Password".into(),
        masked: true,
    }
}

pub(super) fn auth() -> Auth {
    let (commands, requests) = mpsc::channel();
    let (updates, status) = mpsc::channel();
    thread::spawn(move || {
        for request in requests {
            let result = match request {
                Command::Select(_) => prompt(),
                Command::Submit(password) => match verify(&password) {
                    Ok(true) => Status::Started,
                    Ok(false) => Status::Denied,
                    Err(_) => Status::Unavailable,
                },
            };
            if updates.send(result).is_err() {
                break;
            }
        }
    });
    Auth { commands, status }
}

// XSecureLock's PAM helper determines the caller's account. A successful child exit
// after a password challenge is the only path that can authorize an unlock.
fn verify(password: &str) -> io::Result<bool> {
    let mut child = Process::new("/usr/libexec/xsecurelock/authproto_pam")
        .env("XSECURELOCK_PAM_SERVICE", "login")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let result = conversation(
        BufReader::new(child.stdout.take().unwrap()),
        child.stdin.take().unwrap(),
        password,
    );
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    result.map(|answered| answered && status.success())
}

fn conversation(
    mut reader: impl BufRead,
    mut writer: impl Write,
    password: &str,
) -> io::Result<bool> {
    let mut answered = false;
    let invalid = || io::Error::other("invalid PAM helper message");
    loop {
        let mut line = String::new();
        if reader.by_ref().take(32).read_line(&mut line)? == 0 {
            return Ok(answered);
        }
        let (kind, length) = line
            .strip_suffix('\n')
            .and_then(|s| s.split_once(' '))
            .ok_or_else(invalid)?;
        let length = length
            .parse::<usize>()
            .ok()
            .filter(|n| *n <= 65536)
            .ok_or_else(invalid)?;
        let mut message = vec![0; length + 1];
        reader.read_exact(&mut message)?;
        if message[length] != b'\n' {
            return Err(invalid());
        }
        match kind {
            "i" | "e" => {}
            "P" if !answered => {
                writeln!(writer, "p {}", password.len())?;
                writer.write_all(password.as_bytes())?;
                writer.write_all(b"\n")?;
                writer.flush()?;
                answered = true;
            }
            // PAM may ask again after a rejection. Cancel the outstanding
            // conversation so the greeter can prompt for a fresh password.
            "P" => {
                writer.write_all(b"x 0\n\n")?;
                writer.flush()?;
                return Ok(false);
            }
            _ => return Err(invalid()),
        }
    }
}

fn input(greeter: &mut Greeter, bytes: &[u8], pending: &mut Zeroizing<Vec<u8>>) {
    for &byte in bytes {
        pending.push(byte);
        let ch = match std::str::from_utf8(pending) {
            Ok(text) => text.chars().next(),
            Err(e) if e.error_len().is_none() && pending.len() < 4 => continue,
            Err(_) => None,
        };
        pending.zeroize();
        let key = match ch {
            Some('\x01') => {
                greeter.key(
                    Key::Text('a'),
                    Modifiers {
                        ctrl: true,
                        ..Default::default()
                    },
                );
                continue;
            }
            Some('\n' | '\r') => Key::Named(NamedKey::Enter),
            Some('\x08' | '\x7f') => Key::Named(NamedKey::Backspace),
            Some('\x1b' | '\x15') => Key::Named(NamedKey::Escape),
            Some('\t') => Key::Named(NamedKey::Tab),
            Some(c) if !c.is_control() => Key::Text(c),
            _ => continue,
        };
        greeter.key(key, Modifiers::default());
    }
}

// XSecureLock owns both windows and the exclusive input grabs. It forwards UTF-8
// keystrokes to the auth helper only. The idle helper never accepts credentials.
pub(crate) fn run(interactive: bool) -> Result<(), Error> {
    let id = std::env::var("XSCREENSAVER_WINDOW")?;
    let id = id.split_whitespace().next().ok_or("missing lock window")?;
    let window = match id.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16)?,
        None => id.parse()?,
    };
    let (connection, _) = x11rb::connect(None)?;
    let geometry = connection.get_geometry(window)?.reply()?;
    let uid = rustix::process::getuid().as_raw();
    let users = accounts(Some(uid));
    if users.len() != 1 {
        return Err("no unique session account".into());
    }
    let mut greeter = Greeter::with_auth(users, auth(), None);
    greeter.status = Some(prompt());
    let font = fontdue::Font::from_bytes(
        std::fs::read(shell::FONT)?,
        fontdue::FontSettings::default(),
    )?;
    let wallpaper = shell::load_wallpaper(Path::new(
        &std::env::var_os("SENIN_LOCK_WALLPAPER").ok_or("missing lock wallpaper")?,
    ))?;
    let gc = connection.generate_id()?;
    connection
        .create_gc(gc, window, &CreateGCAux::new().graphics_exposures(0))?
        .check()?;
    connection
        .change_window_attributes(
            window,
            &ChangeWindowAttributesAux::new()
                .event_mask(EventMask::EXPOSURE | EventMask::STRUCTURE_NOTIFY),
        )?
        .check()?;
    let mut size: Size = (i32::from(geometry.width), i32::from(geometry.height)).into();
    let mut buffer = None;
    let mut pointer = Point::from((-1, -1));
    let mut down = false;
    let mut reveal_held = false;
    let setup = connection.setup();
    let keys = connection
        .get_keyboard_mapping(setup.min_keycode, setup.max_keycode - setup.min_keycode + 1)?
        .reply()?;
    let reveal_code = keys
        .keysyms
        .chunks(usize::from(keys.keysyms_per_keycode).max(1))
        .position(|group| group.first() == Some(&0xffbf))
        .map(|index| index + usize::from(setup.min_keycode));
    let mut show_pointer = false;
    let mut dirty = true;
    let mut pending = Zeroizing::new(Vec::with_capacity(4));
    let mut activity = Instant::now();
    let stdin = io::stdin();
    loop {
        while let Some(event) = connection.poll_for_event()? {
            match event {
                Event::Expose(_) => dirty = true,
                Event::ConfigureNotify(e) => {
                    size = (i32::from(e.width), i32::from(e.height)).into();
                    dirty = true;
                }
                Event::DestroyNotify(_) => return Err("lock surface closed".into()),
                _ => {}
            }
        }
        let (changed, authenticated) = greeter.poll();
        if interactive && authenticated {
            return Ok(());
        }
        dirty |= changed;
        let previous = pointer;
        if interactive {
            if let Some(code) = reveal_code {
                let state = connection.query_keymap()?.reply()?;
                let held = state.keys[code / 8] & (1 << (code % 8)) != 0;
                if held != reveal_held {
                    dirty |= greeter.reveal(held);
                    reveal_held = held;
                }
            }
            let query = connection.query_pointer(window)?.reply()?;
            let next = (i32::from(query.win_x), i32::from(query.win_y)).into();
            let pressed = query.mask.contains(KeyButMask::BUTTON1);
            if pressed != down {
                greeter.button(&font, size, next, pressed);
                down = pressed;
                dirty = true;
            }
            if next != pointer {
                show_pointer = pointer.x >= 0;
                dirty |= greeter.hover_changed(&font, size, pointer, next);
                pointer = next;
            }
            if activity.elapsed() > Duration::from_secs(30) && !greeter.answer.is_empty() {
                greeter.key(Key::Named(NamedKey::Escape), Modifiers::default());
                pending.zeroize();
                dirty = true;
            }
        }
        if dirty {
            if buffer
                .as_ref()
                .is_none_or(|(_, canvas): &(u32, Canvas)| canvas.size != size)
            {
                if let Some((pixmap, _)) = buffer.take() {
                    connection.free_pixmap(pixmap)?;
                }
                let pixmap = connection.generate_id()?;
                connection
                    .create_pixmap(geometry.depth, pixmap, window, size.w as u16, size.h as u16)?
                    .check()?;
                let mut background = Canvas::new(size);
                background.wallpaper(&wallpaper);
                super::dim(&mut background, size);
                buffer = Some((pixmap, background));
            }
            let (pixmap, background) = buffer.as_ref().unwrap();
            let mut canvas = Canvas::new(size);
            canvas.pixels.copy_from_slice(&background.pixels);
            greeter.draw(&mut canvas, &font, size, pointer);
            upload(
                &connection,
                gc,
                geometry.depth,
                *pixmap,
                &canvas,
                Point::default(),
            )?;
            connection.change_window_attributes(
                window,
                &ChangeWindowAttributesAux::new().background_pixmap(*pixmap),
            )?;
            if interactive {
                connection.map_window(window)?;
            }
            connection.clear_area(false, window, 0, 0, 0, 0)?;
        }
        if interactive && show_pointer && (dirty || pointer != previous) {
            // The supervisor hides the X cursor during its grab. Restore the
            // previous cursor area from the window background, without a full redraw.
            if !dirty {
                connection.clear_area(
                    false,
                    window,
                    previous.x as i16,
                    previous.y as i16,
                    16,
                    22,
                )?;
            }
            for (inset, color) in [(0, 0x10182a), (1, 0xffffff)] {
                connection.change_gc(gc, &ChangeGCAux::new().foreground(color))?;
                let points = [
                    (inset, 2 * inset),
                    (inset, 17 - 2 * inset),
                    (5, 13 + inset),
                    (8, 20 - inset),
                    (12 - inset, 18),
                    (9 + inset, 12 - inset),
                    (15 - 2 * inset, 12 - inset),
                ]
                .map(|(x, y)| x11rb::protocol::xproto::Point {
                    x: (pointer.x + x) as i16,
                    y: (pointer.y + y) as i16,
                });
                connection.fill_poly(
                    window,
                    gc,
                    PolyShape::NONCONVEX,
                    CoordMode::ORIGIN,
                    &points,
                )?;
            }
        }
        connection.flush()?;
        dirty = false;
        let mut sources = [PollFd::new(&stdin, PollFlags::IN)];
        let timeout = Timespec {
            tv_sec: 0,
            tv_nsec: if interactive { 16_000_000 } else { 250_000_000 },
        };
        if poll(
            if interactive { &mut sources } else { &mut [] },
            Some(&timeout),
        )? != 0
        {
            let mut bytes = Zeroizing::new([0u8; 256]);
            let n = rustix::io::read(&stdin, &mut bytes[..])?;
            if n == 0 {
                return Err("lock input closed".into());
            }
            show_pointer = false;
            input(&mut greeter, &bytes[..n], &mut pending);
            activity = Instant::now();
            dirty = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_password_prompt_cancels_without_resending() {
        let mut output = Vec::new();
        assert!(!conversation(&b"P 1\n?\nP 1\n?\n"[..], &mut output, "sample").unwrap());
        assert_eq!(output, b"p 6\nsample\nx 0\n\n");
    }
    #[test]
    fn only_a_password_prompt_receives_a_reply() {
        let mut output = Vec::new();
        assert!(conversation(&b"i 2\nok\nP 9\nPassword:\n"[..], &mut output, "sample").unwrap());
        assert_eq!(output, b"p 6\nsample\n");
        assert!(!conversation(&b""[..], io::sink(), "sample").unwrap());
        assert!(conversation(&b"U 4\nUser\n"[..], io::sink(), "sample").is_err());
    }
}
