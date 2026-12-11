//! The app engine: apps that run separately from Theos itself, alongside it.
//!
//! Theos is one program (the kernel: the drivers, the file systems, the desktop and most
//! of its apps, calling each other directly), and that is what keeps it small and quick.
//! `guard` lets one of those apps fail without stopping the rest, but can't promise it:
//! a built-in app can still write over anything. This is the layer above, for apps that
//! are programs of their own, and the engine that runs them:
//!
//! - **Its own memory.** An app gets an address space with only its own memory in it (its
//!   program, the memory it asks for, its stacks) and Theos's fonts to read. Theos's own
//!   memory is there too, as it must be for the processor to get back into Theos, but
//!   marked as Theos's alone.
//! - **The processor's lowest privilege** (ring 3 on a PC, EL0 on ARM): no devices, no
//!   switching interrupts off, no stopping the processor.
//! - **Calls instead of reach.** What an app wants from Theos it asks for by a call
//!   (`appabi.rs`). Theos checks every value, and never follows a pointer an app hands it:
//!   it looks the address up in the app's own memory.
//! - **Alongside, on the other cores.** An app's turn (from something happening in its
//!   window until it waits for the next thing) is handed to a free core, so a game drawing
//!   its picture never holds up the pointer, the sound or the desktop on the first core.
//!   Only a computer with one core runs apps there, in turns of a few milliseconds the
//!   timer ends.
//! - **All the cores for one app.** An app can split work into parts that every core takes
//!   a share of (`call::PARALLEL`), each part in the app's own memory, at its privilege.
//! - **What a program may do** is written down with it (`Program`): how much memory, which
//!   files.
//!
//! An app draws its picture itself, with the same drawing code the built-in apps use
//! (compiled into it), and hands it over finished (`call::PIXELS`); the desktop copies the
//! last one into the app's window. It never sees the screen, other windows or other apps.
//!
//! So whatever such an app does wrong (reads where nothing is, divides by zero, loops for
//! ever, asks for all the memory there is, tries Theos's own memory or a device) ends with
//! that app closed, a notice saying so, and all its memory handed back.
//!
//! The apps themselves are under `apps/`: built with the kernel (`build.rs`) and kept
//! inside Theos's own file, each started when its window opens.

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::alloc::Layout;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use spin::Mutex;

use crate::appabi::{call, event, key, layout, Event};
use crate::gfx::{Canvas, Rect};
use crate::interrupts::{HZ, TICKS};

#[cfg(target_arch = "x86_64")]
use pc as arch;
#[cfg(target_arch = "aarch64")]
#[path = "arch/aarch64/user.rs"]
mod arch;

pub use arch::{init, init_core};
#[cfg(target_arch = "aarch64")]
pub use arch::from_app;
#[cfg(target_arch = "x86_64")]
pub use pc::{calm, fault, gates, new_core, on_tick, stop_here, USER_CS, USER_SS, VEC_STOP};

// ---- the programs ------------------------------------------------------------------------------

/// A program that runs separately, and what it may do.
pub struct Program {
    /// For the log.
    pub name: &'static str,
    /// The program itself (an ELF file, built from `apps/`).
    pub image: &'static [u8],
    /// The most memory it may have (MiB).
    pub memory_mib: usize,
    /// The files in Theos storage it may read and write (in the storage's top folder).
    pub files: &'static [&'static str],
    /// Its own files (each person has their own: `people::own_file`).
    pub own_files: &'static [&'static str],
    /// What else it may do (`right`).
    pub rights: u32,
    /// The settings it may change (`call::CHANGE_SETTINGS`): their keys in Settings.txt.
    pub settings: &'static [&'static str],
    /// What its window shows before its first picture.
    pub background: u32,
}

/// What a program may do beyond its own window (`Program::rights`).
pub mod right {
    /// See the desktop's picture, the windows on it, the pointer and clicks.
    pub const SCREEN: u32 = 1;
    /// Hear the computer's own sound and the microphones.
    pub const SOUND_IN: u32 = 2;
    /// See the camera's pictures.
    pub const CAMERA: u32 = 4;
    /// Be told of Ctrl+Alt+R and Ctrl+Alt+P wherever they're pressed.
    pub const HOTKEYS: u32 = 8;
    /// Save big files into Videos > Recordings, a piece at a time.
    pub const VIDEOS: u32 = 16;
    /// Read and write the person's files: Theos storage, USB drives, phones and discs, and
    /// keep photos in Photos (through the first core, by handles: `wire`).
    pub const FILES: u32 = 32;
    /// Print: the printers there are, and pages sent to one of them.
    pub const PRINT: u32 = 64;
}

// (An app's video key is the overlay plane's: where the app paints it, the plane shows.)
const _: () = assert!(crate::appabi::VIDEO_KEY == crate::intel::OVERLAY_KEY);

/// The separate apps' programs, built from `apps/` along with the kernel (`build.rs`).
pub mod programs {
    use super::Program;
    use crate::gfx::rgb;

    pub static CALCULATOR: Program = Program {
        name: "Calculator",
        image: include_bytes!(concat!(env!("THEOS_APPS"), "/calculator")),
        memory_mib: 64,
        files: &[],
        own_files: &[],
        rights: 0,
        settings: &[],
        background: rgb(246, 247, 250),
    };

    /// Every game, one program: which one a window is, is what it's started for.
    pub static GAMES: Program = Program {
        name: "Games",
        image: include_bytes!(concat!(env!("THEOS_APPS"), "/games")),
        memory_mib: 1024,
        files: &["Games.txt"],
        own_files: &[],
        rights: 0,
        settings: &[],
        background: rgb(16, 18, 26),
    };

    /// The everyday tools: one program, started for one of them in each window.
    static TOOLS: &[u8] = include_bytes!(concat!(env!("THEOS_APPS"), "/tools"));

    const fn tool(name: &'static str, rights: u32, background: u32) -> Program {
        Program { name, image: TOOLS, memory_mib: 1024, files: &[], own_files: &[], rights, settings: &[], background }
    }

    pub static LAB: Program = tool("Experiments", 0, rgb(18, 20, 28));
    pub static GUIDE: Program = tool("Guide", 0, rgb(246, 247, 250));
    pub static MAIL: Program = tool("Mail", super::right::FILES, rgb(246, 247, 250));
    pub static CAMERA: Program = tool("Camera", super::right::CAMERA | super::right::FILES, rgb(20, 22, 26));
    pub static RECORDER: Program = tool("Voice Recorder", super::right::SOUND_IN | super::right::FILES, rgb(246, 247, 250));
    /// The Clock keeps the alarms in Clock.txt (the desktop rings them, the Clock closed or
    /// not); the Calendar, Notes and Contacts keep each person's own (the Calendar reads
    /// Contacts for the birthdays).
    pub static CLOCK: Program = Program { name: "Clock", image: TOOLS, memory_mib: 256, files: &["Clock.txt"], own_files: &[], rights: 0, settings: &[], background: rgb(246, 247, 250) };
    pub static CALENDAR: Program = Program { name: "Calendar", image: TOOLS, memory_mib: 256, files: &[], own_files: &["Calendar.txt", "Contacts.vcf"], rights: 0, settings: &[], background: rgb(246, 247, 250) };
    pub static NOTES: Program = Program { name: "Notes", image: TOOLS, memory_mib: 256, files: &[], own_files: &["Notes.txt"], rights: 0, settings: &[], background: rgb(246, 247, 250) };
    /// Photo Frame: the screensaver's and the photo frame's four choices, which it may change.
    pub static PHOTO_FRAME: Program = Program { name: "Photo Frame", image: TOOLS, memory_mib: 256, files: &[], own_files: &[], rights: super::right::FILES, settings: &["saver", "saver_wait", "slide_time", "shuffle"], background: rgb(246, 247, 250) };
    pub static CONTACTS: Program = Program { name: "Contacts", image: TOOLS, memory_mib: 256, files: &[], own_files: &["Contacts.vcf"], rights: 0, settings: &[], background: rgb(246, 247, 250) };

    /// Music and the media editors: one program, started for one of them in each window.
    static MEDIA: &[u8] = include_bytes!(concat!(env!("THEOS_APPS"), "/media"));

    pub static MUSIC: Program = Program { name: "Music", image: MEDIA, memory_mib: 2048, files: &[], own_files: &["Playlists.txt"], rights: super::right::FILES, settings: &[], background: rgb(24, 26, 32) };
    pub static SOUND_EDITOR: Program = Program { name: "Sound Editor", image: MEDIA, memory_mib: 2048, files: &[], own_files: &[], rights: super::right::FILES, settings: &[], background: rgb(24, 26, 32) };
    pub static VIDEO_EDITOR: Program = Program { name: "Video Editor", image: MEDIA, memory_mib: 4096, files: &[], own_files: &[], rights: super::right::FILES, settings: &[], background: rgb(36, 39, 44) };
    /// Videos: where each video was stopped is each person's own.
    pub static VIDEOS: Program = Program { name: "Videos", image: MEDIA, memory_mib: 4096, files: &[], own_files: &["Videos.txt"], rights: super::right::FILES, settings: &[], background: rgb(24, 26, 30) };
    /// Photos: favourites are each person's own, albums and when photos were taken
    /// everyone's; People.txt says whether "My picture" is offered.
    pub static PHOTOS: Program = Program { name: "Photos", image: MEDIA, memory_mib: 4096, files: &["Albums.txt", "PhotoDates.txt", "People.txt"], own_files: &["Favorites.txt"], rights: super::right::FILES | super::right::PRINT, settings: &[], background: rgb(250, 250, 252) };

    /// The 3D Viewer and the 3D Editor: one program, started for one of them in each window.
    static MODELS: &[u8] = include_bytes!(concat!(env!("THEOS_APPS"), "/models"));

    pub static VIEWER3D: Program = Program { name: "3D Viewer", image: MODELS, memory_mib: 4096, files: &[], own_files: &[], rights: super::right::FILES, settings: &[], background: rgb(246, 247, 250) };
    pub static EDITOR3D: Program = Program { name: "3D Editor", image: MODELS, memory_mib: 4096, files: &[], own_files: &[], rights: super::right::FILES, settings: &[], background: rgb(43, 45, 50) };

    /// The document and reading apps: one program, started for one of them in each window.
    static DOCS: &[u8] = include_bytes!(concat!(env!("THEOS_APPS"), "/docs"));

    const fn doc(name: &'static str, own_files: &'static [&'static str], background: u32) -> Program {
        Program { name, image: DOCS, memory_mib: 2048, files: &["Dictionary.txt"], own_files, rights: super::right::FILES | super::right::PRINT, settings: &[], background }
    }

    pub static WRITER: Program = doc("Writer", &[], rgb(250, 250, 252));
    pub static PDF: Program = doc("PDF", &[], rgb(250, 250, 252));
    pub static TEXT_EDITOR: Program = doc("Text Editor", &[], rgb(250, 250, 252));
    pub static PAINT: Program = doc("Paint", &[], rgb(250, 250, 252));
    pub static SPREADSHEETS: Program = doc("Spreadsheets", &[], rgb(250, 250, 252));
    pub static BOOKS: Program = doc("Books", &["Books.txt"], rgb(250, 248, 244));
    pub static ENCYCLOPEDIA: Program = doc("Encyclopedia", &[], rgb(250, 250, 252));

    /// The Recording Studio: the only program that may see the screen, hear the computer
    /// and the microphones, see the camera, and save recordings.
    pub static STUDIO: Program = Program {
        name: "Recording Studio",
        image: include_bytes!(concat!(env!("THEOS_APPS"), "/studio")),
        memory_mib: 4096,
        files: &[],
        own_files: &[],
        rights: super::right::SCREEN | super::right::SOUND_IN | super::right::CAMERA | super::right::HOTKEYS | super::right::VIDEOS,
        settings: &[],
        background: rgb(30, 32, 38),
    };
}

const PAGE: u64 = 4096;
/// The longest one turn goes on with one core (microseconds; the timer ends it at its next
/// tick after). With more cores a turn goes on until the app waits.
const TURN_US: u64 = 6_000;
/// An app that hasn't come back for what's happened in its window for this long is closed
/// (seconds).
const PATIENCE: u64 = crate::guard::PATIENCE;
/// The longest text and the most sound in one call.
const TEXT_BYTES: usize = 4096;
const SOUND_FRAMES: usize = 48_000;
/// The most parts one `PARALLEL` may have, and the biggest file an app may read or write.
const PARTS: u64 = 4096;
const FILE_BYTES: usize = 16 << 20;

/// This core's ID (its local APIC's, or its MPIDR's affinity).
fn core_id() -> u32 {
    #[cfg(target_arch = "x86_64")]
    {
        core::arch::x86_64::__cpuid(1).ebx >> 24
    }
    #[cfg(target_arch = "aarch64")]
    {
        let mpidr: u64;
        unsafe { core::arch::asm!("mrs {}, mpidr_el1", out(reg) mpidr, options(nomem, nostack, preserves_flags)) };
        (mpidr & 0xFF_FFFF) as u32
    }
}

fn ticks() -> u64 {
    TICKS.load(SeqCst)
}

// ---- an app's memory -----------------------------------------------------------------------

/// A stretch of an app's memory: where Theos sees it, how long, and what the app may do
/// with it. `owned`: Theos's heap, freed with the app; otherwise Theos's own (the fonts),
/// only shown to the app.
struct Run {
    kptr: usize,
    len: usize,
    write: bool,
    owned: bool,
}

/// An app's memory: its address space, and every stretch in it, by where the app sees it.
/// (Behind its process's lock: cores running parts of the app's shared work grow it too.)
struct Memory {
    space: arch::Space,
    runs: BTreeMap<u64, Run>,
    /// Where the memory it has asked for ends.
    brk: u64,
    /// Bytes of Theos's heap it has, and the most it may.
    used: usize,
    share: usize,
}

// SAFETY: only used behind a lock (`Process::mem`).
unsafe impl Send for Memory {}

impl Memory {
    fn new(share: usize) -> Option<Memory> {
        Some(Memory { space: arch::Space::new()?, runs: BTreeMap::new(), brk: layout::HEAP, used: 0, share })
    }

    /// Whether `virt..virt + len` is clear of every stretch there is.
    fn clear(&self, virt: u64, len: u64) -> bool {
        let before = self.runs.range(..virt + len).next_back();
        before.is_none_or(|(&s, r)| s + r.len as u64 <= virt)
    }

    /// New memory for the app at `virt` (whole pages, zeroed): to read, to write too if
    /// `write`, to run if `exec`. None: it has had its share, there's none left, or
    /// something is there already. Answers where Theos sees it.
    fn add(&mut self, virt: u64, len: u64, write: bool, exec: bool) -> Option<*mut u8> {
        let len = len.div_ceil(PAGE) * PAGE;
        if len == 0 || virt % PAGE != 0 || virt + len > layout::END || !self.clear(virt, len) || self.used + len as usize > self.share {
            return None;
        }
        let p = unsafe { alloc::alloc::alloc_zeroed(Layout::from_size_align(len as usize, PAGE as usize).ok()?) };
        if p.is_null() {
            return None;
        }
        // (Kept before it's mapped, so it's freed with the rest whatever happens below.)
        self.runs.insert(virt, Run { kptr: p as usize, len: len as usize, write, owned: true });
        self.used += len as usize;
        let mut off = 0;
        while off < len {
            if !self.space.map(virt + off, crate::memory::phys_of(unsafe { p.add(off as usize) }), write, exec) {
                return None;
            }
            off += PAGE;
        }
        Some(p)
    }

    /// Theos's own memory at `kptr` (`len` bytes, in its program's image) shown to the app at
    /// `virt`, read-only. False if it couldn't be.
    fn show(&mut self, virt: u64, kptr: usize, len: usize) -> bool {
        let first = kptr as u64 & !(PAGE - 1);
        let span = (kptr as u64 + len as u64).div_ceil(PAGE) * PAGE - first;
        if virt % PAGE != 0 || !self.clear(virt, span) {
            return false;
        }
        let mut off = 0;
        while off < span {
            let Some(phys) = arch::kernel_phys(first + off) else { return false };
            if !self.space.map(virt + off, phys & !(PAGE - 1), false, false) {
                return false;
            }
            off += PAGE;
        }
        self.runs.insert(virt, Run { kptr: first as usize, len: span as usize, write: false, owned: false });
        true
    }

    /// Each piece of `addr..addr + len` as Theos sees it: (where, bytes), stretch by
    /// stretch. False if any of it isn't the app's (or, to write, isn't the app's to write).
    fn pieces(&self, addr: u64, len: usize, write: bool, mut f: impl FnMut(*mut u8, usize)) -> bool {
        let Some(end) = addr.checked_add(len as u64) else { return false };
        let mut at = addr;
        while at < end {
            let Some((&start, run)) = self.runs.range(..=at).next_back() else { return false };
            if at >= start + run.len as u64 || (write && !run.write) {
                return false;
            }
            let n = (start + run.len as u64).min(end) - at;
            f((run.kptr + (at - start) as usize) as *mut u8, n as usize);
            at += n;
        }
        true
    }

    /// A copy of `len` bytes of the app's memory at `addr`.
    fn read(&self, addr: u64, len: usize) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(len);
        self.pieces(addr, len, false, |p, n| out.extend_from_slice(unsafe { core::slice::from_raw_parts(p, n) })).then_some(out)
    }

    /// A copy of `n` 32-bit words of the app's memory at `addr`.
    fn read_words(&self, addr: u64, n: usize) -> Option<Vec<u32>> {
        let mut out = alloc::vec![0u32; n];
        let mut done = 0;
        // SAFETY: the words' bytes, written one piece after another.
        let bytes = unsafe { core::slice::from_raw_parts_mut(out.as_mut_ptr() as *mut u8, n * 4) };
        self.pieces(addr, n * 4, false, |p, k| {
            bytes[done..done + k].copy_from_slice(unsafe { core::slice::from_raw_parts(p, k) });
            done += k;
        })
        .then_some(out)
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

    /// More memory for the app's heap: answers where it starts, 0 if it can't have it.
    fn grow(&mut self, bytes: u64) -> u64 {
        // (0: how much more it may have: the rest of its share, if Theos's heap has it free.)
        if bytes == 0 {
            let (heap, used) = crate::memory::heap_use();
            return self.share.saturating_sub(self.used).min(heap.saturating_sub(used)) as u64;
        }
        let bytes = bytes.min(layout::HEAP_END).div_ceil(PAGE) * PAGE;
        if bytes == 0 || self.brk + bytes > layout::HEAP_END || self.add(self.brk, bytes, true, false).is_none() {
            return 0;
        }
        self.brk += bytes;
        self.brk - bytes
    }

    fn kib(&self) -> usize {
        self.used / 1024 + self.space.tables() * 4
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        // (Not while a processor is still using this address space.)
        self.space.leave();
        for r in self.runs.values().filter(|r| r.owned) {
            unsafe { alloc::alloc::dealloc(r.kptr as *mut u8, Layout::from_size_align_unchecked(r.len, PAGE as usize)) };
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
        if vaddr < layout::IMAGE || end > layout::IMAGE_END || filesz > memsz || memsz == 0 {
            return Err(bad);
        }
        let bytes = image.get(off as usize..off.checked_add(filesz).ok_or(bad)? as usize).ok_or(bad)?;
        let first = vaddr & !(PAGE - 1);
        let p = mem.add(first, end - first, flags & 2 != 0, flags & 1 != 0).ok_or("there wasn't the memory to start it, or its program file is damaged")?;
        // (Straight in, as Theos sees it: a part the app may not write is written here all
        // the same.)
        let at = unsafe { p.add((vaddr - first) as usize) };
        unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), at, bytes.len()) };
        if flags & 1 != 0 {
            arch::code_written(at, bytes.len());
        }
    }
    if !(layout::IMAGE..layout::IMAGE_END).contains(&entry) {
        return Err(bad);
    }
    Ok(entry)
}

/// Theos's fonts, shown to the app where `appabi::layout::FONTS` says: a page listing them,
/// then each a mebibyte apart. False if they couldn't be.
fn show_fonts(mem: &mut Memory) -> bool {
    let Some(list) = mem.add(layout::FONTS, PAGE, false, false) else { return false };
    for i in 0..layout::FONT_COUNT {
        let data = crate::font::data_at(i);
        let virt = layout::FONTS + (i as u64 + 1) * 0x10_0000;
        if !mem.show(virt, data.as_ptr() as usize, data.len()) {
            return false;
        }
        let at = virt + (data.as_ptr() as u64 & (PAGE - 1));
        unsafe {
            core::ptr::write((list as *mut u64).add(2 * i), at);
            core::ptr::write((list as *mut u64).add(2 * i + 1), data.len() as u64);
        }
    }
    true
}

// ---- a running app -------------------------------------------------------------------------

/// What a call leaves the app doing.
enum After {
    /// Carries on.
    Run,
    /// Waits for something to happen in its window.
    Wait,
    /// Waits for the desktop to do something for it on the first core (files).
    Desk,
    /// Is over.
    Stop,
}

/// A call only the first core can serve, kept until it does.
enum DeskCall {
    Read { name: String, buf: u64, room: u64 },
    Write { name: String, data: Vec<u8> },
    SaveBegin { name: String, total: u64, buf: u64, room: u64 },
    SavePart { handle: u64, at: u64, data: Vec<u8> },
    SaveEnd { handle: u64, keep: bool },
    Fs { req: Vec<u8>, buf: u64, room: u64 },
    OwnRead { name: String, buf: u64, room: u64 },
    OwnWrite { name: String, data: Vec<u8> },
    Settings { buf: u64, room: u64 },
    SavePhoto { folder: String, name: String, data: Vec<u8> },
    Printers { buf: u64, room: u64 },
    Print { printer: (u8, u32), layout: crate::print::Layout },
    Wallpaper { file: u32, picture: bool },
    PrintPhotos { printer: (u8, u32), layout: crate::print::Layout, photos: Vec<(u32, u32)> },
    Settings2 { changes: Vec<(String, String)> },
    Slideshow,
}

/// What the desktop is asked to do for an app that only it can (`Hosted::take_request`).
pub enum Request {
    /// Keep a photo in Photos > folder, where Photos sees it: answer `Hosted::answer`.
    SavePhoto { folder: String, name: String, data: Vec<u8> },
    /// The printers there are: answer `Hosted::answer_printers`.
    Printers { buf: u64, room: u64 },
    /// Print these pages (100 pixels per inch) on the printer of this kind and number
    /// (`call::PRINTERS`): answer `Hosted::answer`.
    Print { pages: Vec<Canvas>, printer: (u8, u32), layout: crate::print::Layout },
    /// This photo (a handle: `Hosted::read_file`) as the desktop's background, or (`picture`)
    /// as the person's picture: answer `Hosted::answer`.
    Wallpaper { file: u32, picture: bool },
    /// Print these photos (file and folder handles: `Hosted::source`): answer `Hosted::answer`.
    PrintPhotos { printer: (u8, u32), layout: crate::print::Layout, photos: Vec<(u32, u32)> },
    /// Change these settings (keys its program may change): answer `Hosted::answer`.
    ChangeSettings { changes: Vec<(String, String)> },
    /// The photos full screen now: answer `Hosted::answer`.
    Slideshow,
}

/// The desktop's picture as an app with the screen right sees it: its main screen, kept up
/// to date where it changed, what changed since the app last took it, the windows and the
/// pointer.
struct ScreenCopy {
    px: Vec<u32>,
    w: usize,
    h: usize,
    /// Where the main screen is on the desktop's picture.
    origin: (i32, i32),
    map: crate::math::diff::TileMap,
    /// The app is to take all of it; this copy is to be made afresh.
    full: bool,
    stale: bool,
    windows: Vec<(u16, String, Rect)>,
    pointer: (i32, i32),
}

/// The graphics chip's memory an app's models are drawn in (`call::RENDER3D`): the picture
/// and its depths, the texture, and the light's and the highlights' ramps.
struct Chip3d {
    w: usize,
    h: usize,
    tex: (usize, usize),
    target: crate::intelgt::Mem,
    depth: crate::intelrender::Depth,
    colour: crate::intelgt::Mem,
    ramp: crate::intelgt::Mem,
    white: crate::intelgt::Mem,
}

/// A program running separately: what only the core running it touches.
struct Process {
    name: &'static str,
    program: &'static Program,
    mem: Mutex<Memory>,
    regs: Box<arch::Regs>,
    /// It waits in `call::EVENT`: where it wants the event put.
    waiting: Option<u64>,
    /// Reading aloud that came to its end for these (`speak` numbers, a bit each), not yet
    /// asked about.
    speak_done: u32,
    /// Pages handed over to print (`call::PRINT_PAGE`).
    pages: Vec<Canvas>,
    /// Its H.264 decoder with the graphics chip's video engine (`call::H264`), and a picture
    /// it didn't have room for yet.
    h264: Option<Box<dyn crate::media::dec::VideoDec>>,
    h264_out: Option<Vec<u8>>,
    /// What the graphics chip's render engine draws its models in (`call::RENDER3D`).
    chip3d: Option<Chip3d>,
    /// A call waiting for the desktop.
    desk: Option<DeskCall>,
    /// Keys it had no use for.
    passed: Vec<u8>,
    /// Over: why ("" if it just finished).
    stopped: Option<String>,
    /// How much of Theos's heap was in use before it was started (for the log).
    heap_before: usize,
    /// For the log: turns, calls, pictures, the time its turns took and how much of that was
    /// Theos serving its calls (microseconds), and parts of shared work.
    turns: u64,
    calls: u64,
    pictures: u64,
    ran_us: u64,
    served_us: u64,
    parts: u64,
}

// SAFETY: a process is only used by one core at a time (the one holding its `Link`'s lock).
unsafe impl Send for Process {}

/// The picture an app last finished.
struct Picture {
    px: Vec<u32>,
    w: usize,
    h: usize,
    /// Finished since the desktop last looked.
    fresh: bool,
}

/// What the desktop and the core running an app share.
struct Link {
    proc: Mutex<Option<Process>>,
    /// What has happened in its window that it hasn't taken yet.
    inbox: Mutex<VecDeque<Event>>,
    picture: Mutex<Picture>,
    /// A turn is under way (or about to be, on another core).
    running: AtomicBool,
    /// The cores running its code now (by their place in `arch`'s list), for stopping it.
    cores: AtomicU64,
    /// Theos's tick when it last came back for what has happened (or a turn began).
    seen: AtomicU64,
    /// It is to stop (closed, or not answering): why.
    stop: Mutex<Option<String>>,
    stopping: AtomicBool,
    /// The tick it wants a frame at (0: none).
    frame_at: AtomicU64,
    /// Its window is the one in front (it may sound).
    front: AtomicBool,
    /// It waits for the desktop (a file).
    desk: AtomicBool,
    /// It waits for an event (none in its inbox when it asked).
    idle: AtomicBool,
    /// It's over: why, for the desktop.
    ended: Mutex<Option<String>>,
    /// Ticks in a row no core was free for it.
    refused: AtomicU64,
    /// What it does that the desktop should know (`appabi::status`).
    status: AtomicU64,
    /// The screen, if it has asked for it (the screen right).
    screen_on: AtomicBool,
    screen: Mutex<ScreenCopy>,
    /// The computer's sound, the microphone and the camera it listens to or watches (to be
    /// let go when it ends), and what it hasn't taken yet.
    desk_on: AtomicBool,
    mic_on: AtomicBool,
    camera_on: AtomicBool,
    camera_seen: AtomicU64,
    desk_left: Mutex<VecDeque<(u64, Vec<i16>)>>,
    mic_left: Mutex<Vec<i16>>,
    /// Files it's saving (handles are places here), kept on the first core's side.
    saves: Mutex<Vec<Option<crate::fs::Pending>>>,
    /// Notices it wants shown, apps it wants opened, things it wants pointed at.
    notices: Mutex<Vec<(String, u64)>>,
    opens: Mutex<Vec<String>>,
    hints: Mutex<Vec<(u64, u64)>>,
    /// What its window's title says (a document's name), what it's reading or working on
    /// (for the desktop's "carry on" cards), and what the desktop asked it to open.
    title: Mutex<Option<String>>,
    recents: Mutex<Vec<(String, u64, String)>>,
    to_open: Mutex<VecDeque<Vec<u8>>>,
    /// What it wants rung (`call::RING`), and Undo offered for what it deleted.
    rings: Mutex<Vec<String>>,
    undos: Mutex<Vec<String>>,
    /// Files it wants opened in another app (`call::OPEN_IN`): the app, the file's handle
    /// and its folder's.
    open_in: Mutex<Vec<(String, u32, u32)>>,
    /// The video picture it shows (`call::VIDEO_FRAME`): the picture, where in the window,
    /// and a count that tells a new one; whether a new one came; whether it wants the main
    /// screen to itself (`call::FULLSCREEN`).
    video: Mutex<Option<(crate::video::h264d::Frame, Rect, u64)>>,
    video_new: AtomicBool,
    full: AtomicBool,
    /// Keys it had no use for, for the desktop.
    passed: Mutex<Vec<u8>>,
}

// SAFETY: everything in it is behind a lock or atomic.
unsafe impl Sync for Link {}
unsafe impl Send for Link {}

impl Link {
    /// Whether the app has something to get on with (and isn't waiting for the desktop).
    fn wants_turn(&self) -> bool {
        // (Never its process's lock: a core may be in the middle of a turn holding it.)
        if self.desk.load(SeqCst) || self.ended.lock().is_some() {
            return false;
        }
        self.stopping.load(SeqCst) || !self.idle.load(SeqCst) || !self.inbox.lock().is_empty()
    }

    fn post(&self, mut e: Event) {
        e.t = ticks() as u32;
        let mut q = self.inbox.lock();
        if q.len() < 512 {
            q.push_back(e);
        }
    }

    /// Ask for it to stop, with why: whatever core is running it is told.
    fn ask_stop(&self, why: String) {
        let mut s = self.stop.lock();
        if s.is_none() {
            *s = Some(why);
        }
        drop(s);
        self.stopping.store(true, SeqCst);
        arch::stop_cores(self.cores.load(SeqCst));
    }
}

impl Process {
    fn start(name: &'static str, program: &'static Program, arg: u64) -> Result<Process, &'static str> {
        let none = "there wasn't the memory to start it";
        let heap_before = crate::memory::heap_use().1;
        // (Its program's share, but never more than three quarters of Theos's heap.)
        let share = (program.memory_mib << 20).min(crate::memory::heap_use().0 / 4 * 3);
        let mut mem = Memory::new(share).ok_or(none)?;
        let entry = load(program.image, &mut mem)?;
        mem.add(layout::STACK_TOP - layout::STACK, layout::STACK, true, false).ok_or(none)?;
        if !show_fonts(&mut mem) {
            return Err("Theos's fonts couldn't be shown to it");
        }
        // Theos's page for ending a turn, where the processor needs one (PCs): the app runs
        // into it when the timer says so.
        if !arch::TURN_CODE.is_empty() {
            let turn = mem.add(layout::TURN, PAGE, false, true).ok_or(none)?;
            unsafe { core::ptr::copy_nonoverlapping(arch::TURN_CODE.as_ptr(), turn, arch::TURN_CODE.len()) };
            arch::code_written(turn, arch::TURN_CODE.len());
        }
        let kib = mem.kib();
        let p = Process {
            name,
            program,
            mem: Mutex::new(mem),
            regs: arch::Regs::new(entry, layout::STACK_TOP, [arg, crate::cpu::tsc_per_us(), crate::smp::threads() as u64]),
            waiting: None,
            speak_done: 0,
            pages: Vec::new(),
            h264: None,
            h264_out: None,
            chip3d: None,
            desk: None,
            passed: Vec::new(),
            stopped: None,
            heap_before,
            turns: 0,
            calls: 0,
            pictures: 0,
            ran_us: 0,
            served_us: 0,
            parts: 0,
        };
        kprintln!("user: {} started ({}'s program): its own address space, {} KiB so far", name, program.name, kib);
        Ok(p)
    }

    fn stop(&mut self, why: String) -> After {
        self.stopped = Some(why);
        After::Stop
    }

    /// Hand the app an event it asked for at `at`.
    fn give(&mut self, link: &Link, at: u64, e: Event) -> After {
        let mut raw = [0u8; 20];
        for (k, v) in [e.kind as i32, e.a, e.b, e.c, e.t as i32].iter().enumerate() {
            raw[k * 4..k * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        if !self.mem.lock().write(at, &raw) {
            return self.stop(format!("it asked for what happened to be put at {:#x}, which isn't its memory", at));
        }
        link.seen.store(ticks(), SeqCst);
        self.regs.answer(e.kind as u64);
        After::Run
    }

    /// Text the app points at (None: not its memory, too long, or not text).
    fn text(&self, addr: u64, len: u64) -> Option<String> {
        if len as usize > TEXT_BYTES {
            return None;
        }
        String::from_utf8(self.mem.lock().read(addr, len as usize)?).ok()
    }

    /// One call from the app.
    fn call(&mut self, link: &Link, one_core: bool) -> After {
        let (n, a, b, c, d) = (self.regs.number(), self.regs.arg(0), self.regs.arg(1), self.regs.arg(2), self.regs.arg(3));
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
                let at = self.mem.lock().grow(a);
                self.regs.answer(at);
            }
            call::EVENT => {
                let e = link.inbox.lock().pop_front();
                return match e {
                    Some(e) => self.give(link, a, e),
                    None => {
                        self.waiting = Some(a);
                        link.seen.store(ticks(), SeqCst);
                        After::Wait
                    }
                };
            }
            call::PIXELS => {
                let (w, h) = (b as usize, c as usize);
                if w == 0 || h == 0 || w > 8192 || h > 8192 {
                    return self.stop(format!("it handed over a picture {} by {} pixels", w, h));
                }
                let mem = self.mem.lock();
                let mut pic = link.picture.lock();
                pic.px.resize(w * h, 0);
                let mut done = 0;
                let dst = pic.px.as_mut_ptr() as *mut u8;
                let ok = mem.pieces(a, w * h * 4, false, |p, n| {
                    unsafe { core::ptr::copy_nonoverlapping(p, dst.add(done), n) };
                    done += n;
                });
                if !ok {
                    drop(pic);
                    drop(mem);
                    return self.stop(String::from("it handed over a picture that isn't in its memory"));
                }
                (pic.w, pic.h, pic.fresh) = (w, h, true);
                drop(pic);
                drop(mem);
                self.pictures += 1;
                self.regs.answer(0);
            }
            call::FRAMES => {
                link.frame_at.store(if a == 0 { 0 } else { ticks() + a.min(60 * HZ) }, SeqCst);
                self.regs.answer(0);
            }
            call::LOOK => {
                self.regs.answer2(crate::gfx::accent() as u64, crate::gfx::bold_all() as u64);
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
                if !self.mem.lock().write(a, &t.as_bytes()[..n]) {
                    return self.stop(String::from("it asked for the clipboard to be put where it has no memory"));
                }
                self.regs.answer(t.len() as u64);
            }
            call::TICKS => self.regs.answer(ticks()),
            call::PASS => {
                if self.passed.len() < 64 {
                    self.passed.push(a as u8);
                }
                self.regs.answer(0);
            }
            call::SOUND_ROOM => {
                let owner = player(b);
                // (A game: only in front, and not over music or a video that's playing.)
                let room = if owner == crate::hda::GAMES && (!link.front.load(SeqCst) || crate::hda::busy_for(owner)) {
                    call::NONE
                } else {
                    if a != 0 && (crate::hda::owner() != owner || !crate::hda::sounding()) {
                        crate::hda::start(owner);
                    }
                    crate::hda::wanted(owner) as u64
                };
                self.regs.answer(room);
            }
            call::SOUND => {
                let (frames, owner) = ((b as usize).min(SOUND_FRAMES), player(c));
                if owner != crate::hda::GAMES || link.front.load(SeqCst) {
                    let Some(raw) = self.mem.lock().read(a, frames * 4) else { return self.stop(String::from("it handed over sound that isn't in its memory")) };
                    let pcm: Vec<i16> = raw.chunks_exact(2).map(|s| i16::from_le_bytes([s[0], s[1]])).collect();
                    crate::hda::queue(owner, &pcm);
                }
                self.regs.answer(0);
            }
            call::SOUND_OFF => {
                let owner = player(a);
                if owner != crate::hda::GAMES || link.front.load(SeqCst) {
                    crate::hda::stop(owner);
                }
                self.regs.answer(0);
            }
            call::SOUND_INFO => {
                let owner = player(a);
                let flags = crate::hda::busy_for(owner) as u64 | (crate::hda::sounding() as u64) << 1 | (crate::hda::available() as u64) << 2;
                self.regs.answer2(flags, crate::hda::owner() as u64);
            }
            call::SOUND_CLOCK => self.regs.answer2(crate::hda::played(), crate::hda::write_pos()),
            call::CAMERA_STATE => {
                if self.program.rights & right::CAMERA == 0 {
                    self.regs.answer2(0, 0);
                    return After::Run;
                }
                let (n, problem) = {
                    let c = crate::uvc::CAMERA.lock();
                    (c.cameras.len(), c.problem.clone().unwrap_or_default())
                };
                let k = problem.len().min(b as usize);
                if !self.mem.lock().write(a, &problem.as_bytes()[..k]) {
                    return self.stop(String::from("it asked for the camera's state to be put where it has no memory"));
                }
                self.regs.answer2(n as u64, k as u64);
            }
            call::READ | call::WRITE => {
                let Some(name) = self.text(a, b).filter(|t| self.program.files.contains(&t.as_str())) else {
                    self.regs.answer(call::NONE);
                    return After::Run;
                };
                self.desk = Some(if n == call::READ {
                    DeskCall::Read { name, buf: c, room: d }
                } else {
                    if d as usize > FILE_BYTES {
                        self.regs.answer(call::NONE);
                        return After::Run;
                    }
                    let Some(data) = self.mem.lock().read(c, d as usize) else { return self.stop(String::from("it asked for something to be saved that isn't in its memory")) };
                    DeskCall::Write { name, data }
                });
                return After::Desk;
            }
            call::PARALLEL => return self.parallel(link, a, b, c.min(PARTS), one_core),
            call::TIME => {
                let ((y, mo, da), (hh, mi, ss)) = (crate::rtc::date(), crate::rtc::time());
                self.regs.answer2((y as u64) << 16 | (mo as u64) << 8 | da as u64, (hh as u64) << 16 | (mi as u64) << 8 | ss as u64);
            }
            call::STATUS => {
                use crate::appabi::status as st;
                link.status.store(a & (st::BUSY | st::RECORDING | st::AWAKE | st::MOUSE | st::CAPTURED | st::NATIVE), SeqCst);
                self.regs.answer(0);
            }
            n if (call::SCREEN_ON..=call::SAVE_END).contains(&n) => return self.with_rights(link, n, a, b, c, d),
            call::NOTICE => {
                if let Some(t) = self.text(a, b) {
                    link.notices.lock().push((t, c.clamp(1, 30)));
                }
                self.regs.answer(0);
            }
            call::OPEN_APP => {
                if let Some(t) = self.text(a, b) {
                    link.opens.lock().push(t);
                }
                self.regs.answer(0);
            }
            call::HINT => {
                link.hints.lock().push((a, b));
                self.regs.answer(0);
            }
            call::SPEAK => match a {
                crate::appabi::speak::SAY => {
                    if let Some(t) = (d as usize <= 1 << 20).then(|| self.mem.lock().read(c, d as usize)).flatten().and_then(|t| String::from_utf8(t).ok()) {
                        crate::speak::say(b as u32, &t);
                    }
                    self.regs.answer(0);
                }
                crate::appabi::speak::STOP => {
                    if crate::speak::reading_for(b as u32) {
                        crate::speak::stop();
                    }
                    self.regs.answer(0);
                }
                crate::appabi::speak::PAUSE => {
                    if crate::speak::reading_for(b as u32) {
                        crate::speak::toggle_pause();
                    }
                    self.regs.answer(0);
                }
                crate::appabi::speak::NOW => match crate::speak::state().filter(|_| crate::speak::reading_for(b as u32)) {
                    Some(st) => {
                        let mut w = crate::appabi::wire::W::new();
                        w.u64(st.start as u64).u32(st.index as u32).u32(st.count as u32).u8(st.paused as u8).str(&st.sentence);
                        let n = w.0.len();
                        if n <= d as usize && self.mem.lock().write(c, &w.0) {
                            self.regs.answer(n as u64);
                        } else {
                            self.regs.answer2(call::NONE, n as u64);
                        }
                    }
                    None => self.regs.answer2(call::NONE, 0),
                },
                crate::appabi::speak::FINISHED => {
                    let bit = 1u32.checked_shl(b as u32).unwrap_or(0);
                    if crate::speak::finished(b as u32) {
                        self.speak_done |= bit;
                    }
                    let done = self.speak_done & bit != 0;
                    self.speak_done &= !bit;
                    self.regs.answer(done as u64);
                }
                _ => {
                    // (Whether it finished is kept for `FINISHED`, not lost to this question.)
                    if crate::speak::finished(b as u32) {
                        self.speak_done |= 1u32.checked_shl(b as u32).unwrap_or(0);
                    }
                    let st = crate::speak::state();
                    let done = self.speak_done & 1u32.checked_shl(b as u32).unwrap_or(0) != 0;
                    let flags = crate::speak::active() as u64 | (crate::speak::reading_for(b as u32) as u64) << 1 | (done as u64) << 2 | (st.as_ref().is_some_and(|s| s.paused) as u64) << 3;
                    let at = st.map_or(0, |s| (s.start as u64) << 32 | s.index as u64);
                    self.regs.answer2(flags, at);
                }
            },
            call::TITLE => {
                let t = self.text(a, b).map(|t| t.chars().take(200).collect::<String>());
                *link.title.lock() = t.filter(|t| !t.is_empty());
                self.regs.answer(0);
            }
            call::RECENT => {
                let req = (b as usize <= 4096).then(|| self.mem.lock().read(a, b as usize)).flatten().unwrap_or_default();
                let mut r = crate::appabi::wire::R::new(&req);
                if let (Some(name), Some(size), Some(title)) = (r.str(), r.u64(), r.str()) {
                    let mut v = link.recents.lock();
                    if v.len() < 8 {
                        v.push((name, size, title));
                    }
                }
                self.regs.answer(0);
            }
            call::TAKE_OPEN => {
                let mut q = link.to_open.lock();
                match q.pop_front() {
                    Some(bytes) if bytes.len() <= b as usize => {
                        if self.mem.lock().write(a, &bytes) {
                            self.regs.answer(bytes.len() as u64);
                        } else {
                            drop(q);
                            return self.stop(String::from("it asked for what to open to be put where it has no memory"));
                        }
                    }
                    Some(bytes) => {
                        self.regs.answer2(call::NONE, bytes.len() as u64);
                        q.push_front(bytes);
                    }
                    None => self.regs.answer2(call::NONE, 0),
                }
            }
            call::PRINTERS | call::PRINT_PAGE | call::PRINT | call::PRINT_PHOTOS => return self.printing(n, a, b, c),
            call::VIDEO_FRAME => return self.video_frame(link, a, b),
            call::VIDEO_OFF => {
                *link.video.lock() = None;
                link.video_new.store(true, SeqCst);
                self.regs.answer(0);
            }
            call::FULLSCREEN => {
                link.full.store(a != 0, SeqCst);
                self.regs.answer(0);
            }
            call::H264 => return self.h264(a, b, c, d),
            call::RENDER3D => {
                use crate::appabi::render3d as op;
                let ok = match a {
                    op::CAN => crate::intelgt::can(crate::intelgt::Can::Triangles),
                    op::DRAW => self.render3d(b, c),
                    op::FREE => {
                        self.chip3d = None;
                        true
                    }
                    _ => false,
                };
                self.regs.answer(if ok { 0 } else { call::NONE });
            }
            call::CHANGE_SETTINGS => {
                let Some(text) = self.text(a, b) else {
                    self.regs.answer(call::NONE);
                    return After::Run;
                };
                let changes: Vec<(String, String)> = text.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (String::from(k.trim()), String::from(v.trim()))).collect();
                if changes.is_empty() || changes.iter().any(|(k, _)| !self.program.settings.contains(&k.as_str())) {
                    self.regs.answer(call::NONE);
                    return After::Run;
                }
                self.desk = Some(DeskCall::Settings2 { changes });
                return After::Desk;
            }
            call::SLIDESHOW => {
                self.desk = Some(DeskCall::Slideshow);
                return After::Desk;
            }
            call::SET_WALLPAPER | call::SET_PICTURE => {
                if self.program.rights & right::FILES == 0 {
                    self.regs.answer(call::NONE);
                    return After::Run;
                }
                self.desk = Some(DeskCall::Wallpaper { file: a as u32, picture: n == call::SET_PICTURE });
                return After::Desk;
            }
            call::OPEN_IN => {
                if let Some(name) = self.text(a, b) {
                    let mut v = link.open_in.lock();
                    if v.len() < 4 {
                        v.push((name, c as u32, d as u32));
                    }
                }
                self.regs.answer(0);
            }
            call::RING | call::OFFER_UNDO => {
                if let Some(t) = self.text(a, b).map(|t| t.chars().take(200).collect::<String>()) {
                    let mut v = if n == call::RING { link.rings.lock() } else { link.undos.lock() };
                    if v.len() < 8 {
                        v.push(t);
                    }
                }
                self.regs.answer(0);
            }
            call::SETTINGS => {
                self.desk = Some(DeskCall::Settings { buf: a, room: b });
                return After::Desk;
            }
            call::FS | call::OWN_READ | call::OWN_WRITE | call::SAVE_PHOTO => return self.files(n, a, b, c, d),
            other => return self.stop(format!("it asked Theos for something there isn't (call {})", other)),
        }
        After::Run
    }

    /// A video picture to show in its window (`call::VIDEO_FRAME`): its planes copied, checked
    /// to hold the picture they say they do.
    fn video_frame(&mut self, link: &Link, a: u64, b: u64) -> After {
        let req = (b as usize <= 256).then(|| self.mem.lock().read(a, b as usize)).flatten().unwrap_or_default();
        let mut r = crate::appabi::wire::R::new(&req);
        let mut plane = || Some((r.u64()?, r.u32()? as usize));
        let (Some(y), Some(u), Some(v)) = (plane(), plane(), plane()) else { return self.stop(String::from("it asked for a video picture to be shown that made no sense")) };
        let nums: Option<Vec<u32>> = (0..10).map(|_| r.u32()).collect();
        let Some(n) = nums else { return self.stop(String::from("it asked for a video picture to be shown that made no sense")) };
        let (stride, crop_x, crop_y, width, height, flags) = (n[0] as usize, n[1] as usize, n[2] as usize, n[3] as usize, n[4] as usize, n[5]);
        let rect = Rect::new(n[6] as i32, n[7] as i32, n[8] as i32, n[9] as i32);
        let rows = crop_y + height;
        let fits = width > 0 && height > 0 && width <= 8192 && height <= 8192 && stride >= crop_x + width && stride <= 16384
            && y.1 >= stride * rows && u.1 >= (stride / 2) * rows.div_ceil(2) && v.1 >= (stride / 2) * rows.div_ceil(2)
            && rect.w > 0 && rect.h > 0 && rect.w <= 8192 && rect.h <= 8192;
        if !fits || y.1 + u.1 + v.1 > 3 * 8192 * 8192 {
            self.regs.answer(call::NONE);
            return After::Run;
        }
        let planes = {
            let mem = self.mem.lock();
            (mem.read(y.0, y.1), mem.read(u.0, u.1), mem.read(v.0, v.1))
        };
        let (Some(yp), Some(up), Some(vp)) = planes else {
            return self.stop(String::from("it asked for a video picture to be shown that isn't in its memory"));
        };
        let frame = crate::video::h264d::Frame { width, height, y: yp, u: up, v: vp, stride, crop_x, crop_y, bt709: flags & 1 != 0, full_range: flags & 2 != 0, poc: 0 };
        let mut g = link.video.lock();
        let id = g.as_ref().map_or(1, |v| v.2 + 1);
        *g = Some((frame, rect, id));
        drop(g);
        link.video_new.store(true, SeqCst);
        self.regs.answer(0);
        After::Run
    }

    /// A model's triangles drawn by the graphics chip's render engine (`call::RENDER3D`'s
    /// `DRAW`): the app works out each corner (on all its cores), the engine fills them in
    /// with the hidden surfaces left out, over the picture the app gave, which gets the
    /// result. False: it couldn't this time (the app draws them itself).
    fn render3d(&mut self, a: u64, b: u64) -> bool {
        use crate::intelgt::Mem;
        use crate::intelrender::{self as ir, Blend, Depth, DepthUse, Format, Surf};
        if !crate::intelgt::can(crate::intelgt::Can::Triangles) {
            return false;
        }
        let req = (b as usize <= 256).then(|| self.mem.lock().read(a, b as usize)).flatten().unwrap_or_default();
        let mut r = crate::appabi::wire::R::new(&req);
        let (Some(w), Some(h)) = (r.u32(), r.u32()) else { return false };
        let (w, h) = (w as usize, h as usize);
        let pair = |r: &mut crate::appabi::wire::R| Some((r.u64()?, r.u32()? as usize));
        let (Some(pic), Some(corners), Some(shine), Some(tris)) = (pair(&mut r), pair(&mut r), pair(&mut r), pair(&mut r)) else { return false };
        let (Some(tw), Some(th), Some(tex), Some(repeat)) = (r.u32(), r.u32(), pair(&mut r), r.u8()) else { return false };
        let (tw, th) = (tw as usize, th as usize);
        // Every number bounded before the engine sees it: a picture its size, nine floats a
        // corner, the highlights as many, every triangle's corners among them.
        const MOST: usize = 9 << 21;
        let fits = (8..=8192).contains(&w) && (8..=8192).contains(&h) && pic.1 == w * h
            && corners.1 % 9 == 0 && corners.1 > 0 && corners.1 <= MOST && (shine.1 == 0 || shine.1 == corners.1)
            && tris.1 % 3 == 0 && tris.1 <= MOST && (1..=256).contains(&tw) && (1..=256).contains(&th) && tex.1 == tw * th;
        if !fits {
            return false;
        }
        let read = |(at, n): (u64, usize)| self.mem.lock().read_words(at, n);
        let (Some(px), Some(cs), Some(ix), Some(tx)) = (read(pic), read(corners), read(tris), read(tex)) else { return false };
        let n = (cs.len() / 9) as u32;
        if ix.iter().any(|&i| i >= n) {
            return false;
        }
        let sh = if shine.1 > 0 { read(shine) } else { None };
        // SAFETY: f32 and u32 are the same size and alignment, and every bit pattern is a float.
        let floats = |v: &Vec<u32>| unsafe { core::slice::from_raw_parts(v.as_ptr() as *const f32, v.len()) };
        // The engine's memory for it: kept while the size stays the same.
        if self.chip3d.as_ref().is_none_or(|c| c.w != w || c.h != h || c.tex != (tw, th)) {
            let (Some(target), Some(depth), Some(colour), Some(mut ramp), Some(mut white)) = (Mem::new(w * h * 4), Depth::new(w as u32, h as u32), Mem::new(tw * th * 4), Mem::new(256), Mem::new(4096)) else {
                self.chip3d = None;
                return false;
            };
            for (i, b) in ramp.bytes_mut()[..256].iter_mut().enumerate() {
                *b = i as u8;
            }
            white.words_mut()[0] = 0xFFFF_FFFF;
            self.chip3d = Some(Chip3d { w, h, tex: (tw, th), target, depth, colour, ramp, white });
        }
        let ch = self.chip3d.as_mut().unwrap();
        ch.colour.words_mut()[..tw * th].copy_from_slice(&tx);
        ch.target.words_mut()[..w * h].copy_from_slice(&px);
        ch.depth.clear();
        let to = Surf { gtt: ch.target.gtt(), w: w as u32, h: h as u32, pitch: (w * 4) as u32, format: Format::Bgra };
        let picture = Surf { gtt: ch.colour.gtt(), w: tw as u32, h: th as u32, pitch: (tw * 4) as u32, format: Format::Bgra };
        let ramp = Surf { gtt: ch.ramp.gtt(), w: 256, h: 1, pitch: 256, format: Format::A8 };
        let white = Surf { gtt: ch.white.gtt(), w: 1, h: 1, pitch: 4, format: Format::Bgra };
        let filter = if repeat != 0 { ir::Filter::LinearRepeat } else { ir::Filter::Linear };
        // The picture times the light; then the highlights added where the same surface is.
        let Some(_) = ir::triangles(&to, (&ch.depth, DepthUse::Less), &picture, Some(&ramp), floats(&cs), Some(&ix), filter, Blend::Copy) else { return false };
        let last = match &sh {
            Some(sh) => ir::triangles(&to, (&ch.depth, DepthUse::Equal), &white, Some(&ramp), floats(sh), Some(&ix), ir::Filter::Linear, Blend::Add),
            None => Some(0),
        };
        let Some(job) = last else { return false };
        if !ir::wait(job) {
            return false;
        }
        let out: Vec<u32> = ch.target.words()[..w * h].iter().map(|p| p | 0xFF00_0000).collect();
        // SAFETY: the words' bytes.
        let bytes = unsafe { core::slice::from_raw_parts(out.as_ptr() as *const u8, out.len() * 4) };
        self.mem.lock().write(pic.0, bytes)
    }

    /// H.264 with the graphics chip's video engine (`call::H264`), on whatever core it runs.
    fn h264(&mut self, what: u64, a: u64, b: u64, c: u64) -> After {
        use crate::appabi::h264 as op;
        match what {
            op::OPEN => {
                let avcc = (b as usize <= 1 << 16).then(|| self.mem.lock().read(a, b as usize)).flatten().unwrap_or_default();
                self.h264 = crate::media::dec::engine_h264(&avcc, c != 0);
                self.h264_out = None;
                self.regs.answer(if self.h264.is_some() { 0 } else { call::NONE });
            }
            op::DECODE => {
                let Some(d) = self.h264.as_mut() else {
                    self.regs.answer(call::NONE);
                    return After::Run;
                };
                if b as usize > FILE_BYTES {
                    self.regs.answer(call::NONE);
                    return After::Run;
                }
                let Some(data) = self.mem.lock().read(a, b as usize) else { return self.stop(String::from("it handed over a video packet that isn't in its memory")) };
                d.decode(&data);
                self.regs.answer(0);
            }
            op::POP => {
                if self.h264_out.is_none() {
                    if let Some(crate::media::dec::Pic::Yuv(f)) = self.h264.as_mut().and_then(|d| d.pop()) {
                        let mut w = crate::appabi::wire::W::new();
                        w.u32(f.width as u32).u32(f.height as u32).u32(f.stride as u32).u32(f.crop_x as u32).u32(f.crop_y as u32).u8(f.bt709 as u8 | (f.full_range as u8) << 1);
                        w.bytes(&f.y).bytes(&f.u).bytes(&f.v);
                        self.h264_out = Some(w.0);
                    }
                }
                match self.h264_out.take() {
                    Some(bytes) if bytes.len() <= b as usize => {
                        if !self.mem.lock().write(a, &bytes) {
                            return self.stop(String::from("it asked for a video picture to be put where it has no memory"));
                        }
                        self.regs.answer(bytes.len() as u64);
                    }
                    Some(bytes) => {
                        self.regs.answer2(call::NONE, bytes.len() as u64);
                        self.h264_out = Some(bytes);
                    }
                    None => self.regs.answer2(call::NONE, 0),
                }
            }
            op::FLUSH => {
                if let Some(d) = self.h264.as_mut() {
                    d.flush();
                }
                self.regs.answer(0);
            }
            op::RESET => {
                if let Some(d) = self.h264.as_mut() {
                    d.reset();
                }
                self.h264_out = None;
                self.regs.answer(0);
            }
            _ => {
                self.h264 = None;
                self.h264_out = None;
                self.regs.answer(0);
            }
        }
        After::Run
    }

    /// Printing, for a program with the print right: the printers (the desktop knows them),
    /// pages kept here as they're handed over, and the job given to the desktop.
    fn printing(&mut self, n: u64, a: u64, b: u64, c: u64) -> After {
        if self.program.rights & right::PRINT == 0 {
            self.regs.answer2(call::NONE, 0);
            return After::Run;
        }
        match n {
            call::PRINTERS => {
                self.desk = Some(DeskCall::Printers { buf: a, room: b });
                After::Desk
            }
            call::PRINT_PAGE => {
                // (A page at 100 pixels per inch is about 850 x 1100; posters aside, nothing
                // printed is bigger than 40 inches a side.)
                let (w, h) = (b as usize, c as usize);
                if w == 0 || h == 0 || w > 4000 || h > 4000 || self.pages.len() >= 500 {
                    self.regs.answer(call::NONE);
                    return After::Run;
                }
                let Some(bytes) = self.mem.lock().read(a, w * h * 4) else { return self.stop(String::from("it handed over a page to print that isn't in its memory")) };
                let mut page = Canvas::new(w, h);
                for (d, s) in page.px.iter_mut().zip(bytes.chunks_exact(4)) {
                    *d = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
                }
                self.pages.push(page);
                self.regs.answer(0);
                After::Run
            }
            _ => {
                let req = (b as usize <= 8192).then(|| self.mem.lock().read(a, b as usize)).flatten().unwrap_or_default();
                let mut r = crate::appabi::wire::R::new(&req);
                let (Some(kind), Some(id), Some(paper), Some(per_page), Some(fill), Some(color), Some(copies)) = (r.u8(), r.u32(), r.u8(), r.u8(), r.u8(), r.u8(), r.u8()) else {
                    self.regs.answer(call::NONE);
                    return After::Run;
                };
                let Some(&paper) = crate::print::Paper::ALL.get(paper as usize) else {
                    self.regs.answer(call::NONE);
                    return After::Run;
                };
                let layout = crate::print::Layout { paper, per_page: (per_page as u32).clamp(1, 9), fill: fill != 0, color: color != 0, copies: (copies as u32).clamp(1, 99) };
                if n == call::PRINT_PHOTOS {
                    let count = r.u32().unwrap_or(0).min(500);
                    let photos: Vec<(u32, u32)> = (0..count).map_while(|_| Some((r.u32()?, r.u32()?))).collect();
                    if photos.is_empty() {
                        self.regs.answer(call::NONE);
                        return After::Run;
                    }
                    self.desk = Some(DeskCall::PrintPhotos { printer: (kind, id), layout, photos });
                    return After::Desk;
                }
                if self.pages.is_empty() {
                    self.regs.answer(call::NONE);
                    return After::Run;
                }
                self.desk = Some(DeskCall::Print { printer: (kind, id), layout });
                After::Desk
            }
        }
    }

    /// Files: done on the first core (`Hosted::serve`); refused to a program without the
    /// files right (or, for its own files, not listing them).
    fn files(&mut self, n: u64, a: u64, b: u64, c: u64, d: u64) -> After {
        let refuse = |p: &mut Process| {
            p.regs.answer2(call::NONE, 0);
            After::Run
        };
        match n {
            call::FS => {
                if self.program.rights & right::FILES == 0 || b as usize > FILE_BYTES + 4096 {
                    return refuse(self);
                }
                let Some(req) = self.mem.lock().read(a, b as usize) else { return self.stop(String::from("it asked for a file operation that isn't in its memory")) };
                self.desk = Some(DeskCall::Fs { req, buf: c, room: d });
            }
            call::OWN_READ | call::OWN_WRITE => {
                let Some(name) = self.text(a, b).filter(|t| self.program.own_files.contains(&t.as_str())) else { return refuse(self) };
                self.desk = Some(if n == call::OWN_READ {
                    DeskCall::OwnRead { name, buf: c, room: d }
                } else {
                    if d as usize > FILE_BYTES {
                        return refuse(self);
                    }
                    let Some(data) = self.mem.lock().read(c, d as usize) else { return self.stop(String::from("it asked for something to be saved that isn't in its memory")) };
                    DeskCall::OwnWrite { name, data }
                });
            }
            _ => {
                if self.program.rights & right::FILES == 0 || b as usize > FILE_BYTES + 4096 {
                    return refuse(self);
                }
                let Some(req) = self.mem.lock().read(a, b as usize) else { return self.stop(String::from("it asked for a photo to be kept that isn't in its memory")) };
                let mut r = crate::appabi::wire::R::new(&req);
                let (Some(folder), Some(name), Some(data)) = (r.str(), r.str(), r.bytes()) else { return refuse(self) };
                if folder.contains('/') || name.contains('/') || name.is_empty() {
                    return refuse(self);
                }
                self.desk = Some(DeskCall::SavePhoto { folder, name, data: data.to_vec() });
            }
        }
        After::Desk
    }

    /// The calls only a program with the right may make (`right`): refused (`call::NONE`)
    /// for any other.
    fn with_rights(&mut self, link: &Link, n: u64, a: u64, b: u64, c: u64, d: u64) -> After {
        let needs = match n {
            call::SCREEN_ON | call::SCREEN | call::WINDOWS | call::POINTER_PICTURE => right::SCREEN,
            call::DESK_ON | call::TAKE_DESK | call::MIC_ON | call::MIC_OFF | call::TAKE_MIC | call::INPUTS => right::SOUND_IN,
            call::CAMERA_ON | call::TAKE_CAMERA => right::CAMERA,
            _ => right::VIDEOS,
        };
        if self.program.rights & needs == 0 {
            self.regs.answer(call::NONE);
            return After::Run;
        }
        let bad = |p: &mut Process, what: &str| p.stop(format!("it asked for {} to be put where it has no memory", what));
        match n {
            call::SCREEN_ON => {
                link.screen_on.store(a != 0, SeqCst);
                link.screen.lock().full = true;
                self.regs.answer(0);
            }
            call::SCREEN => {
                let mem = self.mem.lock();
                let mut sc = link.screen.lock();
                let (w, h) = (sc.w, sc.h);
                if w * h > b as usize {
                    drop(sc);
                    drop(mem);
                    self.regs.answer(call::NONE);
                    return After::Run;
                }
                let mut rects = if sc.full { alloc::vec![(0, 0, w, h)] } else { sc.map.rects() };
                if rects.len() > d as usize {
                    rects = alloc::vec![(0, 0, w, h)];
                }
                let mut ok = true;
                for &(x, y, rw, rh) in &rects {
                    for row in y..(y + rh).min(h) {
                        let src = &sc.px[row * w + x..row * w + (x + rw).min(w)];
                        let bytes = unsafe { core::slice::from_raw_parts(src.as_ptr() as *const u8, src.len() * 4) };
                        ok &= mem.write(a + ((row * w + x) * 4) as u64, bytes);
                    }
                }
                let quads: Vec<u8> = rects.iter().flat_map(|&(x, y, rw, rh)| [x as u32, y as u32, rw as u32, rh as u32]).flat_map(|v| v.to_le_bytes()).collect();
                ok &= mem.write(c, &quads);
                sc.map.clear();
                sc.full = false;
                drop(sc);
                drop(mem);
                if !ok {
                    return bad(self, "the screen");
                }
                self.regs.answer2(rects.len() as u64, (w as u64) << 32 | h as u64);
            }
            call::WINDOWS => {
                let mut t = String::new();
                for (id, name, r) in &link.screen.lock().windows {
                    t += &format!("{}\t{}\t{}\t{}\t{}\t{}\n", id, r.x, r.y, r.w, r.h, name);
                }
                let n = t.len().min(b as usize);
                if !self.mem.lock().write(a, &t.as_bytes()[..n]) {
                    return bad(self, "the windows");
                }
                self.regs.answer(n as u64);
            }
            call::POINTER_PICTURE => {
                let (img, hx, hy, size) = crate::cursor::recording_arrow((a as usize).clamp(1, 3));
                let n = img.len().min(c as usize);
                let bytes = unsafe { core::slice::from_raw_parts(img.as_ptr() as *const u8, n * 4) };
                if !self.mem.lock().write(b, bytes) {
                    return bad(self, "the pointer's picture");
                }
                self.regs.answer2(256 << 32 | 256, (hx as u64) << 40 | (hy as u64) << 20 | size as u64);
            }
            call::DESK_ON => {
                link.desk_on.store(a != 0, SeqCst);
                crate::hda::tap_on(a != 0);
                self.regs.answer(0);
            }
            call::TAKE_DESK => {
                let mut left = link.desk_left.lock();
                left.extend(crate::hda::tap_take());
                let mut out = Vec::new();
                while let Some((at, pcm)) = left.front() {
                    if out.len() + 12 + pcm.len() * 2 > b as usize {
                        break;
                    }
                    out.extend_from_slice(&at.to_le_bytes());
                    out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
                    out.extend(pcm.iter().flat_map(|v| v.to_le_bytes()));
                    left.pop_front();
                }
                // (Nobody taking it: only the last few seconds are kept.)
                while left.len() > 400 {
                    left.pop_front();
                }
                drop(left);
                if !self.mem.lock().write(a, &out) {
                    return bad(self, "the computer's sound");
                }
                self.regs.answer(out.len() as u64);
            }
            call::MIC_ON => {
                let r = crate::hda::record_start(a as u32);
                link.mic_on.store(r.is_ok(), SeqCst);
                let (t, ok) = match &r {
                    Ok(name) => (name.as_str(), true),
                    Err(why) => (*why, false),
                };
                let n = t.len().min(c as usize);
                if !self.mem.lock().write(b, &t.as_bytes()[..n]) {
                    return bad(self, "the microphone's name");
                }
                self.regs.answer(if ok { n as u64 } else { call::NONE });
            }
            call::MIC_OFF => {
                if link.mic_on.swap(false, SeqCst) {
                    crate::hda::record_stop();
                }
                self.regs.answer(0);
            }
            call::TAKE_MIC => {
                let mut left = link.mic_left.lock();
                left.extend(crate::hda::record_take());
                let n = left.len().min(b as usize);
                let bytes: Vec<u8> = left[..n].iter().flat_map(|v| v.to_le_bytes()).collect();
                left.drain(..n);
                // (A minute at most waits for it.)
                let over = left.len().saturating_sub(60 * 48_000);
                left.drain(..over);
                drop(left);
                if !self.mem.lock().write(a, &bytes) {
                    return bad(self, "the microphone's sound");
                }
                self.regs.answer(n as u64);
            }
            call::INPUTS => {
                let mut t = String::new();
                for i in crate::hda::inputs() {
                    t += &format!("{}\t{}\t{}\t{}\n", i.key, match i.plugged { Some(true) => 1, Some(false) => 0, None => 2 }, i.name, i.place);
                }
                let n = t.len().min(b as usize);
                if !self.mem.lock().write(a, &t.as_bytes()[..n]) {
                    return bad(self, "the inputs");
                }
                self.regs.answer(n as u64);
            }
            call::CAMERA_ON => {
                link.camera_on.store(a != 0, SeqCst);
                let mut cam = crate::uvc::CAMERA.lock();
                if a != 0 && !cam.want {
                    cam.problem = None;
                }
                cam.want = a != 0;
                self.regs.answer(0);
            }
            call::TAKE_CAMERA => {
                let frame = {
                    let mut cam = crate::uvc::CAMERA.lock();
                    cam.want = link.camera_on.load(SeqCst);
                    if cam.seq == link.camera_seen.load(SeqCst) { None } else { cam.frame.clone().map(|f| (cam.seq, f)) }
                };
                let Some((seq, (kind, fw, fh, data))) = frame else {
                    self.regs.answer(0);
                    return After::Run;
                };
                let Some(img) = crate::uvc::decode(kind, fw, fh, &data) else {
                    link.camera_seen.store(seq, SeqCst);
                    self.regs.answer(0);
                    return After::Run;
                };
                if img.px.len() > b as usize {
                    self.regs.answer2(call::NONE, img.px.len() as u64);
                    return After::Run;
                }
                link.camera_seen.store(seq, SeqCst);
                let bytes = unsafe { core::slice::from_raw_parts(img.px.as_ptr() as *const u8, img.px.len() * 4) };
                if !self.mem.lock().write(a, bytes) {
                    return bad(self, "the camera's picture");
                }
                self.regs.answer((img.w as u64) << 32 | img.h as u64);
            }
            call::SAVE_BEGIN => {
                let Some(name) = self.text(a, b).filter(|t| !t.is_empty() && !t.contains('/')) else {
                    self.regs.answer(call::NONE);
                    return After::Run;
                };
                self.desk = Some(DeskCall::SaveBegin { name, total: c, buf: a, room: d });
                return After::Desk;
            }
            call::SAVE_PART => {
                if d as usize > FILE_BYTES {
                    self.regs.answer(call::NONE);
                    return After::Run;
                }
                let Some(data) = self.mem.lock().read(c, d as usize) else { return self.stop(String::from("it asked for something to be saved that isn't in its memory")) };
                self.desk = Some(DeskCall::SavePart { handle: a, at: b, data });
                return After::Desk;
            }
            _ => {
                self.desk = Some(DeskCall::SaveEnd { handle: a, keep: b != 0 });
                return After::Desk;
            }
        }
        After::Run
    }

    /// `function(value, part)` for each part, spread over the cores, each in the app's own
    /// memory at its privilege, on a stack of its own (one for each core).
    fn parallel(&mut self, link: &Link, function: u64, value: u64, parts: u64, one_core: bool) -> After {
        let root = self.mem.lock().space.root();
        let failed: Mutex<Option<String>> = Mutex::new(None);
        let mem = &self.mem;
        let name = self.name;
        let started = crate::cpu::now_us();
        let part = |i: usize| {
            if failed.lock().is_some() || link.stopping.load(SeqCst) {
                return;
            }
            let core = arch::this_core();
            core.fresh();
            let slot = core.slot as u64;
            let base = layout::PARTS + slot * (layout::PART_STACK + layout::PART_GAP) + layout::PART_GAP;
            {
                let mut m = mem.lock();
                if !m.runs.contains_key(&base) && m.add(base, layout::PART_STACK, true, false).is_none() {
                    *failed.lock() = Some(String::from("there wasn't the memory for a part of its shared work"));
                    return;
                }
            }
            let mut regs = arch::Regs::new(function, base + layout::PART_STACK, [value, i as u64, 0]);
            // (The core stays in the app's memory for the rest of its share of the job: it
            // goes back when it has no more parts to take, `let_go`.)
            arch::Space::enter_root(root);
            // (This core may be the one running the app's turn, whose mark must stay.)
            let mine = link.cores.fetch_or(1 << slot, SeqCst) & 1 << slot == 0;
            // (With one core the parts take their turns there, but may not keep it for ever.)
            let until = if one_core { started + PATIENCE * 1_000_000 } else { u64::MAX };
            loop {
                if link.stopping.load(SeqCst) {
                    break;
                }
                match arch::run(core, &mut regs, until) {
                    arch::Left::Call => {
                        let (a, b) = (regs.arg(0), regs.arg(1));
                        match regs.number() {
                            call::PART_DONE => break,
                            call::EXIT => {
                                // (A part that panicked: the app goes, with the panic's words.)
                                let why = (regs.arg(2) as usize <= TEXT_BYTES).then(|| mem.lock().read(b, regs.arg(2) as usize)).flatten();
                                *failed.lock() = Some(why.map(|t| String::from_utf8_lossy(&t).into_owned()).filter(|t| !t.is_empty()).unwrap_or_else(|| String::from("a part of its shared work gave up")));
                                break;
                            }
                            call::TICKS => regs.answer(ticks()),
                            call::GROW => regs.answer(mem.lock().grow(a)),
                            call::LOG => {
                                if let Some(t) = (b as usize <= TEXT_BYTES).then(|| mem.lock().read(a, b as usize)).flatten() {
                                    kprintln!("{}: {}", name, String::from_utf8_lossy(&t));
                                }
                                regs.answer(0);
                            }
                            other => {
                                *failed.lock() = Some(format!("a part of its shared work asked for something parts may not (call {})", other));
                                break;
                            }
                        }
                    }
                    arch::Left::TimeUp => {
                        if crate::cpu::now_us() >= until {
                            *failed.lock() = Some(format!("a part of its shared work didn't finish in {} seconds", PATIENCE));
                            break;
                        }
                    }
                    arch::Left::Fault(why) => {
                        // (Stopped by Theos: why it was, said of a part.)
                        let why = if link.stopping.load(SeqCst) { link.stop.lock().clone().unwrap_or(why) } else { why };
                        *failed.lock() = Some(format!("in a part of its shared work, {}", why));
                        break;
                    }
                }
            }
            if mine {
                link.cores.fetch_and(!(1 << slot), SeqCst);
            }
        };
        if one_core {
            (0..parts as usize).for_each(part);
        } else {
            crate::smp::run(parts as usize, &part);
        }
        self.parts += parts;
        if let Some(why) = failed.into_inner() {
            return self.stop(why);
        }
        if link.stopping.load(SeqCst) {
            return self.stop(link.stop.lock().clone().unwrap_or_default());
        }
        self.regs.answer(0);
        After::Run
    }

    /// A turn: the app runs until it waits for something to happen, waits for the desktop,
    /// or is over (or, with one core, the timer's next tick after `TURN_US`).
    fn turn(&mut self, link: &Link, one_core: bool) {
        if self.stopped.is_some() || self.desk.is_some() {
            return;
        }
        if link.stopping.load(SeqCst) {
            self.stopped = Some(link.stop.lock().clone().unwrap_or_default());
        } else if let Some(at) = self.waiting {
            let Some(e) = link.inbox.lock().pop_front() else {
                link.idle.store(true, SeqCst);
                return;
            };
            self.waiting = None;
            let _ = self.give(link, at, e);
        }
        if self.stopped.is_none() {
            link.idle.store(false, SeqCst);
            let began = crate::cpu::now_us();
            let until = if one_core { began + TURN_US } else { u64::MAX };
            self.turns += 1;
            let core = arch::this_core();
            core.fresh();
            let root = self.mem.lock().space.root();
            let was = arch::Space::enter_root(root);
            core.set_home(root);
            link.cores.fetch_or(1 << core.slot, SeqCst);
            loop {
                if link.stopping.load(SeqCst) {
                    self.stopped = Some(link.stop.lock().clone().unwrap_or_default());
                    break;
                }
                let after = match arch::run(core, &mut self.regs, until) {
                    arch::Left::Call => {
                        self.calls += 1;
                        let t = crate::cpu::now_us();
                        let after = self.call(link, one_core);
                        self.served_us += crate::cpu::now_us() - t;
                        after
                    }
                    arch::Left::TimeUp => After::Wait,
                    arch::Left::Fault(why) => self.stop(if link.stopping.load(SeqCst) { link.stop.lock().clone().unwrap_or_default() } else { why }),
                };
                match after {
                    After::Run if crate::cpu::now_us() < until => {}
                    After::Run | After::Wait => {
                        link.idle.store(self.waiting.is_some(), SeqCst);
                        break;
                    }
                    After::Desk => {
                        link.desk.store(true, SeqCst);
                        break;
                    }
                    After::Stop => break,
                }
            }
            link.cores.fetch_and(!(1 << core.slot), SeqCst);
            core.set_home(0);
            arch::Space::leave_root(was);
            self.ran_us += crate::cpu::now_us() - began;
        }
        if !self.passed.is_empty() {
            link.passed.lock().append(&mut self.passed);
        }
        if let Some(why) = &self.stopped {
            match why.as_str() {
                "" => kprintln!("user: {} finished", self.name),
                why => kprintln!("user: {} stopped: {}", self.name, why),
            }
            *link.ended.lock() = Some(why.clone());
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        kprintln!(
            "user: {} closed: {} KiB given back ({} turns, {} calls, {} pictures, {} parts of shared work; {} ms in all, {} ms of it Theos answering its calls)",
            self.name,
            self.mem.lock().kib(),
            self.turns,
            self.calls,
            self.pictures,
            self.parts,
            self.ran_us / 1000,
            self.served_us / 1000
        );
    }
}

/// Where an entry an app was shown lives.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Origin {
    Storage,
    Usb(u32, usize),
    /// The drive Theos started from (the books and songs that come on the stick).
    Boot,
    /// A file the boot loader loaded with Theos (`movie::BOOT_FILES`, by its place there).
    Loaded,
}

/// What an app has been shown of the files: each entry by the handle it was given
/// (`wire`), kept here on the first core so an app can't ask for anything it wasn't shown;
/// files it's writing a piece at a time; the last reply too big for its buffer.
struct Files {
    entries: Vec<(Origin, crate::fs::DirEntry)>,
    index: BTreeMap<(Origin, u32, u64, String), u32>,
    pending: Vec<Option<(Origin, crate::fs::Pending)>>,
    cache: Option<(Vec<u8>, Vec<u8>)>,
    /// It saved something in Theos storage since the desktop last asked.
    stored: bool,
}

impl Files {
    const fn new() -> Files {
        Files { entries: Vec::new(), index: BTreeMap::new(), pending: Vec::new(), cache: None, stored: false }
    }

    /// The handle for an entry (the same one each time it's shown).
    fn give(&mut self, o: Origin, e: crate::fs::DirEntry) -> u32 {
        let key = (o, e.first_cluster, e.loc.first().copied().unwrap_or(0), e.name.clone());
        if let Some(&h) = self.index.get(&key) {
            self.entries[h as usize - 1].1 = e;
            return h;
        }
        self.entries.push((o, e));
        let h = self.entries.len() as u32;
        self.index.insert(key, h);
        h
    }

    fn get(&self, h: u32) -> Option<(Origin, crate::fs::DirEntry)> {
        self.entries.get((h as usize).checked_sub(1)?).cloned()
    }

    fn put(&mut self, w: &mut crate::appabi::wire::W, o: Origin, e: crate::fs::DirEntry) {
        let (d, size, mtime, name) = (e.is_dir, e.size, e.mtime, e.name.clone());
        let h = self.give(o, e);
        w.entry(h, d, size, mtime, &name);
    }

    /// One request (`wire`): its reply.
    fn serve(&mut self, storage: &mut crate::library::Storage, usb: &mut crate::usb::Usb, req: &[u8]) -> Vec<u8> {
        use crate::appabi::wire::{op, R, W, BAD, OK};
        use crate::fs::FsError;
        let mut r = R::new(req);
        let mut w = W::new();
        let code = |e: FsError| e as u8 + 1;
        let bad = || alloc::vec![BAD];
        let Some(o) = r.u8() else { return bad() };
        macro_rules! entry_or {
            ($res:expr, $origin:expr) => {
                match $res {
                    Ok(e) => {
                        w.u8(OK);
                        self.put(&mut w, $origin, e);
                    }
                    Err(e) => return alloc::vec![code(e)],
                }
            };
        }
        macro_rules! list_or {
            ($res:expr, $origin:expr) => {
                match $res {
                    Ok(list) => {
                        w.u8(OK).u32(list.len() as u32);
                        for e in list {
                            self.put(&mut w, $origin, e);
                        }
                    }
                    Err(e) => return alloc::vec![code(e)],
                }
            };
        }
        macro_rules! bytes_or {
            ($res:expr) => {
                match $res {
                    Ok(b) => {
                        w.u8(OK).bytes(&b);
                    }
                    Err(e) => return alloc::vec![code(e)],
                }
            };
        }
        // An entry by its handle, from where `want` says (None: any).
        let handle = |r: &mut R, want: Option<Origin>| -> Option<(Origin, crate::fs::DirEntry)> {
            let (o, e) = self.get(r.u32()?)?;
            (want.is_none_or(|w| w == o)).then_some((o, e))
        };
        match o {
            op::HAS => {
                w.u8(OK).u8(storage.library.is_some() as u8);
            }
            op::ROOT => entry_or!(storage.root(usb), Origin::Storage),
            op::VIDEOS_DIR => entry_or!(storage.videos_dir(usb), Origin::Storage),
            op::DOCUMENTS_DIR => entry_or!(storage.documents_dir(usb), Origin::Storage),
            op::IMPORT_FOLDER => {
                let Some(name) = r.str() else { return bad() };
                entry_or!(storage.import_folder(usb, &name), Origin::Storage)
            }
            op::LIST => {
                let Some((o, d)) = handle(&mut r, None) else { return bad() };
                match o {
                    Origin::Storage => list_or!(storage.list(usb, &d), o),
                    Origin::Usb(drive, vol) => list_or!(usb.list(drive, vol, &d), o),
                    Origin::Boot | Origin::Loaded => return bad(),
                }
            }
            op::READ => {
                let Some((o, f)) = handle(&mut r, None) else { return bad() };
                match o {
                    Origin::Storage => bytes_or!(storage.read_file(usb, &f)),
                    Origin::Usb(drive, vol) => bytes_or!(usb.read_file(drive, vol, &f)),
                    Origin::Boot if f.size as usize <= FILE_BYTES => bytes_or!(crate::display::boot_read_part(storage, usb, &f, 0, f.size as usize).ok_or(FsError::Io)),
                    Origin::Boot => return alloc::vec![code(FsError::Io)],
                    Origin::Loaded => bytes_or!(loaded(&f, 0, FILE_BYTES).ok_or(FsError::Io)),
                }
            }
            op::READ_PART => {
                let (Some((o, f)), Some(off), Some(len)) = (handle(&mut r, None), r.u64(), r.u32()) else { return bad() };
                let len = (len as usize).min(FILE_BYTES);
                match o {
                    Origin::Storage => bytes_or!(storage.read_part(usb, &f, off, len)),
                    Origin::Usb(drive, _) if usb.is_phone(drive) => bytes_or!(usb.read_part(drive, &f, off, len)),
                    Origin::Usb(drive, vol) => bytes_or!(usb.drive_read_part(drive, vol, &f, off, len)),
                    Origin::Boot => bytes_or!(crate::display::boot_read_part(storage, usb, &f, off, len).ok_or(FsError::Io)),
                    Origin::Loaded => bytes_or!(loaded(&f, off, len).ok_or(FsError::Io)),
                }
            }
            op::SAVE => {
                let Some((_, dir)) = handle(&mut r, Some(Origin::Storage)) else { return bad() };
                let Some(old) = r.u32() else { return bad() };
                let old = if old == 0 { None } else { self.get(old).filter(|e| e.0 == Origin::Storage).map(|e| e.1) };
                let (Some(name), Some(data)) = (r.str(), r.bytes()) else { return bad() };
                entry_or!(storage.save_file(usb, &dir, old.as_ref(), &name, data), Origin::Storage)
            }
            op::CREATE => {
                let Some((_, dir)) = handle(&mut r, Some(Origin::Storage)) else { return bad() };
                let (Some(name), Some(data)) = (r.str(), r.bytes()) else { return bad() };
                entry_or!(storage.create_in(usb, &dir, &name, data), Origin::Storage)
            }
            op::MKDIR => {
                let Some((_, dir)) = handle(&mut r, Some(Origin::Storage)) else { return bad() };
                let Some(name) = r.str() else { return bad() };
                entry_or!(storage.mkdir_in(usb, &dir, &name), Origin::Storage)
            }
            op::NAMES => {
                let Some((_, dir)) = handle(&mut r, Some(Origin::Storage)) else { return bad() };
                match storage.names_in(usb, &dir) {
                    Ok(names) => {
                        w.u8(OK).u32(names.len() as u32);
                        for (n, size) in names {
                            w.str(&n).u64(size);
                        }
                    }
                    Err(e) => return alloc::vec![code(e)],
                }
            }
            op::ALL => {
                let Some(kind) = r.u8() else { return bad() };
                let all = match kind {
                    1 => storage.all_photos(usb),
                    2 => storage.all_documents(usb),
                    _ => storage.all_files(usb, &|_| true),
                };
                w.u8(OK).u32(all.len() as u32);
                for (d, f) in all {
                    self.put(&mut w, Origin::Storage, d);
                    self.put(&mut w, Origin::Storage, f);
                }
            }
            op::BEGIN => {
                let Some((_, dir)) = handle(&mut r, Some(Origin::Storage)) else { return bad() };
                let (Some(name), Some(len)) = (r.str(), r.u64()) else { return bad() };
                match storage.begin_file(usb, &dir, &name, len) {
                    Ok(p) => {
                        let id = self.pending.iter().position(|p| p.is_none()).unwrap_or(self.pending.len());
                        if id == self.pending.len() {
                            self.pending.push(None);
                        }
                        self.pending[id] = Some((Origin::Storage, p));
                        w.u8(OK).u32(id as u32);
                    }
                    Err(e) => return alloc::vec![code(e)],
                }
            }
            op::PART => {
                let (Some(id), Some(off), Some(data)) = (r.u32(), r.u64(), r.bytes()) else { return bad() };
                let Some(Some((_, p))) = self.pending.get(id as usize) else { return bad() };
                if let Err(e) = storage.write_part(usb, p, off, data) {
                    return alloc::vec![code(e)];
                }
                w.u8(OK);
            }
            op::FINISH | op::ABORT => {
                let Some(id) = r.u32() else { return bad() };
                let Some((_, p)) = self.pending.get_mut(id as usize).and_then(|p| p.take()) else { return bad() };
                if o == op::FINISH {
                    entry_or!(storage.finish_file(usb, p), Origin::Storage)
                } else {
                    let _ = storage.abort_file(usb, p);
                    w.u8(OK);
                }
            }
            op::SOURCES => {
                let all = usb.sources();
                w.u8(OK).u32(all.len() as u32);
                for s in all {
                    w.u32(s.drive).u32(s.vol as u32).str(&s.label).u8(s.phone as u8).u8(s.disc as u8);
                }
            }
            op::USB_ROOT => {
                let (Some(drive), Some(vol)) = (r.u32(), r.u32()) else { return bad() };
                match usb.source_root(drive, vol as usize) {
                    Some(e) => {
                        w.u8(OK);
                        self.put(&mut w, Origin::Usb(drive, vol as usize), e);
                    }
                    None => return alloc::vec![code(FsError::Io)],
                }
            }
            op::USB_KIND => {
                let (Some(drive), Some(vol)) = (r.u32(), r.u32()) else { return bad() };
                w.u8(OK).u8(usb.volume_kind(drive, vol as usize).map_or(255, |k| k as u8));
            }
            op::LOADED_PHOTOS => {
                let files = crate::movie::BOOT_FILES.lock();
                let photos: Vec<crate::fs::DirEntry> = files
                    .iter()
                    .enumerate()
                    .filter(|(_, (name, _))| crate::movie::media_kind(name) == Some(crate::movie::Kind::Photo))
                    .map(|(i, (name, bytes))| crate::fs::DirEntry { name: name.clone(), is_dir: false, size: bytes.len() as u64, first_cluster: i as u32, contiguous: true, loc: Vec::new(), mtime: 0 })
                    .collect();
                drop(files);
                list_or!(Ok::<_, FsError>(photos), Origin::Loaded)
            }
            op::BACKUP_OF | op::REVERT | op::REPLACE | op::RECYCLE => {
                let (Some((_, dir)), Some((_, f))) = (handle(&mut r, Some(Origin::Storage)), handle(&mut r, Some(Origin::Storage))) else { return bad() };
                match o {
                    op::BACKUP_OF => {
                        w.u8(OK).u8(storage.backup_of(usb, &dir, &f).is_some() as u8);
                    }
                    op::REVERT => entry_or!(storage.revert(usb, &dir, &f), Origin::Storage),
                    op::REPLACE => {
                        let (Some(ext), Some(data)) = (r.str(), r.bytes()) else { return bad() };
                        entry_or!(storage.replace(usb, &dir, &f, data, &ext), Origin::Storage)
                    }
                    _ => {
                        let from = storage.folder_path(usb, &dir).unwrap_or_default();
                        match storage.recycle(usb, &f, &from) {
                            Ok(name) => {
                                w.u8(OK).str(&name);
                            }
                            Err(e) => return alloc::vec![code(e)],
                        }
                    }
                }
            }
            op::SAVE_COPY => {
                let Some(d) = r.u32() else { return bad() };
                let dir = if d == 0 { None } else { self.get(d).filter(|e| e.0 == Origin::Storage).map(|e| e.1) };
                let (Some(name), Some(ext), Some(data)) = (r.str(), r.str(), r.bytes()) else { return bad() };
                match storage.save_copy(usb, dir.as_ref(), &name, data, &ext) {
                    Ok((dir, e)) => {
                        w.u8(OK);
                        self.put(&mut w, Origin::Storage, dir);
                        self.put(&mut w, Origin::Storage, e);
                    }
                    Err(e) => return alloc::vec![code(e)],
                }
            }
            op::UNRECYCLE => {
                let Some(name) = r.str() else { return bad() };
                match storage.unrecycle(usb, &name) {
                    Ok(back) => {
                        w.u8(OK).str(&back);
                    }
                    Err(e) => return alloc::vec![code(e)],
                }
            }
            op::BOOT_LIST => {
                let Some(folder) = r.str() else { return bad() };
                match crate::display::boot_folder(storage, usb, &folder) {
                    Ok(list) => {
                        w.u8(OK).u32(list.len() as u32);
                        for e in list {
                            self.put(&mut w, Origin::Boot, e);
                        }
                    }
                    Err(_) => return alloc::vec![code(FsError::Io)],
                }
            }
            op::IS_PHONE => {
                let Some(drive) = r.u32() else { return bad() };
                w.u8(OK).u8(usb.is_phone(drive) as u8);
            }
            _ => return bad(),
        }
        w.0
    }
}

/// Part of a file the boot loader loaded (`Origin::Loaded`: its place in `BOOT_FILES`).
fn loaded(f: &crate::fs::DirEntry, off: u64, len: usize) -> Option<Vec<u8>> {
    let files = crate::movie::BOOT_FILES.lock();
    let (_, bytes) = files.get(f.first_cluster as usize)?;
    let s = (off as usize).min(bytes.len());
    Some(bytes[s..(s + len).min(bytes.len())].to_vec())
}

/// The player an app says it is (`hda`'s numbers), one an app may be (0: a game).
fn player(v: u64) -> u32 {
    use crate::hda::*;
    match v as u32 {
        p @ (VIDEOS | MUSIC | VIDEO_EDITOR | SOUND_EDITOR | RECORDER) => p,
        _ => GAMES,
    }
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

/// A core has no more parts of a shared job to take (`smp`): back to the memory it was in
/// before (the kernel's, or an app's whose turn it's in the middle of).
pub fn let_go() {
    let core = arch::this_core();
    arch::Space::leave_root(match core.home() {
        0 => arch::kernel_root(),
        home => home,
    });
}

// ---- giving apps their turns -------------------------------------------------------------------

/// Turns for the app, one after another while it has something to get on with. `one_core`:
/// on the first core, one timed turn.
fn run_turns(link: &Arc<Link>, one_core: bool) {
    loop {
        {
            let mut g = link.proc.lock();
            if let Some(p) = g.as_mut() {
                if crate::guard::run(p.name, || p.turn(link, one_core)).is_none() {
                    // (Theos itself failed while serving it: the app goes, as if it had.)
                    p.stopped = Some(format!("Theos failed while answering it ({})", crate::guard::last()));
                    *link.ended.lock() = p.stopped.clone();
                }
            }
        }
        link.running.store(false, SeqCst);
        // (Waiting for the first core, on another: it's woken to see to it now, not at its
        // next tick.)
        if !one_core && link.desk.load(SeqCst) {
            crate::interrupts::wake_first_core();
        }
        if one_core || !link.wants_turn() || link.running.compare_exchange(false, true, SeqCst, SeqCst).is_err() {
            return;
        }
    }
}

/// Start a turn if the app has something to get on with and none is under way: on a free
/// core, or (with one core) here.
fn kick(link: &Arc<Link>) {
    loop {
        if !link.wants_turn() || link.running.compare_exchange(false, true, SeqCst, SeqCst).is_err() {
            return;
        }
        if !link.wants_turn() {
            link.running.store(false, SeqCst);
            continue;
        }
        break;
    }
    if crate::smp::threads() > 1 {
        let l = link.clone();
        match crate::smp::spawn(Box::new(move || run_turns(&l, false))) {
            Ok(()) => {
                link.refused.store(0, SeqCst);
                return;
            }
            // (Every other core busy, a video being decoded on one, say: at the next tick; and
            // after a few ticks of that, a timed turn here rather than none at all.)
            Err(_) if link.refused.fetch_add(1, SeqCst) < 3 => {
                link.running.store(false, SeqCst);
                return;
            }
            Err(_) => {}
        }
    }
    run_turns(link, true);
}

// ---- an app in a window, as the desktop sees it ----------------------------------------------

/// What came of a separate app's turns since the desktop last asked.
#[derive(Default)]
pub struct Turn {
    /// It finished a new picture: its window wants drawing.
    pub redraw: bool,
    /// Keys it had no use for (the desktop's own, then: Esc closes the window).
    pub passed: Vec<u8>,
    /// It's over: "" if it just finished, or why it was stopped.
    pub ended: Option<String>,
    /// Notices it wants shown (with how many seconds), apps it wants opened, things on the
    /// desktop it wants pointed at (`call::HINT`).
    pub notices: Vec<(String, u64)>,
    pub opens: Vec<String>,
    pub hints: Vec<(u64, u64)>,
    /// What it's reading or working on: (file name, size, title).
    pub recents: Vec<(String, u64, String)>,
    /// What it wants rung, and the notices offering Undo for what it deleted.
    pub rings: Vec<String>,
    pub undos: Vec<String>,
    /// Files it wants opened in another app: (the app's name, the file, its folder), as
    /// `Hosted::file` gives them.
    pub open_in: Vec<(String, u32, u32)>,
}

/// An app that runs separately, as the desktop sees it: started when its window is first
/// drawn, told what happens there, its last finished picture copied into the window. Closing
/// the window ends it.
pub struct Hosted {
    name: &'static str,
    program: &'static Program,
    /// What it's started for (which game).
    arg: u64,
    link: Option<Arc<Link>>,
    /// It couldn't be started: why, until the desktop has heard.
    failed: Option<String>,
    /// A way to go wrong on purpose, for trying this layer (`event::TEST`'s value).
    test: Option<i32>,
    /// The size its window's inside was last told as.
    /// Its window's inside as last told (`event::SIZE`): width, height, and the scale it
    /// draws at.
    size: (i32, i32, u32),
    /// Files it was saving when it ended, to be given up on the first core.
    leftover: Vec<crate::fs::Pending>,
    /// What it has been shown of the files (`wire`'s handles), on the first core's side.
    files: Files,
    /// What it's been asked to open before it started (`call::TAKE_OPEN`'s bytes).
    to_open: Vec<Vec<u8>>,
    /// Files it has written since the desktop last asked (its own, or in Theos storage's
    /// top folder), for the desktop's own copy of what they hold.
    written: Vec<String>,
    /// Whose files its own files are: the person it started for, whoever comes after.
    owner: Option<u32>,
    /// Its window was closed: when it's ended if it hasn't ended itself (`event::CLOSE`).
    closing: Option<u64>,
    /// A media key pressed before it started (the play key opening Music).
    media_waiting: Option<i32>,
    /// Its video picture converted for the screen: which, at what size, the pixels.
    video_px: Option<(u64, usize, usize, Vec<u32>)>,
    /// A button went down in it and is still held (every move goes to it meanwhile).
    held: bool,
}

/// Something the desktop asks an app to open (`Hosted::open`).
pub enum ToOpen {
    /// A file in Theos storage, and the folder it's in.
    Library { dir: crate::fs::DirEntry, entry: crate::fs::DirEntry },
    /// A file on a USB drive, a phone or a disc.
    Usb { drive: u32, vol: usize, entry: crate::fs::DirEntry },
    /// A file by its name (and size, 0 if it isn't known), wherever the app keeps such files.
    Named(String, u64),
    /// Words to look up.
    LookUp(String),
    /// The app's own item by its place in its list (a note, a person).
    Item(u32),
    /// A file another app had open (`Hosted::file`), and its folder.
    Shown(Shown, Option<Shown>),
    /// Photos to show (from Import, Files, the search): where they're from, which to open.
    Photos { origin: String, items: Vec<crate::photos::Source>, open_at: Option<usize> },
}

/// A folder or file one app was shown, to be shown to another (`ToOpen::Shown`).
pub struct Shown(Origin, crate::fs::DirEntry);

impl Hosted {
    pub const fn new(name: &'static str, program: &'static Program, arg: u64) -> Hosted {
        Hosted { name, program, arg, link: None, failed: None, test: None, size: (0, 0, 0), leftover: Vec::new(), files: Files::new(), to_open: Vec::new(), written: Vec::new(), owner: None, closing: None, media_waiting: None, video_px: None, held: false }
    }

    /// Open this in it (from Files, the search, a "carry on" card): the files it's given
    /// are handles of its own (`wire`), and it's told with `event::OPEN`.
    pub fn open(&mut self, what: ToOpen) {
        let mut w = crate::appabi::wire::W::new();
        match what {
            ToOpen::Library { dir, entry } => {
                w.u8(1);
                self.files.put(&mut w, Origin::Storage, dir);
                self.files.put(&mut w, Origin::Storage, entry);
            }
            ToOpen::Usb { drive, vol, entry } => {
                w.u8(2).u32(drive).u32(vol as u32);
                self.files.put(&mut w, Origin::Usb(drive, vol), entry);
            }
            ToOpen::Named(name, size) => {
                w.u8(3).str(&name).u64(size);
            }
            ToOpen::LookUp(t) => {
                w.u8(4).str(&t);
            }
            ToOpen::Item(i) => {
                w.u8(5).u32(i);
            }
            ToOpen::Shown(Shown(o, entry), dir) => match (o, dir) {
                (Origin::Storage, Some(Shown(Origin::Storage, dir))) => {
                    w.u8(1);
                    self.files.put(&mut w, Origin::Storage, dir);
                    self.files.put(&mut w, Origin::Storage, entry);
                }
                (Origin::Usb(drive, vol), _) => {
                    w.u8(2).u32(drive).u32(vol as u32);
                    self.files.put(&mut w, o, entry);
                }
                (Origin::Boot, _) => {
                    w.u8(6);
                    self.files.put(&mut w, Origin::Boot, entry);
                }
                // (A file in Theos storage without its folder: what holds it, looked up.)
                (Origin::Storage, _) => return,
                (Origin::Loaded, _) => return,
            },
            ToOpen::Photos { origin, items, open_at } => {
                use crate::photos::Source;
                w.u8(7).str(&origin).u32(open_at.map_or(u32::MAX, |i| i as u32));
                let mut body = crate::appabi::wire::W::new();
                let mut n = 0u32;
                for src in items {
                    match src {
                        Source::Library { dir, entry } => {
                            body.u8(0);
                            self.files.put(&mut body, Origin::Storage, dir);
                            self.files.put(&mut body, Origin::Storage, entry);
                        }
                        Source::Usb { drive, vol, entry } => {
                            body.u8(1).u32(drive).u32(vol as u32);
                            self.files.put(&mut body, Origin::Usb(drive, vol), entry);
                        }
                        Source::Boot { entry } => {
                            body.u8(2);
                            self.files.put(&mut body, Origin::Boot, entry);
                        }
                        // (Loaded with Theos: by its place among the boot loader's files.)
                        Source::Memory(b) => {
                            let files = crate::movie::BOOT_FILES.lock();
                            let Some(k) = files.iter().position(|(_, f)| f.as_ptr() == b.as_ptr()) else { continue };
                            let e = crate::fs::DirEntry { name: files[k].0.clone(), is_dir: false, size: b.len() as u64, first_cluster: k as u32, contiguous: true, loc: Vec::new(), mtime: 0 };
                            drop(files);
                            body.u8(2);
                            self.files.put(&mut body, Origin::Loaded, e);
                        }
                    }
                    n += 1;
                }
                w.u32(n);
                w.0.extend_from_slice(&body.0);
            }
        }
        self.to_open.push(w.0);
        self.pass_opens();
    }

    fn pass_opens(&mut self) {
        let Some(l) = self.link.clone() else { return };
        if self.to_open.is_empty() {
            return;
        }
        l.to_open.lock().extend(self.to_open.drain(..));
        l.post(Event { kind: event::OPEN, a: 0, b: 0, c: 0, t: 0 });
        kick(&l);
    }

    /// Theos storage or a drive came or went, or files changed (`event::CHANGED`).
    pub fn changed(&mut self) {
        if let Some(l) = &self.link {
            if !l.inbox.lock().iter().any(|e| e.kind == event::CHANGED) {
                l.post(Event { kind: event::CHANGED, a: 0, b: 0, c: 0, t: 0 });
            }
            kick(l);
        }
    }

    /// Its window was closed: it's told (`event::CLOSE`) and given two seconds to keep what
    /// needs keeping and end; then it's ended.
    pub fn close_soft(&mut self) {
        let Some(l) = self.link.clone() else { return };
        if self.closing.is_none() {
            self.closing = Some(ticks() + 2 * HZ);
            l.post(Event { kind: event::CLOSE, a: 0, b: 0, c: 0, t: 0 });
            kick(&l);
        }
    }

    /// A file it was shown, read whole (for `Request::Wallpaper`).
    pub fn read_file(&mut self, handle: u32, storage: &mut crate::library::Storage, usb: &mut crate::usb::Usb) -> Option<Vec<u8>> {
        let (o, f) = self.files.get(handle)?;
        match o {
            Origin::Storage => storage.read_file(usb, &f).ok(),
            Origin::Usb(drive, vol) => usb.read_file(drive, vol, &f).ok(),
            Origin::Boot => crate::display::boot_read_part(storage, usb, &f, 0, f.size as usize),
            Origin::Loaded => loaded(&f, 0, FILE_BYTES),
        }
    }

    /// A file it was shown (and its folder's handle, or 0), as the desktop reads one (for
    /// `Request::PrintPhotos`).
    pub fn source(&self, file: u32, dir: u32) -> Option<crate::photos::Source> {
        use crate::photos::Source;
        let (o, f) = self.files.get(file)?;
        Some(match o {
            Origin::Storage => Source::Library { dir: self.files.get(dir).filter(|d| d.0 == Origin::Storage)?.1, entry: f },
            Origin::Usb(drive, vol) => Source::Usb { drive, vol, entry: f },
            Origin::Boot => Source::Boot { entry: f },
            Origin::Loaded => {
                let files = crate::movie::BOOT_FILES.lock();
                Source::Memory(files.get(f.first_cluster as usize)?.1)
            }
        })
    }

    /// The pointer moved over its window with no button held (only for apps that use it).
    pub fn on_hover(&mut self, x: i32, y: i32, body: Rect) -> bool {
        if let Some(l) = &self.link {
            let mut q = l.inbox.lock();
            if let Some(e) = q.back_mut().filter(|e| e.kind == event::MOVE && e.c == 0) {
                (e.a, e.b) = (x - body.x, y - body.y);
                return false;
            }
        }
        self.tell(Event { kind: event::MOVE, a: x - body.x, b: y - body.y, c: 0, t: 0 })
    }

    /// A folder or file it was shown, by its handle (for `ToOpen::Shown`).
    pub fn file(&self, handle: u32) -> Option<Shown> {
        self.files.get(handle).map(|(o, e)| Shown(o, e))
    }

    /// A media key, or "pause: the computer is going to sleep" (`event::MEDIA`).
    pub fn media(&mut self, what: i32) {
        if self.link.is_none() {
            self.media_waiting = Some(what);
            return;
        }
        let _ = self.tell(Event { kind: event::MEDIA, a: what, b: 0, c: 0, t: 0 });
    }

    /// Something it plays keeps the computer awake (`status::AWAKE`).
    pub fn awake(&self) -> bool {
        self.link.as_ref().is_some_and(|l| l.status.load(SeqCst) & crate::appabi::status::AWAKE != 0)
    }

    /// Undo was pressed on the notice it offered (`call::OFFER_UNDO`).
    pub fn undo(&mut self) {
        let _ = self.tell(Event { kind: event::UNDO, a: 0, b: 0, c: 0, t: 0 });
    }

    /// The files it wrote since this was last asked.
    pub fn take_written(&mut self) -> Vec<String> {
        core::mem::take(&mut self.written)
    }

    /// It saved something in Theos storage since this was last asked.
    pub fn take_stored(&mut self) -> bool {
        core::mem::take(&mut self.files.stored)
    }

    /// What its window's title says now, if it said (`call::TITLE`).
    pub fn title(&self) -> Option<String> {
        self.link.as_ref().and_then(|l| l.title.lock().clone())
    }

    /// The desktop's answer to `Request::Printers`: the printers as `call::PRINTERS` puts
    /// them.
    pub fn answer_printers(&mut self, buf: u64, room: u64, bytes: &[u8]) {
        let Some(l) = self.link.clone() else { return };
        if let Some(p) = l.proc.lock().as_mut() {
            if bytes.len() <= room as usize && p.mem.lock().write(buf, bytes) {
                p.regs.answer(bytes.len() as u64);
            } else {
                p.regs.answer2(call::NONE, bytes.len() as u64);
            }
        }
        l.desk.store(false, SeqCst);
        kick(&l);
    }

    /// Start it without its window being drawn (a hotkey with the window hidden).
    pub fn start_hidden(&mut self) {
        if self.link.is_none() && self.failed.is_none() {
            self.start();
        }
        if let Some(l) = &self.link {
            kick(l);
        }
    }

    /// What it says it's doing: busy (closing its window only hides it), recording.
    pub fn busy(&self) -> bool {
        self.link.as_ref().is_some_and(|l| l.status.load(SeqCst) & crate::appabi::status::BUSY != 0)
    }
    pub fn recording(&self) -> bool {
        self.link.as_ref().is_some_and(|l| l.status.load(SeqCst) & crate::appabi::status::RECORDING != 0)
    }

    /// It may see the screen, and wants to: the desktop's picture (`main`: the main
    /// screen's part of it), what changed this turn, the pointer, the windows (back to front)
    /// and whether its own window is showing, after each of the desktop's turns.
    pub fn wants_screen(&self) -> bool {
        self.program.rights & right::SCREEN != 0 && self.link.as_ref().is_some_and(|l| l.screen_on.load(SeqCst))
    }

    pub fn capture(&mut self, canvas: &Canvas, main: Rect, pointer: Option<(i32, i32)>, changes: &crate::math::diff::TileMap, windows: &[(u16, &str, Rect)], visible: bool) {
        if !self.wants_screen() {
            return;
        }
        let Some(l) = self.link.clone() else { return };
        // (A canvas at the screen's own pixels: the studio gets those, and the places on them.)
        let main = canvas.device_rect(main);
        let pointer = pointer.map(|(x, y)| canvas.device_point(x, y));
        let windows: Vec<(u16, &str, Rect)> = windows.iter().map(|&(id, name, r)| (id, name, canvas.device_rect(r))).collect();
        let (mw, mh) = (main.w.max(0) as usize, main.h.max(0) as usize);
        let mut sc = l.screen.lock();
        if (sc.w, sc.h) != (mw, mh) {
            sc.px = alloc::vec![0; mw * mh];
            (sc.w, sc.h) = (mw, mh);
            sc.map = crate::math::diff::TileMap::new(mw, mh);
            sc.stale = true;
            sc.full = true;
        }
        sc.origin = (main.x, main.y);
        // What changed (or all of it, the first time), copied in and marked for the app.
        let rects: Vec<(usize, usize, usize, usize)> = if sc.stale { alloc::vec![(main.x.max(0) as usize, main.y.max(0) as usize, mw, mh)] } else { changes.rects() };
        sc.stale = false;
        for (x, y, w, h) in rects {
            let (x0, y0) = (x.max(main.x.max(0) as usize), y.max(main.y.max(0) as usize));
            let x1 = (x + w).min(main.x.max(0) as usize + mw).min(canvas.w);
            let y1 = (y + h).min(main.y.max(0) as usize + mh).min(canvas.h);
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let (ox, oy) = (main.x.max(0) as usize, main.y.max(0) as usize);
            for row in y0..y1 {
                let dst = (row - oy) * mw + (x0 - ox);
                sc.px[dst..dst + (x1 - x0)].copy_from_slice(&canvas.px[row * canvas.w + x0..row * canvas.w + x1]);
            }
            sc.map.mark((x0 - ox) as i64, (y0 - oy) as i64, (x1 - x0) as i64, (y1 - y0) as i64);
        }
        sc.windows = windows.iter().map(|&(id, name, r)| (id, String::from(name), Rect::new(r.x - main.x, r.y - main.y, r.w, r.h))).collect();
        let p = pointer.map(|(x, y)| (x - main.x, y - main.y)).filter(|&(x, y)| x >= 0 && y >= 0 && x < main.w && y < main.h).unwrap_or((-1, -1));
        let moved = p != sc.pointer;
        sc.pointer = p;
        let news = sc.full || sc.map.any() || moved;
        drop(sc);
        if news {
            let mut q = l.inbox.lock();
            let e = Event { kind: event::SCREEN, a: p.0, b: p.1, c: visible as i32, t: 0 };
            match q.iter().position(|e| e.kind == event::SCREEN) {
                Some(i) => q[i] = e,
                None if q.len() < 512 => q.push_back(e),
                None => {}
            }
            drop(q);
            kick(&l);
        }
    }

    /// A click on the desktop (`x`, `y` on the desktop's picture), for an app that sees the
    /// screen.
    pub fn clicked(&mut self, x: i32, y: i32) {
        if self.wants_screen() {
            let o = self.link.as_ref().map(|l| l.screen.lock().origin).unwrap_or((0, 0));
            self.tell(Event { kind: event::CLICK, a: x - o.0, b: y - o.1, c: 0, t: 0 });
        }
    }

    /// Ctrl+Alt+R (1) or Ctrl+Alt+P (2), from anywhere, for a program with the hotkeys right
    /// (started if it isn't).
    pub fn hotkey(&mut self, k: i32) {
        if self.program.rights & right::HOTKEYS == 0 {
            return;
        }
        self.start_hidden();
        self.tell(Event { kind: event::HOTKEY, a: k, b: 0, c: 0, t: 0 });
    }

    /// The app goes wrong on purpose the next time it has a turn (boot option "failtest").
    pub fn test(&mut self, how: i32) {
        self.test = Some(how);
    }

    /// Tell it something happened (it's handled on another core: the picture follows).
    fn tell(&mut self, e: Event) -> bool {
        // (Not started yet: its window's first drawing starts it, so draw it.)
        let Some(l) = &self.link else { return true };
        l.post(e);
        kick(l);
        false
    }

    fn start(&mut self) {
        match Process::start(self.name, self.program, self.arg) {
            Ok(p) => {
                let link = Arc::new(Link {
                    proc: Mutex::new(Some(p)),
                    inbox: Mutex::new(VecDeque::new()),
                    picture: Mutex::new(Picture { px: Vec::new(), w: 0, h: 0, fresh: false }),
                    running: AtomicBool::new(false),
                    cores: AtomicU64::new(0),
                    seen: AtomicU64::new(ticks()),
                    stop: Mutex::new(None),
                    stopping: AtomicBool::new(false),
                    frame_at: AtomicU64::new(0),
                    front: AtomicBool::new(true),
                    desk: AtomicBool::new(false),
                    idle: AtomicBool::new(false),
                    ended: Mutex::new(None),
                    refused: AtomicU64::new(0),
                    status: AtomicU64::new(0),
                    screen_on: AtomicBool::new(false),
                    screen: Mutex::new(ScreenCopy { px: Vec::new(), w: 0, h: 0, origin: (0, 0), map: crate::math::diff::TileMap::new(0, 0), full: true, stale: true, windows: Vec::new(), pointer: (-1, -1) }),
                    desk_on: AtomicBool::new(false),
                    mic_on: AtomicBool::new(false),
                    camera_on: AtomicBool::new(false),
                    camera_seen: AtomicU64::new(0),
                    desk_left: Mutex::new(VecDeque::new()),
                    mic_left: Mutex::new(Vec::new()),
                    saves: Mutex::new(Vec::new()),
                    notices: Mutex::new(Vec::new()),
                    opens: Mutex::new(Vec::new()),
                    hints: Mutex::new(Vec::new()),
                    title: Mutex::new(None),
                    recents: Mutex::new(Vec::new()),
                    to_open: Mutex::new(VecDeque::new()),
                    rings: Mutex::new(Vec::new()),
                    undos: Mutex::new(Vec::new()),
                    open_in: Mutex::new(Vec::new()),
                    video: Mutex::new(None),
                    video_new: AtomicBool::new(false),
                    full: AtomicBool::new(false),
                    passed: Mutex::new(Vec::new()),
                });
                self.link = Some(link);
                self.size = (0, 0, 0);
                self.pass_opens();
                if let Some(what) = self.media_waiting.take() {
                    self.media(what);
                }
            }
            Err(why) => {
                kprintln!("user: {} couldn't be started: {}", self.name, why);
                self.failed = Some(String::from(why));
            }
        }
    }

    pub fn draw(&mut self, c: &mut Canvas, body: Rect) {
        // (Opened again while the last one was still keeping its things: that one ends.)
        if self.closing.take().is_some() {
            self.end();
        }
        if self.link.is_none() && self.failed.is_none() {
            self.start();
        }
        let Some(l) = self.link.clone() else {
            c.fill_rect(body.x, body.y, body.w, body.h, self.program.background);
            return;
        };
        let (w, h) = (body.w.clamp(1, 8192), body.h.clamp(1, 8192));
        // (On a canvas at the screen's own pixels, an app that can draws at them too.)
        let sc = if c.scale != 2 && l.status.load(SeqCst) & crate::appabi::status::NATIVE != 0 { c.scale } else { 2 };
        if self.size != (w, h, sc) {
            self.size = (w, h, sc);
            l.post(Event { kind: event::SIZE, a: w, b: h, c: sc as i32, t: 0 });
        }
        let want = if sc == 2 { (w, h) } else { ((w * sc as i32 + 1) / 2, (h * sc as i32 + 1) / 2) };
        if let Some(how) = self.test.take() {
            kprintln!("user: fail test: {} is asked to go wrong (kind {})", self.name, how);
            l.post(Event { kind: event::TEST, a: how, b: 0, c: 0, t: 0 });
        }
        kick(&l);
        let mut pic = l.picture.lock();
        if pic.w == 0 {
            drop(pic);
            c.fill_rect(body.x, body.y, body.w, body.h, self.program.background);
            return;
        }
        if (pic.w as i32, pic.h as i32) != want {
            // (Its picture at the window's old size, until the new one comes.)
            c.fill_rect(body.x, body.y, body.w, body.h, self.program.background);
        }
        // (Drawn at the screen's own pixels: placed as it is; else enlarged into place.)
        if sc != 2 && (pic.w as i32, pic.h as i32) == want {
            c.put_pixels_sharp(&pic.px, pic.w, pic.h, body.x, body.y);
        } else {
            c.put_pixels(&pic.px, pic.w, pic.h, body.x, body.y);
        }
        pic.fresh = false;
        drop(pic);
        self.draw_video(c, body);
    }

    /// Its video picture (`call::VIDEO_FRAME`) over its window: on the display engine's overlay
    /// plane where that can be (the key colour where it shows through), else converted on
    /// every core (once a picture: kept for redraws).
    pub fn draw_video(&mut self, c: &mut Canvas, body: Rect) {
        let Some(l) = self.link.clone() else { return };
        let g = l.video.lock();
        let Some((f, r, id)) = g.as_ref() else {
            self.video_px = None;
            return;
        };
        let place = Rect::new(body.x + r.x, body.y + r.y, r.w.min(body.w - r.x), r.h.min(body.h - r.y));
        if place.w <= 1 || place.h <= 1 {
            return;
        }
        // (On a canvas at the screen's own pixels, its place there: the picture is converted
        // at that size.)
        let place = c.device_rect(place);
        // (The overlay plane takes screen places: a picture wholly on the screen. It shows
        // through where the app painted the key colour.)
        if crate::intel::overlay_ok() && place.x >= 0 && place.y >= 0 {
            let at = (place.x as u32, place.y as u32, place.w as u32, place.h as u32);
            if crate::intel::overlay_frame(&f.y, &f.u, &f.v, f.stride, (f.crop_x, f.crop_y), f.width, f.height, f.bt709, f.full_range, at) {
                self.video_px = None;
                return;
            }
        }
        let (w, h) = (place.w as usize, place.h as usize);
        if !self.video_px.as_ref().is_some_and(|v| v.0 == *id && v.1 == w && v.2 == h) {
            self.video_px = Some((*id, w, h, crate::videoplane::to_screen(f, w, h)));
        }
        drop(g);
        // Where the app left the key colour, the picture; what it drew over it stays.
        let Some((_, w, h, px)) = &self.video_px else { return };
        let clip = c.device_clip();
        for row in 0..*h as i32 {
            let y = place.y + row;
            if y < clip.y || y >= clip.y + clip.h || y < 0 || y as usize >= c.h {
                continue;
            }
            let x0 = place.x.max(clip.x).max(0);
            let x1 = (place.x + *w as i32).min(clip.x + clip.w).min(c.w as i32);
            if x1 <= x0 {
                continue;
            }
            let base = y as usize * c.w;
            let src = row as usize * w;
            for x in x0..x1 {
                let d = &mut c.px[base + x as usize];
                if *d & 0xFF_FFFF == crate::appabi::VIDEO_KEY {
                    *d = px[src + (x - place.x) as usize];
                }
            }
        }
    }

    /// A new video picture came (or it went) since this was last asked.
    pub fn video_new(&mut self) -> bool {
        self.link.as_ref().is_some_and(|l| l.video_new.swap(false, SeqCst))
    }

    /// Where its video picture is on the screen, inside its window's `body`.
    pub fn video_place(&self, body: Rect) -> Option<Rect> {
        let l = self.link.as_ref()?;
        let g = l.video.lock();
        let (_, r, _) = g.as_ref()?;
        Some(Rect::new(body.x + r.x, body.y + r.y, r.w.min(body.w - r.x), r.h.min(body.h - r.y)))
    }

    /// It wants every move and button as they are (`event::MOUSE`: the 3D Editor).
    pub fn wants_mouse(&self) -> bool {
        self.link.as_ref().is_some_and(|l| l.status.load(SeqCst) & crate::appabi::status::MOUSE != 0)
    }

    /// It holds the pointer: a button went down in it and is held, or something follows the
    /// pointer about (`status::CAPTURED`). Every move goes to it, wherever the pointer is.
    pub fn captured(&self) -> bool {
        self.held || self.link.as_ref().is_some_and(|l| l.status.load(SeqCst) & crate::appabi::status::CAPTURED != 0)
    }

    /// The pointer moved or a button changed, for an app that wants them as they are
    /// (`wants_mouse`): `buttons` held now and `prev` before (1 left, 2 right, 4 middle).
    pub fn on_mouse(&mut self, x: i32, y: i32, buttons: u8, prev: u8, body: Rect) -> bool {
        self.held = buttons != 0 && (self.held || prev == 0);
        let (a, b, c) = (x - body.x, y - body.y, buttons as i32 | (prev as i32) << 8);
        // (Several moves with the same buttons before the app's next turn: only the last.)
        if buttons == prev {
            if let Some(l) = &self.link {
                let mut q = l.inbox.lock();
                if let Some(e) = q.back_mut().filter(|e| e.kind == event::MOUSE && e.c == c) {
                    (e.a, e.b) = (a, b);
                    return false;
                }
            }
        }
        self.tell(Event { kind: event::MOUSE, a, b, c, t: 0 })
    }

    /// It wants the main screen to itself (a video full screen: `call::FULLSCREEN`).
    pub fn wants_full(&self) -> bool {
        self.link.as_ref().is_some_and(|l| l.full.load(SeqCst))
    }

    /// A button went down in its window (`right`: the right one).
    pub fn on_press(&mut self, x: i32, y: i32, body: Rect, right: bool) -> bool {
        self.tell(Event { kind: event::PRESS, a: x - body.x, b: y - body.y, c: if right { 2 } else { 1 }, t: 0 })
    }

    /// The pointer moved with the button held.
    pub fn on_drag(&mut self, x: i32, y: i32, body: Rect) -> bool {
        // (Several moves before the app's next turn: only the last matters.)
        if let Some(l) = &self.link {
            let mut q = l.inbox.lock();
            if let Some(e) = q.back_mut().filter(|e| e.kind == event::MOVE) {
                (e.a, e.b) = (x - body.x, y - body.y);
                return false;
            }
        }
        self.tell(Event { kind: event::MOVE, a: x - body.x, b: y - body.y, c: 1, t: 0 })
    }

    pub fn on_release(&mut self, x: i32, y: i32, body: Rect) -> bool {
        self.tell(Event { kind: event::RELEASE, a: x - body.x, b: y - body.y, c: 1, t: 0 })
    }

    pub fn on_wheel(&mut self, steps: i32, x: i32, y: i32, body: Rect) -> bool {
        self.tell(Event { kind: event::WHEEL, a: steps, b: x - body.x, c: y - body.y, t: 0 })
    }

    /// A key (down or up). The app says later if it had no use for it (`Turn::passed`).
    pub fn on_key(&mut self, sc: u8) -> Option<bool> {
        self.link.as_ref()?;
        self.tell(Event { kind: event::KEY, a: sc as i32, b: 0, c: 0, t: 0 });
        Some(false)
    }

    /// Its window came to the front (or another did).
    pub fn focus(&mut self, front: bool) {
        let Some(l) = &self.link else { return };
        if l.front.swap(front, SeqCst) != front {
            if !front && crate::hda::owner() == crate::hda::GAMES {
                crate::hda::stop(crate::hda::GAMES);
            }
            self.tell(Event { kind: event::FOCUS, a: front as i32, b: 0, c: 0, t: 0 });
        }
    }

    /// Each tick: the frame it asked for (if its window is showing), turns given, an app that
    /// has stopped answering stopped, and what came of it all.
    pub fn tick(&mut self, now: u64, visible: bool) -> Turn {
        let mut t = Turn { ended: self.failed.take(), ..Turn::default() };
        if self.closing.is_some_and(|at| now >= at) {
            kprintln!("user: {} didn't end in time after its window closed", self.name);
            self.closing = None;
            self.end();
            t.ended = Some(String::new());
        }
        let Some(l) = self.link.clone() else { return t };
        let at = l.frame_at.load(SeqCst);
        // (A program at work, a recording say, gets its frames hidden or not.)
        let visible = visible || l.status.load(SeqCst) & crate::appabi::status::BUSY != 0;
        if visible && at != 0 && now >= at {
            l.frame_at.store(0, SeqCst);
            if !l.inbox.lock().iter().any(|e| e.kind == event::FRAME) {
                l.post(Event { kind: event::FRAME, a: now as i32, b: 0, c: 0, t: 0 });
            }
        }
        if l.running.load(SeqCst) && !l.desk.load(SeqCst) && !l.idle.load(SeqCst) && now > l.seen.load(SeqCst) + PATIENCE * HZ && !l.stopping.load(SeqCst) {
            kprintln!("user: {} hasn't answered for {} seconds: stopping it", self.name, PATIENCE);
            l.ask_stop(format!("it didn't answer for {} seconds", PATIENCE));
        }
        // (The pretend camera's pictures, for an app that watches it: boot option testcamera.)
        if l.camera_on.load(SeqCst) {
            crate::uvc::test_frame(now);
        }
        kick(&l);
        {
            let mut pic = l.picture.lock();
            t.redraw = pic.fresh;
            pic.fresh = false;
        }
        t.passed = core::mem::take(&mut *l.passed.lock());
        t.notices = core::mem::take(&mut *l.notices.lock());
        t.opens = core::mem::take(&mut *l.opens.lock());
        t.hints = core::mem::take(&mut *l.hints.lock());
        t.recents = core::mem::take(&mut *l.recents.lock());
        t.rings = core::mem::take(&mut *l.rings.lock());
        t.undos = core::mem::take(&mut *l.undos.lock());
        t.open_in = core::mem::take(&mut *l.open_in.lock());
        if let Some(why) = l.ended.lock().take() {
            t.ended = Some(why);
        }
        if t.ended.is_some() {
            self.end();
        }
        t
    }

    /// Each tick, on the first core (which alone may use storage): files it was saving when
    /// it ended given up, and the file it asked for, if it waits for one: read or written
    /// (in Theos storage's top folder, where its program may), or a recording begun, a piece
    /// of it written, finished (in Videos > Recordings).
    pub fn serve(&mut self, storage: &mut crate::library::Storage, usb: &mut crate::usb::Usb, person: u32, settings: &crate::settings::Settings) {
        for p in core::mem::take(&mut self.leftover) {
            let _ = storage.abort_file(usb, p);
        }
        // (Files it was writing a piece at a time when it ended: given up.)
        if self.link.is_none() {
            for (_, p) in self.files.pending.iter_mut().filter_map(|p| p.take()) {
                let _ = storage.abort_file(usb, p);
            }
        }
        let Some(l) = self.link.clone() else { return };
        // (Its own files are the person's it started for, even after someone else comes.)
        let person = *self.owner.get_or_insert(person);
        if !l.desk.load(SeqCst) || l.running.load(SeqCst) {
            return;
        }
        {
            let mut g = l.proc.lock();
            let Some(p) = g.as_mut() else { return };
            let have = storage.library.is_some();
            match p.desk.take() {
                Some(DeskCall::Read { name, buf, room }) => match have.then(|| storage.read_root_file(usb, &name)).flatten() {
                    Some(data) => {
                        let n = data.len().min(room as usize);
                        if p.mem.lock().write(buf, &data[..n]) {
                            p.regs.answer(data.len() as u64);
                        } else {
                            p.stopped = Some(String::from("it asked for a file to be read where it has no memory"));
                            *l.ended.lock() = p.stopped.clone();
                        }
                    }
                    None => p.regs.answer(call::NONE),
                },
                Some(DeskCall::Write { name, data }) => {
                    let ok = have && storage.write_root_file(usb, &name, &data).map_err(|e| kprintln!("user: {} couldn't save {}: {:?}", self.name, name, e)).is_ok();
                    if ok {
                        self.written.push(name);
                    }
                    p.regs.answer(if ok { 0 } else { call::NONE });
                }
                Some(DeskCall::SaveBegin { name, total, buf, room }) => {
                    let begun = (|| -> Result<(crate::fs::Pending, String), crate::fs::FsError> {
                        let root = storage.root(usb)?;
                        let videos = match storage.list(usb, &root)?.into_iter().find(|e| e.is_dir && e.name.eq_ignore_ascii_case("Videos")) {
                            Some(e) => e,
                            None => storage.mkdir_in(usb, &root, "Videos")?,
                        };
                        let dir = match storage.list(usb, &videos)?.into_iter().find(|e| e.is_dir && e.name == "Recordings") {
                            Some(e) => e,
                            None => storage.mkdir_in(usb, &videos, "Recordings")?,
                        };
                        let names = storage.names_in(usb, &dir)?;
                        let name = crate::library::unique_name(&names, &name, total).unwrap_or_else(|| name.replace(".mp4", " (2).mp4"));
                        Ok((storage.begin_file(usb, &dir, &name, total)?, name))
                    })();
                    match begun.ok().filter(|_| have) {
                        Some((pending, name)) => {
                            let mut saves = l.saves.lock();
                            let handle = saves.iter().position(|s| s.is_none()).unwrap_or(saves.len());
                            if handle == saves.len() {
                                saves.push(None);
                            }
                            saves[handle] = Some(pending);
                            let n = name.len().min(room as usize);
                            let _ = p.mem.lock().write(buf, &name.as_bytes()[..n]);
                            p.regs.answer2(handle as u64, n as u64);
                        }
                        None => p.regs.answer(call::NONE),
                    }
                }
                Some(DeskCall::SavePart { handle, at, data }) => {
                    let saves = l.saves.lock();
                    let ok = saves.get(handle as usize).and_then(|s| s.as_ref()).is_some_and(|pending| storage.write_part(usb, pending, at, &data).is_ok());
                    p.regs.answer(if ok { 0 } else { call::NONE });
                }
                Some(DeskCall::Fs { req, buf, room }) => {
                    let reply = match self.files.cache.take() {
                        Some((q, r)) if q == req => r,
                        _ => {
                            use crate::appabi::wire::{op, OK};
                            let reply = self.files.serve(storage, usb, &req);
                            let writes = [op::SAVE, op::CREATE, op::MKDIR, op::FINISH, op::REPLACE, op::SAVE_COPY, op::REVERT, op::RECYCLE, op::UNRECYCLE];
                            if reply.first() == Some(&OK) && req.first().is_some_and(|o| writes.contains(o)) {
                                self.files.stored = true;
                            }
                            reply
                        }
                    };
                    if reply.len() > room as usize {
                        p.regs.answer2(call::NONE, reply.len() as u64);
                        self.files.cache = Some((req, reply));
                    } else if p.mem.lock().write(buf, &reply) {
                        p.regs.answer(reply.len() as u64);
                    } else {
                        p.stopped = Some(String::from("it asked for a file's reply to be put where it has no memory"));
                        *l.ended.lock() = p.stopped.clone();
                    }
                }
                Some(DeskCall::OwnRead { name, buf, room }) => {
                    let f = crate::people::own_file(&name, person);
                    match have.then(|| storage.read_root_file(usb, &f)).flatten() {
                        Some(data) => {
                            let n = data.len().min(room as usize);
                            let _ = p.mem.lock().write(buf, &data[..n]);
                            p.regs.answer(data.len() as u64);
                        }
                        None => p.regs.answer(call::NONE),
                    }
                }
                Some(DeskCall::OwnWrite { name, data }) => {
                    let f = crate::people::own_file(&name, person);
                    let ok = have && storage.write_root_file(usb, &f, &data).map_err(|e| kprintln!("user: {} couldn't save {}: {:?}", self.name, f, e)).is_ok();
                    if ok {
                        self.written.push(name);
                    }
                    p.regs.answer(if ok { 0 } else { call::NONE });
                }
                Some(DeskCall::Settings { buf, room }) => {
                    let t = settings.to_text();
                    let n = t.len().min(room as usize);
                    let _ = p.mem.lock().write(buf, &t.as_bytes()[..n]);
                    p.regs.answer(n as u64);
                }
                Some(d @ (DeskCall::SavePhoto { .. } | DeskCall::Printers { .. } | DeskCall::Print { .. } | DeskCall::Wallpaper { .. } | DeskCall::PrintPhotos { .. } | DeskCall::Settings2 { .. } | DeskCall::Slideshow)) => {
                    // (The desktop does these: `take_request`.)
                    p.desk = Some(d);
                    return;
                }
                Some(DeskCall::SaveEnd { handle, keep }) => {
                    let pending = l.saves.lock().get_mut(handle as usize).and_then(|s| s.take());
                    let ok = match pending {
                        Some(pending) if keep => storage.finish_file(usb, pending).is_ok(),
                        Some(pending) => storage.abort_file(usb, pending).is_ok(),
                        None => false,
                    };
                    p.regs.answer(if ok { 0 } else { call::NONE });
                }
                None => {}
            }
        }
        l.desk.store(false, SeqCst);
        kick(&l);
    }

    /// Something only the desktop itself can do for it (a photo kept in Photos), if it waits
    /// for one: done, the desktop answers with `answer`.
    pub fn take_request(&mut self) -> Option<Request> {
        let l = self.link.clone()?;
        if !l.desk.load(SeqCst) || l.running.load(SeqCst) {
            return None;
        }
        let mut g = l.proc.lock();
        let p = g.as_mut()?;
        match p.desk.take() {
            Some(DeskCall::SavePhoto { folder, name, data }) => Some(Request::SavePhoto { folder, name, data }),
            Some(DeskCall::Printers { buf, room }) => Some(Request::Printers { buf, room }),
            Some(DeskCall::Print { printer, layout }) => Some(Request::Print { pages: core::mem::take(&mut p.pages), printer, layout }),
            Some(DeskCall::Wallpaper { file, picture }) => Some(Request::Wallpaper { file, picture }),
            Some(DeskCall::PrintPhotos { printer, layout, photos }) => Some(Request::PrintPhotos { printer, layout, photos }),
            Some(DeskCall::Settings2 { changes }) => Some(Request::ChangeSettings { changes }),
            Some(DeskCall::Slideshow) => Some(Request::Slideshow),
            other => {
                p.desk = other;
                None
            }
        }
    }

    /// The desktop's answer to a request (`take_request`): 0 done, or `call::NONE`.
    pub fn answer(&mut self, v: u64) {
        let Some(l) = self.link.clone() else { return };
        if let Some(p) = l.proc.lock().as_mut() {
            p.regs.answer(v);
        }
        l.desk.store(false, SeqCst);
        kick(&l);
    }

    /// Its window was closed: the program ends, and its memory is Theos's again (once the
    /// core running it, if one is, has let it go).
    pub fn closed(&mut self) {
        self.end();
        self.failed = None;
        self.test = None;
    }

    fn end(&mut self) {
        self.owner = None;
        self.closing = None;
        self.video_px = None;
        self.held = false;
        let Some(l) = self.link.take() else { return };
        l.ask_stop(String::from("its window was closed"));
        self.leftover.extend(l.saves.lock().iter_mut().filter_map(|s| s.take()));
        if crate::hda::owner() == crate::hda::GAMES && l.front.load(SeqCst) {
            crate::hda::stop(crate::hda::GAMES);
        }
        // (The last to let go of it frees it: here, or the core running it: `Link`'s drop.)
    }

    /// How many ticks until it next wants looking at (None: nothing until something happens
    /// in its window).
    pub fn soon(&self, now: u64) -> Option<u64> {
        if self.failed.is_some() {
            return Some(0);
        }
        let l = self.link.as_ref()?;
        if l.running.load(SeqCst) || l.desk.load(SeqCst) || l.ended.lock().is_some() || l.picture.lock().fresh || !l.inbox.lock().is_empty() {
            return Some(0);
        }
        match l.frame_at.load(SeqCst) {
            0 => None,
            at => Some(at.saturating_sub(now)),
        }
    }

    /// It's open (its program running).
    pub fn running(&self) -> bool {
        self.link.is_some()
    }
}

impl Drop for Hosted {
    fn drop(&mut self) {
        self.end();
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        // (What it listened to or watched, let go.)
        let held = [self.desk_on.load(SeqCst), self.mic_on.load(SeqCst), self.camera_on.load(SeqCst)];
        if held[0] {
            crate::hda::tap_on(false);
        }
        if held[1] {
            crate::hda::record_stop();
        }
        if held[2] {
            crate::uvc::CAMERA.lock().want = false;
        }
        if held.iter().any(|&h| h) {
            let what: Vec<&str> = ["the computer's sound", "the microphone", "the camera"].into_iter().zip(held).filter(|w| w.1).map(|w| w.0).collect();
            kprintln!("user: let go of {} for it", what.join(", "));
        }
        // (Its last video picture let go first, so the heap's figure is what's left.)
        self.video.lock().take();
        if let Some(p) = self.proc.get_mut().take() {
            let (name, before) = (p.name, p.heap_before);
            drop(p);
            kprintln!("user: Theos's heap holds {} KiB ({} KiB before {} was started)", crate::memory::heap_use().1 / 1024, before / 1024, name);
        }
    }
}

// ---- PCs: ring 3 -----------------------------------------------------------------------------

#[cfg(target_arch = "x86_64")]
mod pc {
    //! An app on a PC runs in ring 3 with its own top-level page table: its own pages in
    //! the lower half, marked for ring 3, and the kernel's half the same in every one (the
    //! same lower tables, so nothing can differ), marked for ring 0 only. It comes back into
    //! Theos three ways, each onto a stack of the core's own that the processor switches to
    //! by itself (its TSS's), at whose top the core keeps what it needs (`Core`):
    //!
    //! - `int 0x80`, a call. Its registers are saved, and `run`, which let the app go,
    //!   returns into the kernel as it was: the call is then served by ordinary code.
    //! - An interrupt. The handler runs and goes back to the app, like any other. But the
    //!   timer's (on the first core, the only one the timer interrupts), once the app's
    //!   turn is over, sends it back not to where it was but to a page of Theos's in the
    //!   app's space that holds one instruction, `int 0x81`: that saves the app's
    //!   registers just as a call does, and where it really was is put back among them.
    //!   Theos stopping an app on another core sends that core an interrupt of its own
    //!   (`VEC_STOP`).
    //! - A fault (an address that isn't its own, an instruction it may not use, a
    //!   division by zero). The processor's exception handlers ask `fault` first: if it
    //!   happened in ring 3 it's the app's, and `run` returns saying so.

    use super::*;
    use core::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64};
    use x86_64::structures::idt::InterruptStackFrame;

    /// x86-64 in a program file's header.
    pub const MACHINE: usize = 0x3E;
    /// The page that ends a turn: `int 0x81`, then (never reached) a jump to itself.
    pub const TURN_CODE: [u8; 4] = [0xCD, 0x81, 0xEB, 0xFE];

    /// Ring 3's data and code segments in each core's GDT (`interrupts.rs` puts them there).
    pub const USER_SS: u16 = 0x28 | 3;
    pub const USER_CS: u16 = 0x30 | 3;
    /// The interrupt that stops an app running on another core.
    pub const VEC_STOP: u8 = 0x82;

    /// The stack each core's processor switches to when something brings it out of ring 3.
    const TRAP_STACK: usize = 32 * 1024;

    /// What a core keeps for running apps, at the top of its trap stack (the stubs below
    /// find the first two words just above the processor's five).
    #[repr(C, align(16))]
    pub struct Core {
        /// The kernel's stack pointer while an app runs here, and where its registers go.
        krsp: u64,
        cur: u64,
        id: u32,
        /// Its place in `CORES`.
        pub slot: u32,
        /// When the app's turn is over (`cpu::now_us`), and where it was when the timer
        /// sent it to the turn page.
        deadline: AtomicU64,
        was_at: AtomicU64,
        /// Theos wants the app running here stopped.
        stop: AtomicBool,
        /// The last fault: its name, the instruction, and the address it was after.
        fault: Mutex<(&'static str, u64, Option<u64>)>,
        /// The address space to come back to after parts of shared work (0: the kernel's).
        home: AtomicU64,
    }

    /// The kernel's own top-level page table.
    pub fn kernel_root() -> u64 {
        KERNEL_ROOT.load(SeqCst)
    }

    impl Core {
        pub fn set_home(&self, root: u64) {
            self.home.store(root, SeqCst);
        }
        pub fn home(&self) -> u64 {
            self.home.load(SeqCst)
        }

        /// A turn or a part begins here: a stop asked of whatever ran here before is no longer
        /// meant (the app being stopped is told by its own flag).
        pub fn fresh(&self) {
            self.stop.store(false, SeqCst);
        }
    }

    static CORES: [AtomicPtr<Core>; layout::MAX_CORES as usize] = [const { AtomicPtr::new(core::ptr::null_mut()) }; layout::MAX_CORES as usize];
    static COUNT: AtomicU32 = AtomicU32::new(0);

    /// This core's trap stack and `Core`, made (or made again, after deep sleep) for it:
    /// answers where its stack starts, for its TSS.
    pub fn new_core() -> u64 {
        let id = core_id();
        let block = unsafe { alloc::alloc::alloc_zeroed(Layout::from_size_align(TRAP_STACK + core::mem::size_of::<Core>(), 16).unwrap()) };
        assert!(!block.is_null(), "no memory for a core's trap stack");
        let c = unsafe { block.add(TRAP_STACK) } as *mut Core;
        // Its old place, if it had one; else the next.
        let slot = (0..COUNT.load(SeqCst) as usize).find(|&i| unsafe { CORES[i].load(SeqCst).as_ref() }.is_some_and(|k| k.id == id)).unwrap_or_else(|| COUNT.fetch_add(1, SeqCst) as usize);
        assert!(slot < CORES.len(), "too many cores");
        unsafe { core::ptr::write(c, Core { krsp: 0, cur: 0, id, slot: slot as u32, deadline: AtomicU64::new(u64::MAX), was_at: AtomicU64::new(0), stop: AtomicBool::new(false), fault: Mutex::new(("", 0, None)), home: AtomicU64::new(0) }) };
        CORES[slot].store(c, SeqCst);
        c as u64
    }

    /// This core's `Core`.
    pub fn this_core() -> &'static Core {
        let id = core_id();
        (0..COUNT.load(SeqCst) as usize).find_map(|i| unsafe { CORES[i].load(SeqCst).as_ref() }.filter(|k| k.id == id)).expect("a core without a trap stack")
    }

    /// Tell the cores in `mask` (places in `CORES`) to stop the app they're running.
    pub fn stop_cores(mask: u64) {
        for slot in 0..COUNT.load(SeqCst) as usize {
            if mask & 1 << slot == 0 {
                continue;
            }
            if let Some(c) = unsafe { CORES[slot].load(SeqCst).as_ref() } {
                c.stop.store(true, SeqCst);
                if c.id != core_id() {
                    crate::interrupts::send_ipi(c.id, VEC_STOP as u32);
                }
            }
        }
    }

    /// The kernel's own top-level page table (physical).
    static KERNEL_ROOT: AtomicU64 = AtomicU64::new(0);
    /// The processor can mark pages as not for running (EFER's NXE is on).
    static NX: AtomicBool = AtomicBool::new(false);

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
        /// Starting at `entry` with `stack_top`, the three values in its first registers.
        pub fn new(entry: u64, stack_top: u64, args: [u64; 3]) -> Box<Regs> {
            let mut r = Box::new(Regs { g: [0; 15], rip: entry, rflags: 0x202, rsp: stack_top - 8, spare: [0; 2], fx: [0; 512] });
            (r.g[5], r.g[4], r.g[3]) = (args[0], args[1], args[2]);
            // A clean floating-point state: the x87 control word and MXCSR at their defaults.
            r.fx[0..2].copy_from_slice(&0x037Fu16.to_le_bytes());
            r.fx[24..28].copy_from_slice(&0x1F80u32.to_le_bytes());
            r
        }
        pub fn number(&self) -> u64 {
            self.g[0]
        }
        pub fn arg(&self, i: usize) -> u64 {
            self.g[[5, 4, 3, 9][i]]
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
    unsafe extern "C" fn enter(regs: *mut Regs, core: *mut Core) -> u64 {
        core::arch::naked_asm!(
            "push rbx",
            "push rbp",
            "push r12",
            "push r13",
            "push r14",
            "push r15",
            "mov [rsi], rsp",
            "mov [rsi + 8], rdi",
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
            ss = const USER_SS as i32,
            cs = const USER_CS as i32,
        )
    }

    /// Where `int 0x80` and `int 0x81` arrive: on the core's trap stack, the processor's
    /// five words about where the app was, and the core's `Core` just above them. The app's
    /// registers saved, the kernel's stack taken up again, and `enter` returns.
    macro_rules! gate {
        ($name:ident, $left:literal) => {
            #[unsafe(naked)]
            unsafe extern "C" fn $name() {
                core::arch::naked_asm!(
                    "cld",
                    "push rax",
                    "mov rax, [rsp + 56]",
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
                    "pop rbx",
                    "fxsave64 [rax + 160]",
                    "mov rsp, [rsp]",
                    "pop r15",
                    "pop r14",
                    "pop r13",
                    "pop r12",
                    "pop rbp",
                    "pop rbx",
                    concat!("mov eax, ", $left),
                    "ret",
                )
            }
        };
    }
    gate!(gate_call, "1");
    gate!(gate_turn, "2");

    /// From a fault's or a stop's handler: the app's registers are left (it won't run
    /// again), the kernel's stack as `enter` left it taken up, and `enter` returns 3.
    #[unsafe(naked)]
    unsafe extern "C" fn leave(core: *const Core) -> ! {
        core::arch::naked_asm!(
            "cld",
            "mov rsp, [rdi]",
            "pop r15",
            "pop r14",
            "pop r13",
            "pop r12",
            "pop rbp",
            "pop rbx",
            "mov eax, 3",
            "ret",
        )
    }

    /// The addresses the IDT's entries 0x80 and 0x81 go to.
    pub fn gates() -> (u64, u64) {
        (gate_call as *const () as u64, gate_turn as *const () as u64)
    }

    /// Part of a program was just written into memory: nothing to do on a PC (the
    /// processor keeps its caches in step by itself).
    pub fn code_written(_p: *mut u8, _n: usize) {}

    /// Once, on the first core: the kernel's half of the address space given every
    /// top-level entry it will ever have (an empty table where there's none), so the copy
    /// every app's address space starts with never goes out of date; then this core's part.
    pub fn init() {
        let (root, _) = x86_64::registers::control::Cr3::read();
        let root = root.start_address().as_u64();
        KERNEL_ROOT.store(root, SeqCst);
        let top = (root + crate::memory::hhdm()) as *mut u64;
        let mut made = 0;
        for i in 256..512 {
            if unsafe { *top.add(i) } & 1 == 0 {
                let t = new_page();
                assert!(!t.is_null(), "no memory for the kernel's page tables");
                unsafe { *top.add(i) = crate::memory::phys_of(t) | 3 };
                made += 1;
            }
        }
        x86_64::instructions::tlb::flush_all();
        NX.store(unsafe { x86_64::registers::model_specific::Msr::new(0xC000_0080).read() } & (1 << 11) != 0, SeqCst);
        init_core();
        kprintln!("user: apps can run separately ({} top-level tables made for the kernel's half)", made);
    }

    /// On every core: `int 0x80` is the only way in for a call: the processor's two faster
    /// instructions for it (SYSCALL, SYSENTER) are switched off, so an app that uses one
    /// faults instead of landing wherever the firmware left them pointing.
    pub fn init_core() {
        let mut efer = x86_64::registers::model_specific::Msr::new(0xC000_0080);
        let v = unsafe { efer.read() };
        if v & 1 != 0 {
            unsafe { efer.write(v & !1) };
        }
        crate::interrupts::wrmsr_safe(0x174, 0);
    }

    /// From the handler of a floating-point trap that happened in Theos itself: if the
    /// processor still has floating-point settings that aren't Theos's (an app's: an
    /// interrupt came while it ran), Theos's own are put back. True: that was it, and the
    /// instruction can be done again.
    pub fn calm() -> bool {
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

    /// The app runs here until it calls, its turn is over (`until`, in `cpu::now_us`'s
    /// time) or it faults. Its address space must be the one in use.
    pub fn run(core: &Core, regs: &mut Regs, until: u64) -> Left {
        // (Only what the app may set in its flags: the arithmetic ones and the direction;
        // interrupts on.)
        regs.rflags = regs.rflags & 0xCD5 | 0x202;
        x86_64::instructions::interrupts::disable();
        if core.stop.swap(false, SeqCst) {
            x86_64::instructions::interrupts::enable();
            return Left::Fault(String::from("Theos stopped it"));
        }
        core.deadline.store(until, SeqCst);
        let how = unsafe { enter(regs, core as *const Core as *mut Core) };
        // (The kernel's own floating-point settings, whatever the app chose for itself.)
        let mxcsr: u32 = 0x1F80;
        let fcw: u16 = 0x037F;
        unsafe { core::arch::asm!("ldmxcsr [{}]", "fldcw [{}]", in(reg) &mxcsr, in(reg) &fcw, options(nostack, readonly)) };
        core.deadline.store(u64::MAX, SeqCst);
        x86_64::instructions::interrupts::enable();
        match how {
            1 => Left::Call,
            2 => match core.was_at.swap(0, SeqCst) {
                0 => Left::Fault(String::from("it jumped into a page of Theos's that isn't for it")),
                at => {
                    regs.rip = at;
                    Left::TimeUp
                }
            },
            _ => {
                let (what, at, addr) = *core.fault.lock();
                Left::Fault(match (what, addr) {
                    ("STOP", _) => String::from("Theos stopped it"),
                    ("PAGE FAULT", Some(a)) if a >= 0xFFFF_8000_0000_0000 => format!("it tried to use Theos's own memory (at {:#x}, from its instruction at {:#x})", a, at),
                    ("PAGE FAULT", Some(a)) if is_guard(a) => format!("it ran out of stack (its instruction at {:#x})", at),
                    ("PAGE FAULT", Some(a)) => format!("it used memory that isn't its own (at {:#x}, from its instruction at {:#x})", a, at),
                    ("GENERAL PROTECTION FAULT", _) => format!("it tried something only Theos itself may do (its instruction at {:#x})", at),
                    ("DIVIDE BY ZERO", _) => format!("it divided by zero (its instruction at {:#x})", at),
                    ("INVALID INSTRUCTION", _) => format!("it ran into something that isn't an instruction (at {:#x})", at),
                    (what, _) => format!("the processor stopped it ({}, its instruction at {:#x})", what, at),
                })
            }
        }
    }

    /// From a processor exception's handler, first thing: if it happened in an app (ring
    /// 3) it's the app's alone, and this doesn't return: the app's turn ends with a fault.
    /// In Theos itself: returns, and the handler does what it always did.
    pub fn fault(frame: &InterruptStackFrame, what: &'static str, addr: Option<u64>) {
        if frame.code_segment.0 & 3 != 3 {
            return;
        }
        let core = this_core();
        if let Some(mut f) = core.fault.try_lock() {
            *f = (what, frame.instruction_pointer.as_u64(), addr);
        }
        unsafe { leave(core) }
    }

    /// From the stop interrupt's handler (`VEC_STOP`): the app running here, if this core
    /// was asked to stop it, is stopped now.
    pub fn stop_here(frame: &InterruptStackFrame) {
        if frame.code_segment.0 & 3 == 3 && this_core().stop.swap(false, SeqCst) {
            fault(frame, "STOP", None);
        }
    }

    /// From the timer's interrupt. If it came while an app ran and the app's turn is over,
    /// the app goes on not where it was but at the turn page, whose one instruction
    /// brings it back into Theos; if Theos wants the app stopped, it stops now. True if
    /// the tick came during an app.
    pub fn on_tick(frame: &mut InterruptStackFrame) -> bool {
        if frame.code_segment.0 & 3 != 3 {
            return false;
        }
        let core = this_core();
        if core.stop.swap(false, SeqCst) {
            fault(frame, "STOP", None);
        }
        let at = frame.instruction_pointer.as_u64();
        if at & !0xFFF != layout::TURN && crate::cpu::now_us() >= core.deadline.load(SeqCst) {
            core.was_at.store(at, SeqCst);
            unsafe { frame.as_mut().update(|f| f.instruction_pointer = x86_64::VirtAddr::new(layout::TURN)) };
        }
        true
    }

    /// The physical address of the kernel's own memory at `virt` (in its program's image).
    pub fn kernel_phys(virt: u64) -> Option<u64> {
        let hhdm = crate::memory::hhdm();
        let mut table = x86_64::registers::control::Cr3::read().0.start_address().as_u64();
        for level in (1..=4u32).rev() {
            let e = unsafe { *((table + hhdm + ((virt >> (12 + 9 * (level - 1))) & 511) * 8) as *const u64) };
            if e & 1 == 0 {
                return None;
            }
            let addr = e & 0x000F_FFFF_FFFF_F000;
            if level == 1 || e & 0x80 != 0 {
                let size = 1u64 << (12 + 9 * (level - 1));
                return Some((addr & !(size - 1)) + (virt & (size - 1)));
            }
            table = addr;
        }
        None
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
            if root.is_null() {
                return None;
            }
            // The kernel's half, which never changes at the top level (`init`).
            unsafe { core::ptr::copy_nonoverlapping(table_of(KERNEL_ROOT.load(SeqCst)).add(256), root.add(256), 256) };
            Some(Space { root, tables: alloc::vec![root] })
        }

        pub fn tables(&self) -> usize {
            self.tables.len()
        }

        pub fn root(&self) -> u64 {
            crate::memory::phys_of(self.root)
        }

        /// Put the page at `phys` at `virt` for the app: to read, to write too if `write`,
        /// to run if `exec`.
        pub fn map(&mut self, virt: u64, phys: u64, write: bool, exec: bool) -> bool {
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
            unsafe { *table.add((virt >> 12 & 511) as usize) = phys | 5 | (write as u64) << 1 | nx };
            true
        }

        /// This core uses the address space whose top-level table is at `root` from here
        /// on. Answers what it used before (for `leave_root`).
        pub fn enter_root(root: u64) -> u64 {
            let was = x86_64::registers::control::Cr3::read().0.start_address().as_u64();
            if was != root {
                unsafe { core::arch::asm!("mov cr3, {}", in(reg) root, options(nostack, preserves_flags)) };
            }
            was
        }

        /// The address space this core used before `enter_root` again.
        pub fn leave_root(was: u64) {
            if x86_64::registers::control::Cr3::read().0.start_address().as_u64() != was {
                unsafe { core::arch::asm!("mov cr3, {}", in(reg) was, options(nostack, preserves_flags)) };
            }
        }

        /// The kernel's own address space again, if this core was using this one.
        pub fn leave(&self) {
            if x86_64::registers::control::Cr3::read().0.start_address().as_u64() == self.root() {
                Self::leave_root(KERNEL_ROOT.load(SeqCst));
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

/// A fault just below a stack is the app running out of it.
fn is_guard(a: u64) -> bool {
    let main = layout::STACK_TOP - layout::STACK;
    if (main.saturating_sub(0x10_0000)..main).contains(&a) {
        return true;
    }
    a >= layout::PARTS && a < layout::PARTS + layout::MAX_CORES * (layout::PART_STACK + layout::PART_GAP) && (a - layout::PARTS) % (layout::PART_STACK + layout::PART_GAP) < layout::PART_GAP
}

fn new_page() -> *mut u8 {
    unsafe { alloc::alloc::alloc_zeroed(Layout::from_size_align(PAGE as usize, PAGE as usize).unwrap()) }
}

fn free_page(p: *mut u8) {
    unsafe { alloc::alloc::dealloc(p, Layout::from_size_align(PAGE as usize, PAGE as usize).unwrap()) }
}
