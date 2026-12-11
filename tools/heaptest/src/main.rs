//! heaptest: Theos's allocator for big blocks (`src/tlsf.rs`) tried hard on the computer you
//! work on. Millions of random allocations, frees and resizes of every size from 16 bytes to
//! 8 MB, lined up from 16 bytes to 64 KiB; every block filled with its own pattern and checked
//! when freed or moved; the whole heap walked and checked every few thousand steps (each
//! block's links and flags, no two free blocks side by side, the free lists exactly the free
//! blocks); nothing overlapping; at the end everything given back makes one block again. Then
//! the same work timed on it and on the list allocator it replaced, on a heap left in pieces.

#[path = "../../../src/tlsf.rs"]
mod tlsf;

use std::alloc::{alloc, Layout};
use std::time::Instant;
use tlsf::Tlsf;

static mut BAD: u32 = 0;
fn check(name: &str, ok: bool, detail: impl std::fmt::Debug) {
    if ok {
        println!("ok    {}", name);
    } else {
        println!("FAIL  {}: {:?}", name, detail);
        unsafe { BAD += 1 };
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

/// A size as programs ask: mostly small, some middling, a few big.
fn size_of(r: &mut Rng) -> usize {
    match r.below(100) {
        0..=69 => 1 + r.below(4096) as usize,
        70..=94 => 4096 + r.below(256 << 10) as usize,
        _ => (256 << 10) + r.below(8 << 20) as usize,
    }
}

fn align_of(r: &mut Rng) -> usize {
    match r.below(100) {
        0..=84 => 16,
        85..=91 => 64,
        92..=97 => 4096,
        _ => 65536,
    }
}

#[derive(Clone, Copy)]
struct Live {
    p: *mut u8,
    size: usize,
    align: usize,
    seed: u8,
}

fn fill(l: &Live) {
    // The first and last 256 bytes, and every 4 KiB between (writing all of an 8 MB block
    // every time would take the test all day).
    let s = unsafe { std::slice::from_raw_parts_mut(l.p, l.size) };
    let mark = |i: usize| (i as u8).wrapping_mul(31).wrapping_add(l.seed);
    for i in (0..l.size.min(256)).chain(l.size.saturating_sub(256)..l.size).chain((0..l.size).step_by(4096)) {
        s[i] = mark(i);
    }
}

/// Whether the bytes `fill` wrote for a block of `size` (those below `upto`) are still there
/// at `p`.
fn intact(p: *mut u8, size: usize, seed: u8, upto: usize) -> bool {
    let s = unsafe { std::slice::from_raw_parts(p, upto) };
    let mark = |i: usize| (i as u8).wrapping_mul(31).wrapping_add(seed);
    (0..size.min(256)).chain(size.saturating_sub(256)..size).chain((0..size).step_by(4096)).filter(|&i| i < upto).all(|i| s[i] == mark(i))
}

fn main() {
    let region_size = 256usize << 20;
    let base = unsafe { alloc(Layout::from_size_align(region_size, 4096).unwrap()) };
    let mut t = Tlsf::new();
    unsafe { t.add_region(base, region_size) };
    let regions = [(base, region_size)];
    let whole = t.free_bytes();
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    let mut live: Vec<Live> = Vec::new();
    let (mut ok_patterns, mut ok_align, mut ok_overlap, mut ok_heap) = (true, true, true, true);
    let mut first_heap_error = None;
    let (mut allocs, mut frees, mut grows, mut failed, mut in_place) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let steps = 1_500_000;
    for step in 0..steps {
        let op = r.below(100);
        if op < 55 || live.is_empty() {
            let (size, align) = (size_of(&mut r), align_of(&mut r));
            let p = t.alloc(size, align);
            if p.is_null() {
                failed += 1;
                continue;
            }
            let l = Live { p, size, align, seed: r.next() as u8 };
            ok_align &= p as usize % align == 0 && p as usize >= base as usize && p as usize + size <= base as usize + region_size;
            fill(&l);
            live.push(l);
            allocs += 1;
        } else if op < 92 {
            let i = r.below(live.len() as u64) as usize;
            let l = live.swap_remove(i);
            ok_patterns &= intact(l.p, l.size, l.seed, l.size);
            unsafe { t.dealloc(l.p) };
            frees += 1;
        } else {
            let i = r.below(live.len() as u64) as usize;
            let l = live[i];
            let new = if r.below(2) == 0 { l.size + 1 + r.below(64 << 10) as usize } else { (l.size / 2).max(1) };
            let q = unsafe { t.realloc(l.p, l.size, new, l.align) };
            if q.is_null() {
                failed += 1;
                continue;
            }
            if q == l.p {
                in_place += 1;
            }
            let moved = Live { p: q, size: new, align: l.align, seed: l.seed };
            ok_patterns &= intact(q, l.size, l.seed, l.size.min(new));
            ok_align &= q as usize % l.align == 0;
            let fresh = Live { seed: r.next() as u8, ..moved };
            fill(&fresh);
            live[i] = fresh;
            grows += 1;
        }
        if step % 25_000 == 0 {
            match unsafe { t.check(&regions) } {
                Ok(_) => {}
                Err(e) => {
                    ok_heap = false;
                    first_heap_error.get_or_insert((step, e));
                }
            }
            let mut v: Vec<(usize, usize)> = live.iter().map(|l| (l.p as usize, l.p as usize + l.size)).collect();
            v.sort();
            ok_overlap &= v.windows(2).all(|w| w[0].1 <= w[1].0);
        }
    }
    println!("      {} steps: {} allocations, {} frees, {} resizes ({} in place), {} refused for want of room; {} blocks live, {:.0} MB of 256 free", steps, allocs, frees, grows, in_place, failed, live.len(), t.free_bytes() as f64 / 1048576.0);
    check("tlsf: every block lined up as asked and inside the heap", ok_align, 0);
    check("tlsf: every block's contents intact when freed or moved (nothing written over it)", ok_patterns, 0);
    check("tlsf: no two blocks overlapping", ok_overlap, 0);
    check("tlsf: the heap walked every 25,000 steps: links, flags, free lists all right", ok_heap, first_heap_error);
    for l in live.drain(..) {
        unsafe { t.dealloc(l.p) };
    }
    let end = unsafe { t.check(&regions) };
    check("tlsf: everything given back makes one free block again, all of the heap", end == Ok((1, 1)) && t.free_bytes() == whole, (end, t.free_bytes(), whole));

    // Timed: the same steps on a heap left in pieces (thousands of small blocks between the
    // free spaces), on TLSF and on the list allocator.
    let ops: Vec<(u8, usize, usize, u64)> = {
        let mut r = Rng(42);
        (0..60_000).map(|_| { let op = r.below(100) as u8; (op, size_of(&mut r).min(1 << 20), align_of(&mut r).min(4096), r.next()) }).collect()
    };
    let time_it = |name: &str, alloc_fn: &mut dyn FnMut(usize, usize) -> *mut u8, free_fn: &mut dyn FnMut(*mut u8, usize, usize)| -> f64 {
        // Pieces: 20,000 small blocks with every other one freed.
        let mut keep = Vec::new();
        let mut pins = Vec::new();
        for k in 0..20_000 {
            let p = alloc_fn(256, 16);
            if k % 2 == 0 { keep.push(p) } else { pins.push(p) }
        }
        for p in keep {
            free_fn(p, 256, 16);
        }
        let mut live: Vec<(*mut u8, usize, usize)> = Vec::new();
        let start = Instant::now();
        for &(op, size, align, pick) in &ops {
            if op < 55 || live.is_empty() {
                let p = alloc_fn(size, align);
                if !p.is_null() {
                    live.push((p, size, align));
                }
            } else {
                let (p, s, a) = live.swap_remove(pick as usize % live.len());
                free_fn(p, s, a);
            }
        }
        let took = start.elapsed().as_secs_f64();
        for (p, s, a) in live {
            free_fn(p, s, a);
        }
        for p in pins {
            free_fn(p, 256, 16);
        }
        println!("      {}: 60,000 steps on a heap in pieces in {:.0} ms ({:.2} us a step)", name, took * 1000.0, took * 1e6 / 60_000.0);
        took
    };
    let mut t2 = Tlsf::new();
    let base2 = unsafe { alloc(Layout::from_size_align(region_size, 4096).unwrap()) };
    unsafe { t2.add_region(base2, region_size) };
    let t2 = std::cell::RefCell::new(t2);
    let tt = time_it("TLSF", &mut |s, a| t2.borrow_mut().alloc(s, a), &mut |p, _, _| unsafe { t2.borrow_mut().dealloc(p) });
    let mut lh = linked_list_allocator::Heap::empty();
    let base3 = unsafe { alloc(Layout::from_size_align(region_size, 4096).unwrap()) };
    unsafe { lh.init(base3, region_size) };
    let lh = std::cell::RefCell::new(lh);
    let tl = time_it("the list allocator", &mut |s, a| lh.borrow_mut().allocate_first_fit(Layout::from_size_align(s, a).unwrap()).map_or(std::ptr::null_mut(), |p| p.as_ptr()), &mut |p, s, a| unsafe { lh.borrow_mut().deallocate(std::ptr::NonNull::new(p).unwrap(), Layout::from_size_align(s, a).unwrap()) });
    check("tlsf: quicker than the list allocator on a heap in pieces", tt < tl, (tt, tl));
    let bad = unsafe { BAD };
    println!("{} failed", bad);
    if bad > 0 {
        std::process::exit(1);
    }
}
