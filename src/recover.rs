//! Finding deleted photos and videos on a camera's card or a USB stick. Solon only reads
//! the drive (writing to it could overwrite what's being looked for); what it finds is copied
//! into Solon storage, where Photos shows it.
//!
//! Two ways, as the photo recovery programs do:
//! - **Deleted files**: on FAT and exFAT, deleting a file only marks its folder entry
//!   deleted and its clusters free. An entry whose clusters are all still free, and whose
//!   first bytes are what its name says (a JPEG starts FF D8 FF...), is read back from where
//!   it was, in one piece (cameras write their files in one piece). Long names come back too.
//! - **Searching free space**: every free cluster (on a card with no file system Solon
//!   knows, every sector) is looked at for the start of a photo or video; one that's found is
//!   followed to its end by its own structure (JPEG markers, PNG chunks, MP4/MOV/HEIC boxes,
//!   the size in an AVI's or BMP's header). This finds photos on a card that was formatted.
//!
//! Raw camera files (CR2, NEF, ARW...) come back as deleted files, but aren't searched for
//! (where they end can't be told from their contents).

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::fs::{BlockDev, FsError};

fn le16(b: &[u8], p: usize) -> u16 {
    b.get(p..p + 2).map_or(0, |s| u16::from_le_bytes([s[0], s[1]]))
}
fn le32(b: &[u8], p: usize) -> u32 {
    b.get(p..p + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}
fn le64(b: &[u8], p: usize) -> u64 {
    le32(b, p) as u64 | (le32(b, p + 4) as u64) << 32
}
fn be32(b: &[u8], p: usize) -> u32 {
    b.get(p..p + 4).map_or(0, |s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

/// A photo or video found: its name, and where it is on the drive (bytes).
#[derive(Clone, Debug)]
pub struct Found {
    pub name: String,
    pub at: u64,
    pub len: u64,
    pub video: bool,
    /// A deleted file (name and size from its folder entry), or found by searching.
    pub deleted: bool,
}

/// The largest photo or video searched for (a video's end must be found before this).
const MAX_FILE: u64 = 8 << 30;

/// What a file's first bytes say it is: (extension, video).
fn signature(b: &[u8]) -> Option<(&'static str, bool)> {
    if b.len() < 16 {
        return None;
    }
    if b[0] == 0xFF && b[1] == 0xD8 && b[2] == 0xFF {
        return Some(("jpg", false));
    }
    if b[..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Some(("png", false));
    }
    if &b[4..8] == b"ftyp" {
        let brand = &b[8..12];
        return Some(match brand {
            b"heic" | b"heix" | b"mif1" | b"msf1" | b"hevc" => ("heic", false),
            b"qt  " => ("mov", true),
            b"3gp4" | b"3gp5" | b"3gp6" | b"3g2a" => ("3gp", true),
            _ => ("mp4", true),
        });
    }
    if &b[0..4] == b"RIFF" && &b[8..12] == b"AVI " {
        return Some(("avi", true));
    }
    if &b[0..2] == b"BM" && matches!(le32(b, 14), 12 | 40 | 56 | 108 | 124) {
        return Some(("bmp", false));
    }
    None
}

/// Names a deleted file may have to be worth bringing back: photos, videos, raw photos.
fn media_name(name: &str) -> Option<bool> {
    let ext = name.rsplit('.').next()?.to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "heic" | "heif" | "gif" | "bmp" | "tif" | "tiff" | "dng" | "cr2" | "cr3" | "nef" | "arw" | "orf" | "rw2" | "raf" | "pef" | "srw" => Some(false),
        "mp4" | "mov" | "avi" | "3gp" | "m4v" | "mts" | "m2ts" | "mpg" | "wmv" => Some(true),
        _ => None,
    }
}

/// Whether a deleted file's first bytes fit its name.
fn fits(name: &str, b: &[u8]) -> bool {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let tiff = b.len() >= 4 && (&b[0..4] == b"II*\0" || &b[0..4] == b"MM\0*");
    match ext.as_str() {
        "jpg" | "jpeg" => b.len() >= 3 && b[0] == 0xFF && b[1] == 0xD8 && b[2] == 0xFF,
        "png" => b.len() >= 4 && &b[1..4] == b"PNG",
        "gif" => b.len() >= 4 && &b[0..4] == b"GIF8",
        "bmp" => b.len() >= 2 && &b[0..2] == b"BM",
        "tif" | "tiff" | "dng" | "cr2" | "nef" | "arw" | "pef" | "srw" => tiff,
        "orf" | "rw2" => b.len() >= 4 && (&b[0..2] == b"II" || &b[0..2] == b"MM"),
        "raf" => b.len() >= 8 && &b[0..8] == b"FUJIFILM",
        "avi" => b.len() >= 12 && &b[0..4] == b"RIFF",
        "mts" | "m2ts" => b.len() >= 5 && b[4] == 0x47,
        "mpg" => b.len() >= 4 && b[0..3] == [0, 0, 1],
        "wmv" => b.len() >= 4 && b[0..4] == [0x30, 0x26, 0xB2, 0x75],
        _ => b.len() >= 8 && (&b[4..8] == b"ftyp" || &b[4..8] == b"moov" || &b[4..8] == b"mdat" || &b[4..8] == b"wide" || &b[4..8] == b"free"),
    }
}

/// Reading forward from a place on the drive, a megabyte at a time.
struct Reader<'a> {
    dev: &'a mut dyn BlockDev,
    base: u64,
    /// The end of the drive (bytes): not read past.
    end: u64,
    buf: Vec<u8>,
    buf_at: u64,
}

impl Reader<'_> {
    fn byte(&mut self, off: u64) -> Option<u8> {
        if off < self.buf_at || off >= self.buf_at + self.buf.len() as u64 {
            let bs = self.dev.block_size() as u64;
            let abs = self.base + off;
            let first = abs / bs;
            let n = ((1u64 << 20) / bs).min(self.end.saturating_sub(first * bs) / bs);
            if n == 0 {
                return None;
            }
            let mut b = vec![0u8; (n * bs) as usize];
            self.dev.read_blocks(first, &mut b).ok()?;
            self.buf_at = first * bs - self.base;
            self.buf = b;
        }
        self.buf.get((off - self.buf_at) as usize).copied()
    }

    fn bytes<const N: usize>(&mut self, off: u64) -> Option<[u8; N]> {
        let mut out = [0u8; N];
        for (k, o) in out.iter_mut().enumerate() {
            *o = self.byte(off + k as u64)?;
        }
        Some(out)
    }
}

/// Where a file found by searching ends (its length), from its own structure; None if its
/// end isn't there.
fn length(r: &mut Reader, ext: &str, limit: u64) -> Option<u64> {
    match ext {
        "jpg" => {
            let mut pos = 2u64;
            loop {
                if pos > limit.min(256 << 20) {
                    return None;
                }
                if r.byte(pos)? != 0xFF {
                    return None;
                }
                let mut m = r.byte(pos + 1)?;
                while m == 0xFF {
                    pos += 1;
                    m = r.byte(pos + 1)?;
                }
                match m {
                    0xD9 => return Some(pos + 2),
                    0x01 | 0xD0..=0xD7 => pos += 2,
                    0xD8 | 0x00 => return None,
                    0xDA => {
                        let [a, b] = r.bytes::<2>(pos + 2)?;
                        pos += 2 + u16::from_be_bytes([a, b]) as u64;
                        // The picture's data, up to the next marker.
                        loop {
                            if pos > limit.min(256 << 20) {
                                return None;
                            }
                            if r.byte(pos)? == 0xFF {
                                let n = r.byte(pos + 1)?;
                                if n != 0 && !(0xD0..=0xD7).contains(&n) && n != 0xFF {
                                    break;
                                }
                                pos += if n == 0xFF { 1 } else { 2 };
                                continue;
                            }
                            pos += 1;
                        }
                    }
                    _ => {
                        let [a, b] = r.bytes::<2>(pos + 2)?;
                        let len = u16::from_be_bytes([a, b]) as u64;
                        if len < 2 {
                            return None;
                        }
                        pos += 2 + len;
                    }
                }
            }
        }
        "png" => {
            let mut pos = 8u64;
            for _ in 0..100_000 {
                let head = r.bytes::<8>(pos)?;
                let len = be32(&head, 0) as u64;
                pos += 12 + len;
                if &head[4..8] == b"IEND" {
                    return Some(pos);
                }
                if pos > limit || !head[4..8].iter().all(|c| c.is_ascii_alphabetic()) {
                    return None;
                }
            }
            None
        }
        "mp4" | "mov" | "3gp" | "heic" => {
            // Top-level boxes, until one that doesn't look like a box (or a second file).
            let mut pos = 0u64;
            let (mut moov, mut mdat, mut meta) = (false, false, false);
            for k in 0..10_000 {
                let Some(head) = r.bytes::<16>(pos) else { break };
                let typ = &head[4..8];
                let known = matches!(typ, b"moov" | b"mdat" | b"free" | b"skip" | b"wide" | b"uuid" | b"meta" | b"pnot" | b"PICT" | b"moof" | b"mfra" | b"sidx" | b"junk" | b"udta" | b"pdin" | b"idat" | b"iinf" | b"iloc");
                // (What follows the last box, the rest of its cluster, isn't a box.)
                if (k == 0 && typ != b"ftyp") || (k > 0 && !known) {
                    break;
                }
                let size = match be32(&head, 0) {
                    1 => u64::from_be_bytes(head[8..16].try_into().unwrap()),
                    // "To the end of the file": where that is can't be told.
                    0 => return None,
                    s => s as u64,
                };
                if size < 8 || pos + size > limit {
                    break;
                }
                moov |= typ == b"moov";
                mdat |= typ == b"mdat";
                meta |= typ == b"meta";
                pos += size;
            }
            let whole = if ext == "heic" { meta && mdat } else { moov && mdat };
            whole.then_some(pos)
        }
        "avi" => {
            let head = r.bytes::<12>(0)?;
            let len = le32(&head, 4) as u64 + 8;
            (len > 12 && len <= limit).then_some(len)
        }
        "bmp" => {
            let head = r.bytes::<6>(0)?;
            let len = le32(&head, 2) as u64;
            (len > 54 && len <= limit.min(512 << 20)).then_some(len)
        }
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Fat12,
    Fat16,
    Fat32,
    ExFat,
    /// No file system Solon knows: every sector is looked at.
    Raw,
}

/// A search for deleted photos and videos on one volume (or a whole drive).
pub struct Scan {
    kind: Kind,
    /// Where the volume starts on the drive (bytes), and its length.
    start: u64,
    len: u64,
    cluster: u64,
    /// Where cluster 2 is (bytes into the volume).
    heap: u64,
    /// The root folder: FAT12/16's fixed place and length (bytes), or its first cluster.
    root: (u64, u64),
    root_cluster: u64,
    clusters: u64,
    /// FAT: each cluster's entry (0: free). exFAT: the next cluster in a chain.
    fat: Vec<u32>,
    /// exFAT: the allocation bitmap.
    bitmap: Vec<u8>,
    /// Found and not handed out yet.
    pub found: Vec<Found>,
    /// Parts of the drive already found (bytes), not looked at again.
    claimed: Vec<(u64, u64)>,
    /// Where the search has got to (a cluster, or a byte on a raw drive).
    next: u64,
    pub photos: usize,
    pub videos: usize,
    names: u32,
    pub done: bool,
}

impl Scan {
    /// Start a search on the volume at block `start` (`blocks` long) of `dev`: the folders
    /// are looked through for deleted files straight away.
    pub fn new(dev: &mut dyn BlockDev, start: u64, blocks: u64) -> Scan {
        let bs = dev.block_size() as u64;
        let mut s = Scan { kind: Kind::Raw, start: start * bs, len: blocks * bs, cluster: 512, heap: 0, root: (0, 0), root_cluster: 0, clusters: blocks * bs / 512, fat: Vec::new(), bitmap: Vec::new(), found: Vec::new(), claimed: Vec::new(), next: 0, photos: 0, videos: 0, names: 0, done: false };
        let mut boot = vec![0u8; bs.max(512) as usize];
        if dev.read_blocks(start, &mut boot).is_ok() && s.geometry(dev, &boot).is_ok() {
            kprintln!("recover: {:?} volume, {} clusters of {} bytes", s.kind, s.clusters, s.cluster);
            s.deleted_files(dev);
        } else {
            s.kind = Kind::Raw;
            kprintln!("recover: no file system known: every sector is looked at ({} MB)", s.len >> 20);
        }
        s
    }

    fn read(&self, dev: &mut dyn BlockDev, at: u64, len: usize) -> Result<Vec<u8>, FsError> {
        let bs = dev.block_size() as u64;
        let abs = self.start + at;
        let first = abs / bs;
        let n = (abs + len as u64).div_ceil(bs) - first;
        let mut b = vec![0u8; (n * bs) as usize];
        dev.read_blocks(first, &mut b)?;
        let skip = (abs - first * bs) as usize;
        Ok(b[skip..skip + len].to_vec())
    }

    /// The volume's layout, and which clusters are free.
    fn geometry(&mut self, dev: &mut dyn BlockDev, b: &[u8]) -> Result<(), FsError> {
        if &b[3..11] == b"EXFAT   " {
            let sector = 1u64 << b[108];
            self.cluster = sector << b[109];
            self.heap = le32(b, 88) as u64 * sector;
            self.clusters = le32(b, 92) as u64;
            let fat_at = le32(b, 80) as u64 * sector;
            self.kind = Kind::ExFat;
            self.root_cluster = le32(b, 96) as u64;
            let fat = self.read(dev, fat_at, (self.clusters as usize + 2) * 4)?;
            self.fat = fat.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
            // The allocation bitmap's entry in the root folder.
            let root = self.chain(dev, le32(b, 96) as u64, None)?;
            for e in root.chunks_exact(32) {
                if e[0] == 0x81 {
                    self.bitmap = self.read(dev, self.offset(le32(e, 20) as u64), le64(e, 24) as usize)?;
                    break;
                }
            }
            if self.bitmap.is_empty() {
                return Err(FsError::Corrupt);
            }
            return Ok(());
        }
        let bps = le16(b, 11) as u64;
        let spc = b[13] as u64;
        if !(512..=4096).contains(&bps) || spc == 0 || b[510..512] != [0x55, 0xAA] {
            return Err(FsError::Corrupt);
        }
        let rsvd = le16(b, 14) as u64;
        let fats = b[16] as u64;
        let root_entries = le16(b, 17) as u64;
        let total = if le16(b, 19) != 0 { le16(b, 19) as u64 } else { le32(b, 32) as u64 };
        let fat_size = if le16(b, 22) != 0 { le16(b, 22) as u64 } else { le32(b, 36) as u64 };
        let root_sectors = (root_entries * 32).div_ceil(bps);
        let data = rsvd + fats * fat_size + root_sectors;
        if fats == 0 || fat_size == 0 || total <= data {
            return Err(FsError::Corrupt);
        }
        self.cluster = bps * spc;
        self.heap = data * bps;
        self.clusters = (total - data) / spc;
        // FAT32 says so by its 16-bit FAT size and root size being 0 (small FAT32 volumes
        // made by Linux have fewer clusters than the rule by count expects).
        self.kind = if le16(b, 22) == 0 && root_entries == 0 {
            Kind::Fat32
        } else if self.clusters < 4085 {
            Kind::Fat12
        } else {
            Kind::Fat16
        };
        let raw = self.read(dev, rsvd * bps, (fat_size * bps) as usize)?;
        let n = self.clusters as usize + 2;
        self.fat = (0..n)
            .map(|c| match self.kind {
                Kind::Fat12 => {
                    let v = le16(&raw, c * 3 / 2) as u32;
                    if c % 2 == 0 { v & 0xFFF } else { v >> 4 }
                }
                Kind::Fat16 => le16(&raw, c * 2) as u32,
                _ => le32(&raw, c * 4) & 0x0FFF_FFFF,
            })
            .collect();
        // FAT12/16's root folder is a fixed place before the clusters; FAT32's is a cluster.
        self.root = ((rsvd + fats * fat_size) * bps, root_sectors * bps);
        self.root_cluster = if self.kind == Kind::Fat32 { le32(b, 44) as u64 } else { 0 };
        Ok(())
    }

    fn offset(&self, cluster: u64) -> u64 {
        self.heap + (cluster - 2) * self.cluster
    }

    fn free(&self, c: u64) -> bool {
        if c < 2 || c >= self.clusters + 2 {
            return false;
        }
        match self.kind {
            Kind::ExFat => self.bitmap.get(((c - 2) / 8) as usize).is_some_and(|b| b >> ((c - 2) % 8) & 1 == 0),
            Kind::Raw => true,
            _ => self.fat.get(c as usize) == Some(&0),
        }
    }

    /// A folder's or file's clusters, followed through the FAT (or `len` bytes in a row).
    fn chain(&self, dev: &mut dyn BlockDev, first: u64, contiguous: Option<u64>) -> Result<Vec<u8>, FsError> {
        if let Some(len) = contiguous {
            return self.read(dev, self.offset(first), len.min(64 << 20) as usize);
        }
        let mut out = Vec::new();
        let mut c = first;
        let end = match self.kind {
            Kind::Fat12 => 0xFF8,
            Kind::Fat16 => 0xFFF8,
            Kind::ExFat => 0xFFFF_FFF7,
            _ => 0x0FFF_FFF8,
        };
        for _ in 0..65536 {
            if c < 2 || c >= self.clusters + 2 || out.len() > 64 << 20 {
                break;
            }
            out.extend(self.read(dev, self.offset(c), self.cluster as usize)?);
            let next = self.fat.get(c as usize).copied().unwrap_or(0) as u64;
            if next >= end || next < 2 {
                break;
            }
            c = next;
        }
        Ok(out)
    }

    /// Look through every folder for deleted photos and videos.
    fn deleted_files(&mut self, dev: &mut dyn BlockDev) {
        let root = match self.kind {
            Kind::Fat12 | Kind::Fat16 => self.read(dev, self.root.0, self.root.1 as usize).unwrap_or_default(),
            Kind::Fat32 | Kind::ExFat => self.chain(dev, self.root_cluster, None).unwrap_or_default(),
            Kind::Raw => return,
        };
        let mut todo = vec![(root, 0u32)];
        let mut seen = 0;
        while let Some((dir, depth)) = todo.pop() {
            seen += 1;
            if seen > 20_000 {
                break;
            }
            let subs = if self.kind == Kind::ExFat { self.exfat_dir(dev, &dir) } else { self.fat_dir(dev, &dir) };
            if depth < 16 {
                for s in subs {
                    todo.push((s, depth + 1));
                }
            }
        }
        if !self.found.is_empty() {
            kprintln!("recover: {} deleted photos and videos whole", self.found.len());
        }
    }

    /// A FAT folder: deleted files considered; its folders (live ones, and the first cluster
    /// of deleted ones) handed back to look in.
    fn fat_dir(&mut self, dev: &mut dyn BlockDev, dir: &[u8]) -> Vec<Vec<u8>> {
        let mut subs = Vec::new();
        let mut long: Vec<[u16; 13]> = Vec::new();
        for e in dir.chunks_exact(32) {
            if e[0] == 0 {
                break;
            }
            let attr = e[11];
            if attr & 0x3F == 0x0F {
                // A long name's part (kept, deleted or not, for the entry that follows).
                let mut part = [0u16; 13];
                for (k, &p) in [1usize, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30].iter().enumerate() {
                    part[k] = le16(e, p);
                }
                long.push(part);
                continue;
            }
            let parts = core::mem::take(&mut long);
            if attr & 0x08 != 0 || e[0] == b'.' {
                continue;
            }
            let deleted = e[0] == 0xE5;
            let first = if self.kind == Kind::Fat32 { (le16(e, 20) as u64) << 16 } else { 0 } | le16(e, 26) as u64;
            let name = if parts.is_empty() {
                let base: String = e[0..8].iter().map(|&c| if c == 0xE5 { '_' } else { c as char }).collect::<String>().trim_end().into();
                let ext: String = e[8..11].iter().map(|&c| c as char).collect::<String>().trim_end().into();
                if ext.is_empty() { base } else { format!("{}.{}", base, ext) }
            } else {
                let units: Vec<u16> = parts.iter().rev().flat_map(|p| p.iter().copied()).take_while(|&u| u != 0 && u != 0xFFFF).collect();
                String::from_utf16_lossy(&units)
            };
            if attr & 0x10 != 0 {
                // A folder: a live one whole, a deleted one's first cluster.
                if first >= 2 {
                    let d = if deleted { self.read(dev, self.offset(first), self.cluster as usize).ok() } else { self.chain(dev, first, None).ok() };
                    if let Some(d) = d {
                        subs.push(d);
                    }
                }
                continue;
            }
            if deleted {
                self.consider(dev, name, first, le32(e, 28) as u64);
            }
        }
        subs
    }

    /// An exFAT folder: entry sets of a file entry (85, or 05 deleted), its stream extension
    /// (C0 / 40) and its name (C1 / 41).
    fn exfat_dir(&mut self, dev: &mut dyn BlockDev, dir: &[u8]) -> Vec<Vec<u8>> {
        let mut subs = Vec::new();
        let ents: Vec<&[u8]> = dir.chunks_exact(32).collect();
        let mut k = 0;
        while k < ents.len() {
            let e = ents[k];
            if e[0] == 0 {
                break;
            }
            if e[0] & 0x7F != 0x05 || k + 2 >= ents.len() {
                k += 1;
                continue;
            }
            let deleted = e[0] & 0x80 == 0;
            let secondary = e[1] as usize;
            let attr = le16(e, 4);
            let stream = ents[k + 1];
            if stream[0] & 0x7F != 0x40 || secondary < 2 {
                k += 1;
                continue;
            }
            let (no_chain, name_len) = (stream[1] & 2 != 0, stream[3] as usize);
            let (first, size) = (le32(stream, 20) as u64, le64(stream, 24));
            let mut units = Vec::new();
            for j in 0..secondary - 1 {
                let Some(n) = ents.get(k + 2 + j) else { break };
                if n[0] & 0x7F != 0x41 {
                    break;
                }
                units.extend((0..15).map(|i| le16(n, 2 + 2 * i)));
            }
            units.truncate(name_len);
            let name = String::from_utf16_lossy(&units);
            if attr & 0x10 != 0 {
                if first >= 2 && !deleted {
                    if let Ok(d) = self.chain(dev, first, no_chain.then_some(size)) {
                        subs.push(d);
                    }
                }
            } else if deleted {
                self.consider(dev, name, first, size);
            }
            k += 1 + secondary;
        }
        subs
    }

    /// A deleted file: brought back if its clusters are all still free and its first bytes
    /// fit its name.
    fn consider(&mut self, dev: &mut dyn BlockDev, name: String, first: u64, size: u64) {
        let Some(video) = media_name(&name) else { return };
        if first < 2 || size == 0 || size > MAX_FILE {
            return;
        }
        let n = size.div_ceil(self.cluster);
        if first + n > self.clusters + 2 || !(first..first + n).all(|c| self.free(c)) {
            kprintln!("recover: \"{}\" was deleted, but part of it has been used since", name);
            return;
        }
        let at = self.start + self.offset(first);
        let Ok(head) = self.read(dev, self.offset(first), 16) else { return };
        if !fits(&name, &head) {
            kprintln!("recover: \"{}\" was deleted, and its place holds something else now", name);
            return;
        }
        self.claimed.push((at, at + n * self.cluster));
        self.add(Found { name, at, len: size, video, deleted: true });
    }

    fn add(&mut self, f: Found) {
        if f.video {
            self.videos += 1;
        } else {
            self.photos += 1;
        }
        self.found.push(f);
    }

    /// How far the search has got, in percent.
    pub fn percent(&self) -> u32 {
        let total = if self.kind == Kind::Raw { self.len } else { self.clusters + 2 };
        (self.next * 100 / total.max(1)).min(100) as u32
    }

    /// Search about `budget` bytes more of free space (true when the whole drive is done).
    pub fn step(&mut self, dev: &mut dyn BlockDev, budget: u64) -> bool {
        if self.done {
            return true;
        }
        let raw = self.kind == Kind::Raw;
        let unit = if raw { 512 } else { self.cluster };
        let end = if raw { self.len / 512 } else { self.clusters + 2 };
        if self.next < 2 && !raw {
            self.next = 2;
        }
        let mut spent = 0u64;
        while self.next < end && spent < budget {
            // A run of free units, read together (at most a megabyte or so).
            if !self.free(self.next) {
                self.next += 1;
                continue;
            }
            let mut run = 1u64;
            while self.next + run < end && run * unit < (1 << 20) && self.free(self.next + run) {
                run += 1;
            }
            let at = if raw { self.next * 512 } else { self.offset(self.next) };
            let Ok(data) = self.read(dev, at, (run * unit) as usize) else {
                self.next += run;
                continue;
            };
            spent += run * unit;
            let mut skip_to = None;
            for k in 0..run {
                let abs = self.start + at + k * unit;
                if self.claimed.iter().any(|&(a, z)| abs >= a && abs < z) {
                    continue;
                }
                let head = &data[(k * unit) as usize..((k * unit) as usize + 16).min(data.len())];
                let Some((ext, video)) = signature(head) else { continue };
                // Followed to its end; all of it must be in free space.
                let limit = (self.start + self.len - abs).min(MAX_FILE);
                let mut r = Reader { dev: &mut *dev, base: abs, end: self.start + self.len, buf: Vec::new(), buf_at: 0 };
                let Some(len) = length(&mut r, ext, limit) else { continue };
                let n = len.div_ceil(unit);
                let c = self.next + k;
                if !raw && !(c..c + n).all(|x| self.free(x)) {
                    continue;
                }
                self.names += 1;
                let name = format!("Recovered {} {:04}.{}", if video { "video" } else { "photo" }, self.names, ext);
                self.claimed.push((abs, abs + n * unit));
                self.add(Found { name, at: abs, len, video, deleted: false });
                skip_to = Some(c + n);
                break;
            }
            self.next = skip_to.unwrap_or(self.next + run);
        }
        if self.next >= end {
            self.done = true;
            kprintln!("recover: done: {} photos and {} videos", self.photos, self.videos);
        }
        self.done
    }
}
