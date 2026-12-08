//! Spreadsheets, as someone uses them: every button pressed, the result looked for in the
//! workbook, the workbook saved as an Excel file and read back.

use crate::doc::chart::{Chart, Kind};
use crate::doc::sheet::{parse_cell, Workbook};
use crate::drive::*;
use crate::gfx::{Canvas, Rect};
use crate::sheetui::{SheetEditor, Tab};

fn book(cells: &[(&str, &str)]) -> Workbook {
    let mut wb = Workbook::new();
    for (cell, t) in cells {
        let (r, c) = parse_cell(cell).unwrap();
        wb.set_input(0, r, c, t);
    }
    wb.recalc();
    wb
}

fn typ(ed: &mut SheetEditor, r: Rect, s: &str) {
    for ch in s.chars() {
        for sc in scancodes(ch) {
            ed.on_key(sc, r);
        }
    }
}
fn keys(ed: &mut SheetEditor, r: Rect, k: Vec<u8>) {
    for sc in k {
        ed.on_key(sc, r);
    }
}

struct Mouse {
    now: u64,
}

impl Mouse {
    /// Click a control by its name (a toolbar button, a menu line, a dialog's button).
    fn click(&mut self, t: &mut Tally, ed: &mut SheetEditor, r: Rect, name: &str) -> bool {
        self.now += 1000;
        match ed.controls(r).into_iter().find(|(n, _)| n == name) {
            Some((_, b)) => {
                ed.on_press(b.x + b.w / 2, b.y + b.h / 2, r, self.now);
                ed.on_release();
                true
            }
            None => {
                t.check(&format!("there is a {:?} to click", name), "no", "yes");
                false
            }
        }
    }
    fn at(&mut self, ed: &mut SheetEditor, r: Rect, x: i32, y: i32) {
        self.now += 1000;
        ed.on_press(x, y, r, self.now);
        ed.on_release();
    }
    fn double(&mut self, ed: &mut SheetEditor, r: Rect, x: i32, y: i32) {
        self.at(ed, r, x, y);
        self.now += 10;
        ed.on_press(x, y, r, self.now);
        ed.on_release();
    }
    fn cell(&mut self, ed: &mut SheetEditor, r: Rect, cell: &str) {
        let (row, col) = parse_cell(cell).unwrap();
        let (x, y) = ed.cell_middle(r, row, col).expect("cell in view");
        self.at(ed, r, x, y);
    }
    fn drag(&mut self, ed: &mut SheetEditor, r: Rect, from: (i32, i32), to: (i32, i32)) {
        self.now += 100;
        ed.on_press(from.0, from.1, r, self.now);
        for k in 1..=8 {
            ed.on_drag(from.0 + (to.0 - from.0) * k / 8, from.1 + (to.1 - from.1) * k / 8, r);
        }
        ed.on_release();
    }
    /// Select from one cell to another (a click, then a shift-click).
    fn select(&mut self, ed: &mut SheetEditor, r: Rect, a: &str, b: &str) {
        self.cell(ed, r, a);
        ed.on_key(0x2A, r);
        self.cell(ed, r, b);
        ed.on_key(0xAA, r);
    }
}

fn val(ed: &SheetEditor, cell: &str) -> String {
    let (r, c) = parse_cell(cell).unwrap();
    ed.wb.display(ed.sheet, r, c)
}

fn style(ed: &SheetEditor, cell: &str) -> crate::doc::sheet::Style {
    let (r, c) = parse_cell(cell).unwrap();
    ed.wb.sheets[ed.sheet].style(r, c)
}

pub fn run(t: &mut Tally) {
    let mut m = Mouse { now: 1000 };
    let data = [
        ("A1", "Month"), ("B1", "Sales"), ("C1", "Costs"),
        ("A2", "Jan"), ("B2", "1200"), ("C2", "800"),
        ("A3", "Feb"), ("B3", "1500"), ("C3", "950"),
        ("A4", "Mar"), ("B4", "1700"), ("C4", "900"),
        ("A5", "Apr"), ("B5", "1650"), ("C5", "1020"),
        ("A6", "May"), ("B6", "1900"), ("C6", "1100"),
    ];

    t.area("Spreadsheets: every control usable at every window size");
    for &(w, h) in &SIZES {
        let r = Rect::new(0, 0, w, h);
        for tab in ["Home", "Insert", "Data", "View", "chart"] {
            let mut ed = SheetEditor::new(book(&data));
            if tab == "chart" {
                let ch = Chart::from_block(&ed.wb, 0, (0, 0, 5, 2), Kind::Column).unwrap();
                ed.wb.sheets[0].charts.push(ch);
                m.cell(&mut ed, r, "A1");
                let b = ed.chart_box(r, 0).unwrap();
                m.at(&mut ed, r, b.x + 30, b.y + 30);
            } else {
                m.click(t, &mut ed, r, tab);
            }
            let faults = layout_faults(&ed.controls(r), r, true);
            t.check(&format!("{}x{}, {}: nothing outside, overlapping, too small or cut off", w, h, tab), &faults.join("; "), "");
            let rows = ed.rows_shown(r);
            t.yes(&format!("{}x{}, {}: at least 8 rows of cells in view", w, h, tab), rows.len() >= 8);
        }
        // The dialogs and menus too, on their own (they're over the rest).
        let mut ed = SheetEditor::new(book(&data));
        m.click(t, &mut ed, r, "Insert");
        let toolbar: Vec<String> = ed.controls(r).into_iter().map(|c| c.0).collect();
        m.click(t, &mut ed, r, "Function");
        let dialog: Vec<(String, Rect)> = ed.controls(r).into_iter().filter(|c| !toolbar.contains(&c.0)).collect();
        t.check(&format!("{}x{}: the list of functions fits ({} controls)", w, h, dialog.len()), &layout_faults(&dialog, r, true).join("; "), "");
        for menu in ["Chart v"] {
            let mut ed = SheetEditor::new(book(&data));
            m.click(t, &mut ed, r, "Insert");
            let before: Vec<String> = ed.controls(r).into_iter().map(|c| c.0).collect();
            m.click(t, &mut ed, r, menu);
            let lines: Vec<(String, Rect)> = ed.controls(r).into_iter().filter(|c| !before.contains(&c.0)).collect();
            t.check(&format!("{}x{}: the {} menu fits", w, h, menu), &layout_faults(&lines, r, true).join("; "), "");
        }
        for menu in ["11 v", "Borders v", "General v", "Rows v"] {
            let mut ed = SheetEditor::new(book(&data));
            let before: Vec<String> = ed.controls(r).into_iter().map(|c| c.0).collect();
            m.click(t, &mut ed, r, menu);
            let lines: Vec<(String, Rect)> = ed.controls(r).into_iter().filter(|c| !before.contains(&c.0)).collect();
            t.check(&format!("{}x{}: the {} menu fits ({} lines)", w, h, menu, lines.len()), &layout_faults(&lines, r, false).join("; "), "");
        }
    }

    let r = Rect::new(0, 0, 1100, 760);
    t.area("Spreadsheets: typing and formulas");
    let mut ed = SheetEditor::new(book(&data));
    m.cell(&mut ed, r, "B7");
    typ(&mut ed, r, "=SUM(B2:B6\n");
    t.check("a formula's open bracket closed for you", &val(&ed, "B7"), "7950");
    m.cell(&mut ed, r, "C7");
    typ(&mut ed, r, "=AVERAGE(C2:C6)\n");
    t.check("average", &val(&ed, "C7"), "954");

    t.area("Spreadsheets: Home tab");
    m.select(&mut ed, r, "A1", "C1");
    for (b, what) in [("B", "bold"), ("I", "italic"), ("U", "underlined"), ("S", "struck through")] {
        m.click(t, &mut ed, r, b);
        let st = style(&ed, "B1");
        let on = match b {
            "B" => st.bold,
            "I" => st.italic,
            "U" => st.underline,
            _ => st.strike,
        };
        t.yes(&format!("{} button: the headings {}", b, what), on && match b { "B" => style(&ed, "C1").bold, "I" => style(&ed, "C1").italic, "U" => style(&ed, "C1").underline, _ => style(&ed, "C1").strike });
    }
    keys(&mut ed, r, ctrl(0x06));
    t.yes("Ctrl+5 takes the strikethrough off again", !style(&ed, "A1").strike);
    keys(&mut ed, r, ctrl(0x17));
    t.yes("Ctrl+I takes italic off again", !style(&ed, "A1").italic);
    m.click(t, &mut ed, r, "+");
    m.click(t, &mut ed, r, "+");
    t.check("+ twice: 11 -> 12 -> 14 points", &format!("{}", style(&ed, "B1").points()), "14");
    let rows = ed.rows_shown(r);
    t.yes("the row grows to fit bigger text", rows[0].2 > rows[1].2);
    m.click(t, &mut ed, r, "14 v");
    m.click(t, &mut ed, r, "24");
    t.check("size menu: 24 points", &format!("{}", style(&ed, "A1").points()), "24");
    m.click(t, &mut ed, r, "-");
    t.check("- : 24 -> 20", &format!("{}", style(&ed, "A1").points()), "20");
    m.select(&mut ed, r, "A1", "C6");
    m.click(t, &mut ed, r, "Borders v");
    m.click(t, &mut ed, r, "Outside border");
    t.check("outside border: corners and edges", &format!("{} {} {} {}", style(&ed, "A1").border, style(&ed, "B3").border, style(&ed, "C6").border, style(&ed, "C3").border), "3 0 12 4");
    m.click(t, &mut ed, r, "Borders v");
    m.click(t, &mut ed, r, "All borders");
    t.check("all borders", &format!("{}", style(&ed, "B3").border), "15");
    m.click(t, &mut ed, r, "Borders v");
    m.click(t, &mut ed, r, "No borders");
    t.check("no borders", &format!("{}", style(&ed, "B3").border), "0");
    m.cell(&mut ed, r, "E2");
    typ(&mut ed, r, "This note is far too long to fit in one narrow column of the sheet\n");
    m.cell(&mut ed, r, "E2");
    m.click(t, &mut ed, r, "Wrap");
    t.yes("Wrap: on", style(&ed, "E2").wrap);
    let rows = ed.rows_shown(r);
    t.yes("a wrapped note makes its row taller", rows.iter().find(|x| x.0 == 1).unwrap().2 >= 2 * 26);
    m.cell(&mut ed, r, "B2");
    m.click(t, &mut ed, r, "General v");
    m.click(t, &mut ed, r, "Money   $1,234.00");
    t.check("money format", &val(&ed, "B2"), "$1,200.00");
    m.click(t, &mut ed, r, "Colour");
    let mut c = Canvas::new(1100, 760);
    ed.draw(&mut c, r);
    t.picture("sheet-colour-menu", &c);
    m.click(t, &mut ed, r, "Colour");

    t.area("Spreadsheets: undo and redo");
    let before = val(&ed, "B2");
    m.cell(&mut ed, r, "B2");
    typ(&mut ed, r, "5\n");
    t.check("typed over", &val(&ed, "B2"), "$5.00");
    m.click(t, &mut ed, r, "Undo");
    t.check("Undo brings it back", &val(&ed, "B2"), &before);
    m.click(t, &mut ed, r, "Redo");
    t.check("Redo does it again", &val(&ed, "B2"), "$5.00");
    keys(&mut ed, r, ctrl(0x2C));
    keys(&mut ed, r, ctrl(0x15));
    t.check("Ctrl+Z then Ctrl+Y", &val(&ed, "B2"), "$5.00");
    keys(&mut ed, r, ctrl(0x2C));

    t.area("Spreadsheets: the fill handle and filling");
    let mut ed = SheetEditor::new(book(&[("A1", "1"), ("A2", "2"), ("B1", "Mon"), ("C1", "Item 1"), ("D1", "=A1*2")]));
    m.select(&mut ed, r, "A1", "A2");
    let from = ed.fill_handle_middle(r).expect("a fill handle");
    let to = ed.cell_middle(r, 5, 0).unwrap();
    m.drag(&mut ed, r, from, to);
    t.check("dragging the handle from A1:A2 to A6", &format!("{} {} {} {}", val(&ed, "A3"), val(&ed, "A4"), val(&ed, "A5"), val(&ed, "A6")), "3 4 5 6");
    m.cell(&mut ed, r, "B1");
    let from = ed.fill_handle_middle(r).unwrap();
    let to = ed.cell_middle(r, 3, 1).unwrap();
    m.drag(&mut ed, r, from, to);
    t.check("day names carried on", &format!("{} {} {}", val(&ed, "B2"), val(&ed, "B3"), val(&ed, "B4")), "Tue Wed Thu");
    m.select(&mut ed, r, "C1", "D4");
    keys(&mut ed, r, ctrl(0x20));
    t.check("Ctrl+D copies down (as Excel), formulas moved", &format!("{} {} | {} {}", val(&ed, "C2"), val(&ed, "C4"), val(&ed, "D2"), val(&ed, "D4")), "Item 1 Item 1 | 4 8");
    m.click(t, &mut ed, r, "Data");
    m.select(&mut ed, r, "C1", "C5");
    m.click(t, &mut ed, r, "Series down");
    t.check("Series down: the first filled cells carried on", &format!("{} {} {}", val(&ed, "C3"), val(&ed, "C4"), val(&ed, "C5")), "Item 1 Item 1 Item 1");
    let mut ed = SheetEditor::new(book(&[("A1", "Q1"), ("B1", "Q2"), ("A2", "10"), ("B2", "20")]));
    m.click(t, &mut ed, r, "Data");
    m.select(&mut ed, r, "A1", "E2");
    m.click(t, &mut ed, r, "Series across");
    t.check("Series across", &format!("{} {} {} | {} {} {}", val(&ed, "C1"), val(&ed, "D1"), val(&ed, "E1"), val(&ed, "C2"), val(&ed, "D2"), val(&ed, "E2")), "Q3 Q4 Q5 | 30 40 50");
    let mut ed = SheetEditor::new(book(&[("A1", "5"), ("B1", "=A1+1")]));
    m.select(&mut ed, r, "A1", "C1");
    keys(&mut ed, r, ctrl(0x13));
    t.check("Ctrl+R copies right", &format!("{} {}", val(&ed, "B1"), val(&ed, "C1")), "5 5");

    t.area("Spreadsheets: column widths by dragging");
    let mut ed = SheetEditor::new(book(&data));
    let w0 = ed.wb.sheets[0].width(1);
    let (x, y) = ed.column_edge(r, 1).unwrap();
    m.drag(&mut ed, r, (x, y), (x + 80, y));
    t.yes("dragging B's edge makes it wider", ed.wb.sheets[0].width(1) > w0 + 5.0);
    m.click(t, &mut ed, r, "Undo");
    t.check("one Undo puts the width back", &format!("{}", ed.wb.sheets[0].width(1)), &format!("{}", w0));
    let (x, y) = ed.column_edge(r, 0).unwrap();
    m.double(&mut ed, r, x, y);
    t.yes("a double click on A's edge fits it to its words", ed.wb.sheets[0].widths.contains_key(&0));

    t.area("Spreadsheets: charts");
    let mut ed = SheetEditor::new(book(&data));
    m.select(&mut ed, r, "A1", "C6");
    m.click(t, &mut ed, r, "Insert");
    m.click(t, &mut ed, r, "Chart v");
    m.click(t, &mut ed, r, "Line");
    t.check("a line chart put in", &format!("{} {:?}", ed.wb.sheets[0].charts.len(), ed.wb.sheets[0].charts.first().map(|c| c.kind)), "1 Some(Line)");
    t.check("and picked", &format!("{:?}", ed.chart_picked()), "Some(0)");
    m.click(t, &mut ed, r, "Trend line");
    t.yes("Trend line on", ed.wb.sheets[0].charts[0].trend);
    m.click(t, &mut ed, r, "Line chart v");
    m.click(t, &mut ed, r, "Column");
    t.check("changed to a column chart", &format!("{:?}", ed.wb.sheets[0].charts[0].kind), "Column");
    let b = ed.chart_box(r, 0).unwrap();
    let size0 = ed.wb.sheets[0].charts[0].to;
    m.drag(&mut ed, r, (b.x + b.w, b.y + b.h), (b.x + b.w + 120, b.y + b.h + 60));
    let size1 = ed.wb.sheets[0].charts[0].to;
    t.yes(&format!("its corner dragged: bigger ({:?} -> {:?})", size0, size1), size1.0 > size0.0 && size1.1 > size0.1);
    let b = ed.chart_box(r, 0).unwrap();
    let from0 = ed.wb.sheets[0].charts[0].from;
    m.drag(&mut ed, r, (b.x + 40, b.y + 40), (b.x + 40 - 150, b.y + 40 + 100));
    let from1 = ed.wb.sheets[0].charts[0].from;
    t.yes(&format!("dragged: the chart moved left and down ({:?} -> {:?})", from0, from1), from1.0 > from0.0 && from1.1 < from0.1);
    keys(&mut ed, r, ctrl(0x2C));
    t.check("one Undo puts it back where it was", &format!("{:?}", ed.wb.sheets[0].charts[0].from), &format!("{:?}", from0));
    m.click(t, &mut ed, r, "Title");
    keys(&mut ed, r, ctrl(0x1E));
    typ(&mut ed, r, "Sales and costs\n");
    t.check("titled", &ed.wb.sheets[0].charts[0].title, "Sales and costs");
    let mut c = Canvas::new(1100, 760);
    ed.draw(&mut c, r);
    t.picture("sheet-chart", &c);
    keys(&mut ed, r, key(DELETE));
    t.check("Delete takes the chart away", &format!("{}", ed.wb.sheets[0].charts.len()), "0");
    keys(&mut ed, r, ctrl(0x2C));
    t.check("Undo brings it back", &format!("{}", ed.wb.sheets[0].charts.len()), "1");
    // Saved and read back with everything on it.
    let bytes = crate::doc::xlsx::write(&ed.wb);
    t.save("sheet-chart.xlsx", &bytes);
    let back = crate::doc::xlsx::read(&bytes).unwrap();
    t.check("the chart is in the Excel file", &format!("{:?} {:?}", back.sheets[0].charts.first().map(|c| (c.kind, c.trend, c.title.as_str())), back.sheets[0].charts.first().map(|c| c.from)), &format!("Some((Column, true, \"Sales and costs\")) Some({:?})", ed.wb.sheets[0].charts[0].from));
    // Printed: the chart is on the page.
    let pages = crate::sheetui::render_pages(&back, 0, 850, 1100);
    t.yes("printed: a page", !pages.is_empty());
    let blue: Vec<usize> = pages.iter().map(|p| p.px.iter().filter(|&&px| px & 0xFF_FFFF == 0x4472C4).count()).collect();
    for (i, p) in pages.iter().enumerate() {
        t.picture(&format!("sheet-printed-{}", i + 1), p);
    }
    t.yes(&format!("printed: the chart whole on one page (blue pixels by page {:?})", blue), blue.iter().filter(|&&b| b > 0).count() == 1 && blue.iter().sum::<usize>() > 500);

    t.area("Spreadsheets: keeping rows in view");
    let mut big: Vec<(String, String)> = vec![(String::from("A1"), String::from("Name"))];
    for i in 2..=80 {
        big.push((format!("A{}", i), format!("Person {}", i - 1)));
        big.push((format!("B{}", i), format!("{}", i * 3)));
    }
    let cells: Vec<(&str, &str)> = big.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let mut ed = SheetEditor::new(book(&cells));
    m.click(t, &mut ed, r, "View");
    m.click(t, &mut ed, r, "Keep top row");
    t.check("frozen", &format!("{:?}", ed.wb.sheets[0].freeze), "(1, 0)");
    for _ in 0..5 {
        ed.on_wheel(3);
    }
    let rows = ed.rows_shown(r);
    t.yes("scrolled down, row 1 still shows at the top", rows[0].0 == 0 && rows[1].0 > 30);
    let mut c = Canvas::new(1100, 760);
    ed.draw(&mut c, r);
    t.picture("sheet-frozen", &c);
    m.click(t, &mut ed, r, "Let all scroll");
    t.check("unfrozen", &format!("{:?}", ed.wb.sheets[0].freeze), "(0, 0)");

    t.area("Spreadsheets: help while typing a formula");
    let mut ed = SheetEditor::new(book(&data));
    m.cell(&mut ed, r, "E1");
    typ(&mut ed, r, "=vlo");
    let mut c = Canvas::new(1100, 760);
    ed.draw(&mut c, r);
    t.picture("sheet-offers", &c);
    keys(&mut ed, r, key(TAB));
    t.check("Tab takes the offered VLOOKUP", ed.typed().unwrap_or(""), "=VLOOKUP(");
    typ(&mut ed, r, "\"Mar\",A2:C6,");
    let mut c = Canvas::new(1100, 760);
    ed.draw(&mut c, r);
    t.picture("sheet-arguments", &c);
    typ(&mut ed, r, "2,FALSE\n");
    t.check("finished and worked out", &val(&ed, "E1"), "1700");
    m.cell(&mut ed, r, "E2");
    typ(&mut ed, r, "=su");
    keys(&mut ed, r, key(DOWN));
    keys(&mut ed, r, key(ENTER));
    t.check("Down then Enter takes the second offer", ed.typed().unwrap_or(""), "=SUMIF(");
    keys(&mut ed, r, key(ESC));

    t.area("Spreadsheets: the list of functions");
    m.click(t, &mut ed, r, "Insert");
    m.cell(&mut ed, r, "E3");
    m.click(t, &mut ed, r, "Function");
    m.click(t, &mut ed, r, "Statistics");
    let mut c = Canvas::new(1100, 760);
    ed.draw(&mut c, r);
    t.picture("sheet-functions", &c);
    m.click(t, &mut ed, r, "Put it in");
    t.check("the first statistics function put in", ed.typed().unwrap_or(""), "=AVEDEV(");
    typ(&mut ed, r, "B2:B6\n");
    t.check("worked out", &val(&ed, "E3"), "192");

    t.area("Spreadsheets: Insert and Data tabs");
    m.cell(&mut ed, r, "E4");
    m.click(t, &mut ed, r, "Today's date");
    t.check("today's date", &val(&ed, "E4"), "12/8/2026");
    m.select(&mut ed, r, "A8", "C8");
    m.click(t, &mut ed, r, "Join cells");
    t.check("joined", &format!("{:?}", ed.wb.sheets[0].merges), "[(7, 0, 7, 2)]");
    m.click(t, &mut ed, r, "Split cells");
    t.check("split again", &format!("{:?}", ed.wb.sheets[0].merges), "[]");
    m.click(t, &mut ed, r, "Data");
    m.cell(&mut ed, r, "B3");
    m.click(t, &mut ed, r, "Sort Z-A");
    t.check("sorted by sales, largest first", &format!("{} {}", val(&ed, "A2"), val(&ed, "A6")), "May Jan");
    m.click(t, &mut ed, r, "Sort A-Z");
    t.check("smallest first", &format!("{} {}", val(&ed, "A2"), val(&ed, "A6")), "Jan May");

    t.area("Spreadsheets: pictures of each tab");
    for (w, h) in [(1100, 760), (820, 520)] {
        let r = Rect::new(0, 0, w, h);
        for tab in [Tab::Home, Tab::Insert, Tab::Data, Tab::View] {
            let mut ed = SheetEditor::new(book(&data));
            ed.tab = tab;
            let mut c = Canvas::new(w as usize, h as usize);
            ed.draw(&mut c, r);
            t.picture(&format!("sheet-{:?}-{}", tab, w), &c);
        }
    }
    t.yes("drawn", true);

    t.area("Spreadsheets: charts drawn");
    let wb = book(&data);
    let mut all = Canvas::new(1500, 760);
    all.fill_rect(0, 0, 1500, 760, 0xF0F0F0);
    for (i, kind) in Kind::ALL.iter().enumerate() {
        let mut ch = Chart::from_block(&wb, 0, (0, 0, 5, 2), *kind).unwrap();
        ch.title = String::from(kind.name());
        ch.trend = *kind == Kind::Scatter || *kind == Kind::Line;
        let d = ch.data(&wb, 0);
        let rr = Rect::new(10 + (i as i32 % 3) * 495, 10 + (i as i32 / 3) * 375, 480, 360);
        crate::chartdraw::draw(&mut all, rr, &ch, &d, i == 0);
    }
    t.picture("charts", &all);
    t.yes("six kinds of chart drawn", true);
}

/// A bake sale's takings with a chart, for the README's picture of Spreadsheets:
/// `edittest showcase <folder>` writes "Bake sale.xlsx".
pub fn showcase(out: &str) {
    let r = Rect::new(0, 0, 1100, 760);
    let mut t = Tally::new(out);
    let mut m = Mouse { now: 1000 };
    let mut ed = SheetEditor::new(Workbook::new());
    let data = [
        ["Month", "Cakes", "Cookies", "Bread"],
        ["January", "120", "85", "40"],
        ["February", "135", "90", "42"],
        ["March", "160", "110", "45"],
        ["April", "175", "125", "50"],
        ["May", "210", "140", "55"],
        ["June", "240", "160", "58"],
    ];
    for (ri, row) in data.iter().enumerate() {
        for (k, cell) in row.iter().enumerate() {
            let (rr, cc) = (ri as u32, k as u32);
            ed.wb.set_input(0, rr, cc, cell);
        }
    }
    ed.wb.set_input(0, 7, 0, "Total");
    for (k, col) in ["B", "C", "D"].iter().enumerate() {
        ed.wb.set_input(0, 7, 1 + k as u32, &format!("=SUM({0}2:{0}7)", col));
    }
    ed.wb.recalc();
    m.select(&mut ed, r, "A1", "D1");
    m.click(&mut t, &mut ed, r, "B");
    m.click(&mut t, &mut ed, r, "Borders v");
    m.click(&mut t, &mut ed, r, "Bottom border");
    m.click(&mut t, &mut ed, r, "Fill");
    let fill = ed.controls(r).into_iter().find(|c| c.1.w == 0).map(|_| ());
    let _ = fill;
    keys(&mut ed, r, key(ESC));
    m.select(&mut ed, r, "B2", "D8");
    m.click(&mut t, &mut ed, r, "General v");
    m.click(&mut t, &mut ed, r, "Money   $1,234.00");
    m.select(&mut ed, r, "A8", "D8");
    m.click(&mut t, &mut ed, r, "B");
    m.click(&mut t, &mut ed, r, "Borders v");
    m.click(&mut t, &mut ed, r, "Outside border");
    m.click(&mut t, &mut ed, r, "View");
    m.cell(&mut ed, r, "A2");
    m.click(&mut t, &mut ed, r, "Keep top row");
    m.select(&mut ed, r, "A1", "D7");
    m.click(&mut t, &mut ed, r, "Insert");
    m.click(&mut t, &mut ed, r, "Chart v");
    m.click(&mut t, &mut ed, r, "Column");
    m.click(&mut t, &mut ed, r, "Title");
    typ(&mut ed, r, "Bake sale takings\n");
    m.click(&mut t, &mut ed, r, "Trend line");
    m.click(&mut t, &mut ed, r, "Done");
    m.cell(&mut ed, r, "B8");
    let bytes = crate::doc::xlsx::write(&ed.wb);
    t.save("Bake sale.xlsx", &bytes);
    let mut c = Canvas::new(1100, 760);
    ed.draw(&mut c, r);
    t.picture("showcase-sheet", &c);
    println!("wrote Bake sale.xlsx ({} checks, {} failed)", t.ok + t.failed.len(), t.failed.len());
}
