//! Notes: quick notes and lists, like sticky notes. A list of notes on the left (the most
//! recently changed first, each with its first line and when it was changed), the note being
//! written on the right in its own colour. New note, Delete (asked first), the note's colour, and
//! Read aloud. Notes save themselves a moment after typing stops, in Solon storage ("Notes.txt").

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::gfx::{rgb, Canvas, Rect, Size};
use crate::settings::Settings;
use crate::textarea::TextArea;

const INK: u32 = rgb(28, 32, 40);
const DIM: u32 = rgb(110, 116, 126);
const ACCENT: u32 = rgb(230, 170, 20);
/// Sticky-note colours: yellow, pink, blue, green, purple, white.
const COLORS: [u32; 6] = [rgb(255, 241, 168), rgb(255, 214, 224), rgb(206, 230, 255), rgb(212, 242, 206), rgb(232, 218, 250), rgb(255, 255, 255)];
const MAX: usize = 20_000;

#[derive(Clone)]
pub struct Note {
    pub text: String,
    pub color: u8,
    /// When it was last changed: (year, month, day, hour, minute).
    pub changed: (u16, u8, u8, u8, u8),
}

impl Note {
    /// The first line that has something on it (the note's title in the list).
    pub fn title(&self) -> &str {
        self.text.lines().map(|l| l.trim()).find(|l| !l.is_empty()).unwrap_or("New note")
    }
}

pub enum NotesAction {
    None,
    Redraw,
    Toast(String),
}

pub struct NotesApp {
    pub notes: Vec<Note>,
    sel: usize,
    editor: Option<TextArea>,
    /// The note being written changed and hasn't been saved (since this tick).
    dirty_at: Option<u64>,
    confirm_delete: bool,
    loaded: bool,
    /// The list's first row shown.
    scroll: usize,
}

/// The notes file: each note starts with a line "~~~ note <colour> <yyyy-mm-dd hh:mm>", then its
/// lines (a line of the note that starts with "~~~" gets a backslash in front).
pub fn parse(text: &str) -> Vec<Note> {
    let mut out: Vec<Note> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("~~~ note") {
            let mut parts = rest.split_whitespace();
            let color = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0u8).min(COLORS.len() as u8 - 1);
            let date = parts.next().unwrap_or("");
            let time = parts.next().unwrap_or("");
            let num = |s: &str| s.parse::<u16>().unwrap_or(0);
            let d: Vec<u16> = date.split('-').map(num).collect();
            let t: Vec<u16> = time.split(':').map(num).collect();
            let changed = (*d.first().unwrap_or(&2026), *d.get(1).unwrap_or(&1) as u8, *d.get(2).unwrap_or(&1) as u8, *t.first().unwrap_or(&0) as u8, *t.get(1).unwrap_or(&0) as u8);
            out.push(Note { text: String::new(), color, changed });
        } else if let Some(n) = out.last_mut() {
            let line = line.strip_prefix('\\').filter(|l| l.starts_with("~~~")).unwrap_or(line);
            if !n.text.is_empty() || !line.is_empty() {
                if !n.text.is_empty() {
                    n.text.push('\n');
                }
                n.text.push_str(line);
            }
        }
    }
    for n in &mut out {
        let trimmed = n.text.trim_end_matches('\n').len();
        n.text.truncate(trimmed);
    }
    out
}

pub fn to_text(notes: &[Note]) -> String {
    let mut s = String::new();
    for n in notes {
        let (y, mo, d, h, mi) = n.changed;
        s += &format!("~~~ note {} {:04}-{:02}-{:02} {:02}:{:02}\n", n.color, y, mo, d, h, mi);
        for line in n.text.lines() {
            if line.starts_with("~~~") {
                s.push('\\');
            }
            s += line;
            s.push('\n');
        }
    }
    s
}

fn now() -> (u16, u8, u8, u8, u8) {
    let (y, mo, d) = crate::rtc::date();
    let (h, mi, _) = crate::rtc::time();
    (y, mo, d, h, mi)
}

impl NotesApp {
    pub fn new() -> NotesApp {
        NotesApp { notes: Vec::new(), sel: 0, editor: None, dirty_at: None, confirm_delete: false, loaded: false, scroll: 0 }
    }

    pub fn loaded(&self) -> bool {
        self.loaded
    }

    pub fn load(&mut self, text: Option<&str>) {
        self.notes = text.map(parse).unwrap_or_default();
        self.sort();
        self.loaded = true;
        self.sel = 0;
        self.open_selected();
    }

    fn sort(&mut self) {
        self.notes.sort_by(|a, b| b.changed.cmp(&a.changed));
    }

    /// Show one note (from the Applications menu's search).
    pub fn show(&mut self, i: usize) {
        if i < self.notes.len() && i != self.sel {
            self.take_editor();
            self.sel = i;
            self.open_selected();
        }
        self.scroll = self.scroll.min(i).max(i.saturating_sub(4));
    }

    fn open_selected(&mut self) {
        self.editor = self.notes.get(self.sel).map(|n| TextArea::new(&n.text, Size::Medium, MAX));
    }

    /// Put what's in the editor back into its note.
    fn take_editor(&mut self) {
        if let (Some(e), Some(n)) = (&self.editor, self.notes.get_mut(self.sel)) {
            let t = e.text();
            if t != n.text {
                n.text = t;
                n.changed = now();
            }
        }
    }

    /// Notes to save, if typing stopped a moment ago (or `now` is None: save straight away).
    pub fn tick(&mut self, now_ticks: Option<u64>) -> Option<String> {
        let at = self.dirty_at?;
        if let Some(t) = now_ticks {
            if t < at + crate::interrupts::HZ * 3 / 2 {
                return None;
            }
        }
        self.dirty_at = None;
        self.take_editor();
        Some(to_text(&self.notes))
    }

    // ---- layout ---------------------------------------------------------------------------

    fn list_w(r: Rect) -> i32 {
        (r.w * 3 / 10).clamp(200, 300)
    }
    fn new_btn(r: Rect) -> Rect {
        Rect::new(r.x + 14, r.y + 14, Self::list_w(r) - 28, 42)
    }
    fn row(r: Rect, k: usize) -> Rect {
        Rect::new(r.x + 10, r.y + 68 + k as i32 * 64, Self::list_w(r) - 20, 58)
    }
    fn rows_shown(r: Rect) -> usize {
        ((r.h - 76) / 64).max(1) as usize
    }
    fn editor_rect(r: Rect) -> Rect {
        let x = r.x + Self::list_w(r) + 12;
        Rect::new(x, r.y + 64, r.x + r.w - 14 - x, r.h - 78)
    }
    /// Along the top of the note: the colours, Read aloud, Delete.
    fn color_btn(r: Rect, k: usize) -> Rect {
        let e = Self::editor_rect(r);
        Rect::new(e.x + k as i32 * 40, r.y + 16, 32, 32)
    }
    fn read_btn(r: Rect) -> Rect {
        let e = Self::editor_rect(r);
        Rect::new(e.x + e.w - 100 - 10 - 130, r.y + 12, 130, 40)
    }
    fn delete_btn(r: Rect) -> Rect {
        let e = Self::editor_rect(r);
        Rect::new(e.x + e.w - 100, r.y + 12, 100, 40)
    }
    fn confirm_btns(r: Rect) -> (Rect, Rect) {
        let e = Self::editor_rect(r);
        let y = e.y + e.h / 2 + 10;
        (Rect::new(e.x + e.w / 2 - 170, y, 160, 44), Rect::new(e.x + e.w / 2 + 10, y, 160, 44))
    }

    pub fn draw(&self, c: &mut Canvas, r: Rect, s: &Settings) {
        c.fill_rect(r.x, r.y, r.w, r.h, rgb(250, 250, 252));
        let lw = Self::list_w(r);
        c.fill_rect(r.x, r.y, lw, r.h, rgb(243, 244, 247));
        crate::docshell::button(c, Self::new_btn(r), "+  New note", true, ACCENT);
        if self.notes.is_empty() {
            let e = Self::editor_rect(r);
            crate::icons::empty_state(c, crate::desktop::App::Notes, e.x + e.w / 2, e.y + e.h / 2 - 110, "No notes yet", "Click \"New note\" to write one: a shopping list, a phone message,", INK, DIM);
            c.text_centered(e.x + e.w / 2, e.y + e.h / 2 + 32, "anything to remember. Notes save themselves.", Size::Small, false, DIM);
            return;
        }
        for (k, n) in self.notes.iter().enumerate().skip(self.scroll).take(Self::rows_shown(r)) {
            let b = Self::row(r, k - self.scroll);
            let sel = k == self.sel;
            c.round_rect(b.x, b.y, b.w, b.h, 10, if sel { COLORS[n.color as usize] } else { rgb(255, 255, 255) });
            c.round_rect(b.x, b.y, 6, b.h, 3, crate::gfx::mix(COLORS[n.color as usize], INK, 60));
            // The title from the editor for the note being written (it changes as you type).
            let text = if sel { self.editor.as_ref().map(|e| e.text()).unwrap_or_default() } else { n.text.clone() };
            let probe = Note { text, color: n.color, changed: n.changed };
            let title = crate::photos::ellipsize(probe.title(), b.w - 30, Size::Small, true);
            c.text(b.x + 16, b.y + 9, &title, Size::Small, true, INK);
            let (y, mo, d, h, mi) = n.changed;
            let today = crate::rtc::date();
            let when = if (y, mo, d) == today { format!("Today, {}", s.clock_text(h, mi)) } else { format!("{} {}, {}", crate::settings::MONTHS[mo as usize - 1], d, y) };
            c.text(b.x + 16, b.y + 32, &when, Size::Small, false, DIM);
        }
        if self.notes.len() > Self::rows_shown(r) {
            c.text_centered(r.x + lw / 2, r.y + r.h - 22, &format!("{} notes (scroll for more)", self.notes.len()), Size::Small, false, DIM);
        }
        let Some(n) = self.notes.get(self.sel) else { return };
        for k in 0..COLORS.len() {
            let b = Self::color_btn(r, k);
            c.circle(b.x + 16, b.y + 16, 15, crate::gfx::mix(COLORS[k], INK, 50));
            c.circle(b.x + 16, b.y + 16, 13, COLORS[k]);
            if k == n.color as usize {
                c.circle(b.x + 16, b.y + 16, 5, INK);
            }
        }
        let reading = crate::speak::reading_for(crate::speak::DOCUMENTS) && crate::speak::active();
        crate::docshell::button(c, Self::read_btn(r), if reading { "Stop reading" } else { "Read aloud" }, false, ACCENT);
        crate::docshell::button(c, Self::delete_btn(r), "Delete", false, ACCENT);
        let e = Self::editor_rect(r);
        if let Some(ed) = &self.editor {
            ed.draw(c, e, COLORS[n.color as usize], !self.confirm_delete);
        }
        if self.confirm_delete {
            c.round_rect(e.x + 20, e.y + e.h / 2 - 70, e.w - 40, 150, 14, rgb(255, 255, 255));
            c.text_centered(e.x + e.w / 2, e.y + e.h / 2 - 48, "Delete this note?", Size::Medium, true, INK);
            c.text_centered(e.x + e.w / 2, e.y + e.h / 2 - 16, "It can't be brought back.", Size::Small, false, DIM);
            let (yes, no) = Self::confirm_btns(r);
            crate::docshell::button(c, yes, "Delete it", true, rgb(214, 64, 52));
            crate::docshell::button(c, no, "Keep it", false, ACCENT);
        }
    }

    fn changed(&mut self, t: u64) {
        self.dirty_at = Some(t);
    }

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect, t: u64) -> NotesAction {
        if self.confirm_delete {
            let (yes, no) = Self::confirm_btns(r);
            if yes.contains(x, y) {
                self.confirm_delete = false;
                if self.sel < self.notes.len() {
                    self.notes.remove(self.sel);
                }
                self.sel = self.sel.min(self.notes.len().saturating_sub(1));
                self.open_selected();
                self.changed(t);
                return NotesAction::Toast(String::from("Note deleted"));
            }
            if no.contains(x, y) {
                self.confirm_delete = false;
            }
            return NotesAction::Redraw;
        }
        if Self::new_btn(r).contains(x, y) {
            self.take_editor();
            // An empty note already there is used instead of making another.
            self.notes.retain(|n| !n.text.trim().is_empty());
            self.notes.insert(0, Note { text: String::new(), color: 0, changed: now() });
            self.sel = 0;
            self.scroll = 0;
            self.open_selected();
            self.changed(t);
            return NotesAction::Redraw;
        }
        for k in self.scroll..self.notes.len().min(self.scroll + Self::rows_shown(r)) {
            if Self::row(r, k - self.scroll).contains(x, y) {
                if k != self.sel {
                    self.take_editor();
                    self.sel = k;
                    self.open_selected();
                }
                return NotesAction::Redraw;
            }
        }
        if self.notes.is_empty() {
            return NotesAction::None;
        }
        for k in 0..COLORS.len() {
            if Self::color_btn(r, k).contains(x, y) {
                if let Some(n) = self.notes.get_mut(self.sel) {
                    n.color = k as u8;
                    self.changed(t);
                }
                return NotesAction::Redraw;
            }
        }
        if Self::read_btn(r).contains(x, y) {
            if crate::speak::reading_for(crate::speak::DOCUMENTS) && crate::speak::active() {
                crate::speak::stop();
            } else if let Some(e) = &self.editor {
                crate::speak::say(crate::speak::DOCUMENTS, &e.text());
            }
            return NotesAction::Redraw;
        }
        if Self::delete_btn(r).contains(x, y) {
            if self.editor.as_ref().is_some_and(|e| e.is_empty()) {
                // Nothing in it: no need to ask.
                self.notes.remove(self.sel);
                self.sel = self.sel.min(self.notes.len().saturating_sub(1));
                self.open_selected();
                self.changed(t);
            } else {
                self.confirm_delete = true;
            }
            return NotesAction::Redraw;
        }
        let e = Self::editor_rect(r);
        if let Some(ed) = &mut self.editor {
            if ed.on_press(x, y, e) {
                return NotesAction::Redraw;
            }
        }
        NotesAction::None
    }

    pub fn on_wheel(&mut self, delta: i8, x: i32, r: Rect) -> bool {
        if x < r.x + Self::list_w(r) {
            let max = self.notes.len().saturating_sub(Self::rows_shown(r));
            let new = if delta > 0 { self.scroll.saturating_sub(1) } else { (self.scroll + 1).min(max) };
            let changed = new != self.scroll;
            self.scroll = new;
            return changed;
        }
        let e = Self::editor_rect(r);
        self.editor.as_mut().is_some_and(|ed| ed.on_wheel(delta, e))
    }

    /// None: not handled (Esc closes the window).
    pub fn on_key(&mut self, sc: u8, r: Rect, t: u64) -> Option<bool> {
        if self.confirm_delete {
            if sc == 0x01 || sc == 0x1C {
                self.confirm_delete = false;
                return Some(true);
            }
            return Some(false);
        }
        let e = Self::editor_rect(r);
        let ed = self.editor.as_mut()?;
        let before = ed.text().len();
        let r = ed.on_key(sc, e)?;
        if r && ed.text().len() != before || matches!(sc, 0x0E | 0x53 | 0x1C) {
            self.changed(t);
        }
        Some(r)
    }
}
