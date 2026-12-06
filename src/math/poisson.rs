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
//!
//! `Fill` is the same inside a region of any shape whose edge holds its values (Dirichlet's
//! condition), four numbers a cell: a patch smoothed into a photo, a hole filled.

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

// ---- inside a region of any shape -----------------------------------------------------------

/// A cell of four numbers (a photo's red, green and blue, and one spare).
pub type Cell = [f32; 4];

/// One grid of a `Fill`: which cells are to be found, listed by colour (red cells, then
/// black, as `x + y` is even or odd), those next to the grid's edge apart.
struct Patch {
    w: usize,
    h: usize,
    free: Vec<bool>,
    /// Free cells with all four neighbours inside the grid, by colour.
    inner: [Vec<u32>; 2],
    /// Free cells at the grid's edge (fewer neighbours: the edge is a wall), by colour.
    edge: [Vec<u32>; 2],
    x: Vec<Cell>,
    rhs: Vec<Cell>,
    /// `rhs` is nothing everywhere (a membrane): not read.
    flat_rhs: bool,
}

impl Patch {
    fn new(w: usize, h: usize, free: Vec<bool>) -> Patch {
        let (mut inner, mut edge) = ([Vec::new(), Vec::new()], [Vec::new(), Vec::new()]);
        for j in 0..h {
            for i in 0..w {
                if free[j * w + i] {
                    let list = if i > 0 && j > 0 && i + 1 < w && j + 1 < h { &mut inner } else { &mut edge };
                    list[(i + j) & 1].push((j * w + i) as u32);
                }
            }
        }
        Patch { w, h, free, inner, edge, x: vec![[0.0; 4]; w * h], rhs: vec![[0.0; 4]; w * h], flat_rhs: false }
    }

    fn count(&self) -> usize {
        self.inner[0].len() + self.inner[1].len() + self.edge[0].len() + self.edge[1].len()
    }

    /// The neighbours a cell at the edge has, added up, and how many.
    #[inline(always)]
    fn round(x: &[Cell], w: usize, h: usize, at: usize) -> (super::f4::F4, f32) {
        use super::f4;
        let (i, j) = (at % w, at / w);
        let flat = flat(x);
        let (mut sum, mut n) = (f4::splat(0.0), 0.0);
        for (ok, k) in [(i > 0, at.wrapping_sub(1)), (i + 1 < w, at + 1), (j > 0, at.wrapping_sub(w)), (j + 1 < h, at + w)] {
            if ok {
                sum = f4::add(sum, f4::load(flat, k * 4));
                n += 1.0;
            }
        }
        (sum, n)
    }

    /// One colour's free cells each made what its neighbours and `rhs` say.
    fn sweep(&mut self, colour: usize) {
        use super::f4;
        let (w, h) = (self.w, self.h);
        let quarter = f4::splat(0.25);
        let rhs = flat(&self.rhs);
        let x = super::par::Shared(self.x.as_mut_ptr() as *mut f32);
        let n = self.x.len() * 4;
        let flat_rhs = self.flat_rhs;
        // SAFETY: a cell of one colour reads only cells of the other, which nobody writes
        // in this sweep; each piece writes only its own cells.
        pieces(&self.inner[colour], &|_, part| unsafe {
            let x = &x;
            let xs = core::slice::from_raw_parts(x.0 as *const f32, n);
            for &at in part {
                let at = at as usize;
                let sum = f4::add(f4::add(f4::load(xs, (at - 1) * 4), f4::load(xs, (at + 1) * 4)), f4::add(f4::load(xs, (at - w) * 4), f4::load(xs, (at + w) * 4)));
                let v = if flat_rhs { f4::mul(sum, quarter) } else { f4::mul(f4::sub(sum, f4::load(rhs, at * 4)), quarter) };
                *(x.0.add(at * 4) as *mut Cell) = f4::store(v);
            }
        });
        for &at in &self.edge[colour] {
            let at = at as usize;
            let (sum, n) = Self::round(&self.x, w, h, at);
            let v = f4::mul(f4::sub(sum, f4::load(rhs, at * 4)), f4::splat(1.0 / n.max(1.0)));
            self.x[at] = f4::store(v);
        }
    }

    /// What's left at a free cell: `rhs` less the Laplacian of `x`.
    #[inline(always)]
    fn left(&self, at: usize) -> super::f4::F4 {
        use super::f4;
        let (w, h) = (self.w, self.h);
        let (i, j) = (at % w, at / w);
        let xs = flat(&self.x);
        let (sum, n) = if i > 0 && j > 0 && i + 1 < w && j + 1 < h {
            (f4::add(f4::add(f4::load(xs, (at - 1) * 4), f4::load(xs, (at + 1) * 4)), f4::add(f4::load(xs, (at - w) * 4), f4::load(xs, (at + w) * 4))), 4.0)
        } else {
            Self::round(&self.x, w, h, at)
        };
        f4::sub(f4::load(flat(&self.rhs), at * 4), f4::sub(sum, f4::mul(f4::splat(n), f4::load(xs, at * 4))))
    }

    fn largest_left(&self) -> f32 {
        use super::f4;
        let mut most = 0.0f32;
        for list in self.inner.iter().chain(self.edge.iter()) {
            let mut each = vec![0.0f32; super::par::threads() * 2 + 1];
            let out = super::par::Shared(each.as_mut_ptr());
            pieces(list, &|k, part| {
                let out = &out;
                let mut m = f4::splat(0.0);
                for &at in part {
                    m = f4::max(m, f4::abs(self.left(at as usize)));
                }
                // SAFETY: each piece writes only its own place.
                unsafe { *out.0.add(k) = f4::store(m).iter().fold(0.0f32, |a, &v| a.max(v)) };
            });
            most = each.iter().fold(most, |a, &v| a.max(v));
        }
        most
    }
}

/// `f` on pieces of a list of cells, on every core when it's long.
fn pieces(list: &[u32], f: &(dyn Fn(usize, &[u32]) + Sync)) {
    if list.len() < 16_384 {
        f(0, list);
        return;
    }
    let piece = list.len().div_ceil(super::par::threads() * 2);
    super::par::run(list.len().div_ceil(piece), &|k| f(k, &list[k * piece..((k + 1) * piece).min(list.len())]));
}

/// The cells as one run of numbers.
fn flat(c: &[Cell]) -> &[f32] {
    // SAFETY: [f32; 4] is four f32s in a row.
    unsafe { core::slice::from_raw_parts(c.as_ptr() as *const f32, c.len() * 4) }
}

/// Poisson's equation inside a region of any shape whose edge is held (Dirichlet's
/// condition), four numbers a cell at once: what smooths a patch into a photo so that no seam
/// shows (Pérez, Gangnet and Blake, "Poisson Image Editing", 2003) and, with nothing asked
/// inside, fills a hole as smoothly as can be (a membrane stretched over its edge).
///
/// Cells that aren't free hold their values. The grid's own edge is a wall (as in
/// `Multigrid`), so a region may run up to it. The same V-cycles as `Multigrid`, on grids of
/// half the size: a cell there is free only if all four of its are (were it free when any
/// was, the region would grow at each size until nothing held it), and the cells held there
/// are held at nothing (it's corrections that are passed down).
pub struct Fill {
    levels: Vec<Patch>,
}

impl Fill {
    /// For a `w` by `h` grid whose cells `free` are to be found.
    pub fn new(w: usize, h: usize, free: &[bool]) -> Fill {
        let mut levels = vec![Patch::new(w, h, free[..w * h].to_vec())];
        loop {
            let f = levels.last().unwrap();
            if f.count() <= 48 || f.w < 4 || f.h < 4 || levels.len() >= 14 {
                break;
            }
            let (cw, ch) = (f.w.div_ceil(2), f.h.div_ceil(2));
            let mut free = vec![true; cw * ch];
            for j in 0..f.h {
                for i in 0..f.w {
                    if !f.free[j * f.w + i] {
                        free[(j / 2) * cw + i / 2] = false;
                    }
                }
            }
            levels.push(Patch::new(cw, ch, free));
        }
        Fill { levels }
    }

    pub fn levels(&self) -> usize {
        self.levels.len()
    }

    /// How many cells are to be found.
    pub fn count(&self) -> usize {
        self.levels[0].count()
    }

    fn cycle(&mut self, l: usize) {
        use super::f4;
        let last = l + 1 == self.levels.len();
        {
            let p = &mut self.levels[l];
            for _ in 0..if last { 40 } else { 2 } {
                p.sweep(0);
                p.sweep(1);
            }
            if last {
                return;
            }
        }
        // What's left, passed down: each free cell there the sum of its four's (all free).
        let (fine, coarse) = self.levels.split_at_mut(l + 1);
        let (f, c) = (&fine[l], &mut coarse[0]);
        c.x.fill([0.0; 4]);
        let (fw, fh, cw) = (f.w as u32, f.h as u32, c.w as u32);
        let out = super::par::Shared(c.rhs.as_mut_ptr());
        for list in c.inner.iter().chain(c.edge.iter()) {
            pieces(list, &|_, part| {
                let out = &out;
                for &k in part {
                    let (ci, cj) = (k % cw, k / cw);
                    let mut sum = f4::splat(0.0);
                    for (a, b) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let (i, j) = (2 * ci + a, 2 * cj + b);
                        if i < fw && j < fh {
                            sum = f4::add(sum, f.left((j * fw + i) as usize));
                        }
                    }
                    // SAFETY: each coarse cell is in one list once.
                    unsafe { *out.0.add(k as usize) = f4::store(sum) };
                }
            });
        }
        self.cycle(l + 1);
        // Its answer added back to the free cells, smoothly between the bigger cells'
        // middles (nine, three, three and one sixteenths of the four nearest).
        let (fine, coarse) = self.levels.split_at_mut(l + 1);
        let (f, c) = (&mut fine[l], &coarse[0]);
        let cx = flat(&c.x);
        let (fw, cw, ch) = (f.w as u32, c.w as u32, c.h as u32);
        let (k9, k3, k1) = (f4::splat(9.0 / 16.0), f4::splat(3.0 / 16.0), f4::splat(1.0 / 16.0));
        let x = super::par::Shared(f.x.as_mut_ptr());
        for list in f.inner.iter().chain(f.edge.iter()) {
            pieces(list, &|_, part| {
                let x = &x;
                for &at in part {
                    let (i, j) = (at % fw, at / fw);
                    let (ci, cj) = (i / 2, j / 2);
                    let fi = if i % 2 == 0 { ci.saturating_sub(1) } else { (ci + 1).min(cw - 1) };
                    let fj = if j % 2 == 0 { cj.saturating_sub(1) } else { (cj + 1).min(ch - 1) };
                    let g = |a: u32, b: u32| f4::load(cx, ((b * cw + a) * 4) as usize);
                    let v = f4::madd(f4::madd(f4::madd(f4::mul(g(ci, cj), k9), g(fi, cj), k3), g(ci, fj), k3), g(fi, fj), k1);
                    // SAFETY: each fine cell is in one list once.
                    unsafe {
                        let p = x.0.add(at as usize);
                        *p = f4::store(f4::add(f4::load(&*p, 0), v));
                    }
                }
            });
        }
        for _ in 0..2 {
            f.sweep(0);
            f.sweep(1);
        }
    }

    /// Find `x` on the free cells (it holds the held cells' values, and a first guess on the
    /// free ones) whose Laplacian there is `rhs` (none: nothing, a membrane). V-cycles until
    /// what's left is below `close` or `cycles` have been done; returns what's left (the
    /// largest cell's) and how many cycles it took.
    pub fn solve(&mut self, x: &mut [Cell], rhs: Option<&[Cell]>, close: f32, cycles: usize) -> (f32, usize) {
        let p = &mut self.levels[0];
        let n = p.w * p.h;
        p.x.copy_from_slice(&x[..n]);
        match rhs {
            Some(r) => p.rhs.copy_from_slice(&r[..n]),
            None => p.rhs.fill([0.0; 4]),
        }
        p.flat_rhs = rhs.is_none();
        let mut left = self.levels[0].largest_left();
        let mut done = 0;
        while left > close && done < cycles {
            self.cycle(0);
            done += 1;
            left = self.levels[0].largest_left();
        }
        let p = &self.levels[0];
        for list in p.inner.iter().chain(p.edge.iter()) {
            for &at in list {
                x[at as usize] = p.x[at as usize];
            }
        }
        (left, done)
    }
}
