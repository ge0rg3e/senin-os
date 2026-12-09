use std::{collections::VecDeque, ops::Range};

pub(crate) const MAX_BYTES: usize = 1024 * 1024;
const HISTORY_BYTES: usize = 4 * MAX_BYTES;

#[derive(Clone, Copy, Default)]
struct Cursor {
    position: usize,
    anchor: Option<usize>,
}

struct Edit {
    start: usize,
    removed: String,
    inserted: String,
    before: Cursor,
    after: Cursor,
}

pub(crate) enum Move {
    Left,
    Right,
    Up,
    Down,
    LineStart,
    LineEnd,
    Start,
    End,
}

pub(crate) struct Buffer {
    text: String,
    starts: Vec<usize>,
    cursor: Cursor,
    column: Option<usize>,
    undo: VecDeque<Edit>,
    redo: Vec<Edit>,
}

impl Buffer {
    pub fn new(text: String) -> Self {
        let mut buffer = Self {
            text,
            starts: Vec::new(),
            cursor: Cursor::default(),
            column: None,
            undo: VecDeque::new(),
            redo: Vec::new(),
        };
        buffer.reindex();
        buffer
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn lines(&self) -> usize {
        self.starts.len()
    }

    pub fn line(&self, row: usize) -> &str {
        &self.text[self.range(row)]
    }

    fn range(&self, row: usize) -> Range<usize> {
        let end = self
            .starts
            .get(row + 1)
            .map_or(self.text.len(), |start| start - 1);
        self.starts[row]..end
    }

    fn at(&self, row: usize, column: usize) -> usize {
        let range = self.range(row);
        self.text[range.clone()]
            .char_indices()
            .nth(column)
            .map_or(range.end, |(offset, _)| range.start + offset)
    }

    fn coordinates(&self, position: usize) -> (usize, usize) {
        let row = self.starts.partition_point(|start| *start <= position) - 1;
        (row, self.text[self.starts[row]..position].chars().count())
    }

    pub fn cursor(&self) -> (usize, usize) {
        self.coordinates(self.cursor.position)
    }

    fn selection(&self) -> Range<usize> {
        let position = self.cursor.position;
        let anchor = self.cursor.anchor.unwrap_or(position);
        anchor.min(position)..anchor.max(position)
    }

    pub fn selected_text(&self) -> Option<&str> {
        let selection = self.selection();
        (!selection.is_empty()).then(|| &self.text[selection])
    }

    pub fn selection_in(&self, row: usize) -> Option<Range<usize>> {
        let selected = self.selection();
        let line = self.range(row);
        let newline = usize::from(row + 1 < self.lines());
        let start = selected.start.max(line.start);
        let end = selected.end.min(line.end + newline);
        (start < end).then(|| {
            self.text[line.start..start].chars().count()..self.text[line.start..end].chars().count()
        })
    }

    fn reindex(&mut self) {
        self.starts.clear();
        self.starts.push(0);
        self.starts
            .extend(self.text.match_indices('\n').map(|(byte, _)| byte + 1));
    }

    pub fn select_all(&mut self) {
        self.cursor = Cursor {
            position: self.text.len(),
            anchor: Some(0),
        };
        self.column = None;
    }

    pub fn place(&mut self, row: usize, column: usize, selecting: bool) {
        self.column = None;
        let position = self.at(row.min(self.lines() - 1), column);
        self.move_to(position, selecting);
    }

    fn move_to(&mut self, position: usize, selecting: bool) {
        self.cursor.anchor =
            selecting.then_some(self.cursor.anchor.unwrap_or(self.cursor.position));
        self.cursor.position = position;
    }

    pub fn move_cursor(&mut self, movement: Move, selecting: bool) {
        let (row, column) = self.cursor();
        let selection = self.selection();
        let position = self.cursor.position;
        let vertical = matches!(movement, Move::Up | Move::Down);
        let next = match movement {
            Move::Left if !selecting && !selection.is_empty() => selection.start,
            Move::Right if !selecting && !selection.is_empty() => selection.end,
            Move::Left => self.text[..position]
                .char_indices()
                .last()
                .map_or(0, |(at, _)| at),
            Move::Right => {
                position
                    + self.text[position..]
                        .chars()
                        .next()
                        .map_or(0, char::len_utf8)
            }
            Move::Up | Move::Down => {
                let wanted = *self.column.get_or_insert(column);
                let row = if matches!(movement, Move::Up) {
                    row.saturating_sub(1)
                } else {
                    (row + 1).min(self.lines() - 1)
                };
                self.at(row, wanted)
            }
            Move::LineStart => self.range(row).start,
            Move::LineEnd => self.range(row).end,
            Move::Start => 0,
            Move::End => self.text.len(),
        };
        if !vertical {
            self.column = None;
        }
        self.move_to(next, selecting);
    }

    pub fn insert(&mut self, text: &str) -> bool {
        let range = self.selection();
        if self.text.len() - range.len() + text.len() > MAX_BYTES {
            return false;
        }
        self.replace(range, text);
        true
    }

    pub fn delete(&mut self, backward: bool) {
        let mut range = self.selection();
        if range.is_empty() {
            if backward {
                range.start = self.text[..range.start]
                    .char_indices()
                    .last()
                    .map_or(0, |(at, _)| at);
            } else {
                range.end += self.text[range.end..]
                    .chars()
                    .next()
                    .map_or(0, char::len_utf8);
            }
        }
        self.replace(range, "");
    }

    fn replace(&mut self, range: Range<usize>, text: &str) {
        if range.is_empty() && text.is_empty() {
            return;
        }
        let after = Cursor {
            position: range.start + text.len(),
            anchor: None,
        };
        let change = Edit {
            start: range.start,
            removed: self.text[range.clone()].into(),
            inserted: text.into(),
            before: self.cursor,
            after,
        };
        self.text.replace_range(range, text);
        self.cursor = after;
        self.column = None;
        self.reindex();
        self.redo.clear();
        self.undo.push_back(change);
        let mut bytes: usize = self
            .undo
            .iter()
            .map(|edit| edit.inserted.len() + edit.removed.len())
            .sum();
        while self.undo.len() > 128 || bytes > HISTORY_BYTES {
            if let Some(old) = self.undo.pop_front() {
                bytes -= old.inserted.len() + old.removed.len();
            }
        }
    }

    pub fn undo(&mut self) {
        if let Some(edit) = self.undo.pop_back() {
            self.text
                .replace_range(edit.start..edit.start + edit.inserted.len(), &edit.removed);
            self.cursor = edit.before;
            self.column = None;
            self.reindex();
            self.redo.push(edit);
        }
    }

    pub fn redo(&mut self) {
        if let Some(edit) = self.redo.pop() {
            self.text
                .replace_range(edit.start..edit.start + edit.removed.len(), &edit.inserted);
            self.cursor = edit.after;
            self.column = None;
            self.reindex();
            self.undo.push_back(edit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_and_redo_preserve_a_multiline_utf8_selection() {
        let mut buffer = Buffer::new("țară\nșir\n".into());
        buffer.place(0, 3, false);
        buffer.place(1, 1, true);
        assert_eq!(buffer.selection_in(0), Some(3..5));
        assert!(buffer.insert("X"));
        assert_eq!(buffer.text(), "țarXir\n");
        buffer.undo();
        assert_eq!(buffer.text(), "țară\nșir\n");
        buffer.redo();
        assert_eq!(buffer.text(), "țarXir\n");
    }
}
