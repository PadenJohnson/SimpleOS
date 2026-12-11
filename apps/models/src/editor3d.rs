//! 3D Editor: make and change solid things, the way Blender does it, drawn with Theos's own
//! 3D graphics core (`g3d`).
//!
//! - **Object mode**: things are added (plane, cube, ball, cylinder, cone, ring), chosen
//!   with a click (Shift adds to the choice), moved, turned and resized with the handles
//!   of the Move, Rotate and Scale tools or with Blender's keys: G, R and S, then X, Y or Z
//!   to keep to one direction, a typed number for an exact amount, Enter or a click to
//!   finish, Esc or the right button to go back. Shift+D copies, X or Delete takes away.
//! - **Edit mode** (Tab): the points of one thing. A click chooses a point, or a face's
//!   points; B draws a box round some; A chooses all or none. The same three tools move
//!   them; E pulls the chosen faces out (extrude), and the side panel subdivides, merges,
//!   flips and deletes.
//! - **The view**: dragging empty space (or with the middle button) turns it round the
//!   middle, Shift+drag (or the right button) moves it, the wheel comes nearer; the balls in
//!   the corner, or the number pad's 1, 3 and 7 (Ctrl for the other side), look from the
//!   front, right or top; 5 switches between perspective and a flat (orthographic) view;
//!   Home shows everything, the pad's . the chosen things.
//! - **The panels**: the things in the scene (the eye hides one), and the chosen thing's
//!   name, place, turning (degrees), size, colour and smooth or flat faces. Numbers are
//!   dragged sideways to change them, or clicked to type.
//! - **Rendered**: the view's third way of showing the scene, beside Solid and Wireframe,
//!   as Blender's is: ray traced (`g3d::path`), the things standing on a floor under a sky,
//!   each made of what the panel says (matt, plastic, metal, mirror, glass, or a lamp that
//!   lights the others). A quick small picture follows every change; left alone it's
//!   refined, a slice each time the window is drawn. Everything else works as it does in
//!   the other views.
//! - **Files**: models in Theos storage (OBJ and STL) are brought in from Open; Save writes
//!   the scene as an OBJ file (Blender, and nearly everything else, opens it) and 3D print
//!   as an STL file, both in the Models folder.
//!
//! Undo (Ctrl+Z) and redo (Ctrl+Y or Ctrl+Shift+Z) keep the last 48 steps.

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use crate::fs::DirEntry;
use crate::g3d::math::{self, Mat4, V3};
use crate::g3d::mesh::{Mesh, Vertex};
use crate::g3d::path::{Progressive, Scene, Thing};
use crate::g3d::pbr::{self, Material, Sky};
use crate::g3d::poly::{self, Edge, Poly, NONE};
use crate::g3d::rt::{self, Blas, Instance, Tlas};
use crate::g3d::{self, Blend, Compare, Cull, Lit, Pipeline, Shader, Target, Topology, Varyings, Viewport, V4};
use crate::gfx::{rgb, text_width, Canvas, Rect, Size};
use crate::interrupts::{HZ, TICKS};
use crate::keys::{Key, Keys};
use crate::library::Storage;
use crate::math::rigid3;
use crate::usb::Usb;

const BAR_H: i32 = 48;
const SIDE_W: i32 = 290;
const STATUS_H: i32 = 30;
/// The camera's vertical angle (about 40 degrees: Blender's 50 mm lens).
const FOV: f32 = 0.7;
const UNDO_MAX: usize = 48;
const ROW_H: i32 = 28;

/// What a thing can be made of (it shows in the Rendered view), and each one's name in files.
const FINISHES: [&str; 6] = ["Matt", "Plastic", "Metal", "Mirror", "Glass", "Lamp"];
const FINISH_NAMES: [&str; 6] = ["matt", "plastic", "metal", "mirror", "glass", "lamp"];
/// The Rendered view is left alone after this many samples; about this long (µs) goes on it
/// each time the window is drawn.
const SAMPLES: u32 = 256;
const SLICE_US: u64 = 60_000;
/// A view left alone is drawn this many times, a part of a pixel aside each time, and the
/// average shown: edges and lines come out smooth.
const SMOOTH: u32 = 8;
const PALETTE: [u32; 8] = [0xC8C8C8, 0xE8913A, 0xD9534F, 0x4A90D9, 0x5CB85C, 0xF0C419, 0x9B6BD9, 0x484C55];
const AXIS_COL: [u32; 3] = [0xF0505A, 0x8CD23C, 0x4A90F0];
const HOT: u32 = 0xFFE060;
const ACTIVE_OUTLINE: u32 = 0xFFAA40;
const OUTLINE: u32 = 0xF26B1D;

const BG_BAR: u32 = rgb(35, 37, 41);
const BG_PANEL: u32 = rgb(43, 45, 50);
const BTN: u32 = rgb(62, 65, 72);
const BTN_ON: u32 = rgb(71, 114, 179);
const INK: u32 = rgb(226, 229, 234);
const DIM: u32 = rgb(150, 155, 165);

fn col4(c: u32, a: f32) -> V4 {
    [((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0, a]
}

// ---- the scene --------------------------------------------------------------------------------

#[derive(Clone)]
struct Object {
    name: String,
    poly: Poly,
    loc: V3,
    /// Turning about x, then y, then z (radians), and size along its own axes.
    rot: V3,
    scale: V3,
    colour: u32,
    smooth: bool,
    hidden: bool,
    selected: bool,
    /// Which of its points are chosen (Edit mode).
    vsel: Vec<bool>,
    /// For drawing: its triangles and its edges (made again when its shape changes).
    cache: Option<(Mesh, Vec<Edge>)>,
    /// What it's made of: one of `FINISHES`.
    finish: usize,
    /// For ray tracing: its triangles under their tree of boxes, and a count of the times
    /// its shape has changed.
    blas: Option<Arc<Blas>>,
    version: u32,
}

impl Object {
    fn new(name: String, poly: Poly) -> Object {
        let n = poly.pts.len();
        Object { name, poly, loc: [0.0; 3], rot: [0.0; 3], scale: [1.0; 3], colour: PALETTE[0], smooth: false, hidden: false, selected: false, vsel: vec![false; n], cache: None, finish: 1, blas: None, version: 0 }
    }

    fn model(&self) -> Mat4 {
        Mat4::translate(self.loc).mul(&Mat4::euler_xyz(self.rot)).mul(&Mat4::scale(self.scale))
    }

    /// For normals: the turning, and one over the size.
    fn normals(&self) -> Mat4 {
        let inv = self.scale.map(|s| if s.abs() > 1e-9 { 1.0 / s } else { 0.0 });
        Mat4::euler_xyz(self.rot).mul(&Mat4::scale(inv))
    }

    /// A point in the world into the object's own space.
    fn local(&self, w: V3) -> V3 {
        let r = Mat4::euler_xyz(self.rot);
        let d = math::sub(w, self.loc);
        let q = [r.0[0][0] * d[0] + r.0[0][1] * d[1] + r.0[0][2] * d[2], r.0[1][0] * d[0] + r.0[1][1] * d[1] + r.0[1][2] * d[2], r.0[2][0] * d[0] + r.0[2][1] * d[1] + r.0[2][2] * d[2]];
        core::array::from_fn(|k| if self.scale[k].abs() > 1e-9 { q[k] / self.scale[k] } else { 0.0 })
    }

    /// Its shape changed: draw it afresh.
    fn touched(&mut self) {
        self.stale();
        self.vsel.resize(self.poly.pts.len(), false);
    }

    /// What's kept for drawing it is out of date.
    fn stale(&mut self) {
        self.cache = None;
        self.blas = None;
        self.version = self.version.wrapping_add(1);
    }

    /// Its material for the Rendered view: its colour, as what it's made of.
    fn material(&self) -> Material {
        let base = pbr::from_srgb(self.colour);
        let m = Material { base, metallic: 0.0, roughness: 0.35, emission: [0.0; 3], transmission: 0.0, ior: 1.5 };
        match self.finish {
            0 => Material { roughness: 1.0, ..m },
            2 => Material { metallic: 1.0, roughness: 0.25, ..m },
            3 => Material { metallic: 1.0, roughness: 0.02, ..m },
            // (Glass keeps a tint of the colour.)
            4 => Material { base: base.map(|c| 0.55 + 0.45 * c), roughness: 0.0, transmission: 1.0, ..m },
            5 => Material { emission: base.map(|c| c * 9.0 + 0.4), roughness: 1.0, ..m },
            _ => m,
        }
    }

    fn build(&mut self) {
        if self.cache.is_none() {
            self.cache = Some((self.poly.to_mesh(self.smooth), self.poly.edges()));
        }
    }

    /// The middle of its points in the world, and how far the furthest is from it.
    fn bounds(&self) -> (V3, f32) {
        let m = self.model();
        let c = m.point(self.poly.centre());
        let r = self.poly.pts.iter().map(|&p| math::length(math::sub(m.point(p), c))).fold(0.0f32, f32::max);
        (c, r)
    }
}

/// What undo goes back to.
#[derive(Clone)]
struct Snapshot {
    objects: Vec<Object>,
    active: Option<usize>,
    edit: bool,
}

// ---- the view ---------------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Camera {
    target: V3,
    /// Where the eye is round the target: angle from x towards y, and up from level.
    yaw: f32,
    pitch: f32,
    dist: f32,
    ortho: bool,
    /// Looking straight along an axis ("Front", "Top"...), until the view is turned.
    named: Option<&'static str>,
}

impl Camera {
    fn back(&self) -> V3 {
        let (sy, cy, sp, cp) = (libm::sinf(self.yaw), libm::cosf(self.yaw), libm::sinf(self.pitch), libm::cosf(self.pitch));
        [cp * cy, cp * sy, sp]
    }
    fn right(&self) -> V3 {
        [-libm::sinf(self.yaw), libm::cosf(self.yaw), 0.0]
    }
}

/// The view as last drawn: for turning the pointer into rays and points onto the screen.
#[derive(Clone, Copy)]
struct View {
    rect: Rect,
    vp: Mat4,
    eye: V3,
    right: V3,
    up: V3,
    back: V3,
    ortho: bool,
    half_h: f32,
    /// How far an orthographic view's rays start behind the eye.
    behind: f32,
    /// A little over a pixel's worth of depth at the target, towards the viewer.
    bias: f32,
}

impl View {
    /// A world point on the screen (window coordinates) and its depth.
    fn project(&self, p: V3) -> Option<(f32, f32, f32)> {
        let c = self.vp.transform([p[0], p[1], p[2], 1.0]);
        if c[3] <= 1e-6 {
            return None;
        }
        let iw = 1.0 / c[3];
        Some((self.rect.x as f32 + (c[0] * iw + 1.0) * 0.5 * self.rect.w as f32, self.rect.y as f32 + (c[1] * iw + 1.0) * 0.5 * self.rect.h as f32, c[2] * iw))
    }

    /// How much of the world a pixel covers at `p`.
    fn wpp(&self, p: V3) -> f32 {
        let h = self.rect.h.max(1) as f32;
        if self.ortho {
            2.0 * self.half_h / h
        } else {
            let depth = math::dot(math::sub(p, self.eye), math::scale(self.back, -1.0)).max(0.001);
            2.0 * depth * libm::tanf(FOV / 2.0) / h
        }
    }

    /// The ray through a pixel: where it starts and its direction.
    fn ray(&self, x: i32, y: i32) -> (V3, V3) {
        let (w, h) = (self.rect.w.max(1) as f32, self.rect.h.max(1) as f32);
        let nx = ((x - self.rect.x) as f32 + 0.5) / w * 2.0 - 1.0;
        let ny = ((y - self.rect.y) as f32 + 0.5) / h * 2.0 - 1.0;
        let aspect = w / h;
        if self.ortho {
            let o = math::add(self.eye, math::add(math::scale(self.right, nx * self.half_h * aspect), math::scale(self.up, -ny * self.half_h)));
            (math::add(o, math::scale(self.back, self.behind)), math::scale(self.back, -1.0))
        } else {
            let t = libm::tanf(FOV / 2.0);
            let d = math::add(math::scale(self.back, -1.0), math::add(math::scale(self.right, nx * t * aspect), math::scale(self.up, -ny * t)));
            (self.eye, math::normalize(d))
        }
    }
}

// ---- shaders for lines and flat colour ----------------------------------------------------------

#[derive(Clone, Copy)]
struct LV {
    p: V3,
    c: V4,
}

struct LineShader {
    mvp: Mat4,
}

impl Shader for LineShader {
    type Vertex = LV;
    const VARYINGS: usize = 1;
    fn vertex(&self, v: &LV, out: &mut Varyings) -> V4 {
        out[0] = v.c;
        self.mvp.transform([v.p[0], v.p[1], v.p[2], 1.0])
    }
    fn fragment(&self, var: &Varyings, _front: bool) -> Option<V4> {
        Some(var[0])
    }
}

struct FlatShader {
    mvp: Mat4,
    colour: V4,
}

impl Shader for FlatShader {
    type Vertex = Vertex;
    const VARYINGS: usize = 0;
    fn vertex(&self, v: &Vertex, _out: &mut Varyings) -> V4 {
        self.mvp.transform([v.pos[0], v.pos[1], v.pos[2], 1.0])
    }
    fn fragment(&self, _var: &Varyings, _front: bool) -> Option<V4> {
        Some(self.colour)
    }
}

// ---- what's going on --------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tool {
    Select,
    Move,
    Rotate,
    Scale,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Move,
    Rotate,
    Scale,
}

/// A gizmo handle: along (or round) an axis, or the middle.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Handle {
    Axis(usize),
    Centre,
}

enum Saved {
    /// Object mode: each moved thing's place, turning and size.
    Objects(Vec<(usize, V3, V3, V3)>),
    /// Edit mode: the edited thing's points as they were.
    Points(usize, Vec<V3>),
}

struct Transform {
    kind: Kind,
    axis: Option<usize>,
    /// Started with a key (ends with a click or Enter), or by dragging a handle (ends when
    /// the button comes up).
    by_key: bool,
    start: (i32, i32),
    pivot: V3,
    saved: Saved,
    typed: String,
    /// A direction of its own when no axis is chosen (an extrusion's).
    along: Option<V3>,
    /// The axes to go along (the world's, or a thing's own for resizing it).
    axes: [V3; 3],
    /// What the status bar says about it.
    shown: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Name,
    Loc(usize),
    Rot(usize),
    Scale(usize),
}

#[derive(Clone, Copy, PartialEq)]
enum Op {
    SelectAll,
    Extrude,
    Subdivide,
    Merge,
    Flip,
    Delete,
}

#[derive(Clone, Copy, PartialEq)]
enum Item {
    Row(usize),
    Eye(usize),
    Field(Field),
    Colour(usize),
    Smooth,
    Finish,
    Simplify,
    Duplicate,
    Delete,
    Op(Op),
}

#[derive(Clone, Copy, PartialEq)]
enum Btn {
    Object,
    Edit,
    Add,
    Tool(Tool),
    Undo,
    Redo,
    Open,
    Save,
    Print,
    /// The Rendered view's picture, saved into Photos.
    Picture,
}

#[derive(Clone, Copy, PartialEq)]
enum ViewBtn {
    Solid,
    Wire,
    Rendered,
    Ortho,
    Frame,
    /// Let go of things: they fall, tumble and come to rest.
    Drop,
}

/// Things falling (the Drop button): the scene's things as rigid bodies in the mathematics
/// core's world (`math::rigid3`).
struct Falling {
    world: rigid3::World,
    /// Each thing's body (none for one that's hidden or has no shape).
    bodies: Vec<Option<usize>>,
    /// When the world was last stepped (microseconds), the time owed to it, and how long
    /// it has run.
    last: u64,
    owed: f64,
    ran: f64,
    /// How long a step takes (smoothed, microseconds), for the status line.
    step_us: f64,
}

#[derive(Clone, Copy, PartialEq)]
enum Popup {
    Add,
    Open,
}

#[derive(Clone, Copy, PartialEq)]
enum PopItem {
    Add(usize),
    NewScene,
    File(usize),
}

#[derive(Clone, Copy)]
enum Drag {
    /// Pressed in the view, not moved yet: a click, or the start of turning the view.
    Click(i32, i32),
    Orbit(i32, i32),
    Pan(i32, i32),
    Box((i32, i32), (i32, i32)),
    /// A number being dragged: where the press was, the value then, and whether it moved.
    Field(Field, i32, f32, bool),
}

const PRIMITIVES: [&str; 6] = ["Plane", "Cube", "UV Sphere", "Cylinder", "Cone", "Torus"];

/// What the 3D Viewer hands over to be edited.
pub enum FromViewer {
    /// Its built-in solid: 0 cube, 1 ball, 2 ring.
    Solid(usize),
    File(DirEntry, DirEntry),
}

pub struct Editor3d {
    objects: Vec<Object>,
    active: Option<usize>,
    edit: bool,
    tool: Tool,
    cam: Camera,
    wire: bool,
    /// The view is ray traced; the picture being refined; the floor it stands things on.
    rendered: bool,
    picture: Progressive,
    floor: (Mesh, Arc<Blas>),
    transform: Option<Transform>,
    drag: Option<Drag>,
    box_armed: bool,
    popup: Option<Popup>,
    files: Vec<(DirEntry, DirEntry)>,
    /// A field being typed in: which, the text, and whether it's still the old value (the
    /// first key typed replaces it, as in Blender).
    typing: Option<(Field, String, bool)>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    keys: Keys,
    e0: bool,
    pointer: (i32, i32),
    hot: Option<Handle>,
    outliner_top: usize,
    frame: Canvas,
    depth: Vec<f32>,
    /// The Rendered view's picture, without the handles drawn over it.
    traced: Vec<u32>,
    /// Pictures of the view as it is being averaged; the next draw is one more of them.
    gather: crate::g3d::post::Gather,
    more: bool,
    /// A picture was saved into Photos (the desktop shows it there).
    saved: bool,
    dirty: bool,
    view: Option<View>,
    took_us: u64,
    message: Option<(String, u64)>,
    scene_name: String,
    /// Nothing done since the scene was started (an opened model takes the place of the
    /// starting cube).
    untouched: bool,
    /// Things are falling; and the height of the ground they fall to, once they have (the
    /// Rendered view's floor stays there).
    falling: Option<Falling>,
    ground: Option<f32>,
}

impl Editor3d {
    pub fn new() -> Self {
        let mut e = Editor3d {
            objects: Vec::new(),
            active: None,
            edit: false,
            tool: Tool::Move,
            cam: Camera { target: [0.0; 3], yaw: -1.0, pitch: 0.42, dist: 11.0, ortho: false, named: None },
            wire: false,
            rendered: false,
            picture: Progressive::new(),
            floor: {
                let v = |x: f32, y: f32| Vertex { pos: [x, y, 0.0], normal: [0.0, 0.0, 1.0], uv: [x, y] };
                let m = Mesh { vertices: vec![v(-400.0, -400.0), v(400.0, -400.0), v(400.0, 400.0), v(-400.0, 400.0)], indices: vec![0, 1, 2, 0, 2, 3] };
                let b = Arc::new(Blas::build(&m.vertices.iter().map(|v| v.pos).collect::<Vec<_>>(), &m.indices));
                (m, b)
            },
            transform: None,
            drag: None,
            box_armed: false,
            popup: None,
            files: Vec::new(),
            typing: None,
            undo: Vec::new(),
            redo: Vec::new(),
            keys: Keys::default(),
            e0: false,
            pointer: (0, 0),
            hot: None,
            outliner_top: 0,
            frame: Canvas::new(1, 1),
            depth: Vec::new(),
            traced: Vec::new(),
            gather: crate::g3d::post::Gather::new(1, 1),
            more: false,
            saved: false,
            dirty: true,
            view: None,
            took_us: 0,
            message: None,
            scene_name: String::from("Untitled"),
            untouched: true,
            falling: None,
            ground: None,
        };
        e.new_scene();
        e
    }

    /// A fresh scene: a cube in the middle, chosen, as Blender starts.
    fn new_scene(&mut self) {
        let mut cube = Object::new(String::from("Cube"), Poly::cube());
        cube.selected = true;
        self.objects = vec![cube];
        self.active = Some(0);
        self.edit = false;
        self.transform = None;
        self.scene_name = String::from("Untitled");
        self.untouched = true;
        self.falling = None;
        self.ground = None;
        self.dirty = true;
    }

    fn say(&mut self, s: String) {
        kprintln!("3d editor: {}", s);
        self.message = Some((s, TICKS.load(core::sync::atomic::Ordering::Relaxed) + 6 * HZ));
    }

    /// The window was closed, or the view is no longer Rendered: what the ray traced
    /// picture was made from is given back.
    pub fn closed(&mut self) {
        self.picture = Progressive::new();
        self.traced = Vec::new();
    }

    /// The Rendered view is still getting finer (the computer shouldn't go to sleep on it).
    pub fn refining(&self) -> bool {
        (self.rendered && self.picture.unfinished(SAMPLES)) || self.falling.is_some()
    }

    /// A picture was saved into Photos since this was last asked.
    pub fn take_saved(&mut self) -> bool {
        core::mem::take(&mut self.saved)
    }

    /// The mouse has been taken by a drag or a transform: every move comes here.
    pub fn captured(&self) -> bool {
        self.drag.is_some() || self.transform.is_some()
    }

    pub fn tick(&mut self, now: u64) -> bool {
        if self.falling.is_some() {
            self.fall();
            return true;
        }
        if self.message.as_ref().is_some_and(|m| now >= m.1) {
            self.message = None;
            return true;
        }
        // The Rendered view goes on being refined while it's left alone.
        if self.refining() {
            self.dirty = true;
            return true;
        }
        // A view left alone is smoothed over the next few pictures.
        if !self.rendered && !self.dirty && !self.captured() && self.gather.count < SMOOTH {
            self.more = true;
            self.dirty = true;
            return true;
        }
        false
    }

    // ---- undo ---------------------------------------------------------------------------------

    fn snapshot(&self) -> Snapshot {
        let objects = self
            .objects
            .iter()
            .map(|o| {
                let mut o = o.clone();
                o.cache = None;
                o
            })
            .collect();
        Snapshot { objects, active: self.active, edit: self.edit }
    }

    // ---- letting go of things -------------------------------------------------------------------

    /// The Drop button: what's chosen falls (everything, if nothing is chosen) and the rest
    /// stands still for it to land on; pressed again, it stops where it is. Each thing is a
    /// rigid body of the shape of its points: a ball if they're a sphere's, a slab if
    /// they're flat, their convex hull otherwise (a ring's hole counts as filled). The
    /// ground is the grid, or under the lowest point of anything if that's lower.
    fn toggle_drop(&mut self) {
        if self.falling.take().is_some() {
            self.say(String::from("Stopped where they are. Undo puts everything back as it was"));
            return;
        }
        if self.edit {
            self.set_edit(false);
        }
        self.transform = None;
        let shown = self.objects.iter().filter(|o| !o.hidden).count();
        if shown == 0 {
            self.say(String::from("Nothing here to drop: Add puts a shape in the scene"));
            return;
        }
        self.remember();
        let only_chosen = self.objects.iter().any(|o| o.selected && !o.hidden);
        let mut low = 0.0f32;
        for o in self.objects.iter().filter(|o| !o.hidden) {
            let m = o.model();
            low = o.poly.pts.iter().map(|&p| m.point(p)[2]).fold(low, f32::min);
        }
        let mut world = rigid3::World::new([0.0, 0.0, -9.81]);
        world.add(rigid3::Body::floor([0.0, 0.0, 1.0]).at([0.0, 0.0, low as f64]).surface(0.6, 0.2));
        let mut bodies = Vec::with_capacity(self.objects.len());
        let (mut moving, mut standing) = (0, 0);
        for o in &self.objects {
            if o.hidden {
                bodies.push(None);
                continue;
            }
            let pts: Vec<rigid3::V3> = o.poly.pts.iter().map(|p| [(p[0] * o.scale[0]) as f64, (p[1] * o.scale[1]) as f64, (p[2] * o.scale[2]) as f64]).collect();
            let Some(mut b) = rigid3::Body::solid(&pts, 1.0) else {
                bodies.push(None);
                continue;
            };
            b = b.surface(0.6, 0.2).rolling(0.02);
            b.slide = 0.5;
            if only_chosen && !o.selected {
                b = b.fixed();
                standing += 1;
            } else {
                moving += 1;
            }
            b.put([o.loc[0] as f64, o.loc[1] as f64, o.loc[2] as f64], rigid3::from_euler_xyz([o.rot[0] as f64, o.rot[1] as f64, o.rot[2] as f64]));
            bodies.push(Some(world.add(b)));
        }
        self.ground = Some(low);
        self.falling = Some(Falling { world, bodies, last: crate::cpu::now_us(), owed: 0.0, ran: 0.0, step_us: 0.0 });
        let things = |n: usize| if n == 1 { String::from("1 thing") } else { format!("{} things", n) };
        kprintln!("3d editor: dropping {}, {} standing still, the ground at {}", things(moving), standing, low);
        self.say(if standing > 0 { format!("{} falling; the other {} stand still. Drop again stops them, Undo puts them back", things(moving), standing) } else { format!("{} falling. Drop again stops them, Undo puts them back", things(moving)) });
    }

    /// The falling things moved on by the time that has passed (in steps of a 60th of a
    /// second, three at most a time), and put where their bodies are. It ends when they've
    /// all come to rest.
    fn fall(&mut self) {
        let Some(f) = self.falling.as_mut() else { return };
        let now = crate::cpu::now_us();
        f.owed = (f.owed + (now - f.last) as f64 / 1e6).min(0.05);
        f.last = now;
        let dt = 1.0 / 60.0;
        let mut stepped = false;
        while f.owed >= dt {
            let t0 = crate::cpu::now_us();
            f.world.step(dt);
            let took = (crate::cpu::now_us() - t0) as f64;
            f.step_us = if f.step_us == 0.0 { took } else { f.step_us * 0.9 + took * 0.1 };
            f.owed -= dt;
            f.ran += dt;
            stepped = true;
        }
        if !stepped {
            return;
        }
        for (o, b) in self.objects.iter_mut().zip(&f.bodies) {
            let Some(b) = b.and_then(|b| f.world.bodies.get(b)) else { continue };
            if !b.moves() {
                continue;
            }
            let (at, turn) = b.frame();
            let e = rigid3::to_euler_xyz(turn);
            o.loc = [at[0] as f32, at[1] as f32, at[2] as f32];
            o.rot = [e[0] as f32, e[1] as f32, e[2] as f32];
        }
        self.dirty = true;
        // (Things that fell off the edge of something go on falling to the ground; nothing
        // goes on for ever.)
        let done = (f.world.stats.awake == 0 && f.ran > 0.5) || f.ran > 60.0;
        if done {
            let (ran, step) = (f.ran, f.step_us);
            let n = f.world.bodies.iter().filter(|b| b.moves()).count();
            self.falling = None;
            kprintln!("3d editor: {} things came to rest after {}.{} s; {} us a step of the physics", n, ran as u32, (ran * 10.0) as u32 % 10, step as u32);
            self.say(String::from("Everything has come to rest. Undo puts it back as it was"));
        }
    }

    /// Before a change: what to go back to.
    fn remember(&mut self) {
        self.falling = None;
        let s = self.snapshot();
        self.undo.push(s);
        if self.undo.len() > UNDO_MAX {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.untouched = false;
    }

    fn restore(&mut self, s: Snapshot) {
        self.falling = None;
        self.objects = s.objects;
        self.active = s.active.filter(|&a| a < self.objects.len());
        self.edit = s.edit && self.active.is_some();
        self.transform = None;
        self.dirty = true;
    }

    fn undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            let now = self.snapshot();
            self.redo.push(now);
            self.restore(s);
        } else {
            self.say(String::from("Nothing to undo"));
        }
    }

    fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            let now = self.snapshot();
            self.undo.push(now);
            self.restore(s);
        }
    }

    // ---- adding, copying, taking away ---------------------------------------------------------

    fn unique_name(&self, base: &str) -> String {
        if !self.objects.iter().any(|o| o.name == base) {
            return String::from(base);
        }
        let stem = match base.rsplit_once('.') {
            Some((s, n)) if n.len() == 3 && n.chars().all(|c| c.is_ascii_digit()) => s,
            _ => base,
        };
        (1..1000).map(|k| format!("{}.{:03}", stem, k)).find(|n| !self.objects.iter().any(|o| &o.name == n)).unwrap_or_else(|| String::from(base))
    }

    fn add_primitive(&mut self, k: usize) {
        self.remember();
        self.edit = false;
        let (name, poly) = match k {
            0 => ("Plane", Poly::plane()),
            1 => ("Cube", Poly::cube()),
            2 => ("Sphere", Poly::uv_sphere(32, 16)),
            3 => ("Cylinder", Poly::cylinder(32)),
            4 => ("Cone", Poly::cone(32)),
            _ => ("Torus", Poly::torus(1.0, 0.25, 48, 12)),
        };
        let mut o = Object::new(self.unique_name(name), poly);
        o.smooth = matches!(k, 2 | 5);
        self.objects.iter_mut().for_each(|o| o.selected = false);
        o.selected = true;
        self.objects.push(o);
        self.active = Some(self.objects.len() - 1);
        self.dirty = true;
        self.say(format!("Added {}", PRIMITIVES[k.min(5)]));
    }

    fn duplicate(&mut self) {
        if self.edit || !self.objects.iter().any(|o| o.selected && !o.hidden) {
            return;
        }
        self.remember();
        let copies: Vec<Object> = self.objects.iter().filter(|o| o.selected && !o.hidden).cloned().collect();
        self.objects.iter_mut().for_each(|o| o.selected = false);
        for mut c in copies {
            c.name = self.unique_name(&c.name);
            self.objects.push(c);
        }
        self.active = Some(self.objects.len() - 1);
        self.dirty = true;
        // As in Blender: the copies follow the pointer until a click puts them down. (The
        // undo step for that is the copy's.)
        self.start_transform(Kind::Move, None, true, false);
    }

    fn delete_objects(&mut self) {
        let n = self.objects.iter().filter(|o| o.selected).count();
        if n == 0 {
            return;
        }
        self.remember();
        let active_name = self.active.map(|a| self.objects[a].name.clone());
        self.objects.retain(|o| !o.selected);
        self.active = active_name.and_then(|n| self.objects.iter().position(|o| o.name == n));
        self.dirty = true;
        self.say(format!("Took away {} thing{}. Ctrl+Z brings {} back", n, if n == 1 { "" } else { "s" }, if n == 1 { "it" } else { "them" }));
    }

    // ---- choosing -----------------------------------------------------------------------------

    /// The nearest thing (and its face) the ray from this pixel meets.
    fn pick(&self, x: i32, y: i32, only: Option<usize>) -> Option<(usize, usize)> {
        let v = self.view?;
        let (o, d) = v.ray(x, y);
        let mut best: Option<(f32, usize, usize)> = None;
        for (i, ob) in self.objects.iter().enumerate() {
            if ob.hidden || only.is_some_and(|k| k != i) {
                continue;
            }
            // Into the thing's own space (the ray's length scale stays the world's).
            let lo = ob.local(o);
            let ld = math::sub(ob.local(math::add(o, d)), lo);
            for (fi, f) in ob.poly.faces.iter().enumerate() {
                for k in 1..f.len().saturating_sub(1) {
                    let (a, b, c) = (ob.poly.pts[f[0] as usize], ob.poly.pts[f[k] as usize], ob.poly.pts[f[k + 1] as usize]);
                    if let Some(t) = ray_triangle(lo, ld, a, b, c) {
                        if best.is_none_or(|bst| t < bst.0) {
                            best = Some((t, i, fi));
                        }
                    }
                }
            }
        }
        best.map(|b| (b.1, b.2))
    }

    /// Whether a point on the screen at this depth is in front of what was drawn there.
    fn visible(&self, sx: f32, sy: f32, z: f32) -> bool {
        let Some(v) = self.view else { return false };
        let (px, py) = ((sx as i32) - v.rect.x, (sy as i32) - v.rect.y);
        if px < 0 || py < 0 || px >= v.rect.w || py >= v.rect.h {
            return false;
        }
        let w = v.rect.w;
        // The nearest of the pixel and its neighbours (a point sits on its faces' edges).
        let mut d = 1.0f32;
        for (dx, dy) in [(0, 0), (-1, 0), (1, 0), (0, -1), (0, 1)] {
            let (qx, qy) = (px + dx, py + dy);
            if qx >= 0 && qy >= 0 && qx < w && qy < v.rect.h {
                d = d.max(self.depth.get((qy * w + qx) as usize).copied().unwrap_or(1.0));
            }
        }
        z + v.bias * 6.0 <= d
    }

    fn click_select(&mut self, x: i32, y: i32, extend: bool) {
        self.dirty = true;
        if self.edit {
            let Some(a) = self.active else { return };
            let Some(v) = self.view else { return };
            let m = self.objects[a].model();
            // The nearest point that's in view.
            let mut best: Option<(f32, usize)> = None;
            for (i, &p) in self.objects[a].poly.pts.iter().enumerate() {
                if let Some((sx, sy, z)) = v.project(m.point(p)) {
                    let d = (sx - x as f32) * (sx - x as f32) + (sy - y as f32) * (sy - y as f32);
                    if d < 14.0 * 14.0 && best.is_none_or(|b| d < b.0) && (self.wire || self.visible(sx, sy, z)) {
                        best = Some((d, i));
                    }
                }
            }
            let o = &mut self.objects[a];
            if let Some((_, i)) = best {
                if extend {
                    o.vsel[i] = !o.vsel[i];
                } else {
                    o.vsel.iter_mut().for_each(|s| *s = false);
                    o.vsel[i] = true;
                }
                return;
            }
            // Else a face: all its points.
            if let Some((_, f)) = self.pick(x, y, Some(a)) {
                let o = &mut self.objects[a];
                if !extend {
                    o.vsel.iter_mut().for_each(|s| *s = false);
                }
                for &i in &o.poly.faces[f] {
                    o.vsel[i as usize] = true;
                }
            } else if !extend {
                self.objects[a].vsel.iter_mut().for_each(|s| *s = false);
            }
            return;
        }
        match self.pick(x, y, None) {
            Some((i, _)) => {
                if extend {
                    self.objects[i].selected = !self.objects[i].selected;
                    if self.objects[i].selected {
                        self.active = Some(i);
                    }
                } else {
                    self.objects.iter_mut().for_each(|o| o.selected = false);
                    self.objects[i].selected = true;
                    self.active = Some(i);
                }
            }
            None if !extend => self.objects.iter_mut().for_each(|o| o.selected = false),
            None => {}
        }
    }

    fn box_select(&mut self, a: (i32, i32), b: (i32, i32), extend: bool) {
        let Some(v) = self.view else { return };
        let (x0, x1, y0, y1) = (a.0.min(b.0) as f32, a.0.max(b.0) as f32, a.1.min(b.1) as f32, a.1.max(b.1) as f32);
        let inside = |p: (f32, f32, f32)| p.0 >= x0 && p.0 <= x1 && p.1 >= y0 && p.1 <= y1;
        self.dirty = true;
        if self.edit {
            let Some(k) = self.active else { return };
            let m = self.objects[k].model();
            let hits: Vec<bool> = self.objects[k].poly.pts.iter().map(|&p| v.project(m.point(p)).is_some_and(|s| inside(s) && (self.wire || self.visible(s.0, s.1, s.2)))).collect();
            let o = &mut self.objects[k];
            for (s, h) in o.vsel.iter_mut().zip(hits) {
                *s = h || (extend && *s);
            }
            return;
        }
        for (i, o) in self.objects.iter_mut().enumerate() {
            if o.hidden {
                continue;
            }
            let hit = v.project(o.loc).is_some_and(inside);
            o.selected = hit || (extend && o.selected);
            if hit {
                self.active = Some(i);
            }
        }
    }

    fn select_all(&mut self) {
        self.dirty = true;
        if self.edit {
            if let Some(o) = self.active.and_then(|a| self.objects.get_mut(a)) {
                let any = o.vsel.iter().any(|&s| s);
                o.vsel.iter_mut().for_each(|s| *s = !any);
            }
        } else {
            let any = self.objects.iter().any(|o| o.selected);
            self.objects.iter_mut().filter(|o| !o.hidden).for_each(|o| o.selected = !any);
        }
    }

    /// Where the tools work from: the middle of the chosen things, or of the chosen points.
    fn pivot(&self) -> Option<V3> {
        if self.edit {
            let o = self.objects.get(self.active?)?;
            let m = o.model();
            let chosen: Vec<V3> = o.poly.pts.iter().zip(&o.vsel).filter(|(_, &s)| s).map(|(&p, _)| m.point(p)).collect();
            if chosen.is_empty() {
                return None;
            }
            return Some(math::scale(chosen.iter().fold([0.0; 3], |s, &p| math::add(s, p)), 1.0 / chosen.len() as f32));
        }
        let chosen: Vec<V3> = self.objects.iter().filter(|o| o.selected && !o.hidden).map(|o| o.loc).collect();
        if chosen.is_empty() {
            return None;
        }
        Some(math::scale(chosen.iter().fold([0.0; 3], |s, &p| math::add(s, p)), 1.0 / chosen.len() as f32))
    }

    // ---- moving, turning, resizing ------------------------------------------------------------

    /// The axes the tool goes along: a thing's own when resizing it in Object mode,
    /// otherwise the world's.
    fn axes(&self, kind: Kind) -> [V3; 3] {
        if kind == Kind::Scale && !self.edit {
            if let Some(o) = self.active.and_then(|a| self.objects.get(a)).filter(|o| o.selected) {
                let r = Mat4::euler_xyz(o.rot);
                return [r.direction([1.0, 0.0, 0.0]), r.direction([0.0, 1.0, 0.0]), r.direction([0.0, 0.0, 1.0])];
            }
        }
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
    }

    fn start_transform(&mut self, kind: Kind, axis: Option<usize>, by_key: bool, remember: bool) {
        let Some(pivot) = self.pivot() else {
            self.say(String::from(if self.edit { "Choose some points first (click one, or press A for all)" } else { "Choose something first (click it)" }));
            return;
        };
        if remember {
            self.remember();
        }
        let saved = if self.edit {
            let a = self.active.unwrap_or(0);
            Saved::Points(a, self.objects[a].poly.pts.clone())
        } else {
            Saved::Objects(self.objects.iter().enumerate().filter(|(_, o)| o.selected && !o.hidden).map(|(i, o)| (i, o.loc, o.rot, o.scale)).collect())
        };
        self.transform = Some(Transform { kind, axis, by_key, start: self.pointer, pivot, saved, typed: String::new(), along: None, axes: self.axes(kind), shown: String::new() });
        self.typing = None;
        self.update_transform();
    }

    fn cancel_transform(&mut self) {
        let Some(t) = self.transform.take() else { return };
        match t.saved {
            Saved::Objects(v) => {
                for (i, l, r, s) in v {
                    if let Some(o) = self.objects.get_mut(i) {
                        (o.loc, o.rot, o.scale) = (l, r, s);
                    }
                }
            }
            Saved::Points(a, pts) => {
                if let Some(o) = self.objects.get_mut(a) {
                    o.poly.pts = pts;
                    o.touched();
                }
            }
        }
        // (The step remembered for it changed nothing; an extrusion or copy stays, as in
        // Blender, where Esc only takes back the moving.)
        self.dirty = true;
    }

    fn finish_transform(&mut self) {
        if let Some(t) = self.transform.take() {
            kprintln!("3d editor: {}", t.shown);
        }
        self.dirty = true;
    }

    /// Follow the pointer (or the typed number).
    fn update_transform(&mut self) {
        let Some(v) = self.view else { return };
        let Some(t) = self.transform.as_mut() else { return };
        let (mx, my) = ((self.pointer.0 - t.start.0) as f32, (self.pointer.1 - t.start.1) as f32);
        let typed: Option<f32> = if t.typed.is_empty() || t.typed == "-" { None } else { t.typed.parse().ok() };
        let pivot_s = v.project(t.pivot);
        let axis_dir = t.axis.map(|i| t.axes[i]).or(t.along);
        let names = ["X", "Y", "Z"];
        let along = t.axis.map(|i| format!(" along {}", names[i])).unwrap_or_default();
        // How far along a direction the pointer has gone (world units).
        let amount_along = |d: V3| -> f32 {
            let (Some(a), Some(b)) = (v.project(t.pivot), v.project(math::add(t.pivot, d))) else { return 0.0 };
            let s = (b.0 - a.0, b.1 - a.1);
            let len2 = s.0 * s.0 + s.1 * s.1;
            if len2 < 1.0 {
                return 0.0;
            }
            (mx * s.0 + my * s.1) / len2
        };
        match t.kind {
            Kind::Move => {
                let delta = match (axis_dir, typed) {
                    (Some(d), Some(n)) => math::scale(d, n),
                    (None, Some(n)) => [n, 0.0, 0.0],
                    (Some(d), None) => math::scale(d, amount_along(d)),
                    (None, None) => {
                        let w = v.wpp(t.pivot);
                        math::add(math::scale(v.right, mx * w), math::scale(v.up, -my * w))
                    }
                };
                t.shown = format!("Move{}: {:.3}, {:.3}, {:.3}", along, delta[0], delta[1], delta[2]);
                apply(&mut self.objects, &t.saved, |p| math::add(p, delta), None, None);
            }
            Kind::Rotate => {
                let axis = t.axis.map(|i| t.axes[i]).unwrap_or(v.back);
                let angle = match typed {
                    Some(n) => n.to_radians(),
                    None => {
                        let Some(ps) = pivot_s else { return };
                        let a0 = libm::atan2f(-(t.start.1 as f32 - ps.1), t.start.0 as f32 - ps.0);
                        let a1 = libm::atan2f(-(self.pointer.1 as f32 - ps.1), self.pointer.0 as f32 - ps.0);
                        let sign = if math::dot(axis, v.back) >= 0.0 { 1.0 } else { -1.0 };
                        (a1 - a0) * sign
                    }
                };
                t.shown = format!("Rotate{}: {:.1} degrees", along, angle.to_degrees());
                let r = Mat4::rotate_axis(axis, angle);
                let pivot = t.pivot;
                apply(&mut self.objects, &t.saved, |p| math::add(pivot, r.direction(math::sub(p, pivot))), Some(&r), None);
            }
            Kind::Scale => {
                let f = match typed {
                    Some(n) => n,
                    None => {
                        let Some(ps) = pivot_s else { return };
                        let s0 = (t.start.0 as f32 - ps.0, t.start.1 as f32 - ps.1);
                        let s1 = (self.pointer.0 as f32 - ps.0, self.pointer.1 as f32 - ps.1);
                        let d0 = (s0.0 * s0.0 + s0.1 * s0.1).max(100.0);
                        (s1.0 * s0.0 + s1.1 * s0.1) / d0
                    }
                };
                t.shown = format!("Scale{}: {:.3}", along, f);
                let pivot = t.pivot;
                let factor: V3 = match t.axis {
                    Some(i) => core::array::from_fn(|k| if k == i { f } else { 1.0 }),
                    None => [f; 3],
                };
                let ax = t.axes;
                let world = move |p: V3| -> V3 {
                    let d = math::sub(p, pivot);
                    // Along each of the axes (they're at right angles).
                    let mut out = pivot;
                    for k in 0..3 {
                        out = math::add(out, math::scale(ax[k], math::dot(d, ax[k]) * factor[k]));
                    }
                    out
                };
                apply(&mut self.objects, &t.saved, world, None, Some(factor));
            }
        }
        self.dirty = true;
    }

    // ---- the view -----------------------------------------------------------------------------

    fn set_view(&mut self, name: &'static str, yaw: f32, pitch: f32) {
        self.cam.yaw = yaw;
        self.cam.pitch = pitch;
        self.cam.named = Some(name);
        self.cam.ortho = true;
        self.dirty = true;
    }

    fn orbit(&mut self, dyaw: f32, dpitch: f32) {
        self.cam.yaw -= dyaw;
        self.cam.pitch = (self.cam.pitch + dpitch).clamp(-1.5707, 1.5707);
        if self.cam.named.take().is_some() {
            // Leaving a straight-on view: back to perspective (Blender's "auto perspective").
            self.cam.ortho = false;
        }
        self.dirty = true;
    }

    /// Look at the chosen things (or everything).
    fn frame(&mut self, chosen_only: bool) {
        let mut pts: Vec<(V3, f32)> = Vec::new();
        if self.edit && chosen_only {
            if let Some(o) = self.active.and_then(|a| self.objects.get(a)) {
                let m = o.model();
                pts = o.poly.pts.iter().zip(&o.vsel).filter(|(_, &s)| s).map(|(&p, _)| (m.point(p), 0.0)).collect();
            }
        }
        if pts.is_empty() {
            pts = self.objects.iter().filter(|o| !o.hidden && (!chosen_only || o.selected)).map(|o| o.bounds()).collect();
        }
        if pts.is_empty() {
            pts = self.objects.iter().filter(|o| !o.hidden).map(|o| o.bounds()).collect();
        }
        if pts.is_empty() {
            return;
        }
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for (c, r) in &pts {
            for k in 0..3 {
                lo[k] = lo[k].min(c[k] - r);
                hi[k] = hi[k].max(c[k] + r);
            }
        }
        let centre = math::scale(math::add(lo, hi), 0.5);
        let radius = (math::length(math::sub(hi, lo)) / 2.0).max(0.3);
        self.cam.target = centre;
        self.cam.dist = radius / libm::sinf(FOV / 2.0) * 1.1;
        self.dirty = true;
    }

    fn view_for(&self, r: Rect) -> View {
        let c = &self.cam;
        let back = c.back();
        let right = c.right();
        let up = math::cross(back, right);
        let eye = math::add(c.target, math::scale(back, c.dist));
        let aspect = r.w.max(1) as f32 / r.h.max(1) as f32;
        let half_h = c.dist * libm::tanf(FOV / 2.0);
        let wpp = 2.0 * half_h / r.h.max(1) as f32;
        let (proj, behind, per_unit) = if c.ortho {
            let reach = c.dist * 20.0 + 100.0;
            (Mat4::orthographic(half_h, aspect, -reach, reach), reach, 1.0 / (2.0 * reach))
        } else {
            let (near, far) = ((c.dist * 0.05).max(0.01), c.dist * 60.0 + 50.0);
            (Mat4::perspective(FOV, aspect, near, far), 0.0, far * near / ((far - near) * c.dist * c.dist))
        };
        let vp = proj.mul(&Mat4::view(eye, right, up, back));
        View { rect: r, vp, eye, right, up, back, ortho: c.ortho, half_h, behind, bias: -1.5 * wpp * per_unit }
    }

    // ---- drawing the scene --------------------------------------------------------------------

    fn render(&mut self, r: Rect) {
        let t0 = crate::cpu::now_us();
        let (w, h) = (r.w.max(1) as usize, r.h.max(1) as usize);
        if self.frame.w != w || self.frame.h != h {
            self.frame = Canvas::new(w, h);
            self.depth = vec![1.0; w * h];
        }
        let v = self.view_for(r);
        self.view = Some(v);
        for o in self.objects.iter_mut().filter(|o| !o.hidden) {
            o.build();
        }
        let mut frame = core::mem::replace(&mut self.frame, Canvas::new(1, 1));
        let mut depth = core::mem::take(&mut self.depth);
        depth.fill(1.0);
        if self.rendered {
            // The ray traced picture (kept from the last time unless there's a better one),
            // and over it the tool's handles.
            self.trace(&mut frame, &v);
            let mut t = Target::new(w, h, &mut frame.px, Some(&mut depth));
            let vp_full = Viewport::whole(&t);
            self.draw_gizmo(&mut t, &vp_full, &v);
        } else {
            // One more picture of the same view for the average, or the first of a new one.
            if !core::mem::take(&mut self.more) || self.gather.w != w || self.gather.h != h {
                if self.gather.w != w || self.gather.h != h {
                    self.gather = crate::g3d::post::Gather::new(w, h);
                }
                self.gather.clear();
            }
            let aside = self.gather.aside();
            // Blender's grey, a little lighter at the top.
            for y in 0..h {
                let k = 62 - (y * 16 / h.max(1)) as u8;
                frame.px[y * w..(y + 1) * w].fill(rgb(k, k, k + 2));
            }
            {
                let mut t = Target::new(w, h, &mut frame.px, Some(&mut depth));
                let vp = Viewport { x: aside.0, y: aside.1, ..Viewport::whole(&t) };
                self.draw_scene(&mut t, &vp, &v);
            }
            self.gather.add_screen(&frame.px);
            if self.gather.count > 1 {
                self.gather.show_screen(&mut frame.px);
            }
        }
        self.more = false;
        self.frame = frame;
        self.depth = depth;
        self.took_us = crate::cpu::now_us() - t0;
    }

    /// The Rendered view: the scene by ray tracing, a little more of it each time. The
    /// picture is kept apart from the frame (the handles are drawn over a copy).
    fn trace(&mut self, frame: &mut Canvas, v: &View) {
        let (w, h) = (frame.w, frame.h);
        if self.traced.len() != w * h {
            self.traced = vec![rgb(40, 42, 48); w * h];
            self.picture = Progressive::new();
        }
        let (heap, used) = crate::memory::heap_use();
        let size = Progressive::fit(w, h, heap.saturating_sub(used) / 3);
        // What the picture depends on: when any of it changes, it starts again.
        let mut key = 0xCBF2_9CE4_8422_2325u64;
        let mut mix = |x: u32| key = (key ^ x as u64).wrapping_mul(0x100_0000_01B3);
        // And what it depends on besides the view and things' places (when only those change,
        // the last picture is moved along with them instead of starting from nothing).
        let mut look = 0xCBF2_9CE4_8422_2325u64;
        for p in [v.eye, v.right, v.back] {
            p.iter().for_each(|c| mix(c.to_bits()));
        }
        mix(v.half_h.to_bits());
        mix(v.ortho as u32);
        // The floor is under the lowest point of anything.
        let mut low = f32::MAX;
        let mut instances = Vec::new();
        for (k, o) in self.objects.iter_mut().enumerate().filter(|(_, o)| !o.hidden) {
            let Some((mesh, _)) = &o.cache else { continue };
            if o.blas.is_none() {
                o.blas = Some(Arc::new(Blas::build(&mesh.vertices.iter().map(|v| v.pos).collect::<Vec<_>>(), &mesh.indices)));
            }
            let m = o.model();
            m.0.iter().flatten().for_each(|c| mix(c.to_bits()));
            [k as u32, o.colour, o.finish as u32, o.version, o.smooth as u32].into_iter().for_each(&mut mix);
            for x in [k as u32, o.colour, o.finish as u32, o.version, o.smooth as u32] {
                look = (look ^ x as u64).wrapping_mul(0x100_0000_01B3);
            }
            low = o.poly.pts.iter().map(|&p| m.point(p)[2]).fold(low, f32::min);
            instances.push(Instance { blas: o.blas.clone().unwrap(), transform: m, custom: instances.len() as u32, mask: 0xFF });
        }
        // (Or where the ground was when things were dropped, if that's lower: what's still
        // in the air is seen to be.)
        let low = self.ground.map_or(low, |g| low.min(g));
        let low = if low == f32::MAX { 0.0 } else { low - 0.002 };
        mix(low.to_bits());
        let mut things: Vec<Thing> = self.objects.iter().filter(|o| !o.hidden).filter_map(|o| o.cache.as_ref().map(|c| Thing { mesh: &c.0, material: o.material(), normals: rt::normal_matrix(&o.model()), texture: None })).collect();
        // (Seen from underneath there's no floor in the way.)
        if v.eye[2] > low + 0.02 || v.ortho {
            instances.push(Instance { blas: self.floor.1.clone(), transform: Mat4::translate([0.0, 0.0, low]), custom: things.len() as u32, mask: 0xFF });
            things.push(Thing { mesh: &self.floor.0, material: Material { roughness: 0.6, ..Material::matt([0.26, 0.26, 0.28]) }, normals: Mat4::IDENTITY, texture: None });
        }
        let tlas = Tlas::build(&instances);
        let glass = self.objects.iter().any(|o| !o.hidden && o.finish == 4);
        let scene = Scene::new(&tlas, &things, Sky::day([0.0, 0.0, 1.0], [0.45, -0.5, 0.72]), if glass { 8 } else { 5 });
        let cam = crate::g3d::path::Camera { eye: if v.ortho { math::add(v.eye, math::scale(v.back, v.behind)) } else { v.eye }, right: v.right, up: v.up, back: v.back, tan_half: libm::tanf(FOV / 2.0), ortho: v.ortho.then_some(v.half_h), lens: 0.0, focus: 1.0 };
        self.picture.reproject = true;
        self.picture.look = look;
        let before = self.picture.shown;
        self.picture.step(&scene, &cam, size, key, SAMPLES, &crate::g3d::post::Develop::new(0.8), &mut self.traced, (w, h), &crate::cpu::now_us, SLICE_US);
        if before < 4 && self.picture.shown == 4 {
            let p = &self.picture;
            kprintln!("3d editor: rendered {}x{}: 4 samples, {} rays in {} ms of tracing ({}) and {} ms taking the grain out, on {} core(s)", size.0, size.1, p.rays(), p.trace_us / 1000, p.speed(), p.filter_us / 1000, crate::smp::threads());
        }
        frame.px.copy_from_slice(&self.traced);
    }

    fn draw_scene(&self, t: &mut Target, vpt: &Viewport, v: &View) {
        // The light comes from over the viewer's left shoulder.
        let light = math::normalize(math::add(math::add(math::scale(v.right, -0.35), math::scale(v.up, 0.55)), math::scale(v.back, 0.75)));
        let lines = LineShader { mvp: v.vp };
        // The things.
        if !self.wire {
            for o in self.objects.iter().filter(|o| !o.hidden) {
                let Some((mesh, _)) = &o.cache else { continue };
                let model = o.model();
                let shader = Lit { mvp: v.vp.mul(&model), model, normals: o.normals(), light, eye: v.eye, colour: col4(o.colour, 1.0)[..3].try_into().unwrap_or([0.8; 3]), texture: None, ambient: 0.32, shine: 0.22 };
                g3d::draw(t, vpt, &Pipeline { cull: Cull::None, ..Pipeline::SOLID }, &shader, &mesh.vertices, Some(&mesh.indices));
            }
        }
        // The floor's grid: on the ground, or on the plane facing a straight-on side view.
        let (gu, gv, plane) = match self.cam.named {
            Some("Front") | Some("Back") => (0usize, 2usize, true),
            Some("Right") | Some("Left") => (1, 2, true),
            _ => (0, 1, false),
        };
        let step = if self.cam.dist < 30.0 { 1.0 } else if self.cam.dist < 300.0 { 10.0 } else { 100.0 };
        let n = 20i32;
        let mut grid: Vec<LV> = Vec::new();
        let mut axis_lines: Vec<LV> = Vec::new();
        let unit = |k: usize, s: f32| -> V3 { core::array::from_fn(|i| if i == k { s } else { 0.0 }) };
        for i in -n..=n {
            let s = i as f32 * step;
            let e = n as f32 * step;
            for (dir, other) in [(gu, gv), (gv, gu)] {
                let a = math::add(unit(other, s), unit(dir, -e));
                let b = math::add(unit(other, s), unit(dir, e));
                if i == 0 {
                    let c = col4(AXIS_COL[dir], 1.0);
                    axis_lines.extend_from_slice(&[LV { p: a, c }, LV { p: b, c }]);
                } else {
                    let c = if i % 10 == 0 { col4(0x6A6A6E, 1.0) } else { col4(0x535357, 1.0) };
                    grid.extend_from_slice(&[LV { p: a, c }, LV { p: b, c }]);
                }
            }
        }
        let _ = plane;
        // (Pushed back a little: grid lines lying on a face stay under it.)
        let over = Pipeline { depth_bias: -v.bias, ..Pipeline::OVERLAY_LINES };
        g3d::draw(t, vpt, &over, &lines, &grid, None);
        g3d::draw(t, vpt, &Pipeline { line_width: 2.0, ..over }, &lines, &axis_lines, None);
        // Edges: chosen things' outlines; everything's edges in the wireframe view; the
        // edited thing's points and edges.
        let mut edge_lines: Vec<LV> = Vec::new();
        let mut chosen_lines: Vec<LV> = Vec::new();
        let mut origins: Vec<LV> = Vec::new();
        for (i, o) in self.objects.iter().enumerate().filter(|(_, o)| !o.hidden) {
            let Some((_, edges)) = &o.cache else { continue };
            let m = o.model();
            let wpts: Vec<V3> = o.poly.pts.iter().map(|&p| m.point(p)).collect();
            let editing = self.edit && self.active == Some(i);
            if editing {
                for e in edges {
                    let both = o.vsel.get(e.a as usize).copied().unwrap_or(false) && o.vsel.get(e.b as usize).copied().unwrap_or(false);
                    let c = if both { col4(0xFFA040, 1.0) } else { col4(0x101010, 1.0) };
                    let list = if both { &mut chosen_lines } else { &mut edge_lines };
                    list.extend_from_slice(&[LV { p: wpts[e.a as usize], c }, LV { p: wpts[e.b as usize], c }]);
                }
                continue;
            }
            if self.wire {
                let c = if o.selected { col4(if self.active == Some(i) { ACTIVE_OUTLINE } else { OUTLINE }, 1.0) } else { col4(0xB4B4B8, 1.0) };
                for e in edges {
                    edge_lines.extend_from_slice(&[LV { p: wpts[e.a as usize], c }, LV { p: wpts[e.b as usize], c }]);
                }
                continue;
            }
            if !o.selected {
                continue;
            }
            // The outline: edges between a face turned towards the viewer and one turned
            // away, and edges with a face on one side only.
            let normals: Vec<V3> = o.poly.faces.iter().map(|f| poly_normal(&wpts, f)).collect();
            let c = col4(if self.active == Some(i) { ACTIVE_OUTLINE } else { OUTLINE }, 1.0);
            for e in edges {
                let (pa, pb) = (wpts[e.a as usize], wpts[e.b as usize]);
                let rim = if e.f2 == NONE {
                    true
                } else {
                    let towards = if v.ortho { v.back } else { math::sub(v.eye, math::scale(math::add(pa, pb), 0.5)) };
                    (math::dot(normals[e.f1 as usize], towards) > 0.0) != (math::dot(normals[e.f2 as usize], towards) > 0.0)
                };
                if rim {
                    chosen_lines.extend_from_slice(&[LV { p: pa, c }, LV { p: pb, c }]);
                }
            }
            origins.push(LV { p: o.loc, c });
        }
        let edges_pipe = Pipeline { depth_bias: v.bias, ..Pipeline::OVERLAY_LINES };
        g3d::draw(t, vpt, &edges_pipe, &lines, &edge_lines, None);
        g3d::draw(t, vpt, &Pipeline { line_width: 2.0, ..edges_pipe }, &lines, &chosen_lines, None);
        g3d::draw(t, vpt, &Pipeline { topology: Topology::PointList, point_size: 5.0, depth_test: false, ..edges_pipe }, &lines, &origins, None);
        // The edited thing: its chosen faces tinted, and its points.
        if let Some(o) = self.active.filter(|_| self.edit).and_then(|a| self.objects.get(a)).filter(|o| !o.hidden) {
            let m = o.model();
            let chosen = o.poly.chosen_faces(&o.vsel);
            if !chosen.is_empty() && !self.wire {
                let part = Poly { pts: o.poly.pts.clone(), faces: chosen.iter().map(|&f| o.poly.faces[f].clone()).collect() }.to_mesh(false);
                let tint = FlatShader { mvp: v.vp.mul(&m), colour: col4(0xFFA040, 0.28) };
                let p = Pipeline { cull: Cull::None, depth_write: false, depth_compare: Compare::LessOrEqual, blend: Blend::Alpha, depth_bias: v.bias, ..Pipeline::SOLID };
                g3d::draw(t, vpt, &p, &tint, &part.vertices, Some(&part.indices));
            }
            let (mut dots, mut lit): (Vec<LV>, Vec<LV>) = (Vec::new(), Vec::new());
            for (i, &p) in o.poly.pts.iter().enumerate() {
                if o.vsel.get(i).copied().unwrap_or(false) {
                    lit.push(LV { p: m.point(p), c: col4(0xFFA040, 1.0) });
                } else {
                    dots.push(LV { p: m.point(p), c: col4(0x101010, 1.0) });
                }
            }
            let pts = Pipeline { topology: Topology::PointList, point_size: 5.0, depth_bias: v.bias * 2.0, depth_test: !self.wire, ..Pipeline::OVERLAY_LINES };
            g3d::draw(t, vpt, &pts, &lines, &dots, None);
            g3d::draw(t, vpt, &Pipeline { point_size: 6.0, ..pts }, &lines, &lit, None);
        }
        // The tool's handles, over everything.
        self.draw_gizmo(t, vpt, v);
    }

    /// Where the handles are: the pivot, their length in the world, and the axes.
    fn gizmo(&self, v: &View) -> Option<(V3, f32, [V3; 3], Kind)> {
        let kind = match self.tool {
            Tool::Select => return None,
            Tool::Move => Kind::Move,
            Tool::Rotate => Kind::Rotate,
            Tool::Scale => Kind::Scale,
        };
        if self.transform.as_ref().is_some_and(|t| t.by_key) {
            return None;
        }
        let pivot = self.pivot()?;
        let px = (v.rect.w.min(v.rect.h) as f32 * 0.12).clamp(55.0, 110.0);
        Some((pivot, v.wpp(pivot) * px, self.axes(kind), kind))
    }

    fn draw_gizmo(&self, t: &mut Target, vpt: &Viewport, v: &View) {
        let Some((pivot, len, axes, kind)) = self.gizmo(v) else { return };
        let lines = LineShader { mvp: v.vp };
        let flat = Pipeline { depth_test: false, depth_write: false, ..Pipeline::OVERLAY_LINES };
        let dragging = self.transform.as_ref().map(|t| t.axis.map(Handle::Axis).unwrap_or(Handle::Centre));
        let lit = |h: Handle| self.hot == Some(h) || dragging == Some(h);
        let colour = |i: usize| col4(if lit(Handle::Axis(i)) { HOT } else { AXIS_COL[i] }, 1.0);
        let mut ls: Vec<LV> = Vec::new();
        let mut ends: Vec<LV> = Vec::new();
        for i in 0..3 {
            let c = colour(i);
            match kind {
                Kind::Rotate => {
                    let (u, w) = perpendicular(axes[i]);
                    for k in 0..48 {
                        let a0 = core::f32::consts::TAU * k as f32 / 48.0;
                        let a1 = core::f32::consts::TAU * (k + 1) as f32 / 48.0;
                        let p = |a: f32| math::add(pivot, math::scale(math::add(math::scale(u, libm::cosf(a)), math::scale(w, libm::sinf(a))), len * 0.9));
                        ls.extend_from_slice(&[LV { p: p(a0), c }, LV { p: p(a1), c }]);
                    }
                }
                _ => {
                    let tip = math::add(pivot, math::scale(axes[i], len));
                    ls.extend_from_slice(&[LV { p: math::add(pivot, math::scale(axes[i], len * 0.18)), c }, LV { p: tip, c }]);
                    if kind == Kind::Scale {
                        ends.push(LV { p: tip, c });
                    }
                }
            }
        }
        g3d::draw(t, vpt, &Pipeline { line_width: 3.0, ..flat }, &lines, &ls, None);
        if kind == Kind::Move {
            // Arrowheads: small cones along each axis.
            let cone = Poly::cone(12).to_mesh(false);
            for i in 0..3 {
                let place = Mat4::translate(math::add(pivot, math::scale(axes[i], len))).mul(&basis_z(axes[i])).mul(&Mat4::scale([len * 0.07, len * 0.07, len * 0.1]));
                let shader = FlatShader { mvp: v.vp.mul(&place), colour: colour(i) };
                g3d::draw(t, vpt, &Pipeline { cull: Cull::None, depth_test: false, depth_write: false, ..Pipeline::SOLID }, &shader, &cone.vertices, Some(&cone.indices));
            }
        }
        g3d::draw(t, vpt, &Pipeline { topology: Topology::PointList, point_size: 11.0, ..flat }, &lines, &ends, None);
        if kind != Kind::Rotate {
            let c = col4(if lit(Handle::Centre) { HOT } else { 0xF0F0F0 }, 1.0);
            g3d::draw(t, vpt, &Pipeline { topology: Topology::PointList, point_size: 12.0, ..flat }, &lines, &[LV { p: pivot, c }], None);
        }
    }

    /// The handle under the pointer, if any.
    fn handle_at(&self, x: i32, y: i32) -> Option<Handle> {
        let v = self.view?;
        let (pivot, len, axes, kind) = self.gizmo(&v)?;
        let (x, y) = (x as f32, y as f32);
        let mut best: Option<(f32, Handle)> = None;
        let mut consider = |d: f32, h: Handle| {
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, h));
            }
        };
        if kind != Kind::Rotate {
            if let Some(c) = v.project(pivot) {
                consider(libm::hypotf(c.0 - x, c.1 - y) - 3.0, Handle::Centre);
            }
        }
        for i in 0..3 {
            match kind {
                Kind::Rotate => {
                    let (u, w) = perpendicular(axes[i]);
                    let pts: Vec<(f32, f32)> = (0..=48)
                        .filter_map(|k| {
                            let a = core::f32::consts::TAU * k as f32 / 48.0;
                            v.project(math::add(pivot, math::scale(math::add(math::scale(u, libm::cosf(a)), math::scale(w, libm::sinf(a))), len * 0.9))).map(|p| (p.0, p.1))
                        })
                        .collect();
                    let d = pts.windows(2).map(|s| seg_dist(x, y, s[0], s[1])).fold(f32::MAX, f32::min);
                    consider(d, Handle::Axis(i));
                }
                _ => {
                    if let (Some(a), Some(b)) = (v.project(math::add(pivot, math::scale(axes[i], len * 0.18))), v.project(math::add(pivot, math::scale(axes[i], len * 1.05)))) {
                        consider(seg_dist(x, y, (a.0, a.1), (b.0, b.1)), Handle::Axis(i));
                    }
                }
            }
        }
        best.filter(|b| b.0 < 9.0).map(|b| b.1)
    }

    // ---- layout -------------------------------------------------------------------------------

    fn view_rect(r: Rect) -> Rect {
        Rect::new(r.x, r.y + BAR_H, (r.w - SIDE_W).max(1), (r.h - BAR_H - STATUS_H).max(1))
    }

    fn side_rect(r: Rect) -> Rect {
        Rect::new(r.x + r.w - SIDE_W, r.y + BAR_H, SIDE_W, (r.h - BAR_H - STATUS_H).max(1))
    }

    /// The toolbar's buttons (drawn too when a canvas is given).
    fn toolbar(&self, r: Rect, mut c: Option<&mut Canvas>) -> Vec<(Rect, Btn)> {
        let items: [(Option<Btn>, &str, bool); 15] = [
            (Some(Btn::Object), "Object", !self.edit),
            (Some(Btn::Edit), "Edit", self.edit),
            (None, "", false),
            (Some(Btn::Add), "Add", self.popup == Some(Popup::Add)),
            (None, "", false),
            (Some(Btn::Tool(Tool::Select)), "Select", self.tool == Tool::Select),
            (Some(Btn::Tool(Tool::Move)), "Move", self.tool == Tool::Move),
            (Some(Btn::Tool(Tool::Rotate)), "Rotate", self.tool == Tool::Rotate),
            (Some(Btn::Tool(Tool::Scale)), "Scale", self.tool == Tool::Scale),
            (None, "", false),
            (Some(Btn::Undo), "Undo", false),
            (Some(Btn::Redo), "Redo", false),
            (None, "", false),
            (Some(Btn::Open), "Open", self.popup == Some(Popup::Open)),
            (Some(Btn::Save), "Save", false),
        ];
        if let Some(c) = c.as_deref_mut() {
            c.fill_rect(r.x, r.y, r.w, BAR_H, BG_BAR);
        }
        let mut out = Vec::new();
        let mut x = r.x + 10;
        let y = r.y + 8;
        let mut extra: Vec<(Option<Btn>, &str, bool)> = items.to_vec();
        extra.push((Some(Btn::Print), "3D print", false));
        extra.push((Some(Btn::Picture), "Save picture", false));
        for (b, label, on) in extra {
            let Some(b) = b else {
                x += 10;
                continue;
            };
            let w = text_width(label, Size::Small, false) + 26;
            let rect = Rect::new(x, y, w, BAR_H - 16);
            if let Some(c) = c.as_deref_mut() {
                // Object and Edit are one control with two halves.
                c.round_rect(rect.x, rect.y, rect.w, rect.h, 8, if on { BTN_ON } else { BTN });
                c.text(rect.x + 13, rect.y + 7, label, Size::Small, on, INK);
            }
            out.push((rect, b));
            x += w + if b == Btn::Object { 2 } else { 6 };
        }
        out
    }

    /// The view's own buttons, at its top left.
    fn view_buttons(&self, v: Rect) -> Vec<(Rect, ViewBtn, &'static str, bool)> {
        let mut out = Vec::new();
        let mut x = v.x + 10;
        for (b, label, on) in [(ViewBtn::Solid, "Solid", !self.wire && !self.rendered), (ViewBtn::Wire, "Wireframe", self.wire && !self.rendered), (ViewBtn::Rendered, "Rendered", self.rendered), (ViewBtn::Ortho, if self.cam.ortho { "Orthographic" } else { "Perspective" }, false), (ViewBtn::Frame, "Show all", false), (ViewBtn::Drop, if self.falling.is_some() { "Stop" } else { "Drop" }, self.falling.is_some())] {
            let w = text_width(label, Size::Small, false) + 20;
            out.push((Rect::new(x, v.y + 8, w, 28), b, label, on));
            x += w + if matches!(b, ViewBtn::Solid | ViewBtn::Wire) { 2 } else { 8 };
        }
        out
    }

    /// The axis balls in the view's top right corner: where each is, its axis and side.
    fn nav_balls(&self, v: &View) -> Vec<(f32, f32, f32, usize, bool)> {
        let (cx, cy) = ((v.rect.x + v.rect.w - 62) as f32, (v.rect.y + 62) as f32);
        let mut out = Vec::new();
        for k in 0..3 {
            for pos in [true, false] {
                let a: V3 = core::array::from_fn(|i| if i == k { if pos { 1.0 } else { -1.0 } } else { 0.0 });
                out.push((cx + math::dot(a, v.right) * 40.0, cy - math::dot(a, v.up) * 40.0, math::dot(a, v.back), k, pos));
            }
        }
        out.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(core::cmp::Ordering::Equal));
        out
    }

    /// The side panel: the things in the scene, then the chosen thing's settings (or the
    /// edit operations). Drawn too when a canvas is given.
    fn panel(&self, s: Rect, mut c: Option<&mut Canvas>) -> Vec<(Rect, Item)> {
        let mut out = Vec::new();
        let pad = 14;
        let inner = s.w - 2 * pad;
        let mut y = s.y + 12;
        if let Some(c) = c.as_deref_mut() {
            c.fill_rect(s.x, s.y, s.w, s.h, BG_PANEL);
            c.fill_rect(s.x, s.y, 1, s.h, rgb(24, 25, 28));
            c.text(s.x + pad, y, "Scene", Size::Small, true, DIM);
        }
        y += 26;
        // (Fewer rows of things on a low screen, so the chosen thing's settings still fit.)
        let rows = (((s.h - 500) / ROW_H).clamp(3, 8)) as usize;
        let first = self.outliner_top.min(self.objects.len().saturating_sub(1));
        for (i, o) in self.objects.iter().enumerate().skip(first).take(rows) {
            let row = Rect::new(s.x + 8, y, s.w - 16, ROW_H - 2);
            let eye = Rect::new(row.x + row.w - 30, row.y, 30, row.h);
            if let Some(c) = c.as_deref_mut() {
                if o.selected {
                    c.round_rect(row.x, row.y, row.w, row.h, 6, if self.active == Some(i) { rgb(64, 88, 128) } else { rgb(54, 62, 78) });
                }
                let name = crate::photos::ellipsize(&o.name, row.w - 60, Size::Small, self.active == Some(i));
                c.text(row.x + 26, row.y + 5, &name, Size::Small, self.active == Some(i), if o.hidden { DIM } else { INK });
                // A small square of its colour, and the eye.
                c.round_rect(row.x + 6, row.y + 7, 12, 12, 3, o.colour);
                let ex = eye.x + 15;
                let ey = eye.y + 13;
                if o.hidden {
                    c.line_thick(ex - 7, ey, ex + 7, ey, 2, DIM);
                } else {
                    c.circle(ex, ey, 7, INK);
                    c.circle(ex, ey, 5, if o.selected { rgb(64, 88, 128) } else { BG_PANEL });
                    c.circle(ex, ey, 3, INK);
                }
            }
            out.push((eye, Item::Eye(i)));
            out.push((row, Item::Row(i)));
            y += ROW_H;
        }
        if self.objects.len() > rows {
            if let Some(c) = c.as_deref_mut() {
                c.text(s.x + pad, y + 2, &format!("{} things (wheel for more)", self.objects.len()), Size::Small, false, DIM);
            }
            y += 24;
        } else if self.objects.is_empty() {
            if let Some(c) = c.as_deref_mut() {
                c.text(s.x + pad, y, "Nothing here: Add puts something in", Size::Small, false, DIM);
            }
            y += 24;
        }
        y += 10;
        if let Some(c) = c.as_deref_mut() {
            c.fill_rect(s.x + pad, y, inner, 1, rgb(60, 62, 68));
        }
        y += 14;
        let Some(a) = self.active.filter(|&a| a < self.objects.len()) else { return out };
        let o = &self.objects[a];
        if self.edit {
            let chosen = o.vsel.iter().filter(|&&s| s).count();
            let faces = o.poly.chosen_faces(&o.vsel).len();
            if let Some(c) = c.as_deref_mut() {
                c.text(s.x + pad, y, &crate::photos::ellipsize(&format!("Editing {}", o.name), inner, Size::Small, true), Size::Small, true, INK);
                c.text(s.x + pad, y + 24, &format!("{} of {} points chosen, {} whole face{}", chosen, o.poly.pts.len(), faces, if faces == 1 { "" } else { "s" }), Size::Small, false, DIM);
            }
            y += 56;
            let ops = [(Op::SelectAll, if chosen > 0 { "Choose none" } else { "Choose all" }), (Op::Extrude, "Extrude"), (Op::Subdivide, "Subdivide"), (Op::Merge, "Merge"), (Op::Flip, "Flip faces"), (Op::Delete, "Delete")];
            let bw = (inner - 8) / 2;
            for (k, (op, label)) in ops.iter().enumerate() {
                let rect = Rect::new(s.x + pad + (k as i32 % 2) * (bw + 8), y + (k as i32 / 2) * 38, bw, 30);
                if let Some(c) = c.as_deref_mut() {
                    c.round_rect(rect.x, rect.y, rect.w, rect.h, 8, BTN);
                    c.text_centered(rect.x + rect.w / 2, rect.y + 7, label, Size::Small, false, INK);
                }
                out.push((rect, Item::Op(*op)));
            }
            y += 3 * 38 + 10;
            if let Some(c) = c.as_deref_mut() {
                for line in ["Click a point, or a face for its", "points; Shift adds; B draws a box.", "E pulls the chosen faces out: move", "the pointer, click to put them down.", "G R S move, turn or resize points.", "Tab goes back to Object mode."] {
                    c.text(s.x + pad, y, line, Size::Small, false, DIM);
                    y += 21;
                }
            }
            return out;
        }
        if !o.selected {
            if let Some(c) = c.as_deref_mut() {
                c.text(s.x + pad, y, "Click a thing to see its settings", Size::Small, false, DIM);
            }
            return out;
        }
        // The name.
        let field = |c: &mut Canvas, rect: Rect, f: Field, letter: &str, letter_col: u32, value: &str| {
            let typing = self.typing.as_ref().filter(|t| t.0 == f);
            c.round_rect(rect.x, rect.y, rect.w, rect.h, 6, if typing.is_some() { rgb(90, 94, 104) } else { BTN });
            if let Some((_, text, true)) = typing {
                // The old value, shown chosen: typing replaces it.
                let tw = text_width(text, Size::Small, false);
                let x = if letter.is_empty() { rect.x + 8 } else { rect.x + rect.w - 10 - tw };
                c.round_rect(x, rect.y + 5, tw + 4, rect.h - 10, 4, BTN_ON);
            }
            if !letter.is_empty() {
                c.text(rect.x + 8, rect.y + 6, letter, Size::Small, true, letter_col);
            }
            let shown = typing.map(|t| if t.2 { t.1.clone() } else { format!("{}|", t.1) }).unwrap_or_else(|| String::from(value));
            let tw = text_width(&shown, Size::Small, false);
            let x = if letter.is_empty() { rect.x + 10 } else { rect.x + rect.w - 8 - tw };
            c.text(x, rect.y + 6, &crate::photos::ellipsize(&shown, rect.w - 20, Size::Small, false), Size::Small, false, INK);
        };
        let name_r = Rect::new(s.x + pad, y, inner, 30);
        if let Some(c) = c.as_deref_mut() {
            field(c, name_r, Field::Name, "", 0, &o.name);
        }
        out.push((name_r, Item::Field(Field::Name)));
        y += 42;
        let fw = (inner - 12) / 3;
        for (label, which, vals) in [("Location", 0, o.loc), ("Rotation", 1, o.rot.map(|r| r.to_degrees())), ("Scale", 2, o.scale)] {
            if let Some(c) = c.as_deref_mut() {
                c.text(s.x + pad, y, label, Size::Small, false, DIM);
            }
            y += 22;
            for k in 0..3 {
                let rect = Rect::new(s.x + pad + k as i32 * (fw + 6), y, fw, 30);
                let f = match which {
                    0 => Field::Loc(k),
                    1 => Field::Rot(k),
                    _ => Field::Scale(k),
                };
                if let Some(c) = c.as_deref_mut() {
                    // (+ 0.0 makes -0.0 read as 0.)
                    let text = if which == 1 { format!("{:.1}\u{b0}", vals[k] + 0.0) } else { format!("{:.3}", vals[k] + 0.0) };
                    field(c, rect, f, ["X", "Y", "Z"][k], AXIS_COL[k], &text);
                }
                out.push((rect, Item::Field(f)));
            }
            y += 40;
        }
        if let Some(c) = c.as_deref_mut() {
            c.text(s.x + pad, y, "Colour", Size::Small, false, DIM);
        }
        y += 22;
        let sw = (inner - 7 * 6) / 8;
        for (k, &col) in PALETTE.iter().enumerate() {
            let rect = Rect::new(s.x + pad + k as i32 * (sw + 6), y, sw, sw);
            if let Some(c) = c.as_deref_mut() {
                if o.colour == col {
                    c.round_rect(rect.x - 2, rect.y - 2, rect.w + 4, rect.h + 4, 8, INK);
                }
                c.round_rect(rect.x, rect.y, rect.w, rect.h, 6, col);
            }
            out.push((rect, Item::Colour(k)));
        }
        y += sw + 14;
        let bw = (inner - 8) / 2;
        let smooth = Rect::new(s.x + pad, y, inner, 30);
        if let Some(c) = c.as_deref_mut() {
            c.round_rect(smooth.x, smooth.y, smooth.w, smooth.h, 8, if o.smooth { BTN_ON } else { BTN });
            c.text_centered(smooth.x + smooth.w / 2, smooth.y + 7, if o.smooth { "Smooth faces (on)" } else { "Smooth faces (off)" }, Size::Small, false, INK);
        }
        out.push((smooth, Item::Smooth));
        y += 38;
        // What it's made of: a click goes on to the next.
        let finish = Rect::new(s.x + pad, y, inner, 30);
        if let Some(c) = c.as_deref_mut() {
            c.round_rect(finish.x, finish.y, finish.w, finish.h, 8, BTN);
            c.text(finish.x + 12, finish.y + 7, "Made of", Size::Small, false, DIM);
            let name = FINISHES[o.finish.min(FINISHES.len() - 1)];
            c.text(finish.x + finish.w - 12 - text_width(name, Size::Small, true), finish.y + 7, name, Size::Small, true, INK);
        }
        out.push((finish, Item::Finish));
        y += 38;
        // Fewer triangles, the shape kept (quadric error metrics): for big models.
        let simplify = Rect::new(s.x + pad, y, inner, 30);
        if let Some(c) = c.as_deref_mut() {
            c.round_rect(simplify.x, simplify.y, simplify.w, simplify.h, 8, BTN);
            c.text(simplify.x + 12, simplify.y + 7, "Simplify", Size::Small, false, INK);
            let n = format!("{} triangles", o.poly.triangles());
            c.text(simplify.x + simplify.w - 12 - text_width(&n, Size::Small, false), simplify.y + 7, &n, Size::Small, false, DIM);
        }
        out.push((simplify, Item::Simplify));
        y += 38;
        for (k, (item, label)) in [(Item::Duplicate, "Copy"), (Item::Delete, "Delete")].iter().enumerate() {
            let rect = Rect::new(s.x + pad + k as i32 * (bw + 8), y, bw, 30);
            if let Some(c) = c.as_deref_mut() {
                c.round_rect(rect.x, rect.y, rect.w, rect.h, 8, BTN);
                c.text_centered(rect.x + rect.w / 2, rect.y + 7, label, Size::Small, false, INK);
            }
            out.push((rect, *item));
        }
        out
    }

    fn popup_items(&self, r: Rect) -> Vec<(Rect, PopItem, String)> {
        let bar = self.toolbar(r, None);
        let mut out = Vec::new();
        match self.popup {
            Some(Popup::Add) => {
                let b = bar.iter().find(|b| b.1 == Btn::Add).map(|b| b.0).unwrap_or(r);
                for (k, name) in PRIMITIVES.iter().enumerate() {
                    out.push((Rect::new(b.x, b.y + b.h + 6 + k as i32 * 34, 190, 34), PopItem::Add(k), String::from(*name)));
                }
            }
            Some(Popup::Open) => {
                let b = bar.iter().find(|b| b.1 == Btn::Open).map(|b| b.0).unwrap_or(r);
                let w = 340;
                out.push((Rect::new(b.x, b.y + b.h + 6, w, 34), PopItem::NewScene, String::from("New empty scene")));
                for (k, f) in self.files.iter().enumerate().take(14) {
                    out.push((Rect::new(b.x, b.y + b.h + 6 + (k as i32 + 1) * 34, w, 34), PopItem::File(k), f.1.name.clone()));
                }
            }
            None => {}
        }
        out
    }

    // ---- drawing --------------------------------------------------------------------------------

    pub fn draw(&mut self, c: &mut Canvas, r: Rect) {
        let v = Self::view_rect(r);
        if self.dirty || self.frame.w != v.w as usize || self.frame.h != v.h as usize || self.view.is_none_or(|old| old.rect.x != v.x || old.rect.y != v.y) {
            self.render(v);
            self.dirty = false;
        }
        c.blit(&self.frame, v.x, v.y);
        // The view's name and the chosen thing, as Blender writes them.
        let vw = self.view;
        let named = match (self.cam.named, self.cam.ortho) {
            (Some(n), true) => format!("{} Orthographic", n),
            (_, true) => String::from("User Orthographic"),
            _ => String::from("User Perspective"),
        };
        for (rect, _, label, on) in self.view_buttons(v) {
            c.round_rect_alpha(rect.x, rect.y, rect.w, rect.h, 7, if on { BTN_ON } else { rgb(30, 31, 35) }, 210);
            c.text(rect.x + 10, rect.y + 6, label, Size::Small, on, INK);
        }
        c.text(v.x + 12, v.y + 46, &named, Size::Small, false, INK);
        let sub = match self.active.and_then(|a| self.objects.get(a)) {
            Some(o) if self.edit => format!("Edit mode  \u{b7}  {}", o.name),
            Some(o) if o.selected => o.name.clone(),
            _ => String::new(),
        };
        c.text(v.x + 12, v.y + 66, &sub, Size::Small, false, DIM);
        if let Some(vw) = vw {
            let (cx, cy) = (v.x + v.w - 62, v.y + 62);
            c.circle_alpha(cx, cy, 54, rgb(20, 20, 22), 70);
            for (x, y, depth, k, pos) in self.nav_balls(&vw) {
                let col = AXIS_COL[k];
                if pos {
                    c.line_thick(cx, cy, x as i32, y as i32, 2, col);
                    c.circle(x as i32, y as i32, 10, col);
                    c.text_centered(x as i32, y as i32 - 8, ["X", "Y", "Z"][k], Size::Small, true, rgb(20, 20, 24));
                } else {
                    c.circle_alpha(x as i32, y as i32, 8, col, if depth > 0.0 { 200 } else { 110 });
                }
            }
        }
        if let Some(Drag::Box(a, b)) = self.drag {
            let (x0, y0, x1, y1) = (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1));
            c.fill_rect_alpha(x0, y0, x1 - x0, y1 - y0, 0xFFFFFF, 30);
            c.outline_rect(x0, y0, x1 - x0, y1 - y0, 0xFFFFFF);
        } else if self.box_armed {
            c.text(v.x + 12, v.y + v.h - 28, "Drag a box round what to choose", Size::Small, true, INK);
        }
        self.toolbar(r, Some(c));
        self.panel(Self::side_rect(r), Some(c));
        // The status line.
        let sy = r.y + r.h - STATUS_H;
        c.fill_rect(r.x, sy, r.w, STATUS_H, BG_BAR);
        let tris: usize = self.objects.iter().filter(|o| !o.hidden).map(|o| o.poly.triangles()).sum();
        let right = if self.rendered {
            format!("{} triangles  \u{b7}  rendered: {}  \u{b7}  {}", tris, self.picture.progress(), self.picture.speed())
        } else {
            format!("{} thing{}, {} triangles  \u{b7}  {}.{} ms a picture", self.objects.len(), if self.objects.len() == 1 { "" } else { "s" }, tris, self.took_us / 1000, self.took_us % 1000 / 100)
        };
        let rw = text_width(&right, Size::Small, false);
        c.text(r.x + r.w - rw - 14, sy + 7, &right, Size::Small, false, DIM);
        let hint = if let Some(t) = &self.transform {
            let typed = if t.typed.is_empty() { String::new() } else { format!("  [{}]", t.typed) };
            if t.by_key {
                format!("{}{}   \u{b7}   X, Y or Z: one direction   \u{b7}   type a number   \u{b7}   Enter or click: done   \u{b7}   Esc: back", t.shown, typed)
            } else {
                t.shown.clone()
            }
        } else if let Some(f) = self.falling.as_ref().filter(|f| f.ran > 2.0 || self.message.is_none()) {
            let n = f.world.bodies.iter().filter(|b| b.moves()).count();
            format!("Dropping: {} of {} still moving   \u{b7}   {}.{} ms a step of the physics   \u{b7}   Stop (above the view) leaves them where they are   \u{b7}   Undo puts them back", f.world.stats.awake, n, f.step_us as u32 / 1000, f.step_us as u32 % 1000 / 100)
        } else if let Some((m, _)) = &self.message {
            m.clone()
        } else if self.edit {
            String::from("Click: choose a point or face   \u{b7}   Shift: add   \u{b7}   A: all   \u{b7}   B: box   \u{b7}   E: extrude   \u{b7}   G R S   \u{b7}   Tab: Object mode")
        } else {
            String::from("Click: choose   \u{b7}   Drag: turn the view   \u{b7}   Shift+drag: move it   \u{b7}   Wheel: nearer   \u{b7}   G R S   \u{b7}   Shift+D: copy   \u{b7}   Tab: edit points")
        };
        c.text(r.x + 14, sy + 7, &crate::photos::ellipsize(&hint, r.w - rw - 44, Size::Small, false), Size::Small, false, INK);
        // A menu that's open, on top.
        let items = self.popup_items(r);
        if let Some(first) = items.first() {
            let last = items.last().map(|i| i.0).unwrap_or(first.0);
            let (x, y, w, h) = (first.0.x - 6, first.0.y - 6, first.0.w + 12, last.y + last.h - first.0.y + 12);
            c.shadow(x, y, w, h, 10, 12, 120);
            c.round_rect(x, y, w, h, 10, rgb(50, 52, 58));
            for (rect, item, label) in &items {
                if rect.contains(self.pointer.0, self.pointer.1) {
                    c.round_rect(rect.x, rect.y, rect.w, rect.h, 7, BTN_ON);
                }
                c.text(rect.x + 12, rect.y + 8, &crate::photos::ellipsize(label, rect.w - 24, Size::Small, false), Size::Small, *item == PopItem::NewScene, INK);
            }
            if self.popup == Some(Popup::Open) && self.files.is_empty() {
                c.text(first.0.x + 12, first.0.y + 44, "No STL or OBJ files in Theos storage", Size::Small, false, DIM);
            }
        }
    }

    // ---- the mouse ------------------------------------------------------------------------------

    /// Every mouse event over the editor (and every one while it holds the mouse): position,
    /// buttons now and before (1 left, 2 right, 4 middle).
    pub fn on_mouse(&mut self, x: i32, y: i32, buttons: u8, prev: u8, r: Rect, storage: &mut Storage, usb: &mut Usb) -> bool {
        let pressed = buttons & !prev;
        let moved = (x, y) != self.pointer;
        self.pointer = (x, y);
        let v = Self::view_rect(r);
        // A menu takes the next click, wherever it is.
        if self.popup.is_some() {
            if pressed == 0 {
                return moved;
            }
            let hit = self.popup_items(r).into_iter().find(|i| i.0.contains(x, y)).map(|i| i.1);
            self.popup = None;
            match hit {
                Some(PopItem::Add(k)) => self.add_primitive(k),
                Some(PopItem::NewScene) => {
                    self.remember();
                    self.new_scene();
                    self.objects.clear();
                    self.active = None;
                    self.untouched = false;
                    self.say(String::from("A new, empty scene (Ctrl+Z brings the last one back)"));
                }
                Some(PopItem::File(k)) => self.open_file(k, storage, usb),
                None => {}
            }
            self.dirty = true;
            return true;
        }
        // A transform started with a key follows the pointer until a click.
        if self.transform.as_ref().is_some_and(|t| t.by_key) {
            if pressed & 1 != 0 {
                self.finish_transform();
                return true;
            }
            if pressed & 6 != 0 {
                self.cancel_transform();
                return true;
            }
            if moved {
                self.update_transform();
                return true;
            }
            return false;
        }
        // Dragging a handle.
        if self.transform.is_some() {
            if buttons & 1 == 0 {
                self.finish_transform();
                return true;
            }
            if moved {
                self.update_transform();
            }
            return moved;
        }
        if let Some(d) = self.drag {
            return self.on_drag(d, x, y, buttons);
        }
        if pressed != 0 {
            if let Some((f, _, _)) = self.typing {
                let over = self.panel(Self::side_rect(r), None).iter().any(|i| i.1 == Item::Field(f) && i.0.contains(x, y));
                if !over {
                    self.commit_typing();
                }
            }
            if pressed & 1 != 0 {
                if let Some(b) = self.toolbar(r, None).into_iter().find(|b| b.0.contains(x, y)).map(|b| b.1) {
                    self.toolbar_press(b, storage, usb);
                    return true;
                }
                if Self::side_rect(r).contains(x, y) {
                    return self.panel_press(x, y, r);
                }
            }
            if v.contains(x, y) {
                if pressed & 1 != 0 {
                    if let Some(b) = self.view_buttons(v).into_iter().find(|b| b.0.contains(x, y)).map(|b| b.1) {
                        match b {
                            ViewBtn::Solid => {
                                (self.wire, self.rendered) = (false, false);
                                self.closed();
                            }
                            ViewBtn::Wire => {
                                (self.wire, self.rendered) = (true, false);
                                self.closed();
                            }
                            ViewBtn::Rendered => {
                                (self.wire, self.rendered) = (false, true);
                                self.say(String::from("Rendered: ray traced. It gets finer while nothing is touched"));
                            }
                            ViewBtn::Ortho => self.cam.ortho = !self.cam.ortho,
                            ViewBtn::Frame => self.frame(false),
                            ViewBtn::Drop => self.toggle_drop(),
                        }
                        self.dirty = true;
                        return true;
                    }
                    if let Some(vw) = self.view {
                        let hit = self.nav_balls(&vw).into_iter().rev().find(|b| libm::hypotf(b.0 - x as f32, b.1 - y as f32) <= 11.0);
                        if let Some((_, _, _, k, pos)) = hit {
                            let h = core::f32::consts::FRAC_PI_2;
                            match (k, pos) {
                                (0, true) => self.set_view("Right", 0.0, 0.0),
                                (0, false) => self.set_view("Left", core::f32::consts::PI, 0.0),
                                (1, true) => self.set_view("Back", h, 0.0),
                                (1, false) => self.set_view("Front", -h, 0.0),
                                (2, true) => self.set_view("Top", -h, h),
                                _ => self.set_view("Bottom", -h, -h),
                            }
                            return true;
                        }
                    }
                    if let Some(h) = self.handle_at(x, y) {
                        let kind = match self.tool {
                            Tool::Rotate => Kind::Rotate,
                            Tool::Scale => Kind::Scale,
                            _ => Kind::Move,
                        };
                        let axis = match h {
                            Handle::Axis(i) => Some(i),
                            Handle::Centre => None,
                        };
                        self.start_transform(kind, axis, false, true);
                        return true;
                    }
                    if self.box_armed {
                        self.drag = Some(Drag::Box((x, y), (x, y)));
                        return true;
                    }
                    self.drag = Some(Drag::Click(x, y));
                    return false;
                }
                if pressed & 4 != 0 {
                    self.drag = Some(if self.keys.shift { Drag::Pan(x, y) } else { Drag::Orbit(x, y) });
                } else if pressed & 2 != 0 {
                    self.drag = Some(Drag::Pan(x, y));
                }
            }
            return false;
        }
        // The pointer over a handle lights it.
        if moved && buttons == 0 {
            let hot = if v.contains(x, y) { self.handle_at(x, y) } else { None };
            if hot != self.hot {
                self.hot = hot;
                self.dirty = true;
                return true;
            }
        }
        false
    }

    fn on_drag(&mut self, d: Drag, x: i32, y: i32, buttons: u8) -> bool {
        match d {
            Drag::Click(sx, sy) => {
                if buttons & 1 == 0 {
                    self.drag = None;
                    self.click_select(sx, sy, self.keys.shift);
                    return true;
                }
                if (x - sx).abs() + (y - sy).abs() > 4 {
                    let next = if self.keys.shift { Drag::Pan(sx, sy) } else { Drag::Orbit(sx, sy) };
                    return self.on_drag(next, x, y, buttons);
                }
                false
            }
            Drag::Orbit(px, py) => {
                if buttons == 0 {
                    self.drag = None;
                    return false;
                }
                self.orbit((x - px) as f32 * 0.008, (y - py) as f32 * 0.008);
                self.drag = Some(Drag::Orbit(x, y));
                true
            }
            Drag::Pan(px, py) => {
                if buttons == 0 {
                    self.drag = None;
                    return false;
                }
                if let Some(v) = self.view {
                    let w = v.wpp(self.cam.target);
                    self.cam.target = math::add(self.cam.target, math::add(math::scale(v.right, -(x - px) as f32 * w), math::scale(v.up, (y - py) as f32 * w)));
                }
                self.drag = Some(Drag::Pan(x, y));
                self.dirty = true;
                true
            }
            Drag::Box(a, _) => {
                if buttons & 1 == 0 {
                    self.drag = None;
                    self.box_armed = false;
                    self.box_select(a, (x, y), self.keys.shift);
                    return true;
                }
                self.drag = Some(Drag::Box(a, (x, y)));
                true
            }
            Drag::Field(f, x0, v0, moved) => {
                if buttons & 1 == 0 {
                    self.drag = None;
                    if !moved {
                        let text = if f == Field::Name { self.active.map(|a| self.objects[a].name.clone()).unwrap_or_default() } else { trim_number(v0) };
                        self.typing = Some((f, text, true));
                    }
                    return true;
                }
                let dx = x - x0;
                if !moved && dx.abs() <= 3 {
                    return false;
                }
                if !moved {
                    self.remember();
                }
                let step = match f {
                    Field::Rot(_) => 0.5,
                    Field::Scale(_) => 0.01,
                    _ => 0.02,
                };
                self.set_field(f, v0 + dx as f32 * step);
                self.drag = Some(Drag::Field(f, x0, v0, true));
                true
            }
        }
    }

    pub fn on_wheel(&mut self, wheel: i8, x: i32, y: i32, r: Rect) -> bool {
        let s = Self::side_rect(r);
        if s.contains(x, y) {
            if y < s.y + 26 + 8 * ROW_H + 20 {
                let old = self.outliner_top;
                // (A wheel turned up is negative.)
                self.outliner_top = if wheel < 0 { self.outliner_top.saturating_sub(1) } else { (self.outliner_top + 1).min(self.objects.len().saturating_sub(8)) };
                return old != self.outliner_top;
            }
            return false;
        }
        if !Self::view_rect(r).contains(x, y) {
            return false;
        }
        // Up (away from you) comes nearer, as in Blender.
        self.cam.dist = (self.cam.dist * if wheel < 0 { 1.0 / 1.15 } else { 1.15 }).clamp(0.05, 5000.0);
        self.dirty = true;
        true
    }

    fn toolbar_press(&mut self, b: Btn, storage: &mut Storage, usb: &mut Usb) {
        self.dirty = true;
        match b {
            Btn::Object => self.edit = false,
            Btn::Edit => self.set_edit(true),
            Btn::Add => self.popup = Some(Popup::Add),
            Btn::Tool(t) => self.tool = t,
            Btn::Undo => self.undo(),
            Btn::Redo => self.redo(),
            Btn::Open => {
                self.files = if storage.library.is_some() { storage.all_files(usb, &|n| crate::viewer3d::is_model(n)) } else { Vec::new() };
                self.files.sort_by(|a, b| crate::fs::natural_cmp(&a.1.name, &b.1.name));
                self.popup = Some(Popup::Open);
            }
            Btn::Save => self.save(false, storage, usb),
            Btn::Print => self.save(true, storage, usb),
            Btn::Picture => self.save_picture(storage, usb),
        }
    }

    /// The Rendered view's picture as it is now, as a PNG file in Photos.
    fn save_picture(&mut self, storage: &mut Storage, usb: &mut Usb) {
        if !self.rendered || self.traced.is_empty() || self.traced.len() != self.frame.w * self.frame.h {
            self.say(String::from("Choose Rendered above the view first: that's the picture that's saved"));
            return;
        }
        if storage.library.is_none() {
            self.say(String::from("There's no Theos storage to save in"));
            return;
        }
        let img = crate::image::Image { w: self.frame.w, h: self.frame.h, px: self.traced.clone(), opaque: true };
        let png = crate::image::encode_png(&img);
        let safe: String = self.scene_name.chars().map(|c| if "\\/:*?\"<>|".contains(c) { '-' } else { c }).collect();
        let samples = self.picture.film.samples;
        let result = (|| -> Result<String, crate::fs::FsError> {
            let dir = storage.import_folder(usb, "3D pictures")?;
            let taken: Vec<String> = storage.list(usb, &dir)?.into_iter().map(|e| e.name.to_ascii_lowercase()).collect();
            let name = (1..1000).map(|k| if k == 1 { format!("{}.png", safe.trim()) } else { format!("{} {}.png", safe.trim(), k) }).find(|n| !taken.contains(&n.to_ascii_lowercase())).unwrap_or_else(|| String::from("Picture.png"));
            storage.create_in(usb, &dir, &name, &png)?;
            Ok(format!("{}/{}", dir.name, name))
        })();
        match result {
            Ok(name) => {
                self.saved = true;
                let more = if samples < SAMPLES { "; leave it longer for a finer one" } else { "" };
                self.say(format!("Saved the picture in Photos as {} ({} sample{}{})", name, samples, if samples == 1 { "" } else { "s" }, more));
            }
            Err(e) => self.say(format!("Couldn't save the picture: {}", e.message())),
        }
    }

    fn set_edit(&mut self, on: bool) {
        if on {
            match self.active.filter(|&a| a < self.objects.len() && !self.objects[a].hidden) {
                Some(a) => {
                    self.objects.iter_mut().for_each(|o| o.selected = false);
                    self.objects[a].selected = true;
                    self.edit = true;
                }
                None => self.say(String::from("Click a thing first, then edit its points")),
            }
        } else {
            self.edit = false;
        }
        self.dirty = true;
    }

    fn panel_press(&mut self, x: i32, y: i32, r: Rect) -> bool {
        let Some(item) = self.panel(Self::side_rect(r), None).into_iter().find(|i| i.0.contains(x, y)).map(|i| i.1) else { return false };
        self.dirty = true;
        match item {
            Item::Row(i) => {
                if self.edit && self.active != Some(i) {
                    self.edit = false;
                }
                if self.keys.shift {
                    self.objects[i].selected = !self.objects[i].selected;
                } else {
                    self.objects.iter_mut().for_each(|o| o.selected = false);
                    self.objects[i].selected = true;
                }
                self.active = Some(i);
            }
            Item::Eye(i) => {
                self.remember();
                self.objects[i].hidden = !self.objects[i].hidden;
                if self.objects[i].hidden {
                    self.objects[i].selected = false;
                    if self.edit && self.active == Some(i) {
                        self.edit = false;
                    }
                }
            }
            Item::Field(f) => {
                let v0 = self.field_value(f);
                self.drag = Some(Drag::Field(f, x, v0, false));
            }
            Item::Colour(k) => {
                if let Some(a) = self.active {
                    self.remember();
                    for o in self.objects.iter_mut().filter(|o| o.selected) {
                        o.colour = PALETTE[k];
                    }
                    self.objects[a].colour = PALETTE[k];
                }
            }
            Item::Smooth => {
                if let Some(a) = self.active {
                    self.remember();
                    let on = !self.objects[a].smooth;
                    for o in self.objects.iter_mut().filter(|o| o.selected) {
                        o.smooth = on;
                        o.stale();
                    }
                }
            }
            Item::Finish => {
                if let Some(a) = self.active {
                    self.remember();
                    let next = (self.objects[a].finish + 1) % FINISHES.len();
                    for o in self.objects.iter_mut().filter(|o| o.selected) {
                        o.finish = next;
                    }
                    self.objects[a].finish = next;
                    if !self.rendered {
                        self.say(format!("Made of: {}. The Rendered view shows it", FINISHES[next]));
                    }
                }
            }
            // Half the triangles, the shape kept (again for half again).
            Item::Simplify => {
                if self.active.is_some() {
                    self.remember();
                    let (mut before, mut after) = (0, 0);
                    for o in self.objects.iter_mut().filter(|o| o.selected) {
                        let n = o.poly.triangles();
                        if n < 8 {
                            continue;
                        }
                        let p = o.poly.simplified(n / 2);
                        before += n;
                        after += p.triangles();
                        o.poly = p;
                        o.vsel = alloc::vec![false; o.poly.pts.len()];
                        o.stale();
                    }
                    if before == 0 {
                        self.undo.pop();
                        self.say(String::from("Too few triangles to simplify"));
                    } else {
                        kprintln!("3d editor: simplified {} triangles to {}", before, after);
                        self.say(format!("Simplified: {} triangles now {} (Undo goes back)", before, after));
                    }
                }
            }
            Item::Duplicate => self.duplicate(),
            Item::Delete => self.delete_objects(),
            Item::Op(op) => self.edit_op(op),
        }
        true
    }

    fn field_value(&self, f: Field) -> f32 {
        let Some(o) = self.active.and_then(|a| self.objects.get(a)) else { return 0.0 };
        match f {
            Field::Name => 0.0,
            Field::Loc(k) => o.loc[k],
            Field::Rot(k) => o.rot[k].to_degrees(),
            Field::Scale(k) => o.scale[k],
        }
    }

    fn set_field(&mut self, f: Field, v: f32) {
        let Some(o) = self.active.and_then(|a| self.objects.get_mut(a)) else { return };
        if !v.is_finite() {
            return;
        }
        match f {
            Field::Name => {}
            Field::Loc(k) => o.loc[k] = v,
            Field::Rot(k) => o.rot[k] = v.to_radians(),
            Field::Scale(k) => o.scale[k] = v,
        }
        self.dirty = true;
    }

    fn commit_typing(&mut self) {
        let Some((f, text, _)) = self.typing.take() else { return };
        self.remember();
        if f == Field::Name {
            let name = String::from(text.trim());
            if !name.is_empty() {
                if let Some(a) = self.active {
                    if self.objects[a].name != name {
                        let unique = self.unique_name(&name);
                        self.objects[a].name = unique;
                    }
                }
            }
        } else if let Ok(v) = text.trim().trim_end_matches('\u{b0}').parse::<f32>() {
            self.set_field(f, v);
        }
        self.dirty = true;
    }

    fn edit_op(&mut self, op: Op) {
        let Some(a) = self.active.filter(|&a| a < self.objects.len()) else { return };
        if op == Op::SelectAll {
            self.select_all();
            return;
        }
        self.remember();
        if op == Op::Extrude {
            let o = &mut self.objects[a];
            let mut sel = core::mem::take(&mut o.vsel);
            let n = o.poly.extrude(&mut sel);
            o.vsel = sel;
            o.touched();
            self.dirty = true;
            match n {
                Some(n) => {
                    let world = math::normalize(self.objects[a].normals().direction(n));
                    // Follow the pointer along the faces' direction, as Blender does.
                    self.start_transform(Kind::Move, None, true, false);
                    if let Some(t) = self.transform.as_mut() {
                        t.along = Some(world);
                    }
                    self.update_transform();
                }
                None => {
                    self.undo.pop();
                    self.say(String::from("Choose whole faces to extrude (click a face)"));
                }
            }
            return;
        }
        let o = &mut self.objects[a];
        let mut sel = core::mem::take(&mut o.vsel);
        let result = match op {
            Op::Extrude => Ok(""),
            Op::Subdivide => {
                if o.poly.subdivide(&mut sel) {
                    Ok("Subdivided")
                } else {
                    Err("Choose whole faces to subdivide")
                }
            }
            Op::Merge => {
                if o.poly.merge(&mut sel) {
                    Ok("Merged the chosen points into one")
                } else {
                    Err("Choose two points or more to merge")
                }
            }
            Op::Flip => {
                let n = o.poly.flip(&sel);
                o.vsel = sel.clone();
                if n > 0 {
                    Ok("Flipped")
                } else {
                    Err("Nothing to flip")
                }
            }
            Op::Delete => {
                if o.poly.delete(&mut sel) {
                    Ok("Deleted the chosen points and their faces")
                } else {
                    Err("Choose points to delete")
                }
            }
            Op::SelectAll => Ok(""),
        };
        let o = &mut self.objects[a];
        o.vsel = sel;
        o.touched();
        self.dirty = true;
        match result {
            Ok(s) => self.say(String::from(s)),
            Err(s) => {
                // Nothing changed: not a step to undo.
                self.undo.pop();
                self.say(String::from(s));
            }
        }
    }

    // ---- the keyboard ---------------------------------------------------------------------------

    pub fn on_key(&mut self, sc: u8) -> Option<bool> {
        if sc == 0xE0 {
            self.e0 = true;
            return Some(false);
        }
        let ext = core::mem::take(&mut self.e0);
        let key = self.keys.feed(sc);
        if sc & 0x80 != 0 {
            return Some(false);
        }
        let (ctrl, shift, alt) = (self.keys.ctrl, self.keys.shift, self.keys.alt);
        // Typing a value or a name (only the panel changes: no need to draw the scene).
        if self.typing.is_some() {
            match key {
                Some(Key::Enter) => self.commit_typing(),
                Some(Key::Esc) => self.typing = None,
                Some(Key::Backspace) => {
                    if let Some((_, text, fresh)) = self.typing.as_mut() {
                        if core::mem::take(fresh) {
                            text.clear();
                        } else {
                            text.pop();
                        }
                    }
                }
                Some(Key::Char(ch)) => {
                    if let Some((f, text, fresh)) = self.typing.as_mut() {
                        let ok = if *f == Field::Name { !ch.is_control() } else { ch.is_ascii_digit() || ch == '.' || ch == '-' };
                        if ok {
                            if core::mem::take(fresh) {
                                text.clear();
                            }
                            if text.chars().count() < 40 {
                                text.push(ch);
                            }
                        }
                    }
                }
                _ => {}
            }
            return Some(true);
        }
        // During a transform: axes, a typed number, done or back.
        if self.transform.is_some() {
            match (sc, key) {
                (0x2D, _) | (0x15, _) | (0x2C, _) if !ctrl => {
                    let i = match sc {
                        0x2D => 0,
                        0x15 => 1,
                        _ => 2,
                    };
                    if let Some(t) = self.transform.as_mut() {
                        t.axis = if t.axis == Some(i) { None } else { Some(i) };
                    }
                    self.update_transform();
                }
                (_, Some(Key::Enter)) => self.finish_transform(),
                (_, Some(Key::Esc)) => self.cancel_transform(),
                (_, Some(Key::Backspace)) => {
                    if let Some(t) = self.transform.as_mut() {
                        t.typed.pop();
                    }
                    self.update_transform();
                }
                (_, Some(Key::Char(ch))) if ch.is_ascii_digit() || ch == '.' || ch == '-' => {
                    if let Some(t) = self.transform.as_mut() {
                        if t.typed.len() < 12 {
                            t.typed.push(ch);
                        }
                    }
                    self.update_transform();
                }
                _ => {}
            }
            return Some(true);
        }
        if self.popup.is_some() && key == Some(Key::Esc) {
            self.popup = None;
            return Some(true);
        }
        let h = core::f32::consts::FRAC_PI_2;
        let pi = core::f32::consts::PI;
        match (sc, ext) {
            (0x2C, false) if ctrl && shift => self.redo(),
            (0x2C, false) if ctrl => self.undo(),
            (0x15, false) if ctrl => self.redo(),
            (0x1F, false) if ctrl => return Some(false), // (Ctrl+S: the desktop's save, if any)
            (0x0F, false) => self.set_edit(!self.edit),
            (0x22, false) => self.start_transform(Kind::Move, None, true, true),
            (0x13, false) => self.start_transform(Kind::Rotate, None, true, true),
            (0x1F, false) => self.start_transform(Kind::Scale, None, true, true),
            (0x1E, false) if shift => self.popup = Some(Popup::Add),
            (0x1E, false) if alt => {
                if self.edit {
                    if let Some(o) = self.active.and_then(|a| self.objects.get_mut(a)) {
                        o.vsel.iter_mut().for_each(|s| *s = false);
                    }
                } else {
                    self.objects.iter_mut().for_each(|o| o.selected = false);
                }
            }
            (0x1E, false) => self.select_all(),
            (0x20, false) if shift => self.duplicate(),
            (0x2D, false) | (0x53, true) => {
                if self.edit {
                    self.edit_op(Op::Delete);
                } else {
                    self.delete_objects();
                }
            }
            (0x12, false) if self.edit => self.edit_op(Op::Extrude),
            (0x32, false) if self.edit => self.edit_op(Op::Merge),
            (0x30, false) => self.box_armed = !self.box_armed,
            (0x23, false) if alt => {
                self.remember();
                self.objects.iter_mut().for_each(|o| o.hidden = false);
            }
            (0x23, false) if !self.edit => {
                if self.objects.iter().any(|o| o.selected) {
                    self.remember();
                    self.objects.iter_mut().filter(|o| o.selected).for_each(|o| {
                        o.hidden = true;
                        o.selected = false;
                    });
                }
            }
            // The number pad (keyboards without one have the axis balls and view buttons).
            (0x4F, false) => {
                if ctrl {
                    self.set_view("Back", h, 0.0)
                } else {
                    self.set_view("Front", -h, 0.0)
                }
            }
            (0x51, false) => {
                if ctrl {
                    self.set_view("Left", pi, 0.0)
                } else {
                    self.set_view("Right", 0.0, 0.0)
                }
            }
            (0x47, false) => {
                if ctrl {
                    self.set_view("Bottom", -h, -h)
                } else {
                    self.set_view("Top", -h, h)
                }
            }
            (0x4C, false) => self.cam.ortho = !self.cam.ortho,
            (0x4B, _) => self.orbit(-0.26, 0.0),
            (0x4D, _) => self.orbit(0.26, 0.0),
            (0x48, _) => self.orbit(0.0, 0.26),
            (0x50, _) => self.orbit(0.0, -0.26),
            (0x4E, false) | (0x0D, false) => self.cam.dist = (self.cam.dist / 1.2).max(0.05),
            (0x4A, false) | (0x0C, false) => self.cam.dist = (self.cam.dist * 1.2).min(5000.0),
            (0x53, false) => self.frame(true),
            (0x47, true) => self.frame(false),
            (0x01, _) => {
                // Esc: put a box away; never closes the editor (work would be lost).
                self.box_armed = false;
                self.hot = None;
            }
            _ => return Some(false),
        }
        self.dirty = true;
        Some(true)
    }

    // ---- files ------------------------------------------------------------------------------

    fn open_file(&mut self, k: usize, storage: &mut Storage, usb: &mut Usb) {
        let Some((_, f)) = self.files.get(k).cloned() else { return };
        let stem = String::from(f.name.rsplit_once('.').map_or(f.name.as_str(), |s| s.0));
        let loaded = if f.size > 96 * 1024 * 1024 {
            Err(String::from("is too big to open here"))
        } else {
            storage.read_file(usb, &f).map_err(|_| String::from("couldn't be read")).and_then(|d| poly::load(&d, &stem))
        };
        match loaded {
            Ok(things) => self.bring_in(things, &stem),
            Err(e) => self.say(format!("\"{}\" {}", f.name, e)),
        }
    }

    /// Things read from a file into the scene (in place of the starting cube if nothing
    /// was done to it), chosen and in view.
    fn bring_in(&mut self, things: Vec<poly::Loaded>, stem: &str) {
        let fresh = self.untouched;
        self.remember();
        if fresh {
            self.objects.clear();
            self.scene_name = String::from(stem);
        }
        self.edit = false;
        self.objects.iter_mut().for_each(|o| o.selected = false);
        let n = things.len();
        let mut tris = 0;
        for l in things {
            let mut o = Object::new(self.unique_name(&l.name), l.poly);
            o.loc = l.at;
            o.colour = l.colour.unwrap_or(PALETTE[0]);
            o.smooth = l.smooth;
            o.finish = FINISH_NAMES.iter().position(|n| *n == l.finish).unwrap_or(1);
            o.selected = true;
            tris += o.poly.triangles();
            self.objects.push(o);
        }
        self.active = Some(self.objects.len() - 1);
        self.frame(true);
        self.say(format!("Brought in {} thing{} from {} ({} triangles)", n, if n == 1 { "" } else { "s" }, stem, tris));
    }

    /// The 3D Viewer's "Edit": its solid or model, here.
    pub fn take_from_viewer(&mut self, what: FromViewer, storage: &mut Storage, usb: &mut Usb) {
        match what {
            FromViewer::Solid(k) => {
                let (name, poly, smooth) = match k {
                    0 => ("Cube", Poly::cube(), false),
                    1 => ("Sphere", Poly::uv_sphere(32, 16), true),
                    _ => ("Torus", Poly::torus(1.0, 0.25, 48, 12), true),
                };
                let things = vec![poly::Loaded { name: String::from(name), poly, at: [0.0; 3], colour: None, smooth, finish: String::new() }];
                self.bring_in(things, name);
            }
            FromViewer::File(dir, f) => {
                self.files = vec![(dir, f)];
                self.open_file(0, storage, usb);
            }
        }
        self.dirty = true;
    }

    /// Write the scene to Models/ in Theos storage: an OBJ file, or for 3D printing an STL.
    fn save(&mut self, stl: bool, storage: &mut Storage, usb: &mut Usb) {
        if storage.library.is_none() {
            self.say(String::from("There's no Theos storage to save in"));
            return;
        }
        let things: Vec<poly::ToSave> = self.objects.iter().filter(|o| !(stl && o.hidden)).map(|o| poly::ToSave { name: &o.name, poly: &o.poly, model: o.model(), colour: o.colour, smooth: o.smooth, finish: FINISH_NAMES[o.finish.min(FINISH_NAMES.len() - 1)] }).collect();
        if things.is_empty() {
            self.say(String::from("There's nothing in the scene to save"));
            return;
        }
        let data = if stl { poly::stl_binary(&things) } else { poly::obj_text(&things).into_bytes() };
        let safe: String = self.scene_name.chars().map(|c| if "\\/:*?\"<>|".contains(c) { '-' } else { c }).collect();
        let name = format!("{}.{}", safe.trim(), if stl { "stl" } else { "obj" });
        let result = (|| -> Result<(), crate::fs::FsError> {
            let root = storage.root(usb)?;
            let list = storage.list(usb, &root)?;
            let dir = match list.into_iter().find(|e| e.is_dir && e.name.eq_ignore_ascii_case("Models")) {
                Some(d) => d,
                None => storage.mkdir_in(usb, &root, "Models")?,
            };
            let old = storage.list(usb, &dir)?.into_iter().find(|e| !e.is_dir && e.name.eq_ignore_ascii_case(&name));
            storage.save_file(usb, &dir, old.as_ref(), &name, &data)?;
            Ok(())
        })();
        match result {
            Ok(()) => self.say(format!("Saved as Models/{} in Theos storage ({} KB)", name, data.len().div_ceil(1024))),
            Err(e) => self.say(format!("Couldn't save: {}", e.message())),
        }
    }
}

// ---- helpers --------------------------------------------------------------------------------------

/// Move the saved things (or points) through `world` (a function of world positions); a
/// turning also turns the things, and a resize resizes them along their own axes.
fn apply(objects: &mut [Object], saved: &Saved, world: impl Fn(V3) -> V3, turn: Option<&Mat4>, resize: Option<V3>) {
    match saved {
        Saved::Objects(v) => {
            for &(i, l, r, s) in v {
                let Some(o) = objects.get_mut(i) else { continue };
                o.loc = world(l);
                o.rot = match turn {
                    Some(t) => t.mul(&Mat4::euler_xyz(r)).to_euler_xyz(),
                    None => r,
                };
                o.scale = match resize {
                    Some(f) => [s[0] * f[0], s[1] * f[1], s[2] * f[2]],
                    None => s,
                };
            }
        }
        Saved::Points(a, pts) => {
            let Some(o) = objects.get_mut(*a) else { return };
            let m = o.model();
            for (i, p) in pts.iter().enumerate() {
                if o.vsel.get(i).copied().unwrap_or(false) {
                    let moved = world(m.point(*p));
                    o.poly.pts[i] = o.local(moved);
                } else {
                    o.poly.pts[i] = *p;
                }
            }
            o.stale();
        }
    }
}

fn poly_normal(pts: &[V3], f: &[u32]) -> V3 {
    let mut n = [0.0f32; 3];
    for k in 0..f.len() {
        let (a, b) = (pts[f[k] as usize], pts[f[(k + 1) % f.len()] as usize]);
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    n
}

/// Two directions at right angles to `a` and to each other.
fn perpendicular(a: V3) -> (V3, V3) {
    let other = if a[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let u = math::normalize(math::cross(a, other));
    (u, math::cross(a, u))
}

/// A turning that takes z to `a`.
fn basis_z(a: V3) -> Mat4 {
    let (u, w) = perpendicular(a);
    Mat4([[u[0], u[1], u[2], 0.0], [w[0], w[1], w[2], 0.0], [a[0], a[1], a[2], 0.0], [0.0, 0.0, 0.0, 1.0]])
}

/// Distance from a point to a segment, on the screen.
fn seg_dist(x: f32, y: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((x - a.0) * dx + (y - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    libm::hypotf(x - (a.0 + t * dx), y - (a.1 + t * dy))
}

/// Where a ray meets a triangle (Möller and Trumbore's way): how far along it.
fn ray_triangle(o: V3, d: V3, a: V3, b: V3, c: V3) -> Option<f32> {
    let (e1, e2) = (math::sub(b, a), math::sub(c, a));
    let p = math::cross(d, e2);
    let det = math::dot(e1, p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = math::sub(o, a);
    let u = math::dot(s, p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = math::cross(s, e1);
    let v = math::dot(d, q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = math::dot(e2, q) * inv;
    (t > 1e-6).then_some(t)
}

/// A number as it's typed: no needless zeros.
fn trim_number(v: f32) -> String {
    let s = format!("{:.4}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        String::from("0")
    } else {
        String::from(s)
    }
}
