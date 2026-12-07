//! Linear algebra on small dense matrices, in double precision: solving equations,
//! inverses and determinants (LU with the largest pivot each column), symmetric positive
//! systems (Cholesky, half the work), and the line or plane that best fits more points than
//! it needs (least squares by Householder's QR, which keeps the precision the normal
//! equations would square away). Used by the photo tools' perspective (eight equations from
//! four corners), the record restorer's prediction, and the spreadsheet's MINVERSE, MMULT,
//! MDETERM, LINEST, TREND and friends. Checked against exact answers (`tools/mathtest`).

use alloc::vec;
use alloc::vec::Vec;

/// A matrix, row by row.
#[derive(Clone, Debug, PartialEq)]
pub struct Mat {
    pub rows: usize,
    pub cols: usize,
    pub a: Vec<f64>,
}

impl Mat {
    pub fn zeros(rows: usize, cols: usize) -> Mat {
        Mat { rows, cols, a: vec![0.0; rows * cols] }
    }

    pub fn identity(n: usize) -> Mat {
        let mut m = Mat::zeros(n, n);
        for i in 0..n {
            m.a[i * n + i] = 1.0;
        }
        m
    }

    /// From its numbers row by row (None if there aren't rows x cols of them).
    pub fn from_rows(rows: usize, cols: usize, a: Vec<f64>) -> Option<Mat> {
        (a.len() == rows * cols).then_some(Mat { rows, cols, a })
    }

    #[inline]
    pub fn at(&self, i: usize, j: usize) -> f64 {
        self.a[i * self.cols + j]
    }

    #[inline]
    pub fn set(&mut self, i: usize, j: usize, v: f64) {
        self.a[i * self.cols + j] = v;
    }

    pub fn transpose(&self) -> Mat {
        let mut t = Mat::zeros(self.cols, self.rows);
        for i in 0..self.rows {
            for j in 0..self.cols {
                t.a[j * self.rows + i] = self.at(i, j);
            }
        }
        t
    }

    /// The product `self` times `b` (None if their sizes don't fit).
    pub fn mul(&self, b: &Mat) -> Option<Mat> {
        if self.cols != b.rows {
            return None;
        }
        let mut c = Mat::zeros(self.rows, b.cols);
        for i in 0..self.rows {
            for k in 0..self.cols {
                let x = self.at(i, k);
                if x == 0.0 {
                    continue;
                }
                for j in 0..b.cols {
                    c.a[i * b.cols + j] += x * b.a[k * b.cols + j];
                }
            }
        }
        Some(c)
    }

    /// The matrix times a vector.
    pub fn apply(&self, x: &[f64]) -> Vec<f64> {
        (0..self.rows).map(|i| (0..self.cols).map(|j| self.at(i, j) * x[j]).sum()).collect()
    }

    /// The largest size of a number in it (for telling what counts as zero).
    fn scale(&self) -> f64 {
        self.a.iter().fold(0.0f64, |m, v| m.max(v.abs()))
    }
}

/// A square matrix taken apart as P A = L U (L with ones on its diagonal, below; U on and
/// above), the rows swapped to put the largest number left in each column on the diagonal.
#[derive(Clone, Debug)]
pub struct Lu {
    lu: Mat,
    perm: Vec<usize>,
    sign: f64,
    singular: bool,
}

impl Lu {
    /// None if `a` isn't square.
    pub fn new(a: &Mat) -> Option<Lu> {
        if a.rows != a.cols {
            return None;
        }
        let n = a.rows;
        let mut lu = a.clone();
        let mut perm: Vec<usize> = (0..n).collect();
        let mut sign = 1.0;
        let tiny = a.scale() * n as f64 * f64::EPSILON;
        let mut singular = false;
        for c in 0..n {
            let p = (c..n).max_by(|&x, &y| lu.at(x, c).abs().partial_cmp(&lu.at(y, c).abs()).unwrap_or(core::cmp::Ordering::Equal)).unwrap_or(c);
            if lu.at(p, c).abs() <= tiny {
                singular = true;
                continue;
            }
            if p != c {
                for j in 0..n {
                    lu.a.swap(p * n + j, c * n + j);
                }
                perm.swap(p, c);
                sign = -sign;
            }
            let d = lu.at(c, c);
            for r in c + 1..n {
                let k = lu.at(r, c) / d;
                lu.set(r, c, k);
                if k != 0.0 {
                    for j in c + 1..n {
                        let v = lu.at(r, j) - k * lu.at(c, j);
                        lu.set(r, j, v);
                    }
                }
            }
        }
        Some(Lu { lu, perm, sign, singular })
    }

    pub fn is_singular(&self) -> bool {
        self.singular
    }

    pub fn det(&self) -> f64 {
        if self.singular {
            return 0.0;
        }
        (0..self.lu.rows).fold(self.sign, |d, i| d * self.lu.at(i, i))
    }

    /// x with A x = b (None if A is singular).
    pub fn solve(&self, b: &[f64]) -> Option<Vec<f64>> {
        let n = self.lu.rows;
        if self.singular || b.len() != n {
            return None;
        }
        let mut x: Vec<f64> = self.perm.iter().map(|&p| b[p]).collect();
        for i in 0..n {
            for k in 0..i {
                x[i] -= self.lu.at(i, k) * x[k];
            }
        }
        for i in (0..n).rev() {
            for k in i + 1..n {
                x[i] -= self.lu.at(i, k) * x[k];
            }
            x[i] /= self.lu.at(i, i);
        }
        Some(x)
    }

    pub fn inverse(&self) -> Option<Mat> {
        let n = self.lu.rows;
        let mut inv = Mat::zeros(n, n);
        let mut e = vec![0.0; n];
        for j in 0..n {
            e.iter_mut().for_each(|v| *v = 0.0);
            e[j] = 1.0;
            let col = self.solve(&e)?;
            for i in 0..n {
                inv.set(i, j, col[i]);
            }
        }
        Some(inv)
    }
}

/// x with A x = b (None if A isn't square or is singular).
pub fn solve(a: &Mat, b: &[f64]) -> Option<Vec<f64>> {
    Lu::new(a)?.solve(b)
}

pub fn inverse(a: &Mat) -> Option<Mat> {
    Lu::new(a)?.inverse()
}

/// The determinant (None if `a` isn't square).
pub fn det(a: &Mat) -> Option<f64> {
    Some(Lu::new(a)?.det())
}

/// Solve A x = b for a symmetric positive-definite A (`a`, n by n row by row, overwritten
/// with its Cholesky factor) in place of b. False if A isn't positive (b is then unchanged).
pub fn cholesky_solve(a: &mut [f64], n: usize, b: &mut [f64]) -> bool {
    for j in 0..n {
        let mut d = a[j * n + j];
        for k in 0..j {
            d -= a[j * n + k] * a[j * n + k];
        }
        if d <= 1e-12 {
            return false;
        }
        let d = libm::sqrt(d);
        a[j * n + j] = d;
        for i in j + 1..n {
            let mut s = a[i * n + j];
            for k in 0..j {
                s -= a[i * n + k] * a[j * n + k];
            }
            a[i * n + j] = s / d;
        }
    }
    for i in 0..n {
        let mut s = b[i];
        for k in 0..i {
            s -= a[i * n + k] * b[k];
        }
        b[i] = s / a[i * n + i];
    }
    for i in (0..n).rev() {
        let mut s = b[i];
        for k in i + 1..n {
            s -= a[k * n + i] * b[k];
        }
        b[i] = s / a[i * n + i];
    }
    true
}

/// The x that makes A x closest to b (the sum of the squares of what's left smallest), for
/// A with at least as many rows as columns: Householder reflections turn A into a triangle
/// R (Q R = A), then R x = Qᵀ b is solved upward. None if A's columns aren't independent.
pub fn least_squares(a: &Mat, b: &[f64]) -> Option<Vec<f64>> {
    let (m, n) = (a.rows, a.cols);
    if m < n || b.len() != m || n == 0 {
        return None;
    }
    let mut r = a.clone();
    let mut y = b.to_vec();
    let tiny = a.scale() * m as f64 * f64::EPSILON * 16.0;
    for k in 0..n {
        // The reflection that zeroes column k below the diagonal.
        let norm = libm::sqrt((k..m).map(|i| r.at(i, k) * r.at(i, k)).sum::<f64>());
        if norm <= tiny {
            return None;
        }
        let alpha = if r.at(k, k) > 0.0 { -norm } else { norm };
        let mut v: Vec<f64> = (k..m).map(|i| r.at(i, k)).collect();
        v[0] -= alpha;
        let vv: f64 = v.iter().map(|x| x * x).sum();
        if vv == 0.0 {
            continue;
        }
        for j in k..n {
            let d: f64 = (k..m).map(|i| v[i - k] * r.at(i, j)).sum::<f64>() * 2.0 / vv;
            for i in k..m {
                let x = r.at(i, j) - d * v[i - k];
                r.set(i, j, x);
            }
        }
        let d: f64 = (k..m).map(|i| v[i - k] * y[i]).sum::<f64>() * 2.0 / vv;
        for i in k..m {
            y[i] -= d * v[i - k];
        }
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut s = y[i];
        for j in i + 1..n {
            s -= r.at(i, j) * x[j];
        }
        x[i] = s / r.at(i, i);
    }
    Some(x)
}

/// A straight line or flat plane fitted to points: y ≈ coef · x (+ intercept), with how well
/// it fits.
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    /// One for each x column, in order.
    pub coef: Vec<f64>,
    pub intercept: f64,
    /// The share of y's spread the fit explains (0 to 1).
    pub r2: f64,
    /// The typical distance of a point from the fit (the standard error of y).
    pub se_y: f64,
    /// Each coefficient's standard error, then the intercept's (0 when it was held at 0).
    pub se: Vec<f64>,
    pub se_intercept: f64,
    /// The F statistic and the degrees of freedom left; the sums of squares explained and
    /// left over.
    pub f: f64,
    pub df: f64,
    pub ss_reg: f64,
    pub ss_resid: f64,
}

/// The least-squares fit of `y` (one per point) to `x` (a point to a row, a column for each
/// thing it depends on), with an intercept or through the origin (as LINEST does).
pub fn fit(x: &Mat, y: &[f64], intercept: bool) -> Option<Fit> {
    let (m, k) = (x.rows, x.cols);
    let p = k + intercept as usize;
    if y.len() != m || m < p || p == 0 {
        return None;
    }
    let mut a = Mat::zeros(m, p);
    for i in 0..m {
        for j in 0..k {
            a.set(i, j, x.at(i, j));
        }
        if intercept {
            a.set(i, k, 1.0);
        }
    }
    let c = least_squares(&a, y)?;
    let pred = a.apply(&c);
    let ss_resid: f64 = y.iter().zip(&pred).map(|(y, f)| (y - f) * (y - f)).sum();
    let mean = if intercept { y.iter().sum::<f64>() / m as f64 } else { 0.0 };
    let ss_tot: f64 = y.iter().map(|v| (v - mean) * (v - mean)).sum();
    let ss_reg = ss_tot - ss_resid;
    let df = (m - p) as f64;
    let r2 = if ss_tot > 0.0 { 1.0 - ss_resid / ss_tot } else { 1.0 };
    let var = if df > 0.0 { ss_resid / df } else { 0.0 };
    // The coefficients' spread: var times the diagonal of (AᵀA)⁻¹.
    let ata = a.transpose().mul(&a)?;
    let diag: Vec<f64> = match inverse(&ata) {
        Some(inv) => (0..p).map(|i| inv.at(i, i)).collect(),
        None => vec![0.0; p],
    };
    let se: Vec<f64> = (0..k).map(|i| libm::sqrt(var * diag[i])).collect();
    let se_intercept = if intercept { libm::sqrt(var * diag[k]) } else { 0.0 };
    let model_df = (p - intercept as usize) as f64;
    let f = if df > 0.0 && ss_resid > 0.0 && model_df > 0.0 { (ss_reg / model_df) / (ss_resid / df) } else { f64::INFINITY };
    Some(Fit { coef: c[..k].to_vec(), intercept: if intercept { c[k] } else { 0.0 }, r2, se_y: libm::sqrt(var), se, se_intercept, f, df, ss_reg, ss_resid })
}

/// The line y = slope x + intercept closest to the points, and the correlation of x and y
/// (-1 to 1): the sums SLOPE, INTERCEPT, CORREL and RSQ work from. None for fewer than two
/// points or when every x is the same.
pub fn line(x: &[f64], y: &[f64]) -> Option<(f64, f64, f64)> {
    let n = x.len().min(y.len());
    if n < 2 {
        return None;
    }
    let (mx, my) = (x[..n].iter().sum::<f64>() / n as f64, y[..n].iter().sum::<f64>() / n as f64);
    let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
    for i in 0..n {
        let (dx, dy) = (x[i] - mx, y[i] - my);
        sxx += dx * dx;
        syy += dy * dy;
        sxy += dx * dy;
    }
    if sxx == 0.0 {
        return None;
    }
    let slope = sxy / sxx;
    let r = if syy > 0.0 { sxy / libm::sqrt(sxx * syy) } else { 0.0 };
    Some((slope, my - slope * mx, r))
}
