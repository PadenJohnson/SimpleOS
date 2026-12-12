//! Ed25519 signatures (RFC 8032), after TweetNaCl (public domain): checking a kernel's
//! signature in the boot loader and in Theos's updater, and making one in `mkimg`. Small
//! rather than fast: a check takes a few milliseconds.
//!
//! Field elements are 16 limbs of 16 bits (in i64s, with room for carries); points are
//! extended coordinates (X, Y, Z, T).

// (Shared: the boot loader, mkimg and Theos each use a part.)
#![allow(dead_code)]

use crate::sha512::Sha512;

type Gf = [i64; 16];

const GF0: Gf = [0; 16];
const GF1: Gf = [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const D: Gf = [0x78a3, 0x1359, 0x4dca, 0x75eb, 0xd8ab, 0x4141, 0x0a4d, 0x0070, 0xe898, 0x7779, 0x4079, 0x8cc7, 0xfe73, 0x2b6f, 0x6cee, 0x5203];
const D2: Gf = [0xf159, 0x26b2, 0x9b94, 0xebd6, 0xb156, 0x8283, 0x149a, 0x00e0, 0xd130, 0xeef3, 0x80f2, 0x198e, 0xfce7, 0x56df, 0xd9dc, 0x2406];
const X: Gf = [0xd51a, 0x8f25, 0x2d60, 0xc956, 0xa7b2, 0x9525, 0xc760, 0x692c, 0xdc5c, 0xfdd6, 0xe231, 0xc0a4, 0x53fe, 0xcd6e, 0x36d3, 0x2169];
const Y: Gf = [0x6658, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666];
const I: Gf = [0xa0b0, 0x4a0e, 0x1b27, 0xc4ee, 0xe478, 0xad2f, 0x1806, 0x2f43, 0xd7a7, 0x3dfb, 0x0099, 0x2b4d, 0xdf0b, 0x4fc1, 0x2480, 0x2b83];
/// The group's order, L = 2^252 + 27742317777372353535851937790883648493, little-endian.
const L: [i64; 32] = [0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10];

fn car(o: &mut Gf) {
    for i in 0..16 {
        let c = o[i] >> 16;
        o[i] -= c << 16;
        if i < 15 {
            o[i + 1] += c;
        } else {
            // 2^256 = 38 (mod 2^255 - 19)
            o[0] += 38 * c;
        }
    }
}

/// Swap p and q when b is 1 (in constant time).
fn sel(p: &mut Gf, q: &mut Gf, b: i64) {
    let c = !(b - 1);
    for i in 0..16 {
        let t = c & (p[i] ^ q[i]);
        p[i] ^= t;
        q[i] ^= t;
    }
}

fn pack25519(n: &Gf) -> [u8; 32] {
    let mut t = *n;
    car(&mut t);
    car(&mut t);
    car(&mut t);
    let mut m = GF0;
    for _ in 0..2 {
        m[0] = t[0] - 0xffed;
        for i in 1..15 {
            m[i] = t[i] - 0xffff - ((m[i - 1] >> 16) & 1);
            m[i - 1] &= 0xffff;
        }
        m[15] = t[15] - 0x7fff - ((m[14] >> 16) & 1);
        let b = (m[15] >> 16) & 1;
        m[14] &= 0xffff;
        sel(&mut t, &mut m, 1 - b);
    }
    let mut o = [0u8; 32];
    for i in 0..16 {
        o[2 * i] = t[i] as u8;
        o[2 * i + 1] = (t[i] >> 8) as u8;
    }
    o
}

fn neq(a: &Gf, b: &Gf) -> bool {
    pack25519(a) != pack25519(b)
}

fn parity(a: &Gf) -> u8 {
    pack25519(a)[0] & 1
}

fn unpack25519(n: &[u8; 32]) -> Gf {
    let mut o = GF0;
    for i in 0..16 {
        o[i] = n[2 * i] as i64 + ((n[2 * i + 1] as i64) << 8);
    }
    o[15] &= 0x7fff;
    o
}

fn add_(a: &Gf, b: &Gf) -> Gf {
    let mut o = GF0;
    for i in 0..16 {
        o[i] = a[i] + b[i];
    }
    o
}

fn sub(a: &Gf, b: &Gf) -> Gf {
    let mut o = GF0;
    for i in 0..16 {
        o[i] = a[i] - b[i];
    }
    o
}

fn mul(a: &Gf, b: &Gf) -> Gf {
    let mut t = [0i64; 31];
    for i in 0..16 {
        for j in 0..16 {
            t[i + j] += a[i] * b[j];
        }
    }
    for i in 0..15 {
        t[i] += 38 * t[i + 16];
    }
    let mut o = GF0;
    o.copy_from_slice(&t[..16]);
    car(&mut o);
    car(&mut o);
    o
}

fn sq(a: &Gf) -> Gf {
    mul(a, a)
}

fn inv(i: &Gf) -> Gf {
    let mut c = *i;
    for a in (0..=253).rev() {
        c = sq(&c);
        if a != 2 && a != 4 {
            c = mul(&c, i);
        }
    }
    c
}

fn pow2523(i: &Gf) -> Gf {
    let mut c = *i;
    for a in (0..=250).rev() {
        c = sq(&c);
        if a != 1 {
            c = mul(&c, i);
        }
    }
    c
}

type Point = [Gf; 4];

fn padd(p: &mut Point, q: &Point) {
    let a = mul(&sub(&p[1], &p[0]), &sub(&q[1], &q[0]));
    let b = mul(&add_(&p[0], &p[1]), &add_(&q[0], &q[1]));
    let c = mul(&mul(&p[3], &q[3]), &D2);
    let d = mul(&p[2], &q[2]);
    let d = add_(&d, &d);
    let e = sub(&b, &a);
    let f = sub(&d, &c);
    let g = add_(&d, &c);
    let h = add_(&b, &a);
    p[0] = mul(&e, &f);
    p[1] = mul(&h, &g);
    p[2] = mul(&g, &f);
    p[3] = mul(&e, &h);
}

fn cswap(p: &mut Point, q: &mut Point, b: u8) {
    for i in 0..4 {
        sel(&mut p[i], &mut q[i], b as i64);
    }
}

fn pack(p: &Point) -> [u8; 32] {
    let zi = inv(&p[2]);
    let tx = mul(&p[0], &zi);
    let ty = mul(&p[1], &zi);
    let mut r = pack25519(&ty);
    r[31] ^= parity(&tx) << 7;
    r
}

fn scalarmult(q: &mut Point, s: &[u8; 32]) -> Point {
    let mut p: Point = [GF0, GF1, GF1, GF0];
    for i in (0..256).rev() {
        let b = (s[i / 8] >> (i & 7)) & 1;
        cswap(&mut p, q, b);
        let pc = p;
        padd(q, &pc);
        let pc = p;
        padd(&mut p, &pc);
        cswap(&mut p, q, b);
    }
    p
}

fn scalarbase(s: &[u8; 32]) -> Point {
    let mut q: Point = [X, Y, GF1, mul(&X, &Y)];
    scalarmult(&mut q, s)
}

/// x (64 limbs of 8 bits) mod L, into 32 bytes.
fn mod_l(x: &mut [i64; 64]) -> [u8; 32] {
    for i in (32..64).rev() {
        let mut carry = 0;
        let mut j = i - 32;
        while j < i - 12 {
            x[j] += carry - 16 * x[i] * L[j - (i - 32)];
            carry = (x[j] + 128) >> 8;
            x[j] -= carry << 8;
            j += 1;
        }
        x[j] += carry;
        x[i] = 0;
    }
    let mut carry = 0;
    for j in 0..32 {
        x[j] += carry - (x[31] >> 4) * L[j];
        carry = x[j] >> 8;
        x[j] &= 255;
    }
    for j in 0..32 {
        x[j] -= carry * L[j];
    }
    let mut r = [0u8; 32];
    for i in 0..32 {
        x[i + 1] += x[i] >> 8;
        r[i] = (x[i] & 255) as u8;
    }
    r
}

fn reduce(h: &[u8; 64]) -> [u8; 32] {
    let mut x = [0i64; 64];
    for i in 0..64 {
        x[i] = h[i] as i64;
    }
    mod_l(&mut x)
}

/// -A from its 32-byte form (None if it isn't a point on the curve).
fn unpack_neg(p: &[u8; 32]) -> Option<Point> {
    let mut r: Point = [GF0, unpack25519(p), GF1, GF0];
    let num = sq(&r[1]);
    let den = mul(&num, &D);
    let num = sub(&num, &r[2]);
    let den = add_(&r[2], &den);
    let den2 = sq(&den);
    let den4 = sq(&den2);
    let den6 = mul(&den4, &den2);
    let mut t = mul(&mul(&den6, &num), &den);
    t = pow2523(&t);
    t = mul(&mul(&mul(&t, &num), &den), &den);
    r[0] = mul(&t, &den);
    let chk = mul(&sq(&r[0]), &den);
    if neq(&chk, &num) {
        r[0] = mul(&r[0], &I);
    }
    let chk = mul(&sq(&r[0]), &den);
    if neq(&chk, &num) {
        return None;
    }
    if parity(&r[0]) == p[31] >> 7 {
        r[0] = sub(&GF0, &r[0]);
    }
    r[3] = mul(&r[0], &r[1]);
    Some(r)
}

/// The secret scalar and the second half of the hash, from a 32-byte secret key (seed).
fn expand(seed: &[u8; 32]) -> ([u8; 32], [u8; 32]) {
    let d = crate::sha512::sha512(seed);
    let mut a = [0u8; 32];
    a.copy_from_slice(&d[..32]);
    a[0] &= 248;
    a[31] &= 127;
    a[31] |= 64;
    let mut prefix = [0u8; 32];
    prefix.copy_from_slice(&d[32..]);
    (a, prefix)
}

/// The public key belonging to a secret key.
pub fn public_key(seed: &[u8; 32]) -> [u8; 32] {
    pack(&scalarbase(&expand(seed).0))
}

/// Sign `message` (given in parts, read twice) with secret key `seed`.
pub fn sign(seed: &[u8; 32], message: &[&[u8]]) -> [u8; 64] {
    let (a, prefix) = expand(seed);
    let pk = pack(&scalarbase(&a));
    let mut h = Sha512::new();
    h.update(&prefix);
    for m in message {
        h.update(m);
    }
    let r = reduce(&h.finish());
    let big_r = pack(&scalarbase(&r));
    let mut h = Sha512::new();
    h.update(&big_r);
    h.update(&pk);
    for m in message {
        h.update(m);
    }
    let k = reduce(&h.finish());
    let mut x = [0i64; 64];
    for i in 0..32 {
        x[i] = r[i] as i64;
    }
    for i in 0..32 {
        for j in 0..32 {
            x[i + j] += k[i] as i64 * a[j] as i64;
        }
    }
    let s = mod_l(&mut x);
    let mut sig = [0u8; 64];
    sig[..32].copy_from_slice(&big_r);
    sig[32..].copy_from_slice(&s);
    sig
}

/// Whether `sig` is `public`'s signature of `message` (given in parts).
pub fn verify(public: &[u8; 32], message: &[&[u8]], sig: &[u8; 64]) -> bool {
    // S must be below L (no second form of the same signature).
    let s: &[u8; 32] = sig[32..].try_into().unwrap();
    let mut below = false;
    for i in (0..32).rev() {
        if (s[i] as i64) != L[i] {
            below = (s[i] as i64) < L[i];
            break;
        }
    }
    if !below {
        return false;
    }
    let Some(mut q) = unpack_neg(public) else { return false };
    let mut h = Sha512::new();
    h.update(&sig[..32]);
    h.update(public);
    for m in message {
        h.update(m);
    }
    let k = reduce(&h.finish());
    let mut p = scalarmult(&mut q, &k);
    let sb = scalarbase(s);
    padd(&mut p, &sb);
    pack(&p) == sig[..32]
}
