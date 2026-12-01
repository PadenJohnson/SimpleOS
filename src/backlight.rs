//! The brightness of a laptop's screen.
//!
//! On Intel graphics Solon sets the backlight's PWM duty cycle itself, in the registers Linux's
//! i915 driver uses: on Sandy Bridge and Ivy Bridge (2011-2012) the duty is in the processor's
//! BLC_PWM_CPU_CTL and the full scale in the chipset's BLC_PWM_PCH_CTL2; from Haswell to Kaby
//! Lake both halves of BLC_PWM_PCH_CTL2; from Cannon Point chipsets (2018) on, a frequency and
//! a duty register of their own. That's what works on modern Intel laptops, whose firmware's
//! brightness methods expect Intel's driver to do the work. Elsewhere (AMD, NVIDIA only) the
//! firmware's methods (`_BCM`, run by `aml.rs`) set it.

use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering::SeqCst};

const PCH_CTL2: u64 = 0xC8254;
const CPU_CTL: u64 = 0x48254;
const CNP_FREQ: u64 = 0xC8254;
const CNP_DUTY: u64 = 0xC8258;

/// The graphics registers (virtual address; 0: no native control) and how to use them.
static MMIO: AtomicU64 = AtomicU64::new(0);
static KIND: AtomicU32 = AtomicU32::new(0);
const SNB: u32 = 1;
const LPT: u32 = 2;
const CNP: u32 = 3;
/// The brightness before sleeping (per cent), plus one (0: not dimmed for sleep).
static BEFORE: AtomicU32 = AtomicU32::new(0);

fn r(off: u64) -> u32 {
    unsafe { read_volatile((MMIO.load(SeqCst) + off) as *const u32) }
}
fn w(off: u64, v: u32) {
    unsafe { write_volatile((MMIO.load(SeqCst) + off) as *mut u32, v) }
}

/// Find Intel graphics with a lit backlight.
pub fn init(devices: &[crate::pci::Device]) {
    let Some(d) = devices.iter().find(|d| d.vendor == 0x8086 && d.class == 0x03 && d.bus == 0 && d.dev == 2) else { return };
    let Some((bar, size)) = d.bar(0) else { return };
    if bar == 0 || size < 0xD0000 {
        return;
    }
    MMIO.store(crate::memory::map_mmio(bar, size.min(0x10_0000)), SeqCst);
    // Sandy Bridge and Ivy Bridge are 0x01xx; Ironlake 0x0042/0x0046.
    let old = d.device >> 8 == 0x01 || matches!(d.device, 0x0042 | 0x0046);
    let pch = r(PCH_CTL2);
    let kind = if old && pch >> 16 != 0 {
        SNB
    } else if pch >> 16 != 0 && (pch & 0xFFFF) <= pch >> 16 && !(r(CNP_DUTY) != 0 && r(CNP_DUTY) <= pch) {
        LPT
    } else if pch != 0 && r(CNP_DUTY) <= pch {
        CNP
    } else {
        0
    };
    KIND.store(kind, SeqCst);
    if kind == 0 {
        MMIO.store(0, SeqCst);
        kprintln!("backlight: Intel graphics {:04x}, but no backlight in its registers ({:#x})", d.device, pch);
        return;
    }
    kprintln!("backlight: Intel graphics {:04x}, {} registers, {}%", d.device, ["", "Sandy Bridge", "LPT", "CNP"][kind as usize], native_get().unwrap_or(0));
}

/// (duty, full scale)
fn native() -> Option<(u32, u32)> {
    match KIND.load(SeqCst) {
        SNB => Some((r(CPU_CTL) & 0xFFFF, r(PCH_CTL2) >> 16)),
        LPT => Some((r(PCH_CTL2) & 0xFFFF, r(PCH_CTL2) >> 16)),
        CNP => Some((r(CNP_DUTY), r(CNP_FREQ))),
        _ => None,
    }
    .filter(|&(_, max)| max > 0)
}

fn native_get() -> Option<u8> {
    let (duty, max) = native()?;
    Some((duty as u64 * 100 / max as u64).min(100) as u8)
}

fn native_set(percent: u8) {
    let Some((_, max)) = native() else { return };
    let duty = (max as u64 * percent as u64 / 100) as u32;
    match KIND.load(SeqCst) {
        SNB => w(CPU_CTL, (r(CPU_CTL) & !0xFFFF) | duty),
        LPT => w(PCH_CTL2, (r(PCH_CTL2) & !0xFFFF) | duty),
        CNP => w(CNP_DUTY, duty),
        _ => {}
    }
}

/// The screen's brightness can be changed.
pub fn available() -> bool {
    MMIO.load(SeqCst) != 0 || crate::aml::has_backlight()
}

/// The brightness now (per cent).
pub fn get() -> Option<u8> {
    if MMIO.load(SeqCst) != 0 {
        native_get()
    } else {
        crate::aml::brightness()
    }
}

/// Set the brightness (per cent). Never quite dark: 5% at least.
pub fn set(percent: u8) {
    let p = percent.clamp(5, 100);
    if MMIO.load(SeqCst) != 0 {
        native_set(p);
    } else {
        crate::aml::set_brightness(p);
    }
}

/// Going to sleep: the backlight off (or as low as the firmware goes).
pub fn sleep() {
    if !available() {
        return;
    }
    // A reading of nothing (or dark, though the screen was in use) is wrong: full brightness
    // afterwards rather than a screen left dark.
    let now = get().filter(|&b| b >= 5).unwrap_or(100);
    BEFORE.store(now as u32 + 1, SeqCst);
    if MMIO.load(SeqCst) != 0 {
        native_set(0);
    } else if let Some(l) = crate::aml::lowest_level() {
        crate::aml::set_brightness(l);
    }
}

/// Awake again: the brightness as it was.
pub fn wake() {
    let b = BEFORE.swap(0, SeqCst);
    if b > 0 {
        set((b - 1) as u8);
    }
}
