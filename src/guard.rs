//! One piece of Theos failing without taking the rest down.
//!
//! Theos is one program: the desktop, every app and every driver share one address space
//! and call each other directly, which is what makes it small and quick. The price used to
//! be that any mistake anywhere (a number out of range, something missing that was taken
//! for granted, a page that isn't there) stopped everything with the crash screen, and a
//! loop that never ended froze the desktop for good.
//!
//! `run` draws a line around a piece of work (an app drawing itself, taking a click or a
//! key, doing its tick's worth). It notes where it was called from, the way C's `setjmp`
//! does; a panic or a processor fault inside comes back to that point (`catch`, from the
//! panic handler) and `run` says the work failed instead of returning its answer. What was
//! going on inside is abandoned, not cleaned up: what it had allocated stays allocated and a
//! lock it held stays held. So the caller must not use what the work was changing again
//! (the desktop closes the app and gives it a fresh state), and work that holds one of the
//! few locks everything shares is left to finish (`abandon` waits for them to be free).
//!
//! The timer watches work drawn round with `run_watched`: if it has gone on for
//! `PATIENCE` seconds without saying it's still getting somewhere (`alive`, which
//! anything slow by nature calls: reading a disk, a long decode), it's abandoned from the
//! timer's interrupt, the same way. That is what ends a loop that would never end.
//!
//! None of this costs anything while things work: noting the place is a dozen register
//! moves a call, and nothing is checked in between.

use core::cell::UnsafeCell;
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst};
use spin::Mutex;

/// How long watched work may go without a sign of life (seconds).
pub const PATIENCE: u64 = 20;

/// The callee-saved registers, stack pointer and return address of `call_saving`.
#[repr(C)]
struct Jump([u64; 24]);

/// One core's work in progress.
struct Slot {
    /// The core (its APIC ID or MPIDR), or `u32::MAX`: free.
    core: AtomicU32,
    jump: UnsafeCell<Jump>,
    /// The timer's count when the work last showed it was getting somewhere; 0: not watched.
    alive_at: AtomicU64,
    what: Mutex<&'static str>,
}
// SAFETY: a slot's `jump` is only touched by the core that holds the slot.
unsafe impl Sync for Slot {}

const SLOTS: usize = 8;
static SLOT: [Slot; SLOTS] = [const { Slot { core: AtomicU32::new(u32::MAX), jump: UnsafeCell::new(Jump([0; 24])), alive_at: AtomicU64::new(0), what: Mutex::new("") } }; SLOTS];

/// What the last failure was, in words (for the log and the notice): kept in a fixed
/// buffer, so saying it needs no memory.
static LAST: Mutex<([u8; 240], usize)> = Mutex::new(([0; 240], 0));
/// The timer found watched work overdue but a shared lock was held: tried again next tick.
static WAITING: AtomicBool = AtomicBool::new(false);

struct Words<'a>(&'a mut ([u8; 240], usize));
impl core::fmt::Write for Words<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for &b in s.as_bytes() {
            if self.0 .1 < self.0 .0.len() {
                self.0 .0[self.0 .1] = if b == b'\n' { b' ' } else { b };
                self.0 .1 += 1;
            }
        }
        Ok(())
    }
}

fn say(args: core::fmt::Arguments) {
    use core::fmt::Write;
    if let Some(mut l) = LAST.try_lock() {
        l.1 = 0;
        let _ = Words(&mut l).write_fmt(args);
    }
}

/// What the last failure was (the start of it, if it was long).
pub fn last() -> alloc::string::String {
    let l = LAST.lock();
    let mut end = l.1;
    while end > 0 && core::str::from_utf8(&l.0[..end]).is_err() {
        end -= 1;
    }
    alloc::string::String::from(core::str::from_utf8(&l.0[..end]).unwrap_or(""))
}

#[cfg(target_arch = "x86_64")]
fn core_id() -> u32 {
    core::arch::x86_64::__cpuid(1).ebx >> 24
}
#[cfg(target_arch = "aarch64")]
fn core_id() -> u32 {
    let mpidr: u64;
    unsafe { core::arch::asm!("mrs {}, mpidr_el1", out(reg) mpidr, options(nomem, nostack, preserves_flags)) };
    (mpidr & 0xFF_FFFF) as u32
}

#[cfg(target_arch = "x86_64")]
fn interrupts_on() -> bool {
    x86_64::instructions::interrupts::are_enabled()
}
#[cfg(target_arch = "aarch64")]
fn interrupts_on() -> bool {
    let daif: u64;
    unsafe { core::arch::asm!("mrs {}, daif", out(reg) daif, options(nomem, nostack, preserves_flags)) };
    daif & 0x80 == 0
}

/// Save where to come back to, then call `f(arg)`. Returns 0 when `f` returns, 1 when a
/// failure inside it jumped back (`jump_back`).
#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
unsafe extern "C" fn call_saving(jump: *mut Jump, f: extern "C" fn(*mut u8), arg: *mut u8) -> u64 {
    core::arch::naked_asm!(
        "mov [rdi], rbx",
        "mov [rdi + 8], rbp",
        "mov [rdi + 16], r12",
        "mov [rdi + 24], r13",
        "mov [rdi + 32], r14",
        "mov [rdi + 40], r15",
        "lea rax, [rsp + 8]",
        "mov [rdi + 48], rax",
        "mov rax, [rsp]",
        "mov [rdi + 56], rax",
        "sub rsp, 8", // keep the stack lined up to 16 bytes for the call
        "mov rax, rsi",
        "mov rdi, rdx",
        "call rax",
        "add rsp, 8",
        "xor eax, eax",
        "ret",
    )
}

/// Return from `call_saving` once more, with 1, abandoning everything called since.
#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
unsafe extern "C" fn jump_back(jump: *const Jump) -> ! {
    core::arch::naked_asm!(
        "mov rbx, [rdi]",
        "mov rbp, [rdi + 8]",
        "mov r12, [rdi + 16]",
        "mov r13, [rdi + 24]",
        "mov r14, [rdi + 32]",
        "mov r15, [rdi + 40]",
        "mov rsp, [rdi + 48]",
        "mov eax, 1",
        "cld",
        "jmp qword ptr [rdi + 56]",
    )
}

/// The same on 64-bit ARM: x19-x30, the stack pointer and d8-d15 (what a call keeps).
#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
unsafe extern "C" fn call_saving(jump: *mut Jump, f: extern "C" fn(*mut u8), arg: *mut u8) -> u64 {
    core::arch::naked_asm!(
        "stp x19, x20, [x0, #0]",
        "stp x21, x22, [x0, #16]",
        "stp x23, x24, [x0, #32]",
        "stp x25, x26, [x0, #48]",
        "stp x27, x28, [x0, #64]",
        "stp x29, x30, [x0, #80]",
        "mov x9, sp",
        "str x9, [x0, #96]",
        "stp d8, d9, [x0, #104]",
        "stp d10, d11, [x0, #120]",
        "stp d12, d13, [x0, #136]",
        "stp d14, d15, [x0, #152]",
        "stp x29, x30, [sp, #-16]!",
        "mov x9, x1",
        "mov x0, x2",
        "blr x9",
        "ldp x29, x30, [sp], #16",
        "mov x0, #0",
        "ret",
    )
}

#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
unsafe extern "C" fn jump_back(jump: *const Jump) -> ! {
    core::arch::naked_asm!(
        "ldp x19, x20, [x0, #0]",
        "ldp x21, x22, [x0, #16]",
        "ldp x23, x24, [x0, #32]",
        "ldp x25, x26, [x0, #48]",
        "ldp x27, x28, [x0, #64]",
        "ldp x29, x30, [x0, #80]",
        "ldr x9, [x0, #96]",
        "mov sp, x9",
        "ldp d8, d9, [x0, #104]",
        "ldp d10, d11, [x0, #120]",
        "ldp d12, d13, [x0, #136]",
        "ldp d14, d15, [x0, #152]",
        "mov x0, #1",
        "ret",
    )
}

/// This core's slot, if it's in `run`.
fn mine() -> Option<&'static Slot> {
    let me = core_id();
    SLOT.iter().find(|s| s.core.load(SeqCst) == me)
}

fn run_with<R, F: FnOnce() -> R>(what: &'static str, watched: bool, f: F) -> Option<R> {
    // Already inside one on this core: the outer line holds for this too.
    if mine().is_some() {
        return Some(f());
    }
    let me = core_id();
    let Some(slot) = SLOT.iter().find(|s| s.core.compare_exchange(u32::MAX, me, SeqCst, SeqCst).is_ok()) else {
        return Some(f());
    };
    struct Call<F, R> {
        f: Option<F>,
        r: Option<R>,
    }
    extern "C" fn call<F: FnOnce() -> R, R>(p: *mut u8) {
        let c = unsafe { &mut *(p as *mut Call<F, R>) };
        if let Some(f) = c.f.take() {
            c.r = Some(f());
        }
    }
    let mut c = Call { f: Some(f), r: None };
    *slot.what.lock() = what;
    slot.alive_at.store(if watched { crate::interrupts::TICKS.load(SeqCst).max(1) } else { 0 }, SeqCst);
    let irqs = interrupts_on();
    let failed = unsafe { call_saving(slot.jump.get(), call::<F, R>, &mut c as *mut Call<F, R> as *mut u8) };
    slot.alive_at.store(0, SeqCst);
    slot.core.store(u32::MAX, SeqCst);
    if failed != 0 {
        // (A fault or the timer came in with interrupts held off: as they were before.)
        if irqs {
            crate::interrupts::cpu_irq::enable();
        } else {
            crate::interrupts::cpu_irq::disable();
        }
        // (The work is abandoned where it was: what it owned is neither used nor freed.)
        core::mem::forget(c);
        return None;
    }
    c.r.take()
}

/// Run `f`; None if it failed (a panic or a processor fault inside it): see the top of the
/// file for what that leaves behind. `what`: its name, for the log.
pub fn run<R, F: FnOnce() -> R>(what: &'static str, f: F) -> Option<R> {
    run_with(what, false, f)
}

/// As `run`, and watched by the timer: abandoned too if it goes `PATIENCE` seconds without
/// `alive` being called.
pub fn run_watched<R, F: FnOnce() -> R>(what: &'static str, f: F) -> Option<R> {
    run_with(what, true, f)
}

/// Long work says it's still getting somewhere (reading a disk, decoding something big):
/// the timer's patience starts again. Costs a couple of instructions; call it freely.
#[inline]
pub fn alive() {
    if let Some(s) = mine() {
        if s.alive_at.load(SeqCst) != 0 {
            s.alive_at.store(crate::interrupts::TICKS.load(SeqCst).max(1), SeqCst);
        }
    }
}

/// From the panic handler: if this core is in `run`, go back there (doesn't return then).
pub fn catch(info: &PanicInfo) {
    let Some(slot) = mine() else { return };
    slot.core.store(u32::MAX, SeqCst);
    let what = slot.what.try_lock().map_or("", |w| *w);
    say(format_args!("{}", info.message()));
    kprintln!("guard: {} stopped: {} ({})", what, info.message(), info.location().map_or(("?", 0), |l| (l.file(), l.line())).0);
    unsafe { jump_back(slot.jump.get()) }
}

/// From the timer's interrupt, once it has told the interrupt controller it's done: if this
/// core's watched work is overdue, abandon it (doesn't return then). Not while one of the
/// locks everything shares is held: the work may hold it, and would leave it held.
pub fn check_overdue() {
    let Some(slot) = mine() else { return };
    let since = slot.alive_at.load(SeqCst);
    if since == 0 || crate::interrupts::TICKS.load(SeqCst) < since + PATIENCE * crate::interrupts::HZ {
        return;
    }
    if crate::memory::heap_locked() || crate::font::FONTS.is_locked() || crate::serial::LOG.is_locked() {
        WAITING.store(true, SeqCst);
        return;
    }
    WAITING.store(false, SeqCst);
    slot.core.store(u32::MAX, SeqCst);
    let what = slot.what.try_lock().map_or("", |w| *w);
    say(format_args!("it didn't answer for {} seconds", PATIENCE));
    kprintln!("guard: {} didn't answer for {} seconds: stopped", what, PATIENCE);
    unsafe { jump_back(slot.jump.get()) }
}
