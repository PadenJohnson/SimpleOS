//! Water in a glass tank: a few thousand drops (`math::pbf`) let go from one side so they
//! rush across and splash up the far wall, poured in from a tap, or sloshed by tipping the
//! tank. Drawn as water rather than drops: each drop spread into a smooth field, and wherever
//! the field is thick enough, water, lighter at its surface and foaming where it's fast.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::paint::{mix, rgb};
use super::Scene;
use crate::math::par::{run, Shared};
use crate::math::pbf::Liquid;

/// The tank, in drop reaches: this wide (its height follows the picture's shape).
const WIDE: f32 = 80.0;
/// Drops at most (pouring stops there).
const MOST: usize = 5200;

pub struct LiquidScene {
    pub water: Liquid,
    /// The picture's size, and how many pixels a reach is.
    view: (usize, usize),
    scale: f32,
    /// The field, a third of the picture's size: how much water (and how fast) is there.
    fw: usize,
    fh: usize,
    field: Vec<f32>,
    fast: Vec<f32>,
    tap: bool,
    slosh: bool,
    time: f32,
}

impl LiquidScene {
    pub fn new(w: usize, h: usize) -> LiquidScene {
        let scale = w.max(1) as f32 / WIDE;
        let high = (h as f32 / scale).max(10.0);
        let (fw, fh) = ((w / 3).max(1), (h / 3).max(1));
        LiquidScene { water: Self::dam(high), view: (w, h), scale, fw, fh, field: vec![0.0; fw * fh], fast: vec![0.0; fw * fh], tap: false, slosh: false, time: 0.0 }
    }

    /// A block of water along the left, ready to be let go.
    fn dam(high: f32) -> Liquid {
        Liquid::new(WIDE, high, (0.5, high * 0.3, WIDE * 0.32, high - 0.5), 0.56)
    }
}

impl Scene for LiquidScene {
    fn step(&mut self, dt: f32) {
        self.time += dt;
        // Tipping the tank: gravity swung a little one way and the other.
        let g = 20.0;
        let tilt = if self.slosh { 0.35 * libm::sinf(self.time * 1.6) } else { 0.0 };
        self.water.gravity = [g * libm::sinf(tilt), g * libm::cosf(tilt)];
        if self.tap && self.water.p.len() < MOST {
            // A stream from the top left, a few drops a step.
            for k in 0..6 {
                let y = 2.0 + k as f32 * 0.5;
                self.water.pour(3.0 + libm::sinf(self.time * 13.0 + k as f32) * 0.2, y, 9.0, 4.0);
            }
        }
        self.water.step(dt, 4);
    }

    fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32) {
        let (fw, fh) = (self.fw, self.fh);
        let s = self.scale / 3.0;
        self.field.fill(0.0);
        self.fast.fill(0.0);
        // Each drop spread over the field (a bump a reach and a half across).
        let reach = 1.0 * s;
        let ri = reach as i32 + 1;
        for (p, v) in self.water.p.iter().zip(&self.water.v) {
            let (cx, cy) = (p[0] * s, p[1] * s);
            let speed = libm::sqrtf(v[0] * v[0] + v[1] * v[1]);
            for gy in (cy as i32 - ri).max(0)..(cy as i32 + ri + 1).min(fh as i32) {
                for gx in (cx as i32 - ri).max(0)..(cx as i32 + ri + 1).min(fw as i32) {
                    let (dx, dy) = ((gx as f32 + 0.5 - cx) / reach, (gy as f32 + 0.5 - cy) / reach);
                    let t = 1.0 - (dx * dx + dy * dy);
                    if t > 0.0 {
                        let k = gy as usize * fw + gx as usize;
                        let wgt = t * t;
                        self.field[k] += wgt;
                        self.fast[k] += wgt * speed;
                    }
                }
            }
        }
        let (field, fast) = (&self.field, &self.fast);
        let o = Shared(out.as_mut_ptr());
        const ROWS: usize = 16;
        run(h.div_ceil(ROWS), &|part| {
            let o = &o;
            for y in part * ROWS..((part + 1) * ROWS).min(h) {
                // The field between its four nearest cells.
                let fy = (y as f32 + 0.5) / 3.0 - 0.5;
                let (y0, ty) = ((fy.max(0.0) as usize).min(fh - 1), (fy - libm::floorf(fy)).clamp(0.0, 1.0));
                let y1 = (y0 + 1).min(fh - 1);
                let back = mix(rgb(226, 236, 244), rgb(186, 204, 222), (y * 256 / h.max(1)) as u32);
                for x in 0..w {
                    let fx = (x as f32 + 0.5) / 3.0 - 0.5;
                    let (x0, tx) = ((fx.max(0.0) as usize).min(fw - 1), (fx - libm::floorf(fx)).clamp(0.0, 1.0));
                    let x1 = (x0 + 1).min(fw - 1);
                    let at = |g: &[f32]| {
                        let a = g[y0 * fw + x0] + (g[y0 * fw + x1] - g[y0 * fw + x0]) * tx;
                        let b = g[y1 * fw + x0] + (g[y1 * fw + x1] - g[y1 * fw + x0]) * tx;
                        a + (b - a) * ty
                    };
                    let f = at(field);
                    let c = if f < 0.35 {
                        back
                    } else {
                        // Deeper blue lower down; a light rim at the surface; foam where fast.
                        let depth = (y * 160 / h.max(1)) as u32;
                        let water = mix(rgb(70, 160, 220), rgb(20, 80, 160), depth);
                        let rim = (((0.9 - f) / 0.55).clamp(0.0, 1.0) * 200.0) as u32;
                        let speed = at(fast) / f.max(1e-3);
                        // (Water here moves 20 to 30 reaches a second: only faster foams.)
                        let foam = ((speed - 25.0) * 8.0).clamp(0.0, 120.0) as u32;
                        let edge = ((f - 0.35) * 2000.0).clamp(0.0, 256.0) as u32;
                        mix(back, mix(mix(water, rgb(190, 228, 250), rim), rgb(248, 252, 255), foam), edge)
                    };
                    // SAFETY: each part writes its own rows.
                    unsafe { *o.0.add(y * w + x) = c | mark };
                }
            }
        });
        // The tank's glass: a frame round the picture.
        for x in 0..w {
            for t in 0..3 {
                out[(h - 1 - t) * w + x] = rgb(120, 136, 150) | mark;
            }
        }
        for y in 0..h {
            for t in 0..3 {
                out[y * w + t] = rgb(120, 136, 150) | mark;
                out[y * w + w - 1 - t] = rgb(120, 136, 150) | mark;
            }
        }
    }

    fn press(&mut self, _x: f32, _y: f32) {}

    fn drag(&mut self, a: (f32, f32), b: (f32, f32), dt: f32) {
        // A hand through the water: drops near it pushed along.
        let s = self.scale;
        let (vx, vy) = ((b.0 - a.0) / s / dt.max(0.01), (b.1 - a.1) / s / dt.max(0.01));
        let (vx, vy) = (vx.clamp(-60.0, 60.0), vy.clamp(-60.0, 60.0));
        self.water.push(b.0 / s, b.1 / s, 4.0, vx * 0.6, vy * 0.6);
    }

    fn buttons(&self) -> Vec<(&'static str, bool)> {
        vec![("Again", false), ("Tap", self.tap), ("Tip the tank", self.slosh)]
    }

    fn button(&mut self, i: usize) {
        match i {
            0 => {
                let (w, h) = self.view;
                *self = LiquidScene::new(w, h);
            }
            1 => self.tap = !self.tap,
            _ => self.slosh = !self.slosh,
        }
    }

    fn hint(&self) -> &'static str {
        "Drag through the water to push it"
    }

    fn figures(&self) -> String {
        format!("{} drops", self.water.p.len())
    }
}
