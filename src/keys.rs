//! Turning keyboard scancodes (set 1) into keys for the text editors: characters with Shift
//! and Caps Lock, editing keys, and Ctrl shortcuts. Plus the clipboard the editors share.
//!
//! What a key types comes from the keyboard layout chosen in Settings (`keymaps.rs`: 40 of
//! them): four characters a key, plain, with Shift, with AltGr (the right Alt) and with both.
//! An accent key that waits for its letter (a "dead key") is held until the next key and the
//! two put together. A second layout can be chosen too (Greek or Russian beside a Latin one,
//! say): Alt+Shift switches between the two. Ctrl shortcuts go by the key's Latin letter
//! whatever the layout types.

use alloc::string::String;
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use spin::Mutex;

use crate::keymaps::{Layout, COMPOSE, LAYOUTS, SCANCODES};

/// The layout chosen, the second one (`usize::MAX`: none), and which of them is in use.
static MAIN: AtomicUsize = AtomicUsize::new(0);
static SECOND: AtomicUsize = AtomicUsize::new(usize::MAX);
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// A scancode no keyboard sends, put before a key by the on-screen keyboard: that key types
/// what the US layout has there (the on-screen keys are labelled so), whatever is chosen.
pub const AS_LABELLED: u8 = 0xF1;

/// The layouts' names, in the order Settings keeps them by.
pub fn layout_names() -> impl Iterator<Item = &'static str> {
    LAYOUTS.iter().map(|l| l.name)
}

/// The layouts chosen in Settings.
pub fn set_layouts(main: usize, second: Option<usize>) {
    let main = if main < LAYOUTS.len() { main } else { 0 };
    let second = second.filter(|&s| s < LAYOUTS.len() && s != main);
    let on_second = SECOND.load(Relaxed) != usize::MAX && ACTIVE.load(Relaxed) == SECOND.load(Relaxed);
    MAIN.store(main, Relaxed);
    SECOND.store(second.unwrap_or(usize::MAX), Relaxed);
    ACTIVE.store(second.filter(|_| on_second).unwrap_or(main), Relaxed);
}

/// Alt+Shift: the other of the two layouts, where two are chosen. Its name.
pub fn switch_layout() -> Option<&'static str> {
    let (main, second) = (MAIN.load(Relaxed), SECOND.load(Relaxed));
    if second == usize::MAX {
        return None;
    }
    let now = if ACTIVE.load(Relaxed) == main { second } else { main };
    ACTIVE.store(now, Relaxed);
    Some(LAYOUTS[now].name)
}

fn active() -> &'static Layout {
    &LAYOUTS[ACTIVE.load(Relaxed).min(LAYOUTS.len() - 1)]
}

/// A key's four characters in `l` (None: not a key that types).
fn levels(l: &Layout, sc: u8) -> Option<[char; 4]> {
    SCANCODES.iter().position(|&s| s == sc).map(|i| l.keys[i])
}

/// Whether the right Alt is AltGr in the layout in use: it has characters there (the extra
/// key beside the left Shift doesn't count: US keyboards don't have it).
fn has_altgr() -> bool {
    active().keys[..SCANCODES.len() - 1].iter().any(|k| k[2] != '\0')
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Delete,
    Tab,
    Esc,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    /// Ctrl + a letter or digit (lower case), e.g. Ctrl('s').
    Ctrl(char),
    F(u8),
    /// The Menu (context menu) key.
    Menu,
}

#[derive(Default, Clone, Copy)]
pub struct Keys {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub caps: bool,
    /// The right Alt is held, where the layout gives it characters (then it isn't `alt`).
    pub altgr: bool,
    /// The last byte was 0xE0: this one is an "extended" key (the right Alt, the number
    /// pad's /).
    e0: bool,
    /// The next key types what the US layout has there (`AS_LABELLED` came before it).
    as_labelled: bool,
    /// An accent typed that waits for its letter ('\0': none).
    dead: char,
}

impl Keys {
    /// Feed one scancode; returns the key it makes (key releases and modifiers make none).
    pub fn feed(&mut self, sc: u8) -> Option<Key> {
        if sc == 0xE0 {
            self.e0 = true;
            return None;
        }
        if sc == AS_LABELLED {
            self.as_labelled = true;
            return None;
        }
        let ext = core::mem::take(&mut self.e0);
        match sc {
            0x2A | 0x36 => self.shift = true,
            0xAA | 0xB6 => self.shift = false,
            0x1D => self.ctrl = true,
            0x9D => self.ctrl = false,
            0x38 if ext && has_altgr() => self.altgr = true,
            0xB8 if ext && self.altgr => self.altgr = false,
            0x38 => self.alt = true,
            0xB8 => self.alt = false,
            0x3A => self.caps = !self.caps,
            _ => {}
        }
        if sc & 0x80 != 0 {
            return None;
        }
        let as_labelled = core::mem::take(&mut self.as_labelled);
        let key = match sc {
            0x1C => Key::Enter,
            0x0E => Key::Backspace,
            0x53 => Key::Delete,
            0x0F => Key::Tab,
            0x01 => Key::Esc,
            0x4B => Key::Left,
            0x4D => Key::Right,
            0x48 => Key::Up,
            0x50 => Key::Down,
            0x47 => Key::Home,
            0x4F => Key::End,
            0x49 => Key::PageUp,
            0x51 => Key::PageDown,
            0x3B..=0x44 => Key::F(sc - 0x3A),
            0x57 => Key::F(11),
            0x58 => Key::F(12),
            0x5D => Key::Menu, // after the E0 prefix
            0x39 if !self.ctrl => return self.compose(' ').map(Key::Char),
            0x37 => Key::Char('*'),
            0x4A => Key::Char('-'),
            0x4E => Key::Char('+'),
            // (The number pad's own, wherever the layout has its slash.)
            0x35 if ext => Key::Char('/'),
            _ => {
                let us = levels(&LAYOUTS[0], sc)?;
                let lv = if as_labelled { us } else { levels(active(), sc)? };
                if self.ctrl && !self.altgr {
                    // Shortcuts go by the key's Latin letter (Ctrl+C on a Russian or Greek
                    // layout is the key that says C).
                    self.dead = '\0';
                    return Some(Key::Ctrl(if lv[0].is_ascii() && lv[0] != '\0' { lv[0] } else { us[0] }));
                }
                // Caps Lock is for letters: a key with a letter and its capital.
                let upper = if lv[0].is_alphabetic() && lv[1].is_alphabetic() { self.shift != self.caps } else { self.shift };
                let ch = lv[(self.altgr && !as_labelled) as usize * 2 + upper as usize];
                if ch == '\0' {
                    return None;
                }
                return self.compose(ch).map(Key::Char);
            }
        };
        self.dead = '\0';
        Some(key)
    }

    /// The state as one number, for an app that runs separately and keeps it between keys
    /// (the bits are `appabi::key`'s: Shift 1, Ctrl 2, Alt 4, Caps Lock 8, AltGr 16, the
    /// 0xE0 prefix 32, "as labelled" 64, an accent that waits from bit 8 up).
    pub fn bits(&self) -> u64 {
        self.shift as u64 | (self.ctrl as u64) << 1 | (self.alt as u64) << 2 | (self.caps as u64) << 3 | (self.altgr as u64) << 4 | (self.e0 as u64) << 5 | (self.as_labelled as u64) << 6 | (self.dead as u64) << 8
    }

    /// The state from `bits`' number (anything that isn't one makes a plain state).
    pub fn from_bits(v: u64) -> Keys {
        let bit = |n: u32| v >> n & 1 != 0;
        let dead = char::from_u32((v >> 8) as u32).filter(|c| ('\u{300}'..'\u{370}').contains(c)).unwrap_or('\0');
        Keys { shift: bit(0), ctrl: bit(1), alt: bit(2), caps: bit(3), altgr: bit(4), e0: bit(5), as_labelled: bit(6), dead }
    }

    /// `ch` as typed: an accent that waits is kept for the next key; a letter after one is
    /// the two together (the letter alone where Unicode has no such letter; the accent
    /// itself with a space, or typed twice).
    fn compose(&mut self, ch: char) -> Option<char> {
        let together = |accent: char, letter: char| COMPOSE.binary_search_by(|e| (e.0, e.1).cmp(&(accent, letter))).ok().map(|i| COMPOSE[i].2);
        let waiting = core::mem::replace(&mut self.dead, '\0');
        if ('\u{300}'..'\u{370}').contains(&ch) {
            if waiting == ch {
                return together(ch, ' ');
            }
            self.dead = ch;
            return None;
        }
        if waiting == '\0' {
            return Some(ch);
        }
        Some(together(waiting, ch).unwrap_or(ch))
    }
}

/// Text copied in any editor.
pub static CLIPBOARD: Mutex<String> = Mutex::new(String::new());

pub fn copy(s: &str) {
    *CLIPBOARD.lock() = String::from(s);
}

pub fn paste() -> String {
    CLIPBOARD.lock().clone()
}
