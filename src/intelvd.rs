//! H.264 decoded by Intel Ivy Bridge's video engine (the MFX pipeline: "Quick Sync" decoding).
//!
//! Solon's own decoder (`video::h264d`) still reads the parameter sets and slice headers, builds
//! the reference lists, marks references and puts pictures in display order; the engine
//! decodes the macroblocks, predicts, transforms and filters them, into surfaces of its own.
//! The commands are those Intel's VA-API driver gives this engine (intel-vaapi-driver's
//! gen7_mfd.c and i965_decoder_utils.c, MIT licence): per picture the pipe's mode, the
//! picture's surface, the buffers (references, row stores, the direct-mode motion of each
//! reference), the scaling matrices and the picture's state; per slice the direct-mode state,
//! the reference lists, the weights, the slice's state and its data.
//!
//! The engine's surfaces are NV12 (the Y plane, then U and V interleaved at half size) in the
//! engine's Y-tiled layout (blocks of 32 rows of 128 bytes, each made of 16-byte columns);
//! `read` turns one into Solon's planes. If the chip was told to swizzle tiled memory (bit 6 of
//! an address mixed with bit 9), reading follows: the start-up test decides which is right.
//!
//! Trusted only when checked: at start-up a short clip made by Solon's own encoder is decoded
//! by the engine and by Solon's decoder, and each picture must be the same; each video the
//! engine plays is checked the same way for its first pictures (`media::dec`).

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use crate::intelgt::{self, Mem, MI_BATCH_BUFFER_END, MI_INVALIDATE_BSD, MI_NOOP};
use crate::video::h264::ZIGZAG;
use crate::video::h264d::{Accel, AccelPic, AccelSlice, Decoder, SliceKind, ZIGZAG8};

static SWIZZLE: AtomicBool = AtomicBool::new(false);
static READY: AtomicBool = AtomicBool::new(false);

/// Whether the chip swizzles tiled memory (as its registers say; the start-up test checks).
pub fn set_swizzle(on: bool) {
    SWIZZLE.store(on, Relaxed);
}

pub fn set_ready(on: bool) {
    READY.store(on, Relaxed);
    if on {
        crate::media::dec::set_h264_engine(engine);
    }
}

/// The video engine decodes H.264 (it passed its start-up test and is still working).
pub fn ready() -> bool {
    READY.load(Relaxed) && intelgt::video_working()
}

const fn mfx(pipeline: u32, op: u32, sub_a: u32, sub_b: u32) -> u32 {
    3 << 29 | pipeline << 27 | op << 24 | sub_a << 21 | sub_b << 16
}
const PIPE_MODE_SELECT: u32 = mfx(2, 0, 0, 0);
const SURFACE_STATE: u32 = mfx(2, 0, 0, 1);
const PIPE_BUF_ADDR_STATE: u32 = mfx(2, 0, 0, 2);
const IND_OBJ_BASE_ADDR_STATE: u32 = mfx(2, 0, 0, 3);
const BSP_BUF_BASE_ADDR_STATE: u32 = mfx(2, 0, 0, 4);
const QM_STATE: u32 = mfx(2, 0, 0, 7);
const AVC_IMG_STATE: u32 = mfx(2, 1, 0, 0);
const AVC_DIRECTMODE_STATE: u32 = mfx(2, 1, 0, 2);
const AVC_SLICE_STATE: u32 = mfx(2, 1, 0, 3);
const AVC_REF_IDX_STATE: u32 = mfx(2, 1, 0, 4);
const AVC_WEIGHTOFFSET_STATE: u32 = mfx(2, 1, 0, 5);
const AVC_BSD_OBJECT: u32 = mfx(2, 1, 1, 8);
/// MI_FLUSH_DW with the video pipeline's caches invalidated (VA-API's 4-dword form).
const FLUSH_VIDEO: u32 = 0x26 << 23 | 2 | MI_INVALIDATE_BSD;

/// A picture's surface (NV12, Y-tiled) and its direct-mode motion buffer, and the last job
/// that wrote it.
struct Surface {
    id: u32,
    mem: Mem,
    dmv: Mem,
    job: Option<u32>,
}

/// What a picture's slices share, as the engine wants it.
struct PicState {
    surf: u32,
    reference: bool,
    poc: i32,
    cabac: bool,
    constrained_intra: bool,
    t8x8: bool,
    direct8x8: bool,
    weighted: bool,
    bipred: u32,
    cqp: [i32; 2],
    /// Scaling matrices in raster order: 4x4 intra (Y, Cb, Cr) and inter; 8x8 intra and inter.
    qm4: [[u8; 48]; 2],
    qm8: [[u8; 64]; 2],
    /// Each reference slot's picture order count.
    pocs: [i32; 16],
}

struct SliceState {
    kind: SliceKind,
    first_mb: usize,
    num_ref: [usize; 2],
    /// The reference lists as the engine wants them (one byte an entry).
    lists: [[u8; 32]; 2],
    luma_log2: u32,
    chroma_log2: u32,
    /// [list][entry] (weight, offset) for Y, Cb, Cr; explicit weights only.
    weights: Option<[Vec<[(i32, i32); 3]>; 2]>,
    direct_spatial: bool,
    deblock: u32,
    cabac_init: u32,
    qp: i32,
    alpha_div2: i32,
    beta_div2: i32,
    /// Where its NAL unit is in the bitstream buffer (a page boundary), its length, and its
    /// data's first bit.
    at: usize,
    len: usize,
    header_bits: usize,
}

/// The buffers one picture in flight uses: its bitstream and its commands, and its job.
struct Set {
    bs: Mem,
    batch: Mem,
    job: Option<u32>,
}

pub struct Mfx {
    mbw: usize,
    mbh: usize,
    surfs: Vec<Surface>,
    /// The engine's 16 reference slots: which surface each holds.
    slots: [Option<u32>; 16],
    pic: Option<PicState>,
    slices: Vec<SliceState>,
    bs_len: usize,
    /// Two sets, used in turn: a picture's buffers are written while the one before decodes.
    sets: Vec<Set>,
    which: usize,
    /// Row stores: intra, deblocking, bitstream (BSD/MPC), MPR.
    rows: Vec<Mem>,
    swizzle: bool,
}

impl Mfx {
    pub fn new() -> Mfx {
        Mfx { mbw: 0, mbh: 0, surfs: Vec::new(), slots: [None; 16], pic: None, slices: Vec::new(), bs_len: 0, sets: Vec::new(), which: 0, rows: Vec::new(), swizzle: SWIZZLE.load(Relaxed) }
    }

    /// The surfaces' layout: bytes a row (whole tiles), and the rows of the Y plane (where
    /// the interleaved U and V start) and of U and V, whole tiles each.
    fn layout(&self) -> (usize, usize, usize) {
        ((self.mbw * 16).next_multiple_of(128), (self.mbh * 16).next_multiple_of(32), (self.mbh * 8).next_multiple_of(32))
    }

    /// Wait for every job (before memory they use is let go).
    fn idle(&mut self) {
        for s in self.sets.iter_mut() {
            if let Some(j) = s.job.take() {
                intelgt::video_wait(j, 500, "decoding");
            }
        }
        for s in self.surfs.iter_mut() {
            s.job = None;
        }
    }

    fn surface(&mut self, id: u32) -> Result<usize, &'static str> {
        if let Some(i) = self.surfs.iter().position(|s| s.id == id) {
            return Ok(i);
        }
        let (pitch, yr, uvr) = self.layout();
        let mem = Mem::new(pitch * (yr + uvr)).ok_or("no memory for a surface")?;
        let dmv = Mem::new(self.mbw * (self.mbh + 1) * 64).ok_or("no memory for a surface")?;
        self.surfs.push(Surface { id, mem, dmv, job: None });
        Ok(self.surfs.len() - 1)
    }

    fn slot_of(&self, surf: u32) -> Option<usize> {
        self.slots.iter().position(|&s| s == Some(surf))
    }

    fn set_size(&mut self, mbw: usize, mbh: usize) -> Result<(), &'static str> {
        if mbw == self.mbw && mbh == self.mbh && !self.rows.is_empty() {
            return Ok(());
        }
        if mbw == 0 || mbh == 0 || mbw > 256 || mbh > 256 {
            return Err("picture too big for the video engine");
        }
        self.idle();
        self.surfs.clear();
        self.slots = [None; 16];
        self.mbw = mbw;
        self.mbh = mbh;
        let sizes = [mbw * 64, mbw * 64 * 4, mbw * 64 * 2, mbw * 64 * 2];
        self.rows = sizes.iter().filter_map(|&n| Mem::new(n)).collect();
        if self.rows.len() != 4 {
            return Err("no memory for the row stores");
        }
        if self.sets.is_empty() {
            for _ in 0..2 {
                let (Some(bs), Some(batch)) = (Mem::new(256 * 1024), Mem::new(64 * 1024)) else { return Err("no memory for the bitstream") };
                self.sets.push(Set { bs, batch, job: None });
            }
        }
        Ok(())
    }
}

impl Default for Mfx {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Mfx {
    fn drop(&mut self) {
        self.idle();
    }
}

/// A list entry for the engine (VA-API's get_ref_idx_state_1, for frames): long-term, a frame,
/// its slot.
fn ref_byte(slot: usize, long: bool) -> u8 {
    (long as u8) << 6 | 1 << 5 | (slot as u8) << 1
}

/// Bytes into dwords (little-endian), as the engine reads tables in commands.
fn push_bytes(c: &mut Vec<u32>, b: &[u8]) {
    for q in b.chunks(4) {
        let mut v = 0u32;
        for (k, &x) in q.iter().enumerate() {
            v |= (x as u32) << (8 * k);
        }
        c.push(v);
    }
}

impl Accel for Mfx {
    fn begin(&mut self, p: &AccelPic) -> Result<(), &'static str> {
        self.set_size(p.mbw, p.mbh)?;
        self.surface(p.surf)?;
        // Reference slots: each reference keeps its slot; slots of pictures no longer
        // references are freed; new references take free ones.
        for s in self.slots.iter_mut() {
            if let Some(id) = *s {
                if !p.refs.iter().any(|r| r.0 == id) {
                    *s = None;
                }
            }
        }
        let mut pocs = [0i32; 16];
        for &(id, poc, _) in &p.refs {
            if !self.surfs.iter().any(|s| s.id == id) {
                return Err("a reference picture has no surface");
            }
            let k = match self.slot_of(id) {
                Some(k) => k,
                None => {
                    let k = self.slots.iter().position(|s| s.is_none()).ok_or("more than 16 reference pictures")?;
                    self.slots[k] = Some(id);
                    k
                }
            };
            pocs[k] = poc;
        }
        // Scaling matrices: Solon keeps them in zigzag order, the engine wants raster order.
        let (pps, sps) = (p.pps, p.sps);
        let mut qm4 = [[0u8; 48]; 2];
        for (li, l) in pps.scaling4.iter().enumerate() {
            for k in 0..16 {
                qm4[li / 3][(li % 3) * 16 + ZIGZAG[k]] = l[k];
            }
        }
        let mut qm8 = [[0u8; 64]; 2];
        for (li, l) in pps.scaling8.iter().enumerate() {
            for k in 0..64 {
                qm8[li][ZIGZAG8[k]] = l[k];
            }
        }
        self.pic = Some(PicState {
            surf: p.surf,
            reference: p.reference,
            poc: p.poc,
            cabac: pps.cabac,
            constrained_intra: pps.constrained_intra,
            t8x8: pps.t8x8,
            direct8x8: sps.direct8x8,
            weighted: pps.weighted,
            bipred: pps.bipred,
            cqp: pps.cqp,
            qm4,
            qm8,
            pocs,
        });
        // This set's last picture must be decoded before its bitstream is written again.
        if let Some(j) = self.sets[self.which].job.take() {
            if !intelgt::video_wait(j, 500, "decoding") {
                return Err("the video engine stopped");
            }
        }
        self.slices.clear();
        self.bs_len = 0;
        Ok(())
    }

    fn slice(&mut self, a: &AccelSlice, nal: &[u8]) -> Result<(), &'static str> {
        let pic = self.pic.as_ref().ok_or("slice without picture")?;
        let s = a.s;
        // The NAL unit into the bitstream buffer, each at a page boundary: the engine is given
        // each slice's data as an object of its own that starts there (as VA-API's driver
        // gives it one buffer a slice).
        let at = self.bs_len.next_multiple_of(4096);
        let set = &mut self.sets[self.which];
        if at + nal.len() > set.bs.len() {
            let mut bigger = Mem::new((at + nal.len()) * 2).ok_or("no memory for the bitstream")?;
            bigger.bytes_mut()[..self.bs_len].copy_from_slice(&set.bs.bytes()[..self.bs_len]);
            set.bs = bigger;
        }
        set.bs.bytes_mut()[at..at + nal.len()].copy_from_slice(nal);
        self.bs_len = at + nal.len();
        // The lists, each picture by its slot.
        let mut lists = [[0xFFu8; 32]; 2];
        for (l, list) in a.lists.iter().enumerate() {
            for (k, &(surf, long)) in list.iter().take(32).enumerate() {
                let slot = self.slot_of(surf).ok_or("a listed picture isn't a reference")?;
                lists[l][k] = ref_byte(slot, long);
            }
        }
        let num_ref = match s.kind {
            SliceKind::I => [0, 0],
            SliceKind::P => [s.num_ref[0], 0],
            SliceKind::B => s.num_ref,
        };
        // Explicit weights: P slices with weighted prediction, B slices with weighted_bipred 1.
        // (Implicit ones the engine works out; their denominators are 5, as VA-API passes them.)
        let explicit = (s.kind == SliceKind::P && pic.weighted) || (s.kind == SliceKind::B && pic.bipred == 1);
        let (luma_log2, chroma_log2, weights) = match (&s.weights, explicit) {
            (Some(w), true) => (w.luma_log2, w.chroma_log2, Some(w.w.clone())),
            _ if s.kind == SliceKind::B && pic.bipred == 2 => (5, 5, None),
            _ => (0, 0, None),
        };
        self.slices.push(SliceState {
            kind: s.kind,
            first_mb: s.first_mb,
            num_ref,
            lists,
            luma_log2,
            chroma_log2,
            weights,
            direct_spatial: s.direct_spatial,
            deblock: s.deblock,
            cabac_init: s.cabac_init as u32,
            qp: s.qp,
            alpha_div2: s.alpha / 2,
            beta_div2: s.beta / 2,
            at,
            len: nal.len(),
            header_bits: a.header_bits,
        });
        Ok(())
    }

    fn end(&mut self) -> Result<(), &'static str> {
        let Some(pic) = self.pic.take() else { return Ok(()) };
        if self.slices.is_empty() {
            return Ok(());
        }
        self.slices.sort_by_key(|s| s.first_mb);
        let (mbw, mbh) = (self.mbw as u32, self.mbh as u32);
        let (pitch, yrows, _) = self.layout();
        let cur = self.surface(pic.surf)?;
        let (cur_gtt, cur_dmv) = (self.surfs[cur].mem.gtt(), self.surfs[cur].dmv.gtt());
        // The slots' surfaces and motion buffers.
        let mut refs = [0u32; 16];
        let mut dmvs = [0u32; 16];
        for (k, s) in self.slots.iter().enumerate() {
            if let Some(id) = *s {
                if let Some(sf) = self.surfs.iter().find(|x| x.id == id) {
                    refs[k] = sf.mem.gtt();
                    dmvs[k] = sf.dmv.gtt();
                }
            }
        }
        // Filtered output when any slice filters, else unfiltered (VA-API's choice).
        let ildb = self.slices.iter().any(|s| s.deblock != 1);
        let rows: Vec<u32> = self.rows.iter().map(|m| m.gtt()).collect();
        let bs = self.sets[self.which].bs.gtt();
        let mut c: Vec<u32> = Vec::with_capacity(512 + self.slices.len() * 320);
        c.extend_from_slice(&[FLUSH_VIDEO, 0, 0, 0]);
        // The pipe: long format, VLD, decoding, AVC; which output.
        c.extend_from_slice(&[PIPE_MODE_SELECT | (5 - 2), 1 << 17 | (ildb as u32) << 9 | (!ildb as u32) << 8 | 2, 0, 0, 0]);
        // The picture's surface: 4:2:0 planar, interleaved chroma, Y-tiled.
        c.extend_from_slice(&[
            SURFACE_STATE | (6 - 2),
            0,
            (mbh * 16 - 1) << 18 | (mbw * 16 - 1) << 4,
            4 << 28 | 1 << 27 | (pitch as u32 - 1) << 3 | 1 << 1 | 1,
            yrows as u32,
            0,
        ]);
        // Buffers: outputs, row stores, the references.
        c.push(PIPE_BUF_ADDR_STATE | (24 - 2));
        c.push(if ildb { 0 } else { cur_gtt });
        c.push(if ildb { cur_gtt } else { 0 });
        c.extend_from_slice(&[0, 0, rows[0], rows[1]]);
        c.extend_from_slice(&refs);
        c.push(0);
        c.extend_from_slice(&[BSP_BUF_BASE_ADDR_STATE | (4 - 2), rows[2], rows[3], 0]);
        // Scaling matrices.
        let qm = |c: &mut Vec<u32>, ty: u32, m: &[u8]| {
            c.extend_from_slice(&[QM_STATE | (18 - 2), ty]);
            let mut b = [0u8; 64];
            b[..m.len()].copy_from_slice(m);
            push_bytes(c, &b);
        };
        qm(&mut c, 0, &pic.qm4[0]);
        qm(&mut c, 1, &pic.qm4[1]);
        if pic.t8x8 {
            qm(&mut c, 2, &pic.qm8[0]);
            qm(&mut c, 3, &pic.qm8[1]);
        }
        // The picture's state (a frame: no fields, no MBAFF; 4:2:0).
        c.extend_from_slice(&[
            AVC_IMG_STATE | (16 - 2),
            mbw * mbh - 1,
            (mbh - 1) << 16 | (mbw - 1),
            ((pic.cqp[1] & 0x1F) as u32) << 24 | ((pic.cqp[0] & 0x1F) as u32) << 16 | (pic.weighted as u32) << 12 | pic.bipred << 10,
            1 << 10 | (pic.cabac as u32) << 7 | (!pic.reference as u32) << 6 | (pic.constrained_intra as u32) << 5 | (pic.direct8x8 as u32) << 4 | (pic.t8x8 as u32) << 3 | 1 << 2,
        ]);
        c.extend_from_slice(&[0; 11]);
        let total = (mbw * mbh) as usize;
        let pos = |mb: usize| (((mb / mbw as usize) as u32) << 24 | ((mb % mbw as usize) as u32) << 16, ((mb / mbw as usize) as u32) << 16 | (mb % mbw as usize) as u32);
        // A missing start (the first slice doesn't start at the first macroblock): a phantom
        // slice covers it (VA-API's gen6_mfd_avc_phantom_slice).
        if self.slices[0].first_mb != 0 {
            c.extend_from_slice(&[IND_OBJ_BASE_ADDR_STATE | (11 - 2), bs + self.slices[0].at as u32, 0x8000_0000, 0, 0, 0, 0, 0, 0, 0, 0]);
            let (_, next) = pos(self.slices[0].first_mb);
            c.extend_from_slice(&[AVC_SLICE_STATE | (11 - 2), 0, 0, 0, 0, next, 0, 0, 0, 0, 0]);
            c.extend_from_slice(&[AVC_BSD_OBJECT | (6 - 2), 0, 0, 0, 0, 0]);
        }
        let n = self.slices.len();
        for i in 0..n {
            let s = &self.slices[i];
            let last = i + 1 == n;
            // Where the slice's data is (the upper bound as VA-API's driver sets it: the
            // engines' memory all lies below it).
            c.extend_from_slice(&[IND_OBJ_BASE_ADDR_STATE | (11 - 2), bs + s.at as u32, 0x8000_0000, 0, 0, 0, 0, 0, 0, 0, 0]);
            // Direct mode: each slot's motion buffer (top and bottom the same: frames), the
            // current picture's, then the picture order counts.
            c.push(AVC_DIRECTMODE_STATE | (69 - 2));
            for k in 0..16 {
                c.extend_from_slice(&[dmvs[k], dmvs[k]]);
            }
            c.extend_from_slice(&[cur_dmv, cur_dmv]);
            for k in 0..16 {
                let p = if refs[k] != 0 { pic.pocs[k] as u32 } else { 0 };
                c.extend_from_slice(&[p, p]);
            }
            c.extend_from_slice(&[pic.poc as u32, pic.poc as u32]);
            // The reference lists.
            if s.kind != SliceKind::I {
                for l in 0..if s.kind == SliceKind::B { 2 } else { 1 } {
                    c.extend_from_slice(&[AVC_REF_IDX_STATE | (10 - 2), l as u32]);
                    push_bytes(&mut c, &s.lists[l]);
                }
            }
            // Explicit weights and offsets: 32 entries of Y, Cb, Cr (weight, offset), 16 bits each.
            if let Some(wt) = &s.weights {
                for l in 0..if s.kind == SliceKind::B { 2 } else { 1 } {
                    c.extend_from_slice(&[AVC_WEIGHTOFFSET_STATE | (98 - 2), l as u32]);
                    let mut t = [0i16; 32 * 6];
                    for (j, e) in wt[l].iter().take(32).enumerate() {
                        for (ch, &(wgt, off)) in e.iter().enumerate() {
                            t[j * 6 + ch * 2] = wgt as i16;
                            t[j * 6 + ch * 2 + 1] = off as i16;
                        }
                    }
                    for q in t.chunks(2) {
                        c.push(q[0] as u16 as u32 | (q[1] as u16 as u32) << 16);
                    }
                }
            }
            // The slice's state: where it starts, where the next starts.
            let (here, _) = pos(s.first_mb);
            let next = if last { (mbh) << 16 } else { pos(self.slices[i + 1].first_mb).1 };
            let slice_type = match s.kind {
                SliceKind::P => 0,
                SliceKind::B => 1,
                SliceKind::I => 2,
            };
            c.extend_from_slice(&[
                AVC_SLICE_STATE | (11 - 2),
                slice_type,
                (s.num_ref[1] as u32) << 24 | (s.num_ref[0] as u32) << 16 | s.chroma_log2 << 8 | s.luma_log2,
                (s.direct_spatial as u32) << 29 | s.deblock << 27 | s.cabac_init << 24 | (s.qp as u32 & 0x3F) << 16 | ((s.beta_div2 & 0xF) as u32) << 8 | (s.alpha_div2 & 0xF) as u32,
                here | s.first_mb.min(total) as u32,
                next,
                (last as u32) << 19,
                0,
                0,
                0,
                0,
            ]);
            // Its data.
            c.extend_from_slice(&[
                AVC_BSD_OBJECT | (6 - 2),
                s.len as u32,
                0,
                0,
                ((s.header_bits >> 3) as u32) << 16 | 1 << 7 | (last as u32) << 3 | (s.header_bits & 7) as u32,
                0,
            ]);
        }
        c.push(MI_BATCH_BUFFER_END);
        if c.len() % 2 != 0 {
            c.push(MI_NOOP);
        }
        let set = &mut self.sets[self.which];
        if c.len() * 4 > set.batch.len() {
            set.batch = Mem::new(c.len() * 8).ok_or("no memory for the commands")?;
        }
        set.batch.words_mut()[..c.len()].copy_from_slice(&c);
        let job = intelgt::video_run(set.batch.gtt()).ok_or("the video engine stopped")?;
        set.job = Some(job);
        self.surfs[cur].job = Some(job);
        self.which ^= 1;
        Ok(())
    }

    fn read(&mut self, surf: u32, y: &mut [u8], u: &mut [u8], v: &mut [u8], stride: usize) -> Result<(), &'static str> {
        let i = self.surfs.iter().position(|s| s.id == surf).ok_or("no such surface")?;
        if let Some(j) = self.surfs[i].job {
            if !intelgt::video_wait(j, 500, "decoding") {
                return Err("the video engine stopped");
            }
        }
        let (pitch, yrows, _) = self.layout();
        let src = self.surfs[i].mem.bytes();
        let (w, h) = (self.mbw * 16, self.mbh * 16);
        if stride < w || y.len() < stride * h || u.len() < stride / 2 * h / 2 || v.len() < stride / 2 * h / 2 {
            return Err("planes too small");
        }
        let swz = self.swizzle;
        // A 16-byte column piece's place: its tile, its column in the tile (512 bytes each),
        // its row (16 bytes each); swizzled, bit 9 mixed into bit 6.
        let at = |x: usize, row: usize| -> usize {
            let o = ((row / 32) * (pitch / 128) + x / 128) * 4096 + ((x % 128) / 16) * 512 + (row % 32) * 16;
            if swz { o ^ ((o >> 3) & 64) } else { o }
        };
        for row in 0..h {
            let out = &mut y[row * stride..row * stride + w];
            for cx in (0..w).step_by(16) {
                let o = at(cx, row);
                out[cx..cx + 16].copy_from_slice(&src[o..o + 16]);
            }
        }
        let cs = stride / 2;
        for row in 0..h / 2 {
            let (ur, vr) = (&mut u[row * cs..row * cs + w / 2], &mut v[row * cs..row * cs + w / 2]);
            for cx in (0..w).step_by(16) {
                let o = at(cx, yrows + row);
                let piece = &src[o..o + 16];
                for k in 0..8 {
                    ur[cx / 2 + k] = piece[2 * k];
                    vr[cx / 2 + k] = piece[2 * k + 1];
                }
            }
        }
        Ok(())
    }

    fn copy(&mut self, from: u32, to: u32) -> Result<(), &'static str> {
        let a = self.surfs.iter().position(|s| s.id == from).ok_or("no such surface")?;
        if let Some(j) = self.surfs[a].job {
            if !intelgt::video_wait(j, 500, "decoding") {
                return Err("the video engine stopped");
            }
        }
        let b = self.surface(to)?;
        if let Some(j) = self.surfs[b].job {
            intelgt::video_wait(j, 500, "decoding");
        }
        let (src, srcm) = (self.surfs[a].mem.bytes().to_vec(), self.surfs[a].dmv.bytes().to_vec());
        let d = &mut self.surfs[b];
        d.mem.bytes_mut().copy_from_slice(&src);
        d.dmv.bytes_mut().copy_from_slice(&srcm);
        d.job = None;
        Ok(())
    }

    fn forget(&mut self, surf: u32) {
        if let Some(i) = self.surfs.iter().position(|s| s.id == surf) {
            if let Some(j) = self.surfs[i].job {
                intelgt::video_wait(j, 500, "decoding");
            }
            self.surfs.remove(i);
        }
        if let Some(k) = self.slot_of(surf) {
            self.slots[k] = None;
        }
    }
}

// ---- checking against Solon's own decoder -----------------------------------------------------------

use crate::media::dec::first_difference;

/// A decoding engine for a video (`media::dec` asks for one per H.264 video), while the video
/// engine is working.
pub fn engine() -> Option<Box<dyn Accel>> {
    ready().then(|| Box::new(Mfx::new()) as Box<dyn Accel>)
}

/// A short test clip from Solon's own encoder: 160 x 96 in two slices a picture, a key frame
/// then five P frames of a moving pattern with fine detail. MP4-style samples (4-byte lengths).
fn test_clip() -> Vec<Vec<u8>> {
    let (w, h) = (160usize, 96usize);
    let mut enc = crate::video::h264::Live::new(w, h, 24, 2, 1000);
    let mut out = Vec::new();
    let mut seed = 0x2545_F491u32;
    for f in 0..6usize {
        let mut px = vec![0u32; w * h];
        for (i, p) in px.iter_mut().enumerate() {
            let (x, y) = (i % w, i / w);
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let n = (seed & 31) as usize;
            let r = (x * 255 / w + n) as u32 & 255;
            let g = (y * 255 / h + 2 * n) as u32 & 255;
            let mut b = ((x + y + f * 7) * 3) as u32 & 255;
            // A bright square that moves.
            if (x + 160 - f * 9) % 160 < 40 && (24..64).contains(&y) {
                b = 255 - (n as u32 * 3);
            }
            *p = 0xFF00_0000 | r << 16 | g << 8 | b;
        }
        let (nals, _, _) = enc.encode(&px, f == 0, None, false, &|n, run| {
            for k in 0..n {
                run(k)
            }
        });
        let mut sample = Vec::new();
        let mut put = |nal: &[u8]| {
            sample.extend_from_slice(&(nal.len() as u32).to_be_bytes());
            sample.extend_from_slice(nal);
        };
        if f == 0 {
            put(&enc.sps());
            put(&enc.pps());
        }
        for n in &nals {
            put(n);
        }
        out.push(sample);
    }
    out
}

/// The start-up test: the clip decoded by the engine and by Solon's decoder, each picture the
/// same. Tried with the swizzling the chip's registers say, then the other way.
pub fn self_test() -> Result<String, String> {
    let clip = test_clip();
    let mut sw = Decoder::new();
    for s in &clip {
        let _ = sw.decode_sample(s);
    }
    sw.flush();
    let mut want = Vec::new();
    while let Some(f) = sw.pop() {
        want.push(f);
    }
    if want.len() != clip.len() {
        return Err(format!("Solon's own decoder gave {} of {} test pictures", want.len(), clip.len()));
    }
    let said = SWIZZLE.load(Relaxed);
    let mut why = String::new();
    for swz in [said, !said] {
        let mut m = Mfx::new();
        m.swizzle = swz;
        let mut hw = Decoder::new();
        hw.accel = Some(Box::new(m));
        let t0 = crate::cpu::now_us();
        for s in &clip {
            let _ = hw.decode_sample(s);
        }
        hw.flush();
        let mut got = Vec::new();
        while let Some(f) = hw.pop() {
            got.push(f);
        }
        let us = crate::cpu::now_us() - t0;
        if hw.accel_failed || !intelgt::video_working() {
            return Err(String::from(if intelgt::video_working() { "decoding the test clip failed" } else { "it stopped decoding the test clip" }));
        }
        let wrong: Vec<(usize, (char, usize, usize))> = want.iter().zip(got.iter()).enumerate().filter_map(|(k, (a, b))| first_difference(a, b).map(|d| (k, d))).collect();
        if got.len() == want.len() && wrong.is_empty() {
            SWIZZLE.store(swz, Relaxed);
            return Ok(format!(
                "checked: {} pictures of a 160x96 test clip, 2 slices each, the same as Solon's own decoder's; {} us a picture; tiled memory {}swizzled{}",
                got.len(),
                us / got.len().max(1) as u64,
                if swz { "" } else { "not " },
                if swz != said { " (not as the registers said)" } else { "" }
            ));
        }
        why = match wrong.first() {
            Some(&(k, (p, x, y))) => format!("{} of {} test pictures differ from Solon's own decoder's (first: picture {}, {} at {},{}; swizzle {})", wrong.len(), got.len(), k, p, x, y, swz),
            None => format!("it gave {} of {} test pictures", got.len(), want.len()),
        };
        kprintln!("intelvd: {}", why);
    }
    Err(why)
}
