//! The processor on 64-bit ARM: what it is (MIDR_EL1, the cores from the firmware's tables)
//! and the time, from the core's own counter (CNTVCT_EL0, at CNTFRQ_EL0 counts a second).
//! The Raspberry Pi's temperature comes through its firmware's mailbox (not yet read here).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::arch::asm;
use spin::{Mutex, Once};

/// What the processor is (the same fields as on a PC, so Settings shows either; some are
/// only filled in on PCs).
#[allow(dead_code)]
pub struct Info {
    pub vendor: String,
    pub brand: String,
    pub family: u32,
    pub model: u32,
    pub stepping: u32,
    pub cores: u32,
    pub threads: u32,
    /// The counter's rate (MHz).
    pub tsc_mhz: u32,
    pub pstates: Vec<u32>,
    pub zen: bool,
    pub ccds: Vec<u32>,
    pub intel: bool,
    pub base_mhz: Option<u32>,
    pub boost_mhz: Option<u32>,
    pub hybrid: bool,
}

/// Performance and efficiency cores (none told apart on ARM yet).
pub fn core_kinds() -> Option<(u32, u32)> {
    None
}

static INFO: Once<Info> = Once::new();

pub fn info() -> &'static Info {
    INFO.call_once(probe)
}

fn freq() -> u64 {
    let f: u64;
    unsafe { asm!("mrs {}, cntfrq_el0", out(reg) f, options(nomem, nostack, preserves_flags)) };
    f.max(1)
}

/// The core's counter (for seeds and quick timing).
pub fn timestamp() -> u64 {
    let v: u64;
    unsafe { asm!("isb", "mrs {}, cntvct_el0", out(reg) v, options(nomem, nostack, preserves_flags)) };
    v
}

/// Counts per microsecond (at least 1).
pub fn tsc_per_us() -> u64 {
    (freq() / 1_000_000).max(1)
}

/// The processor's own count, which runs from the moment it's switched on (divide by
/// `tsc_per_us`). Works from Theos's first instruction.
pub fn raw_clock() -> u64 {
    timestamp()
}

/// The first core with nothing to do: sleep until an interrupt (see the PC's `cpu::idle`).
pub fn idle() {
    crate::interrupts::cpu_irq::enable_and_hlt();
}

/// The PC's deep idle states have no counterpart here yet.
pub fn deep_idle_hint() -> Option<(u32, u32)> {
    None
}

pub fn set_deep_idle(_hint: Option<u32>) {}

/// Microseconds since start.
pub fn now_us() -> u64 {
    (timestamp() as u128 * 1_000_000 / freq() as u128) as u64
}

/// Make this core's writes go out now.
pub fn write_fence() {
    unsafe { asm!("dsb st", options(nostack, preserves_flags)) };
}

/// Write the cache line at `addr` back to memory and drop it (for devices that don't see
/// the caches).
pub fn flush_line(addr: usize) {
    unsafe { asm!("dc civac, {}", in(reg) addr, options(nostack, preserves_flags)) };
}

/// Order every memory access before this against every one after.
pub fn full_fence() {
    unsafe { asm!("dsb sy", options(nostack, preserves_flags)) };
}

/// Order memory a device reads or writes by DMA against this core's other accesses (and
/// against register writes such as a doorbell): the whole system's view, not only the
/// cores'.
pub fn dma_fence() {
    unsafe { asm!("dsb sy", options(nostack, preserves_flags)) };
}

/// Write back and drop this core's cached copy of `len` bytes at `addr` (before memory is
/// used through an uncached view).
pub fn flush_range(addr: u64, len: usize) {
    let line = 64; // the Cortex-A72's (and A76's) cache line
    let mut a = addr & !(line - 1);
    while a < addr + len as u64 {
        unsafe { asm!("dc civac, {}", in(reg) a, options(nostack, preserves_flags)) };
        a += line;
    }
    unsafe { asm!("dsb sy", options(nostack, preserves_flags)) };
}

/// The floating-point and vector unit is on from the start (`kmain`).
pub fn enable_simd() {}


pub fn simd_text() -> String {
    String::from(if aes() { "NEON, AES" } else { "NEON" })
}

/// The processor has the ARMv8 cryptography extension's AES instructions (ID_AA64ISAR0_EL1's
/// AES field; the Raspberry Pi 4's Cortex-A72 doesn't).
pub fn aes() -> bool {
    let isar0: u64;
    unsafe { asm!("mrs {}, id_aa64isar0_el1", out(reg) isar0, options(nomem, nostack, preserves_flags)) };
    (isar0 >> 4) & 0xF != 0
}


fn probe() -> Info {
    let midr: u64;
    unsafe { asm!("mrs {}, midr_el1", out(reg) midr, options(nomem, nostack, preserves_flags)) };
    let implementer = (midr >> 24) as u8;
    let part = ((midr >> 4) & 0xFFF) as u32;
    let (vendor, name) = match implementer {
        0x41 => (
            "ARM",
            match part {
                0xD03 => "Cortex-A53",
                0xD04 => "Cortex-A35",
                0xD05 => "Cortex-A55",
                0xD07 => "Cortex-A57",
                0xD08 => "Cortex-A72",
                0xD09 => "Cortex-A73",
                0xD0A => "Cortex-A75",
                0xD0B => "Cortex-A76",
                0xD0C => "Neoverse N1",
                0xD0D => "Cortex-A77",
                0xD40 => "Neoverse V1",
                0xD41 => "Cortex-A78",
                0xD44 => "Cortex-X1",
                0xD46 => "Cortex-A510",
                0xD47 => "Cortex-A710",
                0xD48 => "Cortex-X2",
                0xD49 => "Neoverse N2",
                0xD4D => "Cortex-A715",
                0xD4F => "Neoverse V2",
                _ => "",
            },
        ),
        0x51 => ("Qualcomm", ""),
        0x61 => ("Apple", ""),
        _ => ("", ""),
    };
    let brand = if name.is_empty() { format!("{} processor (part {:#x})", if vendor.is_empty() { "ARM" } else { vendor }, part) } else { format!("{} {}", vendor, name) };
    let cores = crate::firmware::cpu_count() as u32;
    Info {
        vendor: String::from(vendor),
        brand,
        family: implementer as u32,
        model: part,
        stepping: (midr & 0xF) as u32,
        cores,
        threads: cores,
        tsc_mhz: (freq() / 1_000_000) as u32,
        pstates: Vec::new(),
        zen: false,
        ccds: Vec::new(),
        intel: false,
        base_mhz: None,
        boost_mhz: None,
        hybrid: false,
    }
}

/// Readings at one moment (none on ARM yet).
#[derive(Clone, Default)]
pub struct Sample {
    pub mhz: Option<u32>,
    pub temp: Option<i32>,
    pub ccd: Vec<(u32, i32)>,
    pub mw: Option<u32>,
}

pub fn sample() -> Sample {
    Sample::default()
}

pub fn latest() -> Sample {
    static CACHE: Mutex<Option<Sample>> = Mutex::new(None);
    CACHE.lock().get_or_insert_with(sample).clone()
}

pub fn describe_sample(_s: &Sample) -> String {
    String::from("no sensors this Theos can read")
}

/// Degrees with one decimal, from milli-degrees.
pub fn celsius(mc: i32) -> String {
    let t = (mc + if mc >= 0 { 50 } else { -50 }) / 100;
    format!("{}.{} \u{b0}C", t / 10, (t % 10).abs())
}

pub fn describe() -> String {
    let i = info();
    format!("{} ({} cores), counter {} MHz", i.brand, i.cores, i.tsc_mhz)
}

/// A buffer for the Raspberry Pi firmware's mailbox (16-byte aligned, in the kernel's image:
/// low in memory, where the firmware can reach it).
#[repr(C, align(16))]
struct MailBuf([u32; 16]);
static mut MAIL: MailBuf = MailBuf([0; 16]);

/// A clock's rate from the Raspberry Pi 4's firmware (mailbox property channel 8, "get clock
/// rate", tag 0x00030002): e.g. 12 for EMMC2, the SD card slot. None if it doesn't answer.
pub fn pi_clock_rate(id: u32) -> Option<u32> {
    let base = crate::memory::map_mmio(0xFE00_B880, 0x40);
    let rd = |o: u64| unsafe { core::ptr::read_volatile((base + o) as *const u32) };
    let wr = |o: u64, v: u32| unsafe { core::ptr::write_volatile((base + o) as *mut u32, v) };
    let buf = core::ptr::addr_of_mut!(MAIL) as *mut u32;
    let msg = [8 * 4, 0, 0x0003_0002, 8, 0, id, 0, 0];
    for (k, v) in msg.iter().enumerate() {
        unsafe { core::ptr::write_volatile(buf.add(k), *v) };
    }
    flush_range(buf as u64, 64);
    let phys = crate::memory::phys_of(buf as *const u8);
    if phys >= 0x4000_0000 {
        return None; // the firmware sees only the first gigabyte
    }
    let bus = (phys as u32 & !0xF) | 0xC000_0000 | 8;
    let end = crate::cpu::now_us() + 100_000;
    while rd(0x18) & (1 << 31) != 0 {
        if crate::cpu::now_us() > end {
            return None;
        }
    }
    wr(0x20, bus);
    loop {
        while rd(0x18) & (1 << 30) != 0 {
            if crate::cpu::now_us() > end {
                return None;
            }
        }
        if rd(0x00) == bus {
            break;
        }
    }
    flush_range(buf as u64, 64);
    let (code, rate) = unsafe { (core::ptr::read_volatile(buf.add(1)), core::ptr::read_volatile(buf.add(6))) };
    (code == 0x8000_0000 && rate > 0).then_some(rate)
}
