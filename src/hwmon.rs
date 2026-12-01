//! The motherboard's sensor chip: its "Super I/O" hardware monitor's fan speeds, temperatures
//! and voltages. Three families, as Linux's drivers read them:
//!
//! - **Nuvoton NCT6779D to NCT6799D** (most ASUS and MSI boards since about 2012; `nct6775`):
//!   one register layout, banked (register 0x4e picks the bank). Fans are 16-bit RPM values
//!   (0x4c0 and up); temperatures come from channels each with a source register (1 is the
//!   motherboard's sensor, 2 the CPU socket's, 16 the CPU itself over PECI); the CPU core
//!   voltage is input 0 (8.88 mV a step before the NCT6798D, 8 mV on it and later).
//! - **ITE IT86xx and IT87xx** (most Gigabyte boards, many ASRock; `it87`): temperatures 1-3 at
//!   0x29-0x2b (whole degrees), fans as 16-bit counts (1350000 / (2 x count) RPM), the CPU
//!   core voltage at 0x20 (16, 12 or 10.9 mV a step, by chip).
//! - **Fintek F718xx** (older MSI, ECS and ASRock boards; `f71882fg`): temperatures 1-3 at
//!   0x72-0x76, fans as 16-bit counts (1500000 / count RPM), 3.3 V at 0x20.
//!
//! Each is found through the Super I/O configuration ports (0x2e or 0x4e) with its key (0x87
//! 0x87 for Nuvoton and Fintek, 0x87 0x01 0x55 0x55/0xaa for ITE), its ID in registers
//! 0x20/0x21 (Fintek's maker ID at 0x23/0x24), the monitor's I/O base in its logical device
//! (0x0b, or 0x04) at 0x60/0x61, once at start. After that only the monitor's index and data
//! ports (base + 5 and + 6) are used, and only read: fan control is left to the board.
//!
//! The boot option "testsensors=nuvoton" (or "ite", "fintek") adds a pretend chip with made-up
//! readings, for checking without one (QEMU has none).
// Read through I/O ports: PCs only (not started on 64-bit ARM).
#![cfg_attr(target_arch = "aarch64", allow(dead_code))]

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU16, Ordering::Relaxed};
use spin::Mutex;
use crate::port::Port;

/// Which family, and what differs within it.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// `nct6798`: the NCT6798D or NCT6799D (8 mV core steps, the ROG STRIX B550-F's wiring);
    /// `extra`: the temperature channels at 0x670 (NCT6791D and later).
    Nuvoton { nct6798: bool, extra: bool },
    /// The ADC step in hundredths of a millivolt.
    Ite { step: u32 },
    Fintek,
}

/// The monitor's I/O base (0: none found), the chip and its name.
static BASE: AtomicU16 = AtomicU16::new(0);
static CHIP: Mutex<Option<(Kind, &'static str)>> = Mutex::new(None);
/// The pretend chip's registers (boot option "testsensors").
static TEST: Mutex<Option<fn(u16) -> u8>> = Mutex::new(None);

fn outb(port: u16, v: u8) {
    unsafe { Port::<u8>::new(port).write(v) }
}

fn inb(port: u16) -> u8 {
    unsafe { Port::<u8>::new(port).read() }
}

fn nuvoton(id: u16) -> Option<(&'static str, Kind)> {
    let (name, nct6798, extra) = match id & 0xfff8 {
        0xc560 => ("Nuvoton NCT6779D", false, false),
        0xc800 => ("Nuvoton NCT6791D", false, true),
        0xc910 => ("Nuvoton NCT6792D", false, true),
        0xd120 => ("Nuvoton NCT6793D", false, true),
        0xd350 => ("Nuvoton NCT6795D", false, true),
        0xd420 => ("Nuvoton NCT6796D", false, true),
        0xd450 => ("Nuvoton NCT6797D", false, true),
        0xd428 => ("Nuvoton NCT6798D", true, true),
        0xd800 => ("Nuvoton NCT6799D", true, true),
        _ => return None,
    };
    Some((name, Kind::Nuvoton { nct6798, extra }))
}

fn fintek(id: u16) -> Option<&'static str> {
    Some(match id {
        0x0541 => "Fintek F71882FG",
        0x0723 => "Fintek F71889FG",
        0x0909 => "Fintek F71889ED",
        0x1005 => "Fintek F71889A",
        0x0601 => "Fintek F71862FG",
        0x1106 => "Fintek F71868A",
        0x0814 => "Fintek F71869",
        0x1007 => "Fintek F71869A",
        0x0901 => "Fintek F71808E",
        0x1001 => "Fintek F71808A",
        _ => return None,
    })
}

fn ite(id: u16) -> Option<(&'static str, Kind)> {
    let name = match id {
        0x8603 => "ITE IT8603E",
        0x8607 => "ITE IT8607E",
        0x8613 => "ITE IT8613E",
        0x8620 => "ITE IT8620E",
        0x8622 => "ITE IT8622E",
        0x8625 => "ITE IT8625E",
        0x8628 => "ITE IT8628E",
        0x8655 => "ITE IT8655E",
        0x8665 => "ITE IT8665E",
        0x8686 => "ITE IT8686E",
        0x8688 => "ITE IT8688E",
        0x8689 => "ITE IT8689E",
        0x8695 => "ITE IT8695E",
        0x8705 => "ITE IT8705F",
        0x8712 => "ITE IT8712F",
        0x8716 => "ITE IT8716F",
        0x8718 => "ITE IT8718F",
        0x8720 => "ITE IT8720F",
        0x8721 => "ITE IT8721F",
        0x8726 => "ITE IT8726F",
        0x8728 => "ITE IT8728F",
        0x8732 => "ITE IT8732F",
        0x8771 => "ITE IT8771E",
        0x8772 => "ITE IT8772E",
        0x8781 => "ITE IT8781F",
        0x8782 => "ITE IT8782F",
        0x8783 => "ITE IT8783E",
        0x8786 => "ITE IT8786E",
        0x8790 => "ITE IT8790E",
        0x8792 => "ITE IT8792E",
        _ => return None,
    };
    let step = match id {
        0x8705 | 0x8712 | 0x8716 | 0x8718 | 0x8720 | 0x8726 => 1600,
        0x8732 | 0x8792 => 1090,
        _ => 1200,
    };
    Some((name, Kind::Ite { step }))
}

/// Look for the chip (once, at start). Returns what was found, for the log.
pub fn init() -> String {
    if let Some((kind, name)) = *CHIP.lock() {
        if TEST.lock().is_some() {
            BASE.store(0x290, Relaxed);
            return format!("{} (pretend, boot option \"testsensors\") {:?}", name, kind);
        }
    }
    let mut seen = String::new();
    for sio in [0x2e_u16, 0x4e] {
        let reg = |r: u8| {
            outb(sio, r);
            inb(sio + 1)
        };
        // Nuvoton and Fintek: the 0x87 0x87 key.
        outb(sio, 0x87);
        outb(sio, 0x87);
        let id = (reg(0x20) as u16) << 8 | reg(0x21) as u16;
        let maker = (reg(0x23) as u16) << 8 | reg(0x24) as u16;
        let found = if let Some((name, kind)) = nuvoton(id) {
            Some((name, kind, 0x0b))
        } else if maker == 0x1934 {
            fintek(id).map(|name| (name, Kind::Fintek, 0x04))
        } else {
            None
        };
        if found.is_none() && matches!(id & 0xfff8, 0xb470 | 0xc330) {
            seen = format!("an older Nuvoton chip (ID {:#06x}) at {:#x}: not read", id, sio);
        }
        let base = found.map_or(0, |(_, _, ldn)| monitor_base(sio, ldn));
        outb(sio, 0xaa);
        if let Some((name, kind, _)) = found {
            return found_chip(name, kind, id, sio, base);
        }
        // ITE: its own key (the last byte differs by port), and its own way out.
        for b in [0x87, 0x01, 0x55, if sio == 0x2e { 0x55 } else { 0xaa }] {
            outb(sio, b);
        }
        let id = (reg(0x20) as u16) << 8 | reg(0x21) as u16;
        let found = ite(id);
        let base = if found.is_some() { monitor_base(sio, 0x04) } else { 0 };
        outb(sio, 0x02);
        outb(sio + 1, 0x02);
        if let Some((name, kind)) = found {
            return found_chip(name, kind, id, sio, base);
        }
    }
    if seen.is_empty() { String::from("no sensor chip Solon can read") } else { seen }
}

/// The monitor's I/O base in logical device `ldn` (0 if it's switched off); the chip must be
/// in configuration mode.
fn monitor_base(sio: u16, ldn: u8) -> u16 {
    let reg = |r: u8| {
        outb(sio, r);
        inb(sio + 1)
    };
    outb(sio, 0x07);
    outb(sio + 1, ldn);
    let base = ((reg(0x60) as u16) << 8 | reg(0x61) as u16) & !7;
    if reg(0x30) & 1 != 0 { base } else { 0 }
}

fn found_chip(name: &'static str, kind: Kind, id: u16, sio: u16, base: u16) -> String {
    if base == 0 {
        return format!("{} (ID {:#06x}) at {:#x}, monitor switched off", name, id, sio);
    }
    BASE.store(base, Relaxed);
    *CHIP.lock() = Some((kind, name));
    format!("{} (ID {:#06x}) at {:#x}, monitor at {:#x}", name, id, sio, base)
}

/// Boot option "testsensors=nuvoton|ite|fintek": a pretend chip (before `init`).
pub fn set_test(which: &str) {
    let (kind, name, regs): (Kind, &'static str, fn(u16) -> u8) = match which {
        "ite" => (Kind::Ite { step: 1200 }, "ITE IT8686E", test_ite),
        "fintek" => (Kind::Fintek, "Fintek F71882FG", test_fintek),
        _ => (Kind::Nuvoton { nct6798: false, extra: true }, "Nuvoton NCT6796D", test_nuvoton),
    };
    *CHIP.lock() = Some((kind, name));
    *TEST.lock() = Some(regs);
}

/// A monitor register: Nuvoton's banked (bank in the high byte), the others' plain.
fn rd(base: u16, kind: Kind, reg: u16) -> u8 {
    if let Some(f) = *TEST.lock() {
        return f(reg);
    }
    if let Kind::Nuvoton { .. } = kind {
        outb(base + 5, 0x4e);
        outb(base + 6, (reg >> 8) as u8);
    }
    outb(base + 5, reg as u8);
    inb(base + 6)
}

fn rd16(base: u16, kind: Kind, reg: u16) -> u16 {
    (rd(base, kind, reg) as u16) << 8 | rd(base, kind, reg + 1) as u16
}

/// What the chip reads now.
#[derive(Clone, Default)]
pub struct Readings {
    pub chip: &'static str,
    /// Name and milli-degrees Celsius.
    pub temps: Vec<(String, i32)>,
    /// Header name and RPM.
    pub fans: Vec<(String, u32)>,
    /// Name and millivolts.
    pub volts: Vec<(&'static str, u32)>,
}

/// What each Nuvoton temperature source is (nct6779_temp_label and later). The AUXTIN inputs
/// are wired differently on every board, and unconnected ones read nonsense (96 and 83 degrees
/// on an ASUS ROG STRIX B550-F), so they're left out.
fn source_name(src: u8) -> &'static str {
    match src {
        1 => "Motherboard",
        2 => "CPU socket",
        16 => "CPU (as the board reads it)",
        _ => "",
    }
}

/// The board, for its wiring: ASUS boards put the CPU fan on header 2 and chassis fans
/// around it; the ROG STRIX B550-F halves the core voltage before the chip and divides +5 V
/// and +12 V (LibreHardwareMonitor's board table).
fn board() -> (bool, bool) {
    let b = crate::smbios::get();
    let asus = b.is_some_and(|b| b.board_maker.to_ascii_uppercase().starts_with("ASUS"));
    let b550f = b.is_some_and(|b| b.board_product.to_ascii_uppercase().starts_with("ROG STRIX B550-F"));
    (asus, b550f)
}

fn fan_name(header: u32, asus: bool) -> String {
    match (asus, header) {
        (true, 1) => String::from("Chassis fan 1"),
        (true, 2) => String::from("CPU fan"),
        (true, 3) => String::from("Chassis fan 2"),
        (true, 4) => String::from("Chassis fan 3"),
        (true, 5) => String::from("AIO pump"),
        _ => format!("Fan header {}", header),
    }
}

/// Read everything (None: no chip).
pub fn read() -> Option<Readings> {
    let base = BASE.load(Relaxed);
    let (kind, chip) = (*CHIP.lock())?;
    if base == 0 {
        return None;
    }
    let mut r = Readings { chip, ..Readings::default() };
    match kind {
        Kind::Nuvoton { nct6798, extra } => read_nuvoton(base, kind, nct6798, extra, &mut r),
        Kind::Ite { step } => read_ite(base, kind, step, &mut r),
        Kind::Fintek => read_fintek(base, kind, &mut r),
    }
    Some(r)
}

fn read_nuvoton(base: u16, kind: Kind, nct6798: bool, extra: bool, r: &mut Readings) {
    let rd = |reg: u16| rd(base, kind, reg);
    let rd16 = |reg: u16| rd16(base, kind, reg);
    // Temperatures: channels with a source each (NCT6779_REG_TEMP and _TEMP_SOURCE); the value
    // is a byte in degrees, or for 0x150 a 9-bit value in half degrees.
    let mut channels = Vec::from([(0x027u16, 0x621u16), (0x150, 0x622)]);
    if extra {
        channels.extend([(0x670, 0xc26), (0x672, 0xc27), (0x674, 0xc28), (0x676, 0xc29), (0x678, 0xc2a), (0x67a, 0xc2b)]);
    }
    let mut seen = Vec::new();
    for (tr, sr) in channels {
        let src = rd(sr) & 0x1f;
        if src == 0 || seen.contains(&src) {
            continue;
        }
        seen.push(src);
        let raw = if tr == 0x150 { rd16(tr) } else { (rd(tr) as u16) << 8 };
        let mc = (raw as i16 as i32) / 128 * 500;
        let name = source_name(src);
        // Unconnected inputs read as nonsense; keep what a real sensor could say.
        if !name.is_empty() && (-40_000..=125_000).contains(&mc) && !r.temps.iter().any(|(n, _)| n == name) {
            r.temps.push((String::from(name), mc));
        }
    }
    // The processor's own temperature, as the newer chips read it over AMD SB-TSI (8.3 format).
    if nct6798 {
        for &tr in &[0x409u16, 0x40b] {
            let raw = rd16(tr);
            if raw != 0 && raw != 0xffff {
                let mc = (raw >> 5) as i32 * 125;
                if (0..=125_000).contains(&mc) && !r.temps.iter().any(|(n, _)| n == "CPU (as the board reads it)") {
                    r.temps.push((String::from("CPU (as the board reads it)"), mc));
                }
            }
        }
    }
    let (asus, b550f) = board();
    // Fans: 16-bit RPM (NCT6779_REG_FAN).
    for (k, &fr) in [0x4c0u16, 0x4c2, 0x4c4, 0x4c6, 0x4c8, 0x4ca, 0x4ce].iter().enumerate() {
        let rpm = rd16(fr) as u32;
        if rpm != 0xffff {
            r.fans.push((fan_name(k as u32 + 1, asus), rpm));
        }
    }
    // Voltages (hundredths of a millivolt a step; scale_in, scale_in_6798): the core's step
    // differs; on boards whose resistors are known, the inputs behind them too.
    let core = if b550f { 1600 } else if nct6798 { 800 } else { 888 };
    let mut inputs: Vec<(&'static str, u16, u32)> = Vec::from([("CPU core", 0x480u16, core), ("3.3 V", 0x483, 1600), ("3.3 V standby", 0x487, 1600), ("Battery", 0x488, 1600)]);
    if b550f {
        inputs.push(("+5 V", 0x481, 4000));
        inputs.push(("+12 V", 0x484, 9600));
    }
    for (name, reg, scale) in inputs {
        let mv = (rd(reg) as u32 * scale + 50) / 100;
        if mv > 0 {
            r.volts.push((name, mv));
        }
    }
    // Leave the chip on bank 0, as the firmware expects to find it.
    if TEST.lock().is_none() {
        outb(base + 5, 0x4e);
        outb(base + 6, 0);
    }
}

fn read_ite(base: u16, kind: Kind, step: u32, r: &mut Readings) {
    let rd = |reg: u16| rd(base, kind, reg);
    // Temperatures 1-3: signed whole degrees; -128 (and 127) mean nothing's connected.
    for (k, reg) in [0x29u16, 0x2a, 0x2b].iter().enumerate() {
        let t = rd(*reg) as i8 as i32;
        if (-40..=125).contains(&t) && t != 0 {
            r.temps.push((format!("Temperature {}", k + 1), t * 1000));
        }
    }
    // Fans: 16-bit counts (low byte, then the high one elsewhere), when the chip is counting
    // in 16 bits (register 0x0c's low bits; every chip of the last fifteen years does). Fans 1-3
    // are listed even when stopped; 4-6 only when turning (not every chip has them).
    let sixteen = rd(0x0c) & 7 == 7 || step != 1600;
    if sixteen {
        let lo = [0x0du16, 0x0e, 0x0f, 0x80, 0x82, 0x4c];
        let hi = [0x18u16, 0x19, 0x1a, 0x81, 0x83, 0x4d];
        for k in 0..6 {
            let count = rd(hi[k]) as u32 * 256 + rd(lo[k]) as u32;
            let rpm = if count == 0 || count == 0xffff { 0 } else { 1_350_000 / (2 * count) };
            if k < 3 || rpm > 0 {
                r.fans.push((format!("Fan header {}", k + 1), rpm));
            }
        }
    }
    let mv = (rd(0x20) as u32 * step + 50) / 100;
    if mv > 0 {
        r.volts.push(("CPU core", mv));
    }
}

fn read_fintek(base: u16, kind: Kind, r: &mut Readings) {
    let rd = |reg: u16| rd(base, kind, reg);
    for (k, reg) in [0x72u16, 0x74, 0x76].iter().enumerate() {
        let t = rd(*reg) as i32;
        if (1..=125).contains(&t) {
            r.temps.push((format!("Temperature {}", k + 1), t * 1000));
        }
    }
    // Fans: 16-bit counts, high byte first; 0x0fff and up mean stopped.
    for k in 0..4u16 {
        let count = rd16(base, kind, 0xa0 + 16 * k) as u32;
        let rpm = if count == 0 || count >= 0x0fff { 0 } else { 1_500_000 / count };
        if k < 2 || rpm > 0 {
            r.fans.push((format!("Fan header {}", k + 1), rpm));
        }
    }
    // 3.3 V: 8 mV steps, halved inside the chip.
    let mv = rd(0x20) as u32 * 16;
    if mv > 0 {
        r.volts.push(("3.3 V", mv));
    }
}

/// The pretend chips' registers: a desktop at rest.
fn test_nuvoton(reg: u16) -> u8 {
    match reg {
        0x621 => 1,     // channel 0: the motherboard sensor
        0x027 => 34,    // 34 degrees
        0x622 => 2,     // channel 1: the CPU socket
        0x150 => 40,    // 40.5 degrees (9 bits: whole degrees, then a half in bit 7)
        0x151 => 0x80,
        0xc26 => 16,    // an extra channel: the CPU over PECI
        0x670 => 47,
        0xc27 => 3,     // AUXTIN0: left out (wired differently on every board)
        0x672 => 96,
        0x4c0 => 0x03, // fan 1: 912 RPM
        0x4c1 => 0x90,
        0x4c2 => 0x04, // fan 2: 1250 RPM
        0x4c3 => 0xe2,
        0x4c4 => 0, // fan 3: stopped
        0x4c5 => 0,
        0x480 => 150, // CPU core: 150 x 8.88 mV = 1.332 V
        0x483 => 207, // 3.3 V: 3.312 V
        0x487 => 208,
        0x488 => 196,
        _ => 0xff,
    }
}

fn test_ite(reg: u16) -> u8 {
    match reg {
        0x29 => 33,
        0x2a => 45,
        0x2b => 0x80, // not connected
        0x0c => 0x07, // 16-bit fan counts
        0x0d => 0x6b, // fan 1: count 0x026b = 619 -> 1090 RPM
        0x18 => 0x02,
        0x0e => 0xff, // fan 2: stopped
        0x19 => 0xff,
        0x0f => 0x00, // fan 3: count 0x0300 = 768 -> 878 RPM
        0x1a => 0x03,
        0x80 | 0x81 | 0x82 | 0x83 | 0x4c | 0x4d => 0xff,
        0x20 => 101, // CPU core: 101 x 12 mV = 1.212 V
        _ => 0,
    }
}

fn test_fintek(reg: u16) -> u8 {
    match reg {
        0x72 => 38,
        0x74 => 31,
        0x76 => 0,
        0xa0 => 0x05, // fan 1: count 0x05dc = 1500 -> 1000 RPM
        0xa1 => 0xdc,
        0xb0 => 0x0f, // fan 2: stopped
        0xb1 => 0xff,
        0xc0 | 0xc1 | 0xd0 | 0xd1 => 0xff,
        0x20 => 206, // 3.3 V: 3.296 V
        _ => 0,
    }
}

/// The latest readings, read at most once a second.
pub fn latest() -> Option<Readings> {
    static CACHE: Mutex<Option<(u64, Readings)>> = Mutex::new(None);
    if BASE.load(Relaxed) == 0 {
        return None;
    }
    let now = crate::interrupts::TICKS.load(Relaxed);
    let mut c = CACHE.lock();
    match c.as_ref() {
        Some((at, r)) if now < at + crate::interrupts::HZ => Some(r.clone()),
        _ => {
            let r = read()?;
            *c = Some((now, r.clone()));
            Some(r)
        }
    }
}

/// The readings in one line, for the log.
pub fn describe(r: &Readings) -> String {
    let temps: Vec<String> = r.temps.iter().map(|(n, t)| format!("{} {}", n, crate::cpu::celsius(*t))).collect();
    let fans: Vec<String> = r.fans.iter().map(|(n, rpm)| format!("{} {}", n, rpm)).collect();
    let volts: Vec<String> = r.volts.iter().map(|(n, mv)| format!("{} {}.{:03} V", n, mv / 1000, mv % 1000)).collect();
    format!("{}; fans (RPM) {}; {}", temps.join(", "), fans.join(", "), volts.join(", "))
}
