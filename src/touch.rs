//! Touch screens: fingers on the screen turned into what a mouse and keyboard would do, as
//! tablets and phones behave.
//! - A tap is a click where it touched; a long press (most of a second, without moving) is a
//!   right click.
//! - One finger moving: in lists and pages that scroll (Settings, Files, Music...: the desktop
//!   says where, `set_areas`) it scrolls, the page following the finger; elsewhere (Paint, the
//!   editors, games, window titles) it's a mouse drag. Holding still for a moment first makes
//!   it a drag anywhere (to move something in a list). In a photo or a book's page, a quick
//!   swipe sideways turns to the next or previous one (the arrow keys).
//! - Two fingers moving scroll anywhere; a two-finger tap is a right click.
//! - A drag goes through the 1€ filter (`math::smooth`): a slow finger's jitter is held
//!   still (a steadier line in Paint), a quick one followed closely.
//!
//! The fingers come from hid.rs (USB and I2C touch screens) through ps2.rs's queue, already
//! placed on the desktop (on the screen they're on). This file uses nothing from the kernel but
//! `alloc`, so `tools/hidtest` checks it on the host.

use crate::math::smooth::OneEuro;
use alloc::vec::Vec;
use spin::Mutex;

/// The drag's filter: still, 1 Hz; each 100 pixels a second adds 2 Hz.
const SMOOTH: OneEuro = OneEuro::new(1.0, 0.02);

/// What a touch does: the pointer to (x, y) with these buttons (bit 0 left, 1 right), the
/// wheel there (positive scrolls down), or a key (set 1 scancode, pressed and released).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Point { x: i32, y: i32, buttons: u8 },
    Wheel { x: i32, y: i32, notches: i8 },
    Key(u8),
    /// A pinch: zoom in (fingers apart) or out (Ctrl and + or -, which Photos, PDF and Paint
    /// zoom with).
    Zoom(bool),
}

/// How a place on the desktop takes a finger moving.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// It's a mouse drag.
    Drag,
    /// It scrolls (lists, settings, pages).
    Scroll,
    /// A sideways swipe turns to the next or previous one (a photo, a book's page).
    Pages,
}

/// The places that aren't plain drags, top window first: (x, y, w, h, kind); the first that
/// holds a point decides (a window over a list covers it: add it as Drag).
static AREAS: Mutex<Vec<(i32, i32, i32, i32, Kind)>> = Mutex::new(Vec::new());

/// A touch screen has been used since start (the taskbar then offers the on-screen keyboard).
static SEEN: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn seen() -> bool {
    SEEN.load(core::sync::atomic::Ordering::Relaxed)
}

pub fn set_seen() {
    SEEN.store(true, core::sync::atomic::Ordering::Relaxed);
}

pub fn set_areas(a: Vec<(i32, i32, i32, i32, Kind)>) {
    *AREAS.lock() = a;
}

pub fn kind_at(x: i32, y: i32) -> Kind {
    AREAS.lock().iter().find(|a| x >= a.0 && y >= a.1 && x < a.0 + a.2 && y < a.1 + a.3).map_or(Kind::Drag, |a| a.4)
}

/// How far a finger may wander and still be a tap (pixels), how long a long press takes, how
/// soon a move must start to scroll (else holding first makes a drag), a notch of scrolling.
const SLOP: i32 = 14;
const LONG_MS: u32 = 650;
const SCROLL_MS: u32 = 300;
const NOTCH: i32 = 36;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Idle,
    /// A finger down, not yet moved far.
    Pending,
    Scroll,
    Drag,
    /// A sideways swipe being made (Pages).
    Swipe,
    /// The long press fired: nothing more until the finger lifts.
    Held,
    /// Two (or more) fingers: scrolling; whether they've moved.
    Two(bool),
}

pub struct Touch {
    mode: Mode,
    start: (i32, i32),
    start_ms: u32,
    last: (i32, i32),
    kind: Kind,
    /// Scrolling left over below a notch.
    rest: i32,
    /// Two fingers: their distance at the last zoom step, and whether they're pinching (Some
    /// true) or scrolling (Some false), once that's clear.
    dist: i32,
    pinch: Option<bool>,
    /// A drag: the finger smoothed, and when the last point came (ms).
    smooth: OneEuro,
    last_ms: u32,
}

/// How far apart two fingers are (pixels, roughly: the larger difference plus half the other).
fn apart(a: (i32, i32), b: (i32, i32)) -> i32 {
    let (dx, dy) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
    dx.max(dy) + dx.min(dy) / 2
}

/// A zoom step: this much closer or further apart.
const PINCH_STEP: i32 = 40;

impl Default for Touch {
    fn default() -> Self {
        Self::new()
    }
}

impl Touch {
    pub const INIT: Touch = Touch { mode: Mode::Idle, start: (0, 0), start_ms: 0, last: (0, 0), kind: Kind::Drag, rest: 0, dist: 0, pinch: None, smooth: SMOOTH, last_ms: 0 };

    /// The finger at `p` during a drag, smoothed.
    fn smoothed(&mut self, p: (i32, i32), ms: u32) -> (i32, i32) {
        let dt = ms.wrapping_sub(self.last_ms).clamp(1, 200) as f32 / 1000.0;
        self.last_ms = ms;
        let (x, y) = self.smooth.filter(p.0 as f32, p.1 as f32, dt);
        ((x + 0.5) as i32, (y + 0.5) as i32)
    }

    pub fn new() -> Touch {
        Self::INIT
    }

    fn scroll(&mut self, dy: i32, at: (i32, i32), out: &mut Vec<Act>) {
        // The page follows the finger: up scrolls down.
        self.rest -= dy;
        let n = self.rest / NOTCH;
        if n != 0 {
            self.rest -= n * NOTCH;
            out.push(Act::Wheel { x: at.0, y: at.1, notches: n.clamp(-127, 127) as i8 });
        }
    }

    /// The fingers now (desktop pixels; `n` of them, the first two given) at `ms` milliseconds.
    pub fn feed(&mut self, n: usize, pts: [(i32, i32); 2], ms: u32, kind_at: &dyn Fn(i32, i32) -> Kind) -> Vec<Act> {
        let mut out = Vec::new();
        let p = pts[0];
        let centre = if n >= 2 { ((pts[0].0 + pts[1].0) / 2, (pts[0].1 + pts[1].1) / 2) } else { p };
        match n {
            0 => {
                match self.mode {
                    Mode::Pending if ms.wrapping_sub(self.start_ms) < LONG_MS => {
                        let (x, y) = self.start;
                        out.extend([Act::Point { x, y, buttons: 1 }, Act::Point { x, y, buttons: 0 }]);
                    }
                    Mode::Drag => out.push(Act::Point { x: self.last.0, y: self.last.1, buttons: 0 }),
                    Mode::Swipe => {
                        let dx = self.last.0 - self.start.0;
                        if dx.abs() > SLOP * 4 {
                            out.push(Act::Key(if dx < 0 { 0x4D } else { 0x4B })); // next, previous
                        }
                    }
                    Mode::Two(false) if ms.wrapping_sub(self.start_ms) < 400 => {
                        let (x, y) = self.last;
                        out.extend([Act::Point { x, y, buttons: 2 }, Act::Point { x, y, buttons: 0 }]);
                    }
                    _ => {}
                }
                self.mode = Mode::Idle;
            }
            1 => match self.mode {
                Mode::Idle => {
                    self.mode = Mode::Pending;
                    self.start = p;
                    self.last = p;
                    self.start_ms = ms;
                    self.rest = 0;
                    self.kind = kind_at(p.0, p.1);
                    out.push(Act::Point { x: p.0, y: p.1, buttons: 0 });
                }
                Mode::Pending => {
                    let (dx, dy) = (p.0 - self.start.0, p.1 - self.start.1);
                    if dx.abs() > SLOP || dy.abs() > SLOP {
                        let quick = ms.wrapping_sub(self.start_ms) < SCROLL_MS;
                        if quick && self.kind == Kind::Pages && dx.abs() > dy.abs() {
                            self.mode = Mode::Swipe;
                        } else if quick && self.kind != Kind::Drag {
                            self.mode = Mode::Scroll;
                            let (s, l) = (self.start, self.last);
                            self.scroll(p.1 - l.1, s, &mut out);
                        } else {
                            self.mode = Mode::Drag;
                            let (x, y) = self.start;
                            // (Smoothed from where it touched.)
                            self.smooth = SMOOTH;
                            self.last_ms = self.start_ms;
                            self.smoothed(self.start, self.start_ms);
                            let q = self.smoothed(p, ms);
                            out.extend([Act::Point { x, y, buttons: 1 }, Act::Point { x: q.0, y: q.1, buttons: 1 }]);
                            self.last = q;
                            return out;
                        }
                    }
                    self.last = p;
                }
                Mode::Scroll => {
                    let s = self.start;
                    self.scroll(p.1 - self.last.1, s, &mut out);
                    self.last = p;
                }
                Mode::Drag => {
                    let q = self.smoothed(p, ms);
                    if q != self.last {
                        out.push(Act::Point { x: q.0, y: q.1, buttons: 1 });
                    }
                    self.last = q;
                }
                Mode::Swipe => self.last = p,
                Mode::Held | Mode::Two(_) => {}
            },
            _ => match self.mode {
                Mode::Idle | Mode::Pending | Mode::Scroll | Mode::Swipe => {
                    // (A two-finger tap is timed from the first finger.)
                    if self.mode != Mode::Pending {
                        self.start_ms = ms;
                    }
                    self.mode = Mode::Two(false);
                    self.last = centre;
                    self.rest = 0;
                    self.dist = apart(pts[0], pts[1]);
                    self.pinch = None;
                }
                Mode::Drag => {
                    // A second finger during a drag: the drag ends there.
                    out.push(Act::Point { x: self.last.0, y: self.last.1, buttons: 0 });
                    self.mode = Mode::Two(true);
                    self.last = centre;
                    self.dist = apart(pts[0], pts[1]);
                    self.pinch = Some(false);
                }
                Mode::Two(moved) => {
                    let (dx, dy) = (centre.0 - self.last.0, centre.1 - self.last.1);
                    let dd = apart(pts[0], pts[1]) - self.dist;
                    if self.pinch.is_none() {
                        if dd.abs() > SLOP * 2 {
                            self.pinch = Some(true);
                        } else if dx.abs() > SLOP || dy.abs() > SLOP {
                            self.pinch = Some(false);
                        }
                    }
                    match self.pinch {
                        Some(true) => {
                            self.mode = Mode::Two(true);
                            let mut dd = dd;
                            while dd >= PINCH_STEP {
                                out.push(Act::Zoom(true));
                                self.dist += PINCH_STEP;
                                dd -= PINCH_STEP;
                            }
                            while dd <= -PINCH_STEP {
                                out.push(Act::Zoom(false));
                                self.dist -= PINCH_STEP;
                                dd += PINCH_STEP;
                            }
                        }
                        Some(false) => {
                            if !moved {
                                self.mode = Mode::Two(true);
                            }
                            self.scroll(dy, centre, &mut out);
                            self.last = centre;
                        }
                        None => {}
                    }
                }
                Mode::Held => {}
            },
        }
        out
    }

    /// Called often: a finger held still long enough is a right click.
    pub fn tick(&mut self, ms: u32) -> Vec<Act> {
        if self.mode == Mode::Pending && ms.wrapping_sub(self.start_ms) >= LONG_MS {
            self.mode = Mode::Held;
            let (x, y) = self.start;
            return alloc::vec![Act::Point { x, y, buttons: 2 }, Act::Point { x, y, buttons: 0 }];
        }
        Vec::new()
    }
}
