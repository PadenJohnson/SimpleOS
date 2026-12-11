//! The processor's speed, chosen by Theos instead of left where the firmware set it.
//!
//! A processor can run at several clock speeds, each at its own voltage: slower costs less
//! energy for the same work (the energy goes with the voltage squared), faster finishes
//! sooner, and above its rated speed there's a boost for as long as heat allows. The firmware
//! starts every core at one speed (usually the rated one: never slower, and never boosted),
//! and until now Theos left it there. Four ways of doing better, by processor:
//!
//! - **Intel, Skylake (2015) and newer: "hardware P-states" (HWP).** The processor picks the
//!   speed itself, many times a second, from what it sees its cores doing; Theos switches that
//!   on (IA32_PM_ENABLE), gives it the whole range each core has (IA32_HWP_CAPABILITIES into
//!   IA32_HWP_REQUEST) and says how to lean between speed and saving (the energy-performance
//!   preference: balanced on mains power, towards saving on the battery).
//! - **Intel, Nehalem to Broadwell (2008-2015; the Latitude E6530's Ivy Bridge): ratios.**
//!   Theos asks for a clock ratio itself (IA32_PERF_CTL), between the lowest the processor
//!   offers and its boost (MSR_PLATFORM_INFO, MSR_TURBO_RATIO_LIMIT). The first core's is
//!   worked out every hundredth of a second from how busy it was, the way Linux's
//!   intel_pstate does it: one and a quarter times the top ratio times the share of the time
//!   it wasn't idle, and half-way up to the ratio it really ran at if that was higher. A key,
//!   a click or the mouse moving asks for the top at once (the work that follows shouldn't
//!   wait for the next measurement). The other cores ask for the top whenever they have work
//!   (they sleep the moment they have none, and a sleeping core has no say: these processors
//!   run all their cores at the fastest speed any awake one asks for). On the battery the top
//!   is the rated speed, without the boost.
//! - **AMD, Zen 3 (2020) and newer with CPPC:** as Intel's HWP (the processor picks, between
//!   the limits and by the preference Theos gives: MSR_AMD_CPPC_ENABLE, _CAP1, _REQ).
//! - **Older AMD (Phenom II to Zen 2): P-states.** The few speeds the processor lists
//!   (MSR C0010064 on), chosen by index (MSR C0010062): the first core's by how busy it was,
//!   the others the fastest while they work and the slowest before they sleep (each AMD core
//!   has its own speed, and the voltage follows the fastest).
//!
//! Only on processors whose time-stamp counter runs at one rate whatever the speed (Theos
//! keeps time by it). Every register is written through `wrmsr_safe`, so a processor (or an
//! emulator) that refuses one is simply left as it was; what was found, asked for and measured
//! goes to the log (`speed: ...`). Boot option "nospeedcontrol": the firmware's speed, as
//! before.

use alloc::string::String;

#[cfg(target_arch = "x86_64")]
pub use pc::*;

#[cfg(not(target_arch = "x86_64"))]
mod other {
    use super::String;
    pub fn init(_boot_words: &str) {}
    pub fn turn() {}
    pub fn hurry() {}
    pub fn set_battery(_on: bool) {}
    pub fn after_sleep() {}
    pub fn worker_awake(_seen: &mut u64) {}
    pub fn worker_sleeping() {}
    pub fn summary() -> Option<String> {
        None
    }
    pub fn choices() -> Option<String> {
        None
    }
}
#[cfg(not(target_arch = "x86_64"))]
pub use other::*;

#[cfg(target_arch = "x86_64")]
mod pc {
    use super::String;
    use alloc::format;
    use core::arch::x86_64::{__cpuid, _rdtsc};
    use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
    use spin::{Mutex, Once};

    use crate::interrupts::{rdmsr_safe, wrmsr_safe};

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Kind {
        /// Intel hardware P-states; whether the energy-performance preference is there.
        Hwp { epp: bool },
        /// Intel clock ratios through IA32_PERF_CTL.
        Ratio,
        /// AMD CPPC through its own registers.
        Cppc,
        /// AMD P-states by index.
        States,
    }

    struct Speed {
        kind: Kind,
        /// Ratio: the lowest ratio, the rated one and the boost's. States: 0, 0 and the
        /// slowest state's index.
        min: u32,
        plain: u32,
        top: u32,
        /// Ratio: what one step of ratio is, in kHz (100 MHz from Sandy Bridge on, 133 before).
        step_khz: u32,
    }

    static SPEED: Once<Option<Speed>> = Once::new();
    /// Running on the battery (the policy leans towards saving).
    static BATTERY: AtomicBool = AtomicBool::new(false);
    /// Counts changes of policy: a core applies the policy again when it sees a new count.
    static POLICY: AtomicU64 = AtomicU64::new(1);
    /// Until when (microseconds) the first core asks for the top speed whatever its load.
    static HURRY_UNTIL: AtomicU64 = AtomicU64::new(0);

    /// The first core's measurements for its next choice.
    struct Gov {
        us: u64,
        tsc: u64,
        aperf: u64,
        mperf: u64,
        /// What it last asked for (a ratio, or a state's index).
        asked: u32,
        seen: u64,
        /// Choices made, and how many asked for the lowest and for the top (for the log).
        choices: u64,
        lowest: u64,
        highest: u64,
    }
    static GOV: Mutex<Gov> = Mutex::new(Gov { us: 0, tsc: 0, aperf: 0, mperf: 0, asked: u32::MAX, seen: 0, choices: 0, lowest: 0, highest: 0 });

    fn speed() -> Option<&'static Speed> {
        SPEED.get().and_then(|s| s.as_ref())
    }

    fn rd(msr: u32) -> u64 {
        rdmsr_safe(msr).unwrap_or(0)
    }

    /// A register known to be there (found at start), read and written without the probing
    /// `rdmsr_safe` does: for what's done many times a second.
    fn fast_rd(msr: u32) -> u64 {
        unsafe { x86_64::registers::model_specific::Msr::new(msr).read() }
    }
    fn fast_wr(msr: u32, v: u64) {
        unsafe { x86_64::registers::model_specific::Msr::new(msr).write(v) }
    }

    /// The top this core may ask for now: the boost on mains power, the rated speed on the
    /// battery (ratios).
    fn limit(s: &Speed) -> u32 {
        if BATTERY.load(Relaxed) { s.plain } else { s.top }
    }

    /// The energy-performance preference (0 all speed, 255 all saving): Linux's
    /// "balance_performance" on mains power, "balance_power" on the battery.
    fn preference() -> u64 {
        if BATTERY.load(Relaxed) { 0xC0 } else { 0x80 }
    }

    /// This core's part of the policy, for the kinds where the processor chooses for itself
    /// (HWP, CPPC) or a core just asks for the top (ratios on a working core). True if the
    /// processor took it.
    fn apply_here(s: &Speed) -> bool {
        match s.kind {
            Kind::Hwp { epp } => {
                // (Each core has its own range: on hybrid processors they differ.)
                let caps = rd(0x771);
                let (highest, lowest) = (caps & 0xFF, (caps >> 24) & 0xFF);
                if highest == 0 || lowest > highest {
                    return false;
                }
                wrmsr_safe(0x774, lowest | highest << 8 | if epp { preference() << 24 } else { 0 })
            }
            Kind::Cppc => {
                if !wrmsr_safe(0xC001_02B1, 1) {
                    return false;
                }
                let caps = rd(0xC001_02B0);
                let (highest, nonlinear) = ((caps >> 24) & 0xFF, (caps >> 8) & 0xFF);
                if highest == 0 || nonlinear == 0 || nonlinear > highest {
                    return false;
                }
                wrmsr_safe(0xC001_02B3, highest | nonlinear << 8 | preference() << 24)
            }
            Kind::Ratio => {
                ask_ratio(limit(s));
                true
            }
            Kind::States => {
                fast_wr(0xC001_0062, 0);
                true
            }
        }
    }

    /// Ask for a clock ratio (bit 32 set would forbid the boost: left clear, the ratio says).
    fn ask_ratio(ratio: u32) {
        fast_wr(0x199, (ratio as u64 & 0xFF) << 8)
    }

    /// The speed this core runs at while spinning for two milliseconds (MHz, from the APERF
    /// and MPERF counters), after a millisecond for a change to settle.
    fn measured_mhz() -> u32 {
        let spin = |us: u64| {
            let end = crate::cpu::now_us() + us;
            while crate::cpu::now_us() < end {
                core::hint::spin_loop();
            }
        };
        spin(1000);
        let (a0, m0) = (fast_rd(0xE8), fast_rd(0xE7));
        spin(2000);
        let (da, dm) = (fast_rd(0xE8).wrapping_sub(a0), fast_rd(0xE7).wrapping_sub(m0));
        if dm == 0 { 0 } else { (crate::cpu::info().tsc_mhz as u64 * da / dm) as u32 }
    }

    /// Find how this processor's speed is set, take it over and say so in the log.
    pub fn init(boot_words: &str) {
        SPEED.call_once(|| find(boot_words));
        if speed().is_some() {
            let mut g = GOV.lock();
            g.us = crate::cpu::now_us();
            g.tsc = unsafe { _rdtsc() };
            g.aperf = rd(0xE8);
            g.mperf = rd(0xE7);
            g.seen = POLICY.load(Relaxed);
        }
    }

    fn find(boot_words: &str) -> Option<Speed> {
        if boot_words.split_whitespace().any(|w| w == "nospeedcontrol") {
            kprintln!("speed: left to the firmware (boot option nospeedcontrol)");
            return None;
        }
        let info = crate::cpu::info();
        let c1 = __cpuid(1);
        if c1.ecx & (1 << 31) != 0 {
            // (A virtual machine: the host sets its processor's speed.)
            return None;
        }
        let steady = __cpuid(0x8000_0000).eax >= 0x8000_0007 && __cpuid(0x8000_0007).edx & (1 << 8) != 0;
        if !steady {
            kprintln!("speed: left to the firmware (this processor's time-stamp counter changes rate with its speed, and Theos keeps time by it)");
            return None;
        }
        let c6 = if __cpuid(0).eax >= 6 { __cpuid(6) } else { __cpuid(0x8000_0000) };
        if info.intel && __cpuid(0).eax >= 6 && c6.eax & (1 << 7) != 0 {
            // Hardware P-states.
            let was_on = rd(0x770) & 1 != 0;
            if !was_on && !wrmsr_safe(0x770, 1) {
                kprintln!("speed: the processor has hardware P-states but wouldn't switch them on; left to the firmware");
                return None;
            }
            let s = Speed { kind: Kind::Hwp { epp: c6.eax & (1 << 10) != 0 }, min: 0, plain: 0, top: 0, step_khz: 0 };
            let caps = rd(0x771);
            if !apply_here(&s) {
                kprintln!("speed: the processor didn't take Theos's hardware P-state request (capabilities {:#x}); left as it was", caps);
                return None;
            }
            kprintln!(
                "speed: the processor picks its own (Intel hardware P-states{}): levels {} to {} (rated {}, most efficient {}), preference {:#x}{}; request now {:#x}",
                if was_on { ", already on" } else { ", switched on" },
                (caps >> 24) & 0xFF,
                caps & 0xFF,
                (caps >> 8) & 0xFF,
                (caps >> 16) & 0xFF,
                preference(),
                if c6.eax & (1 << 10) != 0 { "" } else { " (not offered: left out)" },
                rd(0x774)
            );
            return Some(s);
        }
        if info.intel {
            return find_ratio(info, c1.ecx, c6.eax);
        }
        if info.vendor.contains("AMD") || info.vendor.contains("Hygon") {
            let e8 = if __cpuid(0x8000_0000).eax >= 0x8000_0008 { __cpuid(0x8000_0008).ebx } else { 0 };
            if e8 & (1 << 27) != 0 {
                let s = Speed { kind: Kind::Cppc, min: 0, plain: 0, top: 0, step_khz: 0 };
                let before = rd(0xC001_02B3);
                if apply_here(&s) {
                    let caps = rd(0xC001_02B0);
                    kprintln!(
                        "speed: the processor picks its own (AMD CPPC switched on): levels {} to {} (rated {}, lowest worth using {}), preference {:#x}; request {:#x} (was {:#x})",
                        caps & 0xFF,
                        (caps >> 24) & 0xFF,
                        (caps >> 16) & 0xFF,
                        (caps >> 8) & 0xFF,
                        preference(),
                        rd(0xC001_02B3),
                        before
                    );
                    return Some(s);
                }
                kprintln!("speed: the processor has CPPC but didn't take Theos's request (capabilities {:#x}); trying its P-states", rd(0xC001_02B0));
            }
            // P-states by index: hardware P-state control, and more than one state.
            let hw = __cpuid(0x8000_0007).edx & (1 << 7) != 0;
            let slowest = rdmsr_safe(0xC001_0061).map(|v| ((v >> 4) & 7) as u32).unwrap_or(0);
            let counters = rdmsr_safe(0xE7).is_some() && rdmsr_safe(0xE8).is_some();
            if hw && counters && slowest >= 1 && info.family >= 0x10 {
                let now = rd(0xC001_0063) & 7;
                if wrmsr_safe(0xC001_0062, now) {
                    kprintln!("speed: chosen by Theos among the processor's {} P-states ({:?} MHz; it was in state {})", slowest + 1, info.pstates, now);
                    return Some(Speed { kind: Kind::States, min: 0, plain: 0, top: slowest, step_khz: 0 });
                }
            }
        }
        kprintln!("speed: left to the firmware (no way of setting it that Theos knows on this processor)");
        None
    }

    /// Intel's clock ratios (Nehalem to Broadwell, and newer ones without hardware P-states).
    fn find_ratio(info: &crate::cpu::Info, c1_ecx: u32, c6_eax: u32) -> Option<Speed> {
        // Core processors from Nehalem on; not the Atoms whose ratios are kept elsewhere
        // (Bonnell, Silvermont, Airmont), nor Core 2 and older (voltage and ratio pairs from
        // the firmware's tables).
        let atom = matches!(info.model, 0x1C | 0x26 | 0x27 | 0x35 | 0x36 | 0x37 | 0x4A | 0x4D | 0x5A | 0x5D | 0x4C);
        if info.family != 6 || info.model < 0x1A || atom || c1_ecx & (1 << 7) == 0 {
            kprintln!("speed: left to the firmware (family {} model {:#x}: its ratios aren't set the way Theos knows)", info.family, info.model);
            return None;
        }
        let pi = rdmsr_safe(0xCE)?;
        // (The counters the choice is made from.)
        rdmsr_safe(0xE7)?;
        rdmsr_safe(0xE8)?;
        let (plain, min) = (((pi >> 8) & 0xFF) as u32, ((pi >> 40) & 0xFF) as u32);
        let misc = rd(0x1A0);
        // The boost: offered (CPUID), not switched off by the firmware, and above the rated ratio.
        let boost = c6_eax & (1 << 1) != 0 && misc & (1 << 38) == 0;
        let top = if boost { ((rd(0x1AD) & 0xFF) as u32).max(plain) } else { plain };
        let step_khz = if plain > 0 { info.tsc_mhz * 1000 / plain } else { 0 };
        if min == 0 || min > plain || !(90_000..=140_000).contains(&step_khz) {
            kprintln!("speed: left to the firmware (ratios {} to {} at {} kHz a step make no sense)", min, plain, step_khz);
            return None;
        }
        // Enhanced SpeedStep must be on (IA32_MISC_ENABLE bit 16; bit 20 locks it).
        if misc & (1 << 16) == 0 && (misc & (1 << 20) != 0 || !wrmsr_safe(0x1A0, misc | 1 << 16)) {
            kprintln!("speed: left to the firmware (it switched speed changes off and locked that)");
            return None;
        }
        let before = rd(0x199);
        let s = Speed { kind: Kind::Ratio, min, plain, top, step_khz };
        // Tried: the lowest ratio, then the top, measured each time. (Other cores busy at
        // this moment keep the speed up: the lower figure can read high.)
        if !wrmsr_safe(0x199, (min as u64) << 8) {
            kprintln!("speed: left to the firmware (the processor refused a ratio)");
            return None;
        }
        let (low_mhz, low_now) = (measured_mhz(), (rd(0x198) >> 8) & 0xFF);
        ask_ratio(top);
        let (top_mhz, top_now) = (measured_mhz(), (rd(0x198) >> 8) & 0xFF);
        kprintln!(
            "speed: chosen by Theos (Intel ratios {} to {}, boost to {}{}; {} kHz a step; the firmware had asked for {}): asked for {}, ran at {} MHz (ratio {}); asked for {}, ran at {} MHz (ratio {})",
            min,
            plain,
            top,
            if boost { "" } else { ": none" },
            step_khz,
            (before >> 8) & 0xFF,
            min,
            low_mhz,
            low_now,
            top,
            top_mhz,
            top_now
        );
        if top_mhz > 0 && low_mhz > 0 && top_mhz < low_mhz + low_mhz / 10 {
            kprintln!("speed: the speed didn't follow what was asked (the firmware may hold it, or other cores were busy); Theos goes on asking");
        }
        Some(s)
    }

    /// A key, a click, the mouse: the first core asks for the top speed for the next fifth of
    /// a second, whatever its load was.
    pub fn hurry() {
        let Some(s) = speed() else { return };
        if !matches!(s.kind, Kind::Ratio | Kind::States) {
            return;
        }
        let now = crate::cpu::now_us();
        let was = HURRY_UNTIL.swap(now + 200_000, Relaxed);
        if was < now {
            let mut g = GOV.lock();
            let want = if s.kind == Kind::Ratio { limit(s) } else { 0 };
            if g.asked != want {
                g.asked = want;
                if s.kind == Kind::Ratio {
                    ask_ratio(want);
                } else {
                    fast_wr(0xC001_0062, want as u64);
                }
            }
        }
    }

    /// After deep sleep (the processor forgot everything): switched on again where that's
    /// needed, and every core applies the policy afresh.
    pub fn after_sleep() {
        let Some(s) = speed() else { return };
        if matches!(s.kind, Kind::Hwp { .. }) {
            wrmsr_safe(0x770, 1);
        }
        POLICY.fetch_add(1, Relaxed);
    }

    /// The first core, each turn of the main loop: a change of policy applied; and where Theos
    /// chooses the speed, the next choice from how busy the core was since the last (at most
    /// every hundredth of a second).
    pub fn turn() {
        let Some(s) = speed() else { return };
        let mut g = GOV.lock();
        let policy = POLICY.load(Relaxed);
        if g.seen != policy {
            g.seen = policy;
            if matches!(s.kind, Kind::Hwp { .. } | Kind::Cppc) {
                apply_here(s);
            }
            g.asked = u32::MAX;
            (g.us, g.tsc, g.aperf, g.mperf) = (crate::cpu::now_us(), unsafe { _rdtsc() }, rd(0xE8), rd(0xE7));
        }
        if !matches!(s.kind, Kind::Ratio | Kind::States) {
            return;
        }
        let now = crate::cpu::now_us();
        if now < g.us + 10_000 {
            return;
        }
        let (tsc, aperf, mperf) = (unsafe { _rdtsc() }, fast_rd(0xE8), fast_rd(0xE7));
        let (dt, da, dm) = (tsc.wrapping_sub(g.tsc).max(1), aperf.wrapping_sub(g.aperf), mperf.wrapping_sub(g.mperf));
        (g.us, g.tsc, g.aperf, g.mperf) = (now, tsc, aperf, mperf);
        // The share of the time the core wasn't idle, in 1024ths.
        let busy = (dm.saturating_mul(1024) / dt).min(1024) as u32;
        let want = if s.kind == Kind::Ratio {
            let top = limit(s);
            let mut want = ((top + top / 4) * busy / 1024).clamp(s.min, top);
            // (Half-way up to what it really ran at, if that was more: steadier.)
            if dm > 0 {
                let ran = (da.saturating_mul(s.plain as u64) / dm).min(top as u64) as u32;
                if ran > want {
                    want += (ran - want) / 2;
                }
            }
            if now < HURRY_UNTIL.load(Relaxed) { top } else { want }
        } else {
            // States: index 0 the fastest. The slowest below a fifth busy, the fastest above
            // three fifths (or hurrying), in between by steps.
            let slowest = s.top;
            if now < HURRY_UNTIL.load(Relaxed) || busy >= 614 {
                0
            } else if busy <= 205 {
                slowest
            } else {
                slowest - (busy - 205) * slowest / 410
            }
        };
        g.choices += 1;
        let (low, high) = if s.kind == Kind::Ratio { (s.min, limit(s)) } else { (s.top, 0) };
        g.lowest += (want == low) as u64;
        g.highest += (want == high) as u64;
        if want != g.asked {
            g.asked = want;
            if s.kind == Kind::Ratio {
                ask_ratio(want);
            } else {
                fast_wr(0xC001_0062, want as u64);
            }
        }
    }

    /// Running on the battery or not: the policy leans accordingly, on every core as it next
    /// looks.
    pub fn set_battery(on: bool) {
        if BATTERY.swap(on, Relaxed) != on && speed().is_some() {
            POLICY.fetch_add(1, Relaxed);
            kprintln!("speed: {}", if on { "on the battery: leaning towards saving" } else { "on mains power: balanced" });
        }
    }

    /// A worker core with work to do (`seen`: the policy count it last applied): the policy
    /// applied if it changed; where each core's speed is its own to choose (AMD's P-states),
    /// the fastest while it works.
    pub fn worker_awake(seen: &mut u64) {
        let Some(s) = speed() else { return };
        let policy = POLICY.load(Relaxed);
        if s.kind == Kind::States {
            fast_wr(0xC001_0062, 0);
        } else if *seen != policy {
            apply_here(s);
        }
        *seen = policy;
    }

    /// A worker core about to sleep: AMD's P-states let go to the slowest (the voltage follows
    /// the fastest core).
    pub fn worker_sleeping() {
        if let Some(s) = speed() {
            if s.kind == Kind::States {
                fast_wr(0xC001_0062, s.top as u64);
            }
        }
    }

    /// One line for Settings: how the speed is set.
    pub fn summary() -> Option<String> {
        let s = speed()?;
        let mhz = |r: u32| r * s.step_khz / 1000;
        let leaning = if BATTERY.load(Relaxed) { "leaning towards saving on the battery" } else { "balanced" };
        Some(match s.kind {
            Kind::Hwp { .. } | Kind::Cppc => format!("The processor picks its own speed from moment to moment ({})", leaning),
            Kind::Ratio => format!("Theos sets the speed between {} and {} MHz by how busy the processor is", mhz(s.min), mhz(limit(s))),
            Kind::States => format!("Theos sets the speed among the processor's {} steps by how busy it is", s.top + 1),
        })
    }

    /// For the log, where Theos chooses the speed: how the first core's choices went since
    /// the last call.
    pub fn choices() -> Option<String> {
        let s = speed()?;
        if !matches!(s.kind, Kind::Ratio | Kind::States) {
            return None;
        }
        let mut g = GOV.lock();
        let (n, lo, hi) = (g.choices, g.lowest, g.highest);
        (g.choices, g.lowest, g.highest) = (0, 0, 0);
        Some(format!("{} choices of speed in the last minute: {}% the lowest, {}% the top", n, lo * 100 / n.max(1), hi * 100 / n.max(1)))
    }
}
