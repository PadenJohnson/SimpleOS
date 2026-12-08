//! What the experiments drawn in 3D share (they're drawn on the 3D core's stage,
//! `g3d::stage`): the picture handed over, sticks between two points, a solid's mesh from
//! its faces, which body the pointer is on, a gentle noise, the wood and grass the scenes
//! stand on, and glowing things (halos, trails).

use alloc::vec;
use alloc::vec::Vec;

use crate::g3d::math::{self, Mat4, V3};
use crate::g3d::mesh::{Mesh, Vertex};
use crate::g3d::stage::{Look, Stage};
use crate::g3d::{Blend, Compare, Cull, Pipeline, Shader, Texture, Varyings, V4};
use crate::math::par::{self, Shared};
use crate::math::rigid3::{Body, Hull, Shape};
use crate::math::seq::{hash, unit};

/// The picture is done: onto `out` (`w` by `h`), each pixel's top byte `mark`.
pub fn finish(stage: &mut Stage, out: &mut [u32], w: usize, h: usize, mark: u32) {
    stage.end();
    stage.show_into(out, w, h, 0, 0, mark);
}

/// The ground: a picture of it `size` across round the middle, and beyond that, out to
/// the horizon, its average colour.
pub fn ground(stage: &mut Stage, picture: &Texture, size: f32) {
    let n = picture.px.len().max(1) as u64;
    let (mut r, mut g, mut b) = (0u64, 0u64, 0u64);
    for &p in picture.px.iter() {
        r += ((p >> 16) & 255) as u64;
        g += ((p >> 8) & 255) as u64;
        b += (p & 255) as u64;
    }
    let average = ((r / n) << 16 | (g / n) << 8 | (b / n)) as u32;
    stage.put(&crate::g3d::stage::plate(800.0, 800.0), &Mat4::IDENTITY, &Look::plain(average).shiny(0.0));
    stage.behind();
    stage.put(&crate::g3d::stage::plate(size, size), &Mat4::IDENTITY, &Look::with(picture).shiny(0.0));
    stage.behind();
}

/// A flat rectangle on the ground, its middle at the origin, its picture repeating every
/// `tile` (for a look `.tiled()`).
pub fn floor(w: f32, d: f32, tile: f32) -> Mesh {
    let mut m = crate::g3d::stage::plate(w, d);
    for v in m.vertices.iter_mut() {
        v.uv = [v.pos[0] / tile, -v.pos[1] / tile];
    }
    m
}

/// The matrix that takes a drum of radius 1 standing from z = 0 to z = 1 (`stage::drum(1.0,
/// 1.0, 1.0, n)`) to a stick from `a` to `b` of radius `r`.
pub fn stick(a: V3, b: V3, r: f32) -> Mat4 {
    let d = math::sub(b, a);
    let l = math::length(d).max(1e-6);
    let z = math::scale(d, 1.0 / l);
    let x = math::normalize(math::cross(if z[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] }, z));
    let y = math::cross(z, x);
    Mat4([[x[0] * r, x[1] * r, x[2] * r, 0.0], [y[0] * r, y[1] * r, y[2] * r, 0.0], [z[0] * l, z[1] * l, z[2] * l, 0.0], [a[0], a[1], a[2], 1.0]])
}

/// A convex solid's mesh: each face flat, its corners in a fan.
pub fn hull_mesh(h: &Hull) -> Mesh {
    let mut m = Mesh::default();
    for f in 0..h.faces.len() {
        let n = h.faces[f].normal;
        let n = [n[0] as f32, n[1] as f32, n[2] as f32];
        let base = m.vertices.len() as u32;
        let corners = h.corners(f);
        for &c in corners {
            let p = h.pts[c as usize];
            m.vertices.push(Vertex { pos: [p[0] as f32, p[1] as f32, p[2] as f32], normal: n, uv: [0.0, 0.0] });
        }
        for k in 1..corners.len().saturating_sub(1) as u32 {
            m.indices.extend_from_slice(&[base, base + k, base + k + 1]);
        }
    }
    m
}

/// A box of this size (whole width, depth and height) with every edge bevelled `cut` (for
/// the physics as well as the eye: rounded corners rock and settle as wood does).
pub fn bevelled_box(size: [f64; 3], cut: f64) -> Hull {
    let h = [size[0] / 2.0, size[1] / 2.0, size[2] / 2.0];
    let cut = cut.min(h[0] * 0.45).min(h[1] * 0.45).min(h[2] * 0.45);
    let mut pts = Vec::with_capacity(24);
    for k in 0..8 {
        let s = [if k & 1 == 0 { -1.0 } else { 1.0 }, if k & 2 == 0 { -1.0 } else { 1.0 }, if k & 4 == 0 { -1.0 } else { 1.0 }];
        for axis in 0..3 {
            let mut p = [s[0] * h[0], s[1] * h[1], s[2] * h[2]];
            p[axis] -= s[axis] * cut;
            pts.push(p);
        }
    }
    Hull::build(&pts).unwrap_or_else(|| Hull::block(size))
}

/// How far along the line from `o` (direction `d`, one long) it first meets the body, if it
/// does.
pub fn ray_body(b: &Body, o: V3, d: V3) -> Option<f32> {
    let o64 = [o[0] as f64, o[1] as f64, o[2] as f64];
    let d64 = [d[0] as f64, d[1] as f64, d[2] as f64];
    match &b.shape {
        Shape::Ball(r) => {
            let c = [o64[0] - b.pos[0], o64[1] - b.pos[1], o64[2] - b.pos[2]];
            let bb = c[0] * d64[0] + c[1] * d64[1] + c[2] * d64[2];
            let cc = c[0] * c[0] + c[1] * c[1] + c[2] * c[2] - r * r;
            let disc = bb * bb - cc;
            if disc < 0.0 {
                return None;
            }
            let t = -bb - libm::sqrt(disc);
            (t > 0.0).then_some(t as f32)
        }
        Shape::Hull(h) => {
            // In the body's own frame: inside every face's plane at once.
            let lo = b.local(o64);
            let far = b.local([o64[0] + d64[0], o64[1] + d64[1], o64[2] + d64[2]]);
            let ld = [far[0] - lo[0], far[1] - lo[1], far[2] - lo[2]];
            let (mut t0, mut t1) = (0.0f64, f64::MAX);
            for f in &h.faces {
                let n = f.normal;
                let along = n[0] * ld[0] + n[1] * ld[1] + n[2] * ld[2];
                let gap = f.offset - (n[0] * lo[0] + n[1] * lo[1] + n[2] * lo[2]);
                if along.abs() < 1e-12 {
                    if gap < 0.0 {
                        return None;
                    }
                    continue;
                }
                let t = gap / along;
                if along < 0.0 {
                    t0 = t0.max(t);
                } else {
                    t1 = t1.min(t);
                }
                if t0 > t1 {
                    return None;
                }
            }
            Some(t0 as f32)
        }
        Shape::Floor => None,
    }
}

/// The body nearest along a pixel's line of sight that moves, and where on it the line
/// meets it.
pub fn body_at(stage: &Stage, bodies: &[Body], x: f32, y: f32) -> Option<(usize, V3)> {
    let (o, d) = stage.ray(x, y);
    let mut best: Option<(usize, f32)> = None;
    for (i, b) in bodies.iter().enumerate() {
        if !b.moves() || b.off {
            continue;
        }
        if let Some(t) = ray_body(b, o, d) {
            if best.map_or(true, |(_, bt)| t < bt) {
                best = Some((i, t));
            }
        }
    }
    best.map(|(i, t)| (i, math::add(o, math::scale(d, t))))
}

/// The point nearest the pointer on the screen of those given, within `reach` pixels.
pub fn nearest_on_screen(stage: &Stage, points: impl Iterator<Item = V3>, x: f32, y: f32, reach: f32) -> Option<usize> {
    let mut best = (reach * reach, None);
    for (i, p) in points.enumerate() {
        if let Some((sx, sy)) = stage.spot(p) {
            let d = (sx - x) * (sx - x) + (sy - y) * (sy - y);
            if d < best.0 {
                best = (d, Some(i));
            }
        }
    }
    best.1
}

/// A smooth noise from 0 to 1 that changes about once a unit (values at whole numbers mixed
/// smoothly between), the same everywhere for the same `seed`.
pub fn noise(x: f32, y: f32, seed: u32) -> f32 {
    let (fx, fy) = (libm::floorf(x), libm::floorf(y));
    let (ix, iy) = (fx as i32, fy as i32);
    let (tx, ty) = (x - fx, y - fy);
    let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let at = |i: i32, j: i32| unit(hash(seed ^ hash(i as u32 ^ hash(j as u32 ^ 0x2545_f491))));
    let top = at(ix, iy) + (at(ix + 1, iy) - at(ix, iy)) * sx;
    let low = at(ix, iy + 1) + (at(ix + 1, iy + 1) - at(ix, iy + 1)) * sx;
    top + (low - top) * sy
}

/// Noise at several sizes added (each half the size and half as strong as the last), 0 to 1.
pub fn layered(x: f32, y: f32, seed: u32, layers: u32) -> f32 {
    let (mut sum, mut weight, mut k, mut total) = (0.0, 1.0, 1.0, 0.0);
    for l in 0..layers {
        sum += noise(x * k, y * k, seed.wrapping_add(l * 0x9e37)) * weight;
        total += weight;
        weight *= 0.5;
        k *= 2.0;
    }
    sum / total
}

/// A picture `w` by `h` made a row at a time on every core: `f(x, y)` gives each pixel's
/// colour (0xRRGGBB).
pub fn picture(w: usize, h: usize, f: &(dyn Fn(usize, usize) -> u32 + Sync)) -> Texture {
    let mut px = vec![0u32; w * h];
    let dst = Shared(px.as_mut_ptr());
    par::run(h.div_ceil(8), &|part| {
        let dst = &dst;
        for y in part * 8..((part + 1) * 8).min(h) {
            for x in 0..w {
                // SAFETY: each part writes only its own rows.
                unsafe { *dst.0.add(y * w + x) = 0xFF00_0000 | f(x, y) };
            }
        }
    });
    Texture::new(w, h, px)
}

pub fn rgb_f(r: f32, g: f32, b: f32) -> u32 {
    let c = |v: f32| (v.clamp(0.0, 255.0) as u32) & 255;
    c(r) << 16 | c(g) << 8 | c(b)
}

/// Pale wooden boards, running across, `boards` of them down the picture.
pub fn wood(w: usize, h: usize, boards: usize, seed: u32) -> Texture {
    let bh = h as f32 / boards.max(1) as f32;
    picture(w, h, &|x, y| {
        let b = (y as f32 / bh) as u32;
        let tone = 0.86 + 0.2 * unit(hash(seed ^ b.wrapping_mul(0x51ed)));
        // The grain: bands bent by a slow noise, finer streaks along the board.
        let (fx, fy) = (x as f32 / w as f32, y as f32 / bh);
        let bend = layered(fx * 3.0, fy * 0.7 + b as f32 * 7.0, seed ^ 0x77, 3);
        let band = libm::sinf((fy * 9.0 + bend * 7.0) * core::f32::consts::TAU * 0.5);
        let streak = noise(fx * 160.0, fy * 6.0 + b as f32 * 31.0, seed ^ 0x1234);
        let g = (0.93 + 0.05 * band + 0.06 * (streak - 0.5)) * tone;
        // A dark line where two boards meet, and where boards end.
        let seam_y = (y as f32 - b as f32 * bh).min((b as f32 + 1.0) * bh - y as f32);
        let e = fx * 2.0 + unit(hash(b ^ seed)) * 2.0;
        let end = e - libm::floorf(e);
        let seam = if seam_y < 1.5 || end < 0.004 { 0.62 } else { 1.0 };
        rgb_f(212.0 * g * seam, 176.0 * g * seam, 132.0 * g * seam)
    })
}

/// Grass, seen from above: blades of a few greens over darker ground.
pub fn grass(w: usize, h: usize, seed: u32) -> Texture {
    picture(w, h, &|x, y| {
        let (fx, fy) = (x as f32, y as f32);
        let patch = layered(fx / 90.0, fy / 90.0, seed, 3);
        let blade = unit(hash(seed ^ hash(x as u32 ^ hash(y as u32))));
        let fine = noise(fx / 3.0, fy / 7.0, seed ^ 0x5151);
        let lit = 0.72 + 0.28 * fine + 0.12 * (blade - 0.5);
        let (r, g, b) = (70.0 + 50.0 * patch, 118.0 + 40.0 * patch, 52.0 + 10.0 * patch);
        rgb_f(r * lit, g * lit, b * lit)
    })
}

/// Points spread evenly over a ball's surface (`n` of them, Fibonacci's spiral).
pub fn sphere_points(n: usize) -> Vec<V3> {
    (0..n)
        .map(|i| {
            let z = 1.0 - (2 * i + 1) as f32 / n as f32;
            let r = libm::sqrtf((1.0 - z * z).max(0.0));
            let a = i as f32 * 2.399_963;
            [r * libm::cosf(a), r * libm::sinf(a), z]
        })
        .collect()
}

/// A corner of something that shines by itself and adds its light to what's behind (a
/// halo, a trail, a spark): where it is and how much light of each colour (0 to 1).
#[derive(Clone, Copy)]
pub struct GlowVertex {
    pub pos: V3,
    pub light: [f32; 3],
}

struct Glow {
    mvp: Mat4,
}

impl Shader for Glow {
    type Vertex = GlowVertex;
    const VARYINGS: usize = 1;

    fn vertex(&self, v: &GlowVertex, out: &mut Varyings) -> V4 {
        out[0] = [v.light[0], v.light[1], v.light[2], 1.0];
        self.mvp.transform([v.pos[0], v.pos[1], v.pos[2], 1.0])
    }

    fn fragment(&self, var: &Varyings, _front: bool) -> Option<V4> {
        Some(var[0])
    }
}

/// Glowing triangles added to the picture (hidden behind solid things, hiding nothing).
pub fn glow(stage: &mut Stage, vertices: &[GlowVertex], indices: &[u32]) {
    if indices.is_empty() {
        return;
    }
    let pipe = Pipeline { cull: Cull::None, blend: Blend::Add, depth_write: false, depth_compare: Compare::LessOrEqual, ..Pipeline::SOLID };
    let shader = Glow { mvp: stage.view_proj() };
    stage.draw(&shader, &pipe, vertices, Some(indices));
}

/// A round glow facing the camera at `p`, `r` across, brightest in the middle.
pub fn halo(v: &mut Vec<GlowVertex>, ix: &mut Vec<u32>, stage: &Stage, p: V3, r: f32, light: [f32; 3]) {
    let (right, up, _) = stage.axes();
    let base = v.len() as u32;
    v.push(GlowVertex { pos: p, light });
    const N: u32 = 20;
    // A ring a third of the way out at a third of the light, then nothing at the edge: the
    // light falls off about as one over the distance does.
    for (k, (rr, f)) in [(0.3f32, 0.33f32), (1.0, 0.0)].into_iter().enumerate() {
        for i in 0..N {
            let a = i as f32 / N as f32 * core::f32::consts::TAU;
            let d = math::add(math::scale(right, libm::cosf(a) * r * rr), math::scale(up, libm::sinf(a) * r * rr));
            v.push(GlowVertex { pos: math::add(p, d), light: [light[0] * f, light[1] * f, light[2] * f] });
            let _ = k;
        }
    }
    for i in 0..N {
        let j = (i + 1) % N;
        ix.extend_from_slice(&[base, base + 1 + i, base + 1 + j]);
        ix.extend_from_slice(&[base + 1 + i, base + 1 + N + i, base + 1 + N + j, base + 1 + i, base + 1 + N + j, base + 1 + j]);
    }
}

/// A line through `points` facing the camera, `width` across (in the world), each point
/// with its light: a ribbon for a trail.
pub fn ribbon(v: &mut Vec<GlowVertex>, ix: &mut Vec<u32>, stage: &Stage, points: &[(V3, [f32; 3])], width: f32) {
    if points.len() < 2 {
        return;
    }
    let eye = stage.eye;
    let base = v.len() as u32;
    for k in 0..points.len() {
        let (p, light) = points[k];
        let along = math::sub(points[(k + 1).min(points.len() - 1)].0, points[k.saturating_sub(1)].0);
        let side = math::cross(along, math::sub(p, eye));
        let l = math::length(side);
        let side = if l > 1e-12 { math::scale(side, width * 0.5 / l) } else { [0.0; 3] };
        v.push(GlowVertex { pos: math::add(p, side), light });
        v.push(GlowVertex { pos: math::sub(p, side), light });
    }
    for k in 0..points.len() as u32 - 1 {
        let a = base + 2 * k;
        ix.extend_from_slice(&[a, a + 1, a + 2, a + 1, a + 3, a + 2]);
    }
}
