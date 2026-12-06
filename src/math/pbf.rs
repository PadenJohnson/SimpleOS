//! A liquid of thousands of drops (position-based fluids: Macklin and Müller, 2013), in two
//! dimensions. Each step every drop moves on as it was going; then the drops are nudged,
//! a few times, so that round each one they're as close together as water's are (each
//! drop's density, counted from the drops within reach of it, held at the rest density:
//! water can't be squeezed). A small push apart when drops are very close keeps them from
//! clumping (their "tensile" correction), and each drop takes on a little of its
//! neighbours' speed (XSPH viscosity), so the liquid flows rather than fizzes.
//!
//! Lengths are in reaches: a drop feels those within 1 of it. Neighbours are found with
//! `grid`, the drops' work spread over the cores. A drop should move well under a reach a
//! step: with gravity 20 and a box 45 high, four steps a thirtieth of a second. (With two,
//! drops falling fast pass through each other and pile up squeezed three times over.)

use alloc::vec;
use alloc::vec::Vec;

use super::grid::Grid;
use super::par::{run, Shared};

const PI: f32 = core::f32::consts::PI;



pub struct Liquid {
    pub p: Vec<[f32; 2]>,
    pub v: Vec<[f32; 2]>,
    prev: Vec<[f32; 2]>,
    lambda: Vec<f32>,
    dp: Vec<[f32; 2]>,
    density: Vec<f32>,
    grid: Grid,
    /// The box (0..w by 0..h, y down), gravity, and the density at rest (as the drops were
    /// first packed).
    pub w: f32,
    pub h: f32,
    pub gravity: [f32; 2],
    pub rest: f32,
    /// Nudges a step, and how much speed is shared with neighbours.
    pub rounds: usize,
    pub sticky: f32,
    /// Softening of the density constraint (Macklin and Müller's ε, for these units), and
    /// how hard drops very close together push apart (their k).
    pub relax: f32,
    pub apart: f32,
}

/// The kernels (two-dimensional, reach 1): poly6 for density, spiky's slope for the
/// nudges.
#[inline]
fn poly6(r2: f32) -> f32 {
    if r2 >= 1.0 {
        return 0.0;
    }
    let t = 1.0 - r2;
    4.0 / PI * t * t * t
}

#[inline]
fn spiky_slope(r: f32) -> f32 {
    if r >= 1.0 {
        return 0.0;
    }
    let t = 1.0 - r;
    -30.0 / PI * t * t
}

/// From drop j to drop i, and how far: drops on top of each other (pushed into a wall
/// together) are given a direction of their own, else nothing would ever part them.
#[inline]
fn apart(i: usize, j: usize, dx: f32, dy: f32) -> (f32, f32, f32) {
    let r2 = dx * dx + dy * dy;
    if r2 > 1e-8 {
        return (dx, dy, libm::sqrtf(r2));
    }
    let a = (i.wrapping_mul(2_654_435_761) ^ j.wrapping_mul(40_503)) as u32 as f32 * (1.0 / 4_294_967_296.0) * core::f32::consts::TAU;
    let s = if i < j { 1e-4 } else { -1e-4 };
    (s * libm::cosf(a), s * libm::sinf(a), 1e-4)
}

impl Liquid {
    /// Drops `gap` apart filling the rectangle (x0, y0)..(x1, y1) of a w by h box.
    pub fn new(w: f32, h: f32, block: (f32, f32, f32, f32), gap: f32) -> Liquid {
        let mut p = Vec::new();
        let mut row = 0;
        let mut y = block.3 - gap * 0.5;
        while y > block.1 {
            let mut x = block.0 + gap * 0.5 + if row % 2 == 1 { gap * 0.5 } else { 0.0 };
            while x < block.2 {
                p.push([x, y]);
                x += gap;
            }
            y -= gap * 0.866;
            row += 1;
        }
        let n = p.len();
        let mut l = Liquid { v: vec![[0.0; 2]; n], prev: p.clone(), lambda: vec![0.0; n], dp: vec![[0.0; 2]; n], density: vec![0.0; n], p, grid: Grid::new(), w, h, gravity: [0.0, 20.0], rest: 1.0, rounds: 3, sticky: 0.03, relax: 3.0, apart: 0.02 };
        // The rest density: a drop well inside the packed block.
        l.grid.build(&l.p, w, h, 1.0);
        let mid = [(block.0 + block.2) * 0.5, (block.1 + block.3) * 0.5];
        let inner = (0..n).min_by(|&a, &b| {
            let sq = |v: f32| v * v;
            let da = sq(l.p[a][0] - mid[0]) + sq(l.p[a][1] - mid[1]);
            let db = sq(l.p[b][0] - mid[0]) + sq(l.p[b][1] - mid[1]);
            da.partial_cmp(&db).unwrap_or(core::cmp::Ordering::Equal)
        });
        if let Some(i) = inner {
            l.rest = l.density_at(i).max(1e-3);
        }
        l
    }

    fn density_at(&self, i: usize) -> f32 {
        let pi = self.p[i];
        let mut rho = 0.0;
        self.grid.near(pi[0], pi[1], |j| {
            let (dx, dy) = (pi[0] - self.p[j][0], pi[1] - self.p[j][1]);
            rho += poly6(dx * dx + dy * dy);
        });
        rho
    }

    /// Kept inside the box.
    fn bound(&self, q: &mut [f32; 2]) {
        q[0] = q[0].clamp(0.01, self.w - 0.01);
        q[1] = q[1].clamp(0.01, self.h - 0.01);
    }

    /// `f(i)` for every drop, in pieces on every core.
    fn each(&self, f: &(dyn Fn(usize) + Sync)) {
        let n = self.p.len();
        let piece = 256;
        run(n.div_ceil(piece), &|k| {
            for i in k * piece..((k + 1) * piece).min(n) {
                f(i);
            }
        });
    }

    /// Time moves on `dt`, in `steps` steps.
    pub fn step(&mut self, dt: f32, steps: usize) {
        let h = dt / steps.max(1) as f32;
        for _ in 0..steps.max(1) {
            let g = self.gravity;
            for i in 0..self.p.len() {
                self.prev[i] = self.p[i];
                self.v[i][0] += g[0] * h;
                self.v[i][1] += g[1] * h;
                let mut q = [self.p[i][0] + self.v[i][0] * h, self.p[i][1] + self.v[i][1] * h];
                self.bound(&mut q);
                self.p[i] = q;
            }
            self.grid.build(&self.p, self.w, self.h, 1.0);
            // (For the push apart: the kernel at a fifth of the reach.)
            let w_near = poly6(0.2 * 0.2);
            for _ in 0..self.rounds {
                // Each drop's density, and how far to nudge to bring it to rest.
                {
                    let (lam, den) = (Shared(self.lambda.as_mut_ptr()), Shared(self.density.as_mut_ptr()));
                    let me = &*self;
                    me.each(&|i| {
                        let (lam, den) = (&lam, &den);
                        let pi = me.p[i];
                        let (mut rho, mut gsum, mut gi) = (0.0f32, 0.0f32, [0.0f32; 2]);
                        me.grid.near(pi[0], pi[1], |j| {
                            let (dx, dy) = (pi[0] - me.p[j][0], pi[1] - me.p[j][1]);
                            let r2 = dx * dx + dy * dy;
                            if r2 >= 1.0 {
                                return;
                            }
                            rho += poly6(r2);
                            if j != i {
                                let (dx, dy, r) = apart(i, j, dx, dy);
                                let s = spiky_slope(r) / (r * me.rest);
                                let (gx, gy) = (s * dx, s * dy);
                                gsum += gx * gx + gy * gy;
                                gi[0] += gx;
                                gi[1] += gy;
                            }
                        });
                        gsum += gi[0] * gi[0] + gi[1] * gi[1];
                        // (Only pushed apart, never pulled together: a free surface.)
                        let c = (rho / me.rest - 1.0).max(0.0);
                        // SAFETY: each drop writes only its own place.
                        unsafe {
                            *lam.0.add(i) = -c / (gsum + me.relax);
                            *den.0.add(i) = rho;
                        }
                    });
                }
                // The nudges.
                {
                    let dp = Shared(self.dp.as_mut_ptr());
                    let me = &*self;
                    me.each(&|i| {
                        let dp = &dp;
                        let pi = me.p[i];
                        let li = me.lambda[i];
                        let mut d = [0.0f32; 2];
                        me.grid.near(pi[0], pi[1], |j| {
                            if j == i {
                                return;
                            }
                            let (dx, dy) = (pi[0] - me.p[j][0], pi[1] - me.p[j][1]);
                            let r2 = dx * dx + dy * dy;
                            if r2 >= 1.0 {
                                return;
                            }
                            let (dx, dy, r) = apart(i, j, dx, dy);
                            let ratio = poly6(r2) / w_near;
                            let corr = -me.apart * ratio * ratio * ratio * ratio;
                            let s = (li + me.lambda[j] + corr) * spiky_slope(r) / (r * me.rest);
                            d[0] += s * dx;
                            d[1] += s * dy;
                        });
                        // SAFETY: each drop writes only its own place.
                        unsafe { *dp.0.add(i) = d };
                    });
                }
                for i in 0..self.p.len() {
                    let mut q = [self.p[i][0] + self.dp[i][0], self.p[i][1] + self.dp[i][1]];
                    self.bound(&mut q);
                    self.p[i] = q;
                }
            }
            // Speeds from where the drops got to; then a little of the neighbours' shared.
            for i in 0..self.p.len() {
                self.v[i] = [(self.p[i][0] - self.prev[i][0]) / h, (self.p[i][1] - self.prev[i][1]) / h];
            }
            if self.sticky > 0.0 {
                let out = Shared(self.dp.as_mut_ptr());
                let me = &*self;
                me.each(&|i| {
                    let out = &out;
                    let (pi, vi) = (me.p[i], me.v[i]);
                    let mut s = [0.0f32; 2];
                    me.grid.near(pi[0], pi[1], |j| {
                        let (dx, dy) = (pi[0] - me.p[j][0], pi[1] - me.p[j][1]);
                        let wgt = poly6(dx * dx + dy * dy);
                        s[0] += (me.v[j][0] - vi[0]) * wgt;
                        s[1] += (me.v[j][1] - vi[1]) * wgt;
                    });
                    // SAFETY: each drop writes only its own place.
                    unsafe { *out.0.add(i) = [vi[0] + me.sticky * s[0], vi[1] + me.sticky * s[1]] };
                });
                for i in 0..self.v.len() {
                    self.v[i] = self.dp[i];
                }
            }
        }
    }

    /// The densest drop's density over the rest density (water: close to 1).
    pub fn most_squeezed(&self) -> f32 {
        self.density.iter().fold(0.0f32, |m, &d| m.max(d)) / self.rest
    }

    /// The drops' energy of movement and of height (gravity down the y axis), per drop.
    pub fn energy(&self) -> f32 {
        let n = self.p.len().max(1) as f32;
        self.p.iter().zip(&self.v).map(|(p, v)| 0.5 * (v[0] * v[0] + v[1] * v[1]) + self.gravity[1] * (self.h - p[1])).sum::<f32>() / n
    }

    /// Drops within `r` of (x, y) given a push (dx, dy) of speed.
    pub fn push(&mut self, x: f32, y: f32, r: f32, dx: f32, dy: f32) {
        for (p, v) in self.p.iter().zip(self.v.iter_mut()) {
            let d2 = (p[0] - x) * (p[0] - x) + (p[1] - y) * (p[1] - y);
            if d2 < r * r {
                let f = 1.0 - libm::sqrtf(d2) / r;
                v[0] += dx * f;
                v[1] += dy * f;
            }
        }
    }

    /// A drop more at (x, y) going (vx, vy).
    pub fn pour(&mut self, x: f32, y: f32, vx: f32, vy: f32) {
        self.p.push([x, y]);
        self.prev.push([x, y]);
        self.v.push([vx, vy]);
        self.lambda.push(0.0);
        self.dp.push([0.0; 2]);
        self.density.push(0.0);
    }
}
