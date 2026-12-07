//! Goal Seek: the number a cell must hold for a formula somewhere else to come out at a
//! chosen value ("what interest rate makes this payment 200?"), found by trying values and
//! closing in (`math::solve::seek`: out from the cell's own number until the answer is
//! passed, then Brent's method), the workbook worked out again at each try.

use alloc::format;
use alloc::string::String;

use super::sheet::{cell_name, Content, Value, Workbook};

/// What Goal Seek found: the number put in `changing`, and what `target` now comes to.
pub struct Found {
    pub value: f64,
    pub result: f64,
}

/// The cells a formula refers to, in order (plain references: "B1", "$C$4").
pub fn refs(formula: &str) -> alloc::vec::Vec<(u32, u32)> {
    formula
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '$'))
        .filter_map(super::sheet::parse_cell)
        .collect()
}

/// Make `target` (a formula) come to `want` by changing `changing` (a number, or empty).
/// On failure the workbook is left as it was and the reason is given.
pub fn seek(wb: &mut Workbook, s: usize, target: (u32, u32), changing: (u32, u32), want: f64) -> Result<Found, String> {
    let sheet = wb.sheets.get(s).ok_or_else(|| String::from("That sheet isn't there"))?;
    if !matches!(sheet.cells.get(&target).map(|c| &c.content), Some(Content::Formula(..))) {
        return Err(format!("{} should hold a formula", cell_name(target.0, target.1)));
    }
    let start = match sheet.cells.get(&changing).map(|c| &c.content) {
        None => 0.0,
        Some(Content::Num(n)) => *n,
        Some(Content::Formula(..)) => return Err(format!("{} holds a formula: pick a cell with a number in it", cell_name(changing.0, changing.1))),
        Some(_) => return Err(format!("{} should hold a number", cell_name(changing.0, changing.1))),
    };
    let before = wb.clone();
    let put = |wb: &mut Workbook, x: f64| -> f64 {
        match wb.sheets[s].cells.get_mut(&changing) {
            Some(c) => c.content = Content::Num(x),
            None => wb.set_input(s, changing.0, changing.1, &format!("{}", x)),
        }
        wb.recalc();
        match wb.value(s, target.0, target.1) {
            Value::Num(v) if v.is_finite() => v - want,
            _ => f64::NAN,
        }
    };
    let step = if start == 0.0 { 0.1 } else { start.abs() * 0.1 };
    let tol = 1e-12 * (1.0 + start.abs());
    let found = crate::math::solve::seek(&mut |x| put(wb, x), start, step, tol, 64);
    match found {
        Some(x) => {
            let miss = put(wb, x);
            Ok(Found { value: x, result: miss + want })
        }
        None => {
            *wb = before;
            Err(format!("No number in {} makes {} come to {}", cell_name(changing.0, changing.1), cell_name(target.0, target.1), super::sheet::general(want)))
        }
    }
}
