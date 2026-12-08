//! More of Excel's everyday functions (a child of `formula`, sharing its evaluator):
//! whole numbers (GCD, LCM, FACT, COMBIN, number bases, Roman numerals), more statistics
//! (MODE, GEOMEAN, SKEW, KURT, COVARIANCE, PERCENTRANK, TRIMMEAN, exponential fits LOGEST
//! and GROWTH by `math::linalg`), text (CHAR, CODE, CLEAN, FIXED, DOLLAR, TEXTBEFORE),
//! dates and times (TIME, WEEKNUM, ISOWEEKNUM, YEARFRAC, working days), where a formula
//! is (ROW, COLUMN, ROWS, COLUMNS, ADDRESS), SUBTOTAL, and depreciation and loan sums.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::super::sheet::{date_parts, date_serial, weekday, Content, Value};
use super::{finite, raw_size, truthy, Arg, Eval, Expr, ERR_DIV, ERR_NA, ERR_NUM, ERR_VALUE};
use crate::math::linalg;

/// The names this file answers for.
pub(super) const KNOWN_MORE: &[&str] = &[
    "SUMSQ", "GCD", "LCM", "FACT", "COMBIN", "PERMUT", "QUOTIENT", "EVEN", "ODD", "ISEVEN", "ISODD", "ASIN", "ACOS", "ATAN", "ATAN2", "SINH", "COSH", "TANH",
    "ASINH", "ACOSH", "ATANH", "SQRTPI", "BASE", "DECIMAL", "DEC2BIN", "BIN2DEC", "DEC2HEX", "HEX2DEC", "DEC2OCT", "OCT2DEC", "ROMAN", "ARABIC",
    "MODE", "MODE.SNGL", "GEOMEAN", "HARMEAN", "AVEDEV", "DEVSQ", "SKEW", "KURT", "COVARIANCE.P", "COVARIANCE.S", "COVAR", "AVERAGEA", "MAXA", "MINA",
    "PERCENTRANK", "PERCENTRANK.INC", "RANK.AVG", "TRIMMEAN", "LOGEST", "GROWTH", "CHAR", "CODE", "UNICHAR", "UNICODE", "CLEAN", "FIXED", "DOLLAR",
    "NUMBERVALUE", "T", "N", "TEXTBEFORE", "TEXTAFTER", "TIME", "TIMEVALUE", "DATEVALUE", "WEEKNUM", "ISOWEEKNUM", "YEARFRAC", "DAYS360", "NETWORKDAYS",
    "WORKDAY", "ISLOGICAL", "ISNONTEXT", "ISFORMULA", "TYPE", "ROW", "COLUMN", "ROWS", "COLUMNS", "ADDRESS", "SUBTOTAL", "CUMIPMT", "CUMPRINC", "EFFECT",
    "NOMINAL", "SLN", "SYD", "DDB", "DB", "PDURATION", "RRI",
];

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// Whole numbers in a base (2 to 36), with at least `min` digits.
fn to_base(mut n: u64, base: u32, min: usize) -> String {
    let digits = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut out = Vec::new();
    loop {
        out.push(digits[(n % base as u64) as usize]);
        n /= base as u64;
        if n == 0 {
            break;
        }
    }
    while out.len() < min {
        out.push(b'0');
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

fn from_base(t: &str, base: u32) -> Option<u64> {
    let t = t.trim();
    if t.is_empty() || t.len() > 64 {
        return None;
    }
    u64::from_str_radix(t, base).ok()
}

/// Roman numerals, the usual way (MCMXCIX).
fn roman(mut n: u32) -> String {
    let table = [(1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"), (50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")];
    let mut s = String::new();
    for (v, r) in table {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

fn arabic(t: &str) -> Option<f64> {
    let t = t.trim().to_ascii_uppercase();
    let (neg, t) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t.as_str()),
    };
    let val = |c: char| match c {
        'I' => Some(1),
        'V' => Some(5),
        'X' => Some(10),
        'L' => Some(50),
        'C' => Some(100),
        'D' => Some(500),
        'M' => Some(1000),
        _ => None,
    };
    let v: Vec<i64> = t.chars().map(val).collect::<Option<Vec<_>>>()?;
    let mut sum = 0i64;
    for i in 0..v.len() {
        if i + 1 < v.len() && v[i] < v[i + 1] {
            sum -= v[i];
        } else {
            sum += v[i];
        }
    }
    Some(if neg { -sum } else { sum } as f64)
}

/// 1,234.57: a number with thousands separators and a fixed number of decimals.
fn grouped(x: f64, decimals: i32, commas: bool) -> String {
    let p = libm::pow(10.0, decimals as f64);
    let r = libm::round(x.abs() * p) / p;
    let s = if decimals > 0 { format!("{:.*}", decimals as usize, r) } else { format!("{:.0}", libm::round(r / libm::pow(10.0, -decimals as f64)) * libm::pow(10.0, -decimals as f64)) };
    let (int, frac) = s.split_once('.').map_or((s.as_str(), ""), |(a, b)| (a, b));
    let mut g = String::new();
    for (i, ch) in int.chars().enumerate() {
        if commas && i > 0 && (int.len() - i) % 3 == 0 {
            g.push(',');
        }
        g.push(ch);
    }
    let body = if frac.is_empty() { g } else { format!("{}.{}", g, frac) };
    if x < 0.0 && r != 0.0 { format!("-{}", body) } else { body }
}

/// A time of day typed as text: "6:30 PM", "18:30", "18:30:15" -> a fraction of a day.
fn time_of(t: &str) -> Option<f64> {
    let t = t.trim().to_ascii_uppercase();
    let (body, pm, am) = if let Some(b) = t.strip_suffix("PM") { (b.trim(), true, false) } else if let Some(b) = t.strip_suffix("AM") { (b.trim(), false, true) } else { (t.as_str(), false, false) };
    let parts: Vec<&str> = body.split(':').collect();
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    let mut h: f64 = parts[0].trim().parse().ok()?;
    let m: f64 = parts.get(1).map_or(Some(0.0), |p| p.trim().parse().ok())?;
    let s: f64 = parts.get(2).map_or(Some(0.0), |p| p.trim().parse().ok())?;
    if parts.len() == 1 && !(pm || am) {
        return None;
    }
    if (pm || am) && h == 12.0 {
        h = 0.0;
    }
    if pm {
        h += 12.0;
    }
    if !(0.0..24.0).contains(&h) || !(0.0..60.0).contains(&m) || !(0.0..60.0).contains(&s) {
        return None;
    }
    Some((h * 3600.0 + m * 60.0 + s) / 86400.0)
}

/// Monday 0 ... Sunday 6.
fn dow(serial: f64) -> u32 {
    (weekday(serial) + 6) % 7
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

impl<'a> Eval<'a> {
    /// The values of the arguments as AVERAGEA and friends take them: numbers, TRUE as 1,
    /// words and FALSE as 0 (empty cells left out).
    fn values_a(&mut self, s: usize, args: &[Expr]) -> Result<Vec<f64>, &'static str> {
        let mut out = Vec::new();
        for a in args {
            let vs = match self.arg(s, a) {
                Arg::One(v) => Vec::from([v]),
                Arg::Many(vs) => vs,
            };
            for v in vs {
                match v {
                    Value::Num(x) => out.push(x),
                    Value::Bool(b) => out.push(b as u8 as f64),
                    Value::Text(_) => out.push(0.0),
                    Value::Err(e) => return Err(e),
                    Value::Empty => {}
                }
            }
        }
        Ok(out)
    }

    /// The dates in an optional holidays argument (floored).
    fn holidays(&mut self, s: usize, e: Option<&Expr>) -> Result<Vec<f64>, &'static str> {
        match e {
            Some(e) => Ok(self.nums(s, core::slice::from_ref(e))?.into_iter().map(libm::floor).collect()),
            None => Ok(Vec::new()),
        }
    }

    pub(super) fn extra(&mut self, s: usize, name: &str, args: &[Expr]) -> Option<Result<Value, &'static str>> {
        let n = args.len();
        let want = |lo: usize, hi: usize| n >= lo && n <= hi;
        let r = (|| -> Result<Value, &'static str> {
            Ok(match name {
                // ---- whole numbers and other sums ----
                "SUMSQ" => Value::Num(self.nums(s, args)?.iter().map(|x| x * x).sum()),
                "GCD" | "LCM" if n >= 1 => {
                    let v = self.nums(s, args)?;
                    if v.iter().any(|&x| x < 0.0 || x >= 9.007e15) {
                        return Err(ERR_NUM);
                    }
                    let w: Vec<u64> = v.iter().map(|&x| libm::trunc(x) as u64).collect();
                    if name == "GCD" {
                        Value::Num(w.into_iter().fold(0, gcd) as f64)
                    } else if w.contains(&0) {
                        Value::Num(0.0)
                    } else {
                        let mut l: u128 = 1;
                        for x in w {
                            l = l / gcd(l as u64, x) as u128 * x as u128;
                            if l > 9_007_199_254_740_992 {
                                return Err(ERR_NUM);
                            }
                        }
                        Value::Num(l as f64)
                    }
                }
                "FACT" if n == 1 => {
                    let x = libm::trunc(self.num(s, &args[0])?);
                    if !(0.0..=170.0).contains(&x) {
                        return Err(ERR_NUM);
                    }
                    Value::Num((1..=x as u32).map(|k| k as f64).product())
                }
                "COMBIN" | "PERMUT" if n == 2 => {
                    let (a, k) = (libm::trunc(self.num(s, &args[0])?), libm::trunc(self.num(s, &args[1])?));
                    if a < 0.0 || k < 0.0 || k > a {
                        return Err(ERR_NUM);
                    }
                    // Multiplied out (exact for the sizes that matter), smaller side first.
                    let mut p = 1.0f64;
                    if name == "PERMUT" {
                        for i in 0..k as u64 {
                            p *= a - i as f64;
                        }
                    } else {
                        let k = k.min(a - k);
                        for i in 0..k as u64 {
                            p = p * (a - i as f64) / (i as f64 + 1.0);
                        }
                        p = libm::round(p);
                    }
                    finite(p)?
                }
                "QUOTIENT" if n == 2 => {
                    let (a, b) = (self.num(s, &args[0])?, self.num(s, &args[1])?);
                    if b == 0.0 {
                        return Err(ERR_DIV);
                    }
                    Value::Num(libm::trunc(a / b))
                }
                "EVEN" | "ODD" if n == 1 => {
                    let x = self.num(s, &args[0])?;
                    let sign = if x < 0.0 { -1.0 } else { 1.0 };
                    let mut m = libm::ceil(x.abs());
                    let odd = m % 2.0 == 1.0;
                    if name == "EVEN" && odd {
                        m += 1.0;
                    } else if name == "ODD" && !odd {
                        m += 1.0;
                    }
                    Value::Num(sign * m)
                }
                "ISEVEN" | "ISODD" if n == 1 => {
                    let x = libm::trunc(self.num(s, &args[0])?).abs();
                    Value::Bool((x % 2.0 == 0.0) == (name == "ISEVEN"))
                }
                "ASIN" | "ACOS" | "ATAN" | "SINH" | "COSH" | "TANH" | "ASINH" | "ACOSH" | "ATANH" | "SQRTPI" if n == 1 => {
                    let x = self.num(s, &args[0])?;
                    finite(match name {
                        "ASIN" if x.abs() <= 1.0 => libm::asin(x),
                        "ACOS" if x.abs() <= 1.0 => libm::acos(x),
                        "ATAN" => libm::atan(x),
                        "SINH" => libm::sinh(x),
                        "COSH" => libm::cosh(x),
                        "TANH" => libm::tanh(x),
                        "ASINH" => libm::asinh(x),
                        "ACOSH" if x >= 1.0 => libm::acosh(x),
                        "ATANH" if x.abs() < 1.0 => libm::atanh(x),
                        "SQRTPI" if x >= 0.0 => libm::sqrt(x * core::f64::consts::PI),
                        _ => return Err(ERR_NUM),
                    })?
                }
                "ATAN2" if n == 2 => {
                    // (Excel's order: x first, then y.)
                    let (x, y) = (self.num(s, &args[0])?, self.num(s, &args[1])?);
                    if x == 0.0 && y == 0.0 {
                        return Err(ERR_DIV);
                    }
                    Value::Num(libm::atan2(y, x))
                }
                "BASE" if want(2, 3) => {
                    let (x, b) = (libm::trunc(self.num(s, &args[0])?), libm::trunc(self.num(s, &args[1])?));
                    let min = self.opt(s, args, 2, 0.0)? as usize;
                    if x < 0.0 || x >= 9.007e15 || !(2.0..=36.0).contains(&b) || min > 255 {
                        return Err(ERR_NUM);
                    }
                    Value::Text(to_base(x as u64, b as u32, min))
                }
                "DECIMAL" if n == 2 => {
                    let t = self.txt(s, &args[0])?;
                    let b = libm::trunc(self.num(s, &args[1])?);
                    if !(2.0..=36.0).contains(&b) {
                        return Err(ERR_NUM);
                    }
                    Value::Num(from_base(&t, b as u32).ok_or(ERR_NUM)? as f64)
                }
                "DEC2BIN" | "DEC2HEX" | "DEC2OCT" if want(1, 2) => {
                    let (base, bits) = match name {
                        "DEC2BIN" => (2u32, 10u32),
                        "DEC2OCT" => (8, 30),
                        _ => (16, 40),
                    };
                    let x = libm::trunc(self.num(s, &args[0])?);
                    let half = libm::pow(2.0, bits as f64 - 1.0);
                    if x < -half || x >= half {
                        return Err(ERR_NUM);
                    }
                    // Below zero: the two's complement in the full width (10 digits), as Excel.
                    let v = if x < 0.0 { (x + 2.0 * half) as u64 } else { x as u64 };
                    let width = (bits / base.trailing_zeros()) as usize;
                    let t = to_base(v, base, 0);
                    if x < 0.0 {
                        Value::Text(to_base(v, base, width))
                    } else {
                        match args.get(1) {
                            Some(e) => {
                                let places = libm::trunc(self.num(s, e)?) as usize;
                                if places < t.len() || places > width {
                                    return Err(ERR_NUM);
                                }
                                Value::Text(to_base(v, base, places))
                            }
                            None => Value::Text(t),
                        }
                    }
                }
                "BIN2DEC" | "HEX2DEC" | "OCT2DEC" if n == 1 => {
                    let (base, bits) = match name {
                        "BIN2DEC" => (2u32, 10u32),
                        "OCT2DEC" => (8, 30),
                        _ => (16, 40),
                    };
                    let t = self.txt(s, &args[0])?;
                    if t.trim().len() > (bits / base.trailing_zeros()) as usize {
                        return Err(ERR_NUM);
                    }
                    let v = from_base(&t, base).ok_or(ERR_NUM)? as f64;
                    let full = libm::pow(2.0, bits as f64);
                    Value::Num(if v >= full / 2.0 { v - full } else { v })
                }
                "ROMAN" if want(1, 2) => {
                    let x = libm::trunc(self.num(s, &args[0])?);
                    if !(0.0..=3999.0).contains(&x) {
                        return Err(ERR_VALUE);
                    }
                    Value::Text(roman(x as u32))
                }
                "ARABIC" if n == 1 => {
                    let t = self.txt(s, &args[0])?;
                    Value::Num(arabic(&t).ok_or(ERR_VALUE)?)
                }
                // ---- statistics ----
                "MODE" | "MODE.SNGL" if n >= 1 => {
                    let v = self.nums(s, args)?;
                    let mut best: Option<(f64, usize)> = None;
                    for (i, &x) in v.iter().enumerate() {
                        let count = v.iter().filter(|&&y| y == x).count();
                        if count > 1 && best.is_none_or(|b| count > b.1) && !v[..i].contains(&x) {
                            best = Some((x, count));
                        }
                    }
                    Value::Num(best.ok_or(ERR_NA)?.0)
                }
                "GEOMEAN" | "HARMEAN" if n >= 1 => {
                    let v = self.nums(s, args)?;
                    if v.is_empty() || v.iter().any(|&x| x <= 0.0) {
                        return Err(ERR_NUM);
                    }
                    let k = v.len() as f64;
                    finite(if name == "GEOMEAN" { libm::exp(v.iter().map(|x| libm::log(*x)).sum::<f64>() / k) } else { k / v.iter().map(|x| 1.0 / x).sum::<f64>() })?
                }
                "AVEDEV" | "DEVSQ" | "SKEW" | "KURT" if n >= 1 => {
                    let v = self.nums(s, args)?;
                    let k = v.len() as f64;
                    if v.is_empty() {
                        return Err(ERR_NUM);
                    }
                    let m = v.iter().sum::<f64>() / k;
                    let ss: f64 = v.iter().map(|x| (x - m) * (x - m)).sum();
                    match name {
                        "AVEDEV" => Value::Num(v.iter().map(|x| (x - m).abs()).sum::<f64>() / k),
                        "DEVSQ" => Value::Num(ss),
                        _ => {
                            // Samples' skewness and excess kurtosis, as Excel works them out.
                            let need = if name == "SKEW" { 3.0 } else { 4.0 };
                            if k < need || ss == 0.0 {
                                return Err(ERR_DIV);
                            }
                            let sd = libm::sqrt(ss / (k - 1.0));
                            if name == "SKEW" {
                                let s3: f64 = v.iter().map(|x| libm::pow((x - m) / sd, 3.0)).sum();
                                finite(k / ((k - 1.0) * (k - 2.0)) * s3)?
                            } else {
                                let s4: f64 = v.iter().map(|x| libm::pow((x - m) / sd, 4.0)).sum();
                                finite(k * (k + 1.0) / ((k - 1.0) * (k - 2.0) * (k - 3.0)) * s4 - 3.0 * (k - 1.0) * (k - 1.0) / ((k - 2.0) * (k - 3.0)))?
                            }
                        }
                    }
                }
                "COVARIANCE.P" | "COVARIANCE.S" | "COVAR" if n == 2 => {
                    let (x, y) = self.pairs(s, &args[0], &args[1])?;
                    let k = x.len() as f64;
                    let sample = name == "COVARIANCE.S";
                    if k == 0.0 || (sample && k < 2.0) {
                        return Err(ERR_DIV);
                    }
                    let (mx, my) = (x.iter().sum::<f64>() / k, y.iter().sum::<f64>() / k);
                    let sxy: f64 = x.iter().zip(&y).map(|(a, b)| (a - mx) * (b - my)).sum();
                    Value::Num(sxy / if sample { k - 1.0 } else { k })
                }
                "AVERAGEA" | "MAXA" | "MINA" if n >= 1 => {
                    let v = self.values_a(s, args)?;
                    match name {
                        "AVERAGEA" if v.is_empty() => return Err(ERR_DIV),
                        "AVERAGEA" => Value::Num(v.iter().sum::<f64>() / v.len() as f64),
                        "MAXA" => Value::Num(v.into_iter().reduce(f64::max).unwrap_or(0.0)),
                        _ => Value::Num(v.into_iter().reduce(f64::min).unwrap_or(0.0)),
                    }
                }
                "PERCENTRANK" | "PERCENTRANK.INC" if want(2, 3) => {
                    let mut v = self.nums(s, &args[..1])?;
                    let x = self.num(s, &args[1])?;
                    let sig = self.opt(s, args, 2, 3.0)? as i32;
                    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
                    if v.is_empty() || x < v[0] || x > v[v.len() - 1] || sig < 1 {
                        return Err(ERR_NA);
                    }
                    let k = v.len();
                    // Where x falls among the sorted numbers, between neighbours in a straight line.
                    let below = v.iter().filter(|&&y| y < x).count();
                    let rank = if v.contains(&x) || k == 1 {
                        below as f64 / (k - 1).max(1) as f64
                    } else {
                        let (lo, hi) = (v[below - 1], v[below]);
                        ((below - 1) as f64 + (x - lo) / (hi - lo)) / (k - 1) as f64
                    };
                    let p = libm::pow(10.0, sig as f64);
                    Value::Num(libm::floor(rank * p + 1e-9) / p)
                }
                "RANK.AVG" if want(2, 3) => {
                    let x = self.num(s, &args[0])?;
                    let v = self.nums(s, &args[1..2])?;
                    let up = self.opt(s, args, 2, 0.0)? != 0.0;
                    let ties = v.iter().filter(|&&y| y == x).count();
                    if ties == 0 {
                        return Err(ERR_NA);
                    }
                    let ahead = v.iter().filter(|&&y| if up { y < x } else { y > x }).count();
                    Value::Num(ahead as f64 + (ties as f64 + 1.0) / 2.0)
                }
                "TRIMMEAN" if n == 2 => {
                    let mut v = self.nums(s, &args[..1])?;
                    let p = self.num(s, &args[1])?;
                    if v.is_empty() || !(0.0..1.0).contains(&p) {
                        return Err(ERR_NUM);
                    }
                    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
                    // Leave out the same number at each end (rounded down to an even count).
                    let cut = (libm::floor(v.len() as f64 * p / 2.0)) as usize;
                    let kept = &v[cut..v.len() - cut];
                    Value::Num(kept.iter().sum::<f64>() / kept.len() as f64)
                }
                "LOGEST" | "GROWTH" if want(1, 3) => {
                    // y = b m^x: the straight line through (x, ln y), by least squares.
                    let y = self.nums(s, &args[..1])?;
                    let x: Vec<f64> = match args.get(1) {
                        Some(e) => self.nums(s, core::slice::from_ref(e))?,
                        None => (1..=y.len()).map(|i| i as f64).collect(),
                    };
                    if x.len() != y.len() || y.iter().any(|&v| v <= 0.0) {
                        return Err(ERR_NUM);
                    }
                    let ly: Vec<f64> = y.iter().map(|v| libm::log(*v)).collect();
                    let (slope, intercept, _) = linalg::line(&x, &ly).ok_or(ERR_NUM)?;
                    if name == "LOGEST" {
                        finite(libm::exp(slope))?
                    } else {
                        let at = match args.get(2) {
                            Some(e) => self.nums(s, core::slice::from_ref(e))?.first().copied().ok_or(ERR_VALUE)?,
                            None => x[0],
                        };
                        finite(libm::exp(intercept + slope * at))?
                    }
                }
                // ---- text ----
                "CHAR" | "UNICHAR" if n == 1 => {
                    let c = libm::trunc(self.num(s, &args[0])?);
                    let max = if name == "CHAR" { 255.0 } else { 1_114_111.0 };
                    if !(1.0..=max).contains(&c) {
                        return Err(ERR_VALUE);
                    }
                    Value::Text(String::from(char::from_u32(c as u32).ok_or(ERR_VALUE)?))
                }
                "CODE" | "UNICODE" if n == 1 => {
                    let t = self.txt(s, &args[0])?;
                    let c = t.chars().next().ok_or(ERR_VALUE)? as u32;
                    Value::Num(if name == "CODE" && c > 255 { 63.0 } else { c as f64 })
                }
                "CLEAN" if n == 1 => Value::Text(self.txt(s, &args[0])?.chars().filter(|c| *c as u32 >= 32).collect()),
                "FIXED" if want(1, 3) => {
                    let x = self.num(s, &args[0])?;
                    let d = libm::trunc(self.opt(s, args, 1, 2.0)?).clamp(-15.0, 127.0) as i32;
                    let no_commas = match args.get(2) {
                        Some(e) => truthy(self.eval(s, e))?,
                        None => false,
                    };
                    Value::Text(grouped(x, d, !no_commas))
                }
                "DOLLAR" if want(1, 2) => {
                    let x = self.num(s, &args[0])?;
                    let d = libm::trunc(self.opt(s, args, 1, 2.0)?).clamp(-15.0, 127.0) as i32;
                    let body = grouped(x.abs(), d, true);
                    Value::Text(if x < 0.0 { format!("(${})", body) } else { format!("${}", body) })
                }
                "NUMBERVALUE" if want(1, 3) => {
                    let t = self.txt(s, &args[0])?;
                    let dec = match args.get(1) {
                        Some(e) => self.txt(s, e)?.chars().next().unwrap_or('.'),
                        None => '.',
                    };
                    let group = match args.get(2) {
                        Some(e) => self.txt(s, e)?.chars().next().unwrap_or(','),
                        None => ',',
                    };
                    let mut clean: String = t.chars().filter(|c| !c.is_whitespace() && *c != group).map(|c| if c == dec { '.' } else { c }).collect();
                    let pct = clean.ends_with('%');
                    if pct {
                        clean.pop();
                    }
                    let v: f64 = if clean.is_empty() { 0.0 } else { clean.parse().map_err(|_| ERR_VALUE)? };
                    Value::Num(if pct { v / 100.0 } else { v })
                }
                "T" if n == 1 => match self.eval(s, &args[0]) {
                    Value::Text(t) => Value::Text(t),
                    Value::Err(e) => return Err(e),
                    _ => Value::Text(String::new()),
                },
                "N" if n == 1 => match self.eval(s, &args[0]) {
                    Value::Num(x) => Value::Num(x),
                    Value::Bool(b) => Value::Num(b as u8 as f64),
                    Value::Err(e) => return Err(e),
                    _ => Value::Num(0.0),
                },
                "TEXTBEFORE" | "TEXTAFTER" if want(2, 3) => {
                    let (t, d) = (self.txt(s, &args[0])?, self.txt(s, &args[1])?);
                    let k = libm::trunc(self.opt(s, args, 2, 1.0)?) as i64;
                    if k == 0 || d.is_empty() {
                        return Err(ERR_VALUE);
                    }
                    let hits: Vec<usize> = t.match_indices(&d).map(|(i, _)| i).collect();
                    let i = if k > 0 { hits.get(k as usize - 1) } else { hits.len().checked_sub((-k) as usize).and_then(|j| hits.get(j)) };
                    let &i = i.ok_or(ERR_NA)?;
                    Value::Text(String::from(if name == "TEXTBEFORE" { &t[..i] } else { &t[i + d.len()..] }))
                }
                // ---- dates and times ----
                "TIME" if n == 3 => {
                    let (h, m, sec) = (libm::trunc(self.num(s, &args[0])?), libm::trunc(self.num(s, &args[1])?), libm::trunc(self.num(s, &args[2])?));
                    let total = h * 3600.0 + m * 60.0 + sec;
                    if total < 0.0 {
                        return Err(ERR_NUM);
                    }
                    Value::Num((total % 86400.0) / 86400.0)
                }
                "TIMEVALUE" if n == 1 => {
                    let t = self.txt(s, &args[0])?;
                    // "3/9/2026 6:30 PM": the time part.
                    let tail = t.trim().split_once(' ').filter(|(a, _)| a.contains('/') || a.contains('-')).map_or(t.trim(), |(_, b)| b);
                    Value::Num(time_of(tail).ok_or(ERR_VALUE)?)
                }
                "DATEVALUE" if n == 1 => {
                    let t = self.txt(s, &args[0])?;
                    let first = t.trim().split(' ').next().unwrap_or("");
                    Value::Num(libm::floor(super::super::sheet::parse_date(first).ok_or(ERR_VALUE)?))
                }
                "WEEKNUM" if want(1, 2) => {
                    let d = libm::floor(self.date(s, &args[0])?);
                    let kind = self.opt(s, args, 1, 1.0)? as i64;
                    if kind == 21 {
                        return Ok(Value::Num(iso_week(d) as f64));
                    }
                    // The day weeks start on: 1 Sunday, 2 Monday (and 11-17 Monday to Sunday).
                    let start = match kind {
                        1 | 17 => 6,
                        2 | 11 => 0,
                        12..=16 => (kind - 11) as u32,
                        _ => return Err(ERR_NUM),
                    };
                    let (y, _, _) = date_parts(d);
                    let jan1 = date_serial(y, 1, 1);
                    let offset = (dow(jan1) + 7 - start) % 7;
                    Value::Num(libm::floor((d - jan1 + offset as f64) / 7.0) + 1.0)
                }
                "ISOWEEKNUM" if n == 1 => {
                    let d = libm::floor(self.date(s, &args[0])?);
                    Value::Num(iso_week(d) as f64)
                }
                "YEARFRAC" if want(2, 3) => {
                    let (mut a, mut b) = (libm::floor(self.date(s, &args[0])?), libm::floor(self.date(s, &args[1])?));
                    if a > b {
                        core::mem::swap(&mut a, &mut b);
                    }
                    let basis = self.opt(s, args, 2, 0.0)? as i64;
                    Value::Num(match basis {
                        0 | 4 => days360(a, b, basis == 4) / 360.0,
                        1 => {
                            let ((y1, _, _), (y2, _, _)) = (date_parts(a), date_parts(b));
                            // Within a year (or just to the same date next year): by that year's
                            // length; over more years, by their average length.
                            let one_year = y1 == y2 || (y2 == y1 + 1 && b <= date_serial(y2, date_parts(a).1, date_parts(a).2));
                            let days_in = if one_year {
                                if y1 == y2 {
                                    if is_leap(y1) { 366.0 } else { 365.0 }
                                } else {
                                    let feb29 = (y1..=y2).any(|y| is_leap(y) && { let f = date_serial(y, 2, 29); f >= a && f <= b });
                                    if feb29 { 366.0 } else { 365.0 }
                                }
                            } else {
                                (date_serial(y2 + 1, 1, 1) - date_serial(y1, 1, 1)) / (y2 - y1 + 1) as f64
                            };
                            (b - a) / days_in
                        }
                        2 => (b - a) / 360.0,
                        3 => (b - a) / 365.0,
                        _ => return Err(ERR_NUM),
                    })
                }
                "DAYS360" if want(2, 3) => {
                    let (a, b) = (libm::floor(self.date(s, &args[0])?), libm::floor(self.date(s, &args[1])?));
                    let european = match args.get(2) {
                        Some(e) => truthy(self.eval(s, e))?,
                        None => false,
                    };
                    let (lo, hi, sign) = if a <= b { (a, b, 1.0) } else { (b, a, -1.0) };
                    Value::Num(sign * days360(lo, hi, european))
                }
                "NETWORKDAYS" if want(2, 3) => {
                    let (a, b) = (libm::floor(self.date(s, &args[0])?), libm::floor(self.date(s, &args[1])?));
                    let hol = self.holidays(s, args.get(2))?;
                    let (lo, hi, sign) = if a <= b { (a, b, 1.0) } else { (b, a, -1.0) };
                    if hi - lo > 400_000.0 {
                        return Err(ERR_NUM);
                    }
                    let mut count = 0.0;
                    let mut d = lo;
                    while d <= hi {
                        if dow(d) < 5 && !hol.contains(&d) {
                            count += 1.0;
                        }
                        d += 1.0;
                    }
                    Value::Num(sign * count)
                }
                "WORKDAY" if want(2, 3) => {
                    let start = libm::floor(self.date(s, &args[0])?);
                    let days = libm::trunc(self.num(s, &args[1])?);
                    let hol = self.holidays(s, args.get(2))?;
                    if days.abs() > 100_000.0 {
                        return Err(ERR_NUM);
                    }
                    let step = if days < 0.0 { -1.0 } else { 1.0 };
                    let mut left = days.abs();
                    let mut d = start;
                    while left > 0.0 {
                        d += step;
                        if dow(d) < 5 && !hol.contains(&d) {
                            left -= 1.0;
                        }
                    }
                    Value::Num(d)
                }
                // ---- what's in a cell, and where it is ----
                "ISLOGICAL" if n == 1 => Value::Bool(matches!(self.raw(s, &args[0]), Value::Bool(_))),
                "ISNONTEXT" if n == 1 => Value::Bool(!matches!(self.raw(s, &args[0]), Value::Text(_))),
                "ISFORMULA" if n == 1 => match &args[0] {
                    Expr::Ref(name, r, c) => {
                        let si = self.sheet_index(s, name).ok_or(super::ERR_REF)?;
                        Value::Bool(matches!(self.wb.sheets[si].cells.get(&(*r, *c)).map(|x| &x.content), Some(Content::Formula(..))))
                    }
                    _ => return Err(ERR_VALUE),
                },
                "TYPE" if n == 1 => Value::Num(match self.arg(s, &args[0]) {
                    Arg::Many(_) => 64.0,
                    Arg::One(Value::Num(_)) | Arg::One(Value::Empty) => 1.0,
                    Arg::One(Value::Text(_)) => 2.0,
                    Arg::One(Value::Bool(_)) => 4.0,
                    Arg::One(Value::Err(_)) => 16.0,
                }),
                "ROW" | "COLUMN" if n <= 1 => {
                    let (r, c) = match args.first() {
                        Some(Expr::Ref(_, r, c)) => (*r, *c),
                        Some(Expr::Range(_, (r, c), _)) => (*r, *c),
                        Some(_) => return Err(ERR_VALUE),
                        // The cell the formula is in.
                        None => self.busy.last().map(|&(_, r, c)| (r, c)).ok_or(ERR_VALUE)?,
                    };
                    Value::Num(if name == "ROW" { r } else { c } as f64 + 1.0)
                }
                "ROWS" | "COLUMNS" if n == 1 => match &args[0] {
                    Expr::Ref(..) | Expr::Range(..) => {
                        let (rows, cols) = raw_size(&args[0]);
                        Value::Num(if name == "ROWS" { rows } else { cols } as f64)
                    }
                    _ => Value::Num(1.0),
                },
                "ADDRESS" if want(2, 5) => {
                    let (r, c) = (libm::trunc(self.num(s, &args[0])?), libm::trunc(self.num(s, &args[1])?));
                    if r < 1.0 || c < 1.0 || r > super::super::sheet::MAX_ROWS as f64 || c > super::super::sheet::MAX_COLS as f64 {
                        return Err(ERR_VALUE);
                    }
                    let abs = self.opt(s, args, 2, 1.0)? as i64;
                    let (ac, ar) = match abs {
                        1 => (true, true),
                        2 => (false, true),
                        3 => (true, false),
                        4 => (false, false),
                        _ => return Err(ERR_VALUE),
                    };
                    let mut a = format!("{}{}{}{}", if ac { "$" } else { "" }, super::super::sheet::col_name(c as u32 - 1), if ar { "$" } else { "" }, r as u32);
                    if let Some(e) = args.get(4) {
                        let sheet = self.txt(s, e)?;
                        a = format!("{}!{}", if sheet.contains(' ') { format!("'{}'", sheet) } else { sheet }, a);
                    }
                    Value::Text(a)
                }
                "SUBTOTAL" if n >= 2 => {
                    let f = libm::trunc(self.num(s, &args[0])?) as i64;
                    // The numbers in the ranges, leaving out other SUBTOTALs (so a grand total
                    // over subtotals doesn't count them twice).
                    let mut v = Vec::new();
                    let mut count_a = 0usize;
                    for a in &args[1..] {
                        let (si, r0, c0, r1, c1) = self.rect(s, a)?;
                        let keys: Vec<(u32, u32)> = self.wb.sheets[si].cells.range((r0, 0)..=(r1, u32::MAX)).map(|(k, _)| *k).filter(|(_, c)| (c0..=c1).contains(c)).collect();
                        for (r, c) in keys {
                            let sub = matches!(&self.wb.sheets[si].cells[&(r, c)].content, Content::Formula(f, _) if f.trim_start().to_ascii_uppercase().starts_with("SUBTOTAL("));
                            if sub {
                                continue;
                            }
                            match self.cell(si, r, c) {
                                Value::Num(x) => {
                                    v.push(x);
                                    count_a += 1;
                                }
                                Value::Err(e) => return Err(e),
                                Value::Empty => {}
                                _ => count_a += 1,
                            }
                        }
                    }
                    let k = v.len() as f64;
                    let mean = if k > 0.0 { v.iter().sum::<f64>() / k } else { 0.0 };
                    let ss: f64 = v.iter().map(|x| (x - mean) * (x - mean)).sum();
                    finite(match f % 100 {
                        1 if k == 0.0 => return Err(ERR_DIV),
                        1 => mean,
                        2 => k,
                        3 => count_a as f64,
                        4 => v.iter().copied().reduce(f64::max).unwrap_or(0.0),
                        5 => v.iter().copied().reduce(f64::min).unwrap_or(0.0),
                        6 => v.iter().product(),
                        7 if k < 2.0 => return Err(ERR_DIV),
                        7 => libm::sqrt(ss / (k - 1.0)),
                        8 if k == 0.0 => return Err(ERR_DIV),
                        8 => libm::sqrt(ss / k),
                        9 => v.iter().sum(),
                        10 if k < 2.0 => return Err(ERR_DIV),
                        10 => ss / (k - 1.0),
                        11 if k == 0.0 => return Err(ERR_DIV),
                        11 => ss / k,
                        _ => return Err(ERR_VALUE),
                    })?
                }
                // ---- money ----
                "CUMIPMT" | "CUMPRINC" if n == 6 => {
                    let (rate, periods, pv) = (self.num(s, &args[0])?, libm::trunc(self.num(s, &args[1])?), self.num(s, &args[2])?);
                    let (first, last) = (libm::trunc(self.num(s, &args[3])?), libm::trunc(self.num(s, &args[4])?));
                    let at_start = self.num(s, &args[5])? != 0.0;
                    if rate <= 0.0 || periods <= 0.0 || pv <= 0.0 || first < 1.0 || last < first || last > periods {
                        return Err(ERR_NUM);
                    }
                    // The loan paid off period by period: each payment's interest and the rest.
                    let grow = libm::pow(1.0 + rate, periods);
                    let early = if at_start { 1.0 + rate } else { 1.0 };
                    let pay = rate * pv * grow / (early * (grow - 1.0));
                    let mut balance = pv;
                    let (mut interest, mut principal) = (0.0, 0.0);
                    for k in 1..=last as u64 {
                        let i = if at_start && k == 1 { 0.0 } else { balance * rate };
                        let p = pay - i;
                        if k as f64 >= first {
                            interest += i;
                            principal += p;
                        }
                        balance -= p;
                    }
                    finite(-(if name == "CUMIPMT" { interest } else { principal }))?
                }
                "EFFECT" | "NOMINAL" if n == 2 => {
                    let (r, k) = (self.num(s, &args[0])?, libm::trunc(self.num(s, &args[1])?));
                    if r <= 0.0 || k < 1.0 {
                        return Err(ERR_NUM);
                    }
                    finite(if name == "EFFECT" { libm::pow(1.0 + r / k, k) - 1.0 } else { k * (libm::pow(1.0 + r, 1.0 / k) - 1.0) })?
                }
                "SLN" if n == 3 => {
                    let (cost, salvage, life) = (self.num(s, &args[0])?, self.num(s, &args[1])?, self.num(s, &args[2])?);
                    if life == 0.0 {
                        return Err(ERR_DIV);
                    }
                    Value::Num((cost - salvage) / life)
                }
                "SYD" if n == 4 => {
                    let (cost, salvage, life, per) = (self.num(s, &args[0])?, self.num(s, &args[1])?, self.num(s, &args[2])?, self.num(s, &args[3])?);
                    if life <= 0.0 || per <= 0.0 || per > life {
                        return Err(ERR_NUM);
                    }
                    Value::Num((cost - salvage) * (life - per + 1.0) * 2.0 / (life * (life + 1.0)))
                }
                "DDB" if want(4, 5) => {
                    let (cost, salvage, life, per) = (self.num(s, &args[0])?, self.num(s, &args[1])?, self.num(s, &args[2])?, self.num(s, &args[3])?);
                    let factor = self.opt(s, args, 4, 2.0)?;
                    if cost < 0.0 || salvage < 0.0 || life <= 0.0 || per <= 0.0 || per > life || factor <= 0.0 {
                        return Err(ERR_NUM);
                    }
                    // Each year a share of what's left, never below the salvage value.
                    let mut value = cost;
                    let mut dep = 0.0;
                    for _ in 0..libm::ceil(per) as u64 {
                        dep = (value * factor / life).min((value - salvage).max(0.0));
                        value -= dep;
                    }
                    Value::Num(dep)
                }
                "DB" if want(4, 5) => {
                    let (cost, salvage, life, per) = (self.num(s, &args[0])?, self.num(s, &args[1])?, self.num(s, &args[2])?, libm::trunc(self.num(s, &args[3])?));
                    let months = libm::trunc(self.opt(s, args, 4, 12.0)?);
                    if cost <= 0.0 || salvage < 0.0 || life <= 0.0 || per < 1.0 || per > life + 1.0 || !(1.0..=12.0).contains(&months) {
                        return Err(ERR_NUM);
                    }
                    // Fixed-declining balance: the rate rounded to three places, as Excel.
                    let rate = libm::round((1.0 - libm::pow(salvage / cost, 1.0 / life)) * 1000.0) / 1000.0;
                    let mut total = 0.0;
                    let mut dep = 0.0;
                    for p in 1..=per as u64 {
                        dep = if p == 1 {
                            cost * rate * months / 12.0
                        } else if p as f64 == life + 1.0 {
                            (cost - total) * rate * (12.0 - months) / 12.0
                        } else {
                            (cost - total) * rate
                        };
                        total += dep;
                    }
                    Value::Num(dep)
                }
                "PDURATION" if n == 3 => {
                    let (r, pv, fv) = (self.num(s, &args[0])?, self.num(s, &args[1])?, self.num(s, &args[2])?);
                    if r <= 0.0 || pv <= 0.0 || fv <= 0.0 {
                        return Err(ERR_NUM);
                    }
                    finite((libm::log(fv) - libm::log(pv)) / libm::log(1.0 + r))?
                }
                "RRI" if n == 3 => {
                    let (k, pv, fv) = (self.num(s, &args[0])?, self.num(s, &args[1])?, self.num(s, &args[2])?);
                    if k <= 0.0 || pv == 0.0 {
                        return Err(ERR_NUM);
                    }
                    finite(libm::pow(fv / pv, 1.0 / k) - 1.0)?
                }
                _ => return Err(super::NOT_MINE),
            })
        })();
        match r {
            Err(e) if e == super::NOT_MINE => None,
            r => Some(r),
        }
    }
}

/// ISO 8601 week number: weeks start on Monday, week 1 holds the year's first Thursday.
fn iso_week(d: f64) -> u32 {
    let thursday = d - dow(d) as f64 + 3.0;
    let (y, _, _) = date_parts(thursday);
    let jan1 = date_serial(y, 1, 1);
    (libm::floor((thursday - jan1) / 7.0) + 1.0) as u32
}

/// Days between two dates counting every month as 30 days (US/NASD rules, or European).
fn days360(a: f64, b: f64, european: bool) -> f64 {
    let ((y1, m1, mut d1), (y2, m2, mut d2)) = (date_parts(a), date_parts(b));
    let last_of_feb = |y: i64, m: i64, d: i64| m == 2 && d == if is_leap(y) { 29 } else { 28 };
    if european {
        d1 = d1.min(30);
        d2 = d2.min(30);
    } else {
        if last_of_feb(y1, m1, d1) && last_of_feb(y2, m2, d2) {
            d2 = 30;
        }
        if last_of_feb(y1, m1, d1) {
            d1 = 30;
        }
        if d2 == 31 && d1 >= 30 {
            d2 = 30;
        }
        if d1 == 31 {
            d1 = 30;
        }
    }
    ((y2 - y1) * 360 + (m2 - m1) * 30 + (d2 - d1)) as f64
}
