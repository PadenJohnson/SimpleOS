//! Hibernation: everything in memory put aside in a file, the computer switched off, and the
//! next start carrying on from where it was (sleep that survives a flat battery or a pulled
//! plug). PCs only so far.
//!
//! **Putting aside.** Solon gets ready as for deep sleep (devices quiet, the other cores
//! stopped, the processor's state saved: `sleep::checkpoint`), then copies every page of
//! memory that holds something into a buffer: the kernel, what the boot loader left it (its
//! page tables and stack), and the heap's and low pool's blocks in use. Free blocks are left
//! out, pages of zeros are only noted. Then it wakes its devices again as after sleep, writes
//! the buffer into a file that was made beforehand (`FILE`, at the top of Solon storage),
//! and switches the computer off. The file is written where it already lies on the disk
//! and nothing else is written after the copy, so the disk's bookkeeping is exactly as the
//! saved memory knows it.
//!
//! **Coming back.** The next start gets as far as Solon storage, finds the file, and checks
//! that it's this computer, this build and this disk as left (`load`). It reads the pages
//! into spare memory, marks the file used (so a start that goes wrong isn't tried twice),
//! silences every device, and jumps to a few instructions in a page of their own (`STUB`)
//! that put each page back where it was and jump into the saved Solon where deep sleep's
//! wake-up arrives (`sleep::resume_entry`). From there on it's waking from deep sleep: the
//! devices are set up again, and the desktop is as it was left.
//!
//! The pages can't simply be read back into place: the Solon doing the reading lives in
//! some of the same memory. So it takes one stretch of spare memory, reads a page straight
//! into place where its place is inside that stretch, and otherwise into a spare page of
//! it with a note (from, to); the stub's own page, stack, list of notes and page table are
//! in spare pages too, so nothing it uses is ever written over.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};
use limine::memory_map::{Entry, EntryType};
use spin::Mutex;

/// The file, at the top of Solon storage.
pub const FILE: &str = "Hibernate.sys";
const MAGIC: u64 = u64::from_le_bytes(*b"SOLONHIB");
const VERSION: u64 = 2;
const PAGE: usize = 4096;
/// Runs of pages noted at most (16 bytes each).
const RUNS: usize = 1 << 18;

/// Memory that holds something of Solon's whole (the kernel, what the boot loader left):
/// (base, bytes). And every stretch that is memory Solon may write at all.
static WHOLE: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
static RAM: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
/// A check sum of where the firmware keeps its ACPI tables (they must not have moved).
static FIRMWARE: AtomicU64 = AtomicU64::new(0);

/// Note the boot memory map (at start).
pub fn init(entries: &[&Entry]) {
    let (mut whole, mut ram, mut fw) = (Vec::new(), Vec::new(), 0xcbf2_9ce4_8422_2325u64);
    for e in entries {
        let t = e.entry_type;
        if t == EntryType::BOOTLOADER_RECLAIMABLE || t == EntryType::EXECUTABLE_AND_MODULES {
            whole.push((e.base, e.length));
        }
        if t == EntryType::BOOTLOADER_RECLAIMABLE || t == EntryType::EXECUTABLE_AND_MODULES || t == EntryType::USABLE {
            ram.push((e.base, e.length));
        }
        if t == EntryType::ACPI_RECLAIMABLE || t == EntryType::ACPI_NVS {
            fw = crate::math::check::fnv1a(fw, &e.base.to_le_bytes());
            fw = crate::math::check::fnv1a(fw, &e.length.to_le_bytes());
        }
    }
    // (Stretches that touch are one: a run of pages may cross from one into the next.)
    ram.sort();
    let mut joined: Vec<(u64, u64)> = Vec::new();
    for (base, len) in ram {
        match joined.last_mut() {
            Some(l) if l.0 + l.1 >= base => l.1 = l.1.max(base + len - l.0),
            _ => joined.push((base, len)),
        }
    }
    let ram = joined;
    let kept: u64 = whole.iter().map(|w| w.1).sum();
    kprintln!("hibernate: {} MiB of the kernel's and the boot loader's memory would be kept whole", kept >> 20);
    *WHOLE.lock() = whole;
    *RAM.lock() = ram;
    FIRMWARE.store(fw, Relaxed);
}

/// What must be the same when coming back as when put aside.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Same {
    /// The screen the firmware set up: where its picture is, and its shape.
    pub screen: [u64; 4],
    /// Solon storage as it was left: its free room, and a check sum of the names and sizes
    /// at its top.
    pub disk: [u64; 2],
}

fn build_mark() -> u64 {
    crate::math::check::fnv1a(0xcbf2_9ce4_8422_2325, crate::stamp::build().as_bytes())
}

/// The most the file may have to hold (bytes): everything in use now, and room to spare
/// for what getting ready allocates.
pub fn room_needed() -> u64 {
    let (_, used) = crate::memory::heap_use();
    let whole: u64 = WHOLE.lock().iter().map(|w| w.1).sum();
    (used as u64 + whole + crate::memory::pools()[1].1 + (48 << 20)).next_multiple_of(1 << 20)
}

/// The buffer and lists the copy needs, made beforehand (nothing may be allocated between
/// the moment the processor's state is saved and the end of the copy).
pub struct Aside {
    buf: Vec<u8>,
    /// One bit a page of memory: to be kept.
    keep: Vec<u64>,
    runs: Vec<[u64; 2]>,
}

impl Aside {
    /// Room for `bytes` of pages. None if there isn't that much memory to spare.
    pub fn new(bytes: u64) -> Option<Aside> {
        let top = RAM.lock().iter().map(|r| r.0 + r.1).max()?;
        let mut buf = Vec::new();
        buf.try_reserve_exact(bytes as usize).ok()?;
        // (Its pages are touched now, not during the copy: the length is its whole room.)
        unsafe { buf.set_len(bytes as usize) };
        let mut keep = Vec::new();
        keep.try_reserve_exact((top as usize / PAGE).div_ceil(64)).ok()?;
        keep.resize((top as usize / PAGE).div_ceil(64), 0u64);
        let mut runs = Vec::new();
        runs.try_reserve_exact(RUNS).ok()?;
        Some(Aside { buf, keep, runs })
    }

    /// The image, once `copy` has made it: `len` bytes.
    pub fn image(&self, len: usize) -> &[u8] {
        &self.buf[..len]
    }
}

/// Header words (64 bits each, little endian), at the start of the file.
mod h {
    pub const MAGIC: usize = 0;
    pub const VERSION: usize = 1;
    /// 1: to be come back to; 0: used (or never finished).
    pub const VALID: usize = 2;
    pub const BUILD: usize = 3;
    pub const HHDM: usize = 4;
    pub const ENTRY: usize = 5;
    pub const CR3: usize = 6;
    /// Pages of data after the header page, then the runs: where, and how many.
    pub const DATA_PAGES: usize = 7;
    pub const RUNS_AT: usize = 8;
    pub const RUNS: usize = 9;
    pub const LEN: usize = 10;
    pub const FIRMWARE: usize = 11;
    pub const SCREEN: usize = 12; // four words
    pub const DISK: usize = 16; // two words
    pub const POOLS: usize = 18; // four words
    pub const SUM: usize = 22;
    pub const WHEN: usize = 23;
}

fn word(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(b[i * 8..i * 8 + 8].try_into().unwrap())
}
fn put(b: &mut [u8], i: usize, v: u64) {
    b[i * 8..i * 8 + 8].copy_from_slice(&v.to_le_bytes());
}

/// Every page that holds something, copied into `a` (call from `sleep::checkpoint`: the
/// other cores stopped, interrupts off). The image's length, or why it couldn't be made.
pub fn copy(a: &mut Aside, same: Same) -> Result<usize, &'static str> {
    let hhdm = crate::memory::hhdm();
    let pools = crate::memory::pools();
    let mark = |keep: &mut [u64], base: u64, len: u64, on: bool| {
        // (To keep: every page touched. To leave out: only pages wholly inside.)
        let (start, end) = (base as usize, (base + len) as usize);
        let (first, last) = if on { (start / PAGE, end.div_ceil(PAGE)) } else { (start.div_ceil(PAGE), end / PAGE) };
        for p in first..last.min(keep.len() * 64) {
            if on {
                keep[p / 64] |= 1 << (p % 64);
            } else {
                keep[p / 64] &= !(1 << (p % 64));
            }
        }
    };
    a.keep.fill(0);
    for &(base, len) in WHOLE.lock().iter().chain(pools.iter()) {
        mark(&mut a.keep, base, len, true);
    }
    crate::memory::free_spans(|at, bytes| mark(&mut a.keep, at as u64 - hhdm, bytes as u64, false));
    // The buffer and these lists themselves hold nothing worth keeping.
    let own = [(a.buf.as_ptr() as u64 - hhdm, a.buf.capacity() as u64), (a.keep.as_ptr() as u64 - hhdm, a.keep.capacity() as u64 * 8), (a.runs.as_ptr() as u64 - hhdm, a.runs.capacity() as u64 * 16)];
    for (base, len) in own {
        mark(&mut a.keep, base, len, false);
    }
    // The pages, lowest first: runs of pages of zeros are only noted, the others copied.
    a.runs.clear();
    let mut used = PAGE;
    let mut sum = crate::math::check::Xxh64::new(0);
    let pages = a.keep.len() * 64;
    let mut p = 0;
    while p < pages {
        if a.keep[p / 64] == 0 {
            p = (p / 64 + 1) * 64;
            continue;
        }
        if a.keep[p / 64] & 1 << (p % 64) == 0 {
            p += 1;
            continue;
        }
        // SAFETY: a page of Solon's own memory, through the direct map.
        let page = unsafe { core::slice::from_raw_parts((hhdm + (p * PAGE) as u64) as *const u8, PAGE) };
        let zero = page.iter().all(|&b| b == 0);
        let kind = if zero { 0u64 } else { 1 };
        match a.runs.last_mut() {
            Some(r) if r[1] >> 63 == kind && (r[0] + (r[1] & !(1 << 63))) == p as u64 => r[1] += 1,
            _ => {
                if a.runs.len() == a.runs.capacity() {
                    return Err("memory is in too many pieces");
                }
                a.runs.push([p as u64, 1 | kind << 63]);
            }
        }
        if !zero {
            if used + PAGE > a.buf.len() {
                return Err("more is in memory than there was room put aside for");
            }
            a.buf[used..used + PAGE].copy_from_slice(page);
            // (The copy is what's summed: the page itself may be this very stack, changing.)
            sum.update(&a.buf[used..used + PAGE]);
            used += PAGE;
        }
        p += 1;
    }
    let data_pages = (used - PAGE) / PAGE;
    let runs_at = used;
    if used + a.runs.len() * 16 + PAGE > a.buf.len() {
        return Err("more is in memory than there was room put aside for");
    }
    for r in a.runs.iter() {
        a.buf[used..used + 8].copy_from_slice(&r[0].to_le_bytes());
        a.buf[used + 8..used + 16].copy_from_slice(&r[1].to_le_bytes());
        used += 16;
    }
    sum.update(&a.buf[runs_at..used]);
    used = used.next_multiple_of(PAGE);
    let (entry, cr3) = crate::sleep::resume_point();
    let head = &mut a.buf[..PAGE];
    head.fill(0);
    for (i, v) in [
        (h::MAGIC, MAGIC),
        (h::VERSION, VERSION),
        (h::VALID, 1),
        (h::BUILD, build_mark()),
        (h::HHDM, hhdm),
        (h::ENTRY, entry),
        (h::CR3, cr3),
        (h::DATA_PAGES, data_pages as u64),
        (h::RUNS_AT, runs_at as u64),
        (h::RUNS, a.runs.len() as u64),
        (h::LEN, used as u64),
        (h::FIRMWARE, FIRMWARE.load(Relaxed)),
        (h::SUM, sum.finish()),
        (h::WHEN, crate::rtc::unix_seconds() as u64),
    ] {
        put(head, i, v);
    }
    for k in 0..4 {
        put(head, h::SCREEN + k, same.screen[k]);
    }
    for k in 0..2 {
        put(head, h::DISK + k, same.disk[k]);
        put(head, h::POOLS + k * 2, pools[k].0);
        put(head, h::POOLS + k * 2 + 1, pools[k].1);
    }
    Ok(used)
}

/// A saved memory read in and ready to be put back.
pub struct Loaded {
    /// The first page of notes (from, to), the stub's page, its stack's top, its page
    /// table, the saved Solon's page table and where to jump into it: all physical but the
    /// last.
    list: u64,
    stub: u64,
    stack_top: u64,
    table: u64,
    old_table: u64,
    entry: u64,
    pub pages: u64,
    pub when: u64,
}

/// Whether a file's first page says there's a memory to come back to. (A file that was
/// used, or never finished, says no.)
pub fn waiting(head: &[u8]) -> bool {
    head.len() >= PAGE && word(head, h::MAGIC) == MAGIC && word(head, h::VALID) == 1
}

/// The file's first page with the mark taken off: written back before the memory is put
/// back, so it's never tried twice.
pub fn used_up(head: &[u8]) -> Vec<u8> {
    let mut v = head[..PAGE].to_vec();
    put(&mut v, h::VALID, 0);
    v
}

/// Read a saved memory in (`read(offset, into)` reads the file; false: it couldn't), after
/// checking it was put aside by this build on this computer with the disk as it is now.
pub fn load(head: &[u8], same: Same, read: &mut dyn FnMut(u64, &mut [u8]) -> bool) -> Result<Loaded, &'static str> {
    if !waiting(head) || word(head, h::VERSION) != VERSION {
        return Err("the file isn't one this Solon can come back from");
    }
    if word(head, h::BUILD) != build_mark() {
        return Err("Solon was updated since");
    }
    let hhdm = crate::memory::hhdm();
    if word(head, h::HHDM) != hhdm || word(head, h::FIRMWARE) != FIRMWARE.load(Relaxed) {
        return Err("the computer's memory is laid out differently now");
    }
    if (0..4).any(|k| word(head, h::SCREEN + k) != same.screen[k]) {
        return Err("the screen is set up differently now");
    }
    if (0..2).any(|k| word(head, h::DISK + k) != same.disk[k]) {
        return Err("Solon storage was changed since");
    }
    let ram = RAM.lock().clone();
    let inside = |base: u64, len: u64| ram.iter().any(|r| base >= r.0 && base + len <= r.0 + r.1);
    // The memory the saved Solon hands out must all still be memory (the firmware could
    // have taken some of it this time).
    for k in 0..2 {
        let (base, len) = (word(head, h::POOLS + k * 2), word(head, h::POOLS + k * 2 + 1));
        if len != 0 && !inside(base, len) {
            return Err("the computer's memory is laid out differently now");
        }
    }
    let (data_pages, runs_at, n_runs, len) = (word(head, h::DATA_PAGES) as usize, word(head, h::RUNS_AT), word(head, h::RUNS) as usize, word(head, h::LEN));
    if n_runs > RUNS || runs_at != ((1 + data_pages) * PAGE) as u64 || len < runs_at + n_runs as u64 * 16 {
        return Err("the file is damaged (its first page)");
    }
    let mut raw = alloc::vec![0u8; n_runs * 16];
    let whole_clusters = (n_runs * 16).next_multiple_of(PAGE);
    let mut tail = alloc::vec![0u8; whole_clusters];
    if !read(runs_at, &mut tail) {
        return Err("the file couldn't be read");
    }
    raw.copy_from_slice(&tail[..n_runs * 16]);
    drop(tail);
    let runs: Vec<(u64, u64, bool)> = raw.chunks_exact(16).map(|c| (word(c, 0), word(c, 1) & !(1 << 63), word(c, 1) >> 63 == 1)).collect();
    let total: u64 = runs.iter().map(|r| r.1).sum();
    if runs.iter().filter(|r| r.2).map(|r| r.1).sum::<u64>() != data_pages as u64 {
        return Err("the file is damaged (its list of pages)");
    }
    if runs.iter().any(|r| !inside(r.0 * PAGE as u64, r.1 * PAGE as u64)) {
        return Err("some of the memory it used isn't there to use now");
    }
    // One stretch of spare memory: a page for every page to put back, and the stub's own
    // (its code, stack, a page of zeros, the page table, the notes).
    let top = ram.iter().map(|r| r.0 + r.1).max().unwrap_or(0);
    if top > 512 << 30 {
        return Err("more memory than the way back can map");
    }
    let table_pages = 2 + (top as usize).div_ceil(1 << 30);
    let note_pages = (total as usize).div_ceil(255) + 1;
    let spare = total as usize + table_pages + note_pages + 16;
    let layout = core::alloc::Layout::from_size_align(spare * PAGE, PAGE).map_err(|_| "too much to put back")?;
    // SAFETY: a plain block of memory, never given back (this Solon ends when it's used).
    let block = unsafe { alloc::alloc::alloc(layout) };
    if block.is_null() {
        return Err("not enough memory to read it into");
    }
    let s0 = (block as u64 - hhdm) / PAGE as u64;
    let s1 = s0 + spare as u64;
    // Which pages of the stretch are places pages go back to.
    let mut taken = alloc::vec![0u64; spare.div_ceil(64)];
    for &(first, n, _) in &runs {
        for p in first.max(s0)..(first + n).min(s1) {
            let k = (p - s0) as usize;
            taken[k / 64] |= 1 << (k % 64);
        }
    }
    let mut next = 0usize;
    let mut spare_page = move |taken: &[u64]| -> Option<u64> {
        while next < spare {
            let k = next;
            next += 1;
            if taken[k / 64] & 1 << (k % 64) == 0 {
                return Some((s0 + k as u64) * PAGE as u64);
            }
        }
        None
    };
    let at = |phys: u64| (hhdm + phys) as *mut u8;
    let no_room = "not enough memory to read it into";
    let stub = spare_page(&taken).ok_or(no_room)?;
    let stack = spare_page(&taken).ok_or(no_room)?;
    let zeros = spare_page(&taken).ok_or(no_room)?;
    let table = spare_page(&taken).ok_or(no_room)?;
    let pdpt = spare_page(&taken).ok_or(no_room)?;
    // SAFETY (here on): pages of the stretch just allocated, through the direct map.
    unsafe {
        core::ptr::write_bytes(at(stack), 0, PAGE);
        core::ptr::write_bytes(at(zeros), 0, PAGE);
        core::ptr::write_bytes(at(table), 0, PAGE);
        core::ptr::write_bytes(at(pdpt), 0, PAGE);
        let code = stub_code();
        if code.len() > PAGE {
            return Err("the way back doesn't fit its page");
        }
        core::ptr::write_bytes(at(stub), 0, PAGE);
        core::ptr::copy_nonoverlapping(code.as_ptr(), at(stub), code.len());
        // The stub's page table: all of memory where it is (2 MiB pages), in the lower half.
        *(at(table) as *mut u64) = pdpt | 3;
        for g in 0..(top as usize).div_ceil(1 << 30) {
            let pd = spare_page(&taken).ok_or(no_room)?;
            for k in 0..512u64 {
                *(at(pd) as *mut u64).add(k as usize) = ((g as u64) << 30 | k << 21) | 0x83;
            }
            *(at(pdpt) as *mut u64).add(g) = pd | 3;
        }
    }
    // The notes: pages of 255 (from, to) and, last, (0, the next page of notes); (0, 0) ends.
    let first_notes = spare_page(&taken).ok_or(no_room)?;
    let (mut notes, mut n_notes) = (first_notes, 0usize);
    unsafe { core::ptr::write_bytes(at(notes), 0, PAGE) };
    let mut note = |from: u64, to: u64, spare_page: &mut dyn FnMut(&[u64]) -> Option<u64>, taken: &[u64]| -> Result<(), &'static str> {
        if n_notes == 255 {
            let more = spare_page(taken).ok_or(no_room)?;
            unsafe {
                core::ptr::write_bytes(at(more), 0, PAGE);
                *(at(notes) as *mut u64).add(511) = more;
            }
            notes = more;
            n_notes = 0;
        }
        unsafe {
            *(at(notes) as *mut u64).add(n_notes * 2) = from;
            *(at(notes) as *mut u64).add(n_notes * 2 + 1) = to;
        }
        n_notes += 1;
        Ok(())
    };
    // The pages, in the file's order: straight into place inside the stretch, else into a
    // spare page with a note.
    let mut sum = crate::math::check::Xxh64::new(0);
    let mut chunk = alloc::vec![0u8; 1 << 20];
    let (mut file_at, mut have, mut pos) = (PAGE as u64, 0usize, 0usize);
    for &(first, n, data) in &runs {
        for p in first..first + n {
            let home = p * PAGE as u64;
            let here = (s0..s1).contains(&p);
            if !data {
                if here {
                    unsafe { core::ptr::write_bytes(at(home), 0, PAGE) };
                } else {
                    note(zeros, home, &mut spare_page, &taken)?;
                }
                continue;
            }
            if pos == have {
                let want = (((1 + data_pages) * PAGE) as u64 - file_at).min(chunk.len() as u64) as usize;
                if want == 0 || !read(file_at, &mut chunk[..want]) {
                    return Err("the file couldn't be read");
                }
                file_at += want as u64;
                (have, pos) = (want, 0);
            }
            let page = &chunk[pos..pos + PAGE];
            sum.update(page);
            let to = if here {
                home
            } else {
                let s = spare_page(&taken).ok_or(no_room)?;
                note(s, home, &mut spare_page, &taken)?;
                s
            };
            unsafe { core::ptr::copy_nonoverlapping(page.as_ptr(), at(to), PAGE) };
            pos += PAGE;
        }
    }
    sum.update(&raw);
    if sum.finish() != word(head, h::SUM) {
        return Err("the file is damaged (its check sum is wrong)");
    }
    Ok(Loaded { list: first_notes, stub, stack_top: stack + PAGE as u64 - 16, table, old_table: word(head, h::CR3) & !0xFFF, entry: word(head, h::ENTRY), pages: total, when: word(head, h::WHEN) })
}

core::arch::global_asm!(
    r#"
    .section .text
    .global solon_hib_stub_start
    .global solon_hib_stub_end
// rdi: the notes, rsi: the stub's page table, rdx: the saved Solon's page table,
// rcx: where to jump into it, r8: the stack's top. Everything where it is in memory.
solon_hib_stub_start:
    cli
    cld
    mov r12, rsi
    mov r13, rdx
    mov r14, rcx
    mov cr3, r12
    mov rsp, r8
    // (No page stays in the processor's memory of translations across the changes of table.)
    mov rax, cr4
    btr rax, 7
    mov cr4, rax
    mov r9, rdi
2:  mov rsi, [r9]
    mov rdi, [r9 + 8]
    test rsi, rsi
    jnz 3f
    // No "from": the end of a page of notes, with the next page as its "to" (none: done).
    test rdi, rdi
    jz 4f
    mov r9, rdi
    jmp 2b
3:  mov ecx, 512
    rep movsq
    add r9, 16
    jmp 2b
    // The saved Solon's own half of the address space into this table, then into it.
4:  lea rsi, [r13 + 2048]
    lea rdi, [r12 + 2048]
    mov ecx, 256
    rep movsq
    mov cr3, r12
    jmp r14
solon_hib_stub_end:
"#
);

unsafe extern "C" {
    static solon_hib_stub_start: u8;
    static solon_hib_stub_end: u8;
}

fn stub_code() -> &'static [u8] {
    let (a, b) = (&raw const solon_hib_stub_start as usize, &raw const solon_hib_stub_end as usize);
    // SAFETY: the bytes between the two labels above.
    unsafe { core::slice::from_raw_parts(a as *const u8, b - a) }
}

/// Put the memory back and carry on in it. The devices must be silent (`pci::quiet_all`),
/// the other cores reset, interrupts off. Doesn't come back.
pub fn enter(l: Loaded) -> ! {
    let hhdm = crate::memory::hhdm();
    unsafe {
        // The stub runs where it is in memory (the lower half of addresses, which this
        // Solon doesn't use): that half of its table goes into the one in use, so the jump
        // to it works before the tables are changed.
        let (frame, _) = x86_64::registers::control::Cr3::read();
        let cur = (hhdm + frame.start_address().as_u64()) as *mut u64;
        let new = (hhdm + l.table) as *const u64;
        for k in 0..256 {
            *cur.add(k) = *new.add(k);
        }
        x86_64::instructions::tlb::flush_all();
        core::arch::asm!(
            "jmp {stub}",
            stub = in(reg) l.stub,
            in("rdi") l.list,
            in("rsi") l.table,
            in("rdx") l.old_table,
            in("rcx") l.entry,
            in("r8") l.stack_top,
            options(noreturn)
        );
    }
}
