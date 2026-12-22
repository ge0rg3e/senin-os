use std::time::Instant;

#[derive(Default)]
pub(super) struct Slide {
    progress: f64,
    velocity: f64,
    target: f64,
    since: Option<Instant>,
}

impl Slide {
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

    pub fn advance_fade(&mut self, now: Instant, immediate: bool) {
        // A cold GPU can spend several frames preparing its first backdrop.
        // Keep enough intermediate frames to see the fade after a stall.
        if let Some(previous) = &mut self.since {
            let max_step = std::time::Duration::from_secs_f64(1. / 30.);
            if now.saturating_duration_since(*previous) > max_step {
                *previous = now - max_step;
            }
        }
        self.advance(now, immediate);
    }

    pub fn advance(&mut self, now: Instant, immediate: bool) {
        let Some(previous) = self.since else { return };
        if immediate {
            self.finish();
            return;
        }
        let dt = now.saturating_duration_since(previous).as_secs_f64();
        // Critically damped spring with a closed-form step. Retargeting keeps
        // both the presented position and velocity.
        // A critically damped Apple-style response. The lower rate gives
        // panels enough time to settle without feeling slow or springy.
        let rate = 20.0;
        let distance = self.progress - self.target;
        let coefficient = self.velocity + rate * distance;
        let decay = (-rate * dt).exp();
        self.progress = self.target + (distance + coefficient * dt) * decay;
        self.velocity = (self.velocity - rate * coefficient * dt) * decay;
        if (self.progress - self.target).abs() < 0.005 && self.velocity.abs() < 0.12 {
            self.finish();
        } else {
            self.since = Some(now);
        }
    }

    pub fn offset(&self, distance: i32) -> i32 {
        ((1.0 - self.progress.clamp(0.0, 1.0)) * f64::from(distance)).round() as i32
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
        if (self.slide.target > 0.) != open {
            self.slide.set_visible(open, now, immediate);
        } else {
            self.slide.advance(now, immediate);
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
        if let Some(p) = panel {
            self.last = Some((p.bounds, p.image.clone()));
        }
        let (bounds, image) = self.last.as_ref()?;
        let mut bounds = *bounds;
        bounds.loc.y += self.slide.offset(travel);
        Some(super::Panel {
            bounds,
            image,
            opacity: self.slide.opacity(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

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
