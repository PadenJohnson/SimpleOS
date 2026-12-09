//! What a separate Solon app is built with.
//!
//! An app is a program of its own, run by Solon's app engine (`src/user.rs`) in its own
//! address space, at the processor's lowest privilege, on whichever core is free. It can't
//! reach anything of Solon's; what it wants it asks for by a call (`src/appabi.rs`, part
//! of this crate as `abi`). This crate is those calls, and on top of them:
//!
//! - where a program starts, what a panic does (says why, then ends the app), and memory
//!   (`alloc` works: the heap is Solon's own allocator, `tlsf.rs`, over memory asked for a
//!   megabyte at a time, behind a lock since parts of shared work allocate too);
//! - Solon's own drawing, fonts and maths (`gfx`, `font`, `raster`, `math`: the kernel's
//!   files, built here), so an app draws exactly as the built-in apps do, at full speed in
//!   its own memory. The fonts aren't copied: they're read where Solon shows them;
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

/// A line for Solon's log, as the kernel's code writes one.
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

// Solon's own drawing, fonts and maths.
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
pub mod image;

use abi::{call, event, Event};

// ---- calls into Solon ----------------------------------------------------------------------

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

/// A line for Solon's log.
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
/// many cores Solon shares work over.
static ARG: AtomicU64 = AtomicU64::new(0);
static PER_US: AtomicU64 = AtomicU64::new(1);
static THREADS: AtomicU64 = AtomicU64::new(1);

/// What the app was started for (which game, for a program that is several).
pub fn arg() -> u64 {
    ARG.load(Relaxed)
}

/// A file in Solon storage (one its program may use): its contents, None if there's none.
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

/// A file in Solon storage written whole. False if it couldn't be.
pub fn write_file(name: &str, data: &[u8]) -> bool {
    sys4(call::WRITE, name.as_ptr() as u64, name.len() as u64, data.as_ptr() as u64, data.len() as u64).0 == 0
}

/// A frame (`App::frame`) that many of Solon's ticks from now (100 a second); 0: none.
pub fn frame_in(ticks: u64) {
    sys(call::FRAMES, ticks, 0, 0);
}

/// The fonts as Solon shows them (`abi::layout::FONTS`), for `font`.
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

/// The heap: Solon's own allocator, over memory asked for from Solon as it's needed.
struct Heap(spin::Mutex<tlsf::Tlsf>);

#[global_allocator]
static HEAP: Heap = Heap(spin::Mutex::new(tlsf::Tlsf::new()));

/// At least this much at a time.
const GROW: usize = 1 << 20;

impl Heap {
    /// More memory from Solon, enough for `size` bytes lined up to `align`. False: the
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

// ---- work on every core ---------------------------------------------------------------------

/// `f(0) .. f(n - 1)`, spread over every core Solon has, each in this app's memory; comes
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
    //! The kernel's shared work: here, parts on every core through Solon.

    pub type Task = alloc::boxed::Box<dyn FnOnce() + Send>;

    pub fn run(n: usize, f: &(dyn Fn(usize) + Sync)) {
        crate::parallel(n, f)
    }

    pub fn threads() -> usize {
        super::THREADS.load(core::sync::atomic::Ordering::Relaxed) as usize
    }

    /// A long job on a core of its own: not for an app (it's already alongside Solon, on a
    /// core of its own while it works): done where it's asked for instead.
    pub fn spawn(task: Task) -> Result<(), Task> {
        Err(task)
    }
}

pub mod hda {
    //! The kernel's sound for apps: the app's sound goes to the speakers while its window is
    //! the one in front and nothing else (music, a video) is playing.

    use crate::abi::call;
    use crate::sys;

    pub const GAMES: u32 = 5;

    pub fn available() -> bool {
        true
    }

    /// Something else is playing (or the window isn't in front): stay quiet.
    pub fn busy_for(_owner: u32) -> bool {
        sys(call::SOUND_ROOM, 0, 0, 0).0 == call::NONE
    }

    pub fn start(_owner: u32) {
        sys(call::SOUND_ROOM, 1, 0, 0);
    }

    pub fn stop(_owner: u32) {
        sys(call::SOUND_OFF, 0, 0, 0);
    }

    /// How many frames may be queued now.
    pub fn wanted(_owner: u32) -> usize {
        match sys(call::SOUND_ROOM, 0, 0, 0).0 {
            call::NONE => 0,
            n => n as usize,
        }
    }

    /// Interleaved stereo frames, after what's queued.
    pub fn queue(_owner: u32, pcm: &[i16]) {
        sys(call::SOUND, pcm.as_ptr() as u64, (pcm.len() / 2) as u64, 0);
    }
}

pub mod keys {
    //! The kernel's `keys` names, for an app: scancodes into keys (Solon does it: it knows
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
        /// All of it, as Solon keeps it (`abi::key`'s bits).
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
    /// The frame asked for with `frame_in` (`now`: Solon's ticks).
    fn frame(&mut self, _now: u64, _r: gfx::Rect) -> bool {
        false
    }
    /// The window came to the front, or another did.
    fn focus(&mut self, _front: bool) -> bool {
        false
    }
}

/// Wait for the next thing that happens in the window.
pub fn next_event() -> Event {
    let mut e = Event::default();
    sys(call::EVENT, &mut e as *mut Event as u64, 0, 0);
    e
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
    loop {
        let e = next_event();
        let redraw = match e.kind {
            event::SIZE => {
                r = gfx::Rect::new(0, 0, e.a, e.b);
                c = gfx::Canvas::new(e.a.max(1) as usize, e.b.max(1) as usize);
                true
            }
            event::PRESS => app.press(e.a, e.b, r, e.c == 2),
            event::MOVE => app.drag(e.a, e.b, r),
            event::RELEASE => app.release(e.a, e.b, r),
            event::KEY => match app.key(e.a as u8, r) {
                Some(redraw) => redraw,
                None => {
                    sys(call::PASS, e.a as u64, 0, 0);
                    false
                }
            },
            event::WHEEL => app.wheel(e.a, r),
            event::FRAME => app.frame(e.a as u64, r),
            event::FOCUS => app.focus(e.a != 0),
            event::TEST => go_wrong(e.a),
            _ => false,
        };
        if redraw && r.w > 0 {
            c.reset_clip();
            app.draw(&mut c, r);
            present(&c);
        }
    }
}

/// Go wrong on purpose (`event::TEST`): for trying that Solon stops this app and nothing else.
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
            let solons = black_box(0xFFFF_FFFF_8000_0000u64) as *mut u64;
            unsafe { core::ptr::write_volatile(solons, 0) };
            log("fail test: wrote into Solon's own memory");
        }
        4 => {
            let mut all: alloc::vec::Vec<alloc::vec::Vec<u8>> = alloc::vec::Vec::new();
            loop {
                all.push(alloc::vec![1u8; 1 << 20]);
            }
        }
        5 => {
            // Interrupts off and the processor stopped: only Solon itself may.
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

/// Where the program starts: `main!(|| the app)` makes the first function Solon runs, which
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
