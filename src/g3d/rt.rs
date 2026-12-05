//! Ray tracing for `g3d`, shaped like Vulkan's (VK_KHR_acceleration_structure and
//! VK_KHR_ray_query, which Direct3D's DXR maps onto one for one): instead of asking which
//! pixels a triangle covers, ask what a ray hits. Shadows, reflections, light bouncing from
//! one thing onto another all come down to that question, asked millions of times, and what
//! makes it answerable is the acceleration structure: the triangles sorted into a tree of
//! boxes, so a ray looks at a few dozen of them instead of all.
//!
//! As in Vulkan there are two levels:
//!
//! - a **bottom-level** structure (`Blas`) holds one mesh's triangles in its own space,
//!   under a tree of boxes built by the surface-area heuristic (the split that makes the
//!   two halves' boxes cheapest for a random ray to meet, tried at sixteen places along
//!   each axis);
//! - a **top-level** structure (`Tlas`) holds instances: a bottom-level structure, where it
//!   stands in the world (a matrix), a number of the application's own
//!   (`instanceCustomIndex`) and a mask of eight bits. Moving a thing only rebuilds this
//!   small level; the same mesh can stand in many places.
//!
//! A ray is an origin, a direction and the part of it that counts (`tmin` to `tmax`).
//! `Tlas::trace` gives the nearest hit: how far (in units of the direction's length, the
//! same in the world and in the mesh's space), which instance and triangle, where on the
//! triangle (the weights of its second and third corners, Vulkan's hit attributes) and
//! whether its front was hit. The ray flags are Vulkan's: stop at the first hit of any
//! kind (shadow rays), leave out back or front faces. An instance is only looked at if its
//! mask shares a bit with the ray's.
//!
//! The triangle test is the watertight one (Woop, Benthin and Wald): the triangle is looked
//! at along the ray, where the question is whether the origin is on the same side of all
//! three edges, and an edge shared by two triangles gets the very same numbers from both.
//! A ray exactly through an edge or a corner therefore hits one of the triangles that meet
//! there and never slips between them, which is what keeps light from leaking through a
//! closed surface (the ray tracer's counterpart of the rasterizer's top-left rule). Nothing
//! here needs the kernel: `tools/g3dtest` checks it against trying every triangle, on
//! another computer.

use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use super::math::{self, Mat4, V3};

/// VkRayFlagsKHR, the ones that change what is found.
pub const TERMINATE_ON_FIRST_HIT: u32 = 4;
pub const CULL_BACK_FACING: u32 = 16;
pub const CULL_FRONT_FACING: u32 = 32;

#[derive(Clone, Copy, Debug)]
pub struct Ray {
    pub origin: V3,
    pub dir: V3,
    pub tmin: f32,
    pub tmax: f32,
}

/// What a ray hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// How far along the ray.
    pub t: f32,
    /// Which instance (its place in the list the top level was built from), and that
    /// instance's own number.
    pub instance: u32,
    pub custom: u32,
    /// Which triangle of the mesh (as in its index list).
    pub primitive: u32,
    /// The weights of the triangle's second and third corners at the hit.
    pub bary: [f32; 2],
    /// The side the triangle's corners go counter-clockwise on was hit.
    pub front: bool,
}

/// A box in the tree. With `count` 0 its two children are nodes `first` and `first + 1`;
/// otherwise it's a leaf holding `count` triangles (or instances) from `first`.
#[derive(Clone, Copy)]
struct Node {
    lo: V3,
    first: u32,
    hi: V3,
    count: u32,
}

/// Something to sort into a tree: its box, and which it is.
#[derive(Clone, Copy)]
struct Item {
    lo: V3,
    hi: V3,
    id: u32,
}

fn grow(lo: &mut V3, hi: &mut V3, a: V3, b: V3) {
    for k in 0..3 {
        lo[k] = lo[k].min(a[k]);
        hi[k] = hi[k].max(b[k]);
    }
}

fn half_area(lo: V3, hi: V3) -> f32 {
    let d = [(hi[0] - lo[0]).max(0.0), (hi[1] - lo[1]).max(0.0), (hi[2] - lo[2]).max(0.0)];
    d[0] * d[1] + d[1] * d[2] + d[2] * d[0]
}

/// Sort `items` into a tree of boxes (they end up in leaf order). Leaves hold up to `leaf`.
fn build(items: &mut [Item], leaf: usize) -> Vec<Node> {
    const BINS: usize = 16;
    let mut nodes = vec![Node { lo: [0.0; 3], first: 0, hi: [0.0; 3], count: 0 }];
    if items.is_empty() {
        return nodes;
    }
    // (node, first item, how many) still to split.
    let mut todo = vec![(0usize, 0usize, items.len())];
    while let Some((n, first, count)) = todo.pop() {
        let part = &mut items[first..first + count];
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        // The box of everything, and of the middles (which is what's sorted on).
        let (mut clo, mut chi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for it in part.iter() {
            grow(&mut lo, &mut hi, it.lo, it.hi);
            let c = math::scale(math::add(it.lo, it.hi), 0.5);
            grow(&mut clo, &mut chi, c, c);
        }
        nodes[n].lo = lo;
        nodes[n].hi = hi;
        let mut split = None;
        if count > leaf {
            // The cheapest of 15 places to cut along each axis: a half's cost is its box's
            // area (how likely a ray is to meet it) times how many it holds.
            let mut best = (f32::MAX, 0usize, 0usize);
            for axis in 0..3 {
                let extent = chi[axis] - clo[axis];
                if !(extent > 0.0) {
                    continue;
                }
                let scale = BINS as f32 / extent;
                let bin_of = |it: &Item| ((((it.lo[axis] + it.hi[axis]) * 0.5 - clo[axis]) * scale) as usize).min(BINS - 1);
                let mut bins = [([f32::MAX; 3], [f32::MIN; 3], 0u32); BINS];
                for it in part.iter() {
                    let b = &mut bins[bin_of(it)];
                    grow(&mut b.0, &mut b.1, it.lo, it.hi);
                    b.2 += 1;
                }
                // Areas and counts gathered from the right, then swept from the left.
                let mut right = [(0.0f32, 0u32); BINS];
                let (mut rlo, mut rhi, mut rn) = ([f32::MAX; 3], [f32::MIN; 3], 0u32);
                for b in (1..BINS).rev() {
                    grow(&mut rlo, &mut rhi, bins[b].0, bins[b].1);
                    rn += bins[b].2;
                    right[b] = (half_area(rlo, rhi), rn);
                }
                let (mut llo, mut lhi, mut ln) = ([f32::MAX; 3], [f32::MIN; 3], 0u32);
                for b in 0..BINS - 1 {
                    grow(&mut llo, &mut lhi, bins[b].0, bins[b].1);
                    ln += bins[b].2;
                    if ln == 0 || right[b + 1].1 == 0 {
                        continue;
                    }
                    let cost = half_area(llo, lhi) * ln as f32 + right[b + 1].0 * right[b + 1].1 as f32;
                    if cost < best.0 {
                        best = (cost, axis, b);
                    }
                }
            }
            // Worth it if cheaper than looking at them all here (or there are too many for
            // one leaf anyway).
            if best.0 < half_area(lo, hi) * count as f32 || (count > 4 * leaf && best.0 < f32::MAX) {
                let (axis, cut) = (best.1, best.2);
                let scale = BINS as f32 / (chi[axis] - clo[axis]);
                let left = |it: &Item| ((((it.lo[axis] + it.hi[axis]) * 0.5 - clo[axis]) * scale) as usize).min(BINS - 1) <= cut;
                let (mut i, mut j) = (0, count);
                while i < j {
                    if left(&part[i]) {
                        i += 1;
                    } else {
                        j -= 1;
                        part.swap(i, j);
                    }
                }
                split = Some(i);
            } else if count > 4 * leaf {
                // All their middles in one place: halve them as they come.
                split = Some(count / 2);
            }
        }
        match split {
            Some(k) if k > 0 && k < count => {
                let child = nodes.len();
                nodes.push(Node { lo: [0.0; 3], first: 0, hi: [0.0; 3], count: 0 });
                nodes.push(Node { lo: [0.0; 3], first: 0, hi: [0.0; 3], count: 0 });
                nodes[n].first = child as u32;
                nodes[n].count = 0;
                todo.push((child, first, k));
                todo.push((child + 1, first + k, count - k));
            }
            _ => {
                nodes[n].first = first as u32;
                nodes[n].count = count as u32;
            }
        }
    }
    nodes
}

/// Where a ray is inside a box, if anywhere between `tmin` and `tmax`: where it comes in.
#[inline]
fn slab(lo: &V3, hi: &V3, o: &V3, inv: &V3, tmin: f32, tmax: f32) -> Option<f32> {
    let (mut t0, mut t1) = (tmin, tmax);
    for k in 0..3 {
        let (a, b) = ((lo[k] - o[k]) * inv[k], (hi[k] - o[k]) * inv[k]);
        // (min and max this way round ignore a NaN from 0 times infinity.)
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
    }
    (t0 <= t1).then_some(t0)
}

/// One over each part of a direction (a huge number for a part that is 0).
fn inverse(d: V3) -> V3 {
    d.map(|v| if v.abs() > 1e-20 { 1.0 / v } else { 1e20f32.copysign(v) })
}

/// A triangle's three corners.
#[derive(Clone, Copy)]
struct Tri {
    a: V3,
    b: V3,
    c: V3,
}

/// A ray made ready for the watertight triangle test: which axis it runs along most (z),
/// the other two in an order that keeps the triangle's winding, and the shear that lays
/// the ray along z.
struct Along {
    kx: usize,
    ky: usize,
    kz: usize,
    sx: f32,
    sy: f32,
    sz: f32,
}

impl Along {
    fn new(d: V3) -> Along {
        let kz = if d[0].abs() > d[1].abs() { if d[0].abs() > d[2].abs() { 0 } else { 2 } } else if d[1].abs() > d[2].abs() { 1 } else { 2 };
        let (mut kx, mut ky) = ((kz + 1) % 3, (kz + 2) % 3);
        if d[kz] < 0.0 {
            core::mem::swap(&mut kx, &mut ky);
        }
        Along { kx, ky, kz, sx: d[kx] / d[kz], sy: d[ky] / d[kz], sz: 1.0 / d[kz] }
    }

    /// The ray from `o` against a triangle: how far (in units of the direction), the
    /// weights of its second and third corners, and whether the side its corners go
    /// counter-clockwise on was hit.
    #[inline]
    fn hit(&self, o: &V3, tri: &Tri) -> Option<(f32, [f32; 2], bool)> {
        let (a, b, c) = (math::sub(tri.a, *o), math::sub(tri.b, *o), math::sub(tri.c, *o));
        let (ax, ay) = (a[self.kx] - self.sx * a[self.kz], a[self.ky] - self.sy * a[self.kz]);
        let (bx, by) = (b[self.kx] - self.sx * b[self.kz], b[self.ky] - self.sy * b[self.kz]);
        let (cx, cy) = (c[self.kx] - self.sx * c[self.kz], c[self.ky] - self.sy * c[self.kz]);
        // Which side of each edge the origin (now 0, 0) is on.
        let (mut u, mut v, mut w) = (cx * by - cy * bx, ax * cy - ay * cx, bx * ay - by * ax);
        if u == 0.0 || v == 0.0 || w == 0.0 {
            // On an edge as far as single precision can tell: decide it in double.
            u = (cx as f64 * by as f64 - cy as f64 * bx as f64) as f32;
            v = (ax as f64 * cy as f64 - ay as f64 * cx as f64) as f32;
            w = (bx as f64 * ay as f64 - by as f64 * ax as f64) as f32;
        }
        if (u < 0.0 || v < 0.0 || w < 0.0) && (u > 0.0 || v > 0.0 || w > 0.0) {
            return None;
        }
        let det = u + v + w;
        if det == 0.0 {
            return None;
        }
        let t = (u * a[self.kz] + v * b[self.kz] + w * c[self.kz]) * self.sz / det;
        Some((t, [v / det, w / det], det > 0.0))
    }
}

/// A bottom-level acceleration structure: a mesh's triangles under a tree of boxes.
pub struct Blas {
    nodes: Vec<Node>,
    tris: Vec<Tri>,
    /// Each triangle's place in the mesh's index list.
    ids: Vec<u32>,
    pub lo: V3,
    pub hi: V3,
}

impl Blas {
    /// From a mesh's points and its triangles (three indices each; ones that point outside
    /// the list, or have no area, are left out).
    pub fn build(positions: &[V3], indices: &[u32]) -> Blas {
        let mut items = Vec::with_capacity(indices.len() / 3);
        for (k, f) in indices.chunks_exact(3).enumerate() {
            let (Some(a), Some(b), Some(c)) = (positions.get(f[0] as usize), positions.get(f[1] as usize), positions.get(f[2] as usize)) else { continue };
            let n = math::cross(math::sub(*b, *a), math::sub(*c, *a));
            if !(math::dot(n, n) > 0.0) {
                continue;
            }
            let (mut lo, mut hi) = (*a, *a);
            grow(&mut lo, &mut hi, *b, *b);
            grow(&mut lo, &mut hi, *c, *c);
            items.push(Item { lo, hi, id: k as u32 });
        }
        let nodes = build(&mut items, 4);
        let tris = items
            .iter()
            .map(|it| {
                let f = &indices[it.id as usize * 3..];
                Tri { a: positions[f[0] as usize], b: positions[f[1] as usize], c: positions[f[2] as usize] }
            })
            .collect();
        let (lo, hi) = if items.is_empty() { ([0.0; 3], [0.0; 3]) } else { (nodes[0].lo, nodes[0].hi) };
        Blas { nodes, tris, ids: items.iter().map(|it| it.id).collect(), lo, hi }
    }

    pub fn triangles(&self) -> usize {
        self.tris.len()
    }

    /// The nearest hit of a ray in the mesh's own space between `tmin` and `tmax` (or any
    /// hit, with `TERMINATE_ON_FIRST_HIT`): how far, the two weights, which triangle, and
    /// whether its front was hit.
    pub fn trace(&self, o: V3, d: V3, tmin: f32, tmax: f32, flags: u32) -> Option<(f32, [f32; 2], u32, bool)> {
        if self.tris.is_empty() || d == [0.0; 3] {
            return None;
        }
        let inv = inverse(d);
        let along = Along::new(d);
        let mut best: Option<(f32, [f32; 2], u32, bool)> = None;
        let mut far = tmax;
        let mut stack = [0u32; 64];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let node = &self.nodes[stack[top] as usize];
            if slab(&node.lo, &node.hi, &o, &inv, tmin, far).is_none() {
                continue;
            }
            if node.count == 0 {
                // The nearer child first (it's looked at last pushed), so the further one
                // can often be skipped.
                let (a, b) = (node.first, node.first + 1);
                let (na, nb) = (&self.nodes[a as usize], &self.nodes[b as usize]);
                let ta = slab(&na.lo, &na.hi, &o, &inv, tmin, far);
                let tb = slab(&nb.lo, &nb.hi, &o, &inv, tmin, far);
                if top + 2 > stack.len() {
                    continue;
                }
                match (ta, tb) {
                    (Some(x), Some(y)) => {
                        let (near, further) = if x <= y { (a, b) } else { (b, a) };
                        stack[top] = further;
                        stack[top + 1] = near;
                        top += 2;
                    }
                    (Some(_), None) => {
                        stack[top] = a;
                        top += 1;
                    }
                    (None, Some(_)) => {
                        stack[top] = b;
                        top += 1;
                    }
                    (None, None) => {}
                }
                continue;
            }
            for k in node.first as usize..(node.first + node.count) as usize {
                let Some((t, bary, front)) = along.hit(&o, &self.tris[k]) else { continue };
                if (!front && flags & CULL_BACK_FACING != 0) || (front && flags & CULL_FRONT_FACING != 0) {
                    continue;
                }
                if t > tmin && t < far {
                    far = t;
                    best = Some((t, bary, self.ids[k], front));
                    if flags & TERMINATE_ON_FIRST_HIT != 0 {
                        return best;
                    }
                }
            }
        }
        best
    }
}

/// VkAccelerationStructureInstanceKHR: a mesh standing somewhere in the world.
#[derive(Clone)]
pub struct Instance {
    pub blas: Arc<Blas>,
    /// From the mesh's space to the world.
    pub transform: Mat4,
    /// The application's own number for it (`gl_InstanceCustomIndexEXT`).
    pub custom: u32,
    /// Rays see it if their mask shares a bit with this.
    pub mask: u8,
}

struct Placed {
    blas: Arc<Blas>,
    /// From the world into the mesh's space.
    inverse: Mat4,
    custom: u32,
    mask: u8,
    /// Its place in the list given.
    id: u32,
}

/// A top-level acceleration structure: the scene rays are traced against.
pub struct Tlas {
    nodes: Vec<Node>,
    placed: Vec<Placed>,
    pub lo: V3,
    pub hi: V3,
}

impl Tlas {
    /// From the instances (ones whose matrix can't be undone, squashed flat, are left out).
    pub fn build(instances: &[Instance]) -> Tlas {
        let mut items = Vec::with_capacity(instances.len());
        let mut inverses = Vec::with_capacity(instances.len());
        for (k, i) in instances.iter().enumerate() {
            let Some(inv) = invert_affine(&i.transform) else {
                inverses.push(Mat4::IDENTITY);
                continue;
            };
            inverses.push(inv);
            if i.blas.triangles() == 0 {
                continue;
            }
            // The world box of the mesh's box's eight corners.
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for c in 0..8 {
                let p = i.transform.point([if c & 1 == 0 { i.blas.lo[0] } else { i.blas.hi[0] }, if c & 2 == 0 { i.blas.lo[1] } else { i.blas.hi[1] }, if c & 4 == 0 { i.blas.lo[2] } else { i.blas.hi[2] }]);
                grow(&mut lo, &mut hi, p, p);
            }
            items.push(Item { lo, hi, id: k as u32 });
        }
        let nodes = build(&mut items, 1);
        let placed = items.iter().map(|it| { let i = &instances[it.id as usize]; Placed { blas: i.blas.clone(), inverse: inverses[it.id as usize], custom: i.custom, mask: i.mask, id: it.id } }).collect();
        let (lo, hi) = if items.is_empty() { ([0.0; 3], [0.0; 3]) } else { (nodes[0].lo, nodes[0].hi) };
        Tlas { nodes, placed, lo, hi }
    }

    pub fn instances(&self) -> usize {
        self.placed.len()
    }

    /// The nearest thing the ray hits (with `TERMINATE_ON_FIRST_HIT`: the first found),
    /// among instances whose mask shares a bit with `mask`.
    pub fn trace(&self, ray: &Ray, flags: u32, mask: u8) -> Option<Hit> {
        if self.placed.is_empty() {
            return None;
        }
        let inv = inverse(ray.dir);
        let mut best: Option<Hit> = None;
        let mut far = ray.tmax;
        let mut stack = [0u32; 64];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let node = &self.nodes[stack[top] as usize];
            if slab(&node.lo, &node.hi, &ray.origin, &inv, ray.tmin, far).is_none() {
                continue;
            }
            if node.count == 0 {
                let (a, b) = (node.first, node.first + 1);
                let (na, nb) = (&self.nodes[a as usize], &self.nodes[b as usize]);
                let ta = slab(&na.lo, &na.hi, &ray.origin, &inv, ray.tmin, far);
                let tb = slab(&nb.lo, &nb.hi, &ray.origin, &inv, ray.tmin, far);
                if top + 2 > stack.len() {
                    continue;
                }
                match (ta, tb) {
                    (Some(x), Some(y)) => {
                        let (near, further) = if x <= y { (a, b) } else { (b, a) };
                        stack[top] = further;
                        stack[top + 1] = near;
                        top += 2;
                    }
                    (Some(_), None) => {
                        stack[top] = a;
                        top += 1;
                    }
                    (None, Some(_)) => {
                        stack[top] = b;
                        top += 1;
                    }
                    (None, None) => {}
                }
                continue;
            }
            for p in &self.placed[node.first as usize..(node.first + node.count) as usize] {
                if p.mask & mask == 0 {
                    continue;
                }
                // The same ray in the mesh's space: distances along it stay the same.
                let o = p.inverse.point(ray.origin);
                let d = p.inverse.direction(ray.dir);
                if let Some((t, bary, primitive, front)) = p.blas.trace(o, d, ray.tmin, far, flags) {
                    far = t;
                    best = Some(Hit { t, instance: p.id, custom: p.custom, primitive, bary, front });
                    if flags & TERMINATE_ON_FIRST_HIT != 0 {
                        return best;
                    }
                }
            }
        }
        best
    }

    /// Whether anything is in the ray's way (a shadow ray).
    pub fn occluded(&self, ray: &Ray, mask: u8) -> bool {
        self.trace(ray, TERMINATE_ON_FIRST_HIT, mask).is_some()
    }
}

/// The matrix that undoes one made of turning, stretching and moving (its last row 0 0 0 1).
pub fn invert_affine(m: &Mat4) -> Option<Mat4> {
    let a = |r: usize, c: usize| m.0[c][r];
    let det = a(0, 0) * (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0)) + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0));
    if !(det.abs() > 1e-30) {
        return None;
    }
    let id = 1.0 / det;
    // The inverse of the 3 x 3 part, a row at a time.
    let r = [
        [(a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) * id, (a(0, 2) * a(2, 1) - a(0, 1) * a(2, 2)) * id, (a(0, 1) * a(1, 2) - a(0, 2) * a(1, 1)) * id],
        [(a(1, 2) * a(2, 0) - a(1, 0) * a(2, 2)) * id, (a(0, 0) * a(2, 2) - a(0, 2) * a(2, 0)) * id, (a(0, 2) * a(1, 0) - a(0, 0) * a(1, 2)) * id],
        [(a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0)) * id, (a(0, 1) * a(2, 0) - a(0, 0) * a(2, 1)) * id, (a(0, 0) * a(1, 1) - a(0, 1) * a(1, 0)) * id],
    ];
    let t = [a(0, 3), a(1, 3), a(2, 3)];
    let mut out = Mat4::IDENTITY;
    for row in 0..3 {
        for col in 0..3 {
            out.0[col][row] = r[row][col];
        }
        out.0[3][row] = -(r[row][0] * t[0] + r[row][1] * t[1] + r[row][2] * t[2]);
    }
    Some(out)
}

/// The matrix for normals that goes with a matrix for points: the inverse's transpose (the
/// same turning, one over the stretching), without the moving.
pub fn normal_matrix(m: &Mat4) -> Mat4 {
    let Some(inv) = invert_affine(m) else { return Mat4::IDENTITY };
    let mut out = Mat4::IDENTITY;
    for r in 0..3 {
        for c in 0..3 {
            out.0[c][r] = inv.0[r][c];
        }
    }
    out
}
