//! cdtest: Theos's audio CD reader (src/fs/audiocd.rs) with a pretend disc, since QEMU can't
//! emulate one. Writes each track as Theos presents it (test-out/cdtest/*.wav at the top of the repository) for checking
//! with ffprobe, compares the sound sample by sample, and reads CD-Text.
//! `cdtest udf <image> [folder]`: Theos's UDF reader (src/fs/udf.rs) on a disc image: its
//! label and every file, each compared with the folder it was made from, if given.
//!
//! Usage: cargo run --release --target <this computer> [-- udf <image> [folder]]

extern crate alloc;

// What audiocd.rs uses from Theos's fs module (`super::`).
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
/// Largest file read whole (as in Theos).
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
/// What udf.rs, ntfs.rs, ext4.rs and hfsplus.rs use of Theos's sector access (no cache here).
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
#[path = "../../../src/math/check.rs"]
#[allow(dead_code)]
pub mod math_check;
#[path = "../../../src/math/aes.rs"]
#[allow(dead_code)]
pub mod math_aes;
/// (What the shared files reach as `crate::math::check` and `crate::math::aes`.)
mod math {
    pub use super::math_aes as aes;
    pub use super::math_check as check;
}
/// What recover.rs uses of Theos's fs module.
mod fs {
    pub(crate) use crate::ntfs;
    pub use crate::{BlockDev, FsError};
}
#[path = "../../../src/recover.rs"]
#[allow(dead_code)]
mod recover;
#[path = "../../../src/drivecheck.rs"]
#[allow(dead_code)]
mod drivecheck;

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

/// `cdtest ext4write|hfswrite <image> <folder> <out image>`: Theos's writer adds a folder
/// "Copied by Theos" with everything in <folder> (sub-folders too) to the volume; then the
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
            Err(_) => (fs.create(&mut io, &mut dev, &root, "Copied by Theos", None, now).expect("top folder"), String::from("Copied by Theos")),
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

/// `cdtest ntfs|ext4|hfs <image> [folder]`: Theos's NTFS, ext2/3/4 or HFS+ reader on a
/// volume image: every folder listed and every file read, whole and in pieces, and compared
/// with the folder the image was filled from (which must then hold nothing the image
/// doesn't, and the other way; names starting with a dot are hidden on ext and HFS+).
fn fs_test(kind: &str, image: &str, folder: Option<&str>) {
    let mut dev = Disk(std::fs::read(image).expect("image"), 0);
    let boot = dev.0[..512].to_vec();
    let mounted: Option<(Box<dyn Tree>, VolumeIo, String, u64)> = match kind {
        "ntfs" => {
            println!("NTFS recognised: {}", ntfs::is_ntfs(&boot));
            ntfs::Ntfs::mount(&mut dev, 0, &boot).map(|(mut f, mut i, l, s)| {
                println!("free space: {:?} bytes", f.free_bytes(&mut i, &mut dev));
                (Box::new(f) as Box<dyn Tree>, i, l, s)
            })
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

/// `cdtest recover <card image> <file of "name size crc" lines>`: Theos's search for deleted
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

/// What a pretend drive really does with what's written to it.
#[derive(Clone, Copy, Debug)]
enum Fake {
    Genuine,
    /// Only the first `real` bytes are kept; reads past them give `0`: zeros, `1`: 0xFF,
    /// `2`: noise that changes each time; `3`: writes there fail.
    Limbo(u64, u8),
    /// The drive ignores the top of a position: what's written at x lands at x mod this.
    Wrap(u64),
    /// Both: wraps round at the first, keeps only the second below that.
    Chain(u64, u64),
}

/// A pretend USB stick for `cdtest drivecheck`: a FAT or exFAT volume as big as the drive
/// says it is, made up as it's read (every block's first contents follow from its number),
/// and a record of what's really been written where.
struct Pretend {
    says: u64,
    fake: Fake,
    /// "exfat", "fat32" or "fat16"; where the volume starts (blocks).
    fs: &'static str,
    part: u64,
    cluster: u64,
    clusters: u64,
    /// Volume-relative blocks: the FAT (or exFAT's bitmap), and cluster 2.
    map: u64,
    heap: u64,
    used: fn(u64, u64) -> bool,
    written: std::collections::HashMap<u64, Vec<u8>>,
    /// The drive answers the last `cache` blocks written from memory, wherever they went.
    cache: usize,
    recent: std::collections::VecDeque<(u64, Vec<u8>)>,
    /// Real blocks that silently keep nothing.
    stuck: Vec<(u64, u64)>,
    read_only: bool,
    reads: u64,
    writes: u64,
    noise: u64,
}

impl Pretend {
    fn new(fs: &'static str, says: u64, fake: Fake, used: fn(u64, u64) -> bool) -> Pretend {
        let part = 2048;
        let vol = says / 512 - part;
        let cluster: u64 = match fs {
            "exfat" => 128 * 1024,
            "fat32" => 32 * 1024,
            _ => 32 * 1024,
        };
        let spc = cluster / 512;
        // exFAT: the heap at 16 MiB, the bitmap in its first clusters. FAT: 32 reserved
        // sectors, two FATs, (FAT16) a root folder of 512 entries.
        let (map, heap, clusters) = match fs {
            "exfat" => (32768, 32768, (vol - 32768) / spc),
            "fat32" => {
                let fat = ((vol / spc + 2) * 4).div_ceil(512);
                (32, 32 + 2 * fat, (vol - 32 - 2 * fat) / spc)
            }
            _ => {
                let fat = ((vol / spc + 2) * 2).div_ceil(512);
                (32, 32 + 2 * fat + 32, (vol - 64 - 2 * fat) / spc)
            }
        };
        Pretend { says, fake, fs, part, cluster, clusters, map, heap, used, written: Default::default(), cache: 0, recent: Default::default(), stuck: Vec::new(), read_only: false, reads: 0, writes: 0, noise: 1 }
    }

    /// Clusters the file system itself uses (exFAT's bitmap and root folder).
    fn bitmap_clusters(&self) -> u64 {
        if self.fs == "exfat" { self.clusters.div_ceil(8).div_ceil(self.cluster) } else { 0 }
    }
    fn in_use(&self, c: u64) -> bool {
        c < 2 + self.bitmap_clusters() + 1 || (self.used)(c - 2, self.clusters)
    }

    /// What block `lba` of the real drive held to begin with.
    fn base(&self, lba: u64) -> Vec<u8> {
        let mut b = vec![0u8; 512];
        let Some(v) = lba.checked_sub(self.part) else {
            if lba == 0 {
                b[446 + 4] = 0x07;
                b[446 + 8..446 + 12].copy_from_slice(&(self.part as u32).to_le_bytes());
                b[446 + 12..446 + 16].copy_from_slice(&((self.says / 512 - self.part) as u32).to_le_bytes());
                b[510] = 0x55;
                b[511] = 0xAA;
            }
            return b;
        };
        let spc = self.cluster / 512;
        let fat_bytes = if self.fs == "fat32" { 4 } else { 2 };
        if v == 0 {
            b[510] = 0x55;
            b[511] = 0xAA;
            if self.fs == "exfat" {
                b[3..11].copy_from_slice(b"EXFAT   ");
                b[80..84].copy_from_slice(&128u32.to_le_bytes());
                b[88..92].copy_from_slice(&(self.heap as u32).to_le_bytes());
                b[92..96].copy_from_slice(&(self.clusters as u32).to_le_bytes());
                b[96..100].copy_from_slice(&((2 + self.bitmap_clusters()) as u32).to_le_bytes());
                b[108] = 9;
                b[109] = spc.trailing_zeros() as u8;
            } else {
                b[3..11].copy_from_slice(b"MSDOS5.0");
                b[11..13].copy_from_slice(&512u16.to_le_bytes());
                b[13] = spc as u8;
                b[14..16].copy_from_slice(&32u16.to_le_bytes());
                b[16] = 2;
                let fat = (self.heap - 32 - if self.fs == "fat16" { 32 } else { 0 }) / 2;
                b[32..36].copy_from_slice(&((self.says / 512 - self.part) as u32).to_le_bytes());
                if self.fs == "fat32" {
                    b[36..40].copy_from_slice(&(fat as u32).to_le_bytes());
                    b[44..48].copy_from_slice(&2u32.to_le_bytes());
                } else {
                    b[17..19].copy_from_slice(&512u16.to_le_bytes());
                    b[22..24].copy_from_slice(&(fat as u16).to_le_bytes());
                }
            }
        } else if self.fs == "exfat" && v >= self.heap && v < self.heap + self.bitmap_clusters() * spc {
            // The bitmap: a bit for each cluster in use.
            let first = (v - self.heap) * 4096;
            for i in 0..4096 {
                if first + i < self.clusters && self.in_use(first + i + 2) {
                    b[(i / 8) as usize] |= 1 << (i % 8);
                }
            }
        } else if self.fs == "exfat" && v == self.heap + self.bitmap_clusters() * spc {
            // The root folder: a label, then the bitmap's entry.
            b[0] = 0x83;
            b[32] = 0x81;
            b[32 + 20..32 + 24].copy_from_slice(&2u32.to_le_bytes());
            b[32 + 24..32 + 32].copy_from_slice(&self.clusters.div_ceil(8).to_le_bytes());
        } else if self.fs != "exfat" && v >= self.map && v < self.heap {
            // The FATs (two copies), and FAT16's root folder after them.
            let fat = (self.heap - 32 - if self.fs == "fat16" { 32 } else { 0 }) / 2;
            let per = 512 / fat_bytes;
            let k = (v - self.map) % fat;
            if v - self.map < 2 * fat {
                for i in 0..per {
                    let c = k * per + i;
                    if c < 2 || (c < self.clusters + 2 && self.in_use(c)) {
                        b[(i * fat_bytes) as usize..((i + 1) * fat_bytes) as usize].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes()[..fat_bytes as usize]);
                    }
                }
            }
        } else {
            // Files, and what old files left in the empty space: never just zeros.
            let mut x = lba.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            for part in b.chunks_mut(8) {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                part.copy_from_slice(&x.to_le_bytes());
            }
        }
        b
    }

    /// Where block `lba` really is (None: nowhere).
    fn real(&self, lba: u64) -> Option<u64> {
        let at = lba * 512;
        match self.fake {
            Fake::Genuine => Some(lba),
            Fake::Limbo(real, _) => (at < real).then_some(lba),
            Fake::Wrap(w) => Some(at % w / 512),
            Fake::Chain(w, real) => (at % w < real).then_some(at % w / 512),
        }
    }

    /// How many blocks of the real drive aren't as they were at the start.
    fn changed(&self) -> usize {
        self.written.iter().filter(|(lba, data)| **data != self.base(**lba)).count()
    }
}

impl BlockDev for Pretend {
    fn block_size(&self) -> usize {
        512
    }
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), FsError> {
        for (i, out) in buf.chunks_mut(512).enumerate() {
            let l = lba + i as u64;
            if l * 512 >= self.says {
                return Err(FsError::Io);
            }
            self.reads += 1;
            if let Some((_, data)) = self.recent.iter().rev().find(|(r, _)| *r == l) {
                out.copy_from_slice(data);
                continue;
            }
            match self.real(l) {
                Some(p) => out.copy_from_slice(&self.written.get(&p).cloned().unwrap_or_else(|| self.base(p))),
                None => match self.fake {
                    Fake::Limbo(_, 1) => out.fill(0xFF),
                    Fake::Limbo(_, 2) => {
                        for b in out.iter_mut() {
                            self.noise = self.noise.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                            *b = (self.noise >> 33) as u8;
                        }
                    }
                    _ => out.fill(0),
                },
            }
        }
        Ok(())
    }
    fn write_blocks(&mut self, lba: u64, buf: &[u8]) -> Result<(), FsError> {
        if self.read_only {
            return Err(FsError::Io);
        }
        for (i, data) in buf.chunks(512).enumerate() {
            let l = lba + i as u64;
            if l * 512 >= self.says {
                return Err(FsError::Io);
            }
            self.writes += 1;
            if self.cache > 0 {
                self.recent.push_back((l, data.to_vec()));
                if self.recent.len() > self.cache {
                    self.recent.pop_front();
                }
            }
            match self.real(l) {
                Some(p) if !self.stuck.iter().any(|(a, b)| (*a..*b).contains(&(p * 512))) => {
                    self.written.insert(p, data.to_vec());
                }
                Some(_) => {}
                None if matches!(self.fake, Fake::Limbo(_, 3)) => return Err(FsError::Io),
                None => {}
            }
        }
        Ok(())
    }
}

/// `cdtest drivecheck`: Theos's check of a drive's real size (src/drivecheck.rs) on pretend
/// drives: genuine ones, fakes of each kind, worn ones. Each must get the right verdict, and
/// be left exactly as it was. `cdtest drivecheck <image>`: the same on a real FAT or exFAT
/// image, which must come out genuine and unchanged.
fn drivecheck_test(image: Option<&str>) {
    use drivecheck::Verdict;
    const GB: u64 = 1 << 30;
    const MB: u64 = 1 << 20;
    fn run(dev: &mut dyn BlockDev, start: u64, blocks: u64, stop_after: Option<usize>) -> (Verdict, usize) {
        let nonce = 0x5EED_0000_0000_0001 ^ blocks;
        if stop_after.is_none() {
            // In one go, as the boot option "selftest=drivecheck" does.
            return (drivecheck::run(dev, start, blocks, nonce), 0);
        }
        let mut check = match drivecheck::Check::new(dev, start, blocks, nonce) {
            Ok(c) => c,
            Err(why) => return (Verdict::CantCheck(why), 0),
        };
        let (mut steps, mut last) = (0, 0);
        loop {
            if let Some(v) = check.step(dev) {
                return (v, steps);
            }
            steps += 1;
            assert!(check.percent() <= 100 && (check.percent() >= last || check.percent() == 80), "progress goes backwards");
            last = check.percent();
            if stop_after == Some(steps) {
                check.stop();
            }
        }
    }
    if let Some(image) = image {
        let data = std::fs::read(image).expect("image");
        let blocks = data.len() as u64 / 512;
        let before = crc32(&data);
        // The volume: the first partition of an MBR, or the whole image.
        let start = if &data[512..520] == b"EFI PART" {
            // The first partition of a GPT whose type isn't the EFI system partition's.
            data[1024..].chunks(128).take(32).find(|e| e[0] != 0 && e[0] != 0x28).map_or(0, |e| u64::from_le_bytes(e[32..40].try_into().unwrap()))
        } else if data[510..512] == [0x55, 0xAA] && &data[3..11] != b"EXFAT   " && data[11..13] != [0, 2] {
            u32::from_le_bytes(data[454..458].try_into().unwrap()) as u64
        } else {
            0
        };
        let mut dev = Disk(data, 0);
        let (v, steps) = run(&mut dev, start, blocks, Some(usize::MAX));
        let same = crc32(&dev.0) == before;
        println!("{image}: {v:?} in {steps} steps; the image is {}", if same { "unchanged" } else { "CHANGED" });
        std::process::exit((!same || !matches!(v, Verdict::Genuine { .. } | Verdict::Partly { .. })) as i32);
    }
    // Which clusters hold files: (the cluster, counted from 0; how many there are).
    fn empty(_: u64, _: u64) -> bool {
        false
    }
    fn first_third(c: u64, n: u64) -> bool {
        c < n / 3
    }
    fn scattered(c: u64, n: u64) -> bool {
        c < n / 10 || c % 7 < 3
    }
    fn sprinkled(c: u64, _: u64) -> bool {
        c % 7 < 3
    }
    fn around_the_end(c: u64, _: u64) -> bool {
        // (128 KiB clusters.)
        c % 5 == 0 || (c > 6 * 8192 && c < 9 * 8192)
    }
    fn end_full(c: u64, n: u64) -> bool {
        c >= n / 2
    }
    fn nearly_full(c: u64, n: u64) -> bool {
        c % (n / 5) != 17
    }
    fn full(_: u64, _: u64) -> bool {
        true
    }
    type Setup = fn(&mut Pretend);
    type Want = fn(&Verdict, &Pretend) -> bool;
    fn holds(v: &Verdict, real: u64, slack: u64) -> bool {
        matches!(v, Verdict::Fake { holds, at_most: false, .. } if *holds <= real && *holds + slack >= real)
    }
    let cases: Vec<(&str, &'static str, u64, Fake, fn(u64, u64) -> bool, Setup, Want)> = vec![
        ("genuine 64 GB exFAT, empty", "exfat", 64 * GB, Fake::Genuine, empty, |_| {}, |v, _| matches!(v, Verdict::Genuine { .. })),
        ("genuine 32 GB FAT32, a third full", "fat32", 32 * GB, Fake::Genuine, first_third, |_| {}, |v, _| matches!(v, Verdict::Genuine { .. })),
        ("genuine 2 GB FAT16, files all over", "fat16", 2 * GB, Fake::Genuine, scattered, |_| {}, |v, _| matches!(v, Verdict::Genuine { .. })),
        ("genuine 256 GB exFAT, files all over", "exfat", 256 * GB, Fake::Genuine, scattered, |_| {}, |v, _| matches!(v, Verdict::Genuine { .. })),
        ("genuine 64 GB exFAT, the second half full", "exfat", 64 * GB, Fake::Genuine, end_full, |_| {}, |v, _| matches!(v, Verdict::Partly { upto, .. } if *upto > 31 * GB && *upto < 33 * GB)),
        ("genuine 16 GB FAT32, nearly full", "fat32", 16 * GB, Fake::Genuine, nearly_full, |_| {}, |v, _| matches!(v, Verdict::CantCheck(_))),
        ("genuine 16 GB exFAT, full", "exfat", 16 * GB, Fake::Genuine, full, |_| {}, |v, _| matches!(v, Verdict::CantCheck(_))),
        ("genuine 64 GB exFAT with a memory of recent writes", "exfat", 64 * GB, Fake::Genuine, scattered, |d| d.cache = 2048, |v, _| matches!(v, Verdict::Genuine { .. })),
        ("fake: says 64 GB, keeps 7.45 GB (reads zeros)", "exfat", 64 * GB, Fake::Limbo(7_998_537_728, 0), empty, |_| {}, |v, _| holds(v, 7_998_537_728, 2 * MB)),
        ("fake: says 256 GB, keeps 7.45 GB (reads FF)", "exfat", 256 * GB, Fake::Limbo(7_998_537_728, 1), sprinkled, |_| {}, |v, _| holds(v, 7_998_537_728, 8 * MB)),
        ("fake: says 2 TB, keeps 3.7 GB (reads noise)", "exfat", 2000 * GB, Fake::Limbo(3_999_268_864, 2), sprinkled, |_| {}, |v, _| holds(v, 3_999_268_864, 64 * MB)),
        ("fake: says 64 GB, keeps 7.45 GB, with 21 GB of files \"on\" it", "exfat", 64 * GB, Fake::Limbo(7_998_537_728, 0), first_third, |_| {}, |v, _| matches!(v, Verdict::Fake { holds, at_most: true, .. } if *holds > 21 * GB && *holds < 22 * GB)),
        ("fake: says 64 GB, keeps 7.45 GB, files up to 6 GB and from 9 GB", "exfat", 64 * GB, Fake::Limbo(7_998_537_728, 0), around_the_end, |_| {}, |v, _| holds(v, 7_998_537_728, 2 * GB)),
        ("fake: says 32 GB FAT32, keeps 1.9 GB", "fat32", 32 * GB, Fake::Limbo(2_000_000_000, 0), empty, |_| {}, |v, _| holds(v, 2_000_000_000, MB)),
        ("fake: says 128 GB, keeps 14.6 GB, writes past that fail", "exfat", 128 * GB, Fake::Limbo(15_700_000_000, 3), sprinkled, |_| {}, |v, _| holds(v, 15_700_000_000, 600 * MB)),
        ("fake: says 64 GB, keeps 7.45 GB, remembers the last 1 MB written", "exfat", 64 * GB, Fake::Limbo(7_998_537_728, 0), sprinkled, |d| d.cache = 2048, |v, _| holds(v, 7_998_537_728, 8 * MB)),
        ("fake: says 64 GB, keeps 7.45 GB, remembers the last 1.9 MB written", "exfat", 64 * GB, Fake::Limbo(7_998_537_728, 0), empty, |d| d.cache = 3900, |v, _| holds(v, 7_998_537_728, 8 * MB)),
        ("fake: says 64 GB, wraps round at 8 GB", "exfat", 64 * GB, Fake::Wrap(8 * GB), first_third, |_| {}, |v, _| holds(v, 8 * GB, 0)),
        ("fake: says 12 GB, wraps round at 8 GB", "fat32", 12 * GB, Fake::Wrap(8 * GB), scattered, |_| {}, |v, _| holds(v, 8 * GB, 0)),
        ("fake: says 2 GB FAT16, wraps round at 512 MB", "fat16", 2 * GB, Fake::Wrap(512 * MB), scattered, |_| {}, |v, _| holds(v, 512 * MB, 0)),
        ("fake: says 500 GB, wraps round at 4 GB", "exfat", 500 * GB, Fake::Wrap(4 * GB), scattered, |_| {}, |v, _| holds(v, 4 * GB, 0)),
        ("fake: says 128 GB, wraps round at 16 GB, keeps 14 GB", "exfat", 128 * GB, Fake::Chain(16 * GB, 14 * GB), scattered, |_| {}, |v, _| holds(v, 14 * GB, 600 * MB)),
        ("worn: 64 GB with three bad patches", "exfat", 64 * GB, Fake::Genuine, scattered, |d| d.stuck = vec![(5 * GB, 5 * GB + 600 * MB), (20 * GB, 20 * GB + 300 * MB), (41 * GB, 41 * GB + 800 * MB)], |v, _| matches!(v, Verdict::Faulty { bad, tried } if *bad >= 3 && *bad <= 9 && *tried > 200)),
        ("worn: 32 GB with one bad patch at the very end", "exfat", 32 * GB, Fake::Genuine, empty, |d| d.stuck = vec![(32 * GB - 4 * MB, 32 * GB)], |v, _| matches!(v, Verdict::Faulty { bad: 1, .. }) || holds(v, 32 * GB - 4 * MB, 600 * MB)),
        ("write-protected 8 GB card", "fat32", 8 * GB, Fake::Genuine, scattered, |d| d.read_only = true, |v, _| matches!(v, Verdict::Faulty { bad, tried } if bad == tried)),
        ("keeps nothing at all", "exfat", 16 * GB, Fake::Limbo(1 << 40, 0), sprinkled, |d| d.stuck = vec![(0, 1 << 40)], |v, _| matches!(v, Verdict::Faulty { bad, tried } if bad == tried)),
    ];
    let mut bad = 0;
    for (name, fs, says, fake, used, setup, want) in cases {
        let mut dev = Pretend::new(fs, says, fake, used);
        setup(&mut dev);
        let t = std::time::Instant::now();
        let part = dev.part;
        // (Step by step, never stopped: the progress shown is checked on the way.)
        let (v, steps) = run(&mut dev, part, says / 512, Some(usize::MAX));
        let (ok, changed) = (want(&v, &dev), dev.changed());
        if !ok || changed != 0 {
            bad += 1;
        }
        println!("{}  {name}: {v:?} ({steps} steps, {} blocks read, {} written, {:.2} s){}", if ok && changed == 0 { "ok  " } else { "FAIL" }, dev.reads, dev.writes, t.elapsed().as_secs_f64(), if changed != 0 { format!("; {changed} BLOCKS NOT AS THEY WERE") } else { String::new() });
    }
    // Stopped at every point along the way: always put back.
    for (name, fake) in [("genuine", Fake::Genuine), ("wraps round", Fake::Wrap(8 * GB))] {
        let (mut stopped, mut wrong) = (0, 0);
        for at in 1..400 {
            let mut dev = Pretend::new("exfat", 64 * GB, fake, scattered);
            let part = dev.part;
            let (v, _) = run(&mut dev, part, 64 * GB / 512, Some(at));
            stopped += (v == Verdict::Stopped) as usize;
            wrong += (dev.changed() != 0) as usize;
        }
        println!("{}  {name}, stopped after each of 399 steps: stopped {stopped} times, left changed {wrong} times", if wrong == 0 && stopped > 100 { "ok  " } else { "FAIL" });
        bad += (wrong != 0 || stopped <= 100) as usize;
    }
    // In one go, as the boot option "selftest=drivecheck" does.
    let mut dev = Pretend::new("exfat", 64 * GB, Fake::Wrap(8 * GB), scattered);
    let part = dev.part;
    let (v, _) = run(&mut dev, part, 64 * GB / 512, None);
    let ok = holds(&v, 8 * GB, 0) && dev.changed() == 0;
    println!("{}  in one go: {v:?}", if ok { "ok  " } else { "FAIL" });
    bad += !ok as usize;
    // Not a FAT or exFAT volume.
    let mut ntfs = vec![0u8; 64 << 20];
    ntfs[3..11].copy_from_slice(b"NTFS    ");
    ntfs[510] = 0x55;
    ntfs[511] = 0xAA;
    let mut dev = Disk(ntfs, 0);
    let (v, _) = run(&mut dev, 0, (64 << 20) / 512, None);
    println!("{}  an NTFS drive: {v:?}", if matches!(v, Verdict::CantCheck(_)) { "ok  " } else { "FAIL" });
    bad += !matches!(v, Verdict::CantCheck(_)) as usize;
    println!("{}", if bad == 0 { String::from("all as they should be") } else { format!("{bad} wrong") });
    std::process::exit((bad != 0) as i32);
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
    if args.get(1).map(|s| s.as_str()) == Some("drivecheck") {
        return drivecheck_test(args.get(2).map(|s| s.as_str()));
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
