//! The Recording Studio as a program of its own: the only program Solon lets see the
//! screen, hear the computer and the microphones, see the camera and save recordings (the
//! rights in its `Program`). `studio.rs` and `studiorec.rs` are the studio as it was written
//! inside the kernel, with the screen, the sound, the camera and saving reached through
//! Solon's calls (`solon_app::{screen, hda, camera, save}`); its pictures are made and coded
//! in its own turns, which the engine runs on a core of their own, every core sharing the
//! coding.

#![no_std]
#![no_main]

extern crate alloc;
#[macro_use]
extern crate solon_app;

pub use solon_app::{camera, cpu, font, gfx, hda, image, interrupts, keys, math, raster, rtc, save, smp};

#[allow(dead_code)]
mod spell;
#[allow(dead_code)]
mod studio;
#[allow(dead_code)]
mod studiorec;
#[allow(dead_code)]
#[path = "../../../src/textfield.rs"]
mod textfield;
#[allow(dead_code, unused_imports)]
#[path = "../../../src/video/mod.rs"]
mod video;

/// Cutting text to a width (where the kernel's code looks for it).
pub mod photos {
    pub use crate::gfx::{ellipsize, ellipsize_left};
}

/// The pointer's picture as the screen shows it (for drawing it into recordings).
pub mod cursor {
    pub fn recording_arrow(z: usize) -> (alloc::vec::Vec<u32>, usize, usize, usize) {
        solon_app::screen::pointer_picture(z)
    }
}

/// The windows on the screen, as the studio names them: by the app's place in Solon's list,
/// with the names Solon gave last.
pub mod desktop {
    use alloc::string::String;
    use alloc::vec::Vec;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub struct App(pub u16);

    pub static NAMES: spin::Mutex<Vec<(u16, String)>> = spin::Mutex::new(Vec::new());

    impl App {
        /// (Its own window: Solon leaves it out of the list.)
        #[allow(non_upper_case_globals)]
        pub const Studio: App = App(u16::MAX);

        pub fn name(self) -> String {
            NAMES.lock().iter().find(|n| n.0 == self.0).map_or_else(|| String::from("a window"), |n| n.1.clone())
        }
    }
}

use desktop::App;
use gfx::{Canvas, Rect};
use math::diff::TileMap;

struct Window {
    s: studio::Studio,
    /// The desktop's main screen as last taken, the pointer on it, the windows.
    screen: Canvas,
    pointer: Option<(i32, i32)>,
    windows: alloc::vec::Vec<(App, Rect)>,
    /// Its own window is showing.
    visible: bool,
}

impl Window {
    fn new() -> Window {
        let mut s = studio::Studio::new();
        s.opened();
        solon_app::screen::want(true);
        solon_app::frame_in(1);
        Window { s, screen: Canvas::new(1, 1), pointer: None, windows: alloc::vec::Vec::new(), visible: true }
    }

    /// What changed of the screen since last time, into `screen`: the map of it.
    fn pull(&mut self) -> TileMap {
        let (mut w, mut h) = (self.screen.w, self.screen.h);
        let mut rects = solon_app::screen::take(&mut self.screen.px, &mut w, &mut h);
        if (w, h) != (self.screen.w, self.screen.h) && w > 0 && h > 0 {
            // (The screen's size: all of it again, into a picture that size.)
            self.screen = Canvas::new(w, h);
            solon_app::screen::want(true);
            rects = solon_app::screen::take(&mut self.screen.px, &mut w, &mut h);
        }
        let mut map = TileMap::new(self.screen.w, self.screen.h);
        for (x, y, rw, rh) in rects {
            map.mark(x as i64, y as i64, rw as i64, rh as i64);
        }
        map
    }

    /// The screen's news handed to the studio, which sends its engine a picture when one is
    /// due; then the engine's turn.
    fn capture(&mut self) {
        let map = self.pull();
        let main = Rect::new(0, 0, self.screen.w as i32, self.screen.h as i32);
        self.s.capture(&self.screen, main, self.pointer, &map, &self.windows, self.visible, cpu::now_us());
    }

    fn status(&self) {
        solon_app::status(self.s.busy(), self.s.recording());
    }
}

impl solon_app::App for Window {
    fn draw(&mut self, c: &mut Canvas, r: Rect) {
        self.s.draw(c, r);
    }

    fn press(&mut self, x: i32, y: i32, r: Rect, right: bool) -> bool {
        let redraw = !right && matches!(self.s.on_press(x, y, r), studio::StudioAction::Redraw);
        self.status();
        redraw
    }

    fn drag(&mut self, x: i32, y: i32, r: Rect) -> bool {
        self.s.on_drag(x, y, r)
    }

    fn release(&mut self, _x: i32, _y: i32, _r: Rect) -> bool {
        self.s.on_release()
    }

    fn key(&mut self, sc: u8, _r: Rect) -> Option<bool> {
        let k = self.s.on_key(sc).map(|a| matches!(a, studio::StudioAction::Redraw));
        self.status();
        if k.is_none() && (sc & 0x80 != 0 || sc == 0xE0) {
            return Some(false);
        }
        k
    }

    fn frame(&mut self, now: u64, _r: Rect) -> bool {
        self.capture();
        let redraw = self.s.tick(now);
        self.status();
        // Every tick while it's showing or at work; ten a second otherwise.
        solon_app::frame_in(if self.visible || self.s.busy() { 1 } else { 10 });
        redraw && self.visible
    }

    fn screen(&mut self, pointer: Option<(i32, i32)>, visible: bool) -> bool {
        self.pointer = pointer;
        let shown = core::mem::replace(&mut self.visible, visible);
        let list = solon_app::screen::windows();
        *desktop::NAMES.lock() = list.iter().map(|w| (w.0, w.1.clone())).collect();
        self.windows = list.iter().map(|w| (App(w.0), Rect::new(w.2, w.3, w.4, w.5))).collect();
        self.capture();
        self.status();
        visible && !shown
    }

    fn click(&mut self, x: i32, y: i32) -> bool {
        self.s.clicked(x, y);
        false
    }

    fn hotkey(&mut self, k: i32) -> bool {
        match k {
            1 => self.s.toggle_record(),
            _ => self.s.toggle_pause(),
        }
        self.status();
        solon_app::frame_in(1);
        true
    }
}

solon_app::main!(Window::new);
