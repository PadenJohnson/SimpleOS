//! Neon Grill's table in three dimensions, as the player standing at the machine sees it:
//! drawn by Solon's 3D graphics core on the games' stage.
//!
//! - The playfield is the table's flat artwork (`art.rs`) on a plane, with its lamps unlit;
//!   a lamp that's on is its lit picture laid over its place.
//! - Everything the ball can hit stands on it as a solid thing, made from the very shapes
//!   the physics uses (`math::rigid`'s bodies): each wall, post and guide a chrome bar,
//!   the slingshots white plastic with their rubbers, the bumpers drums with their dishes
//!   on top, the drop targets blocks that go down into the table, the flippers bars that
//!   turn, the ball a chrome ball. The ramp is see-through plastic the ball climbs.
//! - Round it the cabinet: wooden sides with a checkered trim, the back panel, and the
//!   lockdown bar at the front.
//!
//! What never moves (cabinet, playfield, rails, bumpers, slingshots) is drawn once, four
//! times over a fraction of a pixel apart for smooth edges, and kept with its depths; each
//! frame starts from that and adds what moves (lamps, targets, flippers, the spinner, the
//! plunger, the balls, the ramp), so a frame costs a copy and a few small things.

use alloc::vec::Vec;

use super::art::Art;
use super::{ramp_point, Pinball, BALL_R, BUMPERS, FLIP_LEN, FLIP_R, REST, SPINNER, TARGET_X, TARGET_Y, T_BUMPER, T_GATE, T_SLING, T_WALL};
use crate::g3d::math::Mat4;
use crate::g3d::mesh::{Mesh, Vertex};
use crate::g3d::Texture;
use crate::games::stage::{self, Batch, Look, Show, Stage};
use crate::gfx::{rgb, Canvas};
use crate::math::rigid::Shape;

/// How high things stand (the table is 6.2 wide and 10 long in these units).
const RAIL: f32 = 0.24;
const SIDE: f32 = 0.9;
const BACK: f32 = 1.5;
/// The ramp: half its width, and how high its middle is.
const RAMP_HALF: f32 = 0.2;
const RAMP_HIGH: f32 = 0.62;

/// A place on the table (its own units: 620 by 1000, y towards the player) on the stage.
fn at(x: f32, y: f32) -> [f32; 2] {
    [(x - 310.0) / 100.0, (500.0 - y) / 100.0]
}

/// How high the ramp is a share `t` of the way along it.
fn ramp_height(t: f32) -> f32 {
    let s = libm::sinf(t.clamp(0.0, 1.0) * core::f32::consts::PI);
    RAMP_HIGH * libm::sqrtf(s.max(0.0))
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
    rails: Mesh,
    rubbers: Mesh,
    plastics: Mesh,
    drums: Mesh,
    woods: Mesh,
    chrome: Mesh,
    trims: Mesh,
    ramp: Mesh,
    cap: Mesh,
    ball: Mesh,
    target: Mesh,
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
            rails: Mesh::default(),
            rubbers: Mesh::default(),
            plastics: Mesh::default(),
            drums: Mesh::default(),
            woods: Mesh::default(),
            chrome: Mesh::default(),
            trims: Mesh::default(),
            ramp: Mesh::default(),
            cap: stage::drum(0.25, 0.31, 0.1, 28),
            ball: Mesh::sphere(12, 18),
            target: stage::block(0.1, 0.4, 0.28, 0.03),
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

    /// The solid things that never move, from the physics' own shapes and the table's
    /// measurements.
    fn shapes(&mut self, p: &Pinball) {
        let (mut rails, mut rubbers, mut drums) = (Batch::default(), Batch::default(), Batch::default());
        let same = Mat4::IDENTITY;
        for b in &p.world.bodies {
            match (&b.shape, b.tag) {
                (Shape::Poly { pts, .. }, T_WALL | T_GATE | T_SLING) if pts.len() == 2 => {
                    let (a, c) = (b.world(pts[0]), b.world(pts[1]));
                    let (a, c) = (at(a[0] as f32, a[1] as f32), at(c[0] as f32, c[1] as f32));
                    // (Nothing to see of the walls that are the cabinet's own sides.)
                    if a[0].abs() > 3.05 && c[0].abs() > 3.05 {
                        continue;
                    }
                    match b.tag {
                        T_SLING => rubbers.add(&stage::bar(a, c, 0.035, 0.035, RAIL * 0.8), &same),
                        T_GATE => rails.add(&stage::bar(a, c, 0.018, 0.018, RAIL * 0.7), &same),
                        _ => rails.add(&stage::bar(a, c, 0.04, 0.04, RAIL), &same),
                    }
                }
                (Shape::Circle(r), T_BUMPER) => {
                    let c = at(b.pos[0] as f32, b.pos[1] as f32);
                    drums.add(&stage::drum(*r as f32 / 100.0 * 0.82, *r as f32 / 100.0 * 0.82, 0.24, 24), &Mat4::translate([c[0], c[1], 0.0]));
                }
                _ => {}
            }
        }
        self.rails = rails.mesh;
        self.rubbers = rubbers.mesh;
        self.drums = drums.mesh;
        // The slingshots' plastics.
        let mut plastics = Batch::default();
        for tri in [[(118.0, 712.0), (162.0, 835.0), (118.0, 800.0)], [(457.0, 712.0), (457.0, 800.0), (413.0, 835.0)]] {
            let mut out: Vec<[f32; 2]> = tri.iter().map(|&(x, y)| at(x, y)).collect();
            // (Anticlockwise seen from above.)
            let area = (out[1][0] - out[0][0]) * (out[2][1] - out[0][1]) - (out[1][1] - out[0][1]) * (out[2][0] - out[0][0]);
            if area < 0.0 {
                out.reverse();
            }
            plastics.add(&stage::prism(&out, RAIL * 0.7), &same);
        }
        self.plastics = plastics.mesh;
        // The cabinet: wooden sides and back, the lockdown bar, and the trim inside.
        let (mut woods, mut chrome, mut trims) = (Batch::default(), Batch::default(), Batch::default());
        for x in [-3.26f32, 3.26] {
            woods.add(&stage::block(0.3, 10.7, SIDE, 0.04), &Mat4::translate([x, 0.0, -0.02]));
        }
        woods.add(&stage::block(6.82, 0.3, BACK, 0.04), &Mat4::translate([0.0, 5.15, -0.02]));
        chrome.add(&stage::block(6.9, 0.34, 0.42, 0.1), &Mat4::translate([0.0, -5.18, -0.02]));
        trims.add(&upright([-3.105, -5.0], [-3.105, 5.0], RAIL, SIDE - 0.06), &same);
        trims.add(&upright([3.105, 5.0], [3.105, -5.0], RAIL, SIDE - 0.06), &same);
        trims.add(&upright([-3.1, 4.995], [3.1, 4.995], RAIL, BACK - 0.08), &same);
        self.woods = woods.mesh;
        self.chrome = chrome.mesh;
        self.trims = trims.mesh;
        // The ramp: a strip of see-through plastic with a low wall each side.
        let mut ramp = Mesh::default();
        let n = 48;
        let rim = |k: usize| -> ([f32; 3], [f32; 3]) {
            let d = p.ramp_len * k as f32 / n as f32;
            let (x, y) = ramp_point(d);
            let (x2, y2) = ramp_point((d + 4.0).min(p.ramp_len));
            let (x1, y1) = ramp_point((d - 4.0).max(0.0));
            let (c, f) = (at(x, y), [(x2 - x1) / 100.0, (y1 - y2) / 100.0]);
            let l = libm::sqrtf(f[0] * f[0] + f[1] * f[1]).max(1e-6);
            let side = [-f[1] / l * RAMP_HALF, f[0] / l * RAMP_HALF];
            let z = ramp_height(k as f32 / n as f32);
            ([c[0] + side[0], c[1] + side[1], z], [c[0] - side[0], c[1] - side[1], z])
        };
        let mut quad = |q: [[f32; 3]; 4], normal: [f32; 3]| {
            let base = ramp.vertices.len() as u32;
            for v in q {
                ramp.vertices.push(Vertex { pos: v, normal, uv: [0.0, 0.0] });
            }
            ramp.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        };
        for k in 0..n {
            let ((l0, r0), (l1, r1)) = (rim(k), rim(k + 1));
            quad([r0, r1, l1, l0], [0.0, 0.0, 1.0]);
            let up = |v: [f32; 3]| [v[0], v[1], v[2] + 0.11];
            quad([l0, l1, up(l1), up(l0)], [0.3, 0.0, 0.95]);
            quad([r1, r0, up(r0), up(r1)], [-0.3, 0.0, 0.95]);
        }
        self.ramp = ramp;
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
        if self.size != (w, h) {
            self.size = (w, h);
            self.kept = false;
        }
        let same = Mat4::IDENTITY;
        if !self.kept {
            // What never moves, four times over for smooth edges, and kept.
            for _ in 0..4 {
                let st = &mut self.stage;
                st.begin(w, h, 0x7AB1E);
                st.backdrop(rgb(16, 12, 26), rgb(8, 6, 14));
                st.light = crate::g3d::math::normalize([-0.3, -0.5, 0.82]);
                st.look_down([0.0, 0.25, 0.0], 3.42, 5.4, 0.5, 0.8, 0.6, 0.985);
                st.put(&self.chrome, &same, &Look::plain(rgb(200, 204, 212)).shiny(0.9));
                st.put(&self.rails, &same, &Look::plain(rgb(206, 210, 218)).shiny(0.9));
                st.put(&self.rubbers, &same, &Look::plain(rgb(240, 238, 232)).shiny(0.2));
                st.put(&self.plastics, &same, &Look::plain(rgb(246, 242, 236)).shiny(0.5));
                st.put(&self.drums, &same, &Look::plain(rgb(244, 240, 232)).shiny(0.5));
                for (k, &(bx, by)) in BUMPERS.iter().enumerate() {
                    let b = at(bx, by);
                    if let Some(cap) = self.caps.get(k) {
                        st.put(&self.cap, &Mat4::translate([b[0], b[1], 0.24]), &Look::with(&cap[0]).shiny(0.3));
                    }
                }
                if let Some(t) = &self.trim {
                    st.put(&self.trims, &same, &Look::with(t));
                }
                st.put(&self.woods, &same, &Look::plain(rgb(40, 30, 44)).shiny(0.25));
                if let Some(f) = &self.field {
                    st.put(&stage::plate(6.2, 10.0), &same, &Look::with(f));
                }
                st.shadow(&self.rails, &same, 0.004, 0.3);
                st.shadow(&self.drums, &same, 0.004, 0.3);
                st.shadow(&self.plastics, &same, 0.004, 0.3);
                st.end();
            }
            self.stage.keep();
            self.kept = true;
        }
        let st = &mut self.stage;
        st.back();
        st.steady();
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
                    st.put(&self.cap, &Mat4::translate([b[0], b[1], 0.245]).mul(&Mat4::scale([1.04, 1.04, 1.0])), &Look::with(&cap[1]).glowing(0.7));
                }
            }
        }
        // The drop targets (down: sunk into the table), the flippers, the spinner and the
        // plunger.
        let mut targets = Batch::default();
        for k in 0..4 {
            let t = at(TARGET_X, TARGET_Y[k]);
            targets.add(&self.target, &Mat4::translate([t[0], t[1], if p.targets_down[k] { -0.262 } else { 0.0 }]));
        }
        st.put(&targets.mesh, &same, &Look::plain(rgb(255, 210, 60)).shiny(0.5));
        let mut flippers = Batch::default();
        for f in &p.flippers {
            let (a0, tip) = (at(f.px, f.py), at(f.px + FLIP_LEN * libm::cosf(f.angle), f.py + FLIP_LEN * libm::sinf(f.angle)));
            flippers.add(&stage::bar(a0, tip, FLIP_R / 100.0 * 1.15, FLIP_R / 100.0 * 0.7, 0.2), &same);
        }
        st.put(&flippers.mesh, &same, &Look::plain(rgb(255, 64, 150)).shiny(0.7));
        st.shadow(&flippers.mesh, &same, 0.005, 0.3);
        let sp = at((SPINNER.0 + SPINNER.1) / 2.0, SPINNER.2);
        let spin = Mat4::translate([sp[0], sp[1], 0.2]).mul(&Mat4::rotate_x(p.spin_angle)).mul(&Mat4::scale([(SPINNER.1 - SPINNER.0) / 100.0, 0.3, 1.0]));
        st.put(&self.plate, &spin, &Look::plain(if p.flash[5] > 0 { rgb(255, 240, 150) } else { rgb(255, 196, 60) }).two_sided());
        let pl = at(REST.0, REST.1 + 34.0 + p.pull * 42.0);
        st.put(&stage::block(0.16, 0.5, 0.16, 0.03), &Mat4::translate([pl[0], pl[1] - 0.25, 0.0]), &Look::plain(rgb(210, 214, 222)).shiny(0.9));
        // The balls on the table, the ramp over them, then the balls on the ramp.
        let r = BALL_R / 100.0;
        let ball_at = |b: &super::Ball| -> Mat4 {
            let c = at(b.x, b.y);
            let z = b.ramp.map_or(0.0, |d| ramp_height(d / p.ramp_len.max(1.0)));
            Mat4::translate([c[0], c[1], z + r]).mul(&Mat4::scale([r, r, r]))
        };
        let metal = Look::plain(rgb(226, 230, 238)).shiny(1.0).chrome(0.8);
        for b in p.balls.iter().filter(|b| b.ramp.is_none()) {
            let m = ball_at(b);
            st.put(&self.ball, &m, &metal);
            st.shadow(&self.ball, &m, 0.006, 0.4);
        }
        st.put(&self.ramp, &same, &Look::plain(rgb(255, 150, 205)).clear(0.42).two_sided().shiny(0.6));
        for b in p.balls.iter().filter(|b| b.ramp.is_some()) {
            st.put(&self.ball, &ball_at(b), &metal);
        }
        st.show(c, x0, y0);
        let took = crate::cpu::now_us() - started;
        self.took_us = if self.took_us == 0 { took } else { (self.took_us * 7 + took) / 8 };
    }
}
