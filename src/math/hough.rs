//! How far a photo leans: its strongest straight lines near level (a horizon, a shelf, a
//! roof) or near upright (a wall's edge, a door, a lamp post), found by the Hough
//! transform, and the turn that would make them level or upright.
//!
//! Each strong edge (Sobel's gradient, the strongest tenth of the picture) votes for the
//! lines through it whose direction agrees with its own within two degrees, in steps of a
//! tenth of a degree and a pixel (each line as its angle and its distance from the corner).
//! The line with the most votes, its angle refined between its neighbours, gives the lean.
//! Lines more than `max_deg` from level and upright don't count (a slope in a field, a
//! diagonal roof). With no line long enough (a fifth of the picture), nothing is said.

use alloc::vec;
use alloc::vec::Vec;

/// What leans, and by how much.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tilt {
    /// How far its lines lean, degrees: positive when level ones rise to the right (and
    /// upright ones lean left at the top), as the photo editor's Straighten takes it to
    /// level them.
    pub degrees: f32,
    /// The line found was upright (else level).
    pub upright: bool,
    /// How long that line is, as a part of the picture's width (level) or height (upright).
    pub length: f32,
}

const STEP: f32 = 0.1;

/// The lean of a grey picture `w` by `h` (a few hundred pixels across is plenty), from
/// lines within `max_deg` of level or upright.
pub fn tilt(lum: &[u8], w: usize, h: usize, max_deg: f32) -> Option<Tilt> {
    if w < 16 || h < 16 || lum.len() < w * h {
        return None;
    }
    // Gradients (Sobel), inside a border of one pixel.
    let mut edges: Vec<(u16, u16, f32, f32)> = Vec::new();
    let mut mags: Vec<f32> = Vec::with_capacity(w * h);
    let at = |x: usize, y: usize| lum[y * w + x] as f32;
    let mut grads = vec![(0f32, 0f32); w * h];
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let gx = (at(x + 1, y - 1) + 2.0 * at(x + 1, y) + at(x + 1, y + 1)) - (at(x - 1, y - 1) + 2.0 * at(x - 1, y) + at(x - 1, y + 1));
            let gy = (at(x - 1, y + 1) + 2.0 * at(x, y + 1) + at(x + 1, y + 1)) - (at(x - 1, y - 1) + 2.0 * at(x, y - 1) + at(x + 1, y - 1));
            grads[y * w + x] = (gx, gy);
            mags.push(gx.abs() + gy.abs());
        }
    }
    // The strongest tenth, and not faint (a flat picture's noise isn't edges).
    let mut sorted = mags.clone();
    let k = sorted.len() * 9 / 10;
    sorted.select_nth_unstable_by(k, |a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
    let cut = sorted[k].max(60.0);
    let mut total = 0.0f32;
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let (gx, gy) = grads[y * w + x];
            let m = gx.abs() + gy.abs();
            if m >= cut {
                edges.push((x as u16, y as u16, gx, gy));
                total += m;
            }
        }
    }
    if edges.len() < 8 {
        return None;
    }
    let mean = total / edges.len() as f32;
    let diag = libm::sqrtf((w * w + h * h) as f32) as usize + 2;
    let n_ang = (2.0 * max_deg / STEP) as usize + 1;
    let spread = (2.0 / STEP) as i32;
    // Two accumulators: lines near level (their normal near 90 degrees) and near upright
    // (normal near 0).
    let mut level = vec![0f32; n_ang * 2 * diag];
    let mut upright = vec![0f32; n_ang * 2 * diag];
    let (sin_t, cos_t): (Vec<f32>, Vec<f32>) = (0..n_ang).map(|i| (-max_deg + i as f32 * STEP).to_radians()).map(|a| (libm::sinf(a), libm::cosf(a))).unzip();
    for &(x, y, gx, gy) in &edges {
        let m = gx.abs() + gy.abs();
        // The normal's direction, in -45..135 degrees.
        let mut phi = libm::atan2f(gy, gx).to_degrees();
        if phi < -45.0 {
            phi += 180.0;
        }
        if phi >= 135.0 {
            phi -= 180.0;
        }
        let (acc, centre, is_level) = if (phi - 90.0).abs() <= max_deg + 2.0 {
            (&mut level, phi - 90.0, true)
        } else if phi.abs() <= max_deg + 2.0 {
            (&mut upright, phi, false)
        } else {
            continue;
        };
        let c = ((centre + max_deg) / STEP) as i32;
        for i in (c - spread).max(0)..=(c + spread).min(n_ang as i32 - 1) {
            let i = i as usize;
            // Level: normal 90 + d, so ρ = -x sin d + y cos d; upright: normal d.
            let rho = if is_level { -(x as f32) * sin_t[i] + y as f32 * cos_t[i] } else { x as f32 * cos_t[i] + y as f32 * sin_t[i] };
            let r = (rho + diag as f32) as usize;
            if r < 2 * diag {
                acc[i * 2 * diag + r] += m;
            }
        }
    }
    // The strongest lines in each (a pixel either way counts with one): up to five, each
    // well away from those before it, as (angle, place, votes).
    let peaks = |acc: &[f32]| -> Vec<(f32, f32, f32)> {
        let row = 2 * diag;
        let score = |i: usize, r: usize| acc[i * row + r.saturating_sub(1)] + acc[i * row + r] + acc[i * row + (r + 1).min(row - 1)];
        let mut found: Vec<(usize, usize, f32)> = Vec::new();
        for _ in 0..5 {
            let (mut bi, mut br, mut bv) = (0, 0, 0.0f32);
            for i in 0..n_ang {
                for r in 1..row - 1 {
                    // (Not the same line again: 12 pixels and 1.5 degrees from one found.)
                    if found.iter().any(|&(fi, fr, _)| fr.abs_diff(r) < 12 && fi.abs_diff(i) < 15) {
                        continue;
                    }
                    let v = score(i, r);
                    if v > bv {
                        (bi, br, bv) = (i, r, v);
                    }
                }
            }
            if bv <= 0.0 {
                break;
            }
            found.push((bi, br, bv));
        }
        found.into_iter().map(|(i, r, v)| (-max_deg + i as f32 * STEP, r as f32 - diag as f32 + 0.5, v / mean)).collect()
    };
    // Then the line through its own edges (the best fit through the points within two
    // pixels of it, along their spread: total least squares), which isn't held to the
    // grid's tenths: its lean (the normal's turn, as above).
    let refine = |d: f32, rho0: f32, is_level: bool| -> f32 {
        let (sd, cd) = (libm::sinf(d.to_radians()), libm::cosf(d.to_radians()));
        let (mut sw, mut sx, mut sy) = (0.0f64, 0.0f64, 0.0f64);
        let mut pts = Vec::new();
        for &(x, y, gx, gy) in &edges {
            let (x, y) = (x as f32, y as f32);
            let rho = if is_level { -x * sd + y * cd } else { x * cd + y * sd };
            if (rho - rho0).abs() > 2.0 {
                continue;
            }
            // (Its own direction must agree too: not a crossing line's edge.)
            let (nx, ny) = if is_level { (-sd, cd) } else { (cd, sd) };
            let m = libm::sqrtf(gx * gx + gy * gy).max(1e-6);
            if ((gx * nx + gy * ny) / m).abs() < 0.995 {
                continue;
            }
            let wgt = (gx.abs() + gy.abs()) as f64;
            sw += wgt;
            sx += wgt * x as f64;
            sy += wgt * y as f64;
            pts.push((x as f64, y as f64, wgt));
        }
        if pts.len() < 8 || sw <= 0.0 {
            return d;
        }
        let (mx, my) = (sx / sw, sy / sw);
        let (mut sxx, mut syy, mut sxy) = (0.0f64, 0.0f64, 0.0f64);
        for (x, y, wgt) in pts {
            sxx += wgt * (x - mx) * (x - mx);
            syy += wgt * (y - my) * (y - my);
            sxy += wgt * (x - mx) * (y - my);
        }
        // The direction of most spread, in degrees (y down).
        let beta = (0.5 * libm::atan2(2.0 * sxy, sxx - syy)).to_degrees() as f32;
        let d2 = if is_level {
            beta
        } else {
            // An upright line's direction is near +-90: its normal's turn is 90 away.
            if beta < 0.0 { beta + 90.0 } else { beta - 90.0 }
        };
        // (Only a small correction is believed.)
        if (d2 - d).abs() <= 1.0 { d2 } else { d }
    };
    // Each family's lean: the lines at least half as long as its longest, refined, and the
    // middle of their leans weighed by length (a slanting shore or a leaning lamp post among
    // level lines is outvoted).
    let lean = |acc: &[f32], is_level: bool| -> (f32, f32) {
        let mut ps = peaks(acc);
        let Some(&(_, _, top)) = ps.first() else { return (0.0, 0.0) };
        ps.retain(|p| p.2 >= 0.5 * top);
        let mut leans: Vec<(f32, f32)> = ps.iter().map(|&(d, rho, v)| (refine(d, rho, is_level), v)).collect();
        leans.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(core::cmp::Ordering::Equal));
        let half = leans.iter().map(|l| l.1).sum::<f32>() / 2.0;
        let mut run = 0.0;
        let mid = leans.iter().find(|l| {
            run += l.1;
            run >= half
        });
        (mid.map_or(0.0, |l| l.0), top)
    };
    let (dl, len_l) = lean(&level, true);
    let (du, len_u) = lean(&upright, false);
    let (sl, su) = (len_l / w as f32, len_u / h as f32);
    // A level line's normal turned by d (y down) means it falls to the right by d; an
    // upright one's, that its top leans right by d: either way it leans by -d.
    let (tl, tu) = (-dl, -du);
    let strong = |s: f32| s >= 0.2;
    match (strong(sl), strong(su)) {
        (false, false) => None,
        (true, true) if (tl - tu).abs() < 0.5 => Some(Tilt { degrees: (tl * sl + tu * su) / (sl + su), upright: su > sl, length: sl.max(su) }),
        _ if sl >= su => Some(Tilt { degrees: tl, upright: false, length: sl }),
        _ => Some(Tilt { degrees: tu, upright: true, length: su }),
    }
}
