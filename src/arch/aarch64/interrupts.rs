//! Interrupts and the timer on 64-bit ARM: the exception vectors (a fault shows Solon's crash
//! screen), the generic interrupt controller (GIC version 2: the GIC-400 of the Raspberry Pi
//! 4 and 5, and QEMU's "virt" machine) and the processor's own timer (the virtual timer,
//! which every ARM core has and a kernel may always use) ticking `HZ` times a second, which
//! everything that waits counts in, as the PIT does on a PC.

use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Timer ticks since start (`HZ` a second).
pub static TICKS: AtomicU64 = AtomicU64::new(0);
pub const HZ: u64 = 100;
/// Interrupts that came in unasked (and were ignored).
pub static STRAY: AtomicU64 = AtomicU64::new(0);

/// The interrupt controller's two parts (virtual addresses, 0 until mapped).
static GICD: AtomicU64 = AtomicU64::new(0);
static GICC: AtomicU64 = AtomicU64::new(0);
/// Timer counts per tick.
static PER_TICK: AtomicU64 = AtomicU64::new(0);

/// The virtual timer's interrupt (a per-core "PPI").
const TIMER_IRQ: u32 = 27;

pub fn hlt() {
    unsafe { asm!("wfi", options(nomem, nostack, preserves_flags)) };
}

fn irqs_masked() -> bool {
    let daif: u64;
    unsafe { asm!("mrs {}, daif", out(reg) daif, options(nomem, nostack, preserves_flags)) };
    daif & (1 << 7) != 0
}

/// Run `f` with interrupts held off (as they were, afterwards).
pub fn without_interrupts<R>(f: impl FnOnce() -> R) -> R {
    let was_masked = irqs_masked();
    if !was_masked {
        cpu_irq::disable();
    }
    let r = f();
    if !was_masked {
        cpu_irq::enable();
    }
    r
}

pub mod cpu_irq {
    use core::arch::asm;

    pub fn enable() {
        unsafe { asm!("msr daifclr, #2", options(nomem, nostack, preserves_flags)) };
    }
    pub fn disable() {
        unsafe { asm!("msr daifset, #2", options(nomem, nostack, preserves_flags)) };
    }
    /// Sleep until an interrupt, then take it. (A pending interrupt wakes WFI even while
    /// interrupts are held off, so none is missed between the check and the sleep.)
    pub fn enable_and_hlt() {
        unsafe { asm!("wfi", "msr daifclr, #2", options(nomem, nostack, preserves_flags)) };
    }
}

/// Busy-wait for `ms` milliseconds (from the processor's counter).
pub fn sleep_ms(ms: u64) {
    let end = crate::cpu::now_us() + ms * 1000;
    while crate::cpu::now_us() < end {
        core::hint::spin_loop();
    }
}


/// A register snapshot taken by the exception vectors.
#[repr(C)]
pub struct Frame {
    pub(crate) x: [u64; 29],
    _pad: u64,
    pub(crate) elr: u64,
    pub(crate) spsr: u64,
    pub(crate) q: [u128; 32],
}

// The vectors: 16 entries of 0x80 bytes (current level with SP_EL0, with SP_ELx, lower level
// AArch64, lower level AArch32; each synchronous, IRQ, FIQ, SError). Each saves x29/x30, puts
// its number in x30 and jumps to the common code, which saves the rest (the floating-point
// registers too: the Rust handler may use them) and calls `solon_exception`.
global_asm!(
    ".section .text.solon_vectors, \"ax\"",
    ".balign 2048",
    ".global solon_vectors",
    "solon_vectors:",
    ".set k, 0",
    ".rept 16",
    ".balign 128",
    "stp x29, x30, [sp, #-16]!",
    "mov x30, #k",
    "b solon_exc_common",
    ".set k, k + 1",
    ".endr",
    "solon_exc_common:",
    "sub sp, sp, #768",
    "stp x0, x1, [sp, #0]",
    "stp x2, x3, [sp, #16]",
    "stp x4, x5, [sp, #32]",
    "stp x6, x7, [sp, #48]",
    "stp x8, x9, [sp, #64]",
    "stp x10, x11, [sp, #80]",
    "stp x12, x13, [sp, #96]",
    "stp x14, x15, [sp, #112]",
    "stp x16, x17, [sp, #128]",
    "stp x18, x19, [sp, #144]",
    "stp x20, x21, [sp, #160]",
    "stp x22, x23, [sp, #176]",
    "stp x24, x25, [sp, #192]",
    "stp x26, x27, [sp, #208]",
    "str x28, [sp, #224]",
    "mrs x2, elr_el1",
    "mrs x3, spsr_el1",
    "stp x2, x3, [sp, #240]",
    "stp q0, q1, [sp, #256]",
    "stp q2, q3, [sp, #288]",
    "stp q4, q5, [sp, #320]",
    "stp q6, q7, [sp, #352]",
    "stp q8, q9, [sp, #384]",
    "stp q10, q11, [sp, #416]",
    "stp q12, q13, [sp, #448]",
    "stp q14, q15, [sp, #480]",
    "stp q16, q17, [sp, #512]",
    "stp q18, q19, [sp, #544]",
    "stp q20, q21, [sp, #576]",
    "stp q22, q23, [sp, #608]",
    "stp q24, q25, [sp, #640]",
    "stp q26, q27, [sp, #672]",
    "stp q28, q29, [sp, #704]",
    "stp q30, q31, [sp, #736]",
    "mov x0, x30",
    "mov x1, sp",
    "bl solon_exception",
    "ldp q0, q1, [sp, #256]",
    "ldp q2, q3, [sp, #288]",
    "ldp q4, q5, [sp, #320]",
    "ldp q6, q7, [sp, #352]",
    "ldp q8, q9, [sp, #384]",
    "ldp q10, q11, [sp, #416]",
    "ldp q12, q13, [sp, #448]",
    "ldp q14, q15, [sp, #480]",
    "ldp q16, q17, [sp, #512]",
    "ldp q18, q19, [sp, #544]",
    "ldp q20, q21, [sp, #576]",
    "ldp q22, q23, [sp, #608]",
    "ldp q24, q25, [sp, #640]",
    "ldp q26, q27, [sp, #672]",
    "ldp q28, q29, [sp, #704]",
    "ldp q30, q31, [sp, #736]",
    "ldp x2, x3, [sp, #240]",
    "msr elr_el1, x2",
    "msr spsr_el1, x3",
    "ldp x0, x1, [sp, #0]",
    "ldp x2, x3, [sp, #16]",
    "ldp x4, x5, [sp, #32]",
    "ldp x6, x7, [sp, #48]",
    "ldp x8, x9, [sp, #64]",
    "ldp x10, x11, [sp, #80]",
    "ldp x12, x13, [sp, #96]",
    "ldp x14, x15, [sp, #112]",
    "ldp x16, x17, [sp, #128]",
    "ldp x18, x19, [sp, #144]",
    "ldp x20, x21, [sp, #160]",
    "ldp x22, x23, [sp, #176]",
    "ldp x24, x25, [sp, #192]",
    "ldp x26, x27, [sp, #208]",
    "ldr x28, [sp, #224]",
    "add sp, sp, #768",
    "ldp x29, x30, [sp], #16",
    "eret",
    ".text",
);

extern "C" {
    static solon_vectors: u8;
}

#[no_mangle]
extern "C" fn solon_exception(kind: u64, frame: &mut Frame) {
    // Out of an app (the vectors for "a lower level": `user.rs`): an interrupt is seen to
    // as ever; then it's for the application layer to say whether the app goes on. (A
    // fault there is the app's alone, and never gets to the crash screen below.)
    if kind >= 8 {
        if kind & 3 == 1 {
            irq(true);
        }
        crate::user::from_app(kind & 3, frame);
        return;
    }
    match kind & 3 {
        1 => irq(false),
        0 => {
            let (esr, far): (u64, u64);
            unsafe {
                asm!("mrs {}, esr_el1", out(reg) esr, options(nomem, nostack, preserves_flags));
                asm!("mrs {}, far_el1", out(reg) far, options(nomem, nostack, preserves_flags));
            }
            let class = esr >> 26;
            let what = match class {
                0x15 => "a system call",
                0x20 | 0x21 => "an instruction fetch fault",
                0x24 | 0x25 => "a data access fault",
                0x22 => "a misaligned instruction address",
                0x26 => "a misaligned stack",
                0x2C => "a floating-point exception",
                0x3C => "a breakpoint",
                0x00 => "an unknown instruction",
                0x07 => "the floating-point unit while off",
                _ => "an exception",
            };
            // x29 and x30 (the return address) were pushed just above the frame.
            let x30 = unsafe { *((frame as *const Frame as *const u8).add(core::mem::size_of::<Frame>() + 8) as *const u64) };
            panic!("CPU exception: {} (ESR {:#x}) at {:#x}, address {:#x}, called from {:#x}", what, esr, frame.elr, far, x30);
        }
        2 => panic!("CPU exception: FIQ at {:#x}", frame.elr),
        _ => {
            let esr: u64;
            unsafe { asm!("mrs {}, esr_el1", out(reg) esr, options(nomem, nostack, preserves_flags)) };
            panic!("CPU exception: SError (ESR {:#x}) at {:#x}", esr, frame.elr);
        }
    }
}

/// The software interrupt that wakes the first core, and the first core's CPU interface
/// (as the distributor's target lists name it).
const WAKE_SGI: u32 = 1;
static FIRST_TARGET: AtomicU64 = AtomicU64::new(0);

/// Wake the first core if it's waiting for an interrupt (an app on another core wants
/// something only it does: `user.rs`).
pub fn wake_first_core() {
    let t = FIRST_TARGET.load(Relaxed);
    if t != 0 && GICD.load(Relaxed) != 0 {
        gicd_w(0xF00, (t as u32) << 16 | WAKE_SGI);
    }
}

fn gicd_r(off: u64) -> u32 {
    unsafe { core::ptr::read_volatile((GICD.load(Relaxed) + off) as *const u32) }
}

fn gicd_w(off: u64, v: u32) {
    unsafe { core::ptr::write_volatile((GICD.load(Relaxed) + off) as *mut u32, v) };
}
fn gicc_r(off: u64) -> u32 {
    unsafe { core::ptr::read_volatile((GICC.load(Relaxed) + off) as *const u32) }
}
fn gicc_w(off: u64, v: u32) {
    unsafe { core::ptr::write_volatile((GICC.load(Relaxed) + off) as *mut u32, v) };
}

/// `in_app`: it came while an app ran (at EL0).
fn irq(in_app: bool) {
    if GICC.load(Relaxed) == 0 {
        return;
    }
    let iar = gicc_r(0x0C);
    let id = iar & 0x3FF;
    // (Another core's timer, met while it runs an app, keeps that app's turns but doesn't
    // count Solon's ticks: the first core does.)
    if id == TIMER_IRQ && in_app && !first_core() {
        unsafe { asm!("msr cntv_tval_el0, {}", in(reg) PER_TICK.load(Relaxed), options(nomem, nostack, preserves_flags)) };
    } else if id == TIMER_IRQ {
        unsafe { asm!("msr cntv_tval_el0, {}", in(reg) PER_TICK.load(Relaxed), options(nomem, nostack, preserves_flags)) };
        if TICKLESS.load(Relaxed) {
            sync_ticks();
        } else {
            TICKS.fetch_add(1, Relaxed);
        }
        TIMER_WAKES.fetch_add(1, Relaxed);
    } else if id == WAKE_SGI {
        // (The first core woken for an app: nothing more to do here.)
    } else if id < 1020 {
        STRAY.fetch_add(1, Relaxed);
    }
    if id < 1020 {
        gicc_w(0x10, iar);
    }
    // Watched work of Solon's own that has gone on too long is abandoned from here (the
    // interrupt is already answered; this doesn't return then).
    if id == TIMER_IRQ && !in_app {
        crate::guard::check_overdue();
    }
}

/// Tickless (see the PC's `interrupts`): `TICKS` follows the processor's counter, which is the
/// timer's own clock here, from `TICK_BASE` (the counter at tick 0).
static TICKLESS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static TICK_BASE: AtomicU64 = AtomicU64::new(0);
static TIMER_WAKES: AtomicU64 = AtomicU64::new(0);
static LONG_SLEEPS: AtomicU64 = AtomicU64::new(0);

fn sync_ticks() {
    let per = PER_TICK.load(Relaxed).max(1);
    TICKS.fetch_max(crate::cpu::timestamp().saturating_sub(TICK_BASE.load(Relaxed)) / per, Relaxed);
}

/// Go tickless (the generic timer can always be set ahead, and counts at one rate).
pub fn tickless_start(allowed: bool) {
    if !allowed || GICC.load(Relaxed) == 0 {
        kprintln!("timer: a steady tick, {} a second", HZ);
        return;
    }
    without_interrupts(|| {
        TICK_BASE.store(crate::cpu::timestamp().saturating_sub(TICKS.load(Relaxed) * PER_TICK.load(Relaxed)), Relaxed);
        TICKLESS.store(true, Relaxed);
    });
    kprintln!("timer: tickless (set for when Solon next needs to look; the clock from the processor's counter)");
}

/// (Times the timer woke a core, long sleeps it was set for) since the last call.
pub fn timer_wakes() -> (u64, u64) {
    (TIMER_WAKES.swap(0, Relaxed), LONG_SLEEPS.swap(0, Relaxed))
}

/// The first core with nothing to do: sleep until an interrupt, the timer's coming `ticks`
/// ticks from now at the latest. Call with interrupts held off; on again on return.
pub fn idle_for(ticks: u64) {
    if ticks <= 1 || !TICKLESS.load(Relaxed) {
        return crate::cpu::idle();
    }
    unsafe { asm!("msr cntv_tval_el0, {}", in(reg) PER_TICK.load(Relaxed) * ticks, options(nomem, nostack, preserves_flags)) };
    LONG_SLEEPS.fetch_add(1, Relaxed);
    crate::cpu::idle();
    without_interrupts(|| {
        sync_ticks();
        unsafe { asm!("msr cntv_tval_el0, {}", in(reg) PER_TICK.load(Relaxed), options(nomem, nostack, preserves_flags)) };
    });
}

/// This core's part: the vectors, its CPU interface, and its timer.
fn start_core() {
    unsafe {
        asm!("msr vbar_el1, {}", "isb", in(reg) &raw const solon_vectors as u64, options(nostack, preserves_flags));
    }
    if GICC.load(Relaxed) == 0 {
        return;
    }
    // The timer's interrupt and the wake-up call: enabled, a middling priority (banked per
    // core).
    gicd_w(0x100, 1 << TIMER_IRQ | 1 << WAKE_SGI);
    unsafe {
        core::ptr::write_volatile((GICD.load(Relaxed) + 0x400 + TIMER_IRQ as u64) as *mut u8, 0xA0);
        core::ptr::write_volatile((GICD.load(Relaxed) + 0x400 + WAKE_SGI as u64) as *mut u8, 0xA0);
    }
    gicc_w(0x04, 0xFF); // let every priority through
    gicc_w(0x00, 1); // CPU interface on
    let freq: u64;
    unsafe { asm!("mrs {}, cntfrq_el0", out(reg) freq, options(nomem, nostack, preserves_flags)) };
    PER_TICK.store((freq / HZ).max(1), Relaxed);
    unsafe {
        asm!("msr cntv_tval_el0, {}", in(reg) PER_TICK.load(Relaxed), options(nomem, nostack, preserves_flags));
        asm!("msr cntv_ctl_el0, {}", in(reg) 1u64, options(nomem, nostack, preserves_flags));
    }
}

/// The first core's MPIDR (it counts the ticks).
static FIRST: AtomicU64 = AtomicU64::new(u64::MAX);

fn first_core() -> bool {
    let mpidr: u64;
    unsafe { asm!("mrs {}, mpidr_el1", out(reg) mpidr, options(nomem, nostack, preserves_flags)) };
    mpidr & 0xFF_FFFF == FIRST.load(Relaxed)
}

/// The vectors first (so a fault is reported), then the interrupt controller and the timer.
pub fn init(_prefer_apic: bool) {
    let mpidr: u64;
    unsafe { asm!("mrs {}, mpidr_el1", out(reg) mpidr, options(nomem, nostack, preserves_flags)) };
    FIRST.store(mpidr & 0xFF_FFFF, Relaxed);
    unsafe {
        asm!("msr vbar_el1, {}", "isb", in(reg) &raw const solon_vectors as u64, options(nostack, preserves_flags));
    }
    match crate::firmware::gic() {
        Some((gicd, gicc, ver)) => {
            kprintln!("interrupts: GIC version {} (distributor {:#x}, CPU interface {:#x})", ver, gicd, gicc);
            if ver > 2 {
                kprintln!("interrupts: only GIC version 2 is supported so far; no timer interrupts");
            } else {
                GICD.store(crate::memory::map_mmio(gicd, 0x1000), Relaxed);
                GICC.store(crate::memory::map_mmio(gicc, 0x2000), Relaxed);
                gicd_w(0x000, 1); // distributor on
                // (This core's own CPU interface, as target lists name it: the first byte of
                // the first target register reads as the core reading it.)
                FIRST_TARGET.store((gicd_r(0x800) & 0xFF) as u64, Relaxed);
            }
        }
        None => kprintln!("interrupts: no interrupt controller in the firmware's tables"),
    }
    start_core();
}

/// Another core starting (its vectors, CPU interface and timer, and what it needs to run
/// apps that run separately).
pub fn init_ap() {
    start_core();
    crate::user::init_core();
}

/// After deep sleep (not on ARM yet).
pub fn resume() {
    start_core();
}

