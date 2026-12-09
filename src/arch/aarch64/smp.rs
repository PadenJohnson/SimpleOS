//! The other processor cores on 64-bit ARM: what this kind of processor does its own way
//! (the work is handed out by src/smp.rs, the same as on the PC). Limine starts the cores (the
//! MP request) and hands each one over here; a waiting core sleeps with WFE, woken when the
//! word it watches is written (a load-exclusive of the word watches it, the ARM counterpart
//! of a PC's MONITOR/MWAIT).
//!
//! Deep sleep isn't on ARM yet, so the cores are never stopped and started again.

use super::*;

/// The worker cores' MPIDRs (which core each is).
static AP_IDS: Mutex<Vec<u64>> = Mutex::new(Vec::new());

/// Take over the cores Limine started. Returns how many will take work.
pub fn init(mp: &MpResponse) -> usize {
    // Every ARM core can wait with WFE.
    let mwait = true;
    MWAIT.store(mwait, SeqCst);
    let bsp = mp.bsp_mpidr();
    let others: Vec<&&Cpu> = mp.cpus().iter().filter(|c| c.mpidr != bsp).collect();
    for c in &others {
        c.goto_address.write(if mwait { ap_entry } else { ap_sleep });
    }
    if others.is_empty() {
        kprintln!("smp: one core");
        return 0;
    }
    if !mwait {
        kprintln!("smp: {} more cores, put to sleep (no MONITOR/MWAIT to wake them with)", others.len());
        return 0;
    }
    // Wait (up to a second) for them to say they're ready.
    let ticks = &crate::interrupts::TICKS;
    let start = ticks.load(SeqCst);
    while STARTED.load(SeqCst) < others.len() && ticks.load(SeqCst) < start + crate::interrupts::HZ {
        core::hint::spin_loop();
    }
    let n = STARTED.load(SeqCst);
    WORKERS.store(n, SeqCst);
    *AP_IDS.lock() = others.iter().map(|c| c.mpidr).collect();
    kprintln!("smp: {} of {} more cores ready for work", n, others.len());
    n
}

/// Put every other core to sleep for good (boot option "onecore").
pub fn park(mp: &MpResponse) {
    let bsp = mp.bsp_mpidr();
    for c in mp.cpus().iter().filter(|c| c.mpidr != bsp) {
        c.goto_address.write(ap_sleep);
    }
    kprintln!("smp: {} more cores, put to sleep (boot option onecore)", mp.cpus().len().saturating_sub(1));
}

/// A core with nothing to do, for good.
unsafe extern "C" fn ap_sleep(_cpu: &Cpu) -> ! {
    loop {
        unsafe { core::arch::asm!("msr daifset, #0xf", "wfi", options(nomem, nostack)) };
    }
}

/// Where a worker core starts: the floating-point and vector unit on (as for the first core
/// in main.rs), the stack lined up, then `ap_main`.
#[unsafe(naked)]
unsafe extern "C" fn ap_entry(_cpu: &Cpu) -> ! {
    core::arch::naked_asm!(
        "mrs x9, cpacr_el1",
        "orr x9, x9, #(3 << 20)",
        "msr cpacr_el1, x9",
        "isb",
        // Limine starts us on SP_EL0; interrupts use SP_EL1, so carry on with that.
        "mov x9, sp",
        "and x9, x9, #-16",
        "msr spsel, #1",
        "mov sp, x9",
        "bl {main}",
        "brk #1",
        main = sym ap_main,
    )
}

/// A worker core: set up, then wait for jobs and tasks and do them.
extern "C" fn ap_main(_cpu: &Cpu) -> ! {
    crate::cpu::enable_simd();
    crate::mmio::setup_core();
    crate::interrupts::init_ap();
    STARTED.fetch_add(1, SeqCst);
    worker_loop(false)
}

/// A worker core stopped for deep sleep.
pub(super) fn stop_here() -> ! {
    loop {
        unsafe { core::arch::asm!("msr daifset, #0xf", "wfi", options(nomem, nostack)) };
    }
}

/// On a worker core: sleep until `word` is no longer `seen` (or a little longer than needed:
/// callers check again and may sleep again). Spins briefly without MONITOR/MWAIT.
pub fn sleep_on(word: &AtomicU64, seen: u64) {
    if !MWAIT.load(SeqCst) {
        for _ in 0..64 {
            core::hint::spin_loop();
        }
        return;
    }
    unsafe {
        // Watch the word (a load-exclusive), then sleep until its memory is written (which
        // clears the watch and wakes WFE) or anything else wakes the core.
        let v: u64;
        core::arch::asm!("ldaxr {v}, [{p}]", v = out(reg) v, p = in(reg) word as *const AtomicU64, options(nostack));
        if v != seen {
            core::arch::asm!("clrex", options(nomem, nostack));
            return;
        }
        core::arch::asm!("wfe", options(nomem, nostack));
    }
}

/// Wake the cores waiting in `sleep_on` (as on the PC): here the write to the word they
/// watch has already woken them.
pub fn ring() {}

/// Start the worker cores again after deep sleep (not on ARM yet: they're never stopped).
pub fn restart_all() {
    PARK.store(false, SeqCst);
    kprintln!("smp: {} worker cores ({} known)", WORKERS.load(SeqCst), AP_IDS.lock().len());
}
