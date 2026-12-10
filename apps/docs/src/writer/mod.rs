//! Writer: a word processor in the spirit of Word. Pages on screen as they'll print, fonts
//! (Sans and Serif) in any size, bold/italic/underline/strike, superscript and subscript,
//! colours and highlighting, headings, alignment, bullets and numbering, indents, line
//! spacing, page breaks, undo, find and replace (the Home tab); pictures, tables, equations,
//! page numbers, dates and a table of contents that keeps itself up to date (Insert); paper
//! size, turning the page sideways, margins, a header and a footer (Page); rows and columns
//! put in and taken out, and sums in tables worked out by the spreadsheet's engine (Table).
//! Opens and saves Word files (.docx), opens plain text, prints and saves as PDF.

pub mod doc;
pub mod docx;
pub mod eq;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;
use spin::Mutex;

use crate::docshell::{DocEditor, EdAction, Kind, DIM, INK};
use crate::gfx::{rgb, text_width, Canvas, Rect, Size};
use crate::keys::{self, Key, Keys};
use crate::print::Paper;
use doc::{Align, Block, Doc, Layout, List, PStyle, Para, Style, EQUATION, FIELD, PAGE_BREAK};

const ACCENT: u32 = rgb(43, 87, 184);
const STATUS_H: i32 = 28;
const GAP: i32 = 24;

fn icon(c: &mut Canvas, x: i32, y: i32) {
    c.round_rect(x, y, 26, 28, 4, ACCENT);
    c.text_centered(x + 13, y + 6, "W", Size::Small, true, rgb(255, 255, 255));
}

pub static KIND: Kind = Kind {
    app: "Writer",
    list_title: "Writer documents",
    new_label: "New document",
    exts: crate::docapps::WRITER,
    save_ext: "docx",
    keeps: crate::docapps::WRITER,
    accent: ACCENT,
    empty: ["No documents yet.", "Start one with New document, or plug in a USB drive that has Word (.docx) files."],
    extra: &[],
    icon,
};

/// Rich copy: the plain text it was copied as, and the paragraphs.
static RICH: Mutex<Option<(String, Vec<Para>)>> = Mutex::new(None);

const COLORS: [u32; 10] = [rgb(0, 0, 0), rgb(90, 96, 106), rgb(200, 30, 30), rgb(230, 120, 0), rgb(30, 140, 60), rgb(20, 120, 160), rgb(30, 70, 200), rgb(120, 50, 170), rgb(170, 60, 120), rgb(110, 70, 30)];
const HIGHLIGHTS: [u32; 6] = [rgb(255, 240, 0), rgb(140, 240, 120), rgb(120, 220, 255), rgb(255, 160, 220), rgb(255, 190, 110), rgb(210, 210, 210)];
const SIZES: [u16; 16] = [8, 9, 10, 11, 12, 14, 16, 18, 20, 24, 28, 32, 36, 48, 60, 72];
const ZOOMS: [i32; 7] = [50, 75, 90, 100, 125, 150, 200];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tool {
    Back,
    Save,
    SaveAs,
    Print,
    Pdf,
    Read,
    Undo,
    Redo,
    Find,
    ZoomOut,
    ZoomIn,
    Style,
    Font,
    SizeDown,
    SizeUp,
    Bold,
    Italic,
    Underline,
    Strike,
    Color,
    Highlight,
    Left,
    Center,
    Right,
    Justify,
    Bullets,
    Numbers,
    Outdent,
    Indent,
    PageBreak,
    Picture,
    Table,
    Tab(WTab),
    Super,
    Sub,
    Spacing,
    Equation,
    PageNum,
    DateField,
    Contents,
    Paper,
    Turn,
    Margins,
    Header,
    Footer,
    PageNumbers,
    RowAbove,
    RowBelow,
    ColLeft,
    ColRight,
    DelRow,
    DelCol,
    DelTable,
    Formula,
}

/// The toolbar's tabs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WTab {
    Home,
    Insert,
    Page,
    Table,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Style,
    Font,
    Color,
    Highlight,
    Spacing,
    Paper,
    Margins,
    PageNumbers,
}

/// The lines of the menus that are lists of words.
const SPACINGS: [(&str, u16); 4] = [("Single", 100), ("1.15", 115), ("1.5 lines", 150), ("Double", 200)];
const PAPERS: [(&str, i32, i32); 3] = [("Letter (8.5 x 11 in)", 612, 792), ("A4 (210 x 297 mm)", 595, 842), ("Legal (8.5 x 14 in)", 612, 1008)];
const MARGINS: [(&str, i32); 4] = [("Normal (1 inch)", 72), ("Narrow (0.5 inch)", 36), ("Moderate (0.75 inch)", 54), ("Wide (1.25 inch)", 90)];
const PAGE_NUMBERS: [&str; 5] = ["Bottom, in the middle", "Bottom right", "Top right", "Page 1 of 2, bottom", "No page numbers"];

/// A one-line question: a header's or footer's words, an equation, a table formula.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum AskKind {
    Header,
    Footer,
    /// None: a new equation; Some(k): equation k changed.
    Equation(Option<u16>),
    Formula,
}

struct Ask {
    kind: AskKind,
    field: crate::textfield::TextField,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditKind {
    None,
    Type,
    Delete,
}

type Pos = (usize, usize);

/// The page's size, margins, header and footer (kept with each undo step).
#[derive(Clone)]
struct PageSetup {
    w: i32,
    h: i32,
    margin: [i32; 4],
    header: Option<Para>,
    footer: Option<Para>,
}

/// The Find and Replace bar.
struct Find {
    what: String,
    with: String,
    /// Typing goes to "Replace with" (else to "Find").
    in_with: bool,
    /// What happened last ("3 replaced", "Not found").
    note: String,
}

fn low(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

pub struct WriterEd {
    doc: Doc,
    lay: RefCell<Option<Layout>>,
    cur: Pos,
    anchor: Option<Pos>,
    /// Style for the next typed character (after B/I/U with nothing selected).
    pending: Option<Style>,
    zoom: i32,
    scroll: i32,
    keys: Keys,
    undo: Vec<(Vec<Para>, Pos, PageSetup)>,
    redo: Vec<(Vec<Para>, Pos, PageSetup)>,
    last_edit: EditKind,
    dirty: bool,
    menu: Option<Menu>,
    dragging: bool,
    last_click: Option<(Pos, u64)>,
    want_x: Option<i32>,
    view_h: core::cell::Cell<i32>,
    /// Pictures decoded at the size last drawn: (picture, w, h).
    pics: RefCell<alloc::collections::BTreeMap<(u16, i32, i32), Option<alloc::rc::Rc<crate::image::Image>>>>,
    /// From a .txt file: the first save asks for a name (as a .docx).
    note: Option<String>,
    /// Spelling suggestions open for the word (paragraph, start, end).
    spell: Option<(crate::spell::Popup, (usize, usize, usize))>,
    /// The Find and Replace bar, while it's open.
    find: Option<Find>,
    pub tab: WTab,
    ask: Option<Ask>,
}

pub fn new_doc() -> WriterEd {
    WriterEd {
        doc: Doc::new(),
        lay: RefCell::new(None),
        cur: (0, 0),
        anchor: None,
        pending: None,
        zoom: 100,
        scroll: 0,
        keys: Keys::default(),
        undo: Vec::new(),
        redo: Vec::new(),
        last_edit: EditKind::None,
        dirty: false,
        menu: None,
        dragging: false,
        last_click: None,
        want_x: None,
        view_h: core::cell::Cell::new(600),
        pics: RefCell::new(alloc::collections::BTreeMap::new()),
        note: None,
        spell: None,
        find: None,
        tab: WTab::Home,
        ask: None,
    }
}

pub fn load(name: &str, b: &[u8]) -> Result<WriterEd, String> {
    let mut ed = new_doc();
    if crate::docshell::ext_of(name) == "txt" {
        let (text, _) = crate::textedit::decode_text(b);
        ed.doc.paras = text
            .split('\n')
            .map(|l| {
                let t: Vec<char> = l.strip_suffix('\r').unwrap_or(l).chars().collect();
                let n = t.len();
                Para { text: t, st: alloc::vec![Style::NORMAL; n], p: PStyle::NORMAL, end: Style::NORMAL, row: None }
            })
            .collect();
        if ed.doc.paras.is_empty() {
            ed.doc.paras.push(Para::new(PStyle::NORMAL, Style::NORMAL));
        }
    } else {
        let (doc, note) = docx::read(b)?;
        ed.doc = doc;
        ed.note = note;
    }
    Ok(ed)
}

/// What a tool is called (for buttons drawn as pictures, and for reading the screen aloud).
#[allow(dead_code)] // (for the editor checks: tools/edittest)
fn tool_name(t: Tool) -> &'static str {
    match t {
        Tool::Style => "Paragraph style",
        Tool::Font => "Font",
        Tool::SizeDown => "Smaller",
        Tool::SizeUp => "Bigger",
        Tool::Bold => "Bold",
        Tool::Italic => "Italic",
        Tool::Underline => "Underline",
        Tool::Strike => "Strikethrough",
        Tool::Super => "Superscript",
        Tool::Sub => "Subscript",
        Tool::Color => "Text colour",
        Tool::Highlight => "Highlight",
        Tool::Left => "Align left",
        Tool::Center => "Centre",
        Tool::Right => "Align right",
        Tool::Justify => "Justify",
        Tool::Bullets => "Bullets",
        Tool::Numbers => "Numbering",
        Tool::Outdent => "Less indent",
        Tool::Indent => "More indent",
        Tool::Spacing => "Line spacing",
        Tool::ZoomOut => "Zoom out",
        Tool::ZoomIn => "Zoom in",
        _ => "",
    }
}

impl WriterEd {
    // ---- layout helpers ------------------------------------------------------------

    fn relayout(&self) {
        *self.lay.borrow_mut() = Some(doc::layout(&self.doc));
    }

    fn with_lay<T>(&self, f: impl FnOnce(&Layout) -> T) -> T {
        if self.lay.borrow().is_none() {
            self.relayout();
        }
        f(self.lay.borrow().as_ref().unwrap())
    }

    fn changed(&mut self) {
        *self.lay.borrow_mut() = None;
        self.dirty = true;
        if self.doc.paras.iter().any(|p| p.p.toc) {
            self.refresh_toc();
        }
    }

    /// Screen pixels per point x1000.
    fn mpp(&self) -> i32 {
        self.zoom * 4000 / 300
    }
    fn page_px(&self) -> (i32, i32) {
        (self.doc.page_w * self.mpp() / 1000, self.doc.page_h * self.mpp() / 1000)
    }
    fn area(&self, r: Rect) -> Rect {
        let th = self.toolbar_h(r);
        Rect::new(r.x, r.y + th, r.w, (r.h - th - STATUS_H).max(40))
    }
    /// Top-left of a page on screen.
    fn page_origin(&self, r: Rect, page: usize) -> (i32, i32) {
        let a = self.area(r);
        let (pw, ph) = self.page_px();
        (a.x + ((a.w - pw) / 2).max(GAP), a.y + GAP + page as i32 * (ph + GAP) - self.scroll)
    }
    fn total_h(&self) -> i32 {
        let pages = self.with_lay(|l| l.pages) as i32;
        pages * (self.page_px().1 + GAP) + GAP
    }
    fn to_px(&self, v64: i32) -> i32 {
        (v64 as i64 * self.mpp() as i64 / 64000) as i32
    }

    /// Screen position of a text position: (x, top, height).
    fn caret_xy(&self, r: Rect, p: Pos) -> (i32, i32, i32) {
        self.with_lay(|lay| {
            let k = lay.line_of(p.0, p.1);
            let l = &lay.lines[k];
            let (ox, oy) = self.page_origin(r, l.page);
            let m = &self.doc.margin;
            let i = p.1.clamp(l.start, l.end) - l.start;
            let x = ox + self.to_px(m[0] * 64 + l.x + l.xs[i.min(l.xs.len() - 1)]);
            let y = oy + self.to_px(m[1] * 64 + l.y);
            (x, y, self.to_px(l.h).max(8))
        })
    }

    fn pos_at(&self, r: Rect, x: i32, y: i32) -> Pos {
        self.with_lay(|lay| {
            let (_, ph) = self.page_px();
            let a = self.area(r);
            let page = ((y - a.y - GAP + self.scroll) / (ph + GAP)).clamp(0, lay.pages as i32 - 1) as usize;
            let (ox, oy) = self.page_origin(r, page);
            let m = &self.doc.margin;
            let mut best = None;
            // In a table: the cell under the pointer (its lowest line above the pointer).
            let ux = ((x - ox) as i64 * 64000 / self.mpp() as i64) as i32 - m[0] * 64;
            let uy = ((y - oy) as i64 * 64000 / self.mpp() as i64) as i32 - m[1] * 64;
            let in_row = lay.boxes.iter().any(|&(pg, bx, by, bw, bh)| pg == page && ux >= bx && ux < bx + bw && uy >= by && uy < by + bh);
            if in_row {
                // The row box under the pointer, then that cell's lowest line starting above it.
                let rb = lay.boxes.iter().find(|&&(pg, bx, by, bw, bh)| pg == page && ux >= bx && ux < bx + bw && uy >= by && uy < by + bh).copied();
                if let Some((_, _, by, _, bh)) = rb {
                    let in_cell = |l: &&doc::Line| l.page == page && l.y >= by && l.y < by + bh && l.cell.is_some_and(|(a, b)| ux >= a && ux < b);
                    best = lay.lines.iter().filter(in_cell).filter(|l| l.y <= uy).last().or_else(|| lay.lines.iter().find(in_cell));
                }
            }
            if best.is_none() {
                for l in lay.lines.iter().filter(|l| l.page == page) {
                    let top = oy + self.to_px(m[1] * 64 + l.y);
                    best = Some(l);
                    if y < top + self.to_px(l.h) {
                        break;
                    }
                }
            }
            let Some(l) = best.or_else(|| lay.lines.iter().rev().find(|l| l.page < page)).or(lay.lines.first()) else { return (0, 0) };
            let rel = ((x - ox) as i64 * 64000 / self.mpp() as i64) as i32 - m[0] * 64 - l.x;
            let mut i = l.start;
            for k in 0..(l.end - l.start) {
                let mid = (l.xs[k] + l.xs[k + 1]) / 2;
                if rel > mid {
                    i = l.start + k + 1;
                }
            }
            // Don't land after a line's trailing space or soft break (that's the next line).
            let para = &self.doc.paras[l.para];
            if i == l.end && l.end > l.start && l.end < para.text.len() {
                i = l.end - 1;
            }
            if para.is_page_break() {
                i = 0;
            }
            (l.para, i)
        })
    }

    fn selection(&self) -> Option<(Pos, Pos)> {
        let a = self.anchor?;
        if a == self.cur {
            return None;
        }
        Some(if a < self.cur { (a, self.cur) } else { (self.cur, a) })
    }

    /// The style typing would use now.
    fn cur_style(&self) -> Style {
        if let Some(s) = self.pending {
            return s;
        }
        match self.selection() {
            Some((a, _)) => {
                let p = &self.doc.paras[a.0];
                if a.1 < p.st.len() {
                    p.st[a.1]
                } else {
                    p.style_at(a.1)
                }
            }
            None => self.doc.paras[self.cur.0].style_at(self.cur.1),
        }
    }

    fn cur_pstyle(&self) -> PStyle {
        self.doc.paras[self.cur.0].p
    }

    // ---- editing ---------------------------------------------------------------------

    fn setup(&self) -> PageSetup {
        PageSetup { w: self.doc.page_w, h: self.doc.page_h, margin: self.doc.margin, header: self.doc.header.clone(), footer: self.doc.footer.clone() }
    }

    fn put_setup(&mut self, p: PageSetup) {
        self.doc.page_w = p.w;
        self.doc.page_h = p.h;
        self.doc.margin = p.margin;
        self.doc.header = p.header;
        self.doc.footer = p.footer;
    }

    fn snapshot(&mut self, kind: EditKind) {
        if kind == EditKind::None || kind != self.last_edit {
            let setup = self.setup();
            self.undo.push((self.doc.paras.clone(), self.cur, setup));
            if self.undo.len() > 60 {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
        self.last_edit = kind;
    }

    fn delete_range(&mut self, a: Pos, b: Pos) {
        if a.0 == b.0 && self.doc.paras[a.0].row.is_some() {
            // In a table row keep the cell edges (tabs): clear only what's between them.
            let p = &mut self.doc.paras[a.0];
            let mut k = b.1;
            while k > a.1 {
                k -= 1;
                if p.text[k] != '\t' {
                    p.text.remove(k);
                    p.st.remove(k);
                }
            }
            self.cur = a;
            self.anchor = None;
            self.changed();
            return;
        }
        if a.0 == b.0 {
            let p = &mut self.doc.paras[a.0];
            p.text.drain(a.1..b.1);
            p.st.drain(a.1..b.1);
        } else {
            let tail_t: Vec<char> = self.doc.paras[b.0].text[b.1..].to_vec();
            let tail_s: Vec<Style> = self.doc.paras[b.0].st[b.1..].to_vec();
            let p = &mut self.doc.paras[a.0];
            p.text.truncate(a.1);
            p.st.truncate(a.1);
            p.text.extend(tail_t);
            p.st.extend(tail_s);
            self.doc.paras.drain(a.0 + 1..=b.0);
        }
        self.cur = a;
        self.anchor = None;
        self.changed();
    }

    fn delete_selection(&mut self) -> bool {
        let Some((a, b)) = self.selection() else { return false };
        self.delete_range(a, b);
        true
    }

    fn insert_char(&mut self, ch: char) {
        let mut st = self.cur_style();
        // Text typed next to a picture, a field or an equation is text.
        if ch != doc::PICTURE {
            st.img = 0;
        }
        if ch != FIELD {
            st.field = 0;
        }
        if ch != EQUATION {
            st.eq = 0;
        }
        self.delete_selection();
        let (pi, i) = self.cur;
        let p = &mut self.doc.paras[pi];
        if p.is_page_break() {
            return;
        }
        p.text.insert(i, ch);
        p.st.insert(i, st);
        self.cur.1 += 1;
        self.pending = None;
        self.changed();
    }

    fn split_para(&mut self) {
        let st = self.cur_style().plain();
        self.delete_selection();
        let (pi, i) = self.cur;
        let p = &mut self.doc.paras[pi];
        // Enter on an empty list item ends the list.
        if p.text.is_empty() && p.p.list != List::None {
            p.p.list = List::None;
            p.p.indent = 0;
            self.changed();
            return;
        }
        let t = p.text.split_off(i);
        let s = p.st.split_off(i);
        let mut np = p.p;
        let mut end = st;
        if p.p.block != Block::Normal && t.is_empty() {
            np.block = Block::Normal;
            end = Block::Normal.style(st);
        }
        let new = Para { text: t, st: s, p: np, end, row: None };
        self.doc.paras.insert(pi + 1, new);
        self.cur = (pi + 1, 0);
        self.pending = if self.doc.paras[pi + 1].text.is_empty() { Some(end) } else { None };
        self.changed();
    }

    fn insert_page_break(&mut self) {
        self.split_para();
        let (pi, _) = self.cur;
        let st = self.doc.paras[pi].end;
        self.doc.paras.insert(pi, Para { text: alloc::vec![PAGE_BREAK], st: alloc::vec![st], p: PStyle::NORMAL, end: st, row: None });
        self.cur = (pi + 1, 0);
        self.changed();
    }

    fn backspace(&mut self) {
        if self.delete_selection() {
            return;
        }
        let (pi, i) = self.cur;
        if i > 0 {
            let p = &mut self.doc.paras[pi];
            p.text.remove(i - 1);
            p.st.remove(i - 1);
            self.cur.1 -= 1;
        } else {
            let p = &mut self.doc.paras[pi];
            if p.p.list != List::None {
                p.p.list = List::None;
            } else if p.p.indent > 0 {
                p.p.indent -= 1;
            } else if pi > 0 {
                let prev_len = self.doc.paras[pi - 1].text.len();
                if self.doc.paras[pi - 1].is_page_break() {
                    self.doc.paras.remove(pi - 1);
                    self.cur = (pi - 1, 0);
                } else {
                    self.delete_range((pi - 1, prev_len), (pi, 0));
                    return;
                }
            }
        }
        self.changed();
    }

    fn delete(&mut self) {
        if self.delete_selection() {
            return;
        }
        let (pi, i) = self.cur;
        let len = self.doc.paras[pi].text.len();
        if i < len {
            let p = &mut self.doc.paras[pi];
            p.text.remove(i);
            p.st.remove(i);
            self.changed();
        } else if pi + 1 < self.doc.paras.len() {
            self.delete_range((pi, len), (pi + 1, 0));
        }
    }

    /// Change the style of the selected characters (or what typing will use).
    fn restyle(&mut self, f: impl Fn(&mut Style)) {
        match self.selection() {
            Some((a, b)) => {
                self.snapshot(EditKind::None);
                for pi in a.0..=b.0 {
                    let p = &mut self.doc.paras[pi];
                    let from = if pi == a.0 { a.1 } else { 0 };
                    let to = if pi == b.0 { b.1 } else { p.st.len() };
                    for s in &mut p.st[from..to] {
                        f(s);
                    }
                    if to == p.st.len() || p.st.is_empty() {
                        f(&mut p.end);
                    }
                }
                self.changed();
            }
            None => {
                let mut s = self.cur_style();
                f(&mut s);
                self.pending = Some(s);
                let p = &mut self.doc.paras[self.cur.0];
                if p.text.is_empty() {
                    p.end = s;
                }
            }
        }
    }

    /// Change the paragraphs touched by the selection (or the cursor's).
    fn repara(&mut self, f: impl Fn(&mut Para)) {
        self.snapshot(EditKind::None);
        let (a, b) = self.selection().unwrap_or((self.cur, self.cur));
        for pi in a.0..=b.0 {
            f(&mut self.doc.paras[pi]);
        }
        self.pending = None;
        self.changed();
    }

    fn toggle(&mut self, get: fn(&Style) -> bool, set: fn(&mut Style, bool)) {
        let on = !get(&self.cur_style());
        self.restyle(move |s| set(s, on));
    }

    fn selected_paras(&self) -> Vec<Para> {
        let Some((a, b)) = self.selection() else { return Vec::new() };
        let mut out = Vec::new();
        for pi in a.0..=b.0 {
            let p = &self.doc.paras[pi];
            let from = if pi == a.0 { a.1 } else { 0 };
            let to = if pi == b.0 { b.1 } else { p.text.len() };
            out.push(Para { text: p.text[from..to].to_vec(), st: p.st[from..to].to_vec(), p: p.p, end: p.style_at(to), row: None });
        }
        out
    }

    fn copy(&self) {
        let paras = self.selected_paras();
        if paras.is_empty() {
            return;
        }
        let plain: String = paras.iter().map(|p| p.text.iter().filter(|&&c| c != PAGE_BREAK).collect::<String>()).collect::<Vec<_>>().join("\n");
        keys::copy(&plain);
        *RICH.lock() = Some((plain, paras));
    }

    fn paste(&mut self) {
        let text = keys::paste();
        if text.is_empty() {
            return;
        }
        self.snapshot(EditKind::None);
        let rich = RICH.lock().clone().filter(|(p, _)| *p == text).map(|(_, v)| v);
        let st = self.cur_style();
        let paras: Vec<Para> = match rich {
            Some(v) => v,
            None => text
                .split('\n')
                .map(|l| {
                    let t: Vec<char> = l.chars().filter(|&c| c != '\r').collect();
                    let n = t.len();
                    Para { text: t, st: alloc::vec![st; n], p: PStyle::NORMAL, end: st, row: None }
                })
                .collect(),
        };
        self.delete_selection();
        let n = paras.len();
        for (k, p) in paras.into_iter().enumerate() {
            if k > 0 {
                self.split_para();
                if let Some(np) = self.doc.paras.get_mut(self.cur.0) {
                    np.p = p.p;
                }
            }
            let (pi, i) = self.cur;
            let dst = &mut self.doc.paras[pi];
            let m = p.text.len();
            for (j, (ch, s)) in p.text.into_iter().zip(p.st).enumerate() {
                dst.text.insert(i + j, ch);
                dst.st.insert(i + j, s);
            }
            self.cur.1 += m;
            let _ = n;
        }
        self.changed();
    }

    fn do_undo(&mut self) {
        if let Some((paras, cur, setup)) = self.undo.pop() {
            let now = self.setup();
            self.put_setup(setup);
            self.redo.push((core::mem::replace(&mut self.doc.paras, paras), self.cur, now));
            self.cur = cur;
            self.fix_cursor();
            self.anchor = None;
            self.last_edit = EditKind::None;
            self.changed();
        }
    }

    fn do_redo(&mut self) {
        if let Some((paras, cur, setup)) = self.redo.pop() {
            let now = self.setup();
            self.put_setup(setup);
            self.undo.push((core::mem::replace(&mut self.doc.paras, paras), self.cur, now));
            self.cur = cur;
            self.fix_cursor();
            self.anchor = None;
            self.last_edit = EditKind::None;
            self.changed();
        }
    }

    fn fix_cursor(&mut self) {
        let pi = self.cur.0.min(self.doc.paras.len() - 1);
        self.cur = (pi, self.cur.1.min(self.doc.paras[pi].text.len()));
    }

    fn scroll_to_cursor(&mut self, r: Rect) {
        let a = self.area(r);
        let (_, y, h) = self.caret_xy(r, self.cur);
        if y < a.y + 10 {
            self.scroll -= a.y + 10 - y;
        } else if y + h > a.y + a.h - 10 {
            self.scroll += y + h - (a.y + a.h - 10);
        }
        self.clamp_scroll(r);
    }

    fn clamp_scroll(&mut self, r: Rect) {
        let a = self.area(r);
        self.scroll = self.scroll.clamp(0, (self.total_h() - a.h).max(0));
    }

    fn move_vert(&mut self, r: Rect, dy: i32) {
        let (x, y, h) = self.caret_xy(r, self.cur);
        let x = *self.want_x.get_or_insert(x);
        let target = if dy < 0 { y - 4 } else { y + h + 4 };
        let target = target + if dy.abs() > 1 { dy } else { 0 };
        self.cur = self.pos_at(r, x, target);
    }

    fn word_at(&self, p: Pos) -> (Pos, Pos) {
        let t = &self.doc.paras[p.0].text;
        let is_w = |c: char| c.is_alphanumeric() || c == '\'' || c == '_';
        let (mut a, mut b) = (p.1.min(t.len()), p.1.min(t.len()));
        while a > 0 && is_w(t[a - 1]) {
            a -= 1;
        }
        while b < t.len() && is_w(t[b]) {
            b += 1;
        }
        ((p.0, a), (p.0, b))
    }

    // ---- toolbar ------------------------------------------------------------------------

    /// The toolbar: (tool, label, starts a new row). The first row is the same in every
    /// tab; the second holds the open tab's tools.
    fn tools(&self) -> Vec<(Tool, &'static str, bool)> {
        let mut v: Vec<(Tool, &'static str, bool)> = [
            (Tool::Back, "< Documents"),
            (Tool::Save, "Save"),
            (Tool::SaveAs, "Save as"),
            (Tool::Print, "Print"),
            (Tool::Pdf, "Save as PDF"),
            (Tool::Read, "Read aloud"),
            (Tool::Undo, "Undo"),
            (Tool::Redo, "Redo"),
            (Tool::Find, "Find"),
            (Tool::ZoomOut, "-"),
            (Tool::ZoomIn, "+"),
            (Tool::Tab(WTab::Home), "Home"),
            (Tool::Tab(WTab::Insert), "Insert"),
            (Tool::Tab(WTab::Page), "Page"),
        ]
        .iter()
        .map(|&(t, l)| (t, l, false))
        .collect();
        if self.in_table() {
            v.push((Tool::Tab(WTab::Table), "Table", false));
        }
        let landscape = self.doc.page_w > self.doc.page_h;
        let paper = match (self.doc.page_w.min(self.doc.page_h), self.doc.page_w.max(self.doc.page_h)) {
            (612, 792) => "Letter v",
            (595, 842) => "A4 v",
            (612, 1008) => "Legal v",
            _ => "Paper v",
        };
        let row: Vec<(Tool, &'static str)> = match self.shown_tab() {
            WTab::Home => Vec::from([
                (Tool::Style, ""),
                (Tool::Font, ""),
                (Tool::SizeDown, "-"),
                (Tool::SizeUp, "+"),
                (Tool::Bold, "B"),
                (Tool::Italic, "I"),
                (Tool::Underline, "U"),
                (Tool::Strike, "S"),
                (Tool::Super, ""),
                (Tool::Sub, ""),
                (Tool::Color, "A"),
                (Tool::Highlight, ""),
                (Tool::Left, ""),
                (Tool::Center, ""),
                (Tool::Right, ""),
                (Tool::Justify, ""),
                (Tool::Bullets, ""),
                (Tool::Numbers, ""),
                (Tool::Outdent, ""),
                (Tool::Indent, ""),
                (Tool::Spacing, ""),
            ]),
            WTab::Insert => Vec::from([(Tool::Picture, "Picture"), (Tool::Table, "Table"), (Tool::Equation, "Equation"), (Tool::PageBreak, "Page break"), (Tool::PageNum, "Page number"), (Tool::DateField, "Date"), (Tool::Contents, "Contents")]),
            WTab::Page => Vec::from([(Tool::Paper, paper), (Tool::Turn, if landscape { "Turn upright" } else { "Turn sideways" }), (Tool::Margins, "Margins v"), (Tool::Header, "Header"), (Tool::Footer, "Footer"), (Tool::PageNumbers, "Page numbers v")]),
            WTab::Table => Vec::from([(Tool::RowAbove, "Row above"), (Tool::RowBelow, "Row below"), (Tool::ColLeft, "Column left"), (Tool::ColRight, "Column right"), (Tool::DelRow, "Delete row"), (Tool::DelCol, "Delete column"), (Tool::DelTable, "Delete table"), (Tool::Formula, "Formula")]),
        };
        for (k, (t, l)) in row.into_iter().enumerate() {
            v.push((t, l, k == 0));
        }
        v
    }

    /// The tab whose tools show (the Table tab only while the cursor is in a table).
    fn shown_tab(&self) -> WTab {
        if self.tab == WTab::Table && !self.in_table() { WTab::Home } else { self.tab }
    }

    fn tool_w(t: Tool, label: &str) -> i32 {
        match t {
            Tool::ZoomOut | Tool::ZoomIn | Tool::SizeDown | Tool::SizeUp => 34,
            Tool::Style => 114,
            Tool::Font => 74,
            Tool::Spacing => 44,
            Tool::Tab(_) => text_width(label, Size::Small, true) + 22,
            _ if label.is_empty() || label.chars().count() == 1 => 34,
            _ => text_width(label, Size::Small, true) + 24,
        }
    }

    /// Toolbar buttons, wrapping onto more rows when the window is narrow (a group's buttons
    /// stay together: -, the size, +).
    fn tool_rects(&self, r: Rect) -> Vec<(Tool, Rect)> {
        let mut v = Vec::new();
        let (left, right) = (r.x + 10, r.x + r.w - 10);
        let (mut x, mut y) = (left, r.y + 7);
        let tools = self.tools();
        for (k, &(t, label, newline)) in tools.iter().enumerate() {
            let w = Self::tool_w(t, label);
            // Space before groups, and the room a group needs to stay on one row.
            let gap = match t {
                Tool::Undo | Tool::ZoomOut => 14,
                Tool::Tab(WTab::Home) => 18,
                Tool::Bold | Tool::Super | Tool::Color | Tool::Left | Tool::Bullets | Tool::Spacing => 8,
                _ => 0,
            };
            let need = match t {
                Tool::SizeDown => w + 36 + 34,
                Tool::ZoomOut => w + 64 + 34,
                // The tabs stay together.
                Tool::Tab(WTab::Home) => tools[k..].iter().take_while(|x| matches!(x.0, Tool::Tab(_))).map(|x| Self::tool_w(x.0, x.1) + 4).sum(),
                _ => w,
            };
            if (newline || x + gap + need > right) && x > left {
                x = left;
                y += 46;
            } else {
                x += gap;
            }
            v.push((t, Rect::new(x, y, w, 34)));
            // (Icon buttons sit a little closer.)
            x += w + if w <= 44 { 3 } else { 4 };
            if t == Tool::SizeDown {
                x += 36; // the size, between - and +
            }
            if t == Tool::ZoomOut {
                x += 64; // the zoom percentage
            }
        }
        v
    }

    /// How tall the toolbar is in a window this size.
    fn toolbar_h(&self, r: Rect) -> i32 {
        self.tool_rects(r).iter().map(|(_, b)| b.y + b.h).max().unwrap_or(r.y + 41) + 7 - r.y
    }

    /// Every control on screen and its name (for tests and for reading the screen aloud).
    #[allow(dead_code)] // (for the editor checks: tools/edittest)
    pub fn controls(&self, r: Rect) -> Vec<(String, Rect)> {
        let tools = self.tools();
        let mut v: Vec<(String, Rect)> = self
            .tool_rects(r)
            .into_iter()
            .map(|(t, b)| {
                let label = tools.iter().find(|x| x.0 == t).map(|x| x.1).unwrap_or("");
                // The style and font buttons go by what they show.
                let name = match t {
                    Tool::Style => self.cur_pstyle().block.name(),
                    Tool::Font => if self.cur_style().serif { "Serif" } else { "Sans" },
                    _ if label.is_empty() || label.chars().count() == 1 => tool_name(t),
                    _ => label,
                };
                (String::from(name), b)
            })
            .collect();
        if let Some(m) = self.menu {
            for i in 0..self.menu_items(m) {
                v.push((self.menu_label(m, i), self.menu_item_rect(r, m, i)));
            }
        }
        if let Some(ask) = &self.ask {
            let (_, _, ok, cancel) = self.ask_rects(r, ask.kind);
            v.push((String::from("OK"), ok));
            v.push((String::from("Cancel"), cancel));
        }
        v
    }

    /// The middle of a control, by its name (for tests).
    #[allow(dead_code)]
    pub fn control_at(&self, r: Rect, name: &str) -> Option<(i32, i32)> {
        self.controls(r).into_iter().find(|(n, _)| n == name).map(|(_, b)| (b.x + b.w / 2, b.y + b.h / 2))
    }

    fn menu_items(&self, m: Menu) -> usize {
        match m {
            Menu::Style => Block::ALL.len(),
            Menu::Font => 2,
            Menu::Color => COLORS.len(),
            Menu::Highlight => HIGHLIGHTS.len() + 1,
            Menu::Spacing => SPACINGS.len() + 1,
            Menu::Paper => PAPERS.len(),
            Menu::Margins => MARGINS.len(),
            Menu::PageNumbers => PAGE_NUMBERS.len(),
        }
    }

    /// A list menu's words for line i.
    fn menu_label(&self, m: Menu, i: usize) -> String {
        String::from(match m {
            Menu::Style => Block::ALL[i].name(),
            Menu::Font => ["Sans (like Arial)", "Serif (like Times)"][i],
            Menu::Spacing if i < SPACINGS.len() => SPACINGS[i].0,
            Menu::Spacing => {
                if self.cur_pstyle().after > 0 {
                    "No space after paragraphs"
                } else {
                    "Space after paragraphs"
                }
            }
            Menu::Paper => PAPERS[i].0,
            Menu::Margins => MARGINS[i].0,
            Menu::PageNumbers => PAGE_NUMBERS[i],
            _ => "",
        })
    }

    fn is_list_menu(m: Menu) -> bool {
        !matches!(m, Menu::Color | Menu::Highlight)
    }

    fn menu_rect(&self, r: Rect, m: Menu) -> Rect {
        let tool = match m {
            Menu::Style => Tool::Style,
            Menu::Font => Tool::Font,
            Menu::Color => Tool::Color,
            Menu::Highlight => Tool::Highlight,
            Menu::Spacing => Tool::Spacing,
            Menu::Paper => Tool::Paper,
            Menu::Margins => Tool::Margins,
            Menu::PageNumbers => Tool::PageNumbers,
        };
        let b = self.tool_rects(r).into_iter().find(|(t, _)| *t == tool).map(|x| x.1).unwrap_or(Rect::new(r.x + 10, r.y + 7, 34, 34));
        let n = self.menu_items(m) as i32;
        let (w, h) = if Self::is_list_menu(m) { (if m == Menu::Style || m == Menu::Font { 200 } else { 250 }, n * 40 + 12) } else { (5 * 38 + 16, ((n + 4) / 5) * 38 + 16) };
        // Kept inside the window.
        Rect::new(b.x.min(r.x + r.w - w - 6).max(r.x), (b.y + b.h + 4).min(r.y + r.h - h - 4).max(r.y), w, h)
    }

    fn menu_item_rect(&self, r: Rect, m: Menu, i: usize) -> Rect {
        let b = self.menu_rect(r, m);
        if Self::is_list_menu(m) {
            Rect::new(b.x + 6, b.y + 6 + i as i32 * 40, b.w - 12, 38)
        } else {
            Rect::new(b.x + 8 + (i % 5) as i32 * 38, b.y + 8 + (i / 5) as i32 * 38, 34, 34)
        }
    }

    fn press_tool(&mut self, t: Tool, r: Rect) -> EdAction {
        let toggle_menu = |s: &mut Self, m: Menu| {
            s.menu = if s.menu == Some(m) { None } else { Some(m) };
        };
        match t {
            Tool::Back => return EdAction::Close,
            Tool::Save => return EdAction::Save,
            Tool::SaveAs => return EdAction::SaveAs,
            Tool::Print => return EdAction::Print,
            Tool::Read => return EdAction::ReadAloud(self.doc.plain_text()),
            Tool::Pdf => {
                return match self.to_pdf() {
                    Ok(bytes) => EdAction::Export { ext: "pdf", bytes },
                    Err(e) => EdAction::Message(e),
                }
            }
            Tool::Undo => self.do_undo(),
            Tool::Redo => self.do_redo(),
            Tool::Find => {
                if self.find.is_some() {
                    self.find = None;
                } else {
                    self.open_find(false);
                }
            }
            Tool::ZoomOut | Tool::ZoomIn => {
                let i = ZOOMS.iter().position(|&z| z >= self.zoom).unwrap_or(3);
                let i = if t == Tool::ZoomIn { (i + 1).min(ZOOMS.len() - 1) } else { i.saturating_sub(1) };
                let frac = self.scroll as i64 * 1000 / self.total_h().max(1) as i64;
                self.zoom = ZOOMS[i];
                self.scroll = (frac * self.total_h() as i64 / 1000) as i32;
                self.clamp_scroll(r);
            }
            Tool::Tab(tab) => {
                self.tab = tab;
                self.menu = None;
            }
            Tool::Style => toggle_menu(self, Menu::Style),
            Tool::Font => toggle_menu(self, Menu::Font),
            Tool::Color => toggle_menu(self, Menu::Color),
            Tool::Highlight => toggle_menu(self, Menu::Highlight),
            Tool::Spacing => toggle_menu(self, Menu::Spacing),
            Tool::Paper => toggle_menu(self, Menu::Paper),
            Tool::Margins => toggle_menu(self, Menu::Margins),
            Tool::PageNumbers => toggle_menu(self, Menu::PageNumbers),
            Tool::SizeDown | Tool::SizeUp => {
                let up = t == Tool::SizeUp;
                self.restyle(move |s| {
                    let pt = s.size / 2;
                    let next = if up { SIZES.iter().find(|&&z| z > pt).copied().unwrap_or(pt + 12) } else { SIZES.iter().rev().find(|&&z| z < pt).copied().unwrap_or(pt.max(2) - 1) };
                    s.size = next.clamp(6, 144) * 2;
                });
            }
            Tool::Bold => self.toggle(|s| s.bold, |s, v| s.bold = v),
            Tool::Italic => self.toggle(|s| s.italic, |s, v| s.italic = v),
            Tool::Underline => self.toggle(|s| s.underline, |s, v| s.underline = v),
            Tool::Strike => self.toggle(|s| s.strike, |s, v| s.strike = v),
            Tool::Super | Tool::Sub => {
                let want = if t == Tool::Super { 1 } else { -1 };
                let v = if self.cur_style().vert == want { 0 } else { want };
                self.restyle(move |s| s.vert = v);
            }
            Tool::Left | Tool::Center | Tool::Right | Tool::Justify => {
                let a = match t {
                    Tool::Left => Align::Left,
                    Tool::Center => Align::Center,
                    Tool::Right => Align::Right,
                    _ => Align::Justify,
                };
                self.repara(move |p| p.p.align = a);
            }
            Tool::Bullets | Tool::Numbers => {
                let l = if t == Tool::Bullets { List::Bullet } else { List::Number };
                let on = self.cur_pstyle().list != l;
                self.repara(move |p| p.p.list = if on { l } else { List::None });
            }
            Tool::Indent => self.repara(|p| p.p.indent = (p.p.indent + 1).min(8)),
            Tool::Outdent => self.repara(|p| p.p.indent = p.p.indent.saturating_sub(1)),
            Tool::Table => {
                self.table_button();
                self.scroll_to_cursor(r);
            }
            Tool::Picture => return EdAction::Pick { purpose: 1, exts: &crate::image::PHOTO_EXTS, title: "Choose a picture to put in", many: false },
            Tool::PageBreak => {
                self.snapshot(EditKind::None);
                self.insert_page_break();
                self.scroll_to_cursor(r);
            }
            Tool::Equation => {
                self.menu = None;
                self.ask = Some(Ask { kind: AskKind::Equation(None), field: crate::textfield::TextField::any("", 400, self.keys.shift) });
            }
            Tool::PageNum => self.insert_field("PAGE"),
            Tool::DateField => self.insert_field("DATE"),
            Tool::Contents => {
                self.insert_contents();
                self.scroll_to_cursor(r);
            }
            Tool::Turn => {
                self.snapshot(EditKind::None);
                core::mem::swap(&mut self.doc.page_w, &mut self.doc.page_h);
                self.changed();
            }
            Tool::Header | Tool::Footer => {
                let (kind, p) = if t == Tool::Header { (AskKind::Header, &self.doc.header) } else { (AskKind::Footer, &self.doc.footer) };
                let text = p.as_ref().map(|p| self.band_text(p)).unwrap_or_default();
                self.ask = Some(Ask { kind, field: crate::textfield::TextField::any(&text, 200, self.keys.shift) });
            }
            Tool::RowAbove | Tool::RowBelow => self.table_row(t == Tool::RowBelow),
            Tool::ColLeft | Tool::ColRight => self.table_col(t == Tool::ColRight),
            Tool::DelRow => self.table_del_row(),
            Tool::DelCol => self.table_del_col(),
            Tool::DelTable => self.table_del(),
            Tool::Formula => {
                if self.in_table() {
                    self.ask = Some(Ask { kind: AskKind::Formula, field: crate::textfield::TextField::any("=SUM(ABOVE)", 200, self.keys.shift) });
                }
            }
        }
        EdAction::Redraw
    }

    fn pick_menu(&mut self, m: Menu, i: usize) {
        self.menu = None;
        match m {
            Menu::Style => {
                let b = Block::ALL[i];
                self.repara(move |p| {
                    p.p.block = b;
                    for s in p.st.iter_mut() {
                        *s = b.style(*s);
                    }
                    p.end = b.style(p.end);
                    if b != Block::Normal {
                        p.p.list = List::None;
                    }
                });
            }
            Menu::Font => {
                let serif = i == 1;
                self.restyle(move |s| s.serif = serif);
            }
            Menu::Color => {
                let c = COLORS[i];
                self.restyle(move |s| s.color = c);
            }
            Menu::Highlight => {
                let h = HIGHLIGHTS.get(i).copied();
                self.restyle(move |s| s.highlight = h);
            }
            Menu::Spacing => {
                if let Some(&(_, line)) = SPACINGS.get(i) {
                    self.repara(move |p| p.p.line = line);
                } else {
                    let after = if self.cur_pstyle().after > 0 { 0 } else { 8 };
                    self.repara(move |p| p.p.after = after);
                }
            }
            Menu::Paper => {
                let (_, w, h) = PAPERS[i];
                self.snapshot(EditKind::None);
                // Sideways pages stay sideways.
                let (w, h) = if self.doc.page_w > self.doc.page_h { (h, w) } else { (w, h) };
                self.doc.page_w = w;
                self.doc.page_h = h;
                self.changed();
            }
            Menu::Margins => {
                let m = MARGINS[i].1;
                self.snapshot(EditKind::None);
                self.doc.margin = [m; 4];
                self.changed();
            }
            Menu::PageNumbers => {
                self.snapshot(EditKind::None);
                match i {
                    0 | 1 => self.doc.footer = Some(self.make_band("{page}", if i == 0 { Align::Center } else { Align::Right })),
                    2 => self.doc.header = Some(self.make_band("{page}", Align::Right)),
                    3 => self.doc.footer = Some(self.make_band("Page {page} of {pages}", Align::Center)),
                    _ => {
                        // Off: a header or footer with a page number in it goes.
                        for b in [&mut self.doc.header, &mut self.doc.footer] {
                            if b.as_ref().is_some_and(|p| p.text.contains(&FIELD)) {
                                *b = None;
                            }
                        }
                    }
                }
                self.changed();
            }
        }
    }

    // ---- drawing --------------------------------------------------------------------------

    fn draw_tools(&self, c: &mut Canvas, r: Rect) {
        let th = self.toolbar_h(r);
        c.fill_rect(r.x, r.y, r.w, th, rgb(244, 246, 250));
        c.fill_rect(r.x, r.y + th - 1, r.w, 1, rgb(220, 224, 232));
        let st = self.cur_style();
        let ps = self.cur_pstyle();
        let tools = self.tools();
        for (t, b) in self.tool_rects(r) {
            let label = tools.iter().find(|x| x.0 == t).map(|x| x.1).unwrap_or("");
            let label = if t == Tool::Table && self.in_table() { "Add row" } else { label };
            if let Tool::Tab(tab) = t {
                let open = tab == self.shown_tab();
                c.text_centered(b.x + b.w / 2, b.y + 9, label, Size::Small, open, if open { ACCENT } else { INK });
                if open {
                    c.fill_rect(b.x + 8, b.y + b.h - 3, b.w - 16, 3, ACCENT);
                }
                continue;
            }
            let on = match t {
                Tool::Bold => st.bold,
                Tool::Italic => st.italic,
                Tool::Underline => st.underline,
                Tool::Strike => st.strike,
                Tool::Left => ps.align == Align::Left,
                Tool::Center => ps.align == Align::Center,
                Tool::Right => ps.align == Align::Right,
                Tool::Justify => ps.align == Align::Justify,
                Tool::Bullets => ps.list == List::Bullet,
                Tool::Numbers => ps.list == List::Number,
                Tool::Find => self.find.is_some(),
                Tool::Super => st.vert == 1,
                Tool::Sub => st.vert == -1,
                Tool::Spacing => self.menu == Some(Menu::Spacing),
                Tool::Paper => self.menu == Some(Menu::Paper),
                Tool::Margins => self.menu == Some(Menu::Margins),
                Tool::PageNumbers => self.menu == Some(Menu::PageNumbers),
                Tool::Header => self.doc.header.is_some(),
                Tool::Footer => self.doc.footer.is_some(),
                _ => false,
            };
            let primary = t == Tool::Save && self.dirty;
            let bg = if primary {
                ACCENT
            } else if on {
                rgb(208, 222, 246)
            } else {
                rgb(255, 255, 255)
            };
            c.round_rect(b.x, b.y, b.w, b.h, 7, rgb(216, 220, 228));
            c.round_rect(b.x + 1, b.y + 1, b.w - 2, b.h - 2, 6, bg);
            let ink = if primary { rgb(255, 255, 255) } else { INK };
            let (cx, cy) = (b.x + b.w / 2, b.y + b.h / 2);
            match t {
                Tool::Style => {
                    c.text(b.x + 10, b.y + 9, ps.block.name(), Size::Small, false, ink);
                    c.triangle([(b.x + b.w - 18, cy - 2), (b.x + b.w - 8, cy - 2), (b.x + b.w - 13, cy + 4)], DIM);
                }
                Tool::Font => {
                    let face = crate::font::Face::new(st.serif, false, false);
                    let name = if st.serif { "Serif" } else { "Sans" };
                    c.text_face((b.x + 10) * 64, b.y + 23, name, face, 15, ink);
                    c.triangle([(b.x + b.w - 18, cy - 2), (b.x + b.w - 8, cy - 2), (b.x + b.w - 13, cy + 4)], DIM);
                }
                Tool::Bold => {
                    c.text_centered(cx, b.y + 8, "B", Size::Medium, true, ink);
                }
                Tool::Italic => {
                    c.text_face((cx - 4) * 64, b.y + 24, "I", crate::font::Face::SerifItalic, 19, ink);
                }
                Tool::Underline => {
                    c.text_centered(cx, b.y + 7, "U", Size::Medium, false, ink);
                    c.fill_rect(cx - 7, b.y + 27, 14, 2, ink);
                }
                Tool::Strike => {
                    c.text_centered(cx, b.y + 7, "S", Size::Medium, false, ink);
                    c.fill_rect(cx - 8, cy, 16, 2, ink);
                }
                Tool::Color => {
                    c.text_centered(cx, b.y + 5, "A", Size::Medium, true, ink);
                    c.fill_rect(b.x + 7, b.y + 25, b.w - 14, 4, st.color);
                }
                Tool::Highlight => {
                    c.round_rect(cx - 8, b.y + 7, 16, 14, 3, st.highlight.unwrap_or(HIGHLIGHTS[0]));
                    c.fill_rect(cx - 2, b.y + 20, 4, 8, rgb(90, 90, 90));
                }
                Tool::Left | Tool::Center | Tool::Right | Tool::Justify => {
                    for k in 0..4 {
                        let w = if k % 2 == 1 && t != Tool::Justify { 10 } else { 16 };
                        let x0 = match t {
                            Tool::Center => cx - w / 2,
                            Tool::Right => cx + 8 - w,
                            _ => cx - 8,
                        };
                        c.fill_rect(x0, b.y + 9 + k * 5, w, 2, ink);
                    }
                }
                Tool::Bullets | Tool::Numbers => {
                    for k in 0..3 {
                        let y = b.y + 9 + k * 6;
                        if t == Tool::Bullets {
                            c.circle(cx - 7, y + 1, 2, ink);
                        } else {
                            c.text_face((cx - 11) * 64, y + 4, &format!("{}", k + 1), crate::font::Face::SansBold, 8, ink);
                        }
                        c.fill_rect(cx - 2, y, 11, 2, ink);
                    }
                }
                Tool::Indent | Tool::Outdent => {
                    for k in 0..4 {
                        c.fill_rect(cx - 2, b.y + 9 + k * 5, 11, 2, ink);
                    }
                    if t == Tool::Indent {
                        c.triangle([(cx - 10, b.y + 12), (cx - 10, b.y + 22), (cx - 4, b.y + 17)], ink);
                    } else {
                        c.triangle([(cx - 4, b.y + 12), (cx - 4, b.y + 22), (cx - 10, b.y + 17)], ink);
                    }
                }
                Tool::Super | Tool::Sub => {
                    c.text_face((cx - 9) * 64, b.y + 25, "x", crate::font::Face::SerifItalic, 19, ink);
                    let y = if t == Tool::Super { b.y + 16 } else { b.y + 30 };
                    c.text_face((cx + 2) * 64, y, "2", crate::font::Face::SansBold, 11, ink);
                }
                Tool::Spacing => {
                    for k in 0..4 {
                        c.fill_rect(cx - 2, b.y + 9 + k * 5, 14, 2, ink);
                    }
                    c.triangle([(cx - 12, b.y + 12), (cx - 6, b.y + 12), (cx - 9, b.y + 7)], ink);
                    c.triangle([(cx - 12, b.y + 22), (cx - 6, b.y + 22), (cx - 9, b.y + 27)], ink);
                    c.fill_rect(cx - 10, b.y + 12, 2, 10, ink);
                }
                Tool::Undo | Tool::Redo => {
                    c.text_centered(cx, b.y + 9, label, Size::Small, true, ink);
                }
                _ => {
                    c.text_centered(cx, b.y + 9, label, Size::Small, true, ink);
                }
            }
            if t == Tool::SizeDown {
                c.text_centered(b.x + b.w + 20, b.y + 9, &format!("{}", st.size / 2), Size::Small, true, INK);
            }
            if t == Tool::ZoomOut {
                c.text_centered(b.x + b.w + 35, b.y + 9, &format!("{}%", self.zoom), Size::Small, true, INK);
            }
        }
        // Open menu.
        if let Some(m) = self.menu {
            let mr = self.menu_rect(r, m);
            c.shadow(mr.x, mr.y + 4, mr.w, mr.h, 10, 14, 80);
            c.round_rect(mr.x, mr.y, mr.w, mr.h, 10, rgb(255, 255, 255));
            for i in 0..self.menu_items(m) {
                let b = self.menu_item_rect(r, m, i);
                match m {
                    Menu::Style => {
                        let blk = Block::ALL[i];
                        if blk == ps.block {
                            c.round_rect(b.x, b.y, b.w, b.h, 6, rgb(226, 235, 250));
                        }
                        let s = blk.style(st);
                        let px = (s.size / 2).min(20) + 2;
                        c.text_face((b.x + 10) * 64, b.y + 26, blk.name(), s.face(), px, s.color);
                    }
                    Menu::Font => {
                        let serif = i == 1;
                        if serif == st.serif {
                            c.round_rect(b.x, b.y, b.w, b.h, 6, rgb(226, 235, 250));
                        }
                        c.text_face((b.x + 10) * 64, b.y + 26, if serif { "Serif (like Times)" } else { "Sans (like Arial)" }, crate::font::Face::new(serif, false, false), 16, INK);
                    }
                    Menu::Spacing | Menu::Paper | Menu::Margins | Menu::PageNumbers => {
                        let on = match m {
                            Menu::Spacing => SPACINGS.get(i).is_some_and(|x| x.1 == ps.line),
                            Menu::Paper => PAPERS.get(i).is_some_and(|x| (x.1, x.2) == (self.doc.page_w.min(self.doc.page_h), self.doc.page_w.max(self.doc.page_h))),
                            Menu::Margins => MARGINS.get(i).is_some_and(|x| self.doc.margin == [x.1; 4]),
                            _ => false,
                        };
                        if on {
                            c.round_rect(b.x, b.y, b.w, b.h, 6, rgb(226, 235, 250));
                        }
                        if m == Menu::Spacing && i == SPACINGS.len() {
                            c.fill_rect(b.x + 4, b.y - 1, b.w - 8, 1, rgb(220, 224, 232));
                        }
                        c.text(b.x + 10, b.y + 10, &self.menu_label(m, i), Size::Small, false, INK);
                    }
                    Menu::Color => {
                        c.round_rect(b.x, b.y, b.w, b.h, 6, COLORS[i]);
                        if COLORS[i] == st.color {
                            c.round_rect(b.x + 12, b.y + 12, 10, 10, 5, rgb(255, 255, 255));
                        }
                    }
                    Menu::Highlight => {
                        if i < HIGHLIGHTS.len() {
                            c.round_rect(b.x, b.y, b.w, b.h, 6, HIGHLIGHTS[i]);
                        } else {
                            c.round_rect(b.x, b.y, b.w, b.h, 6, rgb(240, 240, 240));
                            c.fill_rect(b.x + 6, b.y + 16, 22, 2, rgb(200, 40, 40));
                        }
                    }
                }
            }
        }
    }

    /// Draw one page with its top-left at (ox, oy), at `mpp` pixels per point x1000.
    fn draw_page(&self, c: &mut Canvas, lay: &Layout, page: usize, ox: i32, oy: i32, mpp: i32, sel: Option<(Pos, Pos)>, clip: Rect, screen: bool) {
        let m = &self.doc.margin;
        let px = |v64: i32| (v64 as i64 * mpp as i64 / 64000) as i32;
        let mut buf = [0u8; 4];
        // Table cell borders.
        let thin = (mpp / 1400).max(1);
        for &(_, bx, by, bw, bh) in lay.boxes.iter().filter(|b| b.0 == page) {
            let (x0, y0) = (ox + px(m[0] * 64 + bx), oy + px(m[1] * 64 + by));
            let (x1, y1) = (ox + px(m[0] * 64 + bx + bw), oy + px(m[1] * 64 + by + bh));
            let col = rgb(120, 126, 136);
            c.fill_rect(x0, y0, x1 - x0 + thin, thin, col);
            c.fill_rect(x0, y1, x1 - x0 + thin, thin, col);
            c.fill_rect(x0, y0, thin, y1 - y0, col);
            c.fill_rect(x1, y0, thin, y1 - y0, col);
        }
        // Misspelled words of the paragraph being drawn (its lines come one after another).
        let mut spelling: Option<(usize, Vec<(usize, usize)>)> = None;
        for l in lay.lines.iter().filter(|l| l.page == page) {
            let top = oy + px(m[1] * 64 + l.y);
            let lh = px(l.h).max(1);
            if top > clip.y + clip.h || top + lh < clip.y {
                continue;
            }
            let base = oy + px(m[1] * 64 + l.y + l.base);
            let lx = m[0] * 64 + l.x;
            let p = &self.doc.paras[l.para];
            if p.is_page_break() {
                if screen {
                    let y = top + lh / 2;
                    let (x0, x1) = (ox + px(m[0] * 64), ox + px((self.doc.page_w - m[2]) * 64));
                    let mut x = x0;
                    while x < x1 {
                        c.fill_rect(x, y, 6, 1, rgb(150, 160, 175));
                        x += 10;
                    }
                }
                continue;
            }
            if let Some((mk, mx)) = &l.marker {
                let st = p.style_at(0);
                let gpx = ((st.size as i32 * mpp + 1000) / 2000).max(1) as u16;
                c.text_face((ox * 64) + px(m[0] * 64 + mx) * 64, base, mk, st.face(), gpx, st.color);
            }
            for i in l.start..l.end {
                let ch = p.text[i];
                let st = p.st[i];
                let x0 = ox + px(lx + l.xs[i - l.start]);
                let x1 = ox + px(lx + l.xs[i - l.start + 1]);
                let in_sel = sel.is_some_and(|(a, b)| (l.para, i) >= a && (l.para, i) < b);
                if let Some(h) = st.highlight {
                    c.fill_rect(x0, top, x1 - x0, lh, h);
                }
                if in_sel {
                    c.fill_rect(x0, top, (x1 - x0).max(3), lh, rgb(190, 212, 248));
                }
                let x64 = (ox * 64) + ((lx + l.xs[i - l.start]) as i64 * mpp as i64 * 64 / 64000) as i32;
                let gpx = ((st.drawn_size() as i32 * mpp + 1000) / 2000).max(1) as u16;
                if st.img != 0 && ch == doc::PICTURE {
                    let ph = px(self.doc.image_of(&st).map(|im| im.h * 64).unwrap_or(0));
                    self.draw_picture(c, st.img, x0, base - ph, x1 - x0, ph);
                    if in_sel {
                        c.fill_rect_alpha(x0, base - ph, x1 - x0, ph, rgb(60, 110, 220), 90);
                    }
                } else if ch == EQUATION {
                    if let Some(b) = lay.eq(&st) {
                        eq::draw(c, b, x64 as f32 / 64.0, base as f32, mpp as f32 / 1000.0, st.color);
                    }
                } else if ch == FIELD {
                    // A field shows what it stands for (on screen, on a grey ground).
                    let t = self.doc.field_text(st.field, page, lay.pages, l.para, i);
                    if screen && !in_sel {
                        c.fill_rect(x0, top, x1 - x0, lh, rgb(232, 234, 238));
                    }
                    c.text_face(x64, base - px(st.rise64()), &t, st.face(), gpx, st.color);
                } else if ch == '\t' && p.p.toc {
                    // A contents line's dots, from the heading to its page number.
                    let step = px(4 * 64).max(3);
                    let mut x = x0 + step;
                    while x < x1 - step {
                        let d = (mpp / 1300).max(1);
                        c.fill_rect(x, base - d, d, d, st.color);
                        x += step;
                    }
                } else if ch != ' ' && ch != '\t' && ch != '\n' {
                    c.text_face(x64, base - px(st.rise64()), ch.encode_utf8(&mut buf), st.face(), gpx, st.color);
                }
                let thick = ((st.size as i32 * mpp) / 30000).max(1);
                if st.underline {
                    c.fill_rect(x0, base + thick + 1, x1 - x0, thick, st.color);
                }
                if st.strike {
                    c.fill_rect(x0, base - px(st.size as i32 * 32 * 30 / 100), x1 - x0, thick, st.color);
                }
            }
            if screen && crate::spell::enabled() {
                if spelling.as_ref().is_none_or(|(pi, _)| *pi != l.para) {
                    // Not the word being typed (the one at the caret).
                    let caret = (sel.is_none() && self.cur.0 == l.para).then_some(self.cur.1);
                    spelling = Some((l.para, crate::spell::misspelled(&p.text, caret)));
                }
                for &(s, e) in &spelling.as_ref().unwrap().1 {
                    let (s, e) = (s.max(l.start), e.min(l.end));
                    if s < e {
                        let x0 = ox + px(lx + l.xs[s - l.start]);
                        let x1 = ox + px(lx + l.xs[e - l.start]);
                        let thick = ((p.st[s].size as i32 * mpp) / 30000).max(1);
                        crate::spell::squiggle(c, x0, base + thick + 2, x1 - x0);
                    }
                }
            }
            // A selected paragraph end shows as a small block.
            if sel.is_some_and(|(a, b)| (l.para, l.end) >= a && (l.para, l.end) < b) && l.end == p.text.len() {
                let x0 = ox + px(lx + *l.xs.last().unwrap());
                c.fill_rect(x0, top, 5, lh, rgb(190, 212, 248));
            }
        }
        // The header and footer, with this page's number.
        let cw = (self.doc.page_w - m[0] - m[2]) * 64;
        for (band, header) in [(&self.doc.header, true), (&self.doc.footer, false)] {
            let Some(bp) = band else { continue };
            let size = bp.style_at(0).size as i32 * 32;
            let base64 = if header { m[1] * 32 + size * 35 / 100 } else { self.doc.page_h * 64 - m[3] * 32 + size * 35 / 100 };
            let base = oy + px(base64);
            for (x, t, st) in doc::band(&self.doc, bp, page, lay.pages, cw) {
                let gpx = ((st.drawn_size() as i32 * mpp + 1000) / 2000).max(1) as u16;
                let x64 = (ox * 64) + ((m[0] * 64 + x) as i64 * mpp as i64 * 64 / 64000) as i32;
                c.text_face(x64, base, &t, st.face(), gpx, st.color);
            }
        }
    }

    fn word_count(&self) -> usize {
        self.doc.paras.iter().map(|p| p.text.split(|c| c.is_whitespace() || *c == PAGE_BREAK).filter(|w| !w.is_empty()).count()).sum()
    }

    // ---- PDF ------------------------------------------------------------------------------

    pub fn to_pdf(&self) -> Result<Vec<u8>, String> {
        let lay = doc::layout(&self.doc);
        let mut pdf = crate::pdf::write::DocPdf::new(self.doc.page_w, self.doc.page_h);
        let m = self.doc.margin;
        for page in 0..lay.pages {
            pdf.begin_page();
            for &(_, bx, by, bw, bh) in lay.boxes.iter().filter(|b| b.0 == page) {
                let (x, y) = ((m[0] * 64 + bx) as f32 / 64.0, (m[1] * 64 + by) as f32 / 64.0);
                let (w, h) = (bw as f32 / 64.0, bh as f32 / 64.0);
                let t = 0.5;
                let col = 0x787E88;
                pdf.rect(x, y, w + t, t, col);
                pdf.rect(x, y + h, w + t, t, col);
                pdf.rect(x, y, t, h, col);
                pdf.rect(x + w, y, t, h, col);
            }
            for l in lay.lines.iter().filter(|l| l.page == page) {
                let p = &self.doc.paras[l.para];
                if p.is_page_break() {
                    continue;
                }
                let base = (m[1] * 64 + l.y + l.base) as f32 / 64.0;
                let lx = m[0] * 64 + l.x;
                if let Some((mk, mx)) = &l.marker {
                    let st = p.style_at(0);
                    pdf.text(((m[0] * 64 + mx) as f32) / 64.0, base, mk, st.face(), st.size as f32 / 2.0, st.color);
                }
                // Highlights first (under the text), then words.
                for i in l.start..l.end {
                    let st = p.st[i];
                    let (x0, x1) = ((lx + l.xs[i - l.start]) as f32 / 64.0, (lx + l.xs[i - l.start + 1]) as f32 / 64.0);
                    if let Some(h) = st.highlight {
                        pdf.rect(x0, (m[1] * 64 + l.y) as f32 / 64.0, x1 - x0, l.h as f32 / 64.0, h);
                    }
                }
                let mut i = l.start;
                while i < l.end {
                    let st = p.st[i];
                    let x = (lx + l.xs[i - l.start]) as f32 / 64.0;
                    if let Some(im) = self.doc.image_of(&st) {
                        pdf.picture(&im.data, x, base - im.h as f32, im.w as f32, im.h as f32);
                        i += 1;
                        continue;
                    }
                    match p.text[i] {
                        EQUATION => {
                            if let Some(b) = lay.eq(&st) {
                                eq::draw_pdf(&mut pdf, b, x, base, st.color);
                            }
                            i += 1;
                            continue;
                        }
                        FIELD => {
                            let t = self.doc.field_text(st.field, page, lay.pages, l.para, i);
                            pdf.text(x, base - st.rise64() as f32 / 64.0, &t, st.face(), st.drawn_size() as f32 / 2.0, st.color);
                            i += 1;
                            continue;
                        }
                        '\t' if p.p.toc => {
                            let x1 = (lx + l.xs[i - l.start + 1]) as f32 / 64.0;
                            let mut dx = x + 4.0;
                            while dx < x1 - 4.0 {
                                pdf.rect(dx, base - 0.8, 0.8, 0.8, st.color);
                                dx += 4.0;
                            }
                            i += 1;
                            continue;
                        }
                        ' ' | '\t' | '\n' => {
                            i += 1;
                            continue;
                        }
                        _ => {}
                    }
                    let mut j = i;
                    while j < l.end && p.st[j] == st && !matches!(p.text[j], ' ' | '\t' | '\n' | FIELD | EQUATION) {
                        j += 1;
                    }
                    let word: String = p.text[i..j].iter().collect();
                    pdf.text(x, base - st.rise64() as f32 / 64.0, &word, st.face(), st.drawn_size() as f32 / 2.0, st.color);
                    let x1 = (lx + l.xs[j - l.start]) as f32 / 64.0;
                    let t = (st.size as f32 / 2.0 / 18.0).max(0.5);
                    if st.underline {
                        pdf.rect(x, base + t * 1.5, x1 - x, t, st.color);
                    }
                    if st.strike {
                        pdf.rect(x, base - st.size as f32 / 2.0 * 0.3, x1 - x, t, st.color);
                    }
                    i = j;
                }
            }
            // The header and footer.
            let cw = (self.doc.page_w - m[0] - m[2]) * 64;
            for (band, header) in [(&self.doc.header, true), (&self.doc.footer, false)] {
                let Some(bp) = band else { continue };
                let size = bp.style_at(0).size as f32 / 2.0;
                let base = if header { m[1] as f32 / 2.0 + size * 0.35 } else { self.doc.page_h as f32 - m[3] as f32 / 2.0 + size * 0.35 };
                for (x, t, st) in doc::band(&self.doc, bp, page, lay.pages, cw) {
                    pdf.text((m[0] * 64 + x) as f32 / 64.0, base, &t, st.face(), st.drawn_size() as f32 / 2.0, st.color);
                }
            }
            pdf.end_page();
        }
        Ok(pdf.finish())
    }
}

impl DocEditor for WriterEd {
    fn draw(&self, c: &mut Canvas, r: Rect) {
        let a = self.area(r);
        c.fill_rect(a.x, a.y, a.w, a.h, rgb(230, 232, 237));
        let (pw, ph) = self.page_px();
        let sel = self.selection();
        self.with_lay(|lay| {
            c.set_clip(a);
            for page in 0..lay.pages {
                let (ox, oy) = self.page_origin(r, page);
                if oy > a.y + a.h || oy + ph < a.y {
                    continue;
                }
                c.shadow(ox, oy + 2, pw, ph, 2, 10, 60);
                c.fill_rect(ox, oy, pw, ph, rgb(255, 255, 255));
                self.draw_page(c, lay, page, ox, oy, self.mpp(), sel, a, true);
            }
            c.reset_clip();
        });
        // Caret.
        if sel.is_none() {
            let (x, y, h) = self.caret_xy(r, self.cur);
            c.set_clip(a);
            c.fill_rect(x, y, 2, h, rgb(20, 60, 160));
            c.reset_clip();
        }
        c.set_clip(r);
        self.view_h.set(a.h);
        self.draw_find(c, r);
        self.draw_tools(c, r);
        // Status bar.
        let sy = r.y + r.h - STATUS_H;
        c.fill_rect(r.x, sy, r.w, STATUS_H, rgb(244, 246, 250));
        c.fill_rect(r.x, sy, r.w, 1, rgb(220, 224, 232));
        let (page, pages) = self.with_lay(|lay| (lay.lines[lay.line_of(self.cur.0, self.cur.1)].page + 1, lay.pages));
        let mut status = format!("Page {} of {}     {} words", page, pages, self.word_count());
        if let Some(n) = &self.note {
            status = format!("{}     {}", status, n);
        }
        if let Some(n) = self.find.as_ref().map(|f| &f.note).filter(|n| !n.is_empty()) {
            status = format!("{}     {}", status, n);
        }
        c.text(r.x + 14, sy + 6, &status, Size::Small, false, DIM);
        if let Some((pop, _)) = &self.spell {
            pop.draw(c, r);
        }
        self.draw_ask(c, r);
    }

    fn on_right_press(&mut self, x: i32, y: i32, r: Rect) -> EdAction {
        self.spell = None;
        self.menu = None;
        if !self.area(r).contains(x, y) {
            return EdAction::Redraw;
        }
        let p = self.pos_at(r, x, y);
        self.open_spelling(r, p);
        EdAction::Redraw
    }

    fn on_press(&mut self, x: i32, y: i32, r: Rect, now: u64) -> EdAction {
        if let Some(ask) = &self.ask {
            let (d, _, ok, cancel) = self.ask_rects(r, ask.kind);
            if ok.contains(x, y) {
                self.finish_ask();
            } else if cancel.contains(x, y) || !d.contains(x, y) {
                self.ask = None;
            }
            return EdAction::Redraw;
        }
        if let Some((pop, word)) = self.spell.take() {
            match pop.press(x, y, r) {
                crate::spell::Pick::Chosen(ch) => self.apply_spelling(word, ch),
                crate::spell::Pick::Open => self.spell = Some((pop, word)),
                _ => {}
            }
            return EdAction::Redraw;
        }
        if let Some(m) = self.menu {
            for i in 0..self.menu_items(m) {
                if self.menu_item_rect(r, m, i).contains(x, y) {
                    self.pick_menu(m, i);
                    return EdAction::Redraw;
                }
            }
            self.menu = None;
            if self.menu_rect(r, m).contains(x, y) {
                return EdAction::Redraw;
            }
            if let Some((t, _)) = self.tool_rects(r).into_iter().find(|(_, b)| b.contains(x, y)) {
                if matches!(t, Tool::Style | Tool::Font | Tool::Color | Tool::Highlight) {
                    return EdAction::Redraw;
                }
            }
        }
        if let Some((t, _)) = self.tool_rects(r).into_iter().find(|(_, b)| b.contains(x, y)) {
            let a = self.press_tool(t, r);
            return a;
        }
        if self.find.is_some() && self.find_rect(r).contains(x, y) {
            let parts = self.find_parts(r);
            match parts.iter().position(|b| b.contains(x, y)) {
                Some(0) => self.find.as_mut().unwrap().in_with = false,
                Some(1) => {
                    self.find_next(r);
                }
                Some(2) => self.find.as_mut().unwrap().in_with = true,
                Some(3) => self.replace_one(r),
                Some(4) => self.replace_all(),
                Some(5) => self.find = None,
                _ => {}
            }
            return EdAction::Redraw;
        }
        let a = self.area(r);
        if a.contains(x, y) {
            let p = self.pos_at(r, x, y);
            let double = matches!(self.last_click, Some((q, t)) if q == p && crate::clicks::double(t, now));
            self.last_click = Some((p, now));
            self.want_x = None;
            self.pending = None;
            // A double click on an equation: change it.
            let eq_at = |me: &Self, q: Pos| -> Option<u16> {
                let para = &me.doc.paras[q.0];
                [q.1, q.1.wrapping_sub(1)].into_iter().find(|&k| para.text.get(k) == Some(&EQUATION)).map(|k| para.st[k].eq)
            };
            if double && eq_at(self, p).is_some_and(|k| k > 0) {
                let k = eq_at(self, p).unwrap();
                let src = self.doc.equations.get(k as usize - 1).cloned().unwrap_or_default();
                self.ask = Some(Ask { kind: AskKind::Equation(Some(k)), field: crate::textfield::TextField::any(&src, 400, self.keys.shift) });
                self.dragging = false;
                return EdAction::Redraw;
            }
            if double {
                let (w0, w1) = self.word_at(p);
                self.anchor = Some(w0);
                self.cur = w1;
                self.dragging = false;
            } else {
                if !self.keys.shift || self.anchor.is_none() {
                    self.anchor = Some(if self.keys.shift { self.cur } else { p });
                }
                self.cur = p;
                self.dragging = true;
            }
            return EdAction::Redraw;
        }
        EdAction::None
    }

    fn on_drag(&mut self, x: i32, y: i32, r: Rect) -> bool {
        if !self.dragging {
            return false;
        }
        let a = self.area(r);
        if y < a.y {
            self.scroll -= 20;
        } else if y > a.y + a.h {
            self.scroll += 20;
        }
        self.clamp_scroll(r);
        let p = self.pos_at(r, x, y.clamp(a.y, a.y + a.h - 1));
        if p != self.cur {
            self.cur = p;
        }
        true
    }

    fn on_release(&mut self) -> bool {
        self.dragging = false;
        false
    }

    fn on_wheel(&mut self, delta: i8, r: Rect) -> bool {
        let old = self.scroll;
        self.scroll += delta as i32 * 60;
        self.clamp_scroll(r);
        old != self.scroll
    }

    fn on_key(&mut self, sc: u8, r: Rect) -> EdAction {
        if self.ask.is_some() {
            self.keys.feed(sc);
            let ev = self.ask.as_mut().unwrap().field.on_key(sc);
            return match ev {
                crate::textfield::TextEvent::Submit => {
                    self.finish_ask();
                    EdAction::Redraw
                }
                crate::textfield::TextEvent::Cancel => {
                    self.ask = None;
                    EdAction::Redraw
                }
                crate::textfield::TextEvent::Changed => EdAction::Redraw,
                crate::textfield::TextEvent::None => EdAction::None,
            };
        }
        let Some(key) = self.keys.feed(sc) else { return EdAction::None };
        if let Some((mut pop, word)) = self.spell.take() {
            match pop.key(&key) {
                crate::spell::Pick::Open => self.spell = Some((pop, word)),
                crate::spell::Pick::Close => {}
                crate::spell::Pick::Chosen(ch) => self.apply_spelling(word, ch),
                crate::spell::Pick::Pass => return self.on_key_inner(key, r),
            }
            return EdAction::Redraw;
        }
        if crate::spell::is_suggest_key(&key, self.keys.shift) {
            self.menu = None;
            self.open_spelling(r, self.cur);
            // F7 goes on to the next misspelled word.
            if self.spell.is_none() && key == Key::F(7) {
                let paras = &self.doc.paras;
                match crate::spell::next_misspelled(paras.len(), |i| &paras[i].text, self.cur) {
                    Some((pi, s, _)) => {
                        self.cur = (pi, s);
                        self.anchor = None;
                        self.scroll_to_cursor(r);
                        self.open_spelling(r, self.cur);
                    }
                    None => return EdAction::Toast(String::from(if crate::spell::enabled() { "No spelling mistakes found" } else { "Spelling is turned off in Settings" })),
                }
            }
            return EdAction::Redraw;
        }
        self.on_key_inner(key, r)
    }
    fn dirty(&self) -> bool {
        self.dirty
    }

    fn mark_saved(&mut self) {
        self.dirty = false;
        self.note = None;
    }

    fn encode(&mut self, ext: &str) -> Result<Vec<u8>, String> {
        match ext {
            "pdf" => self.to_pdf(),
            "txt" => Ok(self.doc.plain_text().replace('\n', "\r\n").into_bytes()),
            _ => Ok(docx::write(&self.doc)),
        }
    }

    fn picked(&mut self, _purpose: u8, name: &str, bytes: Vec<u8>) -> EdAction {
        let Ok(img) = crate::image::decode(&bytes) else { return EdAction::Message(format!("\"{}\" isn't a picture Solon can read.", name)) };
        // About 96 pixels to the inch, but never wider than the text or taller than 7 inches.
        let cw = self.doc.page_w - self.doc.margin[0] - self.doc.margin[2];
        let mut w = (img.w as i32 * 3 / 4).max(16);
        let mut h = (img.h as i32 * 3 / 4).max(16);
        if w > cw {
            h = h * cw / w;
            w = cw;
        }
        if h > 504 {
            w = w * 504 / h;
            h = 504;
        }
        // Word files hold JPEG or PNG: anything else (or a turned JPEG) goes in as PNG.
        let (bytes, ext) = match crate::image::sniff(&bytes) {
            Some(crate::image::Format::Jpeg) if crate::imgfmt::jpeg_orientation(&bytes) == 1 => (bytes, "jpeg"),
            Some(crate::image::Format::Png) => (bytes, "png"),
            _ => (crate::image::encode_png(&img), "png"),
        };
        self.snapshot(EditKind::None);
        self.doc.images.push(doc::DocImage { data: bytes, ext: String::from(ext), w: w.max(4), h: h.max(4) });
        let mut st = self.cur_style();
        st.img = self.doc.images.len() as u16;
        st.underline = false;
        st.strike = false;
        st.highlight = None;
        self.pending = Some(st);
        self.insert_char(doc::PICTURE);
        // Typing after the picture goes back to plain text style.
        let mut back = st;
        back.img = 0;
        self.pending = Some(back);
        EdAction::Redraw
    }

    fn print_pages(&mut self, _paper: Paper) -> Vec<Canvas> {
        let lay = doc::layout(&self.doc);
        let mpp = 100_000 / 72;
        let (w, h) = ((self.doc.page_w * mpp / 1000) as usize, (self.doc.page_h * mpp / 1000) as usize);
        (0..lay.pages)
            .map(|page| {
                let mut c = Canvas::new(w, h);
                c.px.fill(0xFF_FFFF);
                let clip = Rect::new(0, 0, w as i32, h as i32);
                self.draw_page(&mut c, &lay, page, 0, 0, mpp, None, clip, false);
                c
            })
            .collect()
    }
}


// ---- Find and Replace -------------------------------------------------------------------

impl WriterEd {
    fn find_rect(&self, r: Rect) -> Rect {
        let a = self.area(r);
        let w = 668.min(a.w - 16);
        Rect::new(a.x + a.w - w - 24, a.y + 8, w, 46)
    }

    /// The bar's parts: the Find box, Next, the Replace box, Replace, All, close.
    fn find_parts(&self, r: Rect) -> [Rect; 6] {
        let b = self.find_rect(r);
        let (y, h) = (b.y + 7, 32);
        [
            Rect::new(b.x + 8, y, 190, h),
            Rect::new(b.x + 204, y, 62, h),
            Rect::new(b.x + 278, y, 190, h),
            Rect::new(b.x + 474, y, 84, h),
            Rect::new(b.x + 564, y, 50, h),
            Rect::new(b.x + 624, y, 34, h),
        ]
    }

    /// Open the bar (Ctrl+F, or Ctrl+H to start in "Replace with"). A word or two that's
    /// selected is what it looks for.
    fn open_find(&mut self, replace: bool) {
        let picked = match self.selection() {
            Some((a, b)) if a.0 == b.0 && b.1 - a.1 <= 40 => Some(self.doc.paras[a.0].text[a.1..b.1].iter().filter(|c| !c.is_control()).collect::<String>()),
            _ => None,
        };
        match &mut self.find {
            Some(f) => f.in_with = replace,
            None => self.find = Some(Find { what: picked.unwrap_or_default(), with: String::new(), in_with: replace, note: String::new() }),
        }
    }

    fn draw_find(&self, c: &mut Canvas, r: Rect) {
        let Some(f) = &self.find else { return };
        let b = self.find_rect(r);
        c.shadow(b.x, b.y + 2, b.w, b.h, 8, 10, 60);
        c.round_rect(b.x, b.y, b.w, b.h, 8, rgb(255, 255, 255));
        let parts = self.find_parts(r);
        for (k, (text, hint)) in [(&f.what, "Find"), (&f.with, "Replace with")].into_iter().enumerate() {
            let p = parts[k * 2];
            let on = f.in_with == (k == 1);
            c.round_rect(p.x, p.y, p.w, p.h, 6, if on { ACCENT } else { rgb(200, 205, 214) });
            c.round_rect(p.x + 1, p.y + 1, p.w - 2, p.h - 2, 5, rgb(255, 255, 255));
            // The end of long text stays in view.
            let mut shown: &str = text;
            while text_width(shown, Size::Small, false) > p.w - 22 {
                shown = &shown[shown.chars().next().map_or(0, |ch| ch.len_utf8())..];
            }
            if text.is_empty() {
                c.text(p.x + 10, p.y + 7, hint, Size::Small, false, rgb(150, 156, 166));
            } else {
                c.text(p.x + 10, p.y + 7, shown, Size::Small, false, INK);
            }
            if on {
                c.fill_rect(p.x + 10 + text_width(shown, Size::Small, false) + 1, p.y + 7, 2, 18, ACCENT);
            }
        }
        for (k, label) in [(1, "Next"), (3, "Replace"), (4, "All"), (5, "x")] {
            let p = parts[k];
            c.round_rect(p.x, p.y, p.w, p.h, 6, rgb(232, 236, 243));
            c.text_centered(p.x + p.w / 2, p.y + 7, label, Size::Small, true, INK);
        }
    }

    fn find_key(&mut self, key: Key, r: Rect) {
        let Some(f) = &mut self.find else { return };
        let field = if f.in_with { &mut f.with } else { &mut f.what };
        match key {
            Key::Esc => self.find = None,
            Key::Tab => f.in_with = !f.in_with,
            Key::Backspace => {
                field.pop();
                f.note.clear();
            }
            Key::Char(ch) if !ch.is_control() => {
                if field.chars().count() < 80 {
                    field.push(ch);
                }
                f.note.clear();
            }
            Key::Enter | Key::F(3) => {
                if f.in_with && key == Key::Enter {
                    self.replace_one(r);
                } else {
                    self.find_next(r);
                }
            }
            _ => {}
        }
    }

    /// What's being looked for, in small letters.
    fn needle(&self) -> Vec<char> {
        self.find.as_ref().map(|f| f.what.chars().map(low).collect()).unwrap_or_default()
    }

    /// Select the next place the words are, after the cursor (going round to the top).
    fn find_next(&mut self, r: Rect) -> bool {
        let needle = self.needle();
        if needle.is_empty() {
            return false;
        }
        let start = self.selection().map_or(self.cur, |(_, b)| b);
        let n = self.doc.paras.len();
        let mut hit = None;
        'all: for k in 0..=n {
            let pi = (start.0 + k) % n;
            let t = &self.doc.paras[pi].text;
            let from = if k == 0 { start.1 } else { 0 };
            for p in from..=t.len().saturating_sub(needle.len()) {
                if p + needle.len() <= t.len() && t[p..p + needle.len()].iter().map(|c| low(*c)).eq(needle.iter().copied()) {
                    hit = Some((pi, p));
                    break 'all;
                }
            }
        }
        let note = match hit {
            Some((pi, p)) => {
                self.anchor = Some((pi, p));
                self.cur = (pi, p + needle.len());
                self.want_x = None;
                self.pending = None;
                self.scroll_to_cursor(r);
                // Not underneath the bar itself.
                let (_, y, _) = self.caret_xy(r, self.cur);
                let top = self.area(r).y + 70;
                if y < top {
                    self.scroll -= top - y;
                    self.clamp_scroll(r);
                }
                String::new()
            }
            None => String::from("Not found in this document"),
        };
        if let Some(f) = &mut self.find {
            f.note = note;
        }
        hit.is_some()
    }

    /// Whether the selection is the words being looked for.
    fn on_a_find(&self) -> bool {
        let needle = self.needle();
        match self.selection() {
            Some((a, b)) if a.0 == b.0 && !needle.is_empty() => self.doc.paras[a.0].text[a.1..b.1].iter().map(|c| low(*c)).eq(needle.iter().copied()),
            _ => false,
        }
    }

    /// Replace the found words that are selected, and go to the next.
    fn replace_one(&mut self, r: Rect) {
        if self.on_a_find() {
            let with: Vec<char> = self.find.as_ref().map(|f| f.with.chars().collect()).unwrap_or_default();
            self.snapshot(EditKind::None);
            self.delete_selection();
            for ch in with {
                self.insert_char(ch);
            }
            self.changed();
        }
        self.find_next(r);
    }

    fn replace_all(&mut self) {
        let needle = self.needle();
        if needle.is_empty() {
            return;
        }
        let with: Vec<char> = self.find.as_ref().map(|f| f.with.chars().collect()).unwrap_or_default();
        let mut paras = self.doc.paras.clone();
        let mut count = 0;
        for p in paras.iter_mut().filter(|p| !p.is_page_break()) {
            let mut i = 0;
            while i + needle.len() <= p.text.len() {
                if p.text[i..i + needle.len()].iter().map(|c| low(*c)).eq(needle.iter().copied()) {
                    let st = p.st[i];
                    p.text.splice(i..i + needle.len(), with.iter().copied());
                    p.st.splice(i..i + needle.len(), core::iter::repeat(st).take(with.len()));
                    i += with.len();
                    count += 1;
                } else {
                    i += 1;
                }
            }
        }
        if count > 0 {
            self.snapshot(EditKind::None);
            self.doc.paras = paras;
            self.anchor = None;
            self.fix_cursor();
            self.changed();
        }
        if let Some(f) = &mut self.find {
            f.note = match count {
                0 => String::from("Not found in this document"),
                1 => String::from("1 replaced (Undo puts it back)"),
                n => format!("{} replaced (Undo puts them back)", n),
            };
        }
    }
}

impl WriterEd {
    /// Open spelling suggestions if the word at `p` is misspelled.
    fn open_spelling(&mut self, r: Rect, p: Pos) {
        let text = &self.doc.paras[p.0].text;
        if let Some((s, e)) = crate::spell::misspelled_at(text, p.1) {
            let word: String = text[s..e].iter().collect();
            let (x, y, h) = self.caret_xy(r, (p.0, s));
            self.spell = Some((crate::spell::Popup::new(&word, x, y + h), (p.0, s, e)));
        }
    }

    fn apply_spelling(&mut self, (pi, s, e): (usize, usize, usize), ch: crate::spell::Choice) {
        let crate::spell::Choice::Replace(new) = &ch else {
            let mut t = self.doc.paras[pi].text.clone();
            crate::spell::apply(&mut t, (s, e), &ch);
            return;
        };
        if self.doc.paras.get(pi).is_none_or(|p| e > p.text.len()) {
            return;
        }
        self.snapshot(EditKind::None);
        let new: Vec<char> = new.chars().collect();
        let n = new.len();
        let p = &mut self.doc.paras[pi];
        let st = p.st[s];
        p.text.splice(s..e, new);
        p.st.splice(s..e, core::iter::repeat_n(st, n));
        // Keep the caret where it was in the text.
        if self.cur.0 == pi && self.cur.1 >= e {
            self.cur.1 = self.cur.1 + n - (e - s);
        } else if self.cur.0 == pi && self.cur.1 > s {
            self.cur.1 = s + n;
        }
        self.anchor = None;
        self.changed();
    }
}

impl WriterEd {
    fn on_key_inner(&mut self, key: Key, r: Rect) -> EdAction {
        match key {
            Key::Ctrl('f') | Key::Ctrl('h') => {
                self.menu = None;
                self.open_find(key == Key::Ctrl('h'));
                return EdAction::Redraw;
            }
            // While the bar is open, typing goes to it (Ctrl shortcuts still reach the page).
            Key::Ctrl(_) => {}
            _ if self.find.is_some() => {
                self.find_key(key, r);
                return EdAction::Redraw;
            }
            _ => {}
        }
        if self.menu.is_some() {
            if key == Key::Esc {
                self.menu = None;
                return EdAction::Redraw;
            }
            self.menu = None;
        }
        let (shift, ctrl) = (self.keys.shift, self.keys.ctrl);
        // Inside a table row: Tab moves between cells, Enter starts a new line in the cell, and
        // the edges of cells can't be deleted (that would merge them).
        if self.doc.paras[self.cur.0].row.is_some() && self.selection().is_none() {
            let (pi, i) = self.cur;
            let t = &self.doc.paras[pi].text;
            match key {
                Key::Tab => {
                    self.next_cell(!shift);
                    self.scroll_to_cursor(r);
                    return EdAction::Redraw;
                }
                Key::Enter if !ctrl => {
                    self.snapshot(EditKind::None);
                    self.insert_char('\n');
                    self.scroll_to_cursor(r);
                    return EdAction::Redraw;
                }
                Key::Backspace if i == 0 || t[i - 1] == '\t' => return EdAction::None,
                Key::Delete if i >= t.len() || t[i] == '\t' => return EdAction::None,
                _ => {}
            }
        }
        let before = self.cur;
        let mut moved = false;
        match key {
            Key::Char(ch) => {
                self.snapshot(if ch == ' ' { EditKind::None } else { EditKind::Type });
                self.insert_char(ch);
            }
            Key::Tab => {
                let p = self.cur_pstyle();
                if self.cur.1 == 0 && (p.list != List::None) {
                    self.press_tool(if shift { Tool::Outdent } else { Tool::Indent }, r);
                } else {
                    self.snapshot(EditKind::None);
                    self.insert_char('\t');
                }
            }
            Key::Enter if ctrl => {
                self.snapshot(EditKind::None);
                self.insert_page_break();
            }
            Key::Enter if shift => {
                self.snapshot(EditKind::None);
                self.insert_char('\n');
            }
            Key::Enter => {
                self.snapshot(EditKind::None);
                self.split_para();
            }
            Key::Backspace => {
                self.snapshot(EditKind::Delete);
                self.backspace();
            }
            Key::Delete => {
                self.snapshot(EditKind::Delete);
                self.delete();
            }
            Key::Left | Key::Right | Key::Up | Key::Down | Key::Home | Key::End | Key::PageUp | Key::PageDown => {
                moved = true;
                self.pending = None;
                if !shift {
                    if let Some((a, b)) = self.selection() {
                        if matches!(key, Key::Left | Key::Right) {
                            self.cur = if key == Key::Left { a } else { b };
                            self.anchor = None;
                            self.scroll_to_cursor(r);
                            return EdAction::Redraw;
                        }
                    }
                }
                let (pi, i) = self.cur;
                let n = self.doc.paras.len();
                match key {
                    Key::Left if ctrl => {
                        let t = &self.doc.paras[pi].text;
                        let mut j = i;
                        while j > 0 && !t[j - 1].is_alphanumeric() {
                            j -= 1;
                        }
                        while j > 0 && t[j - 1].is_alphanumeric() {
                            j -= 1;
                        }
                        self.cur = if i == 0 && pi > 0 { (pi - 1, self.doc.paras[pi - 1].text.len()) } else { (pi, j) };
                    }
                    Key::Right if ctrl => {
                        let t = &self.doc.paras[pi].text;
                        let mut j = i;
                        while j < t.len() && t[j].is_alphanumeric() {
                            j += 1;
                        }
                        while j < t.len() && !t[j].is_alphanumeric() {
                            j += 1;
                        }
                        self.cur = if i == t.len() && pi + 1 < n { (pi + 1, 0) } else { (pi, j) };
                    }
                    Key::Left => self.cur = if i > 0 { (pi, i - 1) } else if pi > 0 { (pi - 1, self.doc.paras[pi - 1].text.len()) } else { (pi, i) },
                    Key::Right => self.cur = if i < self.doc.paras[pi].text.len() { (pi, i + 1) } else if pi + 1 < n { (pi + 1, 0) } else { (pi, i) },
                    Key::Up => self.move_vert(r, -1),
                    Key::Down => self.move_vert(r, 1),
                    Key::PageUp => {
                        let h = self.view_h.get();
                        self.scroll -= h - 40;
                        self.clamp_scroll(r);
                        self.move_vert(r, -(h - 40));
                    }
                    Key::PageDown => {
                        let h = self.view_h.get();
                        self.scroll += h - 40;
                        self.clamp_scroll(r);
                        self.move_vert(r, h - 40);
                    }
                    Key::Home if ctrl => self.cur = (0, 0),
                    Key::End if ctrl => self.cur = (n - 1, self.doc.paras[n - 1].text.len()),
                    Key::Home | Key::End => {
                        let (s, e) = self.with_lay(|lay| {
                            let l = &lay.lines[lay.line_of(pi, i)];
                            (l.start, l.end)
                        });
                        let len = self.doc.paras[pi].text.len();
                        self.cur = if key == Key::Home { (pi, s) } else { (pi, if e < len { e.saturating_sub(1).max(s) } else { e }) };
                    }
                    _ => {}
                }
                if !matches!(key, Key::Up | Key::Down | Key::PageUp | Key::PageDown) {
                    self.want_x = None;
                }
            }
            Key::Ctrl('b') => {
                self.press_tool(Tool::Bold, r);
            }
            Key::Ctrl('i') => {
                self.press_tool(Tool::Italic, r);
            }
            Key::Ctrl('u') => {
                self.press_tool(Tool::Underline, r);
            }
            Key::Ctrl('e') => {
                self.press_tool(Tool::Center, r);
            }
            Key::Ctrl('l') => {
                self.press_tool(Tool::Left, r);
            }
            Key::Ctrl('r') => {
                self.press_tool(Tool::Right, r);
            }
            Key::Ctrl('j') => {
                self.press_tool(Tool::Justify, r);
            }
            Key::Ctrl(']') => {
                self.press_tool(Tool::SizeUp, r);
            }
            Key::Ctrl('[') => {
                self.press_tool(Tool::SizeDown, r);
            }
            Key::Ctrl('s') => return EdAction::Save,
            Key::Ctrl('p') => return EdAction::Print,
            Key::Ctrl('z') => self.do_undo(),
            Key::Ctrl('y') => self.do_redo(),
            Key::Ctrl('a') => {
                self.anchor = Some((0, 0));
                let n = self.doc.paras.len();
                self.cur = (n - 1, self.doc.paras[n - 1].text.len());
                return EdAction::Redraw;
            }
            Key::Ctrl('c') => {
                self.copy();
                return EdAction::Redraw;
            }
            Key::Ctrl('x') => {
                if self.selection().is_some() {
                    self.copy();
                    self.snapshot(EditKind::None);
                    self.delete_selection();
                }
            }
            Key::Ctrl('v') => self.paste(),
            Key::Ctrl('=') => {
                self.press_tool(Tool::ZoomIn, r);
                return EdAction::Redraw;
            }
            Key::Ctrl('-') => {
                self.press_tool(Tool::ZoomOut, r);
                return EdAction::Redraw;
            }
            Key::Esc => return EdAction::Close,
            _ => return EdAction::None,
        }
        if moved {
            if shift {
                if self.anchor.is_none() {
                    self.anchor = Some(before);
                }
            } else {
                self.anchor = None;
            }
        } else if !matches!(key, Key::Ctrl(_)) {
            self.anchor = None;
        }
        self.scroll_to_cursor(r);
        EdAction::Redraw
    }
}

/// Scale a picture to exactly w x h (box filter when shrinking, nearest when enlarging).
fn scale_image(src: &crate::image::Image, w: usize, h: usize) -> crate::image::Image {
    if w <= src.w && h <= src.h {
        let s = src.shrink_to_fit(w, h);
        if s.w == w && s.h == h {
            return s;
        }
    }
    let mut px = alloc::vec![0u32; w * h];
    for y in 0..h {
        let sy = (y * src.h / h.max(1)).min(src.h - 1);
        for x in 0..w {
            px[y * w + x] = src.px[sy * src.w + (x * src.w / w.max(1)).min(src.w - 1)];
        }
    }
    crate::image::Image { w, h, px, opaque: src.opaque }
}

impl WriterEd {
    fn draw_picture(&self, c: &mut Canvas, img: u16, x: i32, y: i32, w: i32, h: i32) {
        if w <= 0 || h <= 0 || w > 6000 || h > 6000 {
            return;
        }
        let key = (img, w, h);
        let cached = self.pics.borrow().get(&key).cloned();
        let pic = match cached {
            Some(p) => p,
            None => {
                let decoded = self.doc.images.get(img as usize - 1).and_then(|im| crate::image::decode(&im.data).ok()).map(|d| alloc::rc::Rc::new(scale_image(&d, w as usize, h as usize)));
                let mut m = self.pics.borrow_mut();
                if m.len() > 40 {
                    m.clear();
                }
                m.insert(key, decoded.clone());
                decoded
            }
        };
        match pic {
            Some(p) => c.draw_image(&p, x, y),
            None => {
                // A kind of picture Solon can't show (kept in the file all the same).
                c.fill_rect(x, y, w, h, rgb(236, 238, 242));
                c.outline_rect(x, y, w, h, rgb(190, 196, 206));
                c.text_centered(x + w / 2, y + h / 2 - 8, "Picture", Size::Small, false, DIM);
            }
        }
    }
}

impl WriterEd {
    fn in_table(&self) -> bool {
        self.doc.paras[self.cur.0].row.is_some()
    }

    /// Tab / Shift+Tab in a table. Tab in the last cell adds a row, as in Word.
    fn next_cell(&mut self, forward: bool) {
        let (pi, i) = self.cur;
        let text = &self.doc.paras[pi].text;
        let table = self.doc.paras[pi].row.as_ref().map(|r| r.table);
        if forward {
            if let Some(t) = (i..text.len()).find(|&k| text[k] == '\t') {
                self.cur = (pi, t + 1);
            } else if self.doc.paras.get(pi + 1).and_then(|p| p.row.as_ref()).map(|r| r.table) == table {
                self.cur = (pi + 1, 0);
            } else {
                self.snapshot(EditKind::None);
                self.add_row();
            }
        } else {
            let start = text[..i].iter().rposition(|&c| c == '\t').map(|k| k + 1).unwrap_or(0);
            if start > 0 {
                let prev = text[..start - 1].iter().rposition(|&c| c == '\t').map(|k| k + 1).unwrap_or(0);
                self.cur = (pi, prev);
            } else if pi > 0 && self.doc.paras[pi - 1].row.as_ref().map(|r| r.table) == table {
                let pt = &self.doc.paras[pi - 1].text;
                let last = pt.iter().rposition(|&c| c == '\t').map(|k| k + 1).unwrap_or(0);
                self.cur = (pi - 1, last);
            }
        }
        self.anchor = None;
        self.want_x = None;
    }

    /// A new empty row under the cursor's row, with the same columns.
    fn add_row(&mut self) {
        let pi = self.cur.0;
        let p = &self.doc.paras[pi];
        let Some(row) = p.row.clone() else { return };
        let tabs = p.text.iter().filter(|&&c| c == '\t').count();
        let mut st = p.style_at(0);
        st.img = 0;
        let mut np = Para::new(p.p, st);
        np.row = Some(row);
        for _ in 0..tabs {
            np.text.push('\t');
            np.st.push(st);
        }
        self.doc.paras.insert(pi + 1, np);
        self.cur = (pi + 1, 0);
        self.changed();
    }

    /// The Table button: add a row when in a table, otherwise put in a 3 x 3 table.
    fn table_button(&mut self) {
        self.snapshot(EditKind::None);
        if self.in_table() {
            self.add_row();
            return;
        }
        let cw = self.doc.page_w - self.doc.margin[0] - self.doc.margin[2];
        let id = self.doc.paras.iter().filter_map(|p| p.row.as_ref().map(|r| r.table)).max().unwrap_or(0) + 1;
        let mut st = self.cur_style();
        st.img = 0;
        let pi = self.cur.0;
        // Start the table on its own line.
        let at = if self.doc.paras[pi].text.is_empty() {
            self.doc.paras.remove(pi);
            pi
        } else {
            pi + 1
        };
        for k in 0..3 {
            let mut np = Para::new(PStyle::NORMAL, st);
            np.p.after = 0;
            np.row = Some(doc::Row { table: id, widths: alloc::vec![cw / 3; 3] });
            for _ in 0..2 {
                np.text.push('\t');
                np.st.push(st);
            }
            self.doc.paras.insert(at + k, np);
        }
        // A normal line after it, to carry on typing.
        if self.doc.paras.get(at + 3).is_none_or(|p| p.row.is_some()) {
            self.doc.paras.insert(at + 3, Para::new(PStyle::NORMAL, st));
        }
        self.cur = (at, 0);
        self.anchor = None;
        self.changed();
    }
}


// ---- fields, equations, the contents, headers and footers, tables ----------------------

impl WriterEd {
    fn ask_rects(&self, r: Rect, kind: AskKind) -> (Rect, Rect, Rect, Rect) {
        let w = 600.min(r.w - 32);
        let h = if matches!(kind, AskKind::Equation(_)) { 300 } else { 190 };
        let h = h.min(r.h - 16);
        let d = Rect::new(r.x + (r.w - w) / 2, r.y + (r.h - h) / 2, w, h);
        let field = Rect::new(d.x + 20, d.y + 58, d.w - 40, 38);
        let ok = Rect::new(d.x + d.w - 20 - 100, d.y + d.h - 52, 100, 36);
        let cancel = Rect::new(ok.x - 10 - 100, ok.y, 100, 36);
        (d, field, ok, cancel)
    }

    fn draw_ask(&self, c: &mut Canvas, r: Rect) {
        let Some(ask) = &self.ask else { return };
        c.fill_rect_alpha(r.x, r.y, r.w, r.h, 0, 90);
        let (d, field, ok, cancel) = self.ask_rects(r, ask.kind);
        c.shadow(d.x, d.y + 4, d.w, d.h, 12, 16, 90);
        c.round_rect(d.x, d.y, d.w, d.h, 12, rgb(255, 255, 255));
        let (title, hint) = match ask.kind {
            AskKind::Header => ("Header", "Words at the top of every page. {page} is the page number, {pages} how many."),
            AskKind::Footer => ("Footer", "Words at the bottom of every page. {page} is the page number, {pages} how many."),
            AskKind::Equation(_) => ("Equation", "Like x^2, (a+b)/c, sqrt(x), sum_(i=1)^n, int_0^1, \\alpha, <=, ->"),
            AskKind::Formula => ("Formula", "A1 is the top-left cell. ABOVE, LEFT: the numbers there. SUM, AVERAGE, MAX ..."),
        };
        c.text(d.x + 20, d.y + 18, title, Size::Medium, true, INK);
        ask.field.draw(c, field);
        let hint = crate::photos::ellipsize(hint, d.w - 40, Size::Small, false);
        c.text(d.x + 20, field.y + field.h + 8, &hint, Size::Small, false, DIM);
        if let AskKind::Equation(_) = ask.kind {
            // What it will look like.
            let pv = Rect::new(d.x + 20, field.y + field.h + 32, d.w - 40, ok.y - field.y - field.h - 42);
            c.round_rect(pv.x, pv.y, pv.w, pv.h, 8, rgb(246, 247, 250));
            if !ask.field.text.trim().is_empty() {
                let b = eq::typeset(&ask.field.text, 15.0);
                let k = (1.6f32).min((pv.w - 20) as f32 / b.w.max(1.0)).min((pv.h - 10) as f32 / (b.asc + b.desc).max(1.0));
                let x = pv.x as f32 + (pv.w as f32 - b.w * k) / 2.0;
                let base = pv.y as f32 + (pv.h as f32 - (b.asc + b.desc) * k) / 2.0 + b.asc * k;
                let saved = c.clip_rect();
                c.set_clip(pv);
                eq::draw(c, &b, x, base, k, INK);
                c.set_clip(saved);
            }
        }
        c.round_rect(ok.x, ok.y, ok.w, ok.h, 8, ACCENT);
        c.text_centered(ok.x + ok.w / 2, ok.y + 9, "OK", Size::Small, true, rgb(255, 255, 255));
        c.round_rect(cancel.x, cancel.y, cancel.w, cancel.h, 8, rgb(234, 237, 242));
        c.text_centered(cancel.x + cancel.w / 2, cancel.y + 9, "Cancel", Size::Small, true, INK);
    }

    fn finish_ask(&mut self) {
        let Some(ask) = self.ask.take() else { return };
        let text = String::from(ask.field.text.trim());
        match ask.kind {
            AskKind::Header | AskKind::Footer => {
                self.snapshot(EditKind::None);
                let old = if ask.kind == AskKind::Header { &self.doc.header } else { &self.doc.footer };
                let align = old.as_ref().map_or(Align::Center, |p| p.p.align);
                let band = if text.is_empty() { None } else { Some(self.make_band(&text, align)) };
                if ask.kind == AskKind::Header {
                    self.doc.header = band;
                } else {
                    self.doc.footer = band;
                }
                self.changed();
            }
            AskKind::Equation(None) => {
                if !text.is_empty() {
                    self.snapshot(EditKind::None);
                    self.doc.equations.push(text);
                    let k = self.doc.equations.len() as u16;
                    self.insert_object(EQUATION, |st| st.eq = k);
                }
            }
            AskKind::Equation(Some(k)) => {
                if !text.is_empty() && (k as usize) <= self.doc.equations.len() {
                    self.snapshot(EditKind::None);
                    self.doc.equations[k as usize - 1] = text;
                    self.changed();
                }
            }
            AskKind::Formula => {
                if !text.is_empty() {
                    let code = if text.starts_with('=') { text } else { format!("={}", text) };
                    self.insert_field(&code);
                }
            }
        }
    }

    /// A character standing for a field, an equation or the like, put in at the cursor; what's
    /// typed after it is plain text.
    fn insert_object(&mut self, ch: char, set: impl Fn(&mut Style)) {
        let mut st = self.cur_style().plain();
        set(&mut st);
        self.pending = Some(st);
        self.insert_char(ch);
        self.pending = Some(st.plain());
    }

    fn insert_field(&mut self, code: &str) {
        self.snapshot(EditKind::None);
        self.doc.fields.push(String::from(code));
        let k = self.doc.fields.len() as u16;
        self.insert_object(FIELD, |st| st.field = k);
    }

    /// A header or footer line from words with {page} and {pages} in them.
    fn make_band(&mut self, text: &str, align: Align) -> Para {
        let st = Style { size: 20, color: rgb(70, 76, 88), ..Style::NORMAL };
        let mut p = Para::new(PStyle { align, after: 0, ..PStyle::NORMAL }, st);
        let mut rest = text;
        while !rest.is_empty() {
            let token = ["{page}", "{pages}", "{date}"].iter().filter_map(|t| rest.find(t).map(|i| (i, *t))).min();
            match token {
                Some((i, t)) => {
                    for ch in rest[..i].chars() {
                        p.text.push(ch);
                        p.st.push(st);
                    }
                    let code = match t {
                        "{page}" => "PAGE",
                        "{pages}" => "NUMPAGES",
                        _ => "DATE",
                    };
                    self.doc.fields.push(String::from(code));
                    p.text.push(FIELD);
                    p.st.push(Style { field: self.doc.fields.len() as u16, ..st });
                    rest = &rest[i + t.len()..];
                }
                None => {
                    for ch in rest.chars() {
                        p.text.push(ch);
                        p.st.push(st);
                    }
                    rest = "";
                }
            }
        }
        p
    }

    /// A header or footer back to words with {page} and {pages}.
    fn band_text(&self, p: &Para) -> String {
        let mut out = String::new();
        for (k, &ch) in p.text.iter().enumerate() {
            if ch == FIELD {
                let code = self.doc.fields.get(p.st[k].field as usize - 1).map(|c| c.trim().to_ascii_uppercase()).unwrap_or_default();
                out.push_str(match code.split_whitespace().next().unwrap_or("") {
                    "PAGE" => "{page}",
                    "NUMPAGES" | "SECTIONPAGES" => "{pages}",
                    _ => "{date}",
                });
            } else {
                out.push(ch);
            }
        }
        out
    }

    /// Put in a table of contents at the cursor: a title, then a line for each heading with
    /// its page number. It keeps itself up to date as the document changes.
    fn insert_contents(&mut self) {
        if self.doc.paras.iter().any(|p| p.p.toc) {
            self.note = Some(String::from("The document already has a table of contents"));
            return;
        }
        self.snapshot(EditKind::None);
        let pi = self.cur.0;
        let at = if self.doc.paras[pi].text.is_empty() && self.doc.paras[pi].row.is_none() {
            self.doc.paras.remove(pi);
            pi
        } else if self.cur.1 == 0 {
            pi
        } else {
            pi + 1
        };
        let st = Style { size: 32, bold: true, color: rgb(30, 70, 140), ..Style::NORMAL };
        let mut title = Para::new(PStyle { toc: true, after: 10, ..PStyle::NORMAL }, st);
        for ch in "Contents".chars() {
            title.text.push(ch);
            title.st.push(st);
        }
        self.doc.paras.insert(at, title);
        // A line to carry on after it, if there's none.
        if self.doc.paras.get(at + 1).is_none() {
            self.doc.paras.push(Para::new(PStyle::NORMAL, Style::NORMAL));
        }
        self.cur = (at + 1, 0);
        self.anchor = None;
        self.changed();
        if self.doc.headings().is_empty() {
            self.note = Some(String::from("The contents list headings: make some lines Heading 1, 2 or 3"));
        }
    }

    /// The table of contents brought up to date: a line for each heading, with the page it's
    /// on now (twice over if putting the lines in moved the headings onto other pages).
    fn refresh_toc(&mut self) {
        for _ in 0..3 {
            let Some(s) = self.doc.paras.iter().position(|p| p.p.toc) else { return };
            let mut e = s + 1;
            while e < self.doc.paras.len() && self.doc.paras[e].p.toc {
                e += 1;
            }
            let lay = doc::layout(&self.doc);
            let entries: Vec<Para> = self
                .doc
                .headings()
                .into_iter()
                .map(|(i, level, t)| {
                    let page = lay.lines.iter().find(|l| l.para == i).map_or(1, |l| l.page + 1);
                    let st = Style { bold: level == 0, ..Style::NORMAL };
                    let mut p = Para::new(PStyle { toc: true, indent: level, after: 3, ..PStyle::NORMAL }, st);
                    for ch in t.chars().chain(core::iter::once('\t')).chain(format!("{}", page).chars()) {
                        p.text.push(ch);
                        p.st.push(st);
                    }
                    p
                })
                .collect();
            if !entries.is_empty() && self.note.as_deref().is_some_and(|n| n.starts_with("The contents list headings")) {
                self.note = None;
            }
            let old = &self.doc.paras[s + 1..e];
            if old.len() == entries.len() && old.iter().zip(&entries).all(|(a, b)| a.text == b.text && a.p.indent == b.p.indent) {
                *self.lay.borrow_mut() = Some(lay);
                return;
            }
            let (old_n, new_n) = ((e - s - 1) as i64, entries.len() as i64);
            self.doc.paras.splice(s + 1..e, entries);
            let fix = |p: Pos, title_len: usize| -> Pos {
                if p.0 >= e {
                    ((p.0 as i64 + new_n - old_n) as usize, p.1)
                } else if p.0 > s {
                    (s, title_len)
                } else {
                    p
                }
            };
            let tl = self.doc.paras[s].text.len();
            self.cur = fix(self.cur, tl);
            self.anchor = self.anchor.map(|a| fix(a, tl));
            *self.lay.borrow_mut() = None;
        }
    }

    // ---- tables ----

    /// The table the cursor is in: its first and last rows (paragraphs).
    fn table_span(&self) -> Option<(usize, usize)> {
        let pi = self.cur.0;
        let id = self.doc.paras[pi].row.as_ref()?.table;
        let same = |k: usize| self.doc.paras.get(k).and_then(|p| p.row.as_ref()).map(|r| r.table) == Some(id);
        let mut a = pi;
        while a > 0 && same(a - 1) {
            a -= 1;
        }
        let mut b = pi;
        while same(b + 1) {
            b += 1;
        }
        Some((a, b))
    }

    /// Which cell of its row the cursor is in.
    fn cell_index(&self) -> usize {
        let (pi, i) = self.cur;
        self.doc.paras[pi].text[..i.min(self.doc.paras[pi].text.len())].iter().filter(|&&c| c == '\t').count()
    }

    /// Where cell `k` of a row starts and ends (characters).
    fn cell_range(p: &Para, k: usize) -> (usize, usize) {
        let mut start = 0;
        let mut n = 0;
        for (i, &ch) in p.text.iter().enumerate() {
            if ch == '\t' {
                if n == k {
                    return (start, i);
                }
                n += 1;
                start = i + 1;
            }
        }
        (start, p.text.len())
    }

    fn table_row(&mut self, below: bool) {
        let Some(_) = self.table_span() else { return };
        self.snapshot(EditKind::None);
        let pi = self.cur.0;
        let p = &self.doc.paras[pi];
        let tabs = p.text.iter().filter(|&&c| c == '\t').count();
        let st = p.style_at(0).plain();
        let mut np = Para::new(p.p, st);
        np.row = p.row.clone();
        for _ in 0..tabs {
            np.text.push('\t');
            np.st.push(st);
        }
        let at = if below { pi + 1 } else { pi };
        self.doc.paras.insert(at, np);
        self.cur = (at, 0);
        self.anchor = None;
        self.changed();
    }

    fn table_col(&mut self, right: bool) {
        let Some((a, b)) = self.table_span() else { return };
        self.snapshot(EditKind::None);
        let k = self.cell_index();
        let cw = self.doc.page_w - self.doc.margin[0] - self.doc.margin[2];
        for pi in a..=b {
            let p = &mut self.doc.paras[pi];
            let (s, e) = Self::cell_range(p, k);
            let at = if right { e } else { s };
            let st = p.style_at(at).plain();
            p.text.insert(at, '\t');
            p.st.insert(at, st);
            if let Some(row) = &mut p.row {
                // The new column as wide as the others on average; all squeezed to fit.
                let n = row.widths.len().max(1) as i32;
                let avg = row.widths.iter().sum::<i32>() / n;
                let idx = if right { (k + 1).min(row.widths.len()) } else { k.min(row.widths.len()) };
                row.widths.insert(idx, avg.max(30));
                let total: i32 = row.widths.iter().sum();
                if total > cw && total > 0 {
                    for w in row.widths.iter_mut() {
                        *w = *w * cw / total;
                    }
                }
            }
        }
        // The cursor into the new column.
        let p = &self.doc.paras[self.cur.0];
        let (s, _) = Self::cell_range(p, if right { k + 1 } else { k });
        self.cur.1 = s;
        self.anchor = None;
        self.changed();
    }

    fn table_del_row(&mut self) {
        let Some((a, b)) = self.table_span() else { return };
        if a == b {
            return self.table_del();
        }
        self.snapshot(EditKind::None);
        let pi = self.cur.0;
        self.doc.paras.remove(pi);
        self.cur = (pi.min(b - 1), 0);
        self.anchor = None;
        self.changed();
    }

    fn table_del_col(&mut self) {
        let Some((a, b)) = self.table_span() else { return };
        let cols = self.doc.paras[a].text.iter().filter(|&&c| c == '\t').count() + 1;
        if cols <= 1 {
            return self.table_del();
        }
        self.snapshot(EditKind::None);
        let k = self.cell_index();
        for pi in a..=b {
            let p = &mut self.doc.paras[pi];
            let (s, e) = Self::cell_range(p, k);
            // The cell and the tab that ends it (the last one: the tab before it).
            let (s, e) = if e < p.text.len() { (s, e + 1) } else { (s.saturating_sub(1), e) };
            p.text.drain(s..e);
            p.st.drain(s..e);
            if let Some(row) = &mut p.row {
                if k < row.widths.len() {
                    let gone = row.widths.remove(k);
                    // The rest share the room it had.
                    let n = row.widths.len().max(1) as i32;
                    for w in row.widths.iter_mut() {
                        *w += gone / n;
                    }
                }
            }
        }
        let p = &self.doc.paras[self.cur.0];
        let (s, _) = Self::cell_range(p, k.min(cols - 2));
        self.cur.1 = s;
        self.anchor = None;
        self.changed();
    }

    fn table_del(&mut self) {
        let Some((a, b)) = self.table_span() else { return };
        self.snapshot(EditKind::None);
        self.doc.paras.drain(a..=b);
        if self.doc.paras.get(a).is_none_or(|p| p.row.is_some()) {
            self.doc.paras.insert(a, Para::new(PStyle::NORMAL, Style::NORMAL));
        }
        self.cur = (a, 0);
        self.anchor = None;
        self.changed();
    }

    /// What's typed in a document (for tests).
    #[allow(dead_code)] // (for the editor checks: tools/edittest)
    pub fn doc(&self) -> &Doc {
        &self.doc
    }
    #[allow(dead_code)]
    pub fn encode_doc(&self) -> Vec<u8> {
        docx::write(&self.doc)
    }
    #[allow(dead_code)] // (for the editor checks: tools/edittest)
    pub fn cursor(&self) -> (usize, usize) {
        self.cur
    }
    #[allow(dead_code)]
    pub fn put_cursor(&mut self, p: (usize, usize)) {
        self.cur = p;
        self.anchor = None;
        self.fix_cursor();
    }
    #[allow(dead_code)]
    pub fn select(&mut self, a: (usize, usize), b: (usize, usize)) {
        self.anchor = Some(a);
        self.cur = b;
    }
    #[allow(dead_code)]
    pub fn asking(&self) -> bool {
        self.ask.is_some()
    }
    #[allow(dead_code)]
    pub fn layout_now(&self) -> Layout {
        doc::layout(&self.doc)
    }
}
