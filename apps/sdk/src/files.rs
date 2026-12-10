//! Files, as the kernel's code names them: `fs::DirEntry`, `fs::FsError`,
//! `library::Storage`, `usb::Usb`. Here each operation is a call (`call::FS`) done on the
//! first core; an entry's `first_cluster` holds the handle Solon gave it (`appabi::wire`),
//! nothing else of where it is on a disk, so an app reaches only what it has been shown. A
//! program needs the files right for any of it.

use crate::abi::wire::{op, R, W, BAD, OK};
use crate::abi::call;
use alloc::string::String;
use alloc::vec::Vec;

pub mod fs {
    //! Entries and errors.

    use alloc::string::String;
    use alloc::vec::Vec;

    /// A file or folder: its handle in `first_cluster`.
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

    /// Largest file loaded into memory.
    pub const MAX_FILE: u64 = 128 * 1024 * 1024;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum FsError {
        Io,
        Corrupt,
        TooBig,
        ReadOnly,
        Full,
        Exists,
        Locked,
        NeedsKey,
    }

    impl FsError {
        pub fn message(self) -> &'static str {
            match self {
                FsError::Io => "Couldn't read the drive",
                FsError::Corrupt => "The drive's file system looks damaged",
                FsError::TooBig => "File is too large",
                FsError::ReadOnly => "This drive is read-only",
                FsError::Full => "Solon storage is full",
                FsError::Exists => "A file with that name already exists",
                FsError::Locked => "Kids mode keeps the family's files as they are",
                FsError::NeedsKey => "This drive is locked with BitLocker",
            }
        }

        pub(crate) fn from_code(c: u8) -> FsError {
            [FsError::Io, FsError::Corrupt, FsError::TooBig, FsError::ReadOnly, FsError::Full, FsError::Exists, FsError::Locked, FsError::NeedsKey].get(c.wrapping_sub(1) as usize).copied().unwrap_or(FsError::Io)
        }
    }

    /// A file being written a piece at a time.
    pub struct Pending {
        pub len: u64,
        pub(crate) id: u32,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum FsKind {
        Fat12,
        Fat16,
        Fat32,
        ExFat,
        Iso9660,
        Udf,
        AudioCd,
        Ntfs,
        Ext2,
        Ext3,
        Ext4,
        HfsPlus,
        BitLocker,
    }

    impl FsKind {
        pub fn name(self) -> &'static str {
            ["FAT12", "FAT16", "FAT32", "exFAT", "ISO 9660", "UDF", "Audio CD", "NTFS", "ext2", "ext3", "ext4", "HFS+", "BitLocker (locked)"][self as usize]
        }

        pub(crate) fn from_code(c: u8) -> Option<FsKind> {
            use FsKind::*;
            [Fat12, Fat16, Fat32, ExFat, Iso9660, Udf, AudioCd, Ntfs, Ext2, Ext3, Ext4, HfsPlus, BitLocker].get(c as usize).copied()
        }
    }

    /// Names in the order people expect: "IMG_2" before "IMG_10", any case.
    pub fn natural_cmp(a: &str, b: &str) -> core::cmp::Ordering {
        use core::cmp::Ordering;
        let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
        loop {
            match (x.peek().copied(), y.peek().copied()) {
                (None, None) => return Ordering::Equal,
                (None, _) => return Ordering::Less,
                (_, None) => return Ordering::Greater,
                (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                    let mut n1: u64 = 0;
                    while let Some(c) = x.peek().copied().filter(|c| c.is_ascii_digit()) {
                        n1 = n1.saturating_mul(10).saturating_add(c as u64 - '0' as u64);
                        x.next();
                    }
                    let mut n2: u64 = 0;
                    while let Some(d) = y.peek().copied().filter(|c| c.is_ascii_digit()) {
                        n2 = n2.saturating_mul(10).saturating_add(d as u64 - '0' as u64);
                        y.next();
                    }
                    if n1 != n2 {
                        return n1.cmp(&n2);
                    }
                }
                (Some(c), Some(d)) => {
                    let (lc, ld) = (c.to_ascii_lowercase(), d.to_ascii_lowercase());
                    if lc != ld {
                        return lc.cmp(&ld);
                    }
                    x.next();
                    y.next();
                }
            }
        }
    }
}

use fs::{DirEntry, FsError, Pending};

/// One file operation: its reply (the status byte read, the rest to decode).
fn ask(req: &W) -> Result<Vec<u8>, FsError> {
    let mut buf: Vec<u8> = alloc::vec![0; 64 * 1024];
    loop {
        let (n, need) = crate::sys4(call::FS, req.0.as_ptr() as u64, req.0.len() as u64, buf.as_mut_ptr() as u64, buf.len() as u64);
        if n == call::NONE {
            if need == 0 {
                return Err(FsError::Io);
            }
            buf = alloc::vec![0; need as usize];
            continue;
        }
        buf.truncate(n as usize);
        return match buf.first().copied() {
            Some(OK) => {
                buf.remove(0);
                Ok(buf)
            }
            Some(BAD) | None => Err(FsError::Io),
            Some(c) => Err(FsError::from_code(c)),
        };
    }
}

fn entry_of(r: &mut R) -> Option<DirEntry> {
    let (h, is_dir, size, mtime, name) = r.entry()?;
    Some(DirEntry { name, is_dir, size, first_cluster: h, contiguous: false, loc: Vec::new(), mtime })
}

fn one(req: &W) -> Result<DirEntry, FsError> {
    let b = ask(req)?;
    entry_of(&mut R::new(&b)).ok_or(FsError::Io)
}

fn many(req: &W) -> Result<Vec<DirEntry>, FsError> {
    let b = ask(req)?;
    let mut r = R::new(&b);
    let n = r.u32().ok_or(FsError::Io)?;
    (0..n).map(|_| entry_of(&mut r).ok_or(FsError::Io)).collect()
}

fn bytes(req: &W) -> Result<Vec<u8>, FsError> {
    let b = ask(req)?;
    R::new(&b).bytes().map(|b| b.to_vec()).ok_or(FsError::Io)
}

fn pairs(req: &W) -> Vec<(DirEntry, DirEntry)> {
    let Ok(b) = ask(req) else { return Vec::new() };
    let mut r = R::new(&b);
    let n = r.u32().unwrap_or(0);
    let mut out = Vec::new();
    for _ in 0..n {
        let (Some(d), Some(f)) = (entry_of(&mut r), entry_of(&mut r)) else { break };
        out.push((d, f));
    }
    out
}

pub mod library {
    //! Solon storage, as the kernel's `library::Storage` is used.

    use super::*;

    pub struct Storage {
        /// There is Solon storage (as when this was made: `refresh`).
        pub library: Option<()>,
    }

    impl Default for Storage {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Storage {
        pub fn new() -> Storage {
            let mut s = Storage { library: None };
            s.refresh();
            s
        }

        /// Whether there's Solon storage, asked again.
        pub fn refresh(&mut self) {
            let has = ask(W::new().u8(op::HAS)).is_ok_and(|b| b.first() == Some(&1));
            self.library = has.then_some(());
        }

        pub fn root(&mut self, _usb: &mut super::usb::Usb) -> Result<DirEntry, FsError> {
            one(W::new().u8(op::ROOT))
        }
        pub fn videos_dir(&mut self, _usb: &mut super::usb::Usb) -> Result<DirEntry, FsError> {
            one(W::new().u8(op::VIDEOS_DIR))
        }
        pub fn documents_dir(&mut self, _usb: &mut super::usb::Usb) -> Result<DirEntry, FsError> {
            one(W::new().u8(op::DOCUMENTS_DIR))
        }
        pub fn import_folder(&mut self, _usb: &mut super::usb::Usb, source: &str) -> Result<DirEntry, FsError> {
            one(W::new().u8(op::IMPORT_FOLDER).str(source))
        }
        pub fn list(&mut self, _usb: &mut super::usb::Usb, dir: &DirEntry) -> Result<Vec<DirEntry>, FsError> {
            many(W::new().u8(op::LIST).u32(dir.first_cluster))
        }
        pub fn read_file(&mut self, _usb: &mut super::usb::Usb, file: &DirEntry) -> Result<Vec<u8>, FsError> {
            bytes(W::new().u8(op::READ).u32(file.first_cluster))
        }
        pub fn read_part(&mut self, _usb: &mut super::usb::Usb, file: &DirEntry, offset: u64, len: usize) -> Result<Vec<u8>, FsError> {
            bytes(W::new().u8(op::READ_PART).u32(file.first_cluster).u64(offset).u32(len as u32))
        }
        pub fn save_file(&mut self, _usb: &mut super::usb::Usb, dir: &DirEntry, old: Option<&DirEntry>, name: &str, data: &[u8]) -> Result<DirEntry, FsError> {
            one(W::new().u8(op::SAVE).u32(dir.first_cluster).u32(old.map_or(0, |o| o.first_cluster)).str(name).bytes(data))
        }
        pub fn create_in(&mut self, _usb: &mut super::usb::Usb, dir: &DirEntry, name: &str, data: &[u8]) -> Result<DirEntry, FsError> {
            one(W::new().u8(op::CREATE).u32(dir.first_cluster).str(name).bytes(data))
        }
        pub fn mkdir_in(&mut self, _usb: &mut super::usb::Usb, parent: &DirEntry, name: &str) -> Result<DirEntry, FsError> {
            one(W::new().u8(op::MKDIR).u32(parent.first_cluster).str(name))
        }
        pub fn names_in(&mut self, _usb: &mut super::usb::Usb, dir: &DirEntry) -> Result<Vec<(String, u64)>, FsError> {
            let b = ask(W::new().u8(op::NAMES).u32(dir.first_cluster))?;
            let mut r = R::new(&b);
            let n = r.u32().ok_or(FsError::Io)?;
            (0..n).map(|_| (|| Some((r.str()?, r.u64()?)))().ok_or(FsError::Io)).collect()
        }
        /// Every file (in what folder), those `want` takes.
        pub fn all_files(&mut self, _usb: &mut super::usb::Usb, want: &dyn Fn(&str) -> bool) -> Vec<(DirEntry, DirEntry)> {
            pairs(W::new().u8(op::ALL).u8(0)).into_iter().filter(|(_, f)| want(&f.name)).collect()
        }
        pub fn all_photos(&mut self, _usb: &mut super::usb::Usb) -> Vec<(DirEntry, DirEntry)> {
            pairs(W::new().u8(op::ALL).u8(1))
        }
        pub fn all_documents(&mut self, _usb: &mut super::usb::Usb) -> Vec<(DirEntry, DirEntry)> {
            pairs(W::new().u8(op::ALL).u8(2))
        }
        pub fn begin_file(&mut self, _usb: &mut super::usb::Usb, dir: &DirEntry, name: &str, len: u64) -> Result<Pending, FsError> {
            let b = ask(W::new().u8(op::BEGIN).u32(dir.first_cluster).str(name).u64(len))?;
            Ok(Pending { len, id: R::new(&b).u32().ok_or(FsError::Io)? })
        }
        pub fn write_part(&mut self, _usb: &mut super::usb::Usb, p: &Pending, offset: u64, data: &[u8]) -> Result<(), FsError> {
            ask(W::new().u8(op::PART).u32(p.id).u64(offset).bytes(data)).map(|_| ())
        }
        pub fn finish_file(&mut self, _usb: &mut super::usb::Usb, p: Pending) -> Result<DirEntry, FsError> {
            one(W::new().u8(op::FINISH).u32(p.id))
        }
        pub fn abort_file(&mut self, _usb: &mut super::usb::Usb, p: Pending) -> Result<(), FsError> {
            ask(W::new().u8(op::ABORT).u32(p.id)).map(|_| ())
        }
        /// Photos' editing (`wire::op::BACKUP_OF` ...): whether a copy of the original is
        /// kept, the original put back, the file replaced by an edited one (the original
        /// kept), an edited copy beside it, into the Recycle bin and back.
        pub fn backup_of(&mut self, _usb: &mut super::usb::Usb, dir: &DirEntry, entry: &DirEntry) -> bool {
            ask(W::new().u8(op::BACKUP_OF).u32(dir.first_cluster).u32(entry.first_cluster)).ok().and_then(|b| b.first().copied()) == Some(1)
        }
        pub fn revert(&mut self, _usb: &mut super::usb::Usb, dir: &DirEntry, entry: &DirEntry) -> Result<DirEntry, FsError> {
            one(W::new().u8(op::REVERT).u32(dir.first_cluster).u32(entry.first_cluster))
        }
        pub fn replace(&mut self, _usb: &mut super::usb::Usb, dir: &DirEntry, entry: &DirEntry, data: &[u8], ext: &str) -> Result<DirEntry, FsError> {
            one(W::new().u8(op::REPLACE).u32(dir.first_cluster).u32(entry.first_cluster).str(ext).bytes(data))
        }
        pub fn save_copy(&mut self, _usb: &mut super::usb::Usb, dir: Option<&DirEntry>, name: &str, data: &[u8], ext: &str) -> Result<(DirEntry, DirEntry), FsError> {
            let b = ask(W::new().u8(op::SAVE_COPY).u32(dir.map_or(0, |d| d.first_cluster)).str(name).str(ext).bytes(data))?;
            let mut r = R::new(&b);
            Ok((entry_of(&mut r).ok_or(FsError::Io)?, entry_of(&mut r).ok_or(FsError::Io)?))
        }
        pub fn recycle_in(&mut self, _usb: &mut super::usb::Usb, dir: &DirEntry, entry: &DirEntry) -> Result<String, FsError> {
            let b = ask(W::new().u8(op::RECYCLE).u32(dir.first_cluster).u32(entry.first_cluster))?;
            R::new(&b).str().ok_or(FsError::Io)
        }
        pub fn unrecycle(&mut self, _usb: &mut super::usb::Usb, name: &str) -> Result<String, FsError> {
            let b = ask(W::new().u8(op::UNRECYCLE).str(name))?;
            R::new(&b).str().ok_or(FsError::Io)
        }
        /// The photos the boot loader loaded with Solon (when there's no Solon storage).
        pub fn loaded_photos(&mut self) -> Vec<DirEntry> {
            many(W::new().u8(op::LOADED_PHOTOS)).unwrap_or_default()
        }
        /// One of the files in the storage's top folder its program may use.
        pub fn read_root_file(&mut self, _usb: &mut super::usb::Usb, name: &str) -> Option<Vec<u8>> {
            crate::read_file(name)
        }
        pub fn write_root_file(&mut self, _usb: &mut super::usb::Usb, name: &str, data: &[u8]) -> Result<(), FsError> {
            crate::write_file(name, data).then_some(()).ok_or(FsError::Io)
        }
    }

    /// The Recycle bin's folder in Solon storage (lists leave it out).
    pub const BIN: &str = "Recycle bin";

    /// A spreadsheet (what Spreadsheets lists).
    pub fn is_document(name: &str) -> bool {
        let n = name.to_ascii_lowercase();
        (n.ends_with(".xlsx") || n.ends_with(".csv")) && !n.starts_with("~$")
    }

    /// The files in a folder of the drive Solon started from (the books that come on the
    /// stick), as the kernel's `display::boot_folder` gives them.
    pub fn boot_folder(folder: &str) -> Result<Vec<DirEntry>, alloc::string::String> {
        super::many(super::W::new().u8(super::op::BOOT_LIST).str(folder)).map_err(|e| alloc::string::String::from(e.message()))
    }

    /// Part of one of them.
    pub fn boot_read_part(file: &DirEntry, offset: u64, len: usize) -> Option<Vec<u8>> {
        super::bytes(super::W::new().u8(super::op::READ_PART).u32(file.first_cluster).u64(offset).u32(len as u32)).ok()
    }

    /// The name a file gets in a folder that has these (name, size): itself, or "name (2).ext"
    /// and so on; None if a file of that name and size is there already.
    pub fn unique_name(existing: &[(String, u64)], name: &str, size: u64) -> Option<String> {
        let (stem, ext) = match name.rfind('.') {
            Some(i) if i > 0 => (&name[..i], &name[i..]),
            _ => (name, ""),
        };
        let mut candidate = String::from(name);
        for n in 2..10_000 {
            match existing.iter().find(|(e, _)| e.eq_ignore_ascii_case(&candidate)) {
                None => return Some(candidate),
                Some((_, s)) if *s == size && n == 2 => return None,
                Some(_) => candidate = alloc::format!("{} ({}){}", stem, n, ext),
            }
        }
        None
    }

    /// "IMG_0001.JPG" -> "IMG_0001"
    pub fn stem(name: &str) -> &str {
        match name.rfind('.') {
            Some(i) if i > 0 => &name[..i],
            _ => name,
        }
    }
}

pub mod usb {
    //! USB drives, phones and discs, as the kernel's `usb::Usb` is used.

    use super::*;

    #[derive(Default)]
    pub struct Usb;

    pub struct UsbSource {
        pub drive: u32,
        pub vol: usize,
        pub label: String,
        pub phone: bool,
        pub disc: bool,
    }

    impl Usb {
        pub fn new() -> Usb {
            Usb
        }

        /// Every browsable volume and phone storage (not Solon's own stick).
        pub fn sources(&self) -> Vec<UsbSource> {
            let Ok(b) = ask(W::new().u8(op::SOURCES)) else { return Vec::new() };
            let mut r = R::new(&b);
            let n = r.u32().unwrap_or(0);
            let mut out = Vec::new();
            for _ in 0..n {
                let (Some(drive), Some(vol), Some(label), Some(phone), Some(disc)) = (r.u32(), r.u32(), r.str(), r.u8(), r.u8()) else { break };
                out.push(UsbSource { drive, vol: vol as usize, label, phone: phone != 0, disc: disc != 0 });
            }
            out
        }
        pub fn source_root(&self, drive: u32, vol: usize) -> Option<DirEntry> {
            one(W::new().u8(op::USB_ROOT).u32(drive).u32(vol as u32)).ok()
        }
        pub fn is_phone(&self, drive: u32) -> bool {
            ask(W::new().u8(op::IS_PHONE).u32(drive)).is_ok_and(|b| b.first() == Some(&1))
        }
        pub fn volume_kind(&self, drive: u32, vol: usize) -> Option<fs::FsKind> {
            ask(W::new().u8(op::USB_KIND).u32(drive).u32(vol as u32)).ok().and_then(|b| fs::FsKind::from_code(*b.first()?))
        }
        pub fn list(&mut self, _drive: u32, _vol: usize, dir: &DirEntry) -> Result<Vec<DirEntry>, FsError> {
            many(W::new().u8(op::LIST).u32(dir.first_cluster))
        }
        pub fn read_file(&mut self, _drive: u32, _vol: usize, file: &DirEntry) -> Result<Vec<u8>, FsError> {
            bytes(W::new().u8(op::READ).u32(file.first_cluster))
        }
        pub fn read_part(&mut self, _drive: u32, file: &DirEntry, offset: u64, len: usize) -> Result<Vec<u8>, FsError> {
            bytes(W::new().u8(op::READ_PART).u32(file.first_cluster).u64(offset).u32(len as u32))
        }
        pub fn drive_read_part(&mut self, _drive: u32, _vol: usize, file: &DirEntry, offset: u64, len: usize) -> Result<Vec<u8>, FsError> {
            bytes(W::new().u8(op::READ_PART).u32(file.first_cluster).u64(offset).u32(len as u32))
        }
        pub fn read_span(&mut self, drive: u32, vol: usize, file: &DirEntry, offset: u64, len: usize) -> Result<Vec<u8>, FsError> {
            self.drive_read_part(drive, vol, file, offset, len)
        }
    }
}

/// One of the app's own files (each person has their own), if there is one.
pub fn read_own(name: &str) -> Option<Vec<u8>> {
    let mut buf: Vec<u8> = alloc::vec![0; 64 * 1024];
    loop {
        let n = crate::sys4(call::OWN_READ, name.as_ptr() as u64, name.len() as u64, buf.as_mut_ptr() as u64, buf.len() as u64).0;
        if n == call::NONE {
            return None;
        }
        if n as usize <= buf.len() {
            buf.truncate(n as usize);
            return Some(buf);
        }
        buf = alloc::vec![0; n as usize];
    }
}

/// One of the app's own files written whole.
pub fn write_own(name: &str, data: &[u8]) -> bool {
    crate::sys4(call::OWN_WRITE, name.as_ptr() as u64, name.len() as u64, data.as_ptr() as u64, data.len() as u64).0 == 0
}

/// A photo (JPEG) kept in Photos > `folder`, where Photos sees it at once: the name it got.
pub fn save_photo(folder: &str, name: &str, jpeg: &[u8]) -> bool {
    let mut w = W::new();
    w.str(folder).str(name).bytes(jpeg);
    crate::sys(call::SAVE_PHOTO, w.0.as_ptr() as u64, w.0.len() as u64, 0).0 == 0
}

/// The settings, as Settings.txt holds them ("name=value" a line).
pub fn settings_text() -> String {
    let mut buf: Vec<u8> = alloc::vec![0; 16 * 1024];
    let n = crate::sys(call::SETTINGS, buf.as_mut_ptr() as u64, buf.len() as u64, 0).0;
    buf.truncate((n as usize).min(buf.len()));
    String::from_utf8(buf).unwrap_or_default()
}

/// One setting's value from `settings_text`.
pub fn setting(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == key).map(|(_, v)| String::from(v.trim())))
}
