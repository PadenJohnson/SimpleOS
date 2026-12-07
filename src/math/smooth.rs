//! Smoothing what is measured as it comes in: a finger on a touchpad or a touch screen (the
//! sensor's jitter, without the pointer lagging behind a quick move), a battery's rate of
//! draining (which jumps with every burst of work), a copy's speed (which jumps with every
//! big or small file).
//!
//! - `OneEuro`: the 1€ filter (Casiez, Roussel and Vogel, CHI 2012) for a point: a low-pass
//!   filter whose cut-off rises with the speed, so a still or slow finger is held steady
//!   (jitter is what shows when moving slowly) and a quick one is followed closely (lag is
//!   what shows when moving quickly). The two axes share one speed, so a diagonal stroke is
//!   treated like a straight one.
//! - `Margin`: a small circle a resting finger can wobble in without moving the pointer.
//! - `blend`: an average over time, each reading counting by how long it lasted (the time
//!   constant `tau`), however often readings come.
//! - `Rate`: how fast an amount grows, smoothed that way, and how long until it reaches a
//!   target ("about 4 min left").
//!
//! Only `core`: the touchpad and touch screen code (checked on the host by `tools/hidtest`)
//! uses it as it is.

/// The 1€ filter for a point.
#[derive(Clone, Copy, Debug, Default)]
pub struct OneEuro {
    /// The cut-off when still (Hz): lower is steadier.
    pub min_cutoff: f32,
    /// How much the cut-off rises with speed (Hz per unit a second): higher lags less.
    pub beta: f32,
    /// The cut-off for the speed itself (Hz).
    pub d_cutoff: f32,
    p: Option<(f32, f32)>,
    speed: f32,
}

/// How much of a new reading a low-pass filter with this cut-off takes after `dt` seconds.
#[inline]
fn alpha(cutoff: f32, dt: f32) -> f32 {
    let tau = 1.0 / (2.0 * core::f32::consts::PI * cutoff.max(1e-3));
    1.0 / (1.0 + tau / dt.max(1e-4))
}

impl OneEuro {
    pub const fn new(min_cutoff: f32, beta: f32) -> OneEuro {
        OneEuro { min_cutoff, beta, d_cutoff: 1.0, p: None, speed: 0.0 }
    }

    /// Start again (a finger lifted): the next point is taken as it is.
    pub fn reset(&mut self) {
        self.p = None;
        self.speed = 0.0;
    }

    /// The smoothed point, if there is one.
    pub fn value(&self) -> Option<(f32, f32)> {
        self.p
    }

    /// A new reading `dt` seconds after the last: the smoothed point.
    pub fn filter(&mut self, x: f32, y: f32, dt: f32) -> (f32, f32) {
        let Some((px, py)) = self.p else {
            self.p = Some((x, y));
            return (x, y);
        };
        let dt = dt.max(1e-4);
        // The speed (smoothed itself, so one jumpy reading doesn't open the filter).
        let (dx, dy) = (x - px, y - py);
        let raw = sqrt(dx * dx + dy * dy) / dt;
        self.speed += alpha(self.d_cutoff, dt) * (raw - self.speed);
        let a = alpha(self.min_cutoff + self.beta * self.speed, dt);
        let p = (px + a * dx, py + a * dy);
        self.p = Some(p);
        p
    }
}

/// A margin a point can wobble in without moving what follows it (a circle dragged along by
/// the point, as libinput does for touchpads): within `r` of the circle's centre nothing
/// moves; beyond, the centre follows by what's over. Jitter smaller than `r` is gone; a real
/// move loses only `r` where it starts or turns back.
#[derive(Clone, Copy, Debug, Default)]
pub struct Margin {
    pub r: f32,
    c: Option<(f32, f32)>,
}

impl Margin {
    pub const fn new(r: f32) -> Margin {
        Margin { r, c: None }
    }

    pub fn reset(&mut self) {
        self.c = None;
    }

    /// Where the centre is, if anywhere yet.
    pub fn value(&self) -> Option<(f32, f32)> {
        self.c
    }

    /// The point now: where the centre is.
    pub fn follow(&mut self, x: f32, y: f32) -> (f32, f32) {
        let Some((cx, cy)) = self.c else {
            self.c = Some((x, y));
            return (x, y);
        };
        let (dx, dy) = (x - cx, y - cy);
        let d = sqrt(dx * dx + dy * dy);
        let c = if d > self.r { (cx + dx * (1.0 - self.r / d), cy + dy * (1.0 - self.r / d)) } else { (cx, cy) };
        self.c = Some(c);
        c
    }
}

/// A square root by Newton's method (only `core`).
fn sqrt(v: f32) -> f32 {
    if v <= 0.0 {
        return 0.0;
    }
    let mut r = f32::from_bits((v.to_bits() >> 1) + 0x1FBD_1DF5);
    for _ in 0..3 {
        r = 0.5 * (r + v / r);
    }
    r
}

/// `avg` moved toward a reading `x` that lasted `dt` seconds, with time constant `tau`
/// (seconds): after `tau` of a steady reading, about two thirds of the way there.
#[inline]
pub fn blend(avg: f64, x: f64, dt: f64, tau: f64) -> f64 {
    let dt = dt.max(0.0);
    avg + (x - avg) * dt / (tau + dt).max(1e-9)
}

/// How fast an amount grows (per second), smoothed.
#[derive(Clone, Copy, Debug)]
pub struct Rate {
    tau: f64,
    last: Option<(f64, f64)>,
    rate: Option<f64>,
    /// Seconds counted so far (the first few seconds' rate isn't trusted yet).
    seen: f64,
}

impl Rate {
    pub const fn new(tau: f64) -> Rate {
        Rate { tau, last: None, rate: None, seen: 0.0 }
    }

    /// The amount is `amount` at `t` seconds (any clock).
    pub fn add(&mut self, amount: f64, t: f64) {
        match self.last {
            Some((a0, t0)) if t > t0 => {
                let dt = t - t0;
                let r = (amount - a0) / dt;
                self.rate = Some(match self.rate {
                    Some(old) => blend(old, r, dt, self.tau),
                    None => r,
                });
                self.seen += dt;
                self.last = Some((amount, t));
            }
            Some(_) => {}
            None => self.last = Some((amount, t)),
        }
    }

    /// Per second (None until some time has passed).
    pub fn per_second(&self) -> Option<f64> {
        self.rate
    }

    /// Seconds until the amount reaches `target` (None while not known, or not growing).
    pub fn eta(&self, target: f64) -> Option<f64> {
        let (amount, _) = self.last?;
        let r = self.rate.filter(|&r| r > 0.0)?;
        (self.seen >= self.tau.min(10.0)).then(|| ((target - amount) / r).max(0.0))
    }
}
