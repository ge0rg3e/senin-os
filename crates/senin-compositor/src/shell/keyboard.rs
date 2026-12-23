use super::{rounded, Action, Image, Key, NamedKey, Panel, Rectangle, Shell, Size};

#[derive(Default)]
pub(super) struct Keyboard {
    open: bool,
    shift: bool,
    pub(super) image: Option<Image>,
}

const ROWS: [&str; 5] = [
    "1234567890-=",
    "qwertyuiop[]",
    "asdfghjkl;'B",
    "S\\zxcvbnm,./",
    "HC    TLRUEX",
];
const SHIFT: [&str; 5] = [
    "!@#$%^&*()_+",
    "QWERTYUIOP{}",
    "ASDFGHJKL:\"B",
    "S|ZXCVBNM<>?",
    "HC    TLRUEX",
];
const ROW: i32 = 42;

fn keys(size: Size) -> impl Iterator<Item = (usize, Rectangle)> {
    let step = (size.w - 16) / 12;
    (0..60).filter_map(move |index| {
        let span = match index {
            50 => 4,
            51..=53 => return None,
            _ => 1,
        };
        let x = 10 + (index as i32 % 12) * step;
        let y = 10 + (index as i32 / 12) * ROW;
        Some((
            index,
            Rectangle::new((x, y).into(), (step * span - 4, ROW - 4).into()),
        ))
    })
}

impl Keyboard {
    pub(super) fn bounds(&self, output: Size) -> Option<Rectangle> {
        if !self.open || output.w < 384 || output.h < 320 {
            return None;
        }
        let width = (output.w - 32).min(768) / 12 * 12 + 16;
        Some(Rectangle::new(
            ((output.w - width) / 2, output.h - 304).into(),
            (width, ROW * 5 + 16).into(),
        ))
    }
    pub(super) fn panel(&self, size: Size) -> Option<Panel<'_>> {
        Some(Panel {
            bounds: self.bounds(size)?,
            image: self.image.as_ref()?,
            slide_y: 0,
            opacity: 255,
        })
    }
    pub(super) fn hit(&self, bounds: Rectangle, point: super::Point<f64>) -> Option<Action> {
        keys(bounds.size)
            .find(|(_, key)| key.to_f64().contains(point - bounds.loc.to_f64()))
            .map(|(i, _)| Action::Keyboard(i))
    }
    fn character(&self, i: usize) -> char {
        let rows = if self.shift { SHIFT } else { ROWS };
        rows[i / 12].as_bytes()[i % 12] as char
    }
    pub(super) fn activate(&mut self, i: usize) -> Option<Action> {
        self.image = None;
        let key = match i {
            36 => {
                self.shift = !self.shift;
                return None;
            }
            59 => {
                self.toggle();
                return None;
            }
            35 => Key::Named(NamedKey::Backspace),
            48 => Key::Named(NamedKey::Home),
            49 => Key::Named(NamedKey::Escape),
            54 => Key::Named(NamedKey::Tab),
            55 => Key::Named(NamedKey::Left),
            56 => Key::Named(NamedKey::Right),
            57 => Key::Named(NamedKey::Up),
            58 => Key::Named(NamedKey::Enter),
            _ => Key::Text(self.character(i)),
        };
        Some(Action::Type(key, std::mem::take(&mut self.shift)))
    }
    pub(super) fn toggle(&mut self) {
        self.open = !self.open;
        self.shift = false;
        self.image = None;
    }
}

impl Shell {
    pub(super) fn draw_keyboard(&mut self, output: Size) {
        let Some(bounds) = self.keyboard.bounds(output) else {
            return;
        };
        let size = bounds.size;
        if self
            .keyboard
            .image
            .as_ref()
            .is_some_and(|img| img.size == size)
        {
            return;
        }
        let mut pixels = self.glass(size);
        for (i, key) in keys(size) {
            let label = match i {
                35 => "Back",
                36 => "Shift",
                48 => "Home",
                49 => "Esc",
                50 => "Space",
                54 => "Tab",
                55 => "<",
                56 => ">",
                57 => "Up",
                58 => "Enter",
                59 => "Hide",
                _ => &self.keyboard.character(i).to_string(),
            };
            let action = Some(Action::Keyboard(i));
            let color = if self.pressed == action || (i == 36 && self.keyboard.shift) {
                self.accent()
            } else if self.hover == action {
                self.dock_material([93, 100, 117, 255])
            } else {
                self.dock_material([61, 65, 76, 250])
            };
            rounded(&mut pixels, size.w, key, 9, color);
            self.draw_label(&mut pixels, size.w, key, label, true);
        }
        self.keyboard.image = Some(Image::new(size, pixels));
    }
}
