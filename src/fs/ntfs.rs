//! NTFS, read-only: the file system of Windows' own disks and of most big external drives
//! made for Windows. Theos lists folders and reads files; it never writes to one.
//!
//! Everything on an NTFS volume is a record in the Master File Table (the MFT, itself a
//! file: record 0). A record holds attributes: the file's names, its times, and its data,
//! either inside the record ("resident", small files) or as runs of clusters elsewhere. A
//! file with many pieces spreads its attributes over more records, named in an attribute
//! list. A folder is an index of its files' names: a root node inside the record and, for
//! big folders, more nodes in blocks of their own.
//!
//! Read here: resident and run data, holes (sparse files), the part not yet written
//! (zeros), attribute lists, big folders, and files compressed by NTFS itself (LZNT1).
//! Not read: encrypted files (they aren't listed). Not shown: Windows' own system files
//! and folders (hidden and system both), links to other folders (they would list the same
//! files twice), and the short "8.3" names.

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::{BlockDev, DirEntry, FsError, VolumeIo};

const ATTR_LIST: u32 = 0x20;
const VOLUME_NAME: u32 = 0x60;
const DATA: u32 = 0x80;
const INDEX_ROOT: u32 = 0x90;
const INDEX_ALLOCATION: u32 = 0xA0;
const BITMAP: u32 = 0xB0;
/// "$I30": the name of a folder's index of file names.
const I30: [u16; 4] = [0x24, 0x49, 0x33, 0x30];
/// The root folder's record.
const ROOT: u64 = 5;
/// How many records are remembered.
const KEPT: usize = 48;

fn le16(b: &[u8], p: usize) -> u16 {
    b.get(p..p + 2).map_or(0, |s| u16::from_le_bytes([s[0], s[1]]))
}
fn le32(b: &[u8], p: usize) -> u32 {
    b.get(p..p + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}
fn le64(b: &[u8], p: usize) -> u64 {
    b.get(p..p + 8).map_or(0, |s| u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
}

/// A run of clusters of a file: its first cluster within the file, how many, and where
/// they are on the volume (None: a hole, which reads as zeros).
type Run = (u64, u64, Option<u64>);

/// Where an attribute's content is.
#[derive(Clone)]
enum Content {
    /// Inside the record.
    Resident(Vec<u8>),
    /// In clusters: the runs, the content's length, how much of it has been written (the
    /// rest reads as zeros), and for a compressed file how many clusters are packed
    /// together (0: not compressed).
    Runs { runs: Vec<Run>, size: u64, valid: u64, unit: u64 },
}

impl Content {
    fn size(&self) -> u64 {
        match self {
            Content::Resident(v) => v.len() as u64,
            Content::Runs { size, .. } => *size,
        }
    }
}

pub struct Ntfs {
    sector: usize,
    cluster: usize,
    /// Bytes in an MFT record.
    rec: usize,
    /// Where the MFT is.
    mft: Vec<Run>,
    /// Records read lately.
    recs: VecDeque<(u64, Vec<u8>)>,
    /// The file read last (players read in pieces): its record and where its data is.
    last: Option<(u64, Content)>,
    /// The piece of a compressed file unpacked last: (record, which piece, its bytes).
    unpacked: Option<(u64, u64, Vec<u8>)>,
    /// Free space (bytes), once counted: Theos never writes here, so it stays true.
    free: Option<u64>,
}

pub fn is_ntfs(b: &[u8]) -> bool {
    b.len() >= 512 && &b[3..11] == b"NTFS    " && b[510] == 0x55 && b[511] == 0xAA
}

/// A size given the way the boot sector does: a count of clusters, or (negative) a power
/// of two of bytes.
fn boot_size(v: u8, cluster: usize) -> usize {
    let v = v as i8;
    if v > 0 {
        v as usize * cluster
    } else {
        1usize.checked_shl((-(v as i32)) as u32).unwrap_or(0)
    }
}

/// Undo the "fixups" of a record or index block: the last two bytes of each 512 bytes were
/// swapped for a check value when it was written (so a half-written block shows). False
/// if a check value is wrong.
pub(crate) fn fixup(b: &mut [u8]) -> bool {
    let (at, n) = (le16(b, 4) as usize, le16(b, 6) as usize);
    if n < 2 || at + 2 * n > b.len() {
        return n < 2;
    }
    let stride = b.len() / (n - 1);
    if stride < 2 || stride * (n - 1) != b.len() {
        return false;
    }
    let check = [b[at], b[at + 1]];
    for i in 1..n {
        let end = i * stride;
        if b[end - 2..end] != check {
            return false;
        }
        b[end - 2] = b[at + 2 * i];
        b[end - 1] = b[at + 2 * i + 1];
    }
    true
}

/// A run list (as stored in an attribute) starting at file cluster `vcn`.
fn decode_runs(b: &[u8], mut vcn: u64) -> Vec<Run> {
    let mut out = Vec::new();
    let (mut p, mut lcn) = (0usize, 0i64);
    while p < b.len() && b[p] != 0 {
        let (ls, os) = ((b[p] & 15) as usize, (b[p] >> 4) as usize);
        if ls == 0 || ls > 8 || os > 8 || p + 1 + ls + os > b.len() {
            break;
        }
        let len = b[p + 1..p + 1 + ls].iter().rev().fold(0u64, |a, &x| a << 8 | x as u64);
        let o = &b[p + 1 + ls..p + 1 + ls + os];
        p += 1 + ls + os;
        if os == 0 {
            out.push((vcn, len, None));
        } else {
            // A signed step from the run before.
            let mut d = o.iter().rev().fold(0i64, |a, &x| a << 8 | x as i64);
            if o[os - 1] & 0x80 != 0 && os < 8 {
                d -= 1i64 << (8 * os);
            }
            lcn += d;
            if lcn < 0 {
                break;
            }
            out.push((vcn, len, Some(lcn as u64)));
        }
        vcn = vcn.saturating_add(len);
        if out.len() > 1_000_000 {
            break;
        }
    }
    out
}

/// The attributes of a record, as (where it starts, its length).
fn attributes(rec: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut p = le16(rec, 0x14) as usize;
    while p + 16 <= rec.len() && le32(rec, p) != 0xFFFF_FFFF {
        let len = le32(rec, p + 4) as usize;
        if len < 16 || p + len > rec.len() {
            break;
        }
        out.push((p, len));
        p += len;
    }
    out
}

/// Whether an attribute (its bytes) has this name.
fn named(a: &[u8], name: &[u16]) -> bool {
    let (n, at) = (a[9] as usize, le16(a, 10) as usize);
    n == name.len() && at + 2 * n <= a.len() && (0..n).all(|i| le16(a, at + 2 * i) == name[i])
}

/// The content of a resident attribute.
fn resident(a: &[u8]) -> Option<&[u8]> {
    let (len, at) = (le32(a, 16) as usize, le16(a, 20) as usize);
    a.get(at..at + len)
}

/// Unpack NTFS's own compression (LZNT1) into `want` bytes. It works in chunks that each
/// make 4096 bytes: a 2-byte header (length, and whether it's packed at all), then groups
/// of eight items behind a byte of flags: a literal byte, or two bytes meaning "copy so
/// many bytes from so far back", split between length and distance by how far into the
/// chunk the output is.
fn lznt1(src: &[u8], want: usize) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(want);
    let mut p = 0;
    'chunks: while p + 2 <= src.len() && out.len() < want {
        let h = le16(src, p) as usize;
        if h == 0 {
            break;
        }
        p += 2;
        let end = (p + (h & 0xFFF) + 1).min(src.len());
        let start = out.len();
        if h & 0x8000 == 0 {
            out.extend_from_slice(&src[p..end]);
        } else {
            let mut q = p;
            while q < end {
                let flags = src[q];
                q += 1;
                for bit in 0..8 {
                    if q >= end || out.len() - start >= 4096 {
                        break;
                    }
                    if flags >> bit & 1 == 0 {
                        out.push(src[q]);
                        q += 1;
                        continue;
                    }
                    if q + 2 > end {
                        break 'chunks;
                    }
                    let token = le16(src, q) as usize;
                    q += 2;
                    let pos = out.len() - start;
                    if pos == 0 {
                        break 'chunks;
                    }
                    let (mut mask, mut shift) = (0xFFFusize, 12);
                    let mut i = pos - 1;
                    while i >= 0x10 {
                        mask >>= 1;
                        shift -= 1;
                        i >>= 1;
                    }
                    let (back, len) = ((token >> shift) + 1, (token & mask) + 3);
                    if back > pos {
                        break 'chunks;
                    }
                    for _ in 0..len.min(4096 - pos) {
                        out.push(out[out.len() - back]);
                    }
                }
            }
        }
        p = end;
        out.resize(start + 4096, 0);
    }
    out.resize(want, 0);
    out
}

/// A Windows time (100-nanosecond steps since 1601) as a FAT-style time (0 before 1980).
fn fat_time(t: u64) -> u32 {
    let secs = t / 10_000_000;
    let days = (secs / 86400) as i64 - 134_774; // 1601 to 1970
    let (h, m, s) = ((secs % 86400 / 3600) as u32, (secs % 3600 / 60) as u32, (secs % 60) as u32);
    // (Days to a date: Howard Hinnant's civil_from_days.)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, mo) = ((doy - (153 * mp + 2) / 5 + 1) as u32, (if mp < 10 { mp + 3 } else { mp - 9 }) as u32);
    let y = yoe + era * 400 + (mo <= 2) as i64;
    if !(1980..2108).contains(&y) {
        return 0;
    }
    ((y - 1980) as u32) << 25 | mo << 21 | d << 16 | h << 11 | m << 5 | s / 2
}

impl Ntfs {
    pub fn mount(dev: &mut dyn BlockDev, start: u64, b: &[u8]) -> Option<(Ntfs, VolumeIo, String, u64)> {
        if !is_ntfs(b) {
            return None;
        }
        let sector = le16(b, 0x0B) as usize;
        if !(512..=4096).contains(&sector) || !sector.is_power_of_two() || sector % dev.block_size() != 0 {
            return None;
        }
        let spc = b[0x0D];
        let per = if spc <= 0x80 { spc as usize } else { 1usize.checked_shl(256 - spc as u32)? };
        let cluster = sector * per;
        let rec = boot_size(b[0x40], cluster);
        if cluster == 0 || cluster > 2 << 20 || !(512..=65536).contains(&rec) || rec % 512 != 0 {
            return None;
        }
        let size = le64(b, 0x28) * sector as u64;
        let mft_lcn = le64(b, 0x30);
        let mut io = VolumeIo::new(start, sector);
        let mut fs = Ntfs { sector, cluster, rec, mft: Vec::new(), recs: VecDeque::new(), last: None, unpacked: None, free: None };
        // The MFT's own record says where the rest of the MFT is.
        let mut r0 = fs.read_volume(&mut io, dev, mft_lcn * cluster as u64, rec).ok()?;
        if &r0[..4] != b"FILE" || !fixup(&mut r0) {
            return None;
        }
        for (p, len) in attributes(&r0) {
            let a = &r0[p..p + len];
            if le32(a, 0) == DATA && a[9] == 0 && a[8] != 0 {
                fs.mft.extend(decode_runs(a.get(le16(a, 32) as usize..).unwrap_or(&[]), le64(a, 16)));
            }
        }
        if fs.mft.is_empty() {
            return None;
        }
        // A very scattered MFT lists more of itself in other records (which lie in the
        // part already known).
        if let Ok(Some(Content::Runs { runs, .. })) = fs.find(&mut io, dev, 0, DATA, &[]) {
            fs.mft = runs;
            fs.recs.clear();
        }
        // The volume's name is in record 3.
        let label = match fs.find(&mut io, dev, 3, VOLUME_NAME, &[]) {
            Ok(Some(Content::Resident(v))) => String::from_utf16_lossy(&v.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<u16>>()),
            _ => String::new(),
        };
        Some((fs, io, label, size))
    }

    pub fn root(&self) -> DirEntry {
        DirEntry { name: String::new(), is_dir: true, size: 0, first_cluster: ROOT as u32, contiguous: false, loc: vec![ROOT], mtime: 0 }
    }

    fn number(e: &DirEntry) -> u64 {
        e.loc.first().copied().unwrap_or(e.first_cluster as u64)
    }

    /// Bytes anywhere on the volume.
    fn read_volume(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, at: u64, len: usize) -> Result<Vec<u8>, FsError> {
        let ss = self.sector as u64;
        let first = at / ss;
        let sectors = (at + len as u64).div_ceil(ss) - first;
        let mut buf = vec![0u8; sectors as usize * self.sector];
        io.read_sectors(dev, first, &mut buf)?;
        let skip = (at - first * ss) as usize;
        if skip == 0 {
            buf.truncate(len);
            return Ok(buf);
        }
        Ok(buf[skip..skip + len].to_vec())
    }

    /// `len` bytes from `at` of something stored in runs (holes are zeros).
    fn read_runs(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, runs: &[Run], at: u64, len: usize) -> Result<Vec<u8>, FsError> {
        let mut out = vec![0u8; len];
        let cs = self.cluster as u64;
        let end = at + len as u64;
        for &(vcn, count, lcn) in runs {
            let (r0, r1) = (vcn.saturating_mul(cs), vcn.saturating_add(count).saturating_mul(cs));
            if r1 <= at || r0 >= end {
                continue;
            }
            let Some(lcn) = lcn else { continue };
            let (a, z) = (at.max(r0), end.min(r1));
            let piece = self.read_volume(io, dev, lcn * cs + (a - r0), (z - a) as usize)?;
            out[(a - at) as usize..(z - at) as usize].copy_from_slice(&piece);
        }
        Ok(out)
    }

    /// One record of the MFT, checked and with its fixups undone.
    fn record(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, n: u64) -> Result<Vec<u8>, FsError> {
        if let Some((_, r)) = self.recs.iter().find(|(k, _)| *k == n) {
            return Ok(r.clone());
        }
        let mut r = self.read_runs(io, dev, &self.mft, n * self.rec as u64, self.rec)?;
        if &r[..4] != b"FILE" || !fixup(&mut r) {
            return Err(FsError::Corrupt);
        }
        if self.recs.len() == KEPT {
            self.recs.pop_front();
        }
        self.recs.push_back((n, r.clone()));
        Ok(r)
    }

    /// Where the content of record `n`'s attribute of this kind and name is, put together
    /// from every record the file has. None if it has no such attribute.
    fn find(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, n: u64, kind: u32, name: &[u16]) -> Result<Option<Content>, FsError> {
        let base = self.record(io, dev, n)?;
        let mut runs: Vec<Run> = Vec::new();
        // (size, valid, unit) from the attribute's first piece.
        let mut head: Option<(u64, u64, u64)> = None;
        let take = |rec: &[u8], runs: &mut Vec<Run>, head: &mut Option<(u64, u64, u64)>| -> Result<Option<Vec<u8>>, FsError> {
            for (p, len) in attributes(rec) {
                let a = &rec[p..p + len];
                if le32(a, 0) != kind || !named(a, name) {
                    continue;
                }
                let flags = le16(a, 12);
                if flags & 0x4000 != 0 {
                    return Err(FsError::Io); // encrypted
                }
                if a[8] == 0 {
                    return Ok(resident(a).map(|v| v.to_vec()));
                }
                let first = le64(a, 16);
                if first == 0 {
                    let unit = if flags & 1 != 0 && (1..=8).contains(&a[34]) { 1u64 << a[34] } else { 0 };
                    *head = Some((le64(a, 48), le64(a, 56), unit));
                }
                runs.extend(decode_runs(a.get(le16(a, 32) as usize..).unwrap_or(&[]), first));
            }
            Ok(None)
        };
        if let Some(v) = take(&base, &mut runs, &mut head)? {
            return Ok(Some(Content::Resident(v)));
        }
        // More pieces in other records, named in the attribute list.
        let list = attributes(&base).into_iter().find(|&(p, _)| le32(&base, p) == ATTR_LIST).map(|(p, len)| base[p..p + len].to_vec());
        if let Some(a) = list {
            let entries = if a[8] == 0 {
                resident(&a).map(|v| v.to_vec()).unwrap_or_default()
            } else {
                let lr = decode_runs(a.get(le16(&a, 32) as usize..).unwrap_or(&[]), le64(&a, 16));
                self.read_runs(io, dev, &lr, 0, le64(&a, 48).min(1 << 20) as usize)?
            };
            let mut others: Vec<u64> = Vec::new();
            let mut p = 0;
            while p + 26 <= entries.len() {
                let len = le16(&entries, p + 4) as usize;
                if len < 26 || p + len > entries.len() {
                    break;
                }
                let e = &entries[p..p + len];
                let (nl, no) = (e[6] as usize, e[7] as usize);
                let same = le32(e, 0) == kind && nl == name.len() && (0..nl).all(|i| le16(e, no + 2 * i) == name[i]);
                let rec_no = le64(e, 16) & 0xFFFF_FFFF_FFFF;
                if same && rec_no != n && !others.contains(&rec_no) {
                    others.push(rec_no);
                }
                p += len;
            }
            for o in others {
                let r = self.record(io, dev, o)?;
                if let Some(v) = take(&r, &mut runs, &mut head)? {
                    return Ok(Some(Content::Resident(v)));
                }
            }
        }
        let Some((size, valid, unit)) = head else { return Ok(None) };
        runs.sort_by_key(|r| r.0);
        Ok(Some(Content::Runs { runs, size, valid: valid.min(size), unit }))
    }

    /// `len` bytes from `at` of some content (of file `n`, for remembering unpacked pieces).
    fn read_content(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, n: u64, c: &Content, at: u64, len: usize) -> Result<Vec<u8>, FsError> {
        let len = (len as u64).min(c.size().saturating_sub(at)) as usize;
        match c {
            Content::Resident(v) => Ok(v[at as usize..at as usize + len].to_vec()),
            Content::Runs { runs, valid, unit: 0, .. } => {
                let mut out = self.read_runs(io, dev, runs, at, len)?;
                // What was never written reads as zeros, whatever lies in those clusters.
                if at + len as u64 > *valid {
                    out[valid.saturating_sub(at).min(len as u64) as usize..].fill(0);
                }
                Ok(out)
            }
            Content::Runs { runs, unit, .. } => {
                // Compressed: so many clusters at a time are packed into fewer; the rest of
                // each such piece is a hole.
                let piece = *unit * self.cluster as u64;
                let mut out = Vec::with_capacity(len);
                while out.len() < len {
                    let pos = at + out.len() as u64;
                    let k = pos / piece;
                    if !matches!(&self.unpacked, Some((f, u, _)) if *f == n && *u == k) {
                        let (v0, v1) = (k * *unit, (k + 1) * *unit);
                        let real: u64 = runs.iter().filter(|r| r.2.is_some()).map(|&(v, c, _)| (v + c).min(v1).saturating_sub(v.max(v0))).sum();
                        let raw = self.read_runs(io, dev, runs, k * piece, piece as usize)?;
                        let bytes = if real == 0 || real >= *unit { raw } else { lznt1(&raw[..(real * self.cluster as u64) as usize], piece as usize) };
                        self.unpacked = Some((n, k, bytes));
                    }
                    let Some((_, _, bytes)) = &self.unpacked else { break };
                    let from = (pos - k * piece) as usize;
                    let take = (bytes.len() - from).min(len - out.len());
                    out.extend_from_slice(&bytes[from..from + take]);
                }
                Ok(out)
            }
        }
    }

    /// The file names in an index node (`node` starts at the node's header).
    fn entries(node: &[u8], out: &mut Vec<DirEntry>) {
        let mut p = le32(node, 0) as usize;
        let end = (le32(node, 4) as usize).min(node.len());
        while p + 16 <= end {
            let (len, key_len, flags) = (le16(node, p + 8) as usize, le16(node, p + 10) as usize, le16(node, p + 12));
            if flags & 2 != 0 || len < 16 || p + len > end {
                break; // the last entry holds no file
            }
            let key = &node[p + 16..(p + 16 + key_len).min(end)];
            let number = le64(node, p) & 0xFFFF_FFFF_FFFF;
            p += len;
            if key.len() < 66 {
                continue;
            }
            let (attrs, chars, space) = (le32(key, 56), key[64] as usize, key[65]);
            if key.len() < 66 + 2 * chars {
                continue;
            }
            let is_dir = attrs & 0x1000_0000 != 0;
            // Not shown: NTFS's own files (and "."), the short 8.3 names, what Windows hides
            // as its own (hidden and system), links to other folders, encrypted files.
            if number < 16 || space == 2 || attrs & 6 == 6 || (is_dir && attrs & 0x400 != 0) || attrs & 0x4000 != 0 {
                continue;
            }
            let units: Vec<u16> = (0..chars).map(|i| le16(key, 66 + 2 * i)).collect();
            out.push(DirEntry {
                name: String::from_utf16_lossy(&units),
                is_dir,
                size: if is_dir { 0 } else { le64(key, 48) },
                first_cluster: number as u32,
                contiguous: false,
                loc: vec![number],
                mtime: fat_time(le64(key, 16)),
            });
        }
    }

    pub fn list(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, dir: &DirEntry) -> Result<Vec<DirEntry>, FsError> {
        let n = Self::number(dir);
        let Some(Content::Resident(root)) = self.find(io, dev, n, INDEX_ROOT, &I30)? else { return Err(FsError::Corrupt) };
        let mut out = Vec::new();
        if root.len() < 32 {
            return Ok(out);
        }
        Self::entries(&root[16..], &mut out);
        // A big folder: more nodes in blocks of their own (those in use are marked in a
        // bitmap; the others may hold anything).
        let block = le32(&root, 8) as usize;
        if root[28] & 1 != 0 && (512..=1 << 20).contains(&block) && block % 512 == 0 {
            let used = match self.find(io, dev, n, BITMAP, &I30)? {
                Some(c) => {
                    let len = c.size().min(1 << 20) as usize;
                    Some(self.read_content(io, dev, n, &c, 0, len)?)
                }
                None => None,
            };
            if let Some(c) = self.find(io, dev, n, INDEX_ALLOCATION, &I30)? {
                for k in 0..(c.size() / block as u64).min(1 << 18) {
                    if used.as_ref().is_some_and(|u| u.get(k as usize / 8).is_none_or(|b| b >> (k % 8) & 1 == 0)) {
                        continue;
                    }
                    let mut b = self.read_content(io, dev, n, &c, k * block as u64, block)?;
                    if b.len() == block && &b[..4] == b"INDX" && fixup(&mut b) {
                        Self::entries(&b[0x18..], &mut out);
                    }
                }
            }
        }
        Ok(out)
    }

    /// Where a file's data is (remembered for the next piece).
    fn data_of(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, n: u64) -> Result<Content, FsError> {
        if let Some((k, c)) = &self.last {
            if *k == n {
                return Ok(c.clone());
            }
        }
        let c = self.find(io, dev, n, DATA, &[])?.unwrap_or(Content::Resident(Vec::new()));
        self.last = Some((n, c.clone()));
        Ok(c)
    }

    /// Free space in bytes: the clear bits of $Bitmap (record 6, a bit for each cluster),
    /// counted a megabyte at a time, once. A bitmap over 32 MB (a drive of more than a
    /// terabyte, with the usual clusters) isn't read through just for this: TooBig.
    pub fn free_bytes(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev) -> Result<u64, FsError> {
        if let Some(f) = self.free {
            return Ok(f);
        }
        let c = self.data_of(io, dev, 6)?;
        let size = c.size();
        if size > 32 << 20 {
            return Err(FsError::TooBig);
        }
        let (mut clear, mut at) = (0u64, 0u64);
        while at < size {
            let piece = self.read_content(io, dev, 6, &c, at, (size - at).min(1 << 20) as usize)?;
            if piece.is_empty() {
                break;
            }
            clear += piece.iter().map(|b| b.count_zeros() as u64).sum::<u64>();
            at += piece.len() as u64;
        }
        let free = clear * self.cluster as u64;
        self.free = Some(free);
        Ok(free)
    }

    pub fn read_part(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, file: &DirEntry, offset: u64, len: usize) -> Result<Vec<u8>, FsError> {
        let n = Self::number(file);
        let c = self.data_of(io, dev, n)?;
        if offset >= c.size() {
            return Ok(Vec::new());
        }
        self.read_content(io, dev, n, &c, offset, len)
    }

    pub fn read_file(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, file: &DirEntry) -> Result<Vec<u8>, FsError> {
        let n = Self::number(file);
        let c = self.data_of(io, dev, n)?;
        if c.size() > super::MAX_FILE {
            return Err(FsError::TooBig);
        }
        self.read_content(io, dev, n, &c, 0, c.size() as usize)
    }
}
