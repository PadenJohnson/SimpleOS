//! The spreadsheet editor: a grid with a formula bar, a toolbar in four tabs (Home, Insert,
//! Data, View), sheet tabs, undo and redo, copy/paste, and a menu (right-click, or "Rows")
//! to put rows and columns in or take them out.
//!
//! Home: bold, italic, underline, strikethrough, text sizes, colours, fills, borders,
//! alignment, wrapping long text, number formats, column widths. Insert: charts of the
//! selected cells (column, bar, line, area, pie, scatter with a trend line), a function
//! from the list of all of them by kind, Sum, today's date, joining cells. Data: sorting,
//! carrying a series on down or across, Goal Seek. View: rows and columns kept in view.
//! Dragging the small square at the selection's corner carries a pattern on (`doc::fill`);
//! dragging a column's or row's edge resizes it (a double click fits it to what's in it).
//! While a formula is typed, the functions whose names start with what's typed are offered,
//! and inside a function's brackets what it takes is shown (`doc::fnhelp`).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::doc::chart::{self, Chart};
use crate::doc::fill::Way;
use crate::doc::fnhelp;
use crate::doc::sheet::{cell_name, col_name, general, Cell, Content, NumFmt, Sheet, Style, Value, Workbook, MAX_COLS, MAX_ROWS};
use crate::doc::xlsx::shift_formula;
use crate::font::Face;
use crate::gfx::{rgb, text_width, Canvas, Rect, Size};
use crate::textfield::{TextEvent, TextField};

const INK: u32 = rgb(40, 44, 52);
const DIM: u32 = rgb(110, 116, 126);
const ACCENT: u32 = rgb(33, 115, 70); // spreadsheet green
const BTN: u32 = rgb(230, 233, 238);
const GRID: u32 = rgb(222, 225, 230);
const HEAD_BG: u32 = rgb(242, 243, 245);

const RH: i32 = 26; // a row of the normal 15 points
const HH: i32 = 24; // column header height
const RW: i32 = 56; // row number width
const TOOL_H: i32 = 40;
const BAR_H: i32 = 38;
const TABS_H: i32 = 34;
const UNDO_MAX: usize = 30;
/// Pixels to a point of row height (a 15 point row is RH pixels).
const PX_PER_PT: f32 = RH as f32 / 15.0;
const SIZES: [u8; 14] = [8, 9, 10, 11, 12, 14, 16, 18, 20, 24, 28, 32, 36, 48];

/// Colours offered for text and fill.
const PALETTE: [u32; 15] = [
    0x000000, 0x595959, 0xC00000, 0xED7D31, 0xFFC000, 0x70AD47, 0x00B050, 0x4472C4, 0x5B9BD5, 0x7030A0, 0xFFF2CC, 0xE2EFDA, 0xDDEBF7, 0xFCE4D6, 0xEDEDED,
];

pub enum SheetAction {
    None,
    Redraw,
    Save,
    Print,
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Home,
    Insert,
    Data,
    View,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tool {
    Back,
    Save,
    Print,
    Undo,
    Redo,
    Find,
    Tab(Tab),
    Bold,
    Italic,
    Underline,
    Strike,
    SizeDown,
    Size,
    SizeUp,
    TextColor,
    Fill,
    Borders,
    Left,
    Center,
    Right,
    Wrap,
    Format,
    Wider,
    Narrower,
    Cells,
    Chart,
    Function,
    Sum,
    Today,
    Merge,
    SortUp,
    SortDown,
    FillDown,
    FillRight,
    Goal,
    FreezeRow,
    FreezeCol,
    FreezeHere,
    Unfreeze,
    ChartKind,
    ChartTitle,
    ChartTrend,
    ChartLegend,
    ChartDelete,
    ChartDone,
}

/// Goal Seek's panel: the cell to aim (a formula), what it should come to, the cell to
/// change, which box is being typed in (true: the cell to change), and what happened.
struct Goal {
    target: (u32, u32),
    want: TextField,
    changing: TextField,
    on_changing: bool,
    msg: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Menu {
    Format,
    TextColor,
    Fill,
    /// Cut, copy, paste, rows and columns: under the "Rows" button, or where the right
    /// button was pressed.
    Cell,
    Size,
    Borders,
    /// The kinds of chart to put in.
    Chart,
    /// The kinds of chart, to change the chosen one's.
    ChartKind,
}

/// The lines of the cell menu.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CellItem {
    Cut,
    Copy,
    Paste,
    RowAbove,
    RowBelow,
    ColLeft,
    ColRight,
    DelRows,
    DelCols,
    Clear,
}

const CELL_ITEMS: [CellItem; 10] = [
    CellItem::Cut,
    CellItem::Copy,
    CellItem::Paste,
    CellItem::RowAbove,
    CellItem::RowBelow,
    CellItem::ColLeft,
    CellItem::ColRight,
    CellItem::DelRows,
    CellItem::DelCols,
    CellItem::Clear,
];
const ITEM_H: i32 = 30;

/// The borders menu: what each line puts round the selected cells.
const BORDERS: [&str; 5] = ["All borders", "Outside border", "Bottom border", "Thick box", "No borders"];

/// A one-line dialog: renaming a sheet, or naming a chart.
struct Rename {
    field: TextField,
    /// None: the sheet's name; Some(i): chart i's title.
    chart: Option<usize>,
}

/// Copied cells, relative to the top-left of the copy.
struct Clip {
    origin: (u32, u32),
    cells: Vec<((u32, u32), Cell)>,
    size: (u32, u32),
}

/// What a drag of the mouse is doing.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Drag {
    Select,
    /// The fill handle, to this cell so far.
    Fill((u32, u32)),
    /// A column's right edge: the column, where the drag started, its width then.
    Col(u32, i32, i32),
    Row(u32, i32, i32),
    /// A chart, held this many rows and columns from its top-left.
    ChartMove(usize, i64, i64),
    /// A chart's bottom-right corner.
    ChartSize(usize),
}

/// The list of every function, by kind.
struct FnList {
    kind: usize,
    pick: usize,
    scroll: usize,
}

pub struct SheetEditor {
    pub wb: Workbook,
    pub sheet: usize,
    cur: (u32, u32),
    anchor: (u32, u32),
    top: u32,
    left: u32,
    edit: Option<TextField>,
    shift: bool,
    ctrl: bool,
    menu: Option<Menu>,
    rename: Option<Rename>,
    undo: Vec<(Vec<Sheet>, usize)>,
    redo: Vec<(Vec<Sheet>, usize)>,
    clip: Option<Clip>,
    pub dirty: bool,
    last_click: Option<((u32, u32), u64)>,
    last_tab: Option<(usize, u64)>,
    /// The last click on a column's or row's edge (a second one soon after fits it).
    last_edge: Option<(bool, u32, u64)>,
    drag: Option<Drag>,
    /// Short message in the tab bar (e.g. "Copied").
    note: Option<String>,
    /// Where the cell menu opens when it came from the right mouse button.
    menu_at: Option<(i32, i32)>,
    /// The Find box, while it's open.
    find: Option<TextField>,
    /// Goal Seek, while it's open.
    goal: Option<Goal>,
    pub tab: Tab,
    /// The chart picked on this sheet (its tools replace the tab's).
    chart_sel: Option<usize>,
    /// Which of the offered function names is picked.
    suggest: usize,
    fn_list: Option<FnList>,
    /// The sheets as they were when a drag (of a chart, or a column's edge) began: an undo
    /// step once it changes something.
    before_drag: Option<(Vec<Sheet>, usize)>,
}

fn char_w() -> i32 {
    text_width("0", Size::Small, false)
}

fn col_px(sh: &Sheet, c: u32) -> i32 {
    // Excel's widths are in its Calibri's digits; Solon's text is a little wider.
    (sh.width(c) * 1.3 * char_w() as f32) as i32 + 8
}

/// A column width in Excel's characters for a width in pixels (col_px backwards).
fn px_to_width(px: i32) -> f32 {
    libm::roundf((px - 8).max(4) as f32 / (1.3 * char_w() as f32) * 4.0) / 4.0
}

fn face_of(st: &Style) -> Face {
    Face::new(false, st.bold, st.italic)
}

/// The text's size in pixels (11 points is the desktop's own 15).
fn text_px(st: &Style) -> u16 {
    (st.points() * 15.0 / 11.0 + 0.5) as u16
}

fn width_of(s: &str, st: &Style) -> i32 {
    crate::font::width(s, face_of(st), text_px(st))
}

/// One line of text at this size (and the row a single line needs), in pixels.
fn line_h(st: &Style) -> i32 {
    (st.points() * RH as f32 / 11.0 + 0.5) as i32
}

/// Text broken into lines no wider than `w` (at spaces where it can, inside a word where it
/// must), each line break typed in it kept.
fn wrap(text: &str, st: &Style, w: i32) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split(' ') {
            let candidate = if line.is_empty() { String::from(word) } else { format!("{} {}", line, word) };
            if width_of(&candidate, st) <= w || line.is_empty() && width_of(word, st) <= w {
                line = candidate;
                continue;
            }
            if !line.is_empty() {
                out.push(core::mem::take(&mut line));
            }
            // A word longer than the line: cut it.
            let mut piece = String::new();
            for ch in word.chars() {
                piece.push(ch);
                if width_of(&piece, st) > w && piece.chars().count() > 1 {
                    let last = piece.pop().unwrap();
                    out.push(core::mem::take(&mut piece));
                    piece.push(last);
                }
            }
            line = piece;
        }
        out.push(line);
    }
    out
}

/// How tall a row is in pixels: as set, or as its biggest (or most wrapped) text needs.
fn row_px(sh: &Sheet, r: u32) -> i32 {
    if let Some(h) = sh.heights.get(&r) {
        return ((h * PX_PER_PT) as i32).max(4);
    }
    let mut h = RH;
    for ((_, c), cell) in sh.cells.range((r, 0)..=(r, u32::MAX)) {
        let st = &cell.style;
        if st.size == 0 && !st.wrap {
            continue;
        }
        let lines = match (&cell.content, st.wrap) {
            (Content::Text(t), true) => wrap(t, st, col_px(sh, *c) - 10).len().max(1) as i32,
            _ => 1,
        };
        h = h.max(line_h(st) * lines);
    }
    h.min(1200)
}

fn button(c: &mut Canvas, b: Rect, label: &str, on: bool) {
    c.round_rect(b.x, b.y, b.w, b.h, 6, if on { rgb(200, 226, 210) } else { BTN });
    c.text_centered(b.x + b.w / 2, b.y + b.h / 2 - 9, label, Size::Small, true, INK);
}

/// The automatic alignment of a value: numbers right, TRUE/FALSE and errors centred, words left.
fn align_of(st: &Style, v: &Value) -> i8 {
    match st.align {
        0 => match v {
            Value::Num(_) => 2,
            Value::Bool(_) | Value::Err(_) => 1,
            _ => -1,
        },
        a => a,
    }
}

/// Draw a cell's text inside (x, y, w, h), its left edge at x; `room`: how far to the right
/// it may spill (empty neighbours); `shown` is what it says.
fn paint_text(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, room: i32, shown: &str, st: &Style, align: i8, clip: Rect) {
    let face = face_of(st);
    let px = text_px(st);
    let color = st.color.unwrap_or(INK);
    let lines: Vec<String> = if st.wrap { wrap(shown, st, w - 10) } else { Vec::from([String::from(shown)]) };
    let lh = line_h(st);
    // The text sits at the bottom of the cell (as in Excel), its lines going up from there.
    let block = lh * lines.len() as i32;
    let mut top = y + h - block;
    if top < y {
        top = y;
    }
    let area = Rect::new(x, y, if st.wrap { w - 1 } else { room - 1 }, h - 1);
    let saved = c.clip_rect();
    c.set_clip(intersect(area, intersect(clip, saved)));
    for line in &lines {
        let tw = crate::font::width(line, face, px);
        let tx = match align {
            1 => x + (w - tw) / 2,
            2 => x + w - 6 - tw,
            _ => x + 5,
        };
        // Baseline: the line's box with the capitals in its middle, as the desktop's text.
        let base = top + lh / 2 + (px as i32 * 357 + 500) / 1000;
        c.text_face(tx * 64, base, line, face, px, color);
        let thick = (px as i32 / 14).max(1);
        if st.underline {
            c.fill_rect(tx, base + thick + 1, tw, thick, color);
        }
        if st.strike {
            c.fill_rect(tx, base - px as i32 * 3 / 10, tw, thick, color);
        }
        top += lh;
    }
    c.set_clip(saved);
}

/// A cell's border lines.
fn paint_borders(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, b: u8, color: u32) {
    let t = if b & 16 != 0 { 2 } else { 1 };
    if b & 1 != 0 {
        c.fill_rect(x - 1, y - 1, t, h + 1, color);
    }
    if b & 2 != 0 {
        c.fill_rect(x - 1, y - 1, w + 1, t, color);
    }
    if b & 4 != 0 {
        c.fill_rect(x + w - t, y - 1, t, h + 1, color);
    }
    if b & 8 != 0 {
        c.fill_rect(x - 1, y + h - t, w + 1, t, color);
    }
}

impl SheetEditor {
    pub fn new(wb: Workbook) -> SheetEditor {
        SheetEditor {
            wb,
            sheet: 0,
            cur: (0, 0),
            anchor: (0, 0),
            top: 0,
            left: 0,
            edit: None,
            shift: false,
            ctrl: false,
            menu: None,
            rename: None,
            undo: Vec::new(),
            redo: Vec::new(),
            clip: None,
            dirty: false,
            last_click: None,
            last_tab: None,
            last_edge: None,
            drag: None,
            note: None,
            menu_at: None,
            find: None,
            goal: None,
            tab: Tab::Home,
            chart_sel: None,
            suggest: 0,
            fn_list: None,
            before_drag: None,
        }
    }

    fn sh(&self) -> &Sheet {
        &self.wb.sheets[self.sheet]
    }

    /// Selected range: (r0, c0, r1, c1).
    fn sel(&self) -> (u32, u32, u32, u32) {
        (self.cur.0.min(self.anchor.0), self.cur.1.min(self.anchor.1), self.cur.0.max(self.anchor.0), self.cur.1.max(self.anchor.1))
    }

    fn snapshot(&mut self) {
        self.undo.push((self.wb.sheets.clone(), self.sheet));
        if self.undo.len() > UNDO_MAX {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.dirty = true;
    }

    fn changed(&mut self) {
        self.wb.recalc();
        self.dirty = true;
    }

    /// A drag is about to change something: what was there before it becomes an undo step
    /// (once per drag).
    fn drag_changes(&mut self) {
        if let Some(b) = self.before_drag.take() {
            self.undo.push(b);
            if self.undo.len() > UNDO_MAX {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
        self.dirty = true;
    }

    // ---- layout -----------------------------------------------------------------

    /// The toolbar: (tool, label, starts a new row). The first row is the same in every tab;
    /// the second holds the tab's tools (or the picked chart's).
    fn tools(&self) -> Vec<(Tool, String, bool)> {
        let st = self.sh().style(self.cur.0, self.cur.1);
        let mut v: Vec<(Tool, String, bool)> = Vec::new();
        let mut put = |t: Tool, l: &str| v.push((t, String::from(l), false));
        put(Tool::Back, "< Documents");
        put(Tool::Save, "Save");
        put(Tool::Print, "Print");
        put(Tool::Undo, "Undo");
        put(Tool::Redo, "Redo");
        put(Tool::Find, "Find");
        put(Tool::Tab(Tab::Home), "Home");
        put(Tool::Tab(Tab::Insert), "Insert");
        put(Tool::Tab(Tab::Data), "Data");
        put(Tool::Tab(Tab::View), "View");
        let first = v.len();
        let mut put = |t: Tool, l: String| v.push((t, l, false));
        if let Some(ch) = self.chart_sel.and_then(|i| self.sh().charts.get(i)) {
            put(Tool::ChartKind, format!("{} chart v", ch.kind.name()));
            put(Tool::ChartTitle, String::from("Title"));
            put(Tool::ChartTrend, String::from("Trend line"));
            put(Tool::ChartLegend, String::from("Legend"));
            put(Tool::ChartDelete, String::from("Delete chart"));
            put(Tool::ChartDone, String::from("Done"));
        } else {
            match self.tab {
                Tab::Home => {
                    for (t, l) in [(Tool::Bold, "B"), (Tool::Italic, "I"), (Tool::Underline, "U"), (Tool::Strike, "S"), (Tool::SizeDown, "-")] {
                        put(t, String::from(l));
                    }
                    put(Tool::Size, format!("{} v", st.points() as u32));
                    put(Tool::SizeUp, String::from("+"));
                    for (t, l) in [(Tool::TextColor, "Colour"), (Tool::Fill, "Fill"), (Tool::Borders, "Borders v"), (Tool::Left, "Left"), (Tool::Center, "Centre"), (Tool::Right, "Right"), (Tool::Wrap, "Wrap")] {
                        put(t, String::from(l));
                    }
                    put(Tool::Format, format!("{} v", st.fmt.label()));
                    for (t, l) in [(Tool::Wider, "Wider"), (Tool::Narrower, "Narrower"), (Tool::Cells, "Rows v")] {
                        put(t, String::from(l));
                    }
                }
                Tab::Insert => {
                    let merged = self.merge_at().is_some();
                    for (t, l) in [(Tool::Chart, "Chart v"), (Tool::Function, "Function"), (Tool::Sum, "Sum"), (Tool::Today, "Today's date"), (Tool::Merge, if merged { "Split cells" } else { "Join cells" })] {
                        put(t, String::from(l));
                    }
                }
                Tab::Data => {
                    for (t, l) in [(Tool::SortUp, "Sort A-Z"), (Tool::SortDown, "Sort Z-A"), (Tool::FillDown, "Series down"), (Tool::FillRight, "Series across"), (Tool::Goal, "Goal Seek")] {
                        put(t, String::from(l));
                    }
                }
                Tab::View => {
                    for (t, l) in [(Tool::FreezeRow, "Keep top row"), (Tool::FreezeCol, "Keep first column"), (Tool::FreezeHere, "Keep above and left"), (Tool::Unfreeze, "Let all scroll")] {
                        put(t, String::from(l));
                    }
                }
            }
        }
        if let Some(t) = v.get_mut(first) {
            t.2 = true;
        }
        v
    }

    /// Toolbar buttons, wrapping onto more rows on narrow windows; and the toolbar height.
    fn tool_rects(&self, r: Rect) -> (Vec<(Tool, String, Rect)>, i32) {
        let mut out = Vec::new();
        let (mut x, mut y) = (r.x + 8, r.y + 6);
        for (t, label, newline) in self.tools() {
            let w = text_width(&label, Size::Small, true) + 20;
            let w = if matches!(t, Tool::Bold | Tool::Italic | Tool::Underline | Tool::Strike | Tool::SizeDown | Tool::SizeUp) { 34 } else { w };
            if matches!(t, Tool::Tab(Tab::Home)) {
                x += 18;
            }
            if (newline || x + w > r.x + r.w - 8) && x > r.x + 8 {
                x = r.x + 8;
                y += TOOL_H - 6;
            }
            out.push((t, label, Rect::new(x, y, w, TOOL_H - 12)));
            x += w + 6;
        }
        let h = y + TOOL_H - r.y;
        (out, h)
    }

    /// Every control on screen and its name (for tests and for reading the screen aloud).
    #[allow(dead_code)] // (for the editor checks: tools/edittest)
    pub fn controls(&self, r: Rect) -> Vec<(String, Rect)> {
        let mut v: Vec<(String, Rect)> = self.tool_rects(r).0.into_iter().map(|(_, l, b)| (l, b)).collect();
        let b = self.bar(r);
        v.push((String::from("Cell name"), Rect::new(b.x + 8, b.y + 5, 110, b.h - 10)));
        v.push((String::from("Formula bar"), Rect::new(b.x + 126, b.y + 4, b.w - 134, b.h - 8)));
        let (tabs, plus) = self.tab_rects(r);
        for (t, s) in tabs.into_iter().zip(self.wb.sheets.iter()) {
            v.push((s.name.clone(), t));
        }
        v.push((String::from("+"), plus));
        // An open menu's lines.
        if let Some((m, b)) = self.menu_rect(r) {
            let lines: Vec<String> = match m {
                Menu::Size => SIZES.iter().map(|z| format!("{}", z)).collect(),
                Menu::Borders => BORDERS.iter().map(|z| String::from(*z)).collect(),
                Menu::Chart | Menu::ChartKind => chart::Kind::ALL.iter().map(|k| String::from(k.name())).collect(),
                Menu::Cell => CELL_ITEMS.iter().map(|i| self.cell_item(*i).0).collect(),
                Menu::Format => Self::FORMATS.iter().map(|f| String::from(*f)).collect(),
                _ => Vec::new(),
            };
            let step = if m == Menu::Format { 34 } else { ITEM_H };
            for (i, l) in lines.into_iter().enumerate() {
                v.push((l, Rect::new(b.x + 4, b.y + 6 + i as i32 * step, b.w - 8, step - 2)));
            }
        }
        if self.fn_list.is_some() {
            let (_, kinds, _, ok, cancel) = self.fn_rects(r);
            let kh = Self::kind_h(kinds);
            for (i, k) in fnhelp::KINDS.iter().enumerate() {
                v.push((String::from(*k), Rect::new(kinds.x, kinds.y + i as i32 * kh, kinds.w, kh - 2)));
            }
            v.push((String::from("Put it in"), ok));
            v.push((String::from("Cancel"), cancel));
        }
        v
    }

    /// What's being typed in the cell, if anything.
    #[allow(dead_code)] // (for the editor checks: tools/edittest)
    pub fn typed(&self) -> Option<&str> {
        self.edit.as_ref().map(|f| f.text.as_str())
    }

    /// The chart picked, if any.
    #[allow(dead_code)] // (for the editor checks: tools/edittest)
    pub fn chart_picked(&self) -> Option<usize> {
        self.chart_sel
    }

    /// The middle of a cell on screen, if it's in view.
    #[allow(dead_code)] // (for the editor checks: tools/edittest)
    pub fn cell_middle(&self, r: Rect, row: u32, col: u32) -> Option<(i32, i32)> {
        let g = self.grid(r);
        let (_, y, h) = self.rows_in(g).into_iter().find(|x| x.0 == row)?;
        let (_, x, w) = self.cols_in(g).into_iter().find(|x| x.0 == col)?;
        Some((x + w / 2, y + h / 2))
    }

    /// The fill handle's middle, and a column heading's right edge (for tests).
    #[allow(dead_code)] // (for the editor checks: tools/edittest)
    pub fn fill_handle_middle(&self, r: Rect) -> Option<(i32, i32)> {
        self.fill_handle(self.grid(r)).map(|h| (h.x + h.w / 2, h.y + h.h / 2))
    }
    #[allow(dead_code)] // (for the editor checks: tools/edittest)
    pub fn column_edge(&self, r: Rect, col: u32) -> Option<(i32, i32)> {
        let g = self.grid(r);
        self.cols_in(g).into_iter().find(|x| x.0 == col).map(|(_, x, w)| (x + w - 1, g.y + HH / 2))
    }
    /// A chart's rectangle on screen.
    #[allow(dead_code)] // (for the editor checks: tools/edittest)
    pub fn chart_box(&self, r: Rect, i: usize) -> Option<Rect> {
        self.sh().charts.get(i).map(|ch| self.chart_rect(self.grid(r), ch))
    }
    /// The rows in view: (row, y, height).
    #[allow(dead_code)] // (for the editor checks: tools/edittest)
    pub fn rows_shown(&self, r: Rect) -> Vec<(u32, i32, i32)> {
        self.rows_in(self.grid(r))
    }

    /// The middle of a toolbar button, by its label (for tests).
    #[allow(dead_code)] // (for the editor checks: tools/edittest)
    pub fn tool_at(&self, r: Rect, label: &str) -> Option<(i32, i32)> {
        self.tool_rects(r).0.into_iter().find(|(_, l, _)| l == label).map(|(_, _, b)| (b.x + b.w / 2, b.y + b.h / 2))
    }

    fn bar(&self, r: Rect) -> Rect {
        let th = self.tool_rects(r).1;
        Rect::new(r.x, r.y + th, r.w, BAR_H)
    }
    fn grid(&self, r: Rect) -> Rect {
        let b = self.bar(r);
        let y = b.y + b.h;
        Rect::new(r.x, y, r.w, r.y + r.h - TABS_H - y)
    }
    fn tabs(r: Rect) -> Rect {
        Rect::new(r.x, r.y + r.h - TABS_H, r.w, TABS_H)
    }
    fn tab_rects(&self, r: Rect) -> (Vec<Rect>, Rect) {
        let t = Self::tabs(r);
        let mut x = t.x + 8;
        let mut v = Vec::new();
        for s in &self.wb.sheets {
            let w = text_width(&s.name, Size::Small, true) + 28;
            v.push(Rect::new(x, t.y + 3, w, t.h - 6));
            x += w + 4;
        }
        (v, Rect::new(x + 4, t.y + 3, 32, t.h - 6))
    }

    /// The rows shown in the grid `g`: the kept ones at the top, then from `top` on, each
    /// with its y and height.
    fn rows_in(&self, g: Rect) -> Vec<(u32, i32, i32)> {
        let sh = self.sh();
        let mut v = Vec::new();
        let mut y = g.y + HH;
        let fr = sh.freeze.0;
        for row in (0..fr).chain(self.top.max(fr)..MAX_ROWS) {
            if y >= g.y + g.h {
                break;
            }
            let h = row_px(sh, row);
            v.push((row, y, h));
            y += h;
        }
        v
    }

    /// The columns shown: the kept ones at the left, then from `left` on.
    fn cols_in(&self, g: Rect) -> Vec<(u32, i32, i32)> {
        let sh = self.sh();
        let mut v = Vec::new();
        let mut x = g.x + RW;
        let fc = sh.freeze.1;
        for col in (0..fc).chain(self.left.max(fc)..MAX_COLS) {
            if x >= g.x + g.w {
                break;
            }
            let w = col_px(sh, col);
            v.push((col, x, w));
            x += w;
        }
        v
    }

    /// Where a row's top is drawn (rows scrolled away come out above the grid).
    fn row_y(&self, g: Rect, row: u32) -> i32 {
        let sh = self.sh();
        let fr = sh.freeze.0;
        let frozen: i32 = (0..fr).map(|r| row_px(sh, r)).sum();
        let base = g.y + HH;
        if row < fr {
            return base + (0..row).map(|r| row_px(sh, r)).sum::<i32>();
        }
        let top = self.top.max(fr);
        if row >= top {
            base + frozen + (top..row.min(top + 2000)).map(|r| row_px(sh, r)).sum::<i32>()
        } else {
            base + frozen - (row.max(top.saturating_sub(2000))..top).map(|r| row_px(sh, r)).sum::<i32>()
        }
    }

    fn col_x(&self, g: Rect, col: u32) -> i32 {
        let sh = self.sh();
        let fc = sh.freeze.1;
        let frozen: i32 = (0..fc).map(|c| col_px(sh, c)).sum();
        let base = g.x + RW;
        if col < fc {
            return base + (0..col).map(|c| col_px(sh, c)).sum::<i32>();
        }
        let left = self.left.max(fc);
        if col >= left {
            base + frozen + (left..col.min(left + 500)).map(|c| col_px(sh, c)).sum::<i32>()
        } else {
            base + frozen - (col.max(left.saturating_sub(500))..left).map(|c| col_px(sh, c)).sum::<i32>()
        }
    }

    /// The part of the grid that scrolls (below and right of the kept rows and columns).
    fn scroll_area(&self, g: Rect) -> Rect {
        let sh = self.sh();
        let (x0, y0) = (self.col_x(g, sh.freeze.1.min(self.left.max(sh.freeze.1))), self.row_y(g, sh.freeze.0.min(self.top.max(sh.freeze.0))));
        let x0 = if sh.freeze.1 > 0 { g.x + RW + (0..sh.freeze.1).map(|c| col_px(sh, c)).sum::<i32>() } else { x0.min(g.x + RW) };
        let y0 = if sh.freeze.0 > 0 { g.y + HH + (0..sh.freeze.0).map(|r| row_px(sh, r)).sum::<i32>() } else { y0.min(g.y + HH) };
        Rect::new(x0, y0, (g.x + g.w - x0).max(0), (g.y + g.h - y0).max(0))
    }

    fn cell_at(&self, g: Rect, x: i32, y: i32) -> Option<(u32, u32)> {
        if y < g.y + HH || x < g.x + RW {
            return None;
        }
        let r = self.rows_in(g).into_iter().find(|(_, ry, h)| y >= *ry && y < ry + h)?.0;
        let c = self.cols_in(g).into_iter().find(|(_, cx, w)| x >= *cx && x < cx + w)?.0;
        Some((r.min(MAX_ROWS - 1), c))
    }

    fn ensure_visible(&mut self, r: Rect) {
        let g = self.grid(r);
        let (fr, fc) = self.sh().freeze;
        self.top = self.top.max(fr);
        self.left = self.left.max(fc);
        if self.cur.0 >= fr {
            if self.cur.0 < self.top {
                self.top = self.cur.0;
            } else {
                // Down until the cursor's row is wholly in view (or at the top).
                for _ in 0..5000 {
                    let bottom = self.row_y(g, self.cur.0) + row_px(self.sh(), self.cur.0);
                    if bottom <= g.y + g.h || self.top >= self.cur.0 {
                        break;
                    }
                    self.top += 1;
                }
            }
        }
        if self.cur.1 >= fc {
            if self.cur.1 < self.left {
                self.left = self.cur.1;
            } else {
                for _ in 0..2000 {
                    let right = self.col_x(g, self.cur.1) + col_px(self.sh(), self.cur.1);
                    if right <= g.x + g.w || self.left >= self.cur.1 {
                        break;
                    }
                    self.left += 1;
                }
            }
        }
    }

    /// A chart's rectangle on screen.
    fn chart_rect(&self, g: Rect, ch: &Chart) -> Rect {
        let (x0, y0) = (self.col_x(g, ch.from.1), self.row_y(g, ch.from.0));
        let (x1, y1) = (self.col_x(g, ch.to.1), self.row_y(g, ch.to.0));
        Rect::new(x0, y0, (x1 - x0).max(60), (y1 - y0).max(40))
    }

    /// The selection's fill handle: the small square at its bottom-right corner.
    fn fill_handle(&self, g: Rect) -> Option<Rect> {
        let (_, _, r1, c1) = self.sel();
        if r1 >= MAX_ROWS - 1 || c1 >= MAX_COLS - 1 || self.edit.is_some() {
            return None;
        }
        let (x, y) = (self.col_x(g, c1) + col_px(self.sh(), c1), self.row_y(g, r1) + row_px(self.sh(), r1));
        let h = Rect::new(x - 4, y - 4, 8, 8);
        let area = Rect::new(g.x + RW, g.y + HH, g.w - RW, g.h - HH);
        (area.contains(x - 1, y - 1)).then_some(h)
    }

    // ---- drawing ----------------------------------------------------------------

    pub fn draw(&self, c: &mut Canvas, r: Rect) {
        c.fill_rect(r.x, r.y, r.w, r.h, rgb(255, 255, 255));
        let st = self.sh().style(self.cur.0, self.cur.1);
        let (tools, th) = self.tool_rects(r);
        c.fill_rect(r.x, r.y, r.w, th, rgb(247, 248, 250));
        let ch = self.chart_sel.and_then(|i| self.sh().charts.get(i));
        for (t, label, b) in &tools {
            let on = match t {
                Tool::Bold => st.bold,
                Tool::Italic => st.italic,
                Tool::Underline => st.underline,
                Tool::Strike => st.strike,
                Tool::Wrap => st.wrap,
                Tool::Left => st.align == -1,
                Tool::Center => st.align == 1,
                Tool::Right => st.align == 2,
                Tool::Format => self.menu == Some(Menu::Format),
                Tool::Size => self.menu == Some(Menu::Size),
                Tool::Borders => self.menu == Some(Menu::Borders),
                Tool::Chart => self.menu == Some(Menu::Chart),
                Tool::ChartKind => self.menu == Some(Menu::ChartKind),
                Tool::ChartTrend => ch.is_some_and(|c| c.trend),
                Tool::ChartLegend => ch.is_some_and(|c| c.legend),
                Tool::TextColor => self.menu == Some(Menu::TextColor),
                Tool::Fill => self.menu == Some(Menu::Fill),
                Tool::Cells => self.menu == Some(Menu::Cell) && self.menu_at.is_none(),
                Tool::Find => self.find.is_some(),
                Tool::Goal => self.goal.is_some(),
                Tool::Function => self.fn_list.is_some(),
                Tool::FreezeRow => self.sh().freeze == (1, 0),
                Tool::FreezeCol => self.sh().freeze == (0, 1),
                Tool::Unfreeze => false,
                _ => false,
            };
            if let Tool::Tab(tab) = t {
                // Tabs: the open one underlined.
                let open = *tab == self.tab && self.chart_sel.is_none();
                c.text_centered(b.x + b.w / 2, b.y + b.h / 2 - 9, label, Size::Small, open, if open { ACCENT } else { INK });
                if open {
                    c.fill_rect(b.x + 8, b.y + b.h - 3, b.w - 16, 3, ACCENT);
                }
                continue;
            }
            let disabled = (*t == Tool::Undo && self.undo.is_empty()) || (*t == Tool::Redo && self.redo.is_empty());
            if disabled {
                c.round_rect(b.x, b.y, b.w, b.h, 6, rgb(244, 245, 247));
                c.text_centered(b.x + b.w / 2, b.y + b.h / 2 - 9, label, Size::Small, true, rgb(190, 194, 200));
                continue;
            }
            match t {
                Tool::Italic => {
                    c.round_rect(b.x, b.y, b.w, b.h, 6, if on { rgb(200, 226, 210) } else { BTN });
                    c.text_face((b.x + b.w / 2 - 3) * 64, b.y + b.h / 2 + 6, "I", Face::SerifBoldItalic, 17, INK);
                }
                Tool::Underline | Tool::Strike => {
                    button(c, *b, label, on);
                    let (cx, cy) = (b.x + b.w / 2, b.y + b.h / 2);
                    if *t == Tool::Underline {
                        c.fill_rect(cx - 6, cy + 8, 12, 2, INK);
                    } else {
                        c.fill_rect(cx - 7, cy, 14, 2, INK);
                    }
                }
                _ => button(c, *b, label, on),
            }
            // Colour bars under the colour buttons.
            if *t == Tool::TextColor {
                c.fill_rect(b.x + 8, b.y + b.h - 5, b.w - 16, 3, st.color.unwrap_or(0));
            }
            if *t == Tool::Fill {
                c.fill_rect(b.x + 8, b.y + b.h - 5, b.w - 16, 3, st.fill.unwrap_or(0xFFFFFF));
            }
        }

        // Formula bar
        let b = self.bar(r);
        c.fill_rect(b.x, b.y, b.w, 1, GRID);
        let name = cell_name(self.cur.0, self.cur.1);
        let (r0, c0, r1, c1) = self.sel();
        let name = if (r0, c0) != (r1, c1) { format!("{}:{}", cell_name(r0, c0), cell_name(r1, c1)) } else { name };
        c.round_rect(b.x + 8, b.y + 5, 110, b.h - 10, 4, HEAD_BG);
        let name = crate::photos::ellipsize(&name, 100, Size::Small, true);
        c.text(b.x + 14, b.y + 11, &name, Size::Small, true, INK);
        let fr = Rect::new(b.x + 126, b.y + 4, b.w - 134, b.h - 8);
        match &self.edit {
            Some(f) => f.draw(c, fr),
            None => {
                c.outline_rect(fr.x, fr.y, fr.w, fr.h, GRID);
                let t = match ch {
                    Some(ch) => chart::describe(ch),
                    None => self.wb.edit_text(self.sheet, self.cur.0, self.cur.1),
                };
                let t = crate::photos::ellipsize(&t, fr.w - 20, Size::Small, false);
                c.text(fr.x + 10, fr.y + (fr.h - 16) / 2, &t, Size::Small, false, if ch.is_some() { DIM } else { INK });
            }
        }

        self.draw_grid(c, r);
        self.draw_tabs(c, r);
        self.draw_find(c, r);
        self.draw_goal(c, r);
        self.draw_help(c, r);
        self.draw_menu(c, r);
        self.draw_fn_list(c, r);
        self.draw_rename(c, r);
        if let Some(f) = &self.edit {
            let b = self.bar(r);
            f.draw_menu(c, Rect::new(b.x + 126, b.y + 4, b.w - 134, b.h - 8));
        }
    }

    fn draw_grid(&self, c: &mut Canvas, r: Rect) {
        let g = self.grid(r);
        let sh = self.sh();
        let cols = self.cols_in(g);
        let rows = self.rows_in(g);
        let (r0, c0, r1, c1) = self.sel();
        c.set_clip(g);
        // Headers
        c.fill_rect(g.x, g.y, g.w, HH, HEAD_BG);
        c.fill_rect(g.x, g.y, RW, g.h, HEAD_BG);
        for &(col, x, w) in &cols {
            let selected = col >= c0 && col <= c1;
            if selected {
                c.fill_rect(x, g.y, w, HH, rgb(210, 230, 218));
            }
            c.text_centered(x + w / 2, g.y + 4, &col_name(col), Size::Small, selected, if selected { ACCENT } else { DIM });
            c.fill_rect(x + w - 1, g.y, 1, g.h, GRID);
        }
        for &(row, y, h) in &rows {
            let selected = row >= r0 && row <= r1;
            if selected {
                c.fill_rect(g.x, y, RW, h, rgb(210, 230, 218));
            }
            let label = format!("{}", row + 1);
            c.text_centered(g.x + RW / 2, y + (h - 16) / 2, &label, Size::Small, selected, if selected { ACCENT } else { DIM });
            c.fill_rect(g.x + RW, y + h - 1, g.w - RW, 1, GRID);
        }
        c.fill_rect(g.x, g.y + HH - 1, g.w, 1, rgb(200, 204, 210));
        c.fill_rect(g.x + RW - 1, g.y, 1, g.h, rgb(200, 204, 210));

        // Cells: fills and text, then borders over them.
        let body = Rect::new(g.x + RW, g.y + HH, g.w - RW, g.h - HH);
        let mut borders: Vec<(i32, i32, i32, i32, u8)> = Vec::new();
        for &(row, y, rh) in &rows {
            for (k, &(col, x, w)) in cols.iter().enumerate() {
                let st = sh.style(row, col);
                if let Some(f) = st.fill {
                    c.fill_rect(x, y, w - 1, rh - 1, f);
                }
                if st.border != 0 {
                    borders.push((x, y, w, rh, st.border));
                }
                let editing_here = self.edit.is_some() && (row, col) == self.cur;
                let text = if editing_here { self.edit.as_ref().unwrap().text.clone() } else { self.wb.display(self.sheet, row, col) };
                if text.is_empty() {
                    continue;
                }
                let value = self.wb.value(self.sheet, row, col);
                let align = if editing_here { -1 } else { align_of(&st, &value) };
                let tw = width_of(&text, &st);
                // A cell joined with those to its right has all their width.
                let w = match sh.merged_from(row, col) {
                    Some((_, last)) if last > col => {
                        let all: i32 = cols.iter().skip(k).take_while(|(nc, _, _)| *nc <= last).map(|(_, _, nw)| *nw).sum();
                        c.fill_rect(x, y, all - 1, rh - 1, st.fill.unwrap_or(rgb(255, 255, 255)));
                        all
                    }
                    _ => w,
                };
                // Text spills into empty cells to the right.
                let mut room = w;
                if align == -1 && tw > w - 8 && !st.wrap {
                    for &(nc, _, nw) in cols.iter().skip(k + 1).skip_while(|(_, nx, _)| *nx < x + w) {
                        if sh.cells.contains_key(&(row, nc)) || room > tw + 8 {
                            break;
                        }
                        room += nw;
                    }
                }
                let shown = if matches!(value, Value::Num(_)) && tw > w - 6 && !editing_here { "#".repeat(((w - 6) / char_w()).max(1) as usize) } else { text };
                paint_text(c, x, y, w, rh, room, &shown, &st, align, body);
            }
        }
        c.set_clip(body);
        for (x, y, w, h, b) in borders {
            paint_borders(c, x, y, w, h, b, rgb(60, 60, 60));
        }

        // The lines below the kept rows and right of the kept columns.
        let (fr, fc) = sh.freeze;
        if fr > 0 {
            let y = self.row_y(g, fr);
            c.fill_rect(g.x, y - 1, g.w, 2, rgb(150, 156, 166));
        }
        if fc > 0 {
            let x = self.col_x(g, fc);
            c.fill_rect(x - 1, g.y, 2, g.h, rgb(150, 156, 166));
        }

        // Selection
        let pos = |row: u32, col: u32| -> Option<(i32, i32, i32, i32)> {
            let (_, y, h) = *rows.iter().find(|(rr, _, _)| *rr == row)?;
            let (_, x, w) = *cols.iter().find(|(cc, _, _)| *cc == col)?;
            Some((x, y, w, h))
        };
        if (r0, c0) != (r1, c1) {
            // Shade the visible part of the range.
            for &(_, x, w) in cols.iter().filter(|(cc, _, _)| *cc >= c0 && *cc <= c1) {
                for &(_, y, h) in rows.iter().filter(|(rr, _, _)| *rr >= r0 && *rr <= r1) {
                    c.fill_rect_alpha(x, y, w, h, ACCENT, 30);
                }
            }
        }
        if self.chart_sel.is_none() {
            if let Some((x, y, w, h)) = pos(self.cur.0, self.cur.1) {
                for k in 0..2 {
                    c.outline_rect(x - 1 + k, y - 1 + k, w + 1 - 2 * k, h + 1 - 2 * k, ACCENT);
                }
            }
            if let Some(hd) = self.fill_handle(g) {
                c.fill_rect(hd.x - 1, hd.y - 1, hd.w + 2, hd.h + 2, rgb(255, 255, 255));
                c.fill_rect(hd.x, hd.y, hd.w, hd.h, ACCENT);
            }
            // While the fill handle is dragged: the cells it will fill, outlined.
            if let Some(Drag::Fill(to)) = self.drag {
                if let Some((way, n)) = self.fill_target(to) {
                    let (a, b, cc, d) = self.fill_block(way, n);
                    let (x0, y0) = (self.col_x(g, b), self.row_y(g, a));
                    let (x1, y1) = (self.col_x(g, d) + col_px(sh, d), self.row_y(g, cc) + row_px(sh, cc));
                    let mut x = x0;
                    while x < x1 {
                        c.fill_rect(x, y0, 4.min(x1 - x), 1, ACCENT);
                        c.fill_rect(x, y1 - 1, 4.min(x1 - x), 1, ACCENT);
                        x += 7;
                    }
                    let mut y = y0;
                    while y < y1 {
                        c.fill_rect(x0, y, 1, 4.min(y1 - y), ACCENT);
                        c.fill_rect(x1 - 1, y, 1, 4.min(y1 - y), ACCENT);
                        y += 7;
                    }
                }
            }
        }

        // Charts, over the cells (in the part that scrolls).
        let area = self.scroll_area(g);
        c.set_clip(area);
        for (i, ch) in sh.charts.iter().enumerate() {
            let cr = self.chart_rect(g, ch);
            if cr.x > area.x + area.w || cr.y > area.y + area.h || cr.x + cr.w < area.x || cr.y + cr.h < area.y {
                continue;
            }
            let data = ch.data(&self.wb, self.sheet);
            crate::chartdraw::draw(c, cr, ch, &data, self.chart_sel == Some(i));
        }
        c.set_clip(r);
    }

    fn draw_tabs(&self, c: &mut Canvas, r: Rect) {
        let t = Self::tabs(r);
        c.fill_rect(t.x, t.y, t.w, t.h, HEAD_BG);
        c.fill_rect(t.x, t.y, t.w, 1, rgb(200, 204, 210));
        let (tabs, plus) = self.tab_rects(r);
        for (i, (b, s)) in tabs.iter().zip(self.wb.sheets.iter()).enumerate() {
            let on = i == self.sheet;
            c.round_rect(b.x, b.y, b.w, b.h, 6, if on { rgb(255, 255, 255) } else { rgb(228, 231, 235) });
            if on {
                c.fill_rect(b.x + 6, b.y + b.h - 3, b.w - 12, 3, ACCENT);
            }
            c.text_centered(b.x + b.w / 2, b.y + 5, &s.name, Size::Small, on, if on { ACCENT } else { INK });
        }
        button(c, plus, "+", false);
        // Sum / average of the selection, or a note.
        let msg = match &self.note {
            Some(n) => n.clone(),
            None => self.selection_stats(),
        };
        if !msg.is_empty() {
            let w = text_width(&msg, Size::Small, false);
            if w < t.x + t.w - (plus.x + plus.w) - 24 {
                c.text(t.x + t.w - 14 - w, t.y + 9, &msg, Size::Small, false, DIM);
            }
        }
    }

    fn selection_stats(&self) -> String {
        let (r0, c0, r1, c1) = self.sel();
        if (r0, c0) == (r1, c1) {
            return String::new();
        }
        let (mut sum, mut n, mut count) = (0.0, 0usize, 0usize);
        let keys: Vec<(u32, u32)> = self.sh().cells.range((r0, 0)..=(r1, u32::MAX)).map(|(k, _)| *k).filter(|(_, c)| (c0..=c1).contains(c)).collect();
        for (r, c) in keys {
            count += 1;
            if let Value::Num(x) = self.wb.value(self.sheet, r, c) {
                sum += x;
                n += 1;
            }
        }
        if n == 0 {
            return if count > 0 { format!("Count: {}", count) } else { String::new() };
        }
        format!("Sum: {}    Average: {}    Count: {}", general(sum), general(sum / n as f64), count)
    }

    fn menu_rect(&self, r: Rect) -> Option<(Menu, Rect)> {
        let m = self.menu?;
        let tool = match m {
            Menu::Format => Tool::Format,
            Menu::TextColor => Tool::TextColor,
            Menu::Fill => Tool::Fill,
            Menu::Cell => Tool::Cells,
            Menu::Size => Tool::Size,
            Menu::Borders => Tool::Borders,
            Menu::Chart => Tool::Chart,
            Menu::ChartKind => Tool::ChartKind,
        };
        let (w, h) = match m {
            Menu::Format => (230, 7 * 34 + 12),
            Menu::Cell => (250, CELL_ITEMS.len() as i32 * ITEM_H + 12),
            Menu::Size => (90, SIZES.len() as i32 * ITEM_H + 12),
            Menu::Borders => (200, BORDERS.len() as i32 * ITEM_H + 12),
            Menu::Chart | Menu::ChartKind => (200, chart::Kind::ALL.len() as i32 * ITEM_H + 12),
            _ => (5 * 34 + 20, 3 * 34 + 20 + 36),
        };
        if let (Menu::Cell, Some((mx, my))) = (m, self.menu_at) {
            return Some((m, Rect::new(mx.min(r.x + r.w - w - 8), my.min(r.y + r.h - h - 8).max(r.y), w, h)));
        }
        let b = self.tool_rects(r).0.into_iter().find(|(t, _, _)| *t == tool)?.2;
        let x = b.x.min(r.x + r.w - w - 8);
        // (Kept on screen: a long menu on a short window starts higher.)
        let y = (b.y + b.h + 4).min(r.y + r.h - h - 4).max(r.y);
        Some((m, Rect::new(x, y, w, h)))
    }

    const FORMATS: [&'static str; 7] = ["General", "Number   1,234.00", "Money   $1,234.00", "Percent   12%", "Date   11/20/2026", "More decimals", "Fewer decimals"];

    fn draw_menu(&self, c: &mut Canvas, r: Rect) {
        let Some((m, b)) = self.menu_rect(r) else { return };
        c.round_rect_alpha(b.x + 2, b.y + 4, b.w, b.h, 8, 0, 70);
        c.round_rect(b.x, b.y, b.w, b.h, 8, rgb(255, 255, 255));
        c.outline_rect(b.x, b.y, b.w, b.h, GRID);
        let st = self.sh().style(self.cur.0, self.cur.1);
        let list = |c: &mut Canvas, items: &[String], on: Option<usize>| {
            for (i, label) in items.iter().enumerate() {
                let y = b.y + 6 + i as i32 * ITEM_H;
                if on == Some(i) {
                    c.round_rect(b.x + 4, y, b.w - 8, ITEM_H - 2, 5, rgb(222, 238, 228));
                }
                c.text(b.x + 14, y + 6, label, Size::Small, false, INK);
            }
        };
        match m {
            Menu::Format => {
                for (i, label) in Self::FORMATS.iter().enumerate() {
                    let y = b.y + 6 + i as i32 * 34;
                    if i == 5 {
                        c.fill_rect(b.x + 8, y - 2, b.w - 16, 1, GRID);
                    }
                    c.text(b.x + 14, y + 8, label, Size::Small, i < 5, INK);
                }
            }
            Menu::Size => {
                let items: Vec<String> = SIZES.iter().map(|s| format!("{}", s)).collect();
                list(c, &items, SIZES.iter().position(|&s| s as f32 == st.points()));
            }
            Menu::Borders => {
                let items: Vec<String> = BORDERS.iter().map(|s| String::from(*s)).collect();
                list(c, &items, None);
            }
            Menu::Chart | Menu::ChartKind => {
                let items: Vec<String> = chart::Kind::ALL.iter().map(|k| String::from(k.name())).collect();
                let on = if m == Menu::ChartKind { self.chart_sel.and_then(|i| self.sh().charts.get(i)).and_then(|ch| chart::Kind::ALL.iter().position(|k| *k == ch.kind)) } else { None };
                list(c, &items, on);
            }
            Menu::Cell => {
                for (i, item) in CELL_ITEMS.iter().enumerate() {
                    let y = b.y + 6 + i as i32 * ITEM_H;
                    if matches!(item, CellItem::RowAbove | CellItem::DelRows | CellItem::Clear) {
                        c.fill_rect(b.x + 8, y - 1, b.w - 16, 1, GRID);
                    }
                    let (label, can) = self.cell_item(*item);
                    c.text(b.x + 14, y + 6, &label, Size::Small, false, if can { INK } else { rgb(175, 180, 188) });
                    let key = match item {
                        CellItem::Cut => "Ctrl+X",
                        CellItem::Copy => "Ctrl+C",
                        CellItem::Paste => "Ctrl+V",
                        CellItem::Clear => "Delete",
                        _ => "",
                    };
                    c.text(b.x + b.w - 14 - text_width(key, Size::Small, false), y + 6, key, Size::Small, false, DIM);
                }
            }
            _ => {
                for (i, col) in PALETTE.iter().enumerate() {
                    let (x, y) = (b.x + 10 + (i as i32 % 5) * 34, b.y + 10 + (i as i32 / 5) * 34);
                    c.round_rect(x, y, 28, 28, 4, *col);
                    c.outline_rect(x, y, 28, 28, GRID);
                }
                let y = b.y + 10 + 3 * 34;
                c.round_rect(b.x + 10, y, b.w - 20, 28, 4, BTN);
                c.text_centered(b.x + b.w / 2, y + 6, if m == Menu::Fill { "No fill" } else { "Automatic" }, Size::Small, true, INK);
            }
        }
    }

    fn rename_rects(r: Rect) -> (Rect, Rect, Rect, Rect, Rect) {
        let w = 460.min(r.w - 40);
        let d = Rect::new(r.x + (r.w - w) / 2, r.y + (r.h - 200) / 2, w, 200);
        let field = Rect::new(d.x + 20, d.y + 60, d.w - 40, 38);
        let ok = Rect::new(d.x + d.w - 20 - 110, d.y + d.h - 54, 110, 36);
        let cancel = Rect::new(ok.x - 10 - 100, ok.y, 100, 36);
        let delete = Rect::new(d.x + 20, ok.y, 130, 36);
        (d, field, ok, cancel, delete)
    }

    fn draw_rename(&self, c: &mut Canvas, r: Rect) {
        let Some(rn) = &self.rename else { return };
        c.fill_rect_alpha(r.x, r.y, r.w, r.h, 0, 100);
        let (d, field, ok, cancel, delete) = Self::rename_rects(r);
        c.round_rect(d.x, d.y, d.w, d.h, 12, rgb(255, 255, 255));
        c.text(d.x + 20, d.y + 18, if rn.chart.is_some() { "Chart title" } else { "Sheet name" }, Size::Medium, true, INK);
        rn.field.draw(c, field);
        c.round_rect(ok.x, ok.y, ok.w, ok.h, 8, ACCENT);
        c.text_centered(ok.x + ok.w / 2, ok.y + 9, if rn.chart.is_some() { "OK" } else { "Rename" }, Size::Small, true, rgb(255, 255, 255));
        button(c, cancel, "Cancel", false);
        if rn.chart.is_none() && self.wb.sheets.len() > 1 {
            c.round_rect(delete.x, delete.y, delete.w, delete.h, 8, rgb(252, 232, 230));
            c.text_centered(delete.x + delete.w / 2, delete.y + 9, "Delete sheet", Size::Small, true, rgb(200, 60, 50));
        }
    }

    // ---- help while typing a formula ----------------------------------------------

    /// The function names offered for what's being typed, and the function the typing is
    /// inside (with which argument).
    fn help_now(&self) -> (Vec<fnhelp::Help>, Option<(fnhelp::Help, usize)>) {
        let Some(f) = &self.edit else { return (Vec::new(), None) };
        if !f.text.starts_with('=') {
            return (Vec::new(), None);
        }
        let (typing, inside) = fnhelp::context(&f.text, f.text.chars().count());
        let offers = typing.map(|t| fnhelp::starting(&t)).unwrap_or_default();
        // A name typed in full with nothing longer: nothing to offer.
        let offers = if offers.len() == 1 && typing_is(&f.text, offers[0].name) { Vec::new() } else { offers };
        (offers.into_iter().take(6).collect(), inside.and_then(|(n, k)| fnhelp::get(&n).map(|h| (h, k))))
    }

    fn help_rect(&self, r: Rect, rows: usize) -> Rect {
        let b = self.bar(r);
        let w = 620.min(b.w - 134);
        Rect::new(b.x + 126, b.y + b.h - 2, w, rows as i32 * 30 + 10)
    }

    fn draw_help(&self, c: &mut Canvas, r: Rect) {
        let (offers, inside) = self.help_now();
        if !offers.is_empty() {
            let h = self.help_rect(r, offers.len() + 1);
            c.round_rect_alpha(h.x + 2, h.y + 4, h.w, h.h, 8, 0, 60);
            c.round_rect(h.x, h.y, h.w, h.h, 8, rgb(255, 255, 255));
            c.outline_rect(h.x, h.y, h.w, h.h, GRID);
            let pick = self.suggest.min(offers.len() - 1);
            for (i, f) in offers.iter().enumerate() {
                let y = h.y + 5 + i as i32 * 30;
                if i == pick {
                    c.round_rect(h.x + 4, y, h.w - 8, 28, 5, rgb(222, 238, 228));
                }
                let nw = c.text(h.x + 12, y + 6, f.name, Size::Small, true, INK);
                let args = crate::photos::ellipsize(&format!("({})", f.args), h.w - 30 - nw, Size::Small, false);
                c.text(h.x + 14 + nw, y + 6, &args, Size::Small, false, DIM);
            }
            let what = crate::photos::ellipsize(offers[pick].what, h.w - 24, Size::Small, false);
            c.text(h.x + 12, h.y + 5 + offers.len() as i32 * 30 + 6, &what, Size::Small, false, ACCENT);
            return;
        }
        if let Some((f, k)) = inside {
            // NAME(first, SECOND, third): the argument being typed in bold.
            let h = self.help_rect(r, 2);
            c.round_rect_alpha(h.x + 2, h.y + 4, h.w, h.h, 8, 0, 60);
            c.round_rect(h.x, h.y, h.w, h.h, 8, rgb(255, 255, 255));
            c.outline_rect(h.x, h.y, h.w, h.h, GRID);
            let mut x = h.x + 12;
            let y = h.y + 10;
            x += c.text(x, y, f.name, Size::Small, true, INK);
            x += c.text(x, y, "(", Size::Small, false, INK);
            let parts: Vec<&str> = f.args.split(", ").collect();
            // "..." arguments repeat: the last named one stays bold past the end.
            let k = if k >= parts.len() { parts.iter().rposition(|p| !p.contains("...")).unwrap_or(0).max(parts.len().saturating_sub(2)) } else { k };
            for (i, p) in parts.iter().enumerate() {
                if x > h.x + h.w - 40 {
                    c.text(x, y, "...", Size::Small, false, DIM);
                    break;
                }
                x += c.text(x, y, p, Size::Small, i == k, if i == k { ACCENT } else { INK });
                if i + 1 < parts.len() {
                    x += c.text(x, y, ", ", Size::Small, false, INK);
                }
            }
            c.text(x, y, ")", Size::Small, false, INK);
            let what = crate::photos::ellipsize(f.what, h.w - 24, Size::Small, false);
            c.text(h.x + 12, h.y + 38, &what, Size::Small, false, DIM);
        }
    }

    /// Put the offered name in place of the part typed, with its opening bracket.
    fn take_offer(&mut self) -> bool {
        let (offers, _) = self.help_now();
        let Some(f) = offers.get(self.suggest.min(offers.len().saturating_sub(1))).copied() else { return false };
        let Some(field) = &self.edit else { return false };
        let (typing, _) = fnhelp::context(&field.text, field.text.chars().count());
        let typed = typing.map_or(0, |t| t.chars().count());
        let keep: String = field.text.chars().take(field.text.chars().count() - typed).collect();
        let new = format!("{}{}(", keep, f.name);
        self.edit = Some(TextField::any(&new, 2000, self.shift));
        self.suggest = 0;
        true
    }

    // ---- the list of every function ------------------------------------------------

    fn fn_rects(&self, r: Rect) -> (Rect, Rect, Rect, Rect, Rect) {
        let w = 720.min(r.w - 40);
        let h = 460.min(r.h - 40);
        let d = Rect::new(r.x + (r.w - w) / 2, r.y + (r.h - h) / 2, w, h);
        let kinds = Rect::new(d.x + 12, d.y + 50, 210, h - 50 - 96);
        let names = Rect::new(kinds.x + kinds.w + 12, kinds.y, d.w - kinds.w - 36, kinds.h);
        let ok = Rect::new(d.x + d.w - 12 - 110, d.y + d.h - 48, 110, 36);
        let cancel = Rect::new(ok.x - 10 - 100, ok.y, 100, 36);
        (d, kinds, names, ok, cancel)
    }

    /// The height of a line in the list of kinds (all ten fit).
    fn kind_h(kinds: Rect) -> i32 {
        (kinds.h / fnhelp::KINDS.len() as i32).clamp(24, 30)
    }

    fn fn_names(kind: usize) -> Vec<fnhelp::Help> {
        fnhelp::all().filter(|h| h.kind == kind).collect()
    }

    fn draw_fn_list(&self, c: &mut Canvas, r: Rect) {
        let Some(fl) = &self.fn_list else { return };
        c.fill_rect_alpha(r.x, r.y, r.w, r.h, 0, 100);
        let (d, kinds, names, ok, cancel) = self.fn_rects(r);
        c.round_rect(d.x, d.y, d.w, d.h, 12, rgb(255, 255, 255));
        c.text(d.x + 16, d.y + 14, "Put in a function", Size::Medium, true, INK);
        let kh = Self::kind_h(kinds);
        for (i, k) in fnhelp::KINDS.iter().enumerate() {
            let y = kinds.y + i as i32 * kh;
            if i == fl.kind {
                c.round_rect(kinds.x, y, kinds.w, kh - 2, 5, rgb(222, 238, 228));
            }
            c.text(kinds.x + 10, y + (kh - 18) / 2, k, Size::Small, i == fl.kind, INK);
        }
        let list = Self::fn_names(fl.kind);
        let rows = (names.h / 28).max(1) as usize;
        c.outline_rect(names.x, names.y, names.w, names.h, GRID);
        for (i, f) in list.iter().enumerate().skip(fl.scroll).take(rows) {
            let y = names.y + (i - fl.scroll) as i32 * 28;
            if i == fl.pick {
                c.fill_rect(names.x + 1, y + 1, names.w - 2, 26, rgb(222, 238, 228));
            }
            let nw = c.text(names.x + 10, y + 5, f.name, Size::Small, true, INK);
            let what = crate::photos::ellipsize(f.what, names.w - nw - 30, Size::Small, false);
            c.text(names.x + 22 + nw, y + 5, &what, Size::Small, false, DIM);
        }
        if let Some(f) = list.get(fl.pick) {
            let syntax = crate::photos::ellipsize(&format!("{}({})", f.name, f.args), d.w - 32, Size::Small, true);
            c.text(d.x + 16, names.y + names.h + 8, &syntax, Size::Small, true, ACCENT);
            let what = crate::photos::ellipsize(f.what, ok.x - d.x - 30, Size::Small, false);
            c.text(d.x + 16, ok.y + 9, &what, Size::Small, false, INK);
        }
        c.round_rect(ok.x, ok.y, ok.w, ok.h, 8, ACCENT);
        c.text_centered(ok.x + ok.w / 2, ok.y + 9, "Put it in", Size::Small, true, rgb(255, 255, 255));
        button(c, cancel, "Cancel", false);
    }

    /// The picked function into the cell: "=NAME(" (or after what's typed so far).
    fn put_function(&mut self) {
        let Some(fl) = self.fn_list.take() else { return };
        let Some(f) = Self::fn_names(fl.kind).get(fl.pick).copied() else { return };
        let start = match &self.edit {
            Some(e) if e.text.starts_with('=') => format!("{}{}(", e.text, f.name),
            _ => format!("={}(", f.name),
        };
        self.anchor = self.cur;
        self.edit = Some(TextField::any(&start, 2000, self.shift));
        self.suggest = 0;
    }

    // ---- editing ----------------------------------------------------------------

    fn start_edit(&mut self, initial: &str) {
        self.edit = Some(TextField::any(initial, 2000, self.shift));
        self.suggest = 0;
    }

    fn commit(&mut self) {
        if let Some(f) = self.edit.take() {
            let old = self.wb.edit_text(self.sheet, self.cur.0, self.cur.1);
            // Brackets left open are closed, as Excel does.
            let mut text = String::from(f.text.trim_end());
            if text.starts_with('=') {
                let open = text.chars().filter(|&c| c == '(').count() as i64 - text.chars().filter(|&c| c == ')').count() as i64;
                for _ in 0..open.clamp(0, 20) {
                    text.push(')');
                }
            }
            if text != old {
                self.snapshot();
                self.wb.set_input(self.sheet, self.cur.0, self.cur.1, &text);
                self.changed();
            }
        }
    }

    fn move_by(&mut self, dr: i64, dc: i64, extend: bool, r: Rect) {
        let nr = (self.cur.0 as i64 + dr).clamp(0, MAX_ROWS as i64 - 1) as u32;
        let nc = (self.cur.1 as i64 + dc).clamp(0, MAX_COLS as i64 - 1) as u32;
        self.cur = (nr, nc);
        if !extend {
            self.anchor = self.cur;
        }
        self.note = None;
        self.ensure_visible(r);
    }

    fn style_sel(&mut self, f: &dyn Fn(&mut Style)) {
        self.snapshot();
        let (r0, c0, r1, c1) = self.sel();
        self.wb.restyle(self.sheet, r0, c0, r1, c1, f);
        self.dirty = true;
    }

    /// Borders round the selection: each cell gets the sides that lie on the line asked for.
    fn set_borders(&mut self, which: usize) {
        self.snapshot();
        let (r0, c0, r1, c1) = self.sel();
        let (r1, c1) = (r1.min(r0 + 2000), c1.min(c0 + 200));
        let s = self.sheet;
        for r in r0..=r1 {
            for c in c0..=c1 {
                let edge = |at: bool, bit: u8| if at { bit } else { 0 };
                let outside = edge(c == c0, 1) | edge(r == r0, 2) | edge(c == c1, 4) | edge(r == r1, 8);
                self.wb.restyle(s, r, c, r, c, &|st| {
                    st.border = match which {
                        0 => 15,
                        1 => (st.border & 15) | outside,
                        2 => (st.border & 15) | edge(r == r1, 8),
                        3 => outside | if outside != 0 { 16 } else { 0 },
                        _ => 0,
                    };
                });
            }
        }
        self.dirty = true;
    }

    fn clear_sel(&mut self) {
        let (r0, c0, r1, c1) = self.sel();
        let keys: Vec<(u32, u32)> = self.sh().cells.range((r0, 0)..=(r1, u32::MAX)).map(|(k, _)| *k).filter(|(_, c)| (c0..=c1).contains(c)).collect();
        if keys.is_empty() {
            return;
        }
        self.snapshot();
        for (row, col) in keys {
            self.wb.set_input(self.sheet, row, col, "");
        }
        self.changed();
    }

    fn copy(&mut self) {
        let (r0, c0, r1, c1) = self.sel();
        let cells: Vec<((u32, u32), Cell)> = self
            .sh()
            .cells
            .range((r0, 0)..=(r1, u32::MAX))
            .filter(|((_, c), _)| (c0..=c1).contains(c))
            .map(|((r, c), cell)| ((r - r0, c - c0), cell.clone()))
            .take(100_000)
            .collect();
        let n = (r1 - r0 + 1) as u64 * (c1 - c0 + 1) as u64;
        self.clip = Some(Clip { origin: (r0, c0), cells, size: (r1 - r0 + 1, c1 - c0 + 1) });
        self.note = Some(format!("Copied {} cell{} - Ctrl+V to paste", n, if n == 1 { "" } else { "s" }));
    }

    /// Paste the copied cells at `at`, moving relative references in formulas.
    fn paste_at(&mut self, at: (u32, u32)) {
        let Some(clip) = &self.clip else { return };
        let (h, w) = clip.size;
        let cells: Vec<((u32, u32), Cell)> = clip.cells.clone();
        let origin = clip.origin;
        let s = self.sheet;
        let sh = &mut self.wb.sheets[s];
        // Clear the destination first.
        let keys: Vec<(u32, u32)> = sh.cells.range((at.0, 0)..=(at.0 + h - 1, u32::MAX)).map(|(k, _)| *k).filter(|(_, c)| (at.1..at.1 + w).contains(c)).collect();
        for k in keys {
            sh.cells.remove(&k);
        }
        for ((dr, dc), mut cell) in cells {
            let (r, c) = (at.0 + dr, at.1 + dc);
            if r >= MAX_ROWS || c >= MAX_COLS {
                continue;
            }
            if let Content::Formula(f, _) = &cell.content {
                cell.content = Content::Formula(shift_formula(f, r as i64 - (origin.0 + dr) as i64, c as i64 - (origin.1 + dc) as i64), None);
            }
            sh.cells.insert((r, c), cell);
        }
    }

    fn paste(&mut self) {
        if self.clip.is_none() {
            return;
        }
        self.snapshot();
        let (r0, c0, r1, c1) = self.sel();
        let (h, w) = self.clip.as_ref().unwrap().size;
        // A bigger selection that's a whole multiple of the copy gets it repeated.
        let (sh_, sw) = (r1 - r0 + 1, c1 - c0 + 1);
        let (ny, nx) = if sh_ % h == 0 && sw % w == 0 && (sh_ > h || sw > w) { (sh_ / h, sw / w) } else { (1, 1) };
        for y in 0..ny.min(1000) {
            for x in 0..nx.min(100) {
                self.paste_at((r0 + y * h, c0 + x * w));
            }
        }
        self.cur = (r0, c0);
        self.anchor = (r0 + ny * h - 1, c0 + nx * w - 1);
        self.note = None;
        self.changed();
    }

    /// Ctrl+D / Ctrl+R: the first row (column) of the selection copied through the rest of
    /// it, formulas moved (as Excel does); with one row selected, the row above.
    fn copy_through(&mut self, down: bool) {
        let (r0, c0, r1, c1) = self.sel();
        let (src, dest) = if down {
            if r1 > r0 {
                ((r0, c0, r0, c1), (r0 + 1, c0, r1, c1))
            } else if r0 > 0 {
                ((r0 - 1, c0, r0 - 1, c1), (r0, c0, r0, c1))
            } else {
                return;
            }
        } else if c1 > c0 {
            ((r0, c0, r1, c0), (r0, c0 + 1, r1, c1))
        } else if c0 > 0 {
            ((r0, c0 - 1, r1, c0 - 1), (r0, c0, r1, c0))
        } else {
            return;
        };
        let saved = self.clip.take();
        let (cur, anchor) = (self.cur, self.anchor);
        self.cur = (src.0, src.1);
        self.anchor = (src.2, src.3);
        self.copy();
        self.cur = (dest.0, dest.1);
        self.anchor = (dest.2, dest.3);
        self.paste();
        self.clip = saved;
        self.cur = cur;
        self.anchor = anchor;
        self.note = None;
    }

    /// The Series buttons: the filled cells at the start of the selection (in each column,
    /// or row) carried on as a pattern through the rest of it (`doc::fill`): 1, 2 goes on
    /// 3, 4, 5; Monday goes on Tuesday. With nothing after them selected, the row (column)
    /// before the selection is the start.
    fn fill_sel(&mut self, down: bool) {
        let (r0, c0, r1, c1) = self.sel();
        // How many cells at the start of each line are filled: the fewest over the lines.
        let s = self.sheet;
        let filled = |me: &Self, r: u32, c: u32| me.wb.sheets[s].cells.contains_key(&(r, c));
        let lead = |me: &Self| -> u32 {
            let (len, lines) = if down { (r1 - r0 + 1, c0..=c1.min(c0 + 200)) } else { (c1 - c0 + 1, r0..=r1.min(r0 + 2000)) };
            lines.map(|l| (0..len).take_while(|&i| if down { filled(me, r0 + i, l) } else { filled(me, l, c0 + i) }).count() as u32).min().unwrap_or(0)
        };
        let k = lead(self);
        let (block, n) = if down {
            if k >= 1 && r0 + k <= r1 {
                ((r0, c0, r0 + k - 1, c1), r1 - r0 + 1 - k)
            } else if r0 > 0 && (k == 0 || r1 == r0) {
                ((r0 - 1, c0, r0 - 1, c1), r1 - r0 + 1)
            } else {
                self.note = Some(String::from("Select the first cells of the series and the empty ones after them"));
                return;
            }
        } else if k >= 1 && c0 + k <= c1 {
            ((r0, c0, r1, c0 + k - 1), c1 - c0 + 1 - k)
        } else if c0 > 0 && (k == 0 || c1 == c0) {
            ((r0, c0 - 1, r1, c0 - 1), c1 - c0 + 1)
        } else {
            self.note = Some(String::from("Select the first cells of the series and the empty ones after them"));
            return;
        };
        if (block.2 - block.0) as u64 * (block.3 - block.1) as u64 > 200_000 || n > 100_000 {
            self.note = Some(String::from("That's too many cells to fill at once"));
            return;
        }
        self.snapshot();
        self.wb.fill(self.sheet, block, if down { Way::Down } else { Way::Right }, n);
        self.dirty = true;
        self.note = None;
    }

    /// Where the fill handle is being dragged to: which way, and how many rows (columns).
    fn fill_target(&self, to: (u32, u32)) -> Option<(Way, u32)> {
        let (r0, c0, r1, c1) = self.sel();
        let (down, up) = (to.0.saturating_sub(r1), r0.saturating_sub(to.0));
        let (right, left) = (to.1.saturating_sub(c1), c0.saturating_sub(to.1));
        let best = [(Way::Down, down), (Way::Up, up), (Way::Right, right), (Way::Left, left)].into_iter().max_by_key(|x| x.1)?;
        (best.1 > 0).then_some(best)
    }

    /// The cells a fill would cover: (r0, c0, r1, c1).
    fn fill_block(&self, way: Way, n: u32) -> (u32, u32, u32, u32) {
        let (r0, c0, r1, c1) = self.sel();
        match way {
            Way::Down => (r1 + 1, c0, r1 + n, c1),
            Way::Up => (r0 - n, c0, r0 - 1, c1),
            Way::Right => (r0, c1 + 1, r1, c1 + n),
            Way::Left => (r0, c0 - n, r1, c0 - 1),
        }
    }

    fn do_undo(&mut self) {
        if let Some((sheets, s)) = self.undo.pop() {
            self.redo.push((core::mem::replace(&mut self.wb.sheets, sheets), self.sheet));
            self.sheet = s.min(self.wb.sheets.len() - 1);
            self.wb.recalc();
            self.dirty = true;
            self.chart_sel = self.chart_sel.filter(|&i| i < self.sh().charts.len());
            self.note = Some(String::from("Undone"));
        }
    }

    fn do_redo(&mut self) {
        if let Some((sheets, s)) = self.redo.pop() {
            self.undo.push((core::mem::replace(&mut self.wb.sheets, sheets), self.sheet));
            self.sheet = s.min(self.wb.sheets.len() - 1);
            self.wb.recalc();
            self.dirty = true;
            self.chart_sel = self.chart_sel.filter(|&i| i < self.sh().charts.len());
            self.note = Some(String::from("Done again"));
        }
    }

    /// The join the cursor is in, if any.
    fn merge_at(&self) -> Option<usize> {
        let (r, c) = self.cur;
        self.sh().merges.iter().position(|m| (m.0..=m.2).contains(&r) && (m.1..=m.3).contains(&c))
    }

    /// Put in a chart of the selected cells (or of the table the cursor is in).
    fn insert_chart(&mut self, kind: chart::Kind, r: Rect) {
        let (r0, c0, r1, c1) = self.sel();
        let block = if (r0, c0) == (r1, c1) { self.sh().region(r0, c0) } else { (r0, c0, r1.min(r0 + 5000), c1.min(c0 + 200)) };
        let Some(mut ch) = Chart::from_block(&self.wb, self.sheet, block, kind) else {
            self.note = Some(String::from("Select the cells with the numbers to chart first"));
            return;
        };
        // About 480 by 300 pixels (Excel's 5 by 3 inches), beside the data if that's in
        // view, else below it.
        let g = self.grid(r);
        let span = |start: u32, want: i32, px: &dyn Fn(u32) -> i32| -> u32 {
            let (mut n, mut sum) = (0u32, 0i32);
            while sum < want && n < 60 {
                sum += px(start + n);
                n += 1;
            }
            n.max(2)
        };
        let sh = self.sh();
        let beside = (block.0, block.3 + 2);
        let cols = span(beside.1, 480, &|c| col_px(sh, c));
        let right_edge = self.col_x(g, beside.1 + cols);
        let at = if right_edge <= g.x + g.w { beside } else { (block.2 + 2, block.1) };
        let (w, h) = (span(at.1, 480, &|c| col_px(sh, c)), span(at.0, 300, &|r| row_px(sh, r)));
        ch.from = at;
        ch.to = (at.0 + h, at.1 + w);
        self.snapshot();
        self.wb.sheets[self.sheet].charts.push(ch);
        self.chart_sel = Some(self.sh().charts.len() - 1);
        // Scrolled to it, if it's below the view.
        let (fr, _) = self.sh().freeze;
        if ch_bottom_hidden(self, r) {
            self.top = self.sh().charts.last().map_or(self.top, |c| c.from.0.saturating_sub(1)).max(fr);
        }
        self.note = Some(String::from("Chart put in: drag it to move it, its corner to size it"));
    }

    fn tool(&mut self, t: Tool, r: Rect) -> SheetAction {
        self.commit();
        let toggle_menu = |me: &mut Self, m: Menu| me.menu = if me.menu == Some(m) { None } else { Some(m) };
        match t {
            Tool::Back => return SheetAction::Close,
            Tool::Save => return SheetAction::Save,
            Tool::Print => return SheetAction::Print,
            Tool::Undo => self.do_undo(),
            Tool::Redo => self.do_redo(),
            Tool::Tab(tab) => {
                self.tab = tab;
                self.chart_sel = None;
                self.menu = None;
            }
            Tool::Bold | Tool::Italic | Tool::Underline | Tool::Strike | Tool::Wrap => {
                let st = self.sh().style(self.cur.0, self.cur.1);
                match t {
                    Tool::Bold => {
                        let v = !st.bold;
                        self.style_sel(&|s| s.bold = v);
                    }
                    Tool::Italic => {
                        let v = !st.italic;
                        self.style_sel(&|s| s.italic = v);
                    }
                    Tool::Underline => {
                        let v = !st.underline;
                        self.style_sel(&|s| s.underline = v);
                    }
                    Tool::Strike => {
                        let v = !st.strike;
                        self.style_sel(&|s| s.strike = v);
                    }
                    _ => {
                        let v = !st.wrap;
                        self.style_sel(&|s| s.wrap = v);
                    }
                }
            }
            Tool::SizeDown | Tool::SizeUp => {
                let pt = self.sh().style(self.cur.0, self.cur.1).points() as u8;
                let next = if t == Tool::SizeUp { SIZES.iter().find(|&&z| z > pt).copied().unwrap_or(pt) } else { SIZES.iter().rev().find(|&&z| z < pt).copied().unwrap_or(pt) };
                let v = if next == 11 { 0 } else { next };
                self.style_sel(&|s| s.size = v);
            }
            Tool::Size => toggle_menu(self, Menu::Size),
            Tool::Borders => toggle_menu(self, Menu::Borders),
            Tool::TextColor => toggle_menu(self, Menu::TextColor),
            Tool::Fill => toggle_menu(self, Menu::Fill),
            Tool::Format => toggle_menu(self, Menu::Format),
            Tool::Chart => toggle_menu(self, Menu::Chart),
            Tool::ChartKind => toggle_menu(self, Menu::ChartKind),
            Tool::Left | Tool::Center | Tool::Right => {
                let a = match t {
                    Tool::Left => -1,
                    Tool::Center => 1,
                    _ => 2,
                };
                let a = if self.sh().style(self.cur.0, self.cur.1).align == a { 0 } else { a };
                self.style_sel(&|s| s.align = a);
            }
            Tool::Wider | Tool::Narrower => {
                self.snapshot();
                let (_, c0, _, c1) = self.sel();
                for col in c0..=c1.min(c0 + 200) {
                    let w = self.sh().width(col);
                    let nw = if t == Tool::Wider { w + 3.0 } else { (w - 3.0).max(2.0) };
                    self.wb.sheets[self.sheet].widths.insert(col, nw);
                }
                self.ensure_visible(r);
            }
            Tool::Sum => self.auto_sum(r),
            Tool::Today => {
                self.snapshot();
                let (y, m, d) = crate::rtc::date();
                let s = self.sheet;
                self.wb.set_input(s, self.cur.0, self.cur.1, &format!("{}/{}/{}", m, d, y));
                self.changed();
            }
            Tool::Merge => {
                self.snapshot();
                let s = self.sheet;
                match self.merge_at() {
                    Some(i) => {
                        self.wb.sheets[s].merges.remove(i);
                        self.note = Some(String::from("Cells split apart"));
                    }
                    None => {
                        let (r0, c0, r1, c1) = self.sel();
                        if (r0, c0) == (r1, c1) || r1 - r0 > 1000 || c1 - c0 > 100 {
                            self.undo.pop();
                            self.note = Some(String::from("Select the cells to join first"));
                        } else {
                            // Only the top-left cell's contents stay, as in Excel.
                            let keys: Vec<(u32, u32)> = self.sh().cells.range((r0, 0)..=(r1, u32::MAX)).map(|(k, _)| *k).filter(|&(rr, cc)| (c0..=c1).contains(&cc) && (rr, cc) != (r0, c0)).collect();
                            for k in keys {
                                self.wb.sheets[s].cells.remove(&k);
                            }
                            self.wb.sheets[s].merges.retain(|m| m.2 < r0 || m.0 > r1 || m.3 < c0 || m.1 > c1);
                            self.wb.sheets[s].merges.push((r0, c0, r1, c1));
                            self.cur = (r0, c0);
                            self.anchor = (r0, c0);
                            self.changed();
                            self.note = Some(String::from("Cells joined"));
                        }
                    }
                }
            }
            Tool::Function => {
                self.fn_list = if self.fn_list.is_some() { None } else { Some(FnList { kind: 0, pick: 0, scroll: 0 }) };
            }
            Tool::SortUp => self.sort(false),
            Tool::SortDown => self.sort(true),
            Tool::FillDown => self.fill_sel(true),
            Tool::FillRight => self.fill_sel(false),
            Tool::Find => {
                self.goal = None;
                self.find = if self.find.is_some() { None } else { Some(TextField::new("", 60)) };
            }
            Tool::Goal => {
                self.find = None;
                self.open_goal();
            }
            Tool::Cells => {
                self.menu_at = None;
                toggle_menu(self, Menu::Cell);
            }
            Tool::FreezeRow | Tool::FreezeCol | Tool::FreezeHere | Tool::Unfreeze => {
                self.snapshot();
                let f = match t {
                    Tool::FreezeRow => (1, 0),
                    Tool::FreezeCol => (0, 1),
                    Tool::FreezeHere => (self.cur.0.min(100), self.cur.1.min(30)),
                    _ => (0, 0),
                };
                self.wb.sheets[self.sheet].freeze = f;
                self.top = self.top.max(f.0);
                self.left = self.left.max(f.1);
                self.note = Some(String::from(match f {
                    (0, 0) => "Everything scrolls",
                    (_, 0) => "The rows above stay in view",
                    (0, _) => "The columns to the left stay in view",
                    _ => "The rows above and columns to the left stay in view",
                }));
            }
            Tool::ChartTitle => {
                if let Some(i) = self.chart_sel {
                    let t = self.sh().charts.get(i).map(|c| c.title.clone()).unwrap_or_default();
                    self.rename = Some(Rename { field: TextField::any(&t, 120, false), chart: Some(i) });
                }
            }
            Tool::ChartTrend | Tool::ChartLegend => {
                if let Some(i) = self.chart_sel {
                    self.snapshot();
                    let s = self.sheet;
                    if let Some(ch) = self.wb.sheets[s].charts.get_mut(i) {
                        if t == Tool::ChartTrend {
                            ch.trend = !ch.trend;
                        } else {
                            ch.legend = !ch.legend;
                        }
                    }
                }
            }
            Tool::ChartDelete => {
                if let Some(i) = self.chart_sel.take() {
                    self.snapshot();
                    let s = self.sheet;
                    if i < self.wb.sheets[s].charts.len() {
                        self.wb.sheets[s].charts.remove(i);
                    }
                    self.note = Some(String::from("Chart deleted - Undo brings it back"));
                }
            }
            Tool::ChartDone => self.chart_sel = None,
        }
        SheetAction::Redraw
    }

    // ---- sums, sorting, finding, rows and columns ----------------------------------

    /// How far the sheet is in use: (last row, last column).
    fn used(&self) -> (u32, u32) {
        self.sh().extent().unwrap_or((0, 0))
    }

    /// The rows the selection covers, as (first, how many); None when whole columns are
    /// selected (then there's no telling which rows are meant).
    fn row_span(&self) -> Option<(u32, u32)> {
        let (r0, _, r1, _) = self.sel();
        (r1 - r0 < 5000).then_some((r0, r1 - r0 + 1))
    }

    fn col_span(&self) -> Option<(u32, u32)> {
        let (_, c0, _, c1) = self.sel();
        (c1 - c0 < 500).then_some((c0, c1 - c0 + 1))
    }

    /// A line of the cell menu: what it says, and whether it can be used now.
    fn cell_item(&self, item: CellItem) -> (String, bool) {
        let many = |n: u32, one: &str, more: &str| if n == 1 { String::from(one) } else { more.replace("{}", &format!("{}", n)) };
        let (rows, cols) = (self.row_span(), self.col_span());
        let (rn, cn) = (rows.map_or(1, |x| x.1), cols.map_or(1, |x| x.1));
        match item {
            CellItem::Cut => (String::from("Cut"), true),
            CellItem::Copy => (String::from("Copy"), true),
            CellItem::Paste => (String::from("Paste"), self.clip.is_some()),
            CellItem::RowAbove => (many(rn, "Insert a row above", "Insert {} rows above"), rows.is_some()),
            CellItem::RowBelow => (many(rn, "Insert a row below", "Insert {} rows below"), rows.is_some()),
            CellItem::ColLeft => (many(cn, "Insert a column to the left", "Insert {} columns to the left"), cols.is_some()),
            CellItem::ColRight => (many(cn, "Insert a column to the right", "Insert {} columns to the right"), cols.is_some()),
            CellItem::DelRows => (many(rn, "Delete this row", "Delete these {} rows"), rows.is_some()),
            CellItem::DelCols => (many(cn, "Delete this column", "Delete these {} columns"), cols.is_some()),
            CellItem::Clear => (String::from("Clear what's in the cells"), true),
        }
    }

    fn pick_cell_item(&mut self, item: CellItem, r: Rect) {
        if !self.cell_item(item).1 {
            return;
        }
        let s = self.sheet;
        let (rows, cols) = (self.row_span(), self.col_span());
        let structure = |me: &mut Self, by_rows: bool, at: u32, n: i64| {
            me.snapshot();
            me.wb.restructure(s, by_rows, at, n);
            me.changed();
        };
        match item {
            CellItem::Cut => {
                self.copy();
                self.clear_sel();
            }
            CellItem::Copy => self.copy(),
            CellItem::Paste => self.paste(),
            CellItem::Clear => self.clear_sel(),
            CellItem::RowAbove | CellItem::RowBelow | CellItem::DelRows => {
                let Some((r0, n)) = rows else { return };
                match item {
                    CellItem::RowAbove => structure(self, true, r0, n as i64),
                    CellItem::RowBelow => {
                        structure(self, true, r0 + n, n as i64);
                        self.cur.0 += n;
                        self.anchor.0 += n;
                    }
                    _ => structure(self, true, r0, -(n as i64)),
                }
                self.note = Some(match (item, n) {
                    (CellItem::DelRows, 1) => format!("Row {} deleted - Undo brings it back", r0 + 1),
                    (CellItem::DelRows, _) => format!("{} rows deleted - Undo brings them back", n),
                    (_, 1) => String::from("A row put in"),
                    _ => format!("{} rows put in", n),
                });
            }
            CellItem::ColLeft | CellItem::ColRight | CellItem::DelCols => {
                let Some((c0, n)) = cols else { return };
                match item {
                    CellItem::ColLeft => structure(self, false, c0, n as i64),
                    CellItem::ColRight => {
                        structure(self, false, c0 + n, n as i64);
                        self.cur.1 += n;
                        self.anchor.1 += n;
                    }
                    _ => structure(self, false, c0, -(n as i64)),
                }
                self.note = Some(match (item, n) {
                    (CellItem::DelCols, 1) => format!("Column {} deleted - Undo brings it back", col_name(c0)),
                    (CellItem::DelCols, _) => format!("{} columns deleted - Undo brings them back", n),
                    (_, 1) => String::from("A column put in"),
                    _ => format!("{} columns put in", n),
                });
            }
        }
        self.cur = (self.cur.0.min(MAX_ROWS - 1), self.cur.1.min(MAX_COLS - 1));
        self.anchor = (self.anchor.0.min(MAX_ROWS - 1), self.anchor.1.min(MAX_COLS - 1));
        self.ensure_visible(r);
    }

    /// The Sum button. Several cells selected: a sum under each column (beside a single
    /// row). One cell: the sum of the numbers right above it, or else of those to its left.
    fn auto_sum(&mut self, r: Rect) {
        let s = self.sheet;
        let (r0, c0, r1, c1) = self.sel();
        let (ur, uc) = self.used();
        let num = |me: &Self, row: u32, col: u32| matches!(me.wb.value(s, row, col), Value::Num(_));
        let empty = |me: &Self, row: u32, col: u32| me.wb.edit_text(s, row, col).is_empty();
        // (where the sum goes, what it adds up, the cell whose number format it takes)
        let mut sums: Vec<((u32, u32), String, (u32, u32))> = Vec::new();
        if (r0, c0) != (r1, c1) {
            let (r1, c1) = (r1.min(ur), c1.min(uc));
            if r1 < r0 || c1 < c0 {
                return;
            }
            if r0 == r1 {
                sums.push(((r0, c1 + 1), format!("{}:{}", cell_name(r0, c0), cell_name(r0, c1)), (r0, c1)));
            } else {
                for col in c0..=c1 {
                    if (r0..=r1).any(|row| num(self, row, col)) {
                        sums.push(((r1 + 1, col), format!("{}:{}", cell_name(r0, col), cell_name(r1, col)), (r1, col)));
                    }
                }
            }
            if sums.is_empty() || sums.iter().any(|(at, _, _)| !empty(self, at.0, at.1)) {
                self.note = Some(String::from(if sums.is_empty() { "No numbers there to add up" } else { "The cells for the sums aren't empty" }));
                return;
            }
        } else {
            let (row, col) = self.cur;
            let mut top = row;
            while top > 0 && num(self, top - 1, col) {
                top -= 1;
            }
            let mut left = col;
            while left > 0 && num(self, row, left - 1) {
                left -= 1;
            }
            if top < row {
                sums.push(((row, col), format!("{}:{}", cell_name(top, col), cell_name(row - 1, col)), (row - 1, col)));
            } else if left < col {
                sums.push(((row, col), format!("{}:{}", cell_name(row, left), cell_name(row, col - 1)), (row, col - 1)));
            } else {
                // Nothing to guess from: start the formula for the user to finish.
                self.anchor = self.cur;
                self.start_edit("=SUM(");
                return;
            }
        }
        self.snapshot();
        let first = sums[0].0;
        for ((row, col), range, like) in sums {
            self.wb.set_input(s, row, col, &format!("=SUM({})", range));
            let fmt = self.sh().style(like.0, like.1).fmt;
            self.wb.restyle(s, row, col, row, col, &|st| st.fmt = fmt.clone());
        }
        self.changed();
        self.cur = first;
        self.anchor = first;
        self.ensure_visible(r);
    }

    /// Sort the list the cursor is in by the cursor's column (several rows selected: those
    /// rows). Each row stays together.
    fn sort(&mut self, down: bool) {
        let s = self.sheet;
        let (r0, c0, r1, c1) = self.sel();
        let key = self.cur.1;
        let (ur, uc) = self.used();
        let block = if r1 > r0 && r1 - r0 < MAX_ROWS - 1 {
            // The chosen rows, as wide as the list they're part of.
            let (_, lc0, _, lc1) = self.sh().region(r0, c0);
            Some((r0, c0.min(lc0), r1.min(ur), c1.min(uc).max(lc1)))
        } else if r1 > r0 {
            // A whole column: the list in it.
            (0..=ur).find_map(|row| self.wb.sort_block(s, row, key))
        } else {
            self.wb.sort_block(s, self.cur.0, key)
        };
        let Some((a, b, z, y)) = block.filter(|b| b.2 > b.0) else {
            self.note = Some(String::from("Click a cell in the list to sort first (in the column to sort by)"));
            return;
        };
        self.snapshot();
        self.wb.sort_rows(s, a, z, b, y, key, down);
        self.changed();
        self.note = Some(format!("Rows {} to {} sorted by column {}, {}", a + 1, z + 1, col_name(key), if down { "largest first" } else { "smallest first" }));
    }

    fn find_rect(&self, r: Rect) -> Rect {
        let g = self.grid(r);
        Rect::new(g.x + g.w - 366, g.y + HH + 8, 350, 44)
    }

    fn draw_find(&self, c: &mut Canvas, r: Rect) {
        let Some(f) = &self.find else { return };
        let b = self.find_rect(r);
        c.round_rect_alpha(b.x + 2, b.y + 4, b.w, b.h, 8, 0, 60);
        c.round_rect(b.x, b.y, b.w, b.h, 8, rgb(255, 255, 255));
        c.outline_rect(b.x, b.y, b.w, b.h, GRID);
        f.draw(c, Rect::new(b.x + 8, b.y + 6, 210, 32));
        if f.text.is_empty() {
            c.text(b.x + 20, b.y + 14, "Find in this sheet", Size::Small, false, DIM);
        }
        button(c, Rect::new(b.x + 226, b.y + 6, 70, 32), "Next", false);
        button(c, Rect::new(b.x + 304, b.y + 6, 38, 32), "x", false);
    }

    // ---- Goal Seek ----

    /// Open Goal Seek on the cell the cursor is on (it must hold a formula): what it comes to
    /// now, and the first number cell its formula uses as the one to change.
    fn open_goal(&mut self) {
        if self.goal.is_some() {
            self.goal = None;
            return;
        }
        let s = self.sheet;
        let target = self.cur;
        let Some(Content::Formula(f, _)) = self.sh().cells.get(&target).map(|c| &c.content) else {
            self.note = Some(String::from("Goal Seek: first click the cell with the formula to aim"));
            return;
        };
        let changing = crate::doc::goal::refs(f).into_iter().find(|rc| matches!(self.sh().cells.get(rc).map(|c| &c.content), Some(Content::Num(_))));
        let now = match self.wb.value(s, target.0, target.1) {
            Value::Num(n) => general(n),
            _ => String::new(),
        };
        self.goal = Some(Goal {
            target,
            want: TextField::new(&now, 24),
            changing: TextField::new(&changing.map(|(r, c)| cell_name(r, c)).unwrap_or_default(), 12),
            on_changing: false,
            msg: None,
        });
    }

    /// The panel and its parts: (panel, the value box, the cell box, Solve, close, where
    /// "by changing" goes).
    fn goal_parts(&self, r: Rect) -> Option<(Rect, Rect, Rect, Rect, Rect, i32)> {
        let g = self.goal.as_ref()?;
        let grid = self.grid(r);
        let w = 560.min(grid.w - 16);
        let b = Rect::new(grid.x + grid.w - w - 16, grid.y + HH + 8, w, 92);
        let lead = text_width(&format!("Make {} come to", cell_name(g.target.0, g.target.1)), Size::Small, false);
        let want = Rect::new(b.x + 14 + lead + 10, b.y + 8, 130, 32);
        let by = want.x + want.w + 12;
        let changing = Rect::new(by + text_width("by changing", Size::Small, false) + 10, b.y + 8, 80, 32);
        let close = Rect::new(b.x + b.w - 8 - 38, b.y + 50, 38, 32);
        let solve = Rect::new(close.x - 8 - 80, b.y + 50, 80, 32);
        Some((b, want, changing, solve, close, by))
    }

    fn draw_goal(&self, c: &mut Canvas, r: Rect) {
        let (Some(g), Some((b, want, changing, solve, close, by))) = (&self.goal, self.goal_parts(r)) else { return };
        c.round_rect_alpha(b.x + 2, b.y + 4, b.w, b.h, 8, 0, 60);
        c.round_rect(b.x, b.y, b.w, b.h, 8, rgb(255, 255, 255));
        c.outline_rect(b.x, b.y, b.w, b.h, GRID);
        c.text(b.x + 14, b.y + 14, &format!("Make {} come to", cell_name(g.target.0, g.target.1)), Size::Small, false, INK);
        c.text(by, b.y + 14, "by changing", Size::Small, false, INK);
        for (field, rect, on) in [(&g.want, want, !g.on_changing), (&g.changing, changing, g.on_changing)] {
            if on {
                field.draw(c, rect);
            } else {
                c.round_rect(rect.x, rect.y, rect.w, rect.h, 6, rgb(255, 255, 255));
                c.outline_rect(rect.x, rect.y, rect.w, rect.h, GRID);
                c.text(rect.x + 10, rect.y + 8, &field.text, Size::Small, false, INK);
            }
        }
        let msg = g.msg.as_deref().unwrap_or(if g.on_changing { "Type a cell, or click one in the sheet" } else { "Type what it should come to" });
        let msg = crate::photos::ellipsize(msg, solve.x - b.x - 24, Size::Small, false);
        c.text(b.x + 14, b.y + 57, &msg, Size::Small, false, DIM);
        button(c, solve, "Solve", true);
        button(c, close, "x", false);
    }

    /// Find the number for the cell to change (undone with Undo, like any change).
    fn solve_goal(&mut self) {
        let Some(g) = &self.goal else { return };
        let want = g.want.text.trim().replace(',', "");
        let want = match crate::doc::sheet::parse_number(&want) {
            Some((n, _)) => n,
            None => {
                self.goal.as_mut().unwrap().msg = Some(String::from("What should it come to? Type a number"));
                return;
            }
        };
        let Some(changing) = crate::doc::sheet::parse_cell(g.changing.text.trim()) else {
            self.goal.as_mut().unwrap().msg = Some(String::from("Which cell should change? Type one, like B1"));
            return;
        };
        let target = g.target;
        self.snapshot();
        let s = self.sheet;
        let msg = match crate::doc::goal::seek(&mut self.wb, s, target, changing, want) {
            Ok(f) => {
                self.dirty = true;
                kprintln!("sheet: goal seek: {} = {} gives {} = {}", cell_name(changing.0, changing.1), f.value, cell_name(target.0, target.1), f.result);
                format!("Done: {} is now {}, so {} comes to {}", cell_name(changing.0, changing.1), self.wb.display(s, changing.0, changing.1), cell_name(target.0, target.1), self.wb.display(s, target.0, target.1))
            }
            Err(e) => {
                self.undo.pop();
                e
            }
        };
        kprintln!("sheet: goal seek: {}", msg);
        if let Some(g) = &mut self.goal {
            g.msg = Some(msg);
        }
    }

    /// Go to the next cell after the cursor that shows (or holds) what's in the Find box.
    fn find_next(&mut self, r: Rect) {
        let Some(q) = self.find.as_ref().map(|f| f.text.trim().to_lowercase()).filter(|q| !q.is_empty()) else { return };
        let s = self.sheet;
        let keys: Vec<(u32, u32)> = self.sh().cells.keys().copied().collect();
        let start = keys.iter().position(|k| *k > self.cur).unwrap_or(0);
        let hit = (0..keys.len()).map(|i| keys[(start + i) % keys.len()]).find(|&(row, col)| self.wb.display(s, row, col).to_lowercase().contains(&q) || self.wb.edit_text(s, row, col).to_lowercase().contains(&q));
        match hit {
            Some(cell) => {
                self.note = Some(format!("Found in {}", cell_name(cell.0, cell.1)));
                self.cur = cell;
                self.anchor = cell;
                self.ensure_visible(r);
            }
            None => self.note = Some(format!("\"{}\" isn't in this sheet", q)),
        }
    }

    /// The right mouse button: the cell menu, for the cell under the pointer (or for the
    /// selection, when the pointer is inside it).
    pub fn on_right_press(&mut self, x: i32, y: i32, r: Rect) -> SheetAction {
        if self.rename.is_some() || self.fn_list.is_some() {
            return SheetAction::None;
        }
        let g = self.grid(r);
        if !g.contains(x, y) {
            return SheetAction::None;
        }
        self.commit();
        self.chart_sel = None;
        let (r0, c0, r1, c1) = self.sel();
        if y < g.y + HH && x >= g.x + RW {
            // A column's heading: that column, unless it's among the selected ones.
            if let Some(&(col, _, _)) = self.cols_in(g).iter().find(|(_, cx, w)| x >= *cx && x < cx + w) {
                if !(c0..=c1).contains(&col) || r1 - r0 < MAX_ROWS - 1 {
                    self.cur = (0, col);
                    self.anchor = (MAX_ROWS - 1, col);
                }
            }
        } else if x < g.x + RW && y >= g.y + HH {
            if let Some(&(row, _, _)) = self.rows_in(g).iter().find(|(_, ry, h)| y >= *ry && y < ry + h) {
                if !(r0..=r1).contains(&row) || c1 - c0 < MAX_COLS - 1 {
                    self.cur = (row, 0);
                    self.anchor = (row, MAX_COLS - 1);
                }
            }
        } else if let Some(cell) = self.cell_at(g, x, y) {
            if !((r0..=r1).contains(&cell.0) && (c0..=c1).contains(&cell.1)) {
                self.cur = cell;
                self.anchor = cell;
            }
        } else {
            return SheetAction::None;
        }
        self.note = None;
        self.menu = Some(Menu::Cell);
        self.menu_at = Some((x, y));
        SheetAction::Redraw
    }

    fn menu_pick(&mut self, m: Menu, b: Rect, x: i32, y: i32, r: Rect) {
        let line = ((y - b.y - 6).max(0) / ITEM_H) as usize;
        match m {
            Menu::Cell => {
                self.menu = None;
                if let Some(item) = CELL_ITEMS.get(line) {
                    self.pick_cell_item(*item, r);
                }
            }
            Menu::Size => {
                self.menu = None;
                if let Some(&pt) = SIZES.get(line) {
                    let v = if pt == 11 { 0 } else { pt };
                    self.style_sel(&|s| s.size = v);
                }
            }
            Menu::Borders => {
                self.menu = None;
                if line < BORDERS.len() {
                    self.set_borders(line);
                }
            }
            Menu::Chart => {
                self.menu = None;
                if let Some(&k) = chart::Kind::ALL.get(line) {
                    self.insert_chart(k, r);
                }
            }
            Menu::ChartKind => {
                self.menu = None;
                if let (Some(&k), Some(i)) = (chart::Kind::ALL.get(line), self.chart_sel) {
                    self.snapshot();
                    let s = self.sheet;
                    if let Some(ch) = self.wb.sheets[s].charts.get_mut(i) {
                        ch.kind = k;
                        if k == chart::Kind::Pie {
                            ch.series.truncate(1);
                            ch.legend = true;
                        }
                    }
                }
            }
            Menu::Format => {
                let i = ((y - b.y - 6) / 34) as usize;
                let cur = self.sh().style(self.cur.0, self.cur.1).fmt;
                let bump = |f: &NumFmt, d: i8| -> NumFmt {
                    let nd = |x: u8| (x as i8 + d).clamp(0, 8) as u8;
                    match f.clone() {
                        NumFmt::Number { decimals, thousands } => NumFmt::Number { decimals: nd(decimals), thousands },
                        NumFmt::Money { symbol, decimals } => NumFmt::Money { symbol, decimals: nd(decimals) },
                        NumFmt::Percent { decimals } => NumFmt::Percent { decimals: nd(decimals) },
                        _ => NumFmt::Number { decimals: if d > 0 { 1 } else { 0 }, thousands: false },
                    }
                };
                let new = match i {
                    0 => Some(NumFmt::General),
                    1 => Some(NumFmt::Number { decimals: 2, thousands: true }),
                    2 => Some(NumFmt::Money { symbol: '$', decimals: 2 }),
                    3 => Some(NumFmt::Percent { decimals: 0 }),
                    4 => Some(NumFmt::Date),
                    5 => Some(bump(&cur, 1)),
                    6 => Some(bump(&cur, -1)),
                    _ => None,
                };
                if let Some(f) = new {
                    self.style_sel(&|s| s.fmt = f.clone());
                }
                if i < 5 {
                    self.menu = None;
                }
            }
            Menu::TextColor | Menu::Fill => {
                let pick = if y >= b.y + 10 + 3 * 34 {
                    Some(None)
                } else {
                    let (cx, cy) = ((x - b.x - 10) / 34, (y - b.y - 10) / 34);
                    if (0..5).contains(&cx) && (0..3).contains(&cy) {
                        Some(Some(PALETTE[(cy * 5 + cx) as usize]))
                    } else {
                        None
                    }
                };
                if let Some(col) = pick {
                    if m == Menu::Fill {
                        self.style_sel(&|s| s.fill = col);
                    } else {
                        self.style_sel(&|s| s.color = col.filter(|&c| c != 0));
                    }
                    self.menu = None;
                }
            }
        }
    }

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect, now: u64) -> SheetAction {
        if self.rename.is_some() {
            let (_, _, ok, cancel, delete) = Self::rename_rects(r);
            let chart = self.rename.as_ref().unwrap().chart;
            if ok.contains(x, y) {
                self.finish_rename();
            } else if cancel.contains(x, y) {
                self.rename = None;
            } else if chart.is_none() && delete.contains(x, y) && self.wb.sheets.len() > 1 {
                self.snapshot();
                self.wb.sheets.remove(self.sheet);
                self.sheet = self.sheet.min(self.wb.sheets.len() - 1);
                self.rename = None;
                self.cur = (0, 0);
                self.anchor = (0, 0);
                self.top = 0;
                self.left = 0;
                self.changed();
            }
            return SheetAction::Redraw;
        }
        if self.fn_list.is_some() {
            let (d, kinds, names, ok, cancel) = self.fn_rects(r);
            let fl = self.fn_list.as_mut().unwrap();
            if ok.contains(x, y) {
                self.put_function();
            } else if cancel.contains(x, y) || !d.contains(x, y) {
                self.fn_list = None;
            } else if kinds.contains(x, y) {
                let k = ((y - kinds.y) / Self::kind_h(kinds)) as usize;
                if k < fnhelp::KINDS.len() {
                    *fl = FnList { kind: k, pick: 0, scroll: 0 };
                }
            } else if names.contains(x, y) {
                let i = fl.scroll + ((y - names.y) / 28) as usize;
                if i < Self::fn_names(fl.kind).len() {
                    let again = fl.pick == i;
                    fl.pick = i;
                    let double = again && matches!(self.last_click, Some((c, t)) if c == (u32::MAX, i as u32) && crate::clicks::double(t, now));
                    self.last_click = Some(((u32::MAX, i as u32), now));
                    if double {
                        self.put_function();
                    }
                }
            }
            return SheetAction::Redraw;
        }
        if let Some((m, b)) = self.menu_rect(r) {
            if b.contains(x, y) {
                self.menu_pick(m, b, x, y, r);
                return SheetAction::Redraw;
            }
            self.menu = None;
            // Clicking another tool still works below.
        }
        // A function offered while typing a formula.
        let (offers, _) = self.help_now();
        if !offers.is_empty() {
            let h = self.help_rect(r, offers.len() + 1);
            if h.contains(x, y) {
                let i = ((y - h.y - 5) / 30) as usize;
                if i < offers.len() {
                    self.suggest = i;
                    self.take_offer();
                }
                return SheetAction::Redraw;
            }
        }
        if let Some((b, want, changing, solve, close, _)) = self.goal_parts(r) {
            if b.contains(x, y) {
                let g = self.goal.as_mut().unwrap();
                if want.contains(x, y) {
                    g.on_changing = false;
                } else if changing.contains(x, y) {
                    g.on_changing = true;
                } else if solve.contains(x, y) {
                    self.solve_goal();
                } else if close.contains(x, y) {
                    self.goal = None;
                }
                return SheetAction::Redraw;
            }
            // Typing the cell to change: a click on a cell puts its name there.
            if self.goal.as_ref().is_some_and(|g| g.on_changing) {
                if let Some(cell) = self.cell_at(self.grid(r), x, y) {
                    self.goal.as_mut().unwrap().changing = TextField::new(&cell_name(cell.0, cell.1), 12);
                    return SheetAction::Redraw;
                }
            }
        }
        if self.find.is_some() {
            let b = self.find_rect(r);
            if b.contains(x, y) {
                if x >= b.x + 304 {
                    self.find = None;
                } else if x >= b.x + 226 {
                    self.find_next(r);
                }
                return SheetAction::Redraw;
            }
        }
        let (tools, _) = self.tool_rects(r);
        if let Some((t, _, _)) = tools.iter().find(|(_, _, b)| b.contains(x, y)) {
            if (*t == Tool::Undo && self.undo.is_empty()) || (*t == Tool::Redo && self.redo.is_empty()) {
                return SheetAction::None;
            }
            return self.tool(*t, r);
        }
        let b = self.bar(r);
        if b.contains(x, y) && x > b.x + 126 {
            if self.edit.is_none() {
                self.chart_sel = None;
                let t = self.wb.edit_text(self.sheet, self.cur.0, self.cur.1);
                self.start_edit(&t);
            }
            return SheetAction::Redraw;
        }
        let (tabs, plus) = self.tab_rects(r);
        if plus.contains(x, y) {
            self.commit();
            self.snapshot();
            let name = self.wb.new_sheet_name();
            self.wb.sheets.push(Sheet::new(&name));
            self.switch_sheet(self.wb.sheets.len() - 1);
            return SheetAction::Redraw;
        }
        if let Some(i) = tabs.iter().position(|t| t.contains(x, y)) {
            self.commit();
            let double = matches!(self.last_tab, Some((j, t)) if j == i && crate::clicks::double(t, now));
            self.last_tab = Some((i, now));
            self.switch_sheet(i);
            if double {
                let name = self.wb.sheets[i].name.clone();
                self.rename = Some(Rename { field: TextField::new(&name, 31), chart: None });
            }
            return SheetAction::Redraw;
        }
        let g = self.grid(r);
        if g.contains(x, y) {
            self.commit();
            // A chart: pick it, and hold it (its corner: to size it).
            let area = self.scroll_area(g);
            if area.contains(x, y) {
                let hit = self.sh().charts.iter().enumerate().rev().map(|(i, ch)| (i, self.chart_rect(g, ch))).find(|(_, cr)| Rect::new(cr.x - 5, cr.y - 5, cr.w + 10, cr.h + 10).contains(x, y));
                if let Some((i, cr)) = hit {
                    self.chart_sel = Some(i);
                    self.menu = None;
                    let corner = (x - (cr.x + cr.w)).abs() <= 8 && (y - (cr.y + cr.h)).abs() <= 8;
                    if corner {
                        self.drag = Some(Drag::ChartSize(i));
                    } else if let Some(cell) = self.cell_at(g, x, y) {
                        let ch = &self.sh().charts[i];
                        self.drag = Some(Drag::ChartMove(i, cell.0 as i64 - ch.from.0 as i64, cell.1 as i64 - ch.from.1 as i64));
                    }
                    self.before_drag = Some((self.wb.sheets.clone(), self.sheet));
                    return SheetAction::Redraw;
                }
            }
            self.chart_sel = None;
            // The fill handle.
            if let Some(hd) = self.fill_handle(g) {
                if Rect::new(hd.x - 3, hd.y - 3, hd.w + 6, hd.h + 6).contains(x, y) {
                    self.drag = Some(Drag::Fill(self.cur));
                    return SheetAction::Redraw;
                }
            }
            // Column / row headers select whole columns / rows; their edges resize them.
            if y < g.y + HH && x >= g.x + RW {
                let cols = self.cols_in(g);
                if let Some(&(col, cx, w)) = cols.iter().find(|(_, cx, w)| (x - (cx + w)).abs() <= 4) {
                    let double = matches!(self.last_edge, Some((true, c, t)) if c == col && crate::clicks::double(t, now));
                    self.last_edge = Some((true, col, now));
                    if double {
                        self.fit_column(col);
                    } else {
                        self.before_drag = Some((self.wb.sheets.clone(), self.sheet));
                        self.drag = Some(Drag::Col(col, x, w));
                    }
                    let _ = cx;
                    return SheetAction::Redraw;
                }
                if let Some(&(col, _, _)) = cols.iter().find(|(_, cx, w)| x >= *cx && x < cx + w) {
                    // The whole column; the view stays where it is.
                    self.cur = (0, col);
                    self.anchor = (MAX_ROWS - 1, col);
                }
                return SheetAction::Redraw;
            }
            if x < g.x + RW && y >= g.y + HH {
                let rows = self.rows_in(g);
                if let Some(&(row, _, h)) = rows.iter().find(|(_, ry, h)| (y - (ry + h)).abs() <= 3) {
                    let double = matches!(self.last_edge, Some((false, rr, t)) if rr == row && crate::clicks::double(t, now));
                    self.last_edge = Some((false, row, now));
                    if double {
                        // Back to fitting what's in it.
                        self.snapshot();
                        let s = self.sheet;
                        self.wb.sheets[s].heights.remove(&row);
                    } else {
                        self.before_drag = Some((self.wb.sheets.clone(), self.sheet));
                        self.drag = Some(Drag::Row(row, y, h));
                    }
                    return SheetAction::Redraw;
                }
                if let Some(&(row, _, _)) = rows.iter().find(|(_, ry, h)| y >= *ry && y < ry + h) {
                    self.cur = (row, 0);
                    self.anchor = (row, MAX_COLS - 1);
                }
                return SheetAction::Redraw;
            }
            if let Some(cell) = self.cell_at(g, x, y) {
                let double = matches!(self.last_click, Some((c, t)) if c == cell && crate::clicks::double(t, now));
                self.last_click = Some((cell, now));
                self.cur = cell;
                if !self.shift {
                    self.anchor = cell;
                }
                self.note = None;
                self.drag = Some(Drag::Select);
                if double {
                    let t = self.wb.edit_text(self.sheet, cell.0, cell.1);
                    self.start_edit(&t);
                    self.drag = None;
                }
                return SheetAction::Redraw;
            }
        }
        SheetAction::None
    }

    /// A column as wide as the widest thing in it (a double click on its edge).
    fn fit_column(&mut self, col: u32) {
        let s = self.sheet;
        let keys: Vec<u32> = self.sh().cells.keys().filter(|k| k.1 == col).map(|k| k.0).take(20_000).collect();
        let widest = keys.iter().map(|&row| width_of(&self.wb.display(s, row, col), &self.sh().style(row, col))).max();
        let Some(px) = widest else { return };
        self.snapshot();
        self.wb.sheets[s].widths.insert(col, px_to_width(px + 14).max(1.0));
    }

    pub fn on_drag(&mut self, x: i32, y: i32, r: Rect) -> bool {
        let Some(d) = self.drag else { return false };
        let g = self.grid(r);
        match d {
            Drag::Col(col, x0, w0) => {
                let w = (w0 + x - x0).max(12);
                self.drag_changes();
                let s = self.sheet;
                self.wb.sheets[s].widths.insert(col, px_to_width(w));
                return true;
            }
            Drag::Row(row, y0, h0) => {
                let h = (h0 + y - y0).max(8);
                self.drag_changes();
                let s = self.sheet;
                self.wb.sheets[s].heights.insert(row, libm::roundf((h as f32 / PX_PER_PT) * 4.0) / 4.0);
                return true;
            }
            _ => {}
        }
        // Past the edges: scroll.
        let x = x.clamp(g.x + RW, g.x + g.w - 1);
        if y > g.y + g.h - 4 {
            self.top = (self.top + 1).min(MAX_ROWS - 1);
        } else if y < g.y + HH && self.top > self.sh().freeze.0 {
            self.top -= 1;
        }
        let y = y.clamp(g.y + HH, g.y + g.h - 1);
        let Some(cell) = self.cell_at(g, x, y) else { return false };
        match d {
            Drag::Select => {
                if cell != self.cur {
                    self.cur = cell;
                    return true;
                }
            }
            Drag::Fill(to) => {
                if cell != to {
                    self.drag = Some(Drag::Fill(cell));
                    return true;
                }
            }
            Drag::ChartMove(i, dr, dc) => {
                let s = self.sheet;
                let Some(ch) = self.wb.sheets[s].charts.get(i) else { return false };
                let (h, w) = (ch.to.0 - ch.from.0, ch.to.1 - ch.from.1);
                let nr = (cell.0 as i64 - dr).clamp(0, (MAX_ROWS - 1 - h) as i64) as u32;
                let nc = (cell.1 as i64 - dc).clamp(0, (MAX_COLS - 1 - w) as i64) as u32;
                if (nr, nc) != ch.from {
                    self.drag_changes();
                    let ch = &mut self.wb.sheets[s].charts[i];
                    ch.from = (nr, nc);
                    ch.to = (nr + h, nc + w);
                    return true;
                }
            }
            Drag::ChartSize(i) => {
                let s = self.sheet;
                let Some(ch) = self.wb.sheets[s].charts.get(i) else { return false };
                let to = ((cell.0 + 1).max(ch.from.0 + 3), (cell.1 + 1).max(ch.from.1 + 2));
                if to != ch.to {
                    self.drag_changes();
                    self.wb.sheets[s].charts[i].to = to;
                    return true;
                }
            }
            _ => {}
        }
        false
    }

    pub fn on_release(&mut self) -> bool {
        let d = self.drag.take();
        match d {
            Some(Drag::Fill(to)) => {
                if let Some((way, n)) = self.fill_target(to) {
                    let (r0, c0, r1, c1) = self.sel();
                    if n as u64 * ((r1 - r0 + 1) as u64).max((c1 - c0 + 1) as u64) > 200_000 {
                        self.note = Some(String::from("That's too many cells to fill at once"));
                        return true;
                    }
                    self.snapshot();
                    self.wb.fill(self.sheet, (r0, c0, r1, c1), way, n);
                    self.dirty = true;
                    // The selection grows to take in what was filled.
                    let (a, b, c, dd) = self.fill_block(way, n);
                    let (nr0, nc0, nr1, nc1) = (r0.min(a), c0.min(b), r1.max(c), c1.max(dd));
                    self.anchor = (nr0, nc0);
                    self.cur = (nr1, nc1);
                    self.note = Some(format!("Filled {} more {}", n, if matches!(way, Way::Down | Way::Up) { if n == 1 { "row" } else { "rows" } } else if n == 1 { "column" } else { "columns" }));
                }
                true
            }
            Some(Drag::ChartMove(..)) | Some(Drag::ChartSize(..)) | Some(Drag::Col(..)) | Some(Drag::Row(..)) => {
                self.before_drag = None;
                true
            }
            _ => false,
        }
    }

    pub fn on_wheel(&mut self, delta: i8) -> bool {
        if let Some(fl) = &mut self.fn_list {
            let n = Self::fn_names(fl.kind).len();
            fl.scroll = (fl.scroll as i64 + delta as i64 * 3).clamp(0, n.saturating_sub(1) as i64) as usize;
            return true;
        }
        let old = self.top;
        let fr = self.sh().freeze.0;
        self.top = (self.top as i64 + delta as i64 * 3).clamp(fr as i64, MAX_ROWS as i64 - 1) as u32;
        old != self.top
    }

    fn switch_sheet(&mut self, i: usize) {
        if i != self.sheet {
            self.sheet = i;
            self.cur = (0, 0);
            self.anchor = (0, 0);
            self.top = 0;
            self.left = 0;
            self.note = None;
            self.chart_sel = None;
        }
    }

    fn finish_rename(&mut self) {
        let Some(rn) = self.rename.take() else { return };
        let name = String::from(rn.field.text.trim());
        if let Some(i) = rn.chart {
            self.snapshot();
            let s = self.sheet;
            if let Some(ch) = self.wb.sheets[s].charts.get_mut(i) {
                ch.title = name;
            }
            return;
        }
        if name.is_empty() || name == self.wb.sheets[self.sheet].name {
            return;
        }
        if self.wb.sheets.iter().enumerate().any(|(i, s)| i != self.sheet && s.name.eq_ignore_ascii_case(&name)) {
            self.note = Some(String::from("Another sheet already has that name"));
            return;
        }
        self.snapshot();
        self.wb.sheets[self.sheet].name = name;
        self.changed();
    }

    /// None = not handled here (never: the editor takes every key while it's open).
    pub fn on_key(&mut self, sc: u8, r: Rect) -> SheetAction {
        match sc {
            0x2A | 0x36 => self.shift = true,
            0xAA | 0xB6 => self.shift = false,
            0x1D => self.ctrl = true,
            0x9D => self.ctrl = false,
            _ => {}
        }
        if let Some(rn) = &mut self.rename {
            if self.ctrl && sc & 0x80 == 0 && sc != 0x1D {
                return SheetAction::None;
            }
            return match rn.field.on_key(sc) {
                TextEvent::Submit => {
                    self.finish_rename();
                    SheetAction::Redraw
                }
                TextEvent::Cancel => {
                    self.rename = None;
                    SheetAction::Redraw
                }
                TextEvent::Changed => SheetAction::Redraw,
                TextEvent::None => SheetAction::None,
            };
        }
        if let Some(fl) = &mut self.fn_list {
            if sc & 0x80 != 0 {
                return SheetAction::None;
            }
            let n = Self::fn_names(fl.kind).len();
            match sc {
                0x01 => self.fn_list = None,
                0x1C => self.put_function(),
                0x48 => fl.pick = fl.pick.saturating_sub(1),
                0x50 => fl.pick = (fl.pick + 1).min(n.saturating_sub(1)),
                0x4B | 0x4D => {
                    let k = if sc == 0x4B { fl.kind.saturating_sub(1) } else { (fl.kind + 1).min(fnhelp::KINDS.len() - 1) };
                    *fl = FnList { kind: k, pick: 0, scroll: 0 };
                }
                _ => return SheetAction::None,
            }
            if let Some(fl) = &mut self.fn_list {
                // Keep the picked one in view (about ten lines show).
                if fl.pick < fl.scroll {
                    fl.scroll = fl.pick;
                } else if fl.pick >= fl.scroll + 9 {
                    fl.scroll = fl.pick - 8;
                }
            }
            return SheetAction::Redraw;
        }
        if let (Some(g), false) = (&mut self.goal, self.ctrl) {
            // Typing goes to Goal Seek while it's open: Tab to the other box, Enter solves,
            // Esc closes.
            if sc == 0x0F {
                g.on_changing = !g.on_changing;
                return SheetAction::Redraw;
            }
            let field = if g.on_changing { &mut g.changing } else { &mut g.want };
            match field.on_key(sc) {
                TextEvent::Submit => self.solve_goal(),
                TextEvent::Cancel => self.goal = None,
                TextEvent::Changed => g.msg = None,
                TextEvent::None => return SheetAction::None,
            }
            return SheetAction::Redraw;
        }
        if let (Some(f), false) = (&mut self.find, self.ctrl) {
            // Typing goes to the Find box while it's open: Enter for the next one, Esc to
            // put it away.
            match f.on_key(sc) {
                TextEvent::Submit => self.find_next(r),
                TextEvent::Cancel => self.find = None,
                TextEvent::Changed => {}
                TextEvent::None => return SheetAction::None,
            }
            return SheetAction::Redraw;
        }
        if sc & 0x80 != 0 || matches!(sc, 0x2A | 0x36 | 0x1D) {
            if let Some(f) = &mut self.edit {
                f.on_key(sc); // keep its shift state in step
            }
            return SheetAction::None;
        }
        if self.menu.is_some() && sc == 0x01 {
            self.menu = None;
            return SheetAction::Redraw;
        }
        // A chart picked: Delete removes it, Esc lets it go, the arrows move it.
        if let (Some(i), None, false) = (self.chart_sel, &self.edit, self.ctrl) {
            match sc {
                0x53 | 0x0E => return self.tool(Tool::ChartDelete, r),
                0x01 => {
                    self.chart_sel = None;
                    return SheetAction::Redraw;
                }
                0x48 | 0x50 | 0x4B | 0x4D => {
                    let (dr, dc): (i64, i64) = match sc {
                        0x48 => (-1, 0),
                        0x50 => (1, 0),
                        0x4B => (0, -1),
                        _ => (0, 1),
                    };
                    self.snapshot();
                    let s = self.sheet;
                    if let Some(ch) = self.wb.sheets[s].charts.get_mut(i) {
                        if (ch.from.0 as i64 + dr) >= 0 && (ch.from.1 as i64 + dc) >= 0 {
                            ch.from = ((ch.from.0 as i64 + dr) as u32, (ch.from.1 as i64 + dc) as u32);
                            ch.to = ((ch.to.0 as i64 + dr) as u32, (ch.to.1 as i64 + dc) as u32);
                        }
                    }
                    return SheetAction::Redraw;
                }
                _ => {}
            }
        }
        if self.ctrl {
            self.commit();
            return match sc {
                0x1F => SheetAction::Save,  // S
                0x19 => SheetAction::Print, // P
                0x30 => self.tool(Tool::Bold, r),
                0x17 => self.tool(Tool::Italic, r),    // I
                0x16 => self.tool(Tool::Underline, r), // U
                0x06 => self.tool(Tool::Strike, r),    // 5
                0x2C => {
                    self.do_undo(); // Z
                    SheetAction::Redraw
                }
                0x15 => {
                    self.do_redo(); // Y
                    SheetAction::Redraw
                }
                0x2E => {
                    self.copy(); // C
                    SheetAction::Redraw
                }
                0x2D => {
                    self.copy(); // X
                    self.clear_sel();
                    SheetAction::Redraw
                }
                0x2F => {
                    self.paste(); // V
                    self.ensure_visible(r);
                    SheetAction::Redraw
                }
                0x20 => {
                    self.copy_through(true); // D
                    SheetAction::Redraw
                }
                0x13 => {
                    self.copy_through(false); // R
                    SheetAction::Redraw
                }
                0x27 => self.tool(Tool::Today, r), // ;
                0x21 => self.tool(Tool::Find, r),  // F
                0x1E => {
                    let (ur, uc) = self.used(); // A: everything in use
                    self.anchor = (0, 0);
                    self.cur = (ur, uc);
                    SheetAction::Redraw
                }
                0x47 => {
                    self.cur = (0, 0); // Home
                    self.anchor = self.cur;
                    self.ensure_visible(r);
                    SheetAction::Redraw
                }
                _ => SheetAction::None,
            };
        }
        if self.edit.as_ref().is_some_and(|f| f.menu_open()) {
            self.edit.as_mut().unwrap().on_key(sc);
            return SheetAction::Redraw;
        }
        if self.edit.is_some() {
            // Functions offered: the arrows pick one, Tab (or Enter) takes it.
            let (offers, _) = self.help_now();
            if !offers.is_empty() {
                match sc {
                    0x48 => {
                        self.suggest = self.suggest.min(offers.len() - 1).saturating_sub(1);
                        return SheetAction::Redraw;
                    }
                    0x50 => {
                        self.suggest = (self.suggest + 1).min(offers.len() - 1);
                        return SheetAction::Redraw;
                    }
                    0x0F | 0x1C => {
                        self.take_offer();
                        return SheetAction::Redraw;
                    }
                    _ => {}
                }
            }
            match sc {
                0x1C | 0x0F | 0x48 | 0x50 | 0x4B | 0x4D => {
                    self.commit();
                    let (dr, dc) = match sc {
                        0x1C | 0x50 => (1, 0),
                        0x48 => (-1, 0),
                        0x0F | 0x4D => (0, 1),
                        _ => (0, -1),
                    };
                    let (dr, dc) = if self.shift && sc == 0x1C { (-1, 0) } else if self.shift && sc == 0x0F { (0, -1) } else { (dr, dc) };
                    self.move_by(dr, dc, false, r);
                }
                0x01 => self.edit = None,
                _ => {
                    self.edit.as_mut().unwrap().on_key(sc);
                    self.suggest = 0;
                }
            }
            return SheetAction::Redraw;
        }
        let ext = self.shift;
        match sc {
            0x01 => return SheetAction::Close,
            0x48 => self.move_by(-1, 0, ext, r),
            0x50 => self.move_by(1, 0, ext, r),
            0x4B => self.move_by(0, -1, ext, r),
            0x4D => self.move_by(0, 1, ext, r),
            0x49 => self.move_by(-20, 0, ext, r),
            0x51 => self.move_by(20, 0, ext, r),
            0x47 => {
                self.cur.1 = 0;
                if !ext {
                    self.anchor = self.cur;
                }
                self.ensure_visible(r);
            }
            0x1C => self.move_by(if self.shift { -1 } else { 1 }, 0, false, r),
            0x0F => self.move_by(0, if self.shift { -1 } else { 1 }, false, r),
            0x3C => {
                let t = self.wb.edit_text(self.sheet, self.cur.0, self.cur.1);
                self.start_edit(&t); // F2
            }
            0x53 => self.clear_sel(), // Delete
            0x0E => {
                self.anchor = self.cur;
                self.start_edit(""); // Backspace: clear and type
            }
            _ => {
                // Typing starts editing with that character.
                let mut f = TextField::any("", 2000, self.shift);
                if matches!(f.on_key(sc), TextEvent::Changed) {
                    self.anchor = self.cur;
                    self.edit = Some(f);
                    self.suggest = 0;
                } else {
                    return SheetAction::None;
                }
            }
        }
        SheetAction::Redraw
    }

    /// Finish typing in the current cell (before saving or printing).
    pub fn finish_edit(&mut self) {
        self.commit();
        self.menu = None;
    }
}

/// Whether the newest chart's bottom is below the grid.
fn ch_bottom_hidden(ed: &SheetEditor, r: Rect) -> bool {
    let g = ed.grid(r);
    ed.sh().charts.last().is_some_and(|c| ed.row_y(g, c.to.0) > g.y + g.h)
}

/// Whether the name being typed at the end of a formula is exactly `name`.
fn typing_is(formula: &str, name: &str) -> bool {
    let (typing, _) = fnhelp::context(formula, formula.chars().count());
    typing.is_some_and(|t| t.eq_ignore_ascii_case(name))
}

fn intersect(a: Rect, b: Rect) -> Rect {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.w).min(b.x + b.w);
    let y1 = (a.y + a.h).min(b.y + b.h);
    Rect::new(x0, y0, (x1 - x0).max(0), (y1 - y0).max(0))
}

/// Pages of a sheet for printing, drawn at 100 pixels per inch: the used area (and its
/// charts) split into page-sized pieces (down, then across), grid lines light, the column
/// letters and row numbers left out, like Excel's default.
pub fn render_pages(wb: &Workbook, s: usize, page_w: i32, page_h: i32) -> Vec<Canvas> {
    let sh = &wb.sheets[s];
    let cells_end = sh.extent();
    let charts_end = sh.charts.iter().map(|c| (c.to.0.saturating_sub(1), c.to.1.saturating_sub(1))).reduce(|a, b| (a.0.max(b.0), a.1.max(b.1)));
    let (last_r, last_c) = match (cells_end, charts_end) {
        (Some(a), Some(b)) => (a.0.max(b.0), a.1.max(b.1)),
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => return Vec::new(),
    };
    let margin = 50;
    let (aw, ah) = (page_w - 2 * margin, page_h - 2 * margin);
    // Column groups that fit across a page, and row groups that fit down one.
    // A page break doesn't go through a chart that would fit on a page: it moves to before
    // the chart.
    let spans_c: Vec<(u32, u32)> = sh.charts.iter().filter(|ch| (ch.from.1..ch.to.1).map(|c| col_px(sh, c)).sum::<i32>() <= aw).map(|ch| (ch.from.1, ch.to.1)).collect();
    let spans_r: Vec<(u32, u32)> = sh.charts.iter().filter(|ch| (ch.from.0..ch.to.0).map(|r| row_px(sh, r)).sum::<i32>() <= ah).map(|ch| (ch.from.0, ch.to.0)).collect();
    let cut = |last: u32, room: i32, size: &dyn Fn(u32) -> i32, spans: &[(u32, u32)]| -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        let (mut start, mut used) = (0u32, 0i32);
        let mut k = 0u32;
        while k <= last {
            let px = size(k);
            if used + px > room && k > start {
                // Inside a chart that began after this page's start: break before it.
                let brk = spans.iter().filter(|(a, b)| *a > start && *a < k && k < *b).map(|(a, _)| *a).min().unwrap_or(k);
                out.push((start, brk - 1));
                start = brk;
                k = brk;
                used = 0;
                continue;
            }
            used += px;
            k += 1;
        }
        out.push((start, last));
        out
    };
    let groups = cut(last_c, aw, &|c| col_px(sh, c), &spans_c);
    let bands = cut(last_r, ah, &|r| row_px(sh, r), &spans_r);
    let mut pages = Vec::new();
    for &(c0, c1) in &groups {
        for &(r0, r1) in &bands {
            let mut canvas = Canvas::new(page_w as usize, page_h as usize);
            canvas.fill_rect(0, 0, page_w, page_h, rgb(255, 255, 255));
            let page = Rect::new(0, 0, page_w, page_h);
            let col_x = |c: u32| -> i32 { margin + if c >= c0 { (c0..c).map(|k| col_px(sh, k)).sum::<i32>() } else { -(c..c0).map(|k| col_px(sh, k)).sum::<i32>() } };
            let row_y = |r: u32| -> i32 { margin + if r >= r0 { (r0..r).map(|k| row_px(sh, k)).sum::<i32>() } else { -(r..r0).map(|k| row_px(sh, k)).sum::<i32>() } };
            let mut borders = Vec::new();
            for r in r0..=r1 {
                let (y, rh) = (row_y(r), row_px(sh, r));
                for c in c0..=c1 {
                    let (x, cw) = (col_x(c), col_px(sh, c));
                    let st = sh.style(r, c);
                    if let Some(f) = st.fill {
                        canvas.fill_rect(x, y, cw, rh, f);
                    }
                    canvas.outline_rect(x, y, cw + 1, rh + 1, rgb(225, 225, 225));
                    if st.border != 0 {
                        borders.push((x + 1, y + 1, cw, rh, st.border));
                    }
                    let text = wb.display(s, r, c);
                    if text.is_empty() {
                        continue;
                    }
                    let value = wb.value(s, r, c);
                    let st = Style { color: Some(st.color.unwrap_or(0)), ..st };
                    paint_text(&mut canvas, x, y, cw, rh, cw, &text, &st, align_of(&st, &value), page);
                }
            }
            for (x, y, w, h, b) in borders {
                paint_borders(&mut canvas, x, y, w, h, b, 0);
            }
            // Charts on this page (those reaching into it).
            for ch in &sh.charts {
                if ch.to.0 <= r0 || ch.from.0 > r1 || ch.to.1 <= c0 || ch.from.1 > c1 {
                    continue;
                }
                let (x0, y0) = (col_x(ch.from.1), row_y(ch.from.0));
                let (x1, y1) = (col_x(ch.to.1), row_y(ch.to.0));
                canvas.set_clip(Rect::new(margin, margin, aw, ah));
                crate::chartdraw::draw(&mut canvas, Rect::new(x0, y0, x1 - x0, y1 - y0), ch, &ch.data(wb, s), false);
                canvas.reset_clip();
            }
            pages.push(canvas);
        }
    }
    pages
}
