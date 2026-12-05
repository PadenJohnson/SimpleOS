//! The people who use the computer: each has a name, a picture (a colour with their
//! initial), maybe a PIN, and settings of their own. With two or more, Solon asks "Who's
//! using the computer?" when it starts, and the power menu has "Switch person".
//!
//! What's a person's own: everything in Settings that's about how they like the computer
//! (background, text size, pointer, clicks, colours, voice and reading aloud, kids mode and
//! its apps). What's the computer's (`Settings::computer`): the screens, sound output, sleep,
//! the clock's daylight saving, the local network. The library (photos, music, documents) is
//! shared.
//!
//! People are kept in `People.txt` in the library, a line each: number, colour, PIN, name.
//! The first person's settings are `Settings.txt` (as before there were people), the others'
//! `Settings-<number>.txt`. A PIN keeps the family out of each other's desktops; it isn't a
//! lock on the files (anyone with the stick can read those).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::gfx::{rgb, text_width, Canvas, Rect, Size};
use crate::settings::NO_PIN;
use crate::textfield::{TextEvent, TextField};

/// The colours a picture can be.
pub const COLOURS: [u32; 10] = [
    rgb(46, 134, 222),
    rgb(142, 68, 173),
    rgb(39, 174, 96),
    rgb(230, 126, 34),
    rgb(231, 76, 60),
    rgb(22, 160, 133),
    rgb(52, 73, 94),
    rgb(214, 48, 135),
    rgb(127, 140, 41),
    rgb(160, 104, 64),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    pub id: u32,
    pub name: String,
    pub colour: u8,
    /// Four numbers (NO_PIN: none).
    pub pin: u32,
}

impl Person {
    pub fn initial(&self) -> char {
        self.name.chars().find(|c| c.is_alphanumeric()).map_or('?', |c| c.to_uppercase().next().unwrap_or(c))
    }
    pub fn has_pin(&self) -> bool {
        self.pin != NO_PIN
    }
    pub fn colour(&self) -> u32 {
        COLOURS[self.colour as usize % COLOURS.len()]
    }
}

/// Where a person's settings are kept.
pub fn settings_file(id: u32) -> String {
    if id <= 1 { String::from("Settings.txt") } else { format!("Settings-{}.txt", id) }
}

#[derive(Clone, Default)]
pub struct People {
    pub list: Vec<Person>,
}

impl People {
    pub fn from_text(t: &str) -> People {
        let mut list: Vec<Person> = Vec::new();
        for line in t.lines() {
            let mut it = line.splitn(4, '|');
            let (Some(id), Some(colour), Some(pin), Some(name)) = (it.next(), it.next(), it.next(), it.next()) else { continue };
            let (Ok(id), Ok(colour), Ok(pin)) = (id.trim().parse::<u32>(), colour.trim().parse::<u8>(), pin.trim().parse::<u32>()) else { continue };
            let name: String = name.trim().chars().take(24).collect();
            if id == 0 || name.is_empty() || list.iter().any(|p| p.id == id) {
                continue;
            }
            list.push(Person { id, name, colour: colour % COLOURS.len() as u8, pin: if pin <= 9999 { pin } else { NO_PIN } });
        }
        People { list }
    }

    pub fn to_text(&self) -> String {
        self.list.iter().map(|p| format!("{}|{}|{}|{}\n", p.id, p.colour, p.pin, p.name.replace(['\n', '|'], " "))).collect()
    }

    pub fn get(&self, id: u32) -> Option<&Person> {
        self.list.iter().find(|p| p.id == id)
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut Person> {
        self.list.iter_mut().find(|p| p.id == id)
    }

    /// The number for someone new (never one that was used: their old settings file may
    /// still be there).
    pub fn next_id(&self, highest_used: u32) -> u32 {
        self.list.iter().map(|p| p.id).max().unwrap_or(1).max(highest_used) + 1
    }

    /// More than one person: Solon asks who's using it.
    pub fn several(&self) -> bool {
        self.list.len() >= 2
    }
}

/// The people, and who's using the computer, for the Settings window (kept by the desktop).
pub static STATUS: spin::Mutex<(Vec<Person>, u32)> = spin::Mutex::new((Vec::new(), 1));

/// A person's picture: a circle of their colour with their initial.
pub fn draw_face(c: &mut Canvas, cx: i32, cy: i32, r: i32, colour: u32, initial: char) {
    use crate::font::Face;
    c.circle(cx, cy, r, colour);
    let px = (r * 11 / 10).clamp(10, 200) as u16;
    let s: String = core::iter::once(initial).collect();
    let w = crate::font::width(&s, Face::SansBold, px);
    c.text_face((cx - w / 2) * 64, cy + px as i32 * 36 / 100, &s, Face::SansBold, px, rgb(255, 255, 255));
}

fn draw_lock(c: &mut Canvas, x: i32, y: i32, col: u32) {
    c.outline_rect(x + 3, y, 8, 8, col);
    c.outline_rect(x + 4, y + 1, 6, 7, col);
    c.round_rect(x, y + 7, 14, 11, 2, col);
}

// ---- "Who's using the computer?" -----------------------------------------------------------

pub enum WhoAction {
    None,
    Redraw,
    /// This person (their PIN is asked for next, if they have one).
    Pick(u32),
    /// Back to the desktop as it was (after "Switch person").
    Cancel,
}

pub struct WhoScreen {
    pub selected: usize,
    /// Shown at start: there's no going back to a desktop yet.
    pub at_start: bool,
}

const TILE_W: i32 = 180;
const TILE_H: i32 = 210;

impl WhoScreen {
    pub fn new(at_start: bool, current: usize) -> WhoScreen {
        WhoScreen { selected: current, at_start }
    }

    fn tiles(screen: Rect, n: usize) -> Vec<Rect> {
        let per_row = ((screen.w - 80) / (TILE_W + 24)).clamp(1, 6) as usize;
        let rows = n.div_ceil(per_row);
        let top = screen.y + (screen.h - rows as i32 * (TILE_H + 24)) / 2 + 30;
        (0..n)
            .map(|k| {
                let in_row = per_row.min(n - k / per_row * per_row);
                let row_w = in_row as i32 * (TILE_W + 24) - 24;
                let x0 = screen.x + (screen.w - row_w) / 2;
                Rect::new(x0 + (k % per_row) as i32 * (TILE_W + 24), top + (k / per_row) as i32 * (TILE_H + 24), TILE_W, TILE_H)
            })
            .collect()
    }

    fn back(screen: Rect, people: usize) -> Rect {
        let below = Self::tiles(screen, people).last().map_or(screen.y + screen.h / 2, |t| t.y + t.h);
        Rect::new(screen.x + screen.w / 2 - 70, (below + 40).min(screen.y + screen.h - 120), 140, 40)
    }

    pub fn draw(&self, c: &mut Canvas, screen: Rect, people: &People, clock: &str) {
        c.fill_rect_alpha(screen.x, screen.y, screen.w, screen.h, rgb(22, 28, 40), 236);
        c.text_centered(screen.x + screen.w / 2, screen.y + 36, clock, Size::Large, true, rgb(230, 234, 242));
        let tiles = Self::tiles(screen, people.list.len());
        let title_y = tiles.first().map_or(screen.y + 120, |t| t.y - 76);
        c.text_centered(screen.x + screen.w / 2, title_y, "Who's using the computer?", Size::Large, true, rgb(255, 255, 255));
        for (k, (p, t)) in people.list.iter().zip(&tiles).enumerate() {
            if k == self.selected {
                c.round_rect(t.x, t.y, t.w, t.h, 18, rgb(255, 255, 255));
                c.circle_alpha(t.x + t.w / 2, t.y + 84, 66, 0, 40);
            } else {
                c.round_rect(t.x, t.y, t.w, t.h, 18, rgb(236, 239, 245));
            }
            draw_face(c, t.x + t.w / 2, t.y + 82, 62, p.colour(), p.initial());
            let name = crate::photos::ellipsize(&p.name, t.w - 20, Size::Medium, true);
            c.text_centered(t.x + t.w / 2, t.y + 160, &name, Size::Medium, true, rgb(32, 36, 44));
            if p.has_pin() {
                draw_lock(c, t.x + t.w - 30, t.y + 14, rgb(108, 114, 126));
            }
        }
        if !self.at_start {
            let b = Self::back(screen, people.list.len());
            c.round_rect(b.x, b.y, b.w, b.h, 10, rgb(236, 239, 245));
            c.text_centered(b.x + b.w / 2, b.y + 10, "Cancel", Size::Small, true, rgb(32, 36, 44));
        }
        let hint = "Click your picture (or use the arrow keys and Enter)";
        c.text(screen.x + (screen.w - text_width(hint, Size::Small, false)) / 2, screen.y + screen.h - 40, hint, Size::Small, false, rgb(190, 196, 208));
    }

    pub fn on_press(&mut self, x: i32, y: i32, screen: Rect, people: &People) -> WhoAction {
        for (k, t) in Self::tiles(screen, people.list.len()).iter().enumerate() {
            if t.contains(x, y) {
                self.selected = k;
                return WhoAction::Pick(people.list[k].id);
            }
        }
        if !self.at_start && Self::back(screen, people.list.len()).contains(x, y) {
            return WhoAction::Cancel;
        }
        WhoAction::None
    }

    pub fn on_key(&mut self, sc: u8, people: &People) -> WhoAction {
        let n = people.list.len().max(1);
        match sc {
            0x4B | 0x48 => self.selected = (self.selected + n - 1) % n,
            0x4D | 0x50 | 0x0F => self.selected = (self.selected + 1) % n,
            0x1C | 0x39 => return people.list.get(self.selected).map_or(WhoAction::None, |p| WhoAction::Pick(p.id)),
            0x01 if !self.at_start => return WhoAction::Cancel,
            // 1 to 9: the person in that place.
            0x02..=0x0A if ((sc - 0x02) as usize) < people.list.len() => {
                self.selected = (sc - 0x02) as usize;
                return WhoAction::Pick(people.list[self.selected].id);
            }
            _ => return WhoAction::None,
        }
        WhoAction::Redraw
    }
}

// ---- a person's name and picture -----------------------------------------------------------

pub enum FormAction {
    None,
    Redraw,
    Cancel,
    /// Done: the name, the colour, and (someone new) whether they're a child.
    Save { name: String, colour: u8, child: bool },
}

/// Adding someone, or changing the name and picture of the person using the computer.
pub struct PersonForm {
    /// Who's being changed (None: someone new).
    pub id: Option<u32>,
    pub name: TextField,
    pub colour: u8,
    /// Someone new is a child: their desktop starts in kids mode, with the grown-up PIN of
    /// the person adding them (if they have one).
    pub child: bool,
    pub can_be_child: bool,
    pub problem: Option<&'static str>,
}

impl PersonForm {
    pub fn new(id: Option<u32>, name: &str, colour: u8, can_be_child: bool) -> PersonForm {
        PersonForm { id, name: TextField::any(name, 24, false), colour, child: false, can_be_child, problem: None }
    }

    pub fn rect(screen: Rect) -> Rect {
        let w = 560.min(screen.w - 32);
        let h = 430;
        Rect::new(screen.x + (screen.w - w) / 2, screen.y + (screen.h - h) / 2, w, h)
    }

    fn field(b: Rect) -> Rect {
        Rect::new(b.x + 150, b.y + 84, b.w - 174, 40)
    }

    fn swatch(b: Rect, k: usize) -> Rect {
        let per = 5;
        Rect::new(b.x + 150 + (k % per) as i32 * 52, b.y + 150 + (k / per) as i32 * 52, 44, 44)
    }

    fn child_box(b: Rect) -> Rect {
        Rect::new(b.x + 24, b.y + 272, b.w - 48, 50)
    }

    fn buttons(b: Rect) -> (Rect, Rect) {
        let save = Rect::new(b.x + b.w - 24 - 130, b.y + b.h - 64, 130, 42);
        (Rect::new(save.x - 140, save.y, 130, 42), save)
    }

    pub fn draw(&self, c: &mut Canvas, screen: Rect) {
        c.fill_rect_alpha(screen.x, screen.y, screen.w, screen.h, 0, 120);
        let b = Self::rect(screen);
        c.shadow(b.x, b.y + 8, b.w, b.h, 18, 28, 110);
        c.round_rect(b.x, b.y, b.w, b.h, 18, rgb(250, 251, 253));
        let ink = rgb(32, 36, 44);
        let dim = rgb(108, 114, 126);
        c.text(b.x + 24, b.y + 24, if self.id.is_some() { "Your name and picture" } else { "Add a person" }, Size::Medium, true, ink);
        draw_face(c, b.x + 74, b.y + 150, 50, COLOURS[self.colour as usize % COLOURS.len()], self.name.text.chars().find(|c| c.is_alphanumeric()).map_or('?', |c| c.to_uppercase().next().unwrap_or(c)));
        c.text(b.x + 150, b.y + 62, "Name", Size::Small, true, ink);
        self.name.draw(c, Self::field(b));
        for (k, &col) in COLOURS.iter().enumerate() {
            let s = Self::swatch(b, k);
            if k == self.colour as usize {
                c.circle(s.x + s.w / 2, s.y + s.h / 2, s.w / 2 + 3, ink);
                c.circle(s.x + s.w / 2, s.y + s.h / 2, s.w / 2, rgb(255, 255, 255));
            }
            c.circle(s.x + s.w / 2, s.y + s.h / 2, s.w / 2 - 4, col);
        }
        if self.id.is_none() {
            let cb = Self::child_box(b);
            let on = self.child && self.can_be_child;
            c.round_rect(cb.x, cb.y + 12, 26, 26, 6, if on { rgb(46, 134, 222) } else { rgb(226, 230, 236) });
            if on {
                c.text(cb.x + 6, cb.y + 14, "\u{2713}", Size::Small, true, rgb(255, 255, 255));
            }
            c.text(cb.x + 40, cb.y + 6, "A child: their desktop is in kids mode", Size::Small, true, if self.can_be_child { ink } else { dim });
            let help = if self.can_be_child { "With your grown-up PIN to turn it off" } else { "Choose a grown-up PIN first (Settings > Kids)" };
            c.text(cb.x + 40, cb.y + 28, help, Size::Small, false, dim);
        }
        if let Some(p) = self.problem {
            c.text(b.x + 24, b.y + b.h - 54, p, Size::Small, false, rgb(200, 50, 40));
        }
        let (cancel, save) = Self::buttons(b);
        crate::docshell::button(c, cancel, "Cancel", false, rgb(46, 134, 222));
        crate::docshell::button(c, save, if self.id.is_some() { "Save" } else { "Add" }, true, rgb(46, 134, 222));
    }

    fn done(&mut self) -> FormAction {
        let name = String::from(self.name.text.trim());
        if name.is_empty() {
            self.problem = Some("Type a name first");
            return FormAction::Redraw;
        }
        FormAction::Save { name, colour: self.colour, child: self.child && self.can_be_child && self.id.is_none() }
    }

    pub fn on_press(&mut self, x: i32, y: i32, screen: Rect) -> FormAction {
        let b = Self::rect(screen);
        let (cancel, save) = Self::buttons(b);
        if cancel.contains(x, y) || !b.contains(x, y) {
            return FormAction::Cancel;
        }
        if save.contains(x, y) {
            return self.done();
        }
        for k in 0..COLOURS.len() {
            if Self::swatch(b, k).contains(x, y) {
                self.colour = k as u8;
                return FormAction::Redraw;
            }
        }
        if self.id.is_none() && self.can_be_child && Self::child_box(b).contains(x, y) {
            self.child = !self.child;
            return FormAction::Redraw;
        }
        FormAction::None
    }

    pub fn on_key(&mut self, sc: u8) -> FormAction {
        match self.name.on_key(sc) {
            TextEvent::Submit => self.done(),
            TextEvent::Cancel => FormAction::Cancel,
            TextEvent::Changed => {
                self.problem = None;
                FormAction::Redraw
            }
            TextEvent::None => FormAction::None,
        }
    }
}
