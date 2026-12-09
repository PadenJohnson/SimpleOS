//! Games: Neon Grill Pinball (an original table), Starbase Breach (an original first-person
//! shooter), Solitaire, FreeCell, Mines and Sudoku: one program that runs separately from
//! Solon (`apps/games`), started for one game in each game's window.
//! Shared bits: random numbers, smooth lines, little sound effects, best scores.

pub mod cards;
pub mod mines;
pub mod pinart;
pub mod pinball;
pub mod shooter;
pub mod stage;
pub mod sudoku;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::gfx::{rgb, Canvas, Rect, Size};

pub enum GameAction {
    None,
    Redraw,
}

impl GameAction {
    pub fn redraw(&self) -> bool {
        matches!(self, GameAction::Redraw)
    }
}

// ---- random numbers (the system's generator, `math::rand`) ----------------------------------

/// From 0 to n - 1, each as likely (not a remainder, which favours the small numbers).
pub fn rand_below(n: usize) -> usize {
    crate::math::rand::below(n as u64) as usize
}

/// Every order as likely.
pub fn shuffle<T>(v: &mut [T]) {
    crate::math::rand::shuffle(v)
}

// ---- drawing helpers ------------------------------------------------------------------------

/// A smooth line `width` pixels wide.
pub fn line(c: &mut Canvas, x0: i32, y0: i32, x1: i32, y1: i32, width: i32, color: u32) {
    let (dx, dy) = (x1 - x0, y1 - y0);
    let half = (width.max(1) * 128) as i64; // 1/256 px
    if dx.abs() >= dy.abs() {
        if dx == 0 {
            c.circle(x0, y0, width / 2, color);
            return;
        }
        let (xa, xb, ya, yb) = if x0 <= x1 { (x0, x1, y0, y1) } else { (x1, x0, y1, y0) };
        for x in xa..=xb {
            let yc = (ya as i64 * 256) + (yb - ya) as i64 * 256 * (x - xa) as i64 / (xb - xa).max(1) as i64;
            span(c, x, yc, half, true, color);
        }
    } else {
        let (ya, yb, xa, xb) = if y0 <= y1 { (y0, y1, x0, x1) } else { (y1, y0, x1, x0) };
        for y in ya..=yb {
            let xc = (xa as i64 * 256) + (xb - xa) as i64 * 256 * (y - ya) as i64 / (yb - ya).max(1) as i64;
            span(c, y, xc, half, false, color);
        }
    }
    // Round ends.
    c.circle(x0, y0, width / 2, color);
    c.circle(x1, y1, width / 2, color);
}

/// Pixels across a line at `pos` (the other coordinate, centred at `centre` in 1/256 px).
fn span(c: &mut Canvas, pos: i32, centre: i64, half: i64, vertical_span: bool, color: u32) {
    let lo = centre - half;
    let hi = centre + half;
    let mut p = (lo >> 8) as i32;
    while (p as i64) * 256 <= hi {
        let a = (p as i64 * 256).max(lo);
        let b = ((p as i64 + 1) * 256).min(hi);
        let cover = (b - a).clamp(0, 256) as u32;
        if cover > 0 {
            let alpha = (cover * 255 / 256).min(255);
            if vertical_span {
                c.blend(pos, p, color, alpha);
            } else {
                c.blend(p, pos, color, alpha);
            }
        }
        p += 1;
    }
}

/// A ring (circle outline) of thickness `t`.
pub fn ring(c: &mut Canvas, cx: i32, cy: i32, r: i32, t: i32, color: u32) {
    for y in -r..=r {
        for x in -r..=r {
            let d2 = x * x + y * y;
            if d2 <= r * r && d2 >= (r - t).max(0) * (r - t).max(0) {
                c.blend(cx + x, cy + y, color, 255);
            }
        }
    }
}

pub fn button(c: &mut Canvas, b: Rect, label: &str, on: bool) {
    c.round_rect(b.x, b.y, b.w, b.h, 8, if on { rgb(46, 134, 222) } else { rgb(226, 230, 236) });
    c.text_centered(b.x + b.w / 2, b.y + (b.h - 16) / 2, label, Size::Small, true, if on { rgb(255, 255, 255) } else { rgb(40, 44, 52) });
}

pub fn time_text(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// A rounded banner in the middle of `r` (won / lost messages).
pub fn banner(c: &mut Canvas, r: Rect, title: &str, line2: &str) {
    let w = (crate::gfx::text_width(title, Size::Large, true).max(crate::gfx::text_width(line2, Size::Small, false)) + 60).min(r.w - 20);
    let (x, y) = (r.x + (r.w - w) / 2, r.y + r.h / 2 - 60);
    c.round_rect_alpha(x + 4, y + 6, w, 120, 16, 0, 90);
    c.round_rect(x, y, w, 120, 16, rgb(255, 255, 255));
    c.text_centered(x + w / 2, y + 22, title, Size::Large, true, rgb(40, 44, 52));
    c.text_centered(x + w / 2, y + 74, line2, Size::Small, false, rgb(90, 96, 106));
}

// ---- sound effects ----------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub enum Sound {
    Click,
    Bump,
    Flip,
    Launch,
    Drop,
    Boom,
    Win,
    Lost,
    /// A counter bell: "order up".
    Bell,
    /// A spinner turning.
    Spin,
}

struct Voice {
    freq: u32,
    end_freq: u32,
    t: u32,
    len: u32,
    vol: i32,
    noise: bool,
}

/// A few overlapping beeps, mixed straight into the sound card.
pub struct Sfx {
    voices: Vec<Voice>,
    running: bool,
    idle: u32,
    phase: Vec<u32>,
    noise: u32,
}

impl Sfx {
    pub fn new() -> Sfx {
        Sfx { voices: Vec::new(), running: false, idle: 0, phase: Vec::new(), noise: 12345 }
    }

    pub fn play(&mut self, s: Sound) {
        if !crate::hda::available() {
            return;
        }
        let ms = 48;
        let mut add = |freq: u32, end_freq: u32, len_ms: u32, vol: i32, noise: bool| self.voices.push(Voice { freq, end_freq, t: 0, len: len_ms * ms, vol, noise });
        match s {
            Sound::Click => add(1800, 1200, 25, 2500, false),
            Sound::Bump => add(520, 260, 90, 5000, false),
            Sound::Flip => add(220, 120, 40, 3500, true),
            Sound::Launch => add(180, 900, 220, 4000, false),
            Sound::Drop => add(900, 450, 80, 4000, false),
            Sound::Boom => add(160, 40, 600, 9000, true),
            Sound::Win => {
                add(523, 523, 150, 4000, false);
                self.voices.push(Voice { freq: 659, end_freq: 659, t: 0, len: 300 * ms, vol: 3500, noise: false });
                self.voices.push(Voice { freq: 784, end_freq: 784, t: 0, len: 450 * ms, vol: 3000, noise: false });
            }
            Sound::Lost => add(400, 120, 500, 4000, false),
            Sound::Bell => {
                add(1760, 1740, 420, 3000, false);
                self.voices.push(Voice { freq: 2637, end_freq: 2600, t: 0, len: 300 * ms, vol: 1500, noise: false });
            }
            Sound::Spin => add(2400, 2000, 12, 1500, false),
        }
        if self.voices.len() > 12 {
            self.voices.remove(0);
        }
    }

    /// Top up the sound card (call every tick while a game has focus).
    pub fn pump(&mut self) {
        // Music (or a video) playing: the game's sounds give way to it.
        if crate::hda::busy_for(crate::hda::GAMES) {
            self.voices.clear();
            self.running = false;
            return;
        }
        if self.voices.is_empty() {
            if self.running {
                self.idle += 1;
                if self.idle > 100 {
                    crate::hda::stop(crate::hda::GAMES);
                    self.running = false;
                }
            }
            if !self.running {
                return;
            }
        }
        if !self.running {
            crate::hda::start(crate::hda::GAMES);
            self.running = true;
        }
        self.idle = 0;
        let n = crate::hda::wanted(crate::hda::GAMES).min(4800);
        if n == 0 {
            return;
        }
        let mut out = alloc::vec![0i16; n * 2];
        self.phase.resize(self.voices.len(), 0);
        for (vi, v) in self.voices.iter_mut().enumerate() {
            for k in 0..n {
                if v.t >= v.len {
                    break;
                }
                let f = v.freq as i64 + (v.end_freq as i64 - v.freq as i64) * v.t as i64 / v.len as i64;
                self.phase[vi] = self.phase[vi].wrapping_add((f as u32).wrapping_mul(89478)); // 2^32 / 48000
                let env = v.vol * (v.len - v.t) as i32 / v.len as i32;
                let s = if v.noise {
                    self.noise ^= self.noise << 13;
                    self.noise ^= self.noise >> 17;
                    self.noise ^= self.noise << 5;
                    if (self.noise >> 3) & 1 == 1 { env } else { -env }
                } else if self.phase[vi] < 0x8000_0000 {
                    env
                } else {
                    -env
                };
                out[k * 2] = out[k * 2].saturating_add(s as i16);
                out[k * 2 + 1] = out[k * 2 + 1].saturating_add(s as i16);
                v.t += 1;
            }
        }
        let mut i = 0;
        while i < self.voices.len() {
            if self.voices[i].t >= self.voices[i].len {
                self.voices.remove(i);
                self.phase.remove(i);
            } else {
                i += 1;
            }
        }
        crate::hda::queue(crate::hda::GAMES, &out);
    }

    pub fn silence(&mut self) {
        self.voices.clear();
        if self.running {
            crate::hda::stop(crate::hda::GAMES);
            self.running = false;
        }
    }
}

// ---- best scores --------------------------------------------------------------------------------

/// Kept in /Games.txt in Solon storage.
#[derive(Clone, Default, PartialEq)]
pub struct Scores {
    /// Mines best times (seconds) per level; 0 = none yet.
    pub mines: [u32; 3],
    pub sudoku: [u32; 3],
    pub solitaire: (u32, u32),
    pub freecell: (u32, u32),
    pub pinball: u32,
    /// Starbase Breach: the furthest deck unlocked.
    pub shooter: u32,
}

impl Scores {
    pub fn to_text(&self) -> String {
        format!(
            "mines={},{},{}\nsudoku={},{},{}\nsolitaire={},{}\nfreecell={},{}\npinball={}\nshooter={}\n",
            self.mines[0], self.mines[1], self.mines[2], self.sudoku[0], self.sudoku[1], self.sudoku[2], self.solitaire.0, self.solitaire.1, self.freecell.0, self.freecell.1, self.pinball, self.shooter
        )
    }

    pub fn from_text(t: &str) -> Scores {
        let mut s = Scores::default();
        for line in t.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let n: Vec<u32> = v.split(',').map(|x| x.trim().parse().unwrap_or(0)).collect();
            let g = |i: usize| n.get(i).copied().unwrap_or(0);
            match k.trim() {
                "mines" => s.mines = [g(0), g(1), g(2)],
                "sudoku" => s.sudoku = [g(0), g(1), g(2)],
                "solitaire" => s.solitaire = (g(0), g(1)),
                "freecell" => s.freecell = (g(0), g(1)),
                "pinball" => s.pinball = g(0),
                "shooter" => s.shooter = g(0),
                _ => {}
            }
        }
        s
    }

    /// Record a time if it's the best for that level. Returns true if it's a new best.
    pub fn best_time(slot: &mut u32, secs: u32) -> bool {
        if *slot == 0 || secs < *slot {
            *slot = secs.max(1);
            true
        } else {
            false
        }
    }
}

// ---- one game, as its window's program runs it ---------------------------------------------------

/// The games, in the order the desktop numbers them (what the program is started for).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Game {
    Mines,
    Solitaire,
    FreeCell,
    Sudoku,
    Pinball,
    Shooter,
}

impl Game {
    pub fn from_index(i: u64) -> Option<Game> {
        [Game::Mines, Game::Solitaire, Game::FreeCell, Game::Sudoku, Game::Pinball, Game::Shooter].get(i as usize).copied()
    }
}

enum Which {
    Mines(mines::Mines),
    Cards(cards::Cards),
    Sudoku(sudoku::Sudoku),
    Pinball(alloc::boxed::Box<pinball::Pinball>),
    Shooter(alloc::boxed::Box<shooter::Shooter>),
}

/// The game a window shows: its state, the best scores, its sound.
pub struct Play {
    pub game: Game,
    which: Which,
    pub scores: Scores,
    saved: Scores,
    sfx: Sfx,
    focused: bool,
}

impl Play {
    pub fn new(game: Game) -> Play {
        let which = match game {
            Game::Mines => Which::Mines(mines::Mines::new()),
            Game::Solitaire => Which::Cards(cards::Cards::new(cards::Kind::Klondike)),
            Game::FreeCell => Which::Cards(cards::Cards::new(cards::Kind::FreeCell)),
            Game::Sudoku => Which::Sudoku(sudoku::Sudoku::new()),
            Game::Pinball => Which::Pinball(alloc::boxed::Box::new(pinball::Pinball::new())),
            Game::Shooter => Which::Shooter(alloc::boxed::Box::new(shooter::Shooter::new())),
        };
        Play { game, which, scores: Scores::default(), saved: Scores::default(), sfx: Sfx::new(), focused: true }
    }

    /// Best scores from /Games.txt; the window has just opened (`now`).
    pub fn load(&mut self, text: Option<&str>, now: u64) {
        if let Some(t) = text {
            self.scores = Scores::from_text(t);
            self.saved = self.scores.clone();
        }
        match &mut self.which {
            Which::Pinball(p) => {
                p.high = self.scores.pinball;
                p.opened(now);
            }
            Which::Shooter(s) => s.best_level = self.scores.shooter as usize,
            _ => {}
        }
    }

    /// The scores to keep, if this game's changed: `latest` is the file as it is now (other
    /// games' windows may have written theirs), with this game's put in.
    pub fn take_save(&mut self, latest: Option<&str>) -> Option<String> {
        match &self.which {
            Which::Pinball(p) if p.high > self.scores.pinball => self.scores.pinball = p.high,
            Which::Shooter(s) if s.best_level as u32 > self.scores.shooter => self.scores.shooter = s.best_level as u32,
            _ => {}
        }
        if self.scores == self.saved {
            return None;
        }
        let mut all = latest.map(Scores::from_text).unwrap_or_default();
        let mine = &self.scores;
        match self.game {
            Game::Mines => all.mines = mine.mines,
            Game::Solitaire => all.solitaire = mine.solitaire,
            Game::FreeCell => all.freecell = mine.freecell,
            Game::Sudoku => all.sudoku = mine.sudoku,
            Game::Pinball => all.pinball = mine.pinball,
            Game::Shooter => all.shooter = mine.shooter,
        }
        self.saved = self.scores.clone();
        Some(all.to_text())
    }

    pub fn draw(&mut self, c: &mut Canvas, r: Rect) {
        c.set_clip(r);
        match &mut self.which {
            Which::Mines(g) => g.draw(c, r, &self.scores),
            Which::Cards(g) => g.draw(c, r, if self.game == Game::Solitaire { self.scores.solitaire } else { self.scores.freecell }),
            Which::Sudoku(g) => g.draw(c, r, &self.scores),
            Which::Pinball(g) => g.draw(c, r),
            Which::Shooter(g) => g.draw(c, r),
        }
    }

    pub fn press(&mut self, x: i32, y: i32, r: Rect, now: u64, right: bool) -> bool {
        let solitaire = self.game == Game::Solitaire;
        let s = &mut self.sfx;
        let score = if solitaire { &mut self.scores.solitaire } else { &mut self.scores.freecell };
        match &mut self.which {
            Which::Mines(g) => g.on_press(x, y, r, now, right, &mut self.scores, s).redraw(),
            Which::Cards(g) if !right => g.on_press(x, y, r, score, s).redraw(),
            Which::Sudoku(g) if !right => g.on_press(x, y, r, now, &mut self.scores, s).redraw(),
            Which::Pinball(g) if !right => g.on_press(x, y, r, s).redraw(),
            Which::Shooter(g) if !right => g.on_press(x, y, r, s).redraw(),
            _ => false,
        }
    }

    pub fn drag(&mut self, x: i32, y: i32) -> bool {
        match &mut self.which {
            Which::Cards(g) => g.on_drag(x, y),
            _ => false,
        }
    }

    pub fn release(&mut self, r: Rect) -> bool {
        let solitaire = self.game == Game::Solitaire;
        let s = &mut self.sfx;
        let score = if solitaire { &mut self.scores.solitaire } else { &mut self.scores.freecell };
        match &mut self.which {
            Which::Cards(g) => g.on_release(r, score, s),
            Which::Pinball(g) => g.on_release(s),
            Which::Shooter(g) => g.on_release(),
            _ => false,
        }
    }

    /// A key. None = not wanted.
    pub fn key(&mut self, sc: u8, now: u64) -> Option<bool> {
        let s = &mut self.sfx;
        match &mut self.which {
            Which::Sudoku(g) => g.on_key(sc, now, &mut self.scores, s).map(|a| a.redraw()),
            Which::Pinball(g) => g.on_key(sc, s).map(|a| a.redraw()),
            Which::Shooter(g) => g.on_key(sc, s).map(|a| a.redraw()),
            _ => None,
        }
    }

    /// Timers, animations, physics and sound (each frame while the window shows).
    pub fn tick(&mut self, now: u64) -> bool {
        let focused = self.focused;
        let solitaire = self.game == Game::Solitaire;
        let score = if solitaire { &mut self.scores.solitaire } else { &mut self.scores.freecell };
        let redraw = match &mut self.which {
            Which::Mines(g) => g.tick(now),
            Which::Sudoku(g) => g.tick(now),
            Which::Cards(g) => g.tick(now, score, &mut self.sfx),
            Which::Pinball(g) => {
                let r = g.tick(now, focused, &mut self.sfx);
                if !focused {
                    g.focus_lost();
                }
                r
            }
            Which::Shooter(g) => g.tick(now, focused, &mut self.sfx),
        };
        // Sound only for the game in front.
        if focused {
            self.sfx.pump();
        }
        redraw
    }

    /// Its window came to the front, or another did.
    pub fn focus(&mut self, front: bool) {
        if self.focused && !front {
            self.sfx.silence();
            if let Which::Pinball(g) = &mut self.which {
                g.focus_lost();
            }
        }
        self.focused = front;
    }
}
