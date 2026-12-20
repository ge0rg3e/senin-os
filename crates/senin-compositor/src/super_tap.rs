use std::collections::HashSet;

/// Wait for release so Super shortcuts never open Start.
#[derive(Default)]
pub(crate) struct SuperTap {
    held: HashSet<u32>,
    candidate: Option<u32>,
}

impl SuperTap {
    pub fn press(&mut self, code: u32, symbol: u32) {
        if self.held.insert(code) {
            self.candidate =
                (self.held.len() == 1 && matches!(symbol, 0xffeb | 0xffec)).then_some(code);
        }
    }

    pub fn release(&mut self, code: u32) -> bool {
        self.held.remove(&code);
        if self.candidate == Some(code) {
            self.cancel();
            return true;
        }
        false
    }

    pub fn cancel(&mut self) {
        self.candidate = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn either_super_key_toggles_once_on_release() {
        let mut tap = SuperTap::default();
        for symbol in [0xffeb, 0xffec] {
            tap.press(1, symbol);
            tap.press(1, symbol);
            assert!(tap.release(1));
            assert!(!tap.release(1));
        }
    }

    #[test]
    fn chords_and_clicks_cancel_the_tap() {
        let mut tap = SuperTap::default();
        for keys in [[0xffeb, 0xffe3], [0xffe3, 0xffeb], [0xffeb, 0xffec]] {
            tap.press(1, keys[0]);
            tap.press(2, keys[1]);
            assert!(!tap.release(2));
            assert!(!tap.release(1));
        }
        tap.press(1, 0xffeb);
        tap.cancel();
        assert!(!tap.release(1));
    }
}
