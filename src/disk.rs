//! Internal disks (NVMe, SATA and IDE). Unlike USB drives these can be written, but Solon
//! only ever writes inside its own library partition (see `library.rs`) and to the
//! partition table when the user confirms creating that partition.
//!
//! A SATA controller can be set (in the firmware) to one of three modes, and laptops ship in
//! all of them: AHCI (class 01:06), "RAID" (01:04; Intel's and AMD's still work like AHCI,
//! so `ahci.rs` drives them) or "ATA"/"IDE" (01:01, `ide.rs`).
//!
//! Disks that make up a RAID volume are put together into one by `raid.rs` (whatever mode
//! the controller is in): the volume is then one of the disks here, and holds its own.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::ahci::{self, AhciPort};
use crate::fs::{BlockDev, FsError};
use crate::ide::{self, IdeDisk};
use crate::nvme::Nvme;
use crate::pci;

pub enum Driver {
    Nvme(Nvme),
    Ahci(AhciPort),
    Ide(IdeDisk),
    Mmc(crate::sdhci::Slot),
    /// A RAID volume made of other disks.
    Raid(Box<crate::raid::Volume>),
}

/// The PC's internal disks. Solon storage writes to its own partition on one; the other
/// partitions' files (a Windows that's installed beside Solon) are read through the same
/// disks by `usb.rs`, which is why they're shared here. One user at a time: Solon storage
/// waits for the lock, a reader that finds it taken reports an error.
pub static INTERNAL: spin::Mutex<Vec<InternalDisk>> = spin::Mutex::new(Vec::new());

pub struct InternalDisk {
    pub name: String,
    pub kind: &'static str,
    pub block_size: usize,
    pub blocks: u64,
    /// The serial number the disk gives (as it gives it; Intel's RAID tells its disks apart
    /// by these).
    pub serial: String,
    driver: Driver,
    /// Its health as asked last, and when (ticks).
    health: Option<(u64, Option<Health>)>,
}

/// What a disk says about its own health: SMART on SATA and IDE disks, the health log on
/// NVMe ones.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Health {
    /// The disk itself says it is failing (an attribute past its threshold; on NVMe a
    /// critical warning, its spare space used up, or its rated life over).
    pub failing: bool,
    pub temp_c: Option<i32>,
    /// Hours it has been switched on.
    pub hours: Option<u64>,
    /// How much of an SSD's rated life is used, in percent.
    pub worn: Option<u8>,
    /// Places the disk can't read (waiting to be replaced, or given up on).
    pub unreadable: u64,
    /// Places it has replaced with spares.
    pub replaced: u64,
    /// A RAID volume (its disks' health together).
    pub volume: bool,
    /// What's wrong with a RAID volume ("has lost one of its disks").
    pub raid: Option<&'static str>,
}

impl Health {
    /// What's wrong, to follow "This disk" (None: nothing the user needs to hear).
    pub fn trouble(&self) -> Option<&'static str> {
        if self.volume {
            self.raid
        } else if self.failing {
            Some("says it is failing")
        } else if self.unreadable > 0 {
            Some("has places it can't read")
        } else if self.replaced >= 100 {
            Some("is wearing out")
        } else {
            None
        }
    }

    /// Whether the user should be told (and should back up).
    pub fn worrying(&self) -> bool {
        self.trouble().is_some()
    }

    /// One line for Disks and the log: "Health: good, 31 °C, 1,204 hours of use".
    pub fn line(&self) -> String {
        if self.volume && self.raid == Some(crate::raid::UNREADABLE) {
            return String::from("This RAID volume can't be read");
        }
        let what = if self.volume { "This RAID volume" } else { "This disk" };
        let mut s = match self.trouble() {
            Some(t) => format!("{} {}: back up your files", what, t),
            None => String::from("Health: good"),
        };
        if let Some(t) = self.temp_c {
            s += &format!(", {} \u{b0}C", t);
        }
        if let Some(h) = self.hours {
            s += &format!(", {} hour{} of use", crate::doc::sheet::fixed(h as f64, 0, true), if h == 1 { "" } else { "s" });
        }
        if let Some(w) = self.worn {
            s += &format!(", {}% of its life used", w);
        }
        s
    }

    /// From an ATA drive's SMART attributes (30 of 12 bytes each from byte 2: the
    /// attribute's number, flags, its value now from 100 or so down, the worst it has
    /// been, and a raw count of six bytes).
    pub fn from_smart(d: &[u8; 512], failing: bool) -> Health {
        let mut h = Health { failing, ..Health::default() };
        let (mut pending, mut gone, mut temp190) = (0u64, 0u64, None);
        for e in d[2..362].chunks_exact(12) {
            let raw = e[5..11].iter().rev().fold(0u64, |a, &b| a << 8 | b as u64);
            match e[0] {
                5 => h.replaced = raw & 0xFFFF_FFFF,
                9 => h.hours = Some(raw & 0xFFFF_FFFF).filter(|v| *v < 1_000_000),
                190 => temp190 = Some((raw & 0xFF) as i32),
                194 => h.temp_c = Some((raw & 0xFF) as i32),
                197 => pending = raw & 0xFFFF_FFFF,
                198 => gone = raw & 0xFFFF_FFFF,
                // What's left of an SSD's life, as different makers number it (the value
                // counts down from 100).
                231 | 233 | 177 | 202 if h.worn.is_none() && (1..=100).contains(&e[3]) => h.worn = Some(100 - e[3]),
                _ => {}
            }
        }
        h.unreadable = pending.max(gone);
        h.temp_c = h.temp_c.or(temp190).filter(|t| (1..120).contains(t));
        h
    }

    /// From an NVMe drive's health log.
    pub fn from_nvme(d: &[u8; 512]) -> Health {
        let kelvin = u16::from_le_bytes([d[1], d[2]]) as i32;
        let le64 = |p: usize| u64::from_le_bytes([d[p], d[p + 1], d[p + 2], d[p + 3], d[p + 4], d[p + 5], d[p + 6], d[p + 7]]);
        let (spare, threshold, used) = (d[3], d[4], d[5]);
        Health {
            // Warnings: spare space low (1), not reliable any more (4), read-only (8).
            failing: d[0] & 0x0D != 0 || spare < threshold || used >= 100,
            temp_c: Some(kelvin - 273).filter(|t| (1..120).contains(t)),
            hours: Some(le64(128)).filter(|v| *v < 1_000_000),
            worn: Some(used.min(100)),
            unreadable: le64(160),
            replaced: 0,
            ..Health::default()
        }
    }
}

/// Boot option "testhealth": every disk says it is failing (to see the warning).
pub static TEST_FAILING: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

impl InternalDisk {
    /// The disk's health, asked of the disk at most every ten minutes.
    pub fn health(&mut self) -> Option<Health> {
        let now = crate::interrupts::TICKS.load(core::sync::atomic::Ordering::Relaxed);
        if let Some((at, h)) = &self.health {
            if now < at + 600 * crate::interrupts::HZ {
                return h.clone();
            }
        }
        let mut h = match &mut self.driver {
            Driver::Ahci(a) => a.smart().map(|(d, failing)| Health::from_smart(&d, failing)),
            Driver::Ide(d) => d.smart().map(|(d, failing)| Health::from_smart(&d, failing)),
            Driver::Nvme(n) => n.health_log().map(|d| Health::from_nvme(&d)),
            Driver::Mmc(_) => None,
            Driver::Raid(v) => v.health(),
        };
        if TEST_FAILING.load(core::sync::atomic::Ordering::Relaxed) {
            h.get_or_insert_with(Health::default).failing = true;
        }
        if self.health.is_none() {
            match &h {
                Some(h) => kprintln!("disk: {}: {}", self.name, h.line()),
                None => kprintln!("disk: {} keeps no health report", self.name),
            }
        }
        self.health = Some((now, h.clone()));
        h
    }

    pub fn size_bytes(&self) -> u64 {
        self.blocks * self.block_size as u64
    }

    fn new(name: String, kind: &'static str, block_size: usize, blocks: u64, serial: String, driver: Driver) -> InternalDisk {
        InternalDisk { name, kind, block_size, blocks, serial, driver, health: None }
    }

    /// A RAID volume as a disk.
    pub fn raid(v: Box<crate::raid::Volume>) -> InternalDisk {
        let (name, kind, bs, blocks) = (v.name.clone(), v.level.kind(), v.block_size, v.blocks);
        InternalDisk::new(name, kind, bs, blocks, String::new(), Driver::Raid(v))
    }

    /// The RAID volume this disk is, if it is one.
    pub fn volume(&self) -> Option<&crate::raid::Volume> {
        match &self.driver {
            Driver::Raid(v) => Some(v),
            _ => None,
        }
    }

    /// Whether Solon may write to it (a RAID volume can be one Solon only reads).
    pub fn writable(&self) -> bool {
        self.volume().is_none_or(|v| v.writable())
    }

    /// A RAID volume being written is marked clean again once writing has stopped for a
    /// few seconds, or now (`force`).
    pub fn settle(&mut self, now: u64, force: bool) {
        if let Driver::Raid(v) = &mut self.driver {
            v.settle(now, force);
        }
    }

    /// Spin down (ATA STANDBY IMMEDIATE); the disk wakes by itself when next used. NVMe
    /// drives look after their own power.
    pub fn standby(&mut self) {
        let r = match &mut self.driver {
            Driver::Ahci(a) => a.standby(),
            Driver::Ide(d) => d.standby(),
            Driver::Raid(v) => {
                v.standby();
                Ok(())
            }
            Driver::Nvme(_) | Driver::Mmc(_) => Ok(()),
        };
        if r.is_err() {
            kprintln!("disk: {} didn't go to standby", self.name);
        }
    }
}

impl BlockDev for InternalDisk {
    fn block_size(&self) -> usize {
        self.block_size
    }
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), FsError> {
        if lba + (buf.len() / self.block_size) as u64 > self.blocks {
            return Err(FsError::Io);
        }
        let r = match &mut self.driver {
            Driver::Nvme(n) => n.read(lba, buf).map_err(|e| e as u32),
            Driver::Ahci(a) => a.read(lba, buf),
            Driver::Ide(d) => d.read(lba, buf),
            Driver::Mmc(m) => m.read_blocks(lba, buf).map_err(|_| 1),
            // (Its disks say what went wrong themselves.)
            Driver::Raid(v) => return v.read(lba, buf),
        };
        r.map_err(|e| {
            kprintln!("disk: {} read error {:#x} at block {}", self.name, e, lba);
            FsError::Io
        })
    }
    fn write_blocks(&mut self, lba: u64, buf: &[u8]) -> Result<(), FsError> {
        if lba + (buf.len() / self.block_size) as u64 > self.blocks {
            return Err(FsError::Io);
        }
        let r = match &mut self.driver {
            Driver::Nvme(n) => n.write(lba, buf).map_err(|e| e as u32),
            Driver::Ahci(a) => a.write(lba, buf),
            Driver::Ide(d) => d.write(lba, buf),
            Driver::Mmc(m) => m.write_blocks(lba, buf).map_err(|_| 1),
            Driver::Raid(v) => return v.write(lba, buf),
        };
        r.map_err(|e| {
            kprintln!("disk: {} write error {:#x} at block {}", self.name, e, lba);
            FsError::Io
        })
    }
    fn flush(&mut self) -> Result<(), FsError> {
        let r = match &mut self.driver {
            Driver::Nvme(n) => n.flush().map_err(|e| e as u32),
            Driver::Ahci(a) => a.flush(),
            Driver::Ide(d) => d.flush(),
            Driver::Mmc(_) => Ok(()),
            Driver::Raid(v) => return v.flush(),
        };
        r.map_err(|e| {
            kprintln!("disk: {} couldn't finish writing (flush error {:#x})", self.name, e);
            FsError::Io
        })
    }
}

/// Find all internal disks.
pub fn scan() -> Vec<InternalDisk> {
    let mut out = Vec::new();
    // The Raspberry Pi 4's SD card slot (EMMC2, not on PCI): its base clock from the firmware.
    #[cfg(target_arch = "aarch64")]
    if crate::firmware::raspberry_pi4() {
        let clock = crate::cpu::pi_clock_rate(12).map(|hz| hz / 1000);
        if let Some(s) = crate::sdhci::init_mmio(0xFE34_0000, "Raspberry Pi SD card slot", clock) {
            let c = s.card.clone().unwrap();
            let name = if c.name.is_empty() { String::from("SD card") } else { format!("SD card {}", c.name) };
            out.push(InternalDisk::new(name, "SD card", 512, c.blocks, String::new(), Driver::Mmc(s)));
        }
    }
    for d in pci::scan() {
        // SD host controllers: eMMC chips are internal disks; card slots go to `usb.rs`.
        if d.class == 0x08 && d.subclass == 0x05 {
            for s in crate::sdhci::init(&d) {
                let Some(c) = s.card.clone() else { continue };
                let name = if c.name.is_empty() { String::from("eMMC storage") } else { format!("eMMC {}", c.name) };
                out.push(InternalDisk::new(name, "eMMC", 512, c.blocks, String::new(), Driver::Mmc(s)));
            }
            continue;
        }
        if d.class != 0x01 {
            continue;
        }
        let behind = if d.domain != 0 { " behind the VMD" } else { "" };
        kprintln!(
            "disk: controller {:04x}:{:04x} at {:02x}:{:02x}.{}{}, class 01:{:02x}:{:02x} ({})",
            d.vendor, d.device, d.bus, d.dev, d.func, behind, d.subclass, d.prog_if, kind_name(d.subclass, d.prog_if)
        );
        if crate::vmd::is_vmd(d.vendor, d.device) {
            kprintln!("disk:   Intel VMD (Rapid Storage): its drives are looked for behind it");
            continue;
        }
        match (d.subclass, d.prog_if) {
            (0x08, 0x02) => match Nvme::init(&d) {
                Some(n) => {
                    let name = if n.model.is_empty() { String::from("NVMe SSD") } else { n.model.clone() };
                    let (bs, blocks, serial) = (n.block_size, n.blocks, n.serial.clone());
                    out.push(InternalDisk::new(name, "NVMe", bs, blocks, serial, Driver::Nvme(n)));
                }
                None => kprintln!("disk: NVMe controller {:04x}:{:04x} failed to start", d.vendor, d.device),
            },
            (0x06, 0x01) => add_sata(&mut out, &d),
            // "RAID On": Intel's Rapid Storage and AMD's RAID are AHCI underneath.
            (0x04, _) if matches!(d.vendor, 0x8086 | 0x1022) && ahci::is_ahci(&d) => add_sata(&mut out, &d),
            (0x04, _) => kprintln!("disk:   a RAID controller Solon has no driver for"),
            (0x01, _) => {
                for disk in ide::init(&d) {
                    let name = if disk.model.is_empty() { String::from("ATA disk") } else { disk.model.clone() };
                    let (bs, blocks, serial) = (disk.block_size, disk.blocks, disk.serial.clone());
                    out.push(InternalDisk::new(name, "SATA", bs, blocks, serial, Driver::Ide(disk)));
                }
            }
            _ => {}
        }
    }
    // Disks that make up a RAID volume become that volume.
    crate::raid::assemble(&mut out);
    for d in &out {
        kprintln!("disk: {} {} {} ({}-byte blocks)", d.kind, d.name, human(d.size_bytes()), d.block_size);
    }
    if out.is_empty() {
        kprintln!("disk: no internal disks found");
    }
    out
}

fn add_sata(out: &mut Vec<InternalDisk>, d: &pci::Device) {
    for p in ahci::init(d) {
        let name = if p.model.is_empty() { String::from("SATA disk") } else { p.model.clone() };
        let (bs, blocks, serial) = (p.block_size, p.blocks, p.serial.clone());
        out.push(InternalDisk::new(name, "SATA", bs, blocks, serial, Driver::Ahci(p)));
    }
}

fn kind_name(subclass: u8, prog_if: u8) -> &'static str {
    match (subclass, prog_if) {
        (0x01, _) => "IDE",
        (0x04, _) => "RAID",
        (0x05, _) => "ATA",
        (0x06, 0x01) => "AHCI SATA",
        (0x06, _) => "SATA",
        (0x07, _) => "SAS",
        (0x08, 0x02) => "NVMe",
        (0x08, _) => "flash",
        _ => "other",
    }
}

pub fn human(n: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    if n < 1000 {
        return format!("{} bytes", n);
    }
    let mut v = n;
    let mut u = 0;
    let mut tenths = 0;
    while v >= 1000 && u < UNITS.len() - 1 {
        tenths = (v % 1000) / 100;
        v /= 1000;
        u += 1;
    }
    format!("{}.{} {}", v, tenths, UNITS[u])
}
