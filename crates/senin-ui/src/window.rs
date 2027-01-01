use std::io::{self, Write};

use senin_display::{Event, WindowAction};
use tiny_skia::{Paint, PathBuilder, PixmapMut, Stroke, Transform};

use crate::Area;

pub const HEADER_HEIGHT: f32 = 44.0;
pub const WINDOW_GUTTER: f32 = BUTTON_STEP * 3.0 + 10.0;
const ACTIONS: [WindowAction; 3] = [
    WindowAction::Close,
    WindowAction::Maximize,
    WindowAction::Minimize,
];
const RIGHT_INSET: f32 = 27.5;
const BUTTON_STEP: f32 = 35.0;
const BUTTON_HEIGHT: f32 = HEADER_HEIGHT;

#[derive(Default)]
pub struct WindowControls {
    dialog: bool,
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
    pub fn dialog() -> Self {
        Self {
            dialog: true,
            ..Self::default()
        }
    }

    fn actions(dialog: bool) -> &'static [WindowAction] {
        if dialog {
            &ACTIONS[..2]
        } else {
            &ACTIONS
        }
    }

    fn center(width: f32, index: usize) -> f32 {
        width - RIGHT_INSET - BUTTON_STEP * index as f32
    }

    /// Shared horizontal hit targets for native and server-decorated windows.
    pub fn button_at(width: f32, x: f32, dialog: bool) -> Option<WindowAction> {
        Self::actions(dialog)
            .iter()
            .copied()
            .enumerate()
            .find_map(|(i, action)| {
                let left = Self::center(width, i) - BUTTON_STEP * 0.5;
                (left..left + BUTTON_STEP).contains(&x).then_some(action)
            })
    }

    pub fn input(
        &mut self,
        stream: &mut impl Write,
        event: impl std::borrow::Borrow<Event>,
        title: Area,
        width: f32,
    ) -> io::Result<Option<bool>> {
        let dialog = self.dialog;
        let hit = |x: i32, y: i32| {
            (0..BUTTON_HEIGHT as i32)
                .contains(&y)
                .then(|| Self::button_at(width, x as f32, dialog))
                .flatten()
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
            Event::Button { x, y, pressed, .. } => {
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

    pub fn paint(&self, bytes: &mut [u8], width: u32, height: u32, mark: crate::Mark, light: bool) {
        let Some(mut target) = PixmapMut::from_bytes(bytes, width, height) else {
            return;
        };
        mark.draw(&mut target, 12., (HEADER_HEIGHT - 24.) / 2., 24.);
        self.paint_buttons(&mut target, BUTTON_HEIGHT / 2., light);
    }

    /// Paint native controls for clients that provide their own title and icon.
    pub fn paint_controls(&self, pixels: &mut crate::Pixmap, light: bool) {
        self.paint_buttons(&mut pixels.as_mut(), BUTTON_HEIGHT / 2., light);
    }

    /// Paint only the controls where the window manager reserves a title strip.
    pub fn paint_frame_buttons(
        target: &mut PixmapMut<'_>,
        focused: bool,
        hovered: Option<WindowAction>,
        pressed: Option<WindowAction>,
    ) {
        let y = (target.height() / 2) as f32;
        Self::for_frame(focused, hovered, pressed).paint_buttons(target, y, false);
    }

    /// Build controls for a compositor-drawn header using the native hit targets.
    pub fn for_frame(
        focused: bool,
        hovered: Option<WindowAction>,
        pressed: Option<WindowAction>,
    ) -> Self {
        Self {
            focused,
            hovered,
            pressed,
            ..Self::default()
        }
    }

    fn paint_buttons(&self, target: &mut PixmapMut<'_>, y: f32, light: bool) {
        let mut paint = Paint::default();
        let stroke = Stroke {
            width: 1.2,
            ..Stroke::default()
        };
        for (index, action) in Self::actions(self.dialog).iter().copied().enumerate() {
            let x = Self::center(target.width() as f32, index);
            let hovered = self.hovered == Some(action);
            let pressed = self.pressed == Some(action);
            if hovered {
                let color = match (action, pressed) {
                    (WindowAction::Close, false) => 0xb64056,
                    (WindowAction::Close, true) => 0x91364c,
                    (_, true) => 0x253246,
                    _ => crate::HOVER,
                };
                let area = Area::new(x - 16.5, y - 14., 33., 28.);
                if let Some(path) = crate::rounded_path(area, 9.) {
                    target.fill_path(
                        &path,
                        &crate::paint(color),
                        tiny_skia::FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
            }
            let ink = if hovered {
                245
            } else if light {
                if self.focused {
                    49
                } else {
                    86
                }
            } else if self.focused {
                220
            } else {
                181
            };
            paint.set_color_rgba8(ink, ink, ink, 255);
            let mut glyph = PathBuilder::new();
            match action {
                WindowAction::Close => {
                    glyph.move_to(x - 4.5, y - 4.5);
                    glyph.line_to(x + 4.5, y + 4.5);
                    glyph.move_to(x - 4.5, y + 4.5);
                    glyph.line_to(x + 4.5, y - 4.5);
                }
                WindowAction::Minimize => {
                    glyph.move_to(x - 5.0, y + 0.5);
                    glyph.line_to(x + 5.0, y + 0.5);
                }
                WindowAction::Maximize => {
                    glyph.push_rect(tiny_skia::Rect::from_xywh(x - 4.5, y - 4.5, 9.0, 9.0).unwrap())
                }
                WindowAction::Move => unreachable!(),
            }
            target.stroke_path(
                &glyph.finish().unwrap(),
                &paint,
                &stroke,
                Transform::identity(),
                None,
            );
        }
        // The compositor draws the outline from the current window shape.
    }
}
