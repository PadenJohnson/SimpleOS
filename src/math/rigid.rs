//! Solid things in a plane that fall, slide, roll, stack, bounce and are joined together:
//! rigid bodies (circles, convex polygons, and segments and capsules: a line with a rounded
//! thickness), for games, the Experiments and anything else that wants things to behave as
//! they would.
//!
//! The same way the mathematics core moves cloth and water (`pbd`, `pbf`): many small steps,
//! and in each the bodies moved by their velocities first, then nudged apart where they
//! overlap and together where they're joined, their velocities taken from how far they
//! moved (rigid bodies by position-based dynamics: Müller, Macklin, Chentanez, Jeschke and
//! Kim, "Detailed Rigid Body Simulation with Extended Position Based Dynamics", 2020). A
//! stack of boxes stands still without the jitter of solvers that work on velocities alone,
//! and a stiff joint is as stiff as asked whatever the step.
//!
//! - Contacts: the pairs are found once a step (pairs whose boxes overlap, sorted along x:
//!   sweep and prune), each pair's touching points by the separating axis test (a face
//!   clipped against the other, up to two points; round corners and ends by the nearest
//!   points of the two edges), kept on the bodies so each small step measures how far they
//!   now overlap. A little ahead ("speculative") so quick things don't pass through thin
//!   ones. Where a circle is one of the pair, the touching point is found afresh every small
//!   step: a ball rolling over a corner, or along a wall made of pieces, follows the shape
//!   and not the plane it first met.
//! - Friction as Coulomb said: held still while the push along the surface is under μ times
//!   the push into it (`grip`), sliding against it otherwise (`slide`); bounce
//!   (restitution) from how fast they met, none for slow touches so things come to rest; and
//!   a little resistance to rolling where asked (`roll`), so a ball on a floor stops.
//! - Joints: a pin (two bodies turning about a shared point, or one about a point in the
//!   world), a rod or a rope (a distance kept, or only not exceeded), and a hand that drags a
//!   body (a soft pin to the pointer). Each can be given softness (compliance).
//! - Bodies that are moved by the program rather than by forces (`kinematic`: a flipper, a
//!   lift) push what they meet and aren't pushed back; a body can be a gate that stops things
//!   one way only, a sensor that only reports, or switched off for a while.
//! - What met what, how fast and how hard, is listed after each step (`hits`): for sounds
//!   and scores.
//! - Groups of bodies that have been still for half a second sleep (and cost nothing) till
//!   something touches them.
//!
//! In double precision: a body resting on the floor sinks a few micrometres each small step
//! before it's pushed back, below what single precision can tell apart a few metres from
//! the origin (friction, which follows that push, came out a tenth off). Units are the
//! caller's; metres, kilograms and seconds with gravity 9.81 are natural (`World::new`), and
//! any other length unit can be said (`World::with_unit`). Only `core`, `alloc` and `libm`.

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

/// The nearest point of segment ab to p.
fn nearest_on(p: V2, a: V2, b: V2) -> V2 {
    let e = sub(b, a);
    let l2 = dot(e, e);
    if l2 <= 1e-24 {
        return a;
    }
    add(a, mul(e, (dot(sub(p, a), e) / l2).clamp(0.0, 1.0)))
}

/// The nearest points of two segments (p1 q1 and p2 q2): one on each.
fn nearest_between(p1: V2, q1: V2, p2: V2, q2: V2) -> (V2, V2) {
    let (d1, d2, r) = (sub(q1, p1), sub(q2, p2), sub(p1, p2));
    let (a, e, f) = (dot(d1, d1), dot(d2, d2), dot(d2, r));
    let (s, t);
    if a <= 1e-24 && e <= 1e-24 {
        return (p1, p2);
    }
    if a <= 1e-24 {
        s = 0.0;
        t = (f / e).clamp(0.0, 1.0);
    } else {
        let c = dot(d1, r);
        if e <= 1e-24 {
            t = 0.0;
            s = (-c / a).clamp(0.0, 1.0);
        } else {
            let b = dot(d1, d2);
            let den = a * e - b * b;
            let mut s0 = if den > 1e-12 * a * e { ((b * f - c * e) / den).clamp(0.0, 1.0) } else { 0.0 };
            let mut t0 = (b * s0 + f) / e;
            if t0 < 0.0 {
                t0 = 0.0;
                s0 = (-c / a).clamp(0.0, 1.0);
            } else if t0 > 1.0 {
                t0 = 1.0;
                s0 = ((b - c) / a).clamp(0.0, 1.0);
            }
            s = s0;
            t = t0;
        }
    }
    (add(p1, mul(d1, s)), add(p2, mul(d2, t)))
}

/// A body's outline, around its centre of mass.
#[derive(Clone, Debug)]
pub enum Shape {
    Circle(f64),
    /// Corners counterclockwise, convex, and each side's outward normal; made thicker all
    /// round by `radius` (0: sharp corners). Two corners are a segment (a wall) or, with a
    /// radius, a capsule.
    Poly { pts: Vec<V2>, normals: Vec<V2>, radius: f64 },
}

impl Shape {
    /// Area and second moment of area about the centre (per unit density).
    fn mass_props(&self) -> (f64, f64) {
        match self {
            Shape::Circle(r) => {
                let a = core::f64::consts::PI * r * r;
                (a, a * r * r / 2.0)
            }
            Shape::Poly { pts, radius, .. } if pts.len() == 2 => {
                // A capsule: a rectangle and two half discs.
                let (l, r) = (len(sub(pts[1], pts[0])), *radius);
                let pi = core::f64::consts::PI;
                let rect = 2.0 * r * l;
                let half = pi * r * r / 2.0;
                let d = l / 2.0 + 4.0 * r / (3.0 * pi);
                let i = rect * (l * l + 4.0 * r * r) / 12.0 + 2.0 * ((pi / 4.0 - 8.0 / (9.0 * pi)) * r * r * r * r + half * d * d);
                (rect + 2.0 * half, i)
            }
            Shape::Poly { pts, radius, .. } => {
                let (mut area, mut i, mut around) = (0.0, 0.0, 0.0);
                for k in 0..pts.len() {
                    let (p, q) = (pts[k], pts[(k + 1) % pts.len()]);
                    let c = cross(p, q);
                    area += c / 2.0;
                    i += c * (dot(p, p) + dot(p, q) + dot(q, q)) / 12.0;
                    around += len(sub(q, p));
                }
                if *radius > 0.0 && area > 0.0 {
                    // (Rounded: the band round it added; its inertia grown as its area
                    // squared, near enough.)
                    let grown = area + around * radius + core::f64::consts::PI * radius * radius;
                    i *= (grown / area) * (grown / area);
                    area = grown;
                }
                (area, i)
            }
        }
    }

    /// How far it reaches from its centre.
    fn reach(&self) -> f64 {
        match self {
            Shape::Circle(r) => *r,
            Shape::Poly { pts, radius, .. } => pts.iter().fold(0.0f64, |m, p| m.max(len(*p))) + radius,
        }
    }

    /// How round it is: a circle's radius, a polygon's or capsule's rounding.
    pub fn radius(&self) -> f64 {
        match self {
            Shape::Circle(r) => *r,
            Shape::Poly { radius, .. } => *radius,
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
    /// 1/mass and 1/moment of inertia (0: forces don't move it: the ground, walls, and
    /// kinematic bodies).
    pub inv_mass: f64,
    pub inv_inertia: f64,
    /// Coulomb's friction (holding still, and sliding), and bounce (0: none, 1: all).
    pub grip: f64,
    pub slide: f64,
    pub bounce: f64,
    /// Resistance to rolling, as a length (the normal force times this is the torque against
    /// the turning): 0 for none.
    pub roll: f64,
    /// What the caller wants to know it by (a colour, a game's piece).
    pub tag: u32,
    /// Moved by its `vel` and `spin` as the program sets them, whatever it meets (with no
    /// mass of its own: `inv_mass` 0).
    pub kinematic: bool,
    /// Not there for now: nothing meets it and it doesn't move.
    pub off: bool,
    /// It reports what overlaps it (`World::hits`) without stopping it.
    pub sensor: bool,
    /// It stops only what moves this way against it (a gate: things pass the other way).
    pub one_way: Option<V2>,
    /// Bodies of the same family (not 0) don't meet each other.
    pub family: u32,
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
            roll: 0.0,
            tag: 0,
            kinematic: false,
            off: false,
            sensor: false,
            one_way: None,
            family: 0,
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
        Body::rounded(pts, 0.0, density)
    }

    /// A convex polygon made thicker all round by `radius` (its corners rounded).
    pub fn rounded(pts: &[V2], radius: f64, density: f64) -> Body {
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
        } else if !pts.is_empty() {
            // (A segment: its middle.)
            c = mul(pts.iter().fold([0.0, 0.0], |s, p| add(s, *p)), 1.0 / pts.len() as f64);
        }
        for p in pts.iter_mut() {
            *p = sub(*p, c);
        }
        Body::with(Shape::Poly { normals: side_normals(&pts), pts, radius }, density)
    }

    /// A capsule `length` long between the middles of its round ends, of radius `r`, lying
    /// along x.
    pub fn capsule(length: f64, r: f64, density: f64) -> Body {
        let pts = vec![[-length / 2.0, 0.0], [length / 2.0, 0.0]];
        Body::with(Shape::Poly { normals: side_normals(&pts), pts, radius: r }, density)
    }

    /// A wall from `a` to `b` (as they are in the world: the body is at the origin), `r`
    /// thick each side (0: a line), fixed.
    pub fn segment(a: V2, b: V2, r: f64) -> Body {
        let pts = vec![a, b];
        Body::with(Shape::Poly { normals: side_normals(&pts), pts, radius: r }, 1.0).fixed()
    }

    /// It doesn't move (the ground, a wall, a peg).
    pub fn fixed(mut self) -> Body {
        self.inv_mass = 0.0;
        self.inv_inertia = 0.0;
        self
    }

    /// The program moves it (by its `vel` and `spin`); it pushes what it meets.
    pub fn kinematic(mut self) -> Body {
        self.inv_mass = 0.0;
        self.inv_inertia = 0.0;
        self.kinematic = true;
        self
    }

    /// It reports what overlaps it without stopping it.
    pub fn sensor(mut self) -> Body {
        self.sensor = true;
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

    /// Resistance to rolling (a length: a hundredth of a ball's radius is a hard ball on a
    /// hard floor, a tenth a soft one).
    pub fn rolling(mut self, roll: f64) -> Body {
        self.roll = roll;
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

    /// Put it somewhere at once (a ball back at its start): no pushing on the way.
    pub fn place(&mut self, pos: V2, angle: f64) {
        self.pos = pos;
        self.angle = angle;
        self.cs = (libm::cos(angle), libm::sin(angle));
        self.prev_pos = pos;
        self.prev_angle = angle;
        self.prev_cs = self.cs;
    }

    /// The corners where they are now (polygons, segments and capsules).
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
            Shape::Poly { pts, normals, radius } => {
                if pts.len() >= 3 && pts.iter().zip(normals).all(|(v, n)| dot(sub(q, *v), *n) <= 0.0) {
                    return true;
                }
                // (Within the rounding of its outline.)
                *radius > 0.0 && (0..pts.len()).any(|k| len(sub(q, nearest_on(q, pts[k], pts[(k + 1) % pts.len()]))) <= *radius)
            }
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

    /// How far any point of it can go in `dt`.
    fn travel(&self, dt: f64) -> f64 {
        (len(self.vel) + self.spin.abs() * self.shape.reach()) * dt
    }

    /// Its bounding box, grown by `m` (nothing, if it's off).
    fn bounds(&self, m: f64) -> (V2, V2) {
        if self.off {
            return ([f64::MAX; 2], [f64::MIN; 2]);
        }
        match &self.shape {
            Shape::Circle(r) => ([self.pos[0] - r - m, self.pos[1] - r - m], [self.pos[0] + r + m, self.pos[1] + r + m]),
            Shape::Poly { pts, radius, .. } => {
                let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
                for &p in pts {
                    let q = self.world(p);
                    lo = [lo[0].min(q[0]), lo[1].min(q[1])];
                    hi = [hi[0].max(q[0]), hi[1].max(q[1])];
                }
                let m = m + radius;
                ([lo[0] - m, lo[1] - m], [hi[0] + m, hi[1] + m])
            }
        }
    }
}

/// Each side's outward normal (corners counterclockwise; a segment has two sides).
fn side_normals(pts: &[V2]) -> Vec<V2> {
    (0..pts.len())
        .map(|k| {
            let e = sub(pts[(k + 1) % pts.len()], pts[k]);
            let l = len(e).max(1e-12);
            [e[1] / l, -e[0] / l]
        })
        .collect()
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
    roll: f64,
    /// Found afresh each small step (a circle is one of the two), looking this far ahead;
    /// not touching this small step; only reported, not pushed.
    live: bool,
    look: f64,
    apart: bool,
    sensor: bool,
    /// This small step: the push into each other and along, and how fast they met.
    lambda_n: f64,
    lambda_t: f64,
    meet: f64,
    /// Over the whole step, for `hits`: they touched, the fastest they met, the push in all.
    touched: bool,
    hit_speed: f64,
    hit_push: f64,
}

/// Two bodies met during the last step.
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub a: usize,
    pub b: usize,
    /// From `a` to `b`, and where (in the world, at the step's end).
    pub normal: V2,
    pub point: V2,
    /// How fast they came together, and the push between them in all (an impulse: mass times
    /// speed); both 0 for a sensor.
    pub speed: f64,
    pub push: f64,
}

/// What a step did, for the figures shown.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub pairs: usize,
    pub contacts: usize,
    pub awake: usize,
    /// How many times the brake has had to act (a group had more energy after a step than
    /// the laws allow), and how much it took out in all.
    pub braked: usize,
    pub shed: f64,
}

/// How two bodies' surfaces combine: (grip, slide, bounce). The usual: the friction's
/// geometric mean, the bouncier's bounce.
pub fn usual_mix(a: &Body, b: &Body) -> (f64, f64, f64) {
    (libm::sqrt(a.grip * b.grip), libm::sqrt(a.slide * b.slide), a.bounce.max(b.bounce))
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
    /// Still things fall asleep (below this speed, for half a second).
    pub sleeps: bool,
    pub sleep_speed: f64,
    /// The brake (`math::laws::ease`): a group that ends a step with more energy of motion
    /// than it began with and gained by falling has the extra taken out. It's a guard: it
    /// doesn't act while all is well (`stats.braked` counts), and nothing can fly apart.
    pub brake: bool,
    /// How two bodies' surfaces combine (`usual_mix`, or the game's own).
    pub mix: fn(&Body, &Body) -> (f64, f64, f64),
    /// What met during the last step.
    pub hits: Vec<Hit>,
    contacts: Vec<Contact>,
    /// Each touching pair's contacts: (first, how many: one or two).
    manifolds: Vec<(usize, usize)>,
    order: Vec<usize>,
    /// Contacts taken backwards this small step.
    flip: bool,
    pub stats: Stats,
}

impl World {
    /// A world in metres.
    pub fn new(gravity: V2) -> World {
        World::with_unit(gravity, 1.0)
    }

    /// A world whose unit of length isn't the metre: `unit` of them make a metre (1000 for
    /// millimetres), so that what counts as "near", "slow" and "fast" keeps its meaning.
    pub fn with_unit(gravity: V2, unit: f64) -> World {
        World {
            bodies: Vec::new(),
            joints: Vec::new(),
            gravity,
            substeps: 24,
            passes: 2,
            margin: 0.02 * unit,
            hand: None,
            max_speed: 60.0 * unit,
            hand_speed: 15.0 * unit,
            sleeps: true,
            sleep_speed: 0.05 * unit,
            brake: true,
            mix: usual_mix,
            hits: Vec::new(),
            contacts: Vec::new(),
            manifolds: Vec::new(),
            order: Vec::new(),
            flip: false,
            stats: Stats::default(),
        }
    }

    pub fn add(&mut self, mut b: Body) -> usize {
        b.prev_pos = b.pos;
        b.prev_angle = b.angle;
        b.cs = (libm::cos(b.angle), libm::sin(b.angle));
        b.prev_cs = b.cs;
        self.bodies.push(b);
        self.bodies.len() - 1
    }

    /// Take a body away, with its joints. The bodies after it move down one place (joints and
    /// the hand follow; the caller's own numbers for them must too).
    pub fn remove(&mut self, i: usize) {
        if i >= self.bodies.len() {
            return;
        }
        self.bodies.remove(i);
        self.joints.retain(|j| j.a != i && j.b != Some(i));
        let down = |k: usize| if k > i { k - 1 } else { k };
        for j in self.joints.iter_mut() {
            j.a = down(j.a);
            j.b = j.b.map(down);
        }
        self.hand = match self.hand {
            Some((h, _, _)) if h == i => None,
            Some((h, at, to)) => Some((down(h), at, to)),
            None => None,
        };
        self.order.clear();
        self.contacts.clear();
        self.manifolds.clear();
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
        (0..self.bodies.len()).rev().find(|&i| !self.bodies[i].off && self.bodies[i].contains(p))
    }

    /// Kinetic and potential energy (against gravity, from the origin) of the moving bodies.
    pub fn energy(&self) -> f64 {
        self.bodies
            .iter()
            .filter(|b| b.moves() && !b.off)
            .map(|b| {
                let m = b.mass();
                let i = if b.inv_inertia > 0.0 { 1.0 / b.inv_inertia } else { 0.0 };
                0.5 * m * dot(b.vel, b.vel) + 0.5 * i * b.spin * b.spin - m * dot(self.gravity, b.pos)
            })
            .sum()
    }

    /// Total momentum of the moving bodies.
    pub fn momentum(&self) -> V2 {
        self.bodies.iter().filter(|b| b.moves() && !b.off).fold([0.0, 0.0], |m, b| add(m, mul(b.vel, b.mass())))
    }

    /// Time moves on `dt`.
    pub fn step(&mut self, dt: f64) {
        self.hits.clear();
        if dt <= 0.0 {
            return;
        }
        self.find_contacts(dt);
        let group = if self.brake { self.groups() } else { Vec::new() };
        let before = self.group_energy(&group);
        let was: Vec<V2> = if self.brake { self.bodies.iter().map(|b| b.pos).collect() } else { Vec::new() };
        let n = self.substeps.max(1);
        let h = dt / n as f64;
        for j in self.joints.iter_mut() {
            j.lambda = 0.0;
        }
        for _ in 0..n {
            self.substep(h);
        }
        if self.brake {
            self.ease(&group, &before, &was);
        }
        self.report();
        self.settle(dt);
    }

    /// Each group's energy of motion, and whether the laws apply to it as they stand:
    /// nothing the program moves touches it, the hand doesn't hold it and no springy joint
    /// does (those may put energy in).
    fn group_energy(&self, group: &[usize]) -> Vec<(f64, bool, bool)> {
        // (The last: it touches something that doesn't move.)
        let mut e = vec![(0.0f64, true, false); group.len()];
        for (i, b) in self.bodies.iter().enumerate().take(group.len()) {
            if self.active(i) {
                let (m, inertia) = (b.mass(), if b.inv_inertia > 0.0 { 1.0 / b.inv_inertia } else { 0.0 });
                e[group[i]].0 += 0.5 * m * dot(b.vel, b.vel) + 0.5 * inertia * b.spin * b.spin;
            }
        }
        for c in &self.contacts {
            let (a, b) = (&self.bodies[c.a], &self.bodies[c.b]);
            if a.kinematic && c.b < group.len() {
                e[group[c.b]].1 = false;
            }
            if b.kinematic && c.a < group.len() {
                e[group[c.a]].1 = false;
            }
            if !self.active(c.a) && c.b < group.len() {
                e[group[c.b]].2 = true;
            }
            if !self.active(c.b) && c.a < group.len() {
                e[group[c.a]].2 = true;
            }
        }
        for j in &self.joints {
            if j.a < group.len() {
                if j.soft > 0.0 {
                    e[group[j.a]].1 = false;
                }
                if j.b.is_none() {
                    e[group[j.a]].2 = true;
                }
            }
        }
        if let Some((h, _, _)) = self.hand {
            if h < group.len() {
                e[group[h]].1 = false;
            }
        }
        e
    }

    /// The brake: a group whose motion has more energy than it began the step with and its
    /// bodies' falling gave them gives the extra back: every spin in it, and every
    /// velocity (measured against the group's own if it touches nothing that stands still,
    /// so its momentum stays), turned down alike. (Being lifted out of an overlap is
    /// height gained, not motion.)
    fn ease(&mut self, group: &[usize], before: &[(f64, bool, bool)], was: &[V2]) {
        let now = self.group_energy(group);
        let (mut fell, mut mass, mut push) = (vec![0.0f64; before.len()], vec![0.0f64; before.len()], vec![[0.0f64; 2]; before.len()]);
        for (i, b) in self.bodies.iter().enumerate().take(group.len()) {
            if self.active(i) {
                fell[group[i]] += (b.mass() * dot(self.gravity, sub(b.pos, was[i]))).max(0.0);
                mass[group[i]] += b.mass();
                push[group[i]] = add(push[group[i]], mul(b.vel, b.mass()));
            }
        }
        for g in 0..before.len() {
            if !before[g].1 || !now[g].1 {
                continue;
            }
            let allowed = before[g].0 + fell[g];
            // (A thousandth of the energy of motion, or what the speed things count as
            // still at would be, is neither here nor there.)
            let slack = 1e-3 * now[g].0 + 0.5 * mass[g] * self.sleep_speed * self.sleep_speed;
            let going = if now[g].2 || mass[g] <= 0.0 { [0.0, 0.0] } else { mul(push[g], 1.0 / mass[g]) };
            let inner = now[g].0 - 0.5 * mass[g] * dot(going, going);
            let Some(k) = super::laws::ease(allowed, now[g].0, inner, slack) else { continue };
            for i in 0..group.len() {
                if group[i] == g && self.active(i) {
                    let b = &mut self.bodies[i];
                    b.vel = add(going, mul(sub(b.vel, going), k));
                    b.spin *= k;
                }
            }
            self.stats.braked += 1;
            self.stats.shed += now[g].0 - allowed;
        }
    }

    /// Each body's group: the moving bodies that touch or are joined (the ground and other
    /// fixed things don't join groups).
    fn groups(&self) -> Vec<usize> {
        let moves = |i: usize| self.bodies[i].moves();
        let contacts = self.contacts.iter().filter(|c| !c.sensor).map(|c| (c.a, c.b));
        let joints = self.joints.iter().filter_map(|j| j.b.map(|b| (j.a, b)));
        islands(self.bodies.len(), contacts.chain(joints).filter(|&(a, b)| moves(a) && moves(b)))
    }

    fn active(&self, i: usize) -> bool {
        let b = &self.bodies[i];
        b.moves() && !b.asleep && !b.off
    }

    /// The pairs whose boxes overlap (sorted along x), and where they touch.
    fn find_contacts(&mut self, dt: f64) {
        self.contacts.clear();
        self.manifolds.clear();
        let n = self.bodies.len();
        let bounds: Vec<(V2, V2)> = self.bodies.iter().map(|b| b.bounds(self.margin + b.travel(dt))).collect();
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
        // The pairs pinned together (they're meant to overlap), to look up quickly.
        let mut pinned: Vec<(usize, usize)> = self.joints.iter().filter(|j| j.link == Link::Pin).filter_map(|j| j.b.map(|b| (j.a.min(b), j.a.max(b)))).collect();
        pinned.sort_unstable();
        // Every pair whose boxes overlap (bar two that forces don't move, a pinned pair, and
        // two of a family).
        let mut cand: Vec<(usize, usize)> = Vec::new();
        for x in 0..n {
            let i = self.order[x];
            if self.bodies[i].off {
                continue;
            }
            for &j in &self.order[x + 1..] {
                if bounds[j].0[0] > bounds[i].1[0] {
                    break;
                }
                if bounds[j].0[1] > bounds[i].1[1] || bounds[i].0[1] > bounds[j].1[1] {
                    continue;
                }
                let (a, b) = (&self.bodies[i], &self.bodies[j]);
                if !(a.moves() || b.moves()) || (a.family != 0 && a.family == b.family) {
                    continue;
                }
                if !pinned.is_empty() && pinned.binary_search(&(i.min(j), i.max(j))).is_ok() {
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
            // (And by something the program is moving.)
            let driven = |b: &Body| b.kinematic && (b.vel != [0.0, 0.0] || b.spin != 0.0);
            for &(i, j) in &cand {
                if driven(&self.bodies[i]) {
                    stirred[group[j]] = true;
                }
                if driven(&self.bodies[j]) {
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
            // A gate stops only what's moving its way (as it will be once gravity has had this
            // step: something resting on it is held).
            let fall = mul(self.gravity, dt);
            let passes = |gate: &Body, other: &Body| gate.one_way.is_some_and(|d| dot(sub(add(other.vel, if other.moves() { fall } else { [0.0, 0.0] }), gate.vel), d) <= 0.0);
            if passes(a, b) || passes(b, a) {
                continue;
            }
            pairs += 1;
            let (grip, slide, bounce) = (self.mix)(a, b);
            // (Looked for as far ahead as they could close in a step.)
            let look = self.margin + a.travel(dt) + b.travel(dt);
            let found = collide(a, b, look, self.margin);
            if found.count == 0 {
                continue;
            }
            let live = matches!(a.shape, Shape::Circle(_)) || matches!(b.shape, Shape::Circle(_));
            self.manifolds.push((self.contacts.len(), found.count));
            for t in &found.t[..found.count] {
                self.contacts.push(Contact {
                    a: i,
                    b: j,
                    normal: rot(t.n, a.cs.0, -a.cs.1),
                    on_a: a.local(t.pa),
                    on_b: b.local(t.pb),
                    grip,
                    slide,
                    bounce,
                    roll: a.roll.max(b.roll),
                    live,
                    look,
                    apart: false,
                    sensor: a.sensor || b.sensor,
                    lambda_n: 0.0,
                    lambda_t: 0.0,
                    meet: 0.0,
                    touched: false,
                    hit_speed: 0.0,
                    hit_push: 0.0,
                });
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
            if b.off {
                continue;
            }
            if b.moves() && !b.asleep {
                b.vel = add(b.vel, mul(g, h));
            }
            if (b.moves() && !b.asleep) || b.kinematic {
                b.pos = add(b.pos, mul(b.vel, h));
                b.angle += b.spin * h;
                b.cs = (libm::cos(b.angle), libm::sin(b.angle));
            }
        }
        // Where a circle touches now (it may have rolled on, or over a corner).
        for m in 0..self.manifolds.len() {
            let first = self.manifolds[m].0;
            let c = self.contacts[first];
            if !c.live {
                continue;
            }
            let (a, b) = (&self.bodies[c.a], &self.bodies[c.b]);
            let found = collide(a, b, c.look, self.margin);
            let ct = &mut self.contacts[first];
            if found.count > 0 {
                let t = found.t[0];
                ct.normal = rot(t.n, a.cs.0, -a.cs.1);
                ct.on_a = a.local(t.pa);
                ct.on_b = b.local(t.pb);
                ct.apart = false;
            } else {
                ct.apart = true;
            }
        }
        // How fast each contact's points are meeting (for bounce), before they're pushed.
        for k in 0..self.contacts.len() {
            let c = self.contacts[k];
            let (a, b) = (&self.bodies[c.a], &self.bodies[c.b]);
            let n = rot(c.normal, a.cs.0, a.cs.1);
            let (ra, rb) = (rot(c.on_a, a.cs.0, a.cs.1), rot(c.on_b, b.cs.0, b.cs.1));
            // (At the one place between the two points, where they'll be pushed.)
            let at = mul(add(add(a.pos, ra), add(b.pos, rb)), 0.5);
            let (ra, rb) = (sub(at, a.pos), sub(at, b.pos));
            let v = sub(b.point_vel(rb), a.point_vel(ra));
            let ct = &mut self.contacts[k];
            ct.meet = dot(v, n);
            ct.lambda_n = 0.0;
            ct.lambda_t = 0.0;
        }
        // Contacts and joints in turn, each pass (two contact passes before the joints would
        // shove a hanging ball's neighbours twice for each pull back by its rod).
        // (Backwards, then forwards, and so on: the same way every small step. Going the
        // other way round in alternate small steps leaves each a little differently short
        // of the answer, and a stack trembles: found in `rigid3`.)
        for pass in 0..self.passes.max(1) {
            self.flip = pass % 2 == 0;
            self.solve_contacts();
            self.solve_joints(h);
        }
        // Velocities from how far they moved (no faster than allowed).
        let held = self.hand.map(|x| x.0);
        for (i, b) in self.bodies.iter_mut().enumerate() {
            if b.moves() && !b.asleep && !b.off {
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

    fn solve_contacts(&mut self) {
        // Overlaps first: each pair pushed apart along its normal, a pair touching at two
        // points (a box on the floor) solved at both at once, so it lands square instead of
        // rocking from one corner to the other (Box2D's block solver, here for positions).
        // Forwards and backwards in turn, so neither end of a row is always first (which
        // would push the whole row one way).
        let pairs = self.manifolds.len();
        for step in 0..pairs {
            let (first, count) = self.manifolds[if self.flip { pairs - 1 - step } else { step }];
            let c = self.contacts[first];
            if c.apart {
                continue;
            }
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
                // (The two push on each other at one place, half way between the two
                // points: equal and opposite pushes at two places leave a twist over, and
                // the momentum of the pair's turning isn't kept. Newton's third law; the
                // checks of `math::laws` found it.)
                let at = mul(add(add(a.pos, ra[k]), add(b.pos, rb[k])), 0.5);
                ra[k] = sub(at, a.pos);
                rb[k] = sub(at, b.pos);
            }
            if c.sensor {
                // Only noted.
                for k in 0..count {
                    if depth[k] > 0.0 {
                        self.contacts[first + k].touched = true;
                    }
                }
                continue;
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
        // Then holding still: where a pair was pushed apart, the slip along the surface since
        // the small step began is undone while that push stays under grip times the push
        // into it.
        let total = self.contacts.len();
        for step in 0..total {
            let k = if self.flip { total - 1 - step } else { step };
            let c = self.contacts[k];
            if c.lambda_n <= 0.0 || c.grip <= 0.0 {
                continue;
            }
            let (a, b) = self.two(c.a, c.b);
            let n = rot(c.normal, a.cs.0, a.cs.1);
            let (ra, rb) = (rot(c.on_a, a.cs.0, a.cs.1), rot(c.on_b, b.cs.0, b.cs.1));
            let (pa, pb) = (add(a.pos, ra), add(b.pos, rb));
            let (pa0, pb0) = (add(a.prev_pos, rot(c.on_a, a.prev_cs.0, a.prev_cs.1)), add(b.prev_pos, rot(c.on_b, b.prev_cs.0, b.prev_cs.1)));
            let d = sub(sub(pa, pa0), sub(pb, pb0));
            // (Pushed at the one place between them.)
            let at = mul(add(pa, pb), 0.5);
            let (ra, rb) = (sub(at, a.pos), sub(at, b.pos));
            let dt = sub(d, mul(n, dot(d, n)));
            let slip = len(dt);
            if slip <= 1e-12 {
                continue;
            }
            let t = mul(dt, 1.0 / slip);
            let (wa, wb) = (if a.asleep || !a.moves() { 0.0 } else { a.w(ra, t) }, if b.asleep || !b.moves() { 0.0 } else { b.w(rb, t) });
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
        if self.joints.is_empty() && self.hand.is_none() {
            return;
        }
        let mut joints = core::mem::take(&mut self.joints);
        // The hand, as a soft pin to the world.
        let mut hand: Option<Joint> = self.hand.map(|(i, at, to)| Joint { link: Link::Pin, a: i, b: None, at_a: at, at_b: to, soft: 1e-4, lambda: 0.0 });
        for j in joints.iter_mut().chain(hand.iter_mut()) {
            if j.a >= self.bodies.len() || self.bodies[j.a].off {
                continue;
            }
            let pa = self.bodies[j.a].world(j.at_a);
            let pb = match j.b {
                Some(b) if b < self.bodies.len() && !self.bodies[b].off => self.bodies[b].world(j.at_b),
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
            if c.abs() < 1e-12 || dist < 1e-12 {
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
        let subs = self.substeps.max(1) as f64;
        for k in 0..self.contacts.len() {
            let c = self.contacts[k];
            if c.lambda_n <= 0.0 {
                continue;
            }
            let (a, b) = self.two(c.a, c.b);
            let n = rot(c.normal, a.cs.0, a.cs.1);
            let (ra, rb) = (rot(c.on_a, a.cs.0, a.cs.1), rot(c.on_b, b.cs.0, b.cs.1));
            // (Kicked at the one place between the two points.)
            let at = mul(add(add(a.pos, ra), add(b.pos, rb)), 0.5);
            let (ra, rb) = (sub(at, a.pos), sub(at, b.pos));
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
            if wn > 0.0 && dvn.abs() > 1e-12 {
                pressed += dvn / wn;
                let p = mul(n, dvn / wn);
                if wa_on {
                    a.kick(ra, mul(p, -1.0));
                }
                if wb_on {
                    b.kick(rb, p);
                }
            }
            let pressed = pressed.max(0.0);
            // Sliding: friction's impulse against the slip, at most slide times the push into
            // the surface (its impulse this small step: the positions' lambda / h and the
            // bounce's), and no more than stops it.
            let v = sub(b.point_vel(rb), a.point_vel(ra));
            let vt = sub(v, mul(n, dot(v, n)));
            let speed_t = len(vt);
            if speed_t > 1e-12 && c.slide > 0.0 {
                let t = mul(vt, 1.0 / speed_t);
                let wt = (if wa_on { a.w(ra, t) } else { 0.0 }) + (if wb_on { b.w(rb, t) } else { 0.0 });
                if wt > 0.0 {
                    let size = (c.slide * pressed).min(speed_t / wt);
                    let p = mul(t, -size);
                    if wa_on {
                        a.kick(ra, mul(p, -1.0));
                    }
                    if wb_on {
                        b.kick(rb, p);
                    }
                }
            }
            // Rolling: a turning force against the turning of one on the other, at most the
            // push into the surface times `roll`, and no more than stops it.
            if c.roll > 0.0 {
                let turning = b.spin - a.spin;
                let wr = (if wa_on { a.inv_inertia } else { 0.0 }) + (if wb_on { b.inv_inertia } else { 0.0 });
                if turning.abs() > 1e-12 && wr > 0.0 {
                    let twist = (c.roll * pressed).min(turning.abs() / wr) * turning.signum();
                    if wa_on {
                        a.spin += a.inv_inertia * twist;
                    }
                    if wb_on {
                        b.spin -= b.inv_inertia * twist;
                    }
                }
            }
            let ct = &mut self.contacts[k];
            ct.touched = true;
            ct.hit_speed = ct.hit_speed.max(-c.meet);
            ct.hit_push += pressed;
        }
    }

    /// What met during the step, a line for each pair.
    fn report(&mut self) {
        for &(first, count) in &self.manifolds {
            let cs = &self.contacts[first..first + count];
            if !cs.iter().any(|c| c.touched) {
                continue;
            }
            let c = cs[0];
            let a = &self.bodies[c.a];
            self.hits.push(Hit {
                a: c.a,
                b: c.b,
                normal: rot(c.normal, a.cs.0, a.cs.1),
                point: a.world(c.on_a),
                speed: cs.iter().fold(0.0f64, |m, c| m.max(c.hit_speed)),
                push: cs.iter().map(|c| c.hit_push).sum(),
            });
        }
    }

    /// A group of bodies all still for half a second falls asleep together.
    fn settle(&mut self, dt: f64) {
        let held = self.hand.map(|h| h.0);
        for (i, b) in self.bodies.iter_mut().enumerate() {
            if !b.moves() || b.asleep || b.off {
                continue;
            }
            // (Box2D's: 5 cm a second and 2 degrees.)
            if len(b.vel) < self.sleep_speed && b.spin.abs() < 0.035 && held != Some(i) {
                b.still += dt;
            } else {
                b.still = 0.0;
            }
        }
        let n = self.bodies.len();
        if !self.sleeps {
            self.stats.awake = self.bodies.iter().filter(|b| b.moves() && !b.off).count();
            return;
        }
        let group = self.groups();
        // Each group's stillest time is its least.
        let mut least = vec![f64::MAX; n];
        for i in 0..n {
            if self.active(i) {
                least[group[i]] = least[group[i]].min(self.bodies[i].still);
            }
        }
        let mut awake = 0;
        for i in 0..n {
            let b = &mut self.bodies[i];
            if !b.moves() || b.asleep || b.off {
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

/// A touching point: the normal from `a` to `b`, the point on `a` and on `b`, in the world.
#[derive(Clone, Copy, Debug)]
struct Touch {
    n: V2,
    pa: V2,
    pb: V2,
}

/// Up to two of them.
#[derive(Clone, Copy, Debug)]
struct Touches {
    count: usize,
    t: [Touch; 2],
}

impl Touches {
    const NONE: Touches = Touches { count: 0, t: [Touch { n: [0.0; 2], pa: [0.0; 2], pb: [0.0; 2] }; 2] };

    fn one(n: V2, pa: V2, pb: V2) -> Touches {
        let mut t = Touches::NONE;
        t.count = 1;
        t.t[0] = Touch { n, pa, pb };
        t
    }

    fn add(&mut self, n: V2, pa: V2, pb: V2) {
        if self.count < 2 {
            self.t[self.count] = Touch { n, pa, pb };
            self.count += 1;
        }
    }

    /// The same, seen from the other body.
    fn turned(mut self) -> Touches {
        for t in self.t[..self.count].iter_mut() {
            *t = Touch { n: mul(t.n, -1.0), pa: t.pb, pb: t.pa };
        }
        self
    }
}

/// Where two bodies touch (or nearly: within `look`). `slop` is a small length (the
/// world's margin) for telling "level" from "not quite".
fn collide(a: &Body, b: &Body, look: f64, slop: f64) -> Touches {
    match (&a.shape, &b.shape) {
        (Shape::Circle(ra), Shape::Circle(rb)) => {
            let d = sub(b.pos, a.pos);
            let dist = len(d);
            if dist > ra + rb + look {
                return Touches::NONE;
            }
            let n = if dist > 1e-12 { mul(d, 1.0 / dist) } else { [0.0, 1.0] };
            Touches::one(n, add(a.pos, mul(n, *ra)), sub(b.pos, mul(n, *rb)))
        }
        (Shape::Poly { .. }, Shape::Circle(_)) => poly_circle(a, b, look),
        (Shape::Circle(_), Shape::Poly { .. }) => poly_circle(b, a, look).turned(),
        (Shape::Poly { .. }, Shape::Poly { .. }) => poly_poly(a, b, look, slop),
    }
}

/// A polygon (or segment, or capsule) and a circle: the normal from the polygon, the point on
/// it, the point on the circle.
fn poly_circle(p: &Body, c: &Body, look: f64) -> Touches {
    let (Shape::Poly { pts, normals, radius }, Shape::Circle(r)) = (&p.shape, &c.shape) else { return Touches::NONE };
    let q = p.local(c.pos);
    let reach = r + radius + look;
    // The side the centre is furthest outside of.
    let (mut best, mut sep) = (0, f64::MIN);
    for (k, (v, n)) in pts.iter().zip(normals).enumerate() {
        let s = dot(sub(q, *v), *n);
        if s > sep {
            sep = s;
            best = k;
        }
    }
    if sep > reach {
        return Touches::NONE;
    }
    let (v1, v2) = (pts[best], pts[(best + 1) % pts.len()]);
    // Inside: straight out through that side. Outside: towards the nearest point of it.
    let (n_local, on_core) = if sep <= 0.0 && pts.len() >= 3 {
        (normals[best], sub(q, mul(normals[best], sep)))
    } else {
        let near = nearest_on(q, v1, v2);
        let d = sub(q, near);
        let l = len(d);
        if l > reach {
            return Touches::NONE;
        }
        (if l > 1e-12 { mul(d, 1.0 / l) } else { normals[best] }, near)
    };
    let n = rot(n_local, p.cs.0, p.cs.1);
    Touches::one(n, add(p.world(on_core), mul(n, *radius)), sub(c.pos, mul(n, *r)))
}

/// The side of `a` (its index) along which `b`'s corners are furthest out, and how far.
fn max_separation(a: &Body, b: &Body) -> (usize, f64) {
    let (Shape::Poly { pts: pa, normals: na, .. }, Shape::Poly { pts: pb, .. }) = (&a.shape, &b.shape) else { return (0, f64::MIN) };
    let (mut best, mut sep) = (0, f64::MIN);
    for k in 0..pa.len() {
        let n = rot(na[k], a.cs.0, a.cs.1);
        let v = a.world(pa[k]);
        // The deepest corner of b behind this side.
        let mut s = f64::MAX;
        for &q in pb {
            s = s.min(dot(sub(b.world(q), v), n));
        }
        if s > sep {
            sep = s;
            best = k;
        }
    }
    (best, sep)
}

/// Two polygons (segments and capsules among them): the separating axis test, then the
/// incident side clipped against the reference side (up to two points); where the sides
/// don't face each other (corner to corner, end to end), the nearest points of the two.
fn poly_poly(a: &Body, b: &Body, look: f64, slop: f64) -> Touches {
    let (ra, rb) = (a.shape.radius(), b.shape.radius());
    let reach = ra + rb + look;
    let (ia, sa) = max_separation(a, b);
    if sa > reach {
        return Touches::NONE;
    }
    let (ib, sb) = max_separation(b, a);
    if sb > reach {
        return Touches::NONE;
    }
    // The reference side: a's unless b's is clearly better (a little bias keeps it from
    // flickering between the two).
    let (rf, inc, side, flip) = if sb > sa + 0.05 * slop { (b, a, ib, true) } else { (a, b, ia, false) };
    let (r_ref, r_inc) = if flip { (rb, ra) } else { (ra, rb) };
    let (Shape::Poly { pts: rp, normals: rn, .. }, Shape::Poly { pts: ip, normals: inn, .. }) = (&rf.shape, &inc.shape) else { return Touches::NONE };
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
    let (i1, i2) = (inc.world(ip[ie]), inc.world(ip[(ie + 1) % ip.len()]));
    let mut out = Touches::NONE;
    let put = |out: &mut Touches, n: V2, on_ref: V2, on_inc: V2| {
        if flip {
            out.add(mul(n, -1.0), on_inc, on_ref);
        } else {
            out.add(n, on_ref, on_inc);
        }
    };
    // Clip the incident side against the reference side's ends.
    let mut cps = [i1, i2];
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
    let facing = clip(&mut cps, mul(t, -1.0), -dot(v1, t)) && clip(&mut cps, t, dot(v2, t));
    if facing {
        // (The two clipped points the same: one touching point.)
        let same = len(sub(cps[0], cps[1])) < 1e-9 * (1.0 + tl);
        for (k, &q) in cps.iter().enumerate() {
            if k == 1 && same {
                break;
            }
            let s = dot(sub(q, v1), n);
            if s <= reach {
                put(&mut out, n, add(sub(q, mul(n, s)), mul(n, r_ref)), sub(q, mul(n, r_inc)));
            }
        }
        if out.count > 0 || sa.max(sb) <= 0.0 {
            return out;
        }
    }
    // Not facing: the nearest points of the two sides (a round end against a round end, a
    // corner against a corner).
    let (p, q) = nearest_between(v1, v2, i1, i2);
    let d = sub(q, p);
    let dist = len(d);
    if dist > reach {
        return Touches::NONE;
    }
    let nn = if dist > 1e-12 { mul(d, 1.0 / dist) } else { n };
    put(&mut out, nn, add(p, mul(nn, r_ref)), sub(q, mul(nn, r_inc)));
    out
}
