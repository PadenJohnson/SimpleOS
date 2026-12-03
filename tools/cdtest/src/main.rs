//! cdtest: Solon's audio CD reader (src/fs/audiocd.rs) with a pretend disc, since QEMU can't
//! emulate one. Writes each track as Solon presents it (test-out/cdtest/*.wav at the top of the repository) for checking
//! with ffprobe, compares the sound sample by sample, and reads CD-Text.
//! `cdtest udf <image> [folder]`: Solon's UDF reader (src/fs/udf.rs) on a disc image: its
//! label and every file, each compared with the folder it was made from, if given.
//!
//! Usage: cargo run --release --target <this computer> [-- udf <image> [folder]]

extern crate alloc;

// What audiocd.rs uses from Solon's fs module (`super::`).
#[derive(Debug, Clone)]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub first_cluster: u32,
    pub contiguous: bool,
    pub loc: Vec<u64>,
    pub mtime: u32,
}
impl DirEntry {
    pub fn dir(name: String, first_cluster: u32) -> DirEntry {
        DirEntry { name, is_dir: true, size: 0, first_cluster, contiguous: false, loc: Vec::new(), mtime: 0 }
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FsError {
    Io,
    Corrupt,
    TooBig,
}
/// Largest file read whole (as in Solon).
pub const MAX_FILE: u64 = 128 * 1024 * 1024;
pub trait BlockDev {
    fn read_audio(&mut self, _lba: u64, _count: usize, _buf: &mut [u8]) -> Result<(), FsError> {
        Err(FsError::Io)
    }
    fn block_size(&self) -> usize {
        2048
    }
    fn read_blocks(&mut self, _lba: u64, _buf: &mut [u8]) -> Result<(), FsError> {
        Err(FsError::Io)
    }
}
/// What udf.rs and ntfs.rs use of Solon's sector access (no cache here).
pub struct VolumeIo {
    start: u64,
    sector: usize,
    buf: Vec<u8>,
}
impl VolumeIo {
    pub fn new(start: u64, sector: usize) -> VolumeIo {
        VolumeIo { start, sector, buf: vec![0; sector] }
    }
    pub fn sector(&mut self, dev: &mut dyn BlockDev, n: u64) -> Result<&[u8], FsError> {
        let lba = self.start + n * (self.sector / dev.block_size()) as u64;
        dev.read_blocks(lba, &mut self.buf)?;
        Ok(&self.buf)
    }
    pub fn read_sectors(&mut self, dev: &mut dyn BlockDev, first: u64, out: &mut [u8]) -> Result<(), FsError> {
        dev.read_blocks(self.start + first * (self.sector / dev.block_size()) as u64, out)
    }
}
#[path = "../../../src/fs/audiocd.rs"]
mod audiocd;
#[path = "../../../src/fs/udf.rs"]
#[allow(dead_code)]
mod udf;
#[path = "../../../src/fs/ntfs.rs"]
#[allow(dead_code)]
mod ntfs;

/// A disk image file with 512-byte blocks (and how many blocks were asked for).
struct Disk(Vec<u8>, u64);
impl BlockDev for Disk {
    fn block_size(&self) -> usize {
        512
    }
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), FsError> {
        let at = lba as usize * 512;
        let src = self.0.get(at..at + buf.len()).ok_or(FsError::Io)?;
        buf.copy_from_slice(src);
        self.1 += buf.len() as u64 / 512;
        Ok(())
    }
}

/// `cdtest ntfs <image> [folder]`: Solon's NTFS reader on a volume image: every folder
/// listed and every file read, whole and in pieces, and compared with the folder the image
/// was filled from (which must then hold nothing the image doesn't, and the other way).
fn ntfs_test(image: &str, folder: Option<&str>) {
    let mut dev = Disk(std::fs::read(image).expect("image"), 0);
    let boot = dev.0[..512].to_vec();
    println!("NTFS recognised: {}", ntfs::is_ntfs(&boot));
    let Some((mut fs, mut io, label, size)) = ntfs::Ntfs::mount(&mut dev, 0, &boot) else { return println!("FAIL  not mounted") };
    println!("label {label:?}, {size} bytes");
    let (mut bad, mut files, mut folders) = (0, 0, 0);
    let mut seen = std::collections::BTreeSet::new();
    let mut todo = vec![(String::new(), fs.root())];
    while let Some((path, dir)) = todo.pop() {
        let list = match fs.list(&mut io, &mut dev, &dir) {
            Ok(l) => l,
            Err(e) => {
                println!("FAIL  listing {path:?}: {e:?}");
                bad += 1;
                continue;
            }
        };
        folders += 1;
        for e in list {
            let p = if path.is_empty() { e.name.clone() } else { format!("{}/{}", path, e.name) };
            seen.insert(p.clone());
            if e.is_dir {
                todo.push((p, e));
                continue;
            }
            files += 1;
            let data = fs.read_file(&mut io, &mut dev, &e).unwrap_or_default();
            let mut pieces = Vec::new();
            let mut at = 0;
            while at < e.size {
                let d = fs.read_part(&mut io, &mut dev, &e, at, 70001).unwrap_or_default();
                if d.is_empty() {
                    break;
                }
                at += d.len() as u64;
                pieces.extend(d);
            }
            let want = folder.map(|f| std::fs::read(format!("{f}/{p}")).ok());
            let ok = data.len() as u64 == e.size && pieces == data && want.as_ref().is_none_or(|w| w.as_ref() == Some(&data)) && (e.mtime != 0);
            if !ok {
                let first = |a: &[u8], b: &[u8]| a.iter().zip(b).position(|(x, y)| x != y);
                println!(
                    "FAIL  {p}: listed {} bytes, whole read {}, pieces {} (differ at {:?}); folder has {:?} bytes, differs at {:?}; time {:#x}",
                    e.size,
                    data.len(),
                    pieces.len(),
                    first(&pieces, &data),
                    want.as_ref().and_then(|w| w.as_ref().map(|w| w.len())),
                    want.as_ref().and_then(|w| w.as_ref().and_then(|w| first(w, &data))),
                    e.mtime
                );
                bad += 1;
            } else if files <= 12 || e.size > 1 << 20 {
                println!("ok    {p} ({} bytes)", e.size);
            }
        }
    }
    // Nothing in the folder was left out.
    if let Some(f) = folder {
        let mut stack = vec![std::path::PathBuf::from(f)];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let rel = e.path().strip_prefix(f).unwrap().to_string_lossy().into_owned();
                if !seen.contains(&rel) {
                    println!("FAIL  not listed: {rel}");
                    bad += 1;
                }
                if e.path().is_dir() {
                    stack.push(e.path());
                }
            }
        }
    }
    println!("{files} file(s) in {folders} folder(s), {} blocks read; {}", dev.1, if bad == 0 { String::from("all as they should be") } else { format!("{bad} wrong") });
    std::process::exit((bad != 0) as i32);
}

/// A disc image file, 2048-byte sectors.
struct Image(Vec<u8>);
impl BlockDev for Image {
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), FsError> {
        let at = lba as usize * 2048;
        let src = self.0.get(at..at + buf.len()).ok_or(FsError::Io)?;
        buf.copy_from_slice(src);
        Ok(())
    }
}

/// `cdtest udf <image> [folder]`.
fn udf_test(image: &str, folder: Option<&str>) {
    let mut dev = Image(std::fs::read(image).expect("image"));
    let total = dev.0.len() as u64 / 2048;
    println!("UDF recognised: {}", udf::is_udf(&mut dev, 0));
    let Some((mut fs, mut io, label, size)) = udf::Udf::mount(&mut dev, 0, total) else { return println!("FAIL  not mounted") };
    println!("label {label:?}, {size} bytes");
    let mut bad = 0;
    let mut files = 0;
    let mut todo = vec![(String::new(), fs.root())];
    while let Some((path, dir)) = todo.pop() {
        let list = match fs.list(&mut io, &mut dev, &dir) {
            Ok(l) => l,
            Err(e) => {
                println!("FAIL  listing {path:?}: {e:?}");
                bad += 1;
                continue;
            }
        };
        for e in list {
            let p = if path.is_empty() { e.name.clone() } else { format!("{}/{}", path, e.name) };
            if e.is_dir {
                println!("  {p}/");
                todo.push((p, e));
                continue;
            }
            files += 1;
            let data = fs.read_file(&mut io, &mut dev, &e).unwrap_or_default();
            // And in pieces, as players read.
            let mut pieces = Vec::new();
            let mut at = 0;
            while at < e.size {
                let d = fs.read_part(&mut io, &mut dev, &e, at, 70001).unwrap_or_default();
                if d.is_empty() {
                    break;
                }
                at += d.len() as u64;
                pieces.extend(d);
            }
            let want = folder.map(|f| std::fs::read(format!("{f}/{p}")).unwrap_or_default());
            let ok = data.len() as u64 == e.size && pieces == data && want.as_ref().is_none_or(|w| *w == data);
            if !ok {
                let first = |a: &[u8], b: &[u8]| a.iter().zip(b).position(|(x, y)| x != y);
                println!("      whole read {} bytes, pieces {} bytes; pieces differ at {:?}; folder differs at {:?}", data.len(), pieces.len(), first(&pieces, &data), want.as_ref().and_then(|w| first(w, &data)));
            }
            println!("{}  {p} ({} bytes)", if ok { "ok  " } else { "FAIL" }, e.size);
            if !ok {
                bad += 1;
            }
        }
    }
    println!("{files} file(s), {}", if bad == 0 { String::from("all as they should be") } else { format!("{bad} wrong") });
}

use audiocd::{parse_cd_text, AudioCd, Track, RAW};

/// A disc whose every sample is known: sample i of sector s is a function of both.
struct Disc;
fn sample(lba: u64, i: usize) -> i16 {
    ((lba as i64 * 977 + i as i64 * 131) % 60000 - 30000) as i16
}
impl BlockDev for Disc {
    fn read_audio(&mut self, lba: u64, count: usize, buf: &mut [u8]) -> Result<(), FsError> {
        assert!(count <= 27, "asked for {count} sectors at once");
        for s in 0..count {
            for i in 0..RAW / 2 {
                buf[s * RAW + i * 2..s * RAW + i * 2 + 2].copy_from_slice(&sample(lba + s as u64, i).to_le_bytes());
            }
        }
        Ok(())
    }
}

/// CD-Text packs: titles (0x80) and performers (0x81), text running on across packs.
fn cd_text() -> Vec<u8> {
    let mut packs = Vec::new();
    for (kind, items) in [(0x80u8, ["Test Album", "First Song", "Second Song"]), (0x81, ["The Band", "The Band", "Guest Singer"])] {
        let mut text = Vec::new();
        for s in items {
            text.extend_from_slice(s.as_bytes());
            text.push(0);
        }
        let mut track = 0u8;
        let mut pos = 0;
        for chunk in text.chunks(12) {
            let mut p = vec![kind, track, 0, 0];
            let mut c = chunk.to_vec();
            c.resize(12, 0);
            p.extend_from_slice(&c);
            p.extend_from_slice(&[0, 0]);
            packs.push(p);
            pos += chunk.len();
            track = text[..pos].iter().filter(|b| **b == 0).count() as u8;
        }
    }
    let mut out = vec![0u8, 0, 0, 0];
    for p in packs {
        out.extend_from_slice(&p);
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some("ntfs") {
        return ntfs_test(&args[2], args.get(3).map(|s| s.as_str()));
    }
    if args.get(1).map(|s| s.as_str()) == Some("udf") {
        return udf_test(&args[2], args.get(3).map(|s| s.as_str()));
    }
    let mut bad = 0;
    let (album, artist, titles) = parse_cd_text(&cd_text());
    println!("CD-Text: album {album:?}, artist {artist:?}, tracks {titles:?}");
    if album != "Test Album" || artist != "The Band" || titles.len() != 2 || titles[1].1 != "Second Song" || titles[1].2 != "Guest Singer" {
        println!("FAIL  CD-Text");
        bad += 1;
    }
    let cd = AudioCd {
        tracks: vec![Track { number: 1, start: 0, sectors: 750 }, Track { number: 2, start: 750, sectors: 1001 }],
        album,
        artist,
        titles,
    };
    let _ = std::fs::create_dir_all("../../test-out/cdtest");
    for e in cd.list() {
        // Read in odd-sized pieces, as players do.
        let mut file = Vec::new();
        let mut at = 0u64;
        let mut piece = 1000usize;
        while at < e.size {
            let d = cd.read_part(&mut Disc, &e, at, piece).unwrap();
            assert!(!d.is_empty());
            at += d.len() as u64;
            file.extend(d);
            piece = piece * 3 % 70001 + 77;
        }
        let start = file.windows(4).position(|w| w == b"data").unwrap() + 8;
        let t = cd.tracks.iter().find(|t| t.start == e.first_cluster).unwrap();
        let ok = file.len() as u64 == e.size
            && (0..t.sectors as u64 * (RAW as u64 / 2)).all(|k| {
                let (s, i) = (k / (RAW as u64 / 2), (k % (RAW as u64 / 2)) as usize);
                let o = start + k as usize * 2;
                i16::from_le_bytes([file[o], file[o + 1]]) == sample(t.start as u64 + s, i)
            });
        println!("{}  {:?}: {} bytes", if ok { "ok   " } else { "FAIL " }, e.name, file.len());
        if !ok {
            bad += 1;
        }
        std::fs::write(format!("../../test-out/cdtest/{}", e.name), &file).unwrap();
    }
    if bad > 0 {
        std::process::exit(1);
    }
}
