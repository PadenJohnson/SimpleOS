//! Simplifying a mesh: quadric error metrics (Garland and Heckbert, "Surface Simplification
//! Using Quadric Error Metrics", 1997).
//!
//! Each corner keeps the planes of the triangles round it, summed as one symmetric 4 x 4
//! matrix (its quadric): `p · Q · p` is the sum of the squared distances from point `p` to
//! all those planes. Joining the two ends of an edge into one point costs the distance that
//! point is from both ends' planes; the point that costs least is where the sum of their
//! quadrics is lowest (a 3 x 3 system of equations). Edges are joined cheapest first, so a
//! flat or gently curved part (where joining moves nothing) melts away long before a corner
//! or a crease, and a 2-million-triangle scan drawn as 100,000 looks the same.
//!
//! Kept from going wrong: a join that would turn a triangle over (fold the surface), or
//! join two sheets that only touch (more than the two corners the edge's triangles share in
//! common), is refused; the edges of an open surface keep their place (each holds, besides,
//! the plane at right angles to its triangle, weighed heavily).

use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;

use super::math::{self, V3};

/// The squared distances to some planes, summed: a symmetric 4 x 4 matrix as its ten
/// numbers (aa ab ac ad bb bc bd cc cd dd), in double precision (they're sums of many).
#[derive(Clone, Copy, Default)]
struct Quadric([f64; 10]);

impl Quadric {
    /// The plane a x + b y + c z + d = 0 (a, b, c one long), weighed by `w`.
    fn plane(n: [f64; 3], d: f64, w: f64) -> Quadric {
        let (a, b, c) = (n[0], n[1], n[2]);
        Quadric([a * a * w, a * b * w, a * c * w, a * d * w, b * b * w, b * c * w, b * d * w, c * c * w, c * d * w, d * d * w])
    }

    fn add(&mut self, o: &Quadric) {
        for k in 0..10 {
            self.0[k] += o.0[k];
        }
    }

    fn sum(a: &Quadric, b: &Quadric) -> Quadric {
        let mut q = *a;
        q.add(b);
        q
    }

    /// The sum of squared distances from `p` to the planes.
    fn error(&self, p: [f64; 3]) -> f64 {
        let q = &self.0;
        let (x, y, z) = (p[0], p[1], p[2]);
        q[0] * x * x + 2.0 * q[1] * x * y + 2.0 * q[2] * x * z + 2.0 * q[3] * x + q[4] * y * y + 2.0 * q[5] * y * z + 2.0 * q[6] * y + q[7] * z * z + 2.0 * q[8] * z + q[9]
    }

    /// The point nearest all the planes, if there's one (not when they're all parallel, or
    /// meet along a line).
    fn best(&self) -> Option<[f64; 3]> {
        let q = &self.0;
        let (a, b, c, d, e, f) = (q[0], q[1], q[2], q[4], q[5], q[7]);
        // | a b c |       | q3 |
        // | b d e | p = - | q6 |
        // | c e f |       | q8 |
        let det = a * (d * f - e * e) - b * (b * f - e * c) + c * (b * e - d * c);
        let scale = (a.abs() + d.abs() + f.abs()).max(1e-300);
        if det.abs() <= 1e-10 * scale * scale * scale {
            return None;
        }
        let (r0, r1, r2) = (-q[3], -q[6], -q[8]);
        let x = (r0 * (d * f - e * e) - b * (r1 * f - e * r2) + c * (r1 * e - d * r2)) / det;
        let y = (a * (r1 * f - e * r2) - r0 * (b * f - e * c) + c * (b * r2 - r1 * c)) / det;
        let z = (a * (d * r2 - r1 * e) - b * (b * r2 - r1 * c) + r0 * (b * e - d * c)) / det;
        Some([x, y, z])
    }
}

fn wide(p: V3) -> [f64; 3] {
    [p[0] as f64, p[1] as f64, p[2] as f64]
}

/// A simplified mesh: its points, its triangles (three points each, the way round they
/// were), and for each point one of the original points it stands for (for what else the
/// original points carried: texture coordinates).
pub struct Simplified {
    pub positions: Vec<V3>,
    pub indices: Vec<u32>,
    pub from: Vec<u32>,
}

/// A join worked out: its cost, the edge, and where the joined point goes.
#[derive(Clone, Copy)]
struct Join {
    cost: f32,
    a: u32,
    b: u32,
    at: V3,
}

/// The cheapest point to join `a` and `b` at, and what it costs.
fn plan(a: u32, b: u32, quad: &[Quadric], pos: &[V3]) -> Join {
    let q = Quadric::sum(&quad[a as usize], &quad[b as usize]);
    let (pa, pb) = (wide(pos[a as usize]), wide(pos[b as usize]));
    let mid = [(pa[0] + pb[0]) * 0.5, (pa[1] + pb[1]) * 0.5, (pa[2] + pb[2]) * 0.5];
    // The best point, if it's not far off the edge; else the better of the ends and the
    // middle.
    let mut choices = [mid, pa, pb, mid];
    if let Some(p) = q.best() {
        let len2: f64 = sub64(pb, pa).iter().map(|x| x * x).sum();
        let off: f64 = sub64(p, mid).iter().map(|x| x * x).sum();
        if off <= 4.0 * len2 {
            choices[0] = p;
        }
    }
    let (mut cost, mut at) = (f64::MAX, pa);
    for c in choices {
        let e = q.error(c);
        if e < cost {
            cost = e;
            at = c;
        }
    }
    Join { cost: cost.max(0.0) as f32, a, b, at: [at[0] as f32, at[1] as f32, at[2] as f32] }
}

/// `positions` and `indices` (three a triangle) with no more than `target` triangles, or as
/// few as joins can make without going wrong.
///
/// The work goes in passes: every edge's join worked out and the edges put in order of
/// cost, then joined cheapest first, each point at most once a pass (so a join's checks see
/// the mesh as it now is), until enough triangles have gone or the costs climb past four
/// times the pass's cheapest quarter; then again. (meshoptimizer's way: a few sorts of a
/// list in place of a priority queue that a million-triangle model fills with millions.)
pub fn simplify(positions: &[V3], indices: &[u32], target: usize) -> Simplified {
    // The same place is the same point, however many copies the file has (STL repeats each
    // corner for every triangle; OBJ for each normal).
    let mut order: Vec<u32> = (0..positions.len() as u32).collect();
    let key = |i: u32| positions[i as usize].map(|c| (c + 0.0).to_bits());
    order.sort_unstable_by_key(|&i| key(i));
    let mut weld = vec![0u32; positions.len()];
    let mut pos: Vec<V3> = Vec::new();
    let mut rep: Vec<u32> = Vec::new();
    for (k, &i) in order.iter().enumerate() {
        if k == 0 || key(i) != key(order[k - 1]) {
            pos.push(positions[i as usize]);
            rep.push(i);
        }
        weld[i as usize] = pos.len() as u32 - 1;
    }
    drop(order);
    let mut faces: Vec<[u32; 3]> = indices
        .chunks_exact(3)
        .map(|f| [weld[f[0] as usize], weld[f[1] as usize], weld[f[2] as usize]])
        .filter(|f| f[0] != f[1] && f[1] != f[2] && f[0] != f[2])
        .collect();
    drop(weld);
    let n = pos.len();
    // Each point's quadric: its triangles' planes, weighed by their area.
    let mut quad = vec![Quadric::default(); n];
    for f in &faces {
        let (a, b, c) = (wide(pos[f[0] as usize]), wide(pos[f[1] as usize]), wide(pos[f[2] as usize]));
        let cr = cross64(sub64(b, a), sub64(c, a));
        let len = libm::sqrt(cr[0] * cr[0] + cr[1] * cr[1] + cr[2] * cr[2]);
        if len <= 0.0 {
            continue;
        }
        let nn = [cr[0] / len, cr[1] / len, cr[2] / len];
        let q = Quadric::plane(nn, -(nn[0] * a[0] + nn[1] * a[1] + nn[2] * a[2]), 0.5 * len);
        for &v in f {
            quad[v as usize].add(&q);
        }
    }
    // An open surface's border (an edge of one triangle) holds its place: the plane at right
    // angles to the triangle through it, weighed heavily.
    let mut edges = edge_list(&faces);
    for &(a, b, count, fi) in &edges {
        if count != 1 {
            continue;
        }
        let f = faces[fi as usize];
        let (p0, p1, p2) = (wide(pos[f[0] as usize]), wide(pos[f[1] as usize]), wide(pos[f[2] as usize]));
        let fnrm = cross64(sub64(p1, p0), sub64(p2, p0));
        let (pa, pb) = (wide(pos[a as usize]), wide(pos[b as usize]));
        let e = sub64(pb, pa);
        let side = cross64(e, fnrm);
        let len = libm::sqrt(side[0] * side[0] + side[1] * side[1] + side[2] * side[2]);
        if len > 0.0 {
            let nn = [side[0] / len, side[1] / len, side[2] / len];
            let el2 = e[0] * e[0] + e[1] * e[1] + e[2] * e[2];
            let q = Quadric::plane(nn, -(nn[0] * pa[0] + nn[1] * pa[1] + nn[2] * pa[2]), 1000.0 * el2);
            quad[a as usize].add(&q);
            quad[b as usize].add(&q);
        }
    }
    // Where each point went (itself, until joined into another this pass).
    let mut into: Vec<u32> = (0..n as u32).collect();
    let mut locked = vec![false; n];
    let mut around_start = vec![0u32; n + 1];
    let mut around: Vec<u32> = Vec::new();
    let mut ring_a: Vec<u32> = Vec::new();
    let mut ring_b: Vec<u32> = Vec::new();
    while faces.len() > target {
        if edges.is_empty() {
            edges = edge_list(&faces);
        }
        // The triangles round each point (by number, in one list).
        around_start.iter_mut().for_each(|s| *s = 0);
        for f in &faces {
            for &v in f {
                around_start[v as usize + 1] += 1;
            }
        }
        for k in 0..n {
            around_start[k + 1] += around_start[k];
        }
        around.clear();
        around.resize(faces.len() * 3, 0);
        let mut fill = around_start.clone();
        for (fi, f) in faces.iter().enumerate() {
            for &v in f {
                around[fill[v as usize] as usize] = fi as u32;
                fill[v as usize] += 1;
            }
        }
        drop(fill);
        // (Worked out on every core: each edge's join is its own.)
        let mut joins = vec![Join { cost: 0.0, a: 0, b: 0, at: [0.0; 3] }; edges.len()];
        {
            const CHUNK: usize = 8192;
            let out = super::Shared(joins.as_mut_ptr());
            let (edges, quad, pos) = (&edges, &quad, &pos);
            super::run(edges.len().div_ceil(CHUNK), &|c| {
                let out = &out;
                for k in c * CHUNK..((c + 1) * CHUNK).min(edges.len()) {
                    let (a, b, _, _) = edges[k];
                    // SAFETY: each chunk writes only its own places, all within `joins`.
                    unsafe { *out.0.add(k) = plan(a, b, quad, pos) };
                }
            });
        }
        edges.clear();
        joins.sort_unstable_by(|x, y| x.cost.partial_cmp(&y.cost).unwrap_or(Ordering::Equal));
        let want = faces.len() - target;
        // (Joins costing more than four times the cheapest quarter's dearest wait for a
        // later pass, when the cheap ones round them have gone.)
        let limit = joins.get(joins.len() / 4).map_or(0.0, |j| j.cost) * 4.0 + 1e-30;
        let mut removed = 0;
        locked.iter_mut().for_each(|l| *l = false);
        let mut dead = vec![false; faces.len()];
        let find = |v: u32, into: &[u32]| into[v as usize];
        for j in &joins {
            if removed >= want || j.cost > limit && removed > 0 {
                break;
            }
            let (a, b) = (j.a, j.b);
            if locked[a as usize] || locked[b as usize] {
                continue;
            }
            // The two ends' neighbours, as the mesh now is.
            let tris = |v: u32| &around[around_start[v as usize] as usize..around_start[v as usize + 1] as usize];
            let ring = |v: u32, out: &mut Vec<u32>, dead: &[bool], into: &[u32]| {
                out.clear();
                for &fi in tris(v) {
                    if dead[fi as usize] {
                        continue;
                    }
                    for &w in &faces[fi as usize] {
                        let w = find(w, into);
                        if w != v && !out.contains(&w) {
                            out.push(w);
                        }
                    }
                }
            };
            ring(a, &mut ring_a, &dead, &into);
            ring(b, &mut ring_b, &dead, &into);
            if !ring_a.contains(&b) {
                continue;
            }
            // Join only where the two ends' neighbours in common are the corners of the
            // edge's own triangles (otherwise two sheets that touch would be glued).
            let shared: usize = tris(a).iter().filter(|&&fi| !dead[fi as usize] && faces[fi as usize].iter().any(|&w| find(w, &into) == b)).count();
            if shared == 0 || ring_a.iter().filter(|w| ring_b.contains(w)).count() > shared {
                continue;
            }
            // No triangle may turn over (or shrink to nothing) with its corner moved.
            let flips = |v: u32, dead: &[bool], into: &[u32]| -> bool {
                tris(v).iter().any(|&fi| {
                    if dead[fi as usize] {
                        return false;
                    }
                    let f = faces[fi as usize].map(|w| find(w, into));
                    if f.contains(&a) && f.contains(&b) {
                        return false;
                    }
                    let p: [V3; 3] = core::array::from_fn(|k| pos[f[k] as usize]);
                    let moved: [V3; 3] = core::array::from_fn(|k| if f[k] == v { j.at } else { p[k] });
                    let before = math::cross(math::sub(p[1], p[0]), math::sub(p[2], p[0]));
                    let after = math::cross(math::sub(moved[1], moved[0]), math::sub(moved[2], moved[0]));
                    let (lb, la) = (math::length(before), math::length(after));
                    la <= 1e-12 * lb.max(1e-30) || math::dot(before, after) <= 0.2 * lb * la
                })
            };
            if flips(a, &dead, &into) || flips(b, &dead, &into) {
                continue;
            }
            // Join b into a, at the chosen point; the triangles they shared go.
            for &fi in tris(a) {
                if !dead[fi as usize] && faces[fi as usize].iter().any(|&w| find(w, &into) == b) {
                    dead[fi as usize] = true;
                    removed += 1;
                }
            }
            pos[a as usize] = j.at;
            let qb = quad[b as usize];
            quad[a as usize].add(&qb);
            into[b as usize] = a;
            locked[a as usize] = true;
            locked[b as usize] = true;
        }
        if removed == 0 {
            break;
        }
        // The triangles that are left, with the joined points' new numbers.
        let mut next = Vec::with_capacity(faces.len() - removed);
        for (fi, f) in faces.iter().enumerate() {
            if dead[fi] {
                continue;
            }
            let g = f.map(|w| into[w as usize]);
            if g[0] != g[1] && g[1] != g[2] && g[0] != g[2] {
                next.push(g);
            }
        }
        faces = next;
        for (k, v) in into.iter_mut().enumerate() {
            *v = k as u32;
        }
        edges = edge_list(&faces);
    }
    // What's left, numbered afresh.
    let mut new_id = vec![u32::MAX; n];
    let mut out = Simplified { positions: Vec::new(), indices: Vec::with_capacity(faces.len() * 3), from: Vec::new() };
    for f in &faces {
        for &v in f {
            if new_id[v as usize] == u32::MAX {
                new_id[v as usize] = out.positions.len() as u32;
                out.positions.push(pos[v as usize]);
                out.from.push(rep[v as usize]);
            }
            out.indices.push(new_id[v as usize]);
        }
    }
    out
}

/// Each edge once (smaller end first), with how many triangles have it and one of them.
fn edge_list(faces: &[[u32; 3]]) -> Vec<(u32, u32, u32, u32)> {
    let mut e: Vec<(u32, u32, u32)> = Vec::with_capacity(faces.len() * 3);
    for (fi, f) in faces.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (f[k], f[(k + 1) % 3]);
            e.push((a.min(b), a.max(b), fi as u32));
        }
    }
    e.sort_unstable_by_key(|x| ((x.0 as u64) << 32) | x.1 as u64);
    let mut out = Vec::with_capacity(e.len() / 2 + 1);
    let mut k = 0;
    while k < e.len() {
        let mut j = k + 1;
        while j < e.len() && e[j].0 == e[k].0 && e[j].1 == e[k].1 {
            j += 1;
        }
        out.push((e[k].0, e[k].1, (j - k) as u32, e[k].2));
        k = j;
    }
    out
}

fn sub64(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross64(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
