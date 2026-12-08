//! Animals' coats growing by themselves (`math::rd`, Gray and Scott's reaction and
//! diffusion): a leopard's spots, a zebra's stripes, coral, a maze, a giraffe's patches,
//! each from a few drops of the second chemical, coloured as the animal is: grown on a
//! ball, its corners the cells and the spreading the ball's own (`rd::OnSurface`), so the
//! pattern closes round it with no seam and the spots stay round however it curves. The
//! ball turns slowly on a stand; painting on it adds more.
//!
//! Drawn on the 3D stage with a shader of its own: the light worked out at the corners, and
//! at each pixel how much of the second chemical there is, mixed from the corners, decides
//! the colour, so the edges of the spots stay sharp between corners.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::view::{self, stick};
use super::Scene;
use crate::g3d::math::{self, Mat4, V3};
use crate::g3d::mesh::{Mesh, Vertex};
use crate::g3d::stage::{self, Look, Stage};
use crate::g3d::{Pipeline, Shader, Texture, Varyings, V4};
use crate::math::rd::{OnSurface, KINDS};

/// Steps a thirtieth of a second.
const STEPS: usize = 24;
/// How finely the ball is cut (10 · 4⁵ + 2 = 10,242 cells).
const FINE: u32 = 5;
/// The ball's size and where its middle is.
const R: f32 = 1.0;
const MIDDLE: V3 = [0.0, 0.0, 1.55];

pub struct PatternScene {
    pub coat: OnSurface,
    kind: usize,
    seed: u32,
    ball: Mesh,
    points: Vec<[f32; 3]>,
    stage: Stage,
    wood: Texture,
    turn: f32,
    /// Where the pointer last painted, so a drag paints along the way.
    painting: bool,
}

/// Each kind's colours: where there's none of the second chemical, and where there's most.
const COLOURS: [(u32, u32); 5] = [(0xE2B260, 0x3A2616), (0xFAF8F2, 0x18181C), (0x163C6E, 0xFA8278), (0xECF0DC, 0x3C6E46), (0xF4E8C8, 0xB86828)];

impl PatternScene {
    pub fn new(_w: usize, _h: usize, seed: u32) -> PatternScene {
        let ball = Mesh::icosphere(FINE);
        let points: Vec<[f32; 3]> = ball.vertices.iter().map(|v| v.pos).collect();
        let (_, f, k) = KINDS[0];
        let coat = OnSurface::new(&points, &ball.indices, f, k);
        let mut s = PatternScene { coat, kind: 0, seed, ball, points, stage: Stage::new(), wood: view::wood(256, 256, 6, seed), turn: 0.0, painting: false };
        s.again();
        s
    }

    fn again(&mut self) {
        let (_, f, k) = KINDS[self.kind];
        self.coat = OnSurface::new(&self.points, &self.ball.indices, f, k);
        // A few drops to start from, here and there.
        let mut r = crate::math::seq::Pcg(self.seed | 1);
        for _ in 0..30 {
            let z = 2.0 * r.next() - 1.0;
            let a = r.next() * core::f32::consts::TAU;
            let s = libm::sqrtf(1.0 - z * z);
            self.coat.seed(&self.points, [s * libm::cosf(a), s * libm::sinf(a), z], 0.1);
        }
        self.seed = self.seed.wrapping_add(0x9E37_79B9);
    }

    /// How the ball is turned now (it leans a little, and turns about its own axis).
    fn pose(&self) -> Mat4 {
        Mat4::translate(MIDDLE).mul(&Mat4::rotate_x(0.35)).mul(&Mat4::rotate_z(self.turn)).mul(&Mat4::scale([R, R, R]))
    }

    /// Where the pointer's line of sight first meets the ball, in the ball's own frame.
    fn on_ball(&self, x: f32, y: f32) -> Option<V3> {
        let (o, d) = self.stage.ray(x, y);
        let c = math::sub(o, MIDDLE);
        let b = math::dot(c, d);
        let disc = b * b - (math::dot(c, c) - R * R);
        if disc < 0.0 {
            return None;
        }
        let p = math::add(c, math::scale(d, -b - libm::sqrtf(disc)));
        // (Turned back: the pose's turning undone, its transpose.)
        let turned = Mat4::rotate_x(0.35).mul(&Mat4::rotate_z(self.turn));
        let m = turned.0;
        Some([m[0][0] * p[0] + m[0][1] * p[1] + m[0][2] * p[2], m[1][0] * p[0] + m[1][1] * p[1] + m[1][2] * p[2], m[2][0] * p[0] + m[2][1] * p[1] + m[2][2] * p[2]])
    }
}

/// The coat's shader. The vertex's picture coordinates carry the two chemicals.
struct Coat {
    mvp: Mat4,
    model: Mat4,
    light: V3,
    eye: V3,
    none: V3,
    most: V3,
}

fn rgb_v(c: u32) -> V3 {
    [((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0]
}

impl Shader for Coat {
    type Vertex = Vertex;
    const VARYINGS: usize = 1;

    fn vertex(&self, v: &Vertex, out: &mut Varyings) -> V4 {
        let n = math::normalize(self.model.direction(v.normal));
        let diffuse = math::dot(n, self.light).max(0.0);
        let lit = 0.36 + 0.64 * diffuse;
        // A soft sheen, as of short fur.
        let view = math::normalize(math::sub(self.eye, self.model.point(v.pos)));
        let mut s = math::dot(n, math::normalize(math::add(view, self.light))).max(0.0);
        for _ in 0..4 {
            s *= s;
        }
        out[0] = [lit, s * 0.12 * diffuse.min(1.0), v.uv[1], 0.0];
        self.mvp.transform([v.pos[0], v.pos[1], v.pos[2], 1.0])
    }

    fn fragment(&self, var: &Varyings, _front: bool) -> Option<V4> {
        let (lit, shine, v) = (var[0][0], var[0][1], var[0][2]);
        // A soft edge round each spot or stripe.
        let t = ((v - 0.13) * 9.0).clamp(0.0, 1.0);
        let c: [f32; 3] = core::array::from_fn(|k| (self.none[k] + (self.most[k] - self.none[k]) * t) * lit + shine);
        Some([c[0], c[1], c[2], 1.0])
    }
}

impl Scene for PatternScene {
    fn step(&mut self, dt: f32) {
        self.coat.step(STEPS);
        self.turn += dt * 0.12;
    }

    fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32) {
        // The chemicals onto the ball's corners.
        for (vx, (&u, &v)) in self.ball.vertices.iter_mut().zip(self.coat.u.iter().zip(&self.coat.v)) {
            vx.uv = [u, v];
        }
        let pose = self.pose();
        let st = &mut self.stage;
        st.begin(w, h, 0);
        st.restless();
        st.camera([0.0, -4.7, 2.6], [0.0, 0.0, 1.32], [0.0, 0.0, 1.0], 0.72);
        st.backdrop(0xE6E2DA, 0xF6F3EE);
        // A table, and a stand for the ball.
        st.put(&view::floor(9.0, 6.0, 2.0), &Mat4::IDENTITY, &Look::with(&self.wood).tiled().shiny(0.15));
        st.behind();
        let drum = stage::drum(1.0, 1.0, 1.0, 24);
        let mut stand = stage::Batch::default();
        stand.add(&drum, &Mat4::scale([0.55, 0.55, 0.08]));
        stand.add(&drum, &stick([0.0, 0.0, 0.0], [0.0, 0.0, MIDDLE[2] - R * 0.92], 0.07));
        stand.add(&stage::drum(0.25, 0.42, 0.12, 24), &Mat4::translate([0.0, 0.0, MIDDLE[2] - R - 0.02]));
        st.put(&stand.mesh, &Mat4::IDENTITY, &Look::plain(0x6A4A30).shiny(0.35));
        let (none, most) = COLOURS[self.kind];
        let coat = Coat { mvp: st.view_proj().mul(&pose), model: pose, light: st.light, eye: st.eye, none: rgb_v(none), most: rgb_v(most) };
        st.draw(&coat, &Pipeline::SOLID, &self.ball.vertices, Some(&self.ball.indices));
        let mut ball = Mesh::default();
        ball.vertices = self.ball.vertices.iter().map(|v| Vertex { pos: pose.point(v.pos), normal: v.normal, uv: v.uv }).collect();
        ball.indices = self.ball.indices.clone();
        st.shadows(&[&stand.mesh, &ball], 0.0, 0.3);
        view::finish(st, out, w, h, mark);
    }

    fn press(&mut self, x: f32, y: f32) {
        self.painting = true;
        if let Some(p) = self.on_ball(x, y) {
            self.coat.seed(&self.points, p, 0.05);
        }
    }

    fn drag(&mut self, _a: (f32, f32), b: (f32, f32), _dt: f32) {
        if self.painting {
            if let Some(p) = self.on_ball(b.0, b.1) {
                self.coat.seed(&self.points, p, 0.04);
            }
        }
    }

    fn release(&mut self) {
        self.painting = false;
    }

    fn buttons(&self) -> Vec<(&'static str, bool)> {
        let mut v: Vec<(&'static str, bool)> = KINDS.iter().enumerate().map(|(i, k)| (k.0, i == self.kind)).collect();
        v.push(("Again", false));
        v
    }

    fn button(&mut self, i: usize) {
        if i < KINDS.len() {
            self.kind = i;
        }
        self.again();
    }

    fn hint(&self) -> &'static str {
        "Paint on the ball to start more"
    }

    fn figures(&self) -> String {
        format!("{} cells on a ball, {} steps a picture", self.coat.u.len(), STEPS)
    }
}
