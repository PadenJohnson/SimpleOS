//! Mapping device registers (MMIO) and video memory on 64-bit ARM: 4 KiB pages added to the
//! page tables Limine set up for the kernel's half of the address space (TTBR1_EL1), with
//! one of the memory types Limine put in MAIR_EL1: device memory (no caching, no merging,
//! no reordering) for registers, normal non-cacheable for video memory written in bursts,
//! normal cached for video memory that's only memory (virtual machines).

use core::alloc::Layout;
use core::arch::asm;

use alloc::alloc::alloc_zeroed;
use spin::Mutex;

use crate::memory::{hhdm, phys_of};

/// Device registers are mapped into their own virtual window.
const MMIO_BASE: u64 = 0xFFFF_C000_0000_0000;
static MMIO_NEXT: Mutex<u64> = Mutex::new(MMIO_BASE);

const DEVICE_NGNRNE: u8 = 0x00;
const DEVICE_NGNRE: u8 = 0x04;
const NORMAL_NC: u8 = 0x44;
const NORMAL_WB: u8 = 0xFF;

fn mair() -> u64 {
    let v: u64;
    unsafe { asm!("mrs {}, mair_el1", out(reg) v, options(nomem, nostack, preserves_flags)) };
    v
}

/// On every core, first thing: Limine's memory types (MAIR) have no "normal, not cached" one,
/// which uncached views need (video memory, DMA buffers on the Raspberry Pi 4); it goes in the
/// last slot (Limine leaves the slots after its two as device memory, and uses none of them).
pub fn setup_core() {
    let m = mair();
    if (0..8).any(|i| (m >> (i * 8)) as u8 == NORMAL_NC) || (m >> 56) as u8 != 0 {
        return;
    }
    let new = m | (NORMAL_NC as u64) << 56;
    unsafe { asm!("msr mair_el1, {}", "isb", in(reg) new, options(nostack, preserves_flags)) };
}

/// The MAIR index holding one of these memory types (the first found), if any.
fn attr_index(want: &[u8]) -> Option<u64> {
    let m = mair();
    for &w in want {
        if let Some(i) = (0..8).find(|&i| (m >> (i * 8)) as u8 == w) {
            return Some(i);
        }
    }
    None
}

fn ttbr1_root() -> u64 {
    let v: u64;
    unsafe { asm!("mrs {}, ttbr1_el1", out(reg) v, options(nomem, nostack, preserves_flags)) };
    v & 0x0000_FFFF_FFFF_F000
}

/// How many levels of tables the kernel's half has (4 KiB pages: 3 for 39-bit, 4 for 48-bit).
fn levels() -> u32 {
    let tcr: u64;
    unsafe { asm!("mrs {}, tcr_el1", out(reg) tcr, options(nomem, nostack, preserves_flags)) };
    let t1sz = ((tcr >> 16) & 63) as u32;
    let bits = 64 - t1sz;
    if bits > 48 {
        5
    } else if bits > 39 {
        4
    } else {
        3
    }
}

fn new_table() -> u64 {
    // Page-table pages come from the heap; they're never freed.
    let p = unsafe { alloc_zeroed(Layout::from_size_align(4096, 4096).unwrap()) };
    assert!(!p.is_null(), "out of memory for a page table");
    phys_of(p)
}

/// Map one 4 KiB page `virt` -> `phys` with the given leaf attributes.
fn map_page(virt: u64, phys: u64, attrs: u64) {
    let h = hhdm();
    let n = levels();
    let mut table = ttbr1_root();
    for level in (1..n).rev() {
        let idx = (virt >> (12 + 9 * level)) & 511;
        let e = unsafe { &mut *((table + h + idx * 8) as *mut u64) };
        if *e & 3 != 3 {
            // A block mapping here would need splitting; the MMIO window never has one.
            *e = new_table() | 3;
        }
        table = *e & 0x0000_FFFF_FFFF_F000;
    }
    let idx = (virt >> 12) & 511;
    let e = (table + h + idx * 8) as *mut u64;
    unsafe {
        core::ptr::write_volatile(e, (phys & 0x0000_FFFF_FFFF_F000) | attrs | 3);
        asm!("dsb ishst", "tlbi vaae1is, {0}", "dsb ish", "isb", in(reg) (virt >> 12) & 0xFFF_FFFF_FFFF, options(nostack, preserves_flags));
    }
}

/// Take away the pages of a mapping made here (an uncached view of a DMA buffer that's freed).
/// The virtual addresses aren't used again.
pub fn unmap(virt: u64, size: u64) {
    let h = hhdm();
    let n = levels();
    let first = virt & !0xFFF;
    let mut v = first;
    while v < virt + size {
        let mut table = ttbr1_root();
        let mut present = true;
        for level in (1..n).rev() {
            let e = unsafe { *((table + h + ((v >> (12 + 9 * level)) & 511) * 8) as *const u64) };
            if e & 3 != 3 {
                present = false;
                break;
            }
            table = e & 0x0000_FFFF_FFFF_F000;
        }
        if present {
            unsafe {
                core::ptr::write_volatile((table + h + ((v >> 12) & 511) * 8) as *mut u64, 0);
                asm!("dsb ishst", "tlbi vaae1is, {0}", "dsb ish", "isb", in(reg) (v >> 12) & 0xFFF_FFFF_FFFF, options(nostack, preserves_flags));
            }
        }
        v += 4096;
    }
}

/// Leaf attributes: memory type index, access flag, kernel read/write, never executed; inner
/// shareable for normal memory.
fn leaf(index: u64, normal: bool) -> u64 {
    let af = 1 << 10;
    let sh = if normal { 3 << 8 } else { 0 };
    let xn = (1 << 53) | (1 << 54);
    (index << 2) | af | sh | xn
}

fn map_with(phys: u64, size: u64, attrs: u64) -> u64 {
    let first = phys & !0xFFF;
    let pages = ((phys + size + 0xFFF) & !0xFFF) / 4096 - first / 4096;
    let mut next = MMIO_NEXT.lock();
    let virt_base = *next;
    *next += (pages + 1) * 4096; // leave a guard page
    for i in 0..pages {
        map_page(virt_base + i * 4096, first + i * 4096, attrs);
    }
    virt_base + (phys - first)
}

/// Map `size` bytes of device registers at physical address `phys`. Returns the virtual
/// address.
pub fn map_mmio(phys: u64, size: u64) -> u64 {
    let i = attr_index(&[DEVICE_NGNRE, DEVICE_NGNRNE]).unwrap_or(0);
    map_with(phys, size, leaf(i, false))
}

/// Video memory written in bursts (normal, not cached); device memory if Limine set up no
/// such type.
pub fn map_wc(phys: u64, size: u64) -> u64 {
    match attr_index(&[NORMAL_NC]) {
        Some(i) => map_with(phys, size, leaf(i, true)),
        None => map_mmio(phys, size),
    }
}

/// Video memory that's only memory (virtual machines' cards): cached.
pub fn map_framebuffer(phys: u64, size: u64) -> u64 {
    match attr_index(&[NORMAL_WB]) {
        Some(i) => map_with(phys, size, leaf(i, true)),
        None => map_wc(phys, size),
    }
}

/// How memory at a virtual address is cached, by its page-table entry and MAIR: "WB", "NC"
/// (normal, not cached), "Device"... (None if it isn't mapped).
pub fn caching_of(virt: u64) -> Option<&'static str> {
    if virt >> 63 == 0 {
        return None;
    }
    let h = hhdm();
    let n = levels();
    let mut table = ttbr1_root();
    for level in (0..n).rev() {
        let idx = (virt >> (12 + 9 * level)) & 511;
        let e = unsafe { *((table + h + idx * 8) as *const u64) };
        if e & 1 == 0 {
            return None;
        }
        let block = level > 0 && e & 2 == 0;
        if level == 0 || block {
            let attr = (mair() >> (((e >> 2) & 7) * 8)) as u8;
            return Some(match attr {
                NORMAL_WB => "WB",
                NORMAL_NC => "NC",
                DEVICE_NGNRNE | DEVICE_NGNRE => "Device",
                _ => "other",
            });
        }
        table = e & 0x0000_FFFF_FFFF_F000;
    }
    None
}
