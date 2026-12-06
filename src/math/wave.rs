//! Waves on a pond, done exactly: the surface as a sum of standing waves between the pond's
//! walls (a cosine series each way, `fft.rs`), each of which simply swings at its own rate.
//!
//! How fast a wave of a given length swings is water's dispersion relation: with gravity g,
//! depth d, surface tension over density s and wave number k (2π over the wavelength),
//! ω² = (g k + s k³) tanh(k d). Long waves outrun short ones (which is why a pebble's
//! splash spreads into a train of rings, the long ones leading), waves longer than the
//! depth all travel at √(g d), and ripples of a few millimetres, held by surface tension,
//! are quick again. A grid that passes heights between neighbours (the usual way) has none
//! of that: every wave travels at one speed.
//!
//! Since each standing wave is a swing with a little friction, a step of any length is
//! worked out exactly (a turn and a shrink of its height and speed): nothing can blow up,
//! and without friction the waves' energy stays what it was to the last digit. Each step is
//! one multiplication a wave and one transform back to heights.

use alloc::vec;
use alloc::vec::Vec;

use super::fft::{synth2, Cosines};
use super::par::{self, Shared};

pub const GRAVITY: f32 = 9.81;
/// Water's surface tension over its density (m³/s²).
pub const TENSION: f32 = 7.3e-5;

pub struct Pond {
    /// Cells each way (powers of two) and the pond's size in metres.
    pub w: usize,
    pub h: usize,
    pub lx: f32,
    pub ly: f32,
    pub depth: f32,
    /// Each standing wave's height and how fast it's changing.
    a: Vec<f32>,
    b: Vec<f32>,
    /// What a step does to them: a' = s0 a + s1 b, b' = s2 a + s3 b.
    step: Vec<[f32; 4]>,
    /// Each one's rate squared (for the energy).
    rate2: Vec<f32>,
    cx: Cosines,
    cy: Cosines,
    /// The surface now: its height at each cell's middle (metres).
    pub height: Vec<f32>,
    pub dt: f32,
}

impl Pond {
    /// A pond `lx` by `ly` metres and `depth` deep on `w` by `h` cells, stepped `dt` seconds
    /// at a time. `calm`: seconds for a wave to lose all but 1/e of its height (0: never);
    /// `thick`: how much quicker short waves die (a viscosity, m²/s).
    pub fn new(w: usize, h: usize, lx: f32, ly: f32, depth: f32, dt: f32, calm: f32, thick: f32) -> Pond {
        let mut step = Vec::with_capacity(w * h);
        let mut rate2 = Vec::with_capacity(w * h);
        let pi = core::f32::consts::PI;
        for n in 0..h {
            for m in 0..w {
                let (kx, ky) = (pi * m as f32 / lx, pi * n as f32 / ly);
                let k = libm::sqrtf(kx * kx + ky * ky);
                let w2 = (GRAVITY * k + TENSION * k * k * k) * libm::tanhf(k * depth);
                rate2.push(w2);
                if m == 0 && n == 0 {
                    // (The pond's level as a whole doesn't move.)
                    step.push([0.0; 4]);
                    continue;
                }
                let g = if calm > 0.0 { 1.0 / calm } else { 0.0 } + 2.0 * thick * k * k;
                let e = libm::expf(-g * dt);
                let wd2 = w2 - g * g;
                if wd2 > 1e-6 {
                    let wd = libm::sqrtf(wd2);
                    let (s, c) = (libm::sinf(wd * dt), libm::cosf(wd * dt));
                    step.push([e * (c + g / wd * s), e * s / wd, -e * w2 / wd * s, e * (c - g / wd * s)]);
                } else {
                    // (Too much friction to swing: it just sinks back.)
                    step.push([e * (1.0 + g * dt), e * dt, -e * g * g * dt, e * (1.0 - g * dt)]);
                }
            }
        }
        Pond { w, h, lx, ly, depth, a: vec![0.0; w * h], b: vec![0.0; w * h], step, rate2, cx: Cosines::new(w), cy: Cosines::new(h), height: vec![0.0; w * h], dt }
    }

    /// A round bump (or dip) in the standing waves' numbers: a bell `radius` metres wide at
    /// (x, y) metres, as each wave has it. (A bell's share of each wave is another bell, of
    /// the wave numbers; near a wall, its mirror image is part of it.)
    fn bell(&self, x: f32, y: f32, radius: f32) -> (Vec<f32>, Vec<f32>) {
        let pi = core::f32::consts::PI;
        let side = |n: usize, l: f32, at: f32| -> Vec<f32> {
            let norm = radius * libm::sqrtf(2.0 * pi) / l;
            (0..n)
                .map(|m| {
                    let k = pi * m as f32 / l;
                    let fall = libm::expf(-0.5 * k * k * radius * radius);
                    // (Waves too short for the bell to hold aren't worth working out.)
                    if fall < 1e-7 {
                        return 0.0;
                    }
                    let (_, c) = super::trig::sincos_turns(0.5 * m as f32 * at / l);
                    (if m == 0 { 1.0 } else { 2.0 }) * norm * fall * c
                })
                .collect()
        };
        (side(self.w, self.lx, x), side(self.h, self.ly, y))
    }

    fn add(&mut self, to_speed: bool, x: f32, y: f32, radius: f32, amount: f32) {
        let (gx, gy) = self.bell(x.clamp(0.0, self.lx), y.clamp(0.0, self.ly), radius);
        let w = self.w;
        let reach = gx.iter().rposition(|&g| g != 0.0).map_or(0, |k| k + 1);
        let t = if to_speed { &mut self.b } else { &mut self.a };
        for (n, &fy) in gy.iter().enumerate() {
            if fy == 0.0 {
                continue;
            }
            let row = &mut t[n * w..n * w + reach];
            let k = amount * fy;
            for (v, &fx) in row.iter_mut().zip(&gx) {
                *v += k * fx;
            }
        }
        t[0] = 0.0;
    }

    /// A dip pressed into the surface (a pebble gone in, a raindrop): `depth` metres deep
    /// at its middle, `radius` wide.
    pub fn dip(&mut self, x: f32, y: f32, radius: f32, depth: f32) {
        self.add(false, x, y, radius, -depth);
    }

    /// A push down on the surface (something moving through it): `speed` metres a second
    /// at its middle.
    pub fn push(&mut self, x: f32, y: f32, radius: f32, speed: f32) {
        self.add(true, x, y, radius, -speed);
    }

    /// One wave alone, for checking: wave (m, n) at this height, still.
    pub fn set_wave(&mut self, m: usize, n: usize, height: f32) {
        self.a[n * self.w + m] = height;
    }

    /// The rate (radians a second) wave (m, n) swings at.
    pub fn rate(&self, m: usize, n: usize) -> f32 {
        libm::sqrtf(self.rate2[n * self.w + m])
    }

    /// `dt` seconds on: every wave turned, then the surface's heights from them.
    pub fn advance(&mut self) {
        let n = self.w * self.h;
        let (a, b) = (Shared(self.a.as_mut_ptr()), Shared(self.b.as_mut_ptr()));
        let step = &self.step;
        const PART: usize = 8192;
        par::run(n.div_ceil(PART), &|p| {
            let (a, b) = (&a, &b);
            for k in p * PART..((p + 1) * PART).min(n) {
                let s = step[k];
                // SAFETY: each part has its own waves.
                unsafe {
                    let (x, y) = (*a.0.add(k), *b.0.add(k));
                    *a.0.add(k) = s[0] * x + s[1] * y;
                    *b.0.add(k) = s[2] * x + s[3] * y;
                }
            }
        });
        self.height.copy_from_slice(&self.a);
        synth2(&self.cx, &self.cy, &mut self.height);
    }

    /// The waves' energy (in units that suit comparing one moment with another): each
    /// wave's speed squared and its height squared times its rate squared.
    pub fn energy(&self) -> f64 {
        let w = self.w;
        let mut e = 0.0f64;
        for (k, (&a, &b)) in self.a.iter().zip(&self.b).enumerate() {
            // (A wave that doesn't vary one way counts double: its square averages 1/2,
            // not 1/4, over the pond.)
            let weight = if k % w == 0 { 2.0 } else { 1.0 } * if k / w == 0 { 2.0 } else { 1.0 };
            e += weight * (b as f64 * b as f64 + self.rate2[k] as f64 * a as f64 * a as f64);
        }
        e
    }

    /// Flat and still.
    pub fn calm(&mut self) {
        self.a.fill(0.0);
        self.b.fill(0.0);
        self.height.fill(0.0);
    }
}
