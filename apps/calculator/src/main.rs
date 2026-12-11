//! The Calculator as a program of its own. `calculator.rs` is the app as it was written
//! for inside the kernel, unchanged: the names it draws, measures and reads keys with
//! (`crate::gfx`, `crate::font`, `crate::raster`, `crate::keys`) are Solon's own drawing
//! code built into it by `solon-app`, and the keys turned into characters by Solon.

#![no_std]
#![no_main]

extern crate alloc;

pub use solon_app::{font, gfx, keys, raster};

mod calculator;

use gfx::{Canvas, Rect};

struct Calculator(calculator::Calculator);

impl solon_app::App for Calculator {
    /// (Drawn only through its canvas: sharp at every text size.)
    fn native(&self) -> bool {
        true
    }

    fn draw(&mut self, c: &mut Canvas, r: Rect) {
        self.0.draw(c, r)
    }
    fn press(&mut self, x: i32, y: i32, r: Rect, right: bool) -> bool {
        !right && self.0.on_press(x, y, r)
    }
    fn release(&mut self, _x: i32, _y: i32, _r: Rect) -> bool {
        self.0.on_release()
    }
    fn key(&mut self, sc: u8, _r: Rect) -> Option<bool> {
        // (Every key goes in, so Shift and the rest are known; a key coming up isn't one the
        // desktop wants passed on.)
        let k = self.0.on_key(sc);
        if k.is_none() && (sc & 0x80 != 0 || sc == 0xE0) {
            return Some(false);
        }
        k
    }
}

solon_app::main!(|| Calculator(calculator::Calculator::new()));
