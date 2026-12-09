//! Card games: Solitaire (Klondike) and FreeCell. Drag cards, or click one to send it to
//! the best place. Undo as much as you like.
//!
//! Drawn in 3D on the games' stage: a felt table seen from above and a little towards the
//! player, the cards thin solid things lying on it, a pile as thick as the cards in it. A
//! card goes to its new place in an arc, turns over about its long edge, and is lifted off
//! the table while it's dragged (its shadow shows how high); a new game is dealt out from
//! the stock. When a game is won the cards are thrown up from their piles and tumble down
//! onto the table as solid things do (the mathematics core's rigid bodies, `math::rigid3`).
//!
//! The game itself is laid out flat, in the window's pixels, as before; the table shows
//! that layout a card's width to the unit, and a place under the pointer is taken back to
//! it through the camera.

use alloc::format;
use alloc::vec;
use alloc::vec::Vec;

use super::stage::{self, Batch, Look, Show, Stage};
use super::{banner, button, rand_below, shuffle, GameAction, Sfx, Sound};
use crate::g3d::math::Mat4;
use crate::g3d::mesh::Mesh;
use crate::g3d::Texture;
use crate::gfx::{rgb, Canvas, Rect, Size};
use crate::math::rigid3::{Body, World};

/// The buttons' strip above the table.
const HEAD: i32 = 54;
/// A card on the table: one wide, this long and this thick.
const LONG: f32 = 1.4;
const THICK: f32 = 0.014;
/// The sheet of card pictures: thirteen across, five down (the four suits, then the back,
/// a white place for the edges, and the marks of empty piles), each this many pixels.
const CELL: (i32, i32) = (100, 140);

/// The cards in the air after a game is won.
struct Fly {
    world: World,
    /// Each card's body, once it has been thrown.
    bodies: [Option<usize>; 52],
    /// The order they go in, how many have gone, and when the next does (microseconds).
    order: Vec<Card>,
    gone: usize,
    next: u64,
    last: u64,
    owed: f64,
    ran: f64,
    done: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Klondike,
    FreeCell,
}

/// A card: suit * 13 + rank (rank 0 = ace .. 12 = king); suits: spades, hearts, clubs, diamonds.
type Card = u8;

fn rank(c: Card) -> u8 {
    c % 13
}
fn suit(c: Card) -> u8 {
    c / 13
}
fn red(c: Card) -> bool {
    suit(c) % 2 == 1
}

const RANKS: [&str; 13] = ["A", "2", "3", "4", "5", "6", "7", "8", "9", "10", "J", "Q", "K"];

struct Drag {
    from: usize,
    idx: usize,
    /// Pointer offset from the first dragged card's corner, and the pointer.
    dx: i32,
    dy: i32,
    x: i32,
    y: i32,
    moved: bool,
}

pub struct Cards {
    pub kind: Kind,
    /// (card, face up) per pile.
    piles: Vec<Vec<(Card, bool)>>,
    undo: Vec<Vec<Vec<(Card, bool)>>>,
    drag: Option<Drag>,
    pub draw3: bool,
    won: bool,
    finishing: bool,
    moved_any: bool,
    last_finish: u64,
    // ---- how it's shown
    stage: Stage,
    sheet: Option<Texture>,
    meshes: Vec<Mesh>,
    /// Where each card is shown (x, y, z on the table) and how far turned over (0: face up,
    /// 1: face down): they follow where the card belongs. And when each may start moving
    /// (a deal goes out one card after another).
    shown: [[f32; 4]; 52],
    wait: [u64; 52],
    /// The cards are to start from the stock (a new deal).
    dealt: bool,
    settled: bool,
    last_us: u64,
    /// The window the game was last drawn in.
    area: Rect,
    fly: Option<Fly>,
}

impl Cards {
    pub fn new(kind: Kind) -> Cards {
        let mut c = Cards {
            kind,
            piles: Vec::new(),
            undo: Vec::new(),
            drag: None,
            draw3: false,
            won: false,
            finishing: false,
            moved_any: false,
            last_finish: 0,
            stage: Stage::new(),
            sheet: None,
            meshes: Vec::new(),
            shown: [[0.0; 4]; 52],
            wait: [0; 52],
            dealt: true,
            settled: false,
            last_us: 0,
            area: Rect::new(0, 0, 800, 600),
            fly: None,
        };
        c.deal();
        c
    }

    // Pile numbering. Klondike: 0 stock, 1 waste, 2-5 foundations, 6-12 tableau.
    // FreeCell: 0-3 cells, 4-7 foundations, 8-15 tableau.
    fn found_range(&self) -> core::ops::Range<usize> {
        match self.kind {
            Kind::Klondike => 2..6,
            Kind::FreeCell => 4..8,
        }
    }
    fn tab_range(&self) -> core::ops::Range<usize> {
        match self.kind {
            Kind::Klondike => 6..13,
            Kind::FreeCell => 8..16,
        }
    }
    fn is_found(&self, p: usize) -> bool {
        self.found_range().contains(&p)
    }
    fn is_tab(&self, p: usize) -> bool {
        self.tab_range().contains(&p)
    }
    fn is_cell(&self, p: usize) -> bool {
        self.kind == Kind::FreeCell && p < 4
    }

    /// A new game. Returns nothing; counts as played once a card has moved.
    pub fn deal(&mut self) {
        let mut deck: Vec<Card> = (0..52).collect();
        shuffle(&mut deck);
        self.won = false;
        self.finishing = false;
        self.moved_any = false;
        self.undo.clear();
        self.drag = None;
        self.dealt = true;
        self.fly = None;
        match self.kind {
            Kind::Klondike => {
                self.piles = vec![Vec::new(); 13];
                let mut k = 0;
                for col in 0..7 {
                    for row in 0..=col {
                        self.piles[6 + col].push((deck[k], row == col));
                        k += 1;
                    }
                }
                self.piles[0] = deck[k..].iter().map(|&c| (c, false)).collect();
            }
            Kind::FreeCell => {
                self.piles = vec![Vec::new(); 16];
                for (k, &c) in deck.iter().enumerate() {
                    self.piles[8 + k % 8].push((c, true));
                }
            }
        }
    }

    fn snapshot(&mut self) {
        self.undo.push(self.piles.clone());
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
    }

    /// Can cards[from][idx..] be picked up?
    fn can_lift(&self, from: usize, idx: usize) -> bool {
        let p = &self.piles[from];
        if idx >= p.len() || !p[idx].1 {
            return false;
        }
        match self.kind {
            Kind::Klondike if from == 0 => false,
            _ if !self.is_tab(from) => idx == p.len() - 1,
            _ => {
                let run = p[idx..].windows(2).all(|w| red(w[0].0) != red(w[1].0) && rank(w[0].0) == rank(w[1].0) + 1);
                run
            }
        }
    }

    fn free_cells(&self) -> usize {
        (0..4).filter(|&i| self.piles[i].is_empty()).count()
    }

    /// Can the cards from[idx..] go onto pile `to`?
    fn can_drop(&self, from: usize, idx: usize, to: usize) -> bool {
        if from == to {
            return false;
        }
        let moving = &self.piles[from][idx..];
        let first = moving[0].0;
        let n = moving.len();
        if self.is_found(to) {
            if n != 1 {
                return false;
            }
            return match self.piles[to].last() {
                None => rank(first) == 0,
                Some(&(top, _)) => suit(top) == suit(first) && rank(first) == rank(top) + 1,
            };
        }
        if self.is_cell(to) {
            return n == 1 && self.piles[to].is_empty();
        }
        if !self.is_tab(to) {
            return false;
        }
        if self.kind == Kind::FreeCell {
            let empty_cols = self.tab_range().filter(|&i| self.piles[i].is_empty() && i != to).count();
            let limit = (self.free_cells() + 1) << empty_cols;
            if n > limit {
                return false;
            }
        }
        match self.piles[to].last() {
            None => self.kind == Kind::FreeCell || rank(first) == 12,
            Some(&(top, up)) => up && red(top) != red(first) && rank(top) == rank(first) + 1,
        }
    }

    fn do_move(&mut self, from: usize, idx: usize, to: usize, sfx: &mut Sfx) {
        self.snapshot();
        let moving: Vec<(Card, bool)> = self.piles[from].drain(idx..).collect();
        self.piles[to].extend(moving);
        if self.is_tab(from) {
            if let Some(top) = self.piles[from].last_mut() {
                top.1 = true;
            }
        }
        self.moved_any = true;
        sfx.play(if self.is_found(to) { Sound::Drop } else { Sound::Click });
    }

    /// Best place for from[idx..]: a foundation, then a column with cards, then an empty
    /// column, then a free cell.
    fn best_target(&self, from: usize, idx: usize) -> Option<usize> {
        let single = idx + 1 == self.piles[from].len();
        if single {
            if let Some(t) = self.found_range().find(|&t| self.can_drop(from, idx, t)) {
                return Some(t);
            }
        }
        let tabs: Vec<usize> = self.tab_range().collect();
        if let Some(&t) = tabs.iter().find(|&&t| !self.piles[t].is_empty() && self.can_drop(from, idx, t)) {
            return Some(t);
        }
        // Don't shuffle a whole column into an empty one.
        if !(self.is_tab(from) && idx == 0) {
            if let Some(&t) = tabs.iter().find(|&&t| self.piles[t].is_empty() && self.can_drop(from, idx, t)) {
                return Some(t);
            }
        }
        if single && self.kind == Kind::FreeCell && !self.is_cell(from) {
            return (0..4).find(|&t| self.piles[t].is_empty());
        }
        None
    }

    fn check_won(&mut self, played: &mut (u32, u32), sfx: &mut Sfx) {
        if !self.won && self.found_range().all(|f| self.piles[f].len() == 13) {
            self.won = true;
            self.finishing = false;
            played.0 += 1;
            sfx.play(Sound::Win);
            self.celebrate();
        }
        // Everything face up and the stock empty: the rest can go up by itself.
        if !self.won && !self.finishing {
            let all_up = self.piles.iter().all(|p| p.iter().all(|c| c.1));
            let stock_done = self.kind == Kind::FreeCell || (self.piles[0].is_empty() && self.piles[1].is_empty());
            let sorted = self.tab_range().all(|t| self.piles[t].windows(2).all(|w| rank(w[0].0) > rank(w[1].0)));
            if all_up && stock_done && (self.kind == Kind::Klondike || sorted) {
                self.finishing = true;
            }
        }
    }

    // ---- layout -----------------------------------------------------------------------------

    fn card_size(&self, r: Rect) -> (i32, i32) {
        let cols = if self.kind == Kind::Klondike { 7 } else { 8 };
        let cw = ((r.w - 24 - (cols - 1) * 12) / cols).min((r.h - 80) * 5 / 7 / 4).clamp(44, 150);
        (cw, cw * 7 / 5)
    }
    fn pile_pos(&self, r: Rect, p: usize) -> (i32, i32) {
        let (cw, ch) = self.card_size(r);
        let cols = if self.kind == Kind::Klondike { 7 } else { 8 };
        let total = cols * cw + (cols - 1) * 12;
        let x0 = r.x + (r.w - total) / 2;
        let col_x = |k: i32| x0 + k * (cw + 12);
        let top = r.y + 56;
        let tab_y = top + ch + 18;
        match self.kind {
            Kind::Klondike => match p {
                0 => (col_x(0), top),
                1 => (col_x(1), top),
                2..=5 => (col_x(p as i32 + 1), top),
                _ => (col_x(p as i32 - 6), tab_y),
            },
            Kind::FreeCell => match p {
                0..=7 => (col_x(p as i32), top),
                _ => (col_x(p as i32 - 8), tab_y),
            },
        }
    }
    /// Vertical position of each card in a column (squeezed to fit).
    fn offsets(&self, r: Rect, p: usize) -> Vec<i32> {
        let (_, ch) = self.card_size(r);
        let cards = &self.piles[p];
        if !self.is_tab(p) {
            return vec![0; cards.len()];
        }
        let (_, y) = self.pile_pos(r, p);
        let room = (r.y + r.h - 8 - y - ch).max(20);
        let (mut down, mut up) = (ch / 7, ch / 4);
        let need = |d: i32, u: i32| cards.iter().take(cards.len().saturating_sub(1)).map(|c| if c.1 { u } else { d }).sum::<i32>();
        while need(down, up) > room && up > 8 {
            up -= 1;
            down = (down - 1).max(4).min(up);
        }
        let mut v = Vec::with_capacity(cards.len());
        let mut off = 0;
        for c in cards {
            v.push(off);
            off += if c.1 { up } else { down };
        }
        v
    }
    /// Waste (draw 3): horizontal offsets of the cards shown.
    fn waste_shift(&self, r: Rect, k: usize) -> i32 {
        let n = self.piles[1].len();
        let (cw, _) = self.card_size(r);
        let shown = if self.draw3 { n.min(3) } else { 1 };
        let first = n - shown;
        if k < first {
            0
        } else {
            (k - first) as i32 * cw / 4
        }
    }
    fn buttons(&self, r: Rect) -> Vec<(&'static str, Rect)> {
        let mut v = vec![("New game", Rect::new(r.x + 12, r.y + 10, 110, 34)), ("Undo", Rect::new(r.x + 130, r.y + 10, 80, 34))];
        if self.kind == Kind::Klondike {
            v.push((if self.draw3 { "Deal 3" } else { "Deal 1" }, Rect::new(r.x + 218, r.y + 10, 90, 34)));
        }
        v
    }

    // ---- drawing ------------------------------------------------------------------------------

    /// Where the table is in the window.
    fn view(r: Rect) -> Rect {
        Rect::new(r.x, r.y + HEAD, r.w.max(1), (r.h - HEAD).max(1))
    }

    /// A place of the flat layout (window pixels) on the table: a card's width is one.
    fn on_table(&self, r: Rect, x: f32, y: f32) -> [f32; 2] {
        let v = Self::view(r);
        let cw = self.card_size(r).0 as f32;
        [(x - (v.x + v.w / 2) as f32) / cw, ((v.y + v.h / 2) as f32 - y) / cw]
    }

    /// The place of the flat layout under a pixel of the window (through the camera).
    fn layout_at(&self, r: Rect, x: i32, y: i32) -> (i32, i32) {
        let v = Self::view(r);
        let cw = self.card_size(r).0 as f32;
        match self.stage.on_table((x - v.x) as f32 + 0.5, (y - v.y) as f32 + 0.5, 0.02) {
            Some(p) if self.stage.w > 1 => ((p[0] * cw) as i32 + v.x + v.w / 2, v.y + v.h / 2 - (p[1] * cw) as i32),
            _ => (x, y),
        }
    }

    /// The sheet of pictures, and each card's mesh showing its part of it.
    fn sheet(&mut self) {
        if self.sheet.is_some() {
            return;
        }
        let (cw, ch) = CELL;
        let mut c = Canvas::new(cw as usize * 13, ch as usize * 5);
        c.fill_rect(0, 0, cw * 13, ch * 5, rgb(255, 255, 255));
        for card in 0..52u8 {
            draw_card(&mut c, (card % 13) as i32 * cw, (card / 13) as i32 * ch, cw, ch, card, true);
        }
        draw_card(&mut c, 0, 4 * ch, cw, ch, 0, false);
        // (The second place stays white: the cards' edges.) Then an empty pile, an empty
        // foundation and an empty stock.
        for k in 2..5 {
            let x = k * cw;
            c.fill_rect(x, 4 * ch, cw, ch, rgb(30, 110, 70));
            c.round_rect(x + 2, 4 * ch + 2, cw - 4, ch - 4, 9, rgb(24, 92, 58));
        }
        c.text_centered(3 * cw + cw / 2, 4 * ch + ch / 2 - 16, "A", Size::Large, true, rgb(50, 130, 90));
        super::ring(&mut c, 4 * cw + cw / 2, 4 * ch + ch / 2, cw / 4, 4, rgb(50, 130, 90));
        self.sheet = Some(stage::picture(&c));
        let part = |col: i32, row: i32| -> [f32; 4] { [col as f32 / 13.0 + 0.0015, row as f32 / 5.0 + 0.003, (col + 1) as f32 / 13.0 - 0.0015, (row + 1) as f32 / 5.0 - 0.003] };
        let edge = [1.5 / 13.0, 4.5 / 5.0];
        self.meshes = (0..52).map(|card| stage::card(1.0, LONG, THICK, 0.07, part(card % 13, card / 13), part(0, 4), edge)).collect();
        // (After the cards: the marks of empty piles, as flat plates.)
        for k in 2..5 {
            let mut m = Batch::default();
            m.add_part(&stage::plate(1.0, LONG), &Mat4::IDENTITY, part(k, 4));
            self.meshes.push(m.mesh);
        }
    }

    /// Where every card belongs now: its place on the table and whether it's face down,
    /// from the piles (and the pointer, for those being dragged).
    fn places(&self, r: Rect) -> [[f32; 4]; 52] {
        let mut out = [[0.0f32; 4]; 52];
        let (cw, ch) = self.card_size(r);
        for p in 0..self.piles.len() {
            let (x, y) = self.pile_pos(r, p);
            let offs = self.offsets(r, p);
            for (k, &(card, up)) in self.piles[p].iter().enumerate() {
                let dx = if self.kind == Kind::Klondike && p == 1 { self.waste_shift(r, k) } else { 0 };
                let (mut px, mut py, mut z) = ((x + dx) as f32, (y + offs[k]) as f32, k as f32 * THICK);
                if let Some(d) = self.drag.as_ref().filter(|d| d.moved && d.from == p && k >= d.idx) {
                    let step = if offs.len() > d.idx + 1 { offs[d.idx + 1] - offs[d.idx] } else { ch / 4 };
                    px = (d.x - d.dx) as f32;
                    py = (d.y - d.dy + (k - d.idx) as i32 * step.max(ch / 5)) as f32;
                    z = 0.4 + (k - d.idx) as f32 * THICK;
                }
                let w = self.on_table(r, px + cw as f32 / 2.0, py + ch as f32 / 2.0);
                out[card as usize] = [w[0], w[1], z, if up { 0.0 } else { 1.0 }];
            }
        }
        out
    }

    /// The game is won: the cards go up from their piles one after another, kings first.
    fn celebrate(&mut self) {
        let mut world = World::with_unit([0.0, 0.0, -42.0], 16.0);
        world.substeps = 8;
        world.add(Body::floor([0.0, 0.0, 1.0]).surface(0.5, 0.35));
        let mut order: Vec<Card> = Vec::with_capacity(52);
        for rank in (0..13).rev() {
            for f in self.found_range() {
                if let Some(&(c, _)) = self.piles[f].get(rank) {
                    order.push(c);
                }
            }
        }
        let now = crate::cpu::now_us();
        self.fly = Some(Fly { world, bodies: [None; 52], order, gone: 0, next: now + 500_000, last: now, owed: 0.0, ran: 0.0, done: false });
    }

    /// The cards in the air moved on; another thrown when it's time.
    fn fly_on(&mut self, now: u64) -> bool {
        let Some(f) = self.fly.as_mut().filter(|f| !f.done) else { return false };
        while f.gone < f.order.len() && now >= f.next {
            let card = f.order[f.gone] as usize;
            let at = self.shown[card];
            let r = |k: f64| (rand_below(2001) as f64 / 1000.0 - 1.0) * k;
            let mut b = Body::block([1.0, LONG as f64, 0.03], 1.0)
                .at([at[0] as f64, at[1] as f64, at[2] as f64 + 0.05])
                .moving([r(4.5) - at[0] as f64 * 0.6, -3.0 + r(3.0) - at[1] as f64 * 0.8, 13.0 + r(3.0)], [r(9.0), r(9.0), r(4.0)])
                .surface(0.5, 0.35);
            // (They don't meet each other, only the table: they land in a heap, overlapping.)
            b.family = 1;
            f.bodies[card] = Some(f.world.add(b));
            f.gone += 1;
            f.next += 70_000;
        }
        f.owed = (f.owed + (now - f.last) as f64 / 1e6).min(0.05);
        f.last = now;
        let dt = 1.0 / 60.0;
        while f.owed >= dt {
            f.world.step(dt);
            f.owed -= dt;
            f.ran += dt;
        }
        f.done = (f.gone == f.order.len() && f.ran > 1.0 && f.world.stats.awake == 0) || f.ran > 30.0;
        true
    }

    pub fn draw(&mut self, c: &mut Canvas, r: Rect, stats: (u32, u32)) {
        self.area = r;
        c.fill_rect(r.x, r.y, r.w, HEAD, rgb(30, 110, 70));
        for (label, b) in self.buttons(r) {
            button(c, b, label, false);
        }
        let info = format!("Games won: {} of {}", stats.0, stats.1);
        let iw = crate::gfx::text_width(&info, Size::Small, true);
        c.text(r.x + r.w - iw - 16, r.y + 18, &info, Size::Small, true, rgb(220, 240, 226));
        self.sheet();
        let v = Self::view(r);
        let now = crate::cpu::now_us();
        let (cw, _) = self.card_size(r);
        // The cards follow where they belong.
        let want = self.places(r);
        if core::mem::take(&mut self.dealt) {
            // A new deal: all from the stock (the top left pile), face down, one after
            // another.
            let (x, y) = self.pile_pos(r, 0);
            let (cwf, chf) = (cw as f32, cw as f32 * 7.0 / 5.0);
            let from = self.on_table(r, x as f32 + cwf / 2.0, y as f32 + chf / 2.0);
            let mut k = 0;
            for p in (0..self.piles.len()).rev() {
                for &(card, _) in &self.piles[p] {
                    self.shown[card as usize] = [from[0], from[1], (52 - k) as f32 * THICK, 1.0];
                    self.wait[card as usize] = now + k as u64 * 14_000;
                    k += 1;
                }
            }
        }
        let dt = if self.last_us == 0 { 0.0 } else { ((now - self.last_us) as f32 / 1e6).min(0.05) };
        self.last_us = now;
        let mut settled = true;
        for i in 0..52 {
            if now < self.wait[i] {
                settled = false;
                continue;
            }
            let dragged = want[i][2] >= 0.4;
            let k = 1.0 - libm::expf(-dt * if dragged { 45.0 } else { 16.0 });
            for j in 0..4 {
                let d = want[i][j] - self.shown[i][j];
                if d.abs() > 0.002 {
                    self.shown[i][j] += d * k;
                    settled = false;
                } else {
                    self.shown[i][j] = want[i][j];
                }
            }
        }
        let flying = self.fly_on(now);
        self.settled = settled && !flying;
        let mut key = 0xCBF2_9CE4_8422_2325u64 ^ (self.kind as u64) << 40 ^ (self.won as u64) << 41;
        for p in &self.piles {
            key = (key ^ 0xFF).wrapping_mul(0x100_0000_01B3);
            for &(card, up) in p {
                key = (key ^ card as u64 ^ (up as u64) << 8).wrapping_mul(0x100_0000_01B3);
            }
        }
        if !self.settled {
            key ^= now;
        }
        // The marks of the piles, then the cards: those at rest as one mesh, each moved to
        // its place and turned.
        let (mut marks, mut cards, mut shade) = (Batch::default(), Batch::default(), Batch::default());
        let flat = stage::plate(1.0, LONG);
        let mut places = Vec::with_capacity(16);
        for p in 0..self.piles.len() {
            let (x, y) = self.pile_pos(r, p);
            let vw = Self::view(r);
            let cwf = cw as f32;
            places.push([(x as f32 + cwf / 2.0 - (vw.x + vw.w / 2) as f32) / cwf, ((vw.y + vw.h / 2) as f32 - (y as f32 + cwf * 0.7)) / cwf]);
        }
        for (p, w) in places.iter().enumerate() {
            let mark = if self.is_found(p) { 53 } else if self.kind == Kind::Klondike && p == 0 { 54 } else { 52 };
            marks.add(&self.meshes[mark], &Mat4::translate([w[0], w[1], 0.001]));
        }
        let stage = &mut self.stage;
        stage.begin(v.w as usize, v.h as usize, key);
        stage.backdrop(rgb(30, 110, 70), rgb(22, 84, 54));
        let (half_w, half_d) = (v.w as f32 / 2.0 / cw as f32, v.h as f32 / 2.0 / cw as f32);
        stage.look_down([0.0, 0.0, 0.0], half_w, half_d, 0.0, 0.2, 0.42, 1.0);
        for i in 0..52 {
            let body = self.fly.as_ref().and_then(|f| f.bodies[i].map(|b| &f.world.bodies[b]));
            let m = match body {
                // (Those lying in the heap a hair apart in height, so none shows through
                // another.)
                Some(b) => Mat4::translate([0.0, 0.0, i as f32 * 0.003]).mul(&stage::pose(b.pos, &b.matrix())).mul(&Mat4::translate([0.0, 0.0, -THICK / 2.0])),
                None => {
                    let s = self.shown[i];
                    // On its way it rises (the further to go, the higher), and turning over
                    // it needs room for its edge.
                    let far = libm::hypotf(want[i][0] - s[0], want[i][1] - s[1]);
                    let lift = (far * 0.3).min(0.7) + 0.5 * libm::sinf(s[3] * core::f32::consts::PI);
                    Mat4::translate([s[0], s[1], s[2] + lift + THICK / 2.0]).mul(&Mat4::rotate_y(s[3] * core::f32::consts::PI)).mul(&Mat4::translate([0.0, 0.0, -THICK / 2.0]))
                }
            };
            cards.add(&self.meshes[i], &m);
            // (Its shadow: a plain card's.)
            shade.add(&flat, &m);
        }
        // (The cards first: what they hide needn't be coloured in. Shadows last.)
        if let Some(sheet) = &self.sheet {
            stage.put(&cards.mesh, &Mat4::IDENTITY, &Look::with(sheet));
            stage.put(&marks.mesh, &Mat4::IDENTITY, &Look::with(sheet));
            stage.shadow(&shade.mesh, &Mat4::IDENTITY, 0.004, 0.34);
        }
        stage.end();
        stage.show(c, v.x, v.y);
        if self.won && self.fly.as_ref().is_none_or(|f| f.done) {
            banner(c, r, "You won!", "Press New game to play again");
        }
    }

    // ---- input ----------------------------------------------------------------------------------

    /// The pile and card under (x, y).
    fn hit(&self, r: Rect, x: i32, y: i32) -> Option<(usize, Option<usize>)> {
        let (cw, ch) = self.card_size(r);
        for p in 0..self.piles.len() {
            let (px, py) = self.pile_pos(r, p);
            let offs = self.offsets(r, p);
            for k in (0..self.piles[p].len()).rev() {
                let dx = if self.kind == Kind::Klondike && p == 1 { self.waste_shift(r, k) } else { 0 };
                if Rect::new(px + dx, py + offs[k], cw, ch).contains(x, y) {
                    return Some((p, Some(k)));
                }
            }
            if Rect::new(px, py, cw, ch).contains(x, y) {
                return Some((p, None));
            }
        }
        None
    }

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect, stats: &mut (u32, u32), sfx: &mut Sfx) -> GameAction {
        for (label, b) in self.buttons(r) {
            if b.contains(x, y) {
                match label {
                    "New game" => self.deal(),
                    "Undo" => {
                        if let Some(p) = self.undo.pop() {
                            self.piles = p;
                            self.won = false;
                            self.finishing = false;
                            self.fly = None;
                        }
                    }
                    _ => self.draw3 = !self.draw3,
                }
                return GameAction::Redraw;
            }
        }
        if self.won {
            return GameAction::None;
        }
        let (x, y) = self.layout_at(r, x, y);
        let Some((p, k)) = self.hit(r, x, y) else { return GameAction::None };
        // Klondike stock: deal to the waste (or turn the waste over).
        if self.kind == Kind::Klondike && p == 0 {
            self.snapshot();
            if self.piles[0].is_empty() {
                let w: Vec<(Card, bool)> = self.piles[1].drain(..).rev().map(|(c, _)| (c, false)).collect();
                self.piles[0] = w;
            } else {
                for _ in 0..if self.draw3 { 3 } else { 1 } {
                    if let Some((c, _)) = self.piles[0].pop() {
                        self.piles[1].push((c, true));
                    }
                }
            }
            if !self.moved_any {
                self.moved_any = true;
                stats.1 += 1;
            }
            sfx.play(Sound::Click);
            return GameAction::Redraw;
        }
        let Some(k) = k else { return GameAction::None };
        // Face-down top card of a column: turn it over.
        if self.is_tab(p) && k + 1 == self.piles[p].len() && !self.piles[p][k].1 {
            self.snapshot();
            self.piles[p][k].1 = true;
            return GameAction::Redraw;
        }
        if !self.can_lift(p, k) {
            return GameAction::None;
        }
        let (px, py) = self.pile_pos(r, p);
        let offs = self.offsets(r, p);
        let dx = if self.kind == Kind::Klondike && p == 1 { self.waste_shift(r, k) } else { 0 };
        self.drag = Some(Drag { from: p, idx: k, dx: x - (px + dx), dy: y - (py + offs[k]), x, y, moved: false });
        GameAction::Redraw
    }

    pub fn on_drag(&mut self, x: i32, y: i32) -> bool {
        if self.drag.is_none() {
            return false;
        }
        let (x, y) = self.layout_at(self.area, x, y);
        let Some(d) = self.drag.as_mut() else { return false };
        if !d.moved && (x - d.x).abs() + (y - d.y).abs() < 6 {
            return false;
        }
        d.moved = true;
        d.x = x;
        d.y = y;
        true
    }

    pub fn on_release(&mut self, r: Rect, stats: &mut (u32, u32), sfx: &mut Sfx) -> bool {
        let Some(d) = self.drag.take() else { return false };
        let target = if d.moved {
            // The pile the dragged card's middle is over.
            let (cw, ch) = self.card_size(r);
            let (mx, my) = (d.x - d.dx + cw / 2, d.y - d.dy + ch / 3);
            let mut best = None;
            for p in 0..self.piles.len() {
                let (px, py) = self.pile_pos(r, p);
                let bottom = py + self.offsets(r, p).last().copied().unwrap_or(0) + ch;
                if mx >= px - 10 && mx < px + cw + 10 && my >= py - 20 && my < bottom + 20 && self.can_drop(d.from, d.idx, p) {
                    best = Some(p);
                }
            }
            best
        } else {
            self.best_target(d.from, d.idx)
        };
        if let Some(t) = target {
            if !self.moved_any {
                stats.1 += 1;
            }
            self.do_move(d.from, d.idx, t, sfx);
            self.check_won(stats, sfx);
        }
        true
    }

    /// (For trying it out: where the last column's top card is in the window, and the game
    /// won at once.)
    #[allow(dead_code)]
    pub fn top_card(&self, r: Rect) -> (i32, i32) {
        let p = self.tab_range().end - 1;
        let (x, y) = self.pile_pos(r, p);
        let (cw, _) = self.card_size(r);
        let off = self.offsets(r, p).last().copied().unwrap_or(0);
        let w = self.on_table(r, (x + cw / 2) as f32, (y + off + 20) as f32);
        let v = Self::view(r);
        let s = self.stage.spot([w[0], w[1], 0.0]).unwrap_or((0.0, 0.0));
        (v.x + s.0 as i32, v.y + s.1 as i32)
    }

    #[allow(dead_code)]
    pub fn win_now(&mut self, played: &mut (u32, u32), sfx: &mut Sfx) {
        let found = self.found_range();
        for p in self.piles.iter_mut() {
            p.clear();
        }
        for (k, f) in found.enumerate() {
            self.piles[f] = (0..13).map(|r| (k as u8 * 13 + r, true)).collect();
        }
        self.check_won(played, sfx);
    }

    /// Sends cards up one at a time when the game is as good as won.
    pub fn tick(&mut self, now: u64, stats: &mut (u32, u32), sfx: &mut Sfx) -> bool {
        // (Cards on their way, or in the air; or the picture's edges still being smoothed.)
        let moving = !self.settled || self.stage.more();
        if !self.finishing || now < self.last_finish + 6 {
            return moving;
        }
        self.last_finish = now;
        let sources: Vec<usize> = (0..self.piles.len()).filter(|&p| !self.is_found(p) && !(self.kind == Kind::Klondike && p == 0)).collect();
        // The lowest card that can go up.
        let mut best: Option<(u8, usize, usize)> = None;
        for p in sources {
            if let Some(&(c, _)) = self.piles[p].last() {
                let idx = self.piles[p].len() - 1;
                if let Some(t) = self.found_range().find(|&t| self.can_drop(p, idx, t)) {
                    if best.is_none_or(|b| rank(c) < b.0) {
                        best = Some((rank(c), p, t));
                    }
                }
            }
        }
        match best {
            Some((_, p, t)) => {
                let idx = self.piles[p].len() - 1;
                self.do_move(p, idx, t, sfx);
                self.check_won(stats, sfx);
            }
            None => self.finishing = false,
        }
        true
    }
}

fn suit_shape(c: &mut Canvas, cx: i32, cy: i32, s: i32, which: u8, color: u32) {
    match which {
        1 => {
            // Heart
            c.circle(cx - s / 4, cy - s / 8, s / 4 + 1, color);
            c.circle(cx + s / 4, cy - s / 8, s / 4 + 1, color);
            c.triangle([(cx - s / 2, cy - s / 12), (cx + s / 2, cy - s / 12), (cx, cy + s / 2)], color);
        }
        3 => {
            // Diamond
            c.triangle([(cx, cy - s / 2), (cx - s * 2 / 5, cy), (cx + s * 2 / 5, cy)], color);
            c.triangle([(cx, cy + s / 2), (cx - s * 2 / 5, cy), (cx + s * 2 / 5, cy)], color);
        }
        0 => {
            // Spade
            c.circle(cx - s / 4, cy + s / 10, s / 4 + 1, color);
            c.circle(cx + s / 4, cy + s / 10, s / 4 + 1, color);
            c.triangle([(cx - s / 2, cy + s / 20), (cx + s / 2, cy + s / 20), (cx, cy - s / 2)], color);
            c.triangle([(cx, cy + s / 8), (cx - s / 5, cy + s / 2), (cx + s / 5, cy + s / 2)], color);
        }
        _ => {
            // Club
            let rr = s * 2 / 9 + 1;
            c.circle(cx, cy - s / 4, rr, color);
            c.circle(cx - s / 4, cy + s / 12, rr, color);
            c.circle(cx + s / 4, cy + s / 12, rr, color);
            c.triangle([(cx, cy), (cx - s / 5, cy + s / 2), (cx + s / 5, cy + s / 2)], color);
        }
    }
}

fn draw_card(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, card: Card, up: bool) {
    c.round_rect(x, y, w, h, 8, rgb(70, 70, 70));
    if !up {
        c.round_rect(x + 1, y + 1, w - 2, h - 2, 7, rgb(255, 255, 255));
        c.round_rect(x + 4, y + 4, w - 8, h - 8, 5, rgb(40, 80, 170));
        // A simple lattice pattern.
        let step = 10;
        let mut yy = y + 8;
        while yy < y + h - 10 {
            let mut xx = x + 8 + ((yy - y) / step % 2) * step / 2;
            while xx < x + w - 10 {
                c.circle(xx + 2, yy + 2, 2, rgb(80, 120, 210));
                xx += step;
            }
            yy += step;
        }
        return;
    }
    c.round_rect(x + 1, y + 1, w - 2, h - 2, 7, rgb(255, 255, 255));
    let col = if red(card) { rgb(204, 34, 34) } else { rgb(24, 24, 28) };
    let label = RANKS[rank(card) as usize];
    let big = w >= 70;
    let (size, th) = if big { (Size::Large, 32) } else { (Size::Medium, 20) };
    let lw = c.text(x + 5, y + 3, label, size, true, col);
    // The suit right beside the rank, so it shows even when cards overlap.
    let ss = if big { 18 } else { 13 };
    suit_shape(c, x + 5 + lw + 3 + ss / 2, y + 3 + th / 2, ss, suit(card), col);
    // Middle: a big suit (or the letter for J, Q, K).
    let (cx, cy) = (x + w / 2 + if big { 8 } else { 6 }, y + h / 2 + 6);
    if rank(card) >= 10 {
        c.round_rect(x + w / 4, y + h / 4, w / 2 + 4, h / 2, 6, if red(card) { rgb(252, 232, 232) } else { rgb(232, 236, 246) });
        c.text_centered(cx, cy - th / 2 - 10, label, size, true, col);
        suit_shape(c, cx, cy + th / 2 + 4, ss, suit(card), col);
    } else {
        suit_shape(c, cx, cy, (w / 2).min(h / 3), suit(card), col);
    }
}
