//! Mending an old record: clicks and crackle found and filled in.
//!
//! Music is predictable a little way ahead: each sample is close to a weighted sum of the
//! few dozen before it (an autoregressive model, fitted to each stretch by Burg's method). A
//! click is a sudden jump no such sum foresees, so where the prediction misses by far more
//! than it usually does (eight times its usual miss, or four at full strength), there's a
//! click. Those samples are then made again as the ones that fit the model best with the
//! good samples either side (least-squares autoregressive interpolation: Vaseghi and
//! Rayner; Godsill and Rayner, "Digital Audio Restoration", 1998), which carries the music
//! on through the gap rather than smoothing it over.

use alloc::vec;
use alloc::vec::Vec;

/// The model's length, the stretch fitted at a time, and the longest gap mended (a longer
/// one isn't a click).
const ORDER: usize = 24;
const BLOCK: usize = 4096;
const LONGEST: usize = 160;

/// Burg's method: the prediction coefficients (x[n] predicted as the sum of a[k] x[n-1-k]).
pub fn burg(x: &[f32], order: usize) -> Vec<f64> {
    let n = x.len();
    let mut a = vec![0.0f64; order];
    if n <= order + 1 {
        return a;
    }
    let mut f: Vec<f64> = x.iter().map(|&v| v as f64).collect();
    let mut b = f.clone();
    let mut prev = vec![0.0f64; order];
    for m in 0..order {
        let (mut num, mut den) = (0.0f64, 0.0f64);
        for i in m + 1..n {
            num += f[i] * b[i - 1];
            den += f[i] * f[i] + b[i - 1] * b[i - 1];
        }
        let k = if den > 1e-30 { 2.0 * num / den } else { 0.0 };
        // a's new coefficients from the old (Levinson's step).
        prev[..m].copy_from_slice(&a[..m]);
        a[m] = k;
        for j in 0..m {
            a[j] = prev[j] - k * prev[m - 1 - j];
        }
        for i in (m + 1..n).rev() {
            let fi = f[i];
            f[i] = fi - k * b[i - 1];
            b[i] = b[i - 1] - k * fi;
        }
    }
    a
}

/// What the model fails to predict at sample `i` (needs `ORDER` samples before it).
#[inline]
fn miss(x: &[f32], a: &[f64], i: usize) -> f64 {
    let mut p = 0.0f64;
    for k in 0..a.len() {
        p += a[k] * x[i - 1 - k] as f64;
    }
    x[i] as f64 - p
}

/// The samples `from..to` of `x` made again from the model `a` and the good samples round
/// them (needs ORDER good samples before and after).
fn fill(x: &mut [f32], a: &[f64], from: usize, to: usize) {
    let m = to - from;
    let p = a.len();
    // The prediction-error filter: e[n] = sum of c[l] x[n - l], c = 1, -a1, -a2, ...
    let mut c = vec![1.0f64; p + 1];
    for k in 0..p {
        c[k + 1] = -a[k];
    }
    // The misses with the gap set to nothing, over every sample the gap affects.
    let saved: Vec<f32> = x[from..to].to_vec();
    for v in x[from..to].iter_mut() {
        *v = 0.0;
    }
    let span = m + p;
    let mut e0 = vec![0.0f64; span];
    for (j, e) in e0.iter_mut().enumerate() {
        let n = from + j;
        let mut s = 0.0;
        for l in 0..=p {
            s += c[l] * x[n - l] as f64;
        }
        *e = s;
    }
    // Normal equations: R u = rhs, R[i][j] = sum of c[l] c[l + |i - j|].
    let cc = |d: usize| -> f64 { if d > p { 0.0 } else { (0..=p - d).map(|l| c[l] * c[l + d]).sum() } };
    let mut r = vec![0.0f64; m * m];
    for i in 0..m {
        for j in 0..m {
            r[i * m + j] = cc(i.abs_diff(j));
        }
    }
    let mut rhs = vec![0.0f64; m];
    for (i, v) in rhs.iter_mut().enumerate() {
        let mut s = 0.0;
        for l in 0..=p {
            if i + l < span {
                s += c[l] * e0[i + l];
            }
        }
        *v = -s;
    }
    // Cholesky (R is symmetric and positive).
    for j in 0..m {
        let mut d = r[j * m + j];
        for k in 0..j {
            d -= r[j * m + k] * r[j * m + k];
        }
        if d <= 1e-12 {
            x[from..to].copy_from_slice(&saved);
            return;
        }
        let d = libm::sqrt(d);
        r[j * m + j] = d;
        for i in j + 1..m {
            let mut s = r[i * m + j];
            for k in 0..j {
                s -= r[i * m + k] * r[j * m + k];
            }
            r[i * m + j] = s / d;
        }
    }
    for i in 0..m {
        let mut s = rhs[i];
        for k in 0..i {
            s -= r[i * m + k] * rhs[k];
        }
        rhs[i] = s / r[i * m + i];
    }
    for i in (0..m).rev() {
        let mut s = rhs[i];
        for k in i + 1..m {
            s -= r[k * m + i] * rhs[k];
        }
        rhs[i] = s / r[i * m + i];
    }
    for i in 0..m {
        x[from + i] = rhs[i] as f32;
    }
}

/// Clicks taken out of one channel (`x`, in place), `strength` 0 to 1 (how small a click is
/// still found). Returns how many were mended.
pub fn declick(x: &mut [f32], strength: f32) -> usize {
    let n = x.len();
    let k = 8.0 - 4.0 * strength.clamp(0.0, 1.0) as f64;
    let mut mended = 0;
    let mut at = ORDER;
    while at + ORDER < n {
        let end = (at + BLOCK).min(n - ORDER - 1);
        if end <= at + ORDER {
            break;
        }
        let a = burg(&x[at - ORDER..end + ORDER], ORDER);
        let e: Vec<f64> = (at..end).map(|i| miss(x, &a, i)).collect();
        // The usual miss near each sample (the middle size over 512 round it, worked out
        // every 64): a note's start misses for a while, and raises it; a click doesn't.
        let len = e.len();
        let mut usual = vec![0.0f64; len.div_ceil(64)];
        for (c, u) in usual.iter_mut().enumerate() {
            let mid = c * 64 + 32;
            let (lo, hi) = (mid.saturating_sub(256), (mid + 256).min(len));
            let mut sizes: Vec<f64> = e[lo..hi].iter().map(|v| v.abs()).collect();
            let m = sizes.len() / 2;
            sizes.select_nth_unstable_by(m, |p, q| p.partial_cmp(q).unwrap_or(core::cmp::Ordering::Equal));
            *u = sizes[m] * 1.4826;
        }
        // Where it misses badly: from just before the jump to well after (a click's tail is
        // predictable, so it doesn't miss, but it's still the click).
        // (And at least 0.002 of full scale, about -54 dB: a very clean recording predicts so
        // well that the gentlest start of a note would otherwise count.)
        let mut bad = vec![false; len];
        for (j, v) in e.iter().enumerate() {
            let u = usual[j / 64];
            if v.abs() > (k * u).max(0.002) {
                for d in j.saturating_sub(3)..(j + 16).min(len) {
                    bad[d] = true;
                }
            }
        }
        let mut j = 0;
        while j < bad.len() {
            if !bad[j] {
                j += 1;
                continue;
            }
            let s = j;
            while j < bad.len() && bad[j] {
                j += 1;
            }
            let (from, to) = (at + s, at + j);
            if to - from <= LONGEST && from >= ORDER && to + ORDER < n {
                fill(x, &a, from, to);
                mended += 1;
            }
        }
        at = end;
    }
    mended
}
