//! Probability: the bell curve and its inverse, Student's t, chi-squared, the binomial,
//! Poisson and exponential distributions, and the special functions under them (the
//! regularized incomplete beta and gamma functions, by their continued fractions and
//! series, Numerical Recipes ch. 6; erf and log-gamma from libm). Inverses that have no
//! formula are found by `solve::seek`. For the spreadsheet's NORM.DIST, T.DIST, CHISQ.DIST,
//! BINOM.DIST and the rest; checked against SciPy to 1e-9 (`tools/mathtest`).

use libm::{erfc, exp, lgamma, log, sqrt};

const SQRT2: f64 = core::f64::consts::SQRT_2;

/// The standard bell curve's height at z.
pub fn norm_pdf(z: f64) -> f64 {
    exp(-0.5 * z * z) / sqrt(2.0 * core::f64::consts::PI)
}

/// The chance a standard normal value is below z.
pub fn norm_cdf(z: f64) -> f64 {
    0.5 * erfc(-z / SQRT2)
}

/// The z below which the chance is p (0 < p < 1): Acklam's rational approximation, then
/// one step of Halley's method to full precision.
pub fn norm_inv(p: f64) -> Option<f64> {
    if !(p > 0.0 && p < 1.0) {
        return None;
    }
    const A: [f64; 6] = [-3.969683028665376e1, 2.209460984245205e2, -2.759285104469687e2, 1.383577518672690e2, -3.066479806614716e1, 2.506628277459239];
    const B: [f64; 5] = [-5.447609879822406e1, 1.615858368580409e2, -1.556989798598866e2, 6.680131188771972e1, -1.328068155288572e1];
    const C: [f64; 6] = [-7.784894002430293e-3, -3.223964580411365e-1, -2.400758277161838, -2.549732539343734, 4.374664141464968, 2.938163982698783];
    const D: [f64; 4] = [7.784695709041462e-3, 3.224671290700398e-1, 2.445134137142996, 3.754408661907416];
    let low = 0.02425;
    let x = if p < low {
        let q = sqrt(-2.0 * log(p));
        (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5]) / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    } else if p <= 1.0 - low {
        let q = p - 0.5;
        let r = q * q;
        (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0)
    } else {
        let q = sqrt(-2.0 * log(1.0 - p));
        -(((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5]) / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    };
    // Halley.
    let e = norm_cdf(x) - p;
    let u = e * sqrt(2.0 * core::f64::consts::PI) * exp(x * x / 2.0);
    Some(x - u / (1.0 + x * u / 2.0))
}

/// ln Γ(x) for x > 0.
pub fn ln_gamma(x: f64) -> f64 {
    lgamma(x)
}

/// The continued fraction of the incomplete beta function (modified Lentz).
fn beta_cf(a: f64, b: f64, x: f64) -> f64 {
    const TINY: f64 = 1e-300;
    let (qab, qap, qam) = (a + b, a + 1.0, a - 1.0);
    let mut c = 1.0;
    let mut d = 1.0 - qab * x / qap;
    if d.abs() < TINY {
        d = TINY;
    }
    d = 1.0 / d;
    let mut h = d;
    for m in 1..400 {
        let m = m as f64;
        let m2 = 2.0 * m;
        let aa = m * (b - m) * x / ((qam + m2) * (a + m2));
        d = 1.0 + aa * d;
        if d.abs() < TINY {
            d = TINY;
        }
        c = 1.0 + aa / c;
        if c.abs() < TINY {
            c = TINY;
        }
        d = 1.0 / d;
        h *= d * c;
        let aa = -(a + m) * (qab + m) * x / ((a + m2) * (qap + m2));
        d = 1.0 + aa * d;
        if d.abs() < TINY {
            d = TINY;
        }
        c = 1.0 + aa / c;
        if c.abs() < TINY {
            c = TINY;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < 1e-15 {
            break;
        }
    }
    h
}

/// The regularized incomplete beta function I_x(a, b), 0 <= x <= 1.
pub fn inc_beta(a: f64, b: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let front = exp(ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + a * log(x) + b * log(1.0 - x));
    if x < (a + 1.0) / (a + b + 2.0) {
        front * beta_cf(a, b, x) / a
    } else {
        1.0 - front * beta_cf(b, a, 1.0 - x) / b
    }
}

/// The regularized lower incomplete gamma function P(a, x).
pub fn inc_gamma(a: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x < a + 1.0 {
        // The series.
        let (mut ap, mut sum) = (a, 1.0 / a);
        let mut del = sum;
        for _ in 0..1000 {
            ap += 1.0;
            del *= x / ap;
            sum += del;
            if del.abs() < sum.abs() * 1e-16 {
                break;
            }
        }
        sum * exp(-x + a * log(x) - ln_gamma(a))
    } else {
        // The continued fraction for Q, then P = 1 - Q.
        const TINY: f64 = 1e-300;
        let mut b = x + 1.0 - a;
        let mut c = 1.0 / TINY;
        let mut d = 1.0 / b;
        let mut h = d;
        for i in 1..1000 {
            let an = -(i as f64) * (i as f64 - a);
            b += 2.0;
            d = an * d + b;
            if d.abs() < TINY {
                d = TINY;
            }
            c = b + an / c;
            if c.abs() < TINY {
                c = TINY;
            }
            d = 1.0 / d;
            let del = d * c;
            h *= del;
            if (del - 1.0).abs() < 1e-16 {
                break;
            }
        }
        1.0 - exp(-x + a * log(x) - ln_gamma(a)) * h
    }
}

/// Student's t with `df` degrees of freedom: the chance of a value below t.
pub fn t_cdf(t: f64, df: f64) -> f64 {
    let tail = 0.5 * inc_beta(df / 2.0, 0.5, df / (df + t * t));
    if t > 0.0 {
        1.0 - tail
    } else {
        tail
    }
}

pub fn t_pdf(t: f64, df: f64) -> f64 {
    exp(ln_gamma((df + 1.0) / 2.0) - ln_gamma(df / 2.0) - 0.5 * log(df * core::f64::consts::PI) - (df + 1.0) / 2.0 * log(1.0 + t * t / df))
}

/// The t below which the chance is p.
pub fn t_inv(p: f64, df: f64) -> Option<f64> {
    if !(p > 0.0 && p < 1.0) || df <= 0.0 {
        return None;
    }
    let guess = norm_inv(p)?;
    crate::math::solve::seek(&mut |t| t_cdf(t, df) - p, guess, 0.5, 1e-13, 80)
}

/// Chi-squared with `df` degrees of freedom: the chance of a value below x.
pub fn chi2_cdf(x: f64, df: f64) -> f64 {
    inc_gamma(df / 2.0, x / 2.0)
}

pub fn chi2_pdf(x: f64, df: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let k = df / 2.0;
    exp((k - 1.0) * log(x) - x / 2.0 - k * log(2.0) - ln_gamma(k))
}

/// The x below which the chance is p.
pub fn chi2_inv(p: f64, df: f64) -> Option<f64> {
    if !(p > 0.0 && p < 1.0) || df <= 0.0 {
        return None;
    }
    // (Below zero there's nothing: NaN stops the search that way.)
    crate::math::solve::seek(&mut |x| if x < 0.0 { f64::NAN } else { chi2_cdf(x, df) - p }, df, df.max(1.0) * 0.25, 1e-12, 80)
}

/// The chance of exactly k successes in n tries, each with chance p.
pub fn binom_pmf(k: f64, n: f64, p: f64) -> f64 {
    if k < 0.0 || k > n {
        return 0.0;
    }
    if p == 0.0 {
        return (k == 0.0) as u8 as f64;
    }
    if p == 1.0 {
        return (k == n) as u8 as f64;
    }
    exp(ln_gamma(n + 1.0) - ln_gamma(k + 1.0) - ln_gamma(n - k + 1.0) + k * log(p) + (n - k) * log(1.0 - p))
}

/// The chance of at most k successes.
pub fn binom_cdf(k: f64, n: f64, p: f64) -> f64 {
    if k < 0.0 {
        return 0.0;
    }
    if k >= n {
        return 1.0;
    }
    inc_beta(n - k, k + 1.0, 1.0 - p)
}

/// The chance of exactly k events where `mean` are expected.
pub fn poisson_pmf(k: f64, mean: f64) -> f64 {
    if k < 0.0 {
        return 0.0;
    }
    if mean == 0.0 {
        return (k == 0.0) as u8 as f64;
    }
    exp(k * log(mean) - mean - ln_gamma(k + 1.0))
}

/// The chance of at most k events.
pub fn poisson_cdf(k: f64, mean: f64) -> f64 {
    if k < 0.0 {
        return 0.0;
    }
    1.0 - inc_gamma(k + 1.0, mean)
}
