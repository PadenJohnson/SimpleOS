//! The graphics chip's render engine on Intel Ivy Bridge: textured, scaled, blended
//! rectangles (what a compositor is made of) and depth-tested, textured triangles (3D).
//!
//! The render engine runs the chip's 3D pipeline. Solon gives it, for each job, the whole
//! state the way the X driver's "UXA" composite code does for this chip (xf86-video-intel's
//! src/uxa/i965_render.c and i965_3d.c, MIT licence): every stage but the pixel shader
//! bypassed (the corners come already in screen coordinates), the pixel shader one of that
//! driver's small pre-assembled programs (below), the picture and its samplers, how to blend,
//! and for 3D a depth buffer.
//!
//! - `rects`: rectangles of one picture drawn into another, at any scale (nearest or
//!   bilinear), copied or laid over by their transparency. The desktop goes on the screen
//!   this way when it's shown at another size than it's drawn at.
//! - `triangles`: corners with a depth and picture coordinates divided through by their
//!   distance (so the picture is right in perspective), optionally times a brightness looked
//!   up in a second picture (the light worked out at the corners): hidden surfaces by the
//!   depth buffer.
//!
//! Tried at start-up, like the other engines: a copy that must be exact, a blend and an
//! enlargement that must be right to a step or two of 255, triangles whose picture, depth
//! order and brightness must be as worked out by hand. Only what passes is used (`ready_2d`,
//! `ready_3d`); a job that doesn't finish stops the engine (`intelgt`).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use spin::Mutex;

use crate::intelgt::{self, Mem, MI_BATCH_BUFFER_END, MI_NOOP};

// The pixel shader programs: machine code for the chip's execution units, as assembled for
// Ivy Bridge in xf86-video-intel (src/render_program/exa_wm_*.g7b, and exa_wm_noca.g6b):
//
// Copyright © 2010 Intel Corporation
//
// Permission is hereby granted, free of charge, to any person obtaining a copy of this
// software and associated documentation files (the "Software"), to deal in the Software
// without restriction, including without limitation the rights to use, copy, modify, merge,
// publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons
// to whom the Software is furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice (including the next paragraph) shall
// be included in all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED,
// INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR
// PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE
// FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
// OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
// DEALINGS IN THE SOFTWARE.
//
// Each piece does one step: where in the picture a pixel looks (plain, or divided through
// for perspective), fetching the colour there, the same for a second picture ("mask"),
// multiplying the colour by the mask's opacity, writing the result.
#[rustfmt::skip]
mod kernels {
    pub const SRC_AFFINE: [[u32; 4]; 4] = [
        [0x0060005a, 0x284077bd, 0x000000c0, 0x008d0040],
        [0x0060005a, 0x286077bd, 0x000000c0, 0x008d0080],
        [0x0060005a, 0x288077bd, 0x000000d0, 0x008d0040],
        [0x0060005a, 0x28a077bd, 0x000000d0, 0x008d0080],
    ];
    pub const SRC_PROJECTIVE: [[u32; 4]; 12] = [
        [0x0060005a, 0x23c077bd, 0x000000e0, 0x008d0040],
        [0x0060005a, 0x23e077bd, 0x000000e0, 0x008d0080],
        [0x01600038, 0x218003bd, 0x008d03c0, 0x00000000],
        [0x01600038, 0x21a003bd, 0x008d03e0, 0x00000000],
        [0x0060005a, 0x23c077bd, 0x000000c0, 0x008d0040],
        [0x0060005a, 0x23e077bd, 0x000000c0, 0x008d0080],
        [0x00600041, 0x284077bd, 0x008d03c0, 0x008d0180],
        [0x00600041, 0x286077bd, 0x008d03e0, 0x008d01a0],
        [0x0060005a, 0x23c077bd, 0x000000d0, 0x008d0040],
        [0x0060005a, 0x23e077bd, 0x000000d0, 0x008d0080],
        [0x00600041, 0x288077bd, 0x008d03c0, 0x008d0180],
        [0x00600041, 0x28a077bd, 0x008d03e0, 0x008d01a0],
    ];
    pub const SRC_SAMPLE_ARGB: [[u32; 4]; 3] = [
        [0x00000201, 0x20080061, 0x00000000, 0x00000000],
        [0x00600001, 0x28200021, 0x008d0000, 0x00000000],
        [0x02800031, 0x21c01ca9, 0x00000820, 0x0a8c0001],
    ];
    #[allow(dead_code)]
    pub const MASK_AFFINE: [[u32; 4]; 4] = [
        [0x0060005a, 0x290077bd, 0x00000100, 0x008d0040],
        [0x0060005a, 0x292077bd, 0x00000100, 0x008d0080],
        [0x0060005a, 0x294077bd, 0x00000110, 0x008d0040],
        [0x0060005a, 0x296077bd, 0x00000110, 0x008d0080],
    ];
    pub const MASK_PROJECTIVE: [[u32; 4]; 12] = [
        [0x0060005a, 0x23c077bd, 0x00000120, 0x008d0040],
        [0x0060005a, 0x23e077bd, 0x00000120, 0x008d0080],
        [0x01600038, 0x218003bd, 0x008d03c0, 0x00000000],
        [0x01600038, 0x21a003bd, 0x008d03e0, 0x00000000],
        [0x0060005a, 0x23c077bd, 0x00000100, 0x008d0040],
        [0x0060005a, 0x23e077bd, 0x00000100, 0x008d0080],
        [0x00600041, 0x290077bd, 0x008d03c0, 0x008d0180],
        [0x00600041, 0x292077bd, 0x008d03e0, 0x008d01a0],
        [0x0060005a, 0x23c077bd, 0x00000110, 0x008d0040],
        [0x0060005a, 0x23e077bd, 0x00000110, 0x008d0080],
        [0x00600041, 0x294077bd, 0x008d03c0, 0x008d0180],
        [0x00600041, 0x296077bd, 0x008d03e0, 0x008d01a0],
    ];
    pub const MASK_SAMPLE_A: [[u32; 4]; 3] = [
        [0x00000201, 0x20080061, 0x00000000, 0x00007000],
        [0x00600001, 0x28e00021, 0x008d0000, 0x00000000],
        [0x02800031, 0x23801ca9, 0x000008e0, 0x0a2c0102],
    ];
    pub const NOCA: [[u32; 4]; 4] = [
        [0x00800041, 0x21c077bd, 0x008d01c0, 0x008d0380],
        [0x00800041, 0x220077bd, 0x008d0200, 0x008d0380],
        [0x00800041, 0x224077bd, 0x008d0240, 0x008d0380],
        [0x00800041, 0x228077bd, 0x008d0280, 0x008d0380],
    ];
    pub const WRITE: [[u32; 4]; 17] = [
        [0x00600001, 0x284003bd, 0x008d01c0, 0x00000000],
        [0x00600001, 0x286003bd, 0x008d01e0, 0x00000000],
        [0x00600001, 0x288003bd, 0x008d0200, 0x00000000],
        [0x00600001, 0x28a003bd, 0x008d0220, 0x00000000],
        [0x00600001, 0x28c003bd, 0x008d0240, 0x00000000],
        [0x00600001, 0x28e003bd, 0x008d0260, 0x00000000],
        [0x00600001, 0x290003bd, 0x008d0280, 0x00000000],
        [0x00600001, 0x292003bd, 0x008d02a0, 0x00000000],
        [0x05800031, 0x24001ca8, 0x00000840, 0x90031000],
        [0x0000007e, 0x00000000, 0x00000000, 0x00000000],
        [0x0000007e, 0x00000000, 0x00000000, 0x00000000],
        [0x0000007e, 0x00000000, 0x00000000, 0x00000000],
        [0x0000007e, 0x00000000, 0x00000000, 0x00000000],
        [0x0000007e, 0x00000000, 0x00000000, 0x00000000],
        [0x0000007e, 0x00000000, 0x00000000, 0x00000000],
        [0x0000007e, 0x00000000, 0x00000000, 0x00000000],
        [0x0000007e, 0x00000000, 0x00000000, 0x00000000],
    ];
}
use kernels::*;

const fn op(pipeline: u32, opcode: u32, sub: u32) -> u32 {
    3 << 29 | pipeline << 27 | opcode << 24 | sub << 16
}
const PIPELINE_SELECT: u32 = op(1, 1, 4);
const STATE_BASE_ADDRESS: u32 = op(0, 1, 1);
const STATE_SIP: u32 = op(0, 1, 2);
const PIPE_CONTROL: u32 = op(3, 2, 0);
const VERTEX_BUFFERS: u32 = op(3, 0, 8);
const INDEX_BUFFER: u32 = op(3, 0, 0x0A);
const VERTEX_ELEMENTS: u32 = op(3, 0, 9);
const DRAWING_RECTANGLE: u32 = op(3, 1, 0);
const PRIMITIVE: u32 = op(3, 3, 0);
const MULTISAMPLE: u32 = op(3, 1, 0x0D);
const SAMPLE_MASK: u32 = op(3, 0, 0x18);
const CC_STATE_POINTERS: u32 = op(3, 0, 0x0E);
const VS: u32 = op(3, 0, 0x10);
const GS: u32 = op(3, 0, 0x11);
const CLIP: u32 = op(3, 0, 0x12);
const SF: u32 = op(3, 0, 0x13);
const WM: u32 = op(3, 0, 0x14);
const CONSTANT_VS: u32 = op(3, 0, 0x15);
const CONSTANT_GS: u32 = op(3, 0, 0x16);
const CONSTANT_PS: u32 = op(3, 0, 0x17);
const CLEAR_PARAMS: u32 = op(3, 0, 0x04);
const DEPTH_BUFFER: u32 = op(3, 0, 0x05);
const STENCIL_BUFFER: u32 = op(3, 0, 0x06);
const HIER_DEPTH_BUFFER: u32 = op(3, 0, 0x07);
const CONSTANT_HS: u32 = op(3, 0, 0x19);
const CONSTANT_DS: u32 = op(3, 0, 0x1A);
const HS: u32 = op(3, 0, 0x1B);
const TE: u32 = op(3, 0, 0x1C);
const DS: u32 = op(3, 0, 0x1D);
const STREAMOUT: u32 = op(3, 0, 0x1E);
const SBE: u32 = op(3, 0, 0x1F);
const PS: u32 = op(3, 0, 0x20);
const VIEWPORT_POINTERS_SF_CL: u32 = op(3, 0, 0x21);
const VIEWPORT_POINTERS_CC: u32 = op(3, 0, 0x23);
const BLEND_STATE_POINTERS: u32 = op(3, 0, 0x24);
const DEPTH_STENCIL_STATE_POINTERS: u32 = op(3, 0, 0x25);
const BINDING_TABLE_POINTERS_HS: u32 = op(3, 0, 0x27);
const BINDING_TABLE_POINTERS_DS: u32 = op(3, 0, 0x28);
const BINDING_TABLE_POINTERS_GS: u32 = op(3, 0, 0x29);
const BINDING_TABLE_POINTERS_PS: u32 = op(3, 0, 0x2A);
const SAMPLER_STATE_POINTERS_PS: u32 = op(3, 0, 0x2F);
const URB_VS: u32 = op(3, 0, 0x30);
const URB_HS: u32 = op(3, 0, 0x31);
const URB_DS: u32 = op(3, 0, 0x32);
const URB_GS: u32 = op(3, 0, 0x33);
const PUSH_CONSTANT_ALLOC_PS: u32 = op(3, 1, 0x16);

/// Pixel formats (the chip's surface format numbers).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Format {
    /// 0xAARRGGBB with the opacity used.
    Bgra = 0x0C0,
    /// 0x00RRGGBB (opaque).
    Bgrx = 0x0E9,
    /// One byte of opacity a pixel.
    A8 = 0x144,
}
const R32G32_FLOAT: u32 = 0x085;
const R32G32B32_FLOAT: u32 = 0x040;

/// A picture in the engines' memory: where, its size and bytes a row.
#[derive(Clone, Copy, Debug)]
pub struct Surf {
    pub gtt: u32,
    pub w: u32,
    pub h: u32,
    pub pitch: u32,
    pub format: Format,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Blend {
    /// The source replaces what's there.
    Copy,
    /// Laid over by the source's opacity.
    Over,
    /// Added to what's there.
    Add,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Filter {
    Nearest,
    Linear,
    /// Bilinear, the picture repeating beyond its edges.
    LinearRepeat,
}

/// A depth buffer (32-bit float, in the chip's own tiled layout, which it insists on).
pub struct Depth {
    mem: Mem,
    pub w: u32,
    pub h: u32,
    pitch: u32,
}

impl Depth {
    pub fn new(w: u32, h: u32) -> Option<Depth> {
        let pitch = (w * 4).next_multiple_of(128);
        let rows = h.next_multiple_of(32);
        Some(Depth { mem: Mem::new((pitch * rows) as usize)?, w, h, pitch })
    }
    /// Everything as far away as can be (every pixel the same, so the layout doesn't matter).
    pub fn clear(&mut self) {
        self.mem.words_mut().fill(1.0f32.to_bits());
    }
}

/// How a `triangles` job uses the depth buffer.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum DepthUse {
    /// Nearer than what's there is drawn and remembered.
    Less,
    /// Only where exactly what's there is (a second pass over the same triangles), nothing
    /// remembered.
    Equal,
}

/// The buffers one job in flight uses.
struct Set {
    state: Mem,
    batch: Mem,
    verts: Mem,
    indices: Mem,
    job: Option<u32>,
}

struct Render {
    _programs: Mem,
    /// The programs' addresses: plain coordinates; perspective; perspective times a mask.
    affine: u32,
    projective: u32,
    lit: u32,
    sets: Vec<Set>,
    which: usize,
}

static RENDER: Mutex<Option<Render>> = Mutex::new(None);
static READY_2D: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static READY_3D: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Rectangles (copied, scaled, blended) passed their test and the engine is working.
pub fn ready_2d() -> bool {
    READY_2D.load(core::sync::atomic::Ordering::Relaxed) && intelgt::render_working()
}

/// Triangles with depth passed theirs too.
pub fn ready_3d() -> bool {
    READY_3D.load(core::sync::atomic::Ordering::Relaxed) && intelgt::render_working()
}

/// State objects written one after another into a set's state memory (each at a 64-byte
/// boundary): the address of each.
struct States<'a> {
    mem: &'a mut Mem,
    used: usize,
}

impl States<'_> {
    fn put(&mut self, words: &[u32]) -> u32 {
        let at = self.used.next_multiple_of(64);
        self.mem.words_mut()[at / 4..at / 4 + words.len()].copy_from_slice(words);
        self.used = at + words.len() * 4;
        self.mem.gtt() + at as u32
    }
    /// A surface's state (render target or picture): 8 words.
    fn surface(&mut self, s: &Surf) -> u32 {
        self.put(&[1 << 29 | (s.format as u32) << 18, s.gtt, (s.h - 1) << 16 | (s.w - 1), s.pitch - 1, 0, 0, 0, 0])
    }
}

/// What one draw needs said about it.
struct Draw<'a> {
    dst: &'a Surf,
    depth: Option<(&'a Depth, DepthUse)>,
    src: &'a Surf,
    mask: Option<&'a Surf>,
    filter: Filter,
    blend: Blend,
    /// Floats a corner, corners, and whether they're triangles (else rectangles, three
    /// corners each).
    stride: u32,
    count: u32,
    triangles: bool,
}

impl Render {
    fn new() -> Option<Render> {
        // The programs, each at a 64-byte boundary.
        let mut programs = Mem::new(4096)?;
        let mut used = 0usize;
        let mut add = |parts: &[&[[u32; 4]]]| -> u32 {
            let at = used.next_multiple_of(64);
            let mut k = at / 4;
            for p in parts {
                for ins in p.iter() {
                    programs.words_mut()[k..k + 4].copy_from_slice(ins);
                    k += 4;
                }
            }
            used = k * 4;
            at as u32
        };
        let affine = add(&[&SRC_AFFINE, &SRC_SAMPLE_ARGB, &WRITE]);
        let projective = add(&[&SRC_PROJECTIVE, &SRC_SAMPLE_ARGB, &WRITE]);
        let lit = add(&[&SRC_PROJECTIVE, &SRC_SAMPLE_ARGB, &MASK_PROJECTIVE, &MASK_SAMPLE_A, &NOCA, &WRITE]);
        let base = programs.gtt();
        let mut sets = Vec::new();
        for _ in 0..2 {
            sets.push(Set { state: Mem::new(8192)?, batch: Mem::new(8192)?, verts: Mem::new(64 * 1024)?, indices: Mem::new(64 * 1024)?, job: None });
        }
        Some(Render { _programs: programs, affine: base + affine, projective: base + projective, lit: base + lit, sets, which: 0 })
    }

    /// One draw as a job: the states, the corners and the commands written into the next set
    /// of buffers (its last job waited for first), and run.
    fn draw(&mut self, d: &Draw, corners: &[f32], indices: Option<&[u32]>) -> Option<u32> {
        let k = self.which;
        self.which ^= 1;
        if let Some(j) = self.sets[k].job.take() {
            if !intelgt::render_wait(j, 1000, "drawing") {
                return None;
            }
        }
        let bytes = corners.len() * 4;
        if bytes > self.sets[k].verts.len() {
            self.sets[k].verts = Mem::new(bytes.next_power_of_two())?;
        }
        let set = &mut self.sets[k];
        for (w, f) in set.verts.words_mut().iter_mut().zip(corners) {
            *w = f.to_bits();
        }
        let verts = set.verts.gtt();
        // Corners named by number (each used by several triangles), if so.
        if let Some(ix) = indices {
            if ix.len() * 4 > set.indices.len() {
                set.indices = Mem::new((ix.len() * 4).next_power_of_two())?;
            }
            set.indices.words_mut()[..ix.len()].copy_from_slice(ix);
        }
        let index_at = set.indices.gtt();
        let surface_base = set.state.gtt();
        let mut st = States { mem: &mut set.state, used: 0 };
        // The binding table first (at the surface base), then what it points at: where to
        // draw, the picture, the mask.
        st.used = 64;
        let dst = st.surface(d.dst) - surface_base;
        let src = st.surface(d.src) - surface_base;
        let mask = d.mask.map(|m| st.surface(m) - surface_base).unwrap_or(0);
        st.mem.words_mut()[..3].copy_from_slice(&[dst, src, mask]);
        // Samplers (the picture's, then the mask's: always bilinear, clamped), their border
        // colour (unused: nothing samples past an edge unclamped).
        let border = st.put(&[0; 16]);
        let (f, wrap) = match d.filter {
            Filter::Nearest => (0, 2),
            Filter::Linear => (1, 2),
            Filter::LinearRepeat => (1, 0),
        };
        let sampler = |f: u32, wrap: u32| [1 << 29 | 1 << 28 | f << 17 | f << 14, 0, border, wrap << 6 | wrap << 3 | wrap];
        let s0 = sampler(f, wrap);
        let s1 = sampler(1, 2);
        let samplers = st.put(&[s0[0], s0[1], s0[2], s0[3], s1[0], s1[1], s1[2], s1[3]]);
        // Blending: off, by the source's opacity, or added.
        let blend = st.put(&[
            match d.blend {
                Blend::Copy => 0,
                Blend::Over => 1 << 31 | 3 << 5 | 0x13 | 3 << 20 | 0x13 << 15,
                Blend::Add => 1 << 31 | 1 << 5 | 1 | 1 << 20 | 1 << 15,
            },
            3,
        ]);
        let cc = st.put(&[0, 0, 1.0f32.to_bits(), 0.0f32.to_bits(), 1.0f32.to_bits(), 1.0f32.to_bits()]);
        // Depth: tested (and written) or not at all.
        let ds = st.put(&[
            0,
            0,
            match d.depth {
                Some((_, DepthUse::Less)) => 1 << 31 | 2 << 27 | 1 << 26,
                Some((_, DepthUse::Equal)) => 1 << 31 | 3 << 27,
                None => 0,
            },
        ]);
        let viewport = match d.depth {
            Some(_) => st.put(&[0.0f32.to_bits(), 1.0f32.to_bits()]),
            None => st.put(&[(-1.0e35f32).to_bits(), 1.0e35f32.to_bits()]),
        };
        let has_mask = d.mask.is_some();
        let program = match (d.triangles, has_mask) {
            (false, _) => self.affine,
            (true, false) => self.projective,
            (true, true) => self.lit,
        };
        let mut c: Vec<u32> = Vec::with_capacity(160);
        // What never changes: the 3D pipeline, one sample a pixel.
        c.extend_from_slice(&[PIPE_CONTROL | (4 - 2), 1 << 12 | 1 << 11 | 1, 0, 0]);
        c.push(PIPELINE_SELECT);
        c.extend_from_slice(&[MULTISAMPLE | (4 - 2), 0, 0, 0]);
        c.extend_from_slice(&[SAMPLE_MASK, 1]);
        c.extend_from_slice(&[STATE_SIP, 0]);
        // Where states are: addresses as they are, but for the surfaces (from this set's).
        c.extend_from_slice(&[STATE_BASE_ADDRESS | (10 - 2), 1, surface_base | 1, 1, 1, 1, 1, 1, 1, 1]);
        c.extend_from_slice(&[VIEWPORT_POINTERS_CC, viewport, VIEWPORT_POINTERS_SF_CL, 0]);
        // The buffer between the stages: 8 KiB of constants for the pixel shader (unused),
        // then 32 entries for corners.
        c.extend_from_slice(&[PUSH_CONSTANT_ALLOC_PS, 8]);
        c.extend_from_slice(&[URB_VS, 32 | (2 - 1) << 16 | 1 << 25, URB_GS, 1 << 25, URB_HS, 2 << 25, URB_DS, 2 << 25]);
        // The stages not used: geometry, hull, tessellation, domain, stream output.
        c.extend_from_slice(&[CONSTANT_GS | (7 - 2), 0, 0, 0, 0, 0, 0]);
        c.extend_from_slice(&[GS | (7 - 2), 0, 0, 0, 0, 0, 0]);
        c.extend_from_slice(&[BINDING_TABLE_POINTERS_GS, 0]);
        c.extend_from_slice(&[CONSTANT_HS | (7 - 2), 0, 0, 0, 0, 0, 0]);
        c.extend_from_slice(&[HS | (7 - 2), 0, 0, 0, 0, 0, 0]);
        c.extend_from_slice(&[BINDING_TABLE_POINTERS_HS, 0]);
        c.extend_from_slice(&[TE | (4 - 2), 0, 0, 0]);
        c.extend_from_slice(&[CONSTANT_DS | (7 - 2), 0, 0, 0, 0, 0, 0]);
        c.extend_from_slice(&[DS | (6 - 2), 0, 0, 0, 0, 0]);
        c.extend_from_slice(&[BINDING_TABLE_POINTERS_DS, 0]);
        c.extend_from_slice(&[STREAMOUT | (3 - 2), 0, 0]);
        // The depth buffer (32-bit float; written only by the pass that remembers).
        match d.depth {
            Some((z, how)) => {
                c.extend_from_slice(&[DEPTH_BUFFER | (7 - 2), 1 << 29 | ((how == DepthUse::Less) as u32) << 28 | 1 << 18 | (z.pitch - 1), z.mem.gtt(), (z.h - 1) << 18 | (z.w - 1) << 4, 0, 0, 0]);
                c.extend_from_slice(&[STENCIL_BUFFER | (3 - 2), 0, 0]);
                c.extend_from_slice(&[HIER_DEPTH_BUFFER | (3 - 2), 0, 0]);
                c.extend_from_slice(&[CLEAR_PARAMS | (3 - 2), 0, 0]);
            }
            None => {
                c.extend_from_slice(&[DEPTH_BUFFER | (7 - 2), 7 << 29 | 1 << 18, 0, 0, 0, 0, 0]);
                c.extend_from_slice(&[CLEAR_PARAMS | (3 - 2), 0, 0]);
            }
        }
        // No constants; no vertex shader (the corners pass as they are); no clipping.
        c.extend_from_slice(&[CONSTANT_PS | (7 - 2), 0, 0, 0, 0, 0, 0]);
        c.extend_from_slice(&[CONSTANT_VS | (7 - 2), 0, 0, 0, 0, 0, 0]);
        c.extend_from_slice(&[VS | (6 - 2), 0, 0, 0, 0, 0]);
        c.extend_from_slice(&[CLIP | (4 - 2), 0, 0, 0]);
        c.extend_from_slice(&[BLEND_STATE_POINTERS, blend | 1, CC_STATE_POINTERS, cc | 1, DEPTH_STENCIL_STATE_POINTERS, ds | 1]);
        c.extend_from_slice(&[SAMPLER_STATE_POINTERS_PS, samplers]);
        // What the pixel shader is handed from each corner: one or two sets of coordinates,
        // read after the corner's header and position.
        let outputs = if has_mask { 2 } else { 1 };
        c.extend_from_slice(&[SBE | (14 - 2), outputs << 22 | 1 << 11 | 1 << 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        c.extend_from_slice(&[SF | (7 - 2), if d.depth.is_some() { 1 << 12 } else { 0 }, 1 << 29, 2 << 25, 0, 0, 0]);
        c.extend_from_slice(&[WM | (3 - 2), 1 << 29 | 1 << 11, 0]);
        c.extend_from_slice(&[PS | (8 - 2), program, 1 << 27 | (if has_mask { 3 } else { 2 }) << 18, 0, (48 - 1) << 24 | 1 << 10 | 1 << 1, 6 << 16, 0, 0]);
        c.extend_from_slice(&[BINDING_TABLE_POINTERS_PS, 0]);
        c.extend_from_slice(&[DRAWING_RECTANGLE | (4 - 2), 0, (d.dst.h - 1) << 16 | (d.dst.w - 1), 0]);
        // A corner in the buffer: its place (x, y and for triangles z), then each set of
        // picture coordinates (two numbers, or three with the divisor). Before them in what
        // the pipeline carries: a header of zeros.
        let src_of = 1u32 << 28 | 1 << 24;
        let (zeros, one_one) = (2u32 << 28 | 2 << 24 | 2 << 20 | 2 << 16, 3u32 << 20 | 3 << 16);
        let valid = 1u32 << 25;
        if d.triangles {
            let three = src_of | 1 << 20 | 3 << 16;
            c.push(VERTEX_ELEMENTS | (2 * (2 + outputs) + 1 - 2));
            c.extend_from_slice(&[valid | R32G32_FLOAT << 16, zeros]);
            c.extend_from_slice(&[valid | R32G32B32_FLOAT << 16, three]);
            c.extend_from_slice(&[valid | R32G32B32_FLOAT << 16 | 12, three]);
            if has_mask {
                c.extend_from_slice(&[valid | R32G32B32_FLOAT << 16 | 24, three]);
            }
        } else {
            c.push(VERTEX_ELEMENTS | (2 * 3 + 1 - 2));
            c.extend_from_slice(&[valid | R32G32_FLOAT << 16, zeros]);
            c.extend_from_slice(&[valid | R32G32_FLOAT << 16, src_of | one_one]);
            c.extend_from_slice(&[valid | R32G32_FLOAT << 16 | 8, src_of | one_one]);
        }
        c.extend_from_slice(&[VERTEX_BUFFERS | (5 - 2), 1 << 14 | d.stride * 4, verts, verts + bytes as u32 - 1, 0]);
        match indices {
            Some(ix) => {
                // (32-bit numbers; the corners looked up by them.)
                c.extend_from_slice(&[INDEX_BUFFER | 2 << 8 | (3 - 2), index_at, index_at + ix.len() as u32 * 4 - 1]);
                c.extend_from_slice(&[PRIMITIVE | (7 - 2), 1 << 8 | 0x04, ix.len() as u32, 0, 1, 0, 0]);
            }
            None => c.extend_from_slice(&[PRIMITIVE | (7 - 2), if d.triangles { 0x04 } else { 0x0F }, d.count, 0, 1, 0, 0]),
        }
        c.push(MI_BATCH_BUFFER_END);
        if c.len() % 2 != 0 {
            c.push(MI_NOOP);
        }
        let set = &mut self.sets[k];
        set.batch.words_mut()[..c.len()].copy_from_slice(&c);
        let job = intelgt::render_run(set.batch.gtt())?;
        set.job = Some(job);
        Some(job)
    }
}

/// Rectangles of `src` drawn into `dst`: each `(dst x0, y0, x1, y1, src x0, y0, x1, y1)` in
/// pixels (the source's may be fractions). The job's number (see `wait`), or None if the
/// render engine isn't working.
pub fn rects(dst: &Surf, src: &Surf, list: &[[f32; 8]], filter: Filter, blend: Blend) -> Option<u32> {
    let mut g = RENDER.lock();
    let r = g.as_mut()?;
    let (sw, sh) = (src.w as f32, src.h as f32);
    let mut corners = Vec::with_capacity(list.len() * 12);
    for q in list {
        // Bottom right, bottom left, top left: place, then picture coordinates from 0 to 1.
        corners.extend_from_slice(&[q[2], q[3], q[6] / sw, q[7] / sh]);
        corners.extend_from_slice(&[q[0], q[3], q[4] / sw, q[7] / sh]);
        corners.extend_from_slice(&[q[0], q[1], q[4] / sw, q[5] / sh]);
    }
    let d = Draw { dst, depth: None, src, mask: None, filter, blend, stride: 4, count: list.len() as u32 * 3, triangles: false };
    let job = r.draw(&d, &corners, None);
    if job.is_none() {
        *g = None;
    }
    job
}

/// Triangles drawn into `dst` with hidden surfaces left out by `depth`. Each corner is x, y
/// (pixels), z (0 near to 1 far), then the picture's coordinates times q, and q (one over
/// the corner's distance: the picture is then right in perspective); with `light`, three
/// more: (brightness x q, q / 2, q), the brightness from 0 to 1 looked up along `light`
/// (opacity from none to full) and multiplied in.
/// With `indices`, each triangle names three of the corners by number (corners shared by
/// several triangles are then given once); without, every three corners are a triangle.
#[allow(clippy::too_many_arguments)]
pub fn triangles(dst: &Surf, depth: (&Depth, DepthUse), picture: &Surf, light: Option<&Surf>, corners: &[f32], indices: Option<&[u32]>, filter: Filter, blend: Blend) -> Option<u32> {
    let mut g = RENDER.lock();
    let r = g.as_mut()?;
    let stride = if light.is_some() { 9 } else { 6 };
    let count = match indices {
        Some(ix) => (ix.len() / 3 * 3) as u32,
        None => (corners.len() / stride / 3 * 3) as u32,
    };
    if count == 0 {
        return Some(0);
    }
    let d = Draw { dst, depth: Some(depth), src: picture, mask: light, filter, blend, stride: stride as u32, count, triangles: true };
    let job = match indices {
        Some(ix) => r.draw(&d, corners, Some(&ix[..count as usize])),
        None => r.draw(&d, &corners[..count as usize * stride], None),
    };
    if job.is_none() {
        *g = None;
    }
    job
}

/// Wait for a job (a second at most). False if it didn't finish: the engine is then stopped.
pub fn wait(job: u32) -> bool {
    intelgt::render_wait(job, 1000, "drawing")
}

// ---- start-up tests -----------------------------------------------------------------------------

fn surf(m: &Mem, w: u32, h: u32, format: Format) -> Surf {
    Surf { gtt: m.gtt(), w, h, pitch: w * if format == Format::A8 { 1 } else { 4 }, format }
}

/// The largest difference between two colours' channels.
fn apart(a: u32, b: u32) -> u32 {
    (0..4).map(|k| ((a >> (8 * k)) & 255).abs_diff((b >> (8 * k)) & 255)).max().unwrap_or(0)
}

/// Rectangles: an exact copy, a blend by opacity, an enlargement with bilinear filtering.
fn test_2d() -> Result<String, String> {
    let n = 64u32;
    let size = (n * n * 4) as usize;
    let (mut a, mut b) = (Mem::new(size).ok_or("no memory")?, Mem::new(size).ok_or("no memory")?);
    // A picture with every pixel different: red by column, green by row, blue by both.
    for (i, p) in a.words_mut()[..(n * n) as usize].iter_mut().enumerate() {
        let (x, y) = (i as u32 % n, i as u32 / n);
        *p = 0xFF00_0000 | (x * 4) << 16 | (y * 4) << 8 | ((x + y) * 2);
    }
    let (sa, sb) = (surf(&a, n, n, Format::Bgra), surf(&b, n, n, Format::Bgra));
    let full = [0.0, 0.0, n as f32, n as f32, 0.0, 0.0, n as f32, n as f32];
    let t0 = crate::cpu::now_us();
    let job = rects(&sb, &sa, &[full], Filter::Nearest, Blend::Copy).ok_or("the copy wasn't taken")?;
    if !wait(job) {
        return Err(String::from("the copy didn't finish"));
    }
    let us = crate::cpu::now_us() - t0;
    let wrong = a.words()[..(n * n) as usize].iter().zip(b.words()).filter(|(p, q)| p != q).count();
    if wrong > 0 {
        let k = a.words().iter().zip(b.words()).position(|(p, q)| p != q).unwrap_or(0);
        return Err(format!("{} of {} copied pixels were wrong (first at {},{}: {:#x} for {:#x})", wrong, n * n, k as u32 % n, k as u32 / n, b.words()[k], a.words()[k]));
    }
    // Half-opaque white over black: mid grey.
    b.words_mut()[..(n * n) as usize].fill(0xFF00_0000);
    a.words_mut()[..(n * n) as usize].fill(0x80FF_FFFF);
    let job = rects(&sb, &sa, &[full], Filter::Nearest, Blend::Over).ok_or("the blend wasn't taken")?;
    if !wait(job) {
        return Err(String::from("the blend didn't finish"));
    }
    let got = b.words()[(n * n / 2 + n / 2) as usize];
    if apart(got & 0xFF_FFFF, 0x80_8080) > 2 {
        return Err(format!("half-opaque white over black gave {:#x}", got));
    }
    // A 2 x 1 picture (black, white) stretched across 64 columns: a ramp. Its middle is mid
    // grey, a quarter of the way a quarter grey; the ends pure.
    a.words_mut()[0] = 0xFF00_0000;
    a.words_mut()[1] = 0xFFFF_FFFF;
    let two = surf(&a, 2, 1, Format::Bgra);
    let job = rects(&sb, &two, &[[0.0, 0.0, n as f32, n as f32, 0.0, 0.0, 2.0, 1.0]], Filter::Linear, Blend::Copy).ok_or("the enlargement wasn't taken")?;
    if !wait(job) {
        return Err(String::from("the enlargement didn't finish"));
    }
    let at = |x: u32| b.words()[(n * 8 + x) as usize] & 0xFF;
    // Column x looks at picture position (x + 0.5) / 32 - 0.5 between the two pixels.
    let want = |x: u32| (((x as f32 + 0.5) / 32.0 - 0.5).clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    for x in [0, 16, 24, 31, 32, 40, 48, 63] {
        if at(x).abs_diff(want(x)) > 6 {
            return Err(format!("the enlargement's column {} was {} (worked out: {})", x, at(x), want(x)));
        }
    }
    Ok(format!("a copy exact, a blend and an enlargement right; a 64x64 job in {} us", us))
}

/// Triangles: a picture in perspective, nearer over farther whatever the order, brightness
/// multiplied in.
fn test_3d() -> Result<String, String> {
    let n = 64u32;
    let size = (n * n * 4) as usize;
    let (mut tex, mut out) = (Mem::new(size).ok_or("no memory")?, Mem::new(size).ok_or("no memory")?);
    let mut ramp = Mem::new(256).ok_or("no memory")?;
    let mut depth = Depth::new(n, n).ok_or("no memory")?;
    // The picture: four quarters of plain colours (so a pixel well inside a quarter has one
    // answer whatever the filtering).
    const QUARTERS: [u32; 4] = [0xFFC0_2020, 0xFF20_C020, 0xFF20_20C0, 0xFFC0_C020];
    for (i, p) in tex.words_mut()[..(n * n) as usize].iter_mut().enumerate() {
        let (x, y) = (i as u32 % n, i as u32 / n);
        *p = QUARTERS[((y / 32) * 2 + x / 32) as usize];
    }
    for (i, b) in ramp.bytes_mut()[..256].iter_mut().enumerate() {
        *b = i as u8;
    }
    let (st, so, sr) = (surf(&tex, n, n, Format::Bgra), surf(&out, n, n, Format::Bgra), surf(&ramp, 256, 1, Format::A8));
    // A square seen in perspective: its left edge near (q = 1), its right edge twice as far
    // (q = 0.5), filling the target; then a smaller, nearer square of the picture's first
    // quarter over its middle. Corners: x, y, z, s*q, t*q, q.
    let corner = |x: f32, y: f32, z: f32, s: f32, t: f32, q: f32| [x, y, z, s * q, t * q, q];
    let quad = |x0: f32, y0: f32, x1: f32, y1: f32, z: f32, s0: f32, s1: f32, q0: f32, q1: f32| -> Vec<f32> {
        let (a, b, c, d) = (corner(x0, y0, z, s0, 0.0, q0), corner(x1, y0, z, s1, 0.0, q1), corner(x1, y1, z, s1, 1.0, q1), corner(x0, y1, z, s0, 1.0, q0));
        [a, b, c, a, c, d].concat()
    };
    let far = quad(0.0, 0.0, 64.0, 64.0, 0.7, 0.0, 1.0, 1.0, 0.5);
    let near = quad(20.0, 20.0, 44.0, 44.0, 0.3, 0.1, 0.4, 1.0, 1.0);
    let near: Vec<f32> = near.chunks(6).flat_map(|v| [v[0], v[1], v[2], v[3], v[4] * 0.4, v[5]]).collect();
    // What a pixel of the far square shows: across the screen s x q and q go evenly, so
    // s = (x / 64 x 0.5) / (1 - x / 64 x 0.5).
    let far_colour = |x: f32, y: f32| -> u32 {
        let f = x / 64.0;
        let s = (f * 0.5) / (1.0 - f * 0.5);
        QUARTERS[(if y >= 32.0 { 2 } else { 0 }) + if s >= 0.5 { 1 } else { 0 }]
    };
    let mut worst = 0;
    for order in 0..2 {
        out.words_mut()[..(n * n) as usize].fill(0);
        depth.clear();
        for which in if order == 0 { [0, 1] } else { [1, 0] } {
            let job = triangles(&so, (&depth, DepthUse::Less), &st, None, if which == 0 { &far } else { &near }, None, Filter::Nearest, Blend::Copy).ok_or("the triangles weren't taken")?;
            if !wait(job) {
                return Err(String::from("the triangles didn't finish"));
            }
        }
        // Pixels well inside each part.
        for &(x, y) in &[(4u32, 4u32), (10, 50), (30, 10), (38, 56), (56, 8), (60, 40), (26, 26), (32, 32), (40, 40)] {
            let got = out.words()[(y * n + x) as usize] | 0xFF00_0000;
            let inside = (20..44).contains(&x) && (20..44).contains(&y);
            let want = if inside { QUARTERS[0] } else { far_colour(x as f32 + 0.5, y as f32 + 0.5) };
            worst = worst.max(apart(got, want));
            if apart(got, want) > 3 {
                return Err(format!("with the {} square drawn first, pixel {},{} was {:#x} (worked out: {:#x})", if order == 0 { "far" } else { "near" }, x, y, got, want));
            }
        }
    }
    // Brightness: the near square again at half light, over the same depth (a second pass).
    let lit: Vec<f32> = near.chunks(6).flat_map(|v| [v[0], v[1], v[2], v[3], v[4], v[5], 0.5 * v[5], 0.5 * v[5], v[5]]).collect();
    out.words_mut()[..(n * n) as usize].fill(0);
    depth.clear();
    let job = triangles(&so, (&depth, DepthUse::Less), &st, Some(&sr), &lit, None, Filter::Nearest, Blend::Copy).ok_or("the lit triangles weren't taken")?;
    if !wait(job) {
        return Err(String::from("the lit triangles didn't finish"));
    }
    let got = out.words()[(32 * n + 32) as usize] & 0xFF_FFFF;
    let want = 0x60_1010;
    if apart(got, want) > 4 {
        return Err(format!("the picture at half brightness gave {:#x} (worked out: about {:#x})", got, want));
    }
    // The same square from four corners named by number, a second pass over the same depth
    // adding the picture again (a highlight's pass): twice as bright.
    let four: Vec<f32> = [0usize, 1, 2, 5].iter().flat_map(|&k| lit[k * 9..k * 9 + 9].to_vec()).collect();
    let job = triangles(&so, (&depth, DepthUse::Equal), &st, Some(&sr), &four, Some(&[0, 1, 2, 0, 2, 3]), Filter::Nearest, Blend::Add).ok_or("the second pass wasn't taken")?;
    if !wait(job) {
        return Err(String::from("the second pass didn't finish"));
    }
    let got = out.words()[(32 * n + 32) as usize] & 0xFF_FFFF;
    let want = 0xC0_2020;
    if apart(got, want) > 6 {
        return Err(format!("corners by number, added in a second pass over the same depth, gave {:#x} (worked out: about {:#x})", got, want));
    }
    let outside = out.words()[(8 * n + 8) as usize] & 0xFF_FFFF;
    if outside != 0 {
        return Err(format!("the second pass drew outside its triangles ({:#x})", outside));
    }
    Ok(format!("a picture in perspective, nearer over farther in either order, brightness multiplied in (furthest off: {} of 255)", worst))
}

/// Start the renderer and try it (after the render engine's ring is running).
pub fn init() {
    match Render::new() {
        Some(r) => *RENDER.lock() = Some(r),
        None => {
            kprintln!("intelrender: no memory for the render engine's buffers");
            return;
        }
    }
    match test_2d() {
        Ok(msg) => {
            READY_2D.store(true, core::sync::atomic::Ordering::Relaxed);
            kprintln!("intelrender: rectangles work ({})", msg);
        }
        Err(e) => {
            kprintln!("intelrender: the render engine isn't used: {}", e);
            return;
        }
    }
    if !intelgt::render_working() {
        return;
    }
    match test_3d() {
        Ok(msg) => {
            READY_3D.store(true, core::sync::atomic::Ordering::Relaxed);
            kprintln!("intelrender: triangles work ({})", msg);
        }
        Err(e) => kprintln!("intelrender: triangles aren't used: {}", e),
    }
}
