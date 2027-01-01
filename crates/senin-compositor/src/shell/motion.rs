use std::time::Instant;

#[derive(Clone, Default)]
pub(crate) struct Slide {
    progress: f64,
    velocity: f64,
    target: f64,
    since: Option<Instant>,
}

impl Slide {
    const SETTLE: f64 = 0.005;
    pub fn set_visible(&mut self, visible: bool, now: Instant, immediate: bool) {
        self.advance(now, immediate);
        self.target = if visible { 1.0 } else { 0.0 };
        if immediate || (self.progress == self.target && self.velocity == 0.0) {
            self.finish();
        } else {
            self.since = Some(now);
        }
    }

    pub fn active(&self) -> bool {
        self.since.is_some()
    }

    fn limit_step(&mut self, now: Instant) {
        // A cold GPU can spend several frames preparing its first backdrop.
        // Keep enough intermediate frames to see the fade after a stall.
        if let Some(previous) = &mut self.since {
            let max_step = std::time::Duration::from_secs_f64(1. / 30.);
            if now.saturating_duration_since(*previous) > max_step {
                *previous = now - max_step;
            }
        }
    }

    pub(crate) fn advance_taskbar(&mut self, open: bool, now: Instant, immediate: bool) {
        self.limit_step(now);
        if (self.target > 0.) != open {
            self.set_visible(open, now, immediate);
        } else {
            self.advance(now, immediate);
        }
    }

    pub fn advance_fade(&mut self, now: Instant, immediate: bool) {
        self.limit_step(now);
        self.advance(now, immediate);
    }

    pub fn advance(&mut self, now: Instant, immediate: bool) {
        self.step(now, immediate, 20.);
    }

    fn step(&mut self, now: Instant, immediate: bool, rate: f64) {
        let Some(previous) = self.since else { return };
        if immediate {
            self.finish();
            return;
        }
        let dt = now.saturating_duration_since(previous).as_secs_f64();
        // Critically damped spring with a closed-form step. Retargeting keeps
        // both the presented position and velocity.
        let distance = self.progress - self.target;
        let coefficient = self.velocity + rate * distance;
        let decay = (-rate * dt).exp();
        self.progress = self.target + (distance + coefficient * dt) * decay;
        self.velocity = (self.velocity - rate * coefficient * dt) * decay;
        if (self.progress - self.target).abs() < Self::SETTLE && self.velocity.abs() < 0.12 {
            self.finish();
        } else {
            self.since = Some(now);
        }
    }

    pub fn offset(&self, distance: i32) -> i32 {
        ((1.0 - self.progress.clamp(0.0, 1.0)) * f64::from(distance)).round() as i32
    }

    // Reach the physical edge before the spring settles. Its remaining
    // tolerance can otherwise leave several pixels of a tall menu on screen.
    pub fn edge_offset(&self, distance: i32) -> i32 {
        let p = (self.progress - Self::SETTLE) / (1.0 - 2.0 * Self::SETTLE);
        ((1.0 - p.clamp(0.0, 1.0)) * f64::from(distance)).round() as i32
    }

    pub fn opacity(&self) -> u8 {
        (self.progress.clamp(0.0, 1.0) * 255.0).round() as u8
    }

    fn finish(&mut self) {
        self.progress = self.target;
        self.velocity = 0.0;
        self.since = None;
    }
}

// Retain the last texture through dismissal. A closing popup never captures input.
#[derive(Default)]
pub(super) struct Popup {
    slide: Slide,
    last: Option<(super::Rectangle, super::Image)>,
}

impl Popup {
    pub fn opacity(&self) -> u8 {
        self.slide.opacity()
    }

    pub fn last_bounds(&self) -> Option<super::Rectangle> {
        self.last.as_ref().map(|(bounds, _)| *bounds)
    }

    pub fn active(&self, open: bool) -> bool {
        self.slide.active() || (self.slide.target > 0.) != open
    }

    pub fn advance(&mut self, open: bool, now: Instant, immediate: bool) {
        self.advance_at_rate(open, now, immediate, 20.);
    }

    pub fn advance_taskbar(&mut self, open: bool, now: Instant, immediate: bool) {
        self.slide.advance_taskbar(open, now, immediate);
        if !open && !self.slide.active() {
            self.last = None;
        }
    }

    pub fn advance_banner(&mut self, open: bool, now: Instant, immediate: bool) {
        self.slide.limit_step(now);
        self.advance_at_rate(open, now, immediate, if open { 26. } else { 34. });
    }

    pub fn advance_preview(&mut self, open: bool, now: Instant, immediate: bool) {
        self.advance_at_rate(open, now, immediate, if open { 36. } else { 54. });
    }

    pub fn offset(&self, travel: i32) -> i32 {
        self.slide.offset(travel)
    }

    fn advance_at_rate(&mut self, open: bool, now: Instant, immediate: bool, rate: f64) {
        if (self.slide.target > 0.) != open {
            self.slide.set_visible(open, now, immediate);
        } else {
            self.slide.step(now, immediate, rate);
        }
        if !open && !self.slide.active() {
            self.last = None;
        }
    }

    pub fn present(
        &mut self,
        panel: Option<super::Panel<'_>>,
        travel: i32,
    ) -> Option<super::Panel<'_>> {
        self.animated_panel(panel, travel, false)
    }

    pub fn present_taskbar(
        &mut self,
        panel: Option<super::Panel<'_>>,
        bar_y: i32,
    ) -> Option<super::Panel<'_>> {
        // Closing uses the retained image after the live panel disappears.
        let bounds = panel
            .as_ref()
            .map(|p| p.bounds)
            .or_else(|| self.last_bounds())?;
        self.present_edge(panel, bar_y - bounds.loc.y)
    }

    pub fn present_banner(&mut self, panel: Option<super::Panel<'_>>) -> Option<super::Panel<'_>> {
        let bounds = panel
            .as_ref()
            .map(|p| p.bounds)
            .or_else(|| self.last_bounds())?;
        self.present_edge(panel, -bounds.loc.y - bounds.size.h)
    }

    pub fn present_edge(
        &mut self,
        panel: Option<super::Panel<'_>>,
        travel: i32,
    ) -> Option<super::Panel<'_>> {
        self.animated_panel(panel, travel, true)
    }

    fn animated_panel(
        &mut self,
        panel: Option<super::Panel<'_>>,
        travel: i32,
        edge: bool,
    ) -> Option<super::Panel<'_>> {
        if let Some(p) = panel {
            self.last = Some((p.bounds, p.image.clone()));
        }
        let (bounds, image) = self.last.as_ref()?;
        let mut bounds = *bounds;
        let slide_y = if edge {
            self.slide.edge_offset(travel)
        } else {
            self.slide.offset(travel)
        };
        bounds.loc.y += slide_y;
        Some(super::Panel {
            bounds,
            image,
            slide_y: if edge { slide_y } else { 0 },
            opacity: if edge { 255 } else { self.slide.opacity() },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn taskbar_slide_keeps_backdrop_fixed_on_open_and_close() {
        let start = Instant::now();
        let mut popup = Popup::default();
        let bounds = super::super::Rectangle::new((10, 40).into(), (20, 60).into());
        let image = crate::render::Image::new(bounds.size, vec![255; 20 * 60 * 4]);
        let panel = || super::super::Panel {
            bounds,
            image: &image,
            slide_y: 0,
            opacity: 255,
        };
        let bar_y = 116;
        popup.advance_taskbar(true, start, false);
        assert_eq!(
            popup
                .present_taskbar(Some(panel()), bar_y)
                .unwrap()
                .bounds
                .loc
                .y,
            bar_y
        );
        let mid = start + Duration::from_millis(32);
        popup.advance_taskbar(true, mid, false);
        let moving = popup.present_taskbar(Some(panel()), bar_y).unwrap();
        assert_eq!(moving.resting_bounds(), bounds);
        assert_eq!(moving.opacity, 255);
        let y = moving.bounds.loc.y;
        assert!((bounds.loc.y + 1..bar_y).contains(&y));
        popup.advance_taskbar(false, mid, false);
        assert_eq!(popup.present_taskbar(None, bar_y).unwrap().bounds.loc.y, y);
        popup.advance_taskbar(false, mid + Duration::from_millis(32), false);
        assert_eq!(
            popup.present_taskbar(None, bar_y).unwrap().resting_bounds(),
            bounds
        );
        popup.advance_taskbar(false, mid + Duration::from_millis(64), true);
        assert!(popup.present_taskbar(None, bar_y).is_none());
        popup.advance_taskbar(true, mid + Duration::from_millis(80), true);
        assert_eq!(
            popup.present_taskbar(Some(panel()), bar_y).unwrap().bounds,
            bounds
        );
    }

    #[test]
    fn banner_reverses_from_above_and_respects_reduced_motion() {
        let start = Instant::now();
        let mut popup = Popup::default();
        popup.advance_banner(true, start, false);
        let mid = start + Duration::from_millis(65);
        popup.advance_banner(true, mid, false);
        let travel = -90;
        let offset = popup.offset(travel);
        assert!((travel + 1..0).contains(&offset));
        popup.advance_banner(false, mid, false);
        assert_eq!(popup.offset(travel), offset);
        popup.advance_banner(false, mid, true);
        assert_eq!(popup.opacity(), 0);
        assert_eq!(popup.offset(travel), travel);
        popup.advance_banner(true, mid, true);
        assert_eq!(popup.offset(travel), 0);
    }

    #[test]
    fn preview_reverses_without_jumping_and_settles_quickly() {
        let start = Instant::now();
        let mut popup = Popup::default();
        popup.advance_preview(true, start, false);
        let mid = start + Duration::from_millis(65);
        popup.advance_preview(true, mid, false);
        let opacity = popup.opacity();
        assert!((1..255).contains(&opacity));
        popup.advance_preview(false, mid, false);
        assert_eq!(popup.opacity(), opacity);
        popup.advance_preview(false, mid + Duration::from_millis(165), false);
        assert!(!popup.active(false));
        assert_eq!(popup.opacity(), 0);
        popup.advance_preview(true, mid, true);
        assert_eq!(popup.opacity(), 255);
    }

    #[test]
    fn slow_first_frame_preserves_fade_unless_motion_is_reduced() {
        let start = Instant::now();
        let mut fade = Slide::default();
        fade.set_visible(true, start, false);
        let mut now = start + Duration::from_millis(450);
        fade.advance_fade(now, false);
        assert!((1..128).contains(&fade.opacity()));
        for _ in 0..24 {
            now += Duration::from_millis(16);
            fade.advance_fade(now, false);
        }
        assert_eq!(fade.opacity(), 255);
        assert!(!fade.active());
        fade.set_visible(false, now, false);
        fade.advance_fade(now + Duration::from_millis(16), true);
        assert_eq!(fade.opacity(), 0);
        assert!(!fade.active());
    }

    #[test]
    fn reversing_motion_keeps_position_and_velocity() {
        let now = Instant::now();
        let mut motion = Slide::default();
        motion.set_visible(true, now, false);
        let middle = now + Duration::from_millis(70);
        motion.advance(middle, false);
        let progress = motion.progress;
        let velocity = motion.velocity;
        motion.set_visible(false, middle, false);
        assert_eq!((motion.progress, motion.velocity), (progress, velocity));
        motion.advance(middle + Duration::from_millis(500), false);
        assert_eq!(motion.opacity(), 0);
        assert!(!motion.active());
    }
}
