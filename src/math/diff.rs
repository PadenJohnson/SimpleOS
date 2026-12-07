//! What changed between two pictures, found once and shared: the picture cut into tiles of
//! 16 by 16 pixels (a video coder's macroblock), a map of which tiles changed, the runs of
//! changed tiles as rectangles, and fingerprints of areas.
//!
//! - `TileMap`: which tiles changed (a bit each), marked by pixel rows or rectangles, merged
//!   from several sources, read back as rectangles.
//! - `same`: two runs of pixels compared eight at a time (every word looked at, no early
//!   stop: the compiler turns it into the vector registers' XOR and OR, SSE2 or NEON).
//! - `changed_tiles`: two pictures compared tile by tile into a map.
//! - `Hasher`, `signature` and `tile_signatures`: a 64-bit fingerprint of an area, four
//!   independent chains (a multiply and a turn each); every tile's in one pass. A fingerprint a tile
//!   (65 KB for a 1080p screen) stands in for a copy of the last picture (8 MB): the picture
//!   is read once, not twice. Two different areas share one with odds of about 1 in 2^64.
//!
//! The desktop works out a frame's map once, as a by-product of the screen's comparison with
//! what it sent last (`screen.rs`), and the second monitor and the Recording Studio use it
//! instead of looking at the whole screen again.

use alloc::vec;
use alloc::vec::Vec;

/// A tile's side, in pixels.
pub const TILE: usize = 16;

/// Which tiles of a w x h picture changed.
#[derive(Clone, Debug, PartialEq)]
pub struct TileMap {
    pub w: usize,
    pub h: usize,
    pub cols: usize,
    pub rows: usize,
    /// A bit a tile, row after row, each row in whole words.
    bits: Vec<u64>,
    words: usize,
}

impl TileMap {
    pub fn new(w: usize, h: usize) -> TileMap {
        let (cols, rows) = (w.div_ceil(TILE), h.div_ceil(TILE));
        let words = cols.div_ceil(64).max(1);
        TileMap { w, h, cols, rows, bits: vec![0; words * rows.max(1)], words }
    }

    /// For a w x h picture (cleared if the size changes).
    pub fn resize(&mut self, w: usize, h: usize) {
        if (w, h) != (self.w, self.h) {
            *self = TileMap::new(w, h);
        }
    }

    pub fn clear(&mut self) {
        self.bits.iter_mut().for_each(|b| *b = 0);
    }

    /// Every tile changed.
    pub fn fill(&mut self) {
        for r in 0..self.rows {
            for c in 0..self.cols {
                self.set(c, r);
            }
        }
    }

    #[inline]
    pub fn set(&mut self, c: usize, r: usize) {
        if c < self.cols && r < self.rows {
            self.bits[r * self.words + c / 64] |= 1 << (c % 64);
        }
    }

    #[inline]
    pub fn get(&self, c: usize, r: usize) -> bool {
        c < self.cols && r < self.rows && self.bits[r * self.words + c / 64] >> (c % 64) & 1 != 0
    }

    /// The tiles under pixels x0..x1 of row y.
    pub fn mark_span(&mut self, y: usize, x0: usize, x1: usize) {
        if x0 >= x1 || y >= self.h {
            return;
        }
        let r = y / TILE;
        for c in x0 / TILE..(x1.min(self.w) - 1) / TILE + 1 {
            self.set(c, r);
        }
    }

    /// The tiles under the pixel rectangle (x, y, w, h), cut to the picture (it may stick out
    /// on any side).
    pub fn mark(&mut self, x: i64, y: i64, w: i64, h: i64) {
        let (x0, y0) = (x.max(0), y.max(0));
        let (x1, y1) = ((x + w).min(self.w as i64), (y + h).min(self.h as i64));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        for r in y0 as usize / TILE..(y1 as usize - 1) / TILE + 1 {
            for c in x0 as usize / TILE..(x1 as usize - 1) / TILE + 1 {
                self.set(c, r);
            }
        }
    }

    /// Add another map's tiles (the same size).
    pub fn merge(&mut self, o: &TileMap) {
        if (o.w, o.h) == (self.w, self.h) {
            for (a, b) in self.bits.iter_mut().zip(&o.bits) {
                *a |= b;
            }
        }
    }

    pub fn any(&self) -> bool {
        self.bits.iter().any(|&b| b != 0)
    }

    pub fn count(&self) -> usize {
        self.bits.iter().map(|b| b.count_ones() as usize).sum()
    }

    /// The changed tiles as pixel rectangles (x, y, w, h), cut to the picture: each row's
    /// runs of tiles, a run joined with the same run in the rows below.
    pub fn rects(&self) -> Vec<(usize, usize, usize, usize)> {
        // Runs (c0, c1) of each row, then grown downwards while the next row has the same.
        let mut open: Vec<(usize, usize, usize, usize)> = Vec::new(); // c0, c1, r0, r1
        let mut done = Vec::new();
        for r in 0..self.rows {
            let mut runs = Vec::new();
            let mut c = 0;
            while c < self.cols {
                if self.get(c, r) {
                    let c0 = c;
                    while c < self.cols && self.get(c, r) {
                        c += 1;
                    }
                    runs.push((c0, c));
                } else {
                    c += 1;
                }
            }
            let mut next = Vec::new();
            for o in open.drain(..) {
                if let Some(i) = runs.iter().position(|&(a, b)| (a, b) == (o.0, o.1)) {
                    runs.remove(i);
                    next.push((o.0, o.1, o.2, r + 1));
                } else {
                    done.push(o);
                }
            }
            for (a, b) in runs {
                next.push((a, b, r, r + 1));
            }
            open = next;
        }
        done.extend(open);
        done.into_iter()
            .map(|(c0, c1, r0, r1)| {
                let (x, y) = (c0 * TILE, r0 * TILE);
                (x, y, (c1 * TILE).min(self.w) - x, (r1 * TILE).min(self.h) - y)
            })
            .collect()
    }

    /// The rectangle (x0, y0, x1, y1) round every changed tile, if any changed.
    pub fn bounds(&self) -> Option<(usize, usize, usize, usize)> {
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for r in 0..self.rows {
            for c in 0..self.cols {
                if self.get(c, r) {
                    x0 = x0.min(c * TILE);
                    y0 = y0.min(r * TILE);
                    x1 = x1.max(((c + 1) * TILE).min(self.w));
                    y1 = y1.max(((r + 1) * TILE).min(self.h));
                }
            }
        }
        (x0 < x1).then_some((x0, y0, x1, y1))
    }
}

/// Whether two runs of pixels are the same (the shorter's length compared).
#[inline]
pub fn same(a: &[u32], b: &[u32]) -> bool {
    let n = a.len().min(b.len());
    let (a, b) = (&a[..n], &b[..n]);
    let mut acc = 0u32;
    let (ca, cb) = (a.chunks_exact(8), b.chunks_exact(8));
    let (ra, rb) = (ca.remainder(), cb.remainder());
    for (x, y) in ca.zip(cb) {
        let mut d = 0u32;
        for k in 0..8 {
            d |= x[k] ^ y[k];
        }
        acc |= d;
    }
    for (x, y) in ra.iter().zip(rb) {
        acc |= x ^ y;
    }
    acc == 0
}

/// Mark in `map` (for a w x h picture) every tile where pictures `a` and `b` (rows `sa` and
/// `sb` pixels apart) differ. Row by row along the whole width (memory read in order): a row
/// that's the same in both is passed over in one go; in one that isn't, each tile's part is
/// looked at.
pub fn changed_tiles(a: &[u32], sa: usize, b: &[u32], sb: usize, w: usize, h: usize, map: &mut TileMap) {
    map.resize(w, h);
    let cols = w.div_ceil(TILE);
    let mut diff = vec![0u32; cols];
    for r in 0..h.div_ceil(TILE) {
        diff.iter_mut().for_each(|d| *d = 0);
        let mut any = false;
        for y in r * TILE..((r + 1) * TILE).min(h) {
            let (ra, rb) = (&a[y * sa..y * sa + w], &b[y * sb..y * sb + w]);
            if same(ra, rb) {
                continue;
            }
            any = true;
            for (d, (ta, tb)) in diff.iter_mut().zip(ra.chunks(TILE).zip(rb.chunks(TILE))) {
                let mut x = 0u32;
                for (p, q) in ta.iter().zip(tb) {
                    x |= p ^ q;
                }
                *d |= x;
            }
        }
        if any {
            for (c, &d) in diff.iter().enumerate() {
                if d != 0 {
                    map.set(c, r);
                }
            }
        }
    }
}

const K: u64 = 0x9E37_79B9_7F4A_7C15;

/// A fingerprint built up from areas of pixels, row by row.
#[derive(Clone, Copy)]
pub struct Hasher {
    h: [u64; 4],
}

impl Default for Hasher {
    fn default() -> Self {
        Hasher::new()
    }
}

impl Hasher {
    pub fn new() -> Hasher {
        Hasher { h: [0xCBF2_9CE4_8422_2325, 0x8422_2325_CBF2_9CE4, 0x2545_F491_4F6C_DD1D, K] }
    }

    /// One row of pixels, and where it is (`y`: rows ending in different places count).
    #[inline]
    pub fn row(&mut self, row: &[u32], y: u64) {
        let h = &mut self.h;
        let mut it = row.chunks_exact(8);
        for p in &mut it {
            for k in 0..4 {
                h[k] = (h[k] ^ (p[2 * k] as u64 | (p[2 * k + 1] as u64) << 32)).wrapping_mul(K).rotate_left(31);
            }
        }
        for &p in it.remainder() {
            h[0] = (h[0] ^ p as u64).wrapping_mul(K).rotate_left(31);
        }
        h[1] ^= y;
    }

    /// The pixel rectangle x0..x1, y0..y1 of a picture whose rows are `stride` apart.
    pub fn area(&mut self, px: &[u32], stride: usize, x0: usize, y0: usize, x1: usize, y1: usize) {
        if x0 >= x1 {
            return;
        }
        for y in y0..y1 {
            self.row(&px[y * stride + x0..y * stride + x1], y as u64);
        }
    }

    pub fn finish(&self) -> u64 {
        let h = &self.h;
        (h[0] ^ h[1].rotate_left(16) ^ h[2].rotate_left(32) ^ h[3].rotate_left(48)).wrapping_mul(K)
    }
}

/// The fingerprints of every tile of a w x h picture (rows `stride` apart), row after row of
/// tiles, each exactly `signature` of that tile (the last row and column of tiles cut
/// short); worked out in one pass along the rows, the memory read in order.
pub fn tile_signatures(px: &[u32], stride: usize, w: usize, h: usize, out: &mut Vec<u64>) {
    let cols = w.div_ceil(TILE);
    out.clear();
    let mut lanes = vec![Hasher::new(); cols];
    for r in 0..h.div_ceil(TILE) {
        lanes.iter_mut().for_each(|l| *l = Hasher::new());
        for y in r * TILE..((r + 1) * TILE).min(h) {
            for (l, piece) in lanes.iter_mut().zip(px[y * stride..y * stride + w].chunks(TILE)) {
                l.row(piece, y as u64);
            }
        }
        for (c, l) in lanes.iter_mut().enumerate() {
            l.h[2] ^= (((c + 1) * TILE).min(w) - c * TILE) as u64;
            out.push(l.finish());
        }
    }
}

/// The fingerprint of one pixel rectangle (x, y, w, h).
pub fn signature(px: &[u32], stride: usize, x: usize, y: usize, w: usize, h: usize) -> u64 {
    let mut s = Hasher::new();
    s.area(px, stride, x, y, x + w, y + h);
    // (Its width too: the same pixels cut into other rows aren't the same area.)
    s.h[2] ^= w as u64;
    s.finish()
}
