//! Materials and light the physically based way, for both of `g3d`'s ways of drawing (the
//! rasterizer's `Pbr` shader and the path tracer).
//!
//! **Materials** are glTF 2.0's "metallic-roughness" ones, which is what Blender's
//! Principled BSDF, every game engine and the files exchanged between them agree on: a base
//! colour, how metallic (a metal has no colour of its own under its shine: its reflection is
//! coloured instead), how rough (0 a mirror, 1 chalk), light given off, and, added here as
//! in glTF's transmission extension, clear glass with an index of refraction.
//!
//! **The surface** is the microfacet model those all use: tiny mirrors whose tilts follow
//! the GGX distribution (Trowbridge and Reitz), each reflecting by Fresnel's law (Schlick's
//! approximation), shadowing one another by Smith's function; under them, for what isn't
//! metal, an evenly scattering (Lambert) layer that gets the light the mirrors let through.
//!
//! **Light** is kept in linear values with no upper limit (a sunlit wall is thousands of
//! times brighter than a shadowed one): colours picked on screen are turned from sRGB to
//! linear on the way in, and the finished picture is squeezed into the screen's range by a
//! film-like curve (ACES, as fitted by Narkowicz) and turned back to sRGB on the way out.
//!
//! **The sky** is a dome that shades from the horizon's colour to the zenith's, the ground's
//! colour below, and a sun: a disc of some angular size (which is what gives shadows soft
//! edges), given by the light it lays on a surface facing it.
//!
//! All colours here are linear red, green, blue.

use super::math::{self, V3};
use crate::math::{seq, trig};

pub const PI: f32 = core::f32::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    pub base: V3,
    /// 0: not a metal (plastic, wood, stone), 1: metal.
    pub metallic: f32,
    /// 0: a mirror's smoothness, 1: fully matt.
    pub roughness: f32,
    /// Light it gives off by itself.
    pub emission: V3,
    /// The share of it that's clear (glass, water) rather than scattering.
    pub transmission: f32,
    /// Index of refraction: 1.5 glass, 1.33 water, 2.4 diamond.
    pub ior: f32,
}

impl Material {
    pub const fn matt(base: V3) -> Material {
        Material { base, metallic: 0.0, roughness: 0.6, emission: [0.0; 3], transmission: 0.0, ior: 1.5 }
    }

    /// How much is reflected looking straight at it: a little for anything that isn't a
    /// metal (from its index of refraction: 4% for 1.5), the base colour for a metal.
    pub fn f0(&self) -> V3 {
        let d = (self.ior - 1.0) / (self.ior + 1.0);
        let d = d * d;
        core::array::from_fn(|k| d + (self.base[k] - d) * self.metallic)
    }

    /// The width of the tiny mirrors' spread (glTF: roughness squared), never quite 0.
    pub fn alpha(&self) -> f32 {
        (self.roughness * self.roughness).max(0.002)
    }

    fn diffuse(&self) -> V3 {
        math::scale(self.base, (1.0 - self.metallic) * (1.0 - self.transmission))
    }
}

/// A screen colour (0xRRGGBB, sRGB) as linear light.
pub fn from_srgb(c: u32) -> V3 {
    [srgb_to_linear(((c >> 16) & 255) as f32 / 255.0), srgb_to_linear(((c >> 8) & 255) as f32 / 255.0), srgb_to_linear((c & 255) as f32 / 255.0)]
}

pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { libm::powf((c + 0.055) / 1.055, 2.4) }
}

pub fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * libm::powf(c, 1.0 / 2.4) - 0.055 }
}

pub fn luminance(c: V3) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

pub fn mul(a: V3, b: V3) -> V3 {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}

/// The film curve: any brightness into 0 to 1, highlights rolling off instead of clipping.
pub fn aces(x: f32) -> f32 {
    let x = x.max(0.0);
    ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0.0, 1.0)
}

/// Fresnel's reflection for light meeting a tiny mirror at this cosine (Schlick).
pub fn fresnel(f0: V3, cos: f32) -> V3 {
    let m = (1.0 - cos).clamp(0.0, 1.0);
    let m5 = m * m * m * m * m;
    core::array::from_fn(|k| f0[k] + (1.0 - f0[k]) * m5)
}

/// GGX: how many of the tiny mirrors face the direction `h` (by the cosine between it and
/// the surface's normal).
pub fn ggx_d(nh: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let d = nh * nh * (a2 - 1.0) + 1.0;
    a2 / (PI * d * d)
}

/// Smith's shadowing for GGX, both directions at once, with the 1 / (4 n.l n.v) of the
/// microfacet formula folded in (the "visibility" form).
pub fn ggx_v(nl: f32, nv: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let gv = nl * libm::sqrtf(nv * nv * (1.0 - a2) + a2);
    let gl = nv * libm::sqrtf(nl * nl * (1.0 - a2) + a2);
    if gv + gl > 0.0 { 0.5 / (gv + gl) } else { 0.0 }
}

/// How much of one direction's shadowing is left (Smith's G1 for GGX).
fn ggx_g1(nx: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    2.0 * nx / (nx + libm::sqrtf(a2 + (1.0 - a2) * nx * nx))
}

/// The surface's answer: of light arriving from `l`, how much leaves towards `v` (both
/// pointing away from the surface, `n` its normal; all one long). Without the cosine.
/// `specular` false leaves the shine out (for surfaces so smooth it's followed by a ray
/// instead).
pub fn brdf(m: &Material, n: V3, v: V3, l: V3, specular: bool) -> V3 {
    let (nl, nv) = (math::dot(n, l), math::dot(n, v).max(1e-4));
    if nl <= 0.0 {
        return [0.0; 3];
    }
    let h = math::normalize(math::add(v, l));
    let (nh, vh) = (math::dot(n, h).max(0.0), math::dot(v, h).max(0.0));
    let f = fresnel(m.f0(), vh);
    let alpha = m.alpha();
    let s = if specular { ggx_d(nh, alpha) * ggx_v(nl, nv, alpha) } else { 0.0 };
    let d = m.diffuse();
    core::array::from_fn(|k| (1.0 - f[k]) * d[k] / PI + f[k] * s)
}

/// Two directions at right angles to `n` and each other (Duff and others' way, which has
/// no corner cases).
pub fn basis(n: V3) -> (V3, V3) {
    let s = if n[2] >= 0.0 { 1.0 } else { -1.0 };
    let a = -1.0 / (s + n[2]);
    let b = n[0] * n[1] * a;
    ([1.0 + s * n[0] * n[0] * a, s * b, -s * n[0]], [b, s + n[1] * n[1] * a, -n[1]])
}

/// The numbers a path's choices are made with, the same every time for the same pixel and
/// sample (so a picture doesn't depend on which core drew what).
///
/// Not just random: an Owen-scrambled Sobol sequence (Burley, "Practical Hash-based Owen
/// Scrambling", 2020). A pixel's samples, taken in order, fill each pair of dimensions
/// evenly (the first 4 one in each quarter, the first 16 one in each sixteenth...), so the
/// average settles much sooner than with numbers that are merely random. Each pair of
/// dimensions has its own scramble and its own shuffle of the samples, so pairs don't move
/// in step; `group` starts a path's next bounce at the same dimensions whatever the
/// bounces before it did, so each bounce's choices stay spread across the samples.
pub struct Rng {
    seed: u32,
    sample: u32,
    dim: u32,
    /// The second number of the last pair, for a choice made with one number.
    spare: Option<f32>,
    /// Plain random numbers instead (PCG's hash), to compare against.
    white: bool,
    state: u32,
}

impl Rng {
    /// Pixel (`x`, `y`)'s numbers for sample `sample`: its own scrambled sequence.
    pub fn new(x: u32, y: u32, sample: u32) -> Rng {
        Rng { seed: seq::hash(x ^ seq::hash(y ^ 0x5017_0017)), sample, dim: 0, spare: None, white: false, state: 0 }
    }

    /// A place in its tile's sequence instead (blue noise across pixels, `seq::tile_sample`):
    /// tried and measured (`g3dtest bluenoise`): after the grain filter no better, each
    /// pixel's own grain worse; kept to compare against.
    pub fn blue(x: u32, y: u32, sample: u32) -> Rng {
        let (index, tile) = seq::tile_sample(x, y, sample);
        Rng { seed: tile, sample: index, dim: 0, spare: None, white: false, state: 0 }
    }

    /// Plain random numbers (PCG's hash), as the path tracer had before: to measure the
    /// difference.
    pub fn white(x: u32, y: u32, sample: u32) -> Rng {
        let mut r = Rng { seed: 0, sample, dim: 0, spare: None, white: true, state: x.wrapping_mul(0x9E37_79B9) ^ y.wrapping_mul(0x85EB_CA6B) ^ sample.wrapping_mul(0xC2B2_AE35) ^ 0x27D4_EB2F };
        r.pcg();
        r.pcg();
        r
    }

    fn pcg(&mut self) -> u32 {
        let mut p = seq::Pcg(self.state);
        let v = p.next_u32();
        self.state = p.0;
        v
    }

    /// The choices from here on are group `k`'s (a path's bounce `k`).
    pub fn group(&mut self, k: u32) {
        self.dim = k * 8;
        self.spare = None;
    }

    /// The next pair of numbers, each from 0 up to (not reaching) 1: for a choice made with
    /// two (a direction, a place on a disc).
    pub fn next2(&mut self) -> (f32, f32) {
        if self.white {
            return (seq::unit(self.pcg()), seq::unit(self.pcg()));
        }
        // (Each pair of dimensions its own seed: the pixel's, moved on by the pair's number.)
        let pair = seq::sobol2(self.sample, self.seed.wrapping_add(self.dim.wrapping_mul(0x9e37_79b9)));
        self.dim += 1;
        pair
    }

    /// The next number, from 0 up to (not reaching) 1.
    pub fn next(&mut self) -> f32 {
        if let Some(v) = self.spare.take() {
            return v;
        }
        let (a, b) = self.next2();
        self.spare = Some(b);
        a
    }
}

/// A direction leaving a matt surface, more often near the normal (in proportion to the
/// cosine, as such a surface scatters).
pub fn cosine_direction(n: V3, u1: f32, u2: f32) -> V3 {
    let (t, b) = basis(n);
    let r = libm::sqrtf(u1);
    let (sn, cs) = trig::sincos_turns(u2);
    let (x, y) = (r * cs, r * sn);
    let z = libm::sqrtf((1.0 - u1).max(0.0));
    math::normalize([t[0] * x + b[0] * y + n[0] * z, t[1] * x + b[1] * y + n[1] * z, t[2] * x + b[2] * y + n[2] * z])
}

/// One of the tiny mirrors' normals, chosen among those the viewer can see (Heitz's
/// sampling of GGX's visible normals).
pub fn ggx_normal(n: V3, v: V3, alpha: f32, u1: f32, u2: f32) -> V3 {
    let (t, b) = basis(n);
    // The view direction in the surface's own frame, stretched.
    let ve = math::normalize([alpha * math::dot(v, t), alpha * math::dot(v, b), math::dot(v, n)]);
    let lensq = ve[0] * ve[0] + ve[1] * ve[1];
    let t1 = if lensq > 1e-12 { math::scale([-ve[1], ve[0], 0.0], 1.0 / libm::sqrtf(lensq)) } else { [1.0, 0.0, 0.0] };
    let t2 = math::cross(ve, t1);
    let r = libm::sqrtf(u1);
    let (sin_phi, cos_phi) = trig::sincos_turns(u2);
    let p1 = r * cos_phi;
    let s = 0.5 * (1.0 + ve[2]);
    let p2 = (1.0 - s) * libm::sqrtf((1.0 - p1 * p1).max(0.0)) + s * r * sin_phi;
    let nh = math::add(math::add(math::scale(t1, p1), math::scale(t2, p2)), math::scale(ve, libm::sqrtf((1.0 - p1 * p1 - p2 * p2).max(0.0))));
    let h = math::normalize([alpha * nh[0], alpha * nh[1], nh[2].max(0.0)]);
    math::normalize([t[0] * h[0] + b[0] * h[1] + n[0] * h[2], t[1] * h[0] + b[1] * h[1] + n[1] * h[2], t[2] * h[0] + b[2] * h[1] + n[2] * h[2]])
}

pub fn reflect(v: V3, h: V3) -> V3 {
    math::sub(math::scale(h, 2.0 * math::dot(v, h)), v)
}

/// Where a bounced ray goes.
pub struct Bounce {
    pub dir: V3,
    /// What the light along it is multiplied by.
    pub weight: V3,
    /// It left by the shine (true) or the matt layer.
    pub shine: bool,
    /// How likely this direction was to be chosen (per steradian, the layer's choice
    /// included): for weighing it against aiming at the lights.
    pub pdf: f32,
}

/// The surface's answer split into its two layers, and how likely `bounce` is to choose
/// `l` by each (per steradian, the choice of layer included): (shine, matt, shine's
/// likelihood, matt's). For aiming at lights and weighing that against bouncing, layer by
/// layer (multiple importance sampling).
pub fn lobes(m: &Material, n: V3, v: V3, l: V3) -> (V3, V3, f32, f32) {
    let (nl, nv) = (math::dot(n, l), math::dot(n, v).max(1e-4));
    if nl <= 0.0 {
        return ([0.0; 3], [0.0; 3], 0.0, 0.0);
    }
    let h = math::normalize(math::add(v, l));
    let (nh, vh) = (math::dot(n, h).max(0.0), math::dot(v, h).max(0.0));
    let f = fresnel(m.f0(), vh);
    let alpha = m.alpha();
    let dh = ggx_d(nh, alpha);
    let s = dh * ggx_v(nl, nv, alpha);
    let d = m.diffuse();
    let spec = math::scale(f, s);
    let matt = core::array::from_fn(|k| (1.0 - f[k]) * d[k] / PI);
    let ps = shine_share(m, nv);
    // (Visible normals: G1(v) D(h) / 4 n.v; the matt layer: cosine.)
    (spec, matt, ps * ggx_g1(nv, alpha) * dh / (4.0 * nv), (1.0 - ps) * nl / PI)
}

/// How often `bounce` takes the shine rather than the matt layer, seen at `nv`.
fn shine_share(m: &Material, nv: f32) -> f32 {
    let f = fresnel(m.f0(), nv);
    let d = m.diffuse();
    let (ws, wd) = (luminance(f), luminance(d) * (1.0 - luminance(f)));
    if wd <= 0.0 { 1.0 } else { (ws / (ws + wd)).clamp(0.1, 0.9) }
}

/// The weight of one way of finding light against another (Veach's power heuristic): `a`
/// and `b` how likely each was to make the same path; infinite `a` (a mirror, the eye):
/// nothing else could have.
pub fn mis(a: f32, b: f32) -> f32 {
    if a.is_infinite() {
        return 1.0;
    }
    let (a2, b2) = (a * a, b * b);
    if a2 + b2 > 0.0 { a2 / (a2 + b2) } else { 0.0 }
}

/// Choose where light arriving at a surface seen from `v` came from, the likelier
/// directions more often: the shine or the matt layer by how much each returns. None: the
/// direction chosen is under the surface (the light is lost).
pub fn bounce(m: &Material, n: V3, v: V3, rng: &mut Rng) -> Option<Bounce> {
    let nv = math::dot(n, v).max(1e-4);
    let d = m.diffuse();
    let ps = shine_share(m, nv);
    let alpha = m.alpha();
    // (The direction from a pair, then the layer from one number.)
    let (u1, u2) = rng.next2();
    if rng.next() < ps {
        let h = ggx_normal(n, v, alpha, u1, u2);
        let l = reflect(v, h);
        let nl = math::dot(n, l);
        if nl <= 0.0 {
            return None;
        }
        // Choosing among the visible mirrors leaves Fresnel, and the shadowing of both
        // directions over that of the view's alone.
        let fh = fresnel(m.f0(), math::dot(v, h).max(0.0));
        let g = ggx_v(nl, nv, alpha) * 4.0 * nl * nv / (ggx_g1(nv, alpha) * ps);
        let pdf = ps * ggx_g1(nv, alpha) * ggx_d(math::dot(n, h).max(0.0), alpha) / (4.0 * nv);
        Some(Bounce { dir: l, weight: math::scale(fh, g), shine: true, pdf })
    } else {
        let l = cosine_direction(n, u1, u2);
        if math::dot(n, l) <= 0.0 {
            return None;
        }
        // What the mirrors facing halfway let through to the matt layer.
        let f = fresnel(m.f0(), math::dot(v, math::normalize(math::add(v, l))).max(0.0));
        let k = 1.0 / (1.0 - ps);
        Some(Bounce { dir: l, weight: [(1.0 - f[0]) * d[0] * k, (1.0 - f[1]) * d[1] * k, (1.0 - f[2]) * d[2] * k], shine: false, pdf: (1.0 - ps) * math::dot(n, l) / PI })
    }
}

/// Light meeting clear glass (or leaving it): reflected or bent through, by Fresnel's law
/// for the tiny mirror it meets. `n` faces the side the ray came from; `entering`: from
/// outside. Gives the new direction and whether it went through.
pub fn glass(m: &Material, n: V3, v: V3, entering: bool, rng: &mut Rng) -> (V3, bool) {
    let h = if m.roughness > 0.02 {
        let (u1, u2) = rng.next2();
        ggx_normal(n, v, m.alpha(), u1, u2)
    } else {
        n
    };
    let cos_i = math::dot(v, h).clamp(0.0, 1.0);
    let eta = if entering { 1.0 / m.ior } else { m.ior };
    let sin2_t = eta * eta * (1.0 - cos_i * cos_i);
    if sin2_t >= 1.0 {
        // Too shallow to get out: all of it is reflected.
        return (reflect(v, h), false);
    }
    let cos_t = libm::sqrtf(1.0 - sin2_t);
    // Fresnel's own formulas, for light of both polarisations.
    let (n1, n2) = if entering { (1.0, m.ior) } else { (m.ior, 1.0) };
    let rs = (n1 * cos_i - n2 * cos_t) / (n1 * cos_i + n2 * cos_t);
    let rp = (n1 * cos_t - n2 * cos_i) / (n1 * cos_t + n2 * cos_i);
    if rng.next() < 0.5 * (rs * rs + rp * rp) {
        (reflect(v, h), false)
    } else {
        (math::normalize(math::add(math::scale(v, -eta), math::scale(h, eta * cos_i - cos_t))), true)
    }
}

/// The sky: a dome of light and a sun.
#[derive(Clone, Copy, Debug)]
pub struct Sky {
    /// Which way is up in the world, and the direction to the sun (both one long).
    pub up: V3,
    pub sun: V3,
    /// The light the sun lays on a surface facing it, and the disc's angular radius
    /// (radians; the real sun's is 0.0047, a bigger one gives softer shadows).
    pub sun_light: V3,
    pub sun_size: f32,
    pub zenith: V3,
    pub horizon: V3,
    pub ground: V3,
}

impl Sky {
    /// A clear day, the sun at this direction.
    pub fn day(up: V3, sun: V3) -> Sky {
        // (A white wall in this sun comes out just under white on the screen; the sky is a
        // fifth as bright, as a blue sky is.)
        Sky { up, sun: math::normalize(sun), sun_light: [3.2, 3.0, 2.7], sun_size: 0.035, zenith: [0.09, 0.17, 0.40], horizon: [0.38, 0.43, 0.52], ground: [0.13, 0.12, 0.11] }
    }

    /// The sun's disc as a solid angle.
    fn sun_angle(&self) -> f32 {
        2.0 * PI * (1.0 - self.sun_cos())
    }

    /// The cosine of the disc's angular radius.
    fn sun_cos(&self) -> f32 {
        trig::sincos(self.sun_size).1
    }

    /// How likely `to_sun` is to give any one direction on the disc (per steradian).
    pub fn sun_pdf(&self) -> f32 {
        1.0 / self.sun_angle()
    }

    /// Whether direction `d` (one long) looks at the sun's disc.
    pub fn in_sun(&self, d: V3) -> bool {
        math::dot(d, self.sun) >= self.sun_cos()
    }

    /// The light from each point of the sun's disc.
    pub fn sun_radiance(&self) -> V3 {
        math::scale(self.sun_light, 1.0 / self.sun_angle())
    }

    /// The light coming from direction `d`, without the sun's own disc.
    pub fn dome(&self, d: V3) -> V3 {
        let t = math::dot(d, self.up);
        if t >= 0.0 {
            let k = libm::sqrtf(t);
            core::array::from_fn(|i| self.horizon[i] + (self.zenith[i] - self.horizon[i]) * k)
        } else {
            let k = (-t * 6.0).min(1.0);
            core::array::from_fn(|i| self.horizon[i] + (self.ground[i] - self.horizon[i]) * k)
        }
    }

    /// The same with the sun's disc (what a ray that looks straight at the sky sees).
    pub fn radiance(&self, d: V3) -> V3 {
        let mut c = self.dome(d);
        if self.in_sun(d) {
            let k = 1.0 / self.sun_angle();
            c = math::add(c, math::scale(self.sun_light, k));
        }
        c
    }

    /// A direction to somewhere on the sun's disc.
    pub fn to_sun(&self, u1: f32, u2: f32) -> V3 {
        let (t, b) = basis(self.sun);
        let cos = 1.0 - u1 * (1.0 - self.sun_cos());
        let sin = libm::sqrtf((1.0 - cos * cos).max(0.0));
        let (sn, cs) = trig::sincos_turns(u2);
        let (x, y) = (sin * cs, sin * sn);
        math::normalize([t[0] * x + b[0] * y + self.sun[0] * cos, t[1] * x + b[1] * y + self.sun[1] * cos, t[2] * x + b[2] * y + self.sun[2] * cos])
    }

    /// The dome's light gathered by a matt surface facing `n` (per unit of what it then
    /// scatters), for the rasterizer. The dome depends only on the height above the horizon,
    /// so its spherical harmonics are three numbers a colour, worked out exactly from its
    /// formula (`dome`), and what a matt surface gathers is within a few percent of what
    /// those give (`crate::math::sh`).
    pub fn ambient(&self, n: V3) -> V3 {
        crate::math::sh::zonal_ambient(self.dome_legendre(), math::dot(n, self.up))
    }

    /// The dome's integrals against Legendre's first three polynomials over the height
    /// from -1 to 1: above the horizon H + (Z - H) √t, below H + (G - H) min(6|t|, 1).
    fn dome_legendre(&self) -> [V3; 3] {
        let (h, z, g) = (self.horizon, self.zenith, self.ground);
        let i0 = core::array::from_fn(|k| h[k] + (z[k] - h[k]) * (2.0 / 3.0) + h[k] + (g[k] - h[k]) * (11.0 / 12.0));
        let i1 = core::array::from_fn(|k| h[k] * 0.5 + (z[k] - h[k]) * 0.4 - (h[k] * 0.5 + (g[k] - h[k]) * (107.0 / 216.0)));
        let i2 = core::array::from_fn(|k| (z[k] - h[k]) * (2.0 / 21.0) + (g[k] - h[k]) * (71.0 / 1728.0));
        [i0, i1, i2]
    }
}
