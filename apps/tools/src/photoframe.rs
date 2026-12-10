//! Photo Frame: the screensaver's and the photo frame's choices (what shows when the computer
//! is left alone, after how long, how long each photo stays, mixed up or in order) and a
//! button to start the photos now. The choices are Settings' own, changed through Solon (only
//! these four, which its program lists); the slideshow itself is the desktop's.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::gfx::{rgb, Canvas, Rect, Size};
use crate::settings::{Settings, SAVERS, SAVER_WAIT, SLIDE_TIME};

/// "12,345".
fn count(n: usize) -> String {
    let s = alloc::string::ToString::to_string(&n);
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub enum FrameAction {
    None,
    Change(Settings),
    Start,
}

pub struct FrameApp {
    /// Photos in Solon storage (counted when the window opens).
    pub photos: usize,
}

const INK: u32 = rgb(28, 32, 40);
const DIM: u32 = rgb(106, 112, 124);
const OFF: u32 = rgb(230, 233, 238);

fn choice(c: &mut Canvas, b: Rect, label: &str, on: bool) {
    c.round_rect(b.x, b.y, b.w, b.h, 8, if on { crate::gfx::accent() } else { OFF });
    c.text_centered(b.x + b.w / 2, b.y + b.h / 2 - 9, label, Size::Small, true, if on { rgb(255, 255, 255) } else { INK });
}

impl FrameApp {
    pub fn new() -> FrameApp {
        FrameApp { photos: 0 }
    }

    fn start_btn(r: Rect) -> Rect {
        Rect::new(r.x + 24, r.y + 110, 260, 48)
    }
    /// In a narrow window the screensavers' names don't fit side by side: they take two lines.
    /// In a narrow window the screensavers' names don't fit side by side: as many to a line
    /// as fit (each at least 124 wide), and how many lines that makes.
    fn saver_lines(r: Rect) -> (usize, usize) {
        let per = (((r.w - 248) / 132).max(1) as usize).min(SAVERS.len());
        (per, SAVERS.len().div_ceil(per))
    }
    fn row_y(r: Rect, i: i32) -> i32 {
        // (Closer together when the first row takes more lines, so the last still fits.)
        let lines = Self::saver_lines(r).1 as i32;
        if lines > 1 {
            r.y + 228 + i * 62 + if i > 0 { (lines - 1) * 42 } else { 0 }
        } else {
            r.y + 228 + i * 70
        }
    }
    /// The buttons of option row `i` (0 what, 1 wait, 2 photo time, 3 order).
    fn buttons(r: Rect, i: i32) -> Vec<(usize, Rect)> {
        let (n, bw) = match i {
            0 => (SAVERS.len(), 150),
            1 => (SAVER_WAIT.len(), 106),
            2 => (SLIDE_TIME.len(), 110),
            _ => (2, 130),
        };
        let x0 = r.x + 24 + 200;
        // How many side by side.
        let per = if i == 0 { Self::saver_lines(r).0 } else { n };
        let bw = bw.min((r.w - 224 - 24) / per as i32 - 8);
        (0..n).map(|k| (k, Rect::new(x0 + (k % per) as i32 * (bw + 8), Self::row_y(r, i) + 22 + (k / per) as i32 * 42, bw, 36))).collect()
    }

    pub fn draw(&self, c: &mut Canvas, r: Rect, s: &Settings) {
        c.fill_rect(r.x, r.y, r.w, r.h, rgb(250, 250, 252));
        c.text(r.x + 24, r.y + 20, "Photo Frame", Size::Large, true, INK);
        let about = if self.photos > 0 {
            format!("Shows your {} photos full screen, one after another, with the time and date.", count(self.photos))
        } else {
            String::from("Shows your photos full screen with the time and date. Import some photos first.")
        };
        c.text(r.x + 24, r.y + 68, &crate::photos::ellipsize(&about, r.w - 48, Size::Small, false), Size::Small, false, DIM);
        let b = Self::start_btn(r);
        c.round_rect(b.x, b.y, b.w, b.h, 10, crate::gfx::accent());
        c.text_centered(b.x + b.w / 2, b.y + 14, "Start the photo frame", Size::Small, true, rgb(255, 255, 255));
        c.text(b.x + b.w + 18, b.y + 14, "Move the mouse or press a key to stop it.", Size::Small, false, DIM);
        c.fill_rect(r.x + 24, r.y + 184, r.w - 48, 1, rgb(224, 228, 234));
        c.text(r.x + 24, r.y + 196, "Screensaver: when the computer isn't used for a while", Size::Small, true, INK);
        let labels = ["Show", "Start after", "Each photo for", "Order"];
        for i in 0..4 {
            c.text(r.x + 24, Self::row_y(r, i) + 30, labels[i as usize], Size::Small, true, DIM);
            let dim = i > 0 && s.saver == 2 || (i >= 2 && s.saver != 0);
            for (k, b) in Self::buttons(r, i) {
                let (label, on) = match i {
                    0 => (SAVERS[k], s.saver == k),
                    1 => (SAVER_WAIT[k].0, s.saver_wait == k),
                    2 => (SLIDE_TIME[k].0, s.slide_time == k),
                    _ => (["Mixed up", "In order"][k], s.shuffle == (k == 0)),
                };
                if dim && !on {
                    c.round_rect(b.x, b.y, b.w, b.h, 8, rgb(244, 245, 247));
                    c.text_centered(b.x + b.w / 2, b.y + b.h / 2 - 9, label, Size::Small, true, rgb(190, 194, 200));
                } else {
                    choice(c, b, label, on);
                }
            }
        }
        let note = "Tip: leave the photo frame running to use this computer as a digital photo frame.";
        c.text(r.x + 24, Self::row_y(r, 4) + 16, &crate::photos::ellipsize(note, r.w - 48, Size::Small, false), Size::Small, false, DIM);
    }

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect, s: &Settings) -> FrameAction {
        if Self::start_btn(r).contains(x, y) {
            return FrameAction::Start;
        }
        let mut n = *s;
        for i in 0..4 {
            for (k, b) in Self::buttons(r, i) {
                if b.contains(x, y) {
                    match i {
                        0 => n.saver = k,
                        1 => n.saver_wait = k,
                        2 => n.slide_time = k,
                        _ => n.shuffle = k == 0,
                    }
                }
            }
        }
        if n != *s {
            FrameAction::Change(n)
        } else {
            FrameAction::None
        }
    }
}

