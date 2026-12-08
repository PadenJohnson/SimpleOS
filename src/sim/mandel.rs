//! The Mandelbrot set (`math::fractal`) as a landscape, to fly into: each point's height is
//! how long it took to escape (on a logarithm's scale, so the slopes stay readable however
//! deep the counts go), the set itself a dark plateau on top, its colour the usual bands;
//! a model of it on a slab, seen from above at a slant and lit from the side, so its
//! filaments stand out as ridges. Click to go in twice as close there, or let it zoom by
//! itself towards a famous spot deep in Seahorse Valley (to where double precision gives
//! out, a ten-trillionth of the width it starts at, and back). While it moves it's worked
//! out at half size; when it stops, at full.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::paint::{mix, rgb};
use super::view;
use super::Scene;
use crate::g3d::math::{self, Mat4, V3};
use crate::g3d::mesh::{Mesh, Vertex};
use crate::g3d::stage::{Look, Stage};
use crate::g3d::Texture;
use crate::math::fractal::{depth_for, row};
use crate::math::par::{run, Shared};

/// The model's size (its width and depth, as the picture's 4 to 3) and its highest point.
const MODEL: (f32, f32) = (4.0, 3.0);
const HIGH: f32 = 0.55;
/// The heights' grid, at full size (half while moving).
const GRID: (usize, usize) = (240, 180);

/// Where zooming by itself heads.
const DEEP: (f64, f64) = (-0.743_643_887_037_151, 0.131_825_904_205_330);
/// The width it starts at, and the narrowest (where double precision runs out).
const WHOLE: f64 = 3.4;
const NARROWEST: f64 = 2e-13;

pub struct MandelScene {
    /// The middle and the width shown; and where it's going to (middle, width).
    pub centre: (f64, f64),
    pub width: f64,
    target: Option<((f64, f64), f64)>,
    by_itself: bool,
    going_in: bool,
    /// The counts last worked out, for (middle, width, size, half size).
    counts: Vec<f32>,
    made: ((f64, f64), f64, usize, usize, bool),
    palette: Vec<u32>,
    pub last_most: u32,
    stage: Stage,
    /// The colours as a picture over the model, and the model's surface.
    colours: Texture,
    land: Mesh,
    sides: Mesh,
    heights: Vec<f32>,
    grid: (usize, usize),
    pictures: u64,
}

impl MandelScene {
    pub fn new() -> MandelScene {
        // A cyclic palette: deep blue, white, gold, brown, back to blue.
        let stops = [rgb(0, 7, 100), rgb(32, 107, 203), rgb(237, 255, 255), rgb(255, 170, 0), rgb(120, 40, 0), rgb(0, 7, 100)];
        let palette: Vec<u32> = (0..1024)
            .map(|i| {
                let t = i as f32 / 1024.0 * 5.0;
                let k = (t as usize).min(4);
                mix(stops[k], stops[k + 1], ((t - k as f32) * 256.0) as u32)
            })
            .collect();
        MandelScene { centre: (-0.6, 0.0), width: WHOLE, target: None, by_itself: false, going_in: true, counts: Vec::new(), made: ((0.0, 0.0), 0.0, 0, 0, false), palette, last_most: 0, stage: Stage::new(), colours: Texture::new(1, 1, vec![0]), land: Mesh::default(), sides: Mesh::default(), heights: Vec::new(), grid: (0, 0), pictures: 0 }
    }

    fn moving(&self) -> bool {
        self.target.is_some() || self.by_itself
    }
}

/// A big number as people say it: 60,000; 3.2 million; 1.5 billion.
pub fn big(x: f64) -> String {
    let x = x.max(1.0);
    if x < 1e6 {
        let n = x as u64;
        if n >= 1000 {
            format!("{},{:03}", n / 1000, n % 1000)
        } else {
            format!("{}", n)
        }
    } else {
        let (v, word) = if x < 1e9 { (x / 1e6, "million") } else if x < 1e12 { (x / 1e9, "billion") } else { (x / 1e12, "trillion") };
        format!("{:.1} {}", v, word)
    }
}

impl MandelScene {
    /// The landscape from the counts: its colours as a picture, and its heights on a grid
    /// (each the average over its patch of the counts' logarithm, the set at the top).
    fn shape(&mut self, cw: usize, ch: usize, half: bool) {
        let pal = &self.palette;
        let counts = &self.counts;
        let colour = |n: f32| if n < 0.0 { rgb(14, 16, 30) } else { pal[((libm::sqrtf(n) * 60.0) as usize) % pal.len()] };
        self.colours = view::picture(cw, ch, &|x, y| colour(counts[y * cw + x]) & 0x00FF_FFFF);
        // How high: the counts' logarithm, from the least seen to near the most (the few
        // points that take longest would flatten the rest).
        let mut logs: Vec<f32> = counts.iter().step_by(37).filter(|&&n| n >= 0.0).map(|&n| libm::logf(1.0 + n)).collect();
        logs.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
        let (low, top) = match logs.len() {
            0 => (0.0, 1.0),
            n => (logs[0], logs[(n * 97 / 100).min(n - 1)].max(logs[0] + 0.5)),
        };
        let (gw, gh) = if half { (GRID.0 / 2, GRID.1 / 2) } else { GRID };
        self.grid = (gw, gh);
        self.heights.resize(gw * gh, 0.0);
        let (bx, by) = (cw / gw, ch / gh);
        for j in 0..gh {
            for i in 0..gw {
                let mut sum = 0.0;
                for y in j * by..(j + 1) * by {
                    for x in i * bx..(i + 1) * bx {
                        let n = counts[y * cw + x];
                        sum += if n < 0.0 { 1.08 } else { ((libm::logf(1.0 + n) - low) / (top - low)).clamp(0.0, 1.0) };
                    }
                }
                self.heights[j * gw + i] = HIGH * sum / (bx * by) as f32;
            }
        }
        (self.land, self.sides) = land(&self.heights, gw, gh);
    }

    /// Where a pixel's line of sight meets the landscape, as a place on the model (0 to 1
    /// across, 0 to 1 from the far edge), by stepping along it until it's under the ground.
    fn ground_at(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let (o, d) = self.stage.ray(x, y);
        if d[2] >= 0.0 || self.heights.is_empty() {
            return None;
        }
        let (gw, gh) = self.grid;
        let height = |p: V3| -> Option<f32> {
            let (u, v) = (p[0] / MODEL.0 + 0.5, 0.5 - p[1] / MODEL.1);
            if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                return None;
            }
            let (i, j) = (((u * (gw - 1) as f32) as usize).min(gw - 1), ((v * (gh - 1) as f32) as usize).min(gh - 1));
            Some(self.heights[j * gw + i])
        };
        // From where it's level with the top to where it's level with the bottom.
        let t0 = (HIGH * 1.1 - o[2]) / d[2];
        let t1 = (0.0 - o[2]) / d[2];
        let steps = 400;
        for k in 0..=steps {
            let t = t0 + (t1 - t0) * k as f32 / steps as f32;
            let p = math::add(o, math::scale(d, t));
            if let Some(hgt) = height(p) {
                if p[2] <= hgt {
                    return Some((p[0] / MODEL.0 + 0.5, 0.5 - p[1] / MODEL.1));
                }
            }
        }
        None
    }
}

/// The landscape's mesh: the heights on a grid over the model, the picture over it; and
/// its sides down to a slab underneath.
fn land(heights: &[f32], gw: usize, gh: usize) -> (Mesh, Mesh) {
    let mut m = Mesh::default();
    let at = |i: usize, j: usize| heights[j.min(gh - 1) * gw + i.min(gw - 1)];
    let place = |i: usize, j: usize| [(i as f32 / (gw - 1) as f32 - 0.5) * MODEL.0, (0.5 - j as f32 / (gh - 1) as f32) * MODEL.1];
    let (sx, sy) = (MODEL.0 / (gw - 1) as f32, MODEL.1 / (gh - 1) as f32);
    for j in 0..gh {
        for i in 0..gw {
            let p = place(i, j);
            // The normal from the slopes each way.
            let dx = (at(i + 1, j) - at(i.saturating_sub(1), j)) / (sx * (if i == 0 || i == gw - 1 { 1.0 } else { 2.0 }));
            let dy = (at(i, j.saturating_sub(1)) - at(i, j + 1)) / (sy * (if j == 0 || j == gh - 1 { 1.0 } else { 2.0 }));
            m.vertices.push(Vertex { pos: [p[0], p[1], at(i, j)], normal: math::normalize([-dx, -dy, 1.0]), uv: [(i as f32 + 0.5) / gw as f32, (j as f32 + 0.5) / gh as f32] });
        }
    }
    for j in 0..gh - 1 {
        for i in 0..gw - 1 {
            let k = (j * gw + i) as u32;
            let g = gw as u32;
            m.indices.extend_from_slice(&[k, k + g, k + 1, k + 1, k + g, k + g + 1]);
        }
    }
    // The sides: down from the edge to the slab's bottom.
    let mut sides = Mesh::default();
    let base = -0.12f32;
    let edge = |m: &mut Mesh, pts: &[(usize, usize)], normal: V3| {
        for w in pts.windows(2) {
            let b = m.vertices.len() as u32;
            for &(i, j) in w {
                let p = place(i, j);
                m.vertices.push(Vertex { pos: [p[0], p[1], at(i, j)], normal, uv: [0.0, 0.0] });
                m.vertices.push(Vertex { pos: [p[0], p[1], base], normal, uv: [0.0, 0.0] });
            }
            m.indices.extend_from_slice(&[b, b + 1, b + 2, b + 2, b + 1, b + 3]);
        }
    };
    let front: Vec<(usize, usize)> = (0..gw).map(|i| (i, gh - 1)).collect();
    let back: Vec<(usize, usize)> = (0..gw).rev().map(|i| (i, 0)).collect();
    let left: Vec<(usize, usize)> = (0..gh).map(|j| (0, j)).collect();
    let right: Vec<(usize, usize)> = (0..gh).rev().map(|j| (gw - 1, j)).collect();
    edge(&mut sides, &front, [0.0, -1.0, 0.0]);
    edge(&mut sides, &back, [0.0, 1.0, 0.0]);
    edge(&mut sides, &left, [-1.0, 0.0, 0.0]);
    edge(&mut sides, &right, [1.0, 0.0, 0.0]);
    (m, sides)
}

impl Default for MandelScene {
    fn default() -> Self {
        Self::new()
    }
}

impl Scene for MandelScene {
    fn step(&mut self, _dt: f32) {
        if self.by_itself {
            // In (or out) by 3% a thirtieth of a second, the middle drifting to the spot.
            let k = if self.going_in { 0.97 } else { 1.0 / 0.94 };
            self.width *= k;
            let pull = 0.06;
            self.centre.0 += (DEEP.0 - self.centre.0) * pull;
            self.centre.1 += (DEEP.1 - self.centre.1) * pull;
            if self.width < NARROWEST {
                self.going_in = false;
            }
            if self.width > WHOLE {
                self.width = WHOLE;
                self.going_in = true;
            }
        } else if let Some((c, wd)) = self.target {
            // A third of the way there each step.
            self.centre.0 += (c.0 - self.centre.0) * 0.33;
            self.centre.1 += (c.1 - self.centre.1) * 0.33;
            self.width *= libm::pow(wd / self.width, 0.33);
            if (self.width / wd - 1.0).abs() < 0.01 {
                self.centre = c;
                self.width = wd;
                self.target = None;
            }
        }
    }

    fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32) {
        let half = self.moving();
        // The counts: as many as the picture has pixels across the model (a 4 by 3 patch
        // of the plane), half as many while moving.
        let (cw, ch) = if half { (512usize, 384usize) } else { (1024, 768) };
        let key = (self.centre, self.width, cw, ch, half);
        if self.made != key {
            self.counts.resize(cw * ch, 0.0);
            let most = depth_for(self.width);
            self.last_most = most;
            let dx = self.width / cw as f64;
            let (cx, cy) = self.centre;
            let o = Shared(self.counts.as_mut_ptr());
            run(ch, &|y| {
                let o = &o;
                // SAFETY: each row writes its own.
                let r = unsafe { core::slice::from_raw_parts_mut(o.0.add(y * cw), cw) };
                row(r, cx - self.width / 2.0, dx, cy + (y as f64 - ch as f64 / 2.0) * dx, most);
            });
            self.made = key;
            self.shape(cw, ch, half);
            self.pictures += 1;
        }
        let st = &mut self.stage;
        // (Still, and smoothed already: shown again as it is.)
        if !half && st.finished(w, h, self.pictures) {
            st.show_into(out, w, h, 0, 0, mark);
            return;
        }
        st.begin(w, h, self.pictures);
        if half {
            st.restless();
        }
        st.look_down([0.0, 0.0, 0.0], MODEL.0 / 2.0, MODEL.1 / 2.0, HIGH, 0.82, 0.7, 0.97);
        st.backdrop(0x10141E, 0x2A2F3C);
        st.put(&self.land, &Mat4::IDENTITY, &Look::with(&self.colours).shiny(0.08));
        st.put(&self.sides, &Mat4::IDENTITY, &Look::plain(0x23262E).shiny(0.1));
        view::finish(st, out, w, h, mark);
    }

    fn press(&mut self, x: f32, y: f32) {
        // Twice as close, where the pointer's line of sight meets the landscape.
        let Some((u, v)) = self.ground_at(x, y) else { return };
        let ratio = MODEL.1 as f64 / MODEL.0 as f64;
        let c = (self.centre.0 + (u as f64 - 0.5) * self.width, self.centre.1 + (v as f64 - 0.5) * self.width * ratio);
        self.by_itself = false;
        self.target = Some((c, (self.width / 2.0).max(NARROWEST)));
    }

    fn drag(&mut self, _a: (f32, f32), _b: (f32, f32), _dt: f32) {}

    fn buttons(&self) -> Vec<(&'static str, bool)> {
        vec![("Zoom by itself", self.by_itself), ("Back out", false)]
    }

    fn button(&mut self, i: usize) {
        if i == 0 {
            self.by_itself = !self.by_itself;
            self.target = None;
        } else {
            self.by_itself = false;
            self.target = Some(((-0.6, 0.0), WHOLE));
        }
    }

    fn hint(&self) -> &'static str {
        "Click to go in twice as close"
    }

    fn figures(&self) -> String {
        format!("{} times as close, up to {} steps a point", big(WHOLE / self.width), self.last_most)
    }
}
