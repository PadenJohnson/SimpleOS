//! 3D Viewer: turn a solid thing round and look at it. Three solids are built in (a cube, a
//! ball and a ring); models in Solon storage are listed beside them: STL files, the kind 3D
//! printers take, and Wavefront OBJ files.
//!
//! It is also the first thing drawn with Solon's 3D graphics core (`g3d`): every picture
//! here goes through its vertex stage, clipping, rasterizer, depth test and fragment stage,
//! spread over the processor's cores. The line under the picture says how long that took.
//!
//! **Ray traced** shows the same model the other way `g3d` draws: standing on a floor under
//! a sky with a sun, as plastic, metal, glass or something matt, by following light's paths
//! (`g3d::path`). A quick small picture comes first, its grain filtered out; then the full
//! one is refined a few rows at a time for as long as nothing is touched, so the window
//! stays usable, and shown again whenever it has got clearly better.

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use crate::fs::DirEntry;
use crate::g3d::math::{self, Mat4};
use crate::g3d::mesh::Mesh;
use crate::g3d::path::{Camera, Progressive, Scene, Thing};
use crate::g3d::pbr::{self, Material, Sky};
use crate::g3d::rt::{self, Blas, Instance, Tlas};
use crate::g3d::{self, post, Address, Cull, Filter, Lit, Pipeline, Sampler, Target, Texture, Viewport};
use crate::gfx::{rgb, text_width, Canvas, Rect, Size};
use crate::interrupts::HZ;
use crate::library::Storage;
use crate::usb::Usb;

const LIST_W: i32 = 250;
const ROW_H: i32 = 38;
const BAR_H: i32 = 54;
const SOLIDS: [&str; 3] = ["Cube", "Ball", "Ring"];
const COLOURS: [(u8, u8, u8); 6] = [(232, 140, 50), (210, 70, 70), (70, 150, 230), (90, 190, 110), (200, 200, 210), (250, 205, 70)];
/// Models bigger than this aren't opened (they'd take minutes to read from a slow stick).
const MAX_FILE: u64 = 96 * 1024 * 1024;
/// What the model can be made of when it's ray traced.
const MATERIALS: [&str; 4] = ["Plastic", "Metal", "Glass", "Matt"];
/// The ray traced picture is left alone after this many samples.
const SAMPLES: u32 = 256;
/// About this long (µs) is spent tracing each time the window is drawn.
const SLICE_US: u64 = 60_000;
const FOVY: f32 = 0.7;
/// A still model's picture is drawn this many times, a part of a pixel aside each time, and
/// the average shown: its edges come out smooth.
const SMOOTH: u32 = 16;
const SUN: math::V3 = [0.45, 0.7, 0.55];
/// Models with more triangles than this get a lighter copy for turning, in this many.
const LIGHT_OVER: usize = 100_000;
const LIGHT_TRIANGLES: usize = 50_000;

/// What ray tracing the model needs, kept while it's shown.
struct Traced {
    /// The model's triangles under their tree of boxes, and the floor's.
    blas: Arc<Blas>,
    floor: Mesh,
    floor_blas: Arc<Blas>,
    /// How far under the model's middle the floor is (the model one unit in radius).
    floor_y: f32,
    picture: Progressive,
}

pub struct Viewer3d {
    mesh: Mesh,
    /// A big model's lighter copy (`Mesh::simplified`), drawn while it turns or is dragged
    /// round; the whole of it is drawn when it stands still.
    light: Option<Mesh>,
    middle: math::V3,
    radius: f32,
    /// Model files found in Solon storage: the folder each is in, and the file.
    files: Vec<(DirEntry, DirEntry)>,
    /// Which is shown: 0 to 2 the solids, from 3 the files.
    chosen: usize,
    /// How the model is turned (radians), and how near the eye is (1: it just fits).
    yaw: f32,
    pitch: f32,
    zoom: f32,
    turning: bool,
    checkered: bool,
    colour: usize,
    /// The pointer's place while the model is being turned by hand.
    drag: Option<(i32, i32)>,
    scroll: i32,
    frame: Canvas,
    depth: Vec<f32>,
    checks: Texture,
    /// The last picture: time taken (µs) and triangles left after culling.
    took_us: u64,
    drawn: u32,
    next_turn: u64,
    /// Pictures drawn of this model so far.
    pictures: u32,
    trouble: Option<String>,
    /// Edit was pressed (the desktop opens the 3D Editor with this model).
    want_edit: bool,
    /// Shown by ray tracing, as which material.
    traced: bool,
    material: usize,
    rt: Option<Traced>,
    /// Pictures of the still model being averaged, and what they're of.
    gather: post::Gather,
    gather_key: u64,
    /// The render engine's things, once it has drawn a model here.
    chip: Option<Chip>,
}

/// What the graphics chip's render engine draws a model with (`intelrender`): the picture
/// it draws into and its depth buffer, the model's colour as a picture (one pixel, or the
/// checks in that colour), a ramp of brightness and a white pixel (for the highlights).
struct Chip {
    w: usize,
    h: usize,
    target: crate::intelgt::Mem,
    depth: crate::intelrender::Depth,
    colour: crate::intelgt::Mem,
    colour_of: (usize, bool),
    ramp: crate::intelgt::Mem,
    white: crate::intelgt::Mem,
    /// Each corner as the engine takes it, for the picture and for the highlights.
    corners: Vec<f32>,
    shine: Vec<f32>,
    told: bool,
}

/// What the light at a corner is worked out from (the `Lit` shader's numbers).
#[derive(Clone, Copy)]
struct LitBy {
    mvp: Mat4,
    model: Mat4,
    normals: Mat4,
    light: math::V3,
    eye: math::V3,
    ambient: f32,
    shine: f32,
}

/// A raw pointer that may be shared between cores (each writes its own corners).
#[derive(Clone, Copy)]
struct Corners(*mut f32);
unsafe impl Send for Corners {}
unsafe impl Sync for Corners {}

pub fn is_model(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    !n.starts_with('.') && (n.ends_with(".stl") || n.ends_with(".obj"))
}

impl Viewer3d {
    pub fn new() -> Self {
        // A board of light and dark squares, to show a texture wrapped on a solid.
        let mut px = vec![0u32; 64 * 64];
        for y in 0..64 {
            for x in 0..64 {
                px[y * 64 + x] = if (x / 8 + y / 8) % 2 == 0 { 0xFFFF_FFFF } else { 0xFF8A_8F99 };
            }
        }
        let mesh = Mesh::torus(0.7, 0.3, 96, 48);
        let (middle, radius) = mesh.bounds();
        Viewer3d { mesh, light: None, middle, radius, files: Vec::new(), chosen: 2, yaw: 0.6, pitch: 0.5, zoom: 1.0, turning: true, checkered: false, colour: 0, drag: None, scroll: 0, frame: Canvas::new(1, 1), depth: Vec::new(), checks: Texture::new(64, 64, px).with_mips(), took_us: 0, drawn: 0, next_turn: 0, pictures: 0, trouble: None, want_edit: false, traced: false, material: 0, rt: None, gather: post::Gather::new(1, 1), gather_key: 0, chip: None }
    }

    /// The window was opened: look for models again.
    pub fn opened(&mut self, storage: &mut Storage, usb: &mut Usb) {
        self.files = if storage.library.is_some() { storage.all_files(usb, &|n| is_model(n)) } else { Vec::new() };
        self.files.sort_by(|a, b| crate::fs::natural_cmp(&a.1.name, &b.1.name));
        if self.chosen >= 3 + self.files.len() {
            self.choose(2, storage, usb);
        }
    }

    fn choose(&mut self, which: usize, storage: &mut Storage, usb: &mut Usb) {
        self.trouble = None;
        let mesh = match which {
            0 => Ok(Mesh::cube()),
            1 => Ok(Mesh::sphere(48, 96)),
            2 => Ok(Mesh::torus(0.7, 0.3, 96, 48)),
            k => match self.files.get(k - 3) {
                Some((_, f)) if f.size > MAX_FILE => Err(String::from("is too big to open here")),
                Some((_, f)) => storage.read_file(usb, f).map_err(|_| String::from("couldn't be read")).and_then(|d| Mesh::load(&d)),
                None => return,
            },
        };
        match mesh {
            Ok(m) => {
                kprintln!("3d: showing {} ({} triangles)", self.name_of(which), m.triangles());
                (self.middle, self.radius) = m.bounds();
                // A big model turns smoothly as a copy in fewer triangles, the shape kept.
                self.light = (m.triangles() > LIGHT_OVER).then(|| {
                    let t = crate::cpu::now_us();
                    let l = m.simplified(LIGHT_TRIANGLES);
                    kprintln!("3d: a copy in {} triangles for turning, made in {} ms", l.triangles(), (crate::cpu::now_us() - t) / 1000);
                    l
                });
                self.mesh = m;
                self.rt = None;
                self.fresh();
                self.chosen = which;
                self.zoom = 1.0;
                self.pictures = 0;
            }
            Err(e) => {
                let msg = format!("\"{}\": {}", self.name_of(which), e);
                kprintln!("3d: {}", msg);
                self.trouble = Some(msg);
            }
        }
    }

    fn name_of(&self, which: usize) -> String {
        match which {
            0..=2 => String::from(SOLIDS[which]),
            k => self.files.get(k - 3).map(|f| f.1.name.clone()).unwrap_or_default(),
        }
    }

    /// The window was closed: what the pictures were made from is given back.
    pub fn closed(&mut self) {
        self.rt = None;
        self.fresh();
    }

    /// The picture in the frame is no longer what should be there: start it again.
    fn fresh(&mut self) {
        self.gather = post::Gather::new(1, 1);
        self.gather_key = 0;
    }

    /// A ray traced picture is still getting finer (the computer shouldn't go to sleep on it).
    pub fn refining(&self) -> bool {
        self.traced && !self.turning && self.rt.as_ref().is_none_or(|t| t.picture.unfinished(SAMPLES))
    }

    /// Turning by itself: a step about thirty times a second while it's in view.
    pub fn tick(&mut self, now: u64, visible: bool) -> bool {
        if !visible {
            return false;
        }
        // A ray traced picture goes on being refined while it's left alone.
        if self.refining() {
            return true;
        }
        // A still model's edges are smoothed over the next few pictures.
        if !self.traced && !self.turning && self.drag.is_none() && self.gather.count < SMOOTH {
            return true;
        }
        if !self.turning || self.drag.is_some() || now < self.next_turn {
            return false;
        }
        // At most thirty pictures a second, and never more than half the time spent drawing
        // (a big model on a slow computer turns in fewer steps, at the same speed).
        let step = (HZ / 30).max(self.took_us * 2 * HZ / 1_000_000).clamp(1, HZ);
        self.next_turn = now + step;
        self.yaw += 0.6 * step as f32 / HZ as f32;
        true
    }

    fn view_rect(r: Rect) -> Rect {
        Rect::new(r.x + LIST_W, r.y, (r.w - LIST_W).max(1), (r.h - BAR_H).max(1))
    }

    /// The bar's buttons: turning, checkered, Edit, ray traced, the material; then the colours.
    fn buttons(r: Rect) -> ([Rect; 5], [Rect; 6]) {
        let y = r.y + r.h - BAR_H + 9;
        let x = r.x + LIST_W + 14;
        // (All of it narrower in a window too narrow for it.)
        let room = (r.w - LIST_W - 28).max(1);
        let s = |v: i32| if room >= 752 { v } else { v * room / 752 };
        let toggles = [Rect::new(x, y, s(70), 36), Rect::new(x + s(78), y, s(112), 36), Rect::new(x + s(198), y, s(62), 36), Rect::new(x + s(276), y, s(116), 36), Rect::new(x + s(400), y, s(96), 36)];
        let d = s(32).max(16);
        let colours = core::array::from_fn(|k| Rect::new(x + s(512) + k as i32 * s(40), y + 2 + (32 - d) / 2, d, d));
        (toggles, colours)
    }

    /// Edit was pressed: what to hand to the 3D Editor.
    pub fn take_edit(&mut self) -> Option<crate::editor3d::FromViewer> {
        if !core::mem::take(&mut self.want_edit) {
            return None;
        }
        Some(match self.chosen {
            k @ 0..=2 => crate::editor3d::FromViewer::Solid(k),
            k => {
                let (d, f) = self.files.get(k - 3)?.clone();
                crate::editor3d::FromViewer::File(d, f)
            }
        })
    }

    /// The material ray tracing shows the model as.
    fn material(&self) -> Material {
        let (cr, cg, cb) = COLOURS[self.colour];
        let base = pbr::from_srgb((cr as u32) << 16 | (cg as u32) << 8 | cb as u32);
        let m = Material { base, metallic: 0.0, roughness: 0.35, emission: [0.0; 3], transmission: 0.0, ior: 1.5 };
        match self.material {
            1 => Material { metallic: 1.0, roughness: 0.22, ..m },
            // (Glass keeps a tint of the colour.)
            2 => Material { base: base.map(|c| 0.55 + 0.45 * c), roughness: 0.0, transmission: 1.0, ..m },
            3 => Material { roughness: 1.0, ..m },
            _ => m,
        }
    }

    /// The model by ray tracing: a quick small picture when anything has changed, then a
    /// slice more of the full one each time.
    fn render_traced(&mut self, w: usize, h: usize) {
        if self.frame.w != w || self.frame.h != h {
            self.frame = Canvas::new(w, h);
        }
        let t0 = crate::cpu::now_us();
        // As big as memory allows.
        let (heap, used) = crate::memory::heap_use();
        let size = Progressive::fit(w, h, heap.saturating_sub(used) / 3);
        let material = self.material();
        let Viewer3d { mesh, rt, checks, frame, middle, radius, .. } = self;
        let rt = rt.get_or_insert_with(|| {
            let t = crate::cpu::now_us();
            let positions: Vec<math::V3> = mesh.vertices.iter().map(|v| v.pos).collect();
            let blas = Arc::new(Blas::build(&positions, &mesh.indices));
            kprintln!("3d: ray tracing: {} triangles sorted into their tree of boxes in {} ms", blas.triangles(), (crate::cpu::now_us() - t) / 1000);
            let low = positions.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
            let v = |x: f32, z: f32| crate::g3d::mesh::Vertex { pos: [x, 0.0, z], normal: [0.0, 1.0, 0.0], uv: [x * 0.25, z * 0.25] };
            let floor = Mesh { vertices: vec![v(-60.0, -60.0), v(-60.0, 60.0), v(60.0, 60.0), v(60.0, -60.0)], indices: vec![0, 1, 2, 0, 2, 3] };
            let floor_blas = Arc::new(Blas::build(&floor.vertices.iter().map(|v| v.pos).collect::<Vec<_>>(), &floor.indices));
            Traced { blas, floor, floor_blas, floor_y: (low - middle[1]) / *radius - 0.002, picture: Progressive::new() }
        });
        let key = [self.yaw.to_bits(), self.pitch.to_bits(), self.zoom.to_bits(), self.colour as u32, self.material as u32, self.checkered as u32, self.chosen as u32].iter().fold(0xCBF2_9CE4_8422_2325u64, |k, v| (k ^ *v as u64).wrapping_mul(0x100_0000_01B3));
        // The same view as the rasterizer's: its camera looks along -z at a model tipped by
        // `pitch`; here the model and its floor stay level and the camera goes up instead.
        let dist = 1.12 / libm::sinf(FOVY / 2.0) / self.zoom * if w < h { h as f32 / w as f32 } else { 1.0 };
        let (sp, cp) = (libm::sinf(self.pitch), libm::cosf(self.pitch));
        let cam = Camera { eye: [0.0, dist * sp, dist * cp], right: [1.0, 0.0, 0.0], up: [0.0, cp, -sp], back: [0.0, sp, cp], tan_half: libm::tanf(FOVY / 2.0), ortho: None, lens: 0.0, focus: dist };
        let model = Mat4::rotate_y(self.yaw).mul(&Mat4::scale([1.0 / *radius; 3])).mul(&Mat4::translate(math::scale(*middle, -1.0)));
        let mut instances = vec![Instance { blas: rt.blas.clone(), transform: model, custom: 0, mask: 0xFF }];
        // (Seen from underneath there's no floor in the way.)
        if cam.eye[1] > rt.floor_y + 0.02 {
            instances.push(Instance { blas: rt.floor_blas.clone(), transform: Mat4::translate([0.0, rt.floor_y, 0.0]), custom: 1, mask: 0xFF });
        }
        let tlas = Tlas::build(&instances);
        let things = [
            Thing { mesh, material, normals: rt::normal_matrix(&model), texture: self.checkered.then_some((&*checks, Sampler::new(Filter::Linear, Address::Repeat))) },
            Thing { mesh: &rt.floor, material: Material { roughness: 0.55, ..Material::matt([0.3, 0.3, 0.32]) }, normals: Mat4::IDENTITY, texture: None },
        ];
        let scene = Scene::new(&tlas, &things, Sky::day([0.0, 1.0, 0.0], SUN), if self.material == 2 { 8 } else { 5 });
        // Turning or dragged round, the last picture moves along with the model (only a
        // change of colour, material or model starts it from nothing).
        rt.picture.reproject = true;
        rt.picture.look = [self.colour as u32, self.material as u32, self.checkered as u32, self.chosen as u32].iter().fold(0xCBF2_9CE4_8422_2325u64, |k, v| (k ^ *v as u64).wrapping_mul(0x100_0000_01B3));
        let before = rt.picture.shown;
        rt.picture.step(&scene, &cam, size, key, SAMPLES, &post::Develop::new(0.8), &mut frame.px, (w, h), &crate::cpu::now_us, SLICE_US);
        self.took_us = crate::cpu::now_us() - t0;
        self.pictures += 1;
        // For the log, the first time: how much of the last picture moved along.
        static REUSED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
        let share = rt.picture.reused_share();
        if share > 0.0 && !REUSED.swap(true, core::sync::atomic::Ordering::Relaxed) {
            kprintln!("3d: ray traced and turned: {}% of the last picture moved along with it", (share * 100.0) as u32);
        }
        // For the log, once a picture: how fast rays are traced here.
        if before < 4 && rt.picture.shown == 4 {
            let p = &rt.picture;
            kprintln!("3d: ray traced {}x{}: 4 samples, {} rays in {} ms of tracing ({}) and {} ms taking the grain out, on {} core(s)", size.0, size.1, p.rays(), p.trace_us / 1000, p.speed(), p.filter_us / 1000, crate::smp::threads());
        }
    }

    /// Draw the model into the frame (made the view's size).
    fn render(&mut self, w: usize, h: usize) {
        if self.traced {
            return self.render_traced(w, h);
        }
        if self.frame.w != w || self.frame.h != h || self.depth.len() != w * h {
            self.frame = Canvas::new(w, h);
            self.depth = vec![1.0; w * h];
        }
        // The same picture as last time: one more of it, a part of a pixel aside, for the
        // average (or nothing, once there are enough).
        // (The lighter copy's picture isn't averaged with the whole model's.)
        let light = self.light.is_some() && (self.turning || self.drag.is_some());
        let key = [self.yaw.to_bits(), self.pitch.to_bits(), self.zoom.to_bits(), self.colour as u32, self.checkered as u32, self.chosen as u32, w as u32, h as u32, light as u32].iter().fold(0xCBF2_9CE4_8422_2325u64, |k, v| (k ^ *v as u64).wrapping_mul(0x100_0000_01B3));
        if key != self.gather_key || self.gather.w != w || self.gather.h != h {
            self.gather_key = key;
            if self.gather.w != w || self.gather.h != h {
                self.gather = post::Gather::new(w, h);
            }
            self.gather.clear();
        } else if self.gather.count >= SMOOTH {
            return;
        }
        let aside = self.gather.aside();
        let t0 = crate::cpu::now_us();
        // A dark backdrop, a little lighter towards the bottom.
        for y in 0..h {
            let k = (y * 22 / h.max(1)) as u8;
            self.frame.px[y * w..(y + 1) * w].fill(rgb(20 + k, 24 + k, 32 + k));
        }
        self.depth.fill(1.0);
        let fovy = FOVY;
        // Far enough back that the ball around the model fits.
        let dist = 1.12 / libm::sinf(fovy / 2.0) / self.zoom * if w < h { h as f32 / w as f32 } else { 1.0 };
        let eye = [0.0, 0.0, dist];
        let model = Mat4::rotate_x(self.pitch).mul(&Mat4::rotate_y(self.yaw)).mul(&Mat4::scale([1.0 / self.radius; 3])).mul(&Mat4::translate(math::scale(self.middle, -1.0)));
        let view = Mat4::look_at(eye, [0.0; 3], [0.0, 1.0, 0.0]);
        let proj = Mat4::perspective(fovy, w as f32 / h as f32, (dist - 1.05).max(0.05), dist + 1.5);
        // The graphics chip's render engine draws the triangles where it can (Intel Ivy
        // Bridge, once it passed its test): the light worked out here at each corner, the
        // filling in, the hidden surfaces and the picture's colours by the chip.
        if crate::intelgt::can(crate::intelgt::Can::Triangles) {
            let whole = !(self.light.is_some() && (self.turning || self.drag.is_some()));
            let by = LitBy { mvp: proj.mul(&view).mul(&model), model, normals: model, light: math::normalize(SUN), eye, ambient: 0.22, shine: 0.45 };
            if self.render_chip(w, h, by, aside, whole) {
                self.took_us = crate::cpu::now_us() - t0;
                self.gather.add_screen(&self.frame.px);
                if self.gather.count > 1 {
                    self.gather.show_screen(&mut self.frame.px);
                }
                self.pictures += 1;
                if self.pictures == 3 {
                    kprintln!("3d: {} triangles at {}x{}: {}.{} ms a picture, drawn by the graphics chip's render engine", self.drawn, w, h, self.took_us / 1000, self.took_us % 1000 / 100);
                }
                return;
            }
        }
        let mut target = Target::new(w, h, &mut self.frame.px, Some(&mut self.depth));
        let vp = Viewport { x: aside.0, y: aside.1, ..Viewport::whole(&target) };
        let (cr, cg, cb) = COLOURS[self.colour];
        let shader = Lit {
            mvp: proj.mul(&view).mul(&model),
            model,
            normals: model,
            light: math::normalize(SUN),
            eye,
            colour: [cr as f32 / 255.0, cg as f32 / 255.0, cb as f32 / 255.0],
            texture: self.checkered.then_some((&self.checks, Sampler::new(Filter::Linear, Address::Repeat))),
            ambient: 0.22,
            shine: 0.45,
        };
        // Model files don't all wind their triangles one way: both sides are drawn (the
        // shader lights whichever faces the eye).
        let pipe = Pipeline { cull: if self.chosen < 3 { Cull::Back } else { Cull::None }, ..Pipeline::SOLID };
        // (Moving: the lighter copy, if there is one.)
        let mesh = match &self.light {
            Some(l) if self.turning || self.drag.is_some() => l,
            _ => &self.mesh,
        };
        let stats = g3d::draw(&mut target, &vp, &pipe, &shader, &mesh.vertices, Some(&mesh.indices));
        self.drawn = stats.drawn;
        self.took_us = crate::cpu::now_us() - t0;
        self.gather.add_screen(&self.frame.px);
        if self.gather.count > 1 {
            self.gather.show_screen(&mut self.frame.px);
        }
        // For the log, once a model: how long a picture takes here (the third, when
        // everything has been drawn before).
        self.pictures += 1;
        if self.pictures == 3 {
            kprintln!("3d: {} triangles ({} in view) at {}x{}: {}.{} ms a picture on {} core(s)", stats.triangles, stats.drawn, w, h, self.took_us / 1000, self.took_us % 1000 / 100, crate::smp::threads());
        }
    }

    /// The model drawn by the render engine into `frame` (over the backdrop already there).
    /// False if it can't be this time (the engine stopped, a corner behind the eye or far
    /// off the picture, no memory): the caller draws it as before.
    fn render_chip(&mut self, w: usize, h: usize, shader: LitBy, aside: (f32, f32), whole: bool) -> bool {
        use crate::intelgt::Mem;
        use crate::intelrender::{self as ir, Blend, Depth, DepthUse, Format, Surf};
        if w < 8 || h < 8 || w > 8192 || h > 8192 {
            return false;
        }
        if self.chip.as_ref().is_none_or(|c| c.w != w || c.h != h) {
            let (Some(target), Some(depth), Some(colour), Some(mut ramp), Some(mut white)) = (Mem::new(w * h * 4), Depth::new(w as u32, h as u32), Mem::new(64 * 64 * 4), Mem::new(256), Mem::new(4096)) else { return false };
            for (i, b) in ramp.bytes_mut()[..256].iter_mut().enumerate() {
                *b = i as u8;
            }
            white.words_mut()[0] = 0xFFFF_FFFF;
            self.chip = Some(Chip { w, h, target, depth, colour, colour_of: (usize::MAX, false), ramp, white, corners: Vec::new(), shine: Vec::new(), told: false });
        }
        let Viewer3d { chip, mesh, light, checks, frame, colour, checkered, drawn, .. } = self;
        let mesh: &Mesh = match light {
            Some(l) if !whole => l,
            _ => mesh,
        };
        let ch = chip.as_mut().unwrap();
        // The colour's picture: one pixel of it, or the checks in it.
        if ch.colour_of != (*colour, *checkered) {
            ch.colour_of = (*colour, *checkered);
            let (cr, cg, cb) = COLOURS[*colour];
            let tint = |p: u32| 0xFF00_0000 | (((p >> 16) & 255) * cr as u32 / 255) << 16 | (((p >> 8) & 255) * cg as u32 / 255) << 8 | (p & 255) * cb as u32 / 255;
            if *checkered {
                for (d, s) in ch.colour.words_mut().iter_mut().zip(&checks.px) {
                    *d = tint(*s);
                }
            } else {
                ch.colour.words_mut()[0] = tint(0xFFFF_FFFF);
            }
        }
        // Every corner: its place on the screen, its depth, the picture's coordinates and the
        // light there (towards whichever side faces the eye), on all the cores.
        let n = mesh.vertices.len();
        ch.corners.resize(n * 9, 0.0);
        ch.shine.resize(n * 9, 0.0);
        let (out, glint) = (Corners(ch.corners.as_mut_ptr()), Corners(ch.shine.as_mut_ptr()));
        let bad = core::sync::atomic::AtomicBool::new(false);
        let parts = (crate::smp::threads() * 2).clamp(1, n.div_ceil(4096).max(1));
        let per = n.div_ceil(parts);
        let (fw, fh) = (w as f32, h as f32);
        let vertices = &mesh.vertices;
        crate::smp::run(parts, &|part| {
            let (out, glint) = (out, glint);
            for i in part * per..((part + 1) * per).min(n) {
                let v = &vertices[i];
                let p = shader.mvp.transform([v.pos[0], v.pos[1], v.pos[2], 1.0]);
                if !(p[3] > 1.0e-4) {
                    bad.store(true, core::sync::atomic::Ordering::Relaxed);
                    continue;
                }
                let q = 1.0 / p[3];
                let (x, y, z) = (aside.0 + (p[0] * q + 1.0) * 0.5 * fw, aside.1 + (p[1] * q + 1.0) * 0.5 * fh, (p[2] * q).clamp(0.0, 1.0));
                if !(x.abs() < 6000.0 && y.abs() < 6000.0) {
                    bad.store(true, core::sync::atomic::Ordering::Relaxed);
                    continue;
                }
                let place = shader.model.point(v.pos);
                let view = math::normalize(math::sub(shader.eye, place));
                let mut nrm = math::normalize(shader.normals.direction(v.normal));
                if math::dot(nrm, view) < 0.0 {
                    nrm = math::scale(nrm, -1.0);
                }
                let diffuse = math::dot(nrm, shader.light).max(0.0);
                let lit = shader.ambient + (1.0 - shader.ambient) * diffuse;
                let mut s = 0.0;
                if shader.shine > 0.0 && diffuse > 0.0 {
                    s = math::dot(nrm, math::normalize(math::add(view, shader.light))).max(0.0);
                    for _ in 0..5 {
                        s *= s;
                    }
                    s *= shader.shine;
                }
                let base = [x, y, z, v.uv[0] * q, v.uv[1] * q, q];
                // SAFETY: each corner's nine numbers are written by one core only.
                unsafe {
                    let (a, b) = (out.0.add(i * 9), glint.0.add(i * 9));
                    for k in 0..6 {
                        *a.add(k) = base[k];
                        *b.add(k) = base[k];
                    }
                    *a.add(6) = lit.min(1.0) * q;
                    *a.add(7) = 0.5 * q;
                    *a.add(8) = q;
                    *b.add(6) = s.min(1.0) * q;
                    *b.add(7) = 0.5 * q;
                    *b.add(8) = q;
                }
            }
        });
        if bad.load(core::sync::atomic::Ordering::Relaxed) {
            return false;
        }
        // The backdrop (already in `frame`) under it, everything as far away as can be.
        ch.target.words_mut()[..w * h].copy_from_slice(&frame.px[..w * h]);
        ch.depth.clear();
        let to = Surf { gtt: ch.target.gtt(), w: w as u32, h: h as u32, pitch: (w * 4) as u32, format: Format::Bgra };
        let colour_s = if *checkered { Surf { gtt: ch.colour.gtt(), w: 64, h: 64, pitch: 256, format: Format::Bgra } } else { Surf { gtt: ch.colour.gtt(), w: 1, h: 1, pitch: 4, format: Format::Bgra } };
        let ramp = Surf { gtt: ch.ramp.gtt(), w: 256, h: 1, pitch: 256, format: Format::A8 };
        let white = Surf { gtt: ch.white.gtt(), w: 1, h: 1, pitch: 4, format: Format::Bgra };
        // The picture times the light; then the highlights added where the same surface is.
        let Some(_) = ir::triangles(&to, (&ch.depth, DepthUse::Less), &colour_s, Some(&ramp), &ch.corners, Some(&mesh.indices), ir::Filter::LinearRepeat, Blend::Copy) else { return false };
        let last = if shader.shine > 0.0 { ir::triangles(&to, (&ch.depth, DepthUse::Equal), &white, Some(&ramp), &ch.shine, Some(&mesh.indices), ir::Filter::Linear, Blend::Add) } else { Some(0) };
        let Some(job) = last else { return false };
        if !ir::wait(job) {
            return false;
        }
        for (d, s) in frame.px[..w * h].iter_mut().zip(ch.target.words()) {
            *d = *s | 0xFF00_0000;
        }
        *drawn = mesh.triangles() as u32;
        if !ch.told {
            ch.told = true;
            kprintln!("3d: the graphics chip's render engine draws this model ({} triangles, {} corners)", mesh.triangles(), n);
        }
        true
    }

    pub fn draw(&mut self, c: &mut Canvas, r: Rect) {
        const PANEL: u32 = rgb(246, 247, 250);
        const INK: u32 = rgb(28, 32, 42);
        const DIM: u32 = rgb(104, 110, 124);
        const PICK: u32 = rgb(214, 228, 255);
        // The list.
        c.fill_rect(r.x, r.y, LIST_W, r.h, PANEL);
        c.fill_rect(r.x + LIST_W - 1, r.y, 1, r.h, rgb(222, 225, 232));
        let mut y = r.y + 14 - self.scroll;
        let row = |c: &mut Canvas, y: i32, label: &str, picked: bool| {
            if picked {
                c.round_rect(r.x + 8, y, LIST_W - 17, ROW_H - 4, 8, PICK);
            }
            c.text(r.x + 20, y + 8, &crate::photos::ellipsize(label, LIST_W - 44, Size::Small, false), Size::Small, picked, INK);
        };
        c.text(r.x + 20, y, "Solids", Size::Small, true, DIM);
        y += 28;
        for (k, name) in SOLIDS.iter().enumerate() {
            row(c, y, name, self.chosen == k);
            y += ROW_H;
        }
        y += 12;
        c.text(r.x + 20, y, "Your models", Size::Small, true, DIM);
        y += 28;
        if self.files.is_empty() {
            for line in ["Models in Solon storage", "show here: STL files (for", "3D printers) and OBJ files."] {
                c.text(r.x + 20, y, line, Size::Small, false, DIM);
                y += 22;
            }
        }
        for k in 0..self.files.len() {
            if y > r.y - ROW_H && y < r.y + r.h {
                let name = self.files[k].1.name.clone();
                row(c, y, &name, self.chosen == k + 3);
            }
            y += ROW_H;
        }
        // The picture.
        let v = Self::view_rect(r);
        self.render(v.w as usize, v.h as usize);
        c.blit(&self.frame, v.x, v.y);
        if let Some(t) = &self.trouble {
            let tw = text_width(t, Size::Small, false);
            c.round_rect_alpha(v.x + (v.w - tw) / 2 - 16, v.y + 18, tw + 32, 36, 10, rgb(60, 20, 20), 220);
            c.text(v.x + (v.w - tw) / 2, v.y + 26, t, Size::Small, false, rgb(255, 225, 220));
        }
        // The bar under it.
        c.fill_rect(v.x, r.y + r.h - BAR_H, v.w, BAR_H, PANEL);
        let (toggles, colours) = Self::buttons(r);
        for (b, label, on) in [(toggles[0], "Turn", self.turning), (toggles[1], "Checkered", self.checkered), (toggles[2], "Edit", false), (toggles[3], "Ray traced", self.traced), (toggles[4], MATERIALS[self.material], false)] {
            // (What it's made of only shows when it's ray traced.)
            if b.x == toggles[4].x && !self.traced {
                continue;
            }
            c.round_rect(b.x, b.y, b.w, b.h, 10, if on { rgb(52, 120, 246) } else { rgb(226, 229, 236) });
            let tw = text_width(label, Size::Small, on);
            c.text(b.x + (b.w - tw) / 2, b.y + 9, label, Size::Small, on, if on { rgb(255, 255, 255) } else { INK });
        }
        for (k, b) in colours.iter().enumerate() {
            let (cr, cg, cb) = COLOURS[k];
            if k == self.colour {
                c.round_rect(b.x - 3, b.y - 3, b.w + 6, b.h + 6, b.w / 2 + 3, rgb(52, 120, 246));
                c.round_rect(b.x - 1, b.y - 1, b.w + 2, b.h + 2, b.w / 2 + 1, PANEL);
            }
            c.round_rect(b.x, b.y, b.w, b.h, b.w / 2, rgb(cr, cg, cb));
        }
        let cores = crate::smp::threads();
        let (info, short) = match (&self.rt, self.traced) {
            (Some(t), true) => (format!("Ray traced: {}  \u{b7}  {} on {} core{}", t.picture.progress(), t.picture.speed(), cores, if cores == 1 { "" } else { "s" }), t.picture.progress()),
            _ => (
                match &self.light {
                    Some(l) if self.turning || self.drag.is_some() => format!("{} triangles ({} while it moves), {} in view  \u{b7}  {}.{} ms a picture on {} core{}", self.mesh.triangles(), l.triangles(), self.drawn, self.took_us / 1000, self.took_us % 1000 / 100, cores, if cores == 1 { "" } else { "s" }),
                    _ => format!("{} triangles, {} in view  \u{b7}  {}.{} ms a picture on {} core{}", self.mesh.triangles(), self.drawn, self.took_us / 1000, self.took_us % 1000 / 100, cores, if cores == 1 { "" } else { "s" }),
                },
                // (As much of it as there's room for.)
                format!("{}.{} ms a picture", self.took_us / 1000, self.took_us % 1000 / 100),
            ),
        };
        let left = colours[5].x + 50;
        let mut written = false;
        for text in [&info, &short] {
            let tw = text_width(text, Size::Small, false);
            if v.x + v.w - tw - 16 >= left {
                c.text(v.x + v.w - tw - 16, r.y + r.h - BAR_H + 18, text, Size::Small, false, DIM);
                written = true;
                break;
            }
        }
        // No room beside the buttons: over the picture's corner instead.
        if !written && self.trouble.is_none() {
            let text = crate::photos::ellipsize(&info, v.w - 48, Size::Small, false);
            let tw = text_width(&text, Size::Small, false);
            c.round_rect_alpha(v.x + 10, v.y + 10, tw + 24, 30, 9, rgb(16, 18, 24), 150);
            c.text(v.x + 22, v.y + 15, &text, Size::Small, false, rgb(236, 238, 244));
        }
    }

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect, storage: &mut Storage, usb: &mut Usb) -> bool {
        let inside = |b: &Rect| x >= b.x && x < b.x + b.w && y >= b.y && y < b.y + b.h;
        if x < r.x + LIST_W {
            // Rows, as `draw` lays them out.
            let top = r.y + 14 - self.scroll + 28;
            let files_top = top + 3 * ROW_H + 12 + 28;
            let which = if y >= top && y < top + 3 * ROW_H {
                Some(((y - top) / ROW_H) as usize)
            } else if y >= files_top && ((y - files_top) / ROW_H) < self.files.len() as i32 {
                Some(3 + ((y - files_top) / ROW_H) as usize)
            } else {
                None
            };
            if let Some(k) = which {
                self.choose(k, storage, usb);
                return true;
            }
            return false;
        }
        let (toggles, colours) = Self::buttons(r);
        if inside(&toggles[0]) {
            self.turning = !self.turning;
        } else if inside(&toggles[1]) {
            self.checkered = !self.checkered;
        } else if inside(&toggles[2]) {
            self.want_edit = true;
            return false;
        } else if inside(&toggles[3]) {
            // Ray traced: the picture needs the model to stand still to get clean.
            self.traced = !self.traced;
            if self.traced {
                self.turning = false;
                self.pitch = self.pitch.max(0.12);
            } else {
                self.rt = None;
                self.fresh();
            }
        } else if inside(&toggles[4]) && self.traced {
            self.material = (self.material + 1) % MATERIALS.len();
        } else if let Some(k) = colours.iter().position(inside) {
            self.colour = k;
        } else if inside(&Self::view_rect(r)) {
            self.drag = Some((x, y));
            return false;
        } else {
            return false;
        }
        true
    }

    /// Turning the model by hand: across turns it round, up and down tips it.
    pub fn on_drag(&mut self, x: i32, y: i32, _r: Rect) -> bool {
        let Some((px, py)) = self.drag else { return false };
        if (x, y) == (px, py) {
            return false;
        }
        self.yaw += (x - px) as f32 * 0.01;
        self.pitch = (self.pitch + (y - py) as f32 * 0.01).clamp(-1.55, 1.55);
        self.drag = Some((x, y));
        true
    }

    pub fn on_release(&mut self) -> bool {
        self.drag.take().is_some()
    }

    /// The wheel: nearer and further over the picture, the list up and down over the list.
    pub fn on_wheel(&mut self, wheel: i8, x: i32, r: Rect) -> bool {
        if x < r.x + LIST_W {
            let rows = 14 + 28 + 3 * ROW_H + 12 + 28 + self.files.len() as i32 * ROW_H + 14;
            let old = self.scroll;
            self.scroll = (self.scroll + wheel as i32 * 48).clamp(0, (rows - r.h).max(0));
            return self.scroll != old;
        }
        let old = self.zoom;
        // (A wheel turned up, away from you, is negative: it comes nearer.)
        self.zoom = (self.zoom * if wheel < 0 { 1.12 } else { 1.0 / 1.12 }).clamp(0.4, 6.0);
        self.zoom != old
    }
}
