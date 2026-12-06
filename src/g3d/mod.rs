//! Solon's 3D graphics core: Vulkan's model of drawing, carried out by the processor.
//!
//! Solon has no driver for any graphics chip's 3D side, and on most chips can't soon have
//! one. What it can have is the part above the driver, shaped so that a driver (or a program
//! written for another system) fits under or onto it later without anything being
//! reinvented. So this follows Vulkan, the open standard the others are translated to
//! (Direct3D by DXVK and VKD3D, which is how Proton runs Windows games; OpenGL by Zink;
//! WebGPU and Metal share its model), in every rule that decides which pixels come out:
//!
//! - **Stages.** A vertex shader turns each vertex into a clip-space position and up to
//!   four interpolated vectors ("varyings", Vulkan's `Location` outputs); primitives are
//!   assembled, clipped to the view volume, divided by w, moved to the viewport and
//!   rasterized; a fragment shader turns each covered pixel's varyings into a colour; depth
//!   test and blending follow.
//! - **Coordinates.** Clip space as Vulkan's: -w <= x, y <= w with y pointing **down**,
//!   0 <= z <= w. Depth 0 is near. The viewport transform is the specification's.
//! - **Which pixels.** A pixel is covered if its centre is inside the triangle; a centre
//!   exactly on an edge belongs to the triangle whose top or left edge it is (the top-left
//!   rule), so triangles sharing an edge draw each pixel once. Positions are snapped to
//!   1/16 of a pixel and the coverage test is done in whole numbers, so it is exact.
//! - **Facing.** The sign of the triangle's area in framebuffer coordinates, with the
//!   specification's formula; either winding can be front, either side culled.
//! - **Interpolation.** Varyings are perspective-correct (interpolated as v/w and 1/w);
//!   depth is interpolated linearly in screen space, as z/w must be.
//!
//! What stands in for Vulkan's objects: a `Pipeline` is the fixed state of a graphics
//! pipeline (topology, culling, depth, blending); a `Target` is the colour and depth
//! attachments of a render pass; a `Texture` with a `Sampler` is a sampled image; a vertex
//! buffer is a slice of the shader's `Vertex` type and an index buffer a slice of `u32`; a
//! `Shader` is the vertex and fragment stage pair with its uniforms as fields. Shaders are
//! Rust code for now, compiled into Solon like everything else; taking them as SPIR-V (what
//! GLSL and Direct3D's HLSL both compile to) is the next stage, and needs nothing here to
//! change shape.
//!
//! Lines and points (since the 3D Editor): a line covers one pixel per column, or per row
//! if it's steeper, along its longer direction (as Bresenham lines do), its far end left
//! out so the segments of a strip meet without drawing a pixel twice; a point is a square of
//! pixels whose centres are within it. Both are clipped, depth-tested and shaded like
//! triangles, on the core that asks (there are few of them). A constant depth bias moves a
//! primitive's depth before the test (edges drawn over the faces they belong to).
//!
//! Not here yet: SPIR-V shaders, multisampling, mipmaps, stencil, several colour
//! attachments, a graphics chip doing any of it.
//!
//! The work is spread over the processor's cores: vertices are shaded in chunks, then the
//! picture is cut into horizontal bands and each core rasterizes whole bands, every
//! triangle in the order it was drawn, so the result doesn't depend on how many cores took
//! part. This file uses nothing of the kernel but `alloc` and `libm`: `tools/g3dtest` runs
//! it on another computer and checks the rules above pixel by pixel.

// (The whole of the model is here, and `tools/g3dtest` checks all of it; Solon's own first
// user, the 3D Viewer, needs only part.)
#![allow(dead_code)]

use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

mod f4;
pub mod math;
pub mod mesh;
pub mod path;
pub mod pbr;
pub mod poly;
pub mod post;
pub mod rt;

pub type V4 = [f32; 4];
/// How many interpolated vectors a shader may pass from vertex to fragment stage.
pub const MAX_VARYINGS: usize = 4;
pub type Varyings = [V4; MAX_VARYINGS];

/// Which side of a triangle isn't drawn (VkCullModeFlags).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cull {
    None,
    Back,
    Front,
}

/// VkCompareOp, for the depth test.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Compare {
    Never,
    Less,
    Equal,
    LessOrEqual,
    Greater,
    NotEqual,
    GreaterOrEqual,
    Always,
}

impl Compare {
    fn pass(self, new: f32, old: f32) -> bool {
        match self {
            Compare::Never => false,
            Compare::Less => new < old,
            Compare::Equal => new == old,
            Compare::LessOrEqual => new <= old,
            Compare::Greater => new > old,
            Compare::NotEqual => new != old,
            Compare::GreaterOrEqual => new >= old,
            Compare::Always => true,
        }
    }
}

/// How a fragment's colour meets what's there (the common VkPipelineColorBlendAttachmentState
/// settings).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Blend {
    /// Replaces it.
    Opaque,
    /// Source alpha over it.
    Alpha,
    /// Added to it.
    Add,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Topology {
    TriangleList,
    TriangleStrip,
    /// Two vertices a line; each vertex joined to the next.
    LineList,
    LineStrip,
    PointList,
}

/// A graphics pipeline's fixed state.
#[derive(Clone, Copy, Debug)]
pub struct Pipeline {
    pub topology: Topology,
    pub cull: Cull,
    /// Counter-clockwise triangles (in framebuffer coordinates, as Vulkan measures) are the
    /// front ones; otherwise clockwise ones.
    pub front_ccw: bool,
    pub depth_test: bool,
    pub depth_write: bool,
    pub depth_compare: Compare,
    pub blend: Blend,
    /// Added to every fragment's depth before the test (negative: nearer). In depth units,
    /// a simpler form of Vulkan's depthBiasConstantFactor.
    pub depth_bias: f32,
    /// Lines' width and points' size, in pixels.
    pub line_width: f32,
    pub point_size: f32,
}

impl Pipeline {
    /// Solid things whose triangles go counter-clockwise seen from outside (as model files
    /// have them), through a `math::Mat4::perspective` camera.
    pub const SOLID: Pipeline = Pipeline { topology: Topology::TriangleList, cull: Cull::Back, front_ccw: true, depth_test: true, depth_write: true, depth_compare: Compare::Less, blend: Blend::Opaque, depth_bias: 0.0, line_width: 1.0, point_size: 1.0 };
    /// Lines over solid things: depth-tested, not written, pulled a little nearer.
    pub const OVERLAY_LINES: Pipeline = Pipeline { topology: Topology::LineList, cull: Cull::None, front_ccw: true, depth_test: true, depth_write: false, depth_compare: Compare::LessOrEqual, blend: Blend::Opaque, depth_bias: -0.0002, line_width: 1.0, point_size: 1.0 };
}

/// Where in the target the picture goes (VkViewport), in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Viewport {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub min_depth: f32,
    pub max_depth: f32,
}

impl Viewport {
    pub fn whole(t: &Target) -> Viewport {
        Viewport { x: 0.0, y: 0.0, w: t.w as f32, h: t.h as f32, min_depth: 0.0, max_depth: 1.0 }
    }
}

/// What's drawn onto: rows of X8R8G8B8 pixels, and depth values if there's a depth test.
pub struct Target<'a> {
    pub w: usize,
    pub h: usize,
    pub color: &'a mut [u32],
    pub depth: Option<&'a mut [f32]>,
    /// Light instead of screen colours: a floating-point attachment (as Vulkan's
    /// R32G32B32_SFLOAT), red, green and blue with no upper limit. When it's there the
    /// fragment stage's colours go here unclamped (and blend here), `color` is left alone,
    /// and `post` develops the light into a picture afterwards.
    pub hdr: Option<&'a mut [math::V3]>,
}

impl<'a> Target<'a> {
    /// Screen colours and, if wanted, depth.
    pub fn new(w: usize, h: usize, color: &'a mut [u32], depth: Option<&'a mut [f32]>) -> Target<'a> {
        Target { w, h, color, depth, hdr: None }
    }

    pub fn clear(&mut self, color: Option<u32>, depth: Option<f32>) {
        if let Some(c) = color {
            self.color.fill(c);
        }
        if let (Some(d), Some(buf)) = (depth, self.depth.as_deref_mut()) {
            buf.fill(d);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Filter {
    Nearest,
    Linear,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Address {
    Repeat,
    ClampToEdge,
}

#[derive(Clone, Copy, Debug)]
pub struct Sampler {
    pub filter: Filter,
    pub address: Address,
    /// Up to this many samples along the direction a slanted surface squeezes the image in
    /// (VkSamplerCreateInfo's maxAnisotropy; 0 or 1: none). Only with smaller copies
    /// (`Texture::with_mips`) and `sample_grad`.
    pub anisotropy: u8,
}

impl Sampler {
    pub const fn new(filter: Filter, address: Address) -> Sampler {
        Sampler { filter, address, anisotropy: 1 }
    }
}

/// An image to sample: rows of A8R8G8B8 pixels (sRGB, as pictures are stored).
pub struct Texture {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
    /// Smaller copies, each half the size of the one before, down to one pixel (the mip
    /// levels after the first): what a surface far away or seen at a slant is sampled from.
    pub mips: Vec<Texture>,
}

impl Texture {
    pub fn new(w: usize, h: usize, px: Vec<u32>) -> Texture {
        Texture { w, h, px, mips: Vec::new() }
    }

    /// Make the smaller copies: each pixel the average of the four it stands for, taken in
    /// linear light (averaging the stored sRGB values would darken fine patterns).
    pub fn with_mips(mut self) -> Texture {
        let to: Vec<f32> = (0..256).map(|k| pbr::srgb_to_linear(k as f32 / 255.0)).collect();
        let back = |v: f32| (pbr::linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0 + 0.5) as u32;
        self.mips.clear();
        let (mut w, mut h) = (self.w, self.h);
        let mut src = self.px.clone();
        while w > 1 || h > 1 {
            let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
            let mut px = Vec::with_capacity(nw * nh);
            for y in 0..nh {
                for x in 0..nw {
                    let mut sum = [0.0f32; 4];
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let p = src[(y * 2 + dy).min(h - 1) * w + (x * 2 + dx).min(w - 1)];
                        sum[0] += to[((p >> 16) & 255) as usize];
                        sum[1] += to[((p >> 8) & 255) as usize];
                        sum[2] += to[(p & 255) as usize];
                        sum[3] += (p >> 24) as f32;
                    }
                    px.push(((sum[3] / 4.0 + 0.5) as u32) << 24 | back(sum[0] / 4.0) << 16 | back(sum[1] / 4.0) << 8 | back(sum[2] / 4.0));
                }
            }
            src = px.clone();
            self.mips.push(Texture { w: nw, h: nh, px, mips: Vec::new() });
            (w, h) = (nw, nh);
        }
        self
    }

    fn level(&self, k: usize) -> &Texture {
        if k == 0 { self } else { &self.mips[(k - 1).min(self.mips.len() - 1)] }
    }

    /// The colour at (u, v) where the image is changing by `ddx` and `ddy` (in u and v) from
    /// one pixel of the screen to the next across and down (GLSL's `textureGrad`): from the
    /// two copies whose pixels come nearest the screen's in size, blended (trilinear), and
    /// with `anisotropy` several of those along the direction the image is squeezed most,
    /// so a floor running into the distance stays sharp instead of blurring.
    pub fn sample_grad(&self, s: Sampler, u: f32, v: f32, ddx: [f32; 2], ddy: [f32; 2]) -> V4 {
        if self.mips.is_empty() || s.filter == Filter::Nearest {
            return self.sample(s, u, v);
        }
        // How many of the image's pixels a screen pixel spans, each way.
        let (ax, ay) = ([ddx[0] * self.w as f32, ddx[1] * self.h as f32], [ddy[0] * self.w as f32, ddy[1] * self.h as f32]);
        let (lx, ly) = (libm::sqrtf(ax[0] * ax[0] + ax[1] * ax[1]), libm::sqrtf(ay[0] * ay[0] + ay[1] * ay[1]));
        let (major, minor, along) = if lx >= ly { (lx, ly, ddx) } else { (ly, lx, ddy) };
        let taps = if s.anisotropy > 1 && minor > 0.0 { libm::ceilf((major / minor).min(s.anisotropy as f32)) as usize } else { 1 }.max(1);
        let span = (major / taps as f32).max(1e-8);
        let lod = (libm::log2f(span)).clamp(0.0, self.mips.len() as f32);
        let (l0, f) = (libm::floorf(lod) as usize, lod - libm::floorf(lod));
        let mut sum = [0.0f32; 4];
        for k in 0..taps {
            let t = (k as f32 + 0.5) / taps as f32 - 0.5;
            let (uu, vv) = (u + along[0] * t, v + along[1] * t);
            let a = self.level(l0).sample(s, uu, vv);
            let c = if f > 0.0 {
                let b = self.level(l0 + 1).sample(s, uu, vv);
                core::array::from_fn(|i| a[i] + (b[i] - a[i]) * f)
            } else {
                a
            };
            for i in 0..4 {
                sum[i] += c[i];
            }
        }
        sum.map(|c| c / taps as f32)
    }

    fn texel(&self, x: i32, y: i32, address: Address) -> V4 {
        let wrap = |v: i32, n: i32| match address {
            Address::Repeat => v.rem_euclid(n),
            Address::ClampToEdge => v.clamp(0, n - 1),
        };
        let p = self.px[wrap(y, self.h as i32) as usize * self.w + wrap(x, self.w as i32) as usize];
        [((p >> 16) & 255) as f32 / 255.0, ((p >> 8) & 255) as f32 / 255.0, (p & 255) as f32 / 255.0, (p >> 24) as f32 / 255.0]
    }

    /// The colour at (u, v), each running 0 to 1 across the image (texel centres at half
    /// steps, as Vulkan samples).
    pub fn sample(&self, s: Sampler, u: f32, v: f32) -> V4 {
        if self.w == 0 || self.h == 0 {
            return [0.0; 4];
        }
        let (x, y) = (u * self.w as f32, v * self.h as f32);
        if s.filter == Filter::Nearest {
            return self.texel(libm::floorf(x) as i32, libm::floorf(y) as i32, s.address);
        }
        let (x, y) = (x - 0.5, y - 0.5);
        let (x0, y0) = (libm::floorf(x), libm::floorf(y));
        let (fx, fy) = (x - x0, y - y0);
        let (x0, y0) = (x0 as i32, y0 as i32);
        let (a, b, c, d) = (self.texel(x0, y0, s.address), self.texel(x0 + 1, y0, s.address), self.texel(x0, y0 + 1, s.address), self.texel(x0 + 1, y0 + 1, s.address));
        core::array::from_fn(|k| (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy)
    }
}

/// The two programmable stages, with whatever they need (matrices, lights, textures: the
/// uniforms) as the implementing type's fields.
pub trait Shader: Sync {
    /// One element of the vertex buffer.
    type Vertex: Sync;
    /// How many of the varyings are used (the rest aren't interpolated).
    const VARYINGS: usize;
    /// The vertex stage: the clip-space position (Vulkan's `gl_Position`), and the varyings.
    fn vertex(&self, v: &Self::Vertex, out: &mut Varyings) -> V4;
    /// The fragment stage: red, green, blue and alpha from 0 to 1, or None to draw nothing
    /// (`discard`). `front`: the triangle faces the viewer (`gl_FrontFacing`).
    fn fragment(&self, varyings: &Varyings, front: bool) -> Option<V4>;
    /// The fragment stage wants to know how fast the varyings change from one pixel to the
    /// next (GLSL's `dFdx` and `dFdy`, which is how a texture's level is chosen): then
    /// `fragment_d` is called instead of `fragment`. They're worked out exactly from the
    /// triangle, not from neighbouring pixels.
    const DERIVATIVES: bool = false;
    fn fragment_d(&self, varyings: &Varyings, _dx: &Varyings, _dy: &Varyings, front: bool) -> Option<V4> {
        self.fragment(varyings, front)
    }
}

/// What one draw call did.
#[derive(Clone, Copy, Default, Debug)]
pub struct Stats {
    /// Primitives (triangles, lines or points) handed in, and those left after clipping and
    /// culling.
    pub triangles: u32,
    pub drawn: u32,
}

// ---- spreading work over the cores -------------------------------------------------------

/// The function that runs `f(0) .. f(n - 1)` on every core (0: none set, one after another).
static RUNNER: AtomicUsize = AtomicUsize::new(0);
static THREADS: AtomicUsize = AtomicUsize::new(1);

/// Give the renderer something to spread its work with (in the kernel: `smp::run`).
pub fn set_runner(run: fn(usize, &(dyn Fn(usize) + Sync)), threads: usize) {
    RUNNER.store(run as usize, Relaxed);
    THREADS.store(threads.max(1), Relaxed);
}

fn run(n: usize, f: &(dyn Fn(usize) + Sync)) {
    let r = RUNNER.load(Relaxed);
    if r == 0 || n <= 1 {
        (0..n).for_each(f);
    } else {
        let run: fn(usize, &(dyn Fn(usize) + Sync)) = unsafe { core::mem::transmute(r) };
        run(n, f);
    }
}

/// A pointer several cores write through, each to its own part.
struct Shared<T>(*mut T);
unsafe impl<T> Sync for Shared<T> {}

// ---- drawing -----------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Shaded {
    pos: V4,
    var: Varyings,
}

/// A triangle ready to rasterize: corners in 1/16 pixels (wound so the inside is where
/// the edge functions are positive), depth, 1/w and the varyings over w at each corner.
struct Tri {
    x: [i32; 3],
    y: [i32; 3],
    z: [f32; 3],
    inv_w: [f32; 3],
    var: [Varyings; 3],
    front: bool,
    /// Pixels it can touch: x0, y0 (inclusive), x1, y1 (exclusive).
    bbox: [i32; 4],
}

const SUB: f32 = 16.0;

/// Draw triangles from `vertices` (taken three at a time, or as `indices` say).
pub fn draw<S: Shader>(t: &mut Target, vp: &Viewport, pipe: &Pipeline, shader: &S, vertices: &[S::Vertex], indices: Option<&[u32]>) -> Stats {
    let mut stats = Stats::default();
    let pixels = t.w * t.h;
    if t.w == 0 || t.h == 0 || vertices.is_empty() || (t.color.len() < pixels && !t.hdr.as_ref().is_some_and(|h| h.len() >= pixels)) {
        return stats;
    }
    // Where colours go: light if there's a floating-point attachment, else screen pixels.
    let hdr = t.hdr.as_deref_mut().filter(|h| h.len() >= pixels).map(|h| h.as_mut_ptr());
    let nv = S::VARYINGS.min(MAX_VARYINGS);
    // The vertex stage, each vertex once, a chunk a core.
    let mut shaded = vec![Shaded { pos: [0.0; 4], var: [[0.0; 4]; MAX_VARYINGS] }; vertices.len()];
    {
        const CHUNK: usize = 2048;
        let out = Shared(shaded.as_mut_ptr());
        run(vertices.len().div_ceil(CHUNK), &|c| {
            let out = &out;
            for i in c * CHUNK..((c + 1) * CHUNK).min(vertices.len()) {
                let mut var = [[0.0; 4]; MAX_VARYINGS];
                let pos = shader.vertex(&vertices[i], &mut var);
                unsafe { out.0.add(i).write(Shaded { pos, var }) };
            }
        });
    }
    // Assembly: clip, divide, move to the viewport, cull.
    let count = indices.map_or(vertices.len(), |i| i.len());
    let index = |k: usize| indices.map_or(k, |i| i[k] as usize);
    let scissor = [(libm::floorf(vp.x) as i32).max(0), (libm::floorf(vp.y) as i32).max(0), (libm::ceilf(vp.x + vp.w) as i32).min(t.w as i32), (libm::ceilf(vp.y + vp.h) as i32).min(t.h as i32)];
    if matches!(pipe.topology, Topology::LineList | Topology::LineStrip | Topology::PointList) {
        let mut out = Small { w: t.w, scissor, color: t.color.as_mut_ptr(), hdr, depth: t.depth.as_deref_mut().filter(|d| d.len() >= t.w * t.h).map(|d| d.as_mut_ptr()) };
        match pipe.topology {
            Topology::PointList => {
                for k in 0..count {
                    let i = index(k);
                    if i < shaded.len() {
                        stats.triangles += 1;
                        stats.drawn += point(&shaded[i], nv, vp, pipe, shader, &mut out) as u32;
                    }
                }
            }
            _ => {
                let nlines = if pipe.topology == Topology::LineList { count / 2 } else { count.saturating_sub(1) };
                for n in 0..nlines {
                    let (a, b) = if pipe.topology == Topology::LineList { (index(n * 2), index(n * 2 + 1)) } else { (index(n), index(n + 1)) };
                    if a < shaded.len() && b < shaded.len() {
                        stats.triangles += 1;
                        stats.drawn += line(&shaded[a], &shaded[b], nv, vp, pipe, shader, &mut out) as u32;
                    }
                }
            }
        }
        return stats;
    }
    let ntri = match pipe.topology {
        Topology::TriangleStrip => count.saturating_sub(2),
        _ => count / 3,
    };
    let mut tris: Vec<Tri> = Vec::with_capacity(ntri);
    for n in 0..ntri {
        let ids = match pipe.topology {
            // Every other triangle of a strip is wound the other way round.
            Topology::TriangleStrip if n % 2 == 1 => [index(n + 1), index(n), index(n + 2)],
            Topology::TriangleStrip => [index(n), index(n + 1), index(n + 2)],
            _ => [index(n * 3), index(n * 3 + 1), index(n * 3 + 2)],
        };
        if ids.iter().any(|&i| i >= shaded.len()) {
            continue;
        }
        stats.triangles += 1;
        let corners = [shaded[ids[0]], shaded[ids[1]], shaded[ids[2]]];
        let mut poly = [corners[0]; 9];
        let sides = clip(&corners, nv, &mut poly);
        for k in 1..sides.saturating_sub(1) {
            if let Some(tri) = setup(&[poly[0], poly[k], poly[k + 1]], nv, vp, pipe, scissor) {
                tris.push(tri);
            }
        }
    }
    stats.drawn = tris.len() as u32;
    if tris.is_empty() {
        return stats;
    }
    // Bands of rows, each rasterized by one core, its triangles in the order drawn.
    let band_h = (t.h / (THREADS.load(Relaxed) * 4).max(1)).clamp(16, 128);
    let nbands = t.h.div_ceil(band_h);
    let mut bins: Vec<Vec<u32>> = vec![Vec::new(); nbands];
    for (k, tri) in tris.iter().enumerate() {
        for b in tri.bbox[1] as usize / band_h..=((tri.bbox[3] - 1) as usize / band_h).min(nbands - 1) {
            bins[b].push(k as u32);
        }
    }
    let color = Shared(t.color.as_mut_ptr());
    let light = hdr.map(Shared);
    let depth = t.depth.as_deref_mut().filter(|d| d.len() >= t.w * t.h).map(|d| Shared(d.as_mut_ptr()));
    let (w, h) = (t.w, t.h);
    run(nbands, &|b| {
        let (color, light, depth) = (&color, &light, &depth);
        let rows = ((b * band_h) as i32, ((b + 1) * band_h).min(h) as i32);
        for &k in &bins[b] {
            raster(&tris[k as usize], nv, pipe, shader, rows, w, color.0, light.as_ref().map(|l| l.0), depth.as_ref().map(|d| d.0));
        }
    });
    stats
}

/// Clip a triangle to the view volume (Sutherland and Hodgman's way, a plane at a time).
/// Returns how many corners the result has (0: nothing left), in `out`.
fn clip(tri: &[Shaded; 3], nv: usize, out: &mut [Shaded; 9]) -> usize {
    // How far inside each plane a position is (negative: outside).
    let planes: [fn(&V4) -> f32; 6] = [|p| p[3] + p[0], |p| p[3] - p[0], |p| p[3] + p[1], |p| p[3] - p[1], |p| p[2], |p| p[3] - p[2]];
    let mut n = 3;
    out[..3].copy_from_slice(tri);
    // Wholly inside (the usual case), or wholly outside one plane.
    let mut all_in = true;
    for plane in planes {
        let d = [plane(&tri[0].pos), plane(&tri[1].pos), plane(&tri[2].pos)];
        if d.iter().all(|&v| v < 0.0) {
            return 0;
        }
        all_in &= d.iter().all(|&v| v >= 0.0);
    }
    if all_in {
        return 3;
    }
    let mut buf = [tri[0]; 9];
    for plane in planes {
        if n < 3 {
            return 0;
        }
        let src = *out;
        let mut m = 0;
        for i in 0..n {
            let (a, b) = (&src[i], &src[(i + 1) % n]);
            let (da, db) = (plane(&a.pos), plane(&b.pos));
            if da >= 0.0 && m < 9 {
                buf[m] = *a;
                m += 1;
            }
            if (da >= 0.0) != (db >= 0.0) && m < 9 {
                // Where the edge crosses the plane.
                let f = da / (da - db);
                let mut v = *a;
                for k in 0..4 {
                    v.pos[k] = a.pos[k] + (b.pos[k] - a.pos[k]) * f;
                }
                for j in 0..nv {
                    for k in 0..4 {
                        v.var[j][k] = a.var[j][k] + (b.var[j][k] - a.var[j][k]) * f;
                    }
                }
                buf[m] = v;
                m += 1;
            }
            if m >= 9 {
                break;
            }
        }
        n = m;
        out[..n].copy_from_slice(&buf[..n]);
    }
    if n < 3 { 0 } else { n }
}

/// From clip space to the screen, and the triangle's set-up. None: culled, or covers nothing.
fn setup(c: &[Shaded; 3], nv: usize, vp: &Viewport, pipe: &Pipeline, scissor: [i32; 4]) -> Option<Tri> {
    let mut tri = Tri { x: [0; 3], y: [0; 3], z: [0.0; 3], inv_w: [0.0; 3], var: [[[0.0; 4]; MAX_VARYINGS]; 3], front: true, bbox: [0; 4] };
    for i in 0..3 {
        let p = c[i].pos;
        if !(p[3] > 0.0) {
            return None;
        }
        let iw = 1.0 / p[3];
        // The viewport transform (Vulkan 1.3, 26.9).
        let xs = vp.x + (p[0] * iw + 1.0) * 0.5 * vp.w;
        let ys = vp.y + (p[1] * iw + 1.0) * 0.5 * vp.h;
        tri.x[i] = libm::roundf(xs * SUB) as i32;
        tri.y[i] = libm::roundf(ys * SUB) as i32;
        tri.z[i] = vp.min_depth + p[2] * iw * (vp.max_depth - vp.min_depth);
        tri.inv_w[i] = iw;
        for j in 0..nv {
            for k in 0..4 {
                tri.var[i][j][k] = c[i].var[j][k] * iw;
            }
        }
    }
    // Twice the area, signed; Vulkan's area is minus half of it, and a positive one means
    // counter-clockwise.
    let area2 = (tri.x[1] - tri.x[0]) as i64 * (tri.y[2] - tri.y[0]) as i64 - (tri.x[2] - tri.x[0]) as i64 * (tri.y[1] - tri.y[0]) as i64;
    if area2 == 0 {
        return None;
    }
    tri.front = (area2 < 0) == pipe.front_ccw;
    match pipe.cull {
        Cull::Back if !tri.front => return None,
        Cull::Front if tri.front => return None,
        _ => {}
    }
    if area2 < 0 {
        tri.x.swap(1, 2);
        tri.y.swap(1, 2);
        tri.z.swap(1, 2);
        tri.inv_w.swap(1, 2);
        tri.var.swap(1, 2);
    }
    // The pixels whose centres can be inside.
    let (xmin, xmax) = (tri.x.iter().min().unwrap(), tri.x.iter().max().unwrap());
    let (ymin, ymax) = (tri.y.iter().min().unwrap(), tri.y.iter().max().unwrap());
    tri.bbox = [((xmin - 8) >> 4).max(scissor[0]), ((ymin - 8) >> 4).max(scissor[1]), (((xmax - 8) >> 4) + 1).min(scissor[2]), (((ymax - 8) >> 4) + 1).min(scissor[3])];
    if tri.bbox[0] >= tri.bbox[2] || tri.bbox[1] >= tri.bbox[3] {
        return None;
    }
    Some(tri)
}

/// Rasterize the part of a triangle in rows `rows.0 .. rows.1`.
#[allow(clippy::too_many_arguments)]
fn raster<S: Shader>(tri: &Tri, nv: usize, pipe: &Pipeline, shader: &S, rows: (i32, i32), width: usize, color: *mut u32, light: Option<*mut math::V3>, depth: Option<*mut f32>) {
    let (y0, y1) = (tri.bbox[1].max(rows.0), tri.bbox[3].min(rows.1));
    let (x0, x1) = (tri.bbox[0], tri.bbox[2]);
    if y0 >= y1 {
        return;
    }
    // Edge k runs from corner k+1 to corner k+2, opposite corner k. Its function grows
    // towards the inside; a centre exactly on it counts only for a top or left edge.
    let mut dx = [0i64; 3];
    let mut dy = [0i64; 3];
    let mut row = [0i64; 3];
    let (px, py) = ((x0 * 16 + 8) as i64, (y0 * 16 + 8) as i64);
    for k in 0..3 {
        let (a, b) = ((k + 1) % 3, (k + 2) % 3);
        dx[k] = (tri.x[b] - tri.x[a]) as i64;
        dy[k] = (tri.y[b] - tri.y[a]) as i64;
        let top_left = dy[k] < 0 || (dy[k] == 0 && dx[k] > 0);
        row[k] = dx[k] * (py - tri.y[a] as i64) - dy[k] * (px - tri.x[a] as i64) - if top_left { 0 } else { 1 };
    }
    let area2 = (dx[2] * (tri.y[2] - tri.y[0]) as i64 - dy[2] * (tri.x[2] - tri.x[0]) as i64) as f32;
    let inv_area = 1.0 / area2;
    let depth = if pipe.depth_test { depth } else { None };
    // For derivatives: how the three weights change a pixel across and a pixel down (the
    // same all over the triangle), and with them the varyings over w and 1/w.
    let mut slope = ([[0.0f32; 4]; MAX_VARYINGS], [[0.0f32; 4]; MAX_VARYINGS], 0.0f32, 0.0f32);
    if S::DERIVATIVES {
        let gx = [-(dy[0] * 16) as f32 * inv_area, -(dy[1] * 16) as f32 * inv_area];
        let gy = [(dx[0] * 16) as f32 * inv_area, (dx[1] * 16) as f32 * inv_area];
        let along = |g: [f32; 2], a: f32, b: f32, c: f32| g[0] * (a - c) + g[1] * (b - c);
        for j in 0..nv {
            for k in 0..4 {
                slope.0[j][k] = along(gx, tri.var[0][j][k], tri.var[1][j][k], tri.var[2][j][k]);
                slope.1[j][k] = along(gy, tri.var[0][j][k], tri.var[1][j][k], tri.var[2][j][k]);
            }
        }
        slope.2 = along(gx, tri.inv_w[0], tri.inv_w[1], tri.inv_w[2]);
        slope.3 = along(gy, tri.inv_w[0], tri.inv_w[1], tri.inv_w[2]);
    }
    for y in y0..y1 {
        let mut e = row;
        let line = y as usize * width;
        let mut inside = false;
        for x in x0..x1 {
            if (e[0] | e[1] | e[2]) >= 0 {
                inside = true;
                // Barycentric weights (the edge values without the tie-breaking step).
                let l0 = (e[0] + (dy[0] >= 0 && !(dy[0] == 0 && dx[0] > 0)) as i64) as f32 * inv_area;
                let l1 = (e[1] + (dy[1] >= 0 && !(dy[1] == 0 && dx[1] > 0)) as i64) as f32 * inv_area;
                let l2 = 1.0 - l0 - l1;
                let z = l0 * tri.z[0] + l1 * tri.z[1] + l2 * tri.z[2] + pipe.depth_bias;
                let at = line + x as usize;
                let pass = match depth {
                    Some(d) => (0.0..=1.0).contains(&z) && pipe.depth_compare.pass(z, unsafe { *d.add(at) }),
                    None => true,
                };
                if pass {
                    let iw = l0 * tri.inv_w[0] + l1 * tri.inv_w[1] + l2 * tri.inv_w[2];
                    let w = 1.0 / iw;
                    let mut var = [[0.0f32; 4]; MAX_VARYINGS];
                    for j in 0..nv {
                        for k in 0..4 {
                            var[j][k] = (l0 * tri.var[0][j][k] + l1 * tri.var[1][j][k] + l2 * tri.var[2][j][k]) * w;
                        }
                    }
                    let out = if S::DERIVATIVES {
                        // (a / w)' = (a' - a w') / w, with a and w already divided here.
                        let mut ddx = [[0.0f32; 4]; MAX_VARYINGS];
                        let mut ddy = [[0.0f32; 4]; MAX_VARYINGS];
                        for j in 0..nv {
                            for k in 0..4 {
                                ddx[j][k] = (slope.0[j][k] - var[j][k] * slope.2) * w;
                                ddy[j][k] = (slope.1[j][k] - var[j][k] * slope.3) * w;
                            }
                        }
                        shader.fragment_d(&var, &ddx, &ddy, tri.front)
                    } else {
                        shader.fragment(&var, tri.front)
                    };
                    if let Some(c) = out {
                        unsafe {
                            match light {
                                Some(l) => blend_light(pipe.blend, c, &mut *l.add(at)),
                                None => {
                                    let p = color.add(at);
                                    *p = blend(pipe.blend, c, *p);
                                }
                            }
                            if let (Some(d), true) = (depth, pipe.depth_write) {
                                *d.add(at) = z;
                            }
                        }
                    }
                }
            } else if inside {
                break; // past the triangle on this row
            }
            for k in 0..3 {
                e[k] -= dy[k] * 16;
            }
        }
        for k in 0..3 {
            row[k] += dx[k] * 16;
        }
    }
}

// ---- lines and points ---------------------------------------------------------------------

/// Where lines and points are drawn (by the calling core alone).
struct Small {
    w: usize,
    scissor: [i32; 4],
    color: *mut u32,
    hdr: Option<*mut math::V3>,
    depth: Option<*mut f32>,
}

/// A clip-space vertex on the screen: x, y in pixels, depth, 1/w, and the varyings over w.
struct OnScreen {
    x: f32,
    y: f32,
    z: f32,
    iw: f32,
    var: Varyings,
}

fn on_screen(s: &Shaded, nv: usize, vp: &Viewport) -> Option<OnScreen> {
    let w = s.pos[3];
    if !(w > 0.0) {
        return None;
    }
    let iw = 1.0 / w;
    let mut var = [[0.0f32; 4]; MAX_VARYINGS];
    for j in 0..nv {
        for k in 0..4 {
            var[j][k] = s.var[j][k] * iw;
        }
    }
    Some(OnScreen {
        x: vp.x + (s.pos[0] * iw + 1.0) * 0.5 * vp.w,
        y: vp.y + (s.pos[1] * iw + 1.0) * 0.5 * vp.h,
        z: vp.min_depth + s.pos[2] * iw * (vp.max_depth - vp.min_depth),
        iw,
        var,
    })
}

/// One pixel of a line or point: depth test, fragment stage, blending.
#[allow(clippy::too_many_arguments)]
fn fragment_at<S: Shader>(px: i32, py: i32, z: f32, var: &Varyings, pipe: &Pipeline, shader: &S, out: &mut Small) {
    if px < out.scissor[0] || py < out.scissor[1] || px >= out.scissor[2] || py >= out.scissor[3] {
        return;
    }
    let at = py as usize * out.w + px as usize;
    let z = z + pipe.depth_bias;
    let depth = if pipe.depth_test { out.depth } else { None };
    if let Some(d) = depth {
        if !(0.0..=1.0).contains(&z) || !pipe.depth_compare.pass(z, unsafe { *d.add(at) }) {
            return;
        }
    }
    if let Some(c) = shader.fragment(var, true) {
        unsafe {
            match out.hdr {
                Some(l) => blend_light(pipe.blend, c, &mut *l.add(at)),
                None => {
                    let p = out.color.add(at);
                    *p = blend(pipe.blend, c, *p);
                }
            }
            if let (Some(d), true) = (depth, pipe.depth_write) {
                *d.add(at) = z;
            }
        }
    }
}

/// A line: clipped to the view volume (as a parameter range along it), then a pixel per
/// column or row. True if any of it was left after clipping.
#[allow(clippy::too_many_arguments)]
fn line<S: Shader>(a: &Shaded, b: &Shaded, nv: usize, vp: &Viewport, pipe: &Pipeline, shader: &S, out: &mut Small) -> bool {
    let planes: [fn(&V4) -> f32; 6] = [|p| p[3] + p[0], |p| p[3] - p[0], |p| p[3] + p[1], |p| p[3] - p[1], |p| p[2], |p| p[3] - p[2]];
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for plane in planes {
        let (da, db) = (plane(&a.pos), plane(&b.pos));
        if da < 0.0 && db < 0.0 {
            return false;
        }
        if da < 0.0 {
            t0 = t0.max(da / (da - db));
        } else if db < 0.0 {
            t1 = t1.min(da / (da - db));
        }
    }
    if t0 > t1 {
        return false;
    }
    let at = |t: f32| {
        let mut s = *a;
        for k in 0..4 {
            s.pos[k] = a.pos[k] + (b.pos[k] - a.pos[k]) * t;
        }
        for j in 0..nv {
            for k in 0..4 {
                s.var[j][k] = a.var[j][k] + (b.var[j][k] - a.var[j][k]) * t;
            }
        }
        s
    };
    let (Some(p), Some(q)) = (on_screen(&at(t0), nv, vp), on_screen(&at(t1), nv, vp)) else { return false };
    let (dx, dy) = (q.x - p.x, q.y - p.y);
    if dx == 0.0 && dy == 0.0 {
        return true;
    }
    // Along the longer direction: the pixel centres from the start (included) to the end
    // (left out).
    let x_major = libm::fabsf(dx) >= libm::fabsf(dy);
    let (pa, pb, qa, qb) = if x_major { (p.x, q.x, p.y, q.y) } else { (p.y, q.y, p.x, q.x) };
    let (i0, i1) = if pb > pa { (libm::ceilf(pa - 0.5) as i32, libm::ceilf(pb - 0.5) as i32) } else { (libm::floorf(pb - 0.5) as i32 + 1, libm::floorf(pa - 0.5) as i32 + 1) };
    let width = (libm::roundf(pipe.line_width) as i32).max(1);
    let limit = if x_major { (out.scissor[0] - 1, out.scissor[2] + 1) } else { (out.scissor[1] - 1, out.scissor[3] + 1) };
    for i in i0.max(limit.0)..i1.min(limit.1) {
        let t = (i as f32 + 0.5 - pa) / (pb - pa);
        let centre = libm::floorf(qa + t * (qb - qa)) as i32;
        let z = p.z + t * (q.z - p.z);
        let iw = p.iw + t * (q.iw - p.iw);
        let mut var = [[0.0f32; 4]; MAX_VARYINGS];
        for j in 0..nv {
            for k in 0..4 {
                var[j][k] = (p.var[j][k] + t * (q.var[j][k] - p.var[j][k])) / iw;
            }
        }
        for w in 0..width {
            let j = centre - (width - 1) / 2 + w;
            let (px, py) = if x_major { (i, j) } else { (j, i) };
            fragment_at(px, py, z, &var, pipe, shader, out);
        }
    }
    true
}

/// A point: a square of `point_size` pixels round it, if it's inside the view volume.
fn point<S: Shader>(s: &Shaded, nv: usize, vp: &Viewport, pipe: &Pipeline, shader: &S, out: &mut Small) -> bool {
    let p = s.pos;
    if !(p[3] > 0.0) || p[0] < -p[3] || p[0] > p[3] || p[1] < -p[3] || p[1] > p[3] || p[2] < 0.0 || p[2] > p[3] {
        return false;
    }
    let Some(q) = on_screen(s, nv, vp) else { return false };
    let half = pipe.point_size.max(1.0) / 2.0;
    let mut var = [[0.0f32; 4]; MAX_VARYINGS];
    for j in 0..nv {
        for k in 0..4 {
            var[j][k] = q.var[j][k] / q.iw;
        }
    }
    let (x0, x1) = (libm::ceilf(q.x - half - 0.5) as i32, libm::ceilf(q.x + half - 0.5) as i32);
    let (y0, y1) = (libm::ceilf(q.y - half - 0.5) as i32, libm::ceilf(q.y + half - 0.5) as i32);
    for py in y0..y1 {
        for px in x0..x1 {
            fragment_at(px, py, q.z, &var, pipe, shader, out);
        }
    }
    true
}

fn blend(mode: Blend, c: V4, old: u32) -> u32 {
    let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    let from = |shift: u32| ((old >> shift) & 255) as f32 / 255.0;
    let (r, g, b) = match mode {
        Blend::Opaque => (c[0], c[1], c[2]),
        Blend::Alpha => {
            let a = c[3].clamp(0.0, 1.0);
            (c[0] * a + from(16) * (1.0 - a), c[1] * a + from(8) * (1.0 - a), c[2] * a + from(0) * (1.0 - a))
        }
        Blend::Add => (c[0] + from(16), c[1] + from(8), c[2] + from(0)),
    };
    0xFF00_0000 | to8(r) << 16 | to8(g) << 8 | to8(b)
}

/// The same for a floating-point attachment: nothing is clamped.
fn blend_light(mode: Blend, c: V4, old: &mut math::V3) {
    *old = match mode {
        Blend::Opaque => [c[0], c[1], c[2]],
        Blend::Alpha => {
            let a = c[3].clamp(0.0, 1.0);
            [c[0] * a + old[0] * (1.0 - a), c[1] * a + old[1] * (1.0 - a), c[2] * a + old[2] * (1.0 - a)]
        }
        Blend::Add => [c[0] + old[0], c[1] + old[1], c[2] + old[2]],
    };
}

// ---- a shader for lit, solid things ------------------------------------------------------

/// One light far away, a little light from everywhere, a highlight: the usual way to show
/// a solid thing. Varyings: 0 the normal, 1 the place (both in the world), 2 the texture
/// coordinates.
pub struct Lit<'a> {
    /// Model to clip space, model to world, and for normals the inverse transpose of the
    /// model's turning and stretching (the same as `model` when it only turns and resizes
    /// evenly).
    pub mvp: math::Mat4,
    pub model: math::Mat4,
    pub normals: math::Mat4,
    /// Towards the light, and where the eye is, in the world.
    pub light: math::V3,
    pub eye: math::V3,
    pub colour: math::V3,
    pub texture: Option<(&'a Texture, Sampler)>,
    /// The share of light that comes from everywhere (0 to 1).
    pub ambient: f32,
    /// How strong the highlight is (0: none).
    pub shine: f32,
}

impl Shader for Lit<'_> {
    type Vertex = mesh::Vertex;
    const VARYINGS: usize = 3;

    fn vertex(&self, v: &mesh::Vertex, out: &mut Varyings) -> V4 {
        let n = self.normals.direction(v.normal);
        let p = self.model.point(v.pos);
        out[0] = [n[0], n[1], n[2], 0.0];
        out[1] = [p[0], p[1], p[2], 1.0];
        out[2] = [v.uv[0], v.uv[1], 0.0, 0.0];
        self.mvp.transform([v.pos[0], v.pos[1], v.pos[2], 1.0])
    }

    fn fragment(&self, var: &Varyings, front: bool) -> Option<V4> {
        let mut n = math::normalize([var[0][0], var[0][1], var[0][2]]);
        if !front {
            n = math::scale(n, -1.0);
        }
        let diffuse = math::dot(n, self.light).max(0.0);
        let mut c = self.colour;
        if let Some((t, s)) = self.texture {
            let x = t.sample(s, var[2][0], var[2][1]);
            c = [c[0] * x[0], c[1] * x[1], c[2] * x[2]];
        }
        let lit = self.ambient + (1.0 - self.ambient) * diffuse;
        let mut shine = 0.0;
        if self.shine > 0.0 && diffuse > 0.0 {
            // Blinn's highlight, the 32nd power by squaring.
            let view = math::normalize(math::sub(self.eye, [var[1][0], var[1][1], var[1][2]]));
            let h = math::normalize(math::add(view, self.light));
            let mut s = math::dot(n, h).max(0.0);
            for _ in 0..5 {
                s *= s;
            }
            shine = s * self.shine;
        }
        Some([c[0] * lit + shine, c[1] * lit + shine, c[2] * lit + shine, 1.0])
    }
}

// ---- the physically based shader ----------------------------------------------------------

/// The rasterizer's shader for `pbr` materials: the same surface model and the same sky as
/// the path tracer's, lit directly by the sun and by the dome (the dome's light gathered
/// roughly: `Sky::ambient` for the matt layer, the sky where a mirror would show it,
/// blurred by roughness, for the shine). With `shadows`, each pixel asks the scene's
/// acceleration structure whether the sun is hidden from it: a ray query from the fragment
/// stage (VK_KHR_ray_query), the way games mix the two ways of drawing. It gives light,
/// not screen colour: draw into a `Target` with `hdr` and develop that, or give it
/// `develop` to do so itself, pixel by pixel.
/// Varyings: 0 the normal, 1 the place (both in the world), 2 the texture coordinates.
pub struct Pbr<'a> {
    pub mvp: math::Mat4,
    pub model: math::Mat4,
    pub normals: math::Mat4,
    pub eye: math::V3,
    pub material: pbr::Material,
    pub sky: pbr::Sky,
    /// Multiplies the base colour; sampled by how fast it changes across the screen.
    pub texture: Option<(&'a Texture, Sampler)>,
    pub shadows: Option<&'a rt::Tlas>,
    pub develop: Option<&'a post::Develop>,
}

impl Shader for Pbr<'_> {
    type Vertex = mesh::Vertex;
    const VARYINGS: usize = 3;
    const DERIVATIVES: bool = true;

    fn vertex(&self, v: &mesh::Vertex, out: &mut Varyings) -> V4 {
        let n = self.normals.direction(v.normal);
        let p = self.model.point(v.pos);
        out[0] = [n[0], n[1], n[2], 0.0];
        out[1] = [p[0], p[1], p[2], 1.0];
        out[2] = [v.uv[0], v.uv[1], 0.0, 0.0];
        self.mvp.transform([v.pos[0], v.pos[1], v.pos[2], 1.0])
    }

    fn fragment(&self, var: &Varyings, front: bool) -> Option<V4> {
        self.fragment_d(var, &[[0.0; 4]; MAX_VARYINGS], &[[0.0; 4]; MAX_VARYINGS], front)
    }

    fn fragment_d(&self, var: &Varyings, dx: &Varyings, dy: &Varyings, front: bool) -> Option<V4> {
        let mut n = math::normalize([var[0][0], var[0][1], var[0][2]]);
        if !front {
            n = math::scale(n, -1.0);
        }
        let p = [var[1][0], var[1][1], var[1][2]];
        let v = math::normalize(math::sub(self.eye, p));
        let mut m = self.material;
        if let Some((t, s)) = self.texture {
            let x = t.sample_grad(s, var[2][0], var[2][1], [dx[2][0], dx[2][1]], [dy[2][0], dy[2][1]]);
            m.base = pbr::mul(m.base, [pbr::srgb_to_linear(x[0]), pbr::srgb_to_linear(x[1]), pbr::srgb_to_linear(x[2])]);
        }
        let sky = &self.sky;
        let mut c = m.emission;
        // The sun, unless something stands between.
        let nl = math::dot(n, sky.sun);
        if nl > 0.0 {
            let hidden = self.shadows.is_some_and(|t| {
                let k = 1e-3 * (1.0 + p[0].abs().max(p[1].abs()).max(p[2].abs()));
                t.occluded(&rt::Ray { origin: math::add(p, math::scale(n, k)), dir: sky.sun, tmin: 0.0, tmax: f32::MAX }, 0xFF)
            });
            if !hidden {
                c = math::add(c, pbr::mul(pbr::mul(sky.sun_light, pbr::brdf(&m, n, v, sky.sun, true)), [nl; 3]));
            }
        }
        // The dome: on the matt layer from all over, on the shine from where a mirror
        // would show (towards the average as the surface gets rougher).
        let f = pbr::fresnel(m.f0(), math::dot(n, v).max(0.0));
        let all = sky.ambient(n);
        let seen = sky.dome(pbr::reflect(v, n));
        let r = m.roughness.clamp(0.0, 1.0);
        let matt = (1.0 - m.metallic) * (1.0 - m.transmission);
        for k in 0..3 {
            let shine = seen[k] + (all[k] - seen[k]) * r;
            c[k] += (1.0 - f[k]) * m.base[k] * matt * all[k] + f[k] * shine * (1.0 - 0.5 * r);
        }
        Some(match self.develop {
            Some(d) => {
                let px = d.pixel(c);
                [((px >> 16) & 255) as f32 / 255.0, ((px >> 8) & 255) as f32 / 255.0, (px & 255) as f32 / 255.0, 1.0]
            }
            None => [c[0], c[1], c[2], 1.0],
        })
    }
}
