use super::{Action, COLUMNS};
use senin_display::{Key, NamedKey};

#[derive(Default)]
pub(super) struct Launcher {
    pub open: bool,
    pub all: bool,
    pub power_menu: bool,
    pub navigating: bool,
    pub query: String,
    pub field: senin_ui::TextInput,
    pub selected: usize,
    pub offset: usize,
    pub list_offset: usize,
    pub pin_page: usize,
}

impl Launcher {
    pub fn new() -> Self {
        Self {
            field: senin_ui::TextInput::chars(48),
            ..Self::default()
        }
    }

    pub fn close(&mut self) {
        *self = Self::new();
    }

    pub const LIST_ROWS: usize = 6;

    pub fn scroll_list(&mut self, count: usize, down: bool) {
        self.list_offset = self
            .list_offset
            .saturating_add_signed(if down { 1 } else { -1 })
            .min(count.saturating_sub(Self::LIST_ROWS));
        self.selected = self
            .selected
            .clamp(self.list_offset, self.list_offset + Self::LIST_ROWS - 1)
            .min(count.saturating_sub(1));
        self.navigating = false;
    }

    pub fn fit(&mut self, count: usize, visible: usize) {
        self.selected = self.selected.min(count.saturating_sub(1));
        self.list_offset = self
            .list_offset
            .min(count.saturating_sub(Self::LIST_ROWS))
            .clamp(
                self.selected.saturating_sub(Self::LIST_ROWS - 1),
                self.selected,
            );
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
        mods: senin_display::Modifiers,
    ) -> Option<Action> {
        match key {
            Key::Named(NamedKey::Escape) => self.close(),
            Key::Named(NamedKey::Up) => self.selected = self.selected.saturating_sub(COLUMNS),
            Key::Named(NamedKey::Down) => self.selected += COLUMNS,
            Key::Named(NamedKey::Left) => self.selected = self.selected.saturating_sub(1),
            Key::Named(NamedKey::Right) => self.selected += 1,
            Key::Named(NamedKey::Enter) => return matches.get(self.selected).cloned(),
            _ => {
                if self.field.edit(&mut self.query, key, mods) {
                    self.selected = 0;
                }
            }
        }
        self.fit(matches.len(), visible);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_scrolls_on_first_tick_and_follows_keyboard_and_search() {
        let mut launcher = Launcher::default();
        launcher.scroll_list(9, true);
        launcher.fit(9, 6);
        assert_eq!((launcher.list_offset, launcher.selected), (1, 1));
        launcher.selected = 8;
        launcher.fit(9, 6);
        assert_eq!(launcher.list_offset, 3);
        launcher.scroll_list(9, false);
        assert_eq!((launcher.list_offset, launcher.selected), (2, 7));
        launcher.fit(0, 6);
        assert_eq!((launcher.list_offset, launcher.selected), (0, 0));
    }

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
