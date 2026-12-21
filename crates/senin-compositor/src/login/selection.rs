use super::{text_width, Font};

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
}

pub(super) fn prefix(text: &str, count: usize) -> &str {
    &text[..text
        .char_indices()
        .nth(count)
        .map_or(text.len(), |(i, _)| i)]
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
            0x805a32,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Key, Modifiers, NamedKey, Zeroizing};

    #[test]
    fn replaces_reversed_unicode_selection_and_deletes_at_cursor() {
        let mut selection = senin_ui::TextInput::password(1024);
        let mut value = Zeroizing::new("aș🦀b".to_string());
        selection.edit(&mut value, Key::Named(NamedKey::Left), Modifiers::default());
        for _ in 0..2 {
            selection.edit(
                &mut value,
                Key::Named(NamedKey::Left),
                Modifiers {
                    shift: true,
                    ..Default::default()
                },
            );
        }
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
    }
}
