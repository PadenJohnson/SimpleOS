//! The motherboard's sensor chip: its "Super I/O" hardware monitor's fan speeds, temperatures
//! and voltages. Six families, as Linux's drivers read them:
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
//! - **Nuvoton NCT6683D, NCT6686D and NCT6687D** (most MSI boards since about 2019, some
//!   ASRock and Intel ones; `nct6683`): a small controller of its own, read through three
//!   ports (page at base + 4, index + 5, data + 6). 32 monitor channels, each with a source
//!   (0x1a0 and up: thermistors, the CPU over PECI or AMD's TSI, the chip's supply voltages)
//!   and a 16-bit value (0x100 and up); 16 fans in RPM (0x140 and up), those in use marked
//!   at 0x1c0.
//! - **Nuvoton NCT6775F and NCT6776F** (boards of 2010 to 2012; `nct6775`): banked like the
//!   newer ones, with the registers elsewhere: six temperature channels with sources (0x621),
//!   fans as counts at 0x630 (1350000 / count RPM; the NCT6775F with a divider, the NCT6776F
//!   in 13 bits), the core voltage at 0x20 (8 mV a step).
//! - **Winbond W83627EHF, W83627DHG and W83667HG** (boards of 2006 to 2011, ASUS above all;
//!   `w83627ehf`): the ancestor of both: temperatures at 0x27 (motherboard), 0x150 (CPU) and
//!   0x250, fans as 8-bit counts at 0x28-0x2a with dividers spread over 0x47, 0x4b and 0x5d.
//!
//! Each is found through the Super I/O configuration ports (0x2e or 0x4e) with its key (0x87
//! 0x87 for Nuvoton and Fintek, 0x87 0x01 0x55 0x55/0xaa for ITE), its ID in registers
//! 0x20/0x21 (Fintek's maker ID at 0x23/0x24), the monitor's I/O base in its logical device
//! (0x0b, or 0x04) at 0x60/0x61, once at start. After that only the monitor's index and data
//! ports (base + 5 and + 6) are used, and only read: fan control is left to the board.
//!
//! The boot option "testsensors=nuvoton" (or "ite", "fintek", "msi", "nct6775", "nct6776",
//! "winbond", "w83667") adds a pretend chip with made-up readings, for checking without one
//! (QEMU has none).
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
    /// NCT6683D, NCT6686D, NCT6687D: read through the chip's controller ports.
    NuvotonEc,
    /// NCT6775F (fans count in 16 bits with a divider) or NCT6776F (in 13 bits).
    NuvotonOld { nct6776: bool },
    /// Winbond W83627EHF/DHG, W83667HG. `sources`: the W83667HG-B, whose temperature
    /// channels each have a source.
    Winbond { sources: bool },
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

/// The older Nuvoton chips, the ones for MSI, and Winbond's (the same key and ID registers).
fn nuvoton_other(id: u16) -> Option<(&'static str, Kind)> {
    Some(match id & 0xfff0 {
        0xc730 => ("Nuvoton NCT6683D", Kind::NuvotonEc),
        0xd440 => ("Nuvoton NCT6686D", Kind::NuvotonEc),
        0xd590 => ("Nuvoton NCT6687D", Kind::NuvotonEc),
        0xb470 => ("Nuvoton NCT6775F", Kind::NuvotonOld { nct6776: false }),
        0xc330 => ("Nuvoton NCT6776F", Kind::NuvotonOld { nct6776: true }),
        0x8850 => ("Winbond W83627EHF", Kind::Winbond { sources: false }),
        0x8860 => ("Winbond W83627EHG", Kind::Winbond { sources: false }),
        0xa020 => ("Winbond W83627DHG", Kind::Winbond { sources: false }),
        0xb070 => ("Winbond W83627DHG-P", Kind::Winbond { sources: false }),
        0xa510 => ("Winbond W83667HG", Kind::Winbond { sources: false }),
        0xb350 => ("Winbond W83667HG-B", Kind::Winbond { sources: true }),
        _ => return None,
    })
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
            nuvoton_other(id).map(|(name, kind)| (name, kind, 0x0b))
        };
        // Smaller relatives with layouts of their own (NCT6106D, NCT6116D, W83627UHG).
        if found.is_none() && matches!(id & 0xfff0, 0xc450 | 0xd280 | 0xa230) {
            seen = format!("a Nuvoton chip Solon doesn't read (ID {:#06x}) at {:#x}", id, sio);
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

/// Boot option "testsensors=nuvoton|ite|fintek|msi|nct6775|nct6776|winbond|w83667": a pretend
/// chip (before `init`).
pub fn set_test(which: &str) {
    let (kind, name, regs): (Kind, &'static str, fn(u16) -> u8) = match which {
        "ite" => (Kind::Ite { step: 1200 }, "ITE IT8686E", test_ite),
        "fintek" => (Kind::Fintek, "Fintek F71882FG", test_fintek),
        "msi" => (Kind::NuvotonEc, "Nuvoton NCT6687D", test_ec),
        "nct6775" => (Kind::NuvotonOld { nct6776: false }, "Nuvoton NCT6775F", test_old75),
        "nct6776" => (Kind::NuvotonOld { nct6776: true }, "Nuvoton NCT6776F", test_old),
        "winbond" => (Kind::Winbond { sources: false }, "Winbond W83627DHG", test_winbond),
        "w83667" => (Kind::Winbond { sources: true }, "Winbond W83667HG-B", test_winbond),
        _ => (Kind::Nuvoton { nct6798: false, extra: true }, "Nuvoton NCT6796D", test_nuvoton),
    };
    *CHIP.lock() = Some((kind, name));
    *TEST.lock() = Some(regs);
}

/// A monitor register: Nuvoton's and Winbond's banked (bank in the high byte), the NCT668x's
/// paged through its controller ports, the others' plain.
fn rd(base: u16, kind: Kind, reg: u16) -> u8 {
    if let Some(f) = *TEST.lock() {
        return f(reg);
    }
    if kind == Kind::NuvotonEc {
        outb(base + 4, 0xff);
        outb(base + 4, (reg >> 8) as u8);
        outb(base + 5, reg as u8);
        return inb(base + 6);
    }
    if matches!(kind, Kind::Nuvoton { .. } | Kind::NuvotonOld { .. } | Kind::Winbond { .. }) {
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
        Kind::NuvotonEc => read_ec(base, kind, &mut r),
        Kind::NuvotonOld { nct6776 } => read_old(base, kind, Some(nct6776), false, &mut r),
        Kind::Winbond { sources } => read_old(base, kind, None, sources, &mut r),
    }
    Some(r)
}

/// The NCT6683D, NCT6686D and NCT6687D (nct6683.c): what each monitor channel measures is in
/// its source register; thermistors are numbered as the chip numbers them (which one sits
/// where differs by board).
fn read_ec(base: u16, kind: Kind, r: &mut Readings) {
    let rd = |reg: u16| rd(base, kind, reg);
    let mut cpu = false;
    for ch in 0..32u16 {
        let src = rd(0x1a0 + ch) & 0x7f;
        let raw = rd16(base, kind, 0x100 + ch * 2);
        // Temperatures: whole degrees, and a half in the low byte's top bit.
        let mc = (raw as i16 as i32) / 128 * 500;
        let name = match src {
            0x01 => String::from("Sensor chip"),
            0x08..=0x0a => format!("Board sensor {}", src as u32 - 0x08 + 15),
            0x0b..=0x18 => format!("Board sensor {}", src as u32 - 0x0b + 1),
            // The processor, as the chip reads it over PECI (Intel) or TSI (AMD).
            0x20..=0x23 | 0x42..=0x49 if !cpu => {
                cpu = true;
                String::from("CPU (as the board reads it)")
            }
            0x30 | 0x31 => String::from("Chipset"),
            // The chip's own supplies: 16 mV a step in the high byte, doubled inside the chip.
            0x60 | 0x61 | 0x64 => {
                let mv = (raw >> 8) as u32 * 32;
                let name = match src {
                    0x60 => "3.3 V",
                    0x61 => "3.3 V standby",
                    _ => "Battery",
                };
                if mv > 0 && !r.volts.iter().any(|(n, _)| *n == name) {
                    r.volts.push((name, mv));
                }
                continue;
            }
            _ => continue,
        };
        // Unconnected inputs read as nonsense; keep what a real sensor could say.
        if (1000..=125_000).contains(&mc) && !r.temps.iter().any(|(n, _)| *n == name) {
            r.temps.push((name, mc));
        }
    }
    // Fans in RPM, the inputs in use marked in their configuration. MSI wires the CPU fan
    // to the first, the pump header to the second, then the system fans.
    let msi = crate::smbios::get().is_some_and(|b| b.board_maker.to_ascii_uppercase().starts_with("MICRO-STAR"));
    for k in 0..16u16 {
        if rd(0x1c0 + k) & 0x80 == 0 {
            continue;
        }
        let rpm = rd16(base, kind, 0x140 + k * 2) as u32;
        let name = match (msi, k) {
            (true, 0) => String::from("CPU fan"),
            (true, 1) => String::from("Pump fan"),
            (true, _) => format!("System fan {}", k - 1),
            _ => format!("Fan header {}", k + 1),
        };
        if k < 2 || rpm > 0 {
            r.fans.push((name, if rpm == 0xffff { 0 } else { rpm }));
        }
    }
}

/// The NCT6775F and NCT6776F (`nct6776`: Some) and Winbond's W83627EHF, W83627DHG and
/// W83667HG (None), which share most of a layout.
fn read_old(base: u16, kind: Kind, nct6776: Option<bool>, sources: bool, r: &mut Readings) {
    let rd = |reg: u16| rd(base, kind, reg);
    let rd16 = |reg: u16| rd16(base, kind, reg);
    // What a temperature source is: the motherboard's sensor, the CPU socket's, or the CPU
    // itself over PECI or AMD's TSI (nct6775_temp_label, nct6776_temp_label,
    // w83667hg_b_temp_label); the rest are wired differently on every board.
    let name_of = |src: u8| match (nct6776, src) {
        (None, 0) | (Some(_), 1) => "Motherboard",
        (None, 1) | (Some(_), 2) => "CPU socket",
        (None, 3..=7) | (Some(false), 4 | 5) | (Some(true), 12) => "CPU (as the board reads it)",
        _ => "",
    };
    // Channels: the register, whether it's 9 bits wide (a half degree in the second byte's
    // top bit), and its source.
    let mut channels: Vec<(u16, bool, u8)> = Vec::new();
    match nct6776 {
        Some(_) => {
            for (k, &tr) in [0x027u16, 0x150, 0x250, 0x62b, 0x62c, 0x62d].iter().enumerate() {
                channels.push((tr, tr == 0x150 || tr == 0x250, rd(0x621 + k as u16) & 0x1f));
            }
        }
        None if sources => {
            let (a, b) = (rd(0x4a), rd(0x49));
            channels.extend([(0x027, false, a >> 5), (0x150, true, b & 7), (0x250, true, (b >> 4) & 7)]);
        }
        None => channels.extend([(0x027, false, 0), (0x150, true, 1)]),
    }
    for (tr, wide, src) in channels {
        let raw = if wide { rd16(tr) } else { (rd(tr) as u16) << 8 };
        let mc = (raw as i16 as i32) / 128 * 500;
        let name = name_of(src);
        if !name.is_empty() && (1000..=125_000).contains(&mc) && !r.temps.iter().any(|(n, _)| n == name) {
            r.temps.push((String::from(name), mc));
        }
    }
    let (asus, _) = board();
    match nct6776 {
        // 13-bit counts: five bits in the second byte, eight above them in the first.
        Some(true) => {
            for (k, &fr) in [0x630u16, 0x632, 0x634, 0x636, 0x638].iter().enumerate() {
                let v = rd16(fr) as u32;
                let count = (v & 0x1f) | (v & 0xff00) >> 3;
                let rpm = if v & 0xff1f == 0xff1f || count == 0 { 0 } else { 1_350_000 / count };
                if k < 3 || rpm > 0 {
                    r.fans.push((fan_name(k as u32 + 1, asus), rpm));
                }
            }
        }
        // 16-bit counts, each fan with a divider (three bits, in 0x506 and 0x507).
        Some(false) => {
            let (d1, d2) = (rd(0x506) as u32, rd(0x507) as u32);
            let div = [d1 & 7, (d1 >> 4) & 7, d2 & 7, (d2 >> 4) & 7];
            for (k, &fr) in [0x630u16, 0x632, 0x634, 0x636].iter().enumerate() {
                let count = rd16(fr) as u32;
                let rpm = if count == 0 || count == 0xffff { 0 } else { 1_350_000 / (count << div[k]) };
                if k < 3 || rpm > 0 {
                    r.fans.push((fan_name(k as u32 + 1, asus), rpm));
                }
            }
        }
        // Winbond: 8-bit counts; each divider's bits are in three places.
        None => {
            let (a, b, c) = (rd(0x47) as u32, rd(0x4b) as u32, rd(0x5d) as u32);
            let div = [(a >> 4) & 3 | (c >> 3) & 4, (a >> 6) & 3 | (c >> 4) & 4, (b >> 6) & 3 | (c >> 5) & 4];
            for (k, &fr) in [0x28u16, 0x29, 0x2a].iter().enumerate() {
                let count = rd(fr) as u32;
                let rpm = if count == 0 || count == 255 { 0 } else { 1_350_000 / (count << div[k]) };
                r.fans.push((fan_name(k as u32 + 1, asus), rpm));
            }
        }
    }
    // Voltages: 8 mV a step for the core, 16 for the 3.3 V supplies (halved inside the chip).
    for (name, reg, scale) in [("CPU core", 0x20u16, 8u32), ("3.3 V", 0x23, 16), ("3.3 V standby", 0x550, 16), ("Battery", 0x551, 16)] {
        let v = rd(reg) as u32;
        if v > 0 && v != 0xff {
            r.volts.push((name, v * scale));
        }
    }
    // Leave the chip on bank 0, as the firmware expects to find it.
    if TEST.lock().is_none() {
        outb(base + 5, 0x4e);
        outb(base + 6, 0);
    }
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

/// A pretend NCT6687D on an MSI board.
fn test_ec(reg: u16) -> u8 {
    match reg {
        0x1a0 => 0x20, // channel 0: the CPU over PECI, 41.5 degrees
        0x100 => 41,
        0x101 => 0x80,
        0x1a1 => 0x0b, // channel 1: thermistor 0, 33 degrees
        0x102 => 33,
        0x1a2 => 0x0d, // channel 2: thermistor 2, nothing connected (-64)
        0x104 => 0xc0,
        0x1a3 => 0x60, // channel 3: the 3.3 V supply (104 x 32 mV = 3.328 V)
        0x106 => 104,
        0x1a4 => 0x64, // channel 4: the battery (97 x 32 mV = 3.104 V)
        0x108 => 97,
        0x1a5 => 0x50, // channel 5: a "virtual" source, left out
        0x10a => 50,
        0x1c0 | 0x1c1 | 0x1c2 | 0x1c3 => 0x80, // four fan inputs in use
        0x140 => 0x03,                         // CPU fan: 870 RPM
        0x141 => 0x66,
        0x142 | 0x143 => 0, // pump header: nothing
        0x144 => 0x02,      // system fan 1: 640 RPM
        0x145 => 0x80,
        _ => 0,
    }
}

/// A pretend NCT6776F.
fn test_old(reg: u16) -> u8 {
    match reg {
        0x621 => 1, // SYSTIN: 31 degrees
        0x027 => 31,
        0x622 => 2, // CPUTIN: 37.5 degrees
        0x150 => 37,
        0x151 => 0x80,
        0x623 => 3, // AUXTIN: left out
        0x250 => 90,
        0x624 => 12, // the CPU over PECI: 44 degrees
        0x62b => 44,
        0x630 => 42, // fan 1: 13 bits, 42 << 5 | 6 = 1350 -> 1000 RPM
        0x631 => 6,
        0x632 | 0x633 => 0xff, // fan 2: stopped
        0x634 | 0x635 => 0xff,
        0x20 => 150,  // CPU core: 1.200 V
        0x23 => 207,  // 3.3 V: 3.312 V
        0x550 => 208, // standby
        0x551 => 196, // battery
        _ => 0xff,
    }
}

/// A pretend NCT6775F: as above, but its fans count in 16 bits with a divider, and its
/// fourth source is AMD's TSI.
fn test_old75(reg: u16) -> u8 {
    match reg {
        0x624 => 4,
        0x630 => 0x02, // fan 1: count 675, divider 1 -> 1000 RPM
        0x631 => 0xa3,
        0x506 => 1,
        0x507 => 0,
        _ => test_old(reg),
    }
}

/// A pretend W83627DHG (or W83667HG-B: its sources say motherboard, PECI, AUXTIN).
fn test_winbond(reg: u16) -> u8 {
    match reg {
        0x027 => 35,
        0x150 => 42,
        0x151 => 0x80,
        0x250 => 0x7f,
        0x4a => 0,          // channel 1: SYSTIN
        0x49 => 4 | 2 << 4, // channel 2: PECI agent 1; channel 3: AUXTIN
        0x28 => 168,        // fan 1: 1350000 / (168 << 3) = 1004 RPM
        0x29 => 255,        // fan 2: stopped
        0x2a => 0,
        0x47 => 3 << 4, // fan 1's divider: 3
        0x4b => 0,
        0x5d => 0,
        0x20 => 142, // CPU core: 1.136 V
        0x23 => 205, // 3.3 V: 3.280 V
        0x550 => 206,
        0x551 => 199,
        _ => 0xff,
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
