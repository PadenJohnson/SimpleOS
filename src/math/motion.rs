//! Motion: how things move on the screen so it feels natural, the same everywhere.
//!
//! - **Easing curves** (CSS's cubic-bezier: the curve from (0, 0) to (1, 1) through two
//!   handles): how far along something is at each moment of a set time. Things that appear
//!   decelerate (quick at first, settling gently), things that leave accelerate.
//! - **A spring**: something that follows a target that may move again before it gets
//!   there (a list scrolled by the wheel, then scrolled again), critically damped so it
//!   settles as fast as it can without overshooting, stepped exactly (any frame rate, any
//!   pause between frames, the same path).

/// A cubic-bezier easing curve: handles (x1, y1) and (x2, y2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ease {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
}

/// Quick at first, settling gently: for what appears or moves into place.
pub const DECELERATE: Ease = Ease { x1: 0.0, y1: 0.0, x2: 0.2, y2: 1.0 };
/// Gentle at first, then quick: for what leaves.
pub const ACCELERATE: Ease = Ease { x1: 0.3, y1: 0.0, x2: 1.0, y2: 1.0 };
/// Gentle at both ends: for what moves from one place to another while being watched.
pub const STANDARD: Ease = Ease { x1: 0.2, y1: 0.0, x2: 0.0, y2: 1.0 };
/// CSS's "ease".
pub const EASE: Ease = Ease { x1: 0.25, y1: 0.1, x2: 0.25, y2: 1.0 };

impl Ease {
    fn bez(a: f32, b: f32, t: f32) -> f32 {
        // The curve's coordinate at t, with its ends at 0 and 1.
        let mt = 1.0 - t;
        3.0 * mt * mt * t * a + 3.0 * mt * t * t * b + t * t * t
    }

    fn slope(a: f32, b: f32, t: f32) -> f32 {
        let mt = 1.0 - t;
        3.0 * mt * mt * a + 6.0 * mt * t * (b - a) + 3.0 * t * t * (1.0 - b)
    }

    /// How far along (0 to 1, perhaps a little past for curves that overshoot) at time `u`
    /// (0 to 1): the curve's height where it is `u` across (Newton's method, falling back
    /// on halving where the curve is too flat for it).
    pub fn at(&self, u: f32) -> f32 {
        let u = u.clamp(0.0, 1.0);
        if u == 0.0 || u == 1.0 {
            return u;
        }
        let mut t = u;
        for _ in 0..8 {
            let x = Self::bez(self.x1, self.x2, t) - u;
            if x.abs() < 1e-6 {
                return Self::bez(self.y1, self.y2, t);
            }
            let d = Self::slope(self.x1, self.x2, t);
            if d.abs() < 1e-6 {
                break;
            }
            t = (t - x / d).clamp(0.0, 1.0);
        }
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        t = u;
        for _ in 0..30 {
            let x = Self::bez(self.x1, self.x2, t);
            if (x - u).abs() < 1e-6 {
                break;
            }
            if x < u {
                lo = t;
            } else {
                hi = t;
            }
            t = (lo + hi) / 2.0;
        }
        Self::bez(self.y1, self.y2, t)
    }

    /// The same for a moment `elapsed` into something lasting `total` (any units).
    pub fn at_time(&self, elapsed: u64, total: u64) -> f32 {
        if total == 0 {
            return 1.0;
        }
        self.at(elapsed.min(total) as f32 / total as f32)
    }
}

/// A critically damped spring: `value` follows a target, its speed carried over when the
/// target moves.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    /// How stiff (its natural frequency, per second).
    omega: f32,
}

impl Spring {
    /// A spring at `value` that settles (to within a thousandth of the way) in about
    /// `settle` seconds.
    pub fn new(value: f32, settle: f32) -> Spring {
        // e^(-ωt)(1 + ωt) = 0.001 at ωt ≈ 9.23.
        Spring { value, velocity: 0.0, omega: 9.23 / settle.max(1e-3) }
    }

    /// `dt` seconds on, towards `target` (exactly: x(t) = target + (c1 + c2 t) e^(-ωt)).
    pub fn step(&mut self, target: f32, dt: f32) {
        let w = self.omega;
        let c1 = self.value - target;
        let c2 = self.velocity + w * c1;
        let e = libm::expf(-w * dt.max(0.0));
        self.value = target + (c1 + c2 * dt) * e;
        self.velocity = (c2 - w * (c1 + c2 * dt)) * e;
    }

    /// Whether it's come to rest at `target` (within `close`, and barely moving).
    pub fn settled(&self, target: f32, close: f32) -> bool {
        (self.value - target).abs() <= close && self.velocity.abs() <= close * self.omega
    }
}
