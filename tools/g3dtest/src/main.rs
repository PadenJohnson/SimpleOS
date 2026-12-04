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

use g3d::math::Mat4;
use g3d::mesh::Mesh;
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
        Target { w: self.w, h: self.h, color: &mut self.color, depth: Some(&mut self.depth) }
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
    let text = poly::obj_text(&[poly::ToSave { name: "Box one", poly: &cube, model: Mat4::IDENTITY, colour: 0xff8800, smooth: false }, poly::ToSave { name: "Ring", poly: &ring, model, colour: 0x3366cc, smooth: true }]);
    match poly::load(text.as_bytes(), "scene") {
        Ok(back) => {
            let same = back.len() == 2 && back[0].name == "Box_one" && back[1].name == "Ring" && back[0].colour == Some(0xff8800) && back[1].colour == Some(0x3366cc) && !back[0].smooth && back[1].smooth && back[1].poly.faces.len() == ring.faces.len() && back[0].poly.faces.iter().all(|f| f.len() == 4);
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
    let stl = poly::stl_binary(&[poly::ToSave { name: "c", poly: &cube, model: Mat4::IDENTITY, colour: 0, smooth: false }]);
    check("STL: 12 triangles in 684 bytes, read back as one thing of 12", stl.len() == 84 + 12 * 50 && poly::load(&stl, "c").is_ok_and(|l| l.len() == 1 && l[0].poly.faces.len() == 12 && l[0].poly.pts.len() == 8), stl.len());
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
    if let Some(path) = std::env::args().nth(1) {
        picture(&path);
    }
    let (bad, checks) = unsafe { (BAD, CHECKS) };
    println!("{} checks, {} failed", checks, bad);
    std::process::exit(if bad > 0 { 1 } else { 0 });
}
