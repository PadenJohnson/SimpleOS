//! Sudoku: fill the grid so every row, column and 3x3 box has 1 to 9. Puzzles are made on
//! the spot and always have exactly one answer.
//!
//! Drawn in 3D on the games' stage: a wooden board seen from above and a little towards the
//! player, the numbers as tiles standing on it (the puzzle's own dark, the player's light,
//! one that clashes red). A number put in drops onto its square; the chosen square's tile
//! is lifted a little; notes are written on the board; and when the puzzle is solved a wave
//! runs through the tiles.

use alloc::format;
use alloc::string::String;

use super::stage::{self, Batch, Look, Show, Stage};
use super::{banner, button, rand_below, shuffle, time_text, GameAction, Scores, Sfx, Sound};
use crate::g3d::math::Mat4;
use crate::g3d::mesh::Mesh;
use crate::g3d::Texture;
use crate::gfx::{rgb, Canvas, Rect, Size};
use crate::interrupts::HZ;

/// A tile: this wide of its square and this high.
const TILE: f32 = 0.86;
const HIGH: f32 = 0.2;
/// The frame round the board, and how far the board stands above the table.
const FRAME: f32 = 0.3;
const BASE: f32 = 0.2;
/// A number takes this long to drop onto its square (microseconds); the wave when it's
/// solved lasts this long.
const DROP_US: u64 = 260_000;
const WAVE_US: u64 = 2_400_000;
/// The header above the board, and the panel of numbers beside it.
const HEAD: i32 = 56;
const SIDE: i32 = 244;

const LEVELS: [(usize, &str); 3] = [(40, "Easy"), (32, "Medium"), (26, "Hard")];

pub struct Sudoku {
    level: usize,
    solution: [u8; 81],
    given: [bool; 81],
    cells: [u8; 81],
    notes: [u16; 81],
    sel: usize,
    notes_mode: bool,
    won: bool,
    start: u64,
    secs: u32,
    started: bool,
    new_best: bool,
    // ---- how it's shown
    stage: Stage,
    /// When each square's number was put in, and when the puzzle was solved (microseconds;
    /// 0: long ago or not).
    placed: [u64; 81],
    won_at: u64,
    /// The board's face (squares, lines, notes) and what it was drawn for; the tiles' faces.
    face: Option<(u64, Texture)>,
    digits: Option<Texture>,
    tile: Mesh,
}

fn ok(g: &[u8; 81], i: usize, v: u8) -> bool {
    let (r, c) = (i / 9, i % 9);
    for k in 0..9 {
        if g[r * 9 + k] == v || g[k * 9 + c] == v {
            return false;
        }
    }
    let (br, bc) = (r / 3 * 3, c / 3 * 3);
    for y in br..br + 3 {
        for x in bc..bc + 3 {
            if g[y * 9 + x] == v {
                return false;
            }
        }
    }
    true
}

/// Fill the grid (random order). True when complete.
fn fill(g: &mut [u8; 81]) -> bool {
    let Some(i) = g.iter().position(|&v| v == 0) else { return true };
    let mut order = [1u8, 2, 3, 4, 5, 6, 7, 8, 9];
    shuffle(&mut order);
    for v in order {
        if ok(g, i, v) {
            g[i] = v;
            if fill(g) {
                return true;
            }
            g[i] = 0;
        }
    }
    false
}

/// Count solutions, stopping at `limit`.
fn count(g: &mut [u8; 81], limit: u32) -> u32 {
    // The empty cell with the fewest choices.
    let mut best: Option<(usize, u32)> = None;
    for i in 0..81 {
        if g[i] == 0 {
            let n = (1..=9).filter(|&v| ok(g, i, v)).count() as u32;
            if n == 0 {
                return 0;
            }
            if best.is_none_or(|b| n < b.1) {
                best = Some((i, n));
            }
        }
    }
    let Some((i, _)) = best else { return 1 };
    let mut total = 0;
    for v in 1..=9 {
        if ok(g, i, v) {
            g[i] = v;
            total += count(g, limit - total);
            g[i] = 0;
            if total >= limit {
                break;
            }
        }
    }
    total
}

impl Sudoku {
    pub fn new() -> Sudoku {
        let mut s = Sudoku {
            level: 0,
            solution: [0; 81],
            given: [false; 81],
            cells: [0; 81],
            notes: [0; 81],
            sel: 40,
            notes_mode: false,
            won: false,
            start: 0,
            secs: 0,
            started: false,
            new_best: false,
            stage: Stage::new(),
            placed: [0; 81],
            won_at: 0,
            face: None,
            digits: None,
            tile: stage::block(TILE, TILE, HIGH, 0.05),
        };
        s.generate(0);
        s
    }

    fn generate(&mut self, level: usize) {
        self.level = level;
        let mut g = [0u8; 81];
        fill(&mut g);
        self.solution = g;
        // Take numbers away while the answer stays unique.
        let mut order: [usize; 81] = core::array::from_fn(|i| i);
        shuffle(&mut order);
        let mut left = 81;
        for &i in order.iter() {
            if left <= LEVELS[level].0 {
                break;
            }
            let v = g[i];
            g[i] = 0;
            let mut t = g;
            if count(&mut t, 2) != 1 {
                g[i] = v;
            } else {
                left -= 1;
            }
        }
        self.cells = g;
        self.given = core::array::from_fn(|i| g[i] != 0);
        self.notes = [0; 81];
        self.won = false;
        self.started = false;
        self.secs = 0;
        self.new_best = false;
        self.placed = [0; 81];
        self.won_at = 0;
        self.sel = (0..81).find(|&i| g[i] == 0).unwrap_or(0);
        let _ = rand_below(1);
    }

    fn clash(&self, i: usize) -> bool {
        let v = self.cells[i];
        if v == 0 {
            return false;
        }
        let mut g = self.cells;
        g[i] = 0;
        !ok(&g, i, v)
    }

    // ---- layout ---------------------------------------------------------------------------

    /// Where the stage is in the window.
    fn view(r: Rect) -> Rect {
        Rect::new(r.x, r.y + HEAD, (r.w - SIDE).max(1), (r.h - HEAD).max(1))
    }
    fn level_button(r: Rect, k: usize) -> Rect {
        Rect::new(r.x + 12 + k as i32 * 96, r.y + 12, 88, 34)
    }
    fn pad(r: Rect, k: usize) -> Rect {
        let px = r.x + r.w - SIDE + 14;
        Rect::new(px + (k % 3) as i32 * 72, r.y + HEAD + 14 + (k / 3) as i32 * 64, 64, 56)
    }
    fn erase_button(r: Rect) -> Rect {
        let p = Self::pad(r, 9);
        Rect::new(p.x, p.y + 8, 100, 40)
    }
    fn notes_button(r: Rect) -> Rect {
        let p = Self::pad(r, 9);
        Rect::new(p.x + 108, p.y + 8, 100, 40)
    }
    fn new_button(r: Rect) -> Rect {
        let p = Self::pad(r, 9);
        Rect::new(p.x, p.y + 56, 208, 40)
    }

    /// The middle of square `i` on the board (x to the right, y away from the player).
    fn place(i: usize) -> [f32; 2] {
        [(i % 9) as f32 - 4.0, 4.0 - (i / 9) as f32]
    }

    /// Anything still moving: a number dropping, the wave.
    fn moving(&self, now: u64) -> bool {
        (self.won_at != 0 && now < self.won_at + WAVE_US) || self.placed.iter().any(|&t| t != 0 && now < t + DROP_US)
    }

    /// The tiles' faces: nine across, three down: the puzzle's own numbers (light on dark
    /// wood), the player's (blue on ivory), and ones that clash (red on ivory).
    fn digits(&mut self) -> &Texture {
        self.digits.get_or_insert_with(|| {
            const S: i32 = 80;
            let mut c = Canvas::new(S as usize * 9, S as usize * 3);
            let looks = [(rgb(92, 62, 40), rgb(250, 240, 220)), (rgb(246, 238, 220), rgb(36, 84, 196)), (rgb(250, 226, 220), rgb(206, 36, 36))];
            for (row, (wood, ink)) in looks.into_iter().enumerate() {
                for d in 0..9 {
                    let (x, y) = (d * S, row as i32 * S);
                    c.fill_rect(x, y, S, S, wood);
                    // (Drawn double size: the largest letters are 32 pixels.)
                    let mut small = Canvas::new(40, 40);
                    small.fill_rect(0, 0, 40, 40, wood);
                    small.text_centered(20, 3, &format!("{}", d + 1), Size::Large, true, ink);
                    for py in 0..72 {
                        for px in 0..72 {
                            c.px[(y + 4 + py) as usize * c.w + (x + 4 + px) as usize] = small.px[(py * 40 / 72) as usize * 40 + (px * 40 / 72) as usize];
                        }
                    }
                }
            }
            stage::picture(&c)
        })
    }

    /// The board's face: the squares (the chosen one, those in its row, column and box, and
    /// those with its number, each in its own tint), the lines, and the notes.
    fn face(&mut self) {
        let mut key = 0xCBF2_9CE4_8422_2325u64 ^ self.sel as u64;
        for i in 0..81 {
            key = (key ^ self.cells[i] as u64 ^ (self.notes[i] as u64) << 8).wrapping_mul(0x100_0000_01B3);
        }
        if self.face.as_ref().is_some_and(|f| f.0 == key) {
            return;
        }
        const S: i32 = 64;
        let mut c = Canvas::new(9 * S as usize, 9 * S as usize);
        let sv = self.cells[self.sel];
        let (sr, sc) = (self.sel / 9, self.sel % 9);
        for i in 0..81 {
            let (row, col) = (i / 9, i % 9);
            let (x, y) = (col as i32 * S, row as i32 * S);
            let related = row == sr || col == sc || (row / 3 == sr / 3 && col / 3 == sc / 3);
            let bg = if i == self.sel {
                rgb(255, 206, 104)
            } else if sv != 0 && self.cells[i] == sv {
                rgb(250, 226, 164)
            } else if related {
                rgb(226, 212, 184)
            } else {
                rgb(240, 230, 208)
            };
            c.fill_rect(x, y, S, S, bg);
            if self.cells[i] == 0 && self.notes[i] != 0 {
                for d in 1..=9u16 {
                    if self.notes[i] & (1 << d) != 0 {
                        let (nx, ny) = (x + 5 + ((d - 1) % 3) as i32 * 19, y + 2 + ((d - 1) / 3) as i32 * 20);
                        c.text(nx + 4, ny, &format!("{}", d), Size::Small, true, rgb(104, 88, 66));
                    }
                }
            }
        }
        for k in 0..=9 {
            let t = if k % 3 == 0 { 5 } else { 1 };
            let col = if k % 3 == 0 { rgb(70, 50, 34) } else { rgb(176, 160, 134) };
            c.fill_rect((k * S - t / 2).clamp(0, 9 * S - t), 0, t, 9 * S, col);
            c.fill_rect(0, (k * S - t / 2).clamp(0, 9 * S - t), 9 * S, t, col);
        }
        self.face = Some((key, stage::picture(&c)));
    }

    pub fn draw(&mut self, c: &mut Canvas, r: Rect, scores: &Scores) {
        c.fill_rect(r.x, r.y, r.w, HEAD, rgb(244, 241, 234));
        c.fill_rect(r.x + r.w - SIDE, r.y + HEAD, SIDE, r.h - HEAD, rgb(244, 241, 234));
        for k in 0..3 {
            button(c, Self::level_button(r, k), LEVELS[k].1, self.level == k);
        }
        let best = scores.sudoku[self.level];
        let info = format!("Time: {}     Best: {}", time_text(self.secs), if best > 0 { time_text(best) } else { String::from("-") });
        c.text(r.x + 320, r.y + 20, &info, Size::Small, true, rgb(70, 66, 60));
        // The numbers to click.
        for k in 0..9 {
            let b = Self::pad(r, k);
            let done = self.cells.iter().filter(|&&v| v == k as u8 + 1).count() >= 9;
            c.round_rect(b.x, b.y, b.w, b.h, 10, if done { rgb(220, 216, 206) } else { rgb(255, 255, 255) });
            c.text_centered(b.x + b.w / 2, b.y + 12, &format!("{}", k + 1), Size::Large, true, if done { rgb(170, 164, 150) } else { rgb(40, 90, 200) });
        }
        button(c, Self::erase_button(r), "Erase", false);
        button(c, Self::notes_button(r), if self.notes_mode { "Notes: on" } else { "Notes: off" }, self.notes_mode);
        button(c, Self::new_button(r), "New puzzle", false);
        let p = Self::new_button(r);
        c.text(p.x, p.y + 56, "Type 1-9 or click the numbers.", Size::Small, false, rgb(110, 104, 94));
        c.text(p.x, p.y + 78, "Red means it clashes.", Size::Small, false, rgb(110, 104, 94));

        // The board.
        let v = Self::view(r);
        let now = crate::cpu::now_us();
        let moving = self.moving(now);
        self.face();
        self.digits();
        let clash: [bool; 81] = core::array::from_fn(|i| self.clash(i));
        let mut key = self.face.as_ref().map_or(0, |f| f.0) ^ (self.won as u64) << 60;
        for i in 0..81 {
            key = (key ^ clash[i] as u64).wrapping_mul(0x100_0000_01B3);
        }
        if moving {
            key ^= now;
        }
        let stage = &mut self.stage;
        stage.begin(v.w as usize, v.h as usize, key);
        stage.backdrop(rgb(66, 54, 46), rgb(30, 24, 20));
        stage.look_down([0.0, 0.0, -BASE], 4.5 + FRAME, 4.5 + FRAME, BASE + HIGH + 0.3, 0.4, 0.5, 0.95);
        let frame = stage::block(9.0 + 2.0 * FRAME, 9.0 + 2.0 * FRAME, BASE, 0.06);
        let frame_at = Mat4::translate([0.0, 0.0, -BASE]);
        let plate = stage::plate(TILE, TILE);
        let (mut tiles, mut shade) = (Batch::default(), Batch::default());
        for i in 0..81 {
            let d = self.cells[i];
            if d == 0 {
                continue;
            }
            let p = Self::place(i);
            // A number just put in is still on its way down; the chosen square's is lifted;
            // and when it's all solved a wave lifts each in turn.
            let mut z = if i == self.sel && !self.won { 0.1 } else { 0.0 };
            if self.placed[i] != 0 && now < self.placed[i] + DROP_US {
                let t = (now.saturating_sub(self.placed[i])) as f32 / DROP_US as f32;
                z += 1.6 * (1.0 - t) * (1.0 - t);
            }
            if self.won_at != 0 && now < self.won_at + WAVE_US {
                let t = (now - self.won_at) as f32 / 1e6 * 5.0 - (i % 9 + i / 9) as f32 * 0.45;
                if t > 0.0 && t < core::f32::consts::PI {
                    z += 0.7 * libm::sinf(t);
                }
            }
            let row = if self.given[i] { 0 } else if clash[i] { 2 } else { 1 };
            let (u, w) = ((d - 1) as f32 / 9.0, row as f32 / 3.0);
            tiles.add_part(&self.tile, &Mat4::translate([p[0], p[1], z]), [u + 0.004, w + 0.01, u + 1.0 / 9.0 - 0.004, w + 1.0 / 3.0 - 0.01]);
            // (Its shadow: that of its top.)
            shade.add(&plate, &Mat4::translate([p[0], p[1], z + HIGH]));
        }
        // (What's on top first: what it hides needn't be coloured in. Shadows last.)
        if let Some(t) = &self.digits {
            stage.put(&tiles.mesh, &Mat4::IDENTITY, &Look::with(t).shiny(0.25));
        }
        if let Some((_, face)) = &self.face {
            stage.put(&stage::plate(9.0, 9.0), &Mat4::translate([0.0, 0.0, 0.003]), &Look::with(face));
        }
        stage.shadow(&shade.mesh, &Mat4::IDENTITY, 0.006, 0.36);
        stage.put(&frame, &frame_at, &Look::plain(rgb(120, 82, 52)).shiny(0.3));
        stage.shadow(&frame, &frame_at, -BASE + 0.004, 0.42);
        stage.end();
        stage.show(c, v.x, v.y);
        if self.won && !moving {
            banner(c, v, "Solved!", &if self.new_best { format!("New best time: {}", time_text(self.secs)) } else { format!("Time: {}", time_text(self.secs)) });
        }
    }

    /// The square under a place in the window: a tile's top, or the board.
    fn square_at(&self, x: i32, y: i32, r: Rect) -> Option<usize> {
        let v = Self::view(r);
        if !v.contains(x, y) {
            return None;
        }
        let look = |z: f32| -> Option<usize> {
            let p = self.stage.on_table((x - v.x) as f32 + 0.5, (y - v.y) as f32 + 0.5, z)?;
            let (cx, cy) = (libm::floorf(p[0] + 4.5), libm::floorf(4.5 - p[1]));
            (cx >= 0.0 && cy >= 0.0 && cx < 9.0 && cy < 9.0).then(|| cy as usize * 9 + cx as usize)
        };
        match look(HIGH) {
            Some(i) if self.cells[i] != 0 => Some(i),
            _ => look(0.0),
        }
    }

    fn put(&mut self, v: u8, now: u64, scores: &mut Scores, sfx: &mut Sfx) {
        let i = self.sel;
        if self.given[i] || self.won {
            return;
        }
        if !self.started {
            self.started = true;
            self.start = now;
        }
        if self.notes_mode && v != 0 {
            self.notes[i] ^= 1 << v;
            return;
        }
        self.cells[i] = if self.cells[i] == v { 0 } else { v };
        self.placed[i] = if self.cells[i] != 0 { crate::cpu::now_us().max(1) } else { 0 };
        self.notes[i] = 0;
        sfx.play(Sound::Click);
        if v != 0 && self.cells[i] == v {
            // Clear this number from notes it now rules out.
            let (r, c) = (i / 9, i % 9);
            for j in 0..81 {
                if j / 9 == r || j % 9 == c || (j / 27 == i / 27 && (j % 9) / 3 == c / 3) {
                    self.notes[j] &= !(1 << v);
                }
            }
        }
        if self.cells == self.solution {
            self.won = true;
            self.won_at = crate::cpu::now_us().max(1) + DROP_US;
            self.new_best = Scores::best_time(&mut scores.sudoku[self.level], self.secs);
            sfx.play(Sound::Win);
        }
    }

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect, now: u64, scores: &mut Scores, sfx: &mut Sfx) -> GameAction {
        for k in 0..3 {
            if Self::level_button(r, k).contains(x, y) {
                self.generate(k);
                return GameAction::Redraw;
            }
        }
        if Self::new_button(r).contains(x, y) || self.won {
            self.generate(self.level);
            return GameAction::Redraw;
        }
        if let Some(i) = self.square_at(x, y, r) {
            self.sel = i;
            return GameAction::Redraw;
        }
        for k in 0..9 {
            if Self::pad(r, k).contains(x, y) {
                self.put(k as u8 + 1, now, scores, sfx);
                return GameAction::Redraw;
            }
        }
        if Self::erase_button(r).contains(x, y) {
            if !self.given[self.sel] {
                self.cells[self.sel] = 0;
                self.notes[self.sel] = 0;
            }
            return GameAction::Redraw;
        }
        if Self::notes_button(r).contains(x, y) {
            self.notes_mode = !self.notes_mode;
            return GameAction::Redraw;
        }
        GameAction::None
    }

    pub fn on_key(&mut self, sc: u8, now: u64, scores: &mut Scores, sfx: &mut Sfx) -> Option<GameAction> {
        let (r, c) = (self.sel / 9, self.sel % 9);
        match sc {
            0x02..=0x0A => self.put(sc - 1, now, scores, sfx),
            0x0B | 0x0E | 0x53 => {
                if !self.given[self.sel] {
                    self.cells[self.sel] = 0;
                    self.notes[self.sel] = 0;
                }
            }
            0x31 => self.notes_mode = !self.notes_mode, // N
            0x48 => self.sel = ((r + 8) % 9) * 9 + c,
            0x50 => self.sel = ((r + 1) % 9) * 9 + c,
            0x4B => self.sel = r * 9 + (c + 8) % 9,
            0x4D => self.sel = r * 9 + (c + 1) % 9,
            _ => return None,
        }
        Some(GameAction::Redraw)
    }

    /// (For trying it out: every number put in its place.)
    #[allow(dead_code)]
    pub fn solve_all(&mut self) {
        let now = crate::cpu::now_us().max(1);
        for i in 0..81 {
            if self.cells[i] != self.solution[i] {
                self.cells[i] = self.solution[i];
                self.placed[i] = now + i as u64 * 8_000;
            }
        }
        self.won = true;
        self.won_at = now + 81 * 8_000 + DROP_US;
    }

    pub fn tick(&mut self, now: u64) -> bool {
        let mut redraw = false;
        if self.started && !self.won {
            let s = ((now - self.start) / HZ) as u32;
            if s != self.secs {
                self.secs = s;
                redraw = true;
            }
        }
        redraw || self.moving(crate::cpu::now_us()) || self.stage.more()
    }
}
