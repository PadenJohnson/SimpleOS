//! ISO 9660, the file system of CDs and DVDs (and of .iso files), with Joliet's long names
//! (as Windows writes them) and Rock Ridge's (as Linux does). Read only.
//!
//! A DVD-Video disc keeps each film in pieces of at most 1 GB (VIDEO_TS/VTS_01_1.VOB,
//! VTS_01_2.VOB, ...) laid one after another on the disc; the top folder also shows each
//! film whole, as one file ("Title 1.vob"), so Videos can play it from start to end.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::{BlockDev, DirEntry, FsError, VolumeIo};

const SECTOR: u64 = 2048;

pub struct Iso {
    root: DirEntry,
    /// The names are Joliet's (UCS-2), not the 8.3 ones.
    joliet: bool,
    /// Rock Ridge names: how many bytes of system use to skip in each record (SUSP "SP").
    rock_ridge: Option<usize>,
    /// Show DVD films whole ("Title 1.vob"); not on copy-protected discs.
    pub titles: bool,
    /// Read ahead: the sectors read last (from this sector), as players read a little at a
    /// time and every command to a disc drive takes a while.
    ahead: Option<(u64, Vec<u8>)>,
}

/// How much is read ahead at a time.
const AHEAD: u64 = 512 * 1024;

fn le32(b: &[u8], p: usize) -> u32 {
    u32::from_le_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]])
}

/// Whether the volume starting at device block `start` is ISO 9660.
pub fn is_iso(dev: &mut dyn BlockDev, start: u64) -> bool {
    let bs = dev.block_size() as u64;
    if bs > SECTOR || SECTOR % bs != 0 {
        return false;
    }
    let mut b = vec![0u8; SECTOR as usize];
    dev.read_blocks(start + 16 * SECTOR / bs, &mut b).is_ok() && &b[1..6] == b"CD001"
}

/// A directory record into an entry. `joliet`: names in UCS-2.
fn record(r: &[u8], joliet: bool, rr: Option<usize>) -> Option<(DirEntry, bool)> {
    let len = r[0] as usize;
    if len < 34 || len > r.len() {
        return None;
    }
    let extent = le32(r, 2);
    let size = le32(r, 10) as u64;
    let flags = r[25];
    let nlen = r[32] as usize;
    let raw = r.get(33..33 + nlen)?;
    if nlen == 1 && (raw[0] == 0 || raw[0] == 1) {
        return None; // "." and ".."
    }
    let mut name = if joliet {
        let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(raw).into_owned()
    };
    // Rock Ridge: an "NM" entry in the system use area has the real name.
    if let Some(skip) = rr {
        let mut p = 33 + nlen + (1 - nlen % 2) + skip;
        let mut nm = String::new();
        while p + 4 <= len {
            let (sig, l) = (&r[p..p + 2], r[p + 2] as usize);
            if l < 4 || p + l > len {
                break;
            }
            if sig == b"NM" && l > 5 {
                nm.push_str(&String::from_utf8_lossy(&r[p + 5..p + l]));
            }
            p += l;
        }
        if !nm.is_empty() {
            name = nm;
        }
    }
    // "README.TXT;1" -> "README.TXT", "FOLDER." -> "FOLDER".
    if let Some(k) = name.rfind(';') {
        name.truncate(k);
    }
    if name.ends_with('.') {
        name.pop();
    }
    let d = &r[18..25];
    let year = 1900 + d[0] as u32;
    let mtime = if year >= 1980 { (year - 1980) << 25 | (d[1] as u32) << 21 | (d[2] as u32) << 16 | (d[3] as u32) << 11 | (d[4] as u32) << 5 | d[5] as u32 / 2 } else { 0 };
    let is_dir = flags & 2 != 0;
    let entry = DirEntry { name, is_dir, size, first_cluster: extent, contiguous: true, loc: Vec::new(), mtime };
    // Hidden entries (flag 1) are shown like any other; "more extents follow" (flag 0x80):
    Some((entry, flags & 0x80 != 0))
}

impl Iso {
    /// Mount: (file system, sector access, label, size in bytes).
    pub fn mount(dev: &mut dyn BlockDev, start: u64) -> Option<(Iso, VolumeIo, String, u64)> {
        let mut io = VolumeIo::new(start, SECTOR as usize);
        let mut primary: Option<(DirEntry, String, u64)> = None;
        let mut joliet: Option<(DirEntry, String)> = None;
        for s in 16..64u64 {
            let d = io.sector(dev, s).ok()?.to_vec();
            if &d[1..6] != b"CD001" {
                break;
            }
            match d[0] {
                1 if primary.is_none() => {
                    let root = root_of(&d[156..190]);
                    let label = String::from(String::from_utf8_lossy(&d[40..72]).trim());
                    primary = Some((root, label, le32(&d, 80) as u64 * SECTOR));
                }
                2 if matches!(&d[88..91], b"%/@" | b"%/C" | b"%/E") => {
                    let units: Vec<u16> = d[40..72].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                    joliet = Some((root_of(&d[156..190]), String::from(String::from_utf16_lossy(&units).trim())));
                }
                255 => break,
                _ => {}
            }
        }
        let (proot, plabel, size) = primary?;
        let mut iso = Iso { root: proot, joliet: false, rock_ridge: None, titles: true, ahead: None };
        let mut label = plabel;
        if let Some((jroot, jlabel)) = joliet {
            iso.root = jroot;
            iso.joliet = true;
            if !jlabel.is_empty() {
                label = jlabel;
            }
        } else {
            // Rock Ridge announces itself in the root's "." record ("SP" entry).
            let mut first = vec![0u8; SECTOR as usize];
            if io.read_at(dev, iso.root.first_cluster as u64 * SECTOR, &mut first).is_ok() {
                let len = first[0] as usize;
                if len >= 34 + 7 && &first[34..36] == b"SP" && first[38] == 0xBE && first[39] == 0xEF {
                    iso.rock_ridge = Some(first[40] as usize);
                }
            }
        }
        kprintln!("iso: \"{}\", {} MB{}", label, size >> 20, if iso.joliet { ", Joliet names" } else if iso.rock_ridge.is_some() { ", Rock Ridge names" } else { "" });
        Some((iso, io, label, size))
    }

    pub fn root(&self) -> DirEntry {
        self.root.clone()
    }

    pub fn list(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, dir: &DirEntry) -> Result<Vec<DirEntry>, FsError> {
        let mut out: Vec<DirEntry> = Vec::new();
        let sectors = dir.size.div_ceil(SECTOR).min(4096);
        let mut more = false;
        for s in 0..sectors {
            let d = io.sector(dev, dir.first_cluster as u64 + s)?.to_vec();
            let mut p = 0;
            while p < d.len() && d[p] != 0 {
                let len = d[p] as usize;
                if p + len > d.len() {
                    break;
                }
                if let Some((e, next_more)) = record(&d[p..p + len], self.joliet, self.rock_ridge) {
                    // A file in several extents (over 4 GB): one entry, all its sizes added.
                    match out.last_mut() {
                        Some(last) if more && last.name == e.name => last.size += e.size,
                        _ => out.push(e),
                    }
                    more = next_more;
                }
                p += len;
            }
        }
        if dir.first_cluster == self.root.first_cluster && self.titles {
            self.add_dvd_titles(io, dev, &mut out);
        }
        Ok(out)
    }

    /// A DVD-Video disc's films, each as one file made of its VOB pieces (when they lie one
    /// after another, as DVD-Video requires).
    fn add_dvd_titles(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, top: &mut Vec<DirEntry>) {
        let Some(vts) = top.iter().find(|e| e.is_dir && e.name.eq_ignore_ascii_case("VIDEO_TS")).cloned() else { return };
        let Ok(files) = self.list(io, dev, &vts) else { return };
        for t in 1..=99u32 {
            let mut first: Option<DirEntry> = None;
            let mut next_lba = 0u64;
            for part in 1..=9 {
                let want = format!("VTS_{:02}_{}.VOB", t, part);
                let Some(f) = files.iter().find(|f| f.name.eq_ignore_ascii_case(&want)) else { break };
                match &mut first {
                    None => {
                        next_lba = f.first_cluster as u64 + f.size.div_ceil(SECTOR);
                        first = Some(f.clone());
                    }
                    Some(whole) if f.first_cluster as u64 == next_lba => {
                        whole.size += f.size;
                        next_lba = f.first_cluster as u64 + f.size.div_ceil(SECTOR);
                    }
                    Some(_) => break,
                }
            }
            if let Some(mut whole) = first {
                // Menus and short extras are left as they are; films are minutes long.
                if whole.size >= 20 << 20 {
                    whole.name = format!("Title {}.vob", t);
                    top.push(whole);
                }
            }
        }
    }

    pub fn read_part(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, file: &DirEntry, offset: u64, len: usize) -> Result<Vec<u8>, FsError> {
        if offset >= file.size {
            return Ok(Vec::new());
        }
        let len = (len as u64).min(file.size - offset) as usize;
        let at = file.first_cluster as u64 * SECTOR + offset;
        let end = at + len as u64;
        // Already read?
        if let Some((first, buf)) = &self.ahead {
            let s = first * SECTOR;
            if at >= s && end <= s + buf.len() as u64 {
                return Ok(buf[(at - s) as usize..(end - s) as usize].to_vec());
            }
        }
        // Read from here to a little further on (not past the file's end).
        let file_end = file.first_cluster as u64 * SECTOR + file.size;
        let first = at / SECTOR;
        let last = end.max((at + AHEAD).min(file_end)).div_ceil(SECTOR);
        let n = (last - first) as usize;
        let mut buf = vec![0u8; n * SECTOR as usize];
        let mut done = 0;
        while done < n {
            let k = (n - done).min(32);
            io.read_sectors(dev, first + done as u64, &mut buf[done * SECTOR as usize..(done + k) * SECTOR as usize])?;
            done += k;
        }
        let s = first * SECTOR;
        let out = buf[(at - s) as usize..(end - s) as usize].to_vec();
        if n as u64 * SECTOR <= 4 * AHEAD {
            self.ahead = Some((first, buf));
        }
        Ok(out)
    }

    pub fn read_file(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, file: &DirEntry) -> Result<Vec<u8>, FsError> {
        self.read_part(io, dev, file, 0, file.size as usize)
    }
}

/// The root directory's record from a volume descriptor (its name is a single 0 byte, which
/// `record` takes for ".").
fn root_of(r: &[u8]) -> DirEntry {
    DirEntry { name: String::new(), is_dir: true, size: le32(r, 10) as u64, first_cluster: le32(r, 2), contiguous: true, loc: Vec::new(), mtime: 0 }
}
