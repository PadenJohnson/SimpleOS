//! The Printers app: which printers are plugged in, how Theos talks to each one, whether it
//! prints in colour and on what paper, its status, and a test page. Printers Theos can't use
//! say why, in plain words.
//!
//! Printer-scanners have a Scan tab beside Print, with every choice in view as a row of
//! buttons: a photo or a document, the glass or the document feeder (one side or both), colour
//! or black and white, the quality, the size, and where it goes (Photos as pictures, or
//! Documents as one PDF). Documents from the glass take a page at a time ("Scan next page",
//! then "Save document"); the last page scanned shows under the list of printers.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::gfx::{rgb, text_width, Canvas, Rect, Size};
use crate::lan::{WifiNet, WifiView};
use crate::print::{Lang, Paper, PrinterId};
use crate::scan::{Area, Caps, Settings, Source};
use crate::textfield::{TextEvent, TextField};

const INK: u32 = rgb(28, 32, 40);
const DIM: u32 = rgb(106, 112, 124);
const ACCENT: u32 = rgb(142, 68, 173);
const GOOD: u32 = rgb(30, 140, 70);
const BAD: u32 = rgb(200, 60, 50);
const CHIP: u32 = rgb(236, 238, 243);
const WIFI_ROW: i32 = 52;

/// What the app shows about one printer.
pub struct PrinterView {
    pub id: PrinterId,
    pub name: String,
    pub make: String,
    pub lang: Option<Lang>,
    pub problem: Option<&'static str>,
    pub color: bool,
    pub papers: Vec<Paper>,
    /// From the printer itself (driverless printers): "Ready", "Out of paper", ...
    pub status: Option<String>,
    /// Its scanner, if it has one.
    pub scanner: Option<Caps>,
    /// Ink or toner (driverless printers): name, percent full (None: it can't tell), colour.
    pub markers: Vec<(String, Option<u8>, u32)>,
    /// A network printer's address on the local network.
    pub address: Option<String>,
}

/// The local network, for the strip at the top of the app.
pub struct NetView {
    pub on: bool,
    /// Where it stands, in words, and whether that's "working".
    pub status: String,
    pub working: bool,
    /// Wi-Fi hardware in the computer that Theos has no driver for yet.
    pub wifi: Vec<String>,
    /// The computer's Wi-Fi, when Theos has a driver for it.
    pub wifi_view: Option<WifiView>,
}

/// The scan under way or just finished, for the app to show.
pub struct ScanView<'a> {
    pub id: PrinterId,
    /// The scanner is working.
    pub busy: bool,
    /// Pages of a document waiting to be saved (scanned from the glass, a page at a time).
    pub pages: usize,
    /// Pages scanned in the scan under way.
    pub scanned: u32,
    /// The last page scanned, small.
    pub preview: Option<&'a crate::image::Image>,
    /// Where the last scan went ("Photos, “2026-12-01 Scans”").
    pub saved: Option<&'a str>,
}

pub enum PrintersAction {
    None,
    Redraw,
    TestPage(PrinterId),
    /// Switch the local network (printers in the house) on or off.
    Network(bool),
    /// Ask the network again who's there.
    LookAgain,
    /// The Wi-Fi panel was opened (the network goes on, over the Wi-Fi).
    WifiOpen,
    /// Look round for Wi-Fi networks again.
    WifiLook,
    /// Join this Wi-Fi network, with this password (None: open, or saved).
    WifiJoin(Vec<u8>, Option<String>),
    WifiForget(Vec<u8>),
    /// Go back to the cable.
    UseCable,
    /// Start a scan; `to_pdf`: the pages become one PDF in Documents.
    Scan(PrinterId, Settings, bool),
    /// The next page of the document on the glass.
    ScanMore,
    SaveDocument,
    Discard,
    Cancel,
}

/// A photo or a document: picks sensible choices for the rest.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Photo,
    Document,
}

/// The choices on the Scan tab.
#[derive(Clone, Copy)]
struct Choice {
    kind: Kind,
    source: Source,
    color: bool,
    /// Into `scan::qualities` for the source.
    quality: usize,
    area: Area,
    pdf: bool,
}

/// Something that can be clicked on the Scan tab.
#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Kind(Kind),
    Source(Source),
    Color(bool),
    Quality(usize),
    Area(Area),
    Pdf(bool),
}

pub struct PrintersApp {
    selected: usize,
    /// The Scan tab is showing (printer-scanners).
    scan_tab: bool,
    choice: Option<Choice>,
    /// The Wi-Fi panel is open; the network picked in it (by name); its password as typed;
    /// whether the password shows as typed (else as dots); and what went wrong, if something
    /// did.
    wifi_open: bool,
    wifi_pick: Option<Vec<u8>>,
    password: Option<TextField>,
    show_password: bool,
    pub wifi_msg: Option<String>,
}

/// Bars for a Wi-Fi signal (dBm): 1 to 4.
fn bars(signal: i8) -> usize {
    match signal {
        s if s >= -55 => 4,
        s if s >= -67 => 3,
        s if s >= -78 => 2,
        _ => 1,
    }
}

fn draw_bars(c: &mut Canvas, x: i32, y: i32, n: usize, col: u32) {
    for k in 0..4 {
        let h = 5 + 4 * k as i32;
        c.fill_rect(x + 7 * k as i32, y + 17 - h, 5, h, if k < n { col } else { rgb(214, 218, 226) });
    }
}

fn draw_lock(c: &mut Canvas, x: i32, y: i32, col: u32) {
    c.outline_rect(x + 2, y, 7, 7, col);
    c.outline_rect(x + 3, y + 1, 5, 6, col);
    c.round_rect(x, y + 6, 11, 9, 2, col);
}

/// Printer status words from IPP printer-state-reasons.
pub fn status_text(state: u32, reasons: &[String]) -> String {
    let mut words: Vec<&str> = Vec::new();
    for r in reasons {
        let r = r.trim_end_matches("-error").trim_end_matches("-warning").trim_end_matches("-report");
        let w = match r {
            "media-empty" | "media-needed" => "Out of paper",
            "media-jam" => "Paper jam",
            "toner-low" | "marker-supply-low" => "Low on ink or toner",
            "toner-empty" | "marker-supply-empty" => "Out of ink or toner",
            "door-open" | "cover-open" => "A door or cover is open",
            "offline" => "Offline",
            "paused" => "Paused",
            _ => continue,
        };
        if !words.contains(&w) {
            words.push(w);
        }
    }
    if !words.is_empty() {
        return words.join(", ");
    }
    String::from(match state {
        4 => "Printing",
        5 => "Needs attention",
        _ => "Ready",
    })
}

fn printer_icon(c: &mut Canvas, x: i32, y: i32, ok: bool) {
    let col = if ok { ACCENT } else { rgb(150, 156, 166) };
    c.round_rect(x, y, 44, 44, 10, col);
    c.fill_rect(x + 14, y + 8, 16, 9, rgb(255, 255, 255));
    c.round_rect(x + 7, y + 16, 30, 14, 3, rgb(255, 255, 255));
    c.fill_rect(x + 13, y + 25, 18, 2, col);
    c.fill_rect(x + 14, y + 29, 16, 9, rgb(255, 255, 255));
}

fn source_label(s: Source) -> &'static str {
    match s {
        Source::Glass => "Glass",
        Source::Feeder => "Document feeder",
        Source::BothSides => "Feeder, both sides",
    }
}

/// The choices for a photo or a document on this scanner.
fn preset(caps: &Caps, kind: Kind) -> Choice {
    let sources = caps.sources();
    let source = match kind {
        Kind::Photo => sources.first().copied().unwrap_or(Source::Glass),
        Kind::Document => if sources.contains(&Source::Feeder) { Source::Feeder } else { sources.first().copied().unwrap_or(Source::Glass) },
    };
    let src = caps.source(source);
    let qualities = crate::scan::qualities(&src.resolutions);
    let quality = qualities.iter().position(|&(n, _)| n == "Good").unwrap_or(0);
    let areas = caps.areas(source);
    let area = match kind {
        Kind::Photo => areas[0],
        Kind::Document => *areas.iter().find(|a| matches!(a, Area::Letter | Area::A4)).unwrap_or(&areas[0]),
    };
    Choice { kind, source, color: kind == Kind::Photo && src.color, quality, area, pdf: kind == Kind::Document || !caps.jpeg }
}

impl Choice {
    /// Keep the choices to what the scanner can do (after the source changed).
    fn fit(&mut self, caps: &Caps) {
        let src = caps.source(self.source);
        self.color &= src.color;
        if !src.gray {
            self.color = true;
        }
        self.quality = self.quality.min(crate::scan::qualities(&src.resolutions).len() - 1);
        let areas = caps.areas(self.source);
        if !areas.contains(&self.area) {
            self.area = areas[0];
        }
        if !caps.jpeg {
            self.pdf = true;
        }
    }

    fn settings(&self, caps: &Caps) -> Settings {
        let src = caps.source(self.source);
        let qualities = crate::scan::qualities(&src.resolutions);
        let dpi = qualities[self.quality.min(qualities.len() - 1)].1;
        Settings { source: self.source, color: self.color, dpi, area: self.area, pdf: !caps.jpeg }
    }
}

impl PrintersApp {
    pub fn new() -> PrintersApp {
        PrintersApp { selected: 0, scan_tab: false, choice: None, wifi_open: false, wifi_pick: None, password: None, show_password: false, wifi_msg: None }
    }

    fn list_w(r: Rect) -> i32 {
        if r.w < 760 { (r.w * 3 / 10).clamp(190, 330) } else { (r.w * 2 / 5).clamp(250, 330) }
    }
    fn card(r: Rect, i: usize) -> Rect {
        Rect::new(r.x + 16, r.y + 76 + i as i32 * 74, Self::list_w(r) - 32, 66)
    }
    fn test_btn(r: Rect) -> Rect {
        let x = r.x + Self::list_w(r) + 24;
        Rect::new(x, r.y + r.h - 64, 220, 44)
    }
    /// The Print and Scan tabs, beside the printer's name.
    fn tabs(r: Rect) -> (Rect, Rect) {
        let right = r.x + r.w - 24;
        (Rect::new(right - 214, r.y + 68, 100, 38), Rect::new(right - 106, r.y + 68, 106, 38))
    }
    /// Where the details (or the scan choices) start.
    fn content_y(r: Rect, _tabs: bool) -> i32 {
        r.y + 124
    }
    /// The buttons along the bottom of the Scan tab: (main, second, third).
    fn scan_buttons(r: Rect) -> (Rect, Rect, Rect) {
        let x = r.x + Self::list_w(r) + 24;
        let room = r.x + r.w - 16 - x;
        let (w1, w2, w3, gap, h) = if room >= 482 {
            (170, 196, 96, 10, 44)
        } else if room >= 430 {
            (150, 176, 88, 8, 40)
        } else {
            (140, 166, 84, 8, 40)
        };
        let y = r.y + r.h - h - 16;
        (Rect::new(x, y, w1, h), Rect::new(x + w1 + gap, y, w2, h), Rect::new(x + w1 + w2 + 2 * gap, y, w3, h))
    }

    fn selected<'a>(&self, printers: &'a [PrinterView]) -> Option<&'a PrinterView> {
        printers.get(self.selected.min(printers.len().saturating_sub(1)))
    }

    /// Whether the Scan tab's choices are what's showing for this printer.
    fn shows_scan(&self, p: &PrinterView) -> bool {
        p.scanner.is_some() && (self.scan_tab || p.lang.is_none())
    }

    fn choice(&self, caps: &Caps) -> Choice {
        let mut c = self.choice.unwrap_or_else(|| preset(caps, Kind::Photo));
        c.fit(caps);
        c
    }

    /// The rows of choices: each row's label and its buttons.
    /// The rows of choices, roomy if they fit above the buttons, otherwise packed closer with
    /// shorter words (small windows, small screens).
    fn scan_rows(&self, r: Rect, caps: &Caps, tabs: bool) -> Vec<(&'static str, i32, Vec<(Rect, Hit, String, bool)>)> {
        let roomy = self.scan_rows_with(r, caps, tabs, false);
        let bottom = roomy.iter().flat_map(|(_, _, items)| items.iter().map(|(b, _, _, _)| b.y + b.h)).max().unwrap_or(0);
        if bottom + 30 <= Self::scan_buttons(r).0.y { roomy } else { self.scan_rows_with(r, caps, tabs, true) }
    }

    fn scan_rows_with(&self, r: Rect, caps: &Caps, tabs: bool, compact: bool) -> Vec<(&'static str, i32, Vec<(Rect, Hit, String, bool)>)> {
        let ch = self.choice(caps);
        let (label_w, pad, gap, chip_h, pitch, wrap) = if compact { (84, 18, 6, 30, 35, 33) } else { (92, 26, 8, 34, 42, 38) };
        let x0 = r.x + Self::list_w(r) + 24 + label_w;
        let right = r.x + r.w - 16;
        let mut y = Self::content_y(r, tabs) - if compact { 6 } else { 0 };
        let src = caps.source(ch.source);
        let mut rows = Vec::new();
        let mut row = |label: &'static str, items: Vec<(Hit, String, bool)>| {
            let mut x = x0;
            let mut v = Vec::new();
            let top = y;
            for (hit, text, on) in items {
                let w = text_width(&text, Size::Small, true) + pad;
                if x + w > right && x > x0 {
                    // Too narrow: carry on below.
                    x = x0;
                    y += wrap;
                }
                v.push((Rect::new(x, y, w, chip_h), hit, text, on));
                x += w + gap;
            }
            rows.push((label, top, v));
            y += pitch;
        };
        let source_label = |s: Source| match (s, compact) {
            (Source::Feeder, true) => "Feeder",
            (Source::BothSides, true) => "Both sides",
            _ => source_label(s),
        };
        row("Scan", [(Kind::Photo, "A photo"), (Kind::Document, "A document")].iter().map(|&(k, t)| (Hit::Kind(k), String::from(t), ch.kind == k)).collect());
        let sources = caps.sources();
        if sources.len() > 1 {
            row("From", sources.iter().map(|&s| (Hit::Source(s), String::from(source_label(s)), ch.source == s)).collect());
        }
        let mut colours = Vec::new();
        if src.color {
            colours.push((Hit::Color(true), String::from("Colour"), ch.color));
        }
        if src.gray {
            colours.push((Hit::Color(false), String::from("Black and white"), !ch.color));
        }
        row("Colour", colours);
        let q = crate::scan::qualities(&src.resolutions);
        row("Quality", q.iter().enumerate().map(|(i, &(n, _))| (Hit::Quality(i), String::from(n), ch.quality == i)).collect());
        let area_label = |a: Area| match (a, compact) {
            (Area::Whole, true) => "Whole",
            (Area::Photo, true) => "4 x 6",
            _ => a.label(),
        };
        row("Size", caps.areas(ch.source).iter().map(|&a| (Hit::Area(a), String::from(area_label(a)), ch.area == a)).collect());
        let mut saves = Vec::new();
        if caps.jpeg {
            saves.push((Hit::Pdf(false), String::from(if compact { "Photos" } else { "Photos (pictures)" }), !ch.pdf));
        }
        saves.push((Hit::Pdf(true), String::from(if compact { "Documents (PDF)" } else { "Documents (PDF)" }), ch.pdf));
        row("Save to", saves);
        rows
    }

    /// The local network's switch and its "Look again", at the top right.
    fn net_buttons(r: Rect, on: bool) -> (Rect, Option<Rect>) {
        let w = if on { 150 } else { 210 };
        let switch = Rect::new(r.x + r.w - 18 - w, r.y + 16, w, 36);
        (switch, on.then(|| Rect::new(switch.x - 118, r.y + 16, 110, 36)))
    }

    /// The Wi-Fi button, left of the network's other buttons (when Theos can use the Wi-Fi).
    fn wifi_button(r: Rect, on: bool) -> Rect {
        let (switch, again) = Self::net_buttons(r, on);
        Rect::new(again.unwrap_or(switch).x - 100, r.y + 16, 92, 36)
    }

    pub fn draw(&self, c: &mut Canvas, r: Rect, printers: &[PrinterView], scan: Option<&ScanView>, net: &NetView) {
        self.draw_main(c, r, printers, scan, net);
        if self.wifi_open {
            if let Some(v) = &net.wifi_view {
                self.draw_wifi(c, r, v);
            }
        }
    }

    fn draw_main(&self, c: &mut Canvas, r: Rect, printers: &[PrinterView], scan: Option<&ScanView>, net: &NetView) {
        c.fill_rect(r.x, r.y, r.w, r.h, rgb(250, 250, 252));
        c.text(r.x + 22, r.y + 20, "Printers", Size::Large, true, INK);
        // The local network: its switch, and where it stands.
        let (switch, again) = Self::net_buttons(r, net.on);
        c.round_rect(switch.x, switch.y, switch.w, switch.h, 10, if net.on { ACCENT } else { CHIP });
        c.text_centered(switch.x + switch.w / 2, switch.y + 9, if net.on { "Network: on" } else { "Find network printers" }, Size::Small, true, if net.on { rgb(255, 255, 255) } else { INK });
        let wifi = net.wifi_view.as_ref().map(|v| (Self::wifi_button(r, net.on), v));
        if let Some((b, v)) = &wifi {
            let joined = v.active && v.networks.iter().any(|n| n.connected);
            c.round_rect(b.x, b.y, b.w, b.h, 10, if joined { rgb(236, 226, 244) } else { CHIP });
            let n = if joined { v.networks.iter().find(|n| n.connected).map_or(4, |n| bars(n.signal)) } else { 0 };
            draw_bars(c, b.x + 14, b.y + 9, n, ACCENT);
            c.text(b.x + 48, b.y + 9, "Wi-Fi", Size::Small, true, INK);
        }
        if let Some(b) = again {
            c.round_rect(b.x, b.y, b.w, b.h, 10, CHIP);
            c.text_centered(b.x + b.w / 2, b.y + 9, "Look again", Size::Small, false, INK);
            let right = wifi.as_ref().map_or(b.x, |w| w.0.x);
            let left = r.x + 170;
            let room = right - 16 - left;
            if room > 120 {
                let text = crate::photos::ellipsize(&net.status, room - 16, Size::Small, false);
                let tw = text_width(&text, Size::Small, false);
                c.circle(right - 22 - tw, r.y + 34, 4, if net.working { GOOD } else { rgb(200, 120, 20) });
                c.text(right - 14 - tw, r.y + 25, &text, Size::Small, false, DIM);
            }
        }
        if printers.is_empty() {
            self.draw_none(c, r, net);
            return;
        }
        let lw = Self::list_w(r);
        c.fill_rect(r.x + lw, r.y + 64, 1, r.h - 64, rgb(224, 228, 234));
        let mut list_end = r.y + 76;
        for (i, p) in printers.iter().enumerate() {
            let b = Self::card(r, i);
            if b.y + b.h > r.y + r.h {
                break;
            }
            list_end = b.y + b.h;
            let sel = i == self.selected.min(printers.len() - 1);
            c.round_rect(b.x, b.y, b.w, b.h, 12, if sel { rgb(236, 226, 244) } else { rgb(255, 255, 255) });
            printer_icon(c, b.x + 12, b.y + 11, p.lang.is_some() || p.scanner.is_some());
            let name = crate::photos::ellipsize(&p.name, b.w - 80, Size::Small, true);
            c.text(b.x + 68, b.y + 12, &name, Size::Small, true, INK);
            let busy = scan.is_some_and(|s| s.id == p.id && s.busy);
            let (st, col) = match (p.lang, &p.status) {
                _ if busy => (String::from("Scanning..."), rgb(200, 120, 20)),
                (None, _) if p.scanner.is_some() => (String::from("Ready to scan"), GOOD),
                (None, _) => (String::from("Can't be used"), BAD),
                (Some(_), Some(s)) => (s.clone(), if s == "Ready" { GOOD } else { rgb(200, 120, 20) }),
                (Some(_), None) if p.scanner.is_some() => (String::from("Ready to print and scan"), GOOD),
                (Some(_), None) => (String::from("Ready"), GOOD),
            };
            c.circle(b.x + 74, b.y + 44, 4, col);
            c.text(b.x + 84, b.y + 35, &crate::photos::ellipsize(&st, b.w - 96, Size::Small, false), Size::Small, false, DIM);
        }
        let Some(p) = self.selected(printers) else { return };
        let scan = scan.filter(|s| s.id == p.id);
        // The last page scanned, under the list.
        if let Some(s) = scan {
            self.draw_preview(c, r, list_end + 20, s);
        }
        // Details.
        let x = r.x + lw + 24;
        let w = r.x + r.w - x - 24;
        let tabs = p.lang.is_some() && p.scanner.is_some();
        c.text(x, r.y + 76, &crate::photos::ellipsize(&p.name, if tabs { w - 226 } else { w }, Size::Medium, true), Size::Medium, true, INK);
        if tabs {
            let (tp, ts) = Self::tabs(r);
            for (b, label, on) in [(tp, "Print", !self.scan_tab), (ts, "Scan", self.scan_tab)] {
                c.round_rect(b.x, b.y, b.w, b.h, 10, if on { ACCENT } else { CHIP });
                c.text_centered(b.x + b.w / 2, b.y + 9, label, Size::Small, true, if on { rgb(255, 255, 255) } else { INK });
            }
        }
        if self.shows_scan(p) {
            self.draw_scan(c, r, p, scan, tabs);
            return;
        }
        let mut y = Self::content_y(r, tabs);
        // Details stop above the test page button (small windows show fewer).
        let limit = Self::test_btn(r).y - 8;
        let row = |c: &mut Canvas, y: &mut i32, label: &str, value: &str| {
            let n = crate::docshell::wrap_lines(value, w - 150, 3).len().max(1) as i32;
            if *y + 22 * n > limit {
                *y = limit;
                return;
            }
            c.text(x, *y, label, Size::Small, true, DIM);
            for (k, l) in crate::docshell::wrap_lines(value, w - 150, 3).iter().enumerate() {
                c.text(x + 150, *y + k as i32 * 22, l, Size::Small, false, INK);
            }
            *y += 22 * crate::docshell::wrap_lines(value, w - 150, 3).len().max(1) as i32 + 14;
        };
        if !p.make.is_empty() {
            row(c, &mut y, "Made by", &p.make);
        }
        let connected = match p.id {
            PrinterId::Test => "Test printer (jobs go to the serial port)",
            PrinterId::TestScanner => "Test scanner (built in)",
            PrinterId::Usb(_) => "By USB cable",
            PrinterId::Net(_) => "Over the local network",
        };
        let connected = match &p.address {
            Some(a) => format!("{} (at {})", connected, a),
            None => String::from(connected),
        };
        row(c, &mut y, "Connected", &connected);
        if let Some(s) = &p.scanner {
            row(c, &mut y, "Scanner", &format!("{} (see Scan)", s.describe()));
        }
        match p.lang {
            Some(l) => {
                row(c, &mut y, "Theos prints with", l.describe());
                row(c, &mut y, "Colour", if p.color { "Yes" } else { "Black and white" });
                let papers: Vec<&str> = p.papers.iter().map(|q| q.name()).collect();
                row(c, &mut y, "Paper", &papers.join(", "));
                if let Some(s) = &p.status {
                    row(c, &mut y, "Status", s);
                }
                if !p.markers.is_empty() && y + 26 <= limit {
                    self.draw_markers(c, x, y, w, &p.markers[..p.markers.len().min(((limit - y) / 26) as usize)]);
                }
                crate::docshell::button(c, Self::test_btn(r), "Print a test page", true, ACCENT);
                for (k, l) in crate::docshell::wrap_lines("Prints a page of colours and words to check it works.", w - 236, 2).iter().enumerate() {
                    c.text(x + 236, Self::test_btn(r).y + 2 + k as i32 * 20, l, Size::Small, false, DIM);
                }
            }
            None => {
                let msg = p.problem.unwrap_or("Theos can't use this printer.");
                let lines = crate::docshell::wrap_lines(msg, w - 40, 5);
                let bh = lines.len() as i32 * 22 + 32;
                c.round_rect(x, y, w, bh, 10, rgb(252, 236, 234));
                for (k, l) in lines.iter().enumerate() {
                    c.text(x + 18, y + 16 + k as i32 * 22, l, Size::Small, false, rgb(130, 40, 30));
                }
                y += bh + 18;
                for (k, l) in crate::docshell::wrap_lines("Tip: printers that say \"AirPrint\", \"Mopria\" or \"IPP Everywhere\" on the box, and laser printers with PCL or PostScript, work with Theos.", w, 3).iter().enumerate() {
                    c.text(x, y + k as i32 * 22, l, Size::Small, false, DIM);
                }
            }
        }
    }

    /// Ink and toner: a bar for each cartridge, in its colour.
    fn draw_markers(&self, c: &mut Canvas, x: i32, mut y: i32, w: i32, markers: &[(String, Option<u8>, u32)]) {
        c.text(x, y, "Ink and toner", Size::Small, true, DIM);
        let bar_x = x + 150 + 110;
        let bar_w = (w - 150 - 110 - 60).clamp(60, 200);
        for (name, level, color) in markers.iter().take(8) {
            c.text(x + 150, y, &crate::photos::ellipsize(name, 104, Size::Small, false), Size::Small, false, INK);
            c.round_rect(bar_x, y + 4, bar_w, 14, 7, rgb(228, 231, 236));
            match level {
                Some(l) => {
                    let fill = (bar_w * *l as i32 / 100).max(if *l > 0 { 14 } else { 0 });
                    if fill > 0 {
                        c.round_rect(bar_x, y + 4, fill, 14, 7, *color);
                    }
                    let low = *l <= 15;
                    c.text(bar_x + bar_w + 10, y, &format!("{}%", l), Size::Small, low, if low { BAD } else { DIM });
                }
                None => {
                    c.text(bar_x + bar_w + 10, y, "?", Size::Small, false, DIM);
                }
            }
            y += 26;
        }
    }

    /// The last page scanned (and where it went), in the left column.
    fn draw_preview(&self, c: &mut Canvas, r: Rect, y: i32, s: &ScanView) {
        let x = r.x + 16;
        let w = Self::list_w(r) - 32;
        let room = r.y + r.h - 16 - y;
        if room < 120 {
            return;
        }
        let Some(img) = s.preview else {
            if let Some(saved) = s.saved {
                for (k, l) in crate::docshell::wrap_lines(saved, w, 3).iter().enumerate() {
                    c.text(x, y + k as i32 * 20, l, Size::Small, false, DIM);
                }
            }
            return;
        };
        c.text(x, y, if s.pages > 0 { "Document so far" } else { "Last scan" }, Size::Small, true, DIM);
        let note_h = if s.saved.is_some() || s.pages > 0 { 46 } else { 0 };
        let box_h = room - 30 - note_h;
        let (tw, th) = crate::image::fit(img.w, img.h, w as usize, box_h.max(20) as usize);
        let small = img.shrink_to_fit(tw, th);
        let ix = x + (w - small.w as i32) / 2;
        let iy = y + 28;
        c.round_rect(ix - 4, iy - 4, small.w as i32 + 8, small.h as i32 + 8, 6, rgb(226, 230, 236));
        c.draw_image(&small, ix, iy);
        let ny = iy + small.h as i32 + 12;
        if s.pages > 0 {
            let t = format!("{} page{} waiting to be saved", s.pages, if s.pages == 1 { "" } else { "s" });
            c.text(x, ny, &t, Size::Small, false, INK);
        } else if let Some(saved) = s.saved {
            for (k, l) in crate::docshell::wrap_lines(saved, w, 2).iter().enumerate() {
                c.text(x, ny + k as i32 * 20, l, Size::Small, false, DIM);
            }
        }
    }

    fn draw_scan(&self, c: &mut Canvas, r: Rect, p: &PrinterView, scan: Option<&ScanView>, tabs: bool) {
        let Some(caps) = &p.scanner else { return };
        let ch = self.choice(caps);
        let x = r.x + Self::list_w(r) + 24;
        let w = r.x + r.w - x - 24;
        let rows = self.scan_rows(r, caps, tabs);
        let mut end = Self::content_y(r, tabs);
        for (label, y, items) in &rows {
            c.text(x, y + items.first().map_or(8, |b| b.0.h / 2 - 9), label, Size::Small, true, DIM);
            for (b, _, text, on) in items {
                c.round_rect(b.x, b.y, b.w, b.h, 9, if *on { ACCENT } else { CHIP });
                c.text_centered(b.x + b.w / 2, b.y + b.h / 2 - 9, text, Size::Small, true, if *on { rgb(255, 255, 255) } else { INK });
            }
            // The chosen quality's resolution, beside its buttons.
            if *label == "Quality" {
                if let Some((b, _, _, _)) = items.last() {
                    let s = ch.settings(caps);
                    c.text(b.x + b.w + 10, b.y + b.h / 2 - 9, &format!("{} dpi", s.dpi), Size::Small, false, DIM);
                }
            }
            end = items.iter().map(|(b, _, _, _)| b.y + b.h + 8).max().unwrap_or(y + 42);
        }
        // What to do with the paper.
        let busy = scan.is_some_and(|s| s.busy);
        let pages = scan.map_or(0, |s| s.pages);
        let hint = if busy {
            match scan.map_or(0, |s| s.scanned) {
                0 => String::from("Scanning..."),
                n => format!("Scanning... {} page{} so far.", n, if n == 1 { "" } else { "s" }),
            }
        } else if pages > 0 {
            format!("Put page {} on the glass and scan it, or save the document.", pages + 1)
        } else {
            String::from(match (ch.source, ch.kind) {
                (Source::Glass, Kind::Photo) => "Put the photo face down on the glass.",
                (Source::Glass, Kind::Document) => "Put the first page face down on the glass.",
                _ => "Put the pages face up in the document feeder.",
            })
        };
        let (b1, b2, b3) = Self::scan_buttons(r);
        // As much of the hint as fits between the choices and the buttons.
        let room = ((b1.y - 6 - end) / 20).clamp(0, 2) as usize;
        for (k, l) in crate::docshell::wrap_lines(&hint, w, 2).iter().take(room).enumerate() {
            c.text(x, end + k as i32 * 20, l, Size::Small, false, if busy { rgb(200, 120, 20) } else { DIM });
        }
        if busy {
            crate::docshell::button(c, b1, "Scanning...", false, ACCENT);
            crate::docshell::button(c, b2, "Cancel", false, ACCENT);
        } else if pages > 0 {
            crate::docshell::button(c, b1, "Scan next page", true, ACCENT);
            crate::docshell::button(c, b2, &format!("Save document ({})", pages), true, GOOD);
            crate::docshell::button(c, b3, "Discard", false, ACCENT);
        } else {
            let label = match (ch.kind, ch.source) {
                (Kind::Photo, _) => "Scan the photo",
                (Kind::Document, Source::Glass) => "Scan first page",
                _ => "Scan the pages",
            };
            crate::docshell::button(c, b1, label, true, ACCENT);
        }
    }

    fn draw_none(&self, c: &mut Canvas, r: Rect, net: &NetView) {
        let x = r.x + 40;
        let mut y = r.y + 90;
        printer_icon(c, x, y, false);
        c.text(x + 64, y + 10, if net.on { "No printer has been found yet" } else { "No printer is connected" }, Size::Medium, true, INK);
        y += 76;
        for (k, s) in ["1.  Plug the printer's USB cable into this computer.", "2.  Turn the printer on.", "3.  It shows up here after a few seconds."].iter().enumerate() {
            c.text(x, y + k as i32 * 30, s, Size::Small, false, INK);
        }
        y += 104;
        // A printer on the home network instead.
        let mut lines = Vec::new();
        if net.on {
            lines.push(String::from("Or a printer on your home network: one on the same network as this computer (by Wi-Fi or by cable) shows up here by itself once it's switched on and awake."));
        } else if net.wifi_view.is_some() {
            lines.push(String::from("Or, for a printer on your home network (a Wi-Fi printer too): choose \"Wi-Fi\" above and join the house's Wi-Fi network, or plug a network cable from this computer into the router and choose \"Find network printers\"."));
            lines.push(String::from("Theos then talks to the printers and scanners in the house and to nothing else: it has no way to reach the internet."));
        } else {
            lines.push(String::from("Or, for a printer on your home network (a Wi-Fi printer too): plug a network cable from this computer into the router and choose \"Find network printers\" above."));
            lines.push(String::from("Theos then talks to the printers and scanners in the house and to nothing else: it has no way to reach the internet."));
        }
        for w in &net.wifi {
            lines.push(format!("This computer's own Wi-Fi ({}) isn't supported yet, so it needs the cable.", w));
        }
        for l in lines {
            for l in crate::docshell::wrap_lines(&l, r.w - 80, 3) {
                c.text(x, y, &l, Size::Small, false, INK);
                y += 22;
            }
            y += 6;
        }
        y += 18;
        c.text(x, y, "Printers and scanners that work with Theos", Size::Small, true, INK);
        y += 30;
        let kinds = [
            "Driverless printers: \"AirPrint\", \"Mopria\" or \"IPP Everywhere\" (most printers made since 2016, from HP, Canon, Epson, Brother and others).",
            "HP and other printers that speak PCL (most LaserJets and many DeskJets and OfficeJets).",
            "Laser printers with PCL 6 or PostScript: Brother, Kyocera, Lexmark, Ricoh, Xerox, Samsung, Konica Minolta, Canon imageCLASS.",
            "Printer-scanners that scan driverless (\"AirScan\", \"Mopria Scan\" or eSCL): scanning shows up in the printer's Scan tab.",
        ];
        let w = r.w - 80;
        for k in kinds {
            for l in crate::docshell::wrap_lines(k, w - 20, 3) {
                c.text(x + 16, y, &l, Size::Small, false, DIM);
                y += 22;
            }
            y += 8;
        }
    }

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect, printers: &[PrinterView], scan: Option<&ScanView>, net: &NetView) -> PrintersAction {
        if let (true, Some(v)) = (self.wifi_open, &net.wifi_view) {
            if Self::wifi_panel(r).contains(x, y) {
                return self.wifi_press(x, y, r, v);
            }
            // (A click beside the panel closes it.)
            self.wifi_open = false;
            if y > r.y + 60 {
                return PrintersAction::Redraw;
            }
        }
        if net.wifi_view.is_some() && Self::wifi_button(r, net.on).contains(x, y) {
            self.wifi_open = true;
            self.wifi_msg = None;
            return PrintersAction::WifiOpen;
        }
        let (switch, again) = Self::net_buttons(r, net.on);
        if switch.contains(x, y) {
            return PrintersAction::Network(!net.on);
        }
        if again.is_some_and(|b| b.contains(x, y)) {
            return PrintersAction::LookAgain;
        }
        for i in 0..printers.len() {
            if Self::card(r, i).contains(x, y) {
                if self.selected != i {
                    self.choice = None;
                }
                self.selected = i;
                return PrintersAction::Redraw;
            }
        }
        let Some(p) = self.selected(printers) else { return PrintersAction::None };
        let tabs = p.lang.is_some() && p.scanner.is_some();
        if tabs {
            let (tp, ts) = Self::tabs(r);
            if tp.contains(x, y) || ts.contains(x, y) {
                self.scan_tab = ts.contains(x, y);
                return PrintersAction::Redraw;
            }
        }
        if self.shows_scan(p) {
            let Some(caps) = &p.scanner else { return PrintersAction::None };
            let scan = scan.filter(|s| s.id == p.id);
            let busy = scan.is_some_and(|s| s.busy);
            let pages = scan.map_or(0, |s| s.pages);
            let (b1, b2, b3) = Self::scan_buttons(r);
            if busy {
                return if b2.contains(x, y) { PrintersAction::Cancel } else { PrintersAction::None };
            }
            if pages > 0 {
                if b1.contains(x, y) {
                    return PrintersAction::ScanMore;
                }
                if b2.contains(x, y) {
                    return PrintersAction::SaveDocument;
                }
                if b3.contains(x, y) {
                    return PrintersAction::Discard;
                }
            } else if b1.contains(x, y) {
                let ch = self.choice(caps);
                return PrintersAction::Scan(p.id, ch.settings(caps), ch.pdf);
            }
            // The choices stay put while a document is half scanned.
            if pages > 0 {
                return PrintersAction::None;
            }
            let hit = self.scan_rows(r, caps, tabs).into_iter().flat_map(|(_, _, items)| items).find(|(b, _, _, _)| b.contains(x, y)).map(|(_, h, _, _)| h);
            let Some(hit) = hit else { return PrintersAction::None };
            let mut ch = self.choice(caps);
            match hit {
                Hit::Kind(k) => ch = preset(caps, k),
                Hit::Source(s) => ch.source = s,
                Hit::Color(on) => ch.color = on,
                Hit::Quality(i) => ch.quality = i,
                Hit::Area(a) => ch.area = a,
                Hit::Pdf(on) => ch.pdf = on,
            }
            ch.fit(caps);
            self.choice = Some(ch);
            return PrintersAction::Redraw;
        }
        if p.lang.is_some() && Self::test_btn(r).contains(x, y) {
            return PrintersAction::TestPage(p.id);
        }
        PrintersAction::None
    }

    // ---- the Wi-Fi panel ---------------------------------------------------------------

    fn wifi_panel(r: Rect) -> Rect {
        let w = (r.w - 40).min(620);
        let h = (r.h - 76).min(600);
        Rect::new(r.x + (r.w - w) / 2, r.y + 62, w, h)
    }

    /// Where things go in the panel: Done, Look again, the first row of networks, how many
    /// rows fit, and the top of the part below them.
    fn wifi_layout(p: Rect) -> (Rect, Rect, i32, usize, i32) {
        let done = Rect::new(p.x + p.w - 98, p.y + 14, 84, 34);
        let look = Rect::new(done.x - 124, p.y + 14, 116, 34);
        let bottom = p.y + p.h - 176;
        let top = p.y + 86;
        (done, look, top, ((bottom - 8 - top) / WIFI_ROW).max(0) as usize, bottom)
    }

    fn wifi_row(p: Rect, top: i32, k: usize) -> Rect {
        Rect::new(p.x + 14, top + k as i32 * WIFI_ROW, p.w - 28, WIFI_ROW - 4)
    }

    /// The picked network's part: the password box and Show, Join, Forget, and "Use the
    /// cable".
    fn wifi_controls(p: Rect, bottom: i32) -> (Rect, Rect, Rect, Rect, Rect) {
        let field = Rect::new(p.x + 20, bottom + 26, p.w - 40 - 96, 38);
        let show = Rect::new(field.x + field.w + 8, bottom + 26, 88, 38);
        let join = Rect::new(p.x + 20, bottom + 76, 120, 38);
        let forget = Rect::new(join.x + join.w + 10, bottom + 76, 120, 38);
        let cable = Rect::new(p.x + p.w - 20 - 170, bottom + 126, 170, 36);
        (field, show, join, forget, cable)
    }

    fn picked<'a>(&self, v: &'a WifiView) -> Option<&'a WifiNet> {
        let s = self.wifi_pick.as_ref()?;
        v.networks.iter().find(|n| &n.ssid == s)
    }

    /// The picked network takes a password (typed now, or saved).
    fn wants_password(n: &WifiNet) -> bool {
        n.locked && n.unusable.is_none() && !n.connected
    }

    fn draw_wifi(&self, c: &mut Canvas, r: Rect, v: &WifiView) {
        let p = Self::wifi_panel(r);
        c.round_rect(p.x - 1, p.y - 1, p.w + 2, p.h + 2, 14, rgb(206, 210, 220));
        c.round_rect(p.x, p.y, p.w, p.h, 14, rgb(255, 255, 255));
        let (done, look, top, rows, bottom) = Self::wifi_layout(p);
        c.text(p.x + 20, p.y + 18, "Wi-Fi", Size::Medium, true, INK);
        crate::docshell::button(c, done, "Done", true, ACCENT);
        crate::docshell::button(c, look, if v.looking { "Looking..." } else { "Look again" }, false, ACCENT);
        let state = crate::photos::ellipsize(&v.state, p.w - 40, Size::Small, false);
        c.text(p.x + 20, p.y + 56, &state, Size::Small, false, if v.trouble { BAD } else { DIM });
        if v.networks.is_empty() && v.active {
            c.text(p.x + 20, top + 10, if v.looking { "Listening on each channel in turn..." } else { "No networks heard yet" }, Size::Small, false, DIM);
        }
        for (k, n) in v.networks.iter().take(rows).enumerate() {
            let b = Self::wifi_row(p, top, k);
            let sel = self.wifi_pick.as_ref() == Some(&n.ssid);
            c.round_rect(b.x, b.y, b.w, b.h, 10, if sel { rgb(236, 226, 244) } else { rgb(246, 247, 250) });
            draw_bars(c, b.x + 12, b.y + 14, bars(n.signal), if n.unusable.is_some() { DIM } else { ACCENT });
            let name = crate::photos::ellipsize(&n.name, b.w - 100, Size::Small, true);
            c.text(b.x + 52, b.y + 5, &name, Size::Small, true, if n.unusable.is_some() { DIM } else { INK });
            let what = if n.connected {
                String::from("Joined")
            } else if let Some(why) = n.unusable {
                format!("Can't be joined: it uses {}", why)
            } else if n.saved {
                String::from("Saved")
            } else if n.locked {
                String::from("Needs its password")
            } else {
                String::from("Open: no password")
            };
            let what = crate::photos::ellipsize(&what, b.w - 100, Size::Small, false);
            c.text(b.x + 52, b.y + 25, &what, Size::Small, false, if n.connected { GOOD } else { DIM });
            if n.locked {
                draw_lock(c, b.x + b.w - 26, b.y + 15, DIM);
            }
        }
        if v.networks.len() > rows && rows > 0 {
            c.text(p.x + 20, top + rows as i32 * WIFI_ROW - 2, &format!("and {} more, further away", v.networks.len() - rows), Size::Small, false, DIM);
        }
        // The picked network.
        c.fill_rect(p.x + 14, bottom, p.w - 28, 1, rgb(228, 230, 236));
        let (field, show, join, forget, cable) = Self::wifi_controls(p, bottom);
        match self.picked(v) {
            None => {
                c.text(p.x + 20, bottom + 14, if v.networks.is_empty() { "" } else { "Choose the house's network above." }, Size::Small, false, DIM);
            }
            Some(n) => {
                if Self::wants_password(n) {
                    c.text(p.x + 20, bottom + 4, &crate::photos::ellipsize(&format!("The password of \"{}\"", n.name), p.w - 40, Size::Small, false), Size::Small, true, INK);
                    c.round_rect(field.x, field.y, field.w, field.h, 6, rgb(255, 255, 255));
                    c.outline_rect(field.x, field.y, field.w, field.h, rgb(46, 134, 222));
                    let typed = self.password.as_ref().map_or("", |f| f.text.as_str());
                    let shown: String = if self.show_password { String::from(typed) } else { typed.chars().map(|_| '\u{2022}').collect() };
                    if typed.is_empty() {
                        c.text(field.x + 10, field.y + 11, if n.saved { "Saved (type a new one if it changed)" } else { "Type it here" }, Size::Small, false, DIM);
                    } else {
                        let s = crate::photos::ellipsize_left(&shown, field.w - 24, Size::Small, false);
                        let tw = c.text(field.x + 10, field.y + 11, &s, Size::Small, false, INK);
                        c.fill_rect(field.x + 11 + tw, field.y + 8, 2, field.h - 16, rgb(46, 134, 222));
                    }
                    crate::docshell::button(c, show, if self.show_password { "Hide" } else { "Show" }, false, ACCENT);
                } else if let Some(why) = n.unusable {
                    for (k, l) in crate::docshell::wrap_lines(&format!("Theos can't join \"{}\": it uses {}.", n.name, why), p.w - 40, 2).iter().enumerate() {
                        c.text(p.x + 20, bottom + 14 + 22 * k as i32, l, Size::Small, false, INK);
                    }
                } else {
                    c.text(p.x + 20, bottom + 14, &crate::photos::ellipsize(&n.name, p.w - 40, Size::Small, true), Size::Small, true, INK);
                }
                if n.unusable.is_none() && !n.connected {
                    crate::docshell::button(c, join, "Join", true, ACCENT);
                }
                if n.saved {
                    crate::docshell::button(c, forget, "Forget", false, ACCENT);
                }
            }
        }
        if let Some(m) = &self.wifi_msg {
            let x = if self.picked(v).is_some_and(|n| n.saved) { forget.x + forget.w + 12 } else { join.x + join.w + 12 };
            let m = crate::photos::ellipsize(m, p.x + p.w - 20 - x, Size::Small, false);
            c.text(x, join.y + 10, &m, Size::Small, false, BAD);
        }
        let note = crate::photos::ellipsize("Printers and scanners only: never the internet.", if v.cable { cable.x - p.x - 32 } else { p.w - 40 }, Size::Small, false);
        c.text(p.x + 20, cable.y + 9, &note, Size::Small, false, DIM);
        if v.cable && v.active {
            crate::docshell::button(c, cable, "Use the cable", false, ACCENT);
        }
    }

    fn wifi_press(&mut self, x: i32, y: i32, r: Rect, v: &WifiView) -> PrintersAction {
        let p = Self::wifi_panel(r);
        let (done, look, top, rows, bottom) = Self::wifi_layout(p);
        if done.contains(x, y) {
            self.wifi_open = false;
            return PrintersAction::Redraw;
        }
        if look.contains(x, y) {
            return PrintersAction::WifiLook;
        }
        for (k, n) in v.networks.iter().take(rows).enumerate() {
            if Self::wifi_row(p, top, k).contains(x, y) {
                if self.wifi_pick.as_ref() != Some(&n.ssid) {
                    self.wifi_pick = Some(n.ssid.clone());
                    self.password = Self::wants_password(n).then(|| TextField::any("", 63, false));
                    self.wifi_msg = None;
                }
                return PrintersAction::Redraw;
            }
        }
        let (_, show, join, forget, cable) = Self::wifi_controls(p, bottom);
        if v.cable && v.active && cable.contains(x, y) {
            self.wifi_open = false;
            return PrintersAction::UseCable;
        }
        let Some(n) = self.picked(v) else { return PrintersAction::None };
        if Self::wants_password(n) && show.contains(x, y) {
            self.show_password = !self.show_password;
            return PrintersAction::Redraw;
        }
        if n.unusable.is_none() && !n.connected && join.contains(x, y) {
            return self.join(n);
        }
        if n.saved && forget.contains(x, y) {
            let s = n.ssid.clone();
            self.password = None;
            return PrintersAction::WifiForget(s);
        }
        PrintersAction::None
    }

    fn join(&mut self, n: &WifiNet) -> PrintersAction {
        let typed = self.password.as_ref().map(|f| f.text.clone()).filter(|t| !t.is_empty());
        if n.locked && typed.is_none() && !n.saved {
            self.wifi_msg = Some(String::from("Type the network's password first"));
            return PrintersAction::Redraw;
        }
        self.wifi_msg = None;
        if let Some(f) = &mut self.password {
            f.text.clear();
        }
        PrintersAction::WifiJoin(n.ssid.clone(), typed)
    }

    /// Keys while the Wi-Fi panel is open (the password box takes them). None: not for the
    /// panel.
    pub fn wifi_key(&mut self, sc: u8, net: &NetView) -> Option<PrintersAction> {
        if !self.wifi_open {
            return None;
        }
        let v = net.wifi_view.as_ref()?;
        let picked = self.picked(v).filter(|n| Self::wants_password(n)).cloned();
        match (&mut self.password, picked) {
            (Some(f), Some(n)) => Some(match f.on_key(sc) {
                TextEvent::Submit => self.join(&n),
                TextEvent::Cancel => {
                    self.wifi_open = false;
                    PrintersAction::Redraw
                }
                TextEvent::Changed => {
                    self.wifi_msg = None;
                    PrintersAction::Redraw
                }
                TextEvent::None => PrintersAction::None,
            }),
            _ if sc == 0x01 => {
                self.wifi_open = false;
                Some(PrintersAction::Redraw)
            }
            _ => Some(PrintersAction::None),
        }
    }

    pub fn on_key(&mut self, sc: u8, n: usize) -> Option<bool> {
        match sc {
            0x48 => {
                self.selected = self.selected.saturating_sub(1);
                self.choice = None;
                Some(true)
            }
            0x50 => {
                self.selected = (self.selected + 1).min(n.saturating_sub(1));
                self.choice = None;
                Some(true)
            }
            0x01 => None,
            _ => Some(false),
        }
    }
}

/// The test page, drawn at 100 pixels per inch for `w` x `h` (the printable area).
pub fn test_page(w: usize, h: usize, printer: &str, lang: Lang, date: &str) -> Canvas {
    use crate::font::Face;
    let mut c = Canvas::new(w, h);
    c.px.fill(0xFF_FFFF);
    let (wi, hi) = (w as i32, h as i32);
    c.text_face(40 * 64, 80, "Theos test page", Face::SansBold, 36, rgb(40, 44, 52));
    c.text_face(40 * 64, 120, printer, Face::Sans, 18, rgb(40, 44, 52));
    c.text_face(40 * 64, 146, &format!("{}  -  {}", lang.describe(), date), Face::Sans, 14, rgb(100, 106, 116));
    // Colour bars.
    let colors = [rgb(0, 0, 0), rgb(0, 174, 239), rgb(236, 0, 140), rgb(255, 242, 0), rgb(237, 28, 36), rgb(0, 166, 81), rgb(46, 49, 146)];
    let bw = (wi - 80) / colors.len() as i32;
    for (k, &col) in colors.iter().enumerate() {
        c.fill_rect(40 + k as i32 * bw, 180, bw - 6, 90, col);
    }
    // Grey steps.
    for k in 0..11 {
        let v = (k * 255 / 10) as u8;
        c.fill_rect(40 + k * (wi - 80) / 11, 290, (wi - 80) / 11, 50, rgb(v, v, v));
    }
    // A smooth gradient.
    for x in 0..(wi - 80) {
        let t = x * 255 / (wi - 80);
        let col = crate::gfx::mix(rgb(255, 120, 40), rgb(40, 90, 255), t as u32);
        c.fill_rect(40 + x, 360, 1, 50, col);
    }
    // Fine lines and circles (sharpness).
    for k in 0..20 {
        c.fill_rect(40 + k * 12, 440, 1 + k / 7, 120, 0);
    }
    for k in 0..6 {
        c.circle(wi - 140, 500, 60 - k * 10, if k % 2 == 0 { 0 } else { 0xFF_FFFF });
    }
    // Text sizes.
    let mut y = 620;
    for px in [10u16, 12, 14, 18, 24, 32] {
        c.text_face(40 * 64, y, &format!("{} px: The quick brown fox jumps.", px), Face::Serif, px, 0);
        y += px as i32 + 14;
    }
    c.text_face(40 * 64, hi - 30, "If the colours, greys and words look right, your printer is ready to use.", Face::Sans, 14, rgb(100, 106, 116));
    c
}
