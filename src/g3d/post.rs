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

/// Four numbers worked on at once, in the processor's vector registers: NEON on 64-bit ARM,
/// SSE2 on a PC (every 64-bit PC has it), four plain numbers anywhere else. Only what the
/// grain filter needs.
mod f4 {
    #[cfg(target_arch = "aarch64")]
    mod imp {
        use core::arch::aarch64::*;
        pub type F4 = float32x4_t;
        pub type M4 = uint32x4_t;
        #[inline(always)]
        pub fn load(p: &[f32], q: usize) -> F4 {
            // SAFETY: the caller keeps q + 4 within p (the filter's taps stay in the picture).
            unsafe { vld1q_f32(p.as_ptr().add(q)) }
        }
        #[inline(always)]
        pub fn splat(v: f32) -> F4 {
            unsafe { vdupq_n_f32(v) }
        }
        #[inline(always)]
        pub fn add(a: F4, b: F4) -> F4 {
            unsafe { vaddq_f32(a, b) }
        }
        #[inline(always)]
        pub fn sub(a: F4, b: F4) -> F4 {
            unsafe { vsubq_f32(a, b) }
        }
        #[inline(always)]
        pub fn mul(a: F4, b: F4) -> F4 {
            unsafe { vmulq_f32(a, b) }
        }
        #[inline(always)]
        pub fn abs(a: F4) -> F4 {
            unsafe { vabsq_f32(a) }
        }
        #[inline(always)]
        pub fn max(a: F4, b: F4) -> F4 {
            unsafe { vmaxnmq_f32(a, b) }
        }
        #[inline(always)]
        pub fn min(a: F4, b: F4) -> F4 {
            unsafe { vminnmq_f32(a, b) }
        }
        #[inline(always)]
        pub fn eq(a: F4, b: F4) -> M4 {
            unsafe { vceqq_f32(a, b) }
        }
        #[inline(always)]
        pub fn and(a: M4, b: M4) -> M4 {
            unsafe { vandq_u32(a, b) }
        }
        /// `a` where the mask is set, else `b`.
        #[inline(always)]
        pub fn select(m: M4, a: F4, b: F4) -> F4 {
            unsafe { vbslq_f32(m, a, b) }
        }
        #[inline(always)]
        pub fn store(a: F4) -> [f32; 4] {
            let mut out = [0.0f32; 4];
            unsafe { vst1q_f32(out.as_mut_ptr(), a) };
            out
        }
    }

    #[cfg(target_arch = "x86_64")]
    mod imp {
        use core::arch::x86_64::*;
        pub type F4 = __m128;
        pub type M4 = __m128;
        #[inline(always)]
        pub fn load(p: &[f32], q: usize) -> F4 {
            // SAFETY: the caller keeps q + 4 within p (the filter's taps stay in the picture).
            unsafe { _mm_loadu_ps(p.as_ptr().add(q)) }
        }
        #[inline(always)]
        pub fn splat(v: f32) -> F4 {
            unsafe { _mm_set1_ps(v) }
        }
        #[inline(always)]
        pub fn add(a: F4, b: F4) -> F4 {
            unsafe { _mm_add_ps(a, b) }
        }
        #[inline(always)]
        pub fn sub(a: F4, b: F4) -> F4 {
            unsafe { _mm_sub_ps(a, b) }
        }
        #[inline(always)]
        pub fn mul(a: F4, b: F4) -> F4 {
            unsafe { _mm_mul_ps(a, b) }
        }
        #[inline(always)]
        pub fn abs(a: F4) -> F4 {
            unsafe { _mm_andnot_ps(_mm_set1_ps(-0.0), a) }
        }
        // (SSE's max and min differ from Rust's only when a number is NaN, which the
        // filter's aren't.)
        #[inline(always)]
        pub fn max(a: F4, b: F4) -> F4 {
            unsafe { _mm_max_ps(a, b) }
        }
        #[inline(always)]
        pub fn min(a: F4, b: F4) -> F4 {
            unsafe { _mm_min_ps(a, b) }
        }
        #[inline(always)]
        pub fn eq(a: F4, b: F4) -> M4 {
            unsafe { _mm_cmpeq_ps(a, b) }
        }
        #[inline(always)]
        pub fn and(a: M4, b: M4) -> M4 {
            unsafe { _mm_and_ps(a, b) }
        }
        /// `a` where the mask is set, else `b`.
        #[inline(always)]
        pub fn select(m: M4, a: F4, b: F4) -> F4 {
            unsafe { _mm_or_ps(_mm_and_ps(m, a), _mm_andnot_ps(m, b)) }
        }
        #[inline(always)]
        pub fn store(a: F4) -> [f32; 4] {
            let mut out = [0.0f32; 4];
            unsafe { _mm_storeu_ps(out.as_mut_ptr(), a) };
            out
        }
    }

    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    mod imp {
        pub type F4 = [f32; 4];
        pub type M4 = [bool; 4];
        fn map(a: F4, b: F4, f: impl Fn(f32, f32) -> f32) -> F4 {
            core::array::from_fn(|i| f(a[i], b[i]))
        }
        pub fn load(p: &[f32], q: usize) -> F4 {
            core::array::from_fn(|i| p[q + i])
        }
        pub fn splat(v: f32) -> F4 {
            [v; 4]
        }
        pub fn add(a: F4, b: F4) -> F4 {
            map(a, b, |x, y| x + y)
        }
        pub fn sub(a: F4, b: F4) -> F4 {
            map(a, b, |x, y| x - y)
        }
        pub fn mul(a: F4, b: F4) -> F4 {
            map(a, b, |x, y| x * y)
        }
        pub fn abs(a: F4) -> F4 {
            a.map(f32::abs)
        }
        pub fn max(a: F4, b: F4) -> F4 {
            map(a, b, f32::max)
        }
        pub fn min(a: F4, b: F4) -> F4 {
            map(a, b, f32::min)
        }
        pub fn eq(a: F4, b: F4) -> M4 {
            core::array::from_fn(|i| a[i] == b[i])
        }
        pub fn and(a: M4, b: M4) -> M4 {
            core::array::from_fn(|i| a[i] & b[i])
        }
        pub fn select(m: M4, a: F4, b: F4) -> F4 {
            core::array::from_fn(|i| if m[i] { a[i] } else { b[i] })
        }
        pub fn store(a: F4) -> [f32; 4] {
            a
        }
    }

    pub use imp::*;
}

// The grain filter's taps' weights before the edges are asked: (1 4 6 4 1)/16 each way.
const K: [f32; 5] = [1.0 / 16.0, 1.0 / 4.0, 3.0 / 8.0, 1.0 / 4.0, 1.0 / 16.0];
const TAP: [[f32; 5]; 5] = {
    let mut t = [[0.0; 5]; 5];
    let mut i = 0;
    while i < 5 {
        let mut j = 0;
        while j < 5 {
            t[i][j] = K[i] * K[j];
            j += 1;
        }
        i += 1;
    }
    t
};

/// One pass of the grain filter: what it reads.
struct Pass<'a> {
    w: usize,
    step: usize,
    per_sigma: f32,
    /// Facing (x, y, z), distance, the reciprocal of the distance's tolerance.
    guide: [&'a [f32]; 5],
    /// Brightness, the reciprocal of its tolerance.
    bright: [&'a [f32]; 2],
    cur: [&'a [f32]; 3],
}

impl Pass<'_> {
    /// How much a tap counts, on top of its place in the kernel: about the same distance
    /// (the nearer's tolerance), not lit too differently (the brighter's), and facing the
    /// same way (the cosine to a high power, 1 when the two face exactly alike: both the
    /// sky, or one flat side). The middle tap needs no case of its own: no difference in any
    /// of those gives it its whole weight.
    #[inline(always)]
    fn weight(&self, g0: [f32; 5], b0: [f32; 2], g1: [f32; 5], b1: [f32; 2]) -> f32 {
        let dd = (g0[3] - g1[3]).abs() * g0[4].max(g1[4]);
        let dl = (b0[0] - b1[0]).abs() * b0[1].min(b1[1]) * self.per_sigma;
        // (Falling off like e to the minus that, without the cost.)
        let f = (1.0 - (dd + dl) * 0.25).max(0.0);
        let f2 = f * f;
        let nn = (g0[0] * g1[0] + g0[1] * g1[1] + g0[2] * g1[2]).max(0.0);
        let n2 = nn * nn;
        let n4 = n2 * n2;
        let n8 = n4 * n4;
        let n32 = n8 * n8 * n8 * n8;
        let same_n = if g0[0] == g1[0] && g0[1] == g1[1] && g0[2] == g1[2] { 1.0 } else { n32 };
        same_n * f2 * f2
    }

    #[inline(always)]
    fn at(&self, q: usize) -> ([f32; 5], [f32; 2], V3) {
        // SAFETY: callers keep every tap inside the picture, so `q` is below the picture's
        // size, which is every list's length.
        unsafe {
            let g = |k: usize| *self.guide[k].get_unchecked(q);
            ([g(0), g(1), g(2), g(3), g(4)], [*self.bright[0].get_unchecked(q), *self.bright[1].get_unchecked(q)], [*self.cur[0].get_unchecked(q), *self.cur[1].get_unchecked(q), *self.cur[2].get_unchecked(q)])
        }
    }

    /// Pixel (x, y) filtered, its taps asked one by one (near the picture's sides).
    fn one(&self, x: usize, y: usize, up: usize, down: usize) -> V3 {
        let (w, step) = (self.w, self.step);
        let (left, right) = ((x / step).min(2), ((w - 1 - x) / step).min(2));
        let (g0, b0, c0) = self.at(y * w + x);
        let mut sum = [0.0f32; 3];
        let mut weight = 0.0f32;
        for ty in 2 - up..=2 + down {
            let row = (y + ty * step - 2 * step) * w;
            for tx in 2 - left..=2 + right {
                let (g1, b1, c) = self.at(row + x + tx * step - 2 * step);
                let k = TAP[ty][tx] * self.weight(g0, b0, g1, b1);
                sum = [sum[0] + c[0] * k, sum[1] + c[1] * k, sum[2] + c[2] * k];
                weight += k;
            }
        }
        if weight > 0.0 { [sum[0] / weight, sum[1] / weight, sum[2] / weight] } else { c0 }
    }

    /// Four pixels side by side from (x, y), all of whose taps across are inside the
    /// picture: the same sums as `weight`'s, four at a time (`f4`).
    #[inline(never)]
    fn four(&self, x: usize, y: usize, up: usize, down: usize) -> [[f32; 4]; 3] {
        use f4::*;
        let (w, step) = (self.w, self.step);
        let at = y * w + x;
        let g0: [F4; 5] = core::array::from_fn(|k| load(self.guide[k], at));
        let b0 = [load(self.bright[0], at), load(self.bright[1], at)];
        let (ps, one, zero, quarter) = (splat(self.per_sigma), splat(1.0), splat(0.0), splat(0.25));
        let mut sum = [zero; 3];
        let mut weight = zero;
        for ty in 2 - up..=2 + down {
            let row = (y + ty * step - 2 * step) * w;
            for tx in 0..5 {
                let q = row + x + tx * step - 2 * step;
                let g1: [F4; 5] = core::array::from_fn(|k| load(self.guide[k], q));
                let b1 = [load(self.bright[0], q), load(self.bright[1], q)];
                let dd = mul(abs(sub(g0[3], g1[3])), max(g0[4], g1[4]));
                let dl = mul(mul(abs(sub(b0[0], b1[0])), min(b0[1], b1[1])), ps);
                let f = max(sub(one, mul(add(dd, dl), quarter)), zero);
                let f2 = mul(f, f);
                let nn = max(add(add(mul(g0[0], g1[0]), mul(g0[1], g1[1])), mul(g0[2], g1[2])), zero);
                let n2 = mul(nn, nn);
                let n4 = mul(n2, n2);
                let n8 = mul(n4, n4);
                let n16 = mul(n8, n8);
                let n32 = mul(n16, n16);
                let same = and(and(eq(g0[0], g1[0]), eq(g0[1], g1[1])), eq(g0[2], g1[2]));
                let k = mul(splat(TAP[ty][tx]), mul(select(same, one, n32), mul(f2, f2)));
                for (s, plane) in sum.iter_mut().zip(self.cur) {
                    *s = add(*s, mul(load(plane, q), k));
                }
                weight = add(weight, k);
            }
        }
        let (weight, sum) = (store(weight), sum.map(store));
        let c0: [[f32; 4]; 3] = core::array::from_fn(|k| store(load(self.cur[k], at)));
        core::array::from_fn(|k| core::array::from_fn(|i| if weight[i] > 0.0 { sum[k][i] / weight[i] } else { c0[k][i] }))
    }
}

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
/// more (0 leaves it alone). All five passes at once: `Grain` does them one at a time.
pub fn denoise(w: usize, h: usize, colour: &mut [V3], albedo: &[V3], normal: &[V3], depth: &[f32], strength: f32) {
    if let Some(mut g) = Grain::new(w, h, colour, albedo, normal, depth, strength) {
        while !g.pass() {}
        g.finish(colour);
    }
}

/// The grain filter a pass at a time, so whatever shows the picture can be drawn between
/// them (a pass of a big picture takes a good part of a second on a slow computer).
///
/// What's the same for every tap is worked out once a pixel, not once a tap: the
/// reciprocals of each pixel's distance's tolerance and (for the passes that ask) its
/// brightness's. A tap's tolerance is the tighter of its two pixels', so it's the larger
/// reciprocal of the distances' and the smaller of the brightnesses': multiplications where
/// there were two divisions a tap. Each kind of value is in a list of its own, so where all
/// of a pixel's taps are inside the picture four pixels go at once (`f4`); taps outside it
/// are left out by the loops' bounds, not tried one by one. Pixels whose first surfaces face
/// exactly alike (a flat side, the sky) skip the cosine's power.
pub struct Grain {
    w: usize,
    h: usize,
    strength: f32,
    /// The surfaces' own colours (divided out first, put back at the end).
    albedo: Vec<V3>,
    /// Facing (x, y, z), distance, the reciprocal of the distance's tolerance.
    guide: [Vec<f32>; 5],
    /// The light (red, green, blue) as the last pass left it, and room for the next's.
    cur: [Vec<f32>; 3],
    next: [Vec<f32>; 3],
    /// Brightness and the reciprocal of its tolerance (the passes that ask).
    bright: [Vec<f32>; 2],
    pass: usize,
}

const BAND: usize = 16;

/// `K` lists of `n` numbers, number `at` of each from `f(at)`, filled on every core.
fn planes<const K: usize>(n: usize, h: usize, w: usize, f: &(dyn Fn(usize) -> [f32; K] + Sync)) -> [Vec<f32>; K] {
    let mut out: [Vec<f32>; K] = core::array::from_fn(|_| vec![0.0f32; n]);
    let ptrs: [Shared<f32>; K] = core::array::from_fn(|k| Shared(out[k].as_mut_ptr()));
    super::run(h.div_ceil(BAND), &|b| {
        let ptrs = &ptrs;
        for at in b * BAND * w..((b + 1) * BAND * w).min(n) {
            let v = f(at);
            for k in 0..K {
                // SAFETY: each band writes its own numbers, all below `n`.
                unsafe { *ptrs[k].0.add(at) = v[k] };
            }
        }
    });
    out
}

impl Grain {
    /// Ready to filter `colour` (None: there's nothing to do).
    pub fn new(w: usize, h: usize, colour: &[V3], albedo: &[V3], normal: &[V3], depth: &[f32], strength: f32) -> Option<Grain> {
        if w == 0 || h == 0 || strength <= 0.0 || colour.len() < w * h || albedo.len() < w * h || normal.len() < w * h || depth.len() < w * h {
            return None;
        }
        let n = w * h;
        let bands = h.div_ceil(BAND);
        let [ar, ag, ab] = planes(n, h, w, &|at| { let a = albedo[at]; [a[0].max(0.02), a[1].max(0.02), a[2].max(0.02)] });
        let albedo: Vec<V3> = (0..n).map(|at| [ar[at], ag[at], ab[at]]).collect();
        // The light without the surface's own colour.
        let [wr, wg, wb, lum] = planes(n, h, w, &|at| {
            let (c, a) = (colour[at], albedo[at]);
            let v = [c[0] / a[0], c[1] / a[1], c[2] / a[2]];
            [v[0], v[1], v[2], pbr::luminance(v)]
        });
        let mut work: Vec<V3> = (0..n).map(|at| [wr[at], wg[at], wb[at]]).collect();
        // Specks first: a pixel much brighter than every one of its neighbours is one rare
        // path's luck, and is brought down to the brightest of them.
        {
            let c = Shared(work.as_mut_ptr());
            let lum = &lum;
            super::run(bands, &|b| {
                let c = &c;
                for y in b * BAND..((b + 1) * BAND).min(h) {
                    let (y0, y1) = (y.saturating_sub(1), (y + 1).min(h - 1));
                    for x in 0..w {
                        let (x0, x1) = (x.saturating_sub(1), (x + 1).min(w - 1));
                        let mut top = 0.0f32;
                        for yy in y0..=y1 {
                            for xx in x0..=x1 {
                                if yy != y || xx != x {
                                    top = top.max(lum[yy * w + xx]);
                                }
                            }
                        }
                        let l = lum[y * w + x];
                        if l > top * 3.0 + 1.0 {
                            let k = (top * 3.0 + 1.0) / l;
                            let p = unsafe { &mut *c.0.add(y * w + x) };
                            *p = [p[0] * k, p[1] * k, p[2] * k];
                        }
                    }
                }
            });
        }
        let work = &work;
        Some(Grain {
            w,
            h,
            strength,
            guide: planes(n, h, w, &|at| { let (nm, d) = (normal[at], depth[at]); [nm[0], nm[1], nm[2], d, 1.0 / (d.abs() * 0.05 + 1e-6)] }),
            cur: planes(n, h, w, &|at| work[at]),
            next: [vec![0.0f32; n], vec![0.0f32; n], vec![0.0f32; n]],
            bright: [vec![0.0f32; n], vec![0.0f32; n]],
            albedo,
            pass: 0,
        })
    }

    /// The next pass. True when all five are done.
    pub fn pass(&mut self) -> bool {
        if self.pass >= 5 {
            return true;
        }
        let (w, h, n) = (self.w, self.h, self.w * self.h);
        let bands = h.div_ceil(BAND);
        let step = 1usize << self.pass;
        // How different the light may be (as a share of the brighter) and still be blurred
        // together. Not asked in the first two passes: grain is nothing but differences, and
        // a dim pixel that turned its bright neighbours away would stay too dim. After
        // those, what's left of a difference is a shadow's edge or a reflection.
        let lit = self.pass >= 2;
        let per_sigma = if lit { 1.0 / (0.35 * self.strength + 0.02) } else { 0.0 };
        // (The first two passes multiply the light's difference by 0, so what's there is
        // left from before: all zeros the first time.)
        if lit {
            let (bl, bi) = (Shared(self.bright[0].as_mut_ptr()), Shared(self.bright[1].as_mut_ptr()));
            let cur = &self.cur;
            super::run(bands, &|b| {
                let (bl, bi) = (&bl, &bi);
                for at in b * BAND * w..((b + 1) * BAND * w).min(n) {
                    let l = pbr::luminance([cur[0][at], cur[1][at], cur[2][at]]);
                    unsafe {
                        *bl.0.add(at) = l;
                        *bi.0.add(at) = 1.0 / (l + 0.05);
                    }
                }
            });
        }
        let outs = [Shared(self.next[0].as_mut_ptr()), Shared(self.next[1].as_mut_ptr()), Shared(self.next[2].as_mut_ptr())];
        let g = &self.guide;
        let pd = Pass { w, step, per_sigma, guide: [&g[0], &g[1], &g[2], &g[3], &g[4]], bright: [&self.bright[0], &self.bright[1]], cur: [&self.cur[0], &self.cur[1], &self.cur[2]] };
        // The rows go a step apart (y, y + step, y + 2 step...), so the rows one pixel's
        // taps read are mostly the next one's too, while they're still in the cache: in
        // runs of up to BAND rows of one remainder by the step.
        let runs: Vec<(usize, usize)> = (0..step.min(h)).flat_map(|r| { let rows = (h - r).div_ceil(step); (0..rows.div_ceil(BAND)).map(move |k| (r, k * BAND)) }).collect();
        super::run(runs.len(), &|j| {
            let (outs, pd) = (&outs, &pd);
            let (r, first) = runs[j];
            for y in (r + first * step..h).step_by(step).take(BAND) {
                // The rows of taps that are inside the picture; the columns where all five
                // are, which go four pixels at a time.
                let (up, down) = ((y / step).min(2), ((h - 1 - y) / step).min(2));
                let inner0 = (2 * step).min(w);
                let inner1 = w.saturating_sub(2 * step).max(inner0);
                let fours = (inner1 - inner0) / 4;
                let put = |x: usize, c: V3| unsafe {
                    *outs[0].0.add(y * w + x) = c[0];
                    *outs[1].0.add(y * w + x) = c[1];
                    *outs[2].0.add(y * w + x) = c[2];
                };
                for x in (0..inner0).chain(inner0 + 4 * fours..w) {
                    put(x, pd.one(x, y, up, down));
                }
                for k in 0..fours {
                    let x = inner0 + 4 * k;
                    let c = pd.four(x, y, up, down);
                    for i in 0..4 {
                        put(x + i, [c[0][i], c[1][i], c[2][i]]);
                    }
                }
            }
        });
        core::mem::swap(&mut self.cur, &mut self.next);
        self.pass += 1;
        self.pass >= 5
    }

    /// The filtered light, with the surfaces' colours back, into `colour`.
    pub fn finish(self, colour: &mut [V3]) {
        for (at, (c, a)) in colour.iter_mut().zip(&self.albedo).enumerate() {
            *c = [self.cur[0][at] * a[0], self.cur[1][at] * a[1], self.cur[2][at] * a[2]];
        }
    }
}

/// The grain filter's four-at-a-time sums against its one-at-a-time ones, on a made-up
/// picture with flat sides, curved ones, edges and the sky, for every step and both kinds of
/// pass: the largest difference, as a share. (`tools/g3dtest` runs it on ARM, the kernel's
/// `selftest=grain` on a PC: each processor's own vector instructions.)
pub fn check_fours() -> f32 {
    let (w, h) = (80, 40);
    let n = w * h;
    let mut seed = 0x1234_5678u32;
    let mut rnd = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / 16_777_216.0
    };
    let mut guide: [Vec<f32>; 5] = core::array::from_fn(|_| vec![0.0f32; n]);
    let mut cur: [Vec<f32>; 3] = core::array::from_fn(|_| vec![0.0f32; n]);
    let mut bright = [vec![0.0f32; n], vec![0.0f32; n]];
    for y in 0..h {
        for x in 0..w {
            let at = y * w + x;
            // Flat blocks (the same facing), a curved part (a little different each pixel),
            // and a strip of sky.
            let nm = if y < 4 {
                [0.0; 3]
            } else if x < w / 2 {
                [[0.0, 1.0, 0.0], [0.6, 0.8, 0.0], [0.0, 0.0, 1.0]][(x / 7 + y / 9) % 3]
            } else {
                let (a, b) = (x as f32 * 0.07, y as f32 * 0.05);
                let v = [libm::sinf(a) * libm::cosf(b), libm::cosf(a), libm::sinf(b) * 0.4];
                super::math::normalize(v)
            };
            let d = if y < 4 { 1e30 } else { 2.0 + (x / 11) as f32 * 0.7 + rnd() * 0.05 };
            for k in 0..3 {
                guide[k][at] = nm[k];
                cur[k][at] = rnd() * if rnd() < 0.1 { 6.0 } else { 1.0 };
            }
            guide[3][at] = d;
            guide[4][at] = 1.0 / (d.abs() * 0.05 + 1e-6);
            let l = pbr::luminance([cur[0][at], cur[1][at], cur[2][at]]);
            bright[0][at] = l;
            bright[1][at] = 1.0 / (l + 0.05);
        }
    }
    let mut worst = 0.0f32;
    for step in [1usize, 2, 4, 8] {
        for per_sigma in [0.0f32, 2.5] {
            let pass = Pass { w, step, per_sigma, guide: [&guide[0], &guide[1], &guide[2], &guide[3], &guide[4]], bright: [&bright[0], &bright[1]], cur: [&cur[0], &cur[1], &cur[2]] };
            for y in 0..h {
                let (up, down) = ((y / step).min(2), ((h - 1 - y) / step).min(2));
                let mut x = 2 * step;
                while x + 4 <= w.saturating_sub(2 * step) {
                    let c4 = pass.four(x, y, up, down);
                    for i in 0..4 {
                        let c1 = pass.one(x + i, y, up, down);
                        for k in 0..3 {
                            worst = worst.max((c4[k][i] - c1[k]).abs() / (c1[k].abs() + 1e-3));
                        }
                    }
                    x += 4;
                }
            }
        }
    }
    worst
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
