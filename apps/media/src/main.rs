//! Theos's music, photo and media editing apps as a program of their own, started for one of
//! them in each window (`theos_app::arg`): Music, the Sound Editor, the Video Editor and
//! Photos. Each is its
//! source as it was written inside the kernel (moved here; the media files' helpers in
//! `src/movie.rs` the kernel shares), with what the desktop did for it done through Theos's
//! calls: playing as Music, Videos' and the editors' own players, keeping the computer awake
//! while something plays, the media keys, a song sent to the Sound Editor, saving videos and
//! recordings, the playlists kept for each person.

#![no_std]
#![no_main]

extern crate alloc;
#[macro_use]
extern crate theos_app;

pub use theos_app::{apps, clicks, cpu, font, fs, gfx, hda, image, imgfmt, interrupts, keys, library, math, media, raster, rtc, smp, speak, usb, video};

#[allow(dead_code)]
mod cdcopy;
#[allow(dead_code, unused_imports)]
#[path = "../../../src/edit.rs"]
mod edit;
#[allow(dead_code)]
mod editor;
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
#[path = "../../../src/photos.rs"]
pub mod photos;
#[allow(dead_code)]
mod photosui;
#[allow(dead_code)]
#[path = "../../../src/print.rs"]
mod print;
#[allow(dead_code)]
mod printui;
#[allow(dead_code, unused_imports)]
#[path = "../../../src/retouch.rs"]
mod retouch;
#[allow(dead_code)]
mod soundedit;
#[allow(dead_code, unused_imports)]
#[path = "../../../src/videoplane.rs"]
mod videoplane;
#[allow(dead_code)]
mod videos;
#[allow(dead_code)]
#[path = "../../../src/spell.rs"]
mod spell;
#[allow(dead_code)]
#[path = "../../../src/textfield.rs"]
mod textfield;

/// Names the kernel's code looks for.
pub mod desktop {
    pub use theos_app::apps::App;

    /// The app with this name (as the Applications menu names it).
    pub fn app_named(name: &str) -> Option<App> {
        theos_app::apps::ALL.iter().copied().find(|a| a.name().eq_ignore_ascii_case(name))
    }
}
pub mod people {
    //! Whether there are people set up (Photos offers "My picture" then).
    pub fn offered() -> bool {
        theos_app::read_file("People.txt").is_some_and(|t| !t.is_empty())
    }
}
pub mod touch {
    /// What a finger does in a window (the desktop asks Photos; here it's Photos' own).
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Kind {
        Drag,
        Scroll,
        Pages,
    }
}pub mod disk {
    pub use theos_app::text::human;
}
pub mod settings {
    pub use theos_app::text::when_text;
}
pub mod import {
    pub fn is_photo(name: &str) -> bool {
        crate::image::is_photo_name(name)
    }
}
pub mod display {
    //! The drive Theos started from: the songs that come on the stick.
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
    Photos(alloc::boxed::Box<photosui::Photos>),
    Videos(alloc::boxed::Box<videos::VideosApp>),
}

struct Window {
    tool: Tool,
    storage: Storage,
    usb: Usb,
    /// What was last said: busy (closing only hides it), playing (keep the computer awake),
    /// and what was last said to be playing (for the "carry on" cards).
    said: (bool, bool),
    playing: Option<(alloc::string::String, u64)>,
    /// Photos: what went to the Recycle bin last (its names there), for Undo.
    binned: alloc::vec::Vec<alloc::string::String>,
}

impl Window {
    fn new() -> Window {
        let mut storage = Storage::new();
        let mut usb = Usb::new();
        let settings = theos_app::settings_text();
        theos_app::clicks_from_settings(&settings);
        theos_app::text::set_clock24(theos_app::setting(&settings, "clock24").as_deref() == Some("1"));
        let tool = match theos_app::arg() {
            0 => {
                let mut m = alloc::boxed::Box::new(music::MusicApp::new());
                m.opened(&mut storage, &mut usb);
                Tool::Music(m)
            }
            1 => {
                let mut s = alloc::boxed::Box::new(soundedit::SoundEditor::new());
                let a = s.opened();
                let mut w = Window { tool: Tool::Sound(s), storage, usb, said: (false, false), playing: None, binned: alloc::vec::Vec::new() };
                w.sound(a);
                theos_app::frame_in(1);
                return w;
            }
            2 => {
                let mut m = alloc::boxed::Box::new(movieui::MovieApp::new());
                m.opened(&mut storage, &mut usb);
                Tool::Movie(m)
            }
            3 => {
                let mut p = alloc::boxed::Box::new(photosui::Photos::new(1920, 1200));
                show_library(&mut p, &mut storage, &mut usb);
                Tool::Photos(p)
            }
            _ => {
                // H.264 with the graphics chip's video engine, where Theos has one.
                media::dec::set_h264_elsewhere(kernel_h264);
                let mut v = alloc::boxed::Box::new(videos::VideosApp::new());
                let t = theos_app::read_own("Videos.txt");
                v.load_resume(t.as_deref().and_then(|t| core::str::from_utf8(t).ok()));
                v.opened(&mut storage, &mut usb);
                Tool::Videos(v)
            }
        };
        theos_app::frame_in(1);
        Window { tool, storage, usb, said: (false, false), playing: None, binned: alloc::vec::Vec::new() }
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
                theos_app::open_in("Sound Editor", file, dir);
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
                theos_app::notice(&m, 5);
                true
            }
        }
    }

    /// What Photos asked for: saving an edit, the Recycle bin, the files it keeps, printing,
    /// a photo as the desktop's background or the person's picture.
    fn photos(&mut self) -> bool {
        let Tool::Photos(p) = &mut self.tool else { return false };
        let (storage, usb) = (&mut self.storage, &mut self.usb);
        let Some(a) = p.take_action() else { return false };
        use photosui::PhotoAction;
        match a {
            PhotoAction::Edit(i) => {
                let can_save = storage.library.is_some();
                let (can_replace, has_original) = match p.source(i).cloned() {
                    Some(Source::Library { dir, entry }) => (true, storage.backup_of(usb, &dir, &entry)),
                    _ => (false, false),
                };
                p.start_edit(i, can_save, can_save && can_replace, has_original);
            }
            PhotoAction::Save(i, choice, edits, spots) => {
                theos_app::notice("Saving your photo...", 60);
                let r = save_edit(p, storage, usb, i, choice, edits, &spots);
                theos_app::notice(&match r {
                    Ok(name) => alloc::format!("Saved {}", name),
                    Err(e) => alloc::format!("Couldn't save: {}", e),
                }, 5);
            }
            PhotoAction::Revert(i) => {
                let r = match p.source(i).cloned() {
                    Some(Source::Library { dir, entry }) => storage.revert(usb, &dir, &entry).map(|e| (dir, e)),
                    _ => Err(fs::FsError::ReadOnly),
                };
                match r {
                    Ok((dir, e)) => {
                        p.end_edit();
                        p.replace_item(i, e.name.clone(), Source::Library { dir, entry: e });
                        theos_app::notice("Original restored", 5);
                    }
                    Err(e) => theos_app::notice(&alloc::format!("Couldn't revert: {}", e.message()), 6),
                }
            }
            PhotoAction::Dates(text) => {
                theos_app::write_file("PhotoDates.txt", text.as_bytes());
            }
            PhotoAction::Collections(fav, alb) => {
                // (Favourites are each person's own; the albums are everyone's.)
                theos_app::write_own("Favorites.txt", fav.as_bytes());
                theos_app::write_file("Albums.txt", alb.as_bytes());
            }
            PhotoAction::Print(i) => p.start_print(i, printers()),
            PhotoAction::DoPrint { indices, layout, printer } => {
                let photos: alloc::vec::Vec<(u32, u32)> = indices.iter().filter_map(|&i| handles(p.source(i)?)).collect();
                let (kind, id) = printer_number(printer.id);
                let paper = print::Paper::ALL.iter().position(|x| *x == layout.paper).unwrap_or(0) as u8;
                let mut w = theos_app::abi::wire::W::new();
                w.u8(kind).u32(id).u8(paper).u8(layout.per_page.min(9) as u8).u8(layout.fill as u8).u8(layout.color as u8).u8(layout.copies.min(99) as u8).u32(photos.len() as u32);
                for (f, d) in photos {
                    w.u32(f).u32(d);
                }
                if theos_app::sys(theos_app::abi::call::PRINT_PHOTOS, w.0.as_ptr() as u64, w.0.len() as u64, 0).0 != 0 {
                    theos_app::notice("Couldn't print: that printer isn't there any more", 6);
                }
            }
            PhotoAction::Wallpaper(i) | PhotoAction::Picture(i) => {
                let picture = matches!(a, PhotoAction::Picture(_));
                if let Some((file, _)) = p.source(i).and_then(handles) {
                    let call = if picture { theos_app::abi::call::SET_PICTURE } else { theos_app::abi::call::SET_WALLPAPER };
                    theos_app::sys(call, file as u64, 0, 0);
                }
            }
            PhotoAction::Recycle(list) => {
                let mut gone = alloc::vec::Vec::new();
                let mut names = alloc::vec::Vec::new();
                let mut failed = None;
                for i in list {
                    let Some(Source::Library { dir, entry }) = p.source(i).cloned() else { continue };
                    match storage.recycle_in(usb, &dir, &entry) {
                        Ok(name) => {
                            names.push(name);
                            gone.push(i);
                        }
                        Err(e) => failed = Some(e.message()),
                    }
                }
                p.remove_items(&gone);
                let msg = match (gone.len(), failed) {
                    (_, Some(e)) => alloc::format!("Couldn't move every copy to the Recycle bin: {}", e),
                    (1, None) => alloc::string::String::from("1 photo moved to the Recycle bin"),
                    (n, None) => alloc::format!("{} photos moved to the Recycle bin", n),
                };
                if names.is_empty() {
                    theos_app::notice(&msg, 8);
                } else {
                    theos_app::offer_undo(&msg);
                    self.binned = names;
                }
            }
        }
        true
    }

    /// After anything: busy (the Video Editor making a video), playing (no screensaver or
    /// sleep meanwhile), and what Music is playing, for the "carry on" cards.
    fn after(&mut self) {
        let (busy, awake) = match &self.tool {
            // (Closing Music stops it, as it always has; minimized it plays on.)
            Tool::Music(m) => (false, m.is_playing()),
            Tool::Sound(_) => (false, hda::busy_for(hda::SOUND_EDITOR)),
            Tool::Movie(m) => (m.exporting(), m.playing() || m.exporting()),
            Tool::Photos(_) => (false, false),
            Tool::Videos(v) => (false, v.playing()),
        };
        if (busy, awake) != self.said {
            self.said = (busy, awake);
            theos_app::status_all(busy, false, awake);
        }
        if let Tool::Music(m) = &self.tool {
            let now = m.now_playing();
            if now.as_ref().map(|(n, s, _)| (n.clone(), *s)) != self.playing {
                if let Some((name, size, title)) = &now {
                    theos_app::recent(name, *size, title);
                }
                self.playing = now.map(|(n, s, _)| (n, s));
            }
        }
    }
}

/// The library's photos in Photos (or, with no Theos storage, those loaded with Theos), with
/// the favourites, albums and when they were taken.
fn show_library(p: &mut photosui::Photos, storage: &mut Storage, usb: &mut Usb) {
    let items: alloc::vec::Vec<(alloc::string::String, Source)> = storage.all_photos(usb).into_iter().map(|(dir, e)| (e.name.clone(), Source::Library { dir, entry: e })).collect();
    if items.is_empty() {
        let loaded: alloc::vec::Vec<_> = storage.loaded_photos().into_iter().map(|e| (e.name.clone(), Source::Boot { entry: e })).collect();
        p.set(alloc::string::String::from(if loaded.is_empty() { "Theos library" } else { "Boot drive" }), loaded, None);
    } else {
        p.set(alloc::string::String::from("Theos library"), items, None);
    }
    let text = |b: Option<alloc::vec::Vec<u8>>| b.and_then(|b| alloc::string::String::from_utf8(b).ok());
    let (fav, alb) = (text(theos_app::read_own("Favorites.txt")), text(theos_app::read_file("Albums.txt")));
    p.set_collections(fav.as_deref(), alb.as_deref());
    p.set_dates(text(theos_app::read_file("PhotoDates.txt")).as_deref());
    theos_app::frame_in(1);
}

/// A photo's bytes, from wherever it is.
fn fetch(storage: &mut Storage, usb: &mut Usb, src: &Source) -> Result<photos::Bytes, &'static str> {
    use photos::Bytes;
    match src {
        Source::Memory(b) => Ok(Bytes::Static(b)),
        Source::Usb { drive, vol, entry } => usb.read_file(*drive, *vol, entry).map(Bytes::Owned).map_err(|e| e.message()),
        Source::Library { entry, .. } => storage.read_file(usb, entry).map(Bytes::Owned).map_err(|e| e.message()),
        Source::Boot { entry } => library::boot_read_part(entry, 0, entry.size as usize).map(Bytes::Owned).ok_or("can't read the boot drive"),
    }
}

/// A photo's handles for Theos's calls: its own and its folder's (0 if none).
fn handles(src: &Source) -> Option<(u32, u32)> {
    match src {
        Source::Library { dir, entry } => Some((entry.first_cluster, dir.first_cluster)),
        Source::Usb { entry, .. } | Source::Boot { entry } => Some((entry.first_cluster, 0)),
        Source::Memory(_) => None,
    }
}

/// The original decoded at full size, the edits applied, saved as JPEG (PNG if it has
/// transparency): replacing it (the original kept) or as a copy beside it. Its name.
fn save_edit(p: &mut photosui::Photos, storage: &mut Storage, usb: &mut Usb, i: usize, choice: editor::SaveChoice, edits: edit::Edits, spots: &[edit::Spot]) -> Result<alloc::string::String, &'static str> {
    let src = p.source(i).cloned().ok_or("Photo not found")?;
    let name = alloc::string::String::from(p.name(i).unwrap_or("photo"));
    let full = {
        let bytes = fetch(storage, usb, &src)?;
        image::decode(&bytes)?
    };
    let mut out = edit::apply(full, &edits, spots);
    let (data, ext) = if out.opaque { (edit::encode_jpeg(&mut out, 92)?, "jpg") } else { (image::encode_png(&out), "png") };
    drop(out);
    match (choice, &src) {
        (editor::SaveChoice::Replace, Source::Library { dir, entry }) => {
            let e = storage.replace(usb, dir, entry, &data, ext).map_err(|e| e.message())?;
            p.end_edit();
            p.replace_item(i, e.name.clone(), Source::Library { dir: dir.clone(), entry: e.clone() });
            Ok(e.name)
        }
        _ => {
            let folder = match &src {
                Source::Library { dir, .. } => Some(dir),
                _ => None,
            };
            let (dir, e) = storage.save_copy(usb, folder, &name, &data, ext).map_err(|e| e.message())?;
            p.end_edit();
            p.insert_after(i, e.name.clone(), Source::Library { dir, entry: e.clone() });
            Ok(e.name)
        }
    }
}

/// A printer's kind and number as Theos's calls give them.
fn printer_number(id: print::PrinterId) -> (u8, u32) {
    match id {
        print::PrinterId::Usb(n) => (1, n),
        print::PrinterId::Net(n) => (2, n),
        print::PrinterId::Test => (3, 0),
        print::PrinterId::TestScanner => (4, 0),
    }
}

/// The printers there are, as the print dialog wants them.
fn printers() -> alloc::vec::Vec<print::PrinterInfo> {
    use theos_app::abi::{call, wire};
    let mut buf = alloc::vec![0u8; 4096];
    let n = loop {
        let (n, need) = theos_app::sys(call::PRINTERS, buf.as_mut_ptr() as u64, buf.len() as u64, 0);
        if n != call::NONE {
            break n as usize;
        }
        if need as usize > buf.len() {
            buf = alloc::vec![0; need as usize];
            continue;
        }
        return alloc::vec::Vec::new();
    };
    let mut r = wire::R::new(&buf[..n]);
    let count = r.u32().unwrap_or(0);
    let mut out = alloc::vec::Vec::new();
    for _ in 0..count {
        let (Some(kind), Some(id), Some(name), Some(color), Some(papers), Some(dpi)) = (r.u8(), r.u32(), r.str(), r.u8(), r.u8(), r.u32()) else { break };
        let id = match kind {
            1 => print::PrinterId::Usb(id),
            2 => print::PrinterId::Net(id),
            3 => print::PrinterId::Test,
            _ => print::PrinterId::TestScanner,
        };
        let papers = print::Paper::ALL.iter().enumerate().filter(|(k, _)| papers & 1 << k != 0).map(|(_, p)| *p).collect();
        out.push(print::PrinterInfo { id, name, ipp: false, lang: print::Lang::Pcl, color: color != 0, papers, dpi });
    }
    out
}

/// H.264 decoded by Theos with the graphics chip's video engine (`call::H264`), for a
/// computer that has one: packets handed over, pictures copied back in display order.
struct KernelH264;

/// The player's H.264 decoder, if Theos offers one (else the player decodes it itself).
fn kernel_h264(avcc: &[u8], annexb: bool) -> Option<alloc::boxed::Box<dyn media::dec::VideoDec>> {
    use theos_app::abi::{call, h264};
    let ok = theos_app::sys4(call::H264, h264::OPEN, avcc.as_ptr() as u64, avcc.len() as u64, annexb as u64).0 == 0;
    if ok {
        kprintln!("videos: H.264 decoded by Theos with the graphics chip's video engine");
    }
    ok.then(|| alloc::boxed::Box::new(KernelH264) as alloc::boxed::Box<dyn media::dec::VideoDec>)
}

impl media::dec::VideoDec for KernelH264 {
    fn decode(&mut self, data: &[u8]) {
        theos_app::sys4(theos_app::abi::call::H264, theos_app::abi::h264::DECODE, data.as_ptr() as u64, data.len() as u64, 0);
    }
    fn pop(&mut self) -> Option<media::dec::Pic> {
        use theos_app::abi::{call, h264};
        let mut buf = alloc::vec![0u8; 1 << 20];
        let n = loop {
            let (n, need) = theos_app::sys4(call::H264, h264::POP, buf.as_mut_ptr() as u64, buf.len() as u64, 0);
            if n != call::NONE {
                break n as usize;
            }
            if need as usize > buf.len() {
                buf = alloc::vec![0; need as usize];
                continue;
            }
            return None;
        };
        let mut r = theos_app::abi::wire::R::new(&buf[..n]);
        let (width, height, stride, crop_x, crop_y, flags) = (r.u32()? as usize, r.u32()? as usize, r.u32()? as usize, r.u32()? as usize, r.u32()? as usize, r.u8()?);
        let (y, u, v) = (r.bytes()?.to_vec(), r.bytes()?.to_vec(), r.bytes()?.to_vec());
        Some(media::dec::Pic::Yuv(video::h264d::Frame { width, height, y, u, v, stride, crop_x, crop_y, bt709: flags & 1 != 0, full_range: flags & 2 != 0, poc: 0 }))
    }
    fn flush(&mut self) {
        theos_app::sys4(theos_app::abi::call::H264, theos_app::abi::h264::FLUSH, 0, 0, 0);
    }
    fn reset(&mut self) {
        theos_app::sys4(theos_app::abi::call::H264, theos_app::abi::h264::RESET, 0, 0, 0);
    }
}

impl Drop for KernelH264 {
    fn drop(&mut self) {
        theos_app::sys4(theos_app::abi::call::H264, theos_app::abi::h264::CLOSE, 0, 0, 0);
    }
}

impl theos_app::App for Window {
    fn draw(&mut self, c: &mut Canvas, r: Rect) {
        match &mut self.tool {
            Tool::Music(m) => m.draw(c, r),
            Tool::Sound(s) => s.draw(c, r),
            Tool::Movie(m) => m.draw(c, r),
            Tool::Photos(p) => p.draw(c, r),
            Tool::Videos(v) => v.draw(c, r),
        }
    }

    fn press(&mut self, x: i32, y: i32, r: Rect, right: bool) -> bool {
        let (storage, usb) = (&mut self.storage, &mut self.usb);
        let t = theos_app::event_ticks();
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
            Tool::Photos(p) => p.on_press(x, y, r, t) | self.photos(),
            Tool::Videos(v) => matches!(v.on_press(x, y, r, t, storage, usb), videos::VideosAction::Redraw),
        };
        self.after();
        redraw
    }

    fn drag(&mut self, x: i32, y: i32, r: Rect) -> bool {
        match &mut self.tool {
            Tool::Music(m) => m.on_drag(x, y, r),
            Tool::Sound(s) => s.on_drag(x, y, r),
            Tool::Movie(m) => m.on_drag(x, y, r),
            Tool::Photos(p) => p.on_drag(x, y, r),
            Tool::Videos(v) => v.on_drag(x, y, r),
        }
    }

    fn hover(&mut self, x: i32, y: i32, r: Rect) -> bool {
        match &mut self.tool {
            Tool::Photos(p) => p.on_hover(x, y, r),
            // (Its controls come back when the pointer moves.)
            Tool::Videos(v) => v.on_move(),
            _ => false,
        }
    }

    fn release(&mut self, _x: i32, _y: i32, _r: Rect) -> bool {
        let redraw = match &mut self.tool {
            Tool::Music(m) => m.on_release(&mut self.storage, &mut self.usb),
            Tool::Sound(s) => s.on_release(),
            Tool::Movie(m) => m.on_release(),
            Tool::Photos(p) => p.on_release() | self.photos(),
            Tool::Videos(v) => v.on_release(),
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
            Tool::Photos(p) => p.on_key(sc, _r).map(|r| r | self.photos()),
            Tool::Videos(v) => v.on_key(sc).map(|a| matches!(a, videos::VideosAction::Redraw)),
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
            Tool::Photos(p) => p.on_wheel(delta, r),
            Tool::Videos(v) => v.on_wheel(delta, r),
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
            // Videos: the picture and the sound kept going; where each video was stopped kept.
            Tool::Videos(v) => {
                let a = v.tick(now, storage, usb, true);
                if let Some(t) = v.take_resume() {
                    theos_app::write_own("Videos.txt", t.as_bytes());
                }
                self.after();
                theos_app::frame_in(1);
                return matches!(a, videos::VideosAction::Redraw);
            }
            // Photos: the thumbnails decoded a few at a time, on every core.
            Tool::Photos(p) => {
                let redraw = if p.needs_loading() { p.load_next(&mut |src: &Source| fetch(storage, usb, src)) } else { false };
                theos_app::frame_in(if p.needs_loading() { 1 } else { 20 });
                return redraw | self.photos();
            }
        };
        self.after();
        theos_app::frame_in(1);
        redraw
    }

    fn scroll_info(&self, r: Rect) -> Option<(Rect, i32, i32)> {
        match &self.tool {
            Tool::Music(m) => m.scroll_info(r),
            Tool::Sound(s) => s.scroll_info(r),
            Tool::Movie(_) => None,
            Tool::Photos(p) => p.scroll_info(r),
            Tool::Videos(v) => v.scroll_info(r),
        }
    }

    fn set_scroll(&mut self, v: i32) {
        match &mut self.tool {
            Tool::Music(m) => m.set_scroll(v),
            Tool::Sound(s) => s.set_scroll(v),
            Tool::Movie(_) => {}
            Tool::Photos(p) => p.set_scroll(v),
            Tool::Videos(x) => x.set_scroll(v),
        }
    }

    fn changed(&mut self) -> bool {
        match &mut self.tool {
            Tool::Music(m) => {
                m.drives_changed(&mut self.storage, &mut self.usb);
                true
            }
            // (A drive came or went: the list looked for again, unless a video is playing.)
            Tool::Videos(v) if !v.playing() => {
                v.opened(&mut self.storage, &mut self.usb);
                true
            }
            // (The library changed: shown again if it's what Photos is showing.)
            Tool::Photos(p) if matches!(p.origin(), "Theos library" | "" | "Boot drive") => {
                self.storage.refresh();
                show_library(p, &mut self.storage, &mut self.usb);
                true
            }
            _ => false,
        }
    }

    fn undo(&mut self) -> bool {
        let names = core::mem::take(&mut self.binned);
        let back = names.iter().filter(|n| self.storage.unrecycle(&mut self.usb, n).is_ok()).count();
        if let Tool::Photos(p) = &mut self.tool {
            show_library(p, &mut self.storage, &mut self.usb);
        }
        theos_app::notice(&if back == names.len() { alloc::format!("{} back", if back == 1 { alloc::string::String::from("1 photo is") } else { alloc::format!("{} photos are", back) }) } else { alloc::format!("Only {} of {} could be put back", back, names.len()) }, 4);
        true
    }

    fn open(&mut self, what: theos_app::Open) -> bool {
        use theos_app::Open;
        let (storage, usb) = (&mut self.storage, &mut self.usb);
        let redraw = match (&mut self.tool, what) {
            (Tool::Photos(p), Open::Photos { origin, items, open_at }) => {
                let items = items
                    .into_iter()
                    .map(|it| match it {
                        theos_app::PhotoItem::Library { dir, entry } => (entry.name.clone(), Source::Library { dir, entry }),
                        theos_app::PhotoItem::Usb { drive, vol, entry } => (entry.name.clone(), Source::Usb { drive, vol, entry }),
                        theos_app::PhotoItem::Boot { entry } => (entry.name.clone(), Source::Boot { entry }),
                    })
                    .collect();
                p.set(origin, items, open_at);
                theos_app::frame_in(1);
                true
            }
            (Tool::Videos(v), Open::Named(name, size)) => {
                if !v.play_file(&name, size, storage, usb) {
                    theos_app::notice("Videos couldn't find that video", 4);
                }
                true
            }
            (Tool::Music(m), Open::Named(name, size)) => {
                if !m.play_file(&name, size, storage, usb) {
                    theos_app::notice("Music couldn't find that song", 4);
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
        // Videos: the play key plays or pauses; before sleep it pauses.
        if let Tool::Videos(v) = &mut self.tool {
            let r = match what {
                1 => v.play_pause(),
                5 if v.playing() => v.play_pause(),
                _ => false,
            };
            self.after();
            return r;
        }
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
            Tool::Photos(_) => {}
            Tool::Videos(v) => {
                v.closed();
                if let Some(t) = v.take_resume() {
                    theos_app::write_own("Videos.txt", t.as_bytes());
                }
            }
        }
    }
}

theos_app::main!(Window::new);
