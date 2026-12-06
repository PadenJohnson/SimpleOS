//! Falling sand: a picture of cells, each empty, sand, water or stone, and a few rules
//! applied over and over from the bottom up. Sand falls, or slides off to a side if it can,
//! so it piles up in slopes; it sinks through water. Water falls, or runs to the side, so it
//! spreads flat. Stone stays put. Paint with any of them, or rub them out.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::paint::{mix, rgb};
use super::Scene;

const EMPTY: u8 = 0;
const SAND: u8 = 1;
const WATER: u8 = 2;
const STONE: u8 = 3;

/// Pixels a cell is across.
const CELL: usize = 4;

pub struct SandScene {
    w: usize,
    h: usize,
    /// Each cell's stuff, and a shade of its own (so sand looks grainy).
    stuff: Vec<u8>,
    shade: Vec<u8>,
    /// What painting puts down (EMPTY rubs out), and whether sand pours by itself.
    brush: u8,
    pour: bool,
    rng: u32,
    frame: u32,
    view: (usize, usize),
}

impl SandScene {
    pub fn new(w: usize, h: usize, seed: u32) -> SandScene {
        let (cw, ch) = ((w / CELL).max(8), (h / CELL).max(8));
        let mut s = SandScene { w: cw, h: ch, stuff: vec![EMPTY; cw * ch], shade: vec![0; cw * ch], brush: SAND, pour: true, rng: seed | 1, frame: 0, view: (w, h) };
        // Something to fall on: a stone shelf or two.
        for x in cw / 5..cw * 2 / 5 {
            s.stuff[(ch * 2 / 3) * cw + x] = STONE;
        }
        for x in cw * 3 / 5..cw * 4 / 5 {
            let y = ch / 2 + (x - cw * 3 / 5) / 3;
            s.stuff[y * cw + x] = STONE;
        }
        s
    }

    #[inline]
    fn rand(&mut self) -> u32 {
        // xorshift
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        x
    }

    fn put(&mut self, x: i32, y: i32, what: u8) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let k = y as usize * self.w + x as usize;
        if what == EMPTY || self.stuff[k] == EMPTY || (what == STONE) {
            self.stuff[k] = what;
            self.shade[k] = (self.rand() & 31) as u8;
        }
    }

    /// The brush (a disc of cells) at a picture point.
    fn paint(&mut self, x: f32, y: f32) {
        let (cx, cy) = ((x / CELL as f32) as i32, (y / CELL as f32) as i32);
        let r = if self.brush == STONE || self.brush == EMPTY { 3 } else { 4 };
        for dy in -r..=r {
            for dx in -r..=r {
                if dx * dx + dy * dy <= r * r && (self.brush == STONE || self.brush == EMPTY || self.rand() % 3 == 0) {
                    let b = self.brush;
                    self.put(cx + dx, cy + dy, b);
                }
            }
        }
    }

    /// The rules once over, bottom row first (each row's cells in a random-ish order: left
    /// to right one time, right to left the next, so nothing drifts one way).
    fn update(&mut self) {
        let (w, h) = (self.w, self.h);
        self.frame = self.frame.wrapping_add(1);
        let mut moved = vec![false; w * h];
        for y in (0..h - 1).rev() {
            let flip = (self.frame + y as u32) % 2 == 0;
            for i in 0..w {
                let x = if flip { w - 1 - i } else { i };
                let k = y * w + x;
                let what = self.stuff[k];
                if moved[k] || (what != SAND && what != WATER) {
                    continue;
                }
                let below = k + w;
                // Sand goes where there's nothing or water; water only where there's nothing.
                let free = |s: &Self, j: usize| s.stuff[j] == EMPTY || (what == SAND && s.stuff[j] == WATER);
                let side: i32 = if self.rand() & 1 == 0 { -1 } else { 1 };
                let mut to = None;
                if free(self, below) {
                    to = Some(below);
                } else {
                    for d in [side, -side] {
                        let nx = x as i32 + d;
                        if nx >= 0 && (nx as usize) < w && free(self, below - x + nx as usize) {
                            to = Some(below - x + nx as usize);
                            break;
                        }
                    }
                    if to.is_none() && what == WATER {
                        // Water runs along, a few cells if it can.
                        for d in [side, -side] {
                            let mut nx = x as i32;
                            for _ in 0..3 {
                                let t = nx + d;
                                if t < 0 || t as usize >= w || self.stuff[y * w + t as usize] != EMPTY {
                                    break;
                                }
                                nx = t;
                            }
                            if nx != x as i32 {
                                to = Some(y * w + nx as usize);
                                break;
                            }
                        }
                    }
                }
                if let Some(j) = to {
                    self.stuff.swap(k, j);
                    self.shade.swap(k, j);
                    moved[j] = true;
                }
            }
        }
    }

    /// How many cells of each (empty, sand, water, stone).
    pub fn count(&self) -> [usize; 4] {
        let mut c = [0usize; 4];
        for &s in &self.stuff {
            c[s as usize] += 1;
        }
        c
    }
}

impl Scene for SandScene {
    fn step(&mut self, _dt: f32) {
        if self.pour {
            // A trickle from the top, wandering a little.
            let x = (self.w / 2) as i32 + (libm::sinf(self.frame as f32 * 0.012) * self.w as f32 * 0.3) as i32;
            for _ in 0..8 {
                let dx = (self.rand() % 5) as i32 - 2;
                self.put(x + dx, 1, SAND);
            }
        }
        self.update();
        self.update();
    }

    fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32) {
        let back = rgb(24, 28, 40);
        for y in 0..h {
            let cy = (y / CELL).min(self.h - 1);
            for x in 0..w {
                let k = cy * self.w + (x / CELL).min(self.w - 1);
                let s = self.shade[k] as u32;
                let c = match self.stuff[k] {
                    SAND => mix(rgb(232, 196, 120), rgb(196, 150, 80), s * 8),
                    WATER => mix(rgb(60, 130, 220), rgb(90, 160, 240), s * 8),
                    STONE => mix(rgb(120, 120, 128), rgb(90, 90, 98), s * 8),
                    _ => back,
                };
                out[y * w + x] = c | mark;
            }
        }
    }

    fn press(&mut self, x: f32, y: f32) {
        self.paint(x, y);
    }

    fn drag(&mut self, a: (f32, f32), b: (f32, f32), _dt: f32) {
        // Along the way, so a quick drag leaves no gaps.
        let steps = libm::ceilf((b.0 - a.0).abs().max((b.1 - a.1).abs()) / (CELL as f32 * 2.0)).max(1.0) as usize;
        for k in 1..=steps {
            let t = k as f32 / steps as f32;
            self.paint(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        }
    }

    fn buttons(&self) -> Vec<(&'static str, bool)> {
        vec![("Sand", self.brush == SAND), ("Water", self.brush == WATER), ("Stone", self.brush == STONE), ("Rub out", self.brush == EMPTY), ("Pours by itself", self.pour), ("Clear", false)]
    }

    fn button(&mut self, i: usize) {
        match i {
            0 => self.brush = SAND,
            1 => self.brush = WATER,
            2 => self.brush = STONE,
            3 => self.brush = EMPTY,
            4 => self.pour = !self.pour,
            _ => {
                let (w, h) = self.view;
                let (brush, pour, rng) = (self.brush, self.pour, self.rng);
                *self = SandScene::new(w, h, rng);
                self.brush = brush;
                self.pour = pour;
            }
        }
    }

    fn hint(&self) -> &'static str {
        "Paint with the stuff chosen"
    }

    fn figures(&self) -> String {
        let c = self.count();
        format!("{} x {} cells: {} of sand, {} of water", self.w, self.h, c[1], c[2])
    }
}

