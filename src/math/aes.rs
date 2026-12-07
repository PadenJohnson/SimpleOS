//! AES (FIPS-197), once for the whole system: BitLocker drives, Wi-Fi (CCMP and the key
//! wrap), Bluetooth Low Energy's pairing, PDF passwords. 128-, 192- and 256-bit keys.
//!
//! Two ways to do it, the same answers:
//! - with tables (each round's SubBytes and MixColumns of a byte in one lookup, the other
//!   three bytes by rotation), on any processor;
//! - with the processor's own AES instructions where it has them (AES-NI on Intel since 2010
//!   and AMD since 2011; the ARMv8 cryptography extension, which the Raspberry Pi 4's
//!   processor lacks), four blocks at once so they overlap in the pipeline. The kernel
//!   switches them on at start (`set_hardware`) only after they give FIPS-197's own answers.
//!
//! Many blocks at once (`encrypt_blocks`, `decrypt_blocks`) is what a drive's sectors use.
//! Only `core`.

use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

const SBOX: [u8; 256] = {
    let mut s = [0u8; 256];
    let mut p: u8 = 1;
    let mut q: u8 = 1;
    loop {
        // p times 3 and q divided by 3, in GF(2^8).
        p = p ^ (p << 1) ^ if p & 0x80 != 0 { 0x1B } else { 0 };
        q ^= q << 1;
        q ^= q << 2;
        q ^= q << 4;
        if q & 0x80 != 0 {
            q ^= 0x09;
        }
        let x = q ^ q.rotate_left(1) ^ q.rotate_left(2) ^ q.rotate_left(3) ^ q.rotate_left(4);
        s[p as usize] = x ^ 0x63;
        if p == 1 {
            break;
        }
    }
    s[0] = 0x63;
    s
};

const INV: [u8; 256] = {
    let mut inv = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        inv[SBOX[i] as usize] = i as u8;
        i += 1;
    }
    inv
};

const fn gmul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0;
    while b != 0 {
        if b & 1 != 0 {
            p ^= a;
        }
        a = (a << 1) ^ if a & 0x80 != 0 { 0x1B } else { 0 };
        b >>= 1;
    }
    p
}

/// Encryption: SubBytes and MixColumns of one byte.
const TE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let s = SBOX[i];
        t[i] = (gmul(s, 2) as u32) << 24 | (s as u32) << 16 | (s as u32) << 8 | gmul(s, 3) as u32;
        i += 1;
    }
    t
};

/// Decryption: InvSubBytes and InvMixColumns of one byte.
const TD: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let s = INV[i];
        t[i] = (gmul(s, 14) as u32) << 24 | (gmul(s, 9) as u32) << 16 | (gmul(s, 13) as u32) << 8 | gmul(s, 11) as u32;
        i += 1;
    }
    t
};

/// The processor's AES instructions are in use.
static HW: AtomicBool = AtomicBool::new(false);

/// A key, expanded.
#[derive(Clone)]
pub struct Aes {
    ek: [u32; 60],
    /// The equivalent inverse cipher's keys (InvMixColumns on the middle rounds), as both
    /// the tables and the instructions want them.
    dk: [u32; 60],
    ekb: [[u8; 16]; 15],
    dkb: [[u8; 16]; 15],
    rounds: usize,
}

fn sub_word(w: u32) -> u32 {
    (SBOX[(w >> 24) as usize] as u32) << 24 | (SBOX[(w >> 16 & 0xFF) as usize] as u32) << 16 | (SBOX[(w >> 8 & 0xFF) as usize] as u32) << 8 | SBOX[(w & 0xFF) as usize] as u32
}

impl Aes {
    /// A 16-, 24- or 32-byte key (other lengths are cut or padded with zeros to the
    /// nearest of those, so a wrong length can't crash anything).
    pub fn new(key: &[u8]) -> Aes {
        let nk = match key.len() {
            0..=16 => 4,
            17..=24 => 6,
            _ => 8,
        };
        let mut kb = [0u8; 32];
        let n = key.len().min(4 * nk);
        kb[..n].copy_from_slice(&key[..n]);
        let rounds = nk + 6;
        let mut ek = [0u32; 60];
        for i in 0..nk {
            ek[i] = u32::from_be_bytes([kb[4 * i], kb[4 * i + 1], kb[4 * i + 2], kb[4 * i + 3]]);
        }
        let mut rcon = 1u8;
        for i in nk..4 * (rounds + 1) {
            let mut t = ek[i - 1];
            if i % nk == 0 {
                t = sub_word(t.rotate_left(8)) ^ (rcon as u32) << 24;
                rcon = gmul(rcon, 2);
            } else if nk > 6 && i % nk == 4 {
                t = sub_word(t);
            }
            ek[i] = ek[i - nk] ^ t;
        }
        let mut dk = [0u32; 60];
        for r in 0..=rounds {
            for c in 0..4 {
                let w = ek[4 * (rounds - r) + c];
                dk[4 * r + c] = if r == 0 || r == rounds {
                    w
                } else {
                    TD[SBOX[(w >> 24) as usize] as usize]
                        ^ TD[SBOX[(w >> 16 & 0xFF) as usize] as usize].rotate_right(8)
                        ^ TD[SBOX[(w >> 8 & 0xFF) as usize] as usize].rotate_right(16)
                        ^ TD[SBOX[(w & 0xFF) as usize] as usize].rotate_right(24)
                };
            }
        }
        let mut ekb = [[0u8; 16]; 15];
        let mut dkb = [[0u8; 16]; 15];
        for r in 0..=rounds {
            for c in 0..4 {
                ekb[r][4 * c..4 * c + 4].copy_from_slice(&ek[4 * r + c].to_be_bytes());
                dkb[r][4 * c..4 * c + 4].copy_from_slice(&dk[4 * r + c].to_be_bytes());
            }
        }
        Aes { ek, dk, ekb, dkb, rounds }
    }

    pub fn encrypt(&self, b: &mut [u8; 16]) {
        if HW.load(Relaxed) {
            unsafe { hw::encrypt(&self.ekb[..=self.rounds], b) };
        } else {
            self.encrypt_tables(b);
        }
    }

    pub fn decrypt(&self, b: &mut [u8; 16]) {
        if HW.load(Relaxed) {
            unsafe { hw::decrypt(&self.dkb[..=self.rounds], b) };
        } else {
            self.decrypt_tables(b);
        }
    }

    /// Every 16 bytes of `data` encrypted on its own (a whole number of blocks; any bytes
    /// over are left).
    pub fn encrypt_blocks(&self, data: &mut [u8]) {
        if HW.load(Relaxed) {
            unsafe { hw::encrypt(&self.ekb[..=self.rounds], data) };
        } else {
            for b in data.chunks_exact_mut(16) {
                self.encrypt_tables(b.try_into().unwrap());
            }
        }
    }

    pub fn decrypt_blocks(&self, data: &mut [u8]) {
        if HW.load(Relaxed) {
            unsafe { hw::decrypt(&self.dkb[..=self.rounds], data) };
        } else {
            for b in data.chunks_exact_mut(16) {
                self.decrypt_tables(b.try_into().unwrap());
            }
        }
    }

    /// With the tables, whatever the processor has.
    pub fn encrypt_tables(&self, b: &mut [u8; 16]) {
        let k = &self.ek;
        let mut s = [0u32; 4];
        for c in 0..4 {
            s[c] = u32::from_be_bytes([b[4 * c], b[4 * c + 1], b[4 * c + 2], b[4 * c + 3]]) ^ k[c];
        }
        for r in 1..self.rounds {
            let mut t = [0u32; 4];
            for c in 0..4 {
                t[c] = TE[(s[c] >> 24) as usize]
                    ^ TE[(s[(c + 1) % 4] >> 16 & 0xFF) as usize].rotate_right(8)
                    ^ TE[(s[(c + 2) % 4] >> 8 & 0xFF) as usize].rotate_right(16)
                    ^ TE[(s[(c + 3) % 4] & 0xFF) as usize].rotate_right(24)
                    ^ k[4 * r + c];
            }
            s = t;
        }
        let r = self.rounds;
        for c in 0..4 {
            let w = (SBOX[(s[c] >> 24) as usize] as u32) << 24
                | (SBOX[(s[(c + 1) % 4] >> 16 & 0xFF) as usize] as u32) << 16
                | (SBOX[(s[(c + 2) % 4] >> 8 & 0xFF) as usize] as u32) << 8
                | SBOX[(s[(c + 3) % 4] & 0xFF) as usize] as u32;
            b[4 * c..4 * c + 4].copy_from_slice(&(w ^ k[4 * r + c]).to_be_bytes());
        }
    }

    pub fn decrypt_tables(&self, b: &mut [u8; 16]) {
        let k = &self.dk;
        let mut s = [0u32; 4];
        for c in 0..4 {
            s[c] = u32::from_be_bytes([b[4 * c], b[4 * c + 1], b[4 * c + 2], b[4 * c + 3]]) ^ k[c];
        }
        for r in 1..self.rounds {
            let mut t = [0u32; 4];
            for c in 0..4 {
                t[c] = TD[(s[c] >> 24) as usize]
                    ^ TD[(s[(c + 3) % 4] >> 16 & 0xFF) as usize].rotate_right(8)
                    ^ TD[(s[(c + 2) % 4] >> 8 & 0xFF) as usize].rotate_right(16)
                    ^ TD[(s[(c + 1) % 4] & 0xFF) as usize].rotate_right(24)
                    ^ k[4 * r + c];
            }
            s = t;
        }
        let r = self.rounds;
        for c in 0..4 {
            let w = (INV[(s[c] >> 24) as usize] as u32) << 24
                | (INV[(s[(c + 3) % 4] >> 16 & 0xFF) as usize] as u32) << 16
                | (INV[(s[(c + 2) % 4] >> 8 & 0xFF) as usize] as u32) << 8
                | INV[(s[(c + 1) % 4] & 0xFF) as usize] as u32;
            b[4 * c..4 * c + 4].copy_from_slice(&(w ^ k[4 * r + c]).to_be_bytes());
        }
    }
}

/// FIPS-197's examples (appendix C): key 00 01 .. 0f (.. 1f), plaintext 00 11 .. ff.
const PLAIN: [u8; 16] = [0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff];
const C128: [u8; 16] = [0x69, 0xc4, 0xe0, 0xd8, 0x6a, 0x7b, 0x04, 0x30, 0xd8, 0xcd, 0xb7, 0x80, 0x70, 0xb4, 0xc5, 0x5a];
const C192: [u8; 16] = [0xdd, 0xa9, 0x7c, 0xa4, 0x86, 0x4c, 0xdf, 0xe0, 0x6e, 0xaf, 0x70, 0xa0, 0xec, 0x0d, 0x71, 0x91];
const C256: [u8; 16] = [0x8e, 0xa2, 0xb7, 0xca, 0x51, 0x67, 0x45, 0xbf, 0xea, 0xfc, 0x49, 0x90, 0x4b, 0x49, 0x60, 0x89];

/// FIPS-197's three examples, encrypted and decrypted again, by the tables or (`hardware`)
/// by the processor's instructions (one block, and four at once the way sectors go).
pub fn check(hardware: bool) -> bool {
    let key: [u8; 32] = core::array::from_fn(|i| i as u8);
    let mut ok = true;
    for (len, want) in [(16, C128), (24, C192), (32, C256)] {
        let aes = Aes::new(&key[..len]);
        let mut b = PLAIN;
        if hardware {
            let mut four = [0u8; 64];
            for k in 0..4 {
                four[16 * k..16 * k + 16].copy_from_slice(&PLAIN);
            }
            unsafe {
                hw::encrypt(&aes.ekb[..=aes.rounds], &mut b);
                ok &= b == want;
                hw::decrypt(&aes.dkb[..=aes.rounds], &mut b);
                hw::encrypt(&aes.ekb[..=aes.rounds], &mut four);
                ok &= four.chunks_exact(16).all(|c| c == want);
                hw::decrypt(&aes.dkb[..=aes.rounds], &mut four);
                ok &= four.chunks_exact(16).all(|c| c == PLAIN);
            }
        } else {
            aes.encrypt_tables(&mut b);
            ok &= b == want;
            aes.decrypt_tables(&mut b);
        }
        ok &= b == PLAIN;
    }
    ok
}

/// Use the processor's AES instructions (`available`: the processor says it has them). They
/// are checked first against FIPS-197; true if they're in use.
pub fn set_hardware(available: bool) -> bool {
    let on = available && hw::COMPILED && check(true);
    HW.store(on, Relaxed);
    on
}

/// The processor's AES instructions are in use.
pub fn hardware() -> bool {
    HW.load(Relaxed)
}

#[cfg(target_arch = "x86_64")]
mod hw {
    use core::arch::x86_64::*;

    pub const COMPILED: bool = true;

    /// Every 16 bytes encrypted with the round keys `rk` (AES-NI), four blocks at a time.
    #[target_feature(enable = "aes,sse2")]
    pub unsafe fn encrypt(rk: &[[u8; 16]], data: &mut [u8]) {
        let n = rk.len() - 1;
        let k: [__m128i; 15] = core::array::from_fn(|i| if i <= n { _mm_loadu_si128(rk[i].as_ptr() as *const __m128i) } else { _mm_setzero_si128() });
        let mut chunks = data.chunks_exact_mut(64);
        for c in &mut chunks {
            let p = c.as_mut_ptr() as *mut __m128i;
            let mut b = [_mm_loadu_si128(p), _mm_loadu_si128(p.add(1)), _mm_loadu_si128(p.add(2)), _mm_loadu_si128(p.add(3))];
            for x in b.iter_mut() {
                *x = _mm_xor_si128(*x, k[0]);
            }
            for r in 1..n {
                for x in b.iter_mut() {
                    *x = _mm_aesenc_si128(*x, k[r]);
                }
            }
            for (j, x) in b.iter().enumerate() {
                _mm_storeu_si128(p.add(j), _mm_aesenclast_si128(*x, k[n]));
            }
        }
        for c in chunks.into_remainder().chunks_exact_mut(16) {
            let p = c.as_mut_ptr() as *mut __m128i;
            let mut x = _mm_xor_si128(_mm_loadu_si128(p), k[0]);
            for r in 1..n {
                x = _mm_aesenc_si128(x, k[r]);
            }
            _mm_storeu_si128(p, _mm_aesenclast_si128(x, k[n]));
        }
    }

    /// Every 16 bytes decrypted with the equivalent inverse cipher's round keys `rk`.
    #[target_feature(enable = "aes,sse2")]
    pub unsafe fn decrypt(rk: &[[u8; 16]], data: &mut [u8]) {
        let n = rk.len() - 1;
        let k: [__m128i; 15] = core::array::from_fn(|i| if i <= n { _mm_loadu_si128(rk[i].as_ptr() as *const __m128i) } else { _mm_setzero_si128() });
        let mut chunks = data.chunks_exact_mut(64);
        for c in &mut chunks {
            let p = c.as_mut_ptr() as *mut __m128i;
            let mut b = [_mm_loadu_si128(p), _mm_loadu_si128(p.add(1)), _mm_loadu_si128(p.add(2)), _mm_loadu_si128(p.add(3))];
            for x in b.iter_mut() {
                *x = _mm_xor_si128(*x, k[0]);
            }
            for r in 1..n {
                for x in b.iter_mut() {
                    *x = _mm_aesdec_si128(*x, k[r]);
                }
            }
            for (j, x) in b.iter().enumerate() {
                _mm_storeu_si128(p.add(j), _mm_aesdeclast_si128(*x, k[n]));
            }
        }
        for c in chunks.into_remainder().chunks_exact_mut(16) {
            let p = c.as_mut_ptr() as *mut __m128i;
            let mut x = _mm_xor_si128(_mm_loadu_si128(p), k[0]);
            for r in 1..n {
                x = _mm_aesdec_si128(x, k[r]);
            }
            _mm_storeu_si128(p, _mm_aesdeclast_si128(x, k[n]));
        }
    }
}

#[cfg(target_arch = "aarch64")]
mod hw {
    use core::arch::aarch64::*;

    pub const COMPILED: bool = true;

    /// Every 16 bytes encrypted with the round keys `rk` (ARMv8's AESE and AESMC: the round
    /// key added first, so the last one is added by hand), four blocks at a time.
    #[target_feature(enable = "aes,neon")]
    pub unsafe fn encrypt(rk: &[[u8; 16]], data: &mut [u8]) {
        let n = rk.len() - 1;
        let k: [uint8x16_t; 15] = core::array::from_fn(|i| vld1q_u8(rk[i.min(n)].as_ptr()));
        let mut chunks = data.chunks_exact_mut(64);
        for c in &mut chunks {
            let p = c.as_mut_ptr();
            let mut b = [vld1q_u8(p), vld1q_u8(p.add(16)), vld1q_u8(p.add(32)), vld1q_u8(p.add(48))];
            for r in 0..n - 1 {
                for x in b.iter_mut() {
                    *x = vaesmcq_u8(vaeseq_u8(*x, k[r]));
                }
            }
            for (j, x) in b.iter().enumerate() {
                vst1q_u8(p.add(16 * j), veorq_u8(vaeseq_u8(*x, k[n - 1]), k[n]));
            }
        }
        for c in chunks.into_remainder().chunks_exact_mut(16) {
            let p = c.as_mut_ptr();
            let mut x = vld1q_u8(p);
            for r in 0..n - 1 {
                x = vaesmcq_u8(vaeseq_u8(x, k[r]));
            }
            vst1q_u8(p, veorq_u8(vaeseq_u8(x, k[n - 1]), k[n]));
        }
    }

    /// Every 16 bytes decrypted with the equivalent inverse cipher's round keys `rk` (AESD
    /// and AESIMC).
    #[target_feature(enable = "aes,neon")]
    pub unsafe fn decrypt(rk: &[[u8; 16]], data: &mut [u8]) {
        let n = rk.len() - 1;
        let k: [uint8x16_t; 15] = core::array::from_fn(|i| vld1q_u8(rk[i.min(n)].as_ptr()));
        let mut chunks = data.chunks_exact_mut(64);
        for c in &mut chunks {
            let p = c.as_mut_ptr();
            let mut b = [vld1q_u8(p), vld1q_u8(p.add(16)), vld1q_u8(p.add(32)), vld1q_u8(p.add(48))];
            for r in 0..n - 1 {
                for x in b.iter_mut() {
                    *x = vaesimcq_u8(vaesdq_u8(*x, k[r]));
                }
            }
            for (j, x) in b.iter().enumerate() {
                vst1q_u8(p.add(16 * j), veorq_u8(vaesdq_u8(*x, k[n - 1]), k[n]));
            }
        }
        for c in chunks.into_remainder().chunks_exact_mut(16) {
            let p = c.as_mut_ptr();
            let mut x = vld1q_u8(p);
            for r in 0..n - 1 {
                x = vaesimcq_u8(vaesdq_u8(x, k[r]));
            }
            vst1q_u8(p, veorq_u8(vaesdq_u8(x, k[n - 1]), k[n]));
        }
    }
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
mod hw {
    pub const COMPILED: bool = false;
    pub unsafe fn encrypt(_: &[[u8; 16]], _: &mut [u8]) {}
    pub unsafe fn decrypt(_: &[[u8; 16]], _: &mut [u8]) {}
}
