//! Deep sleep (ACPI S3, "suspend to RAM"): everything but the memory switches off, and a key,
//! the lid or the power button brings the computer back as it was, in a second or two.
//!
//! Going to sleep: the other cores stop, the devices are quiet, the processor's state is put
//! aside (`Ctx`), the firmware is told where to come back to (the FACS waking vector), and the
//! sleep type from the firmware's `_S3` goes into the PM1 control register. Coming back, the
//! firmware starts the first core in 16-bit real mode at that address, below 1 MB: a few
//! instructions (`TRAMPOLINE`) go to 32-bit protected mode, then 64-bit long mode with a
//! temporary page table (Theos's own, plus the low memory mapped where it is), and jump to
//! `resume_entry`, which puts the processor's registers back and returns from `suspend` as if
//! from a function call. The same code starts the other cores again (INIT and STARTUP
//! messages, `smp.rs`). Then `main.rs` sets up the devices again, as at start.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering::SeqCst};
use spin::Mutex;

/// The physical address of the four pages below 1 MB that hold the wake-up code, its stack
/// and the temporary page table (0: none found).
static LOW: AtomicU64 = AtomicU64::new(0);

/// The processor's state while asleep.
#[repr(C)]
pub struct Ctx {
    rbx: u64,
    rbp: u64,
    r12: u64,
    r13: u64,
    r14: u64,
    r15: u64,
    rsp: u64,
    rip: u64,
    cr0: u64,
    cr3: u64,
    cr4: u64,
    efer: u64,
    xcr0: u64,
    // 10-byte descriptor-table registers, each in a 16-byte slot.
    gdtr: [u8; 16],
    idtr: [u8; 16],
    cs: u64,
    ds: u64,
    tr: u64,
}

#[no_mangle]
static mut THEOS_SLEEP_CTX: Ctx = Ctx { rbx: 0, rbp: 0, r12: 0, r13: 0, r14: 0, r15: 0, rsp: 0, rip: 0, cr0: 0, cr3: 0, cr4: 0, efer: 0, xcr0: 0, gdtr: [0; 16], idtr: [0; 16], cs: 0, ds: 0, tr: 0 };

/// Model-specific registers to put back (the PAT gives the screen write-combining; the
/// memory type ranges are the firmware's, but each core needs them).
static MSRS: Mutex<Vec<(u32, u64)>> = Mutex::new(Vec::new());

// The wake-up code. Copied to `LOW`; offsets below are from its start. Fields filled in at
// run time: the GDT's address, the two far jumps' targets, CR3, the stack and where to go.
core::arch::global_asm!(
    ".section .rodata.theos_tramp, \"a\"",
    ".global theos_tramp_start",
    ".global theos_tramp_end",
    ".code16",
    "theos_tramp_start:",
    // A jump over the data block (fixed offsets, see `Layout`).
    ".byte 0xEB, 0x5E",
    ".fill 6, 1, 0",
    // 0x08: the GDT: null, 32-bit code, 32-bit data, 64-bit code.
    ".quad 0",
    ".quad 0x00CF9A000000FFFF",
    ".quad 0x00CF92000000FFFF",
    ".quad 0x00AF9A000000FFFF",
    // 0x28: its descriptor (base patched); 0x30: CR3; 0x38: the stack; 0x40: where to go.
    ".word 31",
    ".long 0",
    ".word 0",
    ".quad 0",
    ".quad 0",
    ".quad 0",
    ".fill 24, 1, 0",
    // 0x60: the code. First a far jump to 0x67 with the segment patched to the code's own
    // (ACPI says firmware enters at vector>>4 : vector&15, but some enter at 0 : vector; Linux's
    // wake-up code does the same).
    "cli",
    "cld",
    ".byte 0xEA",
    ".word 0x67",
    ".word 0",
    "mov ax, cs",
    "mov ds, ax",
    "xor ebx, ebx",
    "mov bx, ax",
    "shl ebx, 4",
    "lgdt [0x28]",
    "mov eax, cr0",
    "or eax, 1",
    "mov cr0, eax",
    ".byte 0x66, 0xEA", // jmp far 0x08:code32 (patched)
    ".long 0",
    ".word 0x08",
    ".code32",
    "mov ax, 0x10",
    "mov ds, ax",
    "mov es, ax",
    "mov ss, ax",
    "mov eax, cr4",
    "or eax, 0x20", // PAE
    "mov cr4, eax",
    "mov eax, [ebx + 0x30]",
    "mov cr3, eax",
    "mov ecx, 0xC0000080",
    "rdmsr",
    "or eax, 0x900", // long mode, no-execute
    "wrmsr",
    "mov eax, cr0",
    "or eax, 0x80000001",
    "mov cr0, eax",
    ".byte 0xEA", // jmp far 0x18:code64 (patched)
    ".long 0",
    ".word 0x18",
    ".code64",
    "mov ebx, ebx",
    "mov rsp, [rbx + 0x38]",
    "mov rax, [rbx + 0x40]",
    "jmp rax",
    "theos_tramp_end:",
    ".text",
);

// Offsets inside the trampoline, found by searching its bytes for the markers above would be
// fragile; they're fixed by its layout instead and checked at start (`init`).
extern "C" {
    static theos_tramp_start: u8;
    static theos_tramp_end: u8;
}

/// Where the fields are, relative to the start (the data block is at fixed offsets; the far
/// jumps' targets are found in the code).
struct Layout {
    far32: usize,
    code32: usize,
    far64: usize,
    code64: usize,
    gdt: usize,
    gdtr: usize,
    cr3: usize,
    stack: usize,
    entry: usize,
    len: usize,
}

fn layout() -> Option<Layout> {
    let start = &raw const theos_tramp_start as usize;
    let end = &raw const theos_tramp_end as usize;
    let code = unsafe { core::slice::from_raw_parts(start as *const u8, end - start) };
    // The 16-bit far jump: 66 EA, then the 4-byte target and 08 00.
    let far32 = 0x60 + code[0x60..].windows(2).position(|w| w == [0x66, 0xEA])? + 2;
    let code32 = far32 + 6;
    // The 32-bit far jump: EA, 4 bytes, 18 00.
    let far64 = code32 + code[code32..].windows(7).position(|w| w[0] == 0xEA && w[5] == 0x18 && w[6] == 0)? + 1;
    let code64 = far64 + 6;
    let ok = code[0x10..0x18] == 0x00CF9A000000FFFFu64.to_le_bytes() && code[0x28] == 31 && code[0x62..0x65] == [0xEA, 0x67, 0];
    ok.then_some(Layout { far32, code32, far64, code64, gdt: 0x08, gdtr: 0x28, cr3: 0x30, stack: 0x38, entry: 0x40, len: end - start })
}

/// Find low memory for the wake-up code (four free pages below 1 MB, from the boot memory
/// map). Without it, deep sleep isn't offered.
pub fn init(free_low: &[(u64, u64)]) {
    if layout().is_none() {
        kprintln!("sleep: the wake-up code's layout isn't as expected; no deep sleep");
        return;
    }
    for &(base, len) in free_low {
        let start = (base.max(0x1000) + 0xFFF) & !0xFFF;
        if start + 0x4000 <= (base + len).min(0xA0000) {
            LOW.store(start, SeqCst);
            kprintln!("sleep: wake-up code will live at {:#x}", start);
            return;
        }
    }
    kprintln!("sleep: no free memory below 1 MB for the wake-up code; no deep sleep");
}

/// Deep sleep works here (set at start by main.rs: the firmware, the wake-up memory, and a way
/// to light the screen again).
pub static AVAILABLE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn available() -> bool {
    AVAILABLE.load(SeqCst)
}

pub fn low_page() -> Option<u64> {
    let v = LOW.load(SeqCst);
    (v != 0).then_some(v)
}

fn rdmsr(m: u32) -> u64 {
    unsafe { x86_64::registers::model_specific::Msr::new(m).read() }
}
fn wrmsr(m: u32, v: u64) {
    unsafe { x86_64::registers::model_specific::Msr::new(m).write(v) }
}

/// The memory type ranges and other per-core registers to give each core again.
fn save_msrs() {
    let mut v = Vec::new();
    v.push((0x277, rdmsr(0x277))); // PAT
    let cap = crate::interrupts::rdmsr_safe(0xFE).unwrap_or(0);
    if cap != 0 {
        if cap & (1 << 8) != 0 {
            for m in [0x250u32, 0x258, 0x259, 0x268, 0x269, 0x26A, 0x26B, 0x26C, 0x26D, 0x26E, 0x26F] {
                v.push((m, rdmsr(m)));
            }
        }
        for k in 0..(cap & 0xFF) as u32 {
            v.push((0x200 + 2 * k, rdmsr(0x200 + 2 * k)));
            v.push((0x201 + 2 * k, rdmsr(0x201 + 2 * k)));
        }
        v.push((0x2FF, rdmsr(0x2FF))); // default type (with the enable bits), last
    }
    *MSRS.lock() = v;
}

/// Put the saved memory types and PAT back on this core (caches off meanwhile, as the
/// processor manuals ask).
pub fn restore_msrs() {
    let v = MSRS.lock().clone();
    unsafe {
        let cr0: u64;
        core::arch::asm!("mov {}, cr0", out(reg) cr0);
        core::arch::asm!("mov cr0, {}", in(reg) (cr0 | 1 << 30) & !(1 << 29));
        core::arch::asm!("wbinvd");
        if let Some(&(_, def)) = v.iter().find(|m| m.0 == 0x2FF) {
            wrmsr(0x2FF, def & !(3 << 10)); // off while changing
        }
        for &(m, val) in &v {
            wrmsr(m, val);
        }
        core::arch::asm!("wbinvd");
        core::arch::asm!("mov cr0, {}", in(reg) cr0);
    }
}

/// Write the wake-up code and its page table into low memory, ready for `entry` with the
/// given stack.
pub fn prepare_trampoline(entry: u64, stack: u64) -> Option<u64> {
    let low = low_page()?;
    let l = layout()?;
    let hhdm = crate::memory::hhdm();
    let dst = (hhdm + low) as *mut u8;
    let src = &raw const theos_tramp_start as *const u8;
    unsafe {
        core::ptr::copy_nonoverlapping(src, dst, l.len);
        let put32 = |off: usize, v: u32| core::ptr::write_unaligned(dst.add(off) as *mut u32, v);
        let put64 = |off: usize, v: u64| core::ptr::write_unaligned(dst.add(off) as *mut u64, v);
        core::ptr::write_unaligned(dst.add(0x65) as *mut u16, (low >> 4) as u16);
        put32(l.far32, (low + l.code32 as u64) as u32);
        put32(l.far64, (low + l.code64 as u64) as u32);
        put32(l.gdtr + 2, (low + l.gdt as u64) as u32);
        // The page table: a copy of Theos's top level (page 1), with the first 2 MiB mapped
        // where they are (page 2: a page-directory-pointer table, page 3: a directory).
        let pml4 = (hhdm + low + 0x1000) as *mut u64;
        let pdpt = (hhdm + low + 0x2000) as *mut u64;
        let pd = (hhdm + low + 0x3000) as *mut u64;
        let (frame, _) = x86_64::registers::control::Cr3::read();
        let cur = (hhdm + frame.start_address().as_u64()) as *const u64;
        for k in 0..512 {
            *pml4.add(k) = *cur.add(k);
        }
        for k in 0..512 {
            *pdpt.add(k) = 0;
            *pd.add(k) = 0;
        }
        *pd = 0x83; // 2 MiB page at 0: present, writable, large
        *pdpt = (low + 0x3000) | 3;
        *pml4 = (low + 0x2000) | 3;
        put64(l.cr3, low + 0x1000);
        put64(l.stack, stack);
        put64(l.entry, entry);
    }
    Some(low)
}

/// Save the callee-saved registers and where to return to; returns 0. Coming back from sleep,
/// `resume_entry` returns from here a second time, with 1.
#[unsafe(naked)]
unsafe extern "C" fn save_ctx(ctx: *mut Ctx) -> u64 {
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
        "xor eax, eax",
        "ret",
    )
}

/// Where the first core arrives in 64-bit mode after sleep (on the wake-up code's stack, with
/// the temporary page table): the control registers first (SSE and AVX must be on before any
/// compiled code runs), then Theos's stack, the rest in `resume_rest`, then back to `save_ctx`'s
/// caller with 1.
#[unsafe(naked)]
pub unsafe extern "C" fn resume_entry() -> ! {
    core::arch::naked_asm!(
        "lea rdi, [rip + THEOS_SLEEP_CTX]",
        // EFER (no-execute, long mode), CR4 (PAE, SSE, XSAVE...), CR0, then the real CR3.
        "mov ecx, 0xC0000080",
        "mov eax, [rdi + 88]",
        "mov edx, [rdi + 92]",
        "wrmsr",
        "mov rax, [rdi + 80]",
        "mov cr4, rax",
        "mov rax, [rdi + 64]",
        "mov cr0, rax",
        "mov rax, [rdi + 72]",
        "mov cr3, rax",
        "mov rsp, [rdi + 48]",
        "sub rsp, 4096", // below the frame `save_ctx` returned from
        "and rsp, -16",
        // XCR0, if it was in use (AVX).
        "mov rax, [rdi + 96]",
        "test rax, rax",
        "jz 2f",
        "xor ecx, ecx",
        "mov edx, [rdi + 100]",
        "xsetbv",
        "2:",
        "lgdt [rdi + 104]",
        "lidt [rdi + 120]",
        "mov rax, [rdi + 144]",
        "mov ds, ax",
        "mov es, ax",
        "mov ss, ax",
        // CS: a far return.
        "push qword ptr [rdi + 136]",
        "lea rax, [rip + 3f]",
        "push rax",
        "retfq",
        "3:",
        "call {rest}",
        "lea rdi, [rip + THEOS_SLEEP_CTX]",
        "mov rbx, [rdi]",
        "mov rbp, [rdi + 8]",
        "mov r12, [rdi + 16]",
        "mov r13, [rdi + 24]",
        "mov r14, [rdi + 32]",
        "mov r15, [rdi + 40]",
        "mov rsp, [rdi + 48]",
        "mov eax, 1",
        "jmp qword ptr [rdi + 56]",
        rest = sym resume_rest,
    )
}

/// Back from sleep, with Theos's stack and segments: the task register (its descriptor is
/// still marked busy from before), the PAT and memory types, and the time stamp counter's
/// jump (it starts again from 0).
extern "C" fn resume_rest() {
    unsafe {
        let ctx = &*(&raw const THEOS_SLEEP_CTX);
        let gdt_base = u64::from_le_bytes(ctx.gdtr[2..10].try_into().unwrap());
        let tr = ctx.tr as u16;
        if tr != 0 {
            let desc = (gdt_base + (tr & !7) as u64 + 5) as *mut u8;
            *desc &= !0x02; // available again
            core::arch::asm!("ltr {0:x}", in(reg) tr);
        }
    }
    restore_msrs();
    crate::cpu::after_sleep();
}

/// For hibernation: the processor's state put aside as for sleep, then `copy` called (it
/// puts the memory aside as it is at this moment) and its answer given back in Some. When
/// that memory is put back later, by another start of Theos that then jumps to
/// `resume_entry`, this returns a second time, with None. The other cores must be stopped
/// and the devices quiet; interrupts are off throughout.
pub fn checkpoint<T>(copy: impl FnOnce() -> T) -> Option<T> {
    capture();
    save_msrs();
    crate::cpu::before_sleep();
    if unsafe { save_ctx(&raw mut THEOS_SLEEP_CTX) } != 0 {
        return None;
    }
    Some(copy())
}

/// Where another start of Theos jumps to after putting a hibernated memory back, and the
/// page table that was in use when it was put aside (`checkpoint`).
pub fn resume_point() -> (u64, u64) {
    (resume_entry as *const () as usize as u64, unsafe { (*(&raw const THEOS_SLEEP_CTX)).cr3 })
}

/// The control registers and descriptor tables as they are, into the saved state.
fn capture() {
    unsafe {
        let ctx = &mut *(&raw mut THEOS_SLEEP_CTX);
        core::arch::asm!("mov {}, cr0", out(reg) ctx.cr0);
        core::arch::asm!("mov {}, cr3", out(reg) ctx.cr3);
        core::arch::asm!("mov {}, cr4", out(reg) ctx.cr4);
        ctx.efer = rdmsr(0xC000_0080);
        ctx.xcr0 = if ctx.cr4 & (1 << 18) != 0 {
            let (lo, hi): (u32, u32);
            core::arch::asm!("xgetbv", in("ecx") 0, out("eax") lo, out("edx") hi);
            (hi as u64) << 32 | lo as u64
        } else {
            0
        };
        core::arch::asm!("sgdt [{}]", in(reg) ctx.gdtr.as_mut_ptr());
        core::arch::asm!("sidt [{}]", in(reg) ctx.idtr.as_mut_ptr());
        let (cs, ds, tr): (u16, u16, u16);
        core::arch::asm!("mov {0:x}, cs", out(reg) cs);
        core::arch::asm!("mov {0:x}, ds", out(reg) ds);
        core::arch::asm!("str {0:x}", out(reg) tr);
        ctx.cs = cs as u64;
        ctx.ds = ds as u64;
        ctx.tr = tr as u64;
    }
}

/// Before starting the other cores at the wake-up code for the first time (the boot loader
/// left them as the firmware had them): the state they take on there, as for waking.
pub fn prepare_cores() {
    capture();
    save_msrs();
}

/// Sleep. Returns Ok once awake again (devices still to be set up), Err if the computer didn't
/// go to sleep. The other cores must be stopped and the devices quiet; interrupts are off
/// throughout.
pub fn suspend(acpi: &crate::power::Acpi) -> Result<(), &'static str> {
    let stack_top = low_page().ok_or("no wake-up memory")? + 0x1000 - 16;
    capture();
    save_msrs();
    let low = prepare_trampoline(resume_entry as *const () as usize as u64, stack_top).ok_or("no wake-up code")?;
    crate::cpu::before_sleep();
    if unsafe { save_ctx(&raw mut THEOS_SLEEP_CTX) } != 0 {
        // Awake.
        return Ok(());
    }
    unsafe { core::arch::asm!("wbinvd") };
    crate::power::enter_s3(acpi, low as u32)?;
    // Still here: the firmware didn't sleep.
    Err("the computer didn't go to sleep")
}
