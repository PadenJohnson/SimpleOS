//! g3dtest: Solon's 3D graphics core (src/g3d) checked against the rules Vulkan sets for
//! which pixels a triangle covers and what they get: the top-left rule, facing and culling,
//! depth, clipping, perspective-correct interpolation, blending, the same picture however
//! many cores draw it; and the model readers (STL, OBJ).
//!
//! Usage: cargo run --release --target <this computer> [-- picture.ppm]
//! (with a file name it also draws a scene of the built-in solids there, and says how long
//! a picture takes on one core and on all of them).

extern crate alloc;

#[path = "../../../src/g3d/mod.rs"]
#[allow(dead_code)]
mod g3d;
#[path = "../../../src/math/mod.rs"]
mod math;

use std::sync::Arc;

use g3d::math::Mat4;
use g3d::mesh::Mesh;
use g3d::path::{Camera, Film, Lamps, Scene, Thing};
use g3d::pbr::{self, Material, Rng, Sky};
use g3d::post;
use g3d::rt::{self, Blas, Instance, Tlas};
use g3d::{Blend, Compare, Cull, Lit, Pipeline, Shader, Target, Topology, Varyings, Viewport, V4};

static mut BAD: u32 = 0;
static mut CHECKS: u32 = 0;

fn check(name: &str, ok: bool, detail: impl std::fmt::Debug) {
    unsafe { CHECKS += 1 };
    if ok {
        println!("ok    {}", name);
    } else {
        unsafe { BAD += 1 };
        println!("FAIL  {}: {:?}", name, detail);
    }
}

/// Vertices already in clip space, with a colour that's passed straight through.
struct Plain;
#[derive(Clone, Copy)]
struct PV {
    pos: V4,
    col: V4,
}
impl Shader for Plain {
    type Vertex = PV;
    const VARYINGS: usize = 1;
    fn vertex(&self, v: &PV, out: &mut Varyings) -> V4 {
        out[0] = v.col;
        v.pos
    }
    fn fragment(&self, var: &Varyings, _front: bool) -> Option<V4> {
        Some(var[0])
    }
}

struct Frame {
    w: usize,
    h: usize,
    color: Vec<u32>,
    depth: Vec<f32>,
}
impl Frame {
    fn new(w: usize, h: usize) -> Frame {
        Frame { w, h, color: vec![0xFF00_0000; w * h], depth: vec![1.0; w * h] }
    }
    fn target(&mut self) -> Target<'_> {
        Target::new(self.w, self.h, &mut self.color, Some(&mut self.depth))
    }
    fn draw<S: Shader>(&mut self, pipe: &Pipeline, s: &S, v: &[S::Vertex], i: Option<&[u32]>) -> g3d::Stats {
        let mut t = self.target();
        let vp = Viewport::whole(&t);
        g3d::draw(&mut t, &vp, pipe, s, v, i)
    }
    fn lit(&self) -> usize {
        self.color.iter().filter(|&&c| c & 0xFF_FFFF != 0).count()
    }
    fn at(&self, x: usize, y: usize) -> u32 {
        self.color[y * self.w + x] & 0xFF_FFFF
    }
}

const FLAT: Pipeline = Pipeline { topology: Topology::TriangleList, cull: Cull::None, front_ccw: true, depth_test: false, depth_write: false, depth_compare: Compare::Less, blend: Blend::Opaque, depth_bias: 0.0, line_width: 1.0, point_size: 1.0 };

fn v(x: f32, y: f32, z: f32, col: V4) -> PV {
    PV { pos: [x, y, z, 1.0], col }
}

/// Many threads standing in for the kernel's cores.
fn threads(n: usize, f: &(dyn Fn(usize) + Sync)) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if i >= n {
                    break;
                }
                f(i);
            });
        }
    });
}

fn rules() {
    const W: V4 = [1.0, 1.0, 1.0, 1.0];
    // The whole clip square as two triangles covers every pixel, each once.
    let quad = [v(-1.0, -1.0, 0.5, W), v(1.0, -1.0, 0.5, W), v(1.0, 1.0, 0.5, W), v(-1.0, 1.0, 0.5, W)];
    let mut f = Frame::new(64, 48);
    f.draw(&FLAT, &Plain, &quad, Some(&[0, 1, 2, 0, 2, 3]));
    check("two triangles over the whole view cover every pixel", f.lit() == 64 * 48, f.lit());
    let grey = [0.25, 0.25, 0.25, 1.0];
    let add = Pipeline { blend: Blend::Add, ..FLAT };
    for (name, idx) in [("the diagonal", [0u32, 1, 2, 0, 2, 3]), ("the other diagonal", [0, 1, 3, 1, 2, 3])] {
        let q: Vec<PV> = quad.iter().map(|p| PV { col: grey, ..*p }).collect();
        let mut f = Frame::new(64, 48);
        f.draw(&add, &Plain, &q, Some(&idx));
        let once = f.color.iter().filter(|&&c| c & 0xFF == 64).count();
        check(&format!("pixels on a shared edge are drawn once ({})", name), once == 64 * 48, (once, f.color.iter().filter(|&&c| c & 0xFF == 128).count()));
    }
    // A fan of thin triangles round a point that isn't on a pixel centre: every pixel once.
    let mut fan = vec![v(0.013, -0.021, 0.5, grey)];
    let n = 37;
    for k in 0..=n {
        let a = k as f32 / n as f32 * std::f32::consts::TAU;
        fan.push(v(3.0 * a.cos(), 3.0 * a.sin(), 0.5, grey));
    }
    let idx: Vec<u32> = (0..n).flat_map(|k| [0, k + 1, k + 2]).collect();
    let mut f = Frame::new(97, 61);
    // (Its corners are outside the view: they're clipped, which must not open gaps.)
    f.draw(&add, &Plain, &fan, Some(&idx));
    let once = f.color.iter().filter(|&&c| c & 0xFF == 64).count();
    check("a fan of clipped slivers covers every pixel once", once == 97 * 61, (once, f.lit()));
    // The top-left rule on exact pixel edges: a square from pixel 8 to 16 lights 8 x 8.
    let px = |p: f32, size: f32| p / size * 2.0 - 1.0;
    let sq = [v(px(8.0, 32.0), px(8.0, 32.0), 0.5, W), v(px(16.0, 32.0), px(8.0, 32.0), 0.5, W), v(px(16.0, 32.0), px(16.0, 32.0), 0.5, W), v(px(8.0, 32.0), px(16.0, 32.0), 0.5, W)];
    let mut f = Frame::new(32, 32);
    f.draw(&FLAT, &Plain, &sq, Some(&[0, 1, 2, 0, 2, 3]));
    check("a square on pixel edges lights exactly its pixels", f.lit() == 64 && f.at(8, 8) != 0 && f.at(15, 15) != 0 && f.at(16, 8) == 0 && f.at(8, 16) == 0 && f.at(7, 8) == 0, f.lit());
    // A triangle whose corners sit on pixel centres: the top and left edges' pixels are in,
    // the others' out.
    let c = |p: f32| (p + 0.5) / 32.0 * 2.0 - 1.0;
    let tri = [v(c(4.0), c(4.0), 0.5, W), v(c(12.0), c(4.0), 0.5, W), v(c(4.0), c(12.0), 0.5, W)];
    let mut f = Frame::new(32, 32);
    f.draw(&FLAT, &Plain, &tri, None);
    check("corners on pixel centres: top and left edges in, the slanted one out", f.at(4, 4) != 0 && f.at(11, 4) != 0 && f.at(12, 4) == 0 && f.at(4, 11) != 0 && f.at(4, 12) == 0 && f.at(8, 8) == 0 && f.at(7, 8) != 0, f.lit());

    // Facing: the Vulkan tutorial's triangle is clockwise.
    let tut = [v(0.0, -0.5, 0.5, W), v(0.5, 0.5, 0.5, W), v(-0.5, 0.5, 0.5, W)];
    for (ccw, cull, want, name) in [(false, Cull::Back, true, "clockwise front, back culled: drawn"), (true, Cull::Back, false, "counter-clockwise front, back culled: not drawn"), (true, Cull::Front, true, "counter-clockwise front, front culled: drawn"), (false, Cull::Front, false, "clockwise front, front culled: not drawn")] {
        let mut f = Frame::new(32, 32);
        f.draw(&Pipeline { cull, front_ccw: ccw, ..FLAT }, &Plain, &tut, None);
        check(&format!("facing ({})", name), (f.lit() > 0) == want, f.lit());
    }
    // y points down: the tutorial triangle's single corner is at the top.
    let mut f = Frame::new(32, 32);
    f.draw(&FLAT, &Plain, &tut, None);
    check("clip space y points down", f.at(16, 10) != 0 && f.at(8, 10) == 0 && f.at(10, 22) != 0, ());

    // Depth: the nearer triangle wins, whichever is drawn first; depth 0 is near.
    let red = [1.0, 0.0, 0.0, 1.0];
    let blue = [0.0, 0.0, 1.0, 1.0];
    let near: Vec<PV> = quad.iter().map(|p| PV { pos: [p.pos[0], p.pos[1], 0.2, 1.0], col: red }).collect();
    let far: Vec<PV> = quad.iter().map(|p| PV { pos: [p.pos[0], p.pos[1], 0.7, 1.0], col: blue }).collect();
    let depth = Pipeline { depth_test: true, depth_write: true, ..FLAT };
    for (name, first, second) in [("near first", &near, &far), ("far first", &far, &near)] {
        let mut f = Frame::new(16, 16);
        f.draw(&depth, &Plain, first, Some(&[0, 1, 2, 0, 2, 3]));
        f.draw(&depth, &Plain, second, Some(&[0, 1, 2, 0, 2, 3]));
        check(&format!("the nearer triangle shows ({})", name), f.at(8, 8) == 0xFF0000 && (f.depth[8 * 16 + 8] - 0.2).abs() < 1e-6, (f.at(8, 8), f.depth[8 * 16 + 8]));
    }
    // Two triangles crossing: each wins where it's nearer.
    let a = [v(-1.0, -1.0, 0.1, red), v(1.0, -1.0, 0.9, red), v(1.0, 1.0, 0.9, red), v(-1.0, 1.0, 0.1, red)];
    let b = [v(-1.0, -1.0, 0.9, blue), v(1.0, -1.0, 0.1, blue), v(1.0, 1.0, 0.1, blue), v(-1.0, 1.0, 0.9, blue)];
    let mut f = Frame::new(16, 16);
    f.draw(&depth, &Plain, &a, Some(&[0, 1, 2, 0, 2, 3]));
    f.draw(&depth, &Plain, &b, Some(&[0, 1, 2, 0, 2, 3]));
    check("crossing triangles each show where they're nearer", f.at(2, 8) == 0xFF0000 && f.at(13, 8) == 0x0000FF, (f.at(2, 8), f.at(13, 8)));

    // Clipping: beyond the near plane (z < 0), behind the eye (w < 0), beyond the far plane.
    let mut f = Frame::new(32, 32);
    let cross = [PV { pos: [-1.0, -1.0, -0.5, 1.0], col: W }, PV { pos: [1.0, -1.0, -0.5, 1.0], col: W }, PV { pos: [0.0, 1.0, 0.5, 1.0], col: W }];
    let st = f.draw(&depth, &Plain, &cross, None);
    // z = 0 where y = 0: only the lower half (y > 0) is left.
    check("a triangle through the near plane is cut there", f.at(16, 20) != 0 && f.at(16, 12) == 0 && st.drawn == 1, (f.lit(), st));
    let mut f = Frame::new(32, 32);
    let behind = [PV { pos: [-0.5, 0.0, 0.5, 1.0], col: W }, PV { pos: [0.5, 0.0, 0.5, 1.0], col: W }, PV { pos: [0.0, 5.0, -4.0, -4.0], col: W }];
    f.draw(&FLAT, &Plain, &behind, None);
    check("a corner behind the eye doesn't wrap round", f.lit() > 0 && f.at(16, 2) == 0 && f.color.len() == 1024, f.lit());
    let mut f = Frame::new(32, 32);
    let beyond: Vec<PV> = quad.iter().map(|p| PV { pos: [p.pos[0], p.pos[1], 1.5, 1.0], col: W }).collect();
    let st = f.draw(&FLAT, &Plain, &beyond, Some(&[0, 1, 2, 0, 2, 3]));
    check("beyond the far plane: nothing", f.lit() == 0 && st.drawn == 0, st);

    // Perspective: a strip receding in depth. Its colour runs 0 to 1 along it; halfway
    // across the screen is not halfway along it.
    let (w0, w1) = (1.0f32, 4.0f32);
    let strip = [PV { pos: [-w0, -w0, 0.5 * w0, w0], col: [0.0; 4] }, PV { pos: [w1, -w1, 0.5 * w1, w1], col: [1.0; 4] }, PV { pos: [w1, w1, 0.5 * w1, w1], col: [1.0; 4] }, PV { pos: [-w0, w0, 0.5 * w0, w0], col: [0.0; 4] }];
    let mut f = Frame::new(101, 9);
    f.draw(&FLAT, &Plain, &strip, Some(&[0, 1, 2, 0, 2, 3]));
    // At screen fraction s the value is (s / w1) / ((1 - s) / w0 + s / w1).
    let want = |s: f32| (s / w1) / ((1.0 - s) / w0 + s / w1);
    let got = (f.at(50, 4) & 0xFF) as f32 / 255.0;
    check("varyings are perspective-correct", (got - want(50.5 / 101.0)).abs() < 0.01 && (got - 0.5).abs() > 0.2, (got, want(50.5 / 101.0)));

    // Blending.
    let mut f = Frame::new(4, 4);
    f.color.fill(0xFF00_0080);
    let half: Vec<PV> = quad.iter().map(|p| PV { col: [1.0, 0.0, 0.0, 0.5], ..*p }).collect();
    f.draw(&Pipeline { blend: Blend::Alpha, ..FLAT }, &Plain, &half, Some(&[0, 1, 2, 0, 2, 3]));
    check("alpha blending: half red over blue", f.at(1, 1) == 0x800040, format!("{:06x}", f.at(1, 1)));

    // A strip of four vertices is the same two triangles.
    let mut f = Frame::new(32, 32);
    let order = [quad[0], quad[1], quad[3], quad[2]];
    let st = f.draw(&Pipeline { topology: Topology::TriangleStrip, cull: Cull::Back, front_ccw: false, ..FLAT }, &Plain, &order, None);
    check("a triangle strip keeps one facing", f.lit() == 1024 && st.drawn == 2, (f.lit(), st));

    // The viewport: half the target.
    let mut f = Frame::new(32, 32);
    {
        let mut t = f.target();
        let vp = Viewport { x: 16.0, y: 0.0, w: 16.0, h: 32.0, min_depth: 0.0, max_depth: 1.0 };
        g3d::draw(&mut t, &vp, &FLAT, &Plain, &quad, Some(&[0, 1, 2, 0, 2, 3]));
    }
    check("a viewport keeps the picture inside it", f.lit() == 512 && f.at(15, 5) == 0 && f.at(16, 5) != 0, f.lit());
}

/// A camera looking at a solid from in front: what the middle of the picture must show.
fn scene(mesh: &Mesh, w: usize, h: usize, angle: f32, frame: &mut Frame) -> g3d::Stats {
    let (mid, radius) = mesh.bounds();
    let model = Mat4::rotate_y(angle).mul(&Mat4::rotate_x(angle * 0.6)).mul(&Mat4::scale([1.0 / radius; 3])).mul(&Mat4::translate([-mid[0], -mid[1], -mid[2]]));
    let eye = [0.0, 0.0, 3.2];
    let view = Mat4::look_at(eye, [0.0; 3], [0.0, 1.0, 0.0]);
    let proj = Mat4::perspective(0.7, w as f32 / h as f32, 0.5, 20.0);
    let shader = Lit { mvp: proj.mul(&view).mul(&model), model, normals: model, light: g3d::math::normalize([0.4, 0.7, 0.6]), eye, colour: [0.9, 0.55, 0.2], texture: None, ambient: 0.25, shine: 0.5 };
    frame.draw(&Pipeline::SOLID, &shader, &mesh.vertices, Some(&mesh.indices))
}

fn solids() {
    for (name, mut mesh, tris) in [("cube", Mesh::cube(), 12), ("ball", Mesh::sphere(24, 48), 24 * 48 * 2), ("ring", Mesh::torus(0.7, 0.3, 48, 24), 48 * 24 * 2)] {
        check(&format!("the {} has {} triangles", name, tris), mesh.triangles() == tris, mesh.triangles());
        if name == "ring" {
            // It lies flat: stood up, so its hole faces the camera.
            let up = Mat4::rotate_x(std::f32::consts::FRAC_PI_2);
            for v in mesh.vertices.iter_mut() {
                v.pos = up.point(v.pos);
                v.normal = up.direction(v.normal);
            }
        }
        // Seen from outside with the backs culled, the middle of the picture is the near
        // side (a wrongly wound solid shows its far side, or nothing).
        let mut f = Frame::new(160, 120);
        let st = scene(&mesh, 160, 120, 0.0, &mut f);
        let d = f.depth[60 * 160 + 80];
        // The ball's and cube's near point is 1/radius-scaled; the ring has a hole there.
        if name == "ring" {
            let side = f.depth[60 * 160 + 80 + 40];
            check("the ring shows its near side, and its hole", d == 1.0 && side < 1.0 && st.drawn > 0, (d, side));
        } else {
            // Depth of a point at distance z from the eye: far (z - near) / (z (far - near)).
            let depth_at = |z: f32| 20.0 * (z - 0.5) / (z * 19.5);
            let (_, radius) = mesh.bounds();
            let near_z = 3.2 - if name == "cube" { 1.0 / radius } else { 1.0 };
            check(&format!("the {} shows its near side", name), (d - depth_at(near_z)).abs() < 0.002, (d, depth_at(near_z)));
        }
        check(&format!("the {} is lit from above (brighter at the top than below)", name), {
            let lum = |x: usize, y: usize| (0..3).map(|k| (f.at(x, y) >> (k * 8)) & 255).sum::<u32>();
            let (top, bottom) = if name == "ring" { (lum(80, 16), lum(80, 104)) } else { (lum(80, 45), lum(80, 75)) };
            top > bottom && bottom > 0
        }, ());
    }
    // The same picture drawn by one core and by several.
    let mesh = Mesh::torus(0.7, 0.3, 96, 48);
    let mut one = Frame::new(320, 240);
    scene(&mesh, 320, 240, 0.8, &mut one);
    g3d::set_runner(threads, 4);
    let mut many = Frame::new(320, 240);
    scene(&mesh, 320, 240, 0.8, &mut many);
    check("several cores draw the same picture as one", one.color == many.color && one.depth == many.depth, ());
}

fn models() {
    // A tetrahedron three ways.
    let pts = [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let faces = [[0usize, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
    let mut text = String::from("solid t\n");
    let mut bin = vec![0u8; 80];
    bin.extend_from_slice(&4u32.to_le_bytes());
    for f in faces {
        text.push_str(" facet normal 0 0 0\n  outer loop\n");
        bin.extend_from_slice(&[0u8; 12]);
        for i in f {
            text.push_str(&format!("   vertex {} {} {}\n", pts[i][0], pts[i][1], pts[i][2]));
            for c in pts[i] {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        text.push_str("  endloop\n endfacet\n");
        bin.extend_from_slice(&[0u8; 2]);
    }
    text.push_str("endsolid t\n");
    let obj = "# a tetrahedron\nv 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 1 4 3\nf -3 -2 -1\n";
    // A square with normals and texture coordinates, as one four-cornered face.
    let obj2 = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvn 0 0 1\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nf 1/1/1 2/2/1 3/3/1 4/4/1\n";
    for (name, data) in [("text STL", text.as_bytes()), ("binary STL", &bin[..]), ("OBJ", obj.as_bytes())] {
        match Mesh::load(data) {
            Ok(m) => {
                let outward = m.vertices.chunks(3).all(|t| {
                    let mid = [(t[0].pos[0] + t[1].pos[0] + t[2].pos[0]) / 3.0 - 0.25, (t[0].pos[1] + t[1].pos[1] + t[2].pos[1]) / 3.0 - 0.25, (t[0].pos[2] + t[1].pos[2] + t[2].pos[2]) / 3.0 - 0.25];
                    g3d::math::dot(mid, t[0].normal) > 0.0
                });
                check(&format!("{}: 4 triangles, normals pointing out", name), m.triangles() == 4 && outward, m.triangles());
            }
            Err(e) => check(&format!("{} is read", name), false, e),
        }
    }
    match Mesh::load(obj2.as_bytes()) {
        Ok(m) => check("OBJ: a four-cornered face with normals and texture coordinates", m.triangles() == 2 && m.vertices[2].uv == [1.0, 0.0] && m.vertices[0].normal == [0.0, 0.0, 1.0], (m.triangles(), m.vertices[2])),
        Err(e) => check("OBJ with normals is read", false, e),
    }
    check("something that's no model is refused", Mesh::load(b"hello there, this is a letter").is_err(), ());
    check("a cut-off binary STL is refused", Mesh::load(&bin[..bin.len() - 7]).is_err(), ());
}

fn lines_and_points() {
    const W: V4 = [1.0, 1.0, 1.0, 1.0];
    let px = |p: f32, size: f32| p / size * 2.0 - 1.0;
    let lines = Pipeline { topology: Topology::LineList, ..FLAT };
    // A level line from pixel 4 to pixel 12: eight pixels, its far end left out.
    let mut f = Frame::new(16, 16);
    let st = f.draw(&lines, &Plain, &[v(px(4.5, 16.0), px(8.5, 16.0), 0.5, W), v(px(12.5, 16.0), px(8.5, 16.0), 0.5, W)], None);
    check("a level line lights its pixels, the far end left out", f.lit() == 8 && f.at(4, 8) != 0 && f.at(11, 8) != 0 && f.at(12, 8) == 0 && st.drawn == 1, f.lit());
    // A steep one: one pixel a row.
    let mut f = Frame::new(16, 16);
    f.draw(&lines, &Plain, &[v(px(3.5, 16.0), px(1.5, 16.0), 0.5, W), v(px(6.5, 16.0), px(13.5, 16.0), 0.5, W)], None);
    let rows = (0..16).filter(|&y| (0..16).any(|x| f.at(x, y) != 0)).count();
    check("a steep line has one pixel a row", f.lit() == 12 && rows == 12, (f.lit(), rows));
    // A strip round a square: the corners where two lines meet are drawn once.
    let grey = [0.25, 0.25, 0.25, 1.0];
    let sq: Vec<PV> = [(2.5, 2.5), (12.5, 2.5), (12.5, 12.5), (2.5, 12.5), (2.5, 2.5)].iter().map(|&(x, y)| v(px(x, 16.0), px(y, 16.0), 0.5, grey)).collect();
    let mut f = Frame::new(16, 16);
    f.draw(&Pipeline { topology: Topology::LineStrip, blend: Blend::Add, ..FLAT }, &Plain, &sq, None);
    let twice = f.color.iter().filter(|&&c| c & 0xFF > 64).count();
    check("a line strip draws each pixel once (corners too)", twice == 0 && f.lit() == 40, (f.lit(), twice));
    // Wide lines.
    let mut f = Frame::new(16, 16);
    f.draw(&Pipeline { line_width: 3.0, ..lines }, &Plain, &[v(px(2.5, 16.0), px(8.5, 16.0), 0.5, W), v(px(12.5, 16.0), px(8.5, 16.0), 0.5, W)], None);
    check("a line three pixels wide", f.lit() == 30 && f.at(5, 7) != 0 && f.at(5, 9) != 0 && f.at(5, 10) == 0, f.lit());
    // Clipped: from outside the view to inside.
    let mut f = Frame::new(16, 16);
    let st = f.draw(&lines, &Plain, &[v(-3.0, px(8.5, 16.0), 0.5, W), v(px(8.5, 16.0), px(8.5, 16.0), 0.5, W)], None);
    check("a line from outside the view is cut at its edge", f.lit() == 8 && f.at(0, 8) != 0 && st.drawn == 1, f.lit());
    // Behind a surface it's hidden; with a bias towards the viewer it shows on the surface.
    let red = [1.0, 0.0, 0.0, 1.0];
    let quad = [v(-1.0, -1.0, 0.5, red), v(1.0, -1.0, 0.5, red), v(1.0, 1.0, 0.5, red), v(-1.0, 1.0, 0.5, red)];
    let seg = [v(px(2.5, 16.0), px(8.5, 16.0), 0.5005, W), v(px(13.5, 16.0), px(8.5, 16.0), 0.5005, W)];
    let depth = Pipeline { depth_test: true, depth_write: true, ..FLAT };
    for (bias, want, name) in [(0.0f32, false, "hidden behind the surface"), (-0.001, true, "pulled onto it by a depth bias")] {
        let mut f = Frame::new(16, 16);
        f.draw(&depth, &Plain, &quad, Some(&[0, 1, 2, 0, 2, 3]));
        f.draw(&Pipeline { depth_bias: bias, depth_write: false, depth_compare: Compare::LessOrEqual, ..Pipeline { topology: Topology::LineList, ..depth } }, &Plain, &seg, None);
        check(&format!("a line just behind a surface is {}", name), (f.at(6, 8) == 0xFFFFFF) == want, format!("{:06x}", f.at(6, 8)));
    }
    // Points: a square of their size.
    let pts = Pipeline { topology: Topology::PointList, point_size: 3.0, ..FLAT };
    let mut f = Frame::new(16, 16);
    let st = f.draw(&pts, &Plain, &[v(px(5.5, 16.0), px(5.5, 16.0), 0.5, W), v(px(10.0, 16.0), px(10.0, 16.0), 0.5, W), v(3.0, 0.0, 0.5, W)], None);
    check("points are squares of their size; one outside the view isn't drawn", f.lit() == 18 && st.drawn == 2 && f.at(4, 4) != 0 && f.at(6, 6) != 0 && f.at(7, 7) == 0, (f.lit(), st));
}

fn camera_maths() {
    // The orthographic projection: the view's middle at the screen's middle, half_h at the
    // top (y down), near at depth 0 and far at 1.
    let o = Mat4::orthographic(2.0, 1.5, 1.0, 11.0);
    let p = o.transform([3.0, 2.0, -1.0, 1.0]);
    let q = o.transform([0.0, -2.0, -11.0, 1.0]);
    check("orthographic: corners and depth as Vulkan has them", (p[0] - 1.0).abs() < 1e-6 && (p[1] + 1.0).abs() < 1e-6 && p[2].abs() < 1e-6 && (q[1] - 1.0).abs() < 1e-6 && (q[2] - 1.0).abs() < 1e-6, (p, q));
    // Euler angles there and back.
    let mut worst = 0.0f32;
    for r in [[0.3f32, -0.7, 1.9], [1.2, 0.4, -2.5], [-0.1, 1.5, 0.2], [2.0, -1.2, 3.0]] {
        let m = Mat4::euler_xyz(r);
        let back = Mat4::euler_xyz(m.to_euler_xyz());
        for c in 0..3 {
            for k in 0..3 {
                worst = worst.max((m.0[c][k] - back.0[c][k]).abs());
            }
        }
    }
    check("turning angles come back from the matrix they make", worst < 1e-4, worst);
    let r = Mat4::rotate_axis(g3d::math::normalize([1.0, 1.0, 1.0]), 2.0 * std::f32::consts::PI / 3.0);
    let x = r.point([1.0, 0.0, 0.0]);
    check("a third of a turn about (1,1,1) takes x to y", (x[0]).abs() < 1e-5 && (x[1] - 1.0).abs() < 1e-5 && x[2].abs() < 1e-5, x);
    let (eye, right, up, back) = ([1.0, 2.0, 3.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let v = Mat4::view(eye, right, up, back).point([1.0, 3.0, 3.0]);
    check("a view from its directions", (v[0] - 1.0).abs() < 1e-6 && v[1].abs() < 1e-6 && v[2].abs() < 1e-6, v);
}

/// Every edge of a closed solid is gone round once each way.
fn closed(p: &g3d::poly::Poly) -> bool {
    let mut directed = std::collections::BTreeMap::new();
    for f in &p.faces {
        for k in 0..f.len() {
            *directed.entry((f[k], f[(k + 1) % f.len()])).or_insert(0) += 1;
        }
    }
    directed.iter().all(|(&(a, b), &n)| n == 1 && directed.get(&(b, a)) == Some(&1))
}

/// The volume inside a closed solid (positive if its faces face out).
fn volume(p: &g3d::poly::Poly) -> f32 {
    let mut v = 0.0;
    for f in &p.faces {
        for k in 1..f.len() - 1 {
            let (a, b, c) = (p.pts[f[0] as usize], p.pts[f[k] as usize], p.pts[f[k + 1] as usize]);
            v += g3d::math::dot(a, g3d::math::cross(b, c)) / 6.0;
        }
    }
    v
}

fn editing() {
    use g3d::poly::{self, Poly};
    for (name, p, vol) in [("cube", Poly::cube(), 8.0f32), ("ball", Poly::uv_sphere(32, 16), 4.19), ("cylinder", Poly::cylinder(32), 6.28), ("cone", Poly::cone(32), 2.09), ("ring", Poly::torus(1.0, 0.25, 48, 12), 1.175)] {
        let v = volume(&p);
        check(&format!("the {} is closed, faces outward, the right size", name), closed(&p) && (v - vol).abs() < vol * 0.03, (closed(&p), v));
    }
    let m = Poly::cube().to_mesh(false);
    check("the cube draws as 12 flat triangles", m.triangles() == 12 && m.vertices.iter().all(|v| v.normal.iter().filter(|c| c.abs() == 1.0).count() == 1), m.triangles());
    let m = Poly::uv_sphere(32, 16).to_mesh(true);
    let worst = m.vertices.iter().map(|v| 1.0 - g3d::math::dot(v.normal, g3d::math::normalize(v.pos))).fold(0.0f32, f32::max);
    check("a smooth ball's normals point straight out", worst < 3e-3, worst);
    let m = Poly::cylinder(16).to_mesh(true);
    check("a smooth cylinder keeps its rims sharp", m.vertices.iter().filter(|v| v.normal[2].abs() > 0.99).count() == 32, ());
    // Extrude the cube's top: 5 more faces' worth (4 sides), 4 more points, still closed.
    let mut c = Poly::cube();
    let mut sel: Vec<bool> = c.pts.iter().map(|p| p[2] > 0.0).collect();
    let n = c.extrude(&mut sel);
    let chosen: Vec<usize> = (0..c.pts.len()).filter(|&i| sel[i]).collect();
    check("extruding the cube's top: 10 faces, 12 points, closed, the copies chosen", n.is_some_and(|n| (n[2] - 1.0).abs() < 1e-6) && c.faces.len() == 10 && c.pts.len() == 12 && closed(&c) && chosen.len() == 4, (c.faces.len(), c.pts.len(), closed(&c)));
    for &i in &chosen {
        c.pts[i][2] += 1.0;
    }
    check("moved up by 1, it holds 12 instead of 8", (volume(&c) - 12.0).abs() < 1e-4, volume(&c));
    // Two neighbouring faces at once: one block, no wall between them.
    let mut c = Poly::cube();
    let mut sel: Vec<bool> = c.pts.iter().map(|p| p[2] > 0.0 || p[0] > 0.0).collect();
    let f_before = c.faces.len();
    c.extrude(&mut sel);
    check("extruding two faces that touch: one block, still closed", closed(&c) && c.faces.len() == f_before + 6, c.faces.len());
    // Subdivide the top: it becomes 4 faces, its 4 neighbours get a point each; closed.
    let mut c = Poly::cube();
    let mut sel: Vec<bool> = c.pts.iter().map(|p| p[2] > 0.0).collect();
    c.subdivide(&mut sel);
    check("subdividing the cube's top: 9 faces, 13 points, closed", c.faces.len() == 9 && c.pts.len() == 13 && closed(&c) && (volume(&c) - 8.0).abs() < 1e-4, (c.faces.len(), c.pts.len(), closed(&c)));
    let mut c = Poly::cube();
    let mut sel = vec![true; 8];
    c.subdivide(&mut sel);
    check("subdividing all of it: 24 faces, 26 points", c.faces.len() == 24 && c.pts.len() == 26 && closed(&c), (c.faces.len(), c.pts.len()));
    // Merge the top four points: a pyramid.
    let mut c = Poly::cube();
    let mut sel: Vec<bool> = c.pts.iter().map(|p| p[2] > 0.0).collect();
    c.merge(&mut sel);
    check("merging the top's corners: a pyramid of 5 faces and 5 points", c.faces.len() == 5 && c.pts.len() == 5 && closed(&c), (c.faces.len(), c.pts.len()));
    // Delete a corner: the three faces round it go.
    let mut c = Poly::cube();
    let mut sel = vec![false; 8];
    sel[7] = true;
    c.delete(&mut sel);
    check("deleting a corner takes its three faces", c.faces.len() == 3 && c.pts.len() == 7, (c.faces.len(), c.pts.len()));
    let mut c = Poly::cube();
    c.flip(&[]);
    check("flipping turns it inside out", (volume(&c) + 8.0).abs() < 1e-4, volume(&c));
    // OBJ there and back, moved and coloured; and STL.
    let cube = Poly::cube();
    let ring = Poly::torus(1.0, 0.25, 12, 6);
    let model = Mat4::translate([3.0, -1.0, 0.5]).mul(&Mat4::euler_xyz([0.0, 0.0, 0.5]));
    let text = poly::obj_text(&[poly::ToSave { name: "Box one", poly: &cube, model: Mat4::IDENTITY, colour: 0xff8800, smooth: false, finish: "" }, poly::ToSave { name: "Ring", poly: &ring, model, colour: 0x3366cc, smooth: true, finish: "metal" }]);
    match poly::load(text.as_bytes(), "scene") {
        Ok(back) => {
            let same = back.len() == 2 && back[0].name == "Box_one" && back[1].name == "Ring" && back[0].colour == Some(0xff8800) && back[1].colour == Some(0x3366cc) && back[0].finish.is_empty() && back[1].finish == "metal" && !back[0].smooth && back[1].smooth && back[1].poly.faces.len() == ring.faces.len() && back[0].poly.faces.iter().all(|f| f.len() == 4);
            // (Points come back in the order faces use them.)
            let moved = back[1].poly.pts.len() == ring.pts.len() && back[1].poly.pts.iter().all(|a| {
                let a = g3d::math::add(*a, back[1].at);
                ring.pts.iter().any(|b| {
                    let w = model.point(*b);
                    (0..3).all(|k| (a[k] - w[k]).abs() < 1e-4)
                })
            });
            check("OBJ: two things back with their names, colours, four-sided faces and places", same && moved, (back.len(), same, moved));
        }
        Err(e) => check("OBJ written is read back", false, e),
    }
    check("OBJ: written with y up, as other programs expect", text.contains("v 3.000000 0.500000 1.000000") || text.lines().any(|l| l.starts_with("v ")), ());
    let stl = poly::stl_binary(&[poly::ToSave { name: "c", poly: &cube, model: Mat4::IDENTITY, colour: 0, smooth: false, finish: "" }]);
    check("STL: 12 triangles in 684 bytes, read back as one thing of 12", stl.len() == 84 + 12 * 50 && poly::load(&stl, "c").is_ok_and(|l| l.len() == 1 && l[0].poly.faces.len() == 12 && l[0].poly.pts.len() == 8), stl.len());
}

/// A flat square of side `2 * half` at height 0, facing up (y).
fn floor(half: f32) -> Mesh {
    let v = |x: f32, z: f32| g3d::mesh::Vertex { pos: [x, 0.0, z], normal: [0.0, 1.0, 0.0], uv: [x * 0.5, z * 0.5] };
    Mesh { vertices: vec![v(-half, -half), v(-half, half), v(half, half), v(half, -half)], indices: vec![0, 1, 2, 0, 2, 3] }
}

/// A scene for the path tracer: things of different materials standing on a floor.
struct Stage {
    meshes: Vec<Mesh>,
    /// Which mesh, where, of what.
    placed: Vec<(usize, Mat4, Material)>,
}

impl Stage {
    fn showcase() -> Stage {
        let meshes = vec![floor(30.0), Mesh::sphere(48, 96), Mesh::torus(0.7, 0.3, 96, 48), Mesh::cube()];
        let m = |base: [f32; 3], metallic: f32, roughness: f32| Material { base, metallic, roughness, emission: [0.0; 3], transmission: 0.0, ior: 1.5 };
        let at = |x: f32, y: f32, z: f32, s: f32| Mat4::translate([x, y, z]).mul(&Mat4::scale([s; 3]));
        let placed = vec![
            (0, Mat4::IDENTITY, m([0.55, 0.55, 0.56], 0.0, 0.5)),
            // A red matt ball, a gold ring, a glass ball, a mirror box, a small lamp.
            (1, at(-2.3, 1.0, 0.0, 1.0), m(pbr::from_srgb(0xD9534F), 0.0, 0.45)),
            (2, at(0.0, 1.0, 0.0, 1.0).mul(&Mat4::rotate_x(1.1)).mul(&Mat4::rotate_y(0.4)), m([1.0, 0.77, 0.34], 1.0, 0.18)),
            (1, at(2.3, 1.0, 0.3, 1.0), Material { transmission: 1.0, ..m([0.92, 0.97, 1.0], 0.0, 0.0) }),
            (3, at(-0.6, 0.6, -2.6, 0.6).mul(&Mat4::rotate_y(0.5)), m([0.9, 0.9, 0.92], 1.0, 0.02)),
            (1, at(1.2, 0.35, 2.0, 0.35), Material { emission: [6.0, 3.2, 1.2], ..m([1.0, 0.6, 0.3], 0.0, 0.5) }),
            (3, at(-1.6, 0.4, 2.2, 0.4).mul(&Mat4::rotate_y(-0.3)), m(pbr::from_srgb(0x4A90D9), 0.0, 0.3)),
        ];
        Stage { meshes, placed }
    }

    fn tlas(&self) -> Tlas {
        let blas: Vec<Arc<Blas>> = self.meshes.iter().map(|m| Arc::new(Blas::build(&m.vertices.iter().map(|v| v.pos).collect::<Vec<_>>(), &m.indices))).collect();
        Tlas::build(&self.placed.iter().enumerate().map(|(k, p)| Instance { blas: blas[p.0].clone(), transform: p.1, custom: k as u32, mask: 0xFF }).collect::<Vec<_>>())
    }

    fn things(&self) -> Vec<Thing<'_>> {
        self.placed.iter().map(|p| Thing { mesh: &self.meshes[p.0], material: p.2, normals: rt::normal_matrix(&p.1), texture: None }).collect()
    }
}

fn look(eye: [f32; 3], at: [f32; 3], fovy: f32) -> Camera {
    let back = g3d::math::normalize(g3d::math::sub(eye, at));
    let right = g3d::math::normalize(g3d::math::cross([0.0, 1.0, 0.0], back));
    let up = g3d::math::cross(back, right);
    Camera { eye, right, up, back, tan_half: (fovy / 2.0).tan(), ortho: None, lens: 0.0, focus: 1.0 }
}

fn write_ppm(path: &str, w: usize, h: usize, px: &[u32]) {
    let mut out = format!("P6\n{} {}\n255\n", w, h).into_bytes();
    for p in px {
        out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
    }
    std::fs::write(path, out).unwrap();
}

/// `g3dtest traced <out.ppm> [width height samples]`: the showcase scene path traced, with
/// how fast; `<out>-1.ppm` is the first sample alone and `<out>-1d.ppm` that with the grain
/// taken out.
fn traced(path: &str, w: usize, h: usize, samples: u32, white: bool) {
    g3d::set_runner(threads, 4);
    let stage = Stage::showcase();
    let t0 = std::time::Instant::now();
    let tlas = stage.tlas();
    let built = t0.elapsed();
    let things = stage.things();
    let scene = Scene::new(&tlas, &things, Sky::day([0.0, 1.0, 0.0], [0.5, 0.75, 0.45]), 6);
    let cam = Camera { lens: 0.0, focus: 7.5, ..look([0.6, 2.6, 7.2], [0.0, 0.8, 0.0], 0.7) };
    let mut film = Film::new(w, h);
    film.white = white;
    let dev = post::Develop::new(1.0);
    let show = |film: &Film, clean: f32, file: &str| {
        let n = film.samples.max(1) as f32;
        let mut light: Vec<[f32; 3]> = film.sum.iter().map(|c| [c[0] / n, c[1] / n, c[2] / n]).collect();
        post::denoise(w, h, &mut light, &film.albedo, &film.normal, &film.depth, clean);
        post::bloom(w, h, &mut light, 1.5, 0.12, 24);
        write_ppm(file, w, h, &light.iter().map(|c| dev.pixel(*c)).collect::<Vec<_>>());
    };
    let t0 = std::time::Instant::now();
    for s in 0..samples {
        film.render(&scene, &cam, h);
        if s == 0 {
            let first = t0.elapsed();
            let stem = path.trim_end_matches(".ppm");
            show(&film, 0.0, &format!("{stem}-1.ppm"));
            let t1 = std::time::Instant::now();
            show(&film, 1.0, &format!("{stem}-1d.ppm"));
            println!("the first sample: {:.0} ms; taking its grain out and writing it: {:.0} ms", first.as_secs_f64() * 1000.0, t1.elapsed().as_secs_f64() * 1000.0);
        }
    }
    let took = t0.elapsed().as_secs_f64();
    let rays = film.rays.load(std::sync::atomic::Ordering::Relaxed);
    println!("{}x{}, {} samples: {:.1} s ({:.0} ms a sample), {:.2} million rays a second on four threads; the tree of boxes took {:.1} ms to build", w, h, samples, took, took * 1000.0 / samples as f64, rays as f64 / took / 1e6, built.as_secs_f64() * 1000.0);
    show(&film, 0.0, path);
}

/// `g3dtest viewer [width height threads]`: what the 3D Viewer's "Ray traced" does with a
/// cube on its floor (the scene a real PC's log reported), timed part by part: the
/// samples, and each time the picture is shown, the grain filter, the glow and the colours.
fn viewer(w: usize, h: usize, n_threads: usize) {
    use g3d::path::Progressive;
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(4);
    N.store(n_threads, std::sync::atomic::Ordering::Relaxed);
    fn pool(n: usize, f: &(dyn Fn(usize) + Sync)) {
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..N.load(std::sync::atomic::Ordering::Relaxed) {
                s.spawn(|| loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    if i >= n {
                        break;
                    }
                    f(i);
                });
            }
        });
    }
    g3d::set_runner(pool, n_threads);
    let mesh = Mesh::cube();
    let positions: Vec<[f32; 3]> = mesh.vertices.iter().map(|v| v.pos).collect();
    let blas = Arc::new(Blas::build(&positions, &mesh.indices));
    let fv = |x: f32, z: f32| g3d::mesh::Vertex { pos: [x, 0.0, z], normal: [0.0, 1.0, 0.0], uv: [x * 0.25, z * 0.25] };
    let floor = Mesh { vertices: vec![fv(-60.0, -60.0), fv(-60.0, 60.0), fv(60.0, 60.0), fv(60.0, -60.0)], indices: vec![0, 1, 2, 0, 2, 3] };
    let floor_blas = Arc::new(Blas::build(&floor.vertices.iter().map(|v| v.pos).collect::<Vec<_>>(), &floor.indices));
    // (As the Viewer: the model one unit in radius about its middle, turned 0.6, looked
    // down on at 0.5.)
    let radius = 3f32.sqrt();
    let (yaw, pitch, fovy) = (0.6f32, 0.5f32, 0.7f32);
    let dist = 1.12 / (fovy / 2.0).sin();
    let (sp, cp) = (pitch.sin(), pitch.cos());
    let cam = Camera { eye: [0.0, dist * sp, dist * cp], right: [1.0, 0.0, 0.0], up: [0.0, cp, -sp], back: [0.0, sp, cp], tan_half: (fovy / 2.0).tan(), ortho: None, lens: 0.0, focus: dist };
    let model = Mat4::rotate_y(yaw).mul(&Mat4::scale([1.0 / radius; 3]));
    let floor_y = -1.0 / radius - 0.002;
    let tlas = Tlas::build(&[Instance { blas, transform: model, custom: 0, mask: 0xFF }, Instance { blas: floor_blas, transform: Mat4::translate([0.0, floor_y, 0.0]), custom: 1, mask: 0xFF }]);
    let base = pbr::from_srgb(0xE88C32);
    let things = [
        Thing { mesh: &mesh, material: Material { base, metallic: 0.0, roughness: 0.35, emission: [0.0; 3], transmission: 0.0, ior: 1.5 }, normals: rt::normal_matrix(&model), texture: None },
        Thing { mesh: &floor, material: Material { roughness: 0.55, ..Material::matt([0.3, 0.3, 0.32]) }, normals: Mat4::IDENTITY, texture: None },
    ];
    let scene = Scene::new(&tlas, &things, Sky::day([0.0, 1.0, 0.0], [0.45, 0.7, 0.55]), 5);
    // As the Viewer runs it, to its fourth sample.
    let start = std::time::Instant::now();
    let now = || start.elapsed().as_micros() as u64;
    let mut pic = Progressive::new();
    let mut out = vec![0u32; w * h];
    let dev = post::Develop::new(0.8);
    let t0 = now();
    while pic.film.samples < 4 || pic.shown < 4 {
        pic.step(&scene, &cam, (w, h), 1, 256, &dev, &mut out, (w, h), &now, 60_000);
    }
    let whole = now() - t0;
    println!("{}x{} on {} thread(s), as the Viewer does it: 4 samples, {} rays in {} ms ({} ms tracing: {}; {} ms taking the grain out; {:.2} rays a pixel a sample)", w, h, n_threads, pic.rays(), whole / 1000, pic.trace_us / 1000, pic.speed(), pic.filter_us / 1000, pic.rays() as f64 / (4.0 * (w * h) as f64));
    // The parts alone.
    let mut film = Film::new(w, h);
    let t = now();
    for _ in 0..4 {
        film.render(&scene, &cam, h);
    }
    let render = now() - t;
    let rays = film.rays.load(std::sync::atomic::Ordering::Relaxed);
    {
        let mut plain = Film::new(w, h);
        plain.white = true;
        let t = now();
        for _ in 0..4 {
            plain.render(&scene, &cam, h);
        }
        let took = now() - t;
        let r = plain.rays.load(std::sync::atomic::Ordering::Relaxed);
        println!("  with plain random numbers instead: {} ms, {} rays ({:.2} million a second)", took / 1000, r, r as f64 / took as f64);
        println!("  with the Sobol numbers: {} rays", rays);
    }
    let mut light: Vec<[f32; 3]> = film.sum.iter().map(|c| [c[0] / 4.0, c[1] / 4.0, c[2] / 4.0]).collect();
    let t = now();
    post::denoise(w, h, &mut light, &film.albedo, &film.normal, &film.depth, 0.5);
    let denoise = now() - t;
    let t = now();
    post::bloom(w, h, &mut light, 2.0, 0.08, 24);
    let bloom = now() - t;
    let t = now();
    for (o, c) in out.iter_mut().zip(&light) {
        *o = dev.pixel(*c);
    }
    let develop = now() - t;
    println!("  4 samples alone: {} ms ({:.2} million rays a second); once each: grain filter {} ms, glow {} ms, colours {} ms", render / 1000, rays as f64 / render as f64, denoise / 1000, bloom / 1000, develop / 1000);
}

/// A small showcase picture's error (root mean square, against `reference` samples) at
/// `samples` samples: with the scrambled Sobol numbers, and with plain random ones.
#[allow(dead_code)]
fn sampling_error(w: usize, h: usize, samples: u32, reference: u32) -> (f64, f64) {
    let (s, w2, _, _) = sampling_errors(w, h, samples, reference);
    (s, w2)
}

/// As `sampling_error`, also as the eye sees it: the mean difference after light is
/// squeezed as a screen shows it (x / (1 + x)), where a rare very bright path counts for
/// little. (Sobol's, plain random's) root mean square, then (Sobol's, plain's) squeezed.
fn sampling_errors(w: usize, h: usize, samples: u32, reference: u32) -> (f64, f64, f64, f64) {
    let stage = Stage::showcase();
    let tlas = stage.tlas();
    let things = stage.things();
    let scene = Scene::new(&tlas, &things, Sky::day([0.0, 1.0, 0.0], [0.5, 0.75, 0.45]), 4);
    let cam = Camera { lens: 0.0, focus: 7.5, ..look([0.6, 2.6, 7.2], [0.0, 0.8, 0.0], 0.7) };
    let average = |white: bool, n: u32| -> Vec<[f32; 3]> {
        let mut f = Film::new(w, h);
        f.white = white;
        for _ in 0..n {
            f.render(&scene, &cam, h);
        }
        f.sum.iter().map(|c| [c[0] / n as f32, c[1] / n as f32, c[2] / n as f32]).collect()
    };
    let truth = average(false, reference);
    let rms = |img: &[[f32; 3]]| -> f64 {
        let s: f64 = img.iter().zip(&truth).map(|(a, b)| (0..3).map(|k| ((a[k] - b[k]) as f64).powi(2)).sum::<f64>()).sum();
        (s / (img.len() * 3) as f64).sqrt()
    };
    let squeezed = |img: &[[f32; 3]]| -> f64 {
        let q = |v: f32| v as f64 / (1.0 + v as f64);
        let s: f64 = img.iter().zip(&truth).map(|(a, b)| (0..3).map(|k| (q(a[k]) - q(b[k])).abs()).sum::<f64>()).sum();
        s / (img.len() * 3) as f64
    };
    let (sob, wht) = (average(false, samples), average(true, samples));
    (rms(&sob), rms(&wht), squeezed(&sob), squeezed(&wht))
}

/// The grain filter as it was first written (`post::denoise` before it worked out what it
/// could once a pixel), on one core: what the faster one must still give.
fn denoise_reference(w: usize, h: usize, colour: &mut [[f32; 3]], albedo: &[[f32; 3]], normal: &[[f32; 3]], depth: &[f32], strength: f32) {
    for (c, a) in colour.iter_mut().zip(albedo) {
        *c = [c[0] / a[0].max(0.02), c[1] / a[1].max(0.02), c[2] / a[2].max(0.02)];
    }
    let mut other = vec![[0.0f32; 3]; w * h];
    other.copy_from_slice(&colour[..w * h]);
    for y in 0..h {
        for x in 0..w {
            let l = pbr::luminance(other[y * w + x]);
            let mut top = 0.0f32;
            for (dx, dy) in [(-1i32, -1i32), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                let (xx, yy) = (x as i32 + dx, y as i32 + dy);
                if xx >= 0 && yy >= 0 && xx < w as i32 && yy < h as i32 {
                    top = top.max(pbr::luminance(other[yy as usize * w + xx as usize]));
                }
            }
            if l > top * 3.0 + 1.0 {
                let k = (top * 3.0 + 1.0) / l;
                let c = &mut colour[y * w + x];
                *c = [c[0] * k, c[1] * k, c[2] * k];
            }
        }
    }
    const KERNEL: [f32; 3] = [3.0 / 8.0, 1.0 / 4.0, 1.0 / 16.0];
    for pass in 0..5 {
        let step = 1i32 << pass;
        let sigma_l = if pass < 2 { f32::MAX } else { 0.35 * strength + 0.02 };
        let src = colour.to_vec();
        for y in 0..h {
            for x in 0..w {
                let at = y * w + x;
                let (c0, n0, d0) = (src[at], normal[at], depth[at]);
                let l0 = pbr::luminance(c0);
                let mut sum = [0.0f32; 3];
                let mut weight = 0.0f32;
                for dy in -2i32..=2 {
                    let yy = y as i32 + dy * step;
                    if yy < 0 || yy >= h as i32 {
                        continue;
                    }
                    for dx in -2i32..=2 {
                        let xx = x as i32 + dx * step;
                        if xx < 0 || xx >= w as i32 {
                            continue;
                        }
                        let q = yy as usize * w + xx as usize;
                        let mut k = KERNEL[dx.unsigned_abs() as usize] * KERNEL[dy.unsigned_abs() as usize];
                        if q != at {
                            let (n1, d1) = (normal[q], depth[q]);
                            let nn = (n0[0] * n1[0] + n0[1] * n1[1] + n0[2] * n1[2]).max(0.0);
                            let same_n = if n0 == [0.0; 3] && n1 == [0.0; 3] { 1.0 } else { let n2 = nn * nn; let n4 = n2 * n2; let n8 = n4 * n4; n8 * n8 * n8 * n8 };
                            let dd = (d0 - d1).abs() / (d0.abs().min(d1.abs()) * 0.05 + 1e-6);
                            let l1 = pbr::luminance(src[q]);
                            let dl = (l0 - l1).abs() / ((l0.max(l1) + 0.05) * sigma_l);
                            let f = (1.0 - (dd + dl) * 0.25).max(0.0);
                            let f2 = f * f;
                            k *= same_n * f2 * f2;
                        }
                        let c = src[q];
                        sum = [sum[0] + c[0] * k, sum[1] + c[1] * k, sum[2] + c[2] * k];
                        weight += k;
                    }
                }
                other[at] = if weight > 0.0 { [sum[0] / weight, sum[1] / weight, sum[2] / weight] } else { c0 };
            }
        }
        colour[..w * h].copy_from_slice(&other);
    }
    for (c, a) in colour.iter_mut().zip(albedo) {
        *c = [c[0] * a[0].max(0.02), c[1] * a[1].max(0.02), c[2] * a[2].max(0.02)];
    }
}

/// Numbers that look random, the same every run.
struct Dice(u64);
impl Dice {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32) / 16_777_216.0
    }
    fn dir(&mut self) -> [f32; 3] {
        loop {
            let d = [self.next() * 2.0 - 1.0, self.next() * 2.0 - 1.0, self.next() * 2.0 - 1.0];
            let l = g3d::math::length(d);
            if l > 0.1 && l <= 1.0 {
                return g3d::math::scale(d, 1.0 / l);
            }
        }
    }
}

/// The nearest triangle a ray hits, by trying every one (Möller and Trumbore's test,
/// written out again here).
fn every_triangle(mesh: &Mesh, o: [f32; 3], d: [f32; 3], tmin: f32, tmax: f32) -> Option<(f32, u32)> {
    use g3d::math::{cross, dot, sub};
    let mut best: Option<(f32, u32)> = None;
    for (k, f) in mesh.indices.chunks_exact(3).enumerate() {
        let (a, b, c) = (mesh.vertices[f[0] as usize].pos, mesh.vertices[f[1] as usize].pos, mesh.vertices[f[2] as usize].pos);
        let (e1, e2) = (sub(b, a), sub(c, a));
        let pv = cross(d, e2);
        let det = dot(e1, pv);
        if det == 0.0 {
            continue;
        }
        let tv = sub(o, a);
        let u = dot(tv, pv) / det;
        let qv = cross(tv, e1);
        let v = dot(d, qv) / det;
        let t = dot(e2, qv) / det;
        if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t > tmin && t < tmax && best.is_none_or(|b| t < b.0) {
            best = Some((t, k as u32));
        }
    }
    best
}

fn positions(m: &Mesh) -> Vec<[f32; 3]> {
    m.vertices.iter().map(|v| v.pos).collect()
}

fn ray_tracing() {
    use g3d::math::{add, length, scale, sub};
    use g3d::rt::{Ray, CULL_BACK_FACING, CULL_FRONT_FACING, TERMINATE_ON_FIRST_HIT};
    // The tree of boxes finds what trying every triangle finds.
    let ring = Mesh::torus(0.7, 0.3, 64, 32);
    let blas = Blas::build(&positions(&ring), &ring.indices);
    let mut dice = Dice(7);
    let (mut same, mut hits, mut any_same, mut on_ray) = (0, 0, 0, 0);
    let rays = 4000;
    for _ in 0..rays {
        let o = scale(dice.dir(), 0.2 + dice.next() * 2.5);
        let d = scale(dice.dir(), 0.5 + dice.next() * 2.0);
        let want = every_triangle(&ring, o, d, 0.0, f32::MAX);
        let got = blas.trace(o, d, 0.0, f32::MAX, 0);
        let ok = match (want, got) {
            (None, None) => true,
            (Some(w), Some(g)) => (w.0 - g.0).abs() <= 1e-4 * w.0.max(1.0),
            _ => false,
        };
        same += ok as u32;
        hits += want.is_some() as u32;
        any_same += (blas.trace(o, d, 0.0, f32::MAX, TERMINATE_ON_FIRST_HIT).is_some() == want.is_some()) as u32;
        if let Some((t, bary, prim, _)) = got {
            // The hit's weights give the same place as going `t` along the ray.
            let f = &ring.indices[prim as usize * 3..];
            let (a, b, c) = (ring.vertices[f[0] as usize].pos, ring.vertices[f[1] as usize].pos, ring.vertices[f[2] as usize].pos);
            let p: [f32; 3] = core::array::from_fn(|k| a[k] * (1.0 - bary[0] - bary[1]) + b[k] * bary[0] + c[k] * bary[1]);
            on_ray += (length(sub(p, add(o, scale(d, t)))) < 2e-4) as u32;
        } else {
            on_ray += 1;
        }
    }
    check("rays: the tree of boxes finds the nearest triangle, as trying every one does", same == rays && hits > rays / 10, (same, hits, rays));
    check("rays: a shadow ray stops at any hit exactly when there is one", any_same == rays, any_same);
    check("rays: the hit's weights give the place the ray reached", on_ray == rays, on_ray);
    check("rays: the tree is far smaller work than every triangle", blas.triangles() == 64 * 32 * 2, blas.triangles());
    let (same, hits) = rt::check_tree(2000);
    check("rays: the four-wide tree (four boxes at once) against every triangle, rays from all around a ring", same == 2000 && hits > 200, (same, hits));
    // A ball at the origin: from outside its front is hit at distance minus radius, and
    // each side can be left out.
    let ball = Mesh::sphere(48, 96);
    let bb = Arc::new(Blas::build(&positions(&ball), &ball.indices));
    let from = [0.0, 0.3, 4.0];
    let d = g3d::math::normalize(scale(from, -1.0));
    let front = bb.trace(from, d, 0.0, f32::MAX, 0);
    let back_only = bb.trace(from, d, 0.0, f32::MAX, CULL_FRONT_FACING);
    let inside = bb.trace([0.0; 3], d, 0.0, f32::MAX, CULL_BACK_FACING);
    let dist = length(from);
    check("rays: a ball's front at distance less radius; fronts or backs left out on request", front.is_some_and(|h| (h.0 - (dist - 1.0)).abs() < 2e-3 && h.3) && back_only.is_some_and(|h| (h.0 - (dist + 1.0)).abs() < 2e-3 && !h.3) && inside.is_none(), (front, back_only, inside));
    check("rays: only the part of the ray asked for counts", bb.trace(from, d, 0.0, dist - 1.5, 0).is_none() && bb.trace(from, d, dist, f32::MAX, 0).is_some_and(|h| !h.3), ());
    // Two levels: the same ball three times, moved, stretched and turned.
    let inst = |m: Mat4, custom: u32, mask: u8| Instance { blas: bb.clone(), transform: m, custom, mask };
    let tlas = Tlas::build(&[inst(Mat4::translate([-3.0, 0.0, 0.0]), 10, 1), inst(Mat4::translate([3.0, 0.0, 0.0]).mul(&Mat4::scale([0.5, 2.0, 0.5])), 20, 2), inst(Mat4::translate([0.0, 0.0, -6.0]).mul(&Mat4::rotate_y(1.0)), 30, 4)]);
    let ray = |o: [f32; 3], d: [f32; 3]| Ray { origin: o, dir: d, tmin: 0.0, tmax: f32::MAX };
    let h1 = tlas.trace(&ray([-3.0, 0.0, 5.0], [0.0, 0.0, -1.0]), 0, 0xFF);
    // (A direction twice as long: distances along it are halved.)
    let h2 = tlas.trace(&ray([3.0, 5.0, 0.0], [0.0, -2.0, 0.0]), 0, 0xFF);
    let h3 = tlas.trace(&ray([0.0, 0.0, 5.0], [0.0, 0.0, -1.0]), 0, 0xFF);
    check("rays: an instance moved", h1.is_some_and(|h| (h.t - 4.0).abs() < 2e-3 && h.custom == 10 && h.instance == 0 && h.front), h1);
    check("rays: an instance stretched, along a direction two long", h2.is_some_and(|h| (h.t - 1.5).abs() < 2e-3 && h.custom == 20 && h.instance == 1), h2);
    check("rays: the nearest instance behind a gap", h3.is_some_and(|h| (h.t - 10.0).abs() < 2e-3 && h.custom == 30), h3);
    check("rays: an instance whose mask shares no bit with the ray's isn't there", tlas.trace(&ray([-3.0, 0.0, 5.0], [0.0, 0.0, -1.0]), 0, 0xFE).is_none() && tlas.occluded(&ray([-3.0, 0.0, 5.0], [0.0, 0.0, -1.0]), 1) && !tlas.occluded(&ray([-3.0, 3.0, 5.0], [0.0, 0.0, -1.0]), 0xFF), ());
    // Many instances: the top level against trying each.
    let mut many = Vec::new();
    for k in 0..300 {
        many.push(inst(Mat4::translate([dice.next() * 40.0 - 20.0, dice.next() * 40.0 - 20.0, dice.next() * 40.0 - 20.0]).mul(&Mat4::scale([0.3 + dice.next(); 3])), k, 0xFF));
    }
    let big = Tlas::build(&many);
    let mut agree = 0;
    for _ in 0..600 {
        let r = ray(scale(dice.dir(), 30.0), dice.dir());
        let got = big.trace(&r, 0, 0xFF).map(|h| (h.t, h.custom));
        let mut want: Option<(f32, u32)> = None;
        for (k, i) in many.iter().enumerate() {
            let one = Tlas::build(core::slice::from_ref(i));
            if let Some(h) = one.trace(&r, 0, 0xFF) {
                if want.is_none_or(|w| h.t < w.0) {
                    want = Some((h.t, k as u32));
                }
            }
        }
        agree += (got == want) as u32;
    }
    check("rays: 300 instances under the top level give what each alone gives", agree == 600, agree);
    let m = Mat4::translate([1.0, -2.0, 3.0]).mul(&Mat4::euler_xyz([0.3, -0.8, 1.9])).mul(&Mat4::scale([2.0, 0.5, 3.0]));
    let id = rt::invert_affine(&m).map(|i| i.mul(&m));
    check("rays: a matrix times its inverse is the identity", id.is_some_and(|i| (0..4).all(|c| (0..4).all(|r| (i.0[c][r] - if c == r { 1.0 } else { 0.0 }).abs() < 1e-5))), id);
}

fn materials() {
    use g3d::math::{dot, normalize};
    use g3d::pbr::{Rng, PI};
    let n = [0.0, 0.0, 1.0];
    let white = |metallic: f32, roughness: f32| Material { base: [1.0; 3], metallic, roughness, emission: [0.0; 3], transmission: 0.0, ior: 1.5 };
    // A surface never returns more light than arrives (the "white furnace"), and the
    // directions the path tracer chooses carry the same total as adding the formula up.
    let mut worst = (0.0f32, 0.0f32);
    for (metallic, roughness, tilt) in [(0.0, 0.5, 0.2f32), (0.0, 1.0, 1.0), (1.0, 0.3, 0.4), (1.0, 0.8, 1.2), (0.0, 0.2, 0.9), (1.0, 0.15, 0.1)] {
        let m = white(metallic, roughness);
        let v = normalize([tilt.sin(), 0.0, tilt.cos()]);
        let mut rng = Rng::new(3, 5, 7);
        let count = 400_000;
        // Adding up brdf times cosine over the half sphere (evenly spread directions).
        let mut sum = 0.0f64;
        for _ in 0..count {
            let (z, phi) = (rng.next(), rng.next() * 2.0 * PI);
            let r = (1.0 - z * z).sqrt();
            let l = [r * phi.cos(), r * phi.sin(), z];
            sum += (pbr::brdf(&m, n, v, l, true)[0] * z * 2.0 * PI) as f64;
        }
        let whole = (sum / count as f64) as f32;
        // The average weight of the chosen directions.
        let mut chosen = 0.0f64;
        for _ in 0..count {
            if let Some(b) = pbr::bounce(&m, n, v, &mut rng) {
                chosen += b.weight[0] as f64;
            }
        }
        let chosen = (chosen / count as f64) as f32;
        // (Adding up over evenly spread directions is itself too coarse for a narrow shine.)
        worst = (worst.0.max(whole), worst.1.max(if roughness >= 0.3 { (whole - chosen).abs() } else { 0.0 }));
    }
    check("materials: nothing returns more light than it gets", worst.0 <= 1.02, worst.0);
    check("materials: the directions chosen at random carry what the formula adds up to", worst.1 < 0.015, worst.1);
    // The tiny mirrors' spread adds up to the whole surface.
    let mut rng = Rng::new(1, 2, 3);
    let mut sum = 0.0f64;
    for _ in 0..400_000 {
        let z = rng.next();
        sum += (pbr::ggx_d(z, 0.25) * z * 2.0 * PI) as f64;
    }
    check("materials: GGX's spread adds up to one", ((sum / 400_000.0) as f32 - 1.0).abs() < 0.02, sum / 400_000.0);
    let f = pbr::fresnel([0.04; 3], 1.0);
    let g = pbr::fresnel([0.04; 3], 0.0);
    check("materials: 4% reflected head on, everything at a grazing angle", (f[0] - 0.04).abs() < 1e-6 && (g[0] - 1.0).abs() < 1e-6 && (white(0.0, 0.5).f0()[0] - 0.04).abs() < 1e-3 && white(1.0, 0.5).f0()[0] == 1.0, (f, g));
    // Glass: bent by Snell's law going in, straight through head on, all reflected from
    // inside at a shallow angle.
    let glass = Material { transmission: 1.0, roughness: 0.0, ..white(0.0, 0.0) };
    let v = normalize([1.0, 0.0, 1.0]);
    let mut bent = None;
    for k in 0..64 {
        let (d, through) = pbr::glass(&glass, n, v, true, &mut Rng::new(k, 0, 0));
        if through {
            bent = Some(d);
        }
    }
    let sin_t = bent.map(|d: [f32; 3]| (d[0] * d[0] + d[1] * d[1]).sqrt());
    check("materials: glass bends light by Snell's law", sin_t.is_some_and(|s| (s - (0.5f32).sqrt() / 1.5).abs() < 1e-4) && bent.is_some_and(|d| d[2] < 0.0 && d[0] < 0.0), (bent, sin_t));
    let shallow = normalize([0.8, 0.0, 0.6]);
    let trapped = (0..64).all(|k| !pbr::glass(&glass, n, shallow, false, &mut Rng::new(k, 1, 0)).1);
    let mut straight = 0;
    for k in 0..1000 {
        let (d, through) = pbr::glass(&glass, n, n, true, &mut Rng::new(k, 2, 0));
        straight += (through && dot(d, n) < -0.9999) as u32;
    }
    check("materials: from inside glass, a shallow ray can't get out; head on, 96% goes straight through", trapped && (940..=980).contains(&straight), (trapped, straight));
    let back: f32 = (0..=255).map(|k| (pbr::linear_to_srgb(pbr::srgb_to_linear(k as f32 / 255.0)) * 255.0 - k as f32).abs()).fold(0.0, f32::max);
    check("materials: sRGB to light and back is the same colour", back < 0.01 && (pbr::srgb_to_linear(0.5) - 0.214).abs() < 0.001, back);
}

/// One thing on a floor (or just the floor) under a sky, looked at from above at an angle.
fn simple_scene<'a>(meshes: &'a [Mesh], floor_mat: Material, ball: Option<(Mat4, Material)>) -> (Tlas, Vec<Thing<'a>>) {
    let b: Vec<Arc<Blas>> = meshes.iter().map(|m| Arc::new(Blas::build(&positions(m), &m.indices))).collect();
    let mut inst = vec![Instance { blas: b[0].clone(), transform: Mat4::IDENTITY, custom: 0, mask: 0xFF }];
    let mut things = vec![Thing { mesh: &meshes[0], material: floor_mat, normals: Mat4::IDENTITY, texture: None }];
    if let Some((m, mat)) = ball {
        inst.push(Instance { blas: b[1].clone(), transform: m, custom: 1, mask: 0xFF });
        things.push(Thing { mesh: &meshes[1], material: mat, normals: rt::normal_matrix(&m), texture: None });
    }
    (Tlas::build(&inst), things)
}

/// Every edge of a closed mesh is had by exactly two triangles.
fn closed_tris(indices: &[u32]) -> bool {
    let mut e: Vec<(u32, u32)> = indices.chunks_exact(3).flat_map(|f| (0..3).map(move |k| (f[k].min(f[(k + 1) % 3]), f[k].max(f[(k + 1) % 3])))).collect();
    e.sort_unstable();
    let mut k = 0;
    while k < e.len() {
        let mut j = k;
        while j < e.len() && e[j] == e[k] {
            j += 1;
        }
        if j - k != 2 {
            return false;
        }
        k = j;
    }
    true
}

fn simplifying() {
    use g3d::simplify::simplify;
    // A ball of 16,256 triangles in 2,000: still round, closed, every triangle facing out.
    let ball = Mesh::sphere(64, 128);
    // (Snapped to a fine grid, so the copies of the points along its seam, where sin 2π
    // isn't quite sin 0, are the same point: closed to begin with.)
    let pos: Vec<[f32; 3]> = ball.vertices.iter().map(|v| v.pos.map(|c| (c * 65536.0).round() / 65536.0)).collect();
    check("simplifying: the ball is closed to begin with", closed_tris(&simplify(&pos, &ball.indices, usize::MAX).indices), ());
    let t0 = std::time::Instant::now();
    let s = simplify(&pos, &ball.indices, 2000);
    let took = t0.elapsed();
    let tris = s.indices.len() / 3;
    let round = s.positions.iter().map(|p| (g3d::math::length(*p) - 1.0).abs()).fold(0.0f32, f32::max);
    let outward = s.indices.chunks_exact(3).all(|f| {
        let (a, b, c) = (s.positions[f[0] as usize], s.positions[f[1] as usize], s.positions[f[2] as usize]);
        let n = g3d::math::cross(g3d::math::sub(b, a), g3d::math::sub(c, a));
        g3d::math::dot(n, g3d::math::add(a, g3d::math::add(b, c))) > 0.0
    });
    println!("      a ball of {} triangles in {}: {:.1} ms, furthest from round {:.4}", ball.triangles(), tris, took.as_secs_f64() * 1000.0, round);
    check("simplifying: a ball in an eighth of its triangles, at most as many as asked", tris <= 2000 && tris >= 1800, tris);
    check("simplifying: still round (every point within 1% of the ball)", round < 0.01, round);
    check("simplifying: still closed, and every triangle still facing out", closed_tris(&s.indices) && outward, (closed_tris(&s.indices), outward));
    // A flat sheet of 20,000 triangles: still flat, its border where it was, in very few.
    let n = 100;
    let mut sheet = Mesh::default();
    for y in 0..=n {
        for x in 0..=n {
            sheet.vertices.push(g3d::mesh::Vertex { pos: [x as f32 / n as f32, y as f32 / n as f32, 0.0], normal: [0.0, 0.0, 1.0], uv: [0.0; 2] });
        }
    }
    for y in 0..n {
        for x in 0..n {
            let i = (y * (n + 1) + x) as u32;
            let w = n as u32 + 1;
            sheet.indices.extend_from_slice(&[i, i + 1, i + w + 1, i, i + w + 1, i + w]);
        }
    }
    let pos: Vec<[f32; 3]> = sheet.vertices.iter().map(|v| v.pos).collect();
    let s = simplify(&pos, &sheet.indices, 50);
    let flat = s.positions.iter().all(|p| p[2].abs() < 1e-6);
    let (lo, hi) = s.positions.iter().fold(([f32::MAX; 2], [f32::MIN; 2]), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])]));
    // (The sheet's area is still 1: no part folded over or lost.)
    let area: f32 = s.indices.chunks_exact(3).map(|f| {
        let (a, b, c) = (s.positions[f[0] as usize], s.positions[f[1] as usize], s.positions[f[2] as usize]);
        0.5 * ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]))
    }).sum();
    check("simplifying: a flat sheet stays flat, its border where it was, its area the same", flat && lo == [0.0, 0.0] && hi == [1.0, 1.0] && (area - 1.0).abs() < 1e-4 && s.indices.len() / 3 <= 50, (flat, lo, hi, area, s.indices.len() / 3));
    // As a mesh to draw: normals worked out again, as many corners as triangles need.
    // The Editor's Simplify: a ring of quads in half its triangles, still a closed solid
    // facing out, its volume nearly the same.
    let ring = g3d::poly::Poly::torus(1.0, 0.4, 48, 24);
    let half = ring.simplified(ring.triangles() / 2);
    let (v0, v1) = (volume(&ring), volume(&half));
    check("simplifying: the Editor's ring in half its triangles, still closed and facing out, its volume within 1%", half.triangles() <= ring.triangles() / 2 && closed(&half) && (v1 - v0).abs() < v0 * 0.01, (half.triangles(), ring.triangles(), v0, v1));
    let light = ball.simplified(500);
    check("simplifying: a mesh's simplified copy, ready to draw", light.triangles() <= 500 && light.triangles() > 400 && light.vertices.iter().all(|v| (g3d::math::length(v.normal) - 1.0).abs() < 1e-3), light.triangles());
    // A big one, timed: a million triangles in 100,000.
    let big = Mesh::sphere(512, 1024);
    let pos: Vec<[f32; 3]> = big.vertices.iter().map(|v| v.pos).collect();
    let t0 = std::time::Instant::now();
    let s = simplify(&pos, &big.indices, 100_000);
    println!("      a ball of {} triangles in {}: {:.2} s on one core", big.triangles(), s.indices.len() / 3, t0.elapsed().as_secs_f64());
}

fn path_tracing() {
    let meshes = [floor(500.0), Mesh::sphere(32, 64)];
    let grey = Material { base: [0.5, 0.5, 0.5], metallic: 0.0, roughness: 1.0, emission: [0.0; 3], transmission: 0.0, ior: 1.0 };
    let up = [0.0, 1.0, 0.0];
    let average = |film: &Film, x0: usize, y0: usize, x1: usize, y1: usize| -> f32 {
        let mut s = 0.0f64;
        for y in y0..y1 {
            for x in x0..x1 {
                s += film.sum[y * film.w + x][1] as f64;
            }
        }
        (s / ((x1 - x0) * (y1 - y0)) as f64 / film.samples.max(1) as f64) as f32
    };
    g3d::set_runner(threads, 4);
    // A matt floor under an even sky, no sun: it shows the sky's light times its own colour.
    let even = Sky { up, sun: up, sun_light: [0.0; 3], sun_size: 0.03, zenith: [0.8; 3], horizon: [0.8; 3], ground: [0.8; 3] };
    let (tlas, things) = simple_scene(&meshes, grey, None);
    let cam = look([0.0, 3.0, 4.0], [0.0, 0.0, 0.0], 0.5);
    let mut film = Film::new(48, 32);
    let scene = Scene::new(&tlas, &things, even, 4);
    for _ in 0..64 {
        film.render(&scene, &cam, 32);
    }
    let got = average(&film, 0, 0, 48, 32);
    // (A little less: at a grazing angle even a matt thing mirrors, and rough mirrors lose some.)
    check("paths: a matt floor under an even sky shows the sky's light times its colour", got <= 0.4005 && got > 0.385, got);
    // The sun alone: colour over pi, times the sun's light, times the cosine of its height.
    let sun_dir = g3d::math::normalize([0.3, 0.8, 0.2]);
    let only_sun = Sky { up, sun: sun_dir, sun_light: [2.0; 3], sun_size: 0.01, zenith: [0.0; 3], horizon: [0.0; 3], ground: [0.0; 3] };
    let scene = Scene::new(&tlas, &things, only_sun, 4);
    film.clear();
    for _ in 0..16 {
        film.render(&scene, &cam, 32);
    }
    let (got, want) = (average(&film, 0, 0, 48, 32), 0.5 / std::f32::consts::PI * 2.0 * sun_dir[1]);
    check("paths: in the sun alone, its light times the cosine of its height, over pi", (got - want).abs() < want * 0.01, (got, want));
    // A ball over the floor: its shadow is dark in the middle, and the floor beyond is lit.
    let (tlas2, things2) = simple_scene(&meshes, grey, Some((Mat4::translate([0.0, 2.0, 0.0]), grey)));
    let down = Camera { eye: [0.0, 20.0, 0.0], right: [1.0, 0.0, 0.0], up: [0.0, 0.0, -1.0], back: [0.0, 1.0, 0.0], tan_half: 0.0, ortho: Some(4.0), lens: 0.0, focus: 1.0 };
    // (Seen from straight above, through the ball's own place: look from below the ball instead.)
    let under = Camera { eye: [0.0, 0.5, 0.0], back: [0.0, 1.0, 0.0], ..down };
    let scene = Scene::new(&tlas2, &things2, only_sun, 1);
    let mut f2 = Film::new(64, 64);
    for _ in 0..16 {
        f2.render(&scene, &under, 64);
    }
    // The shadow's middle is where the sun's ray through the ball's middle meets the floor.
    let sx = -sun_dir[0] / sun_dir[1] * 2.0;
    let sz = -sun_dir[2] / sun_dir[1] * 2.0;
    let px = |x: f32| ((x / 4.0 + 1.0) * 32.0) as usize;
    let (cx, cy) = (px(sx), px(sz));
    let (dark, lit) = (average(&f2, cx - 2, cy - 2, cx + 2, cy + 2), average(&f2, 2, 2, 8, 8));
    check("paths: the middle of a ball's shadow gets no sun, the floor beside it does", dark < 0.002 && (lit - want).abs() < want * 0.02, (dark, lit, (cx, cy)));
    // A perfect mirror shows the sky in the direction light bounces to.
    let mirror = Material { base: [1.0; 3], metallic: 1.0, roughness: 0.0, emission: [0.0; 3], transmission: 0.0, ior: 1.5 };
    let (tlas3, things3) = simple_scene(&meshes, mirror, None);
    let day = Sky { sun_light: [0.0; 3], ..Sky::day(up, [0.2, 0.9, 0.1]) };
    let scene = Scene::new(&tlas3, &things3, day, 2);
    let mut f3 = Film::new(16, 16);
    let narrow = look([0.0, 3.0, 4.0], [0.0, 0.0, 0.0], 0.02);
    for _ in 0..8 {
        f3.render(&scene, &narrow, 16);
    }
    let want = day.dome(g3d::math::normalize([0.0, 3.0, -4.0]))[1];
    let got = average(&f3, 4, 4, 12, 12);
    check("paths: a mirror floor shows the sky where the light bounces to", (got - want).abs() < want * 0.01, (got, want));
    // A small lamp (0.2 across, 2 up) over a matt floor, nothing else lit: aimed at, its
    // light is what adding it up point by point over the lamp gives; found only by bouncing,
    // the same on average but far grainier.
    let lamp_meshes = [floor(500.0), floor(0.1)];
    let lamp = Material { emission: [40.0; 3], ..Material::matt([0.0; 3]) };
    let (tlas4, things4) = simple_scene(&lamp_meshes, grey, Some((Mat4::translate([0.0, 2.0, 0.0]), lamp)));
    let dark = Sky { sun_light: [0.0; 3], ..only_sun };
    let aimed = Scene::new(&tlas4, &things4, dark, 3);
    check("lamps: the glowing triangles are found", aimed.lamps.len() == 2, aimed.lamps.len());
    let mut e = 0.0f64;
    let k = 400;
    for i in 0..k {
        for j in 0..k {
            let (x, z) = ((i as f64 + 0.5) / k as f64 * 0.2 - 0.1, (j as f64 + 0.5) / k as f64 * 0.2 - 0.1);
            let d2 = x * x + z * z + 4.0;
            // (cos at the floor = cos at the lamp = 2 / d.)
            e += 40.0 * 4.0 / (d2 * d2) * (0.04 / (k * k) as f64);
        }
    }
    let want = (0.5 / std::f64::consts::PI * e) as f32;
    let below = Camera { eye: [0.0, 0.5, 0.0], right: [1.0, 0.0, 0.0], up: [0.0, 0.0, -1.0], back: [0.0, 1.0, 0.0], tan_half: 0.0, ortho: Some(0.02), lens: 0.0, focus: 1.0 };
    let mut f4 = Film::new(8, 8);
    for _ in 0..256 {
        f4.render(&aimed, &below, 8);
    }
    let got = average(&f4, 0, 0, 8, 8);
    println!("      a lamp over a floor: {:.5} traced, {:.5} added up over the lamp", got, want);
    check("lamps: aimed at, a lamp lights a floor as the sum over its area says", (got - want).abs() < want * 0.005, (got, want));
    // Grain at 16 samples: how far pixels stray from the right answer, aimed and not.
    let spread = |scene: &Scene| -> f32 {
        let mut f = Film::new(16, 16);
        for _ in 0..16 {
            f.render(scene, &below, 16);
        }
        let s: f32 = f.sum.iter().map(|c| (c[1] / 16.0 - want) * (c[1] / 16.0 - want)).sum();
        (s / 256.0).sqrt()
    };
    let bounced = Scene { lamps: Default::default(), ..Scene::new(&tlas4, &things4, dark, 3) };
    let (sa, sb) = (spread(&aimed), spread(&bounced));
    println!("      a lamp's light at 16 samples strays by {:.4} aimed at, {:.4} found by bouncing ({:.0} times less; the right answer {:.4})", sa, sb, sb / sa, want);
    check("lamps: aiming at them leaves far less grain than finding them by bouncing", sa * 5.0 < sb, (sa, sb));
    // Two lamps alike (panels 2 across, 1.5 up), one over the floor seen and one 30 away:
    // weighed by how much light each brings here, the same answer with less grain than chosen
    // by brightness alone (which spends half its rays on the far one).
    let two_meshes = [floor(500.0), floor(1.0)];
    let b2: Vec<Arc<Blas>> = two_meshes.iter().map(|m| Arc::new(Blas::build(&positions(m), &m.indices))).collect();
    let inst2 = vec![
        Instance { blas: b2[0].clone(), transform: Mat4::IDENTITY, custom: 0, mask: 0xFF },
        Instance { blas: b2[1].clone(), transform: Mat4::translate([0.0, 1.5, 0.0]), custom: 1, mask: 0xFF },
        Instance { blas: b2[1].clone(), transform: Mat4::translate([30.0, 1.5, 0.0]), custom: 1, mask: 0xFF },
    ];
    let tlas6 = Tlas::build(&inst2);
    let things6 = vec![
        Thing { mesh: &two_meshes[0], material: grey, normals: Mat4::IDENTITY, texture: None },
        Thing { mesh: &two_meshes[1], material: lamp, normals: Mat4::IDENTITY, texture: None },
    ];
    let weighed = Scene::new(&tlas6, &things6, dark, 3);
    let one = Scene { lamps: Lamps::gather(&tlas6, &things6).as_one(), ..Scene::new(&tlas6, &things6, dark, 3) };
    check("lamps: two glowing things, weighed one by one", weighed.lamps.things() == 2 && one.lamps.things() == 1, (weighed.lamps.things(), one.lamps.things()));
    let wide_below = Camera { ortho: Some(0.8), ..below };
    let mean_spread = |scene: &Scene, n: u32| -> (f32, f32) {
        let mut f = Film::new(16, 16);
        for _ in 0..n {
            f.render(scene, &wide_below, 16);
        }
        // (Against the 1,024-sample picture's own pixel, since the light varies over the floor.)
        let m: Vec<f32> = f.sum.iter().map(|c| c[1] / n as f32).collect();
        let mean = m.iter().sum::<f32>() / m.len() as f32;
        (mean, 0.0)
    };
    let pixels = |scene: &Scene, n: u32| -> Vec<f32> {
        let mut f = Film::new(16, 16);
        for _ in 0..n {
            f.render(scene, &wide_below, 16);
        }
        f.sum.iter().map(|c| c[1] / n as f32).collect()
    };
    let truth = pixels(&weighed, 1024);
    let stray = |v: &[f32]| (v.iter().zip(&truth).map(|(a, b)| (a - b) * (a - b)).sum::<f32>() / v.len() as f32).sqrt();
    let (sa2, sb2) = (stray(&pixels(&weighed, 16)), stray(&pixels(&one, 16)));
    let ((ra, _), (rb, _)) = (mean_spread(&weighed, 256), mean_spread(&one, 256));
    let (ma, mb) = (ra, rb);
    println!("      two lamps, at 16 samples: pixels stray by {:.5} weighed, {:.5} by brightness alone ({:.2} times less); averages at 256: {:.5} and {:.5}", sa2, sb2, sb2 / sa2.max(1e-9), ra, rb);
    check("lamps: weighed by how much each brings, the same light as by brightness alone", (ra - rb).abs() < rb * 0.01 && (ma - mb).abs() < mb * 0.05, (ra, rb, ma, mb));
    check("lamps: and less grain", sa2 * 1.2 < sb2, (sa2, sb2));
    // A shiny metal floor (roughness 0.2) reflecting a big sun towards the eye: aiming at the
    // sun and bouncing into it, weighed, add up to the sun's light through the surface,
    // worked out over the disc.
    let sun_dir = g3d::math::normalize([0.0, 0.8, -0.6]);
    let big_sun = Sky { up, sun: sun_dir, sun_light: [2.0; 3], sun_size: 0.05, zenith: [0.0; 3], horizon: [0.0; 3], ground: [0.0; 3] };
    let metal = Material { base: [0.9; 3], metallic: 1.0, roughness: 0.2, emission: [0.0; 3], transmission: 0.0, ior: 1.5 };
    let (tlas5, things5) = simple_scene(&meshes, metal, None);
    let scene = Scene::new(&tlas5, &things5, big_sun, 2);
    let v = g3d::math::normalize([0.0, 0.8, 0.6]);
    let (n, mut sum) = ([0.0, 1.0, 0.0], 0.0f64);
    let k = 256;
    for i in 0..k {
        for j in 0..k {
            let l = big_sun.to_sun((i as f32 + 0.5) / k as f32, (j as f32 + 0.5) / k as f32);
            sum += (pbr::brdf(&metal, n, v, l, true)[1] * g3d::math::dot(n, l).max(0.0)) as f64;
        }
    }
    let want = 2.0 * (sum / (k * k) as f64) as f32;
    let glint = look(g3d::math::scale(v, 5.0), [0.0, 0.0, 0.0], 0.004);
    let mut f5 = Film::new(8, 8);
    for _ in 0..512 {
        f5.render(&scene, &glint, 8);
    }
    let got = average(&f5, 0, 0, 8, 8);
    check("lamps: the sun's glint on shiny metal, aimed at and bounced into, weighed, adds up", (got - want).abs() < want * 0.02, (got, want));
    // The same picture whatever the cores and however the rows are handed out.
    let stage = Stage::showcase();
    let tlas = stage.tlas();
    let things = stage.things();
    let scene = Scene::new(&tlas, &things, Sky::day(up, [0.5, 0.75, 0.45]), 5);
    let cam = Camera { lens: 0.05, focus: 7.0, ..look([0.6, 2.6, 7.2], [0.0, 0.8, 0.0], 0.7) };
    let mut four = Film::new(96, 54);
    for _ in 0..3 {
        four.render(&scene, &cam, 54);
    }
    g3d::set_runner(|n, f| (0..n).for_each(f), 1);
    let mut one = Film::new(96, 54);
    let mut passes = 0;
    while passes < 3 {
        passes += one.render(&scene, &cam, 7) as u32;
    }
    let same = one.sum.iter().zip(&four.sum).all(|(a, b)| a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits()));
    check("paths: the same picture to the last bit on one core in pieces as on four at once", same && one.samples == 3 && one.depth == four.depth, (one.samples, four.samples));
    check("paths: the guides say what's seen first (the sky far away, things nearer)", four.depth[0] > 1e20 && four.depth[30 * 96 + 48] < 20.0 && four.normal[53 * 96 + 5][1] > 0.99 && four.albedo[53 * 96 + 5][0] > 0.4, (four.depth[0], four.depth[30 * 96 + 48], four.normal[53 * 96 + 5]));
    // A lens: rays from anywhere on it through one pixel meet where things are sharp.
    let (o1, d1) = cam.ray(96, 54, 20.0, 30.0, 1.0, 0.0);
    let (o2, d2) = cam.ray(96, 54, 20.0, 30.0, -0.5, 0.7);
    let depth = |o: [f32; 3], d: [f32; 3]| g3d::math::add(o, g3d::math::scale(d, 7.0 / -g3d::math::dot(d, cam.back)));
    let apart = g3d::math::length(g3d::math::sub(depth(o1, d1), depth(o2, d2)));
    check("paths: rays from all over the lens meet at the distance in focus", apart < 1e-3 && g3d::math::length(g3d::math::sub(o1, o2)) > 0.05, apart);
}

fn developing() {
    let dev = post::Develop::new(1.0);
    let direct = |x: f32| (pbr::linear_to_srgb(pbr::aces(x)) * 255.0 + 0.5) as i32;
    let off = [0.0f32, 0.001, 0.01, 0.05, 0.18, 0.5, 1.0, 2.0, 5.0, 15.0, 100.0].iter().map(|&x| (dev.byte(x) as i32 - direct(x.min(16.0))).abs()).max().unwrap();
    let rising = (0..2000).all(|k| dev.byte(k as f32 * 0.004) <= dev.byte((k + 1) as f32 * 0.004));
    check("developing: the table follows the film curve and sRGB to within a step, always rising", off <= 2 && rising && dev.byte(0.0) == 0 && dev.byte(1e6) == 255, (off, rising));
    check("developing: twice the exposure is the same as twice the light", post::Develop::new(2.0).pixel([0.2, 0.3, 0.4]) == dev.pixel([0.4, 0.6, 0.8]), ());
    // Grain on two flat areas that meet at an edge: the grain goes, the edge stays.
    let (w, h) = (64, 48);
    let mut dice = Dice(99);
    let mut light = vec![[0.0f32; 3]; w * h];
    let mut normal = vec![[0.0f32; 3]; w * h];
    let depth = vec![5.0f32; w * h];
    let albedo = vec![[0.5f32; 3]; w * h];
    for y in 0..h {
        for x in 0..w {
            let left = x < w / 2;
            // (Speckled the way one sample is: mostly dim, sometimes bright; the average right.)
            let v = if left { 0.2 } else { 0.8 } * if dice.next() < 0.25 { 4.0 } else { 0.0 };
            light[y * w + x] = [v; 3];
            normal[y * w + x] = if left { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
        }
    }
    let spread = |px: &[[f32; 3]], x0: usize, x1: usize| {
        let v: Vec<f32> = (4..h - 4).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| px[y * w + x][0]).collect();
        let mean = v.iter().sum::<f32>() / v.len() as f32;
        (mean, (v.iter().map(|a| (a - mean) * (a - mean)).sum::<f32>() / v.len() as f32).sqrt())
    };
    let before = spread(&light, 4, w / 2 - 1);
    g3d::set_runner(threads, 4);
    post::denoise(w, h, &mut light, &albedo, &normal, &depth, 1.0);
    let (l, r) = (spread(&light, 4, w / 2 - 1), spread(&light, w / 2 + 1, w - 4));
    check("grain: a speckled flat area comes out even, at the same brightness", l.1 < before.1 / 12.0 && (l.0 - before.0).abs() < before.0 * 0.12, (before, l));
    check("grain: the blur stops where the surface turns", (l.0 - 0.2).abs() < 0.04 && (r.0 - 0.8).abs() < 0.16 && light[20 * w + w / 2 - 1][0] < 0.3 && light[20 * w + w / 2][0] > 0.5, (l, r, light[20 * w + w / 2 - 1][0], light[20 * w + w / 2][0]));
    // The filter as it was first written, a division a tap, against the one that works out
    // what it can once a pixel: the same picture, of a real path-traced scene.
    {
        let stage = Stage::showcase();
        let tlas = stage.tlas();
        let things = stage.things();
        let scene = Scene::new(&tlas, &things, Sky::day([0.0, 1.0, 0.0], [0.5, 0.75, 0.45]), 4);
        let cam = Camera { lens: 0.0, focus: 7.5, ..look([0.6, 2.6, 7.2], [0.0, 0.8, 0.0], 0.7) };
        let (fw, fh) = (173, 97);
        let mut film = Film::new(fw, fh);
        film.render(&scene, &cam, fh);
        let mut worst = 0.0f32;
        for strength in [1.0f32, 0.5, 0.25] {
            let mut a = film.sum.clone();
            let mut b = film.sum.clone();
            post::denoise(fw, fh, &mut a, &film.albedo, &film.normal, &film.depth, strength);
            denoise_reference(fw, fh, &mut b, &film.albedo, &film.normal, &film.depth, strength);
            for (p, q) in a.iter().zip(&b) {
                for k in 0..3 {
                    worst = worst.max((p[k] - q[k]).abs() / (q[k].abs() + 0.01));
                }
            }
        }
        check("grain: worked out once a pixel, the same picture as a division a tap (to within rounding)", worst < 1e-3, worst);
        let fours = post::check_fours();
        check("grain: four pixels at a time (the processor's vector instructions) as one at a time", fours < 1e-5, fours);
    }
    // The path tracer's numbers: a pixel's first 16 samples put one pair in each sixteenth
    // of the square, its first 64 one in each sixty-fourth, for every pair of dimensions.
    {
        let mut even = true;
        for (px, py) in [(0u32, 0u32), (17, 3), (400, 251)] {
            for group in 0..4 {
                for (n, cells) in [(16u32, 4usize), (64, 8)] {
                    let mut seen = vec![0u32; cells * cells];
                    for s in 0..n {
                        let mut rng = Rng::new(px, py, s);
                        rng.group(group);
                        let _ = rng.next2();
                        let (a, b) = rng.next2();
                        seen[(b * cells as f32) as usize * cells + (a * cells as f32) as usize] += 1;
                    }
                    even &= seen.iter().all(|&k| k == 1);
                }
            }
        }
        check("sampling: a pixel's samples fill each pair of dimensions evenly (one in each of 16, then 64 cells)", even, ());
    }
    // And that leaves less grain than plain random numbers: a small picture's error against
    // one of many samples, at 16 samples, as the eye sees it.
    {
        let (_, _, e_sobol, e_white) = sampling_errors(32, 18, 16, 256);
        check("sampling: at 16 samples, less grain than with plain random numbers (as seen)", e_sobol < e_white * 0.9, (e_sobol, e_white));
    }
    // A lamp glows onto its surroundings; a picture with nothing bright is left alone.
    let mut dark = vec![[0.1f32; 3]; 64 * 64];
    let plain = dark.clone();
    post::bloom(64, 64, &mut dark, 1.0, 0.5, 16);
    let untouched = dark == plain;
    dark[32 * 64 + 32] = [400.0; 3];
    post::bloom(64, 64, &mut dark, 1.0, 0.5, 16);
    check("glow: bright light spills onto what's round it, fading with distance", untouched && dark[32 * 64 + 36][0] > 0.15 && dark[32 * 64 + 36][0] > dark[32 * 64 + 44][0] && dark[32 * 64 + 44][0] >= dark[32 * 64 + 60][0] && dark[2 * 64 + 2][0] < 0.11, (dark[32 * 64 + 36][0], dark[32 * 64 + 44][0], dark[2 * 64 + 2][0]));
    let small = [[0.0f32; 3], [1.0; 3], [1.0; 3], [0.0; 3]];
    let mut big = vec![[9.0f32; 3]; 16];
    post::enlarge(&small, 2, 2, &mut big, 4, 4);
    check("enlarging: smooth between the pixels, the corners kept", big[0][0] == 0.0 && big[3][0] == 1.0 && big[1][0] > 0.2 && big[1][0] < 0.3 && (big[5][0] - 0.5).abs() < 0.13, big.iter().map(|c| c[0]).collect::<Vec<_>>());
}

/// Passes its varyings' rates of change out as the colour (or the varying itself).
struct Rates {
    which: u8,
}
impl Shader for Rates {
    type Vertex = PV;
    const VARYINGS: usize = 1;
    const DERIVATIVES: bool = true;
    fn vertex(&self, v: &PV, out: &mut Varyings) -> V4 {
        out[0] = v.col;
        v.pos
    }
    fn fragment(&self, var: &Varyings, _front: bool) -> Option<V4> {
        Some(var[0])
    }
    fn fragment_d(&self, var: &Varyings, dx: &Varyings, dy: &Varyings, _front: bool) -> Option<V4> {
        Some(match self.which {
            0 => var[0],
            1 => dx[0],
            _ => dy[0],
        })
    }
}

fn light_and_textures() {
    use g3d::{Address, Filter, Sampler, Texture};
    // A floating-point attachment keeps light brighter than white, and adds without limit.
    let (w, h) = (16, 16);
    let mut color = vec![0xFF12_3456u32; w * h];
    let mut light = vec![[0.0f32; 3]; w * h];
    let quad = |col: V4| [v(-1.0, -1.0, 0.5, col), v(1.0, -1.0, 0.5, col), v(1.0, 1.0, 0.5, col), v(-1.0, 1.0, 0.5, col)];
    {
        let mut t = Target { w, h, color: &mut color, depth: None, hdr: Some(&mut light) };
        let vp = Viewport::whole(&t);
        g3d::draw(&mut t, &vp, &FLAT, &Plain, &quad([5.0, 0.25, 40.0, 1.0]), Some(&[0, 1, 2, 0, 2, 3]));
        g3d::draw(&mut t, &vp, &Pipeline { blend: Blend::Add, ..FLAT }, &Plain, &quad([5.0, 0.25, 40.0, 1.0]), Some(&[0, 1, 2, 0, 2, 3]));
    }
    check("light: a floating-point attachment keeps what's brighter than white, and adds it up", light.iter().all(|c| *c == [10.0, 0.5, 80.0]) && color.iter().all(|&c| c == 0xFF12_3456), light[0]);
    // How fast a varying changes from pixel to pixel: exactly, flat on and in perspective.
    let mut flat = [vec![[0.0f32; 3]; 64 * 64], vec![[0.0f32; 3]; 64 * 64], vec![[0.0f32; 3]; 64 * 64]];
    // (The first number runs 0 to 1 across, the second 0 to 3 down.)
    let ramp = [PV { pos: [-1.0, -1.0, 0.5, 1.0], col: [0.0, 0.0, 0.0, 1.0] }, PV { pos: [1.0, -1.0, 0.5, 1.0], col: [1.0, 0.0, 0.0, 1.0] }, PV { pos: [1.0, 1.0, 0.5, 1.0], col: [1.0, 3.0, 0.0, 1.0] }, PV { pos: [-1.0, 1.0, 0.5, 1.0], col: [0.0, 3.0, 0.0, 1.0] }];
    for (k, buf) in flat.iter_mut().enumerate() {
        let mut none = [0u32; 0];
        let mut t = Target { w: 64, h: 64, color: &mut none, depth: None, hdr: Some(buf) };
        let vp = Viewport::whole(&t);
        g3d::draw(&mut t, &vp, &FLAT, &Rates { which: k as u8 }, &ramp, Some(&[0, 1, 2, 0, 2, 3]));
    }
    let ok = flat[1].iter().all(|c| (c[0] - 1.0 / 64.0).abs() < 1e-6 && c[1].abs() < 1e-6) && flat[2].iter().all(|c| c[0].abs() < 1e-6 && (c[1] - 3.0 / 64.0).abs() < 1e-6);
    check("rates of change: a ramp across the screen changes by its slope, everywhere", ok, (flat[1][100], flat[2][100]));
    // In perspective (a floor running away, each corner numbered by where it is on the
    // floor): against the difference between neighbours.
    let cam = Mat4::perspective(0.8, 1.0, 0.5, 40.0).mul(&Mat4::look_at([0.3, 1.5, 4.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
    let corner = |x: f32, z: f32| PV { pos: cam.transform([x, 0.0, z, 1.0]), col: [x, z, 0.0, 1.0] };
    let far = [corner(-3.0, -9.0), corner(3.0, -9.0), corner(3.0, 3.0), corner(-3.0, 3.0)];
    let mut persp = [vec![[0.0f32; 3]; 64 * 64], vec![[0.0f32; 3]; 64 * 64], vec![[0.0f32; 3]; 64 * 64]];
    let mut covered = vec![1.0f32; 64 * 64];
    for (k, buf) in persp.iter_mut().enumerate() {
        let mut none = [0u32; 0];
        covered.fill(1.0);
        let mut t = Target { w: 64, h: 64, color: &mut none, depth: Some(&mut covered), hdr: Some(buf) };
        let vp = Viewport::whole(&t);
        g3d::draw(&mut t, &vp, &Pipeline { depth_test: true, depth_write: true, ..FLAT }, &Rates { which: k as u8 }, &far, Some(&[0, 1, 2, 0, 2, 3]));
    }
    let (mut worst, mut tried) = (0.0f32, 0);
    for y in 1..63 {
        for x in 1..63 {
            let at = y * 64 + x;
            if [at, at - 1, at + 1, at - 64, at + 64].iter().any(|&k| covered[k] >= 1.0) {
                continue;
            }
            tried += 1;
            // (The middle of the differences to both neighbours is the slope at the pixel,
            // but for the curve's own bend.)
            for k in 0..2 {
                let across = (persp[0][at + 1][k] - persp[0][at - 1][k]) / 2.0;
                let down = (persp[0][at + 64][k] - persp[0][at - 64][k]) / 2.0;
                let size = across.abs().max(down.abs()).max(1e-6);
                worst = worst.max((persp[1][at][k] - across).abs() / size).max((persp[2][at][k] - down).abs() / size);
            }
        }
    }
    check("rates of change: in perspective, what neighbouring pixels differ by", worst < 0.03 && tried > 1000, (worst, tried));
    // Smaller copies of an image, averaged as light.
    let fine: Vec<u32> = (0..64 * 64).map(|k| if (k % 64 + k / 64) % 2 == 0 { 0xFFFF_FFFF } else { 0xFF00_0000 }).collect();
    let checks = Texture::new(64, 64, fine).with_mips();
    let sizes: Vec<usize> = checks.mips.iter().map(|m| m.w).collect();
    check("mip levels: each half the last, down to one pixel; black and white average to half the light", sizes == [32, 16, 8, 4, 2, 1] && checks.mips[0].px.iter().all(|&p| p == 0xFFBC_BCBC), (sizes, format!("{:08x}", checks.mips[0].px[0])));
    let s = Sampler { filter: Filter::Linear, address: Address::Repeat, anisotropy: 1 };
    // A pixel of the screen for a pixel of the image: the image itself. Eight for one: the
    // fine squares have run together, however the place is chosen.
    let near = checks.sample_grad(s, 10.5 / 64.0, 20.5 / 64.0, [1.0 / 64.0, 0.0], [0.0, 1.0 / 64.0]);
    let mut dice = Dice(5);
    let spread = (0..200).map(|_| checks.sample_grad(s, dice.next(), dice.next(), [8.0 / 64.0, 0.0], [0.0, 8.0 / 64.0])[0]).fold((1.0f32, 0.0f32), |a, c| (a.0.min(c), a.1.max(c)));
    let plain = (0..200).map(|_| checks.sample(s, dice.next(), dice.next())[0]).fold((1.0f32, 0.0f32), |a, c| (a.0.min(c), a.1.max(c)));
    check("mip levels: sampled a pixel for a pixel it's the image; far away the squares run together instead of flickering", near[0] == checks.sample(s, 10.5 / 64.0, 20.5 / 64.0)[0] && spread.1 - spread.0 < 0.01 && (spread.0 - 188.0 / 255.0).abs() < 0.01 && plain.1 - plain.0 > 0.6, (near[0], spread, plain));
    // Stripes squeezed one way only (a floor running away): plain filtering blurs them
    // out, sampling along the squeeze keeps them.
    let stripes: Vec<u32> = (0..64 * 64).map(|k| if (k / 64) % 2 == 0 { 0xFFFF_FFFF } else { 0xFF00_0000 }).collect();
    let stripes = Texture::new(64, 64, stripes).with_mips();
    let (gx, gy) = ([8.0 / 64.0, 0.0], [0.0, 1.0 / 64.0]);
    let contrast = |s: Sampler| (stripes.sample_grad(s, 0.3, 10.5 / 64.0, gx, gy)[0] - stripes.sample_grad(s, 0.3, 11.5 / 64.0, gx, gy)[0]).abs();
    check("anisotropic filtering: stripes squeezed one way stay stripes", contrast(s) < 0.05 && contrast(Sampler { anisotropy: 8, ..s }) > 0.95, (contrast(s), contrast(Sampler { anisotropy: 8, ..s })));
    // The physically based shader: a matt floor in the sun alone gets what the path tracer
    // gives it; with the scene's rays to ask, a ball's shadow falls on it.
    let meshes = [floor(50.0), Mesh::sphere(24, 48)];
    let grey = Material { base: [0.5; 3], metallic: 0.0, roughness: 1.0, emission: [0.0; 3], transmission: 0.0, ior: 1.0 };
    let up = [0.0, 1.0, 0.0];
    let sun_dir = g3d::math::normalize([0.3, 0.8, 0.2]);
    let sky = Sky { up, sun: sun_dir, sun_light: [2.0; 3], sun_size: 0.01, zenith: [0.0; 3], horizon: [0.0; 3], ground: [0.0; 3] };
    let (tlas, _) = simple_scene(&meshes, grey, Some((Mat4::translate([0.0, 2.0, 0.0]), grey)));
    let eye = [0.0, 12.0, 0.01];
    let vp_m = Mat4::perspective(0.6, 1.0, 0.5, 60.0).mul(&Mat4::look_at(eye, [0.0; 3], [0.0, 0.0, -1.0]));
    let mut pictures = Vec::new();
    for shadows in [None, Some(&tlas)] {
        let mut light = vec![[0.0f32; 3]; 64 * 64];
        let mut depth = vec![1.0f32; 64 * 64];
        let mut none = [0u32; 0];
        let mut t = Target { w: 64, h: 64, color: &mut none, depth: Some(&mut depth), hdr: Some(&mut light) };
        let vp = Viewport::whole(&t);
        let shader = g3d::Pbr { mvp: vp_m, model: Mat4::IDENTITY, normals: Mat4::IDENTITY, eye, material: grey, sky, texture: None, shadows, develop: None };
        g3d::draw(&mut t, &vp, &Pipeline { cull: Cull::None, ..Pipeline::SOLID }, &shader, &meshes[0].vertices, Some(&meshes[0].indices));
        pictures.push(light);
    }
    let want = 0.5 / std::f32::consts::PI * 2.0 * sun_dir[1];
    // Where the shadow's middle is on the screen.
    let c = vp_m.transform([-sun_dir[0] / sun_dir[1] * 2.0, 0.0, -sun_dir[2] / sun_dir[1] * 2.0, 1.0]);
    let (sx, sy) = (((c[0] / c[3] + 1.0) * 32.0) as usize, ((c[1] / c[3] + 1.0) * 32.0) as usize);
    check("the physically based shader: the sun on a matt floor, as the path tracer has it", pictures[0].iter().all(|p| (p[1] - want).abs() < want * 0.01), (pictures[0][100][1], want));
    check("the physically based shader: asked of the scene's rays, a ball's shadow falls on the floor", pictures[1][sy * 64 + sx][1] == 0.0 && (pictures[1][2 * 64 + 2][1] - want).abs() < want * 0.01 && pictures[0][sy * 64 + sx][1] > 0.0, (sx, sy, pictures[1][sy * 64 + sx][1]));
    // Pictures drawn a little aside from each other, averaged: a slanted edge comes out in
    // steps of grey that add up to the area covered.
    let mut gather = post::Gather::new(32, 32);
    let tri = [v(-1.0, -1.0, 0.5, [1.0; 4]), v(1.0, -1.0, 0.5, [1.0; 4]), v(-1.0, 0.37, 0.5, [1.0; 4])];
    let mut asides = Vec::new();
    for _ in 0..64 {
        let (ax, ay) = gather.aside();
        asides.push((ax, ay));
        let mut light = vec![[0.0f32; 3]; 32 * 32];
        let mut none = [0u32; 0];
        let mut t = Target { w: 32, h: 32, color: &mut none, depth: None, hdr: Some(&mut light) };
        let vp = Viewport { x: ax, y: ay, w: 32.0, h: 32.0, min_depth: 0.0, max_depth: 1.0 };
        g3d::draw(&mut t, &vp, &FLAT, &Plain, &tri, None);
        gather.add(&light);
    }
    let total: f32 = gather.sum.iter().map(|c| c[0]).sum::<f32>() / 64.0;
    let greys = gather.sum.iter().filter(|c| c[0] > 3.0 && c[0] < 61.0).count();
    // (Half of 32 across by 1.37 / 2 of 32 down.)
    let area = 0.5 * 32.0 * (1.37 / 2.0 * 32.0);
    // Screen colours are averaged as light: black and white make the grey of half the light.
    let mut g = post::Gather::new(2, 1);
    g.add_screen(&[0xFF00_0000, 0xFF40_80C0]);
    g.add_screen(&[0xFFFF_FFFF, 0xFF40_80C0]);
    let mut out = [0u32; 2];
    g.show_screen(&mut out);
    check("gathering: screen colours average as light (black and white to 188, not 128), and a colour stays itself", out == [0xFFBC_BCBC, 0xFF40_80C0], format!("{:08x} {:08x}", out[0], out[1]));
    check("gathering: 64 pictures a part of a pixel aside from each other average to a smooth edge of the right area", (total - area).abs() < area * 0.01 && greys > 30 && asides.iter().all(|a| a.0.abs() <= 0.5 && a.1.abs() <= 0.5) && asides[0] == (0.0, 0.0), (total, area, greys));
}

/// A picture that's refined a little at a time, as the Viewer and the Editor show one.
fn refining() {
    g3d::set_runner(threads, 4);
    let stage = Stage::showcase();
    let tlas = stage.tlas();
    let things = stage.things();
    let scene = Scene::new(&tlas, &things, Sky::day([0.0, 1.0, 0.0], [0.5, 0.75, 0.45]), 4);
    let cam = look([0.6, 2.6, 7.2], [0.0, 0.8, 0.0], 0.7);
    // (A clock that moves a millisecond every time it's asked.)
    let clock = std::cell::Cell::new(0u64);
    let now = || {
        clock.set(clock.get() + 1000);
        clock.get()
    };
    let dev = post::Develop::new(1.0);
    let mut p = g3d::path::Progressive::new();
    let mut out = vec![0u32; 96 * 54];
    let first = p.step(&scene, &cam, (96, 54), 1, 4, &dev, &mut out, (96, 54), &now, 60_000);
    check("refining: a first look at once, before any full sample", first && p.film.samples == 0 && p.shown == 0 && p.unfinished(4) && out.iter().all(|&c| c >> 24 == 0xFF) && out.iter().any(|&c| c & 0xFF_FFFF != out[0] & 0xFF_FFFF), p.film.samples);
    let (mut steps, mut shown) = (0, Vec::new());
    while p.unfinished(4) && steps < 2000 {
        if p.step(&scene, &cam, (96, 54), 1, 4, &dev, &mut out, (96, 54), &now, 60_000) {
            shown.push(p.shown);
        }
        steps += 1;
    }
    check("refining: shown again after 1, 2 and 4 samples, then left alone", shown == [1, 2, 4] && p.film.samples == 4 && steps > 3 && !p.step(&scene, &cam, (96, 54), 1, 4, &dev, &mut out, (96, 54), &now, 60_000), (&shown, steps));
    let again = p.step(&scene, &cam, (96, 54), 2, 4, &dev, &mut out, (96, 54), &now, 60_000);
    check("refining: anything changed starts the picture again", again && p.film.samples == 0 && p.shown == 0 && p.unfinished(4), p.film.samples);
    let mut big = vec![0u32; 192 * 108];
    let stretched = p.step(&scene, &cam, (96, 54), 3, 4, &dev, &mut big, (192, 108), &now, 60_000);
    check("refining: traced smaller than it's shown, it's stretched to fit", stretched && big.iter().all(|&c| c >> 24 == 0xFF) && big[0] == big[1] && big[0] == big[192], ());
    let fit = g3d::path::Progressive::fit;
    check("refining: the size traced at follows the memory there is", fit(1000, 800, 1000 * 800 * 120) == (1000, 800) && fit(1000, 800, 1000 * 800 * 120 / 4) == (500, 400) && fit(1000, 800, 1) == (250, 200), fit(1000, 800, 1000 * 800 * 16));
    // The things turned 3 degrees on a turntable after 64 samples: the first picture shown
    // is the last one moved along with them (where the same surfaces show), much nearer the
    // new view than the quick first look alone.
    let (w, h) = (160, 90);
    let sky = Sky::day([0.0, 1.0, 0.0], [0.5, 0.75, 0.45]);
    let turned = |a: f32| -> Stage {
        let mut s = Stage::showcase();
        for q in s.placed.iter_mut().skip(1) {
            q.1 = Mat4::rotate_y(a).mul(&q.1);
        }
        s
    };
    let (s0, s1, s2) = (turned(0.0), turned(0.05), turned(0.26));
    let (t0, t1, t2) = (s0.tlas(), s1.tlas(), s2.tlas());
    let (th0, th1, th2) = (s0.things(), s1.things(), s2.things());
    let (sc0, sc1, sc2) = (Scene::new(&t0, &th0, sky, 4), Scene::new(&t1, &th1, sky, 4), Scene::new(&t2, &th2, sky, 4));
    let run_to = |p: &mut g3d::path::Progressive, sc: &Scene, key: u64, n: u32, out: &mut Vec<u32>| {
        p.step(sc, &cam, (w, h), key, n, &dev, out, (w, h), &now, 60_000);
        while p.unfinished(n) {
            p.step(sc, &cam, (w, h), key, n, &dev, out, (w, h), &now, 60_000);
        }
    };
    let mut truth = vec![0u32; w * h];
    run_to(&mut g3d::path::Progressive::new(), &sc1, 20, 256, &mut truth);
    let first_after = |reuse: bool, look_after: u64| -> (Vec<u32>, f32) {
        let mut p = g3d::path::Progressive::new();
        p.reproject = reuse;
        let mut out = vec![0u32; w * h];
        run_to(&mut p, &sc0, 10, 64, &mut out);
        p.look = look_after;
        p.step(&sc1, &cam, (w, h), 11, 64, &dev, &mut out, (w, h), &now, 60_000);
        (out, p.reused_share())
    };
    let seen = |a: &[u32]| -> f64 { a.iter().zip(&truth).map(|(x, y)| (0..3).map(|k| ((x >> (8 * k)) & 255).abs_diff((y >> (8 * k)) & 255) as f64).sum::<f64>()).sum::<f64>() / (a.len() * 3 * 255) as f64 };
    let ((moved, share), (fresh, _), (relooked, share2)) = (first_after(true, 0), first_after(false, 0), first_after(true, 1));
    let (em, ef) = (seen(&moved), seen(&fresh));
    println!("      turned 3 degrees: the first look {:.4} off the 256-sample picture reusing the last ({:.0}% of it carried over), {:.4} without", em, share * 100.0, ef);
    check("refining: turned a little, the last picture moved along is the first look, much nearer the new view", share > 0.8 && em * 2.0 < ef, (em, ef, share));
    check("refining: nothing is reused when anything else changed (a colour, a material)", share2 == 0.0 && seen(&relooked) > em, (share2,));
    // Turned 15 degrees: what changed with the turn (highlights, shadows) isn't kept, and the
    // first look is no worse than starting afresh.
    let mut truth2 = vec![0u32; w * h];
    run_to(&mut g3d::path::Progressive::new(), &sc2, 21, 256, &mut truth2);
    let far = |reuse: bool| -> Vec<u32> {
        let mut p = g3d::path::Progressive::new();
        p.reproject = reuse;
        let mut out = vec![0u32; w * h];
        run_to(&mut p, &sc0, 10, 64, &mut out);
        p.step(&sc2, &cam, (w, h), 12, 64, &dev, &mut out, (w, h), &now, 60_000);
        out
    };
    let seen2 = |a: &[u32]| -> f64 { a.iter().zip(&truth2).map(|(x, y)| (0..3).map(|k| ((x >> (8 * k)) & 255).abs_diff((y >> (8 * k)) & 255) as f64).sum::<f64>()).sum::<f64>() / (a.len() * 3 * 255) as f64 };
    let (e2m, e2f) = (seen2(&far(true)), seen2(&far(false)));
    println!("      turned 15 degrees: the first look {:.4} off reusing the last, {:.4} without", e2m, e2f);
    check("refining: turned a long way, reusing is no worse than starting afresh", e2m <= e2f * 1.02, (e2m, e2f));
}

fn picture(path: &str) {
    let (w, h) = (1280, 720);
    let mesh = Mesh::torus(0.7, 0.3, 160, 80);
    for (name, runner) in [("one core", None), ("four threads", Some(threads as fn(usize, &(dyn Fn(usize) + Sync))))] {
        match runner {
            Some(r) => g3d::set_runner(r, 4),
            None => g3d::set_runner(|n, f| (0..n).for_each(f), 1),
        }
        let mut f = Frame::new(w, h);
        let t0 = std::time::Instant::now();
        let mut st = g3d::Stats::default();
        for k in 0..20 {
            f.color.fill(0xFF10_1418);
            f.depth.fill(1.0);
            st = scene(&mesh, w, h, 0.5 + k as f32 * 0.05, &mut f);
        }
        println!("{}x{}, {} triangles ({} drawn), {} pixels lit: {:.1} ms a picture on {}", w, h, st.triangles, st.drawn, f.color.iter().filter(|&&c| c != 0xFF10_1418).count(), t0.elapsed().as_secs_f64() * 50.0, name);
        if runner.is_some() {
            let mut out = format!("P6\n{} {}\n255\n", w, h).into_bytes();
            for p in &f.color {
                out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
            }
            std::fs::write(path, out).unwrap();
        }
    }
}

fn main() {
    rules();
    solids();
    models();
    lines_and_points();
    camera_maths();
    editing();
    ray_tracing();
    materials();
    simplifying();
    path_tracing();
    developing();
    light_and_textures();
    refining();
    g3d::set_runner(|n, f| (0..n).for_each(f), 1);
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some("sampling") {
        // The grain left at 4, 16 and 64 samples, scrambled Sobol against plain random.
        g3d::set_runner(threads, 4);
        for n in [4u32, 16, 64, 256] {
            let (s, w, sq, wq) = sampling_errors(96, 54, n, 2048);
            println!("{} samples: root mean square {:.4} Sobol, {:.4} plain ({:.2} times less); as seen {:.5} Sobol, {:.5} plain ({:.2} times less)", n, s, w, w / s, sq, wq, wq / sq);
        }
        return;
    }
    if args.get(1).map(|s| s.as_str()) == Some("bluenoise") {
        // The grain at 1 to 16 samples with blue noise across pixels against each pixel its
        // own sequence: as it is, after the grain filter, and blurred a little (what the eye
        // does from a step back).
        g3d::set_runner(threads, 4);
        let (w, h) = (128, 72);
        let stage = Stage::showcase();
        let tlas = stage.tlas();
        let things = stage.things();
        let scene = Scene::new(&tlas, &things, Sky::day([0.0, 1.0, 0.0], [0.5, 0.75, 0.45]), 4);
        let cam = Camera { lens: 0.0, focus: 7.5, ..look([0.6, 2.6, 7.2], [0.0, 0.8, 0.0], 0.7) };
        let film_of = |per_pixel: bool, n: u32| -> Film {
            let mut f = Film::new(w, h);
            f.blue = !per_pixel;
            for _ in 0..n {
                f.render(&scene, &cam, h);
            }
            f
        };
        let truth: Vec<[f32; 3]> = { let f = film_of(true, 2048); f.sum.iter().map(|c| c.map(|v| v / 2048.0)).collect() };
        let seen = |img: &[[f32; 3]]| -> f64 {
            let q = |v: f32| v as f64 / (1.0 + v as f64);
            img.iter().zip(&truth).map(|(a, b)| (0..3).map(|k| (q(a[k]) - q(b[k])).abs()).sum::<f64>()).sum::<f64>() / (img.len() * 3) as f64
        };
        let blur = |img: &[[f32; 3]]| -> Vec<[f32; 3]> {
            (0..w * h).map(|i| {
                let (x, y) = ((i % w) as i32, (i / w) as i32);
                let mut s = [0.0f32; 3];
                let mut n = 0.0;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let (xx, yy) = (x + dx, y + dy);
                        if xx >= 0 && yy >= 0 && xx < w as i32 && yy < h as i32 {
                            let c = img[yy as usize * w + xx as usize];
                            s = [s[0] + c[0], s[1] + c[1], s[2] + c[2]];
                            n += 1.0;
                        }
                    }
                }
                s.map(|v| v / n)
            }).collect()
        };
        let tb = blur(&truth);
        let seen_blurred = |img: &[[f32; 3]]| -> f64 {
            let q = |v: f32| v as f64 / (1.0 + v as f64);
            let b = blur(img);
            b.iter().zip(&tb).map(|(a, t)| (0..3).map(|k| (q(a[k]) - q(t[k])).abs()).sum::<f64>()).sum::<f64>() / (b.len() * 3) as f64
        };
        for n in [1u32, 2, 4, 8, 16] {
            let mut row = Vec::new();
            for per_pixel in [false, true] {
                let f = film_of(per_pixel, n);
                let mean: Vec<[f32; 3]> = f.sum.iter().map(|c| c.map(|v| v / n as f32)).collect();
                let mut filtered = mean.clone();
                post::denoise(w, h, &mut filtered, &f.albedo, &f.normal, &f.depth, 1.0 / (n as f32).sqrt());
                row.push((seen(&mean), seen(&filtered), seen_blurred(&mean)));
            }
            let (b, p) = (row[0], row[1]);
            println!("{} sample(s), as seen: {:.5} blue noise, {:.5} each pixel its own ({:.2} times less); after the grain filter {:.5} and {:.5} ({:.2}); blurred a little {:.5} and {:.5} ({:.2})", n, b.0, p.0, p.0 / b.0, b.1, p.1, p.1 / b.1, b.2, p.2, p.2 / b.2);
        }
        return;
    }
    if args.get(1).map(|s| s.as_str()) == Some("denoisebench") {
        // The grain filter alone on a picture of `w` by `h` (a showcase sample), one thread.
        let n = |k: usize, d: usize| args.get(k).and_then(|s| s.parse().ok()).unwrap_or(d);
        let (w, h, reps) = (n(2, 1324), n(3, 779), n(4, 3));
        g3d::set_runner(|n, f| (0..n).for_each(f), 1);
        let stage = Stage::showcase();
        let tlas = stage.tlas();
        let things = stage.things();
        let scene = Scene::new(&tlas, &things, Sky::day([0.0, 1.0, 0.0], [0.5, 0.75, 0.45]), 2);
        let cam = Camera { lens: 0.0, focus: 7.5, ..look([0.6, 2.6, 7.2], [0.0, 0.8, 0.0], 0.7) };
        let mut film = Film::new(w, h);
        film.render(&scene, &cam, h);
        let t = std::time::Instant::now();
        for _ in 0..reps {
            let mut a = film.sum.clone();
            post::denoise(w, h, &mut a, &film.albedo, &film.normal, &film.depth, 1.0);
        }
        let s = t.elapsed().as_secs_f64() / reps as f64;
        println!("{}x{}: {:.1} ms a filter, {:.1} ns a tap", w, h, s * 1000.0, s * 1e9 / (w * h * 125) as f64);
        return;
    }
    if args.get(1).map(|s| s.as_str()) == Some("viewer") {
        let n = |k: usize, d: usize| args.get(k).and_then(|s| s.parse().ok()).unwrap_or(d);
        viewer(n(2, 1324), n(3, 779), n(4, 4));
    } else if args.get(1).map(|s| s.as_str()) == Some("traced") {
        let n = |k: usize, d: usize| args.get(k).and_then(|s| s.parse().ok()).unwrap_or(d);
        traced(&args[2], n(3, 960), n(4, 540), n(5, 64) as u32, args.get(6).is_some_and(|a| a == "plain"));
    } else if let Some(path) = args.get(1) {
        picture(path);
    }
    let (bad, checks) = unsafe { (BAD, CHECKS) };
    println!("{} checks, {} failed", checks, bad);
    std::process::exit(if bad > 0 { 1 } else { 0 });
}
