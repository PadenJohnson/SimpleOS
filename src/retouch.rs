//! Fixing photos, with the mathematics core: spots and things painted over and covered with
//! a matching part of the photo (the best match found for every place at once with the FFT,
//! then blended in by solving Poisson's equation, so no seam shows) or, when big, built up
//! from small patches that fit (`patch`); dust and hairs on scanned prints found and filled
//! smoothly; faded colours brought back; and noise taken out (`dct`).
//!
//! Free of the kernel (pixels are 0xAARRGGBB words, `w` by `h`), so `tools/mathtest` checks it
//! on the host.

use alloc::vec;
use alloc::vec::Vec;

use crate::math::fft::Fft2;
use crate::math::poisson::{Cell, Fill};

/// A spot painted over: where (the brush's path in the photo's own frame, before turning or
/// cropping, in parts of its width and height), how wide (the brush's radius, a part of the
/// photo's longer side), and how it's covered: from one place (how far from the spot, in
/// parts of the width and height), or, for a big one, built up from patches (`fill`, with
/// the random guesses `seed` picks).
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub path: Vec<[f32; 2]>,
    pub radius: f32,
    pub from: [f32; 2],
    pub fill: bool,
    pub seed: u32,
}

/// Spots this big (pixels covered, on the photo the editor works on) or bigger are built up
/// from patches when no one place matches round them well (`POOR`): in a smooth sky one
/// cover blends best; in leaves or waves pieces from many places fit better.
pub const FILL_FROM: f32 = 2500.0;

/// One cover rated worse than this (`find_source_rated`) is a poor fit. (A tree on a sunset
/// horizon rated 0.21, covered perfectly from one place; leaves 1.8, snow 2.2 and waves 6.0
/// came out better from patches.)
pub const POOR: f32 = 1.0;

/// How many pixels a brush of radius `r` along `pts` covers (near enough).
pub fn area(pts: &[(f32, f32)], r: f32) -> f32 {
    let len: f32 = pts.windows(2).map(|s| libm::sqrtf((s[1].0 - s[0].0) * (s[1].0 - s[0].0) + (s[1].1 - s[0].1) * (s[1].1 - s[0].1))).sum();
    core::f32::consts::PI * r * r + 2.0 * r * len
}

impl Spot {
    /// In pixels of a `w` by `h` picture: the path, the radius, the offset.
    pub fn at(&self, w: usize, h: usize) -> (Vec<(f32, f32)>, f32, (i32, i32)) {
        let pts = self.path.iter().map(|p| (p[0] * w as f32, p[1] * h as f32)).collect();
        let r = (self.radius * w.max(h) as f32).max(1.0);
        let off = (libm::roundf(self.from[0] * w as f32) as i32, libm::roundf(self.from[1] * h as f32) as i32);
        (pts, r, off)
    }
}

#[inline]
fn rgb(p: u32) -> Cell {
    [((p >> 16) & 0xFF) as f32, ((p >> 8) & 0xFF) as f32, (p & 0xFF) as f32, 0.0]
}

#[inline]
fn pack(a: u32, c: Cell) -> u32 {
    let q = |v: f32| (v + 0.5).clamp(0.0, 255.0) as u32;
    a & 0xFF00_0000 | q(c[0]) << 16 | q(c[1]) << 8 | q(c[2])
}

/// The box (x0, y0, x1, y1: x1 and y1 past the end) round a path, `reach` beyond it, within
/// the picture.
fn bounds(pts: &[(f32, f32)], reach: f32, w: usize, h: usize) -> (i32, i32, i32, i32) {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y) in pts {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    let f = |v: f32| libm::floorf(v) as i32;
    (f(x0 - reach).max(0), f(y0 - reach).max(0), (f(x1 + reach) + 1).min(w as i32), (f(y1 + reach) + 1).min(h as i32))
}

/// How far each cell of the box (x0, y0, bw, bh) is from the path (squared), up to `reach`
/// (beyond it: more than reach squared).
fn distances(pts: &[(f32, f32)], reach: f32, x0: i32, y0: i32, bw: usize, bh: usize) -> Vec<f32> {
    let mut d2 = vec![f32::MAX; bw * bh];
    let segs: Vec<((f32, f32), (f32, f32))> = if pts.len() == 1 { vec![(pts[0], pts[0])] } else { pts.windows(2).map(|s| (s[0], s[1])).collect() };
    for (a, b) in segs {
        let (ex, ey) = (b.0 - a.0, b.1 - a.1);
        let len2 = ex * ex + ey * ey;
        let lo_x = (libm::floorf(a.0.min(b.0) - reach) as i32 - x0).max(0);
        let hi_x = (libm::ceilf(a.0.max(b.0) + reach) as i32 - x0).min(bw as i32 - 1);
        let lo_y = (libm::floorf(a.1.min(b.1) - reach) as i32 - y0).max(0);
        let hi_y = (libm::ceilf(a.1.max(b.1) + reach) as i32 - y0).min(bh as i32 - 1);
        for j in lo_y..=hi_y {
            for i in lo_x..=hi_x {
                // The cell's middle.
                let (px, py) = ((x0 + i) as f32 + 0.5, (y0 + j) as f32 + 0.5);
                let t = if len2 > 0.0 { (((px - a.0) * ex + (py - a.1) * ey) / len2).clamp(0.0, 1.0) } else { 0.0 };
                let (dx, dy) = (px - a.0 - t * ex, py - a.1 - t * ey);
                let k = j as usize * bw + i as usize;
                d2[k] = d2[k].min(dx * dx + dy * dy);
            }
        }
    }
    d2
}

// ---- where a spot's cover comes from ------------------------------------------------------

/// Where to take a cover for the spot along `pts` (radius `r`) from: the place nearby whose
/// surroundings look most like the spot's own (a ring round it), never the spot itself.
/// Every place is weighed at once by correlating with the FFT (on a copy of the
/// neighbourhood at most 256 cells wide), and the best then looked at closely. Returns the
/// offset in pixels, or None if the picture has no room for one.
pub fn find_source(px: &[u32], w: usize, h: usize, pts: &[(f32, f32)], r: f32) -> Option<(i32, i32)> {
    find_source_avoiding(px, w, h, pts, r, &[])
}

/// The same, but not from near the offsets `avoid` (covers already tried and not liked).
pub fn find_source_avoiding(px: &[u32], w: usize, h: usize, pts: &[(f32, f32)], r: f32, avoid: &[(i32, i32)]) -> Option<(i32, i32)> {
    find_source_rated(px, w, h, pts, r, avoid).map(|(off, _)| off)
}

/// The same, and how well its surroundings match the spot's: the difference per cell over
/// how much the spot's surroundings vary (small: a good match; above `POOR`, no one place
/// fits and the spot is better built up from patches).
pub fn find_source_rated(px: &[u32], w: usize, h: usize, pts: &[(f32, f32)], r: f32, avoid: &[(i32, i32)]) -> Option<((i32, i32), f32)> {
    if pts.is_empty() || w < 8 || h < 8 {
        return None;
    }
    let band = (r * 0.75).max(3.0);
    let reach = r + 1.0 + band;
    let (bx0, by0, bx1, by1) = bounds(pts, reach + 1.0, w, h);
    let (bw, bh) = ((bx1 - bx0) as usize, (by1 - by0) as usize);
    // Where it may come from: round the spot, three times its size or a seventh of the
    // picture, whichever is more.
    let s = ((3 * bw.max(bh)) as i32).max((w.max(h) / 7) as i32);
    let (wx0, wy0, wx1, wy1) = ((bx0 - s).max(0), (by0 - s).max(0), (bx1 + s).min(w as i32), (by1 + s).min(h as i32));
    let (ww, wh) = ((wx1 - wx0) as usize, (wy1 - wy0) as usize);
    if ww <= bw || wh <= bh {
        return None;
    }
    let k = ww.max(wh).div_ceil(256).max(1);
    let (cw, ch) = (ww.div_ceil(k), wh.div_ceil(k));
    let (nx, ny) = (cw.next_power_of_two(), ch.next_power_of_two());
    let n = nx * ny;
    // The neighbourhood, k by k cells averaged.
    let mut img = vec![[0.0f32; 4]; cw * ch];
    let mut cnt = vec![0.0f32; cw * ch];
    for y in 0..wh {
        let row = &px[(wy0 as usize + y) * w + wx0 as usize..][..ww];
        let cr = (y / k) * cw;
        for (x, &p) in row.iter().enumerate() {
            let c = &mut img[cr + x / k];
            let v = rgb(p);
            c[0] += v[0];
            c[1] += v[1];
            c[2] += v[2];
            cnt[cr + x / k] += 1.0;
        }
    }
    for (c, &m) in img.iter_mut().zip(&cnt) {
        let m = 1.0 / m.max(1.0);
        c[0] *= m;
        c[1] *= m;
        c[2] *= m;
    }
    // The spot (a little wider than painted) and the ring round it, on the same cells.
    let d2 = distances(pts, reach, bx0, by0, bw, bh);
    let (hole2, reach2) = ((r + 1.0) * (r + 1.0), reach * reach);
    let mut ring = vec![0.0f32; n];
    let mut hole = vec![0.0f32; n];
    let mut near = vec![0.0f32; n];
    let (mut tx0, mut ty0, mut tx1, mut ty1) = (usize::MAX, usize::MAX, 0, 0);
    for j in 0..bh {
        for i in 0..bw {
            let d = d2[j * bw + i];
            if d > reach2 {
                continue;
            }
            let (cx, cy) = ((bx0 - wx0) as usize + i, (by0 - wy0) as usize + j);
            let c = (cy / k) * nx + cx / k;
            near[c] = 1.0;
            if d <= hole2 {
                hole[c] = 1.0;
            } else {
                ring[c] += 1.0 / (k * k) as f32;
            }
            tx0 = tx0.min(cx / k);
            ty0 = ty0.min(cy / k);
            tx1 = tx1.max(cx / k + 1);
            ty1 = ty1.max(cy / k + 1);
        }
    }
    if tx1 <= tx0 {
        return None;
    }
    // Transforms: the ring's own colours weighed by the ring, the ring, everything near the
    // spot; the neighbourhood's colours, their squares added up, the spot.
    let fft = Fft2::new(nx, ny);
    let forward = |re: Vec<f32>| -> (Vec<f32>, Vec<f32>) {
        let (mut re, mut im) = (re, vec![0.0f32; n]);
        fft.run(&mut re, &mut im, false);
        (re, im)
    };
    let grid = |f: &dyn Fn(usize) -> f32| -> Vec<f32> {
        let mut g = vec![0.0f32; n];
        for y in 0..ch {
            for x in 0..cw {
                g[y * nx + x] = f(y * cw + x);
            }
        }
        g
    };
    let mut sum_re = vec![0.0f32; n];
    let mut sum_im = vec![0.0f32; n];
    // conj(A) times B, added in (scaled by `by`).
    let mut add = |a: &(Vec<f32>, Vec<f32>), b: &(Vec<f32>, Vec<f32>), by: f32| {
        for i in 0..n {
            sum_re[i] += by * (a.0[i] * b.0[i] + a.1[i] * b.1[i]);
            sum_im[i] += by * (a.0[i] * b.1[i] - a.1[i] * b.0[i]);
        }
    };
    let (mut ring_t2, mut ring_t) = (0.0f32, [0.0f32; 3]);
    for ch_i in 0..3 {
        let mut a = vec![0.0f32; n];
        for y in ty0..ty1 {
            for x in tx0..tx1 {
                let wgt = ring[y * nx + x];
                if wgt > 0.0 {
                    let v = img[y * cw + x][ch_i];
                    a[y * nx + x] = wgt * v;
                    ring_t2 += wgt * v * v;
                    ring_t[ch_i] += wgt * v;
                }
            }
        }
        let fa = forward(a);
        let fb = forward(grid(&|i| img[i][ch_i]));
        add(&fa, &fb, -2.0);
    }
    let fq = forward(grid(&|i| img[i][0] * img[i][0] + img[i][1] * img[i][1] + img[i][2] * img[i][2]));
    let ring_w: f32 = ring.iter().sum();
    let fr = forward(ring);
    add(&fr, &fq, 1.0);
    drop((fq, fr));
    fft.run(&mut sum_re, &mut sum_im, true);
    let mut over_re = vec![0.0f32; n];
    let mut over_im = vec![0.0f32; n];
    {
        let fnear = forward(near);
        let fhole = forward(hole);
        for i in 0..n {
            over_re[i] = fnear.0[i] * fhole.0[i] + fnear.1[i] * fhole.1[i];
            over_im[i] = fnear.0[i] * fhole.1[i] - fnear.1[i] * fhole.0[i];
        }
    }
    fft.run(&mut over_re, &mut over_im, true);
    let scale = 1.0 / n as f32;
    // How much the ring varies (a match far away costs a little of that).
    let ring_w = ring_w.max(1e-3);
    let var = (ring_t2 - ring_t.iter().map(|t| t * t).sum::<f32>() / ring_w) / ring_w;
    let s_c = s as f32 / k as f32;
    let cost = |sse: f32, dx: f32, dy: f32| sse / ring_w + 0.3 * (var + 30.0) * (dx * dx + dy * dy) / (s_c * s_c);
    // (Not within the spot's width of a cover already tried.)
    let apart = (2.0 * r).max(8.0);
    let tried = |x: f32, y: f32| avoid.iter().any(|&(ax, ay)| (x - ax as f32) * (x - ax as f32) + (y - ay as f32) * (y - ay as f32) < apart * apart);
    let mut best: Option<(f32, i32, i32)> = None;
    for dy in -(ty0 as i32)..=(ch - ty1) as i32 {
        for dx in -(tx0 as i32)..=(cw - tx1) as i32 {
            let at = (dy.rem_euclid(ny as i32) as usize) * nx + dx.rem_euclid(nx as i32) as usize;
            if over_re[at] * scale > 0.25 || tried((dx * k as i32) as f32, (dy * k as i32) as f32) {
                continue;
            }
            let c = cost(sum_re[at] * scale, dx as f32, dy as f32);
            if best.is_none_or(|b| c < b.0) {
                best = Some((c, dx, dy));
            }
        }
    }
    let (_, cdx, cdy) = best?;
    // Then closely, cell by cell, round the best.
    let mut ring_px = Vec::new();
    let mut hole_px = Vec::new();
    for j in 0..bh {
        for i in 0..bw {
            let d = d2[j * bw + i];
            let p = (bx0 + i as i32, by0 + j as i32);
            if d <= hole2 {
                hole_px.push(p);
            } else if d <= reach2 {
                ring_px.push(p);
            }
        }
    }
    let step = (ring_px.len() / 6000).max(1);
    let k = k as i32;
    let mut fine: Option<(f32, i32, i32)> = None;
    for oy in cdy * k - k..=cdy * k + k {
        for ox in cdx * k - k..=cdx * k + k {
            if bx0 + ox < 0 || by0 + oy < 0 || bx1 + ox > w as i32 || by1 + oy > h as i32 || tried(ox as f32, oy as f32) {
                continue;
            }
            // Not over the spot (nor its ring over it).
            if ox.abs() < bw as i32 && oy.abs() < bh as i32 {
                let inside = |x: i32, y: i32| x >= bx0 && y >= by0 && x < bx1 && y < by1 && d2[(y - by0) as usize * bw + (x - bx0) as usize] <= hole2;
                if hole_px.iter().chain(ring_px.iter()).any(|&(x, y)| inside(x + ox, y + oy)) {
                    continue;
                }
            }
            let mut sse = 0.0f32;
            let mut m = 0.0f32;
            for &(x, y) in ring_px.iter().step_by(step) {
                let (a, b) = (rgb(px[y as usize * w + x as usize]), rgb(px[(y + oy) as usize * w + (x + ox) as usize]));
                sse += (a[0] - b[0]) * (a[0] - b[0]) + (a[1] - b[1]) * (a[1] - b[1]) + (a[2] - b[2]) * (a[2] - b[2]);
                m += 1.0;
            }
            let c = sse / m.max(1.0) + 0.3 * (var + 30.0) * ((ox * ox + oy * oy) as f32) / (s * s) as f32;
            if fine.is_none_or(|b| c < b.0) {
                fine = Some((c, ox, oy));
            }
        }
    }
    let rate = |c: f32| c / (var + 30.0);
    fine.map(|(c, x, y)| ((x, y), rate(c))).or(Some(((cdx * k, cdy * k), 1.0))).filter(|&((x, y), _)| !tried(x as f32, y as f32))
}

// ---- covering it -----------------------------------------------------------------------------

/// Cover the spot along `pts` (radius `r`) with the picture `off` pixels away, blended in:
/// inside the spot the cover's own detail (its Laplacian) is kept and its edge made to meet
/// the picture round it exactly, which is Poisson's equation (solved for the difference,
/// which is the smoothest possible: a membrane). Returns the cells covered.
///
/// Where the painting stopped short of the thing (its edge is far more unlike the cover than
/// the rest of the edge is), the spot first grows a few cells over it; else the membrane
/// would spread it in as a smudge.
pub fn heal(px: &mut [u32], w: usize, h: usize, pts: &[(f32, f32)], r: f32, off: (i32, i32)) -> usize {
    if pts.is_empty() || w < 4 || h < 4 {
        return 0;
    }
    let grow = (r / 3.0).clamp(2.0, 12.0) as usize;
    let (bx0, by0, bx1, by1) = bounds(pts, r + 2.0 + grow as f32, w, h);
    let (bw, bh) = ((bx1 - bx0) as usize, (by1 - by0) as usize);
    if bw >= w || bh >= h || bw < 2 || bh < 2 {
        return 0;
    }
    // The cover stays within the picture.
    let dx = off.0.clamp(-bx0, w as i32 - bx1);
    let dy = off.1.clamp(-by0, h as i32 - by1);
    let d2 = distances(pts, r, bx0, by0, bw, bh);
    let mut free: Vec<bool> = d2.iter().map(|&d| d <= r * r).collect();
    // The cover (copied first: it may overlap the spot).
    let mut cover = vec![[0.0f32; 4]; bw * bh];
    for j in 0..bh {
        for i in 0..bw {
            cover[j * bw + i] = rgb(px[(by0 + dy) as usize * w + (bx0 + dx) as usize + j * w + i]);
        }
    }
    let unlike = |k: usize, px: &[u32]| -> u32 {
        let (t, s) = (rgb(px[(by0 as usize + k / bw) * w + bx0 as usize + k % bw]), cover[k]);
        (t[0] - s[0]).abs().max((t[1] - s[1]).abs()).max((t[2] - s[2]).abs()) as u32
    };
    // (The box's own edge stays held, unless it's the picture's.)
    let inside = |i: usize, j: usize| (i > 0 || bx0 == 0) && (j > 0 || by0 == 0) && (i + 1 < bw || bx1 == w as i32) && (j + 1 < bh || by1 == h as i32);
    for _ in 0..grow {
        let mut edge = Vec::new();
        for j in 0..bh {
            for i in 0..bw {
                let k = j * bw + i;
                if !free[k] && inside(i, j) && ((i > 0 && free[k - 1]) || (i + 1 < bw && free[k + 1]) || (j > 0 && free[k - bw]) || (j + 1 < bh && free[k + bw])) {
                    edge.push((unlike(k, px), k));
                }
            }
        }
        if edge.is_empty() {
            break;
        }
        let mut sizes: Vec<u32> = edge.iter().map(|e| e.0).collect();
        sizes.sort_unstable();
        let limit = (3 * sizes[sizes.len() / 2]).max(24);
        let mut grew = false;
        for &(d, k) in &edge {
            if d > limit {
                free[k] = true;
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    let mut fill = Fill::new(bw, bh, &free);
    let n = fill.count();
    if n == 0 || n == bw * bh {
        return 0;
    }
    // What the picture is less what the cover is, round the spot: spread smoothly over it.
    let mut x = vec![[0.0f32; 4]; bw * bh];
    for j in 0..bh {
        for i in 0..bw {
            let k = j * bw + i;
            if !free[k] {
                let (t, s) = (rgb(px[(by0 as usize + j) * w + bx0 as usize + i]), cover[k]);
                x[k] = [t[0] - s[0], t[1] - s[1], t[2] - s[2], 0.0];
            }
        }
    }
    fill.solve(&mut x, None, 0.05, 40);
    for j in 0..bh {
        for i in 0..bw {
            let k = j * bw + i;
            if free[k] {
                let at = (by0 as usize + j) * w + bx0 as usize + i;
                let (c, d) = (cover[k], x[k]);
                px[at] = pack(px[at], [c[0] + d[0], c[1] + d[1], c[2] + d[2], 0.0]);
            }
        }
    }
    n
}

/// Fill the spot along `pts` (radius `r`) from patches of the picture round it that fit
/// (`patch::complete`, looking within three times the spot's size). Returns the cells
/// filled.
pub fn fill(px: &mut [u32], w: usize, h: usize, pts: &[(f32, f32)], r: f32, seed: u32) -> usize {
    if pts.is_empty() || w < 16 || h < 16 {
        return 0;
    }
    // (Wider than painted: a thing's soft edge, and the bits of it the brush just missed,
    // would be spread over the hole.)
    let r = r + 2.0 + 0.1 * r;
    let (hx0, hy0, hx1, hy1) = bounds(pts, r, w, h);
    let margin = (3 * (hx1 - hx0).max(hy1 - hy0) / 2).max(48);
    let (x0, y0, x1, y1) = ((hx0 - margin).max(0), (hy0 - margin).max(0), (hx1 + margin).min(w as i32), (hy1 + margin).min(h as i32));
    let (cw, ch) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let d2 = distances(pts, r, x0, y0, cw, ch);
    let hole: Vec<bool> = d2.iter().map(|&d| d <= r * r).collect();
    let n = hole.iter().filter(|&&h| h).count();
    if n == 0 || n == cw * ch {
        return 0;
    }
    let mut cells: Vec<Cell> = (0..cw * ch).map(|k| rgb(px[(y0 as usize + k / cw) * w + x0 as usize + k % cw])).collect();
    crate::math::patch::complete(&mut cells, cw, ch, &hole, seed);
    for k in 0..cw * ch {
        if hole[k] {
            let at = (y0 as usize + k / cw) * w + x0 as usize + k % cw;
            px[at] = pack(px[at], cells[k]);
        }
    }
    n
}

/// Every spot, in order, on a `w` by `h` picture.
pub fn heal_all(px: &mut [u32], w: usize, h: usize, spots: &[Spot]) {
    for s in spots {
        let (pts, r, off) = s.at(w, h);
        if s.fill {
            fill(px, w, h, &pts, r, s.seed);
        } else {
            heal(px, w, h, &pts, r, off);
        }
    }
}

// ---- noise ----------------------------------------------------------------------------------------

/// The noise taken out of a photo, `strength` 0 to 100: in brightness and two colour
/// differences (Yu and Sapiro's, so each is noise of its own), each with `dct::denoise_plane`,
/// cosines dropped below up to 3 times the noise's spread in brightness and 4 in colour
/// (blotchy colour noise is the uglier). The spread is found from the photo itself, so the
/// same strength does the same at any size. In bands of rows, so a big photo needs little
/// memory. Returns the spreads found (brightness, colours).
pub fn denoise(px: &mut [u32], w: usize, h: usize, strength: i32) -> [f32; 3] {
    use crate::math::dct::{denoise_plane, noise_spread};
    if strength <= 0 || w < 16 || h < 16 {
        return [0.0; 3];
    }
    let s = strength.min(100) as f32 / 100.0;
    let split = |p: u32| -> [f32; 3] {
        let (r, g, b) = (((p >> 16) & 0xFF) as f32, ((p >> 8) & 0xFF) as f32, (p & 0xFF) as f32);
        [(r + g + b) / 3.0, (r - b) / 2.0, (r - 2.0 * g + b) / 4.0]
    };
    // The noise's spread in each, from a band across the middle (enough to be sure of).
    let (sy0, sy1) = (h / 2 - (h / 2).min(256), (h / 2 + 256).min(h));
    // (Also on the plane halved: a JPEG keeps colour at half size, so its colour noise comes
    // in blotches two cells wide that the finest detail doesn't see. The larger of the two.)
    let mut sigma = [0.0f32; 3];
    for c in 0..3 {
        let plane: Vec<f32> = px[sy0 * w..sy1 * w].iter().map(|&p| split(p)[c]).collect();
        let (bw, bh) = (w, sy1 - sy0);
        let (hw, hh) = (bw / 2, bh / 2);
        let half: Vec<f32> = (0..hw * hh).map(|k| { let (x, y) = (2 * (k % hw), 2 * (k / hw)); 0.25 * (plane[y * bw + x] + plane[y * bw + x + 1] + plane[(y + 1) * bw + x] + plane[(y + 1) * bw + x + 1]) }).collect();
        sigma[c] = noise_spread(&plane, bw, bh).max(noise_spread(&half, hw, hh));
    }
    let thresh = [3.0 * s * sigma[0], 4.0 * s * sigma[1], 4.0 * s * sigma[2]];
    // (A plane whose noise is under a level and a half is left alone: a JPEG has already
    // smoothed its colour, and the work would change nothing.)
    let worth: [bool; 3] = core::array::from_fn(|c| thresh[c] >= 1.5);
    if !worth.iter().any(|&w| w) {
        return sigma;
    }
    const BAND: usize = 256;
    let mut y0 = 0;
    while y0 < h {
        let y1 = (y0 + BAND).min(h);
        let (a, b) = (y0.saturating_sub(8), (y1 + 8).min(h));
        let bh = b - a;
        let mut planes: Vec<Vec<f32>> = (0..3).map(|c| px[a * w..b * w].iter().map(|&p| split(p)[c]).collect()).collect();
        for c in 0..3 {
            if worth[c] {
                planes[c] = denoise_plane(&planes[c], w, bh, thresh[c]);
            }
        }
        for y in y0..y1 {
            let r = (y - a) * w;
            for x in 0..w {
                let (yy, u, v) = (planes[0][r + x], planes[1][r + x], planes[2][r + x]);
                let at = y * w + x;
                px[at] = pack(px[at], [yy + u + 2.0 * v / 3.0, yy - 4.0 * v / 3.0, yy - u + 2.0 * v / 3.0, 0.0]);
            }
        }
        y0 = y1;
    }
    sigma
}

// ---- dust and hairs ---------------------------------------------------------------------------

/// The least (or most) of each run of `2s + 1` along a line of `n` values `stride` apart, in
/// three steps a value whatever `s` is (van Herk; Gil and Werman): the least so far within
/// each block of 2s + 1 from the left, and from the right, and of the two the lesser.
fn extreme_line(src: &[u8], out: &mut [u8], n: usize, stride: usize, s: usize, most: bool, f: &mut Vec<u8>, g: &mut Vec<u8>) {
    let m = 2 * s + 1;
    let pick = |a: u8, b: u8| if most { a.max(b) } else { a.min(b) };
    let neutral = if most { 0u8 } else { 255 };
    // The line with `s` neutral values each side, in blocks of m.
    let len = (n + 2 * s).div_ceil(m) * m;
    f.clear();
    f.resize(len, neutral);
    g.clear();
    g.resize(len, neutral);
    let at = |i: usize| if i >= s && i - s < n { src[(i - s) * stride] } else { neutral };
    for b in (0..len).step_by(m) {
        let mut acc = neutral;
        for i in b..b + m {
            acc = pick(acc, at(i));
            f[i] = acc;
        }
        let mut acc = neutral;
        for i in (b..b + m).rev() {
            acc = pick(acc, at(i));
            g[i] = acc;
        }
    }
    for x in 0..n {
        // The run x - s ..= x + s is x ..= x + 2s in the padded line.
        out[x * stride] = pick(g[x], f[x + 2 * s]);
    }
}

/// A square `2s + 1` wide's least (or most) at every cell: rows, then columns, on every core.
fn extreme(src: &[u8], w: usize, h: usize, s: usize, most: bool) -> Vec<u8> {
    let mut mid = vec![0u8; w * h];
    let mut out = vec![0u8; w * h];
    {
        let p = crate::math::par::Shared(mid.as_mut_ptr());
        const ROWS: usize = 16;
        crate::math::par::run(h.div_ceil(ROWS), &|part| {
            let p = &p;
            let (mut f, mut g) = (Vec::new(), Vec::new());
            for y in part * ROWS..((part + 1) * ROWS).min(h) {
                // SAFETY: each part has its own rows.
                let row = unsafe { core::slice::from_raw_parts_mut(p.0.add(y * w), w) };
                extreme_line(&src[y * w..(y + 1) * w], row, w, 1, s, most, &mut f, &mut g);
            }
        });
    }
    {
        let p = crate::math::par::Shared(out.as_mut_ptr());
        let mid = &mid;
        const COLS: usize = 16;
        crate::math::par::run(w.div_ceil(COLS), &|part| {
            let p = &p;
            let (mut f, mut g) = (Vec::new(), Vec::new());
            let (mut col, mut res) = (vec![0u8; h], vec![0u8; h]);
            for x in part * COLS..((part + 1) * COLS).min(w) {
                for y in 0..h {
                    col[y] = mid[y * w + x];
                }
                extreme_line(&col, &mut res, h, 1, s, most, &mut f, &mut g);
                for y in 0..h {
                    // SAFETY: each part has its own columns.
                    unsafe { *p.0.add(y * w + x) = res[y] };
                }
            }
        });
    }
    out
}

/// How big dust may be, and what's taken for it, in a `w` by `h` picture: the half-width of
/// the square that wipes it out (a speck or hair narrower than that square).
pub fn dust_size(w: usize, h: usize) -> usize {
    (w.max(h) as f32 / 450.0 + 0.5).clamp(1.0, 12.0) as usize
}

/// Dust and hairs on a scanned print or slide (small light or dark specks and thin lines that
/// stand out from what's round them, far more than the photo's grain does, and far more than
/// anything else near them does), found and filled smoothly from their edges (a membrane,
/// `Fill`). Big things (a lamp post, a branch) are left alone, being bigger than dust; so
/// are small bright and dark bits that come in crowds, being leaves or gravel or the like.
/// Returns how many were filled.
pub fn dust(px: &mut [u32], w: usize, h: usize) -> usize {
    dust_counted(px, w, h).filled
}

/// What `dust` did: how many it filled, and how many it left alone and why.
#[derive(Clone, Copy, Debug, Default)]
pub struct DustCount {
    pub filled: usize,
    /// Bigger than dust (or a line longer than a hair).
    pub too_big: usize,
    /// One of a crowd (texture).
    pub crowded: usize,
    /// Part of something (what's round it isn't all alike), or too faint.
    pub joined: usize,
}

/// `dust`, saying what it did.
pub fn dust_counted(px: &mut [u32], w: usize, h: usize) -> DustCount {
    let mut count = DustCount::default();
    if w < 16 || h < 16 {
        return count;
    }
    let s = dust_size(w, h);
    let m = 2 * s + 1;
    // A bit for each cell that's dust, found in bands (so a big scan needs little memory);
    // and for each that might be, if it joins one that is (a hair's faint stretches).
    let mut mask = vec![0u64; (w * h).div_ceil(64)];
    let mut faint = vec![0u64; (w * h).div_ceil(64)];
    let band = 384usize.max(4 * m);
    // How far round a speck is looked at: what stands out there, and other specks.
    let near = 4 * m;
    // The grain: from the brightness's Laplacian, looked at in places.
    let lum = |p: u32| ((54 * ((p >> 16) & 0xFF) + 183 * ((p >> 8) & 0xFF) + 19 * (p & 0xFF)) >> 8) as i32;
    let mut lap: Vec<u16> = Vec::new();
    let step = ((w * h) / 200_000).max(1);
    let mut i = w + 1;
    while i < w * h - w - 1 {
        if i % w != 0 && i % w != w - 1 {
            let c = lum(px[i]);
            lap.push((lum(px[i - 1]) + lum(px[i + 1]) + lum(px[i - w]) + lum(px[i + w]) - 4 * c).unsigned_abs() as u16);
        }
        i += step;
    }
    lap.sort_unstable();
    let mad = lap.get(lap.len() / 2).copied().unwrap_or(0) as f32;
    // (For noise of spread σ the Laplacian's spread is √20 σ; its middle size 0.674 of that.)
    let sigma = mad / (0.674 * 4.47);
    let thresh = (6.0 * sigma).max(30.0) as i32;
    let mut y0 = 0;
    while y0 < h {
        let y1 = (y0 + band).min(h);
        let (a, b) = (y0.saturating_sub(m + near), (y1 + m + near).min(h));
        let bh = b - a;
        let lum_b: Vec<u8> = px[a * w..b * w].iter().map(|&p| lum(p) as u8).collect();
        let open = extreme(&extreme(&lum_b, w, bh, s, false), w, bh, s, true);
        let close = extreme(&extreme(&lum_b, w, bh, s, true), w, bh, s, false);
        // How much each cell stands out (lighter than the opened picture, or darker than the
        // closed one), and that added up from the corner (for the average round any cell).
        let stand: Vec<u8> = (0..w * bh).map(|k| { let v = lum_b[k] as i32; (v - open[k] as i32).max(close[k] as i32 - v).clamp(0, 255) as u8 }).collect();
        let mut sums = vec![0u32; (w + 1) * (bh + 1)];
        for j in 0..bh {
            let mut row = 0u32;
            for i in 0..w {
                row += stand[j * w + i] as u32;
                sums[(j + 1) * (w + 1) + i + 1] = sums[j * (w + 1) + i + 1] + row;
            }
        }
        for y in y0..y1 {
            let r = (y - a) * w;
            let (j0, j1) = ((y - a).saturating_sub(near), (y - a + near + 1).min(bh));
            for x in 0..w {
                let st = stand[r + x] as i32;
                if 2 * st <= thresh {
                    continue;
                }
                let (i0, i1) = (x.saturating_sub(near), (x + near + 1).min(w));
                let sum = sums[j1 * (w + 1) + i1] + sums[j0 * (w + 1) + i0] - sums[j0 * (w + 1) + i1] - sums[j1 * (w + 1) + i0];
                let mean = sum as i32 / ((j1 - j0) * (i1 - i0)) as i32;
                let k = y * w + x;
                if st > thresh && st > 5 * mean + 12 {
                    mask[k / 64] |= 1 << (k % 64);
                }
                if st > 3 * mean + 8 {
                    faint[k / 64] |= 1 << (k % 64);
                }
            }
        }
        y0 = y1;
    }
    let on = |mask: &[u64], k: usize| mask[k / 64] >> (k % 64) & 1 != 0;
    // Each speck or hair (cells up to two apart taken together: a faint hair is found in
    // pieces), if it's small enough to be dust.
    let most = m * m;
    let mut seen = vec![0u64; mask.len()];
    let mut stack = Vec::new();
    let mut cells = Vec::new();
    // Each small enough: its cells, its box, its middle. (And where everything found is, big
    // or small, for the crowds.)
    let mut specks: Vec<(Vec<u32>, (usize, usize, usize, usize))> = Vec::new();
    let mut found: Vec<(usize, usize)> = Vec::new();
    for word in 0..mask.len() {
        let mut bits = mask[word] & !seen[word];
        while bits != 0 {
            let start = word * 64 + bits.trailing_zeros() as usize;
            bits &= bits - 1;
            if on(&seen, start) {
                continue;
            }
            cells.clear();
            stack.push(start);
            seen[start / 64] |= 1 << (start % 64);
            let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
            while let Some(k) = stack.pop() {
                cells.push(k);
                let (x, y) = (k % w, k / w);
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
                for (ddx, ddy) in (-2i32..=2).flat_map(|a| (-2i32..=2).map(move |b| (a, b))) {
                    let (nx, ny) = (x as i32 + ddx, y as i32 + ddy);
                    if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 || (ddx == 0 && ddy == 0) {
                        continue;
                    }
                    let nk = ny as usize * w + nx as usize;
                    if (on(&mask, nk) || on(&faint, nk)) && !on(&seen, nk) {
                        seen[nk / 64] |= 1 << (nk % 64);
                        stack.push(nk);
                    }
                }
            }
            // (A speck no bigger than a square; a hair thin, and no longer than thirty.)
            let long = (x1 - x0).max(y1 - y0) + 1;
            found.push(((x0 + x1) / 2, (y0 + y1) / 2));
            if cells.len() <= most || (cells.len() <= 3 * long && long <= 30 * m) {
                specks.push((cells.iter().map(|&k| k as u32).collect(), (x0, y0, x1, y1)));
            } else {
                count.too_big += 1;
            }
        }
    }
    // Specks in a crowd are something's texture (leaves, gravel, stars on a dress), not dust:
    // dust lies here and there. (Counted by the middles, in squares `near` wide.)
    let cols = w.div_ceil(near);
    let mut squares = vec![0u16; cols * h.div_ceil(near)];
    let middle = |b: &(usize, usize, usize, usize)| ((b.0 + b.2) / 2, (b.1 + b.3) / 2);
    for &(x, y) in &found {
        let q = &mut squares[(y / near) * cols + x / near];
        *q = q.saturating_add(1);
    }
    let crowd = |x: usize, y: usize| -> u32 {
        let (cx, cy) = (x / near, y / near);
        let mut n = 0;
        for qy in cy.saturating_sub(1)..=(cy + 1).min(h.div_ceil(near) - 1) {
            for qx in cx.saturating_sub(1)..=(cx + 1).min(cols - 1) {
                n += squares[qy * cols + qx] as u32;
            }
        }
        n
    };
    for (cells, b) in &specks {
        let (x0, y0, x1, y1) = *b;
        let (mx, my) = middle(b);
        // (Itself and up to three others in the nine squares round it.)
        if crowd(mx, my) > 4 {
            count.crowded += 1;
            continue;
        }
        {
            // Filled a cell wider (dust has soft edges), from the picture round it.
            let (fx0, fy0) = (x0.saturating_sub(3), y0.saturating_sub(3));
            let (fx1, fy1) = ((x1 + 4).min(w), (y1 + 4).min(h));
            let (fw, fh) = (fx1 - fx0, fy1 - fy0);
            let mut free = vec![false; fw * fh];
            for &k in cells {
                let (x, y) = (k as usize % w - fx0, k as usize / w - fy0);
                for (ddx, ddy) in [(0i32, 0i32), (-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1), (-2, 0), (2, 0), (0, -2), (0, 2)] {
                    let (nx, ny) = (x as i32 + ddx, y as i32 + ddy);
                    if nx >= 0 && ny >= 0 && (nx as usize) < fw && (ny as usize) < fh {
                        free[ny as usize * fw + nx as usize] = true;
                    }
                }
            }
            if free.iter().all(|&f| f) {
                continue;
            }
            // Dust lies loose on the print: what's just round it is all alike. Part of
            // something (a bird's wing, a mast, the edge of a leaf) has some of that
            // something round it, as dark or light as itself: left alone.
            // (Looked at out to half its size, and at least six cells.)
            let speck = cells.iter().map(|&k| lum(px[k as usize])).sum::<i32>() / cells.len().max(1) as i32;
            let reach = 6.max((x1 - x0).max(y1 - y0) / 2);
            let mut ring: Vec<i32> = Vec::new();
            for y in y0.saturating_sub(reach)..(y1 + reach + 1).min(h) {
                for x in x0.saturating_sub(reach)..(x1 + reach + 1).min(w) {
                    let inside = x >= fx0 && y >= fy0 && x < fx1 && y < fy1 && free[(y - fy0) * fw + x - fx0];
                    if !inside {
                        ring.push(lum(px[y * w + x]));
                    }
                }
            }
            ring.sort_unstable();
            let mid = ring[ring.len() / 2];
            let contrast = (speck - mid).abs();
            // (Some of it: more than a few cells, or a third of the speck's own.)
            let unlike = ring.iter().filter(|&&v| 2 * (v - mid).abs() > contrast).count();
            if contrast <= thresh / 2 || unlike > 3.max(cells.len() / 3) {
                count.joined += 1;
                continue;
            }
            let mut x = vec![[0.0f32; 4]; fw * fh];
            for j in 0..fh {
                for i in 0..fw {
                    if !free[j * fw + i] {
                        x[j * fw + i] = rgb(px[(fy0 + j) * w + fx0 + i]);
                    }
                }
            }
            Fill::new(fw, fh, &free).solve(&mut x, None, 0.05, 30);
            for j in 0..fh {
                for i in 0..fw {
                    if free[j * fw + i] {
                        let at = (fy0 + j) * w + fx0 + i;
                        px[at] = pack(px[at], x[j * fw + i]);
                    }
                }
            }
            count.filled += 1;
        }
    }
    count
}

// ---- faded colours ----------------------------------------------------------------------------

/// For a faded print (its dyes faded unevenly, so it's gone pale and red or yellow): each
/// colour stretched from its own darkest to its own brightest, then its middle brought a
/// fifth of the way to the others'. (Further makes a warm photo cold: on five photos faded
/// two ways, as dyes fade and evenly, a fifth did about as well as none or a quarter, and
/// three quarters was worst every time.) From red, green and blue counts.
pub fn faded_tables(hist: &[[u32; 256]]) -> [[u8; 256]; 3] {
    let mut out = [[0u8; 256]; 3];
    let mut ends = [(0usize, 255usize, 0.5f32); 3];
    for c in 0..3 {
        let total: u32 = hist[c].iter().sum::<u32>().max(1);
        let at = |part: f32| -> usize {
            let target = (total as f32 * part) as u32;
            let mut acc = 0;
            for (v, &n) in hist[c].iter().enumerate() {
                acc += n;
                if acc > target {
                    return v;
                }
            }
            255
        };
        let (lo, hi, mid) = (at(0.004), at(0.996), at(0.5));
        let (lo, hi) = if hi > lo + 16 { (lo, hi) } else { (0, 255) };
        ends[c] = (lo, hi, ((mid as f32 - lo as f32) / (hi - lo) as f32).clamp(0.05, 0.95));
    }
    let middle = (ends[0].2 + ends[1].2 + ends[2].2) / 3.0;
    for c in 0..3 {
        let (lo, hi, mid) = ends[c];
        let want = mid + 0.2 * (middle - mid);
        let gamma = (libm::logf(want) / libm::logf(mid)).clamp(0.5, 2.0);
        for v in 0..256 {
            let t = ((v as f32 - lo as f32) / (hi - lo) as f32).clamp(0.0, 1.0);
            out[c][v] = (libm::powf(t, gamma) * 255.0 + 0.5) as u8;
        }
    }
    out
}

// ---- checked in Theos itself ---------------------------------------------------------------

/// Boot option "selftest=retouch": a spot on a repeating pattern covered (its cover found
/// where the pattern lines up, the pattern back once blended in), a cover from brighter
/// light blended without an edge, and specks of dust filled, with this processor's own
/// vector instructions.
pub fn self_test() -> Result<alloc::string::String, alloc::string::String> {
    use alloc::format;
    let (w, h, period) = (240usize, 160usize, 16usize);
    let pattern = |lit: bool| -> Vec<u32> {
        (0..w * h)
            .map(|k| {
                let (x, y) = (k % w, k / w);
                let t = if (x / (period / 2) + y / (period / 2)) % 2 == 0 { 40.0 } else { -40.0 } + ((x % period) as f32 - 8.0) * 2.0;
                let l = if lit { 0.8 + 0.4 * x as f32 / w as f32 } else { 1.0 };
                let c = |b: f32| ((b + t) * l).clamp(0.0, 255.0) as u32;
                0xFF00_0000 | c(120.0) << 16 | c(130.0) << 8 | c(100.0)
            })
            .collect()
    };
    let level = |a: u32, b: u32| (0..3).map(|s| (((a >> (s * 8)) & 0xFF) as i32 - ((b >> (s * 8)) & 0xFF) as i32).abs()).max().unwrap_or(0);
    let clean = pattern(false);
    let mut px = clean.clone();
    let (cx, cy, r) = (118.0f32, 77.0f32, 11.0f32);
    for k in 0..w * h {
        let (x, y) = ((k % w) as f32 + 0.5, (k / w) as f32 + 0.5);
        if (x - cx) * (x - cx) + (y - cy) * (y - cy) < (r - 3.0) * (r - 3.0) {
            px[k] = 0xFF10_1010;
        }
    }
    let off = find_source(&px, w, h, &[(cx, cy)], r).ok_or("no cover found")?;
    if off.0.rem_euclid(period as i32) != 0 || off.1.rem_euclid(period as i32) != 0 {
        return Err(format!("the cover from {:?} doesn't line up with the pattern", off));
    }
    heal(&mut px, w, h, &[(cx, cy)], r, off);
    let worst = (0..w * h).map(|k| level(px[k], clean[k])).max().unwrap_or(0);
    if worst > 2 {
        return Err(format!("covered, the pattern is {} levels off", worst));
    }
    // Brighter light: blended, its edge meets.
    let clean = pattern(true);
    let mut px = clean.clone();
    heal(&mut px, w, h, &[(cx, cy)], r, (4 * period as i32, 0));
    let (mut edge, mut n) = (0.0f32, 0.0f32);
    for k in 0..w * h {
        let (x, y) = ((k % w) as f32 + 0.5, (k / w) as f32 + 0.5);
        let d = libm::sqrtf((x - cx) * (x - cx) + (y - cy) * (y - cy));
        if (d - r).abs() < 2.0 {
            edge += level(px[k], clean[k]) as f32;
            n += 1.0;
        }
    }
    let edge = edge / n.max(1.0);
    if edge > 1.5 {
        return Err(format!("a cover from brighter light is {:.2} levels off at its edge", edge));
    }
    // Dust: twenty specks on a smooth photo.
    let (w, h) = (400usize, 300usize);
    let smooth: Vec<u32> = (0..w * h).map(|k| { let (x, y) = ((k % w) as u32, (k / w) as u32); 0xFF00_0000 | (60 + x / 3) << 16 | (90 + y / 3) << 8 | (160 - x / 4) }).collect();
    let mut px = smooth.clone();
    let mut specks = Vec::new();
    for s in 0..20usize {
        let (x, y) = (20 + (s * 97) % (w - 40), 20 + (s * 61) % (h - 40));
        specks.push(y * w + x);
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            px[(y + dy) * w + x + dx] = if s % 2 == 0 { 0xFFF8_F8F8 } else { 0xFF08_0808 };
        }
    }
    let found = dust(&mut px, w, h);
    let speck_err = specks.iter().map(|&k| level(px[k], smooth[k])).max().unwrap_or(0);
    if found < 20 || speck_err > 6 {
        return Err(format!("dust: {} specks filled, {} levels off", found, speck_err));
    }
    // A big spot on the pattern, built up from patches: the pattern back.
    let (w, h) = (240usize, 160usize);
    let clean = pattern(false);
    let mut px = clean.clone();
    let path = [(100.0f32, 70.0f32), (140.0, 90.0)];
    for k in 0..w * h {
        let (x, y) = ((k % w) as f32 + 0.5, (k / w) as f32 + 0.5);
        if (x - 120.0).abs() < 20.0 && (y - 80.0).abs() < 10.0 {
            px[k] = 0xFF20_4060;
        }
    }
    let n = fill(&mut px, w, h, &path, 16.0, 1);
    let patched = (0..w * h).map(|k| level(px[k], clean[k])).max().unwrap_or(0);
    if n == 0 || patched > 3 {
        return Err(format!("a big spot built up from patches is {} levels off ({} cells)", patched, n));
    }
    // Noise of spread 10 on a smooth picture: most of it taken out.
    let (w, h) = (256usize, 192usize);
    let mut rng = crate::math::seq::Pcg(9);
    let smooth: Vec<u32> = (0..w * h).map(|k| { let (x, y) = ((k % w) as u32, (k / w) as u32); 0xFF00_0000 | (70 + x / 3) << 16 | (90 + y / 3) << 8 | (150 - x / 4) }).collect();
    let mut px: Vec<u32> = smooth
        .iter()
        .map(|&p| {
            let g = |v: u32, rng: &mut crate::math::seq::Pcg| { let (u1, u2) = (rng.next().max(1e-7), rng.next()); let n = libm::sqrtf(-2.0 * libm::logf(u1)) * libm::cosf(core::f32::consts::TAU * u2); ((v as f32) + 10.0 * n).clamp(0.0, 255.0) as u32 };
            0xFF00_0000 | g((p >> 16) & 0xFF, &mut rng) << 16 | g((p >> 8) & 0xFF, &mut rng) << 8 | g(p & 0xFF, &mut rng)
        })
        .collect();
    let off_by = |px: &[u32]| (0..w * h).map(|k| level(px[k], smooth[k]) as f32).sum::<f32>() / (w * h) as f32;
    let before = off_by(&px);
    let sigma = denoise(&mut px, w, h, 100);
    let after = off_by(&px);
    if after > before * 0.4 {
        return Err(format!("noise: {:.1} levels off, {:.1} after taking it out", before, after));
    }
    Ok(format!("a spot's cover lined up with the pattern ({},{}) and blended within {} levels; brighter light {:.2} levels off at the edge; {} specks of dust filled within {} levels; a big spot built up from patches within {} levels; noise (spread found {:.1}) {:.1} levels off, {:.1} after", off.0, off.1, worst, edge, found, speck_err, patched, sigma[0], before, after))
}
