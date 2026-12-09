//! The application layer: apps that run separately from Solon itself.
//!
//! Solon is one program (the kernel: the drivers, the file systems, the desktop and most
//! of its apps, calling each other directly), and that is what keeps it small and quick.
//! `guard` lets one of those apps fail without stopping the rest, but can't promise it:
//! a built-in app can still write over anything. This is the layer above, for apps that
//! are programs of their own:
//!
//! - **Its own memory.** An app gets an address space with only its own pages in it (its
//!   program, the memory it asks for, its stack). Solon's memory is in there too, as it must
//!   be for the processor to get back into Solon, but marked as Solon's alone: the
//!   processor refuses an app every address that isn't the app's own.
//! - **The processor's lowest privilege** (ring 3 on a PC, EL0 on ARM): no devices, no
//!   switching interrupts off, no stopping the processor.
//! - **Calls instead of reach.** What an app wants from Solon it asks for by a call
//!   (`appabi.rs`): the next thing that happened in its window, a list of things to draw, the
//!   width of some text, more memory. Solon checks every value before using it, and never
//!   follows a pointer an app hands it: it looks the address up in the app's own pages.
//! - **Turns.** An app runs when the desktop gives it a turn (`Hosted`), until it waits for
//!   something to happen or the turn's time is up, when the timer takes the processor back
//!   whatever the app is doing. A loop that never ends costs the desktop nothing but
//!   those turns.
//!
//! So whatever such an app does wrong (reads where nothing is, divides by zero, loops for
//! ever, asks for all the memory there is, tries Solon's own memory or a device) ends with
//! that app closed, a notice saying so, and every page it had handed back: the pages are
//! the address space's, not the app's to keep track of.
//!
//! An app draws into a picture Solon keeps for it; the desktop copies the last finished one
//! into the app's window. The app never sees the screen, other windows or other apps.
//!
//! The apps themselves are under `apps/`: built with the kernel (`build.rs`), each a small
//! program kept inside Solon's own file, started when its window opens. A built-in app's
//! source can be used as it is (the Calculator's is): `apps/sdk` gives it the same names to
//! draw and measure with, which there turn into calls.

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::alloc::Layout;

use crate::appabi::{call, event, key, layout, op, Event};
use crate::font::Face;
use crate::gfx::{rgb, Canvas, Rect, Size};
use crate::interrupts::{HZ, TICKS};

#[cfg(target_arch = "x86_64")]
use pc as arch;
#[cfg(target_arch = "aarch64")]
#[path = "arch/aarch64/user.rs"]
mod arch;

pub use arch::init;
#[cfg(target_arch = "aarch64")]
pub use arch::from_app;
#[cfg(target_arch = "x86_64")]
pub use pc::{calm, fault, gates, on_tick, trap_stack_top, USER_CS, USER_SS};

/// The separate apps' programs, built from `apps/` along with the kernel (`build.rs`).
pub mod programs {
    pub static CALCULATOR: &[u8] = include_bytes!(concat!(env!("SOLON_APPS"), "/calculator"));
}

const PAGE: u64 = 4096;
/// The most memory one app may have (pages): 64 MiB.
const SHARE: usize = 16 * 1024;
/// The longest one turn goes on (microseconds; the timer ends it at its next tick after).
const TURN_US: u64 = 6_000;
/// An app that hasn't taken what happened in its window for this long is closed (seconds).
const PATIENCE: u64 = crate::guard::PATIENCE;
/// The longest drawing list in one call (32-bit words) and the longest text (bytes).
const LIST_WORDS: u64 = 1 << 18;
const TEXT_BYTES: usize = 4096;
/// Positions and sizes in a drawing list are held to this (pixels either way).
const FAR: i32 = 16_384;

fn page_layout() -> Layout {
    Layout::from_size_align(PAGE as usize, PAGE as usize).unwrap()
}

/// A zeroed page of the kernel's heap (null: none left).
fn new_page() -> *mut u8 {
    unsafe { alloc::alloc::alloc_zeroed(page_layout()) }
}

fn free_page(p: *mut u8) {
    unsafe { alloc::alloc::dealloc(p, page_layout()) }
}

// ---- an app's memory -----------------------------------------------------------------------

/// An app's memory: its address space, and every page in it (where the app sees it, where
/// Solon does, and whether the app may write there). The pages are freed with it.
struct Memory {
    space: arch::Space,
    pages: BTreeMap<u64, (usize, bool)>,
}

impl Memory {
    fn new() -> Option<Memory> {
        Some(Memory { space: arch::Space::new()?, pages: BTreeMap::new() })
    }

    /// The page at `virt` (a new, empty one if there's none yet; one already there made
    /// writable if this asks for it), as Solon sees it.
    fn page(&mut self, virt: u64, write: bool, exec: bool) -> Option<*mut u8> {
        let virt = virt & !(PAGE - 1);
        if let Some(&(p, w)) = self.pages.get(&virt) {
            if write && !w {
                self.space.map(virt, p as *mut u8, true, exec).then_some(())?;
                self.pages.insert(virt, (p, true));
            }
            return Some(p as *mut u8);
        }
        if self.pages.len() >= SHARE {
            return None;
        }
        let p = new_page();
        if p.is_null() {
            return None;
        }
        if !self.space.map(virt, p, write, exec) {
            free_page(p);
            return None;
        }
        self.pages.insert(virt, (p as usize, write));
        Some(p)
    }

    /// Pages for all of `start..start + len`.
    fn range(&mut self, start: u64, len: u64, write: bool, exec: bool) -> bool {
        let mut v = start & !(PAGE - 1);
        while v < start + len {
            if self.page(v, write, exec).is_none() {
                return false;
            }
            v += PAGE;
        }
        true
    }

    /// Each piece of `addr..addr + len` as Solon sees it: (where, bytes), page by page.
    /// False if any of it isn't the app's (or, to write, isn't the app's to write).
    fn pieces(&self, addr: u64, len: usize, write: bool, mut f: impl FnMut(*mut u8, usize)) -> bool {
        let Some(end) = addr.checked_add(len as u64) else { return false };
        let mut at = addr;
        while at < end {
            let Some(&(p, w)) = self.pages.get(&(at & !(PAGE - 1))) else { return false };
            if write && !w {
                return false;
            }
            let off = (at & (PAGE - 1)) as usize;
            let n = (PAGE as usize - off).min((end - at) as usize);
            f((p + off) as *mut u8, n);
            at += n as u64;
        }
        true
    }

    /// A copy of `len` bytes of the app's memory at `addr`.
    fn read(&self, addr: u64, len: usize) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(len);
        self.pieces(addr, len, false, |p, n| out.extend_from_slice(unsafe { core::slice::from_raw_parts(p, n) })).then_some(out)
    }

    /// `data` into the app's memory at `addr`.
    fn write(&self, addr: u64, data: &[u8]) -> bool {
        // (Looked up first, so nothing is written if part of it isn't the app's.)
        if !self.pieces(addr, data.len(), true, |_, _| {}) {
            return false;
        }
        let mut done = 0;
        self.pieces(addr, data.len(), true, |p, n| {
            unsafe { core::ptr::copy_nonoverlapping(data[done..].as_ptr(), p, n) };
            done += n;
        })
    }

    fn kib(&self) -> usize {
        (self.pages.len() + self.space.tables()) * 4
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        // (Not while the processor is still using this address space.)
        self.space.leave();
        for &(p, _) in self.pages.values() {
            free_page(p as *mut u8);
        }
    }
}

// ---- a program's file ----------------------------------------------------------------------

/// Put a program (an ELF file: what `apps/` builds) into `mem`. Answers where it starts.
fn load(image: &[u8], mem: &mut Memory) -> Result<u64, &'static str> {
    let u16_at = |o: usize| image.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let u32_at = |o: usize| image.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let u64_at = |o: usize| image.get(o..o + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap()));
    let bad = "its program file is damaged";
    if image.get(..6) != Some(&[0x7F, b'E', b'L', b'F', 2, 1]) || u16_at(18) != Some(arch::MACHINE) {
        return Err("its program file isn't one for this kind of computer");
    }
    let (entry, phoff, phsize, phnum) = (u64_at(24).ok_or(bad)?, u64_at(32).ok_or(bad)? as usize, u16_at(54).ok_or(bad)?, u16_at(56).ok_or(bad)?);
    if phsize < 56 || phnum > 16 {
        return Err(bad);
    }
    for i in 0..phnum {
        let h = phoff.checked_add(i * phsize).ok_or(bad)?;
        if u32_at(h).ok_or(bad)? != 1 {
            continue; // (not a part to load)
        }
        let flags = u32_at(h + 4).ok_or(bad)?;
        let (off, vaddr, filesz, memsz) = (u64_at(h + 8).ok_or(bad)?, u64_at(h + 16).ok_or(bad)?, u64_at(h + 32).ok_or(bad)?, u64_at(h + 40).ok_or(bad)?);
        let end = vaddr.checked_add(memsz).ok_or(bad)?;
        if vaddr < layout::IMAGE || end > layout::IMAGE_END || filesz > memsz {
            return Err(bad);
        }
        let bytes = image.get(off as usize..off.checked_add(filesz).ok_or(bad)? as usize).ok_or(bad)?;
        if !mem.range(vaddr, memsz, flags & 2 != 0, flags & 1 != 0) {
            return Err("there wasn't the memory to start it");
        }
        // (Straight into the pages as Solon sees them: a part the app may not write is
        // written here all the same.)
        let mut done = 0;
        mem.pieces(vaddr, bytes.len(), false, |p, n| {
            unsafe { core::ptr::copy_nonoverlapping(bytes[done..].as_ptr(), p, n) };
            done += n;
            if flags & 1 != 0 {
                arch::code_written(p, n);
            }
        });
    }
    if !(layout::IMAGE..layout::IMAGE_END).contains(&entry) {
        return Err(bad);
    }
    Ok(entry)
}

// ---- a running app -------------------------------------------------------------------------

/// What a call leaves the app doing.
enum After {
    /// Carries on.
    Run,
    /// Waits for something to happen in its window.
    Wait,
    /// Is over.
    Stop,
}

/// A program running separately.
pub struct Process {
    name: &'static str,
    mem: Memory,
    regs: Box<arch::Regs>,
    /// Where the memory it has asked for ends.
    brk: u64,
    /// What has happened in its window that it hasn't taken yet.
    events: VecDeque<Event>,
    /// The tick it last came back to see what has happened (an app that doesn't for
    /// `PATIENCE` seconds has stopped answering).
    since: u64,
    /// It waits in `call::EVENT`: where it wants the event put.
    waiting: Option<u64>,
    /// The picture in its window, and the one it's drawing.
    front: Canvas,
    back: Canvas,
    /// The size its window's inside has, as it was last told.
    size: (i32, i32),
    /// It has finished a picture at all; and one since the desktop last asked.
    shown: bool,
    fresh: bool,
    /// Keys it had no use for.
    passed: Vec<u8>,
    /// Over: why ("" if it just finished).
    stopped: Option<String>,
    /// How much of Solon's heap was in use before this app was started (bytes; for the log).
    heap_before: usize,
    /// For the log: turns it has had, calls it has made, pictures it has finished, the
    /// time its turns took and how much of that was Solon serving its calls (us).
    turns: u64,
    calls: u64,
    pictures: u64,
    ran_us: u64,
    served_us: u64,
}

impl Process {
    /// Start `image` (an ELF program) as `name`, its window's inside `w` by `h` pixels.
    pub fn start(name: &'static str, image: &[u8], w: i32, h: i32) -> Result<Process, &'static str> {
        let none = "there wasn't the memory to start it";
        let heap_before = crate::memory::heap_use().1;
        let mut mem = Memory::new().ok_or(none)?;
        let entry = load(image, &mut mem)?;
        if !mem.range(layout::STACK_TOP - layout::STACK, layout::STACK, true, false) {
            return Err(none);
        }
        // Solon's page for ending a turn, where the processor needs one (PCs): the app runs
        // into it when the timer says so.
        if !arch::TURN_CODE.is_empty() {
            let turn = mem.page(layout::TURN, false, true).ok_or(none)?;
            unsafe { core::ptr::copy_nonoverlapping(arch::TURN_CODE.as_ptr(), turn, arch::TURN_CODE.len()) };
            arch::code_written(turn, arch::TURN_CODE.len());
        }
        let regs = arch::Regs::new(entry, layout::STACK_TOP);
        let mut p = Process {
            name,
            mem,
            regs,
            brk: layout::HEAP,
            events: VecDeque::new(),
            since: TICKS.load(core::sync::atomic::Ordering::Relaxed),
            waiting: None,
            front: Canvas::new(1, 1),
            back: Canvas::new(1, 1),
            size: (0, 0),
            shown: false,
            fresh: false,
            passed: Vec::new(),
            stopped: None,
            heap_before,
            turns: 0,
            calls: 0,
            pictures: 0,
            ran_us: 0,
            served_us: 0,
        };
        p.resize(w, h);
        kprintln!("user: {} started: its own address space, {} KiB so far", name, p.mem.kib());
        Ok(p)
    }

    /// Something happened in its window.
    pub fn post(&mut self, e: Event) {
        if self.events.len() >= 256 {
            return; // (it isn't taking them: `pump` will say so soon enough)
        }
        if self.waiting.is_some() && self.events.is_empty() {
            // (It was waiting for this: its patience starts from now.)
            self.since = TICKS.load(core::sync::atomic::Ordering::Relaxed);
        }
        self.events.push_back(e);
    }

    /// Its window's inside is `w` by `h`: told once for each size.
    pub fn resize(&mut self, w: i32, h: i32) {
        let (w, h) = (w.clamp(1, 8192), h.clamp(1, 8192));
        let last = self.events.iter().rev().find(|e| e.kind == event::SIZE).map_or(self.size, |e| (e.a, e.b));
        if last != (w, h) {
            self.post(Event { kind: event::SIZE, a: w, b: h });
        }
    }

    fn stop(&mut self, why: String) -> After {
        self.stopped = Some(why);
        After::Stop
    }

    /// Hand the app an event it asked for at `at`.
    fn give(&mut self, at: u64, e: Event) -> After {
        let mut raw = [0u8; 12];
        raw[..4].copy_from_slice(&e.kind.to_le_bytes());
        raw[4..8].copy_from_slice(&e.a.to_le_bytes());
        raw[8..].copy_from_slice(&e.b.to_le_bytes());
        if !self.mem.write(at, &raw) {
            return self.stop(format!("it asked for what happened to be put at {:#x}, which isn't its memory", at));
        }
        if e.kind == event::SIZE {
            self.size = (e.a, e.b);
            if (self.back.w as i32, self.back.h as i32) != self.size {
                self.back = Canvas::new(e.a as usize, e.b as usize);
            }
        }
        self.since = TICKS.load(core::sync::atomic::Ordering::Relaxed);
        self.regs.answer(e.kind as u64);
        After::Run
    }

    /// Text the app points at (None: not its memory, too long, or not text).
    fn text(&self, addr: u64, len: u64) -> Option<String> {
        if len as usize > TEXT_BYTES {
            return None;
        }
        String::from_utf8(self.mem.read(addr, len as usize)?).ok()
    }

    /// One call from the app.
    fn call(&mut self) -> After {
        let (n, a, b, c) = (self.regs.number(), self.regs.arg(0), self.regs.arg(1), self.regs.arg(2));
        match n {
            call::EXIT => {
                let why = if a == 0 { String::new() } else { self.text(b, c).filter(|t| !t.is_empty()).unwrap_or_else(|| format!("it gave up (code {})", a)) };
                return self.stop(why);
            }
            call::LOG => {
                if let Some(t) = self.text(a, b) {
                    kprintln!("{}: {}", self.name, t);
                }
                self.regs.answer(0);
            }
            call::GROW => {
                let bytes = a.min(layout::HEAP_END).div_ceil(PAGE) * PAGE;
                let ok = bytes > 0 && self.brk + bytes <= layout::HEAP_END && self.mem.range(self.brk, bytes, true, false);
                self.regs.answer(if ok { self.brk } else { 0 });
                if ok {
                    self.brk += bytes;
                }
            }
            call::EVENT => {
                return match self.events.pop_front() {
                    Some(e) => self.give(a, e),
                    None => {
                        self.waiting = Some(a);
                        self.since = TICKS.load(core::sync::atomic::Ordering::Relaxed);
                        After::Wait
                    }
                };
            }
            call::DRAW => return self.draw(a, b),
            call::PRESENT => {
                core::mem::swap(&mut self.front, &mut self.back);
                if (self.back.w as i32, self.back.h as i32) != self.size {
                    self.back = Canvas::new(self.size.0 as usize, self.size.1 as usize);
                }
                self.shown = true;
                self.fresh = true;
                self.pictures += 1;
                self.regs.answer(0);
            }
            call::MEASURE => {
                let Some(t) = self.text(a, b) else { return self.stop(String::from("it asked how wide some text is that isn't in its memory, or isn't text")) };
                let w = if c & call::STYLE != 0 { crate::gfx::text_width(&t, size_of(c as u32 & 0xFF), c >> 8 & 1 != 0) } else { crate::font::width(&t, face_of(c as u32 & 0xFF), px_of(c as u32 >> 8)) };
                self.regs.answer(w as i64 as u64);
            }
            call::KEY => {
                let mut keys = crate::keys::Keys::from_bits(b);
                let k = keys.feed(a as u8);
                self.regs.answer2(key_code(k), keys.bits());
            }
            call::COPY => {
                if let Some(t) = self.text(a, b) {
                    crate::keys::copy(&t);
                }
                self.regs.answer(0);
            }
            call::PASTE => {
                let t = crate::keys::paste();
                let mut n = t.len().min(b as usize);
                while !t.is_char_boundary(n) {
                    n -= 1;
                }
                if !self.mem.write(a, &t.as_bytes()[..n]) {
                    return self.stop(String::from("it asked for the clipboard to be put where it has no memory"));
                }
                self.regs.answer(t.len() as u64);
            }
            call::TICKS => self.regs.answer(TICKS.load(core::sync::atomic::Ordering::Relaxed)),
            call::PASS => {
                if self.passed.len() < 64 {
                    self.passed.push(a as u8);
                }
                self.regs.answer(0);
            }
            other => return self.stop(format!("it asked Solon for something there isn't (call {})", other)),
        }
        After::Run
    }

    /// A list of drawing steps, done on the picture the app is drawing.
    fn draw(&mut self, list: u64, words: u64) -> After {
        let bad = |p: &mut Process, what: &str| p.stop(format!("it gave Solon a drawing list {}", what));
        if words > LIST_WORDS {
            return bad(self, "longer than any may be");
        }
        let Some(raw) = self.mem.read(list, words as usize * 4) else { return bad(self, "that isn't in its memory") };
        let w: Vec<u32> = raw.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect();
        let pos = |v: u32| (v as i32).clamp(-FAR, FAR);
        let len = |v: u32| (v as i32).clamp(0, FAR);
        let colour = |v: u32| v & 0x00FF_FFFF;
        let c = &mut self.back;
        let (mut i, mut last) = (0usize, 0i32);
        let mut wrong = None;
        while i < w.len() {
            let step = w[i];
            let fixed = match step {
                op::FILL => 5,
                op::ROUND => 6,
                op::SHADOW => 7,
                op::BLEND => 4,
                op::TEXT | op::TEXT_FACE => 5,
                _ => {
                    wrong = Some("with a step in it Solon doesn't know");
                    break;
                }
            };
            let Some(v) = w.get(i + 1..i + 1 + fixed) else {
                wrong = Some("that stops in the middle of a step");
                break;
            };
            i += 1 + fixed;
            match step {
                op::FILL => c.fill_rect(pos(v[0]), pos(v[1]), len(v[2]), len(v[3]), colour(v[4])),
                op::ROUND => c.round_rect(pos(v[0]), pos(v[1]), len(v[2]), len(v[3]), len(v[4]).min(1024), colour(v[5])),
                op::SHADOW => c.shadow(pos(v[0]), pos(v[1]), len(v[2]), len(v[3]), len(v[4]).min(1024), len(v[5]).clamp(1, 64), v[6].min(255)),
                op::BLEND => c.blend(pos(v[0]), pos(v[1]), colour(v[2]), v[3].min(255)),
                _ => {
                    let n = v[4] as usize;
                    let Some(body) = (n <= TEXT_BYTES).then(|| w.get(i..i + n.div_ceil(4))).flatten() else {
                        wrong = Some("with text in it that runs past its end");
                        break;
                    };
                    i += n.div_ceil(4);
                    let bytes: Vec<u8> = body.iter().flat_map(|x| x.to_le_bytes()).take(n).collect();
                    let Ok(t) = core::str::from_utf8(&bytes) else {
                        wrong = Some("with text in it that isn't text");
                        break;
                    };
                    last = if step == op::TEXT {
                        c.text(pos(v[0]), pos(v[1]), t, size_of(v[2] & 0xFF), v[2] >> 8 & 1 != 0, colour(v[3]))
                    } else {
                        c.text_face((v[0] as i32).clamp(-FAR * 64, FAR * 64), pos(v[1]), t, face_of(v[2] & 0xFF), px_of(v[2] >> 8), colour(v[3]))
                    };
                }
            }
        }
        if let Some(what) = wrong {
            return bad(self, what);
        }
        self.regs.answer(last as i64 as u64);
        After::Run
    }

    /// Give the app a turn: it runs until it waits for something to happen, its time is up
    /// (the timer's next tick after `TURN_US`), or it's over.
    pub fn pump(&mut self) {
        if self.stopped.is_some() {
            return;
        }
        if let Some(at) = self.waiting {
            let Some(e) = self.events.pop_front() else { return };
            self.waiting = None;
            if !matches!(self.give(at, e), After::Run) {
                return self.ended();
            }
        }
        let began = crate::cpu::now_us();
        let until = began + TURN_US;
        self.turns += 1;
        self.mem.space.enter();
        loop {
            let after = match arch::run(&mut self.regs, until) {
                arch::Left::Call => {
                    self.calls += 1;
                    let t = crate::cpu::now_us();
                    let after = self.call();
                    self.served_us += crate::cpu::now_us() - t;
                    after
                }
                arch::Left::TimeUp => After::Wait,
                arch::Left::Fault(why) => self.stop(why),
            };
            match after {
                After::Run if crate::cpu::now_us() < until => {}
                After::Stop => break,
                _ => break,
            }
        }
        self.mem.space.leave();
        self.ran_us += crate::cpu::now_us() - began;
        // Too long without coming back to see what has happened in its window (a loop
        // that never ends, most likely): it has stopped answering.
        let now = TICKS.load(core::sync::atomic::Ordering::Relaxed);
        if self.stopped.is_none() && self.waiting.is_none() && now > self.since + PATIENCE * HZ {
            self.stopped = Some(format!("it didn't answer for {} seconds", PATIENCE));
        }
        if self.stopped.is_some() {
            self.ended();
        }
    }

    fn ended(&mut self) {
        match self.stopped.as_deref() {
            Some("") => kprintln!("user: {} finished", self.name),
            Some(why) => kprintln!("user: {} stopped: {}", self.name, why),
            None => {}
        }
    }

    /// It has something to get on with (so the desktop shouldn't sleep long).
    pub fn lively(&self) -> bool {
        self.stopped.is_none() && (self.waiting.is_none() || !self.events.is_empty())
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        kprintln!(
            "user: {} closed: {} KiB given back ({} turns, {} calls, {} pictures; {} ms in all, {} ms of it Solon drawing and answering for it)",
            self.name,
            self.mem.kib() + (self.front.px.len() + self.back.px.len()) / 256,
            self.turns,
            self.calls,
            self.pictures,
            self.ran_us / 1000,
            self.served_us / 1000
        );
    }
}

fn size_of(v: u32) -> Size {
    match v {
        0 => Size::Small,
        1 => Size::Medium,
        _ => Size::Large,
    }
}

fn face_of(v: u32) -> Face {
    match v {
        8 => Face::Math,
        v => Face::ALL[(v as usize).min(7)],
    }
}

fn px_of(v: u32) -> u16 {
    v.clamp(4, 400) as u16
}

/// A key as `call::KEY` answers it.
fn key_code(k: Option<crate::keys::Key>) -> u64 {
    use crate::keys::Key;
    let (kind, value) = match k {
        None => (key::NONE, 0),
        Some(Key::Char(c)) => (key::CHAR, c as u64),
        Some(Key::Enter) => (key::ENTER, 0),
        Some(Key::Backspace) => (key::BACKSPACE, 0),
        Some(Key::Delete) => (key::DELETE, 0),
        Some(Key::Tab) => (key::TAB, 0),
        Some(Key::Esc) => (key::ESC, 0),
        Some(Key::Left) => (key::LEFT, 0),
        Some(Key::Right) => (key::RIGHT, 0),
        Some(Key::Up) => (key::UP, 0),
        Some(Key::Down) => (key::DOWN, 0),
        Some(Key::Home) => (key::HOME, 0),
        Some(Key::End) => (key::END, 0),
        Some(Key::PageUp) => (key::PAGE_UP, 0),
        Some(Key::PageDown) => (key::PAGE_DOWN, 0),
        Some(Key::Ctrl(c)) => (key::CTRL, c as u64),
        Some(Key::F(n)) => (key::F, n as u64),
        Some(Key::Menu) => (key::MENU, 0),
    };
    kind << 32 | value
}

// ---- an app in a window, as the desktop sees it ----------------------------------------------

/// What a separate app's turn left for the desktop to do.
#[derive(Default)]
pub struct Turn {
    /// It finished a new picture: its window wants drawing.
    pub redraw: bool,
    /// Keys it had no use for (the desktop's own, then: Esc closes the window).
    pub passed: Vec<u8>,
    /// It's over: "" if it just finished, or why it was stopped.
    pub ended: Option<String>,
}

/// An app that runs separately, with the calls the desktop makes on its built-in apps: it
/// is started when its window is first drawn, told what happens there, given turns, and its
/// last finished picture copied into the window. Closing the window ends it.
pub struct Hosted {
    name: &'static str,
    image: &'static [u8],
    proc: Option<Process>,
    /// It couldn't be started, or stopped by itself: why, until the desktop has heard.
    ended: Option<String>,
    /// A way to go wrong on purpose, for trying this layer (`event::TEST`'s value).
    test: Option<i32>,
}

impl Hosted {
    pub const fn new(name: &'static str, image: &'static [u8]) -> Hosted {
        Hosted { name, image, proc: None, ended: None, test: None }
    }

    /// The app goes wrong on purpose the next time it has a turn (boot option "failtest").
    pub fn test(&mut self, how: i32) {
        self.test = Some(how);
    }

    /// Tell it something happened, and give it a turn straight away: what it does about it
    /// is usually done before this returns.
    fn tell(&mut self, e: Event) -> bool {
        // (Not started yet, its window never having been drawn: drawing it starts it.)
        let Some(p) = &mut self.proc else { return self.ended.is_none() };
        p.post(e);
        p.pump();
        core::mem::take(&mut p.fresh)
    }

    pub fn draw(&mut self, c: &mut Canvas, body: Rect) {
        if self.proc.is_none() && self.ended.is_none() {
            match Process::start(self.name, self.image, body.w, body.h) {
                Ok(p) => self.proc = Some(p),
                Err(why) => {
                    kprintln!("user: {} couldn't be started: {}", self.name, why);
                    self.ended = Some(String::from(why));
                }
            }
        }
        c.fill_rect(body.x, body.y, body.w, body.h, rgb(246, 247, 250));
        let Some(p) = &mut self.proc else { return };
        p.resize(body.w, body.h);
        if let Some(how) = self.test.take() {
            kprintln!("user: fail test: {} is asked to go wrong (kind {})", self.name, how);
            p.post(Event { kind: event::TEST, a: how, b: 0 });
        }
        if !p.shown || (p.front.w as i32, p.front.h as i32) != (body.w, body.h) {
            // (Its first picture, or one at the window's new size: usually within this turn.)
            p.pump();
        }
        if p.shown {
            c.blit(&p.front, body.x, body.y);
        }
        p.fresh = false;
    }

    pub fn on_press(&mut self, x: i32, y: i32, body: Rect) -> bool {
        self.tell(Event { kind: event::PRESS, a: x - body.x, b: y - body.y })
    }

    pub fn on_release(&mut self) -> bool {
        self.tell(Event { kind: event::RELEASE, a: 0, b: 0 })
    }

    /// A key. None: the app had no use for it (and said so within its turn).
    pub fn on_key(&mut self, sc: u8) -> Option<bool> {
        let redraw = self.tell(Event { kind: event::KEY, a: sc as i32, b: 0 });
        let p = self.proc.as_mut()?;
        if let Some(i) = p.passed.iter().position(|&k| k == sc) {
            p.passed.remove(i);
            return None;
        }
        Some(redraw)
    }

    /// Each tick: a turn if it has anything to get on with, and what came of it.
    pub fn tick(&mut self) -> Turn {
        let mut t = Turn { ended: self.ended.take(), ..Turn::default() };
        let Some(p) = &mut self.proc else { return t };
        if p.lively() {
            p.pump();
        }
        t.redraw = core::mem::take(&mut p.fresh);
        t.passed = core::mem::take(&mut p.passed);
        if let Some(why) = p.stopped.take() {
            t.ended = Some(why);
            self.end();
        }
        t
    }

    /// Its window was closed: the program ends, and its memory is Solon's again.
    pub fn closed(&mut self) {
        self.end();
        self.ended = None;
        self.test = None;
    }

    /// The program ends: everything it had goes back to Solon's heap.
    fn end(&mut self) {
        if let Some(p) = self.proc.take() {
            let before = p.heap_before;
            drop(p);
            let now = crate::memory::heap_use().1;
            kprintln!("user: Solon's heap holds {} KiB ({} KiB before {} was started)", now / 1024, before / 1024, self.name);
        }
    }

    /// It has something to get on with.
    pub fn lively(&self) -> bool {
        self.ended.is_some() || self.proc.as_ref().is_some_and(|p| p.lively() || p.stopped.is_some())
    }
}

// ---- PCs: ring 3 -----------------------------------------------------------------------------

#[cfg(target_arch = "x86_64")]
mod pc {
    //! An app on a PC runs in ring 3 with its own top-level page table: its own pages in
    //! the lower half, marked for ring 3, and the kernel's half the same in every one (the
    //! same lower tables), marked for ring 0 only. It comes back into Solon three ways,
    //! each onto a stack of Solon's the processor switches to by itself (the TSS's):
    //!
    //! - `int 0x80`, a call. Its registers are saved, and `run`, which let the app go,
    //!   returns into the kernel as it was: the call is then served by ordinary code.
    //! - An interrupt. The handler runs and goes back to the app, like any other. But the
    //!   timer's, once the app's turn is over, sends it back not to where it was but to a
    //!   page of Solon's in the app's space that holds one instruction, `int 0x81`:
    //!   that saves the app's registers just as a call does, and where it really was is
    //!   put back among them.
    //! - A fault (an address that isn't its own, an instruction it may not use, a
    //!   division by zero). The processor's exception handlers ask `fault` first: if it
    //!   happened in ring 3 it's the app's, and `run` returns saying so.

    use super::*;
    use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
    use x86_64::structures::idt::InterruptStackFrame;

    /// x86-64 in a program file's header.
    pub const MACHINE: usize = 0x3E;
    /// The page that ends a turn: `int 0x81`, then (never reached) a jump to itself.
    pub const TURN_CODE: [u8; 4] = [0xCD, 0x81, 0xEB, 0xFE];

    /// Ring 3's data and code segments in the GDT (`interrupts.rs` puts them there).
    pub const USER_SS: u16 = 0x28 | 3;
    pub const USER_CS: u16 = 0x30 | 3;

    /// The stack the processor switches to when something brings it out of ring 3.
    const TRAP_STACK: usize = 64 * 1024;
    static mut STACK: [u8; TRAP_STACK] = [0; TRAP_STACK];

    pub fn trap_stack_top() -> u64 {
        (&raw const STACK) as u64 + TRAP_STACK as u64
    }

    /// The kernel's stack pointer while an app runs, and where the app's registers go.
    static mut KRSP: u64 = 0;
    static mut CUR: u64 = 0;
    /// The kernel's own top-level page table (physical).
    static KERNEL_ROOT: AtomicU64 = AtomicU64::new(0);
    /// The processor can mark pages as not for running (EFER's NXE is on).
    static NX: AtomicBool = AtomicBool::new(false);
    /// When the app's turn is over (the time-stamp counter's microseconds), and where it
    /// was when the timer sent it to the turn page.
    static DEADLINE: AtomicU64 = AtomicU64::new(u64::MAX);
    static WAS_AT: AtomicU64 = AtomicU64::new(0);
    /// What the last fault in an app was: its name, the instruction, and the address it
    /// was after (page faults).
    static FAULT: spin::Mutex<(&'static str, u64, Option<u64>)> = spin::Mutex::new(("", 0, None));

    /// An app's registers while it isn't running: the general ones (rax, rbx, rcx, rdx,
    /// rsi, rdi, rbp, r8-r15), where it is, its flags and stack, and the floating-point and
    /// vector registers as FXSAVE keeps them. (The stubs below know these places.)
    #[repr(C, align(16))]
    pub struct Regs {
        g: [u64; 15],
        rip: u64,
        rflags: u64,
        rsp: u64,
        spare: [u64; 2],
        fx: [u8; 512],
    }

    impl Regs {
        pub fn new(entry: u64, stack_top: u64) -> Box<Regs> {
            let mut r = Box::new(Regs { g: [0; 15], rip: entry, rflags: 0x202, rsp: stack_top - 8, spare: [0; 2], fx: [0; 512] });
            // A clean floating-point state: the x87 control word and MXCSR at their defaults.
            r.fx[0..2].copy_from_slice(&0x037Fu16.to_le_bytes());
            r.fx[24..28].copy_from_slice(&0x1F80u32.to_le_bytes());
            r
        }
        pub fn number(&self) -> u64 {
            self.g[0]
        }
        pub fn arg(&self, i: usize) -> u64 {
            self.g[[5, 4, 3][i]]
        }
        pub fn answer(&mut self, a: u64) {
            self.g[0] = a;
        }
        pub fn answer2(&mut self, a: u64, b: u64) {
            self.g[0] = a;
            self.g[3] = b;
        }
    }

    /// Let the app run: the kernel's own registers are put by, the app's taken up, and the
    /// processor goes to ring 3. Returns when the app comes back (1: a call, 2: its turn is
    /// over, 3: a fault), as if this had been an ordinary call. Interrupts must be off.
    #[unsafe(naked)]
    unsafe extern "C" fn enter(regs: *mut Regs) -> u64 {
        core::arch::naked_asm!(
            "push rbx",
            "push rbp",
            "push r12",
            "push r13",
            "push r14",
            "push r15",
            "mov [rip + {krsp}], rsp",
            "mov [rip + {cur}], rdi",
            "fxrstor64 [rdi + 160]",
            "push {ss}",
            "push qword ptr [rdi + 136]",
            "push qword ptr [rdi + 128]",
            "push {cs}",
            "push qword ptr [rdi + 120]",
            "mov rax, [rdi]",
            "mov rbx, [rdi + 8]",
            "mov rcx, [rdi + 16]",
            "mov rdx, [rdi + 24]",
            "mov rsi, [rdi + 32]",
            "mov rbp, [rdi + 48]",
            "mov r8, [rdi + 56]",
            "mov r9, [rdi + 64]",
            "mov r10, [rdi + 72]",
            "mov r11, [rdi + 80]",
            "mov r12, [rdi + 88]",
            "mov r13, [rdi + 96]",
            "mov r14, [rdi + 104]",
            "mov r15, [rdi + 112]",
            "mov rdi, [rdi + 40]",
            "iretq",
            krsp = sym KRSP,
            cur = sym CUR,
            ss = const USER_SS as i32,
            cs = const USER_CS as i32,
        )
    }

    /// Where `int 0x80` and `int 0x81` arrive (on the trap stack, the processor's five
    /// words about where the app was on it): the app's registers saved, the kernel's
    /// stack taken up again, and `enter` returns.
    macro_rules! gate {
        ($name:ident, $left:literal) => {
            #[unsafe(naked)]
            unsafe extern "C" fn $name() {
                core::arch::naked_asm!(
                    "cld",
                    "push rax",
                    "mov rax, [rip + {cur}]",
                    "mov [rax + 8], rbx",
                    "mov [rax + 16], rcx",
                    "mov [rax + 24], rdx",
                    "mov [rax + 32], rsi",
                    "mov [rax + 40], rdi",
                    "mov [rax + 48], rbp",
                    "mov [rax + 56], r8",
                    "mov [rax + 64], r9",
                    "mov [rax + 72], r10",
                    "mov [rax + 80], r11",
                    "mov [rax + 88], r12",
                    "mov [rax + 96], r13",
                    "mov [rax + 104], r14",
                    "mov [rax + 112], r15",
                    "pop rbx",
                    "mov [rax], rbx",
                    "pop rbx",
                    "mov [rax + 120], rbx",
                    "pop rbx",
                    "pop rbx",
                    "mov [rax + 128], rbx",
                    "pop rbx",
                    "mov [rax + 136], rbx",
                    "fxsave64 [rax + 160]",
                    "mov rsp, [rip + {krsp}]",
                    "pop r15",
                    "pop r14",
                    "pop r13",
                    "pop r12",
                    "pop rbp",
                    "pop rbx",
                    concat!("mov eax, ", $left),
                    "ret",
                    krsp = sym KRSP,
                    cur = sym CUR,
                )
            }
        };
    }
    gate!(gate_call, "1");
    gate!(gate_turn, "2");

    /// From a fault's handler: the app's registers are left (it won't run again), the
    /// kernel's stack taken up, and `enter` returns 3.
    #[unsafe(naked)]
    unsafe extern "C" fn leave() -> ! {
        core::arch::naked_asm!(
            "cld",
            "mov rsp, [rip + {krsp}]",
            "pop r15",
            "pop r14",
            "pop r13",
            "pop r12",
            "pop rbp",
            "pop rbx",
            "mov eax, 3",
            "ret",
            krsp = sym KRSP,
        )
    }

    /// Part of a program was just written into memory: nothing to do on a PC (the
    /// processor keeps its caches in step by itself).
    pub fn code_written(_p: *mut u8, _n: usize) {}

    /// The addresses the IDT's entries 0x80 and 0x81 go to.
    pub fn gates() -> (u64, u64) {
        (gate_call as *const () as u64, gate_turn as *const () as u64)
    }

    pub fn init() {
        let (root, _) = x86_64::registers::control::Cr3::read();
        KERNEL_ROOT.store(root.start_address().as_u64(), SeqCst);
        // `int 0x80` is the only way in for a call: the processor's two faster
        // instructions for it (SYSCALL, SYSENTER) are switched off, so an app that uses
        // one faults instead of landing wherever the firmware left them pointing.
        let mut efer = x86_64::registers::model_specific::Msr::new(0xC000_0080);
        let v = unsafe { efer.read() };
        if v & 1 != 0 {
            unsafe { efer.write(v & !1) };
        }
        crate::interrupts::wrmsr_safe(0x174, 0);
        NX.store(v & (1 << 11) != 0, SeqCst);
    }

    /// From the handler of a floating-point trap that happened in Solon itself: if an app
    /// is being run and the processor still has floating-point settings that aren't
    /// Solon's (the app's: an interrupt came while it ran), Solon's own are put back.
    /// True: that was it, and the instruction can be done again.
    pub fn calm() -> bool {
        if DEADLINE.load(SeqCst) == u64::MAX {
            return false;
        }
        let mut now: u32 = 0;
        unsafe { core::arch::asm!("stmxcsr [{}]", in(reg) &mut now, options(nostack)) };
        if now & 0x1F80 == 0x1F80 {
            return false;
        }
        let ours: u32 = 0x1F80;
        unsafe { core::arch::asm!("ldmxcsr [{}]", in(reg) &ours, options(nostack, readonly)) };
        true
    }

    /// How an app came back.
    pub enum Left {
        Call,
        TimeUp,
        Fault(String),
    }

    /// The app runs until it calls, its turn is over (`until`, in `cpu::now_us`'s time) or
    /// it faults. Its address space must be the one in use (`Space::enter`).
    pub fn run(regs: &mut Regs, until: u64) -> Left {
        // (Only what the app may set in its flags: the arithmetic ones and the direction;
        // interrupts on.)
        regs.rflags = regs.rflags & 0xCD5 | 0x202;
        DEADLINE.store(until, SeqCst);
        x86_64::instructions::interrupts::disable();
        let how = unsafe { enter(regs) };
        // (The kernel's own floating-point settings, whatever the app chose for itself.)
        let mxcsr: u32 = 0x1F80;
        unsafe { core::arch::asm!("ldmxcsr [{}]", in(reg) &mxcsr, options(nostack, readonly)) };
        DEADLINE.store(u64::MAX, SeqCst);
        x86_64::instructions::interrupts::enable();
        match how {
            1 => Left::Call,
            2 => match WAS_AT.swap(0, SeqCst) {
                0 => Left::Fault(String::from("it jumped into a page of Solon's that isn't for it")),
                at => {
                    regs.rip = at;
                    Left::TimeUp
                }
            },
            _ => {
                let (what, at, addr) = *FAULT.lock();
                Left::Fault(match (what, addr) {
                    ("PAGE FAULT", Some(a)) if a >= 0xFFFF_8000_0000_0000 => format!("it tried to use Solon's own memory (at {:#x}, from its instruction at {:#x})", a, at),
                    ("PAGE FAULT", Some(a)) if (layout::STACK_TOP - layout::STACK - 0x10_0000..layout::STACK_TOP - layout::STACK).contains(&a) => format!("it ran out of stack (its instruction at {:#x})", at),
                    ("PAGE FAULT", Some(a)) => format!("it used memory that isn't its own (at {:#x}, from its instruction at {:#x})", a, at),
                    ("GENERAL PROTECTION FAULT", _) => format!("it tried something only Solon itself may do (its instruction at {:#x})", at),
                    ("DIVIDE BY ZERO", _) => format!("it divided by zero (its instruction at {:#x})", at),
                    ("INVALID INSTRUCTION", _) => format!("it ran into something that isn't an instruction (at {:#x})", at),
                    (what, _) => format!("the processor stopped it ({}, its instruction at {:#x})", what, at),
                })
            }
        }
    }

    /// From a processor exception's handler, first thing: if it happened in an app (ring
    /// 3) it's the app's alone, and this doesn't return: the app's turn ends with a fault.
    /// In Solon itself: returns, and the handler does what it always did.
    pub fn fault(frame: &InterruptStackFrame, what: &'static str, addr: Option<u64>) {
        if frame.code_segment.0 & 3 != 3 {
            return;
        }
        if let Some(mut f) = FAULT.try_lock() {
            *f = (what, frame.instruction_pointer.as_u64(), addr);
        }
        unsafe { leave() }
    }

    /// From the timer's interrupt. If it came while an app ran and the app's turn is over,
    /// the app goes on not where it was but at the turn page, whose one instruction
    /// brings it back into Solon. True if the tick came during an app.
    pub fn on_tick(frame: &mut InterruptStackFrame) -> bool {
        if frame.code_segment.0 & 3 != 3 {
            return false;
        }
        let at = frame.instruction_pointer.as_u64();
        if at & !0xFFF != layout::TURN && crate::cpu::now_us() >= DEADLINE.load(SeqCst) {
            WAS_AT.store(at, SeqCst);
            unsafe { frame.as_mut().update(|f| f.instruction_pointer = x86_64::VirtAddr::new(layout::TURN)) };
        }
        true
    }

    /// An address space: a top-level page table whose upper half is the kernel's, and the
    /// lower tables made for the app's pages.
    pub struct Space {
        root: *mut u64,
        tables: Vec<*mut u64>,
    }

    fn table_of(phys: u64) -> *mut u64 {
        (phys + crate::memory::hhdm()) as *mut u64
    }

    impl Space {
        pub fn new() -> Option<Space> {
            let root = new_page() as *mut u64;
            (!root.is_null()).then(|| Space { root, tables: alloc::vec![root] })
        }

        pub fn tables(&self) -> usize {
            self.tables.len()
        }

        /// Put `page` (4 KiB of the kernel's heap) at `virt` for the app: to read, to
        /// write too if `write`, to run if `exec`.
        pub fn map(&mut self, virt: u64, page: *mut u8, write: bool, exec: bool) -> bool {
            if virt >= 0x8000_0000_0000 {
                return false;
            }
            let mut table = self.root;
            for level in (1..4).rev() {
                let e = unsafe { table.add((virt >> (12 + 9 * level) & 511) as usize) };
                if unsafe { *e } & 1 == 0 {
                    let t = new_page() as *mut u64;
                    if t.is_null() {
                        return false;
                    }
                    self.tables.push(t);
                    // (Present, writable, for ring 3: the last table says what each page allows.)
                    unsafe { *e = crate::memory::phys_of(t) | 7 };
                }
                table = table_of(unsafe { *e } & 0x000F_FFFF_FFFF_F000);
            }
            let nx = if !exec && NX.load(SeqCst) { 1 << 63 } else { 0 };
            unsafe { *table.add((virt >> 12 & 511) as usize) = crate::memory::phys_of(page) | 5 | (write as u64) << 1 | nx };
            if self.current() {
                x86_64::instructions::tlb::flush(x86_64::VirtAddr::new(virt));
            }
            true
        }

        fn current(&self) -> bool {
            x86_64::registers::control::Cr3::read().0.start_address().as_u64() == crate::memory::phys_of(self.root)
        }

        /// The processor uses this address space from here on. The kernel's half is copied
        /// in as it is now (its lower tables are shared, so nothing in it differs).
        pub fn enter(&self) {
            let kernel = table_of(KERNEL_ROOT.load(SeqCst));
            unsafe {
                core::ptr::copy_nonoverlapping(kernel.add(256), self.root.add(256), 256);
                core::arch::asm!("mov cr3, {}", in(reg) crate::memory::phys_of(self.root), options(nostack, preserves_flags));
            }
        }

        /// The kernel's own address space again (if this one was in use). Anything the
        /// kernel added to its half meanwhile at the top level is taken along.
        pub fn leave(&self) {
            if !self.current() {
                return;
            }
            let kernel = table_of(KERNEL_ROOT.load(SeqCst));
            unsafe {
                for i in 256..512 {
                    if *kernel.add(i) == 0 && *self.root.add(i) != 0 {
                        *kernel.add(i) = *self.root.add(i);
                    }
                }
                core::arch::asm!("mov cr3, {}", in(reg) KERNEL_ROOT.load(SeqCst), options(nostack, preserves_flags));
            }
        }
    }

    impl Drop for Space {
        fn drop(&mut self) {
            self.leave();
            for &t in &self.tables {
                free_page(t as *mut u8);
            }
        }
    }
}
