//! Colours for the scenes drawn in 3D' own pictures (a palette, a coat): mixing two, and
//! making one from its parts. Free of the kernel.

/// `a` towards `b` by `t` (0..=256).
#[inline]
pub fn mix(a: u32, b: u32, t: u32) -> u32 {
    let t = t.min(256);
    let u = 256 - t;
    let rb = ((a & 0xFF00FF) * u + (b & 0xFF00FF) * t) >> 8 & 0xFF00FF;
    let g = ((a & 0xFF00) * u + (b & 0xFF00) * t) >> 8 & 0xFF00;
    rb | g
}

/// A colour from its parts.
pub const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r << 16 | g << 8 | b
}
