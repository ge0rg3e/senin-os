use fontdue::Font;
use senin_display::{Event, MAX_HEIGHT, MAX_WIDTH};

use crate::{
    geometry::{Point, Rectangle, Size},
    peer::Peer,
    render::{Canvas, Scene},
    shell::App,
};

pub(crate) type WindowId = u64;

const TITLE_HEIGHT: i32 = 34;
const BORDER: i32 = 5;
const BUTTON_WIDTH: i32 = 36;
const MIN_WIDTH: i32 = 376;
const MIN_HEIGHT: i32 = 285;
pub(crate) const CLIENT_RADIUS: i32 = 12;

pub(crate) fn window_regions(bounds: Rectangle, radius: i32) -> Vec<Rectangle> {
    let radius = radius.min(bounds.size.w / 2).min(bounds.size.h / 2);
    let mut regions = Vec::with_capacity((2 * radius + 1) as usize);
    let mut row = 0;
    while row < radius {
        let inset = corner_inset(radius, row);
        let mut end = row + 1;
        while end < radius && corner_inset(radius, end) == inset {
            end += 1;
        }
        let strip = |y| {
            Rectangle::new(
                bounds.loc + (inset, y).into(),
                (bounds.size.w - inset * 2, end - row).into(),
            )
        };
        regions.push(strip(row));
        regions.push(strip(bounds.size.h - end));
        row = end;
    }
    if bounds.size.h > 2 * radius {
        regions.push(Rectangle::new(
            bounds.loc + (0, radius).into(),
            (bounds.size.w, bounds.size.h - radius * 2).into(),
        ));
    }
    regions
}

fn corner_inset(radius: i32, row: i32) -> i32 {
    let dy = f64::from(radius - row) - 0.5;
    let dx = (f64::from(radius * radius) - dy * dy).sqrt();
    (f64::from(radius) - dx).round() as i32
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Floating,
    Maximized,
    Fullscreen,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Control {
    Minimize,
    Maximize,
    Close,
}

impl Control {
    const ALL: [Self; 3] = [Self::Close, Self::Maximize, Self::Minimize];
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Edges {
    left: bool,
    right: bool,
    top: bool,
    bottom: bool,
}

impl Edges {
    pub fn resize(self, mut rect: Rectangle, delta: Point) -> Rectangle {
        let horizontal = if self.left {
            -delta.x
        } else if self.right {
            delta.x
        } else {
            0
        };
        let vertical = if self.top {
            -delta.y
        } else if self.bottom {
            delta.y
        } else {
            0
        };
        let w = (rect.size.w + horizontal).clamp(MIN_WIDTH.min(rect.size.w), MAX_WIDTH as i32);
        let h = (rect.size.h + vertical).clamp(MIN_HEIGHT.min(rect.size.h), MAX_HEIGHT as i32);
        if self.left {
            rect.loc.x += rect.size.w - w;
        }
        if self.top {
            rect.loc.y += rect.size.h - h;
        }
        rect.size = (w, h).into();
        rect
    }
}

pub(crate) enum Hit {
    Resize(Edges),
    Title,
    Chrome(Control),
    Contents,
}

pub(crate) struct Window {
    pub id: WindowId,
    pub peer: Peer,
    pub floating: Rectangle,
    pub bounds: Rectangle,
    pub mode: Mode,
    pub fullscreen_from: Mode,
    pub minimized: bool,
}

fn fit_position(bounds: Rectangle, work: Rectangle) -> Point {
    let max_x = work.loc.x + (work.size.w - bounds.size.w).max(0);
    let max_y = work.loc.y + (work.size.h - bounds.size.h).max(0);
    (
        bounds.loc.x.clamp(work.loc.x, max_x),
        bounds.loc.y.clamp(work.loc.y, max_y),
    )
        .into()
}

impl Window {
    pub fn new(id: WindowId, peer: Peer, work: Rectangle) -> Self {
        let usable = work.size;
        let w = (usable.w - 24).clamp(1, 900);
        let ideal_height = if peer.app == Some(App::Settings) {
            710
        } else {
            620
        };
        let h = (usable.h - 24).clamp(1, ideal_height);
        let offset = ((id - 1) % 6) as i32 * 24;
        let x = (((usable.w - w) * 3 / 5 + offset).min(usable.w - w)).max(0);
        let y = (((usable.h - h) / 3 + offset).min(usable.h - h)).max(0);
        let bounds = Rectangle::new(work.loc + (x, y).into(), (w, h).into());
        Self {
            id,
            peer,
            floating: bounds,
            bounds,
            mode: Mode::Floating,
            fullscreen_from: Mode::Floating,
            minimized: false,
        }
    }

    pub fn visible(&self) -> bool {
        self.peer.frame.is_some() && !self.minimized
    }

    pub fn radius(&self) -> i32 {
        if self.peer.decorated && self.mode == Mode::Floating {
            CLIENT_RADIUS
                .min(self.bounds.size.w / 2)
                .min(self.bounds.size.h / 2)
        } else {
            0
        }
    }

    pub fn contains(&self, point: Point) -> bool {
        if !self.bounds.contains(point) {
            return false;
        }
        let local = point - self.bounds.loc;
        let row = local.y.min(self.bounds.size.h - local.y - 1);
        let radius = self.radius();
        if row >= radius {
            return true;
        }
        let inset = corner_inset(radius, row);
        local.x >= inset && local.x < self.bounds.size.w - inset
    }

    pub fn fit_output(&mut self, output: Size, work: Rectangle) {
        self.arrange(output, work);
        // Keep the requested floating position so reverting a preview restores it.
        if self.mode == Mode::Floating {
            self.bounds.loc = fit_position(self.bounds, work);
        }
    }

    pub fn arrange(&mut self, output: Size, work: Rectangle) {
        let usable = work.size;
        self.bounds = match self.mode {
            Mode::Floating => {
                let size = (
                    self.floating.size.w.min(usable.w),
                    self.floating.size.h.min(usable.h),
                )
                    .into();
                let (x, y) = (self.floating.loc.x, self.floating.loc.y);
                Rectangle::new(
                    (
                        x.clamp((45 - self.floating.size.w).min(0), (usable.w - 45).max(0)),
                        y.clamp(work.loc.y, work.loc.y + (usable.h - TITLE_HEIGHT).max(0)),
                    )
                        .into(),
                    size,
                )
            }
            Mode::Maximized | Mode::Fullscreen => Rectangle::from_size(output),
        };
        if self.peer.config.is_some() {
            self.peer.configure(self.content().size);
        }
    }

    pub fn content(&self) -> Rectangle {
        self.content_at(self.bounds)
    }

    fn content_at(&self, bounds: Rectangle) -> Rectangle {
        if self.mode == Mode::Fullscreen || self.peer.decorated {
            return bounds;
        }
        Rectangle::new(
            bounds.loc + (BORDER, TITLE_HEIGHT).into(),
            (
                (bounds.size.w - BORDER * 2).max(1),
                (bounds.size.h - TITLE_HEIGHT - BORDER).max(1),
            )
                .into(),
        )
    }

    pub fn hit(&self, point: Point) -> Hit {
        if self.mode == Mode::Fullscreen {
            return Hit::Contents;
        }
        let local = point - self.bounds.loc;
        if self.mode == Mode::Floating {
            let edges = Edges {
                left: local.x < BORDER,
                right: local.x >= self.bounds.size.w - BORDER,
                top: local.y < BORDER,
                bottom: local.y >= self.bounds.size.h - BORDER,
            };
            if edges.left || edges.right || edges.top || edges.bottom {
                return Hit::Resize(edges);
            }
        }
        if !self.peer.decorated && local.y < TITLE_HEIGHT {
            if let Some((control, _)) =
                Self::controls(self.bounds).find(|(_, bounds)| bounds.contains(point))
            {
                return Hit::Chrome(control);
            }
            return Hit::Title;
        }
        Hit::Contents
    }

    pub fn point_event(&mut self, point: Point, pressed: Option<bool>) {
        let local = point - self.content().loc;
        let (x, y) = (local.x, local.y);
        self.peer.send(match pressed {
            Some(pressed) => Event::Button { x, y, pressed },
            None => Event::Motion { x, y },
        });
    }

    fn controls(bounds: Rectangle) -> impl Iterator<Item = (Control, Rectangle)> {
        Control::ALL
            .into_iter()
            .enumerate()
            .map(move |(index, control)| {
                let left =
                    bounds.loc.x + bounds.size.w - BORDER - (index as i32 + 1) * BUTTON_WIDTH;
                (
                    control,
                    Rectangle::new(
                        (left, bounds.loc.y + BORDER).into(),
                        (BUTTON_WIDTH, TITLE_HEIGHT - BORDER).into(),
                    ),
                )
            })
            .filter(move |(_, area)| area.loc.x >= bounds.loc.x)
    }

    pub fn draw(&self, canvas: &mut impl Scene, font: &Font, active: bool, pointer: Point) {
        if self.radius() != 0 {
            for region in window_regions(self.bounds, self.radius()) {
                canvas.fill(region, 0x151b21);
                if let Some(surface) = &self.peer.frame {
                    canvas.surface(self.id, self.bounds, surface, region);
                }
            }
            return;
        }
        self.draw_at(canvas, font, active, pointer, self.bounds);
    }

    pub fn draw_layer(&self, canvas: &mut Canvas, font: &Font, active: bool) {
        self.draw_at(
            canvas,
            font,
            active,
            (-1, -1).into(),
            Rectangle::from_size(self.bounds.size),
        );
    }

    fn draw_at(
        &self,
        canvas: &mut impl Scene,
        font: &Font,
        active: bool,
        pointer: Point,
        bounds: Rectangle,
    ) {
        if self.mode != Mode::Fullscreen && !self.peer.decorated {
            canvas.fill(bounds, if active { 0x313d49 } else { 0x262e36 });
            let title = Rectangle::new(
                bounds.loc + (12, BORDER).into(),
                ((bounds.size.w - 133).max(0), TITLE_HEIGHT - BORDER).into(),
            );
            canvas.label(font, title, &self.peer.title, 0xf0f2f4, 14.0);
            for (control, area) in Self::controls(bounds) {
                if area.contains(pointer) {
                    canvas.fill(
                        area,
                        if control == Control::Close {
                            0xa54248
                        } else {
                            0x465564
                        },
                    );
                }
                let symbol = match control {
                    Control::Close => "×",
                    Control::Maximize => "□",
                    Control::Minimize => "−",
                };
                canvas.label(
                    font,
                    Rectangle::new(area.loc + (12, 0).into(), (22, area.size.h).into()),
                    symbol,
                    0xf0f2f4,
                    16.0,
                );
            }
        }
        let content = self.content_at(bounds);
        canvas.fill(content, 0x151b21);
        if let Some(surface) = &self.peer.frame {
            canvas.surface(self.id, content, surface, content);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smaller_output_keeps_confirmation_buttons_visible() {
        let bounds = Rectangle::new((252, 24).into(), (900, 694).into());
        let work = Rectangle::from_size((1024, 694).into());
        assert_eq!(fit_position(bounds, work), (124, 0).into());
        let original = Rectangle::from_size((1280, 800).into());
        assert_eq!(fit_position(bounds, original), bounds.loc);
    }

    #[test]
    fn resizing_from_top_keeps_bottom_anchored_when_clamped() {
        let start = Rectangle::new((50, 80).into(), (600, 400).into());
        let edges = Edges {
            top: true,
            ..Default::default()
        };
        let result = edges.resize(start, (0, 567).into());
        assert_eq!(result.loc.y + result.size.h, start.loc.y + start.size.h);
        assert_eq!(result.size.h, MIN_HEIGHT);
    }
}
