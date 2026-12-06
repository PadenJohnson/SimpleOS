//! Patterns that make themselves, as on animals' coats (Turing, "The Chemical Basis of
//! Morphogenesis", 1952): two chemicals spreading and reacting (Gray and Scott's model). U
//! is fed in everywhere at rate `feed`; V turns U into more V where they meet (U + 2V makes
//! 3V) and is taken away at `feed + kill`; V spreads half as fast as U. Depending on feed and
//! kill alone, V settles into spots, stripes, mazes, coral, or spots that keep splitting.
//!
//! On a grid that wraps round at its edges, the spreading with the nine-point Laplacian
//! (Karl Sims's: sides a fifth, corners a twentieth), four cells at once, rows on every core.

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
