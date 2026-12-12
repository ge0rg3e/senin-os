use super::{Point, Rectangle, Window};
use std::time::{Duration, Instant};

// Exact critically damped response. Elapsed time keeps the path independent of frame rate.
const RATE: f32 = 32.0;

#[derive(Clone, Copy)]
pub(super) struct Motion {
    start: Instant,
    target: Rectangle,
    offset: [f32; 4],
    speed: [f32; 4],
}

fn components(rect: Rectangle) -> [i32; 4] {
    [rect.loc.x, rect.loc.y, rect.size.w, rect.size.h]
}

impl Motion {
    fn new(start: Instant, from: Rectangle, target: Rectangle, mut speed: [f32; 4]) -> Self {
        let a = components(from);
        let b = components(target);
        let offset = std::array::from_fn(|i| (a[i] - b[i]) as f32);
        for (v, d) in speed.iter_mut().zip(offset) {
            // A fast reversal should never carry a small window through zero width.
            let cap = (d.abs() * RATE).min(3600.0);
            *v = v.clamp(-cap, cap);
        }
        Self {
            start,
            target,
            offset,
            speed,
        }
    }

    fn sample(&self, now: Instant) -> (Rectangle, [f32; 4], bool) {
        let t = now.saturating_duration_since(self.start).as_secs_f32();
        let decay = (-RATE * t).exp();
        let mut values = components(self.target);
        let mut velocity = [0.0; 4];
        let mut settled = true;
        for i in 0..4 {
            let slope = self.speed[i] + RATE * self.offset[i];
            let distance = (self.offset[i] + slope * t) * decay;
            velocity[i] = (self.speed[i] - RATE * slope * t) * decay;
            values[i] += distance.round() as i32;
            settled &= distance.abs() < 0.5 && velocity[i].abs() < 16.0;
        }
        let [x, y, w, h] = values;
        (
            Rectangle::new((x, y).into(), (w.max(1), h.max(1)).into()),
            velocity,
            settled,
        )
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Velocity {
    last: Option<(Instant, Point)>,
    speed: [f32; 2],
}

impl Velocity {
    pub fn track(&mut self, point: Point) {
        let now = Instant::now();
        if let Some((then, previous)) = self.last {
            let dt = now.duration_since(then).as_secs_f32().max(0.001);
            let d = point - previous;
            for (v, delta) in self.speed.iter_mut().zip([d.x, d.y]) {
                let weight = 1.0 - (-dt * 55.0).exp();
                *v += weight * (delta as f32 / dt - *v);
            }
        }
        self.last = Some((now, point));
    }

    fn release(self, now: Instant) -> [f32; 4] {
        let mut result = [0.0; 4];
        if let Some((then, _)) = self.last {
            let age = now.saturating_duration_since(then);
            if age < Duration::from_millis(90) {
                let decay = (-age.as_secs_f32() * 32.0).exp();
                result[0] = self.speed[0] * decay;
                result[1] = self.speed[1] * decay;
            }
        }
        result
    }
}

#[derive(Default)]
pub(super) struct Lift {
    value: f32,
    last: Option<Instant>,
}

impl Window {
    pub fn lift_amount(&self) -> u8 {
        (self.lift.value * 255.0).round() as u8
    }
    pub fn lifting(&self, held: bool) -> bool {
        self.lift.value != if held { 1.0 } else { 0.0 }
    }
    pub fn advance_lift(&mut self, now: Instant, held: bool, immediate: bool) -> bool {
        if !self.lifting(held) {
            self.lift.last = None;
            return false;
        }
        let dt = self.lift.last.replace(now).map_or(1.0 / 90.0, |t| {
            now.saturating_duration_since(t).as_secs_f32()
        });
        let target = if held { 1.0 } else { 0.0 };
        self.lift.value = if immediate {
            target
        } else {
            target + (self.lift.value - target) * (-dt * 30.0).exp()
        };
        if (self.lift.value - target).abs() < 0.01 {
            self.lift.value = target;
            self.lift.last = None;
        }
        true
    }

    // Translate an ongoing untile animation with the pointer without restarting its clock.
    pub fn follow_drag(&mut self, previous: Rectangle) {
        if let Some(motion) = &mut self.motion {
            let delta = self.bounds.loc - motion.target.loc;
            motion.target = self.bounds;
            self.bounds = Rectangle::new(previous.loc + delta, previous.size);
        }
    }

    pub fn transitioning(&self) -> bool {
        self.motion.is_some()
    }

    pub fn transition(&mut self, from: Rectangle, release: Velocity, immediate: bool) {
        let now = Instant::now();
        let speed = self
            .motion
            .take()
            .map_or_else(|| release.release(now), |m| m.sample(now).1);
        if !immediate && self.visible() && from != self.bounds {
            self.motion = Some(Motion::new(now, from, self.bounds, speed));
            self.bounds = from;
        }
    }

    pub fn end_transition(&mut self) {
        if let Some(motion) = self.motion.take() {
            self.bounds = motion.target;
        }
    }

    pub fn interrupt(&mut self) {
        self.motion = None;
    }

    pub fn advance(&mut self, now: Instant, immediate: bool) -> bool {
        let Some(motion) = self.motion else {
            return false;
        };
        let (bounds, _, settled) = motion.sample(now);
        if immediate || settled || !self.visible() {
            self.end_transition();
        } else {
            self.bounds = bounds;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spring_starts_at_visible_bounds_and_lands_at_exact_target() {
        let start = Instant::now();
        let a = Rectangle::new((220, 80).into(), (900, 600).into());
        let b = Rectangle::new((0, 0).into(), (640, 726).into());
        let motion = Motion::new(start, a, b, [0.0; 4]);
        assert_eq!(motion.sample(start).0, a);
        let (mid, v, done) = motion.sample(start + Duration::from_millis(60));
        assert!(!done && mid.loc.x > 0 && mid.loc.x < 220 && v[0] < 0.0);
        let (end, _, done) = motion.sample(start + Duration::from_millis(400));
        assert!(done);
        assert_eq!(end, b);
        let reverse = Motion::new(start, mid, a, v);
        assert_eq!(reverse.sample(start).0, mid);
        assert_eq!(reverse.sample(start).1[0], v[0]);
    }
}
