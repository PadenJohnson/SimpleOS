//! Bodies pulling on one another by gravity (Newton's), in a plane, in double precision.
//! Stepped by leapfrog (a half step of speed, a whole step of place, another half step of
//! speed: "kick, drift, kick"), which, unlike the obvious way, keeps the energy from
//! creeping: a planet stays on its orbit for ever instead of spiralling in or out, its
//! energy only wobbling a little about what it was.
//!
//! Units: whatever the caller likes, with `g` to match; for the solar system, years,
//! astronomical units and suns, where g is 4π². Close passes are softened (as if each body
//! were a little cloud `soft` across) so a near miss doesn't fling bodies off to infinity.

use alloc::vec::Vec;

pub struct Bodies {
    pub p: Vec<[f64; 2]>,
    pub v: Vec<[f64; 2]>,
    pub m: Vec<f64>,
    a: Vec<[f64; 2]>,
    pub g: f64,
    pub soft: f64,
}

impl Bodies {
    pub fn new(g: f64, soft: f64) -> Bodies {
        Bodies { p: Vec::new(), v: Vec::new(), m: Vec::new(), a: Vec::new(), g, soft }
    }

    pub fn add(&mut self, p: [f64; 2], v: [f64; 2], m: f64) -> usize {
        self.p.push(p);
        self.v.push(v);
        self.m.push(m);
        self.a.push([0.0; 2]);
        self.accel();
        self.p.len() - 1
    }

    /// Each body's pull from all the others.
    fn accel(&mut self) {
        let n = self.p.len();
        let s2 = self.soft * self.soft;
        self.a.iter_mut().for_each(|a| *a = [0.0; 2]);
        for i in 0..n {
            for j in i + 1..n {
                let (dx, dy) = (self.p[j][0] - self.p[i][0], self.p[j][1] - self.p[i][1]);
                let r2 = dx * dx + dy * dy + s2;
                let inv = self.g / (r2 * libm::sqrt(r2));
                let (fx, fy) = (dx * inv, dy * inv);
                self.a[i][0] += fx * self.m[j];
                self.a[i][1] += fy * self.m[j];
                self.a[j][0] -= fx * self.m[i];
                self.a[j][1] -= fy * self.m[i];
            }
        }
    }

    /// Time moves on `dt` (kick, drift, kick).
    pub fn step(&mut self, dt: f64) {
        let half = 0.5 * dt;
        for i in 0..self.p.len() {
            self.v[i][0] += self.a[i][0] * half;
            self.v[i][1] += self.a[i][1] * half;
            self.p[i][0] += self.v[i][0] * dt;
            self.p[i][1] += self.v[i][1] * dt;
        }
        self.accel();
        for i in 0..self.p.len() {
            self.v[i][0] += self.a[i][0] * half;
            self.v[i][1] += self.a[i][1] * half;
        }
    }

    /// Energy (of movement less of the pulls between them).
    pub fn energy(&self) -> f64 {
        let n = self.p.len();
        let s2 = self.soft * self.soft;
        let mut e = 0.0;
        for i in 0..n {
            e += 0.5 * self.m[i] * (self.v[i][0] * self.v[i][0] + self.v[i][1] * self.v[i][1]);
            for j in i + 1..n {
                let (dx, dy) = (self.p[j][0] - self.p[i][0], self.p[j][1] - self.p[i][1]);
                e -= self.g * self.m[i] * self.m[j] / libm::sqrt(dx * dx + dy * dy + s2);
            }
        }
        e
    }

    /// Turning (angular momentum), which gravity keeps too.
    pub fn turning(&self) -> f64 {
        (0..self.p.len()).map(|i| self.m[i] * (self.p[i][0] * self.v[i][1] - self.p[i][1] * self.v[i][0])).sum()
    }

    /// All moved and sped so the middle of mass stays put at the origin.
    pub fn centre(&mut self) {
        let total: f64 = self.m.iter().sum();
        if total <= 0.0 {
            return;
        }
        let mut c = [0.0f64; 4];
        for i in 0..self.p.len() {
            for k in 0..2 {
                c[k] += self.m[i] * self.p[i][k] / total;
                c[k + 2] += self.m[i] * self.v[i][k] / total;
            }
        }
        for i in 0..self.p.len() {
            for k in 0..2 {
                self.p[i][k] -= c[k];
                self.v[i][k] -= c[k + 2];
            }
        }
        self.accel();
    }
}

/// Where and how fast a small body goes round a mass `m` (at the origin) on an ellipse `a`
/// across its half-length, of eccentricity `e`, starting at its nearest point at angle
/// `angle`: (place, speed). (The speed there, from the vis-viva equation: v² = g m (2/r - 1/a).)
pub fn orbit_start(g: f64, m: f64, a: f64, e: f64, angle: f64) -> ([f64; 2], [f64; 2]) {
    let r = a * (1.0 - e);
    let speed = libm::sqrt(g * m * (2.0 / r - 1.0 / a));
    let (s, c) = (libm::sin(angle), libm::cos(angle));
    ([r * c, r * s], [-speed * s, speed * c])
}

/// The figure-of-eight three equal bodies can chase each other round for ever (Moore 1993;
/// proved by Chenciner and Montgomery, 2000), with g = 1 and masses 1: places and speeds.
pub fn figure_eight() -> [([f64; 2], [f64; 2]); 3] {
    let p = [0.970_004_36, -0.243_087_53];
    let v3 = [-0.932_407_37, -0.864_731_46];
    [(p, [-v3[0] / 2.0, -v3[1] / 2.0]), ([-p[0], -p[1]], [-v3[0] / 2.0, -v3[1] / 2.0]), ([0.0, 0.0], v3)]
}
