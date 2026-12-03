//! UDF, the file system of discs without ISO 9660 (or beside it): DVDs and Blu-ray discs
//! made by some programs, and the discs Windows burns "like a USB flash drive" (Live File
//! System). Read only. As ECMA-167 and OSTA's UDF 1.02 to 2.60 lay it out: the volume
//! recognition sequence (BEA01, NSR02/NSR03), the anchor at sector 256 (or near the end), the
//! volume descriptors (partition, logical volume and its partition maps), the file set and its
//! root directory, file entries (plain and extended) with their allocation descriptors (short,
//! long, or the data inside the entry), and file identifiers in directories. Partitions:
//! physical ones (with or without a sparing table), virtual ones (write-once discs, through
//! the virtual allocation table in the last recorded sector) and metadata partitions (UDF 2.50
//! and later: the file system's own data in a metadata file).

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::{BlockDev, DirEntry, FsError, VolumeIo};

const SECTOR: u64 = 2048;

fn le16(b: &[u8], p: usize) -> u16 {
    u16::from_le_bytes([b[p], b[p + 1]])
}
fn le32(b: &[u8], p: usize) -> u32 {
    u32::from_le_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]])
}
fn le64(b: &[u8], p: usize) -> u64 {
    u64::from_le_bytes(b[p..p + 8].try_into().unwrap())
}

/// A descriptor's tag identifier, if its header checks out (checksum and recorded place are
/// not insisted on: some writers get the place wrong).
fn tag(b: &[u8]) -> Option<u16> {
    if b.len() < 16 {
        return None;
    }
    let sum = b[..16].iter().enumerate().filter(|(i, _)| *i != 4).fold(0u8, |a, (_, &x)| a.wrapping_add(x));
    (sum == b[4]).then(|| le16(b, 0))
}

/// OSTA compressed Unicode: a first byte of 8 (one byte a character) or 16 (UTF-16, big end
/// first).
fn cs0(b: &[u8]) -> String {
    match b.first() {
        Some(8) | Some(254) => b[1..].iter().map(|&c| c as char).collect(),
        Some(16) | Some(255) => {
            let u: Vec<u16> = b[1..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&u)
        }
        _ => String::new(),
    }
}

/// A "dstring": compressed Unicode in a fixed field, its used length in the last byte.
fn dstring(b: &[u8]) -> String {
    let n = *b.last().unwrap_or(&0) as usize;
    let s = cs0(&b[..n.min(b.len() - 1)]);
    String::from(s.trim_end_matches('\0').trim())
}

#[derive(Clone, Copy, Debug)]
enum Map {
    /// Blocks of a partition, from its start.
    Physical { start: u64, len: u64 },
    /// A write-once disc's partition: block n is wherever the VAT says.
    Virtual { start: u64 },
    /// UDF 2.50: blocks of the metadata file (`Udf::meta`).
    Metadata,
}

/// Where a file's bytes are: (first device sector or None for an unrecorded extent, bytes).
type Extents = Vec<(Option<u64>, u64)>;

pub struct Udf {
    maps: Vec<Map>,
    /// The virtual allocation table (virtual partitions).
    vat: Vec<u32>,
    /// The metadata file's extents (metadata partitions).
    meta: Extents,
    root: DirEntry,
    /// The last file read: its extents (players read a file a piece at a time).
    last: Option<((u16, u32), Extents)>,
    /// Read ahead: which file, from where, and the bytes.
    ahead: Option<((u16, u32), u64, Vec<u8>)>,
}

/// How much is read ahead at a time.
const AHEAD: u64 = 512 * 1024;

/// Whether the volume at device block `start` has UDF's recognition sequence.
pub fn is_udf(dev: &mut dyn BlockDev, start: u64) -> bool {
    let bs = dev.block_size() as u64;
    if bs > SECTOR || SECTOR % bs != 0 {
        return false;
    }
    let mut b = vec![0u8; SECTOR as usize];
    let mut bea = false;
    for s in 16..32u64 {
        if dev.read_blocks(start + s * SECTOR / bs, &mut b).is_err() {
            return false;
        }
        match &b[1..6] {
            b"BEA01" => bea = true,
            b"NSR02" | b"NSR03" if bea => return true,
            b"CD001" | b"CDW02" | b"BOOT2" => {}
            _ if b[1..6].iter().all(|&c| c == 0) => {
                if bea {
                    return false;
                }
            }
            _ => return false,
        }
    }
    false
}

impl Udf {
    /// Mount: (file system, sector access, label, size in bytes). `total`: the volume's
    /// sectors, for the anchor at the end and the virtual allocation table.
    pub fn mount(dev: &mut dyn BlockDev, start: u64, total: u64) -> Option<(Udf, VolumeIo, String, u64)> {
        let mut io = VolumeIo::new(start, SECTOR as usize);
        // The anchor: sector 256, else the last, else 256 before the last.
        let mut vds = None;
        for at in [256, total.saturating_sub(1), total.saturating_sub(257)] {
            if let Ok(d) = io.sector(dev, at) {
                if tag(d) == Some(2) {
                    vds = Some((le32(d, 20) as u64, le32(d, 16) as u64 / SECTOR));
                    break;
                }
            }
        }
        let (vds_at, vds_len) = vds?;
        // The volume descriptors.
        let mut label = String::new();
        let mut parts: Vec<(u16, u64, u64)> = Vec::new();
        let mut lvd: Option<Vec<u8>> = None;
        for s in vds_at..vds_at + vds_len.clamp(1, 64) {
            let d = io.sector(dev, s).ok()?.to_vec();
            match tag(&d) {
                Some(1) if label.is_empty() => label = dstring(&d[24..56]),
                Some(5) => parts.push((le16(&d, 22), le32(&d, 188) as u64, le32(&d, 192) as u64)),
                Some(6) if lvd.is_none() => lvd = Some(d),
                Some(8) => break,
                _ => {}
            }
        }
        let lvd = lvd?;
        if le32(&lvd, 212) as u64 != SECTOR {
            return None; // only 2048-byte blocks
        }
        let lv_label = dstring(&lvd[84..212]);
        if !lv_label.is_empty() {
            label = lv_label;
        }
        let fsd_at = (le16(&lvd, 252 + 4), le32(&lvd, 252));
        let nmaps = le32(&lvd, 268) as usize;
        let table_len = le32(&lvd, 264) as usize;
        let mut maps = Vec::new();
        let mut meta_at = None;
        let mut virt = false;
        let mut p = 440;
        for _ in 0..nmaps.min(8) {
            if p + 2 > lvd.len() || p + 2 > 440 + table_len {
                break;
            }
            let (ty, len) = (lvd[p], lvd[p + 1] as usize);
            if len < 6 || p + len > lvd.len() {
                break;
            }
            let m = &lvd[p..p + len];
            let part = |num: u16| parts.iter().find(|q| q.0 == num).map(|q| (q.1, q.2));
            match ty {
                1 => {
                    let (s, l) = part(le16(m, 4))?;
                    maps.push(Map::Physical { start: s, len: l });
                }
                2 if len >= 40 => {
                    let id = &m[5..28];
                    let (s, l) = part(le16(m, 38))?;
                    if id.starts_with(b"UDF Virtual Partition") {
                        maps.push(Map::Virtual { start: s });
                        virt = true;
                    } else if id.starts_with(b"UDF Metadata Partition") && len >= 48 {
                        // On the physical partition of the same number (given as a type 1 map).
                        let under = maps.iter().position(|q| matches!(q, Map::Physical { start, .. } if *start == s)).unwrap_or(0);
                        meta_at = Some((under, le32(m, 40)));
                        maps.push(Map::Metadata);
                    } else {
                        // A sparable partition (rewritable discs): blocks as they are (a
                        // remapped bad packet is rare enough to leave out).
                        maps.push(Map::Physical { start: s, len: l });
                    }
                }
                _ => return None,
            }
            p += len;
        }
        if maps.is_empty() {
            return None;
        }
        let mut udf = Udf { maps, vat: Vec::new(), meta: Vec::new(), root: DirEntry::dir(String::new(), 0), last: None, ahead: None };
        // A write-once disc: the virtual allocation table is the last recorded sector's file.
        if virt {
            let phys = udf.maps.iter().position(|m| matches!(m, Map::Physical { .. })).unwrap_or(0);
            let vat_ok = (0..8u64).filter_map(|k| total.checked_sub(1 + k)).any(|s| udf.load_vat(&mut io, dev, s, phys).is_some());
            if !vat_ok {
                return None;
            }
        }
        if let Some((under, at)) = meta_at {
            let (e, ..) = udf.entry_at(&mut io, dev, under as u16, at)?;
            udf.meta = e;
        }
        // The file set, and its root directory.
        let fsd = udf.block(&mut io, dev, fsd_at.0, fsd_at.1)?;
        if tag(&fsd) != Some(256) {
            return None;
        }
        let root = (le16(&fsd, 400 + 8), le32(&fsd, 400 + 4));
        udf.root = DirEntry { name: String::new(), is_dir: true, size: 0, first_cluster: root.1, contiguous: false, loc: vec![root.0 as u64, root.1 as u64], mtime: 0 };
        let size = total * SECTOR;
        Some((udf, io, label, size))
    }

    /// The VAT's file entry at device sector `s` (on the volume): its table.
    fn load_vat(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, s: u64, phys: usize) -> Option<()> {
        let d = io.sector(dev, s).ok()?.to_vec();
        if !matches!(tag(&d), Some(261 | 266)) {
            return None;
        }
        let file_type = d[16 + 11];
        let data = self.fe_data(io, dev, &d, phys as u16, 0, 16 << 20).ok()?;
        let entries = if file_type == 248 {
            // UDF 2.00 on: a header (its length first), then the table.
            let hl = le16(&data, 0) as usize;
            data.get(hl..)?
        } else {
            // UDF 1.50: the table, then "*UDF Virtual Alloc Tbl" and the previous VAT's place.
            let n = data.len().checked_sub(36)?;
            if &data[n + 1..n + 23] != b"UDF Virtual Alloc Tbl" {
                return None;
            }
            &data[..n]
        };
        self.vat = entries.chunks_exact(4).map(|c| le32(c, 0)).collect();
        Some(())
    }

    /// The device sector (on the volume) of logical block `lbn` of partition `part`.
    fn sector_of(&self, part: u16, lbn: u32) -> Option<u64> {
        match *self.maps.get(part as usize)? {
            Map::Physical { start, len } => (len == 0 || (lbn as u64) < len).then_some(start + lbn as u64),
            Map::Virtual { start } => {
                let v = *self.vat.get(lbn as usize)?;
                (v != u32::MAX).then_some(start + v as u64)
            }
            Map::Metadata => {
                // Through the metadata file's extents.
                let mut off = lbn as u64 * SECTOR;
                for &(s, len) in &self.meta {
                    if off < len {
                        return s.map(|s| s + off / SECTOR);
                    }
                    off -= len.div_ceil(SECTOR) * SECTOR;
                }
                None
            }
        }
    }

    fn block(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, part: u16, lbn: u32) -> Option<Vec<u8>> {
        let s = self.sector_of(part, lbn)?;
        io.sector(dev, s).ok().map(|d| d.to_vec())
    }

    /// A file entry's extents and size (its allocation descriptors; continued ones followed).
    /// No extents and `true`: the data is inside the entry.
    fn extents_of(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, fe: &[u8], part: u16) -> Option<(Extents, u64, bool)> {
        let (size, l_ea, l_ad, base) = match tag(fe)? {
            261 => (le64(fe, 56), le32(fe, 168) as usize, le32(fe, 172) as usize, 176),
            266 => (le64(fe, 56), le32(fe, 208) as usize, le32(fe, 212) as usize, 216),
            _ => return None,
        };
        let flags = le16(fe, 16 + 18);
        let ad = base + l_ea;
        let ads = fe.get(ad..ad + l_ad)?;
        let mut ext: Extents = Vec::new();
        match flags & 7 {
            3 => return Some((Vec::new(), size, true)),
            t @ (0 | 1) => {
                let step = if t == 0 { 8 } else { 16 };
                let mut list = ads.to_vec();
                let mut guard = 0;
                'more: loop {
                    for d in list.chunks_exact(step) {
                        let raw = le32(d, 0);
                        let (kind, len) = (raw >> 30, (raw & 0x3FFF_FFFF) as u64);
                        if len == 0 {
                            break 'more;
                        }
                        let (lbn, p) = if t == 0 { (le32(d, 4), part) } else { (le32(d, 4), le16(d, 8)) };
                        if kind == 3 {
                            // More descriptors in an allocation extent descriptor.
                            guard += 1;
                            if guard > 64 {
                                break 'more;
                            }
                            let aed = self.block(io, dev, p, lbn)?;
                            if tag(&aed) != Some(258) {
                                break 'more;
                            }
                            let n = (le32(&aed, 20) as usize).min(aed.len() - 24);
                            list = aed[24..24 + n].to_vec();
                            continue 'more;
                        }
                        let s = if kind == 0 { Some(self.sector_of(p, lbn)?) } else { None };
                        ext.push((s, len));
                    }
                    break;
                }
            }
            _ => return None,
        }
        Some((ext, size, false))
    }

    /// Bytes `off..off + len` of the file whose entry is `fe`.
    fn fe_data(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, fe: &[u8], part: u16, off: u64, len: usize) -> Result<Vec<u8>, FsError> {
        let (ext, size, inside) = self.extents_of(io, dev, fe, part).ok_or(FsError::Corrupt)?;
        let len = len.min(size.saturating_sub(off) as usize);
        if inside {
            let (l_ea, l_ad, base) = if tag(fe) == Some(266) { (le32(fe, 208), le32(fe, 212), 216) } else { (le32(fe, 168), le32(fe, 172), 176) };
            let a = base + l_ea as usize;
            let data = fe.get(a..a + l_ad as usize).ok_or(FsError::Corrupt)?;
            let s = (off as usize).min(data.len());
            return Ok(data[s..(s + len).min(data.len())].to_vec());
        }
        self.read_extents(io, dev, &ext, off, len)
    }

    /// The file entry at (`part`, `lbn`): its extents and size (none and `true`: the data is
    /// inside the entry), and the entry.
    fn entry_at(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, part: u16, lbn: u32) -> Option<(Extents, u64, bool, Vec<u8>)> {
        let fe = self.block(io, dev, part, lbn)?;
        let (ext, size, inside) = self.extents_of(io, dev, &fe, part)?;
        Some((ext, size, inside, fe))
    }

    /// Bytes `off..off + len` of a file with these extents.
    fn read_extents(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, ext: &Extents, off: u64, len: usize) -> Result<Vec<u8>, FsError> {
        let mut out = Vec::with_capacity(len);
        let mut pos = 0u64;
        for &(s, elen) in ext {
            if out.len() >= len {
                break;
            }
            let end = pos + elen;
            if off + (out.len() as u64) < end {
                let from = off + out.len() as u64 - pos;
                let n = ((elen - from) as usize).min(len - out.len());
                match s {
                    Some(s) => {
                        let first = s + from / SECTOR;
                        let skip = (from % SECTOR) as usize;
                        let sectors = (skip + n).div_ceil(SECTOR as usize);
                        let mut buf = vec![0u8; sectors * SECTOR as usize];
                        let mut done = 0;
                        while done < sectors {
                            let k = (sectors - done).min(32);
                            io.read_sectors(dev, first + done as u64, &mut buf[done * SECTOR as usize..(done + k) * SECTOR as usize])?;
                            done += k;
                        }
                        out.extend_from_slice(&buf[skip..skip + n]);
                    }
                    None => out.resize(out.len() + n, 0),
                }
            }
            pos = end;
        }
        Ok(out)
    }

    /// A file's whole data (a directory's too), wherever it is.
    fn file_data(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, part: u16, lbn: u32, off: u64, len: usize) -> Result<Vec<u8>, FsError> {
        if let Some(((p, l), ext)) = &self.last {
            if (*p, *l) == (part, lbn) {
                let ext = ext.clone();
                return self.read_extents(io, dev, &ext, off, len);
            }
        }
        let (ext, size, inside, fe) = self.entry_at(io, dev, part, lbn).ok_or(FsError::Corrupt)?;
        if inside {
            return self.fe_data(io, dev, &fe, part, off, len);
        }
        let len = len.min(size.saturating_sub(off) as usize);
        self.last = Some(((part, lbn), ext.clone()));
        self.read_extents(io, dev, &ext, off, len)
    }

    pub fn root(&self) -> DirEntry {
        self.root.clone()
    }

    fn place(e: &DirEntry) -> (u16, u32) {
        (e.loc.first().copied().unwrap_or(0) as u16, e.loc.get(1).copied().unwrap_or(e.first_cluster as u64) as u32)
    }

    pub fn list(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, dir: &DirEntry) -> Result<Vec<DirEntry>, FsError> {
        let (part, lbn) = Self::place(dir);
        let data = self.file_data(io, dev, part, lbn, 0, 16 << 20)?;
        let mut out = Vec::new();
        let mut p = 0;
        while p + 38 <= data.len() {
            let d = &data[p..];
            if tag(d) != Some(257) {
                break;
            }
            let chars = d[18];
            let l_fi = d[19] as usize;
            let l_iu = le16(d, 36) as usize;
            let total = (38 + l_iu + l_fi + 3) & !3;
            if p + total > data.len() {
                break;
            }
            let (cpart, clbn) = (le16(d, 28), le32(d, 24));
            p += total;
            // Deleted entries and the parent ("..").
            if chars & 0x0C != 0 || l_fi == 0 {
                continue;
            }
            let name = cs0(&d[38 + l_iu..38 + l_iu + l_fi]);
            if name.is_empty() {
                continue;
            }
            let is_dir = chars & 2 != 0;
            // The size is in the file's own entry.
            let (size, mtime) = match self.block(io, dev, cpart, clbn) {
                Some(fe) if matches!(tag(&fe), Some(261 | 266)) => {
                    let t = if tag(&fe) == Some(266) { 92 } else { 84 };
                    (le64(&fe, 56), fat_time(&fe[t..t + 12]))
                }
                _ => continue,
            };
            out.push(DirEntry { name, is_dir, size: if is_dir { 0 } else { size }, first_cluster: clbn, contiguous: false, loc: vec![cpart as u64, clbn as u64], mtime });
        }
        Ok(out)
    }

    pub fn read_part(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, file: &DirEntry, offset: u64, len: usize) -> Result<Vec<u8>, FsError> {
        if offset >= file.size {
            return Ok(Vec::new());
        }
        let len = (len as u64).min(file.size - offset) as usize;
        let (part, lbn) = Self::place(file);
        // Read ahead (from this file only).
        if let Some((f, at, buf)) = &self.ahead {
            if *f == (part, lbn) && offset >= *at && offset + len as u64 <= at + buf.len() as u64 {
                let s = (offset - at) as usize;
                return Ok(buf[s..s + len].to_vec());
            }
        }
        let want = (len as u64).max(AHEAD.min(file.size - offset)) as usize;
        let buf = self.file_data(io, dev, part, lbn, offset, want)?;
        let out = buf[..len.min(buf.len())].to_vec();
        self.ahead = Some(((part, lbn), offset, buf));
        Ok(out)
    }

    pub fn read_file(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, file: &DirEntry) -> Result<Vec<u8>, FsError> {
        let (part, lbn) = Self::place(file);
        self.file_data(io, dev, part, lbn, 0, file.size as usize)
    }
}

/// A UDF timestamp as a FAT-style time (0 if before 1980).
fn fat_time(t: &[u8]) -> u32 {
    let year = le16(t, 2) as u32;
    if !(1980..2108).contains(&year) {
        return 0;
    }
    let (mon, day, h, m, s) = (t[4] as u32, t[5] as u32, t[6] as u32, t[7] as u32, t[8] as u32);
    (year - 1980) << 25 | mon << 21 | day << 16 | h << 11 | m << 5 | s / 2
}
