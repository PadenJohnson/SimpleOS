//! Patterns that make themselves, as on animals' coats (Turing, "The Chemical Basis of
//! Morphogenesis", 1952): two chemicals spreading and reacting (Gray and Scott's model). U
//! is fed in everywhere at rate `feed`; V turns U into more V where they meet (U + 2V makes
//! 3V) and is taken away at `feed + kill`; V spreads half as fast as U. Depending on feed and
//! kill alone, V settles into spots, stripes, mazes, coral, or spots that keep splitting.
//!
//! On a grid that wraps round at its edges, the spreading with the nine-point Laplacian
//! (Karl Sims's: sides a fifth, corners a twentieth), four cells at once, rows on every core.
//! Or on a curved surface (`OnSurface`: a ball, an animal), each corner of a mesh a cell,
//! the spreading the surface's own Laplacian (the Laplace–Beltrami operator, by the
//! cotangent formula: Pinkall and Polthier, 1993), so spots stay round however the surface
//! curves.

use alloc::vec;
use alloc::vec::Vec;

use super::f4;
use super::par::{run, Shared};

pub struct GrayScott {
    pub w: usize,
    pub h: usize,
    pub u: Vec<f32>,
    pub v: Vec<f32>,
    u2: Vec<f32>,
    v2: Vec<f32>,
    pub feed: f32,
    pub kill: f32,
}

/// Named kinds: (name, feed, kill).
pub const KINDS: [(&str, f32, f32); 5] = [("Leopard", 0.0367, 0.0649), ("Zebra", 0.025, 0.056), ("Coral", 0.0545, 0.062), ("Maze", 0.029, 0.057), ("Giraffe", 0.039, 0.058)];

impl GrayScott {
    /// `w` (a multiple of 4) by `h`, all U and no V.
    pub fn new(w: usize, h: usize, feed: f32, kill: f32) -> GrayScott {
        let w = w.div_ceil(4) * 4;
        GrayScott { w, h, u: vec![1.0; w * h], v: vec![0.0; w * h], u2: vec![1.0; w * h], v2: vec![0.0; w * h], feed, kill }
    }

    /// Some V in a disc at (x, y).
    pub fn seed(&mut self, x: f32, y: f32, r: f32) {
        let (w, h) = (self.w as i32, self.h as i32);
        let ri = r as i32 + 1;
        for dy in -ri..=ri {
            for dx in -ri..=ri {
                if (dx * dx + dy * dy) as f32 > r * r {
                    continue;
                }
                let (cx, cy) = ((x as i32 + dx).rem_euclid(w), (y as i32 + dy).rem_euclid(h));
                let k = (cy * w + cx) as usize;
                self.u[k] = 0.5;
                self.v[k] = 0.25;
            }
        }
    }

    /// `n` steps of time 1.
    pub fn step(&mut self, n: usize) {
        let (w, h) = (self.w, self.h);
        let (f, kf) = (self.feed, self.feed + self.kill);
        for _ in 0..n {
            {
                let (u, v) = (&self.u, &self.v);
                let (ou, ov) = (Shared(self.u2.as_mut_ptr()), Shared(self.v2.as_mut_ptr()));
                const ROWS: usize = 8;
                run(h.div_ceil(ROWS), &|part| {
                    let (ou, ov) = (&ou, &ov);
                    let (side, corner, centre) = (f4::splat(0.2), f4::splat(0.05), f4::splat(-1.0));
                    let (du, dv) = (f4::splat(1.0), f4::splat(0.5));
                    let (fv, kfv, one) = (f4::splat(f), f4::splat(kf), f4::splat(1.0));
                    let mut row_u = [vec![0.0f32; w + 8], vec![0.0f32; w + 8], vec![0.0f32; w + 8]];
                    let mut row_v = [vec![0.0f32; w + 8], vec![0.0f32; w + 8], vec![0.0f32; w + 8]];
                    for y in part * ROWS..((part + 1) * ROWS).min(h) {
                        // The three rows, each with a cell either side copied from the other
                        // end (the grid wraps), at 4.. so loads of x - 1 and x + 1 fit.
                        for (k, yy) in [(y + h - 1) % h, y, (y + 1) % h].into_iter().enumerate() {
                            for (src, dst) in [(u, &mut row_u[k]), (v, &mut row_v[k])] {
                                let s = &src[yy * w..(yy + 1) * w];
                                dst[4..4 + w].copy_from_slice(s);
                                dst[3] = s[w - 1];
                                dst[4 + w] = s[0];
                            }
                        }
                        for x in (0..w).step_by(4) {
                            let at = 4 + x;
                            let lap = |r: &[Vec<f32>; 3]| {
                                let sides = f4::add(f4::add(f4::load(&r[0], at), f4::load(&r[2], at)), f4::add(f4::load(&r[1], at - 1), f4::load(&r[1], at + 1)));
                                let corners = f4::add(f4::add(f4::load(&r[0], at - 1), f4::load(&r[0], at + 1)), f4::add(f4::load(&r[2], at - 1), f4::load(&r[2], at + 1)));
                                f4::madd(f4::madd(f4::mul(f4::load(&r[1], at), centre), sides, side), corners, corner)
                            };
                            let (cu, cv) = (f4::load(&row_u[1], at), f4::load(&row_v[1], at));
                            let uvv = f4::mul(cu, f4::mul(cv, cv));
                            let nu = f4::add(cu, f4::sub(f4::madd(f4::mul(du, lap(&row_u)), fv, f4::sub(one, cu)), uvv));
                            let nv = f4::add(cv, f4::sub(f4::madd(uvv, dv, lap(&row_v)), f4::mul(kfv, cv)));
                            // SAFETY: each part writes only its own rows.
                            unsafe {
                                *(ou.0.add(y * w + x) as *mut [f32; 4]) = f4::store(nu);
                                *(ov.0.add(y * w + x) as *mut [f32; 4]) = f4::store(nv);
                            }
                        }
                    }
                });
            }
            core::mem::swap(&mut self.u, &mut self.u2);
            core::mem::swap(&mut self.v, &mut self.v2);
        }
    }

    /// How much V there is in all (the pattern's size).
    pub fn total_v(&self) -> f32 {
        self.v.iter().sum()
    }
}

/// Gray and Scott's chemicals on a curved surface: each corner of a mesh is a cell, and how
/// much spreads from one to a neighbour is the cotangent formula's weight, (cot α + cot β)
/// over twice the corner's share of the area (its Voronoi cell), α and β the angles facing
/// the edge between them. The weights are scaled so that on average a corner's add up to 1, as the grid's
/// do: the patterns come out the same size in corners as the grid's are in cells.
pub struct OnSurface {
    pub u: Vec<f32>,
    pub v: Vec<f32>,
    u2: Vec<f32>,
    v2: Vec<f32>,
    /// Each corner's neighbours (from `start[i]` to `start[i + 1]` in `next`) and weights.
    start: Vec<u32>,
    next: Vec<u32>,
    weight: Vec<f32>,
    pub feed: f32,
    pub kill: f32,
}

impl OnSurface {
    pub fn new(points: &[[f32; 3]], triangles: &[u32], feed: f32, kill: f32) -> OnSurface {
        let n = points.len();
        let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        // Each edge's cotangents, and each corner's area: the part of each of its triangles
        // nearer it than the other corners (its Voronoi cell), or for a triangle with an
        // obtuse angle, half the triangle if the angle is this corner's and a quarter if
        // not (Meyer, Desbrun, Schröder and Barr's "mixed" area, 2003: with a plain third of
        // each triangle the result is off by a tenth where the triangles' shapes change).
        let mut edges: alloc::collections::BTreeMap<(u32, u32), f32> = alloc::collections::BTreeMap::new();
        let mut area = vec![0.0f32; n];
        for t in triangles.chunks_exact(3) {
            let p = [points[t[0] as usize], points[t[1] as usize], points[t[2] as usize]];
            let a = area_of(cross(sub(p[1], p[0]), sub(p[2], p[0]))).max(1e-12);
            // Each angle's cotangent (the angle at corner k faces the edge opposite it).
            let cot: [f32; 3] = core::array::from_fn(|k| {
                let (e1, e2) = (sub(p[(k + 1) % 3], p[k]), sub(p[(k + 2) % 3], p[k]));
                dot(e1, e2) / (2.0 * a)
            });
            let obtuse = (0..3).find(|&k| cot[k] < 0.0);
            for k in 0..3 {
                let (i, j, o) = (t[k], t[(k + 1) % 3], (k + 2) % 3);
                *edges.entry((i.min(j), i.max(j))).or_insert(0.0) += cot[o];
                area[i as usize] += match obtuse {
                    None => {
                        // The Voronoi part: an eighth of each of its two edges' squared
                        // lengths times the cotangent of the angle facing that edge.
                        let (j2, l2) = ((k + 1) % 3, (k + 2) % 3);
                        let (eij, eil) = (sub(p[j2], p[k]), sub(p[l2], p[k]));
                        (dot(eij, eij) * cot[l2] + dot(eil, eil) * cot[j2]) / 8.0
                    }
                    Some(ob) if ob == k => a / 2.0,
                    Some(_) => a / 4.0,
                };
            }
        }
        let mut lists: Vec<Vec<(u32, f32)>> = vec![Vec::new(); n];
        for (&(i, j), &cot) in &edges {
            // (A very flat triangle can give a negative weight; spreading backwards isn't
            // spreading, so it's left out.)
            let c = cot.max(0.0);
            lists[i as usize].push((j, c / (2.0 * area[i as usize].max(1e-12))));
            lists[j as usize].push((i, c / (2.0 * area[j as usize].max(1e-12))));
        }
        let mean: f32 = lists.iter().map(|l| l.iter().map(|w| w.1).sum::<f32>()).sum::<f32>() / n.max(1) as f32;
        let scale = if mean > 0.0 { 1.0 / mean } else { 0.0 };
        let (mut start, mut next, mut weight) = (Vec::with_capacity(n + 1), Vec::new(), Vec::new());
        for l in &lists {
            start.push(next.len() as u32);
            // (No corner may give away more than it has in a step.)
            let total: f32 = l.iter().map(|w| w.1 * scale).sum();
            let cap = if total > 1.6 { 1.6 / total } else { 1.0 };
            for &(j, w) in l {
                next.push(j);
                weight.push(w * scale * cap);
            }
        }
        start.push(next.len() as u32);
        OnSurface { u: vec![1.0; n], v: vec![0.0; n], u2: vec![1.0; n], v2: vec![0.0; n], start, next, weight, feed, kill }
    }

    /// Some V at the corners within `r` of `at` (the mesh's own units).
    pub fn seed(&mut self, points: &[[f32; 3]], at: [f32; 3], r: f32) {
        for (i, p) in points.iter().enumerate() {
            let d = [p[0] - at[0], p[1] - at[1], p[2] - at[2]];
            if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= r * r {
                self.u[i] = 0.5;
                self.v[i] = 0.25;
            }
        }
    }

    /// `n` steps of time 1.
    pub fn step(&mut self, n: usize) {
        let cells = self.u.len();
        let (f, kf) = (self.feed, self.feed + self.kill);
        for _ in 0..n {
            {
                let (u, v) = (&self.u, &self.v);
                let (start, next, weight) = (&self.start, &self.next, &self.weight);
                let (ou, ov) = (Shared(self.u2.as_mut_ptr()), Shared(self.v2.as_mut_ptr()));
                const PART: usize = 1024;
                run(cells.div_ceil(PART), &|part| {
                    let (ou, ov) = (&ou, &ov);
                    for i in part * PART..((part + 1) * PART).min(cells) {
                        let (cu, cv) = (u[i], v[i]);
                        let (mut lu, mut lv) = (0.0f32, 0.0f32);
                        for k in start[i] as usize..start[i + 1] as usize {
                            let (j, w) = (next[k] as usize, weight[k]);
                            lu += w * (u[j] - cu);
                            lv += w * (v[j] - cv);
                        }
                        let uvv = cu * cv * cv;
                        // SAFETY: each part writes only its own corners.
                        unsafe {
                            *ou.0.add(i) = cu + lu - uvv + f * (1.0 - cu);
                            *ov.0.add(i) = cv + 0.5 * lv + uvv - kf * cv;
                        }
                    }
                });
            }
            core::mem::swap(&mut self.u, &mut self.u2);
            core::mem::swap(&mut self.v, &mut self.v2);
        }
    }

    pub fn total_v(&self) -> f32 {
        self.v.iter().sum()
    }

    /// The spreading operator applied to `f` (a value at each corner): how much each
    /// corner's value would change in a step of spreading at rate 1.
    pub fn spread(&self, f: &[f32]) -> Vec<f32> {
        (0..f.len()).map(|i| (self.start[i] as usize..self.start[i + 1] as usize).map(|k| self.weight[k] * (f[self.next[k] as usize] - f[i])).sum()).collect()
    }

    /// Each corner's neighbours.
    pub fn neighbours(&self, i: usize) -> &[u32] {
        &self.next[self.start[i] as usize..self.start[i + 1] as usize]
    }
}

fn area_of(c: [f32; 3]) -> f32 {
    0.5 * libm::sqrtf(c[0] * c[0] + c[1] * c[1] + c[2] * c[2])
}
