//! Blocks and balls, on the mathematics core's rigid bodies (`math::rigid`): a tower to
//! knock down, a pyramid, a row of dominoes, a rope bridge, Newton's cradle and a shower of
//! shapes. Any of them can be picked up and thrown with the pointer; a click on empty space
//! drops a new one there.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::paint::{mix, rgb, Pic};
use super::Scene;
use crate::math::rigid::{Body, Joint, Link, Shape, World};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Tower,
    Pyramid,
    Dominoes,
    Bridge,
    Cradle,
    Shower,
}

const KINDS: [(Kind, &str); 6] = [(Kind::Tower, "Tower"), (Kind::Pyramid, "Pyramid"), (Kind::Dominoes, "Dominoes"), (Kind::Bridge, "Bridge"), (Kind::Cradle, "Cradle"), (Kind::Shower, "Shower")];

/// The scene is this many metres across.
const WIDE: f64 = 16.0;

/// Colours, by a body's tag.
const COLOURS: [u32; 8] = [rgb(231, 96, 76), rgb(245, 176, 65), rgb(88, 178, 120), rgb(72, 146, 220), rgb(155, 110, 200), rgb(236, 120, 170), rgb(90, 190, 200), rgb(200, 170, 120)];

pub struct BlocksScene {
    kind: Kind,
    world: World,
    view: (usize, usize),
    seed: u32,
    rng: crate::math::rand::Rng,
    /// Where the pointer was pressed (metres) and whether it picked a body up.
    press_at: Option<(f64, f64)>,
    held: bool,
    shower_left: u32,
    time: f32,
}

impl BlocksScene {
    pub fn new(w: usize, h: usize, seed: u32) -> BlocksScene {
        let mut s = BlocksScene {
            kind: Kind::Tower,
            world: World::new([0.0, -9.81]),
            view: (w.max(1), h.max(1)),
            seed,
            rng: crate::math::rand::Rng::new(seed as u64 ^ 0xB10C),
            press_at: None,
            held: false,
            shower_left: 0,
            time: 0.0,
        };
        s.build();
        s
    }

    /// Metres per pixel, and the height in metres above the floor (which is a strip at the
    /// bottom, so the ground shows).
    fn scale(&self) -> (f64, f64) {
        let k = WIDE / self.view.0 as f64;
        (k, (self.view.1 as f64 - self.floor()) * k)
    }

    /// The floor strip's height in pixels.
    fn floor(&self) -> f64 {
        (self.view.1 as f64 * 0.07).max(12.0)
    }

    fn to_world(&self, x: f32, y: f32) -> [f64; 2] {
        let (k, tall) = self.scale();
        [x as f64 * k, tall - y as f64 * k]
    }

    fn colour(&mut self) -> u32 {
        self.rng.below(COLOURS.len() as u64) as u32
    }

    /// The ground and the two walls.
    fn room(&mut self) {
        let (_, tall) = self.scale();
        self.world.add(Body::rect(WIDE + 4.0, 1.0, 1.0).fixed().at(WIDE / 2.0, -0.5).tagged(100));
        self.world.add(Body::rect(1.0, tall * 3.0, 1.0).fixed().at(-0.5, tall * 1.5).tagged(100));
        self.world.add(Body::rect(1.0, tall * 3.0, 1.0).fixed().at(WIDE + 0.5, tall * 1.5).tagged(100));
    }

    fn build(&mut self) {
        self.world = World::new([0.0, -9.81]);
        self.shower_left = 0;
        self.time = 0.0;
        self.room();
        match self.kind {
            Kind::Tower => {
                for i in 0..12 {
                    let c = self.colour();
                    self.world.add(Body::rect(1.2, 0.6, 1.0).at(WIDE * 0.6, 0.3 + 0.6 * i as f64).tagged(c));
                }
                // A ball to throw at it.
                self.world.add(Body::circle(0.45, 3.0).at(2.0, 0.45).tagged(3).surface(0.5, 0.3));
            }
            Kind::Pyramid => {
                let rows = 10;
                for r in 0..rows {
                    for k in 0..rows - r {
                        let c = (r % COLOURS.len()) as u32;
                        let x = WIDE / 2.0 + (k as f64 - (rows - r - 1) as f64 / 2.0) * 0.82;
                        self.world.add(Body::rect(0.8, 0.8, 1.0).at(x, 0.4 + 0.8 * r as f64).tagged(c));
                    }
                }
            }
            Kind::Dominoes => {
                for i in 0..20 {
                    let c = (i % COLOURS.len()) as u32;
                    let mut b = Body::rect(0.16, 1.2, 1.0).at(2.0 + i as f64 * 0.6, 0.6).tagged(c);
                    if i == 0 {
                        b = b.turned(-0.25);
                    }
                    self.world.add(b);
                }
            }
            Kind::Bridge => {
                let (left, right, y) = (2.5, WIDE - 2.5, 3.0);
                self.world.add(Body::rect(1.0, y, 1.0).fixed().at(left - 0.5, y / 2.0).tagged(100));
                self.world.add(Body::rect(1.0, y, 1.0).fixed().at(right + 0.5, y / 2.0).tagged(100));
                let n = 14;
                let plank = (right - left) / n as f64;
                let mut prev: Option<usize> = None;
                for i in 0..n {
                    let x = left + plank * (i as f64 + 0.5);
                    let p = self.world.add(Body::rect(plank * 0.95, 0.18, 1.0).at(x, y - 0.09).tagged(7));
                    let at = [-plank / 2.0, 0.0];
                    match prev {
                        None => self.world.join(Joint::new(Link::Pin, p, at, None, [left, y - 0.09])),
                        Some(q) => self.world.join(Joint::new(Link::Pin, p, at, Some(q), [plank / 2.0, 0.0])),
                    };
                    prev = Some(p);
                }
                if let Some(q) = prev {
                    self.world.join(Joint::new(Link::Pin, q, [plank / 2.0, 0.0], None, [right, y - 0.09]));
                }
                for i in 0..4 {
                    let c = self.colour();
                    self.world.add(Body::rect(0.7, 0.7, 1.0).at(5.0 + i as f64 * 1.6, 6.0 + i as f64).tagged(c));
                }
            }
            Kind::Cradle => {
                let (top, length, r) = (6.5, 3.5, 0.4);
                self.world.add(Body::rect(6.0, 0.25, 1.0).fixed().at(WIDE / 2.0, top + 0.12).tagged(100));
                for i in 0..5 {
                    // (Just apart, as a real cradle's: each knock passes on in turn.)
                    let x = WIDE / 2.0 + (i as f64 - 2.0) * (2.0 * r + 0.003);
                    // The first one pulled aside.
                    let (bx, by) = if i == 0 { (x - length * 0.7, top - length * 0.714) } else { (x, top - length) };
                    let b = self.world.add(Body::circle(r, 7.8).at(bx, by).surface(0.0, 1.0).tagged(3));
                    self.world.join(Joint::new(Link::Rod(length), b, [0.0, 0.0], None, [x, top]));
                }
            }
            Kind::Shower => {
                self.shower_left = 120;
            }
        }
    }

    /// A random shape dropped at (x, y).
    fn drop_at(&mut self, p: [f64; 2]) {
        let c = self.colour();
        let size = 0.3 + self.rng.unit() * 0.4;
        let b = match self.rng.below(4) {
            0 => Body::circle(size, 1.0).surface(0.5, 0.3),
            1 => Body::rect(size * 2.0, size * 1.4, 1.0),
            // (A log: a line with a rounded thickness.)
            2 => Body::capsule(size * 2.4, size * 0.45, 1.0),
            _ => {
                let n = 3 + self.rng.below(4) as usize;
                let pts: Vec<[f64; 2]> = (0..n).map(|i| {
                    let a = i as f64 / n as f64 * core::f64::consts::TAU;
                    [libm::cos(a) * size * 1.2, libm::sin(a) * size * 1.2]
                }).collect();
                Body::polygon(&pts, 1.0)
            }
        };
        let spin = (self.rng.unit() - 0.5) * 2.0;
        self.world.add(b.at(p[0], p[1]).turned(self.rng.unit() * 3.0).moving([0.0, 0.0], spin).tagged(c));
    }
}

impl Scene for BlocksScene {
    fn step(&mut self, dt: f32) {
        self.time += dt;
        if self.shower_left > 0 && self.world.bodies.len() < 400 {
            // Two a step from the top, until 120 have come.
            for _ in 0..2 {
                let (_, tall) = self.scale();
                let x = 1.5 + self.rng.unit() * (WIDE - 3.0);
                self.drop_at([x, tall + 1.0]);
                self.shower_left = self.shower_left.saturating_sub(1);
            }
        }
        self.world.step(dt as f64);
        // Anything that fell out of the room goes.
        let keep: Vec<bool> = self.world.bodies.iter().map(|b| !b.moves() || b.pos[1] > -10.0).collect();
        if keep.iter().any(|k| !k) && self.world.joints.is_empty() {
            let mut i = 0;
            self.world.bodies.retain(|_| {
                i += 1;
                keep[i - 1]
            });
            self.world.hand = None;
        }
    }

    fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32) {
        if (w, h) != self.view {
            self.view = (w.max(1), h.max(1));
        }
        let (k, tall) = self.scale();
        let px = |p: [f64; 2]| ((p[0] / k) as f32, ((tall - p[1]) / k) as f32);
        let mut pic = Pic { px: out, w, h };
        // A sky fading to the floor.
        for y in 0..h {
            let c = mix(rgb(232, 240, 250), rgb(206, 218, 234), (y * 256 / h.max(1)) as u32);
            for x in 0..w {
                pic.px[y * w + x] = c;
            }
        }
        // The floor.
        let fy = (tall / k) as i32;
        for y in fy.max(0) as usize..h {
            let c = mix(rgb(150, 132, 112), rgb(118, 102, 86), ((y as i32 - fy) * 256 / (h as i32 - fy).max(1)) as u32);
            for x in 0..w {
                pic.px[y * w + x] = c;
            }
        }
        // Joints first (ropes, rods), under the bodies.
        for j in &self.world.joints {
            let a = self.world.bodies[j.a].world(j.at_a);
            let b = match j.b {
                Some(b) => self.world.bodies[b].world(j.at_b),
                None => j.at_b,
            };
            let (pa, pb) = (px(a), px(b));
            pic.line(pa.0, pa.1, pb.0, pb.1, if j.link == Link::Pin { 3.0 } else { 1.5 }, rgb(90, 96, 110), 220);
        }
        for b in &self.world.bodies {
            // (The ground is the floor strip.)
            if b.tag == 100 && b.pos[1] < 0.0 {
                continue;
            }
            let base = if b.tag >= 100 { rgb(120, 126, 140) } else { COLOURS[b.tag as usize % COLOURS.len()] };
            // Asleep: a little paler.
            let fill = if b.asleep { mix(base, rgb(255, 255, 255), 60) } else { base };
            let edge = mix(base, 0, 90);
            match &b.shape {
                Shape::Circle(r) => {
                    let c = px(b.pos);
                    let rp = (r / k) as f32;
                    pic.disc(c.0, c.1, rp, edge, 256);
                    pic.disc(c.0, c.1, (rp - 1.5).max(0.5), fill, 256);
                    // A line to show it turning.
                    let e = px(b.world([r * 0.8, 0.0]));
                    pic.line(c.0, c.1, e.0, e.1, 2.0, edge, 200);
                }
                Shape::Poly { pts, radius, .. } if pts.len() == 2 => {
                    // A log: a thick line with round ends, and a thin one along it to show
                    // it turning.
                    let (p, q) = (px(b.world(pts[0])), px(b.world(pts[1])));
                    let w = (2.0 * radius / k) as f32;
                    pic.line(p.0, p.1, q.0, q.1, w, edge, 256);
                    pic.line(p.0, p.1, q.0, q.1, (w - 3.0).max(1.0), fill, 256);
                    pic.line(p.0, p.1, q.0, q.1, 1.5, edge, 120);
                }
                Shape::Poly { .. } => {
                    let cs: Vec<(f32, f32)> = b.corners().into_iter().map(px).collect();
                    let c0 = px(b.pos);
                    for i in 0..cs.len() {
                        pic.tri([c0, cs[i], cs[(i + 1) % cs.len()]], fill, 256);
                    }
                    for i in 0..cs.len() {
                        let (p, q) = (cs[i], cs[(i + 1) % cs.len()]);
                        pic.line(p.0, p.1, q.0, q.1, 1.5, edge, 230);
                    }
                }
            }
        }
        // The hand's pull.
        if let Some((i, at, to)) = self.world.hand {
            if i < self.world.bodies.len() {
                let (a, b) = (px(self.world.bodies[i].world(at)), px(to));
                pic.line(a.0, a.1, b.0, b.1, 2.0, rgb(40, 44, 52), 200);
                pic.disc(b.0, b.1, 4.0, rgb(40, 44, 52), 220);
            }
        }
        for p in pic.px.iter_mut() {
            *p = (*p & 0x00FF_FFFF) | mark;
        }
    }

    fn press(&mut self, x: f32, y: f32) {
        let p = self.to_world(x, y);
        self.press_at = Some((p[0], p[1]));
        match self.world.body_at(p).filter(|&i| self.world.bodies[i].moves()) {
            Some(i) => {
                let at = self.world.bodies[i].local(p);
                self.world.wake(i);
                self.world.hand = Some((i, at, p));
                self.held = true;
            }
            None => self.held = false,
        }
    }

    fn drag(&mut self, _a: (f32, f32), b: (f32, f32), _dt: f32) {
        let p = self.to_world(b.0, b.1);
        if let Some(h) = &mut self.world.hand {
            h.2 = p;
        }
    }

    fn release(&mut self) {
        // A click on nothing drops a new shape there.
        if let (false, Some((x, y))) = (self.held, self.press_at) {
            self.drop_at([x, y]);
        }
        self.world.hand = None;
        self.held = false;
        self.press_at = None;
    }

    fn buttons(&self) -> Vec<(&'static str, bool)> {
        let mut v: Vec<(&'static str, bool)> = KINDS.iter().map(|(k, n)| (*n, *k == self.kind)).collect();
        v.push(("Again", false));
        v
    }

    fn button(&mut self, i: usize) {
        if let Some((k, _)) = KINDS.get(i) {
            self.kind = *k;
        }
        self.build();
        let _ = self.seed;
    }

    fn hint(&self) -> &'static str {
        "Pick things up and throw them; click on space to drop a new one"
    }

    fn figures(&self) -> String {
        let moving = self.world.bodies.iter().filter(|b| b.moves()).count();
        let s = self.world.stats;
        format!("{} bodies, {} awake  |  {} touching points  |  {} small steps a step", moving, s.awake, s.contacts, self.world.substeps)
    }
}
