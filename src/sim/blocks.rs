//! Blocks and balls in three dimensions, on the mathematics core's rigid bodies
//! (`math::rigid3`): a tower of wooden blocks laid crosswise to pull apart, a pyramid, a
//! curving row of dominoes, a bridge of planks hinged together, Newton's cradle and a shower
//! of solids. Anything can be picked up, carried and thrown; a click on the floor drops a
//! new thing there. Drawn on the 3D stage with the light's shadows on the floor.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::view::{self, bevelled_box, body_at, hull_mesh, stick};
use super::Scene;
use crate::g3d::math::{Mat4, V3};
use crate::g3d::mesh::Mesh;
use crate::g3d::stage::{self, pose, Batch, Look, Stage};
use crate::math::rigid3::{about, Body, Hull, Joint, Link, Shape, World};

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

/// Colours, by the low four bits of a body's tag (15: grey, for posts and frames).
const COLOURS: [u32; 11] = [0xE7604C, 0xF5B041, 0x58B278, 0x4892DC, 0x9B6EC8, 0xEC78AA, 0x5ABEC8, 0xD8B07A, 0x8A919E, 0xC99A62, 0xE6C292];
const GREY: u32 = 8;
/// Three tones of wood.
const WOODS: [u32; 3] = [7, 9, 10];
/// A body's tag: its colour, and its mesh above that.
const fn tag(mesh: usize, colour: u32) -> u32 {
    (mesh as u32) << 4 | colour
}
const FLOOR_TAG: u32 = u32::MAX;
/// What steel looks like.
const STEEL: u32 = 0xC9CDD6;

pub struct BlocksScene {
    kind: Kind,
    world: World,
    view: (usize, usize),
    stage: Stage,
    /// Each kind of thing's mesh (a body's tag says which).
    meshes: Vec<Mesh>,
    rng: crate::math::rand::Rng,
    /// The body held: which, where on it (its own frame), and where the pointer wants that
    /// place to be.
    held: Option<(usize, [f64; 3], [f64; 3])>,
    /// Where the pointer was pressed, if not on anything (a click there drops a new thing).
    pressed_floor: Option<V3>,
    shower_left: u32,
    /// Sticks drawn for the joints, and the frame of the cradle.
    frame: Vec<(V3, V3, f32)>,
    batches: Vec<Batch>,
    pictures: u64,
    drum: Mesh,
    ball: Mesh,
}

impl BlocksScene {
    pub fn new(w: usize, h: usize, seed: u32) -> BlocksScene {
        let mut s = BlocksScene {
            kind: Kind::Tower,
            world: World::new([0.0, 0.0, -9.81]),
            view: (w.max(1), h.max(1)),
            stage: Stage::new(),
            meshes: Vec::new(),
            rng: crate::math::rand::Rng::new(seed as u64 ^ 0xB10C),
            held: None,
            pressed_floor: None,
            shower_left: 0,
            frame: Vec::new(),
            batches: (0..COLOURS.len() + 1).map(|_| Batch::default()).collect(),
            pictures: 0,
            drum: stage::drum(1.0, 1.0, 1.0, 10),
            ball: Mesh::sphere(14, 24),
        };
        s.build();
        s
    }

    /// A body put in the world, its mesh kept by its tag.
    fn add(&mut self, b: Body, mesh: Mesh, colour: u32) -> usize {
        self.meshes.push(mesh);
        let t = tag(self.meshes.len() - 1, colour);
        self.world.add(b.tagged(t))
    }

    fn block(&mut self, size: [f64; 3], at: [f64; 3], turn: f64, colour: u32) -> usize {
        let hull = bevelled_box(size, 0.025);
        let mesh = hull_mesh(&hull);
        self.add(Body::hull(hull, 1.0).at(at).turned(about([0.0, 0.0, 1.0], turn)), mesh, colour)
    }

    fn ball(&mut self, r: f64, at: [f64; 3], colour: u32, density: f64) -> usize {
        let mut m = self.ball.clone();
        for v in m.vertices.iter_mut() {
            v.pos = [v.pos[0] * r as f32, v.pos[1] * r as f32, v.pos[2] * r as f32];
        }
        self.add(Body::ball(r, density).at(at), m, colour)
    }

    fn colour(&mut self) -> u32 {
        self.rng.below(7) as u32
    }

    fn build(&mut self) {
        self.world = World::new([0.0, 0.0, -9.81]);
        self.world.add(Body::floor([0.0, 0.0, 1.0]).tagged(FLOOR_TAG).surface(0.6, 0.1));
        self.meshes.clear();
        self.frame.clear();
        self.held = None;
        self.shower_left = 0;
        match self.kind {
            Kind::Tower => {
                // Fifteen layers of three, each layer across the one below (as the game
                // with wooden blocks is played).
                let (long, wide, high) = (1.2, 0.4, 0.24);
                for layer in 0..15 {
                    let across = layer % 2 == 1;
                    for k in 0..3 {
                        let off = (k as f64 - 1.0) * (wide + 0.004);
                        let at = if across { [off, 0.0, high * (layer as f64 + 0.5)] } else { [0.0, off, high * (layer as f64 + 0.5)] };
                        let tone = WOODS[self.rng.below(3) as usize];
                        let id = self.block([long, wide, high], at, if across { core::f64::consts::FRAC_PI_2 } else { 0.0 }, tone);
                        self.world.bodies[id].grip = 0.5;
                        self.world.bodies[id].slide = 0.4;
                    }
                }
                // A ball to throw at it.
                let b = self.ball(0.35, [-3.0, -1.5, 0.35], 0, 3.0);
                self.world.bodies[b].bounce = 0.3;
            }
            Kind::Pyramid => {
                let (size, rows) = (0.6, 5);
                for r in 0..rows {
                    let n = rows - r;
                    for i in 0..n {
                        for j in 0..n {
                            let x = (i as f64 - (n - 1) as f64 / 2.0) * (size + 0.01);
                            let y = (j as f64 - (n - 1) as f64 / 2.0) * (size + 0.01);
                            let c = (r % 7) as u32;
                            self.block([size, size, size], [x, y, size * (r as f64 + 0.5)], 0.0, c);
                        }
                    }
                }
            }
            Kind::Dominoes => {
                // Along a gentle S, each upright and facing along the way.
                let n = 30;
                let (thick, wide, high) = (0.1, 0.5, 1.0);
                let mut t = 0.0f64;
                let path = |t: f64| [-4.4 + t, 1.6 * libm::sin(t * 0.75), 0.0];
                for i in 0..n {
                    let p = path(t);
                    let q = path(t + 0.01);
                    let dir = libm::atan2(q[1] - p[1], q[0] - p[0]);
                    let c = (i % 7) as u32;
                    let id = self.block([thick, wide, high], [p[0], p[1], high / 2.0], dir, c);
                    if i == 0 {
                        // The first one leant over onto the next.
                        let b = &self.world.bodies[id];
                        let rot = crate::math::rigid3::q_mul(about([-libm::sin(dir), libm::cos(dir), 0.0], 0.3), b.rot);
                        self.world.bodies[id] = b.clone().turned(rot);
                    }
                    // (Along the curve, a domino's height and a half apart.)
                    let mut walked = 0.0;
                    while walked < 0.42 {
                        let (a, b) = (path(t), path(t + 0.01));
                        walked += libm::hypot(b[0] - a[0], b[1] - a[1]);
                        t += 0.01;
                    }
                }
            }
            Kind::Bridge => {
                let (left, right, top) = (-3.6, 3.6, 2.0);
                for x in [left - 0.4, right + 0.4] {
                    for y in [-0.8, 0.8] {
                        let id = self.block([0.5, 0.3, top], [x, y, top / 2.0], 0.0, GREY);
                        let b = self.world.bodies[id].clone().fixed();
                        self.world.bodies[id] = b;
                    }
                }
                let n = 14;
                let plank = (right - left) / n as f64;
                let (wide, thick) = (1.4, 0.1);
                let mut prev: Option<usize> = None;
                for i in 0..n {
                    let x = left + plank * (i as f64 + 0.5);
                    let tone = WOODS[i % 3];
                    let p = self.block([plank * 0.94, wide, thick], [x, 0.0, top - thick / 2.0], 0.0, tone);
                    // Hinged at both sides of the plank, so it swings but doesn't twist.
                    for side in [-wide / 2.0 + 0.05, wide / 2.0 - 0.05] {
                        let at = [-plank / 2.0, side, 0.0];
                        match prev {
                            None => self.world.join(Joint::new(Link::Pin, p, at, None, [left, side, top - thick / 2.0])),
                            Some(q) => self.world.join(Joint::new(Link::Pin, p, at, Some(q), [plank / 2.0, side, 0.0])),
                        };
                    }
                    prev = Some(p);
                }
                if let Some(q) = prev {
                    for side in [-wide / 2.0 + 0.05, wide / 2.0 - 0.05] {
                        self.world.join(Joint::new(Link::Pin, q, [plank / 2.0, side, 0.0], None, [right, side, top - thick / 2.0]));
                    }
                }
                for i in 0..4 {
                    let c = self.colour();
                    self.block([0.6, 0.6, 0.6], [-2.4 + i as f64 * 1.6, (i as f64 - 1.5) * 0.15, 4.0 + i as f64], i as f64 * 0.4, c);
                }
            }
            Kind::Cradle => {
                // Each ball hung from two points on the frame's top bars, so it swings one way
                // only, as a real cradle's do.
                let (top, hang, spread, r) = (3.4, 2.2, 1.0, 0.33);
                for i in 0..5 {
                    // (Just apart, as a real cradle's: each knock passes on in turn.)
                    let x = (i as f64 - 2.0) * (2.0 * r + 0.003);
                    let (px, pz) = if i == 0 {
                        let a = 0.75f64;
                        (x - hang * libm::sin(a), top - hang * libm::cos(a))
                    } else {
                        (x, top - hang)
                    };
                    let b = self.ball(r, [px, 0.0, pz], 0, 7.8);
                    self.world.bodies[b].grip = 0.0;
                    self.world.bodies[b].slide = 0.0;
                    self.world.bodies[b].bounce = 1.0;
                    let rod = libm::sqrt(hang * hang + spread * spread);
                    for y in [-spread, spread] {
                        self.world.join(Joint::new(Link::Rod(rod), b, [0.0, 0.0, 0.0], None, [x, y, top]));
                    }
                }
                // The frame: two bars along the top on four legs, and a base.
                let (x0, x1) = (-2.2f32, 2.2f32);
                for y in [-1.0f32, 1.0] {
                    self.frame.push(([x0, y, top as f32], [x1, y, top as f32], 0.05));
                    self.frame.push(([x0, y, 0.0], [x0, y, top as f32], 0.06));
                    self.frame.push(([x1, y, 0.0], [x1, y, top as f32], 0.06));
                }
            }
            Kind::Shower => {
                self.shower_left = 70;
            }
        }
    }

    /// A random solid dropped at `p`: a ball, a box, a stone, a can or a pyramid.
    fn drop_at(&mut self, p: [f64; 3]) {
        let c = self.colour();
        let size = 0.25 + self.rng.unit() * 0.25;
        let turn = self.rng.unit() * 6.0;
        let id = match self.rng.below(5) {
            0 => self.ball(size, p, c, 1.0),
            1 => self.block([size * 2.0, size * 1.4, size * 1.1], p, turn, c),
            k => {
                let pts: Vec<[f64; 3]> = match k {
                    // A stone: points on a squashed ball, jittered.
                    2 => view::sphere_points(14).iter().map(|q| {
                        let j = 0.75 + 0.4 * self.rng.unit();
                        [q[0] as f64 * size * 1.3 * j, q[1] as f64 * size * j, q[2] as f64 * size * 0.8 * j]
                    }).collect(),
                    // A can: two rings of twelve.
                    3 => (0..24).map(|i| {
                        let a = (i % 12) as f64 / 12.0 * core::f64::consts::TAU;
                        [libm::cos(a) * size * 0.7, libm::sin(a) * size * 0.7, if i < 12 { -size } else { size }]
                    }).collect(),
                    // A pyramid on a square.
                    _ => alloc::vec![[-size, -size, -size * 0.6], [size, -size, -size * 0.6], [size, size, -size * 0.6], [-size, size, -size * 0.6], [0.0, 0.0, size * 1.1]],
                };
                match Hull::build(&pts) {
                    Some(h) => {
                        let mut b = Body::hull(h, 1.0);
                        let Shape::Hull(hull) = &b.shape else { return };
                        let mesh = hull_mesh(hull);
                        b = b.at(p).turned(about([0.3, 0.5, 0.8], turn));
                        self.add(b, mesh, c)
                    }
                    None => self.ball(size, p, c, 1.0),
                }
            }
        };
        let spin = [(self.rng.unit() - 0.5) * 3.0, (self.rng.unit() - 0.5) * 3.0, (self.rng.unit() - 0.5) * 3.0];
        self.world.bodies[id].spin = spin;
    }

    fn camera(&mut self) {
        let (at, eye): (V3, V3) = match self.kind {
            Kind::Tower => ([0.0, 0.0, 1.6], [3.2, -9.0, 4.6]),
            Kind::Cradle => ([0.0, 0.0, 1.5], [2.6, -7.6, 3.6]),
            Kind::Dominoes => ([0.4, 0.0, 0.2], [1.4, -9.5, 7.0]),
            Kind::Bridge => ([0.0, 0.0, 1.4], [2.0, -9.0, 4.6]),
            _ => ([0.0, 0.0, 1.0], [2.4, -9.0, 4.8]),
        };
        self.stage.camera(eye, at, [0.0, 0.0, 1.0], 0.72);
    }
}

impl Scene for BlocksScene {
    fn step(&mut self, dt: f32) {
        if self.shower_left > 0 {
            // Two a second from above, until all have come.
            if self.rng.unit() < dt as f64 * 6.0 {
                let p = [(self.rng.unit() - 0.5) * 3.0, (self.rng.unit() - 0.5) * 2.0, 6.0];
                self.drop_at(p);
                self.shower_left -= 1;
            }
        }
        // The hand: the place held is moved towards the pointer as fast as it's away
        // (a tenth of a second behind), and whatever turning it has it keeps, a little
        // slowed, so it hangs and swings from where it's held.
        if let Some((i, at, to)) = self.held {
            if i < self.world.bodies.len() {
                self.world.wake(i);
                let b = &mut self.world.bodies[i];
                let p = b.world(at);
                let r = [p[0] - b.pos[0], p[1] - b.pos[1], p[2] - b.pos[2]];
                let mut want = [(to[0] - p[0]) * 10.0, (to[1] - p[1]) * 10.0, (to[2] - p[2]) * 10.0];
                let fast = libm::sqrt(want[0] * want[0] + want[1] * want[1] + want[2] * want[2]);
                if fast > 14.0 {
                    want = [want[0] * 14.0 / fast, want[1] * 14.0 / fast, want[2] * 14.0 / fast];
                }
                let s = b.spin;
                // (The middle's speed that gives the place held that speed, as it turns.)
                let turning = [s[1] * r[2] - s[2] * r[1], s[2] * r[0] - s[0] * r[2], s[0] * r[1] - s[1] * r[0]];
                b.vel = [want[0] - turning[0], want[1] - turning[1], want[2] - turning[2]];
                b.spin = [s[0] * 0.96, s[1] * 0.96, s[2] * 0.96];
            }
        }
        self.world.step(dt as f64);
        // Anything thrown far away goes.
        if let Some(i) = self.world.bodies.iter().position(|b| b.moves() && (b.pos[2] < -20.0 || b.pos[0].abs() > 40.0 || b.pos[1].abs() > 40.0)) {
            self.world.remove(i);
            self.held = None;
        }
    }

    fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32) {
        self.view = (w.max(1), h.max(1));
        let moving = self.world.bodies.iter().any(|b| b.moves() && !b.asleep) || self.held.is_some();
        if moving {
            self.pictures += 1;
        }
        // (Everything asleep, and the picture smoothed already: shown again as it is.)
        if !moving && self.stage.finished(w, h, self.pictures) {
            self.stage.show_into(out, w, h, 0, 0, mark);
            return;
        }
        self.stage.begin(w, h, self.pictures);
        self.camera();
        self.stage.backdrop(0xDCE6F2, 0xF2F0EC);
        // The floor: a pale studio floor going off into the distance.
        let floor = stage::plate(160.0, 160.0);
        self.stage.put(&floor, &Mat4::IDENTITY, &Look::plain(0xE9E4DA).shiny(0.0));
        self.stage.behind();
        for b in self.batches.iter_mut() {
            b.clear();
        }
        for body in &self.world.bodies {
            if body.tag == FLOOR_TAG {
                continue;
            }
            let (mesh, colour) = ((body.tag >> 4) as usize, (body.tag & 15) as usize);
            let Some(m) = self.meshes.get(mesh) else { continue };
            let k = if matches!(body.shape, Shape::Ball(_)) && self.kind == Kind::Cradle { COLOURS.len() } else { colour.min(COLOURS.len() - 1) };
            self.batches[k].add(m, &pose(body.pos, &body.matrix()));
        }
        // The joints: the cradle's strings and the bridge's ropes, and the frame.
        let mut sticks = Batch::default();
        for &(a, b, r) in &self.frame {
            sticks.add(&self.drum, &stick(a, b, r));
        }
        for j in &self.world.joints {
            let a = self.world.bodies[j.a].world(j.at_a);
            let b = match j.b {
                Some(b) => self.world.bodies[b].world(j.at_b),
                None => j.at_b,
            };
            let (a, b) = ([a[0] as f32, a[1] as f32, a[2] as f32], [b[0] as f32, b[1] as f32, b[2] as f32]);
            if matches!(j.link, Link::Pin) {
                // (A peg through the hinge.)
                sticks.add(&self.drum, &stick([a[0], a[1] - 0.06, a[2]], [a[0], a[1] + 0.06, a[2]], 0.03));
            } else {
                sticks.add(&self.drum, &stick(a, b, 0.012));
            }
        }
        for (k, b) in self.batches.iter().enumerate() {
            let look = if k == COLOURS.len() { Look::plain(STEEL).chrome(0.85).shiny(0.9) } else if WOODS.contains(&(k as u32)) { Look::plain(COLOURS[k]).shiny(0.12) } else { Look::plain(COLOURS[k]).shiny(0.35) };
            self.stage.put(&b.mesh, &Mat4::IDENTITY, &look);
        }
        self.stage.put(&sticks.mesh, &Mat4::IDENTITY, &Look::plain(0x5A606C).shiny(0.5));
        // The hand: a line from the place held to the pointer.
        if let Some((i, at, to)) = self.held {
            if i < self.world.bodies.len() {
                let p = self.world.bodies[i].world(at);
                let (a, b) = ([p[0] as f32, p[1] as f32, p[2] as f32], [to[0] as f32, to[1] as f32, to[2] as f32]);
                let mut hand = Batch::default();
                hand.add(&self.drum, &stick(a, b, 0.015));
                hand.add(&self.ball, &Mat4::translate(b).mul(&Mat4::scale([0.06, 0.06, 0.06])));
                self.stage.put(&hand.mesh, &Mat4::IDENTITY, &Look::plain(0x2A2E36));
            }
        }
        // Shadows last (only where the floor shows).
        let mut all: Vec<&Mesh> = self.batches.iter().map(|b| &b.mesh).collect();
        all.push(&sticks.mesh);
        self.stage.shadows(&all, 0.0, 0.3);
        view::finish(&mut self.stage, out, w, h, mark);
    }

    fn press(&mut self, x: f32, y: f32) {
        self.pressed_floor = None;
        self.held = None;
        match body_at(&self.stage, &self.world.bodies, x, y) {
            Some((i, p)) => {
                let p64 = [p[0] as f64, p[1] as f64, p[2] as f64];
                let at = self.world.bodies[i].local(p64);
                self.world.wake(i);
                self.held = Some((i, at, p64));
            }
            None => self.pressed_floor = self.stage.on_table(x, y, 0.0),
        }
    }

    fn drag(&mut self, _a: (f32, f32), b: (f32, f32), _dt: f32) {
        if let Some((i, at, to)) = self.held {
            // Moved across the view, at the depth it was picked up at (and never into the
            // floor).
            let through = [to[0] as f32, to[1] as f32, to[2] as f32];
            let p = self.stage.facing_point(b.0, b.1, through);
            self.held = Some((i, at, [p[0] as f64, p[1] as f64, (p[2] as f64).max(0.1)]));
        } else if self.pressed_floor.is_some() {
            // (Dragged: not a click any more.)
            if let Some(p) = self.stage.on_table(b.0, b.1, 0.0) {
                if self.pressed_floor.is_some_and(|q| (q[0] - p[0]).abs() + (q[1] - p[1]).abs() > 0.5) {
                    self.pressed_floor = None;
                }
            }
        }
    }

    fn release(&mut self) {
        if let Some(p) = self.pressed_floor.take() {
            if p[0].abs() < 30.0 && p[1].abs() < 30.0 {
                self.drop_at([p[0] as f64, p[1] as f64, 3.5]);
            }
        }
        self.held = None;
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
    }

    fn hint(&self) -> &'static str {
        "Pick things up and throw them; click on the floor to drop a new one"
    }

    fn figures(&self) -> String {
        let moving = self.world.bodies.iter().filter(|b| b.moves()).count();
        let s = self.world.stats;
        format!("{} solids, {} awake  |  {} touching points  |  {} triangles", moving, s.awake, s.contacts, self.stage.triangles)
    }
}
