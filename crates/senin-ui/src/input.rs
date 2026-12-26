//! Single-line editing. Values stay with the caller so forms can keep using
//! their own storage (including zeroizing password buffers).
use crate::{Area, Canvas, MUTED, TEAL, TEXT};
use senin_display::{Event, Key, Modifiers, NamedKey as K};
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    io::Write,
    ops::Range,
};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug, Default)]
struct Geometry {
    // Absolute x positions and byte offsets at grapheme boundaries.
    stops: Vec<(f32, usize)>,
    first: usize,
    top: f32,
    bottom: f32,
    right: f32,
}

#[derive(Clone, Debug)]
pub struct TextInput {
    anchor: usize,
    cursor: usize,
    dragging: bool,
    secret: bool,
    revealed: Cell<bool>,
    max_bytes: usize,
    max_chars: usize,
    // Use exactly the spacing from the last paint for pointer hit testing.
    geometry: RefCell<Geometry>,
}

pub struct InputLayout<'a> {
    pub text: Cow<'a, str>,
    pub highlight: Option<Area>,
    pub caret: Option<Area>,
}

impl Default for TextInput {
    fn default() -> Self {
        Self {
            anchor: usize::MAX,
            cursor: usize::MAX,
            dragging: false,
            secret: false,
            revealed: Cell::new(false),
            max_bytes: usize::MAX,
            max_chars: usize::MAX,
            geometry: Default::default(),
        }
    }
}

impl TextInput {
    pub fn bytes(limit: usize) -> Self {
        Self {
            max_bytes: limit,
            ..Self::default()
        }
    }

    pub fn chars(limit: usize) -> Self {
        Self {
            max_chars: limit,
            ..Self::default()
        }
    }

    pub fn password(limit: usize) -> Self {
        Self {
            secret: true,
            ..Self::bytes(limit)
        }
    }

    /// Revealing a password never enables clipboard export.
    pub fn set_revealed(&self, revealed: bool) {
        self.revealed.set(revealed);
    }

    pub fn reset(&mut self) {
        self.place(usize::MAX, false);
        self.dragging = false;
        *self.geometry.get_mut() = Geometry::default();
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = usize::MAX;
        self.dragging = false;
    }

    fn place(&mut self, pos: usize, extend: bool) {
        self.cursor = pos;
        if !extend {
            self.anchor = pos;
        }
    }

    fn boundary(text: &str, pos: usize) -> usize {
        if pos >= text.len() {
            return text.len();
        }
        text.grapheme_indices(true)
            .map(|(i, _)| i)
            .find(|&i| i >= pos)
            .unwrap_or(text.len())
    }

    fn range(&self, text: &str) -> Range<usize> {
        let a = Self::boundary(text, self.anchor);
        let b = Self::boundary(text, self.cursor);
        a.min(b)..a.max(b)
    }

    pub fn selected<'a>(&self, text: &'a str) -> Option<&'a str> {
        if self.secret {
            return None;
        }
        let value = &text[self.range(text)];
        (!value.is_empty()).then_some(value)
    }

    fn replace(&mut self, text: &mut String, range: Range<usize>, value: &str) -> bool {
        if text.len() - range.len() + value.len() > self.max_bytes
            || (self.max_chars != usize::MAX
                && text[..range.start].chars().count()
                    + text[range.end..].chars().count()
                    + value.chars().count()
                    > self.max_chars)
        {
            return false;
        }
        let next = range.start + value.len();
        text.replace_range(range, value);
        self.place(Self::boundary(text, next), false);
        true
    }

    pub fn paste(&mut self, text: &mut String, value: &str) -> bool {
        if self.secret {
            return false;
        }
        let line = value.lines().next().unwrap_or("").trim_end_matches('\r');
        if line.is_empty() || line.chars().any(char::is_control) {
            return false;
        }
        self.replace(text, self.range(text), line)
    }

    /// Returns whether the value changed. Cursor moves also need repainting.
    pub fn key(
        &mut self,
        text: &mut String,
        key: Key,
        mods: Modifiers,
        stream: &mut impl Write,
    ) -> bool {
        if mods.ctrl && !mods.alt && !mods.logo {
            match key {
                Key::Text('c' | 'C' | 'x' | 'X') => {
                    if let Some(value) = self.selected(text) {
                        if senin_display::copy_text(stream, value).is_ok()
                            && matches!(key, Key::Text('x' | 'X'))
                        {
                            return self.edit(text, Key::Named(K::Delete), Modifiers::default());
                        }
                    }
                    return false;
                }
                Key::Text('v' | 'V') if !self.secret => {
                    let _ = senin_display::paste_text(stream);
                    return false;
                }
                _ => {}
            }
        }
        self.edit(text, key, mods)
    }

    pub fn edit(&mut self, text: &mut String, key: Key, mods: Modifiers) -> bool {
        if mods.alt || mods.logo {
            return false;
        }
        self.anchor = Self::boundary(text, self.anchor);
        self.cursor = Self::boundary(text, self.cursor);
        let mut range = self.range(text);
        let before = &text[..self.cursor];
        let after = &text[self.cursor..];
        let left = || {
            if mods.ctrl {
                before.unicode_word_indices().last().map_or(0, |(i, _)| i)
            } else {
                before
                    .grapheme_indices(true)
                    .next_back()
                    .map_or(0, |(i, _)| i)
            }
        };
        let right = || {
            self.cursor
                + if mods.ctrl {
                    after
                        .unicode_word_indices()
                        .next()
                        .map_or(after.len(), |(i, w)| i + w.len())
                } else {
                    after.graphemes(true).next().map_or(0, str::len)
                }
        };
        match key {
            Key::Text('a' | 'A') if mods.ctrl => self.select_all(),
            Key::Named(K::Home) => self.place(0, mods.shift),
            Key::Named(K::End) => self.place(text.len(), mods.shift),
            Key::Named(K::Left) => self.place(
                if !mods.shift && !range.is_empty() {
                    range.start
                } else {
                    left()
                },
                mods.shift,
            ),
            Key::Named(K::Right) => self.place(
                if !mods.shift && !range.is_empty() {
                    range.end
                } else {
                    right()
                },
                mods.shift,
            ),
            Key::Named(k @ (K::Backspace | K::Delete)) => {
                if range.is_empty() {
                    if k == K::Backspace {
                        range.start = left();
                    } else {
                        range.end = right();
                    }
                }
                return !range.is_empty() && self.replace(text, range, "");
            }
            Key::Text(ch) if !mods.ctrl && !ch.is_control() => {
                return self.replace(text, range, ch.encode_utf8(&mut [0; 4]));
            }
            _ => {}
        }
        false
    }

    fn hit(&self, x: f32) -> usize {
        let g = self.geometry.borrow();
        g.stops
            .windows(2)
            .find(|pair| x < (pair[0].0 + pair[1].0) * 0.5)
            .map(|p| p[0].1)
            .unwrap_or_else(|| g.stops.last().map_or(0, |s| s.1))
    }

    pub fn press(&mut self, x: f32) {
        self.place(self.hit(x), false);
        self.dragging = true;
    }

    pub fn drag(&mut self, x: f32) -> bool {
        if !self.dragging {
            return false;
        }
        self.place(self.hit(x), true);
        true
    }

    pub fn release(&mut self) -> bool {
        std::mem::take(&mut self.dragging)
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        let g = self.geometry.borrow();
        y >= g.top && y < g.bottom && x <= g.right && g.stops.get(g.first).is_some_and(|p| x >= p.0)
    }

    /// Handle a field that uses its painted text area as the click target.
    pub fn pointer_inside(&mut self, event: &Event) -> bool {
        let hit = matches!(*event, Event::Button {x,y,..} if self.contains(x as f32,y as f32));
        self.pointer(event, hit)
    }

    /// Pass the field's outer hit target to include padding and search icons.
    pub fn pointer(&mut self, event: &Event, hit: bool) -> bool {
        match *event {
            Event::Button {
                x, pressed: true, ..
            } if hit => {
                self.press(x as f32);
                true
            }
            Event::Motion { x, .. } => self.drag(x as f32),
            Event::Button { pressed: false, .. } => self.release(),
            Event::Focus(false) => {
                self.release();
                false
            }
            _ => false,
        }
    }

    /// Both the compositor and Canvas use this layout. No plaintext is cached.
    pub fn layout<'a>(
        &self,
        area: Area,
        text: &'a str,
        focused: bool,
        height: f32,
        measure: impl Fn(&str) -> f32,
    ) -> InputLayout<'a> {
        let masked = self.secret && !self.revealed.get();
        let mut g = self.geometry.borrow_mut();
        let mut x = area.x;
        g.stops.clear();
        for (i, cluster) in text.grapheme_indices(true) {
            g.stops.push((x, i));
            x += measure(if masked { "•" } else { cluster });
        }
        g.stops.push((x, text.len()));
        let index = |offset: usize| g.stops.partition_point(|p| p.1 < offset.min(text.len()));
        let cursor = index(self.cursor);
        let anchor = index(self.anchor);
        let width = (area.w - 2.).max(0.);
        let mut first = if focused { g.first.min(cursor) } else { 0 };
        while g.stops[cursor].0 - g.stops[first].0 > width && focused {
            first += 1;
        }
        while first > 0 && x - g.stops[first - 1].0 <= width {
            first -= 1;
        }
        let offset = g.stops[first].0 - area.x;
        for stop in &mut g.stops {
            stop.0 -= offset;
        }
        g.first = first;
        g.top = area.y;
        g.bottom = area.y + area.h;
        g.right = area.x + area.w;
        let last = g
            .stops
            .partition_point(|p| p.0 <= area.x + width)
            .saturating_sub(1)
            .max(first);
        let height = height.min(area.h);
        let y = area.y + (area.h - height) * 0.5;
        let caret_x = g.stops[cursor].0;
        let anchor_x = g.stops[anchor.clamp(first, last)].0;
        InputLayout {
            text: if masked {
                Cow::Owned("•".repeat(last - first))
            } else {
                Cow::Borrowed(&text[g.stops[first].1..g.stops[last].1])
            },
            caret: focused.then(|| Area::new(caret_x, y, 1.5, height)),
            highlight: (focused && anchor != cursor)
                .then(|| Area::new(caret_x.min(anchor_x), y, (caret_x - anchor_x).abs(), height)),
        }
    }

    pub fn paint(
        &self,
        canvas: &mut Canvas,
        area: Area,
        text: &str,
        placeholder: &str,
        size: f32,
        focused: bool,
    ) {
        let layout = self.layout(area, text, focused, size * canvas.text_scale + 5., |s| {
            canvas.label_width(s, size)
        });
        if let Some(rect) = layout.highlight {
            canvas.fill_alpha(rect, 2., TEAL, 96);
        }
        if text.is_empty() {
            canvas.text(area, placeholder, size, MUTED, false, false);
        } else {
            canvas.text(area, &layout.text, size, TEXT, false, false);
        }
        if let Some(rect) = layout.caret {
            canvas.fill(rect, 0., TEAL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const CTRL: Modifiers = Modifiers {
        ctrl: true,
        shift: false,
        alt: false,
        logo: false,
    };
    const SHIFT: Modifiers = Modifiers {
        ctrl: false,
        shift: true,
        alt: false,
        logo: false,
    };

    #[test]
    fn reversed_selection_respects_clusters_and_limits() {
        let mut field = TextInput::chars(8);
        let mut value = String::from("a・e\u{301}👩‍💻");
        for _ in 0..2 {
            field.edit(&mut value, Key::Named(K::Left), SHIFT);
        }
        assert_eq!(field.selected(&value), Some("e\u{301}👩‍💻"));
        assert!(!field.paste(&mut value, "too long"));
        assert!(field.paste(&mut value, "works\nsecond line"));
        assert_eq!(value, "a・works");
        field.edit(
            &mut value,
            Key::Named(K::Left),
            Modifiers {
                shift: true,
                ..CTRL
            },
        );
        assert_eq!(field.selected(&value), Some("works"));
        field.edit(&mut value, Key::Text('!'), Modifiers::default());
        assert_eq!(value, "a・!");
    }

    #[test]
    fn pointer_uses_scrolled_proportional_layout_and_releases() {
        let mut field = TextInput::default();
        let value = "abcW";
        let area = Area::new(10., 0., 42., 24.);
        let measure = |s: &str| if s == "W" { 20. } else { 10. };
        assert_eq!(field.layout(area, value, true, 18., measure).text, "bcW");
        assert!(field.pointer(
            &Event::Button {
                x: 49,
                y: 10,
                pressed: true,
                modifiers: Modifiers::default(),
            },
            true
        ));
        assert!(field.pointer(&Event::Motion { x: 18, y: 80 }, false));
        assert_eq!(field.selected(value), Some("cW"));
        let layout = field.layout(area, value, true, 18., measure);
        assert_eq!(layout.highlight.unwrap().w, 30.);
        assert_eq!(layout.caret.unwrap().x, 20.);
        field.pointer(&Event::Focus(false), false);
        assert!(!field.drag(0.));
    }

    #[test]
    fn copy_cut_and_masked_fields() {
        let mut field = TextInput::bytes(32);
        let mut value = String::from("file.txt");
        let mut stream = Vec::new();
        field.edit(&mut value, Key::Named(K::Home), Modifiers::default());
        for _ in 0..4 {
            field.edit(&mut value, Key::Named(K::Right), SHIFT);
        }
        assert!(field.key(&mut value, Key::Text('x'), CTRL, &mut stream));
        assert!(stream.ends_with(b"file"));
        assert_eq!(value, ".txt");
        let mut secret = TextInput::password(4);
        secret.select_all();
        stream.clear();
        for ch in ['c', 'x', 'v'] {
            assert!(!secret.key(&mut value, Key::Text(ch), CTRL, &mut stream));
        }
        assert!(stream.is_empty());
        secret.set_revealed(true);
        assert!(secret.selected(&value).is_none());
        secret.set_revealed(false);
        assert_eq!(
            secret
                .layout(Area::new(0., 0., 100., 20.), &value, true, 18., |_| 10.)
                .text,
            "••••"
        );
        assert!(secret.edit(&mut value, Key::Text('a'), Modifiers::default()));
        assert_eq!(value, "a");
    }
}
