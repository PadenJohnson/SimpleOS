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
//!   On a Windows (NTFS) drive deleted files come back from its file table first (below), and
//!   its free space is then searched the same way.
//!
//! A deleted file in pieces (a card that was nearly full when it was written): on exFAT its
//! chain of clusters is often still recorded, and is followed; on FAT the chain is wiped, so
//! its pieces are taken to be the next free clusters (skipping the ones files written since
//! are using), and kept only if the file's own structure ends where its size says.
//!
//! Raw camera files are searched for too: the TIFF-based ones (Canon CR2, Nikon NEF, Sony
//! ARW, Pentax PEF, Olympus ORF, Panasonic RW2, DNG) end where the furthest piece of data their
//! directories point to ends; Fujifilm's RAF says where its parts are in its header; Canon's
//! CR3 is made of boxes like an MP4.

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

/// Undo an NTFS record's "fixups" (the last two bytes of each 512 were swapped for a check
/// value when it was written). False if a check value is wrong (a half-written record).
fn ntfs_fixup(b: &mut [u8]) -> bool {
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

/// An NTFS run list (from an attribute): pieces as (first file cluster, count, where on the
/// volume; a hole has none).
fn ntfs_runs(b: &[u8]) -> Vec<(u64, u64, Option<u64>)> {
    let mut out = Vec::new();
    let (mut p, mut vcn, mut lcn) = (0usize, 0u64, 0i64);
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

/// A photo or video found: its name, and where it is on the drive (its pieces: byte offset
/// and length, in order).
#[derive(Clone, Debug)]
pub struct Found {
    pub name: String,
    pub parts: Vec<(u64, u64)>,
    pub len: u64,
    pub video: bool,
    /// A deleted file (name and size from its folder entry), or found by searching.
    pub deleted: bool,
}

impl Found {
    /// Where bytes `offset` to `offset + n` of the file are on the drive.
    pub fn place(&self, offset: u64, n: u64) -> Vec<(u64, u64)> {
        let mut out = Vec::new();
        let (mut pos, end) = (0u64, offset + n);
        for &(at, len) in &self.parts {
            let (a, z) = (offset.max(pos), end.min(pos + len));
            if a < z {
                out.push((at + (a - pos), z - a));
            }
            pos += len;
        }
        out
    }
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
            b"crx " => ("cr3", false),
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
    // Raw camera files (the exact kind is told from inside them: see `tiff_length`).
    if &b[0..4] == b"II*\0" || &b[0..4] == b"MM\0*" || &b[0..4] == b"IIRO" || &b[0..4] == b"IIRS" || &b[0..4] == b"MMOR" || &b[0..4] == b"IIU\0" {
        // (The first directory follows the header closely in every camera's file.)
        let first = if b[0] == b'I' { le32(b, 4) } else { be32(b, 4) };
        if (8..=4096).contains(&first) {
            return Some(("tif", false));
        }
    }
    if &b[0..16] == b"FUJIFILMCCD-RAW " {
        return Some(("raf", false));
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

/// Reading a file's bytes in order from its pieces on the drive, a megabyte at a time.
struct Reader<'a> {
    dev: &'a mut dyn BlockDev,
    /// Its pieces (byte offset on the drive, length).
    parts: Vec<(u64, u64)>,
    buf: Vec<u8>,
    buf_at: u64,
}

impl Reader<'_> {
    fn byte(&mut self, off: u64) -> Option<u8> {
        if off < self.buf_at || off >= self.buf_at + self.buf.len() as u64 {
            let bs = self.dev.block_size() as u64;
            // The piece `off` is in, and how much of it is left from there.
            let mut pos = 0u64;
            let (mut abs, mut left) = (0, 0);
            for &(at, len) in &self.parts {
                if off < pos + len {
                    abs = at + (off - pos);
                    left = len - (off - pos);
                    break;
                }
                pos += len;
            }
            if left == 0 {
                return None;
            }
            // Whole blocks from the block `abs` is in.
            let first = abs / bs;
            let skip = abs - first * bs;
            let want = (skip + left.min(1 << 20)).div_ceil(bs);
            let mut b = vec![0u8; (want * bs) as usize];
            self.dev.read_blocks(first, &mut b).ok()?;
            b.truncate((skip + left.min(1 << 20)) as usize);
            b.drain(..skip as usize);
            self.buf_at = off;
            self.buf = b;
        }
        self.buf.get((off - self.buf_at) as usize).copied()
    }

    fn u16_at(&mut self, off: u64, le: bool) -> Option<u64> {
        let [a, b] = self.bytes::<2>(off)?;
        Some(if le { u16::from_le_bytes([a, b]) } else { u16::from_be_bytes([a, b]) } as u64)
    }

    fn u32_at(&mut self, off: u64, le: bool) -> Option<u64> {
        let b = self.bytes::<4>(off)?;
        Some(if le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) } as u64)
    }

    fn bytes<const N: usize>(&mut self, off: u64) -> Option<[u8; N]> {
        let mut out = [0u8; N];
        for (k, o) in out.iter_mut().enumerate() {
            *o = self.byte(off + k as u64)?;
        }
        Some(out)
    }
}

/// A TIFF-based raw file's length (the end of the furthest piece of data its directories
/// point to: the raw picture's strips or tiles, previews, maker notes) and its kind, told by
/// its maker or a DNG tag.
fn tiff_length(r: &mut Reader, limit: u64) -> Option<(u64, &'static str)> {
    let h = r.bytes::<16>(0)?;
    let le = h[0] == b'I';
    let kind_by_magic = match &h[0..4] {
        b"IIRO" | b"IIRS" | b"MMOR" => Some("orf"),
        b"IIU\0" => Some("rw2"),
        _ if &h[8..10] == b"CR" => Some("cr2"),
        _ => None,
    };
    let mut end = 8u64;
    let mut make = Vec::new();
    let mut dng = false;
    // Panasonic: the sensor's size and the raw data's compression (its length isn't kept).
    let (mut width, mut height, mut pana) = (0u64, 0u64, 0u64);
    // Directories still to read: (offset, base that offsets in it count from, its chain).
    let mut todo = vec![(r.u32_at(4, le)?, 0u64, true)];
    let mut seen = Vec::new();
    while let Some((off, base, chain)) = todo.pop() {
        let at = base + off;
        if off < 8 || at >= limit || seen.contains(&at) || seen.len() > 64 {
            continue;
        }
        seen.push(at);
        let n = r.u16_at(at, le)?;
        if n == 0 || n > 1000 {
            continue;
        }
        end = end.max(at + 2 + 12 * n + 4);
        let mut offsets: [(Vec<u64>, Vec<u64>); 3] = Default::default();
        for i in 0..n {
            let e = at + 2 + 12 * i;
            let (tag, typ, count) = (r.u16_at(e, le)?, r.u16_at(e + 2, le)?, r.u32_at(e + 4, le)?);
            let unit = match typ {
                1 | 2 | 6 | 7 => 1,
                3 | 8 => 2,
                4 | 9 | 11 | 13 => 4,
                5 | 10 | 12 => 8,
                _ => continue,
            };
            let size = count.saturating_mul(unit);
            let data = if size <= 4 { e + 8 } else { base + r.u32_at(e + 8, le)? };
            if size > 4 && data + size <= limit {
                end = end.max(data + size);
            }
            let values = |r: &mut Reader| -> Vec<u64> {
                (0..count.min(4096)).filter_map(|k| if unit == 2 { r.u16_at(data + 2 * k, le) } else { r.u32_at(data + 4 * k, le) }).collect()
            };
            let canon = make.len() >= 5 && make[..5].eq_ignore_ascii_case(b"CANON");
            match tag {
                0x010F => make = (0..count.min(32)).filter_map(|k| r.byte(data + k)).collect(),
                0xC612 => dng = true,
                0x0002 if kind_by_magic == Some("rw2") => width = values(r).first().copied().unwrap_or(0),
                0x0003 if kind_by_magic == Some("rw2") => height = values(r).first().copied().unwrap_or(0),
                0x000B if kind_by_magic == Some("rw2") => pana = values(r).first().copied().unwrap_or(0),
                // Canon's "original decision data" (an image-verification record at the end of
                // the file, found from its maker note): 32 bytes and 32 for each record.
                0x0083 if canon && base == 0 && !chain => {
                    if let Some(odd) = values(r).first().copied() {
                        if odd > 8 && r.u32_at(odd, le) == Some(0xFFFF_FFFF) {
                            if let Some(n) = r.u32_at(odd + 28, le).filter(|&n| n < 64) {
                                end = end.max(odd + 32 + 32 * n);
                            }
                        }
                    }
                }
                0x0111 | 0x0118 => offsets[0].0 = values(r),
                0x0117 => offsets[0].1 = values(r),
                0x0144 => offsets[1].0 = values(r),
                0x0145 => offsets[1].1 = values(r),
                0x0201 => offsets[2].0 = values(r),
                0x0202 => offsets[2].1 = values(r),
                0x014A | 0x8769 => {
                    for v in values(r) {
                        todo.push((v, base, false));
                    }
                }
                // Canon's maker note is a directory whose offsets count from the file's start.
                0x927C if canon && size > 18 => todo.push((data, 0, false)),
                // A maker note with its own TIFF header (Nikon's, Olympus's): its directories'
                // offsets count from that header.
                0x927C if size > 18 => {
                    let head: Vec<u8> = (0..18).filter_map(|k| r.byte(data + k)).collect();
                    for skip in [10u64, 12, 8, 0] {
                        let t = &head[skip as usize..(skip as usize + 4).min(head.len())];
                        if t == b"II*\0" || t == b"MM\0*" || t == b"II\x03\0" {
                            let tle = t[0] == b'I';
                            if let Some(first) = r.u32_at(data + skip + 4, tle) {
                                if tle == le {
                                    todo.push((first, data + skip, false));
                                }
                            }
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        for (k, (offs, counts)) in offsets.iter().enumerate() {
            for (o, c) in offs.iter().zip(counts.iter()) {
                // (Panasonic's compressed raw data: the count is what it would be uncompressed.)
                let fixed = k == 0 && kind_by_magic == Some("rw2") && pana == 34316;
                if *c > 0 && base + o + c <= limit && !fixed {
                    end = end.max(base + o + c);
                } else if fixed && width > 0 && height > 0 && *o < limit {
                    // Panasonic's compression is fixed: 14 pixels in 16 bytes, in 16 KiB blocks.
                    let n = (width * height).div_ceil(14) * 16;
                    let n = n.div_ceil(0x4000) * 0x4000;
                    if base + o + n <= limit {
                        end = end.max(base + o + n);
                    }
                }
            }
        }
        if chain {
            if let Some(next) = r.u32_at(at + 2 + 12 * n, le) {
                todo.push((next, base, true));
            }
        }
    }
    let make = String::from_utf8_lossy(&make).to_ascii_uppercase();
    let kind = kind_by_magic.unwrap_or(if dng {
        "dng"
    } else if make.starts_with("NIKON") {
        "nef"
    } else if make.starts_with("SONY") {
        "arw"
    } else if make.starts_with("PENTAX") || make.starts_with("RICOH") {
        "pef"
    } else if make.starts_with("SAMSUNG") {
        "srw"
    } else if make.starts_with("CANON") {
        "cr2"
    } else {
        "tif"
    });
    (end > 8).then_some((end, kind))
}

/// Where a file found by searching ends (its length), from its own structure, and what it
/// is (a raw file's kind is told from inside it); None if its end isn't there.
fn length(r: &mut Reader, ext: &'static str, limit: u64) -> Option<(u64, &'static str)> {
    match ext {
        "tif" => tiff_length(r, limit),
        "raf" => {
            // Big-endian offsets and lengths: the preview JPEG, the raw data's header, the
            // raw data.
            let mut end = 0;
            for k in 0..3 {
                let (o, n) = (r.u32_at(84 + 8 * k, false)?, r.u32_at(88 + 8 * k, false)?);
                if o + n <= limit {
                    end = end.max(o + n);
                }
            }
            (end > 108).then_some((end, "raf"))
        }
        _ => length_of(r, ext, limit).map(|n| (n, ext)),
    }
}

fn length_of(r: &mut Reader, ext: &str, limit: u64) -> Option<u64> {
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
        "mp4" | "mov" | "3gp" | "heic" | "cr3" => {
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

/// What the file at byte `at` of `dev` is and how long, as the search would find it (for
/// `tools/cdtest`).
#[allow(dead_code)]
pub fn identify(dev: &mut dyn BlockDev, at: u64, limit: u64) -> Option<(u64, &'static str)> {
    let mut r = Reader { dev, parts: vec![(at, limit)], buf: Vec::new(), buf_at: 0 };
    let head = r.bytes::<16>(0)?;
    let (ext, _) = signature(&head)?;
    length(&mut r, ext, limit)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Fat12,
    Fat16,
    Fat32,
    ExFat,
    /// Windows' NTFS: deleted files are brought back from the Master File Table, and its
    /// free space is searched like a card's.
    Ntfs,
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
    /// exFAT's allocation bitmap, or NTFS's $Bitmap (a bit per cluster, set = in use).
    bitmap: Vec<u8>,
    /// NTFS: the Master File Table's pieces (first cluster, count, where; a hole has none),
    /// and the size of one record.
    mft: Vec<(u64, u64, Option<u64>)>,
    rec: u64,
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
        let mut s = Scan { kind: Kind::Raw, start: start * bs, len: blocks * bs, cluster: 512, heap: 0, root: (0, 0), root_cluster: 0, clusters: blocks * bs / 512, fat: Vec::new(), bitmap: Vec::new(), mft: Vec::new(), rec: 0, found: Vec::new(), claimed: Vec::new(), next: 0, photos: 0, videos: 0, names: 0, done: false };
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
        if &b[3..11] == b"NTFS    " {
            return self.ntfs_setup(dev, b);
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

    /// NTFS: read the Master File Table's own pieces and the cluster $Bitmap, so deleted
    /// files can be found. (Solon only reads the drive, here as everywhere.)
    fn ntfs_setup(&mut self, dev: &mut dyn BlockDev, b: &[u8]) -> Result<(), FsError> {
        let bps = le16(b, 11) as u64;
        let spc = b[13];
        // A huge cluster is stored as a negative power of two (2^(256-x)); usually it's 8.
        let spc = if spc < 0x80 { spc as u64 } else { 1u64 << (0u8.wrapping_sub(spc)) };
        self.cluster = bps * spc;
        if !(256..=(1 << 20)).contains(&self.cluster) {
            return Err(FsError::Corrupt);
        }
        self.clusters = le64(b, 0x28) * bps / self.cluster;
        self.kind = Kind::Ntfs;
        let rr = b[0x40] as i8;
        self.rec = if rr > 0 { rr as u64 * self.cluster } else { 1u64 << (-(rr as i32)) };
        if !(256..=(1 << 20)).contains(&self.rec) {
            return Err(FsError::Corrupt);
        }
        // Record 0 is the $MFT itself, at a place the boot sector gives; its $DATA says where
        // the rest of the table is (the table can be in pieces).
        let mut r0 = self.read(dev, le64(b, 0x30) * self.cluster, self.rec as usize)?;
        if &r0[..4] != b"FILE" || !ntfs_fixup(&mut r0) {
            return Err(FsError::Corrupt);
        }
        let a = self.ntfs_attr(&r0, 0x80).ok_or(FsError::Corrupt)?;
        self.mft = ntfs_runs(&r0[a + le16(&r0, a + 0x20) as usize..]);
        if self.mft.is_empty() {
            return Err(FsError::Corrupt);
        }
        // $Bitmap (record 6): a bit per cluster, set when the cluster is in use.
        let r6 = self.read_record(dev, 6).ok_or(FsError::Corrupt)?;
        let a = self.ntfs_attr(&r6, 0x80).ok_or(FsError::Corrupt)?;
        let runs = ntfs_runs(&r6[a + le16(&r6, a + 0x20) as usize..]);
        let size = le64(&r6, a + 0x30).min(self.clusters.div_ceil(8)) as usize;
        self.bitmap = self.read_run_bytes(dev, &runs, 0, size)?;
        Ok(())
    }

    /// Bytes `at..at+len` of something stored in NTFS runs (a hole reads as zeros).
    fn read_run_bytes(&self, dev: &mut dyn BlockDev, runs: &[(u64, u64, Option<u64>)], at: u64, len: usize) -> Result<Vec<u8>, FsError> {
        let mut out = vec![0u8; len];
        let end = at + len as u64;
        for &(vcn, count, lcn) in runs {
            let (r0, r1) = (vcn * self.cluster, (vcn + count) * self.cluster);
            if r1 <= at || r0 >= end {
                continue;
            }
            let (a, z) = (at.max(r0), end.min(r1));
            if let Some(lcn) = lcn {
                let piece = self.read(dev, lcn * self.cluster + (a - r0), (z - a) as usize)?;
                out[(a - at) as usize..(z - at) as usize].copy_from_slice(&piece);
            }
        }
        Ok(out)
    }

    /// One MFT record, read through the table's pieces, with its fixups undone.
    fn read_record(&self, dev: &mut dyn BlockDev, n: u64) -> Option<Vec<u8>> {
        let mut r = self.read_run_bytes(dev, &self.mft, n * self.rec, self.rec as usize).ok()?;
        (r.len() >= 4 && &r[..4] == b"FILE" && ntfs_fixup(&mut r)).then_some(r)
    }

    /// Where the first unnamed attribute of a kind starts in a record (None if it has none).
    fn ntfs_attr(&self, rec: &[u8], typ: u32) -> Option<usize> {
        let mut a = le16(rec, 0x14) as usize;
        while a + 8 <= rec.len() {
            let t = le32(rec, a);
            if t == 0xFFFF_FFFF {
                break;
            }
            let len = le32(rec, a + 4) as usize;
            if len < 8 || a + len > rec.len() {
                break;
            }
            if t == typ && rec[a + 9] == 0 {
                return Some(a);
            }
            a += len;
        }
        None
    }

    /// A deleted record's best file name (a real one over its short "8.3" twin).
    fn ntfs_name(&self, rec: &[u8]) -> Option<String> {
        let mut a = le16(rec, 0x14) as usize;
        let mut best: Option<String> = None;
        let mut best_dos = true;
        while a + 8 <= rec.len() {
            let t = le32(rec, a);
            if t == 0xFFFF_FFFF {
                break;
            }
            let len = le32(rec, a + 4) as usize;
            if len < 24 || a + len > rec.len() {
                break;
            }
            // $FILE_NAME (0x30), resident: a name structure inside the attribute.
            if t == 0x30 && rec[a + 8] == 0 {
                let co = a + le16(rec, a + 0x14) as usize;
                if co + 0x42 <= rec.len() {
                    let nlen = rec[co + 0x40] as usize;
                    let dos = rec[co + 0x41] == 2; // the short "8.3" name
                    if co + 0x42 + 2 * nlen <= rec.len() && (best.is_none() || best_dos && !dos) {
                        let units: Vec<u16> = rec[co + 0x42..co + 0x42 + 2 * nlen].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                        best = Some(char::decode_utf16(units).map(|c| c.unwrap_or('?')).collect());
                        best_dos = dos;
                    }
                }
            }
            a += len;
        }
        best
    }

    /// Whether NTFS cluster `c` is free now (its $Bitmap bit clear).
    fn ntfs_free(&self, c: u64) -> bool {
        self.bitmap.get((c / 8) as usize).is_some_and(|b| b >> (c % 8) & 1 == 0)
    }

    /// Every record in the Master File Table looked at; a deleted photo or video whose
    /// clusters are all still free is brought back.
    fn ntfs_deleted(&mut self, dev: &mut dyn BlockDev) {
        let records = (self.mft.iter().map(|r| r.1).sum::<u64>() * self.cluster / self.rec).min(4_000_000);
        for n in 0..records {
            let Some(r) = self.read_record(dev, n) else { continue };
            let flags = le16(&r, 0x16);
            // In use (bit 0) means a live file; a folder (bit 1) holds no photo data.
            if flags & 1 != 0 || flags & 2 != 0 {
                continue;
            }
            let Some(name) = self.ntfs_name(&r) else { continue };
            let Some(video) = media_name(&name) else { continue };
            self.ntfs_recover(dev, &r, name, video);
        }
        if !self.found.is_empty() {
            kprintln!("recover: {} deleted photos and videos brought back from the file table", self.found.len());
        }
    }

    /// A deleted NTFS file: brought back if its $DATA clusters are all still free and its
    /// first bytes fit its name.
    fn ntfs_recover(&mut self, dev: &mut dyn BlockDev, rec: &[u8], name: String, video: bool) {
        let Some(a) = self.ntfs_attr(rec, 0x80) else { return };
        if rec[a + 8] == 0 {
            return; // a tiny file kept inside its record: not a photo.
        }
        let size = le64(rec, a + 0x30);
        if size == 0 || size > MAX_FILE {
            return;
        }
        let runs = ntfs_runs(&rec[a + le16(rec, a + 0x20) as usize..]);
        let mut parts: Vec<(u64, u64)> = Vec::new();
        let mut left = size;
        for &(_, count, lcn) in &runs {
            let Some(lcn) = lcn else {
                return; // a hole: can't be put back together.
            };
            for k in 0..count {
                if left == 0 {
                    break;
                }
                let c = lcn + k;
                if c >= self.clusters || !self.ntfs_free(c) {
                    kprintln!("recover: \"{}\" was deleted, but part of it has been used since", name);
                    return;
                }
                let at = self.start + c * self.cluster;
                let len = self.cluster.min(left);
                left -= len;
                match parts.last_mut() {
                    Some(p) if p.0 + p.1 == at => p.1 += len,
                    _ => parts.push((at, len)),
                }
            }
        }
        if left > 0 || parts.is_empty() {
            return; // the runs didn't cover the whole file.
        }
        let Ok(head) = self.read(dev, parts[0].0 - self.start, 16) else { return };
        if !fits(&name, &head) {
            kprintln!("recover: \"{}\" was deleted, and its place holds something else now", name);
            return;
        }
        for &(at, len) in &parts {
            self.claimed.push((at, at + len.div_ceil(self.cluster) * self.cluster));
        }
        self.add(Found { name, parts, len: size, video, deleted: true });
    }

    fn offset(&self, cluster: u64) -> u64 {
        // NTFS counts its clusters from the start of the volume; FAT and exFAT from 2, after
        // their tables.
        if self.kind == Kind::Ntfs { cluster * self.cluster } else { self.heap + (cluster - 2) * self.cluster }
    }

    fn free(&self, c: u64) -> bool {
        if c < 2 || c >= self.clusters + 2 {
            return false;
        }
        match self.kind {
            Kind::ExFat => self.bitmap.get(((c - 2) / 8) as usize).is_some_and(|b| b >> ((c - 2) % 8) & 1 == 0),
            Kind::Ntfs => c < self.clusters && self.ntfs_free(c),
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

    /// Look through every folder (NTFS: every file-table record) for deleted photos and videos.
    fn deleted_files(&mut self, dev: &mut dyn BlockDev) {
        if self.kind == Kind::Ntfs {
            self.ntfs_deleted(dev);
            return;
        }
        let root = match self.kind {
            Kind::Fat12 | Kind::Fat16 => self.read(dev, self.root.0, self.root.1 as usize).unwrap_or_default(),
            Kind::Fat32 | Kind::ExFat => self.chain(dev, self.root_cluster, None).unwrap_or_default(),
            Kind::Ntfs | Kind::Raw => return,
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

    /// A deleted file: brought back if its first bytes fit its name and its clusters are all
    /// still free: in one piece, or (checked against its own structure) in pieces.
    fn consider(&mut self, dev: &mut dyn BlockDev, name: String, first: u64, size: u64) {
        let Some(video) = media_name(&name) else { return };
        if first < 2 || first >= self.clusters + 2 || size == 0 || size > MAX_FILE || !self.free(first) {
            if first >= 2 {
                kprintln!("recover: \"{}\" was deleted, and its start has been used since", name);
            }
            return;
        }
        let Ok(head) = self.read(dev, self.offset(first), 16) else { return };
        if !fits(&name, &head) {
            kprintln!("recover: \"{}\" was deleted, and its place holds something else now", name);
            return;
        }
        let n = size.div_ceil(self.cluster);
        let whole = first + n <= self.clusters + 2 && (first..first + n).all(|c| self.free(c));
        let clusters = if whole {
            (first..first + n).collect()
        } else {
            // exFAT's chain may still be recorded; FAT's is wiped: the next free clusters.
            let chain = if self.kind == Kind::ExFat { self.exfat_chain(first, n) } else { None };
            let Some(list) = chain.or_else(|| self.free_following(first, n)) else {
                kprintln!("recover: \"{}\" was deleted, but part of it has been used since", name);
                return;
            };
            list
        };
        let parts = self.parts_of(&clusters, size);
        if !whole {
            // Kept only if it ends where its size says (or can't be checked: then it's not
            // trusted either).
            let ext = signature(&head).map(|s| s.0);
            let mut r = Reader { dev: &mut *dev, parts: parts.clone(), buf: Vec::new(), buf_at: 0 };
            let ends = ext.and_then(|e| length(&mut r, e, size)).map(|(l, _)| l);
            let ok = ends.is_some_and(|l| l <= size && size - l < self.cluster.max(4096));
            if !ok {
                kprintln!("recover: \"{}\" was deleted in pieces that couldn't be put back together", name);
                return;
            }
            kprintln!("recover: \"{}\" was in {} pieces, put back together", name, parts.len());
        }
        for &(at, len) in &parts {
            self.claimed.push((at, at + len.div_ceil(self.cluster) * self.cluster));
        }
        self.add(Found { name, parts, len: size, video, deleted: true });
    }

    /// exFAT: a deleted file's chain, if it's still there and all free.
    fn exfat_chain(&self, first: u64, n: u64) -> Option<Vec<u64>> {
        let mut out = Vec::new();
        let mut c = first;
        for i in 0..n {
            if !self.free(c) || out.contains(&c) {
                return None;
            }
            out.push(c);
            if i + 1 < n {
                c = *self.fat.get(c as usize)? as u64;
                if c < 2 || c >= self.clusters + 2 {
                    return None;
                }
            }
        }
        Some(out)
    }

    /// The next `n` free clusters from `first` (a FAT file's pieces, with the files written
    /// since in between), not looking too far.
    fn free_following(&self, first: u64, n: u64) -> Option<Vec<u64>> {
        let mut out = Vec::new();
        let mut c = first;
        let far = first + n * 8 + 65536;
        while (out.len() as u64) < n && c < self.clusters + 2 && c < far {
            if self.free(c) {
                out.push(c);
            }
            c += 1;
        }
        ((out.len() as u64) == n).then_some(out)
    }

    /// Clusters as pieces on the drive (runs of neighbouring clusters), `size` bytes in all.
    fn parts_of(&self, clusters: &[u64], size: u64) -> Vec<(u64, u64)> {
        let mut parts: Vec<(u64, u64)> = Vec::new();
        let mut left = size;
        for &c in clusters {
            let at = self.start + self.offset(c);
            let len = self.cluster.min(left);
            left -= len;
            match parts.last_mut() {
                Some(p) if p.0 + p.1 == at => p.1 += len,
                _ => parts.push((at, len)),
            }
        }
        parts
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
                let mut r = Reader { dev: &mut *dev, parts: vec![(abs, limit)], buf: Vec::new(), buf_at: 0 };
                let Some((len, ext)) = length(&mut r, ext, limit) else { continue };
                let n = len.div_ceil(unit);
                let c = self.next + k;
                if !raw && !(c..c + n).all(|x| self.free(x)) {
                    continue;
                }
                self.names += 1;
                let name = format!("Recovered {} {:04}.{}", if video { "video" } else { "photo" }, self.names, ext);
                self.claimed.push((abs, abs + n * unit));
                self.add(Found { name, parts: vec![(abs, len)], len, video, deleted: false });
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
