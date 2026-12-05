//! Realtek's wired network cards: RTL8111 and RTL8168 (the gigabit card on most desktop
//! mainboards and in many laptops), RTL8169 (their PCI ancestor), RTL8101/8102/8105 (the
//! 100 Mbit ones) and RTL8125 (2.5 Gbit, which keeps a few registers elsewhere). Linux's
//! r8169 drives them all.
//!
//! Two rings of descriptors, as with Intel's: each says where a buffer is and who owns it
//! at the moment, the card or Solon. Polled, no interrupts; not touched until the local
//! network is switched on.
//!
//! *Written from the chips' register descriptions and not yet tried on a real card* (QEMU
//! has no RTL8168): the log says how starting it went.

use crate::memory::Dma;
use crate::net::{Mac, Nic};
use crate::pci;

const TX_RING: usize = 0x20;
const CMD: usize = 0x37;
const TX_POLL: usize = 0x38;
const TX_POLL_8125: usize = 0x90;
const INTR_MASK: usize = 0x3C;
const INTR_MASK_8125: usize = 0x38;
const TX_CONFIG: usize = 0x40;
const RX_CONFIG: usize = 0x44;
const LOCK: usize = 0x50;
const PHY_STATUS: usize = 0x6C;
const RX_MAX: usize = 0xDA;
const CPLUS: usize = 0xE0;
const RX_RING: usize = 0xE4;
const TX_MAX: usize = 0xEC;

const RING: usize = 64;
const BUF: usize = 2048;
const OWN: u32 = 1 << 31;
const END: u32 = 1 << 30;
const FIRST: u32 = 1 << 29;
const LAST: u32 = 1 << 28;

/// Whether it's one of these cards: Some(true) for the 2.5 Gbit kind.
pub fn kind(vendor: u16, device: u16) -> Option<bool> {
    match (vendor, device) {
        (0x10EC, 0x8168 | 0x8161 | 0x8162 | 0x8169 | 0x8167 | 0x8136 | 0x2502 | 0x2600) => Some(false),
        (0x10EC, 0x8125 | 0x3000) => Some(true),
        // (Other makers' cards built on the RTL8169.)
        (0x1186, 0x4300 | 0x4302) | (0x1259, 0xC107) | (0x16EC, 0x0116) => Some(false),
        _ => None,
    }
}

pub struct Rtl {
    regs: u64,
    mac: Mac,
    fast: bool,
    rx: Dma,
    tx: Dma,
    rx_bufs: Dma,
    tx_bufs: Dma,
    rx_at: usize,
    tx_at: usize,
}

impl Rtl {
    fn r8(&self, off: usize) -> u8 {
        unsafe { core::ptr::read_volatile((self.regs + off as u64) as *const u8) }
    }
    fn w8(&self, off: usize, v: u8) {
        unsafe { core::ptr::write_volatile((self.regs + off as u64) as *mut u8, v) }
    }
    fn r16(&self, off: usize) -> u16 {
        unsafe { core::ptr::read_volatile((self.regs + off as u64) as *const u16) }
    }
    fn w16(&self, off: usize, v: u16) {
        unsafe { core::ptr::write_volatile((self.regs + off as u64) as *mut u16, v) }
    }
    fn w32(&self, off: usize, v: u32) {
        unsafe { core::ptr::write_volatile((self.regs + off as u64) as *mut u32, v) }
    }

    fn desc(ring: &Dma, k: usize) -> *mut u32 {
        unsafe { ring.ptr::<u32>().add(k * 4) }
    }

    /// Take the card over. `fast`: the 2.5 Gbit kind.
    pub fn new(dev: &pci::Device, fast: bool) -> Option<Rtl> {
        // Its registers in memory: the second or third address range, by generation.
        let (base, size) = [2u8, 1, 4, 0].iter().find_map(|&n| dev.bar(n).filter(|b| b.0 != 0 && b.1 >= 256))?;
        dev.enable();
        let regs = crate::mmio::map_mmio(base, size.min(0x1000));
        // (Buffers the card reaches with 32-bit addresses if there are any; else it's told
        // to use 64-bit ones.)
        let low = |n: usize| Dma::below_4g(n, 4096);
        let (rx, tx, rx_bufs, tx_bufs, high) = match (low(RING * 16), low(RING * 16), low(RING * BUF), low(RING * BUF)) {
            (Some(a), Some(b), Some(c), Some(d)) => (a, b, c, d, false),
            _ => (Dma::new(RING * 16, 4096), Dma::new(RING * 16, 4096), Dma::new(RING * BUF, 4096), Dma::new(RING * BUF, 4096), true),
        };
        let mut c = Rtl { regs, mac: [0; 6], fast, rx, tx, rx_bufs, tx_bufs, rx_at: 0, tx_at: 0 };
        // A clean start.
        c.w8(CMD, 0x10);
        let mut reset = false;
        for _ in 0..30 {
            crate::interrupts::sleep_ms(1);
            if c.r8(CMD) & 0x10 == 0 {
                reset = true;
                break;
            }
        }
        if !reset {
            kprintln!("net: the Realtek card didn't come out of its reset");
            return None;
        }
        c.mac = core::array::from_fn(|k| c.r8(k));
        if c.mac == [0; 6] || c.mac == [0xFF; 6] || c.mac[0] & 1 != 0 {
            kprintln!("net: the Realtek card has no address of its own ({:02x?})", c.mac);
            return None;
        }
        // No interrupts; the settings unlocked while they're made.
        if fast {
            c.w32(INTR_MASK_8125, 0);
        } else {
            c.w16(INTR_MASK, 0);
        }
        c.w8(LOCK, 0xC0);
        if high {
            c.w16(CPLUS, c.r16(CPLUS) | 1 << 4);
        }
        // Receive: frames for this card, for everyone and for groups; no limit on how much
        // goes to memory at a time. Send: the standard gap between frames.
        c.w32(RX_CONFIG, if fast { 8 << 27 | 7 << 8 | 0x0E } else { 0xE70E });
        c.w32(TX_CONFIG, 0x0300_0700);
        c.w16(RX_MAX, 0x1FFF);
        if !fast {
            c.w8(TX_MAX, 0x3B);
        }
        for k in 0..RING {
            let end = if k == RING - 1 { END } else { 0 };
            let (r, t) = (Self::desc(&c.rx, k), Self::desc(&c.tx, k));
            let (ra, ta) = (c.rx_bufs.phys() + (k * BUF) as u64, c.tx_bufs.phys() + (k * BUF) as u64);
            unsafe {
                r.add(2).write_volatile(ra as u32);
                r.add(3).write_volatile((ra >> 32) as u32);
                r.add(1).write_volatile(0);
                r.write_volatile(OWN | end | BUF as u32);
                t.add(2).write_volatile(ta as u32);
                t.add(3).write_volatile((ta >> 32) as u32);
                t.add(1).write_volatile(0);
                t.write_volatile(end);
            }
        }
        c.w32(TX_RING, c.tx.phys() as u32);
        c.w32(TX_RING + 4, (c.tx.phys() >> 32) as u32);
        c.w32(RX_RING, c.rx.phys() as u32);
        c.w32(RX_RING + 4, (c.rx.phys() >> 32) as u32);
        // Every group address (printers answer to one).
        c.w32(0x08, 0xFFFF_FFFF);
        c.w32(0x0C, 0xFFFF_FFFF);
        c.w8(CMD, 0x0C);
        c.w8(LOCK, 0);
        kprintln!("net: Realtek card started ({}): status {:#04x}, command {:#04x}", if fast { "RTL8125" } else { "RTL8111/8168/8169" }, c.r8(PHY_STATUS), c.r8(CMD));
        Some(c)
    }

    pub fn stop(&mut self) {
        self.w8(CMD, 0);
    }

    pub fn diag(&mut self) -> alloc::string::String {
        alloc::format!("command {:#04x}, PHY status {:#04x}; Solon at receive {} send {}", self.r8(CMD), self.r8(PHY_STATUS), self.rx_at, self.tx_at)
    }

    pub fn speed(&self) -> &'static str {
        let s = self.r8(PHY_STATUS);
        if s & 0x10 != 0 { "1000 Mbit/s" } else if s & 0x08 != 0 { "100 Mbit/s" } else { "10 Mbit/s" }
    }
}

impl Nic for Rtl {
    fn mac(&self) -> Mac {
        self.mac
    }

    fn link(&mut self) -> bool {
        self.r8(PHY_STATUS) & 0x02 != 0
    }

    fn send(&mut self, frame: &[u8]) -> bool {
        if frame.len() > 1514 || frame.len() < 14 {
            return false;
        }
        let k = self.tx_at;
        let d = Self::desc(&self.tx, k);
        // (Still the card's: the ring is full.)
        if unsafe { d.read_volatile() } & OWN != 0 {
            return false;
        }
        unsafe {
            core::ptr::copy_nonoverlapping(frame.as_ptr(), self.tx_bufs.ptr::<u8>().add(k * BUF), frame.len());
            d.add(1).write_volatile(0);
            d.write_volatile(OWN | FIRST | LAST | if k == RING - 1 { END } else { 0 } | frame.len().max(60) as u32);
        }
        self.tx_at = (k + 1) % RING;
        if self.fast {
            self.w16(TX_POLL_8125, 1);
        } else {
            self.w8(TX_POLL, 0x40);
        }
        true
    }

    fn receive(&mut self, buf: &mut [u8]) -> Option<usize> {
        let k = self.rx_at;
        let d = Self::desc(&self.rx, k);
        let v = unsafe { d.read_volatile() };
        if v & OWN != 0 {
            return None;
        }
        // A whole frame in one buffer, without an error; its length counts the checksum.
        let len = ((v & 0x3FFF) as usize).saturating_sub(4);
        let good = v & (FIRST | LAST) == (FIRST | LAST) && v & 1 << 21 == 0 && len >= 14 && len <= buf.len().min(BUF);
        if good {
            unsafe { core::ptr::copy_nonoverlapping(self.rx_bufs.ptr::<u8>().add(k * BUF), buf.as_mut_ptr(), len) };
        }
        unsafe { d.write_volatile(OWN | if k == RING - 1 { END } else { 0 } | BUF as u32) };
        self.rx_at = (k + 1) % RING;
        if good { Some(len) } else { Some(0) }
    }
}
