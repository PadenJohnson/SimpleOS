//! 64-bit ARM's side (QEMU's "virt" machine, the Raspberry Pi 4 with its UEFI firmware):
//! page tables (4 KiB granule, 48 bits: the kernel and the HHDM in the upper half, TTBR1; the
//! switch-over code one to one in the lower half, TTBR0), the memory types the kernel expects
//! (MAIR: 0 cached memory, 1 the framebuffer, uncached normal memory; the rest device), the
//! drop from EL2 to EL1 where the firmware runs at EL2 (the Pi 4), and the other cores,
//! started through PSCI and kept waiting until the kernel gives each somewhere to go, as the
//! boot protocol has it.

use crate::proto::{Arena, Cpu, MpResponse, Request};
use alloc::vec::Vec;

pub const HHDM: u64 = 0xffff_0000_0000_0000;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// Kernel code: read and run.
    Code,
    /// Read only.
    ReadOnly,
    /// Read and write (memory, the kernel's data).
    Data,
    /// The framebuffer: normal memory, not cached (MAIR slot 1).
    Framebuffer,
}

/// MAIR_EL1: slot 0 normal write-back, slot 1 normal non-cacheable, slots 2-7 device-nGnRnE.
const MAIR: u64 = 0xff | 0x44 << 8;
/// SCTLR_EL1: the MMU, data and instruction caches on (and the bits that must be 1).
const SCTLR: u64 = 0x30d0_0800 | 1 | 1 << 2 | 1 << 12;

const VALID: u64 = 1;
const TABLE: u64 = 3; // a table, or a page at the last level
const AF: u64 = 1 << 10;
const SH_INNER: u64 = 3 << 8;
const AP_RO: u64 = 2 << 6;
const PXN: u64 = 1 << 53;
const UXN: u64 = 1 << 54;
const ADDR: u64 = 0x0000_ffff_ffff_f000;

pub struct Tables {
    /// The lower half's root (TTBR0) and the upper half's (TTBR1).
    pub low: u64,
    pub root: u64,
    next: u64,
    end: u64,
}

impl Tables {
    pub fn new(pool: u64, pages: u64) -> Tables {
        let mut t = Tables { low: 0, root: 0, next: pool, end: pool + pages * 4096 };
        t.low = t.table();
        t.root = t.table();
        t
    }

    fn table(&mut self) -> u64 {
        assert!(self.next < self.end, "out of page tables");
        let p = self.next;
        self.next += 4096;
        unsafe { core::ptr::write_bytes(p as *mut u8, 0, 4096) };
        p
    }

    fn leaf_bits(kind: Kind) -> u64 {
        AF | match kind {
            Kind::Code => SH_INNER | AP_RO | UXN,
            Kind::ReadOnly => SH_INNER | AP_RO | PXN | UXN,
            Kind::Data => SH_INNER | PXN | UXN,
            Kind::Framebuffer => 1 << 2 | SH_INNER | PXN | UXN,
        }
    }

    fn down(&mut self, t: u64, i: u64) -> u64 {
        let e = unsafe { &mut *((t + i * 8) as *mut u64) };
        if *e & VALID == 0 {
            *e = self.table() | TABLE;
        }
        assert!(*e & 3 == TABLE, "a block is in the way");
        *e & ADDR
    }

    /// Map `len` bytes at `virt` to `phys` (page-aligned), with 1 GiB and 2 MiB blocks where
    /// they fit.
    pub fn map(&mut self, mut virt: u64, mut phys: u64, len: u64, kind: Kind) {
        let end = virt + ((len + 0xfff) & !0xfff);
        let root = if virt >> 63 != 0 { self.root } else { self.low };
        while virt < end {
            let left = end - virt;
            let idx = |shift: u32| (virt >> shift) & 511;
            let l1 = self.down(root, idx(39));
            let bits = Self::leaf_bits(kind);
            if virt % (1 << 30) == 0 && phys % (1 << 30) == 0 && left >= 1 << 30 {
                let e = unsafe { &mut *((l1 + idx(30) * 8) as *mut u64) };
                if *e & VALID == 0 {
                    *e = phys | bits | VALID;
                }
                virt += 1 << 30;
                phys += 1 << 30;
                continue;
            }
            let l2 = self.down(l1, idx(30));
            if virt % (1 << 21) == 0 && phys % (1 << 21) == 0 && left >= 1 << 21 {
                let e = unsafe { &mut *((l2 + idx(21) * 8) as *mut u64) };
                if *e & VALID == 0 {
                    *e = phys | bits | VALID;
                }
                virt += 1 << 21;
                phys += 1 << 21;
                continue;
            }
            let l3 = self.down(l2, idx(21));
            let e = unsafe { &mut *((l3 + idx(12) * 8) as *mut u64) };
            if *e & VALID == 0 {
                *e = phys | bits | TABLE;
            }
            virt += 4096;
            phys += 4096;
        }
    }

    /// TCR_EL1: 48 bits in both halves, 4 KiB granules, tables cached and inner shareable,
    /// physical addresses as wide as the processor has.
    fn tcr() -> u64 {
        let mmfr0: u64;
        unsafe { core::arch::asm!("mrs {}, id_aa64mmfr0_el1", out(reg) mmfr0) };
        let ips = (mmfr0 & 7).min(5);
        let half = 16 | 1 << 8 | 1 << 10 | 3 << 12; // T0SZ 16, IRGN WB, ORGN WB, inner shareable
        half | half << 16 | 2 << 30 | ips << 32 // TG1 = 4 KiB
    }
}

// ---- the kernel's code, and the firmware's tables --------------------------------------------

/// After the kernel is copied in: its bytes written out of the data cache and the instruction
/// cache emptied, so the processor runs what was copied.
pub fn after_copy(at: u64, len: u64) {
    let ctr: u64;
    unsafe { core::arch::asm!("mrs {}, ctr_el0", out(reg) ctr) };
    let line = 4u64 << ((ctr >> 16) & 15);
    let mut a = at & !(line - 1);
    while a < at + len {
        unsafe { core::arch::asm!("dc cvau, {}", in(reg) a) };
        a += line;
    }
    unsafe { core::arch::asm!("dsb ish", "ic ialluis", "dsb ish", "isb") };
}

/// Write `len` bytes at `at` out to memory (for cores that read them with their caches off).
fn clean(at: u64, len: u64) {
    let mut a = at & !63;
    while a < at + len {
        unsafe { core::arch::asm!("dc civac, {}", in(reg) a) };
        a += 64;
    }
    unsafe { core::arch::asm!("dsb sy") };
}

fn rd32(a: u64) -> u32 {
    unsafe { (a as *const u32).read_unaligned() }
}
fn rd64(a: u64) -> u64 {
    unsafe { (a as *const u64).read_unaligned() }
}

/// An ACPI table by its signature, from the RSDP (the firmware's memory is mapped one to one).
fn acpi_table(rsdp: u64, sig: &[u8; 4]) -> Option<u64> {
    let xsdt = rd64(rsdp + 24);
    if xsdt == 0 {
        return None;
    }
    let len = rd32(xsdt + 4) as u64;
    (36..len).step_by(8).map(|o| rd64(xsdt + o)).find(|&t| t != 0 && unsafe { *(t as *const [u8; 4]) } == *sig)
}

// ---- the other cores ----------------------------------------------------------------------------

/// What a core started through PSCI reads (with its MMU off) to set itself up as the first
/// core is set up: TTBR0, TTBR1, TCR, MAIR, SCTLR, its stack and its entry in the answer.
#[repr(C)]
struct Start {
    ttbr0: u64,
    ttbr1: u64,
    tcr: u64,
    mair: u64,
    sctlr: u64,
    stack: u64,
    cpu: u64,
    mpidr: u64,
}

/// The cores to start (their `Start`s, physical) and how to call PSCI (HVC rather than SMC).
static mut OTHERS: Vec<u64> = Vec::new();
static mut HVC: bool = false;

/// The other cores, from the ACPI MADT: answers the MP request (every core, this one too,
/// as the protocol lists them) and readies a stack and a `Start` for each. They're started
/// in `enter`, after the firmware is left.
pub fn other_cores(arena: &mut Arena, req: Option<Request>, stack_size: u64, rsdp: Option<u64>, pages: &mut dyn FnMut(usize) -> Option<u64>) {
    let (Some(req), Some(rsdp)) = (req, rsdp) else { return };
    let (Some(madt), Some(fadt)) = (acpi_table(rsdp, b"APIC"), acpi_table(rsdp, b"FACP")) else { return };
    // FADT's ARM boot flags: bit 0 PSCI there, bit 1 called with HVC.
    let flags = if rd32(fadt + 4) > 130 { unsafe { *((fadt + 129) as *const u16) } } else { 0 };
    if flags & 1 == 0 {
        return;
    }
    unsafe { HVC = flags & 2 != 0 };
    let me: u64;
    unsafe { core::arch::asm!("mrs {}, mpidr_el1", out(reg) me) };
    let me = me & 0xff_00ff_ffff;
    // Enabled GIC CPU interfaces (type 0x0B): the cores, MPIDR at 68.
    let mut ids = Vec::new();
    let (len, mut o) = (rd32(madt + 4) as u64, 44u64);
    while o + 2 <= len {
        let (kind, l) = unsafe { (*((madt + o) as *const u8), *((madt + o + 1) as *const u8) as u64) };
        if l < 2 {
            break;
        }
        if kind == 0x0B && l >= 76 && rd32(madt + o + 12) & 1 != 0 {
            ids.push(rd64(madt + o + 68) & 0xff_00ff_ffff);
        }
        o += l;
    }
    if !ids.contains(&me) {
        ids.insert(0, me);
    }
    let list = arena.take(8 * ids.len() as u64);
    for (n, &mpidr) in ids.iter().enumerate() {
        let (_, cpu) = arena.put(Cpu { id: n as u32, pad: 0, mpidr, reserved: 0, goto_address: 0, extra: 0 });
        unsafe { *((list + 8 * n as u64) as *mut u64) = cpu };
        if mpidr == me {
            continue;
        }
        let Some(stack) = pages(((stack_size + 4095) / 4096) as usize) else { continue };
        let (start, _) = arena.put(Start { ttbr0: 0, ttbr1: 0, tcr: 0, mair: 0, sctlr: 0, stack: HHDM + stack + ((stack_size + 4095) & !4095), cpu, mpidr });
        unsafe { (*(&raw mut OTHERS)).push(start as u64) };
    }
    let (_, v) = arena.put(MpResponse { revision: 0, flags: 0, bsp_mpidr: me, cpu_ct: ids.len() as u64, cpus: arena.virt(list) });
    req.set_response(v);
}

fn counter() -> u64 {
    let v: u64;
    unsafe { core::arch::asm!("isb", "mrs {}, cntvct_el0", out(reg) v) };
    v
}
fn counter_freq() -> u64 {
    let v: u64;
    unsafe { core::arch::asm!("mrs {}, cntfrq_el0", out(reg) v) };
    v
}

/// PSCI CPU_ON: start core `mpidr` at `entry` (physical, MMU off) with `context` in x0.
/// (The firmware may change x1-x17: KVM sets x1-x3 to 0.)
fn cpu_on(mpidr: u64, entry: u64, context: u64) -> i64 {
    let r: i64;
    unsafe {
        if HVC {
            core::arch::asm!("hvc #0", inout("x0") 0xC400_0003u64 as i64 => r, inout("x1") mpidr => _, inout("x2") entry => _, inout("x3") context => _, out("x4") _, out("x5") _, out("x6") _, out("x7") _, out("x8") _, out("x9") _, out("x10") _, out("x11") _, out("x12") _, out("x13") _, out("x14") _, out("x15") _, out("x16") _, out("x17") _, options(nostack));
        } else {
            core::arch::asm!("smc #0", inout("x0") 0xC400_0003u64 as i64 => r, inout("x1") mpidr => _, inout("x2") entry => _, inout("x3") context => _, out("x4") _, out("x5") _, out("x6") _, out("x7") _, out("x8") _, out("x9") _, out("x10") _, out("x11") _, out("x12") _, out("x13") _, out("x14") _, out("x15") _, out("x16") _, out("x17") _, options(nostack));
        }
    }
    r
}

/// Nothing to prepare on ARM (no descriptor tables); 0.
pub fn prepare(_arena: &mut Arena) -> u64 {
    0
}

// The switch-over, shared by the first core and the others: x1 TTBR0, x2 TTBR1, x3 TCR,
// x4 MAIR, x5 SCTLR, x6 where to go on (in EL1, MMU on, one to one), x7 the stack. Only x9 is
// changed besides. At EL2 (the Pi 4's firmware) EL1 is set up and entered; at EL1 the MMU is
// turned off, set up and turned on again.
core::arch::global_asm!(
    ".global theos_switch",
    "theos_switch:",
    "msr daifset, #0xf",
    "mrs x9, CurrentEL",
    "ubfx x9, x9, #2, #2",
    "cmp x9, #2",
    "b.eq 2f",
    "mrs x9, sctlr_el1",
    "bic x9, x9, #1",
    "msr sctlr_el1, x9",
    "isb",
    "msr mair_el1, x4",
    "msr tcr_el1, x3",
    "msr ttbr0_el1, x1",
    "msr ttbr1_el1, x2",
    "isb",
    "tlbi vmalle1",
    "dsb nsh",
    "isb",
    "msr sctlr_el1, x5",
    "isb",
    "ic iallu",
    "dsb nsh",
    "isb",
    "mov sp, x7",
    "br x6",
    "2:",
    // EL1 in 64-bit mode, nothing trapped to EL2 (E2H off first: EL1's registers by their names).
    "mov x9, #0x80000000",
    "msr hcr_el2, x9",
    "isb",
    "msr mair_el1, x4",
    "msr tcr_el1, x3",
    "msr ttbr0_el1, x1",
    "msr ttbr1_el1, x2",
    "msr sctlr_el1, x5",
    // The counter and timers for EL1, the same IDs, floating point not trapped.
    "mrs x9, cnthctl_el2",
    "orr x9, x9, #3",
    "msr cnthctl_el2, x9",
    "msr cntvoff_el2, xzr",
    "mov x9, #0x33ff",
    "msr cptr_el2, x9",
    "msr hstr_el2, xzr",
    "mrs x9, midr_el1",
    "msr vpidr_el2, x9",
    "mrs x9, mpidr_el1",
    "msr vmpidr_el2, x9",
    // A GICv3's registers for EL1 (ICC_SRE_EL2: SRE, Enable).
    "mrs x9, id_aa64pfr0_el1",
    "ubfx x9, x9, #24, #4",
    "cbz x9, 3f",
    "mrs x9, S3_4_C12_C9_5",
    "orr x9, x9, #0xf",
    "msr S3_4_C12_C9_5, x9",
    "isb",
    "3:",
    "tlbi vmalle1",
    "dsb ish",
    "isb",
    "ic iallu",
    "dsb ish",
    "isb",
    "msr sp_el1, x7",
    "msr elr_el2, x6",
    "mov x9, #0x3c5",
    "msr spsr_el2, x9",
    "eret",
    // The first core: on into the kernel (x8).
    ".global theos_bsp_go",
    "theos_bsp_go:",
    "mov x0, xzr",
    "mov x1, xzr",
    "mov x2, xzr",
    "mov x3, xzr",
    "mov x4, xzr",
    "mov x5, xzr",
    "mov x6, xzr",
    "mov x7, xzr",
    "mov x29, xzr",
    "mov x30, xzr",
    "br x8",
    // Another core, from PSCI (MMU off, x0: its Start).
    ".global theos_ap_start",
    "theos_ap_start:",
    "ldp x1, x2, [x0]",
    "ldp x3, x4, [x0, #16]",
    "ldp x5, x7, [x0, #32]",
    "ldr x19, [x0, #48]",
    "adr x6, theos_ap_go",
    "b theos_switch",
    // Waits until the kernel writes where it should go (goto_address), then goes, with its
    // entry in the answer in x0.
    "theos_ap_go:",
    // (Here: say so, in the answer's reserved field, which the first core waits for.)
    "mov x9, #1",
    "str x9, [x19, #16]",
    "5:",
    "ldr x8, [x19, #24]",
    "cbnz x8, 4f",
    "yield",
    "b 5b",
    "4:",
    "mov x0, x19",
    "mov x30, xzr",
    "br x8",
    ".global theos_switch_end",
    "theos_switch_end:",
);

extern "C" {
    fn theos_switch();
    fn theos_bsp_go();
    fn theos_ap_start();
    static theos_switch_end: u8;
}

/// Where the switch-over code lies (the page tables map it one to one).
pub fn enter_code() -> (u64, u64) {
    (theos_switch as *const () as usize as u64, unsafe { &theos_switch_end as *const u8 as u64 })
}

/// Start the other cores, then the kernel.
pub fn enter(tables: &Tables, stack_top: u64, entry: u64, _gdtr: u64) -> ! {
    let tcr = Tables::tcr();
    // The cores start with their caches off: the code they run first must be in memory itself
    // (not only in this core's caches).
    let (c0, c1) = enter_code();
    clean(c0, c1 - c0);
    for &s in unsafe { (*(&raw const OTHERS)).iter() } {
        let st = unsafe { &mut *(s as *mut Start) };
        (st.ttbr0, st.ttbr1, st.tcr, st.mair, st.sctlr) = (tables.low, tables.root, tcr, MAIR, SCTLR);
        clean(s, core::mem::size_of::<Start>() as u64);
        let r = cpu_on(st.mpidr, theos_ap_start as *const () as usize as u64, s);
        // Wait (up to a second) until it's up, before the next, as Limine does.
        if r == 0 {
            let flag = (st.cpu - HHDM + 16) as *mut u64;
            let (freq, t0) = (counter_freq(), counter());
            while unsafe { core::ptr::read_volatile(flag) } == 0 && counter() - t0 < freq {
                core::hint::spin_loop();
            }
            unsafe { core::ptr::write_volatile(flag, 0) };
        }
    }
    unsafe {
        core::arch::asm!(
            "b theos_switch",
            in("x1") tables.low,
            in("x2") tables.root,
            in("x3") tcr,
            in("x4") MAIR,
            in("x5") SCTLR,
            in("x6") theos_bsp_go as *const () as usize as u64,
            in("x7") stack_top,
            in("x8") entry,
            options(noreturn)
        )
    }
}
