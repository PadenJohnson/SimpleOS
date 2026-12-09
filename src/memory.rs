//! Memory: the kernel heap, DMA buffers, and mapping device registers (MMIO).
//!
//! The heap is the largest usable RAM region (on a PC with lots of memory, nearly all of it),
//! reached through Limine's higher-half direct map (HHDM: virtual = physical + offset).
//! Because of that, any heap pointer can be turned back into a physical address for devices
//! that do DMA.
//!
//! Small blocks (up to 4 KiB: most of what Rust code allocates) come from free lists, one per
//! size, carved out of 64 KiB pieces: taking or giving one back is a few instructions, each
//! size has its own lock (so cores rarely wait for each other), and they don't break up the
//! space big blocks need. Bigger blocks (pictures, sound, files) come from a two-level
//! segregated fit allocator over the rest (`tlsf.rs`: the same few steps however broken up
//! the heap is, where the first-fit list it replaced walked every gap; a growing buffer
//! grows in place when the space after it is free).

use core::alloc::{GlobalAlloc, Layout};
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

use alloc::alloc::{alloc_zeroed, dealloc};
use limine::memory_map::{Entry, EntryType};
use spin::Mutex;

use crate::tlsf::Tlsf;

#[global_allocator]
static ALLOCATOR: Heap = Heap::new();

/// The heap's sizes of small blocks (bytes). The powers of two among them also serve blocks
/// that need lining up to more than 16 bytes.
const CLASSES: [usize; 28] = [16, 32, 48, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 640, 768, 896, 1024, 1280, 1536, 1792, 2048, 2560, 3072, 3584, 4096];
const SMALL_MAX: usize = 4096;
/// Small blocks are carved out of pieces this big (and lined up to it).
const PIECE: usize = 64 * 1024;

/// Free small blocks of one size: a list threaded through the blocks themselves, and the
/// rest of the piece being carved up.
struct FreeList {
    head: usize,
    bump: usize,
    end: usize,
}

struct Heap {
    big: Mutex<Tlsf>,
    small: [Mutex<FreeList>; CLASSES.len()],
    /// Bytes handed out (small blocks count their whole size), for Settings > This PC.
    used: AtomicUsize,
    size: AtomicUsize,
}

impl Heap {
    const fn new() -> Heap {
        Heap {
            big: Mutex::new(Tlsf::new()),
            small: [const { Mutex::new(FreeList { head: 0, bump: 0, end: 0 }) }; CLASSES.len()],
            used: AtomicUsize::new(0),
            size: AtomicUsize::new(0),
        }
    }
}

/// Which small size serves `layout` (None: a big block).
fn class_of(layout: Layout) -> Option<usize> {
    let (size, align) = (layout.size().max(1), layout.align());
    let need = if align <= 16 { size } else { size.max(align).next_power_of_two() };
    if need > SMALL_MAX || align > SMALL_MAX {
        return None;
    }
    // Every size up to 128 is a multiple of 16; then four steps per doubling.
    let i = if need <= 128 {
        need.div_ceil(16) - 1
    } else {
        let p = usize::BITS - 1 - (need - 1).leading_zeros(); // 2^p < need <= 2^(p+1)
        let step = 1usize << (p - 2);
        let k = (need - (1 << p)).div_ceil(step); // 1..=4
        7 + (p as usize - 7) * 4 + k
    };
    debug_assert!(CLASSES[i] >= need && (i == 0 || CLASSES[i - 1] < need));
    Some(i)
}

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let Some(c) = class_of(layout) else {
            let p = self.big.lock().alloc(layout.size(), layout.align());
            if !p.is_null() {
                self.used.fetch_add(layout.size(), Relaxed);
            }
            return p;
        };
        let size = CLASSES[c];
        let mut fl = self.small[c].lock();
        if fl.head != 0 {
            let p = fl.head;
            fl.head = unsafe { *(p as *const usize) };
            self.used.fetch_add(size, Relaxed);
            return p as *mut u8;
        }
        if fl.bump + size > fl.end {
            let piece = self.big.lock().alloc(PIECE, PIECE);
            if piece.is_null() {
                return piece;
            }
            fl.bump = piece as usize;
            fl.end = piece as usize + PIECE;
        }
        let p = fl.bump;
        fl.bump += size;
        self.used.fetch_add(size, Relaxed);
        p as *mut u8
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        match class_of(layout) {
            None => {
                self.used.fetch_sub(layout.size(), Relaxed);
                unsafe { self.big.lock().dealloc(ptr) }
            }
            Some(c) => {
                let mut fl = self.small[c].lock();
                unsafe { *(ptr as *mut usize) = fl.head };
                fl.head = ptr as usize;
                self.used.fetch_sub(CLASSES[c], Relaxed);
            }
        }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // Still the same small size: nothing to move.
        let new = unsafe { Layout::from_size_align_unchecked(new_size, layout.align()) };
        match (class_of(layout), class_of(new)) {
            (Some(a), Some(b)) if a == b => return ptr,
            // Big to big: in place when it can (`Tlsf::realloc`).
            (None, None) => {
                let p = unsafe { self.big.lock().realloc(ptr, layout.size(), new_size, layout.align()) };
                if !p.is_null() {
                    self.used.fetch_add(new_size, Relaxed);
                    self.used.fetch_sub(layout.size(), Relaxed);
                }
                return p;
            }
            _ => {}
        }
        let p = unsafe { self.alloc(new) };
        if !p.is_null() {
            unsafe { core::ptr::copy_nonoverlapping(ptr, p, layout.size().min(new_size)) };
            unsafe { self.dealloc(ptr, layout) };
        }
        p
    }
}

/// Whether any of the heap's locks is held right now (by this core's interrupted work, or
/// another core's): `guard` doesn't abandon work that may be in the middle of the heap.
pub fn heap_locked() -> bool {
    ALLOCATOR.big.is_locked() || ALLOCATOR.small.iter().any(|l| l.is_locked())
}

/// The heap's size and how much of it is in use (bytes).
pub fn heap_use() -> (usize, usize) {
    (ALLOCATOR.size.load(Relaxed), ALLOCATOR.used.load(Relaxed))
}

static HHDM: AtomicU64 = AtomicU64::new(0);

/// Where the heap and the pool below 4 GiB are in physical memory: (base, bytes); (0, 0): none.
static POOLS: Mutex<[(u64, u64); 2]> = Mutex::new([(0, 0); 2]);

/// The memory the two allocators hand out: (physical base, bytes) each.
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (hibernation: PCs only so far)
pub fn pools() -> [(u64, u64); 2] {
    *POOLS.lock()
}

/// Every stretch of the pools that holds nothing (free blocks' insides): (address as the
/// kernel sees it, bytes). Hibernation leaves these out. Nothing may be allocating meanwhile.
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (hibernation: PCs only so far)
pub fn free_spans(mut f: impl FnMut(usize, usize)) {
    ALLOCATOR.big.lock().for_each_free(&mut f);
    LOW.lock().for_each_free(&mut f);
}

/// Older devices can only reach the first 4 GiB (32-bit addresses: the IDE disk controller's
/// bus master). On a PC with lots of memory the heap lies above that, so a little of the
/// memory below is kept aside for their buffers.
static LOW: Mutex<Tlsf> = Mutex::new(Tlsf::new());
/// Whether the whole heap is below 4 GiB anyway (then `LOW` isn't needed).
static HEAP_LOW: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
const LOW_POOL: u64 = 4 << 20;
const FOUR_GIB: u64 = 1 << 32;

/// Returns (heap size in bytes, total usable RAM in bytes).
pub fn init(entries: &[&Entry], hhdm_offset: u64) -> (usize, u64) {
    HHDM.store(hhdm_offset, Relaxed);
    let usable = entries.iter().filter(|e| e.entry_type == EntryType::USABLE);
    let total: u64 = usable.clone().map(|e| e.length).sum();
    let best = usable.clone().max_by_key(|e| e.length).expect("no usable memory");
    let size = best.length as usize;
    unsafe {
        ALLOCATOR.big.lock().add_region((best.base + hhdm_offset) as *mut u8, size);
    }
    ALLOCATOR.size.store(size, Relaxed);
    POOLS.lock()[0] = (best.base, best.length);
    if best.base + best.length <= FOUR_GIB {
        HEAP_LOW.store(true, Relaxed);
    } else if let Some(low) = usable
        .filter(|e| e.base != best.base && e.base >= 0x10_0000 && e.base + e.length <= FOUR_GIB)
        .max_by_key(|e| e.length)
    {
        let take = low.length.min(LOW_POOL) as usize;
        unsafe { LOW.lock().add_region((low.base + hhdm_offset) as *mut u8, take) };
        POOLS.lock()[1] = (low.base, take as u64);
    }
    (size, total)
}

/// Where the higher-half direct map starts (virtual = physical + this).
pub fn hhdm() -> u64 {
    HHDM.load(Relaxed)
}

/// Physical address of a heap (or other HHDM) pointer.
pub fn phys_of<T>(p: *const T) -> u64 {
    p as u64 - HHDM.load(Relaxed)
}

/// Devices whose DMA doesn't see the processor's caches (the Raspberry Pi 4's USB): every DMA
/// buffer is then used through its own uncached view. (64-bit ARM only; PCs' devices always
/// see the caches.)
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
static DMA_UNCACHED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Use uncached views of DMA buffers from now on (before any device is set up).
#[cfg(target_arch = "aarch64")]
pub fn set_dma_uncached() {
    DMA_UNCACHED.store(true, Relaxed);
}

/// Whether DMA buffers are used uncached.
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn dma_uncached() -> bool {
    DMA_UNCACHED.load(Relaxed)
}

/// A zeroed, physically contiguous buffer that a device can read/write by DMA.
pub struct Dma {
    ptr: *mut u8,
    layout: Layout,
    /// The size asked for (the allocation can be a little bigger).
    len: usize,
    /// From the pool below 4 GiB (`LOW`) rather than the heap.
    low: bool,
    /// The uncached view the processor uses (0: none, `ptr` is used).
    view: u64,
}

unsafe impl Send for Dma {}

impl Dma {
    /// `align` must be a power of two. Buffers up to `align` bytes never cross an
    /// `align` boundary, which is what xHCI needs (rings: 64 KiB, contexts: page).
    pub fn new(size: usize, align: usize) -> Dma {
        let layout = Self::layout(size, align).unwrap();
        let ptr = unsafe { alloc_zeroed(layout) };
        assert!(!ptr.is_null(), "out of memory for DMA buffer");
        Dma { ptr, layout, len: size.max(1), low: false, view: 0 }.uncached()
    }

    /// The allocation: with devices that don't see the caches, whole cache lines (64 bytes), so
    /// no other data shares one with the buffer (writing that back from the cache would
    /// overwrite what the device put there).
    fn layout(size: usize, align: usize) -> Option<Layout> {
        let (size, align) = if DMA_UNCACHED.load(Relaxed) { ((size.max(1) + 63) & !63, align.max(64)) } else { (size.max(1), align) };
        Layout::from_size_align(size, align).ok()
    }

    /// With devices that don't see the caches: nothing of the buffer left in them, and an
    /// uncached view of it for the processor.
    #[cfg_attr(not(target_arch = "aarch64"), allow(unused_mut))]
    fn uncached(mut self) -> Dma {
        #[cfg(target_arch = "aarch64")]
        if DMA_UNCACHED.load(Relaxed) {
            crate::cpu::flush_range(self.ptr as u64, self.layout.size());
            self.view = crate::mmio::map_wc(self.phys(), self.layout.size() as u64);
        }
        self
    }
    /// A buffer a 32-bit device can reach (entirely below 4 GiB), if there's room.
    pub fn below_4g(size: usize, align: usize) -> Option<Dma> {
        let layout = Self::layout(size, align)?;
        if HEAP_LOW.load(Relaxed) {
            return Some(Dma::new(size, align));
        }
        let ptr = LOW.lock().alloc(layout.size(), layout.align());
        if ptr.is_null() {
            return None;
        }
        unsafe { core::ptr::write_bytes(ptr, 0, layout.size()) };
        let d = Dma { ptr, layout, len: size.max(1), low: true, view: 0 };
        (d.phys() + size as u64 <= FOUR_GIB).then_some(d.uncached())
    }
    pub fn phys(&self) -> u64 {
        phys_of(self.ptr)
    }
    /// Where the processor reads and writes the buffer.
    pub fn ptr<T>(&self) -> *mut T {
        if self.view != 0 { self.view as *mut T } else { self.ptr as *mut T }
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn bytes(&self) -> &[u8] {
        unsafe { core::slice::from_raw_parts(self.ptr::<u8>(), self.len) }
    }
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        unsafe { core::slice::from_raw_parts_mut(self.ptr::<u8>(), self.len) }
    }
}

impl Drop for Dma {
    fn drop(&mut self) {
        #[cfg(target_arch = "aarch64")]
        if self.view != 0 {
            crate::mmio::unmap(self.view, self.layout.size() as u64);
        }
        if self.low {
            if !self.ptr.is_null() {
                unsafe { LOW.lock().dealloc(self.ptr) };
            }
        } else {
            unsafe { dealloc(self.ptr, self.layout) };
        }
    }
}

// ---- MMIO mapping: in `mmio.rs` (one for PCs, one for ARM) ------------------------

pub use crate::mmio::{caching_of, map_framebuffer, map_mmio, map_wc};
