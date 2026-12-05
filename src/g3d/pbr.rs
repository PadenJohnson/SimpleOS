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

/// Numbers that look random, the same every time for the same pixel and sample (so a
/// picture doesn't depend on which core drew what): PCG's hash.
pub struct Rng(u32);

impl Rng {
    pub fn new(x: u32, y: u32, sample: u32) -> Rng {
        let mut r = Rng(x.wrapping_mul(0x9E37_79B9) ^ y.wrapping_mul(0x85EB_CA6B) ^ sample.wrapping_mul(0xC2B2_AE35) ^ 0x27D4_EB2F);
        r.bits();
        r.bits();
        r
    }
    fn bits(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
        let w = ((self.0 >> ((self.0 >> 28) + 4)) ^ self.0).wrapping_mul(277_803_737);
        (w >> 22) ^ w
    }
    /// From 0 up to (not reaching) 1.
    pub fn next(&mut self) -> f32 {
        (self.bits() >> 8) as f32 / 16_777_216.0
    }
}

/// A direction leaving a matt surface, more often near the normal (in proportion to the
/// cosine, as such a surface scatters).
pub fn cosine_direction(n: V3, u1: f32, u2: f32) -> V3 {
    let (t, b) = basis(n);
    let r = libm::sqrtf(u1);
    let (x, y) = (r * libm::cosf(2.0 * PI * u2), r * libm::sinf(2.0 * PI * u2));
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
    let phi = 2.0 * PI * u2;
    let p1 = r * libm::cosf(phi);
    let s = 0.5 * (1.0 + ve[2]);
    let p2 = (1.0 - s) * libm::sqrtf((1.0 - p1 * p1).max(0.0)) + s * r * libm::sinf(phi);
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
}

/// Choose where light arriving at a surface seen from `v` came from, the likelier
/// directions more often: the shine or the matt layer by how much each returns. None: the
/// direction chosen is under the surface (the light is lost).
pub fn bounce(m: &Material, n: V3, v: V3, rng: &mut Rng) -> Option<Bounce> {
    let nv = math::dot(n, v).max(1e-4);
    let f = fresnel(m.f0(), nv);
    let d = m.diffuse();
    let (ws, wd) = (luminance(f), luminance(d) * (1.0 - luminance(f)));
    let ps = if wd <= 0.0 { 1.0 } else { (ws / (ws + wd)).clamp(0.1, 0.9) };
    let alpha = m.alpha();
    if rng.next() < ps {
        let h = ggx_normal(n, v, alpha, rng.next(), rng.next());
        let l = reflect(v, h);
        let nl = math::dot(n, l);
        if nl <= 0.0 {
            return None;
        }
        // Choosing among the visible mirrors leaves Fresnel, and the shadowing of both
        // directions over that of the view's alone.
        let fh = fresnel(m.f0(), math::dot(v, h).max(0.0));
        let g = ggx_v(nl, nv, alpha) * 4.0 * nl * nv / (ggx_g1(nv, alpha) * ps);
        Some(Bounce { dir: l, weight: math::scale(fh, g), shine: true })
    } else {
        let l = cosine_direction(n, rng.next(), rng.next());
        if math::dot(n, l) <= 0.0 {
            return None;
        }
        // What the mirrors facing halfway let through to the matt layer.
        let f = fresnel(m.f0(), math::dot(v, math::normalize(math::add(v, l))).max(0.0));
        let k = 1.0 / (1.0 - ps);
        Some(Bounce { dir: l, weight: [(1.0 - f[0]) * d[0] * k, (1.0 - f[1]) * d[1] * k, (1.0 - f[2]) * d[2] * k], shine: false })
    }
}

/// Light meeting clear glass (or leaving it): reflected or bent through, by Fresnel's law
/// for the tiny mirror it meets. `n` faces the side the ray came from; `entering`: from
/// outside. Gives the new direction and whether it went through.
pub fn glass(m: &Material, n: V3, v: V3, entering: bool, rng: &mut Rng) -> (V3, bool) {
    let h = if m.roughness > 0.02 { ggx_normal(n, v, m.alpha(), rng.next(), rng.next()) } else { n };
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
        2.0 * PI * (1.0 - libm::cosf(self.sun_size))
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
        if math::dot(d, self.sun) >= libm::cosf(self.sun_size) {
            let k = 1.0 / self.sun_angle();
            c = math::add(c, math::scale(self.sun_light, k));
        }
        c
    }

    /// A direction to somewhere on the sun's disc.
    pub fn to_sun(&self, u1: f32, u2: f32) -> V3 {
        let (t, b) = basis(self.sun);
        let cos = 1.0 - u1 * (1.0 - libm::cosf(self.sun_size));
        let sin = libm::sqrtf((1.0 - cos * cos).max(0.0));
        let (x, y) = (sin * libm::cosf(2.0 * PI * u2), sin * libm::sinf(2.0 * PI * u2));
        math::normalize([t[0] * x + b[0] * y + self.sun[0] * cos, t[1] * x + b[1] * y + self.sun[1] * cos, t[2] * x + b[2] * y + self.sun[2] * cos])
    }

    /// The dome's light gathered by a matt surface facing `n` (per unit of what it then
    /// scatters): a blend of the sky's and the ground's by how far it faces up. Close to
    /// what the path tracer finds, for the rasterizer.
    pub fn ambient(&self, n: V3) -> V3 {
        let t = math::dot(n, self.up) * 0.5 + 0.5;
        let sky: V3 = core::array::from_fn(|i| self.horizon[i] * 0.45 + self.zenith[i] * 0.55);
        let low: V3 = core::array::from_fn(|i| self.horizon[i] * 0.3 + self.ground[i] * 0.7);
        core::array::from_fn(|i| low[i] + (sky[i] - low[i]) * t)
    }
}
