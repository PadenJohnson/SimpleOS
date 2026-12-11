//! Theos's games (Mines, Solitaire, FreeCell, Sudoku, Neon Grill, Starbase Breach) as a
//! program of its own: started for one game in each game's window (`theos_app::arg`), run
//! alongside Theos on a core of its own, with every core for its 3D pictures. `games/` is
//! the games as they were written inside the kernel; the 3D core (`g3d`) is the kernel's
//! own file, and the drawing, fonts and maths come from `theos-app`.

#![no_std]
#![no_main]

extern crate alloc;
#[macro_use]
extern crate theos_app;

pub use theos_app::{cpu, font, gfx, hda, image, interrupts, math, raster, smp};

#[allow(dead_code, unused_imports)]
#[path = "../../../src/g3d/mod.rs"]
pub mod g3d;
#[allow(dead_code)]
pub mod games;

use games::{Game, Play};
use gfx::{Canvas, Rect};

/// Where the best scores are kept (in Theos storage, as before the games ran separately).
const SCORES: &str = "Games.txt";

struct Window {
    play: Play,
}

impl Window {
    fn new() -> Window {
        let game = Game::from_index(theos_app::arg()).unwrap_or(Game::Mines);
        let mut play = Play::new(game);
        let text = theos_app::read_file(SCORES);
        play.load(text.as_deref().and_then(|b| core::str::from_utf8(b).ok()), now());
        // Frames from the start: timers, animations, physics.
        theos_app::frame_in(1);
        Window { play }
    }

    /// New best scores into the file (with the other games' as they are in it now).
    fn save(&mut self) {
        let latest = theos_app::read_file(SCORES);
        if let Some(text) = self.play.take_save(latest.as_deref().and_then(|b| core::str::from_utf8(b).ok())) {
            if !theos_app::write_file(SCORES, text.as_bytes()) {
                kprintln!("games: couldn't save the best scores");
            }
        }
    }
}

fn now() -> u64 {
    interrupts::TICKS.load(core::sync::atomic::Ordering::Relaxed)
}

impl theos_app::App for Window {
    fn draw(&mut self, c: &mut Canvas, r: Rect) {
        self.play.draw(c, r);
    }

    fn press(&mut self, x: i32, y: i32, r: Rect, right: bool) -> bool {
        let redraw = self.play.press(x, y, r, theos_app::event_ticks(), right);
        self.save();
        redraw
    }

    fn drag(&mut self, x: i32, y: i32, _r: Rect) -> bool {
        self.play.drag(x, y)
    }

    fn release(&mut self, _x: i32, _y: i32, r: Rect) -> bool {
        let redraw = self.play.release(r);
        self.save();
        redraw
    }

    fn key(&mut self, sc: u8, _r: Rect) -> Option<bool> {
        let k = self.play.key(sc, now());
        self.save();
        k
    }

    fn frame(&mut self, now: u64, _r: Rect) -> bool {
        let redraw = self.play.tick(now);
        self.save();
        // Every tick while something moves; ten times a second otherwise (a clock showing
        // seconds, the sound kept topped up).
        theos_app::frame_in(if redraw { 1 } else { 10 });
        redraw
    }

    fn focus(&mut self, front: bool) -> bool {
        self.play.focus(front);
        theos_app::frame_in(1);
        false
    }
}

theos_app::main!(Window::new);
