//! Scales for charts: round numbers for an axis (Heckbert's "nice numbers", 1990: steps of
//! 1, 2 or 5 times a power of ten), how many decimals its labels need, and how many labels
//! fit along it.

/// The nearest of 1, 2, 5 and 10 times a power of ten to `x` (rounded), or the one at or
/// above it (not rounded).
pub fn nice_num(x: f64, round: bool) -> f64 {
    if !(x > 0.0) || !x.is_finite() {
        return 1.0;
    }
    let e = libm::floor(libm::log10(x));
    let p = libm::pow(10.0, e);
    let f = x / p;
    let n = if round {
        if f < 1.5 {
            1.0
        } else if f < 3.0 {
            2.0
        } else if f < 7.0 {
            5.0
        } else {
            10.0
        }
    } else if f <= 1.0 {
        1.0
    } else if f <= 2.0 {
        2.0
    } else if f <= 5.0 {
        5.0
    } else {
        10.0
    };
    n * p
}

/// An axis from `lo` to `hi` in about `n` round steps: (first tick, last tick, step). The
/// ticks cover the numbers; a span of nothing is opened out round the number.
pub fn ticks(lo: f64, hi: f64, n: usize) -> (f64, f64, f64) {
    let (mut lo, mut hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    if !lo.is_finite() || !hi.is_finite() {
        return (0.0, 1.0, 0.2);
    }
    if hi - lo < 1e-12 * hi.abs().max(lo.abs()).max(1e-300) {
        // One value: an axis round it (from zero for a positive one, as charts do).
        if lo > 0.0 {
            lo = 0.0;
        } else if hi < 0.0 {
            hi = 0.0;
        } else {
            lo -= 1.0;
            hi += 1.0;
        }
    }
    let n = n.max(2) as f64;
    let range = nice_num(hi - lo, false);
    let step = nice_num(range / (n - 1.0), true);
    let first = libm::floor(lo / step + 1e-9) * step;
    let last = libm::ceil(hi / step - 1e-9) * step;
    (first, last.max(first + step), step)
}

/// A value axis as spreadsheets draw one: from zero when every number is on one side of it
/// and they don't all crowd near the top (the smallest under 5/6 of the largest, Excel's
/// rule); otherwise just round the numbers.
pub fn value_axis(lo: f64, hi: f64, n: usize) -> (f64, f64, f64) {
    let (lo, hi) = if lo >= 0.0 && lo <= hi * 5.0 / 6.0 {
        (0.0, hi)
    } else if hi <= 0.0 && hi >= lo * 5.0 / 6.0 {
        (lo, 0.0)
    } else {
        (lo, hi)
    };
    ticks(lo, hi, n)
}

/// Decimals the labels of an axis with this step need (0.25 -> 2, 5 -> 0).
pub fn decimals(step: f64) -> usize {
    if !(step > 0.0) || !step.is_finite() {
        return 0;
    }
    let mut d = 0;
    let mut s = step;
    while d < 10 && libm::fabs(s - libm::round(s)) > 1e-6 * s.max(1.0) {
        s *= 10.0;
        d += 1;
    }
    d
}

/// Every how many labels to show so `count` labels each `width` wide (with `gap` between)
/// fit along `length`: 1 when all fit.
pub fn label_every(count: usize, width: f64, gap: f64, length: f64) -> usize {
    if count == 0 || length <= 0.0 {
        return 1;
    }
    let need = count as f64 * (width + gap);
    (libm::ceil(need / length) as usize).max(1)
}
