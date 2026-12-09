//! Neon Grill as a machine in three dimensions: everything the ball meets is a solid body in
//! the mathematics core's 3D physics (`math::rigid3`), on a playfield that leans towards the
//! player as a real one does (gravity has a part along it and a part into it), under glass.
//!
//! - **The ball** is a steel ball that rolls: it grips the playfield, so it spins as it goes,
//!   skids when the flipper first strikes it and then rolls, takes spin off the rubbers, and
//!   in multiball knocks the other balls as steel does.
//! - **The walls**, posts, guides and slingshots are solids standing on the playfield (each a
//!   bar with round ends, the same shape the 3D picture shows); the bumpers are drums; the
//!   flippers are tapered bars the game turns about their pivots, so the ball meets a moving
//!   face and leaves it as fast as it was struck.
//! - **The ramp** is real: slabs and side walls rising from its mouth to a hairpin 66 mm up
//!   and down again to a lip over the right inlane. A shot fast enough climbs it; a weak one
//!   slows, stops and rolls back down. The ball leaves the lip in the air and drops.
//! - **The fries spinner** is a plate hung on an axle (two pins), set spinning by the ball
//!   passing under it and slowed by its bearings; **the gate** at the top of the plunger lane
//!   is a flap on hinges with a stop behind it, so it swings open for a ball going up and
//!   shuts against a ball coming down; **the drop targets** sink into the table when hit and
//!   rise again; **the plunger** is pulled back and strikes the ball.

use alloc::vec::Vec;

use super::{BALL_R, BUMPERS, BUMPER_R, FLIP_LEN, FLIP_R, POSTS, RAMP, SPINNER, TARGET_X, TARGET_Y};
use super::{T_BALL, T_BUMPER, T_FLIPPER, T_GATE, T_SLING, T_SPARE, T_TARGET, T_WALL};
use crate::math::rigid3::{about, Body, Hull, Joint, Link, World, V3};

/// What else each body is (its tag).
pub const T_FLOOR: u32 = 6;
pub const T_GLASS: u32 = 7;
pub const T_RAMP: u32 = 8;
pub const T_SPINNER: u32 = 9;
pub const T_PLUNGER: u32 = 40;
pub const T_STOP: u32 = 41;

/// Gravity along the table (towards the player) and into it: the table leans 8 degrees.
pub const ALONG: f64 = 1400.0;
pub fn into_table() -> f64 {
    libm::sqrt(9810.0 * 9810.0 - ALONG * ALONG)
}

/// How high the rails stand, and where the glass is.
pub const RAIL_H: f64 = 32.0;
pub const INLANE_H: f64 = 46.0;
const GLASS: f64 = 96.0;
/// The ramp: half its width, its side walls' height, its slabs' thickness, how high its
/// hairpin is and how high its lip.
pub const RAMP_HALF: f64 = 20.0;
pub const RAMP_WALL: f64 = 16.0;
const RAMP_THICK: f64 = 3.0;
pub const RAMP_TOP: f64 = 66.0;
pub const RAMP_LIP: f64 = 28.0;
/// The spinner's axle height and the gate's.
pub const SPIN_AXLE: f64 = 30.0;
pub const GATE_AXLE: f64 = 26.0;
/// The gate's ends.
pub const GATE: [(f64, f64); 2] = [(590.0, 316.0), (549.0, 340.0)];
/// The plunger: its face at rest, its stroke, and how fast it strikes at full pull.
pub const PLUNGER_REST: f64 = 955.0;
pub const PLUNGER_PULL: f64 = 40.0;
/// The slingshots' bottom corners, and where the inlane guides bend towards the flippers and
/// end. (A little further apart than on the flat table, whose walls had no thickness: solid
/// rails there would leave the inlanes narrower than a ball.)
pub const SLING_FOOT: [(f64, f64); 2] = [(165.6, 830.2), (409.4, 830.2)];
pub const GUIDE_BEND: [(f64, f64); 2] = [(75.0, 804.0), (500.0, 804.0)];
pub const GUIDE_END: [(f64, f64); 2] = [(173.0, 876.0), (402.0, 876.0)];
/// The rubber on the left wall that turns orbit balls in.
pub const ORBIT_RUBBER: [(f64, f64); 2] = [(30.0, 622.0), (57.0, 669.0)];
/// The drop targets' height.
pub const TARGET_H: f64 = 28.0;

/// The ramp's centre line: each point and how high the ramp is there.
pub fn ramp_line() -> Vec<([f64; 2], f64)> {
    // The table's path, cut into pieces no longer than 12 mm.
    let mut pts: Vec<[f64; 2]> = Vec::new();
    for w in RAMP.windows(2) {
        let (a, b) = ([w[0].0 as f64, w[0].1 as f64], [w[1].0 as f64, w[1].1 as f64]);
        let l = libm::hypot(b[0] - a[0], b[1] - a[1]);
        let n = libm::ceil(l / 12.0).max(1.0) as usize;
        for k in 0..n {
            let t = k as f64 / n as f64;
            pts.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        }
    }
    let last = RAMP[RAMP.len() - 1];
    pts.push([last.0 as f64, last.1 as f64]);
    // Heights along it: up the first leg (level at both ends), level round the hairpin
    // (points 4 to 10 of the path), down the second leg to the lip.
    let arc = |i: usize| -> f64 { RAMP[..=i].windows(2).map(|w| libm::hypot((w[1].0 - w[0].0) as f64, (w[1].1 - w[0].1) as f64)).sum() };
    let (s1, s2) = (arc(4), arc(10));
    let total = arc(RAMP.len() - 1);
    let mut s = 0.0;
    let mut out = Vec::with_capacity(pts.len());
    for (k, &p) in pts.iter().enumerate() {
        if k > 0 {
            s += libm::hypot(p[0] - pts[k - 1][0], p[1] - pts[k - 1][1]);
        }
        let h = if s <= s1 {
            RAMP_TOP * (1.0 - libm::cos(core::f64::consts::PI * s / s1)) / 2.0
        } else if s <= s2 {
            RAMP_TOP
        } else {
            let u = ((s - s2) / (total - s2)).clamp(0.0, 1.0);
            RAMP_LIP + (RAMP_TOP - RAMP_LIP) * (1.0 + libm::cos(core::f64::consts::PI * u)) / 2.0
        };
        out.push((p, h));
    }
    out
}

/// Each sample of the ramp: its left and right edges (on its surface), from the start.
pub fn ramp_edges() -> Vec<(V3, V3)> {
    let line = ramp_line();
    let n = line.len();
    (0..n)
        .map(|k| {
            let (a, b) = (line[k.saturating_sub(1)].0, line[(k + 1).min(n - 1)].0);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let l = libm::hypot(dx, dy).max(1e-9);
            // (Left of the way up: x across, y towards the player.)
            let side = [dy / l * RAMP_HALF, -dx / l * RAMP_HALF];
            let (c, h) = line[k];
            ([c[0] + side[0], c[1] + side[1], h], [c[0] - side[0], c[1] - side[1], h])
        })
        .collect()
}

/// A bar with round ends from `a` to `b` (radii `ra` and `rb`), from height `z0` to `z1`: its
/// corners.
pub fn bar_points(a: [f64; 2], b: [f64; 2], ra: f64, rb: f64, z0: f64, z1: f64) -> Vec<V3> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let l = libm::hypot(d[0], d[1]).max(1e-6);
    let along = libm::atan2(d[1], d[0]);
    let lean = libm::asin(((ra - rb) / l).clamp(-1.0, 1.0));
    let mut outline = Vec::new();
    let steps = 6;
    for i in 0..=steps {
        let t = along + core::f64::consts::FRAC_PI_2 - lean + (core::f64::consts::PI + 2.0 * lean) * i as f64 / steps as f64;
        outline.push([a[0] + ra * libm::cos(t), a[1] + ra * libm::sin(t)]);
    }
    for i in 0..=steps {
        let t = along - core::f64::consts::FRAC_PI_2 + lean + (core::f64::consts::PI - 2.0 * lean) * i as f64 / steps as f64;
        outline.push([b[0] + rb * libm::cos(t), b[1] + rb * libm::sin(t)]);
    }
    outline.iter().flat_map(|p| [[p[0], p[1], z0], [p[0], p[1], z1]]).collect()
}

/// A solid that doesn't move, of these corners, in place.
fn fixed_solid(points: &[V3], tag: u32) -> Body {
    placed(points, 1.0).fixed().tagged(tag)
}

/// A body of these corners (their convex hull), standing where the corners are.
fn placed(points: &[V3], density: f64) -> Body {
    let hull = Hull::build(points).unwrap_or_else(|| Hull::block([1.0, 1.0, 1.0]));
    let b = Body::hull(hull, density);
    let middle = [-b.origin[0], -b.origin[1], -b.origin[2]];
    b.at(middle)
}

/// A box from `lo` to `hi`, its corners.
fn box_points(lo: V3, hi: V3) -> Vec<V3> {
    (0..8).map(|k| [if k & 1 == 0 { lo[0] } else { hi[0] }, if k & 2 == 0 { lo[1] } else { hi[1] }, if k & 4 == 0 { lo[2] } else { hi[2] }]).collect()
}

/// How a ball and what it meets combine (grip, slide, bounce): it rolls on the playfield,
/// grips the flippers' rubber, glances off the rails, and knocks another ball as steel does.
fn surfaces(a: &Body, b: &Body) -> (f64, f64, f64) {
    let (ball, other) = if a.tag == T_BALL { (a, b) } else { (b, a) };
    if ball.tag != T_BALL {
        return (0.3, 0.3, 0.0);
    }
    match other.tag {
        T_BALL => (0.1, 0.1, 0.92),
        T_FLOOR => (0.3, 0.22, 0.25),
        T_FLIPPER => (0.7, 0.55, 0.3),
        T_GLASS => (0.0, 0.0, 0.3),
        T_RAMP => (0.12, 0.08, 0.15),
        T_SPINNER | T_GATE => (0.05, 0.05, 0.2),
        // (The plunger pushes the ball along until it stops: it leaves at the plunger's speed.)
        T_PLUNGER => (0.2, 0.2, 0.0),
        t if (T_BUMPER..T_BUMPER + 3).contains(&t) => (0.1, 0.1, 0.9),
        t if (T_SLING..T_SLING + 2).contains(&t) => (0.3, 0.3, 0.4),
        t if t == T_SLING + 2 => (0.2, 0.2, 0.6),
        t if (T_TARGET..T_TARGET + 4).contains(&t) => (0.2, 0.2, 0.5),
        _ => (0.1, 0.08, 0.45),
    }
}

pub struct Machine {
    pub world: World,
    pub flippers: [usize; 2],
    /// Each flipper's pivot, and where it's turned to now.
    pub pivots: [[f64; 2]; 2],
    pub angles: [f64; 2],
    pub targets: [usize; 4],
    /// Each drop target's height (0 standing, -TARGET_H sunk) and which way it's going.
    pub target_z: [f64; 4],
    target_dir: [i8; 4],
    pub spinner: usize,
    /// How far the spinner has turned from hanging (radians), and how many times over the top.
    pub spinner_angle: f64,
    pub spinner_turns: f64,
    pub plunger: usize,
    /// The plunger face's place (y) and where it's going.
    pub plunger_y: f64,
    plunger_to: f64,
    plunger_speed: f64,
}

impl Machine {
    /// The machine, its flippers' pivots across at `pivot_x` and at rest at `rest`.
    pub fn new(pivot_x: [f64; 2], rest: [f64; 2]) -> Machine {
        let mut world = World::with_unit([0.0, ALONG, -into_table()], 1000.0);
        world.margin = 3.0;
        world.max_speed = 4500.0;
        world.sleeps = false;
        world.substeps = 6;
        world.mix = surfaces;
        world.add(Body::floor([0.0, 0.0, 1.0]).tagged(T_FLOOR));
        world.add(Body::floor([0.0, 0.0, -1.0]).at([0.0, 0.0, GLASS]).tagged(T_GLASS));
        let tall = |world: &mut World, a: (f64, f64), b: (f64, f64), r: f64, tag: u32, h: f64| {
            world.add(fixed_solid(&bar_points([a.0, a.1], [b.0, b.1], r, r, -2.0, h), tag));
        };
        let rail = |world: &mut World, a: (f64, f64), b: (f64, f64), r: f64, tag: u32| tall(world, a, b, r, tag, RAIL_H);
        // The cabinet's sides and the arch.
        rail(&mut world, (30.0, 1000.0), (30.0, 300.0), 5.0, T_WALL);
        let n = 28;
        for k in 0..n {
            let a0 = core::f64::consts::PI * (1.0 + k as f64 / n as f64);
            let a1 = core::f64::consts::PI * (1.0 + (k + 1) as f64 / n as f64);
            rail(&mut world, (310.0 + 280.0 * libm::cos(a0), 300.0 + 280.0 * libm::sin(a0)), (310.0 + 280.0 * libm::cos(a1), 300.0 + 280.0 * libm::sin(a1)), 5.0, T_WALL);
        }
        rail(&mut world, (590.0, 300.0), (590.0, 1000.0), 5.0, T_WALL);
        // The plunger lane's wall.
        rail(&mut world, (545.0, 1000.0), (545.0, 340.0), 4.0, T_WALL);
        // Inlane guides down to the flippers, and the slingshots' backs: taller, as a real
        // machine's metal inlane walls are (a ball dropping off the ramp's lip lands between
        // them and stays).
        for (a, b) in [((78.0, 690.0), GUIDE_BEND[0]), (GUIDE_BEND[0], GUIDE_END[0]), ((497.0, 690.0), GUIDE_BEND[1]), (GUIDE_BEND[1], GUIDE_END[1]), ((118.0, 712.0), (118.0, 800.0)), ((118.0, 800.0), SLING_FOOT[0]), ((457.0, 712.0), (457.0, 800.0)), ((457.0, 800.0), SLING_FOOT[1])] {
            tall(&mut world, a, b, 3.0, T_WALL, INLANE_H);
        }
        // The rollover lanes' posts and the ramp mouth's guides.
        for x in POSTS {
            rail(&mut world, (x as f64, 95.0), (x as f64, 150.0), 3.5, T_WALL);
        }
        rail(&mut world, (398.0, 662.0), (408.0, 600.0), 4.5, T_WALL);
        rail(&mut world, (462.0, 662.0), (452.0, 600.0), 4.5, T_WALL);
        // A rubber on the left wall above the outlane: a ball coming round the orbit and down
        // the wall is turned in towards the inlane (the wall is smooth, and a ball follows it);
        // the outlane is still open to a ball coming from the playfield.
        rail(&mut world, ORBIT_RUBBER[0], ORBIT_RUBBER[1], 4.0, T_SLING + 2);
        // The slingshots' rubber faces, and the pop bumpers.
        rail(&mut world, (118.0, 712.0), SLING_FOOT[0], 4.0, T_SLING);
        rail(&mut world, (457.0, 712.0), SLING_FOOT[1], 4.0, T_SLING + 1);
        for (k, &(bx, by)) in BUMPERS.iter().enumerate() {
            let r = BUMPER_R as f64;
            let pts: Vec<V3> = (0..40).map(|i| {
                let a = (i % 20) as f64 / 20.0 * core::f64::consts::TAU;
                [bx as f64 + r * libm::cos(a), by as f64 + r * libm::sin(a), if i < 20 { -2.0 } else { 30.0 }]
            }).collect();
            world.add(fixed_solid(&pts, T_BUMPER + k as u32));
        }
        // The M-E-N-U drop targets: blocks the game sinks into the table.
        let targets: [usize; 4] = core::array::from_fn(|k| {
            let (x, y) = (TARGET_X as f64, TARGET_Y[k] as f64);
            world.add(placed(&box_points([x - 4.0, y - 18.0, 0.0], [x + 4.0, y + 18.0, TARGET_H]), 1.0).kinematic().tagged(T_TARGET + k as u32))
        });
        // The flippers: tapered bars about their pivots, turned by the game.
        let flippers: [usize; 2] = core::array::from_fn(|k| {
            let pts = bar_points([0.0, 0.0], [FLIP_LEN as f64, 0.0], FLIP_R as f64 * 1.05, FLIP_R as f64 * 0.85, 1.0, 25.0);
            let hull = Hull::build(&pts).expect("a flipper");
            let mut b = Body::hull(hull, 1.0).kinematic().tagged(T_FLIPPER);
            b.put([pivot_x[k], 880.0, 0.0], about([0.0, 0.0, 1.0], rest[k]));
            world.add(b)
        });
        // The ramp: slabs, side walls, and walls down to the playfield where it's low (so
        // a ball can't get under it), with one across under it where it's ball-high.
        let edges = ramp_edges();
        let mut skirted = false;
        for k in 0..edges.len() - 1 {
            let ((l0, r0), (l1, r1)) = (edges[k], edges[k + 1]);
            let below = |p: V3| [p[0], p[1], p[2] - RAMP_THICK];
            world.add(fixed_solid(&[l0, r0, l1, r1, below(l0), below(r0), below(l1), below(r1)], T_RAMP));
            let low = l0[2].min(l1[2]) < 2.0 * BALL_R as f64 + RAMP_THICK + 2.0;
            let start_part = k < edges.len() / 3;
            for (a, b) in [(l0, l1), (r0, r1)] {
                // (Out from the ramp: the way from its middle to this edge.)
                let mid = [(l0[0] + r0[0]) / 2.0, (l0[1] + r0[1]) / 2.0];
                let o = [a[0] - mid[0], a[1] - mid[1]];
                let ol = libm::hypot(o[0], o[1]).max(1e-9) / 2.5;
                let off = [o[0] / ol, o[1] / ol];
                let foot = if low && start_part { -2.0 } else { 0.0 };
                let (za, zb) = (if foot < 0.0 { foot } else { a[2] - RAMP_THICK }, if foot < 0.0 { foot } else { b[2] - RAMP_THICK });
                let pts = [[a[0], a[1], za], [b[0], b[1], zb], [a[0], a[1], a[2] + RAMP_WALL], [b[0], b[1], b[2] + RAMP_WALL], [a[0] + off[0], a[1] + off[1], za], [b[0] + off[0], b[1] + off[1], zb], [a[0] + off[0], a[1] + off[1], a[2] + RAMP_WALL], [b[0] + off[0], b[1] + off[1], b[2] + RAMP_WALL]];
                world.add(fixed_solid(&pts, T_RAMP));
            }
            if start_part && !skirted && !low {
                skirted = true;
                let z = l0[2] - RAMP_THICK;
                let across = [l0, r0];
                let pts = [[across[0][0], across[0][1], -2.0], [across[1][0], across[1][1], -2.0], [across[0][0], across[0][1], z], [across[1][0], across[1][1], z]];
                let back: Vec<V3> = pts.iter().map(|p| {
                    let d = [l1[0] - l0[0], l1[1] - l0[1]];
                    let dl = libm::hypot(d[0], d[1]).max(1e-9) / 3.0;
                    [p[0] + d[0] / dl, p[1] + d[1] / dl, p[2]]
                }).collect();
                let all: Vec<V3> = pts.iter().copied().chain(back).collect();
                world.add(fixed_solid(&all, T_RAMP));
            }
        }
        // The fries spinner: a light plate hung from an axle across the left lane.
        let (sx0, sx1, sy) = (SPINNER.0 as f64 + 6.0, SPINNER.1 as f64 - 6.0, SPINNER.2 as f64);
        let spinner = world.add(placed(&box_points([sx0, sy - 1.0, SPIN_AXLE - 25.0], [sx1, sy + 1.0, SPIN_AXLE]), 2.7).tagged(T_SPINNER));
        for x in [sx0, sx1] {
            let at = world.bodies[spinner].local([x, sy, SPIN_AXLE]);
            world.join(Joint::new(Link::Pin, spinner, at, None, [x, sy, SPIN_AXLE]));
        }
        // The gate: a flap hung across the top of the plunger lane, with a stop behind it on
        // the lane's side so it only swings out of the lane.
        let (ga, gb) = (GATE[0], GATE[1]);
        let d = [gb.0 - ga.0, gb.1 - ga.1];
        let dl = libm::hypot(d[0], d[1]);
        let u = [d[0] / dl, d[1] / dl];
        // (Towards the lane: the side the plunger is on.)
        let n = [-u[1], u[0]];
        let n = if (567.0 - ga.0) * n[0] + (360.0 - ga.1) * n[1] > 0.0 { n } else { [-n[0], -n[1]] };
        // (Its ends clear of the walls each side, a ball's width short of them at most.)
        let (ea, eb) = ([ga.0 + u[0] * 9.0, ga.1 + u[1] * 9.0], [gb.0 - u[0] * 9.0, gb.1 - u[1] * 9.0]);
        let flap: Vec<V3> = [ea, eb].iter().flat_map(|e| {
            [[e[0] - n[0], e[1] - n[1], 2.0], [e[0] + n[0], e[1] + n[1], 2.0], [e[0] - n[0], e[1] - n[1], GATE_AXLE], [e[0] + n[0], e[1] + n[1], GATE_AXLE]]
        }).collect();
        let gate = world.add(placed(&flap, 2.7).tagged(T_GATE));
        // (Hinged at its ends to the axle's ends.)
        for e in [ea, eb] {
            let at = world.bodies[gate].local([e[0], e[1], GATE_AXLE]);
            world.join(Joint::new(Link::Pin, gate, at, None, [e[0], e[1], GATE_AXLE]));
        }
        let stop: Vec<V3> = [ea, eb].iter().flat_map(|e| {
            let (c0, c1) = ([e[0] + n[0] * 1.2, e[1] + n[1] * 1.2], [e[0] + n[0] * 4.0, e[1] + n[1] * 4.0]);
            [[c0[0], c0[1], 21.5], [c1[0], c1[1], 21.5], [c0[0], c0[1], 25.0], [c1[0], c1[1], 25.0]]
        }).collect();
        world.add(fixed_solid(&stop, T_STOP));
        // The plunger: a block whose face the ball rests on, pulled back and let go.
        let plunger = world.add(placed(&box_points([549.0, PLUNGER_REST, 0.5], [586.0, PLUNGER_REST + 30.0, 16.0]), 7.8).kinematic().tagged(T_PLUNGER));
        Machine {
            world,
            flippers,
            pivots: [[pivot_x[0], 880.0], [pivot_x[1], 880.0]],
            angles: rest,
            targets,
            target_z: [0.0; 4],
            target_dir: [0; 4],
            spinner,
            spinner_angle: 0.0,
            spinner_turns: 0.0,
            plunger,
            plunger_y: PLUNGER_REST,
            plunger_to: PLUNGER_REST,
            plunger_speed: 0.0,
        }
    }

    /// Flipper `k` turned towards `target` (radians, as the table's angles go), at most
    /// `speed` radians a second, over the next `dt` seconds: its pivot stays put.
    pub fn turn_flipper(&mut self, k: usize, target: f64, speed: f64, dt: f64) {
        let w = ((target - self.angles[k]) / dt).clamp(-speed, speed);
        let b = &mut self.world.bodies[self.flippers[k]];
        let p = self.pivots[k];
        b.put([p[0], p[1], 0.0], about([0.0, 0.0, 1.0], self.angles[k]));
        b.spin = [0.0, 0.0, w];
        // (Its middle goes round the pivot.)
        let r = [b.pos[0] - p[0], b.pos[1] - p[1]];
        b.vel = [-w * r[1], w * r[0], 0.0];
        self.angles[k] += w * dt;
    }

    /// Drop target `k` sinks into the table (or rises again).
    pub fn drop_target(&mut self, k: usize, down: bool) {
        self.target_dir[k] = if down { -1 } else { 1 };
        self.world.bodies[self.targets[k]].off = false;
    }

    /// The plunger pulled back this far (0 to 1), or let go to strike at `speed`.
    pub fn pull_plunger(&mut self, pull: f64) {
        self.plunger_to = PLUNGER_REST + PLUNGER_PULL * pull.clamp(0.0, 1.0);
        self.plunger_speed = 120.0;
    }

    pub fn strike(&mut self, speed: f64) {
        self.plunger_to = PLUNGER_REST;
        self.plunger_speed = speed;
    }

    /// The moving parts set going for the next `dt` seconds (before the world steps).
    pub fn before(&mut self, dt: f64) {
        for k in 0..4 {
            let dir = self.target_dir[k];
            let b = &mut self.world.bodies[self.targets[k]];
            if dir == 0 {
                b.vel = [0.0; 3];
                continue;
            }
            // (Down in 50 ms, up in 200.)
            let speed = if dir < 0 { 600.0 } else { 150.0 };
            let to = if dir < 0 { -TARGET_H } else { 0.0 };
            let step = (to - self.target_z[k]).clamp(-speed * dt, speed * dt);
            b.vel = [0.0, 0.0, step / dt];
            self.target_z[k] += step;
            if (self.target_z[k] - to).abs() < 1e-6 {
                self.target_dir[k] = 0;
            }
        }
        let step = (self.plunger_to - self.plunger_y).clamp(-self.plunger_speed * dt, self.plunger_speed * dt);
        self.world.bodies[self.plunger].vel = [0.0, step / dt, 0.0];
        self.plunger_y += step;
    }

    /// After the world has stepped: the moving parts where they were meant to be, the drop
    /// targets that are down out of the way, how far the spinner has turned.
    pub fn after(&mut self) {
        for k in 0..2 {
            let p = self.pivots[k];
            let b = &mut self.world.bodies[self.flippers[k]];
            b.put([p[0], p[1], 0.0], about([0.0, 0.0, 1.0], self.angles[k]));
        }
        for k in 0..4 {
            let b = &mut self.world.bodies[self.targets[k]];
            let (x, y) = (TARGET_X as f64, TARGET_Y[k] as f64);
            b.pos = [x, y, TARGET_H / 2.0 + self.target_z[k]];
            b.off = self.target_z[k] <= -TARGET_H + 0.5 && self.target_dir[k] == 0;
        }
        let b = &mut self.world.bodies[self.plunger];
        b.pos[1] = self.plunger_y + 15.0;
        b.pos[0] = (549.0 + 586.0) / 2.0;
        // The spinner: its plate turned about the axle (x), from hanging; a turn counts each
        // time it goes over the top (as a real spinner's switch counts), not as it sways.
        let m = self.world.bodies[self.spinner].matrix();
        let a = libm::atan2(m[1][2], m[2][2]);
        let over = self.spinner_angle.abs() > core::f64::consts::FRAC_PI_2 && a.abs() > core::f64::consts::FRAC_PI_2 && (a > 0.0) != (self.spinner_angle > 0.0);
        if over {
            self.spinner_turns += 1.0;
        }
        self.spinner_angle = a;
        // (Its bearings slow it.)
        let s = &mut self.world.bodies[self.spinner].spin;
        for c in s.iter_mut() {
            *c *= 0.9985;
        }
    }

    /// A ball body at (x, y) on the playfield, still.
    pub fn new_ball(&mut self, x: f64, y: f64) -> usize {
        let body = match self.world.bodies.iter().position(|b| b.tag == T_SPARE) {
            Some(i) => i,
            None => self.world.add(Body::ball(BALL_R as f64, 7.8).tagged(T_SPARE)),
        };
        let b = &mut self.world.bodies[body];
        b.tag = T_BALL;
        b.off = false;
        b.pos = [x, y, BALL_R as f64];
        b.vel = [0.0; 3];
        b.spin = [0.0; 3];
        body
    }

    pub fn spare(&mut self, body: usize) {
        let b = &mut self.world.bodies[body];
        b.off = true;
        b.tag = T_SPARE;
    }
}
