//! SD card slots and eMMC storage on SD host controllers (the standard "SDHCI" interface,
//! PCI class 08:05): the card slot built into most laptops, and the eMMC chip that cheap
//! laptops, tablets and mini PCs keep their storage on.
//!
//! An SD card in a slot shows up like a USB drive (`usb.rs` keeps it with the drives and
//! notices cards going in and coming out); an eMMC chip is an internal disk (`disk.rs`), where
//! Theos storage can be set up.
//!
//! The card is started as the SD and MMC specifications say: reset (CMD0), its voltage
//! (CMD8, then ACMD41 for SD cards, CMD1 for MMC/eMMC), its identity (CMD2) and address (CMD3),
//! its size (CMD9's CSD, or eMMC's EXT_CSD), selected (CMD7), four data lines, and the faster
//! clock its kind allows (SD high speed through CMD6 where the controller can). Blocks move by
//! the controller's simple DMA (SDMA) through a bounce buffer below 4 GiB, many at a time with
//! the controller sending the stop command itself (auto CMD12). Everything is polled.

use crate::fs::{BlockDev, FsError};
use crate::memory::Dma;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::ptr::{read_volatile, write_volatile};
use spin::Mutex;

// Registers (SD Host Controller Simplified Specification).
const SDMA_ADDR: u32 = 0x00;
const BLOCK_SIZE: u32 = 0x04;
const BLOCK_COUNT: u32 = 0x06;
const ARG: u32 = 0x08;
const XFER_MODE: u32 = 0x0C;
const COMMAND: u32 = 0x0E;
const RESPONSE: u32 = 0x10;
const PRESENT: u32 = 0x24;
const HOST_CTL: u32 = 0x28;
const POWER: u32 = 0x29;
const CLOCK: u32 = 0x2C;
const TIMEOUT: u32 = 0x2E;
const RESET: u32 = 0x2F;
const INT_STATUS: u32 = 0x30;
const ERR_STATUS: u32 = 0x32;
const INT_ENABLE: u32 = 0x34;
const ERR_ENABLE: u32 = 0x36;
const INT_SIGNAL: u32 = 0x38;
const ERR_SIGNAL: u32 = 0x3A;
const CAPS: u32 = 0x40;
const VERSION: u32 = 0xFE;

// Response kinds (the command register's low bits: length, CRC check, index check).
const R_NONE: u16 = 0;
const R2: u16 = 0x01 | 0x08;
const R3: u16 = 0x02;
const R1: u16 = 0x02 | 0x08 | 0x10;
const R1B: u16 = 0x03 | 0x08 | 0x10;
const DATA: u16 = 0x20;

/// The bounce buffer: 512 KiB, aligned to 512 KiB so a transfer never crosses SDMA's boundary.
const BOUNCE: usize = 512 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Sd,
    Mmc,
}

/// One slot of a controller (each slot has its own registers).
pub struct Slot {
    pub name: String,
    regs: u64,
    version: u8,
    caps: u64,
    /// The base clock in kHz.
    base_khz: u32,
    bounce: Option<Dma>,
    /// The card in it, once started: its kind, address (RCA), whether blocks are addressed
    /// by number (high capacity) or by byte, its size in 512-byte blocks and its name.
    pub card: Option<Card>,
    /// Card-in state last seen, and when to look next (ticks).
    pub has_card: bool,
    pub next_check: u64,
    pub removable: bool,
}

#[derive(Debug, Clone)]
pub struct Card {
    pub kind: Kind,
    rca: u32,
    high_capacity: bool,
    pub blocks: u64,
    pub name: String,
    /// The write-protect switch on a full-size SD card is on.
    pub locked: bool,
}

unsafe impl Send for Slot {}

/// Removable slots found by `disk::scan` (taken by `usb.rs`).
static FOUND: Mutex<Vec<Slot>> = Mutex::new(Vec::new());

fn delay_ms(ms: u64) {
    let end = crate::cpu::now_us() + ms * 1000;
    while crate::cpu::now_us() < end {
        core::hint::spin_loop();
    }
}

pub fn take() -> Vec<Slot> {
    core::mem::take(&mut *FOUND.lock())
}

/// Start every SD host controller's slots. eMMC chips (and cards in slots that can't be
/// emptied) are returned as internal disks; slots for cards are kept for `take`.
pub fn init(d: &crate::pci::Device) -> Vec<Slot> {
    let mut internal = Vec::new();
    d.enable();
    // How many slots, and the BAR of the first (PCI config 0x40).
    let info = d.read(0x40);
    let slots = ((info >> 4) & 7) + 1;
    let first = (info & 7) as u8;
    for k in 0..slots.min(6) as u8 {
        let Some((bar, size)) = d.bar(first + k) else { continue };
        if bar == 0 {
            continue;
        }
        let regs = crate::memory::map_mmio(bar, size.clamp(0x100, 0x1000));
        let mut s = Slot::new(regs, format!("SD card slot {:04x}:{:04x}.{}", d.vendor, d.device, k));
        let embedded = (s.caps >> 30) & 3 == 1;
        kprintln!(
            "sdhci: {:04x}:{:04x} slot {}: version {}, caps {:#018x} (base clock {} MHz, SDMA {}, {}), {}",
            d.vendor,
            d.device,
            k,
            s.version as u32 + 1,
            s.caps,
            s.base_khz / 1000,
            if s.caps & (1 << 22) != 0 { "yes" } else { "no" },
            if embedded { "embedded" } else { "removable" },
            if s.present() { "a card is in" } else { "empty" }
        );
        if s.present() {
            s.has_card = true;
            match s.start_card() {
                Ok(()) => {}
                Err(e) => kprintln!("sdhci: the card didn't start: {}", e),
            }
        }
        // eMMC (and anything in an embedded slot) is part of the computer.
        let is_internal = embedded || s.card.as_ref().is_some_and(|c| c.kind == Kind::Mmc);
        s.removable = !is_internal;
        if is_internal {
            if s.card.is_some() {
                internal.push(s);
            }
        } else {
            FOUND.lock().push(s);
        }
    }
    internal
}

/// An SD host controller that isn't on PCI (the Raspberry Pi 4's EMMC2, its SD card slot), at
/// `phys`, its base clock in kHz if the controller doesn't say. With a card in, it's the
/// computer's own disk (the Pi starts from it); else a slot for cards (`take`).
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn init_mmio(phys: u64, name: &str, base_khz: Option<u32>) -> Option<Slot> {
    let regs = crate::memory::map_mmio(phys, 0x100);
    let mut s = Slot::new(regs, String::from(name));
    if let Some(k) = base_khz {
        s.base_khz = k;
    }
    kprintln!("sdhci: {} at {:#x}: version {}, caps {:#018x}, base clock {} MHz, {}", name, phys, s.version as u32 + 1, s.caps, s.base_khz / 1000, if s.present() { "a card is in" } else { "empty" });
    if s.present() {
        s.has_card = true;
        if let Err(e) = s.start_card() {
            kprintln!("sdhci: the card didn't start: {}", e);
        }
    }
    if s.card.is_some() {
        s.removable = false;
        return Some(s);
    }
    FOUND.lock().push(s);
    None
}

impl Slot {
    fn new(regs: u64, name: String) -> Slot {
        let mut s = Slot { name, regs, version: 0, caps: 0, base_khz: 0, bounce: None, card: None, has_card: false, next_check: 0, removable: true };
        s.version = (s.r16(VERSION) & 0xFF) as u8;
        s.caps = s.r32(CAPS) as u64 | (s.r32(CAPS + 4) as u64) << 32;
        let mhz = if s.version >= 2 { (s.caps >> 8) & 0xFF } else { (s.caps >> 8) & 0x3F };
        s.base_khz = if mhz == 0 { 50_000 } else { mhz as u32 * 1000 };
        s
    }

    fn r8(&self, off: u32) -> u8 {
        unsafe { read_volatile((self.regs + off as u64) as *const u8) }
    }
    fn r16(&self, off: u32) -> u16 {
        unsafe { read_volatile((self.regs + off as u64) as *const u16) }
    }
    fn r32(&self, off: u32) -> u32 {
        unsafe { read_volatile((self.regs + off as u64) as *const u32) }
    }
    fn w8(&self, off: u32, v: u8) {
        unsafe { write_volatile((self.regs + off as u64) as *mut u8, v) }
    }
    fn w16(&self, off: u32, v: u16) {
        unsafe { write_volatile((self.regs + off as u64) as *mut u16, v) }
    }
    fn w32(&self, off: u32, v: u32) {
        unsafe { write_volatile((self.regs + off as u64) as *mut u32, v) }
    }

    /// A card is in the slot (an embedded slot always has its chip).
    pub fn present(&self) -> bool {
        self.r32(PRESENT) & (1 << 16) != 0 || (self.caps >> 30) & 3 == 1
    }

    fn wait(&self, ms: u64, mut done: impl FnMut(&Self) -> bool) -> bool {
        let end = crate::cpu::now_us() + ms * 1000;
        loop {
            if done(self) {
                return true;
            }
            if crate::cpu::now_us() > end {
                return false;
            }
            core::hint::spin_loop();
        }
    }

    /// Reset (bit 0: everything, 1: the command line, 2: the data lines).
    fn reset(&self, what: u8) {
        self.w8(RESET, what);
        self.wait(100, |s| s.r8(RESET) & what == 0);
    }

    /// The card's clock: the nearest at or below `khz` the divider can make.
    fn set_clock(&self, khz: u32) {
        self.w16(CLOCK, 0);
        let mut div = 0u32; // the clock is base / (2 * div), or base for 0
        if self.base_khz > khz {
            if self.version >= 2 {
                div = self.base_khz.div_ceil(2 * khz).min(1023);
            } else {
                div = 1;
                while div < 128 && self.base_khz / (2 * div) > khz {
                    div *= 2;
                }
            }
        }
        let v = ((div & 0xFF) << 8 | ((div >> 8) & 3) << 6) as u16;
        self.w16(CLOCK, v | 1); // internal clock on
        self.wait(20, |s| s.r16(CLOCK) & 2 != 0);
        self.w16(CLOCK, v | 1 | 4); // the card's clock on
        delay_ms(1);
    }

    /// Power the card at the highest voltage the controller offers (3.3, 3.0 or 1.8 V).
    fn power_on(&self) {
        let sel = if self.caps & (1 << 24) != 0 {
            7
        } else if self.caps & (1 << 25) != 0 {
            6
        } else {
            5
        };
        self.w8(POWER, 0);
        delay_ms(1);
        self.w8(POWER, sel << 1);
        self.w8(POWER, sel << 1 | 1);
        delay_ms(10);
    }

    /// Send a command; its 32-bit response (the first word; R2's whole 120 bits are read
    /// with `response128`).
    fn cmd(&self, index: u8, arg: u32, flags: u16) -> Result<u32, String> {
        let data = flags & DATA != 0;
        let inhibit = if data || flags & 0x03 == 0x03 { 3 } else { 1 };
        if !self.wait(100, |s| s.r32(PRESENT) & inhibit == 0) {
            self.reset(2 | 4);
        }
        self.w16(INT_STATUS, 0xFFFF);
        self.w16(ERR_STATUS, 0xFFFF);
        self.w32(ARG, arg);
        self.w16(COMMAND, (index as u16) << 8 | flags);
        let ok = self.wait(1000, |s| s.r16(INT_STATUS) & 0x8001 != 0);
        let st = self.r16(INT_STATUS);
        if !ok || st & 0x8000 != 0 {
            let err = self.r16(ERR_STATUS);
            self.w16(INT_STATUS, 0xFFFF);
            self.w16(ERR_STATUS, 0xFFFF);
            self.reset(2);
            return Err(format!("CMD{} failed (errors {:#06x}{})", index, err, if ok { "" } else { ", no answer" }));
        }
        self.w16(INT_STATUS, 1);
        // R1b: the card is busy until it says otherwise ("transfer complete").
        if flags & 0x03 == 0x03 && !data {
            self.wait(500, |s| s.r16(INT_STATUS) & 2 != 0);
            self.w16(INT_STATUS, 2);
        }
        Ok(self.r32(RESPONSE))
    }

    /// An R2 response (CID or CSD) as a 128-bit number with the bits where the specification
    /// numbers them (the controller leaves out the CRC byte).
    fn response128(&self) -> u128 {
        let mut r = 0u128;
        for k in 0..4 {
            r |= (self.r32(RESPONSE + k * 4) as u128) << (32 * k);
        }
        r << 8
    }

    fn app_cmd(&self, index: u8, arg: u32, flags: u16) -> Result<u32, String> {
        let rca = self.card.as_ref().map_or(0, |c| c.rca);
        self.cmd(55, rca << 16, R1)?;
        self.cmd(index, arg, flags)
    }

    /// Start the card in the slot: identify it, find its size, and make it ready for blocks.
    pub fn start_card(&mut self) -> Result<(), String> {
        self.card = None;
        self.reset(1);
        self.w16(INT_ENABLE, 0xFFFF);
        self.w16(ERR_ENABLE, 0xFFFF);
        self.w16(INT_SIGNAL, 0);
        self.w16(ERR_SIGNAL, 0);
        self.w8(TIMEOUT, 0x0E);
        self.power_on();
        self.set_clock(400);
        self.w8(HOST_CTL, 0);
        if self.bounce.is_none() {
            self.bounce = Dma::below_4g(BOUNCE, BOUNCE);
        }
        if self.bounce.is_none() {
            return Err(String::from("no memory below 4 GiB for transfers"));
        }
        delay_ms(2);
        self.cmd(0, 0, R_NONE)?;
        // SD cards answer CMD8 (version 2 and later); MMC and eMMC don't.
        let v2 = self.cmd(8, 0x1AA, R1).map(|r| r & 0xFFF == 0x1AA).unwrap_or(false);
        let mut kind = Kind::Sd;
        let mut ocr = 0;
        let sd = self.cmd(55, 0, R1).is_ok();
        if sd {
            let arg = 0x00FF_8000 | if v2 { 1 << 30 } else { 0 };
            let ready = self.wait(1500, |s| {
                ocr = s.app_cmd(41, arg, R3).unwrap_or(0);
                ocr & (1 << 31) != 0
            });
            if !ready {
                return Err(String::from("the SD card didn't power up (ACMD41)"));
            }
        } else {
            kind = Kind::Mmc;
            self.cmd(0, 0, R_NONE)?;
            let ready = self.wait(1500, |s| {
                ocr = s.cmd(1, 0x40FF_8080, R3).unwrap_or(0);
                ocr & (1 << 31) != 0
            });
            if !ready {
                return Err(String::from("neither an SD card nor eMMC answered"));
            }
        }
        let high_capacity = ocr & (1 << 30) != 0;
        self.cmd(2, 0, R2)?;
        let cid = self.response128();
        let rca = match kind {
            Kind::Sd => self.cmd(3, 0, R1)? >> 16,
            Kind::Mmc => {
                self.cmd(3, 1 << 16, R1)?;
                1
            }
        };
        self.cmd(9, rca << 16, R2)?;
        let csd = self.response128();
        let bits = |hi: u32, lo: u32| ((csd >> lo) & ((1u128 << (hi - lo + 1)) - 1)) as u64;
        let mut blocks = if bits(127, 126) == 1 && kind == Kind::Sd {
            (bits(69, 48) + 1) * 1024 // CSD version 2: units of 512 KiB
        } else {
            let bytes = (bits(73, 62) + 1) << (bits(49, 47) + 2) << bits(83, 80);
            bytes / 512
        };
        // The name: SD's product name is CID bits 103-64 (5 letters), MMC's 103-56 (6).
        let n = if kind == Kind::Sd { 5 } else { 6 };
        let name: String = (0..n).map(|k| ((cid >> (96 - 8 * k)) & 0xFF) as u8).map(|b| if b.is_ascii_graphic() || b == b' ' { b as char } else { ' ' }).collect();
        let name = String::from(name.trim());
        self.card = Some(Card { kind, rca, high_capacity, blocks, name, locked: false });
        self.cmd(7, rca << 16, R1B)?;
        if !high_capacity {
            self.cmd(16, 512, R1)?;
        }
        // Four data lines.
        match kind {
            Kind::Sd => {
                self.app_cmd(6, 2, R1)?;
            }
            Kind::Mmc => {
                self.cmd(6, 3 << 24 | 183 << 16 | 1 << 8, R1B)?;
            }
        }
        self.w8(HOST_CTL, self.r8(HOST_CTL) | 2);
        // eMMC bigger than 2 GB: its size is in EXT_CSD (sector count, bytes 212-215).
        if kind == Kind::Mmc {
            self.set_clock(20_000);
            let mut ext = alloc::vec![0u8; 512];
            if self.transfer(8, 0, 1, &mut ext, false).is_ok() {
                let sec = u32::from_le_bytes([ext[212], ext[213], ext[214], ext[215]]) as u64;
                if sec > 0 && high_capacity {
                    blocks = sec;
                }
            }
        }
        // The clock: SD's 25 MHz, or 50 with high speed; eMMC's 26, or 52 with high speed.
        let hs_host = self.caps & (1 << 21) != 0;
        let mut khz = if kind == Kind::Sd { 25_000 } else { 26_000 };
        if hs_host {
            let fast = match kind {
                Kind::Sd => {
                    let mut st = alloc::vec![0u8; 64];
                    self.set_clock(25_000);
                    self.transfer_bytes(6, 0x80FF_FFF1, 64, &mut st).is_ok() && st[16] & 0x0F == 1
                }
                Kind::Mmc => self.cmd(6, 3 << 24 | 185 << 16 | 1 << 8, R1B).is_ok(),
            };
            if fast {
                self.w8(HOST_CTL, self.r8(HOST_CTL) | 4);
                khz = if kind == Kind::Sd { 50_000 } else { 52_000 };
            }
        }
        self.set_clock(khz);
        let locked = kind == Kind::Sd && self.r32(PRESENT) & (1 << 19) == 0;
        if let Some(c) = self.card.as_mut() {
            c.blocks = blocks;
            c.locked = locked;
        }
        let c = self.card.as_ref().unwrap();
        kprintln!(
            "sdhci: {} \"{}\", {} MB, {}, {} MHz{}",
            if kind == Kind::Sd { if high_capacity { "SDHC/SDXC card" } else { "SD card" } } else { "eMMC" },
            c.name,
            c.blocks / 2048,
            if high_capacity { "block addressed" } else { "byte addressed" },
            khz / 1000,
            if locked { ", write-protect switch on" } else { "" }
        );
        Ok(())
    }

    /// A data command reading or writing `count` 512-byte blocks through the bounce buffer.
    fn transfer(&self, index: u8, arg: u32, count: usize, buf: &mut [u8], write: bool) -> Result<(), String> {
        self.transfer_sized(index, arg, 512, count, buf, write)
    }

    /// A data command reading `len` bytes (one block of that size: SD's CMD6 status).
    fn transfer_bytes(&self, index: u8, arg: u32, len: usize, buf: &mut [u8]) -> Result<(), String> {
        self.transfer_sized(index, arg, len, 1, buf, false)
    }

    fn transfer_sized(&self, index: u8, arg: u32, bs: usize, count: usize, buf: &mut [u8], write: bool) -> Result<(), String> {
        let bounce = self.bounce.as_ref().ok_or("no bounce buffer")?;
        let len = bs * count;
        if len > BOUNCE || buf.len() < len {
            return Err(String::from("transfer too big"));
        }
        if write {
            unsafe { core::ptr::copy_nonoverlapping(buf.as_ptr(), bounce.ptr::<u8>(), len) };
        }
        self.w32(SDMA_ADDR, bounce.phys() as u32);
        self.w16(BLOCK_SIZE, 7 << 12 | bs as u16);
        self.w16(BLOCK_COUNT, count as u16);
        // DMA, block count, auto CMD12 for several blocks, direction.
        let multi = count > 1;
        let mode = 1 | 2 | if multi { 4 | 0x20 } else { 0 } | if write { 0 } else { 0x10 };
        self.w16(XFER_MODE, mode);
        let r = self.cmd(index, arg, R1 | DATA);
        if let Err(e) = r {
            self.reset(4);
            return Err(e);
        }
        let ok = self.wait(2000, |s| s.r16(INT_STATUS) & 0x8002 != 0);
        let st = self.r16(INT_STATUS);
        if !ok || st & 0x8000 != 0 {
            let err = self.r16(ERR_STATUS);
            self.w16(INT_STATUS, 0xFFFF);
            self.w16(ERR_STATUS, 0xFFFF);
            self.reset(2 | 4);
            return Err(format!("CMD{} data failed (status {:#06x}, errors {:#06x})", index, st, err));
        }
        self.w16(INT_STATUS, 0xFFFF);
        if !write {
            unsafe { core::ptr::copy_nonoverlapping(bounce.ptr::<u8>(), buf.as_mut_ptr(), len) };
        }
        Ok(())
    }

    fn address(&self, lba: u64) -> u32 {
        match &self.card {
            Some(c) if c.high_capacity => lba as u32,
            _ => (lba * 512) as u32,
        }
    }

    fn blocks(&self) -> u64 {
        self.card.as_ref().map_or(0, |c| c.blocks)
    }

    /// Read or write blocks, in pieces the bounce buffer holds.
    fn rw(&mut self, lba: u64, buf: &mut [u8], write: bool) -> Result<(), FsError> {
        if self.card.is_none() {
            return Err(FsError::Io);
        }
        let n = buf.len() / 512;
        if lba + n as u64 > self.blocks() {
            return Err(FsError::Io);
        }
        let per = BOUNCE / 512;
        let mut done = 0;
        while done < n {
            let k = (n - done).min(per);
            let (index, arg) = (if write { if k > 1 { 25 } else { 24 } } else if k > 1 { 18 } else { 17 }, self.address(lba + done as u64));
            let part = &mut buf[done * 512..(done + k) * 512];
            if let Err(e) = self.transfer(index, arg, k, part, write) {
                kprintln!("sdhci: {} of {} blocks at {} failed: {}", if write { "writing" } else { "reading" }, k, lba + done as u64, e);
                return Err(FsError::Io);
            }
            done += k;
        }
        Ok(())
    }

    /// The card was taken out (or has to be started again).
    pub fn forget(&mut self) {
        self.card = None;
        self.w8(POWER, 0);
    }
}

impl BlockDev for Slot {
    fn block_size(&self) -> usize {
        512
    }
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), FsError> {
        self.rw(lba, buf, false)
    }
    fn write_blocks(&mut self, lba: u64, buf: &[u8]) -> Result<(), FsError> {
        if self.card.as_ref().is_some_and(|c| c.locked) {
            return Err(FsError::ReadOnly);
        }
        let mut copy = Vec::from(buf);
        self.rw(lba, &mut copy, true)
    }
}
