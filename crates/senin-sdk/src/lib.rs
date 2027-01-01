//! Build standalone SeninOS applications using the native Senin display protocol.
//!
//! ```no_run
//! fn main() -> senin_sdk::Result {
//!     senin_sdk::run("org.example.Counter", "Counter", 0, |count, ui| {
//!         ui.heading(format!("Count: {count}"));
//!         ui.button("Add one", |n| *n += 1);
//!     })
//! }
//! ```
mod native;
pub use senin_display::{Key, Modifiers, NamedKey};
#[cfg(feature = "tray")]
pub mod tray;
pub use senin_ui::{Area, Canvas, Fonts, Pixmap, HEADER_HEIGHT};
use senin_ui::{HOVER, MUTED, SELECT, TEAL, TEXT, WELL};

pub type Result = std::result::Result<(), Box<dyn std::error::Error>>;

/// Run one window. The view describes the current state and may be rebuilt
/// on resize. Make state changes in button callbacks, never during layout.
pub fn run<S>(id: &str, title: &str, state: S, view: impl Fn(&S, &mut Ui<S>)) -> Result {
    if id.is_empty() || id.contains('\0') || title.contains('\0') {
        return Err("invalid app ID or window title".into());
    }
    native::run(title, state, view)
}

type Painter = dyn Fn(&mut Canvas, Option<usize>, Option<usize>, Option<usize>);
type Scroll<S> = dyn Fn(&mut S, i32);
type Action<S> = Box<dyn Fn(&mut S)>;

/// A vertical layout. Each control takes the available width.
pub struct Ui<S> {
    items: Vec<Item>,
    actions: Vec<Action<S>>,
    y: f32,
    width: f32,
    height: f32,
    panel: bool,
    keyboard: Option<fn(&mut S, Key, Modifiers) -> bool>,
    paint: Option<Box<Painter>>,
    wheel: Option<Box<Scroll<S>>>,
    refresh: Option<fn(&mut S) -> bool>,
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
            y: senin_ui::HEADER_HEIGHT + 20.,
            width: width as f32,
            height: 0.,
            panel: false,
            keyboard: None,
            paint: None,
            wheel: None,
            refresh: None,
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

    // Action indices are local to one layout. Never transfer focus to a
    // different control just because it inherited the same index.
    fn focus_after(&self, old: &Self, index: usize) -> Option<usize> {
        let prev = old
            .items
            .iter()
            .find(|item| matches!(item.kind, Kind::Button(i) if i == index))?;
        let mut matches = self.items.iter().filter_map(|item| match item.kind {
            Kind::Button(i) if item.text == prev.text => Some(i),
            _ => None,
        });
        if let Some(i) = matches.next() {
            return matches.next().is_none().then_some(i);
        }
        // A single standard button may update its caption, e.g. a counter.
        (old.paint.is_none()
            && self.paint.is_none()
            && old.actions.len() == 1
            && self.actions.len() == 1)
            .then_some(0)
    }

    fn hit(&self, point: (f32, f32)) -> Option<usize> {
        self.items.iter().find_map(|item| match item.kind {
            Kind::Button(i) if item.area.contains(point) => Some(i),
            _ => None,
        })
    }

    fn draw(&self, canvas: &mut Canvas<'_>, input: &Input) {
        if let Some(draw) = &self.paint {
            draw(canvas, input.hover, input.pressed, input.focus);
            return;
        }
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

impl<S> Ui<S> {
    /// Top inset reserved for the window controls. Panels have no title bar.
    pub fn header_height(&self) -> f32 {
        if self.panel {
            0.
        } else {
            HEADER_HEIGHT
        }
    }
    fn layout(w: u32, h: u32, panel: bool) -> Self {
        let mut ui = Self::new(w);
        ui.panel = panel;
        ui.height = h as f32;
        ui.y = ui.header_height() + 20.;
        ui
    }
    pub fn size(&self) -> (f32, f32) {
        (self.width, self.height)
    }
    /// Handle a key before default navigation. Return true to consume it and rebuild the view.
    pub fn on_key(&mut self, handler: fn(&mut S, Key, Modifiers) -> bool) {
        self.keyboard = Some(handler);
    }
    pub fn scroll(&mut self, f: impl Fn(&mut S, i32) + 'static) {
        self.wheel = Some(Box::new(f));
    }
    /// Check for changes once per second while the pointer is released. Return true to redraw.
    pub fn watch(&mut self, refresh: fn(&mut S) -> bool) {
        self.refresh = Some(refresh);
    }
    /// Replace widget drawing. Input indices are hover, pressed and focus.
    pub fn paint(
        &mut self,
        p: impl Fn(&mut Canvas, Option<usize>, Option<usize>, Option<usize>) + 'static,
    ) {
        self.paint = Some(Box::new(p));
    }
    /// Register an accessible action rectangle for a custom painter.
    pub fn target(&mut self, a: Area, text: &str, action: impl Fn(&mut S) + 'static) -> usize {
        let i = self.actions.len();
        self.items.push(Item {
            area: a,
            text: text.to_owned(),
            kind: Kind::Button(i),
        });
        self.actions.push(Box::new(action));
        i
    }
    /// Render a view without a display connection, for layout tests.
    pub fn preview(w: u32, h: u32, app: &S, view: impl Fn(&S, &mut Self)) -> Pixmap {
        let mut ui = Self::new(w);
        ui.height = h as f32;
        view(app, &mut ui);
        let fonts = Fonts::load().unwrap();
        let mut c = Canvas::new(Pixmap::new(w, h).unwrap(), 1., &fonts);
        ui.draw(&mut c, &Input::default());
        c.pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn focus_tracks_a_tab_when_controls_before_it_change() {
        let layout = |names: &[&str]| {
            let mut ui = Ui::<()>::new(410);
            for name in names {
                ui.button(*name, |_| {});
            }
            ui
        };
        let home = layout(&["Plan", "Today", "Awards", "Journal"]);
        let awards = layout(&["Today", "Awards", "Journal"]);
        assert_eq!(awards.focus_after(&home, 2), Some(1));
        assert_eq!(home.focus_after(&awards, 1), Some(2));
        assert_eq!(awards.focus_after(&home, 0), None);
        assert_eq!(layout(&["Awards", "Awards"]).focus_after(&home, 2), None);
    }
    #[test]
    fn click_requires_release_on_same_button() {
        let mut ui = Ui::new(320);
        ui.heading("Title");
        ui.button("Add", |n: &mut i32| *n += 1);
        let mut input = Input::default();
        for e in [
            Event::Motion(30., 120.),
            Event::Down,
            Event::Leave,
            Event::Up,
            Event::Motion(30., 120.),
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
