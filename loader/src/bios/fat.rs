//! Reading files from a FAT32 (or FAT16) boot partition, sector by sector through the BIOS:
//! the settings, the kernel and the photos shown while Theos starts. Long file names are
//! matched (ignoring case), as are 8.3 ones.

use alloc::vec::Vec;

/// Something sectors can be read from (512 bytes each).
pub trait Disk {
    /// `count` sectors from `lba` into `dst`; false if the disk wouldn't.
    fn read(&mut self, lba: u64, count: u32, dst: *mut u8) -> bool;
}

pub struct Fat {
    spc: u32,
    fat_lba: u64,
    data_lba: u64,
    /// FAT16: the root folder's fixed place (sector, sectors); FAT32: its first cluster.
    root16: Option<(u64, u32)>,
    root_cluster: u32,
    fat32: bool,
    /// One sector of the FAT, kept (which one, its bytes).
    cache: (u64, [u8; 512]),
}

/// A file or folder: its first cluster, size and whether it's a folder.
#[derive(Clone, Copy)]
pub struct Entry {
    pub cluster: u32,
    pub size: u32,
    pub dir: bool,
}

fn rd16(b: &[u8], o: usize) -> u32 {
    u16::from_le_bytes([b[o], b[o + 1]]) as u32
}
fn rd32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

impl Fat {
    /// The FAT volume starting at sector `lba`, if it is one.
    pub fn mount(disk: &mut dyn Disk, lba: u64) -> Option<Fat> {
        let mut b = [0u8; 512];
        if !disk.read(lba, 1, b.as_mut_ptr()) || b[510] != 0x55 || b[511] != 0xAA {
            return None;
        }
        let bps = rd16(&b, 11);
        let spc = b[13] as u32;
        let reserved = rd16(&b, 14);
        let fats = b[16] as u32;
        let root_entries = rd16(&b, 17);
        let total = if rd16(&b, 19) != 0 { rd16(&b, 19) } else { rd32(&b, 32) };
        let fat_size = if rd16(&b, 22) != 0 { rd16(&b, 22) } else { rd32(&b, 36) };
        if bps != 512 || spc == 0 || fats == 0 || fat_size == 0 {
            return None;
        }
        let root_sectors = (root_entries * 32 + 511) / 512;
        let data = reserved + fats * fat_size + root_sectors;
        let clusters = total.saturating_sub(data) / spc;
        // FAT12 (under 4085 clusters) isn't a boot partition Theos makes.
        if clusters < 4085 {
            return None;
        }
        let fat32 = clusters >= 65525;
        Some(Fat {
            spc,
            fat_lba: lba + reserved as u64,
            data_lba: lba + data as u64,
            root16: (!fat32).then(|| (lba + (reserved + fats * fat_size) as u64, root_sectors)),
            root_cluster: if fat32 { rd32(&b, 44) } else { 0 },
            fat32,
            cache: (u64::MAX, [0; 512]),
        })
    }

    fn next(&mut self, disk: &mut dyn Disk, c: u32) -> Option<u32> {
        let (per, size) = if self.fat32 { (128, 4) } else { (256, 2) };
        let sector = self.fat_lba + (c / per) as u64;
        if self.cache.0 != sector {
            if !disk.read(sector, 1, self.cache.1.as_mut_ptr()) {
                return None;
            }
            self.cache.0 = sector;
        }
        let o = ((c % per) * size) as usize;
        let v = if self.fat32 { rd32(&self.cache.1, o) & 0x0FFF_FFFF } else { rd16(&self.cache.1, o) };
        let end = if self.fat32 { 0x0FFF_FFF7 } else { 0xFFF7 };
        (v >= 2 && v < end).then_some(v)
    }

    fn cluster_lba(&self, c: u32) -> u64 {
        self.data_lba + (c as u64 - 2) * self.spc as u64
    }

    /// A folder's sectors, a cluster (or the FAT16 root) at a time.
    fn dir_sectors(&mut self, disk: &mut dyn Disk, dir: Option<u32>) -> Vec<(u64, u32)> {
        let mut runs = Vec::new();
        match (dir, self.root16) {
            (None, Some(r)) => runs.push(r),
            _ => {
                let mut c = dir.unwrap_or(self.root_cluster);
                for _ in 0..65536 {
                    runs.push((self.cluster_lba(c), self.spc));
                    match self.next(disk, c) {
                        Some(n) => c = n,
                        None => break,
                    }
                }
            }
        }
        runs
    }

    /// `name` in folder `dir` (None: the root).
    fn find_in(&mut self, disk: &mut dyn Disk, dir: Option<u32>, name: &str) -> Option<Entry> {
        let mut lfn: Vec<u16> = Vec::new();
        let mut sector = [0u8; 512];
        for (lba, n) in self.dir_sectors(disk, dir) {
            for s in 0..n as u64 {
                if !disk.read(lba + s, 1, sector.as_mut_ptr()) {
                    return None;
                }
                for e in sector.chunks_exact(32) {
                    match e[0] {
                        0 => return None,
                        0xE5 => {
                            lfn.clear();
                            continue;
                        }
                        _ => {}
                    }
                    if e[11] == 0x0F {
                        // A long name's part: 13 UTF-16 characters, the last part first.
                        let ord = (e[0] & 0x1F) as usize;
                        if e[0] & 0x40 != 0 {
                            lfn.clear();
                            lfn.resize(ord * 13, 0xFFFF);
                        }
                        if ord >= 1 && ord * 13 <= lfn.len() {
                            let at = (ord - 1) * 13;
                            for (k, o) in [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30].iter().enumerate() {
                                lfn[at + k] = rd16(e, *o) as u16;
                            }
                        }
                        continue;
                    }
                    if e[11] & 0x08 != 0 {
                        lfn.clear();
                        continue;
                    }
                    let long: Vec<u16> = lfn.iter().copied().take_while(|&c| c != 0 && c != 0xFFFF).collect();
                    lfn.clear();
                    if same_long(&long, name) || same_short(&e[..11], name) {
                        let hi = if self.fat32 { rd16(e, 20) << 16 } else { 0 };
                        return Some(Entry { cluster: hi | rd16(e, 26), size: rd32(e, 28), dir: e[11] & 0x10 != 0 });
                    }
                }
            }
        }
        None
    }

    /// A file by its path ("/boot/kernel").
    pub fn find(&mut self, disk: &mut dyn Disk, path: &str) -> Option<Entry> {
        let mut dir: Option<u32> = None;
        let mut found = None;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            if found.is_some_and(|e: Entry| !e.dir) {
                return None;
            }
            let e = self.find_in(disk, dir, part)?;
            dir = Some(e.cluster).filter(|&c| c != 0);
            found = Some(e);
        }
        found.filter(|e| !e.dir)
    }

    /// A file's bytes into `dst` (room for its size rounded up to whole sectors).
    pub fn read(&mut self, disk: &mut dyn Disk, e: Entry, dst: *mut u8) -> bool {
        let csize = self.spc as u64 * 512;
        let mut left = e.size as u64;
        let mut c = e.cluster;
        let mut at = dst;
        while left > 0 {
            if c < 2 {
                return false;
            }
            // A run of clusters one after another on the disk: read together.
            let first = c;
            let mut n = 1u64;
            let mut next = None;
            while n * csize < left {
                match self.next(disk, c) {
                    Some(x) if x == c + 1 => {
                        c = x;
                        n += 1;
                    }
                    other => {
                        next = other;
                        break;
                    }
                }
            }
            let bytes = (n * csize).min(left);
            if !disk.read(self.cluster_lba(first), ((bytes + 511) / 512) as u32, at) {
                return false;
            }
            at = unsafe { at.add(bytes as usize) };
            left -= bytes;
            if left > 0 {
                match next {
                    Some(x) => c = x,
                    None => return false,
                }
            }
        }
        true
    }
}

fn same_long(long: &[u16], name: &str) -> bool {
    let name: Vec<char> = name.chars().collect();
    !long.is_empty() && long.len() == name.len() && long.iter().zip(&name).all(|(&a, b)| char::from_u32(a as u32).is_some_and(|a| a.eq_ignore_ascii_case(b)))
}

/// "KERNEL     " / "THEOS   CON" against "kernel" / "theos.conf".
fn same_short(short: &[u8], name: &str) -> bool {
    let (base, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    if base.len() > 8 || ext.len() > 3 || base.is_empty() {
        return false;
    }
    let mut want = [b' '; 11];
    want[..base.len()].copy_from_slice(base.as_bytes());
    want[8..8 + ext.len()].copy_from_slice(ext.as_bytes());
    want.iter().zip(short).all(|(a, b)| a.eq_ignore_ascii_case(b))
}
