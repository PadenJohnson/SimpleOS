//! Cloth, rope and jelly, all particles and links (`math::pbd`):
//!
//! - Cloth: a flag on a pole, in three dimensions, flapping in the wind (each triangle
//!   pushed by the wind as much as it faces it), which you can grab and pull, and tear.
//!   Drawn with its triangles from the back to the front, lit by how they face the light.
//! - Rope: ropes hanging from a beam with weights on their ends, to swing.
//! - Jelly: blocks of jelly that keep their area, dropped on a floor and a slope, to throw
//!   about.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::paint::{mix, rgb, Pic};
use super::Scene;
use crate::math::pbd::{cloth, Body, V3};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Cloth,
    Rope,
    Jelly,
}

/// The flag's size, in particles.
const FX: usize = 30;
const FY: usize = 20;

pub struct ClothScene {
    kind: Kind,
    body: Body,
    view: (usize, usize),
    wind: bool,
    tear: bool,
    /// The particle held, and where the pointer is (in the scene's own units).
    held: Option<usize>,
    hand: V3,
    /// Each jelly's particles (first, across, down) and colour.
    jellies: Vec<(u32, usize, usize, u32)>,
    ropes: Vec<(u32, usize)>,
    time: f32,
    seed: u32,
}

/// The eye: turned this far round the flag, this far in front of its middle.
const TURN: f32 = 0.35;
const EYE: f32 = 5.0;

/// Where a point of the flag shows: (x, y, its depth from the eye).
fn project(p: V3, w: usize, h: usize) -> (f32, f32, f32) {
    let (x, y, z) = (p[0] - 1.4, p[1] - 0.9, p[2]);
    let (s, c) = (libm::sinf(TURN), libm::cosf(TURN));
    let (xr, zr) = (x * c + z * s, -x * s + z * c + EYE);
    let f = w as f32 * 0.8 / zr.max(0.5);
    (w as f32 * 0.5 + xr * f, h as f32 * 0.42 + y * f, zr)
}

/// The other way: the point showing at (sx, sy) at depth `zr` from the eye.
fn unproject(sx: f32, sy: f32, zr: f32, w: usize, h: usize) -> V3 {
    let f = w as f32 * 0.8 / zr.max(0.5);
    let (xr, y) = ((sx - w as f32 * 0.5) / f, (sy - h as f32 * 0.42) / f);
    let (s, c) = (libm::sinf(TURN), libm::cosf(TURN));
    let d = zr - EYE;
    [xr * c - d * s + 1.4, y + 0.9, xr * s + d * c]
}

impl ClothScene {
    pub fn new(w: usize, h: usize, seed: u32) -> ClothScene {
        let mut s = ClothScene { kind: Kind::Cloth, body: Body::new([0.0; 3]), view: (w, h), wind: true, tear: false, held: None, hand: [0.0; 3], jellies: Vec::new(), ropes: Vec::new(), time: 0.0, seed };
        s.make();
        s
    }

    fn make(&mut self) {
        let (w, h) = (self.view.0 as f32, self.view.1 as f32);
        self.held = None;
        self.jellies.clear();
        self.ropes.clear();
        match self.kind {
            Kind::Cloth => {
                // Metres: a flag 2.9 by 1.9, hung on a pole along its left side.
                let mut b = Body::new([0.0, 9.8, 0.0]);
                b.keep = 0.9;
                let first = cloth(&mut b, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], FX, FY, 0.1, 2e-7, if self.tear { 2.2 } else { 0.0 });
                for j in 0..FY {
                    b.w[first as usize + j * FX] = 0.0;
                }
                self.body = b;
            }
            Kind::Rope => {
                // Pixels: five ropes from a beam, each with a weight on its end.
                let mut b = Body::new([0.0, 900.0, 0.0]);
                b.keep = 0.6;
                let n = 5;
                for k in 0..n {
                    let x = w * (k as f32 + 1.0) / (n as f32 + 1.0);
                    let links = 18 + 4 * k;
                    let gap = (h * 0.75) / links as f32;
                    let first = b.add([x, h * 0.08, 0.0], 0.0);
                    let mut last = first;
                    for i in 1..=links {
                        // Started off to one side, so they swing.
                        let p = [x + i as f32 * gap * 0.7, h * 0.08 + i as f32 * gap * 0.7, 0.0];
                        let q = b.add(p, if i == links { 0.1 } else { 1.0 });
                        b.link(last, q, 0.0, 0.0);
                        last = q;
                    }
                    self.ropes.push((first, links + 1));
                }
                self.body = b;
            }
            Kind::Jelly => {
                let mut b = Body::new([0.0, 900.0, 0.0]);
                b.keep = 0.9;
                let colours = [rgb(236, 64, 96), rgb(70, 190, 110), rgb(250, 180, 40), rgb(80, 140, 240)];
                for k in 0..4 {
                    let (nx, ny) = (7usize, 6usize);
                    let gap = (w * 0.02).max(8.0);
                    let x0 = w * (0.15 + 0.2 * k as f32);
                    let y0 = h * (0.05 + 0.08 * (k % 2) as f32);
                    let first = b.p.len() as u32;
                    for y in 0..ny {
                        for x in 0..nx {
                            b.add([x0 + x as f32 * gap, y0 + y as f32 * gap, 0.0], 1.0);
                        }
                    }
                    let soft = 2e-5;
                    for y in 0..ny {
                        for x in 0..nx {
                            let i = first + (y * nx + x) as u32;
                            if x + 1 < nx {
                                b.link(i, i + 1, soft, 0.0);
                            }
                            if y + 1 < ny {
                                b.link(i, i + nx as u32, soft, 0.0);
                            }
                            if x + 1 < nx && y + 1 < ny {
                                b.keep_area(i, i + 1, i + nx as u32 + 1, 0.0);
                                b.keep_area(i, i + nx as u32 + 1, i + nx as u32, 0.0);
                            }
                        }
                    }
                    self.jellies.push((first, nx, ny, colours[k]));
                }
                self.body = b;
            }
        }
    }

    /// The floor and the slope (jelly), or the walls (rope).
    fn bounds(&self) -> impl Fn(&mut V3) {
        let (w, h) = (self.view.0 as f32, self.view.1 as f32);
        let jelly = self.kind == Kind::Jelly;
        move |p: &mut V3| {
            if jelly {
                // A slope down from the left to the middle, then the floor.
                let floor = h - 8.0;
                let slope = floor - (w * 0.45 - p[0]).max(0.0) * 0.45;
                if p[1] > slope {
                    p[1] = slope;
                }
                p[0] = p[0].clamp(4.0, w - 4.0);
            } else {
                p[0] = p[0].clamp(2.0, w - 2.0);
                p[1] = p[1].min(h - 2.0);
            }
        }
    }

    /// The flag's wind: each triangle pushed by the wind as much as it faces it (and the
    /// wind gusting).
    fn blow(&mut self, dt: f32) {
        let t = self.time;
        let gust = 6.0 + 3.0 * libm::sinf(t * 0.7) + 1.5 * libm::sinf(t * 2.3);
        let wind = [gust, 0.0, 0.8 * libm::sinf(t * 1.1)];
        let b = &mut self.body;
        for j in 0..FY - 1 {
            for i in 0..FX - 1 {
                let k = j * FX + i;
                for tri in [[k, k + 1, k + FX], [k + 1, k + FX + 1, k + FX]] {
                    let (a, bb, c) = (b.p[tri[0]], b.p[tri[1]], b.p[tri[2]]);
                    let (e1, e2) = ([bb[0] - a[0], bb[1] - a[1], bb[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
                    let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                    let v = [(b.v[tri[0]][0] + b.v[tri[1]][0] + b.v[tri[2]][0]) / 3.0, (b.v[tri[0]][1] + b.v[tri[1]][1] + b.v[tri[2]][1]) / 3.0, (b.v[tri[0]][2] + b.v[tri[1]][2] + b.v[tri[2]][2]) / 3.0];
                    let rel = [wind[0] - v[0], wind[1] - v[1], wind[2] - v[2]];
                    let push = (n[0] * rel[0] + n[1] * rel[1] + n[2] * rel[2]) * 2.0 * dt;
                    for &q in &tri {
                        if b.w[q] > 0.0 {
                            for d in 0..3 {
                                b.v[q][d] += push * n[d];
                            }
                        }
                    }
                }
            }
        }
    }
}

impl Scene for ClothScene {
    fn step(&mut self, dt: f32) {
        self.time += dt;
        if self.kind == Kind::Cloth && self.wind {
            self.blow(dt);
        }
        if let Some(i) = self.held {
            self.body.p[i] = self.hand;
            self.body.v[i] = [0.0; 3];
        }
        let bounds = self.bounds();
        let steps = if self.kind == Kind::Cloth { 15 } else { 20 };
        self.body.step(dt, steps, &bounds);
    }

    fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32) {
        let mut pic = Pic { px: out, w, h };
        let b = &self.body;
        match self.kind {
            Kind::Cloth => {
                // Sky, and grass.
                for y in 0..h {
                    let c = if y * 10 > h * 8 { mix(rgb(120, 170, 90), rgb(80, 130, 60), ((y * 10 - h * 8) * 128 / h.max(1)) as u32) } else { mix(rgb(150, 196, 236), rgb(214, 232, 246), (y * 256 / h.max(1)) as u32) };
                    pic.px[y * w..(y + 1) * w].fill(c);
                }
                // The pole.
                let (top, bottom) = (project([0.0, -0.1, 0.0], w, h), project([0.0, 5.0, 0.0], w, h));
                pic.line(top.0, top.1, bottom.0, bottom.1, 6.0, rgb(110, 100, 90), 256);
                // Triangles from the back to the front.
                let pr: Vec<(f32, f32, f32)> = b.p.iter().map(|&p| project(p, w, h)).collect();
                let mut tris: Vec<(f32, [usize; 3], u32)> = Vec::with_capacity(2 * FX * FY);
                let broken = |a: usize, c: usize| b.links.iter().any(|l| l.broken && ((l.a as usize == a && l.b as usize == c) || (l.a as usize == c && l.b as usize == a)));
                let any_broken = b.links.iter().any(|l| l.broken);
                for j in 0..FY - 1 {
                    for i in 0..FX - 1 {
                        let k = j * FX + i;
                        // Stripes, like a flag.
                        let band = [rgb(220, 50, 60), rgb(250, 250, 250), rgb(40, 90, 200)][j * 3 / (FY - 1)];
                        for tri in [[k, k + 1, k + FX], [k + 1, k + FX + 1, k + FX]] {
                            if any_broken && (broken(tri[0], tri[1]) || broken(tri[1], tri[2]) || broken(tri[2], tri[0])) {
                                continue;
                            }
                            let z = (pr[tri[0]].2 + pr[tri[1]].2 + pr[tri[2]].2) / 3.0;
                            tris.push((z, tri, band));
                        }
                    }
                }
                tris.sort_by(|a, c| c.0.partial_cmp(&a.0).unwrap_or(core::cmp::Ordering::Equal));
                let light = [0.4f32, -0.5, -0.77];
                for (_, tri, band) in tris {
                    let (a, bb, c) = (b.p[tri[0]], b.p[tri[1]], b.p[tri[2]]);
                    let (e1, e2) = ([bb[0] - a[0], bb[1] - a[1], bb[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
                    let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                    let l = libm::sqrtf(n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).max(1e-9);
                    let lit = ((n[0] * light[0] + n[1] * light[1] + n[2] * light[2]) / l).abs();
                    let shade = (90.0 + 166.0 * lit) as u32;
                    let col = mix(rgb(20, 20, 30), band, shade);
                    pic.tri([(pr[tri[0]].0, pr[tri[0]].1), (pr[tri[1]].0, pr[tri[1]].1), (pr[tri[2]].0, pr[tri[2]].1)], col, 256);
                }
            }
            Kind::Rope => {
                pic.fill(rgb(244, 240, 232));
                pic.line(0.0, h as f32 * 0.08, w as f32, h as f32 * 0.08, 10.0, rgb(120, 86, 56), 256);
                for &(first, n) in &self.ropes {
                    for i in first as usize..first as usize + n - 1 {
                        let (a, c) = (b.p[i], b.p[i + 1]);
                        pic.line(a[0], a[1], c[0], c[1], 4.0, rgb(170, 130, 70), 256);
                    }
                    let end = b.p[first as usize + n - 1];
                    pic.disc(end[0], end[1], 12.0, rgb(70, 76, 90), 256);
                    pic.disc(end[0] - 3.0, end[1] - 3.0, 4.0, rgb(150, 156, 170), 256);
                }
            }
            Kind::Jelly => {
                pic.fill(rgb(240, 244, 248));
                // The slope and the floor.
                let floor = h as f32 - 8.0;
                for x in 0..w {
                    let top = floor - (w as f32 * 0.45 - x as f32).max(0.0) * 0.45;
                    for y in (top.max(0.0) as usize)..h {
                        pic.px[y * w + x] = rgb(170, 176, 186);
                    }
                }
                for &(first, nx, ny, col) in &self.jellies {
                    let at = |x: usize, y: usize| b.p[first as usize + y * nx + x];
                    for y in 0..ny - 1 {
                        for x in 0..nx - 1 {
                            let (p0, p1, p2, p3) = (at(x, y), at(x + 1, y), at(x + 1, y + 1), at(x, y + 1));
                            let shade = mix(col, rgb(255, 255, 255), (40 + 20 * ((x + y) % 2)) as u32);
                            pic.tri([(p0[0], p0[1]), (p1[0], p1[1]), (p2[0], p2[1])], shade, 230);
                            pic.tri([(p0[0], p0[1]), (p2[0], p2[1]), (p3[0], p3[1])], shade, 230);
                        }
                    }
                    // A shine on its top left.
                    let p = at(1, 1);
                    pic.glow(p[0], p[1], 10.0, rgb(255, 255, 255), 160);
                }
            }
        }
        for p in pic.px.iter_mut() {
            *p |= mark;
        }
    }

    fn press(&mut self, x: f32, y: f32) {
        // The nearest particle (on the screen) is held.
        let (w, h) = self.view;
        let mut best = (f32::MAX, None);
        for (i, &p) in self.body.p.iter().enumerate() {
            let (sx, sy) = if self.kind == Kind::Cloth { let q = project(p, w, h); (q.0, q.1) } else { (p[0], p[1]) };
            let d = (sx - x) * (sx - x) + (sy - y) * (sy - y);
            if d < best.0 && self.body.w[i] > 0.0 {
                best = (d, Some(i));
            }
        }
        if best.0 < 60.0 * 60.0 {
            self.held = best.1;
            if let Some(i) = self.held {
                self.hand = self.body.p[i];
            }
        }
    }

    fn drag(&mut self, _a: (f32, f32), b: (f32, f32), _dt: f32) {
        let Some(i) = self.held else { return };
        let (w, h) = self.view;
        if self.kind == Kind::Cloth {
            // Moved at the depth it was grabbed at.
            let zr = project(self.hand, w, h).2;
            self.hand = unproject(b.0, b.1, zr, w, h);
        } else {
            self.hand = [b.0, b.1, 0.0];
        }
        let _ = i;
    }

    fn release(&mut self) {
        self.held = None;
    }

    fn buttons(&self) -> Vec<(&'static str, bool)> {
        let mut v = vec![("Cloth", self.kind == Kind::Cloth), ("Rope", self.kind == Kind::Rope), ("Jelly", self.kind == Kind::Jelly), ("Again", false)];
        if self.kind == Kind::Cloth {
            v.push(("Wind", self.wind));
            v.push(("Tears", self.tear));
        }
        v
    }

    fn button(&mut self, i: usize) {
        match i {
            0 => self.kind = Kind::Cloth,
            1 => self.kind = Kind::Rope,
            2 => self.kind = Kind::Jelly,
            3 => {}
            4 => {
                self.wind = !self.wind;
                return;
            }
            _ => self.tear = !self.tear,
        }
        let _ = self.seed;
        self.make();
    }

    fn hint(&self) -> &'static str {
        match self.kind {
            Kind::Cloth if self.tear => "Grab the flag and pull hard to tear it",
            Kind::Cloth => "Grab the flag and pull it about",
            Kind::Rope => "Grab a rope and swing it",
            Kind::Jelly => "Grab a jelly and throw it",
        }
    }

    fn figures(&self) -> String {
        let links = self.body.links.iter().filter(|l| !l.broken).count();
        format!("{} particles, {} links{}", self.body.p.len(), links, if self.body.areas.is_empty() { String::new() } else { format!(", {} triangles keeping their area", self.body.areas.len()) })
    }
}
