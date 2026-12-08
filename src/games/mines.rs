//! Mines: uncover every square that isn't a mine. Numbers say how many mines touch a square.
//!
//! Drawn in 3D on the games' stage: a board of raised tiles seen from above and a little
//! towards the player, each with its shadow. A tile uncovered sinks into the board (the
//! ones an empty square uncovers with it follow in a ripple); a flag is a little flag stood
//! on its tile; and a mine going off blows the tiles round it into the air, which then
//! tumble and land as solid things do (the mathematics core's rigid bodies, `math::rigid3`).

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::stage::{self, Batch, Look, Show, Stage};
use super::{banner, button, rand_below, time_text, GameAction, Scores, Sfx, Sound};
use crate::g3d::math::Mat4;
use crate::g3d::mesh::Mesh;
use crate::g3d::Texture;
use crate::gfx::{rgb, Canvas, Rect, Size};
use crate::interrupts::HZ;
use crate::math::rigid3::{Body, World};

const LEVELS: [(usize, usize, usize, &str); 3] = [(9, 9, 10, "Easy"), (16, 16, 40, "Medium"), (30, 16, 99, "Hard")];
const MINE: u8 = 0x10;
const OPEN: u8 = 0x20;
const FLAG: u8 = 0x40;

/// A tile: this wide of its square, this high, its edges cut by this much.
const TILE: f32 = 0.9;
const HIGH: f32 = 0.3;
const BEVEL: f32 = 0.09;
/// The frame round the board, and how far the board stands above the table.
const FRAME: f32 = 0.35;
const BASE: f32 = 0.22;
/// Uncovering takes this long (microseconds), each tile of a ripple this much later than
/// the one before; a flag takes this long to stand up.
const SINK_US: u64 = 140_000;
const RIPPLE_US: u64 = 22_000;
const FLAG_US: u64 = 160_000;
/// The header above the board.
const HEAD: i32 = 84;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Ready,
    Playing,
    Won,
    Lost,
}

/// The tiles a mine blew away, as rigid bodies.
struct Blast {
    world: World,
    /// (the tile's square, its body).
    flying: Vec<(usize, usize)>,
    last: u64,
    owed: f64,
    ran: f64,
    /// They've all come to rest.
    done: bool,
}

pub struct Mines {
    level: usize,
    w: usize,
    h: usize,
    mines: usize,
    cells: Vec<u8>,
    state: State,
    start: u64,
    secs: u32,
    flag_mode: bool,
    boom: Option<usize>,
    new_best: bool,
    // ---- how it's shown
    stage: Stage,
    /// When each square was uncovered, and when its flag was planted (microseconds; 0: long
    /// ago or never).
    opened: Vec<u64>,
    flagged: Vec<u64>,
    blast: Option<Blast>,
    numbers: Option<Texture>,
    tile: Mesh,
    plate: Mesh,
    pole: Mesh,
    cloth: Mesh,
    ball: Mesh,
    stud: Mesh,
}

impl Mines {
    pub fn new() -> Mines {
        let mut m = Mines {
            level: 0,
            w: 9,
            h: 9,
            mines: 10,
            cells: Vec::new(),
            state: State::Ready,
            start: 0,
            secs: 0,
            flag_mode: false,
            boom: None,
            new_best: false,
            stage: Stage::new(),
            opened: Vec::new(),
            flagged: Vec::new(),
            blast: None,
            numbers: None,
            tile: stage::block(TILE, TILE, HIGH, BEVEL),
            plate: stage::plate(1.0, 1.0),
            pole: stage::drum(0.04, 0.04, 0.62, 8),
            // (A pennant, its point away from the pole: a wedge lying on its side.)
            cloth: stage::prism(&[[0.0, 0.0], [0.42, 0.16], [0.0, 0.32]], 0.03),
            ball: Mesh::sphere(10, 14),
            stud: stage::drum(0.06, 0.03, 0.42, 6),
        };
        m.reset(0);
        m
    }

    fn reset(&mut self, level: usize) {
        let (w, h, n, _) = LEVELS[level];
        self.level = level;
        self.w = w;
        self.h = h;
        self.mines = n;
        self.cells = vec![0; w * h];
        self.opened = vec![0; w * h];
        self.flagged = vec![0; w * h];
        self.blast = None;
        self.state = State::Ready;
        self.secs = 0;
        self.boom = None;
        self.new_best = false;
    }

    fn neighbours(&self, i: usize) -> Vec<usize> {
        let (x, y) = ((i % self.w) as isize, (i / self.w) as isize);
        let mut v = Vec::with_capacity(8);
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (nx, ny) = (x + dx, y + dy);
                if (dx, dy) != (0, 0) && nx >= 0 && ny >= 0 && (nx as usize) < self.w && (ny as usize) < self.h {
                    v.push(ny as usize * self.w + nx as usize);
                }
            }
        }
        v
    }

    /// Lay the mines, keeping the first square and its neighbours clear.
    fn lay(&mut self, first: usize) {
        let mut safe = self.neighbours(first);
        safe.push(first);
        let mut placed = 0;
        while placed < self.mines {
            let i = rand_below(self.cells.len());
            if self.cells[i] & MINE == 0 && !safe.contains(&i) {
                self.cells[i] |= MINE;
                placed += 1;
            }
        }
        for i in 0..self.cells.len() {
            let n = self.neighbours(i).iter().filter(|&&j| self.cells[j] & MINE != 0).count() as u8;
            self.cells[i] |= n;
        }
    }

    /// Uncover square `i` (and from an empty one, all it leads to: each a little after the
    /// one that led to it, so they go down in a ripple).
    fn open(&mut self, i: usize, sfx: &mut Sfx) {
        if self.cells[i] & (OPEN | FLAG) != 0 {
            return;
        }
        let now = crate::cpu::now_us().max(1);
        if self.cells[i] & MINE != 0 {
            self.cells[i] |= OPEN;
            self.opened[i] = now;
            self.boom = Some(i);
            self.state = State::Lost;
            sfx.play(Sound::Boom);
            self.explode(i);
            return;
        }
        let mut queue = alloc::collections::VecDeque::new();
        queue.push_back((i, 0u64));
        while let Some((j, step)) = queue.pop_front() {
            if self.cells[j] & (OPEN | FLAG) != 0 {
                continue;
            }
            self.cells[j] |= OPEN;
            self.opened[j] = now + step * RIPPLE_US;
            if self.cells[j] & 0x0F == 0 {
                for k in self.neighbours(j) {
                    queue.push_back((k, step + 1));
                }
            }
        }
    }

    fn check_win(&mut self, scores: &mut Scores, sfx: &mut Sfx) -> bool {
        if self.state == State::Playing && self.cells.iter().all(|&c| c & MINE != 0 || c & OPEN != 0) {
            self.state = State::Won;
            let now = crate::cpu::now_us().max(1);
            for (i, c) in self.cells.iter_mut().enumerate() {
                if *c & MINE != 0 && *c & FLAG == 0 {
                    *c |= FLAG;
                    self.flagged[i] = now + (i % self.w + i / self.w) as u64 * 30_000;
                }
            }
            self.new_best = Scores::best_time(&mut scores.mines[self.level], self.secs);
            sfx.play(Sound::Win);
            return true;
        }
        false
    }

    // ---- the board in space -------------------------------------------------------------------

    /// The middle of square `i` on the board (x to the right, y away from the player).
    fn place(&self, i: usize) -> [f32; 2] {
        [(i % self.w) as f32 - self.w as f32 / 2.0 + 0.5, self.h as f32 / 2.0 - (i / self.w) as f32 - 0.5]
    }

    /// The mine at `at` has gone off: the tiles within three and a half squares of it are
    /// thrown up and outwards, the nearer the harder, and the rest stand as they were for
    /// them to land on.
    fn explode(&mut self, at: usize) {
        let mut world = World::new([0.0, 0.0, -30.0]);
        world.substeps = 10;
        // The table, and the board standing on it.
        world.add(Body::floor([0.0, 0.0, 1.0]).at([0.0, 0.0, -(BASE as f64)]).surface(0.7, 0.25));
        world.add(Body::block([self.w as f64 + 2.0 * FRAME as f64, self.h as f64 + 2.0 * FRAME as f64, BASE as f64], 1.0).fixed().at([0.0, 0.0, -(BASE as f64) / 2.0]).surface(0.7, 0.25));
        let centre = self.place(at);
        let mut flying = Vec::new();
        for i in 0..self.cells.len() {
            if self.cells[i] & OPEN != 0 {
                continue;
            }
            let p = self.place(i);
            let (dx, dy) = ((p[0] - centre[0]) as f64, (p[1] - centre[1]) as f64);
            let d = libm::sqrt(dx * dx + dy * dy);
            let tile = Body::block([TILE as f64, TILE as f64, HIGH as f64], 1.0).at([p[0] as f64, p[1] as f64, HIGH as f64 / 2.0]).surface(0.6, 0.3);
            if d < 3.6 {
                let push = 13.0 / (1.0 + d);
                let r = |k: f64| (rand_below(2001) as f64 / 1000.0 - 1.0) * k;
                let out = if d > 0.01 { [dx / d, dy / d] } else { [0.0, 0.0] };
                let b = tile.moving([out[0] * push * 0.55 + r(0.8), out[1] * push * 0.55 + r(0.8), push * 1.25 + r(1.0)], [r(9.0) - out[1] * 6.0, r(9.0) + out[0] * 6.0, r(5.0)]);
                flying.push((i, world.add(b)));
            } else {
                world.add(tile.fixed());
            }
        }
        self.blast = Some(Blast { world, flying, last: crate::cpu::now_us(), owed: 0.0, ran: 0.0, done: false });
    }

    /// The numbers' sheet: four squares across, three down: an empty square, 1 to 8, the
    /// square of the mine that went off, and a spare.
    fn numbers(&mut self) -> &Texture {
        self.numbers.get_or_insert_with(|| {
            const S: i32 = 96;
            let mut c = Canvas::new(S as usize * 4, S as usize * 3);
            let inks = [rgb(40, 90, 210), rgb(30, 140, 60), rgb(210, 50, 50), rgb(90, 40, 170), rgb(150, 60, 20), rgb(20, 140, 150), rgb(40, 40, 40), rgb(110, 110, 110)];
            for k in 0..12 {
                let (x, y) = ((k % 4) * S, (k / 4) * S);
                c.fill_rect(x, y, S, S, rgb(203, 210, 219));
                c.fill_rect(x + 2, y + 2, S - 4, S - 4, if k == 9 { rgb(238, 96, 84) } else { rgb(246, 248, 251) });
                if (1..=8).contains(&k) {
                    // (Drawn double size: the largest letters are 32 pixels.)
                    let mut small = Canvas::new(48, 48);
                    small.fill_rect(0, 0, 48, 48, rgb(246, 248, 251));
                    small.text_centered(24, 6, &format!("{}", k), Size::Large, true, inks[k as usize - 1]);
                    for py in 0..80 {
                        for px in 0..80 {
                            c.px[(y + 8 + py) as usize * c.w + (x + 8 + px) as usize] = small.px[(py * 48 / 80) as usize * 48 + (px * 48 / 80) as usize];
                        }
                    }
                }
            }
            stage::picture(&c)
        })
    }

    // ---- layout ---------------------------------------------------------------------------

    fn level_button(r: Rect, k: usize) -> Rect {
        Rect::new(r.x + 12 + k as i32 * 96, r.y + 10, 88, 34)
    }
    fn flag_button(r: Rect) -> Rect {
        Rect::new(r.x + r.w - 232, r.y + 10, 104, 34)
    }
    fn new_button(r: Rect) -> Rect {
        Rect::new(r.x + r.w - 120, r.y + 10, 108, 34)
    }
    /// Where the stage is in the window.
    fn view(r: Rect) -> Rect {
        Rect::new(r.x, r.y + HEAD, r.w.max(1), (r.h - HEAD).max(1))
    }

    /// Anything still moving: tiles sinking, flags rising, tiles in the air.
    fn moving(&self, now: u64) -> bool {
        self.blast.as_ref().is_some_and(|b| !b.done) || self.opened.iter().any(|&t| t != 0 && now < t + SINK_US) || self.flagged.iter().any(|&t| t != 0 && now < t + FLAG_US)
    }

    pub fn draw(&mut self, c: &mut Canvas, r: Rect, scores: &Scores) {
        c.fill_rect(r.x, r.y, r.w, HEAD, rgb(236, 240, 245));
        for k in 0..3 {
            button(c, Self::level_button(r, k), LEVELS[k].3, self.level == k);
        }
        button(c, Self::flag_button(r), if self.flag_mode { "Flagging" } else { "Flag" }, self.flag_mode);
        button(c, Self::new_button(r), "New game", false);
        let left = self.mines as i32 - self.cells.iter().filter(|&&c| c & FLAG != 0).count() as i32;
        let best = scores.mines[self.level];
        let info = format!("Mines left: {}     Time: {}     Best: {}", left, time_text(self.secs), if best > 0 { time_text(best) } else { String::from("-") });
        c.text(r.x + 14, r.y + 58, &info, Size::Small, true, rgb(60, 66, 76));

        let v = Self::view(r);
        let now = crate::cpu::now_us();
        let moving = self.moving(now);
        // (What the picture depends on: while it's the same, the stage smooths its edges.)
        let mut key = 0xCBF2_9CE4_8422_2325u64 ^ self.level as u64 ^ (self.state as u64) << 8 ^ (self.boom.unwrap_or(9999) as u64) << 16;
        for &cell in &self.cells {
            key = (key ^ cell as u64).wrapping_mul(0x100_0000_01B3);
        }
        if moving {
            key ^= now;
        }
        self.numbers();
        let stage = &mut self.stage;
        stage.begin(v.w as usize, v.h as usize, key);
        stage.backdrop(rgb(52, 60, 74), rgb(24, 28, 36));
        let (bw, bh) = (self.w as f32, self.h as f32);
        stage.look_down([0.0, 0.0, -BASE], bw / 2.0 + FRAME, bh / 2.0 + FRAME, BASE + HIGH + 0.25, 0.42, 0.5, 0.95);
        let frame = stage::block(bw + 2.0 * FRAME, bh + 2.0 * FRAME, BASE, 0.06);
        let frame_at = Mat4::translate([0.0, 0.0, -BASE]);

        // The squares: uncovered ones flat with their numbers; the rest tiles, one mesh.
        let lost = self.state == State::Lost;
        let part = |k: usize| -> [f32; 4] {
            let (x, y) = ((k % 4) as f32 / 4.0, (k / 4) as f32 / 3.0);
            [x + 0.004, y + 0.005, x + 0.25 - 0.004, y + 1.0 / 3.0 - 0.005]
        };
        let (mut floor, mut tiles, mut poles, mut cloths, mut wrong, mut bombs, mut shade) = (Batch::default(), Batch::default(), Batch::default(), Batch::default(), Batch::default(), Batch::default(), Batch::default());
        let blown: Vec<usize> = self.blast.as_ref().map(|b| b.flying.iter().map(|f| f.0).collect()).unwrap_or_default();
        for i in 0..self.cells.len() {
            let cell = self.cells[i];
            let p = [(i % self.w) as f32 - bw / 2.0 + 0.5, bh / 2.0 - (i / self.w) as f32 - 0.5];
            let at = Mat4::translate([p[0], p[1], 0.0]);
            // How far down an uncovered tile has sunk (0: still up, 1: gone).
            let sunk = if cell & OPEN == 0 { 0.0 } else if self.opened[i] == 0 || now >= self.opened[i] + SINK_US { 1.0 } else if now <= self.opened[i] { 0.0 } else { (now - self.opened[i]) as f32 / SINK_US as f32 };
            let mine_shown = cell & MINE != 0 && (cell & OPEN != 0 || (lost && cell & FLAG == 0));
            floor.add_part(&self.plate, &Mat4::translate([p[0], p[1], 0.002]), part(if self.boom == Some(i) { 9 } else if mine_shown { 0 } else { (cell & 0x0F) as usize }));
            if blown.contains(&i) {
                continue;
            }
            if sunk < 1.0 && !(mine_shown && cell & OPEN == 0) {
                tiles.add(&self.tile, &at.mul(&Mat4::scale([1.0, 1.0, (1.0 - sunk).max(0.02)])));
                // (Its shadow: that of its top.)
                shade.add(&self.plate, &Mat4::translate([p[0], p[1], HIGH * (1.0 - sunk)]).mul(&Mat4::scale([TILE, TILE, 1.0])));
            }
            if mine_shown && sunk >= 1.0 || (mine_shown && cell & OPEN == 0) {
                let m = Mat4::translate([p[0], p[1], 0.27]);
                bombs.add(&self.ball, &m.mul(&Mat4::scale([0.27, 0.27, 0.27])));
                for k in 0..6 {
                    let a = k as f32 * core::f32::consts::TAU / 6.0;
                    bombs.add(&self.stud, &m.mul(&Mat4::rotate_z(a)).mul(&Mat4::rotate_y(1.15)));
                }
                bombs.add(&self.stud, &m);
            }
            if cell & FLAG != 0 && cell & OPEN == 0 {
                // A flag stands up out of its tile.
                let up = if self.flagged[i] == 0 || now >= self.flagged[i] + FLAG_US { 1.0 } else if now <= self.flagged[i] { 0.0 } else { stage::POP.at_time(now - self.flagged[i], FLAG_US) };
                let m = Mat4::translate([p[0] - 0.16, p[1] + 0.1, HIGH]).mul(&Mat4::scale([1.0, 1.0, up.max(0.01)]));
                poles.add(&self.pole, &m);
                // (The pennant leans back from the pole, so it's seen from above.)
                let flag = m.mul(&Mat4::translate([0.0, 0.0, 0.3])).mul(&Mat4::rotate_x(1.0));
                if lost && cell & MINE == 0 {
                    wrong.add(&self.cloth, &flag);
                } else {
                    cloths.add(&self.cloth, &flag);
                }
            }
        }
        // (What's on top first: what it hides needn't be coloured in.)
        let same = Mat4::IDENTITY;
        stage.put(&poles.mesh, &same, &Look::plain(rgb(60, 62, 70)));
        stage.put(&cloths.mesh, &same, &Look::plain(rgb(232, 48, 48)).shiny(0.2));
        stage.put(&wrong.mesh, &same, &Look::plain(rgb(140, 140, 146)));
        stage.put(&bombs.mesh, &same, &Look::plain(rgb(34, 36, 42)).shiny(0.9));
        stage.put(&tiles.mesh, &same, &Look::plain(rgb(112, 152, 212)).shiny(0.4));
        if let Some(t) = &self.numbers {
            stage.put(&floor.mesh, &same, &Look::with(t));
        }
        stage.shadow(&shade.mesh, &same, 0.006, 0.36);
        stage.put(&frame, &frame_at, &Look::plain(rgb(74, 86, 106)).shiny(0.3));
        stage.shadow(&frame, &frame_at, -BASE + 0.004, 0.4);
        // The tiles a mine threw into the air.
        if let Some(b) = &self.blast {
            let mut air = Batch::default();
            for &(_, body) in &b.flying {
                let body = &b.world.bodies[body];
                // (The tile's mesh stands on its base; its body's place is its middle.)
                air.add(&self.tile, &stage::pose(body.pos, &body.matrix()).mul(&Mat4::translate([0.0, 0.0, -HIGH / 2.0])));
            }
            stage.put(&air.mesh, &same, &Look::plain(rgb(112, 152, 212)).shiny(0.4));
            stage.shadow(&air.mesh, &same, 0.008, 0.3);
        }
        stage.end();
        stage.show(c, v.x, v.y);
        match self.state {
            State::Won => banner(c, r, "You won!", &if self.new_best { format!("New best time: {}", time_text(self.secs)) } else { format!("Time: {}  -  press New game to play again", time_text(self.secs)) }),
            State::Lost if !moving => banner(c, r, "Boom!", "Press New game to try again"),
            _ => {}
        }
    }

    /// The square under a place in the window: a raised tile's top, or the board.
    fn square_at(&self, x: i32, y: i32, r: Rect) -> Option<usize> {
        let v = Self::view(r);
        let look = |z: f32| -> Option<usize> {
            let p = self.stage.on_table((x - v.x) as f32 + 0.5, (y - v.y) as f32 + 0.5, z)?;
            let (cx, cy) = (libm::floorf(p[0] + self.w as f32 / 2.0), libm::floorf(self.h as f32 / 2.0 - p[1]));
            (cx >= 0.0 && cy >= 0.0 && (cx as usize) < self.w && (cy as usize) < self.h).then(|| cy as usize * self.w + cx as usize)
        };
        match look(HIGH) {
            Some(i) if self.cells[i] & OPEN == 0 => Some(i),
            _ => look(0.0),
        }
    }

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect, now: u64, right: bool, scores: &mut Scores, sfx: &mut Sfx) -> GameAction {
        for k in 0..3 {
            if Self::level_button(r, k).contains(x, y) {
                self.reset(k);
                return GameAction::Redraw;
            }
        }
        if Self::new_button(r).contains(x, y) {
            self.reset(self.level);
            return GameAction::Redraw;
        }
        if Self::flag_button(r).contains(x, y) {
            self.flag_mode = !self.flag_mode;
            return GameAction::Redraw;
        }
        if matches!(self.state, State::Won | State::Lost) {
            self.reset(self.level);
            return GameAction::Redraw;
        }
        let Some(i) = self.square_at(x, y, r) else { return GameAction::None };
        if right || self.flag_mode {
            if self.cells[i] & OPEN == 0 {
                self.cells[i] ^= FLAG;
                self.flagged[i] = crate::cpu::now_us().max(1);
                sfx.play(Sound::Click);
            }
            return GameAction::Redraw;
        }
        if self.state == State::Ready {
            if self.cells[i] & FLAG != 0 {
                return GameAction::None;
            }
            self.lay(i);
            self.state = State::Playing;
            self.start = now;
        }
        if self.cells[i] & OPEN != 0 {
            // A number whose mines are all flagged: open the rest around it.
            let n = (self.cells[i] & 0x0F) as usize;
            let nb = self.neighbours(i);
            if n > 0 && nb.iter().filter(|&&j| self.cells[j] & FLAG != 0).count() == n {
                for j in nb {
                    self.open(j, sfx);
                }
            }
        } else {
            self.open(i, sfx);
            if self.state == State::Playing {
                sfx.play(Sound::Click);
            }
        }
        self.check_win(scores, sfx);
        GameAction::Redraw
    }

    /// A mine has gone off.
    #[allow(dead_code)]
    pub fn lost(&self) -> bool {
        self.state == State::Lost
    }

    pub fn tick(&mut self, now: u64) -> bool {
        let mut redraw = false;
        if self.state == State::Playing {
            let s = ((now - self.start) / HZ) as u32;
            if s != self.secs {
                self.secs = s;
                redraw = true;
            }
        }
        let us = crate::cpu::now_us();
        // The tiles in the air, in steps of a 60th of a second, till they've all landed.
        if let Some(b) = self.blast.as_mut().filter(|b| !b.done) {
            b.owed = (b.owed + (us - b.last) as f64 / 1e6).min(0.05);
            b.last = us;
            let dt = 1.0 / 60.0;
            while b.owed >= dt {
                b.world.step(dt);
                b.owed -= dt;
                b.ran += dt;
                redraw = true;
            }
            b.done = (b.ran > 0.5 && b.world.stats.awake == 0) || b.ran > 12.0;
        }
        redraw || self.moving(us) || self.stage.more()
    }
}
