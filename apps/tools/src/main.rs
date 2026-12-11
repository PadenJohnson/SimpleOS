//! Theos's everyday tools as a program of their own, started for one of them in each
//! window (`theos_app::arg`): Experiments, the Guide, Mail, the Camera, the Voice Recorder,
//! the Clock, the Calendar, Notes and Contacts. Each is its source as it was written inside
//! the kernel (`lab.rs`, `guide.rs`, the Clock's, Calendar's, Notes' and Contacts' files and
//! the icons from `src/`, which the desktop still reads their files with; Mail, the Camera
//! and the Voice Recorder moved here), with what the desktop used to do for it (keeping a
//! photo, saving a recording, pointing at something, keeping the notes and the alarms,
//! ringing, Undo) done here through Theos's calls.

#![no_std]
#![no_main]

extern crate alloc;
#[macro_use]
extern crate theos_app;

pub use theos_app::{apps, clicks, cpu, font, fs, gfx, hda, image, interrupts, keys, library, math, raster, rtc, smp, speak, usb, video};

#[allow(dead_code)]
mod camera;
#[allow(dead_code)]
#[path = "../../../src/calendar.rs"]
mod calendar;
#[allow(dead_code)]
#[path = "../../../src/clock.rs"]
mod clock;
#[allow(dead_code)]
#[path = "../../../src/contacts.rs"]
mod contacts;
#[allow(dead_code)]
#[path = "../../../src/docshell.rs"]
mod docshell;
#[allow(dead_code, unused_imports)]
#[path = "../../../src/edit.rs"]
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
#[path = "../../../src/holidays.rs"]
mod holidays;
#[allow(dead_code)]
#[path = "../../../src/notes.rs"]
mod notes;
#[allow(dead_code)]
mod photoframe;
#[allow(dead_code)]
#[path = "../../../src/places.rs"]
mod places;
#[allow(dead_code)]
#[path = "../../../src/print.rs"]
mod print;
#[allow(dead_code)]
mod recorder;
#[allow(dead_code)]
#[path = "../../../src/retouch.rs"]
mod retouch;
#[allow(dead_code, unused_imports)]
#[path = "../../../src/sim/mod.rs"]
pub mod sim;
#[allow(dead_code)]
#[path = "../../../src/spell.rs"]
mod spell;
#[allow(dead_code)]
#[path = "../../../src/textarea.rs"]
mod textarea;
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
pub mod disk {
    pub use theos_app::text::human;
}
pub mod settings {
    //! What the Clock, Calendar and Notes take from Settings: the 24-hour clock, the town
    //! (its time zone, holidays, sunrise and sunset), and the date words.
    use alloc::format;
    use alloc::string::String;

    pub use theos_app::text::{clock24, when_text};

    #[derive(Clone, Copy, PartialEq)]
    pub struct Settings {
        pub clock24: bool,
        pub place: u16,
        /// Photo Frame's four: the screensaver, after how long, how long each photo stays,
        /// mixed up or in order (`frame.rs` and Settings' own numbers).
        pub saver: usize,
        pub saver_wait: usize,
        pub slide_time: usize,
        pub shuffle: bool,
    }

    pub const SAVERS: [&str; 7] = ["Show photos", "Show the clock", "Do nothing", "Swirling ink", "A rainy pond", "Planets", "Mandelbrot set"];
    pub const SAVER_WAIT: [(&str, u64); 6] = [("1 minute", 1), ("5 minutes", 5), ("10 minutes", 10), ("15 minutes", 15), ("30 minutes", 30), ("1 hour", 60)];
    pub const SLIDE_TIME: [(&str, u64); 5] = [("5 seconds", 5), ("10 seconds", 10), ("20 seconds", 20), ("30 seconds", 30), ("1 minute", 60)];

    impl Settings {
        /// As chosen in Settings now.
        pub fn now() -> Settings {
            let t = theos_app::settings_text();
            let n = |k: &str| theos_app::setting(&t, k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
            let s = Settings {
                clock24: n("clock24") != 0,
                place: n("place") as u16,
                saver: (n("saver") as usize).min(SAVERS.len() - 1),
                saver_wait: (n("saver_wait") as usize).min(SAVER_WAIT.len() - 1),
                slide_time: (n("slide_time") as usize).min(SLIDE_TIME.len() - 1),
                shuffle: theos_app::setting(&t, "shuffle").as_deref() != Some("0"),
            };
            theos_app::text::set_clock24(s.clock24);
            crate::holidays::set_country(crate::places::country(s.place));
            s
        }

        pub fn clock_text(&self, h: u8, m: u8) -> String {
            if self.clock24 {
                format!("{:02}:{:02}", h, m)
            } else {
                let h12 = if h % 12 == 0 { 12 } else { h % 12 };
                format!("{}:{:02} {}", h12, m, if h < 12 { "AM" } else { "PM" })
            }
        }
    }

    pub const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    pub const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

    /// Day of the week (0 = Sunday), Sakamoto's method.
    pub fn weekday(y: u16, m: u8, d: u8) -> usize {
        const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
        let mut y = y as i32;
        if m < 3 {
            y -= 1;
        }
        ((y + y / 4 - y / 100 + y / 400 + T[(m as usize - 1) % 12] + d as i32) % 7) as usize
    }

    pub fn days_in_month(y: u16, m: u8) -> u8 {
        match m {
            2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        }
    }
}
pub mod photos {
    pub use theos_app::gfx::{ellipsize, ellipsize_left};
    pub use theos_app::mediaio::Source;
}
pub mod movie {
    pub use theos_app::mediaio::Io;
}
pub mod movieui {
    pub use theos_app::mediaio::LibIo;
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
    Clock(clock::ClockApp),
    Calendar(calendar::CalendarApp),
    Notes(notes::NotesApp),
    Contacts(contacts::ContactsApp),
    Frame(photoframe::FrameApp),
}

/// Something just deleted in the Clock, Calendar, Notes or Contacts, until Undo or the next.
enum Deleted {
    Alarm(clock::Alarm),
    Event(calendar::Event),
    Note(notes::Note),
    Contact(contacts::Contact),
}

struct Window {
    tool: Tool,
    storage: Storage,
    usb: Usb,
    settings: settings::Settings,
    deleted: Option<Deleted>,
    /// Notes: typing until then keeps the frames coming, to save once it stops.
    typing_until: u64,
    /// The Clock: whether it last said it's busy (a timer running).
    busy: bool,
}

/// One of the person's own files, as text.
fn own_text(name: &str) -> Option<alloc::string::String> {
    theos_app::read_own(name).and_then(|b| alloc::string::String::from_utf8(b).ok())
}

fn now() -> u64 {
    interrupts::TICKS.load(core::sync::atomic::Ordering::Relaxed)
}

impl Window {
    fn new() -> Window {
        let mut storage = Storage::new();
        let mut usb = Usb::new();
        let tool = match theos_app::arg() {
            0 => {
                let mut l = alloc::boxed::Box::new(lab::Lab::new());
                l.opened(now());
                theos_app::frame_in(1);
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
                theos_app::frame_in(1);
                Tool::Camera(c)
            }
            4 => {
                let mut r = recorder::Recorder::new();
                r.opened();
                theos_app::frame_in(1);
                Tool::Recorder(r)
            }
            5 => {
                let mut c = clock::ClockApp::new();
                c.load(theos_app::read_file("Clock.txt").and_then(|b| alloc::string::String::from_utf8(b).ok()).as_deref());
                theos_app::frame_in(1);
                Tool::Clock(c)
            }
            6 => {
                let mut cal = calendar::CalendarApp::new();
                cal.load(own_text("Calendar.txt").as_deref());
                let mut people = contacts::ContactsApp::new();
                people.load(own_text("Contacts.vcf").as_deref());
                cal.birthdays = people.birthdays();
                cal.opened(rtc::date());
                Tool::Calendar(cal)
            }
            7 => {
                let mut n = notes::NotesApp::new();
                n.load(own_text("Notes.txt").as_deref());
                Tool::Notes(n)
            }
            8 => {
                let mut p = contacts::ContactsApp::new();
                p.load(own_text("Contacts.vcf").as_deref());
                Tool::Contacts(p)
            }
            _ => {
                let mut f = photoframe::FrameApp::new();
                f.photos = storage.all_photos(&mut usb).len();
                Tool::Frame(f)
            }
        };
        Window { tool, storage, usb, settings: settings::Settings::now(), deleted: None, typing_until: 0, busy: false }
    }

    /// After anything in the Clock, Calendar, Notes or Contacts: what was deleted offered back
    /// (the notice's Undo), and the Clock busy while its timer runs (closing it then only
    /// hides it, and it rings when it's done).
    fn everyday_after(&mut self) {
        let deleted = match &mut self.tool {
            Tool::Clock(c) => c.take_deleted().map(|a| (Deleted::Alarm(a), alloc::string::String::from("Alarm deleted"))),
            Tool::Calendar(c) => c.take_deleted().map(|e| {
                let m = alloc::format!("\"{}\" deleted from the calendar", e.title);
                (Deleted::Event(e), m)
            }),
            Tool::Notes(n) => n.take_deleted().map(|n| (Deleted::Note(n), alloc::string::String::from("Note deleted"))),
            Tool::Contacts(p) => p.take_deleted().map(|c| {
                let m = alloc::format!("{} deleted from Contacts", c.name);
                (Deleted::Contact(c), m)
            }),
            _ => None,
        };
        if let Some((d, msg)) = deleted {
            theos_app::offer_undo(&msg);
            self.deleted = Some(d);
        }
        if let Tool::Clock(c) = &self.tool {
            if c.timer_running() != self.busy {
                self.busy = c.timer_running();
                theos_app::status(self.busy, false);
            }
        }
    }

    fn save_alarms(t: &str) {
        if !theos_app::write_file("Clock.txt", t.as_bytes()) {
            theos_app::notice("Couldn't save the alarms", 5);
        }
    }

    fn save_own(name: &str, t: &str, what: &str) {
        if !theos_app::write_own(name, t.as_bytes()) {
            theos_app::notice(&alloc::format!("Couldn't save your {}", what), 5);
        }
    }

    fn clock(a: clock::ClockAction) -> bool {
        match a {
            clock::ClockAction::None => false,
            clock::ClockAction::Redraw => true,
            clock::ClockAction::Save(t) => {
                Self::save_alarms(&t);
                true
            }
        }
    }

    fn cal(a: calendar::CalAction) -> bool {
        match a {
            calendar::CalAction::None => false,
            calendar::CalAction::Redraw => true,
            calendar::CalAction::Save(t) => {
                Self::save_own("Calendar.txt", &t, "calendar");
                true
            }
        }
    }

    fn people(a: contacts::ContactsAction) -> bool {
        match a {
            contacts::ContactsAction::None => false,
            contacts::ContactsAction::Redraw => true,
            contacts::ContactsAction::Save(t) => {
                Self::save_own("Contacts.vcf", &t, "contacts");
                true
            }
        }
    }

    fn notes(&mut self, a: notes::NotesAction) -> bool {
        self.typing_until = now() + 3 * interrupts::HZ;
        theos_app::frame_in(50);
        match a {
            notes::NotesAction::None => false,
            notes::NotesAction::Redraw => true,
            notes::NotesAction::Toast(m) => {
                theos_app::notice(&m, 4);
                true
            }
        }
    }

    /// What the Guide asks for: read aloud, or something on the desktop pointed at.
    fn guide(&mut self, a: guide::GuideAction) -> bool {
        use guide::{GuideAction, Target};
        match a {
            GuideAction::None => false,
            GuideAction::Redraw => true,
            GuideAction::Speak(t) => {
                theos_app::speak::say(theos_app::speak::SAMPLE, &t);
                true
            }
            GuideAction::Show(t) => {
                match t {
                    Target::App(app) => theos_app::hint(1, app as u64),
                    Target::Gather => theos_app::hint(2, 0),
                    Target::Power => theos_app::hint(3, 0),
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
                let kept = theos_app::save_photo("Camera", &name, &jpeg);
                c.saved(if kept { Ok(name) } else { Err(alloc::string::String::from("there's no Theos storage, or no room on it")) }, now());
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
                    rec.saved(Err(alloc::string::String::from("there's no Theos storage (set it up in Disks)")), now());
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

impl theos_app::App for Window {
    /// Drawn only through their canvas's calls (sharp at every text size), except Experiments
    /// and the Camera, which write their pictures' pixels themselves.
    fn native(&self) -> bool {
        !matches!(self.tool, Tool::Lab(_) | Tool::Camera(_))
    }

    fn draw(&mut self, c: &mut Canvas, r: Rect) {
        match &mut self.tool {
            Tool::Lab(l) => l.draw(c, r),
            Tool::Guide(g) => g.draw(c, r),
            Tool::Mail(m) => m.draw(c, r),
            Tool::Camera(cam) => cam.draw(c, r),
            Tool::Recorder(rec) => rec.draw(c, r),
            Tool::Clock(k) => k.draw(c, r, &self.settings, now()),
            Tool::Calendar(cal) => {
                cal.set_today(rtc::date());
                cal.draw(c, r, &self.settings)
            }
            Tool::Notes(n) => n.draw(c, r, &self.settings),
            Tool::Contacts(p) => p.draw(c, r),
            Tool::Frame(f) => f.draw(c, r, &self.settings),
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
            Tool::Clock(k) => {
                let a = k.on_press(x, y, r, now());
                let redraw = Self::clock(a);
                self.everyday_after();
                redraw
            }
            Tool::Calendar(cal) => {
                let a = cal.on_press(x, y, r, theos_app::event_ticks());
                let redraw = Self::cal(a);
                self.everyday_after();
                redraw
            }
            Tool::Notes(n) => {
                let a = n.on_press(x, y, r, theos_app::event_ticks());
                let redraw = self.notes(a);
                self.everyday_after();
                redraw
            }
            Tool::Contacts(p) => {
                let a = p.on_press(x, y, r);
                let redraw = Self::people(a);
                self.everyday_after();
                redraw
            }
            Tool::Frame(f) => match f.on_press(x, y, r, &self.settings) {
                photoframe::FrameAction::None => false,
                // (Settings' own: changed through Theos, only these four.)
                photoframe::FrameAction::Change(n) => {
                    let text = alloc::format!("saver={}\nsaver_wait={}\nslide_time={}\nshuffle={}", n.saver, n.saver_wait, n.slide_time, n.shuffle as u8);
                    if theos_app::sys(theos_app::abi::call::CHANGE_SETTINGS, text.as_ptr() as u64, text.len() as u64, 0).0 == 0 {
                        self.settings = n;
                    }
                    true
                }
                photoframe::FrameAction::Start => {
                    theos_app::sys(theos_app::abi::call::SLIDESHOW, 0, 0, 0);
                    false
                }
            },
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
            Tool::Clock(k) => k.on_key(sc, now()).map(Self::clock),
            Tool::Calendar(cal) => cal.on_key(sc).map(Self::cal),
            Tool::Notes(n) => {
                let k = n.on_key(sc, _r, now());
                if k.is_some() {
                    self.typing_until = now() + 3 * interrupts::HZ;
                    theos_app::frame_in(50);
                }
                k
            }
            Tool::Contacts(p) => p.on_key(sc, _r).map(Self::people),
            Tool::Frame(_) => None,
        };
        self.everyday_after();
        // (A key coming up isn't one the desktop wants passed on.)
        if k.is_none() && (sc & 0x80 != 0 || sc == 0xE0) {
            return Some(false);
        }
        k
    }

    fn wheel_at(&mut self, steps: i32, x: i32, _y: i32, r: Rect) -> bool {
        let delta = (-steps).clamp(-127, 127) as i8;
        match &mut self.tool {
            Tool::Mail(m) => m.on_wheel(delta, r),
            Tool::Calendar(cal) => cal.on_wheel(delta),
            Tool::Notes(n) => n.on_wheel(delta, x, r),
            Tool::Contacts(p) => p.on_wheel(delta, x, r),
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
            Tool::Clock(k) => {
                let (redraw, done) = k.tick(now, true);
                if let Some(t) = done {
                    theos_app::ring(&t);
                }
                self.everyday_after();
                // (Ten a second keeps the timer and the stopwatch moving.)
                theos_app::frame_in(10);
                return redraw;
            }
            Tool::Notes(n) => {
                if let Some(t) = n.tick(Some(now)) {
                    Self::save_own("Notes.txt", &t, "notes");
                } else if now < self.typing_until {
                    theos_app::frame_in(50);
                }
                return false;
            }
            _ => return false,
        };
        theos_app::frame_in(1);
        redraw
    }

    fn changed(&mut self) -> bool {
        // (The desktop wrote the alarms itself: a one-time alarm that rang is off now.)
        match &mut self.tool {
            Tool::Clock(k) => {
                k.load(theos_app::read_file("Clock.txt").and_then(|b| alloc::string::String::from_utf8(b).ok()).as_deref());
                true
            }
            Tool::Mail(m) => {
                m.opened(&mut self.storage, &mut self.usb);
                true
            }
            // (Contacts changed: the birthdays; a restore from a backup: the events too.)
            Tool::Calendar(cal) => {
                cal.load(own_text("Calendar.txt").as_deref());
                let mut people = contacts::ContactsApp::new();
                people.load(own_text("Contacts.vcf").as_deref());
                cal.birthdays = people.birthdays();
                true
            }
            _ => false,
        }
    }

    fn open(&mut self, what: theos_app::Open) -> bool {
        match (&mut self.tool, what) {
            (Tool::Notes(n), theos_app::Open::Item(i)) => {
                n.show(i);
                true
            }
            (Tool::Contacts(p), theos_app::Open::Item(i)) => {
                p.show(i);
                true
            }
            _ => false,
        }
    }

    fn closing(&mut self) {
        // Notes typed a moment ago: kept before the program ends.
        if let Tool::Notes(n) = &mut self.tool {
            if let Some(t) = n.tick(None) {
                Self::save_own("Notes.txt", &t, "notes");
            }
        }
    }

    fn undo(&mut self) -> bool {
        let Some(d) = self.deleted.take() else { return false };
        let back = match (&mut self.tool, d) {
            (Tool::Clock(k), Deleted::Alarm(a)) => {
                Self::save_alarms(&k.restore(a));
                alloc::string::String::from("The alarm is back")
            }
            (Tool::Calendar(cal), Deleted::Event(e)) => {
                let m = alloc::format!("\"{}\" is back in the calendar", e.title);
                Self::save_own("Calendar.txt", &cal.restore(e), "calendar");
                m
            }
            (Tool::Notes(n), Deleted::Note(x)) => {
                n.restore(x, now());
                if let Some(t) = n.tick(None) {
                    Self::save_own("Notes.txt", &t, "notes");
                }
                alloc::string::String::from("The note is back")
            }
            (Tool::Contacts(p), Deleted::Contact(c)) => {
                let m = alloc::format!("{} is back in Contacts", c.name);
                Self::save_own("Contacts.vcf", &p.restore(c), "contacts");
                m
            }
            _ => return false,
        };
        theos_app::notice(&back, 4);
        true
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

theos_app::main!(Window::new);
