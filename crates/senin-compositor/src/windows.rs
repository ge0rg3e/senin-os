mod motion;
mod titlebar;
use motion::{Motion, Velocity};
use senin_display::{Event, MAX_HEIGHT, MAX_WIDTH};

use crate::{
    geometry::{Point, Rectangle, Size},
    peer::Peer,
    render::{Canvas, Scene},
    shell::{App, Shell},
};

pub(crate) type WindowId = u64;

const TITLE_HEIGHT: i32 = senin_ui::HEADER_HEIGHT as i32;
const BORDER: i32 = 5;
const FRAME: i32 = 1;
const MIN_WIDTH: i32 = 376;
const MIN_HEIGHT: i32 = 285;
pub(crate) const CLIENT_RADIUS: i32 = 18;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Corners {
    // Left and right radii for each end of the window.
    top: [i32; 2],
    bottom: [i32; 2],
}

impl Corners {
    pub fn uniform(radius: i32) -> Self {
        Self {
            top: [radius; 2],
            bottom: [radius; 2],
        }
    }

    fn adaptive(mode: Mode, bounds: Rectangle, work: Rectangle) -> Self {
        if matches!(mode, Mode::Maximized | Mode::Fullscreen) {
            return Self::default();
        }
        let left = bounds.loc.x <= work.loc.x;
        let right = bounds.loc.x + bounds.size.w >= work.loc.x + work.size.w;
        let top = bounds.loc.y <= work.loc.y;
        let bottom = bounds.loc.y + bounds.size.h >= work.loc.y + work.size.h;
        if left && right && top && bottom {
            return Self::default();
        }
        let pair = |edge: bool| {
            [left, right].map(|side| {
                if (side && left != right) || (edge && top != bottom) {
                    0
                } else {
                    CLIENT_RADIUS
                }
            })
        };
        Self {
            top: pair(top),
            bottom: pair(bottom),
        }
    }

    // A neighbor must reach the corner along a shared edge. A gap, overlap,
    // or a single diagonal point of contact leaves the curve exposed.
    pub fn adjoining(
        mut self,
        bounds: Rectangle,
        neighbors: impl Iterator<Item = Rectangle>,
    ) -> Self {
        let left = bounds.loc.x;
        let right = left + bounds.size.w;
        let top = bounds.loc.y;
        let bottom = top + bounds.size.h;
        for other in neighbors {
            let x = other.loc.x;
            let y = other.loc.y;
            let end_x = x + other.size.w;
            let end_y = y + other.size.h;
            for (i, side) in [left == end_x, right == x].into_iter().enumerate() {
                let col = if i == 0 { left } else { right - 1 };
                let aligned = (x..end_x).contains(&col);
                if (side && (y..end_y).contains(&top)) || (aligned && top == end_y) {
                    self.top[i] = 0;
                }
                if (side && (y..end_y).contains(&(bottom - 1))) || (aligned && bottom == y) {
                    self.bottom[i] = 0;
                }
            }
        }
        self
    }

    fn inner(self) -> Self {
        let inset = |r: i32| (r - 1).max(0);
        Self {
            top: self.top.map(inset),
            bottom: self.bottom.map(inset),
        }
    }

    pub fn radii(self, size: Size) -> [i32; 4] {
        let limit = size.w.min(size.h).max(0) / 2;
        [self.top[0], self.top[1], self.bottom[0], self.bottom[1]].map(|r| r.min(limit))
    }

    fn insets(self, size: Size, y: i32) -> [i32; 2] {
        let opposite = size.h - 1 - y;
        let radii = if y < opposite { self.top } else { self.bottom };
        let row = y.min(opposite);
        radii.map(|r| {
            let r = r.min(size.w / 2).min(size.h / 2);
            if row < r {
                corner_inset(r, row)
            } else {
                0
            }
        })
    }

    pub fn regions(self, bounds: Rectangle) -> Vec<Rectangle> {
        let size = bounds.size;
        let depth = self
            .top
            .into_iter()
            .chain(self.bottom)
            .max()
            .unwrap()
            .min(size.w / 2)
            .min(size.h / 2);
        let mut regions: Vec<Rectangle> = Vec::with_capacity((2 * depth + 1) as usize);
        // Only scan the curved ends. The entire middle is one rectangle.
        let mut append = |y: i32, height: i32| {
            let [left, right] = self.insets(size, y);
            let width = size.w - left - right;
            if let Some(last) = regions.last_mut() {
                if last.loc.x == bounds.loc.x + left && last.size.w == width {
                    last.size.h += height;
                    return;
                }
            }
            regions.push(Rectangle::new(
                bounds.loc + (left, y).into(),
                (width, height).into(),
            ));
        };
        for y in 0..depth {
            append(y, 1);
        }
        if size.h > 2 * depth {
            append(depth, size.h - 2 * depth);
        }
        for y in size.h - depth..size.h {
            append(y, 1);
        }
        regions
    }

    pub(crate) fn contains(self, bounds: Rectangle, point: Point) -> bool {
        if !bounds.contains(point) {
            return false;
        }
        let local = point - bounds.loc;
        let [left, right] = self.insets(bounds.size, local.y);
        local.x >= left && local.x < bounds.size.w - right
    }
}

pub(crate) fn window_regions(bounds: Rectangle, radius: i32) -> Vec<Rectangle> {
    Corners::uniform(radius).regions(bounds)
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResizeCursor {
    Horizontal,
    Vertical,
    NwSe,
    NeSw,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Edges {
    left: bool,
    right: bool,
    top: bool,
    bottom: bool,
}

impl Edges {
    #[cfg(feature = "wayland-backend")]
    pub fn from_wayland(
        edge: smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::ResizeEdge,
    ) -> Option<Self> {
        use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::ResizeEdge::*;
        let edges = Self {
            left: matches!(edge, Left | TopLeft | BottomLeft),
            right: matches!(edge, Right | TopRight | BottomRight),
            top: matches!(edge, Top | TopLeft | TopRight),
            bottom: matches!(edge, Bottom | BottomLeft | BottomRight),
        };
        (edges.left || edges.right || edges.top || edges.bottom).then_some(edges)
    }

    fn at(local: Point, size: Size) -> Option<Self> {
        // Rounded windows clip the entire intersection of the two 5px borders.
        // Leave a diagonal grip on the visible part of each corner.
        let corner = 12;
        let x = local.x.min(size.w - 1 - local.x);
        let y = local.y.min(size.h - 1 - local.y);
        let grip = if x < corner && y < corner {
            corner
        } else {
            BORDER
        };
        (x < grip || y < grip).then_some(Self {
            left: local.x < grip,
            right: local.x >= size.w - grip,
            top: local.y < grip,
            bottom: local.y >= size.h - grip,
        })
    }

    pub fn cursor(self) -> ResizeCursor {
        if self.left && self.top || self.right && self.bottom {
            ResizeCursor::NwSe
        } else if self.right && self.top || self.left && self.bottom {
            ResizeCursor::NeSw
        } else if self.left || self.right {
            ResizeCursor::Horizontal
        } else {
            ResizeCursor::Vertical
        }
    }

    pub fn resize(self, rect: Rectangle, delta: Point, work: Rectangle) -> Rectangle {
        self.resize_with_limits(rect, delta, work, Size::default(), Size::default())
    }

    pub fn resize_with_limits(
        self,
        mut rect: Rectangle,
        delta: Point,
        work: Rectangle,
        min: Size,
        max: Size,
    ) -> Rectangle {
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
        // Clamp before moving the origin so the opposite edge stays anchored.
        let max_w = work.size.w.min(MAX_WIDTH as i32);
        let mut max_h = work.size.h.min(MAX_HEIGHT as i32);
        if self.top {
            max_h = max_h.min(rect.loc.y + rect.size.h - work.loc.y);
        }
        // Zero means unspecified on each xdg axis. Output limits take priority
        // over impossible hints, and a one-axis drag must not resize the other.
        let axis = |start: i32, delta: i32, fallback: i32, limit: i32, min: i32, max: i32| {
            let upper = if max > 0 { max.min(limit) } else { limit };
            let lower = if min > 0 { min } else { fallback.min(start) };
            start.saturating_add(delta).clamp(lower.min(upper), upper)
        };
        let w = if self.left || self.right {
            axis(rect.size.w, horizontal, MIN_WIDTH, max_w, min.w, max.w)
        } else {
            rect.size.w
        };
        let h = if self.top || self.bottom {
            axis(rect.size.h, vertical, MIN_HEIGHT, max_h, min.h, max.h)
        } else {
            rect.size.h
        };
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
    Chrome(senin_display::WindowAction),
    Contents,
}

pub(crate) struct Window {
    pub id: WindowId,
    pub peer: Peer,
    work: Rectangle,
    pub floating: Rectangle,
    // The requested position belongs to the same serial as the requested size.
    pending_resize: Option<Rectangle>,
    pub bounds: Rectangle,
    pub mode: Mode,
    pub fullscreen_from: Mode,
    pub minimized: bool,
    header: std::cell::RefCell<Option<titlebar::Header>>,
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

pub(crate) fn paint_shadow(
    scene: &mut impl Scene,
    bounds: Rectangle,
    amount: u8,
    corners: Corners,
) {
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
            let height = 2.min(r - row);
            for (top, radii) in [
                (y + row, corners.top),
                (y + h - row - height, corners.bottom),
            ] {
                let [left, right] = radii.map(|v| {
                    let outer = v.min(radius) + spread;
                    if row < outer {
                        corner_inset(outer, row)
                    } else {
                        0
                    }
                });
                scene.fill_translucent(
                    Rectangle::new((x + left, top).into(), (w - left - right, height).into()),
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

pub(super) fn draw_tray_arrow(
    canvas: &mut impl Scene,
    bounds: Rectangle,
    anchor: i32,
    frame: &crate::render::Surface,
    opacity: u8,
) {
    if bounds.size.w < 40 {
        return;
    }
    let x = anchor.clamp(bounds.loc.x + 20, bounds.loc.x + bounds.size.w - 20);
    let y = bounds.loc.y + bounds.size.h;
    let color = frame
        .pixels
        .get(
            frame
                .pixels
                .len()
                .saturating_sub((frame.size.w / 2) as usize),
        )
        .copied()
        .unwrap_or(0x232426);
    for j in 0..11 {
        let dx = 11 - j;
        canvas.fill_translucent(
            Rectangle::new((x - dx, y + j).into(), (dx * 2, 1).into()),
            color,
            opacity,
        );
    }
}

pub(super) const TRAY_GAP: i32 = 16;

fn panel_bounds(work: Rectangle, anchor: i32, requested: Size) -> Rectangle {
    let w = requested.w.clamp(240, 640).min((work.size.w - 16).max(1));
    let h = requested.h.clamp(180, 960).min((work.size.h - 24).max(1));
    let x = (anchor - w / 2).clamp(
        work.loc.x + 8,
        work.loc.x + 8 + (work.size.w - 16 - w).max(0),
    );
    Rectangle::new(
        (x, work.loc.y + (work.size.h - h - TRAY_GAP).max(0)).into(),
        (w, h).into(),
    )
}

impl Window {
    pub fn new(id: WindowId, peer: Peer, work: Rectangle) -> Self {
        let usable = work.size;
        let (ideal_width, ideal_height) = match peer.app {
            Some(App::Files) => (849, 557),
            Some(App::Software) => (746, 556),
            Some(App::Settings) => (707, 527),
            Some(App::TaskManager) => (1024, 674),
            Some(App::Calendar) => (986, 650),
            Some(App::Calculator) => (360, 526),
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
        let bounds = Rectangle::new(work.loc + (x, y).into(), (w, h).into());
        Self {
            id,
            peer,
            work,
            floating: bounds,
            pending_resize: None,
            bounds,
            mode: Mode::Floating,
            fullscreen_from: Mode::Floating,
            minimized: false,
            header: Default::default(),
            lift: Default::default(),
            motion: None,
        }
    }

    pub fn place_panel(&mut self, x: i32, requested: Size) {
        self.bounds = panel_bounds(self.work, x, requested);
        self.floating = self.bounds;
        self.peer.tray_anchor = Some(x);
        self.peer.configure(self.bounds.size);
    }

    pub fn set_minimized(&mut self, minimized: bool) {
        self.minimized = minimized;
        #[cfg(feature = "wayland-backend")]
        if let Some(view) = self.peer.wayland_view() {
            view.set_minimized(minimized);
        }
    }

    pub fn visible(&self) -> bool {
        self.peer.frame.is_some() && !self.minimized
    }

    pub fn corners(&self) -> Corners {
        Corners::adaptive(self.mode, self.bounds, self.work)
    }

    #[cfg(feature = "wayland-backend")]
    pub fn apply_mode_request(
        &mut self,
        request: crate::wayland::ModeRequest,
        output: Size,
        work: Rectangle,
        immediate: bool,
    ) {
        let from = self.bounds;
        let fullscreen = request.fullscreen.unwrap_or(self.mode == Mode::Fullscreen);
        let previous = if self.mode == Mode::Fullscreen {
            self.fullscreen_from
        } else {
            self.mode
        };
        // Maximize requests during fullscreen change the eventual restore mode.
        self.fullscreen_from = match request.maximized {
            Some(true) => Mode::Maximized,
            Some(false) if previous == Mode::Maximized => Mode::Floating,
            _ => previous,
        };
        self.mode = if fullscreen {
            Mode::Fullscreen
        } else {
            self.fullscreen_from
        };
        self.fit_output(output, work);
        self.transition(from, Default::default(), immediate);
    }

    pub fn fit_output(&mut self, output: Size, work: Rectangle) {
        self.arrange(output, work);
        // Keep the requested floating position so reverting a preview restores it.
        if self.mode == Mode::Floating {
            self.bounds.loc = fit_position(self.bounds, work);
        }
    }

    // Keep at most one resize in flight. A faster pointer only replaces
    // the next target. Otherwise every incoming frame can already be stale.
    pub fn resize_floating(&mut self, target: Rectangle) {
        self.floating = target;
        if self.pending_resize.is_none() {
            self.request_resize();
        }
    }

    fn request_resize(&mut self) {
        self.peer.configure(self.content_at(self.floating).size);
        // Wayland clients can choose a different buffer size. Keep geometry
        // responsive and draw the last complete frame until another arrives.
        if self.peer.is_wayland() || self.peer.has_current_frame() {
            self.bounds = self.floating;
        } else {
            self.pending_resize = Some(self.floating);
        }
    }

    #[cfg(feature = "wayland-backend")]
    pub fn constrain_client_size(&mut self, first_frame: bool) {
        if self.mode != Mode::Floating || self.transitioning() {
            return;
        }
        let Some(view) = self.peer.wayland_view() else {
            return;
        };
        let Some(frame) = &self.peer.frame else {
            return;
        };
        // GTK can commit the final dialog limits with its first buffer,
        // after we already sent the default size.
        let (min, max) = self.outer_limits(view);
        let axis = |current: i32, min: i32, max: i32, available: i32| {
            let upper = if max > 0 {
                max.min(available)
            } else {
                available
            }
            .max(1);
            current.clamp(min.clamp(1, upper), upper)
        };
        let old = self.floating.size;
        // A floating configure suggests a size. Compact clients may choose
        // less space without setting fixed limits. Keep that geometry for
        // subsequent moves as well as for painting and hit testing.
        // A Steam Friends window can be narrower but taller than the
        // initial suggestion. Respect both axes before the first resize.
        let steam_initial = first_frame
            && self
                .peer
                .class
                .as_deref()
                .is_some_and(|id| id.eq_ignore_ascii_case("steam"));
        let preferred = view
            .settled_size(frame.size)
            .map(|s| self.outer_size(s))
            .filter(|s| {
                (steam_initial || (s.w <= old.w && s.h <= old.h)) && s.w >= min.w && s.h >= min.h
            })
            .unwrap_or(old);
        let size: Size = (
            axis(preferred.w, min.w, max.w, self.work.size.w),
            axis(preferred.h, min.h, max.h, self.work.size.h),
        )
            .into();
        if old == size {
            return;
        }
        let mut bounds = self.floating;
        bounds.size = size;
        if first_frame {
            bounds.loc = bounds.loc + ((old.w - size.w) / 2, (old.h - size.h) / 2).into();
        }
        bounds.loc = fit_position(bounds, self.work);
        self.resize_floating(bounds);
    }

    pub fn commit_resize(&mut self) {
        if let Some(bounds) = self.pending_resize {
            if self.peer.has_current_frame() {
                self.pending_resize = None;
                self.bounds = bounds;
                if self.floating != bounds {
                    self.request_resize();
                }
            }
        }
    }

    pub fn arrange(&mut self, output: Size, work: Rectangle) {
        self.pending_resize = None;
        self.work = work;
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
        #[cfg(feature = "wayland-backend")]
        if let Some(view) = self.peer.wayland_view() {
            view.set_mode(self.mode, self.content().size);
        }
        if self.peer.config.is_some() {
            self.peer.configure(self.content().size);
        }
    }

    fn server_decorated(&self) -> bool {
        #[cfg(feature = "wayland-backend")]
        if let Some(view) = self.peer.wayland_view() {
            return view.server_decorated();
        }
        !self.peer.decorated
    }

    #[cfg(feature = "wayland-backend")]
    fn outer_size(&self, client: Size) -> Size {
        if !self.server_decorated() {
            return client;
        }
        let add = |v: i32, extra| if v > 0 { v.saturating_add(extra) } else { v };
        (
            add(client.w, FRAME * 2),
            add(client.h, TITLE_HEIGHT + FRAME),
        )
            .into()
    }

    #[cfg(feature = "wayland-backend")]
    pub fn outer_limits(&self, view: &crate::wayland::View) -> (Size, Size) {
        let (min, max) = view.limits();
        (self.outer_size(min), self.outer_size(max))
    }

    pub fn content(&self) -> Rectangle {
        self.content_at(self.bounds)
    }

    fn content_at(&self, bounds: Rectangle) -> Rectangle {
        if self.mode == Mode::Fullscreen || !self.server_decorated() {
            return bounds;
        }
        Rectangle::new(
            bounds.loc + (FRAME, TITLE_HEIGHT).into(),
            (
                (bounds.size.w - FRAME * 2).max(1),
                (bounds.size.h - TITLE_HEIGHT - FRAME).max(1),
            )
                .into(),
        )
    }

    pub fn hit(&self, point: Point) -> Hit {
        if self.peer.tray_anchor.is_some() {
            return Hit::Contents;
        }
        if self.mode == Mode::Fullscreen {
            return Hit::Contents;
        }
        let local = point - self.bounds.loc;
        if self.mode == Mode::Floating {
            if let Some(edges) = Edges::at(local, self.bounds.size) {
                #[cfg(feature = "wayland-backend")]
                let edges = if let Some(view) = self.peer.wayland_view() {
                    let (min, max) = view.limits();
                    let horizontal = min.w == 0 || min.w != max.w;
                    let vertical = min.h == 0 || min.h != max.h;
                    let allowed = Edges {
                        left: edges.left && horizontal,
                        right: edges.right && horizontal,
                        top: edges.top && vertical,
                        bottom: edges.bottom && vertical,
                    };
                    if !(allowed.left || allowed.right || allowed.top || allowed.bottom) {
                        return Hit::Contents;
                    }
                    allowed
                } else {
                    edges
                };
                return Hit::Resize(edges);
            }
        }
        if self.server_decorated() && local.y < TITLE_HEIGHT {
            if let Some(control) = titlebar::button(self.bounds, point) {
                return Hit::Chrome(control);
            }
            return Hit::Title;
        }
        Hit::Contents
    }

    // xdg window geometry excludes client-side shadows. Use the same
    // transform for clipping the buffer and forwarding pointer coordinates.
    pub(crate) fn surface_bounds(&self, bounds: Rectangle) -> Rectangle {
        #[cfg(feature = "wayland-backend")]
        if let (Some(view), Some(frame)) = (self.peer.wayland_view(), &self.peer.frame) {
            if let Some(g) = view.geometry(frame.size) {
                let sx =
                    |x: i32| (i64::from(x) * i64::from(bounds.size.w) / i64::from(g.size.w)) as i32;
                let sy =
                    |y: i32| (i64::from(y) * i64::from(bounds.size.h) / i64::from(g.size.h)) as i32;
                return Rectangle::new(
                    bounds.loc - (sx(g.loc.x), sy(g.loc.y)).into(),
                    (sx(frame.size.w), sy(frame.size.h)).into(),
                );
            }
        }
        bounds
    }

    pub fn accepts_input(&self, point: Point) -> bool {
        if !self.bounds.contains(point) {
            return false;
        }
        #[cfg(feature = "wayland-backend")]
        if let Some(view) = self.peer.wayland_view() {
            return !self.content().contains(point) || view.accepts_input(self.client_point(point));
        }
        true
    }

    pub fn client_point(&self, point: Point) -> Point {
        let content = self.surface_bounds(self.content());
        let size = self.peer.frame.as_ref().map_or(content.size, |f| f.size);
        let scale = |pos: i32, origin: i32, src: i32, dst: i32| {
            let local = i64::from(pos) - i64::from(origin);
            (local * i64::from(src))
                .div_euclid(i64::from(dst.max(1)))
                .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
        };
        (
            scale(point.x, content.loc.x, size.w, content.size.w),
            scale(point.y, content.loc.y, size.h, content.size.h),
        )
            .into()
    }

    pub fn point_event(
        &mut self,
        point: Point,
        pressed: Option<bool>,
        modifiers: senin_display::Modifiers,
    ) {
        let Point { x, y } = self.client_point(point);
        self.peer.send(match pressed {
            Some(pressed) => Event::Button {
                x,
                y,
                pressed,
                modifiers,
            },
            None => Event::Motion { x, y },
        });
    }

    pub fn shadow_strength(&self, active: bool) -> u8 {
        self.lift_amount().max(if active { 250 } else { 165 })
    }
    pub fn draw(
        &self,
        canvas: &mut impl Scene,
        corners: Corners,
        shadows: bool,
        shell: Option<&Shell>,
        active: bool,
        pointer: Point,
        resizing: bool,
    ) {
        if shadows && corners != Corners::default() {
            paint_shadow(canvas, self.bounds, self.shadow_strength(active), corners);
        }
        if let (Some(anchor), Some(frame)) = (self.peer.tray_anchor, &self.peer.frame) {
            draw_tray_arrow(canvas, self.bounds, anchor, frame, 255);
        }
        self.draw_at(
            canvas,
            shell,
            active,
            pointer,
            (self.bounds, corners),
            resizing,
        );
    }

    pub fn draw_layer(
        &self,
        canvas: &mut Canvas,
        shell: Option<&Shell>,
        active: bool,
        corners: Corners,
    ) {
        self.draw_at(
            canvas,
            shell,
            active,
            (-1, -1).into(),
            (Rectangle::from_size(self.bounds.size), corners),
            false,
        );
    }

    fn draw_at(
        &self,
        canvas: &mut impl Scene,
        shell: Option<&Shell>,
        active: bool,
        pointer: Point,
        (bounds, corners): (Rectangle, Corners),
        resizing: bool,
    ) {
        let content = self.content_at(bounds);
        let decorated = content != bounds;
        if decorated {
            self.draw_header(canvas, shell, active, pointer, bounds, corners);
        }
        let client_corners = if decorated {
            // The client meets the header flush. Only the bottom corners
            // follow the inner edge of the frame.
            Corners {
                top: [0; 2],
                bottom: corners.inner().bottom,
            }
        } else {
            corners
        };
        // Client-drawn title bars stay part of the original surface. Popups
        // have independent geometry and must escape the rounded client clip.
        #[cfg(feature = "wayland-backend")]
        if let Some(view) = self.peer.wayland_view() {
            if let Some(surface) = &self.peer.frame {
                let frame = self.surface_bounds(content);
                canvas.rounded(content, client_corners, |canvas| {
                    canvas.surface(self.id, frame, surface, content, 255);
                    view.draw_children(canvas, frame, surface.size, content);
                });
                view.draw_popups(canvas, content.loc, self.content().loc);
            }
            return;
        }
        if self.peer.decorated && self.mode == Mode::Maximized {
            if let Some(surface) = &self.peer.frame {
                if resizing && surface.size != bounds.size {
                    canvas.surface_native(self.id, bounds, surface, bounds, 255);
                } else {
                    canvas.surface(self.id, bounds, surface, bounds, 255);
                }
            }
            return;
        }
        if self.peer.decorated && self.mode != Mode::Fullscreen {
            // Clip the original surface one pixel inside the outline, without
            // rescaling it or asking the client for a new frame on every move.
            canvas.rounded(bounds, corners, |canvas| {
                canvas.fill(bounds, if active { 0x404143 } else { 0x3c3d3f });
            });
            if let Some(surface) = &self.peer.frame {
                if bounds.size.w > 2 && bounds.size.h > 2 {
                    let inner = Rectangle::new(
                        bounds.loc + (1, 1).into(),
                        (bounds.size.w - 2, bounds.size.h - 2).into(),
                    );
                    canvas.rounded(inner, corners.inner(), |canvas| {
                        if resizing && surface.size != bounds.size {
                            canvas.surface_native(self.id, bounds, surface, inner, 255);
                        } else {
                            canvas.surface(self.id, bounds, surface, inner, 255);
                        }
                    });
                }
            }
            return;
        }
        canvas.rounded(content, client_corners, |canvas| {
            canvas.fill(content, senin_ui::BG);
            if let Some(surface) = &self.peer.frame {
                if resizing && surface.size != content.size {
                    canvas.surface_native(self.id, content, surface, content, 255);
                } else {
                    canvas.surface(self.id, content, surface, content, 255);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "wayland-backend")]
    #[test]
    fn client_edges_keep_opposite_corner_fixed_at_both_limits() {
        use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::ResizeEdge;
        assert!(Edges::from_wayland(ResizeEdge::None).is_none());
        let start = Rectangle::new((200, 200).into(), (600, 400).into());
        let work = Rectangle::from_size((1200, 800).into());
        let resize = |edge, delta| {
            Edges::from_wayland(edge).unwrap().resize_with_limits(
                start,
                delta,
                work,
                (240, 150).into(),
                (700, 500).into(),
            )
        };
        assert_eq!(
            resize(ResizeEdge::TopLeft, (500, 300).into()),
            Rectangle::new((560, 450).into(), (240, 150).into())
        );
        assert_eq!(
            resize(ResizeEdge::TopLeft, (-500, -300).into()),
            Rectangle::new((100, 100).into(), (700, 500).into())
        );
        assert_eq!(
            resize(ResizeEdge::Left, (-500, -300).into()),
            Rectangle::new((100, 200).into(), (700, 400).into())
        );
    }

    #[test]
    fn visible_resize_grips_match_the_axes_they_move() {
        use ResizeCursor::*;
        let bounds = Rectangle::from_size((500, 400).into());
        let corners = Corners::uniform(CLIENT_RADIUS);
        for (x, y, cursor, dw, dh) in [
            (0, 100, Horizontal, -1, 0),
            (499, 100, Horizontal, 1, 0),
            (100, 0, Vertical, 0, -1),
            (100, 399, Vertical, 0, 1),
            (7, 7, NwSe, -1, -1),
            (492, 392, NwSe, 1, 1),
            (492, 7, NeSw, 1, -1),
            (7, 392, NeSw, -1, 1),
        ] {
            let point = (x, y).into();
            assert!(corners.contains(bounds, point));
            let edges = Edges::at(point, bounds.size).unwrap();
            assert_eq!(edges.cursor(), cursor);
            assert_eq!(
                edges
                    .resize(
                        bounds,
                        (1, 1).into(),
                        Rectangle::from_size((1200, 800).into())
                    )
                    .size,
                (500 + dw, 400 + dh).into()
            );
        }
        assert!(Edges::at((12, 12).into(), bounds.size).is_none());
        assert!(Edges::at((BORDER, 100).into(), bounds.size).is_none());
    }

    #[test]
    fn native_corners_follow_the_work_area() {
        let work = Rectangle::new((10, 20).into(), (1001, 701).into());
        let output = (1100, 800).into();
        let r = CLIENT_RADIUS;
        for right in [false, true] {
            for row in [Row::Full, Row::Top, Row::Bottom] {
                let mode = Mode::Tiled { right, row };
                let bounds = mode.placement(output, work);
                let corners = Corners::adaptive(mode, bounds, work);
                let inner = usize::from(!right);
                assert_eq!(corners.top[inner], if row == Row::Top { 0 } else { r });
                assert_eq!(
                    corners.bottom[inner],
                    if row == Row::Bottom { 0 } else { r }
                );
                let neighbor = Mode::Tiled { right: !right, row }.placement(output, work);
                let joined = corners.adjoining(bounds, std::iter::once(neighbor));
                assert_eq!(joined.regions(bounds), vec![bounds]);
            }
        }
        for mode in [Mode::Maximized, Mode::Fullscreen] {
            assert_eq!(
                Corners::adaptive(mode, mode.placement(output, work), work),
                Corners::default()
            );
        }
        let mut bounds = Rectangle::new((200, 20).into(), (400, 300).into());
        assert_eq!(
            Corners::adaptive(Mode::Floating, bounds, work),
            Corners {
                top: [0, 0],
                bottom: [r, r]
            }
        );
        bounds.loc.y += 1;
        assert_eq!(
            Corners::adaptive(Mode::Floating, bounds, work),
            Corners::uniform(r)
        );
        bounds.loc.x = 611;
        assert_eq!(
            Corners::adaptive(Mode::Floating, bounds, work),
            Corners {
                top: [r, 0],
                bottom: [r, 0]
            }
        );
    }

    #[test]
    fn only_corners_on_shared_edges_are_square() {
        let bounds = Rectangle::new((100, 100).into(), (200, 200).into());
        let r = CLIENT_RADIUS;
        for (x, y, expected) in [
            (0, 100, [0, r, r, r]),
            (300, 200, [r, r, r, 0]),
            (200, 0, [r, 0, r, r]),
            (100, 300, [r, r, 0, r]),
            (0, 150, [r; 4]),
            (0, 0, [r; 4]),
            (301, 100, [r; 4]),
            (299, 100, [r; 4]),
        ] {
            let other = Rectangle::new((x, y).into(), (100, 100).into());
            let corners = Corners::uniform(r).adjoining(bounds, std::iter::once(other));
            assert_eq!(corners.radii(bounds.size), expected, "neighbor at {x},{y}");
        }
    }

    #[test]
    fn clipped_pixels_match_input_and_cover_the_inner_frame() {
        let work = Rectangle::from_size((120, 120).into());
        for x in [0, 10, 79] {
            for y in [0, 10, 79] {
                let b = Rectangle::new((x, y).into(), (41, 41).into());
                let corners = Corners::adaptive(Mode::Floating, b, work);
                let regions = corners.regions(b);
                let inner = corners
                    .inner()
                    .regions(Rectangle::new((x + 1, y + 1).into(), (39, 39).into()));
                for u in 0..41 {
                    for v in 0..41 {
                        let p = (x + u, y + v).into();
                        let count = regions.iter().filter(|r| r.contains(p)).count();
                        assert_eq!(count, usize::from(corners.contains(b, p)));
                        if inner.iter().any(|r| r.contains(p)) {
                            assert_eq!(count, 1);
                        }
                    }
                }
            }
        }
    }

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

    #[cfg(feature = "wayland-backend")]
    #[test]
    fn fullscreen_restores_prior_mode_and_respects_maximize_requests() {
        use crate::wayland::ModeRequest;
        let (server, _client) = std::os::unix::net::UnixStream::pair().unwrap();
        let work = Rectangle::from_size((1200, 676).into());
        let output = (1200, 720).into();
        let mut window = Window::new(1, Peer::new(server).unwrap(), work);
        let floating = window.bounds;
        let mut apply = |fullscreen, maximized| {
            window.apply_mode_request(
                ModeRequest {
                    fullscreen,
                    maximized,
                },
                output,
                work,
                true,
            );
            (window.mode, window.bounds)
        };
        let full = (Mode::Fullscreen, Rectangle::from_size(output));
        assert_eq!(apply(Some(true), None), full);
        assert_eq!(apply(Some(true), None), full);
        assert_eq!(apply(Some(false), None), (Mode::Floating, floating));
        assert_eq!(apply(None, Some(true)), (Mode::Maximized, work));
        assert_eq!(apply(Some(true), None), full);
        assert_eq!(apply(Some(false), None), (Mode::Maximized, work));
        assert_eq!(apply(Some(true), None), full);
        assert_eq!(apply(None, Some(false)), full);
        assert_eq!(apply(Some(false), None), (Mode::Floating, floating));
    }

    #[test]
    fn live_resize_commits_matching_pixels_and_skips_superseded_sizes() {
        use std::os::unix::net::UnixStream;
        let (server, mut client) = UnixStream::pair().unwrap();
        let work = Rectangle::from_size((120, 100).into());
        let mut window = Window::new(1, Peer::new(server).unwrap(), work);
        let poll = |window: &mut Window| {
            window
                .peer
                .poll(window.content().size, window.bounds.size)
                .unwrap();
            window.commit_resize();
        };
        let present = |client: &mut UnixStream, expected: Rectangle| {
            let Event::Configure(config) = Event::read_from(client).unwrap() else {
                panic!("expected configure");
            };
            assert_eq!(
                expected.size,
                (config.width as i32, config.height as i32).into()
            );
            senin_display::present(client, config, &vec![0; config.byte_len().unwrap()]).unwrap();
        };
        senin_display::hello_with_regions(&mut client).unwrap();
        poll(&mut window);
        let original = window.bounds;
        present(&mut client, original);
        poll(&mut window);

        let first = Rectangle::new((8, 5).into(), (102, 80).into());
        let last = Rectangle::new((22, 5).into(), (88, 80).into());
        window.resize_floating(first);
        poll(&mut window);
        window.resize_floating(original);
        window.resize_floating(last);
        poll(&mut window);
        assert_eq!(window.bounds, original);

        present(&mut client, first);
        poll(&mut window);
        assert_eq!(window.bounds, first);
        assert_eq!(window.peer.frame.as_ref().unwrap().size, first.size);
        poll(&mut window);
        present(&mut client, last);
        poll(&mut window);
        assert_eq!(window.bounds, last);
        assert_eq!(window.peer.frame.as_ref().unwrap().size, last.size);
        assert!(window.pending_resize.is_none());
    }

    #[test]
    fn growing_from_top_left_keeps_opposite_edges_fixed_at_work_limits() {
        let start = Rectangle::new((50, 80).into(), (600, 400).into());
        let work = Rectangle::new((0, 20).into(), (800, 600).into());
        let edges = Edges {
            top: true,
            left: true,
            ..Default::default()
        };
        let result = edges.resize(start, (-900, -200).into(), work);
        assert_eq!(result.loc.y, work.loc.y);
        assert_eq!(result.size.w, work.size.w);
        assert_eq!(result.loc.x + result.size.w, 650);
        assert_eq!(result.loc.y + result.size.h, 480);
    }

    #[test]
    fn resizing_from_top_keeps_bottom_anchored_when_clamped() {
        let start = Rectangle::new((50, 80).into(), (600, 400).into());
        let edges = Edges {
            top: true,
            ..Default::default()
        };
        let result = edges.resize(
            start,
            (0, 567).into(),
            Rectangle::from_size((1200, 800).into()),
        );
        assert_eq!(result.loc.y + result.size.h, start.loc.y + start.size.h);
        assert_eq!(result.size.h, MIN_HEIGHT);
    }
}
