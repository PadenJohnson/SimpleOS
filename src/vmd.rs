//! Intel VMD ("Volume Management Device"): with Intel Rapid Storage Technology's "VMD" (or
//! "RAID") setting, which is on by default on most laptops with an 11th-generation Core or newer,
//! the NVMe drives disappear from the computer's PCI bus and sit in a PCI domain of their own
//! behind the VMD controller. Without this, Solon would see no internal disk on those laptops.
//!
//! The VMD controller (one of Intel's device IDs below, class RAID) has three windows (as Linux's
//! `drivers/pci/controller/vmd.c` uses them): BAR 0 is that domain's configuration space, laid
//! out like ECAM; BARs 2 and 4 are memory the devices behind it get their registers in (the
//! first 8 KiB of BAR 4 are the VMD's own). The domain's buses start at 0, 128 or 224 on chips
//! with "bus restrictions" (VMCAP bit 0 at 0x40; VMCONFIG bits 8-9 at 0x44). The firmware
//! normally leaves the drives set up (it started from them); a drive without an address gets
//! one in a window, and the bridge in front of it is numbered and opened to it. Everything else
//! is the ordinary NVMe driver: devices here are `pci::Device`s whose `domain` is not 0.
//!
//! QEMU has no VMD: the boot option "testvmd" moves QEMU's NVMe drives into a pretend VMD
//! domain (reached through the main bus underneath), which checks everything but the VMD's
//! own registers.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};
use spin::Mutex;

use crate::pci::Device;

/// VMD controllers (Linux's list): Skylake and Ice Lake servers, then Tiger Lake, Alder Lake,
/// Raptor Lake, Meteor Lake, Arrow Lake, Lunar Lake, Panther Lake and others.
const IDS: [u16; 10] = [0x201D, 0x28C0, 0x467F, 0x4C3D, 0x7D0B, 0x9A0B, 0xA77F, 0xAD0B, 0xB06F, 0xB60B];

pub fn is_vmd(vendor: u16, device: u16) -> bool {
    vendor == 0x8086 && IDS.contains(&device)
}

/// One VMD domain.
struct Domain {
    /// Its configuration space (virtual address of bus `first`), and its buses.
    cfg: u64,
    first: u8,
    buses: u8,
    /// Memory for devices' registers: (start, end), physical; and where the next goes.
    windows: Vec<(u64, u64)>,
    next: Vec<u64>,
    /// "testvmd": the devices are really on the main bus, at the same numbers.
    pretend: bool,
}

static DOMAINS: Mutex<Vec<Domain>> = Mutex::new(Vec::new());
static PROBED: AtomicBool = AtomicBool::new(false);
static TEST: AtomicBool = AtomicBool::new(false);

/// Boot option "testvmd".
pub fn set_test() {
    TEST.store(true, Relaxed);
}

/// Where a register of a device in domain `domain` (1, 2, ...) is.
pub enum At {
    /// In memory, at this virtual address.
    Mmio(u64),
    /// On the main bus, at these numbers (the pretend VMD).
    Main(u8, u8, u8),
}

pub fn cfg_at(domain: u8, bus: u8, dev: u8, func: u8, off: u8) -> Option<At> {
    let d = DOMAINS.lock();
    let dom = d.get(domain.checked_sub(1)? as usize)?;
    if dom.pretend {
        return Some(At::Main(bus, dev, func));
    }
    if bus < dom.first || bus - dom.first >= dom.buses || dev > 31 || func > 7 {
        return None;
    }
    Some(At::Mmio(dom.cfg + (((bus - dom.first) as u64) << 20 | (dev as u64) << 15 | (func as u64) << 12 | off as u64)))
}

/// Set up each VMD controller on the main bus (once).
fn probe(main: &[Device]) {
    if PROBED.swap(true, Relaxed) {
        return;
    }
    let mut list = Vec::new();
    for d in main.iter().filter(|d| is_vmd(d.vendor, d.device)) {
        d.enable();
        let Some((cfg_phys, cfg_size)) = d.bar(0) else { continue };
        if cfg_phys == 0 || cfg_size < 1 << 20 {
            kprintln!("vmd: {:04x}:{:04x} at {:02x}:{:02x}.{} has no configuration window", d.vendor, d.device, d.bus, d.dev, d.func);
            continue;
        }
        let first = if d.read(0x40) & 1 != 0 { [0u8, 128, 224, 0][((d.read(0x44) >> 8) & 3) as usize] } else { 0 };
        // At most 32 buses are looked at (a laptop has a few).
        let buses = ((cfg_size >> 20).min(256 - first as u64).min(32)) as u8;
        let cfg = crate::memory::map_mmio(cfg_phys, (buses as u64) << 20);
        let mut windows = Vec::new();
        if let Some((p, s)) = d.bar(2).filter(|&(p, s)| p != 0 && s != 0) {
            windows.push((p, p + s - 1));
        }
        if let Some((p, s)) = d.bar(4).filter(|&(p, s)| p != 0 && s > 0x2000) {
            windows.push((p + 0x2000, p + s - 1));
        }
        kprintln!(
            "vmd: Intel VMD {:04x}:{:04x} at {:02x}:{:02x}.{}: drives behind it in domain {}, buses {} to {}, windows {:x?}",
            d.vendor,
            d.device,
            d.bus,
            d.dev,
            d.func,
            list.len() + 1,
            first,
            first as u32 + buses as u32 - 1,
            windows
        );
        let next = windows.iter().map(|w| w.0).collect();
        list.push(Domain { cfg, first, buses, windows, next, pretend: false });
    }
    if list.is_empty() && TEST.load(Relaxed) {
        kprintln!("vmd: a pretend VMD (boot option \"testvmd\"): the NVMe drives move behind it");
        list.push(Domain { cfg: 0, first: 0, buses: 0, windows: Vec::new(), next: Vec::new(), pretend: true });
    }
    *DOMAINS.lock() = list;
}

/// The devices behind every VMD, given the main bus's (the pretend VMD takes its NVMe drives
/// out of `main`). Devices without addresses get them.
pub fn devices(main: &mut Vec<Device>) -> Vec<Device> {
    probe(main);
    let count = DOMAINS.lock().len();
    let mut out = Vec::new();
    for k in 0..count {
        let domain = (k + 1) as u8;
        let (pretend, first, buses) = {
            let d = DOMAINS.lock();
            (d[k].pretend, d[k].first, d[k].buses)
        };
        if pretend {
            let (moved, kept): (Vec<Device>, Vec<Device>) = main.drain(..).partition(|d| d.class == 0x01 && d.subclass == 0x08);
            *main = kept;
            out.extend(moved.into_iter().map(|d| Device { domain, ..d }));
            continue;
        }
        number_bridges(domain, first, buses);
        let mut found = Vec::new();
        for bus in first..first.saturating_add(buses) {
            for dev in 0..32u8 {
                let Some(d) = crate::pci::probe_in(domain, bus, dev, 0) else { continue };
                let multi = (d.read(0x0C) >> 16) & 0x80 != 0;
                found.push(d);
                if multi {
                    found.extend((1..8u8).filter_map(|f| crate::pci::probe_in(domain, bus, dev, f)));
                }
            }
        }
        for d in found.iter().filter(|d| header_type(d) == 0 && d.class == 0x01 && d.subclass == 0x08) {
            give_address(k, d, &found);
        }
        out.extend(found);
    }
    out
}

fn header_type(d: &Device) -> u32 {
    (d.read(0x0C) >> 16) & 0x7F
}

/// Bridges on the domain's first bus that the firmware didn't number: give each the next bus.
fn number_bridges(domain: u8, first: u8, buses: u8) {
    let mut next = first + 1;
    let mut todo = Vec::new();
    for dev in 0..32u8 {
        let Some(d) = crate::pci::probe_in(domain, first, dev, 0) else { continue };
        if header_type(&d) != 1 {
            continue;
        }
        let nums = d.read(0x18);
        let (sec, sub) = ((nums >> 8) & 0xFF, (nums >> 16) & 0xFF);
        if sec != 0 {
            next = next.max(sub as u8 + 1);
        } else {
            todo.push(d);
        }
    }
    for d in todo {
        if next as u32 >= first as u32 + buses as u32 {
            break;
        }
        let nums = d.read(0x18);
        d.write(0x18, (nums & 0xFF00_0000) | (next as u32) << 16 | (next as u32) << 8 | first as u32);
        kprintln!("vmd: bridge {:02x}:{:02x}.{} numbered: bus {}", d.bus, d.dev, d.func, next);
        next += 1;
    }
}

/// A drive whose registers (BAR 0) aren't in one of the VMD's windows gets a place in one (below
/// 4 GiB, where a bridge's ordinary window reaches), and the bridge in front of it is opened to
/// it.
fn give_address(k: usize, d: &Device, all: &[Device]) {
    let Some((now, size)) = d.bar(0) else { return };
    let inside = |a: u64| DOMAINS.lock()[k].windows.iter().any(|&(s, e)| a >= s && a <= e);
    if now != 0 && inside(now) {
        return; // as the firmware left it
    }
    let (base, size) = {
        let size = size.max(0x1000);
        let place = {
            let mut doms = DOMAINS.lock();
            let dom = &mut doms[k];
            (0..dom.windows.len()).find_map(|w| {
                let start = (dom.next[w] + size - 1) & !(size - 1);
                (start + size - 1 <= dom.windows[w].1 && start + size <= 1 << 32).then(|| {
                    dom.next[w] = start + size;
                    start
                })
            })
        };
        let Some(base) = place else {
            kprintln!("vmd: no room in the VMD's windows for {:02x}:{:02x}.{} ({:#x} bytes)", d.bus, d.dev, d.func, size);
            return;
        };
        let lo = d.read(0x10);
        d.write(0x10, (base as u32 & !0xF) | (lo & 0xF));
        if (lo >> 1) & 3 == 2 {
            d.write(0x14, (base >> 32) as u32);
        }
        kprintln!("vmd: {:02x}:{:02x}.{} given its registers at {:#x}", d.bus, d.dev, d.func, base);
        (base, size)
    };
    // The bridge whose secondary bus this is: its (32-bit) memory window must cover them.
    for b in all.iter().filter(|b| header_type(b) == 1 && (b.read(0x18) >> 8) & 0xFF == d.bus as u32) {
        let w = b.read(0x20);
        let (wb, wl) = (((w & 0xFFF0) as u64) << 16, (((w >> 16) & 0xFFF0) as u64) << 16 | 0xF_FFFF);
        if !(base >= wb && base + size - 1 <= wl) {
            let (lo, hi) = (base & !0xF_FFFF, (base + size - 1) | 0xF_FFFF);
            b.write(0x20, ((hi >> 16) as u32 & 0xFFF0) << 16 | ((lo >> 16) as u32 & 0xFFF0));
            kprintln!("vmd: bridge {:02x}:{:02x}.{} opened to {:#x}-{:#x}", b.bus, b.dev, b.func, lo, hi);
        }
        b.write(0x04, (b.read(0x04) & 0xFFFF) | 0x6);
    }
}
