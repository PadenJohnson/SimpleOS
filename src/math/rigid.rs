//! Solid things in a plane that fall, slide, roll, stack, bounce and are joined together:
//! rigid bodies (circles and convex polygons, boxes among them), for games, the Experiments
//! and anything else that wants things to behave as they would.
//!
//! The same way the mathematics core moves cloth and water (`pbd`, `pbf`): many small steps,
//! and in each the bodies moved by their velocities first, then nudged apart where they
//! overlap and together where they're joined, their velocities taken from how far they
//! moved (rigid bodies by position-based dynamics: Müller, Macklin, Chentanez, Jeschke and
//! Kim, "Detailed Rigid Body Simulation with Extended Position Based Dynamics", 2020). A
//! stack of boxes stands still without the jitter of solvers that work on velocities alone,
//! and a stiff joint is as stiff as asked whatever the step.
//!
//! - Contacts: found once a step (pairs whose boxes overlap, sorted along x: sweep and
//!   prune), each pair's touching points by the separating axis test (circles, a circle and a
//!   polygon, two polygons: a face clipped against the other, up to two points), kept on the
//!   bodies so each small step measures how far they now overlap. A little ahead
//!   ("speculative") so quick things don't pass through thin ones.
//! - Friction as Coulomb said: held still while the push along the surface is under μ times
//!   the push into it (`grip`), sliding against it otherwise (`slide`); bounce
//!   (restitution) from how fast they met, none for slow touches so things come to rest.
//! - Joints: a pin (two bodies turning about a shared point, or one about a point in the
//!   world), a rod or a rope (a distance kept, or only not exceeded), and a hand that drags a
//!   body (a soft pin to the pointer). Each can be given softness (compliance).
//! - Bodies that have been still for half a second sleep (and cost nothing) till something
//!   touches them.
//!
//! In double precision: a body resting on the floor sinks a few micrometres each small step
//! before it's pushed back, below what single precision can tell apart a few metres from
//! the origin (friction, which follows that push, came out a tenth off). Units are the
//! caller's; metres, kilograms and seconds with gravity 9.81 are natural. Only `core`,
//! `alloc` and `libm`.

use alloc::vec;
use alloc::vec::Vec;

pub type V2 = [f64; 2];

#[inline]
fn add(a: V2, b: V2) -> V2 {
    [a[0] + b[0], a[1] + b[1]]
}
#[inline]
fn sub(a: V2, b: V2) -> V2 {
    [a[0] - b[0], a[1] - b[1]]
}
#[inline]
fn mul(a: V2, s: f64) -> V2 {
    [a[0] * s, a[1] * s]
}
#[inline]
fn dot(a: V2, b: V2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
/// The z of a x b.
#[inline]
fn cross(a: V2, b: V2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
#[inline]
fn len(a: V2) -> f64 {
    libm::sqrt(dot(a, a))
}
#[inline]
fn rot(a: V2, c: f64, s: f64) -> V2 {
    [c * a[0] - s * a[1], s * a[0] + c * a[1]]
}
#[inline]
fn perp(a: V2) -> V2 {
    [-a[1], a[0]]
}

/// A body's outline, around its centre of mass.
#[derive(Clone, Debug)]
pub enum Shape {
    Circle(f64),
    /// Corners counterclockwise (with y up), convex; and each side's outward normal.
    Poly { pts: Vec<V2>, normals: Vec<V2> },
}

impl Shape {
    /// Area and second moment of area about the centre (per unit density), and the centroid
    /// (for polygons given anywhere).
    fn mass_props(&self) -> (f64, f64) {
        match self {
            Shape::Circle(r) => {
                let a = core::f64::consts::PI * r * r;
                (a, a * r * r / 2.0)
            }
            Shape::Poly { pts, .. } => {
                let (mut area, mut i) = (0.0, 0.0);
                for k in 0..pts.len() {
                    let (p, q) = (pts[k], pts[(k + 1) % pts.len()]);
                    let c = cross(p, q);
                    area += c / 2.0;
                    i += c * (dot(p, p) + dot(p, q) + dot(q, q)) / 12.0;
                }
                (area, i)
            }
        }
    }

    /// How far it reaches from its centre.
    fn reach(&self) -> f64 {
        match self {
            Shape::Circle(r) => *r,
            Shape::Poly { pts, .. } => pts.iter().fold(0.0f64, |m, p| m.max(len(*p))),
        }
    }
}

/// A rigid body.
#[derive(Clone, Debug)]
pub struct Body {
    pub shape: Shape,
    pub pos: V2,
    pub angle: f64,
    pub vel: V2,
    pub spin: f64,
    /// 1/mass and 1/moment of inertia (0: it doesn't move: the ground, walls).
    pub inv_mass: f64,
    pub inv_inertia: f64,
    /// Coulomb's friction (holding still, and sliding), and bounce (0: none, 1: all).
    pub grip: f64,
    pub slide: f64,
    pub bounce: f64,
    /// What the caller wants to know it by (a colour, a game's piece).
    pub tag: u32,
    pub asleep: bool,
    still: f64,
    prev_pos: V2,
    prev_angle: f64,
    /// cos and sin of the angle, now and at the small step's start.
    cs: (f64, f64),
    prev_cs: (f64, f64),
}

impl Body {
    fn with(shape: Shape, density: f64) -> Body {
        let (area, inertia) = shape.mass_props();
        let m = area * density;
        let i = inertia * density;
        Body {
            shape,
            pos: [0.0, 0.0],
            angle: 0.0,
            vel: [0.0, 0.0],
            spin: 0.0,
            inv_mass: if m > 0.0 { 1.0 / m } else { 0.0 },
            inv_inertia: if i > 0.0 { 1.0 / i } else { 0.0 },
            grip: 0.6,
            slide: 0.4,
            bounce: 0.1,
            tag: 0,
            asleep: false,
            still: 0.0,
            prev_pos: [0.0, 0.0],
            prev_angle: 0.0,
            cs: (1.0, 0.0),
            prev_cs: (1.0, 0.0),
        }
    }

    /// A disc of radius `r`.
    pub fn circle(r: f64, density: f64) -> Body {
        Body::with(Shape::Circle(r), density)
    }

    /// A box `w` by `h`.
    pub fn rect(w: f64, h: f64, density: f64) -> Body {
        let (a, b) = (w / 2.0, h / 2.0);
        Body::polygon(&[[-a, -b], [a, -b], [a, b], [-a, b]], density)
    }

    /// A convex polygon with these corners (any order round; moved so its centre of mass is
    /// at its origin, which is where `pos` puts it).
    pub fn polygon(pts: &[V2], density: f64) -> Body {
        let mut pts = hull(pts);
        // The centroid.
        let (mut area, mut c) = (0.0, [0.0f64, 0.0]);
        for k in 0..pts.len() {
            let (p, q) = (pts[k], pts[(k + 1) % pts.len()]);
            let a = cross(p, q) / 2.0;
            area += a;
            c = add(c, mul(add(p, q), a / 3.0));
        }
        if area.abs() > 1e-12 {
            c = mul(c, 1.0 / area);
        }
        for p in pts.iter_mut() {
            *p = sub(*p, c);
        }
        let normals = (0..pts.len())
            .map(|k| {
                let e = sub(pts[(k + 1) % pts.len()], pts[k]);
                let l = len(e).max(1e-12);
                [e[1] / l, -e[0] / l]
            })
            .collect();
        Body::with(Shape::Poly { pts, normals }, density)
    }

    /// It doesn't move (the ground, a wall, a peg).
    pub fn fixed(mut self) -> Body {
        self.inv_mass = 0.0;
        self.inv_inertia = 0.0;
        self
    }

    pub fn at(mut self, x: f64, y: f64) -> Body {
        self.pos = [x, y];
        self.prev_pos = self.pos;
        self
    }

    pub fn turned(mut self, angle: f64) -> Body {
        self.angle = angle;
        self.prev_angle = angle;
        self.cs = (libm::cos(angle), libm::sin(angle));
        self.prev_cs = self.cs;
        self
    }

    pub fn moving(mut self, vel: V2, spin: f64) -> Body {
        self.vel = vel;
        self.spin = spin;
        self
    }

    pub fn tagged(mut self, tag: u32) -> Body {
        self.tag = tag;
        self
    }

    /// Friction (the same for holding and sliding) and bounce.
    pub fn surface(mut self, friction: f64, bounce: f64) -> Body {
        self.grip = friction;
        self.slide = friction;
        self.bounce = bounce;
        self
    }

    pub fn moves(&self) -> bool {
        self.inv_mass > 0.0
    }

    /// A point given on the body (in its own frame) where it is now.
    pub fn world(&self, local: V2) -> V2 {
        add(self.pos, rot(local, self.cs.0, self.cs.1))
    }

    /// A point in the world in the body's own frame.
    pub fn local(&self, p: V2) -> V2 {
        rot(sub(p, self.pos), self.cs.0, -self.cs.1)
    }

    /// The corners where they are now (polygons).
    pub fn corners(&self) -> Vec<V2> {
        match &self.shape {
            Shape::Poly { pts, .. } => pts.iter().map(|&p| self.world(p)).collect(),
            Shape::Circle(_) => Vec::new(),
        }
    }

    /// Whether the point is inside it.
    pub fn contains(&self, p: V2) -> bool {
        let q = self.local(p);
        match &self.shape {
            Shape::Circle(r) => dot(q, q) <= r * r,
            Shape::Poly { pts, normals } => pts.iter().zip(normals).all(|(v, n)| dot(sub(q, *v), *n) <= 0.0),
        }
    }

    pub fn mass(&self) -> f64 {
        if self.inv_mass > 0.0 { 1.0 / self.inv_mass } else { f64::INFINITY }
    }

    /// 1/mass of the body pushed at `r` (from its centre) along `n`.
    #[inline]
    fn w(&self, r: V2, n: V2) -> f64 {
        let c = cross(r, n);
        self.inv_mass + self.inv_inertia * c * c
    }

    /// Move it by a positional push `p` at `r` from its centre.
    #[inline]
    fn push(&mut self, r: V2, p: V2) {
        self.pos = add(self.pos, mul(p, self.inv_mass));
        self.angle += self.inv_inertia * cross(r, p);
        self.cs = (libm::cos(self.angle), libm::sin(self.angle));
    }

    /// Change its velocity by an impulse `p` at `r`.
    #[inline]
    fn kick(&mut self, r: V2, p: V2) {
        self.vel = add(self.vel, mul(p, self.inv_mass));
        self.spin += self.inv_inertia * cross(r, p);
    }

    /// The velocity of the point at `r` from its centre.
    #[inline]
    fn point_vel(&self, r: V2) -> V2 {
        add(self.vel, mul(perp(r), self.spin))
    }

    /// Its bounding box, grown by `m`.
    fn bounds(&self, m: f64) -> (V2, V2) {
        match &self.shape {
            Shape::Circle(r) => ([self.pos[0] - r - m, self.pos[1] - r - m], [self.pos[0] + r + m, self.pos[1] + r + m]),
            Shape::Poly { pts, .. } => {
                let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
                for &p in pts {
                    let q = self.world(p);
                    lo = [lo[0].min(q[0]), lo[1].min(q[1])];
                    hi = [hi[0].max(q[0]), hi[1].max(q[1])];
                }
                ([lo[0] - m, lo[1] - m], [hi[0] + m, hi[1] + m])
            }
        }
    }
}

/// The convex hull of points, counterclockwise (Andrew's monotone chain).
fn hull(pts: &[V2]) -> Vec<V2> {
    let mut p: Vec<V2> = pts.to_vec();
    p.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap_or(core::cmp::Ordering::Equal).then(a[1].partial_cmp(&b[1]).unwrap_or(core::cmp::Ordering::Equal)));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let mut h: Vec<V2> = Vec::new();
    for pass in 0..2 {
        let start = h.len();
        let it: Vec<V2> = if pass == 0 { p.clone() } else { p.iter().rev().copied().collect() };
        for q in it {
            while h.len() >= start + 2 && cross(sub(h[h.len() - 1], h[h.len() - 2]), sub(q, h[h.len() - 2])) <= 0.0 {
                h.pop();
            }
            h.push(q);
        }
        h.pop();
    }
    h
}

/// How two bodies are joined.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Link {
    /// The points coincide (a hinge, an axle).
    Pin,
    /// The points stay `len` apart (a rod).
    Rod(f64),
    /// The points are no more than `len` apart (a rope).
    Rope(f64),
}

#[derive(Clone, Copy, Debug)]
pub struct Joint {
    pub link: Link,
    pub a: usize,
    /// The other body, or None: a point fixed in the world (`at_b`).
    pub b: Option<usize>,
    /// Where on `a` (its own frame) and on `b` (its frame, or the world).
    pub at_a: V2,
    pub at_b: V2,
    /// How much it gives (compliance: metres per newton; 0 is rigid).
    pub soft: f64,
    lambda: f64,
}

impl Joint {
    /// Joined at `a`'s point `at_a` (its frame) and `b`'s `at_b` (its frame, or the world).
    pub fn new(link: Link, a: usize, at_a: V2, b: Option<usize>, at_b: V2) -> Joint {
        Joint { link, a, b, at_a, at_b, soft: 0.0, lambda: 0.0 }
    }

    pub fn soft(mut self, compliance: f64) -> Joint {
        self.soft = compliance;
        self
    }
}

/// A point where two bodies touch, kept on both (each in its own frame) through the step.
#[derive(Clone, Copy, Debug)]
struct Contact {
    a: usize,
    b: usize,
    /// The normal from `a` to `b`, in `a`'s frame.
    normal: V2,
    on_a: V2,
    on_b: V2,
    grip: f64,
    slide: f64,
    bounce: f64,
    /// This small step: the push into each other and along, and how fast they met.
    lambda_n: f64,
    lambda_t: f64,
    meet: f64,
}

/// What a step did, for the figures shown.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub pairs: usize,
    pub contacts: usize,
    pub awake: usize,
}

pub struct World {
    pub bodies: Vec<Body>,
    pub joints: Vec<Joint>,
    pub gravity: V2,
    /// Small steps a step (more: stiffer stacks and joints). 24 with 2 passes keeps a pyramid
    /// of 55 boxes within 6 mm.
    pub substeps: usize,
    /// Passes over the contacts each small step (more: steadier tall stacks).
    pub passes: usize,
    /// How far ahead contacts are looked for (the units', e.g. metres).
    pub margin: f64,
    /// The hand dragging a body: which, the point on it (its frame), where it's pulled to.
    pub hand: Option<(usize, V2, V2)>,
    /// The fastest anything may go, and what the hand holds (so a jumpy pointer can't fling
    /// things through walls).
    pub max_speed: f64,
    pub hand_speed: f64,
    contacts: Vec<Contact>,
    /// Each touching pair's contacts: (first, how many: one or two).
    manifolds: Vec<(usize, usize)>,
    order: Vec<usize>,
    /// Contacts taken backwards this small step.
    flip: bool,
    pub stats: Stats,
}

impl World {
    pub fn new(gravity: V2) -> World {
        World { bodies: Vec::new(), joints: Vec::new(), gravity, substeps: 24, passes: 2, max_speed: 60.0, hand_speed: 15.0, margin: 0.02, hand: None, contacts: Vec::new(), manifolds: Vec::new(), order: Vec::new(), flip: false, stats: Stats::default() }
    }

    pub fn add(&mut self, mut b: Body) -> usize {
        b.prev_pos = b.pos;
        b.prev_angle = b.angle;
        b.cs = (libm::cos(b.angle), libm::sin(b.angle));
        b.prev_cs = b.cs;
        self.bodies.push(b);
        self.bodies.len() - 1
    }

    pub fn join(&mut self, j: Joint) -> usize {
        self.wake(j.a);
        if let Some(b) = j.b {
            self.wake(b);
        }
        self.joints.push(j);
        self.joints.len() - 1
    }

    pub fn wake(&mut self, i: usize) {
        if let Some(b) = self.bodies.get_mut(i) {
            b.asleep = false;
            b.still = 0.0;
        }
    }

    /// The body under a point (the last added first: it's drawn on top).
    pub fn body_at(&self, p: V2) -> Option<usize> {
        (0..self.bodies.len()).rev().find(|&i| self.bodies[i].contains(p))
    }

    /// Kinetic and potential energy (against gravity, from y = 0) of the moving bodies.
    pub fn energy(&self) -> f64 {
        self.bodies
            .iter()
            .filter(|b| b.moves())
            .map(|b| {
                let m = b.mass();
                let i = if b.inv_inertia > 0.0 { 1.0 / b.inv_inertia } else { 0.0 };
                0.5 * m * dot(b.vel, b.vel) + 0.5 * i * b.spin * b.spin - m * dot(self.gravity, b.pos)
            })
            .sum()
    }

    /// Total momentum of the moving bodies.
    pub fn momentum(&self) -> V2 {
        self.bodies.iter().filter(|b| b.moves()).fold([0.0, 0.0], |m, b| add(m, mul(b.vel, b.mass())))
    }

    /// Time moves on `dt`.
    pub fn step(&mut self, dt: f64) {
        if dt <= 0.0 {
            return;
        }
        self.find_contacts(dt);
        let n = self.substeps.max(1);
        let h = dt / n as f64;
        for j in self.joints.iter_mut() {
            j.lambda = 0.0;
        }
        for _ in 0..n {
            self.substep(h);
        }
        self.settle(dt);
    }

    /// Each body's group: the moving bodies that touch or are joined (the ground and other
    /// fixed things don't join groups).
    fn groups(&self) -> Vec<usize> {
        let moves = |i: usize| self.bodies[i].moves();
        let contacts = self.contacts.iter().map(|c| (c.a, c.b));
        let joints = self.joints.iter().filter_map(|j| j.b.map(|b| (j.a, b)));
        islands(self.bodies.len(), contacts.chain(joints).filter(|&(a, b)| moves(a) && moves(b)))
    }

    fn active(&self, i: usize) -> bool {
        let b = &self.bodies[i];
        b.moves() && !b.asleep
    }

    /// The pairs whose boxes overlap (sorted along x), and where they touch.
    fn find_contacts(&mut self, dt: f64) {
        self.contacts.clear();
        self.manifolds.clear();
        let n = self.bodies.len();
        let bounds: Vec<(V2, V2)> = self.bodies.iter().map(|b| b.bounds(self.margin + len(b.vel) * dt)).collect();
        // Sort and sweep: kept from the last step, nearly in order already.
        if self.order.len() != n {
            self.order = (0..n).collect();
        }
        let ord = &mut self.order;
        for i in 1..ord.len() {
            let mut k = i;
            while k > 0 && bounds[ord[k - 1]].0[0] > bounds[ord[k]].0[0] {
                ord.swap(k - 1, k);
                k -= 1;
            }
        }
        // Every pair whose boxes overlap (bar two fixed things, and a pinned pair: they're
        // meant to overlap).
        let mut cand: Vec<(usize, usize)> = Vec::new();
        for x in 0..n {
            let i = self.order[x];
            for &j in &self.order[x + 1..] {
                if bounds[j].0[0] > bounds[i].1[0] {
                    break;
                }
                if bounds[j].0[1] > bounds[i].1[1] || bounds[i].0[1] > bounds[j].1[1] {
                    continue;
                }
                if !(self.bodies[i].moves() || self.bodies[j].moves()) {
                    continue;
                }
                if self.joints.iter().any(|jt| jt.link == Link::Pin && ((jt.a == i && jt.b == Some(j)) || (jt.a == j && jt.b == Some(i)))) {
                    continue;
                }
                cand.push((i, j));
            }
        }
        // A group of sleeping bodies touching one that's awake and moving wakes, all of it,
        // before anything is pushed (so a push travels along a row of dominoes or a cradle's
        // balls, and none is pushed into a neighbour still asleep).
        {
            let moves = |i: usize| self.bodies[i].moves();
            let joints = self.joints.iter().filter_map(|j| j.b.map(|b| (j.a, b)));
            let group = islands(n, cand.iter().copied().chain(joints).filter(|&(a, b)| moves(a) && moves(b)));
            let mut stirred = vec![false; n];
            for i in 0..n {
                if self.active(i) && self.bodies[i].still == 0.0 {
                    stirred[group[i]] = true;
                }
            }
            if let Some((h, _, _)) = self.hand {
                if h < n {
                    stirred[group[h]] = true;
                }
            }
            for i in 0..n {
                if self.bodies[i].asleep && stirred[group[i]] {
                    self.wake(i);
                }
            }
        }
        let mut pairs = 0;
        for (i, j) in cand {
            // Two asleep, or asleep beside something fixed: nothing to do.
            if !(self.active(i) || self.active(j)) {
                continue;
            }
            let (a, b) = (&self.bodies[i], &self.bodies[j]);
            pairs += 1;
            let grip = libm::sqrt(a.grip * b.grip);
            let slide = libm::sqrt(a.slide * b.slide);
            let bounce = a.bounce.max(b.bounce);
            // (Looked for as far ahead as they could close in a step.)
            let found = collide(a, b, self.margin + (len(a.vel) + len(b.vel)) * dt);
            if !found.is_empty() {
                self.manifolds.push((self.contacts.len(), found.len()));
            }
            for (normal_w, pa, pb) in found {
                let c = Contact { a: i, b: j, normal: rot(normal_w, a.cs.0, -a.cs.1), on_a: a.local(pa), on_b: b.local(pb), grip, slide, bounce, lambda_n: 0.0, lambda_t: 0.0, meet: 0.0 };
                self.contacts.push(c);
            }
        }
        self.stats.pairs = pairs;
        self.stats.contacts = self.contacts.len();
    }

    fn substep(&mut self, h: f64) {
        let g = self.gravity;
        // Move each body by its velocity.
        for b in self.bodies.iter_mut() {
            b.prev_pos = b.pos;
            b.prev_angle = b.angle;
            b.prev_cs = b.cs;
            if b.moves() && !b.asleep {
                b.vel = add(b.vel, mul(g, h));
                b.pos = add(b.pos, mul(b.vel, h));
                b.angle += b.spin * h;
                b.cs = (libm::cos(b.angle), libm::sin(b.angle));
            }
        }
        // How fast each contact's points are meeting (for bounce), before they're pushed.
        for k in 0..self.contacts.len() {
            let c = self.contacts[k];
            let (a, b) = (&self.bodies[c.a], &self.bodies[c.b]);
            let n = rot(c.normal, a.cs.0, a.cs.1);
            let (ra, rb) = (rot(c.on_a, a.cs.0, a.cs.1), rot(c.on_b, b.cs.0, b.cs.1));
            let v = sub(b.point_vel(rb), a.point_vel(ra));
            let ct = &mut self.contacts[k];
            ct.meet = dot(v, n);
            ct.lambda_n = 0.0;
            ct.lambda_t = 0.0;
        }
        // Contacts and joints in turn, each pass (two contact passes before the joints would
        // shove a hanging ball's neighbours twice for each pull back by its rod).
        for _ in 0..self.passes {
            self.flip = !self.flip;
            self.solve_contacts();
            self.solve_joints(h);
        }
        // Velocities from how far they moved (no faster than allowed).
        let held = self.hand.map(|x| x.0);
        for (i, b) in self.bodies.iter_mut().enumerate() {
            if b.moves() && !b.asleep {
                b.vel = mul(sub(b.pos, b.prev_pos), 1.0 / h);
                b.spin = (b.angle - b.prev_angle) / h;
                let most = if held == Some(i) { self.hand_speed } else { self.max_speed };
                let v = len(b.vel);
                if v > most {
                    b.vel = mul(b.vel, most / v);
                }
            }
        }
        self.solve_velocities(h);
    }

    /// Two bodies, mutably (i != j).
    fn two(&mut self, i: usize, j: usize) -> (&mut Body, &mut Body) {
        if i < j {
            let (x, y) = self.bodies.split_at_mut(j);
            (&mut x[i], &mut y[0])
        } else {
            let (x, y) = self.bodies.split_at_mut(i);
            (&mut y[0], &mut x[j])
        }
    }

    /// The contacts in the order this small step takes them: forwards and backwards in turn,
    /// so neither end of a row is always first (which would push the whole row one way).
    fn contact_order(&self) -> Vec<usize> {
        let n = self.contacts.len();
        if self.flip { (0..n).rev().collect() } else { (0..n).collect() }
    }

    fn solve_contacts(&mut self) {
        // Overlaps first: each pair pushed apart along its normal, a pair touching at two
        // points (a box on the floor) solved at both at once, so it lands square instead of
        // rocking from one corner to the other (Box2D's block solver, here for positions).
        let pairs: Vec<(usize, usize)> = if self.flip { self.manifolds.iter().rev().copied().collect() } else { self.manifolds.clone() };
        for (first, count) in pairs {
            let c = self.contacts[first];
            let (a, b) = self.two(c.a, c.b);
            let n = rot(c.normal, a.cs.0, a.cs.1);
            let (wa_on, wb_on) = (a.moves() && !a.asleep, b.moves() && !b.asleep);
            if !(wa_on || wb_on) {
                continue;
            }
            // Each point's arms and overlap.
            let mut ra = [[0.0f64; 2]; 2];
            let mut rb = [[0.0f64; 2]; 2];
            let mut depth = [0.0f64; 2];
            for k in 0..count {
                let ck = self.contacts[first + k];
                let (a, b) = (&self.bodies[ck.a], &self.bodies[ck.b]);
                ra[k] = rot(ck.on_a, a.cs.0, a.cs.1);
                rb[k] = rot(ck.on_b, b.cs.0, b.cs.1);
                depth[k] = -dot(sub(add(b.pos, rb[k]), add(a.pos, ra[k])), n);
            }
            let (a, b) = (&self.bodies[c.a], &self.bodies[c.b]);
            // How a push at point i moves point j along n.
            let k_ij = |i: usize, j: usize| -> f64 {
                let mut v = 0.0;
                if wa_on {
                    v += a.inv_mass + a.inv_inertia * cross(ra[i], n) * cross(ra[j], n);
                }
                if wb_on {
                    v += b.inv_mass + b.inv_inertia * cross(rb[i], n) * cross(rb[j], n);
                }
                v
            };
            let mut dl = [0.0f64; 2];
            if count == 2 && depth[0] > 0.0 && depth[1] > 0.0 {
                let (k11, k22, k12) = (k_ij(0, 0), k_ij(1, 1), k_ij(0, 1));
                let det = k11 * k22 - k12 * k12;
                if det > 1e-9 * k11 * k22 {
                    dl = [(k22 * depth[0] - k12 * depth[1]) / det, (k11 * depth[1] - k12 * depth[0]) / det];
                }
                // (One of them pulling instead of pushing: that one lets go, the other alone.)
                if dl[0] < 0.0 || dl[1] < 0.0 || det <= 1e-9 * k11 * k22 {
                    let one = if depth[0] / k11 >= depth[1] / k22 { 0 } else { 1 };
                    dl = [0.0, 0.0];
                    dl[one] = depth[one] / if one == 0 { k11 } else { k22 };
                }
            } else {
                for k in 0..count {
                    if depth[k] > 0.0 {
                        let kk = k_ij(k, k);
                        if kk > 0.0 {
                            dl[k] = depth[k] / kk;
                        }
                    }
                }
            }
            let (a, b) = self.two(c.a, c.b);
            for k in 0..count {
                if dl[k] <= 0.0 {
                    continue;
                }
                let p = mul(n, dl[k]);
                if wa_on {
                    a.push(ra[k], mul(p, -1.0));
                }
                if wb_on {
                    b.push(rb[k], p);
                }
            }
            for k in 0..count {
                self.contacts[first + k].lambda_n += dl[k];
            }
        }
        let order = self.contact_order();
        // Then holding still: where a pair was pushed apart, the slip along the surface since
        // the small step began is undone while that push stays under grip times the push
        // into it.
        for &k in &order {
            let c = self.contacts[k];
            if c.lambda_n <= 0.0 {
                continue;
            }
            let (a, b) = self.two(c.a, c.b);
            let n = rot(c.normal, a.cs.0, a.cs.1);
            let (ra, rb) = (rot(c.on_a, a.cs.0, a.cs.1), rot(c.on_b, b.cs.0, b.cs.1));
            let (pa, pb) = (add(a.pos, ra), add(b.pos, rb));
            let (pa0, pb0) = (add(a.prev_pos, rot(c.on_a, a.prev_cs.0, a.prev_cs.1)), add(b.prev_pos, rot(c.on_b, b.prev_cs.0, b.prev_cs.1)));
            let d = sub(sub(pa, pa0), sub(pb, pb0));
            let dt = sub(d, mul(n, dot(d, n)));
            let slip = len(dt);
            if slip <= 1e-9 {
                continue;
            }
            let t = mul(dt, 1.0 / slip);
            let (wa, wb) = (if a.asleep { 0.0 } else { a.w(ra, t) }, if b.asleep { 0.0 } else { b.w(rb, t) });
            if wa + wb <= 0.0 {
                continue;
            }
            let dlt = slip / (wa + wb);
            if c.lambda_t + dlt < c.grip * c.lambda_n {
                let p = mul(t, dlt);
                if wa > 0.0 {
                    a.push(ra, mul(p, -1.0));
                }
                if wb > 0.0 {
                    b.push(rb, p);
                }
                self.contacts[k].lambda_t += dlt;
            }
        }
    }

    fn solve_joints(&mut self, h: f64) {
        let mut joints = core::mem::take(&mut self.joints);
        // The hand, as a soft pin to the world.
        let mut hand: Vec<Joint> = self.hand.map(|(i, at, to)| Joint { link: Link::Pin, a: i, b: None, at_a: at, at_b: to, soft: 1e-4, lambda: 0.0 }).into_iter().collect();
        for j in joints.iter_mut().chain(hand.iter_mut()) {
            if j.a >= self.bodies.len() {
                continue;
            }
            let pa = self.bodies[j.a].world(j.at_a);
            let pb = match j.b {
                Some(b) if b < self.bodies.len() => self.bodies[b].world(j.at_b),
                Some(_) => continue,
                None => j.at_b,
            };
            let d = sub(pb, pa);
            let dist = len(d);
            let c = match j.link {
                Link::Pin => dist,
                Link::Rod(l) => dist - l,
                Link::Rope(l) => (dist - l).max(0.0),
            };
            if c.abs() < 1e-9 || dist < 1e-9 {
                continue;
            }
            let n = mul(d, 1.0 / dist);
            let ra = sub(pa, self.bodies[j.a].pos);
            let wa = if self.bodies[j.a].moves() { self.bodies[j.a].w(ra, n) } else { 0.0 };
            let (rb, wb) = match j.b {
                Some(b) => {
                    let rb = sub(pb, self.bodies[b].pos);
                    (rb, if self.bodies[b].moves() { self.bodies[b].w(rb, n) } else { 0.0 })
                }
                None => ([0.0, 0.0], 0.0),
            };
            let alpha = j.soft / (h * h);
            if wa + wb + alpha <= 0.0 {
                continue;
            }
            let dl = (c - alpha * j.lambda) / (wa + wb + alpha);
            j.lambda += dl;
            let p = mul(n, dl);
            if wa > 0.0 {
                self.bodies[j.a].asleep = false;
                self.bodies[j.a].push(ra, p);
            }
            if let (Some(b), true) = (j.b, wb > 0.0) {
                self.bodies[b].asleep = false;
                self.bodies[b].push(rb, mul(p, -1.0));
            }
        }
        self.joints = joints;
    }

    fn solve_velocities(&mut self, h: f64) {
        let g = len(self.gravity);
        let subs = self.substeps as f64;
        for k in 0..self.contacts.len() {
            let c = self.contacts[k];
            if c.lambda_n <= 0.0 {
                continue;
            }
            let (a, b) = self.two(c.a, c.b);
            let n = rot(c.normal, a.cs.0, a.cs.1);
            let (ra, rb) = (rot(c.on_a, a.cs.0, a.cs.1), rot(c.on_b, b.cs.0, b.cs.1));
            let wa_on = !(a.asleep || !a.moves());
            let wb_on = !(b.asleep || !b.moves());
            // Bounce, from how fast they met (none for slow touches, so things settle): the
            // speed apart they leave with.
            let v = sub(b.point_vel(rb), a.point_vel(ra));
            let vn = dot(v, n);
            // (Slower than gravity adds in a whole step: no bounce, so a stack doesn't tremble.)
            let e = if c.meet.abs() <= 2.0 * g * h * subs { 0.0 } else { c.bounce };
            let dvn = -vn + (-e * c.meet).max(0.0);
            let wn = (if wa_on { a.w(ra, n) } else { 0.0 }) + (if wb_on { b.w(rb, n) } else { 0.0 });
            // (The push into each other this small step: the positions' and this.)
            let mut pressed = c.lambda_n / h;
            if wn > 0.0 && dvn.abs() > 1e-9 {
                pressed += dvn / wn;
                let p = mul(n, dvn / wn);
                if wa_on {
                    a.kick(ra, mul(p, -1.0));
                }
                if wb_on {
                    b.kick(rb, p);
                }
            }
            // Sliding: friction's impulse against the slip, at most slide times the push into
            // the surface (its impulse this small step: the positions' lambda / h and the
            // bounce's), and no more than stops it.
            let v = sub(b.point_vel(rb), a.point_vel(ra));
            let vt = sub(v, mul(n, dot(v, n)));
            let speed_t = len(vt);
            if speed_t > 1e-9 {
                let t = mul(vt, 1.0 / speed_t);
                let wt = (if wa_on { a.w(ra, t) } else { 0.0 }) + (if wb_on { b.w(rb, t) } else { 0.0 });
                if wt > 0.0 {
                    let size = (c.slide * pressed.max(0.0)).min(speed_t / wt);
                    let p = mul(t, -size);
                    if wa_on {
                        a.kick(ra, mul(p, -1.0));
                    }
                    if wb_on {
                        b.kick(rb, p);
                    }
                }
            }
        }
    }

    /// A group of bodies all still for half a second falls asleep together.
    fn settle(&mut self, dt: f64) {
        let held = self.hand.map(|h| h.0);
        for (i, b) in self.bodies.iter_mut().enumerate() {
            if !b.moves() || b.asleep {
                continue;
            }
            // (Box2D's: 5 cm a second and 2 degrees.)
            if len(b.vel) < 0.05 && b.spin.abs() < 0.035 && held != Some(i) {
                b.still += dt;
            } else {
                b.still = 0.0;
            }
        }
        let n = self.bodies.len();
        let group = self.groups();
        // Each group's stillest time is its least.
        let mut least = vec![f64::MAX; n];
        for i in 0..n {
            if self.bodies[i].moves() && !self.bodies[i].asleep {
                least[group[i]] = least[group[i]].min(self.bodies[i].still);
            }
        }
        let mut awake = 0;
        for i in 0..n {
            let b = &mut self.bodies[i];
            if !b.moves() || b.asleep {
                continue;
            }
            if least[group[i]] > 0.5 && least[group[i]] != f64::MAX {
                b.asleep = true;
                b.vel = [0.0, 0.0];
                b.spin = 0.0;
            } else {
                awake += 1;
            }
        }
        self.stats.awake = awake;
    }
}

/// The groups of moving bodies that touch or are joined (union-find): each body's group.
fn islands(n: usize, links: impl Iterator<Item = (usize, usize)>) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for (a, b) in links {
        let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
        if ra != rb {
            parent[ra.max(rb)] = ra.min(rb);
        }
    }
    (0..n).map(|i| root(&mut parent, i)).collect()
}

/// Where two bodies touch (or nearly: within `margin`): the normal from `a` to `b`, and each
/// touching point on `a` and on `b`, in the world.
fn collide(a: &Body, b: &Body, margin: f64) -> Vec<(V2, V2, V2)> {
    match (&a.shape, &b.shape) {
        (Shape::Circle(ra), Shape::Circle(rb)) => {
            let d = sub(b.pos, a.pos);
            let dist = len(d);
            if dist > ra + rb + margin {
                return Vec::new();
            }
            let n = if dist > 1e-9 { mul(d, 1.0 / dist) } else { [0.0, 1.0] };
            vec![(n, add(a.pos, mul(n, *ra)), sub(b.pos, mul(n, *rb)))]
        }
        (Shape::Poly { .. }, Shape::Circle(_)) => poly_circle(a, b, margin).into_iter().collect(),
        (Shape::Circle(_), Shape::Poly { .. }) => poly_circle(b, a, margin).into_iter().map(|(n, pp, pc)| (mul(n, -1.0), pc, pp)).collect(),
        (Shape::Poly { .. }, Shape::Poly { .. }) => poly_poly(a, b, margin),
    }
}

/// A polygon and a circle: the normal from the polygon, the point on it, the point on the
/// circle.
fn poly_circle(p: &Body, c: &Body, margin: f64) -> Option<(V2, V2, V2)> {
    let (Shape::Poly { pts, normals }, Shape::Circle(r)) = (&p.shape, &c.shape) else { return None };
    let q = p.local(c.pos);
    // The side the centre is furthest outside of.
    let (mut best, mut sep) = (0, f64::MIN);
    for (k, (v, n)) in pts.iter().zip(normals).enumerate() {
        let s = dot(sub(q, *v), *n);
        if s > sep {
            sep = s;
            best = k;
        }
    }
    if sep > r + margin {
        return None;
    }
    let (v1, v2) = (pts[best], pts[(best + 1) % pts.len()]);
    // Inside: straight out through that side. Outside: towards the nearest point of it.
    let (n_local, on_poly) = if sep <= 0.0 {
        (normals[best], sub(q, mul(normals[best], sep)))
    } else {
        let e = sub(v2, v1);
        let t = (dot(sub(q, v1), e) / dot(e, e).max(1e-12)).clamp(0.0, 1.0);
        let near = add(v1, mul(e, t));
        let d = sub(q, near);
        let l = len(d);
        if l > r + margin {
            return None;
        }
        (if l > 1e-9 { mul(d, 1.0 / l) } else { normals[best] }, near)
    };
    let n = rot(n_local, p.cs.0, p.cs.1);
    Some((n, p.world(on_poly), sub(c.pos, mul(n, *r))))
}

/// The side of `a` (index, outward normal in the world) along which `b` is furthest out,
/// and how far.
fn max_separation(a: &Body, b: &Body) -> (usize, f64) {
    let (Shape::Poly { pts: pa, normals: na }, Shape::Poly { pts: pb, .. }) = (&a.shape, &b.shape) else { return (0, f64::MIN) };
    let bw: Vec<V2> = pb.iter().map(|&p| b.world(p)).collect();
    let (mut best, mut sep) = (0, f64::MIN);
    for k in 0..pa.len() {
        let n = rot(na[k], a.cs.0, a.cs.1);
        let v = a.world(pa[k]);
        // The deepest corner of b behind this side.
        let s = bw.iter().fold(f64::MAX, |m, &q| m.min(dot(sub(q, v), n)));
        if s > sep {
            sep = s;
            best = k;
        }
    }
    (best, sep)
}

/// Two polygons: the separating axis test, then the incident side clipped against the
/// reference side (up to two points).
fn poly_poly(a: &Body, b: &Body, margin: f64) -> Vec<(V2, V2, V2)> {
    let (ia, sa) = max_separation(a, b);
    if sa > margin {
        return Vec::new();
    }
    let (ib, sb) = max_separation(b, a);
    if sb > margin {
        return Vec::new();
    }
    // The reference side: a's unless b's is clearly better (a little bias keeps it from
    // flickering between the two).
    let (rf, inc, side, flip) = if sb > sa + 0.001 { (b, a, ib, true) } else { (a, b, ia, false) };
    let (Shape::Poly { pts: rp, normals: rn }, Shape::Poly { pts: ip, normals: inn }) = (&rf.shape, &inc.shape) else { return Vec::new() };
    let n = rot(rn[side], rf.cs.0, rf.cs.1);
    let v1 = rf.world(rp[side]);
    let v2 = rf.world(rp[(side + 1) % rp.len()]);
    // The incident side: the one of the other polygon facing most against n.
    let mut ie = 0;
    let mut most = f64::MAX;
    for k in 0..ip.len() {
        let d = dot(rot(inn[k], inc.cs.0, inc.cs.1), n);
        if d < most {
            most = d;
            ie = k;
        }
    }
    let mut cps = [inc.world(ip[ie]), inc.world(ip[(ie + 1) % ip.len()])];
    // Clip against the reference side's ends.
    let t = sub(v2, v1);
    let tl = len(t).max(1e-12);
    let t = mul(t, 1.0 / tl);
    let clip = |cps: &mut [V2; 2], dir: V2, off: f64| -> bool {
        let d0 = dot(cps[0], dir) - off;
        let d1 = dot(cps[1], dir) - off;
        if d0 > 0.0 && d1 > 0.0 {
            return false;
        }
        if d0 > 0.0 {
            cps[0] = add(cps[0], mul(sub(cps[1], cps[0]), d0 / (d0 - d1)));
        } else if d1 > 0.0 {
            cps[1] = add(cps[1], mul(sub(cps[0], cps[1]), d1 / (d1 - d0)));
        }
        true
    };
    if !clip(&mut cps, mul(t, -1.0), -dot(v1, t)) || !clip(&mut cps, t, dot(v2, t)) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for &q in &cps {
        let s = dot(sub(q, v1), n);
        if s <= margin {
            // On the reference side, and the incident corner.
            let on_ref = sub(q, mul(n, s));
            if flip {
                out.push((mul(n, -1.0), q, on_ref));
            } else {
                out.push((n, on_ref, q));
            }
        }
    }
    out
}
