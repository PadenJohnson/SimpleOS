//! Checksums and hashes, one of each, for the whole system: CRC-32 (zip, PNG, GPT, Wi-Fi
//! firmware, BitLocker's metadata), CRC-32C (ext4), CRC-16 (ext4's older group checksums),
//! SHA-256 (BitLocker's keys, PDF passwords), FNV-1a (Backup's index) and XXH64, a quick
//! 64-bit hash of a file's bytes (the same photo stored twice).
//!
//! The CRCs read eight bytes at a time from eight tables (slicing-by-8, Intel 2005): eight
//! table lookups for eight bytes instead of 64 shifts, about ten times quicker than a bit at
//! a time. The tables are made while compiling. XXH64 (Collet) keeps four lanes of 64 bits,
//! each multiplied and turned, so a modern processor works on 32 bytes at once: several
//! gigabytes a second, where FNV-1a's one byte after another manages a few hundred
//! megabytes. Each is checked against its published check values (`tools/mathtest`).
//!
//! None of these keeps secrets from anyone who means harm except SHA-256; the CRCs and
//! hashes find mistakes and copies.

/// The eight tables of a reflected CRC-32 with polynomial `poly` (bits reversed).
const fn tables(poly: u32) -> [[u32; 256]; 8] {
    let mut t = [[0u32; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { (c >> 1) ^ poly } else { c >> 1 };
            k += 1;
        }
        t[0][i] = c;
        i += 1;
    }
    let mut j = 1;
    while j < 8 {
        let mut i = 0;
        while i < 256 {
            let c = t[j - 1][i];
            t[j][i] = (c >> 8) ^ t[0][(c & 0xFF) as usize];
            i += 1;
        }
        j += 1;
    }
    t
}

static CRC32_T: [[u32; 256]; 8] = tables(0xEDB8_8320);
static CRC32C_T: [[u32; 256]; 8] = tables(0x82F6_3B78);

/// The running value of a reflected CRC carried over `data` (no inversion).
#[inline]
fn slice8(t: &[[u32; 256]; 8], mut crc: u32, data: &[u8]) -> u32 {
    let mut it = data.chunks_exact(8);
    for b in &mut it {
        let lo = crc ^ u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        crc = t[7][(lo & 0xFF) as usize]
            ^ t[6][(lo >> 8 & 0xFF) as usize]
            ^ t[5][(lo >> 16 & 0xFF) as usize]
            ^ t[4][(lo >> 24) as usize]
            ^ t[3][b[4] as usize]
            ^ t[2][b[5] as usize]
            ^ t[1][b[6] as usize]
            ^ t[0][b[7] as usize];
    }
    for &b in it.remainder() {
        crc = (crc >> 8) ^ t[0][((crc ^ b as u32) & 0xFF) as usize];
    }
    crc
}

/// CRC-32 (ISO-HDLC: zip, gzip, PNG, GPT, Ethernet).
pub fn crc32(data: &[u8]) -> u32 {
    !slice8(&CRC32_T, !0, data)
}

/// A CRC-32 carried on over more data: `crc32_more(crc32(a), b) == crc32(a ++ b)`.
pub fn crc32_more(crc: u32, data: &[u8]) -> u32 {
    !slice8(&CRC32_T, !crc, data)
}

/// CRC-32C (Castagnoli: ext4, Btrfs, iSCSI) as Linux's `crc32c()` gives it: the running
/// value in and out, with no inversion (start from `!0`; the usual CRC-32C is `crc32c`).
pub fn crc32c_raw(crc: u32, data: &[u8]) -> u32 {
    slice8(&CRC32C_T, crc, data)
}

/// CRC-32C as usually quoted (inverted in and out).
pub fn crc32c(data: &[u8]) -> u32 {
    !crc32c_raw(!0, data)
}

static CRC16_T: [u16; 256] = {
    let mut t = [0u16; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u16;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xA001 } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

/// CRC-16/ARC (reflected 0x8005) as Linux's `crc16()`: the running value in and out.
pub fn crc16(mut crc: u16, data: &[u8]) -> u16 {
    for &b in data {
        crc = (crc >> 8) ^ CRC16_T[((crc ^ b as u16) & 0xFF) as usize];
    }
    crc
}

/// FNV-1a's starting value.
pub const FNV0: u64 = 0xCBF2_9CE4_8422_2325;

/// FNV-1a (64-bit), carried on from `h` (start from `FNV0`): kept for the checksums Backup
/// has already written; new uses take `xxh64`.
pub fn fnv1a(mut h: u64, data: &[u8]) -> u64 {
    for &b in data {
        h = (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

// ---- XXH64 ----------------------------------------------------------------------------------

const P1: u64 = 0x9E37_79B1_85EB_CA87;
const P2: u64 = 0xC2B2_AE3D_27D4_EB4F;
const P3: u64 = 0x1656_67B1_9E37_79F9;
const P4: u64 = 0x85EB_CA77_C2B2_AE63;
const P5: u64 = 0x27D4_EB2F_1656_67C5;

#[inline]
fn le64(b: &[u8]) -> u64 {
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

#[inline]
fn round(acc: u64, lane: u64) -> u64 {
    acc.wrapping_add(lane.wrapping_mul(P2)).rotate_left(31).wrapping_mul(P1)
}

#[inline]
fn merge(acc: u64, v: u64) -> u64 {
    (acc ^ round(0, v)).wrapping_mul(P1).wrapping_add(P4)
}

/// XXH64 of the bytes 32 at a time (`v`), what's left over (`tail`, under 32 bytes) and the
/// whole length.
fn xxh64_finish(v: Option<[u64; 4]>, seed: u64, tail: &[u8], len: u64) -> u64 {
    let mut h = match v {
        Some(v) => {
            let mut h = v[0].rotate_left(1).wrapping_add(v[1].rotate_left(7)).wrapping_add(v[2].rotate_left(12)).wrapping_add(v[3].rotate_left(18));
            for x in v {
                h = merge(h, x);
            }
            h
        }
        None => seed.wrapping_add(P5),
    };
    h = h.wrapping_add(len);
    let mut t = tail;
    while t.len() >= 8 {
        h = (h ^ round(0, le64(t))).rotate_left(27).wrapping_mul(P1).wrapping_add(P4);
        t = &t[8..];
    }
    if t.len() >= 4 {
        h = (h ^ (u32::from_le_bytes([t[0], t[1], t[2], t[3]]) as u64).wrapping_mul(P1)).rotate_left(23).wrapping_mul(P2).wrapping_add(P3);
        t = &t[4..];
    }
    for &b in t {
        h = (h ^ (b as u64).wrapping_mul(P5)).rotate_left(11).wrapping_mul(P1);
    }
    h ^= h >> 33;
    h = h.wrapping_mul(P2);
    h ^= h >> 29;
    h = h.wrapping_mul(P3);
    h ^ (h >> 32)
}

#[inline]
fn stripes(v: &mut [u64; 4], data: &[u8]) {
    for s in data.chunks_exact(32) {
        v[0] = round(v[0], le64(&s[0..]));
        v[1] = round(v[1], le64(&s[8..]));
        v[2] = round(v[2], le64(&s[16..]));
        v[3] = round(v[3], le64(&s[24..]));
    }
}

fn lanes(seed: u64) -> [u64; 4] {
    [seed.wrapping_add(P1).wrapping_add(P2), seed.wrapping_add(P2), seed, seed.wrapping_sub(P1)]
}

/// XXH64 of `data` (the same as the `xxhash` library's).
pub fn xxh64(data: &[u8], seed: u64) -> u64 {
    let whole = data.len() / 32 * 32;
    let v = if data.len() >= 32 {
        let mut v = lanes(seed);
        stripes(&mut v, &data[..whole]);
        Some(v)
    } else {
        None
    };
    xxh64_finish(v, seed, &data[whole..], data.len() as u64)
}

/// XXH64 of bytes that come in pieces (a file read a part at a time).
#[derive(Clone)]
pub struct Xxh64 {
    v: [u64; 4],
    seed: u64,
    buf: [u8; 32],
    n: usize,
    len: u64,
}

impl Xxh64 {
    pub fn new(seed: u64) -> Xxh64 {
        Xxh64 { v: lanes(seed), seed, buf: [0; 32], n: 0, len: 0 }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.len += data.len() as u64;
        if self.n > 0 {
            let take = (32 - self.n).min(data.len());
            self.buf[self.n..self.n + take].copy_from_slice(&data[..take]);
            self.n += take;
            data = &data[take..];
            if self.n < 32 {
                return;
            }
            let b = self.buf;
            stripes(&mut self.v, &b);
            self.n = 0;
        }
        let whole = data.len() / 32 * 32;
        stripes(&mut self.v, &data[..whole]);
        let rest = &data[whole..];
        self.buf[..rest.len()].copy_from_slice(rest);
        self.n = rest.len();
    }

    pub fn finish(&self) -> u64 {
        let v = if self.len >= 32 { Some(self.v) } else { None };
        xxh64_finish(v, self.seed, &self.buf[..self.n], self.len)
    }
}

// ---- SHA-256 --------------------------------------------------------------------------------

const K256: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// SHA-256's starting state.
pub const SHA256_INIT: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];

/// One 64-byte block into a SHA-256 state (for those who lay out the padding themselves, as
/// BitLocker's million rounds do).
pub fn sha256_block(h: &mut [u32; 8], block: &[u8]) {
    let mut w = [0u32; 64];
    for i in 0..16 {
        w[i] = u32::from_be_bytes([block[4 * i], block[4 * i + 1], block[4 * i + 2], block[4 * i + 3]]);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = *h;
    for i in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ (!e & g);
        let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K256[i]).wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        hh = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(s0.wrapping_add(maj));
    }
    for (x, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
        *x = x.wrapping_add(v);
    }
}

/// SHA-256 of bytes that come in pieces.
#[derive(Clone)]
pub struct Sha256 {
    h: [u32; 8],
    buf: [u8; 64],
    n: usize,
    len: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Sha256::new()
    }
}

impl Sha256 {
    pub fn new() -> Sha256 {
        Sha256 { h: SHA256_INIT, buf: [0; 64], n: 0, len: 0 }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.len = self.len.wrapping_add(data.len() as u64);
        if self.n > 0 {
            let take = (64 - self.n).min(data.len());
            self.buf[self.n..self.n + take].copy_from_slice(&data[..take]);
            self.n += take;
            data = &data[take..];
            if self.n < 64 {
                return;
            }
            let b = self.buf;
            sha256_block(&mut self.h, &b);
            self.n = 0;
        }
        let mut it = data.chunks_exact(64);
        for b in &mut it {
            sha256_block(&mut self.h, b);
        }
        let rest = it.remainder();
        self.buf[..rest.len()].copy_from_slice(rest);
        self.n = rest.len();
    }

    pub fn finish(mut self) -> [u8; 32] {
        let bits = self.len.wrapping_mul(8);
        let mut tail = [0u8; 128];
        tail[..self.n].copy_from_slice(&self.buf[..self.n]);
        tail[self.n] = 0x80;
        let blocks = if self.n < 56 { 1 } else { 2 };
        tail[blocks * 64 - 8..blocks * 64].copy_from_slice(&bits.to_be_bytes());
        for b in tail[..blocks * 64].chunks_exact(64) {
            sha256_block(&mut self.h, b);
        }
        let mut out = [0u8; 32];
        for (o, v) in out.chunks_exact_mut(4).zip(self.h) {
            o.copy_from_slice(&v.to_be_bytes());
        }
        out
    }
}

/// SHA-256 of `data`.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut s = Sha256::new();
    s.update(data);
    s.finish()
}
