//! Water in a basin as its surface: the shallow-water equations in both directions over a
//! flat floor. The water is square columns, each keeping how deep it is; between each two
//! neighbours, how fast the water crosses from one to the other. Gravity pushes water from
//! high columns to low ones, and that alone is ripples spreading from a pebble at √(g·depth),
//! a pool sloshing from end to end when it's jolted, waves from a paddle crossing it and
//! coming back off the far wall, and water poured in spreading out and filling it.
//!
//! On a staggered grid (the depths in the columns' middles, the speeds on the faces between
//! them), as Müller's height-field water for games (2008) and Bridson's book have it: each
//! short step, the speeds are carried along with the water (looked up where the water came
//! from: stable at any length of step), then sped up down the slope of the surface, then
//! each face passes the water of the column it comes from (upwind), as much as its speed
//! says, a column never giving more than it has. So no water is ever made or lost (a
//! column's loss is its neighbour's gain, to the last bit), depths never go below zero and
//! a dry floor needs no special case; still water stays still. In as many short steps as
//! the fastest wave needs to cross less than half a column in one.
//!
//! Lengths in metres, x along the basin and y across it; the floor at height 0.

use alloc::vec;
use alloc::vec::Vec;

use super::par::{self, Shared};

/// Thinner than this (metres), a column counts as dry.
const DRY: f32 = 1e-5;
/// The most a wave may cross of a column in a step.
const CFL: f32 = 0.45;

pub struct Basin {
    /// Columns along and across, and each one's width (m).
    pub nx: usize,
    pub ny: usize,
    pub dx: f32,
    /// Each column's depth (m), row by row (x fastest).
    pub h: Vec<f32>,
    /// The water's speed across each face (m/s): `u` between columns along x ((nx + 1) a
    /// row, the walls' faces at the ends kept at 0), `v` between rows (nx a row, ny + 1 rows).
    pub u: Vec<f32>,
    pub v: Vec<f32>,
    /// Gravity (m/s², down), and any push along and across the basin (the basin jolted the
    /// other way: the water lags behind it).
    pub gravity: f32,
    pub push: [f32; 2],
    /// How quickly flow dies away by itself (a second).
    pub drag: f32,
    // (Working copies of the speeds, each column's share it may give this step, and the
    // water crossing each face between rows.)
    u0: Vec<f32>,
    v0: Vec<f32>,
    give: Vec<f32>,
    fv: Vec<f32>,
}

impl Basin {
    /// `nx` by `ny` columns `dx` wide, dry, under Earth's gravity.
    pub fn new(nx: usize, ny: usize, dx: f32) -> Basin {
        let (nx, ny) = (nx.max(2), ny.max(2));
        Basin {
            nx,
            ny,
            dx,
            h: vec![0.0; nx * ny],
            u: vec![0.0; (nx + 1) * ny],
            v: vec![0.0; nx * (ny + 1)],
            gravity: 9.81,
            push: [0.0, 0.0],
            drag: 0.0,
            u0: vec![0.0; (nx + 1) * ny],
            v0: vec![0.0; nx * (ny + 1)],
            give: vec![1.0; nx * ny],
            fv: vec![0.0; nx * (ny + 1)],
        }
    }

    /// Water `depth` deep everywhere, still.
    pub fn fill(&mut self, depth: f32) {
        self.h.fill(depth.max(0.0));
        self.u.fill(0.0);
        self.v.fill(0.0);
    }

    /// All the water (m³).
    pub fn volume(&self) -> f32 {
        // (Added in f64: the last bits of a few thousand columns would otherwise wander.)
        (self.h.iter().map(|&h| h as f64).sum::<f64>() * (self.dx * self.dx) as f64) as f32
    }

    /// The deepest column.
    pub fn deepest(&self) -> f32 {
        self.h.iter().fold(0.0f32, |a, &b| a.max(b))
    }

    #[inline]
    fn hc(&self, i: isize, j: isize) -> f32 {
        let (i, j) = (i.clamp(0, self.nx as isize - 1) as usize, j.clamp(0, self.ny as isize - 1) as usize);
        self.h[j * self.nx + i]
    }

    /// The depth at (x, y), between the columns' middles.
    pub fn depth_at(&self, x: f32, y: f32) -> f32 {
        let (fx, fy) = (x / self.dx - 0.5, y / self.dx - 0.5);
        let (i, j) = (libm::floorf(fx), libm::floorf(fy));
        let (tx, ty) = (fx - i, fy - j);
        let (i, j) = (i as isize, j as isize);
        let a = self.hc(i, j) + (self.hc(i + 1, j) - self.hc(i, j)) * tx;
        let b = self.hc(i, j + 1) + (self.hc(i + 1, j + 1) - self.hc(i, j + 1)) * tx;
        a + (b - a) * ty
    }

    /// The surface's slope at (x, y) (rise along x and along y).
    pub fn slope_at(&self, x: f32, y: f32) -> [f32; 2] {
        let e = self.dx;
        [(self.depth_at(x + e, y) - self.depth_at(x - e, y)) / (2.0 * e), (self.depth_at(x, y + e) - self.depth_at(x, y - e)) / (2.0 * e)]
    }

    /// The water's speed at (x, y) (between the faces).
    pub fn velocity_at(&self, x: f32, y: f32) -> [f32; 2] {
        [Self::sample(&self.u, self.nx + 1, self.ny, x / self.dx, y / self.dx - 0.5), Self::sample(&self.v, self.nx, self.ny + 1, x / self.dx - 0.5, y / self.dx)]
    }

    /// A field `w` by `h` at (fx, fy) in its own cells, between its four nearest.
    #[inline]
    fn sample(f: &[f32], w: usize, h: usize, fx: f32, fy: f32) -> f32 {
        let fx = fx.clamp(0.0, (w - 1) as f32);
        let fy = fy.clamp(0.0, (h - 1) as f32);
        let (i, j) = ((fx as usize).min(w - 2), (fy as usize).min(h - 2));
        let (tx, ty) = (fx - i as f32, fy - j as f32);
        let k = j * w + i;
        let a = f[k] + (f[k + 1] - f[k]) * tx;
        let b = f[k + w] + (f[k + w + 1] - f[k + w]) * tx;
        a + (b - a) * ty
    }

    /// Time moves on `dt` seconds, in as many short steps as it takes; returns how many.
    pub fn step(&mut self, dt: f32) -> usize {
        let mut left = dt;
        let mut steps = 0;
        while left > 1e-7 && steps < 400 {
            let fast = self.u.iter().chain(self.v.iter()).fold(0.0f32, |a, &b| a.max(b.abs()));
            let wave = libm::sqrtf(self.gravity * self.deepest());
            let short = (CFL * self.dx / (wave + fast).max(1e-3)).min(left);
            self.substep(short);
            left -= short;
            steps += 1;
        }
        steps
    }

    fn substep(&mut self, dt: f32) {
        let (nx, ny, dx) = (self.nx, self.ny, self.dx);
        let (g, push) = (self.gravity, self.push);
        let k = dt / dx;
        let keep = 1.0 / (1.0 + self.drag * dt);
        self.u0.copy_from_slice(&self.u);
        self.v0.copy_from_slice(&self.v);
        // (Each row on a core of its own: every row writes only its own faces and columns.)
        let (u0, v0, h) = (&self.u0, &self.v0, &self.h);
        // 1 and 2, the faces between columns. Carried along with the water: each face's speed
        // is what the water had where it came from a step ago. Then sped up down the surface's
        // slope (and by any push), slowed by the drag; none between two dry columns, none
        // through the walls.
        let u = Shared(self.u.as_mut_ptr());
        par::run(ny, &|j| {
            let u = &u;
            for i in 0..=nx {
                let f = j * (nx + 1) + i;
                let s = if i == 0 || i == nx {
                    0.0
                } else {
                    let (a, b) = (h[j * nx + i - 1], h[j * nx + i]);
                    if a <= DRY && b <= DRY {
                        0.0
                    } else {
                        // (The speed across at this face: the four faces of `v` round it.)
                        let vy = 0.25 * (v0[j * nx + i - 1] + v0[j * nx + i] + v0[(j + 1) * nx + i - 1] + v0[(j + 1) * nx + i]);
                        let carried = Self::sample(u0, nx + 1, ny, i as f32 - u0[f] * k, j as f32 - vy * k);
                        (carried - g * k * (b - a) + push[0] * dt) * keep
                    }
                };
                // SAFETY: row j's faces are this part's alone.
                unsafe { *u.0.add(f) = s };
            }
        });
        let v = Shared(self.v.as_mut_ptr());
        par::run(ny + 1, &|j| {
            let v = &v;
            for i in 0..nx {
                let f = j * nx + i;
                let s = if j == 0 || j == ny {
                    0.0
                } else {
                    let (a, b) = (h[(j - 1) * nx + i], h[j * nx + i]);
                    if a <= DRY && b <= DRY {
                        0.0
                    } else {
                        let ux = 0.25 * (u0[(j - 1) * (nx + 1) + i] + u0[(j - 1) * (nx + 1) + i + 1] + u0[j * (nx + 1) + i] + u0[j * (nx + 1) + i + 1]);
                        let carried = Self::sample(v0, nx, ny + 1, i as f32 - ux * k, j as f32 - v0[f] * k);
                        (carried - g * k * (b - a) + push[1] * dt) * keep
                    }
                };
                // SAFETY: as above, row j's faces.
                unsafe { *v.0.add(f) = s };
            }
        });
        // 3. The water moved: each face passes the water of the column it comes from. First,
        // how much of what each column would give it can give (never more than it holds).
        let (u, v) = (&self.u, &self.v);
        let give = Shared(self.give.as_mut_ptr());
        par::run(ny, &|j| {
            let give = &give;
            for i in 0..nx {
                let c = j * nx + i;
                let out = u[j * (nx + 1) + i + 1].max(0.0) + (-u[j * (nx + 1) + i]).max(0.0) + v[(j + 1) * nx + i].max(0.0) + (-v[j * nx + i]).max(0.0);
                let wants = out * k;
                // SAFETY: row j's columns.
                unsafe { *give.0.add(c) = if wants > 1.0 { 1.0 / wants } else { 1.0 } };
            }
        });
        // (The water crossing each face between rows, given by the column it comes from;
        // then each column's change, what one loses the other gaining exactly.)
        let give = &self.give;
        let fv = Shared(self.fv.as_mut_ptr());
        par::run(ny + 1, &|j| {
            let fv = &fv;
            for i in 0..nx {
                let f = j * nx + i;
                let s = v[f];
                let flow = if j == 0 || j == ny {
                    0.0
                } else if s > 0.0 {
                    s * h[(j - 1) * nx + i] * give[(j - 1) * nx + i] * k
                } else {
                    s * h[j * nx + i] * give[j * nx + i] * k
                };
                // SAFETY: row j's faces.
                unsafe { *fv.0.add(f) = flow };
            }
        });
        let fv = &self.fv;
        let hn = Shared(self.h.as_mut_ptr());
        par::run(ny, &|j| {
            let hn = &hn;
            let face = |i: usize| -> f32 {
                // (Along the row: the water crossing face i, given by its upstream column.)
                if i == 0 || i == nx {
                    return 0.0;
                }
                let s = u[j * (nx + 1) + i];
                let (l, r) = (j * nx + i - 1, j * nx + i);
                // SAFETY: reading this row's columns, which only this part writes, before it
                // writes them (each is written after both its faces are read).
                let (hl, hr) = unsafe { (*hn.0.add(l), *hn.0.add(r)) };
                if s > 0.0 { s * hl * give[l] * k } else { s * hr * give[r] * k }
            };
            let mut left = face(0);
            for i in 0..nx {
                let right = face(i + 1);
                let c = j * nx + i;
                let change = left - right + fv[j * nx + i] - fv[(j + 1) * nx + i];
                // SAFETY: column c is in row j, this part's.
                unsafe { *hn.0.add(c) = (*hn.0.add(c) + change).max(0.0) };
                left = right;
            }
        });
    }

    /// `volume` (m³) of water added round (x, y), in a hump `r` across (rain, a pour).
    pub fn add(&mut self, x: f32, y: f32, r: f32, volume: f32) {
        let cells = self.around(x, y, r);
        let total: f32 = cells.iter().map(|c| c.1).sum();
        if total <= 0.0 {
            return;
        }
        let per = volume / (total * self.dx * self.dx);
        for (c, w) in cells {
            self.h[c] += per * w;
        }
    }

    /// Something dropped in at (x, y): the water pushed down `depth` there and out round it
    /// (`r` across), none made or lost: a ring of waves spreads.
    pub fn splash(&mut self, x: f32, y: f32, r: f32, depth: f32) {
        let inner = self.around(x, y, r);
        let outer = self.around(x, y, r * 2.2);
        let a: f32 = inner.iter().map(|c| c.1).sum();
        let b: f32 = outer.iter().map(|c| c.1).sum();
        if a <= 0.0 || b <= 0.0 {
            return;
        }
        // (Taken from the middle, as much as is there, and the same put back round it.)
        let mut taken = 0.0;
        for &(c, w) in &inner {
            let d = (depth * w).min(self.h[c]);
            self.h[c] -= d;
            taken += d;
        }
        for &(c, w) in &outer {
            self.h[c] += taken * w / b;
        }
    }

    /// A hand drawn through the water at (x, y), `r` across, moving at `vel`: the water
    /// near it takes on its speed (fully where it's most, `share` of the way).
    pub fn stir(&mut self, x: f32, y: f32, r: f32, vel: [f32; 2], share: f32) {
        let (nx, ny, dx) = (self.nx, self.ny, self.dx);
        let reach = (2.0 * r / dx) as isize + 1;
        let (ci, cj) = ((x / dx) as isize, (y / dx) as isize);
        for j in (cj - reach).max(0)..(cj + reach + 1).min(ny as isize) {
            for i in (ci - reach).max(1)..(ci + reach + 1).min(nx as isize) {
                let (fx, fy) = (i as f32 * dx - x, (j as f32 + 0.5) * dx - y);
                let w = share * libm::expf(-(fx * fx + fy * fy) / (r * r));
                let f = j as usize * (nx + 1) + i as usize;
                self.u[f] += (vel[0] - self.u[f]) * w;
            }
        }
        for j in (cj - reach).max(1)..(cj + reach + 1).min(ny as isize) {
            for i in (ci - reach).max(0)..(ci + reach + 1).min(nx as isize) {
                let (fx, fy) = ((i as f32 + 0.5) * dx - x, j as f32 * dx - y);
                let w = share * libm::expf(-(fx * fx + fy * fy) / (r * r));
                let f = j as usize * nx + i as usize;
                self.v[f] += (vel[1] - self.v[f]) * w;
            }
        }
    }

    /// The columns round (x, y) and how much each counts (a bell `r` across).
    fn around(&self, x: f32, y: f32, r: f32) -> Vec<(usize, f32)> {
        let dx = self.dx;
        let reach = (2.0 * r / dx) as isize + 1;
        let (ci, cj) = ((x / dx) as isize, (y / dx) as isize);
        let mut v = Vec::new();
        for j in (cj - reach).max(0)..(cj + reach + 1).min(self.ny as isize) {
            for i in (ci - reach).max(0)..(ci + reach + 1).min(self.nx as isize) {
                let (fx, fy) = ((i as f32 + 0.5) * dx - x, (j as f32 + 0.5) * dx - y);
                let w = libm::expf(-(fx * fx + fy * fy) / (r * r));
                if w > 1e-4 {
                    v.push((j as usize * self.nx + i as usize, w));
                }
            }
        }
        v
    }
}
