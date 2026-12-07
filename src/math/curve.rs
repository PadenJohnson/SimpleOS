//! Curves and lines with thickness: what PDFs, drawings and brush strokes are made of.
//!
//! - **Bézier curves** (quadratic and cubic) turned into straight pieces, as few as keep
//!   within a tolerance of the true curve (Wang's formula: a gentle curve takes two pieces,
//!   a tight one many).
//! - **Strokes**: a line of points given a width, as shapes to fill (each piece the same way
//!   round, so a filler's nonzero rule joins them without gaps or holes): the joins where
//!   the line turns (mitred to a point up to a limit, as PostScript and PDF do, else
//!   bevelled; or round; or bevelled) and the ends (cut off, round, or square past the end).
//! - **Dashes**: a line cut into dashes and gaps by a pattern, carrying on round corners.
//! - **Smooth lines through points** (Catmull-Rom's spline, as Béziers): a brush stroke
//!   from the few places the mouse was seen.

use alloc::vec;
use alloc::vec::Vec;

pub type P = (f32, f32);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Join {
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cap {
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug)]
pub struct Style {
    pub width: f32,
    pub join: Join,
    pub cap: Cap,
    /// The longest a mitre may be, as a multiple of the width (PDF's default: 10).
    pub miter_limit: f32,
}

impl Style {
    pub fn new(width: f32) -> Style {
        Style { width, join: Join::Miter, cap: Cap::Butt, miter_limit: 10.0 }
    }

    pub fn round(width: f32) -> Style {
        Style { width, join: Join::Round, cap: Cap::Round, miter_limit: 10.0 }
    }
}

/// A cubic Bézier at t.
pub fn cubic_at(p0: P, p1: P, p2: P, p3: P, t: f32) -> P {
    let mt = 1.0 - t;
    let (a, b, c, d) = (mt * mt * mt, 3.0 * mt * mt * t, 3.0 * mt * t * t, t * t * t);
    (a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0, a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1)
}

/// A cubic Bézier from p0 (already in `out`) as straight pieces within `tol` of it, the
/// points after p0 added to `out`. As many even steps of t as Wang's formula says keep within
/// the tolerance (from how sharply the curve can bend: its control points' second
/// differences), which for an arc of a circle is as few as can be.
pub fn flatten_cubic(p0: P, p1: P, p2: P, p3: P, tol: f32, out: &mut Vec<P>) {
    let dd = |a: P, b: P, c: P| libm::sqrtf((a.0 - 2.0 * b.0 + c.0) * (a.0 - 2.0 * b.0 + c.0) + (a.1 - 2.0 * b.1 + c.1) * (a.1 - 2.0 * b.1 + c.1));
    let m = dd(p0, p1, p2).max(dd(p1, p2, p3));
    let n = (libm::ceilf(libm::sqrtf(0.75 * m / tol.max(1e-3))) as usize).clamp(1, 500);
    for k in 1..n {
        out.push(cubic_at(p0, p1, p2, p3, k as f32 / n as f32));
    }
    out.push(p3);
}

/// A quadratic Bézier from p0 (already in `out`), the same way.
pub fn flatten_quad(p0: P, p1: P, p2: P, tol: f32, out: &mut Vec<P>) {
    let c1 = (p0.0 + 2.0 / 3.0 * (p1.0 - p0.0), p0.1 + 2.0 / 3.0 * (p1.1 - p0.1));
    let c2 = (p2.0 + 2.0 / 3.0 * (p1.0 - p2.0), p2.1 + 2.0 / 3.0 * (p1.1 - p2.1));
    flatten_cubic(p0, c1, c2, p2, tol, out);
}

/// An arc of a circle round c, radius r, from angle a0 to a1 (radians; either way round)
/// as points within `tol` of it, both ends included.
pub fn arc(c: P, r: f32, a0: f32, a1: f32, tol: f32) -> Vec<P> {
    let r = r.abs();
    let step = if r <= tol { core::f32::consts::FRAC_PI_2 } else { 2.0 * libm::acosf((1.0 - tol / r).clamp(-1.0, 1.0)) };
    let n = (libm::ceilf((a1 - a0).abs() / step.max(1e-3)) as usize).clamp(1, 512);
    (0..=n).map(|k| {
        let a = a0 + (a1 - a0) * k as f32 / n as f32;
        (c.0 + r * libm::cosf(a), c.1 + r * libm::sinf(a))
    }).collect()
}

/// Twice a polygon's area, positive if it goes round anticlockwise (with y up).
pub fn area2(poly: &[P]) -> f32 {
    let mut a = 0.0;
    for i in 0..poly.len() {
        let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
        a += p.0 * q.1 - q.0 * p.1;
    }
    a
}

/// A piece of the outline, all of them the same way round.
fn push(out: &mut Vec<Vec<P>>, mut poly: Vec<P>) {
    let a = area2(&poly);
    if a.abs() < 1e-6 {
        return;
    }
    if a < 0.0 {
        poly.reverse();
    }
    out.push(poly);
}

/// A line of points (closed: its last point joins its first) given a width and the style's
/// joins and ends, as shapes to fill with the nonzero rule. `tol` is how close round joins
/// and ends keep to true circles.
pub fn stroke(line: &[P], closed: bool, s: &Style, tol: f32) -> Vec<Vec<P>> {
    let mut pts: Vec<P> = Vec::with_capacity(line.len());
    for &p in line {
        if pts.last().is_none_or(|q: &P| (q.0 - p.0).abs() > 1e-5 || (q.1 - p.1).abs() > 1e-5) {
            pts.push(p);
        }
    }
    if closed && pts.len() > 2 && (pts[0].0 - pts[pts.len() - 1].0).abs() < 1e-5 && (pts[0].1 - pts[pts.len() - 1].1).abs() < 1e-5 {
        pts.pop();
    }
    let hw = s.width.max(0.0) / 2.0;
    let mut out = Vec::new();
    if hw <= 0.0 {
        return out;
    }
    if pts.len() == 1 {
        // A dot: round or square ends show it; cut-off ends leave nothing.
        let p = pts[0];
        match s.cap {
            Cap::Round => push(&mut out, arc(p, hw, 0.0, core::f32::consts::TAU, tol)),
            Cap::Square => push(&mut out, vec![(p.0 - hw, p.1 - hw), (p.0 + hw, p.1 - hw), (p.0 + hw, p.1 + hw), (p.0 - hw, p.1 + hw)]),
            Cap::Butt => {}
        }
        return out;
    }
    let n = pts.len();
    let segs = if closed { n } else { n - 1 };
    let dir = |i: usize| {
        let (a, b) = (pts[i % n], pts[(i + 1) % n]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = libm::sqrtf(dx * dx + dy * dy).max(1e-9);
        (dx / len, dy / len)
    };
    // Each straight piece: a rectangle.
    for i in 0..segs {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        let (ux, uy) = dir(i);
        let (nx, ny) = (-uy * hw, ux * hw);
        push(&mut out, vec![(a.0 + nx, a.1 + ny), (b.0 + nx, b.1 + ny), (b.0 - nx, b.1 - ny), (a.0 - nx, a.1 - ny)]);
    }
    // Each join: the wedge between the two rectangles on the outside of the turn.
    let joins: Vec<usize> = if closed { (0..n).collect() } else { (1..n - 1).collect() };
    for i in joins {
        let p = pts[i];
        let (d0, d1) = (dir((i + n - 1) % n), dir(i));
        let cross = d0.0 * d1.1 - d0.1 * d1.0;
        let dot = d0.0 * d1.0 + d0.1 * d1.1;
        if cross.abs() < 1e-6 && dot > 0.0 {
            continue;
        }
        // The outside is to the right of the turn's direction when it turns left, and so on.
        let side = if cross > 0.0 { -1.0 } else { 1.0 };
        let a = (p.0 - d0.1 * hw * side, p.1 + d0.0 * hw * side);
        let b = (p.0 - d1.1 * hw * side, p.1 + d1.0 * hw * side);
        match s.join {
            Join::Bevel => push(&mut out, vec![p, a, b]),
            Join::Round => {
                let (a0, mut a1) = (libm::atan2f(a.1 - p.1, a.0 - p.0), libm::atan2f(b.1 - p.1, b.0 - p.0));
                // The short way round.
                while a1 - a0 > core::f32::consts::PI {
                    a1 -= core::f32::consts::TAU;
                }
                while a0 - a1 > core::f32::consts::PI {
                    a1 += core::f32::consts::TAU;
                }
                let mut poly = vec![p];
                poly.extend(arc(p, hw, a0, a1, tol));
                push(&mut out, poly);
            }
            Join::Miter => {
                // The mitre's length over the width is 1 / sin(half the angle between).
                let half = libm::acosf((-dot).clamp(-1.0, 1.0)) / 2.0;
                let ratio = 1.0 / libm::sinf(half).max(1e-6);
                if ratio <= s.miter_limit {
                    let (bx, by) = (a.0 + b.0 - 2.0 * p.0, a.1 + b.1 - 2.0 * p.1);
                    let bl = libm::sqrtf(bx * bx + by * by).max(1e-9);
                    let tip = (p.0 + bx / bl * hw * ratio, p.1 + by / bl * hw * ratio);
                    push(&mut out, vec![p, a, tip, b]);
                } else {
                    push(&mut out, vec![p, a, b]);
                }
            }
        }
    }
    // The ends.
    if !closed {
        for (p, (ux, uy)) in [(pts[0], { let d = dir(0); (-d.0, -d.1) }), (pts[n - 1], dir(n - 2))] {
            let (nx, ny) = (-uy * hw, ux * hw);
            match s.cap {
                Cap::Butt => {}
                Cap::Square => push(&mut out, vec![(p.0 + nx, p.1 + ny), (p.0 + nx + ux * hw, p.1 + ny + uy * hw), (p.0 - nx + ux * hw, p.1 - ny + uy * hw), (p.0 - nx, p.1 - ny)]),
                Cap::Round => {
                    let a0 = libm::atan2f(ny, nx);
                    let mut poly = arc(p, hw, a0, a0 - core::f32::consts::PI, tol);
                    poly.push(p);
                    push(&mut out, poly);
                }
            }
        }
    }
    out
}

/// A line cut into dashes by `pattern` (lengths of dash, gap, dash, gap ...), starting
/// `phase` into it. Each dash is a line of its own.
pub fn dash(line: &[P], closed: bool, pattern: &[f32], phase: f32) -> Vec<Vec<P>> {
    let mut out = Vec::new();
    let total: f32 = pattern.iter().sum();
    if pattern.is_empty() || total <= 0.0 || line.len() < 2 {
        out.push(line.to_vec());
        return out;
    }
    let mut pts = line.to_vec();
    if closed {
        pts.push(line[0]);
    }
    // Where in the pattern the line starts.
    let mut k = 0;
    let mut left = pattern[0];
    let mut skip = phase - libm::floorf(phase / total) * total;
    while skip > 0.0 {
        if skip >= left {
            skip -= left;
            k = (k + 1) % pattern.len();
            left = pattern[k];
        } else {
            left -= skip;
            skip = 0.0;
        }
    }
    let mut on: Vec<P> = Vec::new();
    if k % 2 == 0 {
        on.push(pts[0]);
    }
    for seg in pts.windows(2) {
        let (a, b) = (seg[0], seg[1]);
        let mut len = libm::sqrtf((b.0 - a.0) * (b.0 - a.0) + (b.1 - a.1) * (b.1 - a.1));
        if len <= 0.0 {
            continue;
        }
        let (ux, uy) = ((b.0 - a.0) / len, (b.1 - a.1) / len);
        let mut pos = a;
        while len > left {
            pos = (pos.0 + ux * left, pos.1 + uy * left);
            len -= left;
            if k % 2 == 0 {
                on.push(pos);
                out.push(core::mem::take(&mut on));
            } else {
                on.push(pos);
            }
            k = (k + 1) % pattern.len();
            left = pattern[k];
            if out.len() > 100_000 {
                return out;
            }
        }
        left -= len;
        if k % 2 == 0 {
            on.push(b);
        }
    }
    if k % 2 == 0 && on.len() > 1 {
        out.push(on);
    }
    out
}

/// A smooth line through points (Catmull-Rom's spline, centripetal: no loops or overshoot
/// where points bunch up), as straight pieces within `tol` of it.
pub fn smooth(points: &[P], tol: f32) -> Vec<P> {
    let n = points.len();
    if n < 3 {
        return points.to_vec();
    }
    let mut out = vec![points[0]];
    for i in 0..n - 1 {
        let p0 = points[i.saturating_sub(1)];
        let (p1, p2) = (points[i], points[i + 1]);
        let p3 = points[(i + 2).min(n - 1)];
        // Centripetal knots: the square root of each step's length.
        let d = |a: P, b: P| libm::sqrtf(libm::sqrtf((a.0 - b.0) * (a.0 - b.0) + (a.1 - b.1) * (a.1 - b.1))).max(1e-4);
        let (d0, d1, d2) = (d(p0, p1), d(p1, p2), d(p2, p3));
        // The tangents at p1 and p2, and from them the Bézier's control points.
        let tan = |a: P, b: P, c: P, da: f32, db: f32| {
            let k = |i: usize| {
                let (av, bv, cv) = if i == 0 { (a.0, b.0, c.0) } else { (a.1, b.1, c.1) };
                ((bv - av) / da - (cv - av) / (da + db) + (cv - bv) / db) * db
            };
            (k(0), k(1))
        };
        let m1 = tan(p0, p1, p2, d0, d1);
        let m2 = { let t = tan(p1, p2, p3, d1, d2); (t.0 * d1 / d2, t.1 * d1 / d2) };
        let c1 = (p1.0 + m1.0 / 3.0, p1.1 + m1.1 / 3.0);
        let c2 = (p2.0 - m2.0 / 3.0, p2.1 - m2.1 / 3.0);
        flatten_cubic(p1, c1, c2, p2, tol, &mut out);
    }
    out
}
