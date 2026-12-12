//! What the firmware says about the computer, from its ACPI tables, early at start.
//!
//! On PCs: the interrupt controllers (MADT: each I/O APIC, and the old ISA interrupts that are
//! wired differently, "interrupt source overrides") and the clocks to measure others against
//! (the HPET, and the FADT's ACPI power-management timer). On 64-bit ARM computers (the
//! Raspberry Pi 4's UEFI firmware and QEMU's both have the tables): the interrupt controller
//! and the cores (MADT), PCI configuration space (MCFG), the serial port (SPCR) and how to
//! turn the computer off (FADT: PSCI through HVC or SMC). Power off, sleep and the firmware's
//! code are read elsewhere (`power.rs`, `aml.rs`).

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};
use spin::Mutex;

static RSDP: AtomicU64 = AtomicU64::new(0);

/// Firmware memory mapped so far, by physical page: (virtual address, pages). Limine's direct
/// map on ARM leaves out the firmware's own memory, where the tables are.
static MAPPED: Mutex<BTreeMap<u64, (u64, u64)>> = Mutex::new(BTreeMap::new());

/// `len` bytes of firmware memory at physical `phys`, readable (mapped cached once if it
/// isn't in the direct map).
fn view(phys: u64, len: usize) -> &'static [u8] {
    let hhdm = crate::memory::hhdm();
    let first = phys & !0xFFF;
    let last = (phys + len.max(1) as u64 - 1) & !0xFFF;
    let base = if (first..=last).step_by(4096).all(|p| crate::memory::caching_of(hhdm + p).is_some()) {
        hhdm + first
    } else {
        let mut m = MAPPED.lock();
        match m.range(..=first).next_back() {
            Some((&p, &(v, pages))) if p + pages * 4096 > last => v + (first - p),
            _ => {
                let pages = (last - first) / 4096 + 1;
                let v = crate::memory::map_framebuffer(first, pages * 4096);
                m.insert(first, (v, pages));
                v
            }
        }
    };
    unsafe { core::slice::from_raw_parts((base + (phys - first)) as *const u8, len) }
}

fn rd16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn rd32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn rd64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

/// A table in memory (physical address), with its length from its header.
fn table_at(phys: u64) -> Option<&'static [u8]> {
    if phys == 0 {
        return None;
    }
    let len = rd32(view(phys, 36), 4) as usize;
    if !(36..16 << 20).contains(&len) {
        return None;
    }
    Some(view(phys, len))
}

/// Where the firmware's tables start (the RSDP's physical address, from Limine).
pub fn init(rsdp_phys: u64) {
    RSDP.store(rsdp_phys, Relaxed);
}

/// The ACPI table with this signature.
pub fn table(sig: &[u8; 4]) -> Option<&'static [u8]> {
    find(|t| &t[0..4] == sig)
}

#[cfg(target_arch = "aarch64")]
/// Whether this is a Raspberry Pi 4 started by its UEFI firmware (github.com/pftf/RPi4): its
/// extra tables are named for it (the USB controller's, or the PCI Express one's when the
/// firmware is set to show that instead).
pub fn raspberry_pi4() -> bool {
    find(|t| t.len() >= 24 && &t[10..16] == b"RPIFDN" && (&t[16..24] == b"RPI4XHCI" || &t[16..24] == b"RPI4PCIE")).is_some()
}

/// The first table `want` picks.
fn find(want: impl Fn(&[u8]) -> bool) -> Option<&'static [u8]> {
    let rsdp = RSDP.load(Relaxed);
    if rsdp == 0 {
        return None;
    }
    let r = view(rsdp, 36);
    if &r[0..8] != b"RSD PTR " {
        return None;
    }
    // ACPI 2.0 and later: the XSDT (64-bit pointers); before, the RSDT (32-bit).
    let (root, wide) = if r[15] >= 2 && rd64(r, 24) != 0 { (rd64(r, 24), true) } else { (rd32(r, 16) as u64, false) };
    let t = table_at(root)?;
    let step = if wide { 8 } else { 4 };
    let mut o = 36;
    while o + step <= t.len() {
        let p = if wide { rd64(t, o) } else { rd32(t, o) as u64 };
        if let Some(x) = table_at(p) {
            if want(x) {
                return Some(x);
            }
        }
        o += step;
    }
    None
}

#[cfg(target_arch = "x86_64")]
/// An I/O APIC (PCs): its ID, registers' physical address, and the first interrupt (GSI) it
/// takes.
#[derive(Clone, Copy, Debug)]
pub struct IoApic {
    pub id: u8,
    pub addr: u64,
    pub gsi_base: u32,
}

#[cfg(target_arch = "x86_64")]
/// An old ISA interrupt wired to another input, or another way (MADT interrupt source
/// override): ISA `irq` arrives as `gsi`; `flags` (MPS INTI flags): bits 0-1 polarity (3: active
/// low), bits 2-3 trigger mode (3: level).
#[derive(Clone, Copy, Debug)]
pub struct Override {
    pub irq: u8,
    pub gsi: u32,
    pub flags: u16,
}

#[cfg(target_arch = "x86_64")]
/// What the MADT says on a PC: the I/O APICs, the overrides, and whether there are also the
/// old 8259 PICs (flag PCAT_COMPAT).
pub fn ioapics() -> (Vec<IoApic>, Vec<Override>, bool) {
    let Some(m) = table(b"APIC") else { return (Vec::new(), Vec::new(), true) };
    let (mut apics, mut overrides) = (Vec::new(), Vec::new());
    let pcat = m.len() >= 44 && rd32(m, 40) & 1 != 0;
    let mut o = 44;
    while o + 2 <= m.len() {
        let (kind, len) = (m[o], m[o + 1] as usize);
        if len < 2 || o + len > m.len() {
            break;
        }
        match kind {
            1 if len >= 12 => apics.push(IoApic { id: m[o + 2], addr: rd32(m, o + 4) as u64, gsi_base: rd32(m, o + 8) }),
            2 if len >= 10 && m[o + 2] == 0 => overrides.push(Override { irq: m[o + 3], gsi: rd32(m, o + 4), flags: rd16(m, o + 8) }),
            _ => {}
        }
        o += len;
    }
    (apics, overrides, pcat)
}

#[cfg(target_arch = "x86_64")]
/// The cores the MADT lists as enabled: their local APIC IDs (x2APIC ones too), in its order.
pub fn local_apics() -> Vec<u32> {
    let Some(m) = table(b"APIC") else { return Vec::new() };
    let mut ids = Vec::new();
    let mut o = 44;
    while o + 2 <= m.len() {
        let (kind, len) = (m[o], m[o + 1] as usize);
        if len < 2 || o + len > m.len() {
            break;
        }
        let id = match kind {
            // Processor local APIC: UID, APIC ID, flags (bit 0: enabled).
            0 if len >= 8 && rd32(m, o + 4) & 1 != 0 => Some(m[o + 3] as u32),
            // Processor local x2APIC: reserved, x2APIC ID, flags, UID.
            9 if len >= 16 && rd32(m, o + 8) & 1 != 0 => Some(rd32(m, o + 4)),
            _ => None,
        };
        if let Some(id) = id.filter(|i| !ids.contains(i)) {
            ids.push(id);
        }
        o += len;
    }
    ids
}

#[cfg(target_arch = "x86_64")]
/// Where an ISA interrupt arrives (GSI) and how (polarity and trigger flags, as in `Override`).
pub fn isa_route(overrides: &[Override], irq: u8) -> (u32, u16) {
    overrides.iter().find(|o| o.irq == irq).map_or((irq as u32, 0), |o| (o.gsi, o.flags))
}

#[cfg(target_arch = "x86_64")]
/// The high precision event timer's registers (physical address), if the firmware lists one.
pub fn hpet() -> Option<u64> {
    let t = table(b"HPET")?;
    // Its address is a Generic Address Structure at offset 40; 0 = memory space.
    (t.len() >= 56 && t[40] == 0).then(|| rd64(t, 44)).filter(|&a| a != 0)
}

#[cfg(target_arch = "x86_64")]
/// The ACPI power-management timer (3.579545 MHz): (where it is, in I/O space, or memory if
/// `mmio`; 32 bits wide rather than 24). Not on "hardware-reduced" computers.
pub fn pm_timer() -> Option<(u64, bool, bool)> {
    let f = table(b"FACP")?;
    let wide = f.len() > 116 && rd32(f, 112) & (1 << 8) != 0;
    if f.len() >= 220 && rd64(f, 212) != 0 {
        // X_PM_TMR_BLK: 0 = memory, 1 = I/O.
        match f[208] {
            0 => return Some((rd64(f, 212), true, wide)),
            1 => return Some((rd64(f, 212), false, wide)),
            _ => {}
        }
    }
    (f.len() >= 80 && rd32(f, 76) != 0).then(|| (rd32(f, 76) as u64, false, wide))
}

#[cfg(target_arch = "aarch64")]
/// The generic interrupt controller: (distributor, CPU interface, GIC version), physical
/// addresses (version 2: GIC-400 on the Raspberry Pi 4, and QEMU's "virt" machine).
pub fn gic() -> Option<(u64, u64, u8)> {
    let m = table(b"APIC")?;
    let (mut gicd, mut gicc, mut ver) = (0u64, 0u64, 2u8);
    let mut o = 44;
    while o + 2 <= m.len() {
        let (kind, len) = (m[o], m[o + 1] as usize);
        if len < 2 || o + len > m.len() {
            break;
        }
        match kind {
            0x0B if len >= 76 && gicc == 0 => gicc = rd64(m, o + 32),
            0x0C if len >= 24 => {
                gicd = rd64(m, o + 8);
                if m[o + 20] != 0 {
                    ver = m[o + 20];
                }
            }
            _ => {}
        }
        o += len;
    }
    (gicd != 0).then_some((gicd, gicc, ver))
}

#[cfg(target_arch = "aarch64")]
/// How many cores the firmware lists (enabled ones).
pub fn cpu_count() -> usize {
    let Some(m) = table(b"APIC") else { return 1 };
    let mut n = 0;
    let mut o = 44;
    while o + 2 <= m.len() {
        let (kind, len) = (m[o], m[o + 1] as usize);
        if len < 2 || o + len > m.len() {
            break;
        }
        if kind == 0x0B && len >= 16 && rd32(m, o + 12) & 1 != 0 {
            n += 1;
        }
        o += len;
    }
    n.max(1)
}

#[cfg(target_arch = "aarch64")]
/// PCI configuration space mapped into memory (ECAM): (physical base, segment, first bus,
/// last bus) for each.
pub fn ecam() -> Vec<(u64, u16, u8, u8)> {
    let Some(m) = table(b"MCFG") else { return Vec::new() };
    let mut v = Vec::new();
    let mut o = 44;
    while o + 16 <= m.len() {
        v.push((rd64(m, o), rd16(m, o + 8), m[o + 10], m[o + 11]));
        o += 16;
    }
    v
}

#[cfg(target_arch = "aarch64")]
/// The serial port: (physical address, kind). Kind 3 is an ARM PL011 (QEMU, the Raspberry
/// Pi's main UART); 0x10 the Broadcom "mini UART".
pub fn uart() -> Option<(u64, u8)> {
    let s = table(b"SPCR")?;
    if s.len() < 52 {
        return None;
    }
    let base = rd64(s, 44);
    (base != 0).then_some((base, s[36]))
}

#[cfg(target_arch = "aarch64")]
/// PSCI, the firmware's call for turning off and restarting: through HVC (in a virtual
/// machine) rather than SMC.
pub fn psci_hvc() -> bool {
    table(b"FACP").is_some_and(|f| f.len() > 130 && rd16(f, 129) & 2 != 0)
}
