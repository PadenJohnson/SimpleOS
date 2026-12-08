//! Planets in orbit (`math::orbit`), in space: the Sun with the four inner planets, each
//! orbit tipped out of the Earth's as the real ones are (Mercury's by 7 degrees), and a
//! comet steeply tipped, its tail streaming away from the Sun; three suns chasing round a
//! figure of eight; two suns with a planet going round both. Drag on the plane to throw in
//! a new planet (the drag is how fast and which way it goes). Each body leaves a fading
//! trail; the view turns slowly round.
//!
//! Drawn on the 3D stage: each planet a globe lit from the side its sun is on (the light
//! worked out afresh for each), the suns shining by themselves with a glow round them, the
//! trails and glows added to the light behind them.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::view::{self, glow, halo, layered, noise, ribbon, rgb_f};
use super::Scene;
use crate::g3d::math::{self, Mat4, V3};
use crate::g3d::mesh::Mesh;
use crate::g3d::stage::{Look, Stage};
use crate::g3d::Texture;
use crate::math::orbit::{figure_eight, orbit_start, tilted, Bodies};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Sun,
    Eight,
    Two,
}

/// Trail points kept for each body.
const TRAIL: usize = 240;

/// What a body looks like: its surface, how big it's drawn, its trail's colour, and
/// whether it shines by itself.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Skin {
    Sun,
    Ember,
    Mercury,
    Venus,
    Earth,
    Mars,
    Comet,
    Thrown,
}

pub struct PlanetScene {
    kind: Kind,
    pub bodies: Bodies,
    looks: Vec<(Skin, f32, u32)>,
    trails: Vec<Vec<V3>>,
    /// How much time passes a second, and how far across the view is.
    speed: f64,
    across: f32,
    stage: Stage,
    stars: Vec<(V3, u8)>,
    skins: Vec<(Skin, Texture)>,
    ball: Mesh,
    /// Where a throw started on the plane, and where the pointer is now.
    thrown: Option<V3>,
    aim: Option<V3>,
    time: f32,
    pub start_energy: f64,
}

impl PlanetScene {
    pub fn new(_w: usize, _h: usize, seed: u32) -> PlanetScene {
        let mut r = crate::math::seq::Pcg(seed | 1);
        let stars = view::sphere_points(1400)
            .into_iter()
            .map(|_| {
                // (Each in a random direction: points spread evenly would look like a net.)
                let z = 2.0 * r.next() - 1.0;
                let a = r.next() * core::f32::consts::TAU;
                let s = libm::sqrtf(1.0 - z * z);
                ([s * libm::cosf(a), s * libm::sinf(a), z], (70.0 + 185.0 * r.next() * r.next()) as u8)
            })
            .collect();
        let skins = [Skin::Sun, Skin::Ember, Skin::Mercury, Skin::Venus, Skin::Earth, Skin::Mars, Skin::Comet, Skin::Thrown].into_iter().map(|k| (k, skin(k, seed))).collect();
        let mut s = PlanetScene {
            kind: Kind::Sun,
            bodies: Bodies::new(1.0, 0.0),
            looks: Vec::new(),
            trails: Vec::new(),
            speed: 0.25,
            across: 4.6,
            stage: Stage::new(),
            stars,
            skins,
            ball: Mesh::sphere(16, 28),
            thrown: None,
            aim: None,
            time: 0.0,
            start_energy: 0.0,
        };
        s.make();
        s
    }

    fn make(&mut self) {
        self.looks.clear();
        let tau = core::f64::consts::TAU;
        let deg = core::f64::consts::PI / 180.0;
        match self.kind {
            Kind::Sun => {
                // Years, astronomical units and suns: g is 4π². Each orbit: its size,
                // eccentricity, where it starts, its tilt and where it crosses the plane.
                let g = tau * tau;
                let mut b = Bodies::new(g, 0.001);
                b.add([0.0; 3], [0.0; 3], 1.0);
                self.looks.push((Skin::Sun, 0.19, 0xFFD45A));
                for (a, e, angle, tilt, node, m, skin, size, trail) in [
                    (0.387, 0.206, 0.4, 7.0, 48.3, 1.7e-7, Skin::Mercury, 0.065, 0xB4AAA0),
                    (0.723, 0.007, 2.1, 3.4, 76.7, 2.4e-6, Skin::Venus, 0.1, 0xECC88C),
                    (1.0, 0.017, 4.0, 0.0, 0.0, 3.0e-6, Skin::Earth, 0.105, 0x508CF0),
                    (1.524, 0.093, 5.5, 1.85, 49.6, 3.2e-7, Skin::Mars, 0.08, 0xDC6446),
                    (1.9, 0.62, 3.3, 25.0, 120.0, 1e-10, Skin::Comet, 0.045, 0xC8F0FF),
                ] {
                    let (p, v) = tilted(orbit_start(g, 1.0, a, e, angle), tilt * deg, node * deg);
                    b.add(p, v, m);
                    self.looks.push((skin, size, trail));
                }
                self.bodies = b;
                self.speed = 0.3;
                self.across = 4.0;
            }
            Kind::Eight => {
                let mut b = Bodies::new(1.0, 0.0);
                let colours = [0xFF785A, 0x78DC8C, 0x6EA0FF];
                for (k, (p, v)) in figure_eight().into_iter().enumerate() {
                    b.add(p, v, 1.0);
                    self.looks.push((Skin::Ember, 0.11, colours[k]));
                }
                self.bodies = b;
                self.speed = 1.2;
                self.across = 2.9;
            }
            Kind::Two => {
                // Two suns going round each other, and a planet well out round both, its
                // orbit a little tipped.
                let g = tau * tau;
                let mut b = Bodies::new(g, 0.002);
                let (m1, m2, d) = (1.0, 0.6, 0.5);
                let v = libm::sqrt(g * (m1 + m2) / d);
                b.add([-d * m2 / (m1 + m2), 0.0, 0.0], [0.0, -v * m2 / (m1 + m2), 0.0], m1);
                b.add([d * m1 / (m1 + m2), 0.0, 0.0], [0.0, v * m1 / (m1 + m2), 0.0], m2);
                self.looks.push((Skin::Sun, 0.13, 0xFFD278));
                self.looks.push((Skin::Ember, 0.1, 0xFF8C5A));
                let (p, vv) = tilted(orbit_start(g, m1 + m2, 1.7, 0.05, 1.0), 12.0 * deg, 0.5);
                b.add(p, vv, 1e-6);
                self.looks.push((Skin::Earth, 0.07, 0x6EC8FF));
                self.bodies = b;
                self.speed = 0.25;
                self.across = 4.6;
            }
        }
        self.bodies.centre();
        self.trails = vec![Vec::new(); self.bodies.p.len()];
        self.start_energy = self.bodies.energy();
    }

    fn place(&self, i: usize) -> V3 {
        let p = self.bodies.p[i];
        [p[0] as f32, p[1] as f32, p[2] as f32]
    }

    /// The suns: those that shine by themselves.
    fn suns(&self) -> Vec<usize> {
        (0..self.looks.len()).filter(|&i| matches!(self.looks[i].0, Skin::Sun | Skin::Ember)).collect()
    }

}

/// A body's surface as a picture round it (longitude across, latitude down).
fn skin(k: Skin, seed: u32) -> Texture {
    let (w, h) = (256usize, 128usize);
    view::picture(w, h, &move |x, y| {
        let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
        // (Noise round the globe's middle, so the picture's two ends meet.)
        let a = u * core::f32::consts::TAU;
        let (cx, cy) = (libm::cosf(a) * 2.0 + 3.0, libm::sinf(a) * 2.0 + 3.0);
        let n = |s: f32, k: u32| (layered(cx * s, cy * s + v * 4.0 * s, seed ^ k, 4) + layered(cy * s + 7.0, v * 4.0 * s, seed ^ k ^ 0x55, 3)) * 0.5;
        let lat = (v - 0.5).abs() * 2.0;
        match k {
            Skin::Sun | Skin::Ember => {
                let g = n(3.0, 1) * 0.6 + noise(u * 90.0, v * 45.0, seed) * 0.4;
                rgb_f(255.0, 190.0 + 60.0 * g, 90.0 + 90.0 * g)
            }
            Skin::Mercury => {
                let g = 110.0 + 90.0 * n(2.0, 2);
                let crater = noise(u * 40.0, v * 20.0, seed ^ 9);
                let g = if crater > 0.78 { g * 0.75 } else if crater > 0.72 { g * 1.12 } else { g };
                rgb_f(g, g * 0.96, g * 0.92)
            }
            Skin::Venus => {
                let band = libm::sinf(v * 18.0 + n(1.5, 3) * 6.0) * 0.5 + 0.5;
                rgb_f(222.0 + 20.0 * band, 196.0 + 26.0 * band, 140.0 + 30.0 * band)
            }
            Skin::Earth => {
                let land = n(1.6, 4);
                let cloud = n(2.6, 5);
                let mut c = if land > 0.55 { [70.0 + 120.0 * (land - 0.55), 120.0 - 40.0 * (land - 0.55), 60.0] } else { [24.0, 70.0 + 60.0 * land, 160.0 + 40.0 * land] };
                if lat > 0.86 {
                    c = [236.0, 240.0, 245.0];
                }
                let white = ((cloud - 0.58) * 3.0).clamp(0.0, 0.85);
                rgb_f(c[0] + (245.0 - c[0]) * white, c[1] + (248.0 - c[1]) * white, c[2] + (250.0 - c[2]) * white)
            }
            Skin::Mars => {
                let g = n(2.0, 6);
                let c = if lat > 0.9 { [238.0, 232.0, 226.0] } else { [190.0 + 40.0 * g, 92.0 + 30.0 * g, 60.0 + 16.0 * g] };
                rgb_f(c[0], c[1], c[2])
            }
            Skin::Comet => {
                let g = 150.0 + 70.0 * n(3.0, 7);
                rgb_f(g, g, g * 1.04)
            }
            Skin::Thrown => {
                let band = libm::sinf(v * 12.0 + n(1.2, 8) * 5.0) * 0.5 + 0.5;
                rgb_f(120.0 + 60.0 * band, 210.0 + 30.0 * band, 190.0 + 30.0 * band)
            }
        }
    })
}

impl Scene for PlanetScene {
    fn step(&mut self, dt: f32) {
        self.time += dt;
        // Many little steps: close passes need them.
        let n = 40;
        let h = dt as f64 * self.speed / n as f64;
        for _ in 0..n {
            self.bodies.step(h);
        }
        for i in 0..self.bodies.p.len() {
            let q = self.place(i);
            let t = &mut self.trails[i];
            t.push(q);
            if t.len() > TRAIL {
                t.remove(0);
            }
        }
    }

    fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32) {
        // The camera, turning slowly round, a little above the plane.
        let turn = 0.6 + self.time * 0.04;
        let fovy = 0.7f32;
        let dist = self.across * 0.5 / libm::tanf(fovy / 2.0) * 1.15;
        let (up, out_) = (libm::sinf(0.5), libm::cosf(0.5));
        let eye = [dist * out_ * libm::cosf(turn - 1.57), dist * out_ * libm::sinf(turn - 1.57), dist * up];
        let places: Vec<V3> = (0..self.bodies.p.len()).map(|i| self.place(i)).collect();
        let suns = self.suns();
        let st = &mut self.stage;
        st.begin(w, h, self.time.to_bits() as u64);
        st.camera(eye, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], fovy);
        st.backdrop(0x04060E, 0x0A0E1E);
        // The stars, far off in every direction.
        let px = st.pixels_mut().as_mut_ptr();
        for &(d, b) in &self.stars {
            if let Some((x, y)) = st.spot(math::add(eye, math::scale(d, 1000.0))) {
                let (x, y) = (x as i64, y as i64);
                if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
                    let b = b as u32;
                    // SAFETY: inside the picture, which is w by h.
                    unsafe { *px.add(y as usize * w + x as usize) = 0xFF00_0000 | b << 16 | b << 8 | (b + 30).min(255) };
                }
            }
        }
        // The globes.
        for (i, &p) in places.iter().enumerate() {
            let (skin, size, _) = self.looks.get(i).copied().unwrap_or((Skin::Thrown, 0.05, 0xA0FFC8));
            let spin = self.time * (0.3 + 0.1 * i as f32);
            let model = Mat4::translate(p).mul(&Mat4::rotate_z(spin)).mul(&Mat4::rotate_x(core::f32::consts::FRAC_PI_2)).mul(&Mat4::scale([size, size, size]));
            let tex = &self.skins.iter().find(|s| s.0 == skin).unwrap_or(&self.skins[0]).1;
            if matches!(skin, Skin::Sun | Skin::Ember) {
                let tint = self.looks[i].2;
                let colour = if skin == Skin::Sun { 0xFFFFFF } else { tint };
                let mut look = Look::with(tex).glowing(1.0);
                look.colour = colour;
                st.put(&self.ball, &model, &look);
            } else {
                // Lit from its suns: the light from the nearest (or the sum of all, each by
                // how near it is, one over the distance squared).
                let mut light = [0.0f32; 3];
                for &s in &suns {
                    let d = math::sub(places[s], p);
                    let r2 = math::dot(d, d).max(1e-6);
                    light = math::add(light, math::scale(d, 1.0 / (r2 * libm::sqrtf(r2))));
                }
                st.light = if math::length(light) > 0.0 { math::normalize(light) } else { [0.0, 0.0, 1.0] };
                let mut look = Look::with(tex).shiny(0.08);
                look.ambient = 0.05;
                st.put(&self.ball, &model, &look);
            }
        }
        st.light = math::normalize([-0.35, -0.45, 0.82]);
        // What glows: the suns' halos, the trails, the comet's tail, the throw.
        let (mut gv, mut gi) = (Vec::new(), Vec::new());
        for &s in &suns {
            let (_, size, tint) = self.looks[s];
            let c = [((tint >> 16) & 255) as f32 / 255.0, ((tint >> 8) & 255) as f32 / 255.0, (tint & 255) as f32 / 255.0];
            halo(&mut gv, &mut gi, st, places[s], size * 4.5, [c[0] * 0.55, c[1] * 0.5, c[2] * 0.4]);
        }
        let width = dist * 0.004;
        for (i, t) in self.trails.iter().enumerate() {
            let tint = self.looks.get(i).map(|l| l.2).unwrap_or(0xA0FFC8);
            let c = [((tint >> 16) & 255) as f32 / 255.0, ((tint >> 8) & 255) as f32 / 255.0, (tint & 255) as f32 / 255.0];
            let n = t.len().max(1) as f32;
            let pts: Vec<(V3, [f32; 3])> = t.iter().enumerate().map(|(k, &p)| {
                let f = 0.7 * k as f32 / n;
                (p, [c[0] * f, c[1] * f, c[2] * f])
            }).collect();
            ribbon(&mut gv, &mut gi, st, &pts, width);
        }
        if self.kind == Kind::Sun && self.bodies.p.len() > 5 {
            // The comet's tail: straight away from the Sun, longer the nearer it is.
            let (sun, comet) = (places[0], places[5]);
            let away = math::sub(comet, sun);
            let r = math::length(away).max(0.05);
            let dir = math::scale(away, 1.0 / r);
            let long = (0.5 / r).clamp(0.08, 0.9);
            let pts: Vec<(V3, [f32; 3])> = (0..10).map(|k| {
                let f = k as f32 / 9.0;
                let fade = (1.0 - f) * (1.0 - f) * 0.9;
                (math::add(comet, math::scale(dir, long * f)), [0.6 * fade, 0.8 * fade, fade])
            }).collect();
            ribbon(&mut gv, &mut gi, st, &pts, width * 6.0);
            halo(&mut gv, &mut gi, st, comet, 0.1, [0.3, 0.4, 0.5]);
        }
        if let (Some(a), Some(b)) = (self.thrown, self.aim) {
            ribbon(&mut gv, &mut gi, st, &[(a, [0.5, 0.9, 0.7]), (b, [0.5, 0.9, 0.7])], width * 2.0);
            halo(&mut gv, &mut gi, st, a, 0.12, [0.4, 0.9, 0.6]);
        }
        glow(st, &gv, &gi);
        view::finish(st, out, w, h, mark);
    }

    fn press(&mut self, x: f32, y: f32) {
        self.thrown = self.stage.on_table(x, y, 0.0).filter(|p| math::length(*p) < self.across * 2.0);
        self.aim = self.thrown;
    }

    fn drag(&mut self, _a: (f32, f32), b: (f32, f32), _dt: f32) {
        if self.thrown.is_some() {
            if let Some(p) = self.stage.on_table(b.0, b.1, 0.0) {
                self.aim = Some(p);
            }
        }
    }

    fn release(&mut self) {
        let (Some(a), Some(b)) = (self.thrown.take(), self.aim.take()) else { return };
        // From where it was pressed, as fast as the drag was long (a drag of a third of
        // the view: about the speed of an orbit there).
        let p = [a[0] as f64, a[1] as f64, 0.0];
        let total: f64 = self.bodies.m.iter().sum();
        let r = libm::sqrt(p[0] * p[0] + p[1] * p[1]).max(0.1);
        let orbit = libm::sqrt(self.bodies.g * total / r);
        let k = orbit / (self.across as f64 / 3.0);
        let v = [(b[0] - a[0]) as f64 * k, (b[1] - a[1]) as f64 * k, 0.0];
        self.bodies.add(p, v, 1e-9);
        self.looks.push((Skin::Thrown, 0.055, 0xA0FFC8));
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
        "Drag on the plane to throw in a planet"
    }

    fn figures(&self) -> String {
        let drift = ((self.bodies.energy() - self.start_energy) / self.start_energy).abs();
        format!("{} bodies  \u{b7}  their energy kept within {:.0e}", self.bodies.p.len(), drift.max(1e-16))
    }
}
