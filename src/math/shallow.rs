//! Water as its surface: the shallow-water equations along a channel (Saint-Venant's). The
//! water is thin columns side by side, each keeping two numbers: how deep it is, and how much
//! flows across it. Gravity pushes water from deep columns to shallow ones, and that alone is
//! waves that travel at √(g·depth), a tank sloshing when it's tipped, a dam let go rushing
//! across a dry floor, and a bore (a wall of water) where fast water meets slow. A few
//! hundred numbers a step instead of thousands of drops each looking for its neighbours
//! (`pbf`), so real gravity costs nothing; what's given up is water folding over itself (a
//! column has one depth), which `Spray` stands in for: where the water runs up a wall or a
//! front breaks, some of it leaves as loose drops that fly, fall back and go in again.
//!
//! Worked out by Kurganov and Petrova's central-upwind scheme (2007), second order in space
//! (each column's slope limited so no new peaks appear) and time (two stages), which keeps
//! depths from going below zero and needs no special case where the floor is dry; in as
//! many short steps as the fastest wave needs to cross less than half a column in one.
//! Lengths in metres, x along the channel, depths up from a flat floor.

use alloc::vec;
use alloc::vec::Vec;

use super::rand::Rng;

/// Thinner than this (metres), a column counts as dry: it has no speed.
const DRY: f32 = 1e-4;
/// The most a wave may cross of a column in a step (under a half keeps depths above zero).
const CFL: f32 = 0.4;

pub struct Channel {
    /// Each column's depth (m) and the flow across it (m² a second: depth times speed).
    pub h: Vec<f32>,
    pub q: Vec<f32>,
    /// A column's width (m).
    pub dx: f32,
    /// Gravity along the channel and down (m/s²): a tipped tank has some along it.
    pub gravity: [f32; 2],
    /// How quickly flow dies away by itself (a second), and how rough the floor is (the
    /// faster and shallower, the more it holds the water back).
    pub drag: f32,
    pub rough: f32,
    // (Each stage's working numbers, kept from step to step.)
    sh: Vec<f32>,
    sq: Vec<f32>,
    fh: Vec<f32>,
    fq: Vec<f32>,
    h1: Vec<f32>,
    q1: Vec<f32>,
    dh: Vec<f32>,
    dq: Vec<f32>,
}

/// The smallest of three slopes if they agree in sign, none if they don't (so a column's
/// ends stay between its neighbours).
#[inline]
fn minmod(a: f32, b: f32, c: f32) -> f32 {
    if a > 0.0 && b > 0.0 && c > 0.0 {
        a.min(b).min(c)
    } else if a < 0.0 && b < 0.0 && c < 0.0 {
        a.max(b).max(c)
    } else {
        0.0
    }
}

/// A column's speed from its depth and flow, without dividing by next to nothing where it's
/// nearly dry (Kurganov and Petrova's form: q/h where there's water, fading to 0).
#[inline]
fn speed_of(h: f32, q: f32) -> f32 {
    if h < DRY {
        return 0.0;
    }
    let h4 = h * h * h * h;
    core::f32::consts::SQRT_2 * h * q / libm::sqrtf(h4 + h4.max(1e-10))
}

impl Channel {
    /// `n` columns along `length` metres, dry, under Earth's gravity.
    pub fn new(n: usize, length: f32) -> Channel {
        let n = n.max(4);
        let z = || vec![0.0f32; n];
        Channel { h: z(), q: z(), dx: length / n as f32, gravity: [0.0, 9.81], drag: 0.0, rough: 0.0, sh: z(), sq: z(), fh: vec![0.0; n + 1], fq: vec![0.0; n + 1], h1: z(), q1: z(), dh: z(), dq: z() }
    }

    pub fn length(&self) -> f32 {
        self.dx * self.h.len() as f32
    }

    /// Each column's depth from where its middle is along the channel; the water still.
    pub fn fill(&mut self, depth: impl Fn(f32) -> f32) {
        for (i, h) in self.h.iter_mut().enumerate() {
            *h = depth((i as f32 + 0.5) * self.dx).max(0.0);
        }
        self.q.fill(0.0);
    }

    /// All the water (m², seen from the side).
    pub fn volume(&self) -> f32 {
        self.h.iter().sum::<f32>() * self.dx
    }

    /// Column `i`'s speed (m/s).
    pub fn speed(&self, i: usize) -> f32 {
        speed_of(self.h[i], self.q[i])
    }

    /// The column at `x` along the channel.
    pub fn column(&self, x: f32) -> usize {
        ((x / self.dx) as isize).clamp(0, self.h.len() as isize - 1) as usize
    }

    /// The depth at `x`, between the columns' middles.
    pub fn depth_at(&self, x: f32) -> f32 {
        let n = self.h.len();
        let f = (x / self.dx - 0.5).clamp(0.0, n as f32 - 1.0);
        let i = (f as usize).min(n - 2);
        let t = f - i as f32;
        self.h[i] + (self.h[i + 1] - self.h[i]) * t
    }

    /// Water added at `x` (m² of it), moving along at `vx`: shared over the five columns
    /// round it (most in the middle), so it lands as a swell and not as a spike. Taken
    /// away (`amount` below zero) the same way, each column giving no more than it has.
    /// Returns how much was added (or taken: less than asked if the columns ran dry).
    pub fn pour(&mut self, x: f32, amount: f32, vx: f32) -> f32 {
        let (n, mid) = (self.h.len() as isize, self.column(x) as isize);
        const SHARE: [f32; 5] = [1.0, 2.0, 3.0, 2.0, 1.0];
        // (At a wall the shares that would fall outside go to the columns inside.)
        let total: f32 = (0..5).filter(|k| (0..n).contains(&(mid + k - 2))).map(|k| SHARE[k as usize]).sum();
        let mut done = 0.0;
        for k in 0..5isize {
            let i = mid + k - 2;
            if !(0..n).contains(&i) {
                continue;
            }
            let i = i as usize;
            let part = amount * SHARE[k as usize] / total;
            if part >= 0.0 {
                self.h[i] += part / self.dx;
                self.q[i] += part * vx / self.dx;
                done += part;
            } else {
                // (What leaves takes its share of the column's flow with it.)
                let take = (-part / self.dx).min(self.h[i] * 0.5);
                if self.h[i] > 0.0 {
                    self.q[i] *= (self.h[i] - take) / self.h[i];
                }
                self.h[i] -= take;
                done -= take * self.dx;
            }
        }
        done
    }

    /// A push: the water within `reach` of `x` given `dv` more speed (most at `x`).
    pub fn push(&mut self, x: f32, reach: f32, dv: f32) {
        let (a, b) = (self.column(x - reach), self.column(x + reach));
        for i in a..=b {
            let d = ((i as f32 + 0.5) * self.dx - x) / reach;
            let w = (1.0 - d * d).max(0.0);
            self.q[i] += self.h[i] * dv * w;
        }
    }

    /// How fast each column's depth and flow change (into `dh`, `dq`), and the fastest a
    /// wave travels just now.
    fn rates(&mut self, first: bool) -> f32 {
        let (h, q) = if first { (&self.h, &self.q) } else { (&self.h1, &self.q1) };
        let n = h.len();
        let g = self.gravity[1].max(0.01);
        // Each column's slope (the difference across it), limited.
        const THETA: f32 = 1.3;
        for i in 0..n {
            let (l, r) = (i.saturating_sub(1), (i + 1).min(n - 1));
            self.sh[i] = minmod(THETA * (h[i] - h[l]), 0.5 * (h[r] - h[l]), THETA * (h[r] - h[i]));
            self.sq[i] = minmod(THETA * (q[i] - q[l]), 0.5 * (q[r] - q[l]), THETA * (q[r] - q[i]));
        }
        // What crosses each face between columns (a wall at either end sends back what
        // comes at it: the same depth, the flow turned round).
        let mut fastest = 0.0f32;
        for j in 0..=n {
            let from_left = |i: usize| ((h[i] + 0.5 * self.sh[i]).max(0.0), q[i] + 0.5 * self.sq[i]);
            let from_right = |i: usize| ((h[i] - 0.5 * self.sh[i]).max(0.0), q[i] - 0.5 * self.sq[i]);
            let ((hl, ql), (hr, qr)) = if j == 0 {
                let (hr, qr) = from_right(0);
                ((hr, -qr), (hr, qr))
            } else if j == n {
                let (hl, ql) = from_left(n - 1);
                ((hl, ql), (hl, -ql))
            } else {
                (from_left(j - 1), from_right(j))
            };
            let (ul, ur) = (speed_of(hl, ql), speed_of(hr, qr));
            let (ql, qr) = (hl * ul, hr * ur);
            let (cl, cr) = (libm::sqrtf(g * hl), libm::sqrtf(g * hr));
            let ap = (ul + cl).max(ur + cr).max(0.0);
            let am = (ul - cl).min(ur - cr).min(0.0);
            fastest = fastest.max(ap).max(-am);
            if ap - am < 1e-9 {
                self.fh[j] = 0.0;
                self.fq[j] = 0.0;
                continue;
            }
            let (fl_h, fl_q) = (ql, ql * ul + 0.5 * g * hl * hl);
            let (fr_h, fr_q) = (qr, qr * ur + 0.5 * g * hr * hr);
            let (inv, mix) = (1.0 / (ap - am), ap * am / (ap - am));
            self.fh[j] = (ap * fl_h - am * fr_h) * inv + mix * (hr - hl);
            self.fq[j] = (ap * fl_q - am * fr_q) * inv + mix * (qr - ql);
        }
        let (inv_dx, gx) = (1.0 / self.dx, self.gravity[0]);
        for i in 0..n {
            self.dh[i] = -(self.fh[i + 1] - self.fh[i]) * inv_dx;
            self.dq[i] = -(self.fq[i + 1] - self.fq[i]) * inv_dx + gx * h[i];
        }
        fastest
    }

    /// Time moves on `dt` seconds. Returns how many short steps it took.
    pub fn step(&mut self, dt: f32) -> usize {
        let n = self.h.len();
        let (mut left, mut steps) = (dt, 0);
        while left > 1e-7 && steps < 400 {
            let fastest = self.rates(true);
            let sub = (CFL * self.dx / fastest.max(1e-3)).min(left);
            for i in 0..n {
                self.h1[i] = (self.h[i] + sub * self.dh[i]).max(0.0);
                self.q1[i] = self.q[i] + sub * self.dq[i];
            }
            self.rates(false);
            for i in 0..n {
                let h = (0.5 * (self.h[i] + self.h1[i] + sub * self.dh[i])).max(0.0);
                let mut q = 0.5 * (self.q[i] + self.q1[i] + sub * self.dq[i]);
                // What holds the water back (worked out for the end of the step: it can
                // slow the flow, never turn it round), and nothing flows where it's dry.
                if h < DRY {
                    q = 0.0;
                } else if self.drag > 0.0 || self.rough > 0.0 {
                    let u = speed_of(h, q);
                    q /= 1.0 + sub * (self.drag + self.rough * u.abs() / h.max(0.02));
                }
                self.h[i] = h;
                self.q[i] = q;
            }
            left -= sub;
            steps += 1;
        }
        steps
    }
}

/// A loose drop of water: where it is (x along the channel, y up from the floor), how it
/// moves, and how much water it is (m², seen from the side).
#[derive(Clone, Copy, Debug)]
pub struct Drop {
    pub p: [f32; 2],
    pub v: [f32; 2],
    pub size: f32,
}

/// The water that has left the surface for a moment: drops that fly under gravity alone
/// (they don't feel each other), bounce off the walls and go back into the column they land
/// in, with their water and their push. What a column of one depth can't show: a splash up a
/// wall, the spray off a breaking front.
pub struct Spray {
    pub drops: Vec<Drop>,
    /// How big a drop is (m²), and how many there may be at once.
    pub size: f32,
    pub most: usize,
    rng: Rng,
}

impl Spray {
    pub fn new(size: f32, most: usize, seed: u64) -> Spray {
        Spray { drops: Vec::new(), size, most, rng: Rng::new(seed) }
    }

    /// All the water in flight (m²).
    pub fn volume(&self) -> f32 {
        self.drops.iter().map(|d| d.size).sum()
    }

    fn unit(&mut self) -> f32 {
        self.rng.unit() as f32
    }

    /// Water leaves the surface where it's thrown: running fast at a wall (it goes up it), at
    /// a steep front moving fast (it breaks forwards), and where fast shallow water runs
    /// into deep (a jump: it's thrown up). Each drop's water is taken from the columns
    /// round it.
    pub fn throw(&mut self, c: &mut Channel, dt: f32) {
        let n = c.h.len();
        for i in 0..n {
            if self.drops.len() >= self.most {
                break;
            }
            let h = c.h[i];
            if h * c.dx < 6.0 * self.size {
                continue;
            }
            let u = c.speed(i);
            let slope = (c.h[(i + 1).min(n - 1)] - c.h[i.saturating_sub(1)]) / (2.0 * c.dx);
            // (At a wall: within three columns of it, the water coming at it.)
            let wall = (i < 3 && u < 0.0) || (i + 3 >= n && u > 0.0);
            // (A steep front: the water going down it breaks; the water running up
            // against it, into the deep side, is a jump.)
            let steep = slope.abs() > 0.7 && u.abs() > 1.0;
            let jump = steep && u * slope > 0.0;
            let rate = if wall && u.abs() > 1.2 {
                60.0 * (u.abs() - 1.2) * h.min(1.0)
            } else if steep {
                30.0 * (u.abs() - 1.0) * slope.abs().min(3.0)
            } else {
                continue;
            };
            let want = rate * dt;
            let count = want as usize + (self.unit() < want - (want as usize) as f32) as usize;
            for _ in 0..count.min(4) {
                let size = self.size * (0.5 + self.unit());
                if c.h[i] * c.dx < 4.0 * size || self.drops.len() >= self.most {
                    break;
                }
                // (Taken from the columns round it; the drop is as much water as left.)
                let was = c.h[i];
                let x = (i as f32 + self.unit()) * c.dx;
                let size = -c.pour(x, -size, 0.0);
                if size <= 0.0 {
                    break;
                }
                let v = if wall {
                    let away = if i < 3 { 1.0 } else { -1.0 };
                    [away * u.abs() * 0.35 * self.unit(), u.abs() * (0.5 + 0.6 * self.unit())]
                } else if jump {
                    // (Up, and a little either way.)
                    [u * (self.unit() - 0.5), 0.4 + u.abs() * (0.4 + 0.5 * self.unit())]
                } else {
                    [u * (0.9 + 0.4 * self.unit()), 0.3 + u.abs() * (0.2 + 0.4 * self.unit())]
                };
                self.drops.push(Drop { p: [x, was + 0.01], v, size });
            }
        }
    }

    /// The drops fly for `dt` seconds; one that reaches the water goes back in.
    pub fn step(&mut self, c: &mut Channel, dt: f32) {
        let length = c.length();
        let (gx, gy) = (c.gravity[0], c.gravity[1]);
        let mut k = 0;
        while k < self.drops.len() {
            let d = &mut self.drops[k];
            d.v[0] += gx * dt;
            d.v[1] -= gy * dt;
            d.p[0] += d.v[0] * dt;
            d.p[1] += d.v[1] * dt;
            // (The walls go on up: a drop comes back off them with a third of its speed.)
            if d.p[0] < 0.0 {
                d.p[0] = -d.p[0];
                d.v[0] = -d.v[0] * 0.3;
            } else if d.p[0] > length {
                d.p[0] = 2.0 * length - d.p[0];
                d.v[0] = -d.v[0] * 0.3;
            }
            d.p[0] = d.p[0].clamp(0.0, length);
            let d = *d;
            if d.p[1] <= c.depth_at(d.p[0]) || d.p[1] <= 0.0 {
                c.pour(d.p[0], d.size, d.v[0]);
                self.drops.swap_remove(k);
            } else {
                k += 1;
            }
        }
    }
}
