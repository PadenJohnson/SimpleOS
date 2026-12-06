//! A fluid on a grid that can't be squeezed: Stam's "Stable Fluids" (1999), the way smoke and
//! ink are done in films and games, with three things added since.
//!
//! Each step: the flow carries itself along (every place takes the flow of where it came
//! from: looking back along the flow is what keeps it steady at any speed); the small
//! swirls that this blurs away can be put back (vorticity confinement, Fedkiw and others
//! 2001: `swirl`, off unless asked for, since in quiet water it feeds on its own grain and
//! the ink ends up speckled); then the flow is made to squeeze nothing: its pressure is found (`poisson.rs`, multigrid)
//! and the pressure's slope taken off, after which as much flows into every cell as out.
//! Then what the fluid carries (ink, smoke: `dye`) is carried along too, looking back and
//! then forward again to undo most of the blurring (MacCormack's way, Selle and others
//! 2008), kept between its neighbours' values so nothing overshoots.
//!
//! The flow is kept on the cells' sides (a "MAC" grid, Harlow and Welch 1965): how fast
//! across each cell's left and right side in `u`, top and bottom in `v`. That's what makes
//! "as much in as out" exact. Walls all round. Lengths are in cells, times in seconds.

use alloc::vec;
use alloc::vec::Vec;

use super::par::{self, Shared};
use super::poisson::Multigrid;

pub struct Fluid {
    pub w: usize,
    pub h: usize,
    /// The flow across the cells' left and right sides, (w + 1) by h, in cells a second.
    pub u: Vec<f32>,
    /// ...and across their tops and bottoms, w by (h + 1).
    pub v: Vec<f32>,
    /// What's carried along: three amounts a cell (and a fourth place, unused, so a cell
    /// fills a vector register).
    pub dye: Vec<[f32; 4]>,
    /// The pressure (kept from step to step: a good first guess for the next).
    p: Vec<f32>,
    div: Vec<f32>,
    u2: Vec<f32>,
    v2: Vec<f32>,
    back: Vec<[f32; 4]>,
    out: Vec<[f32; 4]>,
    /// The least and most of what was round where each cell's dye came from.
    lo: Vec<[f32; 4]>,
    hi: Vec<[f32; 4]>,
    /// The push that puts swirls back, at each cell's middle.
    fx: Vec<f32>,
    fy: Vec<f32>,
    curl: Vec<f32>,
    mg: Multigrid,
    /// How strongly small swirls are put back (0: not at all).
    pub swirl: f32,
    /// V-cycles a step.
    pub cycles: usize,
    /// The dye carried by looking back and then forward again (sharper); off: looking back
    /// only, as Stam's first paper (to compare).
    pub sharp: bool,
}

/// Where (x, y) is among a grid's cells (`w` by `h`, both at least 2): its top-left
/// neighbour's place, and how far across and down from it (0 to 1).
#[inline(always)]
fn place(w: usize, h: usize, x: f32, y: f32) -> (usize, f32, f32) {
    let x = x.clamp(0.0, (w - 1) as f32);
    let y = y.clamp(0.0, (h - 1) as f32);
    let (i, j) = ((x as usize).min(w - 2), (y as usize).min(h - 2));
    (j * w + i, x - i as f32, y - j as f32)
}

/// `f` (a grid `w` by `h`) at (x, y) in its own cells' numbering, between its four nearest.
#[inline(always)]
fn sample(f: &[f32], w: usize, h: usize, x: f32, y: f32) -> f32 {
    let (at, tx, ty) = place(w, h, x, y);
    let s = &f[at..at + w + 2];
    let (top, bottom) = (s[0] + (s[1] - s[0]) * tx, s[w] + (s[w + 1] - s[w]) * tx);
    top + (bottom - top) * ty
}

/// Cells of four numbers as one run of numbers.
#[inline(always)]
fn flat(v: &[[f32; 4]]) -> &[f32] {
    // SAFETY: an array of four f32 is four f32 in a row.
    unsafe { core::slice::from_raw_parts(v.as_ptr() as *const f32, v.len() * 4) }
}

/// `f(j)` for every row below `h`, on every core.
fn rows(h: usize, f: &(dyn Fn(usize) + Sync)) {
    const BAND: usize = 8;
    par::run(h.div_ceil(BAND), &|part| {
        for j in part * BAND..((part + 1) * BAND).min(h) {
            f(j);
        }
    });
}

impl Fluid {
    pub fn new(w: usize, h: usize) -> Fluid {
        assert!(w >= 2 && h >= 2, "a fluid needs at least two cells each way");
        let cells = || vec![0.0f32; w * h];
        let fours = || vec![[0.0f32; 4]; w * h];
        Fluid {
            w,
            h,
            u: vec![0.0; (w + 1) * h],
            v: vec![0.0; w * (h + 1)],
            dye: fours(),
            p: cells(),
            div: cells(),
            u2: vec![0.0; (w + 1) * h],
            v2: vec![0.0; w * (h + 1)],
            back: fours(),
            out: fours(),
            lo: fours(),
            hi: fours(),
            fx: cells(),
            fy: cells(),
            curl: cells(),
            mg: Multigrid::new(w, h),
            swirl: 0.0,
            cycles: 2,
            sharp: true,
        }
    }

    /// The flow at (x, y) (cells; a cell's middle is at its number and a half).
    #[inline(always)]
    pub fn flow(&self, x: f32, y: f32) -> (f32, f32) {
        (sample(&self.u, self.w + 1, self.h, x, y - 0.5), sample(&self.v, self.w, self.h + 1, x - 0.5, y))
    }

    /// The flow carries itself along.
    fn advect_flow(&mut self, dt: f32) {
        let (w, h) = (self.w, self.h);
        {
            let (u, v) = (&self.u, &self.v);
            let out = Shared(self.u2.as_mut_ptr());
            rows(h, &|j| {
                let out = &out;
                let (ur, v0, v1) = (&u[j * (w + 1)..(j + 1) * (w + 1)], &v[j * w..(j + 1) * w], &v[(j + 1) * w..(j + 2) * w]);
                for i in 1..w {
                    // (The flow along the side's other direction: the four nearest sides'.)
                    let vv = 0.25 * (v0[i - 1] + v0[i] + v1[i - 1] + v1[i]);
                    let (x, y) = (i as f32 - dt * ur[i], j as f32 + 0.5 - dt * vv);
                    // SAFETY: each row writes only its own places.
                    unsafe { *out.0.add(j * (w + 1) + i) = sample(u, w + 1, h, x, y - 0.5) };
                }
            });
            let out = Shared(self.v2.as_mut_ptr());
            rows(h - 1, &|j| {
                let out = &out;
                let j = j + 1;
                let (u0, u1, vr) = (&u[(j - 1) * (w + 1)..j * (w + 1)], &u[j * (w + 1)..(j + 1) * (w + 1)], &v[j * w..(j + 1) * w]);
                for i in 0..w {
                    let uu = 0.25 * (u0[i] + u0[i + 1] + u1[i] + u1[i + 1]);
                    let (x, y) = (i as f32 + 0.5 - dt * uu, j as f32 - dt * vr[i]);
                    unsafe { *out.0.add(j * w + i) = sample(v, w, h + 1, x - 0.5, y) };
                }
            });
        }
        // (The walls' sides stay still: nothing was written there.)
        core::mem::swap(&mut self.u, &mut self.u2);
        core::mem::swap(&mut self.v, &mut self.v2);
    }

    /// Small swirls put back: where the flow turns (its curl), a push round the middle of
    /// the turning, towards where it's strongest.
    fn confine(&mut self, dt: f32) {
        let (w, h) = (self.w, self.h);
        if self.swirl <= 0.0 || w < 3 || h < 3 {
            return;
        }
        {
            let (u, v) = (&self.u, &self.v);
            // The flow at each cell's middle, and from it how fast the fluid there turns.
            let mid = |i: usize, j: usize| (0.5 * (u[j * (w + 1) + i] + u[j * (w + 1) + i + 1]), 0.5 * (v[j * w + i] + v[(j + 1) * w + i]));
            let out = Shared(self.curl.as_mut_ptr());
            rows(h, &|j| {
                let out = &out;
                for i in 0..w {
                    let (l, r) = (i.saturating_sub(1), (i + 1).min(w - 1));
                    let (t, b) = (j.saturating_sub(1), (j + 1).min(h - 1));
                    let c = (mid(r, j).1 - mid(l, j).1) * 0.5 - (mid(i, b).0 - mid(i, t).0) * 0.5;
                    unsafe { *out.0.add(j * w + i) = c };
                }
            });
        }
        // The push at each cell's middle.
        let curl = &self.curl;
        let k = self.swirl * dt;
        let (fx, fy) = (Shared(self.fx.as_mut_ptr()), Shared(self.fy.as_mut_ptr()));
        rows(h, &|j| {
            let (fx, fy) = (&fx, &fy);
            for i in 0..w {
                let (l, r) = (i.saturating_sub(1), (i + 1).min(w - 1));
                let (t, b) = (j.saturating_sub(1), (j + 1).min(h - 1));
                let gx = (curl[j * w + r].abs() - curl[j * w + l].abs()) * 0.5;
                let gy = (curl[b * w + i].abs() - curl[t * w + i].abs()) * 0.5;
                let len = libm::sqrtf(gx * gx + gy * gy) + 1e-5;
                let c = curl[j * w + i];
                unsafe {
                    *fx.0.add(j * w + i) = k * gy / len * c;
                    *fy.0.add(j * w + i) = -k * gx / len * c;
                }
            }
        });
        let (fx, fy) = (&self.fx, &self.fy);
        for j in 0..h {
            for i in 1..w {
                self.u[j * (w + 1) + i] += 0.5 * (fx[j * w + i - 1] + fx[j * w + i]);
            }
        }
        for j in 1..h {
            for i in 0..w {
                self.v[j * w + i] += 0.5 * (fy[(j - 1) * w + i] + fy[j * w + i]);
            }
        }
    }

    /// How much more flows out of each cell than in, the most of any cell.
    pub fn divergence(&mut self) -> f32 {
        let (w, h) = (self.w, self.h);
        let mut worst = 0.0f32;
        for j in 0..h {
            for i in 0..w {
                let d = self.u[j * (w + 1) + i + 1] - self.u[j * (w + 1) + i] + self.v[(j + 1) * w + i] - self.v[j * w + i];
                self.div[j * w + i] = d;
                worst = worst.max(d.abs());
            }
        }
        worst
    }

    /// The flow made to squeeze nothing. Returns what's left of the squeezing (the most of
    /// any cell).
    pub fn project(&mut self) -> f32 {
        let (w, h) = (self.w, self.h);
        self.divergence();
        let left = self.mg.solve(&self.div, &mut self.p, self.cycles);
        let p = &self.p;
        for j in 0..h {
            for i in 1..w {
                self.u[j * (w + 1) + i] -= p[j * w + i] - p[j * w + i - 1];
            }
        }
        for j in 1..h {
            for i in 0..w {
                self.v[j * w + i] -= p[j * w + i] - p[(j - 1) * w + i];
            }
        }
        left
    }

    /// What's carried, carried along.
    fn advect_dye(&mut self, dt: f32) {
        use super::f4;
        let (w, h) = (self.w, self.h);
        let (u, v) = (&self.u, &self.v);
        let sharp = self.sharp;
        // Looking back: each cell takes what was where it came from (and, for later, the
        // least and most of the four cells there). The three amounts go together, four
        // numbers at a time.
        {
            let dye = flat(&self.dye);
            let (back, lo, hi) = (Shared(self.back.as_mut_ptr()), Shared(self.lo.as_mut_ptr()), Shared(self.hi.as_mut_ptr()));
            rows(h, &|j| {
                let (back, lo, hi) = (&back, &lo, &hi);
                let (ur, v0, v1) = (&u[j * (w + 1)..(j + 1) * (w + 1)], &v[j * w..(j + 1) * w], &v[(j + 1) * w..(j + 2) * w]);
                for i in 0..w {
                    let (uu, vv) = (0.5 * (ur[i] + ur[i + 1]), 0.5 * (v0[i] + v1[i]));
                    let (at, tx, ty) = place(w, h, i as f32 - dt * uu, j as f32 - dt * vv);
                    // (`place` keeps the four within the grid.)
                    let (a, b, c, d) = (f4::load(dye, at * 4), f4::load(dye, at * 4 + 4), f4::load(dye, (at + w) * 4), f4::load(dye, (at + w) * 4 + 4));
                    let (tx, ty) = (f4::splat(tx), f4::splat(ty));
                    let top = f4::madd(a, f4::sub(b, a), tx);
                    let bottom = f4::madd(c, f4::sub(d, c), tx);
                    let val = f4::madd(top, f4::sub(bottom, top), ty);
                    // SAFETY: each row writes only its own cells.
                    unsafe {
                        *back.0.add(j * w + i) = f4::store(val);
                        if sharp {
                            *lo.0.add(j * w + i) = f4::store(f4::min(f4::min(a, b), f4::min(c, d)));
                            *hi.0.add(j * w + i) = f4::store(f4::max(f4::max(a, b), f4::max(c, d)));
                        }
                    }
                }
            });
        }
        if !sharp {
            core::mem::swap(&mut self.dye, &mut self.back);
            return;
        }
        // Looking forward again from there should give back what the cell had: half of
        // what it misses by is the blurring, taken off; kept within what was round the
        // place it came from, so no peak or dip appears that nothing put there. (Going
        // back to the plain value there instead, as some do, was tried: stirring then lost
        // 44% of the ink in four seconds where this loses 2.3%.)
        {
            let (dye, back, lo, hi) = (flat(&self.dye), flat(&self.back), flat(&self.lo), flat(&self.hi));
            let out = Shared(self.out.as_mut_ptr());
            let half = f4::splat(0.5);
            rows(h, &|j| {
                let out = &out;
                let (ur, v0, v1) = (&u[j * (w + 1)..(j + 1) * (w + 1)], &v[j * w..(j + 1) * w], &v[(j + 1) * w..(j + 2) * w]);
                for i in 0..w {
                    let (uu, vv) = (0.5 * (ur[i] + ur[i + 1]), 0.5 * (v0[i] + v1[i]));
                    let (at, tx, ty) = place(w, h, i as f32 + dt * uu, j as f32 + dt * vv);
                    let (a, b, c, d) = (f4::load(back, at * 4), f4::load(back, at * 4 + 4), f4::load(back, (at + w) * 4), f4::load(back, (at + w) * 4 + 4));
                    let (tx, ty) = (f4::splat(tx), f4::splat(ty));
                    let top = f4::madd(a, f4::sub(b, a), tx);
                    let bottom = f4::madd(c, f4::sub(d, c), tx);
                    let again = f4::madd(top, f4::sub(bottom, top), ty);
                    let k = (j * w + i) * 4;
                    let val = f4::madd(f4::load(back, k), f4::sub(f4::load(dye, k), again), half);
                    let val = f4::min(f4::max(val, f4::load(lo, k)), f4::load(hi, k));
                    // SAFETY: each row writes only its own cells.
                    unsafe { *out.0.add(j * w + i) = f4::store(val) };
                }
            });
        }
        core::mem::swap(&mut self.dye, &mut self.out);
    }

    /// One step of `dt` seconds. `keep_flow` and `keep_dye`: how much of each is left after
    /// a second (1: all of it). Returns what's left of the squeezing.
    pub fn step(&mut self, dt: f32, keep_flow: f32, keep_dye: f32) -> f32 {
        self.advect_flow(dt);
        self.confine(dt);
        let left = self.project();
        self.advect_dye(dt);
        if keep_flow < 1.0 {
            let k = libm::powf(keep_flow.max(1e-6), dt);
            self.u.iter_mut().for_each(|x| *x *= k);
            self.v.iter_mut().for_each(|x| *x *= k);
        }
        if keep_dye < 1.0 {
            let k = libm::powf(keep_dye.max(1e-6), dt);
            for c in self.dye.iter_mut() {
                *c = [c[0] * k, c[1] * k, c[2] * k, 0.0];
            }
        }
        left
    }

    /// A soft round push and a blob of dye at (x, y): `radius` cells wide, the flow there
    /// changed by (du, dv), `dye` added at its middle.
    pub fn splat(&mut self, x: f32, y: f32, radius: f32, du: f32, dv: f32, dye: [f32; 3]) {
        let (w, h) = (self.w as i32, self.h as i32);
        let r = radius.max(0.5);
        let reach = libm::ceilf(4.0 * r) as i32 + 1;
        let (cx, cy) = (libm::floorf(x) as i32, libm::floorf(y) as i32);
        // (Nothing beyond four radii, the same on every side.)
        let fall = |dx: f32, dy: f32| {
            let d2 = dx * dx + dy * dy;
            if d2 > 16.0 * r * r { 0.0 } else { libm::expf(-d2 / (2.0 * r * r)) }
        };
        for j in (cy - reach).max(0)..(cy + reach + 1).min(h) {
            for i in (cx - reach).max(0)..(cx + reach + 1).min(w) {
                let k = fall(i as f32 + 0.5 - x, j as f32 + 0.5 - y);
                let at = (j * w + i) as usize;
                for c in 0..3 {
                    self.dye[at][c] += dye[c] * k;
                }
            }
        }
        if du != 0.0 || dv != 0.0 {
            for j in (cy - reach).max(0)..(cy + reach + 1).min(h) {
                for i in (cx - reach).max(1)..(cx + reach + 1).min(w) {
                    self.u[(j * (w + 1) + i) as usize] += du * fall(i as f32 - x, j as f32 + 0.5 - y);
                }
            }
            for j in (cy - reach).max(1)..(cy + reach + 1).min(h) {
                for i in (cx - reach).max(0)..(cx + reach + 1).min(w) {
                    self.v[(j * w + i) as usize] += dv * fall(i as f32 + 0.5 - x, j as f32 - y);
                }
            }
        }
    }

    /// Still, and empty.
    pub fn clear(&mut self) {
        self.u.fill(0.0);
        self.v.fill(0.0);
        self.p.fill(0.0);
        self.dye.fill([0.0; 4]);
    }

    /// All the dye there is (of one kind).
    pub fn total(&self, c: usize) -> f64 {
        self.dye.iter().map(|x| x[c] as f64).sum()
    }

    /// The most of one kind of dye in any cell, and the least.
    pub fn most_least(&self, c: usize) -> (f32, f32) {
        self.dye.iter().fold((f32::MIN, f32::MAX), |(m, l), x| (m.max(x[c]), l.min(x[c])))
    }
}
