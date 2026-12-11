//! The 3D Viewer and the 3D Editor as a program of their own: one is started in each
//! window (`theos_app::arg()`: 0 the Viewer, 1 the Editor), their source moved here from the
//! kernel as it was. The Viewer's models are drawn by the graphics chip's render engine
//! through Theos where it can (`theos_app::render3d`), else on every core here; the Editor
//! gets every move and button as they are (`App::mouse`), as Blender works.

#![no_std]
#![no_main]

extern crate alloc;
#[macro_use]
extern crate theos_app;

pub use theos_app::{cpu, fs, gfx, image, interrupts, keys, library, math, smp, usb};

#[allow(dead_code)]
mod editor3d;
#[allow(dead_code, unused_imports)]
#[path = "../../../src/g3d/mod.rs"]
pub mod g3d;
#[allow(dead_code)]
mod viewer3d;

/// The kernel's name for a long name cut short.
pub mod photos {
    pub use crate::gfx::ellipsize;
}

/// How big the heap may get and how much is used (the ray traced pictures are as big as it
/// allows).
pub mod memory {
    pub fn heap_use() -> (usize, usize) {
        theos_app::heap_use()
    }
}

use editor3d::{Editor3d, FromViewer};
use gfx::{Canvas, Rect};
use interrupts::HZ;
use library::Storage;
use theos_app::abi::status;
use usb::Usb;
use viewer3d::Viewer3d;

enum Tool {
    Viewer(alloc::boxed::Box<Viewer3d>),
    Editor(alloc::boxed::Box<Editor3d>),
}

struct Window {
    tool: Tool,
    storage: Storage,
    usb: Usb,
    /// The state last told to Theos (`status_bits`).
    told: u64,
}

impl Window {
    fn new() -> Window {
        let (mut storage, mut usb) = (Storage::new(), Usb::new());
        let tool = match theos_app::arg() {
            0 => {
                let mut v = alloc::boxed::Box::new(Viewer3d::new());
                v.opened(&mut storage, &mut usb);
                Tool::Viewer(v)
            }
            _ => Tool::Editor(alloc::boxed::Box::new(Editor3d::new())),
        };
        let mut w = Window { tool, storage, usb, told: u64::MAX };
        w.tell();
        theos_app::frame_in(1);
        w
    }

    /// Theos told what it is now: kept awake while a ray traced picture gets finer; the
    /// Editor wanting every move and button, and every move while something follows the
    /// pointer.
    fn tell(&mut self) {
        let bits = match &self.tool {
            Tool::Viewer(v) => if v.refining() { status::AWAKE } else { 0 },
            Tool::Editor(e) => status::MOUSE | if e.captured() { status::CAPTURED } else { 0 } | if e.refining() { status::AWAKE } else { 0 },
        };
        if bits != self.told {
            self.told = bits;
            theos_app::status_bits(bits);
        }
    }
}

impl theos_app::App for Window {
    fn draw(&mut self, c: &mut Canvas, r: Rect) {
        match &mut self.tool {
            Tool::Viewer(v) => v.draw(c, r),
            Tool::Editor(e) => e.draw(c, r),
        }
    }

    fn press(&mut self, x: i32, y: i32, r: Rect, right: bool) -> bool {
        let Tool::Viewer(v) = &mut self.tool else { return false };
        if right {
            return false;
        }
        let redraw = v.on_press(x, y, r, &mut self.storage, &mut self.usb);
        // Its Edit button: the solid or the model goes to the 3D Editor.
        match v.take_edit() {
            Some(FromViewer::Solid(k)) => theos_app::open_in("3D Editor", 0, k as u32),
            Some(FromViewer::File(dir, file)) => theos_app::open_in("3D Editor", file.first_cluster, dir.first_cluster),
            None => {}
        }
        self.tell();
        redraw
    }

    fn drag(&mut self, x: i32, y: i32, r: Rect) -> bool {
        match &mut self.tool {
            Tool::Viewer(v) => v.on_drag(x, y, r),
            Tool::Editor(_) => false,
        }
    }

    fn release(&mut self, _x: i32, _y: i32, _r: Rect) -> bool {
        match &mut self.tool {
            Tool::Viewer(v) => v.on_release(),
            Tool::Editor(_) => false,
        }
    }

    fn mouse(&mut self, x: i32, y: i32, buttons: u8, prev: u8, r: Rect) -> bool {
        let Tool::Editor(e) = &mut self.tool else { return false };
        let redraw = e.on_mouse(x, y, buttons, prev, r, &mut self.storage, &mut self.usb);
        self.tell();
        redraw
    }

    fn wheel_at(&mut self, steps: i32, x: i32, y: i32, r: Rect) -> bool {
        // (Theos's steps are the other way round from the wheel's own clicks.)
        let wheel = (-steps).clamp(-127, 127) as i8;
        match &mut self.tool {
            Tool::Viewer(v) => v.on_wheel(wheel, x, r),
            Tool::Editor(e) => e.on_wheel(wheel, x, y, r),
        }
    }

    fn key(&mut self, sc: u8, _r: Rect) -> Option<bool> {
        let Tool::Editor(e) = &mut self.tool else { return None };
        let r = e.on_key(sc);
        self.tell();
        r
    }

    fn frame(&mut self, now: u64, _r: Rect) -> bool {
        let redraw = match &mut self.tool {
            Tool::Viewer(v) => v.tick(now, true),
            Tool::Editor(e) => e.tick(now),
        };
        self.tell();
        // Turning, refining or falling: every tick; else a look ten times a second (a
        // message to take down, the model to turn again).
        theos_app::frame_in(if redraw { 1 } else { HZ / 10 });
        redraw
    }

    fn changed(&mut self) -> bool {
        // (Storage or a drive came or went: the Viewer's models looked for again.)
        match &mut self.tool {
            Tool::Viewer(v) => {
                v.opened(&mut self.storage, &mut self.usb);
                true
            }
            Tool::Editor(_) => false,
        }
    }

    fn open(&mut self, what: theos_app::Open) -> bool {
        let Tool::Editor(e) = &mut self.tool else { return false };
        // The 3D Viewer's Edit: its solid, or its model in Theos storage.
        let from = match what {
            theos_app::Open::Item(k) => FromViewer::Solid(k),
            theos_app::Open::Library { dir, entry } => FromViewer::File(dir, entry),
            _ => return false,
        };
        e.take_from_viewer(from, &mut self.storage, &mut self.usb);
        true
    }

    fn closing(&mut self) {
        match &mut self.tool {
            Tool::Viewer(v) => v.closed(),
            Tool::Editor(e) => e.closed(),
        }
    }
}

theos_app::main!(Window::new);
