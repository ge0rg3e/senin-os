use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PanelKind {
    Launcher,
    Appearance,
}

#[derive(Default)]
pub(super) struct PanelMotion {
    pub kind: Option<PanelKind>,
    spring: Slide,
}

#[derive(Default)]
pub(super) struct Slide {
    progress: f64,
    velocity: f64,
    target: f64,
    since: Option<Instant>,
}

impl PanelMotion {
    pub fn retarget(&mut self, target: Option<PanelKind>, now: Instant, immediate: bool) {
        self.advance(now, immediate);
        if let Some(kind) = target {
            self.kind = Some(kind);
        }
        self.spring.set_visible(target.is_some(), now, immediate);
        self.clear_hidden();
    }

    pub fn active(&self) -> bool {
        self.spring.active()
    }

    pub fn advance(&mut self, now: Instant, immediate: bool) {
        self.spring.advance(now, immediate);
        self.clear_hidden();
    }

    pub fn offset(&self) -> i32 {
        self.spring.offset(7)
    }

    pub fn opacity(&self) -> u8 {
        (self.spring.progress.clamp(0.0, 1.0) * 255.0).round() as u8
    }

    fn clear_hidden(&mut self) {
        if !self.spring.active() && self.spring.progress == 0.0 {
            self.kind = None;
        }
    }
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
        let mut motion = PanelMotion::default();
        motion.retarget(Some(PanelKind::Launcher), now, false);
        let middle = now + Duration::from_millis(70);
        motion.advance(middle, false);
        let progress = motion.spring.progress;
        let velocity = motion.spring.velocity;
        motion.retarget(None, middle, false);
        assert_eq!(
            (motion.spring.progress, motion.spring.velocity),
            (progress, velocity)
        );
        motion.advance(middle + Duration::from_millis(500), false);
        assert!(motion.kind.is_none());
        assert!(!motion.active());
    }
}
