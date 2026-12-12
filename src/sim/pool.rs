//! A pool: a tiled basin set into a stone terrace, full of water to play with. Click it to
//! drop a pebble in, drag through it to send waves across, pick up the toys floating on it;
//! pour more in from a jug, let it rain, start the paddle at one end making waves, or jolt
//! the basin so the water sloshes from end to end; by day, in the evening and at night,
//! when lamps under the water light it from below.
//!
//! The water is its surface, worked out in both directions (`math::basin`: the shallow-water
//! equations, waves crossing at √(g·depth), bouncing off the walls and passing through each
//! other). It's drawn by following the light at every point of it, as the pond's and the
//! beach's are: the sky and the walls mirrored at the angle the eye meets it (Schlick's
//! Fresnel), the sun's glint, and through it (Snell's law) the tiles below, the water taking
//! a little red out of the light the further it goes (Beer and Lambert), and the toys where
//! they're under the water. The bright lines that wander over a pool's floor (caustics) are
//! worked out too: the sunlight bent through every little patch of the surface and followed
//! down to the floor, where it lands closer together (brighter) or further apart; the walls'
//! shadow falls where the sun can't reach.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::view::{self, GlowVertex};
use super::Scene;
use crate::g3d::math::{self, V3};
use crate::g3d::mesh::{Mesh, Vertex};
use crate::g3d::stage::{self, Batch, Look, Stage};
use crate::g3d::{Pipeline, Shader, Texture, Varyings, V4};
use crate::math::basin::Basin;
use crate::math::geom::Mat4;
use crate::math::rand::Rng;
use crate::math::seq::{hash, unit};

/// The basin inside (metres): this long and wide, the walls this high, and the terrace round
/// it this much higher still (the stone edging).
const LX: f32 = 1.6;
const LY: f32 = 0.9;
const WALL: f32 = 0.34;
const TOP: f32 = WALL + 0.03;
/// The water's columns along and across.
const NX: usize = 128;
const NY: usize = 72;
const DX: f32 = LX / NX as f32;
/// How deep the water is to begin with, and the most it can be.
const START: f32 = 0.2;
const BRIM: f32 = WALL - 0.02;
/// The tiles' size, and the caustics' picture: two of its texels a column.
const TILE: f32 = 0.05;
const CW: usize = NX * 2;
const CH: usize = NY * 2;
const WATER: f32 = 1.333;
const F0: f32 = 0.02;
/// How much of each of red, green and blue the water takes a metre (a pool's water seems
/// bluer than its depth says: its tiles are seen through it twice).
const TAKES: [f32; 3] = [0.9, 0.16, 0.10];
/// Where the jug pours, and how fast (m³ a second: three litres).
const POUR_AT: [f32; 2] = [LX * 0.8, LY * 0.28];
const POUR: f32 = 0.003;
/// The paddle at the far end: where it stands, how far it goes each way and how often (a
/// second).
const PADDLE_X: f32 = LX - 0.06;
const PADDLE_A: f32 = 0.03;
const PADDLE_T: f32 = 1.0;

/// The time of day's light: towards the sun (or the moon), its colour, the sky overhead and
/// at the horizon, the light from all round, how bright things look (the terrace, the toys),
/// and whether the lamps under the water are on.
#[derive(Clone, Copy)]
struct Light {
    name: &'static str,
    sun: V3,
    sun_col: V3,
    top: V3,
    horizon: V3,
    round: V3,
    bright: V3,
    disc: f32,
    lamps: bool,
}

fn towards(elev: f32, bearing: f32) -> V3 {
    let (e, b) = (elev.to_radians(), bearing.to_radians());
    [libm::cosf(e) * libm::cosf(b), libm::cosf(e) * libm::sinf(b), libm::sinf(e)]
}

fn lights() -> [Light; 3] {
    [
        Light { name: "Light: day", sun: towards(58.0, -125.0), sun_col: [1.32, 1.27, 1.16], top: [0.22, 0.45, 0.84], horizon: [0.74, 0.85, 0.95], round: [0.50, 0.56, 0.66], bright: [1.0, 1.0, 1.0], disc: 1.0, lamps: false },
        Light { name: "Light: evening", sun: towards(14.0, -150.0), sun_col: [1.45, 0.86, 0.50], top: [0.24, 0.28, 0.52], horizon: [1.02, 0.66, 0.42], round: [0.44, 0.38, 0.44], bright: [0.92, 0.72, 0.58], disc: 1.0, lamps: false },
        Light { name: "Light: night", sun: towards(40.0, -100.0), sun_col: [0.16, 0.19, 0.27], top: [0.010, 0.016, 0.040], horizon: [0.040, 0.060, 0.100], round: [0.05, 0.06, 0.09], bright: [0.17, 0.19, 0.26], disc: 0.4, lamps: true },
    ]
}

/// The lamps in the long walls at night: where each is, and its light.
const LAMPS: [(V3, V3); 2] = [([LX * 0.3, 0.0, 0.11], [0.0, 1.0, 0.0]), ([LX * 0.7, LY, 0.11], [0.0, -1.0, 0.0])];
const LAMP_COL: V3 = [1.0, 0.93, 0.78];

fn sky(l: &Light, r: V3) -> V3 {
    let up = r[2].max(0.0);
    let k = libm::sqrtf(up);
    let near = math::dot(r, l.sun).max(0.0);
    let (mut g2, mut g8) = (near * near, near);
    for _ in 0..3 {
        g8 *= g8;
    }
    g2 *= g2;
    core::array::from_fn(|c| l.horizon[c] + (l.top[c] - l.horizon[c]) * k + l.sun_col[c] * (0.10 * g2 + 0.30 * g8) * l.disc)
}

/// The light breeze's small ripples on top of the worked-out water (its slope along x and
/// y), always there, as on any water outdoors: what makes the floor's bright lines dance.
#[inline]
fn ripple(x: f32, y: f32, t: f32) -> [f32; 2] {
    let w = |a: f32, b: f32, k: f32, s: f32| crate::math::trig::sincos(x * a * k + y * b * k + t * s).1 * k;
    // (Wavelengths of 3 to 9 cm, travelling at their own speeds; each term's slope.)
    let s0 = 0.00045 * w(0.80, 0.60, 70.0, 5.3);
    let s1 = 0.00032 * w(-0.45, 0.89, 110.0, 6.6);
    let s2 = 0.00020 * w(0.97, -0.26, 160.0, 8.0);
    let s3 = 0.00028 * w(0.20, -0.98, 90.0, 6.0);
    [s0 * 0.80 - s1 * 0.45 + s2 * 0.97 + s3 * 0.20, s0 * 0.60 + s1 * 0.89 - s2 * 0.26 - s3 * 0.98]
}

/// The tiles' colour at (a, b) on a face (metres along it), with the grout between them, each
/// tile a little different; `band`: the darker blue tiles along the top of the walls.
fn tiles(a: f32, b: f32, band: bool, seed: u32) -> V3 {
    let (ta, tb) = (a / TILE, b / TILE);
    let (ia, ib) = (libm::floorf(ta), libm::floorf(tb));
    let (fa, fb) = (ta - ia, tb - ib);
    let edge = fa.min(1.0 - fa).min(fb).min(1.0 - fb);
    if edge < 0.045 {
        return [0.56, 0.62, 0.62];
    }
    let id = hash((ia as i32 as u32).wrapping_mul(7919) ^ (ib as i32 as u32).wrapping_mul(104_729) ^ seed);
    let k = unit(id) * 0.07 - 0.035;
    // (A little shine towards each tile's middle.)
    let glaze = 0.02 * (1.0 - (edge * 2.0 - 1.0).abs());
    if band {
        [0.12 + k * 0.5 + glaze, 0.33 + k + glaze, 0.58 + k + glaze]
    } else {
        [0.80 + k + glaze, 0.90 + k + glaze, 0.92 + k + glaze]
    }
}

/// The floor's tiles: white, with the dark blue line down the middle that pools have, a bar
/// across each end of it.
fn floor_tiles(x: f32, y: f32) -> V3 {
    let (ly, lx) = ((y - LY / 2.0).abs(), (x - LX / 2.0).abs());
    let line = (ly < 0.035 && lx < LX / 2.0 - 0.22) || (lx > LX / 2.0 - 0.27 && lx < LX / 2.0 - 0.22 && ly < 0.14);
    tiles(x, y, line, 3)
}

/// Which of the basin's faces: the floor, or a wall (the one at x = 0, x = LX, y = 0, y = LY).
#[derive(Clone, Copy, PartialEq)]
enum Face {
    Floor,
    X0,
    X1,
    Y0,
    Y1,
}

impl Face {
    fn normal(self) -> V3 {
        match self {
            Face::Floor => [0.0, 0.0, 1.0],
            Face::X0 => [1.0, 0.0, 0.0],
            Face::X1 => [-1.0, 0.0, 0.0],
            Face::Y0 => [0.0, 1.0, 0.0],
            Face::Y1 => [0.0, -1.0, 0.0],
        }
    }

    /// The tiles' colour at point `q` on this face.
    fn colour(self, q: V3) -> V3 {
        match self {
            Face::Floor => floor_tiles(q[0], q[1]),
            Face::X0 | Face::X1 => tiles(q[1], q[2], q[2] > WALL - 0.065, 5),
            Face::Y0 | Face::Y1 => tiles(q[0], q[2], q[2] > WALL - 0.065, 7),
        }
    }
}

/// Where a ray from `p` (inside the basin) going `d` first meets its floor or a wall: how
/// far, and which.
fn hit_basin(p: V3, d: V3) -> (f32, Face) {
    let mut s = if d[2] < -1e-6 { -p[2] / d[2] } else { 1e9 };
    let mut face = Face::Floor;
    if d[0] > 1e-6 && (LX - p[0]) / d[0] < s {
        s = (LX - p[0]) / d[0];
        face = Face::X1;
    } else if d[0] < -1e-6 && -p[0] / d[0] < s {
        s = -p[0] / d[0];
        face = Face::X0;
    }
    if d[1] > 1e-6 && (LY - p[1]) / d[1] < s {
        s = (LY - p[1]) / d[1];
        face = Face::Y1;
    } else if d[1] < -1e-6 && -p[1] / d[1] < s {
        s = -p[1] / d[1];
        face = Face::Y0;
    }
    (s.max(0.0), face)
}

/// Whether the sun reaches point `p` in the basin, or the walls shade it (towards the sun,
/// the ray leaves the basin below the terrace's edge).
fn sunlit(p: V3, sun: V3) -> bool {
    if sun[2] <= 0.0 {
        return false;
    }
    let flat = [sun[0], sun[1], 0.0];
    let mut s = 1e9f32;
    if flat[0] > 1e-6 {
        s = s.min((LX - p[0]) / flat[0]);
    } else if flat[0] < -1e-6 {
        s = s.min(-p[0] / flat[0]);
    }
    if flat[1] > 1e-6 {
        s = s.min((LY - p[1]) / flat[1]);
    } else if flat[1] < -1e-6 {
        s = s.min(-p[1] / flat[1]);
    }
    p[2] + sun[2] * s >= TOP
}

/// Light bent into water through a surface facing `n` (`d` going in, one long; Snell).
fn refract(d: V3, n: V3) -> V3 {
    let eta = 1.0 / WATER;
    let cos_i = (-math::dot(d, n)).clamp(0.0, 1.0);
    let k = 1.0 - eta * eta * (1.0 - cos_i * cos_i);
    math::normalize(math::add(math::scale(d, eta), math::scale(n, eta * cos_i - libm::sqrtf(k.max(0.0)))))
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Duck,
    Ball,
}

/// A toy on the water (or dropped towards it): where it is, how fast it goes, how it leans
/// with the waves and which way it faces.
#[derive(Clone, Copy)]
struct Toy {
    kind: Kind,
    p: V3,
    v: V3,
    r: f32,
    lean: [f32; 2],
    heading: f32,
    spin: f32,
    afloat: bool,
}

impl Toy {
    fn new(kind: Kind, x: f32, y: f32, z: f32, heading: f32) -> Toy {
        let r = if kind == Kind::Duck { 0.055 } else { 0.07 };
        Toy { kind, p: [x, y, z], v: [0.0; 3], r, lean: [0.0; 2], heading, spin: 0.0, afloat: false }
    }

    /// How deep it sits in still water (a share of its size).
    fn draft(&self) -> f32 {
        if self.kind == Kind::Duck { 0.35 * self.r } else { 0.3 * self.r }
    }

    /// The ball the water sees it as (its middle and size), for what shows through the water.
    fn body(&self) -> (V3, f32) {
        (self.p, self.r)
    }
}

pub struct PoolScene {
    basin: Basin,
    time: f32,
    steps: usize,
    light: usize,
    rain: bool,
    pour: bool,
    paddle: bool,
    paddle_x: f32,
    /// A jolt under way: how long it has left.
    jolt: f32,
    toys: Vec<Toy>,
    rng: Rng,
    /// Raindrops falling (where each is, how fast it falls).
    drops: Vec<(V3, f32)>,
    /// What the pointer has hold of: a toy, the water (stirring), or the view (turning).
    hold: Hold,
    yaw: f32,
    view: (usize, usize),
    stage: Stage,
    caustics: Vec<f32>,
    pavers: Texture,
    grass: Texture,
    ball: Texture,
    sphere: Mesh,
    drum: Mesh,
    cube: Mesh,
    jug: Mesh,
}

#[derive(Clone, Copy, PartialEq)]
enum Hold {
    Nothing,
    Toy(usize),
    Water,
    View,
}

impl PoolScene {
    pub fn new(w: usize, h: usize) -> PoolScene {
        let mut basin = Basin::new(NX, NY, DX);
        basin.fill(START);
        basin.drag = 0.06;
        let toys = vec![Toy::new(Kind::Duck, LX * 0.32, LY * 0.62, START, 0.6), Toy::new(Kind::Duck, LX * 0.55, LY * 0.30, START, 2.4), Toy::new(Kind::Ball, LX * 0.72, LY * 0.66, START, 0.0)];
        let mut s = PoolScene {
            basin,
            time: 0.0,
            steps: 0,
            light: 0,
            rain: false,
            pour: false,
            paddle: false,
            paddle_x: PADDLE_X,
            jolt: 0.0,
            toys,
            rng: Rng::new(0x5EA_57A2),
            drops: Vec::new(),
            hold: Hold::Nothing,
            yaw: -2.35,
            view: (w, h),
            stage: Stage::new(),
            caustics: vec![1.0; CW * CH],
            pavers: Self::pavers(),
            grass: view::grass(256, 256, 21),
            ball: Self::beach_ball(),
            sphere: Mesh::sphere(12, 20),
            drum: stage::drum(1.0, 1.0, 1.0, 20),
            cube: Mesh::cube(),
            jug: stage::drum(0.068, 0.055, 0.2, 24),
        };
        for t in s.toys.iter_mut() {
            t.p[2] = START - t.draft();
            t.afloat = true;
        }
        // (A little while of the breeze, so the water isn't glassy at first.)
        for _ in 0..20 {
            s.step(1.0 / 30.0);
        }
        s
    }

    /// The terrace's stone slabs (half a metre each, in two shades, with mortar between).
    fn pavers() -> Texture {
        view::picture(256, 256, &|x, y| {
            let (fx, fy) = (x as f32 / 128.0, y as f32 / 128.0);
            let (ix, iy) = (libm::floorf(fx), libm::floorf(fy));
            let edge = (fx - ix).min(1.0 - (fx - ix)).min(fy - iy).min(1.0 - (fy - iy));
            let n = view::noise(x as f32 * 0.21, y as f32 * 0.21, 9) * 0.10 + view::noise(x as f32 * 0.9, y as f32 * 0.9, 4) * 0.04;
            let shade = unit(hash(ix as u32 * 31 + iy as u32 * 17 + 5)) * 0.08;
            let base = if edge < 0.012 { 0.55 } else { 0.80 + shade + n - 0.06 };
            view::rgb_f(base * 235.0, base * 222.0, base * 200.0)
        })
    }

    /// A beach ball's six panels, red, yellow, blue and white, round from pole to pole.
    fn beach_ball() -> Texture {
        let cols = [[230.0, 50.0, 45.0], [250.0, 250.0, 245.0], [250.0, 205.0, 40.0], [250.0, 250.0, 245.0], [40.0, 110.0, 225.0], [250.0, 250.0, 245.0]];
        view::picture(96, 48, &|x, y| {
            let v = y as f32 / 47.0;
            if !(0.09..=0.91).contains(&v) {
                return view::rgb_f(250.0, 250.0, 245.0);
            }
            let c = cols[(x * 6 / 96) % 6];
            view::rgb_f(c[0], c[1], c[2])
        })
    }

    /// The water's height (from the floor) at the corners between columns, the edges included.
    fn corners(&self) -> Vec<f32> {
        let b = &self.basin;
        let mut z = vec![0.0f32; (NX + 1) * (NY + 1)];
        for j in 0..=NY {
            for i in 0..=NX {
                let mut sum = 0.0;
                let mut n = 0.0;
                for (di, dj) in [(0usize, 0usize), (1, 0), (0, 1), (1, 1)] {
                    let (ci, cj) = (i as isize - 1 + di as isize, j as isize - 1 + dj as isize);
                    if ci >= 0 && cj >= 0 && (ci as usize) < NX && (cj as usize) < NY {
                        sum += b.h[cj as usize * NX + ci as usize];
                        n += 1.0;
                    }
                }
                z[j * (NX + 1) + i] = sum / n;
            }
        }
        z
    }

    /// The bright lines on the floor: the sun bent through the surface at every corner and
    /// followed down to the floor; each little patch of surface lands as a patch of floor,
    /// brighter as it's squeezed smaller (its light gathered), dimmer as it spreads; patches
    /// the walls keep the sun off land none. Added up on a picture of the floor, softened a
    /// little.
    fn work_out_caustics(&mut self, z: &[f32], l: &Light) {
        let map = &mut self.caustics;
        map.fill(0.0);
        if l.sun[2] <= 0.05 {
            map.fill(1.0);
            return;
        }
        let down = math::scale(l.sun, -1.0);
        let t = self.time;
        let px = (CW as f32) / LX;
        // Each corner's landing place on the floor (texels), or none where it's in shade.
        let mut land: Vec<Option<[f32; 2]>> = vec![None; (NX + 1) * (NY + 1)];
        for j in 0..=NY {
            for i in 0..=NX {
                let k = j * (NX + 1) + i;
                let h = z[k];
                let (x, y) = (i as f32 * DX, j as f32 * DX);
                if !sunlit([x, y, h], l.sun) {
                    continue;
                }
                let (l_, r_) = (if i > 0 { z[k - 1] } else { h }, if i < NX { z[k + 1] } else { h });
                let (d_, u_) = (if j > 0 { z[k - NX - 1] } else { h }, if j < NY { z[k + NX + 1] } else { h });
                let rp = ripple(x, y, t);
                let sx = (r_ - l_) / (if i > 0 && i < NX { 2.0 * DX } else { DX }) + rp[0];
                let sy = (u_ - d_) / (if j > 0 && j < NY { 2.0 * DX } else { DX }) + rp[1];
                let n = math::normalize([-sx, -sy, 1.0]);
                let tr = refract(down, n);
                let reach = h / (-tr[2]).max(0.05);
                land[k] = Some([(x + tr[0] * reach) * px, (y + tr[1] * reach) * px]);
            }
        }
        // (The light a patch of surface takes in, spread over where it lands.)
        let patch = (DX * px) * (DX * px);
        for j in 0..NY {
            for i in 0..NX {
                let k = j * (NX + 1) + i;
                let (Some(a), Some(b), Some(c), Some(d)) = (land[k], land[k + 1], land[k + NX + 2], land[k + NX + 1]) else { continue };
                let area = 0.5 * ((a[0] - c[0]) * (b[1] - d[1]) - (b[0] - d[0]) * (a[1] - c[1])).abs();
                let bright = (patch / area.max(patch * 0.08)).min(8.0);
                fill_triangle(map, a, b, c, bright);
                fill_triangle(map, a, c, d, bright);
            }
        }
        // Softened: each texel with its neighbours.
        let old = map.clone();
        for y in 0..CH {
            for x in 0..CW {
                let mut s = 0.0;
                let mut w = 0.0;
                for (dx, dy, k) in [(0i32, 0i32, 4.0f32), (-1, 0, 2.0), (1, 0, 2.0), (0, -1, 2.0), (0, 1, 2.0), (-1, -1, 1.0), (1, -1, 1.0), (-1, 1, 1.0), (1, 1, 1.0)] {
                    let (xx, yy) = (x as i32 + dx, y as i32 + dy);
                    if xx >= 0 && yy >= 0 && (xx as usize) < CW && (yy as usize) < CH {
                        s += old[yy as usize * CW + xx as usize] * k;
                        w += k;
                    }
                }
                map[y * CW + x] = s / w;
            }
        }
    }

    /// Where the pointer at (x, y) on the picture meets the water (roughly at its level), if
    /// it's over the basin.
    fn on_water(&self, x: f32, y: f32) -> Option<V3> {
        let (o, d) = self.stage.ray(x, y);
        let level = self.basin.volume() / (LX * LY);
        if d[2] >= -1e-4 {
            return None;
        }
        let s = (level - o[2]) / d[2];
        let p = math::add(o, math::scale(d, s));
        (p[0] > 0.0 && p[0] < LX && p[1] > 0.0 && p[1] < LY).then_some(p)
    }

    fn toy_at(&self, x: f32, y: f32) -> Option<usize> {
        let (o, d) = self.stage.ray(x, y);
        let mut best = None;
        for (k, t) in self.toys.iter().enumerate() {
            let oc = math::sub(o, t.p);
            let b = math::dot(oc, d);
            let c = math::dot(oc, oc) - t.r * t.r * 1.6;
            let disc = b * b - c;
            if disc >= 0.0 {
                let s = -b - libm::sqrtf(disc);
                if s > 0.0 && best.is_none_or(|(_, bs)| s < bs) {
                    best = Some((k, s));
                }
            }
        }
        best.map(|b| b.0)
    }

    /// The toys a step on: floating at the water's level, leaning with its slope, carried by
    /// it and sliding down its waves, pushing water aside as they go; dropped ones falling in.
    fn float_toys(&mut self, dt: f32) {
        let held = if let Hold::Toy(k) = self.hold { Some(k) } else { None };
        for k in 0..self.toys.len() {
            if held == Some(k) {
                continue;
            }
            let mut t = self.toys[k];
            let level = self.basin.depth_at(t.p[0], t.p[1]);
            if !t.afloat {
                t.v[2] -= 9.81 * dt;
                t.p = math::add(t.p, math::scale(t.v, dt));
                if t.p[2] - t.r * 0.5 <= level {
                    // Into the water with a splash.
                    let fall = (-t.v[2]).min(4.0);
                    self.basin.splash(t.p[0], t.p[1], t.r * 1.1, (0.012 * fall).min(0.05));
                    t.afloat = true;
                    t.v = [t.v[0] * 0.3, t.v[1] * 0.3, t.v[2] * 0.2];
                }
            } else {
                let slope = self.basin.slope_at(t.p[0], t.p[1]);
                let w = self.basin.velocity_at(t.p[0], t.p[1]);
                // (Up and down: a spring towards sitting at the level, well damped.)
                let target = level - t.draft();
                t.v[2] += ((target - t.p[2]) * 160.0 - t.v[2] * 14.0) * dt;
                for c in 0..2 {
                    let a = -9.81 * slope[c] * 0.7 + (w[c] - t.v[c]) * 2.2;
                    t.v[c] += a * dt;
                }
                t.p = math::add(t.p, math::scale(t.v, dt));
                for c in 0..2 {
                    t.lean[c] += (slope[c] - t.lean[c]) * (8.0 * dt).min(1.0);
                }
                // (Turning slowly as the water turns under it.)
                t.spin += ((w[1] - t.v[1]) * 0.6 - t.spin) * dt;
                t.heading += t.spin * dt;
                // A toy moving through the water pushes it along.
                let rel = [t.v[0] - w[0], t.v[1] - w[1]];
                if rel[0] * rel[0] + rel[1] * rel[1] > 0.0025 {
                    self.basin.stir(t.p[0], t.p[1], t.r * 1.2, [t.v[0], t.v[1]], 0.08);
                }
            }
            // The walls.
            let m = t.r * 0.95;
            for (c, hi) in [(0usize, LX), (1, LY)] {
                if t.p[c] < m {
                    t.p[c] = m;
                    t.v[c] = t.v[c].abs() * 0.3;
                } else if t.p[c] > hi - m {
                    t.p[c] = hi - m;
                    t.v[c] = -t.v[c].abs() * 0.3;
                }
            }
            self.toys[k] = t;
        }
        // Toys bumping into each other: pushed apart.
        for a in 0..self.toys.len() {
            for b in a + 1..self.toys.len() {
                let d = [self.toys[b].p[0] - self.toys[a].p[0], self.toys[b].p[1] - self.toys[a].p[1]];
                let dist = libm::sqrtf(d[0] * d[0] + d[1] * d[1]);
                let min = (self.toys[a].r + self.toys[b].r) * 0.95;
                if dist < min && dist > 1e-5 {
                    let push = (min - dist) * 0.5 / dist;
                    for c in 0..2 {
                        self.toys[a].p[c] -= d[c] * push;
                        self.toys[b].p[c] += d[c] * push;
                        let rel = (self.toys[b].v[c] - self.toys[a].v[c]) * 0.5;
                        self.toys[a].v[c] += rel * 0.5;
                        self.toys[b].v[c] -= rel * 0.5;
                    }
                }
            }
        }
    }

}

fn duck(sphere: &Mesh, st: &mut Stage, t: &Toy, bright: V3) {
    let place = Mat4::translate(t.p).mul(&Mat4::rotate_y(t.lean[0] * 0.8)).mul(&Mat4::rotate_x(-t.lean[1] * 0.8)).mul(&Mat4::rotate_z(t.heading));
    let r = t.r;
    let tint = |c: V3| view::rgb_f(c[0] * bright[0] * 255.0, c[1] * bright[1] * 255.0, c[2] * bright[2] * 255.0);
    let yellow = Look::plain(tint([0.98, 0.82, 0.16])).shiny(0.55);
    st.put(sphere, &place.mul(&Mat4::translate([0.0, 0.0, r * 0.15])).mul(&Mat4::scale([r * 1.25, r * 0.95, r * 0.72])), &yellow);
    // (The tail turned up at the back.)
    st.put(sphere, &place.mul(&Mat4::translate([-r * 1.05, 0.0, r * 0.55])).mul(&Mat4::scale([r * 0.35, r * 0.25, r * 0.28])), &yellow);
    let head = place.mul(&Mat4::translate([r * 0.72, 0.0, r * 0.95]));
    st.put(sphere, &head.mul(&Mat4::scale([r * 0.52, r * 0.52, r * 0.52])), &yellow);
    st.put(sphere, &head.mul(&Mat4::translate([r * 0.5, 0.0, -r * 0.08])).mul(&Mat4::scale([r * 0.32, r * 0.22, r * 0.09])), &Look::plain(tint([0.96, 0.45, 0.08])).shiny(0.4));
    for side in [-1.0f32, 1.0] {
        st.put(sphere, &head.mul(&Mat4::translate([r * 0.33, side * r * 0.3, r * 0.15])).mul(&Mat4::scale([r * 0.08, r * 0.08, r * 0.08])), &Look::plain(0x101010).shiny(0.9));
    }
}

fn beach_ball_toy(sphere: &Mesh, ball: &Texture, st: &mut Stage, t: &Toy, bright: V3) {
    let place = Mat4::translate(t.p).mul(&Mat4::rotate_z(t.heading)).mul(&Mat4::rotate_y(t.lean[0])).mul(&Mat4::rotate_x(core::f32::consts::FRAC_PI_2 - t.lean[1])).mul(&Mat4::scale([t.r, t.r, t.r]));
    let c = view::rgb_f(bright[0] * 255.0, bright[1] * 255.0, bright[2] * 255.0);
    st.put(sphere, &place, &Look { colour: c, ..Look::with(ball) }.shiny(0.6));
}

/// A flat frame at height `z`: the rectangle `outer` (x0, y0, x1, y1) less `inner`, as four
/// pieces, its picture repeating every `tile` metres.
fn frame(inner: [f32; 4], outer: [f32; 4], z: f32, tile: f32) -> Mesh {
    let mut m = Mesh::default();
    let [ix0, iy0, ix1, iy1] = inner;
    let [ox0, oy0, ox1, oy1] = outer;
    for (x0, y0, x1, y1) in [(ox0, oy0, ox1, iy0), (ox0, iy1, ox1, oy1), (ox0, iy0, ix0, iy1), (ix1, iy0, ox1, iy1)] {
        let base = m.vertices.len() as u32;
        for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y1)] {
            m.vertices.push(Vertex { pos: [x, y, z], normal: [0.0, 0.0, 1.0], uv: [x / tile, y / tile] });
        }
        m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    m
}

/// Add `v` to every texel of `map` whose middle lies inside the triangle (a, b, c), corners
/// in texels.
fn fill_triangle(map: &mut [f32], a: [f32; 2], b: [f32; 2], c: [f32; 2], v: f32) {
    let x0 = (a[0].min(b[0]).min(c[0]) - 0.5).max(0.0) as usize;
    let x1 = ((a[0].max(b[0]).max(c[0]) + 0.5).max(0.0) as usize).min(CW - 1);
    let y0 = (a[1].min(b[1]).min(c[1]) - 0.5).max(0.0) as usize;
    let y1 = ((a[1].max(b[1]).max(c[1]) + 0.5).max(0.0) as usize).min(CH - 1);
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    if area.abs() < 1e-9 || x0 > x1 || y0 > y1 {
        return;
    }
    let s = area.signum();
    for y in y0..=y1 {
        let py = y as f32 + 0.5;
        for x in x0..=x1 {
            let px = x as f32 + 0.5;
            let e0 = ((b[0] - a[0]) * (py - a[1]) - (b[1] - a[1]) * (px - a[0])) * s;
            let e1 = ((c[0] - b[0]) * (py - b[1]) - (c[1] - b[1]) * (px - b[0])) * s;
            let e2 = ((a[0] - c[0]) * (py - c[1]) - (a[1] - c[1]) * (px - c[0])) * s;
            if e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0 {
                map[y * CW + x] += v;
            }
        }
    }
}

/// The lit colour of the basin's tiles at `q` on face `f`, out of the water (`under`: under
/// it, the caustics taking the place of plain sunlight on the floor, and the sun's way down
/// through the water taking some of each colour).
struct Lit<'a> {
    light: Light,
    under_sun: V3,
    /// The water's level, about (for how far the sun comes down through it).
    level: f32,
    caustics: &'a [f32],
    toys: &'a [(V3, f32, V3)],
}

impl Lit<'_> {
    fn caustic(&self, x: f32, y: f32) -> f32 {
        let (fx, fy) = ((x / LX * CW as f32 - 0.5).clamp(0.0, CW as f32 - 1.001), (y / LY * CH as f32 - 0.5).clamp(0.0, CH as f32 - 1.001));
        let (i, j) = (fx as usize, fy as usize);
        let (tx, ty) = (fx - i as f32, fy - j as f32);
        let k = j * CW + i;
        let (i1, j1) = (if i + 1 < CW { 1 } else { 0 }, if j + 1 < CH { CW } else { 0 });
        let a = self.caustics[k] + (self.caustics[k + i1] - self.caustics[k]) * tx;
        let b = self.caustics[k + j1] + (self.caustics[k + j1 + i1] - self.caustics[k + j1]) * tx;
        a + (b - a) * ty
    }

    fn at(&self, q: V3, f: Face, under: bool) -> V3 {
        let l = &self.light;
        let n = f.normal();
        let colour = f.colour(q);
        let mut light: V3 = core::array::from_fn(|c| l.round[c] * if under { 0.62 } else { 0.7 });
        if under {
            // The sun come down through the water: on the floor as its bright lines (they
            // already leave out what the walls shade); on a wall, plainly, where it faces it.
            let direct = match f {
                // (The moon's are fainter: its light is.)
                Face::Floor => self.caustic(q[0], q[1]) * (-self.under_sun[2]).max(0.0) * l.disc,
                _ => {
                    let facing = (-math::dot(n, self.under_sun)).max(0.0);
                    if sunlit(q, l.sun) { facing * 0.95 } else { 0.0 }
                }
            };
            let way = (self.level - q[2]).max(0.0);
            // (A toy's shadow on the floor, below it towards the sun.)
            let mut shade = 1.0;
            if f == Face::Floor {
                for &(c, r, _) in self.toys {
                    let s = c[2] / (-self.under_sun[2]).max(0.1);
                    let (sx, sy) = (c[0] + self.under_sun[0] * s, c[1] + self.under_sun[1] * s);
                    let d = libm::sqrtf((q[0] - sx) * (q[0] - sx) + (q[1] - sy) * (q[1] - sy));
                    shade *= 0.45 + 0.55 * ((d - r * 0.55) / (r * 0.6)).clamp(0.0, 1.0);
                }
            }
            let path = way / (-self.under_sun[2]).max(0.2);
            for c in 0..3 {
                light[c] += l.sun_col[c] * direct * shade * libm::expf(-TAKES[c] * path) * 0.92;
            }
        } else if sunlit(q, l.sun) {
            let facing = math::dot(n, l.sun).max(0.0);
            for c in 0..3 {
                light[c] += l.sun_col[c] * facing * 0.85;
            }
        }
        if l.lamps {
            for &(p, dir) in &LAMPS {
                let d = math::sub(p, q);
                let d2 = math::dot(d, d);
                let dist = libm::sqrtf(d2).max(1e-4);
                if dist < 0.028 && f.normal() == dir {
                    // (The lamp itself.)
                    return [3.0 * LAMP_COL[0], 3.0 * LAMP_COL[1], 3.0 * LAMP_COL[2]];
                }
                let towards = math::scale(d, 1.0 / dist);
                let falls = (math::dot(n, towards)).max(0.0) * libm::powf((math::dot(dir, math::scale(towards, -1.0))).max(0.0), 0.6);
                let k = 0.25 * falls / (0.02 + d2) * if under { libm::expf(-TAKES[2] * dist) } else { 0.0 };
                for c in 0..3 {
                    light[c] += LAMP_COL[c] * k;
                }
            }
        }
        core::array::from_fn(|c| colour[c] * light[c])
    }
}

/// The basin's tiles out of the water (the walls above it, the floor where it's dry).
struct Tiles<'a> {
    mvp: Mat4,
    lit: &'a Lit<'a>,
}

impl Shader for Tiles<'_> {
    type Vertex = Vertex;
    const VARYINGS: usize = 2;

    fn vertex(&self, v: &Vertex, out: &mut Varyings) -> V4 {
        out[0] = [v.pos[0], v.pos[1], v.pos[2], 1.0];
        out[1] = [v.normal[0], v.normal[1], v.normal[2], 0.0];
        self.mvp.transform([v.pos[0], v.pos[1], v.pos[2], 1.0])
    }

    fn fragment(&self, var: &Varyings, _front: bool) -> Option<V4> {
        let q = [var[0][0], var[0][1], var[0][2]];
        let f = if var[1][2] > 0.5 {
            Face::Floor
        } else if var[1][0] > 0.5 {
            Face::X0
        } else if var[1][0] < -0.5 {
            Face::X1
        } else if var[1][1] > 0.5 {
            Face::Y0
        } else {
            Face::Y1
        };
        let c = self.lit.at(q, f, false);
        Some([c[0], c[1], c[2], 1.0])
    }
}

/// The water's surface, drawn by following the light at every point of it.
struct Surface<'a> {
    mvp: Mat4,
    eye: V3,
    time: f32,
    lit: &'a Lit<'a>,
}

impl Shader for Surface<'_> {
    type Vertex = Vertex;
    const VARYINGS: usize = 2;

    fn vertex(&self, v: &Vertex, out: &mut Varyings) -> V4 {
        out[0] = [v.pos[0], v.pos[1], v.pos[2], 1.0];
        out[1] = [v.normal[0], v.normal[1], v.normal[2], 0.0];
        self.mvp.transform([v.pos[0], v.pos[1], v.pos[2], 1.0])
    }

    fn fragment(&self, var: &Varyings, _front: bool) -> Option<V4> {
        let lit = self.lit;
        let l = &lit.light;
        let p = [var[0][0], var[0][1], var[0][2]];
        let rp = ripple(p[0], p[1], self.time);
        let n = math::normalize([var[1][0] - rp[0] * var[1][2], var[1][1] - rp[1] * var[1][2], var[1][2]]);
        let d = math::normalize(math::sub(p, self.eye));
        let cos_i = (-math::dot(d, n)).clamp(0.0, 1.0);
        // Off the surface: the walls above the water where it meets them, else the sky; and
        // the sun's glint.
        let r = math::sub(d, math::scale(n, -2.0 * cos_i));
        let r = [r[0], r[1], r[2].abs()];
        let mirrored = {
            // (Up the walls: where the reflected ray meets the wall it's heading for.)
            let mut wall = None;
            if r[0].abs() + r[1].abs() > 1e-4 {
                let flat = [r[0], r[1], 0.0];
                let mut sw = 1e9f32;
                let mut fw = Face::Floor;
                if flat[0] > 1e-6 && (LX - p[0]) / flat[0] < sw {
                    sw = (LX - p[0]) / flat[0];
                    fw = Face::X1;
                } else if flat[0] < -1e-6 && -p[0] / flat[0] < sw {
                    sw = -p[0] / flat[0];
                    fw = Face::X0;
                }
                if flat[1] > 1e-6 && (LY - p[1]) / flat[1] < sw {
                    sw = (LY - p[1]) / flat[1];
                    fw = Face::Y1;
                } else if flat[1] < -1e-6 && -p[1] / flat[1] < sw {
                    sw = -p[1] / flat[1];
                    fw = Face::Y0;
                }
                let z = p[2] + r[2] * sw;
                if fw != Face::Floor && z < TOP {
                    wall = Some(lit.at([p[0] + r[0] * sw, p[1] + r[1] * sw, z], fw, false));
                }
            }
            wall.unwrap_or_else(|| sky(l, r))
        };
        let near = math::dot(r, l.sun).max(0.0);
        let mut glint = near;
        for _ in 0..8 {
            glint *= glint;
        }
        let glint = if sunlit(p, l.sun) { glint * 7.0 * l.disc } else { 0.0 };
        // Through it: bent down to the tiles (or a toy under the water), the water taking a
        // little of each colour on the way, and giving back its own from the light in it.
        let t = refract(d, n);
        let (mut s, f) = hit_basin(p, t);
        let mut under: Option<V3> = None;
        for &(c, rr, col) in lit.toys {
            let oc = math::sub(p, c);
            let b = math::dot(oc, t);
            let cc = math::dot(oc, oc) - rr * rr;
            let disc = b * b - cc;
            if disc > 0.0 {
                let st = -b - libm::sqrtf(disc);
                if st > 0.0 && st < s {
                    s = st;
                    let q = math::add(p, math::scale(t, st));
                    let nn = math::normalize(math::sub(q, c));
                    let sun = (-math::dot(nn, lit.under_sun)).max(0.0);
                    under = Some(core::array::from_fn(|k| col[k] * (l.round[k] * 0.6 + l.sun_col[k] * sun * 0.8)));
                }
            }
        }
        let q = math::add(p, math::scale(t, s));
        let seen = under.unwrap_or_else(|| lit.at(q, f, true));
        let glow: V3 = {
            let mut g: V3 = core::array::from_fn(|c| [0.02, 0.10, 0.13][c] * (l.round[c] * 1.4 + l.sun_col[c] * 0.5 * l.sun[2].max(0.0)));
            if l.lamps {
                for &(lp, _) in &LAMPS {
                    let d2 = math::dot(math::sub(lp, q), math::sub(lp, q));
                    for c in 0..3 {
                        g[c] += [0.10, 0.45, 0.55][c] * 0.3 / (0.05 + d2);
                    }
                }
            }
            g
        };
        let through: V3 = core::array::from_fn(|c| {
            let kept = libm::expf(-TAKES[c] * s);
            seen[c] * kept + glow[c] * (1.0 - kept)
        });
        let m = 1.0 - cos_i;
        let m2 = m * m;
        let fres = F0 + (1.0 - F0) * m2 * m2 * m;
        let out: V3 = core::array::from_fn(|c| through[c] + (mirrored[c] - through[c]) * fres + l.sun_col[c] * glint);
        Some([out[0], out[1], out[2], 1.0])
    }
}

impl Scene for PoolScene {
    fn step(&mut self, dt: f32) {
        self.time += dt;
        let t = self.time;
        // The paddle at the near end, pushing the water to and fro.
        if self.paddle {
            let w = core::f32::consts::TAU / PADDLE_T;
            self.paddle_x = PADDLE_X + PADDLE_A * libm::sinf(w * t);
            let speed = PADDLE_A * w * libm::cosf(w * t);
            let i = (self.paddle_x / DX) as usize + 1;
            for j in 0..NY {
                self.basin.u[j * (NX + 1) + i] = speed;
            }
        }
        // A jolt: the basin pushed one way for a moment, the water left behind.
        self.basin.push = if self.jolt > 0.0 {
            self.jolt -= dt;
            [-3.2, -1.1]
        } else {
            [0.0, 0.0]
        };
        // The breeze: now and then a breath on the water somewhere.
        for _ in 0..2 {
            let (x, y) = (self.rng.unit() as f32 * LX, self.rng.unit() as f32 * LY);
            let a = self.rng.unit() as f32 * core::f32::consts::TAU;
            self.basin.stir(x, y, 0.05, [0.03 * libm::cosf(a), 0.03 * libm::sinf(a)], 0.25);
        }
        // Rain: drops falling, each landing as a little dent in the water (its rings).
        if self.rain {
            for _ in 0..8 {
                let (x, y) = (self.rng.unit() as f32 * (LX + 1.2) - 0.6, self.rng.unit() as f32 * (LY + 1.2) - 0.6);
                self.drops.push(([x, y, TOP + 1.4 + self.rng.unit() as f32 * 0.6], 4.5));
            }
        }
        let level = self.basin.volume() / (LX * LY);
        let mut landed = Vec::new();
        self.drops.retain_mut(|(p, v)| {
            *v += 9.81 * dt;
            p[2] -= *v * dt;
            let inside = p[0] > 0.0 && p[0] < LX && p[1] > 0.0 && p[1] < LY;
            let floor = if inside { level } else { TOP };
            if p[2] <= floor {
                if inside {
                    landed.push([p[0], p[1]]);
                }
                return false;
            }
            true
        });
        for p in landed {
            self.basin.splash(p[0], p[1], 0.022, 0.008);
            self.basin.add(p[0], p[1], 0.01, 2e-7);
        }
        // The jug pouring in: water added where the stream lands, pushing a dimple in it.
        if self.pour {
            if level >= BRIM {
                self.pour = false;
            } else {
                self.basin.add(POUR_AT[0], POUR_AT[1], 0.028, POUR * dt);
                self.basin.splash(POUR_AT[0], POUR_AT[1], 0.03, 0.004);
            }
        }
        self.steps = self.basin.step(dt);
        self.float_toys(dt);
    }

    fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32) {
        self.view = (w, h);
        let mut l = lights()[self.light];
        if self.rain {
            // (Overcast: the sun behind cloud, the sky greyer.)
            for c in 0..3 {
                l.sun_col[c] *= 0.45;
                l.round[c] *= 1.3;
                l.top[c] = l.top[c] * 0.45 + 0.30 * l.bright[c];
                l.horizon[c] = l.horizon[c] * 0.55 + 0.25 * l.bright[c];
                l.bright[c] *= 0.8;
            }
            l.disc *= 0.3;
        }
        let z = self.corners();
        self.work_out_caustics(&z, &l);
        let mid = [LX / 2.0, LY / 2.0, 0.12];
        let (el, dist) = (0.70f32, 2.15f32);
        let eye = [mid[0] + dist * libm::cosf(el) * libm::cosf(self.yaw), mid[1] + dist * libm::cosf(el) * libm::sinf(self.yaw), mid[2] + dist * libm::sinf(el)];
        let bright = l.bright;
        let st = &mut self.stage;
        st.begin(w, h, 0);
        st.restless();
        st.camera_range(eye, mid, [0.0, 0.0, 1.0], 0.78, 0.05, 400.0);
        st.light = l.sun;
        st.backdrop(0, 0);
        // The sky round about.
        let (mut gv, mut gi) = (Vec::new(), Vec::new());
        {
            const AZ: usize = 32;
            let elevs = [-6.0f32, 0.0, 4.0, 10.0, 20.0, 35.0, 55.0, 75.0, 89.0];
            let far = 300.0;
            let base = gv.len() as u32;
            for &e in &elevs {
                for a in 0..=AZ {
                    let az = a as f32 / AZ as f32 * core::f32::consts::TAU;
                    let (ce, se) = (libm::cosf(e.to_radians()), libm::sinf(e.to_radians()));
                    let dir = [ce * libm::cosf(az), ce * libm::sinf(az), se];
                    gv.push(GlowVertex { pos: math::add(eye, math::scale(dir, far)), light: sky(&l, [dir[0], dir[1], dir[2].max(0.0)]) });
                }
            }
            for r in 0..elevs.len() - 1 {
                for a in 0..AZ as u32 {
                    let (p, q) = (base + (r as u32) * (AZ as u32 + 1) + a, base + (r as u32 + 1) * (AZ as u32 + 1) + a);
                    gi.extend_from_slice(&[p, p + 1, q, p + 1, q + 1, q]);
                }
            }
            let sun_at = math::add(eye, math::scale(l.sun, far * 0.9));
            view::halo(&mut gv, &mut gi, st, sun_at, far * 0.025 * l.disc, [l.sun_col[0] * 2.0, l.sun_col[1] * 2.0, l.sun_col[2] * 2.0]);
            if l.lamps {
                for k in 0..200u32 {
                    let (u, v) = (unit(hash(k * 2 + 31)), unit(hash(k * 2 + 32)));
                    let e = libm::asinf(0.08 + 0.92 * v * v);
                    let az = u * core::f32::consts::TAU;
                    let dir = [libm::cosf(e) * libm::cosf(az), libm::cosf(e) * libm::sinf(az), libm::sinf(e)];
                    let b = 0.35 + 0.8 * unit(hash(k + 777));
                    view::halo(&mut gv, &mut gi, st, math::add(eye, math::scale(dir, far * 0.8)), far * 0.003, [b * 0.9, b * 0.92, b]);
                }
            }
        }
        view::glow(st, &gv, &gi);
        let tint = |c: V3| view::rgb_f(c[0] * 255.0, c[1] * 255.0, c[2] * 255.0);
        // The terrace round the basin, and the lawn round the terrace (each four pieces round
        // a hole), the lawn a little lower.
        let (ox, oy) = (1.6f32, 1.4f32);
        st.put(&frame([0.0, 0.0, LX, LY], [-ox, -oy, LX + ox, LY + oy], TOP, 1.0), &Mat4::IDENTITY, &Look { colour: tint(bright), ..Look::with(&self.pavers).tiled() }.shiny(0.05));
        st.put(&frame([-ox, -oy, LX + ox, LY + oy], [-40.0, -40.0, 40.0, 40.0], TOP - 0.004, 2.0), &Mat4::IDENTITY, &Look { colour: tint(bright), ..Look::with(&self.grass).tiled() }.shiny(0.0));
        {
            // (The stone edging, a little proud of the terrace, overhanging the water.)
            let stone = Look::plain(tint([0.86 * bright[0], 0.83 * bright[1], 0.78 * bright[2]])).shiny(0.12);
            let e = 0.07;
            for (cx, cy, sx, sy) in [(LX / 2.0, -e / 2.0 + 0.02, LX / 2.0 + e, e / 2.0), (LX / 2.0, LY + e / 2.0 - 0.02, LX / 2.0 + e, e / 2.0), (-e / 2.0 + 0.02, LY / 2.0, e / 2.0, LY / 2.0 - 0.03), (LX + e / 2.0 - 0.02, LY / 2.0, e / 2.0, LY / 2.0 - 0.03)] {
                st.put(&self.cube, &Mat4::translate([cx, cy, TOP + 0.012]).mul(&Mat4::scale([sx, sy, 0.012])), &stone);
            }
        }
        // The basin inside, out of the water, then the water.
        let toys: Vec<(V3, f32, V3)> = self.toys.iter().map(|t| {
            let (c, r) = t.body();
            let col = if t.kind == Kind::Duck { [0.98, 0.82, 0.16] } else { [0.9, 0.55, 0.45] };
            (c, r, col)
        }).collect();
        let under_sun = refract(math::scale(l.sun, -1.0), [0.0, 0.0, 1.0]);
        let level = self.basin.volume() / (LX * LY);
        let lit = Lit { light: l, under_sun, level, caustics: &self.caustics, toys: &toys };
        {
            let mut inside = Mesh::default();
            let quad = |m: &mut Mesh, a: V3, b: V3, c: V3, d: V3, n: V3| {
                let base = m.vertices.len() as u32;
                for p in [a, b, c, d] {
                    m.vertices.push(Vertex { pos: p, normal: n, uv: [0.0, 0.0] });
                }
                m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            };
            quad(&mut inside, [0.0, 0.0, 0.0], [LX, 0.0, 0.0], [LX, LY, 0.0], [0.0, LY, 0.0], [0.0, 0.0, 1.0]);
            quad(&mut inside, [0.0, 0.0, 0.0], [0.0, LY, 0.0], [0.0, LY, TOP], [0.0, 0.0, TOP], [1.0, 0.0, 0.0]);
            quad(&mut inside, [LX, LY, 0.0], [LX, 0.0, 0.0], [LX, 0.0, TOP], [LX, LY, TOP], [-1.0, 0.0, 0.0]);
            quad(&mut inside, [LX, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, TOP], [LX, 0.0, TOP], [0.0, 1.0, 0.0]);
            quad(&mut inside, [0.0, LY, 0.0], [LX, LY, 0.0], [LX, LY, TOP], [0.0, LY, TOP], [0.0, -1.0, 0.0]);
            let shader = Tiles { mvp: st.view_proj(), lit: &lit };
            st.draw(&shader, &Pipeline::SOLID, &inside.vertices, Some(&inside.indices));
        }
        {
            let mut water = Mesh::default();
            for j in 0..=NY {
                for i in 0..=NX {
                    let k = j * (NX + 1) + i;
                    let h = z[k];
                    let (l_, r_) = (if i > 0 { z[k - 1] } else { h }, if i < NX { z[k + 1] } else { h });
                    let (d_, u_) = (if j > 0 { z[k - NX - 1] } else { h }, if j < NY { z[k + NX + 1] } else { h });
                    let sx = (r_ - l_) / (if i > 0 && i < NX { 2.0 * DX } else { DX });
                    let sy = (u_ - d_) / (if j > 0 && j < NY { 2.0 * DX } else { DX });
                    let top = if h > 0.002 { h } else { -0.004 };
                    water.vertices.push(Vertex { pos: [i as f32 * DX, j as f32 * DX, top], normal: math::normalize([-sx, -sy, 1.0]), uv: [0.0, 0.0] });
                }
            }
            for j in 0..NY as u32 {
                for i in 0..NX as u32 {
                    let a = j * (NX as u32 + 1) + i;
                    let b = a + NX as u32 + 1;
                    water.indices.extend_from_slice(&[a, a + 1, b + 1, a, b + 1, b]);
                }
            }
            let shader = Surface { mvp: st.view_proj(), eye: st.eye, time: self.time, lit: &lit };
            st.draw(&shader, &Pipeline::SOLID, &water.vertices, Some(&water.indices));
        }
        // The toys.
        for t in &self.toys {
            match t.kind {
                Kind::Duck => duck(&self.sphere, st, t, bright),
                Kind::Ball => beach_ball_toy(&self.sphere, &self.ball, st, t, bright),
            }
        }
        // The paddle, the jug and its stream, the rain.
        if self.paddle {
            let wood = Look::plain(tint([0.92 * bright[0], 0.92 * bright[1], 0.90 * bright[2]])).shiny(0.3);
            st.put(&self.cube, &Mat4::translate([self.paddle_x, LY / 2.0, WALL * 0.55]).mul(&Mat4::scale([0.008, LY / 2.0 - 0.015, WALL * 0.55])), &wood);
            st.put(&self.drum, &view::stick([self.paddle_x, LY / 2.0, WALL * 1.1], [self.paddle_x + 0.12, LY / 2.0, TOP + 0.35], 0.012), &Look::plain(tint([0.55 * bright[0], 0.38 * bright[1], 0.22 * bright[2]])).shiny(0.2));
        }
        if self.pour {
            // The jug, held tipped over the edge, its spout above where the stream lands: built
            // standing (its spout at the rim on its +x side), turned to face the pool, tipped
            // over and moved so its spout is there.
            let spout = [POUR_AT[0] + 0.05, POUR_AT[1] - 0.10, TOP + 0.30];
            let face = libm::atan2f(POUR_AT[1] - spout[1], POUR_AT[0] - spout[0]);
            let turn = Mat4::rotate_z(face).mul(&Mat4::rotate_y(1.95));
            let lip = [0.085, 0.0, 0.205];
            let at = math::sub(spout, turn.direction(lip));
            let place = Mat4::translate(at).mul(&turn);
            let jug = Look::plain(tint([0.80 * bright[0], 0.42 * bright[1], 0.26 * bright[2]])).shiny(0.45);
            st.put(&self.jug, &place, &jug);
            st.put(&self.drum, &place.mul(&view::stick([0.045, 0.0, 0.19], lip, 0.012)), &jug);
            for (a, b) in [([-0.06f32, 0.0, 0.17], [-0.11, 0.0, 0.14]), ([-0.11, 0.0, 0.14], [-0.105, 0.0, 0.07]), ([-0.105, 0.0, 0.07], [-0.062, 0.0, 0.05])] {
                st.put(&self.drum, &place.mul(&view::stick(a, b, 0.009)), &jug);
            }
            // (The stream: falling from the spout, narrowing as it speeds up.)
            let level = self.basin.depth_at(POUR_AT[0], POUR_AT[1]);
            let water = Look::plain(tint([0.80 * bright[0], 0.92 * bright[1], 1.0 * bright[2]])).clear(0.55).shiny(0.9);
            let n = 8;
            let mut prev = spout;
            for k in 1..=n {
                let f = k as f32 / n as f32;
                let p = [spout[0] + (POUR_AT[0] - spout[0]) * libm::sqrtf(f), spout[1] + (POUR_AT[1] - spout[1]) * libm::sqrtf(f), spout[2] + (level - spout[2]) * f];
                let r = 0.012 * (1.0 - 0.45 * f);
                st.put(&self.drum, &view::stick(prev, p, r), &water);
                prev = p;
            }
        }
        if !self.drops.is_empty() {
            let mut b = Batch::default();
            for (p, v) in &self.drops {
                b.add(&self.drum, &view::stick(*p, [p[0], p[1], p[2] + v * 0.012], 0.0012));
            }
            st.put(&b.mesh, &Mat4::IDENTITY, &Look::plain(tint([0.75 * bright[0], 0.82 * bright[1], 0.9 * bright[2]])).clear(0.5));
        }
        view::finish(st, out, w, h, mark);
    }

    fn press(&mut self, x: f32, y: f32) {
        if let Some(k) = self.toy_at(x, y) {
            self.hold = Hold::Toy(k);
            self.toys[k].v = [0.0; 3];
            return;
        }
        match self.on_water(x, y) {
            Some(p) => {
                // A pebble dropped in.
                self.basin.splash(p[0], p[1], 0.035, 0.03);
                self.hold = Hold::Water;
            }
            None => self.hold = Hold::View,
        }
    }

    fn drag(&mut self, a: (f32, f32), b: (f32, f32), dt: f32) {
        match self.hold {
            Hold::Toy(k) => {
                if let Some(p) = self.on_water(b.0, b.1) {
                    let t = &mut self.toys[k];
                    let lift = (p[2] + 0.06).max(t.p[2]);
                    let to = [p[0], p[1], lift];
                    t.v = math::scale(math::sub(to, t.p), 1.0 / dt.max(0.02));
                    t.p = to;
                    t.afloat = false;
                }
            }
            Hold::Water => {
                if let (Some(p), Some(q)) = (self.on_water(a.0, a.1), self.on_water(b.0, b.1)) {
                    let vel = [((q[0] - p[0]) / dt).clamp(-1.5, 1.5), ((q[1] - p[1]) / dt).clamp(-1.5, 1.5)];
                    // (Along the hand's path, a few places at a time.)
                    for k in 0..4 {
                        let f = (k as f32 + 0.5) / 4.0;
                        self.basin.stir(p[0] + (q[0] - p[0]) * f, p[1] + (q[1] - p[1]) * f, 0.035, vel, 0.5);
                    }
                }
            }
            Hold::View => {
                let w = self.view.0.max(1) as f32;
                self.yaw -= (b.0 - a.0) / w * 3.0;
            }
            Hold::Nothing => {}
        }
    }

    fn release(&mut self) {
        if let Hold::Toy(k) = self.hold {
            // Let go: it drops back onto the water.
            let t = &mut self.toys[k];
            t.v = [t.v[0].clamp(-1.0, 1.0), t.v[1].clamp(-1.0, 1.0), 0.0];
        }
        self.hold = Hold::Nothing;
    }

    fn buttons(&self) -> Vec<(&'static str, bool)> {
        vec![("Again", false), ("Rain", self.rain), ("Pour", self.pour), ("Waves", self.paddle), ("Slosh", false), ("Ball", false), (lights()[self.light].name, false)]
    }

    fn button(&mut self, i: usize) {
        match i {
            0 => {
                let (w, h, light, yaw) = (self.view.0, self.view.1, self.light, self.yaw);
                *self = PoolScene::new(w, h);
                (self.light, self.yaw) = (light, yaw);
            }
            1 => self.rain = !self.rain,
            2 => self.pour = !self.pour && self.basin.volume() / (LX * LY) < BRIM,
            3 => self.paddle = !self.paddle,
            4 => self.jolt = 0.3,
            5 => {
                // A beach ball dropped in from above (the oldest one taken away beyond three).
                let balls = self.toys.iter().filter(|t| t.kind == Kind::Ball).count();
                if balls >= 3 {
                    if let Some(k) = self.toys.iter().position(|t| t.kind == Kind::Ball) {
                        self.toys.remove(k);
                    }
                }
                let (x, y) = (0.25 + self.rng.unit() as f32 * (LX - 0.5), 0.2 + self.rng.unit() as f32 * (LY - 0.4));
                self.toys.push(Toy::new(Kind::Ball, x, y, TOP + 0.6, 0.0));
                if let Hold::Toy(_) = self.hold {
                    self.hold = Hold::Nothing;
                }
            }
            _ => self.light = (self.light + 1) % 3,
        }
    }

    fn hint(&self) -> &'static str {
        "Click the water to drop a pebble in, drag through it to make waves, or pick up a toy. Drag outside to walk round"
    }

    fn figures(&self) -> String {
        let litres = self.basin.volume() * 1000.0;
        format!("{} x {} columns of water, {} short steps a frame, {:.0} litres{}", NX, NY, self.steps, litres, if self.basin.volume() / (LX * LY) >= BRIM { " (full)" } else { "" })
    }
}
