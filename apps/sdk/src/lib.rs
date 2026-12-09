//! What a separate Solon app is built with.
//!
//! An app is a program of its own, run by the kernel's application layer (`src/user.rs`) in
//! its own address space, at the processor's lowest privilege. It can't reach anything of
//! Solon's; what it wants it asks for by a call (`src/appabi.rs`, part of this crate as
//! `abi`). This crate is those calls, and on top of them:
//!
//! - where a program starts, what a panic does (says why, then ends the app), and memory
//!   (`alloc` works: the heap is the kernel's own allocator, `tlsf.rs`, over memory asked
//!   for from Solon a megabyte at a time);
//! - `gfx`, `font` and `keys`: the names Solon's built-in apps draw, measure and read keys
//!   with, so a built-in app's source builds here as it is. `gfx::Canvas` doesn't hold
//!   pixels: it's a list of drawing steps, sent to Solon in one call when it's long, when
//!   a step's answer is wanted, or when the picture is finished;
//! - `App` and `main!`: an app as the desktop knows one (draw yourself, a click, a key),
//!   and the loop that waits for what happens in the window and passes it on.

#![no_std]

extern crate alloc;

#[path = "../../../src/appabi.rs"]
pub mod abi;
#[allow(dead_code)]
#[path = "../../../src/tlsf.rs"]
mod tlsf;

use abi::{call, event, Event};
use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;

// ---- calls into Solon ----------------------------------------------------------------------

/// A call: its number and three values; two answers.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub fn sys(n: u64, a: u64, b: u64, c: u64) -> (u64, u64) {
    let (r0, r1): (u64, u64);
    unsafe { core::arch::asm!("int 0x80", inlateout("rax") n => r0, in("rdi") a, in("rsi") b, inlateout("rdx") c => r1, options(nostack)) };
    (r0, r1)
}

#[cfg(target_arch = "aarch64")]
#[inline(always)]
pub fn sys(n: u64, a: u64, b: u64, c: u64) -> (u64, u64) {
    let (r0, r1): (u64, u64);
    unsafe { core::arch::asm!("svc 0", in("x8") n, inlateout("x0") a => r0, inlateout("x1") b => r1, in("x2") c, options(nostack)) };
    (r0, r1)
}

/// A line for Solon's log.
pub fn log(s: &str) {
    sys(call::LOG, s.as_ptr() as u64, s.len() as u64, 0);
}

/// End the app. `why`: what went wrong ("": nothing, it's just done).
pub fn exit(why: &str) -> ! {
    sys(call::EXIT, !why.is_empty() as u64, why.as_ptr() as u64, why.len() as u64);
    loop {}
}

/// Hundredths of a second since Solon started.
pub fn ticks() -> u64 {
    sys(call::TICKS, 0, 0, 0).0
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

/// The heap: the kernel's own allocator, over memory asked for from Solon as it's needed.
struct Heap(UnsafeCell<tlsf::Tlsf>);
// SAFETY: an app is one thread.
unsafe impl Sync for Heap {}

#[global_allocator]
static HEAP: Heap = Heap(UnsafeCell::new(tlsf::Tlsf::new()));

/// At least this much at a time.
const GROW: usize = 1 << 20;

impl Heap {
    /// More memory from Solon, enough for `size` bytes lined up to `align`. False: the
    /// app has had its share.
    unsafe fn grow(&self, size: usize, align: usize) -> bool {
        let want = (size.saturating_add(align).saturating_add(4096)).max(GROW).next_multiple_of(4096);
        let base = sys(call::GROW, want as u64, 0, 0).0;
        if base == 0 {
            return false;
        }
        unsafe { (*self.0.get()).add_region(base as *mut u8, want) };
        true
    }
}

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        unsafe {
            let p = (*self.0.get()).alloc(l.size(), l.align());
            if !p.is_null() || !self.grow(l.size(), l.align()) {
                return p;
            }
            (*self.0.get()).alloc(l.size(), l.align())
        }
    }

    unsafe fn dealloc(&self, p: *mut u8, _l: Layout) {
        unsafe { (*self.0.get()).dealloc(p) }
    }

    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        unsafe {
            let q = (*self.0.get()).realloc(p, l.size().min(new), new, l.align());
            if !q.is_null() || !self.grow(new, l.align()) {
                return q;
            }
            (*self.0.get()).realloc(p, l.size().min(new), new, l.align())
        }
    }
}

// ---- drawing -----------------------------------------------------------------------------------

pub mod gfx {
    //! The kernel's `gfx` names, for an app: colours, sizes, a rectangle, and a `Canvas`
    //! whose drawing is done by Solon.

    use crate::abi::{call, op};
    use alloc::string::String;
    use alloc::vec::Vec;

    pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
        (r as u32) << 16 | (g as u32) << 8 | b as u32
    }

    /// Linear mix: t = 0 gives `a`, t = 255 gives `b` (as the kernel's).
    pub fn mix(a: u32, b: u32, t: u32) -> u32 {
        let spread = |p: u32| {
            let p = p as u64;
            (p & 0xFF) | (p & 0xFF00) << 8 | (p & 0xFF_0000) << 16
        };
        let t = t.min(255) as u64;
        let v = spread(a) * (255 - t) + spread(b) * t;
        let q = ((v + 0x0001_0001_0001 + ((v >> 8) & 0x00FF_00FF_00FF)) >> 8) & 0x00FF_00FF_00FF;
        (q & 0xFF | (q >> 8) & 0xFF00 | (q >> 16) & 0xFF_0000) as u32
    }

    #[derive(Clone, Copy)]
    pub enum Size {
        Small,
        Medium,
        Large,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Rect {
        pub x: i32,
        pub y: i32,
        pub w: i32,
        pub h: i32,
    }

    impl Rect {
        pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
            Self { x, y, w, h }
        }
        pub fn contains(&self, px: i32, py: i32) -> bool {
            px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
        }
    }

    /// The width of the desktop's own text.
    pub fn text_width(s: &str, size: Size, bold: bool) -> i32 {
        crate::sys(call::MEASURE, s.as_ptr() as u64, s.len() as u64, call::STYLE | size as u64 | (bold as u64) << 8).0 as i32
    }

    /// Keep the end of a long text: "...DCIM / 100CANON".
    pub fn ellipsize_left(s: &str, max_px: i32, size: Size, bold: bool) -> String {
        if text_width(s, size, bold) <= max_px {
            return String::from(s);
        }
        let chars: Vec<char> = s.chars().collect();
        let dots = text_width("...", size, bold);
        for start in 0..chars.len() {
            let tail: String = chars[start..].iter().collect();
            if text_width(&tail, size, bold) + dots <= max_px {
                return String::from("...") + &tail;
            }
        }
        String::from("...")
    }

    /// The app's picture: drawing steps gathered here and done by Solon (`flush`).
    pub struct Canvas {
        pub w: usize,
        pub h: usize,
        list: Vec<u32>,
    }

    /// The list is sent when it gets this long (words).
    const FULL: usize = 16 * 1024;

    impl Canvas {
        pub fn new(w: usize, h: usize) -> Canvas {
            Canvas { w, h, list: Vec::new() }
        }

        fn step(&mut self, words: &[u32]) {
            if self.list.len() + words.len() > FULL {
                self.flush();
            }
            self.list.extend_from_slice(words);
        }

        fn words(&mut self, head: &[u32], s: &str) -> i32 {
            self.step(head);
            self.list.push(s.len() as u32);
            for part in s.as_bytes().chunks(4) {
                let mut w = [0u8; 4];
                w[..part.len()].copy_from_slice(part);
                self.list.push(u32::from_le_bytes(w));
            }
            self.flush()
        }

        /// Have Solon do the steps gathered so far. Answers what the last one answered.
        pub fn flush(&mut self) -> i32 {
            if self.list.is_empty() {
                return 0;
            }
            let r = crate::sys(call::DRAW, self.list.as_ptr() as u64, self.list.len() as u64, 0).0;
            self.list.clear();
            r as i32
        }

        /// The picture is finished: into the window with it.
        pub fn present(&mut self) {
            self.flush();
            crate::sys(call::PRESENT, 0, 0, 0);
        }

        pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
            self.step(&[op::FILL, x as u32, y as u32, w as u32, h as u32, c]);
        }

        pub fn round_rect(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, c: u32) {
            self.step(&[op::ROUND, x as u32, y as u32, w as u32, h as u32, r as u32, c]);
        }

        pub fn shadow(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, blur: i32, alpha: u32) {
            self.step(&[op::SHADOW, x as u32, y as u32, w as u32, h as u32, r as u32, blur as u32, alpha]);
        }

        pub fn blend(&mut self, x: i32, y: i32, c: u32, alpha: u32) {
            self.step(&[op::BLEND, x as u32, y as u32, c, alpha]);
        }

        /// Text with its top-left at (x, y). Returns the width drawn.
        pub fn text(&mut self, x: i32, y: i32, s: &str, size: Size, bold: bool, c: u32) -> i32 {
            self.words(&[op::TEXT, x as u32, y as u32, size as u32 | (bold as u32) << 8, c], s)
        }

        /// Text in any face and pixel size with its baseline at `base`, starting at `x64`
        /// (64ths of a pixel). Returns how far it went (64ths).
        pub fn text_face(&mut self, x64: i32, base: i32, s: &str, face: crate::font::Face, px: u16, c: u32) -> i32 {
            self.words(&[op::TEXT_FACE, x64 as u32, base as u32, face as u32 | (px as u32) << 8, c], s)
        }
    }
}

pub mod font {
    //! The kernel's `font` names, for an app.

    use crate::abi::call;

    /// The faces, in the kernel's order.
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
    pub enum Face {
        Sans,
        SansBold,
        SansItalic,
        SansBoldItalic,
        Serif,
        SerifBold,
        SerifItalic,
        SerifBoldItalic,
        /// Maths and arrows.
        Math,
    }

    /// Width of `s` in whole pixels (rounded up).
    pub fn width(s: &str, face: Face, px: u16) -> i32 {
        crate::sys(call::MEASURE, s.as_ptr() as u64, s.len() as u64, face as u64 | (px as u64) << 8).0 as i32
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

/// An app as the desktop knows its built-in ones. `r`: the window's inside, in the app's
/// own picture (its top left is (0, 0)).
pub trait App {
    /// Draw all of yourself.
    fn draw(&mut self, c: &mut gfx::Canvas, r: gfx::Rect);
    /// The button went down at (x, y). True: draw again.
    fn press(&mut self, _x: i32, _y: i32, _r: gfx::Rect) -> bool {
        false
    }
    /// The button came up. True: draw again.
    fn release(&mut self) -> bool {
        false
    }
    /// A key (its scancode). Some(true): draw again; None: no use for it (the desktop's).
    fn key(&mut self, _sc: u8) -> Option<bool> {
        None
    }
}

/// Wait for the next thing that happens in the window.
pub fn next_event() -> Event {
    let mut e = Event::default();
    sys(call::EVENT, &mut e as *mut Event as u64, 0, 0);
    e
}

/// The app's whole life: what happens in its window passed on to it, and its picture
/// drawn again whenever it says so.
pub fn run(mut app: impl App) -> ! {
    let mut c = gfx::Canvas::new(0, 0);
    let mut r = gfx::Rect::new(0, 0, 0, 0);
    loop {
        let e = next_event();
        let redraw = match e.kind {
            event::SIZE => {
                r = gfx::Rect::new(0, 0, e.a, e.b);
                c = gfx::Canvas::new(e.a as usize, e.b as usize);
                true
            }
            event::PRESS => app.press(e.a, e.b, r),
            event::RELEASE => app.release(),
            event::KEY => match app.key(e.a as u8) {
                Some(redraw) => redraw,
                None => {
                    sys(call::PASS, e.a as u64, 0, 0);
                    false
                }
            },
            event::TEST => go_wrong(e.a),
            _ => false,
        };
        if redraw && r.w > 0 {
            app.draw(&mut c, r);
            c.present();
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
        _ => {
            // A drawing list that isn't one, from memory that isn't the app's.
            sys(call::DRAW, 0xFFFF_8000_0000_0000, 1 << 16, 0);
            sys(77, 1, 2, 3);
        }
    }
    false
}

/// Where the program starts: `main!(the app)` makes the first function Solon runs, which
/// never returns.
#[macro_export]
macro_rules! main {
    ($app:expr) => {
        #[no_mangle]
        pub extern "C" fn _start() -> ! {
            $crate::run($app)
        }
    };
}
