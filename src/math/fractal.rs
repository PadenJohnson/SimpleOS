//! The Mandelbrot set: the points c for which z, starting at 0 and made z² + c again and
//! again, never runs off. Coloured by how soon it runs off, smoothly (the count less how far
//! past the edge it got: n + 1 - log2(log2 |z|)), so the colours flow instead of banding.
//!
//! Four points at once in single precision while the picture is wide (its pixels 1e-6 apart
//! or more, single precision's limit); double precision, one point at a time, deeper (to
//! about 1e-13, its own). Points in the big heart-shaped part and the round bulb left of
//! it, which never run off, are known at once by a formula, and never iterated.

use super::f4;

/// How far z may get before it's taken to run off (far, so the smooth count is smooth).
const ESCAPE: f32 = 256.0;

/// In the heart (main cardioid) or the bulb left of it: never runs off.
#[inline]
pub fn inside_known(x: f64, y: f64) -> bool {
    let q = (x - 0.25) * (x - 0.25) + y * y;
    q * (q + (x - 0.25)) <= 0.25 * y * y || (x + 1.0) * (x + 1.0) + y * y <= 0.0625
}

/// The smooth count for c = (x, y), in double precision; -1: it didn't run off in `most`.
pub fn escape(x: f64, y: f64, most: u32) -> f32 {
    if inside_known(x, y) {
        return -1.0;
    }
    let (mut zr, mut zi) = (0.0f64, 0.0f64);
    let r2 = (ESCAPE * ESCAPE) as f64;
    for n in 0..most {
        let (zr2, zi2) = (zr * zr, zi * zi);
        if zr2 + zi2 > r2 {
            return smooth(n, (zr2 + zi2) as f32);
        }
        zi = 2.0 * zr * zi + y;
        zr = zr2 - zi2 + x;
    }
    -1.0
}

#[inline]
fn smooth(n: u32, mag2: f32) -> f32 {
    // log2(log2 |z|) with |z|² = mag2.
    let l = libm::log2f(0.5 * libm::log2f(mag2.max(1.0001)));
    (n as f32 + 1.0 - l).max(0.0)
}

/// Four points at once (single precision): their smooth counts (-1: didn't run off).
pub fn escape4(x: [f32; 4], y: [f32; 4], most: u32) -> [f32; 4] {
    let (cx, cy) = (f4::load(&x, 0), f4::load(&y, 0));
    let (mut zr, mut zi) = (f4::splat(0.0), f4::splat(0.0));
    let r2 = f4::splat(ESCAPE * ESCAPE);
    let two = f4::splat(2.0);
    let mut out = [-1.0f32; 4];
    let mut done = 0u32;
    for (k, o) in out.iter_mut().enumerate() {
        if inside_known(x[k] as f64, y[k] as f64) {
            *o = -1.0;
            done |= 1 << k;
        }
    }
    let mut n = 0;
    while n < most && done != 0xF {
        let (zr2, zi2) = (f4::mul(zr, zr), f4::mul(zi, zi));
        let mag = f4::add(zr2, zi2);
        // Which have just run off.
        let out_now = f4::bits(f4::le(r2, mag)) & !done;
        if out_now != 0 {
            let m = f4::store(mag);
            for k in 0..4 {
                if out_now & (1 << k) != 0 {
                    out[k] = smooth(n, m[k]);
                }
            }
            done |= out_now;
        }
        zi = f4::madd(cy, f4::mul(two, zr), zi);
        zr = f4::add(f4::sub(zr2, zi2), cx);
        n += 1;
    }
    out
}

/// A row of `out.len()` points from x0, `dx` apart, at height y: single precision four at
/// once if the points are far enough apart for it, else double.
pub fn row(out: &mut [f32], x0: f64, dx: f64, y: f64, most: u32) {
    let fine = dx.abs() < 2e-6 * (x0.abs().max(y.abs()).max(1.0));
    if fine {
        for (i, o) in out.iter_mut().enumerate() {
            *o = escape(x0 + dx * i as f64, y, most);
        }
        return;
    }
    let mut i = 0;
    while i + 4 <= out.len() {
        let xs: [f32; 4] = core::array::from_fn(|k| (x0 + dx * (i + k) as f64) as f32);
        let r = escape4(xs, [y as f32; 4], most);
        out[i..i + 4].copy_from_slice(&r);
        i += 4;
    }
    for (k, o) in out[i..].iter_mut().enumerate() {
        *o = escape(x0 + dx * (i + k) as f64, y, most);
    }
}

/// How many times to iterate at a zoom where the picture is `width` across: more the deeper,
/// as the detail there takes longer to show.
pub fn depth_for(width: f64) -> u32 {
    let zoom = (3.0 / width.max(1e-16)).max(1.0);
    (120.0 + 70.0 * libm::log2(zoom)) as u32
}
