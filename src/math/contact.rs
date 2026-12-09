//! Touching, as mathematics: the few rules every solid thing obeys where it meets another,
//! written once for whatever simulates solid things (`rigid3` now; `rigid` keeps its older
//! way for the moment, and shares only the sorting of bodies into groups that touch:
//! `islands`).
//!
//! What nature does when things touch is one well-posed problem, not a list of fixes:
//!
//! - **Not into each other** (Signorini): along the line between two touching points the
//!   two may part or stay, never close; and they push on each other only while touching,
//!   never pull. A push that is 0 or more, a gap that is 0 or more, and never both more.
//! - **Friction** (Coulomb): the push along the surface is at most a share of the push
//!   into it. Within that it's whatever stops the slipping; at the limit it points against
//!   the slip (it takes as much energy out as it can). All such pushes make a cone.
//! - **As near free motion as that allows** (Gauss's principle of least constraint): of
//!   all the motions the first two permit, the one that changes least what the bodies
//!   would have done untouched, measured by their masses. That makes the answer one
//!   point (the lowest of a bowl-shaped function), which is why it can be found by going
//!   downhill one push at a time, in any order, starting from the last answer; and why
//!   touching can only take energy out, never put it in.
//!
//! Stated so, the things that had each been patched separately go away together: a box on
//! a slope is held exactly (no motion is the lowest point while friction can hold it), a
//! tower doesn't tremble (it starts each small step from an answer that was already
//! right), and things that overlap come apart at a chosen pace (`Soft`: a spring and a
//! damper worked out exactly for the step, never overshooting) instead of being shot out.
//!
//! Each "row" is one direction between two bodies along which they push: its speed is
//! measured, and a push changes it by `1 / k_inv` for each unit. The pushes are kept from
//! one small step to the next (`held`), which is where the next answer starts.

use alloc::vec::Vec;

/// How firmly an overlap (or a joint's error) is undone: as a spring and damper would,
/// stepped exactly (Catto's soft constraints, as Box2D 3 uses them).
#[derive(Clone, Copy, Debug)]
pub struct Soft {
    /// The closing speed asked for, per unit of error.
    pub bias_rate: f64,
    /// The share of the push that would end the row's speed that's given.
    pub mass_scale: f64,
    /// The share of the push already held that's given back.
    pub impulse_scale: f64,
}

/// Quite stiff: the row's speed is ended outright.
pub const RIGID: Soft = Soft { bias_rate: 0.0, mass_scale: 1.0, impulse_scale: 0.0 };

/// A spring swinging `hertz` times a second, damped by `ratio` (1: it just doesn't
/// overshoot), over a small step `h`.
pub fn soft(hertz: f64, ratio: f64, h: f64) -> Soft {
    if hertz <= 0.0 || h <= 0.0 {
        return RIGID;
    }
    let omega = core::f64::consts::TAU * hertz;
    let a1 = 2.0 * ratio + h * omega;
    let a2 = h * omega * a1;
    let a3 = 1.0 / (1.0 + a2);
    Soft { bias_rate: omega / a1, mass_scale: a2 * a3, impulse_scale: a3 }
}

/// What two points a gap `gap` apart ask of their closing speed over a small step `h`:
/// apart, they may close the gap and no more (so nothing arrives inside anything);
/// overlapping, they're to part as `soft` says, no faster than `max_push`; with `firm`
/// false, only not to close (the pass that takes the parting speed off again). Returns
/// the speed to add to the measured one, and the two scales.
#[inline]
pub fn ask(gap: f64, h: f64, soft: &Soft, max_push: f64, firm: bool) -> (f64, f64, f64) {
    if gap > 0.0 {
        (gap / h, 1.0, 0.0)
    } else if firm {
        ((soft.bias_rate * gap).max(-max_push), soft.mass_scale, soft.impulse_scale)
    } else {
        (0.0, 1.0, 0.0)
    }
}

/// The change in a row's push: what ends its speed (`speed` measured, `bias` added), as
/// firmly as the scales say, given what it holds already.
#[inline]
pub fn more(k_inv: f64, speed: f64, bias: f64, mass_scale: f64, impulse_scale: f64, held: f64) -> f64 {
    -k_inv * mass_scale * (speed + bias) - impulse_scale * held
}

/// Coulomb's cone: the push along a surface, `t` (its two directions), kept within what
/// the push into the surface, `pressed`, allows: as it is while under `grip` times that
/// (holding), and otherwise turned down to `slide` times it (sliding), in the same
/// direction.
#[inline]
pub fn cone(t: [f64; 2], pressed: f64, grip: f64, slide: f64) -> [f64; 2] {
    let size = libm::sqrt(t[0] * t[0] + t[1] * t[1]);
    if size <= grip * pressed {
        return t;
    }
    if size <= 0.0 || pressed <= 0.0 {
        return [0.0, 0.0];
    }
    let k = slide.min(grip) * pressed / size;
    [t[0] * k, t[1] * k]
}

/// Newton's rule for a bounce: two points that met at `approach` (negative: closing) and
/// bounce by `bounce` are to part at that share of it.
#[inline]
pub fn part_at(approach: f64, bounce: f64) -> f64 {
    -bounce * approach.min(0.0)
}

/// The groups of moving bodies that touch or are joined (union-find): each body's group.
/// Both engines sort their bodies into these: a group at rest sleeps together, and groups
/// are worked out apart.
pub fn islands(n: usize, links: impl Iterator<Item = (usize, usize)>) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for (a, b) in links {
        let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
        if ra != rb {
            parent[ra.max(rb)] = ra.min(rb);
        }
    }
    (0..n).map(|i| root(&mut parent, i)).collect()
}
