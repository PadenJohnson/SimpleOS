//! The graphics chip's own engines, on Intel Sandy Bridge and Ivy Bridge (2011-2012): the
//! blitter, which fills and copies rectangles of memory, the video engine (Quick Sync's
//! decoder, driven in `intelvd.rs`) and the render engine (textured shapes, driven in
//! `intelrender.rs`).
//!
//! The three are driven by one piece of code: an `Engine` is a ring of commands, and what
//! differs between them is a row of `KINDS`. What the chip may be used for is one set (`Can`):
//! a start-up test grants its part, an engine that stops takes its part back, and everything
//! that would use the chip asks `can`.
//!
//! Each engine takes commands from a ring in memory. Theos writes commands at the ring's tail
//! and moves the tail register on; the engine reads from its head up to the tail and, at the
//! end of each job, writes the job's number into its status page once everything the job wrote
//! is in memory: that's how Theos knows a job is done. The engines are set up as Linux's i915
//! driver sets up these chips' "legacy ring" engines (intel_ring_submission.c and
//! gen6_engine_cs.c, MIT licence): the ring stopped and emptied, the status page given, the
//! ring started. The engines' registers only answer while the chip is held awake
//! ("forcewake"): Theos holds it just for as long as it's reading or writing them (`Awake`),
//! as i915 does, so the graphics can go back to sleep between jobs (held all the time, it
//! keeps the whole processor package out of its deep idle states).
//!
//! The engines see memory through the graphics translation table (GTT). Theos gives them memory
//! of their own in the upper half of the table's range (the firmware's picture, the pointer and
//! the second monitor's pictures are near its start), cached in the last-level cache the
//! processor and the graphics share, which keeps the two coherent on these chips: neither side
//! needs to flush its caches for the other.
//!
//! Nothing is trusted blind. At start-up the blitter fills and copies rectangles whose pixels
//! are then checked one by one, and copies a strip of the screen's picture that must match
//! what the processor reads there (so the screen's address for the engine is the right one);
//! the video engine decodes a short clip that Theos's own decoder decodes too. Only an engine
//! whose answers match is used. A job that doesn't finish in time stops that engine for good:
//! its registers go to the log, it's reset, and Theos carries on as before (the processor
//! draws and decodes). Boot option "noengines": none of this.
//!
//! What the blitter does: puts the desktop on the screen. Theos keeps the last picture sent
//! (to send only what changed); kept in memory the blitter reads, the changed rectangles are
//! copied to the screen by the blitter, and the processor never writes the graphics memory
//! itself (writing it is slow: write-combined, across the chip's memory bridge).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use spin::Mutex;

/// Which revision of this code a saved trial mark is about (`Settings::engines`): raise it when
/// what the engines are made to do changes, so the new code gets a careful first start of its
/// own (at most 63).
pub const REV: u8 = 3;

/// The engines' registers start here: the blitter (BCS), the video engine (VCS) and the
/// render engine (RCS).
const BCS: u32 = 0x22000;
const VCS: u32 = 0x12000;
const RCS: u32 = 0x2000;

// The render engine flushes and signals with PIPE_CONTROL (i915's gen7_emit_flush_rcs and
// gen7_emit_breadcrumb_rcs).
const PIPE_CONTROL: u32 = 3 << 29 | 3 << 27 | 2 << 24 | (4 - 2);
const PC_GLOBAL_GTT: u32 = 1 << 24;
const PC_CS_STALL: u32 = 1 << 20;
const PC_TLB_INVALIDATE: u32 = 1 << 18;
const PC_MEDIA_STATE_CLEAR: u32 = 1 << 16;
const PC_QW_WRITE: u32 = 1 << 14;
const PC_RT_FLUSH: u32 = 1 << 12;
const PC_INSTRUCTION_INVALIDATE: u32 = 1 << 11;
const PC_TEXTURE_INVALIDATE: u32 = 1 << 10;
const PC_FLUSH_ENABLE: u32 = 1 << 7;
const PC_DC_FLUSH: u32 = 1 << 5;
const PC_VF_INVALIDATE: u32 = 1 << 4;
const PC_CONST_INVALIDATE: u32 = 1 << 3;
const PC_STATE_INVALIDATE: u32 = 1 << 2;
const PC_STALL_AT_SCOREBOARD: u32 = 1 << 1;
const PC_DEPTH_FLUSH: u32 = 1 << 0;

// Ring registers, from an engine's base (i915's intel_engine_regs.h).
const RING_TAIL: u32 = 0x30;
const RING_HEAD: u32 = 0x34;
const RING_START: u32 = 0x38;
const RING_CTL: u32 = 0x3C;
const RING_IPEIR: u32 = 0x64;
const RING_IPEHR: u32 = 0x68;
const RING_INSTDONE: u32 = 0x6C;
const RING_ACTHD: u32 = 0x74;
const RING_HWSTAM: u32 = 0x98;
const RING_MI_MODE: u32 = 0x9C;
const RING_EIR: u32 = 0xB0;
const RING_ESR: u32 = 0xB8;
const RING_INSTPM: u32 = 0xC0;
const HEAD_ADDR: u32 = 0x001F_FFFC;
const MODE_IDLE: u32 = 1 << 9;
const STOP_RING: u32 = 1 << 8;
const INSTPM_TLB_INVALIDATE: u32 = 1 << 9;
const INSTPM_SYNC_FLUSH: u32 = 1 << 5;

// Commands (i915's intel_gpu_commands.h).
pub const MI_NOOP: u32 = 0;
const MI_USER_INTERRUPT: u32 = 0x02 << 23;
const MI_STORE_DWORD_INDEX: u32 = 0x21 << 23 | 1;
const MI_FLUSH_DW: u32 = 0x26 << 23 | 1;
const MI_FLUSH_DW_STORE_INDEX: u32 = 1 << 21;
const MI_INVALIDATE_TLB: u32 = 1 << 18;
const MI_FLUSH_DW_OP_STOREDW: u32 = 1 << 14;
pub const MI_INVALIDATE_BSD: u32 = 1 << 7;
const MI_FLUSH_DW_USE_GTT: u32 = 1 << 2;
pub const MI_BATCH_BUFFER_END: u32 = 0x0A << 23;
/// Secure (bit 8 clear: the global translation table).
const MI_BATCH_BUFFER_START: u32 = 0x31 << 23;
const XY_COLOR_BLT: u32 = 2 << 29 | 0x50 << 22 | 3 << 20 | (6 - 2);
const XY_SRC_COPY_BLT: u32 = 2 << 29 | 0x53 << 22 | 3 << 20 | (8 - 2);
const BLT_DEPTH_32: u32 = 3 << 24;
const ROP_SRC_COPY: u32 = 0xCC << 16;
const ROP_COLOR_COPY: u32 = 0xF0 << 16;

/// Where in the status page the finished job's number goes, and a place for writes nobody
/// reads (i915's I915_GEM_HWS_SEQNO_ADDR and HWS_SCRATCH_ADDR).
const HWS_SEQNO: u32 = 0x100;
const HWS_SCRATCH: u32 = 0x200;

/// The graphics reset register and its domains.
const GDRST: u32 = 0x941C;

static MMIO: AtomicU64 = AtomicU64::new(0);
static IVB: AtomicBool = AtomicBool::new(false);
/// Boot option "fakeengines" (QEMU has no Intel graphics): the processor plays the blitter,
/// reading its commands as the chip would (`play`), so everything around it can be tried.
static FAKE: AtomicBool = AtomicBool::new(false);

// ---- what the chip can do -----------------------------------------------------------------------

/// What the chip does for Theos. Each is granted when its start-up test passes and taken back
/// for good when the engine behind it stops: the one place that's asked before the chip is
/// given work.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Can {
    /// The blitter fills and copies rectangles of memory...
    Copy = 1,
    /// ...and puts the desktop on this screen with them.
    Screen = 2,
    /// The video engine decodes H.264.
    Decode = 4,
    /// The render engine copies, scales and blends rectangles...
    Rects = 8,
    /// ...and draws triangles with a depth buffer.
    Triangles = 16,
}

static CAN: AtomicU32 = AtomicU32::new(0);

/// Whether the chip does this, right now.
pub fn can(c: Can) -> bool {
    CAN.load(Relaxed) & c as u32 != 0
}

/// A start-up test passed.
pub fn grant(c: Can) {
    CAN.fetch_or(c as u32, Relaxed);
}

fn r(off: u32) -> u32 {
    let m = MMIO.load(Relaxed);
    if m == 0 {
        return 0;
    }
    unsafe { read_volatile((m + off as u64) as *const u32) }
}
fn w(off: u32, v: u32) {
    let m = MMIO.load(Relaxed);
    if m != 0 {
        unsafe { write_volatile((m + off as u64) as *mut u32, v) }
    }
}
/// A "masked" register's bits set / cleared (the upper half says which bits to change).
fn masked_on(bits: u32) -> u32 {
    bits << 16 | bits
}
fn masked_off(bits: u32) -> u32 {
    bits << 16
}

/// Wait until (reg & mask) == want, up to `us` microseconds.
fn wait_for(off: u32, mask: u32, want: u32, us: u64) -> bool {
    let end = crate::cpu::now_us() + us;
    loop {
        if r(off) & mask == want {
            return true;
        }
        if crate::cpu::now_us() > end {
            return false;
        }
        core::hint::spin_loop();
    }
}

fn store_fence() {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        core::arch::x86_64::_mm_mfence()
    };
    #[cfg(not(target_arch = "x86_64"))]
    core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
}

// ---- memory the engines reach ---------------------------------------------------------------

/// The part of the translation table Theos gives the engines' memory: its entries (mapped),
/// the pages free in it, a scratch page that freed entries point at (an engine that strays
/// reads and writes that, not memory in use), and what's mapped (to map it again after deep
/// sleep).
struct Table {
    virt: u64,
    free: Vec<(u32, u32)>,
    scratch: crate::memory::Dma,
    live: Vec<(u32, u64, u32)>,
}

static TABLE: Mutex<Option<Table>> = Mutex::new(None);

/// A table entry: the page, valid, cached in the last-level cache (Sandy and Ivy Bridge's
/// GEN6_PTE_CACHE_LLC; bits 39:32 of the address in bits 11:4).
fn pte(phys: u64) -> u32 {
    (phys as u32 & 0xFFFF_F000) | ((phys >> 28) as u32 & 0xFF0) | 2 << 1 | 1
}

impl Table {
    /// Entries `page..page + pages` to the pages from `phys` on (`step` 0: all to that one page).
    fn write(&self, page: u32, phys: u64, pages: u32) {
        self.point(page, phys, pages, 4096);
    }
    fn point(&self, page: u32, phys: u64, pages: u32, step: u64) {
        for k in 0..pages {
            unsafe { write_volatile((self.virt + (page + k) as u64 * 4) as *mut u32, pte(phys + k as u64 * step)) };
        }
        if pages > 0 {
            let _ = unsafe { read_volatile((self.virt + (page + pages - 1) as u64 * 4) as *const u32) };
        }
        // GFX_FLSH_CNTL: the chip forgets the translations it kept.
        w(0x101008, 1);
        let _ = r(0x101008);
    }
    fn take(&mut self, pages: u32) -> Option<u32> {
        let i = self.free.iter().position(|&(_, n)| n >= pages)?;
        let (at, n) = self.free[i];
        if n == pages {
            self.free.remove(i);
        } else {
            self.free[i] = (at + pages, n - pages);
        }
        Some(at)
    }
    fn give(&mut self, at: u32, pages: u32) {
        self.free.push((at, pages));
        self.free.sort_unstable();
        let mut merged: Vec<(u32, u32)> = Vec::with_capacity(self.free.len());
        for &(a, n) in &self.free {
            match merged.last_mut() {
                Some(l) if l.0 + l.1 == a => l.1 += n,
                _ => merged.push((a, n)),
            }
        }
        self.free = merged;
    }
}

/// Memory the engines reach: zeroed, physically contiguous, in the translation table at
/// `gtt()`. The processor reads and writes it as ordinary (cached) memory.
pub struct Mem {
    dma: crate::memory::Dma,
    gtt: u32,
    pages: u32,
}

impl Mem {
    pub fn new(bytes: usize) -> Option<Mem> {
        let pages = bytes.div_ceil(4096).max(1);
        let mut t = TABLE.lock();
        let t = t.as_mut()?;
        let first = t.take(pages as u32)?;
        let dma = crate::memory::Dma::new(pages * 4096, 4096);
        t.write(first, dma.phys(), pages as u32);
        t.live.push((first, dma.phys(), pages as u32));
        Some(Mem { dma, gtt: first * 4096, pages: pages as u32 })
    }
    /// Its address for the engines.
    pub fn gtt(&self) -> u32 {
        self.gtt
    }
    pub fn len(&self) -> usize {
        self.pages as usize * 4096
    }
    pub fn ptr<T>(&self) -> *mut T {
        self.dma.ptr::<T>()
    }
    pub fn words(&self) -> &[u32] {
        unsafe { core::slice::from_raw_parts(self.ptr::<u32>(), self.len() / 4) }
    }
    pub fn words_mut(&mut self) -> &mut [u32] {
        unsafe { core::slice::from_raw_parts_mut(self.ptr::<u32>(), self.len() / 4) }
    }
    pub fn bytes(&self) -> &[u8] {
        unsafe { core::slice::from_raw_parts(self.ptr::<u8>(), self.len()) }
    }
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        unsafe { core::slice::from_raw_parts_mut(self.ptr::<u8>(), self.len()) }
    }
}

impl Drop for Mem {
    fn drop(&mut self) {
        let mut t = TABLE.lock();
        if let Some(t) = t.as_mut() {
            let page = self.gtt / 4096;
            // Its entries to the scratch page.
            t.point(page, t.scratch.phys(), self.pages, 0);
            t.live.retain(|&(p, _, _)| p != page);
            t.give(page, self.pages);
        }
    }
}

// ---- the rings ---------------------------------------------------------------------------------

/// One of the chip's engines. All three are driven alike; `KINDS` says what differs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Engine {
    Blit,
    Video,
    Render,
}

/// What differs between the engines.
struct Kind {
    name: &'static str,
    /// Where its registers start, and its status page's register on Ivy Bridge (on Sandy
    /// Bridge it's 0x2080 after the start).
    base: u32,
    hws_ivb: u32,
    /// The graphics reset domain that resets it, and where its faults are noted.
    domain: u32,
    fault: u32,
    /// What it's told to forget before each job (MI_FLUSH_DW's bits; the render engine is told
    /// with PIPE_CONTROL instead).
    forget: u32,
    /// How long a job may take (ms), and what its jobs are for (for the log, if one doesn't
    /// finish).
    patience: u64,
    work: &'static str,
    /// What it does for Theos (taken back if it stops).
    can: u32,
}

static KINDS: [Kind; 3] = [
    Kind { name: "blitter", base: BCS, hws_ivb: 0x4280, domain: 1 << 3, fault: 0x4294, forget: MI_INVALIDATE_TLB, patience: 250, work: "putting the desktop on the screen", can: Can::Copy as u32 | Can::Screen as u32 },
    Kind { name: "video engine", base: VCS, hws_ivb: 0x4180, domain: 1 << 2, fault: 0x4194, forget: MI_INVALIDATE_TLB | MI_INVALIDATE_BSD, patience: 500, work: "decoding", can: Can::Decode as u32 },
    Kind { name: "render engine", base: RCS, hws_ivb: 0x4080, domain: 1 << 1, fault: 0x4094, forget: 0, patience: 1000, work: "drawing", can: Can::Rects as u32 | Can::Triangles as u32 },
];

/// Each engine's ring, while it's working.
static RINGS: [Mutex<Option<Ring>>; 3] = [Mutex::new(None), Mutex::new(None), Mutex::new(None)];

impl Engine {
    fn kind(self) -> &'static Kind {
        &KINDS[self as usize]
    }

    fn ring(self) -> spin::MutexGuard<'static, Option<Ring>> {
        RINGS[self as usize].lock()
    }

    /// Its ring is running and every job it was given finished.
    pub fn working(self) -> bool {
        self.ring().is_some()
    }

    /// Its ring made and started (not yet trusted with anything: see `try_out`).
    fn start(self, ivb: bool) -> bool {
        let k = self.kind();
        match Ring::start(k, if ivb { k.hws_ivb } else { k.base + 0x2080 }) {
            Ok(rg) => {
                *self.ring() = Some(rg);
                true
            }
            Err(e) => {
                kprintln!("intelgt: the {} didn't start: {}", k.name, e);
                false
            }
        }
    }

    /// Started and tried on a job with a known answer (`test` says what it found): `can` is
    /// granted if it passed; the engine is let go if not.
    fn try_out(self, ivb: bool, can: Can, does: &str, test: fn() -> Result<String, String>) {
        if !self.start(ivb) {
            return;
        }
        let played = if FAKE.load(Relaxed) { "(played by the processor) " } else { "" };
        match test() {
            Ok(msg) => {
                grant(can);
                kprintln!("intelgt: {}the {} {} ({})", played, self.kind().name, does, msg);
            }
            Err(e) => {
                kprintln!("intelgt: {}the {} isn't used: {}", played, self.kind().name, e);
                self.stop();
            }
        }
    }

    /// Not used from now on: its ring let go, and what it did for Theos taken back.
    fn let_go(self, ring: &mut Option<Ring>) {
        *ring = None;
        CAN.fetch_and(!self.kind().can, Relaxed);
    }

    fn stop(self) {
        self.let_go(&mut self.ring());
    }

    /// A job of `cmds` (with none: nothing new, the last job). Its number, to `wait` for; None
    /// if the engine isn't working or its ring stayed full (it's then stopped).
    fn job(self, cmds: &[u32], what: &str) -> Option<u32> {
        let mut g = self.ring();
        let rg = g.as_mut()?;
        if cmds.is_empty() {
            return Some(rg.seqno);
        }
        let s = rg.submit(cmds);
        if s.is_none() {
            rg.stuck(what, true);
            self.let_go(&mut g);
        }
        s
    }

    /// Run the commands at `batch` (which end with MI_BATCH_BUFFER_END): the job's number, or
    /// None if the engine isn't working.
    pub fn run(self, batch: u32) -> Option<u32> {
        self.job(&[MI_BATCH_BUFFER_START, batch], self.kind().work)
    }

    /// Wait for job `s` (normally long done). False if it didn't finish in the time this
    /// engine's jobs may take: the engine is then stopped for good.
    pub fn wait(self, s: u32) -> bool {
        self.wait_as(s, self.kind().work)
    }

    fn wait_as(self, s: u32, what: &str) -> bool {
        let mut g = self.ring();
        let Some(rg) = g.as_ref() else { return false };
        if rg.wait(s, rg.kind.patience) {
            return true;
        }
        rg.stuck(what, false);
        self.let_go(&mut g);
        false
    }
}

/// An engine's ring and status page, and the number of its last job.
struct Ring {
    kind: &'static Kind,
    /// Its status page's register.
    hws_reg: u32,
    ring: Mem,
    tail: u32,
    hws: Mem,
    seqno: u32,
}

const RING_BYTES: u32 = 64 * 1024;

impl Ring {
    /// The ring and status page made, then the ring started.
    fn start(kind: &'static Kind, hws_reg: u32) -> Result<Ring, String> {
        let ring = Mem::new(RING_BYTES as usize).ok_or("no room in the translation table")?;
        let hws = Mem::new(4096).ok_or("no room in the translation table")?;
        let mut rg = Ring { kind, hws_reg, ring, tail: 0, hws, seqno: 0 };
        rg.resume()?;
        Ok(rg)
    }

    fn resume(&mut self) -> Result<(), String> {
        if FAKE.load(Relaxed) {
            self.tail = 0;
            return Ok(());
        }
        let _awake = Awake::new();
        let b = self.kind.base;
        if r(b + RING_CTL) & 1 != 0 {
            kprintln!("intelgt: the {} was running (head {:#x}, tail {:#x}): stopped", self.kind.name, r(b + RING_HEAD), r(b + RING_TAIL));
        }
        // Empty the ring, then disable and reset it.
        w(b + RING_HEAD, r(b + RING_TAIL));
        let _ = r(b + RING_HEAD);
        w(b + RING_CTL, 0);
        let _ = r(b + RING_CTL);
        w(b + RING_HEAD, 0);
        w(b + RING_TAIL, 0);
        if r(b + RING_HEAD) & HEAD_ADDR != 0 {
            return Err(format!("its ring wouldn't stop (head {:#x})", r(b + RING_HEAD)));
        }
        // The status page; no interrupt writes into it; the engine forgets old translations.
        w(self.hws_reg, self.hws.gtt());
        let _ = r(self.hws_reg);
        w(b + RING_HWSTAM, 0xFFFF_FFFF);
        if r(b + RING_MI_MODE) & MODE_IDLE == 0 {
            kprintln!("intelgt: the {} wasn't idle before its first flush (mode {:#x})", self.kind.name, r(b + RING_MI_MODE));
        }
        w(b + RING_INSTPM, masked_on(INSTPM_TLB_INVALIDATE | INSTPM_SYNC_FLUSH));
        if !wait_for(b + RING_INSTPM, INSTPM_SYNC_FLUSH, 0, 2000) {
            kprintln!("intelgt: the {}'s first flush didn't finish", self.kind.name);
        }
        let _ = r(b + RING_HEAD);
        // The ring: where, empty, its size, valid.
        w(b + RING_START, self.ring.gtt());
        w(b + RING_HEAD, 0);
        w(b + RING_TAIL, 0);
        let _ = r(b + RING_TAIL);
        w(b + RING_CTL, (RING_BYTES - 4096) | 1);
        if !wait_for(b + RING_CTL, 1, 1, 5000) {
            return Err(format!("its ring didn't start (control {:#x}, head {:#x}, start {:#x})", r(b + RING_CTL), r(b + RING_HEAD), r(b + RING_START)));
        }
        w(b + RING_MI_MODE, masked_off(STOP_RING));
        if r(b + RING_START) != self.ring.gtt() || r(b + RING_HEAD) & HEAD_ADDR != 0 {
            return Err(format!("its ring didn't take its place (start {:#x}, wanted {:#x}; head {:#x})", r(b + RING_START), self.ring.gtt(), r(b + RING_HEAD)));
        }
        self.tail = 0;
        Ok(())
    }

    /// Bytes free in the ring (i915's __intel_ring_space: a cache line kept between).
    fn space(&self) -> u32 {
        let head = r(self.kind.base + RING_HEAD) & HEAD_ADDR;
        head.wrapping_sub(self.tail).wrapping_sub(64) & (RING_BYTES - 1)
    }

    fn wait_space(&self, bytes: u32) -> bool {
        let end = crate::cpu::now_us() + 500_000;
        while self.space() < bytes {
            if crate::cpu::now_us() > end {
                return false;
            }
            core::hint::spin_loop();
        }
        true
    }

    /// Commands into the ring (at most half of it at once), then the tail moved on.
    fn put(&mut self, v: &[u32]) -> bool {
        // (Awake for the ring's registers; once the tail is moved on, the engine keeps itself
        // awake until the job is done.)
        let _awake = Awake::new();
        let bytes = v.len() as u32 * 4;
        if bytes > RING_BYTES / 2 || v.len() % 2 != 0 {
            return false;
        }
        let words = self.ring.ptr::<u32>();
        if self.tail + bytes > RING_BYTES {
            // Not enough room before the end: no-ops to the end, then from the start.
            if !self.wait_space(RING_BYTES - self.tail) {
                return false;
            }
            for k in self.tail / 4..RING_BYTES / 4 {
                unsafe { write_volatile(words.add(k as usize), MI_NOOP) };
            }
            self.tail = 0;
        }
        if !self.wait_space(bytes) {
            return false;
        }
        for (k, &d) in v.iter().enumerate() {
            unsafe { write_volatile(words.add((self.tail / 4) as usize + k), d) };
        }
        self.tail = (self.tail + bytes) & (RING_BYTES - 1);
        store_fence();
        w(self.kind.base + RING_TAIL, self.tail);
        true
    }

    /// A job: the engine first forgets old translations, then does `cmds`, then writes the
    /// job's number into the status page once everything is in memory (i915's
    /// gen6/gen7_emit_breadcrumb_xcs). The job's number, or None if the ring stayed full.
    fn submit(&mut self, cmds: &[u32]) -> Option<u32> {
        self.seqno = self.seqno.wrapping_add(1);
        let s = self.seqno;
        if FAKE.load(Relaxed) {
            play(cmds);
            unsafe { write_volatile(self.hws.ptr::<u32>().add(HWS_SEQNO as usize / 4), s) };
            return Some(s);
        }
        if self.kind.base == RCS {
            // The render engine: a stall, then everything flushed and forgotten (caches and
            // translations), the commands, then everything flushed again with the job's
            // number written into the status page.
            let flush = PC_RT_FLUSH | PC_DEPTH_FLUSH | PC_DC_FLUSH | PC_FLUSH_ENABLE;
            let forget = PC_TLB_INVALIDATE | PC_INSTRUCTION_INVALIDATE | PC_TEXTURE_INVALIDATE | PC_VF_INVALIDATE | PC_CONST_INVALIDATE | PC_STATE_INVALIDATE | PC_MEDIA_STATE_CLEAR;
            let mut v: Vec<u32> = Vec::with_capacity(cmds.len() + 16);
            v.extend_from_slice(&[PIPE_CONTROL, PC_CS_STALL | PC_STALL_AT_SCOREBOARD, 0, 0]);
            v.extend_from_slice(&[PIPE_CONTROL, PC_CS_STALL | PC_QW_WRITE | PC_GLOBAL_GTT | flush | forget, self.hws.gtt() + HWS_SCRATCH, 0]);
            v.extend_from_slice(cmds);
            if v.len() % 2 != 0 {
                v.push(MI_NOOP);
            }
            v.extend_from_slice(&[PIPE_CONTROL, PC_CS_STALL | PC_QW_WRITE | PC_GLOBAL_GTT | flush, self.hws.gtt() + HWS_SEQNO, s, MI_USER_INTERRUPT, MI_NOOP]);
            return self.put(&v).then_some(s);
        }
        let mut v: Vec<u32> = Vec::with_capacity(cmds.len() + 112);
        v.extend_from_slice(&[MI_FLUSH_DW | MI_FLUSH_DW_STORE_INDEX | MI_FLUSH_DW_OP_STOREDW | self.kind.forget, HWS_SCRATCH | MI_FLUSH_DW_USE_GTT, 0, MI_NOOP]);
        v.extend_from_slice(cmds);
        if v.len() % 2 != 0 {
            v.push(MI_NOOP);
        }
        let ivb = IVB.load(Relaxed);
        v.extend_from_slice(&[MI_FLUSH_DW | MI_FLUSH_DW_OP_STOREDW | MI_FLUSH_DW_STORE_INDEX | if ivb { MI_INVALIDATE_TLB } else { 0 }, HWS_SEQNO | MI_FLUSH_DW_USE_GTT, s]);
        if ivb {
            // (Ivy Bridge: the number written again, so it's surely in memory when read.)
            for _ in 0..32 {
                v.extend_from_slice(&[MI_STORE_DWORD_INDEX, HWS_SEQNO, s]);
            }
            v.extend_from_slice(&[MI_FLUSH_DW, 0, 0]);
        }
        v.push(MI_USER_INTERRUPT);
        if v.len() % 2 != 0 {
            v.push(MI_NOOP);
        }
        self.put(&v).then_some(s)
    }

    /// The number of the last job finished.
    fn finished(&self) -> u32 {
        unsafe { read_volatile(self.hws.ptr::<u32>().add(HWS_SEQNO as usize / 4)) }
    }

    fn done(&self, s: u32) -> bool {
        self.finished().wrapping_sub(s) as i32 >= 0
    }

    /// Wait for job `s`, up to `ms`.
    fn wait(&self, s: u32, ms: u64) -> bool {
        if self.done(s) {
            return true;
        }
        let end = crate::cpu::now_us() + ms * 1000;
        loop {
            if self.done(s) {
                return true;
            }
            if crate::cpu::now_us() > end {
                return false;
            }
            core::hint::spin_loop();
        }
    }

    /// A job didn't finish (or, `full`, couldn't be given: the ring stayed full): what the
    /// engine was doing to the log, then the engine reset (it's not used again).
    fn stuck(&self, what: &str, full: bool) {
        let _awake = Awake::new();
        let b = self.kind.base;
        kprintln!(
            "intelgt: the {} stopped during {}{}: job {} of {} finished; head {:#x} tail {:#x} acthd {:#x} ipehr {:#x} ipeir {:#x} instdone {:#x} eir {:#x} esr {:#x} error {:#x} fault {:#x} ctl {:#x}",
            self.kind.name,
            what,
            if full { " (its ring stayed full)" } else { "" },
            self.finished(),
            self.seqno,
            r(b + RING_HEAD),
            r(b + RING_TAIL),
            r(b + RING_ACTHD),
            r(b + RING_IPEHR),
            r(b + RING_IPEIR),
            r(b + RING_INSTDONE),
            r(b + RING_EIR),
            r(b + RING_ESR),
            r(0x40A0),
            r(self.kind.fault),
            r(b + RING_CTL)
        );
        w(GDRST, self.kind.domain);
        let reset = wait_for(GDRST, self.kind.domain, 0, 500_000);
        kprintln!("intelgt: the {} {}; not used again (Theos does its work itself)", self.kind.name, if reset { "was reset" } else { "didn't finish resetting" });
    }
}

/// The forcewake register in use and its acknowledgement.
static WAKE: Mutex<Option<(u32, u32)>> = Mutex::new(None);
/// How many are reading or writing the engines' registers right now.
static AWAKE: Mutex<u32> = Mutex::new(0);

/// The chip held awake while this lives (forcewake asked for by the first, let go by the last).
struct Awake;

impl Awake {
    fn new() -> Awake {
        let mut n = AWAKE.lock();
        if *n == 0 && !FAKE.load(Relaxed) {
            if let Some((set, ack)) = *WAKE.lock() {
                w(set, masked_on(1));
                let _ = r(0xA180);
                let _ = wait_for(ack, 1, 1, 50_000);
                // (A read soon after can give 0 until the chip's threads are awake.)
                let _ = wait_for(0x13805C, 7, 0, 5000);
            }
        }
        *n += 1;
        Awake
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        let mut n = AWAKE.lock();
        *n = n.saturating_sub(1);
        if *n == 0 && !FAKE.load(Relaxed) {
            if let Some((set, _)) = *WAKE.lock() {
                w(set, masked_off(1));
            }
        }
    }
}

// ---- start-up -----------------------------------------------------------------------------------

/// Which register holds the chip's engines awake (forcewake, as i915 finds it for these
/// chips): Sandy Bridge's FORCEWAKE (0xA18C, acknowledged at 0x130090); Ivy Bridge's
/// multi-threaded FORCEWAKE_MT (0xA188, acknowledged at 0x130040) where the firmware enabled it
/// (ECOBUS bit 5), else Sandy Bridge's. Tried once and let go again.
fn wake(ivb: bool) -> Option<(u32, u32)> {
    let get = |set: u32, ack: u32| -> bool {
        if !wait_for(ack, 1, 0, 50_000) {
            kprintln!("intelgt: forcewake {:#x} was already acknowledged", set);
        }
        w(set, masked_on(1));
        let _ = r(0xA180);
        let ok = wait_for(ack, 1, 1, 50_000);
        // (A read soon after can give 0 until the chip's threads are awake.)
        let _ = wait_for(0x13805C, 7, 0, 5000);
        ok
    };
    if ivb {
        w(0xA18C, 0);
        let _ = r(0xA180);
        if get(0xA188, 0x130040) {
            let mt = r(0xA180) & 1 << 5 != 0;
            w(0xA188, masked_off(1));
            if mt {
                return Some((0xA188, 0x130040));
            }
        }
    }
    let ok = get(0xA18C, 0x130090);
    w(0xA18C, masked_off(1));
    ok.then_some((0xA18C, 0x130090))
}

/// For the log each minute: how much of that minute the graphics slept between jobs (the
/// chip's own "render standby", RC6), from the chip's counter of its time in standby, and
/// whether the firmware allowed standby at all (its control register).
pub fn idle_line() -> Option<String> {
    WAKE.lock().as_ref()?;
    if FAKE.load(Relaxed) {
        return None;
    }
    // The counter and the state first, and without waking the chip (they aren't in the part
    // that sleeps): reading the control register below wakes it, and it would then be found
    // awake every time. The counter steps every 1.28 microseconds spent in standby.
    static LAST: Mutex<Option<(u32, u64)>> = Mutex::new(None);
    let (state, count, now) = (r(0x138060), r(0x138108), crate::cpu::now_us());
    let asleep = LAST.lock().replace((count, now)).map(|(c0, t0)| (count.wrapping_sub(c0) as u64 * 128 / now.saturating_sub(t0).max(1)).min(100));
    let control = {
        let _awake = Awake::new();
        r(0xA090)
    };
    let allowed = if control & (1 << 31 | 1 << 18) != 0 { "RC6 allowed" } else { "the firmware left RC6 off" };
    Some(match asleep {
        Some(pc) => format!("graphics standby: in standby {}% of the last minute (control {:#x}: {}; state {:#x}, counter {:#x})", pc, control, allowed, state, count),
        None => format!("graphics standby: control {:#x} ({}); state {:#x}, counter {:#x}", control, allowed, state, count),
    })
}

/// Set up the engines, each tried on a job with a known answer (after `intel::init`).
pub fn init(boot_words: &str) {
    if boot_words.split_whitespace().any(|w| w == "noengines") {
        kprintln!("intelgt: not used (boot option noengines)");
        return;
    }
    let Some(chip) = crate::intel::engine_chip() else { return };
    MMIO.store(chip.mmio, Relaxed);
    IVB.store(chip.ivb, Relaxed);
    let t0 = crate::cpu::now_us();
    let Some(fw) = wake(chip.ivb) else {
        kprintln!("intelgt: the chip didn't acknowledge forcewake; its engines aren't used");
        return;
    };
    *WAKE.lock() = Some(fw);
    let _awake = Awake::new();
    // The engines' part of the table: its upper half (4-byte entries; the whole table maps
    // entries x 4 KiB of addresses).
    let entries = (chip.gtt.1 / 4) as u32;
    let virt = crate::memory::map_mmio(chip.gtt.0, chip.gtt.1);
    let (lo, hi) = (entries / 2, entries);
    let scratch = crate::memory::Dma::new(4096, 4096);
    // (What the firmware left there, for the log: valid entries would be surprising.)
    let mut valid = 0u32;
    for k in (lo..hi).step_by(997) {
        valid += unsafe { read_volatile((virt + k as u64 * 4) as *const u32) } & 1;
    }
    *TABLE.lock() = Some(Table { virt, free: alloc::vec![(lo, hi - lo)], scratch, live: Vec::new() });
    kprintln!(
        "intelgt: {}; forcewake {:#x}; engines' memory at GPU addresses {:#x} to {:#x} ({} of {} sampled entries there were valid)",
        if chip.ivb { "Ivy Bridge" } else { "Sandy Bridge" },
        fw.0,
        lo as u64 * 4096,
        hi as u64 * 4096,
        valid,
        (hi - lo).div_ceil(997)
    );
    // Swizzling of tiled memory (bit 6 of addresses mixed with bit 9, if the chip was told to):
    // the video engine's pictures are tiled.
    let swz = r(0x4030) & if chip.ivb { 1 << 5 } else { 1 << 4 } != 0 && r(0x101000) & 1 != 0;
    crate::intelvd::set_swizzle(swz);
    Engine::Blit.try_out(chip.ivb, Can::Copy, "works", blit_test);
    if chip.ivb {
        // The video engine (decoding H.264) and the render engine (textured, blended, scaled
        // shapes, which has two tests of its own): Ivy Bridge's commands and states only so far.
        Engine::Video.try_out(true, Can::Decode, "decodes H.264", crate::intelvd::self_test);
        // (Videos ask it for a decoder from now on: it gives one while the chip can decode.)
        crate::media::dec::set_h264_engine(crate::intelvd::engine);
        render_workarounds(chip.device);
        if Engine::Render.start(true) {
            crate::intelrender::init();
        }
    } else {
        kprintln!("intelgt: the video engine isn't used on Sandy Bridge yet (its decoding commands differ)");
    }
    kprintln!("intelgt: ready in {} ms", (crate::cpu::now_us() - t0) / 1000);
}

/// After deep sleep (everything in the chip was reset): awake again, the engines' memory back
/// in the table, the rings started again. An engine that doesn't start isn't used.
pub fn after_sleep() {
    let Some((_, ack)) = *WAKE.lock() else { return };
    if TABLE.lock().is_none() {
        return;
    }
    let _awake = Awake::new();
    let awake = r(ack) & 1 != 0;
    if let Some(t) = TABLE.lock().as_ref() {
        for &(page, phys, pages) in &t.live {
            t.write(page, phys, pages);
        }
    }
    if Engine::Render.working() {
        if let Some(chip) = crate::intel::engine_chip() {
            render_workarounds(chip.device);
        }
    }
    for e in [Engine::Blit, Engine::Video, Engine::Render] {
        let mut g = e.ring();
        if let Some(rg) = g.as_mut() {
            // The status page says the last job finished (it did, before sleeping).
            unsafe { write_volatile(rg.hws.ptr::<u32>().add(HWS_SEQNO as usize / 4), rg.seqno) };
            if let Err(why) = rg.resume() {
                kprintln!("intelgt: the {} didn't start again after deep sleep ({}): not used", rg.kind.name, why);
                e.let_go(&mut g);
            }
        }
    }
    kprintln!("intelgt: engines back after deep sleep (awake: {})", awake);
}

// ---- the blitter played by the processor ("fakeengines") ---------------------------------------------

/// Boot option "fakeengines": no chip, but its table kept in ordinary memory and the blitter's
/// commands carried out by the processor (`play`), then the same tests and the same use.
pub fn init_fake() {
    FAKE.store(true, Relaxed);
    let entries: u32 = 1 << 18;
    let table: &'static mut [u32] = alloc::vec![0u32; entries as usize].leak();
    let scratch = crate::memory::Dma::new(4096, 4096);
    *TABLE.lock() = Some(Table { virt: table.as_mut_ptr() as u64, free: alloc::vec![(16, entries - 16)], scratch, live: Vec::new() });
    Engine::Blit.try_out(true, Can::Copy, "works", blit_test);
}

/// A GPU address as the processor reaches it, through the table (fake mode).
fn fake_addr(t: &Table, gtt: u32) -> *mut u32 {
    let e = unsafe { read_volatile((t.virt + (gtt / 4096) as u64 * 4) as *const u32) };
    let phys = (e & 0xFFFF_F000) as u64 | ((e & 0xFF0) as u64) << 28;
    (crate::memory::hhdm() + phys + (gtt & 0xFFF) as u64) as *mut u32
}

/// Blitter commands carried out as the chip would (fake mode): XY_COLOR_BLT and
/// XY_SRC_COPY_BLT as their fields are laid out (x1, y1 inclusive; x2, y2 exclusive; pitches
/// in bytes); the others (flushes, status writes) skipped by their lengths.
fn play(cmds: &[u32]) {
    let tl = TABLE.lock();
    let Some(t) = tl.as_ref() else { return };
    let mut i = 0;
    while i < cmds.len() {
        let d = cmds[i];
        let client = d >> 29;
        let len = match client {
            0 => match (d >> 23) & 0x3F {
                0 | 0x02 | 0x0A => 1,
                _ => (d & 0x3F) as usize + 2,
            },
            _ => (d & 0xFF) as usize + 2,
        };
        if i + len > cmds.len() {
            return;
        }
        let c = &cmds[i..i + len];
        if client == 2 {
            let op = (d >> 22) & 0x7F;
            let (x1, y1, x2, y2) = (c[2] & 0xFFFF, c[2] >> 16, c[3] & 0xFFFF, c[3] >> 16);
            let dpitch = c[1] & 0xFFFF;
            for y in y1..y2 {
                for x in x1..x2 {
                    let dst = fake_addr(t, c[4] + y * dpitch + x * 4);
                    let v = match op {
                        0x50 => c[5],
                        0x53 => {
                            let (sx, sy, spitch) = (c[5] & 0xFFFF, c[5] >> 16, c[6] & 0xFFFF);
                            unsafe { read_volatile(fake_addr(t, c[7] + (sy + y - y1) * spitch + (sx + x - x1) * 4)) }
                        }
                        _ => continue,
                    };
                    unsafe { write_volatile(dst, v) };
                }
            }
        }
        i += len;
    }
}

/// The screen's picture put in the (fake) table, for the blitter to write.
fn fake_screen(phys: u64, bytes: usize) -> Option<u32> {
    let mut t = TABLE.lock();
    let t = t.as_mut()?;
    let pages = (bytes + (phys & 0xFFF) as usize).div_ceil(4096) as u32;
    let first = t.take(pages)?;
    t.write(first, phys & !0xFFF, pages);
    Some(first * 4096 + (phys & 0xFFF) as u32)
}

// ---- the blitter -----------------------------------------------------------------------------------

/// Fill a rectangle (x, y, w, h) of 32-bit pixels at `dst` (`pitch` bytes a row).
fn fill_cmd(dst: u32, pitch: u32, r: (u32, u32, u32, u32), colour: u32) -> [u32; 6] {
    [XY_COLOR_BLT, BLT_DEPTH_32 | ROP_COLOR_COPY | pitch, r.1 << 16 | r.0, (r.1 + r.3) << 16 | (r.0 + r.2), dst, colour]
}

/// Copy a w x h rectangle of 32-bit pixels from (sx, sy) of `src` to (dx, dy) of `dst`.
#[allow(clippy::too_many_arguments)]
fn copy_cmd(src: u32, src_pitch: u32, sx: u32, sy: u32, dst: u32, dst_pitch: u32, dx: u32, dy: u32, w: u32, h: u32) -> [u32; 8] {
    [XY_SRC_COPY_BLT, BLT_DEPTH_32 | ROP_SRC_COPY | dst_pitch, dy << 16 | dx, (dy + h) << 16 | (dx + w), dst, sy << 16 | sx, src_pitch, src]
}

/// Run blitter commands and wait for them (start-up tests). False if they didn't finish
/// (the blitter is then stopped).
fn blit_now(cmds: &[u32], what: &str) -> bool {
    Engine::Blit.job(cmds, what).is_some_and(|s| Engine::Blit.wait_as(s, what))
}

/// The blitter tried: rectangles filled and copied in memory and checked pixel by pixel;
/// then how fast it copies.
fn blit_test() -> Result<String, String> {
    let (wd, ht, pitch) = (64u32, 64u32, 256u32);
    let a = Mem::new((pitch * ht) as usize).ok_or("no memory for the test")?;
    let b = Mem::new((pitch * ht) as usize).ok_or("no memory for the test")?;
    let mut cmds = Vec::new();
    cmds.extend_from_slice(&fill_cmd(a.gtt(), pitch, (8, 8, 32, 32), 0x00C0_FFEE));
    cmds.extend_from_slice(&copy_cmd(a.gtt(), pitch, 8, 8, b.gtt(), pitch, 20, 4, 32, 32));
    cmds.extend_from_slice(&fill_cmd(b.gtt(), pitch, (0, 60, 64, 4), 0x0012_3456));
    if !blit_now(&cmds, "its first test") {
        return Err(String::from("its first job didn't finish"));
    }
    let (pa, pb) = (a.words(), b.words());
    let mut wrong = 0;
    let mut first: Option<(u32, u32, u32, u32)> = None;
    for y in 0..ht {
        for x in 0..wd {
            let want_a = if (8..40).contains(&x) && (8..40).contains(&y) { 0x00C0_FFEE } else { 0 };
            let want_b = if y >= 60 {
                0x0012_3456
            } else if (20..52).contains(&x) && (4..36).contains(&y) {
                0x00C0_FFEE
            } else {
                0
            };
            let (ga, gb) = (pa[(y * wd + x) as usize], pb[(y * wd + x) as usize]);
            if ga != want_a || gb != want_b {
                wrong += 1;
                first.get_or_insert((x, y, ga, gb));
            }
        }
    }
    if wrong > 0 {
        let (x, y, ga, gb) = first.unwrap();
        return Err(format!("{} of {} test pixels were wrong (first at {},{}: {:#x} and {:#x})", wrong, wd * ht * 2, x, y, ga, gb));
    }
    // How fast: a 1024 x 1024 copy (4 MiB).
    let (big_w, big_pitch) = (1024u32, 4096u32);
    let (Some(s), Some(d)) = (Mem::new((big_pitch * big_w) as usize), Mem::new((big_pitch * big_w) as usize)) else {
        return Ok(String::from("fill and copy checked"));
    };
    let t0 = crate::cpu::now_us();
    if !blit_now(&copy_cmd(s.gtt(), big_pitch, 0, 0, d.gtt(), big_pitch, 0, 0, big_w, big_w), "its speed test") {
        return Err(String::from("its speed test didn't finish"));
    }
    let us = (crate::cpu::now_us() - t0).max(1);
    Ok(format!("fill and copy checked pixel by pixel; copies 4 MiB in {} us, {} MB/s", us, (big_pitch * big_w) as u64 / us))
}

/// The screen as the blitter writes it: the firmware's picture's place in the translation
/// table, its bytes a row and size.
#[derive(Clone, Copy)]
pub struct Target {
    pub gtt: u32,
    pub pitch: u32,
    pub w: u32,
    pub h: u32,
}

/// The firmware's picture (at `phys`, `w` x `h`, `pitch` bytes a row, its processor view at
/// `virt`) as the blitter can write it: the pipe whose plane shows it (its surface is that
/// place in the aperture; linear, 32-bit XRGB, the same row length), and a strip of it copied
/// by the blitter that matches what the processor reads there. None if the blitter isn't
/// working or anything differs.
pub fn screen_target(phys: u64, virt: u64, w: usize, h: usize, pitch: usize) -> Option<Target> {
    if !can(Can::Copy) {
        return None;
    }
    if FAKE.load(Relaxed) {
        let gtt = fake_screen(phys, pitch * h)?;
        let t = Target { gtt, pitch: pitch as u32, w: w as u32, h: h as u32 };
        return strip_check(t, virt, pitch, 0).then_some(t);
    }
    let chip = crate::intel::engine_chip()?;
    let (ap, ap_size) = chip.aperture?;
    if phys < ap || phys >= ap + ap_size || pitch >= 32768 || w >= 8192 || h >= 8192 {
        kprintln!("intelgt: the screen isn't put on by the blitter: its picture isn't in the chip's aperture (or is too big)");
        return None;
    }
    let off = (phys - ap) as u32;
    let pipes = if chip.ivb { 3 } else { 2 };
    let found = (0..pipes).find(|&p| {
        let base = 0x70180 + p * 0x1000;
        r(base) & 1 << 31 != 0 && r(base + 0x1C).wrapping_add(r(base + 4)) == off
    });
    let Some(p) = found else {
        kprintln!("intelgt: the screen isn't put on by the blitter: no pipe's plane shows the firmware's picture (at aperture offset {:#x})", off);
        return None;
    };
    let base = 0x70180 + p * 0x1000;
    let (cntr, stride) = (r(base), r(base + 8));
    if cntr & 1 << 10 != 0 || (cntr >> 26) & 0xF != 6 || stride as usize != pitch {
        kprintln!("intelgt: the screen isn't put on by the blitter: pipe {}'s plane is set up differently (control {:#x}, stride {})", (b'A' + p as u8) as char, cntr, stride);
        return None;
    }
    // The table entries the firmware made for its picture must say uncached (or nothing): the
    // display engine doesn't look in the last-level cache, so what the blitter writes through a
    // cached entry could stay there unseen.
    let pte0 = TABLE.lock().as_ref().map(|tb| unsafe { read_volatile((tb.virt + (off / 4096) as u64 * 4) as *const u32) }).unwrap_or(0);
    if (pte0 >> 1) & 3 >= 2 {
        kprintln!("intelgt: the screen isn't put on by the blitter: the firmware's table entry for its picture says cached ({:#x})", pte0);
        return None;
    }
    let t = Target { gtt: off, pitch: pitch as u32, w: w as u32, h: h as u32 };
    if !strip_check(t, virt, pitch, p) {
        return None;
    }
    kprintln!("intelgt: the desktop goes on the screen by the blitter (pipe {}, GPU address {:#x}, {} bytes a row; checked against the processor's view; table entry {:#x})", (b'A' + p as u8) as char, off, pitch, pte0);
    Some(t)
}

/// A strip of the screen copied to memory by the blitter, compared with what the processor
/// reads there; then copied back (the same pixels: nothing changes on the screen).
fn strip_check(t: Target, virt: u64, pitch: usize, pipe: u32) -> bool {
    let (sw, sh) = (64u32.min(t.w), 8u32.min(t.h));
    let Some(strip) = Mem::new((sw * sh * 4) as usize) else { return false };
    if !blit_now(&copy_cmd(t.gtt, t.pitch, 0, 0, strip.gtt(), sw * 4, 0, 0, sw, sh), "a copy from the screen") {
        return false;
    }
    let mut differ = 0;
    for y in 0..sh {
        for x in 0..sw {
            let cpu = unsafe { read_volatile((virt + y as u64 * pitch as u64 + x as u64 * 4) as *const u32) };
            if cpu != strip.words()[(y * sw + x) as usize] {
                differ += 1;
            }
        }
    }
    if differ > 0 {
        kprintln!("intelgt: the screen isn't put on by the blitter: {} of {} pixels it copied from pipe {}'s picture differ from what the processor reads", differ, sw * sh, (b'A' + pipe as u8) as char);
        return false;
    }
    if !blit_now(&copy_cmd(strip.gtt(), sw * 4, 0, 0, t.gtt, t.pitch, 0, 0, sw, sh), "a copy to the screen") {
        return false;
    }
    if FAKE.load(Relaxed) {
        kprintln!("intelgt: (played by the processor) the desktop goes on the screen by the blitter");
    }
    grant(Can::Screen);
    true
}

/// Copy rectangles (x, y, w, h) of `src` (32-bit pixels, `pitch` bytes a row) to the screen,
/// `src`'s (0, 0) going to `at`. Returns the job's number (to wait for before the processor
/// writes the screen or `src`), or None if the blitter stopped (the caller then writes the
/// pixels itself, from now on).
pub fn to_screen(t: &Target, src: &Mem, pitch: u32, rects: &[(u32, u32, u32, u32)], at: (u32, u32)) -> Option<u32> {
    let rows = src.len() as u32 / pitch.max(1);
    let mut cmds: Vec<u32> = Vec::with_capacity(rects.len() * 8);
    for &(x, y, rw, rh) in rects {
        let (dx, dy) = (at.0 + x, at.1 + y);
        if dx >= t.w || dy >= t.h || (x + 1) * 4 > pitch || y >= rows {
            continue;
        }
        let rw = rw.min(t.w - dx).min(pitch / 4 - x);
        let rh = rh.min(t.h - dy).min(rows - y);
        if rw == 0 || rh == 0 {
            continue;
        }
        cmds.extend_from_slice(&copy_cmd(src.gtt(), pitch, x, y, t.gtt, t.pitch, dx, dy, rw, rh));
    }
    Engine::Blit.job(&cmds, KINDS[0].work)
}

// ---- the render engine's switches -----------------------------------------------------------------

/// What Linux's i915 sets in Ivy Bridge's render engine before using it (its lists of
/// workarounds for this chip, intel_workarounds.c: `ivb_gt_workarounds_init` and the render
/// engine's): mostly switches that stop known hangs and wrong pictures.
fn render_workarounds(device: u16) {
    let _awake = Awake::new();
    // WaDisableRHWOOptimizationForRenderHang
    w(0x7010, masked_off(1 << 10));
    // WaApplyL3ControlAndL3ChickenMode
    w(0xB01C, 0x3C47_FF8C);
    w(0xB030, 0x2000_0000);
    // WaForceL3Serialization
    w(0xB034, r(0xB034) & !(1 << 27));
    // WaDisableEarlyCull
    w(0x2090, masked_on(1 << 10));
    // WaVSThreadDispatchOverride: every kind of thread scheduled by the hardware.
    w(0x20A0, r(0x20A0) & !0x0077070);
    // WaDisablePSDDualDispatchEnable (the smaller graphics, "GT1").
    if matches!(device, 0x0152 | 0x0156 | 0x015A) {
        w(0xE100, masked_on(1 << 3));
    }
    // Translations forgotten only when asked; replay mode.
    w(RCS + 0x29C, masked_on(1 << 13 | 1 << 11));
    // WaDisable_RenderCache_OperationalFlush, WaDisable4x2SubspanOptimization, 16x4 hashing.
    w(0x7000, masked_off(1));
    w(0x7004, masked_on(1 << 6));
    w(0x7008, (1 << 9 | 1 << 7) << 16 | 1 << 9);
    // WaDisableAsyncFlipPerfMode; commands kept in order.
    w(RCS + RING_MI_MODE, masked_on(1 << 14));
    w(RCS + RING_INSTPM, masked_on(1 << 7));
}

/// The trial mark kept in Settings (`Settings::engines`) for this revision of the code:
/// `state` 0 untried, 1 being tried, 2 works, 3 left alone.
pub fn mark(state: u8) -> u8 {
    REV << 2 | state
}

/// What a saved mark says about this revision (one about another revision says nothing).
pub fn marked(stored: u8) -> u8 {
    if stored >> 2 == REV {
        stored & 3
    } else {
        0
    }
}

/// For Settings: what the chip does for Theos right now, in a few words each (None where
/// there's no such chip).
pub fn summary() -> Option<String> {
    TABLE.lock().as_ref()?;
    let mut does: Vec<&str> = Vec::new();
    if can(Can::Screen) {
        does.push("puts the desktop on the screen");
    } else if can(Can::Copy) {
        does.push("copies pictures (not used for this screen)");
    }
    if can(Can::Decode) {
        does.push("decodes H.264 videos");
    }
    if can(Can::Rects) {
        does.push("enlarges the desktop");
    }
    if can(Can::Triangles) {
        does.push("draws 3D models");
    }
    if crate::intel::overlay_shown() {
        does.push("shows videos itself");
    }
    let mut line = if does.is_empty() { String::from("nothing (Theos does it all itself)") } else { does.join(", ") };
    // (A sentence: its first letter a capital.)
    line[..1].make_ascii_uppercase();
    Some(line)
}
