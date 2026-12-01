//! Mapping device registers (MMIO) and video memory on a PC: 4 KiB pages added to the page
//! tables Limine set up, uncached (or write-combined, through the PAT).

use core::alloc::Layout;

use alloc::alloc::alloc_zeroed;
use spin::Mutex;
use x86_64::registers::control::Cr3;
use x86_64::structures::paging::{FrameAllocator, Mapper, OffsetPageTable, Page, PageTable, PageTableFlags, PhysFrame, Size4KiB};
use x86_64::{PhysAddr, VirtAddr};

use crate::memory::{hhdm, phys_of};


/// Device registers are mapped into their own virtual window, uncached.
const MMIO_BASE: u64 = 0xFFFF_C000_0000_0000;
static MMIO_NEXT: Mutex<u64> = Mutex::new(MMIO_BASE);

struct HeapFrames;

unsafe impl FrameAllocator<Size4KiB> for HeapFrames {
    fn allocate_frame(&mut self) -> Option<PhysFrame<Size4KiB>> {
        // Page-table pages come from the heap; they're never freed.
        let p = unsafe { alloc_zeroed(Layout::from_size_align(4096, 4096).ok()?) };
        if p.is_null() {
            return None;
        }
        Some(PhysFrame::containing_address(PhysAddr::new(phys_of(p))))
    }
}

/// How memory at a virtual address is cached, by its page-table entry and the processor's
/// PAT: "WB", "WC", "UC"... (None if it isn't mapped).
pub fn caching_of(virt: u64) -> Option<&'static str> {
    let hhdm = hhdm();
    let (l4_frame, _) = Cr3::read();
    let mut table = l4_frame.start_address().as_u64();
    for level in (1..=4).rev() {
        let idx = (virt >> (12 + 9 * (level - 1))) & 511;
        let e = unsafe { *((table + hhdm + idx * 8) as *const u64) };
        if e & 1 == 0 {
            return None;
        }
        let huge = level > 1 && e & (1 << 7) != 0;
        if level == 1 || huge {
            // PAT index from PWT (bit 3), PCD (bit 4) and PAT (bit 7 in 4 KiB entries, 12 in big ones).
            let pat_bit = if huge { e >> 12 & 1 } else { e >> 7 & 1 };
            let i = (pat_bit << 2 | (e >> 4 & 1) << 1 | (e >> 3 & 1)) as u32;
            let pat = unsafe { x86_64::registers::model_specific::Msr::new(0x277).read() };
            return Some(match (pat >> (i * 8)) & 7 {
                0 => "UC",
                1 => "WC",
                4 => "WT",
                5 => "WP",
                6 => "WB",
                7 => "UC-",
                _ => "?",
            });
        }
        table = e & 0x000F_FFFF_FFFF_F000;
    }
    None
}

/// Map a graphics card's video memory (cached, for fast drawing; used for virtual machines'
/// cards, which don't need write-combining). Returns the virtual address.
pub fn map_framebuffer(phys: u64, size: u64) -> u64 {
    map_with(phys, size, PageTableFlags::PRESENT | PageTableFlags::WRITABLE)
}

/// Map video memory write-combined (writes go out in bursts), using the PAT entry the boot
/// loader set up for write-combining (index 5: PWT and the PAT bit); uncached if there isn't
/// one. Returns the virtual address.
pub fn map_wc(phys: u64, size: u64) -> u64 {
    let pat = unsafe { x86_64::registers::model_specific::Msr::new(0x277).read() };
    if (pat >> 40) & 7 != 1 {
        return map_mmio(phys, size);
    }
    let virt = map_with(phys, size, PageTableFlags::PRESENT | PageTableFlags::WRITABLE | PageTableFlags::WRITE_THROUGH);
    // The PAT bit of a 4 KiB entry is bit 7, which the mapper won't set itself.
    let hhdm = hhdm();
    let (l4_frame, _) = Cr3::read();
    let l4 = unsafe { &mut *((l4_frame.start_address().as_u64() + hhdm) as *mut PageTable) };
    let mut mapper = unsafe { OffsetPageTable::new(l4, VirtAddr::new(hhdm)) };
    let first = virt & !0xFFF;
    let pages = ((virt + size + 0xFFF) & !0xFFF) / 4096 - first / 4096;
    for i in 0..pages {
        let page = Page::<Size4KiB>::containing_address(VirtAddr::new(first + i * 4096));
        let flags = PageTableFlags::PRESENT | PageTableFlags::WRITABLE | PageTableFlags::WRITE_THROUGH | PageTableFlags::HUGE_PAGE;
        if let Ok(f) = unsafe { mapper.update_flags(page, flags) } {
            f.flush();
        }
    }
    virt
}

/// Map `size` bytes of device registers at physical address `phys`. Returns the virtual address.
pub fn map_mmio(phys: u64, size: u64) -> u64 {
    map_with(phys, size, PageTableFlags::PRESENT | PageTableFlags::WRITABLE | PageTableFlags::NO_CACHE | PageTableFlags::WRITE_THROUGH)
}

fn map_with(phys: u64, size: u64, flags: PageTableFlags) -> u64 {
    let hhdm = hhdm();
    let first = phys & !0xFFF;
    let pages = ((phys + size + 0xFFF) & !0xFFF) / 4096 - first / 4096;
    let mut next = MMIO_NEXT.lock();
    let virt_base = *next;
    *next += (pages + 1) * 4096; // leave a guard page

    let (l4_frame, _) = Cr3::read();
    let l4 = unsafe { &mut *((l4_frame.start_address().as_u64() + hhdm) as *mut PageTable) };
    let mut mapper = unsafe { OffsetPageTable::new(l4, VirtAddr::new(hhdm)) };
    for i in 0..pages {
        let page = Page::<Size4KiB>::containing_address(VirtAddr::new(virt_base + i * 4096));
        let frame = PhysFrame::containing_address(PhysAddr::new(first + i * 4096));
        unsafe {
            mapper.map_to(page, frame, flags, &mut HeapFrames).expect("map_mmio failed").flush();
        }
    }
    virt_base + (phys - first)
}
