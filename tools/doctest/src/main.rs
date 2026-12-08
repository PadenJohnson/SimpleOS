//! Host tests for Solon's spreadsheet engine (src/doc): formulas, number formats, dates,
//! xlsx and csv round trips. Usage: doctest [out-folder]  (writes sample files there)

extern crate alloc;

/// Stand-ins for the kernel pieces the engine uses.
mod rtc {
    pub fn fat_timestamp() -> u32 {
        (46 << 25) | (11 << 21) | (20 << 16) | (12 << 11)
    }
    pub fn date() -> (u16, u8, u8) {
        (2026, 11, 20)
    }
}
#[path = "../../../src/math/rand.rs"]
pub mod math_rand;
#[path = "../../../src/math/check.rs"]
#[allow(dead_code)]
pub mod math_check;
#[path = "../../../src/math/linalg.rs"]
#[allow(dead_code)]
pub mod math_linalg;
#[path = "../../../src/math/solve.rs"]
#[allow(dead_code)]
pub mod math_solve;
#[path = "../../../src/math/stats.rs"]
#[allow(dead_code)]
pub mod math_stats;
/// (What the shared files reach as `crate::math::rand` and `crate::math::check`.)
mod math {
    pub use super::math_check as check;
    pub use super::math_linalg as linalg;
    pub use super::math_rand as rand;
    pub use super::math_solve as solve;
    pub use super::math_stats as stats;
}
#[path = "../../../src/doc/mod.rs"]
#[allow(dead_code)]
mod doc;

use doc::formula::eval_text;
use doc::sheet::{Content, NumFmt, Workbook};

static mut FAILS: u32 = 0;

/// Putting rows and columns in, taking them out, sorting, joined cells.
fn rows_and_sorting() {
    let mut wb = Workbook::new();
    wb.sheets.push(doc::sheet::Sheet::new("Q4"));
    let put = |wb: &mut Workbook, s: usize, cell: &str, input: &str| {
        let (r, c) = doc::sheet::parse_cell(cell).unwrap();
        wb.set_input(s, r, c, input);
    };
    for (cell, input) in [
        ("A1", "Household budget"),
        ("A2", "Month"), ("B2", "Income"), ("C2", "Rent"), ("D2", "Left"),
        ("A3", "March"), ("B3", "2645"), ("C3", "850"), ("D3", "=B3-C3"),
        ("A4", "January"), ("B4", "2520"), ("C4", "850"), ("D4", "=B4-C4"),
        ("A5", "February"), ("B5", "2452"), ("C5", "900"), ("D5", "=B5-$C5"),
        ("A6", "Total"), ("B6", "=SUM(B3:B5)"), ("C6", "=SUM(C3:C5)"), ("D6", "=SUM(D3:D5)"),
        ("A7", "Share"), ("B7", "=D6/B6"),
    ] {
        put(&mut wb, 0, cell, input);
    }
    put(&mut wb, 1, "A1", "=Sheet1!B6+'Sheet1'!D4+A2");
    put(&mut wb, 1, "A2", "5");
    wb.recalc();
    let d = |wb: &Workbook, s: usize, cell: &str| {
        let (r, c) = doc::sheet::parse_cell(cell).unwrap();
        wb.display(s, r, c)
    };
    let f = |wb: &Workbook, s: usize, cell: &str| {
        let (r, c) = doc::sheet::parse_cell(cell).unwrap();
        wb.edit_text(s, r, c)
    };
    check("before: total", &d(&wb, 0, "B6"), "7617");
    check("before: other sheet", &d(&wb, 1, "A1"), "9292");
    // What gets sorted when one cell of the list is picked: the months, not the title,
    // the headings or the totals.
    check("sort block", &format!("{:?}", wb.sort_block(0, 3, 1)), "Some((2, 0, 4, 3))");
    check("sort block from a heading", &format!("{:?}", wb.sort_block(0, 1, 1)), "None");
    wb.sort_rows(0, 2, 4, 0, 3, 1, false);
    check("sorted by income", &format!("{} {} {}", d(&wb, 0, "A3"), d(&wb, 0, "A4"), d(&wb, 0, "A5")), "February January March");
    check("formulas moved with rows", &f(&wb, 0, "D3"), "=B3-$C3");
    check("row sums right after sort", &format!("{} {} {}", d(&wb, 0, "D3"), d(&wb, 0, "D4"), d(&wb, 0, "D5")), "1552 1670 1795");
    check("total unchanged by sort", &d(&wb, 0, "D6"), "5017");
    wb.sort_rows(0, 2, 4, 0, 3, 0, true);
    check("sorted by name, Z first", &format!("{} {} {}", d(&wb, 0, "A3"), d(&wb, 0, "A4"), d(&wb, 0, "A5")), "March January February");
    // A row put in inside the list: sums stretch, references below move down.
    wb.restructure(0, true, 3, 1);
    check("row in: sum stretches", &f(&wb, 0, "B7"), "=SUM(B3:B6)");
    check("row in: reference moves", &f(&wb, 0, "B8"), "=D7/B7");
    check("row in: row formula moves", &f(&wb, 0, "D5"), "=B5-C5");
    check("row in: other sheet follows", &f(&wb, 1, "A1"), "=Sheet1!B7+'Sheet1'!D5+A2");
    check("row in: values the same", &format!("{} {}", d(&wb, 0, "B7"), d(&wb, 1, "A1")), "7617 9292");
    put(&mut wb, 0, "A4", "April");
    put(&mut wb, 0, "B4", "100");
    wb.recalc();
    check("new row counts", &d(&wb, 0, "B7"), "7717");
    // Taken out again.
    wb.restructure(0, true, 3, -1);
    check("row out: sum shrinks", &f(&wb, 0, "B6"), "=SUM(B3:B5)");
    check("row out: total", &d(&wb, 0, "B6"), "7617");
    // A column put in before B: everything to the right moves.
    wb.restructure(0, false, 1, 1);
    check("column in: formula", &f(&wb, 0, "E3"), "=C3-D3");
    check("column in: fixed column moves too", &f(&wb, 0, "E5"), "=C5-$D5");
    check("column in: other sheet", &f(&wb, 1, "A1"), "=Sheet1!C6+'Sheet1'!E4+A2");
    check("column in: value", &d(&wb, 1, "A1"), "9292");
    // The Rent column (now D) taken out: what used it shows #REF!.
    wb.restructure(0, false, 3, -1);
    check("column out: formula", &f(&wb, 0, "D3"), "=C3-#REF!");
    check("column out: shows", &d(&wb, 0, "D3"), "#REF!");
    check("column out: sum of what's left", &f(&wb, 0, "C6"), "=SUM(C3:C5)");
    // A range that loses its first rows keeps the rest.
    let mut wb = Workbook::new();
    for (cell, input) in [("A1", "1"), ("A2", "2"), ("A3", "3"), ("A4", "4"), ("B1", "=SUM(A1:A4)"), ("B2", "=SUM(A2:A3)"), ("C1", "=Q4+LOG10(100)")] {
        put(&mut wb, 0, cell, input);
    }
    wb.restructure(0, true, 1, -2);
    check("range loses its middle", &f(&wb, 0, "B1"), "=SUM(A1:A2)");
    check("names that look like cells are left", &f(&wb, 0, "C1"), "=Q2+LOG10(100)");
    // Joined cells are kept through saving and follow rows put in.
    let mut wb = Workbook::new();
    put(&mut wb, 0, "A1", "Title");
    wb.sheets[0].merges.push((0, 0, 0, 4));
    wb.sheets[0].merges.push((2, 1, 3, 1));
    wb.restructure(0, true, 1, 2);
    check("joins follow rows", &format!("{:?}", wb.sheets[0].merges), "[(0, 0, 0, 4), (4, 1, 5, 1)]");
    let bytes = doc::xlsx::write(&wb);
    let back = doc::xlsx::read(&bytes).unwrap();
    check("joins kept in the file", &format!("{:?}", back.sheets[0].merges), "[(0, 0, 0, 4), (4, 1, 5, 1)]");
}

/// The second set of functions: looking up, dates, text, statistics, loans, whole columns.
fn more_functions() {
    let mut wb = Workbook::new();
    for (cell, input) in [
        ("A1", "Fruit"), ("B1", "Price"), ("C1", "Stock"), ("D1", "Bought"),
        ("A2", "apple"), ("B2", "0.5"), ("C2", "120"), ("D2", "3/9/1984"),
        ("A3", "banana"), ("B3", "0.25"), ("C3", "80"), ("D3", "12/24/1979"),
        ("A4", "cherry"), ("B4", "4"), ("C4", "15"), ("D4", "7/2/2015"),
        ("A5", "damson"), ("B5", "2.5"), ("C5", ""), ("D5", "1/31/2026"),
        ("F1", "0"), ("G1", "poor"), ("F2", "50"), ("G2", "fair"), ("F3", "80"), ("G3", "good"),
    ] {
        let (r, c) = doc::sheet::parse_cell(cell).unwrap();
        wb.set_input(0, r, c, input);
    }
    wb.recalc();
    let e = |f: &str| eval_text(&wb, 0, f);
    check("VLOOKUP exact", &e("VLOOKUP(\"cherry\",A2:C5,2,FALSE)"), "4");
    check("VLOOKUP missing", &e("VLOOKUP(\"plum\",A2:C5,2,FALSE)"), "#N/A");
    check("VLOOKUP nearest", &e("VLOOKUP(65,F1:G3,2)"), "fair");
    check("VLOOKUP whole columns", &e("VLOOKUP(\"banana\",A:C,3,0)"), "80");
    check("VLOOKUP past the table", &e("VLOOKUP(\"banana\",A2:C5,4,0)"), "#REF!");
    check("HLOOKUP", &e("HLOOKUP(\"Stock\",A1:D5,3,FALSE)"), "80");
    check("INDEX MATCH", &e("INDEX(A2:A5,MATCH(MAX(B2:B5),B2:B5,0))"), "cherry");
    check("INDEX row and column", &e("INDEX(A1:C5,4,3)"), "15");
    check("MATCH nearest", &e("MATCH(60,F1:F3)"), "2");
    check("XLOOKUP", &e("XLOOKUP(\"damson\",A2:A5,B2:B5)"), "2.5");
    check("XLOOKUP not there", &e("XLOOKUP(\"plum\",A2:A5,B2:B5,\"none\")"), "none");
    check("IFNA", &e("IFNA(VLOOKUP(\"plum\",A2:C5,2,0),\"-\")"), "-");
    check("IFERROR on lookup", &e("IFERROR(MATCH(\"plum\",A2:A5,0),0)"), "0");
    check("CHOOSE", &e("CHOOSE(2,\"a\",\"b\",\"c\")"), "b");
    check("YEAR", &e("YEAR(D2)"), "1984");
    check("MONTH DAY", &e("MONTH(D3)&\"/\"&DAY(D3)"), "12/24");
    check("WEEKDAY", &e("WEEKDAY(D2)"), "6"); // 9 March 1984 was a Friday
    check("WEEKDAY from Monday", &e("WEEKDAY(D4,2)"), "4"); // 2 July 2015, a Thursday
    check("TEXT day name", &e("TEXT(D2,\"dddd\")"), "Friday");
    check("TEXT long date", &e("TEXT(D2,\"d mmmm yyyy\")"), "9 March 1984");
    check("TEXT short", &e("TEXT(D3,\"dd-mmm-yy\")"), "24-Dec-79");
    check("TEXT number", &e("TEXT(1234.5,\"#,##0.00\")"), "1,234.50");
    check("TEXT percent", &e("TEXT(0.256,\"0.0%\")"), "25.6%");
    check("TEXT time", &e("TEXT(0.75,\"h:mm AM/PM\")"), "6:00 PM");
    check("TEXT 24 hours", &e("TEXT(0.5625,\"hh:mm:ss\")"), "13:30:00");
    check("DATE", &e("DATE(2026,12,3)-DATE(2026,1,1)"), "336");
    check("DATE month 14", &e("YEAR(DATE(2025,14,1))&\"-\"&MONTH(DATE(2025,14,1))"), "2026-2");
    check("DAYS", &e("DAYS(D5,D4)"), "3866");
    check("EDATE month end", &e("TEXT(EDATE(D5,1),\"m/d/yyyy\")"), "2/28/2026");
    check("EOMONTH", &e("TEXT(EOMONTH(D2,0),\"m/d/yyyy\")"), "3/31/1984");
    check("DATEDIF years", &e("DATEDIF(D2,DATE(2026,3,8),\"Y\")"), "41");
    check("DATEDIF months", &e("DATEDIF(D4,D5,\"M\")"), "126");
    check("HOUR MINUTE", &e("HOUR(0.5625)&\":\"&MINUTE(0.5625)"), "13:30");
    check("FIND", &e("FIND(\"n\",\"banana\",4)"), "5");
    check("SEARCH ignores case", &e("SEARCH(\"NAN\",A3)"), "3");
    check("SUBSTITUTE", &e("SUBSTITUTE(\"a-b-c\",\"-\",\"+\")"), "a+b+c");
    check("SUBSTITUTE second", &e("SUBSTITUTE(\"a-b-c\",\"-\",\"+\",2)"), "a-b+c");
    check("REPLACE", &e("REPLACE(\"abcdef\",2,3,\"XY\")"), "aXYef");
    check("VALUE", &e("VALUE(\"$1,200.50\")+1"), "1201.5");
    check("PROPER", &e("PROPER(\"anna MILLER-smith\")"), "Anna Miller-Smith");
    check("REPT", &e("REPT(\"ab\",3)"), "ababab");
    check("EXACT", &e("EXACT(\"a\",\"A\")"), "FALSE");
    check("TEXTJOIN", &e("TEXTJOIN(\", \",TRUE,A2:A5)"), "apple, banana, cherry, damson");
    check("MEDIAN", &e("MEDIAN(B2:B5)"), "1.5");
    check("LARGE SMALL", &e("LARGE(B2:B5,2)&\" \"&SMALL(B2:B5,2)"), "2.5 0.5");
    check("RANK", &e("RANK(B5,B2:B5)"), "2");
    check("STDEV", &e("ROUND(STDEV(C2:C4),3)"), "52.994");
    check("STDEV.P", &e("ROUND(STDEV.P(C2:C4),3)"), "43.269");
    check("COUNTBLANK", &e("COUNTBLANK(C2:C6)"), "2");
    check("AVERAGEIF", &e("AVERAGEIF(B2:B5,\">1\")"), "3.25");
    check("AVERAGEIF other range", &e("AVERAGEIF(A2:A5,\"banana\",C2:C5)"), "80");
    check("SUMIFS", &e("SUMIFS(C2:C5,B2:B5,\"<3\",C2:C5,\">50\")"), "200");
    check("COUNTIFS", &e("COUNTIFS(B2:B5,\">0.3\",C2:C5,\">10\")"), "2");
    check("MAXIFS MINIFS", &e("MAXIFS(C2:C5,B2:B5,\"<1\")&\" \"&MINIFS(C2:C5,B2:B5,\"<1\")"), "120 80");
    check("SUMIF whole column", &e("SUMIF(A:A,\"cherry\",C:C)"), "15");
    check("SUM whole column", &e("SUM(C:C)"), "215");
    check("SUMPRODUCT", &e("SUMPRODUCT(B2:B4,C2:C4)"), "140");
    check("PI", &e("ROUND(PI(),4)"), "3.1416");
    check("FLOOR CEILING", &e("FLOOR(7.8,0.5)&\" \"&CEILING(7.1,0.5)"), "7.5 7.5");
    check("MROUND", &e("MROUND(17,5)"), "15");
    check("TRUNC", &e("TRUNC(-3.789,1)"), "-3.7");
    check("LOG", &e("LOG(1000)&\" \"&LOG(8,2)&\" \"&ROUND(LN(10),3)"), "3 3 2.303");
    check("SIN", &e("ROUND(SIN(RADIANS(30)),3)"), "0.5");
    check("RANDBETWEEN in range", &e("AND(RANDBETWEEN(3,5)>=3,RANDBETWEEN(3,5)<=5,RAND()<1)"), "TRUE");
    check("IFS", &e("IFS(C4>100,\"lots\",C4>10,\"some\",TRUE,\"few\")"), "some");
    check("SWITCH", &e("SWITCH(WEEKDAY(D2),1,\"Sun\",6,\"Fri\",\"other\")"), "Fri");
    check("XOR", &e("XOR(TRUE,TRUE,TRUE)"), "TRUE");
    check("ISBLANK", &e("ISBLANK(C5)&\" \"&ISBLANK(C4)"), "TRUE FALSE");
    check("ISNUMBER ISTEXT", &e("ISNUMBER(B2)&\" \"&ISTEXT(B2)&\" \"&ISNUMBER(C5)"), "TRUE FALSE FALSE");
    check("ISERROR ISNA", &e("ISERROR(1/0)&\" \"&ISNA(NA())&\" \"&ISNA(1/0)"), "TRUE TRUE FALSE");
    check("PMT", &e("ROUND(PMT(0.05/12,360,200000),2)"), "-1073.64");
    check("PMT no interest", &e("PMT(0,10,1000)"), "-100");
    check("FV", &e("ROUND(FV(0.04/12,120,-100),2)"), "14724.98");
    check("PV", &e("ROUND(PV(0.05/12,360,-1073.64),0)"), "199999");
    check("wrong count of arguments", &e("VLOOKUP(1)"), "#VALUE!");
    check("still unknown", &e("FROBNICATE(1)"), "#NAME?");
    // A date format from a file shows as it does in Excel.
    let (r, c) = doc::sheet::parse_cell("D2").unwrap();
    wb.restyle(0, r, c, r, c, &|st| st.fmt = NumFmt::from_code("d mmmm yyyy"));
    check("cell with d mmmm yyyy", &wb.display(0, r, c), "9 March 1984");
    wb.restyle(0, r, c, r, c, &|st| st.fmt = NumFmt::from_code("[$-409]mmm d, yyyy;@"));
    check("cell with locale mark", &wb.display(0, r, c), "Mar 9, 1984");
    wb.restyle(0, r, c, r, c, &|st| st.fmt = NumFmt::from_code("[Red]0.00"));
    check("colour mark is no date", &wb.display(0, r, c), "30750.00");
}

/// Trend lines and matrices (math::linalg): Excel's own examples' answers.
fn trend_and_matrices() {
    let mut wb = Workbook::new();
    // A1:B7 known x's and y's (SLOPE's example); D1:E2 and D4:E5 two matrices, D7:E8 one with
    // no inverse; G1:K11 the
    // office buildings (LINEST's example: four x's and the price).
    let xs = [6, 5, 11, 7, 5, 4, 4];
    let ys = [2, 3, 9, 1, 8, 7, 5];
    for i in 0..7 {
        wb.set_input(0, i, 0, &xs[i as usize].to_string());
        wb.set_input(0, i, 1, &ys[i as usize].to_string());
    }
    for (r, c, v) in [(0, 3, "4"), (0, 4, "3"), (1, 3, "6"), (1, 4, "3"), (3, 3, "1"), (3, 4, "2"), (4, 3, "3"), (4, 4, "4"), (6, 3, "1"), (6, 4, "2"), (7, 3, "2"), (7, 4, "4")] {
        wb.set_input(0, r, c, v);
    }
    let office = [
        [2310.0, 2.0, 2.0, 20.0, 142000.0], [2333.0, 2.0, 2.0, 12.0, 144000.0], [2356.0, 3.0, 1.5, 33.0, 151000.0], [2379.0, 3.0, 2.0, 43.0, 150000.0],
        [2402.0, 2.0, 3.0, 53.0, 139000.0], [2425.0, 4.0, 2.0, 23.0, 169000.0], [2448.0, 2.0, 1.5, 99.0, 126000.0], [2471.0, 2.0, 2.0, 34.0, 142900.0],
        [2494.0, 3.0, 3.0, 23.0, 163000.0], [2517.0, 4.0, 4.0, 55.0, 169000.0], [2540.0, 2.0, 3.0, 22.0, 149000.0],
    ];
    for (r, row) in office.iter().enumerate() {
        for (c, v) in row.iter().enumerate() {
            wb.set_input(0, r as u32, 6 + c as u32, &v.to_string());
        }
    }
    wb.recalc();
    let e = |f: &str| eval_text(&wb, 0, f);
    check("SLOPE", &e("ROUND(SLOPE(B1:B7,A1:A7),6)"), "0.305556");
    check("INTERCEPT", &e("ROUND(INTERCEPT(B1:B7,A1:A7),6)"), "3.166667");
    check("RSQ", &e("ROUND(RSQ(B1:B7,A1:A7),5)"), "0.05795");
    check("CORREL", &e("ROUND(CORREL(A1:A7,B1:B7),6)"), "0.240728");
    check("STEYX", &e("ROUND(STEYX(B1:B7,A1:A7),6)"), "3.305719");
    check("FORECAST", &e("ROUND(FORECAST(8,B1:B7,A1:A7),6)"), "5.611111");
    check("SLOPE different sizes", &e("SLOPE(B1:B7,A1:A6)"), "#N/A");
    check("MDETERM", &e("MDETERM(D1:E2)"), "-6");
    check("MINVERSE first", &e("ROUND(MINVERSE(D1:E2),6)"), "-0.5");
    check("INDEX of MINVERSE", &e("ROUND(INDEX(MINVERSE(D1:E2),2,2),6)"), "-0.666667");
    check("SUM of MMULT", &e("SUM(MMULT(D1:E2,D4:E5))"), "72"); // [[13,20],[15,24]]
    check("INDEX of MMULT", &e("INDEX(MMULT(D1:E2,D4:E5),2,1)"), "15");
    check("MMULT sizes", &e("MMULT(D1:E2,A1:A7)"), "#VALUE!");
    check("MINVERSE of a range", &e("MINVERSE(A1:B2)"), "0.375"); // [[6,2],[5,3]]
    check("MINVERSE none", &e("MINVERSE(D7:E8)"), "#NUM!");
    check("MDETERM none", &e("MDETERM(D7:E8)"), "0");
    check("MINVERSE not square", &e("MINVERSE(A1:B3)"), "#VALUE!");
    check("TRANSPOSE", &e("INDEX(TRANSPOSE(D1:E2),1,2)"), "6");
    check("LINEST slope", &e("ROUND(LINEST(B1:B7,A1:A7),6)"), "0.305556");
    check("LINEST four x's", &e("ROUND(INDEX(LINEST(K1:K11,G1:J11),1,4),5)"), "27.64139");
    check("LINEST intercept", &e("ROUND(INDEX(LINEST(K1:K11,G1:J11),1,5),2)"), "52317.83");
    check("LINEST R squared", &e("ROUND(INDEX(LINEST(K1:K11,G1:J11,TRUE,TRUE),3,1),9)"), "0.996747993");
    check("LINEST F", &e("ROUND(INDEX(LINEST(K1:K11,G1:J11,TRUE,TRUE),4,1),4)"), "459.7537");
    check("LINEST blank stats", &e("INDEX(LINEST(K1:K11,G1:J11,TRUE,TRUE),3,3)"), "#N/A");
    check("TREND at a new x", &e("ROUND(TREND(B1:B7,A1:A7,8),6)"), "5.611111");
    check("TREND price of a building", &e("ROUND(TREND(K1:K11,G1:J11,G1:J1),0)"), "141651");
}

/// Loans, investments and probability (math::solve, math::stats): Excel's own examples and
/// SciPy's and numpy-financial's answers.
fn money_and_chances() {
    let mut wb = Workbook::new();
    // A1:A6 an investment and five years' returns; B1:B5 and C1:C5 money on dates (XIRR's
    // example); D1:D4 and E1:E8 numbers for percentiles.
    for (i, v) in [-70000, 12000, 15000, 18000, 21000, 26000].iter().enumerate() {
        wb.set_input(0, i as u32, 0, &v.to_string());
    }
    for (i, (v, d)) in [(-10000, 39448), (2750, 39508), (4250, 39751), (3250, 39859), (2750, 39904)].iter().enumerate() {
        wb.set_input(0, i as u32, 1, &v.to_string());
        wb.set_input(0, i as u32, 2, &d.to_string());
    }
    for (i, v) in [1, 3, 2, 4].iter().enumerate() {
        wb.set_input(0, i as u32, 3, &v.to_string());
    }
    for (i, v) in [1, 2, 4, 7, 8, 9, 10, 12].iter().enumerate() {
        wb.set_input(0, i as u32, 4, &v.to_string());
    }
    wb.recalc();
    let e = |f: &str| eval_text(&wb, 0, f);
    check("NPV", &e("ROUND(NPV(10%,-10000,3000,4200,6800),2)"), "1188.44");
    check("IRR five years", &e("ROUND(IRR(A1:A6),9)"), "0.086630948");
    check("IRR four years (below zero)", &e("ROUND(IRR(A1:A5),9)"), "-0.021244848");
    check("IRR no answer", &e("IRR(D1:D4)"), "#NUM!");
    check("XNPV", &e("ROUND(XNPV(9%,B1:B5,C1:C5),4)"), "2086.6476");
    check("XIRR", &e("ROUND(XIRR(B1:B5,C1:C5),9)"), "0.373362534");
    check("RATE", &e("ROUND(RATE(48,-200,8000)*100,9)"), "0.770147249");
    check("NPER", &e("ROUND(NPER(1%,-100,-1000,10000,1),6)"), "59.673866");
    check("IPMT", &e("ROUND(IPMT(10%/12,1,36,8000),6)&\" \"&ROUND(IPMT(10%,3,3,8000),6)"), "-66.666667 -292.44713");
    check("PPMT", &e("ROUND(PPMT(10%/12,1,24,2000),6)&\" \"&ROUND(PPMT(8%,10,10,200000),5)"), "-75.623186 -27598.05346");
    check("IPMT at the start", &e("ROUND(IPMT(10%/12,2,36,8000,0,1),6)&\" \"&IPMT(10%/12,1,36,8000,0,1)"), "-64.533299 0");
    check("PPMT at the start, a balloon", &e("ROUND(PPMT(10%/12,5,36,8000,1000,1),6)"), "-220.834802");
    check("NORM.DIST", &e("ROUND(NORM.DIST(42,40,1.5,TRUE),9)&\" \"&ROUND(NORM.DIST(42,40,1.5,FALSE),9)"), "0.90878878 0.10934005");
    check("NORM.INV", &e("ROUND(NORM.INV(0.908789,40,1.5),6)"), "42.000002");
    check("NORM.S.INV far out", &e("ROUND(NORM.S.INV(1E-10),9)&\" \"&ROUND(NORMSINV(0.975),9)"), "-6.361340902 1.959963985");
    check("T.DIST", &e("ROUND(T.DIST(60,1,TRUE),9)&\" \"&ROUND(T.DIST(8,3,FALSE)*1000,9)"), "0.994695326 0.736906521");
    check("T.DIST.2T and TDIST", &e("ROUND(T.DIST.2T(1.959999998,60),9)&\" \"&ROUND(TDIST(1.959999998,60,1),9)"), "0.05464493 0.027322465");
    check("T.INV", &e("ROUND(T.INV(0.75,2),9)&\" \"&ROUND(T.INV.2T(0.546449,60),9)"), "0.816496581 0.606533076");
    check("CONFIDENCE", &e("ROUND(CONFIDENCE.NORM(0.05,2.5,50),9)&\" \"&ROUND(CONFIDENCE.T(0.05,1,50),9)"), "0.692951912 0.284196855");
    check("BINOM.DIST", &e("ROUND(BINOM.DIST(6,10,0.5,FALSE),9)&\" \"&ROUND(BINOM.DIST(6,10,0.5,TRUE),9)&\" \"&ROUND(BINOM.DIST(450,1000,0.47,TRUE),9)"), "0.205078125 0.828125 0.108247212");
    check("POISSON.DIST", &e("ROUND(POISSON.DIST(2,5,TRUE),9)&\" \"&ROUND(POISSON.DIST(2,5,FALSE),9)&\" \"&ROUND(POISSON(120,100,TRUE),9)"), "0.124652019 0.084224337 0.977330671");
    check("EXPON.DIST", &e("ROUND(EXPON.DIST(0.2,10,TRUE),9)&\" \"&ROUND(EXPON.DIST(0.2,10,FALSE),9)"), "0.864664717 1.353352832");
    check("CHISQ.DIST", &e("ROUND(CHISQ.DIST(0.5,1,TRUE),9)&\" \"&ROUND(CHISQ.DIST(2,3,FALSE),9)&\" \"&ROUND(CHISQ.DIST.RT(18.307,10),9)&\" \"&ROUND(CHISQ.DIST(250,200,TRUE),9)"), "0.520499878 0.207553749 0.050000589 0.990620868");
    check("CHISQ.INV", &e("ROUND(CHISQ.INV.RT(0.050001,10),6)&\" \"&ROUND(CHISQ.INV(0.93,1),9)"), "18.306973 3.283020287");
    check("GAMMALN, ERF, ERFC", &e("ROUND(GAMMALN(4.5),9)&\" \"&ROUND(ERF(0.745),9)&\" \"&ROUND(ERF(0.2,0.5),9)&\" \"&ROUND(ERFC(1),9)"), "2.453736571 0.70792892 0.297797289 0.157299207");
    check("PERCENTILE and QUARTILE", &e("PERCENTILE(D1:D4,0.3)&\" \"&QUARTILE(E1:E8,1)"), "1.9 3.5");
}

/// Goal Seek (doc::goal): a loan's payment aimed at 200 a month by changing its rate.
fn goal_seek() {
    let mut wb = Workbook::new();
    for (cell, input) in [("B1", "5%"), ("B2", "48"), ("B3", "8000"), ("B4", "=PMT(B1/12,B2,B3)"), ("C1", "=B1*2"), ("C2", "=B1^2+1")] {
        let (r, c) = doc::sheet::parse_cell(cell).unwrap();
        wb.set_input(0, r, c, input);
    }
    wb.recalc();
    let refs = doc::goal::refs("PMT(B1/12,B2,$B$3)");
    check("goal seek: the cells a formula uses", &format!("{:?}", refs), "[(0, 1), (1, 1), (2, 1)]");
    let found = doc::goal::seek(&mut wb, 0, (3, 1), (0, 1), -200.0);
    let shown = match &found {
        Ok(f) => format!("{:.9} {:.6}", f.value, f.result),
        Err(e) => e.clone(),
    };
    // (RATE(48,-200,8000) is 0.00770147249 a month: 12 times that a year.)
    check("goal seek: the rate for a payment of 200", &shown, "0.092417670 -200.000000");
    check("goal seek: the cell keeps its percent", &wb.display(0, 0, 1), "9%");
    check("goal seek: what uses it worked out again", &eval_text(&wb, 0, "ROUND(C1,6)"), "0.184835");
    let before = wb.value(0, 0, 1);
    let none = doc::goal::seek(&mut wb, 0, (1, 2), (0, 1), 0.0);
    check("goal seek: nothing squared and one more comes to 0, workbook as it was", &format!("{} {:?}", none.is_err(), wb.value(0, 0, 1) == before), "true true");
    check("goal seek: the aim must be a formula", &doc::goal::seek(&mut wb, 0, (1, 1), (0, 1), 5.0).err().unwrap_or_default(), "B2 should hold a formula");
    check("goal seek: the cell changed mustn't be one", &doc::goal::seek(&mut wb, 0, (3, 1), (0, 2), 5.0).err().unwrap_or_default(), "C1 holds a formula: pick a cell with a number in it");
}

fn check(what: &str, got: &str, want: &str) {
    if got == want {
        println!("ok   {:<40} {}", what, got);
    } else {
        println!("FAIL {:<40} got {:?}, want {:?}", what, got, want);
        unsafe { FAILS += 1 };
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("pattern") {
        // FNV-1a of the test phone's pretend video (src/phone.rs), to check imports.
        let mut h: u32 = 0x811C_9DC5;
        for i in 0..20 * 1024 * 1024 + 12345u32 {
            h = (h ^ (i.wrapping_mul(2_654_435_761) >> 24)).wrapping_mul(0x0100_0193);
        }
        println!("test phone video: {} bytes fnv {:08x}", 20 * 1024 * 1024 + 12345, h);
        return;
    }
    let out = std::env::args().nth(1);
    let mut wb = Workbook::new();
    let s = 0;
    for (cell, input) in [
        ("A1", "10"),
        ("A2", "20"),
        ("A3", "30.5"),
        ("A4", "apples"),
        ("B1", "=A1+A2*2"),
        ("B2", "=SUM(A1:A4)"),
        ("B3", "=AVERAGE(A1:A3)"),
        ("B4", "=IF(A1>5,\"big\",\"small\")"),
        ("B5", "=B6+1"),
        ("B6", "=B5+1"),
        ("B7", "=A1/0"),
        ("B8", "=ROUND(2/3,2)"),
        ("B9", "=CONCATENATE(A4,\" x\",A1)"),
        ("B10", "=COUNTIF(A1:A4,\">15\")"),
        ("B11", "=SUMIF(A1:A3,\">=20\")"),
        ("B12", "=Sheet2!A1*2"),
        ("B13", "=-A1^2"),
        ("B14", "=50%*A2"),
        ("B15", "=FOO(1)"),
        ("C1", "$1,234.50"),
        ("C2", "45%"),
        ("C3", "11/20/2026"),
        ("C4", "1,000"),
        ("C5", "=C3+10"),
        ("C6", "=COUNT(A1:A4)&\"/\"&COUNTA(A1:A4)"),
        ("C7", "=MAX(A1:A3)-MIN(A1:A3)"),
        ("C8", "=AND(A1>1,A2>1)"),
    ] {
        let (r, c) = doc::sheet::parse_cell(cell).unwrap();
        wb.set_input(s, r, c, input);
    }
    wb.sheets.push(doc::sheet::Sheet::new("Sheet2"));
    wb.set_input(1, 0, 0, "21");
    wb.recalc();
    let d = |wb: &Workbook, cell: &str| {
        let (r, c) = doc::sheet::parse_cell(cell).unwrap();
        wb.display(0, r, c)
    };
    check("A1+A2*2", &d(&wb, "B1"), "50");
    check("SUM skips text", &d(&wb, "B2"), "60.5");
    check("AVERAGE", &d(&wb, "B3"), "20.16666667");
    check("IF", &d(&wb, "B4"), "big");
    check("cycle", &d(&wb, "B5"), "#CYCLE!");
    check("div by zero", &d(&wb, "B7"), "#DIV/0!");
    check("ROUND", &d(&wb, "B8"), "0.67");
    check("CONCATENATE", &d(&wb, "B9"), "apples x10");
    check("COUNTIF", &d(&wb, "B10"), "2");
    check("SUMIF", &d(&wb, "B11"), "50.5");
    check("other sheet", &d(&wb, "B12"), "42");
    check("-A1^2 (Excel: 100)", &d(&wb, "B13"), "100");
    check("50%*A2", &d(&wb, "B14"), "10");
    check("unknown function", &d(&wb, "B15"), "#NAME?");
    check("money typed", &d(&wb, "C1"), "$1,234.50");
    check("percent typed", &d(&wb, "C2"), "45%");
    check("date typed", &d(&wb, "C3"), "11/20/2026");
    check("thousands typed", &d(&wb, "C4"), "1,000");
    check("date + 10 (general)", &d(&wb, "C5"), "46356");
    check("COUNT/COUNTA", &d(&wb, "C6"), "3/4");
    check("MAX-MIN", &d(&wb, "C7"), "20.5");
    check("AND", &d(&wb, "C8"), "TRUE");
    check("date serial 2026-11-20", &format!("{}", doc::sheet::date_serial(2026, 11, 20)), "46346");
    check("general 1/3 (11 chars, like Excel)", &doc::sheet::general(1.0 / 3.0), "0.333333333");
    check("general big", &doc::sheet::general(123456789012.0), "1.23457E+11");
    check("general 0.1+0.2", &doc::sheet::general(0.1 + 0.2), "0.3");
    check("fixed thousands", &doc::sheet::fixed(-1234567.891, 2, true), "-1,234,567.89");
    check("normalize", &doc::formula::normalize("sum(a1:b2)&\"abc\"+Sheet2!a1+'my sheet'!b$3"), "SUM(A1:B2)&\"abc\"+Sheet2!A1+'my sheet'!B$3");
    check("eval text", &eval_text(&wb, 0, "LEN(\"hello\")+1"), "6");
    check("from_code money", NumFmt::from_code("\"$\"#,##0.00").label(), "Money");
    check("from_code custom date", &NumFmt::from_code("d-mmm-yy").show(46346.0), "20-Nov-26");
    check("from_code accounting", &NumFmt::from_code("_(\"$\"* #,##0.00_)").show(1234.5), "$1,234.50");

    // Style a few cells, set a width, then write and read back.
    wb.restyle(0, 0, 0, 0, 1, &|st| st.bold = true);
    wb.restyle(0, 1, 0, 1, 0, &|st| {
        st.fill = Some(0xFFFF00);
        st.color = Some(0xC00000);
    });
    wb.sheets[0].widths.insert(1, 20.0);
    let bytes = doc::xlsx::write(&wb);
    let back = doc::xlsx::read(&bytes).expect("read back our own xlsx");
    check("round trip sheets", &back.sheets.len().to_string(), "2");
    check("round trip B2", &d(&back, "B2"), "60.5");
    check("round trip C1 money", &d(&back, "C1"), "$1,234.50");
    check("round trip C3 date", &d(&back, "C3"), "11/20/2026");
    check("round trip bold", &back.sheets[0].style(0, 0).bold.to_string(), "true");
    check("round trip fill", &format!("{:06X}", back.sheets[0].style(1, 0).fill.unwrap_or(0)), "FFFF00");
    check("round trip color", &format!("{:06X}", back.sheets[0].style(1, 0).color.unwrap_or(0)), "C00000");
    check("round trip width", &format!("{:.1}", back.sheets[0].width(1)), "20.0");
    check("round trip formula text", &match &back.sheets[0].cells[&(1, 1)].content {
        Content::Formula(f, _) => f.clone(),
        _ => "not a formula".into(),
    }, "SUM(A1:A4)");
    check("round trip cross-sheet", &d(&back, "B12"), "42");

    // CSV
    let csv = doc::xlsx::write_csv(&wb);
    let csv_text = String::from_utf8(csv.clone()).unwrap();
    check("csv first line", csv_text.lines().next().unwrap(), "10,50,\"$1,234.50\"");
    let wb2 = doc::xlsx::read_csv(b"name,amount\r\n\"Smith, J\",12.5\r\nDoe,=B2*2\r\n\"say \"\"hi\"\"\",7\r\n");
    check("csv quoted comma", &wb2.display(0, 1, 0), "Smith, J");
    check("csv number", &wb2.display(0, 1, 1), "12.5");
    check("csv '=' stays text-free", &wb2.display(0, 2, 1), "B2*2");
    check("csv doubled quotes", &wb2.display(0, 3, 0), "say \"hi\"");

    // A hand-made workbook in Excel's own style: shared strings, shared formulas,
    // styles with built-in formats, and a sheet relationship that isn't sheet1.xml.
    let excel = excel_style_sample();
    let ex = doc::xlsx::read(&excel).expect("read Excel-style sample");
    check("excel: sheet names", &ex.sheets.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(","), "Budget,Notes");
    check("excel: shared string", &ex.display(0, 0, 0), "Item");
    check("excel: rich shared string", &ex.display(0, 1, 0), "Rent and power");
    check("excel: number fmt 4", &ex.display(0, 1, 1), "1,200.00");
    check("excel: shared formula row 3", &match &ex.sheets[0].cells[&(2, 2)].content {
        Content::Formula(f, _) => f.clone(),
        _ => "none".into(),
    }, "B3*12");
    check("excel: shared formula value", &ex.display(0, 2, 2), "1200");
    check("excel: date fmt 14", &ex.display(0, 3, 1), "11/20/2026");
    check("excel: percent fmt 10", &ex.display(0, 4, 1), "12.50%");
    check("excel: bold font", &ex.sheets[0].style(0, 0).bold.to_string(), "true");
    check("excel: unknown fn keeps cached", &ex.display(0, 5, 1), "99");
    check("excel: notes sheet", &ex.display(1, 0, 0), "hello & <bye>");

    if let Some(dir) = &out {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{}/solon-written.xlsx", dir), &bytes).unwrap();
        std::fs::write(format!("{}/excel-style.xlsx", dir), &excel).unwrap();
        std::fs::write(format!("{}/solon-written.csv", dir), &csv).unwrap();
        println!("wrote samples to {}", dir);
    }
    more_functions();
    trend_and_matrices();
    money_and_chances();
    goal_seek();
    rows_and_sorting();
    filling();
    styles_panes_charts(out.as_deref());
    everyday_functions();
    let fails = unsafe { FAILS };
    println!("{}", if fails == 0 { "ALL PASSED".to_string() } else { format!("{} FAILED", fails) });
    std::process::exit(if fails == 0 { 0 } else { 1 });
}

/// The functions added for everyday work, against the examples in Excel's own help.
fn everyday_functions() {
    let mut wb = Workbook::new();
    let cells = [
        ("A1", "13"), ("A2", "12"), ("A3", "11"), ("A4", "8"), ("A5", "4"), ("A6", "3"), ("A7", "2"), ("A8", "1"), ("A9", "1"), ("A10", "1"),
        ("B1", "11"), ("B2", "12"), ("B3", "13"), ("B4", "14"), ("B5", "15"), ("B6", "16"),
        ("C1", "33100"), ("C2", "47300"), ("C3", "69000"), ("C4", "102000"), ("C5", "150000"), ("C6", "220000"),
        ("D1", "3"), ("D2", "2"), ("D3", "4"), ("D4", "5"), ("D5", "6"),
        ("E1", "9"), ("E2", "7"), ("E3", "12"), ("E4", "15"), ("E5", "17"),
        ("F1", "11/22/2012"), ("F2", "12/4/2012"), ("F3", "1/21/2013"),
        ("G1", "11/26/2008"), ("G2", "12/4/2008"), ("G3", "1/21/2009"),
        ("H1", "120"), ("H2", "10"), ("H3", "150"), ("H4", "23"), ("H5", "=SUBTOTAL(9,H1:H4)"), ("H6", "=SUBTOTAL(9,H1:H5)"),
        ("I5", "=ROW()*10+COLUMN()"),
    ];
    for (cell, t) in cells {
        let (r, c) = doc::sheet::parse_cell(cell).unwrap();
        wb.set_input(0, r, c, t);
    }
    wb.recalc();
    let e = |f: &str| eval_text(&wb, 0, f);
    for (f, want) in [
        ("SUMSQ(3,4)", "25"), ("GCD(24,36)", "12"), ("LCM(4,6,10)", "60"), ("FACT(5)", "120"), ("COMBIN(8,2)", "28"), ("PERMUT(100,3)", "970200"),
        ("QUOTIENT(-10,3)", "-3"), ("EVEN(1.5)&\" \"&EVEN(-1)&\" \"&ODD(1.5)&\" \"&ODD(2)&\" \"&ODD(-1)", "2 -2 3 3 -1"), ("ISEVEN(-1)", "FALSE"), ("ISODD(5)", "TRUE"),
        ("ATAN2(1,1)", "0.785398163"), ("BASE(7,2)", "111"), ("BASE(255,16,4)", "00FF"), ("DECIMAL(\"FF\",16)", "255"),
        ("DEC2BIN(9,4)", "1001"), ("DEC2BIN(-100)", "1110011100"), ("BIN2DEC(\"1100100\")", "100"), ("BIN2DEC(\"1111111111\")", "-1"), ("DEC2HEX(255)", "FF"), ("HEX2DEC(\"FFFFFFFF9C\")", "-100"),
        ("ROMAN(499)", "CDXCIX"), ("ARABIC(\"MCMXII\")", "1912"),
        ("MODE(5.6,4,4,3,2,4)", "4"), ("GEOMEAN(4,5,8,7,11,4,3)", "5.47698697"), ("HARMEAN(4,5,8,7,11,4,3)", "5.028375962"),
        ("AVEDEV(4,5,6,7,5,4,3)", "1.020408163"), ("DEVSQ(4,5,8,7,11,4,3)", "48"), ("SKEW(3,4,5,2,3,4,5,6,4,7)", "0.359543071"), ("KURT(3,4,5,2,3,4,5,6,4,7)", "-0.151799637"),
        ("COVARIANCE.P(D1:D5,E1:E5)", "5.2"), ("PERCENTRANK(A1:A10,2)", "0.333"), ("PERCENTRANK(A1:A10,4)", "0.555"), ("PERCENTRANK(A1:A10,8)", "0.666"), ("PERCENTRANK(A1:A10,5)", "0.583"),
        ("RANK.AVG(4,A1:A10)", "5"), ("RANK.AVG(1,A1:A10,1)", "2"), ("TRIMMEAN(A1:A10,0.2)", "5.25"),
        ("LOGEST(C1:C6,B1:B6)", "1.463275628"), ("GROWTH(C1:C6,B1:B6,17)", "320196.7184"),
        ("CHAR(65)&UNICHAR(66)&CODE(\"C\")&UNICODE(\"D\")", "AB6768"), ("CLEAN(CHAR(9)&\"Monthly report\"&CHAR(10))", "Monthly report"),
        ("FIXED(1234.567,1)", "1,234.6"), ("FIXED(1234.567,-1)", "1,230"), ("FIXED(-1234.567,-1,TRUE)", "-1230"), ("FIXED(44.332)", "44.33"),
        ("DOLLAR(1234.567,2)", "$1,234.57"), ("DOLLAR(-1234.567,-2)", "($1,200)"), ("NUMBERVALUE(\"2.500,27\",\",\",\".\")", "2500.27"), ("NUMBERVALUE(\"3.5%\")", "0.035"),
        ("T(\"Rainfall\")&T(19)&N(TRUE)", "Rainfall1"), ("TEXTBEFORE(\"Red riding hood's, red hood\",\"hood\")", "Red riding "), ("TEXTAFTER(\"Red riding hood's, red hood\",\"hood\")", "'s, red hood"),
        ("TEXTAFTER(\"a-b-c\",\"-\",-1)", "c"),
        ("TIME(12,0,0)", "0.5"), ("TIME(16,48,10)", "0.700115741"), ("TIMEVALUE(\"2:24 AM\")", "0.1"), ("TIMEVALUE(\"22-Aug-2011 6:35 AM\")", "0.274305556"), ("DATEVALUE(\"8/22/2011\")", "40777"),
        ("WEEKNUM(DATE(2012,3,9))", "10"), ("WEEKNUM(DATE(2012,3,9),2)", "11"), ("ISOWEEKNUM(DATE(2012,3,9))", "10"), ("ISOWEEKNUM(DATE(2021,1,1))", "53"),
        ("YEARFRAC(DATE(2012,1,1),DATE(2012,7,30))", "0.580555556"), ("YEARFRAC(DATE(2012,1,1),DATE(2012,7,30),1)", "0.576502732"), ("YEARFRAC(DATE(2012,1,1),DATE(2012,7,30),3)", "0.578082192"),
        ("DAYS360(DATE(2011,1,1),DATE(2011,12,31))", "360"),
        ("NETWORKDAYS(DATE(2012,10,1),DATE(2013,3,1))", "110"), ("NETWORKDAYS(DATE(2012,10,1),DATE(2013,3,1),F1:F3)", "107"),
        ("WORKDAY(DATE(2008,10,1),151)", "39933"), ("WORKDAY(DATE(2008,10,1),151,G1:G3)", "39938"),
        ("ISLOGICAL(TRUE)", "TRUE"), ("TYPE(\"x\")&TYPE(A1:A2)&TYPE(1)", "2641"), ("ISFORMULA(H5)&ISFORMULA(H4)", "TRUEFALSE"),
        ("ROW(C10)&\" \"&COLUMN(D2)&\" \"&ROWS(C1:E4)&\" \"&COLUMNS(C1:E4)", "10 4 4 3"), ("I5", "59"),
        ("ADDRESS(2,3)", "$C$2"), ("ADDRESS(2,3,2)", "C$2"), ("ADDRESS(2,3,1,TRUE,\"EXCEL SHEET\")", "'EXCEL SHEET'!$C$2"),
        ("H6", "303"), ("SUBTOTAL(1,H1:H4)", "75.75"), ("SUBTOTAL(104,H1:H6)", "150"),
        ("CUMIPMT(0.09/12,360,125000,13,24,0)", "-11135.23213"), ("CUMIPMT(0.09/12,360,125000,1,1,0)", "-937.5"), ("CUMPRINC(0.09/12,360,125000,13,24,0)", "-934.1071234"),
        ("EFFECT(0.0525,4)", "0.053542667"), ("NOMINAL(0.053543,4)", "0.05250032"), ("SLN(30000,7500,10)", "2250"), ("SYD(30000,7500,10,1)", "4090.909091"), ("SYD(30000,7500,10,10)", "409.0909091"),
        ("DDB(2400,300,10*365,1)", "1.315068493"), ("DDB(2400,300,10*12,1,2)", "40"), ("DDB(2400,300,10,1,2)", "480"), ("DDB(2400,300,10,2,1.5)", "306"), ("DDB(2400,300,10,10)", "22.1225472"),
        ("DB(1000000,100000,6,1,7)", "186083.3333"), ("DB(1000000,100000,6,2,7)", "259639.4167"), ("DB(1000000,100000,6,7,7)", "15845.09847"),
        ("PDURATION(0.025,2000,2200)", "3.859866163"), ("RRI(96,10000,11000)", "0.000993307"),
    ] {
        check(f, &e(f), want);
    }
    // Every function the engine knows answers (none comes back #NAME?).
    let mut unknown = Vec::new();
    for name in doc::formula::known() {
        let r = e(&format!("{}()", name));
        if r == "#NAME?" {
            unknown.push(name);
        }
    }
    check("every known function answers", &format!("{:?}", unknown), "[]");
    // The help while typing covers exactly the functions the engine knows.
    let known: std::collections::BTreeSet<&str> = doc::formula::known().collect();
    let helped: std::collections::BTreeSet<&str> = doc::fnhelp::all().map(|h| h.name).collect();
    check("functions with no help", &format!("{:?}", known.difference(&helped).collect::<Vec<_>>()), "[]");
    check("help for functions there aren't", &format!("{:?}", helped.difference(&known).collect::<Vec<_>>()), "[]");
    check("help lines all read", &format!("{}", doc::fnhelp::all().count()), &format!("{}", known.len()));
    check("every kind has functions", &format!("{}", (0..doc::fnhelp::KINDS.len()).all(|k| doc::fnhelp::all().any(|h| h.kind == k))), "true");
    check("names starting VL", &format!("{:?}", doc::fnhelp::starting("vl").iter().map(|h| h.name).collect::<Vec<_>>()), "[\"VLOOKUP\"]");
    check("SUM before SUMIF", &format!("{:?}", doc::fnhelp::starting("sum").iter().map(|h| h.name).take(3).collect::<Vec<_>>()), "[\"SUM\", \"SUMIF\", \"SUMSQ\"]");
    let ctx = |f: &str| format!("{:?}", doc::fnhelp::context(f, f.chars().count()));
    check("typing a name", &ctx("=1+vlo"), "(Some(\"vlo\"), None)");
    check("in a function's second argument", &ctx("=VLOOKUP(A1,B1:C9,"), "(None, Some((\"VLOOKUP\", 2)))");
    check("a cell isn't a name", &ctx("=SUM(A1"), "(None, Some((\"SUM\", 0)))");
    check("inner function wins", &ctx("=IF(SUM(A1:A3,"), "(None, Some((\"SUM\", 1)))");
    check("words in quotes aren't names", &ctx("=IF(A1=\"sum"), "(None, Some((\"IF\", 0)))");
}

/// AutoFill (the fill handle): numbers on their best straight line, dates by days or
/// months, numbered words, day and month names, formulas moved, the rest repeated.
fn filling() {
    use doc::fill::Way;
    let fill = |inputs: &[&str], way: Way, n: u32| -> String {
        let mut wb = Workbook::new();
        let along = matches!(way, Way::Down | Way::Up);
        let start = if matches!(way, Way::Up | Way::Left) { n } else { 0 };
        for (i, t) in inputs.iter().enumerate() {
            let (r, c) = if along { (start + i as u32, 1) } else { (1, start + i as u32) };
            wb.set_input(0, r, c, t);
        }
        wb.recalc();
        let k = inputs.len() as u32;
        let block = if along { (start, 1, start + k - 1, 1) } else { (1, start, 1, start + k - 1) };
        wb.fill(0, block, way, n);
        let cells: Vec<u32> = match way {
            Way::Down | Way::Right => (k..k + n).collect(),
            Way::Up | Way::Left => (0..n).rev().collect(),
        };
        cells.iter().map(|&i| if along { wb.display(0, i, 1) } else { wb.display(0, 1, i) }).collect::<Vec<_>>().join(" ")
    };
    check("fill 1 2 down", &fill(&["1", "2"], Way::Down, 3), "3 4 5");
    check("fill 1 2 4: the line nearest", &fill(&["1", "2", "4"], Way::Down, 2), "5.333333333 6.833333333");
    check("fill one number copies", &fill(&["7"], Way::Down, 2), "7 7");
    check("fill 10 20 right", &fill(&["10", "20"], Way::Right, 2), "30 40");
    check("fill 5 6 up", &fill(&["5", "6"], Way::Up, 3), "4 3 2");
    check("fill a date by days", &fill(&["3/30/2026"], Way::Down, 3), "3/31/2026 4/1/2026 4/2/2026");
    check("fill dates a month apart", &fill(&["1/31/2026", "3/31/2026"], Way::Down, 2), "5/31/2026 7/31/2026");
    check("fill monthly to a short month", &fill(&["12/31/2025", "1/31/2026"], Way::Down, 1), "2/28/2026");
    check("fill numbered words", &fill(&["Item 1"], Way::Down, 2), "Item 2 Item 3");
    check("fill numbered words by 5", &fill(&["Q5", "Q10"], Way::Down, 2), "Q15 Q20");
    check("fill keeps leading zeros", &fill(&["Room 008"], Way::Down, 2), "Room 009 Room 010");
    check("fill day names", &fill(&["Fri"], Way::Down, 3), "Sat Sun Mon");
    check("fill month names by two", &fill(&["January", "March"], Way::Down, 2), "May July");
    check("fill capitals stay", &fill(&["MONDAY"], Way::Down, 1), "TUESDAY");
    check("fill words repeat", &fill(&["yes", "no"], Way::Down, 3), "yes no yes");
    let mut wb = Workbook::new();
    for (cell, t) in [("A1", "2"), ("A2", "3"), ("A3", "4"), ("B1", "=A1*10")] {
        let (r, c) = doc::sheet::parse_cell(cell).unwrap();
        wb.set_input(0, r, c, t);
    }
    wb.recalc();
    wb.fill(0, (0, 1, 0, 1), Way::Down, 2);
    check("fill a formula down", &format!("{} {} {}", wb.edit_text(0, 2, 1), wb.display(0, 1, 1), wb.display(0, 2, 1)), "=A3*10 30 40");
}

/// Sizes, underlines, borders, wrapping, row heights, frozen panes and charts: kept in
/// Excel files, and a chart made from a selection as Excel makes one.
fn styles_panes_charts(out: Option<&str>) {
    use doc::chart::{Chart, Kind};
    let mut wb = Workbook::new();
    for (cell, t) in [
        ("A1", "Month"), ("B1", "Sales"), ("C1", "Costs"),
        ("A2", "Jan"), ("B2", "120"), ("C2", "80"),
        ("A3", "Feb"), ("B3", "150"), ("C3", "95"),
        ("A4", "Mar"), ("B4", "170"), ("C4", "90"),
        ("E1", "A long note that wraps onto more lines"),
    ] {
        let (r, c) = doc::sheet::parse_cell(cell).unwrap();
        wb.set_input(0, r, c, t);
    }
    wb.recalc();
    wb.restyle(0, 0, 0, 0, 2, &|s| {
        s.size = 14;
        s.underline = true;
        s.border = 8;
    });
    wb.restyle(0, 1, 1, 3, 1, &|s| {
        s.strike = true;
        s.border = 15;
    });
    wb.restyle(0, 0, 4, 0, 4, &|s| s.wrap = true);
    wb.sheets[0].heights.insert(6, 40.0);
    wb.sheets[0].freeze = (1, 1);
    let ch = Chart::from_block(&wb, 0, (0, 0, 3, 2), Kind::Column).unwrap();
    check("chart: series named by the top row", &format!("{:?}", ch.series.iter().map(|s| s.name.as_str()).collect::<Vec<_>>()), "[\"Sheet1!$B$1\", \"Sheet1!$C$1\"]");
    check("chart: categories from the left column", &ch.series[0].cats, "Sheet1!$A$2:$A$4");
    check("chart: values", &ch.series[1].vals, "Sheet1!$C$2:$C$4");
    let data = ch.data(&wb, 0);
    check("chart: what it shows", &format!("{:?} {:?}", data.cats, data.series[0].1), "[\"Jan\", \"Feb\", \"Mar\"] [Some(120.0), Some(150.0), Some(170.0)]");
    let mut sc = Chart::from_block(&wb, 0, (1, 1, 3, 2), Kind::Scatter).unwrap();
    sc.trend = true;
    sc.title = String::from("Sales & costs");
    check("scatter: x from the first column", &format!("{} {}", sc.series[0].cats, sc.series[0].vals), "Sheet1!$B$2:$B$4 Sheet1!$C$2:$C$4");
    wb.sheets[0].charts.push(ch.clone());
    wb.sheets[0].charts.push(sc.clone());
    let bytes = doc::xlsx::write(&wb);
    if let Some(o) = out {
        std::fs::write(format!("{}/styles-charts.xlsx", o), &bytes).unwrap();
    }
    let back = doc::xlsx::read(&bytes).unwrap();
    let st = |r: u32, c: u32| back.sheets[0].style(r, c);
    check("size and underline kept", &format!("{} {} {}", st(0, 1).size, st(0, 1).underline, st(0, 1).border), "14 true 8");
    check("strike and all borders kept", &format!("{} {}", st(2, 1).strike, st(2, 1).border), "true 15");
    check("wrapping kept", &format!("{}", st(0, 4).wrap), "true");
    check("row height kept", &format!("{:?}", back.sheets[0].heights.get(&6)), "Some(40.0)");
    check("frozen pane kept", &format!("{:?}", back.sheets[0].freeze), "(1, 1)");
    check("two charts kept", &format!("{}", back.sheets[0].charts.len()), "2");
    let (c0, c1) = (&back.sheets[0].charts[0], &back.sheets[0].charts[1]);
    check("column chart kept", &format!("{:?} {:?} {:?} {}", c0.kind, c0.from, c0.to, c0.legend), &format!("{:?} {:?} {:?} {}", ch.kind, ch.from, ch.to, ch.legend));
    check("column chart's series kept", &format!("{}", c0.series == ch.series), "true");
    check("scatter kept with its trend line and title", &format!("{:?} {} {:?}", c1.kind, c1.trend, c1.title), "Scatter true \"Sales & costs\"");
    // Rows put in above: the charts and their data move down.
    let mut moved = back.clone();
    moved.restructure(0, true, 0, 2);
    check("chart moves with rows put in", &format!("{:?} {}", moved.sheets[0].charts[0].from, moved.sheets[0].charts[0].series[0].vals), "(2, 4) Sheet1!$B$4:$B$6");
    check("chart still shows the same", &format!("{:?}", moved.sheets[0].charts[0].data(&moved, 0).series[0].1), "[Some(120.0), Some(150.0), Some(170.0)]");
}

fn excel_style_sample() -> Vec<u8> {
    let types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/></Types>"#;
    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
    let workbook = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><fileVersion appName="xl" lastEdited="7"/><bookViews><workbookView xWindow="0" yWindow="0"/></bookViews><sheets><sheet name="Budget" sheetId="1" r:id="rId3"/><sheet name="Notes" sheetId="2" r:id="rId1"/></sheets><calcPr calcId="191029"/></workbook>"#;
    let wrels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="/xl/worksheets/sheet1.xml"/><Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/><Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#;
    let shared = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="4" uniqueCount="4"><si><t>Item</t></si><si><r><rPr><b/></rPr><t>Rent</t></r><r><t xml:space="preserve"> and power</t></r></si><si><t>Amount</t></si><si><t>hello &amp; &lt;bye&gt;</t></si></sst>"#;
    let styles = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="2"><font><sz val="11"/><color theme="1"/><name val="Calibri"/></font><font><b/><sz val="11"/><color theme="1"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="5"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/><xf numFmtId="4" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="14" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="10" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"><alignment horizontal="center"/></xf></cellXfs></styleSheet>"#;
    let sheet_budget = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:x14ac="http://schemas.microsoft.com/office/spreadsheetml/2009/9/ac"><dimension ref="A1:C6"/><sheetViews><sheetView tabSelected="1" workbookViewId="0"/></sheetViews><sheetFormatPr defaultRowHeight="15" x14ac:dyDescent="0.25"/><cols><col min="1" max="1" width="18.7109375" customWidth="1"/></cols><sheetData><row r="1" spans="1:3"><c r="A1" s="1" t="s"><v>0</v></c><c r="B1" s="1" t="s"><v>2</v></c></row><row r="2" spans="1:3"><c r="A2" t="s"><v>1</v></c><c r="B2" s="2"><v>1200</v></c><c r="C2"><f t="shared" ref="C2:C3" si="0">B2*12</f><v>14400</v></c></row><row r="3"><c r="B3"><v>100</v></c><c r="C3"><f t="shared" si="0"/><v>1200</v></c></row><row r="4"><c r="B4" s="3"><v>46346</v></c></row><row r="5"><c r="B5" s="4"><v>0.125</v></c></row><row r="6"><c r="B6"><f>_xlfn.XLOOKUP(1,A1:A2,B1:B2)</f><v>99</v></c></row></sheetData><pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/></worksheet>"#;
    let sheet_notes = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="s"><v>3</v></c></row></sheetData></worksheet>"#;
    doc::zip::write(&[
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", rels.as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", wrels.as_bytes()),
        ("xl/sharedStrings.xml", shared.as_bytes()),
        ("xl/styles.xml", styles.as_bytes()),
        ("xl/worksheets/sheet2.xml", sheet_budget.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet_notes.as_bytes()),
    ])
}
