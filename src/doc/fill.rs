//! AutoFill: carrying a block of cells on when its fill handle is dragged, as a person
//! would carry the pattern on. Numbers go on along the straight line that fits them best
//! (least squares: 1, 2, 4 goes on 5.33, 6.83), dates by days or, when they fall on the same
//! day of the month, by months; "Item 1" goes on to "Item 2", Monday to Tuesday, Jan to Feb;
//! formulas are copied with their references moved; anything else is repeated.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::sheet::{date_parts, date_serial, Cell, Content, Style, Workbook, MAX_COLS, MAX_ROWS};
use super::xlsx::shift_formula;

/// The way the fill handle was dragged.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Way {
    Down,
    Right,
    Up,
    Left,
}

const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// How the next ones are made from the ones there.
enum Pattern {
    /// value = a + b t (t counts cells from the first one)
    Line { a: f64, b: f64 },
    /// Dates a month (or months) apart: (year, month, day) of the first, months per step.
    Months { y: i64, m: i64, d: i64, step: i64 },
    /// Words with a number on the end: what's before it, the first number, the step, and how
    /// many digits it was written with (007 stays three digits).
    Numbered { before: String, after: String, first: i64, step: i64, digits: usize },
    /// Day or month names: which list, where the first one is in it, the step, and how they
    /// were written (0 Title, 1 CAPITALS, 2 small letters; short: three letters).
    Names { list: &'static [&'static str], first: i64, step: i64, case: u8, short: bool },
    /// Repeat the cells as they are (formulas moved along).
    Repeat,
}

fn name_in(word: &str) -> Option<(&'static [&'static str], i64, u8, bool)> {
    let w = word.trim();
    if w.len() < 3 || !w.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let case = if w.chars().all(|c| c.is_ascii_uppercase()) { 1 } else if w.chars().all(|c| c.is_ascii_lowercase()) { 2 } else { 0 };
    for list in [&DAYS[..], &MONTHS[..]] {
        for (i, n) in list.iter().enumerate() {
            if n.eq_ignore_ascii_case(w) {
                return Some((list, i as i64, case, false));
            }
            if w.len() == 3 && n[..3].eq_ignore_ascii_case(w) {
                return Some((list, i as i64, case, true));
            }
        }
    }
    None
}

/// Words ending in a number: (before, number, digits, after) - "Q1" ("Q", 1, 1, ""),
/// "Week 10 notes" isn't (the number has to come last, after any spaces).
fn numbered(t: &str) -> Option<(String, i64, usize, String)> {
    let trimmed = t.trim_end();
    let after = &t[trimmed.len()..];
    let digits: String = trimmed.chars().rev().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() || digits.len() > 15 || digits.len() == trimmed.len() {
        return None;
    }
    let before = &trimmed[..trimmed.len() - digits.len()];
    let n: i64 = digits.chars().rev().collect::<String>().parse().ok()?;
    Some((String::from(before), n, digits.len(), String::from(after)))
}

fn pattern(cells: &[Option<Cell>]) -> Pattern {
    let k = cells.len();
    let nums: Vec<f64> = cells.iter().filter_map(|c| match c.as_ref().map(|c| &c.content) {
        Some(Content::Num(n)) => Some(*n),
        _ => None,
    }).collect();
    let date = cells.first().and_then(|c| c.as_ref()).is_some_and(|c| c.style.fmt.is_date());
    if nums.len() == k {
        if k == 1 {
            // One number is copied; one date goes on a day at a time.
            return if date { Pattern::Line { a: nums[0], b: 1.0 } } else { Pattern::Line { a: nums[0], b: 0.0 } };
        }
        if date {
            let parts: Vec<(i64, i64, i64)> = nums.iter().map(|&n| date_parts(n)).collect();
            let months: Vec<i64> = parts.iter().map(|&(y, m, _)| y * 12 + m).collect();
            let step = months[1] - months[0];
            if step != 0 && parts.iter().all(|p| p.2 == parts[0].2) && months.windows(2).all(|w| w[1] - w[0] == step) {
                return Pattern::Months { y: parts[0].0, m: parts[0].1, d: parts[0].2, step };
            }
        }
        // The straight line nearest the numbers (exact when they're evenly spaced).
        let ts: Vec<f64> = (0..k).map(|i| i as f64).collect();
        if let Some((b, a, _)) = crate::math::linalg::line(&ts, &nums) {
            return Pattern::Line { a, b };
        }
        return Pattern::Repeat;
    }
    let texts: Vec<&str> = cells.iter().filter_map(|c| match c.as_ref().map(|c| &c.content) {
        Some(Content::Text(t)) => Some(t.as_str()),
        _ => None,
    }).collect();
    if texts.len() == k {
        let names: Vec<_> = texts.iter().filter_map(|t| name_in(t)).collect();
        if names.len() == k && names.iter().all(|n| core::ptr::eq(n.0, names[0].0) && n.3 == names[0].3) {
            let step = if k >= 2 { names[1].1 - names[0].1 } else { 1 };
            if names.windows(2).all(|w| (w[1].1 - w[0].1 - step).rem_euclid(w[0].0.len() as i64) == 0) {
                return Pattern::Names { list: names[0].0, first: names[0].1, step, case: names[0].2, short: names[0].3 };
            }
        }
        let nb: Vec<_> = texts.iter().filter_map(|t| numbered(t)).collect();
        if nb.len() == k && nb.iter().all(|x| x.0 == nb[0].0 && x.3 == nb[0].3) {
            let step = if k >= 2 { nb[1].1 - nb[0].1 } else { 1 };
            if nb.windows(2).all(|w| w[1].1 - w[0].1 == step) {
                return Pattern::Numbered { before: nb[0].0.clone(), after: nb[0].3.clone(), first: nb[0].1, step, digits: nb[0].2 };
            }
        }
    }
    Pattern::Repeat
}

fn cased(word: &str, case: u8, short: bool) -> String {
    let w = if short { &word[..3] } else { word };
    match case {
        1 => w.to_ascii_uppercase(),
        2 => w.to_ascii_lowercase(),
        _ => String::from(w),
    }
}

/// The cell `t` steps along (t may be before the first, negative, when filling up or left),
/// made from the source cells; `shift(t0)` moves a formula copied from source cell t0.
fn make(p: &Pattern, src: &[Option<Cell>], t: i64, shift: &dyn Fn(&str, i64) -> String) -> Option<Cell> {
    let k = src.len() as i64;
    let from = t.rem_euclid(k);
    let model = src[from as usize].clone();
    let style = model.as_ref().map(|c| c.style.clone()).unwrap_or_default();
    let content = match p {
        Pattern::Line { a, b } => Content::Num(a + b * t as f64),
        Pattern::Months { y, m, d, step } => {
            let months = y * 12 + (m - 1) + step * t;
            let (ny, nm) = (months.div_euclid(12), months.rem_euclid(12) + 1);
            // The 31st of a shorter month is its last day.
            let last = date_parts(date_serial(ny, nm + 1, 1) - 1.0).2;
            Content::Num(date_serial(ny, nm, (*d).min(last)))
        }
        Pattern::Numbered { before, after, first, step, digits } => {
            let n = first + step * t;
            let body = if n < 0 { format!("-{:0w$}", -n, w = *digits) } else { format!("{:0w$}", n, w = *digits) };
            Content::Text(format!("{}{}{}", before, body, after))
        }
        Pattern::Names { list, first, step, case, short } => {
            let i = (first + step * t).rem_euclid(list.len() as i64) as usize;
            Content::Text(cased(list[i], *case, *short))
        }
        Pattern::Repeat => match model.map(|c| c.content) {
            Some(Content::Formula(f, _)) => Content::Formula(shift(&f, t - from), None),
            Some(c) => c,
            None => return if style == Style::default() { None } else { Some(Cell { content: Content::Text(String::new()), style }) },
        },
    };
    Some(Cell { content, style })
}

impl Workbook {
    /// The block (r0, c0, r1, c1) on sheet `s` carried on `n` more rows (Down, Up) or
    /// columns (Right, Left). What was in the cells it covers is replaced.
    pub fn fill(&mut self, s: usize, block: (u32, u32, u32, u32), way: Way, n: u32) {
        let (r0, c0, r1, c1) = block;
        if s >= self.sheets.len() || n == 0 || r1 < r0 || c1 < c0 {
            return;
        }
        let along_rows = matches!(way, Way::Down | Way::Up);
        let lines = if along_rows { c0..=c1 } else { r0..=r1 };
        let (len, start) = if along_rows { (r1 - r0 + 1, r0) } else { (c1 - c0 + 1, c0) };
        let limit = if along_rows { MAX_ROWS } else { MAX_COLS };
        for line in lines {
            let at = |i: u32| if along_rows { (i, line) } else { (line, i) };
            let src: Vec<Option<Cell>> = (0..len).map(|i| self.sheets[s].cells.get(&at(start + i)).cloned().or_else(|| {
                let st = self.sheets[s].styles.get(&at(start + i)).cloned()?;
                Some(Cell { content: Content::Text(String::new()), style: st })
            })).collect();
            let src: Vec<Option<Cell>> = src.into_iter().map(|c| c.filter(|c| !matches!(&c.content, Content::Text(t) if t.is_empty() && c.style == Style::default()))).collect();
            let all_empty = src.iter().all(|c| c.as_ref().is_none_or(|c| matches!(&c.content, Content::Text(t) if t.is_empty())));
            let p = if all_empty { Pattern::Repeat } else { pattern(&src) };
            for j in 0..n {
                let t: i64 = match way {
                    Way::Down | Way::Right => (len + j) as i64,
                    Way::Up | Way::Left => -1 - j as i64,
                };
                let pos = start as i64 + t;
                if pos < 0 || pos >= limit as i64 {
                    continue;
                }
                let dest = at(pos as u32);
                let shift = |f: &str, by: i64| if along_rows { shift_formula(f, by, 0) } else { shift_formula(f, 0, by) };
                let sh = &mut self.sheets[s];
                sh.cells.remove(&dest);
                sh.styles.remove(&dest);
                match make(&p, &src, t, &shift) {
                    Some(Cell { content: Content::Text(t), style }) if t.is_empty() => {
                        sh.styles.insert(dest, style);
                    }
                    Some(cell) => {
                        sh.cells.insert(dest, cell);
                    }
                    None => {}
                }
            }
        }
        self.recalc();
    }
}
