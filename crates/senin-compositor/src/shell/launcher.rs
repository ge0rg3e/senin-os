use super::{Action, COLUMNS};
use senin_display::{Key, NamedKey};

#[derive(Default)]
pub(super) struct Launcher {
    pub open: bool,
    pub all: bool,
    pub power_menu: bool,
    pub navigating: bool,
    pub query: String,
    pub selected: usize,
    pub offset: usize,
}

impl Launcher {
    pub fn close(&mut self) {
        *self = Self::default();
    }

    pub fn fit(&mut self, count: usize, visible: usize) {
        self.selected = self.selected.min(count.saturating_sub(1));
        if visible == 0 {
            self.offset = 0;
            return;
        }
        let max_offset = count.div_ceil(COLUMNS).saturating_sub(visible / COLUMNS) * COLUMNS;
        self.offset = self.offset.min(max_offset);
        let row_start = self.selected / COLUMNS * COLUMNS;
        if row_start < self.offset {
            self.offset = row_start;
        }
        if row_start >= self.offset + visible {
            self.offset = row_start + COLUMNS - visible;
        }
    }

    pub fn key(
        &mut self,
        key: Key,
        matches: &[Action],
        visible: usize,
        allow_text: bool,
    ) -> Option<Action> {
        match key {
            Key::Named(NamedKey::Escape) => self.close(),
            Key::Named(NamedKey::Up) => self.selected = self.selected.saturating_sub(COLUMNS),
            Key::Named(NamedKey::Down) => self.selected += COLUMNS,
            Key::Named(NamedKey::Left) => self.selected = self.selected.saturating_sub(1),
            Key::Named(NamedKey::Right) => self.selected += 1,
            Key::Named(NamedKey::Enter) => return matches.get(self.selected).cloned(),
            Key::Named(NamedKey::Backspace) if allow_text => {
                self.query.pop();
                self.selected = 0;
            }
            Key::Text(ch) if allow_text && self.query.chars().count() < 48 => {
                self.query.push(ch);
                self.selected = 0;
            }
            _ => {}
        }
        self.fit(matches.len(), visible);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_stays_visible_when_scrolling_or_filtering() {
        let mut launcher = Launcher {
            selected: 8,
            ..Launcher::default()
        };
        launcher.fit(10, 6);
        assert_eq!((launcher.selected, launcher.offset), (8, 3));
        launcher.fit(2, 6);
        assert_eq!((launcher.selected, launcher.offset), (1, 0));
        launcher.fit(0, 6);
        assert_eq!((launcher.selected, launcher.offset), (0, 0));
    }
}
