//! Intel's wired network cards: the PCI ones QEMU pretends to be (82540EM, "e1000") and the
//! PCI Express family that followed and is in most Intel-based PCs and laptops (82574L and
//! the ones built into the chipset with a separate PHY: 82567, 82577/8/9, I217, I218, I219;
//! Linux's e1000 and e1000e). All of them take the same simple ("legacy") rings of
//! descriptors, which is what's used here: a ring of buffers to receive into, a ring of
//! frames to send, each a list in memory the card walks by itself.
//!
//! Polled, like the rest of Theos's devices: no interrupts. The card is not touched until
//! the local network is switched on.

use alloc::vec::Vec;

use crate::memory::Dma;
use crate::net::{Mac, Nic};
use crate::pci;

const CTRL: usize = 0x0000;
const STATUS: usize = 0x0008;
const EERD: usize = 0x0014;
const CTRL_EXT: usize = 0x0018;
const IMC: usize = 0x00D8;
const RXCSUM: usize = 0x5000;
const RFCTL: usize = 0x5008;
const MRQC: usize = 0x5818;
const MANC: usize = 0x5820;
const FWSM: usize = 0x5B54;
const RCTL: usize = 0x0100;
const TCTL: usize = 0x0400;
const TIPG: usize = 0x0410;
const RDBAL: usize = 0x2800;
const RDLEN: usize = 0x2808;
const RDH: usize = 0x2810;
const RDT: usize = 0x2818;
const TDBAL: usize = 0x3800;
const TDLEN: usize = 0x3808;
const TDH: usize = 0x3810;
const TDT: usize = 0x3818;
const MTA: usize = 0x5200;
const RAL: usize = 0x5400;

const RING: usize = 64;
const BUF: usize = 2048;

/// The card's kind by its PCI device number: None if it isn't one of these, Some(true) for
/// the ones built into the chipset (which mustn't simply be reset: the firmware has set up
/// their separate PHY chip, and it's left as it is).
pub fn kind(vendor: u16, device: u16) -> Option<bool> {
    if vendor != 0x8086 {
        return None;
    }
    match device {
        // 8254x (PCI and PCI-X), as QEMU's "e1000".
        0x1000..=0x1028 | 0x1075..=0x107C | 0x108A | 0x1099 | 0x10B5 => Some(false),
        // 82571 to 82574 and 82583 (PCI Express cards), as QEMU's "e1000e".
        0x105E..=0x1060 | 0x107D..=0x107F | 0x108B | 0x108C | 0x109A | 0x10A4 | 0x10A5 | 0x10B9 | 0x10BC | 0x10D3 | 0x10D9 | 0x10DA | 0x10F6 | 0x150C => Some(false),
        // 80003ES2LAN.
        0x1096 | 0x1098 | 0x10BA | 0x10BB => Some(false),
        // In the chipset: ICH8 to ICH10 (82562, 82566, 82567), then 82577 to 82579, I217,
        // I218 and the long line of I219s.
        0x1049..=0x104D | 0x10BD | 0x10BF | 0x10C0 | 0x10C2..=0x10C5 | 0x10CB..=0x10CE | 0x10DE | 0x10DF | 0x10E5 | 0x10F5 | 0x1501 | 0x1525 | 0x294C => Some(true),
        0x10EA | 0x10EB | 0x10EF | 0x10F0 | 0x1502 | 0x1503 => Some(true),
        0x153A | 0x153B | 0x155A | 0x1559 | 0x15A0..=0x15A3 => Some(true),
        0x156F | 0x1570 | 0x15B7..=0x15B9 | 0x15D6..=0x15D8 | 0x15E3 | 0x15BB..=0x15BE | 0x15DF..=0x15E2 | 0x15F4 | 0x15F5 | 0x15F9..=0x15FC | 0x0D4C..=0x0D4F | 0x0D53 | 0x0D55 | 0x0DC5..=0x0DC8 | 0x1A1C..=0x1A1F | 0x550A..=0x5511 | 0x57A0 | 0x57A1 | 0x57B3..=0x57BA => Some(true),
        _ => None,
    }
}

pub struct E1000 {
    regs: u64,
    mac: Mac,
    /// A PCI Express kind (has the registers the old PCI ones lack).
    pcie: bool,
    /// Its statistics so far (the card's own counters clear when read).
    stats: [u64; 8],
    rx: Dma,
    tx: Dma,
    rx_bufs: Dma,
    tx_bufs: Dma,
    rx_at: usize,
    tx_at: usize,
}

impl E1000 {
    fn r(&self, off: usize) -> u32 {
        unsafe { core::ptr::read_volatile((self.regs + off as u64) as *const u32) }
    }
    fn w(&self, off: usize, v: u32) {
        unsafe { core::ptr::write_volatile((self.regs + off as u64) as *mut u32, v) }
    }

    /// A word of the card's own little memory (where its address is kept).
    fn eeprom(&self, word: u32) -> Option<u16> {
        // (Two layouts of the same register, by generation: try both.)
        for (start, done, shift) in [(1u32, 1u32 << 4, 8u32), (1, 1 << 1, 2)] {
            self.w(EERD, start | word << shift);
            for _ in 0..2000 {
                let v = self.r(EERD);
                if v & done != 0 {
                    return Some((v >> 16) as u16);
                }
                core::hint::spin_loop();
            }
        }
        None
    }

    /// Take the card over. None if it can't be (no registers, no address).
    pub fn new(dev: &pci::Device, in_chipset: bool) -> Option<E1000> {
        let (base, size) = dev.bar(0)?;
        if base == 0 || size < 0x6000 {
            return None;
        }
        dev.enable();
        let regs = crate::mmio::map_mmio(base, size.min(0x20000));
        let pcie = !matches!(dev.device, 0x1000..=0x1028 | 0x1075..=0x107C | 0x108A | 0x1099 | 0x10B5);
        let mut c = E1000 { regs, mac: [0; 6], pcie, stats: [0; 8], rx: Dma::new(RING * 16, 4096), tx: Dma::new(RING * 16, 4096), rx_bufs: Dma::new(RING * BUF, 4096), tx_bufs: Dma::new(RING * BUF, 4096), rx_at: 0, tx_at: 0 };
        c.w(IMC, 0xFFFF_FFFF);
        // Receiving and sending off while the rings are changed.
        c.w(RCTL, 0);
        c.w(TCTL, 0);
        if !in_chipset {
            // A clean start (the address is read back from the card's memory afterwards).
            c.w(CTRL, c.r(CTRL) | 1 << 26);
            for _ in 0..20 {
                crate::interrupts::sleep_ms(1);
                if c.r(CTRL) & 1 << 26 == 0 {
                    break;
                }
            }
            c.w(IMC, 0xFFFF_FFFF);
        }
        // Its address: as the firmware (or the reset) left it in the first address
        // register, else from its memory.
        let (lo, hi) = (c.r(RAL), c.r(RAL + 4));
        let mut mac = [lo as u8, (lo >> 8) as u8, (lo >> 16) as u8, (lo >> 24) as u8, hi as u8, (hi >> 8) as u8];
        if mac == [0; 6] || mac == [0xFF; 6] {
            let words = [c.eeprom(0)?, c.eeprom(1)?, c.eeprom(2)?];
            mac = [words[0] as u8, (words[0] >> 8) as u8, words[1] as u8, (words[1] >> 8) as u8, words[2] as u8, (words[2] >> 8) as u8];
        }
        if mac == [0; 6] || mac == [0xFF; 6] || mac[0] & 1 != 0 {
            return None;
        }
        c.mac = mac;
        if c.pcie {
            // Tell the card's management firmware (Intel AMT on business laptops) that a
            // driver has taken the card over, as Linux does; otherwise the firmware may go on
            // treating the network as its own.
            c.w(CTRL_EXT, c.r(CTRL_EXT) | 1 << 28);
            // The plain descriptors Theos uses, whatever the firmware's own driver chose
            // (extended ones put the status elsewhere); one receive queue, no offloads.
            c.w(RFCTL, c.r(RFCTL) & !(1 << 15));
            c.w(MRQC, 0);
            c.w(RXCSUM, 0);
            kprintln!("net: Intel card: management firmware {:#010x}, MANC {:#010x}, CTRL_EXT {:#010x}", c.r(FWSM), c.r(MANC), c.r(CTRL_EXT));
        }
        c.w(RAL, u32::from_le_bytes([mac[0], mac[1], mac[2], mac[3]]));
        c.w(RAL + 4, u16::from_le_bytes([mac[4], mac[5]]) as u32 | 1 << 31);
        // The link: let the PHY settle speed and duplex itself, and use what it finds.
        c.w(CTRL, (c.r(CTRL) | 1 << 6 | 1 << 5) & !(1 << 3 | 1 << 7 | 1 << 31 | 1 << 30));
        for k in 0..128 {
            c.w(MTA + k * 4, 0);
        }
        // The ring to receive into: every descriptor points at its buffer.
        for k in 0..RING {
            let d = unsafe { c.rx.ptr::<u64>().add(k * 2) };
            unsafe {
                d.write_volatile(c.rx_bufs.phys() + (k * BUF) as u64);
                d.add(1).write_volatile(0);
            }
        }
        c.w(RDBAL, c.rx.phys() as u32);
        c.w(RDBAL + 4, (c.rx.phys() >> 32) as u32);
        c.w(RDLEN, (RING * 16) as u32);
        c.w(RDH, 0);
        c.w(RDT, RING as u32 - 1);
        // Frames for this card, for everyone, and for groups (printers answer to a group);
        // 2048-byte buffers, the checksum at the end taken off.
        c.w(RCTL, 1 << 1 | 1 << 4 | 1 << 15 | 1 << 26);
        // The ring to send from: all its slots free.
        for k in 0..RING {
            let d = unsafe { c.tx.ptr::<u64>().add(k * 2) };
            unsafe {
                d.write_volatile(c.tx_bufs.phys() + (k * BUF) as u64);
                d.add(1).write_volatile(1 << 32);
            }
        }
        c.w(TDBAL, c.tx.phys() as u32);
        c.w(TDBAL + 4, (c.tx.phys() >> 32) as u32);
        c.w(TDLEN, (RING * 16) as u32);
        c.w(TDH, 0);
        c.w(TDT, 0);
        c.w(TIPG, 10 | 8 << 10 | 6 << 20);
        c.w(TCTL, 1 << 1 | 1 << 3 | 0x0F << 4 | 0x3F << 12);
        Some(c)
    }

    /// Stop receiving and sending (the local network was switched off), and give the card
    /// back to its management firmware.
    pub fn stop(&mut self) {
        self.w(RCTL, 0);
        self.w(TCTL, 0);
        if self.pcie {
            self.w(CTRL_EXT, self.r(CTRL_EXT) & !(1 << 28));
        }
    }

    /// What the card itself has counted, for the log when something doesn't work: frames
    /// sent and received by the card, and where the rings stand.
    pub fn diag(&mut self) -> alloc::string::String {
        // Good frames received, broadcast, multicast, missed (no room), no buffer, CRC
        // errors; good frames sent, all frames sent.
        for (k, reg) in [0x4074usize, 0x4078, 0x407C, 0x4010, 0x40A0, 0x4000, 0x4080, 0x40D4].iter().enumerate() {
            self.stats[k] += self.r(*reg) as u64;
        }
        let s = &self.stats;
        alloc::format!(
            "received {} ({} broadcast, {} multicast, {} missed, {} without a buffer, {} damaged), sent {} of {}; RCTL {:#x} TCTL {:#x} CTRL {:#x} STATUS {:#x}; receive ring {}/{} (Theos at {}), send ring {}/{} (Theos at {})",
            s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7], self.r(RCTL), self.r(TCTL), self.r(CTRL), self.r(STATUS), self.r(RDH), self.r(RDT), self.rx_at, self.r(TDH), self.r(TDT), self.tx_at
        )
    }

    /// What's wired up, for the log.
    pub fn speed(&self) -> Vec<&'static str> {
        let s = self.r(STATUS);
        let mut v = Vec::new();
        v.push(match (s >> 6) & 3 {
            0 => "10 Mbit/s",
            1 => "100 Mbit/s",
            _ => "1000 Mbit/s",
        });
        v.push(if s & 1 != 0 { "full duplex" } else { "half duplex" });
        v
    }
}

impl Nic for E1000 {
    fn mac(&self) -> Mac {
        self.mac
    }

    fn link(&mut self) -> bool {
        self.r(STATUS) & 2 != 0
    }

    fn send(&mut self, frame: &[u8]) -> bool {
        if frame.len() > 1514 || frame.len() < 14 {
            return false;
        }
        let k = self.tx_at;
        let d = unsafe { self.tx.ptr::<u64>().add(k * 2) };
        // (The slot is free once the card has marked its last frame done.)
        if unsafe { d.add(1).read_volatile() } & 1 << 32 == 0 {
            return false;
        }
        unsafe {
            core::ptr::copy_nonoverlapping(frame.as_ptr(), self.tx_bufs.ptr::<u8>().add(k * BUF), frame.len());
            // Length; end of packet, add the checksum, report when done.
            d.add(1).write_volatile(frame.len() as u64 | (1 | 2 | 8) << 24);
        }
        self.tx_at = (k + 1) % RING;
        self.w(TDT, self.tx_at as u32);
        true
    }

    fn receive(&mut self, buf: &mut [u8]) -> Option<usize> {
        let k = self.rx_at;
        let d = unsafe { self.rx.ptr::<u64>().add(k * 2) };
        let v = unsafe { d.add(1).read_volatile() };
        // Done?
        if v & 1 << 32 == 0 {
            return None;
        }
        let len = (v & 0xFFFF) as usize;
        // (A whole frame in one buffer, without errors: anything else is dropped.)
        let good = v & 1 << 33 != 0 && (v >> 40) & 0xFF == 0 && len <= buf.len().min(BUF);
        if good {
            unsafe { core::ptr::copy_nonoverlapping(self.rx_bufs.ptr::<u8>().add(k * BUF), buf.as_mut_ptr(), len) };
        }
        unsafe { d.add(1).write_volatile(0) };
        self.w(RDT, k as u32);
        self.rx_at = (k + 1) % RING;
        if good { Some(len) } else { Some(0) }
    }
}
