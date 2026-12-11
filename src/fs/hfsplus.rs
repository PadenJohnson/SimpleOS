//! HFS+ ("Mac OS Extended"): the file system of Macs from 1998 until 2017, of external
//! drives formatted on a Mac, and of Time Machine backup drives made before macOS Big Sur.
//! This is the reading half: folders listed, files read. Adding files is in `hfsw.rs`.
//!
//! Everything is found through B-trees (Apple's TN1150): the catalog holds every file and
//! folder under its parent folder's number and its name; a file's first eight pieces
//! (extents) are in its catalog record and any more in the extents-overflow tree. Volumes
//! from Mac OS 8 and 9 are wrapped in an old-style HFS volume, which is looked inside.
//!
//! Hard links are followed, to files (kept in a hidden folder as "iNode<number>") and to
//! folders (Time Machine's backups are made of these), so a backup drive's folders show
//! their files. Names are stored decomposed (an accent as its own character after the
//! letter) and are put back together for showing (Unicode 3.2's rules, as macOS uses).
//!
//! Not shown: names starting with a dot, files the Finder hides, and the Mac's own hidden
//! folders. Not read: files macOS compressed (mostly its own apps' files; they show as
//! empty) and resource forks.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::{BlockDev, DirEntry, FsError, VolumeIo};

pub(super) fn be16(b: &[u8], p: usize) -> u16 {
    b.get(p..p + 2).map_or(0, |s| u16::from_be_bytes([s[0], s[1]]))
}
pub(super) fn be32(b: &[u8], p: usize) -> u32 {
    b.get(p..p + 4).map_or(0, |s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}
pub(super) fn be64(b: &[u8], p: usize) -> u64 {
    (be32(b, p) as u64) << 32 | be32(b, p + 4) as u64
}

pub(super) const ROOT: u32 = 2;
const EXTENTS_FILE: u32 = 3;
const CATALOG_FILE: u32 = 4;
/// Seconds from 1904 (the Mac's epoch) to 1970.
pub(super) const MAC_EPOCH: i64 = 2_082_844_800;

/// Whether these bytes (the volume's bytes 1024 on) start an HFS+ or HFSX volume header,
/// or an old HFS volume with one inside.
pub fn is_hfs(b: &[u8]) -> bool {
    let sig = be16(b, 0);
    let plus = (sig == 0x482B && be16(b, 2) == 4) || (sig == 0x4858 && be16(b, 2) == 5);
    let wrapped = sig == 0x4244 && be16(b, 0x7C) == 0x482B;
    let block = be32(b, 40);
    (plus && block >= 512 && block.is_power_of_two()) || wrapped
}

/// A fork (a file's data): its length and its extents (first allocation block, count).
#[derive(Clone, Default)]
pub(super) struct Fork {
    pub(super) size: u64,
    pub(super) total_blocks: u64,
    pub(super) extents: Vec<(u64, u64)>,
}

pub(super) fn fork_at(b: &[u8], p: usize) -> Fork {
    let mut extents = Vec::new();
    for k in 0..8 {
        let (s, c) = (be32(b, p + 16 + 8 * k) as u64, be32(b, p + 20 + 8 * k) as u64);
        if c > 0 {
            extents.push((s, c));
        }
    }
    Fork { size: be64(b, p), total_blocks: be32(b, p + 12) as u64, extents }
}

/// A B-tree (the catalog or the extents-overflow tree).
pub(super) struct Tree {
    pub(super) fork: Fork,
    pub(super) node_size: usize,
    pub(super) root: u32,
}

pub struct Hfs {
    /// Where the HFS+ volume starts (bytes into the partition: past an HFS wrapper).
    pub(super) base: u64,
    pub(super) block: u64,
    pub(super) catalog: Tree,
    pub(super) extents: Tree,
    /// HFSX with case-sensitive names (compared as they are).
    pub(super) binary: bool,
    /// The hidden folders hard links point into: for files, and for folders.
    file_links: Option<u32>,
    /// The last file's extents (reading a big file a piece at a time).
    pub(super) last: Option<(u32, Fork)>,
    /// A few B-tree nodes kept (catalog or extents, node number).
    pub(super) nodes: Vec<((bool, u32), Vec<u8>)>,
    /// Why Theos won't add files to it (None: it will), worked out when mounted.
    pub(super) refusal: Option<&'static str>,
    /// Files being added a piece at a time (the volume stays marked "not put away").
    pub(super) staging: u32,
}

/// A catalog key: (parent folder, name).
pub(super) fn cat_key(rec: &[u8]) -> (u32, &[u8]) {
    let n = be16(rec, 6) as usize;
    (be32(rec, 2), rec.get(8..8 + 2 * n).unwrap_or(&[]))
}

/// HFS+ name order, Apple's FastUnicodeCompare: each character through the case-folding
/// table of Technote 1150 (so case doesn't matter, NUL sorts after everything, and a few
/// characters are ignored); HFSX with case-sensitive names: code by code.
pub(super) fn name_cmp(a: &[u8], b: &[u8], binary: bool) -> core::cmp::Ordering {
    let units = |s: &[u8]| s.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<u16>>();
    if binary {
        return units(a).cmp(&units(b));
    }
    let x = units(a).into_iter().map(fold).filter(|&u| u != 0);
    let y = units(b).into_iter().map(fold).filter(|&u| u != 0);
    x.cmp(y)
}

/// A character as a case-insensitive HFS+ catalog compares it (0: ignored).
pub(super) fn fold(u: u16) -> u16 {
    match super::hfs_tables::FOLD.binary_search_by_key(&u, |p| p.0) {
        Ok(i) => super::hfs_tables::FOLD[i].1,
        Err(_) => u,
    }
}

/// Two characters put back together as one (a letter and its accent, a Korean syllable's
/// parts), the way Unicode 3.2's NFC does: what a decomposed Mac name is shown as.
fn compose(first: char, second: char) -> Option<char> {
    let (a, b) = (first as u32, second as u32);
    // Hangul by formula: a leading consonant and a vowel, then a trailing consonant.
    if (0x1100..0x1113).contains(&a) && (0x1161..0x1176).contains(&b) {
        return char::from_u32(0xAC00 + ((a - 0x1100) * 21 + (b - 0x1161)) * 28);
    }
    if (0xAC00..=0xD7A3).contains(&a) && (a - 0xAC00) % 28 == 0 && (0x11A8..0x11C3).contains(&b) {
        return char::from_u32(a + (b - 0x11A7));
    }
    if a > 0xFFFF || b > 0xFFFF {
        return None;
    }
    let t = &super::hfs_tables::COMPOSE;
    let i = t.binary_search_by_key(&(a as u16, b as u16), |p| (p.0, p.1)).ok()?;
    char::from_u32(t[i].2 as u32)
}

/// A name from the catalog (UTF-16, big-endian, decomposed) as Theos shows it.
fn name_of(raw: &[u8]) -> String {
    let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
    let mut out = String::new();
    for c in char::decode_utf16(units.iter().copied()) {
        let c = c.unwrap_or('?');
        if let Some(last) = out.chars().next_back() {
            if let Some(k) = compose(last, c) {
                out.pop();
                out.push(k);
                continue;
            }
        }
        // ('/' is allowed in a Mac name, where Theos would read it as a folder.)
        out.push(if c == '/' { ':' } else { c });
    }
    out
}

impl Hfs {
    pub fn mount(dev: &mut dyn BlockDev, start: u64) -> Option<(Hfs, VolumeIo, String, u64)> {
        let mut io = VolumeIo::new(start, dev.block_size());
        let mut vh = vec![0u8; 512];
        io.read_at(dev, 1024, &mut vh).ok()?;
        let mut base = 0u64;
        if be16(&vh, 0) == 0x4244 {
            // An HFS wrapper (Mac OS 8.1 to 9): the HFS+ volume is inside it.
            let (al_size, al_start) = (be32(&vh, 0x14) as u64, be16(&vh, 0x1C) as u64);
            base = al_start * 512 + be16(&vh, 0x7E) as u64 * al_size;
            io.read_at(dev, base + 1024, &mut vh).ok()?;
        }
        let sig = be16(&vh, 0);
        if !(sig == 0x482B || sig == 0x4858) {
            return None;
        }
        let block = be32(&vh, 40) as u64;
        if block < 512 || !block.is_power_of_two() {
            return None;
        }
        let size = be32(&vh, 44) as u64 * block;
        if be32(&vh, 4) & 0x100 == 0 {
            kprintln!("hfs: the volume wasn't put away properly; its newest changes may still be in its journal");
        }
        let empty = Tree { fork: Fork::default(), node_size: 512, root: 0 };
        let mut fs = Hfs { base, block, catalog: Tree { fork: fork_at(&vh, 272), ..empty }, extents: Tree { fork: fork_at(&vh, 192), node_size: 512, root: 0 }, binary: false, file_links: None, last: None, nodes: Vec::new(), refusal: None, staging: 0 };
        // Each tree's header node: its node size and root.
        for cat in [false, true] {
            let fork = if cat { fs.catalog.fork.clone() } else { fs.extents.fork.clone() };
            let head = fs.read_fork(&mut io, dev, &fork, 0, 512).ok()?;
            let (node_size, root) = (be16(&head, 14 + 18) as usize, be32(&head, 14 + 2));
            if !(512..=32768).contains(&node_size) {
                return None;
            }
            if cat {
                fs.catalog.node_size = node_size;
                fs.catalog.root = root;
                // HFSX's catalog says how names compare (0xBC: code by code).
                fs.binary = sig == 0x4858 && head.get(14 + 37) == Some(&0xBC);
            } else {
                fs.extents.node_size = node_size;
                fs.extents.root = root;
            }
        }
        // A catalog in more than eight pieces lists the rest in the extents tree.
        let cat = fs.catalog.fork.clone();
        fs.catalog.fork = fs.full_fork(&mut io, dev, CATALOG_FILE, cat).ok()?;
        // The volume's name is the root folder's, from its thread record.
        let label = fs.thread_name(&mut io, dev, ROOT).unwrap_or_default();
        // The hidden folder file hard links point into.
        let private: Vec<u8> = "\0\0\0\0HFS+ Private Data".encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
        if let Ok(Some(rec)) = fs.lookup(&mut io, dev, ROOT, &private) {
            if be16(&rec, 0) == 1 {
                fs.file_links = Some(be32(&rec, 8));
            }
        }
        Some((fs, io, label, size))
    }

    pub fn root(&self) -> DirEntry {
        DirEntry { name: String::new(), is_dir: true, size: 0, first_cluster: ROOT, contiguous: false, loc: vec![ROOT as u64], mtime: 0 }
    }

    /// Bytes of a fork.
    pub(super) fn read_fork(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, fork: &Fork, at: u64, len: usize) -> Result<Vec<u8>, FsError> {
        let mut out = vec![0u8; len];
        let bs = self.block;
        let end = at + len as u64;
        let mut pos = 0u64;
        for &(start, count) in &fork.extents {
            let (r0, r1) = (pos * bs, (pos + count) * bs);
            pos += count;
            if r1 <= at || r0 >= end {
                continue;
            }
            let (a, z) = (at.max(r0), end.min(r1));
            let piece = self.read_volume(io, dev, start * bs + (a - r0), (z - a) as usize)?;
            out[(a - at) as usize..(z - at) as usize].copy_from_slice(&piece);
        }
        Ok(out)
    }

    fn read_volume(&self, io: &mut VolumeIo, dev: &mut dyn BlockDev, at: u64, len: usize) -> Result<Vec<u8>, FsError> {
        let at = at + self.base;
        let ss = io.sector as u64;
        let first = at / ss;
        let sectors = (at + len as u64).div_ceil(ss) - first;
        let mut buf = vec![0u8; sectors as usize * io.sector];
        io.read_sectors(dev, first, &mut buf)?;
        let skip = (at - first * ss) as usize;
        Ok(buf[skip..skip + len].to_vec())
    }

    /// A node of the catalog (`cat`) or the extents tree.
    pub(super) fn node(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, cat: bool, n: u32) -> Result<Vec<u8>, FsError> {
        if let Some(i) = self.nodes.iter().position(|(k, _)| *k == (cat, n)) {
            let hit = self.nodes.remove(i);
            let data = hit.1.clone();
            self.nodes.push(hit);
            return Ok(data);
        }
        let tree = if cat { &self.catalog } else { &self.extents };
        let size = tree.node_size;
        let fork = tree.fork.clone();
        if (n as u64 + 1) * size as u64 > fork.size.max(fork.total_blocks * self.block) {
            return Err(FsError::Corrupt);
        }
        let data = self.read_fork(io, dev, &fork, n as u64 * size as u64, size)?;
        if self.nodes.len() >= 24 {
            self.nodes.remove(0);
        }
        self.nodes.push(((cat, n), data.clone()));
        Ok(data)
    }

    /// The records of a node: their places in it.
    pub(super) fn records(node: &[u8]) -> Vec<(usize, usize)> {
        let (size, n) = (node.len(), be16(node, 10) as usize);
        let mut offs: Vec<usize> = (0..=n).map(|i| be16(node, size - 2 * (i + 1)) as usize).collect();
        // (The last offset is where free space begins: the end of the last record.)
        let mut out = Vec::new();
        for i in 0..n {
            let (a, z) = (offs[i], offs[i + 1]);
            if a >= 14 && z > a && z <= size {
                out.push((a, z));
            }
        }
        offs.clear();
        out
    }

    /// The leaf record at or after a key: (node, record index). `cmp` compares a record's
    /// key with the one looked for.
    fn seek(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, cat: bool, cmp: &dyn Fn(&[u8]) -> core::cmp::Ordering) -> Result<Option<(u32, usize)>, FsError> {
        use core::cmp::Ordering::*;
        let mut n = if cat { self.catalog.root } else { self.extents.root };
        for _ in 0..16 {
            if n == 0 {
                return Ok(None);
            }
            let node = self.node(io, dev, cat, n)?;
            let recs = Self::records(&node);
            match node[8] as i8 {
                0 => {
                    // An index node: down the last child whose key isn't past the one sought.
                    let mut child = None;
                    for &(a, z) in &recs {
                        let r = &node[a..z];
                        if cmp(r) == Greater && child.is_some() {
                            break;
                        }
                        let klen = be16(r, 0) as usize;
                        child = Some(be32(r, 2 + klen));
                    }
                    n = child.ok_or(FsError::Corrupt)?;
                }
                -1 => {
                    for (i, &(a, z)) in recs.iter().enumerate() {
                        if cmp(&node[a..z]) != Less {
                            return Ok(Some((n, i)));
                        }
                    }
                    // Past this leaf: the first record of the next.
                    let next = be32(&node, 0);
                    return Ok((next != 0).then_some((next, 0)));
                }
                _ => return Err(FsError::Corrupt),
            }
        }
        Err(FsError::Corrupt)
    }

    /// The catalog record of the item called `name` in folder `parent` (its data, past the key).
    pub(super) fn lookup(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, parent: u32, name: &[u8]) -> Result<Option<Vec<u8>>, FsError> {
        let binary = self.binary;
        let cmp = |r: &[u8]| {
            let (p, n) = cat_key(r);
            p.cmp(&parent).then_with(|| name_cmp(n, name, binary))
        };
        let Some((n, i)) = self.seek(io, dev, true, &cmp)? else { return Ok(None) };
        let node = self.node(io, dev, true, n)?;
        let Some(&(a, z)) = Self::records(&node).get(i) else { return Ok(None) };
        let r = &node[a..z];
        if cmp(r) != core::cmp::Ordering::Equal {
            return Ok(None);
        }
        let klen = be16(r, 0) as usize;
        Ok(Some(r[(2 + klen + 1) & !1..].to_vec()))
    }

    /// A folder's own name, from its thread record (key: its number and no name).
    fn thread_name(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, id: u32) -> Result<String, FsError> {
        let rec = self.lookup(io, dev, id, &[])?.ok_or(FsError::Corrupt)?;
        let n = be16(&rec, 8) as usize;
        Ok(name_of(rec.get(10..10 + 2 * n).unwrap_or(&[])))
    }

    /// A fork with the extents beyond its first eight from the extents-overflow tree.
    fn full_fork(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, id: u32, mut fork: Fork) -> Result<Fork, FsError> {
        let mut have: u64 = fork.extents.iter().map(|e| e.1).sum();
        let mut guard = 0;
        while have < fork.total_blocks && guard < 1000 {
            guard += 1;
            let want = have;
            // Key: length, fork (0: data), pad, file number, first block; in the order
            // file number, fork, first block.
            let cmp = move |r: &[u8]| be32(r, 4).cmp(&id).then(r.get(2).copied().unwrap_or(0).cmp(&0u8)).then(be32(r, 8).cmp(&(want as u32)));
            let Some((n, i)) = self.seek(io, dev, false, &cmp)? else { break };
            let node = self.node(io, dev, false, n)?;
            let Some(&(a, z)) = Self::records(&node).get(i) else { break };
            let r = &node[a..z];
            if cmp(r) != core::cmp::Ordering::Equal {
                break;
            }
            let data = &r[2 + be16(r, 0) as usize..];
            let mut added = 0;
            for k in 0..8 {
                let (s, c) = (be32(data, 8 * k) as u64, be32(data, 8 * k + 4) as u64);
                if c > 0 {
                    fork.extents.push((s, c));
                    added += c;
                }
            }
            if added == 0 {
                break;
            }
            have += added;
        }
        if id != EXTENTS_FILE && have < fork.total_blocks {
            kprintln!("hfs: file {} has {} of its {} blocks listed", id, have, fork.total_blocks);
        }
        Ok(fork)
    }

    pub fn list(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, dir: &DirEntry) -> Result<Vec<DirEntry>, FsError> {
        let parent = dir.loc.first().map_or(dir.first_cluster, |&n| n as u32);
        let cmp = |r: &[u8]| {
            let (p, n) = cat_key(r);
            p.cmp(&parent).then(if n.is_empty() { core::cmp::Ordering::Equal } else { core::cmp::Ordering::Greater })
        };
        let Some((mut n, mut i)) = self.seek(io, dev, true, &cmp)? else { return Ok(Vec::new()) };
        let mut out = Vec::new();
        let mut links: Vec<(usize, u32)> = Vec::new();
        'nodes: for _ in 0..1_000_000 {
            let node = self.node(io, dev, true, n)?;
            let recs = Self::records(&node);
            for &(a, z) in recs.iter().skip(i) {
                let r = &node[a..z];
                let (p, raw) = cat_key(r);
                if p != parent {
                    break 'nodes;
                }
                let klen = be16(r, 0) as usize;
                let d = &r[(2 + klen + 1) & !1..];
                let kind = be16(d, 0);
                if kind != 1 && kind != 2 {
                    continue;
                }
                let name = name_of(raw);
                // The Finder's "invisible" flag, dot names, and the Mac's own folders.
                let invisible = be16(d, 56) & 0x4000 != 0;
                if invisible || name.starts_with('.') || name.starts_with('\0') || ["Desktop DB", "Desktop DF", "Icon\r", "TheVolumeSettingsFolder", "Temporary Items", "Network Trash Folder"].contains(&name.as_str()) {
                    continue;
                }
                let mtime = super::ext4::unix_to_fat(be32(d, 16) as i64 - MAC_EPOCH);
                if kind == 1 {
                    let id = be32(d, 8);
                    out.push(DirEntry { name, is_dir: true, size: 0, first_cluster: id, contiguous: false, loc: vec![id as u64], mtime });
                    continue;
                }
                let (ftype, creator, special) = (be32(d, 48), be32(d, 52), be32(d, 44));
                let id = be32(d, 8);
                if ftype == 0x6664_7270 && creator == 0x4D41_4353 {
                    // A hard link to a folder ('fdrp'/'MACS', as Time Machine makes):
                    // the folder's number is in the link.
                    out.push(DirEntry { name, is_dir: true, size: 0, first_cluster: special, contiguous: false, loc: vec![special as u64], mtime });
                    continue;
                }
                let fork = fork_at(d, 88);
                let mut e = DirEntry { name, is_dir: false, size: fork.size, first_cluster: id, contiguous: false, loc: fork_loc(id, &fork), mtime };
                if ftype == 0x686C_6E6B && creator == 0x6866_732B {
                    // A hard link to a file ('hlnk'/'hfs+'): the file is "iNode<n>".
                    links.push((out.len(), special));
                    e.size = 0;
                }
                out.push(e);
            }
            let next = be32(&node, 0);
            if next == 0 {
                break;
            }
            n = next;
            i = 0;
        }
        // Hard links to files: their sizes and pieces from the files they point to.
        if let Some(private) = self.file_links {
            for (k, num) in links {
                let name: Vec<u8> = alloc::format!("iNode{}", num).encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
                if let Ok(Some(d)) = self.lookup(io, dev, private, &name) {
                    if be16(&d, 0) == 2 {
                        let fork = fork_at(&d, 88);
                        out[k].size = fork.size;
                        out[k].loc = fork_loc(be32(&d, 8), &fork);
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn read_part(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, file: &DirEntry, offset: u64, len: usize) -> Result<Vec<u8>, FsError> {
        let (id, fork) = loc_fork(&file.loc).ok_or(FsError::Corrupt)?;
        if offset >= fork.size {
            return Ok(Vec::new());
        }
        let len = len.min((fork.size - offset) as usize);
        let fork = match &self.last {
            Some((n, f)) if *n == id => f.clone(),
            _ => {
                let f = self.full_fork(io, dev, id, fork)?;
                self.last = Some((id, f.clone()));
                f
            }
        };
        self.read_fork(io, dev, &fork, offset, len)
    }

    pub fn read_file(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, file: &DirEntry) -> Result<Vec<u8>, FsError> {
        self.read_part(io, dev, file, 0, file.size as usize)
    }
}

/// A file's data fork kept in its DirEntry: [number, length, total blocks, (start, count)...].
pub(super) fn fork_loc(id: u32, f: &Fork) -> Vec<u64> {
    let mut v = vec![id as u64, f.size, f.total_blocks];
    for &(s, c) in &f.extents {
        v.push(s);
        v.push(c);
    }
    v
}

fn loc_fork(loc: &[u64]) -> Option<(u32, Fork)> {
    if loc.len() < 3 {
        return None;
    }
    let extents = loc[3..].chunks_exact(2).map(|c| (c[0], c[1])).collect();
    Some((loc[0] as u32, Fork { size: loc[1], total_blocks: loc[2], extents }))
}
