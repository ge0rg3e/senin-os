use super::View;
use std::time::{Duration, Instant};

// Use a time limit so the last frame always lands on exact pixel boundaries.
const SETTLE: Duration = Duration::from_millis(250);
#[derive(Clone, Copy)]
struct Spring {
    target: f32,
    start: Option<Instant>,
    offset: f32,
    velocity: f32,
}
impl Spring {
    fn at(target: f32) -> Self {
        Self {
            target,
            start: None,
            offset: 0.,
            velocity: 0.,
        }
    }
    fn sample(&self, now: Instant) -> (f32, f32) {
        let Some(start) = self.start else {
            return (self.target, 0.);
        };
        let elapsed = now.saturating_duration_since(start);
        if elapsed >= SETTLE {
            return (self.target, 0.);
        }
        let (distance, speed) =
            senin_ui::spring_response(self.offset, self.velocity, elapsed.as_secs_f32());
        (self.target + distance, speed)
    }
    fn retarget(&mut self, now: Instant, target: f32, instant: bool) {
        if instant {
            *self = Self::at(target)
        } else if self.target != target {
            let (value, velocity) = self.sample(now);
            *self = Self {
                target,
                start: Some(now),
                offset: value - target,
                velocity,
            };
        }
    }
    fn advance(&mut self, now: Instant) -> f32 {
        if self
            .start
            .is_some_and(|s| now.saturating_duration_since(s) >= SETTLE)
        {
            self.start = None
        }
        self.sample(now).0
    }
}
pub struct Motion {
    view: Spring,
    modal: Spring,
    filters: [Spring; 4],
    pub indicator: f32,
    pub openness: f32,
    pub fill: [f32; 4],
}
impl Default for Motion {
    fn default() -> Self {
        Self {
            view: Spring::at(0.),
            modal: Spring::at(0.),
            filters: [Spring::at(1.); 4],
            indicator: 0.,
            openness: 0.,
            fill: [1.; 4],
        }
    }
}
impl Motion {
    pub fn update(
        &mut self,
        now: Instant,
        view: View,
        open: bool,
        visible: [bool; 4],
        instant: bool,
    ) {
        self.view.retarget(now, view as usize as f32, instant);
        self.modal.retarget(now, u8::from(open) as f32, instant);
        for (filter, on) in self.filters.iter_mut().zip(visible) {
            filter.retarget(now, u8::from(on) as f32, instant)
        }
        self.advance(now);
    }
    pub fn advance(&mut self, now: Instant) {
        self.indicator = self.view.advance(now).clamp(0., 2.);
        self.openness = self.modal.advance(now).clamp(0., 1.);
        for (v, spring) in self.fill.iter_mut().zip(&mut self.filters) {
            *v = spring.advance(now).clamp(0., 1.);
        }
    }
    pub fn running(&self) -> bool {
        self.view.start.is_some()
            || self.modal.start.is_some()
            || self.filters.iter().any(|s| s.start.is_some())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reversal_preserves_position_and_velocity() {
        let t = Instant::now();
        let mut s = Spring::at(0.);
        s.retarget(t, 1., false);
        let turn = t + Duration::from_millis(50);
        let (position, speed) = s.sample(turn);
        assert!(position > 0. && position < 1. && speed > 0.);
        s.retarget(turn, 0., false);
        assert_eq!(s.sample(turn), (position, speed));
        assert_eq!(s.advance(turn + SETTLE), 0.);
        assert!(s.start.is_none());
    }
    #[test]
    fn frame_rate_independent_and_immediate_when_requested() {
        let t = Instant::now();
        let mut m = Motion::default();
        m.update(t, View::Agenda, true, [false; 4], false);
        let mut last = 0.;
        for ms in [8, 16, 50, 100, 180, 250] {
            let now = t + Duration::from_millis(ms);
            m.advance(now);
            assert!(m.openness > last);
            assert_eq!(m.openness, m.indicator / 2.);
            last = m.openness;
        }
        assert!(!m.running());
        m.update(t + SETTLE, View::Week, false, [true; 4], false);
        assert!(m.running());
        m.update(t + SETTLE, View::Week, false, [true; 4], true);
        assert!(!m.running());
        assert_eq!((m.openness, m.indicator, m.fill), (0., 1., [1.; 4]));
    }
}
