mod motion;
use fontdue::Font;
use motion::{Motion, Velocity};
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
pub(crate) const CLIENT_RADIUS: i32 = 18;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    Full,
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Tiled { right: bool, row: Row },
    Floating,
    Maximized,
    Fullscreen,
}

impl Mode {
    pub fn quarters_fit(work: Rectangle) -> bool {
        work.size.h >= 2 * MIN_HEIGHT && work.size.w >= 2
    }

    pub fn edge(point: Point, output: Size, work: Rectangle) -> Option<Self> {
        const EDGE: i32 = 12;
        const CORNER: i32 = 48;
        let left = point.x < EDGE;
        let right = point.x >= output.w - EDGE;
        let top = point.y < EDGE;
        let bottom = point.y >= output.h - EDGE;
        if !left && !right && !top && !bottom {
            return None;
        }
        let corner = (left || right || point.x < CORNER || point.x >= output.w - CORNER)
            && (top || bottom || point.y < CORNER || point.y >= output.h - CORNER);
        if corner && Self::quarters_fit(work) {
            return Some(Self::Tiled {
                right: point.x >= output.w / 2,
                row: if point.y < output.h / 2 {
                    Row::Top
                } else {
                    Row::Bottom
                },
            });
        }
        if (left || right) && work.size.w >= 2 {
            return Some(Self::Tiled {
                right,
                row: Row::Full,
            });
        }
        top.then_some(Self::Maximized)
    }

    pub fn placement(self, output: Size, work: Rectangle) -> Rectangle {
        if self == Self::Maximized {
            return work;
        }
        let Self::Tiled { right, row } = self else {
            return Rectangle::from_size(output);
        };
        let row = if Self::quarters_fit(work) {
            row
        } else {
            Row::Full
        };
        let (w, h) = (work.size.w, work.size.h);
        let x = if right { w / 2 } else { 0 };
        let y = if row == Row::Bottom { h / 2 } else { 0 };
        let width = if right { w - x } else { w / 2 };
        let height = if row == Row::Top { h / 2 } else { h - y };
        Rectangle::new(
            work.loc + (x, y).into(),
            (width.max(1), height.max(1)).into(),
        )
    }
}

#[derive(Clone, Copy)]
pub(crate) struct MoveDrag {
    pub velocity: Velocity,
    pub mode: Mode,
    pub original: Rectangle,
    anchor: Point,
    start: Rectangle,
    pub active: bool,
    pub snap: Option<Mode>,
}

impl MoveDrag {
    pub fn begin(window: &Window, anchor: Point, work: Rectangle) -> Self {
        let mut start = window.bounds;
        if window.mode != Mode::Floating {
            // Keep the grabbed part of the title bar under the pointer when detaching.
            let offset = anchor - window.bounds.loc;
            start.size.w = window.floating.size.w.min(work.size.w);
            start.size.h = window.floating.size.h.min(work.size.h);
            start.loc = anchor
                - (
                    offset.x * start.size.w / window.bounds.size.w.max(1),
                    offset.y,
                )
                    .into();
        }
        let mut velocity = Velocity::default();
        velocity.track(anchor);
        Self {
            velocity,
            mode: window.mode,
            original: window.floating,
            anchor,
            start,
            active: false,
            snap: None,
        }
    }

    pub fn translated(&self, mut bounds: Rectangle, point: Point) -> Rectangle {
        bounds.loc = bounds.loc + (point - self.anchor);
        bounds
    }

    pub fn update(&mut self, point: Point, output: Size, work: Rectangle) -> Option<Rectangle> {
        let delta = point - self.anchor;
        if !self.active && delta.x.abs().max(delta.y.abs()) < 5 {
            return None;
        }
        self.velocity.track(point);
        self.active = true;
        self.snap = Mode::edge(point, output, work);
        Some(Rectangle::new(self.start.loc + delta, self.start.size))
    }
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
    pub space: u8,
    lift: motion::Lift,
    motion: Option<Motion>,
}

pub(crate) const SHADOW: i32 = 32;

pub(crate) fn shadow_area(bounds: Rectangle) -> Rectangle {
    Rectangle::new(
        bounds.loc - (SHADOW, SHADOW).into(),
        (bounds.size.w + 2 * SHADOW, bounds.size.h + 2 * SHADOW).into(),
    )
}

pub(crate) fn outside(bounds: Rectangle, pad: i32) -> [Rectangle; 4] {
    let (x, y, w, h) = (bounds.loc.x, bounds.loc.y, bounds.size.w, bounds.size.h);
    [
        Rectangle::new((x - pad, y - pad).into(), (w + 2 * pad, pad).into()),
        Rectangle::new((x - pad, y + h).into(), (w + 2 * pad, pad).into()),
        Rectangle::new((x - pad, y).into(), (pad, h).into()),
        Rectangle::new((x + w, y).into(), (pad, h).into()),
    ]
}

// Cache the two soft shadow layers together. A single texture gives the CPU
// and GPU the same falloff and avoids hundreds of draw calls per panel.
pub(crate) const PANEL_PAD: i32 = 68;
pub(crate) fn panel_shadow_area(bounds: Rectangle) -> Rectangle {
    Rectangle::new(
        bounds.loc - (PANEL_PAD, PANEL_PAD).into(),
        (bounds.size.w + 2 * PANEL_PAD, bounds.size.h + 2 * PANEL_PAD).into(),
    )
}

pub(crate) fn panel_shadow(size: Size) -> crate::render::Image {
    let mut pixels = vec![0; (size.w * size.h * 4) as usize];
    let radius = CLIENT_RADIUS as f32;
    let (w, h) = (size.w as f32 / 2., size.h as f32 / 2.);
    let edge = |d: f32, sigma: f32| 1. / (1. + (1.7 * d / sigma).exp());
    for y in 0..size.h {
        let dy = y as f32 + 0.5 - h;
        for x in 0..size.w {
            let dx = (x as f32 + 0.5 - w).abs() - w + PANEL_PAD as f32 + radius;
            let distance = |offset: f32| {
                let v = (dy - offset).abs() - h + PANEL_PAD as f32 + radius;
                (dx.max(0.).powi(2) + v.max(0.).powi(2)).sqrt() + dx.max(v).min(0.) - radius
            };
            let far = edge(distance(16.), 23.) / 3.;
            let near = edge(distance(4.), 6.) / 5.;
            pixels[((y * size.w + x) * 4 + 3) as usize] =
                (255. * (far + near * (1. - far))).round() as u8;
        }
    }
    crate::render::Image::new(size, pixels)
}

pub(crate) fn paint_shadow(scene: &mut impl Scene, bounds: Rectangle, amount: u8) {
    if amount == 0 {
        return;
    }
    // Add narrow translucent layers with successively larger corner radii.
    // Painting behind the opaque client also shades the exposed rounded corners.
    let radius = CLIENT_RADIUS.min(bounds.size.w / 2).min(bounds.size.h / 2);
    for depth in (0..SHADOW).step_by(2) {
        let d = SHADOW - depth;
        let alpha = ((i32::from(amount) * d + SHADOW * SHADOW / 2) / (SHADOW * SHADOW)) as u8;
        if alpha == 0 {
            continue;
        }
        let spread = (depth + 2) * 4 / 5;
        let r = radius + spread;
        let rect = Rectangle::new(
            bounds.loc - (spread, spread * 3 / 4).into(),
            (bounds.size.w + 2 * spread, bounds.size.h + 2 * spread).into(),
        );
        let (x, y, w, h) = (rect.loc.x, rect.loc.y, rect.size.w, rect.size.h);
        for row in (0..r).step_by(2) {
            let inset = corner_inset(r, row);
            let height = 2.min(r - row);
            for top in [y + row, y + h - row - height] {
                scene.fill_translucent(
                    Rectangle::new((x + inset, top).into(), (w - inset * 2, height).into()),
                    0,
                    alpha,
                );
            }
        }
        for left in [x, x + w - spread] {
            scene.fill_translucent(
                Rectangle::new((left, y + r).into(), (spread, h - 2 * r).into()),
                0,
                alpha,
            );
        }
    }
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
    pub fn new(id: WindowId, peer: Peer, work: Rectangle, space: u8) -> Self {
        let usable = work.size;
        let (ideal_width, ideal_height) = match peer.app {
            _ if peer.installer => (746, 556),
            Some(App::Files) => (849, 557),
            Some(App::Software) => (746, 556),
            Some(App::Settings) => (707, 527),
            Some(App::TaskManager) => (1024, 674),
            Some(App::Editor) => (697, 389),
            Some(App::Media) => (778, 604),
            Some(App::Terminal) => (697, 345),
            _ => (900, 620),
        };
        let w = (usable.w - 24).clamp(1, ideal_width);
        let h = (usable.h - 24).clamp(1, ideal_height);
        let offset = ((id - 1) % 6) as i32 * 24;
        let x = (((usable.w - w) * 3 / 5 + offset).min(usable.w - w)).max(0);
        let y = (((usable.h - h) / 3 + offset).min(usable.h - h)).max(0);
        let (x, y) = if peer.installer {
            ((usable.w - w) / 2, (usable.h - h) / 2)
        } else {
            (x, y)
        };
        let bounds = Rectangle::new(work.loc + (x, y).into(), (w, h).into());
        Self {
            id,
            peer,
            floating: bounds,
            bounds,
            mode: Mode::Floating,
            fullscreen_from: Mode::Floating,
            minimized: false,
            space,
            lift: Default::default(),
            motion: None,
        }
    }

    pub fn visible_on(&self, space: u8) -> bool {
        self.space == space && self.visible()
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
            mode => mode.placement(output, work),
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
        let content = self.content();
        let local = point - content.loc;
        let size = self.peer.frame.as_ref().map_or(content.size, |f| f.size);
        let x = (local.x * size.w).div_euclid(content.size.w.max(1));
        let y = (local.y * size.h).div_euclid(content.size.h.max(1));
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

    pub fn shadow_strength(&self, active: bool) -> u8 {
        self.lift_amount().max(if active { 250 } else { 165 })
    }
    pub fn draw(
        &self,
        canvas: &mut impl Scene,
        shadows: bool,
        font: &Font,
        active: bool,
        pointer: Point,
    ) {
        if shadows && self.radius() > 0 {
            paint_shadow(canvas, self.bounds, self.shadow_strength(active));
        }
        if self.radius() != 0 {
            for region in window_regions(self.bounds, self.radius()) {
                canvas.fill(region, 0x151b21);
                if let Some(surface) = &self.peer.frame {
                    canvas.surface(self.id, self.bounds, surface, region, 255);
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
            canvas.surface(self.id, content, surface, content, 255);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_and_corners_share_the_available_area() {
        let output: Size = (1281, 801).into();
        let work = Rectangle::from_size((1281, 727).into());
        let target = |x, y| {
            Mode::edge((x, y).into(), output, work)
                .unwrap()
                .placement(output, work)
        };
        assert_eq!(target(0, 200), Rectangle::from_size((640, 727).into()));
        assert_eq!(
            target(1280, 200),
            Rectangle::new((640, 0).into(), (641, 727).into())
        );
        assert_eq!(target(640, 0), work);
        assert_eq!(
            Mode::Fullscreen.placement(output, work),
            Rectangle::from_size(output)
        );
        assert_eq!(
            target(1270, 799),
            Rectangle::new((640, 363).into(), (641, 364).into())
        );
        assert_eq!(target(3, 5), Rectangle::from_size((640, 363).into()));
        assert_eq!(Mode::edge((640, 800).into(), output, work), None);
        assert_eq!(Mode::edge((400, 400).into(), output, work), None);
    }

    #[test]
    fn drag_requires_motion_and_releases_the_preview_away_from_edges() {
        let output: Size = (1200, 800).into();
        let original = Rectangle::new((0, 0).into(), (640, 400).into());
        let mut drag = MoveDrag {
            velocity: Default::default(),
            anchor: (20, 5).into(),
            original,
            start: original,
            mode: Mode::Floating,
            active: false,
            snap: None,
        };
        let work = Rectangle::from_size(output);
        assert!(drag.update((22, 6).into(), output, work).is_none());
        drag.update((0, 300).into(), output, work);
        assert_eq!(
            drag.snap,
            Some(Mode::Tiled {
                right: false,
                row: Row::Full
            })
        );
        assert_eq!(
            drag.update((100, 100).into(), output, work).unwrap().loc,
            (80, 95).into()
        );
        assert_eq!(drag.snap, None);
        assert_eq!(drag.original, original);
    }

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
