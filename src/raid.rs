//! RAID: several disks acting as one. The firmware's RAID (Intel Rapid Storage, "RAID On" in
//! the firmware's settings, and VMD on newer PCs) and Linux's software RAID (md) keep a
//! description of the volume on each of its disks; Solon reads those, puts the volume back
//! together and shows it as one disk. A Windows installed on a RAID volume can then be read,
//! and Solon storage can be set up on one.
//!
//! - Intel Rapid Storage (its metadata says "Intel Raid ISM Cfg Sig.", in the last blocks of
//!   each disk; laid out as Linux's mdadm reads it, super-intel.c): RAID 0, 1, 5 and 10, two
//!   volumes on the same disks ("Matrix RAID"). Disks are told apart by their serial numbers.
//! - Linux's md RAID (superblocks 0.90, 1.0, 1.1 and 1.2, on whole disks or partitions):
//!   linear, RAID 0, 1, 4, 5, 6 and 10 (its "near" layout, mdadm's own choice).
//!
//! A volume with a disk missing still reads where it can do without that disk (RAID 1 and
//! 10 from the other copy, RAID 4, 5 and 6 from the parity), and a disk that fails a read is
//! read around the same way.
//!
//! Writing: only healthy Intel RAID 0, 1 and 10 volumes are written to (Solon storage on
//! one). While a RAID 1 or 10 is being written, the volume is marked "dirty" in its metadata,
//! and marked clean again a few seconds after the last write (and before the computer goes
//! off or to sleep): after a power cut in between, Rapid Storage checks the copies against
//! each other, as it does after its own. Everything else is only read: RAID 5 (its parity
//! would have to be kept right too), a volume that's missing a disk, is being rebuilt or
//! changed, or was left dirty by the last system that used it, and Linux's arrays.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::Ordering::Relaxed;

use crate::disk::{Health, InternalDisk};
use crate::fs::{part, BlockDev, FsError};
use crate::interrupts::{HZ, TICKS};

/// A disk that's part of a RAID volume (Intel's Matrix RAID puts two volumes on the same
/// disks, and Linux a RAID in each of several partitions, so a disk can be in more than one).
pub type Shared = Arc<spin::Mutex<InternalDisk>>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    /// Disks joined end to end.
    Linear,
    Raid0,
    Raid1,
    /// RAID 4, 5 or 6, and the parity's layout (md's numbering).
    Parity(u8, u32),
    /// RAID 10: copies of each chunk on neighbouring disks (md's "near" layout).
    Raid10(u32),
}

impl Level {
    /// The kind of disk, as Disks shows it ("Inside this computer (RAID 1)").
    pub fn kind(self) -> &'static str {
        match self {
            Level::Linear => "linear RAID",
            Level::Raid0 => "RAID 0",
            Level::Raid1 => "RAID 1",
            Level::Parity(4, _) => "RAID 4",
            Level::Parity(5, _) => "RAID 5",
            Level::Parity(..) => "RAID 6",
            Level::Raid10(_) => "RAID 10",
        }
    }

    /// What it does, in plain words.
    pub fn what(self) -> &'static str {
        match self {
            Level::Linear => "disks joined end to end",
            Level::Raid0 => "files spread over the disks for speed, with no second copy",
            Level::Raid1 => "the same files on each disk",
            Level::Parity(6, _) => "files spread over the disks, with room to lose two",
            Level::Parity(..) => "files spread over the disks, with room to lose one",
            Level::Raid10(_) => "files spread over pairs of disks that copy each other",
        }
    }

    fn redundant(self) -> bool {
        matches!(self, Level::Raid1 | Level::Parity(..) | Level::Raid10(_))
    }
}

/// One disk's part of a volume.
pub struct Member {
    pub disk: Shared,
    /// Where its part starts on the disk (blocks).
    start: u64,
}

/// A disk of the volume, for Disks: its name and how it is.
#[derive(Clone)]
pub struct SlotView {
    pub name: String,
    /// Its serial number, where known (to tell disks of the same model apart).
    pub serial: String,
    pub state: &'static str,
}

impl SlotView {
    /// The disk's name for Disks: with its serial number when another disk of the volume
    /// has the same name (two disks of the same model, as RAID volumes often have).
    pub fn label(&self, all: &[SlotView]) -> String {
        if !self.serial.is_empty() && all.iter().filter(|v| v.name == self.name).count() > 1 {
            format!("{} {}", self.name, self.serial)
        } else {
            self.name.clone()
        }
    }
}

/// One Intel RAID set's metadata as each of its disks holds it (shared by the volumes on the
/// same disks, which all update it).
struct IntelSet {
    copies: Vec<(Shared, Vec<u8>)>,
}

enum Meta {
    None,
    /// The set, and which volume of it this is.
    Intel(Arc<spin::Mutex<IntelSet>>, usize),
}

pub struct Volume {
    pub name: String,
    /// "Intel Rapid Storage" or "Linux".
    pub made_by: &'static str,
    pub level: Level,
    slots: Vec<Option<Member>>,
    pub views: Vec<SlotView>,
    /// Blocks per chunk (Intel calls it a strip).
    chunk: u64,
    /// Linear: each disk's part (blocks).
    sizes: Vec<u64>,
    pub blocks: u64,
    pub block_size: usize,
    /// Why Solon only reads it (None: Solon may write to it).
    pub read_only: Option<&'static str>,
    /// Why it can't be read at all.
    pub broken: Option<&'static str>,
    meta: Meta,
    dirty: bool,
    last_write: u64,
}

/// Where a run of the volume's blocks is.
enum Plan {
    /// Each copy: (slot, block in that disk's part).
    Copies(Vec<(usize, u64)>),
    /// RAID 4/5/6: the data's slot, the parity's and the second parity's (RAID 6), and the
    /// block in each disk's part (the same on all of them).
    Parity { data: usize, q: Option<usize>, at: u64 },
}

fn le16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
fn le64(b: &[u8], o: usize) -> u64 {
    le32(b, o) as u64 | (le32(b, o + 4) as u64) << 32
}
fn put32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}

/// Text up to its first NUL.
fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    b[..end].iter().map(|&c| if (0x20..0x7F).contains(&c) { c as char } else { '?' }).collect()
}

impl Volume {
    fn new(name: String, made_by: &'static str, level: Level, block_size: usize) -> Volume {
        Volume {
            name,
            made_by,
            level,
            slots: Vec::new(),
            views: Vec::new(),
            chunk: 1,
            sizes: Vec::new(),
            blocks: 0,
            block_size,
            read_only: None,
            broken: None,
            meta: Meta::None,
            dirty: false,
            last_write: 0,
        }
    }

    pub fn writable(&self) -> bool {
        self.broken.is_none() && self.read_only.is_none()
    }

    /// Slots without a disk that can be read.
    pub fn missing(&self) -> usize {
        self.slots.iter().filter(|s| s.is_none()).count()
    }

    /// Whether every block can still be read with the disks there are.
    fn enough(&self) -> bool {
        let n = self.slots.len();
        let have = |s: usize| self.slots[s % n].is_some();
        match self.level {
            Level::Linear | Level::Raid0 => self.missing() == 0,
            Level::Raid1 => self.missing() < n,
            Level::Parity(..) => self.missing() <= 1,
            Level::Raid10(k) => (0..n).all(|s| (0..k as usize).any(|j| have(s + j))),
        }
    }

    /// Where volume block `lba` is, and how many blocks from there are in the same place.
    fn locate(&self, lba: u64) -> (u64, Plan) {
        let n = self.slots.len();
        let (chunk_no, off) = (lba / self.chunk, lba % self.chunk);
        let run = self.chunk - off;
        match self.level {
            Level::Linear => {
                let mut base = 0;
                for (s, &len) in self.sizes.iter().enumerate() {
                    if lba < base + len {
                        return (base + len - lba, Plan::Copies(vec![(s, lba - base)]));
                    }
                    base += len;
                }
                (1, Plan::Copies(Vec::new()))
            }
            Level::Raid0 => (run, Plan::Copies(vec![((chunk_no % n as u64) as usize, chunk_no / n as u64 * self.chunk + off)])),
            Level::Raid1 => (self.blocks - lba, Plan::Copies((0..n).map(|s| (s, lba)).collect())),
            Level::Raid10(k) => {
                // As Linux's raid10.c: the copies go on neighbouring disks, on to the next
                // row after the last disk.
                let first = chunk_no * k as u64;
                let (mut dev, row) = ((first % n as u64) as usize, first / n as u64);
                let mut at = row * self.chunk + off;
                let mut copies = Vec::new();
                for _ in 0..k {
                    copies.push((dev, at));
                    dev += 1;
                    if dev >= n {
                        dev = 0;
                        at += self.chunk;
                    }
                }
                (run, Plan::Copies(copies))
            }
            Level::Parity(level, alg) => {
                let (data, _, q, stripe) = parity_layout(level, alg, n, chunk_no);
                (run, Plan::Parity { data, q, at: stripe * self.chunk + off })
            }
        }
    }

    fn read_slot(&self, s: usize, at: u64, buf: &mut [u8]) -> bool {
        match &self.slots[s] {
            Some(m) => m.disk.lock().read_blocks(m.start + at, buf).is_ok(),
            None => false,
        }
    }

    /// RAID 4/5/6: a missing disk's blocks from the others (the parity is everything else
    /// XORed together; RAID 6's second parity isn't needed for one missing disk).
    fn rebuild(&self, missing: usize, q: Option<usize>, at: u64, buf: &mut [u8]) -> Result<(), FsError> {
        buf.fill(0);
        let mut tmp = vec![0u8; buf.len()];
        for s in 0..self.slots.len() {
            if s == missing || Some(s) == q {
                continue;
            }
            if !self.read_slot(s, at, &mut tmp) {
                return Err(FsError::Io);
            }
            for (a, b) in buf.iter_mut().zip(tmp.iter()) {
                *a ^= *b;
            }
        }
        Ok(())
    }

    pub fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), FsError> {
        if self.broken.is_some() {
            return Err(FsError::Io);
        }
        let bs = self.block_size;
        let total = (buf.len() / bs) as u64;
        if lba + total > self.blocks {
            return Err(FsError::Io);
        }
        let mut done = 0u64;
        while done < total {
            let (run, plan) = self.locate(lba + done);
            let n = run.min(total - done);
            let part = &mut buf[done as usize * bs..(done + n) as usize * bs];
            match plan {
                Plan::Copies(list) => {
                    if !list.iter().any(|&(s, at)| self.read_slot(s, at, part)) {
                        return Err(FsError::Io);
                    }
                }
                Plan::Parity { data, q, at } => {
                    if !self.read_slot(data, at, part) {
                        self.rebuild(data, q, at, part)?;
                    }
                }
            }
            done += n;
        }
        Ok(())
    }

    pub fn write(&mut self, lba: u64, buf: &[u8]) -> Result<(), FsError> {
        if !self.writable() {
            return Err(FsError::ReadOnly);
        }
        let bs = self.block_size;
        let total = (buf.len() / bs) as u64;
        if lba + total > self.blocks {
            return Err(FsError::Io);
        }
        if self.level.redundant() && !self.dirty {
            self.mark(true)?;
            self.dirty = true;
        }
        self.last_write = TICKS.load(Relaxed);
        let mut done = 0u64;
        while done < total {
            let (run, plan) = self.locate(lba + done);
            let n = run.min(total - done);
            let part = &buf[done as usize * bs..(done + n) as usize * bs];
            let Plan::Copies(list) = plan else { return Err(FsError::ReadOnly) };
            for (s, at) in list {
                let m = self.slots[s].as_ref().ok_or(FsError::Io)?;
                m.disk.lock().write_blocks(m.start + at, part)?;
            }
            done += n;
        }
        Ok(())
    }

    pub fn flush(&mut self) -> Result<(), FsError> {
        let mut r = Ok(());
        for m in self.slots.iter().flatten() {
            if let Err(e) = m.disk.lock().flush() {
                r = Err(e);
            }
        }
        r
    }

    /// Marked clean again once writing has stopped for a few seconds (`now` in ticks), or
    /// straight away (`force`: turning off, going to sleep).
    pub fn settle(&mut self, now: u64, force: bool) {
        if self.dirty && (force || now >= self.last_write + 3 * HZ) {
            match self.flush().and_then(|_| self.mark(false)) {
                Ok(()) => self.dirty = false,
                Err(e) => kprintln!("raid: \"{}\" couldn't be marked clean: {:?}", self.name, e),
            }
        }
    }

    /// Mark the volume dirty (being written) or clean in its metadata, on every disk.
    fn mark(&mut self, dirty: bool) -> Result<(), FsError> {
        let Meta::Intel(set, dev) = &self.meta else { return Ok(()) };
        // What's written so far is on the disks before the volume is called clean.
        let mut set = set.lock();
        for (disk, mpb) in set.copies.iter_mut() {
            let size = le32(mpb, 0x24) as usize;
            let at = *intel_devs(&mpb[..size]).get(*dev).ok_or(FsError::Corrupt)?;
            mpb[at + 90] = dirty as u8;
            let generation = le32(mpb, 0x2C).wrapping_add(1);
            put32(mpb, 0x2C, generation);
            let sum = intel_checksum(&mpb[..size]);
            put32(mpb, 0x20, sum);
            let mut d = disk.lock();
            let (bs, end) = (d.block_size, d.blocks);
            let blocks = mpb.len() / bs;
            d.write_blocks(end - 2, &mpb[..bs])?;
            if blocks > 1 {
                d.write_blocks(end - 1 - blocks as u64, &mpb[bs..])?;
            }
            d.flush()?;
        }
        Ok(())
    }

    /// What its disks say about their health, and what's wrong with the volume itself.
    pub fn health(&self) -> Option<Health> {
        let mut h = Health { volume: true, ..Health::default() };
        let mut any = false;
        for m in self.slots.iter().flatten() {
            let Some(d) = m.disk.lock().health() else { continue };
            any = true;
            h.failing |= d.failing;
            h.temp_c = h.temp_c.max(d.temp_c);
            h.hours = h.hours.max(d.hours);
            h.worn = h.worn.max(d.worn);
            h.unreadable += d.unreadable;
            h.replaced += d.replaced;
        }
        h.raid = if self.broken.is_some() {
            Some(UNREADABLE)
        } else if self.missing() > 0 && self.level.redundant() {
            Some("has lost one of its disks")
        } else if h.failing {
            Some("has a disk that says it is failing")
        } else if h.unreadable > 0 {
            Some("has a disk with places it can't read")
        } else if h.replaced >= 100 {
            Some("has a disk that is wearing out")
        } else {
            None
        };
        (any || h.raid.is_some()).then_some(h)
    }

    pub fn standby(&mut self) {
        self.settle(0, true);
        for m in self.slots.iter().flatten() {
            m.disk.lock().standby();
        }
    }
}

/// What's wrong with a volume that can't be read (`Health::raid`).
pub const UNREADABLE: &str = "can't be read";

/// RAID 4/5/6 (as Linux's raid5_compute_sector): chunk `c` of the volume is on which disk,
/// with its parity and RAID 6's second parity on which, in which row (stripe).
fn parity_layout(level: u8, alg: u32, n: usize, c: u64) -> (usize, usize, Option<usize>, u64) {
    let data = n - if level == 6 { 2 } else { 1 };
    let stripe = c / data as u64;
    let mut dd = (c % data as u64) as usize;
    let s = (stripe % n as u64) as usize;
    let s1 = (stripe % (n as u64 - 1).max(1)) as usize;
    match (level, alg) {
        (4, _) | (5, 5) => (dd, data, None, stripe),
        (5, 0) => {
            let pd = data - s;
            (if dd >= pd { dd + 1 } else { dd }, pd, None, stripe)
        }
        (5, 1) => (if dd >= s { dd + 1 } else { dd }, s, None, stripe),
        (5, 2) => {
            let pd = data - s;
            ((pd + 1 + dd) % n, pd, None, stripe)
        }
        (5, 3) => ((s + 1 + dd) % n, s, None, stripe),
        (5, _) => (dd + 1, 0, None, stripe),
        (_, 0) | (_, 1) => {
            let pd = if alg == 0 { n - 1 - s } else { s };
            let mut q = pd + 1;
            if pd == n - 1 {
                dd += 1;
                q = 0;
            } else if dd >= pd {
                dd += 2;
            }
            (dd, pd, Some(q), stripe)
        }
        (_, 2) | (_, 3) => {
            let pd = if alg == 2 { n - 1 - s } else { s };
            ((pd + 2 + dd) % n, pd, Some((pd + 1) % n), stripe)
        }
        (_, 4) => (dd + 2, 0, Some(1), stripe),
        (_, 5) => (dd, data, Some(data + 1), stripe),
        (_, 16) | (_, 17) => {
            let pd = if alg == 16 { data - s1 } else { s1 };
            (if dd >= pd { dd + 1 } else { dd }, pd, Some(n - 1), stripe)
        }
        (_, 18) | (_, 19) => {
            let pd = if alg == 18 { data - s1 } else { s1 };
            ((pd + 1 + dd) % (n - 1), pd, Some(n - 1), stripe)
        }
        _ => (dd + 1, 0, Some(n - 1), stripe),
    }
}

/// Parity layouts Solon knows (md's numbering).
fn known_layout(level: u8, alg: u32) -> bool {
    match level {
        4 => true,
        5 => alg <= 5,
        _ => alg <= 5 || (16..=20).contains(&alg),
    }
}

// ---- Intel Rapid Storage ----------------------------------------------------------------

const MPB_SIG: &[u8] = b"Intel Raid ISM Cfg Sig. ";

/// A disk's serial number as Intel's metadata keeps it: no spaces or other unprintable
/// characters, ':' made ';', at most the last 16 characters.
pub fn intel_serial(raw: &str) -> Vec<u8> {
    let v: Vec<u8> = raw.bytes().filter(|&b| b > 0x20 && b < 0x80).map(|b| if b == b':' { b';' } else { b }).collect();
    v[v.len().saturating_sub(16)..].to_vec()
}

fn intel_checksum(m: &[u8]) -> u32 {
    let sum = (0..m.len() / 4).fold(0u32, |a, k| a.wrapping_add(le32(m, 4 * k)));
    sum.wrapping_sub(le32(m, 0x20))
}

/// The metadata in a disk's last blocks: the first block of it is the second-to-last block
/// of the disk, the rest (when it's bigger than a block) just before. In the disk's own
/// block size throughout (4096-byte ones on "4Kn" disks).
fn read_intel(d: &mut InternalDisk) -> Option<Vec<u8>> {
    let bs = d.block_size;
    if d.blocks < 4 {
        return None;
    }
    let mut buf = vec![0u8; bs];
    d.read_blocks(d.blocks - 2, &mut buf).ok()?;
    if &buf[..24] != MPB_SIG {
        return None;
    }
    let size = le32(&buf, 0x24) as usize;
    if size < 264 || size > 2210 * bs || size.div_ceil(bs) as u64 > d.blocks - 2 {
        kprintln!("raid: {}: Intel RAID metadata of an unlikely size ({} bytes)", d.name, size);
        return None;
    }
    let blocks = size.div_ceil(bs);
    if blocks > 1 {
        let mut rest = vec![0u8; (blocks - 1) * bs];
        d.read_blocks(d.blocks - 1 - blocks as u64, &mut rest).ok()?;
        buf.extend_from_slice(&rest);
    }
    if intel_checksum(&buf[..size]) != le32(&buf, 0x20) {
        kprintln!("raid: {}: Intel RAID metadata with a wrong checksum", d.name);
        return None;
    }
    Some(buf)
}

/// Bytes in a map: 48, and 4 for each disk.
fn map_size(m: &[u8], at: usize) -> usize {
    48 + 4 * m[at + 16] as usize
}

/// Where each volume's description starts.
fn intel_devs(m: &[u8]) -> Vec<usize> {
    let mut at = 0xD8 + 48 * m[0x38] as usize;
    let mut out = Vec::new();
    for _ in 0..m[0x39] {
        if at + 164 > m.len() {
            break;
        }
        out.push(at);
        let mut len = 112 + map_size(m, at + 112);
        // Being rebuilt or changed: the map it's changing from comes next.
        if m[at + 88] != 0 && at + len + 48 <= m.len() {
            len += map_size(m, at + len);
        }
        at += len;
    }
    out
}

/// A volume in waiting: everything but its disks, which are still in the scan's list.
struct Proto {
    vol: Volume,
    /// Each slot: (index in the list, where its part starts).
    slots: Vec<Option<(usize, u64)>>,
    /// Intel: which set (index into the sets) and which volume of it.
    intel: Option<(usize, usize)>,
}

/// The Intel RAID sets on these disks (`found`: disk index and its metadata).
fn intel_protos(disks: &[InternalDisk], found: &[(usize, Vec<u8>)], protos: &mut Vec<Proto>, sets: &mut Vec<Vec<(usize, Vec<u8>)>>, used: &mut Vec<usize>) {
    let mut families: Vec<u32> = found.iter().map(|(_, m)| le32(m, 0x28)).collect();
    families.sort();
    families.dedup();
    for fam in families {
        let copies: Vec<&(usize, Vec<u8>)> = found.iter().filter(|(_, m)| le32(m, 0x28) == fam).collect();
        let best = copies.iter().max_by_key(|(_, m)| le32(m, 0x2C)).unwrap();
        let (m, newest) = (&best.1, le32(&best.1, 0x2C));
        let size = le32(m, 0x24) as usize;
        let m = &m[..size];
        // Its disks by their serial numbers, and whether each is here and up to date.
        let nd = m[0x38] as usize;
        let mut table: Vec<(Option<usize>, &'static str, String, String)> = Vec::new();
        for k in 0..nd {
            let e = 0xD8 + 48 * k;
            let serial = &m[e..e + 16];
            let serial = &serial[..serial.iter().position(|&c| c == 0).unwrap_or(16)];
            let status = le32(m, e + 24);
            let here = copies.iter().find(|(i, _)| intel_serial(&disks[*i].serial) == serial);
            let label = here.map(|(i, _)| disks[*i].name.clone()).unwrap_or_else(|| String::from("Disk"));
            let (idx, state) = match here {
                _ if status & 4 != 0 => (None, "failed"),
                None => (None, "missing"),
                Some((_, own)) if le32(own, 0x2C) < newest => (None, "out of date"),
                Some((i, _)) => (Some(*i), "working"),
            };
            table.push((idx, state, label, cstr(serial)));
        }
        kprintln!("raid: Intel RAID set {:08x}: {} disk{}, {} volume{} (metadata written {} times)", fam, nd, if nd == 1 { "" } else { "s" }, m[0x39], if m[0x39] == 1 { "" } else { "s" }, newest);
        let set = sets.len();
        sets.push(copies.iter().filter(|(i, _)| table.iter().any(|t| t.0 == Some(*i))).map(|(i, m)| (*i, m.clone())).collect());
        for (i, _) in &copies {
            used.push(*i);
        }
        for (v, at) in intel_devs(m).into_iter().enumerate() {
            let name = cstr(&m[at..at + 16]);
            let blocks = le32(m, at + 16) as u64 | (le32(m, at + 20) as u64) << 32;
            let (nv_cache, rwh) = (m[at + 42], m[at + 50]);
            let (migrating, migr_type, dirty) = (m[at + 88] != 0, m[at + 89], m[at + 90] & 1 != 0);
            let mp = at + 112;
            let pba = le32(m, mp) as u64 | (le32(m, mp + 20) as u64) << 32;
            let strip = le16(m, mp + 12) as u64;
            let (state, raw_level, n) = (m[mp + 14], m[mp + 15], m[mp + 16] as usize);
            let level = match (raw_level, n) {
                (0, _) => Some(Level::Raid0),
                (1, 2) => Some(Level::Raid1),
                (1, _) | (10, _) => Some(Level::Raid10(2)),
                (5, _) => Some(Level::Parity(5, 0)), // left-asymmetric, as mdadm says
                _ => None,
            };
            let bs = copies.first().map(|(i, _)| disks[*i].block_size).unwrap_or(512);
            let mut vol = Volume::new(if name.is_empty() { String::from("RAID volume") } else { name }, "Intel Rapid Storage", level.unwrap_or(Level::Raid0), bs);
            vol.blocks = blocks;
            vol.chunk = strip.max(1);
            vol.meta = Meta::None;
            let old_map = migrating.then(|| mp + map_size(m, mp)).filter(|&p| p + 48 <= m.len());
            let mut slots = Vec::new();
            for s in 0..n {
                let ord = le32(m, mp + 48 + 4 * s);
                let rebuilding = ord & 1 << 24 != 0 || old_map.is_some_and(|p| s < m[p + 16] as usize && le32(m, p + 48 + 4 * s) & 1 << 24 != 0);
                let (idx, state, label, serial) = table.get((ord & 0xFF_FFFF) as usize).cloned().unwrap_or((None, "missing", String::from("Disk"), String::new()));
                let (idx, state) = if rebuilding && idx.is_some() { (None, "being rebuilt") } else { (idx, state) };
                slots.push(idx.map(|i| (i, pba)));
                // A missing disk is known only by its serial number.
                let label = if idx.is_none() && label == "Disk" && !serial.is_empty() { format!("Disk {}", serial) } else { label };
                vol.views.push(SlotView { name: label, serial, state });
            }
            vol.slots = (0..n).map(|_| None).collect();
            let missing = slots.iter().filter(|s| s.is_none()).count();
            vol.read_only = if missing > 0 {
                Some("A disk is missing, so Solon only reads from it")
            } else if vol.level == Level::Parity(5, 0) {
                Some("Solon reads RAID 5 volumes but doesn't write to them")
            } else if migrating {
                Some("Rapid Storage is rebuilding or changing it, so Solon only reads from it")
            } else if dirty && vol.level.redundant() {
                Some("It wasn't put away properly last time: Solon only reads from it until Windows has checked it")
            } else if rwh == 6 && vol.level.redundant() {
                Some("It keeps a record of changes Solon doesn't, so Solon only reads from it")
            } else {
                None
            };
            vol.broken = if level.is_none() {
                Some("It's a kind of RAID Solon doesn't know")
            } else if nv_cache != 0 {
                Some("It's sped up with Intel Optane memory, which Solon can't read")
            } else if migrating && migr_type == 3 {
                Some("Rapid Storage is in the middle of changing it")
            } else if state == 3 {
                Some("Rapid Storage says it has failed")
            } else if n == 0 || copies.iter().any(|(i, _)| disks[*i].block_size != bs) {
                Some("Its disks don't fit together")
            } else {
                None
            };
            let rw = if vol.broken.is_none() && vol.read_only.is_none() { "Solon may write to it" } else { vol.read_only.or(vol.broken).unwrap_or("") };
            kprintln!(
                "raid:   volume \"{}\": {} of {} disk{}, {} blocks, strip {} ({}{}); {}",
                vol.name, vol.level.kind(), n, if n == 1 { "" } else { "s" }, blocks, strip,
                vol.views.iter().map(|v| format!("{} {}", v.label(&vol.views), v.state)).collect::<Vec<_>>().join(", "),
                if dirty { ", dirty" } else { "" },
                rw
            );
            protos.push(Proto { vol, slots, intel: Some((set, v)) });
        }
    }
}

// ---- Linux md ---------------------------------------------------------------------------

const MD_MAGIC: u32 = 0xa92b_4efc;

/// One md superblock: what a disk or partition says about the array it's in.
struct MdSb {
    disk: usize,
    /// Where the member (whole disk or partition) starts on the disk, and its length (blocks).
    start: u64,
    /// "0.90", "1.0", "1.1" or "1.2".
    version: &'static str,
    uuid: [u8; 16],
    name: String,
    level: i32,
    layout: u32,
    /// In 512-byte sectors.
    chunk: u64,
    raid_disks: u32,
    /// How much of each member the array uses (sectors).
    size: u64,
    /// Where the data starts in the member, and how much there is (sectors).
    data_offset: u64,
    data_size: u64,
    role: Option<u32>,
    events: u64,
    clean: bool,
    /// Being reshaped, or with a journal (data that may not be on the disks yet).
    unusual: Option<&'static str>,
    /// Only partly rebuilt.
    recovering: bool,
}

/// `len` bytes from 512-byte sector `sector` of a member that starts at block `start`.
fn read_sectors(d: &mut InternalDisk, start: u64, sector: u64, len: usize) -> Option<Vec<u8>> {
    let bs = d.block_size as u64;
    let per = bs / 512;
    let first = start + sector / per;
    let skip = ((sector % per) * 512) as usize;
    let blocks = (skip + len).div_ceil(bs as usize);
    if first + blocks as u64 > d.blocks {
        return None;
    }
    let mut buf = vec![0u8; blocks * bs as usize];
    d.read_blocks(first, &mut buf).ok()?;
    Some(buf[skip..skip + len].to_vec())
}

fn md1(d: &mut InternalDisk, i: usize, start: u64, len: u64) -> Option<MdSb> {
    let sectors = len * (d.block_size as u64 / 512);
    if sectors < 24 {
        return None;
    }
    let mut best: Option<MdSb> = None;
    let mut best_ctime = 0;
    for (minor, at) in [("1.0", (sectors - 16) & !7), ("1.1", 0), ("1.2", 8)] {
        let Some(b) = read_sectors(d, start, at, 4096) else { continue };
        if le32(&b, 0) != MD_MAGIC || le32(&b, 4) != 1 || le64(&b, 144) != at {
            continue;
        }
        let max_dev = le32(&b, 220) as usize;
        if max_dev > 1920 {
            continue;
        }
        let mut sum = 0u64;
        let end = 256 + 2 * max_dev;
        for k in 0..end / 4 {
            sum += if k == 216 / 4 { 0 } else { le32(&b, 4 * k) as u64 };
        }
        if end % 4 == 2 {
            sum += le16(&b, end - 2) as u64;
        }
        let csum = (sum & 0xFFFF_FFFF) + (sum >> 32);
        if csum as u32 != le32(&b, 216) {
            kprintln!("raid: {}: a Linux RAID superblock ({}) with a wrong checksum", d.name, minor);
            continue;
        }
        let features = le32(&b, 8);
        let dev = le32(&b, 160) as usize;
        let role = (dev < max_dev).then(|| le16(&b, 256 + 2 * dev) as u32).filter(|&r| r < 0xFF00);
        let ctime = le64(&b, 64);
        let name = cstr(&b[32..64]);
        let sb = MdSb {
            disk: i,
            start,
            version: minor,
            uuid: b[16..32].try_into().unwrap(),
            name: String::from(name.rsplit(':').next().unwrap_or("")),
            level: le32(&b, 72) as i32,
            layout: le32(&b, 76),
            chunk: le32(&b, 88) as u64,
            raid_disks: le32(&b, 92),
            size: le64(&b, 80),
            data_offset: le64(&b, 128),
            data_size: le64(&b, 136),
            role,
            events: le64(&b, 200),
            clean: le64(&b, 208) == u64::MAX,
            unusual: if features & 4 != 0 {
                Some("Linux is in the middle of changing it")
            } else if features & 512 != 0 {
                Some("It keeps a journal Solon can't read")
            } else {
                None
            },
            recovering: features & 2 != 0 && le64(&b, 152) < le64(&b, 80),
        };
        if best.is_none() || ctime > best_ctime {
            best_ctime = ctime;
            best = Some(sb);
        }
    }
    best
}

fn md090(d: &mut InternalDisk, i: usize, start: u64, len: u64) -> Option<MdSb> {
    let bytes = len * d.block_size as u64;
    if bytes < 0x20000 {
        return None;
    }
    let at = ((bytes & !0xFFFF) - 0x10000) / 512;
    let b = read_sectors(d, start, at, 4096)?;
    let w = |k: usize| le32(&b, 4 * k);
    if w(0) != MD_MAGIC || w(1) != 0 || w(2) != 90 {
        return None;
    }
    let sum = (0..1024).fold(0u64, |a, k| a + if k == 38 { 0 } else { w(k) as u64 });
    if ((sum & 0xFFFF_FFFF) + (sum >> 32)) as u32 != w(38) {
        kprintln!("raid: {}: a Linux RAID superblock (0.90) with a wrong checksum", d.name);
        return None;
    }
    let mut uuid = [0u8; 16];
    for (k, word) in [5, 13, 14, 15].into_iter().enumerate() {
        uuid[4 * k..4 * k + 4].copy_from_slice(&w(word).to_le_bytes());
    }
    let state = w(996);
    // In use and in step with the others (not faulty).
    let role = (state & 1 == 0 && state & 6 == 6).then(|| w(995));
    Some(MdSb {
        disk: i,
        start,
        version: "0.90",
        uuid,
        name: String::new(),
        level: w(7) as i32,
        layout: w(64),
        chunk: w(65) as u64 / 512,
        raid_disks: w(10),
        size: w(8) as u64 * 2,
        data_offset: 0,
        data_size: at,
        role,
        events: (w(40) as u64) << 32 | w(39) as u64,
        clean: w(33) & 1 != 0,
        unusual: None,
        recovering: false,
    })
}

/// The md superblocks on a disk: on the whole disk, or else on each partition.
fn md_find(d: &mut InternalDisk, i: usize, out: &mut Vec<MdSb>) {
    let total = d.blocks;
    if let Some(sb) = md1(d, i, 0, total) {
        out.push(sb);
        return;
    }
    let parts = part::partitions(d, total);
    // 0.90 sits at the end, where the last partition's could be too: the whole disk only
    // when it has no partitions.
    if parts.is_empty() || parts == [(0, total)] {
        if let Some(sb) = md090(d, i, 0, total) {
            out.push(sb);
        }
        return;
    }
    for (start, len) in parts {
        if start == 0 {
            continue;
        }
        if let Some(sb) = md1(d, i, start, len).or_else(|| md090(d, i, start, len)) {
            out.push(sb);
        }
    }
}

fn md_protos(disks: &[InternalDisk], found: Vec<MdSb>, protos: &mut Vec<Proto>, used: &mut Vec<usize>) {
    let mut uuids: Vec<[u8; 16]> = found.iter().map(|s| s.uuid).collect();
    uuids.sort();
    uuids.dedup();
    for uuid in uuids {
        let members: Vec<&MdSb> = found.iter().filter(|s| s.uuid == uuid).collect();
        let top = members.iter().max_by_key(|s| s.events).unwrap();
        let n = top.raid_disks as usize;
        let level = match top.level {
            -1 => Some(Level::Linear),
            0 => Some(Level::Raid0),
            1 => Some(Level::Raid1),
            4 | 5 | 6 if known_layout(top.level as u8, top.layout) => Some(Level::Parity(top.level as u8, top.layout)),
            10 if top.layout >> 8 == 1 && top.layout & 0xFF >= 1 => Some(Level::Raid10(top.layout & 0xFF)),
            _ => None,
        };
        let bs = disks[top.disk].block_size;
        let per = (bs / 512) as u64;
        let name = if top.name.is_empty() { String::from("Linux RAID") } else { top.name.clone() };
        let mut vol = Volume::new(name, "Linux", level.unwrap_or(Level::Raid0), bs);
        vol.chunk = (top.chunk / per).max(1);
        let mut slots: Vec<Option<(usize, u64)>> = vec![None; n];
        let mut views: Vec<SlotView> = (0..n).map(|_| SlotView { name: String::from("A disk"), serial: String::new(), state: "missing" }).collect();
        let mut sizes = vec![0u64; n];
        for s in &members {
            let Some(r) = s.role.map(|r| r as usize).filter(|&r| r < n) else { continue };
            let label = disks[s.disk].name.clone();
            let state = if s.events < top.events {
                "out of date"
            } else if s.recovering {
                "being rebuilt"
            } else {
                "working"
            };
            views[r] = SlotView { name: label, serial: String::from(disks[s.disk].serial.trim()), state };
            if state == "working" {
                slots[r] = Some((s.disk, s.start + s.data_offset / per));
                // Linear: each part rounded down to whole chunks, when there are chunks.
                sizes[r] = if top.chunk > 0 && vol.level == Level::Linear { s.data_size / top.chunk * top.chunk / per } else { s.data_size / per };
            }
        }
        for s in &members {
            used.push(s.disk);
        }
        // The volume's size, in blocks.
        let size = top.size / per;
        let chunk = vol.chunk;
        vol.blocks = match vol.level {
            Level::Linear => sizes.iter().sum(),
            Level::Raid0 => {
                let each: Vec<u64> = sizes.iter().map(|s| s / chunk * chunk).collect();
                if each.iter().all(|&e| e == each[0]) || slots.iter().any(|s| s.is_none()) {
                    each.iter().copied().max().unwrap_or(0) * n as u64
                } else {
                    vol.broken = Some("Its disks are of different sizes, which Solon can't read as RAID 0");
                    0
                }
            }
            Level::Raid1 => size,
            Level::Parity(l, _) => size / chunk * chunk * (n as u64 - if l == 6 { 2 } else { 1 }),
            Level::Raid10(k) => size / chunk * n as u64 / k as u64 * chunk,
        };
        vol.sizes = sizes;
        vol.views = views;
        vol.slots = (0..n).map(|_| None).collect();
        vol.read_only = Some("Solon only reads Linux's RAID");
        if vol.broken.is_none() {
            vol.broken = if level.is_none() {
                Some("It's a kind of RAID Solon doesn't know")
            } else if let Some(why) = top.unusual {
                Some(why)
            } else if n == 0 || members.iter().any(|s| disks[s.disk].block_size != bs) {
                Some("Its disks don't fit together")
            } else {
                None
            };
        }
        kprintln!(
            "raid: Linux RAID \"{}\" (superblock {}): {} of {} disk{}, chunk {} sectors, {} blocks{} ({})",
            vol.name, top.version, vol.level.kind(), n, if n == 1 { "" } else { "s" }, top.chunk, vol.blocks,
            if top.clean { "" } else { ", not clean" },
            vol.views.iter().map(|v| format!("{} {}", v.label(&vol.views), v.state)).collect::<Vec<_>>().join(", ")
        );
        protos.push(Proto { vol, slots, intel: None });
    }
}

// ---- Putting volumes together ------------------------------------------------------------

/// Find RAID volumes among `disks`: their disks leave the list (Disks shows them inside the
/// volume) and each volume joins it as one disk. A volume that can't be read is still
/// listed (with nothing on it), so Disks can say why.
pub fn assemble(disks: &mut Vec<InternalDisk>) {
    let mut intel: Vec<(usize, Vec<u8>)> = Vec::new();
    let mut md: Vec<MdSb> = Vec::new();
    for (i, d) in disks.iter_mut().enumerate() {
        if d.blocks < 64 {
            continue;
        }
        if let Some(m) = read_intel(d) {
            intel.push((i, m));
            continue;
        }
        md_find(d, i, &mut md);
    }
    if intel.is_empty() && md.is_empty() {
        return;
    }
    let (mut protos, mut sets, mut used) = (Vec::new(), Vec::new(), Vec::new());
    intel_protos(disks, &intel, &mut protos, &mut sets, &mut used);
    md_protos(disks, md, &mut protos, &mut used);
    used.sort();
    used.dedup();
    // The member disks out of the list (from the end, so the other places stay right).
    let mut shared: Vec<Option<Shared>> = (0..disks.len()).map(|_| None).collect();
    for &i in used.iter().rev() {
        shared[i] = Some(Arc::new(spin::Mutex::new(disks.remove(i))));
    }
    let sets: Vec<Arc<spin::Mutex<IntelSet>>> = sets
        .into_iter()
        .map(|copies| Arc::new(spin::Mutex::new(IntelSet { copies: copies.into_iter().filter_map(|(i, m)| Some((shared[i].clone()?, m))).collect() })))
        .collect();
    for p in protos {
        let mut v = p.vol;
        for (s, slot) in p.slots.iter().enumerate() {
            v.slots[s] = slot.and_then(|(i, start)| Some(Member { disk: shared[i].clone()?, start }));
        }
        if let Some((set, dev)) = p.intel {
            v.meta = Meta::Intel(sets[set].clone(), dev);
        }
        if v.broken.is_none() && !v.enough() {
            v.broken = Some("Too many of its disks are missing");
        }
        if let Some(why) = v.broken {
            kprintln!("raid: \"{}\" can't be read: {}", v.name, why);
        }
        disks.push(InternalDisk::raid(Box::new(v)));
    }
}
