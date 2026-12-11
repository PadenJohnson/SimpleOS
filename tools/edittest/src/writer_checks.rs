//! Writer, as someone uses it: every tool used by clicking it, the result looked for in the
//! document, the document saved as a Word file and read back, and as a PDF read by Theos's
//! own PDF reader.

use crate::docshell::DocEditor;
use crate::drive::*;
use crate::gfx::{Canvas, Rect};
use crate::writer::doc::{Block, EQUATION, FIELD};
use crate::writer::{WTab, WriterEd};

fn typ(ed: &mut WriterEd, r: Rect, s: &str) {
    for ch in s.chars() {
        for sc in scancodes(ch) {
            ed.on_key(sc, r);
        }
    }
}
fn keys(ed: &mut WriterEd, r: Rect, k: Vec<u8>) {
    for sc in k {
        ed.on_key(sc, r);
    }
}

struct Mouse {
    now: u64,
}

impl Mouse {
    fn click(&mut self, t: &mut Tally, ed: &mut WriterEd, r: Rect, name: &str) -> bool {
        self.now += 1000;
        match ed.control_at(r, name) {
            Some((x, y)) => {
                ed.on_press(x, y, r, self.now);
                ed.on_release();
                true
            }
            None => {
                t.check(&format!("there is a {:?} to click", name), "no", "yes");
                false
            }
        }
    }
}

fn para_text(ed: &WriterEd, i: usize) -> String {
    ed.doc().paras[i].text.iter().collect()
}

pub fn run(t: &mut Tally) {
    let mut m = Mouse { now: 1000 };

    t.area("Writer: equations laid out");
    let samples = [
        "x = (-b +- sqrt(b^2 - 4ac))/(2a)",
        "sum_(i=1)^n i^2 = (n(n+1)(2n+1))/6",
        "int_0^1 x^2 dx = 1/3",
        "e^(i pi) + 1 = 0",
        "a^2 + b^2 = c^2",
        "lim_(x->0) sin x / x = 1",
        "\\alpha <= \\beta != \\gamma",
        "f(x) = sqrt[3](x) + |x - 1|",
        "A = [1/2 (a+b)] h",
        "x_1, x_2 = (3 +- sqrt(5))/2",
    ];
    let mut c = Canvas::new(900, 60 + samples.len() * 70);
    c.fill_rect(0, 0, 900, c.h as i32, 0xFFFFFF);
    for (i, s) in samples.iter().enumerate() {
        let b = crate::writer::eq::typeset(s, 16.0);
        let base = 50.0 + i as f32 * 70.0;
        c.text(10, base as i32 - 12, s, crate::gfx::Size::Small, false, 0x888888);
        crate::writer::eq::draw(&mut c, &b, 420.0, base, 1.4, 0);
        t.yes(&format!("{:?} lays out ({:.0} x {:.0} pt)", s, b.w, b.asc + b.desc), b.w > 10.0 && b.asc > 5.0);
    }
    t.picture("equations", &c);
    for s in samples {
        let omml = crate::writer::eq::to_omml(s);
        let back = crate::writer::eq::from_omml(&omml);
        let same = crate::writer::eq::flat(&crate::writer::eq::parse(&back)) == crate::writer::eq::flat(&crate::writer::eq::parse(s));
        t.yes(&format!("{:?} through Office Math and back: {:?}", s, back), same);
    }

    t.area("Writer: every control usable at every window size");
    for &(w, h) in &SIZES {
        let r = Rect::new(0, 0, w, h);
        for tab in [WTab::Home, WTab::Insert, WTab::Page, WTab::Table] {
            let mut ed = crate::writer::new_doc();
            if tab == WTab::Table {
                ed.tab = WTab::Insert;
                m.click(t, &mut ed, r, "Table");
            }
            ed.tab = tab;
            let faults = layout_faults(&ed.controls(r), r, true);
            t.check(&format!("{}x{}, {:?}: nothing outside, overlapping, too small or cut off", w, h, tab), &faults.join("; "), "");
        }
        // The menus and dialogs, each on its own.
        for (tab, menu) in [(WTab::Home, "Normal text"), (WTab::Home, "Line spacing"), (WTab::Home, "Text colour"), (WTab::Page, "Letter v"), (WTab::Page, "Margins v"), (WTab::Page, "Page numbers v"), (WTab::Insert, "Equation"), (WTab::Page, "Header")] {
            let mut ed = crate::writer::new_doc();
            ed.tab = tab;
            let before: Vec<String> = ed.controls(r).into_iter().map(|c| c.0).collect();
            m.click(t, &mut ed, r, menu);
            let lines: Vec<(String, Rect)> = ed.controls(r).into_iter().filter(|c| !before.contains(&c.0)).collect();
            t.check(&format!("{}x{}: {:?} fits ({} parts)", w, h, menu, lines.len()), &layout_faults(&lines, r, false).join("; "), "");
        }
    }

    // Full screen on the emulator's 1024-wide screen, each tab's tools fit on one row.
    for tab in [WTab::Home, WTab::Insert, WTab::Page] {
        let mut ed = crate::writer::new_doc();
        ed.tab = tab;
        let r = Rect::new(0, 38, 1024, 690);
        let rows: std::collections::BTreeSet<i32> = ed.controls(r).iter().map(|c| c.1.y).collect();
        t.check(&format!("1024 wide, {:?}: toolbar rows (file buttons, tabs, the tab's tools)", tab), &format!("{}", rows.len()), "3");
    }

    let r = Rect::new(0, 0, 1100, 760);
    t.area("Writer: Home tab");
    let mut ed = crate::writer::new_doc();
    typ(&mut ed, r, "Energy E = mc2 here.");
    ed.select((0, 14), (0, 15));
    m.click(t, &mut ed, r, "Superscript");
    t.check("the 2 raised", &format!("{}", ed.doc().paras[0].st[14].vert), "1");
    ed.select((0, 7), (0, 8));
    m.click(t, &mut ed, r, "Subscript");
    t.check("the E lowered", &format!("{}", ed.doc().paras[0].st[7].vert), "-1");
    m.click(t, &mut ed, r, "Subscript");
    t.check("pressed again: back on the line", &format!("{}", ed.doc().paras[0].st[7].vert), "0");
    ed.select((0, 0), (0, 6));
    for (b, f) in [("Bold", 0usize), ("Italic", 1), ("Underline", 2), ("Strikethrough", 3)] {
        m.click(t, &mut ed, r, b);
        let st = ed.doc().paras[0].st[2];
        t.yes(&format!("{} on", b), [st.bold, st.italic, st.underline, st.strike][f]);
    }
    m.click(t, &mut ed, r, "Line spacing");
    m.click(t, &mut ed, r, "1.5 lines");
    t.check("line spacing 1.5", &format!("{}", ed.doc().paras[0].p.line), "150");
    m.click(t, &mut ed, r, "Line spacing");
    m.click(t, &mut ed, r, "No space after paragraphs");
    t.check("no space after", &format!("{}", ed.doc().paras[0].p.after), "0");
    let mut c = Canvas::new(1100, 760);
    ed.draw(&mut c, r);
    t.picture("writer-home", &c);

    t.area("Writer: equations put in and changed");
    let mut ed = crate::writer::new_doc();
    typ(&mut ed, r, "The roots are ");
    ed.tab = WTab::Insert;
    m.click(t, &mut ed, r, "Equation");
    t.yes("the equation box opened", ed.asking());
    typ(&mut ed, r, "x=(-b+-sqrt(b^2-4ac))/(2a)");
    let mut c = Canvas::new(1100, 760);
    ed.draw(&mut c, r);
    t.picture("writer-equation-box", &c);
    keys(&mut ed, r, key(ENTER));
    t.check("put in", &format!("{} {:?}", ed.doc().equations.len(), ed.doc().paras[0].text.last()), &format!("1 Some({:?})", EQUATION));
    typ(&mut ed, r, " for any a.");
    t.check("typing after it is plain text", &format!("{} {}", ed.doc().paras[0].st.last().unwrap().eq, para_text(&ed, 0).ends_with(" for any a.")), "0 true");

    t.area("Writer: fields, contents, headers and page numbers");
    let mut ed = crate::writer::new_doc();
    for (i, h) in ["Introduction", "Methods", "Results"].iter().enumerate() {
        if i > 0 {
            keys(&mut ed, r, key(ENTER));
        }
        typ(&mut ed, r, h);
        ed.tab = WTab::Home;
        m.click(t, &mut ed, r, "Normal text");
        m.click(t, &mut ed, r, "Heading 1");
        keys(&mut ed, r, key(ENTER));
        typ(&mut ed, r, &format!("Some words about the {}.", h.to_lowercase()));
    }
    ed.put_cursor((0, 0));
    ed.tab = WTab::Insert;
    m.click(t, &mut ed, r, "Contents");
    let toc: Vec<String> = ed.doc().paras.iter().filter(|p| p.p.toc).map(|p| p.text.iter().collect::<String>()).collect();
    t.check("contents: a title and a line per heading", &toc.join(" | "), "Contents | Introduction\t1 | Methods\t1 | Results\t1");
    // A page break before Results: the contents follow it to page 2.
    let res = ed.doc().paras.iter().position(|p| p.p.block == Block::H1 && p.text.iter().collect::<String>() == "Results").unwrap();
    ed.put_cursor((res, 0));
    keys(&mut ed, r, ctrl(ENTER));
    let toc: Vec<String> = ed.doc().paras.iter().filter(|p| p.p.toc).map(|p| p.text.iter().collect::<String>()).collect();
    t.check("the contents keep up: Results now on page 2", toc.last().map(|s| s.as_str()).unwrap_or(""), "Results\t2");
    ed.put_cursor((ed.doc().paras.len() - 1, 0));
    keys(&mut ed, r, key(END));
    typ(&mut ed, r, " Today is ");
    m.click(t, &mut ed, r, "Date");
    t.yes("a date field", ed.doc().fields.iter().any(|f| f == "DATE"));
    t.yes("it shows today", ed.doc().plain_text().contains("8 December 2026"));
    ed.tab = WTab::Page;
    m.click(t, &mut ed, r, "Page numbers v");
    m.click(t, &mut ed, r, "Page 1 of 2, bottom");
    let footer = ed.doc().footer.clone().expect("a footer");
    let cw = (ed.doc().page_w - 144) * 64;
    let on2: String = crate::writer::doc::band(ed.doc(), &footer, 1, 2, cw).into_iter().map(|x| x.1).collect();
    t.check("the footer on page 2", &on2, "Page 2 of 2");
    m.click(t, &mut ed, r, "Header");
    typ(&mut ed, r, "Field notes, page {page}");
    keys(&mut ed, r, key(ENTER));
    let header = ed.doc().header.clone().expect("a header");
    let on1: String = crate::writer::doc::band(ed.doc(), &header, 0, 2, cw).into_iter().map(|x| x.1).collect();
    t.check("the header on page 1", &on1, "Field notes, page 1");
    m.click(t, &mut ed, r, "Letter v");
    m.click(t, &mut ed, r, "A4 (210 x 297 mm)");
    t.check("A4", &format!("{}x{}", ed.doc().page_w, ed.doc().page_h), "595x842");
    m.click(t, &mut ed, r, "Turn sideways");
    t.check("sideways", &format!("{}x{}", ed.doc().page_w, ed.doc().page_h), "842x595");
    m.click(t, &mut ed, r, "Turn upright");
    m.click(t, &mut ed, r, "Margins v");
    m.click(t, &mut ed, r, "Narrow (0.5 inch)");
    t.check("narrow margins", &format!("{:?}", ed.doc().margin), "[36, 36, 36, 36]");
    m.click(t, &mut ed, r, "Undo");
    t.check("Undo puts the margins back", &format!("{:?}", ed.doc().margin), "[72, 72, 72, 72]");
    let mut c = Canvas::new(1100, 760);
    ed.draw(&mut c, r);
    t.picture("writer-contents", &c);
    let pages = ed.print_pages(crate::print::Paper::A4);
    for (i, p) in pages.iter().enumerate() {
        t.picture(&format!("writer-page-{}", i + 1), p);
    }
    t.check("two pages", &format!("{}", pages.len()), "2");
    let fields_doc = ed;

    t.area("Writer: tables and sums in them");
    let mut ed = crate::writer::new_doc();
    ed.tab = WTab::Insert;
    m.click(t, &mut ed, r, "Table");
    t.yes("the Table tab shows in a table", ed.control_at(r, "Table").is_some() && ed.controls(r).iter().any(|c| c.0 == "Row below") == false);
    m.click(t, &mut ed, r, "Table");
    // Tab goes from cell to cell, and on to the next row.
    let rows = [["Item", "Count", "Cost"], ["Pens", "4", "3"], ["Paper", "2", "12"]];
    for (ri, row) in rows.iter().enumerate() {
        for (k, cell) in row.iter().enumerate() {
            typ(&mut ed, r, cell);
            if !(ri == 2 && k == 2) {
                keys(&mut ed, r, key(TAB));
            }
        }
    }
    t.check("typed into the cells", &format!("{} / {}", para_text(&ed, 1), para_text(&ed, 2)), "Pens\t4\t3 / Paper\t2\t12");
    ed.put_cursor((2, 0));
    m.click(t, &mut ed, r, "Row below");
    t.check("a row put in below", &format!("{} rows", ed.doc().paras.iter().filter(|p| p.row.is_some()).count()), "4 rows");
    typ(&mut ed, r, "Total");
    keys(&mut ed, r, key(TAB));
    keys(&mut ed, r, key(TAB));
    m.click(t, &mut ed, r, "Formula");
    keys(&mut ed, r, key(ENTER));
    let total_row = 3;
    let text: String = ed.doc().paras[total_row].text.iter().collect();
    let at = text.chars().position(|c| c == FIELD).unwrap_or(0);
    t.check("=SUM(ABOVE) adds the costs", &ed.doc().field_text(ed.doc().paras[total_row].st[at].field, 0, 1, total_row, at), "15");
    // A column: the formula follows.
    ed.put_cursor((0, 0));
    m.click(t, &mut ed, r, "Column right");
    t.check("a column put in", &format!("{} cells", ed.doc().paras[0].text.iter().filter(|&&c| c == '\t').count() + 1), "4 cells");
    let text: String = ed.doc().paras[total_row].text.iter().collect();
    let at = text.chars().position(|c| c == FIELD).unwrap();
    t.check("the sum still right", &ed.doc().field_text(ed.doc().paras[total_row].st[at].field, 0, 1, total_row, at), "15");
    ed.put_cursor((1, para_text(&ed, 1).chars().count()));
    keys(&mut ed, r, key(BACKSPACE));
    typ(&mut ed, r, "30");
    let text: String = ed.doc().paras[total_row].text.iter().collect();
    let at = text.chars().position(|c| c == FIELD).unwrap();
    t.check("a cost changed: the sum follows", &ed.doc().field_text(ed.doc().paras[total_row].st[at].field, 0, 1, total_row, at), "42");
    let mut c = Canvas::new(1100, 760);
    ed.draw(&mut c, r);
    t.picture("writer-table", &c);
    // The empty column put in earlier (the second) taken out again.
    let second = para_text(&ed, 0).chars().position(|c| c == '\t').unwrap() + 1;
    ed.put_cursor((0, second));
    m.click(t, &mut ed, r, "Delete column");
    t.check("a column taken out", &format!("{} cells: {:?}", ed.doc().paras[0].text.iter().filter(|&&c| c == '\t').count() + 1, para_text(&ed, 0)), "3 cells: \"Item\\tCount\\tCost\"");
    let table_doc = ed;

    t.area("Writer: Word files");
    let mut ed = fields_doc;
    let mut table_paras = table_doc.doc().paras.clone();
    let _ = &mut table_paras;
    let bytes = ed.encode("docx").unwrap();
    t.save("writer-everything.docx", &bytes);
    let back = crate::writer::load("x.docx", &bytes).unwrap();
    let bd = back.doc();
    t.check("contents kept", &format!("{}", bd.paras.iter().filter(|p| p.p.toc).count()), &format!("{}", ed.doc().paras.iter().filter(|p| p.p.toc).count()));
    t.check("header and footer kept", &format!("{} {}", bd.header.is_some(), bd.footer.is_some()), "true true");
    t.check("their page numbers kept", &format!("{:?}", bd.fields.iter().filter(|f| f.contains("PAGE")).count() >= 3), "true");
    t.check("A4 kept", &format!("{}x{}", bd.page_w, bd.page_h), "595x842");
    let tb = table_doc.encode_doc();
    t.save("writer-table.docx", &tb);
    let back = crate::writer::load("t.docx", &tb).unwrap();
    let bd = back.doc();
    let row = bd.paras.iter().position(|p| p.row.is_some() && p.text.iter().collect::<String>().starts_with("Total")).unwrap();
    let text: String = bd.paras[row].text.iter().collect();
    let at = text.chars().position(|c| c == FIELD).unwrap();
    t.check("a table's formula kept and worked out again", &bd.field_text(bd.paras[row].st[at].field, 0, 1, row, at), "42");
    let mut ed = crate::writer::new_doc();
    typ(&mut ed, r, "Area ");
    ed.tab = WTab::Insert;
    m.click(t, &mut ed, r, "Equation");
    typ(&mut ed, r, "A=pi r^2<=4");
    keys(&mut ed, r, key(ENTER));
    ed.select((0, 0), (0, 4));
    ed.tab = WTab::Home;
    m.click(t, &mut ed, r, "Superscript");
    let b = ed.encode("docx").unwrap();
    t.save("writer-equation.docx", &b);
    let back = crate::writer::load("e.docx", &b).unwrap();
    t.check("an equation kept", &format!("{:?}", back.doc().equations), "[\"A=π r^2≤4\"]");
    t.check("superscript kept", &format!("{}", back.doc().paras[0].st[0].vert), "1");

    t.area("Writer: PDF");
    let pdf = ed.encode("pdf").unwrap();
    t.save("writer-equation.pdf", &pdf);
    let s = String::from_utf8_lossy(&pdf);
    t.yes("the maths font is in the PDF (for the equation's symbols)", s.contains("NotoSansMath"));
    match crate::pdf::file::PdfFile::open(pdf.clone()) {
        Ok(f) => {
            let d = crate::pdf::render::PdfDoc::new(f);
            let c = d.render(0, 2.0, 0);
            t.picture("writer-pdf-page", &c);
            let ink = c.px.iter().filter(|&&p| p & 0xFF_FFFF != 0xFF_FFFF).count();
            t.yes(&format!("Theos's PDF reader shows the page ({} inked pixels)", ink), ink > 300);
        }
        Err(e) => t.check("the PDF opens", &e, ""),
    }
    let pdf = fields_doc_pdf(t);
    let _ = pdf;
}

/// The contents-and-page-numbers document as a PDF (the footer's page numbers on each page).
fn fields_doc_pdf(t: &mut Tally) -> Vec<u8> {
    let r = Rect::new(0, 0, 1100, 760);
    let mut ed = crate::writer::new_doc();
    typ(&mut ed, r, "First page");
    keys(&mut ed, r, ctrl(ENTER));
    typ(&mut ed, r, "Second page");
    ed.tab = WTab::Page;
    let mut m = Mouse { now: 50_000 };
    m.click(t, &mut ed, r, "Page numbers v");
    m.click(t, &mut ed, r, "Bottom, in the middle");
    let pdf = ed.encode("pdf").unwrap();
    t.save("writer-pages.pdf", &pdf);
    let s = String::from_utf8_lossy(&pdf);
    t.check("two pages in the PDF", &format!("{}", s.matches("/Type /Page ").count()), "2");
    pdf
}

/// A short report made the way a person would, for the README's picture of Writer:
/// `edittest showcase <folder>` writes "Bean plant report.docx".
pub fn showcase(out: &str) {
    let r = Rect::new(0, 0, 1100, 760);
    let mut t = Tally::new(out);
    let mut m = Mouse { now: 1000 };
    let mut ed = crate::writer::new_doc();
    let style = |ed: &mut WriterEd, m: &mut Mouse, t: &mut Tally, name: &str| {
        ed.tab = WTab::Home;
        let shown = ed.controls(r).into_iter().find(|c| ["Normal text", "Title", "Heading 1", "Heading 2", "Heading 3"].contains(&c.0.as_str())).map(|c| c.0).unwrap_or_default();
        m.click(t, ed, r, &shown);
        m.click(t, ed, r, name);
    };
    typ(&mut ed, r, "How fast do bean plants grow?");
    style(&mut ed, &mut m, &mut t, "Title");
    keys(&mut ed, r, key(ENTER));
    ed.tab = WTab::Insert;
    m.click(&mut t, &mut ed, r, "Contents");
    typ(&mut ed, r, "What we measured");
    style(&mut ed, &mut m, &mut t, "Heading 1");
    keys(&mut ed, r, key(ENTER));
    typ(&mut ed, r, "We grew two bean plants on a sunny windowsill and measured each one every Monday. The table works out the averages by itself:");
    keys(&mut ed, r, key(ENTER));
    ed.tab = WTab::Insert;
    m.click(&mut t, &mut ed, r, "Table");
    let rows = [["Week", "Plant A (cm)", "Plant B (cm)"], ["1", "2.5", "3.1"], ["2", "6.0", "7.2"], ["3", "11.4", "12.9"]];
    for (ri, row) in rows.iter().enumerate() {
        for (k, cell) in row.iter().enumerate() {
            typ(&mut ed, r, cell);
            if !(ri == 3 && k == 2) {
                keys(&mut ed, r, key(TAB));
            }
        }
    }
    keys(&mut ed, r, key(TAB));
    typ(&mut ed, r, "Average");
    for code in ["=ROUND(AVERAGE(ABOVE),1)", "=ROUND(AVERAGE(ABOVE),1)"] {
        keys(&mut ed, r, key(TAB));
        ed.tab = WTab::Table;
        m.click(&mut t, &mut ed, r, "Formula");
        for _ in 0..20 {
            keys(&mut ed, r, key(BACKSPACE));
        }
        typ(&mut ed, r, code);
        keys(&mut ed, r, key(ENTER));
    }
    let n = ed.doc().paras.len();
    ed.put_cursor((n - 1, 0));
    typ(&mut ed, r, "The rule we found");
    style(&mut ed, &mut m, &mut t, "Heading 1");
    keys(&mut ed, r, key(ENTER));
    typ(&mut ed, r, "Each week a plant grew to about twice its height. Its height after n weeks:");
    keys(&mut ed, r, key(ENTER));
    ed.tab = WTab::Insert;
    m.click(&mut t, &mut ed, r, "Equation");
    typ(&mut ed, r, "h_n = h_1 * 2^(n-1)");
    keys(&mut ed, r, key(ENTER));
    typ(&mut ed, r, "     and the average speed  ");
    m.click(&mut t, &mut ed, r, "Equation");
    typ(&mut ed, r, "v = (h_3 - h_1)/(t_3 - t_1)");
    keys(&mut ed, r, key(ENTER));
    ed.tab = WTab::Page;
    m.click(&mut t, &mut ed, r, "Page numbers v");
    m.click(&mut t, &mut ed, r, "Page 1 of 2, bottom");
    let bytes = ed.encode("docx").unwrap();
    t.save("Bean plant report.docx", &bytes);
    let mut c = Canvas::new(1100, 760);
    ed.put_cursor((0, 0));
    ed.draw(&mut c, r);
    t.picture("showcase-report", &c);
    println!("wrote Bean plant report.docx ({} checks, {} failed)", t.ok + t.failed.len(), t.failed.len());
}
