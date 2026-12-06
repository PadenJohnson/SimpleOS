//! Planets in orbit (`math::orbit`): the Sun with the four inner planets and a comet, the
//! three suns chasing round a figure of eight, two suns with a planet going round both.
//! Drag to throw in a new planet (the drag is how fast and which way it goes). Each body
//! leaves a fading trail.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::paint::{mix, rgb, Pic};
use super::Scene;
use crate::math::orbit::{figure_eight, orbit_start, Bodies};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Sun,
    Eight,
    Two,
}

/// Trail points kept for each body.
const TRAIL: usize = 240;

pub struct PlanetScene {
    kind: Kind,
    pub bodies: Bodies,
    /// Each body's colour and drawn size.
    looks: Vec<(u32, f32)>,
    trails: Vec<Vec<(f32, f32)>>,
    /// How much time passes a second, and the view: its middle and how many units across.
    speed: f64,
    across: f64,
    view: (usize, usize),
    stars: Vec<(u16, u16, u8)>,
    thrown: Option<(f32, f32)>,
    aim: Option<(f32, f32)>,
    pub start_energy: f64,
}

impl PlanetScene {
    pub fn new(w: usize, h: usize, seed: u32) -> PlanetScene {
        let mut r = crate::math::seq::Pcg(seed);
        let stars = (0..(w * h / 900).max(50)).map(|_| ((r.next() * w as f32) as u16, (r.next() * h as f32) as u16, (r.next() * 200.0) as u8 + 40)).collect();
        let mut s = PlanetScene { kind: Kind::Sun, bodies: Bodies::new(1.0, 0.0), looks: Vec::new(), trails: Vec::new(), speed: 0.25, across: 4.0, view: (w, h), stars, thrown: None, aim: None, start_energy: 0.0 };
        s.make();
        s
    }

    fn make(&mut self) {
        self.looks.clear();
        let tau = core::f64::consts::TAU;
        match self.kind {
            Kind::Sun => {
                // Years, astronomical units and suns: g is 4π².
                let g = tau * tau;
                let mut b = Bodies::new(g, 0.001);
                b.add([0.0, 0.0], [0.0, 0.0], 1.0);
                self.looks.push((rgb(255, 214, 90), 11.0));
                for (a, e, angle, m, col, size) in [
                    (0.387, 0.206, 0.4, 1.7e-7, rgb(180, 170, 160), 3.0),
                    (0.723, 0.007, 2.1, 2.4e-6, rgb(236, 200, 140), 4.5),
                    (1.0, 0.017, 4.0, 3.0e-6, rgb(80, 140, 240), 5.0),
                    (1.524, 0.093, 5.5, 3.2e-7, rgb(220, 100, 70), 4.0),
                    (1.9, 0.62, 3.3, 1e-10, rgb(200, 240, 255), 2.5),
                ] {
                    let (p, v) = orbit_start(g, 1.0, a, e, angle);
                    b.add(p, v, m);
                    self.looks.push((col, size));
                }
                self.bodies = b;
                self.speed = 0.3;
                self.across = 4.6;
            }
            Kind::Eight => {
                let mut b = Bodies::new(1.0, 0.0);
                let cols = [rgb(255, 120, 90), rgb(120, 220, 140), rgb(110, 160, 255)];
                for (k, (p, v)) in figure_eight().into_iter().enumerate() {
                    b.add(p, v, 1.0);
                    self.looks.push((cols[k], 7.0));
                }
                self.bodies = b;
                self.speed = 1.2;
                self.across = 2.9;
            }
            Kind::Two => {
                // Two suns going round each other, and a planet well out round both.
                let g = tau * tau;
                let mut b = Bodies::new(g, 0.002);
                let (m1, m2, d) = (1.0, 0.6, 0.5);
                let v = libm::sqrt(g * (m1 + m2) / d);
                b.add([-d * m2 / (m1 + m2), 0.0], [0.0, -v * m2 / (m1 + m2)], m1);
                b.add([d * m1 / (m1 + m2), 0.0], [0.0, v * m1 / (m1 + m2)], m2);
                self.looks.push((rgb(255, 210, 120), 9.0));
                self.looks.push((rgb(255, 140, 90), 7.5));
                let (p, vv) = orbit_start(g, m1 + m2, 1.7, 0.05, 1.0);
                b.add(p, vv, 1e-6);
                self.looks.push((rgb(110, 200, 255), 4.5));
                self.bodies = b;
                self.speed = 0.25;
                self.across = 4.6;
            }
        }
        self.bodies.centre();
        self.trails = vec![Vec::new(); self.bodies.p.len()];
        self.start_energy = self.bodies.energy();
    }

    /// Units to pixels, and back.
    fn scale(&self) -> f64 {
        self.view.0.min(self.view.1) as f64 / self.across
    }
    fn to_screen(&self, p: [f64; 2]) -> (f32, f32) {
        let s = self.scale();
        ((self.view.0 as f64 / 2.0 + p[0] * s) as f32, (self.view.1 as f64 / 2.0 + p[1] * s) as f32)
    }
}

impl Scene for PlanetScene {
    fn step(&mut self, dt: f32) {
        // Many little steps: close passes need them.
        let n = 40;
        let h = dt as f64 * self.speed / n as f64;
        for _ in 0..n {
            self.bodies.step(h);
        }
        for i in 0..self.bodies.p.len() {
            let q = self.to_screen(self.bodies.p[i]);
            let t = &mut self.trails[i];
            t.push(q);
            if t.len() > TRAIL {
                t.remove(0);
            }
        }
    }

    fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32) {
        let mut pic = Pic { px: out, w, h };
        pic.fill(rgb(6, 8, 20));
        for &(x, y, b) in &self.stars {
            if (x as usize) < w && (y as usize) < h {
                pic.px[y as usize * w + x as usize] = rgb(b as u32, b as u32, (b as u32 + 30).min(255));
            }
        }
        for (i, t) in self.trails.iter().enumerate() {
            let col = self.looks.get(i).map(|l| l.0).unwrap_or(rgb(200, 200, 200));
            for k in 1..t.len() {
                let fade = (k * 200 / t.len().max(1)) as u32;
                pic.line(t[k - 1].0, t[k - 1].1, t[k].0, t[k].1, 1.5, col, fade);
            }
        }
        for i in 0..self.bodies.p.len() {
            let (x, y) = self.to_screen(self.bodies.p[i]);
            let (col, size) = self.looks.get(i).copied().unwrap_or((rgb(200, 200, 200), 3.0));
            pic.glow(x, y, size * 3.0, col, 110);
            pic.disc(x, y, size, mix(col, rgb(255, 255, 255), 60), 256);
        }
        // The planet being thrown: where from, and which way.
        if let (Some(a), Some(b)) = (self.thrown, self.aim) {
            pic.line(a.0, a.1, b.0, b.1, 2.0, rgb(255, 255, 255), 160);
            pic.disc(a.0, a.1, 4.0, rgb(160, 255, 200), 256);
        }
        for p in pic.px.iter_mut() {
            *p |= mark;
        }
    }

    fn press(&mut self, x: f32, y: f32) {
        self.thrown = Some((x, y));
        self.aim = Some((x, y));
    }

    fn drag(&mut self, _a: (f32, f32), b: (f32, f32), _dt: f32) {
        self.aim = Some(b);
    }

    fn release(&mut self) {
        let (Some(a), Some(b)) = (self.thrown.take(), self.aim.take()) else { return };
        // From where it was pressed, as fast as the drag was long (a drag of the view's
        // width: about the speed of an orbit there).
        let s = self.scale();
        let p = [(a.0 as f64 - self.view.0 as f64 / 2.0) / s, (a.1 as f64 - self.view.1 as f64 / 2.0) / s];
        let total: f64 = self.bodies.m.iter().sum();
        let r = libm::sqrt(p[0] * p[0] + p[1] * p[1]).max(0.1);
        let orbit = libm::sqrt(self.bodies.g * total / r);
        let k = orbit * 3.0 / self.view.0.min(self.view.1) as f64;
        let v = [(b.0 - a.0) as f64 * k, (b.1 - a.1) as f64 * k];
        self.bodies.add(p, v, 1e-9);
        self.looks.push((rgb(160, 255, 200), 3.5));
        self.trails.push(Vec::new());
    }

    fn buttons(&self) -> Vec<(&'static str, bool)> {
        vec![("Sun and planets", self.kind == Kind::Sun), ("Figure of eight", self.kind == Kind::Eight), ("Two suns", self.kind == Kind::Two)]
    }

    fn button(&mut self, i: usize) {
        self.kind = match i {
            0 => Kind::Sun,
            1 => Kind::Eight,
            _ => Kind::Two,
        };
        self.make();
    }

    fn hint(&self) -> &'static str {
        "Drag to throw in a planet"
    }

    fn figures(&self) -> String {
        let drift = ((self.bodies.energy() - self.start_energy) / self.start_energy).abs();
        format!("{} bodies  \u{b7}  their energy kept within {:.0e}", self.bodies.p.len(), drift.max(1e-16))
    }
}
