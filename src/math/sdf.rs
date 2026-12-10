//! Shapes as distances: for each point, how far it is from the shape's edge (negative
//! inside). From that one number come
//!
//! - the edge, exact at any position, size or scale: a pixel's share inside is `½ − d` (for an
//!   edge along the pixel's sides exactly the area covered), so a shape laid out in fractions
//!   of a pixel, or drawn at 1.5 times, is as sharp as one on whole pixels;
//! - its outline, any width, from |d| − width/2;
//! - a soft shadow (the shape blurred by a Gaussian), worked out rather than blurred: for a
//!   rounded box, exact across each row (the Gaussian's integral, erf) and summed down a few
//!   rows' worth (Evan Wallace's method).
//!
//! Nothing is drawn into pictures first, and there are no steps to remember: the same shape
//! is drawn at whatever size the screen needs, four pixels at a time in the vector registers
//! (`f4`), and only its edges are worked out: inside, `solid` gives the whole pixels to fill.
//! Distances by Inigo Quilez's formulas. Coordinates are pixels, y down (the screen's).

use super::f4::{self, F4};
use super::geom::{Box2, V2};

/// A shape, in the pixels it's drawn in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// A box with rounded corners: its centre, half its width and height, and the corners'
    /// radii (top-left, top-right, bottom-right, bottom-left).
    RoundBox { c: V2, half: V2, r: [f32; 4] },
    Circle { c: V2, r: f32 },
    /// A line from `a` to `b` with round ends, `r` half as wide as it is.
    Capsule { a: V2, b: V2, r: f32 },
}

/// What of a shape is drawn: inside it, or only its outline (this wide, on the edge).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    Inside,
    Outline(f32),
}

impl Shape {
    /// A box from (x, y), `w` by `h`, every corner rounded by `r` (no more than half a side).
    pub fn round_box(x: f32, y: f32, w: f32, h: f32, r: f32) -> Shape {
        let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
        Shape::RoundBox { c: [x + w * 0.5, y + h * 0.5], half: [w * 0.5, h * 0.5], r: [r; 4] }
    }

    /// The box round it (`grow` more on every side: an outline's half width, a blur).
    pub fn bounds(&self, grow: f32) -> Box2 {
        let b = match *self {
            Shape::RoundBox { c, half, .. } => Box2 { x0: c[0] - half[0], y0: c[1] - half[1], x1: c[0] + half[0], y1: c[1] + half[1] },
            Shape::Circle { c, r } => Box2 { x0: c[0] - r, y0: c[1] - r, x1: c[0] + r, y1: c[1] + r },
            Shape::Capsule { a, b, r } => Box2 { x0: a[0].min(b[0]) - r, y0: a[1].min(b[1]) - r, x1: a[0].max(b[0]) + r, y1: a[1].max(b[1]) + r },
        };
        b.grow(grow)
    }

    /// How far `p` is from the edge (negative inside).
    pub fn distance(&self, p: V2) -> f32 {
        match *self {
            Shape::RoundBox { c, half, r } => {
                let (px, py) = (p[0] - c[0], p[1] - c[1]);
                // (The corner's radius by the quarter the point is in.)
                let r = if py < 0.0 {
                    if px < 0.0 { r[0] } else { r[1] }
                } else if px < 0.0 {
                    r[3]
                } else {
                    r[2]
                };
                let (qx, qy) = (px.abs() - half[0] + r, py.abs() - half[1] + r);
                let (ox, oy) = (qx.max(0.0), qy.max(0.0));
                libm::sqrtf(ox * ox + oy * oy) + qx.max(qy).min(0.0) - r
            }
            Shape::Circle { c, r } => {
                let (dx, dy) = (p[0] - c[0], p[1] - c[1]);
                libm::sqrtf(dx * dx + dy * dy) - r
            }
            Shape::Capsule { a, b, r } => {
                let (pax, pay, bax, bay) = (p[0] - a[0], p[1] - a[1], b[0] - a[0], b[1] - a[1]);
                let l2 = bax * bax + bay * bay;
                let h = if l2 > 0.0 { ((pax * bax + pay * bay) / l2).clamp(0.0, 1.0) } else { 0.0 };
                let (dx, dy) = (pax - bax * h, pay - bay * h);
                libm::sqrtf(dx * dx + dy * dy) - r
            }
        }
    }

    /// The same for four points at once.
    pub fn distance4(&self, x: F4, y: F4) -> F4 {
        let zero = f4::splat(0.0);
        match *self {
            Shape::RoundBox { c, half, r } => {
                let (px, py) = (f4::sub(x, f4::splat(c[0])), f4::sub(y, f4::splat(c[1])));
                let r = if r[0] == r[1] && r[1] == r[2] && r[2] == r[3] {
                    f4::splat(r[0])
                } else {
                    let left = f4::le(px, zero);
                    let top = f4::select(left, f4::splat(r[0]), f4::splat(r[1]));
                    let bottom = f4::select(left, f4::splat(r[3]), f4::splat(r[2]));
                    f4::select(f4::le(py, zero), top, bottom)
                };
                let qx = f4::add(f4::sub(f4::abs(px), f4::splat(half[0])), r);
                let qy = f4::add(f4::sub(f4::abs(py), f4::splat(half[1])), r);
                let (ox, oy) = (f4::max(qx, zero), f4::max(qy, zero));
                let out = f4::sqrt(f4::madd(f4::mul(ox, ox), oy, oy));
                f4::sub(f4::add(out, f4::min(f4::max(qx, qy), zero)), r)
            }
            Shape::Circle { c, r } => {
                let (dx, dy) = (f4::sub(x, f4::splat(c[0])), f4::sub(y, f4::splat(c[1])));
                f4::sub(f4::sqrt(f4::madd(f4::mul(dx, dx), dy, dy)), f4::splat(r))
            }
            Shape::Capsule { a, b, r } => {
                let (bax, bay) = (b[0] - a[0], b[1] - a[1]);
                let l2 = bax * bax + bay * bay;
                let inv = if l2 > 0.0 { 1.0 / l2 } else { 0.0 };
                let (pax, pay) = (f4::sub(x, f4::splat(a[0])), f4::sub(y, f4::splat(a[1])));
                let t = f4::mul(f4::madd(f4::mul(pax, f4::splat(bax)), pay, f4::splat(bay)), f4::splat(inv));
                let h = f4::min(f4::max(t, zero), f4::splat(1.0));
                let dx = f4::sub(pax, f4::mul(h, f4::splat(bax)));
                let dy = f4::sub(pay, f4::mul(h, f4::splat(bay)));
                f4::sub(f4::sqrt(f4::madd(f4::mul(dx, dx), dy, dy)), f4::splat(r))
            }
        }
    }

    /// The rows in which every pixel's share depends only on its column (a box's straight
    /// sides, between its corners): one row's edges worked out serve them all.
    pub fn same_rows(&self) -> Option<(i32, i32)> {
        match *self {
            Shape::RoundBox { c, half, r } => {
                let (top, bottom) = (c[1] - half[1] + r[0].max(r[1]) + 0.5, c[1] + half[1] - r[2].max(r[3]) - 0.5);
                // (Rows whose middles lie from top to bottom.)
                let (y0, y1) = (libm::ceilf(top - 0.5) as i32, libm::floorf(bottom - 0.5) as i32 + 1);
                (y1 > y0).then_some((y0, y1))
            }
            _ => None,
        }
    }

    /// Of the pixels in row `y` (its middle at y + ½), the ones wholly inside (x0..x1), so they
    /// can simply be filled; None if there's no such stretch or it isn't known. (A pixel whose
    /// middle is half a pixel inside is covered: `coverage` gives it 1.)
    pub fn solid(&self, y: i32) -> Option<(i32, i32)> {
        let yc = y as f32 + 0.5;
        // (The pixels whose middles lie from l to r.)
        let span = |l: f32, r: f32| -> Option<(i32, i32)> {
            let (x0, x1) = (libm::ceilf(l - 0.5) as i32, libm::floorf(r - 0.5) as i32 + 1);
            (x1 > x0).then_some((x0, x1))
        };
        match *self {
            Shape::RoundBox { c, half, r } => {
                let dy = (yc - c[1]).abs();
                if dy > half[1] - 0.5 {
                    return None;
                }
                // (Inside every corner's straight part, or beyond the corners' rows.)
                let rmax = if yc < c[1] { r[0].max(r[1]) } else { r[2].max(r[3]) };
                let inset = if dy <= half[1] - rmax { 0.0 } else { rmax };
                span(c[0] - half[0] + inset + 0.5, c[0] + half[0] - inset - 0.5)
            }
            Shape::Circle { c, r } => {
                let dy = (yc - c[1]).abs();
                let ri = r - 0.5;
                if dy >= ri {
                    return None;
                }
                // (Where the circle half a pixel in crosses this row's middle.)
                let hw = libm::sqrtf(ri * ri - dy * dy);
                span(c[0] - hw, c[0] + hw)
            }
            Shape::Capsule { .. } => None,
        }
    }
}

/// A pixel's share inside, from the distance of its middle (in pixels): exact for an edge
/// along its sides, within a few hundredths at any angle.
#[inline]
pub fn coverage(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

#[inline]
fn coverage4(d: F4) -> F4 {
    f4::min(f4::max(f4::sub(f4::splat(0.5), d), f4::splat(0.0)), f4::splat(1.0))
}

/// The shares of pixels `x0 ..` (as many as `out` holds) in row `y` inside the shape (or its
/// outline), 0 to 1.
pub fn row(s: &Shape, fill: Fill, y: i32, x0: i32, out: &mut [f32]) {
    let yv = f4::splat(y as f32 + 0.5);
    let step = f4::splat(4.0);
    let mut xv = f4::add(f4::splat(x0 as f32 + 0.5), lanes());
    let half = match fill {
        Fill::Inside => None,
        Fill::Outline(w) => Some(f4::splat(w * 0.5)),
    };
    // (A box's share is also the product of its shares across and down, exact at its square
    // corners, where the distance alone rounds them a little: the smaller of the two is right
    // at either kind of corner.)
    let boxed = match (*s, fill) {
        (Shape::RoundBox { c, half, .. }, Fill::Inside) => Some((c, half)),
        _ => None,
    };
    let cov = |xv: F4| -> F4 {
        let mut d = s.distance4(xv, yv);
        if let Some(hw) = half {
            d = f4::sub(f4::abs(d), hw);
        }
        let mut v = coverage4(d);
        if let Some((c, h)) = boxed {
            let dx = f4::sub(f4::abs(f4::sub(xv, f4::splat(c[0]))), f4::splat(h[0]));
            let dy = f4::sub(f4::abs(f4::sub(yv, f4::splat(c[1]))), f4::splat(h[1]));
            v = f4::min(v, f4::mul(coverage4(dx), coverage4(dy)));
        }
        v
    };
    let mut chunks = out.chunks_exact_mut(4);
    for o in &mut chunks {
        o.copy_from_slice(&f4::store(cov(xv)));
        xv = f4::add(xv, step);
    }
    let rest = chunks.into_remainder();
    if !rest.is_empty() {
        let v = f4::store(cov(xv));
        rest.copy_from_slice(&v[..rest.len()]);
    }
}

fn lanes() -> F4 {
    f4::load(&[0.0, 1.0, 2.0, 3.0], 0)
}

// ---- soft shadows ---------------------------------------------------------------------------------

/// erf(x), four at once (Abramowitz and Stegun 7.1.28: 1 − 1/p(x)^16 for a polynomial p of
/// the sixth degree, within 3e-7, and only multiplying and one division).
#[inline]
fn erf4(x: F4) -> F4 {
    let a = f4::abs(x);
    let one = f4::splat(1.0);
    let c = |v: f32| f4::splat(v);
    let mut p = f4::madd(c(0.000_276_567_2), c(0.000_043_063_8), a);
    p = f4::madd(c(0.000_152_014_3), p, a);
    p = f4::madd(c(0.009_270_527_2), p, a);
    p = f4::madd(c(0.042_282_012_3), p, a);
    p = f4::madd(c(0.070_523_078_4), p, a);
    p = f4::madd(one, p, a);
    let p2 = f4::mul(p, p);
    let p4 = f4::mul(p2, p2);
    let p8 = f4::mul(p4, p4);
    let v = f4::sub(one, f4::div(one, f4::mul(p8, p8)));
    // (Its sign back.)
    f4::select(f4::le(x, f4::splat(0.0)), f4::sub(f4::splat(0.0), v), v)
}

/// erf(x) for one number (the same approximation).
pub fn erf(x: f32) -> f32 {
    f4::store(erf4(f4::splat(x)))[0]
}

/// How many slices down a shadow is summed over (each exact across, weighted by the
/// Gaussian's own share in it): enough that it's within a shade of the true blur
/// (`tools/mathtest` checks it).
const SLICES: usize = 8;

/// A Gaussian blur (`sigma`, pixels) of a box with every corner rounded by `r`, at the pixels
/// `x0 ..` of row `y`: how much of the shape's darkness reaches each (0 to 1). A shape smaller
/// than its blur casts a fainter shadow, as a real blur gives. The middle of a long row, where
/// every slice of the box is wider than the blur reaches, is the same throughout and filled
/// at once.
pub fn shadow_row(b: Box2, r: f32, sigma: f32, y: i32, x0: i32, out: &mut [f32]) {
    shadow_line(b, r, sigma, y as f32 + 0.5, x0 as f32 + 0.5, 1.0, out);
}

/// A block of a shadow (`w` by `h` pixels from x0, y0, row after row into `out`). A wide blur
/// (sigma 10 and more) is smooth enough to be worked out at every other pixel each way and
/// filled in between (four times less work, within a third of a shade); a narrower one row
/// by row.
#[allow(clippy::too_many_arguments)]
pub fn shadow_block(b: Box2, r: f32, sigma: f32, x0: i32, y0: i32, w: usize, h: usize, out: &mut [f32]) {
    if sigma < 10.0 || w < 4 || h < 4 {
        for j in 0..h {
            shadow_row(b, r, sigma, y0 + j as i32, x0, &mut out[j * w..(j + 1) * w]);
        }
        return;
    }
    // Every other pixel's middle, one more each way than the block needs.
    let (cw, ch) = (w / 2 + 2, h / 2 + 2);
    let mut coarse = alloc::vec![0.0f32; cw * ch];
    for j in 0..ch {
        shadow_line(b, r, sigma, y0 as f32 + 0.5 + 2.0 * j as f32, x0 as f32 + 0.5, 2.0, &mut coarse[j * cw..(j + 1) * cw]);
    }
    // Down first (each coarse column at this row), then across in pairs.
    let mut col = alloc::vec![0.0f32; cw];
    for j in 0..h {
        let cj = j / 2;
        let (top, below) = (&coarse[cj * cw..(cj + 1) * cw], &coarse[(cj + 1) * cw..(cj + 2) * cw]);
        if j % 2 == 0 {
            col.copy_from_slice(top);
        } else {
            for ((c, &a), &b) in col.iter_mut().zip(top).zip(below) {
                *c = (a + b) * 0.5;
            }
        }
        let row = &mut out[j * w..(j + 1) * w];
        for (pair, c) in row.chunks_mut(2).zip(col.windows(2)) {
            pair[0] = c[0];
            if let Some(o) = pair.get_mut(1) {
                *o = (c[0] + c[1]) * 0.5;
            }
        }
    }
}

/// The shadow along a row whose middle is `yc`, at pixels' middles `xc`, `xc + step`, ...
fn shadow_line(b: Box2, r: f32, sigma: f32, yc: f32, xc: f32, step_x: f32, out: &mut [f32]) {
    let (cx, cy) = ((b.x0 + b.x1) * 0.5, (b.y0 + b.y1) * 0.5);
    let (hx, hy) = (b.width() * 0.5, b.height() * 0.5);
    let r = r.min(hx).min(hy).max(0.0);
    let sigma = sigma.max(0.05);
    let reach = 3.5 * sigma;
    let py = yc - cy;
    // The rows of the shape that reach this one: offsets t with the shape's row py − t inside
    // it, within three and a half sigmas (beyond, less than a twentieth of a shade is left).
    let (start, end) = ((-reach).clamp(py - hy, py + hy), reach.clamp(py - hy, py + hy));
    let k = core::f32::consts::FRAC_1_SQRT_2 / sigma;
    let mass = |t: f32| 0.5 * libm::erff(t * k);
    // The slices are closer together towards an end that is the shape's own top or bottom:
    // there a rounded shape's width grows as a square root, which spaced by squares grows
    // evenly (taken at each slice's middle, then nearly exact).
    let (top, bottom) = (py - hy > -reach, py + hy < reach);
    let spread = |u: f32| match (top, bottom) {
        (true, true) => u * u * (3.0 - 2.0 * u),
        (true, false) => u * u,
        (false, true) => 1.0 - (1.0 - u) * (1.0 - u),
        _ => u,
    };
    let at = |u: f32| start + (end - start) * spread(u);
    // Each slice: the Gaussian's share in it, and the box's half width at its middle (less at
    // the corners).
    let mut slices = [(0.0f32, 0.0f32); SLICES];
    let mut all = 0.0f32;
    let n = SLICES as f32;
    for (i, sl) in slices.iter_mut().enumerate() {
        let (t0, t1) = (at(i as f32 / n), at((i + 1) as f32 / n));
        let g = mass(t1) - mass(t0);
        let dy = py - at((i as f32 + 0.5) / n);
        let delta = (hy - r - dy.abs()).min(0.0);
        *sl = (hx - r + libm::sqrtf((r * r - delta * delta).max(0.0)), g);
        all += g;
    }
    // (Away from the corners every slice is as wide as the box: one slice does.)
    if slices.iter().all(|sl| sl.0 == hx) {
        slices = [(0.0, 0.0); SLICES];
        slices[0] = (hx, all);
    }
    // (Nearer the middle than this, every slice covers all the blur reaches across.)
    let flat = hx - r - reach;
    let middle = f4::splat(all.clamp(0.0, 1.0));
    let mut xv = f4::add(f4::splat(xc - cx), f4::mul(lanes(), f4::splat(step_x)));
    let kv = f4::splat(k);
    for o in out.chunks_mut(4) {
        let v = if f4::bits(f4::le(f4::abs(xv), f4::splat(flat))) == 0b1111 {
            middle
        } else {
            let mut v = f4::splat(0.0);
            for &(curved, g) in &slices {
                if g == 0.0 {
                    continue;
                }
                let a = erf4(f4::mul(f4::add(xv, f4::splat(curved)), kv));
                let b = erf4(f4::mul(f4::sub(xv, f4::splat(curved)), kv));
                v = f4::madd(v, f4::sub(a, b), f4::splat(0.5 * g));
            }
            f4::min(f4::max(v, f4::splat(0.0)), f4::splat(1.0))
        };
        let vals = f4::store(v);
        o.copy_from_slice(&vals[..o.len()]);
        xv = f4::add(xv, f4::splat(4.0 * step_x));
    }
}
