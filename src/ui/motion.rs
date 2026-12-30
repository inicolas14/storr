//! Springs, which make things move naturally and can change direction at any moment.

use super::layout::Rect;

/// How quick and how bouncy. Together they settle in about 280 ms, a little past the target first.
const FREQUENCY: f64 = 31.0;
const DAMPING: f64 = 0.74;

/// Longer steps would make the movement inaccurate, or even unstable.
const LONGEST_STEP: f64 = 0.001;

/// Everything has settled well before this many seconds.
const LONG_ENOUGH: f64 = 1.0;

/// A value that moves towards its target.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub value: f64,
    pub target: f64,
    speed: f64,
}

impl Spring {
    pub fn at(value: f64) -> Self {
        Self {
            value,
            target: value,
            speed: 0.0,
        }
    }

    pub fn step(&mut self, seconds: f64) {
        if self.is_still() {
            return;
        }
        let steps = (seconds.min(LONG_ENOUGH) / LONGEST_STEP).ceil().max(1.0);
        let step = seconds.min(LONG_ENOUGH) / steps;
        for _ in 0..steps as u32 {
            let pull = FREQUENCY * FREQUENCY * (self.target - self.value);
            self.speed += (pull - 2.0 * DAMPING * FREQUENCY * self.speed) * step;
            self.value += self.speed * step;
        }
        // Less than half a pixel away, and hardly moving.
        if (self.value - self.target).abs() < 0.5 && self.speed.abs() < 10.0 {
            self.jump();
        }
    }

    pub fn is_still(&self) -> bool {
        self.value == self.target && self.speed == 0.0
    }

    /// Goes straight to the target.
    pub fn jump(&mut self) {
        self.value = self.target;
        self.speed = 0.0;
    }
}

/// A rectangle whose position and size move towards a target.
#[derive(Clone, Debug)]
pub struct MovingRect([Spring; 4]);

impl MovingRect {
    pub fn at(r: Rect) -> Self {
        Self([r.x, r.y, r.w, r.h].map(Spring::at))
    }

    pub fn aim(&mut self, r: Rect) {
        for (spring, target) in self.0.iter_mut().zip([r.x, r.y, r.w, r.h]) {
            spring.target = target;
        }
    }

    pub fn now(&self) -> Rect {
        let [x, y, w, h] = self.0.map(|spring| spring.value);
        Rect {
            x,
            y,
            w: w.max(0.0),
            h: h.max(0.0),
        }
    }

    pub fn target(&self) -> Rect {
        let [x, y, w, h] = self.0.map(|spring| spring.target);
        Rect { x, y, w, h }
    }

    pub fn step(&mut self, seconds: f64) {
        self.0.iter_mut().for_each(|spring| spring.step(seconds));
    }

    pub fn is_still(&self) -> bool {
        self.0.iter().all(Spring::is_still)
    }

    pub fn jump(&mut self) {
        self.0.iter_mut().for_each(Spring::jump);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moving(from: f64, to: f64) -> Spring {
        let mut spring = Spring::at(from);
        spring.target = to;
        spring
    }

    #[test]
    fn settles_in_time() {
        for frames_per_second in [60.0, 20.0] {
            let mut spring = moving(0.0, 400.0);
            let mut time = 0.0;
            while !spring.is_still() {
                spring.step(1.0 / frames_per_second);
                time += 1.0 / frames_per_second;
                assert!(time < 1.0, "never settles");
            }
            assert!((0.2..=0.3 + 1e-9).contains(&time), "took {time} s");
            assert_eq!(spring.value, 400.0);
        }
    }

    #[test]
    fn overshoots_a_little() {
        let mut spring = moving(0.0, 400.0);
        let mut peak: f64 = 0.0;
        while !spring.is_still() {
            spring.step(0.004);
            peak = peak.max(spring.value);
        }
        assert!((404.0..=432.0).contains(&peak), "peaked at {peak}");
    }

    #[test]
    fn survives_a_long_pause() {
        let mut spring = moving(0.0, 400.0);
        spring.step(5.0);
        assert!(spring.is_still());
        assert_eq!(spring.value, 400.0);

        // A computer waking from sleep.
        let mut spring = moving(0.0, 400.0);
        spring.step(1e9);
        assert_eq!(spring.value, 400.0);
    }

    #[test]
    fn starts_still_and_can_jump() {
        assert!(Spring::at(5.0).is_still());
        let mut spring = moving(0.0, 400.0);
        assert!(!spring.is_still());
        spring.jump();
        assert!(spring.is_still());
        assert_eq!(spring.value, 400.0);
    }

    #[test]
    fn rects_move_as_one() {
        let from = Rect {
            x: 0.0,
            y: 10.0,
            w: 50.0,
            h: 20.0,
        };
        let to = Rect {
            x: 100.0,
            y: 0.0,
            w: 0.0,
            h: 40.0,
        };
        let mut rect = MovingRect::at(from);
        assert!(rect.is_still());
        rect.aim(to);
        assert_eq!((rect.now(), rect.target()), (from, to));
        for _ in 0..60 {
            rect.step(0.016);
            assert!(
                rect.now().w >= 0.0,
                "overshooting must not turn it inside out"
            );
        }
        assert_eq!(rect.now(), to);
    }
}
