//! The cryptography WPA2 needs, and nothing more: SHA-1 and HMAC-SHA-1 (the password turned
//! into a key with PBKDF2, the keys derived from it with 802.11's PRF, and the handshake
//! messages' integrity checks), AES-128 (CCMP, which encrypts every frame, and the key wrap
//! that carries the group key), all written out here so nothing outside is needed.
//!
//! Checked against the standards' own test vectors in `tools/wifitest`.

use alloc::vec;
use alloc::vec::Vec;

// ---- SHA-1 -----------------------------------------------------------------------------------

#[derive(Clone)]
pub struct Sha1 {
    h: [u32; 5],
    buf: [u8; 64],
    n: usize,
    len: u64,
}

impl Sha1 {
    pub fn new() -> Sha1 {
        Sha1 { h: [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0], buf: [0; 64], n: 0, len: 0 }
    }

    fn block(h: &mut [u32; 5], b: &[u8]) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut bb, mut c, mut d, mut e] = *h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((bb & c) | (!bb & d), 0x5A82_7999),
                20..=39 => (bb ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((bb & c) | (bb & d) | (c & d), 0x8F1B_BCDC),
                _ => (bb ^ c ^ d, 0xCA62_C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            e = d;
            d = c;
            c = bb.rotate_left(30);
            bb = a;
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, bb, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.len += data.len() as u64;
        if self.n > 0 {
            let take = (64 - self.n).min(data.len());
            self.buf[self.n..self.n + take].copy_from_slice(&data[..take]);
            self.n += take;
            data = &data[take..];
            if self.n < 64 {
                return;
            }
            let b = self.buf;
            Self::block(&mut self.h, &b);
            self.n = 0;
        }
        while data.len() >= 64 {
            Self::block(&mut self.h, &data[..64]);
            data = &data[64..];
        }
        self.buf[..data.len()].copy_from_slice(data);
        self.n = data.len();
    }

    pub fn finish(mut self) -> [u8; 20] {
        let bits = self.len * 8;
        self.update(&[0x80]);
        while self.n != 56 {
            self.update(&[0]);
        }
        self.update(&bits.to_be_bytes());
        let mut out = [0u8; 20];
        for (k, v) in self.h.iter().enumerate() {
            out[k * 4..k * 4 + 4].copy_from_slice(&v.to_be_bytes());
        }
        out
    }
}

pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut s = Sha1::new();
    s.update(data);
    s.finish()
}

/// HMAC-SHA-1 with its two keyed starting points worked out once, for many messages under
/// one key (PBKDF2 makes 8192 of them).
#[derive(Clone)]
pub struct Hmac {
    inner: Sha1,
    outer: Sha1,
}

impl Hmac {
    pub fn new(key: &[u8]) -> Hmac {
        let mut k = [0u8; 64];
        if key.len() > 64 {
            k[..20].copy_from_slice(&sha1(key));
        } else {
            k[..key.len()].copy_from_slice(key);
        }
        let (mut inner, mut outer) = (Sha1::new(), Sha1::new());
        inner.update(&k.map(|b| b ^ 0x36));
        outer.update(&k.map(|b| b ^ 0x5C));
        Hmac { inner, outer }
    }

    /// The code of a message given in parts.
    pub fn mac(&self, parts: &[&[u8]]) -> [u8; 20] {
        let mut i = self.inner.clone();
        for p in parts {
            i.update(p);
        }
        let mut o = self.outer.clone();
        o.update(&i.finish());
        o.finish()
    }
}

pub fn hmac_sha1(key: &[u8], parts: &[&[u8]]) -> [u8; 20] {
    Hmac::new(key).mac(parts)
}

/// PBKDF2 with HMAC-SHA-1: how WPA turns a network's password and name into its 256-bit
/// key (4096 rounds).
pub fn pbkdf2_sha1(password: &[u8], salt: &[u8], rounds: u32, out: &mut [u8]) {
    let h = Hmac::new(password);
    for (block, chunk) in out.chunks_mut(20).enumerate() {
        let index = (block as u32 + 1).to_be_bytes();
        let mut u = h.mac(&[salt, &index]);
        let mut t = u;
        for _ in 1..rounds {
            u = h.mac(&[&u]);
            for (a, b) in t.iter_mut().zip(u) {
                *a ^= b;
            }
        }
        chunk.copy_from_slice(&t[..chunk.len()]);
    }
}

/// The key for a WPA2 network with this password ("passphrase") and name.
pub fn wpa_psk(passphrase: &str, ssid: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 32];
    pbkdf2_sha1(passphrase.as_bytes(), ssid, 4096, &mut k);
    k
}

/// 802.11's pseudo-random function: `len` bytes from a key, a label and some data.
pub fn prf(key: &[u8], label: &[u8], data: &[u8], len: usize) -> Vec<u8> {
    let h = Hmac::new(key);
    let mut out = Vec::with_capacity(len + 20);
    let mut i = 0u8;
    while out.len() < len {
        out.extend_from_slice(&h.mac(&[label, &[0], data, &[i]]));
        i += 1;
    }
    out.truncate(len);
    out
}

// ---- AES-128 ---------------------------------------------------------------------------------

const SBOX: [u8; 256] = {
    // Built at compile time: the multiplicative inverse in GF(2^8), then the affine map.
    let mut s = [0u8; 256];
    let mut p: u8 = 1;
    let mut q: u8 = 1;
    loop {
        // p times 3, q divided by 3.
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

const INV_SBOX: [u8; 256] = {
    let mut inv = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        inv[SBOX[i] as usize] = i as u8;
        i += 1;
    }
    inv
};

fn xtime(b: u8) -> u8 {
    (b << 1) ^ if b & 0x80 != 0 { 0x1B } else { 0 }
}

fn gmul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0;
    while b != 0 {
        if b & 1 != 0 {
            p ^= a;
        }
        a = xtime(a);
        b >>= 1;
    }
    p
}

/// AES-128 with its key expanded.
#[derive(Clone)]
pub struct Aes {
    rk: [[u8; 16]; 11],
}

impl Aes {
    pub fn new(key: &[u8; 16]) -> Aes {
        let mut w = [[0u8; 4]; 44];
        for i in 0..4 {
            w[i].copy_from_slice(&key[i * 4..i * 4 + 4]);
        }
        let mut rcon = 1u8;
        for i in 4..44 {
            let mut t = w[i - 1];
            if i % 4 == 0 {
                t = [SBOX[t[1] as usize] ^ rcon, SBOX[t[2] as usize], SBOX[t[3] as usize], SBOX[t[0] as usize]];
                rcon = xtime(rcon);
            }
            for k in 0..4 {
                w[i][k] = w[i - 4][k] ^ t[k];
            }
        }
        let mut rk = [[0u8; 16]; 11];
        for r in 0..11 {
            for c in 0..4 {
                rk[r][c * 4..c * 4 + 4].copy_from_slice(&w[r * 4 + c]);
            }
        }
        Aes { rk }
    }

    pub fn encrypt(&self, b: &mut [u8; 16]) {
        for k in 0..16 {
            b[k] ^= self.rk[0][k];
        }
        for round in 1..11 {
            for x in b.iter_mut() {
                *x = SBOX[*x as usize];
            }
            // Shift rows (the state is column after column).
            let t = *b;
            for c in 0..4 {
                for r in 0..4 {
                    b[c * 4 + r] = t[((c + r) % 4) * 4 + r];
                }
            }
            if round != 10 {
                for c in 0..4 {
                    let col = [b[c * 4], b[c * 4 + 1], b[c * 4 + 2], b[c * 4 + 3]];
                    let all = col[0] ^ col[1] ^ col[2] ^ col[3];
                    for r in 0..4 {
                        b[c * 4 + r] = col[r] ^ all ^ xtime(col[r] ^ col[(r + 1) % 4]);
                    }
                }
            }
            for k in 0..16 {
                b[k] ^= self.rk[round][k];
            }
        }
    }

    pub fn decrypt(&self, b: &mut [u8; 16]) {
        for k in 0..16 {
            b[k] ^= self.rk[10][k];
        }
        for round in (0..10).rev() {
            let t = *b;
            for c in 0..4 {
                for r in 0..4 {
                    b[((c + r) % 4) * 4 + r] = t[c * 4 + r];
                }
            }
            for x in b.iter_mut() {
                *x = INV_SBOX[*x as usize];
            }
            for k in 0..16 {
                b[k] ^= self.rk[round][k];
            }
            if round != 0 {
                for c in 0..4 {
                    let col = [b[c * 4], b[c * 4 + 1], b[c * 4 + 2], b[c * 4 + 3]];
                    for r in 0..4 {
                        b[c * 4 + r] = gmul(col[r], 14) ^ gmul(col[(r + 1) % 4], 11) ^ gmul(col[(r + 2) % 4], 13) ^ gmul(col[(r + 3) % 4], 9);
                    }
                }
            }
        }
    }
}

/// AES key unwrap (RFC 3394): how the group key reaches the station. None if the check
/// value doesn't come out right (wrong key, or damaged).
pub fn aes_unwrap(kek: &[u8; 16], data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 24 || data.len() % 8 != 0 {
        return None;
    }
    let aes = Aes::new(kek);
    let n = data.len() / 8 - 1;
    let mut a = [0u8; 8];
    a.copy_from_slice(&data[..8]);
    let mut r: Vec<[u8; 8]> = data[8..].chunks(8).map(|c| c.try_into().unwrap()).collect();
    for j in (0..6).rev() {
        for i in (1..=n).rev() {
            let t = (n * j + i) as u64;
            let mut b = [0u8; 16];
            for k in 0..8 {
                b[k] = a[k] ^ t.to_be_bytes()[k];
            }
            b[8..].copy_from_slice(&r[i - 1]);
            aes.decrypt(&mut b);
            a.copy_from_slice(&b[..8]);
            r[i - 1].copy_from_slice(&b[8..]);
        }
    }
    (a == [0xA6; 8]).then(|| r.concat())
}

/// AES key wrap (RFC 3394), the other way (for the tests' pretend access point).
#[allow(dead_code)]
pub fn aes_wrap(kek: &[u8; 16], data: &[u8]) -> Vec<u8> {
    let aes = Aes::new(kek);
    let n = data.len() / 8;
    let mut a = [0xA6u8; 8];
    let mut r: Vec<[u8; 8]> = data.chunks(8).map(|c| c.try_into().unwrap()).collect();
    for j in 0..6 {
        for i in 1..=n {
            let mut b = [0u8; 16];
            b[..8].copy_from_slice(&a);
            b[8..].copy_from_slice(&r[i - 1]);
            aes.encrypt(&mut b);
            let t = ((n * j + i) as u64).to_be_bytes();
            for k in 0..8 {
                a[k] = b[k] ^ t[k];
            }
            r[i - 1].copy_from_slice(&b[8..]);
        }
    }
    let mut out = a.to_vec();
    for x in r {
        out.extend_from_slice(&x);
    }
    out
}

// ---- CCMP ------------------------------------------------------------------------------------

/// What CCMP needs of a frame's header: the extra authenticated data (the header with the
/// bits that may change on the way masked off) and the nonce's first byte and address.
fn ccmp_aad(hdr: &[u8]) -> (Vec<u8>, u8, [u8; 6]) {
    let fc = [hdr[0], hdr[1]];
    let is_data = fc[0] & 0x0C == 0x08;
    let qos = is_data && fc[0] & 0x80 != 0;
    let a4 = fc[1] & 0x03 == 0x03;
    let mut aad = Vec::with_capacity(32);
    // Frame control: data subtype bits, retry, power management and more data cleared;
    // protected set; order cleared when there's QoS.
    let fc0 = if is_data { fc[0] & 0x8F } else { fc[0] };
    let fc1 = (fc[1] & 0xC7 & if qos { 0x7F } else { 0xFF }) | 0x40;
    aad.extend_from_slice(&[fc0, fc1]);
    aad.extend_from_slice(&hdr[4..22]);
    // Sequence control: only the fragment number.
    aad.extend_from_slice(&[hdr[22] & 0x0F, 0]);
    let mut at = 24;
    if a4 {
        aad.extend_from_slice(&hdr[24..30]);
        at = 30;
    }
    let mut priority = 0;
    if qos {
        priority = hdr[at] & 0x0F;
        aad.extend_from_slice(&[hdr[at] & 0x0F, 0]);
    }
    let mut a2 = [0u8; 6];
    a2.copy_from_slice(&hdr[10..16]);
    (aad, priority, a2)
}

/// CCM's counter blocks and authentication over (`aad`, `msg`), with this nonce.
fn ccm(aes: &Aes, nonce: &[u8; 13], aad: &[u8], msg: &mut [u8], encrypt: bool) -> [u8; 8] {
    // The authentication tag: CBC-MAC over B0, the AAD (with its length), the message.
    let mut x = [0u8; 16];
    x[0] = 0x59; // AAD present, M = 8, L = 2
    x[1..14].copy_from_slice(nonce);
    x[14..16].copy_from_slice(&(msg.len() as u16).to_be_bytes());
    aes.encrypt(&mut x);
    let mut block = vec![(aad.len() >> 8) as u8, aad.len() as u8];
    block.extend_from_slice(aad);
    block.resize(block.len().div_ceil(16) * 16, 0);
    let mac_over = |x: &mut [u8; 16], data: &[u8]| {
        for chunk in data.chunks(16) {
            for (k, b) in chunk.iter().enumerate() {
                x[k] ^= b;
            }
            aes.encrypt(x);
        }
    };
    mac_over(&mut x, &block);
    let counter = |i: u16| {
        let mut a = [0u8; 16];
        a[0] = 0x01;
        a[1..14].copy_from_slice(nonce);
        a[14..16].copy_from_slice(&i.to_be_bytes());
        aes.encrypt(&mut a);
        a
    };
    // Encrypting: the MAC is over the plain text, so before it's changed; decrypting, after.
    if encrypt {
        mac_over(&mut x, msg);
    }
    for (i, chunk) in msg.chunks_mut(16).enumerate() {
        let s = counter(i as u16 + 1);
        for (k, b) in chunk.iter_mut().enumerate() {
            *b ^= s[k];
        }
    }
    if !encrypt {
        mac_over(&mut x, msg);
    }
    let s0 = counter(0);
    core::array::from_fn(|k| x[k] ^ s0[k])
}

fn nonce(priority: u8, a2: &[u8; 6], pn: u64) -> [u8; 13] {
    let mut n = [0u8; 13];
    n[0] = priority;
    n[1..7].copy_from_slice(a2);
    n[7..13].copy_from_slice(&pn.to_be_bytes()[2..8]);
    n
}

/// Encrypt a frame's body with CCMP: the header (`hdr`, its Protected bit is set here) and
/// the body in, the whole protected frame out (header, CCMP header with the packet number
/// and key index, encrypted body, MIC).
pub fn ccmp_encrypt(aes: &Aes, hdr: &[u8], body: &[u8], pn: u64, key_id: u8) -> Vec<u8> {
    let mut h = hdr.to_vec();
    h[1] |= 0x40;
    let (aad, priority, a2) = ccmp_aad(&h);
    let p = pn.to_le_bytes();
    let mut out = h;
    out.extend_from_slice(&[p[0], p[1], 0, 0x20 | (key_id << 6), p[2], p[3], p[4], p[5]]);
    let mut msg = body.to_vec();
    let mic = ccm(aes, &nonce(priority, &a2, pn), &aad, &mut msg, true);
    out.extend_from_slice(&msg);
    out.extend_from_slice(&mic);
    out
}

/// The packet number and key index of a CCMP-protected frame whose header is `hdr_len` long.
pub fn ccmp_pn(frame: &[u8], hdr_len: usize) -> Option<(u64, u8)> {
    let c = frame.get(hdr_len..hdr_len + 8)?;
    if c[3] & 0x20 == 0 {
        return None;
    }
    Some((u64::from_le_bytes([c[0], c[1], c[4], c[5], c[6], c[7], 0, 0]), c[3] >> 6))
}

/// Decrypt a CCMP-protected frame: its body in plain text, or None if the MIC doesn't
/// match (wrong key, or tampered with).
pub fn ccmp_decrypt(aes: &Aes, frame: &[u8], hdr_len: usize) -> Option<Vec<u8>> {
    if frame.len() < hdr_len + 16 {
        return None;
    }
    let (pn, _) = ccmp_pn(frame, hdr_len)?;
    let (aad, priority, a2) = ccmp_aad(&frame[..hdr_len]);
    let mut msg = frame[hdr_len + 8..frame.len() - 8].to_vec();
    let mic = ccm(aes, &nonce(priority, &a2, pn), &aad, &mut msg, false);
    // (Compared in full, whatever differs, as it should be.)
    let diff = mic.iter().zip(&frame[frame.len() - 8..]).fold(0u8, |d, (a, b)| d | (a ^ b));
    (diff == 0).then_some(msg)
}
