//! Starbase Breach's view in three dimensions, drawn by Theos's 3D graphics core.
//!
//! The decks are still squares on a grid (the game moves, sees and fights on the grid as it
//! always did), but what's shown is built of them as solid things: every wall face, floor
//! and ceiling square a textured quad, doors that slide into the wall, and the robots,
//! pick-ups, barrels and lamps put together from boxes, drums and balls, lit by the lamp
//! the player carries (brighter facing it, dimmer with distance). A robot destroyed breaks
//! into pieces that fly and tumble as solid things do (the mathematics core's rigid bodies,
//! `math::rigid3`) and lie where they land.
//!
//! - The deck is one mesh whose squares all show parts of one sheet of textures; each
//!   frame those in front of the player are sorted nearest first and drawn in one call, so
//!   what's hidden behind a nearer wall is rejected by depth before it's coloured.
//! - Things of one colour are gathered into one mesh a frame (`stage::Batch`), a draw call
//!   a colour.
//! - It's drawn at half the window's size each way and doubled, as the ray caster it
//!   replaces was drawn at a third or less.

use alloc::vec;
use alloc::vec::Vec;

use super::{is_door, Kind, Shooter, DOOR, EMPTY, EXIT, SECRET, SP_ARMOUR, SP_BARREL, SP_BIGHEALTH, SP_BLUEKEY, SP_CELLS, SP_HEALTH, SP_LAMP, SP_PULSE, SP_REDKEY, SP_SCATTER, SP_SHELLS, WALL0};
use crate::g3d::math::{self, Mat4, V3};
use crate::g3d::mesh::{Mesh, Vertex};
use crate::g3d::{self, Blend, Compare, Cull, Pipeline, Shader, Target, Texture, Varyings, Viewport, V4};
use crate::games::stage::{self, Batch};
use crate::math::rigid3::{Body, World};

/// How fast the light falls off with distance (as the ray caster's did), and the darkest
/// anything gets.
const FALL: f32 = 0.094;
const DARK: f32 = 0.2;

/// The deck's walls, floors and ceilings: the sheet's colour, dimmer with distance and on
/// the walls that face up and down the map. One varying: the sheet's coordinates and the
/// brightness.
struct Room<'a> {
    mvp: Mat4,
    eye: V3,
    sheet: &'a Texture,
}

impl Shader for Room<'_> {
    type Vertex = Vertex;
    const VARYINGS: usize = 1;

    fn vertex(&self, v: &Vertex, out: &mut Varyings) -> V4 {
        let d = math::length(math::sub(v.pos, self.eye));
        let face = if v.normal[1].abs() > 0.5 { 0.78 } else { 1.0 };
        out[0] = [v.uv[0], v.uv[1], (1.0 - d * FALL).clamp(DARK, 1.0) * face, 0.0];
        self.mvp.transform([v.pos[0], v.pos[1], v.pos[2], 1.0])
    }

    fn fragment(&self, var: &Varyings, _front: bool) -> Option<V4> {
        // (The nearest pixel of the sheet: the textures are small on purpose.)
        let t = self.sheet;
        let x = ((var[0][0] * t.w as f32) as usize).min(t.w - 1);
        let y = ((var[0][1] * t.h as f32) as usize).min(t.h - 1);
        let p = t.px[y * t.w + x];
        let k = var[0][2] * (1.0 / 255.0);
        Some([((p >> 16) & 255) as f32 * k, ((p >> 8) & 255) as f32 * k, (p & 255) as f32 * k, 1.0])
    }
}

/// The things in the deck: one colour, lit by the player's lamp (brighter facing it,
/// dimmer with distance), or glowing by itself.
struct Solid {
    mvp: Mat4,
    eye: V3,
    colour: V3,
    glow: f32,
    alpha: f32,
}

impl Shader for Solid {
    type Vertex = Vertex;
    const VARYINGS: usize = 1;

    fn vertex(&self, v: &Vertex, out: &mut Varyings) -> V4 {
        let to = math::sub(self.eye, v.pos);
        let d = math::length(to);
        let facing = math::dot(v.normal, math::scale(to, 1.0 / d.max(1e-4))).max(0.0);
        let lit = (0.38 + 0.62 * facing) * (1.0 - d * FALL).clamp(DARK + 0.05, 1.0);
        out[0] = [lit + (1.0 - lit) * self.glow, 0.0, 0.0, 0.0];
        self.mvp.transform([v.pos[0], v.pos[1], v.pos[2], 1.0])
    }

    fn fragment(&self, var: &Varyings, _front: bool) -> Option<V4> {
        let k = var[0][0];
        Some([self.colour[0] * k, self.colour[1] * k, self.colour[2] * k, self.alpha])
    }
}

/// The colours things are made of (a draw call each).
#[derive(Clone, Copy)]
enum Paint {
    Steel,
    Dark,
    Red,
    Orange,
    Gold,
    Blue,
    Cyan,
    White,
    Green,
    Wood,
    /// Glowing: eyes, lamps, bolts.
    RedGlow,
    CyanGlow,
    WarmGlow,
    WhiteGlow,
}

const PAINTS: [(u32, f32); 14] = [
    (0x8C98AE, 0.0),
    (0x3C4250, 0.0),
    (0xD23434, 0.0),
    (0xE8862A, 0.0),
    (0xD8B040, 0.0),
    (0x3A6ED8, 0.0),
    (0x40C8E0, 0.0),
    (0xECECF0, 0.0),
    (0x48B050, 0.0),
    (0x8A5A34, 0.0),
    (0xFF4030, 1.0),
    (0x70F0FF, 1.0),
    (0xFFD870, 1.0),
    (0xFFFFFF, 1.0),
];

fn rgb_v(c: u32) -> V3 {
    [((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0]
}

/// A piece of a destroyed robot: its body in the pieces' world, its size and its colour.
struct Piece {
    body: usize,
    size: [f32; 3],
    paint: Paint,
}

pub(super) struct View3d {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
    depth: Vec<f32>,
    sheet: Option<Texture>,
    /// The deck as it was built for: its mesh (four corners a square), each square's
    /// middle, and the squares in the order they're drawn this frame.
    key: u64,
    deck: Mesh,
    middles: Vec<V3>,
    order: Vec<(f32, u32)>,
    indices: Vec<u32>,
    cube: Mesh,
    ball: Mesh,
    drum: Mesh,
    /// Robots that were already destroyed when last drawn; the pieces of those destroyed
    /// since.
    wrecked: Vec<bool>,
    pieces: Vec<Piece>,
    world: World,
    last_us: u64,
    owed: f64,
    /// How long the last picture took (microseconds), smoothed.
    pub took_us: u64,
}

/// A box of `mesh` (a unit one standing on the floor) `size` big, its base at `off` from
/// where `m` puts things, added to the things painted `p`.
fn bx(paint: &mut [Batch; 14], mesh: &Mesh, p: Paint, m: &Mat4, size: [f32; 3], off: [f32; 3]) {
    paint[p as usize].add(mesh, &m.mul(&Mat4::translate(off)).mul(&Mat4::scale(size)));
}

/// A place on the map (x across, y down, z up from the floor) in the world drawn.
fn at(x: f32, y: f32, z: f32) -> V3 {
    [x, -y, z]
}

impl View3d {
    pub(super) fn new() -> View3d {
        let mut world = World::new([0.0, 0.0, -9.0]);
        world.substeps = 6;
        world.add(Body::floor([0.0, 0.0, 1.0]).surface(0.7, 0.3));
        View3d {
            w: 0,
            h: 0,
            px: Vec::new(),
            depth: Vec::new(),
            sheet: None,
            key: 0,
            deck: Mesh::default(),
            middles: Vec::new(),
            order: Vec::new(),
            indices: Vec::new(),
            cube: {
                // (A cube a unit each way, standing on the floor, its middle over the origin.)
                stage::block(1.0, 1.0, 1.0, 0.0)
            },
            ball: Mesh::sphere(8, 12),
            drum: stage::drum(1.0, 1.0, 1.0, 14),
            wrecked: Vec::new(),
            pieces: Vec::new(),
            world,
            last_us: 0,
            owed: 0.0,
            took_us: 0,
        }
    }

    /// A new deck: no pieces lying about.
    pub(super) fn reset(&mut self) {
        let mut world = World::new([0.0, 0.0, -9.0]);
        world.substeps = 6;
        world.add(Body::floor([0.0, 0.0, 1.0]).surface(0.7, 0.3));
        self.world = world;
        self.pieces.clear();
        self.wrecked.clear();
        self.key = 0;
    }

    /// The sheet of textures: the walls' and doors' seven, the floor and the ceiling, three
    /// across and three down.
    fn sheet(&mut self, g: &Shooter) {
        if self.sheet.is_some() {
            return;
        }
        const T: usize = 64;
        let mut px = vec![0xFF00_0000u32; T * 3 * T * 3];
        let mut put = |k: usize, img: &[u32]| {
            for y in 0..T {
                for x in 0..T {
                    px[((k / 3) * T + y) * T * 3 + (k % 3) * T + x] = img[y * T + x] | 0xFF00_0000;
                }
            }
        };
        for (k, t) in g.textures.iter().take(7).enumerate() {
            put(k, &t.px);
        }
        put(7, &g.floor.px);
        put(8, &g.ceiling.px);
        self.sheet = Some(Texture::new(T * 3, T * 3, px));
    }

    /// The deck's squares as a mesh: a wall face wherever something solid meets open floor,
    /// and a floor and a ceiling square over every open place.
    fn build(&mut self, g: &Shooter) {
        let mut key = 0xCBF2_9CE4_8422_2325u64 ^ g.level as u64;
        for &c in &g.map {
            key = (key ^ c as u64).wrapping_mul(0x100_0000_01B3);
        }
        if key == self.key && !self.deck.vertices.is_empty() {
            return;
        }
        self.key = key;
        let mut m = Mesh::default();
        let mut middles = Vec::new();
        // A square of the sheet: texture `k`, a little in from its edges.
        let part = |k: usize, u: f32, v: f32| -> [f32; 2] {
            let e = 0.5 / 192.0;
            [(k % 3) as f32 / 3.0 + e + u * (1.0 / 3.0 - 2.0 * e), (k / 3) as f32 / 3.0 + e + v * (1.0 / 3.0 - 2.0 * e)]
        };
        let mut face = |p: [V3; 4], uv: [[f32; 2]; 4], k: usize, want: V3| {
            let n = math::cross(math::sub(p[1], p[0]), math::sub(p[2], p[0]));
            let flip = math::dot(n, want) < 0.0;
            let base = m.vertices.len() as u32;
            for i in 0..4 {
                let j = if flip { 3 - i } else { i };
                m.vertices.push(Vertex { pos: p[j], normal: want, uv: part(k, uv[j][0], uv[j][1]) });
            }
            m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            middles.push(math::scale(math::add(math::add(p[0], p[1]), math::add(p[2], p[3])), 0.25));
        };
        let (mw, mh) = (g.mw as i32, g.mh as i32);
        for y in 0..mh {
            for x in 0..mw {
                let c = g.cell(x, y);
                let (xf, yf) = (x as f32, y as f32);
                if c == EMPTY || is_door(c) {
                    face([at(xf, yf + 1.0, 0.0), at(xf + 1.0, yf + 1.0, 0.0), at(xf + 1.0, yf, 0.0), at(xf, yf, 0.0)], [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]], 7, [0.0, 0.0, 1.0]);
                    face([at(xf, yf + 1.0, 1.0), at(xf + 1.0, yf + 1.0, 1.0), at(xf + 1.0, yf, 1.0), at(xf, yf, 1.0)], [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]], 8, [0.0, 0.0, -1.0]);
                    continue;
                }
                let k = match c {
                    EXIT => 6,
                    SECRET => 0,
                    c => ((c - WALL0) as usize).min(2),
                };
                // Each side that looks onto open floor (or a doorway).
                let open = |nx: i32, ny: i32| {
                    let n = g.cell(nx, ny);
                    nx >= 0 && ny >= 0 && nx < mw && ny < mh && (n == EMPTY || is_door(n))
                };
                let wall = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
                if open(x + 1, y) {
                    face([at(xf + 1.0, yf, 0.0), at(xf + 1.0, yf + 1.0, 0.0), at(xf + 1.0, yf + 1.0, 1.0), at(xf + 1.0, yf, 1.0)], wall, k, [1.0, 0.0, 0.0]);
                }
                if open(x - 1, y) {
                    face([at(xf, yf, 0.0), at(xf, yf + 1.0, 0.0), at(xf, yf + 1.0, 1.0), at(xf, yf, 1.0)], wall, k, [-1.0, 0.0, 0.0]);
                }
                if open(x, y + 1) {
                    face([at(xf, yf + 1.0, 0.0), at(xf + 1.0, yf + 1.0, 0.0), at(xf + 1.0, yf + 1.0, 1.0), at(xf, yf + 1.0, 1.0)], wall, k, [0.0, -1.0, 0.0]);
                }
                if open(x, y - 1) {
                    face([at(xf, yf, 0.0), at(xf + 1.0, yf, 0.0), at(xf + 1.0, yf, 1.0), at(xf, yf, 1.0)], wall, k, [0.0, 1.0, 0.0]);
                }
            }
        }
        self.deck = m;
        self.middles = middles;
    }

    /// The doors as they stand now (each slid part of the way into the wall), as squares of
    /// the same sheet.
    fn doors(&self, g: &Shooter) -> Mesh {
        let mut m = Mesh::default();
        let e = 0.5 / 192.0;
        for d in &g.doors {
            let c = g.cell(d.x as i32, d.y as i32);
            if !is_door(c) || d.open >= 0.98 {
                continue;
            }
            let k = 3 + (c - DOOR) as usize;
            let (xf, yf) = (d.x as f32, d.y as f32);
            // Across the way through: between the walls it's set in.
            let solid = |x: i32, y: i32| {
                let n = g.cell(x, y);
                n != EMPTY && !is_door(n)
            };
            let across_x = solid(d.x as i32, d.y as i32 - 1) || solid(d.x as i32, d.y as i32 + 1);
            let (a, b) = if across_x { (at(xf + 0.5, yf + d.open, 0.0), at(xf + 0.5, yf + 1.0, 0.0)) } else { (at(xf + d.open, yf + 0.5, 0.0), at(xf + 1.0, yf + 0.5, 0.0)) };
            let normal = if across_x { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
            let (u0, u1) = ((k % 3) as f32 / 3.0 + e, (k % 3) as f32 / 3.0 + e + (1.0 - d.open) * (1.0 / 3.0 - 2.0 * e));
            let (v0, v1) = ((k / 3) as f32 / 3.0 + e, (k / 3 + 1) as f32 / 3.0 - e);
            // (Both sides: two squares back to back.)
            for flip in [false, true] {
                let base = m.vertices.len() as u32;
                let n = if flip { math::scale(normal, -1.0) } else { normal };
                let corners = [(a, 0.0, u0, v1), (b, 0.0, u1, v1), (b, 1.0, u1, v0), (a, 1.0, u0, v0)];
                for i in 0..4 {
                    let (p, z, u, v) = corners[if flip { 3 - i } else { i }];
                    m.vertices.push(Vertex { pos: [p[0], p[1], z], normal: n, uv: [u, v] });
                }
                m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            }
        }
        m
    }

    /// The deck as the player sees it now, `w` by `h` pixels, into `self.px`.
    pub(super) fn render(&mut self, g: &Shooter, w: usize, h: usize) {
        let started = crate::cpu::now_us();
        let (w, h) = (w.max(16), h.max(16));
        if (w, h) != (self.w, self.h) {
            self.w = w;
            self.h = h;
            self.px = vec![0; w * h];
            self.depth = vec![1.0; w * h];
        }
        self.sheet(g);
        self.build(g);
        self.px.fill(0xFF00_0000);
        self.depth.fill(1.0);
        // The camera: at the player's eyes, level, 53 degrees from top to bottom (what the
        // ray caster showed).
        let eye = at(g.x, g.y, 0.5 + libm::sinf(g.bob) * 0.012);
        let forward = [libm::cosf(g.angle), -libm::sinf(g.angle), 0.0];
        let view_proj = Mat4::perspective(0.927, w as f32 / h as f32, 0.04, 48.0).mul(&Mat4::look_at(eye, math::add(eye, forward), [0.0, 0.0, 1.0]));
        let vp = Viewport { x: 0.0, y: 0.0, w: w as f32, h: h as f32, min_depth: 0.0, max_depth: 1.0 };
        let solid = Pipeline { cull: Cull::Back, depth_compare: Compare::LessOrEqual, ..Pipeline::SOLID };
        // The squares in front, nearest first.
        self.order.clear();
        for (i, c) in self.middles.iter().enumerate() {
            let to = math::sub(*c, eye);
            if math::dot(to, forward) > -0.8 {
                self.order.push((math::dot(to, to), i as u32));
            }
        }
        self.order.sort_unstable_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(core::cmp::Ordering::Equal));
        self.indices.clear();
        for &(_, i) in &self.order {
            let b = i * 4;
            self.indices.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
        }
        let mut triangles = 0;
        if let Some(sheet) = &self.sheet {
            let doors = self.doors(g);
            let room = Room { mvp: view_proj, eye, sheet };
            let mut t = Target::new(w, h, &mut self.px, Some(&mut self.depth));
            triangles += g3d::draw(&mut t, &vp, &solid, &room, &self.deck.vertices, Some(&self.indices)).triangles;
            if !doors.indices.is_empty() {
                triangles += g3d::draw(&mut t, &vp, &solid, &room, &doors.vertices, Some(&doors.indices)).triangles;
            }
        }
        // The things, a mesh a colour.
        let mut paint: [Batch; 14] = core::array::from_fn(|_| Batch::default());
        self.things(g, &mut paint);
        self.robots(g, &mut paint);
        self.debris(g, &mut paint);
        let draw = |paint: &[Batch; 14], px: &mut Vec<u32>, depth: &mut Vec<f32>, view_proj: &Mat4, eye: V3| -> u32 {
            let mut n = 0;
            for (k, b) in paint.iter().enumerate() {
                if b.mesh.indices.is_empty() {
                    continue;
                }
                let shader = Solid { mvp: *view_proj, eye, colour: rgb_v(PAINTS[k].0), glow: PAINTS[k].1, alpha: 1.0 };
                let mut t = Target::new(w, h, px, Some(depth));
                n += g3d::draw(&mut t, &vp, &solid, &shader, &b.mesh.vertices, Some(&b.mesh.indices)).triangles;
            }
            n
        };
        triangles += draw(&paint, &mut self.px, &mut self.depth, &view_proj, eye);
        // Blasts: balls of light, see-through, over everything behind them.
        if !g.blasts.is_empty() {
            let mut glow = Batch::default();
            for b in &g.blasts {
                let r = 0.18 + 0.03 * (12 - b.2.min(12)) as f32;
                glow.add(&self.ball, &Mat4::translate(at(b.0, b.1, 0.45)).mul(&Mat4::scale([r, r, r])));
            }
            let shader = Solid { mvp: view_proj, eye, colour: [1.0, 0.72, 0.3], glow: 1.0, alpha: 0.7 };
            let pipe = Pipeline { blend: Blend::Add, depth_write: false, ..solid };
            let mut t = Target::new(w, h, &mut self.px, Some(&mut self.depth));
            triangles += g3d::draw(&mut t, &vp, &pipe, &shader, &glow.mesh.vertices, Some(&glow.mesh.indices)).triangles;
        }
        // The weapon in the player's hand, over everything (the depths start again for it).
        self.depth.fill(1.0);
        let mut paint: [Batch; 14] = core::array::from_fn(|_| Batch::default());
        let side = math::normalize(math::cross(forward, [0.0, 0.0, 1.0]));
        let sway = libm::sinf(g.bob);
        let hand = math::add(math::add(math::add(eye, math::scale(forward, 0.36)), math::scale(side, 0.125 + sway * 0.006)), [0.0, 0.0, -0.125 - sway.abs() * 0.008 - if g.muzzle > 0 { 0.006 } else { 0.0 }]);
        let hold = Mat4::translate(hand).mul(&Mat4::rotate_z(-g.angle));
        let mut part = |p: Paint, size: [f32; 3], off: [f32; 3]| bx(&mut paint, &self.cube, p, &hold, size, [off[0], off[1], off[2] - size[2] / 2.0]);
        match g.kit.weapon {
            0 => {
                part(Paint::Steel, [0.2, 0.03, 0.035], [0.02, 0.0, 0.0]);
                part(Paint::Dark, [0.07, 0.034, 0.07], [-0.07, 0.0, -0.04]);
                part(Paint::RedGlow, [0.015, 0.02, 0.02], [0.125, 0.0, 0.0]);
            }
            1 => {
                part(Paint::Dark, [0.24, 0.022, 0.026], [0.04, 0.017, 0.0]);
                part(Paint::Dark, [0.24, 0.022, 0.026], [0.04, -0.017, 0.0]);
                part(Paint::Wood, [0.12, 0.05, 0.05], [-0.1, 0.0, -0.015]);
            }
            _ => {
                part(Paint::Blue, [0.22, 0.045, 0.05], [0.02, 0.0, 0.0]);
                part(Paint::CyanGlow, [0.08, 0.05, 0.02], [0.03, 0.0, 0.012]);
                part(Paint::Dark, [0.06, 0.036, 0.07], [-0.08, 0.0, -0.045]);
            }
        }
        let fired = g.muzzle > 0;
        let _ = &mut part;
        if fired {
            let (p, r) = if g.kit.weapon == 2 { (Paint::CyanGlow, 0.035) } else { (Paint::WarmGlow, 0.045) };
            paint[p as usize].add(&self.ball, &hold.mul(&Mat4::translate([0.17, 0.0, 0.0])).mul(&Mat4::scale([r, r, r])));
        }
        triangles += draw(&paint, &mut self.px, &mut self.depth, &view_proj, eye);
        let _ = triangles;
        let took = crate::cpu::now_us() - started;
        self.took_us = if self.took_us == 0 { took } else { (self.took_us * 7 + took) / 8 };
    }

    /// The pick-ups, barrels, lamps and bolts.
    fn things(&self, g: &Shooter, paint: &mut [Batch; 14]) {
        let turn = g.ticks as f32 * 0.05;
        for t in g.things.iter().filter(|t| !t.taken) {
            let m = Mat4::translate(at(t.x, t.y, 0.0));
            // (Keys and weapons hover and turn, to be noticed.)
            let hover = Mat4::translate(at(t.x, t.y, 0.3 + 0.03 * libm::sinf(turn * 2.0))).mul(&Mat4::rotate_z(turn));
            match t.sprite {
                SP_HEALTH | SP_BIGHEALTH => {
                    let k = if t.sprite == SP_BIGHEALTH { 1.5 } else { 1.0 };
                    bx(paint, &self.cube, Paint::White, &m, [0.2 * k, 0.2 * k, 0.12 * k], [0.0, 0.0, 0.0]);
                    bx(paint, &self.cube, Paint::Red, &m, [0.14 * k, 0.045 * k, 0.012], [0.0, 0.0, 0.12 * k]);
                    bx(paint, &self.cube, Paint::Red, &m, [0.045 * k, 0.14 * k, 0.012], [0.0, 0.0, 0.12 * k]);
                }
                SP_ARMOUR => {
                    bx(paint, &self.cube, Paint::Blue, &m, [0.26, 0.12, 0.22], [0.0, 0.0, 0.02]);
                    bx(paint, &self.cube, Paint::Steel, &m, [0.3, 0.14, 0.05], [0.0, 0.0, 0.2]);
                    bx(paint, &self.cube, Paint::Cyan, &m, [0.08, 0.13, 0.08], [0.0, 0.0, 0.09]);
                }
                SP_SHELLS => {
                    for (dx, dy) in [(-0.06, 0.0), (0.05, 0.05), (0.04, -0.06)] {
                        paint[Paint::Red as usize].add(&self.drum, &m.mul(&Mat4::translate([dx, dy, 0.0])).mul(&Mat4::scale([0.035, 0.035, 0.1])));
                        paint[Paint::Gold as usize].add(&self.drum, &m.mul(&Mat4::translate([dx, dy, 0.1])).mul(&Mat4::scale([0.037, 0.037, 0.025])));
                    }
                }
                SP_CELLS => {
                    bx(paint, &self.cube, Paint::Dark, &m, [0.18, 0.18, 0.05], [0.0, 0.0, 0.0]);
                    bx(paint, &self.cube, Paint::CyanGlow, &m, [0.13, 0.13, 0.14], [0.0, 0.0, 0.05]);
                    bx(paint, &self.cube, Paint::Dark, &m, [0.18, 0.18, 0.04], [0.0, 0.0, 0.19]);
                }
                SP_REDKEY | SP_BLUEKEY => {
                    let p = if t.sprite == SP_REDKEY { Paint::RedGlow } else { Paint::CyanGlow };
                    bx(paint, &self.cube, p, &hover, [0.2, 0.025, 0.13], [0.0, 0.0, 0.0]);
                    bx(paint, &self.cube, Paint::White, &hover, [0.06, 0.03, 0.03], [-0.04, 0.0, 0.08]);
                }
                SP_SCATTER => {
                    bx(paint, &self.cube, Paint::Dark, &hover, [0.3, 0.03, 0.035], [0.04, 0.02, 0.03]);
                    bx(paint, &self.cube, Paint::Dark, &hover, [0.3, 0.03, 0.035], [0.04, -0.02, 0.03]);
                    bx(paint, &self.cube, Paint::Wood, &hover, [0.14, 0.06, 0.07], [-0.14, 0.0, 0.0]);
                }
                SP_PULSE => {
                    bx(paint, &self.cube, Paint::Blue, &hover, [0.3, 0.06, 0.07], [0.0, 0.0, 0.0]);
                    bx(paint, &self.cube, Paint::CyanGlow, &hover, [0.1, 0.065, 0.03], [0.02, 0.0, 0.07]);
                    bx(paint, &self.cube, Paint::Dark, &hover, [0.07, 0.045, 0.09], [-0.1, 0.0, -0.08]);
                }
                SP_BARREL => {
                    let d = |p: Paint, r: f32, z: f32, hh: f32, paint: &mut [Batch; 14]| paint[p as usize].add(&self.drum, &m.mul(&Mat4::translate([0.0, 0.0, z])).mul(&Mat4::scale([r, r, hh])));
                    d(Paint::Orange, 0.2, 0.0, 0.5, paint);
                    d(Paint::Dark, 0.21, 0.12, 0.04, paint);
                    d(Paint::Dark, 0.21, 0.36, 0.04, paint);
                    continue;
                }
                SP_LAMP => {
                    paint[Paint::Dark as usize].add(&self.drum, &m.mul(&Mat4::scale([0.07, 0.07, 0.04])));
                    paint[Paint::Steel as usize].add(&self.drum, &m.mul(&Mat4::scale([0.018, 0.018, 0.74])));
                    paint[Paint::WarmGlow as usize].add(&self.ball, &m.mul(&Mat4::translate([0.0, 0.0, 0.8])).mul(&Mat4::scale([0.085, 0.085, 0.085])));
                }
                _ => {
                    bx(paint, &self.cube, Paint::Green, &m, [0.16, 0.16, 0.16], [0.0, 0.0, 0.0]);
                }
            }
        }
        for b in &g.bolts {
            paint[Paint::WarmGlow as usize].add(&self.ball, &Mat4::translate(at(b.x, b.y, 0.42)).mul(&Mat4::scale([0.05, 0.05, 0.05])));
            paint[Paint::RedGlow as usize].add(&self.ball, &Mat4::translate(at(b.x - b.dx * 0.6, b.y - b.dy * 0.6, 0.42)).mul(&Mat4::scale([0.035, 0.035, 0.035])));
        }
    }

    /// The robots, each built of boxes and balls and turned to face the player; one just
    /// hit flashes white.
    fn robots(&mut self, g: &Shooter, paint: &mut [Batch; 14]) {
        if self.wrecked.len() != g.enemies.len() {
            self.wrecked = g.enemies.iter().map(|e| e.dead > 0).collect();
        }
        let float = libm::sinf(g.ticks as f32 * 0.1);
        for (i, e) in g.enemies.iter().enumerate() {
            if e.dead > 0 {
                if !self.wrecked[i] {
                    self.wrecked[i] = true;
                    self.wreck(e.kind, e.x, e.y, i as u32);
                }
                continue;
            }
            self.wrecked[i] = false;
            let face = -libm::atan2f(g.y - e.y, g.x - e.x);
            let hit = e.flash > 0;
            let lift = if e.kind == Kind::Drone { 0.42 + 0.04 * float } else { 0.0 };
            let m = Mat4::translate(at(e.x, e.y, lift)).mul(&Mat4::rotate_z(face));
            let scale = match e.kind {
                Kind::Hulk => 1.0,
                Kind::Warden => 1.42,
                _ => 1.0,
            };
            let m = m.mul(&Mat4::scale([scale, scale, scale]));
            let tint = |p: Paint| if hit { Paint::WhiteGlow } else { p };
            match e.kind {
                Kind::Drone => {
                    bx(paint, &self.cube, tint(Paint::Dark), &m, [0.42, 0.42, 0.03], [0.0, 0.0, -0.015]);
                    bx(paint, &self.cube, tint(Paint::Steel), &m, [0.1, 0.5, 0.06], [-0.02, 0.0, -0.03]);
                }
                Kind::Crawler => {
                    bx(paint, &self.cube, tint(Paint::Steel), &m, [0.5, 0.36, 0.14], [0.0, 0.0, 0.1]);
                    bx(paint, &self.cube, tint(Paint::Dark), &m, [0.3, 0.26, 0.09], [-0.04, 0.0, 0.24]);
                    bx(paint, &self.cube, tint(Paint::RedGlow), &m, [0.03, 0.22, 0.04], [0.25, 0.0, 0.15]);
                    for (dx, dy) in [(0.18, 0.2), (0.18, -0.2), (-0.18, 0.2), (-0.18, -0.2)] {
                        bx(paint, &self.cube, tint(Paint::Dark), &m, [0.1, 0.07, 0.12], [dx, dy, 0.0]);
                    }
                }
                Kind::Hulk | Kind::Warden => {
                    let (body, trim) = if e.kind == Kind::Warden { (Paint::Gold, Paint::Dark) } else { (Paint::Steel, Paint::Dark) };
                    for dy in [0.11, -0.11] {
                        bx(paint, &self.cube, tint(trim), &m, [0.15, 0.14, 0.4], [0.0, dy, 0.0]);
                        bx(paint, &self.cube, tint(body), &m, [0.13, 0.12, 0.4], [0.0, dy * 2.9, 0.36]);
                        bx(paint, &self.cube, tint(trim), &m, [0.17, 0.16, 0.1], [0.0, dy * 2.9, 0.72]);
                    }
                    bx(paint, &self.cube, tint(body), &m, [0.3, 0.46, 0.42], [0.0, 0.0, 0.4]);
                    bx(paint, &self.cube, tint(trim), &m, [0.2, 0.22, 0.17], [0.0, 0.0, 0.82]);
                    bx(paint, &self.cube, tint(Paint::RedGlow), &m, [0.02, 0.16, 0.04], [0.1, 0.0, 0.9]);
                    if e.kind == Kind::Warden {
                        bx(paint, &self.cube, tint(Paint::CyanGlow), &m, [0.03, 0.16, 0.16], [0.15, 0.0, 0.52]);
                        for dy in [0.2, -0.2] {
                            bx(paint, &self.cube, tint(trim), &m, [0.36, 0.08, 0.08], [0.08, dy, 0.84]);
                        }
                    }
                }
            }
            if e.kind == Kind::Drone {
                let p = if hit { Paint::WhiteGlow } else { Paint::Steel };
                paint[p as usize].add(&self.ball, &m.mul(&Mat4::scale([0.17, 0.17, 0.15])));
                let p = if hit { Paint::WhiteGlow } else { Paint::RedGlow };
                paint[p as usize].add(&self.ball, &m.mul(&Mat4::translate([0.13, 0.0, 0.0])).mul(&Mat4::scale([0.06, 0.06, 0.06])));
            }
        }
    }

    /// A robot has been destroyed: its pieces are thrown out from where it stood.
    fn wreck(&mut self, kind: Kind, x: f32, y: f32, seed: u32) {
        let (n, big, body) = match kind {
            Kind::Drone => (6, 0.09, Paint::Steel),
            Kind::Crawler => (8, 0.11, Paint::Steel),
            Kind::Hulk => (11, 0.14, Paint::Steel),
            Kind::Warden => (16, 0.17, Paint::Gold),
        };
        // (The oldest pieces make room for new ones.)
        while self.pieces.len() + n > 96 {
            let old = self.pieces.remove(0);
            self.world.remove(old.body);
            for p in self.pieces.iter_mut() {
                if p.body > old.body {
                    p.body -= 1;
                }
            }
        }
        let mut s = seed.wrapping_mul(0x9E37_79B9) | 1;
        let mut rnd = move || {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            (s >> 8) as f32 / (1u32 << 24) as f32
        };
        for k in 0..n {
            let size = [big * (0.5 + rnd()), big * (0.5 + rnd()), big * (0.4 + 0.6 * rnd())];
            let a = rnd() * core::f32::consts::TAU;
            let out = 0.6 + 1.7 * rnd();
            let p = at(x + 0.12 * libm::cosf(a), y + 0.12 * libm::sinf(a), 0.15 + 0.6 * rnd());
            let b = Body::block([size[0] as f64, size[1] as f64, size[2] as f64], 1.0)
                .at([p[0] as f64, p[1] as f64, p[2] as f64])
                .moving([(out * libm::cosf(a)) as f64, (-out * libm::sinf(a)) as f64, 1.5 + 2.5 * rnd() as f64], [(rnd() * 16.0 - 8.0) as f64, (rnd() * 16.0 - 8.0) as f64, (rnd() * 10.0 - 5.0) as f64])
                .surface(0.6, 0.3);
            let paint = if k % 4 == 3 { Paint::Dark } else if k % 5 == 4 { Paint::Orange } else { body };
            self.pieces.push(Piece { body: self.world.add(b), size, paint });
        }
    }

    /// The pieces moved on (by the time since the last picture), kept out of the walls,
    /// and drawn where they are.
    fn debris(&mut self, g: &Shooter, paint: &mut [Batch; 14]) {
        let now = crate::cpu::now_us();
        if !self.pieces.is_empty() && matches!(g.state, super::State::Playing) {
            self.owed = (self.owed + (now.saturating_sub(self.last_us)) as f64 / 1e6).min(0.05);
            let dt = 1.0 / 60.0;
            while self.owed >= dt {
                self.world.step(dt);
                self.owed -= dt;
                // A piece that has got into a wall goes back the way it came.
                for p in &self.pieces {
                    let b = &mut self.world.bodies[p.body];
                    let c = g.cell(libm::floor(b.pos[0]) as i32, libm::floor(-b.pos[1]) as i32);
                    if c != EMPTY && !b.asleep {
                        b.pos[0] -= b.vel[0] * dt * 1.5;
                        b.pos[1] -= b.vel[1] * dt * 1.5;
                        b.vel[0] *= -0.4;
                        b.vel[1] *= -0.4;
                    }
                }
            }
        }
        self.last_us = now;
        for p in &self.pieces {
            let b = &self.world.bodies[p.body];
            paint[p.paint as usize].add(&self.cube, &stage::pose(b.pos, &b.matrix()).mul(&Mat4::translate([0.0, 0.0, -p.size[2] / 2.0])).mul(&Mat4::scale(p.size)));
        }
    }
}
