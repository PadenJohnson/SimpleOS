//! Theora video, the open format of Ogg video files (.ogv): Wikipedia's and Wikimedia
//! Commons' videos for years, and many made on Linux. Written from the Theora specification
//! (Xiph.Org, "Theora Specification", the VP3 format): the three headers (picture size, frame
//! rate; quantizers, loop filter limits and the 80 Huffman tables), and each frame's coded
//! blocks, macroblock modes, motion vectors (half-pixel, with the last two kept), per-block
//! quantizer choice, DCT tokens with end-of-block runs across blocks, DC prediction from the
//! neighbours, the VP3 inverse DCT, motion compensation from the previous or the golden frame,
//! and the loop filter. 4:2:0, 4:2:2 and 4:4:4 (shown as 4:2:0). Pictures come out exactly as
//! libtheora and FFmpeg decode them.
//!
//! Theora counts rows from the bottom: the planes here are kept that way, and turned the right
//! way up when a picture is handed out.

use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;

use super::dec::{Pic, VideoDec};
use crate::video::h264d::Frame;

/// Reads bits, most significant first; past the end reads zeros.
struct Br<'a> {
    d: &'a [u8],
    pos: usize,
}

impl Br<'_> {
    /// `n` bits (up to 32).
    fn read(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let i = self.pos >> 3;
        let mut v = 0u64;
        for k in 0..5 {
            v = v << 8 | *self.d.get(i + k).unwrap_or(&0) as u64;
        }
        let s = (self.pos & 7) as u32;
        self.pos += n as usize;
        ((v >> (40 - s - n)) & ((1u64 << n) - 1)) as u32
    }
    fn bit(&mut self) -> u32 {
        let b = self.d.get(self.pos >> 3).map_or(0, |&x| (x >> (7 - (self.pos & 7))) & 1);
        self.pos += 1;
        b as u32
    }
    /// The next 8 bits without moving.
    fn peek8(&self) -> u32 {
        let i = self.pos >> 3;
        let v = (*self.d.get(i).unwrap_or(&0) as u32) << 8 | *self.d.get(i + 1).unwrap_or(&0) as u32;
        (v >> (8 - (self.pos & 7))) & 0xFF
    }
}

fn ilog(x: u32) -> u32 {
    32 - x.leading_zeros()
}

// ---- Headers ----

/// What the identification header says.
#[derive(Clone, Copy, Debug)]
pub struct Ident {
    pub vrev: u8,
    /// The coded frame, in macroblocks (16 pixels).
    pub fmbw: usize,
    pub fmbh: usize,
    /// The picture inside it (its y offset counted from the bottom).
    pub picw: usize,
    pub pich: usize,
    pub picx: usize,
    pub picy: usize,
    pub frn: u32,
    pub frd: u32,
    /// Granule positions: bits for the frames since the last key frame.
    pub kfgshift: u32,
    /// 0: 4:2:0, 2: 4:2:2, 3: 4:4:4.
    pub pf: u32,
}

impl Ident {
    pub fn parse(d: &[u8]) -> Option<Ident> {
        if d.len() < 42 || d[0] != 0x80 || &d[1..7] != b"theora" {
            return None;
        }
        let mut b = Br { d: &d[7..], pos: 0 };
        let (vmaj, vmin, vrev) = (b.read(8), b.read(8), b.read(8));
        if vmaj != 3 || vmin != 2 {
            return None;
        }
        let fmbw = b.read(16) as usize;
        let fmbh = b.read(16) as usize;
        let picw = b.read(24) as usize;
        let pich = b.read(24) as usize;
        let picx = b.read(8) as usize;
        let picy = b.read(8) as usize;
        let frn = b.read(32);
        let frd = b.read(32);
        b.read(24); // pixel aspect ratio
        b.read(24);
        b.read(8); // colour space
        b.read(24); // bit rate
        b.read(6); // quality
        let kfgshift = b.read(5);
        let pf = b.read(2);
        let ok = fmbw > 0 && fmbh > 0 && fmbw <= 1024 && fmbh <= 1024 && picw + picx <= fmbw * 16 && pich + picy <= fmbh * 16 && pf != 1 && picw > 0 && pich > 0;
        ok.then_some(Ident { vrev: vrev as u8, fmbw, fmbh, picw, pich, picx, picy, frn: frn.max(1), frd: frd.max(1), kfgshift, pf })
    }
}

/// A Huffman table: the code tree, and its first 8 bits looked up at once.
struct Huff {
    /// Children: >= 0 another node, < 0 a token (-1 - token).
    nodes: Vec<[i16; 2]>,
    /// For each 8-bit start: (token, bits) for codes up to 8 bits, else (-1 - node, 8).
    fast: [(i16, u8); 256],
}

impl Huff {
    fn read(b: &mut Br) -> Option<Huff> {
        let mut nodes: Vec<[i16; 2]> = Vec::new();
        let mut leaves = 0;
        // Depth first: a 1 is a leaf (5-bit token), a 0 a node with two children.
        fn sub(b: &mut Br, nodes: &mut Vec<[i16; 2]>, depth: u32, leaves: &mut u32) -> Option<i16> {
            if depth > 32 || b.pos > b.d.len() * 8 {
                return None;
            }
            if b.bit() == 1 {
                *leaves += 1;
                if *leaves > 32 {
                    return None;
                }
                return Some(-1 - b.read(5) as i16);
            }
            let i = nodes.len();
            nodes.push([0, 0]);
            let l = sub(b, nodes, depth + 1, leaves)?;
            let r = sub(b, nodes, depth + 1, leaves)?;
            nodes[i] = [l, r];
            Some(i as i16)
        }
        let root = sub(b, &mut nodes, 0, &mut leaves)?;
        let mut fast = [(0i16, 0u8); 256];
        for (p, f) in fast.iter_mut().enumerate() {
            let mut n = root;
            let mut bits = 0u8;
            while n >= 0 && bits < 8 {
                n = nodes[n as usize][(p >> (7 - bits)) & 1];
                bits += 1;
            }
            *f = if n < 0 { (-1 - n, bits) } else { (-1 - n, 8) };
        }
        // (A tree of one leaf: its token, read with no bits.)
        if root < 0 {
            fast = [(-1 - root, 0); 256];
        }
        Some(Huff { nodes, fast })
    }

    fn decode(&self, b: &mut Br) -> u32 {
        let (v, bits) = self.fast[b.peek8() as usize];
        b.pos += bits as usize;
        if v >= 0 {
            return v as u32;
        }
        // Longer than 8 bits: on down the tree.
        let mut n = -1 - v;
        while n >= 0 {
            n = self.nodes[n as usize][b.bit() as usize];
        }
        (-1 - n) as u32
    }
}

/// What the setup header gives.
struct Setup {
    lflims: [u8; 64],
    /// Dequantization: [inter][plane][qi][coefficient, natural order].
    qmat: Vec<[u16; 64]>,
    huffs: Vec<Huff>,
}

impl Setup {
    fn parse(d: &[u8]) -> Option<Setup> {
        if d.len() < 7 || d[0] != 0x82 || &d[1..7] != b"theora" {
            return None;
        }
        let mut b = Br { d: &d[7..], pos: 0 };
        let n = b.read(3);
        let mut lflims = [0u8; 64];
        for l in lflims.iter_mut() {
            *l = b.read(n) as u8;
        }
        let n = b.read(4) + 1;
        let mut acscale = [0u32; 64];
        for a in acscale.iter_mut() {
            *a = b.read(n);
        }
        let n = b.read(4) + 1;
        let mut dcscale = [0u32; 64];
        for a in dcscale.iter_mut() {
            *a = b.read(n);
        }
        let nbms = b.read(9) as usize + 1;
        if nbms > 384 {
            return None;
        }
        let mut bms = vec![[0u32; 64]; nbms];
        for m in bms.iter_mut() {
            for v in m.iter_mut() {
                *v = b.read(8);
            }
        }
        // The quant ranges: for each (inter, plane), base matrices at points along qi.
        let mut sizes: [[Vec<u32>; 3]; 2] = Default::default();
        let mut bmis: [[Vec<usize>; 3]; 2] = Default::default();
        for qti in 0..2 {
            for pli in 0..3 {
                let newqr = if qti > 0 || pli > 0 { b.bit() } else { 1 };
                if newqr == 0 {
                    let rpqr = if qti > 0 { b.bit() } else { 0 };
                    let (qtj, plj) = if rpqr == 1 { (qti - 1, pli) } else { ((3 * qti + pli - 1) / 3, (pli + 2) % 3) };
                    sizes[qti][pli] = sizes[qtj][plj].clone();
                    bmis[qti][pli] = bmis[qtj][plj].clone();
                } else {
                    let nb = ilog(nbms as u32 - 1);
                    let mut qi = 0;
                    let mut bm = vec![b.read(nb) as usize];
                    let mut sz = Vec::new();
                    while qi < 63 {
                        let s = b.read(ilog(62 - qi)) + 1;
                        qi += s;
                        sz.push(s);
                        bm.push(b.read(nb) as usize);
                    }
                    if qi > 63 || bm.iter().any(|&i| i >= nbms) {
                        return None;
                    }
                    sizes[qti][pli] = sz;
                    bmis[qti][pli] = bm;
                }
            }
        }
        let mut huffs = Vec::with_capacity(80);
        for _ in 0..80 {
            huffs.push(Huff::read(&mut b)?);
        }
        if b.pos > b.d.len() * 8 {
            return None;
        }
        // The matrices for every qi.
        let mut qmat = vec![[0u16; 64]; 2 * 3 * 64];
        for qti in 0..2 {
            for pli in 0..3 {
                for qi in 0..64u32 {
                    let (sz, bm) = (&sizes[qti][pli], &bmis[qti][pli]);
                    let mut qri = 0;
                    let mut start = 0;
                    while qri + 1 < sz.len() && start + sz[qri] <= qi {
                        start += sz[qri];
                        qri += 1;
                    }
                    let end = start + sz[qri];
                    let (bmi, bmj) = (bm[qri], bm[qri + 1]);
                    let q = &mut qmat[(qti * 3 + pli) * 64 + qi as usize];
                    for ci in 0..64 {
                        let base = (2 * (end - qi) * bms[bmi][ci] + 2 * (qi - start) * bms[bmj][ci] + sz[qri]) / (2 * sz[qri]);
                        let qmin = match (ci == 0, qti == 0) {
                            (true, true) => 16,
                            (false, true) => 8,
                            (true, false) => 32,
                            (false, false) => 16,
                        };
                        let scale = if ci == 0 { dcscale[qi as usize] } else { acscale[qi as usize] };
                        q[ci] = (scale * base / 100 * 4).clamp(qmin, 4096) as u16;
                    }
                }
            }
        }
        Some(Setup { lflims, qmat, huffs })
    }
}

// ---- The frame layout ----

const MODE_INTER_NOMV: u8 = 0;
const MODE_INTRA: u8 = 1;
const MODE_INTER_MV: u8 = 2;
const MODE_INTER_MV_LAST: u8 = 3;
const MODE_INTER_MV_LAST2: u8 = 4;
const MODE_GOLDEN_NOMV: u8 = 5;
const MODE_GOLDEN_MV: u8 = 6;
const MODE_INTER_MV_FOUR: u8 = 7;

/// Which frame a mode predicts from: 0 none (intra), 1 the previous, 2 the golden one.
fn ref_of(mode: u8) -> u8 {
    match mode {
        MODE_INTRA => 0,
        MODE_GOLDEN_NOMV | MODE_GOLDEN_MV => 2,
        _ => 1,
    }
}

const MODE_ALPHABETS: [[u8; 8]; 6] = [[3, 4, 2, 0, 1, 5, 6, 7], [3, 4, 0, 2, 1, 5, 6, 7], [3, 2, 4, 0, 1, 5, 6, 7], [3, 2, 0, 4, 1, 5, 6, 7], [0, 3, 4, 2, 1, 5, 6, 7], [0, 5, 3, 4, 2, 1, 6, 7]];

/// The 16 blocks of a superblock in coded order (a Hilbert curve): (x, y) from the bottom left.
const HILBERT: [(usize, usize); 16] = [(0, 0), (1, 0), (1, 1), (0, 1), (0, 2), (0, 3), (1, 3), (1, 2), (2, 2), (2, 3), (3, 3), (3, 2), (3, 1), (2, 1), (2, 0), (3, 0)];

const ZIGZAG: [usize; 64] = [0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63];

/// DC prediction weights by which neighbours there are (down-left 8, down 4, down-right 2,
/// left 1): [down-left, down, down-right, left], out of 128.
const DC_WEIGHTS: [[i32; 4]; 16] = [
    [0, 0, 0, 0],
    [0, 0, 0, 128],
    [0, 0, 128, 0],
    [0, 0, 53, 75],
    [0, 128, 0, 0],
    [0, 64, 0, 64],
    [0, 128, 0, 0],
    [0, 0, 53, 75],
    [128, 0, 0, 0],
    [0, 0, 0, 128],
    [64, 0, 64, 0],
    [0, 0, 53, 75],
    [0, 128, 0, 0],
    [-104, 116, 0, 116],
    [24, 80, 24, 0],
    [-104, 116, 0, 116],
];

/// A plane's size in pixels and blocks, and where its blocks start in the frame's list.
#[derive(Clone, Copy)]
struct Plane {
    w: usize,
    h: usize,
    bw: usize,
    bh: usize,
    base: usize,
}

/// The frame's layout, worked out once from the identification header.
struct Layout {
    planes: [Plane; 3],
    nblocks: usize,
    /// Every block in coded order (superblocks bottom to top, each in Hilbert order).
    coded_order: Vec<u32>,
    /// How many blocks each superblock has (in coded order, all planes).
    sb_blocks: Vec<u8>,
    /// Macroblocks in coded order: their (x, y).
    mb_order: Vec<(u16, u16)>,
    /// Chroma subsampling: (x shift, y shift).
    cshift: (usize, usize),
}

impl Layout {
    fn new(id: &Ident) -> Layout {
        let (sx, sy) = match id.pf {
            0 => (1, 1),
            2 => (1, 0),
            _ => (0, 0),
        };
        let (lw, lh) = (id.fmbw * 16, id.fmbh * 16);
        let mut planes = [Plane { w: lw, h: lh, bw: lw / 8, bh: lh / 8, base: 0 }; 3];
        for p in 1..3 {
            let (w, h) = (lw >> sx, lh >> sy);
            planes[p] = Plane { w, h, bw: w / 8, bh: h / 8, base: planes[p - 1].base + planes[p - 1].bw * planes[p - 1].bh };
        }
        let nblocks = planes[2].base + planes[2].bw * planes[2].bh;
        let mut coded_order = Vec::with_capacity(nblocks);
        let mut sb_blocks = Vec::new();
        for pl in &planes {
            for sby in 0..pl.bh.div_ceil(4) {
                for sbx in 0..pl.bw.div_ceil(4) {
                    let mut n = 0;
                    for &(hx, hy) in &HILBERT {
                        let (x, y) = (sbx * 4 + hx, sby * 4 + hy);
                        if x < pl.bw && y < pl.bh {
                            coded_order.push((pl.base + y * pl.bw + x) as u32);
                            n += 1;
                        }
                    }
                    sb_blocks.push(n);
                }
            }
        }
        // Macroblocks: by luma superblock, each one's four in a U (bottom left, top left, top
        // right, bottom right).
        let mut mb_order = Vec::with_capacity(id.fmbw * id.fmbh);
        for sby in 0..id.fmbh.div_ceil(2) {
            for sbx in 0..id.fmbw.div_ceil(2) {
                for (dx, dy) in [(0, 0), (0, 1), (1, 1), (1, 0)] {
                    let (x, y) = (sbx * 2 + dx, sby * 2 + dy);
                    if x < id.fmbw && y < id.fmbh {
                        mb_order.push((x as u16, y as u16));
                    }
                }
            }
        }
        Layout { planes, nblocks, coded_order, sb_blocks, mb_order, cshift: (sx, sy) }
    }

    /// A block's plane, and its (x, y) in blocks.
    fn where_is(&self, bi: usize) -> (usize, usize, usize) {
        let p = if bi >= self.planes[2].base {
            2
        } else if bi >= self.planes[1].base {
            1
        } else {
            0
        };
        let pl = &self.planes[p];
        let k = bi - pl.base;
        (p, k % pl.bw, k / pl.bw)
    }

    /// The macroblock a block belongs to (its x, y).
    fn mb_of(&self, p: usize, bx: usize, by: usize) -> (usize, usize) {
        if p == 0 {
            (bx / 2, by / 2)
        } else {
            (bx >> (1 - self.cshift.0), by >> (1 - self.cshift.1))
        }
    }
}

// ---- Run-length coded flags ----

fn long_run(b: &mut Br, n: usize, out: &mut Vec<bool>) {
    out.clear();
    if n == 0 {
        return;
    }
    let mut bit = b.bit() != 0;
    loop {
        let (start, extra) = if b.bit() == 0 {
            (1, 0)
        } else if b.bit() == 0 {
            (2, 1)
        } else if b.bit() == 0 {
            (4, 1)
        } else if b.bit() == 0 {
            (6, 2)
        } else if b.bit() == 0 {
            (10, 3)
        } else if b.bit() == 0 {
            (18, 4)
        } else {
            (34, 12)
        };
        let run = start + b.read(extra) as usize;
        for _ in 0..run.min(n - out.len()) {
            out.push(bit);
        }
        if out.len() >= n || b.pos > b.d.len() * 8 + 64 {
            out.resize(n, false);
            return;
        }
        bit = if run == 4129 { b.bit() != 0 } else { !bit };
    }
}

fn short_run(b: &mut Br, n: usize, out: &mut Vec<bool>) {
    out.clear();
    if n == 0 {
        return;
    }
    let mut bit = b.bit() != 0;
    loop {
        let (start, extra) = if b.bit() == 0 {
            (1, 1)
        } else if b.bit() == 0 {
            (3, 1)
        } else if b.bit() == 0 {
            (5, 1)
        } else if b.bit() == 0 {
            (7, 2)
        } else if b.bit() == 0 {
            (11, 2)
        } else {
            (15, 4)
        };
        let run = start + b.read(extra) as usize;
        for _ in 0..run.min(n - out.len()) {
            out.push(bit);
        }
        if out.len() >= n || b.pos > b.d.len() * 8 + 64 {
            out.resize(n, false);
            return;
        }
        bit = !bit;
    }
}

fn mv_component(b: &mut Br, raw: bool) -> i32 {
    if raw {
        let m = b.read(5) as i32;
        return if b.bit() == 1 { -m } else { m };
    }
    let (m, signed) = match b.read(3) {
        0 => return 0,
        1 => return 1,
        2 => return -1,
        3 => (2, true),
        4 => (3, true),
        5 => (4 + b.read(2) as i32, true),
        6 => (8 + b.read(3) as i32, true),
        _ => (16 + b.read(4) as i32, true),
    };
    if signed && b.bit() == 1 {
        -m
    } else {
        m
    }
}

/// Rounds a sum of `1 << sh` motion vectors to their average, halves away from zero.
fn avg_mv(a: i32, sh: u32) -> i32 {
    if a > 0 {
        (a + (1 << (sh - 1))) >> sh
    } else {
        (a + (1 << (sh - 1)) - 1) >> sh
    }
}

// ---- The inverse DCT (VP3's) ----

const C1: i32 = 64277;
const C2: i32 = 60547;
const C3: i32 = 54491;
const C4: i32 = 46341;
const C5: i32 = 36410;
const C6: i32 = 25080;
const C7: i32 = 12785;

fn m(a: i32, b: i32) -> i32 {
    a.wrapping_mul(b) >> 16
}

/// One row or column: 8 values `x[o + k * s]` in place, `add` added to the even part (the
/// rounding of the second pass), then shifted right by `sh`.
fn idct1(x: &mut [i32; 64], o: usize, s: usize, add: i32, sh: u32) {
    let i = |k: usize| o + k * s;
    let (x0, x1, x2, x3, x4, x5, x6, x7) = (x[i(0)], x[i(1)], x[i(2)], x[i(3)], x[i(4)], x[i(5)], x[i(6)], x[i(7)]);
    let a = m(C1, x1).wrapping_add(m(C7, x7));
    let b = m(C7, x1).wrapping_sub(m(C1, x7));
    let c = m(C3, x3).wrapping_add(m(C5, x5));
    let d = m(C3, x5).wrapping_sub(m(C5, x3));
    let ad = m(C4, a.wrapping_sub(c));
    let bd = m(C4, b.wrapping_sub(d));
    let cd = a.wrapping_add(c);
    let dd = b.wrapping_add(d);
    let e = m(C4, x0.wrapping_add(x4)).wrapping_add(add);
    let f = m(C4, x0.wrapping_sub(x4)).wrapping_add(add);
    let g = m(C2, x2).wrapping_add(m(C6, x6));
    let h = m(C6, x2).wrapping_sub(m(C2, x6));
    let ed = e.wrapping_sub(g);
    let gd = e.wrapping_add(g);
    let add_ = f.wrapping_add(ad);
    let bdd = bd.wrapping_sub(h);
    let fd = f.wrapping_sub(ad);
    let hd = bd.wrapping_add(h);
    x[i(0)] = gd.wrapping_add(cd) >> sh;
    x[i(7)] = gd.wrapping_sub(cd) >> sh;
    x[i(1)] = add_.wrapping_add(hd) >> sh;
    x[i(2)] = add_.wrapping_sub(hd) >> sh;
    x[i(3)] = ed.wrapping_add(dd) >> sh;
    x[i(4)] = ed.wrapping_sub(dd) >> sh;
    x[i(5)] = fd.wrapping_add(bdd) >> sh;
    x[i(6)] = fd.wrapping_sub(bdd) >> sh;
}

/// The 2-D inverse DCT of dequantized coefficients (natural order, row by row from the
/// bottom); the residual comes back in `x`.
fn idct(x: &mut [i32; 64]) {
    // Rows (each kept to 16 bits, as the reference decoder stores them), then columns.
    for r in 0..8 {
        if x[r * 8..r * 8 + 8].iter().any(|&v| v != 0) {
            idct1(x, r * 8, 1, 0, 0);
            for v in &mut x[r * 8..r * 8 + 8] {
                *v = *v as i16 as i32;
            }
        }
    }
    for c in 0..8 {
        idct1(x, c, 8, 8, 4);
    }
}

// ---- The decoder ----

pub struct TheoraDec {
    id: Option<Ident>,
    setup: Option<Setup>,
    lay: Option<Layout>,
    /// The frame being made, the previous one and the golden one (the last key frame): the
    /// three planes, rows from the bottom.
    cur: [Vec<u8>; 3],
    last: [Vec<u8>; 3],
    golden: [Vec<u8>; 3],
    have_key: bool,
    out: VecDeque<Frame>,
    // Per block, reused from frame to frame.
    coded: Vec<bool>,
    modes: Vec<u8>,
    mvs: Vec<(i32, i32)>,
    qii: Vec<u8>,
    coeffs: Vec<[i16; 64]>,
    ncoeffs: Vec<u8>,
    mb_modes: Vec<u8>,
}

impl TheoraDec {
    /// `headers`: the three header packets, laced the Xiph way (a count, then the first two
    /// lengths, as Matroska stores them).
    pub fn new(headers: &[u8]) -> TheoraDec {
        let mut d = TheoraDec {
            id: None,
            setup: None,
            lay: None,
            cur: Default::default(),
            last: Default::default(),
            golden: Default::default(),
            have_key: false,
            out: VecDeque::new(),
            coded: Vec::new(),
            modes: Vec::new(),
            mvs: Vec::new(),
            qii: Vec::new(),
            coeffs: Vec::new(),
            ncoeffs: Vec::new(),
            mb_modes: Vec::new(),
        };
        for h in split_xiph(headers) {
            d.header(h);
        }
        d
    }

    fn header(&mut self, h: &[u8]) {
        match h.first() {
            Some(0x80) => {
                if let Some(id) = Ident::parse(h) {
                    let lay = Layout::new(&id);
                    for p in 0..3 {
                        let n = lay.planes[p].w * lay.planes[p].h;
                        self.cur[p] = vec![0; n];
                        self.last[p] = vec![0; n];
                        self.golden[p] = vec![0; n];
                    }
                    let nb = lay.nblocks;
                    self.coded = vec![false; nb];
                    self.modes = vec![0; nb];
                    self.mvs = vec![(0, 0); nb];
                    self.qii = vec![0; nb];
                    self.coeffs = vec![[0; 64]; nb];
                    self.ncoeffs = vec![0; nb];
                    self.mb_modes = vec![0; id.fmbw * id.fmbh];
                    self.id = Some(id);
                    self.lay = Some(lay);
                }
            }
            Some(0x82) => self.setup = Setup::parse(h),
            _ => {}
        }
    }

    pub fn ident(&self) -> Option<Ident> {
        self.id
    }

    fn frame(&mut self, d: &[u8]) -> Option<()> {
        let id = self.id?;
        let setup = self.setup.take()?;
        let Some(lay) = self.lay.take() else {
            self.setup = Some(setup);
            return None;
        };
        let r = self.frame_with(d, &id, &setup, &lay);
        self.setup = Some(setup);
        self.lay = Some(lay);
        r
    }

    fn frame_with(&mut self, d: &[u8], id: &Ident, setup: &Setup, lay: &Layout) -> Option<()> {
        let id = *id;
        if d.is_empty() {
            // A dropped frame: the previous one again.
            if self.have_key {
                self.output_from_last(&id, lay);
            }
            return Some(());
        }
        if d[0] & 0x80 != 0 {
            return None; // a header
        }
        let mut b = Br { d, pos: 1 };
        let intra = b.bit() == 0;
        let mut qis = [0u32; 3];
        let mut nqis = 1usize;
        qis[0] = b.read(6);
        if b.bit() == 1 {
            qis[1] = b.read(6);
            nqis = 2;
            if b.bit() == 1 {
                qis[2] = b.read(6);
                nqis = 3;
            }
        }
        if intra {
            b.read(3);
        } else if !self.have_key {
            return None;
        }
        let nb = lay.nblocks;

        // Which blocks are coded.
        let mut bits = Vec::new();
        if intra {
            self.coded.fill(true);
        } else {
            let nsbs = lay.sb_blocks.len();
            let mut partial = Vec::new();
            long_run(&mut b, nsbs, &mut partial);
            let nfull = partial.iter().filter(|&&p| !p).count();
            let mut full = Vec::new();
            long_run(&mut b, nfull, &mut full);
            let npart: usize = lay.sb_blocks.iter().zip(&partial).filter(|(_, &p)| p).map(|(&n, _)| n as usize).sum();
            short_run(&mut b, npart, &mut bits);
            let (mut k, mut fi, mut bi_) = (0, 0, 0);
            for (s, &n) in lay.sb_blocks.iter().enumerate() {
                let whole = if partial[s] {
                    None
                } else {
                    fi += 1;
                    Some(full[fi - 1])
                };
                for _ in 0..n {
                    let bi = lay.coded_order[k] as usize;
                    self.coded[bi] = match whole {
                        Some(f) => f,
                        None => {
                            bi_ += 1;
                            bits[bi_ - 1]
                        }
                    };
                    k += 1;
                }
            }
        }

        // Macroblock modes.
        let fmbw = id.fmbw;
        let luma = |x: usize, y: usize| -> [usize; 4] {
            let bw = lay.planes[0].bw;
            let b0 = y * 2 * bw + x * 2;
            [b0, b0 + 1, b0 + bw, b0 + bw + 1]
        };
        if intra {
            self.mb_modes.fill(MODE_INTRA);
        } else {
            let scheme = b.read(3) as usize;
            let mut alphabet = [0u8; 8];
            if scheme == 0 {
                for mode in 0..8u8 {
                    alphabet[b.read(3) as usize] = mode;
                }
            } else if scheme < 7 {
                alphabet = MODE_ALPHABETS[scheme - 1];
            }
            for &(x, y) in &lay.mb_order {
                let (x, y) = (x as usize, y as usize);
                let any = luma(x, y).iter().any(|&bi| self.coded[bi]);
                self.mb_modes[y * fmbw + x] = if !any {
                    MODE_INTER_NOMV
                } else if scheme == 7 {
                    b.read(3) as u8
                } else {
                    let mut i = 0;
                    while i < 7 && b.bit() == 1 {
                        i += 1;
                    }
                    alphabet[i]
                };
            }
        }

        // Motion vectors, and each block's mode.
        let (sx, sy) = lay.cshift;
        let chroma_blocks = |x: usize, y: usize| -> Vec<(usize, usize, usize)> {
            // (plane, bx, by) of the macroblock's chroma blocks.
            let mut v = Vec::new();
            for p in 1..3 {
                for cy in 0..(2 >> sy) {
                    for cx in 0..(2 >> sx) {
                        v.push((p, x * (2 >> sx) + cx, y * (2 >> sy) + cy));
                    }
                }
            }
            v
        };
        let raw = !intra && b.bit() == 1;
        let (mut last1, mut last2) = ((0i32, 0i32), (0i32, 0i32));
        for &(x, y) in &lay.mb_order {
            let (x, y) = (x as usize, y as usize);
            let mode = self.mb_modes[y * fmbw + x];
            let lb = luma(x, y);
            let mut lmv = [(0i32, 0i32); 4];
            if !intra {
                match mode {
                    MODE_INTER_MV_FOUR => {
                        let mut lastc = None;
                        for (k, &bi) in lb.iter().enumerate() {
                            if self.coded[bi] {
                                let mx = mv_component(&mut b, raw);
                                let my = mv_component(&mut b, raw);
                                lmv[k] = (mx, my);
                                lastc = Some(lmv[k]);
                            }
                        }
                        if let Some(l) = lastc {
                            last2 = last1;
                            last1 = l;
                        }
                    }
                    MODE_GOLDEN_MV => {
                        let mx = mv_component(&mut b, raw);
                        let my = mv_component(&mut b, raw);
                        lmv = [(mx, my); 4];
                    }
                    MODE_INTER_MV => {
                        let mx = mv_component(&mut b, raw);
                        let my = mv_component(&mut b, raw);
                        lmv = [(mx, my); 4];
                        last2 = last1;
                        last1 = (mx, my);
                    }
                    MODE_INTER_MV_LAST => lmv = [last1; 4],
                    MODE_INTER_MV_LAST2 => {
                        lmv = [last2; 4];
                        last2 = last1;
                        last1 = lmv[0];
                    }
                    _ => {}
                }
            }
            for (k, &bi) in lb.iter().enumerate() {
                self.modes[bi] = mode;
                self.mvs[bi] = lmv[k];
            }
            for (p, cx, cy) in chroma_blocks(x, y) {
                let pl = &lay.planes[p];
                let bi = pl.base + cy * pl.bw + cx;
                self.modes[bi] = mode;
                self.mvs[bi] = if mode != MODE_INTER_MV_FOUR {
                    lmv[0]
                } else {
                    match (sx, sy) {
                        (1, 1) => {
                            let s = lmv.iter().fold((0, 0), |a, v| (a.0 + v.0, a.1 + v.1));
                            (avg_mv(s.0, 2), avg_mv(s.1, 2))
                        }
                        (1, 0) => {
                            let r = (cy - y * 2) * 2;
                            (avg_mv(lmv[r].0 + lmv[r + 1].0, 1), avg_mv(lmv[r].1 + lmv[r + 1].1, 1))
                        }
                        _ => lmv[(cy - y * 2) * 2 + (cx - x * 2)],
                    }
                };
            }
        }

        // Each coded block's quantizer choice.
        self.qii.fill(0);
        let coded_list: Vec<u32> = lay.coded_order.iter().copied().filter(|&bi| self.coded[bi as usize]).collect();
        for q in 0..nqis.saturating_sub(1) {
            let n = coded_list.iter().filter(|&&bi| self.qii[bi as usize] == q as u8).count();
            long_run(&mut b, n, &mut bits);
            let mut k = 0;
            for &bi in &coded_list {
                if self.qii[bi as usize] == q as u8 {
                    if bits[k] {
                        self.qii[bi as usize] += 1;
                    }
                    k += 1;
                }
            }
        }

        // The DCT tokens: coefficient by coefficient, through every coded block in coded
        // order, with end-of-block runs that run on across blocks.
        for &bi in &coded_list {
            self.coeffs[bi as usize] = [0; 64];
            self.ncoeffs[bi as usize] = 0;
        }
        let mut tis = vec![0u8; coded_list.len()];
        let mut eobs = 0usize;
        let (mut hl, mut hc) = (0usize, 0usize);
        let cbase = lay.planes[1].base as u32;
        for ti in 0..64usize {
            if ti <= 1 {
                hl = b.read(4) as usize;
                hc = b.read(4) as usize;
            }
            let group = match ti {
                0 => 0,
                1..=5 => 1,
                6..=14 => 2,
                15..=27 => 3,
                _ => 4,
            };
            for (k, &bi) in coded_list.iter().enumerate() {
                if tis[k] as usize != ti {
                    continue;
                }
                let bi = bi as usize;
                self.ncoeffs[bi] = ti as u8;
                if eobs > 0 {
                    tis[k] = 64;
                    eobs -= 1;
                    continue;
                }
                let h = &setup.huffs[group * 16 + if (bi as u32) < cbase { hl } else { hc }];
                let token = h.decode(&mut b);
                let c = &mut self.coeffs[bi];
                let (run, val): (usize, i32) = match token {
                    0..=6 => {
                        let n = match token {
                            0 => 1,
                            1 => 2,
                            2 => 3,
                            3 => 4 + b.read(2) as usize,
                            4 => 8 + b.read(3) as usize,
                            5 => 16 + b.read(4) as usize,
                            _ => match b.read(12) as usize {
                                0 => usize::MAX,
                                n => n,
                            },
                        };
                        tis[k] = 64;
                        eobs = n - 1;
                        continue;
                    }
                    7 => (b.read(3) as usize + 1, 0),
                    8 => (b.read(6) as usize + 1, 0),
                    9 => (0, 1),
                    10 => (0, -1),
                    11 => (0, 2),
                    12 => (0, -2),
                    13..=16 => {
                        let mag = token as i32 - 10;
                        (0, if b.bit() == 1 { -mag } else { mag })
                    }
                    17..=22 => {
                        // The sign, then the magnitude's extra bits.
                        let (nb, base) = [(1, 7), (2, 9), (3, 13), (4, 21), (5, 37), (9, 69)][token as usize - 17];
                        let neg = b.bit() == 1;
                        let mag = base + b.read(nb) as i32;
                        (0, if neg { -mag } else { mag })
                    }
                    23..=29 => {
                        let neg = b.bit() == 1;
                        let run = match token {
                            28 => 6 + b.read(2) as usize,
                            29 => 10 + b.read(3) as usize,
                            t => t as usize - 22,
                        };
                        (run, if neg { -1 } else { 1 })
                    }
                    _ => {
                        let neg = b.bit() == 1;
                        let mag = 2 + b.bit() as i32;
                        let run = if token == 30 { 1 } else { 2 + b.read(1) as usize };
                        (run, if neg { -mag } else { mag })
                    }
                };
                // Tokens 7 and 8 are all zeros; the rest end on a coefficient.
                let at = ti + if matches!(token, 7 | 8) { run - 1 } else { run };
                if at > 63 {
                    tis[k] = 64;
                    continue;
                }
                c[at] = val as i16;
                tis[k] = (at + 1) as u8;
            }
        }

        // DC prediction, plane by plane in raster order.
        for p in 0..3 {
            let pl = lay.planes[p];
            let mut last = [0i32; 3];
            for by in 0..pl.bh {
                for bx in 0..pl.bw {
                    let bi = pl.base + by * pl.bw + bx;
                    if !self.coded[bi] {
                        continue;
                    }
                    let rf = ref_of(self.modes[bi]);
                    let mut have = 0usize;
                    let mut v = [0i32; 4];
                    let mut look = |n: usize, bitv: usize, slot: usize, have: &mut usize| {
                        if self.coded[n] && ref_of(self.modes[n]) == rf {
                            *have |= bitv;
                            v[slot] = self.coeffs[n][0] as i32;
                        }
                    };
                    if bx > 0 {
                        look(bi - 1, 1, 3, &mut have);
                    }
                    if by > 0 {
                        if bx > 0 {
                            look(bi - pl.bw - 1, 8, 0, &mut have);
                        }
                        look(bi - pl.bw, 4, 1, &mut have);
                        if bx + 1 < pl.bw {
                            look(bi - pl.bw + 1, 2, 2, &mut have);
                        }
                    }
                    let pred = if have == 0 {
                        last[rf as usize]
                    } else {
                        let w = &DC_WEIGHTS[have];
                        let mut pr = (w[0] * v[0] + w[1] * v[1] + w[2] * v[2] + w[3] * v[3]) / 128;
                        if have & 13 == 13 {
                            if (pr - v[1]).abs() > 128 {
                                pr = v[1];
                            } else if (pr - v[3]).abs() > 128 {
                                pr = v[3];
                            } else if (pr - v[0]).abs() > 128 {
                                pr = v[0];
                            }
                        }
                        pr
                    };
                    let dc = (self.coeffs[bi][0] as i32 + pred) as i16;
                    self.coeffs[bi][0] = dc;
                    last[rf as usize] = dc as i32;
                }
            }
        }

        // Rebuild each block.
        let qbase = |inter: usize, p: usize, qi: u32| (inter * 3 + p) * 64 + qi as usize;
        for p in 0..3 {
            let pl = lay.planes[p];
            let (dx, dy) = if p == 0 { (2, 2) } else { (2 << sx, 2 << sy) };
            for by in 0..pl.bh {
                for bx in 0..pl.bw {
                    let bi = pl.base + by * pl.bw + bx;
                    let (x0, y0) = (bx * 8, by * 8);
                    if !self.coded[bi] {
                        for r in 0..8 {
                            let o = (y0 + r) * pl.w + x0;
                            self.cur[p][o..o + 8].copy_from_slice(&self.last[p][o..o + 8]);
                        }
                        continue;
                    }
                    let mode = self.modes[bi];
                    let inter = (mode != MODE_INTRA) as usize;
                    // The residual.
                    let mut res = [0i32; 64];
                    let c = &self.coeffs[bi];
                    let q = &setup.qmat[qbase(inter, p, qis[self.qii[bi] as usize])];
                    let dcq = setup.qmat[qbase(inter, p, qis[0])][0] as i32;
                    if self.ncoeffs[bi] < 2 {
                        let v = (c[0] as i32 * dcq + 15) >> 5;
                        res = [v; 64];
                    } else {
                        res[0] = (c[0] as i32 * dcq) as i16 as i32;
                        for zz in 1..64 {
                            if c[zz] != 0 {
                                let ci = ZIGZAG[zz];
                                res[ci] = (c[zz] as i32 * q[ci] as i32) as i16 as i32;
                            }
                        }
                        idct(&mut res);
                    }
                    // The prediction, and the two put together.
                    let w = pl.w;
                    if mode == MODE_INTRA {
                        for r in 0..8 {
                            let o = (y0 + r) * w + x0;
                            for k in 0..8 {
                                self.cur[p][o + k] = (res[r * 8 + k] + 128).clamp(0, 255) as u8;
                            }
                        }
                    } else {
                        let refp = if ref_of(mode) == 2 { &self.golden[p] } else { &self.last[p] };
                        let pred = predict(refp, pl.w, pl.h, x0, y0, self.mvs[bi], dx, dy);
                        for r in 0..8 {
                            let o = (y0 + r) * w + x0;
                            for k in 0..8 {
                                self.cur[p][o + k] = (pred[r * 8 + k] as i32 + res[r * 8 + k]).clamp(0, 255) as u8;
                            }
                        }
                    }
                }
            }
        }

        // The loop filter, over the edges of coded blocks.
        let lim = setup.lflims[qis[0] as usize] as i32;
        if lim > 0 {
            for p in 0..3 {
                let pl = lay.planes[p];
                let buf = &mut self.cur[p];
                for by in 0..pl.bh {
                    for bx in 0..pl.bw {
                        let bi = pl.base + by * pl.bw + bx;
                        if !self.coded[bi] {
                            continue;
                        }
                        let (x0, y0) = (bx * 8, by * 8);
                        if bx > 0 {
                            filter_edge(buf, (y0 * pl.w + x0) as isize, 1, pl.w as isize, lim);
                        }
                        if by > 0 {
                            filter_edge(buf, (y0 * pl.w + x0) as isize, pl.w as isize, 1, lim);
                        }
                        if bx + 1 < pl.bw && !self.coded[bi + 1] {
                            filter_edge(buf, (y0 * pl.w + x0 + 8) as isize, 1, pl.w as isize, lim);
                        }
                        if by + 1 < pl.bh && !self.coded[bi + pl.bw] {
                            filter_edge(buf, ((y0 + 8) * pl.w + x0) as isize, pl.w as isize, 1, lim);
                        }
                    }
                }
            }
        }

        // The new frame is the one to predict from next; a key frame is also the golden one.
        core::mem::swap(&mut self.cur, &mut self.last);
        if intra {
            for p in 0..3 {
                self.golden[p].copy_from_slice(&self.last[p]);
            }
            self.have_key = true;
        }
        let _ = nb;
        self.output_from_last(&id, lay);
        Some(())
    }

    /// Hand out the last frame: the picture's part, the right way up, as 4:2:0.
    fn output_from_last(&mut self, id: &Ident, lay: &Layout) {
        let (w, h) = (id.picw, id.pich);
        let (ow, oh) = ((w + 1) & !1, (h + 1) & !1);
        let mut y = vec![0u8; ow * oh];
        let mut u = vec![128u8; ow * oh / 4];
        let mut v = vec![128u8; ow * oh / 4];
        let top = id.picy + h - 1;
        let lw = lay.planes[0].w;
        for r in 0..h {
            let src = (top - r) * lw + id.picx;
            y[r * ow..r * ow + w].copy_from_slice(&self.last[0][src..src + w]);
        }
        let (sx, sy) = lay.cshift;
        let cw = lay.planes[1].w;
        let (ocw, och) = (w.div_ceil(2), h.div_ceil(2));
        for r in 0..och {
            for c in 0..ocw {
                // The chroma sample under each 2x2 of picture pixels (averaged when the
                // chroma isn't subsampled that way).
                let ly = top.saturating_sub(r * 2);
                let lx = id.picx + c * 2;
                let mut su = 0u32;
                let mut sv = 0u32;
                let mut n = 0u32;
                for (ddx, ddy) in [(0usize, 0usize), (1, 0), (0, 1), (1, 1)] {
                    if (ddx == 1 && sx == 1) || (ddy == 1 && sy == 1) {
                        continue;
                    }
                    let (px, py) = ((lx + ddx) >> sx, ly.saturating_sub(ddy) >> sy);
                    su += self.last[1][py * cw + px] as u32;
                    sv += self.last[2][py * cw + px] as u32;
                    n += 1;
                }
                u[r * (ow / 2) + c] = ((su + n / 2) / n) as u8;
                v[r * (ow / 2) + c] = ((sv + n / 2) / n) as u8;
            }
        }
        self.out.push_back(Frame { width: w, height: h, y, u, v, stride: ow, crop_x: 0, crop_y: 0, bt709: false, full_range: false, poc: 0 });
    }
}

/// The 8x8 prediction from a reference plane, moved by `mv` (half pixels for luma; `dx`, `dy`
/// are 2 for a full-size axis and 4 for a subsampled one): two pixels averaged (rounding
/// down) along the vector where it falls between pixels. Outside the plane, its edge repeats.
fn predict(refp: &[u8], w: usize, h: usize, x0: usize, y0: usize, mv: (i32, i32), dx: i32, dy: i32) -> [u8; 64] {
    let (ix, iy) = (mv.0 / dx, mv.1 / dy);
    let (hx, hy) = (mv.0 % dx != 0, mv.1 % dy != 0);
    let (sgx, sgy) = (mv.0.signum(), mv.1.signum());
    let mut out = [0u8; 64];
    let (w, h) = (w as i32, h as i32);
    let ax = x0 as i32 + ix;
    let ay = y0 as i32 + iy;
    let bx = ax + if hx { sgx } else { 0 };
    let by = ay + if hy { sgy } else { 0 };
    let inside = ax.min(bx) >= 0 && ay.min(by) >= 0 && ax.max(bx) + 8 <= w && ay.max(by) + 8 <= h;
    let px = |x: i32, y: i32| -> u32 {
        if inside {
            refp[(y * w + x) as usize] as u32
        } else {
            refp[(y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize] as u32
        }
    };
    for r in 0..8 {
        for c in 0..8 {
            let a = px(ax + c, ay + r);
            out[(r * 8 + c) as usize] = if hx || hy { ((a + px(bx + c, by + r)) >> 1) as u8 } else { a as u8 };
        }
    }
    out
}

/// The loop filter across one block edge: 8 lines, each `step` apart, crossing the edge at
/// `at` in the direction `across` (the two pixels on each side looked at).
fn filter_edge(buf: &mut [u8], at: isize, across: isize, step: isize, lim: i32) {
    for k in 0..8 {
        let o = at + k * step;
        let p = |d: isize| buf[(o + d * across) as usize] as i32;
        let f = (p(-2) - p(1)) + 3 * (p(0) - p(-1));
        let r = (f + 4) >> 3;
        let l = if r <= -2 * lim || r >= 2 * lim {
            0
        } else if r <= -lim {
            -2 * lim - r
        } else if r >= lim {
            2 * lim - r
        } else {
            r
        };
        let (a, b) = ((o - across) as usize, o as usize);
        buf[a] = (buf[a] as i32 + l).clamp(0, 255) as u8;
        buf[b] = (buf[b] as i32 - l).clamp(0, 255) as u8;
    }
}

/// The header packets from Xiph lacing (a count less one, then all but the last length in
/// pieces of up to 255).
pub fn split_xiph(d: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let Some(&n) = d.first() else { return out };
    let n = n as usize + 1;
    let mut p = 1;
    let mut lens = Vec::new();
    for _ in 0..n - 1 {
        let mut l = 0;
        while let Some(&x) = d.get(p) {
            p += 1;
            l += x as usize;
            if x < 255 {
                break;
            }
        }
        lens.push(l);
    }
    for l in lens {
        if p + l > d.len() {
            return out;
        }
        out.push(&d[p..p + l]);
        p += l;
    }
    out.push(&d[p.min(d.len())..]);
    out
}

impl VideoDec for TheoraDec {
    fn decode(&mut self, data: &[u8]) {
        // (Headers may also come as packets, as from Ogg before the first frame.)
        if data.first().is_some_and(|&b| b & 0x80 != 0) {
            self.header(data);
            return;
        }
        let _ = self.frame(data);
    }
    fn pop(&mut self) -> Option<Pic> {
        self.out.pop_front().map(Pic::Yuv)
    }
    fn flush(&mut self) {}
    fn reset(&mut self) {
        self.out.clear();
        self.have_key = false;
    }
}
