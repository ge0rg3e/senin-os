use super::{text_width, Font, Key, Modifiers, NamedKey, Zeroizing};

#[derive(Default, Clone, Copy)]
pub(super) struct Selection {
    pub anchor: usize,
    pub cursor: usize,
}

impl Selection {
    pub fn place(&mut self, index: usize, extend: bool) {
        self.cursor = index;
        if !extend {
            self.anchor = index;
        }
    }

    pub fn range(self) -> std::ops::Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }

    pub fn edit(&mut self, text: &mut Zeroizing<String>, key: Key, mods: Modifiers) {
        let length = text.chars().count();
        let mut range = self.range();
        let replacement = match key {
            Key::Text('a' | 'A') if mods.ctrl => {
                self.anchor = 0;
                self.cursor = length;
                return;
            }
            Key::Named(
                direction @ (NamedKey::Left | NamedKey::Right | NamedKey::Home | NamedKey::End),
            ) => {
                let collapse = !mods.shift && !range.is_empty();
                let index = match direction {
                    NamedKey::Home => 0,
                    NamedKey::End => length,
                    NamedKey::Left if collapse => range.start,
                    NamedKey::Right if collapse => range.end,
                    NamedKey::Left => self.cursor.saturating_sub(1),
                    _ => (self.cursor + 1).min(length),
                };
                self.place(index, mods.shift);
                return;
            }
            Key::Named(NamedKey::Backspace) => {
                if range.is_empty() {
                    range.start = range.start.saturating_sub(1);
                }
                None
            }
            Key::Named(NamedKey::Delete) => {
                if range.is_empty() {
                    range.end = (range.end + 1).min(length);
                }
                None
            }
            Key::Text(ch) if !mods.ctrl && !mods.logo && !ch.is_control() => Some(ch),
            _ => return,
        };
        let start = prefix(text, range.start).len();
        let end = prefix(text, range.end).len();
        if text.len() - (end - start) + replacement.map_or(0, char::len_utf8) > 1024 {
            return;
        }
        let mut edited = Zeroizing::new(String::with_capacity(1024));
        edited.push_str(&text[..start]);
        edited.extend(replacement);
        edited.push_str(&text[end..]);
        *text = edited;
        self.place(range.start + usize::from(replacement.is_some()), false);
    }
}

pub(super) fn prefix(text: &str, count: usize) -> &str {
    &text[..text
        .char_indices()
        .nth(count)
        .map_or(text.len(), |(i, _)| i)]
}

pub(super) fn visible<'a>(
    font: &Font,
    text: &'a str,
    cursor: usize,
    width: i32,
) -> (usize, &'a str) {
    let before = prefix(text, cursor);
    let mut start = cursor;
    let mut used = 0.0;
    for ch in before.chars().rev() {
        used += font.metrics(ch, 16.0).advance_width;
        if used > (width - 1) as f32 {
            break;
        }
        start -= 1;
    }
    (start, &text[prefix(text, start).len()..])
}

pub(super) fn hit(font: &Font, text: &str, size: f32, x: i32) -> usize {
    let mut pen = 0.0;
    for (index, ch) in text.chars().enumerate() {
        let advance = font.metrics(ch, size).advance_width;
        if (x as f32) < pen + advance / 2.0 {
            return index;
        }
        pen += advance;
    }
    text.chars().count()
}

pub(super) fn highlight(
    scene: &mut impl super::Scene,
    font: &Font,
    text: &str,
    bounds: super::Rectangle,
    size: f32,
    selection: Selection,
) {
    let range = selection.range();
    let x = |n| text_width(font, prefix(text, n), size).min(bounds.size.w);
    let left = x(range.start);
    let right = x(range.end);
    if right > left {
        let height = size as i32 + 5;
        scene.fill(
            super::rect(
                bounds.loc.x + left,
                bounds.loc.y + (bounds.size.h - height) / 2,
                right - left,
                height,
            ),
            0x396bb2,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_reversed_unicode_selection_and_deletes_at_cursor() {
        let mut selection = Selection {
            anchor: 3,
            cursor: 1,
        };
        let mut value = Zeroizing::new("aș🦀b".to_string());
        selection.edit(&mut value, Key::Text('ț'), Modifiers::default());
        assert_eq!(&**value, "ațb");
        selection.edit(
            &mut value,
            Key::Named(NamedKey::Delete),
            Modifiers::default(),
        );
        assert_eq!(&**value, "aț");
        selection.edit(
            &mut value,
            Key::Text('a'),
            Modifiers {
                ctrl: true,
                ..Default::default()
            },
        );
        selection.edit(
            &mut value,
            Key::Named(NamedKey::Backspace),
            Modifiers::default(),
        );
        assert!(value.is_empty());
        assert_eq!(selection.cursor, 0);
    }
}
