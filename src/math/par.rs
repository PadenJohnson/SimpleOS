//! Spreading work over the cores: one function, given once (in the kernel `smp::run`, in
//! the host tools a pool of threads), that runs `f(0) .. f(n - 1)` on every core and returns
//! when all are done. Until one is given, the work runs one piece after another.

use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static RUNNER: AtomicUsize = AtomicUsize::new(0);
static THREADS: AtomicUsize = AtomicUsize::new(1);

/// The function that spreads work, and how many cores it has.
pub fn set_runner(run: fn(usize, &(dyn Fn(usize) + Sync)), threads: usize) {
    RUNNER.store(run as usize, Relaxed);
    THREADS.store(threads.max(1), Relaxed);
}

/// How many cores the work is spread over.
pub fn threads() -> usize {
    THREADS.load(Relaxed)
}

/// A pointer several cores write through, each to its own part (the caller makes sure the
/// parts don't overlap).
pub struct Shared<T>(pub *mut T);
unsafe impl<T> Sync for Shared<T> {}

/// `f(0) .. f(n - 1)`, on every core.
pub fn run(n: usize, f: &(dyn Fn(usize) + Sync)) {
    let r = RUNNER.load(Relaxed);
    if r == 0 || n <= 1 {
        (0..n).for_each(f);
    } else {
        // SAFETY: only `set_runner` stores into RUNNER, always a function of this type.
        let run: fn(usize, &(dyn Fn(usize) + Sync)) = unsafe { core::mem::transmute(r) };
        run(n, f);
    }
}
