//! The Calculator as a program of its own. `calculator.rs` is the app as it was written
//! for inside the kernel, unchanged: the names it draws and measures with (`crate::gfx`,
//! `crate::font`, `crate::keys`) come from `solon-app` here, where they turn into calls
//! into Solon; the outline filler it draws its two signs with is the kernel's own file.

#![no_std]
#![no_main]

extern crate alloc;

use solon_app::gfx::{Canvas, Rect};
use solon_app::{font, gfx, keys};

mod calculator;
#[allow(dead_code)]
#[path = "../../../src/raster.rs"]
mod raster;

struct Calculator(calculator::Calculator);

impl solon_app::App for Calculator {
    fn draw(&mut self, c: &mut Canvas, r: Rect) {
        self.0.draw(c, r)
    }
    fn press(&mut self, x: i32, y: i32, r: Rect) -> bool {
        self.0.on_press(x, y, r)
    }
    fn release(&mut self) -> bool {
        self.0.on_release()
    }
    fn key(&mut self, sc: u8) -> Option<bool> {
        self.0.on_key(sc)
    }
}

solon_app::main!(Calculator(calculator::Calculator::new()));
