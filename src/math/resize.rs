//! Pictures made bigger, smaller, turned and put into perspective, sharply.
//!
//! - **Resizing** with a choice of filter: linear (soft), Catmull-Rom's cubic (sharp, the
//!   usual "bicubic": best for enlarging) or Lanczos's (three lobes of a windowed sinc: the
//!   sharpest for shrinking, without ringing to speak of). Shrinking widens the filter by the same factor, so every source
//!   pixel counts and nothing shimmers (no aliasing). Done in two passes (across, then down),
//!   on light weighed by how opaque it is, a band of rows to each core.
//! - **Sampling** anywhere between pixels with the cubic, for turning and warping.
//! - **Perspective**: the homography taking any four points to any other four (a photo of a
//!   page taken at an angle to the page seen square on), the page's true shape from the
//!   camera its photo implies, and warping a picture through any such map, several samples
//!   a pixel where the map shrinks.
//! - **Finding a page** in a photo: what's lighter than its background (Otsu's threshold),
//!   the largest such piece, its outline (convex hull) and the four-cornered shape of most
//!   area inside that.

use alloc::vec;
use alloc::vec::Vec;

use super::par::{run, Shared};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Filter {
    Linear,
    Cubic,
    Lanczos,
}

impl Filter {
    /// How far the filter reaches (source pixels, at the same size).
    pub fn reach(self) -> f32 {
        match self {
            Filter::Linear => 1.0,
            Filter::Cubic => 2.0,
            Filter::Lanczos => 3.0,
        }
    }

    /// The filter's weight `x` pixels away.
    pub fn weight(self, x: f32) -> f32 {
        let x = x.abs();
        match self {
            Filter::Linear => (1.0 - x).max(0.0),
            // Catmull-Rom (Keys' cubic with a = -0.5).
            Filter::Cubic => {
                if x < 1.0 {
                    1.5 * x * x * x - 2.5 * x * x + 1.0
                } else if x < 2.0 {
                    -0.5 * x * x * x + 2.5 * x * x - 4.0 * x + 2.0
                } else {
                    0.0
                }
            }
            Filter::Lanczos => {
                if x < 1e-6 {
                    1.0
                } else if x < 3.0 {
                    let px = core::f32::consts::PI * x;
                    3.0 * libm::sinf(px) * libm::sinf(px / 3.0) / (px * px)
                } else {
                    0.0
                }
            }
        }
    }
}

/// For each output pixel along a line: the first source pixel it takes from and its weights
/// (adding up to 1).
struct Taps {
    first: Vec<usize>,
    n: usize,
    w: Vec<f32>,
}

fn taps(src: usize, dst: usize, f: Filter) -> Taps {
    let scale = src as f32 / dst as f32;
    let widen = scale.max(1.0);
    let reach = f.reach() * widen;
    let n = (libm::ceilf(reach) as usize * 2 + 1).min(src.max(1));
    let mut first = Vec::with_capacity(dst);
    let mut w = vec![0.0f32; dst * n];
    for i in 0..dst {
        let centre = (i as f32 + 0.5) * scale - 0.5;
        let start = (libm::floorf(centre - reach) as isize + 1).clamp(0, (src - n) as isize) as usize;
        let ws = &mut w[i * n..(i + 1) * n];
        let mut sum = 0.0;
        for (k, v) in ws.iter_mut().enumerate() {
            *v = f.weight(((start + k) as f32 - centre) / widen);
            sum += *v;
        }
        if sum.abs() > 1e-6 {
            ws.iter_mut().for_each(|v| *v /= sum);
        }
        first.push(start);
    }
    Taps { first, n, w }
}

/// A picture (0xAARRGGBB, `sw` by `sh`) resized to `dw` by `dh`.
pub fn resize(px: &[u32], sw: usize, sh: usize, dw: usize, dh: usize, f: Filter) -> Vec<u32> {
    let mut out = vec![0u32; dw * dh];
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        return out;
    }
    let (tx, ty) = (taps(sw, dw, f), taps(sh, dh, f));
    let opaque = px.iter().step_by(97).all(|&p| p >> 24 == 255);
    // Bands of 16 output rows: each works out the source rows it needs across (to the new
    // width), then down. (Several bands at once, one per core: little memory at a time.)
    const BAND: usize = 16;
    let bands = dh.div_ceil(BAND);
    let o = Shared(out.as_mut_ptr());
    let (tx, ty) = (&tx, &ty);
    run(bands, &|b| {
        let o = &o;
        let (y0, y1) = (b * BAND, ((b + 1) * BAND).min(dh));
        let s0 = ty.first[y0];
        let s1 = (ty.first[y1 - 1] + ty.n).min(sh);
        // The source rows s0..s1 across, as light (four channels, premultiplied).
        let mut across = vec![0.0f32; (s1 - s0) * dw * 4];
        for sy in s0..s1 {
            let row = &px[sy * sw..(sy + 1) * sw];
            let line = &mut across[(sy - s0) * dw * 4..(sy - s0 + 1) * dw * 4];
            for x in 0..dw {
                let (start, ws) = (tx.first[x], &tx.w[x * tx.n..(x + 1) * tx.n]);
                let mut acc = [0.0f32; 4];
                for (k, &wk) in ws.iter().enumerate() {
                    let p = row[start + k];
                    let a = if opaque { 1.0 } else { (p >> 24) as f32 / 255.0 };
                    acc[0] += wk * ((p >> 16) & 255) as f32 * a;
                    acc[1] += wk * ((p >> 8) & 255) as f32 * a;
                    acc[2] += wk * (p & 255) as f32 * a;
                    acc[3] += wk * a;
                }
                line[x * 4..x * 4 + 4].copy_from_slice(&acc);
            }
        }
        for y in y0..y1 {
            let (start, ws) = (ty.first[y], &ty.w[y * ty.n..(y + 1) * ty.n]);
            // SAFETY: each band writes its own rows.
            let orow = unsafe { core::slice::from_raw_parts_mut(o.0.add(y * dw), dw) };
            for (x, op) in orow.iter_mut().enumerate() {
                let mut acc = [0.0f32; 4];
                for (k, &wk) in ws.iter().enumerate() {
                    let i = ((start + k - s0) * dw + x) * 4;
                    for c in 0..4 {
                        acc[c] += wk * across[i + c];
                    }
                }
                *op = pack(acc, opaque);
            }
        }
    });
    out
}

/// Premultiplied light (0 to 255, alpha 0 to 1) as a pixel.
#[inline]
fn pack(acc: [f32; 4], opaque: bool) -> u32 {
    if opaque {
        let b = |v: f32| (v + 0.5).clamp(0.0, 255.0) as u32;
        return 0xFF00_0000 | b(acc[0]) << 16 | b(acc[1]) << 8 | b(acc[2]);
    }
    let a = acc[3].clamp(0.0, 1.0);
    if a < 1.0 / 512.0 {
        return 0;
    }
    let b = |v: f32| (v / a + 0.5).clamp(0.0, 255.0) as u32;
    ((a * 255.0 + 0.5) as u32) << 24 | b(acc[0]) << 16 | b(acc[1]) << 8 | b(acc[2])
}

/// The picture at (x, y) between pixels (pixel centres at whole numbers), by Catmull-Rom's
/// cubic over the 4 by 4 pixels round it: premultiplied light, 0 to 255 and alpha 0 to 1.
/// Outside the picture its edge carries on.
pub fn sample(px: &[u32], w: usize, h: usize, x: f32, y: f32) -> [f32; 4] {
    let (fx, fy) = (libm::floorf(x), libm::floorf(y));
    let (ix, iy) = (fx as isize, fy as isize);
    let (tx, ty) = (x - fx, y - fy);
    let wts = |t: f32| [Filter::Cubic.weight(t + 1.0), Filter::Cubic.weight(t), Filter::Cubic.weight(1.0 - t), Filter::Cubic.weight(2.0 - t)];
    let (wx, wy) = (wts(tx), wts(ty));
    let mut acc = [0.0f32; 4];
    for (j, &wyj) in wy.iter().enumerate() {
        let sy = (iy + j as isize - 1).clamp(0, h as isize - 1) as usize;
        let row = &px[sy * w..(sy + 1) * w];
        let mut racc = [0.0f32; 4];
        for (i, &wxi) in wx.iter().enumerate() {
            let p = row[(ix + i as isize - 1).clamp(0, w as isize - 1) as usize];
            let a = (p >> 24) as f32 / 255.0;
            racc[0] += wxi * ((p >> 16) & 255) as f32 * a;
            racc[1] += wxi * ((p >> 8) & 255) as f32 * a;
            racc[2] += wxi * (p & 255) as f32 * a;
            racc[3] += wxi * a;
        }
        for c in 0..4 {
            acc[c] += wyj * racc[c];
        }
    }
    acc
}

/// A picture warped: each output pixel (`dw` by `dh`) taken from the source where `map`
/// says (output pixel centre to source position). Where the map shrinks the picture, several
/// samples a pixel (up to 4 by 4), so fine detail averages instead of breaking up.
pub fn warp(px: &[u32], sw: usize, sh: usize, dw: usize, dh: usize, map: &(dyn Fn(f32, f32) -> (f32, f32) + Sync)) -> Vec<u32> {
    let mut out = vec![0u32; dw * dh];
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        return out;
    }
    let opaque = px.iter().step_by(97).all(|&p| p >> 24 == 255);
    let o = Shared(out.as_mut_ptr());
    const BAND: usize = 8;
    run(dh.div_ceil(BAND), &|b| {
        let o = &o;
        for y in b * BAND..((b + 1) * BAND).min(dh) {
            // SAFETY: each band writes its own rows.
            let orow = unsafe { core::slice::from_raw_parts_mut(o.0.add(y * dw), dw) };
            for (x, op) in orow.iter_mut().enumerate() {
                let (cx, cy) = (x as f32, y as f32);
                let p = map(cx, cy);
                // How much a pixel's width here covers of the source.
                let (px1, py1) = (map(cx + 1.0, cy), map(cx, cy + 1.0));
                let span = libm::sqrtf((px1.0 - p.0) * (px1.0 - p.0) + (px1.1 - p.1) * (px1.1 - p.1)).max(libm::sqrtf((py1.0 - p.0) * (py1.0 - p.0) + (py1.1 - p.1) * (py1.1 - p.1)));
                let n = (libm::ceilf(span - 0.25) as usize).clamp(1, 4);
                let mut acc = [0.0f32; 4];
                if n == 1 {
                    acc = sample(px, sw, sh, p.0, p.1);
                } else {
                    for j in 0..n {
                        for i in 0..n {
                            let (u, v) = (cx + (i as f32 + 0.5) / n as f32 - 0.5, cy + (j as f32 + 0.5) / n as f32 - 0.5);
                            let q = map(u, v);
                            let s = sample(px, sw, sh, q.0, q.1);
                            for c in 0..4 {
                                acc[c] += s[c];
                            }
                        }
                    }
                    let k = 1.0 / (n * n) as f32;
                    acc.iter_mut().for_each(|v| *v *= k);
                }
                *op = pack(acc, opaque);
            }
        }
    });
    out
}

// ---- perspective ------------------------------------------------------------------------

/// A projective map of the plane (a 3 by 3 matrix, by rows): (x, y) to
/// ((ax + by + c) / (gx + hy + i), (dx + ey + f) / (gx + hy + i)).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Homography(pub [f64; 9]);

impl Homography {
    /// The map taking each of four points to the matching one of four others (none three of
    /// either in a line), by solving the eight equations they make.
    pub fn from_points(from: [(f64, f64); 4], to: [(f64, f64); 4]) -> Option<Homography> {
        let mut m = [[0.0f64; 9]; 8];
        for k in 0..4 {
            let ((x, y), (u, v)) = (from[k], to[k]);
            m[2 * k] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
            m[2 * k + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
        }
        // Gaussian elimination with the largest pivot each column.
        for c in 0..8 {
            let p = (c..8).max_by(|&a, &b| m[a][c].abs().partial_cmp(&m[b][c].abs()).unwrap_or(core::cmp::Ordering::Equal))?;
            if m[p][c].abs() < 1e-12 {
                return None;
            }
            m.swap(c, p);
            for r in 0..8 {
                if r != c {
                    let k = m[r][c] / m[c][c];
                    for j in c..9 {
                        m[r][j] -= k * m[c][j];
                    }
                }
            }
        }
        let s: Vec<f64> = (0..8).map(|r| m[r][8] / m[r][r]).collect();
        Some(Homography([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7], 1.0]))
    }

    pub fn map(&self, x: f64, y: f64) -> (f64, f64) {
        let h = &self.0;
        let d = h[6] * x + h[7] * y + h[8];
        ((h[0] * x + h[1] * y + h[2]) / d, (h[3] * x + h[4] * y + h[5]) / d)
    }

    /// The map back.
    pub fn inverse(&self) -> Option<Homography> {
        let h = &self.0;
        let a = [
            h[4] * h[8] - h[5] * h[7],
            h[2] * h[7] - h[1] * h[8],
            h[1] * h[5] - h[2] * h[4],
            h[5] * h[6] - h[3] * h[8],
            h[0] * h[8] - h[2] * h[6],
            h[2] * h[3] - h[0] * h[5],
            h[3] * h[7] - h[4] * h[6],
            h[1] * h[6] - h[0] * h[7],
            h[0] * h[4] - h[1] * h[3],
        ];
        let det = h[0] * a[0] + h[1] * a[3] + h[2] * a[6];
        if det.abs() < 1e-18 {
            return None;
        }
        let k = 1.0 / (a[8] / det);
        Some(Homography(a.map(|v| v / det * k)))
    }
}

/// How big a page photographed with these corners (top-left, top-right, bottom-right,
/// bottom-left) is, seen square on: each side the longer of the two opposite it.
pub fn page_size(c: [(f32, f32); 4]) -> (f32, f32) {
    let d = |a: (f32, f32), b: (f32, f32)| libm::sqrtf((a.0 - b.0) * (a.0 - b.0) + (a.1 - b.1) * (a.1 - b.1));
    (d(c[0], c[1]).max(d(c[3], c[2])), d(c[0], c[3]).max(d(c[1], c[2])))
}

/// A page's true shape (width over height) from its corners in a photo (top-left,
/// top-right, bottom-right, bottom-left), taken with an ordinary camera (square pixels,
/// looking through the middle of the photo, `w` by `h`): the focal length worked out from
/// how the page's sides converge, and from it the page as seen square on (Zhang and He,
/// "Whiteboard scanning and image enhancement", 2007). None where the corners don't fit a
/// camera (then the sides' lengths are all there is to go on).
pub fn page_aspect(c: [(f32, f32); 4], w: f32, h: f32) -> Option<f32> {
    // Corners as rays from the photo's middle: m1 top-left, m2 top-right, m3 bottom-left,
    // m4 bottom-right.
    let m = |p: (f32, f32)| [(p.0 - w / 2.0) as f64, (p.1 - h / 2.0) as f64, 1.0f64];
    let (m1, m2, m3, m4) = (m(c[0]), m(c[1]), m(c[3]), m(c[2]));
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (d2, d3) = (dot(cross(m2, m4), m3), dot(cross(m3, m4), m2));
    if d2.abs() < 1e-9 || d3.abs() < 1e-9 {
        return None;
    }
    let k2 = dot(cross(m1, m4), m3) / d2;
    let k3 = dot(cross(m1, m4), m2) / d3;
    let n2 = [k2 * m2[0] - m1[0], k2 * m2[1] - m1[1], k2 * m2[2] - m1[2]];
    let n3 = [k3 * m3[0] - m1[0], k3 * m3[1] - m1[1], k3 * m3[2] - m1[2]];
    let zz = n2[2] * n3[2];
    // Seen nearly square on, the sides hardly converge and the focal length can't be told:
    // then the shape is as the sides are.
    let f2 = if zz.abs() > 1e-9 { -(n2[0] * n3[0] + n2[1] * n3[1]) / zz } else { 0.0 };
    let r2 = if f2 > 0.0 && zz.abs() > 1e-6 {
        (n2[0] * n2[0] + n2[1] * n2[1] + f2 * n2[2] * n2[2]) / (n3[0] * n3[0] + n3[1] * n3[1] + f2 * n3[2] * n3[2])
    } else {
        (n2[0] * n2[0] + n2[1] * n2[1]) / (n3[0] * n3[0] + n3[1] * n3[1])
    };
    let r = libm::sqrt(r2) as f32;
    (r.is_finite() && (0.1..10.0).contains(&r)).then_some(r)
}

// ---- finding a page -------------------------------------------------------------------------

/// Otsu's threshold: the brightness that best splits a picture's counts into two groups
/// (most different on average, each as alike within as can be).
pub fn otsu(counts: &[u32; 256]) -> u8 {
    let total: f64 = counts.iter().map(|&c| c as f64).sum();
    let sum: f64 = counts.iter().enumerate().map(|(v, &c)| v as f64 * c as f64).sum();
    let (mut w0, mut s0, mut best, mut at) = (0.0f64, 0.0f64, -1.0f64, 0u8);
    for (t, &c) in counts.iter().enumerate() {
        w0 += c as f64;
        s0 += t as f64 * c as f64;
        let w1 = total - w0;
        if w0 == 0.0 || w1 == 0.0 {
            continue;
        }
        let (m0, m1) = (s0 / w0, (sum - s0) / w1);
        let between = w0 * w1 * (m0 - m1) * (m0 - m1);
        if between > best {
            best = between;
            at = t as u8;
        }
    }
    at
}

/// The convex hull of points (Andrew's monotone chain), going round anticlockwise as y
/// goes up (clockwise on a screen).
pub fn hull(mut pts: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    pts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: (f32, f32), a: (f32, f32), b: (f32, f32)| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let mut out: Vec<(f32, f32)> = Vec::with_capacity(pts.len() * 2);
    for pass in 0..2 {
        let start = out.len();
        let it: Vec<(f32, f32)> = if pass == 0 { pts.clone() } else { pts.iter().rev().copied().collect() };
        for p in it {
            while out.len() >= start + 2 && cross(out[out.len() - 2], out[out.len() - 1], p) <= 0.0 {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
    }
    out
}

/// The four of a convex polygon's corners that make the quadrilateral of most area: for each
/// pair of corners as its diagonal, the farthest corner on each side of it (which, the
/// polygon being convex, only moves on as the diagonal turns: n² steps, not n⁴).
pub fn largest_quad(poly: &[(f32, f32)]) -> Option<[(f32, f32); 4]> {
    let n = poly.len();
    if n < 4 {
        return None;
    }
    let p = |i: usize| poly[i % n];
    let tri = |a: usize, b: usize, c: usize| {
        let (a, b, c) = (p(a), p(b), p(c));
        ((b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)).abs() / 2.0
    };
    let mut best = (0.0f32, [0usize; 4]);
    for i in 0..n {
        let (mut j, mut l) = (i + 1, i + 3);
        for k in i + 2..i + n - 1 {
            j = j.min(k - 1);
            while j + 1 < k && tri(i, j + 1, k) >= tri(i, j, k) {
                j += 1;
            }
            l = l.max(k + 1);
            while l + 1 < i + n && tri(k, l + 1, i) >= tri(k, l, i) {
                l += 1;
            }
            let a = tri(i, j, k) + tri(k, l, i);
            if a > best.0 {
                best = (a, [i, j, k, l]);
            }
        }
    }
    if best.0 <= 0.0 {
        return None;
    }
    Some(best.1.map(p))
}

/// Four corners in order round the page: top-left, top-right, bottom-right, bottom-left.
pub fn order_corners(q: [(f32, f32); 4]) -> [(f32, f32); 4] {
    let (cx, cy) = (q.iter().map(|p| p.0).sum::<f32>() / 4.0, q.iter().map(|p| p.1).sum::<f32>() / 4.0);
    let mut v = q;
    // Round by angle from the middle (clockwise on a screen, starting from straight left).
    v.sort_by(|a, b| libm::atan2f(a.1 - cy, a.0 - cx).partial_cmp(&libm::atan2f(b.1 - cy, b.0 - cx)).unwrap_or(core::cmp::Ordering::Equal));
    // Start at the corner nearest the top left.
    let first = (0..4).min_by(|&a, &b| (v[a].0 + v[a].1).partial_cmp(&(v[b].0 + v[b].1)).unwrap_or(core::cmp::Ordering::Equal)).unwrap_or(0);
    [v[first], v[(first + 1) % 4], v[(first + 2) % 4], v[(first + 3) % 4]]
}

/// Where a page (lighter than what it lies on) is in a picture's brightness (`w` by `h`): its
/// four corners in order round it (top-left first), or None if no piece of the picture
/// looks like one (too small, or nearly all of it).
pub fn find_page(lum: &[u8], w: usize, h: usize) -> Option<[(f32, f32); 4]> {
    if w < 8 || h < 8 {
        return None;
    }
    let mut counts = [0u32; 256];
    for &v in lum {
        counts[v as usize] += 1;
    }
    let t = otsu(&counts);
    // The pieces lighter than the threshold (each pixel's piece, found row by row with a
    // union of labels).
    let mut label = vec![0u32; w * h];
    let mut parent: Vec<u32> = vec![0];
    fn find(parent: &mut [u32], mut a: u32) -> u32 {
        while parent[a as usize] != a {
            parent[a as usize] = parent[parent[a as usize] as usize];
            a = parent[a as usize];
        }
        a
    }
    for y in 0..h {
        for x in 0..w {
            if lum[y * w + x] <= t {
                continue;
            }
            let up = if y > 0 { label[(y - 1) * w + x] } else { 0 };
            let left = if x > 0 { label[y * w + x - 1] } else { 0 };
            label[y * w + x] = match (up, left) {
                (0, 0) => {
                    parent.push(parent.len() as u32);
                    parent.len() as u32 - 1
                }
                (a, 0) | (0, a) => a,
                (a, b) => {
                    let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
                    if ra != rb {
                        parent[ra.max(rb) as usize] = ra.min(rb);
                    }
                    ra.min(rb)
                }
            };
        }
    }
    let mut size = vec![0usize; parent.len()];
    for l in label.iter_mut().filter(|l| **l != 0) {
        *l = find(&mut parent, *l);
        size[*l as usize] += 1;
    }
    let (big, n) = size.iter().enumerate().max_by_key(|&(_, &s)| s)?;
    if *n < w * h / 10 || *n > w * h * 96 / 100 {
        return None;
    }
    // Its outline: the first and last pixel of it on each row are enough for the hull.
    let mut pts = Vec::new();
    for y in 0..h {
        let row = &label[y * w..(y + 1) * w];
        if let Some(a) = row.iter().position(|&l| l == big as u32) {
            let b = w - 1 - row.iter().rev().position(|&l| l == big as u32).unwrap_or(0);
            pts.push((a as f32, y as f32));
            pts.push((b as f32 + 1.0, y as f32));
            pts.push((a as f32, y as f32 + 1.0));
            pts.push((b as f32 + 1.0, y as f32 + 1.0));
        }
    }
    let q = largest_quad(&hull(pts))?;
    // A page fills most of its outline (a blob that's round or ragged doesn't).
    let quad_area = {
        let mut a = 0.0;
        for i in 0..4 {
            let (p, r) = (q[i], q[(i + 1) % 4]);
            a += p.0 * r.1 - r.0 * p.1;
        }
        (a / 2.0).abs()
    };
    if (*n as f32) < quad_area * 0.85 {
        return None;
    }
    Some(order_corners(q))
}
