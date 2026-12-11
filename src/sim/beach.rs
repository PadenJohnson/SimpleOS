//! A beach: sand sloping up out of the sea, waves coming in, seen from the beach at four
//! times of day, with the sea worked out either of two ways, to show how they differ:
//!
//! - **Swell**: the open sea as most games draw it, waves of several lengths and directions
//!   added up, each travelling at deep water's speed for its length. Quick and lively, but it
//!   doesn't know the beach is there: the waves don't slow, steepen or break, and at the edge
//!   of the sand the water only rises and falls.
//! - **Surf**: the shallow-water equations (`math::shallow`) over the beach's own floor, a
//!   strip at a time across the shore: waves slow as the water shallows, crowd together and
//!   steepen until they break into foam (now and then throwing spray), run up the sand and
//!   drain back, leaving it wet and darker. Where a sandbar lies offshore they break on it
//!   first. (Not the tank's drops: a beach's worth of sea as drops would be millions.)
//!
//! The water is drawn by following the light at every point (as the pond's is): the sky
//! mirrored at the angle the eye meets it (Schlick's Fresnel), the sun's glitter off the
//! small ripples, and through the surface (Snell's law) the sand below, the sea taking the
//! red out of the light the further it goes (Beer and Lambert): turquoise over sand in the
//! shallows, deep blue further out. The light is morning's, noon's, sunset's or the moon's.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::view::{self, GlowVertex};
use super::Scene;
use crate::g3d::math::{self, V3};
use crate::g3d::mesh::{Mesh, Vertex};
use crate::g3d::stage::{Batch, Look, Stage};
use crate::g3d::{Pipeline, Shader, Texture, Varyings, V4};
use crate::math::geom::Mat4;
use crate::math::par::{self, Shared};
use crate::math::seq::{hash, unit};
use crate::math::shallow::{Channel, Spray};

/// The part of the shore worked out: from the open sea (x = 0) up the beach (metres), and
/// along the shore (it repeats beyond).
const LX: f32 = 60.0;
const W: f32 = 40.0;
const NX: usize = 160;
const NY: usize = 40;
/// Where the sand meets the sea at rest, and how steeply it rises (1 in 15).
const SHORE: f32 = 42.0;
const SLOPE: f32 = 1.0 / 15.0;
const G: f32 = 9.81;
/// How far the sea goes on out to the horizon.
const FAR: f32 = 2400.0;

/// How steeply the beach rises above the water's edge (its face: steeper, as real beaches'
/// are, where the swash has piled the sand).
const FACE: f32 = 1.0 / 9.0;

/// The beach's floor at (x, y): a gentle slope under the sea, steeper above the water's edge
/// (the two eased into each other), with a sandbar offshore that's higher in some places
/// than others.
fn bed(x: f32, y: f32) -> f32 {
    let bar = 0.5 * libm::expf(-((x - 27.0) / 3.5) * ((x - 27.0) / 3.5)) * (0.55 + 0.45 * libm::sinf(core::f32::consts::TAU * y / W));
    let d = x - SHORE;
    // (Over 4 m either side of the edge, from one slope to the other.)
    let t = ((d + 4.0) / 8.0).clamp(0.0, 1.0);
    let ease = t * t * (3.0 - 2.0 * t);
    let face = if d > -4.0 { (FACE - SLOPE) * ease * (d + 4.0) * 0.5 + if d > 4.0 { (FACE - SLOPE) * (d - 4.0) * 0.5 } else { 0.0 } } else { 0.0 };
    d * SLOPE + face + bar
}

/// The waves coming in from the open sea (each its height, period and how many times its
/// crests lean across the stretch of shore).
const SURF: [(f32, f32, f32); 3] = [(0.30, 8.0, 1.0), (0.16, 7.1, -1.0), (0.05, 5.0, 2.0)];
/// The swell: height, period, how many times across the stretch, and a start.
const SWELL: [(f32, f32, f32, f32); 6] = [(0.34, 8.0, 1.0, 0.0), (0.18, 6.2, -1.0, 1.3), (0.10, 4.6, 2.0, 2.1), (0.05, 3.3, -3.0, 0.7), (0.025, 2.2, 5.0, 4.0), (0.012, 1.5, -7.0, 2.6)];

#[derive(Clone, Copy, PartialEq)]
enum Water {
    Surf,
    Swell,
}

/// A time of day's light: towards the sun (or the moon), its colour, the sky straight up and
/// at the horizon, the light from all round, and the deep sea's own colour.
#[derive(Clone, Copy)]
struct Light {
    name: &'static str,
    sun: V3,
    sun_col: V3,
    top: V3,
    horizon: V3,
    round: V3,
    deep: V3,
    /// The sun's disc and glow (a moon's are smaller and cooler), and stars.
    disc: f32,
    stars: bool,
}

/// From elevation and bearing (degrees; bearing 0 is straight out to sea, positive to the
/// left).
fn towards(elev: f32, bearing: f32) -> V3 {
    let (e, b) = (elev.to_radians(), bearing.to_radians());
    [-libm::cosf(e) * libm::cosf(b), -libm::cosf(e) * libm::sinf(b), libm::sinf(e)]
}

fn lights() -> [Light; 4] {
    [
        Light { name: "Light: morning", sun: towards(14.0, 70.0), sun_col: [1.25, 1.05, 0.82], top: [0.36, 0.55, 0.82], horizon: [0.93, 0.86, 0.74], round: [0.42, 0.46, 0.55], deep: [0.02, 0.10, 0.16], disc: 1.0, stars: false },
        Light { name: "Light: noon", sun: towards(68.0, 25.0), sun_col: [1.35, 1.32, 1.24], top: [0.20, 0.42, 0.80], horizon: [0.76, 0.86, 0.95], round: [0.48, 0.56, 0.68], deep: [0.01, 0.12, 0.20], disc: 1.0, stars: false },
        Light { name: "Light: sunset", sun: towards(3.5, -8.0), sun_col: [1.45, 0.72, 0.36], top: [0.20, 0.22, 0.42], horizon: [1.05, 0.58, 0.34], round: [0.45, 0.38, 0.44], deep: [0.03, 0.06, 0.12], disc: 1.0, stars: false },
        Light { name: "Light: night", sun: towards(11.0, 6.0), sun_col: [0.36, 0.42, 0.52], top: [0.012, 0.020, 0.050], horizon: [0.050, 0.080, 0.135], round: [0.05, 0.07, 0.11], deep: [0.004, 0.012, 0.022], disc: 0.45, stars: true },
    ]
}

/// The sky's colour looking along `r` (one long): the horizon's colour low down, the top's
/// overhead, and round the sun its glow.
fn sky(l: &Light, r: V3) -> V3 {
    let up = r[2].max(0.0);
    let k = libm::sqrtf(up);
    let near = math::dot(r, l.sun).max(0.0);
    let (mut g2, mut g8) = (near * near, near);
    for _ in 0..3 {
        g8 *= g8;
    }
    g2 *= g2;
    core::array::from_fn(|c| {
        let base = l.horizon[c] + (l.top[c] - l.horizon[c]) * k;
        base + l.sun_col[c] * (0.12 * g2 + 0.35 * g8) * l.disc
    })
}

pub struct BeachScene {
    water: Water,
    light: usize,
    /// Surf: a strip of sea across the shore at each place along it, its spray, and over the
    /// whole beach how much foam lies on the water and how wet the sand is (0 to 1).
    rows: Vec<Channel>,
    spray: Vec<Spray>,
    foam: Vec<f32>,
    wet: Vec<f32>,
    time: f32,
    steps: usize,
    view: (usize, usize),
    /// Which way the viewer looks (radians from straight out to sea; dragging turns it).
    yaw: f32,
    stage: Stage,
    sand: Texture,
    /// The sand and the dunes behind (they don't change: made once).
    ground: Mesh,
    ball: Mesh,
}

impl BeachScene {
    pub fn new(w: usize, h: usize) -> BeachScene {
        let dx = LX / NX as f32;
        let rows: Vec<Channel> = (0..NY)
            .map(|j| {
                let y = (j as f32 + 0.5) * W / NY as f32;
                let mut c = Channel::new(NX, LX);
                for i in 0..NX {
                    c.bed[i] = bed((i as f32 + 0.5) * dx, y);
                }
                c.fill_to(0.0);
                c.rough = 0.02;
                c
            })
            .collect();
        let mut b = BeachScene {
            water: Water::Surf,
            light: 0,
            rows,
            spray: (0..NY).map(|j| Spray::new(0.004, 60, 1 + j as u64)).collect(),
            foam: vec![0.0; NX * NY],
            wet: vec![0.0; NX * NY],
            time: 0.0,
            steps: 0,
            view: (w, h),
            yaw: 0.25,
            stage: Stage::new(),
            sand: Texture::new(1, 1, vec![0]),
            ground: Self::ground(),
            ball: Mesh::sphere(3, 6),
        };
        // (The waves already in, as if it had been going a while.)
        for _ in 0..30 * 14 {
            b.surf(1.0 / 30.0);
        }
        b
    }

    /// The incoming wave's height at the open sea's edge, `y` along the shore, at time `t`.
    fn incoming(t: f32, y: f32) -> f32 {
        SURF.iter().map(|&(a, period, m)| a * libm::cosf(core::f32::consts::TAU * (t / period - m * y / W))).sum()
    }

    /// The swell's height at (x, y) at time `t` (deep water: each wave's speed g/ω).
    fn swell(t: f32, x: f32, y: f32) -> f32 {
        SWELL
            .iter()
            .map(|&(a, period, m, start)| {
                let w = core::f32::consts::TAU / period;
                let k = w * w / G;
                let ky = (core::f32::consts::TAU * m / W).clamp(-0.9 * k, 0.9 * k);
                let kx = libm::sqrtf(k * k - ky * ky);
                a * libm::cosf(kx * x + ky * y - w * t + start)
            })
            .sum()
    }

    /// Surf: every strip of sea a step on (on every core), its spray, the foam and the wet sand.
    fn surf(&mut self, dt: f32) {
        self.time += dt;
        let t = self.time;
        let d0 = -bed(0.0, 0.0);
        let rows = Shared(self.rows.as_mut_ptr());
        let sprays = Shared(self.spray.as_mut_ptr());
        let steps = core::sync::atomic::AtomicUsize::new(0);
        par::run(NY, &|j| {
            let (rows, sprays) = (&rows, &sprays);
            // SAFETY: each part has its own strip and its own spray.
            let (c, s) = unsafe { (&mut *rows.0.add(j), &mut *sprays.0.add(j)) };
            let y = (j as f32 + 0.5) * W / NY as f32;
            let eta = Self::incoming(t, y);
            c.sea = Some((d0 + eta, eta * libm::sqrtf(G / d0)));
            steps.fetch_add(c.step(dt), core::sync::atomic::Ordering::Relaxed);
            s.throw(c, dt);
            s.step(c, dt);
        });
        self.steps = steps.into_inner() / NY;
        self.across(dt);
        // Foam: made where a front breaks (steep and fast) and where the swash runs thin and
        // quick up the sand; carried along with the water, fading over a few seconds.
        let dx = LX / NX as f32;
        for j in 0..NY {
            let c = &self.rows[j];
            let row = &mut self.foam[j * NX..(j + 1) * NX];
            let old: Vec<f32> = row.to_vec();
            for i in 0..NX {
                let u = c.speed(i);
                let from = (i as f32 - u * dt / dx).clamp(0.0, NX as f32 - 1.001);
                let (k, f) = (from as usize, from - libm::floorf(from));
                let carried = old[k] + (old[k + 1] - old[k]) * f;
                let (l, r) = (i.saturating_sub(1), (i + 1).min(NX - 1));
                let steep = ((c.h[r] + c.bed[r]) - (c.h[l] + c.bed[l])).abs() / (2.0 * dx) - SLOPE;
                let made = if c.h[i] > 0.02 { (steep - 0.12).max(0.0) * 4.0 * (u.abs() - 0.6).max(0.0) } else { 0.0 } + if c.h[i] > 0.004 && c.h[i] < 0.25 { (u.abs() - 1.2).max(0.0) * 0.25 } else { 0.0 };
                row[i] = if c.h[i] > 0.002 { (carried * (1.0 - 0.7 * dt) + made * dt * 6.0).min(1.0) } else { 0.0 };
                let wet = &mut self.wet[j * NX + i];
                *wet = if c.h[i] > 0.004 { 1.0 } else { *wet * (1.0 - 0.06 * dt) };
            }
        }
    }

    /// Water passing between neighbouring strips: from the higher surface to the lower, a
    /// share of the difference each step, carrying its flow with it. (The strips are worked
    /// out one by one across the shore; without this, each ran up the sand by itself, and the
    /// water's edge was a staircase. Still water, level, passes none; none comes from dry sand.)
    fn across(&mut self, dt: f32) {
        // (About as fast as a wave crosses a strip: √(g h) over its width.)
        let k = (6.0 * dt).min(0.2);
        let mut moved = vec![(0.0f32, 0.0f32); NX * NY];
        for j in 0..NY {
            let (a, b) = (&self.rows[j], &self.rows[(j + 1) % NY]);
            for i in 0..NX {
                let f = k * 0.5 * ((a.bed[i] + a.h[i]) - (b.bed[i] + b.h[i]));
                // (Never more than a quarter of what's there: two neighbours can't take it all.)
                let f = f.clamp(-0.25 * b.h[i], 0.25 * a.h[i]);
                if f == 0.0 {
                    continue;
                }
                let (from, at) = if f > 0.0 { (a, i) } else { (b, i) };
                let q = f * from.q[at] / from.h[at];
                let (ja, jb) = (j * NX + i, (j + 1) % NY * NX + i);
                moved[ja].0 -= f;
                moved[ja].1 -= q;
                moved[jb].0 += f;
                moved[jb].1 += q;
            }
        }
        for j in 0..NY {
            let c = &mut self.rows[j];
            for i in 0..NX {
                let (dh, dq) = moved[j * NX + i];
                c.h[i] = (c.h[i] + dh).max(0.0);
                c.q[i] += dq;
            }
        }
    }

    /// The water's top, depth and foam at strip `j`, column `i` (the floor less a little
    /// where it's dry, so the sand hides it).
    fn at(&self, i: usize, j: usize) -> (f32, f32, f32) {
        let dx = LX / NX as f32;
        let (x, y) = ((i as f32 + 0.5) * dx, (j as f32 + 0.5) * W / NY as f32);
        match self.water {
            Water::Surf => {
                let c = &self.rows[j];
                let h = c.h[i];
                if h > 0.003 {
                    (c.bed[i] + h, h, self.foam[j * NX + i])
                } else {
                    (c.bed[i] - 0.06, 0.0, 0.0)
                }
            }
            Water::Swell => {
                let b = bed(x, y);
                let top = Self::swell(self.time, x, y);
                if top > b + 0.003 { (top, top - b, 0.0) } else { (b - 0.06, 0.0, 0.0) }
            }
        }
    }

    /// The sand: the worked-out stretch (repeated along the shore either side), and the dunes
    /// behind.
    fn ground() -> Mesh {
        let (dx, dy) = (LX / NX as f32, W / NY as f32);
        let copies = [-1.0f32, 0.0, 1.0];
        let mut sand = Mesh::default();
        let cols = NX + 24;
        let xs: Vec<f32> = (0..cols).map(|i| if i < NX { (i as f32 + 0.5) * dx } else { LX + (i - NX + 1) as f32 * 1.8 }).collect();
        for &c in &copies {
            let base = sand.vertices.len() as u32;
            for j in 0..=NY {
                let y = (j as f32 + 0.5) * dy + c * W;
                for (i, &x) in xs.iter().enumerate() {
                    let mut z = bed(x, y);
                    if i >= NX {
                        // (Dunes: the slope easing off, in low humps.)
                        z = bed(LX, y) + (x - LX) * 0.03 + 0.6 * view::layered(x * 0.06, y * 0.05, 5, 3) - 0.3;
                    }
                    let uv = [x / LX, ((j as f32 + 0.5) / NY as f32)];
                    sand.vertices.push(Vertex { pos: [x, y, z], normal: [0.0, 0.0, 1.0], uv });
                }
            }
            for j in 0..NY as u32 {
                for i in 0..cols as u32 - 1 {
                    let a = base + j * cols as u32 + i;
                    let b = a + cols as u32;
                    sand.indices.extend_from_slice(&[a, a + 1, b + 1, a, b + 1, b]);
                }
            }
        }
        smooth_normals(&mut sand);
        sand
    }

    /// The wet and dry sand as a picture over the worked-out stretch (darker where wet).
    fn sand_picture(&self) -> Texture {
        let (w, h) = (NX, NY);
        let wet = &self.wet;
        let surf = self.water == Water::Surf;
        view::picture(w, h, &|x, y| {
            let n = view::noise(x as f32 * 0.7, y as f32 * 1.4, 17) * 0.08 - 0.04;
            let k = if surf { wet[y * NX + x] } else { 0.0 };
            let d = [0.90 + n, 0.80 + n, 0.62 + n];
            let m = [0.62 + n, 0.53 + n, 0.39 + n];
            view::rgb_f((d[0] + (m[0] - d[0]) * k) * 255.0, (d[1] + (m[1] - d[1]) * k) * 255.0, (d[2] + (m[2] - d[2]) * k) * 255.0)
        })
    }
}

/// The sea's surface, drawn by following the light at every point of it. Each corner carries
/// its depth and its foam (in the picture coordinates).
struct Sea {
    mvp: Mat4,
    eye: V3,
    light: Light,
    time: f32,
}

/// A sine quick enough for every pixel (the shader's patterns don't need `libm`'s last bit).
#[inline]
fn sin(x: f32) -> f32 {
    crate::math::trig::sincos(x).0
}

/// How much of each of red, green and blue the sea takes a metre.
const TAKES: [f32; 3] = [0.45, 0.075, 0.05];
const F0: f32 = 0.02;
const WATER: f32 = 1.333;

impl Shader for Sea {
    type Vertex = Vertex;
    const VARYINGS: usize = 3;

    fn vertex(&self, v: &Vertex, out: &mut Varyings) -> V4 {
        out[0] = [v.pos[0], v.pos[1], v.pos[2], 1.0];
        out[1] = [v.normal[0], v.normal[1], v.normal[2], 0.0];
        out[2] = [v.uv[0], v.uv[1], 0.0, 0.0];
        self.mvp.transform([v.pos[0], v.pos[1], v.pos[2], 1.0])
    }

    fn fragment(&self, var: &Varyings, _front: bool) -> Option<V4> {
        let l = &self.light;
        let p = [var[0][0], var[0][1], var[0][2]];
        let (depth, foam) = (var[2][0], var[2][1].clamp(0.0, 1.0));
        let d = math::normalize(math::sub(p, self.eye));
        let dist = math::length(math::sub(p, self.eye));
        // The small ripples on every wave (fading with distance into a rougher surface for
        // the sun to glitter off).
        // (Several short waves in directions that don't line up, so they make no pattern;
        // gone beyond a hundred metres or so, where a pixel covers many of them.)
        let t = self.time;
        let ripple = 0.045 / (1.0 + dist * 0.12);
        let (rx, ry) = if ripple > 0.004 {
            let w = |a: f32, b: f32, k: f32, s: f32| sin(p[0] * a * k + p[1] * b * k + t * s);
            (
                w(0.83, 0.56, 3.1, 2.4) + 0.7 * w(-0.31, 0.95, 4.7, 3.1) + 0.5 * w(0.97, -0.24, 6.9, 3.8) + 0.35 * w(0.42, -0.91, 9.3, 4.5),
                w(0.56, -0.83, 3.4, 2.2) + 0.7 * w(0.95, 0.31, 5.2, 2.9) + 0.5 * w(-0.24, -0.97, 7.4, 3.6) + 0.35 * w(-0.91, 0.42, 10.1, 4.9),
            )
        } else {
            (0.0, 0.0)
        };
        let n = math::normalize([var[1][0] + ripple * rx, var[1][1] + ripple * ry, var[1][2]]);
        let cos_i = (-math::dot(d, n)).clamp(0.0, 1.0);
        // Off the surface: the sky that way, and the sun's glitter (a wider glint further off,
        // where each pixel covers many ripples).
        let r = math::sub(d, math::scale(n, -2.0 * cos_i));
        let mirrored = sky(l, [r[0], r[1], r[2].abs()]);
        let near = math::dot(r, l.sun).max(0.0);
        let mut tight = near;
        for _ in 0..9 {
            tight *= tight;
        }
        let mut wide = near;
        for _ in 0..6 {
            wide *= wide;
        }
        let far = (dist / 400.0).min(1.0);
        let glitter = (tight * 6.0 * (1.0 - far) + wide * (0.4 + 1.4 * far)) * l.disc;
        // Through it: bent down to the sand, the sea taking some of each colour on the way,
        // and giving back its own deep colour from the light scattered in it.
        let lit_floor: V3 = core::array::from_fn(|c| l.round[c] + l.sun_col[c] * 0.85 * l.sun[2].max(0.0));
        let scatter: V3 = core::array::from_fn(|c| l.deep[c] * (1.0 + 2.5 * (l.round[c] + 0.6 * l.sun_col[c] * l.sun[2].max(0.0))));
        // (The near sea's depth runs down to none at its edge: there, the wet sand itself.
        // The far sea, deep, shows only its own colour.)
        let depth = depth.max(0.0);
        let under: V3 = if depth < 40.0 {
            let eta = 1.0 / WATER;
            let k2 = 1.0 - eta * eta * (1.0 - cos_i * cos_i);
            let tdir = math::add(math::scale(d, eta), math::scale(n, eta * cos_i - libm::sqrtf(k2.max(0.0))));
            let path = depth / (-tdir[2]).max(0.18);
            let f = math::add(p, math::scale(tdir, path));
            // (Wet sand, with the ripples the waves leave in it.)
            let marks = 0.92 + 0.08 * sin(f[0] * 6.0 + sin(f[1] * 1.3) * 2.0);
            let sand = [0.60 * marks, 0.52 * marks, 0.38 * marks];
            core::array::from_fn(|c| {
                let kept = libm::expf(-TAKES[c] * path);
                sand[c] * lit_floor[c] * kept + scatter[c] * (1.0 - kept)
            })
        } else {
            scatter
        };
        let m = 1.0 - cos_i;
        let m2 = m * m;
        let fres = F0 + (1.0 - F0) * m2 * m2 * m;
        let mut out: V3 = core::array::from_fn(|c| under[c] + (mirrored[c] - under[c]) * fres + l.sun_col[c] * glitter);
        // Foam: white, lit by the sun on its side and the sky all round; in lacy streaks
        // that thin out as it fades (only solid where there's most).
        if foam > 0.02 {
            let lace = 0.5 + 0.25 * (sin(p[0] * 2.3 + sin(p[1] * 1.7) * 2.2) + sin(p[1] * 3.1 + sin(p[0] * 1.3 + t * 0.4) * 2.0));
            let cover = ((foam * 1.5 - (1.0 - lace) * 0.9) * 2.0).clamp(0.0, 1.0);
            let lit = math::dot(n, l.sun).max(0.0);
            for c in 0..3 {
                let white = (0.85 * (l.round[c] * 1.1 + l.sun_col[c] * 0.6 * lit)).min(0.97);
                out[c] += (white - out[c]) * cover * 0.85;
            }
        }
        Some([out[0], out[1], out[2], 1.0])
    }
}

impl Scene for BeachScene {
    fn step(&mut self, dt: f32) {
        match self.water {
            Water::Surf => self.surf(dt),
            Water::Swell => self.time += dt,
        }
    }

    fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32) {
        self.view = (w, h);
        let l = lights()[self.light];
        self.sand = self.sand_picture();
        let dx = LX / NX as f32;
        let dy = W / NY as f32;
        // The viewer stands on the beach, looking out to sea.
        let (yaw, bx) = (self.yaw, 58.0);
        let eye = [bx, W * 0.5, bed(bx, W * 0.5) + 1.65];
        let ahead = [-libm::cosf(yaw), -libm::sinf(yaw), -0.06];
        // (The water at every point first: its top, depth and foam. A dry point next to water
        // takes that water's level, so the water's surface meets the sand where the two really
        // cross, not at the nearest point: the edge is smooth.)
        let mut grid: Vec<(f32, f32, f32)> = (0..NY * NX).map(|k| self.at(k % NX, k / NX)).collect();
        let wet: Vec<bool> = grid.iter().map(|g| g.1 > 0.0).collect();
        for j in 0..NY {
            for i in 0..NX {
                if wet[j * NX + i] {
                    continue;
                }
                let mut level = f32::MIN;
                for (di, dj) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)] {
                    let (ii, jj) = (i as i32 + di, (j as i32 + dj).rem_euclid(NY as i32));
                    if ii >= 0 && (ii as usize) < NX && wet[jj as usize * NX + ii as usize] {
                        level = level.max(grid[jj as usize * NX + ii as usize].0);
                    }
                }
                if level > f32::MIN {
                    grid[j * NX + i].0 = level;
                }
            }
        }
        let (water, time) = (self.water, self.time);
        let st = &mut self.stage;
        st.begin(w, h, 0);
        st.restless();
        st.camera_range(eye, math::add(eye, math::scale(ahead, 50.0)), [0.0, 0.0, 1.0], 0.78, 0.4, FAR * 1.4);
        st.light = l.sun;
        st.backdrop(0, 0);
        // The sky: a dome of glowing bands round the viewer, coloured as the water mirrors it.
        let (mut gv, mut gi) = (Vec::new(), Vec::new());
        {
            const AZ: usize = 36;
            let elevs = [-4.0f32, 0.0, 2.0, 5.0, 10.0, 18.0, 30.0, 48.0, 70.0, 89.0];
            let base = gv.len() as u32;
            for &e in &elevs {
                for a in 0..=AZ {
                    let az = a as f32 / AZ as f32 * core::f32::consts::TAU;
                    let (ce, se) = (libm::cosf(e.to_radians()), libm::sinf(e.to_radians()));
                    let dir = [ce * libm::cosf(az), ce * libm::sinf(az), se];
                    let c = sky(&l, [dir[0], dir[1], dir[2].max(0.0)]);
                    gv.push(GlowVertex { pos: math::add(eye, math::scale(dir, FAR * 1.2)), light: c });
                }
            }
            for r in 0..elevs.len() - 1 {
                for a in 0..AZ as u32 {
                    let (p, q) = (base + (r as u32) * (AZ as u32 + 1) + a, base + (r as u32 + 1) * (AZ as u32 + 1) + a);
                    gi.extend_from_slice(&[p, p + 1, q, p + 1, q + 1, q]);
                }
            }
            // The sun (or the moon), and at night the stars.
            let sun_at = math::add(eye, math::scale(l.sun, FAR * 1.1));
            let s = FAR * 1.1;
            view::halo(&mut gv, &mut gi, st, sun_at, s * 0.022 * l.disc, [l.sun_col[0] * 2.2, l.sun_col[1] * 2.2, l.sun_col[2] * 2.2]);
            view::halo(&mut gv, &mut gi, st, sun_at, s * 0.12 * l.disc, [l.sun_col[0] * 0.25, l.sun_col[1] * 0.22, l.sun_col[2] * 0.2]);
            if l.stars {
                for k in 0..260u32 {
                    let (u, v) = (unit(hash(k * 2 + 11)), unit(hash(k * 2 + 12)));
                    let e = libm::asinf(0.06 + 0.94 * v * v);
                    let az = u * core::f32::consts::TAU;
                    let dir = [libm::cosf(e) * libm::cosf(az), libm::cosf(e) * libm::sinf(az), libm::sinf(e)];
                    let b = 0.35 + 0.9 * unit(hash(k + 999));
                    view::halo(&mut gv, &mut gi, st, math::add(eye, math::scale(dir, FAR)), FAR * 0.0028, [b * 0.9, b * 0.92, b]);
                }
            }
        }
        view::glow(st, &gv, &gi);
        let tint = |c: V3| view::rgb_f(c[0] * 255.0, c[1] * 255.0, c[2] * 255.0);
        // (The sand takes the light's colour: warm in the morning, red at sunset, blue under
        // the moon; as bright as the light is, up to white.)
        let raw: V3 = core::array::from_fn(|c| l.sun_col[c] * 0.55 + l.round[c] * 1.0);
        let most = raw[0].max(raw[1]).max(raw[2]);
        let sand_light: V3 = core::array::from_fn(|c| raw[c] / most * most.min(1.0));
        let copies = [-1.0f32, 0.0, 1.0];
        st.put(&self.ground, &Mat4::IDENTITY, &Look { colour: tint(sand_light), ambient: 0.62, ..Look::with(&self.sand).shiny(0.02) });
        // The sea: out to the horizon, then the worked-out stretch, each corner its depth and
        // foam; the far sea's waves joined smoothly to the near's.
        let mut sea = Mesh::default();
        {
            let far_cols = 26usize;
            let far_x: Vec<f32> = (0..far_cols).map(|k| -FAR * libm::powf(1.0 - k as f32 / far_cols as f32, 3.0) - 0.0001).collect();
            let edge: Vec<(f32, f32, f32)> = (0..NY).map(|j| grid[j * NX]).collect();
            let rows_y = NY * copies.len() + 1;
            let cols = far_cols + NX;
            for jj in 0..rows_y {
                let j = jj % NY;
                let y = (jj as f32 + 0.5) * dy - W;
                for k in 0..cols {
                    let (x, (z, depth, foam)) = if k < far_cols {
                        let x = far_x[k];
                        let wave = match water {
                            Water::Surf => Self::incoming(time + x / libm::sqrtf(G * 2.8), y),
                            Water::Swell => Self::swell(time, x, y),
                        };
                        // (Near the edge, the far sea's wave brought to the worked-out water's.)
                        let blend = (1.0 + x / 30.0).clamp(0.0, 1.0);
                        let z = wave + (edge[j].0 - wave) * blend * blend;
                        // (Far out, the waves fade into the distance: the eye can't see them.)
                        let z = z * (1.0 + x / FAR * 3.0).max(0.0);
                        (x, (z, 60.0, 0.0))
                    } else {
                        ((k - far_cols) as f32 * dx + 0.5 * dx, grid[j * NX + k - far_cols])
                    };
                    sea.vertices.push(Vertex { pos: [x, y, z], normal: [0.0, 0.0, 1.0], uv: [depth, foam] });
                }
            }
            for jj in 0..rows_y as u32 - 1 {
                for k in 0..cols as u32 - 1 {
                    let a = jj * cols as u32 + k;
                    let b = a + cols as u32;
                    sea.indices.extend_from_slice(&[a, a + 1, b + 1, a, b + 1, b]);
                }
            }
            smooth_normals(&mut sea);
        }
        let shader = Sea { mvp: st.view_proj(), eye: st.eye, light: l, time };
        st.draw(&shader, &Pipeline::SOLID, &sea.vertices, Some(&sea.indices));
        // Spray in the air.
        if water == Water::Surf {
            let mut drops = Batch::default();
            for (j, s) in self.spray.iter().enumerate() {
                for (k, d) in s.drops.iter().enumerate() {
                    let jitter = (unit(hash((j * 977 + k) as u32)) - 0.5) * dy;
                    for &c in &copies {
                        let y = (j as f32 + 0.5) * dy + jitter + c * W;
                        let r = libm::sqrtf(d.size) * 0.9;
                        drops.add(&self.ball, &Mat4::translate([d.p[0], y, d.p[1]]).mul(&Mat4::scale([r, r, r])));
                    }
                }
            }
            if !drops.mesh.indices.is_empty() {
                let foam: V3 = core::array::from_fn(|c| (l.round[c] * 1.2 + l.sun_col[c] * 0.6).min(1.0));
                st.put(&drops.mesh, &Mat4::IDENTITY, &Look::plain(tint(foam)).clear(0.8).shiny(0.5));
            }
        }
        view::finish(st, out, w, h, mark);
    }

    fn press(&mut self, _x: f32, _y: f32) {}

    fn drag(&mut self, a: (f32, f32), b: (f32, f32), _dt: f32) {
        // Turning to look along the beach.
        let w = self.view.0.max(1) as f32;
        self.yaw = (self.yaw + (b.0 - a.0) / w * 1.6).clamp(-1.1, 1.1);
    }

    fn buttons(&self) -> Vec<(&'static str, bool)> {
        let water = match self.water {
            Water::Surf => "Water: surf",
            Water::Swell => "Water: swell",
        };
        vec![("Again", false), (water, false), (lights()[self.light].name, false)]
    }

    fn button(&mut self, i: usize) {
        match i {
            0 => {
                let (w, h, water, light, yaw) = (self.view.0, self.view.1, self.water, self.light, self.yaw);
                *self = BeachScene::new(w, h);
                (self.water, self.light, self.yaw) = (water, light, yaw);
            }
            1 => {
                self.water = match self.water {
                    Water::Surf => Water::Swell,
                    Water::Swell => Water::Surf,
                }
            }
            _ => self.light = (self.light + 1) % 4,
        }
    }

    fn hint(&self) -> &'static str {
        match self.water {
            Water::Surf => "Surf feels the beach: waves slow, break and run up the sand. Drag to look along it",
            Water::Swell => "Swell is the open sea's: it doesn't know the beach is there. Drag to look along it",
        }
    }

    fn figures(&self) -> String {
        match self.water {
            Water::Surf => format!("{} strips of {} columns, {} short steps a frame, {} drops of spray", NY, NX, self.steps, self.spray.iter().map(|s| s.drops.len()).sum::<usize>()),
            Water::Swell => format!("{} waves added up at every point", SWELL.len()),
        }
    }
}

/// Each corner's normal: the faces round it added up (bigger faces counting more), one long.
fn smooth_normals(m: &mut Mesh) {
    let mut acc = vec![[0.0f32; 3]; m.vertices.len()];
    for t in m.indices.chunks_exact(3) {
        let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
        let n = math::cross(math::sub(m.vertices[b].pos, m.vertices[a].pos), math::sub(m.vertices[c].pos, m.vertices[a].pos));
        for k in [a, b, c] {
            acc[k] = math::add(acc[k], n);
        }
    }
    for (v, n) in m.vertices.iter_mut().zip(acc) {
        v.normal = math::normalize(if n[2] < 0.0 { math::scale(n, -1.0) } else { n });
    }
}
