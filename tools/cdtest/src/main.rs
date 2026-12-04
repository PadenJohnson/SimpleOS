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
    ReadOnly,
    Full,
    Exists,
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
    fn write_blocks(&mut self, _lba: u64, _buf: &[u8]) -> Result<(), FsError> {
        Err(FsError::Io)
    }
    fn flush(&mut self) -> Result<(), FsError> {
        Ok(())
    }
}
/// What udf.rs, ntfs.rs, ext4.rs and hfsplus.rs use of Solon's sector access (no cache here).
pub struct VolumeIo {
    pub start: u64,
    pub sector: usize,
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
    pub fn write_sectors(&mut self, dev: &mut dyn BlockDev, first: u64, data: &[u8]) -> Result<(), FsError> {
        dev.write_blocks(self.start + first * (self.sector / dev.block_size()) as u64, data)
    }
    pub fn write_at(&mut self, dev: &mut dyn BlockDev, offset: u64, data: &[u8]) -> Result<(), FsError> {
        let ss = self.sector as u64;
        let first = offset / ss;
        let n = (offset + data.len() as u64).div_ceil(ss) - first;
        let mut buf = vec![0u8; (n * ss) as usize];
        self.read_sectors(dev, first, &mut buf)?;
        let skip = (offset - first * ss) as usize;
        buf[skip..skip + data.len()].copy_from_slice(data);
        self.write_sectors(dev, first, &buf)
    }
    pub fn read_at(&mut self, dev: &mut dyn BlockDev, offset: u64, out: &mut [u8]) -> Result<(), FsError> {
        let ss = self.sector as u64;
        let first = offset / ss;
        let n = (offset + out.len() as u64).div_ceil(ss) - first;
        let mut buf = vec![0u8; (n * ss) as usize];
        self.read_sectors(dev, first, &mut buf)?;
        let skip = (offset - first * ss) as usize;
        out.copy_from_slice(&buf[skip..skip + out.len()]);
        Ok(())
    }
}
macro_rules! kprintln {
    ($($t:tt)*) => { println!($($t)*) };
}
#[path = "../../../src/fs/audiocd.rs"]
mod audiocd;
#[path = "../../../src/fs/udf.rs"]
#[allow(dead_code)]
mod udf;
#[path = "../../../src/fs/ntfs.rs"]
#[allow(dead_code)]
mod ntfs;
#[path = "../../../src/fs/ext4.rs"]
#[allow(dead_code)]
mod ext4;
#[path = "../../../src/fs/hfsplus.rs"]
#[allow(dead_code)]
mod hfsplus;
#[path = "../../../src/fs/ext4w.rs"]
#[allow(dead_code)]
mod ext4w;
#[path = "../../../src/fs/hfsw.rs"]
#[allow(dead_code)]
mod hfsw;
#[path = "../../../src/fs/hfs_tables.rs"]
mod hfs_tables;
#[path = "../../../src/fs/bitlocker.rs"]
#[allow(dead_code)]
mod bitlocker;
/// What recover.rs uses of Solon's fs module.
mod fs {
    pub use crate::{BlockDev, FsError};
}
#[path = "../../../src/recover.rs"]
#[allow(dead_code)]
mod recover;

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
    fn write_blocks(&mut self, lba: u64, buf: &[u8]) -> Result<(), FsError> {
        let at = lba as usize * 512;
        let dst = self.0.get_mut(at..at + buf.len()).ok_or(FsError::Io)?;
        dst.copy_from_slice(buf);
        Ok(())
    }
}

/// `cdtest ext4write|hfswrite <image> <folder> <out image>`: Solon's writer adds a folder
/// "Copied by Solon" with everything in <folder> (sub-folders too) to the volume; then the
/// volume is mounted afresh and every copied file read back and compared; the result is
/// written to <out image> (for e2fsck / fsck.hfsplus to check).
/// What the write test needs of a writer (ext2/3/4, HFS+).
trait Writer: Tree {
    fn refusal(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev) -> Option<&'static str>;
    fn create(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, dir: &DirEntry, name: &str, data: Option<&[u8]>, now: u32) -> Result<DirEntry, FsError>;
    /// A file added a megabyte at a time (as Backup adds big files); `abort` gives it up
    /// after the first piece instead.
    fn stream(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, dir: &DirEntry, name: &str, data: &[u8], now: u32, abort: bool) -> Result<(), FsError>;
}
macro_rules! writer {
    ($t:ty) => {
        impl Writer for $t {
            fn refusal(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev) -> Option<&'static str> {
                self.write_refusal(io, dev)
            }
            fn create(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, dir: &DirEntry, name: &str, data: Option<&[u8]>, now: u32) -> Result<DirEntry, FsError> {
                <$t>::create(self, io, dev, dir, name, data, now)
            }
            fn stream(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, dir: &DirEntry, name: &str, data: &[u8], now: u32, abort: bool) -> Result<(), FsError> {
                let p = self.begin(io, dev, dir, name, data.len() as u64, now)?;
                for (k, piece) in data.chunks(1 << 20).enumerate() {
                    self.write_part(io, dev, &p, (k << 20) as u64, piece)?;
                    if abort {
                        return self.abort(io, dev, p);
                    }
                }
                if abort {
                    return self.abort(io, dev, p);
                }
                self.finish(io, dev, p, now).map(|_| ())
            }
        }
    };
}
writer!(ext4::Ext);
writer!(hfsplus::Hfs);
fn mount_writer(kind: &str, dev: &mut Disk) -> Option<(Box<dyn Writer>, VolumeIo)> {
    if kind == "hfswrite" {
        let (fs, io, _, _) = hfsplus::Hfs::mount(dev, 0)?;
        Some((Box::new(fs), io))
    } else {
        let (fs, io, _, _) = ext4::Ext::mount(dev, 0)?;
        Some((Box::new(fs), io))
    }
}

fn write_test(kind: &str, image: &str, folder: &str, out: &str) {
    let mut dev = Disk(std::fs::read(image).expect("image"), 0);
    let now = 1_796_400_000u32;
    let mut made = 0;
    let mut bad = 0;
    let mut expect: Vec<(String, Vec<u8>)> = Vec::new();
    {
        let (mut fs, mut io) = mount_writer(kind, &mut dev).expect("mount");
        if let Some(why) = fs.refusal(&mut io, &mut dev) {
            println!("refused: {why}");
            std::process::exit(2);
        }
        let root = fs.root();
        // (TARGET=<folder>: into a folder that's there already, e.g. a big indexed one.)
        let (top, top_name) = match std::env::var("TARGET") {
            Ok(t) => (fs.list(&mut io, &mut dev, &root).unwrap().into_iter().find(|e| e.name == t).expect("target folder"), t),
            Err(_) => (fs.create(&mut io, &mut dev, &root, "Copied by Solon", None, now).expect("top folder"), String::from("Copied by Solon")),
        };
        let mut todo = vec![(std::path::PathBuf::from(folder), top, top_name)];
        while let Some((src, dir, path)) = todo.pop() {
            let mut entries: Vec<_> = std::fs::read_dir(&src).unwrap().flatten().collect();
            entries.sort_by_key(|e| e.file_name());
            for e in entries {
                let name = e.file_name().to_string_lossy().into_owned();
                let p = format!("{path}/{name}");
                if e.path().is_symlink() {
                    continue;
                }
                if e.path().is_dir() {
                    match fs.create(&mut io, &mut dev, &dir, &name, None, now) {
                        Ok(d) => todo.push((e.path(), d, p)),
                        Err(err) => { println!("FAIL  folder {p}: {err:?}"); bad += 1; }
                    }
                } else {
                    let data = std::fs::read(e.path()).unwrap();
                    // (Files over 100 KB a megabyte at a time, as Backup adds big files.)
                    let r = if data.len() > 100_000 {
                        fs.stream(&mut io, &mut dev, &dir, &name, &data, now, false)
                    } else {
                        fs.create(&mut io, &mut dev, &dir, &name, Some(&data), now).map(|_| ())
                    };
                    match r {
                        Ok(()) => { made += 1; expect.push((p, data)); }
                        Err(err) => { println!("FAIL  {p}: {err:?}"); bad += 1; }
                    }
                }
            }
        }
        // A big file given up part way: its space must come back (the checkers would see it).
        let root = fs.root();
        let junk = vec![0x5Au8; 3 << 20];
        if let Err(e) = fs.stream(&mut io, &mut dev, &root, "Given up.bin", &junk, now, true) {
            println!("FAIL  giving up a file: {e:?}");
            bad += 1;
        }
    }
    // Read back from a fresh mount.
    let (mut fs, mut io) = mount_writer(kind, &mut dev).expect("mount again");
    for (p, data) in &expect {
        // (Hidden names aren't listed, so they can't be looked up this way.)
        if p.split('/').any(|c| c.starts_with('.')) {
            continue;
        }
        let mut dir = fs.root();
        let parts: Vec<&str> = p.split('/').collect();
        let mut found = None;
        for (k, part) in parts.iter().enumerate() {
            let list = fs.list(&mut io, &mut dev, &dir).unwrap_or_default();
            let Some(e) = list.into_iter().find(|e| e.name == *part) else { break };
            if k + 1 == parts.len() { found = Some(e); } else { dir = e; }
        }
        let ok = found.as_ref().is_some_and(|e| fs.read_file(&mut io, &mut dev, e).ok().as_ref() == Some(data));
        if !ok { println!("FAIL  read back {p}"); bad += 1; }
    }
    std::fs::write(out, &dev.0).unwrap();
    println!("{made} file(s) copied, {} read back; {}", expect.len(), if bad == 0 { String::from("all as they should be") } else { format!("{bad} wrong") });
    std::process::exit((bad != 0) as i32);
}

/// What the walk needs of a file system reader (NTFS, ext2/3/4, HFS+).
trait Tree {
    fn root(&self) -> DirEntry;
    fn list(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, dir: &DirEntry) -> Result<Vec<DirEntry>, FsError>;
    fn read_file(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, file: &DirEntry) -> Result<Vec<u8>, FsError>;
    fn read_part(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, file: &DirEntry, at: u64, len: usize) -> Result<Vec<u8>, FsError>;
}
macro_rules! tree {
    ($t:ty) => {
        impl Tree for $t {
            fn root(&self) -> DirEntry {
                <$t>::root(self)
            }
            fn list(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, dir: &DirEntry) -> Result<Vec<DirEntry>, FsError> {
                <$t>::list(self, io, dev, dir)
            }
            fn read_file(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, file: &DirEntry) -> Result<Vec<u8>, FsError> {
                <$t>::read_file(self, io, dev, file)
            }
            fn read_part(&mut self, io: &mut VolumeIo, dev: &mut dyn BlockDev, file: &DirEntry, at: u64, len: usize) -> Result<Vec<u8>, FsError> {
                <$t>::read_part(self, io, dev, file, at, len)
            }
        }
    };
}
tree!(ntfs::Ntfs);
tree!(ext4::Ext);
tree!(hfsplus::Hfs);

/// `cdtest ntfs|ext4|hfs <image> [folder]`: Solon's NTFS, ext2/3/4 or HFS+ reader on a
/// volume image: every folder listed and every file read, whole and in pieces, and compared
/// with the folder the image was filled from (which must then hold nothing the image
/// doesn't, and the other way; names starting with a dot are hidden on ext and HFS+).
fn fs_test(kind: &str, image: &str, folder: Option<&str>) {
    let mut dev = Disk(std::fs::read(image).expect("image"), 0);
    let boot = dev.0[..512].to_vec();
    let mounted: Option<(Box<dyn Tree>, VolumeIo, String, u64)> = match kind {
        "ntfs" => {
            println!("NTFS recognised: {}", ntfs::is_ntfs(&boot));
            ntfs::Ntfs::mount(&mut dev, 0, &boot).map(|(f, i, l, s)| (Box::new(f) as Box<dyn Tree>, i, l, s))
        }
        "ext4" => {
            println!("ext recognised: {}", ext4::is_ext(&dev.0[1024..2048]));
            ext4::Ext::mount(&mut dev, 0).map(|(f, i, l, s)| {
                println!("version: ext{}", f.version());
                (Box::new(f) as Box<dyn Tree>, i, l, s)
            })
        }
        _ => {
            println!("HFS+ recognised: {}", hfsplus::is_hfs(&dev.0[1024..1536]));
            hfsplus::Hfs::mount(&mut dev, 0).map(|(f, i, l, s)| (Box::new(f) as Box<dyn Tree>, i, l, s))
        }
    };
    let Some((mut fs, mut io, label, size)) = mounted else { return println!("FAIL  not mounted") };
    let hide_dots = kind != "ntfs";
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
            if std::env::var("SHOWLOC").is_ok() && e.name.starts_with("frag") {
                let listed: u64 = e.loc.iter().skip(3).skip(1).step_by(2).sum();
                println!("loc {p}: {} extents listed in the catalog, {listed} of {} blocks", (e.loc.len().saturating_sub(3)) / 2, e.loc.get(2).copied().unwrap_or(0));
            }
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
                let hidden = hide_dots && rel.split('/').any(|c| c.starts_with('.'));
                let link = e.path().is_symlink();
                if !seen.contains(&rel) && !hidden && !link {
                    println!("FAIL  not listed: {rel}");
                    bad += 1;
                }
                if hidden && seen.contains(&rel) {
                    println!("FAIL  hidden but listed: {rel}");
                    bad += 1;
                }
                if e.path().is_dir() && !link {
                    stack.push(e.path());
                }
            }
        }
    }
    println!("{files} file(s) in {folders} folder(s), {} blocks read; {}", dev.1, if bad == 0 { String::from("all as they should be") } else { format!("{bad} wrong") });
    std::process::exit((bad != 0) as i32);
}

/// `cdtest bitlocker <folder>`: every image of cryptsetup's BitLocker test set (made on
/// Windows; the folder holds images.conf with each one's password, recovery key and the
/// SHA-256 of the whole decrypted volume): unlocked each way it can be, decrypted whole and
/// compared, and its files listed.
fn bitlocker_test(folder: &str) {
    println!("AES, SHA-256: {}", if bitlocker::selftest() { "ok" } else { "FAIL" });
    let conf = std::fs::read_to_string(format!("{folder}/images.conf")).expect("images.conf");
    let mut bad = 0;
    for sec in conf.split("\n[").filter(|s| !s.trim().is_empty()) {
        let name = sec.trim_start_matches('[').split(']').next().unwrap().to_string();
        let get = |k: &str| sec.lines().find_map(|l| l.strip_prefix(&format!("{k}="))).map(|v| v.trim().to_string());
        let path = format!("{folder}/{name}.img");
        let Ok(data) = std::fs::read(&path) else { continue };
        let mut dev = Disk(data, 0);
        let Some(locked) = bitlocker::detect(&mut dev, 0) else {
            println!("FAIL  {name}: not recognised");
            bad += 1;
            continue;
        };
        let mut tries: Vec<(String, Option<bitlocker::Key>)> = Vec::new();
        let t0 = std::time::Instant::now();
        let needs = locked.needs();
        for (what, secret) in [("password", get("PW")), ("recovery key", get("RP")), ("second recovery key", get("RP2"))] {
            // (Only for the kinds of protector the volume has.)
            if !needs.contains(&what.trim_start_matches("second ")) {
                continue;
            }
            if let Some(s) = secret.filter(|s| !s.is_empty()) {
                tries.push((what.to_string(), locked.unlock(bitlocker::Secret::Typed(&s))));
            }
        }
        if let Some(g) = get("SK_VMK_GUID") {
            let bek = std::fs::read(format!("{folder}/{}.BEK", g.to_uppercase())).unwrap_or_default();
            tries.push(("startup key file".to_string(), locked.unlock(bitlocker::Secret::File(&bek))));
        }
        if locked.has_clear_key() {
            tries.push(("clear key".to_string(), locked.unlock(bitlocker::Secret::None)));
        }
        let wrong = !locked.has_clear_key() && locked.unlock(bitlocker::Secret::Typed("not the password")).is_some();
        let opened: Vec<String> = tries.iter().filter(|t| t.1.is_some()).map(|t| t.0.clone()).collect();
        let failed: Vec<String> = tries.iter().filter(|t| t.1.is_none()).map(|t| t.0.clone()).collect();
        let ms = t0.elapsed().as_millis() / tries.len().max(1) as u128;
        let Some(key) = tries.into_iter().find_map(|t| t.1) else {
            println!("{}  {name}: not unlocked ({}){}", if locked.unusual.is_some() { "n/a " } else { bad += 1; "FAIL" }, locked.unusual.unwrap_or("no key worked"), if failed.is_empty() { String::new() } else { format!("; tried {}", failed.join(", ")) });
            continue;
        };
        // The whole volume, decrypted.
        let size = key.size.min(dev.0.len() as u64);
        let mut plain = vec![0u8; size as usize];
        let t1 = std::time::Instant::now();
        for (k, chunk) in plain.chunks_mut(1 << 20).enumerate() {
            key.read(&mut dev, 0, k as u64 * (1 << 20), chunk).expect("read");
        }
        let secs = t1.elapsed().as_secs_f64();
        if let Ok(path) = std::env::var("DUMP") {
            if name.contains(&std::env::var("DUMPNAME").unwrap_or_default()) {
                std::fs::write(&path, &plain).unwrap();
            }
        }
        let sum: String = bitlocker::sha256(&plain).iter().map(|b| format!("{b:02x}")).collect();
        let want = get("SHA256SUM").unwrap_or_default();
        let fs = if plain.get(3..11) == Some(b"NTFS    ") { "NTFS" } else if plain.get(82..87) == Some(b"FAT32") { "FAT32" } else if plain.get(3..11) == Some(b"EXFAT   ") { "exFAT" } else { "?" };
        // An NTFS volume's files, through the decrypting device.
        let mut listed = String::new();
        if fs == "NTFS" {
            let mut d = bitlocker::Decrypting { dev: &mut dev, start: 0, key: &key };
            let boot = plain[..512].to_vec();
            if let Some((mut n, mut io, label, _)) = ntfs::Ntfs::mount(&mut d, 0, &boot) {
                let root = n.root();
                let names: Vec<String> = n.list(&mut io, &mut d, &root).map(|l| l.into_iter().map(|e| e.name).collect()).unwrap_or_default();
                listed = format!(", label {label:?}, {} item(s) at the top: {:?}", names.len(), names.iter().take(4).collect::<Vec<_>>());
            }
        }
        let ok = sum == want && failed.is_empty() && !wrong;
        if !ok {
            bad += 1;
        }
        println!(
            "{}  {name}: opened with {} ({ms} ms each){}{}; {fs}, SHA-256 {} ({:.0} MB/s){listed}",
            if ok { "ok  " } else { "FAIL" },
            opened.join(", "),
            if failed.is_empty() { String::new() } else { format!(", NOT with {}", failed.join(", ")) },
            if wrong { ", and with a wrong password!" } else { "" },
            if sum == want { "matches" } else { "DIFFERS" },
            size as f64 / 1e6 / secs
        );
    }
    println!("{}", if bad == 0 { String::from("all as they should be") } else { format!("{bad} wrong") });
    std::process::exit((bad != 0) as i32);
}

/// `cdtest recover <card image> <file of "name size crc" lines>`: Solon's search for deleted
/// photos (src/recover.rs) on a card image: everything it finds, and whether each matches one
/// of the originals.
fn recover_test(image: &str, crcs: &str) {
    let want: Vec<(String, u64, String)> = std::fs::read_to_string(crcs).expect("crc list").lines().filter_map(|l| {
        let v: Vec<&str> = l.split_whitespace().collect();
        (v.len() == 3).then(|| (v[0].to_string(), v[1].parse().unwrap(), v[2].to_string()))
    }).collect();
    let data = std::fs::read(image).expect("image");
    let blocks = data.len() as u64 / 512;
    let mut dev = Disk(data, 0);
    let t = std::time::Instant::now();
    let mut scan = recover::Scan::new(&mut dev, 0, blocks);
    while !scan.step(&mut dev, 16 << 20) {}
    let mut ok = 0;
    for f in &scan.found {
        let bytes: Vec<u8> = f.parts.iter().flat_map(|&(at, len)| dev.0[at as usize..(at + len) as usize].iter().copied()).collect();
        let bytes = &bytes[..];
        let crc = format!("{:08x}", crc32(bytes));
        let same = want.iter().find(|w| w.1 == f.len && w.2 == crc).map(|w| w.0.clone());
        if same.is_some() {
            ok += 1;
        }
        let pieces = if f.parts.len() > 1 { format!(", {} pieces", f.parts.len()) } else { String::new() };
        println!("{}  {} ({} bytes, {}{}){}", if same.is_some() { "ok  " } else { "????" }, f.name, f.len, if f.deleted { "deleted file" } else { "found by searching" }, pieces, same.map(|n| format!(" = {n}")).unwrap_or_default());
    }
    println!("{} found, {} the same as an original; {} blocks read in {:.1} s", scan.found.len(), ok, dev.1, t.elapsed().as_secs_f64());
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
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
    if let Some(kind @ ("ext4write" | "hfswrite")) = args.get(1).map(|s| s.as_str()) {
        return write_test(kind, &args[2], &args[3], &args[4]);
    }
    if args.get(1).map(|s| s.as_str()) == Some("rawlen") {
        // `cdtest rawlen <files>`: what the deleted-photo search makes of each file (its kind
        // and length) against its real size.
        for f in &args[2..] {
            let data = std::fs::read(f).expect("file");
            let n = data.len() as u64;
            let mut padded = data;
            padded.resize(((n + 511) / 512 * 512 + (1 << 20)) as usize, 0);
            let mut dev = Disk(padded, 0);
            let got = recover::identify(&mut dev, 0, n + (1 << 20));
            let verdict = match got { Some((l, _)) if l == n => "ok  ", Some((l, _)) if l < n => "SHORT", Some(_) => "LONG", None => "NONE" };
            println!("{verdict}  {f}: {n} bytes, found {:?}", got);
        }
        return;
    }
    if args.get(1).map(|s| s.as_str()) == Some("recover") {
        return recover_test(&args[2], &args[3]);
    }
    if args.get(1).map(|s| s.as_str()) == Some("bitlocker") {
        return bitlocker_test(&args[2]);
    }
    if let Some(kind @ ("ntfs" | "ext4" | "hfs")) = args.get(1).map(|s| s.as_str()) {
        return fs_test(kind, &args[2], args.get(3).map(|s| s.as_str()));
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
