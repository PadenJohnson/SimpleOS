//! The processor: what it is (CPUID), how fast it runs (APERF/MPERF), and on AMD Ryzen and
//! EPYC (family 17h and newer) its temperatures and power, read the way Linux's k10temp and
//! RAPL drivers read them:
//! - temperatures from the System Management Network (SMN), through the root complex's
//!   index/data pair in PCI configuration space (00:00.0, registers 0x60 and 0x64):
//!   Tctl at SMN 0x59800, each chiplet (CCD) at 0x59800 + an offset per generation;
//! - power from the package energy counter (MSR 0xC001029B, units in MSR 0xC0010299);
//! - the clock from APERF/MPERF (MSRs 0xE8/0xE7: busy cycles at the real clock, and at the
//!   base clock) and the P-state table (MSRs 0xC0010064 and up).
//! On Intel processors, as Linux's coretemp and intel_rapl read them:
//! - the package temperature (the hottest core's) from IA32_PACKAGE_THERM_STATUS (MSR 0x1B1),
//!   or this core's from IA32_THERM_STATUS (0x19C): degrees below TjMax, which is in
//!   MSR_TEMPERATURE_TARGET (0x1A2);
//! - power from the package energy counter (MSR 0x611, units in MSR_RAPL_POWER_UNIT 0x606);
//! - the base and top boost clocks from MSR_PLATFORM_INFO (0xCE) and MSR_TURBO_RATIO_LIMIT
//!   (0x1AD), or CPUID leaf 0x16;
//! - on hybrid processors (12th generation and newer), which cores are performance (P) and
//!   which efficiency (E) cores: CPUID leaf 0x1A, read by each core as it starts.
//! On AMD processors from before Ryzen (families 10h to 16h: Phenom II, Athlon II, FX, the
//! A-series, E-350, Athlon 5350) the temperature is in the processor's own PCI device
//! (00:18.3, register 0xA4), and the P-states count in 100 MHz steps; VIA's C7 and Nano and
//! Zhaoxin's processors have theirs in a model-specific register (Linux's via-cputemp).
//! Cores and threads are counted from the cores' APIC IDs (Limine lists them), which is right
//! on hybrid processors too (their efficiency cores have one thread each).
//! Every model-specific register is read with `rdmsr_safe`, so a processor (or emulator)
//! without one shows nothing instead of crashing.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::arch::x86_64::{__cpuid, __cpuid_count, _rdtsc};
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};
use spin::{Mutex, Once};

use crate::interrupts::rdmsr_safe;

/// What the processor is.
pub struct Info {
    pub vendor: String,
    /// As the processor names itself, e.g. "AMD Ryzen 7 5800X 8-Core Processor".
    pub brand: String,
    pub family: u32,
    pub model: u32,
    pub stepping: u32,
    pub cores: u32,
    pub threads: u32,
    /// The time-stamp counter's rate (MHz), measured against the timer.
    pub tsc_mhz: u32,
    /// The P-states' clocks in MHz, fastest first (AMD).
    pub pstates: Vec<u32>,
    /// AMD family 17h or newer (Zen): SMN temperatures.
    pub zen: bool,
    pub intel: bool,
    /// Intel: the package temperature (MSR 0x1B1), or else this core's (0x19C), and TjMax
    /// (degrees) they count down from.
    intel_temp: Option<(u32, u32)>,
    /// The package energy counter (AMD's or Intel's MSR).
    energy_msr: u32,
    /// The base clock and the top boost (MHz), where the processor says (Intel).
    pub base_mhz: Option<u32>,
    pub boost_mhz: Option<u32>,
    /// Intel's hybrid processors: performance and efficiency cores.
    pub hybrid: bool,
    /// Where each chiplet's temperature is (SMN), and which chiplets report one.
    ccd_offset: u32,
    pub ccds: Vec<u32>,
    /// APERF/MPERF are there.
    aperf: bool,
    /// The package energy counter's unit: 1 / 2^esu joules (None: no counter).
    esu: Option<u32>,
    /// Older Ryzen X models report Tctl this many milli-degrees above the real temperature.
    tctl_offset: i32,
    /// The temperature sensor of an AMD processor from before Ryzen, or a VIA or Zhaoxin one.
    old_temp: Option<OldTemp>,
}

/// Where processors other than Ryzen and Intel's keep their temperature.
#[derive(Clone, Copy, PartialEq, Debug)]
enum OldTemp {
    /// AMD families 10h to 16h (Phenom, Athlon II, FX, the A-series, E-350, Athlon 5350):
    /// register 0xA4 of the processor's own PCI device, 00:18.3 (k10temp).
    AmdPci,
    /// AMD family 15h models 60h to 7Fh (Carrizo, Bristol Ridge, Stoney Ridge): the same
    /// register, reached through the root device's index and data registers (0xB8, 0xBC).
    AmdIndexed,
    /// VIA C7 and Nano, Zhaoxin: whole degrees in a model-specific register (via-cputemp).
    Via(u32),
}

/// Thousandths of a degree from the AMD register (CurTmp, bits 31:21, in eighths; with
/// CurTmpTjSel = 3 it counts from -49 degrees).
fn amd_cur_tmp(v: u32) -> i32 {
    let t = (v >> 21) as i32 * 125;
    if v & 0x3_0000 == 0x3_0000 { t - 49000 } else { t }
}

fn read_old_temp(which: OldTemp) -> Option<i32> {
    let t = match which {
        OldTemp::AmdPci => amd_cur_tmp(crate::pci::read32(0, 0x18, 3, 0xa4)),
        OldTemp::AmdIndexed => {
            crate::pci::write32(0, 0, 0, 0xb8, 0xd820_0ca4);
            amd_cur_tmp(crate::pci::read32(0, 0, 0, 0xbc))
        }
        OldTemp::Via(msr) => (rdmsr_safe(msr)? & 0xff_ffff) as i32 * 1000,
    };
    // (A sensor that isn't there reads all zeros or all ones.)
    (1000..=125_000).contains(&t).then_some(t)
}

static INFO: Once<Info> = Once::new();

/// What the processor is (worked out once).
pub fn info() -> &'static Info {
    INFO.call_once(probe)
}

static PER_US: AtomicU64 = AtomicU64::new(0);

/// The time-stamp counter's speed, as measured when the timer was set up (counts a
/// microsecond).
pub fn set_tsc_per_us(v: u64) {
    if v > 0 {
        PER_US.store(v, Relaxed);
    }
}

/// Time-stamp counts per microsecond: as the timer's set-up measured it, or else measured
/// once over 10 timer ticks (100 ms).
pub fn tsc_per_us() -> u64 {
    let mut per_us = PER_US.load(Relaxed);
    if per_us == 0 {
        let ticks = &crate::interrupts::TICKS;
        let t0 = ticks.load(Relaxed);
        while ticks.load(Relaxed) == t0 {
            core::hint::spin_loop();
        }
        let (start, c0) = (ticks.load(Relaxed), unsafe { _rdtsc() });
        while ticks.load(Relaxed) < start + 10 {
            core::hint::spin_loop();
        }
        per_us = ((unsafe { _rdtsc() } - c0) / 100_000).max(1);
        PER_US.store(per_us, Relaxed);
    }
    per_us
}

/// Vector instructions this processor has and Solon switched on (see `enable_simd`).
static SIMD: AtomicU64 = AtomicU64::new(0);
const HAS_SSE41: u64 = 1;
const HAS_AVX2: u64 = 2;
const HAS_AES: u64 = 4;

/// Switch on the processor's floating-point and vector units on this core (every core calls
/// this first thing): SSE (CR0, CR4) always, and AVX/AVX2 where the processor has them (the
/// XSAVE state they need, in CR4 and XCR0). Solon has no processes to switch between, so no
/// register state needs saving; interrupt handlers save the vector registers they use.
pub fn enable_simd() {
    unsafe {
        let mut cr0: u64;
        core::arch::asm!("mov {}, cr0", out(reg) cr0, options(nomem, nostack));
        cr0 = (cr0 & !(1 << 2 | 1 << 3)) | 1 << 1; // EM off, TS off, MP on
        core::arch::asm!("mov cr0, {}", in(reg) cr0, options(nomem, nostack));
        let mut cr4: u64;
        core::arch::asm!("mov {}, cr4", out(reg) cr4, options(nomem, nostack));
        cr4 |= 1 << 9 | 1 << 10; // OSFXSR, OSXMMEXCPT
        let (_, _, ecx1, _) = cpuid(1);
        let xsave = ecx1 & (1 << 26) != 0;
        let avx = ecx1 & (1 << 28) != 0;
        if xsave {
            cr4 |= 1 << 18; // OSXSAVE
        }
        core::arch::asm!("mov cr4, {}", in(reg) cr4, options(nomem, nostack));
        let mut have = 0;
        if ecx1 & (1 << 19) != 0 {
            have |= HAS_SSE41;
        }
        if ecx1 & (1 << 25) != 0 {
            have |= HAS_AES;
        }
        if xsave && avx {
            // XCR0: x87, SSE and AVX state.
            let (lo, hi): (u32, u32);
            core::arch::asm!("xgetbv", in("ecx") 0, out("eax") lo, out("edx") hi, options(nomem, nostack));
            let xcr0 = (hi as u64) << 32 | lo as u64 | 0b111;
            core::arch::asm!("xsetbv", in("ecx") 0, in("eax") xcr0 as u32, in("edx") (xcr0 >> 32) as u32, options(nomem, nostack));
            let (_, ebx7, _, _) = cpuid_sub(7, 0);
            if cpuid(0).0 >= 7 && ebx7 & (1 << 5) != 0 {
                have |= HAS_AVX2;
            }
        }
        SIMD.store(have, Relaxed);
    }
    tiny_as_zero();
}

/// Numbers too small to be normal (below about 1e-38) taken as 0, as results (flush to zero)
/// and, where the processor can, as inputs (denormals are zero): on Intel and AMD processors
/// an operation with one takes around a hundred times as long (a microcode assist), and the
/// 3D core's weights and light can underflow into them; no picture or sound changes by
/// anything that small. (ARM's cores work with them at full speed.) Every core, and again
/// after deep sleep, which resets it.
pub fn tiny_as_zero() {
    #[repr(C, align(16))]
    struct Fx([u8; 512]);
    let mut fx = Fx([0; 512]);
    unsafe {
        // Which MXCSR bits the processor has (0 in the saved state means the default mask).
        core::arch::asm!("fxsave [{}]", in(reg) fx.0.as_mut_ptr(), options(nostack));
        let mask = match u32::from_le_bytes([fx.0[28], fx.0[29], fx.0[30], fx.0[31]]) {
            0 => 0xFFBF,
            m => m,
        };
        let mut mxcsr: u32 = 0;
        core::arch::asm!("stmxcsr [{}]", in(reg) &mut mxcsr, options(nostack));
        mxcsr |= 1 << 15 | (mask & 1 << 6);
        core::arch::asm!("ldmxcsr [{}]", in(reg) &mxcsr, options(nostack));
    }
}

/// The processor has AVX2 (and Solon switched it on).
pub fn avx2() -> bool {
    SIMD.load(Relaxed) & HAS_AVX2 != 0
}

/// The processor has AES instructions (AES-NI).
pub fn aes() -> bool {
    SIMD.load(Relaxed) & HAS_AES != 0
}

/// The processor has SSE4.1.
pub fn sse41() -> bool {
    SIMD.load(Relaxed) & HAS_SSE41 != 0
}

/// What the floating-point and vector unit has, for the log and Settings > This PC.
pub fn simd_text() -> String {
    let mut v = String::from("On: SSE2");
    if sse41() {
        v.push_str(", SSE4.1");
    }
    if avx2() {
        v.push_str(", AVX2");
    }
    if aes() {
        v.push_str(", AES");
    }
    v
}

/// Added to the time-stamp counter: it starts again from 0 after deep sleep, and time
/// mustn't go backwards.
static TSC_OFFSET: AtomicU64 = AtomicU64::new(0);
static TSC_AT_SLEEP: AtomicU64 = AtomicU64::new(0);

fn tsc() -> u64 {
    (unsafe { _rdtsc() }).wrapping_add(TSC_OFFSET.load(Relaxed))
}

/// Just before deep sleep.
pub fn before_sleep() {
    TSC_AT_SLEEP.store(tsc(), Relaxed);
}

/// Just after (on the first core, before anything reads the time).
pub fn after_sleep() {
    let raw = unsafe { _rdtsc() };
    TSC_OFFSET.store(TSC_AT_SLEEP.load(Relaxed).wrapping_sub(raw), Relaxed);
    tiny_as_zero();
}

/// Microseconds since start (from the time-stamp counter), for timing work.
/// The processor's time-stamp counter (for seeds and quick timing).
pub fn timestamp() -> u64 {
    unsafe { core::arch::x86_64::_rdtsc() }
}

/// Make this core's writes (to write-combined memory) go out now.
pub fn write_fence() {
    unsafe { core::arch::x86_64::_mm_sfence() };
}

/// Write the cache line at `addr` back to memory (for devices that don't see the caches).
pub fn flush_line(addr: usize) {
    unsafe { core::arch::asm!("clflush [{0}]", in(reg) addr, options(nostack, preserves_flags)) };
}

/// Order every memory access before this against every one after.
pub fn full_fence() {
    unsafe { core::arch::asm!("mfence", options(nostack, preserves_flags)) };
}

/// Order memory a device reads or writes by DMA against this core's other accesses (and
/// against register writes such as a doorbell).
pub fn dma_fence() {
    core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
}

pub fn now_us() -> u64 {
    tsc() / tsc_per_us()
}

// ---- idle cores -----------------------------------------------------------------------------
//
// A core with nothing to do halts (HLT, or MWAIT asking for the lightest sleep): the
// processor's "C1" state, from which it wakes in a microsecond but in which it still draws
// a watt or two. Intel processors offer deeper states through MWAIT's hint: the core's
// clock stopped (C3), then its power cut altogether (C6), for a wake-up of a tenth of a
// millisecond. With every idle core in C6 the whole package can power down too. On a
// laptop that's most of the difference between a warm palm rest and a cool one.

/// The MWAIT hint idle cores sleep with (u64::MAX: none, they halt as before).
static DEEP_IDLE: AtomicU64 = AtomicU64::new(u64::MAX);

/// The deepest idle state this processor offers that Solon may use, as an MWAIT hint, and
/// CPUID's list of states for the log. None on anything but a real Intel processor whose
/// timer and clock keep running in those states.
pub fn deep_idle_hint() -> Option<(u32, u32)> {
    let v = __cpuid(0);
    let intel = (v.ebx, v.edx, v.ecx) == (0x756e_6547, 0x4965_6e69, 0x6c65_746e);
    if !intel || v.eax < 6 {
        return None;
    }
    let (c1, c5, c6) = (__cpuid(1), __cpuid(5), __cpuid(6));
    let steady_clock = __cpuid(0x8000_0000).eax >= 0x8000_0007 && __cpuid(0x8000_0007).edx & (1 << 8) != 0;
    // MONITOR/MWAIT with hints, and "an interrupt wakes it even while interrupts are off";
    // not in a virtual machine (the host looks after its cores); the local timer keeps
    // running in deep states (ARAT) and so does the time-stamp counter.
    if c1.ecx & (1 << 3) == 0 || c1.ecx & (1 << 31) != 0 || c5.ecx & 3 != 3 || c6.eax & (1 << 2) == 0 || !steady_clock {
        return None;
    }
    // CPUID 5's EDX: how many variants of each state there are, four bits a state, the
    // lightest (C1) in bits 4 to 7. Up to the third (C6 on Core processors): deeper ones
    // save little more and have been troublesome on some models.
    let state = (2..=3u32).rev().find(|k| (c5.edx >> (4 * k)) & 0xF != 0)?;
    Some(((state - 1) << 4, c5.edx))
}

/// Switch deep idle on (with the hint from `deep_idle_hint`) or off.
pub fn set_deep_idle(hint: Option<u32>) {
    DEEP_IDLE.store(hint.map_or(u64::MAX, |h| h as u64), Relaxed);
}

/// The hint for MWAIT on an idle core: the deep one when that's on, else the lightest.
pub fn idle_hint() -> u32 {
    match DEEP_IDLE.load(Relaxed) {
        u64::MAX => 0,
        h => h as u32,
    }
}

/// The first core with nothing to do: sleep until an interrupt comes. Call with interrupts
/// held off (so none slips in between the caller's last look and the sleep); they are on
/// again when this returns.
pub fn idle() {
    let hint = DEEP_IDLE.load(Relaxed);
    if hint == u64::MAX {
        return crate::interrupts::cpu_irq::enable_and_hlt();
    }
    static WORD: AtomicU64 = AtomicU64::new(0);
    unsafe {
        core::arch::asm!("monitor", in("rax") &WORD as *const AtomicU64 as usize, in("ecx") 0, in("edx") 0, options(nostack));
        // ECX bit 0: an interrupt that's waiting ends the sleep though they're held off;
        // it's taken as soon as they're let in again.
        core::arch::asm!("mwait", "sti", in("eax") hint as u32, in("ecx") 1, options(nostack));
    }
}

/// The processor's own count, which runs from the moment the PC is switched on (divide by
/// `tsc_per_us` once that's known). Works from Solon's first instruction.
pub fn raw_clock() -> u64 {
    tsc()
}

fn cpuid(leaf: u32) -> (u32, u32, u32, u32) {
    let r = __cpuid(leaf);
    (r.eax, r.ebx, r.ecx, r.edx)
}

fn cpuid_sub(leaf: u32, sub: u32) -> (u32, u32, u32, u32) {
    let r = __cpuid_count(leaf, sub);
    (r.eax, r.ebx, r.ecx, r.edx)
}

/// An SMN register (AMD Zen): through the root complex's index/data pair.
fn smn(addr: u32) -> u32 {
    crate::pci::write32(0, 0, 0, 0x60, addr);
    crate::pci::read32(0, 0, 0, 0x64)
}

/// The cores' APIC IDs (from Limine), for counting cores and threads.
static APIC_IDS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Tell the processor description which cores there are (before it's first asked for).
pub fn set_apic_ids(ids: Vec<u32>) {
    *APIC_IDS.lock() = ids;
}

/// Each core's (x2)APIC ID and kind as it noted it when it started (hybrid processors:
/// CPUID 0x1A's core type: 0x40 performance, 0x20 efficiency).
static CORE_KINDS: Mutex<Vec<(u32, u8)>> = Mutex::new(Vec::new());

/// Called by each core as it starts: note what kind of core it is. Returns true for an
/// efficiency core (hybrid Intel processors).
pub fn note_core() -> bool {
    let id = if cpuid(0).0 >= 0xb { cpuid_sub(0xb, 0).3 } else { cpuid(1).1 >> 24 };
    let hybrid = cpuid(0).0 >= 0x1a && cpuid_sub(7, 0).3 & (1 << 15) != 0;
    let kind = if hybrid { (cpuid(0x1a).0 >> 24) as u8 } else { 0 };
    let mut k = CORE_KINDS.lock();
    if !k.iter().any(|&(i, _)| i == id) {
        k.push((id, kind));
    }
    kind == 0x20
}

/// How many bits of an APIC ID number the threads within a core (CPUID leaf 0xB).
fn smt_shift() -> u32 {
    if cpuid(0).0 >= 0xb && cpuid_sub(0xb, 0).1 & 0xffff != 0 {
        cpuid_sub(0xb, 0).0 & 0x1f
    } else {
        0
    }
}

/// Hybrid processors: (performance cores, efficiency cores), once every core has noted itself.
pub fn core_kinds() -> Option<(u32, u32)> {
    let k = CORE_KINDS.lock();
    if !k.iter().any(|&(_, t)| t == 0x20) {
        return None;
    }
    let shift = smt_shift();
    let count = |want: u8| {
        let mut cores: Vec<u32> = k.iter().filter(|&&(_, t)| t == want).map(|&(id, _)| id >> shift).collect();
        cores.sort_unstable();
        cores.dedup();
        cores.len() as u32
    };
    Some((count(0x40), count(0x20)))
}

fn probe() -> Info {
    let (max, b, c, d) = cpuid(0);
    let mut vendor = String::new();
    for r in [b, d, c] {
        for k in 0..4 {
            vendor.push(((r >> (k * 8)) & 0xff) as u8 as char);
        }
    }
    let (sig, ebx1, _, _) = cpuid(1);
    let base_family = (sig >> 8) & 0xf;
    let family = if base_family == 0xf { base_family + ((sig >> 20) & 0xff) } else { base_family };
    let model = if base_family >= 0x6 { ((sig >> 4) & 0xf) | ((sig >> 12) & 0xf0) } else { (sig >> 4) & 0xf };
    let stepping = sig & 0xf;
    let max_ext = cpuid(0x8000_0000).0;
    let mut brand = String::new();
    if max_ext >= 0x8000_0004 {
        for leaf in 0x8000_0002..=0x8000_0004 {
            let (a, b, c, d) = cpuid(leaf);
            for r in [a, b, c, d] {
                for k in 0..4 {
                    let ch = ((r >> (k * 8)) & 0xff) as u8;
                    if ch != 0 {
                        brand.push(ch as char);
                    }
                }
            }
        }
    }
    let brand = String::from(brand.trim());
    let amd = vendor == "AuthenticAMD" || vendor == "HygonGenuine";
    // Threads and cores.
    let mut threads = ((ebx1 >> 16) & 0xff).max(1);
    let mut per_core = 1;
    if amd && max_ext >= 0x8000_0008 {
        threads = (cpuid(0x8000_0008).2 & 0xff) + 1;
        if max_ext >= 0x8000_001e {
            per_core = ((cpuid(0x8000_001e).1 >> 8) & 0xff) + 1;
        }
    } else if !amd && max >= 0xb {
        let smt = cpuid_sub(0xb, 0).1 & 0xffff;
        let pkg = cpuid_sub(0xb, 1).1 & 0xffff;
        if smt > 0 && pkg > 0 {
            threads = pkg;
            per_core = smt;
        }
    }
    let mut cores = (threads / per_core.max(1)).max(1);
    // From the cores' APIC IDs, where Limine listed them: threads, and cores (the IDs that
    // differ only in their thread bits are one core). Right for hybrid processors too.
    {
        let ids = APIC_IDS.lock();
        if ids.len() > 1 {
            let shift = smt_shift();
            let mut c: Vec<u32> = ids.iter().map(|&id| id >> shift).collect();
            c.sort_unstable();
            c.dedup();
            threads = ids.len() as u32;
            cores = c.len() as u32;
        }
    }
    let tsc_mhz = (tsc_per_us() as u32).max(1);
    let intel = vendor == "GenuineIntel";
    let hybrid = intel && max >= 0x1a && cpuid_sub(7, 0).3 & (1 << 15) != 0;
    // Intel: TjMax, then the package temperature (if the processor has the package thermal
    // registers, CPUID 6 EAX bit 6) or this core's (bit 0).
    let intel_temp = if intel && max >= 6 {
        let eax6 = cpuid(6).0;
        let tjmax = rdmsr_safe(0x1a2).map(|v| ((v >> 16) & 0xff) as u32).filter(|&t| (60..=130).contains(&t)).unwrap_or(100);
        if eax6 & (1 << 6) != 0 && rdmsr_safe(0x1b1).is_some() {
            Some((0x1b1, tjmax))
        } else if eax6 & 1 != 0 && rdmsr_safe(0x19c).is_some() {
            Some((0x19c, tjmax))
        } else {
            None
        }
    } else {
        None
    };
    // The base and top boost clocks: Intel's ratios (100 MHz each), or CPUID leaf 0x16.
    let (mut base_mhz, mut boost_mhz) = (None, None);
    if intel {
        base_mhz = rdmsr_safe(0xce).map(|v| ((v >> 8) & 0xff) as u32 * 100).filter(|&m| m >= 400);
        boost_mhz = rdmsr_safe(0x1ad).map(|v| (v & 0xff) as u32 * 100).filter(|&m| m >= 400);
        if max >= 0x16 {
            let (a, b, _, _) = cpuid(0x16);
            base_mhz = base_mhz.or(Some(a & 0xffff).filter(|&m| m >= 400));
            boost_mhz = boost_mhz.or(Some(b & 0xffff).filter(|&m| m >= 400));
        }
    }
    // P-states (AMD family 17h+: clock = FID / DID x 200 MHz).
    let zen = amd && family >= 0x17;
    let mut pstates = Vec::new();
    // Before Ryzen (families 10h, 11h, 15h, 16h): 100 MHz x (FID + 16, or + 8 on family 11h)
    // halved DID times.
    if amd && matches!(family, 0x10 | 0x11 | 0x15 | 0x16) {
        for n in 0..5 {
            if let Some(v) = rdmsr_safe(0xc001_0064 + n) {
                let (fid, did) = ((v & 0x3f) as u32, ((v >> 6) & 7) as u32);
                let mhz = (100 * (fid + if family == 0x11 { 8 } else { 16 })) >> did;
                if v >> 63 != 0 && did <= 4 && mhz >= 400 && !pstates.contains(&mhz) {
                    pstates.push(mhz);
                }
            }
        }
        pstates.sort_unstable_by(|a, b| b.cmp(a));
        base_mhz = pstates.first().copied();
    }
    if zen {
        for n in 0..8 {
            if let Some(v) = rdmsr_safe(0xc001_0064 + n) {
                let (fid, did) = ((v & 0xff) as u32, ((v >> 8) & 0x3f) as u32);
                if v >> 63 != 0 && did != 0 {
                    let mhz = fid * 200 / did;
                    if mhz > 0 && !pstates.contains(&mhz) {
                        pstates.push(mhz);
                    }
                }
            }
        }
        pstates.sort_unstable_by(|a, b| b.cmp(a));
    }
    let aperf = max >= 6 && cpuid(6).2 & 1 != 0 && rdmsr_safe(0xe8).is_some() && rdmsr_safe(0xe7).is_some();
    // The package energy counter: AMD's (Zen) or Intel's RAPL; the same unit layout.
    let (unit_msr, energy_msr) = if zen { (0xc001_0299, 0xc001_029b) } else if intel { (0x606, 0x611) } else { (0, 0) };
    let esu = if unit_msr != 0 { rdmsr_safe(unit_msr).filter(|_| rdmsr_safe(energy_msr).is_some()).map(|v| ((v >> 8) & 0x1f) as u32) } else { None };
    // Temperatures: the root complex must be AMD's.
    let rc_amd = crate::pci::read32(0, 0, 0, 0) & 0xffff == 0x1022;
    // Where the chiplet temperatures are, and how many chiplets there can be (k10temp:
    // registers past the last chiplet hold other things, some with the "valid" bit set).
    let (ccd_offset, ccd_max) = match (family, model) {
        (0x17, 0x01 | 0x08 | 0x11 | 0x18) => (0x154, 4),
        (0x17, 0x31 | 0x47 | 0x60 | 0x68 | 0x71) => (0x154, 8),
        (0x17, 0xa0..=0xaf) => (0x300, 8),
        (0x19, 0x00..=0x01 | 0x08 | 0x21 | 0x50..=0x5f) => (0x154, 8),
        (0x19, 0x40..=0x4f) => (0x300, 8),
        (0x19, 0x10..=0x1f | 0xa0..=0xaf) => (0x300, 12),
        (0x19, 0x60..=0x7f) => (0x308, 8),
        (0x1a, 0x00..=0x1f) => (0x1f0, 16),
        (0x1a, 0x40..=0x4f) => (0x308, 8),
        _ => (0, 0),
    };
    let zen_temps = zen && rc_amd;
    let mut ccds = Vec::new();
    if zen_temps && ccd_offset != 0 {
        for i in 0..ccd_max {
            let v = smn(0x59800 + ccd_offset + i * 4);
            // Valid bit, not an all-ones error read, and a temperature a chiplet could have.
            let t = (v & 0x7ff) as i32 * 125 - 49000;
            if v != 0xffff_ffff && v & (1 << 11) != 0 && (0..=125_000).contains(&t) {
                ccds.push(i);
            }
        }
    }
    let tctl_offset = [("Ryzen 5 1600X", 20000), ("Ryzen 7 1700X", 20000), ("Ryzen 7 1800X", 20000), ("Ryzen 7 2700X", 10000), ("Threadripper 19", 27000), ("Threadripper 29", 27000)]
        .iter()
        .find(|(n, _)| family == 0x17 && brand.contains(n))
        .map(|&(_, o)| o)
        .unwrap_or(0);
    if zen && !pstates.is_empty() {
        base_mhz = pstates.first().copied();
    }
    // Processors from before Ryzen, and VIA's and Zhaoxin's.
    let old_temp = if amd && (0x10..=0x16).contains(&family) {
        // The processor's own device must be there, and AMD's.
        let own = crate::pci::read32(0, 0x18, 3, 0) & 0xffff == 0x1022;
        // Erratum 319: the sensor of socket F and AM2+ processors can't be trusted (k10temp
        // tells them apart the same way: the package type, DDR3 memory, the model).
        let erratum_319 = family == 0x10 && {
            let package = cpuid(0x8000_0001).1 >> 28;
            let ddr3 = crate::pci::read32(0, 0x18, 2, 0x94) & (1 << 8) != 0;
            package == 0 || (package == 1 && !ddr3 && (model < 4 || (model == 4 && stepping <= 2)))
        };
        if !own || erratum_319 {
            None
        } else if family == 0x15 && matches!(model & 0xf0, 0x60 | 0x70) {
            Some(OldTemp::AmdIndexed)
        } else {
            Some(OldTemp::AmdPci)
        }
    } else if vendor == "CentaurHauls" || vendor == "  Shanghai  " {
        match (family, model) {
            (7, _) | (6, 0xf) => Some(OldTemp::Via(0x1423)),
            (6, 0xa | 0xd) => Some(OldTemp::Via(0x1169)),
            _ => None,
        }
    } else {
        None
    }
    .filter(|&w| read_old_temp(w).is_some());
    Info { vendor, brand, family, model, stepping, cores, threads, tsc_mhz, pstates, zen: zen_temps, intel, intel_temp, energy_msr, base_mhz, boost_mhz, hybrid, ccd_offset, ccds, aperf, esu, tctl_offset, old_temp }
}

/// Readings at one moment.
#[derive(Clone, Default)]
pub struct Sample {
    /// The average clock while busy since the last sample (MHz).
    pub mhz: Option<u32>,
    /// The control temperature (Tctl, adjusted to the real one) and each chiplet's, in
    /// milli-degrees Celsius.
    pub temp: Option<i32>,
    pub ccd: Vec<(u32, i32)>,
    /// Package power since the last sample (milliwatts).
    pub mw: Option<u32>,
}

struct Last {
    tsc: u64,
    aperf: u64,
    mperf: u64,
    energy: u64,
}

static LAST: Mutex<Option<Last>> = Mutex::new(None);

/// Read the sensors. Clock and power are averages since the previous call (the first call
/// only starts the counters).
pub fn sample() -> Sample {
    let i = info();
    let mut s = Sample::default();
    if i.zen {
        let v = smn(0x59800);
        let mut t = ((v >> 21) & 0x7ff) as i32 * 125;
        if v & (1 << 19) != 0 || (v >> 16) & 3 == 3 {
            t -= 49000;
        }
        s.temp = Some(t - i.tctl_offset);
        for &c in &i.ccds {
            let v = smn(0x59800 + i.ccd_offset + c * 4);
            s.ccd.push((c, (v & 0x7ff) as i32 * 125 - 49000));
        }
    }
    if let Some(which) = i.old_temp {
        s.temp = read_old_temp(which);
    }
    // Intel: degrees below TjMax (bits 22:16; the core register has a "valid" bit 31).
    if let Some((msr, tjmax)) = i.intel_temp {
        if let Some(v) = rdmsr_safe(msr) {
            if msr == 0x1b1 || v & (1 << 31) != 0 {
                s.temp = Some((tjmax as i32 - ((v >> 16) & 0x7f) as i32) * 1000);
            }
        }
    }
    let tsc = unsafe { _rdtsc() };
    let (aperf, mperf) = if i.aperf { (rdmsr_safe(0xe8).unwrap_or(0), rdmsr_safe(0xe7).unwrap_or(0)) } else { (0, 0) };
    let energy = if i.esu.is_some() { rdmsr_safe(i.energy_msr).unwrap_or(0) & 0xffff_ffff } else { 0 };
    let mut last = LAST.lock();
    if let Some(l) = last.as_ref() {
        let (da, dm) = (aperf.wrapping_sub(l.aperf), mperf.wrapping_sub(l.mperf));
        if i.aperf && dm > 0 {
            s.mhz = Some((i.tsc_mhz as u64 * da / dm) as u32);
        }
        let dt = tsc.wrapping_sub(l.tsc);
        if let (Some(esu), true) = (i.esu, dt > 0) {
            let de = energy.wrapping_sub(l.energy) & 0xffff_ffff;
            // joules = de / 2^esu; seconds = dt / (tsc_mhz * 1e6); milliwatts = joules / s * 1000
            let us = dt / (i.tsc_mhz as u64).max(1);
            // (A counter that doesn't move isn't counting: some emulators answer with zeros.)
            if us > 0 && de > 0 {
                s.mw = Some(((de as u128 * 1_000_000_000 / us as u128) >> esu) as u32);
            }
        }
    }
    *last = Some(Last { tsc, aperf, mperf, energy });
    s
}

/// For the log, on Intel processors: how deeply the first core and the whole package slept
/// since the last call, from the processor's own residency counters (they count at the
/// time-stamp counter's rate: core C3, C6, C7 in MSRs 0x3FC to 0x3FE; package C2, C3, C6, C7 in
/// 0x60D and 0x3F8 to 0x3FA), and the share of the time this core was awake (MPERF). The
/// package only sleeps deeply when every core and the graphics do: this says whether it does.
pub fn idle_report() -> Option<String> {
    const MSRS: [u32; 8] = [0xE7, 0x3FC, 0x3FD, 0x3FE, 0x60D, 0x3F8, 0x3F9, 0x3FA];
    static BEFORE: Mutex<Option<(u64, [u64; 8])>> = Mutex::new(None);
    if !info().intel {
        return None;
    }
    let tsc = unsafe { _rdtsc() };
    let mut now = [0u64; 8];
    let mut any = false;
    for (v, &m) in now.iter_mut().zip(&MSRS) {
        if let Some(x) = rdmsr_safe(m) {
            *v = x;
            any |= m != 0xE7;
        }
    }
    if !any {
        return None;
    }
    let before = BEFORE.lock().replace((tsc, now));
    let (t0, was) = before?;
    let dt = tsc.wrapping_sub(t0).max(1);
    // Tenths of a percent of the time.
    let share = |k: usize| now[k].wrapping_sub(was[k]).saturating_mul(1000) / dt;
    let pc = |v: u64| format!("{}.{}%", v / 10, v % 10);
    Some(format!(
        "this core awake {}, asleep in C3 {} C6 {} C7 {}; the package asleep in C2 {} C3 {} C6 {} C7 {}",
        pc(share(0)),
        pc(share(1)),
        pc(share(2)),
        pc(share(3)),
        pc(share(4)),
        pc(share(5)),
        pc(share(6)),
        pc(share(7))
    ))
}

/// The latest readings, sampled at most once a second (screens that redraw often get the
/// same numbers, and averages over a useful stretch).
pub fn latest() -> Sample {
    static CACHE: Mutex<Option<(u64, Sample)>> = Mutex::new(None);
    let now = crate::interrupts::TICKS.load(Relaxed);
    let mut c = CACHE.lock();
    match c.as_ref() {
        Some((at, s)) if now < at + crate::interrupts::HZ => s.clone(),
        _ => {
            let s = sample();
            *c = Some((now, s.clone()));
            s
        }
    }
}

/// A sample in words, for the log.
pub fn describe_sample(s: &Sample) -> String {
    let mut parts = Vec::new();
    if let Some(m) = s.mhz {
        parts.push(format!("{} MHz", m));
    }
    if let Some(t) = s.temp {
        let what = match info().old_temp {
            Some(OldTemp::Via(_)) => "processor",
            _ if info().intel => "package",
            _ => "Tctl",
        };
        parts.push(format!("{} {}", what, celsius(t)));
    }
    for &(c, t) in &s.ccd {
        parts.push(format!("chiplet {} {}", c + 1, celsius(t)));
    }
    if let Some(mw) = s.mw {
        parts.push(format!("package {}.{} W", mw / 1000, mw % 1000 / 100));
    }
    if parts.is_empty() {
        String::from("no sensors this Solon can read")
    } else {
        parts.join(", ")
    }
}

/// Degrees with one decimal, from milli-degrees.
pub fn celsius(mc: i32) -> String {
    let t = (mc + if mc >= 0 { 50 } else { -50 }) / 100;
    format!("{}.{} \u{b0}C", t / 10, (t % 10).abs())
}

/// One line for the log.
pub fn describe() -> String {
    let i = info();
    format!(
        "{} ({}, family {:#x} model {:#x} stepping {}), {} cores, {} threads, time-stamp counter {} MHz{}{}{}{}{}",
        if i.brand.is_empty() { "unnamed processor" } else { &i.brand },
        i.vendor, i.family, i.model, i.stepping, i.cores, i.threads, i.tsc_mhz,
        if i.pstates.is_empty() { String::new() } else { format!(", P-states {:?} MHz", i.pstates) },
        match (i.base_mhz, i.boost_mhz) {
            (Some(b), Some(t)) => format!(", base {} MHz, boost to {} MHz", b, t),
            (Some(b), None) => format!(", base {} MHz", b),
            _ => String::new(),
        },
        match i.intel_temp {
            Some((0x1b1, tj)) => format!(", package temperature (TjMax {} \u{b0}C)", tj),
            Some((_, tj)) => format!(", core temperature (TjMax {} \u{b0}C)", tj),
            None => String::new(),
        },
        match i.old_temp {
            Some(OldTemp::AmdPci) => ", temperature from its own device (00:18.3)",
            Some(OldTemp::AmdIndexed) => ", temperature through the root device",
            Some(OldTemp::Via(_)) => ", temperature from its own register",
            None => "",
        },
        if i.hybrid { ", hybrid (performance and efficiency cores)" } else { "" }
    )
}
