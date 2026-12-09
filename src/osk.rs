//! The on-screen keyboard, for touch screens: big keys along the bottom of the screen, opened
//! from the keyboard button in the taskbar (there once a touch screen has been used). Each key
//! is sent as a real key press, so every text box in every app takes it: letters (Shift for
//! one capital, twice for all capitals), numbers and symbols (the "123" page), Backspace,
//! Enter, Space, the arrow keys, and Hide.

use alloc::vec::Vec;

use crate::gfx::{rgb, Canvas, Rect, Size};

#[derive(Clone, Copy, PartialEq, Debug)]
enum K {
    Char(char),
    Shift,
    Back,
    Enter,
    Space,
    Page,
    Left,
    Right,
    Hide,
}

/// What pressing a key does: scancodes to send (set 1: press then release; Shift around a
/// capital or symbol), or hide the keyboard.
pub enum OskAction {
    None,
    Redraw,
    Keys(Vec<u8>),
    Hide,
}

pub struct Osk {
    pub open: bool,
    symbols: bool,
    /// Shift for the next key, or (pressed twice) for every key.
    shift: bool,
    caps: bool,
}

const LETTERS: [&str; 3] = ["qwertyuiop", "asdfghjkl", "zxcvbnm"];
const SYMBOLS: [&str; 3] = ["1234567890", "-/:;()$&@\"", ".,?!'#%*+="];

/// A character's set 1 scancode and whether it needs Shift (US layout).
fn scancode(c: char) -> Option<(u8, bool)> {
    const ROWS: [(u8, &str, &str); 4] = [(0x02, "1234567890-=", "!@#$%^&*()_+"), (0x10, "qwertyuiop[]", "QWERTYUIOP{}"), (0x1E, "asdfghjkl;'`", "ASDFGHJKL:\"~"), (0x2B, "\\zxcvbnm,./", "|ZXCVBNM<>?")];
    for (first, plain, shifted) in ROWS {
        if let Some(i) = plain.find(c) {
            return Some((first + i as u8, false));
        }
        if let Some(i) = shifted.find(c) {
            return Some((first + i as u8, true));
        }
    }
    None
}

impl Osk {
    pub fn new() -> Osk {
        Osk { open: false, symbols: false, shift: false, caps: false }
    }

    /// Where it goes on screen `m` (the bottom, above the taskbar's room `bar`).
    pub fn rect(m: Rect, bar: i32) -> Rect {
        let h = (m.h * 2 / 5).clamp(220, 330);
        let w = m.w.min(1100);
        Rect::new(m.x + (m.w - w) / 2, m.y + m.h - bar - h, w, h)
    }

    /// The keys and where they are.
    fn keys(&self, r: Rect) -> Vec<(K, Rect)> {
        let rows = if self.symbols { SYMBOLS } else { LETTERS };
        let pad = 8;
        let kh = (r.h - pad * 5) / 4;
        let kw = (r.w - pad * 11) / 10;
        let mut v = Vec::new();
        for (ri, row) in rows.iter().enumerate() {
            let y = r.y + pad + ri as i32 * (kh + pad);
            let n = row.chars().count() as i32;
            // The third row has Shift before it and Backspace after it.
            let extra = if ri == 2 { 2 } else { 0 };
            // (Narrower keys where a row wouldn't fit: ten symbols with Shift and Delete.)
            let avail = r.w - 2 * pad;
            let kw = if n * kw + (n - 1) * pad + extra * (kw * 3 / 2 + pad) > avail { (2 * (avail - (n - 1) * pad - extra * pad)) / (2 * n + 3 * extra) } else { kw };
            let total = n * kw + (n - 1) * pad + extra * (kw * 3 / 2 + pad);
            let mut x = r.x + (r.w - total) / 2;
            if ri == 2 {
                v.push((K::Shift, Rect::new(x, y, kw * 3 / 2, kh)));
                x += kw * 3 / 2 + pad;
            }
            for c in row.chars() {
                v.push((K::Char(c), Rect::new(x, y, kw, kh)));
                x += kw + pad;
            }
            if ri == 2 {
                v.push((K::Back, Rect::new(x, y, kw * 3 / 2, kh)));
            }
        }
        // The bottom row: 123, left, space, right, Enter, Hide.
        let y = r.y + pad + 3 * (kh + pad);
        let mut x = r.x + pad;
        for (k, units) in [(K::Page, 3), (K::Left, 2), (K::Space, 10), (K::Right, 2), (K::Enter, 3), (K::Hide, 3)] {
            let w = (r.w - pad * 7) * units / 23;
            v.push((k, Rect::new(x, y, w, kh)));
            x += w + pad;
        }
        v
    }

    pub fn draw(&self, c: &mut Canvas, r: Rect) {
        c.shadow(r.x, r.y + 4, r.w, r.h, 16, 18, 80);
        c.round_rect(r.x, r.y, r.w, r.h, 16, rgb(214, 219, 228));
        for (k, b) in self.keys(r) {
            let dark = !matches!(k, K::Char(_) | K::Space);
            let on = matches!(k, K::Shift) && (self.shift || self.caps);
            let bg = if on { crate::gfx::accent() } else if dark { rgb(182, 189, 202) } else { rgb(252, 252, 254) };
            c.round_rect(b.x, b.y + 2, b.w, b.h, 8, rgb(150, 156, 168));
            c.round_rect(b.x, b.y, b.w, b.h, 8, bg);
            let upper = self.shift || self.caps;
            let mut buf = [0u8; 4];
            let label: &str = match k {
                K::Char(ch) => {
                    let ch = if upper && !self.symbols { ch.to_ascii_uppercase() } else { ch };
                    ch.encode_utf8(&mut buf)
                }
                K::Shift => if self.caps { "CAPS" } else { "Shift" },
                K::Back => "Delete",
                K::Enter => "Enter",
                K::Space => "",
                K::Page => if self.symbols { "ABC" } else { "123" },
                K::Left => "<",
                K::Right => ">",
                K::Hide => "Hide",
            };
            let big = matches!(k, K::Char(_));
            let size = if big { Size::Large } else { Size::Small };
            let ink = if on { rgb(255, 255, 255) } else { rgb(28, 32, 40) };
            let ty = b.y + b.h / 2 - if big { 18 } else { 9 };
            c.text_centered(b.x + b.w / 2, ty, label, size, !matches!(k, K::Char(_)), ink);
        }
    }

    pub fn press(&mut self, x: i32, y: i32, r: Rect) -> OskAction {
        let Some((k, _)) = self.keys(r).into_iter().find(|(_, b)| b.contains(x, y)) else { return OskAction::None };
        let tap = |sc: u8| alloc::vec![sc, sc | 0x80];
        match k {
            K::Char(ch) => {
                let ch = if (self.shift || self.caps) && !self.symbols { ch.to_ascii_uppercase() } else { ch };
                let Some((sc, shifted)) = scancode(ch) else { return OskAction::None };
                self.shift = false;
                // (Marked so it types what the key here says, whatever layout the real
                // keyboard has.)
                let mark = crate::keys::AS_LABELLED;
                OskAction::Keys(if shifted { alloc::vec![0x2A, mark, sc, sc | 0x80, 0xAA] } else { alloc::vec![mark, sc, sc | 0x80] })
            }
            K::Shift => {
                // Once: the next key; again: every key (caps); again: off.
                if self.caps {
                    self.caps = false;
                    self.shift = false;
                } else if self.shift {
                    self.caps = true;
                    self.shift = false;
                } else {
                    self.shift = true;
                }
                OskAction::Redraw
            }
            K::Back => OskAction::Keys(tap(0x0E)),
            K::Enter => OskAction::Keys(tap(0x1C)),
            K::Space => OskAction::Keys(tap(0x39)),
            K::Left => OskAction::Keys(alloc::vec![0xE0, 0x4B, 0xE0, 0xCB]),
            K::Right => OskAction::Keys(alloc::vec![0xE0, 0x4D, 0xE0, 0xCD]),
            K::Page => {
                self.symbols = !self.symbols;
                OskAction::Redraw
            }
            K::Hide => {
                self.open = false;
                OskAction::Hide
            }
        }
    }
}
