//! The fast Fourier transform (complex, power-of-two lengths, in place) and, on it, cosine
//! series: a signal on N evenly spaced points as a sum of cosines that all have zero slope
//! at both ends, which is what waves between walls are made of (`wave.rs`).
//!
//! The cosine series is done with one N-point FFT (Makhoul, "A Fast Cosine Transform in One
//! and Two Dimensions", 1980): the points are taken evens first, then odds backwards, and
//! the result turned by an eighth-of-a-step phase.

use alloc::vec;
use alloc::vec::Vec;

/// A complex FFT of one length.
pub struct Fft {
    n: usize,
    /// Each place's partner with its bits reversed.
    rev: Vec<u32>,
    /// cos and sin of 2πk/m for k below m/2, for each stage's m (2, 4, 8... n) one after
    /// another: each stage reads its own run of them straight through.
    cos: Vec<f32>,
    sin: Vec<f32>,
}

impl Fft {
    /// `n` must be a power of two.
    pub fn new(n: usize) -> Fft {
        assert!(n.is_power_of_two(), "the FFT's length must be a power of two");
        let bits = n.trailing_zeros();
        let rev = (0..n as u32).map(|i| if bits == 0 { 0 } else { i.reverse_bits() >> (32 - bits) }).collect();
        let (mut cos, mut sin) = (Vec::with_capacity(n), Vec::with_capacity(n));
        let mut half = 1;
        while half < n {
            for k in 0..half {
                let a = core::f64::consts::PI * k as f64 / half as f64;
                cos.push(libm::cos(a) as f32);
                sin.push(libm::sin(a) as f32);
            }
            half *= 2;
        }
        Fft { n, rev, cos, sin }
    }

    pub fn len(&self) -> usize {
        self.n
    }

    /// X[k] = sum of x[j] e^(-2πi jk/n) (`inverse`: e^(+2πi jk/n), not divided by n).
    pub fn run(&self, re: &mut [f32], im: &mut [f32], inverse: bool) {
        let n = self.n;
        let (re, im) = (&mut re[..n], &mut im[..n]);
        for i in 0..n {
            let j = self.rev[i] as usize;
            if j > i {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let sign = if inverse { 1.0 } else { -1.0 };
        let mut half = 1;
        while half < n {
            // (This stage's turns: `half` of them, from place half - 1 on.)
            let (cs, ss) = (&self.cos[half - 1..2 * half - 1], &self.sin[half - 1..2 * half - 1]);
            for (r, i) in re.chunks_exact_mut(2 * half).zip(im.chunks_exact_mut(2 * half)) {
                let (ra, rb) = r.split_at_mut(half);
                let (ia, ib) = i.split_at_mut(half);
                for k in 0..half {
                    let (c, s) = (cs[k], sign * ss[k]);
                    let (tr, ti) = (rb[k] * c - ib[k] * s, rb[k] * s + ib[k] * c);
                    rb[k] = ra[k] - tr;
                    ib[k] = ia[k] - ti;
                    ra[k] += tr;
                    ia[k] += ti;
                }
            }
            half *= 2;
        }
    }
}

/// Cosine series on `n` points: x[j] = sum over k of a[k] cos(πk(j + ½)/n).
pub struct Cosines {
    fft: Fft,
    /// cos and sin of πk/2n.
    cos: Vec<f32>,
    sin: Vec<f32>,
}

/// Room for one transform's working (kept by the caller, one a thread).
pub struct Scratch {
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Cosines {
    pub fn new(n: usize) -> Cosines {
        let (mut cos, mut sin) = (Vec::with_capacity(n), Vec::with_capacity(n));
        for k in 0..n {
            let a = core::f64::consts::PI * k as f64 / (2 * n) as f64;
            cos.push(libm::cos(a) as f32);
            sin.push(libm::sin(a) as f32);
        }
        Cosines { fft: Fft::new(n), cos, sin }
    }

    pub fn len(&self) -> usize {
        self.fft.n
    }

    pub fn scratch(&self) -> Scratch {
        Scratch { re: vec![0.0; self.fft.n], im: vec![0.0; self.fft.n] }
    }

    /// The signal from its amplitudes: `x[j * stride]` for j below n from `a[k * stride]`
    /// (the two may be the same places: the amplitudes are all read first).
    pub fn synth(&self, a: &[f32], x: &mut [f32], stride: usize, s: &mut Scratch) {
        let n = self.fft.n;
        // V[k] = e^(iπk/2n) (a[k] - i a[n-k]), V[0] = 2 a[0]; the signal is half the real
        // part of its inverse FFT, evens first then odds backwards.
        s.re[0] = 2.0 * a[0];
        s.im[0] = 0.0;
        for k in 1..n {
            let (p, q) = (a[k * stride], a[(n - k) * stride]);
            s.re[k] = self.cos[k] * p + self.sin[k] * q;
            s.im[k] = self.sin[k] * p - self.cos[k] * q;
        }
        self.fft.run(&mut s.re, &mut s.im, true);
        for j in 0..n / 2 {
            x[2 * j * stride] = 0.5 * s.re[j];
            x[(2 * j + 1) * stride] = 0.5 * s.re[n - 1 - j];
        }
        if n == 1 {
            x[0] = 0.5 * s.re[0];
        }
    }

    /// The amplitudes of a signal (so that `synth` gives it back).
    pub fn analyse(&self, x: &[f32], a: &mut [f32], stride: usize, s: &mut Scratch) {
        let n = self.fft.n;
        for j in 0..n / 2 {
            s.re[j] = x[2 * j * stride];
            s.re[n - 1 - j] = x[(2 * j + 1) * stride];
        }
        if n == 1 {
            s.re[0] = x[0];
        }
        s.im.fill(0.0);
        self.fft.run(&mut s.re, &mut s.im, false);
        // The sum of x[j] cos(πk(j + ½)/n) is the real part of e^(-iπk/2n) V[k].
        let scale = 2.0 / n as f32;
        for k in 0..n {
            a[k * stride] = (self.cos[k] * s.re[k] + self.sin[k] * s.im[k]) * scale;
        }
        a[0] *= 0.5;
    }
}

/// A grid `w` by `h` (rows of `w`) from its cosine amplitudes, both ways at once: rows, then
/// columns, each on every core.
pub fn synth2(cx: &Cosines, cy: &Cosines, grid: &mut [f32]) {
    let (w, h) = (cx.len(), cy.len());
    let g = super::par::Shared(grid.as_mut_ptr());
    const ROWS: usize = 16;
    super::par::run(h.div_ceil(ROWS), &|part| {
        let g = &g;
        let mut s = cx.scratch();
        let mut row = vec![0.0f32; w];
        for y in part * ROWS..((part + 1) * ROWS).min(h) {
            // SAFETY: each part has its own rows.
            let r = unsafe { core::slice::from_raw_parts_mut(g.0.add(y * w), w) };
            row.copy_from_slice(r);
            cx.synth(&row, r, 1, &mut s);
        }
    });
    const COLS: usize = 16;
    super::par::run(w.div_ceil(COLS), &|part| {
        let g = &g;
        let mut s = cy.scratch();
        let mut col = vec![0.0f32; h];
        let mut out = vec![0.0f32; h];
        for x in part * COLS..((part + 1) * COLS).min(w) {
            for y in 0..h {
                // SAFETY: each part has its own columns.
                col[y] = unsafe { *g.0.add(y * w + x) };
            }
            cy.synth(&col, &mut out, 1, &mut s);
            for y in 0..h {
                unsafe { *g.0.add(y * w + x) = out[y] };
            }
        }
    });
}

/// A complex FFT of a grid `w` by `h` (rows of `w`; both powers of two): rows, then columns,
/// each on every core. What finds where one picture matches another best, all places at
/// once (a correlation is a product of transforms).
pub struct Fft2 {
    pub w: usize,
    pub h: usize,
    row: Fft,
    col: Fft,
}

impl Fft2 {
    pub fn new(w: usize, h: usize) -> Fft2 {
        Fft2 { w, h, row: Fft::new(w), col: Fft::new(h) }
    }

    /// Both ways, in place (`inverse`: not divided by w times h).
    pub fn run(&self, re: &mut [f32], im: &mut [f32], inverse: bool) {
        let (w, h) = (self.w, self.h);
        let (pr, pi) = (super::par::Shared(re.as_mut_ptr()), super::par::Shared(im.as_mut_ptr()));
        const ROWS: usize = 8;
        super::par::run(h.div_ceil(ROWS), &|part| {
            let (pr, pi) = (&pr, &pi);
            for y in part * ROWS..((part + 1) * ROWS).min(h) {
                // SAFETY: each part has its own rows.
                let (r, i) = unsafe { (core::slice::from_raw_parts_mut(pr.0.add(y * w), w), core::slice::from_raw_parts_mut(pi.0.add(y * w), w)) };
                self.row.run(r, i, inverse);
            }
        });
        const COLS: usize = 8;
        super::par::run(w.div_ceil(COLS), &|part| {
            let (pr, pi) = (&pr, &pi);
            let (mut cr, mut ci) = (vec![0.0f32; h], vec![0.0f32; h]);
            for x in part * COLS..((part + 1) * COLS).min(w) {
                // SAFETY: each part has its own columns.
                unsafe {
                    for y in 0..h {
                        cr[y] = *pr.0.add(y * w + x);
                        ci[y] = *pi.0.add(y * w + x);
                    }
                    self.col.run(&mut cr, &mut ci, inverse);
                    for y in 0..h {
                        *pr.0.add(y * w + x) = cr[y];
                        *pi.0.add(y * w + x) = ci[y];
                    }
                }
            }
        });
    }
}
