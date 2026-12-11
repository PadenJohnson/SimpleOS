//! Software mouse cursor with save-under, so we never have to redraw the whole screen.
//! Drawn at 1x or 2x for the screen (so it stays easy to see with large text or on 4K
//! screens), times the size chosen in Settings > Mouse (up to 3x), white or black. Besides the
//! arrow there are the double arrows shown over a window's edges and corners (drag to change
//! its size). Shaking the mouse makes it big for a moment, to find it (`Shake`).

use alloc::vec::Vec;

use crate::screen::{Rgb, Screen};

/// The biggest sprite, and the biggest zoom (2 for the screen, 3 chosen, plus the finding boost).
const MAX: usize = 16;
const MAX_ZOOM: usize = 12;

/// Which picture the pointer shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    Arrow,
    /// Left and right (a window's side edge).
    ResizeH,
    /// Up and down (its top or bottom edge).
    ResizeV,
    /// Top-left to bottom-right (those corners).
    ResizeNwse,
    /// Top-right to bottom-left.
    ResizeNesw,
}

// X = black outline, . = white fill, space = transparent
const ARROW: [&str; 16] = [
    "X           ",
    "XX          ",
    "X.X         ",
    "X..X        ",
    "X...X       ",
    "X....X      ",
    "X.....X     ",
    "X......X    ",
    "X.......X   ",
    "X........X  ",
    "X.....XXXXX ",
    "X..X..X     ",
    "X.X X..X    ",
    "XX  X..X    ",
    "X    X..X   ",
    "     XXXX   ",
];

const RESIZE_H: [&str; 16] = [
    "                ",
    "                ",
    "     X    X     ",
    "    XX    XX    ",
    "   X.X    X.X   ",
    "  X..X    X..X  ",
    " X...XXXXXX...X ",
    "X..............X",
    "X..............X",
    " X...XXXXXX...X ",
    "  X..X    X..X  ",
    "   X.X    X.X   ",
    "    XX    XX    ",
    "     X    X     ",
    "                ",
    "                ",
];

const RESIZE_V: [&str; 16] = [
    "       XX       ",
    "      X..X      ",
    "     X....X     ",
    "    X......X    ",
    "   X........X   ",
    "  XXXXX..XXXXX  ",
    "      X..X      ",
    "      X..X      ",
    "      X..X      ",
    "      X..X      ",
    "  XXXXX..XXXXX  ",
    "   X........X   ",
    "    X......X    ",
    "     X....X     ",
    "      X..X      ",
    "       XX       ",
];

const RESIZE_NWSE: [&str; 16] = [
    "                ",
    "                ",
    "  XXXXXXXXX     ",
    "  X......X      ",
    "  X.....X       ",
    "  X....X     X  ",
    "  X.....X   XX  ",
    "  X..X...X X.X  ",
    "  X.X X...X..X  ",
    "  XX   X.....X  ",
    "  X     X....X  ",
    "       X.....X  ",
    "      X......X  ",
    "     XXXXXXXXX  ",
    "                ",
    "                ",
];

const RESIZE_NESW: [&str; 16] = [
    "                ",
    "                ",
    "     XXXXXXXXX  ",
    "      X......X  ",
    "       X.....X  ",
    "  X     X....X  ",
    "  XX   X.....X  ",
    "  X.X X...X..X  ",
    "  X..X...X X.X  ",
    "  X.....X   XX  ",
    "  X....X     X  ",
    "  X.....X       ",
    "  X......X      ",
    "  XXXXXXXXX     ",
    "                ",
    "                ",
];

/// Bigger than normal, the pointer is drawn from an outline (smooth at any size) instead of
/// enlarging the pixel picture: the shape's outline in sprite units (16 to a side, with half a
/// unit of margin), black (or white), and inside it the same outline moved in by one unit,
/// white (or black).
fn outline(shape: Shape) -> Vec<(f32, f32)> {
    let h: [(f32, f32); 10] = [(0.5, 8.0), (5.0, 3.5), (5.0, 6.5), (11.0, 6.5), (11.0, 3.5), (15.5, 8.0), (11.0, 12.5), (11.0, 9.5), (5.0, 9.5), (5.0, 12.5)];
    // Turned about the middle (cos 45 degrees, a little longer so it isn't smaller).
    let turn = |sgn: f32| -> Vec<(f32, f32)> {
        let k = 0.7071 * 1.1;
        h.iter().map(|&(x, y)| (8.0 + ((x - 8.0) - sgn * (y - 8.0)) * k, 8.0 + (sgn * (x - 8.0) + (y - 8.0)) * k)).collect()
    };
    match shape {
        Shape::Arrow => [(0.5, 0.5), (0.5, 15.5), (4.1, 12.1), (6.3, 16.7), (8.7, 15.7), (6.6, 11.4), (11.5, 11.4)].to_vec(),
        Shape::ResizeH => h.to_vec(),
        Shape::ResizeV => h.iter().map(|&(x, y)| (y, x)).collect(),
        Shape::ResizeNwse => turn(1.0),
        Shape::ResizeNesw => turn(-1.0),
    }
}

/// `p` moved inwards by `d` (each side moved in, the corners where neighbouring sides meet).
fn inset(p: &[(f32, f32)], d: f32) -> Vec<(f32, f32)> {
    let n = p.len();
    // Which way round it goes (screen coordinates: y down).
    let area: f32 = (0..n).map(|i| p[i].0 * p[(i + 1) % n].1 - p[(i + 1) % n].0 * p[i].1).sum();
    let s = if area > 0.0 { 1.0 } else { -1.0 };
    // Each side's line, moved in: a point on it and its direction.
    let side = |i: usize| {
        let (a, b) = (p[i], p[(i + 1) % n]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = libm::sqrtf(dx * dx + dy * dy).max(1e-6);
        let (nx, ny) = (-dy / len * s, dx / len * s);
        ((a.0 + nx * d, a.1 + ny * d), (dx, dy))
    };
    (0..n)
        .map(|i| {
            let (p1, d1) = side((i + n - 1) % n);
            let (p2, d2) = side(i);
            let den = d1.0 * d2.1 - d1.1 * d2.0;
            if den.abs() < 1e-6 {
                return p2;
            }
            let t = ((p2.0 - p1.0) * d2.1 - (p2.1 - p1.1) * d2.0) / den;
            (p1.0 + d1.0 * t, p1.1 + d1.1 * t)
        })
        .collect()
}

/// The coverage (0-255) of an outline at zoom `z`, in a square of `size` pixels.
fn coverage(pts: &[(f32, f32)], z: f32, size: usize) -> Vec<u8> {
    let mut r = crate::raster::Raster::new(size, size);
    r.move_to(pts[0].0 * z, pts[0].1 * z);
    for &(x, y) in &pts[1..] {
        r.line_to(x * z, y * z);
    }
    r.close();
    r.mask(false)
}

impl Shape {
    /// The picture, and where in it the pointer's position is (the hot spot).
    fn sprite(self) -> (&'static [&'static str; 16], usize, usize) {
        match self {
            Shape::Arrow => (&ARROW, 0, 0),
            Shape::ResizeH => (&RESIZE_H, 7, 7),
            Shape::ResizeV => (&RESIZE_V, 7, 7),
            Shape::ResizeNwse => (&RESIZE_NWSE, 7, 7),
            Shape::ResizeNesw => (&RESIZE_NESW, 7, 7),
        }
    }
}

pub struct Cursor {
    /// Where the sprite was drawn (its top-left corner) and how big.
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    /// For the screen (1 or 2), and the look chosen: times how big, and black (else white).
    base: usize,
    look: Look,
    shape: Shape,
    /// The pixels under the sprite's drawn (not see-through) pixels, in drawing order, and
    /// the picture and zoom they were drawn with.
    under: Vec<u32>,
    drawn: bool,
    drawn_as: (Shape, usize),
    /// The outline's coverage at the last zoom (shape, zoom, size, edge, fill).
    smooth: Option<(Shape, usize, usize, Vec<u8>, Vec<u8>)>,
    /// Shown by the display engine's own pointer plane instead (`intel::cursor_*`): for which
    /// screen (0 or 1), and the picture last given it (shape, zoom, dark, night light gains).
    hw: Option<usize>,
    hw_as: Option<(Shape, usize, bool, [u8; 3])>,
}

/// The pointer (the arrow, white with a black edge) for a recording of the screen: its
/// picture as `Cursor::picture` makes it (256 wide, premultiplied), its hot spot, and how
/// big it is. `z`: 1 as the screen shows it, 2 or more smooth and bigger.
pub fn recording_arrow(z: usize) -> (Vec<u32>, usize, usize, usize) {
    let mut c = Cursor::new();
    let (img, hx, hy) = c.picture(z);
    (img, hx, hy, if z < 2 { 16 } else { 17 * z })
}

/// How the pointer looks: how much bigger than normal (1 to 3, more while being found) and
/// whether it's black with a white edge instead of white with a black one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Look {
    pub size: usize,
    pub dark: bool,
}

impl Cursor {
    pub const fn new() -> Self {
        Self { x: 0, y: 0, w: 0, h: 0, base: 1, look: Look { size: 1, dark: false }, shape: Shape::Arrow, under: Vec::new(), drawn: false, drawn_as: (Shape::Arrow, 1), smooth: None, hw: None, hw_as: None }
    }

    /// Show the pointer with the display engine's own pointer plane (for screen `k`), if it
    /// has one Theos can use (the drawing never has to step round it, and moving it is one
    /// register written). True if it does.
    pub fn use_hardware(&mut self, s: &Screen, k: usize) -> bool {
        if self.hw.is_none() && crate::intel::cursor_ready(k) {
            self.hide(s);
            self.hw = Some(k);
            self.hw_as = None;
        }
        self.hw.is_some()
    }

    /// The pointer's picture as the pointer plane takes it: 256 by 256, colour weighed by
    /// how opaque it is (premultiplied), and its hot spot.
    fn picture(&mut self, z: usize) -> (alloc::vec::Vec<u32>, usize, usize) {
        let mut img = alloc::vec![0u32; 256 * 256];
        let (mut ec, mut fc) = (crate::screen::shown(Rgb(0, 0, 0)), crate::screen::shown(Rgb(255, 255, 255)));
        if self.look.dark {
            core::mem::swap(&mut ec, &mut fc);
        }
        let px = |c: Rgb, a: u32| a << 24 | (c.0 as u32 * a / 255) << 16 | (c.1 as u32 * a / 255) << 8 | c.2 as u32 * a / 255;
        if z < 2 {
            let (sprite, hx, hy) = self.shape.sprite();
            for (row, line) in sprite.iter().enumerate() {
                for (col, ch) in line.bytes().enumerate() {
                    match ch {
                        b'X' => img[row * 256 + col] = px(ec, 255),
                        b'.' => img[row * 256 + col] = px(fc, 255),
                        _ => {}
                    }
                }
            }
            return (img, hx, hy);
        }
        let size = 17 * z;
        if !matches!(&self.smooth, Some((sh, sz, _, _, _)) if *sh == self.shape && *sz == z) {
            let pts = outline(self.shape);
            let edge = coverage(&pts, z as f32, size);
            let fill = coverage(&inset(&pts, 1.15), z as f32, size);
            self.smooth = Some((self.shape, z, size, edge, fill));
        }
        let Some((_, _, size, edge, fill)) = &self.smooth else { return (img, 0, 0) };
        let size = (*size).min(256);
        for row in 0..size {
            for col in 0..size {
                let (e, f) = (edge[row * size + col] as u32, fill[row * size + col] as u32);
                // The edge colour where the outline covers, the fill over it.
                let a = 255 - (255 - e) * (255 - f) / 255;
                let ch = |c0: u8, c1: u8| (c0 as u32 * e * (255 - f) / 65025 + c1 as u32 * f / 255).min(a);
                img[row * 256 + col] = a << 24 | ch(ec.0, fc.0) << 16 | ch(ec.1, fc.1) << 8 | ch(ec.2, fc.2);
            }
        }
        let (hx, hy) = if self.shape == Shape::Arrow { (z / 2, z / 2) } else { (8 * z, 8 * z) };
        (img, hx, hy)
    }

    /// The pointer off this screen (the pointer plane switched off, or the pixels put back).
    pub fn away(&mut self, s: &Screen) {
        match self.hw {
            Some(k) => crate::intel::cursor_at(k, None),
            None => self.hide(s),
        }
    }

    /// 1 or 2, for the screen (call while hidden, e.g. right before a full redraw).
    pub fn set_zoom(&mut self, z: usize) {
        self.base = z.clamp(1, 2);
    }

    pub fn look(&self) -> Look {
        self.look
    }

    /// Size and colour (call while hidden).
    pub fn set_look(&mut self, look: Look) {
        self.look = Look { size: look.size.clamp(1, MAX_ZOOM / 2), dark: look.dark };
    }

    fn zoom(&self) -> usize {
        (self.base * self.look.size).min(MAX_ZOOM)
    }

    /// Show another picture from the next `show_at` on. True if it changed.
    pub fn set_shape(&mut self, shape: Shape) -> bool {
        let changed = self.shape != shape;
        self.shape = shape;
        changed
    }

    /// Restore the pixels that were under the cursor. (With the pointer plane there are none:
    /// it isn't in the picture, so drawing needn't step round it.)
    pub fn hide(&mut self, s: &Screen) {
        if !self.drawn || self.hw.is_some() {
            return;
        }
        let (shape, z) = self.drawn_as;
        if z >= 2 {
            // Drawn from the outline: every pixel it touched was kept.
            let mut k = 0;
            if let Some((_, _, size, edge, _)) = &self.smooth {
                for row in 0..self.h.min(*size) {
                    for col in 0..self.w.min(*size) {
                        if edge[row * size + col] != 0 {
                            s.put(self.x + col, self.y + row, self.under.get(k).copied().unwrap_or(0));
                            k += 1;
                        }
                    }
                }
            }
            self.drawn = false;
            return;
        }
        let (sprite, _, _) = shape.sprite();
        let mut k = 0;
        for row in 0..self.h {
            for col in 0..self.w {
                if matches!(sprite[row / z].as_bytes().get(col / z), Some(b'X' | b'.')) {
                    s.put(self.x + col, self.y + row, self.under.get(k).copied().unwrap_or(0));
                    k += 1;
                }
            }
        }
        self.drawn = false;
    }

    /// Move the pointer to (px, py): restore the old area, save the new one, draw the sprite
    /// with its hot spot there.
    pub fn show_at(&mut self, s: &Screen, px: usize, py: usize) {
        if let Some(k) = self.hw {
            // The pointer plane: a new picture when it looks different, then where.
            let z = self.zoom();
            let warm = crate::screen::shown(Rgb(255, 255, 255));
            let key = (self.shape, z, self.look.dark, [warm.0, warm.1, warm.2]);
            if self.hw_as != Some(key) {
                let (img, hx, hy) = self.picture(z);
                crate::intel::cursor_picture(&img, hx, hy);
                self.hw_as = Some(key);
            }
            crate::intel::cursor_at(k, Some((px as i32, py as i32)));
            return;
        }
        self.hide(s);
        let z = self.zoom();
        if z >= 2 {
            self.show_smooth(s, px, py, z);
            return;
        }
        let (sprite, hx, hy) = self.shape.sprite();
        let sw = sprite.iter().map(|r| r.len()).max().unwrap_or(0).min(MAX);
        let (x, y) = (px.saturating_sub(hx * z), py.saturating_sub(hy * z));
        let (w, h) = (sw * z, sprite.len().min(MAX) * z);
        self.x = x;
        self.y = y;
        self.w = w;
        self.h = h;
        let (mut edge, mut fill) = (s.pack(crate::screen::shown(Rgb(0, 0, 0))), s.pack(crate::screen::shown(Rgb(255, 255, 255))));
        if self.look.dark {
            core::mem::swap(&mut edge, &mut fill);
        }
        // Only the drawn pixels are kept and restored (reading the screen's memory is slow).
        self.under.clear();
        for row in 0..h {
            for col in 0..w {
                if matches!(sprite[row / z].as_bytes().get(col / z), Some(b'X' | b'.')) {
                    self.under.push(s.get(x + col, y + row));
                }
            }
        }
        for row in 0..h {
            for col in 0..w {
                match sprite[row / z].as_bytes().get(col / z) {
                    Some(b'X') => s.put(x + col, y + row, edge),
                    Some(b'.') => s.put(x + col, y + row, fill),
                    _ => {}
                }
            }
        }
        self.drawn = true;
        self.drawn_as = (self.shape, z);
    }

    /// Drawn from its outline, smooth, at zoom `z`.
    fn show_smooth(&mut self, s: &Screen, px: usize, py: usize, z: usize) {
        let size = 17 * z;
        if !matches!(&self.smooth, Some((sh, sz, _, _, _)) if *sh == self.shape && *sz == z) {
            let pts = outline(self.shape);
            let edge = coverage(&pts, z as f32, size);
            let fill = coverage(&inset(&pts, 1.15), z as f32, size);
            self.smooth = Some((self.shape, z, size, edge, fill));
        }
        let Some((_, _, size, edge, fill)) = &self.smooth else { return };
        let size = *size;
        // The hot spot: the arrow's tip, the middle of the double arrows.
        let (hx, hy) = if self.shape == Shape::Arrow { (z / 2, z / 2) } else { (8 * z, 8 * z) };
        let (x, y) = (px.saturating_sub(hx), py.saturating_sub(hy));
        (self.x, self.y, self.w, self.h) = (x, y, size, size);
        let (mut ec, mut fc) = (crate::screen::shown(Rgb(0, 0, 0)), crate::screen::shown(Rgb(255, 255, 255)));
        if self.look.dark {
            core::mem::swap(&mut ec, &mut fc);
        }
        let blend = |a: Rgb, b: &Rgb, k: u8| -> Rgb {
            let (k, l) = (k as u32, 255 - k as u32);
            Rgb(((a.0 as u32 * l + b.0 as u32 * k) / 255) as u8, ((a.1 as u32 * l + b.1 as u32 * k) / 255) as u8, ((a.2 as u32 * l + b.2 as u32 * k) / 255) as u8)
        };
        self.under.clear();
        for row in 0..size {
            for col in 0..size {
                let e = edge[row * size + col];
                if e == 0 {
                    continue;
                }
                let old = s.get(x + col, y + row);
                self.under.push(old);
                let c = blend(blend(s.unpack(old), &ec, e), &fc, fill[row * size + col]);
                s.put(x + col, y + row, s.pack(c));
            }
        }
        self.drawn = true;
        self.drawn_as = (self.shape, z);
    }
}

/// Finding the pointer: shaking the mouse (quickly back and forth, at least four turns within
/// about a second) makes it big for a moment.
pub struct Shake {
    last: Option<(i32, i32)>,
    /// Per axis: the direction moving in (-1, 0, 1), how far so far, and since when (ticks).
    dir: [i32; 2],
    run: [i32; 2],
    since: [u64; 2],
    /// Per axis: when the last quick turns happened (ticks), newest last.
    turns: [Vec<u64>; 2],
    /// Big until then (ticks).
    until: u64,
}

/// How long the pointer stays big after the shaking stops, and how long it takes to shrink.
const SHOW: u64 = 80;
const SHRINK: u64 = 30;

impl Shake {
    pub const fn new() -> Self {
        Shake { last: None, dir: [0; 2], run: [0; 2], since: [0; 2], turns: [Vec::new(), Vec::new()], until: 0 }
    }

    /// The pointer moved to (x, y) at `now` (ticks, 100 a second). True if that was a shake:
    /// four quick turns back and forth along one direction within a little over a second.
    /// A turn counts after a real stroke (at least 40 pixels, not a wobble) that took at most
    /// a quarter of a second: moving across the screen and back to click something, however
    /// often, isn't a shake (on a laptop's touchpad, from the menu on the left to the switches
    /// on the right and back, it was taken for one).
    pub fn feed(&mut self, x: i32, y: i32, now: u64) -> bool {
        let Some((lx, ly)) = self.last.replace((x, y)) else { return false };
        let mut shook = false;
        for (a, d) in [x - lx, y - ly].into_iter().enumerate() {
            if d == 0 {
                continue;
            }
            let sign = d.signum();
            if sign != self.dir[a] {
                if self.dir[a] != 0 && self.run[a] >= 40 && now.saturating_sub(self.since[a]) <= 25 {
                    self.turns[a].push(now);
                }
                self.dir[a] = sign;
                self.run[a] = 0;
                self.since[a] = now;
            }
            self.run[a] += d.abs();
        }
        for t in &mut self.turns {
            t.retain(|&at| now.saturating_sub(at) <= 120);
        }
        if self.turns.iter().any(|t| t.len() >= 4) {
            self.turns = [Vec::new(), Vec::new()];
            shook = true;
            self.until = now + SHOW;
        }
        shook
    }

    /// How much bigger than its size the pointer is now (0 when not being found).
    pub fn boost(&self, now: u64) -> usize {
        if now < self.until {
            3
        } else if now < self.until + SHRINK {
            (3 - ((now - self.until) * 3 / SHRINK) as usize).max(1)
        } else {
            0
        }
    }
}
