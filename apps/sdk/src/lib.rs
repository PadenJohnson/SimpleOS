//! What a separate Theos app is built with.
//!
//! An app is a program of its own, run by Theos's app engine (`src/user.rs`) in its own
//! address space, at the processor's lowest privilege, on whichever core is free. It can't
//! reach anything of Theos's; what it wants it asks for by a call (`src/appabi.rs`, part
//! of this crate as `abi`). This crate is those calls, and on top of them:
//!
//! - where a program starts, what a panic does (says why, then ends the app), and memory
//!   (`alloc` works: the heap is Theos's own allocator, `tlsf.rs`, over memory asked for a
//!   megabyte at a time, behind a lock since parts of shared work allocate too);
//! - Theos's own drawing, fonts and maths (`gfx`, `font`, `raster`, `math`: the kernel's
//!   files, built here), so an app draws exactly as the built-in apps do, at full speed in
//!   its own memory. The fonts aren't copied: they're read where Theos shows them;
//! - stand-ins for what the built-in apps take from the kernel (`cpu`'s clock,
//!   `interrupts`' ticks, `smp`'s shared work, `hda`'s sound, `keys`' keyboard layouts and
//!   clipboard), so a built-in app's source builds here as it is;
//! - `App` and `main!`: an app as the desktop knows one (draw yourself, a click, a key, a
//!   frame), and the loop that waits for what happens in the window, passes it on, and
//!   hands each finished picture over.

#![no_std]

extern crate alloc;

use core::alloc::{GlobalAlloc, Layout};
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// A line for Theos's log, as the kernel's code writes one.
#[macro_export]
macro_rules! kprintln {
    ($($t:tt)*) => {
        $crate::log_fmt(format_args!($($t)*))
    };
}

#[path = "../../../src/appabi.rs"]
pub mod abi;
#[allow(dead_code)]
#[path = "../../../src/tlsf.rs"]
mod tlsf;

// Theos's own drawing, fonts and maths.
#[allow(dead_code, unused_imports)]
#[path = "../../../src/gfx.rs"]
pub mod gfx;
#[allow(dead_code)]
#[path = "../../../src/font.rs"]
pub mod font;
#[allow(dead_code)]
#[path = "../../../src/raster.rs"]
pub mod raster;
#[allow(dead_code, unused_imports, unused_variables)]
#[path = "../../../src/math/mod.rs"]
pub mod math;
// Pictures, sound and video read and written as the kernel does: every image format
// Theos opens (the decoders WebP and HEIC need come from `media`), and the codecs.
#[allow(dead_code, unused_imports)]
#[path = "../../../src/image.rs"]
pub mod image;
#[allow(dead_code, unused_imports)]
#[path = "../../../src/imgfmt/mod.rs"]
pub mod imgfmt;
#[allow(dead_code, unused_imports, unused_variables, unused_mut)]
#[path = "../../../src/media/mod.rs"]
pub mod media;
#[allow(dead_code, unused_imports, unused_variables, unused_mut)]
#[path = "../../../src/video/mod.rs"]
pub mod video;
/// The apps there are (the kernel's list: names, what each is for).
#[allow(dead_code)]
#[path = "../../../src/apps.rs"]
pub mod apps;
/// How clicks are read (Settings > Mouse): `clicks_from_settings` sets it as chosen.
#[allow(dead_code)]
#[path = "../../../src/clicks.rs"]
pub mod clicks;
/// The scroll bar the desktop draws over a scrolling list (here the run loop draws it).
#[allow(dead_code)]
#[path = "../../../src/scrollbar.rs"]
pub mod scrollbar;
mod files;
pub use files::{fs, library, read_own, save_photo, setting, settings_text, usb, write_own};

use abi::{call, event, Event};

// ---- calls into Theos ----------------------------------------------------------------------

/// A call: its number and four values; two answers.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub fn sys4(n: u64, a: u64, b: u64, c: u64, d: u64) -> (u64, u64) {
    let (r0, r1): (u64, u64);
    unsafe { core::arch::asm!("int 0x80", inlateout("rax") n => r0, in("rdi") a, in("rsi") b, inlateout("rdx") c => r1, in("r10") d, options(nostack)) };
    (r0, r1)
}

#[cfg(target_arch = "aarch64")]
#[inline(always)]
pub fn sys4(n: u64, a: u64, b: u64, c: u64, d: u64) -> (u64, u64) {
    let (r0, r1): (u64, u64);
    unsafe { core::arch::asm!("svc 0", in("x8") n, inlateout("x0") a => r0, inlateout("x1") b => r1, in("x2") c, in("x3") d, options(nostack)) };
    (r0, r1)
}

/// A call with up to three values.
#[inline(always)]
pub fn sys(n: u64, a: u64, b: u64, c: u64) -> (u64, u64) {
    sys4(n, a, b, c, 0)
}

/// A line for Theos's log.
pub fn log(s: &str) {
    sys(call::LOG, s.as_ptr() as u64, s.len() as u64, 0);
}

#[doc(hidden)]
pub fn log_fmt(args: core::fmt::Arguments) {
    log(&alloc::fmt::format(args));
}

/// End the app. `why`: what went wrong ("": nothing, it's just done).
pub fn exit(why: &str) -> ! {
    sys(call::EXIT, !why.is_empty() as u64, why.as_ptr() as u64, why.len() as u64);
    loop {}
}

/// What the app was started for (which game), the counter's ticks a microsecond, and how
/// many cores Theos shares work over.
static ARG: AtomicU64 = AtomicU64::new(0);
static PER_US: AtomicU64 = AtomicU64::new(1);
static THREADS: AtomicU64 = AtomicU64::new(1);

/// What the app was started for (which game, for a program that is several).
pub fn arg() -> u64 {
    ARG.load(Relaxed)
}

/// A file in Theos storage (one its program may use): its contents, None if there's none.
pub fn read_file(name: &str) -> Option<alloc::vec::Vec<u8>> {
    let mut buf: alloc::vec::Vec<u8> = alloc::vec![0; 4096];
    loop {
        let n = sys4(call::READ, name.as_ptr() as u64, name.len() as u64, buf.as_mut_ptr() as u64, buf.len() as u64).0;
        if n == call::NONE {
            return None;
        }
        if n as usize <= buf.len() {
            buf.truncate(n as usize);
            return Some(buf);
        }
        buf = alloc::vec![0; n as usize];
    }
}

/// A file in Theos storage written whole. False if it couldn't be.
pub fn write_file(name: &str, data: &[u8]) -> bool {
    sys4(call::WRITE, name.as_ptr() as u64, name.len() as u64, data.as_ptr() as u64, data.len() as u64).0 == 0
}

/// A frame (`App::frame`) that many of Theos's ticks from now (100 a second); 0: none.
pub fn frame_in(ticks: u64) {
    sys(call::FRAMES, ticks, 0, 0);
}

/// The fonts as Theos shows them (`abi::layout::FONTS`), for `font`.
pub fn fonts_shown(i: usize) -> &'static [u8] {
    let list = abi::layout::FONTS as *const u64;
    unsafe { core::slice::from_raw_parts(*list.add(2 * i) as *const u8, *list.add(2 * i + 1) as usize) }
}

// ---- starting, stopping, memory --------------------------------------------------------------

/// A panic says why in the log and ends the app (and only the app).
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    use core::fmt::Write;
    // (Into a fixed buffer: the heap may be what failed.)
    struct Line([u8; 200], usize);
    impl Write for Line {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            for &b in s.as_bytes() {
                if self.1 < self.0.len() {
                    self.0[self.1] = if b == b'\n' { b' ' } else { b };
                    self.1 += 1;
                }
            }
            Ok(())
        }
    }
    let mut l = Line([0; 200], 0);
    let _ = write!(l, "{}", info.message());
    if let Some(at) = info.location() {
        let _ = write!(l, " ({}:{})", at.file().rsplit('/').next().unwrap_or(""), at.line());
    }
    let mut end = l.1;
    while end > 0 && core::str::from_utf8(&l.0[..end]).is_err() {
        end -= 1;
    }
    exit(core::str::from_utf8(&l.0[..end]).unwrap_or("it gave up"))
}

/// The heap: Theos's own allocator, over memory asked for from Theos as it's needed.
struct Heap(spin::Mutex<tlsf::Tlsf>);

#[global_allocator]
static HEAP: Heap = Heap(spin::Mutex::new(tlsf::Tlsf::new()));

/// At least this much at a time.
const GROW: usize = 1 << 20;

impl Heap {
    /// More memory from Theos, enough for `size` bytes lined up to `align`. False: the
    /// app has had its share.
    fn grow(t: &mut tlsf::Tlsf, size: usize, align: usize) -> bool {
        // (The allocator looks for a block a step bigger than asked, up to 1/32 more, so it
        // can take the first it finds: the new stretch must have room for that too.)
        let want = size.saturating_add(size / 16).saturating_add(align).saturating_add(64 * 1024).max(GROW).next_multiple_of(GROW);
        let base = sys(call::GROW, want as u64, 0, 0).0;
        if base == 0 {
            return false;
        }
        unsafe { t.add_region(base as *mut u8, want) };
        true
    }
}

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let mut t = self.0.lock();
        let p = t.alloc(l.size(), l.align());
        if !p.is_null() || !Heap::grow(&mut t, l.size(), l.align()) {
            return p;
        }
        t.alloc(l.size(), l.align())
    }

    unsafe fn dealloc(&self, p: *mut u8, _l: Layout) {
        unsafe { self.0.lock().dealloc(p) }
    }

    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        let mut t = self.0.lock();
        let q = unsafe { t.realloc(p, l.size().min(new), new, l.align()) };
        if !q.is_null() || !Heap::grow(&mut t, new, l.align()) {
            return q;
        }
        unsafe { t.realloc(p, l.size().min(new), new, l.align()) }
    }
}

/// How big the heap may get and how much of it is used (as the kernel's `memory::heap_use`):
/// what it has, and what more Theos would give it.
pub fn heap_use() -> (usize, usize) {
    let (size, free) = {
        let t = HEAP.0.lock();
        (t.size(), t.free_bytes())
    };
    let room = sys(call::GROW, 0, 0, 0).0 as usize;
    (size + room, size - free)
}

// ---- work on every core ---------------------------------------------------------------------

/// `f(0) .. f(n - 1)`, spread over every core Theos has, each in this app's memory; comes
/// back when all are done.
pub fn parallel(n: usize, f: &(dyn Fn(usize) + Sync)) {
    if n <= 1 || THREADS.load(Relaxed) <= 1 {
        (0..n).for_each(f);
        return;
    }
    struct Job<'a>(&'a (dyn Fn(usize) + Sync));
    extern "C" fn part(job: *const Job, i: u64) -> ! {
        let job = unsafe { &*job };
        (job.0)(i as usize);
        sys(call::PART_DONE, 0, 0, 0);
        loop {}
    }
    let job = Job(f);
    sys(call::PARALLEL, part as *const () as u64, &job as *const Job as u64, n as u64);
}

// ---- stand-ins for the kernel's own --------------------------------------------------------------

pub mod cpu {
    //! The kernel's clock, read here without a call.

    /// Microseconds on the processor's counter.
    #[cfg(target_arch = "x86_64")]
    pub fn now_us() -> u64 {
        (unsafe { core::arch::x86_64::_rdtsc() }) / super::PER_US.load(core::sync::atomic::Ordering::Relaxed).max(1)
    }

    #[cfg(target_arch = "aarch64")]
    pub fn now_us() -> u64 {
        let (v, f): (u64, u64);
        unsafe {
            core::arch::asm!("isb", "mrs {}, cntvct_el0", out(reg) v, options(nomem, nostack, preserves_flags));
            core::arch::asm!("mrs {}, cntfrq_el0", out(reg) f, options(nomem, nostack, preserves_flags));
        }
        (v as u128 * 1_000_000 / f.max(1) as u128) as u64
    }
}

pub mod interrupts {
    //! The kernel's ticks (100 a second), asked for when they're read.

    pub const HZ: u64 = 100;

    pub struct Ticks;
    impl Ticks {
        pub fn load(&self, _order: core::sync::atomic::Ordering) -> u64 {
            crate::sys(crate::abi::call::TICKS, 0, 0, 0).0
        }
    }
    pub static TICKS: Ticks = Ticks;
}

pub mod smp {
    //! The kernel's shared work: here, parts on every core through Theos.

    pub type Task = alloc::boxed::Box<dyn FnOnce() + Send>;

    pub fn run(n: usize, f: &(dyn Fn(usize) + Sync)) {
        crate::parallel(n, f)
    }

    pub fn threads() -> usize {
        super::THREADS.load(core::sync::atomic::Ordering::Relaxed) as usize
    }

    /// A long job on a core of its own: not for an app (it's already alongside Theos, on a
    /// core of its own while it works): done where it's asked for instead.
    pub fn spawn(task: Task) -> Result<(), Task> {
        Err(task)
    }

    /// Whether `spawn` would take a job: never, in an app.
    pub fn can_spawn() -> bool {
        false
    }

    /// Wake a core waiting in `sleep_on` (nothing waits, in an app).
    pub fn ring() {}

    /// Wait until `bell` moves on from `seen`.
    pub fn sleep_on(bell: &core::sync::atomic::AtomicU64, seen: u64) {
        while bell.load(core::sync::atomic::Ordering::SeqCst) == seen {
            core::hint::spin_loop();
        }
    }
}

pub mod hda {
    //! The kernel's sound for apps, as its `hda` is used: an app plays as one of the players
    //! the kernel knows (music, videos, a game...), one at a time; a game only while its
    //! window is in front and nothing else is playing.

    use crate::abi::call;
    use crate::sys;

    pub const VIDEOS: u32 = 1;
    pub const MUSIC: u32 = 2;
    pub const VIDEO_EDITOR: u32 = 3;
    pub const SOUND_EDITOR: u32 = 4;
    pub const GAMES: u32 = 5;
    pub const RECORDER: u32 = 7;
    /// How far ahead of the speakers the player should keep the buffer filled.
    pub const LEAD: usize = 48_000 * 3 / 10;

    fn info(owner: u32) -> (u64, u32) {
        let (f, o) = sys(call::SOUND_INFO, owner as u64, 0, 0);
        (f, o as u32)
    }

    pub fn available() -> bool {
        info(GAMES).0 & 4 != 0
    }

    /// Another player has the sound (or, for a game, its window isn't in front).
    pub fn busy_for(owner: u32) -> bool {
        if owner == GAMES {
            return sys(call::SOUND_ROOM, 0, owner as u64, 0).0 == call::NONE;
        }
        info(owner).0 & 1 != 0
    }

    pub fn sounding() -> bool {
        info(GAMES).0 & 2 != 0
    }

    /// Who has the sound now.
    pub fn owner() -> u32 {
        info(GAMES).1
    }

    pub fn start(owner: u32) {
        sys(call::SOUND_ROOM, 1, owner as u64, 0);
    }

    pub fn stop(owner: u32) {
        sys(call::SOUND_OFF, owner as u64, 0, 0);
    }

    /// How many frames may be queued now.
    pub fn wanted(owner: u32) -> usize {
        match sys(call::SOUND_ROOM, 0, owner as u64, 0).0 {
            call::NONE => 0,
            n => n as usize,
        }
    }

    /// Interleaved stereo frames, after what's queued.
    pub fn queue(owner: u32, pcm: &[i16]) {
        sys(call::SOUND, pcm.as_ptr() as u64, (pcm.len() / 2) as u64, owner as u64);
    }

    /// Frames played since `start`.
    pub fn played() -> u64 {
        sys(call::SOUND_CLOCK, 0, 0, 0).0
    }

    /// Where the next queued frame will play.
    pub fn write_pos() -> u64 {
        sys(call::SOUND_CLOCK, 0, 0, 0).1
    }

    // Hearing (for a program with the sound-in right).

    /// Sound's rate: frames a second.
    pub const RATE: u32 = 48_000;
    /// "The best microphone there is", as an input's key.
    pub const AUTO: u32 = 0;

    /// A microphone or line input.
    pub struct InputInfo {
        pub key: u32,
        pub name: alloc::string::String,
        pub place: alloc::string::String,
        pub plugged: Option<bool>,
    }

    /// Every microphone and line input.
    pub fn inputs() -> alloc::vec::Vec<InputInfo> {
        let mut buf = alloc::vec![0u8; 8192];
        let n = sys(call::INPUTS, buf.as_mut_ptr() as u64, buf.len() as u64, 0).0;
        if n == call::NONE {
            return alloc::vec::Vec::new();
        }
        buf.truncate(n as usize);
        let t = alloc::string::String::from_utf8(buf).unwrap_or_default();
        t.lines()
            .filter_map(|l| {
                let mut f = l.split('\t');
                let key = f.next()?.parse().ok()?;
                let plugged = match f.next()? {
                    "1" => Some(true),
                    "0" => Some(false),
                    _ => None,
                };
                Some(InputInfo { key, plugged, name: f.next()?.into(), place: f.next().unwrap_or("").into() })
            })
            .collect()
    }

    /// The computer's own sound kept (for `tap_take`), or not.
    pub fn tap_on(on: bool) {
        sys(call::DESK_ON, on as u64, 0, 0);
    }

    /// What the computer played since the last call: when each piece is heard
    /// (`cpu::now_us`) and its left-and-right sound.
    pub fn tap_take() -> alloc::vec::Vec<(u64, alloc::vec::Vec<i16>)> {
        let mut out = alloc::vec::Vec::new();
        let mut buf = alloc::vec![0u8; 1 << 20];
        loop {
            let n = sys(call::TAKE_DESK, buf.as_mut_ptr() as u64, buf.len() as u64, 0).0;
            if n == 0 || n == call::NONE {
                return out;
            }
            let b = &buf[..n as usize];
            let mut at = 0;
            while at + 12 <= b.len() {
                let when = u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
                let count = u32::from_le_bytes(b[at + 8..at + 12].try_into().unwrap()) as usize;
                let pcm = b[at + 12..at + 12 + count * 2].chunks_exact(2).map(|v| i16::from_le_bytes([v[0], v[1]])).collect();
                out.push((when, pcm));
                at += 12 + count * 2;
            }
        }
    }

    /// Listen to a microphone (`AUTO`: the best one): its name, or why not.
    pub fn record_start(key: u32) -> Result<alloc::string::String, &'static str> {
        let mut buf = alloc::vec![0u8; 256];
        let n = sys(call::MIC_ON, key as u64, buf.as_mut_ptr() as u64, buf.len() as u64).0;
        if n == call::NONE {
            return Err("there's no microphone it can use");
        }
        buf.truncate(n as usize);
        Ok(alloc::string::String::from_utf8(buf).unwrap_or_default())
    }

    /// What the microphone heard since the last call (one sample a frame).
    pub fn record_take() -> alloc::vec::Vec<i16> {
        let mut out = alloc::vec::Vec::new();
        let mut buf = alloc::vec![0i16; 48_000];
        loop {
            let n = sys(call::TAKE_MIC, buf.as_mut_ptr() as u64, buf.len() as u64, 0).0;
            if n == 0 || n == call::NONE {
                return out;
            }
            out.extend_from_slice(&buf[..n as usize]);
            if (n as usize) < buf.len() {
                return out;
            }
        }
    }

    pub fn record_stop() {
        sys(call::MIC_OFF, 0, 0, 0);
    }
}

pub mod camera {
    //! The camera's pictures (for a program with the camera right): decoded by Theos.

    use crate::abi::call;

    pub fn want(on: bool) {
        crate::sys(call::CAMERA_ON, on as u64, 0, 0);
    }

    /// How many cameras there are, and why the camera didn't start (if it didn't).
    pub fn state() -> (usize, Option<alloc::string::String>) {
        let mut buf = alloc::vec![0u8; 512];
        let (n, k) = crate::sys(call::CAMERA_STATE, buf.as_mut_ptr() as u64, buf.len() as u64, 0);
        buf.truncate(k as usize);
        (n as usize, (k > 0).then(|| alloc::string::String::from_utf8(buf).unwrap_or_default()))
    }

    /// The camera's newest picture, if there's a new one.
    pub fn take() -> Option<crate::image::Image> {
        let mut px: alloc::vec::Vec<u32> = alloc::vec![0; 1280 * 720];
        loop {
            let (a, need) = crate::sys(call::TAKE_CAMERA, px.as_mut_ptr() as u64, px.len() as u64, 0);
            match a {
                0 => return None,
                call::NONE => px = alloc::vec![0; need as usize],
                wh => {
                    let (w, h) = ((wh >> 32) as usize, (wh & 0xFFFF_FFFF) as usize);
                    px.truncate(w * h);
                    return Some(crate::image::Image { w, h, px, opaque: true });
                }
            }
        }
    }
}

pub mod rtc {
    //! The date and time, as the clock on the screen shows them.

    pub fn date() -> (u16, u8, u8) {
        let d = crate::sys(crate::abi::call::TIME, 0, 0, 0).0;
        ((d >> 16) as u16, (d >> 8) as u8, d as u8)
    }

    pub fn time() -> (u8, u8, u8) {
        let t = crate::sys(crate::abi::call::TIME, 0, 0, 0).1;
        ((t >> 16) as u8, (t >> 8) as u8, t as u8)
    }

    /// Now, as a FAT file system stamps a file.
    pub fn fat_timestamp() -> u32 {
        let (y, mo, d) = date();
        let (h, mi, s) = time();
        ((y.saturating_sub(1980) as u32) << 25) | (mo as u32) << 21 | (d as u32) << 16 | (h as u32) << 11 | (mi as u32) << 5 | (s as u32 / 2)
    }
}

pub mod screen {
    //! The desktop's picture, the windows on it, the pointer (for a program with the screen
    //! right).

    use crate::abi::call;
    use alloc::string::String;
    use alloc::vec::Vec;

    /// `event::SCREEN` after each picture of the desktop's that changed, or not.
    pub fn want(on: bool) {
        crate::sys(call::SCREEN_ON, on as u64, 0, 0);
    }

    /// `picture` (the main screen, `w` x `h`, made that size if it isn't) brought up to date
    /// where it changed since the last call: answers what changed (x, y, width, height).
    pub fn take(picture: &mut Vec<u32>, w: &mut usize, h: &mut usize) -> Vec<(usize, usize, usize, usize)> {
        let mut rects = alloc::vec![0u32; 4 * 256];
        loop {
            let (n, wh) = crate::sys4(call::SCREEN, picture.as_mut_ptr() as u64, picture.len() as u64, rects.as_mut_ptr() as u64, 256);
            if n == call::NONE {
                // (Not as big as the screen: made so, and all of it asked for.)
                let px = (wh >> 32) as usize * (wh & 0xFFFF_FFFF) as usize;
                if px == 0 || px <= picture.len() {
                    *picture = alloc::vec![0; 4096 * 2304];
                } else {
                    *picture = alloc::vec![0; px];
                }
                crate::sys(call::SCREEN_ON, 1, 0, 0);
                continue;
            }
            *w = (wh >> 32) as usize;
            *h = (wh & 0xFFFF_FFFF) as usize;
            return (0..n as usize).map(|i| (rects[4 * i] as usize, rects[4 * i + 1] as usize, rects[4 * i + 2] as usize, rects[4 * i + 3] as usize)).collect();
        }
    }

    /// The windows on the screen, back to front, the app's own left out: (id, name, x, y,
    /// width, height).
    pub fn windows() -> Vec<(u16, String, i32, i32, i32, i32)> {
        let mut buf = alloc::vec![0u8; 16384];
        let n = crate::sys(call::WINDOWS, buf.as_mut_ptr() as u64, buf.len() as u64, 0).0;
        if n == call::NONE {
            return Vec::new();
        }
        buf.truncate(n as usize);
        String::from_utf8(buf)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.splitn(6, '\t').collect();
                Some((f.first()?.parse().ok()?, String::from(*f.get(5)?), f[1].parse().ok()?, f[2].parse().ok()?, f[3].parse().ok()?, f[4].parse().ok()?))
            })
            .collect()
    }

    /// The pointer's picture at size `z` (1-3) as the screen shows it: its pixels (256 a
    /// row, faded to nothing round it), its hot spot, the box it fits.
    pub fn pointer_picture(z: usize) -> (Vec<u32>, usize, usize, usize) {
        let mut px = alloc::vec![0u32; 256 * 256];
        let (_, b) = crate::sys(call::POINTER_PICTURE, z as u64, px.as_mut_ptr() as u64, px.len() as u64);
        (px, (b >> 40) as usize & 0xFFFFF, (b >> 20) as usize & 0xFFFFF, b as usize & 0xFFFFF)
    }
}

pub mod save {
    //! Big files saved a piece at a time into Videos > Recordings (for a program with the
    //! videos right).

    use crate::abi::call;
    use alloc::string::String;

    /// A file of `total` bytes begun: its handle and the name it was given (another, if that
    /// one is taken). None: it couldn't be (no Theos storage, or no room).
    pub fn begin(name: &str, total: u64) -> Option<(u64, String)> {
        let mut buf = alloc::vec![0u8; 512];
        buf[..name.len().min(512)].copy_from_slice(&name.as_bytes()[..name.len().min(512)]);
        let (handle, n) = crate::sys4(call::SAVE_BEGIN, buf.as_ptr() as u64, name.len().min(512) as u64, total, buf.len() as u64);
        if handle == call::NONE {
            return None;
        }
        buf.truncate(n as usize);
        Some((handle, String::from_utf8(buf).unwrap_or_default()))
    }

    /// Part of it written at `at`.
    pub fn part(handle: u64, at: u64, data: &[u8]) -> bool {
        crate::sys4(call::SAVE_PART, handle, at, data.as_ptr() as u64, data.len() as u64).0 == 0
    }

    /// Finished (`keep`), or given up.
    pub fn end(handle: u64, keep: bool) -> bool {
        crate::sys(call::SAVE_END, handle, keep as u64, 0).0 == 0
    }
}

pub mod mediaio {
    //! Where a file's bytes come from, and reading them, as the kernel's `photos::Source`,
    //! `movie::Io` and `movieui::LibIo` are used.

    use crate::files::{fs::DirEntry, library::Storage, usb::Usb};
    use alloc::vec::Vec;

    #[derive(Clone)]
    pub enum Source {
        /// In memory already.
        Memory(&'static [u8]),
        /// A file on a USB drive (read on demand).
        Usb { drive: u32, vol: usize, entry: DirEntry },
        /// A file in Theos storage (and the folder it's in).
        Library { dir: DirEntry, entry: DirEntry },
        /// A file on the stick Theos started from.
        Boot { entry: DirEntry },
    }

    pub trait Io {
        fn read(&mut self, src: &Source, off: u64, len: usize) -> Option<Vec<u8>>;
        fn read_all(&mut self, src: &Source) -> Option<Vec<u8>>;
    }

    /// Reads from Theos storage and USB drives.
    pub struct LibIo<'a> {
        pub storage: &'a mut Storage,
        pub usb: &'a mut Usb,
    }

    impl Io for LibIo<'_> {
        fn read(&mut self, src: &Source, off: u64, len: usize) -> Option<Vec<u8>> {
            match src {
                Source::Memory(b) => {
                    let s = (off as usize).min(b.len());
                    Some(b[s..(s + len).min(b.len())].to_vec())
                }
                Source::Library { entry, .. } => {
                    let len = (len as u64).min(entry.size.saturating_sub(off)) as usize;
                    self.storage.read_part(self.usb, entry, off, len).ok()
                }
                Source::Usb { drive, vol, entry } => {
                    let len = (len as u64).min(entry.size.saturating_sub(off)) as usize;
                    self.usb.drive_read_part(*drive, *vol, entry, off, len).ok()
                }
                Source::Boot { entry } => {
                    let len = (len as u64).min(entry.size.saturating_sub(off)) as usize;
                    crate::library::boot_read_part(entry, off, len)
                }
            }
        }
        fn read_all(&mut self, src: &Source) -> Option<Vec<u8>> {
            match src {
                Source::Memory(b) => Some(b.to_vec()),
                Source::Library { entry, .. } => self.storage.read_file(self.usb, entry).ok(),
                Source::Usb { drive, vol, entry } => self.usb.read_file(*drive, *vol, entry).ok(),
                Source::Boot { entry } => crate::library::boot_read_part(entry, 0, entry.size as usize),
            }
        }
    }
}

pub mod text {
    //! Text laid out in lines (the kernel's `docshell::wrap_lines`), sizes and dates as the
    //! kernel words them (`disk::human`, `settings::when_text`).

    use alloc::format;
    use alloc::string::String;
    use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

    static CLOCK24: AtomicBool = AtomicBool::new(false);

    /// The 24-hour clock or not, as chosen in Settings (for `when_text`).
    pub fn set_clock24(on: bool) {
        CLOCK24.store(on, Relaxed);
    }

    pub fn clock24() -> bool {
        CLOCK24.load(Relaxed)
    }

    /// "1.2 MB".
    pub fn human(n: u64) -> String {
        const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
        if n < 1000 {
            return format!("{} bytes", n);
        }
        let mut v = n;
        let mut u = 0;
        let mut tenths = 0;
        while v >= 1000 && u < UNITS.len() - 1 {
            tenths = (v % 1000) / 100;
            v /= 1000;
            u += 1;
        }
        format!("{}.{} {}", v, tenths, UNITS[u])
    }

    /// When a file was changed (a FAT time stamp), as the desktop says it: "Today, 3:04 PM",
    /// "Yesterday, ...", the day this week, "Nov 20", "Nov 20, 2025".
    pub fn when_text(fat: u32) -> String {
        if fat == 0 {
            return String::new();
        }
        let (y, mo, d) = (1980 + (fat >> 25) as u16, ((fat >> 21) & 15) as u8, ((fat >> 16) & 31) as u8);
        let (h, mi) = (((fat >> 11) & 31) as u8, ((fat >> 5) & 63) as u8);
        if !(1..=12).contains(&mo) || d == 0 {
            return String::new();
        }
        let clock = if CLOCK24.load(Relaxed) { format!("{:02}:{:02}", h, mi) } else { format!("{}:{:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, mi, if h < 12 { "AM" } else { "PM" }) };
        let (ty, tm, td) = crate::rtc::date();
        let days = |y: u16, m: u8, d: u8| -> i64 {
            let (y, m) = if m <= 2 { (y as i64 - 1, m as i64 + 9) } else { (y as i64, m as i64 - 3) };
            let era = y.div_euclid(400);
            let yoe = y - era * 400;
            let doy = (153 * m + 2) / 5 + d as i64 - 1;
            era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
        };
        let ago = days(ty, tm, td) - days(y, mo, d);
        const SHORT_DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        match ago {
            0 => format!("Today, {}", clock),
            1 => format!("Yesterday, {}", clock),
            2..=6 => format!("{}, {}", SHORT_DAYS[(days(y, mo, d) + 4).rem_euclid(7) as usize], clock),
            _ if y == ty => format!("{} {}", MONTHS[mo as usize - 1], d),
            _ => format!("{} {}, {}", MONTHS[mo as usize - 1], d, y),
        }
    }

    use crate::gfx::{text_width, Size};
    use alloc::vec::Vec;

    /// Words in lines at most `w` pixels wide (Small text), at most `max` lines (the last
    /// ending in "..." if it was cut short).
    pub fn wrap_lines(m: &str, w: i32, max: usize) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        let mut cur = String::new();
        for word in m.split(' ') {
            let t = if cur.is_empty() { String::from(word) } else { alloc::format!("{} {}", cur, word) };
            if text_width(&t, Size::Small, false) <= w || cur.is_empty() {
                cur = t;
            } else {
                lines.push(core::mem::replace(&mut cur, String::from(word)));
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
        if lines.len() > max {
            lines.truncate(max);
            let last = lines.last_mut().unwrap();
            *last = crate::gfx::ellipsize(&alloc::format!("{}...", last), w, Size::Small, false);
        }
        for l in lines.iter_mut() {
            if text_width(l, Size::Small, false) > w {
                *l = crate::gfx::ellipsize(l, w, Size::Small, false);
            }
        }
        lines
    }
}

/// The double-click speed and "one click opens" as chosen in Settings > Mouse, for `clicks`.
pub fn clicks_from_settings(settings: &str) {
    // (Settings' double-click speeds, in ticks: Normal, Slow, Very slow.)
    const WINDOWS: [u64; 3] = [50, 80, 120];
    let n = |k: &str| setting(settings, k).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
    clicks::set(WINDOWS[n("dbl_speed").min(2)], n("one_click") != 0, n("steady") != 0);
}

/// A notice along the bottom of the desktop for `seconds`.
pub fn notice(text: &str, seconds: u64) {
    sys(call::NOTICE, text.as_ptr() as u64, text.len() as u64, seconds);
}

/// Open the app with this name (as the Applications menu names it).
pub fn open_app(name: &str) {
    sys(call::OPEN_APP, name.as_ptr() as u64, name.len() as u64, 0);
}

/// Point at something on the desktop (the Guide): 1 an app's icon (its place in the list
/// of apps), 2 the button that brings all windows back, 3 the power button.
pub fn hint(what: u64, which: u64) {
    sys(call::HINT, what, which, 0);
}

pub mod speak {
    //! Reading aloud with Theos's voice, as the kernel's `speak` is used.

    use crate::abi::{call, speak as op};
    use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

    pub const BOOKS: u32 = 1;
    pub const ENCYCLOPEDIA: u32 = 2;
    pub const DOCUMENTS: u32 = 3;
    pub const NOTICE: u32 = 4;
    pub const SAMPLE: u32 = 5;

    /// Who this app last read aloud for.
    static FROM: AtomicU32 = AtomicU32::new(SAMPLE);

    pub fn say(from: u32, text: &str) {
        FROM.store(from, Relaxed);
        crate::sys4(call::SPEAK, op::SAY, from as u64, text.as_ptr() as u64, text.len() as u64);
    }

    /// Stop what this app is having read.
    pub fn stop() {
        crate::sys(call::SPEAK, op::STOP, FROM.load(Relaxed) as u64, 0);
    }

    pub fn toggle_pause() {
        crate::sys(call::SPEAK, op::PAUSE, FROM.load(Relaxed) as u64, 0);
    }

    fn flags(from: u32) -> u64 {
        crate::sys(call::SPEAK, op::STATE, from as u64, 0).0
    }

    pub fn active() -> bool {
        flags(FROM.load(Relaxed)) & 1 != 0
    }

    pub fn reading_for(from: u32) -> bool {
        flags(from) & 2 != 0
    }

    pub fn finished(from: u32) -> bool {
        crate::sys(call::SPEAK, op::FINISHED, from as u64, 0).0 == 1
    }

    /// What's being read for this app: the sentence (as written) and where it starts in
    /// the text, which sentence of how many, and whether it's paused.
    pub struct State {
        pub sentence: alloc::string::String,
        pub start: usize,
        pub index: usize,
        pub count: usize,
        pub paused: bool,
    }

    pub fn state() -> Option<State> {
        let mut buf = alloc::vec![0u8; 1024];
        loop {
            let (n, need) = crate::sys4(call::SPEAK, op::NOW, FROM.load(Relaxed) as u64, buf.as_mut_ptr() as u64, buf.len() as u64);
            if n == call::NONE {
                if need as usize > buf.len() {
                    buf = alloc::vec![0; need as usize];
                    continue;
                }
                return None;
            }
            let mut r = crate::abi::wire::R::new(&buf[..n as usize]);
            let (start, index, count, paused, sentence) = (r.u64()?, r.u32()?, r.u32()?, r.u8()?, r.str()?);
            return Some(State { sentence, start: start as usize, index: index as usize, count: count as usize, paused: paused != 0 });
        }
    }

    /// Paused, and where it is (the word's start and its number in the sentence).
    pub fn paused() -> bool {
        flags(FROM.load(Relaxed)) & 8 != 0
    }
}

/// Tell the desktop what the app is doing: `busy` (closing its window only hides it),
/// `recording` (a red dot on its icon).
pub fn status(busy: bool, recording: bool) {
    status_all(busy, recording, false);
}

/// The same, and `awake`: something is playing (no screensaver, no sleeping when idle).
pub fn status_all(busy: bool, recording: bool, awake: bool) {
    status_bits(busy as u64 * abi::status::BUSY | recording as u64 * abi::status::RECORDING | awake as u64 * abi::status::AWAKE);
}

/// The app draws at the screen's own pixels (`App::native`): kept in every state it tells.
static NATIVE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Its state as `abi::status`'s bits (with `MOUSE`: every move and button as they are, to
/// `App::mouse`; `CAPTURED`: every move, wherever the pointer is).
pub fn status_bits(bits: u64) {
    let native = if NATIVE.load(Relaxed) { abi::status::NATIVE } else { 0 };
    sys(call::STATUS, bits | native, 0, 0);
}

/// The graphics chip's render engine, through Theos (`call::RENDER3D`).
pub mod render3d {
    use super::{abi, call, sys};

    /// Theos draws triangles with the render engine on this computer.
    pub fn can() -> bool {
        sys(call::RENDER3D, abi::render3d::CAN, 0, 0).0 == 0
    }

    /// Triangles drawn over `picture` (`w` x `h`, which gets the result): `corners` nine
    /// floats each (x, y in pixels, z 0 near to 1 far, the texture's u, v and 1 over the
    /// distance, each times that, then the light), `shine` the highlights' corners (the same,
    /// the shine for the light), three corner numbers a triangle, the texture `tex_w` x
    /// `tex_h` (repeating or not). False: it couldn't this time (draw them yourself).
    #[allow(clippy::too_many_arguments)]
    pub fn draw(w: usize, h: usize, picture: &mut [u32], corners: &[f32], shine: Option<&[f32]>, triangles: &[u32], tex_w: usize, tex_h: usize, tex: &[u32], repeat: bool) -> bool {
        let mut q = abi::wire::W::new();
        let sh = shine.unwrap_or(&[]);
        q.u32(w as u32).u32(h as u32);
        q.u64(picture.as_mut_ptr() as u64).u32(picture.len() as u32);
        q.u64(corners.as_ptr() as u64).u32(corners.len() as u32);
        q.u64(sh.as_ptr() as u64).u32(sh.len() as u32);
        q.u64(triangles.as_ptr() as u64).u32(triangles.len() as u32);
        q.u32(tex_w as u32).u32(tex_h as u32).u64(tex.as_ptr() as u64).u32(tex.len() as u32).u8(repeat as u8);
        sys(call::RENDER3D, abi::render3d::DRAW, q.0.as_ptr() as u64, q.0.len() as u64).0 == 0
    }

    /// The engine's memory for this app let go (the window's picture isn't drawn so any more).
    pub fn free() {
        sys(call::RENDER3D, abi::render3d::FREE, 0, 0);
    }
}

/// Open this file (as the app was given it: a handle, and its folder's or 0) in another app,
/// by the name the Applications menu knows it by.
pub fn open_in(app: &str, file: u32, dir: u32) {
    sys4(call::OPEN_IN, app.as_ptr() as u64, app.len() as u64, file as u64, dir as u64);
}

pub mod keys {
    //! The kernel's `keys` names, for an app: scancodes into keys (Theos does it: it knows
    //! the keyboard layout chosen in Settings), and the clipboard.

    use crate::abi::{call, key};
    use alloc::string::String;
    use alloc::vec::Vec;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Key {
        Char(char),
        Enter,
        Backspace,
        Delete,
        Tab,
        Esc,
        Left,
        Right,
        Up,
        Down,
        Home,
        End,
        PageUp,
        PageDown,
        /// Ctrl + a letter or digit (lower case), e.g. Ctrl('s').
        Ctrl(char),
        F(u8),
        /// The Menu (context menu) key.
        Menu,
    }

    /// The keyboard's state between keys.
    #[derive(Default, Clone, Copy)]
    pub struct Keys {
        pub shift: bool,
        pub ctrl: bool,
        pub alt: bool,
        pub caps: bool,
        pub altgr: bool,
        /// All of it, as Theos keeps it (`abi::key`'s bits).
        state: u64,
    }

    impl Keys {
        /// Feed one scancode; returns the key it makes (key releases and modifiers make none).
        pub fn feed(&mut self, sc: u8) -> Option<Key> {
            let (k, state) = crate::sys(call::KEY, sc as u64, self.state, 0);
            self.state = state;
            self.shift = state & key::SHIFT != 0;
            self.ctrl = state & key::CTRL_HELD != 0;
            self.alt = state & key::ALT != 0;
            self.caps = state & key::CAPS != 0;
            self.altgr = state & key::ALTGR != 0;
            let ch = char::from_u32(k as u32).unwrap_or('\0');
            Some(match k >> 32 {
                key::CHAR => Key::Char(ch),
                key::ENTER => Key::Enter,
                key::BACKSPACE => Key::Backspace,
                key::DELETE => Key::Delete,
                key::TAB => Key::Tab,
                key::ESC => Key::Esc,
                key::LEFT => Key::Left,
                key::RIGHT => Key::Right,
                key::UP => Key::Up,
                key::DOWN => Key::Down,
                key::HOME => Key::Home,
                key::END => Key::End,
                key::PAGE_UP => Key::PageUp,
                key::PAGE_DOWN => Key::PageDown,
                key::CTRL => Key::Ctrl(ch),
                key::F => Key::F(k as u8),
                key::MENU => Key::Menu,
                _ => return None,
            })
        }
    }

    /// Onto the clipboard.
    pub fn copy(s: &str) {
        crate::sys(call::COPY, s.as_ptr() as u64, s.len() as u64, 0);
    }

    /// What's on the clipboard.
    pub fn paste() -> String {
        let mut buf: Vec<u8> = alloc::vec![0; 1024];
        loop {
            let n = crate::sys(call::PASTE, buf.as_mut_ptr() as u64, buf.len() as u64, 0).0 as usize;
            if n <= buf.len() {
                buf.truncate(n);
                return String::from_utf8(buf).unwrap_or_default();
            }
            buf = alloc::vec![0; n];
        }
    }
}

// ---- an app, and its loop --------------------------------------------------------------------

/// An app as the desktop knows its built-in ones. `r`: the window's inside, in the app's own
/// picture (its top left is (0, 0)). Each method that answers `true` asks for the picture to
/// be drawn again.
pub trait App {
    /// Draw all of yourself.
    fn draw(&mut self, c: &mut gfx::Canvas, r: gfx::Rect);
    /// A button went down at (x, y) (`right`: the right one).
    fn press(&mut self, _x: i32, _y: i32, _r: gfx::Rect, _right: bool) -> bool {
        false
    }
    /// The pointer moved to (x, y) with the button held.
    fn drag(&mut self, _x: i32, _y: i32, _r: gfx::Rect) -> bool {
        false
    }
    /// The button came up.
    fn release(&mut self, _x: i32, _y: i32, _r: gfx::Rect) -> bool {
        false
    }
    /// A key went down or came up (its scancode). None: no use for it (the desktop's, then).
    fn key(&mut self, _sc: u8, _r: gfx::Rect) -> Option<bool> {
        None
    }
    /// The wheel turned (steps, down positive).
    fn wheel(&mut self, _steps: i32, _r: gfx::Rect) -> bool {
        false
    }
    /// The same, with where the pointer is (for an app with more than one part to scroll).
    fn wheel_at(&mut self, steps: i32, _x: i32, _y: i32, r: gfx::Rect) -> bool {
        self.wheel(steps, r)
    }
    /// The frame asked for with `frame_in` (`now`: Theos's ticks).
    fn frame(&mut self, _now: u64, _r: gfx::Rect) -> bool {
        false
    }
    /// The window came to the front, or another did.
    fn focus(&mut self, _front: bool) -> bool {
        false
    }
    /// The desktop's picture changed (`screen::want`): the pointer there (on the main
    /// screen), and whether the app's own window is showing.
    fn screen(&mut self, _pointer: Option<(i32, i32)>, _visible: bool) -> bool {
        false
    }
    /// A click on the desktop, at (x, y) on the main screen.
    fn click(&mut self, _x: i32, _y: i32) -> bool {
        false
    }
    /// A hotkey from anywhere: 1 Ctrl+Alt+R, 2 Ctrl+Alt+P.
    fn hotkey(&mut self, _k: i32) -> bool {
        false
    }
    /// A scrolling list: where it is, how far it scrolls, where it is now (the run loop
    /// draws a scroll bar there and lets it be dragged, as the desktop does for its apps).
    fn scroll_info(&self, _r: gfx::Rect) -> Option<(gfx::Rect, i32, i32)> {
        None
    }
    /// The list scrolled to `v` (by its scroll bar).
    fn set_scroll(&mut self, _v: i32) {}
    /// Theos storage or a USB drive came or went, or files changed: lists made before may
    /// be out of date.
    fn changed(&mut self) -> bool {
        false
    }
    /// Something to open, sent from elsewhere on the desktop (Files, the search, a "carry
    /// on" card).
    fn open(&mut self, _what: Open) -> bool {
        false
    }
    /// The window was closed: keep what needs keeping (the program ends straight after, and
    /// in two seconds whatever it's doing).
    fn closing(&mut self) {}
    /// Undo was pressed on the notice `offer_undo` showed.
    fn undo(&mut self) -> bool {
        false
    }
    /// The pointer moved over the window with no button held (Photos' editor's brush).
    fn hover(&mut self, _x: i32, _y: i32, _r: gfx::Rect) -> bool {
        false
    }
    /// It draws only through its canvas's calls in layout pixels (never its pixels or size
    /// directly), so at a larger text size it can be drawn at the screen's own pixels, sharp.
    fn native(&self) -> bool {
        false
    }
    /// Every move and button as they are, once asked for (`status_bits` with
    /// `abi::status::MOUSE`): where, the buttons held now and before (1 left, 2 right, 4
    /// middle). Instead of `press`, `drag`, `release` and `hover`.
    fn mouse(&mut self, _x: i32, _y: i32, _buttons: u8, _prev: u8, _r: gfx::Rect) -> bool {
        false
    }
    /// A media key (`abi::event::MEDIA`'s numbers), or 5: pause, the computer is going to
    /// sleep.
    fn media(&mut self, _what: i32) -> bool {
        false
    }
}

/// What the desktop asks an app to open (`App::open`).
pub enum Open {
    /// A file in Theos storage, and the folder it's in.
    Library { dir: fs::DirEntry, entry: fs::DirEntry },
    /// A file on a USB drive, a phone or a disc.
    Usb { drive: u32, vol: usize, entry: fs::DirEntry },
    /// A file by its name (and size, 0 if it isn't known), wherever the app keeps such files.
    Named(alloc::string::String, u64),
    /// Words to look up.
    LookUp(alloc::string::String),
    /// The app's own item by its place in its list (a note, a person the search found).
    Item(usize),
    /// A file on the drive Theos started from.
    Boot { entry: fs::DirEntry },
    /// Photos to show: where they're from, the files (for each, its folder in Theos storage,
    /// or the USB drive and volume it's on, or neither: on the drive Theos started from or
    /// loaded with it), which to open.
    Photos { origin: alloc::string::String, items: alloc::vec::Vec<PhotoItem>, open_at: Option<usize> },
}

/// One photo `Open::Photos` brings.
pub enum PhotoItem {
    Library { dir: fs::DirEntry, entry: fs::DirEntry },
    Usb { drive: u32, vol: usize, entry: fs::DirEntry },
    Boot { entry: fs::DirEntry },
}

/// What the desktop asked to be opened, if anything waits (`event::OPEN`).
fn take_open() -> Option<Open> {
    let mut buf = alloc::vec![0u8; 4096];
    let n = loop {
        let (n, need) = sys(call::TAKE_OPEN, buf.as_mut_ptr() as u64, buf.len() as u64, 0);
        if n != call::NONE {
            break n as usize;
        }
        if need as usize > buf.len() {
            buf = alloc::vec![0; need as usize];
            continue;
        }
        return None;
    };
    let mut r = abi::wire::R::new(&buf[..n]);
    let entry = |r: &mut abi::wire::R| -> Option<fs::DirEntry> {
        let (h, is_dir, size, mtime, name) = r.entry()?;
        Some(fs::DirEntry { name, is_dir, size, first_cluster: h, contiguous: false, loc: alloc::vec::Vec::new(), mtime })
    };
    match r.u8()? {
        1 => Some(Open::Library { dir: entry(&mut r)?, entry: entry(&mut r)? }),
        2 => {
            let (drive, vol) = (r.u32()?, r.u32()? as usize);
            Some(Open::Usb { drive, vol, entry: entry(&mut r)? })
        }
        3 => Some(Open::Named(r.str()?, r.u64()?)),
        4 => Some(Open::LookUp(r.str()?)),
        5 => Some(Open::Item(r.u32()? as usize)),
        6 => Some(Open::Boot { entry: entry(&mut r)? }),
        7 => {
            let origin = r.str()?;
            let open_at = r.u32().filter(|&i| i != u32::MAX).map(|i| i as usize);
            let n = r.u32()?;
            let mut items = alloc::vec::Vec::new();
            for _ in 0..n {
                items.push(match r.u8()? {
                    0 => PhotoItem::Library { dir: entry(&mut r)?, entry: entry(&mut r)? },
                    1 => {
                        let (drive, vol) = (r.u32()?, r.u32()? as usize);
                        PhotoItem::Usb { drive, vol, entry: entry(&mut r)? }
                    }
                    _ => PhotoItem::Boot { entry: entry(&mut r)? },
                });
            }
            Some(Open::Photos { origin, items, open_at })
        }
        _ => None,
    }
}

/// Show this video picture at `place` in the window: Theos puts it there itself (on the
/// display engine's overlay plane where it can, else converted on every core) and draws just
/// that part of the screen again when only it changed. False if Theos couldn't take it.
pub fn video_frame(f: &video::h264d::Frame, place: gfx::Rect) -> bool {
    let mut w = abi::wire::W::new();
    for p in [&f.y, &f.u, &f.v] {
        w.u64(p.as_ptr() as u64).u32(p.len() as u32);
    }
    w.u32(f.stride as u32).u32(f.crop_x as u32).u32(f.crop_y as u32).u32(f.width as u32).u32(f.height as u32).u32(f.bt709 as u32 | (f.full_range as u32) << 1);
    w.u32(place.x as u32).u32(place.y as u32).u32(place.w as u32).u32(place.h as u32);
    sys(call::VIDEO_FRAME, w.0.as_ptr() as u64, w.0.len() as u64, 0).0 == 0
}

/// No video picture in the window any more.
pub fn video_off() {
    sys(call::VIDEO_OFF, 0, 0, 0);
}

/// The window fills the main screen (a video full screen), or not.
pub fn fullscreen(on: bool) {
    sys(call::FULLSCREEN, on as u64, 0, 0);
}

/// Ring, as an alarm does: the reminder notice with its chime until it's dismissed.
pub fn ring(text: &str) {
    sys(call::RING, text.as_ptr() as u64, text.len() as u64, 0);
}

/// Something was just deleted: the notice says so with Undo beside it (`App::undo`).
pub fn offer_undo(text: &str) {
    sys(call::OFFER_UNDO, text.as_ptr() as u64, text.len() as u64, 0);
}

/// What the window's title says (a document's name; "" for the app's own name).
pub fn title(text: &str) {
    sys(call::TITLE, text.as_ptr() as u64, text.len() as u64, 0);
}

/// Something being read or worked on, for the desktop's "carry on" cards.
pub fn recent(name: &str, size: u64, title: &str) {
    let mut w = abi::wire::W::new();
    w.str(name).u64(size).str(title);
    sys(call::RECENT, w.0.as_ptr() as u64, w.0.len() as u64, 0);
}

/// A window's inside before the app draws in it, as the desktop paints it for its own apps
/// (an app that leaves some of it alone shows this there).
const WINDOW_BG: u32 = gfx::rgb(251, 251, 253);

/// Wait for the next thing that happens in the window.
pub fn next_event() -> Event {
    let mut e = Event::default();
    sys(call::EVENT, &mut e as *mut Event as u64, 0, 0);
    EVENT_TICKS.store(e.t as u64, Relaxed);
    e
}

static EVENT_TICKS: AtomicU64 = AtomicU64::new(0);

/// Theos's ticks when the last thing that happened in the window happened (not when the
/// app got to it): for telling a double-click, whatever the app was busy with in between.
pub fn event_ticks() -> u64 {
    EVENT_TICKS.load(Relaxed)
}

/// The picture into the window.
pub fn present(c: &gfx::Canvas) {
    sys(call::PIXELS, c.px.as_ptr() as u64, c.w as u64, c.h as u64);
}

/// Where the program starts (`main!` makes the first function, which hands over to this):
/// what it was started for, the clock, the look chosen in Settings and the cores noted; then
/// `make` gives the app, which runs for the rest of its life.
pub fn start<A: App>(arg: u64, per_us: u64, threads: u64, make: impl FnOnce() -> A) -> ! {
    ARG.store(arg, Relaxed);
    PER_US.store(per_us.max(1), Relaxed);
    THREADS.store(threads.max(1), Relaxed);
    math::par::set_runner(parallel, threads.max(1) as usize);
    let (accent, bold) = sys(call::LOOK, 0, 0, 0);
    gfx::set_accent(Some(accent as u32));
    gfx::set_bold_all(bold != 0);
    run(make())
}

/// The app's whole life: what happens in its window passed on to it, and its picture
/// drawn again whenever it says so.
pub fn run(mut app: impl App) -> ! {
    let mut c = gfx::Canvas::new(1, 1);
    let mut r = gfx::Rect::new(0, 0, 0, 0);
    // (An app that draws only through its canvas's calls can be drawn at the screen's own
    // pixels: Theos is told so, and sends the scale with the size.)
    if app.native() {
        NATIVE.store(true, Relaxed);
        status_bits(0);
    }
    // The scroll bar being dragged: where in it it was grabbed.
    let mut grab: Option<i32> = None;
    loop {
        let e = next_event();
        // The scroll bar takes presses on it, and drags that began there.
        if let Some((area, max, scroll)) = app.scroll_info(r).filter(|s| s.1 > 0) {
            let bar = match e.kind {
                event::PRESS if e.c == 1 && scrollbar::hit(area).contains(e.a, e.b) => {
                    let (v, g) = scrollbar::press(area, max, scroll, e.b);
                    grab = Some(g);
                    Some(v)
                }
                event::MOVE if grab.is_some() && e.c != 0 => Some(scrollbar::drag_to(area, max, e.b, grab.unwrap())),
                event::RELEASE if grab.is_some() => {
                    grab = None;
                    Some(scroll)
                }
                _ => None,
            };
            if let Some(v) = bar {
                app.set_scroll(v);
                c.reset_clip();
                c.fill_rect(0, 0, r.w, r.h, WINDOW_BG);
                app.draw(&mut c, r);
                scrollbar::draw(&mut c, area, max, v);
                present(&c);
                continue;
            }
        }
        let redraw = match e.kind {
            event::SIZE => {
                r = gfx::Rect::new(0, 0, e.a, e.b);
                // (At a larger text size, laid out in `r` and drawn at the screen's pixels.)
                let sc = e.c.max(2) as usize;
                let (w, h) = (e.a.max(1) as usize, e.b.max(1) as usize);
                c = if sc == 2 { gfx::Canvas::new(w, h) } else { gfx::Canvas::with_scale((w * sc + 1) / 2, (h * sc + 1) / 2, sc as u32) };
                true
            }
            event::PRESS => app.press(e.a, e.b, r, e.c == 2),
            event::MOVE if e.c == 0 => app.hover(e.a, e.b, r),
            event::MOUSE => app.mouse(e.a, e.b, e.c as u8, (e.c >> 8) as u8, r),
            event::MOVE => app.drag(e.a, e.b, r),
            event::RELEASE => app.release(e.a, e.b, r),
            event::KEY => match app.key(e.a as u8, r) {
                Some(redraw) => redraw,
                None => {
                    sys(call::PASS, e.a as u64, 0, 0);
                    false
                }
            },
            event::WHEEL => app.wheel_at(e.a, e.b, e.c, r),
            event::FRAME => app.frame(e.a as u64, r),
            event::FOCUS => app.focus(e.a != 0),
            event::SCREEN => app.screen((e.a >= 0).then_some((e.a, e.b)), e.c != 0),
            event::CLICK => app.click(e.a, e.b),
            event::HOTKEY => app.hotkey(e.a),
            event::CHANGED => app.changed(),
            event::OPEN => match take_open() {
                Some(o) => app.open(o),
                None => false,
            },
            event::CLOSE => {
                app.closing();
                exit("");
            }
            event::UNDO => app.undo(),
            event::MEDIA => app.media(e.a),
            event::TEST => go_wrong(e.a),
            _ => false,
        };
        if redraw && r.w > 0 {
            c.reset_clip();
            c.fill_rect(0, 0, r.w, r.h, WINDOW_BG);
            app.draw(&mut c, r);
            if let Some((area, max, scroll)) = app.scroll_info(r).filter(|s| s.1 > 0) {
                c.reset_clip();
                scrollbar::draw(&mut c, area, max, scroll);
            }
            present(&c);
        }
    }
}

/// Go wrong on purpose (`event::TEST`): for trying that Theos stops this app and nothing else.
fn go_wrong(how: i32) -> bool {
    use core::hint::black_box;
    match how {
        0 => panic!("fail test asked for on the boot command line"),
        1 => {
            let nowhere = black_box(8usize) as *const u64;
            let v = unsafe { core::ptr::read_volatile(nowhere) };
            log(&alloc::format!("fail test: read {:#x} where nothing should be", v));
        }
        2 => loop {
            core::hint::spin_loop();
        },
        3 => {
            // (The kernel's own code is here in every address space.)
            let kernel_word = black_box(0xFFFF_FFFF_8000_0000u64) as *mut u64;
            unsafe { core::ptr::write_volatile(kernel_word, 0) };
            log("fail test: wrote into Theos's own memory");
        }
        4 => {
            let mut all: alloc::vec::Vec<alloc::vec::Vec<u8>> = alloc::vec::Vec::new();
            loop {
                all.push(alloc::vec![1u8; 1 << 20]);
            }
        }
        5 => {
            // Interrupts off and the processor stopped: only Theos itself may.
            #[cfg(target_arch = "x86_64")]
            unsafe {
                core::arch::asm!("cli", "hlt")
            };
            #[cfg(target_arch = "aarch64")]
            unsafe {
                core::arch::asm!("msr daifset, #2", "wfi")
            };
            log("fail test: switched interrupts off");
        }
        6 => {
            fn deeper(n: u64) -> u64 {
                let pad = black_box([n; 64]);
                if n == u64::MAX { 0 } else { deeper(n + 1) + pad[0] }
            }
            log(&alloc::format!("fail test: went {} deep", deeper(0)));
        }
        8 => parallel(16, &|i| {
            if i == 5 {
                loop {
                    core::hint::spin_loop();
                }
            }
        }),
        9 => parallel(16, &|i| {
            if i == 9 {
                let nowhere = black_box(16usize) as *const u64;
                unsafe { core::ptr::read_volatile(nowhere) };
            }
        }),
        _ => {
            // A picture that isn't in its memory, then a call there isn't.
            sys(call::PIXELS, 0xFFFF_8000_0000_0000, 640, 480);
            sys(77, 1, 2, 3);
        }
    }
    false
}

/// Where the program starts: `main!(|| the app)` makes the first function Theos runs, which
/// never returns.
#[macro_export]
macro_rules! main {
    ($make:expr) => {
        #[no_mangle]
        pub extern "C" fn _start(arg: u64, per_us: u64, threads: u64) -> ! {
            $crate::start(arg, per_us, threads, $make)
        }
    };
}
