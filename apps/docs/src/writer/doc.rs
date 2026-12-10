//! Writer's document: paragraphs of characters, each character with its own style, and
//! paragraph settings (alignment, lists, headings, contents entries); pictures, equations
//! and fields (the page number, the number of pages, today's date, a sum in a table) held
//! in the text as single characters; a header and a footer. Layout breaks it into lines and
//! pages in 1/64-point units using the fonts' own measurements, so the screen, printing and
//! PDFs all break lines in exactly the same places.

use alloc::vec;
use alloc::vec::Vec;

use crate::font::{Face, FONTS};
use crate::gfx::rgb;

/// Page break (a paragraph holding just this starts a new page).
pub const PAGE_BREAK: char = '\u{0C}';

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Style {
    pub serif: bool,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// Size in half points (22 = 11 pt).
    pub size: u16,
    pub color: u32,
    /// Highlight colour, or None.
    pub highlight: Option<u32>,
    /// A picture (image number + 1) shown in place of this character (U+FFFC), or 0.
    pub img: u16,
    /// Raised (1, superscript) or lowered (-1, subscript), smaller.
    pub vert: i8,
    /// A field (number + 1 in `Doc::fields`) shown in place of this character (FIELD), or 0.
    pub field: u16,
    /// An equation (number + 1 in `Doc::equations`) shown in place of this character
    /// (EQUATION), or 0.
    pub eq: u16,
}

impl Style {
    pub const NORMAL: Style = Style { serif: false, bold: false, italic: false, underline: false, strike: false, size: 22, color: 0, highlight: None, img: 0, vert: 0, field: 0, eq: 0 };
    pub fn face(&self) -> Face {
        Face::new(self.serif, self.bold, self.italic)
    }
    /// The size letters are drawn at, in half points (smaller when raised or lowered).
    pub fn drawn_size(&self) -> u16 {
        if self.vert != 0 { (self.size * 13 / 20).max(2) } else { self.size }
    }
    /// How far the baseline moves up for superscript (down: negative), 1/64 pt.
    pub fn rise64(&self) -> i32 {
        match self.vert {
            1 => self.size as i32 * 32 * 33 / 100,
            -1 => -(self.size as i32 * 32 * 14 / 100),
            _ => 0,
        }
    }
    /// The same style for plain text after an object (picture, field, equation).
    pub fn plain(mut self) -> Style {
        self.img = 0;
        self.field = 0;
        self.eq = 0;
        self
    }
}

/// The character a field stands in for (its result is shown).
pub const FIELD: char = '\u{E000}';
/// The character an equation stands in for.
pub const EQUATION: char = '\u{E001}';

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum List {
    None,
    Bullet,
    Number,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Block {
    Normal,
    Title,
    H1,
    H2,
    H3,
}

impl Block {
    pub const ALL: [Block; 5] = [Block::Normal, Block::Title, Block::H1, Block::H2, Block::H3];
    pub fn name(self) -> &'static str {
        match self {
            Block::Normal => "Normal text",
            Block::Title => "Title",
            Block::H1 => "Heading 1",
            Block::H2 => "Heading 2",
            Block::H3 => "Heading 3",
        }
    }
    /// The character style this kind of paragraph starts with.
    pub fn style(self, base: Style) -> Style {
        let s = Style { bold: false, italic: false, underline: false, strike: false, highlight: None, ..base };
        match self {
            Block::Normal => Style { size: 22, color: 0, ..s },
            Block::Title => Style { size: 52, color: rgb(20, 30, 50), ..s },
            Block::H1 => Style { size: 32, bold: true, color: rgb(30, 70, 140), ..s },
            Block::H2 => Style { size: 26, bold: true, color: rgb(30, 70, 140), ..s },
            Block::H3 => Style { size: 24, bold: true, color: rgb(50, 60, 80), ..s },
        }
    }
    /// Space above, in points.
    pub fn space_before(self) -> i32 {
        match self {
            Block::Normal => 0,
            Block::Title => 0,
            Block::H1 => 18,
            Block::H2 => 12,
            Block::H3 => 10,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PStyle {
    pub align: Align,
    pub list: List,
    pub block: Block,
    /// Indent level (0.5 inch each).
    pub indent: u8,
    /// Space after, in points.
    pub after: u16,
    /// Line spacing in percent.
    pub line: u16,
    /// An entry of the table of contents (made from the headings; `indent` is its level).
    pub toc: bool,
}

impl PStyle {
    pub const NORMAL: PStyle = PStyle { align: Align::Left, list: List::None, block: Block::Normal, indent: 0, after: 8, line: 100, toc: false };
}

#[derive(Clone, Debug)]
pub struct Para {
    pub text: Vec<char>,
    pub st: Vec<Style>,
    pub p: PStyle,
    /// Style for an empty paragraph (and for typing at its start).
    pub end: Style,
    /// A table row: its cells are separated by tabs.
    pub row: Option<Row>,
}

impl Para {
    pub fn new(p: PStyle, end: Style) -> Para {
        Para { text: Vec::new(), st: Vec::new(), p, end, row: None }
    }
    pub fn is_page_break(&self) -> bool {
        self.text.len() == 1 && self.text[0] == PAGE_BREAK
    }
    /// The style at position i (of the character before it, or the paragraph's).
    pub fn style_at(&self, i: usize) -> Style {
        if i > 0 && i <= self.st.len() {
            self.st[i - 1]
        } else if !self.st.is_empty() {
            self.st[0]
        } else {
            self.end
        }
    }
}

#[derive(Clone)]
pub struct Doc {
    pub paras: Vec<Para>,
    /// Page size and margins, in points.
    pub page_w: i32,
    pub page_h: i32,
    pub margin: [i32; 4], // left, top, right, bottom
    /// Pictures, referred to by Style::img.
    pub images: Vec<DocImage>,
    /// Fields' codes, referred to by Style::field: "PAGE", "NUMPAGES", "DATE", or a formula
    /// for a table ("=SUM(ABOVE)", "=B2*C2").
    pub fields: Vec<alloc::string::String>,
    /// Equations as typed (`eq`), referred to by Style::eq.
    pub equations: Vec<alloc::string::String>,
    /// The line at the top and at the bottom of every page (fields in them: page numbers).
    pub header: Option<Para>,
    pub footer: Option<Para>,
}

impl Doc {
    pub fn new() -> Doc {
        Doc { paras: vec![Para::new(PStyle::NORMAL, Style::NORMAL)], page_w: 612, page_h: 792, margin: [72, 72, 72, 72], images: Vec::new(), fields: Vec::new(), equations: Vec::new(), header: None, footer: None }
    }

    pub fn plain_text(&self) -> alloc::string::String {
        let mut s = alloc::string::String::new();
        for (i, p) in self.paras.iter().enumerate() {
            if i > 0 {
                s.push('\n');
            }
            for (k, &c) in p.text.iter().enumerate() {
                match c {
                    PAGE_BREAK => {}
                    FIELD => s.push_str(&self.field_text(p.st[k].field, 0, 1, i, k)),
                    EQUATION => s.push_str(self.equations.get(p.st[k].eq as usize - 1).map(|e| e.as_str()).unwrap_or("")),
                    c => s.push(c),
                }
            }
        }
        s
    }

    /// What a field shows: on page `page` (from 0) of `pages`; `para` and `at` say where it is
    /// (a table formula works on its table).
    pub fn field_text(&self, field: u16, page: usize, pages: usize, para: usize, at: usize) -> alloc::string::String {
        let Some(code) = self.fields.get((field as usize).wrapping_sub(1)) else { return alloc::string::String::new() };
        let c = code.trim();
        let word = c.split_whitespace().next().unwrap_or("").to_ascii_uppercase();
        match word.as_str() {
            "PAGE" => alloc::format!("{}", page + 1),
            "NUMPAGES" | "SECTIONPAGES" => alloc::format!("{}", pages.max(1)),
            "DATE" | "CREATEDATE" | "SAVEDATE" | "PRINTDATE" | "TIME" => {
                let (y, m, d) = crate::rtc::date();
                const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
                alloc::format!("{} {} {}", d, MONTHS[(m as usize).clamp(1, 12) - 1], y)
            }
            _ if c.starts_with('=') => self.table_formula(&c[1..], para, at, 0),
            _ => alloc::string::String::new(),
        }
    }

    /// A formula in a table cell, as Word's: cells named as in a spreadsheet (A1 is the top
    /// left), ABOVE, BELOW, LEFT and RIGHT for the numbers in a line from this cell, and any
    /// function the spreadsheet knows. Worked out by the spreadsheet's own engine.
    fn table_formula(&self, f: &str, para: usize, at: usize, depth: u32) -> alloc::string::String {
        let Some(table) = self.paras.get(para).and_then(|p| p.row.as_ref()).map(|r| r.table) else {
            // Outside a table: just the sum itself (=2*21).
            let wb = crate::doc::sheet::Workbook::new();
            return crate::doc::formula::eval_text(&wb, 0, f);
        };
        if depth > 4 {
            return alloc::string::String::from("#CYCLE!");
        }
        let mut first = para;
        while first > 0 && self.paras[first - 1].row.as_ref().map(|r| r.table) == Some(table) {
            first -= 1;
        }
        let mut last = para;
        while self.paras.get(last + 1).and_then(|p| p.row.as_ref()).map(|r| r.table) == Some(table) {
            last += 1;
        }
        // Each cell's text (a cell's own formula worked out first), and this cell's place.
        let mut wb = crate::doc::sheet::Workbook::new();
        let (mut here_r, mut here_c) = (0u32, 0u32);
        for (ri, pi) in (first..=last).enumerate() {
            let p = &self.paras[pi];
            let (mut col, mut cell) = (0u32, alloc::string::String::new());
            for k in 0..=p.text.len() {
                if pi == para && k == at {
                    here_r = ri as u32;
                    here_c = col;
                }
                let ch = p.text.get(k).copied();
                match ch {
                    Some('\t') | None => {
                        let t = cell.trim().replace(',', "");
                        if !t.is_empty() {
                            wb.set_input(0, ri as u32, col, &t);
                        }
                        cell.clear();
                        col += 1;
                    }
                    Some(FIELD) if !(pi == para && k == at) => {
                        let st = p.st[k];
                        let code = self.fields.get((st.field as usize).wrapping_sub(1)).cloned().unwrap_or_default();
                        if let Some(inner) = code.trim().strip_prefix('=') {
                            cell.push_str(&self.table_formula(inner, pi, k, depth + 1));
                        }
                    }
                    Some(FIELD) => {}
                    Some(c) if c != EQUATION && c != PICTURE => cell.push(c),
                    _ => {}
                }
            }
        }
        wb.recalc();
        // ABOVE and the like: the numbers in a line from this cell up to the first cell that
        // isn't one.
        let num = |r: u32, c: u32| matches!(wb.value(0, r, c), crate::doc::sheet::Value::Num(_));
        let run = |dr: i64, dc: i64| -> alloc::string::String {
            let (mut r, mut c) = (here_r as i64 + dr, here_c as i64 + dc);
            let (mut r1, mut c1) = (-1i64, -1i64);
            let (mut r0, mut c0) = (r, c);
            while r >= 0 && c >= 0 && r < 64 && c < 64 && num(r as u32, c as u32) {
                if r1 < 0 {
                    r1 = r;
                    c1 = c;
                }
                r0 = r;
                c0 = c;
                r += dr;
                c += dc;
            }
            if r1 < 0 {
                // Nothing there: an empty cell far away (adds up to 0).
                return alloc::string::String::from("Z999");
            }
            let a = crate::doc::sheet::cell_name(r0.min(r1) as u32, c0.min(c1) as u32);
            let b = crate::doc::sheet::cell_name(r0.max(r1) as u32, c0.max(c1) as u32);
            alloc::format!("{}:{}", a, b)
        };
        let mut g = alloc::string::String::new();
        let up = f.to_ascii_uppercase();
        let mut i = 0;
        let chars: Vec<char> = up.chars().collect();
        let orig: Vec<char> = f.chars().collect();
        while i < chars.len() {
            let rest: alloc::string::String = chars[i..].iter().collect();
            let word_start = i == 0 || !chars[i - 1].is_ascii_alphanumeric();
            let mut hit = false;
            for (w, dr, dc) in [("ABOVE", -1i64, 0i64), ("BELOW", 1, 0), ("LEFT", 0, -1), ("RIGHT", 0, 1)] {
                if word_start && rest.starts_with(w) && !chars.get(i + w.len()).is_some_and(|c| c.is_ascii_alphanumeric()) {
                    g.push_str(&run(dr, dc));
                    i += w.len();
                    hit = true;
                    break;
                }
            }
            if !hit {
                g.push(orig[i]);
                i += 1;
            }
        }
        let v = crate::doc::formula::eval_text(&wb, 0, &g);
        // Whole numbers with thousands commas, as Word shows a sum.
        match v.parse::<f64>() {
            Ok(n) if n == libm::trunc(n) && n.abs() < 1e15 => {
                let digits = alloc::format!("{}", n.abs() as i64);
                let mut out = alloc::string::String::new();
                for (k, ch) in digits.chars().enumerate() {
                    if k > 0 && (digits.len() - k) % 3 == 0 {
                        out.push(',');
                    }
                    out.push(ch);
                }
                if n < 0.0 { alloc::format!("-{}", out) } else { out }
            }
            _ => v,
        }
    }

    /// The headings a table of contents lists: (paragraph, level from 0, text).
    pub fn headings(&self) -> Vec<(usize, u8, alloc::string::String)> {
        self.paras
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.p.toc && p.row.is_none())
            .filter_map(|(i, p)| {
                let level = match p.p.block {
                    Block::H1 => 0,
                    Block::H2 => 1,
                    Block::H3 => 2,
                    _ => return None,
                };
                let t: alloc::string::String = p.text.iter().filter(|c| !matches!(**c, FIELD | EQUATION | PICTURE | PAGE_BREAK)).collect::<alloc::string::String>().trim().into();
                (!t.is_empty()).then_some((i, level, t))
            })
            .collect()
    }
}

/// One laid-out line.
#[derive(Clone)]
pub struct Line {
    pub para: usize,
    pub start: usize,
    pub end: usize,
    pub page: usize,
    /// Left edge of the text and top of the line within the page, 1/64 pt.
    pub x: i32,
    pub y: i32,
    pub h: i32,
    /// Baseline below the top.
    pub base: i32,
    /// Where each character starts (relative to x), plus the end: end - start + 1 entries.
    pub xs: Vec<i32>,
    /// The list marker ("•", "3.") to draw left of the first line, at this x.
    pub marker: Option<(alloc::string::String, i32)>,
    /// In a table: the cell's left and right edges (1/64 pt from the left margin).
    pub cell: Option<(i32, i32)>,
}

pub struct Layout {
    pub lines: Vec<Line>,
    pub pages: usize,
    /// Table cell borders: (page, x, y, w, h) in 1/64 pt from the margins.
    pub boxes: Vec<(usize, i32, i32, i32, i32)>,
    /// Equations laid out, by (equation, size in half points).
    pub eqs: alloc::collections::BTreeMap<(u16, u16), super::eq::Boxed>,
}

impl Layout {
    pub fn eq(&self, st: &Style) -> Option<&super::eq::Boxed> {
        self.eqs.get(&(st.eq, st.size))
    }
}

/// Width of a character in 1/64 pt.
pub fn adv64(f: &mut crate::font::Fonts, st: &Style, ch: char) -> i32 {
    let face = st.face();
    let (upem, ..) = f.vmetrics(face);
    let ch = if ch == '\t' { ' ' } else { ch };
    let u = f.char_units(face, ch);
    (u as i64 * st.drawn_size() as i64 * 32 / upem as i64) as i32
}

/// Width of a string in 1/64 pt.
pub fn str64(f: &mut crate::font::Fonts, st: &Style, s: &str) -> i32 {
    s.chars().map(|c| adv64(f, st, c)).sum()
}

/// The pieces of a header or footer line on a page: (x from the left margin, text, style),
/// fields worked out for that page, placed for the line's alignment within `width`.
pub fn band(doc: &Doc, p: &Para, page: usize, pages: usize, width: i32) -> Vec<(i32, alloc::string::String, Style)> {
    let mut f = FONTS.lock();
    let mut out = Vec::new();
    let mut x = 0;
    for (k, &ch) in p.text.iter().enumerate() {
        let st = p.st[k];
        let t = match ch {
            FIELD => doc.field_text(st.field, page, pages, usize::MAX, k),
            '\t' => {
                x += TAB64 - x % TAB64;
                continue;
            }
            '\n' | PAGE_BREAK | PICTURE | EQUATION => continue,
            c => alloc::string::String::from(c),
        };
        let w = str64(&mut f, &st, &t);
        out.push((x, t, st));
        x += w;
    }
    let shift = match p.p.align {
        Align::Center => (width - x) / 2,
        Align::Right => width - x,
        _ => 0,
    };
    for o in out.iter_mut() {
        o.0 += shift;
    }
    out
}

/// Ascent and descent (positive) of a style, 1/64 pt.
pub fn vert64(f: &mut crate::font::Fonts, st: &Style) -> (i32, i32) {
    let (upem, asc, desc, _) = f.vmetrics(st.face());
    let k = st.size as i64 * 32;
    ((asc as i64 * k / upem as i64) as i32, (desc as i64 * k / upem as i64) as i32)
}

const TAB64: i32 = 36 * 64; // half-inch tab stops

/// Break characters s..e of a paragraph into lines no wider than `width` (1/64 pt).
/// In table rows a tab ends a cell and takes no room. A justified paragraph's lines are
/// chosen for the whole paragraph at once (`math::linebreak`), so its spaces come out even.
fn break_lines(p: &Para, adv: &[i32], s: usize, e: usize, width: i32, cells: bool) -> Vec<(usize, usize)> {
    if p.p.align == Align::Justify && !cells {
        if let Some(b) = break_justified(p, adv, s, e, width) {
            return b;
        }
    }
    let mut breaks: Vec<(usize, usize)> = Vec::new();
    let mut start = s;
    while start < e || breaks.is_empty() {
        let mut w = 0;
        let mut i = start;
        let mut last_space: Option<usize> = None;
        while i < e {
            let ch = p.text[i];
            if ch == '\n' {
                i += 1;
                break;
            }
            let a = if ch == '\t' {
                if cells {
                    0
                } else {
                    TAB64 - (w % TAB64)
                }
            } else {
                adv[i]
            };
            if w + a > width && i > start && ch != ' ' && !(cells && ch == '\t') {
                if let Some(sp) = last_space {
                    i = sp + 1;
                }
                break;
            }
            if ch == ' ' {
                last_space = Some(i);
            }
            w += a;
            i += 1;
        }
        breaks.push((start, i));
        if i >= e {
            break;
        }
        start = i;
    }
    breaks
}

/// A justified paragraph's lines, broken at spaces (Knuth and Plass): None where it has
/// tabs or line breaks, or a word wider than the line (broken as usual then).
fn break_justified(p: &Para, adv: &[i32], s: usize, e: usize, width: i32) -> Option<Vec<(usize, usize)>> {
    use crate::math::linebreak::{breaks, Item, FORCE, NEVER};
    if e <= s || p.text[s..e].iter().any(|&c| c == '\t' || c == '\n') {
        return None;
    }
    // Words and the spaces after them: (first, end) of each run of characters.
    let mut items = Vec::new();
    let mut ends = Vec::new(); // the character after each item
    let mut i = s;
    while i < e {
        let space = p.text[i] == ' ';
        let mut j = i;
        let mut w = 0;
        while j < e && (p.text[j] == ' ') == space {
            w += adv[j];
            j += 1;
        }
        if space {
            if !items.is_empty() {
                let w = w as f32;
                items.push(Item::Glue { w, stretch: w / 2.0, shrink: w / 3.0 });
                ends.push(j);
            }
        } else {
            if w > width {
                return None;
            }
            items.push(Item::Box(w as f32));
            ends.push(j);
        }
        i = j;
    }
    // (A paragraph ending in spaces: they don't count.)
    if matches!(items.last(), Some(Item::Glue { .. })) {
        items.pop();
        ends.pop();
    }
    if items.is_empty() {
        return None;
    }
    items.push(Item::Penalty { w: 0.0, cost: NEVER, flagged: false });
    items.push(Item::Glue { w: 0.0, stretch: 1e6, shrink: 0.0 });
    items.push(Item::Penalty { w: 0.0, cost: FORCE, flagged: false });
    let chosen = breaks(&items, &|_| width as f32, 2.0)?;
    let mut out = Vec::new();
    let mut start = s;
    for l in &chosen {
        let end = if l.end + 1 >= items.len() || l.end >= ends.len() { e } else { ends[l.end] };
        out.push((start, end));
        start = end;
    }
    if let Some(last) = out.last_mut() {
        last.1 = e;
    }
    Some(out)
}

/// Height, baseline and character positions of one line (before alignment).
fn line_metrics(f: &mut crate::font::Fonts, doc: &Doc, eqs: &alloc::collections::BTreeMap<(u16, u16), super::eq::Boxed>, p: &Para, adv: &[i32], s: usize, e: usize, cells: bool, width: i32) -> (i32, i32, Vec<i32>) {
    let (mut asc, mut desc) = vert64(f, &p.style_at(s));
    for i in s..e {
        let st = &p.st[i];
        let (a, d) = match (doc.image_of(st), eqs.get(&(st.eq, st.size))) {
            (Some(im), _) => (im.h * 64, 0),
            (_, Some(b)) if p.text[i] == EQUATION => ((b.asc * 64.0) as i32, (b.desc * 64.0) as i32),
            _ => {
                let (a, d) = vert64(f, st);
                // Raised letters reach higher, lowered ones lower.
                let r = st.rise64();
                (a.max(a * 13 / 20 + r), d.max(d * 13 / 20 - r))
            }
        };
        asc = asc.max(a);
        desc = desc.max(d);
    }
    let h = (asc + desc) * p.p.line as i32 / 100;
    let mut xs = Vec::with_capacity(e - s + 1);
    let mut x = 0;
    for i in s..e {
        xs.push(x);
        let ch = p.text[i];
        x += if ch == '\t' {
            if cells {
                0
            } else if p.p.toc {
                // A contents line: what follows the tab (the page number) ends at the margin.
                let rest: i32 = (i + 1..e).filter(|&k| !matches!(p.text[k], '\n' | ' ')).map(|k| adv[k]).sum();
                (width - x - rest).max(TAB64 / 4)
            } else {
                TAB64 - (x % TAB64)
            }
        } else if ch == '\n' {
            0
        } else {
            adv[i]
        };
    }
    xs.push(x);
    (h, asc, xs)
}

/// Shift (and for justified text, spread) a line's positions for its alignment.
fn align_line(p: &Para, s: usize, e: usize, xs: &mut [i32], width: i32, last: bool) -> i32 {
    let mut vis_end = e;
    while vis_end > s && matches!(p.text[vis_end - 1], ' ' | '\n' | '\t') {
        vis_end -= 1;
    }
    let used = xs[vis_end - s];
    let slack = (width - used).max(0);
    // Justified: the spaces spread to fill the line, or squeezed where the line was chosen a
    // little tight (the paragraph's lines are chosen together, `break_justified`); the last
    // line only squeezed.
    let room = width - used;
    if p.p.align == Align::Justify && (!last || room < 0) {
        let spaces = (s..vis_end).filter(|&i| p.text[i] == ' ').count() as i32;
        if spaces > 0 {
            let mut extra = 0;
            let mut seen = 0;
            for i in s..e {
                xs[i - s] += extra;
                if p.text[i] == ' ' && i < vis_end {
                    seen += 1;
                    extra = room * seen / spaces;
                }
            }
            let l = xs.len() - 1;
            xs[l] += extra;
        }
    }
    match p.p.align {
        Align::Center => slack / 2,
        Align::Right => slack,
        _ => 0,
    }
}

/// Where a table row's cells are: (start, end) character ranges (a cell's tab is the last
/// character of its range) and column (x, width) in 1/64 pt.
pub fn row_cells(p: &Para, content_w: i32) -> Vec<((usize, usize), (i32, i32))> {
    let Some(row) = &p.row else { return Vec::new() };
    let mut ranges = Vec::new();
    let mut s = 0;
    for (i, &ch) in p.text.iter().enumerate() {
        if ch == '\t' {
            ranges.push((s, i + 1));
            s = i + 1;
        }
    }
    ranges.push((s, p.text.len()));
    let n = ranges.len();
    let mut widths: Vec<i32> = (0..n).map(|k| row.widths.get(k).copied().unwrap_or(0).max(0) * 64).collect();
    if widths.iter().any(|&w| w < 18 * 64) {
        widths = alloc::vec![content_w / n as i32; n];
    }
    let total: i32 = widths.iter().sum();
    if total > content_w {
        for w in widths.iter_mut() {
            *w = (*w as i64 * content_w as i64 / total as i64) as i32;
        }
    }
    let mut x = 0;
    ranges
        .into_iter()
        .zip(widths)
        .map(|(r, w)| {
            let c = (r, (x, w));
            x += w;
            c
        })
        .collect()
}

const CELL_PAD: i32 = 5 * 64;

pub fn layout(doc: &Doc) -> Layout {
    // Equations first (laying them out measures text: the fonts are free until then).
    let mut eqs = alloc::collections::BTreeMap::new();
    for p in doc.paras.iter() {
        for (k, &ch) in p.text.iter().enumerate() {
            let st = p.st[k];
            if ch == EQUATION && st.eq > 0 {
                if let Some(src) = doc.equations.get(st.eq as usize - 1) {
                    eqs.entry((st.eq, st.size)).or_insert_with(|| super::eq::typeset(src, st.size as f32 / 2.0));
                }
            }
        }
    }
    let mut f = FONTS.lock();
    let content_w = (doc.page_w - doc.margin[0] - doc.margin[2]) * 64;
    let content_h = (doc.page_h - doc.margin[1] - doc.margin[3]) * 64;
    let mut lines: Vec<Line> = Vec::new();
    let mut boxes = Vec::new();
    let mut page = 0;
    let mut y = 0i32;
    let mut number = 0u32;
    for (pi, p) in doc.paras.iter().enumerate() {
        if p.is_page_break() {
            let (a, d) = vert64(&mut f, &p.style_at(0));
            lines.push(Line { para: pi, start: 0, end: 1, page, x: 0, y, h: a + d, base: a, xs: vec![0, 0], marker: None, cell: None });
            page += 1;
            y = 0;
            continue;
        }
        // Character advances (a field as wide as what it shows, an equation as its box).
        let n = p.text.len();
        let mut adv: Vec<i32> = Vec::with_capacity(n);
        for i in 0..n {
            let st = &p.st[i];
            adv.push(match (doc.image_of(st), p.text[i]) {
                (Some(im), _) => im.w * 64,
                (_, FIELD) => str64(&mut f, st, &doc.field_text(st.field, page, page + 1, pi, i)),
                (_, EQUATION) => eqs.get(&(st.eq, st.size)).map_or(0, |b: &super::eq::Boxed| (b.w * 64.0) as i32),
                (_, ch) => adv64(&mut f, st, ch),
            });
        }
        if p.row.is_some() {
            number = 0;
            // A table row: each cell wraps within its column; the row is as tall as its
            // tallest cell, and moves to the next page whole.
            let cells = row_cells(p, content_w);
            let mut cell_lines = Vec::new();
            let mut row_h = 0;
            for &((s, e), (cx, cw)) in &cells {
                let inner = (cw - 2 * CELL_PAD).max(18 * 64);
                let br = break_lines(p, &adv, s, e, inner, true);
                let nb = br.len();
                let mut cy = 0;
                for (k, &(ls, le)) in br.iter().enumerate() {
                    let (h, base, mut xs) = line_metrics(&mut f, doc, &eqs, p, &adv, ls, le, true, inner);
                    let last = k + 1 == nb || (le > ls && p.text[le - 1] == '\n');
                    let shift = align_line(p, ls, le, &mut xs, inner, last);
                    cell_lines.push((ls, le, cx + CELL_PAD + shift, cy, h, base, xs, (cx, cx + cw)));
                    cy += h;
                }
                row_h = row_h.max(cy);
            }
            let row_h = row_h + 2 * CELL_PAD;
            if y + row_h > content_h && y > 0 {
                page += 1;
                y = 0;
            }
            for (ls, le, x, cy, h, base, xs, cell) in cell_lines {
                lines.push(Line { para: pi, start: ls, end: le, page, x, y: y + CELL_PAD + cy, h, base, xs, marker: None, cell: Some(cell) });
            }
            for &(_, (cx, cw)) in &cells {
                boxes.push((page, cx, y, cw, row_h));
            }
            y += row_h;
            // Space after the table.
            let next_same = doc.paras.get(pi + 1).and_then(|q| q.row.as_ref()).map(|r| r.table) == p.row.as_ref().map(|r| r.table);
            if !next_same {
                y += 10 * 64;
            }
            continue;
        }
        number = if p.p.list == List::Number { number + 1 } else { 0 };
        let indent = if p.p.toc { p.p.indent as i32 * 14 * 64 } else { p.p.indent as i32 * 36 * 64 + if p.p.list != List::None { 18 * 64 } else { 0 } };
        let width = (content_w - indent).max(72 * 64);
        let before = p.p.block.space_before() * 64;
        if y > 0 {
            y += before;
        }
        let breaks = break_lines(p, &adv, 0, n, width, false);
        let marker = match p.p.list {
            List::None => None,
            List::Bullet => Some(alloc::string::String::from(if p.p.indent % 2 == 1 { "\u{2013}" } else { "\u{2022}" })),
            List::Number => Some(alloc::format!("{}.", number)),
        };
        let nb = breaks.len();
        for (k, &(s, e)) in breaks.iter().enumerate() {
            let (h, base, mut xs) = line_metrics(&mut f, doc, &eqs, p, &adv, s, e, false, width);
            if y + h > content_h && y > 0 {
                page += 1;
                y = 0;
            }
            let last = k + 1 == nb || (e > s && p.text[e - 1] == '\n');
            let shift = align_line(p, s, e, &mut xs, width, last);
            let mk = if k == 0 { marker.clone().map(|m| (m, indent - 18 * 64)) } else { None };
            lines.push(Line { para: pi, start: s, end: e, page, x: indent + shift, y, h, base, xs, marker: mk, cell: None });
            y += h;
        }
        y += p.p.after as i32 * 64;
    }
    Layout { lines, pages: page + 1, boxes, eqs }
}

impl Layout {
    /// The line holding position (para, i). At a soft break the position belongs to the
    /// start of the next line.
    pub fn line_of(&self, para: usize, i: usize) -> usize {
        let mut best = 0;
        for (k, l) in self.lines.iter().enumerate() {
            if l.para == para {
                if i >= l.start && i < l.end {
                    return k;
                }
                if i >= l.start {
                    best = k;
                }
            } else if l.para > para {
                break;
            }
        }
        best
    }
}

/// A picture in a document: the file's bytes and its size on the page (points).
#[derive(Clone)]
pub struct DocImage {
    pub data: Vec<u8>,
    /// "png", "jpeg", ... (kept as-is when saving).
    pub ext: alloc::string::String,
    pub w: i32,
    pub h: i32,
}

/// The character that stands for a picture.
pub const PICTURE: char = '\u{FFFC}';

impl Doc {
    pub fn image_of(&self, st: &Style) -> Option<&DocImage> {
        if st.img == 0 {
            None
        } else {
            self.images.get(st.img as usize - 1)
        }
    }
}

/// A table row: which table it's in, and its column widths in points.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub table: u32,
    pub widths: Vec<i32>,
}
