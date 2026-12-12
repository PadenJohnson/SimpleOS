//! The other processor cores (threads). Limine starts them (the MP request) and hands each
//! one over here; they wait nearly asleep on the bell until there's work. Two kinds of work:
//!
//! - `run(n, f)` calls `f(0)` .. `f(n - 1)` spread over every free core, the caller's
//!   included, and returns when all of them are done. Several can run at once (the desktop's
//!   and a background task's), so one never waits for another.
//! - `spawn(task)` gives a long job a core of its own: decoding a video while it plays, so the
//!   first core stays free for the mouse, the sound and the screen. A task may use `run`, and
//!   waits for more work with `sleep_on` instead of spinning.
//!
//! Only self-contained work goes to the other cores: decoding and scaling pictures and the
//! like. Drivers, disks, the screen and input stay on the first core, which also gets every
//! interrupt.
//!
//! The work is handed out the same way on every processor (this file's first part). What a
//! kind of processor does its own way is below it: how its cores are started, how one sleeps
//! on a word and is woken, and how they're stopped and started around deep sleep (`pc` here
//! for the PC; `arch/aarch64/smp.rs` for 64-bit ARM).
//!
//! On the PC a waiting core sleeps with MONITOR/MWAIT on the bell, interrupts off. A
//! processor without them (older ones, and most virtual machines) halts its waiting cores
//! instead, with interrupts let in just for the halt, and whoever has work for them sends an
//! interrupt to wake them (`ring`). Only with the local APIC switched off altogether are the
//! other cores put to sleep for good and everything runs on the first.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use limine::mp::Cpu;
use limine::response::MpResponse;
use spin::Mutex;

#[cfg(target_arch = "aarch64")]
#[path = "arch/aarch64/smp.rs"]
mod arm;
#[cfg(target_arch = "aarch64")]
pub use arm::*;
#[cfg(target_arch = "x86_64")]
pub use pc::*;

// ---- handing out the work (every processor) ------------------------------------------------------

/// Cores taking work (not counting the first).
static WORKERS: AtomicUsize = AtomicUsize::new(0);
/// Deep sleep coming: workers stop (`PARKED` counts them).
static PARK: AtomicBool = AtomicBool::new(false);
static PARKED: AtomicUsize = AtomicUsize::new(0);
static STARTED: AtomicUsize = AtomicUsize::new(0);
static MWAIT: AtomicBool = AtomicBool::new(false);

/// Bumped for each new job or task: what the waiting cores watch.
static BELL: AtomicU64 = AtomicU64::new(0);
/// How many parts of the last job the calling core did itself (for the benchmark).
static LAST_OWN: AtomicUsize = AtomicUsize::new(0);

/// Background tasks waiting for a core, and how many cores are running one.
pub type Task = Box<dyn FnOnce() + Send>;
static TASKS: Mutex<VecDeque<Task>> = Mutex::new(VecDeque::new());
static IN_TASKS: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy)]
struct Job(*const (dyn Fn(usize) + Sync));
// The function is Sync, and `run` doesn't return while any core can still reach it.
unsafe impl Send for Job {}

/// One `run` in progress. Several can be (a background task's and the desktop's).
struct Slot {
    /// Taken by a `run` (from start to finish).
    claimed: AtomicBool,
    /// Open while its parts are being handed out.
    open: AtomicBool,
    job: Mutex<Option<Job>>,
    count: AtomicUsize,
    next: AtomicUsize,
    done: AtomicUsize,
    /// Cores inside the job (they may be holding its function).
    active: AtomicUsize,
}

impl Slot {
    const fn new() -> Slot {
        Slot {
            claimed: AtomicBool::new(false),
            open: AtomicBool::new(false),
            job: Mutex::new(None),
            count: AtomicUsize::new(0),
            next: AtomicUsize::new(0),
            done: AtomicUsize::new(0),
            active: AtomicUsize::new(0),
        }
    }
}

const SLOTS: usize = 4;
static SLOT: [Slot; SLOTS] = [const { Slot::new() }; SLOTS];

/// How many cores take part in `run` (the first one included).
pub fn threads() -> usize {
    WORKERS.load(SeqCst) + 1
}

/// Worker cores of the faster kind (hybrid processors' performance cores, or every core on
/// others) waiting for work: background tasks go to them first.
static IDLE_FAST: AtomicUsize = AtomicUsize::new(0);

/// How long a worker core that just had work waits for more before it sleeps (microseconds).
const LINGER_US: u64 = 100;

/// A worker core's life: jobs and tasks done as they come, asleep on the bell between.
/// `efficiency`: this is a hybrid processor's efficiency core: it leaves a background task (a
/// video being decoded) to a performance core that's waiting, if there is one.
fn worker_loop(efficiency: bool) -> ! {
    // (The policy for the processor's speed this core last applied: `cpuspeed`.)
    let mut speed_seen = 0u64;
    // (This core just had work.)
    let mut lately = false;
    loop {
        if PARK.load(SeqCst) {
            // Deep sleep: stop here; the core is started afresh afterwards.
            PARKED.fetch_add(1, SeqCst);
            stop_here();
        }
        // Note the bell before looking for work: anything added after the look rings it,
        // so the sleep below can't miss it.
        let seen = BELL.load(SeqCst);
        crate::cpuspeed::worker_awake(&mut speed_seen);
        let mut worked = false;
        for s in SLOT.iter() {
            if s.open.load(SeqCst) {
                worked |= help(s) > 0;
            }
        }
        let task = if efficiency && IDLE_FAST.load(SeqCst) > 0 { None } else { TASKS.lock().pop_front() };
        if let Some(task) = task {
            IN_TASKS.fetch_add(1, SeqCst);
            task();
            IN_TASKS.fetch_sub(1, SeqCst);
            worked = true;
        }
        if worked {
            lately = true;
            continue;
        }
        if lately {
            // Work comes in bursts (a job after a job: a picture's rows of tiles, a window's
            // parts): wait a moment for the next before sleeping. Going to sleep deeply and
            // waking again costs more than the moment does.
            lately = false;
            let until = crate::cpu::now_us() + LINGER_US;
            while BELL.load(SeqCst) == seen && crate::cpu::now_us() < until {
                core::hint::spin_loop();
            }
            if BELL.load(SeqCst) != seen {
                continue;
            }
        }
        {
            if !efficiency {
                IDLE_FAST.fetch_add(1, SeqCst);
            }
            crate::cpuspeed::worker_sleeping();
            sleep_on(&BELL, seen);
            if !efficiency {
                IDLE_FAST.fetch_sub(1, SeqCst);
            }
        }
    }
}

/// A core is free for a background task (`spawn` would take it).
pub fn can_spawn() -> bool {
    let workers = WORKERS.load(SeqCst);
    workers > 0 && IN_TASKS.load(SeqCst) + TASKS.lock().len() < workers
}

/// Run `task` on a core of its own (it may take as long as it likes). Gives it back if no
/// core is free for it (one core, or all of them running tasks already): the caller then
/// does the work itself.
pub fn spawn(task: Task) -> Result<(), Task> {
    let workers = WORKERS.load(SeqCst);
    let mut q = TASKS.lock();
    if workers == 0 || IN_TASKS.load(SeqCst) + q.len() >= workers {
        return Err(task);
    }
    q.push_back(task);
    drop(q);
    BELL.fetch_add(1, SeqCst);
    ring();
    Ok(())
}

/// Take parts of a job until there are none left. Returns how many this core did.
fn help(s: &Slot) -> usize {
    let mut did = 0;
    s.active.fetch_add(1, SeqCst);
    if s.open.load(SeqCst) {
        // Copy the job out: a lock held in the `if let` would last through the whole job and
        // keep the other cores out.
        let job = *s.job.lock();
        if let Some(job) = job {
            let f = unsafe { &*job.0 };
            let n = s.count.load(SeqCst);
            loop {
                let i = s.next.fetch_add(1, SeqCst);
                if i >= n {
                    break;
                }
                // (A part that fails is given up, with a line in the log: the job ends, short
                // of that part's work, instead of everything stopping.)
                if crate::guard::run("part of a shared job", || f(i)).is_none() {
                    kprintln!("smp: part {} of a job of {} failed and was given up", i, n);
                }
                did += 1;
                s.done.fetch_add(1, SeqCst);
            }
        }
    }
    // (A part may have been an app's, run in its memory: this core goes back to its own
    // before the job counts it as gone.)
    if did > 0 {
        crate::user::let_go();
    }
    s.active.fetch_sub(1, SeqCst);
    did
}

/// The same work (arithmetic only, no memory) on one core and then on all of them, for the
/// log at start: a few milliseconds on a desktop processor.
pub fn bench() {
    if threads() < 2 {
        return;
    }
    let parts = threads().max(2) * 2;
    let work = |seed: usize| {
        let mut x = seed as u64 | 1;
        for _ in 0..2_000_000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
        }
        core::hint::black_box(x);
    };
    let ticks = &crate::interrupts::TICKS;
    let t0 = ticks.load(SeqCst);
    (0..parts).for_each(work);
    let t1 = ticks.load(SeqCst);
    run(parts, &work);
    let t2 = ticks.load(SeqCst);
    let ms = |t: u64| t * 1000 / crate::interrupts::HZ;
    kprintln!(
        "smp: benchmark: {} parts took {} ms on one core, {} ms on {} cores (the first core did {} of them)",
        parts, ms(t1 - t0), ms(t2 - t1), threads(), LAST_OWN.load(SeqCst)
    );
}

/// Call `f(0)` .. `f(n - 1)`, spread over every free core; returns when all are done.
pub fn run(n: usize, f: &(dyn Fn(usize) + Sync)) {
    let slot = if n > 1 && WORKERS.load(SeqCst) > 0 { SLOT.iter().find(|s| s.claimed.compare_exchange(false, true, SeqCst, SeqCst).is_ok()) } else { None };
    let Some(s) = slot else {
        (0..n).for_each(f);
        LAST_OWN.store(n, SeqCst);
        return;
    };
    // The workers only use `f` while `run` waits for them below.
    let f: &'static (dyn Fn(usize) + Sync) = unsafe { core::mem::transmute::<&(dyn Fn(usize) + Sync), &'static (dyn Fn(usize) + Sync)>(f) };
    *s.job.lock() = Some(Job(f as *const _));
    s.count.store(n, SeqCst);
    s.next.store(0, SeqCst);
    s.done.store(0, SeqCst);
    s.open.store(true, SeqCst);
    BELL.fetch_add(1, SeqCst);
    ring();
    LAST_OWN.store(help(s), SeqCst);
    while s.done.load(SeqCst) < n {
        core::hint::spin_loop();
    }
    // (Work spread over the cores is a sign of life for whoever watches this core's work.)
    crate::guard::alive();
    // Close the job, then wait until no core can still be holding `f`.
    s.open.store(false, SeqCst);
    while s.active.load(SeqCst) != 0 {
        core::hint::spin_loop();
    }
    *s.job.lock() = None;
    s.claimed.store(false, SeqCst);
}

/// Stop every worker core (each finishes what it's doing first). False if one is still busy
/// after `ms` (a long task: then deep sleep isn't safe).
pub fn park_all(ms: u64) -> bool {
    let n = WORKERS.load(SeqCst);
    PARKED.store(0, SeqCst);
    PARK.store(true, SeqCst);
    BELL.fetch_add(1, SeqCst);
    ring();
    let end = crate::cpu::now_us() + ms * 1000;
    while PARKED.load(SeqCst) < n {
        if crate::cpu::now_us() > end {
            return false;
        }
        core::hint::spin_loop();
    }
    true
}

// ---- the PC's cores --------------------------------------------------------------------------------

#[cfg(target_arch = "x86_64")]
mod pc {
    use super::*;
    use core::arch::x86_64::__cpuid;

    /// The worker cores' local APIC IDs (to start them again after deep sleep).
    static AP_IDS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

    /// Without MONITOR/MWAIT: how many cores are halted waiting to be woken, and how many of
    /// those wait for the timer's next tick.
    static HALTED: AtomicUsize = AtomicUsize::new(0);
    static TICK_WAITERS: AtomicUsize = AtomicUsize::new(0);

    /// Take over the cores Limine started. Returns how many will take work.
    pub fn init(mp: &MpResponse) -> usize {
        crate::cpu::note_core();
        let mwait = __cpuid(1).ecx & (1 << 3) != 0;
        MWAIT.store(mwait, SeqCst);
        let bsp = mp.bsp_lapic_id();
        let others: Vec<&&Cpu> = mp.cpus().iter().filter(|c| c.lapic_id != bsp).collect();
        // Without MONITOR/MWAIT the cores wake each other with interrupts, which needs the
        // local APIC.
        let usable = mwait || crate::interrupts::ipi_possible();
        for c in &others {
            c.goto_address.write(if usable { ap_entry } else { ap_sleep });
        }
        if others.is_empty() {
            kprintln!("smp: one core");
            return 0;
        }
        if !usable {
            kprintln!("smp: {} more cores, put to sleep (no MONITOR/MWAIT and no local APIC to wake them with)", others.len());
            return 0;
        }
        if !mwait {
            kprintln!("smp: no MONITOR/MWAIT on this processor: waiting cores halt and are woken by interrupt");
        }
        // Wait (up to a second) for them to say they're ready.
        let ticks = &crate::interrupts::TICKS;
        let start = ticks.load(SeqCst);
        while STARTED.load(SeqCst) < others.len() && ticks.load(SeqCst) < start + crate::interrupts::HZ {
            core::hint::spin_loop();
        }
        let n = STARTED.load(SeqCst);
        WORKERS.store(n, SeqCst);
        *AP_IDS.lock() = others.iter().map(|c| c.lapic_id).collect();
        kprintln!("smp: {} of {} more cores ready for work", n, others.len());
        n
    }

    /// Put every other core to sleep for good (boot option "onecore").
    pub fn park(mp: &MpResponse) {
        let bsp = mp.bsp_lapic_id();
        for c in mp.cpus().iter().filter(|c| c.lapic_id != bsp) {
            c.goto_address.write(ap_sleep);
        }
        kprintln!("smp: {} more cores, put to sleep (boot option onecore)", mp.cpus().len().saturating_sub(1));
    }

    /// A core with nothing to do, for good.
    unsafe extern "C" fn ap_sleep(_cpu: &Cpu) -> ! {
        loop {
            unsafe { core::arch::asm!("cli; hlt", options(nomem, nostack)) };
        }
    }

    /// Where a worker core starts: SSE on and the stack lined up (as for the first core in
    /// main.rs), then `ap_main`.
    #[unsafe(naked)]
    unsafe extern "C" fn ap_entry(_cpu: &Cpu) -> ! {
        core::arch::naked_asm!(
            "mov rax, cr0",
            "and rax, -13",
            "or rax, 2",
            "mov cr0, rax",
            "mov rax, cr4",
            "or rax, 0x600",
            "mov cr4, rax",
            "and rsp, -16",
            "call {main}",
            "ud2",
            main = sym ap_main,
        )
    }

    /// A worker core: set up, then wait for jobs and tasks and do them.
    extern "C" fn ap_main(_cpu: &Cpu) -> ! {
        crate::cpu::enable_simd();
        crate::interrupts::init_ap();
        // Without MONITOR/MWAIT this core will halt and be woken by interrupt: its local APIC
        // must take that one (and the one that stops an app running here, `user.rs`; nothing
        // else). With them too, for that one.
        if !crate::interrupts::ap_wakeable() && !MWAIT.load(SeqCst) {
            loop {
                unsafe { core::arch::asm!("cli; hlt", options(nomem, nostack)) };
            }
        }
        let efficiency = crate::cpu::note_core();
        STARTED.fetch_add(1, SeqCst);
        worker_loop(efficiency)
    }

    /// A worker core stopped for deep sleep (its caches written out first): it's started afresh
    /// afterwards.
    pub(super) fn stop_here() -> ! {
        loop {
            unsafe { core::arch::asm!("cli; wbinvd; hlt", options(nomem, nostack)) };
        }
    }

    /// On a worker core: sleep until `word` is no longer `seen` (or a little longer than needed:
    /// callers check again and may sleep again). Spins briefly without MONITOR/MWAIT.
    pub fn sleep_on(word: &AtomicU64, seen: u64) {
        if !MWAIT.load(SeqCst) {
            // Halt until an interrupt: `ring` sends one after changing a word, and the timer
            // does for a core waiting on its ticks. Counted as halted before the last look at
            // the word, so a change made just before is either seen here or its sender sees
            // the count; and "sti; hlt" lets a wake-up that's already waiting end the halt at
            // once. Interrupts are off again afterwards, as everywhere else on these cores.
            let ticks = core::ptr::eq(word, &crate::interrupts::TICKS);
            if ticks {
                TICK_WAITERS.fetch_add(1, SeqCst);
            }
            HALTED.fetch_add(1, SeqCst);
            if word.load(SeqCst) == seen {
                unsafe { core::arch::asm!("sti", "hlt", "cli", options(nomem, nostack)) };
            }
            HALTED.fetch_sub(1, SeqCst);
            if ticks {
                TICK_WAITERS.fetch_sub(1, SeqCst);
            }
            return;
        }
        unsafe {
            // Sleep until the word's cache line is written.
            core::arch::asm!("monitor", in("rax") word as *const AtomicU64 as usize, in("ecx") 0, in("edx") 0, options(nostack));
            if word.load(SeqCst) != seen {
                return;
            }
            // (As deeply as the first core's idling: a write to the word wakes it from any depth.)
            core::arch::asm!("mwait", in("eax") crate::cpu::idle_hint(), in("ecx") 0, options(nostack));
        }
    }

    /// After changing a word some core may be asleep on: on a processor without MONITOR/MWAIT
    /// the halted cores are sent an interrupt (with it, the write itself woke them).
    pub fn ring() {
        if !MWAIT.load(SeqCst) && HALTED.load(SeqCst) > 0 {
            crate::interrupts::wake_others();
        }
    }

    /// From the timer's interrupt: a core halted until the next tick is woken.
    pub fn on_tick() {
        if TICK_WAITERS.load(SeqCst) > 0 {
            crate::interrupts::wake_others();
        }
    }

    // ---- deep sleep ------------------------------------------------------------------------------

    /// Every other core reset and left waiting to be started (INIT): whatever it was doing,
    /// it runs nothing more. Before this Theos's memory is replaced by a hibernated one, whose
    /// `restart_all` starts the cores again.
    pub fn reset_others() {
        let ids = AP_IDS.lock().clone();
        for id in ids {
            crate::interrupts::send_ipi(id, 0x4500);
        }
        wait_us(10_000);
    }

    /// Start the worker cores again (after deep sleep, or after parking them for one that didn't
    /// happen): INIT, then STARTUP at the wake-up code, one core at a time.
    pub fn restart_all() {
        let ids = AP_IDS.lock().clone();
        let up = start(&ids);
        kprintln!("smp: {} worker cores started again", up);
    }

    /// Start the other cores when the boot loader didn't (Theos's own loader leaves them as the
    /// firmware has them): `ids` are every core's local APIC IDs, from the ACPI tables; they're
    /// started at the wake-up code, as after deep sleep. Returns how many will take work.
    pub fn start_others(ids: &[u32]) -> usize {
        crate::cpu::note_core();
        let mwait = __cpuid(1).ecx & (1 << 3) != 0;
        MWAIT.store(mwait, SeqCst);
        let me = crate::interrupts::first_core_id();
        let others: Vec<u32> = ids.iter().copied().filter(|&i| i != me).collect();
        if others.is_empty() {
            kprintln!("smp: one core");
            return 0;
        }
        // INIT and STARTUP go through the local APIC, and the wake-up code needs low memory.
        if !crate::interrupts::ipi_possible() || crate::sleep::low_page().is_none() {
            kprintln!("smp: {} more cores left asleep (no local APIC or no low memory to start them with)", others.len());
            return 0;
        }
        if !mwait {
            kprintln!("smp: no MONITOR/MWAIT on this processor: waiting cores halt and are woken by interrupt");
        }
        crate::sleep::prepare_cores();
        *AP_IDS.lock() = others.clone();
        let up = start(&others);
        kprintln!("smp: {} of {} more cores ready for work", up, others.len());
        up
    }

    /// INIT, then STARTUP at the wake-up code, one core at a time: how many came up.
    fn start(ids: &[u32]) -> usize {
        PARK.store(false, SeqCst);
        STARTED.store(0, SeqCst);
        let mut up = 0;
        for &id in ids {
            let stack: &'static mut [u8] = alloc::vec![0u8; 64 * 1024].leak();
            let top = (stack.as_ptr() as u64 + stack.len() as u64) & !15;
            let Some(low) = crate::sleep::prepare_trampoline(ap_resume_entry as *const () as usize as u64, top) else { break };
            let before = STARTED.load(SeqCst);
            crate::interrupts::send_ipi(id, 0x4500); // INIT, assert
            wait_us(10_000);
            for _ in 0..2 {
                crate::interrupts::send_ipi(id, 0x4600 | (low >> 12) as u32); // STARTUP
                wait_us(300);
            }
            let end = crate::cpu::now_us() + 200_000;
            while STARTED.load(SeqCst) == before && crate::cpu::now_us() < end {
                core::hint::spin_loop();
            }
            if STARTED.load(SeqCst) > before {
                up += 1;
            }
        }
        WORKERS.store(up, SeqCst);
        up
    }

    fn wait_us(us: u64) {
        let end = crate::cpu::now_us() + us;
        while crate::cpu::now_us() < end {
            core::hint::spin_loop();
        }
    }

    /// A worker core arriving from the wake-up code in 64-bit mode: control registers from the
    /// first core's saved state (SSE before any compiled code), then `ap_resumed`.
    #[unsafe(naked)]
    unsafe extern "C" fn ap_resume_entry() -> ! {
        core::arch::naked_asm!(
            "lea rdi, [rip + THEOS_SLEEP_CTX]",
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
            "mov rax, [rdi + 96]",
            "test rax, rax",
            "jz 2f",
            "xor ecx, ecx",
            "mov edx, [rdi + 100]",
            "xsetbv",
            "2:",
            "and rsp, -16",
            "call {main}",
            "ud2",
            main = sym ap_resumed,
        )
    }

    extern "C" fn ap_resumed() -> ! {
        crate::interrupts::init_ap();
        crate::sleep::restore_msrs();
        crate::cpu::enable_simd();
        if !crate::interrupts::ap_wakeable() && !MWAIT.load(SeqCst) {
            loop {
                unsafe { core::arch::asm!("cli; hlt", options(nomem, nostack)) };
            }
        }
        let efficiency = crate::cpu::note_core();
        STARTED.fetch_add(1, SeqCst);
        worker_loop(efficiency)
    }
}
