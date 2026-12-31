use senin_display::{Key, Modifiers, NamedKey};

pub(crate) fn tab_index(key: Key, mods: Modifiers, count: usize) -> Option<usize> {
    if !mods.alt || mods.ctrl || mods.shift || mods.logo {
        return None;
    }
    let Key::Text(digit @ '1'..='9') = key else {
        return None;
    };
    let index = (digit as u8 - b'1') as usize;
    (index < count).then_some(index)
}

pub(crate) fn paste(text: &str, bracketed: bool) -> Vec<u8> {
    let text = text.replace("\r\n", "\n");
    let mut bytes = Vec::with_capacity(text.len() + 12);
    if bracketed {
        bytes.extend(b"\x1b[200~");
    }
    for ch in text.chars() {
        match ch {
            '\r' | '\n' => bytes.push(b'\r'),
            '\t' => bytes.push(b'\t'),
            ch if !ch.is_control() => bytes.extend(ch.encode_utf8(&mut [0; 4]).as_bytes()),
            _ => {}
        }
    }
    if bracketed {
        bytes.extend(b"\x1b[201~");
    }
    bytes
}

pub(crate) fn encode(key: Key, mods: Modifiers, application_cursor: bool) -> Vec<u8> {
    if mods.logo {
        return Vec::new();
    }
    let parameter = 1 + u8::from(mods.shift) + 2 * u8::from(mods.alt) + 4 * u8::from(mods.ctrl);
    match key {
        Key::Text(ch) if mods.ctrl => {
            let ch = ch.to_ascii_uppercase();
            let control = match ch {
                ' ' | '@' => 0,
                'A'..='Z' | '['..='_' => ch as u8 & 0x1f,
                '?' => 0x7f,
                _ => return Vec::new(),
            };
            with_meta(&[control], mods.alt)
        }
        Key::Text(ch) => with_meta(ch.encode_utf8(&mut [0; 4]).as_bytes(), mods.alt),
        Key::Named(key) => match key {
            NamedKey::Escape => with_meta(b"\x1b", mods.alt),
            NamedKey::Enter => with_meta(b"\r", mods.alt),
            NamedKey::Backspace => with_meta(&[if mods.ctrl { 8 } else { 127 }], mods.alt),
            NamedKey::Tab if mods.shift => b"\x1b[Z".to_vec(),
            NamedKey::Tab => with_meta(b"\t", mods.alt),
            NamedKey::Up => cursor('A', parameter, application_cursor),
            NamedKey::Down => cursor('B', parameter, application_cursor),
            NamedKey::Right => cursor('C', parameter, application_cursor),
            NamedKey::Left => cursor('D', parameter, application_cursor),
            NamedKey::Home => cursor('H', parameter, application_cursor),
            NamedKey::End => cursor('F', parameter, application_cursor),
            NamedKey::Delete => editing(3, parameter),
            NamedKey::F4 => cursor('S', parameter, true),
            NamedKey::F2 => cursor('Q', parameter, true),
            NamedKey::F5 => editing(15, parameter),
            NamedKey::F11 => editing(23, parameter),
        },
    }
}

fn with_meta(bytes: &[u8], meta: bool) -> Vec<u8> {
    let mut result = Vec::with_capacity(bytes.len() + usize::from(meta));
    if meta {
        result.push(0x1b);
    }
    result.extend_from_slice(bytes);
    result
}

fn cursor(suffix: char, parameter: u8, application: bool) -> Vec<u8> {
    if parameter != 1 {
        format!("\x1b[1;{parameter}{suffix}").into_bytes()
    } else {
        vec![0x1b, if application { b'O' } else { b'[' }, suffix as u8]
    }
}

fn editing(code: u8, parameter: u8) -> Vec<u8> {
    if parameter == 1 {
        format!("\x1b[{code}~").into_bytes()
    } else {
        format!("\x1b[{code};{parameter}~").into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alt_digits_select_existing_tabs_only() {
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        assert_eq!(tab_index(Key::Text('1'), alt, 3), Some(0));
        assert_eq!(tab_index(Key::Text('9'), alt, 10), Some(8));
        assert_eq!(tab_index(Key::Text('4'), alt, 3), None);
        assert_eq!(tab_index(Key::Text('0'), alt, 10), None);
        assert_eq!(tab_index(Key::Text('2'), Default::default(), 3), None);
        assert_eq!(
            tab_index(Key::Text('2'), Modifiers { ctrl: true, ..alt }, 3),
            None
        );
    }

    #[test]
    fn encodes_interrupt_unicode_and_cursor_modes() {
        let ctrl = Modifiers {
            ctrl: true,
            ..Modifiers::default()
        };
        assert_eq!(encode(Key::Text('c'), ctrl, false), [3]);
        assert_eq!(
            encode(Key::Text('ș'), Modifiers::default(), false),
            "ș".as_bytes()
        );
        let up = Key::Named(NamedKey::Up);
        assert_eq!(encode(up, Modifiers::default(), false), b"\x1b[A");
        assert_eq!(encode(up, Modifiers::default(), true), b"\x1bOA");
        assert_eq!(encode(up, ctrl, true), b"\x1b[1;5A");
    }

    #[test]
    fn paste_keeps_text_and_excludes_embedded_control_sequences() {
        assert_eq!(
            paste("Bună\r\nSenin\x00\x1b\t", true),
            "\x1b[200~Bună\rSenin\t\x1b[201~".as_bytes()
        );
        assert_eq!(paste("line\nnext", false), b"line\rnext");
    }
}
