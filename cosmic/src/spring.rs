//! Springs with response and damping ratio, stepped at a fixed 240 Hz substep so motion
//! is the same at any frame rate. A straight port of `spring.js`.

const SUBSTEP: f32 = 1.0 / 240.0;
const MAX_DT: f32 = 0.05;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    pub stiffness: f32,
    pub damping: f32,
}

pub fn params(response: f32, damping_ratio: f32) -> Params {
    let omega = 2.0 * std::f32::consts::PI / response;
    Params {
        stiffness: omega * omega,
        damping: 2.0 * damping_ratio * omega,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub value: f32,
    pub target: f32,
    pub velocity: f32,
    pub precision: f32,
}

impl Spring {
    pub fn new(value: f32) -> Self {
        Self::with_precision(value, 0.1)
    }

    pub fn with_precision(value: f32, precision: f32) -> Self {
        Self {
            value,
            target: value,
            velocity: 0.0,
            precision,
        }
    }

    pub fn step(&mut self, dt: f32, p: Params) {
        let mut left = dt.min(MAX_DT);
        while left > 0.0 {
            let h = SUBSTEP.min(left);
            self.velocity += (p.stiffness * (self.target - self.value) - p.damping * self.velocity) * h;
            self.value += self.velocity * h;
            left -= SUBSTEP;
        }
    }

    pub fn settled(&self) -> bool {
        (self.target - self.value).abs() < self.precision && self.velocity.abs() < self.precision * 10.0
    }

    pub fn snap(&mut self) {
        self.value = self.target;
        self.velocity = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(p: Params, hz: f32, seconds: f32) -> (Spring, f32, Option<f32>) {
        let mut spring = Spring::new(0.0);
        spring.target = 100.0;
        let mut peak = 0.0f32;
        let mut settled_at = None;
        for i in 1..=(hz * seconds) as i32 {
            spring.step(1.0 / hz, p);
            peak = peak.max(spring.value);
            if settled_at.is_none() && spring.settled() {
                settled_at = Some(i as f32 / hz);
            }
        }
        (spring, peak, settled_at)
    }

    #[test]
    fn matches_the_extension() {
        let critical = params(0.28, 1.0);
        let open = params(0.32, 0.8);

        let (_, peak, settled) = run(critical, 120.0, 2.0);
        assert!(peak <= 100.05, "critically damped never overshoots ({peak})");
        assert!(settled.unwrap() < 0.6);

        let (_, peak, settled) = run(open, 120.0, 2.0);
        assert!(peak > 100.5 && peak < 103.0, "small bounce ({peak})");
        assert!(settled.unwrap() < 1.0);

        let (a, _, _) = run(open, 120.0, 0.1);
        let (b, _, _) = run(open, 60.0, 0.1);
        assert!((a.value - b.value).abs() < 0.5, "frame-rate independent");

        let mut stalled = Spring::new(0.0);
        stalled.target = 100.0;
        stalled.step(5.0, open);
        assert!(stalled.value.is_finite() && stalled.value < 100.0);

        let mut interrupted = Spring::new(0.0);
        interrupted.target = 100.0;
        for _ in 0..6 {
            interrupted.step(1.0 / 120.0, open);
        }
        interrupted.target = 0.0;
        interrupted.step(1.0 / 120.0, critical);
        assert!(interrupted.velocity > 0.0, "retargeting keeps momentum");

        let mut bump = Spring::with_precision(1.0, 0.0005);
        bump.velocity = 1.5;
        let mut bump_peak = 1.0f32;
        let mut i = 0;
        while i < 240 && !(i > 10 && bump.settled()) {
            bump.step(1.0 / 120.0, params(0.32, 0.55));
            bump_peak = bump_peak.max(bump.value);
            i += 1;
        }
        assert!(bump_peak > 1.03 && bump_peak < 1.05, "bump peak {bump_peak}");
        assert!(bump.settled());

        let mut fine = Spring::with_precision(1.0, 0.0005);
        fine.target = 0.97;
        assert!(!fine.settled());
    }
}
