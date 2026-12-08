//! Driving the editors as a person would: key presses (as the keyboard sends them), clicks
//! on buttons found by their labels, and a tally of what was checked.

use crate::gfx::Canvas;

pub struct Tally {
    pub out: String,
    pub ok: usize,
    pub failed: Vec<String>,
    pub area: String,
}

impl Tally {
    pub fn new(out: &str) -> Tally {
        Tally { out: String::from(out), ok: 0, failed: Vec::new(), area: String::new() }
    }
    pub fn area(&mut self, a: &str) {
        self.area = String::from(a);
        println!("== {}", a);
    }
    pub fn check(&mut self, what: &str, got: &str, want: &str) {
        if got == want {
            self.ok += 1;
            println!("ok    {}", what);
        } else {
            println!("FAIL  {}: got {:?}, wanted {:?}", what, got, want);
            self.failed.push(format!("{}: {}", self.area, what));
        }
    }
    pub fn yes(&mut self, what: &str, v: bool) {
        self.check(what, if v { "yes" } else { "no" }, "yes");
    }
    pub fn near(&mut self, what: &str, got: f64, want: f64, tol: f64) {
        if (got - want).abs() <= tol {
            self.ok += 1;
            println!("ok    {} ({})", what, got);
        } else {
            println!("FAIL  {}: got {}, wanted {} (within {})", what, got, want, tol);
            self.failed.push(format!("{}: {}", self.area, what));
        }
    }
    pub fn finish(&self) {
        println!("{} checks, {} failed", self.ok + self.failed.len(), self.failed.len());
        for f in &self.failed {
            println!("  failed: {}", f);
        }
        if !self.failed.is_empty() {
            std::process::exit(1);
        }
    }
    pub fn save(&self, name: &str, bytes: &[u8]) {
        std::fs::write(format!("{}/{}", self.out, name), bytes).unwrap();
    }
    pub fn picture(&self, name: &str, c: &Canvas) {
        png(&format!("{}/{}.png", self.out, name), c.w, c.h, &c.px);
    }
}

/// The scancodes (set 1) that type `ch`, with Shift if it needs it.
pub fn scancodes(ch: char) -> Vec<u8> {
    const ROWS: [(u8, &str, &str); 4] = [(0x02, "1234567890-=", "!@#$%^&*()_+"), (0x10, "qwertyuiop[]", "QWERTYUIOP{}"), (0x1E, "asdfghjkl;'`", "ASDFGHJKL:\"~"), (0x2B, "\\zxcvbnm,./", "|ZXCVBNM<>?")];
    match ch {
        ' ' => return vec![0x39, 0xB9],
        '\n' => return vec![0x1C, 0x9C],
        '\t' => return vec![0x0F, 0x8F],
        _ => {}
    }
    for (base, lo, hi) in ROWS {
        if let Some(i) = lo.chars().position(|c| c == ch) {
            let sc = base + i as u8;
            return vec![sc, sc | 0x80];
        }
        if let Some(i) = hi.chars().position(|c| c == ch) {
            let sc = base + i as u8;
            return vec![0x2A, sc, sc | 0x80, 0xAA];
        }
    }
    panic!("can't type {:?}", ch)
}

/// Ctrl + a key.
pub fn ctrl(sc: u8) -> Vec<u8> {
    vec![0x1D, sc, sc | 0x80, 0x9D]
}
pub fn shift(sc: u8) -> Vec<u8> {
    vec![0x2A, sc, sc | 0x80, 0xAA]
}
pub fn key(sc: u8) -> Vec<u8> {
    vec![sc, sc | 0x80]
}
pub const ENTER: u8 = 0x1C;
pub const LEFT: u8 = 0x4B;
pub const RIGHT: u8 = 0x4D;
pub const UP: u8 = 0x48;
pub const DOWN: u8 = 0x50;
pub const HOME: u8 = 0x47;
pub const END: u8 = 0x4F;
pub const TAB: u8 = 0x0F;
pub const BACKSPACE: u8 = 0x0E;
pub const DELETE: u8 = 0x53;
pub const ESC: u8 = 0x01;

/// The window sizes every control must be usable at: an editor's own window on a small
/// screen, the emulator's screen, a common laptop's and a desktop's (each less the taskbar).
pub const SIZES: [(i32, i32); 4] = [(820, 520), (1024, 690), (1366, 690), (1920, 1000)];

/// Rectangles that share any pixels.
pub fn overlap(a: &crate::gfx::Rect, b: &crate::gfx::Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

/// Every control usable: wholly inside the window, none on top of another, at least 24 by
/// 24 pixels, its words fitting inside it. Returns what's wrong (empty: nothing).
pub fn layout_faults(controls: &[(String, crate::gfx::Rect)], r: crate::gfx::Rect, words: bool) -> Vec<String> {
    let mut out = Vec::new();
    for (i, (name, b)) in controls.iter().enumerate() {
        if b.x < r.x || b.y < r.y || b.x + b.w > r.x + r.w || b.y + b.h > r.y + r.h {
            out.push(format!("{:?} is outside the window ({},{} {}x{})", name, b.x, b.y, b.w, b.h));
        }
        if b.w < 24 || b.h < 24 {
            out.push(format!("{:?} is too small ({}x{})", name, b.w, b.h));
        }
        // (Buttons the size of an icon show a picture, not their name.)
        if words && !name.is_empty() && name.chars().count() > 1 && b.w > 48 && crate::gfx::text_width(name, crate::gfx::Size::Small, true) > b.w - 4 {
            out.push(format!("{:?} doesn't fit its button ({} px wide)", name, b.w));
        }
        for (other, c) in controls.iter().skip(i + 1) {
            if overlap(b, c) {
                out.push(format!("{:?} and {:?} overlap", name, other));
            }
        }
    }
    out
}

pub fn png(path: &str, w: usize, h: usize, px: &[u32]) {
    let mut raw = Vec::with_capacity((w * 3 + 1) * h);
    for y in 0..h {
        raw.push(0);
        for x in 0..w {
            let p = px[y * w + x];
            raw.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
        }
    }
    let z = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let chunk = |out: &mut Vec<u8>, t: &[u8], d: &[u8]| {
        out.extend_from_slice(&(d.len() as u32).to_be_bytes());
        let mut c = t.to_vec();
        c.extend_from_slice(d);
        out.extend_from_slice(&c);
        let crc = crate::math::check::crc32(&c);
        out.extend_from_slice(&crc.to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    std::fs::write(path, out).unwrap();
}
