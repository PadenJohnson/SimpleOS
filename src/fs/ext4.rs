//! ext2, ext3 and ext4: Linux's own file systems. USB drives formatted on Linux, the disks
//! of a Linux PC, and the disks of a home NAS (a Synology or QNAP box set up with ext4,
//! usually inside a Linux RAID: see `raid.rs`). This is the reading half: folders listed,
//! files read. Adding files to USB drives is in `ext4w.rs`.
//!
//! The volume is split into block groups, each with a table of inodes (one per file or
//! folder: its kind, size, times and where its data is). A file's data is found through an
//! extent tree (ext4: runs of blocks) or, on ext2 and ext3, through block maps (lists of
//! blocks, then lists of lists). A folder's data is a list of names and inode numbers (big
//! folders add an index, which isn't needed to read them all). Small files and folders can
//! live inside the inode itself ("inline data").
//!
//! Not shown: names starting with a dot (Linux's hidden files: settings, caches), the
//! "lost+found" folder, links, devices, and files encrypted with Linux's fscrypt. A volume
//! that wasn't put away properly may have its newest changes still in its journal, which
//! isn't read; everything written before that is.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::{BlockDev, DirEntry, FsError, VolumeIo};

fn le16(b: &[u8], p: usize) -> u16 {
    b.get(p..p + 2).map_or(0, |s| u16::from_le_bytes([s[0], s[1]]))
}
fn le32(b: &[u8], p: usize) -> u32 {
    b.get(p..p + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

const MAGIC: u16 = 0xEF53;
const ROOT: u32 = 2;
// Features (incompatible ones: a reader must know them).
const FILETYPE: u32 = 0x2;
const META_BG: u32 = 0x10;
const BIT64: u32 = 0x80;
const SPARSE_SUPER: u32 = 0x1; // read-only-compatible
// Inode flags.
const FL_ENCRYPT: u32 = 0x800;
const FL_EXTENTS: u32 = 0x8_0000;
const FL_INLINE: u32 = 0x1000_0000;

/// A run of a file's blocks: its first block within the file, how many, and where they
/// are on the volume (None: not written yet, or a hole: reads as zeros).
type Run = (u64, u64, Option<u64>);

/// Whether these bytes (the volume's bytes 1024 to 2047) are an ext2/3/4 superblock.
pub fn is_ext(sb: &[u8]) -> bool {
    le16(sb, 0x38) == MAGIC && le32(sb, 0x18) <= 6 && le32(sb, 0x20) > 0 && le32(sb, 0x28) > 0 && le32(sb, 0x04) > 0
}

pub struct Ext {
    // (The writer, `ext4w.rs`, uses these too.)
    pub(super) block: usize,
    pub(super) inode_size: usize,
    pub(super) inodes_per_group: u32,
    pub(super) blocks_per_group: u32,
    pub(super) first_data_block: u64,
    pub(super) desc_size: usize,
    pub(super) incompat: u32,
    pub(super) ro_compat: u32,
    pub(super) compat: u32,
    pub(super) first_meta_bg: u64,
    pub(super) groups: u64,
    /// The last file's runs (reading a big file a piece at a time).
    pub(super) last: Option<(u32, Vec<Run>)>,
    /// Why Solon won't add files to it (None: it will), worked out when mounted.
    pub(super) refusal: Option<&'static str>,
    /// Files being added a piece at a time (the volume stays marked "not clean" meanwhile).
    pub(super) staging: u32,
}

/// Seconds since 1970 as a FAT time (what DirEntry keeps).
pub fn unix_to_fat(secs: i64) -> u32 {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (h, m, s) = ((rem / 3600) as u32, (rem % 3600 / 60) as u32, (rem % 60) as u32);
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

impl Ext {
    pub fn mount(dev: &mut dyn BlockDev, start: u64) -> Option<(Ext, VolumeIo, String, u64)> {
        let mut io = VolumeIo::new(start, dev.block_size());
        let mut sb = vec![0u8; 1024];
        io.read_at(dev, 1024, &mut sb).ok()?;
        if !is_ext(&sb) {
            return None;
        }
        let block = 1024usize << le32(&sb, 0x18);
        let incompat = le32(&sb, 0x60);
        // Compression (an old ext2 patch), a journal device, and encrypted file names
        // throughout aren't readable.
        if incompat & (0x1 | 0x8) != 0 {
            return None;
        }
        let rev = le32(&sb, 0x4C);
        let inode_size = if rev == 0 { 128 } else { le16(&sb, 0x58) as usize };
        if !(128..=block).contains(&inode_size) {
            return None;
        }
        let blocks = le32(&sb, 0x04) as u64 | if incompat & BIT64 != 0 { (le32(&sb, 0x150) as u64) << 32 } else { 0 };
        let first_data_block = le32(&sb, 0x14) as u64;
        let blocks_per_group = le32(&sb, 0x20);
        let groups = (blocks.saturating_sub(first_data_block)).div_ceil(blocks_per_group as u64);
        let desc_size = if incompat & BIT64 != 0 { (le16(&sb, 0xFE) as usize).max(32) } else { 32 };
        let label: String = {
            let raw = &sb[0x78..0x88];
            let end = raw.iter().position(|&c| c == 0).unwrap_or(16);
            String::from_utf8_lossy(&raw[..end]).into_owned()
        };
        if incompat & 0x4 != 0 {
            kprintln!("ext4: \"{}\" wasn't put away properly; its newest changes may still be in its journal", label);
        }
        let fs = Ext {
            block,
            inode_size,
            inodes_per_group: le32(&sb, 0x28),
            blocks_per_group,
            first_data_block,
            desc_size,
            incompat,
            ro_compat: le32(&sb, 0x64),
            compat: le32(&sb, 0x5C),
            first_meta_bg: le32(&sb, 0x104) as u64,
            groups,
            last: None,
            refusal: None,
            staging: 0,
        };
        Some((fs, io, label, blocks * block as u64))
    }

    /// 4 for ext4 (extents, 64-bit or flexible groups), 3 for ext3 (a journal), else 2.
    pub fn version(&self) -> u8 {
        if self.incompat & (0x40 | BIT64 | 0x200) != 0 {
            4
        } else if self.compat & 0x4 != 0 {
            3
        } else {
            2
        }
    }

    pub fn root(&self) -> DirEntry {
        DirEntry { name: String::new(), is_dir: true, size: 0, first_cluster: ROOT, contiguous: false, loc: vec![ROOT as u64], mtime: 0 }
    }

    pub(super) fn number(e: &DirEntry) -> u32 {
        e.loc.first().map_or(e.first_cluster, |&n| n as u32)
    }

    /// Bytes anywhere on the volume.
    pub(super) fn read_volume(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, at: u64, len: usize) -> Result<Vec<u8>, FsError> {
        let ss = io.sector as u64;
        let first = at / ss;
        let sectors = (at + len as u64).div_ceil(ss) - first;
        let mut buf = vec![0u8; sectors as usize * io.sector];
        io.read_sectors(dev, first, &mut buf)?;
        let skip = (at - first * ss) as usize;
        if skip == 0 {
            buf.truncate(len);
            return Ok(buf);
        }
        Ok(buf[skip..skip + len].to_vec())
    }

    /// Whether group `g` keeps a copy of the superblock (and so of the descriptors).
    pub(super) fn has_super(&self, g: u64) -> bool {
        if self.ro_compat & SPARSE_SUPER == 0 || g <= 1 {
            return true;
        }
        for p in [3u64, 5, 7] {
            let mut x = p;
            while x < g {
                x *= p;
            }
            if x == g {
                return true;
            }
        }
        false
    }

    /// The first block of group `g`'s inode table.
    pub(super) fn inode_table(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, g: u64) -> Result<u64, FsError> {
        if g >= self.groups {
            return Err(FsError::Corrupt);
        }
        let per_block = (self.block / self.desc_size) as u64;
        let b = g / per_block;
        // Usually the descriptors follow the superblock; with "meta_bg" the later ones are
        // at the start of each run of groups they describe.
        let at = if self.incompat & META_BG == 0 || b < self.first_meta_bg {
            self.first_data_block + 1 + b
        } else {
            let first = b * per_block;
            self.first_data_block + first * self.blocks_per_group as u64 + self.has_super(first) as u64
        };
        let mut d = vec![0u8; self.desc_size];
        io.read_at(dev, at * self.block as u64 + (g % per_block) * self.desc_size as u64, &mut d)?;
        let hi = if self.desc_size >= 64 { (le32(&d, 0x28) as u64) << 32 } else { 0 };
        Ok(le32(&d, 0x08) as u64 | hi)
    }

    pub(super) fn inode(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, n: u32) -> Result<Vec<u8>, FsError> {
        if n == 0 {
            return Err(FsError::Corrupt);
        }
        let (g, k) = (((n - 1) / self.inodes_per_group) as u64, ((n - 1) % self.inodes_per_group) as u64);
        let table = self.inode_table(io, dev, g)?;
        let mut ino = vec![0u8; self.inode_size];
        io.read_at(dev, table * self.block as u64 + k * self.inode_size as u64, &mut ino)?;
        Ok(ino)
    }

    pub(super) fn size_of(ino: &[u8]) -> u64 {
        le32(ino, 0x04) as u64 | (le32(ino, 0x6C) as u64) << 32
    }

    /// The file's blocks, as runs.
    pub(super) fn runs(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, ino: &[u8]) -> Result<Vec<Run>, FsError> {
        let mut out = Vec::new();
        if le32(ino, 0x20) & FL_EXTENTS != 0 {
            self.extents(io, dev, &ino[0x28..0x28 + 60], &mut out, 0)?;
        } else {
            let blocks = Self::size_of(ino).div_ceil(self.block as u64);
            let mut next = 0u64;
            for k in 0..12 {
                if next >= blocks {
                    break;
                }
                push(&mut out, next, le32(ino, 0x28 + 4 * k) as u64);
                next += 1;
            }
            for (k, depth) in [(12usize, 1u32), (13, 2), (14, 3)] {
                if next >= blocks {
                    break;
                }
                self.mapped(io, dev, le32(ino, 0x28 + 4 * k) as u64, depth, &mut next, blocks, &mut out)?;
            }
        }
        out.sort_by_key(|r| r.0);
        Ok(out)
    }

    /// ext2/ext3: an indirect block (`depth` levels of lists above the data).
    #[allow(clippy::too_many_arguments)]
    fn mapped(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, at: u64, depth: u32, next: &mut u64, blocks: u64, out: &mut Vec<Run>) -> Result<(), FsError> {
        let per = (self.block / 4) as u64;
        let span = per.pow(depth);
        if at == 0 {
            // A hole the size of everything below this list.
            *next += span;
            return Ok(());
        }
        let list = self.read_volume(io, dev, at * self.block as u64, self.block)?;
        for k in 0..per as usize {
            if *next >= blocks {
                break;
            }
            let b = le32(&list, 4 * k) as u64;
            if depth == 1 {
                push(out, *next, b);
                *next += 1;
            } else {
                self.mapped(io, dev, b, depth - 1, next, blocks, out)?;
            }
        }
        Ok(())
    }

    /// ext4: a node of the extent tree (in the inode, or a block of its own).
    fn extents(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, node: &[u8], out: &mut Vec<Run>, level: u32) -> Result<(), FsError> {
        if le16(node, 0) != 0xF30A || level > 8 {
            return Err(FsError::Corrupt);
        }
        let (n, depth) = (le16(node, 2) as usize, le16(node, 6));
        for i in 0..n {
            let e = 12 + 12 * i;
            if e + 12 > node.len() {
                return Err(FsError::Corrupt);
            }
            if depth == 0 {
                let mut len = le16(node, e + 4) as u64;
                // Above 32768: allocated but not written yet (reads as zeros).
                let written = len <= 32768;
                if !written {
                    len -= 32768;
                }
                let phys = (le16(node, e + 6) as u64) << 32 | le32(node, e + 8) as u64;
                out.push((le32(node, e) as u64, len, written.then_some(phys)));
            } else {
                let leaf = (le16(node, e + 8) as u64) << 32 | le32(node, e + 4) as u64;
                let child = self.read_volume(io, dev, leaf * self.block as u64, self.block)?;
                self.extents(io, dev, &child, out, level + 1)?;
            }
        }
        Ok(())
    }

    /// Data kept inside the inode: its first 60 bytes, and the rest in its "system.data"
    /// extended attribute (also inside the inode).
    fn inline(&self, ino: &[u8]) -> Vec<u8> {
        let mut out = ino[0x28..0x28 + 60].to_vec();
        if self.inode_size > 128 {
            let start = 128 + le16(ino, 0x80) as usize;
            if le32(ino, start) == 0xEA02_0000 {
                let base = start + 4;
                let mut p = base;
                while p + 16 <= ino.len() && le32(ino, p) != 0 {
                    let (name_len, index) = (ino[p] as usize, ino[p + 1]);
                    let (off, size) = (le16(ino, p + 2) as usize, le32(ino, p + 8) as usize);
                    if index == 7 && ino.get(p + 16..p + 16 + name_len) == Some(b"data") {
                        if let Some(v) = ino.get(base + off..base + off + size) {
                            out.extend_from_slice(v);
                        }
                        break;
                    }
                    p += (16 + name_len + 3) & !3;
                }
            }
        }
        out
    }

    /// `len` bytes from `at` of a file (or folder).
    fn read_data(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, n: u32, ino: &[u8], at: u64, len: usize) -> Result<Vec<u8>, FsError> {
        if le32(ino, 0x20) & FL_INLINE != 0 {
            let data = self.inline(ino);
            let a = (at as usize).min(data.len());
            let mut out = data[a..(a + len).min(data.len())].to_vec();
            out.resize(len, 0);
            return Ok(out);
        }
        let runs = match &self.last {
            Some((m, r)) if *m == n => r.clone(),
            _ => {
                let r = self.runs(io, dev, ino)?;
                self.last = Some((n, r.clone()));
                r
            }
        };
        let mut out = vec![0u8; len];
        let bs = self.block as u64;
        let end = at + len as u64;
        for (first, count, phys) in runs {
            let (r0, r1) = (first * bs, (first + count) * bs);
            if r1 <= at || r0 >= end {
                continue;
            }
            let Some(phys) = phys else { continue };
            let (a, z) = (at.max(r0), end.min(r1));
            let piece = self.read_volume(io, dev, phys * bs + (a - r0), (z - a) as usize)?;
            out[(a - at) as usize..(z - at) as usize].copy_from_slice(&piece);
        }
        Ok(out)
    }

    pub fn list(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, dir: &DirEntry) -> Result<Vec<DirEntry>, FsError> {
        let n = Self::number(dir);
        let ino = self.inode(io, dev, n)?;
        if le16(&ino, 0) & 0xF000 != 0x4000 {
            return Err(FsError::Corrupt);
        }
        let size = Self::size_of(&ino).min(256 << 20);
        let inline = le32(&ino, 0x20) & FL_INLINE != 0;
        let data = if inline { self.inline(&ino) } else { self.read_data(io, dev, n, &ino, 0, size as usize)? };
        // Inline folders start with the parent's number; then names, as in a block.
        let (data, step) = if inline { (data.get(4..).unwrap_or(&[]).to_vec(), data.len().max(1)) } else { (data, self.block) };
        let mut names: Vec<(u32, String)> = Vec::new();
        for chunk in data.chunks(step) {
            let mut p = 0usize;
            while p + 8 <= chunk.len() {
                let (child, rec) = (le32(chunk, p), le16(chunk, p + 4) as usize);
                let name_len = if self.incompat & FILETYPE != 0 { chunk[p + 6] as usize } else { le16(chunk, p + 6) as usize };
                if rec < 8 || p + rec > chunk.len() {
                    break;
                }
                if child != 0 && name_len > 0 && p + 8 + name_len <= chunk.len() {
                    let name = String::from_utf8_lossy(&chunk[p + 8..p + 8 + name_len]).into_owned();
                    if !name.starts_with('.') && name != "lost+found" {
                        names.push((child, name));
                    }
                }
                p += rec;
            }
        }
        let mut out = Vec::new();
        for (child, name) in names {
            let Ok(ci) = self.inode(io, dev, child) else { continue };
            let kind = le16(&ci, 0) & 0xF000;
            if (kind != 0x4000 && kind != 0x8000) || le32(&ci, 0x20) & FL_ENCRYPT != 0 {
                continue;
            }
            let is_dir = kind == 0x4000;
            out.push(DirEntry {
                name,
                is_dir,
                size: if is_dir { 0 } else { Self::size_of(&ci) },
                first_cluster: child,
                contiguous: false,
                loc: vec![child as u64],
                mtime: unix_to_fat(le32(&ci, 0x10) as i64),
            });
        }
        Ok(out)
    }

    pub fn read_part(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, file: &DirEntry, offset: u64, len: usize) -> Result<Vec<u8>, FsError> {
        let n = Self::number(file);
        let ino = self.inode(io, dev, n)?;
        let size = Self::size_of(&ino);
        if offset >= size {
            return Ok(Vec::new());
        }
        let len = len.min((size - offset) as usize);
        self.read_data(io, dev, n, &ino, offset, len)
    }

    pub fn read_file(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, file: &DirEntry) -> Result<Vec<u8>, FsError> {
        self.read_part(io, dev, file, 0, file.size as usize)
    }
}

/// Add block `phys` at file block `at` (0: a hole), joining it to the run before when it
/// follows on.
fn push(out: &mut Vec<Run>, at: u64, phys: u64) {
    let phys = (phys != 0).then_some(phys);
    if let Some(last) = out.last_mut() {
        let follows = match (last.2, phys) {
            (Some(p), Some(q)) => p + last.1 == q,
            (None, None) => true,
            _ => false,
        };
        if follows && last.0 + last.1 == at {
            last.1 += 1;
            return;
        }
    }
    out.push((at, 1, phys));
}
