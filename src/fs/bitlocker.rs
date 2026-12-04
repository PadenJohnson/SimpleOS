//! BitLocker, read-only: Windows' disk encryption. Many Windows 11 PCs encrypt their disk
//! out of the box ("device encryption"), and USB drives can be locked with "BitLocker To Go".
//! Solon unlocks a volume with its 48-digit recovery key (kept in the owner's Microsoft
//! account, or printed or saved when BitLocker was turned on), its password, or its startup
//! key file (a .BEK file on a USB stick), and then reads it like any other drive; one whose
//! protection is suspended (a "clear key") opens by itself. Nothing is ever written to it.
//!
//! The layout, as Linux's cryptsetup reads it (lib/bitlk/bitlk.c): three copies of the
//! "FVE" metadata, each listing key protectors. Each protector holds the volume master key
//! (VMK) encrypted with AES-CCM under a key made from the recovery key or password (SHA-256,
//! 1,048,576 rounds, with a salt) or a key from a file; the VMK decrypts the full volume
//! encryption key (FVEK), which decrypts the sectors: AES-XTS (Windows 10 and later),
//! AES-CBC (Windows 7 and 8), or AES-CBC with Microsoft's "Elephant" diffuser (Vista and 7).
//! The volume's first sectors are kept elsewhere (and read from there), and the metadata's
//! own places read as zeros.
//!
//! Not opened: volumes still being encrypted or decrypted, "encrypt on write" volumes,
//! and protectors that need the PC's TPM chip or a smart card (the recovery key opens those).

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::{BlockDev, FsError};

fn le16(b: &[u8], p: usize) -> u16 {
    b.get(p..p + 2).map_or(0, |s| u16::from_le_bytes([s[0], s[1]]))
}
fn le32(b: &[u8], p: usize) -> u32 {
    b.get(p..p + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}
fn le64(b: &[u8], p: usize) -> u64 {
    le32(b, p) as u64 | (le32(b, p + 4) as u64) << 32
}

// ---- AES, with tables (fast enough to read a disk) -----------------------------------------

const SBOX: [u8; 256] = {
    let mut s = [0u8; 256];
    let mut p: u8 = 1;
    let mut q: u8 = 1;
    loop {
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

/// Encryption table: SubBytes and MixColumns of one byte (the others are rotations).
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

#[derive(Clone)]
pub struct Aes {
    ek: [u32; 60],
    dk: [u32; 60],
    rounds: usize,
}

fn sub_word(w: u32) -> u32 {
    (SBOX[(w >> 24) as usize] as u32) << 24 | (SBOX[(w >> 16 & 0xFF) as usize] as u32) << 16 | (SBOX[(w >> 8 & 0xFF) as usize] as u32) << 8 | SBOX[(w & 0xFF) as usize] as u32
}

impl Aes {
    /// A 16- or 32-byte key.
    pub fn new(key: &[u8]) -> Aes {
        let nk = key.len() / 4;
        let rounds = nk + 6;
        let mut ek = [0u32; 60];
        for i in 0..nk {
            ek[i] = u32::from_be_bytes([key[4 * i], key[4 * i + 1], key[4 * i + 2], key[4 * i + 3]]);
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
        // Decryption keys: in reverse, with InvMixColumns on the middle rounds.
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
        Aes { ek, dk, rounds }
    }

    pub fn encrypt(&self, b: &mut [u8; 16]) {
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

    pub fn decrypt(&self, b: &mut [u8; 16]) {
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

// ---- SHA-256 (for making a key from a password) ---------------------------------------------

const K256: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

fn sha_block(h: &mut [u32; 8], chunk: &[u8]) {
    let mut w = [0u32; 64];
    for i in 0..16 {
        w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
    }
    let mut v = *h;
    for i in 0..64 {
        let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
        let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
        let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K256[i]).wrapping_add(w[i]);
        let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
        let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
        v = [t1.wrapping_add(s0.wrapping_add(maj)), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
    }
    for i in 0..8 {
        h[i] = h[i].wrapping_add(v[i]);
    }
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h = [0x6a09e667u32, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let full = data.len() / 64 * 64;
    for chunk in data[..full].chunks_exact(64) {
        sha_block(&mut h, chunk);
    }
    let mut tail = [0u8; 128];
    let rest = &data[full..];
    tail[..rest.len()].copy_from_slice(rest);
    tail[rest.len()] = 0x80;
    let blocks = if rest.len() < 56 { 1 } else { 2 };
    tail[blocks * 64 - 8..blocks * 64].copy_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for chunk in tail[..blocks * 64].chunks_exact(64) {
        sha_block(&mut h, chunk);
    }
    let mut out = [0u8; 32];
    for i in 0..8 {
        out[4 * i..4 * i + 4].copy_from_slice(&h[i].to_be_bytes());
    }
    out
}

/// BitLocker's key stretching: 1,048,576 rounds of SHA-256 over (last hash, first hash,
/// salt, round number).
fn stretch(initial: &[u8; 32], salt: &[u8; 16]) -> [u8; 32] {
    let mut msg = [0u8; 128];
    msg[32..64].copy_from_slice(initial);
    msg[64..80].copy_from_slice(salt);
    msg[88] = 0x80;
    msg[120..128].copy_from_slice(&(88u64 * 8).to_be_bytes());
    for count in 0..0x10_0000u64 {
        msg[80..88].copy_from_slice(&count.to_le_bytes());
        let mut h = [0x6a09e667u32, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
        sha_block(&mut h, &msg[..64]);
        sha_block(&mut h, &msg[64..]);
        for i in 0..8 {
            msg[4 * i..4 * i + 4].copy_from_slice(&h[i].to_be_bytes());
        }
    }
    msg[..32].try_into().unwrap()
}

/// AES-CCM decryption with its 16-byte tag checked (None: wrong key, or damaged).
fn ccm_open(key: &[u8], nonce: &[u8], tag: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    if !(key.len() == 16 || key.len() == 32) || nonce.len() != 12 || tag.len() != 16 {
        return None;
    }
    let aes = Aes::new(key);
    let counter = |i: u32| {
        let mut a = [0u8; 16];
        a[0] = 2;
        a[1..13].copy_from_slice(nonce);
        a[13..16].copy_from_slice(&i.to_be_bytes()[1..]);
        aes_enc(&aes, a)
    };
    let mut out = data.to_vec();
    for (j, chunk) in out.chunks_mut(16).enumerate() {
        let s = counter(j as u32 + 1);
        for (x, k) in chunk.iter_mut().zip(s.iter()) {
            *x ^= k;
        }
    }
    let mut b0 = [0u8; 16];
    b0[0] = 0x3A; // no extra data, a 16-byte tag, a 3-byte length
    b0[1..13].copy_from_slice(nonce);
    b0[13..16].copy_from_slice(&(out.len() as u32).to_be_bytes()[1..]);
    let mut x = aes_enc(&aes, b0);
    for chunk in out.chunks(16) {
        for (a, b) in x.iter_mut().zip(chunk) {
            *a ^= b;
        }
        x = aes_enc(&aes, x);
    }
    let s0 = counter(0);
    let ok = (0..16).fold(0u8, |acc, i| acc | (x[i] ^ s0[i] ^ tag[i])) == 0;
    ok.then_some(out)
}

fn aes_enc(aes: &Aes, mut b: [u8; 16]) -> [u8; 16] {
    aes.encrypt(&mut b);
    b
}

// ---- The metadata ----------------------------------------------------------------------------

/// One way to open the volume (a key protector).
#[derive(Clone)]
struct Protector {
    guid: [u8; 16],
    kind: u16,
    salt: [u8; 16],
    /// The VMK, encrypted: nonce, tag, data.
    enc: Option<([u8; 12], [u8; 16], Vec<u8>)>,
    /// A protector that's been suspended keeps its key in the clear.
    clear: Option<Vec<u8>>,
}

/// A BitLocker volume before it's unlocked.
#[derive(Clone)]
pub struct Locked {
    /// What Windows called it ("DESKTOP-1AB2C3D C: 04/12/2026"), to tell volumes apart.
    pub description: String,
    /// The volume's own number (shown with the recovery key, to find the right one).
    pub id: [u8; 16],
    sector: usize,
    volume_size: u64,
    metadata: [u64; 3],
    header: (u64, u64),
    method: u16,
    fvek: ([u8; 12], [u8; 16], Vec<u8>),
    protectors: Vec<Protector>,
    /// Being encrypted or decrypted, or "encrypt on write": not opened.
    pub unusual: Option<&'static str>,
}

/// The volume's number as Windows shows it next to its recovery key: the first part of
/// "Key ID" / "Identifier" (8 hex digits).
pub fn short_id(id: &[u8; 16]) -> String {
    let n = u32::from_le_bytes([id[0], id[1], id[2], id[3]]);
    let hex = b"0123456789ABCDEF";
    (0..8).map(|k| hex[(n >> (28 - 4 * k) & 0xF) as usize] as char).collect()
}

/// Whether the volume starting at `start` is BitLocker's.
pub fn detect(dev: &mut dyn BlockDev, start: u64) -> Option<Locked> {
    let bs = dev.block_size();
    let mut b0 = vec![0u8; bs.max(512)];
    dev.read_blocks(start, &mut b0).ok()?;
    let normal = &b0[3..11] == b"-FVE-FS-";
    // BitLocker To Go: a FAT disguise (for old Windows' reader) with BitLocker's GUID.
    let togo = !normal && &b0[3..11] == b"MSWIN4.1" && b0.get(424..440) == Some(&GUID_NORMAL[..]);
    if !normal && !togo {
        return None;
    }
    let at = if togo { 424 } else { 160 };
    let guid: [u8; 16] = b0.get(at..at + 16)?.try_into().ok()?;
    let mut offsets = [0u64; 3];
    for (k, o) in offsets.iter_mut().enumerate() {
        *o = le64(&b0, at + 16 + 8 * k);
    }
    let sector = match le16(&b0, 11) {
        0 => 512,
        s => s as usize,
    };
    if !(sector == 512 || sector == 4096) || sector % bs != 0 {
        return None;
    }
    // The first copy of the metadata that's whole.
    let mut found = None;
    for &off in &offsets {
        if let Some(m) = read_metadata(dev, start, off) {
            found = Some(m);
            break;
        }
    }
    let Some((block, real)) = found else {
        kprintln!("bitlocker: a volume with no readable metadata");
        return None;
    };
    let mut l = Locked {
        description: String::new(),
        id: block[80..96].try_into().unwrap(),
        sector,
        volume_size: le64(&block, 16),
        metadata: [le64(&block, 32), le64(&block, 40), le64(&block, 48)],
        header: (le64(&block, 56), le32(&block, 28) as u64 * sector as u64),
        method: le16(&block, 100),
        fvek: ([0; 12], [0; 16], Vec::new()),
        protectors: Vec::new(),
        unusual: None,
    };
    if le16(&block, 12) != 4 || le16(&block, 14) != 4 {
        l.unusual = Some("Windows is in the middle of encrypting or decrypting it");
    } else if guid == GUID_EOW {
        l.unusual = Some("it's encrypted as it's written to, which Solon can't read");
    } else if guid != GUID_NORMAL {
        l.unusual = Some("it's a kind of BitLocker Solon doesn't know");
    } else if !(0x8000..=0x8005).contains(&l.method) {
        l.unusual = Some("it's encrypted in a way Solon doesn't know");
    }
    // The entries: protectors, the FVEK, where the first sectors are, the description.
    let size = le32(&block, 64) as usize;
    let entries = block.get(112..(64 + size).min(real)).unwrap_or(&[]);
    let mut p = 0;
    while p + 8 <= entries.len() {
        let len = le16(entries, p) as usize;
        if len < 8 || p + len > entries.len() {
            break;
        }
        let e = &entries[p..p + len];
        match le16(e, 2) {
            // A protector, with entries of its own.
            0x0002 if len >= 36 => {
                let mut pr = Protector { guid: e[8..24].try_into().unwrap(), kind: le16(e, 34), salt: [0; 16], enc: None, clear: None };
                let mut q = 36;
                while q + 8 <= e.len() {
                    let n = le16(e, q) as usize;
                    if n < 8 || q + n > e.len() {
                        break;
                    }
                    let s = &e[q..q + n];
                    match le16(s, 4) {
                        3 if n >= 28 => pr.salt = s[12..28].try_into().unwrap(),
                        5 if n >= 36 => pr.enc = Some((s[8..20].try_into().unwrap(), s[20..36].try_into().unwrap(), s[36..].to_vec())),
                        1 if n > 12 => pr.clear = Some(s[12..].to_vec()),
                        _ => {}
                    }
                    q += n;
                }
                l.protectors.push(pr);
            }
            0x0003 if len >= 36 && l.fvek.2.is_empty() => l.fvek = (e[8..20].try_into().unwrap(), e[20..36].try_into().unwrap(), e[36..].to_vec()),
            0x000F if len >= 24 => l.header = (le64(e, 8), le64(e, 16)),
            0x0007 if l.description.is_empty() => {
                let units: Vec<u16> = e[8..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
                l.description = String::from_utf16_lossy(&units);
            }
            _ => {}
        }
        p += len;
    }
    if l.fvek.2.is_empty() {
        return None;
    }
    let kinds: Vec<&str> = l.protectors.iter().map(|p| kind_name(p.kind)).collect();
    kprintln!("bitlocker: volume {} \"{}\" ({}), opened by: {}", short_id(&l.id), l.description, method_name(l.method), kinds.join(", "));
    Some(l)
}

const GUID_NORMAL: [u8; 16] = [0x3b, 0xd6, 0x67, 0x49, 0x29, 0x2e, 0xd8, 0x4a, 0x83, 0x99, 0xf6, 0xa3, 0x39, 0xe3, 0xd0, 0x01];
const GUID_EOW: [u8; 16] = [0x3b, 0x4d, 0xa8, 0x92, 0x80, 0xdd, 0x0e, 0x4d, 0x9e, 0x4e, 0xb1, 0xe3, 0x28, 0x4e, 0xae, 0xd8];

fn kind_name(k: u16) -> &'static str {
    match k {
        0x0000 => "clear key",
        0x0100 => "TPM",
        0x0200 => "startup key",
        0x0500 => "TPM and PIN",
        0x0800 => "recovery key",
        0x1000 => "smart card",
        0x2000 => "password",
        _ => "something else",
    }
}

fn method_name(m: u16) -> &'static str {
    match m {
        0x8000 => "AES-128 with diffuser",
        0x8001 => "AES-256 with diffuser",
        0x8002 => "AES-CBC 128",
        0x8003 => "AES-CBC 256",
        0x8004 => "XTS-AES 128",
        0x8005 => "XTS-AES 256",
        _ => "unknown",
    }
}

/// One copy of the FVE metadata (checked against its CRC-32): the block and its real size.
fn read_metadata(dev: &mut dyn BlockDev, start: u64, off: u64) -> Option<(Vec<u8>, usize)> {
    let bs = dev.block_size() as u64;
    if off % bs != 0 || off == 0 {
        return None;
    }
    let mut block = vec![0u8; 64 * 1024];
    dev.read_blocks(start + off / bs, &mut block).ok()?;
    if &block[0..8] != b"-FVE-FS-" || le16(&block, 10) != 2 {
        return None;
    }
    let real = (le16(&block, 8) as usize) << 4;
    if real < 112 || real + 8 > block.len() {
        return None;
    }
    let v = &block[real..];
    if le16(v, 0) < 8 || le16(v, 2) > 2 {
        return None;
    }
    if crc32(&block[..real]) != le32(v, 4) {
        kprintln!("bitlocker: a copy of the metadata with a wrong CRC");
        return None;
    }
    Some((block, real))
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

/// The 48-digit recovery key as 16 bytes (each group of six digits is a multiple of 11).
fn recovery_bytes(text: &str) -> Option<[u8; 16]> {
    let digits: Vec<u8> = text.bytes().filter(|b| b.is_ascii_digit()).collect();
    let others = text.bytes().filter(|b| !b.is_ascii_digit() && !matches!(b, b'-' | b' ')).count();
    if digits.len() != 48 || others > 0 {
        return None;
    }
    let mut out = [0u8; 16];
    for (k, g) in digits.chunks(6).enumerate() {
        let n = g.iter().fold(0u32, |a, &d| a * 10 + (d - b'0') as u32);
        if n % 11 != 0 || n / 11 > 0xFFFF {
            return None;
        }
        out[2 * k..2 * k + 2].copy_from_slice(&((n / 11) as u16).to_le_bytes());
    }
    Some(out)
}

/// What a person can unlock a volume with.
pub enum Secret<'a> {
    /// What was typed: a recovery key (48 digits) or a password.
    Typed(&'a str),
    /// A startup key file (.BEK).
    File(&'a [u8]),
    /// Nothing: only a suspended protector's clear key.
    None,
}

impl Locked {
    /// What opens it, for asking the person: "password", "recovery key"...
    pub fn needs(&self) -> Vec<&'static str> {
        let mut v: Vec<&'static str> = self.protectors.iter().map(|p| kind_name(p.kind)).collect();
        v.dedup();
        v
    }

    pub fn has_clear_key(&self) -> bool {
        self.protectors.iter().any(|p| p.kind == 0 && p.clear.is_some())
    }

    /// The startup key file name Windows saved for this volume ("<GUID>.BEK"), if it has one.
    pub fn bek_names(&self) -> Vec<String> {
        self.protectors.iter().filter(|p| p.kind == 0x0200).map(|p| alloc::format!("{}.BEK", guid_text(&p.guid))).collect()
    }

    /// Unlock: the key for reading the volume, or None if the secret doesn't open it.
    /// (A password or recovery key takes a second or two: that's BitLocker's design.)
    pub fn unlock(&self, secret: Secret) -> Option<Key> {
        if self.unusual.is_some() {
            return None;
        }
        let typed = match &secret {
            Secret::Typed(t) => Some(*t),
            _ => None,
        };
        let recovery = typed.and_then(recovery_bytes);
        // What was typed tried on the kind of protector it looks like first (each try
        // takes a second or so).
        let mut order: Vec<&Protector> = self.protectors.iter().collect();
        order.sort_by_key(|p| match (p.kind, recovery.is_some()) {
            (0x0000, _) => 0,
            (0x0800, true) | (0x2000, false) => 1,
            _ => 2,
        });
        for p in order {
            let vmk_key: Vec<u8> = match (p.kind, &secret) {
                (0x0000, _) => match &p.clear {
                    Some(k) => k.clone(),
                    None => continue,
                },
                (0x0800, _) => match recovery {
                    Some(r) => stretch(&sha256(&r), &p.salt).to_vec(),
                    None => continue,
                },
                (0x2000, Secret::Typed(t)) if !t.is_empty() => {
                    let utf16: Vec<u8> = t.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
                    stretch(&sha256(&sha256(&utf16)), &p.salt).to_vec()
                }
                (0x0200, Secret::File(f)) => match startup_key(f, &p.guid) {
                    Some(k) => k,
                    None => continue,
                },
                _ => continue,
            };
            let Some((nonce, tag, enc)) = &p.enc else { continue };
            let Some(vmk) = ccm_open(&vmk_key, nonce, tag, enc).and_then(|d| key_data(&d)) else { continue };
            let Some(fvek) = ccm_open(&vmk, &self.fvek.0, &self.fvek.1, &self.fvek.2).and_then(|d| key_data(&d)) else {
                kprintln!("bitlocker: the master key opened but the volume key didn't");
                continue;
            };
            kprintln!("bitlocker: volume {} unlocked with its {}", short_id(&self.id), kind_name(p.kind));
            return Key::new(self, &fvek);
        }
        None
    }
}

/// A key decrypted from the metadata: [size u16, ...] with the key from byte 12.
fn key_data(d: &[u8]) -> Option<Vec<u8>> {
    if d.len() < 12 + 16 || le16(d, 0) as usize != d.len() {
        return None;
    }
    Some(d[12..].to_vec())
}

/// A startup key file (.BEK) for protector `guid`: the key inside it.
fn startup_key(f: &[u8], guid: &[u8; 16]) -> Option<Vec<u8>> {
    if f.len() < 56 || le32(f, 4) != 1 || le32(f, 0) as usize != f.len() || &f[16..32] != guid {
        return None;
    }
    // One entry (startup key, external key); within it, from byte 24, the key entry.
    if le16(f, 50) != 0x0006 || le16(f, 52) != 0x0009 {
        return None;
    }
    let mut q = 48 + 8 + 24;
    while q + 8 <= f.len() {
        let n = le16(f, q) as usize;
        if n < 8 || q + n > f.len() {
            break;
        }
        if le16(f, q + 4) == 1 && n > 12 {
            return Some(f[q + 12..q + n].to_vec());
        }
        q += n;
    }
    None
}

/// A GUID as Windows writes it: 4381F759-C4F8-4DE0-BB61-FC33A831BDA5.
fn guid_text(g: &[u8; 16]) -> String {
    let hex = |b: u8| [b"0123456789ABCDEF"[(b >> 4) as usize] as char, b"0123456789ABCDEF"[(b & 15) as usize] as char];
    let order = [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15];
    let mut s = String::new();
    for (k, &i) in order.iter().enumerate() {
        if [4, 6, 8, 10].contains(&k) {
            s.push('-');
        }
        s.extend(hex(g[i]));
    }
    s
}

// ---- Reading an unlocked volume --------------------------------------------------------------

/// An unlocked volume's key and layout.
pub struct Key {
    method: u16,
    sector: u64,
    /// The data key (XTS: its first half; CBC: the key).
    data: Aes,
    /// XTS: the tweak key; with the diffuser: the sector key.
    second: Option<Aes>,
    header: (u64, u64),
    /// What reads as zeros: the metadata, and where the first sectors really are.
    zero: [(u64, u64); 4],
    #[allow(dead_code)]
    pub size: u64,
}

impl Key {
    fn new(l: &Locked, fvek: &[u8]) -> Option<Key> {
        let (data, second) = match l.method {
            0x8004 if fvek.len() >= 32 => (Aes::new(&fvek[..16]), Some(Aes::new(&fvek[16..32]))),
            0x8005 if fvek.len() >= 64 => (Aes::new(&fvek[..32]), Some(Aes::new(&fvek[32..64]))),
            0x8002 if fvek.len() >= 16 => (Aes::new(&fvek[..16]), None),
            0x8003 if fvek.len() >= 32 => (Aes::new(&fvek[..32]), None),
            // The diffuser's keys: 128-bit ones sit in 32-byte slots.
            0x8000 if fvek.len() >= 48 => (Aes::new(&fvek[..16]), Some(Aes::new(&fvek[32..48]))),
            0x8001 if fvek.len() >= 64 => (Aes::new(&fvek[..32]), Some(Aes::new(&fvek[32..64]))),
            _ => return None,
        };
        let m = 64 * 1024;
        Some(Key {
            method: l.method,
            sector: l.sector as u64,
            data,
            second,
            header: l.header,
            zero: [(l.metadata[0], m), (l.metadata[1], m), (l.metadata[2], m), l.header],
            size: l.volume_size,
        })
    }

    fn zeroed(&self, at: u64) -> bool {
        self.zero.iter().any(|&(a, n)| n > 0 && at >= a && at < a + n)
    }

    /// Where the volume's byte `at` really is (its first sectors are kept elsewhere).
    fn place(&self, at: u64) -> u64 {
        if at < self.header.1 {
            self.header.0 + at
        } else {
            at
        }
    }

    /// Bytes `at` on of the unlocked volume (on `dev` from block `start`), decrypted.
    pub fn read(&self, dev: &mut dyn BlockDev, start: u64, at: u64, out: &mut [u8]) -> Result<(), FsError> {
        let ss = self.sector;
        let bs = dev.block_size() as u64;
        let a = at / ss * ss;
        let z = (at + out.len() as u64).div_ceil(ss) * ss;
        let mut buf = vec![0u8; (z - a) as usize];
        // Runs of sectors that are next to each other where they really are.
        let mut u = a;
        while u < z {
            if self.zeroed(u) {
                u += ss;
                continue;
            }
            let phys = self.place(u);
            let mut v = u + ss;
            while v < z && !self.zeroed(v) && self.place(v) == phys + (v - u) {
                v += ss;
            }
            let part = &mut buf[(u - a) as usize..(v - a) as usize];
            dev.read_blocks(start + phys / bs, part)?;
            for (k, s) in part.chunks_mut(ss as usize).enumerate() {
                self.decrypt(phys + k as u64 * ss, s);
            }
            u = v;
        }
        let skip = (at - a) as usize;
        out.copy_from_slice(&buf[skip..skip + out.len()]);
        Ok(())
    }

    /// One sector, which really is at byte `phys` of the volume.
    fn decrypt(&self, phys: u64, s: &mut [u8]) {
        match self.method {
            0x8004 | 0x8005 => {
                let mut t = [0u8; 16];
                t[..8].copy_from_slice(&(phys / self.sector).to_le_bytes());
                self.second.as_ref().unwrap().encrypt(&mut t);
                for b in s.chunks_exact_mut(16) {
                    let mut x: [u8; 16] = core::array::from_fn(|i| b[i] ^ t[i]);
                    self.data.decrypt(&mut x);
                    for i in 0..16 {
                        b[i] = x[i] ^ t[i];
                    }
                    // The tweak times x in GF(2^128).
                    let carry = t[15] >> 7;
                    for i in (1..16).rev() {
                        t[i] = t[i] << 1 | t[i - 1] >> 7;
                    }
                    t[0] = t[0] << 1 ^ if carry != 0 { 0x87 } else { 0 };
                }
            }
            _ => {
                // CBC, its IV the sector's byte offset encrypted with the key.
                let mut iv = [0u8; 16];
                iv[..8].copy_from_slice(&phys.to_le_bytes());
                self.data.encrypt(&mut iv);
                let mut prev = iv;
                for b in s.chunks_exact_mut(16) {
                    let c: [u8; 16] = b.try_into().unwrap();
                    let mut x = c;
                    self.data.decrypt(&mut x);
                    for i in 0..16 {
                        b[i] = x[i] ^ prev[i];
                    }
                    prev = c;
                }
                if self.method <= 0x8001 {
                    self.elephant(phys, s);
                }
            }
        }
    }

    /// Vista's and 7's "Elephant" diffuser, undone (as Linux's dm-crypt does).
    fn elephant(&self, phys: u64, s: &mut [u8]) {
        let key = self.second.as_ref().unwrap();
        let mut ks = [0u8; 32];
        let mut es = [0u8; 16];
        es[..8].copy_from_slice(&phys.to_le_bytes());
        let mut k0 = es;
        key.encrypt(&mut k0);
        es[15] = 0x80;
        let mut k1 = es;
        key.encrypt(&mut k1);
        ks[..16].copy_from_slice(&k0);
        ks[16..].copy_from_slice(&k1);
        let mut d: Vec<u32> = s.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        diffuser_b_decrypt(&mut d);
        diffuser_a_decrypt(&mut d);
        for (k, w) in d.iter().enumerate() {
            s[4 * k..4 * k + 4].copy_from_slice(&w.to_le_bytes());
        }
        for chunk in s.chunks_exact_mut(32) {
            for (x, k) in chunk.iter_mut().zip(ks.iter()) {
                *x ^= k;
            }
        }
    }
}

fn diffuser_a_decrypt(d: &mut [u32]) {
    let n = d.len();
    for _ in 0..5 {
        let (mut i1, mut i2, mut i3) = (0usize, n - 2, n - 5);
        while i1 < n - 1 {
            d[i1] = d[i1].wrapping_add(d[i2] ^ d[i3].rotate_left(9));
            i1 += 1;
            i2 += 1;
            i3 += 1;
            if i3 >= n {
                i3 -= n;
            }
            d[i1] = d[i1].wrapping_add(d[i2] ^ d[i3]);
            i1 += 1;
            i2 += 1;
            i3 += 1;
            if i2 >= n {
                i2 -= n;
            }
            d[i1] = d[i1].wrapping_add(d[i2] ^ d[i3].rotate_left(13));
            i1 += 1;
            i2 += 1;
            i3 += 1;
            d[i1] = d[i1].wrapping_add(d[i2] ^ d[i3]);
            i1 += 1;
            i2 += 1;
            i3 += 1;
        }
    }
}

fn diffuser_b_decrypt(d: &mut [u32]) {
    let n = d.len();
    for _ in 0..3 {
        let (mut i1, mut i2, mut i3) = (0usize, 2usize, 5usize);
        while i1 < n - 1 {
            d[i1] = d[i1].wrapping_add(d[i2] ^ d[i3]);
            i1 += 1;
            i2 += 1;
            i3 += 1;
            d[i1] = d[i1].wrapping_add(d[i2] ^ d[i3].rotate_left(10));
            i1 += 1;
            i2 += 1;
            i3 += 1;
            if i2 >= n {
                i2 -= n;
            }
            d[i1] = d[i1].wrapping_add(d[i2] ^ d[i3]);
            i1 += 1;
            i2 += 1;
            i3 += 1;
            if i3 >= n {
                i3 -= n;
            }
            d[i1] = d[i1].wrapping_add(d[i2] ^ d[i3].rotate_left(25));
            i1 += 1;
            i2 += 1;
            i3 += 1;
        }
    }
}

/// A device that reads an unlocked volume decrypted, from block 0 (for mounting it).
pub struct Decrypting<'a> {
    pub dev: &'a mut dyn BlockDev,
    pub start: u64,
    pub key: &'a Key,
}

impl BlockDev for Decrypting<'_> {
    fn block_size(&self) -> usize {
        self.dev.block_size()
    }
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), FsError> {
        let at = lba * self.dev.block_size() as u64;
        self.key.read(self.dev, self.start, at, buf)
    }
}

/// AES (FIPS-197's examples) and SHA-256 checked (`tools/cdtest bitlocker`).
#[allow(dead_code)]
pub fn selftest() -> bool {
    let hex = |s: &str| -> Vec<u8> { (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect() };
    let mut ok = true;
    for (key, want) in [("000102030405060708090a0b0c0d0e0f", "69c4e0d86a7b0430d8cdb78070b4c55a"), ("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f", "8ea2b7ca516745bfeafc49904b496089")] {
        let aes = Aes::new(&hex(key));
        let mut b: [u8; 16] = hex("00112233445566778899aabbccddeeff").try_into().unwrap();
        aes.encrypt(&mut b);
        ok &= b[..] == hex(want)[..];
        aes.decrypt(&mut b);
        ok &= b[..] == hex("00112233445566778899aabbccddeeff")[..];
    }
    ok &= sha256(b"abc")[..] == hex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")[..];
    ok
}
