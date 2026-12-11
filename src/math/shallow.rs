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
//! The floor can slope (`bed`: a beach): the water's surface is what's reconstructed, the
//! floor sloping within each column too, and at each face between columns the two sides
//! are taken as they stand against the higher of the two floors, with the floor's push
//! inside each column added (Audusse and others' hydrostatic reconstruction, 2004, to second
//! order): water at rest over any floor stays at rest, and a thin film left on a slope by a
//! wave drains back down it. (To first order, with each column's floor flat, a film thinner
//! than the step between two columns' floors felt no slope at all, and stayed.) The left
//! end can be the open sea (`sea`): waves come in as asked, and what comes back from the
//! beach goes out through it rather than bouncing (by the waves' characteristics).
//! Lengths in metres, x along the channel, heights up from a level the floor is measured
//! from.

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
    /// The floor's height under each column (0 everywhere: a flat floor).
    pub bed: Vec<f32>,
    /// The left end open to the sea: the depth and speed the sea has there just now (a wave
    /// coming in is the depth rising and the water moving in with it); None: a wall.
    pub sea: Option<(f32, f32)>,
    // (Each stage's working numbers, kept from step to step.)
    sh: Vec<f32>,
    sq: Vec<f32>,
    fh: Vec<f32>,
    fq: Vec<f32>,
    /// (The flow of momentum each face gives the column on its right, where the floor
    /// steps: `fq` is what it takes from the column on its left.)
    fq2: Vec<f32>,
    /// (Each column's floor's rise across it, and its depth at its left and right faces.)
    sb: Vec<f32>,
    hlf: Vec<f32>,
    hrf: Vec<f32>,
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
        Channel { h: z(), q: z(), dx: length / n as f32, gravity: [0.0, 9.81], drag: 0.0, rough: 0.0, bed: z(), sea: None, sh: z(), sq: z(), fh: vec![0.0; n + 1], fq: vec![0.0; n + 1], fq2: vec![0.0; n + 1], sb: z(), hlf: z(), hrf: z(), h1: z(), q1: z(), dh: z(), dq: z() }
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
        Self::between(&self.h, self.dx, x)
    }

    /// The floor's height at `x`, and the water's top (the floor where it's dry).
    pub fn bed_at(&self, x: f32) -> f32 {
        Self::between(&self.bed, self.dx, x)
    }

    pub fn surface_at(&self, x: f32) -> f32 {
        self.bed_at(x) + self.depth_at(x)
    }

    fn between(v: &[f32], dx: f32, x: f32) -> f32 {
        let n = v.len();
        let f = (x / dx - 0.5).clamp(0.0, n as f32 - 1.0);
        let i = (f as usize).min(n - 2);
        let t = f - i as f32;
        v[i] + (v[i + 1] - v[i]) * t
    }

    /// Water standing still at `level` wherever the floor is under it (a lake, a sea at rest).
    pub fn fill_to(&mut self, level: f32) {
        for (h, b) in self.h.iter_mut().zip(&self.bed) {
            *h = (level - b).max(0.0);
        }
        self.q.fill(0.0);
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
        let bed = &self.bed;
        // Each column's slope (the difference across it) of the water's top, of its flow and
        // of its floor, limited; then its depth at each face, never below zero and together
        // still its own depth (where one would be, it's none and the other takes it all).
        const THETA: f32 = 1.3;
        let top = |i: usize| h[i] + bed[i];
        let limited = |a: f32, b: f32, c: f32| minmod(THETA * (b - a), 0.5 * (c - a), THETA * (c - b));
        // (The ends first, then the inside with no ends to mind, which the compiler can do
        // several at once.)
        for i in [0, n - 1] {
            let (l, r) = (i.saturating_sub(1), (i + 1).min(n - 1));
            self.sh[i] = limited(top(l), top(i), top(r));
            self.sq[i] = limited(q[l], q[i], q[r]);
            self.sb[i] = limited(bed[l], bed[i], bed[r]);
        }
        for i in 1..n - 1 {
            self.sh[i] = limited(h[i - 1] + bed[i - 1], h[i] + bed[i], h[i + 1] + bed[i + 1]);
            self.sq[i] = limited(q[i - 1], q[i], q[i + 1]);
            self.sb[i] = limited(bed[i - 1], bed[i], bed[i + 1]);
        }
        for i in 0..n {
            let half = 0.5 * (self.sh[i] - self.sb[i]);
            let (mut hl, mut hr) = (h[i] - half, h[i] + half);
            if hl < 0.0 || hr < 0.0 {
                // Shallower than its floor rises across it. Water standing level with a wet
                // neighbour's (a lake's edge at rest): the column taken as flat, which keeps
                // it exactly at rest. Else (a film following the slope down): none at the
                // high face and all of it at the low one, so it drains.
                let (l, r) = (i.saturating_sub(1), (i + 1).min(n - 1));
                let level = [l, r].iter().any(|&k| k != i && h[k] > 0.0 && (top(k) - top(i)).abs() < 1e-4);
                if level {
                    self.sh[i] = 0.0;
                    self.sb[i] = 0.0;
                    (hl, hr) = (h[i], h[i]);
                } else if hl < 0.0 {
                    (hl, hr) = (0.0, 2.0 * h[i]);
                } else {
                    (hl, hr) = (2.0 * h[i], 0.0);
                }
            }
            self.hlf[i] = hl;
            self.hrf[i] = hr;
        }
        // What crosses each face between columns (a wall at either end sends back what
        // comes at it: the same depth, the flow turned round; the open sea is the depth and
        // speed that make the wave asked for coming in, and keep what goes out going).
        // (Each side: its depth, flow and floor at the face.)
        let from_left = |i: usize| (self.hrf[i], q[i] + 0.5 * self.sq[i], bed[i] + 0.5 * self.sb[i]);
        let from_right = |i: usize| (self.hlf[i], q[i] - 0.5 * self.sq[i], bed[i] - 0.5 * self.sb[i]);
        let first_face = {
            let (hr, qr, br) = from_right(0);
            let ghost = match self.sea {
                // (What leaves along the outgoing characteristic, u − 2c, is kept; the
                // incoming one, u + 2c, is the sea's.)
                Some((hs, us)) => {
                    let (ui, ci) = (speed_of(hr, qr), libm::sqrtf(g * hr));
                    let (rin, rout) = (us + 2.0 * libm::sqrtf(g * hs.max(0.0)), ui - 2.0 * ci);
                    let c = ((rin - rout) / 4.0).max(0.0);
                    let hg = c * c / g;
                    (hg, hg * (rin + rout) / 2.0, br)
                }
                None => (hr, -qr, br),
            };
            face(ghost, (hr, qr, br), g)
        };
        let last_face = {
            let (hl, ql, bl) = from_left(n - 1);
            face((hl, ql, bl), (hl, -ql, bl), g)
        };
        let mut fastest = 0.0f32;
        for (j, f) in [(0, first_face), (n, last_face)] {
            (self.fh[j], self.fq[j], self.fq2[j]) = (f.0, f.1, f.2);
            fastest = fastest.max(f.3);
        }
        for j in 1..n {
            let l = (self.hrf[j - 1], q[j - 1] + 0.5 * self.sq[j - 1], bed[j - 1] + 0.5 * self.sb[j - 1]);
            let r = (self.hlf[j], q[j] - 0.5 * self.sq[j], bed[j] - 0.5 * self.sb[j]);
            let f = face(l, r, g);
            (self.fh[j], self.fq[j], self.fq2[j]) = (f.0, f.1, f.2);
            fastest = fastest.max(f.3);
        }
        let (inv_dx, gx) = (1.0 / self.dx, self.gravity[0]);
        for i in 0..n {
            // (And inside each column, its floor's slope pushing its water.)
            let inside = -g * 0.5 * (self.hlf[i] + self.hrf[i]) * self.sb[i] * inv_dx;
            self.dh[i] = -(self.fh[i + 1] - self.fh[i]) * inv_dx;
            self.dq[i] = -(self.fq[i + 1] - self.fq2[i]) * inv_dx + inside + gx * h[i];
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

/// What crosses a face between two columns, from each side's depth, flow and floor there
/// (central-upwind, both sides as they stand against the higher floor: none above it is dry
/// there): the water across, the flow across as the left column and as the right one sees
/// it (where the floor steps up, the water standing against it pushes on each side: that's
/// the floor's slope pushing the water, kept exactly in balance at rest), and the fastest
/// wave either way.
#[inline(always)]
fn face((hl, ql, bl): (f32, f32, f32), (hr, qr, br): (f32, f32, f32), g: f32) -> (f32, f32, f32, f32) {
    let (ul, ur) = (speed_of(hl, ql), speed_of(hr, qr));
    let b = bl.max(br);
    let (hls, hrs) = ((hl + bl - b).max(0.0), (hr + br - b).max(0.0));
    let (qls, qrs) = (hls * ul, hrs * ur);
    let (cl, cr) = (libm::sqrtf(g * hls), libm::sqrtf(g * hrs));
    let ap = (ul + cl).max(ur + cr).max(0.0);
    let am = (ul - cl).min(ur - cr).min(0.0);
    let (step_l, step_r) = (0.5 * g * (hl * hl - hls * hls), 0.5 * g * (hr * hr - hrs * hrs));
    if ap - am < 1e-9 {
        return (0.0, step_l, step_r, 0.0);
    }
    let (fl_h, fl_q) = (qls, qls * ul + 0.5 * g * hls * hls);
    let (fr_h, fr_q) = (qrs, qrs * ur + 0.5 * g * hrs * hrs);
    let (inv, mix) = (1.0 / (ap - am), ap * am / (ap - am));
    let fh = (ap * fl_h - am * fr_h) * inv + mix * (hrs - hls);
    let f = (ap * fl_q - am * fr_q) * inv + mix * (qrs - qls);
    (fh, f + step_l, f + step_r, ap.max(-am))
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
            // (At a wall: within three columns of it, the water coming at it; the open sea
            // isn't one.)
            let wall = (i < 3 && u < 0.0 && c.sea.is_none()) || (i + 3 >= n && u > 0.0);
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
                self.drops.push(Drop { p: [x, was + c.bed[i] + 0.01], v, size });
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
            if d.p[1] <= c.surface_at(d.p[0]) {
                c.pour(d.p[0], d.size, d.v[0]);
                self.drops.swap_remove(k);
            } else {
                k += 1;
            }
        }
    }
}
