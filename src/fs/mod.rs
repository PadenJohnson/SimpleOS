//! File systems on block devices: partition tables, FAT12/16/32 and exFAT (read-only),
//! plus exFAT writing for Solon's own library partition; NTFS (Windows drives), ext2/3/4
//! (Linux) and HFS+ (Macs), all read-only; ISO 9660 and UDF for discs.

pub mod exfat;
pub mod fat;
pub mod part;
pub mod iso;
pub mod udf;
pub mod ntfs;
pub mod ext4;
pub mod ext4w;
pub mod hfsplus;
pub mod hfsw;
mod hfs_tables;
pub mod bitlocker;
pub mod audiocd;

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// Anything that can read whole blocks (a USB drive, an internal disk...).
/// Writing is opt-in: devices that don't implement it (USB drives) can never be written.
pub trait BlockDev {
    fn block_size(&self) -> usize;
    /// Read `buf.len() / block_size` blocks starting at `lba`.
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), FsError>;
    /// Write `buf.len() / block_size` blocks starting at `lba`.
    fn write_blocks(&mut self, _lba: u64, _buf: &[u8]) -> Result<(), FsError> {
        Err(FsError::ReadOnly)
    }
    /// Make sure everything written so far is on stable storage.
    fn flush(&mut self) -> Result<(), FsError> {
        Ok(())
    }
    /// CD audio: `count` raw 2352-byte sectors from `lba` (CD drives only).
    fn read_audio(&mut self, _lba: u64, _count: usize, _buf: &mut [u8]) -> Result<(), FsError> {
        Err(FsError::Io)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsError {
    Io,
    Corrupt,
    TooBig,
    ReadOnly,
    Full,
    Exists,
    /// Kids mode: family files can't be changed or removed.
    Locked,
    /// Locked with BitLocker: its recovery key or password is needed.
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsKind {
    Fat12,
    Fat16,
    Fat32,
    ExFat,
    /// CDs and DVDs (and .iso files).
    Iso9660,
    /// Discs with UDF only (no ISO 9660).
    Udf,
    /// An audio CD's tracks.
    AudioCd,
    /// Windows' own file system (read-only here).
    Ntfs,
    /// Linux's (read-only here).
    Ext2,
    Ext3,
    Ext4,
    /// The Mac's "Mac OS Extended" (read-only here).
    HfsPlus,
    /// Locked with BitLocker (until it's unlocked: then it's what's inside).
    BitLocker,
}

impl FsKind {
    pub fn name(self) -> &'static str {
        match self {
            FsKind::Fat12 => "FAT12",
            FsKind::Fat16 => "FAT16",
            FsKind::Fat32 => "FAT32",
            FsKind::ExFat => "exFAT",
            FsKind::Iso9660 => "ISO 9660",
            FsKind::Udf => "UDF",
            FsKind::AudioCd => "Audio CD",
            FsKind::Ntfs => "NTFS",
            FsKind::Ext2 => "ext2",
            FsKind::Ext3 => "ext3",
            FsKind::Ext4 => "ext4",
            FsKind::HfsPlus => "HFS+",
            FsKind::BitLocker => "BitLocker (locked)",
        }
    }
}

/// A file or folder. `first_cluster`/`contiguous` locate its data on the volume.
#[derive(Debug, Clone)]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub first_cluster: u32,
    /// exFAT "NoFatChain": data is in consecutive clusters, the FAT isn't used.
    pub contiguous: bool,
    /// Volume byte offsets of this entry's directory records (exFAT; used to update/delete it).
    pub loc: Vec<u64>,
    /// Last-modified time, packed like FAT timestamps (0 if unknown). Solon never rewrites a
    /// file in place, so a changed file always has a new time.
    pub mtime: u32,
}

impl DirEntry {
    pub fn dir(name: String, first_cluster: u32) -> DirEntry {
        DirEntry { name, is_dir: true, size: 0, first_cluster, contiguous: false, loc: Vec::new(), mtime: 0 }
    }
}

/// Largest file we'll load into memory.
pub const MAX_FILE: u64 = 128 * 1024 * 1024;

/// Sector-addressed access to one volume (partition) with a small cache.
pub struct VolumeIo {
    /// First device block of the volume.
    pub start: u64,
    /// File system sector size in bytes.
    pub sector: usize,
    cache: VecDeque<(u64, Vec<u8>)>,
    /// An unlocked BitLocker volume: read through its key (and never written).
    pub crypt: Option<alloc::sync::Arc<bitlocker::Key>>,
}

const CACHE_SECTORS: usize = 64;

impl VolumeIo {
    pub fn new(start: u64, sector: usize) -> Self {
        VolumeIo { start, sector, cache: VecDeque::new(), crypt: None }
    }

    /// Sectors from `first` into `buf`, decrypted if the volume is BitLocker's.
    fn raw(&self, dev: &mut dyn BlockDev, first: u64, buf: &mut [u8]) -> Result<(), FsError> {
        match &self.crypt {
            Some(k) => k.read(dev, self.start, first * self.sector as u64, buf),
            None => dev.read_blocks(self.dev_lba(dev, first), buf),
        }
    }

    fn dev_lba(&self, dev: &dyn BlockDev, sector: u64) -> u64 {
        self.start + sector * (self.sector / dev.block_size()) as u64
    }

    /// One sector through the cache (for FAT tables and directories).
    pub fn sector(&mut self, dev: &mut dyn BlockDev, n: u64) -> Result<&[u8], FsError> {
        if let Some(i) = self.cache.iter().position(|(s, _)| *s == n) {
            return Ok(&self.cache[i].1);
        }
        let mut buf = vec![0u8; self.sector];
        self.raw(dev, n, &mut buf)?;
        if self.cache.len() == CACHE_SECTORS {
            self.cache.pop_front();
        }
        self.cache.push_back((n, buf));
        Ok(&self.cache.back().unwrap().1)
    }

    /// Bytes at an arbitrary byte offset in the volume (may span sectors).
    pub fn read_at(&mut self, dev: &mut dyn BlockDev, offset: u64, out: &mut [u8]) -> Result<(), FsError> {
        let ss = self.sector as u64;
        let mut done = 0;
        while done < out.len() {
            let pos = offset + done as u64;
            let sec = self.sector(dev, pos / ss)?;
            let within = (pos % ss) as usize;
            let n = (sec.len() - within).min(out.len() - done);
            out[done..done + n].copy_from_slice(&sec[within..within + n]);
            done += n;
        }
        Ok(())
    }

    /// Many consecutive sectors straight into `out`, bypassing the cache (file data).
    pub fn read_sectors(&mut self, dev: &mut dyn BlockDev, first: u64, out: &mut [u8]) -> Result<(), FsError> {
        self.raw(dev, first, out)
    }

    /// Write whole sectors (bypassing the cache, but dropping stale cached copies).
    pub fn write_sectors(&mut self, dev: &mut dyn BlockDev, first: u64, data: &[u8]) -> Result<(), FsError> {
        if self.crypt.is_some() {
            return Err(FsError::ReadOnly);
        }
        let n = (data.len() / self.sector) as u64;
        self.cache.retain(|(s, _)| *s < first || *s >= first + n);
        let lba = self.dev_lba(dev, first);
        dev.write_blocks(lba, data)
    }

    /// Write bytes at any offset (read-modify-write of the sectors involved).
    pub fn write_at(&mut self, dev: &mut dyn BlockDev, offset: u64, data: &[u8]) -> Result<(), FsError> {
        if self.crypt.is_some() {
            return Err(FsError::ReadOnly);
        }
        let ss = self.sector as u64;
        let mut done = 0;
        while done < data.len() {
            let pos = offset + done as u64;
            let n_sec = pos / ss;
            let within = (pos % ss) as usize;
            let mut sec = self.sector(dev, n_sec)?.to_vec();
            let n = (sec.len() - within).min(data.len() - done);
            sec[within..within + n].copy_from_slice(&data[done..done + n]);
            let lba = self.dev_lba(dev, n_sec);
            dev.write_blocks(lba, &sec)?;
            if let Some(i) = self.cache.iter().position(|(s, _)| *s == n_sec) {
                self.cache[i].1 = sec;
            }
            done += n;
        }
        Ok(())
    }
}

/// A file being added a piece at a time (Volume::begin_file): `len` bytes.
pub struct Pending {
    pub len: u64,
    inner: Staged,
}

enum Staged {
    ExFat(exfat::Pending),
    Ext(ext4w::Pending),
    Hfs(hfsw::Pending),
}

pub enum FsImpl {
    Fat(fat::Fat),
    ExFat(exfat::ExFat),
    Iso(iso::Iso),
    Udf(udf::Udf),
    Audio(audiocd::AudioCd),
    Ntfs(ntfs::Ntfs),
    Ext(ext4::Ext),
    Hfs(hfsplus::Hfs),
    /// A BitLocker volume not unlocked yet (and how many blocks it has).
    Locked(alloc::boxed::Box<bitlocker::Locked>, u64),
}

/// A mounted volume. Read-only unless `enable_writes` succeeded (Solon's exFAT library only).
pub struct Volume {
    pub kind: FsKind,
    pub label: String,
    pub size: u64,
    /// `enable_writes` has run (exFAT bitmap loaded).
    pub writes_ready: bool,
    io: VolumeIo,
    fs: FsImpl,
}

impl Volume {
    pub fn root(&self) -> DirEntry {
        let first_cluster = match &self.fs {
            FsImpl::Fat(f) => f.root_cluster(),
            FsImpl::ExFat(e) => e.root_cluster(),
            FsImpl::Iso(i) => return i.root(),
            FsImpl::Udf(u) => return u.root(),
            FsImpl::Ntfs(n) => return n.root(),
            FsImpl::Ext(x) => return x.root(),
            FsImpl::Hfs(h) => return h.root(),
            FsImpl::Audio(_) | FsImpl::Locked(..) => 0,
        };
        DirEntry::dir(String::new(), first_cluster)
    }

    /// Why files can't be added to this volume, or None if they can (FAT, exFAT, and Linux
    /// and Mac drives put away properly). Whether the device itself can be written is the
    /// caller's matter.
    pub fn read_only_reason(&self) -> Option<&'static str> {
        if self.io.crypt.is_some() {
            return Some("Solon only reads BitLocker drives");
        }
        match &self.fs {
            FsImpl::Fat(_) | FsImpl::ExFat(_) => None,
            FsImpl::Ext(x) => x.refusal,
            FsImpl::Ntfs(_) => Some("Solon only reads Windows (NTFS) drives"),
            FsImpl::Hfs(h) => h.refusal,
            FsImpl::Iso(_) | FsImpl::Udf(_) | FsImpl::Audio(_) => Some("discs can't be written"),
            FsImpl::Locked(..) => Some("it's locked"),
        }
    }

    /// Prepare for writing (exFAT loads its allocation bitmap; the others need nothing).
    /// The device passed to write calls decides whether writing is actually possible.
    pub fn enable_writes(&mut self, dev: &mut dyn BlockDev) -> Result<(), FsError> {
        if let Some(why) = self.read_only_reason() {
            kprintln!("fs: not writing to \"{}\": {}", self.label, why);
            return Err(FsError::ReadOnly);
        }
        if let FsImpl::ExFat(e) = &mut self.fs {
            e.enable_writes(&mut self.io, dev)?;
        }
        self.writes_ready = true;
        Ok(())
    }

    pub fn free_bytes(&self) -> u64 {
        match &self.fs {
            FsImpl::ExFat(e) => e.free_bytes(),
            _ => 0,
        }
    }

    /// Free space, reading the allocation data if needed (may take a moment on big drives).
    pub fn count_free(&mut self, dev: &mut dyn BlockDev) -> Result<u64, FsError> {
        match &mut self.fs {
            FsImpl::ExFat(e) => {
                if e.free_bytes() == 0 {
                    e.enable_writes(&mut self.io, dev)?;
                }
                Ok(e.free_bytes())
            }
            FsImpl::Fat(f) => f.count_free(&mut self.io, dev),
            FsImpl::Ext(x) => x.free_bytes(&mut self.io, dev),
            FsImpl::Hfs(h) => h.free_bytes(&mut self.io, dev),
            FsImpl::Ntfs(n) => n.free_bytes(&mut self.io, dev),
            _ => Ok(0),
        }
    }

    /// First device block of the volume.
    pub fn start(&self) -> u64 {
        self.io.start
    }

    /// Rename and/or move an entry (exFAT: Solon storage).
    pub fn relink(&mut self, dev: &mut dyn BlockDev, entry: &DirEntry, dest: &DirEntry, name: &str) -> Result<DirEntry, FsError> {
        match &mut self.fs {
            FsImpl::ExFat(e) => e.relink(&mut self.io, dev, entry, dest, name),
            _ => Err(FsError::ReadOnly),
        }
    }

    /// Delete a file or a whole folder (exFAT: Solon storage).
    pub fn delete_tree(&mut self, dev: &mut dyn BlockDev, entry: &DirEntry) -> Result<(), FsError> {
        match &mut self.fs {
            FsImpl::ExFat(e) => e.delete_tree(&mut self.io, dev, entry),
            _ => Err(FsError::ReadOnly),
        }
    }

    /// Health check (exFAT); `repair` fixes what's safe to fix.
    pub fn check(&mut self, dev: &mut dyn BlockDev, repair: bool) -> Result<exfat::CheckReport, FsError> {
        match &mut self.fs {
            FsImpl::ExFat(e) => e.check(&mut self.io, dev, repair),
            _ => Err(FsError::ReadOnly),
        }
    }

    /// Find an entry by name (case-insensitive) in a directory.
    pub fn find(&mut self, dev: &mut dyn BlockDev, dir: &DirEntry, name: &str) -> Result<Option<DirEntry>, FsError> {
        Ok(self.list(dev, dir)?.into_iter().find(|e| e.name.eq_ignore_ascii_case(name)))
    }

    pub fn create_file(&mut self, dev: &mut dyn BlockDev, dir: &DirEntry, name: &str, data: &[u8]) -> Result<DirEntry, FsError> {
        match &mut self.fs {
            FsImpl::ExFat(e) => e.create(&mut self.io, dev, dir, name, Some(data)),
            FsImpl::Fat(f) => f.create(&mut self.io, dev, dir, name, Some(data)),
            FsImpl::Ext(x) if self.writes_ready => x.create(&mut self.io, dev, dir, name, Some(data), crate::rtc::unix_seconds()),
            FsImpl::Hfs(h) if self.writes_ready => h.create(&mut self.io, dev, dir, name, Some(data), crate::rtc::unix_seconds()),
            _ => Err(FsError::ReadOnly),
        }
    }

    pub fn mkdir(&mut self, dev: &mut dyn BlockDev, dir: &DirEntry, name: &str) -> Result<DirEntry, FsError> {
        match &mut self.fs {
            FsImpl::ExFat(e) => e.create(&mut self.io, dev, dir, name, None),
            FsImpl::Fat(f) => f.create(&mut self.io, dev, dir, name, None),
            FsImpl::Ext(x) if self.writes_ready => x.create(&mut self.io, dev, dir, name, None, crate::rtc::unix_seconds()),
            FsImpl::Hfs(h) if self.writes_ready => h.create(&mut self.io, dev, dir, name, None, crate::rtc::unix_seconds()),
            _ => Err(FsError::ReadOnly),
        }
    }

    pub fn delete(&mut self, dev: &mut dyn BlockDev, entry: &DirEntry) -> Result<(), FsError> {
        match &mut self.fs {
            FsImpl::ExFat(e) => e.delete(&mut self.io, dev, entry),
            _ => Err(FsError::ReadOnly),
        }
    }

    pub fn list(&mut self, dev: &mut dyn BlockDev, dir: &DirEntry) -> Result<Vec<DirEntry>, FsError> {
        let mut v = match &mut self.fs {
            FsImpl::Fat(f) => f.list(&mut self.io, dev, dir)?,
            FsImpl::ExFat(e) => e.list(&mut self.io, dev, dir)?,
            FsImpl::Iso(i) => i.list(&mut self.io, dev, dir)?,
            FsImpl::Udf(u) => u.list(&mut self.io, dev, dir)?,
            FsImpl::Ntfs(n) => n.list(&mut self.io, dev, dir)?,
            FsImpl::Ext(x) => x.list(&mut self.io, dev, dir)?,
            FsImpl::Hfs(h) => h.list(&mut self.io, dev, dir)?,
            FsImpl::Locked(..) => return Err(FsError::NeedsKey),
            // Tracks in their order on the disc.
            FsImpl::Audio(a) => return Ok(a.list()),
        };
        // Folders first, then by name (case-insensitive, numbers in natural order).
        v.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| natural_cmp(&a.name, &b.name)));
        Ok(v)
    }

    pub fn read_file(&mut self, dev: &mut dyn BlockDev, file: &DirEntry) -> Result<Vec<u8>, FsError> {
        if file.size > MAX_FILE {
            return Err(FsError::TooBig);
        }
        match &mut self.fs {
            FsImpl::Fat(f) => f.read_file(&mut self.io, dev, file),
            FsImpl::ExFat(e) => e.read_file(&mut self.io, dev, file),
            FsImpl::Iso(i) => i.read_file(&mut self.io, dev, file),
            FsImpl::Udf(u) => u.read_file(&mut self.io, dev, file),
            FsImpl::Ntfs(n) => n.read_file(&mut self.io, dev, file),
            FsImpl::Ext(x) => x.read_file(&mut self.io, dev, file),
            FsImpl::Hfs(h) => h.read_file(&mut self.io, dev, file),
            FsImpl::Locked(..) => Err(FsError::NeedsKey),
            FsImpl::Audio(a) => a.read_part(dev, file, 0, file.size as usize),
        }
    }
}

/// Try to mount a FAT or exFAT volume starting at device block `start`.
pub fn mount(dev: &mut dyn BlockDev, start: u64, size_hint: u64) -> Option<Volume> {
    let bs = dev.block_size();
    let mut boot = vec![0u8; bs];
    dev.read_blocks(start, &mut boot).ok()?;
    if exfat::is_exfat(&boot) {
        let (fs, io, label, size) = exfat::ExFat::mount(dev, start, &boot)?;
        return Some(Volume { kind: FsKind::ExFat, label, size, writes_ready: false, io, fs: FsImpl::ExFat(fs) });
    }
    if fat::is_fat(&boot) {
        let (fs, io, label, size) = fat::Fat::mount(dev, start, &boot)?;
        let kind = fs.kind();
        let _ = size_hint;
        return Some(Volume { kind, label, size, writes_ready: false, io, fs: FsImpl::Fat(fs) });
    }
    if ntfs::is_ntfs(&boot) {
        let (fs, io, label, size) = ntfs::Ntfs::mount(dev, start, &boot)?;
        return Some(Volume { kind: FsKind::Ntfs, label, size, writes_ready: false, io, fs: FsImpl::Ntfs(fs) });
    }
    // Linux's ext2/3/4 and the Mac's HFS+ keep their description 1024 bytes in.
    if let Some(head) = head_2k(dev, start) {
        if ext4::is_ext(&head[1024..2048]) {
            let (mut fs, mut io, label, size) = ext4::Ext::mount(dev, start)?;
            fs.refusal = fs.write_refusal(&mut io, dev);
            if let Some(why) = fs.refusal {
                kprintln!("ext4: \"{}\" is read only: {}", label, why);
            }
            let kind = match fs.version() {
                2 => FsKind::Ext2,
                3 => FsKind::Ext3,
                _ => FsKind::Ext4,
            };
            return Some(Volume { kind, label, size, writes_ready: false, io, fs: FsImpl::Ext(fs) });
        }
        if hfsplus::is_hfs(&head[1024..1536]) {
            let (mut fs, mut io, label, size) = hfsplus::Hfs::mount(dev, start)?;
            fs.refusal = fs.write_refusal(&mut io, dev);
            if let Some(why) = fs.refusal {
                kprintln!("hfs: \"{}\" is read only: {}", label, why);
            }
            return Some(Volume { kind: FsKind::HfsPlus, label, size, writes_ready: false, io, fs: FsImpl::Hfs(fs) });
        }
    }
    if iso::is_iso(dev, start) {
        let (fs, io, label, size) = iso::Iso::mount(dev, start)?;
        return Some(Volume { kind: FsKind::Iso9660, label, size, writes_ready: false, io, fs: FsImpl::Iso(fs) });
    }
    // UDF without ISO 9660 beside it (a disc with both is read as ISO 9660, as before).
    if udf::is_udf(dev, start) {
        let sectors = size_hint * bs as u64 / 2048;
        let (fs, io, label, size) = udf::Udf::mount(dev, start, sectors)?;
        return Some(Volume { kind: FsKind::Udf, label, size, writes_ready: false, io, fs: FsImpl::Udf(fs) });
    }
    None
}

/// The first 2 KiB of a volume (where ext2/3/4 and HFS+ describe themselves).
pub fn head_2k(dev: &mut dyn BlockDev, start: u64) -> Option<Vec<u8>> {
    let bs = dev.block_size();
    let mut head = vec![0u8; 2048usize.div_ceil(bs) * bs];
    dev.read_blocks(start, &mut head).ok()?;
    Some(head)
}

/// An audio CD's tracks as a volume.
pub fn audio_volume(cd: audiocd::AudioCd) -> Volume {
    let label = if cd.album.is_empty() { String::from("Audio CD") } else { cd.album.clone() };
    let size = cd.tracks.iter().map(|t| t.sectors as u64 * audiocd::RAW as u64).sum();
    Volume { kind: FsKind::AudioCd, label, size, writes_ready: false, io: VolumeIo::new(0, 2048), fs: FsImpl::Audio(cd) }
}

/// Find and mount every readable volume on a device (a BitLocker one as locked, unless it
/// opens by itself).
pub fn probe(dev: &mut dyn BlockDev, total_blocks: u64) -> Vec<Volume> {
    let mut vols = Vec::new();
    for (start, len) in part::partitions(dev, total_blocks) {
        if let Some(v) = mount_any(dev, start, len) {
            vols.push(v);
        }
    }
    vols
}

/// `mount`, or a BitLocker volume: unlocked straight away when its protection is suspended
/// (a clear key), otherwise as a locked volume waiting for its key.
pub fn mount_any(dev: &mut dyn BlockDev, start: u64, len: u64) -> Option<Volume> {
    // (First: a BitLocker To Go drive looks like a small FAT volume to anything else.)
    let Some(locked) = bitlocker::detect(dev, start) else { return mount(dev, start, len) };
    if locked.has_clear_key() {
        if let Some(key) = locked.unlock(bitlocker::Secret::None) {
            if let Some(v) = mount_unlocked(dev, start, len, key) {
                return Some(v);
            }
        }
    }
    let size = locked.unusual.map_or(len * dev.block_size() as u64, |_| len * dev.block_size() as u64);
    Some(Volume { kind: FsKind::BitLocker, label: String::from("Locked drive"), size, writes_ready: false, io: VolumeIo::new(start, dev.block_size()), fs: FsImpl::Locked(alloc::boxed::Box::new(locked), len) })
}

/// Mount what's inside an unlocked BitLocker volume.
pub fn mount_unlocked(dev: &mut dyn BlockDev, start: u64, len: u64, key: bitlocker::Key) -> Option<Volume> {
    let key = alloc::sync::Arc::new(key);
    let mut d = bitlocker::Decrypting { dev, start, key: &key };
    let mut v = mount(&mut d, 0, len)?;
    v.io.start = start;
    v.io.crypt = Some(key.clone());
    kprintln!("bitlocker: inside, {} \"{}\" ({} bytes)", v.kind.name(), v.label, v.size);
    Some(v)
}

impl Volume {
    /// A BitLocker volume that's still locked.
    pub fn locked(&self) -> Option<&bitlocker::Locked> {
        match &self.fs {
            FsImpl::Locked(l, _) => Some(l),
            _ => None,
        }
    }

    /// Unlock a BitLocker volume (in place: it then reads as what's inside).
    pub fn unlock(&mut self, dev: &mut dyn BlockDev, secret: bitlocker::Secret) -> Result<(), FsError> {
        let FsImpl::Locked(l, len) = &self.fs else { return Ok(()) };
        if let Some(why) = l.unusual {
            kprintln!("bitlocker: not opened: {}", why);
            return Err(FsError::Corrupt);
        }
        let key = l.unlock(secret).ok_or(FsError::NeedsKey)?;
        let v = mount_unlocked(dev, self.io.start, *len, key).ok_or(FsError::Corrupt)?;
        *self = v;
        Ok(())
    }
}

/// "IMG_2.jpg" before "IMG_10.jpg"; case-insensitive.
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

pub fn le16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
pub fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
pub fn le64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

/// Decode UTF-16LE code units, stopping at NUL / 0xFFFF padding.
pub fn utf16_name(units: &[u16]) -> String {
    let end = units.iter().position(|&u| u == 0 || u == 0xFFFF).unwrap_or(units.len());
    char::decode_utf16(units[..end].iter().copied()).map(|r| r.unwrap_or('?')).collect()
}

impl Volume {
    /// Start a big file written in pieces (exFAT only: Solon storage).
    /// Start adding a file of `len` bytes a piece at a time (exFAT, Linux and Mac drives):
    /// its space is taken now, its name added by `finish_file`.
    pub fn begin_file(&mut self, dev: &mut dyn BlockDev, dir: &DirEntry, name: &str, len: u64) -> Result<Pending, FsError> {
        let now = crate::rtc::unix_seconds();
        let inner = match &mut self.fs {
            FsImpl::ExFat(e) => Staged::ExFat(e.begin(&mut self.io, dev, dir, name, len)?),
            FsImpl::Ext(x) if self.writes_ready => Staged::Ext(x.begin(&mut self.io, dev, dir, name, len, now)?),
            FsImpl::Hfs(h) if self.writes_ready => Staged::Hfs(h.begin(&mut self.io, dev, dir, name, len, now)?),
            _ => return Err(FsError::ReadOnly),
        };
        Ok(Pending { len, inner })
    }
    /// Write `data` at `offset` (a whole number of pieces) of a file started with `begin_file`.
    pub fn write_part(&mut self, dev: &mut dyn BlockDev, p: &Pending, offset: u64, data: &[u8]) -> Result<(), FsError> {
        match (&mut self.fs, &p.inner) {
            (FsImpl::ExFat(e), Staged::ExFat(s)) => e.write_part(&mut self.io, dev, s, offset, data),
            (FsImpl::Ext(x), Staged::Ext(s)) => x.write_part(&mut self.io, dev, s, offset, data),
            (FsImpl::Hfs(h), Staged::Hfs(s)) => h.write_part(&mut self.io, dev, s, offset, data),
            _ => Err(FsError::ReadOnly),
        }
    }
    pub fn finish_file(&mut self, dev: &mut dyn BlockDev, p: Pending) -> Result<DirEntry, FsError> {
        let now = crate::rtc::unix_seconds();
        match (&mut self.fs, p.inner) {
            (FsImpl::ExFat(e), Staged::ExFat(s)) => e.finish(&mut self.io, dev, s),
            (FsImpl::Ext(x), Staged::Ext(s)) => x.finish(&mut self.io, dev, s, now),
            (FsImpl::Hfs(h), Staged::Hfs(s)) => h.finish(&mut self.io, dev, s, now),
            _ => Err(FsError::ReadOnly),
        }
    }
    /// Write over part of a file where it already is on the disk (whole clusters; see
    /// `ExFat::overwrite_part`). Only on exFAT, which Solon storage is.
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (hibernation: PCs only so far)
    pub fn overwrite_part(&mut self, dev: &mut dyn BlockDev, file: &DirEntry, offset: u64, data: &[u8]) -> Result<(), FsError> {
        match &mut self.fs {
            FsImpl::ExFat(e) => e.overwrite_part(&mut self.io, dev, file, offset, data),
            _ => Err(FsError::ReadOnly),
        }
    }
    /// How big a cluster is on an exFAT volume (0: another kind).
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (hibernation: PCs only so far)
    pub fn cluster_bytes(&self) -> u64 {
        match &self.fs {
            FsImpl::ExFat(e) => e.cluster_bytes(),
            _ => 0,
        }
    }
    /// Give back the space of a file started with `begin_file` that won't be finished.
    pub fn abort_file(&mut self, dev: &mut dyn BlockDev, p: Pending) -> Result<(), FsError> {
        match (&mut self.fs, p.inner) {
            (FsImpl::ExFat(e), Staged::ExFat(s)) => e.abort(&mut self.io, dev, s),
            (FsImpl::Ext(x), Staged::Ext(s)) => x.abort(&mut self.io, dev, s),
            (FsImpl::Hfs(h), Staged::Hfs(s)) => h.abort(&mut self.io, dev, s),
            _ => Err(FsError::ReadOnly),
        }
    }
}

impl Volume {
    /// A copy-protected DVD: don't offer its films as whole files (they'd only be noise).
    pub fn hide_dvd_titles(&mut self) {
        if let FsImpl::Iso(i) = &mut self.fs {
            i.titles = false;
        }
    }

    /// Part of a file.
    pub fn read_part(&mut self, dev: &mut dyn BlockDev, file: &DirEntry, offset: u64, len: usize) -> Result<Vec<u8>, FsError> {
        match &mut self.fs {
            FsImpl::ExFat(e) => e.read_part(&mut self.io, dev, file, offset, len),
            FsImpl::Fat(f) => f.read_part(&mut self.io, dev, file, offset, len),
            FsImpl::Iso(i) => i.read_part(&mut self.io, dev, file, offset, len),
            FsImpl::Udf(u) => u.read_part(&mut self.io, dev, file, offset, len),
            FsImpl::Ntfs(n) => n.read_part(&mut self.io, dev, file, offset, len),
            FsImpl::Ext(x) => x.read_part(&mut self.io, dev, file, offset, len),
            FsImpl::Hfs(h) => h.read_part(&mut self.io, dev, file, offset, len),
            FsImpl::Locked(..) => Err(FsError::NeedsKey),
            FsImpl::Audio(a) => a.read_part(dev, file, offset, len),
        }
    }
}

impl Volume {
    /// FAT only: delete a file. Ok(false) if it isn't there.
    pub fn fat_delete(&mut self, dev: &mut dyn BlockDev, dir: &DirEntry, name: &str) -> Result<bool, FsError> {
        match &mut self.fs {
            FsImpl::Fat(f) => f.delete_file(&mut self.io, dev, dir, name),
            _ => Err(FsError::ReadOnly),
        }
    }
    /// FAT only: give `target` the contents of `source` and remove `source` (see `Fat::swap_in`).
    pub fn fat_swap_in(&mut self, dev: &mut dyn BlockDev, dir: &DirEntry, target: &str, source: &str) -> Result<(), FsError> {
        match &mut self.fs {
            FsImpl::Fat(f) => f.swap_in(&mut self.io, dev, dir, target, source),
            _ => Err(FsError::ReadOnly),
        }
    }
}
