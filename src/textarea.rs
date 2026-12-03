//! A text box of several lines (a note, a contact's notes): typing, word wrap, the caret moved
//! with the arrows, Home, End, Page Up/Down and the mouse, Enter for a new line, Backspace and
//! Delete, Ctrl+V to paste (Ctrl+C copies the whole text). Scrolls to keep the caret in view.
//!
//! Checklists (where `checks` is on: Notes): a line that starts "[ ] " or "[x] " shows a box
//! to tick in place of the brackets; a click on the box ticks or unticks it (a ticked line is
//! greyed and struck through), and Enter on such a line starts the next item.

use alloc::string::String;
use alloc::vec::Vec;

use crate::gfx::{rgb, text_width, Canvas, Rect, Size};
use crate::keys::{Key, Keys};

pub struct TextArea {
    chars: Vec<char>,
    /// The caret: before character `caret`.
    caret: usize,
    /// The first line shown.
    top: usize,
    keys: Keys,
    pub size: Size,
    max: usize,
    /// Where the caret wants to be across when moving up and down.
    want_x: Option<i32>,
    /// Lines starting "[ ] " or "[x] " are checklist items.
    pub checks: bool,
    /// A box was ticked or unticked by a click (the text changed): taken by `take_ticked`.
    ticked: bool,
}

/// One shown line: characters `start..end` (the line break, if any, is at `end`).
#[derive(Clone, Copy)]
struct Line {
    start: usize,
    end: usize,
}

impl TextArea {
    pub fn new(text: &str, size: Size, max: usize) -> TextArea {
        let chars: Vec<char> = text.chars().filter(|&c| c != '\r').collect();
        TextArea { caret: chars.len(), chars, top: 0, keys: Keys::default(), size, max, want_x: None, checks: false, ticked: false }
    }

    /// Where the line (up to a line break) holding character `i` starts.
    fn para_start(&self, i: usize) -> usize {
        self.chars[..i.min(self.chars.len())].iter().rposition(|&c| c == '\n').map_or(0, |k| k + 1)
    }

    /// A checklist item starting at `start`: whether it's ticked.
    fn check_at(&self, start: usize) -> Option<bool> {
        if !self.checks {
            return None;
        }
        match self.chars.get(start..start + 4)? {
            ['[', ' ', ']', ' '] => Some(false),
            ['[', 'x' | 'X', ']', ' '] => Some(true),
            _ => None,
        }
    }

    /// Make the line the caret is on a checklist item, or an ordinary line again.
    pub fn toggle_checklist(&mut self) {
        let s = self.para_start(self.caret);
        if self.check_at(s).is_some() {
            self.chars.drain(s..s + 4);
            self.caret = self.caret.saturating_sub(4).max(s);
        } else if self.chars.len() + 4 <= self.max {
            for (k, ch) in ['[', ' ', ']', ' '].into_iter().enumerate() {
                self.chars.insert(s + k, ch);
            }
            self.caret += 4;
        }
        self.want_x = None;
    }

    /// True once after a click ticked or unticked a box.
    pub fn take_ticked(&mut self) -> bool {
        core::mem::take(&mut self.ticked)
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.iter().all(|c| c.is_whitespace())
    }

    fn line_h(&self) -> i32 {
        self.size.px() as i32 + 10
    }

    fn width(&self, s: &[char]) -> i32 {
        text_width(&s.iter().collect::<String>(), self.size, false)
    }

    /// The text wrapped to `w` pixels: at spaces where possible, anywhere in a word too long
    /// for a line.
    fn lines(&self, w: i32) -> Vec<Line> {
        let mut out = Vec::new();
        let mut start = 0;
        let n = self.chars.len();
        loop {
            // The paragraph's end.
            let para_end = self.chars[start..].iter().position(|&c| c == '\n').map_or(n, |p| start + p);
            let mut s = start;
            loop {
                if s >= para_end {
                    out.push(Line { start: s, end: s });
                    break;
                }
                // Grow the line a character at a time; remember the last space.
                let mut e = s;
                let mut last_space = None;
                let mut used = 0;
                while e < para_end {
                    let cw = self.width(&self.chars[e..e + 1]);
                    if used + cw > w && e > s {
                        break;
                    }
                    used += cw;
                    if self.chars[e] == ' ' {
                        last_space = Some(e);
                    }
                    e += 1;
                }
                if e >= para_end {
                    out.push(Line { start: s, end: para_end });
                    break;
                }
                let cut = match last_space {
                    Some(sp) if sp > s => sp + 1,
                    _ => e,
                };
                out.push(Line { start: s, end: cut });
                s = cut;
            }
            if para_end >= n {
                break;
            }
            start = para_end + 1;
        }
        out
    }

    /// The line the caret is on.
    fn caret_line(&self, lines: &[Line]) -> usize {
        let mut k = 0;
        for (i, l) in lines.iter().enumerate() {
            if self.caret >= l.start {
                k = i;
            }
        }
        k
    }

    fn x_of(&self, l: Line, i: usize) -> i32 {
        self.width(&self.chars[l.start..i.clamp(l.start, l.end)])
    }

    fn index_at_x(&self, l: Line, x: i32) -> usize {
        let mut best = l.start;
        for i in l.start..=l.end {
            if self.x_of(l, i) <= x + 3 {
                best = i;
            } else {
                break;
            }
        }
        // A wrapped line ends at the space it broke at: stay before it.
        if best == l.end && l.end > l.start && self.chars.get(l.end - 1) == Some(&' ') && self.chars.get(l.end) != Some(&'\n') && l.end < self.chars.len() {
            best = l.end - 1;
        }
        best
    }

    fn visible(&self, r: Rect) -> usize {
        ((r.h - 16) / self.line_h()).max(1) as usize
    }

    /// Keep the caret's line in view.
    fn follow(&mut self, r: Rect) {
        let lines = self.lines(r.w - 24);
        let k = self.caret_line(&lines);
        let vis = self.visible(r);
        if k < self.top {
            self.top = k;
        } else if k >= self.top + vis {
            self.top = k + 1 - vis;
        }
    }

    pub fn draw(&self, c: &mut Canvas, r: Rect, bg: u32, focused: bool) {
        c.round_rect(r.x, r.y, r.w, r.h, 10, bg);
        let lines = self.lines(r.w - 24);
        let lh = self.line_h();
        let k = self.caret_line(&lines);
        for (i, l) in lines.iter().enumerate().skip(self.top).take(self.visible(r)) {
            let y = r.y + 8 + (i - self.top) as i32 * lh;
            let s: String = self.chars[l.start..l.end].iter().collect();
            // A checklist item: a box over the brackets; ticked ones greyed and struck through
            // (their following lines too, when an item wraps).
            let para = self.para_start(l.start);
            let item = self.check_at(para);
            let ink = if item == Some(true) { rgb(140, 144, 152) } else { rgb(30, 32, 38) };
            let tw = c.text(r.x + 12, y + 4, s.trim_end_matches('\n'), self.size, false, ink);
            if let Some(done) = item {
                let pw = self.width(&self.chars[para..para + 4]);
                let from = if para == l.start { pw } else { 0 };
                if para == l.start {
                    c.fill_rect(r.x + 12, y + 2, pw - 2, lh - 4, bg);
                    let b = (lh - 12).min(pw - 6).max(12);
                    let (bx, by) = (r.x + 12, y + (lh - b) / 2);
                    c.round_rect(bx, by, b, b, 4, if done { rgb(46, 150, 90) } else { rgb(120, 126, 138) });
                    if done {
                        c.line_thick(bx + b / 4, by + b / 2, bx + b * 2 / 5, by + b * 7 / 10, 2, rgb(255, 255, 255));
                        c.line_thick(bx + b * 2 / 5, by + b * 7 / 10, bx + b * 3 / 4, by + b * 3 / 10, 2, rgb(255, 255, 255));
                    } else {
                        c.round_rect(bx + 2, by + 2, b - 4, b - 4, 3, bg);
                    }
                }
                if done && tw > from {
                    c.fill_rect(r.x + 12 + from, y + lh / 2, tw - from, 1, ink);
                }
            }
            if focused && i == k {
                let x = r.x + 12 + self.x_of(*l, self.caret);
                c.fill_rect(x, y + 2, 2, lh - 4, rgb(46, 134, 222));
            }
        }
        // A scroll mark when there's more than fits.
        let vis = self.visible(r);
        if lines.len() > vis {
            let track = r.h - 16;
            let h = (track * vis as i32 / lines.len() as i32).max(24);
            let y = r.y + 8 + (track - h) * self.top as i32 / (lines.len() - vis).max(1) as i32;
            c.round_rect(r.x + r.w - 7, y, 4, h, 2, rgb(170, 175, 186));
        }
    }

    /// A click: the caret goes there.
    pub fn on_press(&mut self, x: i32, y: i32, r: Rect) -> bool {
        if !r.contains(x, y) {
            return false;
        }
        let lines = self.lines(r.w - 24);
        let row = ((y - r.y - 8).max(0) / self.line_h()) as usize + self.top;
        let l = lines[row.min(lines.len() - 1)];
        // A click on a checklist item's box ticks or unticks it.
        if self.check_at(l.start).is_some() && self.para_start(l.start) == l.start && x - r.x - 12 < self.width(&self.chars[l.start..l.start + 4]) {
            self.chars[l.start + 1] = if self.chars[l.start + 1] == ' ' { 'x' } else { ' ' };
            self.ticked = true;
            return true;
        }
        self.caret = self.index_at_x(l, x - r.x - 12);
        self.want_x = None;
        true
    }

    pub fn on_wheel(&mut self, delta: i8, r: Rect) -> bool {
        let lines = self.lines(r.w - 24).len();
        let vis = self.visible(r);
        let max_top = lines.saturating_sub(vis);
        let new = if delta > 0 { self.top.saturating_sub(3) } else { (self.top + 3).min(max_top) };
        let changed = new != self.top;
        self.top = new;
        changed
    }

    /// A key: true if the text or the caret changed. Esc is left to the caller (returns None).
    pub fn on_key(&mut self, sc: u8, r: Rect) -> Option<bool> {
        let Some(key) = self.keys.feed(sc) else { return Some(false) };
        let lines = self.lines(r.w - 24);
        let k = self.caret_line(&lines);
        let mut vertical = false;
        match key {
            Key::Esc => return None,
            Key::Char(ch) => self.insert(&[ch]),
            Key::Enter => {
                // In a checklist: the next item; on an empty item, the list ends.
                let s = self.para_start(self.caret);
                match self.check_at(s) {
                    Some(_) if self.caret >= s + 4 => {
                        let end = self.chars[s..].iter().position(|&c| c == '\n').map_or(self.chars.len(), |k| s + k);
                        if self.chars[s + 4..end].iter().all(|c| c.is_whitespace()) {
                            self.chars.drain(s..end);
                            self.caret = s;
                        } else {
                            self.insert(&['\n', '[', ' ', ']', ' ']);
                        }
                    }
                    _ => self.insert(&['\n']),
                }
            }
            Key::Tab => self.insert(&[' ', ' ', ' ', ' ']),
            Key::Backspace => {
                if self.caret > 0 {
                    self.caret -= 1;
                    self.chars.remove(self.caret);
                }
            }
            Key::Delete => {
                if self.caret < self.chars.len() {
                    self.chars.remove(self.caret);
                }
            }
            Key::Left => self.caret = self.caret.saturating_sub(1),
            Key::Right => self.caret = (self.caret + 1).min(self.chars.len()),
            Key::Home => self.caret = lines[k].start,
            Key::End => self.caret = if lines[k].end > lines[k].start && self.chars.get(lines[k].end - 1) == Some(&' ') && k + 1 < lines.len() && lines[k + 1].start == lines[k].end { lines[k].end - 1 } else { lines[k].end },
            Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
                vertical = true;
                let step = match key {
                    Key::PageUp | Key::PageDown => self.visible(r).saturating_sub(1).max(1),
                    _ => 1,
                };
                let target = match key {
                    Key::Up | Key::PageUp => k.saturating_sub(step),
                    _ => (k + step).min(lines.len() - 1),
                };
                let x = *self.want_x.get_or_insert(self.x_of(lines[k], self.caret));
                self.caret = self.index_at_x(lines[target], x);
            }
            Key::Ctrl('v') => {
                let p: Vec<char> = crate::keys::paste().chars().filter(|&c| c != '\r').collect();
                self.insert(&p);
            }
            Key::Ctrl('c') => crate::keys::copy(&self.text()),
            _ => return Some(false),
        }
        if !vertical {
            self.want_x = None;
        }
        self.follow(r);
        Some(true)
    }

    fn insert(&mut self, s: &[char]) {
        let room = self.max.saturating_sub(self.chars.len());
        for &ch in s.iter().take(room) {
            self.chars.insert(self.caret, ch);
            self.caret += 1;
        }
    }
}
