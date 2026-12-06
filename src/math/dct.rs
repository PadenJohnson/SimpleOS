//! The cosine transform of 8 by 8 blocks (the one JPEG uses), four numbers at once, and on it
//! taking the noise out of a picture (Yu and Sapiro, "DCT image denoising: a simple and
//! effective image denoising algorithm", 2011): every 8 by 8 block, overlapping (two cells
//! apart), turned into its 64 cosines; those too faint to be anything but noise (below a few
//! times the noise's spread) dropped; turned back; and each cell made the average of what its
//! sixteen blocks say, the blocks that kept fewer cosines (smooth ones, surer of themselves)
//! counting for more.
//!
//! Detail is made of a few strong cosines and noise of many faint ones, so this keeps edges
//! sharp where blurring would smear them.

use alloc::vec;
use alloc::vec::Vec;

use super::f4;

/// The 8-point cosine transform (orthonormal: what goes in is what comes back, and its
/// energy too), as rows: `c[k][j]` = how much of cosine `k` place `j` has.
pub struct Dct8 {
    c: [[f32; 8]; 8],
}

impl Dct8 {
    pub fn new() -> Dct8 {
        let mut c = [[0.0f32; 8]; 8];
        for (k, row) in c.iter_mut().enumerate() {
            let scale = if k == 0 { libm::sqrt(1.0 / 8.0) } else { libm::sqrt(2.0 / 8.0) };
            for (j, v) in row.iter_mut().enumerate() {
                *v = (scale * libm::cos(core::f64::consts::PI * (2 * j + 1) as f64 * k as f64 / 16.0)) as f32;
            }
        }
        Dct8 { c }
    }

    /// The block (8 rows of 8) into its cosines, in place: rows, then columns.
    pub fn forward(&self, b: &mut [f32; 64]) {
        let c = &self.c;
        // Rows: z[r][k] = sum over j of b[r][j] c[k][j], four k at a time.
        let cols: [[f32; 8]; 8] = core::array::from_fn(|j| core::array::from_fn(|k| c[k][j]));
        let mut z = [0.0f32; 64];
        for r in 0..8 {
            let (mut lo, mut hi) = (f4::splat(0.0), f4::splat(0.0));
            for j in 0..8 {
                let v = f4::splat(b[r * 8 + j]);
                lo = f4::madd(lo, v, f4::load(&cols[j], 0));
                hi = f4::madd(hi, v, f4::load(&cols[j], 4));
            }
            z[r * 8..r * 8 + 4].copy_from_slice(&f4::store(lo));
            z[r * 8 + 4..r * 8 + 8].copy_from_slice(&f4::store(hi));
        }
        // Columns: b[k][col] = sum over r of c[k][r] z[r][col], four columns at a time.
        for k in 0..8 {
            let (mut lo, mut hi) = (f4::splat(0.0), f4::splat(0.0));
            for r in 0..8 {
                let v = f4::splat(c[k][r]);
                lo = f4::madd(lo, v, f4::load(&z, r * 8));
                hi = f4::madd(hi, v, f4::load(&z, r * 8 + 4));
            }
            b[k * 8..k * 8 + 4].copy_from_slice(&f4::store(lo));
            b[k * 8 + 4..k * 8 + 8].copy_from_slice(&f4::store(hi));
        }
    }

    /// The cosines back into the block, in place.
    pub fn inverse(&self, b: &mut [f32; 64]) {
        let c = &self.c;
        // Rows: z[r][j] = sum over k of b[r][k] c[k][j].
        let mut z = [0.0f32; 64];
        for r in 0..8 {
            let (mut lo, mut hi) = (f4::splat(0.0), f4::splat(0.0));
            for k in 0..8 {
                let v = f4::splat(b[r * 8 + k]);
                lo = f4::madd(lo, v, f4::load(&c[k], 0));
                hi = f4::madd(hi, v, f4::load(&c[k], 4));
            }
            z[r * 8..r * 8 + 4].copy_from_slice(&f4::store(lo));
            z[r * 8 + 4..r * 8 + 8].copy_from_slice(&f4::store(hi));
        }
        // Columns: b[j][col] = sum over k of c[k][j] z[k][col].
        for j in 0..8 {
            let (mut lo, mut hi) = (f4::splat(0.0), f4::splat(0.0));
            for k in 0..8 {
                let v = f4::splat(c[k][j]);
                lo = f4::madd(lo, v, f4::load(&z, k * 8));
                hi = f4::madd(hi, v, f4::load(&z, k * 8 + 4));
            }
            b[j * 8..j * 8 + 4].copy_from_slice(&f4::store(lo));
            b[j * 8 + 4..j * 8 + 8].copy_from_slice(&f4::store(hi));
        }
    }
}

impl Default for Dct8 {
    fn default() -> Self {
        Self::new()
    }
}

/// Where the blocks start along a side of `n` cells: every other cell, and the last block
/// right at the end (so every cell is in some).
fn starts(n: usize) -> Vec<usize> {
    if n < 8 {
        return Vec::new();
    }
    let mut v: Vec<usize> = (0..=n - 8).step_by(2).collect();
    if *v.last().unwrap() != n - 8 {
        v.push(n - 8);
    }
    v
}

/// The noise taken out of a plane of numbers `w` by `h`: cosines fainter than `thresh`
/// dropped (the block's average always kept). On every core.
pub fn denoise_plane(x: &[f32], w: usize, h: usize, thresh: f32) -> Vec<f32> {
    if w < 8 || h < 8 || thresh <= 0.0 {
        return x[..w * h].to_vec();
    }
    let dct = Dct8::new();
    let (ys, xs) = (starts(h), starts(w));
    let mut acc = vec![0.0f32; w * h];
    let mut weight = vec![0.0f32; w * h];
    let (pa, pw) = (super::par::Shared(acc.as_mut_ptr()), super::par::Shared(weight.as_mut_ptr()));
    let block_row = |y: usize| {
        let (pa, pw) = (&pa, &pw);
        let mut b = [0.0f32; 64];
        for &x0 in &xs {
            for r in 0..8 {
                b[r * 8..r * 8 + 8].copy_from_slice(&x[(y + r) * w + x0..(y + r) * w + x0 + 8]);
            }
            dct.forward(&mut b);
            let mut kept = 0u32;
            for v in b[1..].iter_mut() {
                if v.abs() < thresh {
                    *v = 0.0;
                } else {
                    kept += 1;
                }
            }
            dct.inverse(&mut b);
            let wt = 1.0 / (1 + kept) as f32;
            for r in 0..8 {
                // SAFETY: blocks being added at once are 8 or more rows apart (see below).
                unsafe {
                    let (a, s) = (pa.0.add((y + r) * w + x0), pw.0.add((y + r) * w + x0));
                    for c in 0..8 {
                        *a.add(c) += wt * b[r * 8 + c];
                        *s.add(c) += wt;
                    }
                }
            }
        }
    };
    // Rows of blocks in four turns (starting rows 0, 2, 4, 6 apart from a multiple of 8), so
    // the rows done together never overlap; the last row (at h - 8) on its own.
    let regular: Vec<usize> = ys.iter().copied().filter(|y| y % 2 == 0).collect();
    for phase in 0..4 {
        let rows: Vec<usize> = regular.iter().copied().filter(|y| (y / 2) % 4 == phase).collect();
        super::par::run(rows.len(), &|k| block_row(rows[k]));
    }
    if (h - 8) % 2 == 1 {
        block_row(h - 8);
    }
    for (a, &s) in acc.iter_mut().zip(&weight) {
        *a /= s.max(1e-12);
    }
    acc
}

/// The spread of the noise in a plane (σ), from the finest detail on the diagonal (each 2 by 2
/// square's a - b - c + d, halved), whose middle size is mostly noise (Donoho and Johnstone:
/// the middle size over 0.6745).
pub fn noise_spread(x: &[f32], w: usize, h: usize) -> f32 {
    let mut d: Vec<f32> = Vec::new();
    let step = ((w / 2) * (h / 2) / 100_000).max(1);
    let mut k = 0usize;
    for j in (0..h.saturating_sub(1)).step_by(2) {
        for i in (0..w.saturating_sub(1)).step_by(2) {
            k += 1;
            if k % step != 0 {
                continue;
            }
            let (a, b, c, e) = (x[j * w + i], x[j * w + i + 1], x[(j + 1) * w + i], x[(j + 1) * w + i + 1]);
            d.push(((a - b - c + e) * 0.5).abs());
        }
    }
    if d.is_empty() {
        return 0.0;
    }
    let mid = d.len() / 2;
    d.select_nth_unstable_by(mid, |a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
    d[mid] / 0.6745
}
