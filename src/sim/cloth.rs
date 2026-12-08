//! Cloth, rope and jelly, all particles and links (`math::pbd`), in three dimensions:
//!
//! - Cloth: a flag on a pole in a garden, flapping in the wind (each triangle pushed by
//!   the wind as much as it faces it), which you can grab and pull, and tear.
//! - Rope: ropes hanging from a beam with weights on their ends, started off to different
//!   sides so they swing every way.
//! - Jelly: blocks of jelly dropped on a table and a slope, each a lattice of particles
//!   whose little tetrahedra keep their volume (so it bulges as it squashes), gripping
//!   what it lands on; to throw about.
//!
//! Drawn on the 3D stage: the flag's both sides lit as they face the sun, the jellies
//! see-through and shiny, everything's shadow on the ground.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::view::{self, nearest_on_screen, stick};
use super::Scene;
use crate::g3d::math::{self, Mat4, V3};
use crate::g3d::mesh::{Mesh, Vertex};
use crate::g3d::stage::{self, Batch, Look, Stage};
use crate::g3d::Texture;
use crate::math::pbd::{cloth, jelly, Body};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Cloth,
    Rope,
    Jelly,
}

/// The flag's size, in particles, and how far apart they are (metres).
const FX: usize = 30;
const FY: usize = 20;
const GAP: f32 = 0.1;
/// The top of the pole.
const TOP: f32 = 4.6;
/// Each jelly's particles each way.
const JN: usize = 5;

pub struct ClothScene {
    kind: Kind,
    body: Body,
    stage: Stage,
    wind: bool,
    tear: bool,
    /// The particle held, and where the pointer wants it.
    held: Option<usize>,
    hand: V3,
    /// Each jelly's first particle, colour, and the triangles of its outside.
    jellies: Vec<(u32, u32, Vec<u32>)>,
    ropes: Vec<(u32, usize)>,
    time: f32,
    flag: Texture,
    ground: Texture,
    wood: Texture,
    drum: Mesh,
    /// A thin six-sided drum for the ropes (a hundred of them a picture).
    strand: Mesh,
    ball: Mesh,
    ramp: Mesh,
    frame: u64,
}

/// Where the slope is: from the back wall down to here, rising this much a metre.
const RAMP_END: f32 = -0.8;
const RAMP_RISE: f32 = 0.55;
const ROOM: [f32; 2] = [4.6, 2.6];

impl ClothScene {
    pub fn new(_w: usize, _h: usize, seed: u32) -> ClothScene {
        let mut s = ClothScene {
            kind: Kind::Cloth,
            body: Body::new([0.0; 3]),
            stage: Stage::new(),
            wind: true,
            tear: false,
            held: None,
            hand: [0.0; 3],
            jellies: Vec::new(),
            ropes: Vec::new(),
            time: 0.0,
            flag: flag_picture(),
            ground: view::grass(512, 512, seed),
            wood: view::wood(512, 512, 10, seed),
            drum: stage::drum(1.0, 1.0, 1.0, 10),
            strand: stage::drum(1.0, 1.0, 1.0, 6),
            ball: Mesh::sphere(10, 18),
            ramp: ramp(),
            frame: 0,
        };
        s.make();
        s
    }

    fn make(&mut self) {
        self.held = None;
        self.jellies.clear();
        self.ropes.clear();
        self.time = 0.0;
        match self.kind {
            Kind::Cloth => {
                // A flag 2.9 by 1.9 metres, hung on a pole along its left side.
                let mut b = Body::new([0.0, 0.0, -9.8]);
                b.keep = 0.97;
                let first = cloth(&mut b, [0.06, 0.0, TOP - 0.05], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0], FX, FY, GAP, 2e-7, if self.tear { 2.2 } else { 0.0 });
                for j in 0..FY {
                    b.w[first as usize + j * FX] = 0.0;
                }
                self.body = b;
            }
            Kind::Rope => {
                // Five ropes from a beam, each with a weight on its end, each started off
                // to a different side.
                let mut b = Body::new([0.0, 0.0, -9.8]);
                b.keep = 0.75;
                for k in 0..5 {
                    let x = (k as f32 - 2.0) * 1.0;
                    let links = 16 + 3 * k;
                    let length = 1.9 + 0.3 * k as f32;
                    let gap = length / links as f32;
                    let a = k as f32 * 1.3;
                    let lean = [libm::cosf(a) * 0.64, libm::sinf(a) * 0.64, -0.77];
                    let first = b.add([x, 0.0, 4.2], 0.0);
                    let mut last = first;
                    for i in 1..=links {
                        let d = i as f32 * gap;
                        let q = b.add([x + lean[0] * d, lean[1] * d, 4.2 + lean[2] * d], if i == links { 0.05 } else { 1.0 });
                        b.link(last, q, 0.0, 0.0);
                        last = q;
                    }
                    self.ropes.push((first, links + 1));
                }
                self.body = b;
            }
            Kind::Jelly => {
                let mut b = Body::new([0.0, 0.0, -9.8]);
                b.keep = 0.8;
                b.friction = 0.6;
                let colours = [0xEC4060, 0x46BE6E, 0xFAB428, 0x508CF0];
                let gap = 0.15;
                for k in 0..4 {
                    let x0 = -3.6 + 1.6 * k as f32;
                    let origin = [x0, -0.3 + 0.3 * (k % 2) as f32, 2.6 + 0.7 * (k % 2) as f32];
                    let first = jelly(&mut b, origin, [JN; 3], gap, 4e-5, 0.0);
                    self.jellies.push((first, colours[k], outside(&b, first)));
                }
                self.body = b;
            }
        }
    }

    /// The ground (and the slope, the walls, for jelly).
    fn bounds(&self) -> impl Fn(&mut V3) {
        let jelly = self.kind == Kind::Jelly;
        move |p: &mut V3| {
            let floor = if jelly && p[0] < RAMP_END { (RAMP_END - p[0]) * RAMP_RISE } else { 0.0 };
            if p[2] < floor {
                if jelly && p[0] < RAMP_END {
                    // Out of the slope the shortest way: along its normal.
                    let n = [-RAMP_RISE, 0.0, 1.0];
                    let k = 1.0 / libm::sqrtf(1.0 + RAMP_RISE * RAMP_RISE);
                    let depth = (floor - p[2]) * k;
                    p[0] += n[0] * k * depth;
                    p[2] += n[2] * k * depth;
                } else {
                    p[2] = floor;
                }
            }
            if jelly {
                p[0] = p[0].clamp(-ROOM[0], ROOM[0]);
                p[1] = p[1].clamp(-ROOM[1], ROOM[1]);
            }
        }
    }

    /// The flag's wind, as the air pushes on a sail: each triangle pressed by the wind as
    /// much as it faces it (half the air's density, times the triangle's area, times the
    /// square of the wind's speed across it), and dragged a little along it; the wind
    /// gusting. The cloth is light (a quarter of a kilogram a square metre), so the wind
    /// moves it more than its weight does.
    fn blow(&mut self, dt: f32) {
        const AIR: f32 = 1.2;
        const ACROSS: f32 = 1.2;
        const ALONG: f32 = 0.06;
        let mass = 0.25 * GAP * GAP;
        let t = self.time;
        let gust = 6.0 + 3.0 * libm::sinf(t * 0.7) + 1.5 * libm::sinf(t * 2.3);
        let wind = [gust, 0.8 * libm::sinf(t * 1.1), 0.0];
        let b = &mut self.body;
        for j in 0..FY - 1 {
            for i in 0..FX - 1 {
                let k = j * FX + i;
                for tri in [[k, k + 1, k + FX], [k + 1, k + FX + 1, k + FX]] {
                    let (a, bb, c) = (b.p[tri[0]], b.p[tri[1]], b.p[tri[2]]);
                    let n = math::cross(math::sub(bb, a), math::sub(c, a));
                    let twice = math::length(n);
                    if twice < 1e-9 {
                        continue;
                    }
                    let (area, n) = (twice * 0.5, math::scale(n, 1.0 / twice));
                    let v = math::scale(math::add(math::add(b.v[tri[0]], b.v[tri[1]]), b.v[tri[2]]), 1.0 / 3.0);
                    let rel = math::sub(wind, v);
                    let face = math::dot(rel, n);
                    let slide = math::sub(rel, math::scale(n, face));
                    let force = math::add(math::scale(n, 0.5 * AIR * ACROSS * area * face * face.abs()), math::scale(slide, 0.5 * AIR * ALONG * area * math::length(slide)));
                    // (Shared by its three corners.)
                    let kick = math::scale(force, dt / (3.0 * mass));
                    for &q in &tri {
                        if b.w[q] > 0.0 {
                            b.v[q] = math::add(b.v[q], kick);
                        }
                    }
                }
            }
        }
    }

    /// The flag as a mesh: its particles with the normals of the triangles round each, and
    /// only the triangles whose links still hold.
    fn flag_mesh(&self) -> Mesh {
        let b = &self.body;
        let mut m = Mesh::default();
        // Which links of the grid have broken: across, down, and the diagonal from the
        // corner up and to the right.
        let (mut across, mut down, mut slant) = (vec![false; FX * FY], vec![false; FX * FY], vec![false; FX * FY]);
        for l in b.links.iter().filter(|l| l.broken) {
            let (a, c) = (l.a.min(l.b) as usize, l.a.max(l.b) as usize);
            match c - a {
                1 => across[a] = true,
                d if d == FX => down[a] = true,
                d if d == FX - 1 => slant[a] = true,
                _ => {}
            }
        }
        for j in 0..FY {
            for i in 0..FX {
                m.vertices.push(Vertex { pos: b.p[j * FX + i], normal: [0.0; 3], uv: [i as f32 / (FX - 1) as f32, j as f32 / (FY - 1) as f32] });
            }
        }
        for j in 0..FY - 1 {
            for i in 0..FX - 1 {
                let k = j * FX + i;
                if !(across[k] || slant[k + 1] || down[k]) {
                    m.indices.extend_from_slice(&[k as u32, (k + FX) as u32, (k + 1) as u32]);
                }
                if !(down[k + 1] || across[k + FX] || slant[k + 1]) {
                    m.indices.extend_from_slice(&[(k + 1) as u32, (k + FX) as u32, (k + FX + 1) as u32]);
                }
            }
        }
        smooth_normals(&mut m);
        m
    }
}

/// Each vertex's normal: the triangles' round it added (each as much as it's big).
fn smooth_normals(m: &mut Mesh) {
    for v in m.vertices.iter_mut() {
        v.normal = [0.0; 3];
    }
    for t in m.indices.chunks_exact(3) {
        let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
        let n = math::cross(math::sub(m.vertices[b].pos, m.vertices[a].pos), math::sub(m.vertices[c].pos, m.vertices[a].pos));
        for &i in &[a, b, c] {
            m.vertices[i].normal = math::add(m.vertices[i].normal, n);
        }
    }
    for v in m.vertices.iter_mut() {
        let l = math::length(v.normal);
        v.normal = if l > 1e-12 { math::scale(v.normal, 1.0 / l) } else { [0.0, 0.0, 1.0] };
    }
}

/// A jelly's outside: the triangles of its six faces (numbered among its particles),
/// anticlockwise seen from outside.
fn outside(b: &Body, first: u32) -> Vec<u32> {
    let n = JN;
    let at = |i: usize, j: usize, k: usize| ((k * n + j) * n + i) as u32;
    let mut tris = Vec::new();
    let mid = {
        let c = b.p[(first + at(n / 2, n / 2, n / 2)) as usize];
        c
    };
    // Each face: which axis it's across and at which end; the other two axes run over it.
    for axis in 0..3 {
        for end in [0, n - 1] {
            for u in 0..n - 1 {
                for v in 0..n - 1 {
                    let corner = |du: usize, dv: usize| {
                        let mut ijk = [0usize; 3];
                        ijk[axis] = end;
                        ijk[(axis + 1) % 3] = u + du;
                        ijk[(axis + 2) % 3] = v + dv;
                        at(ijk[0], ijk[1], ijk[2])
                    };
                    let q = [corner(0, 0), corner(1, 0), corner(1, 1), corner(0, 1)];
                    // (Turned round if it faces in.)
                    let p = |i: u32| b.p[(first + i) as usize];
                    let n = math::cross(math::sub(p(q[1]), p(q[0])), math::sub(p(q[2]), p(q[0])));
                    let out = math::sub(p(q[0]), mid);
                    if math::dot(n, out) >= 0.0 {
                        tris.extend_from_slice(&[q[0], q[1], q[2], q[0], q[2], q[3]]);
                    } else {
                        tris.extend_from_slice(&[q[0], q[2], q[1], q[0], q[3], q[2]]);
                    }
                }
            }
        }
    }
    tris
}

/// The flag's picture: three bands, teal, cream and coral, with a golden sun by the pole.
fn flag_picture() -> Texture {
    let (w, h) = (300usize, 200usize);
    view::picture(w, h, &|x, y| {
        let band = y * 3 / h;
        let mut c = [0x1F8A8Au32, 0xF4EBD6, 0xE86A4E][band.min(2)];
        let (dx, dy) = (x as f32 - 62.0, y as f32 - 100.0);
        let r = libm::sqrtf(dx * dx + dy * dy);
        let rays = libm::cosf(libm::atan2f(dy, dx) * 12.0);
        if r < 26.0 || (r < 40.0 && rays > 0.55 && r > 30.0) {
            c = 0xF2B632;
        }
        c
    })
}

/// The slope, a wooden wedge from the back wall down to `RAMP_END`.
fn ramp() -> Mesh {
    let (x0, x1, y) = (-ROOM[0] - 0.1, RAMP_END, ROOM[1] + 0.1);
    let hgt = (x1 - x0) * RAMP_RISE;
    let mut m = Mesh::default();
    let mut quad = |p: [V3; 4], uv: [[f32; 2]; 4]| {
        let n = math::normalize(math::cross(math::sub(p[1], p[0]), math::sub(p[2], p[0])));
        let base = m.vertices.len() as u32;
        for k in 0..4 {
            m.vertices.push(Vertex { pos: p[k], normal: n, uv: uv[k] });
        }
        m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    };
    let uv = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
    // The slope, the back, and the two sides (each a triangle: two corners the same).
    quad([[x1, -y, 0.0], [x1, y, 0.0], [x0, y, hgt], [x0, -y, hgt]], uv);
    quad([[x0, -y, hgt], [x0, y, hgt], [x0, y, 0.0], [x0, -y, 0.0]], uv);
    quad([[x0, -y, 0.0], [x1, -y, 0.0], [x0, -y, hgt], [x0, -y, hgt]], [[0.0, 0.0]; 4]);
    quad([[x1, y, 0.0], [x0, y, 0.0], [x0, y, hgt], [x0, y, hgt]], [[0.0, 0.0]; 4]);
    m
}

impl Scene for ClothScene {
    fn step(&mut self, dt: f32) {
        self.time += dt;
        if self.kind == Kind::Cloth && self.wind {
            self.blow(dt);
        }
        if let Some(i) = self.held {
            self.body.p[i] = self.hand;
            self.body.v[i] = [0.0; 3];
        }
        let bounds = self.bounds();
        let steps = match self.kind {
            Kind::Cloth => 15,
            Kind::Rope => 20,
            Kind::Jelly => 12,
        };
        self.body.step(dt, steps, &bounds);
        if let Some(i) = self.held {
            self.body.p[i] = self.hand;
        }
    }

    fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32) {
        self.frame += 1;
        let flag = (self.kind == Kind::Cloth).then(|| self.flag_mesh());
        let st = &mut self.stage;
        st.begin(w, h, self.frame);
        let b = &self.body;
        let mut shade: Vec<Mesh> = Vec::new();
        match self.kind {
            Kind::Cloth | Kind::Rope => {
                if self.kind == Kind::Cloth {
                    st.camera([0.9, -6.4, 3.3], [1.5, 0.0, 3.2], [0.0, 0.0, 1.0], 0.75);
                } else {
                    st.camera([2.2, -8.6, 4.0], [0.0, 0.0, 2.2], [0.0, 0.0, 1.0], 0.75);
                }
                st.backdrop(0x8EBFE8, 0xDCEBF6);
                view::ground(st, &self.ground, 40.0);
            }
            Kind::Jelly => {
                st.camera([1.2, -8.8, 4.6], [-0.4, 0.0, 0.7], [0.0, 0.0, 1.0], 0.75);
                st.backdrop(0xE4E8EE, 0xF4F2EE);
                st.put(&stage::plate(2.0 * ROOM[0] + 0.6, 2.0 * ROOM[1] + 0.6), &Mat4::IDENTITY, &Look::with(&self.wood).shiny(0.15));
                st.behind();
                st.put(&self.ramp, &Mat4::IDENTITY, &Look::with(&self.wood).shiny(0.1));
            }
        }
        match self.kind {
            Kind::Cloth => {
                // The pole, with a golden knob.
                let mut pole = Batch::default();
                pole.add(&self.drum, &stick([0.0, 0.0, 0.0], [0.0, 0.0, TOP + 0.15], 0.045));
                st.put(&pole.mesh, &Mat4::IDENTITY, &Look::plain(0xEDEAE4).shiny(0.4));
                let knob = Mat4::translate([0.0, 0.0, TOP + 0.22]).mul(&Mat4::scale([0.09, 0.09, 0.09]));
                st.put(&self.ball, &knob, &Look::plain(0xE0B040).chrome(0.6).shiny(0.8));
                let flag = flag.unwrap_or_default();
                st.put(&flag, &Mat4::IDENTITY, &Look::with(&self.flag).two_sided().shiny(0.1));
                shade.push(pole.mesh);
                shade.push(flag);
            }
            Kind::Rope => {
                let mut ropes = Batch::default();
                let mut weights = Batch::default();
                let beam = stage::block(5.6, 0.3, 0.3, 0.03);
                let mut frame = Batch::default();
                frame.add(&beam, &Mat4::translate([0.0, 0.0, 4.2]));
                for x in [-2.8f32, 2.8] {
                    frame.add(&self.drum, &stick([x, 0.0, 0.0], [x, 0.0, 4.2], 0.12));
                }
                for &(first, n) in &self.ropes {
                    for i in first as usize..first as usize + n - 1 {
                        ropes.add(&self.strand, &stick(b.p[i], b.p[i + 1], 0.022));
                    }
                    let end = b.p[first as usize + n - 1];
                    weights.add(&self.ball, &Mat4::translate([end[0], end[1], end[2] - 0.12]).mul(&Mat4::scale([0.16, 0.16, 0.16])));
                }
                st.put(&frame.mesh, &Mat4::IDENTITY, &Look::plain(0x8C6A48).shiny(0.1));
                st.put(&ropes.mesh, &Mat4::IDENTITY, &Look::plain(0xC8A46A).shiny(0.05));
                st.put(&weights.mesh, &Mat4::IDENTITY, &Look::plain(0x50555E).chrome(0.5).shiny(0.7));
                shade.push(frame.mesh);
                shade.push(ropes.mesh);
                shade.push(weights.mesh);
            }
            Kind::Jelly => {
                // The jellies, see-through, the furthest first.
                let eye = st.eye;
                let mut order: Vec<(f32, usize)> = self.jellies.iter().enumerate().map(|(k, j)| {
                    let c = b.p[j.0 as usize + JN * JN * JN / 2];
                    (math::length(math::sub(c, eye)), k)
                }).collect();
                order.sort_by(|a, c| c.0.partial_cmp(&a.0).unwrap_or(core::cmp::Ordering::Equal));
                let mut meshes = Vec::new();
                for &(_, k) in &order {
                    let (first, colour, tris) = &self.jellies[k];
                    let first = *first as usize;
                    let mut m = Mesh::default();
                    m.vertices = b.p[first..first + JN * JN * JN].iter().map(|&p| Vertex { pos: p, normal: [0.0; 3], uv: [0.0; 2] }).collect();
                    m.indices = tris.clone();
                    smooth_normals(&mut m);
                    st.put(&m, &Mat4::IDENTITY, &Look::plain(*colour).clear(0.8).shiny(0.7));
                    meshes.push(m);
                }
                shade.extend(meshes);
            }
        }
        // Where the pointer holds it.
        if self.held.is_some() {
            let p = self.hand;
            st.put(&self.ball, &Mat4::translate(p).mul(&Mat4::scale([0.05, 0.05, 0.05])), &Look::plain(0x2A2E36));
        }
        let all: Vec<&Mesh> = shade.iter().collect();
        st.shadows(&all, 0.0, 0.3);
        view::finish(st, out, w, h, mark);
    }

    fn press(&mut self, x: f32, y: f32) {
        // The nearest particle on the screen is held.
        let b = &self.body;
        let free = (0..b.p.len()).filter(|&i| b.w[i] > 0.0);
        let points: Vec<usize> = free.collect();
        if let Some(k) = nearest_on_screen(&self.stage, points.iter().map(|&i| b.p[i]), x, y, 60.0) {
            let i = points[k];
            self.held = Some(i);
            self.hand = b.p[i];
        }
    }

    fn drag(&mut self, _a: (f32, f32), to: (f32, f32), _dt: f32) {
        if self.held.is_some() {
            // Moved across the view at the depth it was grabbed at (never into the ground).
            let mut p = self.stage.facing_point(to.0, to.1, self.hand);
            p[2] = p[2].max(0.05);
            self.hand = p;
        }
    }

    fn release(&mut self) {
        self.held = None;
    }

    fn buttons(&self) -> Vec<(&'static str, bool)> {
        let mut v = vec![("Cloth", self.kind == Kind::Cloth), ("Rope", self.kind == Kind::Rope), ("Jelly", self.kind == Kind::Jelly), ("Again", false)];
        if self.kind == Kind::Cloth {
            v.push(("Wind", self.wind));
            v.push(("Tears", self.tear));
        }
        v
    }

    fn button(&mut self, i: usize) {
        match i {
            0 => self.kind = Kind::Cloth,
            1 => self.kind = Kind::Rope,
            2 => self.kind = Kind::Jelly,
            3 => {}
            4 => {
                self.wind = !self.wind;
                return;
            }
            _ => self.tear = !self.tear,
        }
        self.make();
    }

    fn hint(&self) -> &'static str {
        match self.kind {
            Kind::Cloth if self.tear => "Grab the flag and pull hard to tear it",
            Kind::Cloth => "Grab the flag and pull it about",
            Kind::Rope => "Grab a rope and swing it",
            Kind::Jelly => "Grab a jelly and throw it",
        }
    }

    fn figures(&self) -> String {
        let links = self.body.links.iter().filter(|l| !l.broken).count();
        let extra = if self.body.volumes.is_empty() { String::new() } else { format!(", volume {:.1}%", self.body.volume_kept() * 100.0) };
        format!("{} particles, {} links{}", self.body.p.len(), links, extra)
    }
}
