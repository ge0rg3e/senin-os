//! Build standalone SeninOS applications using Wayland and Senin widgets.
//!
//! ```no_run
//! fn main() -> senin_sdk::Result {
//!     senin_sdk::run("org.example.Counter", "Counter", 0, |count, ui| {
//!         ui.heading(format!("Count: {count}"));
//!         ui.button("Add one", |n| *n += 1);
//!     })
//! }
//! ```
mod wayland;
use senin_ui::{Area, Canvas, Fonts, Pixmap, BG, HOVER, MUTED, SELECT, TEAL, TEXT, WELL};

pub type Result = std::result::Result<(), Box<dyn std::error::Error>>;

/// Run one window. The view describes the current state and may be rebuilt
/// on resize. Make state changes in button callbacks, never during layout.
pub fn run<S>(id: &str, title: &str, state: S, view: impl Fn(&S, &mut Ui<S>)) -> Result {
    if id.is_empty() || id.contains('\0') || title.contains('\0') {
        return Err("invalid app ID or window title".into());
    }
    wayland::run(id, title, state, view)
}

type Action<S> = Box<dyn Fn(&mut S)>;

/// A vertical layout. Each control takes the available width.
pub struct Ui<S> {
    items: Vec<Item>,
    actions: Vec<Action<S>>,
    y: f32,
    width: f32,
}

struct Item {
    area: Area,
    text: String,
    kind: Kind,
}
enum Kind {
    Heading,
    Label,
    Button(usize),
}

impl<S> Ui<S> {
    fn new(width: u32) -> Self {
        Self {
            items: vec![],
            actions: vec![],
            y: 20.,
            width: width as f32,
        }
    }

    fn push(&mut self, text: String, kind: Kind, height: f32) {
        let area = Area::new(24., self.y, (self.width - 48.).max(0.), height);
        self.items.push(Item { area, text, kind });
        self.y += height + 10.;
    }

    pub fn heading(&mut self, text: impl Into<String>) {
        self.push(text.into(), Kind::Heading, 36.);
    }

    pub fn label(&mut self, text: impl Into<String>) {
        self.push(text.into(), Kind::Label, 24.);
    }

    /// The callback may own captured values. Use `move` for local data.
    pub fn button(&mut self, text: impl Into<String>, action: impl Fn(&mut S) + 'static) {
        self.push(text.into(), Kind::Button(self.actions.len()), 40.);
        self.actions.push(Box::new(action));
    }

    fn hit(&self, point: (f32, f32)) -> Option<usize> {
        self.items.iter().find_map(|item| match item.kind {
            Kind::Button(i) if item.area.contains(point) => Some(i),
            _ => None,
        })
    }

    fn draw(&self, pixels: Pixmap, fonts: &Fonts, input: &Input) -> Pixmap {
        let area = Area::new(0., 0., pixels.width() as f32, pixels.height() as f32);
        let mut canvas = Canvas::new(pixels, 1., fonts);
        canvas.fill(area, 0., BG);
        for Item { area, text, kind } in &self.items {
            match kind {
                Kind::Heading => canvas.text(*area, text, 21., TEXT, true, false),
                Kind::Label => canvas.text(*area, text, 14., MUTED, false, false),
                Kind::Button(i) => {
                    let color = if input.hover == Some(*i) {
                        if input.pressed == Some(*i) {
                            SELECT
                        } else {
                            HOVER
                        }
                    } else {
                        WELL
                    };
                    canvas.fill(*area, 9., color);
                    if input.focus == Some(*i) {
                        canvas.outline_alpha(*area, 9., TEAL, 255);
                    }
                    canvas.text(area.inset(6.), text, 14., TEXT, true, true);
                }
            }
        }
        canvas.pixels
    }
}

#[derive(Default, PartialEq, Clone, Copy)]
struct Input {
    hover: Option<usize>,
    pressed: Option<usize>,
    focus: Option<usize>,
}

enum Event {
    Motion(f32, f32),
    Leave,
    Down,
    Up,
    Next(bool),
    Activate,
    Blur,
}

impl Input {
    fn handle<S>(&mut self, event: Event, ui: &Ui<S>) -> Option<usize> {
        let n = ui.actions.len();
        match event {
            Event::Motion(x, y) => self.hover = ui.hit((x, y)),
            Event::Leave => {
                self.hover = None;
                self.pressed = None;
            }
            Event::Down => {
                self.pressed = self.hover;
                self.focus = self.hover;
            }
            Event::Up => return self.pressed.take().filter(|i| Some(*i) == self.hover),
            Event::Next(back) if n > 0 => {
                self.focus = Some(match (back, self.focus) {
                    (true, Some(i)) => (i + n - 1) % n,
                    (true, None) => n - 1,
                    (false, Some(i)) => (i + 1) % n,
                    (false, None) => 0,
                })
            }
            Event::Activate => return self.focus,
            Event::Blur => *self = Self::default(),
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn click_requires_release_on_same_button() {
        let mut ui = Ui::new(320);
        ui.heading("Title");
        ui.button("Add", |n: &mut i32| *n += 1);
        let mut input = Input::default();
        for e in [
            Event::Motion(30., 75.),
            Event::Down,
            Event::Leave,
            Event::Up,
            Event::Motion(30., 75.),
            Event::Down,
        ] {
            assert_eq!(input.handle(e, &ui), None);
        }
        let mut value = 0;
        ui.actions[input.handle(Event::Up, &ui).unwrap()](&mut value);
        assert_eq!(value, 1);
        assert_eq!(input.handle(Event::Up, &ui), None);
    }
    #[test]
    fn keyboard_wraps_and_blur_clears_focus() {
        let mut ui = Ui::<()>::new(300);
        let mut input = Input::default();
        input.handle(Event::Next(true), &ui);
        assert_eq!(input.focus, None);
        ui.button("A", |_| {});
        ui.button("B", |_| {});
        input.handle(Event::Next(true), &ui);
        assert_eq!(input.handle(Event::Activate, &ui), Some(1));
        input.handle(Event::Next(false), &ui);
        assert_eq!(input.handle(Event::Activate, &ui), Some(0));
        input.handle(Event::Blur, &ui);
        assert_eq!(input.handle(Event::Activate, &ui), None);
    }
}
