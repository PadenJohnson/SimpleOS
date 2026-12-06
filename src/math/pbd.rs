//! Position-based dynamics: things made of particles held together by constraints, moved by
//! guessing where each particle goes and then nudging the guesses until the constraints hold
//! (Müller, Heidelberger, Hennix and Ratcliff, 2007), each constraint as stiff or soft as
//! asked whatever the step (XPBD: Macklin, Müller and Chentanez, 2016), in many small steps
//! with one nudge each, which is steadier and stiffer than few steps with many nudges
//! (Macklin and others, "Small Steps in Physics Simulation", 2019).
//!
//! What it makes: cloth (particles in a grid, each linked to its neighbours, and across the
//! diagonals and one further for stiffness), rope (a chain), jelly (a lattice whose
//! triangles also keep their area, so it squashes and springs back). Links can tear when
//! stretched too far. The liquid in `pbf` is the same idea with a different constraint.

use alloc::vec::Vec;

pub type V3 = [f32; 3];

#[inline]
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn len(a: V3) -> f32 {
    libm::sqrtf(a[0] * a[0] + a[1] * a[1] + a[2] * a[2])
}

/// A link keeping two particles `rest` apart; `soft` is how much it gives (XPBD's
/// compliance: 0 is rigid). Stretched past `tear` times its length (0: never), it breaks.
#[derive(Clone, Copy, Debug)]
pub struct Link {
    pub a: u32,
    pub b: u32,
    pub rest: f32,
    pub soft: f32,
    pub tear: f32,
    pub broken: bool,
}

/// A triangle (in the x-y plane) keeping its area.
#[derive(Clone, Copy, Debug)]
pub struct Area {
    pub a: u32,
    pub b: u32,
    pub c: u32,
    pub rest: f32,
    pub soft: f32,
}

pub struct Body {
    pub p: Vec<V3>,
    pub v: Vec<V3>,
    /// One over each particle's mass (0: held still).
    pub w: Vec<f32>,
    prev: Vec<V3>,
    pub links: Vec<Link>,
    pub areas: Vec<Area>,
    pub gravity: V3,
    /// Speed kept each second (1: none lost to the air).
    pub keep: f32,
}

impl Body {
    pub fn new(gravity: V3) -> Body {
        Body { p: Vec::new(), v: Vec::new(), w: Vec::new(), prev: Vec::new(), links: Vec::new(), areas: Vec::new(), gravity, keep: 0.98 }
    }

    /// A particle at `p` with one over its mass `w`; its number.
    pub fn add(&mut self, p: V3, w: f32) -> u32 {
        self.p.push(p);
        self.prev.push(p);
        self.v.push([0.0; 3]);
        self.w.push(w);
        (self.p.len() - 1) as u32
    }

    /// A link between `a` and `b` as far apart as they are now.
    pub fn link(&mut self, a: u32, b: u32, soft: f32, tear: f32) {
        let rest = len(sub(self.p[a as usize], self.p[b as usize]));
        self.links.push(Link { a, b, rest, soft, tear, broken: false });
    }

    /// Twice the signed area of triangle a, b, c in the x-y plane.
    fn area2(&self, a: u32, b: u32, c: u32) -> f32 {
        let (pa, pb, pc) = (self.p[a as usize], self.p[b as usize], self.p[c as usize]);
        (pb[0] - pa[0]) * (pc[1] - pa[1]) - (pc[0] - pa[0]) * (pb[1] - pa[1])
    }

    /// Triangle a, b, c keeps the area it has now.
    pub fn keep_area(&mut self, a: u32, b: u32, c: u32, soft: f32) {
        let rest = 0.5 * self.area2(a, b, c);
        self.areas.push(Area { a, b, c, rest, soft });
    }

    /// Time moves on `dt`, in `steps` small steps; `bound` keeps each particle where it may
    /// be (the floor, the walls).
    pub fn step(&mut self, dt: f32, steps: usize, bound: &dyn Fn(&mut V3)) {
        let h = dt / steps.max(1) as f32;
        let damp = libm::powf(self.keep, h);
        let g = self.gravity;
        for _ in 0..steps.max(1) {
            for i in 0..self.p.len() {
                self.prev[i] = self.p[i];
                if self.w[i] == 0.0 {
                    continue;
                }
                for k in 0..3 {
                    self.v[i][k] += g[k] * h;
                    self.p[i][k] += self.v[i][k] * h;
                }
            }
            let hh = h * h;
            for l in self.links.iter_mut().filter(|l| !l.broken) {
                let (a, b) = (l.a as usize, l.b as usize);
                let (wa, wb) = (self.w[a], self.w[b]);
                let d = sub(self.p[a], self.p[b]);
                let dist = len(d);
                if l.tear > 0.0 && dist > l.rest * l.tear {
                    l.broken = true;
                    continue;
                }
                let wsum = wa + wb + l.soft / hh;
                if wsum <= 0.0 || dist < 1e-9 {
                    continue;
                }
                let lambda = -(dist - l.rest) / wsum;
                let n = [d[0] / dist, d[1] / dist, d[2] / dist];
                for k in 0..3 {
                    self.p[a][k] += wa * lambda * n[k];
                    self.p[b][k] -= wb * lambda * n[k];
                }
            }
            for t in &self.areas {
                let (a, b, c) = (t.a as usize, t.b as usize, t.c as usize);
                let (pa, pb, pc) = (self.p[a], self.p[b], self.p[c]);
                let cur = 0.5 * ((pb[0] - pa[0]) * (pc[1] - pa[1]) - (pc[0] - pa[0]) * (pb[1] - pa[1]));
                // How the area changes as each corner moves.
                let ga = [0.5 * (pb[1] - pc[1]), 0.5 * (pc[0] - pb[0])];
                let gb = [0.5 * (pc[1] - pa[1]), 0.5 * (pa[0] - pc[0])];
                let gc = [0.5 * (pa[1] - pb[1]), 0.5 * (pb[0] - pa[0])];
                let sq = |g: [f32; 2]| g[0] * g[0] + g[1] * g[1];
                let wsum = self.w[a] * sq(ga) + self.w[b] * sq(gb) + self.w[c] * sq(gc) + t.soft / hh;
                if wsum <= 1e-12 {
                    continue;
                }
                let lambda = -(cur - t.rest) / wsum;
                for (i, g) in [(a, ga), (b, gb), (c, gc)] {
                    self.p[i][0] += self.w[i] * lambda * g[0];
                    self.p[i][1] += self.w[i] * lambda * g[1];
                }
            }
            for i in 0..self.p.len() {
                if self.w[i] > 0.0 {
                    bound(&mut self.p[i]);
                }
                for k in 0..3 {
                    self.v[i][k] = (self.p[i][k] - self.prev[i][k]) / h * damp;
                }
            }
        }
    }

    /// How far each unbroken link is from its length, at most (a part of its length).
    pub fn worst_stretch(&self) -> f32 {
        self.links.iter().filter(|l| !l.broken).map(|l| (len(sub(self.p[l.a as usize], self.p[l.b as usize])) - l.rest).abs() / l.rest.max(1e-9)).fold(0.0, f32::max)
    }

    /// The area all the triangles have now, over what they had (1: kept).
    pub fn area_kept(&self) -> f32 {
        let (mut now, mut was) = (0.0f32, 0.0f32);
        for t in &self.areas {
            now += 0.5 * self.area2(t.a, t.b, t.c);
            was += t.rest;
        }
        if was == 0.0 {
            1.0
        } else {
            now / was
        }
    }
}

/// Cloth: `nx` by `ny` particles `gap` apart from `origin`, along `right` and `down` (unit
/// vectors), linked to their neighbours, across the diagonals (so it doesn't shear) and one
/// further along (so it bends a little stiffly). Returns the first particle's number.
pub fn cloth(b: &mut Body, origin: V3, right: V3, down: V3, nx: usize, ny: usize, gap: f32, soft: f32, tear: f32) -> u32 {
    let first = b.p.len() as u32;
    for j in 0..ny {
        for i in 0..nx {
            let p = [origin[0] + (right[0] * i as f32 + down[0] * j as f32) * gap, origin[1] + (right[1] * i as f32 + down[1] * j as f32) * gap, origin[2] + (right[2] * i as f32 + down[2] * j as f32) * gap];
            b.add(p, 1.0);
        }
    }
    let at = |i: usize, j: usize| first + (j * nx + i) as u32;
    for j in 0..ny {
        for i in 0..nx {
            if i + 1 < nx {
                b.link(at(i, j), at(i + 1, j), soft, tear);
            }
            if j + 1 < ny {
                b.link(at(i, j), at(i, j + 1), soft, tear);
            }
            if i + 1 < nx && j + 1 < ny {
                b.link(at(i, j), at(i + 1, j + 1), soft * 4.0, tear * 1.4);
                b.link(at(i + 1, j), at(i, j + 1), soft * 4.0, tear * 1.4);
            }
            // (These tear too, a little later, else they'd hold a torn cloth together.)
            let bend_tear = if tear > 0.0 { tear * 1.8 } else { 0.0 };
            if i + 2 < nx {
                b.link(at(i, j), at(i + 2, j), soft * 40.0, bend_tear);
            }
            if j + 2 < ny {
                b.link(at(i, j), at(i, j + 2), soft * 40.0, bend_tear);
            }
        }
    }
    first
}
