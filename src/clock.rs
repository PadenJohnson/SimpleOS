//! Clock: the time in big numbers, and three tabs.
//! - Alarms: a time, a name, once or every day (or weekdays, or weekends), each switched on or
//!   off. An alarm rings with a notice and a chime until it's dismissed, or put off for 10
//!   minutes, even with the Clock closed. Kept in Theos storage ("Clock.txt").
//! - Timer: 1, 3, 5, 10, 15, 30 or 60 minutes with one click, or any time with the minus and
//!   plus buttons; start, pause, reset. Rings the same way when it's done.
//! - Stopwatch: start, stop, laps, reset.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::gfx::{rgb, Canvas, Rect, Size};
use crate::interrupts::HZ;
use crate::settings::{weekday, Settings, DAYS};
use crate::textfield::{TextEvent, TextField};

const INK: u32 = rgb(28, 32, 40);
const DIM: u32 = rgb(110, 116, 126);
const ACCENT: u32 = rgb(52, 120, 220);
const REPEATS: [&str; 4] = ["Just once", "Every day", "Weekdays", "Weekends"];

#[derive(Clone)]
pub struct Alarm {
    pub h: u8,
    pub m: u8,
    pub label: String,
    /// Into REPEATS.
    pub repeat: u8,
    pub on: bool,
}

impl Alarm {
    /// Whether it goes off on this day (Sunday = 0).
    fn on_day(&self, wd: usize) -> bool {
        match self.repeat {
            2 => (1..=5).contains(&wd),
            3 => wd == 0 || wd == 6,
            _ => true,
        }
    }
    fn name(&self) -> &str {
        if self.label.trim().is_empty() { "Alarm" } else { self.label.trim() }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Alarms,
    Timer,
    Stopwatch,
}

struct AlarmDialog {
    editing: Option<usize>,
    h: u8,
    m: u8,
    label: TextField,
    repeat: u8,
}

pub enum ClockAction {
    None,
    Redraw,
    /// The alarms changed: save this text.
    Save(String),
}

pub struct ClockApp {
    /// The alarm just deleted (the desktop offers to undo it).
    deleted: Option<Alarm>,
    pub alarms: Vec<Alarm>,
    tab: Tab,
    dialog: Option<AlarmDialog>,
    loaded: bool,
    /// The timer: how long it's set for (seconds), and either when it ends (ticks) or, paused,
    /// how many ticks were left.
    timer_set: u32,
    timer_end: Option<u64>,
    timer_left: Option<u64>,
    /// The stopwatch: when it started (ticks), what it had counted before that, the laps.
    watch_start: Option<u64>,
    watch_before: u64,
    laps: Vec<u64>,
    /// What was last drawn (seconds or tenths), so the screen is redrawn only when it changes.
    shown: u64,
}

pub fn parse(text: &str) -> Vec<Alarm> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut p = line.splitn(5, ' ');
        if p.next() != Some("alarm") {
            continue;
        }
        let time = p.next().unwrap_or("");
        let (h, m) = time.split_once(':').map(|(h, m)| (h.parse().unwrap_or(7), m.parse().unwrap_or(0))).unwrap_or((7, 0));
        let repeat = p.next().and_then(|s| s.parse().ok()).unwrap_or(0u8).min(3);
        let on = p.next() == Some("on");
        let label = String::from(p.next().unwrap_or(""));
        out.push(Alarm { h: h % 24, m: m % 60, label, repeat, on });
    }
    out
}

pub fn to_text(alarms: &[Alarm]) -> String {
    let mut s = String::new();
    for a in alarms {
        s += &format!("alarm {:02}:{:02} {} {} {}\n", a.h, a.m, a.repeat, if a.on { "on" } else { "off" }, a.label);
    }
    s
}

/// mm:ss, or h:mm:ss from an hour on.
fn hms(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

impl ClockApp {
    pub fn new() -> ClockApp {
        ClockApp { deleted: None, alarms: Vec::new(), tab: Tab::Alarms, dialog: None, loaded: false, timer_set: 300, timer_end: None, timer_left: None, watch_start: None, watch_before: 0, laps: Vec::new(), shown: 0 }
    }

    /// The alarm just deleted, once (the desktop then offers Undo).
    pub fn take_deleted(&mut self) -> Option<Alarm> {
        self.deleted.take()
    }

    /// Undo: a deleted alarm comes back. Returns what to save.
    pub fn restore(&mut self, a: Alarm) -> String {
        self.alarms.push(a);
        self.alarms.sort_by_key(|a| (a.h, a.m));
        to_text(&self.alarms)
    }

    pub fn loaded(&self) -> bool {
        self.loaded
    }

    pub fn load(&mut self, text: Option<&str>) {
        self.alarms = text.map(parse).unwrap_or_default();
        self.loaded = true;
    }

    /// The minute changed: the alarms that go off now (their names). Alarms set for once switch
    /// themselves off; then the text to save is given too.
    pub fn due(&mut self, date: (u16, u8, u8), h: u8, m: u8) -> (Vec<String>, Option<String>) {
        let wd = weekday(date.0, date.1, date.2);
        let mut rung = Vec::new();
        let mut save = false;
        for a in self.alarms.iter_mut().filter(|a| a.on && a.h == h && a.m == m && a.on_day(wd)) {
            rung.push(String::from(a.name()));
            if a.repeat == 0 {
                a.on = false;
                save = true;
            }
        }
        (rung, save.then(|| to_text(&self.alarms)))
    }

    /// Every frame: the timer's end (its name, to ring), and whether the Clock needs drawing
    /// again (`showing`: its window can be seen).
    pub fn tick(&mut self, now: u64, showing: bool) -> (bool, Option<String>) {
        let mut done = None;
        if let Some(end) = self.timer_end {
            if now >= end {
                self.timer_end = None;
                self.timer_left = None;
                done = Some(format!("Timer done ({})", self.set_text()));
            }
        }
        if !showing {
            return (false, done);
        }
        let value = match self.tab {
            Tab::Stopwatch => self.watch_ticks(now) / (HZ / 10),
            Tab::Timer => self.timer_ticks(now) / HZ,
            Tab::Alarms => 0,
        };
        let changed = value != self.shown;
        self.shown = value;
        (changed || done.is_some(), done)
    }

    fn set_text(&self) -> String {
        let s = self.timer_set;
        match (s / 60, s % 60) {
            (0, sec) => format!("{} seconds", sec),
            (1, 0) => String::from("1 minute"),
            (60, 0) => String::from("1 hour"),
            (min, 0) => format!("{} minutes", min),
            (min, sec) => format!("{} min {} s", min, sec),
        }
    }

    /// Ticks left on the timer (the whole time when it isn't going).
    fn timer_ticks(&self, now: u64) -> u64 {
        match (self.timer_end, self.timer_left) {
            (Some(end), _) => end.saturating_sub(now),
            (None, Some(left)) => left,
            _ => self.timer_set as u64 * HZ,
        }
    }

    fn watch_ticks(&self, now: u64) -> u64 {
        self.watch_before + self.watch_start.map_or(0, |s| now - s)
    }

    pub fn timer_running(&self) -> bool {
        self.timer_end.is_some()
    }

    // ---- layout ---------------------------------------------------------------------------

    fn tab_btn(r: Rect, k: usize) -> Rect {
        let w = 132;
        Rect::new(r.x + r.w - 20 - (3 - k as i32) * (w + 8) + 8, r.y + 22, w, 42)
    }
    fn content(r: Rect) -> Rect {
        Rect::new(r.x + 20, r.y + 110, r.w - 40, r.h - 124)
    }
    fn alarm_row(r: Rect, k: usize) -> Rect {
        let c = Self::content(r);
        Rect::new(c.x, c.y + k as i32 * 74, c.w, 66)
    }
    fn alarm_switch(r: Rect, k: usize) -> Rect {
        let row = Self::alarm_row(r, k);
        Rect::new(row.x + row.w - 80, row.y + 18, 60, 30)
    }
    fn add_btn(r: Rect) -> Rect {
        let c = Self::content(r);
        Rect::new(c.x, c.y + c.h - 46, 180, 46)
    }
    fn rows_shown(r: Rect) -> usize {
        ((Self::content(r).h - 56) / 74).max(1) as usize
    }
    fn preset(r: Rect, k: usize) -> Rect {
        let c = Self::content(r);
        let w = ((c.w - 6 * 8) / 7).min(110);
        let x0 = c.x + (c.w - (7 * w + 6 * 8)) / 2;
        Rect::new(x0 + k as i32 * (w + 8), c.y + c.h - 120, w, 40)
    }
    /// Minus a minute, plus a minute (beside the time).
    fn adjust(r: Rect, k: usize) -> Rect {
        let c = Self::content(r);
        let cx = c.x + c.w / 2;
        Rect::new(if k == 0 { cx - 250 } else { cx + 190 }, c.y + 46, 60, 60)
    }
    /// The two big buttons: Start/Pause (or Stop) and Reset (or Lap).
    fn big_btn(r: Rect, k: usize) -> Rect {
        let c = Self::content(r);
        Rect::new(c.x + c.w / 2 - 190 + k as i32 * 200, c.y + c.h - 64, 180, 56)
    }

    fn dlg(r: Rect) -> Rect {
        let w = 520.min(r.w - 30);
        let h = 470.min(r.h - 10);
        Rect::new(r.x + (r.w - w) / 2, r.y + (r.h - h) / 2, w, h)
    }
    /// Where the hour and minutes are shown (centres) and their row.
    fn time_cols(r: Rect) -> (i32, i32, i32) {
        let d = Self::dlg(r);
        (d.x + d.w / 2 - 110, d.x + d.w / 2 - 10, d.y + 98)
    }
    /// Hour down, hour up, minutes down, AM/PM, (unused), minutes up; the name; the 4
    /// repeats; Save, Delete, Cancel.
    fn dlg_parts(r: Rect) -> Vec<Rect> {
        let d = Self::dlg(r);
        let (hx, mx, ty) = Self::time_cols(r);
        let arrow = |cx: i32, y: i32| Rect::new(cx - 36, y, 72, 30);
        let mut v = Vec::from([arrow(hx, ty + 50), arrow(hx, ty - 38), arrow(mx, ty + 50), Rect::new(mx + 70, ty - 2, 76, 40), Rect::new(0, 0, 0, 0), arrow(mx, ty - 38)]);
        v.push(Rect::new(d.x + 24, d.y + 214, d.w - 48, 40));
        for k in 0..4 {
            v.push(Rect::new(d.x + 24 + (k % 2) as i32 * ((d.w - 56) / 2 + 8), d.y + 274 + (k / 2) as i32 * 46, (d.w - 56) / 2, 38));
        }
        v.push(Rect::new(d.x + d.w - 24 - 110, d.y + d.h - 60, 110, 42));
        v.push(Rect::new(d.x + 24, d.y + d.h - 60, 100, 42));
        v.push(Rect::new(d.x + d.w - 24 - 110 - 10 - 100, d.y + d.h - 60, 100, 42));
        v
    }

    fn button(c: &mut Canvas, b: Rect, label: &str, on: bool) {
        c.round_rect(b.x, b.y, b.w, b.h, 10, if on { ACCENT } else { rgb(236, 238, 243) });
        c.text_centered(b.x + b.w / 2, b.y + b.h / 2 - 9, label, Size::Small, true, if on { rgb(255, 255, 255) } else { INK });
    }

    pub fn draw(&self, c: &mut Canvas, r: Rect, s: &Settings, now: u64) {
        c.fill_rect(r.x, r.y, r.w, r.h, rgb(250, 250, 252));
        let (h, m, _) = crate::rtc::time();
        let (y, mo, d) = crate::rtc::date();
        c.text(r.x + 22, r.y + 14, &s.clock_text(h, m), Size::Large, true, INK);
        c.text(r.x + 24, r.y + 64, &format!("{}, {} {}", DAYS[weekday(y, mo, d)], crate::settings::MONTHS[mo as usize - 1], d), Size::Small, false, DIM);
        // The sun and the moon today, where the computer is (Settings > Date & time): between
        // the time and the tabs, when there's room.
        if let Some(pl) = crate::places::chosen(s.place) {
            let t = crate::places::today(pl, y, mo, d);
            let lines = match (t.sun.rise, t.sun.set) {
                (Some(a), Some(b)) => [format!("Sunrise {}", crate::places::clock(s, a)), format!("Sunset {}", crate::places::clock(s, b))],
                _ => [crate::places::sun_line(s, &t), String::new()],
            };
            let moon = crate::places::moon_line(&t);
            let right = Self::tab_btn(r, 0).x - 20;
            let left = r.x + 24 + crate::gfx::text_width(&s.clock_text(h, m), Size::Large, true).max(160) + 24;
            let all = [lines[0].as_str(), lines[1].as_str(), moon.as_str()];
            let widest = all.iter().map(|l| crate::gfx::text_width(l, Size::Small, false)).max().unwrap_or(0);
            if right - widest >= left {
                for (k, line) in all.iter().filter(|l| !l.is_empty()).enumerate() {
                    let w = crate::gfx::text_width(line, Size::Small, false);
                    c.text(right - w, r.y + 12 + k as i32 * 24, line, Size::Small, false, DIM);
                }
            }
        }
        for (k, (tab, label)) in [(Tab::Alarms, "Alarms"), (Tab::Timer, "Timer"), (Tab::Stopwatch, "Stopwatch")].iter().enumerate() {
            let mut name = String::from(*label);
            if *tab == Tab::Timer && self.timer_running() && self.tab != Tab::Timer {
                name = format!("Timer {}", hms(self.timer_ticks(now).div_ceil(HZ)));
            }
            Self::button(c, Self::tab_btn(r, k), &name, self.tab == *tab);
        }
        c.fill_rect(r.x + 20, r.y + 92, r.w - 40, 1, rgb(226, 229, 235));
        match self.tab {
            Tab::Alarms => self.draw_alarms(c, r, s),
            Tab::Timer => self.draw_timer(c, r, now),
            Tab::Stopwatch => self.draw_watch(c, r, now),
        }
        if self.dialog.is_some() {
            self.draw_dialog(c, r, s);
        }
    }

    fn draw_alarms(&self, c: &mut Canvas, r: Rect, s: &Settings) {
        let ct = Self::content(r);
        if self.alarms.is_empty() {
            c.text_centered(ct.x + ct.w / 2, ct.y + 60, "No alarms", Size::Medium, true, INK);
            c.text_centered(ct.x + ct.w / 2, ct.y + 96, "An alarm rings with a notice and a chime, even when the Clock is closed.", Size::Small, false, DIM);
        }
        for (k, a) in self.alarms.iter().enumerate().take(Self::rows_shown(r)) {
            let b = Self::alarm_row(r, k);
            c.round_rect(b.x, b.y, b.w, b.h, 12, rgb(255, 255, 255));
            let col = if a.on { INK } else { rgb(160, 165, 175) };
            c.text(b.x + 20, b.y + 10, &s.clock_text(a.h, a.m), Size::Medium, true, col);
            c.text(b.x + 200, b.y + 12, &crate::photos::ellipsize(a.name(), b.w - 320, Size::Small, true), Size::Small, true, col);
            c.text(b.x + 200, b.y + 36, REPEATS[a.repeat as usize], Size::Small, false, DIM);
            // An on/off switch.
            let sw = Self::alarm_switch(r, k);
            c.round_rect(sw.x, sw.y, sw.w, sw.h, sw.h / 2, if a.on { rgb(52, 180, 90) } else { rgb(200, 204, 212) });
            let kx = if a.on { sw.x + sw.w - sw.h + 3 } else { sw.x + 3 };
            c.circle(kx + (sw.h - 6) / 2, sw.y + sw.h / 2, (sw.h - 6) / 2, rgb(255, 255, 255));
        }
        if self.alarms.len() > Self::rows_shown(r) {
            let b = Self::add_btn(r);
            c.text(b.x + b.w + 20, b.y + 14, &format!("and {} more", self.alarms.len() - Self::rows_shown(r)), Size::Small, false, DIM);
        }
        Self::button(c, Self::add_btn(r), "+  Add an alarm", true);
    }

    fn draw_timer(&self, c: &mut Canvas, r: Rect, now: u64) {
        let ct = Self::content(r);
        let left = self.timer_ticks(now);
        let total = (self.timer_set as u64 * HZ).max(1);
        // A ring that empties as the time runs out.
        let (cx, cy, rad) = (ct.x + ct.w / 2, ct.y + 76, 70);
        let steps = 120;
        let lit = (steps as u64 * left / total) as i32;
        for k in 0..steps {
            let a = core::f32::consts::PI * 2.0 * k as f32 / steps as f32 - core::f32::consts::PI / 2.0;
            let (px, py) = (cx + (libm::cosf(a) * rad as f32) as i32, cy + (libm::sinf(a) * rad as f32) as i32);
            c.circle(px, py, 5, if k < lit { ACCENT } else { rgb(226, 230, 238) });
        }
        let secs = left.div_ceil(HZ);
        c.text_centered(cx, cy - 20, &hms(secs), Size::Large, true, INK);
        let state = if self.timer_end.is_some() { "Counting down" } else if self.timer_left.is_some() { "Paused" } else { "Ready" };
        c.text_centered(cx, ct.y + 162, state, Size::Small, false, DIM);
        if self.timer_end.is_none() && self.timer_left.is_none() {
            Self::button(c, Self::adjust(r, 0), "-1 min", false);
            Self::button(c, Self::adjust(r, 1), "+1 min", false);
            for (k, mins) in [1u32, 3, 5, 10, 15, 30, 60].iter().enumerate() {
                let label = if *mins == 60 { String::from("1 hour") } else { format!("{} min", mins) };
                Self::button(c, Self::preset(r, k), &label, self.timer_set == mins * 60);
            }
        }
        let running = self.timer_end.is_some();
        Self::button(c, Self::big_btn(r, 0), if running { "Pause" } else if self.timer_left.is_some() { "Carry on" } else { "Start" }, true);
        Self::button(c, Self::big_btn(r, 1), "Reset", false);
    }

    fn draw_watch(&self, c: &mut Canvas, r: Rect, now: u64) {
        let ct = Self::content(r);
        let t = self.watch_ticks(now);
        let cs = t * 100 / HZ;
        let text = format!("{}.{:02}", hms(cs / 100), cs % 100);
        c.text_centered(ct.x + ct.w / 2, ct.y + 20, &text, Size::Large, true, INK);
        // Laps, newest first.
        let mut y = ct.y + 76;
        for (k, lap) in self.laps.iter().enumerate().rev().take(((ct.h - 160) / 26).max(0) as usize) {
            let prev = if k == 0 { 0 } else { self.laps[k - 1] };
            let d = (lap - prev) * 100 / HZ;
            c.text(ct.x + ct.w / 2 - 160, y, &format!("Lap {}", k + 1), Size::Small, true, DIM);
            c.text(ct.x + ct.w / 2 + 20, y, &format!("{}.{:02}", hms(d / 100), d % 100), Size::Small, false, INK);
            y += 26;
        }
        let running = self.watch_start.is_some();
        Self::button(c, Self::big_btn(r, 0), if running { "Stop" } else if t > 0 { "Carry on" } else { "Start" }, true);
        Self::button(c, Self::big_btn(r, 1), if running { "Lap" } else { "Reset" }, false);
    }

    fn draw_dialog(&self, c: &mut Canvas, r: Rect, s: &Settings) {
        let Some(d) = &self.dialog else { return };
        c.fill_rect_alpha(r.x, r.y, r.w, r.h, 0, 90);
        let b = Self::dlg(r);
        c.round_rect(b.x, b.y, b.w, b.h, 16, rgb(255, 255, 255));
        c.text(b.x + 24, b.y + 22, if d.editing.is_some() { "Change the alarm" } else { "New alarm" }, Size::Medium, true, INK);
        let p = Self::dlg_parts(r);
        // The time, big, with an arrow above and below the hour and the minutes.
        let (hx, mx, ty) = Self::time_cols(r);
        for (k, up) in [(0usize, false), (1, true), (2, false), (5, true)] {
            let a = p[k];
            c.round_rect(a.x, a.y, a.w, a.h, 10, rgb(236, 238, 243));
            let (cx, cy) = (a.x + a.w / 2, a.y + a.h / 2);
            if up {
                c.triangle([(cx - 9, cy + 5), (cx + 9, cy + 5), (cx, cy - 6)], INK);
            } else {
                c.triangle([(cx - 9, cy - 5), (cx + 9, cy - 5), (cx, cy + 6)], INK);
            }
        }
        let shown_h = if s.clock24 { d.h } else if d.h % 12 == 0 { 12 } else { d.h % 12 };
        let hour = if s.clock24 { format!("{:02}", shown_h) } else { format!("{}", shown_h) };
        c.text_centered(hx, ty, &hour, Size::Large, true, INK);
        c.text_centered((hx + mx) / 2, ty - 2, ":", Size::Large, true, INK);
        c.text_centered(mx, ty, &format!("{:02}", d.m), Size::Large, true, INK);
        if !s.clock24 {
            Self::button(c, p[3], if d.h < 12 { "AM" } else { "PM" }, true);
        }
        c.text(b.x + 24, b.y + 192, "Name (optional), for example \"Pills\"", Size::Small, false, DIM);
        d.label.draw(c, p[6]);
        for k in 0..4 {
            Self::button(c, p[7 + k], REPEATS[k], d.repeat == k as u8);
        }
        Self::button(c, p[11], "Save", true);
        if d.editing.is_some() {
            Self::button(c, p[12], "Delete", false);
        }
        Self::button(c, p[13], "Cancel", false);
    }

    fn open_dialog(&mut self, editing: Option<usize>) {
        let (h, m, label, repeat) = match editing.and_then(|i| self.alarms.get(i)) {
            Some(a) => (a.h, a.m, a.label.clone(), a.repeat),
            None => (7, 0, String::new(), 1),
        };
        self.dialog = Some(AlarmDialog { editing, h, m, label: TextField::any(&label, 40, false), repeat });
    }

    fn save_dialog(&mut self) -> ClockAction {
        let Some(d) = self.dialog.take() else { return ClockAction::Redraw };
        let a = Alarm { h: d.h, m: d.m, label: String::from(d.label.text.trim()), repeat: d.repeat, on: true };
        match d.editing {
            Some(i) if i < self.alarms.len() => self.alarms[i] = a,
            _ => self.alarms.push(a),
        }
        self.alarms.sort_by_key(|a| (a.h, a.m));
        ClockAction::Save(to_text(&self.alarms))
    }

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect, now: u64) -> ClockAction {
        if let Some(d) = &mut self.dialog {
            let p = Self::dlg_parts(r);
            let hit = |k: usize| p[k].contains(x, y);
            let shift = |d: &mut AlarmDialog, mins: i32| {
                let t = (d.h as i32 * 60 + d.m as i32 + mins).rem_euclid(1440);
                d.h = (t / 60) as u8;
                d.m = (t % 60) as u8;
            };
            if hit(0) {
                shift(d, -60);
            } else if hit(1) {
                shift(d, 60);
            } else if hit(2) {
                // Minutes in fives (from an odd time, to the five below).
                let back = if d.m % 5 == 0 { 5 } else { (d.m % 5) as i32 };
                shift(d, -back);
            } else if hit(5) {
                shift(d, 5 - (d.m % 5) as i32);
            } else if hit(3) && !crate::settings::clock24() {
                shift(d, if d.h < 12 { 12 * 60 } else { -12 * 60 });
            } else if let Some(k) = (0..4).find(|&k| hit(7 + k)) {
                d.repeat = k as u8;
            } else if hit(11) {
                return self.save_dialog();
            } else if hit(12) && d.editing.is_some() {
                let i = d.editing.unwrap();
                self.dialog = None;
                if i < self.alarms.len() {
                    self.deleted = Some(self.alarms.remove(i));
                }
                return ClockAction::Save(to_text(&self.alarms));
            } else if hit(13) {
                self.dialog = None;
            }
            return ClockAction::Redraw;
        }
        for (k, tab) in [Tab::Alarms, Tab::Timer, Tab::Stopwatch].iter().enumerate() {
            if Self::tab_btn(r, k).contains(x, y) {
                self.tab = *tab;
                return ClockAction::Redraw;
            }
        }
        match self.tab {
            Tab::Alarms => {
                if Self::add_btn(r).contains(x, y) {
                    self.open_dialog(None);
                    return ClockAction::Redraw;
                }
                for k in 0..self.alarms.len().min(Self::rows_shown(r)) {
                    if Self::alarm_switch(r, k).contains(x, y) {
                        self.alarms[k].on = !self.alarms[k].on;
                        return ClockAction::Save(to_text(&self.alarms));
                    }
                    if Self::alarm_row(r, k).contains(x, y) {
                        self.open_dialog(Some(k));
                        return ClockAction::Redraw;
                    }
                }
            }
            Tab::Timer => {
                let idle = self.timer_end.is_none() && self.timer_left.is_none();
                if idle {
                    for (k, mins) in [1u32, 3, 5, 10, 15, 30, 60].iter().enumerate() {
                        if Self::preset(r, k).contains(x, y) {
                            self.timer_set = mins * 60;
                            return ClockAction::Redraw;
                        }
                    }
                    if Self::adjust(r, 0).contains(x, y) {
                        self.timer_set = self.timer_set.saturating_sub(60).max(10);
                        return ClockAction::Redraw;
                    }
                    if Self::adjust(r, 1).contains(x, y) {
                        self.timer_set = (self.timer_set + 60).min(24 * 3600);
                        return ClockAction::Redraw;
                    }
                }
                if Self::big_btn(r, 0).contains(x, y) {
                    self.start_pause_timer(now);
                    return ClockAction::Redraw;
                }
                if Self::big_btn(r, 1).contains(x, y) {
                    self.timer_end = None;
                    self.timer_left = None;
                    return ClockAction::Redraw;
                }
            }
            Tab::Stopwatch => {
                if Self::big_btn(r, 0).contains(x, y) {
                    self.start_stop_watch(now);
                    return ClockAction::Redraw;
                }
                if Self::big_btn(r, 1).contains(x, y) {
                    if self.watch_start.is_some() {
                        self.laps.push(self.watch_ticks(now));
                    } else {
                        self.watch_before = 0;
                        self.laps.clear();
                    }
                    return ClockAction::Redraw;
                }
            }
        }
        ClockAction::None
    }

    fn start_pause_timer(&mut self, now: u64) {
        if let Some(end) = self.timer_end.take() {
            self.timer_left = Some(end.saturating_sub(now));
        } else {
            let left = self.timer_left.take().unwrap_or(self.timer_set as u64 * HZ);
            self.timer_end = Some(now + left);
            kprintln!("clock: timer started, {} s", left / HZ);
        }
    }

    fn start_stop_watch(&mut self, now: u64) {
        match self.watch_start.take() {
            Some(s) => self.watch_before += now - s,
            None => self.watch_start = Some(now),
        }
    }

    /// None: not handled (Esc closes the window). Space starts and stops the timer or the
    /// stopwatch.
    pub fn on_key(&mut self, sc: u8, now: u64) -> Option<ClockAction> {
        if let Some(d) = &mut self.dialog {
            return Some(match d.label.on_key(sc) {
                TextEvent::Submit => self.save_dialog(),
                TextEvent::Cancel => {
                    self.dialog = None;
                    ClockAction::Redraw
                }
                TextEvent::Changed => ClockAction::Redraw,
                TextEvent::None => ClockAction::None,
            });
        }
        match sc {
            0x01 => None,
            0x39 => {
                match self.tab {
                    Tab::Timer => self.start_pause_timer(now),
                    Tab::Stopwatch => self.start_stop_watch(now),
                    Tab::Alarms => return Some(ClockAction::None),
                }
                Some(ClockAction::Redraw)
            }
            _ => Some(ClockAction::None),
        }
    }
}
