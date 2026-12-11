//! Theos's library: an exFAT volume in Theos's own partition, either on an internal disk
//! or on the USB stick Theos booted from. This is the only place in Theos that writes to
//! any disk.
//!
//! Layout:  /Photos/<YYYY-MM-DD> <source>/<files>      (what Photos shows)
//!          /Originals/<folder>/<file>                  (hidden originals of replaced photos)

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::Ordering::Relaxed;

use crate::disk::{self, InternalDisk};
use crate::fs::{self, part, BlockDev, DirEntry, FsError, Volume};
use crate::interrupts::TICKS;
use crate::usb::Usb;

/// Kids mode is on (Settings > Kids): see `Storage::guard`. And the files made while it's on
/// (first cluster, name), which may be saved over.
static KIDS_LOCK: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static KIDS_MADE: spin::Mutex<Vec<(u32, String)>> = spin::Mutex::new(Vec::new());

pub fn set_kids_lock(on: bool) {
    KIDS_LOCK.store(on, Relaxed);
    if !on {
        KIDS_MADE.lock().clear();
    }
}

const MIN_SIZE: u64 = 64 * 1024 * 1024;
const LABEL: &str = "THEOS";
/// Recycle bin folder (at the top of the library) and its index of where items came from.
pub const BIN: &str = "Recycle bin";

/// The files Theos keeps at the top of its storage for itself (settings, albums, places in
/// books, scores...): not shown in Files or offered by the editors, so nobody opens or moves
/// them by mistake. (Backups still copy them.)
pub const THEOS_FILES: [&str; 21] = [
    "Settings.txt", "RecycleBin.txt", "PhoneImports.txt", "Dictionary.txt", "Albums.txt", "Favorites.txt", "Books.txt", "Games.txt",
    "Bluetooth.txt", "Clock.txt", "Calendar.txt", "Notes.txt", "Contacts.vcf", "Backup.txt", "Wiki.txt", "Kids.txt", "Reminders.txt", "Videos.txt", "Recent.txt", "Playlists.txt", "PhotoDates.txt",
];

/// Whether a file at the top of Theos storage is one of Theos's own: those above, each
/// person's copies of them ("Notes-2.txt", "Settings-3.txt"), People's files and the saved
/// Wi-Fi networks. (The desktop pictures stay visible: they're photos the person chose.)
pub fn is_theos_file(name: &str) -> bool {
    let base = crate::people::base_name(name);
    THEOS_FILES.iter().any(|f| f.eq_ignore_ascii_case(&base)) || crate::people::is_people_file(name) || name.eq_ignore_ascii_case("WiFi.txt")
}
const BIN_INDEX: &str = "RecycleBin.txt";

/// A partition, for the Disk manager.
pub struct PartView {
    pub start: u64,
    pub blocks: u64,
    pub format: String,
    pub label: String,
    pub free: Option<u64>,
    /// Theos library partition.
    pub theos: bool,
    /// The Theos storage in use right now.
    pub active: bool,
}

/// A disk, for the Disk manager.
pub struct DiskView {
    pub internal: Option<usize>,
    pub usb: Option<u32>,
    pub name: String,
    pub kind: &'static str,
    pub bytes: u64,
    pub blocks: u64,
    pub block: usize,
    pub parts: Vec<PartView>,
    /// Free space Theos storage could be set up in.
    pub can_setup: Option<u64>,
    /// Theos's own boot stick.
    pub boot: bool,
    /// What the disk says about its own health (internal disks that keep such a report).
    pub health: Option<disk::Health>,
    /// A RAID volume: what it is and its disks.
    pub raid: Option<RaidView>,
}

/// A RAID volume, for the Disk manager.
pub struct RaidView {
    /// "Intel Rapid Storage RAID: the same files on each disk".
    pub what: String,
    /// Each of its disks and how it is ("working", "missing"...).
    pub disks: Vec<(String, &'static str)>,
    /// Why Theos only reads it, or can't read it.
    pub note: Option<&'static str>,
    /// Something's wrong (a disk missing, or it can't be read).
    pub warn: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Backend {
    /// Index into the internal disk list.
    Internal(usize),
    /// Theos's own boot stick (USB drive id).
    BootStick(u32),
}

pub struct Library {
    backend: Backend,
    vol: Volume,
    pub disk_name: String,
}

/// A disk with room for a new library partition.
pub struct SetupOption {
    pub disk: usize,
    pub disk_name: String,
    pub bytes: u64,
    /// The disk is completely empty (no partition table yet).
    pub blank: bool,
}

pub struct Storage {
    pub library: Option<Library>,
}

#[allow(dead_code)]
pub enum SaveResult {
    Saved(DirEntry),
    /// Same name and size already in the folder.
    AlreadyThere,
}

fn new_guid() -> ([u8; 16], u32) {
    let seed = TICKS.load(Relaxed) as u32 ^ crate::rtc::fat_timestamp();
    let mut unique = [0u8; 16];
    for (i, b) in unique.iter_mut().enumerate() {
        *b = (seed.rotate_left(i as u32 * 5).wrapping_mul(0x9E37_79B9) >> 13) as u8;
    }
    unique[7] = (unique[7] & 0x0F) | 0x40; // version 4 GUID
    unique[8] = (unique[8] & 0x3F) | 0x80;
    (unique, seed)
}

/// Mount (and allow writing to) the first Theos partition on a device.
fn mount_theos(dev: &mut dyn BlockDev, total: u64, name: &str) -> Option<Volume> {
    for (start, len) in part::theos_partitions(dev, total) {
        match fs::mount(dev, start, len) {
            Some(mut vol) => match vol.enable_writes(dev) {
                Ok(()) => {
                    kprintln!("library: on {} ({} of {} free)", name, disk::human(vol.free_bytes()), disk::human(vol.size));
                    return Some(vol);
                }
                Err(e) => kprintln!("library: partition on {} can't be written: {:?}", name, e),
            },
            None => kprintln!("library: Theos partition on {} has no readable file system", name),
        }
    }
    None
}

/// Create the Theos partition in free space, format it, add /Photos.
fn create_on(dev: &mut dyn BlockDev, total: u64, name: &str, min_start: u64) -> Result<Volume, FsError> {
    let (unique, seed) = new_guid();
    let (start, len) = part::create_theos_partition(dev, total, unique, min_start)?;
    fs::exfat::format(dev, start, len, LABEL, seed)?;
    let mut vol = fs::mount(dev, start, len).ok_or(FsError::Corrupt)?;
    vol.enable_writes(dev)?;
    let root = vol.root();
    vol.mkdir(dev, &root, "Photos")?;
    kprintln!("library: created on {} ({})", name, disk::human(vol.size));
    Ok(vol)
}

/// The PC's internal disks (shared with `usb.rs`, which reads their other partitions).
fn disks_now() -> spin::MutexGuard<'static, Vec<InternalDisk>> {
    disk::INTERNAL.lock()
}

impl Storage {
    /// Find the library: Theos's own boot stick first (setting it up on first boot),
    /// then internal disks.
    pub fn init(usb: &mut Usb, disks: Vec<InternalDisk>) -> Storage {
        let mut disks = disks;
        let mut library = None;

        if let Some(id) = usb.boot_drive() {
            if let Some((mut dev, total)) = usb.boot_disk(id) {
                let name = "this Theos USB stick";
                let mut vol = mount_theos(&mut dev, total, name);
                if vol.is_none() {
                    // First boot from a freshly written stick: use the rest of it for the library.
                    let grown = part::grow_gpt(&mut dev, total);
                    if let Err(e) = grown {
                        kprintln!("library: can't extend the stick's partition table: {:?}", e);
                    }
                    let lay = part::layout(&mut dev, total);
                    let min_start = part::boot_stick_min_start(&lay, dev.block_size());
                    let room = part::largest_free(&lay, total, dev.block_size(), min_start).map(|(_, l)| l * dev.block_size() as u64);
                    match room {
                        Some(bytes) if bytes >= MIN_SIZE => match create_on(&mut dev, total, name, min_start) {
                            Ok(v) => vol = Some(v),
                            Err(e) => kprintln!("library: couldn't set up the stick: {:?}", e),
                        },
                        _ => kprintln!("library: no room left on the stick for a library"),
                    }
                }
                if let Some(vol) = vol {
                    library = Some(Library { backend: Backend::BootStick(id), vol, disk_name: String::from("Theos USB stick") });
                }
            }
        }

        if library.is_none() {
            for (i, d) in disks.iter_mut().enumerate() {
                let (total, name) = (d.blocks, d.name.clone());
                if let Some(vol) = mount_theos(d, total, &name) {
                    library = Some(Library { backend: Backend::Internal(i), vol, disk_name: name });
                    break;
                }
            }
        }
        if library.is_none() {
            kprintln!("library: none yet");
        }
        // The disks' other partitions that hold someone's files (a Windows installed
        // beside Theos, a data partition): offered to read from, like a USB drive that's
        // always there. Never written.
        for (i, d) in disks.iter_mut().enumerate() {
            let total = d.blocks;
            let places: Vec<(u64, u64)> = match part::layout(d, total) {
                part::Layout::Gpt(g) => g.parts.iter().filter(|p| part::DATA_TYPES.contains(&p.type_guid)).map(|p| (p.first, p.last - p.first + 1)).collect(),
                _ => part::partitions(d, total),
            };
            let mut volumes = Vec::new();
            for (start, len) in places {
                // (A BitLocker one is offered locked, for its recovery key.)
                let Some(mut v) = fs::mount_any(d, start, len) else { continue };
                // Not the firmware's own partition (a small FAT one with an EFI folder),
                // nor Windows' start-up and repair partitions.
                let small_fat = v.kind != fs::FsKind::Ntfs && v.size < 2 << 30;
                let efi = small_fat && v.list(d, &v.root()).is_ok_and(|l| l.iter().any(|e| e.is_dir && e.name.eq_ignore_ascii_case("EFI")));
                let label = v.label.to_ascii_lowercase();
                if efi || ["system reserved", "recovery", "winre", "windows re tools", "theosboot", "solonboot"].contains(&label.trim()) {
                    continue;
                }
                kprintln!("disk: {}: {} \"{}\" ({}) can be read from", d.name, v.kind.name(), v.label, disk::human(v.size));
                volumes.push(v);
            }
            if !volumes.is_empty() {
                usb.add_internal(i, &d.name, d.block_size, d.blocks, volumes);
            }
        }
        *disks_now() = disks;
        Storage { library }
    }

    /// Disks where a library could be created (largest free space first).
    pub fn setup_options(&mut self) -> Vec<SetupOption> {
        let mut out = Vec::new();
        for (i, d) in disks_now().iter_mut().enumerate() {
            let (total, bs) = (d.blocks, d.block_size);
            // (Not on a RAID volume Theos only reads.)
            if !d.writable() || total == 0 {
                continue;
            }
            let lay = part::layout(d, total);
            let blank = matches!(lay, part::Layout::Blank);
            if let Some((_, len)) = part::largest_free(&lay, total, bs, 0) {
                let bytes = len * bs as u64;
                if bytes >= MIN_SIZE {
                    out.push(SetupOption { disk: i, disk_name: d.name.clone(), bytes, blank });
                }
            }
        }
        out.sort_by(|a, b| b.bytes.cmp(&a.bytes));
        out
    }

    /// Create the Theos partition in an internal disk's free space (user confirmed).
    pub fn create_library(&mut self, disk: usize) -> Result<(), FsError> {
        if self.library.is_some() {
            return Err(FsError::Exists);
        }
        let mut disks = disks_now();
        let d = disks.get_mut(disk).ok_or(FsError::Io)?;
        if !d.writable() {
            return Err(FsError::ReadOnly);
        }
        let (total, name) = (d.blocks, d.name.clone());
        let vol = create_on(d, total, &name, 0)?;
        self.library = Some(Library { backend: Backend::Internal(disk), vol, disk_name: name });
        Ok(())
    }

    /// Run `f` with the library volume and its (writable) device.
    fn with<R>(&mut self, usb: &mut Usb, f: impl FnOnce(&mut Volume, &mut dyn BlockDev) -> Result<R, FsError>) -> Result<R, FsError> {
        // (Reading and writing disks is slow by nature: a sign of life for `guard`.)
        crate::guard::alive();
        let lib = self.library.as_mut().ok_or(FsError::ReadOnly)?;
        match lib.backend {
            Backend::Internal(i) => {
                let mut disks = disks_now();
                let d = disks.get_mut(i).ok_or(FsError::Io)?;
                f(&mut lib.vol, d)
            }
            Backend::BootStick(id) => {
                let (mut dev, _) = usb.boot_disk(id).ok_or(FsError::Io)?;
                f(&mut lib.vol, &mut dev)
            }
        }
    }

    /// If the library is on Theos's boot stick: (drive id, first block of its volume).
    pub fn on_boot_stick(&self) -> Option<(u32, u64)> {
        match self.library.as_ref()?.backend {
            Backend::BootStick(id) => Some((id, self.library.as_ref()?.vol.start())),
            Backend::Internal(_) => None,
        }
    }

    pub fn free_bytes(&self) -> u64 {
        self.library.as_ref().map(|l| l.vol.free_bytes()).unwrap_or(0)
    }
    pub fn size(&self) -> u64 {
        self.library.as_ref().map(|l| l.vol.size).unwrap_or(0)
    }

    // ---- Files app operations -----------------------------------------------------------

    /// Kids mode: nothing that's there may be deleted, renamed, moved or overwritten (new
    /// files may be made, and the ones made during kids mode changed).
    fn guard(&self, e: &DirEntry) -> Result<(), FsError> {
        if KIDS_LOCK.load(Relaxed) && !KIDS_MADE.lock().contains(&(e.first_cluster, e.name.clone())) {
            kprintln!("library: kids mode keeps \"{}\" as it is", e.name);
            return Err(FsError::Locked);
        }
        Ok(())
    }

    pub fn root(&mut self, usb: &mut Usb) -> Result<DirEntry, FsError> {
        self.with(usb, |vol, _| Ok(vol.root()))
    }

    pub fn mkdir_in(&mut self, usb: &mut Usb, parent: &DirEntry, name: &str) -> Result<DirEntry, FsError> {
        self.with(usb, |vol, d| vol.mkdir(d, parent, name))
    }

    /// Rename an item in place (`parent` = the folder it's in).
    pub fn rename(&mut self, usb: &mut Usb, e: &DirEntry, parent: &DirEntry, new_name: &str) -> Result<DirEntry, FsError> {
        self.guard(e)?;
        self.with(usb, |vol, d| vol.relink(d, e, parent, new_name))
    }

    /// Move an item into another folder (renamed " (2)" etc. if the name is taken).
    pub fn move_to(&mut self, usb: &mut Usb, e: &DirEntry, dest: &DirEntry) -> Result<DirEntry, FsError> {
        self.guard(e)?;
        let existing = self.names_in(usb, dest)?;
        let name = unique_name(&existing, &e.name, u64::MAX).ok_or(FsError::Exists)?;
        self.with(usb, |vol, d| vol.relink(d, e, dest, &name))
    }

    fn bin_dir(&mut self, usb: &mut Usb, create: bool) -> Result<Option<DirEntry>, FsError> {
        self.with(usb, |vol, d| {
            let root = vol.root();
            match vol.find(d, &root, BIN)? {
                Some(e) => Ok(Some(e)),
                None if create => vol.mkdir(d, &root, BIN).map(Some),
                None => Ok(None),
            }
        })
    }

    /// Recycle bin index: lines of "name in the bin<TAB>folder it came from".
    fn bin_index(&mut self, usb: &mut Usb) -> Vec<(String, String)> {
        let text = self.read_root_file(usb, BIN_INDEX).unwrap_or_default();
        core::str::from_utf8(&text)
            .unwrap_or("")
            .lines()
            .filter_map(|l| l.split_once('\t').map(|(a, b)| (String::from(a), String::from(b))))
            .collect()
    }

    fn save_bin_index(&mut self, usb: &mut Usb, idx: &[(String, String)]) -> Result<(), FsError> {
        let text: String = idx.iter().map(|(a, b)| format!("{}\t{}\n", a, b)).collect();
        self.write_root_file(usb, BIN_INDEX, text.as_bytes())
    }

    /// Move an item to the Recycle bin. `from` is the path of the folder it was in
    /// (e.g. "Photos/2026-11-20 VACATION"), used to put it back.
    /// Returns its name in the bin (" (2)" added if one of that name is already there).
    pub fn recycle(&mut self, usb: &mut Usb, e: &DirEntry, from: &str) -> Result<String, FsError> {
        self.guard(e)?;
        let bin = self.bin_dir(usb, true)?.ok_or(FsError::Io)?;
        let moved = self.move_to(usb, e, &bin)?;
        let mut idx = self.bin_index(usb);
        idx.retain(|(n, _)| !n.eq_ignore_ascii_case(&moved.name));
        idx.push((moved.name.clone(), String::from(from)));
        self.save_bin_index(usb, &idx)?;
        Ok(moved.name)
    }

    /// Where folder `dir` is in Theos storage ("Photos/2024 Trip"; "" for the top), found
    /// by looking down from the top (folders are told apart by where their contents start).
    pub fn folder_path(&mut self, usb: &mut Usb, dir: &DirEntry) -> Option<String> {
        let root = self.root(usb).ok()?;
        if dir.first_cluster == root.first_cluster {
            return Some(String::new());
        }
        let mut stack = Vec::from([(root, String::new(), 0u32)]);
        while let Some((d, path, depth)) = stack.pop() {
            for e in self.list(usb, &d).unwrap_or_default() {
                if !e.is_dir {
                    continue;
                }
                let p = if path.is_empty() { e.name.clone() } else { format!("{}/{}", path, e.name) };
                if e.first_cluster == dir.first_cluster {
                    return Some(p);
                }
                if depth < 8 {
                    stack.push((e, p, depth + 1));
                }
            }
        }
        None
    }

    /// Undo a `recycle`: the item called `bin_name` in the bin goes back where it came from.
    /// Returns the folder it's back in.
    pub fn unrecycle(&mut self, usb: &mut Usb, bin_name: &str) -> Result<String, FsError> {
        let (e, from) = self.bin_items(usb).into_iter().find(|(e, _)| e.name == bin_name).ok_or(FsError::Io)?;
        self.restore(usb, &e, &from)
    }

    /// What's in the Recycle bin: (item, folder it came from).
    pub fn bin_items(&mut self, usb: &mut Usb) -> Vec<(DirEntry, String)> {
        let Ok(Some(bin)) = self.bin_dir(usb, false) else { return Vec::new() };
        let idx = self.bin_index(usb);
        let items = self.list(usb, &bin).unwrap_or_default();
        items
            .into_iter()
            .map(|e| {
                let from = idx.iter().find(|(n, _)| n.eq_ignore_ascii_case(&e.name)).map(|(_, p)| p.clone()).unwrap_or_default();
                (e, from)
            })
            .collect()
    }

    /// Put an item back where it came from (recreating folders if needed).
    pub fn restore(&mut self, usb: &mut Usb, e: &DirEntry, from: &str) -> Result<String, FsError> {
        let mut dir = self.root(usb)?;
        for part in from.split('/').filter(|p| !p.is_empty()) {
            let next = self.with(usb, |vol, d| match vol.find(d, &dir, part)? {
                Some(x) if x.is_dir => Ok(x),
                _ => vol.mkdir(d, &dir, part),
            })?;
            dir = next;
        }
        let moved = self.move_to(usb, e, &dir)?;
        let mut idx = self.bin_index(usb);
        idx.retain(|(n, _)| !n.eq_ignore_ascii_case(&e.name));
        self.save_bin_index(usb, &idx)?;
        Ok(moved.name)
    }

    /// Permanently delete one item from the Recycle bin.
    pub fn delete_forever(&mut self, usb: &mut Usb, e: &DirEntry) -> Result<(), FsError> {
        self.guard(e)?;
        self.drop_backups(usb, e);
        self.with(usb, |vol, d| vol.delete_tree(d, e))?;
        let mut idx = self.bin_index(usb);
        idx.retain(|(n, _)| !n.eq_ignore_ascii_case(&e.name));
        self.save_bin_index(usb, &idx)
    }

    pub fn empty_bin(&mut self, usb: &mut Usb) -> Result<usize, FsError> {
        if KIDS_LOCK.load(Relaxed) {
            return Err(FsError::Locked);
        }
        let items = self.bin_items(usb);
        for (e, _) in &items {
            self.drop_backups(usb, e);
            self.with(usb, |vol, d| vol.delete_tree(d, e))?;
        }
        self.save_bin_index(usb, &[])?;
        Ok(items.len())
    }

    /// Storage health check; `repair` fixes what's safe to fix.
    pub fn check(&mut self, usb: &mut Usb, repair: bool) -> Result<fs::exfat::CheckReport, FsError> {
        self.with(usb, |vol, d| vol.check(d, repair))
    }

    /// Internal disks for the Disk manager.
    pub fn disk_views(&mut self) -> Vec<DiskView> {
        let lib = self.library.as_ref().map(|l| (l.backend, l.vol.start(), l.vol.free_bytes()));
        let mut out = Vec::new();
        for (i, d) in disks_now().iter_mut().enumerate() {
            let (total, bs) = (d.blocks, d.block_size);
            let theos: Vec<u64> = part::theos_partitions(d, total).iter().map(|p| p.0).collect();
            let mut parts = Vec::new();
            for (start, len) in part::partitions(d, total) {
                let active = matches!(lib, Some((Backend::Internal(li), ls, _)) if li == i && ls == start);
                let mut pv = PartView { start, blocks: len, format: String::from("Unknown"), label: String::new(), free: None, theos: theos.contains(&start), active };
                if let Some(mut v) = fs::mount_any(d, start, len) {
                    pv.format = String::from(v.kind.name());
                    pv.label = v.label.clone();
                    pv.free = match lib {
                        Some((Backend::Internal(li), ls, lf)) if li == i && ls == start => Some(lf),
                        _ => v.count_free(d).ok(),
                    };
                }
                parts.push(pv);
            }
            let lay = part::layout(d, total);
            let writable = d.writable() && total > 0;
            let setup = part::largest_free(&lay, total, bs, 0).map(|(_, l)| l * bs as u64).filter(|&b| b >= MIN_SIZE && writable);
            let health = d.health();
            let raid = d.volume().map(|v| RaidView {
                what: format!("{} RAID: {}", v.made_by, v.level.what()),
                disks: v.views.iter().map(|s| (s.label(&v.views), s.state)).collect(),
                note: v.broken.or(v.read_only),
                warn: v.broken.is_some() || v.missing() > 0,
            });
            out.push(DiskView { internal: Some(i), usb: None, name: d.name.clone(), kind: d.kind, bytes: d.size_bytes(), blocks: total, block: bs, parts, can_setup: setup, boot: false, health, raid });
        }
        out
    }

    /// Read a small file from the top of the library (e.g. Settings.txt).
    pub fn read_root_file(&mut self, usb: &mut Usb, name: &str) -> Option<Vec<u8>> {
        self.with(usb, |vol, d| {
            let root = vol.root();
            match vol.find(d, &root, name)? {
                Some(e) if !e.is_dir => vol.read_file(d, &e).map(Some),
                _ => Ok(None),
            }
        })
        .ok()
        .flatten()
    }

    /// The library as it is now, for telling later whether it was changed: its free room,
    /// and a check sum of the names and sizes at its top.
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (hibernation: PCs only so far)
    pub fn mark(&mut self, usb: &mut Usb) -> [u64; 2] {
        let free = self.free_bytes();
        let mut sum = 0xcbf2_9ce4_8422_2325u64;
        let list = self.with(usb, |vol, d| {
            let root = vol.root();
            vol.list(d, &root)
        });
        let mut names: Vec<(String, u64)> = list.unwrap_or_default().into_iter().map(|e| (e.name, e.size)).collect();
        names.sort();
        for (name, size) in names {
            sum = crate::math::check::fnv1a(sum, name.as_bytes());
            sum = crate::math::check::fnv1a(sum, &size.to_le_bytes());
        }
        [free, sum]
    }

    /// A file at the top of the library, if it's there.
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (hibernation: PCs only so far)
    pub fn root_entry(&mut self, usb: &mut Usb, name: &str) -> Option<DirEntry> {
        self.with(usb, |vol, d| {
            let root = vol.root();
            vol.find(d, &root, name)
        })
        .ok()
        .flatten()
        .filter(|e| !e.is_dir)
    }

    /// A file of at least `len` bytes at the top of the library whose contents don't matter
    /// yet: they're written over where they are with `overwrite_part` (hibernation's file).
    /// One that's there and big enough is kept; else it's made anew.
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (hibernation: PCs only so far)
    pub fn reserve_root_file(&mut self, usb: &mut Usb, name: &str, len: u64) -> Result<DirEntry, FsError> {
        if let Some(e) = self.root_entry(usb, name) {
            if e.size >= len {
                return Ok(e);
            }
            self.remove_root_file(usb, name)?;
        }
        self.with(usb, |vol, d| {
            let cb = vol.cluster_bytes();
            if cb == 0 {
                return Err(FsError::ReadOnly);
            }
            let root = vol.root();
            let p = vol.begin_file(d, &root, name, len.next_multiple_of(cb))?;
            vol.finish_file(d, p)
        })
    }

    /// Write over part of a file where it already is (whole clusters).
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (hibernation: PCs only so far)
    pub fn overwrite_part(&mut self, usb: &mut Usb, file: &DirEntry, offset: u64, data: &[u8]) -> Result<(), FsError> {
        self.with(usb, |vol, d| vol.overwrite_part(d, file, offset, data))
    }

    /// How big a cluster of the library is (0: no library, or not exFAT).
    pub fn cluster_bytes(&self) -> u64 {
        self.library.as_ref().map_or(0, |l| l.vol.cluster_bytes())
    }

    /// Remove a file at the top of the library, if it's there.
    pub fn remove_root_file(&mut self, usb: &mut Usb, name: &str) -> Result<(), FsError> {
        self.with(usb, |vol, d| {
            let root = vol.root();
            match vol.find(d, &root, name)? {
                Some(e) if !e.is_dir => vol.delete(d, &e),
                _ => Ok(()),
            }
        })
    }

    /// Replace a small file at the top of the library.
    pub fn write_root_file(&mut self, usb: &mut Usb, name: &str, data: &[u8]) -> Result<(), FsError> {
        self.with(usb, |vol, d| {
            let root = vol.root();
            if let Some(old) = vol.find(d, &root, name)? {
                vol.delete(d, &old)?;
            }
            vol.create_file(d, &root, name, data).map(|_| ())
        })
    }

    pub fn photos_dir(&mut self, usb: &mut Usb) -> Result<DirEntry, FsError> {
        self.with(usb, |vol, d| {
            let root = vol.root();
            match vol.find(d, &root, "Photos")? {
                Some(e) if e.is_dir => Ok(e),
                _ => vol.mkdir(d, &root, "Photos"),
            }
        })
    }

    /// A folder for one import, e.g. "2026-11-19 VACATION" (reused if it exists).
    pub fn import_folder(&mut self, usb: &mut Usb, source: &str) -> Result<DirEntry, FsError> {
        let photos = self.photos_dir(usb)?;
        let (y, m, day) = crate::rtc::date();
        let clean: String = source.chars().filter(|c| !"/\\:*?\"<>|".contains(*c)).collect();
        let name = format!("{:04}-{:02}-{:02} {}", y, m, day, clean.trim());
        self.with(usb, |vol, d| match vol.find(d, &photos, &name)? {
            Some(e) if e.is_dir => Ok(e),
            _ => vol.mkdir(d, &photos, &name),
        })
    }

    /// Create a file whose name the caller already made unique.
    pub fn create_in(&mut self, usb: &mut Usb, dir: &DirEntry, name: &str, data: &[u8]) -> Result<DirEntry, FsError> {
        self.with(usb, |vol, d| vol.create_file(d, dir, name, data))
    }

    pub fn list(&mut self, usb: &mut Usb, dir: &DirEntry) -> Result<Vec<DirEntry>, FsError> {
        self.with(usb, |vol, d| vol.list(d, dir))
    }

    pub fn read_file(&mut self, usb: &mut Usb, file: &DirEntry) -> Result<Vec<u8>, FsError> {
        let data = self.with(usb, |vol, d| vol.read_file(d, file))?;
        let mut h: u32 = 0x811C_9DC5;
        for &b in &data {
            h = (h ^ b as u32).wrapping_mul(0x0100_0193);
        }
        kprintln!("library: read \"{}\" {} bytes fnv {:08x}", file.name, data.len(), h);
        Ok(data)
    }

    pub fn delete(&mut self, usb: &mut Usb, e: &DirEntry) -> Result<(), FsError> {
        self.guard(e)?;
        self.with(usb, |vol, d| vol.delete(d, e))
    }

    /// Every photo in Theos storage as (folder, file), except the Recycle bin and the
    /// hidden originals of edited photos. The Photos folder comes first, newest import first.
    pub fn all_photos(&mut self, usb: &mut Usb) -> Vec<(DirEntry, DirEntry)> {
        let mut out = Vec::new();
        let Ok(root) = self.root(usb) else { return out };
        let Ok(mut top) = self.list(usb, &root) else { return out };
        top.retain(|e| e.is_dir && !e.name.eq_ignore_ascii_case(BIN) && !e.name.eq_ignore_ascii_case("Originals"));
        top.sort_by_key(|e| !e.name.eq_ignore_ascii_case("Photos"));
        for d in top {
            self.collect_photos(usb, &d, 0, &mut out);
        }
        out
    }

    /// Every spreadsheet (.xlsx, .csv) in Theos storage as (folder, file).
    pub fn all_documents(&mut self, usb: &mut Usb) -> Vec<(DirEntry, DirEntry)> {
        self.all_files(usb, &is_document)
    }

    /// Every file whose name passes `want`, in Theos storage, as (folder, file).
    pub fn all_files(&mut self, usb: &mut Usb, want: &dyn Fn(&str) -> bool) -> Vec<(DirEntry, DirEntry)> {
        let mut out = Vec::new();
        let Ok(root) = self.root(usb) else { return out };
        let mut stack = Vec::from([(root, 0u32)]);
        while let Some((dir, depth)) = stack.pop() {
            for e in self.list(usb, &dir).unwrap_or_default() {
                if e.is_dir {
                    let hidden = depth == 0 && (e.name.eq_ignore_ascii_case(BIN) || e.name.eq_ignore_ascii_case("Originals"));
                    if !hidden && depth < 8 {
                        stack.push((e, depth + 1));
                    }
                } else if want(&e.name) && !(depth == 0 && is_theos_file(&e.name)) {
                    out.push((dir.clone(), e));
                }
            }
        }
        out.sort_by(|a, b| fs::natural_cmp(&a.1.name, &b.1.name));
        out
    }

    /// /Videos (created if missing): exported movies and the video editor's project.
    pub fn videos_dir(&mut self, usb: &mut Usb) -> Result<DirEntry, FsError> {
        self.with(usb, |vol, d| {
            let root = vol.root();
            match vol.find(d, &root, "Videos")? {
                Some(e) if e.is_dir => Ok(e),
                _ => vol.mkdir(d, &root, "Videos"),
            }
        })
    }

    /// /Documents (created if missing).
    pub fn documents_dir(&mut self, usb: &mut Usb) -> Result<DirEntry, FsError> {
        self.with(usb, |vol, d| {
            let root = vol.root();
            match vol.find(d, &root, "Documents")? {
                Some(e) if e.is_dir => Ok(e),
                _ => vol.mkdir(d, &root, "Documents"),
            }
        })
    }

    /// Save a file safely: write it under a temporary name, then remove the old version
    /// (`old`), then give the new one its name. A crash leaves at least one whole copy.
    /// Returns the saved file (named `name`, or "name (2)" if another file has it).
    pub fn save_file(&mut self, usb: &mut Usb, dir: &DirEntry, old: Option<&DirEntry>, name: &str, data: &[u8]) -> Result<DirEntry, FsError> {
        if let Some(o) = old {
            self.guard(o)?;
        }
        let existing = self.names_in(usb, dir)?;
        let tmp = unique_name(&existing, &format!("{}.saving", name), u64::MAX).ok_or(FsError::Exists)?;
        let new = self.create_in(usb, dir, &tmp, data)?;
        if let Some(o) = old {
            self.delete(usb, o)?;
        }
        let existing = self.names_in(usb, dir)?;
        let final_name = unique_name(&existing, name, u64::MAX).ok_or(FsError::Exists)?;
        let saved = self.with(usb, |vol, d| vol.relink(d, &new, dir, &final_name))?;
        if KIDS_LOCK.load(Relaxed) {
            // Made in kids mode: it may be saved over again.
            KIDS_MADE.lock().push((saved.first_cluster, saved.name.clone()));
        }
        Ok(saved)
    }

    fn collect_photos(&mut self, usb: &mut Usb, dir: &DirEntry, depth: u32, out: &mut Vec<(DirEntry, DirEntry)>) {
        let Ok(entries) = self.list(usb, dir) else { return };
        // Album covers beside songs (folder.jpg, AlbumArt...jpg) aren't photos.
        let songs_here = entries.iter().any(|e| !e.is_dir && crate::movie::is_music(&e.name));
        let mut subdirs = Vec::new();
        for e in entries {
            if e.is_dir {
                subdirs.push(e);
            } else if crate::import::is_photo(&e.name) && !(songs_here && crate::movie::is_cover_name(&e.name)) {
                out.push((dir.clone(), e));
            }
        }
        if depth < 8 {
            subdirs.reverse(); // import folder names start with the date: newest first
            for d in subdirs {
                self.collect_photos(usb, &d, depth + 1, out);
            }
        }
    }

    // ---- edited photos ----------------------------------------------------------------

    pub fn names_in(&mut self, usb: &mut Usb, dir: &DirEntry) -> Result<Vec<(String, u64)>, FsError> {
        Ok(self.list(usb, dir)?.into_iter().map(|e| (e.name, e.size)).collect())
    }

    /// /Originals (created when `create`).
    fn originals_dir(&mut self, usb: &mut Usb, create: bool) -> Result<Option<DirEntry>, FsError> {
        self.with(usb, |vol, d| {
            let root = vol.root();
            match vol.find(d, &root, "Originals")? {
                Some(e) => Ok(Some(e)),
                None if create => vol.mkdir(d, &root, "Originals").map(Some),
                None => Ok(None),
            }
        })
    }

    /// Older libraries kept originals in /Originals/<folder name>/<file name>.
    fn legacy_originals(&mut self, usb: &mut Usb, folder: &str) -> Option<DirEntry> {
        let dir = self.originals_dir(usb, false).ok()??;
        self.with(usb, |vol, d| vol.find(d, &dir, folder)).ok()?.filter(|e| e.is_dir)
    }

    /// The hidden original of a replaced photo: (folder it's kept in, file), if there is one.
    ///
    /// Originals are kept in /Originals as "<cluster>-<size> <original name>", keyed by
    /// where the edited photo's data lives on disk. Renaming or moving the photo (also into
    /// the Recycle bin and back) doesn't change that, so the link survives.
    pub fn backup_of(&mut self, usb: &mut Usb, folder: &DirEntry, entry: &DirEntry) -> Option<(DirEntry, DirEntry)> {
        let dir = self.originals_dir(usb, false).ok()??;
        let items = self.list(usb, &dir).ok()?;
        let key = backup_key(entry);
        if let Some(b) = items.iter().find(|e| !e.is_dir && e.name.starts_with(&key)) {
            return Some((dir, b.clone()));
        }
        // Older layout, matched by folder and file name.
        let old = self.legacy_originals(usb, &folder.name)?;
        let s = stem(&entry.name);
        let found = self.list(usb, &old).ok()?.into_iter().find(|e| !e.is_dir && stem(&e.name).eq_ignore_ascii_case(s))?;
        Some((old, found))
    }

    /// Give a backup the key of the (new) edited photo, moving it into /Originals.
    fn rekey_backup(&mut self, usb: &mut Usb, backup: &DirEntry, original: &str, edited: &DirEntry) -> Result<(), FsError> {
        let dir = self.originals_dir(usb, true)?.ok_or(FsError::Io)?;
        let name = format!("{}{}", backup_key(edited), original);
        self.with(usb, |vol, d| vol.relink(d, backup, &dir, &name)).map(|_| ())
    }

    /// Drop the hidden originals of everything inside `e` (a file or folder being deleted
    /// for good), so a later file can never be matched with them.
    fn drop_backups(&mut self, usb: &mut Usb, e: &DirEntry) {
        let Ok(Some(dir)) = self.originals_dir(usb, false) else { return };
        let mut keys = Vec::new();
        let mut stack = Vec::from([e.clone()]);
        while let Some(x) = stack.pop() {
            if x.is_dir {
                stack.extend(self.list(usb, &x).unwrap_or_default());
            } else {
                keys.push(backup_key(&x));
            }
        }
        let backups = self.list(usb, &dir).unwrap_or_default();
        for b in backups.iter().filter(|b| !b.is_dir && keys.iter().any(|k| b.name.starts_with(k.as_str()))) {
            match self.delete(usb, b) {
                Ok(()) => kprintln!("library: dropped original \"{}\"", b.name),
                Err(err) => kprintln!("library: couldn't drop original \"{}\": {:?}", b.name, err),
            }
        }
    }

    /// Save an edited copy next to the original (or in "<date> Edited" for photos from
    /// outside the library). Returns (folder, new file).
    pub fn save_copy(&mut self, usb: &mut Usb, folder: Option<&DirEntry>, original: &str, jpeg: &[u8], ext: &str) -> Result<(DirEntry, DirEntry), FsError> {
        let dir = match folder {
            Some(f) => f.clone(),
            None => self.import_folder(usb, "Edited")?,
        };
        let existing = self.names_in(usb, &dir)?;
        let want = format!("{} (edited).{}", stem(original), ext);
        let name = unique_name(&existing, &want, u64::MAX).ok_or(FsError::Exists)?;
        let e = self.create_in(usb, &dir, &name, jpeg)?;
        Ok((dir, e))
    }

    /// Replace a library photo with its edited version, keeping the first original hidden
    /// in /Originals so it can be restored.
    pub fn replace(&mut self, usb: &mut Usb, folder: &DirEntry, entry: &DirEntry, jpeg: &[u8], ext: &str) -> Result<DirEntry, FsError> {
        self.guard(entry)?;
        // Keep the original safe first (under a temporary name), then swap the photo.
        let (backup, original_as) = match self.backup_of(usb, folder, entry) {
            Some((_, b)) => {
                let n = String::from(original_name(&b.name));
                (b, n)
            }
            None => {
                let original = self.read_file(usb, entry)?;
                let dir = self.originals_dir(usb, true)?.ok_or(FsError::Io)?;
                let existing = self.names_in(usb, &dir)?;
                let tmp = unique_name(&existing, &format!("pending {}", entry.name), u64::MAX).ok_or(FsError::Exists)?;
                (self.create_in(usb, &dir, &tmp, &original)?, entry.name.clone())
            }
        };
        self.delete(usb, entry)?;
        let existing = self.names_in(usb, folder)?;
        let name = unique_name(&existing, &format!("{}.{}", stem(&entry.name), ext), u64::MAX).ok_or(FsError::Exists)?;
        let edited = self.create_in(usb, folder, &name, jpeg)?;
        self.rekey_backup(usb, &backup, &original_as, &edited)?;
        Ok(edited)
    }

    /// Put the hidden original back in place of the edited photo.
    pub fn revert(&mut self, usb: &mut Usb, folder: &DirEntry, entry: &DirEntry) -> Result<DirEntry, FsError> {
        self.guard(entry)?;
        let (_, backup) = self.backup_of(usb, folder, entry).ok_or(FsError::Io)?;
        let data = self.read_file(usb, &backup)?;
        self.delete(usb, entry)?;
        let existing = self.names_in(usb, folder)?;
        let name = unique_name(&existing, original_name(&backup.name), u64::MAX).ok_or(FsError::Exists)?;
        let restored = self.create_in(usb, folder, &name, &data)?;
        self.delete(usb, &backup)?;
        Ok(restored)
    }
}

/// "<cluster>-<size> " for a library file (see `Storage::backup_of`).
fn backup_key(e: &DirEntry) -> String {
    format!("{}-{} ", e.first_cluster, e.size)
}

/// A backup's original file name, without its key or "pending " prefix.
fn original_name(backup: &str) -> &str {
    if let Some(rest) = backup.strip_prefix("pending ") {
        return rest;
    }
    match backup.split_once(' ') {
        Some((key, rest)) if !rest.is_empty() && key.split_once('-').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty() && a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit())) => rest,
        _ => backup,
    }
}

/// Pick the name to save under, given what's already in the folder (name, size).
/// None = the same file (name and size) is already there.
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
            Some(_) => candidate = format!("{} ({}){}", stem, n, ext),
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

impl Storage {
    /// Test hook (boot option "selftest=originals"). Uses the first library photo and
    /// leaves it as it was.
    /// Boot option "selftest=kids": with kids mode's lock on, a file that was there can't be
    /// renamed, moved, deleted or saved over; one made meanwhile can be saved over.
    pub fn self_test_kids(&mut self, usb: &mut Usb) -> Result<(), String> {
        let e2s = |e: FsError| format!("{:?}", e);
        let root = self.root(usb).map_err(e2s)?;
        let old = self.create_in(usb, &root, "selftest family.txt", b"family").map_err(e2s)?;
        set_kids_lock(true);
        let checks = [
            ("rename", self.rename(usb, &old, &root, "selftest renamed.txt").err()),
            ("delete", self.delete(usb, &old).err()),
            ("recycle", self.recycle(usb, &old, "").err()),
            ("save over", self.save_file(usb, &root, Some(&old), "selftest family.txt", b"changed").err()),
        ];
        let mut result = Ok(());
        for (what, err) in checks {
            if err != Some(FsError::Locked) {
                result = Err(format!("{} wasn't stopped: {:?}", what, err));
                break;
            }
        }
        if result.is_ok() {
            // Made in kids mode: saved, then saved over.
            let mine = self.save_file(usb, &root, None, "selftest drawing.txt", b"one").map_err(e2s)?;
            let again = self.save_file(usb, &root, Some(&mine), "selftest drawing.txt", b"two");
            match again {
                Ok(e) => {
                    set_kids_lock(false);
                    let _ = self.delete(usb, &e);
                }
                Err(e) => result = Err(format!("a kid's own file couldn't be saved over: {:?}", e)),
            }
        }
        set_kids_lock(false);
        let _ = self.delete(usb, &old);
        result
    }

    pub fn self_test_originals(&mut self, usb: &mut Usb) -> Result<(), String> {
        let fail = |what: &str| Err(format!("{}", what));
        let e2s = |e: FsError| format!("{:?}", e);
        let Some((dir, photo)) = self.all_photos(usb).into_iter().next() else { return fail("no photo in the library") };
        let original = self.read_file(usb, &photo).map_err(e2s)?;
        let mut edited_bytes = original.clone();
        edited_bytes.extend_from_slice(b"selftest edit");
        kprintln!("selftest: using \"{}\" in \"{}\"", photo.name, dir.name);

        let edited = self.replace(usb, &dir, &photo, &edited_bytes, "jpg").map_err(e2s)?;
        if self.backup_of(usb, &dir, &edited).is_none() {
            return fail("no original after replace");
        }
        let renamed = self.rename(usb, &edited, &dir, "selftest renamed.jpg").map_err(e2s)?;
        if self.backup_of(usb, &dir, &renamed).is_none() {
            return fail("original lost after rename");
        }
        let root = self.root(usb).map_err(e2s)?;
        let folder = self.mkdir_in(usb, &root, "selftest folder").map_err(e2s)?;
        let moved = self.move_to(usb, &renamed, &folder).map_err(e2s)?;
        if self.backup_of(usb, &folder, &moved).is_none() {
            return fail("original lost after move");
        }
        self.recycle(usb, &moved, "selftest folder").map_err(e2s)?;
        let bin = self.bin_dir(usb, false).map_err(e2s)?.ok_or("no bin")?;
        let (in_bin, from) = self.bin_items(usb).into_iter().find(|(e, _)| e.name == moved.name).ok_or("not in the bin")?;
        if self.backup_of(usb, &bin, &in_bin).is_none() {
            return fail("original lost in the Recycle bin");
        }
        let back_name = self.restore(usb, &in_bin, &from).map_err(e2s)?;
        let folder = self.with(usb, |vol, d| vol.find(d, &root, "selftest folder")).map_err(e2s)?.ok_or("folder gone")?;
        let back = self.list(usb, &folder).map_err(e2s)?.into_iter().find(|e| e.name == back_name).ok_or("restored file missing")?;
        if self.backup_of(usb, &folder, &back).is_none() {
            return fail("original lost after restore");
        }
        let reverted = self.revert(usb, &folder, &back).map_err(e2s)?;
        if reverted.name != photo.name {
            return Err(format!("reverted name is \"{}\"", reverted.name));
        }
        if self.read_file(usb, &reverted).map_err(e2s)? != original {
            return fail("reverted photo differs from the original");
        }
        if self.backup_of(usb, &folder, &reverted).is_some() {
            return fail("original still kept after revert");
        }

        // Deleting an edited photo for good drops its original too.
        let copy = self.create_in(usb, &folder, "selftest copy.jpg", &original).map_err(e2s)?;
        let copy_edited = self.replace(usb, &folder, &copy, &edited_bytes, "jpg").map_err(e2s)?;
        let key = backup_key(&copy_edited);
        self.recycle(usb, &copy_edited, "selftest folder").map_err(e2s)?;
        let (c, _) = self.bin_items(usb).into_iter().find(|(e, _)| e.name == copy_edited.name).ok_or("copy not in the bin")?;
        self.delete_forever(usb, &c).map_err(e2s)?;
        let odir = self.originals_dir(usb, false).map_err(e2s)?.ok_or("no Originals")?;
        if self.list(usb, &odir).map_err(e2s)?.iter().any(|b| b.name.starts_with(&key)) {
            return fail("original kept after delete forever");
        }

        // Put the photo back where it was.
        let home = self.move_to(usb, &reverted, &dir).map_err(e2s)?;
        let folder = self.with(usb, |vol, d| vol.find(d, &root, "selftest folder")).map_err(e2s)?.ok_or("folder gone")?;
        self.delete(usb, &folder).map_err(e2s)?;
        kprintln!("selftest: \"{}\" back in \"{}\"", home.name, dir.name);
        Ok(())
    }
}

/// Spreadsheet files Theos can open.
pub fn is_document(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    (n.ends_with(".xlsx") || n.ends_with(".csv")) && !n.starts_with("~$")
}

/// Big files written in pieces (videos from phones).
impl Storage {
    pub fn begin_file(&mut self, usb: &mut Usb, dir: &DirEntry, name: &str, len: u64) -> Result<fs::Pending, FsError> {
        self.with(usb, |vol, d| vol.begin_file(d, dir, name, len))
    }
    pub fn write_part(&mut self, usb: &mut Usb, p: &fs::Pending, offset: u64, data: &[u8]) -> Result<(), FsError> {
        self.with(usb, |vol, d| vol.write_part(d, p, offset, data))
    }
    pub fn finish_file(&mut self, usb: &mut Usb, p: fs::Pending) -> Result<DirEntry, FsError> {
        self.with(usb, |vol, d| vol.finish_file(d, p))
    }
    pub fn abort_file(&mut self, usb: &mut Usb, p: fs::Pending) -> Result<(), FsError> {
        self.with(usb, |vol, d| vol.abort_file(d, p))
    }
}

/// For the installer.
impl Storage {
    /// Part of a file in Theos storage.
    pub fn read_part(&mut self, usb: &mut Usb, file: &DirEntry, offset: u64, len: usize) -> Result<Vec<u8>, FsError> {
        self.with(usb, |vol, d| vol.read_part(d, file, offset, len))
    }

    /// Internal disk `i`: (name, blocks, block size).
    pub fn disk_info(&self, i: usize) -> Option<(String, u64, usize)> {
        disks_now().get(i).map(|d| (d.name.clone(), d.blocks, d.block_size))
    }

    /// The internal disks that say something is wrong with them: (name, what).
    pub fn worrying_disks(&mut self) -> Vec<(String, String)> {
        disks_now().iter_mut().filter_map(|d| Some((d.name.clone(), String::from(d.health()?.trouble()?)))).collect()
    }

    /// Whether Theos may write to internal disk `i` (not a RAID volume it only reads).
    pub fn disk_writable(&self, i: usize) -> bool {
        disks_now().get(i).is_some_and(|d| d.writable())
    }

    /// Whether internal disk `i` is a RAID volume.
    pub fn disk_is_raid(&self, i: usize) -> bool {
        disks_now().get(i).is_some_and(|d| d.volume().is_some())
    }

    pub fn disk_count(&self) -> usize {
        disks_now().len()
    }

    /// Raw access to internal disk `i` (only the installer, after the user confirmed erasing it).
    /// After deep sleep: the internal disks' controllers set up again (the disks stay the
    /// same, in the same order), and Theos's stick found again under its new USB id.
    pub fn after_sleep(&mut self, usb: &Usb) {
        let fresh = crate::disk::scan();
        let mut disks = disks_now();
        if fresh.len() == disks.len() && fresh.iter().zip(disks.iter()).all(|(a, b)| a.name == b.name && a.blocks == b.blocks) {
            *disks = fresh;
        } else {
            kprintln!("storage: the disks look different after sleep ({} before, {} now); kept as they were", disks.len(), fresh.len());
        }
        drop(disks);
        if let Some(l) = self.library.as_mut() {
            if let Backend::BootStick(_) = l.backend {
                if let Some(id) = usb.boot_drive() {
                    l.backend = Backend::BootStick(id);
                } else {
                    kprintln!("storage: Theos's stick isn't back after sleep");
                }
            }
        }
    }

    /// Going to sleep: hard disks stop spinning (they start again when next read).
    pub fn standby(&mut self) {
        for d in disks_now().iter_mut() {
            d.standby();
        }
    }

    /// RAID volumes that were being written are marked clean again once writing has
    /// stopped for a few seconds (`now` in ticks), or now (`force`: turning off). Skipped
    /// while the disks are in use.
    pub fn settle_raid(now: u64, force: bool) {
        let disks = if force { Some(disks_now()) } else { disk::INTERNAL.try_lock() };
        if let Some(mut disks) = disks {
            for d in disks.iter_mut() {
                d.settle(now, force);
            }
        }
    }

    pub fn with_disk<R>(&mut self, i: usize, f: impl FnOnce(&mut dyn BlockDev) -> R) -> Option<R> {
        disks_now().get_mut(i).map(|d| f(d))
    }

    /// Is Theos storage (the one in use) on internal disk `i`?
    pub fn library_on_disk(&self, i: usize) -> bool {
        matches!(self.library.as_ref().map(|l| l.backend), Some(Backend::Internal(d)) if d == i)
    }

    /// Create Theos storage on disk `i` from block `min_start` on (installer), without
    /// switching to it.
    pub fn create_volume_on(&mut self, i: usize, min_start: u64) -> Result<Volume, FsError> {
        let mut disks = disks_now();
        let d = disks.get_mut(i).ok_or(FsError::Io)?;
        let (total, name) = (d.blocks, d.name.clone());
        create_on(d, total, &name, min_start)
    }
}

impl Storage {
    /// The internal disk Theos started from, if it started from one.
    pub fn boot_internal(&mut self, id: [u8; 16]) -> Option<usize> {
        let mut disks = disks_now();
        (0..disks.len()).find(|&i| {
            let d = &mut disks[i];
            let total = d.blocks;
            part::disk_guid(d, total) == Some(id)
        })
    }
}
