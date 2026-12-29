use senin_display::{Key, Modifiers, NamedKey};
use std::collections::VecDeque;

/// Last visited pages on each side of the current application view.
pub struct Navigation<T> {
    back: VecDeque<T>,
    forward: VecDeque<T>,
}

impl<T> Default for Navigation<T> {
    fn default() -> Self {
        Self {
            back: VecDeque::new(),
            forward: VecDeque::new(),
        }
    }
}

impl<T> Navigation<T> {
    pub fn leaving(&mut self, current: T) {
        if self.back.len() == 100 {
            self.back.pop_front();
        }
        self.back.push_back(current);
        self.forward.clear();
    }

    pub fn go(&mut self, forward: bool, current: T) -> Option<T> {
        let (from, to) = if forward {
            (&mut self.forward, &mut self.back)
        } else {
            (&mut self.back, &mut self.forward)
        };
        let page = from.pop_back()?;
        to.push_back(current);
        Some(page)
    }
}

/// Native keyboard shortcuts also used by the mouse side buttons.
pub fn navigation_direction(key: Key, mods: Modifiers) -> Option<bool> {
    if !mods.alt || mods.ctrl || mods.logo || mods.shift {
        return None;
    }
    match key {
        Key::Named(NamedKey::Left) => Some(false),
        Key::Named(NamedKey::Right) => Some(true),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn revisiting_and_branching() {
        let mut pages = Navigation::default();
        assert_eq!(pages.go(false, 1), None);
        pages.leaving(1);
        pages.leaving(2);
        assert_eq!(pages.go(false, 3), Some(2));
        assert_eq!(pages.go(false, 2), Some(1));
        assert_eq!(pages.go(true, 1), Some(2));
        pages.leaving(2);
        assert_eq!(pages.go(true, 4), None);
        assert_eq!(pages.go(false, 4), Some(2));
    }
}
