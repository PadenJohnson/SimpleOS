//! Falling sand in a sandbox: a block of little cubes, each empty, sand, wet sand, water or
//! stone, and a few rules applied over and over from the bottom up. Sand falls, or slides
//! off down any of the eight ways round if it can, so it piles up in cones (as steep as
//! sand's own slope, about 45 degrees); it sinks through water. Water soaks into dry sand,
//! which darkens and holds together, standing twice as steep (as a sandcastle does); on wet
//! sand or stone it runs along, so it spreads flat and fills hollows. Stone stays put. What
//! goes over the sandbox's sides falls out. Pour with any of them where you point, or dig
//! them out.
//!
//! Drawn on the 3D stage as the cubes' faces that show (those next to nothing, or seen
//! through water), each cube a shade of its own so the sand looks grainy, the water
//! see-through.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::view;
use super::Scene;
use crate::g3d::math::{self, Mat4, V3};
use crate::g3d::mesh::{Mesh, Vertex};
use crate::g3d::stage::{self, Batch, Look, Stage};
use crate::g3d::Texture;
use crate::math::par::{self, Shared};

const EMPTY: u8 = 0;
const SAND: u8 = 1;
const WATER: u8 = 2;
const STONE: u8 = 3;
const WET: u8 = 4;

/// The sandbox in cubes: across, front to back, and how high things can go; the sides'
/// height; a cube's size (metres).
const NX: usize = 112;
const NY: usize = 84;
const NZ: usize = 48;
const SIDES: usize = 7;
const CUBE: f32 = 0.04;

pub struct SandScene {
    /// Each cube's stuff, and a shade of its own (so sand looks grainy).
    stuff: Vec<u8>,
    shade: Vec<u8>,
    moved: Vec<bool>,
    /// What pouring puts down (EMPTY digs), and whether sand pours by itself.
    brush: u8,
    pour: bool,
    rng: crate::math::rand::Rng,
    frame: u32,
    stage: Stage,
    colours: Texture,
    grass: Texture,
    /// The place being poured onto, while the pointer is down.
    pouring: Option<(i32, i32, i32)>,
}

#[inline]
fn at(x: usize, y: usize, z: usize) -> usize {
    (z * NY + y) * NX + x
}

impl SandScene {
    pub fn new(_w: usize, _h: usize, seed: u32) -> SandScene {
        let n = NX * NY * NZ;
        let mut s = SandScene {
            stuff: vec![EMPTY; n],
            shade: vec![0; n],
            moved: vec![false; n],
            brush: SAND,
            pour: true,
            rng: crate::math::rand::Rng::new(seed as u64),
            frame: 0,
            stage: Stage::new(),
            colours: palette(),
            grass: view::grass(512, 512, seed),
            pouring: None,
        };
        // Sand already in it, two cubes deep, heaped up in one corner.
        for y in 0..NY {
            for x in 0..NX {
                let (dx, dy) = (x as f32 - NX as f32 * 0.22, y as f32 - NY as f32 * 0.72);
                let heap = (14.0 - libm::sqrtf(dx * dx + dy * dy) * 0.8).max(0.0) as usize;
                for z in 0..(2 + heap).min(NZ) {
                    s.put(x as i32, y as i32, z as i32, SAND);
                }
            }
        }
        // Something for the sand to meet: a stone wall with a gap, and a round tower.
        for x in NX / 5..NX * 3 / 5 {
            if (NX * 2 / 5..NX * 2 / 5 + 6).contains(&x) {
                continue;
            }
            for y in NY / 3..NY / 3 + 3 {
                for z in 0..12 {
                    s.put(x as i32, y as i32, z as i32, STONE);
                }
            }
        }
        let (cx, cy) = (NX as i32 * 3 / 4, NY as i32 * 2 / 3);
        for y in cy - 6..=cy + 6 {
            for x in cx - 6..=cx + 6 {
                if (x - cx) * (x - cx) + (y - cy) * (y - cy) <= 30 {
                    for z in 0..20 {
                        s.put(x, y, z, STONE);
                    }
                }
            }
        }
        s
    }

    #[inline]
    fn rand(&mut self) -> u32 {
        self.rng.next_u32()
    }

    fn put(&mut self, x: i32, y: i32, z: i32, what: u8) {
        if x < 0 || y < 0 || z < 0 || x >= NX as i32 || y >= NY as i32 || z >= NZ as i32 {
            return;
        }
        let k = at(x as usize, y as usize, z as usize);
        if what == EMPTY || self.stuff[k] == EMPTY || what == STONE {
            self.stuff[k] = what;
            self.shade[k] = (self.rand() & 7) as u8;
        }
    }

    /// The rules once over, the bottom layer first (each layer's cubes in an order that
    /// changes, so nothing drifts one way).
    fn update(&mut self) {
        self.frame = self.frame.wrapping_add(1);
        self.moved.fill(false);
        // The eight ways round, in an order that turns each time.
        const ROUND: [(i32, i32); 8] = [(1, 0), (0, 1), (-1, 0), (0, -1), (1, 1), (-1, 1), (-1, -1), (1, -1)];
        for z in 0..NZ {
            let flip = (self.frame + z as u32) % 2 == 0;
            for j in 0..NY {
                let y = if flip { NY - 1 - j } else { j };
                for i in 0..NX {
                    let x = if flip ^ (j % 2 == 0) { NX - 1 - i } else { i };
                    let k = at(x, y, z);
                    let what = self.stuff[k];
                    if self.moved[k] || (what != SAND && what != WATER && what != WET) {
                        continue;
                    }
                    // Water on sand soaks in (some each time), down through what's wet
                    // already to the first dry sand under it.
                    if what == WATER && z > 0 && self.rand() % 3 == 0 {
                        let mut zz = z;
                        while zz > 0 && self.stuff[at(x, y, zz - 1)] == WET && z - zz < 8 {
                            zz -= 1;
                        }
                        if zz > 0 && self.stuff[at(x, y, zz - 1)] == SAND {
                            self.stuff[at(x, y, zz - 1)] = WET;
                            self.stuff[k] = EMPTY;
                            continue;
                        }
                    }
                    // Sand goes where there's nothing or water; water only where there's
                    // nothing. Off the edge (above the sides): out of the sandbox.
                    let free = |s: &Self, xx: i32, yy: i32, zz: i32| -> Option<Option<usize>> {
                        if zz < 0 {
                            return None;
                        }
                        if xx < 0 || yy < 0 || xx >= NX as i32 || yy >= NY as i32 {
                            return if zz as usize >= SIDES { Some(None) } else { None };
                        }
                        let j = at(xx as usize, yy as usize, zz as usize);
                        (s.stuff[j] == EMPTY || (what != WATER && s.stuff[j] == WATER)).then_some(Some(j))
                    };
                    let (xi, yi, zi) = (x as i32, y as i32, z as i32);
                    let start = (self.rand() % 8) as usize;
                    let mut to = free(self, xi, yi, zi - 1);
                    if to.is_none() {
                        for d in 0..8 {
                            let (dx, dy) = ROUND[(start + d) % 8];
                            to = free(self, xi + dx, yi + dy, zi - 1);
                            // (Wet sand holds together: it slides only where it would drop
                            // two cubes, so its slopes stand twice as steep.)
                            if to.is_some() && what == WET && free(self, xi + dx, yi + dy, zi - 2).is_none() {
                                to = None;
                            }
                            if to.is_some() {
                                break;
                            }
                        }
                    }
                    if to.is_none() && what == WATER {
                        // Water runs along, a few cubes if it can.
                        let (dx, dy) = ROUND[start % 4];
                        let mut far = None;
                        for step in 1..=3 {
                            match free(self, xi + dx * step, yi + dy * step, zi) {
                                Some(t) => far = Some(t),
                                None => break,
                            }
                        }
                        to = far;
                    }
                    match to {
                        Some(Some(j)) => {
                            self.stuff.swap(k, j);
                            self.shade.swap(k, j);
                            self.moved[j] = true;
                        }
                        Some(None) => {
                            // Over the side.
                            self.stuff[k] = EMPTY;
                        }
                        None => {}
                    }
                }
            }
        }
    }

    /// How many cubes of each (empty, sand, water, stone, wet sand).
    pub fn count(&self) -> [usize; 5] {
        let mut c = [0usize; 5];
        for &s in &self.stuff {
            c[s as usize] += 1;
        }
        c
    }

    /// The faces that show, as two meshes: the solid ones and the water's.
    fn faces(&self) -> (Mesh, Mesh) {
        let (mut solid, mut water) = (Mesh::default(), Mesh::default());
        let origin = [-(NX as f32) * CUBE / 2.0, -(NY as f32) * CUBE / 2.0, 0.0];
        // Each face: its normal, the step to the neighbour, and its four corners (as
        // offsets in cubes, anticlockwise seen from outside).
        const FACES: [([f32; 3], [i32; 3], [[f32; 3]; 4]); 6] = [
            ([0.0, 0.0, 1.0], [0, 0, 1], [[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 1.0], [0.0, 1.0, 1.0]]),
            ([0.0, 0.0, -1.0], [0, 0, -1], [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0], [1.0, 0.0, 0.0]]),
            ([1.0, 0.0, 0.0], [1, 0, 0], [[1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [1.0, 1.0, 1.0], [1.0, 0.0, 1.0]]),
            ([-1.0, 0.0, 0.0], [-1, 0, 0], [[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 1.0], [0.0, 1.0, 0.0]]),
            ([0.0, 1.0, 0.0], [0, 1, 0], [[0.0, 1.0, 0.0], [0.0, 1.0, 1.0], [1.0, 1.0, 1.0], [1.0, 1.0, 0.0]]),
            ([0.0, -1.0, 0.0], [0, -1, 0], [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 1.0], [0.0, 0.0, 1.0]]),
        ];
        // Each layer on a core of its own, into meshes of its own, joined after.
        let mut layers: Vec<(Mesh, Mesh)> = (0..NZ).map(|_| (Mesh::default(), Mesh::default())).collect();
        let out = Shared(layers.as_mut_ptr());
        let (stuff, shade) = (&self.stuff, &self.shade);
        par::run(NZ, &|z| {
            let out = &out;
            // SAFETY: each layer writes only its own meshes.
            let (solid, water) = unsafe { &mut *out.0.add(z) };
            if stuff[at(0, 0, z)..at(0, 0, z) + NX * NY].iter().all(|&c| c == EMPTY) {
                return;
            }
            for y in 0..NY {
                for x in 0..NX {
                    let k = at(x, y, z);
                    let what = stuff[k];
                    if what == EMPTY {
                        continue;
                    }
                    let uv = [(shade[k] as f32 + 0.5) / 8.0, (what as f32 - 0.5) / 4.0];
                    for (n, step, corners) in FACES.iter() {
                        let (nx, ny, nz) = (x as i32 + step[0], y as i32 + step[1], z as i32 + step[2]);
                        let next = if nz < 0 {
                            STONE
                        } else if nx < 0 || ny < 0 || nz >= NZ as i32 || nx >= NX as i32 || ny >= NY as i32 {
                            EMPTY
                        } else {
                            stuff[at(nx as usize, ny as usize, nz as usize)]
                        };
                        let shows = next == EMPTY || (what != WATER && next == WATER);
                        if !shows {
                            continue;
                        }
                        let m = if what == WATER { &mut *water } else { &mut *solid };
                        let base = m.vertices.len() as u32;
                        for c in corners {
                            let pos = [origin[0] + (x as f32 + c[0]) * CUBE, origin[1] + (y as f32 + c[1]) * CUBE, origin[2] + (z as f32 + c[2]) * CUBE];
                            m.vertices.push(Vertex { pos, normal: *n, uv });
                        }
                        m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
                    }
                }
            }
        });
        for (s, w) in layers {
            for (all, part) in [(&mut solid, s), (&mut water, w)] {
                let base = all.vertices.len() as u32;
                all.vertices.extend_from_slice(&part.vertices);
                all.indices.extend(part.indices.iter().map(|i| i + base));
            }
        }
        (solid, water)
    }

    /// The first cube a pixel's line of sight meets (stepping along it cube by cube), or
    /// where it meets the sandbox's floor; and the empty place just before it.
    fn pointed(&self, x: f32, y: f32) -> Option<((i32, i32, i32), (i32, i32, i32))> {
        let (o, d) = self.stage.ray(x, y);
        let origin = [-(NX as f32) * CUBE / 2.0, -(NY as f32) * CUBE / 2.0, 0.0];
        let to_cube = |p: V3| [(p[0] - origin[0]) / CUBE, (p[1] - origin[1]) / CUBE, (p[2] - origin[2]) / CUBE];
        // From where the line comes in under the top to where it reaches the floor.
        if d[2] >= 0.0 {
            return None;
        }
        let t0 = ((NZ as f32 * CUBE) - o[2]) / d[2];
        let t1 = (0.0 - o[2]) / d[2];
        let mut before = None;
        let steps = 800;
        for s in 0..=steps {
            let t = t0.max(0.0) + (t1 - t0.max(0.0)) * s as f32 / steps as f32;
            let c = to_cube(math::add(o, math::scale(d, t)));
            let (cx, cy, cz) = (libm::floorf(c[0]) as i32, libm::floorf(c[1]) as i32, libm::floorf(c[2]) as i32);
            if cx < 0 || cy < 0 || cx >= NX as i32 || cy >= NY as i32 {
                before = None;
                continue;
            }
            if cz <= 0 || self.stuff[at(cx as usize, cy as usize, cz.min(NZ as i32 - 1) as usize)] != EMPTY {
                let here = (cx, cy, cz.max(0));
                return Some((here, before.unwrap_or((cx, cy, cz.max(0)))));
            }
            before = Some((cx, cy, cz));
        }
        None
    }

    /// The brush where the pointer is: sand and water poured from a little above, stone
    /// built on, or a hole dug.
    fn brush_at(&mut self, place: Option<((i32, i32, i32), (i32, i32, i32))>) {
        let Some((hit, before)) = place else { return };
        let b = self.brush;
        match b {
            EMPTY => {
                for dz in -3..=3 {
                    for dy in -3..=3 {
                        for dx in -3..=3 {
                            if dx * dx + dy * dy + dz * dz <= 9 {
                                self.put(hit.0 + dx, hit.1 + dy, hit.2 + dz, EMPTY);
                            }
                        }
                    }
                }
            }
            STONE => {
                for dz in 0..=1 {
                    for dy in -2..=2 {
                        for dx in -2..=2 {
                            if dx * dx + dy * dy <= 5 {
                                self.put(before.0 + dx, before.1 + dy, before.2 + dz, STONE);
                            }
                        }
                    }
                }
            }
            _ => {
                // (From up to ten cubes above, a few at a time: it falls onto the place.)
                let z = (before.2 + 10).min(NZ as i32 - 1);
                for _ in 0..6 {
                    let (dx, dy) = ((self.rand() % 5) as i32 - 2, (self.rand() % 5) as i32 - 2);
                    self.put(before.0 + dx, before.1 + dy, z, b);
                }
            }
        }
    }
}

/// The cubes' colours: a row for each stuff (sand, water, stone, wet sand), eight shades
/// along it.
fn palette() -> Texture {
    let mut px = Vec::with_capacity(8 * 4);
    for row in 0..4 {
        for s in 0..8 {
            let t = s as f32 / 7.0;
            let (a, b): ([f32; 3], [f32; 3]) = match row {
                0 => ([236.0, 204.0, 132.0], [200.0, 156.0, 86.0]),
                1 => ([70.0, 140.0, 225.0], [92.0, 165.0, 240.0]),
                2 => ([132.0, 132.0, 140.0], [98.0, 98.0, 108.0]),
                _ => ([168.0, 128.0, 76.0], [138.0, 100.0, 56.0]),
            };
            px.push(0xFF00_0000 | view::rgb_f(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t));
        }
    }
    Texture::new(8, 4, px)
}

impl Scene for SandScene {
    fn step(&mut self, _dt: f32) {
        if self.pour {
            // A trickle from the top, wandering round.
            let t = self.frame as f32 * 0.002;
            let x = (NX as f32 / 2.0 + libm::sinf(t) * NX as f32 * 0.3) as i32;
            let y = (NY as f32 / 2.0 + libm::sinf(t * 1.7) * NY as f32 * 0.25) as i32;
            for _ in 0..10 {
                let (dx, dy) = ((self.rand() % 3) as i32 - 1, (self.rand() % 3) as i32 - 1);
                self.put(x + dx, y + dy, NZ as i32 - 2, SAND);
            }
        }
        if let Some(p) = self.pouring {
            if self.brush == SAND || self.brush == WATER {
                self.brush_at(Some((p, p)));
            }
        }
        self.update();
        self.update();
    }

    fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32) {
        let (solid, water) = self.faces();
        let st = &mut self.stage;
        st.begin(w, h, self.frame as u64);
        st.restless();
        let (bw, bd) = (NX as f32 * CUBE, NY as f32 * CUBE);
        st.look_down([0.0, 0.0, 0.0], bw / 2.0 + 0.1, bd / 2.0 + 0.1, 0.5, 0.88, 0.7, 0.96);
        st.backdrop(0xDCE4EC, 0xEEF0EE);
        // The ground, and the sandbox's boards.
        view::ground(st, &self.grass, 14.0);
        let mut boards = Batch::default();
        let (t, hgt) = (0.06, SIDES as f32 * CUBE);
        for (x, y, sw, sd) in [(0.0, -bd / 2.0 - t / 2.0, bw + 2.0 * t, t), (0.0, bd / 2.0 + t / 2.0, bw + 2.0 * t, t), (-bw / 2.0 - t / 2.0, 0.0, t, bd), (bw / 2.0 + t / 2.0, 0.0, t, bd)] {
            boards.add(&stage::block(sw, sd, hgt, 0.01), &Mat4::translate([x, y, 0.0]));
        }
        st.put(&boards.mesh, &Mat4::IDENTITY, &Look::plain(0x9C7048).shiny(0.1));
        // The sandbox's floor, then the cubes.
        st.put(&stage::plate(bw, bd), &Mat4::translate([0.0, 0.0, 0.001]), &Look::plain(0x7A6A58).shiny(0.0));
        st.put(&solid, &Mat4::IDENTITY, &Look::with(&self.colours).shiny(0.05));
        st.put(&water, &Mat4::IDENTITY, &Look::with(&self.colours).clear(0.65).shiny(0.6));
        st.shadows(&[&boards.mesh], 0.0, 0.25);
        view::finish(st, out, w, h, mark);
    }

    fn press(&mut self, x: f32, y: f32) {
        let p = self.pointed(x, y);
        match self.brush {
            SAND | WATER => self.pouring = p.map(|(_, before)| before),
            _ => self.brush_at(p),
        }
    }

    fn drag(&mut self, _a: (f32, f32), b: (f32, f32), _dt: f32) {
        let p = self.pointed(b.0, b.1);
        match self.brush {
            SAND | WATER => {
                if p.is_some() {
                    self.pouring = p.map(|(_, before)| before);
                }
            }
            _ => self.brush_at(p),
        }
    }

    fn release(&mut self) {
        self.pouring = None;
    }

    fn buttons(&self) -> Vec<(&'static str, bool)> {
        vec![("Sand", self.brush == SAND), ("Water", self.brush == WATER), ("Stone", self.brush == STONE), ("Dig", self.brush == EMPTY), ("Pours by itself", self.pour), ("Clear", false)]
    }

    fn button(&mut self, i: usize) {
        match i {
            0 => self.brush = SAND,
            1 => self.brush = WATER,
            2 => self.brush = STONE,
            3 => self.brush = EMPTY,
            4 => self.pour = !self.pour,
            _ => {
                let (brush, pour, seed) = (self.brush, self.pour, self.rng.next_u32());
                *self = SandScene::new(0, 0, seed);
                self.brush = brush;
                self.pour = pour;
            }
        }
    }

    fn hint(&self) -> &'static str {
        "Hold down to pour where you point; stone builds, dig takes away"
    }

    fn figures(&self) -> String {
        let c = self.count();
        format!("{} x {} x {} cubes: {} of sand ({} wet), {} of water", NX, NY, NZ, c[1] + c[4], c[4], c[2])
    }
}
