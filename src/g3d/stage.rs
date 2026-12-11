//! A stage: a camera over a table, a lamp, and solid things put on it, drawn by the 3D core
//! the way a graphics chip would (triangles through a vertex and a fragment stage, a depth
//! buffer), on every core. The games drawn in 3D and the Experiments are made on it.
//!
//! - **Things** are meshes: `block` (a box with its top edges cut), `plate`, `drum`,
//!   `prism` (any outline pulled upwards), `card`, and the core's sphere. Many small ones
//!   that look alike are gathered into one mesh first (`Batch`), each moved to its place:
//!   a draw call is spread over the cores each time, so a board of 480 tiles is one call,
//!   not 480. Pictures for their faces (a card's face, a tile's number) are drawn into one
//!   sheet (an atlas), and each face shows its part of it.
//! - **Light**: one lamp far away and some light from all round, a highlight, and for metal
//!   a reflection of a simple room (bright above, dark below, the lamp's glint). Shadows
//!   are the things themselves flattened onto the table along the light's direction and
//!   drawn dark and see-through (each pixel darkened once however many overlap). Anything
//!   else (water, a coat's pattern) brings its own shader (`draw`).
//! - **Smooth edges**: while nothing moves, the same picture is drawn again a fraction of a
//!   pixel aside each time and the pictures averaged (`post::Gather`), so a board at rest
//!   has no jagged edges; while things move there's no time for that and no need.
//! - **Where the pointer is**: a pixel's line of sight into the scene (`ray`), where it
//!   meets the table (`on_table`), and where a place on the table is on the screen (`spot`).
//!
//! The table is the xy plane, z up; lengths are whatever the scene likes. Free of the
//! kernel: the picture is handed over as pixels (`show_into`), and the time is the clock
//! the kernel gives (`set_clock`).

// (The whole stage is here; each game uses part.)
#![allow(dead_code)]

use alloc::vec;
use alloc::vec::Vec;

/// A pointer several cores write through, each to its own part.
struct Shared<T>(*mut T);
unsafe impl<T> Sync for Shared<T> {}

use super::math::{self, Mat4, V3};
use super::mesh::{Mesh, Vertex};
use super::post::Gather;
use super::{Address, Blend, Compare, Cull, Filter, Pipeline, Sampler, Shader, Target, Texture, Varyings, Viewport, V4};

/// The clock (microseconds), for how long a picture took: the kernel's, once it's given.
static CLOCK: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

pub fn set_clock(now_us: fn() -> u64) {
    CLOCK.store(now_us as usize, core::sync::atomic::Ordering::Relaxed);
}

fn now_us() -> u64 {
    match CLOCK.load(core::sync::atomic::Ordering::Relaxed) {
        0 => 0,
        // SAFETY: only ever set from a `fn() -> u64` above.
        f => unsafe { core::mem::transmute::<usize, fn() -> u64>(f)() },
    }
}

/// How a thing looks.
#[derive(Clone, Copy)]
pub struct Look<'a> {
    /// Its colour (multiplies the picture's, if it has one), and how solid (1: quite).
    pub colour: u32,
    pub alpha: f32,
    pub picture: Option<&'a Texture>,
    /// The share of light from all round, the highlight's strength, how much it shines by
    /// itself (a lamp), and how much it mirrors the room (chrome).
    pub ambient: f32,
    pub shine: f32,
    pub glow: f32,
    pub chrome: f32,
    /// Both sides drawn (thin things seen from behind).
    pub both: bool,
    /// The picture repeats (its coordinates beyond 0 to 1 wrap round), for ground that goes
    /// on.
    pub tile: bool,
}

impl Look<'_> {
    /// Matt plastic of this colour.
    pub const fn plain(colour: u32) -> Look<'static> {
        Look { colour, alpha: 1.0, picture: None, ambient: 0.42, shine: 0.25, glow: 0.0, chrome: 0.0, both: false, tile: false }
    }

    /// Showing a picture.
    pub fn with<'a>(picture: &'a Texture) -> Look<'a> {
        Look { colour: 0xFFFFFF, alpha: 1.0, picture: Some(picture), ambient: 0.48, shine: 0.12, glow: 0.0, chrome: 0.0, both: false, tile: false }
    }

    pub const fn shiny(mut self, shine: f32) -> Self {
        self.shine = shine;
        self
    }

    pub const fn chrome(mut self, chrome: f32) -> Self {
        self.chrome = chrome;
        self
    }

    pub const fn glowing(mut self, glow: f32) -> Self {
        self.glow = glow;
        self
    }

    pub const fn clear(mut self, alpha: f32) -> Self {
        self.alpha = alpha;
        self
    }

    pub const fn tiled(mut self) -> Self {
        self.tile = true;
        self
    }

    pub const fn two_sided(mut self) -> Self {
        self.both = true;
        self
    }
}

/// A picture's colour at (u, v), each from 0 to 1: the four pixels round the place mixed
/// (bilinear), in whole numbers, from the picture at full size. (The 3D core's own sampler
/// does more: smaller copies, slanted surfaces; the games' pictures are seen nearly face
/// on and about their own size, and this is three times as quick.)
#[inline]
fn sample(t: &Texture, u: f32, v: f32) -> V4 {
    let (w, h) = (t.w as i32, t.h as i32);
    // (In 1/256 pixels; pixel centres are at the half.)
    let x = ((u * t.w as f32 - 0.5) * 256.0) as i32;
    let y = ((v * t.h as f32 - 0.5) * 256.0) as i32;
    let (x0, y0) = (x >> 8, y >> 8);
    let (fx, fy) = ((x & 255) as u32, (y & 255) as u32);
    let (xa, xb) = (x0.clamp(0, w - 1) as usize, (x0 + 1).clamp(0, w - 1) as usize);
    let (ya, yb) = (y0.clamp(0, h - 1) as usize * t.w, (y0 + 1).clamp(0, h - 1) as usize * t.w);
    let (p00, p10, p01, p11) = (t.px[ya + xa], t.px[ya + xb], t.px[yb + xa], t.px[yb + xb]);
    let mix = |shift: u32| -> f32 {
        let c = |p: u32| (p >> shift) & 255;
        let top = c(p00) * (256 - fx) + c(p10) * fx;
        let low = c(p01) * (256 - fx) + c(p11) * fx;
        (top * (256 - fy) + low * fy) as f32 * (1.0 / (255.0 * 65536.0))
    };
    [mix(16), mix(8), mix(0), mix(24)]
}

/// The same, the picture repeating if its sampler says so.
#[inline]
fn sample_in(t: &Texture, s: Sampler, u: f32, v: f32) -> V4 {
    if matches!(s.address, Address::Repeat) {
        sample(t, u - libm::floorf(u), v - libm::floorf(v))
    } else {
        sample(t, u, v)
    }
}

fn rgb_v(c: u32) -> V3 {
    [((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0]
}

/// The games' fragment stage. Varyings: 0 the normal, 1 the place (both in the world), 2
/// the picture's coordinates.
struct Surface<'a> {
    mvp: Mat4,
    model: Mat4,
    light: V3,
    eye: V3,
    colour: V3,
    alpha: f32,
    picture: Option<(&'a Texture, Sampler)>,
    ambient: f32,
    shine: f32,
    glow: f32,
    chrome: f32,
}

impl Shader for Surface<'_> {
    type Vertex = Vertex;
    const VARYINGS: usize = 3;

    fn vertex(&self, v: &Vertex, out: &mut Varyings) -> V4 {
        let n = self.model.direction(v.normal);
        let p = self.model.point(v.pos);
        out[0] = [n[0], n[1], n[2], 0.0];
        out[1] = [p[0], p[1], p[2], 1.0];
        out[2] = [v.uv[0], v.uv[1], 0.0, 0.0];
        self.mvp.transform([v.pos[0], v.pos[1], v.pos[2], 1.0])
    }

    fn fragment(&self, var: &Varyings, front: bool) -> Option<V4> {
        let mut c = self.colour;
        let mut alpha = self.alpha;
        if let Some((t, s)) = self.picture {
            let x = sample_in(t, s, var[2][0], var[2][1]);
            c = [c[0] * x[0], c[1] * x[1], c[2] * x[2]];
            alpha *= x[3];
        }
        if alpha < 0.004 {
            return None;
        }
        let mut n = math::normalize([var[0][0], var[0][1], var[0][2]]);
        if !front {
            n = math::scale(n, -1.0);
        }
        let diffuse = math::dot(n, self.light).max(0.0);
        let lit = self.ambient + (1.0 - self.ambient) * diffuse;
        let mut out = [c[0] * lit, c[1] * lit, c[2] * lit];
        if self.shine > 0.0 || self.chrome > 0.0 {
            let view = math::normalize(math::sub(self.eye, [var[1][0], var[1][1], var[1][2]]));
            if self.chrome > 0.0 {
                // What a mirror here would show of a plain room: light above, dark below, a
                // bright band where they meet, and the lamp.
                let r = math::sub(math::scale(n, 2.0 * math::dot(n, view)), view);
                let up = r[2];
                let band = (1.0 - (up * 3.0) * (up * 3.0)).max(0.0);
                let room = if up > 0.0 { 0.42 + 0.5 * up } else { 0.16 + 0.12 * up };
                let mut glint = math::dot(r, self.light).max(0.0);
                for _ in 0..4 {
                    glint *= glint;
                }
                let m = room + 0.35 * band + 1.2 * glint;
                for k in 0..3 {
                    out[k] += (c[k] * m - out[k]) * self.chrome;
                }
            }
            if self.shine > 0.0 && diffuse > 0.0 {
                let h = math::normalize(math::add(view, self.light));
                let mut s = math::dot(n, h).max(0.0);
                for _ in 0..5 {
                    s *= s;
                }
                let s = s * self.shine;
                out = [out[0] + s, out[1] + s, out[2] + s];
            }
        }
        if self.glow > 0.0 {
            for k in 0..3 {
                out[k] += (c[k] - out[k]) * self.glow;
            }
        }
        Some([out[0], out[1], out[2], alpha])
    }
}

/// The quick stage for most things: the light is worked out at the corners (for a flat face
/// that's the same as at every pixel, and for a round thing far off near enough) and each
/// pixel only takes it, with the picture's colour. One varying: the picture's coordinates,
/// the light, and the highlight.
struct Matt<'a> {
    mvp: Mat4,
    model: Mat4,
    light: V3,
    eye: V3,
    colour: V3,
    alpha: f32,
    picture: Option<(&'a Texture, Sampler)>,
    ambient: f32,
    shine: f32,
    glow: f32,
}

impl Shader for Matt<'_> {
    type Vertex = Vertex;
    const VARYINGS: usize = 1;

    fn vertex(&self, v: &Vertex, out: &mut Varyings) -> V4 {
        let n = math::normalize(self.model.direction(v.normal));
        let diffuse = math::dot(n, self.light).max(0.0);
        let lit = self.ambient + (1.0 - self.ambient) * diffuse;
        let mut shine = 0.0;
        if self.shine > 0.0 && diffuse > 0.0 {
            let view = math::normalize(math::sub(self.eye, self.model.point(v.pos)));
            let mut s = math::dot(n, math::normalize(math::add(view, self.light))).max(0.0);
            for _ in 0..5 {
                s *= s;
            }
            shine = s * self.shine;
        }
        out[0] = [v.uv[0], v.uv[1], lit + (1.0 - lit) * self.glow, shine];
        self.mvp.transform([v.pos[0], v.pos[1], v.pos[2], 1.0])
    }

    fn fragment(&self, var: &Varyings, _front: bool) -> Option<V4> {
        let (lit, shine) = (var[0][2], var[0][3]);
        match self.picture {
            Some((t, s)) => {
                let x = sample_in(t, s, var[0][0], var[0][1]);
                let alpha = self.alpha * x[3];
                if alpha < 0.004 {
                    return None;
                }
                Some([self.colour[0] * x[0] * lit + shine, self.colour[1] * x[1] * lit + shine, self.colour[2] * x[2] * lit + shine, alpha])
            }
            None => Some([self.colour[0] * lit + shine, self.colour[1] * lit + shine, self.colour[2] * lit + shine, self.alpha]),
        }
    }
}

/// A shadow: one flat colour, see-through.
struct Shade {
    mvp: Mat4,
    dark: f32,
}

impl Shader for Shade {
    type Vertex = Vertex;
    const VARYINGS: usize = 0;

    fn vertex(&self, v: &Vertex, _out: &mut Varyings) -> V4 {
        self.mvp.transform([v.pos[0], v.pos[1], v.pos[2], 1.0])
    }

    fn fragment(&self, _var: &Varyings, _front: bool) -> Option<V4> {
        Some([0.0, 0.0, 0.02, self.dark])
    }
}

const SMOOTH: u32 = 4;

pub struct Stage {
    pub w: usize,
    pub h: usize,
    px: Vec<u32>,
    depth: Vec<f32>,
    /// The part of the picture that doesn't change, kept to start each frame from.
    kept: Vec<u32>,
    kept_depth: Vec<f32>,
    /// Where shadows fall this picture (`shadows`), each pixel darkened once however many
    /// fall on it.
    shade: Vec<u32>,
    /// The key of the last picture finished.
    ended: Option<u64>,
    has_kept: bool,
    view_proj: Mat4,
    pub eye: V3,
    forward: V3,
    right: V3,
    up: V3,
    tan_half: f32,
    /// Towards the lamp.
    pub light: V3,
    aside: (f32, f32),
    gather: Gather,
    key: u64,
    still: bool,
    /// How long the last picture took to draw (microseconds), and how many triangles.
    pub took_us: u64,
    pub triangles: u32,
    started: u64,
}

impl Stage {
    pub fn new() -> Stage {
        Stage {
            w: 0,
            h: 0,
            px: Vec::new(),
            depth: Vec::new(),
            kept: Vec::new(),
            kept_depth: Vec::new(),
            has_kept: false,
            shade: Vec::new(),
            ended: None,
            view_proj: Mat4::IDENTITY,
            eye: [0.0, -10.0, 10.0],
            forward: [0.0, 0.7, -0.7],
            right: [1.0, 0.0, 0.0],
            up: [0.0, 0.7, 0.7],
            tan_half: 0.4,
            light: math::normalize([-0.35, -0.45, 0.82]),
            aside: (0.0, 0.0),
            gather: Gather::new(1, 1),
            key: 0,
            still: false,
            took_us: 0,
            triangles: 0,
            started: 0,
        }
    }

    /// A new picture, `w` by `h` pixels. `key` stands for everything that's in it: while
    /// it's the same as last time the picture is drawn a little aside and averaged with
    /// the ones before (smooth edges), and when it changes that starts again.
    pub fn begin(&mut self, w: usize, h: usize, key: u64) {
        let (w, h) = (w.max(1), h.max(1));
        if w != self.w || h != self.h {
            self.w = w;
            self.h = h;
            self.px = vec![0; w * h];
            self.depth = vec![1.0; w * h];
            self.gather = Gather::new(w, h);
            self.has_kept = false;
            self.key = !key;
        }
        self.still = key == self.key && self.gather.count > 0 && self.gather.count < SMOOTH;
        if key != self.key {
            self.gather.clear();
            self.key = key;
        }
        self.aside = if self.gather.count > 0 { self.gather.aside() } else { (0.0, 0.0) };
        self.depth.fill(1.0);
        self.triangles = 0;
        self.started = now_us();
    }

    /// The picture is done: averaged with the ones before it if nothing has changed.
    pub fn end(&mut self) {
        if self.gather.count < SMOOTH {
            self.gather.add_screen(&self.px);
            if self.gather.count > 1 {
                self.gather.show_screen(&mut self.px);
            }
        }
        self.took_us = now_us() - self.started;
        self.ended = Some(self.key);
    }

    /// The picture for `key` at this size is done, its edges smoothed as far as they go:
    /// nothing has changed, so it can be shown again as it is instead of drawn.
    pub fn finished(&self, w: usize, h: usize, key: u64) -> bool {
        self.w == w && self.h == h && self.ended == Some(key) && self.key == key && self.gather.count >= SMOOTH
    }

    /// Another picture of the same would make the edges smoother still.
    pub fn more(&self) -> bool {
        self.gather.count > 0 && self.gather.count < SMOOTH
    }

    /// The picture so far is drawn over; nothing is averaged (for games that never rest).
    pub fn restless(&mut self) {
        self.gather.count = SMOOTH;
    }

    /// Where the camera is, what it looks at, which way is up for it, and how wide it sees
    /// (the whole angle top to bottom, radians).
    pub fn camera(&mut self, eye: V3, at: V3, up: V3, fovy: f32) {
        let dist = math::length(math::sub(at, eye)).max(1e-3);
        self.camera_range(eye, at, up, fovy, dist * 0.05, dist * 12.0);
    }

    /// The same, with the nearest and furthest distances drawn given (a landscape out to its
    /// horizon, and the ground at the viewer's feet).
    pub fn camera_range(&mut self, eye: V3, at: V3, up: V3, fovy: f32, near: f32, far: f32) {
        let aspect = self.w as f32 / self.h.max(1) as f32;
        let proj = Mat4::perspective(fovy, aspect, near, far);
        self.view_proj = proj.mul(&Mat4::look_at(eye, at, up));
        self.eye = eye;
        self.forward = math::normalize(math::sub(at, eye));
        self.right = math::normalize(math::cross(self.forward, up));
        self.up = math::cross(self.right, self.forward);
        self.tan_half = libm::tanf(fovy / 2.0);
    }

    /// The camera over the table, tilted `tilt` from straight down towards the player (who
    /// sits on the -y side), as near as shows all of a box on the table: `half_w` and
    /// `half_d` each way from `middle`, `height` high. `room` is how much of the picture the
    /// box may take (0.95: nearly all).
    pub fn look_down(&mut self, middle: V3, half_w: f32, half_d: f32, height: f32, tilt: f32, fovy: f32, room: f32) {
        let dir = [0.0, -libm::sinf(tilt), libm::cosf(tilt)];
        let mut dist = (half_w + half_d) * 2.0 + height;
        for _ in 0..6 {
            self.camera(math::add(middle, math::scale(dir, dist)), middle, [0.0, 1.0, 0.0], fovy);
            let mut most = 0.0f32;
            for k in 0..8 {
                let p = [middle[0] + if k & 1 == 0 { -half_w } else { half_w }, middle[1] + if k & 2 == 0 { -half_d } else { half_d }, middle[2] + if k & 4 == 0 { 0.0 } else { height }];
                if let Some((x, y)) = self.spot(p) {
                    most = most.max((2.0 * x / self.w as f32 - 1.0).abs()).max((2.0 * y / self.h as f32 - 1.0).abs());
                } else {
                    most = most.max(4.0);
                }
            }
            if most <= 0.0 {
                break;
            }
            dist *= (most / room).clamp(0.25, 4.0);
        }
        self.camera(math::add(middle, math::scale(dir, dist)), middle, [0.0, 1.0, 0.0], fovy);
    }

    /// The background: one colour at the top going to another at the bottom.
    pub fn backdrop(&mut self, top: u32, bottom: u32) {
        let (t, b) = (rgb_v(top), rgb_v(bottom));
        for y in 0..self.h {
            let k = y as f32 / self.h.max(1) as f32;
            let c: [u32; 3] = core::array::from_fn(|i| ((t[i] + (b[i] - t[i]) * k) * 255.0 + 0.5) as u32);
            self.px[y * self.w..(y + 1) * self.w].fill(0xFF00_0000 | c[0] << 16 | c[1] << 8 | c[2]);
        }
    }

    fn viewport(&self) -> Viewport {
        Viewport { x: self.aside.0, y: self.aside.1, w: self.w as f32, h: self.h as f32, min_depth: 0.0, max_depth: 1.0 }
    }

    /// A thing put on the stage: `mesh`, moved by `model` (which may turn it and size it
    /// evenly).
    pub fn put(&mut self, mesh: &Mesh, model: &Mat4, look: &Look) {
        if mesh.indices.is_empty() {
            return;
        }
        let vp = self.viewport();
        let solid = look.alpha >= 1.0;
        let pipe = Pipeline { cull: if look.both { Cull::None } else { Cull::Back }, blend: if solid { Blend::Opaque } else { Blend::Alpha }, depth_write: solid, depth_compare: Compare::LessOrEqual, ..Pipeline::SOLID };
        // (Only chrome, and thin things seen from both sides, need the light worked out at
        // every pixel.)
        if look.chrome <= 0.0 && !look.both {
            let shader = Matt {
                mvp: self.view_proj.mul(model),
                model: *model,
                light: self.light,
                eye: self.eye,
                colour: rgb_v(look.colour),
                alpha: look.alpha,
                picture: look.picture.map(|t| (t, Sampler::new(Filter::Linear, if look.tile { Address::Repeat } else { Address::ClampToEdge }))),
                ambient: look.ambient,
                shine: look.shine,
                glow: look.glow,
            };
            let mut t = Target::new(self.w, self.h, &mut self.px, Some(&mut self.depth));
            self.triangles += super::draw(&mut t, &vp, &pipe, &shader, &mesh.vertices, Some(&mesh.indices)).triangles;
            return;
        }
        let shader = Surface {
            mvp: self.view_proj.mul(model),
            model: *model,
            light: self.light,
            eye: self.eye,
            colour: rgb_v(look.colour),
            alpha: look.alpha,
            picture: look.picture.map(|t| (t, Sampler::new(Filter::Linear, if look.tile { Address::Repeat } else { Address::ClampToEdge }))),
            ambient: look.ambient,
            shine: look.shine,
            glow: look.glow,
            chrome: look.chrome,
        };
        let mut t = Target::new(self.w, self.h, &mut self.px, Some(&mut self.depth));
        self.triangles += super::draw(&mut t, &vp, &pipe, &shader, &mesh.vertices, Some(&mesh.indices)).triangles;
    }

    /// A picture laid flat on something (a label, a lamp's light): drawn over what's there
    /// without hiding what comes after, see-through where the picture is.
    pub fn decal(&mut self, mesh: &Mesh, model: &Mat4, look: &Look) {
        if mesh.indices.is_empty() {
            return;
        }
        let vp = self.viewport();
        // (No nudge towards the camera, which at these distances would lift it over low
        // things in front: the mesh is given a little above what it lies on.)
        let pipe = Pipeline { cull: Cull::None, blend: if look.glow >= 1.0 && look.alpha < 1.0 { Blend::Add } else { Blend::Alpha }, depth_write: false, depth_compare: Compare::LessOrEqual, ..Pipeline::SOLID };
        let shader = Surface {
            mvp: self.view_proj.mul(model),
            model: *model,
            light: self.light,
            eye: self.eye,
            colour: rgb_v(look.colour),
            alpha: look.alpha,
            picture: look.picture.map(|t| (t, Sampler::new(Filter::Linear, if look.tile { Address::Repeat } else { Address::ClampToEdge }))),
            ambient: look.ambient,
            shine: 0.0,
            glow: look.glow.min(1.0),
            chrome: 0.0,
        };
        let mut t = Target::new(self.w, self.h, &mut self.px, Some(&mut self.depth));
        self.triangles += super::draw(&mut t, &vp, &pipe, &shader, &mesh.vertices, Some(&mesh.indices)).triangles;
    }

    /// The thing's shadow on the table at height `z`: itself flattened along the light,
    /// `dark` from 0 to 1.
    pub fn shadow(&mut self, mesh: &Mesh, model: &Mat4, z: f32, dark: f32) {
        if mesh.indices.is_empty() || self.light[2] <= 0.05 {
            return;
        }
        let (kx, ky) = (self.light[0] / self.light[2], self.light[1] / self.light[2]);
        let flat = Mat4([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [-kx, -ky, 0.0, 0.0], [kx * z, ky * z, z, 1.0]]);
        let vp = self.viewport();
        // (Depth is written, and only what's nearer drawn: every bit of the shadow is at the
        // same depth, so where two overlap the second isn't drawn and nothing gets darker
        // twice.)
        // (No nudge towards the camera: at this distance the smallest would lift the shadow
        // over a card lying on the table. `z` is given a little above what it falls on.)
        let pipe = Pipeline { cull: Cull::None, blend: Blend::Alpha, depth_write: true, depth_compare: Compare::Less, ..Pipeline::SOLID };
        let shader = Shade { mvp: self.view_proj.mul(&flat).mul(model), dark };
        let mut t = Target::new(self.w, self.h, &mut self.px, Some(&mut self.depth));
        self.triangles += super::draw(&mut t, &vp, &pipe, &shader, &mesh.vertices, Some(&mesh.indices)).triangles;
    }

    /// Everything drawn so far is behind whatever comes next (the floor, far off: so the
    /// things on it and their shadows needn't be told from it by depth).
    pub fn behind(&mut self) {
        self.depth.fill(1.0);
    }

    /// The shadows of many things on the floor at height `z`, `dark` from 0 to 1: each
    /// thing (`mesh`, already in its place) flattened along the light, every place in any
    /// of them darkened once (whole solids can be given: their faces overlap in shadow).
    pub fn shadows(&mut self, meshes: &[&Mesh], z: f32, dark: f32) {
        if self.light[2] <= 0.05 {
            return;
        }
        let (kx, ky) = (self.light[0] / self.light[2], self.light[1] / self.light[2]);
        let flat = Mat4([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [-kx, -ky, 0.0, 0.0], [kx * z, ky * z, z, 1.0]]);
        let n = self.w * self.h;
        if self.shade.len() != n {
            self.shade = vec![0; n];
        } else {
            self.shade.fill(0);
        }
        let vp = self.viewport();
        // (Marked where nothing nearer hides the floor; nothing written to the depth.)
        let pipe = Pipeline { cull: Cull::None, blend: Blend::Opaque, depth_write: false, depth_compare: Compare::Less, ..Pipeline::SOLID };
        let shader = Shade { mvp: self.view_proj.mul(&flat), dark: 1.0 };
        for m in meshes {
            if m.indices.is_empty() {
                continue;
            }
            let mut t = Target::new(self.w, self.h, &mut self.shade, Some(&mut self.depth));
            self.triangles += super::draw(&mut t, &vp, &pipe, &shader, &m.vertices, Some(&m.indices)).triangles;
        }
        let keep = ((1.0 - dark.clamp(0.0, 1.0)) * 256.0) as u32;
        let dst = Shared(self.px.as_mut_ptr());
        let shade = &self.shade;
        let w = self.w;
        crate::math::par::run(self.h.div_ceil(16), &|part| {
            let dst = &dst;
            for y in part * 16..((part + 1) * 16).min(shade.len() / w) {
                for x in y * w..(y + 1) * w {
                    if shade[x] != 0 {
                        // SAFETY: each part writes only its own rows.
                        unsafe {
                            let p = dst.0.add(x);
                            let c = *p;
                            *p = (c & 0xFF00_0000) | ((((c & 0x00FF_00FF) * keep) >> 8) & 0x00FF_00FF) | ((((c & 0x0000_FF00) * keep) >> 8) & 0x0000_FF00);
                        }
                    }
                }
            }
        });
    }

    /// What's drawn so far is the part that stays: `back` starts later pictures from it.
    pub fn keep(&mut self) {
        self.kept.clone_from(&self.px);
        self.kept_depth.clone_from(&self.depth);
        self.has_kept = true;
    }

    /// Start again from the kept part (false if there's none of this size: draw it all).
    pub fn back(&mut self) -> bool {
        if !self.has_kept || self.kept.len() != self.px.len() {
            return false;
        }
        self.px.copy_from_slice(&self.kept);
        self.depth.copy_from_slice(&self.kept_depth);
        true
    }

    pub fn forget(&mut self) {
        self.has_kept = false;
    }

    /// What's drawn from now on is drawn where it is, not a fraction of a pixel aside (the
    /// moving things over a kept picture).
    pub fn steady(&mut self) {
        self.aside = (0.0, 0.0);
    }

    /// Where a place in the world is in the picture (pixels), if it's in front of the
    /// camera.
    pub fn spot(&self, p: V3) -> Option<(f32, f32)> {
        let c = self.view_proj.transform([p[0], p[1], p[2], 1.0]);
        if c[3] <= 1e-6 {
            return None;
        }
        Some(((c[0] / c[3] + 1.0) * 0.5 * self.w as f32, (c[1] / c[3] + 1.0) * 0.5 * self.h as f32))
    }

    /// The line of sight through a pixel: where it starts, and its direction (one long).
    pub fn ray(&self, x: f32, y: f32) -> (V3, V3) {
        let aspect = self.w as f32 / self.h.max(1) as f32;
        let nx = (2.0 * x / self.w.max(1) as f32 - 1.0) * self.tan_half * aspect;
        let ny = (1.0 - 2.0 * y / self.h.max(1) as f32) * self.tan_half;
        let d = math::normalize(math::add(self.forward, math::add(math::scale(self.right, nx), math::scale(self.up, ny))));
        (self.eye, d)
    }

    /// Where a pixel's line of sight meets the flat surface through `p` that faces the
    /// camera (to move a thing about at the depth it was picked up at).
    pub fn facing_point(&self, x: f32, y: f32, p: V3) -> V3 {
        let (o, d) = self.ray(x, y);
        let along = math::dot(d, self.forward);
        if along.abs() < 1e-6 {
            return p;
        }
        let t = math::dot(math::sub(p, o), self.forward) / along;
        math::add(o, math::scale(d, t))
    }

    /// Where a pixel's line of sight meets the level `z`.
    pub fn on_table(&self, x: f32, y: f32, z: f32) -> Option<V3> {
        let (o, d) = self.ray(x, y);
        if d[2].abs() < 1e-6 {
            return None;
        }
        let t = (z - o[2]) / d[2];
        (t > 0.0).then(|| math::add(o, math::scale(d, t)))
    }

    /// The picture, onto a screen of pixels `cw` by `ch`, its top left corner at (x, y); each
    /// pixel's top byte `mark`.
    pub fn show_into(&self, px: &mut [u32], cw: usize, ch: usize, x: i32, y: i32, mark: u32) {
        for row in 0..self.h {
            let sy = y + row as i32;
            if sy < 0 || sy as usize >= ch {
                continue;
            }
            let (x0, x1) = (x.max(0), (x + self.w as i32).min(cw as i32));
            if x1 <= x0 {
                continue;
            }
            let from = row * self.w + (x0 - x) as usize;
            let to = sy as usize * cw + x0 as usize;
            let n = (x1 - x0) as usize;
            for (o, &p) in px[to..to + n].iter_mut().zip(&self.px[from..from + n]) {
                *o = (p & 0x00FF_FFFF) | mark;
            }
        }
    }

    /// The picture so far.
    pub fn pixels(&self) -> &[u32] {
        &self.px
    }

    /// The picture so far, to draw on directly (stars, say, before anything else).
    pub fn pixels_mut(&mut self) -> &mut [u32] {
        &mut self.px
    }

    /// The camera's right, up and forward (each one long): for things turned to face it.
    pub fn axes(&self) -> (V3, V3, V3) {
        (self.right, self.up, self.forward)
    }

    /// The camera's view and projection together (world to clip space).
    pub fn view_proj(&self) -> Mat4 {
        self.view_proj
    }

    /// Triangles drawn with a shader of the scene's own (water, a coat's pattern), with the
    /// smooth-edges nudge and the depth buffer the stage's things are drawn with.
    pub fn draw<S: Shader>(&mut self, shader: &S, pipe: &Pipeline, vertices: &[S::Vertex], indices: Option<&[u32]>) {
        let vp = self.viewport();
        let mut t = Target::new(self.w, self.h, &mut self.px, Some(&mut self.depth));
        self.triangles += super::draw(&mut t, &vp, pipe, shader, vertices, indices).triangles;
    }
}

/// Where a rigid body is and how it's turned (`math::rigid3`'s place and matrix), as the
/// matrix that puts a mesh there.
pub fn pose(pos: [f64; 3], m: &[[f64; 3]; 3]) -> Mat4 {
    Mat4([[m[0][0] as f32, m[1][0] as f32, m[2][0] as f32, 0.0], [m[0][1] as f32, m[1][1] as f32, m[2][1] as f32, 0.0], [m[0][2] as f32, m[1][2] as f32, m[2][2] as f32, 0.0], [pos[0] as f32, pos[1] as f32, pos[2] as f32, 1.0]])
}


// ---- shapes ---------------------------------------------------------------------------------------

/// Many things of one look gathered into one mesh, each moved to its place.
#[derive(Default)]
pub struct Batch {
    pub mesh: Mesh,
}

impl Batch {
    pub fn clear(&mut self) {
        self.mesh.vertices.clear();
        self.mesh.indices.clear();
    }

    /// `m` moved by `model`.
    pub fn add(&mut self, m: &Mesh, model: &Mat4) {
        self.add_part(m, model, [0.0, 0.0, 1.0, 1.0]);
    }

    /// `m` moved by `model`, its picture the part `part` of the sheet (left, top, right,
    /// bottom, each from 0 to 1).
    pub fn add_part(&mut self, m: &Mesh, model: &Mat4, part: [f32; 4]) {
        let base = self.mesh.vertices.len() as u32;
        for v in &m.vertices {
            self.mesh.vertices.push(Vertex { pos: model.point(v.pos), normal: math::normalize(model.direction(v.normal)), uv: [part[0] + (part[2] - part[0]) * v.uv[0], part[1] + (part[3] - part[1]) * v.uv[1]] });
        }
        self.mesh.indices.extend(m.indices.iter().map(|i| i + base));
    }
}

fn quad(m: &mut Mesh, p: [V3; 4], uv: [[f32; 2]; 4]) {
    let n = math::normalize(math::cross(math::sub(p[1], p[0]), math::sub(p[2], p[0])));
    let base = m.vertices.len() as u32;
    for k in 0..4 {
        m.vertices.push(Vertex { pos: p[k], normal: n, uv: uv[k] });
    }
    m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// A flat rectangle on the table (z = 0), facing up, its middle at the origin: its picture
/// the right way up seen from the -y side.
pub fn plate(w: f32, d: f32) -> Mesh {
    let mut m = Mesh::default();
    let (x, y) = (w / 2.0, d / 2.0);
    quad(&mut m, [[-x, -y, 0.0], [x, -y, 0.0], [x, y, 0.0], [-x, y, 0.0]], [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]]);
    m
}

/// A block standing on the table, `w` by `d` and `h` high, its top edges cut off by
/// `bevel`. The top shows the whole picture; the sides show the picture's top left corner
/// (so a sheet's part with a plain border gives plain sides).
pub fn block(w: f32, d: f32, h: f32, bevel: f32) -> Mesh {
    let mut m = Mesh::default();
    let (x, y) = (w / 2.0, d / 2.0);
    let b = bevel.min(x).min(y).min(h).max(0.0);
    let (tx, ty) = (x - b, y - b);
    let corner = [[0.0, 0.0]; 4];
    // The top.
    quad(&mut m, [[-tx, -ty, h], [tx, -ty, h], [tx, ty, h], [-tx, ty, h]], [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]]);
    // Each side: the slope down from the top, then the wall.
    let ring = |z: f32, ex: f32, ey: f32| [[-ex, -ey, z], [ex, -ey, z], [ex, ey, z], [-ex, ey, z]];
    let (top, mid, low) = (ring(h, tx, ty), ring(h - b, x, y), ring(0.0, x, y));
    for k in 0..4 {
        let j = (k + 1) % 4;
        if b > 0.0 {
            quad(&mut m, [mid[k], mid[j], top[j], top[k]], corner);
        }
        quad(&mut m, [low[k], low[j], mid[j], mid[k]], corner);
    }
    // And underneath (seen when it's thrown in the air).
    quad(&mut m, [low[3], low[2], low[1], low[0]], corner);
    m
}

/// A round thing standing on the table: radius `r0` at the bottom and `r1` at the top, `h`
/// high, `n` sides, with a lid (the picture on the lid).
pub fn drum(r0: f32, r1: f32, h: f32, n: u32) -> Mesh {
    let n = n.max(3);
    let mut m = Mesh::default();
    let slope = (r0 - r1) / h.max(1e-6);
    for i in 0..=n {
        let a = i as f32 / n as f32 * core::f32::consts::TAU;
        let (s, c) = (libm::sinf(a), libm::cosf(a));
        let normal = math::normalize([c, s, slope]);
        m.vertices.push(Vertex { pos: [r0 * c, r0 * s, 0.0], normal, uv: [0.0, 0.0] });
        m.vertices.push(Vertex { pos: [r1 * c, r1 * s, h], normal, uv: [0.0, 0.0] });
    }
    for i in 0..n {
        let k = i * 2;
        m.indices.extend_from_slice(&[k, k + 2, k + 3, k, k + 3, k + 1]);
    }
    // The lid.
    let centre = m.vertices.len() as u32;
    m.vertices.push(Vertex { pos: [0.0, 0.0, h], normal: [0.0, 0.0, 1.0], uv: [0.5, 0.5] });
    for i in 0..=n {
        let a = i as f32 / n as f32 * core::f32::consts::TAU;
        let (s, c) = (libm::sinf(a), libm::cosf(a));
        m.vertices.push(Vertex { pos: [r1 * c, r1 * s, h], normal: [0.0, 0.0, 1.0], uv: [0.5 + 0.5 * c, 0.5 - 0.5 * s] });
    }
    for i in 0..n {
        m.indices.extend_from_slice(&[centre, centre + 1 + i, centre + 2 + i]);
    }
    m
}

/// An outline on the table (anticlockwise seen from above, bulging outwards everywhere)
/// pulled up to `h`: walls, and a lid.
pub fn prism(outline: &[[f32; 2]], h: f32) -> Mesh {
    let mut m = Mesh::default();
    let n = outline.len();
    if n < 3 {
        return m;
    }
    for k in 0..n {
        let (a, b) = (outline[k], outline[(k + 1) % n]);
        quad(&mut m, [[a[0], a[1], 0.0], [b[0], b[1], 0.0], [b[0], b[1], h], [a[0], a[1], h]], [[0.0, 0.0]; 4]);
    }
    let base = m.vertices.len() as u32;
    for p in outline {
        m.vertices.push(Vertex { pos: [p[0], p[1], h], normal: [0.0, 0.0, 1.0], uv: [0.0, 0.0] });
    }
    for k in 1..n as u32 - 1 {
        m.indices.extend_from_slice(&[base, base + k, base + k + 1]);
    }
    m
}

/// A bar with round ends lying on the table from `a` to `b`: `ra` and `rb` the ends' radii,
/// `h` high (a flipper, a rail, a rubber).
pub fn bar(a: [f32; 2], b: [f32; 2], ra: f32, rb: f32, h: f32) -> Mesh {
    let d = [b[0] - a[0], b[1] - a[1]];
    let l = libm::sqrtf(d[0] * d[0] + d[1] * d[1]).max(1e-6);
    let along = libm::atan2f(d[1], d[0]);
    // (The two circles' outer tangents meet them this far round from straight across.)
    let lean = libm::asinf(((ra - rb) / l).clamp(-1.0, 1.0));
    let mut outline = Vec::new();
    let steps = 8;
    for i in 0..=steps {
        let t = along + core::f32::consts::FRAC_PI_2 - lean + (core::f32::consts::PI + 2.0 * lean) * i as f32 / steps as f32;
        outline.push([a[0] + ra * libm::cosf(t), a[1] + ra * libm::sinf(t)]);
    }
    for i in 0..=steps {
        let t = along - core::f32::consts::FRAC_PI_2 + lean + (core::f32::consts::PI - 2.0 * lean) * i as f32 / steps as f32;
        outline.push([b[0] + rb * libm::cosf(t), b[1] + rb * libm::sinf(t)]);
    }
    prism(&outline, h)
}

/// A card lying on the table, face up: `w` by `d`, `t` thick, its corners rounded by `r`.
/// `face` and `back` are their parts of the sheet of pictures (left, top, right, bottom);
/// the edge all round shows the sheet at `edge` (a white place on it).
pub fn card(w: f32, d: f32, t: f32, r: f32, face: [f32; 4], back: [f32; 4], edge: [f32; 2]) -> Mesh {
    let mut m = Mesh::default();
    let (x, y) = (w / 2.0, d / 2.0);
    let r = r.min(x).min(y);
    // The outline: four rounded corners, anticlockwise.
    let mut out: Vec<[f32; 2]> = Vec::new();
    let steps = 4;
    for (cx, cy, a0) in [(x - r, y - r, 0.0f32), (-x + r, y - r, 0.25), (-x + r, -y + r, 0.5), (x - r, -y + r, 0.75)] {
        for i in 0..=steps {
            let a = (a0 + 0.25 * i as f32 / steps as f32) * core::f32::consts::TAU;
            out.push([cx + r * libm::cosf(a), cy + r * libm::sinf(a)]);
        }
    }
    let n = out.len() as u32;
    // The face (z = t, its picture upright seen from -y) and the back (z = 0, facing down,
    // upright when the card is turned over about its long axis).
    let top = m.vertices.len() as u32;
    for p in &out {
        let (u, v) = ((p[0] + x) / w, (y - p[1]) / d);
        m.vertices.push(Vertex { pos: [p[0], p[1], t], normal: [0.0, 0.0, 1.0], uv: [face[0] + (face[2] - face[0]) * u, face[1] + (face[3] - face[1]) * v] });
    }
    for k in 1..n - 1 {
        m.indices.extend_from_slice(&[top, top + k, top + k + 1]);
    }
    let under = m.vertices.len() as u32;
    for p in &out {
        let (u, v) = ((x - p[0]) / w, (y - p[1]) / d);
        m.vertices.push(Vertex { pos: [p[0], p[1], 0.0], normal: [0.0, 0.0, -1.0], uv: [back[0] + (back[2] - back[0]) * u, back[1] + (back[3] - back[1]) * v] });
    }
    for k in 1..n - 1 {
        m.indices.extend_from_slice(&[under, under + k + 1, under + k]);
    }
    for k in 0..out.len() {
        let (a, b) = (out[k], out[(k + 1) % out.len()]);
        quad(&mut m, [[a[0], a[1], 0.0], [b[0], b[1], 0.0], [b[0], b[1], t], [a[0], a[1], t]], [edge; 4]);
    }
    m
}
