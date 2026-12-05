//! From light to a picture: what happens after `g3d` has worked out how much light each
//! pixel gets, in linear values with no upper limit.
//!
//! - **Developing** (`Develop`): exposure, the film curve (ACES) that rolls bright light off
//!   instead of clipping it, then sRGB for the screen. Done through a table, since the
//!   curve costs a power a pixel otherwise.
//! - **Taking the grain out** (`denoise`): a path-traced picture of a few samples is grainy.
//!   The filter is the "à-trous" wavelet one real-time ray tracing uses (Dammertz and
//!   others, and the idea behind SVGF): five passes of a small blur with its taps spread
//!   1, 2, 4, 8 and 16 pixels apart, each tap weighted down where the first thing seen there
//!   faces another way or is at another distance, and from the third pass on where it's lit
//!   quite differently, so the blur stops at edges. The surface's own colour is divided out first and put back after, so
//!   textures and colour borders stay as sharp as they were.
//! - **Glow** (`bloom`): light much brighter than the screen can show spills onto its
//!   surroundings, as it does in a lens or an eye.
//! - **Enlarging** (`enlarge`): a small picture stretched smoothly to a bigger one, for the
//!   quick first look while something is being turned.

use alloc::vec;
use alloc::vec::Vec;

use super::math::V3;
use super::pbr;
use super::Shared;

/// Exposure, the film curve and sRGB, as a table from light to a byte.
pub struct Develop {
    table: Vec<u8>,
    exposure: f32,
}

/// The table covers light from 0 to this (after exposure); brighter is white anyway.
const TOP: f32 = 16.0;
const STEPS: usize = 4096;

impl Develop {
    pub fn new(exposure: f32) -> Develop {
        // Even steps in the square root of the light: fine where the eye is (the dark end).
        let table = (0..=STEPS)
            .map(|k| {
                let s = k as f32 / STEPS as f32;
                let x = s * s * TOP;
                (pbr::linear_to_srgb(pbr::aces(x)) * 255.0 + 0.5) as u8
            })
            .collect();
        Develop { table, exposure }
    }

    #[inline]
    pub fn byte(&self, light: f32) -> u32 {
        let x = (light * self.exposure).clamp(0.0, TOP);
        self.table[(libm::sqrtf(x / TOP) * STEPS as f32) as usize] as u32
    }

    /// A pixel (X8R8G8B8) from linear light.
    #[inline]
    pub fn pixel(&self, c: V3) -> u32 {
        0xFF00_0000 | self.byte(c[0]) << 16 | self.byte(c[1]) << 8 | self.byte(c[2])
    }
}

/// Take the grain out of `colour` (linear light, `w` by `h`), guided by what each pixel's
/// first surface is like. `strength`: about 1 for a picture of one sample, less as there are
/// more (0 leaves it alone).
pub fn denoise(w: usize, h: usize, colour: &mut [V3], albedo: &[V3], normal: &[V3], depth: &[f32], strength: f32) {
    if w == 0 || h == 0 || strength <= 0.0 || colour.len() < w * h || albedo.len() < w * h || normal.len() < w * h || depth.len() < w * h {
        return;
    }
    // The light without the surface's own colour.
    for (c, a) in colour.iter_mut().zip(albedo) {
        *c = [c[0] / a[0].max(0.02), c[1] / a[1].max(0.02), c[2] / a[2].max(0.02)];
    }
    let mut other = vec![[0.0f32; 3]; w * h];
    // Specks first: a pixel much brighter than every one of its neighbours is one rare
    // path's luck, and is brought down to the brightest of them.
    other.copy_from_slice(&colour[..w * h]);
    for y in 0..h {
        for x in 0..w {
            let l = pbr::luminance(other[y * w + x]);
            let mut top = 0.0f32;
            for (dx, dy) in [(-1i32, -1i32), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                let (xx, yy) = (x as i32 + dx, y as i32 + dy);
                if xx >= 0 && yy >= 0 && xx < w as i32 && yy < h as i32 {
                    top = top.max(pbr::luminance(other[yy as usize * w + xx as usize]));
                }
            }
            if l > top * 3.0 + 1.0 {
                let k = (top * 3.0 + 1.0) / l;
                let c = &mut colour[y * w + x];
                *c = [c[0] * k, c[1] * k, c[2] * k];
            }
        }
    }
    const KERNEL: [f32; 3] = [3.0 / 8.0, 1.0 / 4.0, 1.0 / 16.0];
    for pass in 0..5 {
        let step = 1i32 << pass;
        // How different the light may be (as a share of the brighter) and still be blurred
        // together. Not asked in the first two passes: grain is nothing but differences, and
        // a dim pixel that turned its bright neighbours away would stay too dim. After
        // those, what's left of a difference is a shadow's edge or a reflection.
        let sigma_l = if pass < 2 { f32::MAX } else { 0.35 * strength + 0.02 };
        let out = Shared(other.as_mut_ptr());
        let src: &[V3] = colour;
        const BAND: usize = 16;
        super::run(h.div_ceil(BAND), &|b| {
            let out = &out;
            for y in b * BAND..((b + 1) * BAND).min(h) {
                for x in 0..w {
                    let at = y * w + x;
                    let (c0, n0, d0) = (src[at], normal[at], depth[at]);
                    let l0 = pbr::luminance(c0);
                    let mut sum = [0.0f32; 3];
                    let mut weight = 0.0f32;
                    for dy in -2i32..=2 {
                        let yy = y as i32 + dy * step;
                        if yy < 0 || yy >= h as i32 {
                            continue;
                        }
                        for dx in -2i32..=2 {
                            let xx = x as i32 + dx * step;
                            if xx < 0 || xx >= w as i32 {
                                continue;
                            }
                            let q = yy as usize * w + xx as usize;
                            let mut k = KERNEL[dx.unsigned_abs() as usize] * KERNEL[dy.unsigned_abs() as usize];
                            if q != at {
                                let (n1, d1) = (normal[q], depth[q]);
                                // Facing the same way (the cosine to a high power)...
                                let nn = (n0[0] * n1[0] + n0[1] * n1[1] + n0[2] * n1[2]).max(0.0);
                                let same_n = if n0 == [0.0; 3] && n1 == [0.0; 3] { 1.0 } else { let n2 = nn * nn; let n4 = n2 * n2; let n8 = n4 * n4; n8 * n8 * n8 * n8 };
                                // ... at about the same distance ...
                                let dd = (d0 - d1).abs() / (d0.abs().min(d1.abs()) * 0.05 + 1e-6);
                                // ... and not lit too differently.
                                let l1 = pbr::luminance(src[q]);
                                let dl = (l0 - l1).abs() / ((l0.max(l1) + 0.05) * sigma_l);
                                // (Falling off like e to the minus that, without the cost.)
                                let f = (1.0 - (dd + dl) * 0.25).max(0.0);
                                let f2 = f * f;
                                k *= same_n * f2 * f2;
                            }
                            let c = src[q];
                            sum = [sum[0] + c[0] * k, sum[1] + c[1] * k, sum[2] + c[2] * k];
                            weight += k;
                        }
                    }
                    let r = if weight > 0.0 { [sum[0] / weight, sum[1] / weight, sum[2] / weight] } else { c0 };
                    unsafe { *out.0.add(at) = r };
                }
            }
        });
        colour[..w * h].copy_from_slice(&other);
    }
    for (c, a) in colour.iter_mut().zip(albedo) {
        *c = [c[0] * a[0].max(0.02), c[1] * a[1].max(0.02), c[2] * a[2].max(0.02)];
    }
}

/// Add a glow round what's brighter than `threshold`: `amount` of it, spread about
/// `radius` pixels.
pub fn bloom(w: usize, h: usize, colour: &mut [V3], threshold: f32, amount: f32, radius: usize) {
    if w == 0 || h == 0 || amount <= 0.0 || colour.len() < w * h {
        return;
    }
    // The bright part at a quarter of the size, blurred there (three box blurs make a
    // bell shape), then added back.
    let (sw, sh) = (w.div_ceil(4), h.div_ceil(4));
    let mut small = vec![[0.0f32; 3]; sw * sh];
    let mut any = false;
    for sy in 0..sh {
        for sx in 0..sw {
            let mut sum = [0.0f32; 3];
            let mut n = 0.0;
            for y in sy * 4..(sy * 4 + 4).min(h) {
                for x in sx * 4..(sx * 4 + 4).min(w) {
                    let c = colour[y * w + x];
                    let l = pbr::luminance(c);
                    if l > threshold {
                        let k = (l - threshold) / l;
                        sum = [sum[0] + c[0] * k, sum[1] + c[1] * k, sum[2] + c[2] * k];
                        any = true;
                    }
                    n += 1.0;
                }
            }
            small[sy * sw + sx] = [sum[0] / n, sum[1] / n, sum[2] / n];
        }
    }
    if !any {
        return;
    }
    let r = (radius / 4).max(1) as i32;
    let mut tmp = small.clone();
    let blur = |src: &[V3], dst: &mut [V3], across: bool| {
        for y in 0..sh as i32 {
            for x in 0..sw as i32 {
                let mut sum = [0.0f32; 3];
                for k in -r..=r {
                    let (xx, yy) = if across { ((x + k).clamp(0, sw as i32 - 1), y) } else { (x, (y + k).clamp(0, sh as i32 - 1)) };
                    let c = src[yy as usize * sw + xx as usize];
                    sum = [sum[0] + c[0], sum[1] + c[1], sum[2] + c[2]];
                }
                let n = (2 * r + 1) as f32;
                dst[y as usize * sw + x as usize] = [sum[0] / n, sum[1] / n, sum[2] / n];
            }
        }
    };
    for _ in 0..3 {
        blur(&small, &mut tmp, true);
        blur(&tmp, &mut small, false);
    }
    for y in 0..h {
        for x in 0..w {
            let g = sample(&small, sw, sh, (x as f32 + 0.5) / 4.0 - 0.5, (y as f32 + 0.5) / 4.0 - 0.5);
            let c = &mut colour[y * w + x];
            *c = [c[0] + g[0] * amount, c[1] + g[1] * amount, c[2] + g[2] * amount];
        }
    }
}

/// The value at a place between pixels, blended from the four round it.
fn sample(px: &[V3], w: usize, h: usize, x: f32, y: f32) -> V3 {
    let (x, y) = (x.clamp(0.0, (w - 1) as f32), y.clamp(0.0, (h - 1) as f32));
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let (a, b, c, d) = (px[y0 * w + x0], px[y0 * w + x1], px[y1 * w + x0], px[y1 * w + x1]);
    core::array::from_fn(|k| (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy)
}

/// Stretch a picture of light smoothly to another size.
pub fn enlarge(src: &[V3], sw: usize, sh: usize, dst: &mut [V3], dw: usize, dh: usize) {
    if sw == 0 || sh == 0 || src.len() < sw * sh || dst.len() < dw * dh {
        return;
    }
    for y in 0..dh {
        let sy = (y as f32 + 0.5) * sh as f32 / dh as f32 - 0.5;
        for x in 0..dw {
            let sx = (x as f32 + 0.5) * sw as f32 / dw as f32 - 0.5;
            dst[y * dw + x] = sample(src, sw, sh, sx, sy);
        }
    }
}

/// Pictures of the same view added up, each drawn a fraction of a pixel aside from the
/// last: their average has smooth edges and steady fine detail, as if every pixel had been
/// drawn many times over (what games get from "temporal" anti-aliasing, without having to
/// guess where things moved to, because here nothing moves while the pictures are added).
pub struct Gather {
    pub w: usize,
    pub h: usize,
    pub sum: Vec<V3>,
    pub count: u32,
}

impl Gather {
    pub fn new(w: usize, h: usize) -> Gather {
        Gather { w, h, sum: vec![[0.0; 3]; w * h], count: 0 }
    }

    pub fn clear(&mut self) {
        self.sum.fill([0.0; 3]);
        self.count = 0;
    }

    /// How far aside (in pixels, each way, within half a pixel) the next picture should be
    /// drawn: add it to the viewport's place. The places fill the pixel evenly however
    /// many pictures there turn out to be (a Halton sequence in bases 2 and 3).
    pub fn aside(&self) -> (f32, f32) {
        let halton = |mut i: u32, base: u32| {
            let (mut f, mut r) = (1.0f32, 0.0f32);
            while i > 0 {
                f /= base as f32;
                r += f * (i % base) as f32;
                i /= base;
            }
            r
        };
        if self.count == 0 { (0.0, 0.0) } else { (halton(self.count, 2) - 0.5, halton(self.count, 3) - 0.5) }
    }

    /// Add a picture of light.
    pub fn add(&mut self, light: &[V3]) {
        for (s, l) in self.sum.iter_mut().zip(light) {
            *s = [s[0] + l[0], s[1] + l[1], s[2] + l[2]];
        }
        self.count += 1;
    }

    /// Add a picture of screen colours (X8R8G8B8, sRGB): they're turned to light first, so
    /// the average is of light, as an edge half covering a pixel really is (averaging the
    /// stored values would make such edges too dark).
    pub fn add_screen(&mut self, px: &[u32]) {
        let to: Vec<f32> = (0..256).map(|k| pbr::srgb_to_linear(k as f32 / 255.0)).collect();
        for (s, p) in self.sum.iter_mut().zip(px) {
            *s = [s[0] + to[((p >> 16) & 255) as usize], s[1] + to[((p >> 8) & 255) as usize], s[2] + to[(p & 255) as usize]];
        }
        self.count += 1;
    }

    /// The average of pictures added with `add_screen`, as screen colours again.
    pub fn show_screen(&self, out: &mut [u32]) {
        // (A table over the square root of the light: fine steps at the dark end.)
        const STEPS: usize = 8192;
        let back: Vec<u32> = (0..=STEPS).map(|k| { let s = k as f32 / STEPS as f32; (pbr::linear_to_srgb(s * s) * 255.0 + 0.5) as u32 }).collect();
        let k = 1.0 / self.count.max(1) as f32;
        let byte = |v: f32| back[(libm::sqrtf((v * k).clamp(0.0, 1.0)) * STEPS as f32 + 0.5) as usize];
        for (o, s) in out.iter_mut().zip(&self.sum) {
            *o = 0xFF00_0000 | byte(s[0]) << 16 | byte(s[1]) << 8 | byte(s[2]);
        }
    }

    /// The average so far, developed into screen pixels.
    pub fn show(&self, develop: &Develop, out: &mut [u32]) {
        let k = 1.0 / self.count.max(1) as f32;
        for (o, s) in out.iter_mut().zip(&self.sum) {
            *o = develop.pixel([s[0] * k, s[1] * k, s[2] * k]);
        }
    }
}
