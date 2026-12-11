//! Water in a narrow glass tank on a table (as a wave flume is: thin enough that the water
//! moves only along and up and down, so a few thousand drops worked out in two dimensions,
//! `math::pbf`, are the whole of it): let go from one side so it rushes across and splashes
//! up the far wall, poured in from a tap, or sloshed by tipping the tank, which tips in
//! front of you as the drops feel gravity swing.
//!
//! Drawn as water rather than drops: each drop spread into a smooth field, and wherever the
//! field is thick enough, water, deeper blue lower down, lighter at its surface and foaming
//! where it's fast, seen through the tank's front glass; the top of the water across the
//! tank's depth as a surface catching the light; the glass itself faintly seen, its edges
//! brighter.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::tank::{self, Tank, CELLS, HIGH, WIDE};
use super::Scene;
use crate::g3d::mesh::Mesh;
use crate::g3d::Texture;
use crate::math::pbf::Liquid;

/// Drops at most (pouring stops there).
const MOST: usize = 5200;

pub struct LiquidScene {
    pub water: Liquid,
    view: (usize, usize),
    fw: usize,
    fh: usize,
    field: Vec<f32>,
    fast: Vec<f32>,
    tap: bool,
    slosh: bool,
    time: f32,
    tilt: f32,
    tank: Tank,
    front: Texture,
}

impl LiquidScene {
    pub fn new(w: usize, h: usize) -> LiquidScene {
        let (fw, fh) = (WIDE as usize * CELLS, HIGH as usize * CELLS);
        LiquidScene {
            water: Liquid::new(WIDE, HIGH, (0.5, HIGH * 0.3, WIDE * 0.32, HIGH - 0.5), 0.56),
            view: (w, h),
            fw,
            fh,
            field: vec![0.0; fw * fh],
            fast: vec![0.0; fw * fh],
            tap: false,
            slosh: false,
            time: 0.0,
            tilt: 0.0,
            tank: Tank::new(),
            front: Texture::new(1, 1, vec![0]),
        }
    }

    /// The field: each drop spread over the cells round it (a bump a reach across).
    fn spread(&mut self) {
        let (fw, fh) = (self.fw, self.fh);
        self.field.fill(0.0);
        self.fast.fill(0.0);
        let s = CELLS as f32;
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
    }

    /// The water's top across the tank: for each column, the highest place with water under
    /// it (a few cells of it: spray doesn't count), smoothed a little.
    fn top_surface(&self) -> Mesh {
        let (fw, fh) = (self.fw, self.fh);
        let mut tops: Vec<Option<f32>> = vec![None; fw];
        for (x, top) in tops.iter_mut().enumerate() {
            let mut run = 0;
            for y in (0..fh).rev() {
                let f = self.field[y * fw + x];
                if f > 0.5 {
                    run += 1;
                } else {
                    if run >= 6 {
                        // Where the field crosses a half between this cell and the one
                        // under it (between their middles), not just at the cells' edge.
                        let under = self.field[(y + 1) * fw + x];
                        let t = ((0.5 - f) / (under - f).max(1e-3)).clamp(0.0, 1.0);
                        *top = Some(y as f32 + 0.5 + t);
                        break;
                    }
                    run = 0;
                }
            }
        }
        tank::surface_mesh(&tops)
    }
}

impl Scene for LiquidScene {
    fn step(&mut self, dt: f32) {
        self.time += dt;
        // Tipping the tank: gravity swung a little one way and the other.
        let g = 20.0;
        self.tilt = if self.slosh { 0.35 * libm::sinf(self.time * 1.6) } else { self.tilt * 0.9 };
        self.water.gravity = [g * libm::sinf(self.tilt), g * libm::cosf(self.tilt)];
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
        self.view = (w, h);
        self.spread();
        // (Water here moves 20 to 30 reaches a second: only faster foams.)
        self.front = tank::front_picture(&self.field, &self.fast, 25.0, 0.03);
        let top = self.top_surface();
        self.tank.draw(out, w, h, mark, self.tilt, self.tap, &self.front, &top);
    }

    fn press(&mut self, _x: f32, _y: f32) {}

    fn drag(&mut self, a: (f32, f32), b: (f32, f32), dt: f32) {
        // A hand through the water: drops near it pushed along. Where the pointer is on the
        // tank's middle (its own frame, untipped), in reaches.
        let inside = |x: f32, y: f32| self.tank.pointer(x, y, self.tilt);
        let (Some(pa), Some(pb)) = (inside(a.0, a.1), inside(b.0, b.1)) else { return };
        let (vx, vy) = ((pb.0 - pa.0) / dt.max(0.01), (pb.1 - pa.1) / dt.max(0.01));
        let (vx, vy) = (vx.clamp(-60.0, 60.0), vy.clamp(-60.0, 60.0));
        self.water.push(pb.0, pb.1, 4.0, vx * 0.6, vy * 0.6);
    }

    fn buttons(&self) -> Vec<(&'static str, bool)> {
        vec![("Again", false), ("Tap", self.tap), ("Tip the tank", self.slosh)]
    }

    fn button(&mut self, i: usize) {
        match i {
            0 => {
                let (w, h) = self.view;
                let (tap, slosh) = (self.tap, self.slosh);
                *self = LiquidScene::new(w, h);
                self.tap = tap;
                self.slosh = slosh;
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
