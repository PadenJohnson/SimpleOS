//! Formulas: a parser and evaluator for the common Excel subset.
//!
//! Operators: + - * / ^ & % = <> < > <= >=, references (A1, $A$1, Sheet2!A1,
//! 'My sheet'!A1:B3), and functions SUM AVERAGE MIN MAX COUNT COUNTA IF IFERROR ROUND
//! ROUNDUP ROUNDDOWN ABS AND OR NOT CONCATENATE CONCAT LEN UPPER LOWER TRIM LEFT RIGHT MID
//! TODAY SUMIF COUNTIF PRODUCT INT MOD SQRT POWER, and (in `more`) looking things up
//! (VLOOKUP HLOOKUP XLOOKUP INDEX MATCH CHOOSE), dates (YEAR MONTH DAY WEEKDAY DATE DAYS
//! EDATE EOMONTH DATEDIF HOUR MINUTE SECOND), text (TEXT FIND SEARCH SUBSTITUTE REPLACE VALUE
//! PROPER REPT EXACT TEXTJOIN), statistics (MEDIAN LARGE SMALL RANK STDEV VAR COUNTBLANK
//! AVERAGEIF SUMIFS COUNTIFS AVERAGEIFS MAXIFS MINIFS SUMPRODUCT; trend lines: SLOPE
//! INTERCEPT RSQ CORREL PEARSON FORECAST STEYX LINEST TREND), matrices (MMULT MINVERSE
//! MDETERM TRANSPOSE: a whole matrix inside SUM or INDEX, its first number on its own), sums (PI RAND RANDBETWEEN
//! FLOOR CEILING TRUNC SIGN EXP LN LOG LOG10 SIN COS TAN RADIANS DEGREES MROUND), tests (IFS
//! XOR SWITCH ISBLANK ISNUMBER ISTEXT ISERROR ISNA IFNA NA), loans and investments (PMT FV
//! PV NPV IRR XNPV XIRR RATE NPER IPMT PPMT: the rates found by `math::solve`) and
//! probability (NORM.DIST NORM.INV T.DIST T.INV CHISQ.DIST BINOM.DIST POISSON.DIST
//! EXPON.DIST CONFIDENCE PERCENTILE QUARTILE ERF GAMMALN and their older names:
//! `math::stats`). Whole
//! columns (A:A) work as ranges. Anything else shows the value the file last saved, or
//! #NAME?.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use super::sheet::{date_parts, date_serial, general, parse_cell, today_serial, weekday, Content, NumFmt, Value, Workbook};
use crate::math::linalg::{self, Mat};
use crate::math::{solve, stats};

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    /// A cell reference, maybe with a sheet: (sheet, row, col)
    Ref(Option<String>, u32, u32),
    /// A whole column, as in A:A (sheet, column).
    Col(Option<String>, u32),
    Ident(String),
    Op(&'static str),
    LParen,
    RParen,
    Comma,
    Colon,
}

#[derive(Clone, Debug)]
enum Expr {
    Num(f64),
    Str(String),
    Bool(bool),
    Ref(Option<String>, u32, u32),
    Range(Option<String>, (u32, u32), (u32, u32)),
    Neg(Box<Expr>),
    Pct(Box<Expr>),
    Bin(&'static str, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

const ERR_VALUE: &str = "#VALUE!";
const ERR_DIV: &str = "#DIV/0!";
const ERR_REF: &str = "#REF!";
const ERR_NAME: &str = "#NAME?";
const ERR_CYCLE: &str = "#CYCLE!";
const ERR_NUM: &str = "#NUM!";
const ERR_NA: &str = "#N/A";
/// The last row a sheet can have (whole-column ranges end here).
const LAST_ROW: u32 = 1_048_575;

/// "A", "$BC": a column on its own (for A:A).
fn col_index(word: &str) -> Option<u32> {
    let w = word.strip_prefix('$').unwrap_or(word);
    if w.is_empty() || w.len() > 3 || !w.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let n = w.chars().fold(0u32, |a, c| a * 26 + (c.to_ascii_uppercase() as u32 - 'A' as u32 + 1));
    (n <= 16384).then(|| n - 1)
}

fn tokenize(s: &str) -> Result<Vec<Tok>, &'static str> {
    let b: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '#' {
            // "#REF!" is what's left of a reference to cells that were taken out.
            return Err(if b[i..].starts_with(&['#', 'R', 'E', 'F', '!']) { ERR_REF } else { ERR_VALUE });
        }
        if c.is_ascii_digit() || (c == '.' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let st = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == '.') {
                i += 1;
            }
            if i < b.len() && (b[i] == 'e' || b[i] == 'E') && b.get(i + 1).is_some_and(|d| d.is_ascii_digit() || *d == '-' || *d == '+') {
                i += 2;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let t: String = b[st..i].iter().collect();
            // "1:3" style row ranges aren't supported; plain numbers only.
            out.push(Tok::Num(t.parse().map_err(|_| ERR_VALUE)?));
            continue;
        }
        if c == '"' {
            let mut t = String::new();
            i += 1;
            loop {
                match b.get(i) {
                    None => return Err(ERR_VALUE),
                    Some('"') if b.get(i + 1) == Some(&'"') => {
                        t.push('"');
                        i += 2;
                    }
                    Some('"') => {
                        i += 1;
                        break;
                    }
                    Some(&ch) => {
                        t.push(ch);
                        i += 1;
                    }
                }
            }
            out.push(Tok::Str(t));
            continue;
        }
        if c == '\'' {
            // 'Sheet name'!A1
            let mut name = String::new();
            i += 1;
            loop {
                match b.get(i) {
                    None => return Err(ERR_REF),
                    Some('\'') if b.get(i + 1) == Some(&'\'') => {
                        name.push('\'');
                        i += 2;
                    }
                    Some('\'') => {
                        i += 1;
                        break;
                    }
                    Some(&ch) => {
                        name.push(ch);
                        i += 1;
                    }
                }
            }
            if b.get(i) != Some(&'!') {
                return Err(ERR_REF);
            }
            i += 1;
            let st = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == '$') {
                i += 1;
            }
            let r: String = b[st..i].iter().collect();
            let (row, col) = parse_cell(&r).ok_or(ERR_REF)?;
            out.push(Tok::Ref(Some(name), row, col));
            continue;
        }
        if c.is_ascii_alphabetic() || c == '$' || c == '_' {
            let st = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == '$' || b[i] == '_' || b[i] == '.') {
                i += 1;
            }
            let word: String = b[st..i].iter().collect();
            if b.get(i) == Some(&'!') {
                // Sheet1!A1
                i += 1;
                let st = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == '$') {
                    i += 1;
                }
                let r: String = b[st..i].iter().collect();
                match (parse_cell(&r), col_index(&r)) {
                    (Some((row, col)), _) => out.push(Tok::Ref(Some(word), row, col)),
                    (None, Some(col)) if b.get(i) == Some(&':') => out.push(Tok::Col(Some(word), col)),
                    _ => return Err(ERR_REF),
                }
            } else if let (Some((row, col)), false) = (parse_cell(&word), b.get(i) == Some(&'(')) {
                out.push(Tok::Ref(None, row, col));
            } else if let (Some(col), true) = (col_index(&word), b.get(i) == Some(&':') || matches!(out.as_slice(), [.., Tok::Col(..), Tok::Colon])) {
                out.push(Tok::Col(None, col));
            } else {
                out.push(Tok::Ident(word.to_ascii_uppercase()));
            }
            continue;
        }
        let two: String = b[i..(i + 2).min(b.len())].iter().collect();
        let op2 = match two.as_str() {
            "<=" => Some("<="),
            ">=" => Some(">="),
            "<>" => Some("<>"),
            _ => None,
        };
        if let Some(op) = op2 {
            out.push(Tok::Op(op));
            i += 2;
            continue;
        }
        out.push(match c {
            '+' => Tok::Op("+"),
            '-' => Tok::Op("-"),
            '*' => Tok::Op("*"),
            '/' => Tok::Op("/"),
            '^' => Tok::Op("^"),
            '&' => Tok::Op("&"),
            '%' => Tok::Op("%"),
            '=' => Tok::Op("="),
            '<' => Tok::Op("<"),
            '>' => Tok::Op(">"),
            '(' => Tok::LParen,
            ')' => Tok::RParen,
            ',' | ';' => Tok::Comma,
            ':' => Tok::Colon,
            _ => return Err(ERR_NAME),
        });
        i += 1;
    }
    Ok(out)
}

struct Parser {
    t: Vec<Tok>,
    p: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.p)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.t.get(self.p).cloned();
        self.p += 1;
        t
    }
    fn op(&self) -> Option<&'static str> {
        match self.peek() {
            Some(Tok::Op(o)) => Some(o),
            _ => None,
        }
    }

    fn compare(&mut self) -> Result<Expr, &'static str> {
        let mut l = self.concat()?;
        while let Some(o) = self.op().filter(|o| matches!(*o, "=" | "<>" | "<" | ">" | "<=" | ">=")) {
            self.p += 1;
            let r = self.concat()?;
            l = Expr::Bin(o, Box::new(l), Box::new(r));
        }
        Ok(l)
    }
    fn concat(&mut self) -> Result<Expr, &'static str> {
        let mut l = self.add()?;
        while self.op() == Some("&") {
            self.p += 1;
            let r = self.add()?;
            l = Expr::Bin("&", Box::new(l), Box::new(r));
        }
        Ok(l)
    }
    fn add(&mut self) -> Result<Expr, &'static str> {
        let mut l = self.mul()?;
        while let Some(o) = self.op().filter(|o| matches!(*o, "+" | "-")) {
            self.p += 1;
            let r = self.mul()?;
            l = Expr::Bin(o, Box::new(l), Box::new(r));
        }
        Ok(l)
    }
    fn mul(&mut self) -> Result<Expr, &'static str> {
        let mut l = self.pow()?;
        while let Some(o) = self.op().filter(|o| matches!(*o, "*" | "/")) {
            self.p += 1;
            let r = self.pow()?;
            l = Expr::Bin(o, Box::new(l), Box::new(r));
        }
        Ok(l)
    }
    fn pow(&mut self) -> Result<Expr, &'static str> {
        let mut l = self.unary()?;
        while self.op() == Some("^") {
            self.p += 1;
            let r = self.unary()?;
            l = Expr::Bin("^", Box::new(l), Box::new(r));
        }
        Ok(l)
    }
    fn unary(&mut self) -> Result<Expr, &'static str> {
        match self.op() {
            Some("-") => {
                self.p += 1;
                Ok(Expr::Neg(Box::new(self.unary()?)))
            }
            Some("+") => {
                self.p += 1;
                self.unary()
            }
            _ => self.postfix(),
        }
    }
    fn postfix(&mut self) -> Result<Expr, &'static str> {
        let mut e = self.primary()?;
        while self.op() == Some("%") {
            self.p += 1;
            e = Expr::Pct(Box::new(e));
        }
        Ok(e)
    }
    fn primary(&mut self) -> Result<Expr, &'static str> {
        match self.next().ok_or(ERR_VALUE)? {
            Tok::Num(n) => Ok(Expr::Num(n)),
            Tok::Str(s) => Ok(Expr::Str(s)),
            Tok::Ref(sheet, r, c) => {
                if self.peek() == Some(&Tok::Colon) {
                    self.p += 1;
                    match self.next() {
                        Some(Tok::Ref(_, r2, c2)) => Ok(Expr::Range(sheet, (r.min(r2), c.min(c2)), (r.max(r2), c.max(c2)))),
                        _ => Err(ERR_REF),
                    }
                } else {
                    Ok(Expr::Ref(sheet, r, c))
                }
            }
            Tok::Col(sheet, c) => {
                if self.next() != Some(Tok::Colon) {
                    return Err(ERR_REF);
                }
                match self.next() {
                    Some(Tok::Col(_, c2)) => Ok(Expr::Range(sheet, (0, c.min(c2)), (LAST_ROW, c.max(c2)))),
                    _ => Err(ERR_REF),
                }
            }
            Tok::Ident(name) => {
                if self.peek() == Some(&Tok::LParen) {
                    self.p += 1;
                    let mut args = Vec::new();
                    if self.peek() == Some(&Tok::RParen) {
                        self.p += 1;
                        return Ok(Expr::Call(name, args));
                    }
                    loop {
                        args.push(self.compare()?);
                        match self.next() {
                            Some(Tok::Comma) => continue,
                            Some(Tok::RParen) => break,
                            _ => return Err(ERR_VALUE),
                        }
                    }
                    Ok(Expr::Call(name, args))
                } else if name == "TRUE" {
                    Ok(Expr::Bool(true))
                } else if name == "FALSE" {
                    Ok(Expr::Bool(false))
                } else {
                    Err(ERR_NAME)
                }
            }
            Tok::LParen => {
                let e = self.compare()?;
                if self.next() != Some(Tok::RParen) {
                    return Err(ERR_VALUE);
                }
                Ok(e)
            }
            _ => Err(ERR_VALUE),
        }
    }
}

fn parse(f: &str) -> Result<Expr, &'static str> {
    let mut p = Parser { t: tokenize(f)?, p: 0 };
    let e = p.compare()?;
    if p.p != p.t.len() {
        return Err(ERR_VALUE);
    }
    Ok(e)
}

/// Functions whose answer is a whole matrix (math::linalg's): inside SUM, AVERAGE and the
/// like every number counts, INDEX picks one, and on their own they show the first.
const MATRIX_FNS: &[&str] = &["MMULT", "MINVERSE", "TRANSPOSE", "LINEST", "TREND"];

/// The names of functions Solon can calculate.
const KNOWN: &[&str] = &[
    "VLOOKUP", "HLOOKUP", "XLOOKUP", "INDEX", "MATCH", "CHOOSE", "YEAR", "MONTH", "DAY", "WEEKDAY", "DATE", "DAYS", "EDATE", "EOMONTH", "DATEDIF", "HOUR", "MINUTE", "SECOND",
    "TEXT", "FIND", "SEARCH", "SUBSTITUTE", "REPLACE", "VALUE", "PROPER", "REPT", "EXACT", "TEXTJOIN", "MEDIAN", "LARGE", "SMALL", "RANK", "RANK.EQ", "STDEV", "STDEV.S",
    "STDEV.P", "STDEVP", "VAR", "VAR.S", "VAR.P", "VARP", "COUNTBLANK", "AVERAGEIF", "SUMIFS", "COUNTIFS", "AVERAGEIFS", "MAXIFS", "MINIFS", "SUMPRODUCT", "PI", "RAND",
    "RANDBETWEEN", "FLOOR", "CEILING", "TRUNC", "SIGN", "EXP", "LN", "LOG", "LOG10", "SIN", "COS", "TAN", "RADIANS", "DEGREES", "MROUND", "IFS", "XOR", "SWITCH", "ISBLANK",
    "ISNUMBER", "ISTEXT", "ISERROR", "ISERR", "ISNA", "IFNA", "NA", "PMT", "FV", "PV", "SLOPE", "INTERCEPT", "RSQ", "CORREL", "PEARSON",
    "FORECAST", "FORECAST.LINEAR", "STEYX", "LINEST", "TREND", "MMULT", "MINVERSE", "MDETERM", "TRANSPOSE",
    "NPV", "IRR", "XNPV", "XIRR", "RATE", "NPER", "IPMT", "PPMT", "NORM.DIST", "NORMDIST", "NORM.INV", "NORMINV", "NORM.S.DIST",
    "NORMSDIST", "NORM.S.INV", "NORMSINV", "STANDARDIZE", "T.DIST", "T.DIST.2T", "T.DIST.RT", "TDIST", "T.INV", "T.INV.2T", "TINV",
    "CONFIDENCE", "CONFIDENCE.NORM", "CONFIDENCE.T", "BINOM.DIST", "BINOMDIST", "POISSON.DIST", "POISSON", "EXPON.DIST",
    "EXPONDIST", "CHISQ.DIST", "CHISQ.DIST.RT", "CHIDIST", "CHISQ.INV", "CHISQ.INV.RT", "CHIINV", "GAMMALN", "GAMMALN.PRECISE",
    "ERF", "ERFC", "PERCENTILE", "PERCENTILE.INC", "QUARTILE", "QUARTILE.INC",
    "SUM", "AVERAGE", "MIN", "MAX", "COUNT", "COUNTA", "IF", "IFERROR", "ROUND", "ROUNDUP", "ROUNDDOWN", "ABS", "AND", "OR", "NOT", "CONCATENATE", "CONCAT", "LEN", "UPPER",
    "LOWER", "TRIM", "LEFT", "RIGHT", "MID", "TODAY", "SUMIF", "COUNTIF", "PRODUCT", "INT", "MOD", "SQRT", "POWER", "NOW",
];

#[path = "formula_more.rs"]
mod more;

/// Every function Solon can calculate (for the checks that the help covers them all).
#[allow(dead_code)]
pub fn known() -> impl Iterator<Item = &'static str> {
    KNOWN.iter().chain(more::KNOWN_MORE.iter()).copied()
}

fn uses_unknown(e: &Expr) -> bool {
    match e {
        Expr::Call(n, args) => !(KNOWN.contains(&n.as_str()) || more::KNOWN_MORE.contains(&n.as_str())) || args.iter().any(uses_unknown),
        Expr::Neg(x) | Expr::Pct(x) => uses_unknown(x),
        Expr::Bin(_, a, b) => uses_unknown(a) || uses_unknown(b),
        _ => false,
    }
}

struct Eval<'a> {
    wb: &'a Workbook,
    done: BTreeMap<(usize, u32, u32), Value>,
    busy: Vec<(usize, u32, u32)>,
    /// How far each sheet is in use (last row, last column), once asked for.
    extents: BTreeMap<usize, (u32, u32)>,
}

/// One argument: a single value, or every value of a range (empty cells left out).
enum Arg {
    One(Value),
    Many(Vec<Value>),
}

impl<'a> Eval<'a> {
    fn sheet_index(&self, cur: usize, name: &Option<String>) -> Option<usize> {
        match name {
            None => Some(cur),
            Some(n) => self.wb.sheets.iter().position(|s| s.name.eq_ignore_ascii_case(n)),
        }
    }

    fn cell(&mut self, s: usize, r: u32, c: u32) -> Value {
        let Some(cell) = self.wb.sheets.get(s).and_then(|sh| sh.cells.get(&(r, c))) else { return Value::Empty };
        match &cell.content {
            Content::Num(n) => Value::Num(*n),
            Content::Text(t) => Value::Text(t.clone()),
            Content::Bool(b) => Value::Bool(*b),
            Content::Formula(f, cached) => {
                if let Some(v) = self.done.get(&(s, r, c)) {
                    return v.clone();
                }
                if self.busy.contains(&(s, r, c)) {
                    return Value::Err(ERR_CYCLE);
                }
                self.busy.push((s, r, c));
                let v = match parse(f) {
                    Ok(e) if uses_unknown(&e) => cached.clone().unwrap_or(Value::Err(ERR_NAME)),
                    Ok(e) => self.eval(s, &e),
                    Err(err) => cached.clone().unwrap_or(Value::Err(err)),
                };
                self.busy.pop();
                // A cell in a cycle isn't final; everything else is remembered.
                if v != Value::Err(ERR_CYCLE) || self.busy.is_empty() {
                    self.done.insert((s, r, c), v.clone());
                }
                v
            }
        }
    }

    fn arg(&mut self, s: usize, e: &Expr) -> Arg {
        match e {
            Expr::Range(name, (r0, c0), (r1, c1)) => {
                let Some(si) = self.sheet_index(s, name) else { return Arg::One(Value::Err(ERR_REF)) };
                let mut v = Vec::new();
                // Only cells that exist (ranges like A:A over a million rows stay fast).
                let keys: Vec<(u32, u32)> = self.wb.sheets[si].cells.range((*r0, 0)..=(*r1, u32::MAX)).map(|(k, _)| *k).filter(|(_, c)| (*c0..=*c1).contains(c)).collect();
                for (r, c) in keys {
                    v.push(self.cell(si, r, c));
                }
                Arg::Many(v)
            }
            Expr::Call(name, args) if MATRIX_FNS.contains(&name.as_str()) => match self.matrix_call(s, name, args) {
                Ok(m) => Arg::Many(m.a.iter().map(|&x| if x.is_nan() { Value::Err(ERR_NA) } else { Value::Num(x) }).collect()),
                Err(e) => Arg::One(Value::Err(e)),
            },
            other => Arg::One(self.eval(s, other)),
        }
    }

    /// A range of numbers, or a matrix function's answer, or one number, as a matrix (a
    /// blank or a word in it: #VALUE!, as Excel).
    fn matrix(&mut self, s: usize, e: &Expr) -> Result<Mat, &'static str> {
        match e {
            Expr::Range(..) | Expr::Ref(..) => {
                let (si, r0, c0, _, _) = self.rect(s, e)?;
                // (As written: a range past the cells in use counts its blanks.)
                let (rows, cols) = match e {
                    Expr::Range(_, (a, b), (c, d)) if *c - *a < 100_000 => (c - a + 1, d - b + 1),
                    Expr::Range(..) => {
                        let (_, _, _, r1, c1) = self.rect(s, e)?;
                        (r1 - r0 + 1, c1 - c0 + 1)
                    }
                    _ => (1, 1),
                };
                if rows as u64 * cols as u64 > 1_000_000 {
                    return Err(ERR_NUM);
                }
                let mut a = Vec::with_capacity((rows * cols) as usize);
                for r in 0..rows {
                    for c in 0..cols {
                        match self.cell(si, r0 + r, c0 + c) {
                            Value::Num(x) => a.push(x),
                            Value::Err(e) => return Err(e),
                            _ => return Err(ERR_VALUE),
                        }
                    }
                }
                Mat::from_rows(rows as usize, cols as usize, a).ok_or(ERR_VALUE)
            }
            Expr::Call(name, args) if MATRIX_FNS.contains(&name.as_str()) => self.matrix_call(s, name, args),
            other => Ok(Mat { rows: 1, cols: 1, a: alloc::vec![self.num(s, other)?] }),
        }
    }

    /// Known y's and x's for a fit (LINEST, TREND): the x's a row per point, and whether the
    /// y's ran down a column.
    fn fit_data(&mut self, s: usize, args: &[Expr]) -> Result<(Mat, Vec<f64>, bool), &'static str> {
        let y = self.matrix(s, &args[0])?;
        if y.rows != 1 && y.cols != 1 {
            return Err(ERR_REF);
        }
        let down = y.cols == 1;
        let n = y.a.len();
        let x = match args.get(1) {
            None => Mat { rows: n, cols: 1, a: (1..=n).map(|i| i as f64).collect() },
            Some(e) => {
                let x = self.matrix(s, e)?;
                // A column of y's: a column of x's for each thing; a row of y's: a row each.
                if down && x.rows == n {
                    x
                } else if !down && x.cols == n {
                    x.transpose()
                } else if x.a.len() == n {
                    Mat { rows: n, cols: 1, a: x.a }
                } else {
                    return Err(ERR_REF);
                }
            }
        };
        Ok((x, y.a, down))
    }

    /// MMULT, MINVERSE, TRANSPOSE, LINEST and TREND (#N/A kept as NaN where a cell has none).
    fn matrix_call(&mut self, s: usize, name: &str, args: &[Expr]) -> Result<Mat, &'static str> {
        let n = args.len();
        match name {
            "MMULT" if n == 2 => {
                let (a, b) = (self.matrix(s, &args[0])?, self.matrix(s, &args[1])?);
                a.mul(&b).ok_or(ERR_VALUE)
            }
            "MINVERSE" if n == 1 => {
                let a = self.matrix(s, &args[0])?;
                if a.rows != a.cols {
                    return Err(ERR_VALUE);
                }
                linalg::inverse(&a).ok_or(ERR_NUM)
            }
            "TRANSPOSE" if n == 1 => Ok(self.matrix(s, &args[0])?.transpose()),
            "LINEST" if (1..=4).contains(&n) => {
                let (x, y, _) = self.fit_data(s, args)?;
                let konst = match args.get(2) {
                    Some(e) => truthy(self.eval(s, e))?,
                    None => true,
                };
                let stats = match args.get(3) {
                    Some(e) => truthy(self.eval(s, e))?,
                    None => false,
                };
                let f = linalg::fit(&x, &y, konst).ok_or(ERR_NUM)?;
                // The coefficients last x first, then the intercept (as Excel lays them out).
                let k = f.coef.len();
                let mut row: Vec<f64> = f.coef.iter().rev().copied().collect();
                row.push(f.intercept);
                if !stats {
                    return Ok(Mat { rows: 1, cols: k + 1, a: row });
                }
                let mut m = Mat::zeros(5, k + 1);
                m.a.iter_mut().for_each(|v| *v = f64::NAN);
                m.a[..k + 1].copy_from_slice(&row);
                for (j, se) in f.se.iter().rev().enumerate() {
                    m.set(1, j, *se);
                }
                m.set(1, k, if konst { f.se_intercept } else { f64::NAN });
                for (r, (a, b)) in [(f.r2, f.se_y), (f.f, f.df), (f.ss_reg, f.ss_resid)].into_iter().enumerate() {
                    m.set(r + 2, 0, a);
                    m.set(r + 2, 1, b);
                }
                Ok(m)
            }
            "TREND" if (1..=4).contains(&n) => {
                let (x, y, down) = self.fit_data(s, args)?;
                let konst = match args.get(3) {
                    Some(e) => truthy(self.eval(s, e))?,
                    None => true,
                };
                let f = linalg::fit(&x, &y, konst).ok_or(ERR_NUM)?;
                let k = f.coef.len();
                let new = match args.get(2) {
                    Some(e) => {
                        let m = self.matrix(s, e)?;
                        // A point to a row (or a column, beside a row of y's).
                        if k == 1 {
                            Mat { rows: m.a.len(), cols: 1, a: m.a }
                        } else if m.cols == k {
                            m
                        } else if m.rows == k {
                            m.transpose()
                        } else {
                            return Err(ERR_REF);
                        }
                    }
                    None => x,
                };
                let out: Vec<f64> = (0..new.rows).map(|i| f.intercept + (0..k).map(|j| f.coef[j] * new.at(i, j)).sum::<f64>()).collect();
                let len = out.len();
                Ok(if down { Mat { rows: len, cols: 1, a: out } } else { Mat { rows: 1, cols: len, a: out } })
            }
            _ => Err(ERR_VALUE),
        }
    }

    /// The pairs of numbers two ranges of the same size hold at the same places (where
    /// either has a blank or a word, the pair is left out), for SLOPE and friends.
    fn pairs(&mut self, s: usize, ys: &Expr, xs: &Expr) -> Result<(Vec<f64>, Vec<f64>), &'static str> {
        let (y, _) = self.line(s, ys)?;
        let (x, _) = self.line(s, xs)?;
        let count = |e: &Expr| raw_size(e).0 as u64 * raw_size(e).1 as u64;
        if count(ys) != count(xs) {
            return Err(ERR_NA);
        }
        let (mut px, mut py) = (Vec::new(), Vec::new());
        for (a, b) in x.into_iter().zip(y) {
            match (a, b) {
                (Value::Err(e), _) | (_, Value::Err(e)) => return Err(e),
                (Value::Num(a), Value::Num(b)) => {
                    px.push(a);
                    py.push(b);
                }
                _ => {}
            }
        }
        Ok((px, py))
    }

    fn nums(&mut self, s: usize, args: &[Expr]) -> Result<Vec<f64>, &'static str> {
        let mut out = Vec::new();
        for a in args {
            match self.arg(s, a) {
                Arg::One(Value::Err(e)) => return Err(e),
                Arg::One(v) => out.push(v.as_num()?),
                Arg::Many(vs) => {
                    for v in vs {
                        match v {
                            Value::Num(n) => out.push(n),
                            Value::Err(e) => return Err(e),
                            _ => {} // text and blanks in ranges are skipped, like Excel
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    fn eval(&mut self, s: usize, e: &Expr) -> Value {
        match e {
            Expr::Num(n) => Value::Num(*n),
            Expr::Str(t) => Value::Text(t.clone()),
            Expr::Bool(b) => Value::Bool(*b),
            Expr::Ref(name, r, c) => match self.sheet_index(s, name) {
                Some(si) => match self.cell(si, *r, *c) {
                    Value::Empty => Value::Num(0.0),
                    v => v,
                },
                None => Value::Err(ERR_REF),
            },
            Expr::Range(..) => Value::Err(ERR_VALUE),
            Expr::Neg(x) => num1(self.eval(s, x), |n| -n),
            Expr::Pct(x) => num1(self.eval(s, x), |n| n / 100.0),
            Expr::Bin(op, a, b) => {
                let (va, vb) = (self.eval(s, a), self.eval(s, b));
                binary(op, va, vb)
            }
            Expr::Call(name, args) => self.call(s, name, args),
        }
    }

    fn call(&mut self, s: usize, name: &str, args: &[Expr]) -> Value {
        let n = args.len();
        let want = |lo: usize, hi: usize| n >= lo && n <= hi;
        let r: Result<Value, &'static str> = (|| match name {
            "SUM" => Ok(Value::Num(self.nums(s, args)?.iter().sum())),
            "PRODUCT" => Ok(Value::Num(self.nums(s, args)?.iter().product())),
            "AVERAGE" => {
                let v = self.nums(s, args)?;
                if v.is_empty() {
                    return Err(ERR_DIV);
                }
                Ok(Value::Num(v.iter().sum::<f64>() / v.len() as f64))
            }
            "MIN" => Ok(Value::Num(self.nums(s, args)?.into_iter().reduce(f64::min).unwrap_or(0.0))),
            "MAX" => Ok(Value::Num(self.nums(s, args)?.into_iter().reduce(f64::max).unwrap_or(0.0))),
            "COUNT" | "COUNTA" => {
                let mut count = 0;
                for a in args {
                    let vals = match self.arg(s, a) {
                        Arg::One(v) => Vec::from([v]),
                        Arg::Many(v) => v,
                    };
                    count += vals.iter().filter(|v| if name == "COUNT" { matches!(v, Value::Num(_)) } else { !matches!(v, Value::Empty) }).count();
                }
                Ok(Value::Num(count as f64))
            }
            "IF" if want(2, 3) => {
                let cond = truthy(self.eval(s, &args[0]))?;
                if cond {
                    Ok(self.eval(s, &args[1]))
                } else if n == 3 {
                    Ok(self.eval(s, &args[2]))
                } else {
                    Ok(Value::Bool(false))
                }
            }
            "IFERROR" if n == 2 => match self.eval(s, &args[0]) {
                Value::Err(_) => Ok(self.eval(s, &args[1])),
                v => Ok(v),
            },
            "ROUND" | "ROUNDUP" | "ROUNDDOWN" if n == 2 => {
                let x = self.eval(s, &args[0]).as_num()?;
                let d = libm::trunc(self.eval(s, &args[1]).as_num()?);
                let m = libm::pow(10.0, d);
                let y = x * m;
                let y = match name {
                    "ROUND" => libm::round(y),
                    "ROUNDUP" => {
                        if y >= 0.0 {
                            libm::ceil(y - 1e-9)
                        } else {
                            libm::floor(y + 1e-9)
                        }
                    }
                    _ => libm::trunc(y),
                };
                Ok(Value::Num(y / m))
            }
            "INT" if n == 1 => Ok(Value::Num(libm::floor(self.eval(s, &args[0]).as_num()?))),
            "ABS" if n == 1 => Ok(Value::Num(libm::fabs(self.eval(s, &args[0]).as_num()?))),
            "SQRT" if n == 1 => {
                let x = self.eval(s, &args[0]).as_num()?;
                if x < 0.0 {
                    return Err(ERR_NUM);
                }
                Ok(Value::Num(libm::sqrt(x)))
            }
            "POWER" if n == 2 => Ok(binary("^", self.eval(s, &args[0]), self.eval(s, &args[1]))),
            "MOD" if n == 2 => {
                let a = self.eval(s, &args[0]).as_num()?;
                let b = self.eval(s, &args[1]).as_num()?;
                if b == 0.0 {
                    return Err(ERR_DIV);
                }
                Ok(Value::Num(a - b * libm::floor(a / b)))
            }
            "AND" | "OR" => {
                let mut acc = name == "AND";
                for a in args {
                    let vals = match self.arg(s, a) {
                        Arg::One(v) => Vec::from([v]),
                        Arg::Many(v) => v,
                    };
                    for v in vals {
                        if matches!(v, Value::Empty | Value::Text(_)) {
                            continue;
                        }
                        let t = truthy(v)?;
                        acc = if name == "AND" { acc && t } else { acc || t };
                    }
                }
                Ok(Value::Bool(acc))
            }
            "NOT" if n == 1 => Ok(Value::Bool(!truthy(self.eval(s, &args[0]))?)),
            "CONCATENATE" | "CONCAT" => {
                let mut out = String::new();
                for a in args {
                    match self.arg(s, a) {
                        Arg::One(Value::Err(e)) => return Err(e),
                        Arg::One(v) => out += &v.as_text(),
                        Arg::Many(vs) => vs.iter().for_each(|v| out += &v.as_text()),
                    }
                }
                Ok(Value::Text(out))
            }
            "LEN" if n == 1 => Ok(Value::Num(text(self.eval(s, &args[0]))?.chars().count() as f64)),
            "UPPER" if n == 1 => Ok(Value::Text(text(self.eval(s, &args[0]))?.to_uppercase())),
            "LOWER" if n == 1 => Ok(Value::Text(text(self.eval(s, &args[0]))?.to_lowercase())),
            "TRIM" if n == 1 => {
                let t = text(self.eval(s, &args[0]))?;
                Ok(Value::Text(t.split_whitespace().collect::<Vec<_>>().join(" ")))
            }
            "LEFT" | "RIGHT" if want(1, 2) => {
                let t = text(self.eval(s, &args[0]))?;
                let k = if n == 2 { self.eval(s, &args[1]).as_num()? } else { 1.0 };
                if k < 0.0 {
                    return Err(ERR_VALUE);
                }
                let k = k as usize;
                let chars: Vec<char> = t.chars().collect();
                let part: String = if name == "LEFT" { chars.iter().take(k).collect() } else { chars[chars.len().saturating_sub(k)..].iter().collect() };
                Ok(Value::Text(part))
            }
            "MID" if n == 3 => {
                let t = text(self.eval(s, &args[0]))?;
                let st = self.eval(s, &args[1]).as_num()?;
                let k = self.eval(s, &args[2]).as_num()?;
                if st < 1.0 || k < 0.0 {
                    return Err(ERR_VALUE);
                }
                Ok(Value::Text(t.chars().skip(st as usize - 1).take(k as usize).collect()))
            }
            "TODAY" | "NOW" if n == 0 => Ok(Value::Num(today_serial())),
            "SUMIF" | "COUNTIF" if want(2, 3) => {
                let (Expr::Range(rn, (r0, c0), _), crit) = (&args[0], self.eval(s, &args[1])) else { return Err(ERR_VALUE) };
                let si = self.sheet_index(s, rn).ok_or(ERR_REF)?;
                let (_, _, _, r1, c1) = self.rect(s, &args[0])?;
                let (mut sum, mut count) = (0.0, 0.0);
                for r in *r0..=r1 {
                    for c in *c0..=c1 {
                        if r - r0 > 100_000 {
                            break;
                        }
                        let v = self.cell(si, r, c);
                        if matches!(v, Value::Empty) || !criterion(&v, &crit) {
                            continue;
                        }
                        count += 1.0;
                        if name == "SUMIF" {
                            let target = match args.get(2) {
                                Some(Expr::Range(sn, (sr, sc), _)) => {
                                    let ssi = self.sheet_index(s, sn).ok_or(ERR_REF)?;
                                    self.cell(ssi, sr + (r - r0), sc + (c - c0))
                                }
                                Some(_) => return Err(ERR_VALUE),
                                None => v,
                            };
                            if let Value::Num(x) = target {
                                sum += x;
                            }
                        }
                    }
                }
                Ok(Value::Num(if name == "SUMIF" { sum } else { count }))
            }
            _ => match self.more(s, name, args).or_else(|| self.extra(s, name, args)) {
                Some(r) => r,
                None if KNOWN.contains(&name) || more::KNOWN_MORE.contains(&name) => Err(ERR_VALUE), // wrong number of arguments
                None => Err(ERR_NAME),
            },
        })();
        r.unwrap_or_else(Value::Err)
    }
}

// ---- more functions: looking things up, dates, text, statistics, loans -------------------

/// Marks a name `more` doesn't know.
const NOT_MINE: &str = "\0";

/// Where `key` is in a row or column of values. `mode` 0: the first that's the same; 1: the
/// last that isn't greater (the values going up); -1: the last that isn't less (going down).
fn find_in(keys: &[Value], key: &Value, mode: i8) -> Option<usize> {
    use core::cmp::Ordering::*;
    let class = |v: &Value| match v {
        Value::Num(_) => 0,
        Value::Text(_) => 1,
        Value::Bool(_) => 2,
        _ => 3,
    };
    let kc = class(key);
    if mode == 0 {
        return keys.iter().position(|v| class(v) == kc && cmp(v, key) == Equal);
    }
    let mut best = None;
    for (i, v) in keys.iter().enumerate() {
        if class(v) != kc {
            continue;
        }
        let o = cmp(v, key);
        if (mode > 0 && o != Greater) || (mode < 0 && o != Less) {
            best = Some(i);
        } else {
            break;
        }
    }
    best
}

/// A range's size as written (A:A is a million rows), or 1 by 1 for anything else.
fn raw_size(e: &Expr) -> (u32, u32) {
    match e {
        Expr::Range(_, (r0, c0), (r1, c1)) => (r1 - r0 + 1, c1 - c0 + 1),
        _ => (1, 1),
    }
}

/// What a formula shows for a cell it fetched: an empty one counts as 0.
fn filled(v: Value) -> Value {
    match v {
        Value::Empty => Value::Num(0.0),
        v => v,
    }
}

fn finite(x: f64) -> Result<Value, &'static str> {
    if x.is_nan() || x.is_infinite() {
        Err(ERR_NUM)
    } else {
        Ok(Value::Num(x))
    }
}

/// A number from 0 up to (not including) 1, different each time (the system's generator).
fn rand() -> f64 {
    crate::math::rand::unit()
}

/// The year and month a count of months since year 0 falls in.
fn month_of(months: i64) -> (i64, i64) {
    (months.div_euclid(12), months.rem_euclid(12) + 1)
}

impl<'a> Eval<'a> {
    /// A range (or one cell) as a rectangle of its sheet: (sheet, first row, first column,
    /// last row, last column), cut down to the part of the sheet that's in use.
    fn rect(&mut self, s: usize, e: &Expr) -> Result<(usize, u32, u32, u32, u32), &'static str> {
        match e {
            Expr::Range(name, (r0, c0), (r1, c1)) => {
                let si = self.sheet_index(s, name).ok_or(ERR_REF)?;
                let (er, ec) = match self.extents.get(&si) {
                    Some(x) => *x,
                    None => {
                        let x = self.wb.sheets[si].extent().unwrap_or((0, 0));
                        self.extents.insert(si, x);
                        x
                    }
                };
                Ok((si, *r0, *c0, (*r1).min(er.max(*r0)), (*c1).min(ec.max(*c0))))
            }
            Expr::Ref(name, r, c) => Ok((self.sheet_index(s, name).ok_or(ERR_REF)?, *r, *c, *r, *c)),
            _ => Err(ERR_VALUE),
        }
    }

    /// The values along a range that is one row or one column; true if it's a column.
    fn line(&mut self, s: usize, e: &Expr) -> Result<(Vec<Value>, bool), &'static str> {
        let (si, r0, c0, r1, c1) = self.rect(s, e)?;
        if r1 > r0 && c1 > c0 {
            return Err(ERR_NA);
        }
        if c1 > c0 {
            Ok(((c0..=c1).map(|c| self.cell(si, r0, c)).collect(), false))
        } else {
            Ok(((r0..=r1).map(|r| self.cell(si, r, c0)).collect(), true))
        }
    }

    /// An argument as it is: an empty cell stays empty (for ISBLANK and friends).
    fn raw(&mut self, s: usize, e: &Expr) -> Value {
        match e {
            Expr::Ref(name, r, c) => match self.sheet_index(s, name) {
                Some(si) => self.cell(si, *r, *c),
                None => Value::Err(ERR_REF),
            },
            other => self.eval(s, other),
        }
    }

    fn num(&mut self, s: usize, e: &Expr) -> Result<f64, &'static str> {
        self.eval(s, e).as_num()
    }

    /// A number, or `default` when the argument was left out.
    fn opt(&mut self, s: usize, args: &[Expr], i: usize, default: f64) -> Result<f64, &'static str> {
        match args.get(i) {
            Some(e) => self.num(s, e),
            None => Ok(default),
        }
    }

    fn txt(&mut self, s: usize, e: &Expr) -> Result<String, &'static str> {
        text(self.eval(s, e))
    }

    /// A date: a number, or text such as "3/9/1984".
    fn date(&mut self, s: usize, e: &Expr) -> Result<f64, &'static str> {
        match self.eval(s, e) {
            Value::Text(t) => super::sheet::parse_date(&t).or_else(|| super::sheet::parse_number(&t).map(|(n, _)| n)).ok_or(ERR_VALUE),
            v => v.as_num(),
        }
    }

    /// The cells of `target` (or of the first range) whose partners in every (range,
    /// criterion) pair pass: what SUMIFS, COUNTIFS and the like work on.
    fn ifs(&mut self, s: usize, target: Option<&Expr>, pairs: &[Expr]) -> Result<Vec<Value>, &'static str> {
        if pairs.is_empty() || pairs.len() % 2 != 0 {
            return Err(ERR_VALUE);
        }
        let (_, r0, c0, r1, c1) = self.rect(s, &pairs[0])?;
        let mut tests = Vec::new();
        for p in pairs.chunks(2) {
            let (si, pr, pc, _, _) = self.rect(s, &p[0])?;
            match self.eval(s, &p[1]) {
                Value::Err(e) => return Err(e),
                crit => tests.push((si, pr, pc, crit)),
            }
        }
        let (ti, tr, tc) = match target {
            Some(t) => {
                let (si, r, c, _, _) = self.rect(s, t)?;
                (si, r, c)
            }
            None => (tests[0].0, tests[0].1, tests[0].2),
        };
        let mut out = Vec::new();
        for dr in 0..=r1 - r0 {
            for dc in 0..=c1 - c0 {
                let mut pass = true;
                for (si, pr, pc, crit) in &tests {
                    let v = self.cell(*si, pr + dr, pc + dc);
                    if matches!(v, Value::Empty) || !criterion(&v, crit) {
                        pass = false;
                        break;
                    }
                }
                if pass {
                    out.push(self.cell(ti, tr + dr, tc + dc));
                }
            }
        }
        Ok(out)
    }

    /// The functions beyond the first set; None for a name that isn't one of them (or has
    /// the wrong number of arguments).
    fn more(&mut self, s: usize, name: &str, args: &[Expr]) -> Option<Result<Value, &'static str>> {
        let n = args.len();
        let want = |lo: usize, hi: usize| n >= lo && n <= hi;
        let only_nums = |vals: Vec<Value>| -> Vec<f64> {
            vals.into_iter()
                .filter_map(|v| match v {
                    Value::Num(x) => Some(x),
                    _ => None,
                })
                .collect()
        };
        let r = (|| -> Result<Value, &'static str> {
            match name {
                // ---- looking things up ----
                "VLOOKUP" | "HLOOKUP" if want(3, 4) => {
                    let key = self.eval(s, &args[0]);
                    if let Value::Err(e) = key {
                        return Err(e);
                    }
                    let (si, r0, c0, r1, c1) = self.rect(s, &args[1])?;
                    let k = self.num(s, &args[2])? as i64;
                    let nearest = match args.get(3) {
                        Some(a) => truthy(self.eval(s, a))?,
                        None => true,
                    };
                    let down = name == "VLOOKUP";
                    let (rows, cols) = raw_size(&args[1]);
                    if k < 1 {
                        return Err(ERR_VALUE);
                    }
                    if k as u64 > (if down { cols } else { rows }) as u64 {
                        return Err(ERR_REF);
                    }
                    let k = k as u32 - 1;
                    let keys: Vec<Value> = if down { (r0..=r1).map(|r| self.cell(si, r, c0)).collect() } else { (c0..=c1).map(|c| self.cell(si, r0, c)).collect() };
                    let i = find_in(&keys, &key, nearest as i8).ok_or(ERR_NA)? as u32;
                    Ok(filled(if down { self.cell(si, r0 + i, c0 + k) } else { self.cell(si, r0 + k, c0 + i) }))
                }
                "XLOOKUP" if want(3, 4) => {
                    let key = self.eval(s, &args[0]);
                    if let Value::Err(e) = key {
                        return Err(e);
                    }
                    let (keys, down) = self.line(s, &args[1])?;
                    let (ti, tr, tc, _, _) = self.rect(s, &args[2])?;
                    match (find_in(&keys, &key, 0), args.get(3)) {
                        (Some(i), _) => Ok(filled(if down { self.cell(ti, tr + i as u32, tc) } else { self.cell(ti, tr, tc + i as u32) })),
                        (None, Some(e)) => Ok(self.eval(s, e)),
                        (None, None) => Err(ERR_NA),
                    }
                }
                "MATCH" if want(2, 3) => {
                    let key = self.eval(s, &args[0]);
                    if let Value::Err(e) = key {
                        return Err(e);
                    }
                    let (keys, _) = self.line(s, &args[1])?;
                    let m = self.opt(s, args, 2, 1.0)?;
                    let mode = if m > 0.0 { 1 } else if m < 0.0 { -1 } else { 0 };
                    Ok(Value::Num(find_in(&keys, &key, mode).ok_or(ERR_NA)? as f64 + 1.0))
                }
                "INDEX" if want(2, 3) && matches!(&args[0], Expr::Call(f, _) if MATRIX_FNS.contains(&f.as_str())) => {
                    let m = self.matrix(s, &args[0])?;
                    let a = self.num(s, &args[1])? as i64;
                    let (r, c) = match args.get(2) {
                        Some(e) => (a, self.num(s, e)? as i64),
                        None if m.rows == 1 => (1, a),
                        None => (a, 1),
                    };
                    if r < 1 || c < 1 || r > m.rows as i64 || c > m.cols as i64 {
                        return Err(ERR_REF);
                    }
                    let v = m.at(r as usize - 1, c as usize - 1);
                    if v.is_nan() { Err(ERR_NA) } else { finite(v) }
                }
                "INDEX" if want(2, 3) => {
                    let (si, r0, c0, _, _) = self.rect(s, &args[0])?;
                    let (rows, cols) = raw_size(&args[0]);
                    let a = self.num(s, &args[1])? as i64;
                    let (r, c) = match args.get(2) {
                        Some(e) => (a, self.num(s, e)? as i64),
                        None if rows == 1 => (1, a),
                        None => (a, 1),
                    };
                    if r < 1 || c < 1 || r > rows as i64 || c > cols as i64 {
                        return Err(ERR_REF);
                    }
                    Ok(filled(self.cell(si, r0 + r as u32 - 1, c0 + c as u32 - 1)))
                }
                "CHOOSE" if n >= 2 => {
                    let i = self.num(s, &args[0])? as i64;
                    if i < 1 || i as usize >= n {
                        return Err(ERR_VALUE);
                    }
                    Ok(self.eval(s, &args[i as usize]))
                }
                // ---- dates ----
                "YEAR" | "MONTH" | "DAY" if n == 1 => {
                    let (y, m, d) = date_parts(self.date(s, &args[0])?);
                    Ok(Value::Num(match name {
                        "YEAR" => y,
                        "MONTH" => m,
                        _ => d,
                    } as f64))
                }
                "WEEKDAY" if want(1, 2) => {
                    let w = weekday(self.date(s, &args[0])?) as f64;
                    Ok(Value::Num(match self.opt(s, args, 1, 1.0)? as i64 {
                        2 => (w + 6.0) % 7.0 + 1.0,
                        3 => (w + 6.0) % 7.0,
                        _ => w + 1.0,
                    }))
                }
                "DATE" if n == 3 => {
                    let (y, m, d) = (libm::floor(self.num(s, &args[0])?) as i64, libm::floor(self.num(s, &args[1])?) as i64, libm::floor(self.num(s, &args[2])?));
                    if !(0..=9999).contains(&y) {
                        return Err(ERR_NUM);
                    }
                    let (y, m) = month_of(y * 12 + m - 1);
                    Ok(Value::Num(date_serial(y, m, 1) + d - 1.0))
                }
                "DAYS" if n == 2 => Ok(Value::Num(libm::floor(self.date(s, &args[0])?) - libm::floor(self.date(s, &args[1])?))),
                "EDATE" | "EOMONTH" if n == 2 => {
                    let (y, m, d) = date_parts(self.date(s, &args[0])?);
                    let months = y * 12 + m - 1 + libm::trunc(self.num(s, &args[1])?) as i64;
                    let (y1, m1) = month_of(months);
                    let (y2, m2) = month_of(months + 1);
                    let last = date_serial(y2, m2, 1) - 1.0;
                    Ok(Value::Num(if name == "EOMONTH" { last } else { (date_serial(y1, m1, 1) + (d - 1) as f64).min(last) }))
                }
                "DATEDIF" if n == 3 => {
                    let (a, b) = (libm::floor(self.date(s, &args[0])?), libm::floor(self.date(s, &args[1])?));
                    if b < a {
                        return Err(ERR_NUM);
                    }
                    let ((y1, m1, d1), (y2, m2, d2)) = (date_parts(a), date_parts(b));
                    let months = (y2 - y1) * 12 + (m2 - m1) - (d2 < d1) as i64;
                    Ok(Value::Num(match self.txt(s, &args[2])?.to_ascii_uppercase().as_str() {
                        "Y" => (months / 12) as f64,
                        "M" => months as f64,
                        "D" => b - a,
                        "YM" => (months % 12) as f64,
                        "MD" if d2 >= d1 => (d2 - d1) as f64,
                        "MD" => {
                            let (py, pm) = month_of(y2 * 12 + m2 - 2);
                            b - (date_serial(py, pm, 1) + (d1 - 1) as f64)
                        }
                        _ => return Err(ERR_NUM),
                    }))
                }
                "HOUR" | "MINUTE" | "SECOND" if n == 1 => {
                    let x = self.date(s, &args[0])?;
                    let secs = libm::round((x - libm::floor(x)) * 86400.0) as i64 % 86400;
                    Ok(Value::Num(match name {
                        "HOUR" => secs / 3600,
                        "MINUTE" => secs / 60 % 60,
                        _ => secs % 60,
                    } as f64))
                }
                // ---- text ----
                "TEXT" if n == 2 => {
                    let v = self.eval(s, &args[0]);
                    let code = self.txt(s, &args[1])?;
                    match v {
                        Value::Err(e) => Err(e),
                        Value::Num(x) => Ok(Value::Text(NumFmt::Custom(code).show(x))),
                        v => Ok(Value::Text(v.as_text())),
                    }
                }
                "FIND" | "SEARCH" if want(2, 3) => {
                    let (mut what, mut within) = (self.txt(s, &args[0])?, self.txt(s, &args[1])?);
                    if name == "SEARCH" {
                        what = what.to_lowercase();
                        within = within.to_lowercase();
                    }
                    let (what, within): (Vec<char>, Vec<char>) = (what.chars().collect(), within.chars().collect());
                    let from = self.opt(s, args, 2, 1.0)? as i64;
                    if from < 1 {
                        return Err(ERR_VALUE);
                    }
                    let at = (from as usize - 1..=within.len().saturating_sub(what.len())).find(|&p| within[p..].starts_with(&what));
                    Ok(Value::Num(at.ok_or(ERR_VALUE)? as f64 + 1.0))
                }
                "SUBSTITUTE" if want(3, 4) => {
                    let (t, old, new) = (self.txt(s, &args[0])?, self.txt(s, &args[1])?, self.txt(s, &args[2])?);
                    if old.is_empty() {
                        return Ok(Value::Text(t));
                    }
                    Ok(Value::Text(match args.get(3) {
                        None => t.replace(&old, &new),
                        Some(e) => {
                            let k = self.num(s, e)? as i64;
                            if k < 1 {
                                return Err(ERR_VALUE);
                            }
                            match t.match_indices(&old).nth(k as usize - 1) {
                                Some((at, _)) => alloc::format!("{}{}{}", &t[..at], new, &t[at + old.len()..]),
                                None => t,
                            }
                        }
                    }))
                }
                "REPLACE" if n == 4 => {
                    let t: Vec<char> = self.txt(s, &args[0])?.chars().collect();
                    let (from, len) = (self.num(s, &args[1])? as i64, self.num(s, &args[2])? as i64);
                    let new = self.txt(s, &args[3])?;
                    if from < 1 || len < 0 {
                        return Err(ERR_VALUE);
                    }
                    let a = (from as usize - 1).min(t.len());
                    let b = (a + len as usize).min(t.len());
                    Ok(Value::Text(t[..a].iter().collect::<String>() + &new + &t[b..].iter().collect::<String>()))
                }
                "VALUE" if n == 1 => Ok(Value::Num(self.date(s, &args[0])?)),
                "PROPER" if n == 1 => {
                    let mut out = String::new();
                    let mut start = true;
                    for ch in self.txt(s, &args[0])?.chars() {
                        if start {
                            out.extend(ch.to_uppercase());
                        } else {
                            out.extend(ch.to_lowercase());
                        }
                        start = !ch.is_alphabetic();
                    }
                    Ok(Value::Text(out))
                }
                "REPT" if n == 2 => {
                    let t = self.txt(s, &args[0])?;
                    let k = self.num(s, &args[1])?;
                    if k < 0.0 || k * t.len() as f64 > 32767.0 {
                        return Err(ERR_VALUE);
                    }
                    Ok(Value::Text(t.repeat(k as usize)))
                }
                "EXACT" if n == 2 => Ok(Value::Bool(self.txt(s, &args[0])? == self.txt(s, &args[1])?)),
                "TEXTJOIN" if n >= 3 => {
                    let between = self.txt(s, &args[0])?;
                    let skip = truthy(self.eval(s, &args[1]))?;
                    let mut parts = Vec::new();
                    for a in &args[2..] {
                        let vals = match self.arg(s, a) {
                            Arg::One(v) => Vec::from([v]),
                            Arg::Many(vs) => vs,
                        };
                        for v in vals {
                            let t = text(v)?;
                            if !(skip && t.is_empty()) {
                                parts.push(t);
                            }
                        }
                    }
                    Ok(Value::Text(parts.join(&between)))
                }
                // ---- statistics ----
                "MEDIAN" if n >= 1 => {
                    let mut v = self.nums(s, args)?;
                    if v.is_empty() {
                        return Err(ERR_NUM);
                    }
                    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
                    let m = v.len() / 2;
                    Ok(Value::Num(if v.len() % 2 == 1 { v[m] } else { (v[m - 1] + v[m]) / 2.0 }))
                }
                "LARGE" | "SMALL" if n == 2 => {
                    let mut v = self.nums(s, &args[..1])?;
                    let k = self.num(s, &args[1])? as i64;
                    if k < 1 || k as usize > v.len() {
                        return Err(ERR_NUM);
                    }
                    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
                    Ok(Value::Num(if name == "LARGE" { v[v.len() - k as usize] } else { v[k as usize - 1] }))
                }
                "RANK" | "RANK.EQ" if want(2, 3) => {
                    let x = self.num(s, &args[0])?;
                    let v = self.nums(s, &args[1..2])?;
                    let up = self.opt(s, args, 2, 0.0)? != 0.0;
                    if !v.contains(&x) {
                        return Err(ERR_NA);
                    }
                    Ok(Value::Num(v.iter().filter(|&&y| if up { y < x } else { y > x }).count() as f64 + 1.0))
                }
                "STDEV" | "STDEV.S" | "STDEV.P" | "STDEVP" | "VAR" | "VAR.S" | "VAR.P" | "VARP" if n >= 1 => {
                    let v = self.nums(s, args)?;
                    let all = name.ends_with('P');
                    let over = v.len() as f64 - if all { 0.0 } else { 1.0 };
                    if over < 1.0 {
                        return Err(ERR_DIV);
                    }
                    let mean = v.iter().sum::<f64>() / v.len() as f64;
                    let var = v.iter().map(|x| (x - mean) * (x - mean)).sum::<f64>() / over;
                    Ok(Value::Num(if name.starts_with("STDEV") { libm::sqrt(var) } else { var }))
                }
                "COUNTBLANK" if n == 1 => {
                    let (si, r0, c0, r1, c1) = self.rect(s, &args[0])?;
                    let (rows, cols) = raw_size(&args[0]);
                    let mut used = 0u64;
                    for r in r0..=r1 {
                        for c in c0..=c1 {
                            used += match self.cell(si, r, c) {
                                Value::Empty => 0,
                                Value::Text(t) if t.is_empty() => 0,
                                _ => 1,
                            };
                        }
                    }
                    Ok(Value::Num((rows as u64 * cols as u64 - used) as f64))
                }
                "AVERAGEIF" if want(2, 3) => {
                    let v = only_nums(self.ifs(s, args.get(2), &args[..2])?);
                    if v.is_empty() {
                        return Err(ERR_DIV);
                    }
                    Ok(Value::Num(v.iter().sum::<f64>() / v.len() as f64))
                }
                "COUNTIFS" if n >= 2 && n % 2 == 0 => Ok(Value::Num(self.ifs(s, None, args)?.len() as f64)),
                "SUMIFS" | "AVERAGEIFS" | "MAXIFS" | "MINIFS" if n >= 3 && n % 2 == 1 => {
                    let v = only_nums(self.ifs(s, Some(&args[0]), &args[1..])?);
                    Ok(Value::Num(match name {
                        "SUMIFS" => v.iter().sum(),
                        "AVERAGEIFS" if v.is_empty() => return Err(ERR_DIV),
                        "AVERAGEIFS" => v.iter().sum::<f64>() / v.len() as f64,
                        "MAXIFS" => v.into_iter().reduce(f64::max).unwrap_or(0.0),
                        _ => v.into_iter().reduce(f64::min).unwrap_or(0.0),
                    }))
                }
                "SUMPRODUCT" if n >= 1 => {
                    let size = raw_size(&args[0]);
                    let mut rects = Vec::new();
                    for a in args {
                        if raw_size(a) != size {
                            return Err(ERR_VALUE);
                        }
                        rects.push(self.rect(s, a)?);
                    }
                    let (_, r0, c0, r1, c1) = rects[0];
                    let mut sum = 0.0;
                    for dr in 0..=r1 - r0 {
                        for dc in 0..=c1 - c0 {
                            let mut p = 1.0;
                            for &(si, rr, cc, _, _) in &rects {
                                match self.cell(si, rr + dr, cc + dc) {
                                    Value::Num(x) => p *= x,
                                    Value::Err(e) => return Err(e),
                                    _ => p = 0.0,
                                }
                            }
                            sum += p;
                        }
                    }
                    Ok(Value::Num(sum))
                }
                // ---- trend lines and matrices (math::linalg) ----
                "SLOPE" | "INTERCEPT" | "RSQ" | "CORREL" | "PEARSON" | "STEYX" if n == 2 => {
                    // (CORREL and PEARSON take either order; the others y's first.)
                    let (x, y) = self.pairs(s, &args[0], &args[1])?;
                    let (slope, intercept, r) = linalg::line(&x, &y).ok_or(ERR_DIV)?;
                    match name {
                        "SLOPE" => finite(slope),
                        "INTERCEPT" => finite(intercept),
                        "RSQ" => finite(r * r),
                        "STEYX" if x.len() < 3 => Err(ERR_DIV),
                        "STEYX" => {
                            let ss: f64 = x.iter().zip(&y).map(|(x, y)| (y - intercept - slope * x) * (y - intercept - slope * x)).sum();
                            finite(libm::sqrt(ss / (x.len() - 2) as f64))
                        }
                        _ => finite(r),
                    }
                }
                "FORECAST" | "FORECAST.LINEAR" if n == 3 => {
                    let at = self.num(s, &args[0])?;
                    let (x, y) = self.pairs(s, &args[1], &args[2])?;
                    let (slope, intercept, _) = linalg::line(&x, &y).ok_or(ERR_DIV)?;
                    finite(intercept + slope * at)
                }
                "MDETERM" if n == 1 => {
                    let m = self.matrix(s, &args[0])?;
                    finite(linalg::det(&m).ok_or(ERR_VALUE)?)
                }
                f if MATRIX_FNS.contains(&f) => {
                    let m = self.matrix_call(s, f, args)?;
                    match m.a.first() {
                        Some(v) if v.is_nan() => Err(ERR_NA),
                        Some(&v) => finite(v),
                        None => Err(ERR_VALUE),
                    }
                }
                // ---- sums ----
                "PI" if n == 0 => Ok(Value::Num(core::f64::consts::PI)),
                "RAND" if n == 0 => Ok(Value::Num(rand())),
                "RANDBETWEEN" if n == 2 => {
                    let (lo, hi) = (libm::ceil(self.num(s, &args[0])?), libm::floor(self.num(s, &args[1])?));
                    if hi < lo {
                        return Err(ERR_NUM);
                    }
                    // (Each whole number as likely: not a scaled fraction, which isn't quite.)
                    Ok(Value::Num(if hi - lo < 9.0e15 { (lo as i64 + crate::math::rand::below((hi - lo) as u64 + 1) as i64) as f64 } else { lo + libm::floor(rand() * (hi - lo + 1.0)) }))
                }
                "FLOOR" | "CEILING" if want(1, 2) => {
                    let x = self.num(s, &args[0])?;
                    let step = self.opt(s, args, 1, 1.0)?;
                    if step == 0.0 {
                        return Ok(Value::Num(0.0));
                    }
                    finite(if name == "FLOOR" { libm::floor(x / step) } else { libm::ceil(x / step) } * step)
                }
                "MROUND" if n == 2 => {
                    let (x, step) = (self.num(s, &args[0])?, self.num(s, &args[1])?);
                    if step == 0.0 {
                        return Ok(Value::Num(0.0));
                    }
                    finite(libm::round(x / step) * step)
                }
                "TRUNC" if want(1, 2) => {
                    let x = self.num(s, &args[0])?;
                    let p = libm::pow(10.0, libm::trunc(self.opt(s, args, 1, 0.0)?));
                    finite(libm::trunc(x * p) / p)
                }
                "SIGN" if n == 1 => {
                    let x = self.num(s, &args[0])?;
                    Ok(Value::Num(if x > 0.0 { 1.0 } else if x < 0.0 { -1.0 } else { 0.0 }))
                }
                "EXP" if n == 1 => finite(libm::exp(self.num(s, &args[0])?)),
                "LN" | "LOG10" if n == 1 => {
                    let x = self.num(s, &args[0])?;
                    if x <= 0.0 {
                        return Err(ERR_NUM);
                    }
                    finite(if name == "LN" { libm::log(x) } else { libm::log10(x) })
                }
                "LOG" if want(1, 2) => {
                    let (x, base) = (self.num(s, &args[0])?, self.opt(s, args, 1, 10.0)?);
                    if x <= 0.0 || base <= 0.0 || base == 1.0 {
                        return Err(ERR_NUM);
                    }
                    finite(libm::log(x) / libm::log(base))
                }
                "SIN" | "COS" | "TAN" | "RADIANS" | "DEGREES" if n == 1 => {
                    let x = self.num(s, &args[0])?;
                    finite(match name {
                        "SIN" => libm::sin(x),
                        "COS" => libm::cos(x),
                        "TAN" => libm::tan(x),
                        "RADIANS" => x * core::f64::consts::PI / 180.0,
                        _ => x * 180.0 / core::f64::consts::PI,
                    })
                }
                // ---- tests ----
                "IFS" if n >= 2 && n % 2 == 0 => {
                    for p in args.chunks(2) {
                        if truthy(self.eval(s, &p[0]))? {
                            return Ok(self.eval(s, &p[1]));
                        }
                    }
                    Err(ERR_NA)
                }
                "XOR" if n >= 1 => {
                    let mut odd = false;
                    for a in args {
                        let vals = match self.arg(s, a) {
                            Arg::One(v) => Vec::from([v]),
                            Arg::Many(vs) => vs.into_iter().filter(|v| !matches!(v, Value::Text(_))).collect(),
                        };
                        for v in vals {
                            odd ^= truthy(v)?;
                        }
                    }
                    Ok(Value::Bool(odd))
                }
                "SWITCH" if n >= 3 => {
                    let v = self.eval(s, &args[0]);
                    if let Value::Err(e) = v {
                        return Err(e);
                    }
                    for p in args[1..].chunks(2) {
                        if p.len() == 1 {
                            return Ok(self.eval(s, &p[0]));
                        }
                        if cmp(&v, &self.eval(s, &p[0])) == core::cmp::Ordering::Equal {
                            return Ok(self.eval(s, &p[1]));
                        }
                    }
                    Err(ERR_NA)
                }
                "ISBLANK" if n == 1 => Ok(Value::Bool(matches!(self.raw(s, &args[0]), Value::Empty))),
                "ISNUMBER" if n == 1 => Ok(Value::Bool(matches!(self.raw(s, &args[0]), Value::Num(_)))),
                "ISTEXT" if n == 1 => Ok(Value::Bool(matches!(self.raw(s, &args[0]), Value::Text(_)))),
                "ISERROR" | "ISERR" if n == 1 => Ok(Value::Bool(matches!(self.raw(s, &args[0]), Value::Err(_)))),
                "ISNA" if n == 1 => Ok(Value::Bool(self.raw(s, &args[0]) == Value::Err(ERR_NA))),
                "IFNA" if n == 2 => match self.eval(s, &args[0]) {
                    Value::Err(e) if e == ERR_NA => Ok(self.eval(s, &args[1])),
                    v => Ok(v),
                },
                "NA" if n == 0 => Err(ERR_NA),
                // ---- loans and savings ----
                "PMT" | "FV" | "PV" if want(3, 5) => {
                    let (rate, periods, x) = (self.num(s, &args[0])?, self.num(s, &args[1])?, self.num(s, &args[2])?);
                    let y = self.opt(s, args, 3, 0.0)?;
                    let at_start = self.opt(s, args, 4, 0.0)? != 0.0;
                    let grow = libm::pow(1.0 + rate, periods);
                    let early = if at_start { 1.0 + rate } else { 1.0 };
                    finite(match name {
                        // x: what's borrowed, y: what should be left at the end
                        "PMT" if rate == 0.0 => -(x + y) / periods,
                        "PMT" => -rate * (x * grow + y) / (early * (grow - 1.0)),
                        // x: each payment, y: what's there at the start
                        "FV" if rate == 0.0 => -(y + x * periods),
                        "FV" => -(y * grow + x * early * (grow - 1.0) / rate),
                        // x: each payment, y: what should be left at the end
                        _ if rate == 0.0 => -(y + x * periods),
                        _ => -(y + x * early * (grow - 1.0) / rate) / grow,
                    })
                }
                // ---- investments: the rate found backwards (math::solve) ----
                "NPV" if n >= 2 => {
                    let rate = self.num(s, &args[0])?;
                    let v = self.nums(s, &args[1..])?;
                    finite(v.iter().enumerate().map(|(i, x)| x / libm::pow(1.0 + rate, i as f64 + 1.0)).sum())
                }
                "IRR" if want(1, 2) => {
                    let v = self.nums(s, &args[..1])?;
                    let guess = self.opt(s, args, 1, 0.1)?;
                    if !(v.iter().any(|&x| x > 0.0) && v.iter().any(|&x| x < 0.0)) {
                        return Err(ERR_NUM);
                    }
                    let npv = |r: f64| if r <= -1.0 { f64::NAN } else { v.iter().enumerate().map(|(i, x)| x / libm::pow(1.0 + r, i as f64)).sum::<f64>() };
                    finite(solve::seek(&mut |r| npv(r), guess, 0.05, 1e-12, 60).ok_or(ERR_NUM)?)
                }
                "XNPV" | "XIRR" if (name == "XNPV" && n == 3) || (name == "XIRR" && want(2, 3)) => {
                    let (vi, di) = if name == "XNPV" { (1, 2) } else { (0, 1) };
                    let v = self.nums(s, &args[vi..vi + 1])?;
                    let d = self.nums(s, &args[di..di + 1])?;
                    if v.len() != d.len() || v.is_empty() {
                        return Err(ERR_NUM);
                    }
                    let xnpv = |r: f64| if r <= -1.0 { f64::NAN } else { v.iter().zip(&d).map(|(x, t)| x / libm::pow(1.0 + r, (t - d[0]) / 365.0)).sum::<f64>() };
                    if name == "XNPV" {
                        return finite(xnpv(self.num(s, &args[0])?));
                    }
                    let guess = self.opt(s, args, 2, 0.1)?;
                    finite(solve::seek(&mut |r| xnpv(r), guess, 0.05, 1e-12, 60).ok_or(ERR_NUM)?)
                }
                "RATE" if want(3, 6) => {
                    let (periods, pay, pv) = (self.num(s, &args[0])?, self.num(s, &args[1])?, self.num(s, &args[2])?);
                    let fv = self.opt(s, args, 3, 0.0)?;
                    let at_start = self.opt(s, args, 4, 0.0)? != 0.0;
                    let guess = self.opt(s, args, 5, 0.1)?;
                    // What's left at the end at rate r (0 when the rate is right).
                    let left = |r: f64| {
                        if r <= -1.0 {
                            return f64::NAN;
                        }
                        if r.abs() < 1e-12 {
                            return pv + pay * periods + fv;
                        }
                        let g = libm::pow(1.0 + r, periods);
                        pv * g + pay * (1.0 + if at_start { r } else { 0.0 }) * (g - 1.0) / r + fv
                    };
                    finite(solve::seek(&mut |r| left(r), guess, 0.01, 1e-12, 60).ok_or(ERR_NUM)?)
                }
                "NPER" if want(3, 5) => {
                    let (rate, pay, pv) = (self.num(s, &args[0])?, self.num(s, &args[1])?, self.num(s, &args[2])?);
                    let fv = self.opt(s, args, 3, 0.0)?;
                    let early = if self.opt(s, args, 4, 0.0)? != 0.0 { 1.0 + rate } else { 1.0 };
                    if rate == 0.0 {
                        if pay == 0.0 {
                            return Err(ERR_NUM);
                        }
                        return finite(-(pv + fv) / pay);
                    }
                    let (a, b) = (pay * early - fv * rate, pay * early + pv * rate);
                    if a / b <= 0.0 {
                        return Err(ERR_NUM);
                    }
                    finite(libm::log(a / b) / libm::log(1.0 + rate))
                }
                "IPMT" | "PPMT" if want(4, 6) => {
                    let (rate, per, periods, pv) = (self.num(s, &args[0])?, self.num(s, &args[1])?, self.num(s, &args[2])?, self.num(s, &args[3])?);
                    let fv = self.opt(s, args, 4, 0.0)?;
                    let at_start = self.opt(s, args, 5, 0.0)? != 0.0;
                    if per < 1.0 || per > periods {
                        return Err(ERR_NUM);
                    }
                    let g = libm::pow(1.0 + rate, periods);
                    let early = if at_start { 1.0 + rate } else { 1.0 };
                    let pay = if rate == 0.0 { -(pv + fv) / periods } else { -rate * (pv * g + fv) / (early * (g - 1.0)) };
                    // What's owed after k payments.
                    let owed = |k: f64| if rate == 0.0 { pv + pay * k } else { pv * libm::pow(1.0 + rate, k) + pay * early * (libm::pow(1.0 + rate, k) - 1.0) / rate };
                    // (Paid at the start of each period, a payment holds the interest of the
                    // period before: none in the first.)
                    let interest = if at_start {
                        if per == 1.0 { 0.0 } else { -owed(per - 1.0) * rate / (1.0 + rate) }
                    } else {
                        -owed(per - 1.0) * rate
                    };
                    finite(if name == "IPMT" { interest } else { pay - interest })
                }
                // ---- probability (math::stats) ----
                "NORM.DIST" | "NORMDIST" if n == 4 => {
                    let (x, mean, sd) = (self.num(s, &args[0])?, self.num(s, &args[1])?, self.num(s, &args[2])?);
                    let cum = truthy(self.eval(s, &args[3]))?;
                    if sd <= 0.0 {
                        return Err(ERR_NUM);
                    }
                    let z = (x - mean) / sd;
                    finite(if cum { stats::norm_cdf(z) } else { stats::norm_pdf(z) / sd })
                }
                "NORM.S.DIST" if n == 2 => {
                    let z = self.num(s, &args[0])?;
                    finite(if truthy(self.eval(s, &args[1]))? { stats::norm_cdf(z) } else { stats::norm_pdf(z) })
                }
                "NORMSDIST" if n == 1 => finite(stats::norm_cdf(self.num(s, &args[0])?)),
                "NORM.INV" | "NORMINV" if n == 3 => {
                    let (p, mean, sd) = (self.num(s, &args[0])?, self.num(s, &args[1])?, self.num(s, &args[2])?);
                    if sd <= 0.0 {
                        return Err(ERR_NUM);
                    }
                    finite(mean + sd * stats::norm_inv(p).ok_or(ERR_NUM)?)
                }
                "NORM.S.INV" | "NORMSINV" if n == 1 => finite(stats::norm_inv(self.num(s, &args[0])?).ok_or(ERR_NUM)?),
                "STANDARDIZE" if n == 3 => {
                    let (x, mean, sd) = (self.num(s, &args[0])?, self.num(s, &args[1])?, self.num(s, &args[2])?);
                    if sd <= 0.0 {
                        return Err(ERR_NUM);
                    }
                    finite((x - mean) / sd)
                }
                "T.DIST" | "T.DIST.2T" | "T.DIST.RT" | "TDIST" if n == 2 || n == 3 => {
                    let (x, df) = (self.num(s, &args[0])?, libm::trunc(self.num(s, &args[1])?));
                    if df < 1.0 {
                        return Err(ERR_NUM);
                    }
                    finite(match name {
                        "T.DIST" if n == 3 => {
                            if truthy(self.eval(s, &args[2]))? { stats::t_cdf(x, df) } else { stats::t_pdf(x, df) }
                        }
                        "T.DIST.RT" if n == 2 => 1.0 - stats::t_cdf(x, df),
                        "T.DIST.2T" if n == 2 && x >= 0.0 => 2.0 * (1.0 - stats::t_cdf(x, df)),
                        "TDIST" if n == 3 && x >= 0.0 => {
                            let tails = libm::trunc(self.num(s, &args[2])?);
                            match tails as i64 {
                                1 => 1.0 - stats::t_cdf(x, df),
                                2 => 2.0 * (1.0 - stats::t_cdf(x, df)),
                                _ => return Err(ERR_NUM),
                            }
                        }
                        _ => return Err(if n == 2 || n == 3 { ERR_NUM } else { ERR_VALUE }),
                    })
                }
                "T.INV" | "T.INV.2T" | "TINV" if n == 2 => {
                    let (p, df) = (self.num(s, &args[0])?, libm::trunc(self.num(s, &args[1])?));
                    if df < 1.0 {
                        return Err(ERR_NUM);
                    }
                    let q = if name == "T.INV" { p } else { 1.0 - p / 2.0 };
                    finite(stats::t_inv(q, df).ok_or(ERR_NUM)?)
                }
                "CONFIDENCE" | "CONFIDENCE.NORM" | "CONFIDENCE.T" if n == 3 => {
                    let (alpha, sd, size) = (self.num(s, &args[0])?, self.num(s, &args[1])?, libm::trunc(self.num(s, &args[2])?));
                    if !(alpha > 0.0 && alpha < 1.0) || sd <= 0.0 || size < 1.0 || (name == "CONFIDENCE.T" && size < 2.0) {
                        return Err(if name == "CONFIDENCE.T" && size == 1.0 { ERR_DIV } else { ERR_NUM });
                    }
                    let z = if name == "CONFIDENCE.T" { stats::t_inv(1.0 - alpha / 2.0, size - 1.0) } else { stats::norm_inv(1.0 - alpha / 2.0) };
                    finite(z.ok_or(ERR_NUM)? * sd / libm::sqrt(size))
                }
                "BINOM.DIST" | "BINOMDIST" if n == 4 => {
                    let (k, tries, p) = (libm::trunc(self.num(s, &args[0])?), libm::trunc(self.num(s, &args[1])?), self.num(s, &args[2])?);
                    if k < 0.0 || k > tries || !(0.0..=1.0).contains(&p) {
                        return Err(ERR_NUM);
                    }
                    finite(if truthy(self.eval(s, &args[3]))? { stats::binom_cdf(k, tries, p) } else { stats::binom_pmf(k, tries, p) })
                }
                "POISSON.DIST" | "POISSON" if n == 3 => {
                    let (k, mean) = (libm::trunc(self.num(s, &args[0])?), self.num(s, &args[1])?);
                    if k < 0.0 || mean < 0.0 {
                        return Err(ERR_NUM);
                    }
                    finite(if truthy(self.eval(s, &args[2]))? { stats::poisson_cdf(k, mean) } else { stats::poisson_pmf(k, mean) })
                }
                "EXPON.DIST" | "EXPONDIST" if n == 3 => {
                    let (x, lambda) = (self.num(s, &args[0])?, self.num(s, &args[1])?);
                    if x < 0.0 || lambda <= 0.0 {
                        return Err(ERR_NUM);
                    }
                    finite(if truthy(self.eval(s, &args[2]))? { 1.0 - libm::exp(-lambda * x) } else { lambda * libm::exp(-lambda * x) })
                }
                "CHISQ.DIST" | "CHISQ.DIST.RT" | "CHIDIST" if (name == "CHISQ.DIST" && n == 3) || (name != "CHISQ.DIST" && n == 2) => {
                    let (x, df) = (self.num(s, &args[0])?, libm::trunc(self.num(s, &args[1])?));
                    if x < 0.0 || df < 1.0 {
                        return Err(ERR_NUM);
                    }
                    finite(match name {
                        "CHISQ.DIST" if truthy(self.eval(s, &args[2]))? => stats::chi2_cdf(x, df),
                        "CHISQ.DIST" => stats::chi2_pdf(x, df),
                        _ => 1.0 - stats::chi2_cdf(x, df),
                    })
                }
                "CHISQ.INV" | "CHISQ.INV.RT" | "CHIINV" if n == 2 => {
                    let (p, df) = (self.num(s, &args[0])?, libm::trunc(self.num(s, &args[1])?));
                    if df < 1.0 {
                        return Err(ERR_NUM);
                    }
                    finite(stats::chi2_inv(if name == "CHISQ.INV" { p } else { 1.0 - p }, df).ok_or(ERR_NUM)?)
                }
                "GAMMALN" | "GAMMALN.PRECISE" if n == 1 => {
                    let x = self.num(s, &args[0])?;
                    if x <= 0.0 {
                        return Err(ERR_NUM);
                    }
                    finite(stats::ln_gamma(x))
                }
                "ERF" if want(1, 2) => {
                    let a = self.num(s, &args[0])?;
                    finite(match args.get(1) {
                        Some(e) => libm::erf(self.num(s, e)?) - libm::erf(a),
                        None => libm::erf(a),
                    })
                }
                "ERFC" if n == 1 => finite(libm::erfc(self.num(s, &args[0])?)),
                "PERCENTILE" | "PERCENTILE.INC" | "QUARTILE" | "QUARTILE.INC" if n == 2 => {
                    let mut v = self.nums(s, &args[..1])?;
                    let k = self.num(s, &args[1])?;
                    let k = if name.starts_with("QUARTILE") {
                        let q = libm::trunc(k);
                        if !(0.0..=4.0).contains(&q) {
                            return Err(ERR_NUM);
                        }
                        q / 4.0
                    } else {
                        k
                    };
                    if v.is_empty() || !(0.0..=1.0).contains(&k) {
                        return Err(ERR_NUM);
                    }
                    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
                    let at = k * (v.len() - 1) as f64;
                    let (i, f) = (libm::floor(at) as usize, at - libm::floor(at));
                    finite(if i + 1 < v.len() { v[i] + f * (v[i + 1] - v[i]) } else { v[i] })
                }
                _ => Err(NOT_MINE),
            }
        })();
        match r {
            Err(e) if e == NOT_MINE => None,
            r => Some(r),
        }
    }
}

fn num1(v: Value, f: impl Fn(f64) -> f64) -> Value {
    match v.as_num() {
        Ok(n) => Value::Num(f(n)),
        Err(e) => Value::Err(e),
    }
}

fn text(v: Value) -> Result<String, &'static str> {
    match v {
        Value::Err(e) => Err(e),
        v => Ok(v.as_text()),
    }
}

fn truthy(v: Value) -> Result<bool, &'static str> {
    match v {
        Value::Bool(b) => Ok(b),
        Value::Num(n) => Ok(n != 0.0),
        Value::Empty => Ok(false),
        Value::Text(t) if t.eq_ignore_ascii_case("true") => Ok(true),
        Value::Text(t) if t.eq_ignore_ascii_case("false") => Ok(false),
        Value::Text(_) => Err(ERR_VALUE),
        Value::Err(e) => Err(e),
    }
}

/// Compare two values like Excel: numbers < text < booleans; text ignores case.
fn cmp(a: &Value, b: &Value) -> core::cmp::Ordering {
    use core::cmp::Ordering;
    let rank = |v: &Value| match v {
        Value::Num(_) | Value::Empty => 0,
        Value::Text(_) => 1,
        Value::Bool(_) => 2,
        Value::Err(_) => 3,
    };
    match (a, b) {
        (Value::Text(x), Value::Text(y)) => x.to_lowercase().cmp(&y.to_lowercase()),
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        (Value::Text(x), Value::Empty) => if x.is_empty() { Ordering::Equal } else { Ordering::Greater },
        (Value::Empty, Value::Text(y)) => if y.is_empty() { Ordering::Equal } else { Ordering::Less },
        _ if rank(a) == 0 && rank(b) == 0 => {
            let (x, y) = (a.as_num().unwrap_or(0.0), b.as_num().unwrap_or(0.0));
            x.partial_cmp(&y).unwrap_or(Ordering::Equal)
        }
        _ => rank(a).cmp(&rank(b)),
    }
}

fn binary(op: &str, a: Value, b: Value) -> Value {
    if let Value::Err(e) = a {
        return Value::Err(e);
    }
    if let Value::Err(e) = b {
        return Value::Err(e);
    }
    match op {
        "&" => Value::Text(a.as_text() + &b.as_text()),
        "=" | "<>" | "<" | ">" | "<=" | ">=" => {
            use core::cmp::Ordering::*;
            let o = cmp(&a, &b);
            Value::Bool(match op {
                "=" => o == Equal,
                "<>" => o != Equal,
                "<" => o == Less,
                ">" => o == Greater,
                "<=" => o != Greater,
                _ => o != Less,
            })
        }
        _ => {
            let (x, y) = match (a.as_num(), b.as_num()) {
                (Ok(x), Ok(y)) => (x, y),
                (Err(e), _) | (_, Err(e)) => return Value::Err(e),
            };
            let r = match op {
                "+" => x + y,
                "-" => x - y,
                "*" => x * y,
                "/" => {
                    if y == 0.0 {
                        return Value::Err(ERR_DIV);
                    }
                    x / y
                }
                _ => libm::pow(x, y),
            };
            if r.is_nan() || r.is_infinite() {
                Value::Err(ERR_NUM)
            } else {
                Value::Num(r)
            }
        }
    }
}

/// SUMIF/COUNTIF criteria: 5, "apples", ">10", "<>0", "=x".
fn criterion(v: &Value, crit: &Value) -> bool {
    let (op, rhs) = match crit {
        Value::Text(t) => {
            let (op, rest) = ["<=", ">=", "<>", "<", ">", "="].iter().find_map(|o| t.strip_prefix(o).map(|r| (*o, r))).unwrap_or(("=", t.as_str()));
            let rhs = match super::sheet::parse_number(rest) {
                Some((n, _)) => Value::Num(n),
                None => Value::Text(String::from(rest)),
            };
            (op, rhs)
        }
        other => ("=", other.clone()),
    };
    // Number criteria only match numbers (and text criteria only text), like Excel.
    if matches!(rhs, Value::Num(_)) != matches!(v, Value::Num(_)) {
        return op == "<>";
    }
    matches!(binary(op, v.clone(), rhs), Value::Bool(true))
}

/// Values of every formula cell in the workbook.
pub fn evaluate_all(wb: &Workbook) -> BTreeMap<(usize, u32, u32), Value> {
    let mut ev = Eval { wb, done: BTreeMap::new(), busy: Vec::new(), extents: BTreeMap::new() };
    for (s, sheet) in wb.sheets.iter().enumerate() {
        let keys: Vec<(u32, u32)> = sheet.cells.iter().filter(|(_, c)| matches!(c.content, Content::Formula(..))).map(|(k, _)| *k).collect();
        for (r, c) in keys {
            ev.cell(s, r, c);
        }
    }
    ev.done
}

/// For tests and the log: evaluate a formula on its own sheet.
#[allow(dead_code)]
pub fn eval_text(wb: &Workbook, sheet: usize, f: &str) -> String {
    let mut ev = Eval { wb, done: BTreeMap::new(), busy: Vec::new(), extents: BTreeMap::new() };
    match parse(f) {
        Ok(e) => match ev.eval(sheet, &e) {
            Value::Num(n) => general(n),
            v => v.as_text(),
        },
        Err(e) => String::from(e),
    }
}

/// Tidy a typed formula the way Excel does: function names and cell references in capitals
/// (text in quotes and sheet names are left alone).
pub fn normalize(f: &str) -> String {
    let b: Vec<char> = f.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == '"' || c == '\'' {
            // Copy a quoted string or quoted sheet name as is.
            out.push(c);
            i += 1;
            while i < b.len() {
                out.push(b[i]);
                if b[i] == c {
                    if b.get(i + 1) == Some(&c) {
                        out.push(c);
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' || c == '$' {
            let st = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == '_' || b[i] == '$' || b[i] == '.') {
                i += 1;
            }
            let word: String = b[st..i].iter().collect();
            if b.get(i) == Some(&'!') {
                out.push_str(&word); // a sheet name
            } else {
                out.push_str(&word.to_ascii_uppercase());
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}
