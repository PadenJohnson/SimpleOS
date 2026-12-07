//! Finding where a function crosses zero, for whatever can only be worked out backwards: the
//! interest rate a loan's payments mean (the spreadsheet's RATE and IRR), the chance a
//! statistic stays under (its inverse: NORM.INV, T.INV), and Goal Seek ("what must this
//! cell be for that one to come to 1,000?").
//!
//! `brent`: Brent's method (1973), which keeps the root between two points where the sign
//! differs and takes the quicker of an interpolation (inverse quadratic or secant) and a
//! halving at each step, so it can't wander off yet usually converges in a handful of steps.
//! `seek`: from a first guess, steps out each way, further each time, until the sign changes
//! (a value it can't work out, NaN, stops that side), then Brent.

/// A root of `f` between `a` and `b`, whose values there differ in sign, to within `tol`.
/// None if they don't differ, or after `max_iter` steps.
pub fn brent(f: &mut dyn FnMut(f64) -> f64, a: f64, b: f64, tol: f64, max_iter: usize) -> Option<f64> {
    let (mut a, mut b) = (a, b);
    let (mut fa, mut fb) = (f(a), f(b));
    if fa.is_nan() || fb.is_nan() {
        return None;
    }
    if fa == 0.0 {
        return Some(a);
    }
    if fb == 0.0 {
        return Some(b);
    }
    if (fa > 0.0) == (fb > 0.0) {
        return None;
    }
    let (mut c, mut fc) = (a, fa);
    let mut d = b - a;
    let mut e = d;
    for _ in 0..max_iter {
        if (fb > 0.0) == (fc > 0.0) {
            c = a;
            fc = fa;
            d = b - a;
            e = d;
        }
        if fc.abs() < fb.abs() {
            a = b;
            b = c;
            c = a;
            fa = fb;
            fb = fc;
            fc = fa;
        }
        let tol1 = 2.0 * f64::EPSILON * b.abs() + 0.5 * tol;
        let xm = 0.5 * (c - b);
        if xm.abs() <= tol1 || fb == 0.0 {
            return Some(b);
        }
        if e.abs() >= tol1 && fa.abs() > fb.abs() {
            // Interpolate: inverse quadratic through three points, or the secant through two.
            let s = fb / fa;
            let (mut p, mut q);
            if a == c {
                p = 2.0 * xm * s;
                q = 1.0 - s;
            } else {
                let qa = fa / fc;
                let r = fb / fc;
                p = s * (2.0 * xm * qa * (qa - r) - (b - a) * (r - 1.0));
                q = (qa - 1.0) * (r - 1.0) * (s - 1.0);
            }
            if p > 0.0 {
                q = -q;
            }
            p = p.abs();
            let min1 = 3.0 * xm * q - (tol1 * q).abs();
            let min2 = (e * q).abs();
            if 2.0 * p < min1.min(min2) {
                e = d;
                d = p / q;
            } else {
                d = xm;
                e = d;
            }
        } else {
            d = xm;
            e = d;
        }
        a = b;
        fa = fb;
        b += if d.abs() > tol1 { d } else { tol1.copysign(xm) };
        fb = f(b);
        if fb.is_nan() {
            return None;
        }
    }
    None
}

/// A root of `f` near `x0`: steps of `step` out each way, doubling, until the sign
/// changes (at most `tries` steps a side), then Brent to within `tol`.
pub fn seek(f: &mut dyn FnMut(f64) -> f64, x0: f64, step: f64, tol: f64, tries: usize) -> Option<f64> {
    let f0 = f(x0);
    if f0 == 0.0 {
        return Some(x0);
    }
    if f0.is_nan() {
        return None;
    }
    let mut h = step.abs().max(1e-12);
    let (mut lo, mut flo, mut lo_ok) = (x0, f0, true);
    let (mut hi, mut fhi, mut hi_ok) = (x0, f0, true);
    for _ in 0..tries {
        if hi_ok {
            let x = hi + h;
            let fx = f(x);
            if fx.is_nan() {
                hi_ok = false;
            } else {
                if (fx > 0.0) != (fhi > 0.0) {
                    return brent(f, hi, x, tol, 200);
                }
                hi = x;
                fhi = fx;
            }
        }
        if lo_ok {
            let x = lo - h;
            let fx = f(x);
            if fx.is_nan() {
                lo_ok = false;
            } else {
                if (fx > 0.0) != (flo > 0.0) {
                    return brent(f, x, lo, tol, 200);
                }
                lo = x;
                flo = fx;
            }
        }
        if !lo_ok && !hi_ok {
            return None;
        }
        h *= 2.0;
    }
    None
}
