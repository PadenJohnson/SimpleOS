//! The heap's big blocks: a two-level segregated fit allocator (TLSF: Masmano, Ripoll, Crespo
//! and Real, 2004). Free blocks are kept in lists by size: first by the power of two (the
//! first level), then each power of two split into 32 steps (the second level), with a bit
//! for each list that has anything in it. Finding a block that fits is two "find the first
//! set bit" instructions; freeing one joins it with free neighbours straight away. Both take
//! the same few steps however many blocks there are (the list it replaced walked them all),
//! and no block is ever more than about 3% bigger than asked (so little goes to waste).
//!
//! Each block starts with a 16-byte header: the block before it in memory, and its own size
//! with two flags (free; the one before free). A free block also holds the next and previous
//! free blocks of its list. What a caller gets is lined up to 16 bytes (or more, if asked).
//!
//! Free of the kernel (only `core`), so `tools/heaptest` can try it on the computer you work
//! on, hard, before the kernel trusts it with everything.

use core::ptr::null_mut;

const ALIGN: usize = 16;
const HEADER: usize = 16;
/// The smallest block's room (enough for the two free-list links).
const MIN_ROOM: usize = 16;
const SL_LOG: usize = 5;
const SL: usize = 1 << SL_LOG;
/// Sizes under this (512 bytes) go in the first row, 16 bytes a step.
const FL_SHIFT: usize = SL_LOG + 4;
/// Up to 2^47 bytes.
const FL: usize = 48 - FL_SHIFT;

const FREE: usize = 1;
const PREV_FREE: usize = 2;
const FLAGS: usize = 3;

#[repr(C)]
struct Block {
    /// The block just before this one in memory (null for the first).
    prev_phys: *mut Block,
    /// Room after the header (a multiple of 16), and the flags.
    size: usize,
    /// Only while free: the neighbours in its list.
    next_free: *mut Block,
    prev_free: *mut Block,
}

impl Block {
    #[inline]
    fn room(&self) -> usize {
        self.size & !FLAGS
    }
    #[inline]
    fn is_free(&self) -> bool {
        self.size & FREE != 0
    }
    #[inline]
    fn prev_is_free(&self) -> bool {
        self.size & PREV_FREE != 0
    }
    #[inline]
    unsafe fn next_phys(b: *mut Block) -> *mut Block {
        unsafe { (b as *mut u8).add(HEADER + (*b).room()) as *mut Block }
    }
    #[inline]
    fn payload(b: *mut Block) -> *mut u8 {
        unsafe { (b as *mut u8).add(HEADER) }
    }
    #[inline]
    fn of_payload(p: *mut u8) -> *mut Block {
        unsafe { p.sub(HEADER) as *mut Block }
    }
}

pub struct Tlsf {
    fl_bits: u64,
    sl_bits: [u32; FL],
    heads: [[*mut Block; SL]; FL],
    /// Bytes in free blocks' room, and the region managed.
    free: usize,
    size: usize,
}

// SAFETY: the blocks live in memory the Tlsf alone hands out; whoever holds it (behind a
// lock) is the only one touching them.
unsafe impl Send for Tlsf {}

#[inline]
fn fls(x: usize) -> usize {
    usize::BITS as usize - 1 - x.leading_zeros() as usize
}

/// The list a free block of this room belongs in.
#[inline]
fn list_of(room: usize) -> (usize, usize) {
    if room < 1 << FL_SHIFT {
        (0, room / (ALIGN))
    } else {
        let f = fls(room);
        let s = (room >> (f - SL_LOG)) ^ SL;
        (f - FL_SHIFT + 1, s)
    }
}

/// The first list whose every block is at least this big (rounded up a step).
#[inline]
fn list_for(room: usize) -> (usize, usize) {
    if room >= 1 << FL_SHIFT {
        let step = (1usize << (fls(room) - SL_LOG)) - 1;
        list_of(room + step)
    } else {
        list_of(room)
    }
}

#[inline]
fn round_up(x: usize, a: usize) -> usize {
    (x + a - 1) & !(a - 1)
}

impl Tlsf {
    pub const fn new() -> Tlsf {
        Tlsf { fl_bits: 0, sl_bits: [0; FL], heads: [[null_mut(); SL]; FL], free: 0, size: 0 }
    }

    /// Hand it the region `base .. base + size` (lined up inside to 16 bytes). Can be given
    /// more than one region.
    ///
    /// # Safety
    /// The region must be memory no one else uses, for as long as the Tlsf lives.
    pub unsafe fn add_region(&mut self, base: *mut u8, size: usize) {
        let start = round_up(base as usize, ALIGN);
        let end = (base as usize + size) & !(ALIGN - 1);
        if end <= start + 2 * HEADER + MIN_ROOM {
            return;
        }
        // One free block over it all, and a header-only block at the end that's never free
        // (so nothing joins past it).
        let b = start as *mut Block;
        let room = end - start - 2 * HEADER;
        unsafe {
            (*b).prev_phys = null_mut();
            (*b).size = room | FREE;
            let last = Block::next_phys(b);
            (*last).prev_phys = b;
            (*last).size = PREV_FREE;
            self.insert(b);
        }
        self.size += end - start;
    }

    /// Every free block's room that holds nothing: (address, bytes). (Its first 16 bytes are
    /// the free list's links, which are left out; the block's header is before it.) For
    /// hibernation, which doesn't save what's in memory nobody is using.
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (hibernation: PCs only so far)
    pub fn for_each_free(&self, mut f: impl FnMut(usize, usize)) {
        for row in self.heads.iter() {
            for &head in row.iter() {
                let mut b = head;
                while !b.is_null() {
                    // SAFETY: the lists hold this Tlsf's own free blocks.
                    unsafe {
                        let room = (*b).room();
                        if room > 16 {
                            f(Block::payload(b) as usize + 16, room - 16);
                        }
                        b = (*b).next_free;
                    }
                }
            }
        }
    }

    /// Room in free blocks (bytes) and the size of everything handed over.
    #[allow(dead_code)] // (for tools/heaptest)
    pub fn free_bytes(&self) -> usize {
        self.free
    }

    #[allow(dead_code)] // (for tools/heaptest)
    pub fn size(&self) -> usize {
        self.size
    }

    unsafe fn insert(&mut self, b: *mut Block) {
        let (f, s) = list_of(unsafe { (*b).room() });
        unsafe {
            let head = self.heads[f][s];
            (*b).next_free = head;
            (*b).prev_free = null_mut();
            if !head.is_null() {
                (*head).prev_free = b;
            }
        }
        self.heads[f][s] = b;
        self.fl_bits |= 1 << f;
        self.sl_bits[f] |= 1 << s;
        self.free += unsafe { (*b).room() };
    }

    unsafe fn remove(&mut self, b: *mut Block) {
        let (f, s) = list_of(unsafe { (*b).room() });
        unsafe {
            let (n, p) = ((*b).next_free, (*b).prev_free);
            if !n.is_null() {
                (*n).prev_free = p;
            }
            if !p.is_null() {
                (*p).next_free = n;
            } else {
                self.heads[f][s] = n;
                if n.is_null() {
                    self.sl_bits[f] &= !(1 << s);
                    if self.sl_bits[f] == 0 {
                        self.fl_bits &= !(1 << f);
                    }
                }
            }
        }
        self.free -= unsafe { (*b).room() };
    }

    /// A free block with at least `room`, taken out of its list.
    unsafe fn take_fitting(&mut self, room: usize) -> *mut Block {
        let (mut f, s) = list_for(room);
        if f >= FL {
            return null_mut();
        }
        let mut sl_map = self.sl_bits[f] & (!0u32).checked_shl(s as u32).unwrap_or(0);
        if sl_map == 0 {
            let fl_map = self.fl_bits & (!0u64).checked_shl(f as u32 + 1).unwrap_or(0);
            if fl_map == 0 {
                return null_mut();
            }
            f = fl_map.trailing_zeros() as usize;
            sl_map = self.sl_bits[f];
        }
        let s = sl_map.trailing_zeros() as usize;
        let b = self.heads[f][s];
        unsafe { self.remove(b) };
        b
    }

    /// Mark the free block `b` (out of its list) as used with `room`, giving back what's
    /// left over beyond it as a free block of its own.
    unsafe fn use_block(&mut self, b: *mut Block, room: usize) {
        unsafe {
            let have = (*b).room();
            let next = Block::next_phys(b);
            if have >= room + HEADER + MIN_ROOM {
                let rest = (b as *mut u8).add(HEADER + room) as *mut Block;
                (*rest).prev_phys = b;
                (*rest).size = (have - room - HEADER) | FREE;
                (*next).prev_phys = rest;
                (*next).size |= PREV_FREE;
                (*b).size = room | ((*b).size & PREV_FREE);
                self.insert(rest);
            } else {
                (*b).size &= !FREE;
                (*next).size &= !PREV_FREE;
            }
        }
    }

    /// `size` bytes lined up to `align` (a power of two), or null if there's no room.
    pub fn alloc(&mut self, size: usize, align: usize) -> *mut u8 {
        let room = round_up(size.max(MIN_ROOM), ALIGN);
        if align <= ALIGN {
            let b = unsafe { self.take_fitting(room) };
            if b.is_null() {
                return b as *mut u8;
            }
            unsafe { self.use_block(b, room) };
            return Block::payload(b);
        }
        // Lined up further: a block with room for the gap too, the gap before the lined-up
        // place given back as a free block (at least a whole small block, or none).
        let b = unsafe { self.take_fitting(room + align + HEADER + MIN_ROOM) };
        if b.is_null() {
            return b as *mut u8;
        }
        let p = Block::payload(b) as usize;
        let mut aligned = round_up(p, align);
        if aligned != p && aligned - p < HEADER + MIN_ROOM {
            aligned += align;
        }
        let b = if aligned != p {
            unsafe {
                let gap = aligned - p;
                let nb = (aligned - HEADER) as *mut Block;
                let next = Block::next_phys(b);
                (*nb).prev_phys = b;
                (*nb).size = ((*b).room() - gap) | FREE;
                (*next).prev_phys = nb;
                (*b).size = (gap - HEADER) | FREE | ((*b).size & PREV_FREE);
                self.insert(b);
                (*nb).size |= PREV_FREE;
                nb
            }
        } else {
            b
        };
        unsafe { self.use_block(b, room) };
        Block::payload(b)
    }

    /// Give back what `alloc` handed out.
    ///
    /// # Safety
    /// `p` must be from this Tlsf's `alloc` (or `realloc`) and not given back already.
    pub unsafe fn dealloc(&mut self, p: *mut u8) {
        let mut b = Block::of_payload(p);
        unsafe {
            (*b).size |= FREE;
            // Joined with the block before, if free...
            if (*b).prev_is_free() {
                let prev = (*b).prev_phys;
                self.remove(prev);
                (*prev).size = ((*prev).room() + HEADER + (*b).room()) | FREE | ((*prev).size & PREV_FREE);
                b = prev;
                (*Block::next_phys(b)).prev_phys = b;
            }
            // ... and the one after.
            let next = Block::next_phys(b);
            if (*next).is_free() {
                self.remove(next);
                (*b).size = ((*b).room() + HEADER + (*next).room()) | FREE | ((*b).size & PREV_FREE);
                (*Block::next_phys(b)).prev_phys = b;
            }
            (*Block::next_phys(b)).size |= PREV_FREE;
            self.insert(b);
        }
    }

    /// Make what `p` holds `size` bytes: in place where it can (smaller, or the next block is
    /// free and big enough: a growing list needn't be copied), else moved (`copy` bytes of
    /// it). Null if there's no room (`p` then stays as it was).
    ///
    /// # Safety
    /// As `dealloc`; `align` as it was allocated.
    pub unsafe fn realloc(&mut self, p: *mut u8, copy: usize, size: usize, align: usize) -> *mut u8 {
        let b = Block::of_payload(p);
        let room = round_up(size.max(MIN_ROOM), ALIGN);
        unsafe {
            let have = (*b).room();
            if room <= have {
                // Smaller: what's left over beyond it given back (joined with a free block after).
                if have >= room + HEADER + MIN_ROOM {
                    let next = Block::next_phys(b);
                    let rest = (b as *mut u8).add(HEADER + room) as *mut Block;
                    (*rest).prev_phys = b;
                    (*rest).size = (have - room - HEADER) | FREE;
                    (*next).prev_phys = rest;
                    (*b).size = room | ((*b).size & PREV_FREE);
                    if (*next).is_free() {
                        self.remove(next);
                        (*rest).size = ((*rest).room() + HEADER + (*next).room()) | FREE;
                        (*Block::next_phys(rest)).prev_phys = rest;
                    }
                    (*Block::next_phys(rest)).size |= PREV_FREE;
                    self.insert(rest);
                }
                return p;
            }
            let next = Block::next_phys(b);
            if (*next).is_free() && have + HEADER + (*next).room() >= room {
                self.remove(next);
                (*b).size = (have + HEADER + (*next).room()) | ((*b).size & PREV_FREE) | FREE;
                (*Block::next_phys(b)).prev_phys = b;
                self.use_block(b, room);
                return p;
            }
        }
        let q = self.alloc(size, align);
        if !q.is_null() {
            unsafe {
                core::ptr::copy_nonoverlapping(p, q, copy.min(size));
                self.dealloc(p);
            }
        }
        q
    }

    /// Every block walked and checked (for tests): each one's neighbour links, no two free
    /// blocks side by side, the flags agreeing, and the free lists holding exactly the free
    /// blocks. Returns (blocks, free blocks) or what's wrong.
    ///
    /// # Safety
    /// `regions` must be the regions given to `add_region`, as given.
    #[allow(dead_code)] // (for tools/heaptest)
    pub unsafe fn check(&self, regions: &[(*mut u8, usize)]) -> Result<(usize, usize), &'static str> {
        let (mut blocks, mut frees, mut free_room) = (0usize, 0usize, 0usize);
        for &(base, size) in regions {
            let start = round_up(base as usize, ALIGN);
            let end = (base as usize + size) & !(ALIGN - 1);
            let mut b = start as *mut Block;
            let mut prev: *mut Block = null_mut();
            let mut prev_free = false;
            unsafe {
                loop {
                    if (b as usize) + HEADER > end {
                        return Err("a block runs past its region");
                    }
                    if (*b).prev_phys != prev && !(prev.is_null() && (*b).prev_phys.is_null()) {
                        return Err("a block's link to the one before is wrong");
                    }
                    if (*b).prev_is_free() != prev_free {
                        return Err("a block's flag for the one before is wrong");
                    }
                    if (*b).room() == 0 && !(*b).is_free() {
                        if (b as usize) + HEADER != end {
                            return Err("the end marker isn't at the end");
                        }
                        break;
                    }
                    if (*b).is_free() {
                        if prev_free {
                            return Err("two free blocks side by side");
                        }
                        frees += 1;
                        free_room += (*b).room();
                        // In the list its size says.
                        let (f, s) = list_of((*b).room());
                        let mut q = self.heads[f][s];
                        let mut found = false;
                        while !q.is_null() {
                            if q == b {
                                found = true;
                                break;
                            }
                            q = (*q).next_free;
                        }
                        if !found {
                            return Err("a free block isn't in its list");
                        }
                    }
                    blocks += 1;
                    prev_free = (*b).is_free();
                    prev = b;
                    b = Block::next_phys(b);
                }
            }
        }
        // Every list's blocks free, and the bits right.
        let mut listed = 0;
        for f in 0..FL {
            for s in 0..SL {
                let mut q = self.heads[f][s];
                if q.is_null() != (self.sl_bits[f] & (1 << s) == 0) {
                    return Err("a list's bit is wrong");
                }
                while !q.is_null() {
                    unsafe {
                        if !(*q).is_free() || list_of((*q).room()) != (f, s) {
                            return Err("a list holds a block that's used or the wrong size");
                        }
                        listed += 1;
                        q = (*q).next_free;
                    }
                }
            }
            if (self.sl_bits[f] != 0) != (self.fl_bits & (1 << f) != 0) {
                return Err("a row's bit is wrong");
            }
        }
        if listed != frees {
            return Err("the lists hold blocks that aren't there");
        }
        if free_room != self.free {
            return Err("the free count is wrong");
        }
        Ok((blocks, frees))
    }
}

impl Default for Tlsf {
    fn default() -> Self {
        Self::new()
    }
}
