//! Neon Grill's machine in three dimensions, as the player standing at it sees it: drawn by
//! Theos's 3D graphics core on the games' stage, from the physics itself.
//!
//! - The playfield is the table's flat artwork (`art.rs`) on a plane, with its lamps unlit;
//!   a lamp that's on is its lit picture laid over its place.
//! - Everything the ball can meet is drawn from its solid body in the physics (`machine.rs`),
//!   face by face, where the physics has it now: chrome rails, white rubbers and drums with
//!   the dishes on top, the flippers, the drop targets sinking, the spinner turning on its
//!   axle, the gate's flap swinging, the plunger, the steel balls, and the ramp's see-through
//!   plastic, slab by slab, that the balls climb.
//! - Round it the cabinet: wooden sides with a checkered trim and the lockdown bar; behind it
//!   the backbox, with the dot-matrix display lit in it.
//!
//! What never moves is drawn once, four times over a fraction of a pixel apart for smooth
//! edges, and kept with its depths; each frame starts from that and adds what moves.

use alloc::vec::Vec;

use super::art::Art;
use super::machine::{T_PLUNGER, T_RAMP, T_SPINNER, T_STOP};
use super::{dot_text, Pinball, BUMPERS, T_BUMPER, T_FLIPPER, T_GATE, T_SLING, T_TARGET, T_WALL};
use crate::g3d::math::Mat4;
use crate::g3d::mesh::{Mesh, Vertex};
use crate::g3d::Texture;
use crate::games::stage::{self, Batch, Look, Show, Stage};
use crate::gfx::{rgb, Canvas};
use crate::math::rigid3::{Body, Shape};

const SIDE: f32 = 0.9;
const BACK: f32 = 1.5;
/// The backbox: how wide, deep and tall, and how far up its foot is.
const BOX: [f32; 3] = [6.9, 0.75, 4.2];
const BOX_FOOT: f32 = 0.9;
/// How deep the cabinet's body is under the playfield, and how far down the floor is.
const LEGS_AT: f32 = 1.7;
const FLOOR: f32 = 8.4;

/// A place in the machine (millimetres: x across, y towards the player, z up) on the stage
/// (hundreds of millimetres, the playfield's middle at the origin, y away from the player).
fn stage_point(p: [f64; 3]) -> [f32; 3] {
    [((p[0] - 310.0) / 100.0) as f32, ((500.0 - p[1]) / 100.0) as f32, (p[2] / 100.0) as f32]
}

/// A place on the table (its own units: 620 by 1000, y towards the player) on the stage.
fn at(x: f32, y: f32) -> [f32; 2] {
    [(x - 310.0) / 100.0, (500.0 - y) / 100.0]
}

/// A solid body as it is now, its faces added to `m` on the stage. (The stage's y runs the
/// other way from the machine's, which turns a face's corners round: they're taken in the
/// other order, so each face still goes anticlockwise seen from outside.)
fn add_body(m: &mut Mesh, b: &Body) {
    let r = b.matrix();
    let turn = |v: [f64; 3]| [r[0][0] * v[0] + r[0][1] * v[1] + r[0][2] * v[2], r[1][0] * v[0] + r[1][1] * v[1] + r[1][2] * v[2], r[2][0] * v[0] + r[2][1] * v[1] + r[2][2] * v[2]];
    match &b.shape {
        Shape::Hull(h) => {
            for f in 0..h.faces.len() {
                let n = turn(h.faces[f].normal);
                let normal = [n[0] as f32, -n[1] as f32, n[2] as f32];
                let base = m.vertices.len() as u32;
                let corners = h.corners(f);
                for &c in corners.iter().rev() {
                    m.vertices.push(Vertex { pos: stage_point(b.world(h.pts[c as usize])), normal, uv: [0.0, 0.0] });
                }
                for k in 1..corners.len().saturating_sub(1) as u32 {
                    m.indices.extend_from_slice(&[base, base + k, base + k + 1]);
                }
            }
        }
        _ => {}
    }
}

/// A lit lamp: its part of the sheet of lit pictures, and its place and size on the table.
struct Lit {
    part: [f32; 4],
    middle: [f32; 2],
    size: [f32; 2],
}

pub(super) struct Table3d {
    stage: Stage,
    /// The artwork these were made from, and the picture's size.
    key: i32,
    size: (usize, usize),
    field: Option<Texture>,
    lamps: Option<Texture>,
    lit: Vec<Lit>,
    /// Each bumper's top, dark and lit.
    caps: Vec<[Texture; 2]>,
    trim: Option<Texture>,
    /// The backbox's front: its glass picture with the display, and what the display said.
    glass: Option<Texture>,
    shown: (alloc::string::String, alloc::string::String, usize),
    rails: Mesh,
    rubbers: Mesh,
    drums: Mesh,
    ramp: Mesh,
    woods: Mesh,
    chrome: Mesh,
    trims: Mesh,
    backbox: Mesh,
    /// The cabinet's body under the playfield and its legs (seen in the whole machine's view).
    body: Mesh,
    legs: Mesh,
    view: u8,
    cap: Mesh,
    ball: Mesh,
    plate: Mesh,
    kept: bool,
    /// How long the last frame took to draw (microseconds), smoothed.
    pub took_us: u64,
}

impl Table3d {
    pub(super) fn new() -> Table3d {
        Table3d {
            stage: Stage::new(),
            key: 0,
            size: (0, 0),
            field: None,
            lamps: None,
            lit: Vec::new(),
            caps: Vec::new(),
            trim: None,
            glass: None,
            shown: (alloc::string::String::new(), alloc::string::String::new(), usize::MAX),
            rails: Mesh::default(),
            rubbers: Mesh::default(),
            drums: Mesh::default(),
            ramp: Mesh::default(),
            woods: Mesh::default(),
            chrome: Mesh::default(),
            trims: Mesh::default(),
            backbox: Mesh::default(),
            body: Mesh::default(),
            legs: Mesh::default(),
            view: u8::MAX,
            cap: stage::drum(0.25, 0.31, 0.1, 28),
            ball: Mesh::sphere(12, 18),
            plate: stage::plate(1.0, 1.0),
            kept: false,
            took_us: 0,
        }
    }

    /// The pictures: the playfield with its lamps unlit, the lit lamps on one sheet, the
    /// bumpers' tops, and the cabinet's checkered trim.
    fn pictures(&mut self, p: &Pinball, a: &Art, s: f32) {
        let (w, h) = (a.flat.w, a.flat.h);
        let mut c = Canvas::new(w, h);
        c.draw_image(&a.flat, 0, 0);
        for (i, d) in p.lamp_defs.iter().enumerate() {
            let sp = &a.lamps[i][0];
            c.draw_image(&sp.img, (d.x * s) as i32 - sp.ox, (d.y * s) as i32 - sp.oy);
        }
        self.field = Some(stage::picture(&c));
        // The lit lamps: a sheet of them, eight across, each with its see-through edges.
        let cell = a.lamps.iter().map(|l| l[1].img.w.max(l[1].img.h)).max().unwrap_or(8) + 2;
        let rows = a.lamps.len().div_ceil(8).max(1);
        let (sw, sh) = (cell * 8, cell * rows);
        let mut px = alloc::vec![0u32; sw * sh];
        self.lit.clear();
        for (i, d) in p.lamp_defs.iter().enumerate() {
            let sp = &a.lamps[i][1];
            let (cx, cy) = ((i % 8) * cell + 1, (i / 8) * cell + 1);
            for y in 0..sp.img.h {
                for x in 0..sp.img.w {
                    let v = sp.img.px[y * sp.img.w + x];
                    px[(cy + y) * sw + cx + x] = if sp.img.opaque { v | 0xFF00_0000 } else { v };
                }
            }
            let part = [cx as f32 / sw as f32, cy as f32 / sh as f32, (cx + sp.img.w) as f32 / sw as f32, (cy + sp.img.h) as f32 / sh as f32];
            let middle = at(d.x + (sp.img.w as f32 / 2.0 - sp.ox as f32) / s, d.y + (sp.img.h as f32 / 2.0 - sp.oy as f32) / s);
            self.lit.push(Lit { part, middle, size: [sp.img.w as f32 / s / 100.0, sp.img.h as f32 / s / 100.0] });
        }
        self.lamps = Some(Texture::new(sw, sh, px));
        // The bumpers' tops: the dish's picture in the middle of a red rim.
        self.caps.clear();
        for b in &a.bumpers {
            let side = (b[0].img.w.max(b[0].img.h)) as i32;
            let top = |sp: &super::art::Sprite| {
                let mut c = Canvas::new(side as usize, side as usize);
                c.fill_rect(0, 0, side, side, rgb(196, 30, 44));
                c.draw_image(&sp.img, (side - sp.img.w as i32) / 2, (side - sp.img.h as i32) / 2);
                stage::picture(&c)
            };
            self.caps.push([top(&b[0]), top(&b[1])]);
        }
        // Red and white squares, two rows of them.
        let mut c = Canvas::new(40 * 24, 48);
        for k in 0..40 {
            for row in 0..2 {
                c.fill_rect(k * 24, row * 24, 24, 24, if (k + row) % 2 == 0 { rgb(206, 32, 40) } else { rgb(244, 240, 232) });
            }
        }
        self.trim = Some(stage::picture(&c));
    }

    /// The backbox's glass: the machine's name in neon over a dark diner sky, and the
    /// dot-matrix display showing the score and the message.
    fn glass(&mut self, score: &str, message: &str, scroll: usize) {
        let (w, h) = (552usize, 336usize);
        let mut c = Canvas::new(w, h);
        for y in 0..h as i32 {
            let t = (y * 255 / h as i32) as u32;
            c.fill_rect(0, y, w as i32, 1, crate::gfx::mix(rgb(40, 10, 60), rgb(12, 6, 24), t));
        }
        // Stars, a checkered band and the name.
        for k in 0..60u32 {
            let (x, y) = ((k * 97 % w as u32) as i32, (k * 53 % 120) as i32);
            c.fill_rect(x, y, 2, 2, rgb(255, 230, 250));
        }
        for k in 0..(w as i32 / 16) {
            c.fill_rect(k * 16, 150, 16, 10, if k % 2 == 0 { rgb(206, 32, 40) } else { rgb(244, 240, 232) });
        }
        for (dx, dy) in [(-3, 0), (3, 0), (0, -3), (0, 3)] {
            c.text_centered(w as i32 / 2 + dx, 44 + dy, "NEON GRILL", crate::gfx::Size::Large, true, rgb(160, 20, 100));
        }
        c.text_centered(w as i32 / 2, 44, "NEON GRILL", crate::gfx::Size::Large, true, rgb(255, 210, 236));
        c.text_centered(w as i32 / 2, 104, "OPEN ALL NIGHT", crate::gfx::Size::Medium, true, rgb(90, 230, 240));
        // The display: chrome bezel, black glass, amber dots.
        let (dx, dy) = (138, 178);
        c.round_rect(dx - 6, dy - 6, 288, 98, 9, rgb(170, 176, 190));
        c.round_rect(dx, dy, 276, 86, 6, rgb(8, 6, 6));
        let (amber, dim) = (rgb(255, 150, 40), rgb(52, 26, 10));
        dot_text(&mut c, dx + 6, dy + 8, score, 4, 11, amber, dim, 0);
        dot_text(&mut c, dx + 9, dy + 52, message, 3, 14, amber, dim, scroll);
        self.glass = Some(stage::picture(&c));
    }

    /// The solid things that never move, from the physics' own bodies, and the cabinet.
    fn shapes(&mut self, p: &Pinball) {
        let (mut rails, mut rubbers, mut drums, mut ramp) = (Mesh::default(), Mesh::default(), Mesh::default(), Mesh::default());
        for b in &p.machine.world.bodies {
            match b.tag {
                T_WALL | T_STOP => add_body(&mut rails, b),
                t if (T_SLING..T_SLING + 3).contains(&t) => add_body(&mut rubbers, b),
                t if (T_BUMPER..T_BUMPER + 3).contains(&t) => add_body(&mut drums, b),
                T_RAMP => add_body(&mut ramp, b),
                _ => {}
            }
        }
        (self.rails, self.rubbers, self.drums, self.ramp) = (rails, rubbers, drums, ramp);
        // The cabinet: wooden sides and back, the lockdown bar, the trim inside, and the
        // backbox standing behind.
        let same = Mat4::IDENTITY;
        let (mut woods, mut chrome, mut trims) = (Batch::default(), Batch::default(), Batch::default());
        for x in [-3.26f32, 3.26] {
            woods.add(&stage::block(0.3, 10.7, SIDE, 0.04), &Mat4::translate([x, 0.0, -0.02]));
        }
        woods.add(&stage::block(6.82, 0.3, BACK, 0.04), &Mat4::translate([0.0, 5.15, -0.02]));
        chrome.add(&stage::block(6.9, 0.34, 0.42, 0.1), &Mat4::translate([0.0, -5.18, -0.02]));
        trims.add(&upright([-3.105, -5.0], [-3.105, 5.0], 0.32, SIDE - 0.06), &same);
        trims.add(&upright([3.105, 5.0], [3.105, -5.0], 0.32, SIDE - 0.06), &same);
        trims.add(&upright([-3.1, 4.995], [3.1, 4.995], 0.32, BACK - 0.08), &same);
        let mut backbox = Batch::default();
        backbox.add(&stage::block(BOX[0], BOX[1], BOX[2], 0.06), &Mat4::translate([0.0, 5.3 + BOX[1] / 2.0, BOX_FOOT]));
        // (Its neck down to the cabinet.)
        backbox.add(&stage::block(6.0, 0.5, BOX_FOOT, 0.02), &Mat4::translate([0.0, 5.3 + BOX[1] / 2.0, 0.0]));
        let mut body = Batch::default();
        body.add(&stage::block(6.82, 10.7, LEGS_AT - 0.02, 0.06), &Mat4::translate([0.0, 0.0, -LEGS_AT]));
        let mut legs = Batch::default();
        let leg = stage::drum(0.16, 0.13, FLOOR - LEGS_AT, 12);
        for (x, y) in [(-3.0f32, -5.0f32), (3.0, -5.0), (-3.0, 5.0), (3.0, 5.0)] {
            legs.add(&leg, &Mat4::translate([x, y, -FLOOR]));
        }
        self.woods = woods.mesh;
        self.chrome = chrome.mesh;
        self.trims = trims.mesh;
        self.backbox = backbox.mesh;
        self.body = body.mesh;
        self.legs = legs.mesh;
    }

    /// The table as it is now, into `c` at (x0, y0), `w` by `h` pixels.
    pub(super) fn draw(&mut self, p: &Pinball, c: &mut Canvas, x0: i32, y0: i32, w: usize, h: usize, s: f32) {
        let Some(a) = p.art.as_ref() else { return };
        let started = crate::cpu::now_us();
        if self.key != a.key || self.field.is_none() {
            self.pictures(p, a, s);
            self.shapes(p);
            self.key = a.key;
            self.kept = false;
        }
        if self.size != (w, h) || self.view != p.view {
            self.size = (w, h);
            self.view = p.view;
            self.kept = false;
        }
        let shown = p.display();
        if shown != self.shown || self.glass.is_none() {
            self.glass(&shown.0, &shown.1, shown.2);
            self.shown = shown;
        }
        let same = Mat4::IDENTITY;
        let light = crate::g3d::math::normalize([-0.3, -0.5, 0.82]);
        if !self.kept {
            // What never moves, four times over for smooth edges, and kept.
            for _ in 0..4 {
                let st = &mut self.stage;
                st.begin(w, h, 0x7AB1E);
                st.backdrop(rgb(16, 12, 26), rgb(8, 6, 14));
                st.light = light;
                if p.view == 0 {
                    // Standing at the machine: the playfield as big as it goes.
                    st.look_down([0.0, 0.25, 0.0], 3.42, 5.4, 0.5, 0.8, 0.6, 0.985);
                } else {
                    // Further back and to the right: the whole machine, legs, cabinet and
                    // backbox, three quarters on.
                    st.camera([8.8, -15.8, 7.4], [0.0, 1.0, -1.0], [0.0, 0.0, 1.0], 0.72);
                }
                st.put(&self.chrome, &same, &Look::plain(rgb(200, 204, 212)).shiny(0.9));
                st.put(&self.rails, &same, &Look::plain(rgb(206, 210, 218)).shiny(0.9));
                st.put(&self.rubbers, &same, &Look::plain(rgb(240, 238, 232)).shiny(0.2));
                st.put(&self.drums, &same, &Look::plain(rgb(244, 240, 232)).shiny(0.5));
                for (k, &(bx, by)) in BUMPERS.iter().enumerate() {
                    let b = at(bx, by);
                    if let Some(cap) = self.caps.get(k) {
                        st.put(&self.cap, &Mat4::translate([b[0], b[1], 0.3]), &Look::with(&cap[0]).shiny(0.3));
                    }
                }
                if let Some(t) = &self.trim {
                    st.put(&self.trims, &same, &Look::with(t));
                }
                st.put(&self.woods, &same, &Look::plain(rgb(40, 30, 44)).shiny(0.25));
                st.put(&self.backbox, &same, &Look::plain(rgb(34, 26, 40)).shiny(0.3));
                if p.view != 0 {
                    st.put(&self.body, &same, &Look::plain(rgb(40, 30, 44)).shiny(0.25));
                    st.put(&self.legs, &same, &Look::plain(rgb(200, 204, 212)).chrome(0.7).shiny(0.9));
                    st.put(&stage::plate(400.0, 400.0), &Mat4::translate([0.0, 0.0, -FLOOR]), &Look::plain(rgb(14, 10, 22)).shiny(0.0));
                }
                if let Some(f) = &self.field {
                    st.put(&stage::plate(6.2, 10.0), &same, &Look::with(f));
                }
                st.shadows(&[&self.rails, &self.drums, &self.rubbers], 0.0, 0.3);
                st.end();
            }
            self.stage.keep();
            self.kept = true;
        }
        let st = &mut self.stage;
        st.back();
        st.steady();
        st.light = light;
        // The backbox's glass, lit from behind.
        if let Some(g) = &self.glass {
            let face = Mat4::translate([0.0, 5.3 - 0.005, BOX_FOOT + BOX[2] * 0.5]).mul(&Mat4::rotate_x(core::f32::consts::FRAC_PI_2)).mul(&Mat4::scale([BOX[0] * 0.94, BOX[2] * 0.9, 1.0]));
            st.put(&self.plate, &face, &Look::with(g).glowing(0.9).two_sided());
        }
        // The lamps that are on.
        let on = p.lamp_states();
        let mut lit = Batch::default();
        for (i, l) in self.lit.iter().enumerate() {
            if on[i] {
                lit.add_part(&self.plate, &Mat4::translate([l.middle[0], l.middle[1], 0.004]).mul(&Mat4::scale([l.size[0], l.size[1], 1.0])), l.part);
            }
        }
        if let Some(t) = &self.lamps {
            st.decal(&lit.mesh, &same, &Look::with(t).glowing(1.0));
        }
        // A bumper that has just been hit: its lit top.
        for (k, &(bx, by)) in BUMPERS.iter().enumerate() {
            if p.flash[k] > 0 {
                let b = at(bx, by);
                if let Some(cap) = self.caps.get(k) {
                    st.put(&self.cap, &Mat4::translate([b[0], b[1], 0.305]).mul(&Mat4::scale([1.04, 1.04, 1.0])), &Look::with(&cap[1]).glowing(0.7));
                }
            }
        }
        // What moves, where the physics has it: the drop targets, the flippers, the spinner,
        // the gate's flap and the plunger.
        let (mut targets, mut flippers, mut metal) = (Mesh::default(), Mesh::default(), Mesh::default());
        let mut spinner = Mesh::default();
        for b in &p.machine.world.bodies {
            if b.off {
                continue;
            }
            match b.tag {
                t if (T_TARGET..T_TARGET + 4).contains(&t) => add_body(&mut targets, b),
                T_FLIPPER => add_body(&mut flippers, b),
                T_SPINNER => add_body(&mut spinner, b),
                T_GATE | T_PLUNGER => add_body(&mut metal, b),
                _ => {}
            }
        }
        st.put(&targets, &same, &Look::plain(rgb(255, 210, 60)).shiny(0.5));
        st.put(&flippers, &same, &Look::plain(rgb(255, 64, 150)).shiny(0.7));
        st.put(&spinner, &same, &Look::plain(if p.flash[5] > 0 { rgb(255, 240, 150) } else { rgb(255, 196, 60) }).shiny(0.6));
        st.put(&metal, &same, &Look::plain(rgb(210, 214, 222)).shiny(0.9).chrome(0.5));
        // The balls (wherever they are: on the playfield, up the ramp, in the air), and their
        // shadows on the playfield; then the ramp's plastic over them.
        let r = super::BALL_R / 100.0;
        let mut balls = Batch::default();
        for b in &p.balls {
            let c = stage_point([b.x as f64, b.y as f64, b.z as f64]);
            balls.add(&self.ball, &Mat4::translate(c).mul(&Mat4::scale([r, r, r])));
        }
        st.put(&balls.mesh, &same, &Look::plain(rgb(226, 230, 238)).shiny(1.0).chrome(0.8));
        st.shadows(&[&flippers, &balls.mesh, &spinner, &targets], 0.0, 0.32);
        st.put(&self.ramp, &same, &Look::plain(rgb(255, 150, 205)).clear(0.45).two_sided().shiny(0.6));
        // (A nudge shakes the picture a moment.)
        let (sx, sy) = p.shake();
        st.show(c, x0 + (sx * w as f32) as i32, y0 + (sy * h as f32) as i32);
        let took = crate::cpu::now_us() - started;
        self.took_us = if self.took_us == 0 { took } else { (self.took_us * 7 + took) / 8 };
    }
}

/// An upright wall from `a` to `b` on the table, from height `z0` to `z1`, facing to the
/// left of that direction; its picture runs along it once.
fn upright(a: [f32; 2], b: [f32; 2], z0: f32, z1: f32) -> Mesh {
    let d = [b[0] - a[0], b[1] - a[1]];
    let l = libm::sqrtf(d[0] * d[0] + d[1] * d[1]).max(1e-6);
    let normal = [d[1] / l, -d[0] / l, 0.0];
    let v = |p: [f32; 2], z: f32, uv: [f32; 2]| Vertex { pos: [p[0], p[1], z], normal, uv };
    Mesh { vertices: alloc::vec![v(a, z0, [0.0, 1.0]), v(b, z0, [1.0, 1.0]), v(b, z1, [1.0, 0.0]), v(a, z1, [0.0, 0.0])], indices: alloc::vec![0, 1, 2, 0, 2, 3] }
}
