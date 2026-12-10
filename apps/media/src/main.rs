//! Solon's music and media editing apps as a program of their own, started for one of them in
//! each window (`solon_app::arg`): Music, the Sound Editor and the Video Editor. Each is its
//! source as it was written inside the kernel (moved here; the media files' helpers in
//! `src/movie.rs` the kernel shares), with what the desktop did for it done through Solon's
//! calls: playing as Music, Videos' and the editors' own players, keeping the computer awake
//! while something plays, the media keys, a song sent to the Sound Editor, saving videos and
//! recordings, the playlists kept for each person.

#![no_std]
#![no_main]

extern crate alloc;
#[macro_use]
extern crate solon_app;

pub use solon_app::{apps, clicks, cpu, font, fs, gfx, hda, image, imgfmt, interrupts, keys, library, math, media, raster, rtc, smp, speak, usb, video};

#[allow(dead_code)]
mod cdcopy;
#[allow(dead_code)]
#[path = "../../../src/guide.rs"]
mod guide;
#[allow(dead_code)]
#[path = "../../../src/icons.rs"]
mod icons;
#[allow(dead_code, unused_imports)]
#[path = "../../../src/movie.rs"]
mod movie;
#[allow(dead_code)]
mod movieui;
#[allow(dead_code)]
mod music;
#[allow(dead_code)]
mod soundedit;
#[allow(dead_code)]
#[path = "../../../src/spell.rs"]
mod spell;
#[allow(dead_code)]
#[path = "../../../src/textfield.rs"]
mod textfield;

/// Names the kernel's code looks for.
pub mod desktop {
    pub use solon_app::apps::App;

    /// The app with this name (as the Applications menu names it).
    pub fn app_named(name: &str) -> Option<App> {
        solon_app::apps::ALL.iter().copied().find(|a| a.name().eq_ignore_ascii_case(name))
    }
}
pub mod photos {
    pub use solon_app::gfx::{ellipsize, ellipsize_left};
    pub use solon_app::mediaio::Source;
}
pub mod disk {
    pub use solon_app::text::human;
}
pub mod settings {
    pub use solon_app::text::when_text;
}
pub mod import {
    pub fn is_photo(name: &str) -> bool {
        crate::image::is_photo_name(name)
    }
}
pub mod display {
    //! The drive Solon started from: the songs that come on the stick.
    use alloc::string::String;
    use alloc::vec::Vec;

    pub fn boot_folder(_storage: &mut crate::library::Storage, _usb: &mut crate::usb::Usb, folder: &str) -> Result<Vec<crate::fs::DirEntry>, String> {
        crate::library::boot_folder(folder)
    }

    pub fn boot_read_part(_storage: &mut crate::library::Storage, _usb: &mut crate::usb::Usb, file: &crate::fs::DirEntry, offset: u64, len: usize) -> Option<Vec<u8>> {
        crate::library::boot_read_part(file, offset, len)
    }
}
pub mod hid {
    /// The keyboard's media keys Music answers to (the desktop passes them on).
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Media {
        PlayPause,
        Next,
        Previous,
        Stop,
    }
}

use gfx::{Canvas, Rect};
use library::Storage;
use photos::Source;
use usb::Usb;

enum Tool {
    Music(alloc::boxed::Box<music::MusicApp>),
    Sound(alloc::boxed::Box<soundedit::SoundEditor>),
    Movie(alloc::boxed::Box<movieui::MovieApp>),
}

struct Window {
    tool: Tool,
    storage: Storage,
    usb: Usb,
    /// What was last said: busy (closing only hides it), playing (keep the computer awake),
    /// and what was last said to be playing (for the "carry on" cards).
    said: (bool, bool),
    playing: Option<(alloc::string::String, u64)>,
}

impl Window {
    fn new() -> Window {
        let mut storage = Storage::new();
        let mut usb = Usb::new();
        let settings = solon_app::settings_text();
        solon_app::clicks_from_settings(&settings);
        solon_app::text::set_clock24(solon_app::setting(&settings, "clock24").as_deref() == Some("1"));
        let tool = match solon_app::arg() {
            0 => {
                let mut m = alloc::boxed::Box::new(music::MusicApp::new());
                m.opened(&mut storage, &mut usb);
                Tool::Music(m)
            }
            1 => {
                let mut s = alloc::boxed::Box::new(soundedit::SoundEditor::new());
                let a = s.opened();
                let mut w = Window { tool: Tool::Sound(s), storage, usb, said: (false, false), playing: None };
                w.sound(a);
                solon_app::frame_in(1);
                return w;
            }
            _ => {
                let mut m = alloc::boxed::Box::new(movieui::MovieApp::new());
                m.opened(&mut storage, &mut usb);
                Tool::Movie(m)
            }
        };
        solon_app::frame_in(1);
        Window { tool, storage, usb, said: (false, false), playing: None }
    }

    /// What Music asked for: a song opened in the Sound Editor.
    fn music(&mut self, a: music::MusicAction) -> bool {
        match a {
            music::MusicAction::None => false,
            music::MusicAction::Redraw => true,
            music::MusicAction::Edit(src, _name) => {
                let (file, dir) = match &src {
                    Source::Library { dir, entry } => (entry.first_cluster, dir.first_cluster),
                    Source::Usb { entry, .. } | Source::Boot { entry } => (entry.first_cluster, 0),
                    Source::Memory(_) => return false,
                };
                solon_app::open_in("Sound Editor", file, dir);
                true
            }
        }
    }

    /// What the Sound Editor asked for: the songs to choose from (Music's list, made here).
    fn sound(&mut self, a: soundedit::EditAction) -> bool {
        match a {
            soundedit::EditAction::None => false,
            soundedit::EditAction::Redraw => true,
            soundedit::EditAction::WantSongs => {
                let mut m = music::MusicApp::new();
                m.opened(&mut self.storage, &mut self.usb);
                if let Tool::Sound(s) = &mut self.tool {
                    s.choose_from(m.song_list());
                }
                true
            }
        }
    }

    fn movie(&mut self, a: movieui::MovieAction) -> bool {
        match a {
            movieui::MovieAction::None => false,
            movieui::MovieAction::Redraw => true,
            movieui::MovieAction::Toast(m) => {
                solon_app::notice(&m, 5);
                true
            }
        }
    }

    /// After anything: busy (the Video Editor making a video), playing (no screensaver or
    /// sleep meanwhile), and what Music is playing, for the "carry on" cards.
    fn after(&mut self) {
        let (busy, awake) = match &self.tool {
            // (Closing Music stops it, as it always has; minimized it plays on.)
            Tool::Music(m) => (false, m.is_playing()),
            Tool::Sound(_) => (false, hda::busy_for(hda::SOUND_EDITOR)),
            Tool::Movie(m) => (m.exporting(), m.playing() || m.exporting()),
        };
        if (busy, awake) != self.said {
            self.said = (busy, awake);
            solon_app::status_all(busy, false, awake);
        }
        if let Tool::Music(m) = &self.tool {
            let now = m.now_playing();
            if now.as_ref().map(|(n, s, _)| (n.clone(), *s)) != self.playing {
                if let Some((name, size, title)) = &now {
                    solon_app::recent(name, *size, title);
                }
                self.playing = now.map(|(n, s, _)| (n, s));
            }
        }
    }
}

impl solon_app::App for Window {
    fn draw(&mut self, c: &mut Canvas, r: Rect) {
        match &mut self.tool {
            Tool::Music(m) => m.draw(c, r),
            Tool::Sound(s) => s.draw(c, r),
            Tool::Movie(m) => m.draw(c, r),
        }
    }

    fn press(&mut self, x: i32, y: i32, r: Rect, right: bool) -> bool {
        let (storage, usb) = (&mut self.storage, &mut self.usb);
        let t = solon_app::event_ticks();
        let redraw = match &mut self.tool {
            Tool::Music(m) if right => m.on_right_press(x, y, r),
            _ if right => false,
            Tool::Music(m) => {
                let a = m.on_press(x, y, r, t, storage, usb);
                self.music(a)
            }
            Tool::Sound(s) => {
                let a = s.on_press(x, y, r, t, storage, usb);
                self.sound(a)
            }
            Tool::Movie(m) => {
                let a = m.on_press(x, y, r, t, storage, usb);
                self.movie(a)
            }
        };
        self.after();
        redraw
    }

    fn drag(&mut self, x: i32, y: i32, r: Rect) -> bool {
        match &mut self.tool {
            Tool::Music(m) => m.on_drag(x, y, r),
            Tool::Sound(s) => s.on_drag(x, y, r),
            Tool::Movie(m) => m.on_drag(x, y, r),
        }
    }

    fn release(&mut self, _x: i32, _y: i32, _r: Rect) -> bool {
        let redraw = match &mut self.tool {
            Tool::Music(m) => m.on_release(&mut self.storage, &mut self.usb),
            Tool::Sound(s) => s.on_release(),
            Tool::Movie(m) => m.on_release(),
        };
        self.after();
        redraw
    }

    fn key(&mut self, sc: u8, _r: Rect) -> Option<bool> {
        let (storage, usb) = (&mut self.storage, &mut self.usb);
        let k = match &mut self.tool {
            Tool::Music(m) => Some(m.on_key(sc, storage, usb)),
            Tool::Sound(s) => {
                let a = s.on_key(sc, storage, usb);
                Some(self.sound(a))
            }
            Tool::Movie(m) => m.on_key(sc).map(|a| self.movie(a)),
        };
        self.after();
        k
    }

    fn wheel_at(&mut self, steps: i32, x: i32, y: i32, r: Rect) -> bool {
        let delta = (-steps).clamp(-127, 127) as i8;
        match &mut self.tool {
            Tool::Music(m) => m.on_wheel(delta, r),
            Tool::Sound(s) => s.on_wheel(delta, x, r),
            Tool::Movie(m) => m.on_wheel(delta, x, y, r),
        }
    }

    fn frame(&mut self, now: u64, _r: Rect) -> bool {
        let (storage, usb) = (&mut self.storage, &mut self.usb);
        let redraw = match &mut self.tool {
            Tool::Music(m) => {
                let a = m.tick(now, storage, usb, true);
                self.music(a)
            }
            Tool::Sound(s) => {
                let a = s.tick(now, storage, usb, true);
                self.sound(a)
            }
            Tool::Movie(m) => {
                let a = m.tick(now, storage, usb, true);
                self.movie(a)
            }
        };
        self.after();
        solon_app::frame_in(1);
        redraw
    }

    fn scroll_info(&self, r: Rect) -> Option<(Rect, i32, i32)> {
        match &self.tool {
            Tool::Music(m) => m.scroll_info(r),
            Tool::Sound(s) => s.scroll_info(r),
            Tool::Movie(_) => None,
        }
    }

    fn set_scroll(&mut self, v: i32) {
        match &mut self.tool {
            Tool::Music(m) => m.set_scroll(v),
            Tool::Sound(s) => s.set_scroll(v),
            Tool::Movie(_) => {}
        }
    }

    fn changed(&mut self) -> bool {
        if let Tool::Music(m) = &mut self.tool {
            m.drives_changed(&mut self.storage, &mut self.usb);
            return true;
        }
        false
    }

    fn open(&mut self, what: solon_app::Open) -> bool {
        use solon_app::Open;
        let (storage, usb) = (&mut self.storage, &mut self.usb);
        let redraw = match (&mut self.tool, what) {
            (Tool::Music(m), Open::Named(name, size)) => {
                if !m.play_file(&name, size, storage, usb) {
                    solon_app::notice("Music couldn't find that song", 4);
                }
                true
            }
            (Tool::Sound(s), what) => {
                let src = match what {
                    Open::Library { dir, entry } => Source::Library { dir, entry },
                    Open::Usb { drive, vol, entry } => Source::Usb { drive, vol, entry },
                    Open::Boot { entry } => Source::Boot { entry },
                    _ => return false,
                };
                let name = match &src {
                    Source::Library { entry, .. } | Source::Usb { entry, .. } | Source::Boot { entry } => entry.name.clone(),
                    Source::Memory(_) => alloc::string::String::new(),
                };
                let mut io = movie::LibIo { storage, usb };
                s.open(src, name, &mut io);
                true
            }
            _ => false,
        };
        self.after();
        redraw
    }

    fn media(&mut self, what: i32) -> bool {
        let Tool::Music(m) = &mut self.tool else { return false };
        let redraw = match what {
            1 => m.media_key(hid::Media::PlayPause, &mut self.storage, &mut self.usb),
            2 => m.media_key(hid::Media::Next, &mut self.storage, &mut self.usb),
            3 => m.media_key(hid::Media::Previous, &mut self.storage, &mut self.usb),
            4 => m.media_key(hid::Media::Stop, &mut self.storage, &mut self.usb),
            _ => {
                m.pause();
                true
            }
        };
        self.after();
        redraw
    }

    fn closing(&mut self) {
        match &mut self.tool {
            Tool::Music(m) => {
                m.save_playlists(&mut self.storage, &mut self.usb);
                m.closed();
            }
            Tool::Sound(s) => s.closed(),
            Tool::Movie(m) => m.closed(&mut self.storage, &mut self.usb),
        }
    }
}

solon_app::main!(Window::new);
