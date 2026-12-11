//! Excel .xlsx files: read values, formulas, styles (bold, italic, underline, sizes,
//! colours, borders, number formats, alignment, wrapping), column widths, row heights,
//! frozen panes, merged cells, charts and every sheet; write them back. Pictures and other
//! extras aren't kept.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::sheet::{parse_cell, Cell, Content, NumFmt, Sheet, Style, Value, Workbook};
use super::xml::{attr, escape, local, Ev, Reader};
use super::zip;

fn member<'a>(files: &'a [(String, Vec<u8>)], path: &str) -> Option<&'a [u8]> {
    let path = path.trim_start_matches('/');
    files.iter().find(|(n, _)| n.eq_ignore_ascii_case(path)).map(|(_, d)| d.as_slice())
}

/// "FF336699" / "336699" -> 0x336699.
fn argb(s: &str) -> Option<u32> {
    let h = if s.len() == 8 { &s[2..] } else { s };
    u32::from_str_radix(h, 16).ok()
}

/// Excel's built-in number formats (the ones that matter).
fn builtin_fmt(id: u32) -> Option<&'static str> {
    Some(match id {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        14 => "m/d/yyyy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        22 => "m/d/yyyy h:mm",
        37 => "#,##0 ;(#,##0)",
        38 => "#,##0 ;[Red](#,##0)",
        39 => "#,##0.00;(#,##0.00)",
        40 => "#,##0.00;[Red](#,##0.00)",
        44 => "_(\"$\"* #,##0.00_)",
        49 => "@",
        _ => return None,
    })
}

#[derive(Default, Clone)]
struct Font {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    size: u8,
    color: Option<u32>,
}

fn parse_styles(data: &[u8]) -> Vec<Style> {
    let mut numfmts: BTreeMap<u32, String> = BTreeMap::new();
    let mut fonts: Vec<Font> = Vec::new();
    let mut fills: Vec<Option<u32>> = Vec::new();
    let mut borders: Vec<u8> = Vec::new();
    let mut border = 0u8;
    let mut xfs: Vec<Style> = Vec::new();
    let mut r = Reader::new(data);
    let mut section = "";
    let mut font = Font::default();
    let mut fill: Option<u32> = None;
    let mut in_xf: Option<Style> = None;
    while let Some(ev) = r.next() {
        match ev {
            Ev::Start { name, attrs, empty } => match local(name) {
                "numFmt" => {
                    if let (Some(id), Some(code)) = (attr(&attrs, "numFmtId").and_then(|v| v.parse().ok()), attr(&attrs, "formatCode")) {
                        numfmts.insert(id, String::from(code));
                    }
                }
                "fonts" => section = "fonts",
                "fills" => section = "fills",
                "borders" => section = "borders",
                "border" if section == "borders" => {
                    border = 0;
                    if empty {
                        borders.push(0);
                    }
                }
                side @ ("left" | "start" | "right" | "end" | "top" | "bottom") if section == "borders" => {
                    if attr(&attrs, "style").is_some_and(|v| v != "none") {
                        border |= match side {
                            "left" | "start" => 1,
                            "top" => 2,
                            "right" | "end" => 4,
                            _ => 8,
                        };
                    }
                }
                "cellXfs" => section = "cellXfs",
                "cellStyleXfs" => section = "other",
                "font" if section == "fonts" => {
                    font = Font::default();
                    if empty {
                        fonts.push(font.clone());
                    }
                }
                "b" if section == "fonts" => font.bold = attr(&attrs, "val").is_none_or(|v| v != "0" && v != "false"),
                "i" if section == "fonts" => font.italic = attr(&attrs, "val").is_none_or(|v| v != "0" && v != "false"),
                "u" if section == "fonts" => font.underline = attr(&attrs, "val").is_none_or(|v| v != "none"),
                "strike" if section == "fonts" => font.strike = attr(&attrs, "val").is_none_or(|v| v != "0" && v != "false"),
                "sz" if section == "fonts" => font.size = attr(&attrs, "val").and_then(|v| v.parse::<f32>().ok()).map_or(0, |v| if (v - 11.0).abs() < 0.3 { 0 } else { (v + 0.5).clamp(1.0, 255.0) as u8 }),
                "color" if section == "fonts" => font.color = attr(&attrs, "rgb").and_then(argb),
                "fill" if section == "fills" => {
                    fill = None;
                    if empty {
                        fills.push(None);
                    }
                }
                "patternFill" if section == "fills" => {
                    if empty {
                        fill = None;
                    }
                }
                "fgColor" if section == "fills" => fill = attr(&attrs, "rgb").and_then(argb),
                "xf" if section == "cellXfs" => {
                    let font_id: usize = attr(&attrs, "fontId").and_then(|v| v.parse().ok()).unwrap_or(0);
                    let fill_id: usize = attr(&attrs, "fillId").and_then(|v| v.parse().ok()).unwrap_or(0);
                    let border_id: usize = attr(&attrs, "borderId").and_then(|v| v.parse().ok()).unwrap_or(0);
                    let fmt_id: u32 = attr(&attrs, "numFmtId").and_then(|v| v.parse().ok()).unwrap_or(0);
                    let f = fonts.get(font_id).cloned().unwrap_or_default();
                    let code = numfmts.get(&fmt_id).cloned().or_else(|| builtin_fmt(fmt_id).map(String::from)).unwrap_or_else(|| String::from("General"));
                    let st = Style {
                        bold: f.bold,
                        italic: f.italic,
                        color: f.color.filter(|&c| c != 0),
                        fill: fills.get(fill_id).copied().flatten(),
                        fmt: if code == "@" { NumFmt::General } else { NumFmt::from_code(&code) },
                        align: 0,
                        underline: f.underline,
                        strike: f.strike,
                        size: f.size,
                        border: borders.get(border_id).copied().unwrap_or(0),
                        wrap: false,
                    };
                    if empty {
                        xfs.push(st);
                    } else {
                        in_xf = Some(st);
                    }
                }
                "alignment" => {
                    if let Some(st) = &mut in_xf {
                        st.align = match attr(&attrs, "horizontal") {
                            Some("left") => -1,
                            Some("center") | Some("centerContinuous") => 1,
                            Some("right") => 2,
                            _ => 0,
                        };
                        st.wrap = attr(&attrs, "wrapText").is_some_and(|v| v == "1" || v == "true");
                    }
                }
                _ => {}
            },
            Ev::End(name) => match local(name) {
                "font" if section == "fonts" => fonts.push(font.clone()),
                "fill" if section == "fills" => fills.push(fill),
                "border" if section == "borders" => borders.push(border),
                "xf" => {
                    if let Some(st) = in_xf.take() {
                        xfs.push(st);
                    }
                }
                "fonts" | "fills" | "borders" | "cellXfs" | "cellStyleXfs" => section = "",
                _ => {}
            },
            Ev::Text(_) => {}
        }
    }
    xfs
}

fn parse_shared(data: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut r = Reader::new(data);
    let mut cur: Option<String> = None;
    let mut in_t = false;
    let mut in_rph = false;
    while let Some(ev) = r.next() {
        match ev {
            Ev::Start { name, empty, .. } => match local(name) {
                "si" => {
                    cur = Some(String::new());
                    if empty {
                        out.push(String::new());
                        cur = None;
                    }
                }
                "t" if !empty => in_t = true,
                "rPh" => in_rph = !empty, // phonetic hints aren't part of the text
                _ => {}
            },
            Ev::End(name) => match local(name) {
                "si" => out.push(cur.take().unwrap_or_default()),
                "t" => in_t = false,
                "rPh" => in_rph = false,
                _ => {}
            },
            Ev::Text(t) => {
                if in_t && !in_rph {
                    if let Some(c) = &mut cur {
                        c.push_str(&t);
                    }
                }
            }
        }
    }
    out
}

fn parse_sheet(name: &str, data: &[u8], shared: &[String], styles: &[Style]) -> Sheet {
    let mut sh = Sheet::new(name);
    let mut r = Reader::new(data);
    // Current cell: (row, col), type, style index
    let mut cell: Option<((u32, u32), String, usize)> = None;
    let (mut v, mut f, mut is_text) = (None::<String>, None::<String>, String::new());
    let mut what = "";
    let mut shared_f: BTreeMap<String, (String, (u32, u32))> = BTreeMap::new();
    let mut next_col = 0u32;
    let mut row = 0u32;
    let mut f_attrs: (Option<String>, Option<String>) = (None, None);
    while let Some(ev) = r.next() {
        match ev {
            Ev::Start { name, attrs, empty } => match local(name) {
                "col" => {
                    let min: u32 = attr(&attrs, "min").and_then(|v| v.parse().ok()).unwrap_or(1);
                    let max: u32 = attr(&attrs, "max").and_then(|v| v.parse().ok()).unwrap_or(min);
                    if let Some(w) = attr(&attrs, "width").and_then(|v| v.parse::<f32>().ok()) {
                        if attr(&attrs, "customWidth").is_some() || (w - super::sheet::DEFAULT_WIDTH).abs() > 0.5 {
                            for c in min..=max.min(min + 200) {
                                sh.widths.insert(c - 1, (w - 0.71).max(0.5));
                            }
                        }
                    }
                }
                "row" => {
                    row = attr(&attrs, "r").and_then(|v| v.parse::<u32>().ok()).map(|r| r - 1).unwrap_or(row);
                    next_col = 0;
                    // Heights set by hand are kept; others the editor works out from the text.
                    if let Some(h) = attr(&attrs, "ht").and_then(|v| v.parse::<f32>().ok()) {
                        if attr(&attrs, "customHeight").is_some_and(|v| v == "1" || v == "true") && (h - super::sheet::ROW_POINTS).abs() > 0.2 {
                            sh.heights.insert(row, h.clamp(1.0, 409.0));
                        }
                    }
                }
                "pane" => {
                    if attr(&attrs, "state").is_some_and(|v| v.starts_with("frozen")) {
                        let n = |k: &str| attr(&attrs, k).and_then(|v| v.parse::<f32>().ok()).map_or(0, |v| v.max(0.0) as u32);
                        sh.freeze = (n("ySplit").min(1000), n("xSplit").min(100));
                    }
                }
                "mergeCell" => {
                    if let Some((a, z)) = attr(&attrs, "ref").and_then(|v| v.split_once(':')) {
                        if let (Some((r0, c0)), Some((r1, c1))) = (parse_cell(a), parse_cell(z)) {
                            if sh.merges.len() < 10_000 {
                                sh.merges.push((r0.min(r1), c0.min(c1), r0.max(r1), c0.max(c1)));
                            }
                        }
                    }
                }
                "c" => {
                    let pos = attr(&attrs, "r").and_then(parse_cell).unwrap_or((row, next_col));
                    next_col = pos.1 + 1;
                    let t = String::from(attr(&attrs, "t").unwrap_or("n"));
                    let s = attr(&attrs, "s").and_then(|v| v.parse().ok()).unwrap_or(0);
                    v = None;
                    f = None;
                    is_text.clear();
                    if empty {
                        // Formatted but empty.
                        let st = styles.get(s).cloned().unwrap_or_default();
                        if st != Style::default() {
                            sh.styles.insert(pos, st);
                        }
                    } else {
                        cell = Some((pos, t, s));
                    }
                }
                "v" if !empty => what = "v",
                "f" => {
                    f_attrs = (attr(&attrs, "t").map(String::from), attr(&attrs, "si").map(String::from));
                    if empty {
                        // Uses a shared formula defined elsewhere.
                        if let (Some(si), Some((pos, _, _))) = (&f_attrs.1, &cell) {
                            if let Some((text, origin)) = shared_f.get(si) {
                                f = Some(shift_formula(text, pos.0 as i64 - origin.0 as i64, pos.1 as i64 - origin.1 as i64));
                            }
                        }
                    } else {
                        what = "f";
                        f = Some(String::new());
                    }
                }
                "t" if !empty && cell.is_some() => what = "t",
                _ => {}
            },
            Ev::Text(t) => match what {
                "v" => v = Some(v.unwrap_or_default() + &t),
                "f" => {
                    if let Some(x) = &mut f {
                        x.push_str(&t);
                    }
                }
                "t" => is_text.push_str(&t),
                _ => {}
            },
            Ev::End(name) => match local(name) {
                "v" | "t" => what = "",
                "f" => {
                    what = "";
                    if let (Some(text), Some(si), Some((pos, _, _))) = (&f, &f_attrs.1, &cell) {
                        if f_attrs.0.as_deref() == Some("shared") && !text.is_empty() {
                            shared_f.insert(si.clone(), (text.clone(), *pos));
                        }
                    }
                }
                "c" => {
                    let Some((pos, t, s)) = cell.take() else { continue };
                    let style = styles.get(s).cloned().unwrap_or_default();
                    let raw = v.take().unwrap_or_default();
                    let value = match t.as_str() {
                        "s" => raw.trim().parse::<usize>().ok().and_then(|i| shared.get(i)).map(|s| Value::Text(s.clone())),
                        "inlineStr" => Some(Value::Text(core::mem::take(&mut is_text))),
                        "str" => Some(Value::Text(raw)),
                        "b" => Some(Value::Bool(raw.trim() == "1")),
                        "e" => Some(Value::Err(err_static(raw.trim()))),
                        _ => raw.trim().parse::<f64>().ok().map(Value::Num),
                    };
                    let content = match f.take().filter(|x| !x.is_empty()) {
                        Some(formula) => Some(Content::Formula(formula, value)),
                        None => match value {
                            Some(Value::Num(n)) => Some(Content::Num(n)),
                            Some(Value::Text(x)) => Some(Content::Text(x)),
                            Some(Value::Bool(b)) => Some(Content::Bool(b)),
                            Some(Value::Err(e)) => Some(Content::Text(String::from(e))),
                            _ => None,
                        },
                    };
                    match content {
                        Some(content) => {
                            sh.cells.insert(pos, Cell { content, style });
                        }
                        None if style != Style::default() => {
                            sh.styles.insert(pos, style);
                        }
                        None => {}
                    }
                }
                _ => {}
            },
        }
    }
    sh
}

fn err_static(s: &str) -> &'static str {
    ["#DIV/0!", "#N/A", "#NAME?", "#NULL!", "#NUM!", "#REF!", "#VALUE!"].into_iter().find(|e| *e == s).unwrap_or("#VALUE!")
}

/// A cell reference starting at `i` ("B7", "$B$7"): where it ends, whether its column is
/// fixed, its column, whether its row is fixed, its row.
fn ref_at(b: &[char], i: usize) -> Option<(usize, bool, u32, bool, u32)> {
    let mut j = i;
    let abs_c = b.get(j) == Some(&'$');
    j += abs_c as usize;
    let ls = j;
    while j < b.len() && b[j].is_ascii_alphabetic() {
        j += 1;
    }
    let le = j;
    let abs_r = b.get(j) == Some(&'$');
    j += abs_r as usize;
    let ds = j;
    while j < b.len() && b[j].is_ascii_digit() {
        j += 1;
    }
    if le == ls || le - ls > 3 || j == ds || (j < b.len() && (b[j].is_ascii_alphanumeric() || matches!(b[j], '(' | '_' | '!'))) {
        return None;
    }
    let name: String = b[ls..le].iter().chain(b[ds..j].iter()).collect();
    let (r, c) = parse_cell(&name)?;
    Some((j, abs_c, c, abs_r, r))
}

/// The sheet name that ends just before the "!" at `bang`.
fn sheet_before(b: &[char], bang: usize) -> String {
    if bang > 0 && b[bang - 1] == '\'' {
        let mut k = bang - 1;
        while k > 0 && b[k - 1] != '\'' {
            k -= 1;
        }
        return b[k..bang - 1].iter().collect();
    }
    let mut k = bang;
    while k > 0 && (b[k - 1].is_ascii_alphanumeric() || b[k - 1] == '_' || b[k - 1] == '.') {
        k -= 1;
    }
    b[k..bang].iter().collect()
}

/// Where row or column `k` is after `n` were put in before `at` (or, `n` negative, that
/// many taken out from `at` on). One that was taken out: None for a cell on its own; a
/// range's first cell (`end` false) moves to what comes after, its last to what's before.
pub fn moved(k: u32, at: u32, n: i64, end: Option<bool>) -> Option<u32> {
    if n >= 0 {
        return Some(if k >= at { k.saturating_add(n as u32) } else { k });
    }
    let d = (-n) as u32;
    if k < at {
        Some(k)
    } else if k >= at + d {
        Some(k - d)
    } else {
        match end? {
            false => Some(at),
            true => at.checked_sub(1),
        }
    }
}

/// A formula after rows (or columns) were put into or taken out of the sheet called
/// `target`: its references to that sheet follow the cells they pointed at. `in_target`:
/// the formula is on that sheet itself, so references without a sheet name count too.
pub fn restructure_formula(f: &str, in_target: bool, target: &str, rows: bool, at: u32, n: i64) -> String {
    let b: Vec<char> = f.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let put = |out: &mut String, abs_c: bool, col: u32, abs_r: bool, row: u32| {
        out.push_str(&format!("{}{}{}{}", if abs_c { "$" } else { "" }, super::sheet::col_name(col), if abs_r { "$" } else { "" }, row + 1));
    };
    while i < b.len() {
        let c = b[i];
        if c == '"' || c == '\'' {
            // Text in quotes and quoted sheet names are copied as they are.
            out.push(c);
            i += 1;
            while i < b.len() {
                out.push(b[i]);
                i += 1;
                if b[i - 1] == c {
                    break;
                }
            }
            continue;
        }
        let prev_ok = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == '_' || b[i - 1] == '.');
        if prev_ok && (c == '$' || c.is_ascii_alphabetic()) {
            if let Some((j, ac, col, ar, row)) = ref_at(&b, i) {
                let mine = if i > 0 && b[i - 1] == '!' { sheet_before(&b, i - 1).eq_ignore_ascii_case(target) } else { in_target };
                let second = if b.get(j) == Some(&':') { ref_at(&b, j + 1) } else { None };
                let end = second.map_or(j, |s| s.0);
                if !mine {
                    out.extend(b[i..end].iter());
                    i = end;
                    continue;
                }
                let k1 = if rows { row } else { col };
                let at_k = |k: u32, col: u32, row: u32| if rows { (col, k) } else { (k, row) };
                match second {
                    None => match moved(k1, at, n, None) {
                        Some(k) => {
                            let (col, row) = at_k(k, col, row);
                            put(&mut out, ac, col, ar, row);
                        }
                        None => out.push_str("#REF!"),
                    },
                    Some((_, ac2, col2, ar2, row2)) => {
                        let k2 = if rows { row2 } else { col2 };
                        match (moved(k1.min(k2), at, n, Some(false)), moved(k1.max(k2), at, n, Some(true))) {
                            (Some(a), Some(z)) if a <= z => {
                                let (a, z) = if k1 <= k2 { (a, z) } else { (z, a) };
                                let (col, row) = at_k(a, col, row);
                                put(&mut out, ac, col, ar, row);
                                out.push(':');
                                let (col2, row2) = at_k(z, col2, row2);
                                put(&mut out, ac2, col2, ar2, row2);
                            }
                            _ => out.push_str("#REF!"),
                        }
                    }
                }
                i = end;
                continue;
            }
            // Not a reference: copy the word as is.
            let mut k = i;
            while k < b.len() && (b[k].is_ascii_alphanumeric() || b[k] == '$' || b[k] == '_' || b[k] == '.') {
                out.push(b[k]);
                k += 1;
            }
            i = k.max(i + 1);
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Whether a formula in `row` points at a cell in some other row (a total under a list
/// does; a sum along its own row doesn't).
pub fn refers_to_other_rows(f: &str, row: u32) -> bool {
    let b: Vec<char> = f.chars().collect();
    let mut i = 0;
    let mut in_str = false;
    while i < b.len() {
        if b[i] == '"' {
            in_str = !in_str;
        }
        let prev_ok = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == '_' || b[i - 1] == '.');
        if !in_str && prev_ok && (b[i] == '$' || b[i].is_ascii_alphabetic()) {
            if let Some((j, _, _, _, r)) = ref_at(&b, i) {
                if r != row {
                    return true;
                }
                i = j;
                continue;
            }
        }
        i += 1;
    }
    false
}

/// Move the relative references of a shared formula by (dr, dc).
pub fn shift_formula(f: &str, dr: i64, dc: i64) -> String {
    let mut out = String::new();
    let b: Vec<char> = f.chars().collect();
    let mut i = 0;
    let mut in_str = false;
    while i < b.len() {
        let c = b[i];
        if c == '"' {
            in_str = !in_str;
            out.push(c);
            i += 1;
            continue;
        }
        let prev_ok = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == '_' || b[i - 1] == '.');
        if !in_str && prev_ok && (c == '$' || c.is_ascii_alphabetic()) {
            // Try to read [$]LETTERS[$]DIGITS
            let mut j = i;
            let abs_c = b[j] == '$';
            if abs_c {
                j += 1;
            }
            let ls = j;
            while j < b.len() && b[j].is_ascii_alphabetic() {
                j += 1;
            }
            let letters: String = b[ls..j].iter().collect();
            let abs_r = j < b.len() && b[j] == '$';
            if abs_r {
                j += 1;
            }
            let ds = j;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let digits: String = b[ds..j].iter().collect();
            let followed_ok = j >= b.len() || !(b[j].is_ascii_alphanumeric() || b[j] == '(' || b[j] == '_');
            if !letters.is_empty() && letters.len() <= 3 && !digits.is_empty() && followed_ok {
                if let Some((r, col)) = parse_cell(&format!("{}{}", letters, digits)) {
                    let nr = if abs_r { r as i64 } else { r as i64 + dr };
                    let nc = if abs_c { col as i64 } else { col as i64 + dc };
                    if nr >= 0 && nc >= 0 {
                        out.push_str(&format!(
                            "{}{}{}{}",
                            if abs_c { "$" } else { "" },
                            super::sheet::col_name(nc as u32),
                            if abs_r { "$" } else { "" },
                            nr + 1
                        ));
                        i = j;
                        continue;
                    }
                }
            }
            // Not a reference: copy the word as is.
            let mut k = i;
            while k < b.len() && (b[k].is_ascii_alphanumeric() || b[k] == '$' || b[k] == '_' || b[k] == '.') {
                out.push(b[k]);
                k += 1;
            }
            i = k.max(i + 1);
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

pub fn read(bytes: &[u8]) -> Result<Workbook, &'static str> {
    let files = zip::read(bytes)?;
    let wb_xml = member(&files, "xl/workbook.xml").ok_or("Not an Excel workbook")?;
    // Relationship id -> target
    let mut rels: BTreeMap<String, String> = BTreeMap::new();
    if let Some(d) = member(&files, "xl/_rels/workbook.xml.rels") {
        let mut r = Reader::new(d);
        while let Some(ev) = r.next() {
            if let Ev::Start { name, attrs, .. } = ev {
                if local(name) == "Relationship" {
                    if let (Some(id), Some(t)) = (attr(&attrs, "Id"), attr(&attrs, "Target")) {
                        let path = if let Some(abs) = t.strip_prefix('/') { String::from(abs) } else { format!("xl/{}", t) };
                        rels.insert(String::from(id), path);
                    }
                }
            }
        }
    }
    let mut sheet_list = Vec::new();
    let mut r = Reader::new(wb_xml);
    while let Some(ev) = r.next() {
        if let Ev::Start { name, attrs, .. } = ev {
            if local(name) == "sheet" {
                let sname = String::from(attr(&attrs, "name").unwrap_or("Sheet"));
                let rid = attrs.iter().find(|(k, _)| k.ends_with(":id") || *k == "id").map(|(_, v)| v.clone()).unwrap_or_default();
                sheet_list.push((sname, rid));
            }
        }
    }
    let shared = member(&files, "xl/sharedStrings.xml").map(parse_shared).unwrap_or_default();
    let styles = member(&files, "xl/styles.xml").map(parse_styles).unwrap_or_default();
    let mut wb = Workbook { sheets: Vec::new(), values: BTreeMap::new() };
    for (i, (name, rid)) in sheet_list.iter().enumerate() {
        let path = rels.get(rid).cloned().unwrap_or_else(|| format!("xl/worksheets/sheet{}.xml", i + 1));
        // Chart sheets and the like have no worksheet: skip them.
        let Some(data) = member(&files, &path) else { continue };
        let mut sh = parse_sheet(name, data, &shared, &styles);
        // Its charts: sheet -> drawing -> charts, each found through the part's own .rels.
        for (_, drawing) in part_rels(&files, &path).into_iter().filter(|(t, _)| t.ends_with("/drawing")) {
            let Some(d) = member(&files, &drawing) else { continue };
            let chart_parts = part_rels_by_id(&files, &drawing);
            for (id, from, to) in super::chart::read_drawing(d) {
                let Some(cp) = chart_parts.iter().find(|(i, _)| *i == id).map(|(_, p)| p.clone()) else { continue };
                if let Some(mut ch) = member(&files, &cp).and_then(super::chart::read_chart) {
                    ch.from = from;
                    ch.to = (to.0.max(from.0 + 1), to.1.max(from.1 + 1));
                    if sh.charts.len() < 64 {
                        sh.charts.push(ch);
                    }
                }
            }
        }
        wb.sheets.push(sh);
    }
    if wb.sheets.is_empty() {
        return Err("The workbook has no sheets Theos can show");
    }
    wb.recalc();
    Ok(wb)
}

/// The relationships of a part (from its .rels file beside it): (id, type, target path).
fn rels_of(files: &[(String, Vec<u8>)], part: &str) -> Vec<(String, String, String)> {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    let rels_path = format!("{}/_rels/{}.rels", dir, file);
    let Some(d) = member(files, &rels_path) else { return Vec::new() };
    let mut out = Vec::new();
    let mut r = Reader::new(d);
    while let Some(ev) = r.next() {
        if let Ev::Start { name, attrs, .. } = ev {
            if local(name) == "Relationship" {
                if let (Some(id), Some(t)) = (attr(&attrs, "Id"), attr(&attrs, "Target")) {
                    // Targets are relative to the part's folder ("../charts/chart1.xml").
                    let path = if let Some(abs) = t.strip_prefix('/') {
                        String::from(abs)
                    } else {
                        let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
                        for seg in t.split('/') {
                            match seg {
                                ".." => {
                                    parts.pop();
                                }
                                "." | "" => {}
                                x => parts.push(x),
                            }
                        }
                        parts.join("/")
                    };
                    out.push((String::from(id), String::from(attr(&attrs, "Type").unwrap_or("")), path));
                }
            }
        }
    }
    out
}

fn part_rels(files: &[(String, Vec<u8>)], part: &str) -> Vec<(String, String)> {
    rels_of(files, part).into_iter().map(|(_, t, p)| (t, p)).collect()
}

fn part_rels_by_id(files: &[(String, Vec<u8>)], part: &str) -> Vec<(String, String)> {
    rels_of(files, part).into_iter().map(|(i, _, p)| (i, p)).collect()
}

// ---- writing --------------------------------------------------------------------------

#[derive(PartialEq, Clone)]
struct XfKey {
    font: usize,
    fill: usize,
    border: usize,
    fmt: u32,
    align: i8,
    wrap: bool,
}

/// A font as styles.xml lists it: bold, italic, underline, strike, size (0 = 11), colour.
type FontKey = (bool, bool, bool, bool, u8, Option<u32>);

/// How tall a row with no height of its own comes out, in points: its biggest text, and as
/// many lines as wrapped text needs (estimated from the column's width in characters).
fn auto_height(sh: &Sheet, r: u32) -> f32 {
    let mut h = super::sheet::ROW_POINTS;
    for ((_, c), cell) in sh.cells.range((r, 0)..=(r, u32::MAX)) {
        let line = cell.style.points() * 15.0 / 11.0;
        let lines = match (&cell.content, cell.style.wrap) {
            (Content::Text(t), true) => {
                let per = (sh.width(*c) * 11.0 / cell.style.points()).max(1.0);
                t.split('\n').map(|l| libm::ceilf(l.chars().count() as f32 / per).max(1.0)).sum::<f32>()
            }
            _ => 1.0,
        };
        h = h.max(line * lines);
    }
    h
}

pub fn write(wb: &Workbook) -> Vec<u8> {
    // Collect fonts, fills, number formats and cell formats in use.
    let mut fonts: Vec<FontKey> = Vec::from([(false, false, false, false, 0, None)]);
    let mut fills: Vec<Option<u32>> = Vec::from([None, None]); // 0 none, 1 gray125 (required)
    let mut borders: Vec<u8> = Vec::from([0]);
    let mut fmts: Vec<String> = Vec::new(); // custom codes, ids from 164
    let mut xfs: Vec<XfKey> = Vec::from([XfKey { font: 0, fill: 0, border: 0, fmt: 0, align: 0, wrap: false }]);
    let mut xf_of = |st: &Style| -> usize {
        let fk = (st.bold, st.italic, st.underline, st.strike, st.size, st.color);
        let border = borders.iter().position(|b| *b == st.border).unwrap_or_else(|| {
            borders.push(st.border);
            borders.len() - 1
        });
        let font = fonts.iter().position(|f| *f == fk).unwrap_or_else(|| {
            fonts.push(fk);
            fonts.len() - 1
        });
        let fill = match st.fill {
            None => 0,
            Some(c) => fills.iter().skip(2).position(|f| *f == Some(c)).map(|p| p + 2).unwrap_or_else(|| {
                fills.push(Some(c));
                fills.len() - 1
            }),
        };
        let code = st.fmt.code();
        let fmt = match code.as_str() {
            "General" => 0,
            "0" => 1,
            "0.00" => 2,
            "#,##0" => 3,
            "#,##0.00" => 4,
            "0%" => 9,
            "0.00%" => 10,
            "m/d/yyyy" => 14,
            _ => {
                164 + fmts.iter().position(|f| *f == code).unwrap_or_else(|| {
                    fmts.push(code.clone());
                    fmts.len() - 1
                }) as u32
            }
        };
        let key = XfKey { font, fill, border, fmt, align: st.align, wrap: st.wrap };
        xfs.iter().position(|x| *x == key).unwrap_or_else(|| {
            xfs.push(key);
            xfs.len() - 1
        })
    };

    let mut sheet_xml = Vec::new();
    for sh in &wb.sheets {
        let mut x = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">");
        if sh.freeze != (0, 0) {
            let (fr, fc) = sh.freeze;
            let pane = match (fr > 0, fc > 0) {
                (true, true) => "bottomRight",
                (true, false) => "bottomLeft",
                _ => "topRight",
            };
            x += "<sheetViews><sheetView workbookViewId=\"0\"><pane";
            if fc > 0 {
                x += &format!(" xSplit=\"{}\"", fc);
            }
            if fr > 0 {
                x += &format!(" ySplit=\"{}\"", fr);
            }
            x += &format!(" topLeftCell=\"{}\" activePane=\"{}\" state=\"frozen\"/></sheetView></sheetViews>", super::sheet::cell_name(fr, fc), pane);
        }
        if !sh.widths.is_empty() {
            x += "<cols>";
            for (c, w) in &sh.widths {
                x += &format!("<col min=\"{0}\" max=\"{0}\" width=\"{1:.2}\" customWidth=\"1\"/>", c + 1, w + 0.71);
            }
            x += "</cols>";
        }
        x += "<sheetData>";
        // Rows: cells with content plus formatted empty cells.
        let mut all: BTreeMap<(u32, u32), Option<&Cell>> = BTreeMap::new();
        for (k, c) in &sh.cells {
            all.insert(*k, Some(c));
        }
        for k in sh.styles.keys() {
            all.entry(*k).or_insert(None);
        }
        // Rows with a height of their own but nothing in them still get a row.
        let mut empty_rows: Vec<u32> = sh.heights.keys().copied().filter(|r| !all.keys().any(|k| k.0 == *r)).collect();
        empty_rows.reverse();
        let row_open = |x: &mut String, r: u32| {
            let custom = sh.heights.get(&r).copied();
            let h = custom.unwrap_or_else(|| auto_height(sh, r));
            if custom.is_some() {
                *x += &format!("<row r=\"{}\" ht=\"{}\" customHeight=\"1\">", r + 1, h);
            } else if h > super::sheet::ROW_POINTS + 0.4 {
                *x += &format!("<row r=\"{}\" ht=\"{:.1}\">", r + 1, h);
            } else {
                *x += &format!("<row r=\"{}\">", r + 1);
            }
        };
        let mut cur_row: Option<u32> = None;
        for ((r, c), cell) in &all {
            if cur_row != Some(*r) {
                if cur_row.is_some() {
                    x += "</row>";
                }
                while empty_rows.last().is_some_and(|e| e < r) {
                    let e = empty_rows.pop().unwrap();
                    row_open(&mut x, e);
                    x += "</row>";
                }
                row_open(&mut x, *r);
                cur_row = Some(*r);
            }
            let st = match cell {
                Some(cell) => cell.style.clone(),
                None => sh.styles.get(&(*r, *c)).cloned().unwrap_or_default(),
            };
            let s = xf_of(&st);
            let sattr = if s == 0 { String::new() } else { format!(" s=\"{}\"", s) };
            let name = super::sheet::cell_name(*r, *c);
            match cell.map(|c| &c.content) {
                None => x += &format!("<c r=\"{}\"{}/>", name, sattr),
                Some(Content::Num(n)) => x += &format!("<c r=\"{}\"{}><v>{}</v></c>", name, sattr, num_text(*n)),
                Some(Content::Bool(b)) => x += &format!("<c r=\"{}\"{} t=\"b\"><v>{}</v></c>", name, sattr, *b as u8),
                Some(Content::Text(t)) => {
                    x += &format!("<c r=\"{}\"{} t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>", name, sattr, escape(t))
                }
                Some(Content::Formula(f, _)) => {
                    let si = wb.sheets.iter().position(|q| core::ptr::eq(q, sh)).unwrap_or(0);
                    let (t, v) = match wb.values.get(&(si, *r, *c)) {
                        Some(Value::Num(n)) => ("", num_text(*n)),
                        Some(Value::Text(s)) => (" t=\"str\"", escape(s)),
                        Some(Value::Bool(b)) => (" t=\"b\"", format!("{}", *b as u8)),
                        Some(Value::Err(e)) => (" t=\"e\"", String::from(*e)),
                        _ => ("", String::new()),
                    };
                    let v = if v.is_empty() { String::new() } else { format!("<v>{}</v>", v) };
                    x += &format!("<c r=\"{}\"{}{}><f>{}</f>{}</c>", name, sattr, t, escape(f), v);
                }
            }
        }
        if cur_row.is_some() {
            x += "</row>";
        }
        while let Some(e) = empty_rows.pop() {
            row_open(&mut x, e);
            x += "</row>";
        }
        x += "</sheetData>";
        if !sh.merges.is_empty() {
            x += &format!("<mergeCells count=\"{}\">", sh.merges.len());
            for &(r0, c0, r1, c1) in &sh.merges {
                x += &format!("<mergeCell ref=\"{}:{}\"/>", super::sheet::cell_name(r0, c0), super::sheet::cell_name(r1, c1));
            }
            x += "</mergeCells>";
        }
        if !sh.charts.is_empty() {
            x += "<drawing r:id=\"rId1\"/>";
        }
        x += "</worksheet>";
        sheet_xml.push(x);
    }

    let mut styles = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">");
    if !fmts.is_empty() {
        styles += &format!("<numFmts count=\"{}\">", fmts.len());
        for (i, f) in fmts.iter().enumerate() {
            styles += &format!("<numFmt numFmtId=\"{}\" formatCode=\"{}\"/>", 164 + i, escape(f));
        }
        styles += "</numFmts>";
    }
    styles += &format!("<fonts count=\"{}\">", fonts.len());
    for (b, i, u, strike, size, c) in &fonts {
        styles += "<font>";
        if *b {
            styles += "<b/>";
        }
        if *i {
            styles += "<i/>";
        }
        if *strike {
            styles += "<strike/>";
        }
        if *u {
            styles += "<u/>";
        }
        styles += &format!("<sz val=\"{}\"/>", if *size == 0 { 11 } else { *size });
        if let Some(c) = c {
            styles += &format!("<color rgb=\"FF{:06X}\"/>", c);
        }
        styles += "<name val=\"Calibri\"/><family val=\"2\"/></font>";
    }
    styles += "</fonts>";
    styles += &format!("<fills count=\"{}\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill>", fills.len());
    for f in fills.iter().skip(2) {
        styles += &format!("<fill><patternFill patternType=\"solid\"><fgColor rgb=\"FF{:06X}\"/><bgColor indexed=\"64\"/></patternFill></fill>", f.unwrap_or(0xFFFFFF));
    }
    styles += &format!("</fills><borders count=\"{}\">", borders.len());
    for b in &borders {
        let side = |name: &str, bit: u8| if b & bit != 0 { format!("<{0} style=\"thin\"><color indexed=\"64\"/></{0}>", name) } else { format!("<{}/>", name) };
        styles += &format!("<border>{}{}{}{}<diagonal/></border>", side("left", 1), side("right", 4), side("top", 2), side("bottom", 8));
    }
    styles += "</borders>";
    styles += "<cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>";
    styles += &format!("<cellXfs count=\"{}\">", xfs.len());
    for x in &xfs {
        let mut a = format!("<xf numFmtId=\"{}\" fontId=\"{}\" fillId=\"{}\" borderId=\"{}\" xfId=\"0\"", x.fmt, x.font, x.fill, x.border);
        if x.border != 0 {
            a += " applyBorder=\"1\"";
        }
        if x.fmt != 0 {
            a += " applyNumberFormat=\"1\"";
        }
        if x.font != 0 {
            a += " applyFont=\"1\"";
        }
        if x.fill != 0 {
            a += " applyFill=\"1\"";
        }
        if x.align == 0 && !x.wrap {
            a += "/>";
        } else {
            let h = match x.align {
                -1 => " horizontal=\"left\"",
                1 => " horizontal=\"center\"",
                2 => " horizontal=\"right\"",
                _ => "",
            };
            let w = if x.wrap { " wrapText=\"1\"" } else { "" };
            a += &format!(" applyAlignment=\"1\"><alignment{}{}/></xf>", h, w);
        }
        styles += &a;
    }
    styles += "</cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>";

    let mut workbook = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>");
    let mut wrels = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
    let mut types = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>");
    for (i, sh) in wb.sheets.iter().enumerate() {
        workbook += &format!("<sheet name=\"{}\" sheetId=\"{}\" r:id=\"rId{}\"/>", escape(&sh.name), i + 1, i + 1);
        wrels += &format!("<Relationship Id=\"rId{0}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{0}.xml\"/>", i + 1);
        types += &format!("<Override PartName=\"/xl/worksheets/sheet{}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>", i + 1);
    }
    workbook += "</sheets><calcPr calcId=\"191029\" fullCalcOnLoad=\"1\"/></workbook>";
    let n = wb.sheets.len();
    wrels += &format!("<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/></Relationships>", n + 1);
    let root_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>";

    // Charts: a drawing per sheet that has any, a part per chart, and the links between.
    let mut extra: Vec<(String, String)> = Vec::new();
    let mut chart_no = 0;
    let mut drawing_no = 0;
    for (i, sh) in wb.sheets.iter().enumerate() {
        if sh.charts.is_empty() {
            continue;
        }
        drawing_no += 1;
        extra.push((format!("xl/worksheets/_rels/sheet{}.xml.rels", i + 1), format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing\" Target=\"../drawings/drawing{}.xml\"/></Relationships>", drawing_no)));
        extra.push((format!("xl/drawings/drawing{}.xml", drawing_no), super::chart::drawing_xml(&sh.charts)));
        let mut drels = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
        types_extra_drawing(&mut types, drawing_no);
        for (k, ch) in sh.charts.iter().enumerate() {
            chart_no += 1;
            drels += &format!("<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart\" Target=\"../charts/chart{}.xml\"/>", k + 1, chart_no);
            extra.push((format!("xl/charts/chart{}.xml", chart_no), super::chart::chart_xml(ch)));
            types += &format!("<Override PartName=\"/xl/charts/chart{}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.drawingml.chart+xml\"/>", chart_no);
        }
        drels += "</Relationships>";
        extra.push((format!("xl/drawings/_rels/drawing{}.xml.rels", drawing_no), drels));
    }
    types += "</Types>";
    let names: Vec<String> = (1..=n).map(|i| format!("xl/worksheets/sheet{}.xml", i)).collect();
    let mut files: Vec<(&str, &[u8])> = Vec::from([
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", root_rels.as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", wrels.as_bytes()),
        ("xl/styles.xml", styles.as_bytes()),
    ]);
    for (i, x) in sheet_xml.iter().enumerate() {
        files.push((names[i].as_str(), x.as_bytes()));
    }
    for (name, body) in &extra {
        files.push((name.as_str(), body.as_bytes()));
    }
    zip::write(&files)
}

fn types_extra_drawing(types: &mut String, n: usize) {
    *types += &format!("<Override PartName=\"/xl/drawings/drawing{}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.drawing+xml\"/>", n);
}

/// A number as Excel stores it (shortest round-trip form).
fn num_text(n: f64) -> String {
    if n == libm::trunc(n) && libm::fabs(n) < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{}", n)
    }
}

// ---- CSV ------------------------------------------------------------------------------

pub fn read_csv(bytes: &[u8]) -> Workbook {
    let text = String::from_utf8_lossy(bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    // Semicolon-separated files (common in Europe) if the first line has more ; than ,
    let first = text.lines().next().unwrap_or("");
    let sep = if first.matches(';').count() > first.matches(',').count() { ';' } else { ',' };
    let mut wb = Workbook::new();
    let (mut r, mut c) = (0u32, 0u32);
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    let mut was_quoted = false;
    let put = |wb: &mut Workbook, r: u32, c: u32, f: &str, was_quoted: bool| {
        if f.is_empty() {
            return;
        }
        if was_quoted {
            wb.sheets[0].cells.insert((r, c), Cell { content: Content::Text(String::from(f)), style: Style::default() });
        } else {
            wb.set_input(0, r, c, f.trim_start_matches('='));
        }
    };
    while let Some(ch) = chars.next() {
        if quoted {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    field.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                field.push(ch);
            }
            continue;
        }
        match ch {
            '"' if field.is_empty() => {
                quoted = true;
                was_quoted = true;
            }
            c2 if c2 == sep => {
                put(&mut wb, r, c, &field, was_quoted);
                field.clear();
                was_quoted = false;
                c += 1;
            }
            '\r' => {}
            '\n' => {
                put(&mut wb, r, c, &field, was_quoted);
                field.clear();
                was_quoted = false;
                r += 1;
                c = 0;
            }
            other => field.push(other),
        }
    }
    put(&mut wb, r, c, &field, was_quoted);
    wb.recalc();
    wb
}

/// The first sheet's shown values as CSV.
pub fn write_csv(wb: &Workbook) -> Vec<u8> {
    let mut out = String::new();
    if let Some((rows, cols)) = wb.sheets[0].extent() {
        for r in 0..=rows {
            for c in 0..=cols {
                if c > 0 {
                    out.push(',');
                }
                let v = wb.display(0, r, c);
                if v.contains(',') || v.contains('"') || v.contains('\n') {
                    out.push('"');
                    out.push_str(&v.replace('"', "\"\""));
                    out.push('"');
                } else {
                    out.push_str(&v);
                }
            }
            out.push_str("\r\n");
        }
    }
    out.into_bytes()
}
