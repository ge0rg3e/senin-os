use std::time::Instant;

#[derive(Default)]
pub(super) struct Slide {
    progress: f64,
    velocity: f64,
    target: f64,
    since: Option<Instant>,
}

impl Slide {
    pub fn shown() -> Self {
        Self {
            progress: 1.0,
            target: 1.0,
            ..Self::default()
        }
    }

    pub fn showing(&self) -> bool {
        self.target == 1.0
    }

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

    pub fn advance(&mut self, now: Instant, immediate: bool) {
        let Some(previous) = self.since else { return };
        if immediate {
            self.finish();
            return;
        }
        let dt = now.saturating_duration_since(previous).as_secs_f64();
        // Critically damped spring with a closed-form step. Retargeting keeps
        // both the presented position and velocity.
        let rate = 28.0;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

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
