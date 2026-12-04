//! USB mass storage: Bulk-Only Transport carrying SCSI commands. READ ONLY:
//! no write command is ever sent, so a plugged-in drive is never modified. USB CD and DVD
//! drives are found here too and handed to `optical.rs`, which sends their commands through
//! `packet`.
//!
//! A card reader with several slots (SD, CompactFlash, Memory Stick...) shows each slot as
//! a "logical unit" (LUN) of the same device: each becomes a drive of its own. A slot with no
//! card in says "not ready" until one goes in; `usb.rs` keeps asking.

use alloc::string::String;

use crate::memory::Dma;
use crate::hc::Hc;
use crate::xhci::{dma_buf, UsbError};

/// Largest single READ: one DMA buffer, which must not cross a 64 KiB boundary.
pub const MAX_XFER: usize = 64 * 1024;
/// How long a write may take (data and status): slow sticks and cards pause now and then.
const WRITE_MS: u64 = 20_000;

pub struct MassStorage {
    pub slot: u8,
    dci_in: u8,
    dci_out: u8,
    ep_in_addr: u8,
    ep_out_addr: u8,
    interface: u8,
    /// Which logical unit (a card reader's slot) this is.
    pub lun: u8,
    /// INQUIRY says the medium can be taken out (cards, and most sticks too).
    pub removable: bool,
    /// A card reader's slot: watched for its card being taken out.
    pub watch: bool,
    tag: u32,
    pub block_size: u32,
    pub blocks: u64,
    pub vendor: String,
    pub product: String,
    /// What INQUIRY says it is: 0 a disk, 5 a CD/DVD drive.
    pub device_type: u8,
    /// Commands padded to 12 bytes (drives that speak ATAPI over USB: subclass 2 and 5).
    pub pad12: bool,
    cbw: Dma,
    csw: Dma,
    data: Dma,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IoError {
    Usb(UsbError),
    /// The device reported the command failed (CSW status).
    CommandFailed,
    Protocol,
    NotReady,
}

impl From<UsbError> for IoError {
    fn from(e: UsbError) -> Self {
        IoError::Usb(e)
    }
}

fn ascii(b: &[u8]) -> String {
    let s: String = b.iter().map(|&c| if (0x20..0x7F).contains(&c) { c as char } else { ' ' }).collect();
    String::from(s.trim())
}

impl MassStorage {
    pub fn new(slot: u8, interface: u8, ep_in: u8, ep_out: u8) -> MassStorage {
        MassStorage {
            slot,
            dci_in: (ep_in & 0xF) * 2 + 1,
            dci_out: (ep_out & 0xF) * 2,
            ep_in_addr: ep_in,
            ep_out_addr: ep_out,
            interface,
            lun: 0,
            removable: false,
            watch: false,
            tag: 1,
            block_size: 512,
            blocks: 0,
            vendor: String::new(),
            product: String::new(),
            device_type: 0,
            pad12: false,
            cbw: dma_buf(64),
            csw: dma_buf(64),
            data: Dma::new(MAX_XFER, MAX_XFER),
        }
    }

    /// How many logical units (slots) the device has: GET MAX LUN, plus one. A device that
    /// doesn't know the request has one.
    pub fn units(&self, hc: &mut Hc) -> u8 {
        let buf = dma_buf(16);
        match hc.control(self.slot, 0xA1, 0xFE, 0, self.interface as u16, Some((&buf, 1))) {
            Ok(_) => (buf.bytes()[0] & 0x0F) + 1,
            Err(_) => {
                // (A stall here is normal; the control endpoint takes the next request.)
                1
            }
        }
    }

    /// The same device's logical unit `lun` (its own buffers; the endpoints are shared).
    pub fn unit(&self, lun: u8) -> MassStorage {
        let mut m = MassStorage::new(self.slot, self.interface, self.ep_in_addr, self.ep_out_addr);
        m.lun = lun;
        m.pad12 = self.pad12;
        m
    }

    /// INQUIRY only: what the unit is called and what kind it is.
    pub fn inquire(&mut self, hc: &mut Hc) -> Result<(), IoError> {
        let mut cb = [0u8; 6];
        cb[0] = 0x12;
        cb[4] = 36;
        let n = self.command(hc, &cb, true, 36)?;
        if n >= 32 {
            let d = self.data.bytes();
            self.device_type = d[0] & 0x1F;
            self.removable = d[1] & 0x80 != 0;
            self.vendor = ascii(&d[8..16]);
            self.product = ascii(&d[16..32]);
        }
        Ok(())
    }

    /// TEST UNIT READY: whether there's a medium in and ready (a card in the slot).
    pub fn ready(&mut self, hc: &mut Hc) -> bool {
        if self.command(hc, &[0u8; 6], false, 0).is_ok() {
            return true;
        }
        self.request_sense(hc);
        false
    }

    /// Identify the drive and wait until it's ready.
    pub fn start(&mut self, hc: &mut Hc) -> Result<(), IoError> {
        // INQUIRY: vendor + product names.
        let mut cb = [0u8; 6];
        cb[0] = 0x12;
        cb[4] = 36;
        let n = self.command(hc, &cb, true, 36)?;
        if n >= 32 {
            let d = self.data.bytes();
            self.device_type = d[0] & 0x1F;
            self.removable = d[1] & 0x80 != 0;
            self.vendor = ascii(&d[8..16]);
            self.product = ascii(&d[16..32]);
        }
        // A CD/DVD drive is only ready with a disc in: `optical.rs` keeps asking.
        if self.device_type == 5 {
            return Ok(());
        }

        // Card readers and slow sticks may report "not ready" for a while after plug-in.
        let mut ready = false;
        for _ in 0..20 {
            if self.command(hc, &[0u8; 6], false, 0).is_ok() {
                ready = true;
                break;
            }
            self.request_sense(hc);
            crate::interrupts::sleep_ms(100);
        }
        if !ready {
            return Err(IoError::NotReady);
        }
        self.capacity(hc)
    }

    /// READ CAPACITY: the medium's size and block size.
    pub fn capacity(&mut self, hc: &mut Hc) -> Result<(), IoError> {
        // READ CAPACITY (10), falling back to (16) for drives over 2 TiB.
        let mut cb = [0u8; 10];
        cb[0] = 0x25;
        self.command(hc, &cb, true, 8)?;
        let d = self.data.bytes();
        let last = u32::from_be_bytes([d[0], d[1], d[2], d[3]]);
        self.block_size = u32::from_be_bytes([d[4], d[5], d[6], d[7]]);
        self.blocks = last as u64 + 1;
        if last == 0xFFFF_FFFF {
            let mut cb = [0u8; 16];
            cb[0] = 0x9E;
            cb[1] = 0x10;
            cb[13] = 32;
            self.command(hc, &cb, true, 32)?;
            let d = self.data.bytes();
            self.blocks = u64::from_be_bytes(d[0..8].try_into().unwrap()) + 1;
            self.block_size = u32::from_be_bytes(d[8..12].try_into().unwrap());
        }
        if !(512..=4096).contains(&self.block_size) || !self.block_size.is_power_of_two() {
            return Err(IoError::Protocol);
        }
        Ok(())
    }

    fn request_sense(&mut self, hc: &mut Hc) {
        let mut cb = [0u8; 6];
        cb[0] = 0x03;
        cb[4] = 18;
        let _ = self.command(hc, &cb, true, 18);
    }

    /// Read `out.len() / block_size` blocks starting at `lba`.
    pub fn read(&mut self, hc: &mut Hc, lba: u64, out: &mut [u8]) -> Result<(), IoError> {
        let bs = self.block_size as usize;
        let per = MAX_XFER / bs;
        let mut done = 0usize;
        let total = out.len() / bs;
        while done < total {
            let n = (total - done).min(per);
            let at = lba + done as u64;
            let mut attempt = 0;
            loop {
                let r = if at + n as u64 <= u32::MAX as u64 {
                    let mut cb = [0u8; 10];
                    cb[0] = 0x28; // READ (10)
                    cb[2..6].copy_from_slice(&(at as u32).to_be_bytes());
                    cb[7..9].copy_from_slice(&(n as u16).to_be_bytes());
                    self.command(hc, &cb, true, n * bs)
                } else {
                    let mut cb = [0u8; 16];
                    cb[0] = 0x88; // READ (16)
                    cb[2..10].copy_from_slice(&at.to_be_bytes());
                    cb[10..14].copy_from_slice(&(n as u32).to_be_bytes());
                    self.command(hc, &cb, true, n * bs)
                };
                match r {
                    Ok(got) if got >= n * bs => break,
                    Ok(_) => return Err(IoError::Protocol),
                    Err(IoError::Usb(UsbError::NoDevice)) => return Err(IoError::Usb(UsbError::NoDevice)),
                    Err(e) => {
                        attempt += 1;
                        if attempt >= 3 {
                            return Err(e);
                        }
                        self.request_sense(hc);
                    }
                }
            }
            out[done * bs..(done + n) * bs].copy_from_slice(&self.data.bytes()[..n * bs]);
            done += n;
        }
        Ok(())
    }

    /// Write blocks. Only for Solon's own boot stick (`usb::Usb::boot_disk`) and, when the user
    /// asks, Copy to USB (`usb_create`, add-only) and Erase (`format_drive`, never the boot stick).
    pub fn write(&mut self, hc: &mut Hc, lba: u64, data: &[u8]) -> Result<(), IoError> {
        let bs = self.block_size as usize;
        let per = MAX_XFER / bs;
        let total = data.len() / bs;
        let mut done = 0usize;
        while done < total {
            let n = (total - done).min(per);
            let at = lba + done as u64;
            self.data.bytes_mut()[..n * bs].copy_from_slice(&data[done * bs..(done + n) * bs]);
            let mut attempt = 0;
            loop {
                let r = if at + n as u64 <= u32::MAX as u64 {
                    let mut cb = [0u8; 10];
                    cb[0] = 0x2A; // WRITE (10)
                    cb[2..6].copy_from_slice(&(at as u32).to_be_bytes());
                    cb[7..9].copy_from_slice(&(n as u16).to_be_bytes());
                    self.command_t(hc, &cb, false, n * bs, WRITE_MS)
                } else {
                    let mut cb = [0u8; 16];
                    cb[0] = 0x8A; // WRITE (16)
                    cb[2..10].copy_from_slice(&at.to_be_bytes());
                    cb[10..14].copy_from_slice(&(n as u32).to_be_bytes());
                    self.command_t(hc, &cb, false, n * bs, WRITE_MS)
                };
                match r {
                    Ok(_) => break,
                    Err(IoError::Usb(UsbError::NoDevice)) => return Err(IoError::Usb(UsbError::NoDevice)),
                    Err(e) => {
                        attempt += 1;
                        if attempt >= 3 {
                            return Err(e);
                        }
                        self.request_sense(hc);
                    }
                }
            }
            done += n;
        }
        Ok(())
    }

    /// SYNCHRONIZE CACHE: make sure written data is really on the stick. (Given 30 seconds,
    /// as Linux gives every command: a slow card or stick can take seconds to write out what
    /// it holds.)
    pub fn flush(&mut self, hc: &mut Hc) -> Result<(), IoError> {
        let mut cb = [0u8; 10];
        cb[0] = 0x35;
        match self.command_t(hc, &cb, false, 0, 30_000) {
            Err(IoError::CommandFailed) => Ok(()), // some sticks don't support it; they write through
            r => r.map(|_| ()),
        }
    }

    /// A CD/DVD drive's command (from `optical.rs`): up to `len` bytes back (zeros past what
    /// came), waiting up to `ms` for a disc to spin up.
    pub fn packet(&mut self, hc: &mut Hc, cdb: &[u8; 12], len: usize, ms: u64) -> Result<alloc::vec::Vec<u8>, IoError> {
        // SCSI drives want each command at its own length (by its group); ATAPI ones 12 bytes.
        let n = if self.pad12 {
            12
        } else {
            match cdb[0] >> 5 {
                0 => 6,
                1 | 2 => 10,
                _ => 12,
            }
        };
        let len = len.min(MAX_XFER);
        let got = self.command_t(hc, &cdb[..n], true, len, ms)?;
        let mut v = self.data.bytes()[..got.min(len)].to_vec();
        v.resize(len, 0);
        Ok(v)
    }

    fn command(&mut self, hc: &mut Hc, cb: &[u8], dir_in: bool, len: usize) -> Result<usize, IoError> {
        self.command_t(hc, cb, dir_in, len, 5000)
    }

    /// One Bulk-Only Transport command: CBW out, optional data in, CSW in, the data (and for
    /// a long wait the status too) given up to `ms`. Returns the number of data bytes received.
    fn command_t(&mut self, hc: &mut Hc, cb: &[u8], dir_in: bool, len: usize, ms: u64) -> Result<usize, IoError> {
        let status_ms = if ms > 5000 { ms } else { 2000 };
        if !hc.has_slot(self.slot) {
            return Err(IoError::Usb(UsbError::NoDevice));
        }
        let tag = self.tag;
        self.tag = self.tag.wrapping_add(1);
        {
            let w = self.cbw.bytes_mut();
            w[..31].fill(0);
            w[0..4].copy_from_slice(&0x4342_5355u32.to_le_bytes()); // "USBC"
            w[4..8].copy_from_slice(&tag.to_le_bytes());
            w[8..12].copy_from_slice(&(len as u32).to_le_bytes());
            w[12] = if dir_in { 0x80 } else { 0 };
            w[13] = self.lun & 0x0F;
            w[14] = cb.len() as u8;
            w[15..15 + cb.len()].copy_from_slice(cb);
        }
        if let Err(e) = hc.bulk(self.slot, self.dci_out, self.cbw.phys(), 31, 2000) {
            self.reset_recovery(hc);
            return Err(e.into());
        }

        let mut got = 0;
        if len > 0 && !dir_in {
            // Data out (writes: Solon's own stick, and drives and cards it adds files to).
            match hc.bulk(self.slot, self.dci_out, self.data.phys(), len, ms) {
                Ok(n) => got = n,
                Err(UsbError::Stall) => self.clear_halt(hc, self.dci_out, self.ep_out_addr),
                Err(e) => {
                    self.reset_recovery(hc);
                    return Err(e.into());
                }
            }
        } else if len > 0 {
            match hc.bulk(self.slot, self.dci_in, self.data.phys(), len, ms) {
                Ok(n) => got = n,
                Err(UsbError::Stall) => self.clear_halt(hc, self.dci_in, self.ep_in_addr),
                Err(e) => {
                    self.reset_recovery(hc);
                    return Err(e.into());
                }
            }
        }

        // Status. A stall here is cleared once and retried.
        let mut status = hc.bulk(self.slot, self.dci_in, self.csw.phys(), 13, status_ms);
        if status == Err(UsbError::Stall) {
            self.clear_halt(hc, self.dci_in, self.ep_in_addr);
            status = hc.bulk(self.slot, self.dci_in, self.csw.phys(), 13, status_ms);
        }
        if let Err(e) = status {
            self.reset_recovery(hc);
            return Err(e.into());
        }
        let c = self.csw.bytes();
        if u32::from_le_bytes([c[0], c[1], c[2], c[3]]) != 0x5342_5355 || u32::from_le_bytes([c[4], c[5], c[6], c[7]]) != tag {
            self.reset_recovery(hc);
            return Err(IoError::Protocol);
        }
        match c[12] {
            0 => Ok(got),
            1 => Err(IoError::CommandFailed),
            _ => {
                self.reset_recovery(hc);
                Err(IoError::Protocol)
            }
        }
    }

    fn clear_halt(&mut self, hc: &mut Hc, dci: u8, ep_addr: u8) {
        let _ = hc.recover_endpoint(self.slot, dci);
        let _ = hc.control(self.slot, 0x02, 0x01, 0, ep_addr as u16, None); // CLEAR_FEATURE(ENDPOINT_HALT)
    }

    /// Bulk-Only Mass Storage Reset, then clear both endpoints.
    fn reset_recovery(&mut self, hc: &mut Hc) {
        if !hc.has_slot(self.slot) {
            return;
        }
        let _ = hc.control(self.slot, 0x21, 0xFF, 0, self.interface as u16, None);
        self.clear_halt(hc, self.dci_in, self.ep_in_addr);
        self.clear_halt(hc, self.dci_out, self.ep_out_addr);
    }

    pub fn size_bytes(&self) -> u64 {
        self.blocks * self.block_size as u64
    }
}
