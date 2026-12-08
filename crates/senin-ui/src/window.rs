use std::io::{self, Write};

use senin_display::{Event, WindowAction};
use tiny_skia::{Color, Paint, PathBuilder, PixmapMut, Stroke, Transform};

use crate::Area;

pub const HEADER_HEIGHT: f32 = 44.0;
pub const WINDOW_GUTTER: f32 = 96.0;
const ACTIONS: [WindowAction; 3] = [
    WindowAction::Close,
    WindowAction::Maximize,
    WindowAction::Minimize,
];
const RIGHT_INSET: f32 = 20.0;
const BUTTON_STEP: f32 = 25.0;

fn button_center(width: f32, index: usize) -> f32 {
    width - RIGHT_INSET - BUTTON_STEP * index as f32
}

#[derive(Default)]
pub struct WindowControls {
    hovered: Option<WindowAction>,
    pressed: Option<WindowAction>,
    focused: bool,
    dragging: bool,
    state: Option<Click>,
}

struct Click {
    position: (i32, i32),
    when: std::time::Instant,
}

impl WindowControls {
    pub fn input(
        &mut self,
        stream: &mut impl Write,
        event: impl std::borrow::Borrow<Event>,
        title: Area,
        width: f32,
    ) -> io::Result<Option<bool>> {
        let hit = |x: i32, y: i32| {
            ACTIONS
                .iter()
                .copied()
                .enumerate()
                .find_map(|(index, action)| {
                    let area = Area::new(
                        button_center(width, index) - BUTTON_STEP * 0.5,
                        7.0,
                        BUTTON_STEP,
                        30.0,
                    );
                    area.contains((x as f32, y as f32)).then_some(action)
                })
        };
        Ok(match *event.borrow() {
            Event::Focus(focused) => {
                self.focused = focused;
                if !focused {
                    self.pressed = None;
                    self.hovered = None;
                    self.dragging = false;
                }
                None
            }
            Event::Motion { x, y } => {
                let hovered = hit(x, y);
                let changed = self.hovered != hovered;
                self.hovered = hovered;
                changed.then_some(true)
            }
            Event::Button { x, y, pressed } => {
                if pressed {
                    self.dragging = false;
                    if let Some(action) = hit(x, y) {
                        self.pressed = Some(action);
                        self.hovered = Some(action);
                        self.state = None;
                        Some(true)
                    } else if title.contains((x as f32, y as f32)) {
                        let double = self.state.take().is_some_and(|last| {
                            last.when.elapsed() < std::time::Duration::from_millis(380)
                                && last.position.0.abs_diff(x) <= 6
                                && last.position.1.abs_diff(y) <= 6
                        });
                        if double {
                            senin_display::window_action(stream, WindowAction::Maximize)?;
                        } else {
                            self.state = Some(Click {
                                position: (x, y),
                                when: std::time::Instant::now(),
                            });
                            senin_display::window_action(stream, WindowAction::Move)?;
                        }
                        self.dragging = true;
                        Some(false)
                    } else {
                        self.state = None;
                        None
                    }
                } else if let Some(action) = self.pressed.take() {
                    self.hovered = hit(x, y);
                    if self.hovered == Some(action) {
                        senin_display::window_action(stream, action)?;
                    }
                    Some(true)
                } else if std::mem::take(&mut self.dragging) {
                    Some(false)
                } else {
                    None
                }
            }
            _ => None,
        })
    }

    pub fn paint(&self, bytes: &mut [u8], width: u32, height: u32) {
        let Some(mut target) = PixmapMut::from_bytes(bytes, width, height) else {
            return;
        };
        let colors = [(230, 131, 118), (128, 198, 171), (227, 183, 109)];
        for (index, ((r, g, b), action)) in colors.into_iter().zip(ACTIONS).enumerate() {
            let x = button_center(width as f32, index);
            let y = HEADER_HEIGHT * 0.5;
            let hovered = self.hovered == Some(action);
            let pressed = self.pressed == Some(action) && hovered;
            let radius = if pressed { 6.0 } else { 6.8 };
            let mut paint = Paint::default();
            let rgb = if self.focused || hovered {
                (r, g, b)
            } else {
                (104, 112, 124)
            };
            paint.set_color_rgba8(rgb.0, rgb.1, rgb.2, 255);
            let dot = PathBuilder::from_circle(x, y, radius).expect("positive radius");
            target.fill_path(
                &dot,
                &paint,
                tiny_skia::FillRule::Winding,
                Transform::identity(),
                None,
            );
            if hovered || pressed {
                paint.set_color(Color::from_rgba8(32, 39, 45, 255));
                let mut glyph = PathBuilder::new();
                let mut line = |x1, y1, x2, y2| {
                    glyph.move_to(x + x1, y + y1);
                    glyph.line_to(x + x2, y + y2);
                };
                match action {
                    WindowAction::Close => {
                        line(-2.2, -2.2, 2.2, 2.2);
                        line(-2.2, 2.2, 2.2, -2.2);
                    }
                    WindowAction::Minimize => line(-2.8, 0.0, 2.8, 0.0),
                    WindowAction::Maximize => {
                        line(-2.5, 0.0, 2.5, 0.0);
                        line(0.0, -2.5, 0.0, 2.5);
                    }
                    WindowAction::Move => unreachable!(),
                }
                let stroke = Stroke {
                    width: 1.25,
                    line_cap: tiny_skia::LineCap::Round,
                    ..Stroke::default()
                };
                target.stroke_path(
                    &glyph.finish().expect("control glyph"),
                    &paint,
                    &stroke,
                    Transform::identity(),
                    None,
                );
            }
        }
    }
}
