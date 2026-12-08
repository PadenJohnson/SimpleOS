//! Solid things in space that fall, tumble, slide, roll, stack and bounce: rigid bodies in
//! three dimensions (balls, and convex solids of any shape: boxes, wedges, cylinders with
//! flat sides, the hull of any set of points), for the 3D Editor, games and anything else
//! that wants things to behave as they would.
//!
//! Many small steps, as `rigid` takes in a plane (rigid bodies by position-based dynamics:
//! Müller, Macklin, Chentanez, Jeschke and Kim, 2020): in each the bodies are moved by their
//! velocities, nudged apart where they overlap and together where they're joined, and their
//! velocities taken from how far they moved and turned.
//!
//! - A convex solid is its corners, its flat faces (each a ring of corners) and its edges
//!   (`Hull`). `Hull::build` finds them for any points (every plane through three of them
//!   with the rest on one side is a face; points on the same plane make one face), and
//!   `Body::solid` makes a body of whatever the points are: a ball if they lie on one, a
//!   slab if they're flat, their hull otherwise. Mass, centre of mass and the moments of
//!   inertia are worked out exactly from the faces (a sum over tetrahedra).
//! - Contacts: the pairs whose boxes overlap (sorted along x), then for two convex solids the
//!   separating axis test (Gregorius, 2013): each one's faces against the other's furthest
//!   corner, and each pair of edges that could meet (found on the sphere of directions, so
//!   most pairs are skipped). Where faces meet, one is clipped against the other's sides and
//!   up to four points kept (the deepest, and the three that spread the most); where edges
//!   cross, their nearest points. A ball against anything is found afresh every small step.
//! - A pair's points are pushed apart together (each point's push depends on the others':
//!   a small system solved for all four at once), so a box lands flat instead of rocking
//!   from corner to corner; no faster than `max_push`, so things that start inside each
//!   other come apart gently.
//! - Friction as Coulomb said, on the velocities and before anything moves: held while the
//!   push along the surface is under `grip` times the push into it, sliding against `slide`
//!   times it otherwise. (Holding by moving things back afterwards, as `rigid` does, made
//!   tall stacks tremble here: each point's correction tips the box, which the next undoes.)
//!   For a pair resting face to face it's worked out with the way the weight shifts across
//!   the face, so a box on a slope stays exactly where it is and one too tall tips over.
//!   Bounce from how fast they met, and a little resistance to rolling and spinning where
//!   asked.
//! - The pairs are gone through in the same order every small step. (In turn about, as is
//!   often done, each small step falls a little differently short of the answer and a
//!   stack creeps: a pyramid of 30 boxes moved 6 mm in ten seconds, and 0.04 mm this way.)
//! - Turning is kept as a quaternion and stepped exactly (by the angle turned, not a first
//!   approximation). A body that isn't the same all round wobbles as it should: the
//!   momentum of its turning is kept exactly from one small step to the next (Buss, 2000),
//!   and a book thrown spinning about its middle axis flips over when Euler's equations
//!   say it does.
//! - Joints (a ball joint, a rod, a rope), bodies the program moves (`kinematic`), sensors,
//!   `hits`, and groups that sleep together: as in `rigid`.
//!
//! In double precision. Units are the caller's (metres, kilograms and seconds with gravity
//! 9.81 are natural). Only `core`, `alloc` and `libm`.

use alloc::vec;
use alloc::vec::Vec;

pub type V3 = [f64; 3];
/// A turning, as a quaternion: x, y, z, w.
pub type Quat = [f64; 4];
/// Three by three, a row at a time.
pub type M3 = [[f64; 3]; 3];

/// Not turned.
pub const LEVEL: Quat = [0.0, 0.0, 0.0, 1.0];
const ZERO: V3 = [0.0; 3];
const SAME: M3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// More points than this, and a hull is made through those furthest out in `DIRECTIONS`
/// directions spread evenly (and along the axes).
const LIMIT: usize = 96;
const DIRECTIONS: usize = 128;

#[inline]
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
#[inline]
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline]
fn mul(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
#[inline]
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline]
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
#[inline]
fn len(a: V3) -> f64 {
    libm::sqrt(dot(a, a))
}
/// One long (nothing stays nothing).
fn unit(a: V3) -> V3 {
    let l = len(a);
    if l > 1e-300 {
        mul(a, 1.0 / l)
    } else {
        ZERO
    }
}
/// `m` times `v`.
#[inline]
fn mv(m: &M3, v: V3) -> V3 {
    [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
}
/// `m` turned over, times `v` (for a turning: the turning undone).
#[inline]
fn mtv(m: &M3, v: V3) -> V3 {
    [m[0][0] * v[0] + m[1][0] * v[1] + m[2][0] * v[2], m[0][1] * v[0] + m[1][1] * v[1] + m[2][1] * v[2], m[0][2] * v[0] + m[1][2] * v[1] + m[2][2] * v[2]]
}
/// `a` turned over, times `b`.
fn mtm(a: &M3, b: &M3) -> M3 {
    let mut out = [[0.0; 3]; 3];
    for (r, row) in out.iter_mut().enumerate() {
        for (c, v) in row.iter_mut().enumerate() {
            *v = a[0][r] * b[0][c] + a[1][r] * b[1][c] + a[2][r] * b[2][c];
        }
    }
    out
}
/// The matrix that undoes `m` (none if it squashes space flat).
pub fn inverse(m: &M3) -> Option<M3> {
    let c0 = cross(m[1], m[2]);
    let c1 = cross(m[2], m[0]);
    let c2 = cross(m[0], m[1]);
    let det = dot(m[0], c0);
    let size = len(m[0]) * len(m[1]) * len(m[2]);
    if !(det.abs() > 1e-14 * size) {
        return None;
    }
    let k = 1.0 / det;
    Some([[c0[0] * k, c1[0] * k, c2[0] * k], [c0[1] * k, c1[1] * k, c2[1] * k], [c0[2] * k, c1[2] * k, c2[2] * k]])
}

/// One turning after another: `b` first, then `a`.
pub fn q_mul(a: Quat, b: Quat) -> Quat {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}
fn q_unit(q: Quat) -> Quat {
    let l = libm::sqrt(q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]);
    if l > 1e-300 {
        [q[0] / l, q[1] / l, q[2] / l, q[3] / l]
    } else {
        LEVEL
    }
}
/// The turning as a matrix.
pub fn q_matrix(q: Quat) -> M3 {
    let [x, y, z, w] = q;
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - w * z), 2.0 * (x * z + w * y)],
        [2.0 * (x * y + w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - w * x)],
        [2.0 * (x * z - w * y), 2.0 * (y * z + w * x), 1.0 - 2.0 * (x * x + y * y)],
    ]
}
/// Turning by `angle` about `axis`, the right-hand way.
pub fn about(axis: V3, angle: f64) -> Quat {
    let a = unit(axis);
    let s = libm::sin(angle / 2.0);
    [a[0] * s, a[1] * s, a[2] * s, libm::cos(angle / 2.0)]
}
/// Turning about x, then y, then z (the 3D Editor's and Blender's "XYZ Euler").
pub fn from_euler_xyz(r: V3) -> Quat {
    q_mul(about([0.0, 0.0, 1.0], r[2]), q_mul(about([0.0, 1.0, 0.0], r[1]), about([1.0, 0.0, 0.0], r[0])))
}
/// The three angles `from_euler_xyz` takes to make this turning.
pub fn to_euler_xyz(q: Quat) -> V3 {
    let m = q_matrix(q);
    let sb = (-m[2][0]).clamp(-1.0, 1.0);
    let b = libm::asin(sb);
    if sb.abs() < 0.999_999 {
        [libm::atan2(m[2][1], m[2][2]), b, libm::atan2(m[1][0], m[0][0])]
    } else {
        // Straight up or down: x and z turn about the same line; all of it goes to z.
        [0.0, b, libm::atan2(-m[0][1], m[1][1])]
    }
}
/// `v` turned by `q`.
pub fn turn(q: Quat, v: V3) -> V3 {
    mv(&q_matrix(q), v)
}
/// The turning that takes z to `to` (the shortest way).
pub fn facing(to: V3) -> Quat {
    let t = unit(to);
    let c = t[2];
    if c > 1.0 - 1e-12 {
        return LEVEL;
    }
    if c < -1.0 + 1e-12 {
        return [1.0, 0.0, 0.0, 0.0];
    }
    about(cross([0.0, 0.0, 1.0], t), libm::acos(c))
}
/// `q` turned further by the turning vector `w` (its direction the axis, its length the
/// angle), exactly.
fn turned_by(q: Quat, w: V3) -> Quat {
    let angle = len(w);
    // sin(angle / 2) / angle, and its limit.
    let k = if angle < 1e-6 { 0.5 - angle * angle / 48.0 } else { libm::sin(angle / 2.0) / angle };
    q_unit(q_mul([w[0] * k, w[1] * k, w[2] * k, libm::cos(angle / 2.0)], q))
}
/// The same for a small nudge (to first order: no sines).
#[inline]
fn nudged(q: Quat, w: V3) -> Quat {
    let d = q_mul([w[0] * 0.5, w[1] * 0.5, w[2] * 0.5, 0.0], q);
    q_unit([q[0] + d[0], q[1] + d[1], q[2] + d[2], q[3] + d[3]])
}
/// How fast something turned to get from `q0` to `q1` in the time `h`.
fn spin_between(q0: Quat, q1: Quat, h: f64) -> V3 {
    let mut d = q_mul(q1, [-q0[0], -q0[1], -q0[2], q0[3]]);
    if d[3] < 0.0 {
        d = [-d[0], -d[1], -d[2], -d[3]];
    }
    let v = [d[0], d[1], d[2]];
    let s = len(v);
    // angle / sin(angle / 2), and its limit.
    let k = if s < 1e-6 { 2.0 } else { 2.0 * libm::atan2(s, d[3]) / s };
    mul(v, k / h)
}

/// Two directions at right angles to `n` and each other: `u` x `v` is `n`.
fn basis(n: V3) -> (V3, V3) {
    let other = if n[0].abs() < 0.57 { [1.0, 0.0, 0.0] } else if n[1].abs() < 0.57 { [0.0, 1.0, 0.0] } else { [0.0, 0.0, 1.0] };
    let u = unit(cross(other, n));
    (u, cross(n, u))
}

/// The nearest point to `p` on the piece of line from `a` to `b`.
fn nearest_on(p: V3, a: V3, b: V3) -> V3 {
    let d = sub(b, a);
    let l2 = dot(d, d);
    if l2 <= 0.0 {
        return a;
    }
    add(a, mul(d, (dot(sub(p, a), d) / l2).clamp(0.0, 1.0)))
}

/// The nearest points of two pieces of line (Ericson's).
fn nearest_between(p1: V3, q1: V3, p2: V3, q2: V3) -> (V3, V3) {
    let (d1, d2, r) = (sub(q1, p1), sub(q2, p2), sub(p1, p2));
    let (a, e, f) = (dot(d1, d1), dot(d2, d2), dot(d2, r));
    let (s, t);
    if a <= 1e-300 && e <= 1e-300 {
        return (p1, p2);
    }
    if a <= 1e-300 {
        s = 0.0;
        t = (f / e).clamp(0.0, 1.0);
    } else {
        let c = dot(d1, r);
        if e <= 1e-300 {
            t = 0.0;
            s = (-c / a).clamp(0.0, 1.0);
        } else {
            let b = dot(d1, d2);
            let denom = a * e - b * b;
            let mut s0 = if denom > 1e-12 * a * e { ((b * f - c * e) / denom).clamp(0.0, 1.0) } else { 0.0 };
            let mut t0 = (b * s0 + f) / e;
            if t0 < 0.0 {
                t0 = 0.0;
                s0 = (-c / a).clamp(0.0, 1.0);
            } else if t0 > 1.0 {
                t0 = 1.0;
                s0 = ((b - c) / a).clamp(0.0, 1.0);
            }
            s = s0;
            t = t0;
        }
    }
    (add(p1, mul(d1, s)), add(p2, mul(d2, t)))
}

// ---- convex solids ------------------------------------------------------------------------------

/// A flat face: the way it faces (outwards), how far its plane is from the origin that way,
/// and its corners (in `Hull::corners`).
#[derive(Clone, Copy, Debug)]
pub struct Face {
    pub normal: V3,
    pub offset: f64,
    first: u32,
    count: u32,
}

/// An edge from corner `a` to `b` as face `f1` goes round (anticlockwise seen from
/// outside); `f2` is the face on its other side.
#[derive(Clone, Copy, Debug)]
pub struct Edge {
    pub a: u32,
    pub b: u32,
    pub f1: u32,
    pub f2: u32,
}

/// A convex solid: its corners, faces and edges.
#[derive(Clone, Debug)]
pub struct Hull {
    pub pts: Vec<V3>,
    pub faces: Vec<Face>,
    loops: Vec<u32>,
    pub edges: Vec<Edge>,
    /// The box round its corners (its middle and half its size), and the furthest corner
    /// from the origin.
    centre: V3,
    half: V3,
    reach: f64,
}

/// The directions a hull's furthest points are looked for in: `n` spread evenly over the
/// sphere (Fibonacci's spiral), and the six along the axes.
fn spread(n: usize) -> Vec<V3> {
    let mut out = Vec::with_capacity(n + 6);
    for k in 0..3 {
        for s in [1.0, -1.0] {
            let mut d = ZERO;
            d[k] = s;
            out.push(d);
        }
    }
    for i in 0..n {
        let z = 1.0 - (2 * i + 1) as f64 / n as f64;
        let r = libm::sqrt((1.0 - z * z).max(0.0));
        let a = i as f64 * 2.399_963_229_728_653;
        out.push([r * libm::cos(a), r * libm::sin(a), z]);
    }
    out
}

fn box_of(points: &[V3]) -> (V3, V3) {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in points {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (lo, hi)
}

impl Hull {
    /// The convex hull of these points. None when they're all on one plane (or fewer than
    /// four apart), or what was found doesn't close up.
    pub fn build(points: &[V3]) -> Option<Hull> {
        Hull::through(points, LIMIT, DIRECTIONS)
    }

    /// The hull: through all the points if there are no more than `limit`, or else through
    /// those furthest out in `directions` directions.
    fn through(points: &[V3], limit: usize, directions: usize) -> Option<Hull> {
        if points.len() < 4 || points.iter().flatten().any(|c| !c.is_finite()) {
            return None;
        }
        let (lo, hi) = box_of(points);
        let extent = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(hi[2] - lo[2]);
        if !(extent > 0.0) {
            return None;
        }
        // What counts as on a plane, and as the same point.
        let eps = 1e-5 * extent;
        let mut pts: Vec<V3> = Vec::new();
        let take = |pts: &mut Vec<V3>, p: V3| {
            if !pts.iter().any(|&q| dot(sub(p, q), sub(p, q)) < 4.0 * eps * eps) {
                pts.push(p);
            }
        };
        if points.len() <= limit {
            for &p in points {
                take(&mut pts, p);
            }
        } else {
            for d in spread(directions) {
                let mut best = (f64::MIN, ZERO);
                for &p in points {
                    let s = dot(d, p);
                    if s > best.0 {
                        best = (s, p);
                    }
                }
                take(&mut pts, best.1);
            }
        }
        let n = pts.len();
        if n < 4 || n > 192 {
            return None;
        }
        // Every plane through three points with the rest on one side is a face.
        struct Found {
            normal: V3,
            offset: f64,
            members: [u64; 3],
            ring: Vec<u32>,
        }
        let has = |m: &[u64; 3], i: usize| m[i / 64] >> (i % 64) & 1 == 1;
        let mut found: Vec<Found> = Vec::new();
        for i in 0..n {
            for j in i + 1..n {
                let e1 = sub(pts[j], pts[i]);
                for k in j + 1..n {
                    let e2 = sub(pts[k], pts[i]);
                    let nrm = cross(e1, e2);
                    let l2 = dot(nrm, nrm);
                    // (Three nearly in a line say little about a plane.)
                    if l2 < 1e-4 * dot(e1, e1) * dot(e2, e2) {
                        continue;
                    }
                    let nrm = mul(nrm, 1.0 / libm::sqrt(l2));
                    let d = dot(nrm, pts[i]);
                    let (mut above, mut below) = (false, false);
                    for p in &pts {
                        let s = dot(nrm, *p) - d;
                        if s > eps {
                            above = true;
                        } else if s < -eps {
                            below = true;
                        }
                        if above && below {
                            break;
                        }
                    }
                    if above && below {
                        continue;
                    }
                    if !above && !below {
                        // All on one plane.
                        return None;
                    }
                    if found.iter().any(|f| has(&f.members, i) && has(&f.members, j) && has(&f.members, k)) {
                        continue;
                    }
                    let (normal, offset) = if above { (mul(nrm, -1.0), -d) } else { (nrm, d) };
                    let mut members = [0u64; 3];
                    let mut on: Vec<u32> = Vec::new();
                    for (m, p) in pts.iter().enumerate() {
                        if (dot(normal, *p) - offset).abs() <= eps {
                            members[m / 64] |= 1 << (m % 64);
                            on.push(m as u32);
                        }
                    }
                    let ring = ring(&pts, &on, normal, eps);
                    if ring.len() >= 3 {
                        found.push(Found { normal, offset, members, ring });
                    }
                }
            }
        }
        if found.len() < 4 {
            return None;
        }
        // The corners that are used, numbered afresh.
        let mut number = vec![u32::MAX; n];
        let mut corners: Vec<V3> = Vec::new();
        for f in &found {
            for &i in &f.ring {
                if number[i as usize] == u32::MAX {
                    number[i as usize] = corners.len() as u32;
                    corners.push(pts[i as usize]);
                }
            }
        }
        let mut faces = Vec::with_capacity(found.len());
        let mut loops: Vec<u32> = Vec::new();
        for f in &found {
            faces.push(Face { normal: f.normal, offset: f.offset, first: loops.len() as u32, count: f.ring.len() as u32 });
            loops.extend(f.ring.iter().map(|&i| number[i as usize]));
        }
        // Each edge must be gone along once each way, by two faces.
        let mut sides: Vec<(u32, u32, u32, u32)> = Vec::new();
        for (fi, f) in faces.iter().enumerate() {
            let l = &loops[f.first as usize..(f.first + f.count) as usize];
            for k in 0..l.len() {
                let (a, b) = (l[k], l[(k + 1) % l.len()]);
                sides.push((a.min(b), a.max(b), a, fi as u32));
            }
        }
        sides.sort_unstable();
        if sides.len() % 2 != 0 {
            return None;
        }
        let mut edges = Vec::with_capacity(sides.len() / 2);
        for pair in sides.chunks(2) {
            let (x, y) = (pair[0], pair[1]);
            if x.0 != y.0 || x.1 != y.1 || x.2 == y.2 {
                return None;
            }
            let (a, b) = if x.2 == x.0 { (x.0, x.1) } else { (x.1, x.0) };
            edges.push(Edge { a, b, f1: x.3, f2: y.3 });
        }
        // (Euler's formula: corners - edges + faces = 2 for a solid without holes.)
        if corners.len() + faces.len() != edges.len() + 2 {
            return None;
        }
        let mut h = Hull { pts: corners, faces, loops, edges, centre: ZERO, half: ZERO, reach: 0.0 };
        h.measure();
        Some(h)
    }

    /// A box of this size (its whole width, depth and height), its middle at the origin.
    pub fn block(size: V3) -> Hull {
        let h = mul(size, 0.5);
        let mut pts = Vec::with_capacity(8);
        for k in 0..8 {
            pts.push([if k & 1 == 0 { -h[0] } else { h[0] }, if k & 2 == 0 { -h[1] } else { h[1] }, if k & 4 == 0 { -h[2] } else { h[2] }]);
        }
        Hull::build(&pts).expect("a box")
    }

    /// A face's corners, anticlockwise seen from outside.
    pub fn corners(&self, f: usize) -> &[u32] {
        let f = &self.faces[f];
        &self.loops[f.first as usize..(f.first + f.count) as usize]
    }

    fn measure(&mut self) {
        let (lo, hi) = box_of(&self.pts);
        self.centre = mul(add(lo, hi), 0.5);
        self.half = mul(sub(hi, lo), 0.5);
        self.reach = self.pts.iter().map(|&p| len(p)).fold(0.0, f64::max);
    }

    /// Moved by `by`.
    fn shift(&mut self, by: V3) {
        for p in self.pts.iter_mut() {
            *p = add(*p, by);
        }
        for f in self.faces.iter_mut() {
            f.offset += dot(f.normal, by);
        }
        self.measure();
    }

    /// Its volume, the middle of its mass, and its moments of inertia about that middle for
    /// a density of 1 (exactly, as a sum over the tetrahedra from the origin to each face's
    /// triangles).
    pub fn mass_props(&self) -> (f64, V3, M3) {
        let (mut vol, mut com, mut c) = (0.0, ZERO, [[0.0; 3]; 3]);
        for f in 0..self.faces.len() {
            let l = self.corners(f);
            let p0 = self.pts[l[0] as usize];
            for k in 1..l.len() - 1 {
                let (p1, p2) = (self.pts[l[k] as usize], self.pts[l[k + 1] as usize]);
                let det = dot(p0, cross(p1, p2));
                let s = add(add(p0, p1), p2);
                vol += det / 6.0;
                com = add(com, mul(s, det / 24.0));
                for r in 0..3 {
                    for q in 0..3 {
                        c[r][q] += det / 120.0 * (p0[r] * p0[q] + p1[r] * p1[q] + p2[r] * p2[q] + s[r] * s[q]);
                    }
                }
            }
        }
        if !(vol > 0.0) {
            return (0.0, ZERO, [[0.0; 3]; 3]);
        }
        let com = mul(com, 1.0 / vol);
        for r in 0..3 {
            for q in 0..3 {
                c[r][q] -= vol * com[r] * com[q];
            }
        }
        let tr = c[0][0] + c[1][1] + c[2][2];
        let mut i = [[0.0; 3]; 3];
        for r in 0..3 {
            for q in 0..3 {
                i[r][q] = if r == q { tr } else { 0.0 } - c[r][q];
            }
        }
        (vol, com, i)
    }

    /// Whether `q`, on face `f`'s plane, is within the face.
    fn within(&self, f: usize, q: V3) -> bool {
        let l = self.corners(f);
        let n = self.faces[f].normal;
        (0..l.len()).all(|k| {
            let (a, b) = (self.pts[l[k] as usize], self.pts[l[(k + 1) % l.len()] as usize]);
            dot(cross(sub(b, a), sub(q, a)), n) >= 0.0
        })
    }
}

/// The points of a plane (facing `n`) that are the corners of their outline, anticlockwise
/// seen from where `n` points; those within `eps` of a side's line are left out.
fn ring(pts: &[V3], on: &[u32], n: V3, eps: f64) -> Vec<u32> {
    let (u, v) = basis(n);
    let mut p: Vec<(f64, f64, u32)> = on.iter().map(|&m| (dot(u, pts[m as usize]), dot(v, pts[m as usize]), m)).collect();
    p.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(core::cmp::Ordering::Equal).then(a.1.partial_cmp(&b.1).unwrap_or(core::cmp::Ordering::Equal)));
    let mut hull: Vec<(f64, f64, u32)> = Vec::with_capacity(p.len() + 1);
    // (How far `a` is to the right of the line from `o` to `b`: it stays only if it's to
    // the right by more than `eps`.)
    let keeps = |o: (f64, f64, u32), a: (f64, f64, u32), b: (f64, f64, u32)| {
        let cr = (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
        cr > eps * libm::hypot(b.0 - o.0, b.1 - o.1)
    };
    for &q in &p {
        while hull.len() >= 2 && !keeps(hull[hull.len() - 2], hull[hull.len() - 1], q) {
            hull.pop();
        }
        hull.push(q);
    }
    let lower = hull.len() + 1;
    for &q in p.iter().rev().skip(1) {
        while hull.len() >= lower && !keeps(hull[hull.len() - 2], hull[hull.len() - 1], q) {
            hull.pop();
        }
        hull.push(q);
    }
    hull.pop();
    hull.iter().map(|h| h.2).collect()
}

/// A body's shape.
#[derive(Clone, Debug)]
pub enum Shape {
    Ball(f64),
    Hull(Hull),
    /// Everything under a flat surface through the body's place, facing the way the body's
    /// own z points (only for things that don't move: the ground).
    Floor,
}

impl Shape {
    fn reach(&self) -> f64 {
        match self {
            Shape::Ball(r) => *r,
            Shape::Hull(h) => h.reach,
            Shape::Floor => 0.0,
        }
    }
}

// ---- bodies ---------------------------------------------------------------------------------------

/// A rigid body.
#[derive(Clone, Debug)]
pub struct Body {
    pub shape: Shape,
    /// Where the middle of its mass is, and how it's turned.
    pub pos: V3,
    pub rot: Quat,
    /// How fast it moves, and turns (about this direction, radians a second).
    pub vel: V3,
    pub spin: V3,
    /// 1/mass (0: forces don't move it).
    pub inv_mass: f64,
    /// Its moments of inertia about the middle of its mass, in its own frame, and their
    /// inverse.
    inertia: M3,
    inv_inertia: M3,
    /// Where the origin its shape was given about is, from the middle of its mass (in its
    /// own frame): `frame` and `put` go by it.
    pub origin: V3,
    /// Coulomb's friction (holding still, and sliding), and bounce (0: none, 1: all).
    pub grip: f64,
    pub slide: f64,
    pub bounce: f64,
    /// Resistance to rolling and spinning, as a length (0: none).
    pub roll: f64,
    pub tag: u32,
    /// Moved by its `vel` and `spin` as the program sets them, whatever it meets.
    pub kinematic: bool,
    /// Not there for now.
    pub off: bool,
    /// It reports what overlaps it (`World::hits`) without stopping it.
    pub sensor: bool,
    /// Bodies of the same family (not 0) don't meet each other.
    pub family: u32,
    pub asleep: bool,
    still: f64,
    prev_pos: V3,
    prev_rot: Quat,
    /// Its turning as a matrix, now and at the small step's start.
    m: M3,
    prev_m: M3,
    /// The same all round (a ball): no wobble to work out.
    even: bool,
    /// What its spin gains over a small step from wobbling (added once the small step's
    /// spin has been taken from how far it turned).
    carry: V3,
}

impl Body {
    fn with(shape: Shape, mass: f64, inertia: M3, origin: V3) -> Body {
        let inv = if mass > 0.0 { inverse(&inertia) } else { None };
        let even = matches!(shape, Shape::Ball(_));
        Body {
            shape,
            pos: ZERO,
            rot: LEVEL,
            vel: ZERO,
            spin: ZERO,
            inv_mass: if mass > 0.0 { 1.0 / mass } else { 0.0 },
            inertia,
            inv_inertia: inv.unwrap_or([[0.0; 3]; 3]),
            origin,
            grip: 0.6,
            slide: 0.4,
            bounce: 0.1,
            roll: 0.0,
            tag: 0,
            kinematic: false,
            off: false,
            sensor: false,
            family: 0,
            asleep: false,
            still: 0.0,
            prev_pos: ZERO,
            prev_rot: LEVEL,
            m: SAME,
            prev_m: SAME,
            even,
            carry: ZERO,
        }
    }

    /// A ball of radius `r`.
    pub fn ball(r: f64, density: f64) -> Body {
        let m = density * 4.0 / 3.0 * core::f64::consts::PI * r * r * r;
        let i = 0.4 * m * r * r;
        Body::with(Shape::Ball(r), m, [[i, 0.0, 0.0], [0.0, i, 0.0], [0.0, 0.0, i]], ZERO)
    }

    /// A box of this size (whole width, depth and height).
    pub fn block(size: V3, density: f64) -> Body {
        Body::hull(Hull::block(size), density)
    }

    /// A convex solid. It's moved so that the middle of its mass is the body's place;
    /// `origin` says where its own origin went.
    pub fn hull(mut hull: Hull, density: f64) -> Body {
        let (vol, com, i) = hull.mass_props();
        hull.shift(mul(com, -1.0));
        let mut inertia = i;
        for row in inertia.iter_mut() {
            for v in row.iter_mut() {
                *v *= density;
            }
        }
        Body::with(Shape::Hull(hull), vol * density, inertia, mul(com, -1.0))
    }

    /// A body of whatever these points are: a ball if they lie on one, a slab if they're
    /// flat, their convex hull otherwise (and the box round them if no hull can be made).
    /// None if there's nothing to go by.
    pub fn solid(points: &[V3], density: f64) -> Option<Body> {
        if points.is_empty() || points.iter().flatten().any(|c| !c.is_finite()) {
            return None;
        }
        let (lo, hi) = box_of(points);
        let mid = mul(add(lo, hi), 0.5);
        let size = sub(hi, lo);
        let extent = size[0].max(size[1]).max(size[2]);
        if !(extent > 0.0) {
            return None;
        }
        // A ball: every point as far from the middle, and points every way out.
        if points.len() >= 12 {
            let far = points.iter().map(|&p| len(sub(p, mid))).fold(0.0, f64::max);
            let near = points.iter().map(|&p| len(sub(p, mid))).fold(f64::MAX, f64::min);
            if far - near < 0.02 * far {
                let covered = spread(20).iter().all(|&d| points.iter().any(|&p| dot(d, sub(p, mid)) > 0.95 * far));
                if covered {
                    let mut b = Body::ball(far, density);
                    b.origin = mul(mid, -1.0);
                    return Some(b);
                }
            }
        }
        if let Some(h) = Hull::build(points) {
            return Some(Body::hull(h, density));
        }
        // Flat: a slab a fiftieth as thick as it's wide.
        let p0 = points[0];
        let p1 = points.iter().copied().fold(p0, |best, p| if len(sub(p, p0)) > len(sub(best, p0)) { p } else { best });
        let along = unit(sub(p1, p0));
        let off = |p: V3| sub(sub(p, p0), mul(along, dot(sub(p, p0), along)));
        let p2 = points.iter().copied().fold(p0, |best, p| if len(off(p)) > len(off(best)) { p } else { best });
        let n = unit(cross(sub(p1, p0), sub(p2, p0)));
        if len(off(p2)) > 1e-3 * extent && points.iter().all(|&p| dot(n, sub(p, p0)).abs() <= 1e-3 * extent) {
            let t = 0.01 * extent;
            let slab: Vec<V3> = points.iter().flat_map(|&p| [add(p, mul(n, t)), sub(p, mul(n, t))]).collect();
            if let Some(h) = Hull::build(&slab) {
                return Some(Body::hull(h, density));
            }
        }
        // A hull through fewer points, or the box round them.
        if let Some(h) = Hull::through(points, 0, 20) {
            return Some(Body::hull(h, density));
        }
        let mut h = Hull::block(core::array::from_fn(|k| size[k].max(0.02 * extent)));
        h.shift(mid);
        Some(Body::hull(h, density))
    }

    /// The ground: everything under the flat surface through its place that faces `up`.
    pub fn floor(up: V3) -> Body {
        let mut b = Body::with(Shape::Floor, 0.0, [[0.0; 3]; 3], ZERO);
        b.rot = facing(up);
        b.m = q_matrix(b.rot);
        b
    }

    /// Not moved by anything: the ground, a wall.
    pub fn fixed(mut self) -> Body {
        self.inv_mass = 0.0;
        self.inv_inertia = [[0.0; 3]; 3];
        self
    }

    /// Moved by the program: it goes where its `vel` and `spin` take it and pushes what it
    /// meets.
    pub fn kinematic(mut self) -> Body {
        self.kinematic = true;
        self.fixed()
    }

    pub fn sensor(mut self) -> Body {
        self.sensor = true;
        self
    }

    /// With the middle of its mass here.
    pub fn at(mut self, pos: V3) -> Body {
        self.pos = pos;
        self
    }

    pub fn turned(mut self, rot: Quat) -> Body {
        self.rot = q_unit(rot);
        self.m = q_matrix(self.rot);
        self
    }

    pub fn moving(mut self, vel: V3, spin: V3) -> Body {
        self.vel = vel;
        self.spin = spin;
        self
    }

    pub fn tagged(mut self, tag: u32) -> Body {
        self.tag = tag;
        self
    }

    /// Friction (the same holding and sliding unless set apart afterwards) and bounce.
    pub fn surface(mut self, friction: f64, bounce: f64) -> Body {
        self.grip = friction;
        self.slide = friction;
        self.bounce = bounce;
        self
    }

    pub fn rolling(mut self, roll: f64) -> Body {
        self.roll = roll;
        self
    }

    /// Whether forces move it.
    pub fn moves(&self) -> bool {
        self.inv_mass > 0.0
    }

    pub fn mass(&self) -> f64 {
        if self.inv_mass > 0.0 {
            1.0 / self.inv_mass
        } else {
            0.0
        }
    }

    /// A point of its own frame, in the world.
    pub fn world(&self, local: V3) -> V3 {
        add(self.pos, mv(&self.m, local))
    }

    /// A point of the world, in its own frame.
    pub fn local(&self, p: V3) -> V3 {
        mtv(&self.m, sub(p, self.pos))
    }

    /// Put so that its shape's own origin is at `origin`, turned by `rot`; it's still.
    pub fn put(&mut self, origin: V3, rot: Quat) {
        self.rot = q_unit(rot);
        self.m = q_matrix(self.rot);
        self.pos = sub(origin, mv(&self.m, self.origin));
        self.prev_pos = self.pos;
        self.prev_rot = self.rot;
        self.prev_m = self.m;
    }

    /// Where its shape's own origin is, and how it's turned.
    pub fn frame(&self) -> (V3, Quat) {
        (self.world(self.origin), self.rot)
    }

    /// Its turning as a matrix.
    pub fn matrix(&self) -> M3 {
        self.m
    }

    /// The moments of inertia about the middle of its mass, in its own frame.
    pub fn inertia(&self) -> M3 {
        self.inertia
    }

    /// The momentum of its turning (about the middle of its mass, in the world).
    pub fn spin_momentum(&self) -> V3 {
        mv(&self.m, mv(&self.inertia, mtv(&self.m, self.spin)))
    }

    /// 1/inertia, in the world, times `v`.
    #[inline]
    fn inv_i(&self, v: V3) -> V3 {
        if self.even {
            return mul(v, self.inv_inertia[0][0]);
        }
        mv(&self.m, mv(&self.inv_inertia, mtv(&self.m, v)))
    }

    /// 1/mass as felt at arm `r` along `n`.
    fn w(&self, r: V3, n: V3) -> f64 {
        self.feel(r, n).0
    }

    /// 1/mass as felt at arm `r` along `n`, and the turning a unit push there gives (so the
    /// push that follows needn't work it out again).
    #[inline]
    fn feel(&self, r: V3, n: V3) -> (f64, V3) {
        let rn = cross(r, n);
        let turn = self.inv_i(rn);
        (self.inv_mass + dot(rn, turn), turn)
    }

    /// A push of `size` along `n` on its velocity, where `turn` is what `feel` gave.
    #[inline]
    fn kick_along(&mut self, n: V3, turn: V3, size: f64) {
        self.vel = add(self.vel, mul(n, size * self.inv_mass));
        self.spin = add(self.spin, mul(turn, size));
    }

    /// Moved by a push `p` at arm `r` (positions).
    fn push(&mut self, r: V3, p: V3) {
        self.pos = add(self.pos, mul(p, self.inv_mass));
        self.rot = nudged(self.rot, self.inv_i(cross(r, p)));
        self.m = q_matrix(self.rot);
    }

    /// The same for velocities.
    fn kick(&mut self, r: V3, p: V3) {
        self.vel = add(self.vel, mul(p, self.inv_mass));
        self.spin = add(self.spin, self.inv_i(cross(r, p)));
    }

    fn point_vel(&self, r: V3) -> V3 {
        add(self.vel, cross(self.spin, r))
    }

    fn travel(&self, dt: f64) -> f64 {
        (len(self.vel) + len(self.spin) * self.shape.reach()) * dt
    }

    /// The box round it, `m` bigger all round.
    fn bounds(&self, m: f64) -> (V3, V3) {
        match &self.shape {
            Shape::Ball(r) => (sub(self.pos, [r + m; 3]), add(self.pos, [r + m; 3])),
            Shape::Hull(h) => {
                let c = self.world(h.centre);
                let e: V3 = core::array::from_fn(|k| self.m[k][0].abs() * h.half[0] + self.m[k][1].abs() * h.half[1] + self.m[k][2].abs() * h.half[2] + m);
                (sub(c, e), add(c, e))
            }
            Shape::Floor => ([f64::MIN; 3], [f64::MAX; 3]),
        }
    }

    /// The way a floor faces.
    fn up(&self) -> V3 {
        [self.m[0][2], self.m[1][2], self.m[2][2]]
    }

    /// Turned on by the time `h` as its spin takes it. A body that isn't the same all round
    /// wobbles as it turns (Euler's equations): its turning's momentum L stays as it is while
    /// its spin changes with the way it faces. Stepped by Buss's second-order method: turned
    /// by the spin half a step on, and the spin afterwards is what gives the same L the new
    /// way round (so L is kept exactly, however long it tumbles). The difference between
    /// that and the spin it turned by is kept in `carry`.
    fn turn_on(&mut self, h: f64) {
        self.carry = ZERO;
        if self.spin == ZERO {
            return;
        }
        if self.even || self.inv_mass == 0.0 {
            self.rot = turned_by(self.rot, mul(self.spin, h));
            self.m = q_matrix(self.rot);
            return;
        }
        let l = mv(&self.m, mv(&self.inertia, mtv(&self.m, self.spin)));
        let rate = self.inv_i(cross(l, self.spin));
        let mid = add(self.spin, mul(rate, 0.5 * h));
        self.rot = turned_by(self.rot, mul(mid, h));
        self.m = q_matrix(self.rot);
        self.carry = sub(self.inv_i(l), mid);
        self.spin = mid;
    }
}

// ---- joints ---------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Link {
    /// The two points kept together (a ball joint).
    Pin,
    /// Kept this far apart.
    Rod(f64),
    /// Never further apart than this.
    Rope(f64),
}

#[derive(Clone, Copy, Debug)]
pub struct Joint {
    pub link: Link,
    pub a: usize,
    /// The other body, or a point of the world.
    pub b: Option<usize>,
    /// Where on each (their own frames; the world's for no body).
    pub at_a: V3,
    pub at_b: V3,
    /// Softness (0: stiff).
    pub soft: f64,
    lambda: f64,
}

impl Joint {
    pub fn new(link: Link, a: usize, at_a: V3, b: Option<usize>, at_b: V3) -> Joint {
        Joint { link, a, b, at_a, at_b, soft: 0.0, lambda: 0.0 }
    }

    pub fn soft(mut self, compliance: f64) -> Joint {
        self.soft = compliance;
        self
    }
}

// ---- the world ------------------------------------------------------------------------------------

/// A point where two bodies touch, kept on both (each in its own frame) through the step.
#[derive(Clone, Copy, Debug)]
struct Contact {
    a: usize,
    b: usize,
    /// The normal from `a` to `b`, in `a`'s frame.
    normal: V3,
    on_a: V3,
    on_b: V3,
    grip: f64,
    slide: f64,
    bounce: f64,
    roll: f64,
    /// Found afresh each small step (a ball is one of the two), looking this far ahead; not
    /// touching this small step; only reported.
    live: bool,
    look: f64,
    apart: bool,
    sensor: bool,
    /// This small step: the push that moved them apart (mass times length), and how fast
    /// they were meeting.
    lambda_n: f64,
    meet: f64,
    /// The push into each other over the last small step (mass times speed): what friction
    /// in the next goes by.
    pressed: f64,
    touched: bool,
    hit_speed: f64,
    hit_push: f64,
}

/// A touching pair's system, worked out once a small step: how a push at one point moves
/// the others along the normal, and the turning each gives.
#[derive(Clone, Copy)]
struct Block {
    kk: [[f64; 4]; 4],
    ia: [V3; 4],
    ib: [V3; 4],
    valid: bool,
}

/// Two bodies met during the last step.
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub a: usize,
    pub b: usize,
    /// From `a` to `b`, and where (in the world, at the step's end).
    pub normal: V3,
    pub point: V3,
    /// How fast they came together, and the push between them in all (mass times speed).
    pub speed: f64,
    pub push: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub pairs: usize,
    pub contacts: usize,
    pub awake: usize,
}

/// How two bodies' surfaces combine: (grip, slide, bounce).
pub fn usual_mix(a: &Body, b: &Body) -> (f64, f64, f64) {
    (libm::sqrt(a.grip * b.grip), libm::sqrt(a.slide * b.slide), a.bounce.max(b.bounce))
}

/// Room to work in, kept between pairs.
#[derive(Default)]
struct Scratch {
    pts: Vec<V3>,
    normals: Vec<V3>,
    poly: Vec<V3>,
    tmp: Vec<V3>,
    cand: Vec<(V3, f64)>,
}

pub struct World {
    pub bodies: Vec<Body>,
    pub joints: Vec<Joint>,
    pub gravity: V3,
    /// Small steps a step, and passes over the contacts in each.
    pub substeps: usize,
    pub passes: usize,
    /// How far ahead contacts are looked for.
    pub margin: f64,
    /// The fastest anything may go, and the fastest two things that overlap are moved apart
    /// (so what starts inside something else, or was caught by a contact that no longer
    /// fits, comes out gently instead of being shot out).
    pub max_speed: f64,
    pub max_push: f64,
    /// Still things fall asleep (slower than this, and turning slower than `sleep_spin`,
    /// for half a second).
    pub sleeps: bool,
    pub sleep_speed: f64,
    pub sleep_spin: f64,
    /// How many of the world's units make a metre.
    unit: f64,
    pub mix: fn(&Body, &Body) -> (f64, f64, f64),
    /// What met during the last step.
    pub hits: Vec<Hit>,
    contacts: Vec<Contact>,
    /// Each touching pair's contacts: (first, how many: up to four).
    manifolds: Vec<(usize, usize)>,
    order: Vec<usize>,
    flip: bool,
    blocks: Vec<Block>,
    /// Each pair that touched at the end of the last step, and how hard (sorted).
    last: Vec<(usize, usize, f64)>,
    scratch: Scratch,
    pub stats: Stats,
}

impl World {
    /// A world in metres.
    pub fn new(gravity: V3) -> World {
        World::with_unit(gravity, 1.0)
    }

    /// A world whose unit of length isn't the metre: `unit` of them make a metre.
    pub fn with_unit(gravity: V3, unit: f64) -> World {
        World {
            bodies: Vec::new(),
            joints: Vec::new(),
            gravity,
            substeps: 24,
            passes: 1,
            margin: 0.02 * unit,
            max_speed: 60.0 * unit,
            max_push: 3.0 * unit,
            sleeps: true,
            sleep_speed: 0.05 * unit,
            sleep_spin: 0.05,
            unit,
            mix: usual_mix,
            hits: Vec::new(),
            contacts: Vec::new(),
            manifolds: Vec::new(),
            order: Vec::new(),
            flip: false,
            blocks: Vec::new(),
            last: Vec::new(),
            scratch: Scratch::default(),
            stats: Stats::default(),
        }
    }

    pub fn add(&mut self, mut b: Body) -> usize {
        b.rot = q_unit(b.rot);
        b.m = q_matrix(b.rot);
        b.prev_pos = b.pos;
        b.prev_rot = b.rot;
        b.prev_m = b.m;
        self.bodies.push(b);
        self.bodies.len() - 1
    }

    /// A body taken out (those after it move down one; its joints go with it).
    pub fn remove(&mut self, i: usize) {
        if i >= self.bodies.len() {
            return;
        }
        self.bodies.remove(i);
        self.joints.retain(|j| j.a != i && j.b != Some(i));
        for j in self.joints.iter_mut() {
            if j.a > i {
                j.a -= 1;
            }
            if let Some(b) = j.b.as_mut() {
                if *b > i {
                    *b -= 1;
                }
            }
        }
        self.order.clear();
        self.last.clear();
    }

    pub fn join(&mut self, j: Joint) -> usize {
        self.joints.push(j);
        self.joints.len() - 1
    }

    pub fn wake(&mut self, i: usize) {
        if let Some(b) = self.bodies.get_mut(i) {
            b.asleep = false;
            b.still = 0.0;
        }
    }

    /// Everything awake again (after the program has moved things about).
    pub fn wake_all(&mut self) {
        for b in self.bodies.iter_mut() {
            b.asleep = false;
            b.still = 0.0;
        }
    }

    /// The energy of everything that moves: of its going, its turning and its height.
    pub fn energy(&self) -> f64 {
        self.bodies
            .iter()
            .filter(|b| b.moves())
            .map(|b| {
                let m = b.mass();
                0.5 * m * dot(b.vel, b.vel) + 0.5 * dot(b.spin, b.spin_momentum()) - m * dot(self.gravity, b.pos)
            })
            .sum()
    }

    pub fn momentum(&self) -> V3 {
        self.bodies.iter().filter(|b| b.moves()).fold(ZERO, |s, b| add(s, mul(b.vel, b.mass())))
    }

    /// The time moves on by `dt`.
    pub fn step(&mut self, dt: f64) {
        self.hits.clear();
        if dt <= 0.0 {
            return;
        }
        self.find_contacts(dt);
        let n = self.substeps.max(1);
        let h = dt / n as f64;
        for j in self.joints.iter_mut() {
            j.lambda = 0.0;
        }
        for _ in 0..n {
            self.substep(h);
        }
        self.report();
        self.settle(dt);
    }

    fn groups(&self) -> Vec<usize> {
        let moves = |i: usize| self.bodies[i].moves();
        let contacts = self.contacts.iter().filter(|c| !c.sensor).map(|c| (c.a, c.b));
        let joints = self.joints.iter().filter_map(|j| j.b.map(|b| (j.a, b)));
        islands(self.bodies.len(), contacts.chain(joints).filter(|&(a, b)| moves(a) && moves(b)))
    }

    fn active(&self, i: usize) -> bool {
        let b = &self.bodies[i];
        b.moves() && !b.asleep && !b.off
    }

    /// The pairs whose boxes overlap (sorted along x), and where they touch.
    fn find_contacts(&mut self, dt: f64) {
        self.last.clear();
        for &(first, count) in &self.manifolds {
            let c = &self.contacts[first];
            let pressed: f64 = self.contacts[first..first + count].iter().map(|c| c.pressed).sum();
            if pressed > 0.0 {
                self.last.push((c.a, c.b, pressed));
            }
        }
        self.last.sort_unstable_by(|x, y| (x.0, x.1).cmp(&(y.0, y.1)));
        self.contacts.clear();
        self.manifolds.clear();
        let n = self.bodies.len();
        let bounds: Vec<(V3, V3)> = self.bodies.iter().map(|b| b.bounds(self.margin + b.travel(dt))).collect();
        if self.order.len() != n {
            self.order = (0..n).collect();
        }
        let ord = &mut self.order;
        for i in 1..ord.len() {
            let mut k = i;
            while k > 0 && bounds[ord[k - 1]].0[0] > bounds[ord[k]].0[0] {
                ord.swap(k - 1, k);
                k -= 1;
            }
        }
        let mut pinned: Vec<(usize, usize)> = self.joints.iter().filter(|j| j.link == Link::Pin).filter_map(|j| j.b.map(|b| (j.a.min(b), j.a.max(b)))).collect();
        pinned.sort_unstable();
        let mut cand: Vec<(usize, usize)> = Vec::new();
        for x in 0..n {
            let i = self.order[x];
            if self.bodies[i].off {
                continue;
            }
            for &j in &self.order[x + 1..] {
                if bounds[j].0[0] > bounds[i].1[0] {
                    break;
                }
                if self.bodies[j].off || bounds[j].0[1] > bounds[i].1[1] || bounds[i].0[1] > bounds[j].1[1] || bounds[j].0[2] > bounds[i].1[2] || bounds[i].0[2] > bounds[j].1[2] {
                    continue;
                }
                let (a, b) = (&self.bodies[i], &self.bodies[j]);
                if !(a.moves() || b.moves()) || (a.family != 0 && a.family == b.family) {
                    continue;
                }
                if !pinned.is_empty() && pinned.binary_search(&(i.min(j), i.max(j))).is_ok() {
                    continue;
                }
                cand.push((i.min(j), i.max(j)));
            }
        }
        // A sleeping group next to something awake and moving wakes, all of it, before
        // anything is pushed.
        {
            let moves = |i: usize| self.bodies[i].moves();
            let joints = self.joints.iter().filter_map(|j| j.b.map(|b| (j.a, b)));
            let group = islands(n, cand.iter().copied().chain(joints).filter(|&(a, b)| moves(a) && moves(b)));
            let mut stirred = vec![false; n];
            for i in 0..n {
                if self.active(i) && self.bodies[i].still == 0.0 {
                    stirred[group[i]] = true;
                }
            }
            let driven = |b: &Body| b.kinematic && (b.vel != ZERO || b.spin != ZERO);
            for &(i, j) in &cand {
                if driven(&self.bodies[i]) {
                    stirred[group[j]] = true;
                }
                if driven(&self.bodies[j]) {
                    stirred[group[i]] = true;
                }
            }
            for i in 0..n {
                if self.bodies[i].asleep && stirred[group[i]] {
                    self.wake(i);
                }
            }
        }
        let mut scratch = core::mem::take(&mut self.scratch);
        let mut pairs = 0;
        for (i, j) in cand {
            if !(self.active(i) || self.active(j)) {
                continue;
            }
            let (a, b) = (&self.bodies[i], &self.bodies[j]);
            pairs += 1;
            let look = self.margin + a.travel(dt) + b.travel(dt);
            let found = collide(a, b, look, 0.25 * self.margin, &mut scratch);
            if found.count == 0 {
                continue;
            }
            let (grip, slide, bounce) = (self.mix)(a, b);
            // (What pressed them together at the end of the last step, shared out, so that
            // friction holds from this step's first moment.)
            let seed = match self.last.binary_search_by(|x| (x.0, x.1).cmp(&(i, j))) {
                Ok(k) => self.last[k].2 / found.count as f64,
                Err(_) => 0.0,
            };
            let live = matches!(a.shape, Shape::Ball(_)) || matches!(b.shape, Shape::Ball(_));
            self.manifolds.push((self.contacts.len(), found.count));
            for t in &found.t[..found.count] {
                self.contacts.push(Contact {
                    a: i,
                    b: j,
                    normal: mtv(&a.m, t.n),
                    on_a: a.local(t.pa),
                    on_b: b.local(t.pb),
                    grip,
                    slide,
                    bounce,
                    roll: a.roll.max(b.roll),
                    live,
                    look,
                    apart: false,
                    sensor: a.sensor || b.sensor,
                    lambda_n: 0.0,
                    meet: 0.0,
                    pressed: seed,
                    touched: false,
                    hit_speed: 0.0,
                    hit_push: 0.0,
                });
            }
        }
        self.scratch = scratch;
        self.stats.pairs = pairs;
        self.stats.contacts = self.contacts.len();
    }

    fn substep(&mut self, h: f64) {
        let g = self.gravity;
        for b in self.bodies.iter_mut() {
            b.prev_pos = b.pos;
            b.prev_rot = b.rot;
            b.prev_m = b.m;
            if b.moves() && !b.asleep && !b.off {
                b.vel = add(b.vel, mul(g, h));
            }
        }
        for b in self.blocks.iter_mut() {
            b.valid = false;
        }
        self.blocks.resize(self.manifolds.len(), Block { kk: [[0.0; 4]; 4], ia: [ZERO; 4], ib: [ZERO; 4], valid: false });
        // Friction, on the velocities, before anything moves: what gravity has just added
        // along a surface is taken off again while it's within what the surface can hold.
        self.flip = false;
        self.friction(h);
        for b in self.bodies.iter_mut() {
            if b.off {
                continue;
            }
            if (b.moves() && !b.asleep) || b.kinematic {
                b.pos = add(b.pos, mul(b.vel, h));
                b.turn_on(h);
            }
        }
        // Where a ball touches now.
        let mut scratch = core::mem::take(&mut self.scratch);
        for m in 0..self.manifolds.len() {
            let first = self.manifolds[m].0;
            let c = self.contacts[first];
            if !c.live {
                continue;
            }
            let (a, b) = (&self.bodies[c.a], &self.bodies[c.b]);
            let found = collide(a, b, c.look, 0.25 * self.margin, &mut scratch);
            let ct = &mut self.contacts[first];
            if found.count > 0 {
                let t = found.t[0];
                ct.normal = mtv(&a.m, t.n);
                ct.on_a = a.local(t.pa);
                ct.on_b = b.local(t.pb);
                ct.apart = false;
            } else {
                ct.apart = true;
            }
            self.blocks[m].valid = false;
        }
        self.scratch = scratch;
        // How fast each contact's points are meeting (for bounce), before they're pushed.
        for k in 0..self.contacts.len() {
            let c = self.contacts[k];
            let (a, b) = (&self.bodies[c.a], &self.bodies[c.b]);
            let n = mv(&a.m, c.normal);
            let (ra, rb) = (mv(&a.m, c.on_a), mv(&b.m, c.on_b));
            let v = sub(b.point_vel(rb), a.point_vel(ra));
            let ct = &mut self.contacts[k];
            ct.meet = dot(v, n);
            ct.lambda_n = 0.0;
        }
        // Then the positions: what overlaps is moved apart, what's joined together.
        // (The pairs are gone through backwards, then forwards, and so on: the same way
        // every small step. Going the other way round in alternate small steps leaves each
        // a little differently short of the answer, and a stack trembles and creeps.)
        for pass in 0..self.passes.max(1) {
            self.flip = pass % 2 == 0;
            self.solve_contacts(h);
            self.solve_joints(h);
        }
        // Velocities from how far they moved and turned (and what wobbling adds).
        for b in self.bodies.iter_mut() {
            if b.moves() && !b.asleep && !b.off {
                b.vel = mul(sub(b.pos, b.prev_pos), 1.0 / h);
                b.spin = add(spin_between(b.prev_rot, b.rot, h), b.carry);
                let v = len(b.vel);
                if v > self.max_speed {
                    b.vel = mul(b.vel, self.max_speed / v);
                }
            }
        }
        self.solve_velocities(h);
    }

    fn two(&mut self, i: usize, j: usize) -> (&mut Body, &mut Body) {
        if i < j {
            let (x, y) = self.bodies.split_at_mut(j);
            (&mut x[i], &mut y[0])
        } else {
            let (x, y) = self.bodies.split_at_mut(i);
            (&mut y[0], &mut x[j])
        }
    }

    /// A pair's system along its normal (how a push at one point moves the others, and the
    /// turning each gives), worked out once a small step.
    fn block(&mut self, mi: usize, n: V3, ra: &[V3; 4], rb: &[V3; 4]) -> Block {
        if self.blocks[mi].valid {
            return self.blocks[mi];
        }
        let (first, count) = self.manifolds[mi];
        let c = self.contacts[first];
        let (a, b) = (&self.bodies[c.a], &self.bodies[c.b]);
        let (wa_on, wb_on) = (a.moves() && !a.asleep, b.moves() && !b.asleep);
        let lin = if wa_on { a.inv_mass } else { 0.0 } + if wb_on { b.inv_mass } else { 0.0 };
        let mut block = Block { kk: [[0.0; 4]; 4], ia: [ZERO; 4], ib: [ZERO; 4], valid: true };
        let mut ca = [ZERO; 4];
        let mut cb = [ZERO; 4];
        for k in 0..count {
            ca[k] = cross(ra[k], n);
            cb[k] = cross(rb[k], n);
            block.ia[k] = if wa_on { a.inv_i(ca[k]) } else { ZERO };
            block.ib[k] = if wb_on { b.inv_i(cb[k]) } else { ZERO };
        }
        for i in 0..count {
            for j in i..count {
                let v = lin + dot(ca[i], block.ia[j]) + dot(cb[i], block.ib[j]);
                block.kk[i][j] = v;
                block.kk[j][i] = v;
            }
        }
        self.blocks[mi] = block;
        block
    }

    /// Coulomb's friction, on the velocities: the slip along the surface is stopped if that
    /// takes no more than `grip` times the push into the surface (as it was over the last
    /// small step), and opposed by `slide` times it otherwise.
    ///
    /// Where a pair touches at one or two points (a ball, an edge), at each point. Where
    /// they rest face to face (three or four points), for the pair as a whole: two pushes
    /// along the surface at the middle of the points and a twist about the normal, together
    /// with the change they make to the pushes along the normal. (Friction at a box's base
    /// would tip it, and its weight shifting towards one side is what stops that: left out,
    /// a box held on a slope creeps as it's tipped and righted over and over. The pushes
    /// along the normal can ease only as far as they pressed, so what should tip over still
    /// does.) The seven depend on each other; the answer is found by going round them
    /// (projected Gauss-Seidel) and given at once.
    fn friction(&mut self, h: f64) {
        let lively = 2.0 * len(self.gravity) * h * self.substeps.max(1) as f64;
        let pairs = self.manifolds.len();
        for step in 0..pairs {
            let mi = if self.flip { pairs - 1 - step } else { step };
            let (first, count) = self.manifolds[mi];
            let c = self.contacts[first];
            if c.sensor || c.apart {
                continue;
            }
            let (a, b) = (&self.bodies[c.a], &self.bodies[c.b]);
            let (wa_on, wb_on) = (a.moves() && !a.asleep, b.moves() && !b.asleep);
            if !(wa_on || wb_on) {
                continue;
            }
            let n = mv(&a.m, c.normal);
            let mut pressed = [0.0f64; 4];
            let mut ra = [ZERO; 4];
            let mut rb = [ZERO; 4];
            let mut held = 0.0;
            for k in 0..count {
                let ck = &self.contacts[first + k];
                pressed[k] = ck.pressed;
                held += ck.pressed;
                ra[k] = mv(&a.m, ck.on_a);
                rb[k] = mv(&b.m, ck.on_b);
            }
            if held <= 0.0 {
                continue;
            }
            // (Face to face and slow: slipping no faster than gravity adds in a couple of
            // steps. Anything livelier is dealt with point by point.)
            let lin_w = if wa_on { a.inv_mass } else { 0.0 } + if wb_on { b.inv_mass } else { 0.0 };
            let mut settled = false;
            if count >= 3 && c.grip > 0.0 && lin_w > 0.0 {
                let inv_n = 1.0 / count as f64;
                let (mut ca, mut cb) = (ZERO, ZERO);
                for k in 0..count {
                    ca = add(ca, mul(ra[k], inv_n));
                    cb = add(cb, mul(rb[k], inv_n));
                }
                let vc = sub(b.point_vel(cb), a.point_vel(ca));
                let vt = sub(vc, mul(n, dot(vc, n)));
                let twisting = dot(sub(b.spin, a.spin), n);
                let reach = (0..count).map(|k| len(sub(ra[k], ca))).fold(0.0, f64::max);
                let slipping = len(vt) + twisting.abs() * reach;
                settled = slipping <= lively;
                // (Nothing slipping, to a tenth of a micrometre a second: nothing to do.)
                if settled && slipping > 1e-7 * self.unit {
                    let (t1, t2) = basis(n);
                    let mut lin = [ZERO; 7];
                    let mut ang_a = [ZERO; 7];
                    let mut ang_b = [ZERO; 7];
                    let mut want = [0.0f64; 7];
                    let mut arm = [0.0f64; 4];
                    for k in 0..count {
                        lin[k] = n;
                        ang_a[k] = cross(ra[k], n);
                        ang_b[k] = cross(rb[k], n);
                        arm[k] = len(sub(ra[k], ca));
                    }
                    for (i, t) in [t1, t2].into_iter().enumerate() {
                        lin[count + i] = t;
                        ang_a[count + i] = cross(ca, t);
                        ang_b[count + i] = cross(cb, t);
                        want[count + i] = -dot(vt, t);
                    }
                    ang_a[count + 2] = n;
                    ang_b[count + 2] = n;
                    want[count + 2] = -twisting;
                    let rows = count + 3;
                    let block = self.block(mi, n, &ra, &rb);
                    let (a, b) = (&self.bodies[c.a], &self.bodies[c.b]);
                    let mut ia = [ZERO; 7];
                    let mut ib = [ZERO; 7];
                    for r in 0..rows {
                        if r < count {
                            ia[r] = block.ia[r];
                            ib[r] = block.ib[r];
                        } else {
                            if wa_on {
                                ia[r] = a.inv_i(ang_a[r]);
                            }
                            if wb_on {
                                ib[r] = b.inv_i(ang_b[r]);
                            }
                        }
                    }
                    let mut kk = [[0.0f64; 7]; 7];
                    for r in 0..rows {
                        for q in r..rows {
                            let v = if r < count && q < count { block.kk[r][q] } else { lin_w * dot(lin[r], lin[q]) + dot(ang_a[r], ia[q]) + dot(ang_b[r], ib[q]) };
                            kk[r][q] = v;
                            kk[q][r] = v;
                        }
                    }
                    let inv: [f64; 7] = core::array::from_fn(|r| if kk[r][r] > 1e-300 { 1.0 / kk[r][r] } else { 0.0 });
                    let mut x = [0.0f64; 7];
                    let left = |x: &[f64; 7], r: usize| -> f64 {
                        let mut v = want[r];
                        for q in 0..rows {
                            v -= kk[r][q] * x[q];
                        }
                        v
                    };
                    let s = count;
                    for _ in 0..8 {
                        x[s] += left(&x, s) * inv[s];
                        x[s + 1] += left(&x, s + 1) * inv[s + 1];
                        let now: f64 = (0..count).map(|k| pressed[k] + x[k]).sum();
                        let f = libm::hypot(x[s], x[s + 1]);
                        if f > c.grip * now {
                            let k = if f > 0.0 { c.slide * now / f } else { 0.0 };
                            x[s] *= k;
                            x[s + 1] *= k;
                        }
                        let hold: f64 = (0..count).map(|k| (pressed[k] + x[k]) * arm[k]).sum();
                        let mut tw = x[s + 2] + left(&x, s + 2) * inv[s + 2];
                        if tw.abs() > c.grip * hold {
                            tw = tw.signum() * c.slide * hold;
                        }
                        x[s + 2] = tw;
                        // The pushes along the normal change so that the points close no
                        // faster or slower than before; none can ease more than it pressed.
                        let mut change = 0.0f64;
                        for r in 0..count {
                            // (Nor press harder than all of them did together.)
                            let new = (x[r] + left(&x, r) * inv[r]).clamp(-pressed[r], held - pressed[r]);
                            change = change.max((new - x[r]).abs());
                            x[r] = new;
                        }
                        if change < 1e-6 * held {
                            break;
                        }
                    }
                    let (mut push, mut ta, mut tb) = (ZERO, ZERO, ZERO);
                    for r in 0..rows {
                        push = add(push, mul(lin[r], x[r]));
                        ta = add(ta, mul(ia[r], x[r]));
                        tb = add(tb, mul(ib[r], x[r]));
                    }
                    let (a, b) = self.two(c.a, c.b);
                    if wa_on {
                        a.vel = sub(a.vel, mul(push, a.inv_mass));
                        a.spin = sub(a.spin, ta);
                    }
                    if wb_on {
                        b.vel = add(b.vel, mul(push, b.inv_mass));
                        b.spin = add(b.spin, tb);
                    }
                }
            }
            if !settled && (c.grip > 0.0 || c.slide > 0.0) {
                for k in 0..count {
                    if pressed[k] <= 0.0 {
                        continue;
                    }
                    let (a, b) = self.two(c.a, c.b);
                    let v = sub(b.point_vel(rb[k]), a.point_vel(ra[k]));
                    let vt = sub(v, mul(n, dot(v, n)));
                    let speed = len(vt);
                    if speed <= 1e-12 {
                        continue;
                    }
                    let t = mul(vt, 1.0 / speed);
                    let (wa, ta) = if wa_on { a.feel(ra[k], t) } else { (0.0, ZERO) };
                    let (wb, tb) = if wb_on { b.feel(rb[k], t) } else { (0.0, ZERO) };
                    if wa + wb > 0.0 {
                        let stop = speed / (wa + wb);
                        let size = if stop <= c.grip * pressed[k] { stop } else { (c.slide * pressed[k]).min(stop) };
                        if wa_on {
                            a.kick_along(t, ta, size);
                        }
                        if wb_on {
                            b.kick_along(t, tb, -size);
                        }
                    }
                }
            }
            // Rolling and spinning: a twist against the turning of one on the other.
            if c.roll > 0.0 {
                let (a, b) = self.two(c.a, c.b);
                let turning = sub(b.spin, a.spin);
                let rate = len(turning);
                if rate > 1e-12 {
                    let dir = mul(turning, 1.0 / rate);
                    let wr = if wa_on { dot(dir, a.inv_i(dir)) } else { 0.0 } + if wb_on { dot(dir, b.inv_i(dir)) } else { 0.0 };
                    if wr > 0.0 {
                        let twist = mul(dir, (c.roll * held).min(rate / wr));
                        if wa_on {
                            a.spin = add(a.spin, a.inv_i(twist));
                        }
                        if wb_on {
                            b.spin = sub(b.spin, b.inv_i(twist));
                        }
                    }
                }
            }
        }
    }

    /// What overlaps is moved apart along its normal, all of a pair's points at once (a
    /// push at one point moves the others; the pushes that leave none overlapping and none
    /// pulling are found by going round them, then given together), so a box lands flat
    /// instead of rocking from corner to corner.
    fn solve_contacts(&mut self, h: f64) {
        let most = self.max_push * h / self.passes.max(1) as f64;
        let pairs = self.manifolds.len();
        for step in 0..pairs {
            let mi = if self.flip { pairs - 1 - step } else { step };
            let (first, count) = self.manifolds[mi];
            let c = self.contacts[first];
            if c.apart {
                continue;
            }
            let (a, b) = (&self.bodies[c.a], &self.bodies[c.b]);
            let (wa_on, wb_on) = (a.moves() && !a.asleep, b.moves() && !b.asleep);
            if !(wa_on || wb_on) {
                continue;
            }
            let n = mv(&a.m, c.normal);
            let mut ra = [ZERO; 4];
            let mut rb = [ZERO; 4];
            let mut depth = [0.0f64; 4];
            let mut deepest = 0.0f64;
            for k in 0..count {
                let ck = self.contacts[first + k];
                ra[k] = mv(&a.m, ck.on_a);
                rb[k] = mv(&b.m, ck.on_b);
                depth[k] = (-dot(sub(add(b.pos, rb[k]), add(a.pos, ra[k])), n)).min(most);
                deepest = deepest.max(depth[k]);
            }
            if deepest <= 0.0 {
                continue;
            }
            if c.sensor {
                for k in 0..count {
                    if depth[k] > 0.0 {
                        self.contacts[first + k].touched = true;
                    }
                }
                continue;
            }
            let block = self.block(mi, n, &ra, &rb);
            let kk = &block.kk;
            let mut l = [0.0f64; 4];
            let inv: [f64; 4] = core::array::from_fn(|i| if kk[i][i] > 0.0 { 1.0 / kk[i][i] } else { 0.0 });
            for _ in 0..if count == 1 { 1 } else { 8 } {
                let mut change = 0.0f64;
                for i in 0..count {
                    let mut r = depth[i];
                    for j in 0..count {
                        r -= kk[i][j] * l[j];
                    }
                    let new = (l[i] + r * inv[i]).max(0.0);
                    change = change.max((new - l[i]).abs() * kk[i][i]);
                    l[i] = new;
                }
                if change < 1e-4 * deepest {
                    break;
                }
            }
            let (mut total, mut ta, mut tb) = (0.0, ZERO, ZERO);
            for k in 0..count {
                total += l[k];
                ta = add(ta, mul(block.ia[k], l[k]));
                tb = add(tb, mul(block.ib[k], l[k]));
            }
            if total <= 0.0 {
                continue;
            }
            let (a, b) = self.two(c.a, c.b);
            if wa_on {
                a.pos = sub(a.pos, mul(n, total * a.inv_mass));
                a.rot = nudged(a.rot, mul(ta, -1.0));
                a.m = q_matrix(a.rot);
            }
            if wb_on {
                b.pos = add(b.pos, mul(n, total * b.inv_mass));
                b.rot = nudged(b.rot, tb);
                b.m = q_matrix(b.rot);
            }
            for k in 0..count {
                self.contacts[first + k].lambda_n += l[k];
            }
        }
    }

    fn solve_joints(&mut self, h: f64) {
        if self.joints.is_empty() {
            return;
        }
        let mut joints = core::mem::take(&mut self.joints);
        for j in joints.iter_mut() {
            if j.a >= self.bodies.len() || self.bodies[j.a].off {
                continue;
            }
            let pa = self.bodies[j.a].world(j.at_a);
            let pb = match j.b {
                Some(b) if b < self.bodies.len() && !self.bodies[b].off => self.bodies[b].world(j.at_b),
                Some(_) => continue,
                None => j.at_b,
            };
            let d = sub(pb, pa);
            let dist = len(d);
            let c = match j.link {
                Link::Pin => dist,
                Link::Rod(l) => dist - l,
                Link::Rope(l) => (dist - l).max(0.0),
            };
            if c.abs() < 1e-12 || dist < 1e-12 {
                continue;
            }
            let n = mul(d, 1.0 / dist);
            let ra = sub(pa, self.bodies[j.a].pos);
            let wa = if self.bodies[j.a].moves() { self.bodies[j.a].w(ra, n) } else { 0.0 };
            let (rb, wb) = match j.b {
                Some(b) => {
                    let rb = sub(pb, self.bodies[b].pos);
                    (rb, if self.bodies[b].moves() { self.bodies[b].w(rb, n) } else { 0.0 })
                }
                None => (ZERO, 0.0),
            };
            let alpha = j.soft / (h * h);
            if wa + wb + alpha <= 0.0 {
                continue;
            }
            let dl = (c - alpha * j.lambda) / (wa + wb + alpha);
            j.lambda += dl;
            let p = mul(n, dl);
            if wa > 0.0 {
                self.bodies[j.a].asleep = false;
                self.bodies[j.a].push(ra, p);
            }
            if let (Some(b), true) = (j.b, wb > 0.0) {
                self.bodies[b].asleep = false;
                self.bodies[b].push(rb, mul(p, -1.0));
            }
        }
        self.joints = joints;
    }

    /// After the positions: bounce, and the push each point felt (for friction in the next
    /// small step, and for `hits`).
    fn solve_velocities(&mut self, h: f64) {
        let lively = 2.0 * len(self.gravity) * h * self.substeps.max(1) as f64;
        for mi in 0..self.manifolds.len() {
            let (first, count) = self.manifolds[mi];
            let block = self.blocks[mi];
            for k in 0..count {
                let c = self.contacts[first + k];
                if c.lambda_n <= 0.0 || !block.valid {
                    self.contacts[first + k].pressed = 0.0;
                    continue;
                }
                let (a, b) = self.two(c.a, c.b);
                let n = mv(&a.m, c.normal);
                let (ra, rb) = (mv(&a.m, c.on_a), mv(&b.m, c.on_b));
                let wa_on = !(a.asleep || !a.moves());
                let wb_on = !(b.asleep || !b.moves());
                // Bounce, from how fast they met (none for slow touches, so things settle):
                // the speed apart they leave with.
                let vn = dot(sub(b.point_vel(rb), a.point_vel(ra)), n);
                let e = if c.meet.abs() <= lively { 0.0 } else { c.bounce };
                let dvn = -vn + (-e * c.meet).max(0.0);
                let mut pressed = c.lambda_n / h;
                let w = block.kk[k][k];
                if dvn.abs() > 1e-12 && w > 0.0 {
                    let size = dvn / w;
                    pressed += size;
                    if wa_on {
                        a.kick_along(n, block.ia[k], -size);
                    }
                    if wb_on {
                        b.kick_along(n, block.ib[k], size);
                    }
                }
                let pressed = pressed.max(0.0);
                let ct = &mut self.contacts[first + k];
                ct.pressed = pressed;
                ct.touched = true;
                ct.hit_speed = ct.hit_speed.max(-c.meet);
                ct.hit_push += pressed;
            }
        }
    }

    fn report(&mut self) {
        for &(first, count) in &self.manifolds {
            let cs = &self.contacts[first..first + count];
            if !cs.iter().any(|c| c.touched) {
                continue;
            }
            let c = cs[0];
            let a = &self.bodies[c.a];
            self.hits.push(Hit {
                a: c.a,
                b: c.b,
                normal: mv(&a.m, c.normal),
                point: a.world(c.on_a),
                speed: cs.iter().fold(0.0f64, |m, c| m.max(c.hit_speed)),
                push: cs.iter().map(|c| c.hit_push).sum(),
            });
        }
    }

    /// A group of bodies all still for half a second falls asleep together.
    fn settle(&mut self, dt: f64) {
        for b in self.bodies.iter_mut() {
            if !b.moves() || b.asleep || b.off {
                continue;
            }
            if len(b.vel) < self.sleep_speed && len(b.spin) < self.sleep_spin {
                b.still += dt;
            } else {
                b.still = 0.0;
            }
        }
        let n = self.bodies.len();
        if !self.sleeps {
            self.stats.awake = self.bodies.iter().filter(|b| b.moves() && !b.off).count();
            return;
        }
        let group = self.groups();
        let mut least = vec![f64::MAX; n];
        for i in 0..n {
            if self.active(i) {
                least[group[i]] = least[group[i]].min(self.bodies[i].still);
            }
        }
        let mut awake = 0;
        for i in 0..n {
            let b = &mut self.bodies[i];
            if !b.moves() || b.asleep || b.off {
                continue;
            }
            if least[group[i]] > 0.5 && least[group[i]] != f64::MAX {
                b.asleep = true;
                b.vel = ZERO;
                b.spin = ZERO;
            } else {
                awake += 1;
            }
        }
        self.stats.awake = awake;
    }
}

/// The groups of moving bodies that touch or are joined (union-find): each body's group.
fn islands(n: usize, links: impl Iterator<Item = (usize, usize)>) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for (a, b) in links {
        let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
        if ra != rb {
            parent[ra.max(rb)] = ra.min(rb);
        }
    }
    (0..n).map(|i| root(&mut parent, i)).collect()
}

// ---- where two bodies touch -----------------------------------------------------------------------

/// A touching point: the normal from the first body to the second, and the point on each
/// (in the world).
#[derive(Clone, Copy, Debug)]
struct Touch {
    n: V3,
    pa: V3,
    pb: V3,
}

struct Touches {
    count: usize,
    t: [Touch; 4],
}

impl Touches {
    fn none() -> Touches {
        Touches { count: 0, t: [Touch { n: ZERO, pa: ZERO, pb: ZERO }; 4] }
    }

    fn one(n: V3, pa: V3, pb: V3) -> Touches {
        let mut t = Touches::none();
        t.add(n, pa, pb);
        t
    }

    fn add(&mut self, n: V3, pa: V3, pb: V3) {
        if self.count < 4 {
            self.t[self.count] = Touch { n, pa, pb };
            self.count += 1;
        }
    }

    /// The same seen from the other body.
    fn turned(mut self) -> Touches {
        for t in self.t[..self.count].iter_mut() {
            *t = Touch { n: mul(t.n, -1.0), pa: t.pb, pb: t.pa };
        }
        self
    }
}

/// Where `a` and `b` touch, or will within `look`.
fn collide(a: &Body, b: &Body, look: f64, tol: f64, s: &mut Scratch) -> Touches {
    match (&a.shape, &b.shape) {
        (Shape::Ball(ra), Shape::Ball(rb)) => {
            let d = sub(b.pos, a.pos);
            let dist = len(d);
            if dist - ra - rb > look {
                return Touches::none();
            }
            let n = if dist > 1e-12 { mul(d, 1.0 / dist) } else { [0.0, 0.0, 1.0] };
            Touches::one(n, add(a.pos, mul(n, *ra)), sub(b.pos, mul(n, *rb)))
        }
        (Shape::Floor, Shape::Ball(r)) => {
            let n = a.up();
            let sep = dot(n, sub(b.pos, a.pos)) - r;
            if sep > look {
                return Touches::none();
            }
            let pb = sub(b.pos, mul(n, *r));
            Touches::one(n, sub(pb, mul(n, sep)), pb)
        }
        (Shape::Ball(_), Shape::Floor) => collide(b, a, look, tol, s).turned(),
        (Shape::Hull(h), Shape::Ball(r)) => hull_ball(a, h, b, *r, look),
        (Shape::Ball(_), Shape::Hull(_)) => collide(b, a, look, tol, s).turned(),
        (Shape::Floor, Shape::Hull(h)) => floor_hull(a, b, h, look, s),
        (Shape::Hull(_), Shape::Floor) => collide(b, a, look, tol, s).turned(),
        (Shape::Hull(ha), Shape::Hull(hb)) => hull_hull(a, ha, b, hb, look, tol, s),
        (Shape::Floor, Shape::Floor) => Touches::none(),
    }
}

/// Where two bodies touch, or will within `look`: for each point (up to four) the normal from
/// the first to the second, and the point on each, in the world. (What the world's steps
/// use; here for anything that wants to ask.)
pub fn touching(a: &Body, b: &Body, look: f64) -> Vec<(V3, V3, V3)> {
    let found = collide(a, b, look, 0.005, &mut Scratch::default());
    found.t[..found.count].iter().map(|t| (t.n, t.pa, t.pb)).collect()
}

/// A ball against a convex solid: the solid's nearest point to the ball's middle.
fn hull_ball(h: &Body, hull: &Hull, ball: &Body, r: f64, look: f64) -> Touches {
    let c = h.local(ball.pos);
    let (mut best, mut face) = (f64::MIN, 0);
    for (i, f) in hull.faces.iter().enumerate() {
        let s = dot(f.normal, c) - f.offset;
        if s > best {
            best = s;
            face = i;
        }
    }
    if best > r + look {
        return Touches::none();
    }
    let (n, q) = if best <= 0.0 {
        // The middle is inside: out through the nearest face.
        let n = hull.faces[face].normal;
        (n, sub(c, mul(n, best)))
    } else {
        // Over a face it's in front of: the point under it. Otherwise the nearest point of
        // an edge.
        let mut near: Option<(f64, V3)> = None;
        for (i, f) in hull.faces.iter().enumerate() {
            let s = dot(f.normal, c) - f.offset;
            if s > 0.0 {
                let q = sub(c, mul(f.normal, s));
                if hull.within(i, q) {
                    near = Some((s * s, q));
                    break;
                }
            }
        }
        let (d2, q) = near.unwrap_or_else(|| {
            let mut best = (f64::MAX, c);
            for e in &hull.edges {
                let q = nearest_on(c, hull.pts[e.a as usize], hull.pts[e.b as usize]);
                let d2 = dot(sub(c, q), sub(c, q));
                if d2 < best.0 {
                    best = (d2, q);
                }
            }
            best
        });
        let d = libm::sqrt(d2);
        if d - r > look {
            return Touches::none();
        }
        (if d > 1e-12 { mul(sub(c, q), 1.0 / d) } else { hull.faces[face].normal }, q)
    };
    let n = mv(&h.m, n);
    Touches::one(n, h.world(q), sub(ball.pos, mul(n, r)))
}

/// Of many points on a plane facing `n` (each with how far it is from the other body), at
/// most four: the deepest, the furthest from it, and the two that make the widest shape
/// with them.
fn reduce(c: &mut Vec<(V3, f64)>, n: V3) {
    if c.len() <= 4 {
        return;
    }
    let pick = |c: &Vec<(V3, f64)>, f: &dyn Fn(V3, f64) -> f64| -> usize {
        let mut best = (f64::MIN, 0);
        for (i, &(p, s)) in c.iter().enumerate() {
            let v = f(p, s);
            if v > best.0 {
                best = (v, i);
            }
        }
        best.1
    };
    let i0 = pick(c, &|_, s| -s);
    let p0 = c[i0].0;
    let i1 = pick(c, &|p, _| dot(sub(p, p0), sub(p, p0)));
    let p1 = c[i1].0;
    let i2 = pick(c, &|p, _| dot(cross(sub(p1, p0), sub(p, p0)), n).abs());
    let p2 = c[i2].0;
    let sign = if dot(cross(sub(p1, p0), sub(p2, p0)), n) >= 0.0 { 1.0 } else { -1.0 };
    // The fourth: the one furthest outside the triangle of the first three.
    let outside = |p: V3| [(p0, p1), (p1, p2), (p2, p0)].iter().map(|&(a, b)| -sign * dot(cross(sub(b, a), sub(p, a)), n)).fold(0.0, f64::max);
    let i3 = pick(c, &|p, _| outside(p));
    let mut keep = vec![c[i0], c[i1]];
    if i2 != i0 && i2 != i1 {
        keep.push(c[i2]);
    }
    if i3 != i0 && i3 != i1 && i3 != i2 && outside(c[i3].0) > 0.0 {
        keep.push(c[i3]);
    }
    *c = keep;
}

/// A convex solid on the ground: the corners of the face that faces the ground most.
fn floor_hull(floor: &Body, b: &Body, hull: &Hull, look: f64, s: &mut Scratch) -> Touches {
    let n = floor.up();
    // The ground, in the solid's frame.
    let nl = mtv(&b.m, n);
    let d = dot(n, sub(floor.pos, b.pos));
    let (mut least, mut face) = (f64::MAX, 0);
    for (i, f) in hull.faces.iter().enumerate() {
        let v = dot(f.normal, nl);
        if v < least {
            least = v;
            face = i;
        }
    }
    let (mut low, mut lowest) = (f64::MAX, 0);
    for (i, p) in hull.pts.iter().enumerate() {
        let v = dot(nl, *p);
        if v < low {
            low = v;
            lowest = i;
        }
    }
    if low - d > look {
        return Touches::none();
    }
    s.cand.clear();
    let ring = hull.corners(face);
    for &i in ring {
        let p = hull.pts[i as usize];
        let sep = dot(nl, p) - d;
        if sep <= look {
            s.cand.push((p, sep));
        }
    }
    if !ring.contains(&(lowest as u32)) {
        s.cand.push((hull.pts[lowest], low - d));
    }
    reduce(&mut s.cand, nl);
    let mut out = Touches::none();
    for &(p, sep) in &s.cand {
        let pb = b.world(p);
        out.add(n, sub(pb, mul(n, sep)), pb);
    }
    out
}

/// The face of `ih` that faces most against `n`, clipped to the sides of face `rf` of `rh`:
/// what's left of it within `look` of that face, each point with how far from it. All in
/// one frame: `rp` and `ip` are the two solids' corners in it, `off` the reference face's
/// offset, `inormal` the incident solid's face normals.
#[allow(clippy::too_many_arguments)]
fn clip(rp: &[V3], rh: &Hull, rf: usize, n: V3, off: f64, ip: &[V3], ih: &Hull, inormal: &dyn Fn(usize) -> V3, look: f64, s: &mut (Vec<V3>, Vec<V3>, Vec<(V3, f64)>)) {
    let (poly, tmp, out) = (&mut s.0, &mut s.1, &mut s.2);
    let (mut least, mut inc) = (f64::MAX, 0);
    for f in 0..ih.faces.len() {
        let v = dot(inormal(f), n);
        if v < least {
            least = v;
            inc = f;
        }
    }
    poly.clear();
    poly.extend(ih.corners(inc).iter().map(|&i| ip[i as usize]));
    let l = rh.corners(rf);
    for k in 0..l.len() {
        let (v0, v1) = (rp[l[k] as usize], rp[l[(k + 1) % l.len()] as usize]);
        // (Outwards from the face, along its plane.)
        let side = cross(sub(v1, v0), n);
        let d0 = dot(side, v0);
        tmp.clear();
        for i in 0..poly.len() {
            let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
            let (dp, dq) = (dot(side, p) - d0, dot(side, q) - d0);
            if dp <= 0.0 {
                tmp.push(p);
            }
            if (dp < 0.0 && dq > 0.0) || (dp > 0.0 && dq < 0.0) {
                tmp.push(add(p, mul(sub(q, p), dp / (dp - dq))));
            }
        }
        core::mem::swap(poly, tmp);
        if poly.is_empty() {
            break;
        }
    }
    out.clear();
    for &p in poly.iter() {
        let sep = dot(n, p) - off;
        if sep <= look {
            out.push((p, sep));
        }
    }
    // Nothing of it over the face: its nearest corner alone (they may yet meet there).
    if out.is_empty() {
        let mut best = (f64::MAX, ZERO);
        for &p in ip {
            let v = dot(n, p);
            if v < best.0 {
                best = (v, p);
            }
        }
        if best.0 - off <= look {
            out.push((best.1, best.0 - off));
        }
    }
    reduce(out, n);
}

/// Two convex solids, by the separating axis test: in `a`'s frame.
fn hull_hull(a: &Body, ha: &Hull, b: &Body, hb: &Hull, look: f64, tol: f64, s: &mut Scratch) -> Touches {
    let mut out = Touches::none();
    let m = mtm(&a.m, &b.m);
    let t = mtv(&a.m, sub(b.pos, a.pos));
    s.pts.clear();
    s.pts.extend(hb.pts.iter().map(|&p| add(mv(&m, p), t)));
    s.normals.clear();
    s.normals.extend(hb.faces.iter().map(|f| mv(&m, f.normal)));
    // Each face of `a`: how far `b`'s nearest corner is in front of it.
    let (mut sep_a, mut face_a) = (f64::MIN, 0);
    for (i, f) in ha.faces.iter().enumerate() {
        let mut low = f64::MAX;
        for p in &s.pts {
            low = low.min(dot(f.normal, *p));
        }
        let sep = low - f.offset;
        if sep > sep_a {
            sep_a = sep;
            face_a = i;
            if sep > look {
                return out;
            }
        }
    }
    let (mut sep_b, mut face_b) = (f64::MIN, 0);
    for (i, f) in hb.faces.iter().enumerate() {
        let n = s.normals[i];
        let mut low = f64::MAX;
        for p in &ha.pts {
            low = low.min(dot(n, *p));
        }
        let sep = low - (f.offset + dot(n, t));
        if sep > sep_b {
            sep_b = sep;
            face_b = i;
            if sep > look {
                return out;
            }
        }
    }
    // Each pair of edges that could meet: those whose arcs cross on the sphere of
    // directions (each edge is the arc between its two faces' normals; the other solid's
    // turned about).
    let mut sep_e = f64::MIN;
    let mut edge: Option<(V3, V3, V3, V3, V3)> = None;
    for ea in &ha.edges {
        let (p1, q1) = (ha.pts[ea.a as usize], ha.pts[ea.b as usize]);
        let e1 = sub(q1, p1);
        let (u1, v1) = (ha.faces[ea.f1 as usize].normal, ha.faces[ea.f2 as usize].normal);
        for eb in &hb.edges {
            let (u2, v2) = (s.normals[eb.f1 as usize], s.normals[eb.f2 as usize]);
            let (cba, dba) = (dot(u2, e1), dot(v2, e1));
            if cba * dba >= 0.0 {
                continue;
            }
            let (p2, q2) = (s.pts[eb.a as usize], s.pts[eb.b as usize]);
            let e2 = sub(q2, p2);
            let (adc, bdc) = (dot(u1, e2), dot(v1, e2));
            if adc * bdc >= 0.0 || cba * bdc >= 0.0 {
                continue;
            }
            let n = cross(e1, e2);
            let l2 = dot(n, n);
            // (Nearly side by side: the faces say it better.)
            if l2 < 2.5e-5 * dot(e1, e1) * dot(e2, e2) {
                continue;
            }
            let mut n = mul(n, 1.0 / libm::sqrt(l2));
            if dot(n, p1) < 0.0 {
                n = mul(n, -1.0);
            }
            let sep = dot(n, sub(p2, p1));
            if sep > sep_e {
                sep_e = sep;
                edge = Some((n, p1, q1, p2, q2));
                if sep > look {
                    return out;
                }
            }
        }
    }
    // Faces are preferred (they give several points); an edge pair only when clearly better.
    if let (Some((n, p1, q1, p2, q2)), true) = (edge, sep_e > sep_a.max(sep_b) + tol) {
        let (c1, c2) = nearest_between(p1, q1, p2, q2);
        out.add(mv(&a.m, n), a.world(c1), a.world(c2));
        return out;
    }
    let mut room = (core::mem::take(&mut s.poly), core::mem::take(&mut s.tmp), core::mem::take(&mut s.cand));
    if sep_b > sep_a + tol {
        // `b`'s face is the one clipped against; it faces `a`.
        let n = s.normals[face_b];
        let off = hb.faces[face_b].offset + dot(n, t);
        clip(&s.pts, hb, face_b, n, off, &ha.pts, ha, &|f| ha.faces[f].normal, look, &mut room);
        let nw = mv(&a.m, mul(n, -1.0));
        for &(p, sep) in &room.2 {
            out.add(nw, a.world(p), a.world(sub(p, mul(n, sep))));
        }
    } else {
        let f = &ha.faces[face_a];
        let normals = &s.normals;
        clip(&ha.pts, ha, face_a, f.normal, f.offset, &s.pts, hb, &|k| normals[k], look, &mut room);
        let nw = mv(&a.m, f.normal);
        for &(p, sep) in &room.2 {
            out.add(nw, a.world(sub(p, mul(f.normal, sep))), a.world(p));
        }
    }
    s.poly = room.0;
    s.tmp = room.1;
    s.cand = room.2;
    out
}
