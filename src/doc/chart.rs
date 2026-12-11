//! Charts on a sheet: column, bar, line, area, pie and scatter (x-y) charts of ranges of
//! cells, each series a reference like Sheet1!$B$2:$B$9, so a chart follows its numbers as
//! they change. Made from a selection as Excel would (the first row or column of words
//! names the series and the categories), and kept in Excel files as Excel keeps them
//! (DrawingML: xl/drawings and xl/charts).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::sheet::{col_name, Value, Workbook};
use super::xml::{attr, escape, local, Ev, Reader};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    #[default]
    Column,
    Bar,
    Line,
    Area,
    Pie,
    Scatter,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Column, Kind::Bar, Kind::Line, Kind::Area, Kind::Pie, Kind::Scatter];
    pub fn name(self) -> &'static str {
        match self {
            Kind::Column => "Column",
            Kind::Bar => "Bar",
            Kind::Line => "Line",
            Kind::Area => "Area",
            Kind::Pie => "Pie",
            Kind::Scatter => "Scatter (x-y)",
        }
    }
}

/// One series: its name (a reference to the cell holding it, or the name itself in quotes),
/// its categories or x values, and its values. Empty strings: none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Series {
    pub name: String,
    pub cats: String,
    pub vals: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chart {
    pub kind: Kind,
    pub title: String,
    pub series: Vec<Series>,
    /// The cells it covers: top-left (row, col) and bottom-right (row, col), exclusive.
    pub from: (u32, u32),
    pub to: (u32, u32),
    /// A straight line fitted to each series (least squares), with its equation and R².
    pub trend: bool,
    pub legend: bool,
}

/// What a chart shows, read from the cells: category labels and, for each series, its name,
/// values (None where a cell holds no number) and x values (scatter charts).
#[derive(Clone, Debug, Default)]
pub struct Data {
    pub cats: Vec<String>,
    pub series: Vec<(String, Vec<Option<f64>>, Vec<Option<f64>>)>,
}

/// "Sheet1!$A$1:$B$3" or "'My sheet'!A1" -> (sheet index, r0, c0, r1, c1).
pub fn range_of(wb: &Workbook, here: usize, f: &str) -> Option<(usize, u32, u32, u32, u32)> {
    let f = f.trim().trim_start_matches('=');
    let (sheet, cells) = match f.rfind('!') {
        Some(i) => {
            let name = f[..i].trim_matches('\'').replace("''", "'");
            (wb.sheets.iter().position(|s| s.name.eq_ignore_ascii_case(&name))?, &f[i + 1..])
        }
        None => (here, f),
    };
    let clean: String = cells.chars().filter(|&c| c != '$').collect();
    let (a, b) = clean.split_once(':').unwrap_or((&clean, &clean));
    let (r0, c0) = super::sheet::parse_cell(a)?;
    let (r1, c1) = super::sheet::parse_cell(b)?;
    Some((sheet, r0.min(r1), c0.min(c1), r0.max(r1), c0.max(c1)))
}

fn values(wb: &Workbook, here: usize, f: &str) -> Vec<Value> {
    let Some((s, r0, c0, r1, c1)) = range_of(wb, here, f) else { return Vec::new() };
    let mut out = Vec::new();
    // (A whole column would be a million cells: only as far as the sheet is used.)
    let last = wb.sheets[s].extent().map_or(0, |e| e.0);
    for r in r0..=r1.min(last.max(r0)) {
        for c in c0..=c1.min(c0 + 500) {
            out.push(wb.value(s, r, c));
        }
    }
    out
}

/// A reference to a block, as charts write them: Sheet1!$A$2:$A$9 (quoted when needed).
pub fn reference(wb: &Workbook, s: usize, r0: u32, c0: u32, r1: u32, c1: u32) -> String {
    let name = &wb.sheets[s].name;
    let plain = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !name.chars().next().is_some_and(|c| c.is_ascii_digit());
    let sheet = if plain { name.clone() } else { format!("'{}'", name.replace('\'', "''")) };
    let one = |r: u32, c: u32| format!("${}${}", col_name(c), r + 1);
    if (r0, c0) == (r1, c1) {
        format!("{}!{}", sheet, one(r0, c0))
    } else {
        format!("{}!{}:{}", sheet, one(r0, c0), one(r1, c1))
    }
}

impl Chart {
    /// What the chart shows now.
    pub fn data(&self, wb: &Workbook, here: usize) -> Data {
        let mut d = Data::default();
        let num = |v: &Value| match v {
            Value::Num(n) => Some(*n),
            _ => None,
        };
        for (i, ser) in self.series.iter().enumerate() {
            let name = if ser.name.starts_with('"') {
                String::from(ser.name.trim_matches('"'))
            } else if ser.name.is_empty() {
                format!("Series {}", i + 1)
            } else {
                values(wb, here, &ser.name).first().map(|v| v.as_text()).filter(|t| !t.is_empty()).unwrap_or_else(|| format!("Series {}", i + 1))
            };
            let vals: Vec<Option<f64>> = values(wb, here, &ser.vals).iter().map(num).collect();
            let xs: Vec<Option<f64>> = if self.kind == Kind::Scatter && !ser.cats.is_empty() { values(wb, here, &ser.cats).iter().map(num).collect() } else { Vec::new() };
            if i == 0 && self.kind != Kind::Scatter {
                d.cats = if ser.cats.is_empty() {
                    (1..=vals.len()).map(|k| format!("{}", k)).collect()
                } else {
                    values(wb, here, &ser.cats).iter().map(|v| match v {
                        Value::Num(n) => {
                            // Dates and numbers as the cells show them.
                            match range_of(wb, here, &ser.cats) {
                                Some((s, r0, c0, _, _)) => wb.sheets[s].style(r0, c0).fmt.show(*n),
                                None => super::sheet::general(*n),
                            }
                        }
                        v => v.as_text(),
                    }).collect()
                };
            }
            d.series.push((name, vals, xs));
        }
        d
    }

    /// A chart of the selected block (r0, c0, r1, c1) as Excel would make it: a top row of
    /// words (or an empty top-left cell) names the series, a left column of words (or dates)
    /// holds the categories, and each remaining column is a series (each row, when the block
    /// is wider than tall). None when there are no numbers in it.
    pub fn from_block(wb: &Workbook, s: usize, block: (u32, u32, u32, u32), kind: Kind) -> Option<Chart> {
        let (r0, c0, r1, c1) = block;
        let sh = wb.sheets.get(s)?;
        let is_num = |r: u32, c: u32| matches!(wb.value(s, r, c), Value::Num(_)) && !sh.style(r, c).fmt.is_date();
        let has_nums = (r0..=r1).any(|r| (c0..=c1).any(|c| is_num(r, c)));
        if !has_nums {
            return None;
        }
        // Headings: a top row with no plain numbers (dates count as words), a left column
        // likewise.
        let top_words = r1 > r0 && (c0..=c1).all(|c| !is_num(r0, c));
        let left_words = c1 > c0 && (r0 + top_words as u32..=r1).all(|r| !is_num(r, c0));
        let (dr0, dc0) = (r0 + top_words as u32, c0 + left_words as u32);
        if dr0 > r1 || dc0 > c1 {
            return None;
        }
        // Series go down the columns unless the block is wider than it is tall.
        let by_cols = kind == Kind::Scatter || (r1 - dr0) >= (c1 - dc0);
        let mut series = Vec::new();
        if kind == Kind::Scatter {
            // x from the first column of numbers, then a series per further column; with
            // words down the left (or a single column) x is 1, 2, 3 ... as in Excel.
            let xc = if left_words || dc0 == c1 { None } else { Some(dc0) };
            let first_y = if xc.is_some() { dc0 + 1 } else { dc0 };
            for c in first_y..=c1 {
                let cats = xc.map_or(String::new(), |xc| reference(wb, s, dr0, xc, r1, xc));
                series.push(Series { name: if top_words { reference(wb, s, r0, c, r0, c) } else { String::new() }, cats, vals: reference(wb, s, dr0, c, r1, c) });
            }
        } else if by_cols {
            for c in dc0..=c1 {
                series.push(Series {
                    name: if top_words { reference(wb, s, r0, c, r0, c) } else { String::new() },
                    cats: if left_words { reference(wb, s, dr0, c0, r1, c0) } else { String::new() },
                    vals: reference(wb, s, dr0, c, r1, c),
                });
            }
        } else {
            for r in dr0..=r1 {
                series.push(Series {
                    name: if left_words { reference(wb, s, r, c0, r, c0) } else { String::new() },
                    cats: if top_words { reference(wb, s, r0, dc0, r0, c1) } else { String::new() },
                    vals: reference(wb, s, r, dc0, r, c1),
                });
            }
        }
        if kind == Kind::Pie {
            series.truncate(1);
        }
        // A title: the series' name when there's one series, else none.
        let title = if series.len() == 1 && top_words { wb.value(s, r0, if by_cols { dc0 } else { c0 }).as_text() } else { String::new() };
        // Put it to the right of the data, 8 columns wide and 15 rows tall.
        let from = (r0, c1 + 2);
        Some(Chart { kind, title, legend: series.len() > 1 || kind == Kind::Pie, series, from, to: (r0 + 15, c1 + 10), trend: false })
    }
}

// ---- Excel's chart files --------------------------------------------------------------

const C_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const A_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn str_ref(tag: &str, f: &str) -> String {
    if f.is_empty() {
        return String::new();
    }
    format!("<c:{0}><c:strRef><c:f>{1}</c:f></c:strRef></c:{0}>", tag, escape(f))
}
fn num_ref(tag: &str, f: &str) -> String {
    if f.is_empty() {
        return String::new();
    }
    format!("<c:{0}><c:numRef><c:f>{1}</c:f></c:numRef></c:{0}>", tag, escape(f))
}

/// xl/charts/chartN.xml for a chart.
pub fn chart_xml(ch: &Chart) -> String {
    let mut x = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<c:chartSpace xmlns:c=\"{}\" xmlns:a=\"{}\" xmlns:r=\"{}\"><c:roundedCorners val=\"0\"/><c:chart>", C_NS, A_NS, R_NS);
    if !ch.title.is_empty() {
        x += &format!("<c:title><c:tx><c:rich><a:bodyPr/><a:p><a:r><a:t>{}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val=\"0\"/></c:title><c:autoTitleDeleted val=\"0\"/>", escape(&ch.title));
    } else {
        x += "<c:autoTitleDeleted val=\"1\"/>";
    }
    x += "<c:plotArea><c:layout/>";
    let (open, close) = match ch.kind {
        Kind::Column => ("<c:barChart><c:barDir val=\"col\"/><c:grouping val=\"clustered\"/><c:varyColors val=\"0\"/>", "<c:gapWidth val=\"150\"/><c:axId val=\"10\"/><c:axId val=\"20\"/></c:barChart>"),
        Kind::Bar => ("<c:barChart><c:barDir val=\"bar\"/><c:grouping val=\"clustered\"/><c:varyColors val=\"0\"/>", "<c:gapWidth val=\"150\"/><c:axId val=\"10\"/><c:axId val=\"20\"/></c:barChart>"),
        Kind::Line => ("<c:lineChart><c:grouping val=\"standard\"/><c:varyColors val=\"0\"/>", "<c:marker val=\"1\"/><c:axId val=\"10\"/><c:axId val=\"20\"/></c:lineChart>"),
        Kind::Area => ("<c:areaChart><c:grouping val=\"standard\"/><c:varyColors val=\"0\"/>", "<c:axId val=\"10\"/><c:axId val=\"20\"/></c:areaChart>"),
        Kind::Pie => ("<c:pieChart><c:varyColors val=\"1\"/>", "<c:firstSliceAng val=\"0\"/></c:pieChart>"),
        Kind::Scatter => ("<c:scatterChart><c:scatterStyle val=\"lineMarker\"/><c:varyColors val=\"0\"/>", "<c:axId val=\"10\"/><c:axId val=\"20\"/></c:scatterChart>"),
    };
    x += open;
    for (i, s) in ch.series.iter().enumerate() {
        x += &format!("<c:ser><c:idx val=\"{0}\"/><c:order val=\"{0}\"/>", i);
        if s.name.starts_with('"') {
            x += &format!("<c:tx><c:v>{}</c:v></c:tx>", escape(s.name.trim_matches('"')));
        } else {
            x += &str_ref("tx", &s.name);
        }
        if ch.kind == Kind::Scatter {
            // Points only (no joining lines), as a set of measurements is shown.
            x += "<c:spPr><a:ln w=\"19050\"><a:noFill/></a:ln></c:spPr><c:marker><c:symbol val=\"circle\"/><c:size val=\"6\"/></c:marker>";
        }
        if ch.trend && ch.kind != Kind::Pie {
            x += "<c:trendline><c:trendlineType val=\"linear\"/><c:dispRSqr val=\"1\"/><c:dispEq val=\"1\"/></c:trendline>";
        }
        if ch.kind == Kind::Scatter {
            x += &num_ref("xVal", &s.cats);
            x += &num_ref("yVal", &s.vals);
            x += "<c:smooth val=\"0\"/>";
        } else {
            x += &str_ref("cat", &s.cats);
            x += &num_ref("val", &s.vals);
            if ch.kind == Kind::Line {
                x += "<c:smooth val=\"0\"/>";
            }
        }
        x += "</c:ser>";
    }
    x += close;
    let gridlines = "<c:majorGridlines/>";
    match ch.kind {
        Kind::Pie => {}
        Kind::Scatter => {
            x += &format!("<c:valAx><c:axId val=\"10\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"b\"/><c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"20\"/><c:crosses val=\"autoZero\"/></c:valAx>");
            x += &format!("<c:valAx><c:axId val=\"20\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"l\"/>{}<c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"10\"/><c:crosses val=\"autoZero\"/></c:valAx>", gridlines);
        }
        _ => {
            let (cat_pos, val_pos) = if ch.kind == Kind::Bar { ("l", "b") } else { ("b", "l") };
            x += &format!("<c:catAx><c:axId val=\"10\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"{}\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"20\"/><c:crosses val=\"autoZero\"/><c:auto val=\"1\"/><c:lblAlgn val=\"ctr\"/><c:lblOffset val=\"100\"/></c:catAx>", cat_pos);
            x += &format!("<c:valAx><c:axId val=\"20\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"{}\"/>{}<c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"10\"/><c:crosses val=\"autoZero\"/><c:crossBetween val=\"between\"/></c:valAx>", val_pos, gridlines);
        }
    }
    x += "</c:plotArea>";
    if ch.legend {
        x += "<c:legend><c:legendPos val=\"r\"/><c:overlay val=\"0\"/></c:legend>";
    }
    x += "<c:plotVisOnly val=\"1\"/><c:dispBlanksAs val=\"gap\"/></c:chart></c:chartSpace>";
    x
}

/// xl/drawings/drawingN.xml placing a sheet's charts (chart k is relationship rId{k+1}).
pub fn drawing_xml(charts: &[Chart]) -> String {
    let mut x = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<xdr:wsDr xmlns:xdr=\"http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing\" xmlns:a=\"{}\">", A_NS);
    for (k, ch) in charts.iter().enumerate() {
        let pt = |tag: &str, (r, c): (u32, u32)| format!("<xdr:{0}><xdr:col>{1}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{2}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:{0}>", tag, c, r);
        x += "<xdr:twoCellAnchor>";
        x += &pt("from", ch.from);
        x += &pt("to", ch.to);
        x += &format!("<xdr:graphicFrame macro=\"\"><xdr:nvGraphicFramePr><xdr:cNvPr id=\"{0}\" name=\"Chart {1}\"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/></xdr:xfrm><a:graphic><a:graphicData uri=\"{2}\"><c:chart xmlns:c=\"{2}\" xmlns:r=\"{3}\" r:id=\"rId{1}\"/></a:graphicData></a:graphic></xdr:graphicFrame><xdr:clientData/></xdr:twoCellAnchor>", k + 2, k + 1, C_NS, R_NS);
    }
    x += "</xdr:wsDr>";
    x
}

/// The charts placed by a drawing part: (relationship id, from, to).
pub fn read_drawing(data: &[u8]) -> Vec<(String, (u32, u32), (u32, u32))> {
    let mut out = Vec::new();
    let mut r = Reader::new(data);
    let (mut from, mut to) = ((0u32, 0u32), (0u32, 0u32));
    let mut part = "";
    let mut field = "";
    while let Some(ev) = r.next() {
        match ev {
            Ev::Start { name, attrs, .. } => match local(name) {
                "twoCellAnchor" | "oneCellAnchor" => {
                    from = (0, 0);
                    to = (0, 0);
                }
                "from" => part = "from",
                "to" => part = "to",
                "col" | "row" => field = if local(name) == "col" { "col" } else { "row" },
                "chart" => {
                    if let Some(id) = attrs.iter().find(|(k, _)| k.ends_with(":id") || *k == "id").map(|(_, v)| v.clone()) {
                        // A one-cell anchor has no end: make it 8 by 15.
                        if to == (0, 0) {
                            to = (from.0 + 15, from.1 + 8);
                        }
                        out.push((id, from, to));
                    }
                }
                _ => {}
            },
            Ev::Text(t) => {
                if let Ok(v) = t.trim().parse::<u32>() {
                    let p = if part == "from" { &mut from } else if part == "to" { &mut to } else { continue };
                    match field {
                        "col" => p.1 = v,
                        "row" => p.0 = v,
                        _ => {}
                    }
                }
            }
            Ev::End(name) => match local(name) {
                "from" | "to" => part = "",
                "col" | "row" => field = "",
                _ => {}
            },
        }
    }
    out
}

/// A chart part, read back: kind, title, series, trend line, legend. Kinds Theos doesn't
/// draw come in as the nearest one it does (a doughnut as a pie, the rest as lines).
pub fn read_chart(data: &[u8]) -> Option<Chart> {
    let mut ch = Chart::default();
    let mut r = Reader::new(data);
    let mut kind: Option<Kind> = None;
    let mut path: Vec<String> = Vec::new();
    let mut ser: Option<Series> = None;
    let mut in_title = false;
    let mut title = String::new();
    while let Some(ev) = r.next() {
        match ev {
            Ev::Start { name, attrs, empty } => {
                let n = local(name);
                match n {
                    "barChart" | "bar3DChart" => kind = kind.or(Some(Kind::Column)),
                    "barDir" if attr(&attrs, "val") == Some("bar") => {
                        if kind == Some(Kind::Column) {
                            kind = Some(Kind::Bar);
                        }
                    }
                    "lineChart" | "line3DChart" | "radarChart" | "stockChart" => kind = kind.or(Some(Kind::Line)),
                    "areaChart" | "area3DChart" => kind = kind.or(Some(Kind::Area)),
                    "pieChart" | "pie3DChart" | "doughnutChart" | "ofPieChart" => kind = kind.or(Some(Kind::Pie)),
                    "scatterChart" | "bubbleChart" => kind = kind.or(Some(Kind::Scatter)),
                    "ser" => ser = Some(Series::default()),
                    "trendline" => ch.trend = true,
                    "legend" => ch.legend = true,
                    "title" if path.last().is_some_and(|p| p == "chart") => in_title = true,
                    _ => {}
                }
                if !empty {
                    path.push(String::from(n));
                }
            }
            Ev::Text(t) => {
                let last = path.last().map(|s| s.as_str()).unwrap_or("");
                if in_title && last == "t" {
                    title.push_str(&t);
                }
                if let Some(s) = &mut ser {
                    let inside = |tag: &str| path.iter().any(|p| p == tag);
                    if last == "f" {
                        if inside("tx") {
                            s.name = String::from(t.trim());
                        } else if inside("cat") || inside("xVal") {
                            s.cats = String::from(t.trim());
                        } else if inside("val") || inside("yVal") {
                            s.vals = String::from(t.trim());
                        }
                    } else if last == "v" && inside("tx") && !inside("strRef") && s.name.is_empty() {
                        s.name = format!("\"{}\"", t.trim());
                    }
                }
            }
            Ev::End(name) => {
                let n = local(name);
                if n == "ser" {
                    if let Some(s) = ser.take() {
                        if !s.vals.is_empty() {
                            ch.series.push(s);
                        }
                    }
                }
                if n == "title" {
                    in_title = false;
                }
                path.pop();
            }
        }
    }
    ch.kind = kind?;
    ch.title = title;
    (!ch.series.is_empty()).then_some(ch)
}

/// A one-line description, for the editor and for reading aloud: "Column chart of B2:B9".
pub fn describe(ch: &Chart) -> String {
    let what = ch.series.first().map(|s| s.vals.rsplit('!').next().unwrap_or("").replace('$', "")).unwrap_or_default();
    let more = if ch.series.len() > 1 { format!(" and {} more series", ch.series.len() - 1) } else { String::new() };
    format!("{} chart of {}{}", ch.kind.name(), what, more)
}
