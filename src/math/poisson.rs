//! Poisson's equation on a grid, by multigrid: find `x` whose Laplacian (each cell's four
//! neighbours less four times itself; at a wall, the neighbours there are) is `rhs`. It's
//! what keeps a fluid from being squeezed (its pressure, `fluid.rs`), and what smooths a
//! patch into a photo.
//!
//! Sweeping the grid (Gauss-Seidel, red cells then black) soon evens out what differs from
//! cell to cell, but takes ever longer for what's spread wide. So what's left after two
//! sweeps is passed to a grid of half the size, where wide is narrow, and that to a
//! smaller one still (a V-cycle): each cycle makes the error about ten times smaller,
//! whatever the grid's size, where sweeping alone would need hundreds of passes.
//!
//! Walls all round (no flow through them: Neumann's condition), so `x` is known only up to
//! a constant, and `rhs` must add up to nothing (its mean is taken off).

use alloc::vec;
use alloc::vec::Vec;

struct Level {
    w: usize,
    h: usize,
    x: Vec<f32>,
    rhs: Vec<f32>,
    res: Vec<f32>,
}

pub struct Multigrid {
    levels: Vec<Level>,
}

/// Rows `0..h` in bands, on every core when the grid is big enough to be worth it.
fn rows(w: usize, h: usize, f: &(dyn Fn(usize) + Sync)) {
    if w * h < 24_000 {
        (0..h).for_each(f);
        return;
    }
    let band = (h / (super::par::threads() * 2)).max(8);
    super::par::run(h.div_ceil(band), &|part| {
        for j in part * band..((part + 1) * band).min(h) {
            f(j);
        }
    });
}

/// A cell at a wall: its neighbours that are there, and how many.
#[inline(always)]
unsafe fn round(x: *const f32, w: usize, h: usize, i: usize, j: usize) -> (f32, f32) {
    let at = j * w + i;
    let (mut sum, mut n) = (0.0f32, 0.0f32);
    unsafe {
        if i > 0 {
            sum += *x.add(at - 1);
            n += 1.0;
        }
        if i + 1 < w {
            sum += *x.add(at + 1);
            n += 1.0;
        }
        if j > 0 {
            sum += *x.add(at - w);
            n += 1.0;
        }
        if j + 1 < h {
            sum += *x.add(at + w);
            n += 1.0;
        }
    }
    (sum, n)
}

/// One colour's cells swept (`colour`: 0 or 1, by x + y): each made what its neighbours and
/// `rhs` say it should be.
fn sweep(w: usize, h: usize, x: &mut [f32], rhs: &[f32], colour: usize) {
    let p = super::par::Shared(x.as_mut_ptr());
    rows(w, h, &|j| {
        let p = &p;
        let first = (j + colour) & 1;
        // SAFETY: a cell of one colour reads only the other colour's cells, which nobody
        // writes during this sweep; each row writes only its own cells.
        unsafe {
            let wall = |i: usize| {
                let (sum, n) = round(p.0, w, h, i, j);
                *p.0.add(j * w + i) = (sum - rhs[j * w + i]) / n;
            };
            if j == 0 || j + 1 == h || w < 3 {
                (first..w).step_by(2).for_each(wall);
                return;
            }
            let mut i = first;
            if i == 0 {
                wall(0);
                i = 2;
            }
            let row = p.0.add(j * w);
            let r = &rhs[j * w..(j + 1) * w];
            while i + 1 < w {
                let c = row.add(i);
                *c = 0.25 * (*c.sub(1) + *c.add(1) + *c.sub(w) + *c.add(w) - r[i]);
                i += 2;
            }
            if i < w {
                wall(i);
            }
        }
    });
}

/// What's left at a cell: `rhs` less the Laplacian of `x`.
#[inline(always)]
fn left_at(w: usize, h: usize, x: &[f32], rhs: &[f32], i: usize, j: usize) -> f32 {
    let at = j * w + i;
    if i > 0 && i + 1 < w && j > 0 && j + 1 < h {
        return rhs[at] - (x[at - 1] + x[at + 1] + x[at - w] + x[at + w] - 4.0 * x[at]);
    }
    // SAFETY: only read.
    let (sum, n) = unsafe { round(x.as_ptr(), w, h, i, j) };
    rhs[at] - (sum - n * x[at])
}

/// What's left: `rhs` less the Laplacian of `x`.
fn residual(w: usize, h: usize, x: &[f32], rhs: &[f32], res: &mut [f32]) {
    let out = super::par::Shared(res.as_mut_ptr());
    rows(w, h, &|j| {
        let out = &out;
        for i in 0..w {
            // SAFETY: each row writes only its own cells.
            unsafe { *out.0.add(j * w + i) = left_at(w, h, x, rhs, i, j) };
        }
    });
}

impl Multigrid {
    /// For a grid `w` by `h`: halved while both sides are even and at least 8.
    pub fn new(w: usize, h: usize) -> Multigrid {
        let mut levels = Vec::new();
        let (mut lw, mut lh) = (w, h);
        loop {
            levels.push(Level { w: lw, h: lh, x: vec![0.0; lw * lh], rhs: vec![0.0; lw * lh], res: vec![0.0; lw * lh] });
            if lw % 2 != 0 || lh % 2 != 0 || lw < 8 || lh < 8 {
                break;
            }
            lw /= 2;
            lh /= 2;
        }
        Multigrid { levels }
    }

    pub fn levels(&self) -> usize {
        self.levels.len()
    }

    fn cycle(&mut self, l: usize) {
        let last = l + 1 == self.levels.len();
        {
            let lv = &mut self.levels[l];
            // (The smallest grid is swept until it's solved.)
            let sweeps = if last { 24 } else { 2 };
            for _ in 0..sweeps {
                sweep(lv.w, lv.h, &mut lv.x, &lv.rhs, 0);
                sweep(lv.w, lv.h, &mut lv.x, &lv.rhs, 1);
            }
            if last {
                return;
            }
        }
        // What's left, on the grid of half the size: each cell there the sum of its four
        // (the average, times four for cells twice as wide).
        let (fine, coarse) = self.levels.split_at_mut(l + 1);
        let (f, c) = (&mut fine[l], &mut coarse[0]);
        {
            let (fw, fh, cw) = (f.w, f.h, c.w);
            let (x, rhs) = (&f.x, &f.rhs);
            let out = super::par::Shared(c.rhs.as_mut_ptr());
            rows(c.w * 4, c.h, &|j| {
                let out = &out;
                for i in 0..cw {
                    let sum = left_at(fw, fh, x, rhs, 2 * i, 2 * j) + left_at(fw, fh, x, rhs, 2 * i + 1, 2 * j) + left_at(fw, fh, x, rhs, 2 * i, 2 * j + 1) + left_at(fw, fh, x, rhs, 2 * i + 1, 2 * j + 1);
                    // SAFETY: each row writes only its own cells.
                    unsafe { *out.0.add(j * cw + i) = sum };
                }
            });
        }
        c.x.fill(0.0);
        self.cycle(l + 1);
        // Its answer added back, smoothly between the bigger cells' middles (nine, three,
        // three and one sixteenths of the four nearest).
        let (fine, coarse) = self.levels.split_at_mut(l + 1);
        let (f, c) = (&mut fine[l], &coarse[0]);
        {
            let (fw, cw, ch) = (f.w, c.w, c.h);
            let cx = &c.x;
            let out = super::par::Shared(f.x.as_mut_ptr());
            rows(f.w, f.h, &|j| {
                let out = &out;
                let (near, far) = (j / 2, if j % 2 == 0 { (j / 2).saturating_sub(1) } else { (j / 2 + 1).min(ch - 1) });
                let (a, b) = (&cx[near * cw..(near + 1) * cw], &cx[far * cw..(far + 1) * cw]);
                for ci in 0..cw {
                    let (l, r) = (ci.saturating_sub(1), (ci + 1).min(cw - 1));
                    let mid = 9.0 * a[ci] + 3.0 * b[ci];
                    // SAFETY: each row writes only its own cells.
                    unsafe {
                        *out.0.add(j * fw + 2 * ci) += (mid + 3.0 * a[l] + b[l]) * (1.0 / 16.0);
                        *out.0.add(j * fw + 2 * ci + 1) += (mid + 3.0 * a[r] + b[r]) * (1.0 / 16.0);
                    }
                }
            });
        }
        let lv = &mut self.levels[l];
        for _ in 0..2 {
            sweep(lv.w, lv.h, &mut lv.x, &lv.rhs, 0);
            sweep(lv.w, lv.h, &mut lv.x, &lv.rhs, 1);
        }
    }

    /// `cycles` V-cycles on `x` (its starting guess: the last answer, if things change
    /// little) for `rhs`. Returns how big what's left is (the largest cell's).
    pub fn solve(&mut self, rhs: &[f32], x: &mut [f32], cycles: usize) -> f32 {
        let lv = &mut self.levels[0];
        let n = lv.w * lv.h;
        let mean = rhs[..n].iter().sum::<f32>() / n as f32;
        for (r, &v) in lv.rhs.iter_mut().zip(rhs) {
            *r = v - mean;
        }
        lv.x.copy_from_slice(&x[..n]);
        for _ in 0..cycles {
            self.cycle(0);
        }
        let lv = &mut self.levels[0];
        residual(lv.w, lv.h, &lv.x, &lv.rhs, &mut lv.res);
        x[..n].copy_from_slice(&lv.x);
        lv.res.iter().fold(0.0f32, |m, r| m.max(r.abs()))
    }
}
