//! The text box's spelling, left out here: a recording's titles aren't checked (the
//! dictionary stays in Theos). The names are the kernel's `spell.rs`'s.

use alloc::vec::Vec;

use crate::gfx::{Canvas, Rect};

pub fn enabled() -> bool {
    false
}

pub fn misspelled(_text: &[char], _caret: Option<usize>) -> Vec<(usize, usize)> {
    Vec::new()
}

pub fn squiggle(_c: &mut Canvas, _x: i32, _y: i32, _w: i32) {}

/// (Never made: there are no suggestions.)
pub enum Choice {}

pub enum Pick {
    Open,
    Close,
    Chosen(Choice),
    Pass,
}

#[derive(Clone)]
pub struct Popup {
    pub x: i32,
    pub y: i32,
}

impl Popup {
    pub fn new(_word: &str, x: i32, y: i32) -> Popup {
        Popup { x, y }
    }
    pub fn rect(&self, bounds: Rect) -> Rect {
        bounds
    }
    pub fn draw(&self, _c: &mut Canvas, _bounds: Rect) {}
    pub fn press(&self, _x: i32, _y: i32, _bounds: Rect) -> Pick {
        Pick::Close
    }
    pub fn key(&mut self, _k: &crate::keys::Key) -> Pick {
        Pick::Close
    }
}

pub fn apply(_text: &mut Vec<char>, _range: (usize, usize), choice: &Choice) -> usize {
    match *choice {}
}
