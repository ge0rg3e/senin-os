use std::time::{Duration, Instant};

use super::{Desktop, Rectangle, Scene, Window, WindowId};
use crate::{
    render::Surface,
    windows::{paint_shadow, Corners},
};

const OPEN: Duration = Duration::from_millis(190);
const CLOSE: Duration = Duration::from_millis(165);

// Only the front window animates. A new launch or a click supersedes the
// previous effect. A retiring surface has no socket, task or input target.
pub(super) struct Transition {
    pub id: WindowId,
    pub native: bool,
    target: Rectangle,
    corners: Corners,
    start: Option<Instant>,
    from: f32,
    progress: f32,
    pub last_frame: Option<Surface>,
}

impl Transition {
    pub fn open(window: &Window) -> Self {
        Self {
            id: window.id,
            native: !window.peer.is_wayland(),
            target: window.bounds,
            corners: window.corners(),
            start: None,
            from: 0.,
            progress: 0.,
            last_frame: None,
        }
    }

    pub fn close(window: &mut Window, current: Option<&Self>) -> Option<Self> {
        let mut t = Self::open(window);
        t.from = current
            .filter(|t| t.id == window.id)
            .map_or(1., |t| t.progress);
        t.progress = t.from;
        t.last_frame = Some(window.peer.frame.take()?);
        Some(t)
    }

    pub fn closing(&self) -> bool {
        self.last_frame.is_some()
    }

    fn advance(&mut self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(*self.start.get_or_insert(now));
        let duration = if self.closing() { CLOSE } else { OPEN };
        let t = (elapsed.as_secs_f32() / duration.as_secs_f32()).min(1.);
        self.progress = if self.closing() {
            self.from * (1. - t * t * (2. - t))
        } else {
            1. - (1. - t).powi(3)
        };
        elapsed < duration
    }

    pub(super) fn bounds(&self) -> Rectangle {
        let mut b = self.target;
        let amount = 1. - self.progress;
        let inset = |size: i32| (size as f32 * 0.024 * amount).round() as i32;
        let (x, y) = (inset(b.size.w), inset(b.size.h));
        b.loc.x += x;
        b.loc.y += y + (10. * amount).round() as i32;
        b.size.w -= 2 * x;
        b.size.h -= 2 * y;
        b
    }

    pub fn regions(&self) -> Vec<Rectangle> {
        self.corners.regions(self.bounds())
    }

    pub fn draw(&self, scene: &mut impl Scene, frame: &Surface, external: bool, shadows: bool) {
        // X11 bounding shapes are binary. Never blend the wallpaper into
        // another application's pixels through a desktop cutout.
        let opacity = if external {
            255
        } else {
            (255. * self.progress).round() as u8
        };
        if opacity == 0 {
            return;
        }
        let bounds = self.bounds();
        if shadows && self.corners != Corners::default() {
            paint_shadow(
                scene,
                bounds,
                (215. * self.progress).round() as u8,
                self.corners,
            );
        }
        scene.rounded(bounds, self.corners, |scene| {
            scene.surface(self.id, bounds, frame, bounds, opacity);
        });
    }
}

impl Desktop {
    pub(super) fn visual_bounds(&self, window: &Window) -> Rectangle {
        self.lifecycle
            .as_ref()
            .filter(|t| t.id == window.id)
            .map_or(window.bounds, Transition::bounds)
    }

    pub(super) fn advance_lifecycle(&mut self, now: Instant, immediate: bool) {
        let Some(t) = &mut self.lifecycle else { return };
        let stale = !t.closing()
            && !self
                .windows
                .iter()
                .any(|w| w.id == t.id && w.visible() && w.bounds == t.target && !w.transitioning());
        if immediate || stale || !t.advance(now) {
            self.lifecycle = None;
        }
        self.redraw = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opens_at_first_presentation_and_closes_from_current_progress() {
        let target = Rectangle::new((20, 30).into(), (900, 620).into());
        let mut t = Transition {
            id: 1,
            native: true,
            target,
            corners: Corners::uniform(18),
            start: None,
            from: 0.,
            progress: 0.,
            last_frame: None,
        };
        let start = Instant::now();
        assert!(t.advance(start));
        assert!(t.bounds().size.w < target.size.w);
        assert!(t.advance(start + OPEN / 3));
        let mid = t.bounds();
        assert!(!t.advance(start + OPEN));
        assert_eq!(t.bounds(), target);
        t.advance(start + OPEN / 3);
        t.from = t.progress;
        t.start = None;
        t.last_frame = Some(Surface::default());
        assert!(t.advance(start));
        assert_eq!(t.bounds(), mid);
        assert!(t.advance(start + CLOSE / 2));
        assert!(t.bounds().size.w < mid.size.w);
        assert!(!t.advance(start + CLOSE));
        assert_eq!(t.progress, 0.);
    }
}
