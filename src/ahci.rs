//! AHCI (SATA) driver, polled: hard drives and SATA SSDs, and CD/DVD drives (ATAPI: SCSI
//! commands sent in a packet, see `optical.rs`).

use alloc::string::String;
use alloc::vec::Vec;
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{fence, Ordering};

use crate::interrupts::{HZ, TICKS};
use crate::memory::{map_mmio, Dma};
use crate::pci;

pub const MAX_XFER: usize = 64 * 1024;

const ATA_IDENTIFY: u8 = 0xEC;
const ATA_READ_DMA_EXT: u8 = 0x25;
const ATA_WRITE_DMA_EXT: u8 = 0x35;
const ATA_FLUSH_EXT: u8 = 0xEA;
const ATA_PACKET: u8 = 0xA0;
const ATA_IDENTIFY_PACKET: u8 = 0xA1;
/// In a command's error: the drive gave no answer in time (the rest is its status).
pub const TIMED_OUT: u32 = 1 << 31;

pub struct AhciPort {
    /// The feature register for the next command (SMART's sub-commands), then 0 again.
    feature: u8,
    port: u64, // virtual address of this port's registers
    cmd_list: Dma,
    _fis: Dma,
    table: Dma,
    buf: Dma,
    pub blocks: u64,
    pub block_size: usize,
    pub model: String,
    pub serial: String,
}

#[inline]
fn r32(a: u64) -> u32 {
    unsafe { read_volatile(a as *const u32) }
}
#[inline]
fn w32(a: u64, v: u32) {
    unsafe { write_volatile(a as *mut u32, v) }
}

fn ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}

fn wait(ms: u64, mut f: impl FnMut() -> bool) -> bool {
    let end = ticks() + ms * HZ / 1000 + 1;
    while !f() {
        if ticks() > end {
            return false;
        }
        core::hint::spin_loop();
    }
    true
}

/// Whether a controller of another class (RAID) has AHCI registers behind BAR 5.
pub fn is_ahci(dev: &pci::Device) -> bool {
    let Some((bar, size)) = dev.bar(5) else { return false };
    if bar == 0 || size < 0x180 {
        return false;
    }
    dev.enable();
    let hba = map_mmio(bar, size.max(0x1100));
    let (cap, vs) = (r32(hba), r32(hba + 0x10));
    cap != 0xFFFF_FFFF && vs >> 16 == 1
}

/// Find every SATA disk on an AHCI controller.
pub fn init(dev: &pci::Device) -> Vec<AhciPort> {
    let mut out = Vec::new();
    let Some((bar, size)) = dev.bar(5) else {
        kprintln!("ahci: no registers (BAR 5 isn't memory)");
        return out;
    };
    dev.enable();
    let hba = map_mmio(bar, size.max(0x1100));
    // BIOS/OS handoff if supported.
    if r32(hba + 0x24) & 1 != 0 {
        w32(hba + 0x28, r32(hba + 0x28) | 2);
        wait(100, || r32(hba + 0x28) & 1 == 0);
    }
    w32(hba + 0x04, r32(hba + 0x04) | 1 << 31); // AHCI mode
    let pi = r32(hba + 0x0C);
    let vs = r32(hba + 0x10);
    kprintln!("ahci: version {}.{}, ports {:#x}, capabilities {:#010x}", vs >> 16, (vs >> 8) & 0xFF, pi, r32(hba));
    for p in 0..32u64 {
        if pi & (1 << p) == 0 {
            continue;
        }
        let port = hba + 0x100 + p * 0x80;
        if r32(port + 0x28) & 0xF != 3 {
            // The firmware may not have woken this port (it only bothers with the one it
            // boots from): spin the disk up and reset the link, then give it a moment.
            w32(port + 0x18, r32(port + 0x18) | 1 << 1 | 1 << 2); // spin up, power on
            if !wait(20, || r32(port + 0x28) & 0xF == 3) {
                let sctl = r32(port + 0x2C) & !0xF;
                w32(port + 0x2C, sctl | 1); // COMRESET
                wait(2, || false);
                w32(port + 0x2C, sctl);
                wait(150, || r32(port + 0x28) & 0xF == 3);
            }
            w32(port + 0x30, 0xFFFF_FFFF); // clear errors from the reset
        }
        let ssts = r32(port + 0x28);
        if ssts & 0xF != 3 {
            if ssts & 0xF != 0 {
                kprintln!("ahci:   port {}: link not up (status {:#x})", p, ssts);
            }
            continue; // nothing attached
        }
        // The signature arrives with the disk's first message; give it a little time.
        wait(100, || r32(port + 0x24) != 0xFFFF_FFFF);
        let sig = r32(port + 0x24);
        if sig == 0xEB14_0101 {
            match AhciPort::new(port, true) {
                Some(d) => {
                    kprintln!("ahci:   port {}: CD/DVD drive {}", p, d.model);
                    crate::optical::found(crate::optical::Link::Ahci(d));
                }
                None => kprintln!("ahci:   port {}: a CD/DVD drive that didn't identify itself", p),
            }
            continue;
        }
        if sig != 0x0000_0101 && sig != 0xFFFF_FFFF {
            kprintln!("ahci:   port {}: not a disk (signature {:#x}), skipped", p, sig);
            continue;
        }
        match AhciPort::new(port, false) {
            Some(d) => {
                kprintln!("ahci:   port {}: {} (link gen {})", p, d.model, (ssts >> 4) & 0xF);
                out.push(d);
            }
            None => kprintln!("ahci:   port {}: a device that didn't identify itself", p),
        }
    }
    out
}

impl AhciPort {
    fn new(port: u64, atapi: bool) -> Option<AhciPort> {
        // Stop the command engine before changing its memory.
        w32(port + 0x18, r32(port + 0x18) & !1);
        wait(500, || r32(port + 0x18) & (1 << 15) == 0);
        w32(port + 0x18, r32(port + 0x18) & !(1 << 4));
        wait(500, || r32(port + 0x18) & (1 << 14) == 0);

        let cmd_list = Dma::new(1024, 1024);
        let fis = Dma::new(256, 256);
        let table = Dma::new(256, 128);
        let p = cmd_list.phys();
        w32(port + 0x00, p as u32);
        w32(port + 0x04, (p >> 32) as u32);
        let f = fis.phys();
        w32(port + 0x08, f as u32);
        w32(port + 0x0C, (f >> 32) as u32);
        w32(port + 0x30, 0xFFFF_FFFF); // clear errors
        w32(port + 0x10, 0xFFFF_FFFF); // clear interrupt status
        w32(port + 0x14, 0); // no interrupts
        wait(500, || r32(port + 0x20) & 0x88 == 0);
        w32(port + 0x18, r32(port + 0x18) | 1 << 4); // FIS receive
        w32(port + 0x18, r32(port + 0x18) | 1); // start

        let mut d = AhciPort {
            feature: 0,
            port,
            cmd_list,
            _fis: fis,
            table,
            buf: Dma::new(MAX_XFER, MAX_XFER),
            blocks: 0,
            block_size: 512,
            model: String::new(),
            serial: String::new(),
        };
        if atapi {
            d.command(ATA_IDENTIFY_PACKET, 0, 0, 512, false).ok()?;
            let id = d.buf.bytes();
            let model: String = (27..47).flat_map(|w| [id[w * 2 + 1], id[w * 2]]).map(|c| c as char).collect();
            d.model = String::from(model.trim());
            d.block_size = 2048;
            return Some(d);
        }
        if d.command(ATA_IDENTIFY, 0, 0, 512, false).is_err() {
            kprintln!("ahci: a port answered but isn't a disk (skipped)");
            return None;
        }
        let id: Vec<u16> = d.buf.bytes()[..512].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        // Model: words 27..46, two characters per word, high byte first.
        let model: String = id[27..47].iter().flat_map(|w| [(w >> 8) as u8, *w as u8]).map(|c| c as char).collect();
        d.model = String::from(model.trim());
        // Serial number: words 10..19, the same way.
        d.serial = id[10..20].iter().flat_map(|w| [(w >> 8) as u8, *w as u8]).map(|c| c as char).collect();
        if id[83] & (1 << 10) == 0 {
            kprintln!("ahci: {} has no 48-bit addressing; skipped", d.model);
            return None;
        }
        d.blocks = id[100] as u64 | (id[101] as u64) << 16 | (id[102] as u64) << 32 | (id[103] as u64) << 48;
        if id[106] & 0xC000 == 0x4000 && id[106] & (1 << 12) != 0 {
            let words = id[117] as usize | (id[118] as usize) << 16;
            d.block_size = words * 2;
        }
        if !(512..=4096).contains(&d.block_size) || d.blocks == 0 {
            return None;
        }
        Some(d)
    }

    /// One ATA command through slot 0. Data goes through our DMA buffer.
    ///
    /// Disks are given the time the ATA standard asks for: a hard disk that was asleep takes
    /// several seconds to spin up before it answers, and emptying its cache (a flush) may
    /// take longer still. A command that still gets no answer is tried once more after the
    /// port has been reset (reads, writes and flushes do no harm when repeated).
    fn command(&mut self, cmd: u8, lba: u64, count: u16, bytes: usize, write: bool) -> Result<(), u32> {
        let ms = match cmd {
            ATA_IDENTIFY | ATA_IDENTIFY_PACKET => 5000,
            ATA_FLUSH_EXT => 60_000,
            _ => 30_000,
        };
        match self.exec(cmd, lba, count, bytes, write, None, ms) {
            Err(e) if e & TIMED_OUT != 0 && ms > 5000 => {
                kprintln!("ahci: {} gave no answer to command {:#x} in {} s (status {:#x}); trying once more", self.model, cmd, ms / 1000, e & 0xFFFF);
                self.exec(cmd, lba, count, bytes, write, None, ms)
            }
            r => r,
        }
    }

    /// After a command failed or got no answer: stop the port's engine, and if the drive
    /// still says it's busy, reset the link to it (COMRESET) so the next command can run.
    fn recover(&mut self) {
        let port = self.port;
        w32(port + 0x18, r32(port + 0x18) & !1);
        wait(500, || r32(port + 0x18) & (1 << 15) == 0);
        if r32(port + 0x20) & 0x88 != 0 {
            let sctl = r32(port + 0x2C);
            w32(port + 0x2C, (sctl & !0xF) | 1);
            wait(2, || false);
            w32(port + 0x2C, sctl & !0xF);
            let up = wait(1000, || r32(port + 0x28) & 0xF == 3);
            w32(port + 0x30, 0xFFFF_FFFF);
            let ready = up && wait(10_000, || r32(port + 0x20) & 0x88 == 0);
            kprintln!("ahci: {} reset after no answer ({})", self.model, if ready { "ready again" } else { "still not answering" });
        }
        w32(port + 0x30, 0xFFFF_FFFF);
        w32(port + 0x10, 0xFFFF_FFFF);
        w32(port + 0x18, r32(port + 0x18) | 1 << 4);
        w32(port + 0x18, r32(port + 0x18) | 1);
    }

    /// A SCSI command to a CD/DVD drive (12 bytes), reading up to `bytes` into the buffer.
    /// Returns the data. Errors carry the drive's status and error registers.
    pub fn packet(&mut self, cdb: &[u8; 12], bytes: usize, ms: u64) -> Result<&[u8], u32> {
        // Byte count limit in the LBA middle and high registers (used for PIO; harmless here).
        let limit = (bytes.min(0xFFFE) as u64) << 8;
        self.exec(ATA_PACKET, limit, 0, bytes, false, Some(cdb), ms)?;
        Ok(&self.buf.bytes()[..bytes])
    }

    #[allow(clippy::too_many_arguments)]
    fn exec(&mut self, cmd: u8, lba: u64, count: u16, bytes: usize, write: bool, cdb: Option<&[u8; 12]>, ms: u64) -> Result<(), u32> {
        let port = self.port;
        if !wait(1000, || r32(port + 0x20) & 0x88 == 0) {
            // Still busy with something earlier: reset it, and give up only if that fails.
            self.recover();
            if r32(port + 0x20) & 0x88 != 0 {
                return Err(r32(port + 0x20) & 0xFFFF | TIMED_OUT);
            }
        }
        unsafe {
            let t = self.table.ptr::<u8>();
            core::ptr::write_bytes(t, 0, 0x90);
            // Register H2D FIS
            *t = 0x27;
            *t.add(1) = 0x80;
            *t.add(2) = cmd;
            *t.add(3) = core::mem::take(&mut self.feature);
            *t.add(4) = lba as u8;
            *t.add(5) = (lba >> 8) as u8;
            *t.add(6) = (lba >> 16) as u8;
            *t.add(7) = 0x40; // LBA mode
            *t.add(8) = (lba >> 24) as u8;
            *t.add(9) = (lba >> 32) as u8;
            *t.add(10) = (lba >> 40) as u8;
            *t.add(12) = count as u8;
            *t.add(13) = (count >> 8) as u8;
            if let Some(cdb) = cdb {
                // ATAPI: data by DMA, the command itself at 0x40 in the table.
                *t.add(3) = if bytes > 0 { 1 } else { 0 };
                *t.add(7) = 0;
                for (k, b) in cdb.iter().enumerate() {
                    *t.add(0x40 + k) = *b;
                }
            }
            // One PRD entry
            let prd = t.add(0x80) as *mut u32;
            let b = self.buf.phys();
            write_volatile(prd, b as u32);
            write_volatile(prd.add(1), (b >> 32) as u32);
            write_volatile(prd.add(3), (bytes.max(2) as u32 - 1) & 0x3F_FFFF);
            // Command header 0
            let h = self.cmd_list.ptr::<u32>();
            let prdtl = if bytes > 0 { 1u32 } else { 0 };
            write_volatile(h, 5 | (cdb.is_some() as u32) << 5 | (write as u32) << 6 | prdtl << 16);
            write_volatile(h.add(1), 0);
            let tp = self.table.phys();
            write_volatile(h.add(2), tp as u32);
            write_volatile(h.add(3), (tp >> 32) as u32);
        }
        fence(Ordering::SeqCst);
        w32(port + 0x10, 0xFFFF_FFFF);
        w32(port + 0x38, 1);
        let ok = wait(ms, || r32(port + 0x38) & 1 == 0 || r32(port + 0x10) & (1 << 30) != 0);
        if !ok || r32(port + 0x10) & (1 << 30) != 0 || r32(port + 0x20) & 1 != 0 {
            let tfd = r32(port + 0x20) & 0xFFFF;
            self.recover();
            return Err(if ok { tfd } else { tfd | TIMED_OUT });
        }
        Ok(())
    }

    pub fn read(&mut self, lba: u64, out: &mut [u8]) -> Result<(), u32> {
        let per = MAX_XFER / self.block_size;
        let total = out.len() / self.block_size;
        let mut done = 0;
        while done < total {
            let n = (total - done).min(per);
            let bytes = n * self.block_size;
            self.command(ATA_READ_DMA_EXT, lba + done as u64, n as u16, bytes, false)?;
            out[done * self.block_size..done * self.block_size + bytes].copy_from_slice(&self.buf.bytes()[..bytes]);
            done += n;
        }
        Ok(())
    }

    pub fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), u32> {
        let per = MAX_XFER / self.block_size;
        let total = data.len() / self.block_size;
        let mut done = 0;
        while done < total {
            let n = (total - done).min(per);
            let bytes = n * self.block_size;
            self.buf.bytes_mut()[..bytes].copy_from_slice(&data[done * self.block_size..done * self.block_size + bytes]);
            self.command(ATA_WRITE_DMA_EXT, lba + done as u64, n as u16, bytes, true)?;
            done += n;
        }
        Ok(())
    }

    pub fn flush(&mut self) -> Result<(), u32> {
        self.command(ATA_FLUSH_EXT, 0, 0, 0, false)
    }

    /// The drive's own health report (SMART): its table of attributes, and whether the
    /// drive itself says it's failing. None if it keeps no such report.
    pub fn smart(&mut self) -> Option<([u8; 512], bool)> {
        const SMART: u8 = 0xB0;
        // (The sub-command goes in the feature register; 4F and C2 are SMART's password.)
        const KEY: u64 = 0xC2_4F00;
        self.feature = 0xD8; // switch the reports on (most drives have them on already)
        let _ = self.exec(SMART, KEY, 0, 0, false, None, 5000);
        self.feature = 0xD0; // read the attributes
        self.exec(SMART, KEY, 1, 512, false, None, 5000).ok()?;
        let mut data = [0u8; 512];
        data.copy_from_slice(&self.buf.bytes()[..512]);
        // "Return status": the drive answers with the password as it was, or changed to
        // F4 2C if an attribute has passed its threshold. The answer is in the register
        // FIS the port received (at 0x40 in its receive area).
        self.feature = 0xDA;
        let failing = self.exec(SMART, KEY, 0, 0, false, None, 5000).is_ok() && {
            let f = unsafe { core::slice::from_raw_parts(self._fis.ptr::<u8>().add(0x40), 20) };
            f[0] == 0x34 && f[5] == 0xF4 && f[6] == 0x2C
        };
        Some((data, failing))
    }

    /// STANDBY IMMEDIATE (after a flush, so nothing is lost).
    pub fn standby(&mut self) -> Result<(), u32> {
        self.flush()?;
        self.command(0xE0, 0, 0, 0, false)
    }
}
