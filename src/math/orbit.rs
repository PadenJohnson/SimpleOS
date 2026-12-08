//! Bodies pulling on one another by gravity (Newton's), in space, in double precision.
//! Stepped by leapfrog (a half step of speed, a whole step of place, another half step of
//! speed: "kick, drift, kick"), which, unlike the obvious way, keeps the energy from
//! creeping: a planet stays on its orbit for ever instead of spiralling in or out, its
//! energy only wobbling a little about what it was.
//!
//! Units: whatever the caller likes, with `g` to match; for the solar system, years,
//! astronomical units and suns, where g is 4π². Close passes are softened (as if each body
//! were a little cloud `soft` across) so a near miss doesn't fling bodies off to infinity.

use alloc::vec::Vec;

pub type V3 = [f64; 3];

pub struct Bodies {
    pub p: Vec<V3>,
    pub v: Vec<V3>,
    pub m: Vec<f64>,
    a: Vec<V3>,
    pub g: f64,
    pub soft: f64,
}

impl Bodies {
    pub fn new(g: f64, soft: f64) -> Bodies {
        Bodies { p: Vec::new(), v: Vec::new(), m: Vec::new(), a: Vec::new(), g, soft }
    }

    pub fn add(&mut self, p: V3, v: V3, m: f64) -> usize {
        self.p.push(p);
        self.v.push(v);
        self.m.push(m);
        self.a.push([0.0; 3]);
        self.accel();
        self.p.len() - 1
    }

    /// Each body's pull from all the others.
    fn accel(&mut self) {
        let n = self.p.len();
        let s2 = self.soft * self.soft;
        self.a.iter_mut().for_each(|a| *a = [0.0; 3]);
        for i in 0..n {
            for j in i + 1..n {
                let d = [self.p[j][0] - self.p[i][0], self.p[j][1] - self.p[i][1], self.p[j][2] - self.p[i][2]];
                let r2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2] + s2;
                let inv = self.g / (r2 * libm::sqrt(r2));
                for k in 0..3 {
                    self.a[i][k] += d[k] * inv * self.m[j];
                    self.a[j][k] -= d[k] * inv * self.m[i];
                }
            }
        }
    }

    pub fn step(&mut self, dt: f64) {
        let half = 0.5 * dt;
        for i in 0..self.p.len() {
            for k in 0..3 {
                self.v[i][k] += self.a[i][k] * half;
                self.p[i][k] += self.v[i][k] * dt;
            }
        }
        self.accel();
        for i in 0..self.p.len() {
            for k in 0..3 {
                self.v[i][k] += self.a[i][k] * half;
            }
        }
    }

    /// Energy (of movement less of the pulls between them).
    pub fn energy(&self) -> f64 {
        let n = self.p.len();
        let s2 = self.soft * self.soft;
        let mut e = 0.0;
        for i in 0..n {
            let v = self.v[i];
            e += 0.5 * self.m[i] * (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
            for j in i + 1..n {
                let d = [self.p[j][0] - self.p[i][0], self.p[j][1] - self.p[i][1], self.p[j][2] - self.p[i][2]];
                e -= self.g * self.m[i] * self.m[j] / libm::sqrt(d[0] * d[0] + d[1] * d[1] + d[2] * d[2] + s2);
            }
        }
        e
    }

    /// Turning (angular momentum: its size is how much, its direction the axis it's
    /// about), which gravity keeps too.
    pub fn turning(&self) -> V3 {
        let mut l = [0.0; 3];
        for i in 0..self.p.len() {
            let (p, v, m) = (self.p[i], self.v[i], self.m[i]);
            l[0] += m * (p[1] * v[2] - p[2] * v[1]);
            l[1] += m * (p[2] * v[0] - p[0] * v[2]);
            l[2] += m * (p[0] * v[1] - p[1] * v[0]);
        }
        l
    }

    /// All moved and sped so the middle of mass stays put at the origin.
    pub fn centre(&mut self) {
        let total: f64 = self.m.iter().sum();
        if total <= 0.0 {
            return;
        }
        let mut c = [0.0f64; 6];
        for i in 0..self.p.len() {
            for k in 0..3 {
                c[k] += self.m[i] * self.p[i][k] / total;
                c[k + 3] += self.m[i] * self.v[i][k] / total;
            }
        }
        for i in 0..self.p.len() {
            for k in 0..3 {
                self.p[i][k] -= c[k];
                self.v[i][k] -= c[k + 3];
            }
        }
        self.accel();
    }
}

/// Where and how fast a small body goes round a mass `m` (at the origin) on an ellipse `a`
/// across its half-length, of eccentricity `e`, starting at its nearest point at angle
/// `angle`: (place, speed). (The speed there, from the vis-viva equation: v² = g m (2/r - 1/a).)
pub fn orbit_start(g: f64, m: f64, a: f64, e: f64, angle: f64) -> (V3, V3) {
    let r = a * (1.0 - e);
    let speed = libm::sqrt(g * m * (2.0 / r - 1.0 / a));
    let (s, c) = (libm::sin(angle), libm::cos(angle));
    ([r * c, r * s, 0.0], [-speed * s, speed * c, 0.0])
}

/// A place and speed in the flat plane (z = 0) tipped out of it `inclination` radians,
/// about the line through the origin at angle `node` in the plane (where the tipped orbit
/// crosses the plane, as astronomers give a planet's orbit).
pub fn tilted((p, v): (V3, V3), inclination: f64, node: f64) -> (V3, V3) {
    let k = [libm::cos(node), libm::sin(node), 0.0];
    // Rodrigues' formula: x turned about k by the angle.
    let (s, c) = (libm::sin(inclination), libm::cos(inclination));
    let turn = |x: V3| {
        let kx = [k[1] * x[2] - k[2] * x[1], k[2] * x[0] - k[0] * x[2], k[0] * x[1] - k[1] * x[0]];
        let kd = k[0] * x[0] + k[1] * x[1] + k[2] * x[2];
        [x[0] * c + kx[0] * s + k[0] * kd * (1.0 - c), x[1] * c + kx[1] * s + k[1] * kd * (1.0 - c), x[2] * c + kx[2] * s + k[2] * kd * (1.0 - c)]
    };
    (turn(p), turn(v))
}

/// The figure-of-eight three equal bodies can chase each other round for ever (Moore 1993;
/// proved by Chenciner and Montgomery, 2000), with g = 1 and masses 1: places and speeds.
pub fn figure_eight() -> [(V3, V3); 3] {
    let p = [0.970_004_36, -0.243_087_53, 0.0];
    let v3 = [-0.932_407_37, -0.864_731_46, 0.0];
    [(p, [-v3[0] / 2.0, -v3[1] / 2.0, 0.0]), ([-p[0], -p[1], 0.0], [-v3[0] / 2.0, -v3[1] / 2.0, 0.0]), ([0.0; 3], v3)]
}
