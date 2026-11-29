use std::time::{Duration, Instant};

pub const DWELL: Duration = Duration::from_millis(500);
const SNAP_DELAY: Duration = Duration::from_millis(90);
const SPRING: f32 = 30.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rail {
    Timeline,
    Tabs,
}

pub struct Dial {
    pub rail: Rail,
    pub position: f32,
    target: f32,
    velocity: f32,
    last_frame: Instant,
    last_input: Option<Instant>,
}

impl Dial {
    pub fn new(rail: Rail, index: usize) -> Self {
        Self {
            rail,
            position: index as f32,
            target: index as f32,
            velocity: 0.0,
            last_frame: Instant::now(),
            last_input: None,
        }
    }

    pub fn index(&self, len: usize) -> usize {
        (self.position.round() as usize).min(len.saturating_sub(1))
    }

    pub fn scroll(&mut self, delta: f32, len: usize, reduced: bool, precise: bool) {
        let target = if precise && !reduced {
            self.target + delta
        } else {
            self.target.round() + delta.signum()
        };
        self.target = target.clamp(0.0, len.saturating_sub(1) as f32);
        self.last_input = Some(Instant::now());
        if reduced {
            self.position = self.target;
        }
    }

    pub fn step(&mut self, now: Instant) -> bool {
        let dt = now.duration_since(self.last_frame).as_secs_f32().min(0.05);
        self.last_frame = now;
        if self
            .last_input
            .is_some_and(|time| now.duration_since(time) >= SNAP_DELAY)
        {
            self.target = self.target.round();
            self.last_input = None;
        }
        // Closed form critically damped spring, independent of display refresh rate.
        let displacement = self.position - self.target;
        let rate = self.velocity + SPRING * displacement;
        let decay = (-SPRING * dt).exp();
        self.position = self.target + (displacement + rate * dt) * decay;
        self.velocity = (self.velocity - SPRING * rate * dt) * decay;
        if (self.position - self.target).abs() < 0.002 && self.velocity.abs() < 0.02 {
            self.position = self.target;
            self.velocity = 0.0;
        }
        self.last_input.is_some() || self.velocity != 0.0 || self.position != self.target
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precision_scroll_clamps_and_snaps_to_an_item() {
        let mut dial = Dial::new(Rail::Timeline, 1);
        dial.scroll(1.74, 5, false, true);
        let now = Instant::now();
        for step in 1..50 {
            dial.step(now + Duration::from_millis(step * 16));
        }
        assert_eq!(dial.index(5), 3);
        assert_eq!(dial.position, 3.0);
        dial.scroll(-30.0, 5, false, true);
        for step in 50..100 {
            dial.step(now + Duration::from_millis(step * 16));
        }
        assert_eq!(dial.position, 0.0);
    }

    #[test]
    fn wheel_notches_and_reduced_motion_advance_one_tab() {
        let mut dial = Dial::new(Rail::Tabs, 1);
        dial.scroll(4.0, 3, true, false);
        assert_eq!(dial.index(3), 2);
        dial.scroll(-0.1, 3, true, true);
        assert_eq!(dial.index(3), 1);
    }
}
