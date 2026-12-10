//! Solon's everyday tools as a program of their own, started for one of them in each
//! window (`solon_app::arg`): Experiments, the Guide, Mail, the Camera and the Voice
//! Recorder. Each is its source as it was written inside the kernel (`lab.rs`, `guide.rs`
//! and the icons from `src/`, the rest moved here), with what the desktop used to do for it
//! (keeping a photo, saving a recording, pointing at something for the Guide) done here
//! through Solon's calls.

#![no_std]
#![no_main]

extern crate alloc;
#[macro_use]
extern crate solon_app;

pub use solon_app::{cpu, font, fs, gfx, hda, image, interrupts, keys, library, math, raster, rtc, smp, usb};

#[allow(dead_code)]
mod camera;
#[allow(dead_code)]
mod edit;
#[allow(dead_code, unused_imports)]
#[path = "../../../src/g3d/mod.rs"]
pub mod g3d;
#[allow(dead_code)]
#[path = "../../../src/guide.rs"]
mod guide;
#[allow(dead_code)]
#[path = "../../../src/html.rs"]
mod html;
#[allow(dead_code)]
#[path = "../../../src/icons.rs"]
mod icons;
#[allow(dead_code)]
#[path = "../../../src/lab.rs"]
mod lab;
#[allow(dead_code)]
mod mail;
#[allow(dead_code)]
mod mailui;
#[allow(dead_code)]
mod recorder;
#[allow(dead_code)]
#[path = "../../../src/retouch.rs"]
mod retouch;
#[allow(dead_code, unused_imports)]
#[path = "../../../src/sim/mod.rs"]
pub mod sim;
#[allow(dead_code, unused_imports)]
#[path = "../../../src/video/mod.rs"]
mod video;

/// Names the kernel's code looks for.
pub mod desktop {
    pub use solon_app::apps::App;
}
pub mod photos {
    pub use solon_app::gfx::{ellipsize, ellipsize_left};
    pub use solon_app::media::Source;
}
pub mod movie {
    pub use solon_app::media::Io;
}
pub mod movieui {
    pub use solon_app::media::LibIo;
}
pub mod docshell {
    pub use solon_app::text::wrap_lines;
}

use gfx::{Canvas, Rect};
use library::Storage;
use usb::Usb;

enum Tool {
    Lab(alloc::boxed::Box<lab::Lab>),
    Guide(guide::GuideApp),
    Mail(mailui::MailApp),
    Camera(camera::Camera),
    Recorder(recorder::Recorder),
}

struct Window {
    tool: Tool,
    storage: Storage,
    usb: Usb,
}

fn now() -> u64 {
    interrupts::TICKS.load(core::sync::atomic::Ordering::Relaxed)
}

impl Window {
    fn new() -> Window {
        let mut storage = Storage::new();
        let mut usb = Usb::new();
        let tool = match solon_app::arg() {
            0 => {
                let mut l = alloc::boxed::Box::new(lab::Lab::new());
                l.opened(now());
                solon_app::frame_in(1);
                Tool::Lab(l)
            }
            1 => {
                let mut g = guide::GuideApp::new();
                g.opened();
                Tool::Guide(g)
            }
            2 => {
                let mut m = mailui::MailApp::new();
                m.opened(&mut storage, &mut usb);
                Tool::Mail(m)
            }
            3 => {
                let mut c = camera::Camera::new();
                c.opened();
                solon_app::frame_in(1);
                Tool::Camera(c)
            }
            _ => {
                let mut r = recorder::Recorder::new();
                r.opened();
                solon_app::frame_in(1);
                Tool::Recorder(r)
            }
        };
        Window { tool, storage, usb }
    }

    /// What the Guide asks for: read aloud, or something on the desktop pointed at.
    fn guide(&mut self, a: guide::GuideAction) -> bool {
        use guide::{GuideAction, Target};
        match a {
            GuideAction::None => false,
            GuideAction::Redraw => true,
            GuideAction::Speak(t) => {
                solon_app::speak::say(solon_app::speak::SAMPLE, &t);
                true
            }
            GuideAction::Show(t) => {
                match t {
                    Target::App(app) => solon_app::hint(1, app as u64),
                    Target::Gather => solon_app::hint(2, 0),
                    Target::Power => solon_app::hint(3, 0),
                }
                true
            }
        }
    }

    /// The Camera's: a photo kept in Photos > Camera.
    fn camera(&mut self, a: camera::CameraAction) -> bool {
        let Tool::Camera(c) = &mut self.tool else { return false };
        match a {
            camera::CameraAction::None => false,
            camera::CameraAction::Redraw => true,
            camera::CameraAction::Save(name, jpeg) => {
                let kept = solon_app::save_photo("Camera", &name, &jpeg);
                c.saved(if kept { Ok(name) } else { Err(alloc::string::String::from("there's no Solon storage, or no room on it")) }, now());
                true
            }
        }
    }

    /// The Voice Recorder's: a recording kept in Music > Recordings.
    fn recorder(&mut self, a: recorder::RecorderAction) -> bool {
        let Tool::Recorder(rec) = &mut self.tool else { return false };
        match a {
            recorder::RecorderAction::None => false,
            recorder::RecorderAction::Redraw => true,
            recorder::RecorderAction::Save(name, data) => {
                self.storage.refresh();
                if self.storage.library.is_none() {
                    rec.saved(Err(alloc::string::String::from("there's no Solon storage (set it up in Disks)")), now());
                    return true;
                }
                let (storage, usb) = (&mut self.storage, &mut self.usb);
                let r = (|| {
                    let root = storage.root(usb)?;
                    let music = match storage.list(usb, &root)?.into_iter().find(|e| e.is_dir && e.name.eq_ignore_ascii_case("Music")) {
                        Some(e) => e,
                        None => storage.mkdir_in(usb, &root, "Music")?,
                    };
                    let dir = match storage.list(usb, &music)?.into_iter().find(|e| e.is_dir && e.name == "Recordings") {
                        Some(e) => e,
                        None => storage.mkdir_in(usb, &music, "Recordings")?,
                    };
                    let names = storage.names_in(usb, &dir)?;
                    let name = library::unique_name(&names, &name, data.len() as u64).unwrap_or_else(|| name.replace(".flac", " (2).flac"));
                    storage.save_file(usb, &dir, None, &name, &data)?;
                    Ok::<alloc::string::String, fs::FsError>(name)
                })();
                if let Ok(n) = &r {
                    kprintln!("recorder: kept Music/Recordings/{} ({} KB)", n, data.len() / 1024);
                }
                rec.saved(r.map_err(|e| alloc::string::String::from(e.message())), now());
                true
            }
        }
    }
}

impl solon_app::App for Window {
    fn draw(&mut self, c: &mut Canvas, r: Rect) {
        match &mut self.tool {
            Tool::Lab(l) => l.draw(c, r),
            Tool::Guide(g) => g.draw(c, r),
            Tool::Mail(m) => m.draw(c, r),
            Tool::Camera(cam) => cam.draw(c, r),
            Tool::Recorder(rec) => rec.draw(c, r),
        }
    }

    fn press(&mut self, x: i32, y: i32, r: Rect, right: bool) -> bool {
        if right {
            return false;
        }
        match &mut self.tool {
            Tool::Lab(l) => l.on_press(x, y, r, now()),
            Tool::Guide(g) => {
                let a = g.on_press(x, y, r);
                self.guide(a)
            }
            Tool::Mail(m) => matches!(m.on_press(x, y, r, &mut self.storage, &mut self.usb), mailui::MailAction::Redraw),
            Tool::Camera(cam) => {
                let a = cam.on_press(x, y, r, now());
                self.camera(a)
            }
            Tool::Recorder(rec) => {
                let a = rec.on_press(x, y, r, now());
                self.recorder(a)
            }
        }
    }

    fn drag(&mut self, x: i32, y: i32, r: Rect) -> bool {
        match &mut self.tool {
            Tool::Lab(l) => l.on_drag(x, y, r, now()),
            _ => false,
        }
    }

    fn release(&mut self, _x: i32, _y: i32, _r: Rect) -> bool {
        match &mut self.tool {
            Tool::Lab(l) => l.on_release(),
            _ => false,
        }
    }

    fn key(&mut self, sc: u8, _r: Rect) -> Option<bool> {
        let k = match &mut self.tool {
            Tool::Lab(_) => None,
            Tool::Guide(g) => {
                let a = g.on_key(sc);
                Some(self.guide(a))
            }
            Tool::Mail(m) => m.on_key(sc, &mut self.storage, &mut self.usb).map(|a| matches!(a, mailui::MailAction::Redraw)),
            Tool::Camera(cam) => {
                let a = cam.on_key(sc, now());
                a.map(|a| self.camera(a))
            }
            Tool::Recorder(rec) => {
                let a = rec.on_key(sc, now());
                a.map(|a| self.recorder(a))
            }
        };
        // (A key coming up isn't one the desktop wants passed on.)
        if k.is_none() && (sc & 0x80 != 0 || sc == 0xE0) {
            return Some(false);
        }
        k
    }

    fn wheel(&mut self, steps: i32, r: Rect) -> bool {
        match &mut self.tool {
            Tool::Mail(m) => m.on_wheel((-steps).clamp(-127, 127) as i8, r),
            _ => false,
        }
    }

    fn frame(&mut self, now: u64, _r: Rect) -> bool {
        let redraw = match &mut self.tool {
            Tool::Lab(l) => l.tick(now, true),
            Tool::Camera(cam) => match cam.tick(now) {
                Some(a) => self.camera(a),
                None => false,
            },
            Tool::Recorder(rec) => rec.tick(now),
            _ => return false,
        };
        solon_app::frame_in(1);
        redraw
    }

    fn scroll_info(&self, r: Rect) -> Option<(Rect, i32, i32)> {
        match &self.tool {
            Tool::Mail(m) => m.scroll_info(r),
            _ => None,
        }
    }

    fn set_scroll(&mut self, v: i32) {
        if let Tool::Mail(m) = &mut self.tool {
            m.set_scroll(v);
        }
    }
}

solon_app::main!(Window::new);
