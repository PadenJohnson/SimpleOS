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

/// Four boxes side by side: a node of the four-wide tree (each axis's lows and highs as four
/// numbers, so one test in the processor's vector registers asks a ray about all four).
#[derive(Clone, Copy)]
struct Wide {
    lo: [[f32; 4]; 3],
    hi: [[f32; 4]; 3],
    /// Each child: a wide node's index, or a leaf's first item ...
    child: [u32; 4],
    /// ... and 0 for a node, else how many items the leaf holds.
    count: [u32; 4],
    /// Which of the four are there (bits 0 to 3).
    used: u32,
}

const NO_WIDE: Wide = Wide { lo: [[0.0; 4]; 3], hi: [[0.0; 4]; 3], child: [0; 4], count: [0; 4], used: 0 };

/// The binary tree made four-wide, as Embree's BVH4 is: under each node its four biggest
/// descendants. Half as many steps down, and four boxes asked at once.
fn widen(nodes: &[Node], items: usize) -> Vec<Wide> {
    let mut out = vec![NO_WIDE];
    if items == 0 {
        return out;
    }
    let area = |k: usize| half_area(nodes[k].lo, nodes[k].hi);
    let mut todo = vec![(0usize, 0usize)];
    while let Some((b, w)) = todo.pop() {
        let mut kids: Vec<usize> = if nodes[b].count == 0 { vec![nodes[b].first as usize, nodes[b].first as usize + 1] } else { vec![b] };
        // (Open up the biggest node among them until there are four.)
        while kids.len() < 4 {
            let Some(i) = (0..kids.len()).filter(|&i| nodes[kids[i]].count == 0).max_by(|&a, &c| area(kids[a]).total_cmp(&area(kids[c]))) else { break };
            let k = kids.swap_remove(i);
            kids.push(nodes[k].first as usize);
            kids.push(nodes[k].first as usize + 1);
        }
        for (slot, &k) in kids.iter().enumerate() {
            for a in 0..3 {
                out[w].lo[a][slot] = nodes[k].lo[a];
                out[w].hi[a][slot] = nodes[k].hi[a];
            }
            out[w].used |= 1 << slot;
            if nodes[k].count == 0 {
                let nw = out.len();
                out.push(NO_WIDE);
                out[w].child[slot] = nw as u32;
                out[w].count[slot] = 0;
                todo.push((k, nw));
            } else {
                out[w].child[slot] = nodes[k].first;
                out[w].count[slot] = nodes[k].count;
            }
        }
    }
    out
}

/// A ray from `o` (`inv`: one over each part of its direction) through the four-wide tree
/// between `tmin` and `far`, the nearer boxes first, each leaf it reaches handed to `leaf`
/// (with its first item and how many), which may bring `far` nearer or say to stop.
/// Boxes entered beyond `far` are passed over.
#[inline]
fn walk(wide: &[Wide], o: V3, inv: V3, tmin: f32, far: &mut f32, mut leaf: impl FnMut(u32, u32, &mut f32) -> bool) {
    use crate::math::f4::*;
    let (ox, oy, oz) = (splat(o[0]), splat(o[1]), splat(o[2]));
    let (ix, iy, iz) = (splat(inv[0]), splat(inv[1]), splat(inv[2]));
    let near_limit = splat(tmin);
    // (A child, its leaf's size (0: a node), where the ray comes into its box. Left
    // unfilled: only what's been pushed is read, and filling 1.5 KiB for every ray costs.)
    let mut stack: [core::mem::MaybeUninit<(u32, u32, f32)>; 128] = [const { core::mem::MaybeUninit::uninit() }; 128];
    stack[0].write((0, 0, tmin));
    let mut top = 1;
    while top > 0 {
        top -= 1;
        // SAFETY: entries below `top` have all been written.
        let (c, n, t) = unsafe { stack[top].assume_init() };
        if t > *far {
            continue;
        }
        if n != 0 {
            if leaf(c, n, far) {
                return;
            }
            continue;
        }
        let node = &wide[c as usize];
        let slabs = |lo: &[f32; 4], hi: &[f32; 4], o: F4, i: F4| (mul(sub(load(lo, 0), o), i), mul(sub(load(hi, 0), o), i));
        let (ax, bx) = slabs(&node.lo[0], &node.hi[0], ox, ix);
        let (ay, by) = slabs(&node.lo[1], &node.hi[1], oy, iy);
        let (az, bz) = slabs(&node.lo[2], &node.hi[2], oz, iz);
        let enter = max(max(min(ax, bx), min(ay, by)), max(min(az, bz), near_limit));
        let leave = min(min(max(ax, bx), max(ay, by)), min(max(az, bz), splat(*far)));
        let mut hit = bits(le(enter, leave)) & node.used;
        if hit == 0 {
            continue;
        }
        let at = store(enter);
        // The children hit, the furthest pushed first so the nearest comes off next.
        let mut kids = [(0u32, 0u32, 0f32); 4];
        let mut k = 0;
        while hit != 0 {
            let i = hit.trailing_zeros() as usize;
            hit &= hit - 1;
            kids[k] = (node.child[i], node.count[i], at[i]);
            k += 1;
        }
        for a in 1..k {
            let mut b = a;
            while b > 0 && kids[b - 1].2 < kids[b].2 {
                kids.swap(b - 1, b);
                b -= 1;
            }
        }
        if top + k > stack.len() {
            continue;
        }
        for kid in &kids[..k] {
            stack[top].write(*kid);
            top += 1;
        }
    }
}

/// Where a ray is inside a box, if anywhere between `tmin` and `tmax`: where it comes in.
#[inline]
#[allow(dead_code)]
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
    wide: Vec<Wide>,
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
        Blas { wide: widen(&nodes, items.len()), tris, ids: items.iter().map(|it| it.id).collect(), lo, hi }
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
        walk(&self.wide, o, inv, tmin, &mut far, |first, count, far| {
            for k in first as usize..(first + count) as usize {
                let Some((t, bary, front)) = along.hit(&o, &self.tris[k]) else { continue };
                if (!front && flags & CULL_BACK_FACING != 0) || (front && flags & CULL_FRONT_FACING != 0) {
                    continue;
                }
                if t > tmin && t < *far {
                    *far = t;
                    best = Some((t, bary, self.ids[k], front));
                    if flags & TERMINATE_ON_FIRST_HIT != 0 {
                        return true;
                    }
                }
            }
            false
        });
        best
    }
}

/// The four-wide tree against trying every triangle, for rays through a ring from all
/// around (for the kernel's `selftest=rays`, which runs it with a PC's SSE): how many of
/// `rays` found the same nearest triangle at the same distance, and how many hit at all.
pub fn check_tree(rays: u32) -> (u32, u32) {
    let ring = super::mesh::Mesh::torus(1.0, 0.4, 48, 24);
    let positions: Vec<V3> = ring.vertices.iter().map(|v| v.pos).collect();
    let blas = Blas::build(&positions, &ring.indices);
    let tris: Vec<Tri> = ring.indices.chunks_exact(3).map(|f| Tri { a: positions[f[0] as usize], b: positions[f[1] as usize], c: positions[f[2] as usize] }).collect();
    let mut seed = 0x2545_f491u32;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed >> 8) as f32 / 16_777_216.0 * 2.0 - 1.0
    };
    let (mut same, mut hits) = (0, 0);
    for _ in 0..rays {
        let o = math::scale([next(), next(), next()], 3.0);
        let target = math::scale([next(), next(), next()], 0.8);
        let d = math::sub(target, o);
        let along = Along::new(d);
        let mut best: Option<(f32, u32)> = None;
        for (k, t) in tris.iter().enumerate() {
            if let Some((tt, _, _)) = along.hit(&o, t) {
                if tt > 0.0 && best.is_none_or(|b| tt < b.0) {
                    best = Some((tt, k as u32));
                }
            }
        }
        let tree = blas.trace(o, d, 0.0, f32::MAX, 0);
        let agree = match (best, tree) {
            (None, None) => true,
            (Some((t, k)), Some((t2, _, k2, _))) => k == k2 && (t - t2).abs() <= 1e-5 * t.max(1.0),
            _ => false,
        };
        same += agree as u32;
        hits += best.is_some() as u32;
    }
    (same, hits)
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
    /// From the world into the mesh's space, and back.
    inverse: Mat4,
    transform: Mat4,
    custom: u32,
    mask: u8,
    /// Its place in the list given.
    id: u32,
}

/// A top-level acceleration structure: the scene rays are traced against.
pub struct Tlas {
    wide: Vec<Wide>,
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
        let placed = items.iter().map(|it| { let i = &instances[it.id as usize]; Placed { blas: i.blas.clone(), inverse: inverses[it.id as usize], transform: i.transform, custom: i.custom, mask: i.mask, id: it.id } }).collect();
        let (lo, hi) = if items.is_empty() { ([0.0; 3], [0.0; 3]) } else { (nodes[0].lo, nodes[0].hi) };
        Tlas { wide: widen(&nodes, items.len()), placed, lo, hi }
    }

    pub fn instances(&self) -> usize {
        self.placed.len()
    }

    /// The instances placed: each one's place in the list given, its own number, and its
    /// matrix (from the mesh's space to the world).
    pub fn placed(&self) -> impl Iterator<Item = (u32, u32, &Mat4)> + '_ {
        self.placed.iter().map(|p| (p.id, p.custom, &p.transform))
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
        walk(&self.wide, ray.origin, inv, ray.tmin, &mut far, |first, count, far| {
            for p in &self.placed[first as usize..(first + count) as usize] {
                if p.mask & mask == 0 {
                    continue;
                }
                // The same ray in the mesh's space: distances along it stay the same.
                let o = p.inverse.point(ray.origin);
                let d = p.inverse.direction(ray.dir);
                if let Some((t, bary, primitive, front)) = p.blas.trace(o, d, ray.tmin, *far, flags) {
                    *far = t;
                    best = Some(Hit { t, instance: p.id, custom: p.custom, primitive, bary, front });
                    if flags & TERMINATE_ON_FIRST_HIT != 0 {
                        return true;
                    }
                }
            }
            false
        });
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
