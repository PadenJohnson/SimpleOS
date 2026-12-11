//! Water in the glass tank again (`tank.rs`), worked out as its surface instead of as drops:
//! 160 columns, each with a depth and a flow (`math::shallow`), under Earth's gravity. Let
//! go from one side it rushes across the dry floor, climbs the far wall and comes back as a
//! wave; poured in from the tap it rises; tipped, the tank sloshes. Where the water runs up
//! a wall or a front breaks, loose drops fly off and fall back in (`shallow::Spray`): the
//! splashes a surface of one height can't make by itself.
//!
//! The same tank and the same picture as `liquid.rs` (the field over its cells filled from
//! the columns and the drops in flight), so the two can be told apart by how they move, and
//! by the figures: this one takes a few hundred numbers a step where that one takes
//! thousands of drops.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::tank::{self, Tank, CELLS, FH, FW, HIGH, REACH, WIDE};
use super::Scene;
use crate::g3d::Texture;
use crate::math::shallow::{Channel, Drop, Spray};

/// The tank in metres, and a cell of its picture.
const LENGTH: f32 = WIDE * REACH;
const TALL: f32 = HIGH * REACH;
const CELL: f32 = REACH / CELLS as f32;
const COLUMNS: usize = 160;
/// The tap stops when there's this much water (m², seen from the side).
const MOST: f32 = 4.2;
const GRAVITY: f32 = 9.81;

pub struct WaveScene {
    pub water: Channel,
    pub spray: Spray,
    view: (usize, usize),
    field: Vec<f32>,
    fast: Vec<f32>,
    tap: bool,
    slosh: bool,
    time: f32,
    tilt: f32,
    /// Short steps the last frame took.
    steps: usize,
    tank: Tank,
    front: Texture,
}

impl WaveScene {
    pub fn new(w: usize, h: usize) -> WaveScene {
        let mut water = Channel::new(COLUMNS, LENGTH);
        // Held at the left end, as the drops are: let go as the experiment starts.
        water.fill(|x| if x < 1.28 { 1.55 } else { 0.0 });
        water.drag = 0.05;
        water.rough = 0.01;
        WaveScene {
            water,
            spray: Spray::new(0.0012, 500, 7),
            view: (w, h),
            field: vec![0.0; FW * FH],
            fast: vec![0.0; FW * FH],
            tap: false,
            slosh: false,
            time: 0.0,
            tilt: 0.0,
            steps: 0,
            tank: Tank::new(),
            front: Texture::new(1, 1, vec![0]),
        }
    }

    /// The field over the tank's cells: full under each column's surface, thinning out over
    /// its top few centimetres (where the picture draws the lighter rim); and each drop in
    /// flight a small bump.
    fn spread(&mut self) {
        self.field.fill(0.0);
        self.fast.fill(0.0);
        let n = self.water.h.len();
        for gx in 0..FW {
            let x = (gx as f32 + 0.5) * CELL;
            let s = self.water.depth_at(x);
            if s < 0.004 {
                continue;
            }
            // How fast the water moves here, and more where its surface is steep (a front
            // breaking foams).
            let i = self.water.column(x);
            let steep = (self.water.h[(i + 1).min(n - 1)] - self.water.h[i.saturating_sub(1)]).abs() / (2.0 * self.water.dx);
            let speed = self.water.speed(i).abs() + 1.5 * steep.min(2.0);
            // (The lower of the water just either side: above it, this column's water is
            // the bare face of a front.)
            let low = self.water.depth_at((x - 0.06).max(0.0)).min(self.water.depth_at((x + 0.06).min(LENGTH)));
            let first = ((TALL - s - 0.02) / CELL).max(0.0) as usize;
            for gy in first..FH {
                let centre = (FH - gy) as f32 * CELL - CELL * 0.5;
                let f = (0.2 + (s - centre) / 0.06).clamp(0.0, 1.0);
                let k = gy * FW + gx;
                self.field[k] = f;
                // (Foam is at the top of the water, and down the face of a front: none a
                // hand's width under either.)
                let near = (1.0 - (s - centre) / 0.25).clamp(0.0, 1.0).max(((centre - low) / 0.1 + 1.0).clamp(0.0, 1.0));
                self.fast[k] = f * speed * near;
            }
        }
        for d in &self.spray.drops {
            let r = (libm::sqrtf(d.size / core::f32::consts::PI) * 1.6 / CELL).max(2.0);
            let (cx, cy) = (d.p[0] / CELL, (TALL - d.p[1]) / CELL);
            let speed = libm::sqrtf(d.v[0] * d.v[0] + d.v[1] * d.v[1]);
            let ri = r as i32 + 1;
            for gy in (cy as i32 - ri).max(0)..(cy as i32 + ri + 1).min(FH as i32) {
                for gx in (cx as i32 - ri).max(0)..(cx as i32 + ri + 1).min(FW as i32) {
                    let (dx, dy) = ((gx as f32 + 0.5 - cx) / r, (gy as f32 + 0.5 - cy) / r);
                    let t = 1.0 - (dx * dx + dy * dy);
                    if t > 0.0 {
                        let k = gy as usize * FW + gx as usize;
                        let w = t * t;
                        self.field[k] = (self.field[k] + w).min(1.0);
                        self.fast[k] += w * speed;
                    }
                }
            }
        }
    }
}

impl Scene for WaveScene {
    fn step(&mut self, dt: f32) {
        self.time += dt;
        // Tipping the tank: gravity swung a little one way and the other.
        self.tilt = if self.slosh { 0.2 * libm::sinf(self.time * 1.6) } else { self.tilt * 0.9 };
        self.water.gravity = [GRAVITY * libm::sinf(self.tilt), GRAVITY * libm::cosf(self.tilt)];
        if self.tap && self.water.volume() + self.spray.volume() < MOST {
            // A stream from the top left: drops close enough together to be one, which
            // fall into the water. Each step's ten left the tap a tenth of a step apart: each
            // is where, and as fast as, its own fall since then has made it (all at one speed,
            // they stayed in clumps while the gaps between the clumps grew).
            for k in 0..10 {
                let x = 0.15 + libm::sinf(self.time * 13.0 + k as f32 * 1.7) * 0.005;
                let (fall, ago) = (2.0, dt * k as f32 / 10.0);
                self.spray.drops.push(Drop { p: [x, TALL - 0.06 - fall * ago - 0.5 * GRAVITY * ago * ago], v: [0.25, -(fall + GRAVITY * ago)], size: 0.00036 });
            }
        }
        self.steps = self.water.step(dt);
        self.spray.throw(&mut self.water, dt);
        self.spray.step(&mut self.water, dt);
    }

    fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32) {
        self.view = (w, h);
        self.spread();
        // (Water here moves 2 to 4 metres a second: the fastest, and breaking fronts, foam.)
        self.front = tank::front_picture(&self.field, &self.fast, 2.4, 0.3);
        let tops: Vec<Option<f32>> = (0..FW)
            .map(|gx| {
                let s = self.water.depth_at((gx as f32 + 0.5) * CELL);
                (s > 0.01).then(|| (TALL - s) / CELL)
            })
            .collect();
        let top = tank::surface_mesh(&tops);
        self.tank.draw(out, w, h, mark, self.tilt, self.tap, &self.front, &top);
    }

    fn press(&mut self, _x: f32, _y: f32) {}

    fn drag(&mut self, a: (f32, f32), b: (f32, f32), dt: f32) {
        // A hand through the water: what's near it is brought towards the hand's speed
        // along the tank. (Where the pointer is on the tank, in metres.)
        let inside = |x: f32, y: f32| self.tank.pointer(x, y, self.tilt).map(|(px, py)| (px * REACH, (HIGH - py) * REACH));
        let (Some(pa), Some(pb)) = (inside(a.0, a.1), inside(b.0, b.1)) else { return };
        if pb.1 > self.water.depth_at(pb.0.clamp(0.0, LENGTH)) + 0.15 || pb.0 < 0.0 || pb.0 > LENGTH {
            return;
        }
        let vx = ((pb.0 - pa.0) / dt.max(0.01)).clamp(-3.0, 3.0);
        let reach = 0.25;
        let (i0, i1) = (self.water.column(pb.0 - reach), self.water.column(pb.0 + reach));
        for i in i0..=i1 {
            let d = ((i as f32 + 0.5) * self.water.dx - pb.0) / reach;
            let w = (1.0 - d * d).max(0.0) * 0.5;
            self.water.q[i] += (self.water.h[i] * vx - self.water.q[i]) * w;
        }
    }

    fn buttons(&self) -> Vec<(&'static str, bool)> {
        vec![("Again", false), ("Tap", self.tap), ("Tip the tank", self.slosh)]
    }

    fn button(&mut self, i: usize) {
        match i {
            0 => {
                let (w, h) = self.view;
                let (tap, slosh) = (self.tap, self.slosh);
                *self = WaveScene::new(w, h);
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
        format!("{} columns, {} short steps a frame, {} drops of spray", COLUMNS, self.steps, self.spray.drops.len())
    }
}
