//! Sines and cosines of a fraction of a turn (`t` turns = 2πt radians). Sampling turns
//! random numbers into angles all the time (a direction round a normal, a place on a disc);
//! `libm`'s functions handle any angle to the last bit, which costs. Here: the turn is cut
//! to the nearest quarter (a rotation by whole quarters is exact: the two swapped and their
//! signs changed, without a branch), and the eighth of a turn left either side is a short
//! polynomial (Cephes's single-precision ones: within 2e-7 of the true value everywhere,
//! as `tools/mathtest` checks).

const TAU: f32 = core::f32::consts::TAU;

/// (sin 2πt, cos 2πt), for any `t` (the whole turns drop out).
#[inline]
pub fn sincos_turns(t: f32) -> (f32, f32) {
    // Nearest quarter turn, and what's left (at most an eighth either way).
    let qi = if t >= 0.0 { (t * 4.0 + 0.5) as i32 } else { (t * 4.0 - 0.5) as i32 };
    let x = (t - qi as f32 * 0.25) * TAU;
    let z = x * x;
    // sin x and cos x for |x| <= pi/4.
    let s = x + x * z * (-1.666_665_5e-1 + z * (8.332_161e-3 + z * -1.951_529_6e-4));
    let c = 1.0 - 0.5 * z + z * z * (4.166_664_6e-2 + z * (-1.388_731_6e-3 + z * 2.443_315_7e-5));
    // Turned on by q quarters: odd ones swap the two; the sine is negative in the third and
    // fourth quarters, the cosine in the second and third.
    let odd = qi & 1 != 0;
    let (a, b) = if odd { (c, s) } else { (s, c) };
    let neg_s = ((qi >> 1) & 1) as u32;
    let neg_c = (((qi + 1) >> 1) & 1) as u32;
    (f32::from_bits(a.to_bits() ^ (neg_s << 31)), f32::from_bits(b.to_bits() ^ (neg_c << 31)))
}

/// (sin x, cos x) for an angle in radians (within a few turns of 0: further out, the
/// fraction of a turn loses its last bits).
#[inline]
pub fn sincos(x: f32) -> (f32, f32) {
    sincos_turns(x * (1.0 / TAU))
}
