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

use super::view::{self, stick};
use super::Scene;
use crate::g3d::math::{self, Mat4};
use crate::g3d::mesh::{Mesh, Vertex};
use crate::g3d::stage::{self, Batch, Look, Stage};
use crate::g3d::Texture;
use crate::math::pbf::Liquid;

/// The tank, in drop reaches: this wide and this high; and how big a reach is (metres).
const WIDE: f32 = 80.0;
const HIGH: f32 = 45.0;
const REACH: f32 = 0.05;
/// The tank's depth front to back (metres), and its glass's thickness.
const DEEP: f32 = 0.42;
/// Drops at most (pouring stops there).
const MOST: usize = 5200;
/// The field's cells a reach.
const CELLS: usize = 3;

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
    stage: Stage,
    wood: Texture,
    front: Texture,
    drum: Mesh,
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
            stage: Stage::new(),
            wood: view::wood(256, 256, 7, 11),
            front: Texture::new(1, 1, vec![0]),
            drum: stage::drum(1.0, 1.0, 1.0, 12),
        }
    }

    /// The tank's place: standing on the table, tipped `tilt` about its bottom middle.
    fn pose(&self) -> Mat4 {
        Mat4::translate([0.0, 0.0, 0.08]).mul(&Mat4::rotate_y(-self.tilt))
    }

    /// A place in the drops' box (x across, y down) in the tank's own frame (metres, its
    /// bottom middle at the origin, z up).
    fn local(x: f32, y: f32) -> (f32, f32) {
        ((x - WIDE / 2.0) * REACH, (HIGH - y) * REACH)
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

    /// The water seen through the front glass, as a picture (see-through where there's
    /// none).
    fn front_picture(&self) -> Texture {
        let (fw, fh) = (self.fw, self.fh);
        let (field, fast) = (&self.field, &self.fast);
        let mut px = vec![0u32; fw * fh];
        for y in 0..fh {
            let depth = y as f32 / fh as f32;
            let water = [70.0 + (20.0 - 70.0) * depth * 0.7, 160.0 + (80.0 - 160.0) * depth * 0.7, 220.0 + (160.0 - 220.0) * depth * 0.7];
            for x in 0..fw {
                let k = y * fw + x;
                let f = field[k];
                if f < 0.2 {
                    continue;
                }
                let rim = ((0.9 - f) / 0.55).clamp(0.0, 1.0) * 0.8;
                let speed = fast[k] / f.max(1e-3);
                // (Water here moves 20 to 30 reaches a second: only faster foams.)
                let foam = ((speed - 25.0) * 0.03).clamp(0.0, 0.5);
                let c: [f32; 3] = core::array::from_fn(|i| {
                    let lit = water[i] + ([190.0, 228.0, 250.0][i] - water[i]) * rim;
                    lit + (250.0 - lit) * foam
                });
                let edge = ((f - 0.2) * 5.0).clamp(0.0, 1.0);
                let a = (edge * 235.0) as u32;
                px[k] = a << 24 | view::rgb_f(c[0], c[1], c[2]);
            }
        }
        Texture::new(fw, fh, px)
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
        let mut m = Mesh::default();
        let mut x = 0;
        while x < fw {
            if tops[x].is_none() {
                x += 1;
                continue;
            }
            // A run of columns with water: a strip across the tank.
            let start = m.vertices.len() as u32;
            let mut count = 0u32;
            while x < fw && tops[x].is_some() {
                let at = |i: usize| tops[i.min(fw - 1)].or(tops[x]).unwrap_or(0.0);
                let y = (at(x.saturating_sub(1)) + 2.0 * at(x) + at(x + 1)) / 4.0;
                let slope = (at(x + 1) - at(x.saturating_sub(1))) / 2.0;
                let (lx, lz) = Self::local((x as f32 + 0.5) / CELLS as f32, y / CELLS as f32);
                let n = math::normalize([slope, 0.0, 1.0]);
                for side in [-1.0f32, 1.0] {
                    m.vertices.push(Vertex { pos: [lx, side * (DEEP / 2.0 - 0.012), lz], normal: n, uv: [0.0, 0.0] });
                }
                count += 1;
                x += 1;
            }
            for k in 0..count.saturating_sub(1) {
                let a = start + 2 * k;
                m.indices.extend_from_slice(&[a, a + 2, a + 1, a + 1, a + 2, a + 3]);
            }
        }
        m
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
        self.front = self.front_picture();
        let top = self.top_surface();
        let pose = self.pose();
        let (tw, th) = (WIDE * REACH, HIGH * REACH);
        let st = &mut self.stage;
        st.begin(w, h, 0);
        st.restless();
        st.camera([0.9, -5.2, 2.6], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], 0.72);
        st.backdrop(0xDDE3EA, 0xF3F1EE);
        st.put(&view::floor(9.0, 5.0, 2.0), &Mat4::IDENTITY, &Look::with(&self.wood).tiled().shiny(0.15));
        st.behind();
        // The tank's frame: its base, and posts and rails along its edges.
        let mut frame = Batch::default();
        frame.add(&stage::block(tw + 0.12, DEEP + 0.12, 0.08, 0.02), &Mat4::translate([0.0, 0.0, -0.08]));
        let (x0, x1, y0, y1) = (-tw / 2.0 - 0.02, tw / 2.0 + 0.02, -DEEP / 2.0 - 0.02, DEEP / 2.0 + 0.02);
        for (a, b) in [([x0, y0, 0.0], [x0, y0, th]), ([x1, y0, 0.0], [x1, y0, th]), ([x0, y1, 0.0], [x0, y1, th]), ([x1, y1, 0.0], [x1, y1, th]), ([x0, y0, th], [x1, y0, th]), ([x0, y1, th], [x1, y1, th]), ([x0, y0, th], [x0, y1, th]), ([x1, y0, th], [x1, y1, th])] {
            frame.add(&self.drum, &stick(a, b, 0.018));
        }
        st.put(&frame.mesh, &pose, &Look::plain(0x9AA4AE).chrome(0.4).shiny(0.6));
        // The tap over the left end.
        if self.tap {
            let mut tap = Batch::default();
            let (sx, sz) = Self::local(3.0, 0.0);
            tap.add(&self.drum, &stick([sx - 0.5, 0.0, sz + 0.35], [sx, 0.0, sz + 0.35], 0.03));
            tap.add(&self.drum, &stick([sx, 0.0, sz + 0.37], [sx, 0.0, sz + 0.18], 0.03));
            st.put(&tap.mesh, &pose, &Look::plain(0xC8CCD4).chrome(0.8).shiny(0.9));
        }
        // The back glass, the water's top, the water through the front, the front glass.
        let pane = |y: f32| -> Mesh {
            let mut m = Mesh::default();
            // (Each faces the camera, which is in front: their insides, for the back one.)
            let n = [0.0, -1.0, 0.0];
            for (x, z, u, v) in [(-tw / 2.0, 0.0, 0.0, 1.0), (tw / 2.0, 0.0, 1.0, 1.0), (tw / 2.0, th, 1.0, 0.0), (-tw / 2.0, th, 0.0, 0.0)] {
                m.vertices.push(Vertex { pos: [x, y, z], normal: n, uv: [u, v] });
            }
            m.indices = vec![0, 1, 2, 0, 2, 3];
            m
        };
        let back = pane(DEEP / 2.0);
        st.put(&back, &pose, &Look::plain(0xD8E8F0).clear(0.12));
        st.put(&pane(DEEP / 2.0 - 0.01), &pose, &Look::with(&self.front).clear(0.55));
        st.put(&top, &pose, &Look::plain(0x5AA0DC).clear(0.8).shiny(0.7));
        st.put(&pane(-DEEP / 2.0 + 0.01), &pose, &Look::with(&self.front).clear(0.9));
        st.put(&pane(-DEEP / 2.0), &pose, &Look::plain(0xE8F4FA).clear(0.08).shiny(0.9));
        // The shadows of the frame on the table.
        let mut placed = frame.mesh.clone();
        for v in placed.vertices.iter_mut() {
            v.pos = pose.point(v.pos);
        }
        st.shadows(&[&placed], 0.0, 0.25);
        view::finish(st, out, w, h, mark);
    }

    fn press(&mut self, _x: f32, _y: f32) {}

    fn drag(&mut self, a: (f32, f32), b: (f32, f32), dt: f32) {
        // A hand through the water: drops near it pushed along. Where the pointer is on the
        // tank's middle (its own frame, untipped), in reaches.
        let inside = |x: f32, y: f32| -> Option<(f32, f32)> {
            let (o, d) = self.stage.ray(x, y);
            if d[1].abs() < 1e-6 {
                return None;
            }
            let t = -o[1] / d[1];
            let p = math::add(o, math::scale(d, t));
            // (Undo the tank's place: up by its stand, tipped back.)
            let (px, pz) = (p[0], p[2] - 0.08);
            let (s, c) = (libm::sinf(self.tilt), libm::cosf(self.tilt));
            let (lx, lz) = (px * c - pz * s, px * s + pz * c);
            Some((lx / REACH + WIDE / 2.0, HIGH - lz / REACH))
        };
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
