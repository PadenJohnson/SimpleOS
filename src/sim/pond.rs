//! A pond seen from straight above. Its surface is `math::wave`'s (waves that travel as
//! water's do); this is how it's looked at, by following the light:
//!
//! - **Through the surface** (Snell's law): the ray from the eye bends where it meets the
//!   tilted surface and lands a little aside on the pond's floor: the pebbles seem to
//!   wobble.
//! - **Sunlight on the floor**: the sun's rays bend the same way, so a wave's crest gathers
//!   them like a lens and its trough spreads them: the bright net that dances on a pool's
//!   floor (caustics). How much brighter is one over how much a small patch of light has
//!   shrunk by the time it lands: the surface's curvature (its second derivatives) says.
//! - **Off the surface** (Fresnel): seen from above, water mirrors only a fiftieth of the
//!   light, so the sky shows little; but a wave's side tilted just right mirrors the sun
//!   itself, and sparkles.

use alloc::vec;
use alloc::vec::Vec;

use crate::math::f4;
use crate::math::par::{self, Shared};
use crate::math::seq::{hash, unit, Pcg};
use crate::math::wave::Pond;

/// How much a ray straight down turns for a unit of slope: 1 less air's refractive index
/// over water's (1/1.333).
const BEND: f32 = 0.25;

pub struct PondScene {
    pub pond: Pond,
    view: (usize, usize),
    /// The pond's floor, a picture the view's size.
    floor: Vec<u32>,
    /// What's seen through each cell: how far aside the floor is (pixels, x and y), how
    /// bright the sun is there, and the sun's sparkle.
    optics: Vec<[f32; 4]>,
    rng: Pcg,
    /// Seconds until the next raindrop.
    next_drop: f32,
}

impl PondScene {
    /// For a picture `w` by `h`: a pond 2.4 m across and 30 cm deep.
    pub fn new(w: usize, h: usize, seed: u32) -> PondScene {
        let (w, h) = (w.max(64), h.max(64));
        let lx = 2.4f32;
        let ly = lx * h as f32 / w as f32;
        let gw = if w >= 900 { 512 } else { 256 };
        // (As near square cells as a power of two allows.)
        let gh = ((gw as f32 * ly / lx) as usize).next_power_of_two().clamp(64, 512);
        let gh = if (gh as f32) > gw as f32 * ly / lx * 1.42 { gh / 2 } else { gh };
        let pond = Pond::new(gw, gh, lx, ly, 0.3, 1.0 / 30.0, 7.0, 1.2e-5);
        let mut s = PondScene { pond, view: (w, h), floor: Vec::new(), optics: vec![[0.0, 0.0, 1.0, 0.0]; gw * gh], rng: Pcg(seed | 1), next_drop: 0.2 };
        s.floor = pebbles(w, h, seed);
        s
    }

    pub fn size(&self) -> (usize, usize) {
        self.view
    }

    fn metres(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.pond.lx / self.view.0 as f32, y * self.pond.ly / self.view.1 as f32)
    }

    /// A pebble dropped in at (x, y) (the picture's pixels).
    pub fn pebble(&mut self, x: f32, y: f32) {
        let (mx, my) = self.metres(x, y);
        self.pond.dip(mx, my, 0.028, 0.018);
    }

    /// A finger drawn through the water from (x0, y0) to (x1, y1).
    pub fn finger(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        let ((ax, ay), (bx, by)) = (self.metres(x0, y0), self.metres(x1, y1));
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
                let (x, y) = (self.rng.next() * self.pond.lx, self.rng.next() * self.pond.ly);
                let size = 0.5 + self.rng.next();
                self.pond.dip(x, y, 0.011 + 0.006 * size, 0.003 + 0.003 * size);
                // (Drops come at random: the wait for the next is as likely short as that.)
                self.next_drop += -libm::logf(1.0 - 0.999 * self.rng.next()) / rain;
            }
        }
        self.pond.advance();
    }

    pub fn calm(&mut self) {
        self.pond.calm();
    }

    /// What's seen through each cell of the surface, from its slopes and curvature.
    fn look(&mut self) {
        let (gw, gh) = (self.pond.w, self.pond.h);
        let (dx, dy) = (self.pond.lx / gw as f32, self.pond.ly / gh as f32);
        let depth = self.pond.depth;
        let (px, py) = (self.view.0 as f32 / self.pond.lx, self.view.1 as f32 / self.pond.ly);
        let hgt = &self.pond.height;
        // The sun: high, towards the top left.
        let sun = { let (x, y, z) = (-0.30f32, -0.36f32, 0.88f32); let k = 1.0 / libm::sqrtf(x * x + y * y + z * z); [x * k, y * k, z * k] };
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
                    // The floor seen aside, by Snell's law for a ray straight down.
                    let nz = 1.0 / libm::sqrtf(1.0 + sx * sx + sy * sy);
                    let k = {
                        // (The surface's normal is (-sx, -sy, 1) nz; the bent ray is
                        // eta d + (eta cos i - cos t) n.)
                        let eta = 1.0 - BEND;
                        let cos_t = libm::sqrtf(1.0 - eta * eta * (1.0 - nz * nz));
                        let m = eta * nz - cos_t;
                        // (Its sideways part over its downward part, a unit of slope.)
                        -m * nz / (eta - m * nz)
                    };
                    let (ox, oy) = (depth * k * sx * px, depth * k * sy * py);
                    // The sun's light there: one over how much a patch of it has shrunk.
                    let c = BEND * depth;
                    let shrink = ((1.0 + c * hxx) * (1.0 + c * hyy) - c * c * hxy * hxy).abs();
                    let light = (1.0 / shrink.max(0.22)).min(4.5);
                    // The sun mirrored: the eye's ray straight down, turned about the
                    // surface's normal; how near that is to the sun.
                    let (nx, ny) = (-sx * nz, -sy * nz);
                    let (rx, ry, rz) = (2.0 * nz * nx, 2.0 * nz * ny, 2.0 * nz * nz - 1.0);
                    let near = (rx * sun[0] + ry * sun[1] + rz * sun[2]).max(0.0);
                    let n2 = near * near;
                    let n8 = n2 * n2 * n2 * n2;
                    let n64 = n8 * n8 * n8 * n8 * n8 * n8 * n8 * n8;
                    let sparkle = (n64 * n64 * n64 * 3.0 + n8 * n8 * 0.05).min(1.0);
                    // SAFETY: each band writes only its own rows.
                    unsafe { *out.0.add(j * gw + i) = [ox, oy, light, sparkle] };
                }
            }
        });
    }

    /// The picture, `w` by `h` (the size it was made for), each pixel's top byte `mark`.
    pub fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32) {
        if (w, h) != self.view || out.len() < w * h {
            return;
        }
        self.look();
        let (gw, gh) = (self.pond.w, self.pond.h);
        let optics = &self.optics;
        let flat: &[f32] = unsafe { core::slice::from_raw_parts(optics.as_ptr() as *const f32, optics.len() * 4) };
        let floor = &self.floor;
        // Where each column falls among the cells.
        let cols: Vec<(u32, i32)> = (0..w)
            .map(|x| {
                let fx = ((x as f32 + 0.5) * gw as f32 / w as f32 - 0.5).clamp(0.0, (gw - 1) as f32);
                let i = (fx as usize).min(gw - 2);
                (i as u32, ((fx - i as f32) * 256.0) as i32)
            })
            .collect();
        let dst = Shared(out.as_mut_ptr());
        const BAND: usize = 16;
        par::run(h.div_ceil(BAND), &|part| {
            let dst = &dst;
            // (A row of cells mixed from the two the pixels' row lies between, as whole
            // numbers: the floor aside in 64ths of a pixel, the light and sparkle in 256ths.)
            let mut mixed = vec![[0i32; 4]; gw];
            for y in part * BAND..((part + 1) * BAND).min(h) {
                let fy = ((y as f32 + 0.5) * gh as f32 / h as f32 - 0.5).clamp(0.0, (gh - 1) as f32);
                let j = (fy as usize).min(gh - 2);
                let ty = f4::splat(fy - j as f32);
                let scale = f4::load(&[64.0, 64.0, 256.0, 256.0], 0);
                for (i, m) in mixed.iter_mut().enumerate() {
                    let (a, b) = (f4::load(flat, (j * gw + i) * 4), f4::load(flat, ((j + 1) * gw + i) * 4));
                    let v = f4::store(f4::mul(f4::madd(a, f4::sub(b, a), ty), scale));
                    *m = [v[0] as i32, v[1] as i32, v[2] as i32, v[3] as i32];
                }
                // SAFETY: each band writes only its own rows.
                let row = unsafe { core::slice::from_raw_parts_mut(dst.0.add(y * w), w) };
                let (xmax, ymax) = ((w as i32 - 1) << 6, (h as i32 - 1) << 6);
                let y64 = ((y as i32) << 6) + 32;
                for (x, (o, &(i, tx))) in row.iter_mut().zip(&cols).enumerate() {
                    let (a, b) = (mixed[i as usize], mixed[i as usize + 1]);
                    let mix = |k: usize| a[k] + (((b[k] - a[k]) * tx) >> 8);
                    // The floor where the bent ray lands.
                    let fx = ((((x as i32) << 6) + 32 + mix(0)).clamp(0, xmax) >> 6) as usize;
                    let fyy = ((y64 + mix(1)).clamp(0, ymax) >> 6) as usize;
                    let p = floor[fyy * w + fx];
                    // Lit by the sun through the water (which takes a little red), plus
                    // the sparkle.
                    let (l, add) = (mix(2) as u32, mix(3) as u32);
                    let r = ((((p >> 16) & 255) * l * 204) >> 16) + add;
                    let g = ((((p >> 8) & 255) * l * 244) >> 16) + add;
                    let b = (((p & 255) * l * 254) >> 16) + add;
                    *o = mark | r.min(255) << 16 | g.min(255) << 8 | b.min(255);
                }
            }
        });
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
