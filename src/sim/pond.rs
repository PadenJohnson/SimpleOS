//! A garden pond with stones round it, its surface `math::wave`'s (waves that travel as
//! water's do), looked at from its side and drawn by following the light at every point
//! of the water (the 3D stage draws the rest):
//!
//! - **Off the surface** (Fresnel): the eye's ray turned about the surface's normal, and
//!   how much of the light is mirrored at that angle (Schlick's form of Fresnel's
//!   equations: a fiftieth looking straight down, nearly all at a grazing angle), showing
//!   the sky, and the sun itself where a wave's side is tilted just right: a sparkle.
//! - **Through the surface** (Snell's law): the ray bent where it enters and followed down
//!   to the floor, so the pebbles seem to wobble; on the way the water takes the red out of
//!   the light the further it goes (Beer and Lambert), so the deep end is greener.
//! - **Sunlight on the floor**: the sun's rays bent the same way, so a wave's crest gathers
//!   them like a lens and its trough spreads them: the bright net that dances on a pool's
//!   floor (caustics). How much brighter is one over how much a small patch of light has
//!   shrunk by the time it lands: the surface's curvature (its second derivatives) says.
//!
//! A pebble dropped in throws up a splash whose drops make rings of their own; rain falls
//! drop by drop.

use alloc::vec;
use alloc::vec::Vec;

use super::view;
use crate::g3d::math::{self, Mat4, V3};
use crate::g3d::mesh::{Mesh, Vertex};
use crate::g3d::stage::{Batch, Look, Stage};
use crate::g3d::{Pipeline, Shader, Texture, Varyings, V4};
use crate::math::par::{self, Shared};
use crate::math::seq::{hash, unit, Pcg};
use crate::math::wave::Pond;

/// Water's refractive index, and how much light it mirrors looking straight down.
const WATER: f32 = 1.333;
const F0: f32 = 0.02;
/// How much of each of red, green and blue the water takes a metre (clear water: mostly red).
const TAKES: [f32; 3] = [1.1, 0.3, 0.2];

pub struct PondScene {
    pub pond: Pond,
    view: (usize, usize),
    stage: Stage,
    /// The pond's floor, as a picture across the whole pond.
    floor: Texture,
    /// Each cell of the surface: its slope each way, and how bright the sun is on the floor
    /// below it.
    optics: Vec<[f32; 4]>,
    rng: Pcg,
    /// Seconds until the next raindrop.
    next_drop: f32,
    /// Drops in the air (a splash's, the rain's): where, how fast, how big.
    drops: Vec<(V3, V3, f32)>,
    stones: [Mesh; 3],
    ground: Texture,
    sun: V3,
    ball: Mesh,
    frame: u64,
}

/// The light's direction: the sun high in the sky, ahead and to the left. (High enough that
/// still water can't mirror it anywhere in view, which glares; only a wave's side tipped
/// towards it catches it, and sparkles.)
fn sun() -> V3 {
    math::normalize([-0.25, 0.3, 0.92])
}

impl PondScene {
    /// For a picture `w` by `h`: a pond 2.4 m across, 1.7 m from front to back, 30 cm deep.
    pub fn new(w: usize, h: usize, seed: u32) -> PondScene {
        let (w, h) = (w.max(64), h.max(64));
        let (lx, ly) = (2.4f32, 1.7f32);
        let gw = if w >= 900 { 512 } else { 256 };
        let gh = if w >= 900 { 256 } else { 128 };
        let pond = Pond::new(gw, gh, lx, ly, 0.3, 1.0 / 30.0, 7.0, 1.2e-5);
        let fw = 1024usize;
        let fh = (fw as f32 * ly / lx) as usize;
        let mut s = PondScene {
            pond,
            view: (w, h),
            stage: Stage::new(),
            floor: Texture::new(fw, fh, pebbles(fw, fh, seed).into_iter().map(|p| p | 0xFF00_0000).collect()),
            optics: vec![[0.0, 0.0, 1.0, 0.0]; gw * gh],
            rng: Pcg(seed | 1),
            next_drop: 0.2,
            drops: Vec::new(),
            stones: [Mesh::default(), Mesh::default(), Mesh::default()],
            ground: view::grass(512, 512, seed ^ 0x77),
            sun: sun(),
            ball: Mesh::sphere(6, 10),
            frame: 0,
        };
        s.stones = rim(lx, ly, seed);
        s.place_camera();
        s
    }

    pub fn size(&self) -> (usize, usize) {
        self.view
    }

    /// The camera: in front of the pond, looking down at it from a person's height, as near
    /// as shows it all with its stones.
    fn place_camera(&mut self) {
        let (w, h) = self.view;
        self.stage.begin(w, h, 0);
        self.place_camera_only();
    }

    /// Where on the water a place in the picture is (metres from the pond's corner).
    fn on_water(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let p = self.stage.on_table(x, y, 0.0)?;
        (p[0] >= 0.0 && p[1] >= 0.0 && p[0] <= self.pond.lx && p[1] <= self.pond.ly).then_some((p[0], p[1]))
    }

    /// A pebble dropped in at (x, y) (the picture's pixels): its rings, and a splash.
    pub fn pebble(&mut self, x: f32, y: f32) {
        let Some((mx, my)) = self.on_water(x, y) else { return };
        self.pond.dip(mx, my, 0.028, 0.018);
        for _ in 0..14 {
            let a = self.rng.next() * core::f32::consts::TAU;
            let out = 0.25 + 0.5 * self.rng.next();
            let up = 1.2 + 1.3 * self.rng.next();
            self.drops.push(([mx, my, 0.01], [libm::cosf(a) * out, libm::sinf(a) * out, up], 0.005 + 0.006 * self.rng.next()));
        }
    }

    /// A finger drawn through the water from (x0, y0) to (x1, y1).
    pub fn finger(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        let (Some((ax, ay)), Some((bx, by))) = (self.on_water(x0, y0), self.on_water(x1, y1)) else { return };
        let len = libm::sqrtf((bx - ax) * (bx - ax) + (by - ay) * (by - ay));
        let steps = ((len / 0.012) as usize + 1).min(40);
        for s in 0..steps {
            let t = (s as f32 + 0.5) / steps as f32;
            self.pond.dip(ax + (bx - ax) * t, ay + (by - ay) * t, 0.016, 0.0022);
        }
    }

    /// `dt` seconds on, with `rain` drops a second falling.
    pub fn step(&mut self, dt: f32, rain: f32) {
        if rain > 0.0 {
            self.next_drop -= dt;
            while self.next_drop <= 0.0 {
                // A drop let go well above the water, falling at near its top speed.
                let (x, y) = (self.rng.next() * self.pond.lx, self.rng.next() * self.pond.ly);
                let size = 0.5 + self.rng.next();
                self.drops.push(([x, y, 1.2], [0.0, 0.0, -6.0], 0.0025 * size));
                // (Drops come at random: the wait for the next is as likely short as that.)
                self.next_drop += -libm::logf(1.0 - 0.999 * self.rng.next()) / rain;
            }
        }
        // The drops in the air fall; those that reach the water make rings there.
        let (lx, ly) = (self.pond.lx, self.pond.ly);
        let mut landed = Vec::new();
        self.drops.retain_mut(|(p, v, r)| {
            v[2] -= 9.81 * dt;
            *p = math::add(*p, math::scale(*v, dt));
            if p[2] <= 0.0 {
                if p[0] > 0.0 && p[1] > 0.0 && p[0] < lx && p[1] < ly {
                    landed.push((p[0], p[1], *r, -v[2]));
                }
                return false;
            }
            true
        });
        for (x, y, r, speed) in landed {
            // (A drop's dent: as wide as a few of it, as deep as its push.)
            self.pond.dip(x, y, 0.004 + 1.6 * r, (0.0008 + 0.45 * r) * (speed / 6.0).min(1.5));
        }
        self.pond.advance();
    }

    pub fn calm(&mut self) {
        self.pond.calm();
        self.drops.clear();
    }

    /// Each cell of the surface: its slopes, and the sunlight on the floor under it (from
    /// the surface's curvature).
    fn look(&mut self) {
        let (gw, gh) = (self.pond.w, self.pond.h);
        let (dx, dy) = (self.pond.lx / gw as f32, self.pond.ly / gh as f32);
        let depth = self.pond.depth;
        let hgt = &self.pond.height;
        let out = Shared(self.optics.as_mut_ptr());
        const BAND: usize = 8;
        par::run(gh.div_ceil(BAND), &|part| {
            let out = &out;
            for j in part * BAND..((part + 1) * BAND).min(gh) {
                let (ju, jd) = (j.saturating_sub(1), (j + 1).min(gh - 1));
                let (up, row, down) = (&hgt[ju * gw..(ju + 1) * gw], &hgt[j * gw..(j + 1) * gw], &hgt[jd * gw..(jd + 1) * gw]);
                for i in 0..gw {
                    let (l, r) = (i.saturating_sub(1), (i + 1).min(gw - 1));
                    let sx = (row[r] - row[l]) / (2.0 * dx);
                    let sy = (down[i] - up[i]) / (2.0 * dy);
                    let hxx = (row[r] - 2.0 * row[i] + row[l]) / (dx * dx);
                    let hyy = (down[i] - 2.0 * row[i] + up[i]) / (dy * dy);
                    let hxy = (down[r] - down[l] - up[r] + up[l]) / (4.0 * dx * dy);
                    // The sun's light on the floor: one over how much a patch of it has
                    // shrunk on the way down (its rays bent by a quarter of the slope).
                    let c = (1.0 - 1.0 / WATER) * depth;
                    let shrink = ((1.0 + c * hxx) * (1.0 + c * hyy) - c * c * hxy * hxy).abs();
                    let light = (1.0 / shrink.max(0.22)).min(4.5);
                    // SAFETY: each band writes only its own rows.
                    unsafe { *out.0.add(j * gw + i) = [sx, sy, light, 0.0] };
                }
            }
        });
    }
}

/// The water's surface, drawn by following the light at every point of it.
struct Water<'a> {
    mvp: Mat4,
    eye: V3,
    sun: V3,
    optics: &'a [[f32; 4]],
    gw: usize,
    gh: usize,
    lx: f32,
    ly: f32,
    depth: f32,
    floor: &'a Texture,
}

impl Water<'_> {
    /// The surface's slopes and the floor's sunlight at (x, y), mixed from the four cells
    /// round it.
    fn at(&self, x: f32, y: f32) -> [f32; 4] {
        let fx = (x / self.lx * self.gw as f32 - 0.5).clamp(0.0, (self.gw - 1) as f32 - 0.001);
        let fy = (y / self.ly * self.gh as f32 - 0.5).clamp(0.0, (self.gh - 1) as f32 - 0.001);
        let (i, j) = (fx as usize, fy as usize);
        let (tx, ty) = (fx - i as f32, fy - j as f32);
        let (a, b) = (self.optics[j * self.gw + i], self.optics[j * self.gw + i + 1]);
        let (c, d) = (self.optics[(j + 1) * self.gw + i], self.optics[(j + 1) * self.gw + i + 1]);
        core::array::from_fn(|k| {
            let top = a[k] + (b[k] - a[k]) * tx;
            let low = c[k] + (d[k] - c[k]) * tx;
            top + (low - top) * ty
        })
    }

    /// The floor's colour at (x, y) (each 0 to 1), its picture's four nearest pixels mixed.
    fn floor_at(&self, x: f32, y: f32) -> V3 {
        let t = self.floor;
        let fx = (x / self.lx * t.w as f32 - 0.5).clamp(0.0, (t.w - 1) as f32 - 0.001);
        let fy = (y / self.ly * t.h as f32 - 0.5).clamp(0.0, (t.h - 1) as f32 - 0.001);
        let (i, j) = (fx as usize, fy as usize);
        let (tx, ty) = (fx - i as f32, fy - j as f32);
        let px = |i: usize, j: usize| t.px[j * t.w + i];
        let (a, b, c, d) = (px(i, j), px(i + 1, j), px(i, j + 1), px(i + 1, j + 1));
        core::array::from_fn(|k| {
            let sh = 16 - 8 * k as u32;
            let ch = |p: u32| ((p >> sh) & 255) as f32;
            let top = ch(a) + (ch(b) - ch(a)) * tx;
            let low = ch(c) + (ch(d) - ch(c)) * tx;
            (top + (low - top) * ty) * (1.0 / 255.0)
        })
    }
}

impl Shader for Water<'_> {
    type Vertex = Vertex;
    const VARYINGS: usize = 1;

    fn vertex(&self, v: &Vertex, out: &mut Varyings) -> V4 {
        out[0] = [v.pos[0], v.pos[1], v.pos[2], 1.0];
        self.mvp.transform([v.pos[0], v.pos[1], v.pos[2], 1.0])
    }

    fn fragment(&self, var: &Varyings, _front: bool) -> Option<V4> {
        let p = [var[0][0], var[0][1], 0.0];
        let o = self.at(p[0], p[1]);
        let n = math::normalize([-o[0], -o[1], 1.0]);
        let d = math::normalize(math::sub(p, self.eye));
        let cos_i = (-math::dot(d, n)).clamp(0.0, 1.0);
        // Off the surface: the sky that way, brighter towards the horizon, and the sun.
        let r = math::sub(d, math::scale(n, -2.0 * cos_i));
        let up = r[2].clamp(0.0, 1.0);
        let k = libm::sqrtf(up);
        let sky = [0.80 + (0.40 - 0.80) * k, 0.88 + (0.60 - 0.88) * k, 0.95 + (0.88 - 0.95) * k];
        // (The sun is small: its mirror image is a few degrees across at most, with a soft
        // brightness round it, so only the waves' sides tipped just right catch it.)
        let near = math::dot(r, self.sun).max(0.0);
        let mut tight = near;
        for _ in 0..11 {
            tight *= tight;
        }
        let mut soft = near;
        for _ in 0..7 {
            soft *= soft;
        }
        let sparkle = (tight * 5.0 + soft * 0.1).min(3.0);
        // Through it: bent (Snell's law), down to the floor or a wall.
        let eta = 1.0 / WATER;
        let k2 = 1.0 - eta * eta * (1.0 - cos_i * cos_i);
        let t = math::add(math::scale(d, eta), math::scale(n, eta * cos_i - libm::sqrtf(k2.max(0.0))));
        let down = (-t[2]).max(0.05);
        let s = self.depth / down;
        let f = math::add(p, math::scale(t, s));
        let (seen, path) = if f[0] >= 0.0 && f[1] >= 0.0 && f[0] <= self.lx && f[1] <= self.ly {
            let c = self.floor_at(f[0], f[1]);
            // Lit by the sun through the water, gathered and spread by the waves above (and
            // darker for being wet).
            let light = (0.25 + 0.6 * self.at(f[0], f[1])[2]) * 0.8;
            ([c[0] * light, c[1] * light, c[2] * light], s)
        } else {
            // A wall: dark earth, lit less the deeper the ray met it.
            let mut along = s;
            for (q, l, v) in [(p[0], self.lx, t[0]), (p[1], self.ly, t[1])] {
                if v.abs() > 1e-6 {
                    let w = if v > 0.0 { (l - q) / v } else { -q / v };
                    along = along.min(w.max(0.0));
                }
            }
            let shade = 0.7 - 0.3 * (along / s);
            ([0.46 * shade, 0.39 * shade, 0.29 * shade], along)
        };
        // The water takes some of each colour on the way (more red), and gives back a
        // little of its own green-blue from the light scattered in it.
        let mut under = [0.0f32; 3];
        for c in 0..3 {
            let kept = libm::expf(-TAKES[c] * path);
            under[c] = seen[c] * kept + [0.03, 0.09, 0.08][c] * (1.0 - kept);
        }
        // How much is mirrored at this angle (Schlick).
        let m = 1.0 - cos_i;
        let m2 = m * m;
        let fres = F0 + (1.0 - F0) * m2 * m2 * m;
        Some([under[0] + (sky[0] - under[0]) * fres + sparkle, under[1] + (sky[1] - under[1]) * fres + sparkle, under[2] + (sky[2] - under[2]) * fres + sparkle, 1.0])
    }
}

/// A flat frame on the ground round a hole `inner` (x0, y0, x1, y1) out to `outer`, its
/// picture's coordinates the place over `tile` metres.
fn frame(inner: [f32; 4], outer: [f32; 4], tile: f32) -> Mesh {
    let mut m = Mesh::default();
    let mut quad = |x0: f32, y0: f32, x1: f32, y1: f32| {
        let base = m.vertices.len() as u32;
        for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y1)] {
            m.vertices.push(Vertex { pos: [x, y, 0.0], normal: [0.0, 0.0, 1.0], uv: [(x - outer[0]) / tile, (y - outer[1]) / tile] });
        }
        m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    };
    quad(outer[0], outer[1], outer[2], inner[1]);
    quad(outer[0], inner[3], outer[2], outer[3]);
    quad(outer[0], inner[1], inner[0], inner[3]);
    quad(inner[2], inner[1], outer[2], inner[3]);
    m
}

/// Stones all round the pond's edge, in three greys: a row along the water, and bigger
/// ones behind.
fn rim(lx: f32, ly: f32, seed: u32) -> [Mesh; 3] {
    let ball = Mesh::sphere(7, 12);
    let mut out = [Batch::default(), Batch::default(), Batch::default()];
    let mut k = 0u32;
    for (row, (out_by, size)) in [(0.0f32, 0.06f32), (0.1, 0.075)].into_iter().enumerate() {
        let (x0, y0, x1, y1) = (-out_by, -out_by, lx + out_by, ly + out_by);
        let perimeter = 2.0 * (x1 - x0 + y1 - y0);
        let n = (perimeter / (size * 1.5)) as u32;
        for i in 0..n {
            k += 1;
            let r = |m: u32| unit(hash(seed ^ hash(k.wrapping_mul(0x9e37) ^ m)));
            let t = (i as f32 + 0.3 * r(1)) / n as f32 * perimeter;
            // Along the edge: the front, the right, the back, the left.
            let (px, py, along) = if t < x1 - x0 {
                (x0 + t, y0, 0.0)
            } else if t < x1 - x0 + y1 - y0 {
                (x1, y0 + t - (x1 - x0), 1.57)
            } else if t < 2.0 * (x1 - x0) + y1 - y0 {
                (x1 - (t - (x1 - x0) - (y1 - y0)), y1, 0.0)
            } else {
                (x0, y1 - (t - 2.0 * (x1 - x0) - (y1 - y0)), 1.57)
            };
            let s = size * (0.8 + 0.45 * r(2));
            let (sx, sy, sz) = (s * (1.1 + 0.4 * r(3)), s * (0.8 + 0.3 * r(4)), s * (0.38 + 0.2 * r(5)) + row as f32 * 0.012);
            let model = Mat4::translate([px + (r(6) - 0.5) * 0.04, py + (r(7) - 0.5) * 0.04, sz * 0.35]).mul(&Mat4::rotate_z(along + (r(8) - 0.5) * 0.9)).mul(&Mat4::rotate_x(core::f32::consts::FRAC_PI_2)).mul(&Mat4::scale([sx, sz, sy]));
            out[(hash(seed ^ k) % 3) as usize].add(&ball, &model);
        }
    }
    out.map(|b| b.mesh)
}

impl PondScene {
    /// The picture, `w` by `h` (the size it was made for), each pixel's top byte `mark`.
    pub fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32) {
        if (w, h) != self.view || out.len() < w * h {
            return;
        }
        self.look();
        self.frame += 1;
        let (lx, ly) = (self.pond.lx, self.pond.ly);
        self.stage.begin(w, h, self.frame);
        self.stage.restless();
        self.place_camera_only();
        self.stage.light = self.sun;
        let st = &mut self.stage;
        // What stays still (the grass, the stones and their shadows) is drawn once and kept;
        // each picture starts from it.
        if !st.back() {
            st.backdrop(0x8EBFE8, 0xC9DCC0);
            // The grass round the pond: a picture near it, its colour further off.
            let pond = [0.0, 0.0, lx, ly];
            st.put(&frame([-4.0, -4.0, lx + 4.0, ly + 4.0], [-300.0, -300.0, 300.0, 300.0], 600.0), &Mat4::IDENTITY, &Look::plain(0x5E8A44).shiny(0.0));
            st.put(&frame(pond, [-4.0, -4.0, lx + 4.0, ly + 4.0], 1.5), &Mat4::IDENTITY, &Look::with(&self.ground).tiled().shiny(0.0));
            st.behind();
            for (m, c) in self.stones.iter().zip([0x8E8A84u32, 0xA39C92, 0x76736F]) {
                st.put(m, &Mat4::IDENTITY, &Look::plain(c).shiny(0.18));
            }
            let stones: Vec<&Mesh> = self.stones.iter().collect();
            st.shadows(&stones, 0.0, 0.32);
            st.keep();
        }
        // The water.
        let mut sheet = Mesh::default();
        for (x, y) in [(0.0, 0.0), (lx, 0.0), (lx, ly), (0.0, ly)] {
            sheet.vertices.push(Vertex { pos: [x, y, 0.0], normal: [0.0, 0.0, 1.0], uv: [0.0; 2] });
        }
        sheet.indices = vec![0, 1, 2, 0, 2, 3];
        let water = Water { mvp: st.view_proj(), eye: st.eye, sun: self.sun, optics: &self.optics, gw: self.pond.w, gh: self.pond.h, lx, ly, depth: self.pond.depth, floor: &self.floor };
        st.draw(&water, &Pipeline::SOLID, &sheet.vertices, Some(&sheet.indices));
        // The drops in the air.
        if !self.drops.is_empty() {
            let mut drops = Batch::default();
            for &(p, v, r) in &self.drops {
                // (A falling drop drawn out along its fall, as the eye sees it.)
                let long = (1.0 + math::length(v) * 0.6).min(5.0);
                drops.add(&self.ball, &Mat4::translate(p).mul(&Mat4::scale([r, r, r * long])));
            }
            st.put(&drops.mesh, &Mat4::IDENTITY, &Look::plain(0xE6F2FF).clear(0.6).shiny(0.9));
        }
        view::finish(st, out, w, h, mark);
    }

    fn place_camera_only(&mut self) {
        let (lx, ly) = (self.pond.lx, self.pond.ly);
        self.stage.look_down([lx / 2.0, ly / 2.0, 0.0], lx / 2.0 + 0.25, ly / 2.0 + 0.25, 0.15, 0.85, 0.7, 0.98);
    }
}

/// The pond's floor: pale sand with pebbles lying on it, each round on top and the colour
/// of some stone, lit from the top left, with its shadow on the sand.
fn pebbles(w: usize, h: usize, seed: u32) -> Vec<u32> {
    // Stones' colours: greys, tans, slate, rust, quartz.
    const STONES: [[u8; 3]; 10] = [[150, 142, 130], [122, 116, 108], [182, 166, 138], [104, 112, 124], [160, 128, 96], [138, 96, 72], [214, 208, 198], [112, 122, 106], [172, 152, 128], [92, 86, 84]];
    const SAND: [f32; 3] = [232.0, 216.0, 184.0];
    let size = (w.max(h) as f32 / 30.0).clamp(24.0, 72.0);
    let mut out = vec![0u32; w * h];
    let dst = Shared(out.as_mut_ptr());
    // Each square of a grid has at most one pebble: its middle, how big it is each way, and
    // a number of its own.
    let pebble = |cx: i32, cy: i32| -> Option<(f32, f32, f32, f32, u32)> {
        let k = hash(seed ^ hash(cx as u32 ^ hash(cy as u32 ^ 0x51ed_270b)));
        if k & 15 < 3 {
            return None;
        }
        let id = hash(k ^ 0x9e37_79b9);
        let r = size * (0.27 + 0.2 * unit(hash(id ^ 0x55aa)));
        let long = 0.8 + 0.45 * unit(hash(id ^ 0x7f4a_7c15));
        Some(((cx as f32 + 0.2 + 0.6 * unit(k)) * size, (cy as f32 + 0.2 + 0.6 * unit(hash(k))) * size, r * long, r / long, id))
    };
    let light = { let (x, y, z) = (-0.42f32, -0.5f32, 0.76f32); let k = 1.0 / libm::sqrtf(x * x + y * y + z * z); (x * k, y * k, z * k) };
    const BAND: usize = 16;
    par::run(h.div_ceil(BAND), &|part| {
        let dst = &dst;
        for y in part * BAND..((part + 1) * BAND).min(h) {
            for x in 0..w {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let (cx, cy) = ((fx / size) as i32, (fy / size) as i32);
                // The pebble this place is furthest inside (how far out from its middle, 1
                // at its rim), and how near a pebble's shadow reaches it.
                let (mut best, mut on) = (f32::MAX, None);
                let mut shadow = f32::MAX;
                for ny in cy - 1..=cy + 1 {
                    for nx in cx - 1..=cx + 1 {
                        let Some((mx, my, rx, ry, id)) = pebble(nx, ny) else { continue };
                        let (ex, ey) = ((fx - mx) / rx, (fy - my) / ry);
                        let q = libm::sqrtf(ex * ex + ey * ey);
                        if q < best {
                            best = q;
                            on = Some((ex, ey, id));
                        }
                        // (The shadow lies down and to the right of the pebble.)
                        let (sx, sy) = ((fx - mx - 0.22 * rx) / rx, (fy - my - 0.26 * ry) / ry);
                        shadow = shadow.min(libm::sqrtf(sx * sx + sy * sy));
                    }
                }
                let grain = unit(hash(x as u32 ^ hash(y as u32 ^ seed)));
                let rgb: [f32; 3] = match on {
                    Some((ex, ey, id)) if best < 1.0 => {
                        // A dome: its slope from how far out, lit from the top left.
                        let z = libm::sqrtf(1.0 - best * best);
                        let (nx, ny, nz) = (ex * 0.8, ey * 0.8, z + 0.25);
                        let k = 1.0 / libm::sqrtf(nx * nx + ny * ny + nz * nz);
                        let lit = ((nx * light.0 + ny * light.1 + nz * light.2) * k).max(0.0);
                        let tone = 0.88 + 0.24 * unit(hash(id ^ 0x1234_5678));
                        // (A fine speckle in the stone, and a soft rim.)
                        let rim = (1.0 - best) * 6.0;
                        let shade = (0.38 + 0.78 * lit) * tone * (0.95 + 0.1 * grain) * (0.75 + 0.25 * rim.min(1.0));
                        let stone = STONES[(id % STONES.len() as u32) as usize];
                        [stone[0] as f32 * shade, stone[1] as f32 * shade, stone[2] as f32 * shade]
                    }
                    _ => {
                        // Sand: a fine grain, a slow unevenness, the pebbles' shadows.
                        let coarse = unit(hash((x / 5) as u32 ^ hash((y / 5) as u32 ^ seed ^ 0xabcd)));
                        let t = ((1.28 - shadow) / 0.3).clamp(0.0, 1.0);
                        let dark = 1.0 - 0.42 * t * t * (3.0 - 2.0 * t);
                        let shade = (0.93 + 0.09 * grain + 0.04 * coarse) * dark;
                        [SAND[0] * shade, SAND[1] * shade, SAND[2] * shade]
                    }
                };
                let ch = |c: f32| (c as u32).min(255);
                // SAFETY: each band writes only its own rows.
                unsafe { *dst.0.add(y * w + x) = ch(rgb[0]) << 16 | ch(rgb[1]) << 8 | ch(rgb[2]) };
            }
        }
    });
    out
}
