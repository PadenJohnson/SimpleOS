//! Checking that a USB stick or memory card is really as big as it says. Fake ones are sold
//! that answer "256 GB" and hold 8: everything saved past the real end is lost, and nothing
//! complains until the files are opened again.
//!
//! The well-known way to find out is to fill the drive and read it all back, which takes
//! hours and needs the drive empty. Solon instead tries a few hundred places spread over the
//! whole drive, and only ever where there are no files (clusters the drive's FAT or exFAT
//! file system has marked free: where a new file could have been written anyway):
//!
//! 1. what's at each place is read and kept;
//! 2. a test mark is written at each (its own position, a number made up for this check,
//!    and filler that follows from both), first to last, and all are read back; then they're
//!    written again last to first and read back again. (Some fakes keep the last things
//!    written in a small memory and answer from that: a place only counts as kept if it reads
//!    back right both times, and the two orders leave different places in such a memory);
//! 3. a place that kept its mark is checked for being counted twice: a fake that ignores
//!    the top bits of where it's asked to write puts the mark somewhere lower as well, so the
//!    spot found by flipping one bit of the position is read, for each bit;
//! 4. everything is put back as it was (and read once more, to be sure it is).
//!
//! A drive that keeps every mark is as big as it says. Marks lost from some point to the end
//! (or found twice) are a fake, and the point is found more exactly by trying another round
//! of places just around it. Marks lost here and there are a worn or damaged drive.
//!
//! What it can't see: a fake whose memory of recent writes is bigger than everything this
//! writes (a few megabytes), or one that wraps round at a size that isn't a power of two and
//! happens to miss every place tried. Filling the drive is the only certain test.

use alloc::vec;
use alloc::vec::Vec;

use crate::fs::{BlockDev, FsError};

const MAGIC: &[u8; 8] = b"SOLONCHK";
/// Places tried across the drive, and around where it seems to end.
const SPOTS: usize = 256;
/// The most written at one place (bytes).
const SPOT_MAX: u64 = 16 * 1024;
/// After this many read or write errors the places not reached yet count as lost untried
/// (a drive can take half a minute over each error).
const MAX_ERRORS: usize = 6;
/// The most of a FAT or bitmap read to find one free cluster (bytes).
const MAP_READ: u64 = 64 * 1024;

/// What the check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Every place tried kept what was written: `size` bytes are set up for files, on a
    /// drive that says it has `drive`.
    Genuine { size: u64, drive: u64, tried: usize },
    /// The same, but the end of the drive is full of files and couldn't be tried: it's good
    /// up to `upto` bytes at least.
    Partly { upto: u64, size: u64, tried: usize },
    /// Only about the first `holds` bytes keep what's written (`at_most`: less than that, how
    /// much can't be told, because files fill the part that's real).
    Fake { says: u64, holds: u64, at_most: bool },
    /// Marks were lost here and there (all of them, if `bad` == `tried`).
    Faulty { bad: usize, tried: usize },
    /// Stopped by the user (everything was put back).
    Stopped,
    /// Not a drive this can check, and why (from `run`: nothing was written).
    CantCheck(&'static str),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Fat16,
    Fat32,
    ExFat,
}

/// Where a FAT or exFAT volume keeps things (bytes on the drive).
#[derive(Clone, Copy, Debug)]
struct Layout {
    kind: Kind,
    cluster: u64,
    /// Where cluster 2 starts.
    heap: u64,
    /// The FAT, or exFAT's bitmap of clusters in use.
    map: u64,
    clusters: u64,
}

fn le16(b: &[u8], p: usize) -> u64 {
    b.get(p..p + 2).map_or(0, |s| u16::from_le_bytes([s[0], s[1]]) as u64)
}
fn le32(b: &[u8], p: usize) -> u64 {
    b.get(p..p + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as u64)
}
fn le64(b: &[u8], p: usize) -> u64 {
    le32(b, p) | le32(b, p + 4) << 32
}

fn read_at(dev: &mut dyn BlockDev, at: u64, len: usize) -> Result<Vec<u8>, FsError> {
    let bs = dev.block_size() as u64;
    let first = at / bs;
    let n = (at + len as u64).div_ceil(bs) - first;
    let mut b = vec![0u8; (n * bs) as usize];
    dev.read_blocks(first, &mut b)?;
    let skip = (at - first * bs) as usize;
    b.drain(..skip);
    b.truncate(len);
    Ok(b)
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

impl Layout {
    /// The volume starting at byte `start` of a drive `drive` bytes long.
    fn read(dev: &mut dyn BlockDev, start: u64, drive: u64) -> Result<Layout, &'static str> {
        const NOT: &str = "Solon can check drives set up the usual way for USB sticks and cards (FAT or exFAT). This one is set up differently, or not at all: \"Erase and format\" makes it one that can be checked.";
        const ODD: &str = "The drive's file system looks damaged, so Solon can't tell where its empty space is.";
        let b = read_at(dev, start, 512).map_err(|_| "The drive couldn't be read.")?;
        let mut l = if &b[3..11] == b"EXFAT   " {
            let (ss, cs) = (b[108] as u32, b[109] as u32);
            if !(9..=12).contains(&ss) || ss + cs > 25 {
                return Err(ODD);
            }
            let sector = 1u64 << ss;
            let cluster = sector << cs;
            let heap = start + le32(&b, 88) * sector;
            let root = le32(&b, 96);
            if root < 2 {
                return Err(ODD);
            }
            // The bitmap is a file named in the root folder (among its first entries).
            let dir = read_at(dev, heap + (root - 2) * cluster, cluster.min(MAP_READ) as usize).map_err(|_| ODD)?;
            let entry = dir.chunks_exact(32).take_while(|e| e[0] != 0).find(|e| e[0] == 0x81 && e[1] & 1 == 0).ok_or(ODD)?;
            let first = le32(entry, 20);
            if first < 2 {
                return Err(ODD);
            }
            Layout { kind: Kind::ExFat, cluster, heap, map: heap + (first - 2) * cluster, clusters: le32(&b, 92) }
        } else if &b[3..11] == b"NTFS    " || b[510..512] != [0x55, 0xAA] {
            return Err(NOT);
        } else {
            let (bps, spc) = (le16(&b, 11), b[13] as u64);
            if !(512..=4096).contains(&bps) || !bps.is_power_of_two() || spc == 0 || !spc.is_power_of_two() {
                return Err(NOT);
            }
            let (rsvd, fats, root_entries) = (le16(&b, 14), b[16] as u64, le16(&b, 17));
            let total = if le16(&b, 19) != 0 { le16(&b, 19) } else { le32(&b, 32) };
            let fat_size = if le16(&b, 22) != 0 { le16(&b, 22) } else { le32(&b, 36) };
            let data = rsvd + fats * fat_size + (root_entries * 32).div_ceil(bps);
            if fats == 0 || fat_size == 0 || total <= data {
                return Err(NOT);
            }
            let clusters = (total - data) / spc;
            let kind = if le16(&b, 22) == 0 && root_entries == 0 {
                Kind::Fat32
            } else if clusters < 4085 {
                return Err("This drive is too small to need checking.");
            } else {
                Kind::Fat16
            };
            // No more clusters than the FAT has entries for.
            let entries = fat_size * bps / if kind == Kind::Fat32 { 4 } else { 2 };
            Layout { kind, cluster: bps * spc, heap: start + data * bps, map: start + rsvd * bps, clusters: clusters.min(entries.saturating_sub(2)) }
        };
        // Never past the end of what the drive says it has.
        if l.heap >= drive {
            return Err(ODD);
        }
        l.clusters = l.clusters.min((drive - l.heap) / l.cluster);
        let bs = dev.block_size() as u64;
        if l.clusters < 16 || l.heap % bs != 0 || l.cluster % bs != 0 {
            return Err(ODD);
        }
        Ok(l)
    }

    fn at(&self, cluster: u64) -> u64 {
        self.heap + (cluster - 2) * self.cluster
    }

    /// Which of the clusters `from..to` are free, as far as `MAP_READ` bytes of the FAT or
    /// bitmap say (the first of them, and whether each is free). `from` is 2 or more.
    fn free_run(&self, dev: &mut dyn BlockDev, from: u64, to: u64) -> (u64, Vec<bool>) {
        let to = to.min(self.clusters + 2);
        if from >= to {
            return (from, Vec::new());
        }
        let out = match self.kind {
            Kind::ExFat => {
                let (a, b) = ((from - 2) / 8, (to - 2).div_ceil(8));
                let b = b.min(a + MAP_READ);
                read_at(dev, self.map + a, (b - a) as usize).map(|m| (from..to.min(2 + b * 8)).map(|c| m[((c - 2) / 8 - a) as usize] >> ((c - 2) % 8) & 1 == 0).collect())
            }
            Kind::Fat32 => {
                let to = to.min(from + MAP_READ / 4);
                read_at(dev, self.map + from * 4, ((to - from) * 4) as usize).map(|m| m.chunks_exact(4).map(|e| le32(e, 0) & 0x0FFF_FFFF == 0).collect())
            }
            Kind::Fat16 => {
                let to = to.min(from + MAP_READ / 2);
                read_at(dev, self.map + from * 2, ((to - from) * 2) as usize).map(|m| m.chunks_exact(2).map(|e| le16(e, 0) == 0).collect())
            }
        };
        (from, out.unwrap_or_default())
    }

    fn first_free(&self, dev: &mut dyn BlockDev, from: u64, to: u64) -> Option<u64> {
        let (base, free) = self.free_run(dev, from, to);
        free.iter().position(|f| *f).map(|i| base + i as u64)
    }

    /// The last free cluster of `from..to` (looking at the end of it only).
    fn last_free(&self, dev: &mut dyn BlockDev, from: u64, to: u64) -> Option<u64> {
        let to = to.min(self.clusters + 2);
        let (base, free) = self.free_run(dev, from.max(to.saturating_sub(4096)), to);
        free.iter().rposition(|f| *f).map(|i| base + i as u64)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    /// Read back right every time so far.
    Kept,
    Lost,
    /// Holds the mark written at another place (this byte of the drive).
    Over(u64),
}

struct Spot {
    cluster: u64,
    /// Where it is on the drive (bytes).
    at: u64,
    /// What was there (None: it couldn't be read, and nothing is written).
    orig: Option<Vec<u8>>,
    written: bool,
    state: State,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Save,
    /// Writing the marks: first to last, then (true) last to first.
    Write(bool),
    Verify(bool),
    Twice,
    Restore,
    Recheck,
}

/// What the first round made of the drive, kept while its end is looked at more closely.
#[derive(Clone, Copy)]
struct Ends {
    /// Where the last place that kept its mark ends (None: none did), and where the first
    /// that lost it starts: the drive really ends between the two.
    kept: Option<u64>,
    lost_at: u64,
    /// How many places lost their marks, of how many.
    lost: usize,
    tried: usize,
}

/// The whole check in one go (the boot option "selftest=drivecheck", and tools/cdtest).
pub fn run(dev: &mut dyn BlockDev, start: u64, drive_blocks: u64, nonce: u64) -> Verdict {
    match Check::new(dev, start, drive_blocks, nonce) {
        Ok(mut check) => loop {
            if let Some(v) = check.step(dev) {
                break v;
            }
        },
        Err(why) => Verdict::CantCheck(why),
    }
}

/// A check in progress: `step` until it gives a verdict.
pub struct Check {
    lay: Layout,
    /// What the drive says it has, and where the volume starts (bytes).
    says: u64,
    start: u64,
    /// Bytes written at each place.
    spot: usize,
    nonce: u64,
    spots: Vec<Spot>,
    phase: Phase,
    /// How far the phase has got (places).
    i: usize,
    round: u8,
    ends: Option<Ends>,
    /// Places to look at for being counted twice.
    twice: Vec<usize>,
    /// The drive ignores this bit of a position and those above it.
    wrap: Option<u32>,
    errors: usize,
    /// Writes the drive accepted.
    wrote: usize,
    unrestored: usize,
    stop: bool,
}

impl Check {
    /// Get ready to check the volume at block `start` of `dev`, a drive of `drive_blocks`
    /// blocks. `nonce` is any number that differs from one check to the next. Nothing is
    /// written yet.
    pub fn new(dev: &mut dyn BlockDev, start: u64, drive_blocks: u64, nonce: u64) -> Result<Check, &'static str> {
        let bs = dev.block_size() as u64;
        let says = drive_blocks * bs;
        let lay = Layout::read(dev, start * bs, says)?;
        let spot = lay.cluster.min(SPOT_MAX.max(bs)) as usize;
        let mut c = Check { lay, says, start: start * bs, spot, nonce, spots: Vec::new(), phase: Phase::Save, i: 0, round: 1, ends: None, twice: Vec::new(), wrap: None, errors: 0, wrote: 0, unrestored: 0, stop: false };
        c.plan(dev, 2, lay.clusters + 2, SPOTS);
        kprintln!("drivecheck: {:?} volume, {} clusters of {} bytes; {} places to try, {} bytes each", lay.kind, lay.clusters, lay.cluster, c.spots.len(), spot);
        if c.spots.len() < 8 {
            return Err("There's too little empty space on the drive to check it: Solon only writes its test marks where there are no files.");
        }
        Ok(c)
    }

    /// Choose up to `n` free clusters spread over clusters `from..to`, and the last free one.
    fn plan(&mut self, dev: &mut dyn BlockDev, from: u64, to: u64, n: usize) {
        let span = to.saturating_sub(from);
        let n = (n as u64).min(span);
        let mut picked: Vec<u64> = Vec::new();
        for i in 0..n {
            let (a, b) = (from + span * i / n, from + span * (i + 1) / n);
            if let Some(c) = self.lay.first_free(dev, a, b) {
                picked.push(c);
            }
        }
        if let Some(c) = self.lay.last_free(dev, from, to) {
            if picked.last().map_or(true, |l| *l < c) {
                picked.push(c);
            }
        }
        self.spots = picked.into_iter().map(|c| Spot { cluster: c, at: self.lay.at(c), orig: None, written: false, state: State::Kept }).collect();
        self.phase = Phase::Save;
        self.i = 0;
        self.twice.clear();
    }

    /// The test mark for the place at byte `at`: every 512 bytes of it says where it
    /// belongs and which check wrote it.
    fn mark(&self, at: u64) -> Vec<u8> {
        let mut buf = vec![0u8; self.spot];
        for (i, blk) in buf.chunks_mut(512).enumerate() {
            blk[..8].copy_from_slice(MAGIC);
            blk[8..16].copy_from_slice(&at.to_le_bytes());
            blk[16..24].copy_from_slice(&self.nonce.to_le_bytes());
            blk[24..28].copy_from_slice(&(i as u32).to_le_bytes());
            let mut x = (at ^ self.nonce.rotate_left(17) ^ (i as u64) << 48) | 1;
            for part in blk[28..].chunks_mut(8) {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let n = part.len();
                part.copy_from_slice(&x.to_le_bytes()[..n]);
            }
        }
        buf
    }

    /// Whether `blk` starts with the mark of this check (and for which place).
    fn mark_of(&self, blk: &[u8]) -> Option<u64> {
        (blk.len() >= 24 && &blk[..8] == MAGIC && le64(blk, 16) == self.nonce).then(|| le64(blk, 8))
    }

    /// Ask for the check to end: what's been written is put back first.
    pub fn stop(&mut self) {
        self.stop = true;
    }

    pub fn stage(&self) -> &'static str {
        match (self.round, self.phase) {
            (_, Phase::Restore | Phase::Recheck) => "Putting back what was there",
            (2, _) => "Looking closer at where it ends",
            (_, Phase::Save) => "Looking at the empty space",
            (_, Phase::Write(false)) => "Writing test marks",
            (_, Phase::Write(true)) => "Writing them once more",
            (_, Phase::Verify(_)) => "Reading the test marks back",
            (_, Phase::Twice) => "Looking for space counted twice",
        }
    }

    pub fn percent(&self) -> u32 {
        // Writing is the slow part.
        let (before, weight) = match self.phase {
            Phase::Save => (0, 5),
            Phase::Write(false) => (5, 25),
            Phase::Verify(false) => (30, 5),
            Phase::Write(true) => (35, 25),
            Phase::Verify(true) => (60, 5),
            Phase::Twice => (65, 5),
            Phase::Restore => (70, 25),
            Phase::Recheck => (95, 5),
        };
        let n = if self.phase == Phase::Twice { self.twice.len() } else { self.spots.len() }.max(1);
        let pct = (before + weight * self.i.min(n) / n) as u32;
        if self.round == 1 { pct * 80 / 100 } else { 80 + pct * 20 / 100 }
    }

    fn write(&mut self, dev: &mut dyn BlockDev, at: u64, data: &[u8]) -> bool {
        let ok = dev.write_blocks(at / dev.block_size() as u64, data).is_ok();
        if ok {
            self.wrote += 1;
        } else {
            self.errors += 1;
            kprintln!("drivecheck: couldn't write at byte {}", at);
        }
        ok
    }

    /// Do a little more. Some(verdict) when the check is over (and everything is put back).
    pub fn step(&mut self, dev: &mut dyn BlockDev) -> Option<Verdict> {
        if self.stop && matches!(self.phase, Phase::Save | Phase::Write(_) | Phase::Verify(_) | Phase::Twice) {
            // Put back whatever has been written, and no more.
            self.phase = Phase::Restore;
            self.i = 0;
        }
        let n = self.spots.len();
        let batch = match self.phase {
            Phase::Write(_) | Phase::Restore => 8,
            Phase::Twice => 4,
            _ => 32,
        };
        let end = (self.i + batch).min(if self.phase == Phase::Twice { self.twice.len() } else { n });
        for i in self.i..end {
            match self.phase {
                Phase::Save => {
                    if self.errors < MAX_ERRORS {
                        self.spots[i].orig = read_at(dev, self.spots[i].at, self.spot).ok();
                    }
                    if self.spots[i].orig.is_none() {
                        self.errors += 1;
                        self.spots[i].state = State::Lost;
                    }
                }
                Phase::Write(back) => {
                    let k = if back { n - 1 - i } else { i };
                    if self.spots[k].orig.is_none() {
                        continue;
                    }
                    if self.errors >= MAX_ERRORS && !self.spots[k].written {
                        self.spots[k].state = State::Lost;
                        continue;
                    }
                    let (at, mark) = (self.spots[k].at, self.mark(self.spots[k].at));
                    self.spots[k].written = true;
                    if !self.write(dev, at, &mark) {
                        self.spots[k].state = State::Lost;
                    }
                }
                Phase::Verify(_) => {
                    if !self.spots[i].written || self.spots[i].state != State::Kept {
                        continue;
                    }
                    let (at, want) = (self.spots[i].at, self.mark(self.spots[i].at));
                    self.spots[i].state = match read_at(dev, at, self.spot) {
                        Ok(got) if got == want => State::Kept,
                        Ok(got) => got.chunks(512).find_map(|b| self.mark_of(b).filter(|o| *o != at)).map_or(State::Lost, State::Over),
                        Err(_) => {
                            self.errors += 1;
                            State::Lost
                        }
                    };
                }
                Phase::Twice => {
                    let at = self.spots[self.twice[i]].at;
                    let bs = dev.block_size();
                    for w in 20..self.wrap.unwrap_or(63) {
                        let other = at ^ 1 << w;
                        if 1u64 << w >= self.says {
                            break;
                        }
                        if other + bs as u64 > self.says {
                            continue;
                        }
                        if read_at(dev, other, bs).is_ok_and(|b| self.mark_of(&b) == Some(at)) {
                            kprintln!("drivecheck: the mark at byte {} is at byte {} too", at, other);
                            self.wrap = Some(w);
                            break;
                        }
                    }
                }
                Phase::Restore => {
                    let k = n - 1 - i;
                    if !self.spots[k].written {
                        continue;
                    }
                    let (at, orig) = (self.spots[k].at, self.spots[k].orig.take().unwrap_or_default());
                    if self.errors < 4 * MAX_ERRORS || self.spots[k].state == State::Kept {
                        self.write(dev, at, &orig);
                    }
                    self.spots[k].orig = Some(orig);
                }
                Phase::Recheck => {
                    let s = &self.spots[i];
                    if s.written && s.state == State::Kept && !read_at(dev, s.at, self.spot).is_ok_and(|got| Some(&got) == s.orig.as_ref()) {
                        kprintln!("drivecheck: byte {} isn't as it was", s.at);
                        self.unrestored += 1;
                    }
                }
            }
        }
        self.i = end;
        if end < if self.phase == Phase::Twice { self.twice.len() } else { n } {
            return None;
        }
        self.i = 0;
        self.phase = match self.phase {
            Phase::Save => Phase::Write(false),
            Phase::Write(back) => {
                let _ = dev.flush();
                Phase::Verify(back)
            }
            Phase::Verify(false) => Phase::Write(true),
            Phase::Verify(true) => {
                // Up to 24 places that kept their marks, spread out, and the last.
                let kept: Vec<usize> = (0..n).filter(|i| self.spots[*i].written && self.spots[*i].state == State::Kept).collect();
                let step = kept.len().div_ceil(24).max(1);
                self.twice = kept.iter().copied().step_by(step).collect();
                if let Some(l) = kept.last() {
                    if self.twice.last() != Some(l) {
                        self.twice.push(*l);
                    }
                }
                Phase::Twice
            }
            Phase::Twice => Phase::Restore,
            Phase::Restore => {
                let _ = dev.flush();
                Phase::Recheck
            }
            Phase::Recheck => return self.conclude(dev),
        };
        None
    }

    /// A round is over and the drive is as it was: the verdict, or another round.
    fn conclude(&mut self, dev: &mut dyn BlockDev) -> Option<Verdict> {
        if self.stop {
            return Some(Verdict::Stopped);
        }
        let n = self.spots.len();
        let spot = self.spot as u64;
        let lost = self.spots.iter().filter(|s| s.state != State::Kept).count();
        let over = self.spots.iter().filter(|s| matches!(s.state, State::Over(_))).count();
        // The first place that didn't keep its mark, and the last before it that did.
        let first_lost = self.spots.iter().position(|s| s.state != State::Kept);
        let kept_below = first_lost.and_then(|k| self.spots[..k].last()).map(|s| (s.cluster, s.at + spot));
        kprintln!("drivecheck: round {}: {} places, {} lost their marks ({} hold another's){}", self.round, n, lost, over, self.wrap.map(|w| alloc::format!(", wraps round at 2^{} bytes", w)).unwrap_or_default());
        if self.round == 2 {
            let e = self.ends.take().unwrap();
            if first_lost.is_none() && e.lost <= 2 {
                // Nothing lost just below the places that were: those are bad spots, not the end.
                return Some(Verdict::Faulty { bad: e.lost, tried: e.tried + n });
            }
            // The end is past the last place that kept its mark in this round (or the first).
            let kept = match first_lost {
                None => self.spots.last().map(|s| s.at + spot),
                Some(_) => kept_below.map(|k| k.1),
            };
            let lost_at = first_lost.map_or(e.lost_at, |k| self.spots[k].at);
            return Some(self.ends_at(Ends { kept: kept.or(e.kept), lost_at, ..e }));
        }
        if let Some(w) = self.wrap {
            // Counted twice: only the part below the wrap is real, and less if marks were lost there.
            let holds = self.spots.iter().find(|s| s.state == State::Lost && s.at < 1 << w).map_or(1 << w, |l| self.spots.iter().rev().find(|s| s.state == State::Kept && s.at < l.at).map_or(self.lay.heap, |s| s.at + spot));
            return Some(Verdict::Fake { says: self.says, holds, at_most: false });
        }
        if over > 0 {
            // Places sharing their space without a power of two between them: the real size
            // divides how far apart they are.
            let g = self.spots.iter().fold(0, |g, s| if let State::Over(o) = s.state { gcd(g, o.abs_diff(s.at)) } else { g });
            return Some(Verdict::Fake { says: self.says, holds: g, at_most: false });
        }
        let Some(k) = first_lost else {
            if self.unrestored > 0 {
                return Some(Verdict::Faulty { bad: self.unrestored, tried: n });
            }
            let top = self.spots.last().map_or(0, |s| s.at + self.lay.cluster);
            let vol_end = self.lay.at(self.lay.clusters + 2);
            let size = vol_end - self.start;
            return Some(if vol_end - top <= (size / 20).max(2 * self.lay.cluster) { Verdict::Genuine { size, drive: self.says, tried: n } } else { Verdict::Partly { upto: top, size, tried: n } });
        };
        if self.wrote == 0 {
            // It refused every write: write-protected, or dead.
            return Some(Verdict::Faulty { bad: n, tried: n });
        }
        // Lost from some point to the end (nine in ten at least), or a fifth of them all:
        // that's where the drive really ends. Otherwise they're bad spots.
        if lost * 10 < (n - k) * 9 && lost * 5 < n {
            return Some(Verdict::Faulty { bad: lost, tried: n });
        }
        // Look closer between the last place that kept its mark and the first that didn't.
        let e = Ends { kept: kept_below.map(|k| k.1), lost_at: self.spots[k].at, lost, tried: n };
        let (from, to) = (kept_below.map_or(2, |k| k.0 + 1), self.spots[k].cluster);
        self.errors = 0;
        self.plan(dev, from, to, SPOTS);
        if self.spots.len() < 2 {
            // No empty space in between to try.
            return Some(if lost <= 2 { Verdict::Faulty { bad: lost, tried: n } } else { self.ends_at(e) });
        }
        self.ends = Some(e);
        self.round = 2;
        None
    }

    /// The verdict on a drive that keeps nothing from some point on.
    fn ends_at(&self, e: Ends) -> Verdict {
        match e.kept {
            Some(holds) => Verdict::Fake { says: self.says, holds, at_most: false },
            // Nothing was kept anywhere there was room to try. With files before the first
            // place tried, the drive may really end anywhere among them; with none, it keeps
            // nothing at all.
            None if e.lost_at > self.lay.heap + (64 << 20) => Verdict::Fake { says: self.says, holds: e.lost_at, at_most: true },
            None => Verdict::Faulty { bad: e.tried, tried: e.tried },
        }
    }
}
