//! Writing to ext2/3/4, add-only: new files and folders are added to a Linux drive (Files'
//! "Copy to"); nothing that's there is changed or deleted, as with every drive Solon writes
//! to that isn't its own.
//!
//! Only on a volume that was put away properly (its journal empty, nothing to recover) and
//! uses nothing Solon doesn't keep right (quotas, bigalloc, snapshots...). While adding, the
//! volume is marked "not clean" and marked clean again at the end, so if the power goes in
//! between, Linux checks it before using it. Everything Linux checks is kept: the bitmaps and
//! the counts of free blocks and inodes, and with "metadata_csum" every checksum (inodes,
//! bitmaps, group descriptors, folder blocks, extent blocks, the superblock). Groups never
//! used yet ("uninit") get their bitmaps made as the kernel makes them.
//!
//! A file's blocks are taken in as few runs as there are, as extents (ext4: four in the inode,
//! or a leaf block of up to 340) or block maps (ext2/3). A name goes into the folder's first
//! block with room, or a new block at its end; in a big folder with an index (an "htree"),
//! into the block the index says, split in two by hash when it's full as Linux does (the
//! index gets a second level when its root fills). Where the name will go is worked out
//! before anything is taken, so a folder Solon can't add to is refused with nothing changed.
//! Owner and group are the folder's, so the files belong to whoever owns the drive's folders.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::ext4::Ext;
use super::{BlockDev, DirEntry, FsError, VolumeIo};

fn le16(b: &[u8], p: usize) -> u16 {
    b.get(p..p + 2).map_or(0, |s| u16::from_le_bytes([s[0], s[1]]))
}
fn le32(b: &[u8], p: usize) -> u32 {
    b.get(p..p + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}
fn put16(b: &mut [u8], p: usize, v: u16) {
    b[p..p + 2].copy_from_slice(&v.to_le_bytes());
}
fn put32(b: &mut [u8], p: usize, v: u32) {
    b[p..p + 4].copy_from_slice(&v.to_le_bytes());
}

// Features Solon keeps right when it writes (any other, and it only reads).
const INCOMPAT_OK: u32 = 0x2 | 0x10 | 0x40 | 0x80 | 0x200 | 0x400 | 0x2000 | 0x4000 | 0x8000 | 0x10000 | 0x20000;
const RO_COMPAT_OK: u32 = 0x1 | 0x2 | 0x4 | 0x8 | 0x10 | 0x20 | 0x40 | 0x400;
const METADATA_CSUM: u32 = 0x400;
const GDT_CSUM: u32 = 0x10;
const DIR_NLINK: u32 = 0x20;
const EXTENTS: u32 = 0x40;
const FILETYPE: u32 = 0x2;
const CSUM_SEED: u32 = 0x2000;
// Group flags.
const INODE_UNINIT: u16 = 0x1;
const BLOCK_UNINIT: u16 = 0x2;
// Inode flags.
const FL_INDEX: u32 = 0x1000;
const FL_EXTENTS: u32 = 0x8_0000;

/// CRC-32C (Castagnoli) as Linux's crc32c(): no inversion in or out.
fn crc32c(mut crc: u32, data: &[u8]) -> u32 {
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0x82F6_3B78 } else { crc >> 1 };
        }
    }
    crc
}

/// CRC-16 (as Linux's crc16(): reflected 0x8005), for "uninit_bg" group checksums.
fn crc16(mut crc: u16, data: &[u8]) -> u16 {
    for &b in data {
        crc ^= b as u16;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xA001 } else { crc >> 1 };
        }
    }
    crc
}

/// What's needed while adding: the superblock as it is now, and the checksum seed.
struct Sb {
    raw: Vec<u8>,
    seed: u32,
}

impl Sb {
    fn csum(&self) -> bool {
        le32(&self.raw, 100) & METADATA_CSUM != 0
    }
    fn free_blocks(&self) -> u64 {
        le32(&self.raw, 12) as u64 | (le32(&self.raw, 0x158) as u64) << 32
    }
    fn set_free_blocks(&mut self, v: u64) {
        put32(&mut self.raw, 12, v as u32);
        if le32(&self.raw, 96) & 0x80 != 0 {
            put32(&mut self.raw, 0x158, (v >> 32) as u32);
        }
    }
}

impl Ext {
    /// Whether Solon may add files here (None), or why not.
    pub fn write_refusal(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev) -> Option<&'static str> {
        let mut sb = vec![0u8; 1024];
        if io.read_at(dev, 1024, &mut sb).is_err() {
            return Some("can't be read");
        }
        let (state, incompat, ro) = (le16(&sb, 58), le32(&sb, 96), le32(&sb, 100));
        // (Not clean is fine while Solon itself is adding a file a piece at a time.)
        if incompat & 0x4 != 0 || state & 2 != 0 || state & 1 == 0 && self.staging == 0 {
            return Some("Linux didn't put it away properly (it needs checking on Linux first)");
        }
        if incompat & !INCOMPAT_OK != 0 || ro & !RO_COMPAT_OK != 0 {
            return Some("it uses something Solon can't keep right when writing (quotas or the like)");
        }
        if le32(&sb, 76) < 1 || self.block < dev.block_size() || self.block > 32768 {
            return Some("it's an old or unusual kind Solon only reads");
        }
        None
    }

    /// Free space for new files (what's free less the part kept back for Linux's own use).
    pub fn free_bytes(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev) -> Result<u64, FsError> {
        let sb = self.load_sb(io, dev)?;
        Ok(sb.free_blocks().saturating_sub(le32(&sb.raw, 8) as u64) * self.block as u64)
    }

    fn load_sb(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev) -> Result<Sb, FsError> {
        let mut raw = vec![0u8; 1024];
        io.read_at(dev, 1024, &mut raw)?;
        let seed = if le32(&raw, 96) & CSUM_SEED != 0 { le32(&raw, 0x270) } else { crc32c(!0, &raw[104..120]) };
        Ok(Sb { raw, seed })
    }

    fn save_sb(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, sb: &mut Sb) -> Result<(), FsError> {
        if sb.csum() {
            let c = crc32c(!0, &sb.raw[..0x3FC]);
            put32(&mut sb.raw, 0x3FC, c);
        }
        io.write_at(dev, 1024, &sb.raw)
    }

    /// Where group `g`'s descriptor is (bytes into the volume).
    fn desc_at(&self, g: u64) -> u64 {
        let per_block = (self.block / self.desc_size) as u64;
        let b = g / per_block;
        let at = if self.incompat & 0x10 == 0 || b < self.first_meta_bg {
            self.first_data_block + 1 + b
        } else {
            let first = b * per_block;
            self.first_data_block + first * self.blocks_per_group as u64 + self.has_super(first) as u64
        };
        at * self.block as u64 + (g % per_block) * self.desc_size as u64
    }

    fn read_desc(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, g: u64) -> Result<Vec<u8>, FsError> {
        let mut d = vec![0u8; self.desc_size];
        io.read_at(dev, self.desc_at(g), &mut d)?;
        Ok(d)
    }

    fn write_desc(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, sb: &Sb, g: u64, d: &mut [u8]) -> Result<(), FsError> {
        let ro = le32(&sb.raw, 100);
        let csum = if ro & METADATA_CSUM != 0 {
            let mut c = crc32c(sb.seed, &(g as u32).to_le_bytes());
            c = crc32c(c, &d[..30]);
            c = crc32c(c, &[0, 0]);
            if d.len() > 32 {
                c = crc32c(c, &d[32..]);
            }
            Some(c as u16)
        } else if ro & GDT_CSUM != 0 {
            let mut c = crc16(!0, &sb.raw[104..120]);
            c = crc16(c, &(g as u32).to_le_bytes());
            c = crc16(c, &d[..30]);
            if d.len() > 32 {
                c = crc16(c, &d[32..]);
            }
            Some(c)
        } else {
            None
        };
        if let Some(c) = csum {
            put16(d, 30, c);
        }
        io.write_at(dev, self.desc_at(g), d)
    }

    fn d64(&self, d: &[u8], lo: usize, hi: usize) -> u64 {
        le32(d, lo) as u64 | if self.desc_size >= 64 { (le32(d, hi) as u64) << 32 } else { 0 }
    }
    fn d16(&self, d: &[u8], lo: usize, hi: usize) -> u32 {
        le16(d, lo) as u32 | if self.desc_size >= 64 { (le16(d, hi) as u32) << 16 } else { 0 }
    }
    fn set_d16(&self, d: &mut [u8], lo: usize, hi: usize, v: u32) {
        put16(d, lo, v as u16);
        if self.desc_size >= 64 {
            put16(d, hi, (v >> 16) as u16);
        }
    }

    /// A bitmap's checksum (metadata_csum), into the descriptor.
    fn bitmap_csum(&self, sb: &Sb, d: &mut [u8], bits: &[u8], inode: bool) {
        if !sb.csum() {
            return;
        }
        let c = crc32c(sb.seed, bits);
        let (lo, hi) = if inode { (26, 58) } else { (24, 56) };
        put16(d, lo, c as u16);
        if self.desc_size >= 64 {
            put16(d, hi, (c >> 16) as u16);
        }
    }

    fn blocks_in_group(&self, g: u64, total: u64) -> u64 {
        let start = self.first_data_block + g * self.blocks_per_group as u64;
        (total - start).min(self.blocks_per_group as u64)
    }

    /// A never-used group's block bitmap, as the kernel makes it: the superblock and
    /// descriptor copies (and reserved descriptor blocks), the group's own bitmaps and inode
    /// table where they're inside it, and the bits past the volume's end.
    fn new_block_bitmap(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, sb: &Sb, g: u64, d: &[u8]) -> Result<Vec<u8>, FsError> {
        let total = le32(&sb.raw, 4) as u64 | if self.incompat & 0x80 != 0 { (le32(&sb.raw, 0x150) as u64) << 32 } else { 0 };
        let mut bm = vec![0u8; self.block];
        let n = self.blocks_in_group(g, total);
        for b in n..(self.block as u64 * 8) {
            bm[(b / 8) as usize] |= 1 << (b % 8);
        }
        let per_block = (self.block / self.desc_size) as u64;
        // (With meta_bg, the descriptor blocks kept the old way number first_meta_bg.)
        let gdt_blocks = if self.incompat & 0x10 != 0 { self.first_meta_bg } else { self.groups.div_ceil(per_block) };
        let base = if self.incompat & 0x10 == 0 || g / per_block < self.first_meta_bg {
            if self.has_super(g) {
                1 + gdt_blocks + le16(&sb.raw, 0xCE) as u64
            } else {
                0
            }
        } else {
            let k = g % per_block;
            self.has_super(g) as u64 + (k == 0 || k == 1 || k == per_block - 1) as u64
        };
        for b in 0..base.min(n) {
            bm[(b / 8) as usize] |= 1 << (b % 8);
        }
        let start = self.first_data_block + g * self.blocks_per_group as u64;
        let itable_blocks = (self.inodes_per_group as u64 * self.inode_size as u64).div_ceil(self.block as u64);
        let own = [(self.d64(d, 0, 32), 1u64), (self.d64(d, 4, 36), 1), (self.d64(d, 8, 40), itable_blocks)];
        for (at, len) in own {
            for b in at..at + len {
                if b >= start && b < start + n {
                    let k = b - start;
                    bm[(k / 8) as usize] |= 1 << (k % 8);
                }
            }
        }
        let _ = io;
        let _ = dev;
        Ok(bm)
    }

    /// Take a free inode (in the parent folder's group if it has one).
    fn alloc_inode(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, sb: &mut Sb, near: u64, dir: bool) -> Result<u32, FsError> {
        let ipg = self.inodes_per_group as u64;
        let lazy = le32(&sb.raw, 100) & (GDT_CSUM | METADATA_CSUM) != 0;
        for k in 0..self.groups {
            let g = (near + k) % self.groups;
            let mut d = self.read_desc(io, dev, g)?;
            if self.d16(&d, 14, 46) == 0 {
                continue;
            }
            let flags = le16(&d, 18);
            let at = self.d64(&d, 4, 36) * self.block as u64;
            let mut bm = vec![0u8; self.block];
            if lazy && flags & INODE_UNINIT != 0 {
                for i in ipg..(self.block as u64 * 8) {
                    bm[(i / 8) as usize] |= 1 << (i % 8);
                }
            } else {
                io.read_at(dev, at, &mut bm)?;
            }
            let Some(i) = (0..ipg).find(|&i| bm[(i / 8) as usize] >> (i % 8) & 1 == 0) else { continue };
            let ino = g * ipg + i + 1;
            if ino < le32(&sb.raw, 84).max(11) as u64 {
                continue;
            }
            bm[(i / 8) as usize] |= 1 << (i % 8);
            io.write_at(dev, at, &bm)?;
            self.bitmap_csum(sb, &mut d, &bm[..(ipg / 8) as usize], true);
            let free = self.d16(&d, 14, 46) - 1;
            self.set_d16(&mut d, 14, 46, free);
            if dir {
                let dirs = self.d16(&d, 16, 48) + 1;
                self.set_d16(&mut d, 16, 48, dirs);
            }
            if lazy {
                let unused = if flags & INODE_UNINIT != 0 { ipg as u32 } else { self.d16(&d, 28, 50) };
                self.set_d16(&mut d, 28, 50, unused.min((ipg - i - 1) as u32));
                put16(&mut d, 18, flags & !INODE_UNINIT);
            }
            self.write_desc(io, dev, sb, g, &mut d)?;
            let free = le32(&sb.raw, 16) - 1;
            put32(&mut sb.raw, 16, free);
            return Ok(ino as u32);
        }
        Err(FsError::Full)
    }

    /// Take `n` free blocks, in as few runs as there are, starting from group `near`.
    fn alloc_blocks(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, sb: &mut Sb, near: u64, n: u64) -> Result<Vec<(u64, u64)>, FsError> {
        self.alloc_near(io, dev, sb, near, 0, n)
    }

    /// Take `n` free blocks starting from block `goal` (the first free ones at or after it in
    /// its group, then other groups').
    fn alloc_from(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, sb: &mut Sb, goal: u64, n: u64) -> Result<Vec<(u64, u64)>, FsError> {
        let rel = goal.saturating_sub(self.first_data_block);
        let g = (rel / self.blocks_per_group as u64).min(self.groups - 1);
        self.alloc_near(io, dev, sb, g, rel % self.blocks_per_group as u64, n)
    }

    fn alloc_near(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, sb: &mut Sb, near: u64, skip: u64, n: u64) -> Result<Vec<(u64, u64)>, FsError> {
        let reserved = le32(&sb.raw, 8) as u64;
        if sb.free_blocks() < n + reserved {
            return Err(FsError::Full);
        }
        let lazy = le32(&sb.raw, 100) & (GDT_CSUM | METADATA_CSUM) != 0;
        let total = le32(&sb.raw, 4) as u64 | if self.incompat & 0x80 != 0 { (le32(&sb.raw, 0x150) as u64) << 32 } else { 0 };
        let mut runs: Vec<(u64, u64)> = Vec::new();
        let mut left = n;
        for k in 0..self.groups + (skip > 0) as u64 {
            if left == 0 {
                break;
            }
            let g = (near + k) % self.groups;
            let mut d = self.read_desc(io, dev, g)?;
            let free = self.d16(&d, 12, 44) as u64;
            if free == 0 {
                continue;
            }
            let flags = le16(&d, 18);
            let at = self.d64(&d, 0, 32) * self.block as u64;
            let mut bm = if lazy && flags & BLOCK_UNINIT != 0 {
                self.new_block_bitmap(io, dev, sb, g, &d)?
            } else {
                let mut b = vec![0u8; self.block];
                io.read_at(dev, at, &mut b)?;
                b
            };
            let start = self.first_data_block + g * self.blocks_per_group as u64;
            let count = self.blocks_in_group(g, total);
            let mut taken = 0u64;
            let mut b = if k == 0 { skip } else { 0 };
            while b < count && left > 0 {
                if bm[(b / 8) as usize] >> (b % 8) & 1 != 0 {
                    b += 1;
                    continue;
                }
                let first = b;
                while b < count && left > 0 && bm[(b / 8) as usize] >> (b % 8) & 1 == 0 {
                    bm[(b / 8) as usize] |= 1 << (b % 8);
                    b += 1;
                    left -= 1;
                    taken += 1;
                }
                match runs.last_mut() {
                    Some(r) if r.0 + r.1 == start + first => r.1 += b - first,
                    _ => runs.push((start + first, b - first)),
                }
            }
            if taken == 0 {
                continue;
            }
            io.write_at(dev, at, &bm)?;
            self.bitmap_csum(sb, &mut d, &bm[..(self.blocks_per_group / 8) as usize], false);
            self.set_d16(&mut d, 12, 44, (free - taken) as u32);
            if lazy {
                put16(&mut d, 18, flags & !BLOCK_UNINIT);
            }
            self.write_desc(io, dev, sb, g, &mut d)?;
            let f = sb.free_blocks() - taken;
            sb.set_free_blocks(f);
        }
        if left > 0 {
            return Err(FsError::Full);
        }
        Ok(runs)
    }

    /// An inode's checksum seed (its number and generation, after the volume's).
    fn inode_seed(&self, sb: &Sb, ino: u32, gen: u32) -> u32 {
        crc32c(crc32c(sb.seed, &ino.to_le_bytes()), &gen.to_le_bytes())
    }

    fn write_inode(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, sb: &Sb, ino: u32, raw: &mut [u8]) -> Result<(), FsError> {
        if sb.csum() {
            let seed = self.inode_seed(sb, ino, le32(raw, 100));
            let mut c = crc32c(seed, &raw[..124]);
            c = crc32c(c, &[0, 0]);
            c = crc32c(c, &raw[126..128]);
            let big = raw.len() > 128;
            let fits_hi = big && le16(raw, 128) >= 4;
            if big {
                c = crc32c(c, &raw[128..130]);
                if fits_hi {
                    c = crc32c(c, &[0, 0]);
                    c = crc32c(c, &raw[132..]);
                } else {
                    c = crc32c(c, &raw[130..]);
                }
            }
            put16(raw, 124, c as u16);
            if fits_hi {
                put16(raw, 130, (c >> 16) as u16);
            }
        }
        let (g, k) = (((ino - 1) / self.inodes_per_group) as u64, ((ino - 1) % self.inodes_per_group) as u64);
        let table = self.inode_table(io, dev, g)?;
        io.write_at(dev, table * self.block as u64 + k * self.inode_size as u64, raw)
    }

    /// A folder block's checksum tail (metadata_csum: the last 12 bytes).
    fn dir_tail(&self, sb: &Sb, dir_ino: u32, dir_gen: u32, blk: &mut [u8]) {
        if !sb.csum() {
            return;
        }
        let n = blk.len();
        let c = crc32c(self.inode_seed(sb, dir_ino, dir_gen), &blk[..n - 12]);
        put32(blk, n - 4, c);
    }

    /// An empty block's worth of folder (one entry), with the checksum tail if needed.
    fn tail_room(&self, sb: &Sb) -> usize {
        if sb.csum() {
            12
        } else {
            0
        }
    }

    /// Add a file (`data`) or, with None, a folder called `name` to folder `dir`.
    pub fn create(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, dir: &DirEntry, name: &str, data: Option<&[u8]>, now: u32) -> Result<DirEntry, FsError> {
        let is_dir = data.is_none();
        let size = data.map_or(self.block as u64, |d| d.len() as u64);
        let (parent, mut pino, mut sb, slot) = self.check_new(io, dev, dir, name, size)?;
        let state = self.mark_busy(io, dev, &mut sb, now)?;
        let result = self.add(io, dev, &mut sb, parent, &mut pino, name, data, size, is_dir, now, slot, None);
        self.mark_done(io, dev, &mut sb, state)?;
        let ino = result?;
        Ok(self.entry(name, is_dir, if is_dir { 0 } else { size }, ino, now))
    }

    fn entry(&self, name: &str, is_dir: bool, size: u64, ino: u32, now: u32) -> DirEntry {
        DirEntry { name: String::from(name), is_dir, size, first_cluster: ino, contiguous: false, loc: vec![ino as u64], mtime: super::ext4::unix_to_fat(now as i64) }
    }

    /// Everything about a new name checked before anything is taken: the folder can be added
    /// to, the name is new, where it will go, and that the blocks it needs are free (data,
    /// blocks of pointers, and up to three for the folder).
    fn check_new(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, dir: &DirEntry, name: &str, size: u64) -> Result<(u32, Vec<u8>, Sb, Slot), FsError> {
        if let Some(why) = self.write_refusal(io, dev) {
            kprintln!("ext4: not writing: {}", why);
            return Err(FsError::ReadOnly);
        }
        if name.is_empty() || name.len() > 255 || name.contains('/') || name.contains('\0') {
            return Err(FsError::Corrupt);
        }
        let parent = Self::number(dir);
        let pino = self.inode(io, dev, parent)?;
        let pflags = le32(&pino, 32);
        if le16(&pino, 0) & 0xF000 != 0x4000 || pflags & (0x1000_0000 | 0x800 | 0x4000_0000) != 0 {
            kprintln!("ext4: Solon can't add to this folder (inline, encrypted or case-folded)");
            return Err(FsError::ReadOnly);
        }
        if self.list(io, dev, dir)?.iter().any(|e| e.name == name) || name.starts_with('.') && self.raw_names(io, dev, parent)?.iter().any(|n| n == name) {
            return Err(FsError::Exists);
        }
        let sb = self.load_sb(io, dev)?;
        if size >= 1 << 31 && le32(&sb.raw, 100) & 0x2 == 0 {
            return Err(FsError::TooBig);
        }
        let slot = self.plan_link(io, dev, &sb, &pino, name)?;
        let n = size.div_ceil(self.block as u64).max(1);
        let per = (self.block / 4) as u64;
        let maps = if self.incompat & EXTENTS != 0 { 1 } else { n.div_ceil(per) + n.div_ceil(per * per) + 1 };
        if sb.free_blocks() < n + maps + 3 + le32(&sb.raw, 8) as u64 {
            return Err(FsError::Full);
        }
        Ok((parent, pino, sb, slot))
    }

    /// Marked "not clean" while adding (the state before, for `mark_done`).
    fn mark_busy(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, sb: &mut Sb, now: u32) -> Result<u16, FsError> {
        let state = le16(&sb.raw, 58);
        put16(&mut sb.raw, 58, state & !1);
        put32(&mut sb.raw, 48, now);
        self.save_sb(io, dev, sb)?;
        Ok(state)
    }

    /// Marked clean again, unless a file is still being added a piece at a time.
    fn mark_done(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, sb: &mut Sb, state: u16) -> Result<(), FsError> {
        if self.staging == 0 {
            put16(&mut sb.raw, 58, state | 1);
        }
        self.save_sb(io, dev, sb)?;
        dev.flush()?;
        self.last = None;
        Ok(())
    }

    /// Start adding a file of `len` bytes a piece at a time (Backup's big files): its blocks
    /// are taken now, its name goes into the folder at `finish`.
    pub fn begin(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, dir: &DirEntry, name: &str, len: u64, now: u32) -> Result<Pending, FsError> {
        let (parent, _, mut sb, _) = self.check_new(io, dev, dir, name, len)?;
        self.mark_busy(io, dev, &mut sb, now)?;
        let n = len.div_ceil(self.block as u64).max(1);
        let group = ((parent - 1) / self.inodes_per_group) as u64;
        let r = self.alloc_blocks(io, dev, &mut sb, group, n);
        if r.is_ok() {
            self.staging += 1;
        }
        let state = le16(&sb.raw, 58);
        self.mark_done(io, dev, &mut sb, state)?;
        Ok(Pending { dir: dir.clone(), name: String::from(name), len, runs: r? })
    }

    /// Write `data` at `offset` (whole blocks) of a file started with `begin`.
    pub fn write_part(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, p: &Pending, offset: u64, data: &[u8]) -> Result<(), FsError> {
        let bs = self.block as u64;
        if offset % bs != 0 || offset + data.len() as u64 > p.runs.iter().map(|r| r.1).sum::<u64>() * bs {
            return Err(FsError::Io);
        }
        let mut buf = data.to_vec();
        buf.resize((data.len() as u64).div_ceil(bs) as usize * bs as usize, 0);
        let mut at = 0u64; // the file's block where each run starts
        let first = offset / bs;
        let last = first + buf.len() as u64 / bs;
        for &(start, count) in &p.runs {
            let (a, z) = (first.max(at), last.min(at + count));
            if a < z {
                let piece = &buf[((a - first) * bs) as usize..((z - first) * bs) as usize];
                io.write_sectors(dev, (start + (a - at)) * bs / io.sector as u64, piece)?;
            }
            at += count;
        }
        Ok(())
    }

    /// Put a file started with `begin` into its folder.
    pub fn finish(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, p: Pending, now: u32) -> Result<DirEntry, FsError> {
        dev.flush()?;
        let checked = self.check_new(io, dev, &p.dir, &p.name, 0);
        let (parent, mut pino, mut sb, slot) = match checked {
            Ok(c) => c,
            Err(e) => {
                self.abort(io, dev, p)?;
                return Err(e);
            }
        };
        let state = self.mark_busy(io, dev, &mut sb, now)?;
        self.staging = self.staging.saturating_sub(1);
        let result = self.add(io, dev, &mut sb, parent, &mut pino, &p.name, None, p.len, false, now, slot, Some(p.runs.clone()));
        if result.is_err() {
            self.free_runs(io, dev, &mut sb, &p.runs)?;
        }
        self.mark_done(io, dev, &mut sb, state | 1)?;
        let ino = result?;
        Ok(self.entry(&p.name, false, p.len, ino, now))
    }

    /// Give back the blocks of a file started with `begin` that won't be finished.
    pub fn abort(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, p: Pending) -> Result<(), FsError> {
        let mut sb = self.load_sb(io, dev)?;
        self.staging = self.staging.saturating_sub(1);
        self.free_runs(io, dev, &mut sb, &p.runs)?;
        let state = le16(&sb.raw, 58);
        self.mark_done(io, dev, &mut sb, state | 1)
    }

    /// Blocks marked free again (in their groups' bitmaps and counts).
    fn free_runs(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, sb: &mut Sb, runs: &[(u64, u64)]) -> Result<(), FsError> {
        let bpg = self.blocks_per_group as u64;
        for &(start, len) in runs {
            let mut b = start;
            while b < start + len {
                let g = (b - self.first_data_block) / bpg;
                let g0 = self.first_data_block + g * bpg;
                let end = (start + len).min(g0 + bpg);
                let mut d = self.read_desc(io, dev, g)?;
                let at = self.d64(&d, 0, 32) * self.block as u64;
                let mut bm = vec![0u8; self.block];
                io.read_at(dev, at, &mut bm)?;
                for k in b - g0..end - g0 {
                    bm[(k / 8) as usize] &= !(1 << (k % 8));
                }
                io.write_at(dev, at, &bm)?;
                self.bitmap_csum(sb, &mut d, &bm[..(self.blocks_per_group / 8) as usize], false);
                let free = self.d16(&d, 12, 44) as u64 + (end - b);
                self.set_d16(&mut d, 12, 44, free as u32);
                self.write_desc(io, dev, sb, g, &mut d)?;
                let f = sb.free_blocks() + (end - b);
                sb.set_free_blocks(f);
                b = end;
            }
        }
        Ok(())
    }

    /// Every name in a folder, hidden ones too.
    fn raw_names(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, dir: u32) -> Result<Vec<String>, FsError> {
        let ino = self.inode(io, dev, dir)?;
        let data = self.read_dir_data(io, dev, dir, &ino)?;
        let mut out = Vec::new();
        for chunk in data.chunks(self.block) {
            let mut p = 0;
            while p + 8 <= chunk.len() {
                let rec = le16(chunk, p + 4) as usize;
                let n = chunk[p + 6] as usize;
                if rec < 8 {
                    break;
                }
                if le32(chunk, p) != 0 && p + 8 + n <= chunk.len() {
                    out.push(String::from_utf8_lossy(&chunk[p + 8..p + 8 + n]).into_owned());
                }
                p += rec;
            }
        }
        Ok(out)
    }

    fn read_dir_data(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, _n: u32, ino: &[u8]) -> Result<Vec<u8>, FsError> {
        let runs = self.runs(io, dev, ino)?;
        let size = Self::size_of(ino) as usize;
        let mut out = vec![0u8; size];
        for (first, count, phys) in runs {
            let Some(phys) = phys else { continue };
            for k in 0..count {
                let at = ((first + k) as usize) * self.block;
                if at >= size {
                    break;
                }
                let blk = self.read_volume(io, dev, (phys + k) * self.block as u64, self.block)?;
                let n = self.block.min(size - at);
                out[at..at + n].copy_from_slice(&blk[..n]);
            }
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn add(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, sb: &mut Sb, parent: u32, pino: &mut Vec<u8>, name: &str, data: Option<&[u8]>, size: u64, is_dir: bool, now: u32, slot: Slot, pre: Option<Vec<(u64, u64)>>) -> Result<u32, FsError> {
        let near = ((parent - 1) / self.inodes_per_group) as u64;
        let ext = self.incompat & EXTENTS != 0;
        let n = size.div_ceil(self.block as u64).max(1);
        // The data's blocks (already taken and written for a file added a piece at a time).
        let written = pre.is_some();
        let mut runs = match pre {
            Some(r) => r,
            None => self.alloc_blocks(io, dev, sb, near, n)?,
        };
        // Extents: up to 32768 blocks each; four fit in the inode, more need a leaf block.
        let mut extents: Vec<(u64, u64, u64)> = Vec::new();
        let mut logical = 0u64;
        for &(at, len) in &runs {
            let mut off = 0;
            while off < len {
                let l = (len - off).min(32768);
                extents.push((logical, at + off, l));
                logical += l;
                off += l;
            }
        }
        let leaf_max = ((self.block - 12) / 12 - if sb.csum() { 1 } else { 0 }) as u64;
        if ext && extents.len() as u64 > leaf_max {
            if !written {
                self.free_runs(io, dev, sb, &runs)?;
            }
            kprintln!("ext4: the free space is in too many pieces for one file");
            return Err(FsError::Full);
        }
        let ino = match self.alloc_inode(io, dev, sb, near, is_dir) {
            Ok(i) => i,
            Err(e) => {
                if !written {
                    self.free_runs(io, dev, sb, &runs)?;
                }
                return Err(e);
            }
        };
        // ext2/3: block maps need blocks of pointers.
        let mut map_blocks: Vec<u64> = Vec::new();
        let mut leaf = None;
        if ext && extents.len() > 4 {
            let r = self.alloc_blocks(io, dev, sb, near, 1)?;
            leaf = Some(r[0].0);
        } else if !ext && n > 12 {
            let per = (self.block / 4) as u64;
            let mut need = 0u64;
            let rest = n - 12;
            need += 1; // single
            if rest > per {
                let r2 = (rest - per).min(per * per);
                need += 1 + r2.div_ceil(per);
                if rest - per > per * per {
                    let r3 = rest - per - per * per;
                    need += 1 + r3.div_ceil(per * per) + r3.div_ceil(per);
                }
            }
            for (at, len) in self.alloc_blocks(io, dev, sb, near, need)? {
                map_blocks.extend(at..at + len);
            }
        }
        // The data.
        let blocks: Vec<u64> = runs.iter().flat_map(|&(at, len)| at..at + len).collect();
        let gen = (now ^ ino.rotate_left(13)).wrapping_mul(0x9E37_79B9) | 1;
        if let Some(bytes) = data {
            // A megabyte at a time (the last block padded with zeros).
            let chunk = (1usize << 20).max(self.block) as u64 / self.block as u64;
            let mut off = 0u64;
            for &(at, len) in &runs {
                let mut k = 0;
                while k < len {
                    let n = chunk.min(len - k);
                    let mut buf = vec![0u8; (n * self.block as u64) as usize];
                    let have = (bytes.len() as u64).saturating_sub(off).min(buf.len() as u64) as usize;
                    buf[..have].copy_from_slice(&bytes[off as usize..off as usize + have]);
                    io.write_sectors(dev, (at + k) * self.block as u64 / io.sector as u64, &buf)?;
                    off += buf.len() as u64;
                    k += n;
                }
            }
        } else if is_dir {
            // A folder's first block: "." and "..".
            let mut blk = vec![0u8; self.block];
            put32(&mut blk, 0, ino);
            put16(&mut blk, 4, 12);
            blk[6] = 1;
            blk[7] = if self.incompat & FILETYPE != 0 { 2 } else { 0 };
            blk[8] = b'.';
            put32(&mut blk, 12, parent);
            put16(&mut blk, 16, (self.block - 12 - self.tail_room(sb)) as u16);
            blk[18] = 2;
            blk[19] = if self.incompat & FILETYPE != 0 { 2 } else { 0 };
            blk[20] = b'.';
            blk[21] = b'.';
            if sb.csum() {
                let t = self.block - 12;
                put16(&mut blk, t + 4, 12);
                blk[t + 7] = 0xDE;
            }
            self.dir_tail(sb, ino, gen, &mut blk);
            io.write_sectors(dev, blocks[0] * self.block as u64 / io.sector as u64, &blk)?;
        }
        // The inode.
        let mut raw = vec![0u8; self.inode_size];
        let mode: u16 = if is_dir { 0x41ED } else { 0x81A4 };
        put16(&mut raw, 0, mode);
        put16(&mut raw, 2, le16(pino, 2));
        put32(&mut raw, 4, size as u32);
        put32(&mut raw, 8, now);
        put32(&mut raw, 12, now);
        put32(&mut raw, 16, now);
        put16(&mut raw, 24, le16(pino, 24));
        put16(&mut raw, 26, if is_dir { 2 } else { 1 });
        let used = n + leaf.is_some() as u64 + map_blocks.len() as u64;
        let sectors = used * (self.block as u64 / 512);
        put32(&mut raw, 28, sectors as u32);
        put16(&mut raw, 116, (sectors >> 32) as u16);
        put32(&mut raw, 100, gen);
        put32(&mut raw, 108, (size >> 32) as u32);
        put16(&mut raw, 120, le16(pino, 120));
        put16(&mut raw, 122, le16(pino, 122));
        if self.inode_size > 128 {
            let extra = (le16(&sb.raw, 0x15E).max(32) as usize).min(self.inode_size - 128) as u16;
            put16(&mut raw, 128, extra);
            if extra >= 24 {
                put32(&mut raw, 144, now);
            }
        }
        if ext {
            put32(&mut raw, 32, FL_EXTENTS);
            let ib = &mut raw[40..100];
            put16(ib, 0, 0xF30A);
            put16(ib, 4, 4);
            match leaf {
                None => {
                    put16(ib, 2, extents.len() as u16);
                    for (k, &(l, p, len)) in extents.iter().enumerate() {
                        let e = 12 + 12 * k;
                        put32(ib, e, l as u32);
                        put16(ib, e + 4, len as u16);
                        put16(ib, e + 6, (p >> 32) as u16);
                        put32(ib, e + 8, p as u32);
                    }
                }
                Some(lb) => {
                    put16(ib, 2, 1);
                    put16(ib, 6, 1);
                    put32(ib, 12, 0);
                    put32(ib, 16, lb as u32);
                    put16(ib, 20, (lb >> 32) as u16);
                    let mut blk = vec![0u8; self.block];
                    put16(&mut blk, 0, 0xF30A);
                    put16(&mut blk, 2, extents.len() as u16);
                    put16(&mut blk, 4, leaf_max as u16);
                    for (k, &(l, p, len)) in extents.iter().enumerate() {
                        let e = 12 + 12 * k;
                        put32(&mut blk, e, l as u32);
                        put16(&mut blk, e + 4, len as u16);
                        put16(&mut blk, e + 6, (p >> 32) as u16);
                        put32(&mut blk, e + 8, p as u32);
                    }
                    if sb.csum() {
                        let t = 12 + 12 * leaf_max as usize;
                        let c = crc32c(self.inode_seed(sb, ino, gen), &blk[..t]);
                        put32(&mut blk, t, c);
                    }
                    io.write_sectors(dev, lb * self.block as u64 / io.sector as u64, &blk)?;
                }
            }
        } else {
            self.write_block_map(io, dev, &mut raw, &blocks, &map_blocks)?;
        }
        self.write_inode(io, dev, sb, ino, &mut raw)?;
        runs.clear();
        // The name in the parent folder.
        self.link(io, dev, sb, parent, pino, ino, name, is_dir, slot)?;
        // The parent: changed now, and a link more for a new folder (".." points to it).
        put32(pino, 12, now);
        put32(pino, 16, now);
        if is_dir {
            let links = le16(pino, 26);
            if links < 64999 {
                put16(pino, 26, links + 1);
            } else if le32(&sb.raw, 100) & DIR_NLINK != 0 {
                put16(pino, 26, 1);
            }
        }
        self.write_inode(io, dev, sb, parent, pino)?;
        kprintln!("ext4: added \"{}\" (inode {}, {} bytes in {} run(s))", name, ino, size, extents.len().max(1));
        Ok(ino)
    }

    /// ext2/3: the inode's block pointers, and the blocks of pointers (`spare`).
    fn write_block_map(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, raw: &mut [u8], blocks: &[u64], spare: &[u64]) -> Result<(), FsError> {
        let per = self.block / 4;
        let mut spare = spare.iter().copied();
        for (k, &b) in blocks.iter().take(12).enumerate() {
            put32(raw, 40 + 4 * k, b as u32);
        }
        let mut rest = &blocks[blocks.len().min(12)..];
        // Single, double and triple indirect, as far as needed.
        for (slot, depth) in [(12usize, 1u32), (13, 2), (14, 3)] {
            if rest.is_empty() {
                break;
            }
            let span = per.pow(depth);
            let take = rest.len().min(span);
            let top = self.fill_map(io, dev, &rest[..take], depth, &mut spare)?;
            put32(raw, 40 + 4 * slot, top as u32);
            rest = &rest[take..];
        }
        Ok(())
    }

    fn fill_map(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, blocks: &[u64], depth: u32, spare: &mut dyn Iterator<Item = u64>) -> Result<u64, FsError> {
        let per = self.block / 4;
        let me = spare.next().ok_or(FsError::Full)?;
        let mut blk = vec![0u8; self.block];
        if depth == 1 {
            for (k, &b) in blocks.iter().enumerate() {
                put32(&mut blk, 4 * k, b as u32);
            }
        } else {
            let span = per.pow(depth - 1);
            for (k, chunk) in blocks.chunks(span).enumerate() {
                let child = self.fill_map(io, dev, chunk, depth - 1, spare)?;
                put32(&mut blk, 4 * k, child as u32);
            }
        }
        io.write_sectors(dev, me * self.block as u64 / io.sector as u64, &blk)?;
        Ok(me)
    }

    /// Where a new name will go in folder `pino`, worked out before anything is taken, so
    /// that a folder Solon can't add to is refused with nothing changed.
    fn plan_link(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, sb: &Sb, pino: &[u8], name: &str) -> Result<Slot, FsError> {
        let need = (8 + name.len() + 3) & !3;
        let runs = self.runs(io, dev, pino)?;
        let nblocks = Self::size_of(pino) / self.block as u64;
        let phys_of = |lb: u64| runs.iter().find(|r| lb >= r.0 && lb < r.0 + r.1).and_then(|r| r.2.map(|p| p + (lb - r.0)));
        let end = self.block - self.tail_room(sb);
        if le32(pino, 32) & FL_INDEX != 0 {
            let path = self.dx_leaf(io, dev, sb, &phys_of, name)?;
            let pb = phys_of(path.leaf).ok_or(FsError::Corrupt)?;
            let mut blk = self.read_volume(io, dev, pb * self.block as u64, self.block)?;
            if put_name(&mut blk, end, need, 1, name.as_bytes(), 0) {
                return Ok(Slot::Leaf(path, false));
            }
            // A full index block: a level added under the root, or (one level down) split
            // in two with the root taking the new one. Folders deeper than that need
            // Linux's "large folder" feature, which Solon leaves alone.
            if path.count >= path.limit && path.levels > 0 && path.root_count >= path.root_limit {
                kprintln!("ext4: the folder's index is full; Solon doesn't add a third level");
                return Err(FsError::Full);
            }
            if !self.can_grow(io, dev, pino, nblocks)? {
                return Err(FsError::Full);
            }
            return Ok(Slot::Leaf(path, true));
        }
        for lb in 0..nblocks {
            let Some(pb) = phys_of(lb) else { continue };
            let mut blk = self.read_volume(io, dev, pb * self.block as u64, self.block)?;
            if put_name(&mut blk, end, need, 1, name.as_bytes(), 0) {
                return Ok(Slot::Block(lb));
            }
        }
        if !self.can_grow(io, dev, pino, nblocks)? {
            return Err(FsError::Full);
        }
        Ok(Slot::Append)
    }

    /// Whether a folder can be given block `lb` at its end (see map_new_block).
    fn can_grow(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, pino: &[u8], lb: u64) -> Result<bool, FsError> {
        let ok = if le32(pino, 32) & FL_EXTENTS != 0 {
            let ib = &pino[40..100];
            match le16(ib, 6) {
                0 => true,
                1 if le16(ib, 2) >= 4 => {
                    let lbk = (le16(ib, 56) as u64) << 32 | le32(ib, 52) as u64;
                    let blk = self.read_volume(io, dev, lbk * self.block as u64, self.block)?;
                    le16(&blk, 2) + 2 <= le16(&blk, 4)
                }
                1 => le16(ib, 2) >= 1,
                _ => false,
            }
        } else {
            lb + 1 < 12 + (self.block / 4) as u64
        };
        if !ok {
            kprintln!("ext4: the folder can't be made bigger by Solon (its block map is full)");
        }
        Ok(ok)
    }

    /// Put a name in a folder where plan_link said: a block with room, the index's block
    /// (split in two by hash when full), or a new block at the end.
    #[allow(clippy::too_many_arguments)]
    fn link(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, sb: &mut Sb, parent: u32, pino: &mut Vec<u8>, ino: u32, name: &str, is_dir: bool, slot: Slot) -> Result<(), FsError> {
        let need = (8 + name.len() + 3) & !3;
        let typ = if self.incompat & FILETYPE != 0 { if is_dir { 2 } else { 1 } } else { 0 };
        let pgen = le32(pino, 100);
        let runs = self.runs(io, dev, pino)?;
        let nblocks = Self::size_of(pino) / self.block as u64;
        let phys_of = |lb: u64| runs.iter().find(|r| lb >= r.0 && lb < r.0 + r.1).and_then(|r| r.2.map(|p| p + (lb - r.0)));
        let tail = self.tail_room(sb);
        let end = self.block - tail;
        let bs = self.block as u64;
        let sector = io.sector as u64;
        match slot {
            Slot::Block(lb) | Slot::Leaf(DxPath { leaf: lb, .. }, false) => {
                let pb = phys_of(lb).ok_or(FsError::Corrupt)?;
                let mut blk = self.read_volume(io, dev, pb * bs, self.block)?;
                if !put_name(&mut blk, end, need, ino, name.as_bytes(), typ) {
                    return Err(FsError::Corrupt);
                }
                self.dir_tail(sb, parent, pgen, &mut blk);
                io.write_sectors(dev, pb * bs / sector, &blk)
            }
            Slot::Append => {
                let mut blk = leaf_block(&[(ino, typ, name.as_bytes().to_vec())], self.block, tail);
                self.dir_tail(sb, parent, pgen, &mut blk);
                let goal = nblocks.checked_sub(1).and_then(phys_of).map(|p| p + 1);
                let pb = self.grow_folder(io, dev, sb, parent, pino, nblocks, goal)?;
                io.write_sectors(dev, pb * bs / sector, &blk)
            }
            Slot::Leaf(path, true) => {
                // Linux's do_split: the block's names sorted by hash, the upper ones (up to
                // half the block) moved to a new block, which the index then points to.
                let pb = phys_of(path.leaf).ok_or(FsError::Corrupt)?;
                let blk = self.read_volume(io, dev, pb * bs, self.block)?;
                let mut ents: Vec<(u32, u32, u8, Vec<u8>)> = Vec::new();
                let mut p = 0usize;
                while p + 8 <= end {
                    let rec = le16(&blk, p + 4) as usize;
                    if rec < 8 || p + rec > end {
                        break;
                    }
                    let n = blk[p + 6] as usize;
                    if le32(&blk, p) != 0 && p + 8 + n <= end {
                        let nm = blk[p + 8..p + 8 + n].to_vec();
                        let h = dirhash(&nm, path.version, &path.seed).ok_or(FsError::Corrupt)?;
                        ents.push((h, le32(&blk, p), blk[p + 7], nm));
                    }
                    p += rec;
                }
                if ents.len() < 2 {
                    return Err(FsError::Corrupt);
                }
                ents.sort_by_key(|e| e.0);
                let size = |e: &(u32, u32, u8, Vec<u8>)| (8 + e.3.len() + 3) & !3;
                let (mut moved, mut take) = (0usize, 0usize);
                let mut i = ents.len() as isize - 1;
                while i >= 0 {
                    let s = size(&ents[i as usize]);
                    if moved + s / 2 > self.block / 2 {
                        break;
                    }
                    moved += s;
                    take += 1;
                    i -= 1;
                }
                let split = if i > 0 { ents.len() - take } else { ents.len() / 2 };
                let hash2 = ents[split].0;
                let continued = (hash2 == ents[split - 1].0) as u32;
                let mut low: Vec<(u32, u8, Vec<u8>)> = ents[..split].iter().map(|e| (e.1, e.2, e.3.clone())).collect();
                let mut high: Vec<(u32, u8, Vec<u8>)> = ents[split..].iter().map(|e| (e.1, e.2, e.3.clone())).collect();
                if path.hash >= hash2 {
                    high.push((ino, typ, name.as_bytes().to_vec()));
                } else {
                    low.push((ino, typ, name.as_bytes().to_vec()));
                }
                let fits = |v: &[(u32, u8, Vec<u8>)]| v.iter().map(|e| (8 + e.2.len() + 3) & !3).sum::<usize>() <= end;
                if !fits(&low) || !fits(&high) {
                    kprintln!("ext4: the folder's names can't be split evenly (same hash)");
                    return Err(FsError::Corrupt);
                }
                let mut a = leaf_block(&low, self.block, tail);
                let mut b = leaf_block(&high, self.block, tail);
                self.dir_tail(sb, parent, pgen, &mut a);
                self.dir_tail(sb, parent, pgen, &mut b);
                let goal = nblocks.checked_sub(1).and_then(phys_of).map(|p| p + 1);
                let npb = self.grow_folder(io, dev, sb, parent, pino, nblocks, goal)?;
                io.write_sectors(dev, npb * bs / sector, &b)?;
                io.write_sectors(dev, pb * bs / sector, &a)?;
                // The index: (hash2, new block) after the entry that led here.
                let mut node_pb = phys_of(path.node).ok_or(FsError::Corrupt)?;
                let mut node = self.read_volume(io, dev, node_pb * bs, self.block)?;
                let (mut at, mut k) = (path.at, path.k);
                let mut count = le16(&node, at + 2) as usize;
                if count != path.count {
                    return Err(FsError::Corrupt);
                }
                let node_limit = (self.block - 8) / 8 - sb.csum() as usize;
                let empty_node = |entries: &[u8], limit: usize| {
                    let mut b = vec![0u8; self.block];
                    put16(&mut b, 4, self.block as u16);
                    b[8..8 + entries.len()].copy_from_slice(entries);
                    put16(&mut b, 8, limit as u16);
                    put16(&mut b, 10, (entries.len() / 8) as u16);
                    b
                };
                if count >= le16(&node, at) as usize {
                    let root_pb = phys_of(0).ok_or(FsError::Corrupt)?;
                    let mut root = if path.node == 0 { node.clone() } else { self.read_volume(io, dev, root_pb * bs, self.block)? };
                    let ra = 32;
                    let rc = le16(&root, ra + 2) as usize;
                    let mlb = nblocks + 1;
                    let mpb = self.grow_folder(io, dev, sb, parent, pino, mlb, Some(npb + 1))?;
                    if path.levels == 0 {
                        // The root's entries move to a new index block below it.
                        node = empty_node(&root[ra..ra + 8 * rc], node_limit);
                        (node_pb, at) = (mpb, 8);
                        put16(&mut root, ra + 2, 1);
                        put32(&mut root, ra + 4, mlb as u32);
                        root[24 + 6] = 1;
                    } else {
                        // The index block split in two, the root pointing to the upper half.
                        if rc >= le16(&root, ra) as usize {
                            return Err(FsError::Corrupt);
                        }
                        let i1 = count / 2;
                        let hash_m = le32(&node, at + 8 * i1);
                        let mut m = empty_node(&node[at + 8 * i1..at + 8 * count], node_limit);
                        put16(&mut node, at + 2, i1 as u16);
                        let from = ra + 8 * (path.root_k + 1);
                        root.copy_within(from..ra + 8 * rc, from + 8);
                        put32(&mut root, from, hash_m);
                        put32(&mut root, from + 4, mlb as u32);
                        put16(&mut root, ra + 2, (rc + 1) as u16);
                        if k >= i1 {
                            self.dx_tail(sb, parent, pgen, &mut node, at);
                            io.write_sectors(dev, node_pb * bs / sector, &node)?;
                            (node, node_pb, at, k) = (m, mpb, 8, k - i1);
                        } else {
                            self.dx_tail(sb, parent, pgen, &mut m, 8);
                            io.write_sectors(dev, mpb * bs / sector, &m)?;
                        }
                    }
                    self.dx_tail(sb, parent, pgen, &mut root, ra);
                    io.write_sectors(dev, root_pb * bs / sector, &root)?;
                    count = le16(&node, at + 2) as usize;
                    kprintln!("ext4: the folder's index got a new block");
                }
                let from = at + 8 * (k + 1);
                node.copy_within(from..at + 8 * count, from + 8);
                put32(&mut node, from, hash2 | continued);
                put32(&mut node, from + 4, nblocks as u32);
                put16(&mut node, at + 2, (count + 1) as u16);
                self.dx_tail(sb, parent, pgen, &mut node, at);
                io.write_sectors(dev, node_pb * bs / sector, &node)?;
                kprintln!("ext4: split an indexed folder block ({} names moved)", take);
                Ok(())
            }
        }
    }

    /// A new block at the end of a folder: taken, mapped, and counted in its size.
    fn grow_folder(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, sb: &mut Sb, parent: u32, pino: &mut [u8], lb: u64, goal: Option<u64>) -> Result<u64, FsError> {
        let near = ((parent - 1) / self.inodes_per_group) as u64;
        let pb = match goal {
            Some(g) => self.alloc_from(io, dev, sb, g, 1)?[0].0,
            None => self.alloc_blocks(io, dev, sb, near, 1)?[0].0,
        };
        self.map_new_block(io, dev, sb, pino, parent, lb, pb)?;
        let size = (lb + 1) * self.block as u64;
        put32(pino, 4, size as u32);
        put32(pino, 108, (size >> 32) as u32);
        let sectors = (le32(pino, 28) as u64 | (le16(pino, 116) as u64) << 32) + self.block as u64 / 512;
        put32(pino, 28, sectors as u32);
        put16(pino, 116, (sectors >> 32) as u16);
        Ok(pb)
    }

    /// An index block's checksum (metadata_csum): Linux's ext4_dx_csum, over the entries in
    /// use and the tail after the last possible one.
    fn dx_tail(&self, sb: &Sb, dir_ino: u32, dir_gen: u32, node: &mut [u8], at: usize) {
        if !sb.csum() {
            return;
        }
        let limit = le16(node, at) as usize;
        let count = le16(node, at + 2) as usize;
        let t = at + 8 * limit;
        if t + 8 > node.len() {
            return;
        }
        let mut c = crc32c(self.inode_seed(sb, dir_ino, dir_gen), &node[..at + 8 * count]);
        c = crc32c(c, &node[t..t + 4]);
        c = crc32c(c, &[0; 4]);
        put32(node, t + 4, c);
    }

    /// A folder's new block `pb` as its block `lb`: the last extent grown, a new extent in
    /// the inode, or (ext2/3) a direct pointer.
    #[allow(clippy::too_many_arguments)]
    fn map_new_block(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, sb: &mut Sb, pino: &mut [u8], ino: u32, lb: u64, pb: u64) -> Result<(), FsError> {
        let near = (pb - self.first_data_block) / self.blocks_per_group as u64;
        if le32(pino, 32) & FL_EXTENTS != 0 {
            let depth = le16(&pino[40..100], 6);
            if depth == 0 {
                if Self::extent_append(&mut pino[40..100], 4, lb, pb) {
                    return Ok(());
                }
                // Four pieces already: they move into a leaf block, and the inode points to it.
                let leaf_max = ((self.block - 12) / 12 - if sb.csum() { 1 } else { 0 }) as u16;
                let lbk = self.alloc_blocks(io, dev, sb, near, 1)?[0].0;
                let mut blk = vec![0u8; self.block];
                blk[..60].copy_from_slice(&pino[40..100]);
                put16(&mut blk, 4, leaf_max);
                if !Self::extent_append(&mut blk, leaf_max as usize, lb, pb) {
                    return Err(FsError::Full);
                }
                self.leaf_tail(sb, ino, pino, &mut blk, leaf_max as usize);
                io.write_sectors(dev, lbk * self.block as u64 / io.sector as u64, &blk)?;
                let ib = &mut pino[40..100];
                ib.fill(0);
                put16(ib, 0, 0xF30A);
                put16(ib, 2, 1);
                put16(ib, 4, 4);
                put16(ib, 6, 1);
                put32(ib, 12, 0);
                put32(ib, 16, lbk as u32);
                put16(ib, 20, (lbk >> 32) as u16);
                let sectors = (le32(pino, 28) as u64 | (le16(pino, 116) as u64) << 32) + self.block as u64 / 512;
                put32(pino, 28, sectors as u32);
                put16(pino, 116, (sectors >> 32) as u16);
                return Ok(());
            }
            let n = le16(&pino[40..100], 2) as usize;
            if depth == 1 && n >= 1 {
                // The last leaf, or (up to four) a new leaf the inode points to.
                let e = 12 + 12 * (n - 1);
                let lbk = (le16(&pino[40..100], e + 8) as u64) << 32 | le32(&pino[40..100], e + 4) as u64;
                let mut blk = self.read_volume(io, dev, lbk * self.block as u64, self.block)?;
                let max = le16(&blk, 4) as usize;
                if Self::extent_append(&mut blk, max, lb, pb) {
                    self.leaf_tail(sb, ino, pino, &mut blk, max);
                    io.write_sectors(dev, lbk * self.block as u64 / io.sector as u64, &blk)?;
                    return Ok(());
                }
                if n < 4 {
                    let leaf_max = ((self.block - 12) / 12 - if sb.csum() { 1 } else { 0 }) as u16;
                    let nbk = self.alloc_blocks(io, dev, sb, near, 1)?[0].0;
                    let mut blk = vec![0u8; self.block];
                    put16(&mut blk, 0, 0xF30A);
                    put16(&mut blk, 4, leaf_max);
                    Self::extent_append(&mut blk, leaf_max as usize, lb, pb);
                    self.leaf_tail(sb, ino, pino, &mut blk, leaf_max as usize);
                    io.write_sectors(dev, nbk * self.block as u64 / io.sector as u64, &blk)?;
                    let ib = &mut pino[40..100];
                    let e = 12 + 12 * n;
                    put32(ib, e, lb as u32);
                    put32(ib, e + 4, nbk as u32);
                    put16(ib, e + 8, (nbk >> 32) as u16);
                    put16(ib, e + 10, 0);
                    put16(ib, 2, (n + 1) as u16);
                    let sectors = (le32(pino, 28) as u64 | (le16(pino, 116) as u64) << 32) + self.block as u64 / 512;
                    put32(pino, 28, sectors as u32);
                    put16(pino, 116, (sectors >> 32) as u16);
                    return Ok(());
                }
            }
            kprintln!("ext4: the folder's extent tree is full; Solon doesn't grow it further");
            Err(FsError::Full)
        } else if lb < 12 {
            put32(pino, 40 + 4 * lb as usize, pb as u32);
            Ok(())
        } else if lb < 12 + (self.block / 4) as u64 {
            // The single indirect block (made when first needed).
            let mut ind = le32(pino, 40 + 4 * 12) as u64;
            let mut blk = vec![0u8; self.block];
            if ind == 0 {
                ind = self.alloc_blocks(io, dev, sb, near, 1)?[0].0;
                put32(pino, 40 + 4 * 12, ind as u32);
                let sectors = le32(pino, 28) as u64 + self.block as u64 / 512;
                put32(pino, 28, sectors as u32);
            } else {
                blk = self.read_volume(io, dev, ind * self.block as u64, self.block)?;
            }
            put32(&mut blk, 4 * (lb - 12) as usize, pb as u32);
            io.write_sectors(dev, ind * self.block as u64 / io.sector as u64, &blk)
        } else {
            kprintln!("ext4: the folder needs a double indirect block; Solon doesn't add one");
            Err(FsError::Full)
        }
    }

    /// Add extent (lb -> pb, one block) to a node: the last one grown when it follows on.
    fn extent_append(node: &mut [u8], max: usize, lb: u64, pb: u64) -> bool {
        let n = le16(node, 2) as usize;
        if n > 0 {
            let e = 12 + 12 * (n - 1);
            let (l, len) = (le32(node, e) as u64, le16(node, e + 4) as u64);
            let p = (le16(node, e + 6) as u64) << 32 | le32(node, e + 8) as u64;
            if l + len == lb && p + len == pb && len < 32768 {
                put16(node, e + 4, (len + 1) as u16);
                return true;
            }
        }
        if n >= max {
            return false;
        }
        let e = 12 + 12 * n;
        put32(node, e, lb as u32);
        put16(node, e + 4, 1);
        put16(node, e + 6, (pb >> 32) as u16);
        put32(node, e + 8, pb as u32);
        put16(node, 2, (n + 1) as u16);
        true
    }

    /// An extent leaf block's checksum (metadata_csum), for inode `ino`.
    fn leaf_tail(&self, sb: &Sb, ino: u32, inode: &[u8], blk: &mut [u8], max: usize) {
        if sb.csum() {
            let t = 12 + 12 * max;
            let c = crc32c(self.inode_seed(sb, ino, le32(inode, 100)), &blk[..t]);
            put32(blk, t, c);
        }
    }

    /// An indexed folder: the block whose hash range takes `name`, and the index entry that
    /// says so.
    fn dx_leaf(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, sb: &Sb, phys_of: &dyn Fn(u64) -> Option<u64>, name: &str) -> Result<DxPath, FsError> {
        let root = self.read_volume(io, dev, phys_of(0).ok_or(FsError::Corrupt)? * self.block as u64, self.block)?;
        let info = 24;
        let mut version = root[info + 4] as u32;
        let levels = root[info + 6] as usize;
        let info_len = root[info + 5] as usize;
        if version <= 2 && le32(&sb.raw, 0x160) & 0x2 != 0 {
            version += 3;
        }
        let seed: [u32; 4] = core::array::from_fn(|k| le32(&sb.raw, 0xEC + 4 * k));
        let hash = dirhash(name.as_bytes(), version, &seed).ok_or(FsError::ReadOnly)?;
        let mut node = root;
        let mut node_lb = 0u64;
        let mut at = info + info_len;
        if info_len != 8 || levels > 1 {
            return Err(FsError::ReadOnly);
        }
        let (mut root_k, mut root_count, mut root_limit) = (0, 0, 0);
        for level in 0..=levels {
            let limit = le16(&node, at) as usize;
            let count = le16(&node, at + 2) as usize;
            if count == 0 || count > limit || at + 8 * limit > self.block {
                return Err(FsError::Corrupt);
            }
            // entries[0] is (limit/count, block); then (hash, block) pairs.
            let mut k = 0;
            for j in 1..count {
                if le32(&node, at + 8 * j) <= hash {
                    k = j;
                } else {
                    break;
                }
            }
            let block = le32(&node, at + 8 * k + 4) as u64;
            if level == 0 {
                (root_k, root_count, root_limit) = (k, count, limit);
            }
            if level == levels {
                return Ok(DxPath { leaf: block, node: node_lb, at, k, count, limit, hash, version, seed, levels, root_k, root_count, root_limit });
            }
            node = self.read_volume(io, dev, phys_of(block).ok_or(FsError::Corrupt)? * self.block as u64, self.block)?;
            node_lb = block;
            at = 8;
        }
        Err(FsError::Corrupt)
    }
}

/// Where a new name goes (Ext::plan_link).
enum Slot {
    /// A block of a plain folder with room.
    Block(u64),
    /// A new block at the end of a plain folder.
    Append,
    /// The block an index chose; split first when true.
    Leaf(DxPath, bool),
}

/// The way down an indexed folder: the leaf block, and the index block (`node`, its entries
/// at `at`, `count` of `limit` used) whose entry `k` points to it.
struct DxPath {
    leaf: u64,
    node: u64,
    at: usize,
    k: usize,
    count: usize,
    limit: usize,
    hash: u32,
    version: u32,
    seed: [u32; 4],
    /// Index levels below the root (0 or 1), and the root's chosen entry and fullness.
    levels: usize,
    root_k: usize,
    root_count: usize,
    root_limit: usize,
}

/// Put entry (`ino`, `name`) in a folder block's first gap of at least `need` bytes before
/// `end`; false if there's none.
fn put_name(blk: &mut [u8], end: usize, need: usize, ino: u32, name: &[u8], typ: u8) -> bool {
    let mut p = 0usize;
    while p + 8 <= end {
        let rec = le16(blk, p + 4) as usize;
        if rec < 8 || p + rec > end {
            return false;
        }
        let used = if le32(blk, p) == 0 { 0 } else { (8 + blk[p + 6] as usize + 3) & !3 };
        if rec - used >= need {
            let at = p + used;
            if used > 0 {
                put16(blk, p + 4, used as u16);
            }
            let room = rec - used;
            put32(blk, at, ino);
            put16(blk, at + 4, room as u16);
            blk[at + 6] = name.len() as u8;
            blk[at + 7] = typ;
            blk[at + 8..at + 8 + name.len()].copy_from_slice(name);
            blk[at + 8 + name.len()..at + room].fill(0);
            return true;
        }
        p += rec;
    }
    false
}

/// A folder block holding `ents` packed, the last stretching to the checksum tail.
fn leaf_block(ents: &[(u32, u8, Vec<u8>)], block: usize, tail: usize) -> Vec<u8> {
    let mut blk = vec![0u8; block];
    let end = block - tail;
    let mut p = 0usize;
    for (k, (ino, typ, name)) in ents.iter().enumerate() {
        let rec = if k + 1 == ents.len() { end - p } else { (8 + name.len() + 3) & !3 };
        put32(&mut blk, p, *ino);
        put16(&mut blk, p + 4, rec as u16);
        blk[p + 6] = name.len() as u8;
        blk[p + 7] = *typ;
        blk[p + 8..p + 8 + name.len()].copy_from_slice(name);
        p += rec;
    }
    if ents.is_empty() {
        put16(&mut blk, 4, end as u16);
    }
    if tail > 0 {
        put16(&mut blk, end + 4, 12);
        blk[end + 7] = 0xDE;
    }
    blk
}

/// A file being added a piece at a time (Ext::begin): its blocks taken, its name not yet in
/// its folder.
pub struct Pending {
    dir: DirEntry,
    name: String,
    pub len: u64,
    runs: Vec<(u64, u64)>,
}

/// ext4's folder-index hash of a name (Linux's fs/ext4/hash.c): legacy, half-MD4 or TEA,
/// signed or unsigned characters.
fn dirhash(name: &[u8], version: u32, seed: &[u32; 4]) -> Option<u32> {
    let mut buf = [0x67452301u32, 0xefcdab89, 0x98badcfe, 0x10325476];
    if seed.iter().any(|&s| s != 0) {
        buf = *seed;
    }
    let unsigned = version >= 3;
    let hash = match version % 3 {
        0 => {
            let (mut h0, mut h1) = (0x12a3fe2du32, 0x37abe8f9u32);
            for &c in name {
                let v = if unsigned { c as i32 } else { c as i8 as i32 };
                let mut h = h1.wrapping_add(h0 ^ (v.wrapping_mul(7152373) as u32));
                if h & 0x8000_0000 != 0 {
                    h = h.wrapping_sub(0x7fff_ffff);
                }
                h1 = h0;
                h0 = h;
            }
            h0 << 1
        }
        1 => {
            let mut p = name;
            loop {
                let input = str2hashbuf(p, 8, unsigned);
                half_md4(&mut buf, &input);
                if p.len() <= 32 {
                    break;
                }
                p = &p[32..];
            }
            buf[1]
        }
        _ => {
            let mut p = name;
            loop {
                let input = str2hashbuf(p, 4, unsigned);
                tea(&mut buf, &input);
                if p.len() <= 16 {
                    break;
                }
                p = &p[16..];
            }
            buf[0]
        }
    };
    let mut hash = hash & !1;
    if hash == 0x7FFF_FFFF << 1 {
        hash = (0x7FFF_FFFF - 1) << 1;
    }
    Some(hash)
}

fn str2hashbuf(msg: &[u8], num: usize, unsigned: bool) -> [u32; 8] {
    let ch = |c: u8| if unsigned { c as u32 } else { c as i8 as i32 as u32 };
    let mut out = [0u32; 8];
    let len = msg.len();
    let mut pad = len as u32 | (len as u32) << 8;
    pad |= pad << 16;
    let take = len.min(num * 4);
    let mut k = 0;
    let mut i = 0;
    while take - i >= 4 {
        out[k] = (ch(msg[i]) << 24).wrapping_add(ch(msg[i + 1]) << 16).wrapping_add(ch(msg[i + 2]) << 8).wrapping_add(ch(msg[i + 3]));
        k += 1;
        i += 4;
    }
    let mut val = pad;
    for &c in &msg[i..take] {
        val = ch(c).wrapping_add(val << 8);
    }
    if k < num {
        out[k] = val;
        k += 1;
    }
    while k < num {
        out[k] = pad;
        k += 1;
    }
    out
}

fn half_md4(buf: &mut [u32; 4], x: &[u32; 8]) {
    let (mut a, mut b, mut c, mut d) = (buf[0], buf[1], buf[2], buf[3]);
    let f = |x: u32, y: u32, z: u32| z ^ (x & (y ^ z));
    let g = |x: u32, y: u32, z: u32| (x & y).wrapping_add((x ^ y) & z);
    let h = |x: u32, y: u32, z: u32| x ^ y ^ z;
    const K2: u32 = 0o13240474631;
    const K3: u32 = 0o15666365641;
    macro_rules! r {
        ($f:expr, $a:ident, $b:ident, $c:ident, $d:ident, $x:expr, $s:expr) => {
            $a = $a.wrapping_add($f($b, $c, $d)).wrapping_add($x);
            $a = $a.rotate_left($s);
        };
    }
    r!(f, a, b, c, d, x[0], 3);
    r!(f, d, a, b, c, x[1], 7);
    r!(f, c, d, a, b, x[2], 11);
    r!(f, b, c, d, a, x[3], 19);
    r!(f, a, b, c, d, x[4], 3);
    r!(f, d, a, b, c, x[5], 7);
    r!(f, c, d, a, b, x[6], 11);
    r!(f, b, c, d, a, x[7], 19);
    r!(g, a, b, c, d, x[1].wrapping_add(K2), 3);
    r!(g, d, a, b, c, x[3].wrapping_add(K2), 5);
    r!(g, c, d, a, b, x[5].wrapping_add(K2), 9);
    r!(g, b, c, d, a, x[7].wrapping_add(K2), 13);
    r!(g, a, b, c, d, x[0].wrapping_add(K2), 3);
    r!(g, d, a, b, c, x[2].wrapping_add(K2), 5);
    r!(g, c, d, a, b, x[4].wrapping_add(K2), 9);
    r!(g, b, c, d, a, x[6].wrapping_add(K2), 13);
    r!(h, a, b, c, d, x[3].wrapping_add(K3), 3);
    r!(h, d, a, b, c, x[7].wrapping_add(K3), 9);
    r!(h, c, d, a, b, x[2].wrapping_add(K3), 11);
    r!(h, b, c, d, a, x[6].wrapping_add(K3), 15);
    r!(h, a, b, c, d, x[1].wrapping_add(K3), 3);
    r!(h, d, a, b, c, x[5].wrapping_add(K3), 9);
    r!(h, c, d, a, b, x[0].wrapping_add(K3), 11);
    r!(h, b, c, d, a, x[4].wrapping_add(K3), 15);
    buf[0] = buf[0].wrapping_add(a);
    buf[1] = buf[1].wrapping_add(b);
    buf[2] = buf[2].wrapping_add(c);
    buf[3] = buf[3].wrapping_add(d);
}

fn tea(buf: &mut [u32; 4], x: &[u32; 8]) {
    let (mut b0, mut b1) = (buf[0], buf[1]);
    let (a, b, c, d) = (x[0], x[1], x[2], x[3]);
    let mut sum = 0u32;
    for _ in 0..16 {
        sum = sum.wrapping_add(0x9E37_79B9);
        b0 = b0.wrapping_add(((b1 << 4).wrapping_add(a)) ^ b1.wrapping_add(sum) ^ ((b1 >> 5).wrapping_add(b)));
        b1 = b1.wrapping_add(((b0 << 4).wrapping_add(c)) ^ b0.wrapping_add(sum) ^ ((b0 >> 5).wrapping_add(d)));
    }
    buf[0] = buf[0].wrapping_add(b0);
    buf[1] = buf[1].wrapping_add(b1);
}
