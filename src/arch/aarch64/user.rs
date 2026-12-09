//! An app on 64-bit ARM runs at EL0 (the processor's lowest level) with page tables of its
//! own for the lower half of the address space (TTBR0_EL1); the kernel's half (TTBR1_EL1)
//! stays as it is, and its pages are for EL1 alone.
//!
//! Whatever brings the processor out of an app (a call: `svc`; an interrupt; a fault)
//! arrives at the vectors for "a lower level" (`interrupts.rs`), on the kernel's stack just
//! under where `enter` let the app go, with the app's registers saved there. `from_app`
//! decides: an interrupt before the turn is over goes back to the app; anything else, the
//! app's registers are put by and `enter` returns into the kernel as it was. So a turn
//! needs no trick to end, as on a PC: the timer's interrupt ends it directly.

use super::*;
use crate::interrupts::Frame;
use core::arch::asm;
use core::sync::atomic::{AtomicU64, Ordering::SeqCst};

/// AArch64 in a program file's header.
pub const MACHINE: usize = 0xB7;
/// (No page for ending a turn is needed here.)
pub const TURN_CODE: [u8; 0] = [];

/// The kernel's stack pointer while an app runs, and where the app's registers go.
static mut KSP: u64 = 0;
static mut CUR: *mut Regs = core::ptr::null_mut();
/// When the app's turn is over (`cpu::now_us`'s time).
static DEADLINE: AtomicU64 = AtomicU64::new(u64::MAX);
/// What the last fault in an app was: the processor's syndrome, the address it was after,
/// and the instruction.
static FAULT: spin::Mutex<(u64, u64, u64)> = spin::Mutex::new((0, 0, 0));
/// The lower half's page tables and settings as the kernel has them (TTBR0, TCR).
static KERNEL_LOW: spin::Mutex<(u64, u64)> = spin::Mutex::new((0, 0));

/// An app's registers while it isn't running: x0-x30, its stack pointer, where it is, its
/// flags, and the floating-point and vector registers with their control and status.
/// (`enter` knows these places.)
#[repr(C)]
pub struct Regs {
    x: [u64; 31],
    sp: u64,
    pc: u64,
    pstate: u64,
    fpcr: u64,
    fpsr: u64,
    q: [u128; 32],
}

impl Regs {
    pub fn new(entry: u64, stack_top: u64) -> Box<Regs> {
        Box::new(Regs { x: [0; 31], sp: stack_top, pc: entry, pstate: 0, fpcr: 0, fpsr: 0, q: [0; 32] })
    }
    pub fn number(&self) -> u64 {
        self.x[8]
    }
    pub fn arg(&self, i: usize) -> u64 {
        self.x[i]
    }
    pub fn answer(&mut self, a: u64) {
        self.x[0] = a;
    }
    pub fn answer2(&mut self, a: u64, b: u64) {
        self.x[0] = a;
        self.x[1] = b;
    }
}

/// Let the app run: the registers a call keeps are put on the kernel's stack, the app's
/// taken up, and the processor goes to EL0. Returns when `leave` is called from the
/// vectors' handler (1: a call, 2: its turn is over, 3: a fault), as if this had been an
/// ordinary call. Interrupts must be off.
#[unsafe(naked)]
unsafe extern "C" fn enter(regs: *mut Regs) -> u64 {
    core::arch::naked_asm!(
        "sub sp, sp, #160",
        "stp x19, x20, [sp, #0]",
        "stp x21, x22, [sp, #16]",
        "stp x23, x24, [sp, #32]",
        "stp x25, x26, [sp, #48]",
        "stp x27, x28, [sp, #64]",
        "stp x29, x30, [sp, #80]",
        "stp d8, d9, [sp, #96]",
        "stp d10, d11, [sp, #112]",
        "stp d12, d13, [sp, #128]",
        "stp d14, d15, [sp, #144]",
        "adrp x9, {ksp}",
        "add x9, x9, :lo12:{ksp}",
        "mov x10, sp",
        "str x10, [x9]",
        "ldr x9, [x0, #256]",
        "msr elr_el1, x9",
        "ldr x9, [x0, #264]",
        "msr spsr_el1, x9",
        "ldr x9, [x0, #248]",
        "msr sp_el0, x9",
        "ldr x9, [x0, #272]",
        "msr fpcr, x9",
        "ldr x9, [x0, #280]",
        "msr fpsr, x9",
        "ldp q0, q1, [x0, #288]",
        "ldp q2, q3, [x0, #320]",
        "ldp q4, q5, [x0, #352]",
        "ldp q6, q7, [x0, #384]",
        "ldp q8, q9, [x0, #416]",
        "ldp q10, q11, [x0, #448]",
        "ldp q12, q13, [x0, #480]",
        "ldp q14, q15, [x0, #512]",
        "ldp q16, q17, [x0, #544]",
        "ldp q18, q19, [x0, #576]",
        "ldp q20, q21, [x0, #608]",
        "ldp q22, q23, [x0, #640]",
        "ldp q24, q25, [x0, #672]",
        "ldp q26, q27, [x0, #704]",
        "ldp q28, q29, [x0, #736]",
        "ldp q30, q31, [x0, #768]",
        "ldp x2, x3, [x0, #16]",
        "ldp x4, x5, [x0, #32]",
        "ldp x6, x7, [x0, #48]",
        "ldp x8, x9, [x0, #64]",
        "ldp x10, x11, [x0, #80]",
        "ldp x12, x13, [x0, #96]",
        "ldp x14, x15, [x0, #112]",
        "ldp x16, x17, [x0, #128]",
        "ldp x18, x19, [x0, #144]",
        "ldp x20, x21, [x0, #160]",
        "ldp x22, x23, [x0, #176]",
        "ldp x24, x25, [x0, #192]",
        "ldp x26, x27, [x0, #208]",
        "ldp x28, x29, [x0, #224]",
        "ldr x30, [x0, #240]",
        "ldp x0, x1, [x0, #0]",
        "eret",
        ksp = sym KSP,
    )
}

/// From the vectors' handler: the kernel's stack as `enter` left it taken up again (what
/// the vectors put under it is dropped), and `enter` returns `how`.
#[unsafe(naked)]
unsafe extern "C" fn leave(how: u64) -> ! {
    core::arch::naked_asm!(
        "adrp x9, {ksp}",
        "add x9, x9, :lo12:{ksp}",
        "ldr x9, [x9]",
        "mov sp, x9",
        "ldp x19, x20, [sp, #0]",
        "ldp x21, x22, [sp, #16]",
        "ldp x23, x24, [sp, #32]",
        "ldp x25, x26, [sp, #48]",
        "ldp x27, x28, [sp, #64]",
        "ldp x29, x30, [sp, #80]",
        "ldp d8, d9, [sp, #96]",
        "ldp d10, d11, [sp, #112]",
        "ldp d12, d13, [sp, #128]",
        "ldp d14, d15, [sp, #144]",
        "add sp, sp, #160",
        "ret",
        ksp = sym KSP,
    )
}

pub fn init() {
    // An app may not hold interrupts off (SCTLR_EL1.UMA: the instruction traps at EL0),
    // whatever the firmware left there: the timer's interrupt is what ends its turn.
    unsafe {
        asm!("mrs {t}, sctlr_el1", "bic {t}, {t}, #(1 << 9)", "msr sctlr_el1, {t}", "isb", t = out(reg) _, options(nostack, preserves_flags));
    }
}

/// How an app came back.
pub enum Left {
    Call,
    TimeUp,
    Fault(String),
}

/// The app runs until it calls, its turn is over (`until`, in `cpu::now_us`'s time) or it
/// faults. Its address space must be the one in use (`Space::enter`).
pub fn run(regs: &mut Regs, until: u64) -> Left {
    // (Only what the app may set in its state: the four arithmetic flags; EL0, interrupts on.)
    regs.pstate &= 0xF000_0000;
    DEADLINE.store(until, SeqCst);
    crate::interrupts::cpu_irq::disable();
    unsafe { CUR = regs };
    let how = unsafe { enter(regs) };
    // (The kernel's own floating-point settings, whatever the app chose for itself.)
    unsafe { asm!("msr fpcr, xzr", options(nomem, nostack, preserves_flags)) };
    DEADLINE.store(u64::MAX, SeqCst);
    crate::interrupts::cpu_irq::enable();
    match how {
        1 => Left::Call,
        2 => Left::TimeUp,
        _ => {
            let (esr, far, at) = *FAULT.lock();
            let stack = layout::STACK_TOP - layout::STACK;
            Left::Fault(match esr >> 26 {
                0x20 | 0x24 if far >> 55 & 1 != 0 => format!("it tried to use Solon's own memory (at {:#x}, from its instruction at {:#x})", far, at),
                0x24 if (stack - 0x10_0000..stack).contains(&far) => format!("it ran out of stack (its instruction at {:#x})", at),
                0x20 | 0x24 => format!("it used memory that isn't its own (at {:#x}, from its instruction at {:#x})", far, at),
                0x01 | 0x18 => format!("it tried something only Solon itself may do (its instruction at {:#x})", at),
                0x00 | 0x0E => format!("it ran into something that isn't an instruction (at {:#x})", at),
                0x22 | 0x26 => format!("its stack or its place in the program went askew (at {:#x})", at),
                _ => format!("the processor stopped it (syndrome {:#x}, its instruction at {:#x})", esr, at),
            })
        }
    }
}

/// From the exception vectors, for whatever arrived while an app ran (`kind`: 0 an
/// exception of the app's own doing, 1 an interrupt, already seen to; else an error). An
/// interrupt before the app's turn is over: returns, and the app goes on. Otherwise this
/// doesn't return: the app's registers are put by, and `run` goes on in the kernel.
pub fn from_app(kind: u64, frame: &mut Frame) {
    let how = match kind {
        1 if crate::cpu::now_us() < DEADLINE.load(SeqCst) => return,
        1 => 2,
        _ => {
            let (esr, far): (u64, u64);
            unsafe {
                asm!("mrs {}, esr_el1", out(reg) esr, options(nomem, nostack, preserves_flags));
                asm!("mrs {}, far_el1", out(reg) far, options(nomem, nostack, preserves_flags));
            }
            if kind == 0 && esr >> 26 == 0x15 {
                1 // (svc: a call)
            } else {
                if let Some(mut f) = FAULT.try_lock() {
                    *f = (if kind == 0 { esr } else { 0xFFFF_FFFF }, far, frame.elr);
                }
                3
            }
        }
    };
    unsafe {
        let regs = &mut *CUR;
        regs.x[..29].copy_from_slice(&frame.x);
        // (x29 and x30 were pushed just above the frame.)
        let above = (frame as *const Frame as *const u8).add(core::mem::size_of::<Frame>()) as *const u64;
        regs.x[29] = *above;
        regs.x[30] = *above.add(1);
        regs.pc = frame.elr;
        regs.pstate = frame.spsr;
        regs.q = frame.q;
        asm!("mrs {}, sp_el0", out(reg) regs.sp, options(nomem, nostack, preserves_flags));
        asm!("mrs {}, fpcr", out(reg) regs.fpcr, options(nomem, nostack, preserves_flags));
        asm!("mrs {}, fpsr", out(reg) regs.fpsr, options(nomem, nostack, preserves_flags));
        leave(how)
    }
}

/// An address space: four levels of page tables for the lower half (4 KiB pages, 48 bits).
pub struct Space {
    root: *mut u64,
    tables: Vec<*mut u64>,
    /// MAIR's slot for ordinary cached memory.
    attr: u64,
}

fn table_of(phys: u64) -> *mut u64 {
    (phys + crate::memory::hhdm()) as *mut u64
}

fn ttbr0() -> u64 {
    let v: u64;
    unsafe { asm!("mrs {}, ttbr0_el1", out(reg) v, options(nomem, nostack, preserves_flags)) };
    v
}

impl Space {
    pub fn new() -> Option<Space> {
        let mair: u64;
        unsafe { asm!("mrs {}, mair_el1", out(reg) mair, options(nomem, nostack, preserves_flags)) };
        let attr = (0..8).find(|&i| (mair >> (i * 8)) as u8 == 0xFF)?;
        let root = new_page() as *mut u64;
        (!root.is_null()).then(|| Space { root, tables: alloc::vec![root], attr })
    }

    pub fn tables(&self) -> usize {
        self.tables.len()
    }

    /// Put `page` (4 KiB of the kernel's heap) at `virt` for the app: to read, to write
    /// too if `write`, to run if `exec`.
    pub fn map(&mut self, virt: u64, page: *mut u8, write: bool, exec: bool) -> bool {
        if virt >= 1 << 47 {
            return false;
        }
        let mut table = self.root;
        for level in (1..4).rev() {
            let e = unsafe { table.add((virt >> (12 + 9 * level) & 511) as usize) };
            if unsafe { *e } & 3 != 3 {
                let t = new_page() as *mut u64;
                if t.is_null() {
                    return false;
                }
                self.tables.push(t);
                unsafe { *e = crate::memory::phys_of(t) | 3 };
            }
            table = table_of(unsafe { *e } & 0x0000_FFFF_FFFF_F000);
        }
        // A page: this memory type, used (AF), shared between cores as memory is, for EL0
        // (AP[1]), read-only unless `write` (AP[2]), not global, never run by the kernel
        // (PXN), run by the app only if `exec` (UXN).
        let leaf = crate::memory::phys_of(page) | 3 | self.attr << 2 | 1 << 10 | 3 << 8 | 1 << 6 | (!write as u64) << 7 | 1 << 11 | 1 << 53 | (!exec as u64) << 54;
        unsafe {
            core::ptr::write_volatile(table.add((virt >> 12 & 511) as usize), leaf);
            if self.current() {
                asm!("dsb ishst", "tlbi vmalle1", "dsb ish", "isb", options(nostack, preserves_flags));
            }
        }
        true
    }

    fn current(&self) -> bool {
        ttbr0() & 0x0000_FFFF_FFFF_F000 == crate::memory::phys_of(self.root)
    }

    /// The processor uses this address space for the lower half from here on: 48 bits of
    /// it, 4 KiB pages, walked as cached memory.
    pub fn enter(&self) {
        let tcr: u64;
        unsafe { asm!("mrs {}, tcr_el1", out(reg) tcr, options(nomem, nostack, preserves_flags)) };
        *KERNEL_LOW.lock() = (ttbr0(), tcr);
        let ours = tcr & !0xFFFF | 16 | 1 << 8 | 1 << 10 | 3 << 12;
        unsafe {
            asm!("msr tcr_el1, {}", "msr ttbr0_el1, {}", "isb", "tlbi vmalle1", "dsb ish", "isb", in(reg) ours, in(reg) crate::memory::phys_of(self.root), options(nostack, preserves_flags));
        }
    }

    /// The lower half as the kernel had it (if this space was in use).
    pub fn leave(&self) {
        if !self.current() {
            return;
        }
        let (ttbr, tcr) = *KERNEL_LOW.lock();
        unsafe {
            asm!("msr ttbr0_el1, {}", "msr tcr_el1, {}", "isb", "tlbi vmalle1", "dsb ish", "isb", in(reg) ttbr, in(reg) tcr, options(nostack, preserves_flags));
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

/// Part of a program was just written into memory (`p`, as the kernel sees it): out of the
/// data cache with it, and nothing of what those pages held before left in the
/// instruction cache.
pub fn code_written(p: *mut u8, n: usize) {
    crate::cpu::flush_range(p as u64, n);
    unsafe { asm!("ic iallu", "dsb ish", "isb", options(nostack, preserves_flags)) };
}
