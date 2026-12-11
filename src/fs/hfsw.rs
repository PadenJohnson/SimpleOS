//! Adding files and folders to HFS+ ("Mac OS Extended") drives, the writing half of
//! `hfsplus.rs`. Like Theos's other writers it only ever adds: nothing on the drive is
//! changed or deleted, apart from the bookkeeping a new file needs.
//!
//! A new file is a catalog record under its folder's number and name, plus a thread record
//! under its own number (Apple's Technote 1150). Both go into the catalog B-tree in key
//! order, splitting nodes that are full (the tree grows a level when its root splits, and
//! the catalog file grows when it has no free nodes). Its data goes in at most eight pieces,
//! taken from the allocation bitmap; the folder's item count and the volume header's counts
//! follow. Names are stored the way a Mac stores them: decomposed by Unicode 3.2's rules, in
//! the catalog's order (Apple's case-folding table, or code by code on case-sensitive HFSX).
//!
//! Journaled volumes (most are) are written to directly, the way Linux does: only when the
//! journal is empty, and the volume is marked as "not put away" while Theos writes, so a
//! Mac checks it if Theos were stopped part way. Refused: drives macOS didn't put away
//! properly, locked ones, Mac OS 9 volumes inside an HFS wrapper, a catalog or bitmap in
//! more than eight pieces, and files that would need more than eight pieces.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;

use super::hfsplus::{be16, be32, be64, cat_key, fork_at, fork_loc, name_cmp, Fork, Hfs, MAC_EPOCH};
use super::{BlockDev, DirEntry, FsError, VolumeIo};

fn put16(b: &mut [u8], p: usize, v: u16) {
    b[p..p + 2].copy_from_slice(&v.to_be_bytes());
}
fn put32(b: &mut [u8], p: usize, v: u32) {
    b[p..p + 4].copy_from_slice(&v.to_be_bytes());
}
fn put64(b: &mut [u8], p: usize, v: u64) {
    b[p..p + 8].copy_from_slice(&v.to_be_bytes());
}

/// A file being added a piece at a time (Hfs::begin): its blocks taken, its records not yet
/// in the catalog.
pub struct Pending {
    dir: DirEntry,
    name: String,
    pub len: u64,
    extents: Vec<(u64, u64)>,
}

/// The DirEntry the lists give for a new file or folder.
fn entry(name: &str, is_dir: bool, cnid: u32, fork: &Fork, now: u32) -> DirEntry {
    let mtime = super::ext4::unix_to_fat(now as i64);
    if is_dir {
        DirEntry { name: String::from(name), is_dir: true, size: 0, first_cluster: cnid, contiguous: false, loc: vec![cnid as u64], mtime }
    } else {
        DirEntry { name: String::from(name), is_dir: false, size: fork.size, first_cluster: cnid, contiguous: false, loc: fork_loc(cnid, fork), mtime }
    }
}

/// Volume header attribute bits.
const UNMOUNTED: u32 = 0x100;
const INCONSISTENT: u32 = 0x800;
const IDS_REUSED: u32 = 0x1000;
const JOURNALED: u32 = 0x2000;
const LOCKED: u32 = 0x8000 | 0x80;
/// A folder record keeps a count of its subfolders.
const HAS_FOLDER_COUNT: u16 = 0x10;
/// "Theos" as the volume header's last-mounted-by signature.
const SIGNATURE: u32 = u32::from_be_bytes(*b"THEO");

/// The catalog's header record (node 0, at byte 14), the parts the writer changes.
struct Header {
    node: Vec<u8>,
}

impl Header {
    fn depth(&self) -> u16 {
        be16(&self.node, 14)
    }
    fn root(&self) -> u32 {
        be32(&self.node, 16)
    }
    fn total(&self) -> u32 {
        be32(&self.node, 36)
    }
    fn free(&self) -> u32 {
        be32(&self.node, 40)
    }
    fn last_leaf(&self) -> u32 {
        be32(&self.node, 28)
    }
}

/// A node's records as separate byte strings.
fn split_records(node: &[u8]) -> Vec<Vec<u8>> {
    Hfs::records(node).into_iter().map(|(a, z)| node[a..z].to_vec()).collect()
}

/// A node made of `recs` (None if they don't fit).
fn pack(size: usize, flink: u32, blink: u32, kind: u8, height: u8, recs: &[Vec<u8>]) -> Option<Vec<u8>> {
    let used: usize = recs.iter().map(|r| r.len()).sum();
    if 14 + used + 2 * (recs.len() + 1) > size {
        return None;
    }
    let mut n = vec![0u8; size];
    put32(&mut n, 0, flink);
    put32(&mut n, 4, blink);
    n[8] = kind;
    n[9] = height;
    put16(&mut n, 10, recs.len() as u16);
    let mut at = 14;
    for (k, r) in recs.iter().enumerate() {
        n[at..at + r.len()].copy_from_slice(r);
        put16(&mut n, size - 2 * (k + 1), at as u16);
        at += r.len();
    }
    put16(&mut n, size - 2 * (recs.len() + 1), at as u16);
    Some(n)
}

/// The index record pointing to node `child`, whose first record is `first`.
fn index_record(first: &[u8], child: u32) -> Vec<u8> {
    let klen = be16(first, 0) as usize;
    let mut r = first[..2 + klen].to_vec();
    if r.len() % 2 == 1 {
        r.push(0);
    }
    r.extend_from_slice(&child.to_be_bytes());
    r
}

/// A catalog key: parent folder, name (UTF-16, big-endian).
fn key(parent: u32, name: &[u16]) -> Vec<u8> {
    let mut k = Vec::with_capacity(8 + 2 * name.len());
    k.extend_from_slice(&((6 + 2 * name.len()) as u16).to_be_bytes());
    k.extend_from_slice(&parent.to_be_bytes());
    k.extend_from_slice(&(name.len() as u16).to_be_bytes());
    for u in name {
        k.extend_from_slice(&u.to_be_bytes());
    }
    k
}

/// A name as HFS+ stores it: UTF-16, decomposed by Unicode 3.2's rules (Hangul by formula),
/// and ':' as '/' (a Mac shows a stored '/' as ':').
pub(super) fn hfs_name(name: &str) -> Option<Vec<u16>> {
    use super::hfs_tables::{DECOMP, DECOMP_UNITS};
    let mut out: Vec<u16> = Vec::new();
    let mut buf = [0u16; 2];
    for c in name.chars() {
        let c = if c == ':' { '/' } else { c };
        let u = c as u32;
        if (0xAC00..=0xD7A3).contains(&u) {
            let s = u - 0xAC00;
            out.push((0x1100 + s / 588) as u16);
            out.push((0x1161 + (s % 588) / 28) as u16);
            if s % 28 != 0 {
                out.push((0x11A7 + s % 28) as u16);
            }
        } else if let Ok(i) = DECOMP.binary_search_by_key(&(u as u16), |d| d.0).map_err(|_| ()).and_then(|i| if u < 0x10000 { Ok(i) } else { Err(()) }) {
            let (_, at, n) = DECOMP[i];
            out.extend_from_slice(&DECOMP_UNITS[at as usize..at as usize + n as usize]);
        } else {
            out.extend_from_slice(c.encode_utf16(&mut buf));
        }
    }
    (!out.is_empty() && out.len() <= 255).then_some(out)
}

impl Hfs {
    /// Whether Theos may add files here (None), or why not.
    pub fn write_refusal(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev) -> Option<&'static str> {
        if self.base != 0 {
            return Some("it's a Mac OS 9 drive (HFS+ inside HFS), which Theos only reads");
        }
        let Ok(vh) = self.read_header(io, dev) else { return Some("its volume header can't be read") };
        let attrs = be32(&vh, 4);
        // (Not put away is fine while Theos itself is adding a file a piece at a time.)
        if attrs & UNMOUNTED == 0 && self.staging == 0 || attrs & INCONSISTENT != 0 {
            return Some("the Mac didn't put it away properly (it needs checking on a Mac first)");
        }
        if attrs & LOCKED != 0 {
            return Some("it's locked");
        }
        if attrs & IDS_REUSED != 0 {
            return Some("it has used up its file numbers once already");
        }
        if attrs & JOURNALED != 0 {
            match self.journal_empty(io, dev, &vh) {
                Ok(true) => {}
                Ok(false) => return Some("its journal has changes a Mac hasn't finished (plug it into a Mac first)"),
                Err(_) => return Some("its journal can't be read"),
            }
        }
        // The catalog and the allocation bitmap must be wholly in their first eight pieces.
        for at in [112usize, 272] {
            let f = fork_at(&vh, at);
            if f.extents.iter().map(|e| e.1).sum::<u64>() < f.total_blocks {
                return Some("its catalog or bitmap is in too many pieces for Theos");
            }
        }
        let Ok(head) = self.node(io, dev, true, 0) else { return Some("its catalog can't be read") };
        if be32(&head, 14 + 38) & 0x6 != 0x6 || head[8] != 1 {
            return Some("its catalog is of an old kind Theos only reads");
        }
        None
    }

    /// Free space for new files.
    pub fn free_bytes(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev) -> Result<u64, FsError> {
        Ok(be32(&self.read_header(io, dev)?, 48) as u64 * self.block)
    }

    fn read_header(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev) -> Result<Vec<u8>, FsError> {
        let mut vh = vec![0u8; 512];
        io.read_at(dev, self.base + 1024, &mut vh)?;
        Ok(vh)
    }

    /// The volume header, written to both of its places (the second 1 KB before the end).
    fn write_header(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, vh: &[u8], both: bool) -> Result<(), FsError> {
        io.write_at(dev, self.base + 1024, vh)?;
        if both {
            let end = be32(vh, 44) as u64 * self.block;
            io.write_at(dev, self.base + end - 1024, vh)?;
        }
        Ok(())
    }

    /// A journaled volume's journal holds nothing waiting (its start and end are the same).
    fn journal_empty(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, vh: &[u8]) -> Result<bool, FsError> {
        let mut jib = vec![0u8; 512];
        io.read_at(dev, self.base + be32(vh, 12) as u64 * self.block, &mut jib)?;
        let flags = be32(&jib, 0);
        if flags & 2 != 0 {
            return Ok(false); // on another disk
        }
        if flags & 4 != 0 {
            return Ok(true); // never used ("needs initializing")
        }
        let mut jh = vec![0u8; 512];
        io.read_at(dev, self.base + be64(&jib, 36), &mut jh)?;
        let (magic_be, magic_le) = (be32(&jh, 0), u32::from_le_bytes([jh[0], jh[1], jh[2], jh[3]]));
        let rd = |p: usize| if magic_be == 0x4A4E_4C78 { be64(&jh, p) } else { u64::from_le_bytes(jh[p..p + 8].try_into().unwrap_or([0; 8])) };
        if magic_be != 0x4A4E_4C78 && magic_le != 0x4A4E_4C78 {
            return Err(FsError::Corrupt);
        }
        Ok(rd(8) == rd(16))
    }

    /// Bytes at `at` of a fork, written (whole blocks; the fork's pieces followed).
    fn write_fork(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, fork: &Fork, at: u64, data: &[u8]) -> Result<(), FsError> {
        let bs = self.block;
        let end = at + data.len() as u64;
        let mut pos = 0u64;
        for &(start, count) in &fork.extents {
            let (r0, r1) = (pos * bs, (pos + count) * bs);
            pos += count;
            if r1 <= at || r0 >= end {
                continue;
            }
            let (a, z) = (at.max(r0), end.min(r1));
            io.write_at(dev, self.base + start * bs + (a - r0), &data[(a - at) as usize..(z - at) as usize])?;
        }
        if pos * bs < end {
            return Err(FsError::Corrupt);
        }
        Ok(())
    }

    /// A catalog node written (and the copy Theos keeps of it replaced).
    fn put_node(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, n: u32, data: Vec<u8>) -> Result<(), FsError> {
        let fork = self.catalog.fork.clone();
        self.write_fork(io, dev, &fork, n as u64 * self.catalog.node_size as u64, &data)?;
        self.nodes.retain(|(k, _)| *k != (true, n));
        self.nodes.push(((true, n), data));
        if self.nodes.len() > 24 {
            self.nodes.remove(0);
        }
        Ok(())
    }

    /// Add a file (`data`) or, with None, a folder called `name` to folder `dir`.
    pub fn create(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, dir: &DirEntry, name: &str, data: Option<&[u8]>, now: u32) -> Result<DirEntry, FsError> {
        let (parent, pkey, uname, mut vh) = self.check_new(io, dev, dir, name)?;
        let is_dir = data.is_none();
        let size = data.map_or(0, |d| d.len() as u64);
        let n = size.div_ceil(self.block);
        if (be32(&vh, 48) as u64) < n + 64 {
            return Err(FsError::Full);
        }
        self.mark_busy(io, dev, &mut vh)?;
        let mac_now = (now as i64 + MAC_EPOCH) as u32;
        let cnid = be32(&vh, 64);
        let result = self.add(io, dev, &mut vh, parent, &pkey, &uname, cnid, data, is_dir, size, mac_now, None);
        self.mark_done(io, dev, &mut vh, mac_now)?;
        let fork = result?;
        Ok(entry(name, is_dir, cnid, &fork, now))
    }

    /// Everything about a new name checked before anything is taken: the volume can be
    /// written, the name is new, the folder's own record (found through its thread: its
    /// parent and name), and a file number is left. Returns (folder, its key, the name as
    /// stored, the volume header).
    fn check_new(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, dir: &DirEntry, name: &str) -> Result<(u32, Vec<u8>, Vec<u16>, Vec<u8>), FsError> {
        if let Some(why) = self.write_refusal(io, dev) {
            kprintln!("hfs: not writing: {}", why);
            return Err(FsError::ReadOnly);
        }
        if name.is_empty() || name.contains('/') || name.contains('\0') {
            return Err(FsError::Corrupt);
        }
        let uname = hfs_name(name).ok_or(FsError::Corrupt)?;
        let raw: Vec<u8> = uname.iter().flat_map(|u| u.to_be_bytes()).collect();
        let parent = dir.loc.first().map_or(dir.first_cluster, |&n| n as u32);
        if self.lookup(io, dev, parent, &raw)?.is_some() {
            return Err(FsError::Exists);
        }
        let thread = self.lookup(io, dev, parent, &[])?.ok_or(FsError::Corrupt)?;
        if be16(&thread, 0) != 3 {
            return Err(FsError::Corrupt);
        }
        let pname: Vec<u16> = thread[10..10 + 2 * be16(&thread, 8) as usize].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        let pkey = key(be32(&thread, 4), &pname);
        let vh = self.read_header(io, dev)?;
        let cnid = be32(&vh, 64);
        if !(16..0xFFFF_FF00).contains(&cnid) {
            return Err(FsError::Full);
        }
        Ok((parent, pkey, uname, vh))
    }

    /// Marked "not put away" while adding (so a Mac checks it if Theos stops part way).
    fn mark_busy(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, vh: &mut [u8]) -> Result<(), FsError> {
        let attrs = be32(vh, 4);
        put32(vh, 4, attrs & !UNMOUNTED);
        put32(vh, 8, SIGNATURE);
        self.write_header(io, dev, vh, false)
    }

    /// Marked put away again (unless a file is still being added a piece at a time), the
    /// volume's write count and date moved on, and both copies of the header written.
    fn mark_done(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, vh: &mut [u8], mac_now: u32) -> Result<(), FsError> {
        if self.staging == 0 {
            let attrs = be32(vh, 4);
            put32(vh, 4, attrs | UNMOUNTED);
        }
        let writes = be32(vh, 68).wrapping_add(1);
        put32(vh, 68, writes);
        put32(vh, 20, mac_now);
        self.write_header(io, dev, vh, true)?;
        dev.flush()?;
        self.last = None;
        Ok(())
    }

    /// Start adding a file of `len` bytes a piece at a time (Backup's big files): its blocks
    /// are taken now, its records go into the catalog at `finish`.
    pub fn begin(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, dir: &DirEntry, name: &str, len: u64, now: u32) -> Result<Pending, FsError> {
        let (_, _, _, mut vh) = self.check_new(io, dev, dir, name)?;
        let n = len.div_ceil(self.block);
        if (be32(&vh, 48) as u64) < n + 64 {
            return Err(FsError::Full);
        }
        self.mark_busy(io, dev, &mut vh)?;
        let r = if n > 0 { self.alloc(io, dev, &mut vh, n) } else { Ok(Vec::new()) };
        if let Ok(ext) = &r {
            self.staging += 1;
            let free = be32(&vh, 48);
            put32(&mut vh, 48, free - ext.iter().map(|e| e.1).sum::<u64>() as u32);
        }
        self.mark_done(io, dev, &mut vh, (now as i64 + MAC_EPOCH) as u32)?;
        Ok(Pending { dir: dir.clone(), name: String::from(name), len, extents: r? })
    }

    /// Write `data` at `offset` (whole blocks) of a file started with `begin`.
    pub fn write_part(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, p: &Pending, offset: u64, data: &[u8]) -> Result<(), FsError> {
        if offset % self.block != 0 || offset + data.len() as u64 > p.len {
            return Err(FsError::Io);
        }
        let mut buf = data.to_vec();
        buf.resize((data.len() as u64).div_ceil(self.block) as usize * self.block as usize, 0);
        let fork = Fork { size: p.len, total_blocks: p.extents.iter().map(|e| e.1).sum(), extents: p.extents.clone() };
        self.write_fork(io, dev, &fork, offset, &buf)
    }

    /// Put a file started with `begin` into the catalog.
    pub fn finish(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, p: Pending, now: u32) -> Result<DirEntry, FsError> {
        dev.flush()?;
        let (parent, pkey, uname, mut vh) = match self.check_new(io, dev, &p.dir, &p.name) {
            Ok(c) => c,
            Err(e) => {
                self.abort(io, dev, p)?;
                return Err(e);
            }
        };
        self.mark_busy(io, dev, &mut vh)?;
        self.staging = self.staging.saturating_sub(1);
        let mac_now = (now as i64 + MAC_EPOCH) as u32;
        let cnid = be32(&vh, 64);
        let result = self.add(io, dev, &mut vh, parent, &pkey, &uname, cnid, None, false, p.len, mac_now, Some(p.extents.clone()));
        if result.is_err() {
            self.give_back(io, dev, &mut vh, &p.extents)?;
        }
        self.mark_done(io, dev, &mut vh, mac_now)?;
        let fork = result?;
        Ok(entry(&p.name, false, cnid, &fork, now))
    }

    /// Give back the blocks of a file started with `begin` that won't be finished.
    pub fn abort(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, p: Pending) -> Result<(), FsError> {
        let mut vh = self.read_header(io, dev)?;
        self.staging = self.staging.saturating_sub(1);
        self.give_back(io, dev, &mut vh, &p.extents)?;
        let now = be32(&vh, 20);
        self.mark_done(io, dev, &mut vh, now)
    }

    /// Blocks marked free again in the bitmap and the volume's count.
    fn give_back(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, vh: &mut [u8], extents: &[(u64, u64)]) -> Result<(), FsError> {
        for &(start, count) in extents {
            let (a, z) = (start / 8, (start + count).div_ceil(8));
            let mut bytes = self.bitmap(io, dev, vh, a, (z - a) as usize)?;
            for b in start..start + count {
                bytes[((b / 8) - a) as usize] &= !(0x80 >> (b % 8));
            }
            self.write_fork(io, dev, &fork_at(vh, 112), a, &bytes)?;
            let free = be32(vh, 48);
            put32(vh, 48, free + count as u32);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn add(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, vh: &mut [u8], parent: u32, pkey: &[u8], uname: &[u16], cnid: u32, data: Option<&[u8]>, is_dir: bool, size: u64, now: u32, pre: Option<Vec<(u64, u64)>>) -> Result<Fork, FsError> {
        let n = size.div_ceil(self.block);
        let mut head = Header { node: self.node(io, dev, true, 0)? };
        // Room in the catalog first: two records, each of which may split a node on every
        // level and add a root.
        let need = 2 * (head.depth() as u32 + 2);
        if head.free() < need {
            self.grow_catalog(io, dev, vh, &mut head, need)?;
        }
        // The data's blocks, and the data (already taken and written for a file added a
        // piece at a time).
        let taken = pre.is_none();
        let extents = match pre {
            Some(e) => e,
            None if n > 0 => self.alloc(io, dev, vh, n)?,
            None => Vec::new(),
        };
        let fork = Fork { size, total_blocks: n, extents: extents.clone() };
        if let Some(bytes) = data {
            let bs = self.block as usize;
            let mut off = 0usize;
            for &(start, count) in &extents {
                // A megabyte at a time, the last block padded with zeros.
                let mut k = 0u64;
                while k < count {
                    let blocks = (count - k).min(((1usize << 20) / bs).max(1) as u64);
                    let mut buf = vec![0u8; blocks as usize * bs];
                    let have = bytes.len().saturating_sub(off).min(buf.len());
                    buf[..have].copy_from_slice(&bytes[off..off + have]);
                    io.write_at(dev, self.base + (start + k) * self.block, &buf)?;
                    off += buf.len();
                    k += blocks;
                }
            }
        }
        // The parent's record: whether folders there keep a subfolder count.
        let prec = self.find_record(io, dev, pkey)?.ok_or(FsError::Corrupt)?;
        let counts = be16(&prec.2, 2) & HAS_FOLDER_COUNT != 0;
        // The record itself.
        let mut rec = key(parent, uname);
        if is_dir {
            let mut d = vec![0u8; 88];
            put16(&mut d, 0, 1);
            put16(&mut d, 2, if counts { HAS_FOLDER_COUNT } else { 0 });
            put32(&mut d, 8, cnid);
            for p in [12, 16, 20, 24] {
                put32(&mut d, p, now);
            }
            put32(&mut d, 32, 99);
            put32(&mut d, 36, 99);
            put16(&mut d, 42, 0o040755);
            rec.extend_from_slice(&d);
        } else {
            let mut d = vec![0u8; 248];
            put16(&mut d, 0, 2);
            put16(&mut d, 2, 0x0002);
            put32(&mut d, 8, cnid);
            for p in [12, 16, 20, 24] {
                put32(&mut d, p, now);
            }
            put32(&mut d, 32, 99);
            put32(&mut d, 36, 99);
            put16(&mut d, 42, 0o100644);
            put64(&mut d, 88, fork.size);
            put32(&mut d, 96, 0);
            put32(&mut d, 100, n as u32);
            for (k, &(s, c)) in extents.iter().enumerate() {
                put32(&mut d, 104 + 8 * k, s as u32);
                put32(&mut d, 108 + 8 * k, c as u32);
            }
            rec.extend_from_slice(&d);
        }
        self.insert(io, dev, &mut head, rec)?;
        // Its thread: under its own number, no name.
        let mut thread = key(cnid, &[]);
        thread.extend_from_slice(&(if is_dir { 3u16 } else { 4 }).to_be_bytes());
        thread.extend_from_slice(&[0, 0]);
        thread.extend_from_slice(&parent.to_be_bytes());
        thread.extend_from_slice(&key(0, uname)[6..]);
        self.insert(io, dev, &mut head, thread)?;
        // The parent: an item more (and a folder more), changed now.
        let (pn, pi, _) = self.find_record(io, dev, pkey)?.ok_or(FsError::Corrupt)?;
        let mut node = self.node(io, dev, true, pn)?;
        let (a, _) = Hfs::records(&node)[pi];
        let d = a + ((2 + be16(&node, a) as usize + 1) & !1);
        let valence = be32(&node, d + 4);
        put32(&mut node, d + 4, valence + 1);
        put32(&mut node, d + 16, now);
        put32(&mut node, d + 20, now);
        if is_dir && counts {
            let f = be32(&node, d + 84);
            put32(&mut node, d + 84, f + 1);
        }
        self.put_node(io, dev, pn, node)?;
        // The volume's counts and next number; the catalog's header.
        let (count_at, free) = (if is_dir { 36 } else { 32 }, be32(vh, 48));
        let c = be32(vh, count_at);
        put32(vh, count_at, c + 1);
        put32(vh, 64, cnid + 1);
        if taken {
            put32(vh, 48, free - n as u32);
        }
        let leaves = be32(&head.node, 20);
        put32(&mut head.node, 20, leaves + 2);
        self.put_node(io, dev, 0, head.node)?;
        kprintln!("hfs: added \"{}\" (number {}, {} bytes in {} piece(s))", String::from_utf16_lossy(uname), cnid, fork.size, extents.len().max(1));
        Ok(fork)
    }

    /// Compare a catalog record's key with `key`.
    fn cmp_key(&self, rec: &[u8], key: &[u8]) -> Ordering {
        let (p1, n1) = cat_key(rec);
        let (p2, n2) = cat_key(key);
        p1.cmp(&p2).then_with(|| name_cmp(n1, n2, self.binary))
    }

    /// Down the catalog to the leaf for `key`: the nodes passed (node, record taken).
    fn descend(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, root: u32, key: &[u8]) -> Result<(Vec<(u32, usize)>, u32), FsError> {
        let mut path = Vec::new();
        let mut n = root;
        for _ in 0..16 {
            let node = self.node(io, dev, true, n)?;
            match node[8] as i8 {
                -1 => return Ok((path, n)),
                0 => {
                    let recs = split_records(&node);
                    let mut k = 0;
                    for (i, r) in recs.iter().enumerate() {
                        if self.cmp_key(r, key) != Ordering::Greater {
                            k = i;
                        } else {
                            break;
                        }
                    }
                    let r = recs.get(k).ok_or(FsError::Corrupt)?;
                    let klen = be16(r, 0) as usize;
                    path.push((n, k));
                    n = be32(r, (2 + klen + 1) & !1);
                }
                _ => return Err(FsError::Corrupt),
            }
        }
        Err(FsError::Corrupt)
    }

    /// The leaf record with exactly `key`: (node, index, its data).
    fn find_record(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, key: &[u8]) -> Result<Option<(u32, usize, Vec<u8>)>, FsError> {
        let root = self.catalog.root;
        let (_, n) = self.descend(io, dev, root, key)?;
        let node = self.node(io, dev, true, n)?;
        for (i, r) in split_records(&node).into_iter().enumerate() {
            if self.cmp_key(&r, key) == Ordering::Equal {
                let klen = be16(&r, 0) as usize;
                return Ok(Some((n, i, r[(2 + klen + 1) & !1..].to_vec())));
            }
        }
        Ok(None)
    }

    /// Put a leaf record into the catalog in key order.
    fn insert(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, head: &mut Header, rec: Vec<u8>) -> Result<(), FsError> {
        let (path, n) = self.descend(io, dev, head.root(), &rec)?;
        let node = self.node(io, dev, true, n)?;
        let mut recs = split_records(&node);
        let mut pos = recs.len();
        for (i, r) in recs.iter().enumerate() {
            match self.cmp_key(r, &rec) {
                Ordering::Less => {}
                Ordering::Equal => return Err(FsError::Exists),
                Ordering::Greater => {
                    pos = i;
                    break;
                }
            }
        }
        recs.insert(pos, rec);
        self.store(io, dev, head, path, n, recs, pos == 0)
    }

    /// Write `recs` as node `n`, splitting it if they don't fit, and fix the levels above:
    /// the parent's key for it when its first record changed, and an entry for a new node.
    #[allow(clippy::too_many_arguments)]
    fn store(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, head: &mut Header, mut path: Vec<(u32, usize)>, mut n: u32, mut recs: Vec<Vec<u8>>, mut first_changed: bool) -> Result<(), FsError> {
        let size = self.catalog.node_size;
        for _ in 0..16 {
            let old = self.node(io, dev, true, n)?;
            let (flink, blink, kind, height) = (be32(&old, 0), be32(&old, 4), old[8], old[9]);
            if let Some(packed) = pack(size, flink, blink, kind, height, &recs) {
                self.put_node(io, dev, n, packed)?;
                if !first_changed {
                    return Ok(());
                }
                let Some((pn, pi)) = path.pop() else { return Ok(()) };
                let mut precs = split_records(&self.node(io, dev, true, pn)?);
                *precs.get_mut(pi).ok_or(FsError::Corrupt)? = index_record(&recs[0], n);
                first_changed = pi == 0;
                n = pn;
                recs = precs;
                continue;
            }
            // Split: the records in two halves by size, the upper half in a new node.
            let total: usize = recs.iter().map(|r| r.len()).sum();
            let mut cut = 1;
            let mut acc = recs[0].len();
            while cut < recs.len() - 1 && acc + recs[cut].len() / 2 < total / 2 {
                acc += recs[cut].len();
                cut += 1;
            }
            let right = recs.split_off(cut);
            let m = self.alloc_node(io, dev, head)?;
            let left_node = pack(size, m, blink, kind, height, &recs).ok_or(FsError::Corrupt)?;
            let right_node = pack(size, flink, n, kind, height, &right).ok_or(FsError::Corrupt)?;
            self.put_node(io, dev, m, right_node)?;
            self.put_node(io, dev, n, left_node)?;
            if flink != 0 {
                let mut next = self.node(io, dev, true, flink)?;
                put32(&mut next, 4, m);
                self.put_node(io, dev, flink, next)?;
            }
            if kind == 0xFF && head.last_leaf() == n {
                put32(&mut head.node, 28, m);
            }
            match path.pop() {
                None => {
                    // The root split: a new root above the two.
                    let r = self.alloc_node(io, dev, head)?;
                    let top = vec![index_record(&recs[0], n), index_record(&right[0], m)];
                    let root = pack(size, 0, 0, 0, height + 1, &top).ok_or(FsError::Corrupt)?;
                    self.put_node(io, dev, r, root)?;
                    put32(&mut head.node, 16, r);
                    let depth = head.depth();
                    put16(&mut head.node, 14, depth + 1);
                    self.catalog.root = r;
                    return Ok(());
                }
                Some((pn, pi)) => {
                    let mut precs = split_records(&self.node(io, dev, true, pn)?);
                    if first_changed {
                        *precs.get_mut(pi).ok_or(FsError::Corrupt)? = index_record(&recs[0], n);
                    }
                    precs.insert(pi + 1, index_record(&right[0], m));
                    first_changed = first_changed && pi == 0;
                    n = pn;
                    recs = precs;
                }
            }
        }
        Err(FsError::Corrupt)
    }

    /// A free catalog node, marked used in the tree's map (the header node's map record,
    /// then any map nodes after it).
    fn alloc_node(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, head: &mut Header) -> Result<u32, FsError> {
        if head.free() == 0 {
            return Err(FsError::Full);
        }
        let total = head.total();
        let mut base = 0u32;
        // The header's own map record first.
        let (a, z) = *Hfs::records(&head.node).get(2).ok_or(FsError::Corrupt)?;
        if let Some(n) = take_bit(&mut head.node[a..z], base, total) {
            let free = head.free();
            put32(&mut head.node, 40, free - 1);
            return Ok(n);
        }
        base += ((z - a) * 8) as u32;
        let mut next = be32(&head.node, 0);
        for _ in 0..4096 {
            if next == 0 || base >= total {
                break;
            }
            let mut map = self.node(io, dev, true, next)?;
            let (a, z) = *Hfs::records(&map).first().ok_or(FsError::Corrupt)?;
            if let Some(n) = take_bit(&mut map[a..z], base, total) {
                self.put_node(io, dev, next, map)?;
                let free = head.free();
                put32(&mut head.node, 40, free - 1);
                return Ok(n);
            }
            base += ((z - a) * 8) as u32;
            next = be32(&map, 0);
        }
        Err(FsError::Corrupt)
    }

    /// More room in the catalog: blocks added to its last piece (or as a new piece), and the
    /// new nodes counted as free.
    fn grow_catalog(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, vh: &mut [u8], head: &mut Header, need: u32) -> Result<(), FsError> {
        let ns = self.catalog.node_size as u64;
        let clump = (be32(vh, 272 + 8) as u64).max(need as u64 * ns);
        let blocks = clump.div_ceil(self.block).max(ns.div_ceil(self.block));
        let new_nodes = (blocks * self.block / ns) as u32;
        // The map must have room for the new nodes' bits.
        let mut capacity = Hfs::records(&head.node).get(2).map_or(0, |&(a, z)| (z - a) * 8) as u64;
        let mut next = be32(&head.node, 0);
        while next != 0 {
            let map = self.node(io, dev, true, next)?;
            capacity += Hfs::records(&map).first().map_or(0, |&(a, z)| (z - a) * 8) as u64;
            next = be32(&map, 0);
        }
        if (head.total() + new_nodes) as u64 > capacity {
            kprintln!("hfs: the catalog's map is full; Theos doesn't add to it");
            return Err(FsError::Full);
        }
        let mut fork = fork_at(vh, 272);
        let last = *fork.extents.last().ok_or(FsError::Corrupt)?;
        let got = self.alloc_at(io, dev, vh, last.0 + last.1, blocks)?;
        match got {
            Some(()) => fork.extents.last_mut().unwrap().1 += blocks,
            None => {
                if fork.extents.len() >= 8 {
                    kprintln!("hfs: the catalog can't grow (it's in eight pieces)");
                    return Err(FsError::Full);
                }
                let run = self.alloc_run(io, dev, vh, blocks)?.ok_or(FsError::Full)?;
                fork.extents.push((run, blocks));
            }
        }
        fork.total_blocks += blocks;
        fork.size += blocks * self.block;
        put64(vh, 272, fork.size);
        put32(vh, 272 + 12, fork.total_blocks as u32);
        for (k, &(s, c)) in fork.extents.iter().enumerate() {
            put32(vh, 272 + 16 + 8 * k, s as u32);
            put32(vh, 272 + 20 + 8 * k, c as u32);
        }
        let free = be32(vh, 48);
        put32(vh, 48, free - blocks as u32);
        self.catalog.fork = fork;
        let (t, f) = (head.total(), head.free());
        put32(&mut head.node, 36, t + new_nodes);
        put32(&mut head.node, 40, f + new_nodes);
        // The header node now (its node count), so a crash leaves a tree that adds up.
        self.write_header(io, dev, vh, false)?;
        self.put_node(io, dev, 0, head.node.clone())?;
        kprintln!("hfs: the catalog grew by {} nodes", new_nodes);
        Ok(())
    }

    /// The allocation bitmap's bytes `at..at+len` (bit 7 of byte 0 is block 0).
    fn bitmap(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, vh: &[u8], at: u64, len: usize) -> Result<Vec<u8>, FsError> {
        self.read_fork(io, dev, &fork_at(vh, 112), at, len)
    }

    /// Mark blocks `start..start+count` used in the bitmap.
    fn mark(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, vh: &[u8], start: u64, count: u64) -> Result<(), FsError> {
        let (a, z) = (start / 8, (start + count).div_ceil(8));
        let mut bytes = self.bitmap(io, dev, vh, a, (z - a) as usize)?;
        for b in start..start + count {
            bytes[((b / 8) - a) as usize] |= 0x80 >> (b % 8);
        }
        self.write_fork(io, dev, &fork_at(vh, 112), a, &bytes)
    }

    /// Take exactly blocks `at..at+n` if they're all free (None if not).
    fn alloc_at(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, vh: &[u8], at: u64, n: u64) -> Result<Option<()>, FsError> {
        let total = be32(vh, 44) as u64;
        if at + n > total {
            return Ok(None);
        }
        let (a, z) = (at / 8, (at + n).div_ceil(8));
        let bytes = self.bitmap(io, dev, vh, a, (z - a) as usize)?;
        if (at..at + n).any(|b| bytes[((b / 8) - a) as usize] & (0x80 >> (b % 8)) != 0) {
            return Ok(None);
        }
        self.mark(io, dev, vh, at, n)?;
        Ok(Some(()))
    }

    /// The first run of `n` free blocks (from where the last allocation ended), taken.
    fn alloc_run(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, vh: &[u8], n: u64) -> Result<Option<u64>, FsError> {
        let runs = self.free_runs(io, dev, vh, n)?;
        match runs.iter().find(|r| r.1 >= n) {
            Some(&(s, _)) => {
                self.mark(io, dev, vh, s, n)?;
                Ok(Some(s))
            }
            None => Ok(None),
        }
    }

    /// Free runs of blocks, starting from the volume header's next-allocation hint and going
    /// round; stops early at a run of `want`. Keeps the largest few.
    fn free_runs(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, vh: &[u8], want: u64) -> Result<Vec<(u64, u64)>, FsError> {
        let total = be32(vh, 44) as u64;
        let hint = (be32(vh, 52) as u64).min(total.saturating_sub(1)) & !7;
        let chunk = 65536u64; // bitmap bytes read at a time
        let mut runs: Vec<(u64, u64)> = Vec::new();
        for (from, to) in [(hint, total), (0, hint)] {
            let mut run: Option<(u64, u64)> = None;
            let mut b = from;
            while b < to {
                let first = b / 8;
                let len = ((to - 1) / 8 - first + 1).min(chunk);
                let bytes = self.bitmap(io, dev, vh, first, len as usize)?;
                let stop = ((first + len) * 8).min(to);
                while b < stop {
                    let byte = bytes[(b / 8 - first) as usize];
                    if b % 8 == 0 && byte == 0xFF && b + 8 <= stop {
                        if let Some(r) = run.take() {
                            keep(&mut runs, r);
                        }
                        b += 8;
                        continue;
                    }
                    if byte & (0x80 >> (b % 8)) != 0 {
                        if let Some(r) = run.take() {
                            keep(&mut runs, r);
                        }
                    } else {
                        let r = run.get_or_insert((b, 0));
                        r.1 += 1;
                        if r.1 >= want {
                            keep(&mut runs, *r);
                            return Ok(runs);
                        }
                    }
                    b += 1;
                }
            }
            if let Some(r) = run {
                keep(&mut runs, r);
            }
        }
        Ok(runs)
    }

    /// Take `n` blocks: one run if there is one, else the largest runs (at most eight).
    fn alloc(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, vh: &mut [u8], n: u64) -> Result<Vec<(u64, u64)>, FsError> {
        let mut runs = self.free_runs(io, dev, vh, n)?;
        let mut out = Vec::new();
        if let Some(&(s, _)) = runs.iter().find(|r| r.1 >= n) {
            out.push((s, n));
        } else {
            runs.sort_by(|a, b| b.1.cmp(&a.1));
            let mut left = n;
            for &(s, c) in runs.iter().take(8) {
                if left == 0 {
                    break;
                }
                let t = c.min(left);
                out.push((s, t));
                left -= t;
            }
            if left > 0 {
                kprintln!("hfs: no room for {} blocks in eight pieces", n);
                return Err(FsError::Full);
            }
            out.sort();
        }
        for &(s, c) in &out {
            self.mark(io, dev, vh, s, c)?;
        }
        let (s, c) = *out.last().unwrap();
        put32(vh, 52, (s + c) as u32);
        Ok(out)
    }
}

/// Keep the largest few runs seen.
fn keep(runs: &mut Vec<(u64, u64)>, r: (u64, u64)) {
    runs.push(r);
    if runs.len() > 64 {
        runs.sort_by(|a, b| b.1.cmp(&a.1));
        runs.truncate(32);
    }
}

/// Find a clear bit (below `total`, counting from `base`) in map bytes, and set it.
fn take_bit(map: &mut [u8], base: u32, total: u32) -> Option<u32> {
    for (i, byte) in map.iter_mut().enumerate() {
        if *byte == 0xFF {
            continue;
        }
        for bit in 0..8 {
            let n = base + (i * 8 + bit) as u32;
            if n >= total {
                return None;
            }
            if *byte & (0x80 >> bit) == 0 {
                *byte |= 0x80 >> bit;
                return Some(n);
            }
        }
    }
    None
}
