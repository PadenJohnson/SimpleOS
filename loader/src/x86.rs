//! A PC's side: page tables (4 levels: the kernel where it's linked, all memory at the HHDM,
//! the framebuffer write-combined), the processor set up as the boot protocol says (PAT,
//! no-execute, write protection, a GDT with 64-bit code at 0x28), and the jump into the kernel.

pub const HHDM: u64 = 0xffff_8000_0000_0000;

const P: u64 = 1;
const RW: u64 = 2;
const PWT: u64 = 1 << 3;
const PS: u64 = 1 << 7;
const NX: u64 = 1 << 63;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// Kernel code: read and run.
    Code,
    /// Read only.
    ReadOnly,
    /// Read and write (memory, the kernel's data).
    Data,
    /// The framebuffer: written in bursts (PAT entry 5, write-combining).
    Framebuffer,
}

pub struct Tables {
    pub root: u64,
    next: u64,
    end: u64,
    big: bool,
    nx: bool,
}

fn cpuid(leaf: u32) -> (u32, u32, u32, u32) {
    #[cfg(target_arch = "x86_64")]
    let r = core::arch::x86_64::__cpuid(leaf);
    #[cfg(target_arch = "x86")]
    let r = core::arch::x86::__cpuid(leaf);
    (r.eax, r.ebx, r.ecx, r.edx)
}

impl Tables {
    /// Page tables taken from `pool` (physical, `pages` of them, zeroed).
    pub fn new(pool: u64, pages: u64) -> Tables {
        let ext = cpuid(0x8000_0000).0 >= 0x8000_0001;
        let edx = if ext { cpuid(0x8000_0001).3 } else { 0 };
        let mut t = Tables { root: 0, next: pool, end: pool + pages * 4096, big: edx & (1 << 26) != 0, nx: edx & (1 << 20) != 0 };
        t.root = t.table();
        t
    }

    pub fn nx(&self) -> bool {
        self.nx
    }

    fn table(&mut self) -> u64 {
        assert!(self.next < self.end, "out of page tables");
        let p = self.next;
        self.next += 4096;
        unsafe { core::ptr::write_bytes(p as *mut u8, 0, 4096) };
        p
    }

    fn leaf_bits(&self, kind: Kind, large: bool) -> u64 {
        let nx = if self.nx { NX } else { 0 };
        let pat = if large { 1 << 12 } else { 1 << 7 };
        P | match kind {
            Kind::Code => 0,
            Kind::ReadOnly => nx,
            Kind::Data => RW | nx,
            // PAT entry 5 (PAT bit, PWT): write-combining, as the boot protocol's PAT has it.
            Kind::Framebuffer => RW | nx | pat | PWT,
        }
    }

    /// The table one level down from entry `i` of table `t` (made if missing).
    fn down(&mut self, t: u64, i: u64) -> u64 {
        let e = unsafe { &mut *((t + i * 8) as *mut u64) };
        if *e & P == 0 {
            *e = self.table() | P | RW;
        }
        assert!(*e & PS == 0, "a large page is in the way");
        *e & 0x000f_ffff_ffff_f000
    }

    /// Map `len` bytes at `virt` to `phys` (both page-aligned), with the largest pages that fit.
    pub fn map(&mut self, mut virt: u64, mut phys: u64, len: u64, kind: Kind) {
        let end = virt + ((len + 0xfff) & !0xfff);
        while virt < end {
            let left = end - virt;
            let idx = |shift: u32| (virt >> shift) & 511;
            let pdpt = self.down(self.root, idx(39));
            if self.big && virt % (1 << 30) == 0 && phys % (1 << 30) == 0 && left >= 1 << 30 {
                let e = unsafe { &mut *((pdpt + idx(30) * 8) as *mut u64) };
                if *e & P == 0 {
                    *e = phys | PS | self.leaf_bits(kind, true);
                }
                virt += 1 << 30;
                phys += 1 << 30;
                continue;
            }
            let pd = self.down(pdpt, idx(30));
            if virt % (1 << 21) == 0 && phys % (1 << 21) == 0 && left >= 1 << 21 {
                let e = unsafe { &mut *((pd + idx(21) * 8) as *mut u64) };
                if *e & P == 0 {
                    *e = phys | PS | self.leaf_bits(kind, true);
                }
                virt += 1 << 21;
                phys += 1 << 21;
                continue;
            }
            let pt = self.down(pd, idx(21));
            let e = unsafe { &mut *((pt + idx(12) * 8) as *mut u64) };
            if *e & P == 0 {
                *e = phys | self.leaf_bits(kind, false);
            }
            virt += 4096;
            phys += 4096;
        }
    }
}

use crate::proto::{Arena, Request};

/// After the kernel is copied in: nothing to do on a PC (its caches see the same as its
/// instruction fetches).
pub fn after_copy(_at: u64, _len: u64) {}

/// The PC's other cores: Theos starts them itself (from the ACPI tables, as it does after
/// deep sleep), so the request goes unanswered.
pub fn other_cores(_arena: &mut Arena, _req: Option<Request>, _stack_size: u64, _rsdp: Option<u64>, _pages: &mut dyn FnMut(usize) -> Option<u64>) {}

/// The GDT and its descriptor among the answers; returns the descriptor's address.
pub fn prepare(arena: &mut Arena) -> u64 {
    let gdt = arena.take(8 * GDT.len() as u64);
    unsafe { core::ptr::copy_nonoverlapping(GDT.as_ptr(), gdt as *mut u64, GDT.len()) };
    let d = arena.take(16);
    unsafe {
        (d as *mut u16).write_unaligned((8 * GDT.len() - 1) as u16);
        ((d + 2) as *mut u64).write_unaligned(arena.virt(gdt));
    }
    d
}

/// The GDT the boot protocol describes: null, 16-, 32- and 64-bit code and data (64-bit code
/// at 0x28, data at 0x30).
pub const GDT: [u64; 7] = [0, 0x0000_9a00_0000_ffff, 0x0000_9200_0000_ffff, 0x00cf_9a00_0000_ffff, 0x00cf_9200_0000_ffff, 0x00af_9b00_0000_ffff, 0x00cf_9300_0000_ffff];

#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".global theos_enter",
    "theos_enter:",
    // rdi: page tables, rsi: the kernel's stack, rdx: where the kernel starts,
    // rcx: the GDT's descriptor (loader's address; the GDT itself at its HHDM address).
    "cli",
    "mov r8, rdx",
    "lgdt [rcx]",
    "mov cr3, rdi",
    "mov rsp, rsi",
    "push 0x28",
    "lea rax, [rip + 2f]",
    "push rax",
    "retfq",
    "2:",
    "mov ax, 0x30",
    "mov ds, ax",
    "mov es, ax",
    "mov ss, ax",
    "mov fs, ax",
    "mov gs, ax",
    "mov rdx, r8",
    "xor eax, eax",
    "xor ebx, ebx",
    "xor ecx, ecx",
    "xor esi, esi",
    "xor edi, edi",
    "xor ebp, ebp",
    "xor r8d, r8d",
    "xor r9d, r9d",
    "xor r10d, r10d",
    "xor r11d, r11d",
    "xor r12d, r12d",
    "xor r13d, r13d",
    "xor r14d, r14d",
    "xor r15d, r15d",
    // (No return address: the kernel never returns.)
    "push 0",
    "jmp rdx",
    ".global theos_enter_end",
    "theos_enter_end:",
);

// (System V's convention, as the code above reads its arguments: on UEFI, "C" is Microsoft's.)
#[cfg(target_arch = "x86_64")]
extern "sysv64" {
    fn theos_enter(cr3: u64, stack: u64, entry: u64, gdtr: u64) -> !;
}
#[cfg(target_arch = "x86_64")]
extern "C" {
    static theos_enter_end: u8;
}

/// Where the jump into the kernel lies (the page tables map it one to one, so it carries on
/// after switching to them).
#[cfg(target_arch = "x86_64")]
pub fn enter_code() -> (u64, u64) {
    (theos_enter as *const () as usize as u64, unsafe { &theos_enter_end as *const u8 as u64 })
}

/// The processor as the protocol hands it over, then the kernel. `gdtr` is 10 bytes: the
/// GDT's limit and its address in the HHDM.
#[cfg(target_arch = "x86_64")]
pub fn enter(tables: &Tables, stack_top: u64, entry: u64, gdtr: u64) -> ! {
    unsafe {
        // PAT: write-back, write-through, uncached-minus, uncached, write-protect,
        // write-combining (as Limine sets it; Theos maps the framebuffer with entry 5).
        core::arch::asm!("wrmsr", in("ecx") 0x277u32, in("eax") 0x0007_0406u32, in("edx") 0x0000_0105u32);
        if tables.nx() {
            let (lo, hi): (u32, u32);
            core::arch::asm!("rdmsr", in("ecx") 0xc000_0080u32, out("eax") lo, out("edx") hi);
            core::arch::asm!("wrmsr", in("ecx") 0xc000_0080u32, in("eax") lo | (1 << 11), in("edx") hi);
        }
        // Write protection in the kernel too (CR0.WP).
        let mut cr0: u64;
        core::arch::asm!("mov {}, cr0", out(reg) cr0);
        cr0 |= 1 << 16;
        core::arch::asm!("mov cr0, {}", in(reg) cr0);
        theos_enter(tables.root, stack_top, entry, gdtr)
    }
}

// ---- from 32-bit code (32-bit UEFI, and the old BIOS's loader) --------------------------------

// Paging off, then on in long mode with Theos's tables: PAE, CR3, EFER.LME, CR0.PG (and WP);
// a GDT of its own here (mapped one to one with this code, as the far jump into 64-bit code
// reads it); in 64-bit mode the protocol's GDT (at its HHDM address), the stack, and the
// kernel. Arguments (cdecl): CR3, then the entry, the stack and the GDT descriptor's HHDM
// address as low and high halves. The 64-bit values travel in register pairs (ECX:EBX the
// entry, EDI:ESI the stack, EDX:EBP the descriptor): in 64-bit mode they're put together.
#[cfg(target_arch = "x86")]
core::arch::global_asm!(
    // (Both spellings: 32-bit Windows-style objects, as UEFI's, put "_" before C names.)
    ".global theos_enter32",
    ".global _theos_enter32",
    "theos_enter32:",
    "_theos_enter32:",
    "cli",
    "mov eax, cr0",
    "and eax, 0x7fffffff",
    "mov cr0, eax",
    "mov eax, cr4",
    "or eax, 0x20",
    "mov cr4, eax",
    "mov eax, [esp + 4]",
    "mov cr3, eax",
    "mov ecx, 0xC0000080",
    "rdmsr",
    "or eax, 0x100",
    "wrmsr",
    "mov ecx, [esp + 8]",
    "mov ebx, [esp + 12]",
    "mov edi, [esp + 16]",
    "mov esi, [esp + 20]",
    "mov edx, [esp + 24]",
    "mov ebp, [esp + 28]",
    "lgdt [theos_gdtr32]",
    "mov eax, cr0",
    "or eax, 0x80010001",
    "mov cr0, eax",
    // jmp far 0x28:theos_long64
    ".byte 0xea",
    ".long theos_long64",
    ".word 0x28",
    ".code64",
    "theos_long64:",
    "mov ax, 0x30",
    "mov ds, ax",
    "mov es, ax",
    "mov ss, ax",
    "mov fs, ax",
    "mov gs, ax",
    "mov ecx, ecx",
    "shl rbx, 32",
    "or rbx, rcx",
    "mov edi, edi",
    "shl rsi, 32",
    "or rsi, rdi",
    "mov edx, edx",
    "shl rbp, 32",
    "or rbp, rdx",
    "lgdt [rbp]",
    "mov rsp, rsi",
    "xor eax, eax",
    "xor ecx, ecx",
    "xor edx, edx",
    "xor esi, esi",
    "xor edi, edi",
    "xor ebp, ebp",
    "xor r8d, r8d",
    "xor r9d, r9d",
    "xor r10d, r10d",
    "xor r11d, r11d",
    "xor r12d, r12d",
    "xor r13d, r13d",
    "xor r14d, r14d",
    "xor r15d, r15d",
    "push 0",
    "jmp rbx",
    ".code32",
    ".p2align 3",
    "theos_gdt32:",
    ".quad 0, 0x00009a000000ffff, 0x000092000000ffff, 0x00cf9a000000ffff, 0x00cf92000000ffff, 0x00af9b000000ffff, 0x00cf93000000ffff",
    "theos_gdtr32:",
    ".word 55",
    ".long theos_gdt32",
    ".global theos_enter32_end",
    ".global _theos_enter32_end",
    "theos_enter32_end:",
    "_theos_enter32_end:",
);

#[cfg(target_arch = "x86")]
extern "C" {
    fn theos_enter32(cr3: u32, entry_lo: u32, entry_hi: u32, stack_lo: u32, stack_hi: u32, gdtr_lo: u32, gdtr_hi: u32) -> !;
    static theos_enter32_end: u8;
}

#[cfg(target_arch = "x86")]
pub fn enter_code() -> (u64, u64) {
    (theos_enter32 as *const () as usize as u64, unsafe { &theos_enter32_end as *const u8 as usize as u64 })
}

#[cfg(target_arch = "x86")]
pub fn enter(tables: &Tables, stack_top: u64, entry: u64, gdtr: u64) -> ! {
    unsafe {
        core::arch::asm!("wrmsr", in("ecx") 0x277u32, in("eax") 0x0007_0406u32, in("edx") 0x0000_0105u32);
        if tables.nx() {
            let (lo, hi): (u32, u32);
            core::arch::asm!("rdmsr", in("ecx") 0xc000_0080u32, out("eax") lo, out("edx") hi);
            core::arch::asm!("wrmsr", in("ecx") 0xc000_0080u32, in("eax") lo | (1 << 11), in("edx") hi);
        }
        let g = HHDM + gdtr;
        theos_enter32(tables.root as u32, entry as u32, (entry >> 32) as u32, stack_top as u32, (stack_top >> 32) as u32, g as u32, (g >> 32) as u32)
    }
}
