//! Position-based dynamics: things made of particles held together by constraints, moved by
//! guessing where each particle goes and then nudging the guesses until the constraints hold
//! (Müller, Heidelberger, Hennix and Ratcliff, 2007), each constraint as stiff or soft as
//! asked whatever the step (XPBD: Macklin, Müller and Chentanez, 2016), in many small steps
//! with one nudge each, which is steadier and stiffer than few steps with many nudges
//! (Macklin and others, "Small Steps in Physics Simulation", 2019).
//!
//! What it makes: cloth (particles in a grid, each linked to its neighbours, and across the
//! diagonals and one further for stiffness), rope (a chain), jelly (a lattice whose
//! triangles keep their area, flat, or whose tetrahedra keep their volume, solid, so it
//! squashes and springs back). Links can tear when stretched too far. Where a particle is
//! pushed back out of the floor it grips it (Coulomb's friction as positions: Macklin,
//! Müller, Chentanez and Kim, "Unified Particle Physics for Real-Time Applications", 2014).
//! The liquid in `pbf` is the same idea with a different constraint.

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

/// A tetrahedron keeping its volume.
#[derive(Clone, Copy, Debug)]
pub struct Volume {
    pub a: u32,
    pub b: u32,
    pub c: u32,
    pub d: u32,
    /// Six times its volume as made (what `six_volume` gives).
    pub rest: f32,
    pub soft: f32,
}

#[inline]
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

#[inline]
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub struct Body {
    pub p: Vec<V3>,
    pub v: Vec<V3>,
    /// One over each particle's mass (0: held still).
    pub w: Vec<f32>,
    prev: Vec<V3>,
    pub links: Vec<Link>,
    pub areas: Vec<Area>,
    pub volumes: Vec<Volume>,
    pub gravity: V3,
    /// Speed kept each second (1: none lost to the air).
    pub keep: f32,
    /// How hard a particle grips what `bound` pushed it back from (Coulomb's coefficient: 0
    /// slides freely).
    pub friction: f32,
}

impl Body {
    pub fn new(gravity: V3) -> Body {
        Body { p: Vec::new(), v: Vec::new(), w: Vec::new(), prev: Vec::new(), links: Vec::new(), areas: Vec::new(), volumes: Vec::new(), gravity, keep: 0.98, friction: 0.0 }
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

    /// Six times the volume of tetrahedron a, b, c, d (positive when d is on the side of
    /// a, b, c that they go anticlockwise round).
    pub fn six_volume(&self, a: u32, b: u32, c: u32, d: u32) -> f32 {
        let pa = self.p[a as usize];
        dot(cross(sub(self.p[b as usize], pa), sub(self.p[c as usize], pa)), sub(self.p[d as usize], pa))
    }

    /// Tetrahedron a, b, c, d keeps the volume it has now.
    pub fn keep_volume(&mut self, a: u32, b: u32, c: u32, d: u32, soft: f32) {
        let rest = self.six_volume(a, b, c, d);
        self.volumes.push(Volume { a, b, c, d, rest, soft });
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
            for t in &self.volumes {
                let (a, b, c, d) = (t.a as usize, t.b as usize, t.c as usize, t.d as usize);
                let (pa, pb, pc, pd) = (self.p[a], self.p[b], self.p[c], self.p[d]);
                // How six times the volume changes as each corner moves: each corner's
                // gradient is the opposite face's (doubled) area along its normal.
                let gb = cross(sub(pc, pa), sub(pd, pa));
                let gc = cross(sub(pd, pa), sub(pb, pa));
                let gd = cross(sub(pb, pa), sub(pc, pa));
                let ga = [-(gb[0] + gc[0] + gd[0]), -(gb[1] + gc[1] + gd[1]), -(gb[2] + gc[2] + gd[2])];
                let cur = dot(gd, sub(pd, pa));
                let wsum = self.w[a] * dot(ga, ga) + self.w[b] * dot(gb, gb) + self.w[c] * dot(gc, gc) + self.w[d] * dot(gd, gd) + t.soft / hh;
                if wsum <= 1e-12 {
                    continue;
                }
                let lambda = -(cur - t.rest) / wsum;
                for (i, g) in [(a, ga), (b, gb), (c, gc), (d, gd)] {
                    for k in 0..3 {
                        self.p[i][k] += self.w[i] * lambda * g[k];
                    }
                }
            }
            for i in 0..self.p.len() {
                if self.w[i] > 0.0 {
                    let before = self.p[i];
                    bound(&mut self.p[i]);
                    // Pushed back out: the push's length is how hard it's pressed, and the
                    // sliding it may resist is the friction times that (Coulomb). Less than
                    // that and it holds still along the surface; more and it's slowed.
                    let push = sub(self.p[i], before);
                    let depth = len(push);
                    if self.friction > 0.0 && depth > 1e-9 {
                        let n = [push[0] / depth, push[1] / depth, push[2] / depth];
                        let moved = sub(self.p[i], self.prev[i]);
                        let into = dot(moved, n);
                        let along = [moved[0] - into * n[0], moved[1] - into * n[1], moved[2] - into * n[2]];
                        let slide = len(along);
                        let hold = self.friction * depth;
                        let k = if slide <= hold { 1.0 } else { hold / slide };
                        for d in 0..3 {
                            self.p[i][d] -= along[d] * k;
                        }
                    }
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

    /// The volume all the tetrahedra have now, over what they had (1: kept).
    pub fn volume_kept(&self) -> f32 {
        let (mut now, mut was) = (0.0f32, 0.0f32);
        // (Tetrahedra made turned over count the same: by their size.)
        for t in &self.volumes {
            now += self.six_volume(t.a, t.b, t.c, t.d) * t.rest.signum();
            was += t.rest.abs();
        }
        if was == 0.0 {
            1.0
        } else {
            now / was
        }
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

/// A solid block of jelly: `n` particles each way (x, y, z) `gap` apart from `origin`,
/// linked to their neighbours along the edges and across every face's diagonals (so it
/// doesn't shear), and each little cube between them cut into five tetrahedra that keep
/// their volume (so it bulges when squashed, as jelly does). Neighbouring cubes are cut
/// mirror-wise so their faces' diagonals agree. Returns the first particle's number.
pub fn jelly(b: &mut Body, origin: V3, n: [usize; 3], gap: f32, soft: f32, squash: f32) -> u32 {
    let first = b.p.len() as u32;
    for k in 0..n[2] {
        for j in 0..n[1] {
            for i in 0..n[0] {
                b.add([origin[0] + i as f32 * gap, origin[1] + j as f32 * gap, origin[2] + k as f32 * gap], 1.0);
            }
        }
    }
    let at = |i: usize, j: usize, k: usize| first + ((k * n[1] + j) * n[0] + i) as u32;
    for k in 0..n[2] {
        for j in 0..n[1] {
            for i in 0..n[0] {
                let here = at(i, j, k);
                if i + 1 < n[0] {
                    b.link(here, at(i + 1, j, k), soft, 0.0);
                }
                if j + 1 < n[1] {
                    b.link(here, at(i, j + 1, k), soft, 0.0);
                }
                if k + 1 < n[2] {
                    b.link(here, at(i, j, k + 1), soft, 0.0);
                }
                if i + 1 < n[0] && j + 1 < n[1] {
                    b.link(here, at(i + 1, j + 1, k), soft, 0.0);
                    b.link(at(i + 1, j, k), at(i, j + 1, k), soft, 0.0);
                }
                if i + 1 < n[0] && k + 1 < n[2] {
                    b.link(here, at(i + 1, j, k + 1), soft, 0.0);
                    b.link(at(i + 1, j, k), at(i, j, k + 1), soft, 0.0);
                }
                if j + 1 < n[1] && k + 1 < n[2] {
                    b.link(here, at(i, j + 1, k + 1), soft, 0.0);
                    b.link(at(i, j + 1, k), at(i, j, k + 1), soft, 0.0);
                }
                if i + 1 < n[0] && j + 1 < n[1] && k + 1 < n[2] {
                    // The cube's corners, numbered by which of x, y, z they're along.
                    let c: [u32; 8] = core::array::from_fn(|m| at(i + (m & 1), j + ((m >> 1) & 1), k + ((m >> 2) & 1)));
                    let tets: [[usize; 4]; 5] = if (i + j + k) % 2 == 0 { [[1, 2, 4, 7], [0, 1, 2, 4], [3, 1, 2, 7], [5, 1, 4, 7], [6, 2, 4, 7]] } else { [[0, 3, 5, 6], [1, 0, 3, 5], [2, 0, 3, 6], [4, 0, 5, 6], [7, 3, 5, 6]] };
                    for t in tets {
                        b.keep_volume(c[t[0]], c[t[1]], c[t[2]], c[t[3]], squash);
                    }
                }
            }
        }
    }
    first
}
