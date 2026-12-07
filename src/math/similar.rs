//! Photos that look alike: a perceptual hash, 64 bits that stay nearly the same when a photo
//! is made smaller, saved again as a JPEG of another quality, brightened a little or given a
//! thin border, and differ in about half their bits between different photos (pHash:
//! Zauner 2010; as the `imagehash` library makes it).
//!
//! The photo is averaged down to 32 by 32 grey pixels; their cosine transform's lowest 8 by
//! 8 frequencies (the photo's broad shape: where it's light and dark) are each compared with
//! the median of those 64, one bit each. Two photos' hashes differing in up to 8 bits look
//! alike; the same photo saved twice differs in 0 to 4. Grouping compares every pair (64
//! bits apart in one instruction: 10,000 photos in a fraction of a second) and joins the
//! pairs that are near (union-find), the exact copies first by their bytes' hash.

use alloc::vec;
use alloc::vec::Vec;

const N: usize = 32;
const K: usize = 8;

/// The 32-by-32 grey picture of an image of `w` by `h` pixels (0xAARRGGBB), each grey pixel
/// the average of the pixels it covers (a box filter: the whole photo counts, not samples).
pub fn grey32(px: &[u32], w: usize, h: usize) -> [f32; N * N] {
    let mut out = [0f32; N * N];
    if w == 0 || h == 0 || px.len() < w * h {
        return out;
    }
    let mut sum = [0f32; N * N];
    let mut count = [0f32; N * N];
    for y in 0..h {
        let gy = y * N / h;
        let row = &px[y * w..y * w + w];
        for (x, &p) in row.iter().enumerate() {
            let gx = x * N / w;
            let (r, g, b) = ((p >> 16) & 255, (p >> 8) & 255, p & 255);
            // BT.601 luma, as image libraries make grey.
            sum[gy * N + gx] += (299 * r + 587 * g + 114 * b) as f32 / 1000.0;
            count[gy * N + gx] += 1.0;
        }
    }
    // A picture smaller than 32 across: its pixels stretched over the cells they reach.
    for gy in 0..N {
        for gx in 0..N {
            let i = gy * N + gx;
            out[i] = if count[i] > 0.0 {
                sum[i] / count[i]
            } else {
                let (x, y) = ((gx * w / N).min(w - 1), (gy * h / N).min(h - 1));
                let p = px[y * w + x];
                (299 * ((p >> 16) & 255) + 587 * ((p >> 8) & 255) + 114 * (p & 255)) as f32 / 1000.0
            };
        }
    }
    out
}

/// The cosine transform's basis for the lowest 8 of 32 frequencies (DCT-II).
fn basis() -> [[f32; N]; K] {
    let mut b = [[0f32; N]; K];
    for (k, row) in b.iter_mut().enumerate() {
        for (n, v) in row.iter_mut().enumerate() {
            *v = libm::cosf(core::f32::consts::PI * k as f32 * (2 * n + 1) as f32 / (2 * N) as f32);
        }
    }
    b
}

/// The hash of a 32-by-32 grey picture.
pub fn hash_grey(g: &[f32; N * N]) -> u64 {
    let b = basis();
    // Rows first (32 rows, 8 frequencies each), then down the columns.
    let mut rows = [[0f32; K]; N];
    for (y, r) in rows.iter_mut().enumerate() {
        for (k, v) in r.iter_mut().enumerate() {
            *v = (0..N).map(|x| g[y * N + x] * b[k][x]).sum();
        }
    }
    let mut c = [0f32; K * K];
    for ky in 0..K {
        for kx in 0..K {
            c[ky * K + kx] = (0..N).map(|y| rows[y][kx] * b[ky][y]).sum();
        }
    }
    let mut sorted = c;
    sorted.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
    let median = (sorted[31] + sorted[32]) / 2.0;
    c.iter().enumerate().fold(0u64, |h, (i, &v)| if v > median { h | 1 << (63 - i) } else { h })
}

/// The perceptual hash of an image of `w` by `h` pixels.
pub fn phash(px: &[u32], w: usize, h: usize) -> u64 {
    hash_grey(&grey32(px, w, h))
}

/// How many bits two hashes differ in (0: the same; about 32: unrelated).
#[inline]
pub fn distance(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// Up to this many bits apart, two photos look alike.
pub const ALIKE: u32 = 8;

/// The groups of things that are the same (`exact`: their bytes' hash and size) or look
/// alike (`look`: perceptual hashes at most `near` bits apart), largest first; things in no
/// group are left out. Each group's members are in the order given.
pub fn groups(exact: &[(u64, u64)], look: &[Option<u64>], near: u32) -> Vec<Vec<usize>> {
    let n = exact.len().min(look.len());
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    fn join(p: &mut [usize], a: usize, b: usize) {
        let (ra, rb) = (root(p, a), root(p, b));
        if ra != rb {
            p[ra.max(rb)] = ra.min(rb);
        }
    }
    // The same bytes: sorted by their hash so copies sit together.
    let mut by: Vec<usize> = (0..n).collect();
    by.sort_unstable_by_key(|&i| exact[i]);
    for w in by.windows(2) {
        if exact[w[0]] == exact[w[1]] {
            join(&mut parent, w[0], w[1]);
        }
    }
    let have: Vec<(usize, u64)> = (0..n).filter_map(|i| look[i].map(|h| (i, h))).collect();
    for (a, &(i, hi)) in have.iter().enumerate() {
        for &(j, hj) in &have[a + 1..] {
            if distance(hi, hj) <= near {
                join(&mut parent, i, j);
            }
        }
    }
    let mut by_root: Vec<Vec<usize>> = vec![Vec::new(); n];
    for i in 0..n {
        let r = root(&mut parent, i);
        by_root[r].push(i);
    }
    let mut out: Vec<Vec<usize>> = by_root.into_iter().filter(|g| g.len() > 1).collect();
    out.sort_by(|a, b| b.len().cmp(&a.len()).then(a[0].cmp(&b[0])));
    out
}
