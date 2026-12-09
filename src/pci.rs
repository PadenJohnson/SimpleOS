//! PCI bus scan through the legacy configuration ports (0xCF8 / 0xCFC) on PCs, or through
//! configuration space mapped into memory (ECAM, from the firmware's MCFG table) on 64-bit
//! ARM computers, which have no I/O ports. The Raspberry Pi 4's PCI Express (one lane, with
//! the USB controller on it) is neither: its own registers, see `set_brcm`.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, AtomicU8, Ordering::Relaxed};
use spin::Mutex;
use crate::port::Port;

#[derive(Clone, Copy, Debug)]
pub struct Device {
    /// 0: the computer's own PCI bus; 1 and up: behind an Intel VMD controller (`vmd.rs`).
    pub domain: u8,
    pub bus: u8,
    pub dev: u8,
    pub func: u8,
    pub vendor: u16,
    pub device: u16,
    pub class: u8,
    pub subclass: u8,
    pub prog_if: u8,
}

fn addr(bus: u8, dev: u8, func: u8, off: u8) -> u32 {
    0x8000_0000 | (bus as u32) << 16 | (dev as u32) << 11 | (func as u32) << 8 | (off as u32 & 0xFC)
}

/// The address port and the data port are one pair for the whole machine: the firmware's
/// battery code (`aml.rs`, on another core) uses them too, so each access holds this.
static CONFIG: Mutex<()> = Mutex::new(());

/// Memory-mapped configuration space: its virtual address (bus `ECAM_FIRST`, device 0,
/// function 0) and the buses it covers; 0 when the ports are used.
static ECAM: AtomicU64 = AtomicU64::new(0);
static ECAM_FIRST: AtomicU8 = AtomicU8::new(0);
static ECAM_LAST: AtomicU8 = AtomicU8::new(0);

/// The Raspberry Pi 4's PCI Express controller (Broadcom's): its registers' virtual address
/// (0 if this isn't one). The root port's configuration space is at the start of them; the
/// device behind it (bus 1) is reached through a window at +0x8000, pointed at it by an index
/// register at +0x9000. The firmware has already brought the link up and given the device
/// its addresses.
static BRCM: AtomicU64 = AtomicU64::new(0);
/// What to add to a device's memory address (as PCI sees it) for where the processor sees it.
static MEM_OFFSET: AtomicU64 = AtomicU64::new(0);

/// Use the Raspberry Pi 4's PCI Express controller at `regs` (physical), whose memory window
/// the processor sees at `cpu` and PCI at `pci`.
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn set_brcm(regs: u64, cpu: u64, pci: u64) {
    BRCM.store(crate::memory::map_mmio(regs, 0xA000), Relaxed);
    MEM_OFFSET.store(cpu.wrapping_sub(pci), Relaxed);
    kprintln!("pci: Raspberry Pi 4 PCI Express at {:#x}, memory window {:#x} (PCI {:#x})", regs, cpu, pci);
}

/// Where a register is on the Raspberry Pi 4 (Some(0): no such device). Bus 1's window is
/// pointed at the device first, under `CONFIG` (held by the caller).
fn brcm_at(bus: u8, dev: u8, func: u8, off: u8) -> Option<u64> {
    let base = BRCM.load(Relaxed);
    if base == 0 {
        return None;
    }
    Some(match (bus, dev, func) {
        (0, 0, 0) => base + off as u64,
        (1, 0, _) => {
            unsafe { core::ptr::write_volatile((base + 0x9000) as *mut u32, 1 << 20 | (func as u32) << 12) };
            base + 0x8000 + off as u64
        }
        _ => 0,
    })
}

/// Use memory-mapped configuration space at `phys` for buses `first` to `last` (at most 16
/// of them are mapped: 1 MiB each).
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn set_ecam(phys: u64, first: u8, last: u8) {
    let last = last.min(first.saturating_add(15));
    let size = (last as u64 - first as u64 + 1) << 20;
    ECAM.store(crate::memory::map_mmio(phys, size), Relaxed);
    ECAM_FIRST.store(first, Relaxed);
    ECAM_LAST.store(last, Relaxed);
    kprintln!("pci: configuration space in memory at {:#x}, buses {} to {}", phys, first, last);
}

/// Where a register is in memory-mapped configuration space (None: not there, or the
/// ports are used).
fn ecam_at(bus: u8, dev: u8, func: u8, off: u8) -> Option<u64> {
    let base = ECAM.load(Relaxed);
    if base == 0 {
        return brcm_at(bus, dev, func, off);
    }
    let first = ECAM_FIRST.load(Relaxed);
    if bus < first || bus > ECAM_LAST.load(Relaxed) {
        return Some(0);
    }
    Some(base + (((bus - first) as u64) << 20 | (dev as u64 & 31) << 15 | (func as u64 & 7) << 12 | off as u64))
}

pub fn read32(bus: u8, dev: u8, func: u8, off: u8) -> u32 {
    let _pi = (BRCM.load(Relaxed) != 0).then(|| CONFIG.lock());
    if let Some(a) = ecam_at(bus, dev, func, off & 0xFC) {
        return if a == 0 { 0xFFFF_FFFF } else { unsafe { core::ptr::read_volatile(a as *const u32) } };
    }
    let _g = CONFIG.lock();
    unsafe {
        Port::<u32>::new(0xCF8).write(addr(bus, dev, func, off));
        Port::<u32>::new(0xCFC).read()
    }
}

pub fn write32(bus: u8, dev: u8, func: u8, off: u8, v: u32) {
    let _pi = (BRCM.load(Relaxed) != 0).then(|| CONFIG.lock());
    if let Some(a) = ecam_at(bus, dev, func, off & 0xFC) {
        if a != 0 {
            unsafe { core::ptr::write_volatile(a as *mut u32, v) };
        }
        return;
    }
    let _g = CONFIG.lock();
    unsafe {
        Port::<u32>::new(0xCF8).write(addr(bus, dev, func, off));
        Port::<u32>::new(0xCFC).write(v);
    }
}

/// One byte of configuration space (registers that must be changed a byte at a time).
pub fn read8(bus: u8, dev: u8, func: u8, off: u8) -> u8 {
    let _pi = (BRCM.load(Relaxed) != 0).then(|| CONFIG.lock());
    if let Some(a) = ecam_at(bus, dev, func, off) {
        return if a == 0 { 0xFF } else { unsafe { core::ptr::read_volatile(a as *const u8) } };
    }
    let _g = CONFIG.lock();
    unsafe {
        Port::<u32>::new(0xCF8).write(addr(bus, dev, func, off));
        Port::<u8>::new(0xCFC + (off as u16 & 3)).read()
    }
}

pub fn write8(bus: u8, dev: u8, func: u8, off: u8, v: u8) {
    let _pi = (BRCM.load(Relaxed) != 0).then(|| CONFIG.lock());
    if let Some(a) = ecam_at(bus, dev, func, off) {
        if a != 0 {
            unsafe { core::ptr::write_volatile(a as *mut u8, v) };
        }
        return;
    }
    let _g = CONFIG.lock();
    unsafe {
        Port::<u32>::new(0xCF8).write(addr(bus, dev, func, off));
        Port::<u8>::new(0xCFC + (off as u16 & 3)).write(v);
    }
}

/// Two bytes (an aligned half of a 32-bit register).
pub fn read16(bus: u8, dev: u8, func: u8, off: u8) -> u16 {
    let _pi = (BRCM.load(Relaxed) != 0).then(|| CONFIG.lock());
    if let Some(a) = ecam_at(bus, dev, func, off & 0xFE) {
        return if a == 0 { 0xFFFF } else { unsafe { core::ptr::read_volatile(a as *const u16) } };
    }
    let _g = CONFIG.lock();
    unsafe {
        Port::<u32>::new(0xCF8).write(addr(bus, dev, func, off));
        Port::<u16>::new(0xCFC + (off as u16 & 2)).read()
    }
}

pub fn write16(bus: u8, dev: u8, func: u8, off: u8, v: u16) {
    let _pi = (BRCM.load(Relaxed) != 0).then(|| CONFIG.lock());
    if let Some(a) = ecam_at(bus, dev, func, off & 0xFE) {
        if a != 0 {
            unsafe { core::ptr::write_volatile(a as *mut u16, v) };
        }
        return;
    }
    let _g = CONFIG.lock();
    unsafe {
        Port::<u32>::new(0xCF8).write(addr(bus, dev, func, off));
        Port::<u16>::new(0xCFC + (off as u16 & 2)).write(v);
    }
}

/// Configuration space in any domain (behind an Intel VMD: through its window).
fn dom_read32(domain: u8, bus: u8, dev: u8, func: u8, off: u8) -> u32 {
    if domain == 0 {
        return read32(bus, dev, func, off);
    }
    match crate::vmd::cfg_at(domain, bus, dev, func, off & 0xFC) {
        Some(crate::vmd::At::Mmio(a)) => unsafe { core::ptr::read_volatile(a as *const u32) },
        Some(crate::vmd::At::Main(b, d, f)) => read32(b, d, f, off),
        None => 0xFFFF_FFFF,
    }
}

fn dom_write32(domain: u8, bus: u8, dev: u8, func: u8, off: u8, v: u32) {
    if domain == 0 {
        return write32(bus, dev, func, off, v);
    }
    match crate::vmd::cfg_at(domain, bus, dev, func, off & 0xFC) {
        Some(crate::vmd::At::Mmio(a)) => unsafe { core::ptr::write_volatile(a as *mut u32, v) },
        Some(crate::vmd::At::Main(b, d, f)) => write32(b, d, f, off, v),
        None => {}
    }
}

impl Device {
    pub fn read(&self, off: u8) -> u32 {
        dom_read32(self.domain, self.bus, self.dev, self.func, off)
    }
    pub fn write(&self, off: u8, v: u32) {
        dom_write32(self.domain, self.bus, self.dev, self.func, off, v)
    }
    pub fn read8(&self, off: u8) -> u8 {
        if self.domain == 0 {
            return read8(self.bus, self.dev, self.func, off);
        }
        (self.read(off & 0xFC) >> ((off & 3) * 8)) as u8
    }
    /// Change the bits of byte `off` in `mask` to `v`.
    pub fn mask8(&self, off: u8, mask: u8, v: u8) {
        let old = self.read8(off);
        let new = (old & !mask) | (v & mask);
        if self.domain == 0 {
            return write8(self.bus, self.dev, self.func, off, new);
        }
        let shift = (off & 3) * 8;
        let word = self.read(off & 0xFC);
        self.write(off & 0xFC, (word & !(0xFF << shift)) | (new as u32) << shift);
    }

    /// Physical address and size of a memory BAR (handles 64-bit BARs).
    pub fn bar(&self, n: u8) -> Option<(u64, u64)> {
        let off = 0x10 + n * 4;
        let lo = self.read(off);
        if lo & 1 != 0 {
            return None; // I/O space BAR
        }
        let is64 = (lo >> 1) & 3 == 2;
        // Size: write all ones, read back, restore. Decoding is disabled meanwhile.
        let cmd = self.read(0x04);
        self.write(0x04, cmd & !0b11);
        self.write(off, 0xFFFF_FFFF);
        let size_lo = self.read(off) & !0xF;
        self.write(off, lo);
        let (hi, size_hi) = if is64 {
            let hi = self.read(off + 4);
            self.write(off + 4, 0xFFFF_FFFF);
            let s = self.read(off + 4);
            self.write(off + 4, hi);
            (hi, s)
        } else {
            (0, 0xFFFF_FFFF)
        };
        self.write(0x04, cmd);
        let base = ((hi as u64) << 32 | (lo & !0xF) as u64).wrapping_add(MEM_OFFSET.load(Relaxed));
        let mask = (size_hi as u64) << 32 | size_lo as u64;
        let size = (!mask).wrapping_add(1) & if is64 { u64::MAX } else { 0xFFFF_FFFF };
        Some((base, size))
    }

    /// Enable memory decoding and bus mastering (DMA); disable legacy INTx (we poll).
    pub fn enable(&self) {
        let cmd = self.read(0x04) & 0xFFFF;
        self.write(0x04, cmd | 0b110 | 1 << 10);
    }
}

fn probe(bus: u8, dev: u8, func: u8) -> Option<Device> {
    probe_in(0, bus, dev, func)
}

/// The device at these numbers in a domain, if there is one.
pub fn probe_in(domain: u8, bus: u8, dev: u8, func: u8) -> Option<Device> {
    let id = dom_read32(domain, bus, dev, func, 0);
    if id & 0xFFFF == 0xFFFF {
        return None;
    }
    let class = dom_read32(domain, bus, dev, func, 0x08);
    Some(Device {
        domain,
        bus,
        dev,
        func,
        vendor: id as u16,
        device: (id >> 16) as u16,
        class: (class >> 24) as u8,
        subclass: (class >> 16) as u8,
        prog_if: (class >> 8) as u8,
    })
}

pub fn scan() -> Vec<Device> {
    let mut found = Vec::new();
    for bus in 0..=255u8 {
        for dev in 0..32u8 {
            let Some(d) = probe(bus, dev, 0) else { continue };
            let multi = (read32(bus, dev, 0, 0x0C) >> 16) & 0x80 != 0;
            found.push(d);
            if multi {
                for func in 1..8u8 {
                    if let Some(d) = probe(bus, dev, func) {
                        found.push(d);
                    }
                }
            }
        }
    }
    // The drives behind Intel VMD controllers.
    let behind = crate::vmd::devices(&mut found);
    found.extend(behind);
    found
}

/// Every device's configuration header (its addresses and switches), kept across deep sleep:
/// firmware doesn't always put it back. (domain, bus, dev, func, the 16 dwords).
static SAVED: spin::Mutex<Vec<(u8, u8, u8, u8, [u32; 16])>> = spin::Mutex::new(Vec::new());

/// Every device told to stop reading and writing memory by itself (its bus mastering off),
/// before the memory under it is replaced (a hibernated one put back). `restore_all`, in the
/// Solon that's put back, switches them on again as it knew them.
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (hibernation: PCs only so far)
pub fn quiet_all() {
    for d in scan() {
        let cmd = d.read(4);
        d.write(4, cmd & !0x4 & 0xFFFF);
    }
}

pub fn save_all() {
    let mut v = Vec::new();
    for d in scan() {
        let mut regs = [0u32; 16];
        for (k, r) in regs.iter_mut().enumerate() {
            *r = d.read((k * 4) as u8);
        }
        v.push((d.domain, d.bus, d.dev, d.func, regs));
    }
    *SAVED.lock() = v;
}

/// After deep sleep: bridges (bus numbers) and devices as they were, each woken to full power
/// (D0) and its command register (memory, I/O, bus mastering) last.
pub fn restore_all() {
    let saved = SAVED.lock().clone();
    // (The VMD controllers come first, so the drives behind them can be reached after.)
    for (domain, bus, dev, func, regs) in saved {
        let read32 = |b: u8, d: u8, f: u8, off: u8| dom_read32(domain, b, d, f, off);
        let write32 = |b: u8, d: u8, f: u8, off: u8, v: u32| dom_write32(domain, b, d, f, off, v);
        if read32(bus, dev, func, 0) == 0xFFFF_FFFF {
            continue;
        }
        // Full power first: a device in D3 forgets what's written to it.
        let mut cap = (read32(bus, dev, func, 0x34) & 0xFC) as u8;
        let mut guard = 0;
        while cap != 0 && guard < 48 {
            let v = read32(bus, dev, func, cap);
            if v & 0xFF == 1 {
                let pm = read32(bus, dev, func, cap + 4);
                if pm & 3 != 0 {
                    write32(bus, dev, func, cap + 4, pm & !3);
                    for _ in 0..100_000 {
                        core::hint::spin_loop();
                    }
                }
                break;
            }
            cap = ((v >> 8) & 0xFC) as u8;
            guard += 1;
        }
        for k in (3..16).rev() {
            if read32(bus, dev, func, (k * 4) as u8) != regs[k] {
                write32(bus, dev, func, (k * 4) as u8, regs[k]);
            }
        }
        write32(bus, dev, func, 4, regs[1] & 0xFFFF);
    }
}
