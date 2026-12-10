//! Drawing a spreadsheet chart (src/doc/chart.rs) into a rectangle: on the sheet, and on
//! printed pages. Axes run in round steps (`math::scale`), a trend line is the least-squares
//! line (`math::linalg::line`) with its equation and R², and labels that wouldn't fit are
//! thinned out evenly.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::doc::chart::{Chart, Data, Kind};
use crate::doc::sheet::general;
use crate::font::Face;
use crate::gfx::{rgb, Canvas, Rect};
use crate::math::scale;

/// Office's series colours, in order.
pub const COLOURS: [u32; 8] = [0x4472C4, 0xED7D31, 0xA5A5A5, 0xFFC000, 0x5B9BD5, 0x70AD47, 0x264478, 0x9E480E];
const INK: u32 = rgb(64, 64, 64);
const GRID: u32 = rgb(217, 217, 217);

fn w64(s: &str, face: Face, px: u16) -> i32 {
    crate::font::width(s, face, px)
}

/// `s` cut short with "..." to fit `max` pixels at this size.
fn fit(s: &str, face: Face, px: u16, max: i32) -> String {
    if w64(s, face, px) <= max {
        return String::from(s);
    }
    let chars: Vec<char> = s.chars().collect();
    for n in (0..chars.len()).rev() {
        let t: String = chars[..n].iter().collect::<String>() + "...";
        if w64(&t, face, px) <= max {
            return t;
        }
    }
    String::new()
}

fn label(v: f64, decimals: usize) -> String {
    if decimals == 0 && v.abs() >= 1e15 {
        return general(v);
    }
    let s = format!("{:.*}", decimals, v);
    // Thousands separators on whole parts of 5 digits or more.
    let (int, frac) = s.split_once('.').map_or((s.as_str(), ""), |(a, b)| (a, b));
    let (sign, digits) = int.strip_prefix('-').map_or(("", int), |d| ("-", d));
    let mut grouped = String::new();
    if digits.len() >= 5 {
        for (i, ch) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i) % 3 == 0 {
                grouped.push(',');
            }
            grouped.push(ch);
        }
    } else {
        grouped.push_str(digits);
    }
    if frac.is_empty() { format!("{}{}", sign, grouped) } else { format!("{}{}.{}", sign, grouped, frac) }
}

/// The trend line of a series (x, y pairs): (slope, intercept, R²).
pub fn trend(xs: &[f64], ys: &[f64]) -> Option<(f64, f64, f64)> {
    let (b, a, r) = crate::math::linalg::line(xs, ys)?;
    Some((b, a, r * r))
}

/// "y = 1.5x + 2" with R², as charts write them.
pub fn equation(b: f64, a: f64, r2: f64) -> String {
    let short = |v: f64| {
        let s = format!("{:.4}", v);
        let s = s.trim_end_matches('0').trim_end_matches('.');
        String::from(if s == "-0" { "0" } else { s })
    };
    let sign = if a < 0.0 { "-" } else { "+" };
    format!("y = {}x {} {}   R\u{b2} = {}", short(b), sign, short(a.abs()), short(r2))
}

pub fn draw(c: &mut Canvas, r: Rect, ch: &Chart, d: &Data, selected: bool) {
    c.fill_rect(r.x, r.y, r.w, r.h, rgb(255, 255, 255));
    c.outline_rect(r.x, r.y, r.w, r.h, if selected { rgb(33, 115, 70) } else { rgb(191, 191, 191) });
    if selected {
        c.outline_rect(r.x + 1, r.y + 1, r.w - 2, r.h - 2, rgb(33, 115, 70));
        // Corner handles: dragging the bottom-right one resizes.
        for (hx, hy) in [(r.x, r.y), (r.x + r.w, r.y), (r.x, r.y + r.h), (r.x + r.w, r.y + r.h)] {
            c.fill_rect(hx - 4, hy - 4, 8, 8, rgb(255, 255, 255));
            c.outline_rect(hx - 4, hy - 4, 8, 8, rgb(33, 115, 70));
        }
    }
    let saved = c.clip_rect();
    c.set_clip(intersect(r, saved));
    let px = 13u16;
    let face = Face::Sans;
    let mut top = r.y + 10;
    if !ch.title.is_empty() {
        let tw = w64(&ch.title, Face::SansBold, 17);
        c.text_face((r.x + (r.w - tw) / 2) * 64, top + 17, &ch.title, Face::SansBold, 17, INK);
        top += 30;
    }
    // Legend on the right.
    let mut right = r.x + r.w - 12;
    let names: Vec<String> = if ch.kind == Kind::Pie { d.cats.clone() } else { d.series.iter().map(|s| s.0.clone()).collect() };
    if ch.legend && !names.is_empty() {
        let lw = names.iter().map(|n| w64(n, face, px)).max().unwrap_or(0).min(r.w / 3) + 26;
        let lx = right - lw;
        let n = names.len().min(((r.y + r.h - top - 10) / 20).max(1) as usize);
        let mut ly = top + (r.y + r.h - top - n as i32 * 20) / 2;
        for (i, name) in names.iter().take(n).enumerate() {
            c.fill_rect(lx, ly + 4, 10, 10, COLOURS[i % COLOURS.len()]);
            let name = fit(name, face, px, lw - 20);
            c.text_face((lx + 16) * 64, ly + 13, &name, face, px, INK);
            ly += 20;
        }
        right = lx - 12;
    }
    let plot = Rect::new(r.x + 12, top, (right - r.x - 12).max(20), (r.y + r.h - 10 - top).max(20));
    match ch.kind {
        Kind::Pie => pie(c, plot, d),
        Kind::Scatter => scatter(c, plot, ch, d),
        _ => categories(c, plot, ch, d),
    }
    c.set_clip(saved);
}

fn intersect(a: Rect, b: Rect) -> Rect {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.w).min(b.x + b.w);
    let y1 = (a.y + a.h).min(b.y + b.h);
    Rect::new(x0, y0, (x1 - x0).max(0), (y1 - y0).max(0))
}

/// The value axis's labels down the left of `plot` and its grid lines; returns the area
/// left for the data and how to turn a value into a y (or, across, an x).
fn value_range(d: &Data) -> (f64, f64) {
    let all = d.series.iter().flat_map(|s| s.1.iter().flatten().copied());
    let (lo, hi) = all.fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
    if lo > hi { (0.0, 1.0) } else { (lo, hi) }
}

fn categories(c: &mut Canvas, plot: Rect, ch: &Chart, d: &Data) {
    let px = 12u16;
    let face = Face::Sans;
    let across = ch.kind == Kind::Bar;
    let (lo, hi) = value_range(d);
    let n_ticks = ((if across { plot.w } else { plot.h }) / 40).clamp(3, 10) as usize;
    let (v0, v1, step) = scale::value_axis(lo, hi, n_ticks);
    let dec = scale::decimals(step);
    let ncat = d.cats.len().max(d.series.iter().map(|s| s.1.len()).max().unwrap_or(0)).max(1);
    let labels: Vec<String> = {
        let mut v = Vec::new();
        let mut t = v0;
        while t <= v1 + step * 1e-6 && v.len() < 60 {
            v.push(label(t, dec));
            t += step;
        }
        v
    };
    let lab_w = labels.iter().map(|l| w64(l, face, px)).max().unwrap_or(0);
    let cat_w = d.cats.iter().map(|l| w64(l, face, px)).max().unwrap_or(0);
    // The data's area: room for the value labels on the left (or below), categories below
    // (or on the left).
    let area = if across { Rect::new(plot.x + cat_w.min(plot.w / 3) + 8, plot.y, plot.w - cat_w.min(plot.w / 3) - 8, plot.h - 22) } else { Rect::new(plot.x + lab_w + 8, plot.y, plot.w - lab_w - 8, plot.h - 22) };
    if area.w < 10 || area.h < 10 {
        return;
    }
    let to_px = |v: f64| -> i32 {
        let f = (v - v0) / (v1 - v0);
        if across { area.x + (f * area.w as f64) as i32 } else { area.y + area.h - (f * area.h as f64) as i32 }
    };
    // Grid lines and value labels.
    for (i, l) in labels.iter().enumerate() {
        let v = v0 + step * i as f64;
        let p = to_px(v);
        if across {
            c.fill_rect(p, area.y, 1, area.h, GRID);
            let w = w64(l, face, px);
            c.text_face((p - w / 2) * 64, area.y + area.h + 16, l, face, px, INK);
        } else {
            c.fill_rect(area.x, p, area.w, 1, GRID);
            let w = w64(l, face, px);
            c.text_face((area.x - 6 - w) * 64, p + 5, l, face, px, INK);
        }
    }
    let base = to_px(0.0f64.clamp(v0, v1));
    // Category labels, thinned so they don't run into each other.
    let slot = (if across { area.h } else { area.w }) as f64 / ncat as f64;
    // Across (a bar chart), the first category is at the bottom, as Excel draws it.
    let place = |i: usize| if across { ncat - 1 - i } else { i };
    let every = if across { scale::label_every(ncat, 14.0, 4.0, area.h as f64) } else { scale::label_every(ncat, cat_w as f64, 8.0, area.w as f64) };
    for (i, l) in d.cats.iter().enumerate().step_by(every) {
        let mid = (slot * (place(i) as f64 + 0.5)) as i32;
        let w = w64(l, face, px);
        if across {
            let y = area.y + mid;
            let l = fit(l, face, px, area.x - plot.x - 4);
            let w = w64(&l, face, px);
            c.text_face((area.x - 6 - w) * 64, y + 5, &l, face, px, INK);
        } else {
            c.text_face((area.x + mid - w / 2) * 64, area.y + area.h + 16, l, face, px, INK);
        }
    }
    let ns = d.series.len().max(1);
    for (k, (_, vals, _)) in d.series.iter().enumerate() {
        let col = COLOURS[k % COLOURS.len()];
        match ch.kind {
            Kind::Column | Kind::Bar => {
                // A group per category: the bars take 60% of it.
                let group = slot * 0.6;
                let bw = (group / ns as f64).max(1.0);
                for (i, v) in vals.iter().enumerate() {
                    let Some(v) = v else { continue };
                    let start = if across { slot * place(i) as f64 + (slot + group) / 2.0 - bw * (k + 1) as f64 } else { slot * i as f64 + (slot - group) / 2.0 + bw * k as f64 };
                    let p = to_px(*v);
                    let (a, b) = (p.min(base), p.max(base));
                    if across {
                        c.fill_rect(a, area.y + start as i32, (b - a).max(1), (bw as i32 - 1).max(1), col);
                    } else {
                        c.fill_rect(area.x + start as i32, a, (bw as i32 - 1).max(1), (b - a).max(1), col);
                    }
                }
            }
            Kind::Line | Kind::Area => {
                let pts: Vec<(usize, (i32, i32))> = vals.iter().enumerate().filter_map(|(i, v)| v.map(|v| (i, (area.x + (slot * (i as f64 + 0.5)) as i32, to_px(v))))).collect();
                if ch.kind == Kind::Area {
                    let light = crate::gfx::mix(col, 0xFFFFFF, 90);
                    for w in pts.windows(2) {
                        let ((_, a), (_, b)) = (w[0], w[1]);
                        c.triangle([a, b, (b.0, base)], light);
                        c.triangle([a, (b.0, base), (a.0, base)], light);
                    }
                }
                // Lines join neighbours only (a gap where a number is missing).
                let mut run: Vec<(i32, i32)> = Vec::new();
                let mut last = None;
                for &(i, p) in &pts {
                    if last.is_some_and(|l| l + 1 != i) && !run.is_empty() {
                        c.stroke_alpha(&run, 1, col, 255);
                        run.clear();
                    }
                    run.push(p);
                    last = Some(i);
                }
                c.stroke_alpha(&run, 1, col, 255);
                if ch.kind == Kind::Line {
                    for &(_, p) in &pts {
                        c.circle(p.0, p.1, 3, col);
                    }
                }
            }
            _ => {}
        }
        if ch.trend {
            let (xs, ys): (Vec<f64>, Vec<f64>) = vals.iter().enumerate().filter_map(|(i, v)| v.map(|v| (i as f64, v))).unzip();
            if let Some((b, a, _)) = trend(&xs, &ys) {
                let at = |i: f64| {
                    let s = (slot * ((if across { ncat as f64 - 1.0 - i } else { i }) + 0.5)) as i32;
                    let v = to_px(a + b * i);
                    if across { (v, area.y + s) } else { (area.x + s, v) }
                };
                let (p, q) = (at(0.0), at(ncat as f64 - 1.0));
                c.line_thick(p.0, p.1, q.0, q.1, 2, crate::gfx::mix(col, 0, 60));
            }
        }
    }
    // The axis line at zero (or the bottom).
    if across {
        c.fill_rect(base, area.y, 1, area.h, rgb(166, 166, 166));
    } else {
        c.fill_rect(area.x, base, area.w, 1, rgb(166, 166, 166));
    }
}

fn scatter(c: &mut Canvas, plot: Rect, ch: &Chart, d: &Data) {
    let px = 12u16;
    let face = Face::Sans;
    // x values: the series' own, or 1, 2, 3 ... when there are none.
    let pts: Vec<Vec<(f64, f64)>> = d
        .series
        .iter()
        .map(|(_, ys, xs)| ys.iter().enumerate().filter_map(|(i, y)| {
            let x = if xs.iter().all(|x| x.is_none()) { Some(i as f64 + 1.0) } else { xs.get(i).copied().flatten() };
            Some((x?, (*y)?))
        }).collect())
        .collect();
    let all: Vec<(f64, f64)> = pts.iter().flatten().copied().collect();
    if all.is_empty() {
        return;
    }
    let (xlo, xhi) = all.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.0), b.max(p.0)));
    let (ylo, yhi) = all.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.1), b.max(p.1)));
    let (x0, x1, xs) = scale::value_axis(xlo, xhi, (plot.w / 70).clamp(3, 10) as usize);
    let (y0, y1, ys) = scale::value_axis(ylo, yhi, (plot.h / 40).clamp(3, 10) as usize);
    let (xd, yd) = (scale::decimals(xs), scale::decimals(ys));
    let ylabels: Vec<String> = (0..=libm::round((y1 - y0) / ys) as usize).map(|i| label(y0 + ys * i as f64, yd)).collect();
    let lab_w = ylabels.iter().map(|l| w64(l, face, px)).max().unwrap_or(0);
    let eq_h = if ch.trend { 16 * pts.len().min(4) as i32 + 4 } else { 0 };
    let area = Rect::new(plot.x + lab_w + 8, plot.y, plot.w - lab_w - 8, plot.h - 22 - eq_h);
    if area.w < 10 || area.h < 10 {
        return;
    }
    let to = |x: f64, y: f64| (area.x + ((x - x0) / (x1 - x0) * area.w as f64) as i32, area.y + area.h - ((y - y0) / (y1 - y0) * area.h as f64) as i32);
    for (i, l) in ylabels.iter().enumerate() {
        let (_, py) = to(x0, y0 + ys * i as f64);
        c.fill_rect(area.x, py, area.w, 1, GRID);
        let w = w64(l, face, px);
        c.text_face((area.x - 6 - w) * 64, py + 5, l, face, px, INK);
    }
    let nx = libm::round((x1 - x0) / xs) as usize;
    let every = scale::label_every(nx + 1, w64(&label(x1, xd), face, px) as f64, 10.0, area.w as f64);
    for i in (0..=nx).step_by(every) {
        let x = x0 + xs * i as f64;
        let (pxx, _) = to(x, y0);
        let l = label(x, xd);
        let w = w64(&l, face, px);
        c.fill_rect(pxx, area.y + area.h, 1, 4, rgb(166, 166, 166));
        c.text_face((pxx - w / 2) * 64, area.y + area.h + 16, &l, face, px, INK);
    }
    c.fill_rect(area.x, area.y + area.h, area.w, 1, rgb(166, 166, 166));
    c.fill_rect(area.x, area.y, 1, area.h, rgb(166, 166, 166));
    let mut eq_y = area.y + area.h + 36;
    for (k, p) in pts.iter().enumerate() {
        let col = COLOURS[k % COLOURS.len()];
        for &(x, y) in p {
            let (a, b) = to(x, y);
            c.circle(a, b, 3, col);
        }
        if ch.trend {
            let (xs, ys): (Vec<f64>, Vec<f64>) = p.iter().copied().unzip();
            if let Some((b, a, r2)) = trend(&xs, &ys) {
                let (lo, hi) = xs.iter().fold((f64::MAX, f64::MIN), |(l, h), &x| (l.min(x), h.max(x)));
                let (p0, p1) = (to(lo, a + b * lo), to(hi, a + b * hi));
                c.line_thick(p0.0, p0.1, p1.0, p1.1, 2, crate::gfx::mix(col, 0, 60));
                let eq = equation(b, a, r2);
                c.text_face((area.x + 4) * 64, eq_y, &eq, face, px, col);
                eq_y += 16;
            }
        }
    }
}

fn pie(c: &mut Canvas, plot: Rect, d: &Data) {
    let Some((_, vals, _)) = d.series.first() else { return };
    let vals: Vec<f64> = vals.iter().map(|v| v.unwrap_or(0.0).max(0.0)).collect();
    let total: f64 = vals.iter().sum();
    if total <= 0.0 {
        return;
    }
    let rad = (plot.w.min(plot.h) / 2 - 18).max(8);
    let (cx, cy) = (plot.x + plot.w / 2, plot.y + plot.h / 2);
    // Slices clockwise from twelve o'clock, as fans of thin triangles.
    let mut a0 = -core::f64::consts::FRAC_PI_2;
    for (i, v) in vals.iter().enumerate() {
        let a1 = a0 + v / total * core::f64::consts::TAU;
        let col = COLOURS[i % COLOURS.len()];
        let steps = (libm::ceil((a1 - a0) * rad as f64 / 4.0) as usize).max(1);
        let at = |a: f64| (cx + (libm::cos(a) * rad as f64) as i32, cy + (libm::sin(a) * rad as f64) as i32);
        for k in 0..steps {
            let (s, e) = (a0 + (a1 - a0) * k as f64 / steps as f64, a0 + (a1 - a0) * (k + 1) as f64 / steps as f64);
            c.triangle([(cx, cy), at(s), at(e)], col);
        }
        // Its share, inside the slice when there's room.
        if v / total >= 0.04 {
            let mid = (a0 + a1) / 2.0;
            let pct = format!("{:.0}%", v / total * 100.0);
            let (lx, ly) = (cx + (libm::cos(mid) * rad as f64 * 0.65) as i32, cy + (libm::sin(mid) * rad as f64 * 0.65) as i32);
            let w = w64(&pct, Face::SansBold, 13);
            c.text_face((lx - w / 2) * 64, ly + 5, &pct, Face::SansBold, 13, rgb(255, 255, 255));
        }
        a0 = a1;
    }
}
