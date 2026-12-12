//! Updating an installed Theos from a USB drive: a newly written Theos stick, or any USB
//! drive with the Theos files (the `boot` folder from `dist\theos-usb`) copied onto it.
//!
//! Only the kernel (`boot/kernel` in the boot partition) is replaced. Photos, documents and
//! settings live in Theos storage and aren't touched. The new kernel is written next to the
//! old one, read back and compared, and then the directory entry is switched over in one
//! sector write, so a power cut leaves either the old or the new kernel, never neither.
//! (The boot loader itself stays: a new boot loader would need reinstalling. With Secure Boot
//! it starts only kernels signed with its key, so a kernel signed with another key is refused.)

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::fs::{self, part};
use crate::library::Storage;
use crate::usb::Usb;

/// A kernel's build (commit) and commit time.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Build {
    pub id: String,
    pub time: u64,
}

impl Build {
    pub fn current() -> Build {
        Build { id: String::from(crate::stamp::build()), time: crate::stamp::build_time() }
    }

    /// "a93a5c0 (2026-11-20)"
    pub fn label(&self) -> String {
        if self.time == 0 {
            return self.id.clone();
        }
        let (y, m, d) = crate::doc::sheet::date_parts(self.time as f64 / 86400.0 + 25569.0);
        format!("{} ({}-{:02}-{:02})", self.id, y, m, d)
    }
}

/// A Theos kernel found on a USB drive.
#[derive(Clone)]
pub struct Candidate {
    pub label: String,
    pub build: Build,
}

/// The build marker inside a kernel file, if it is a Theos kernel.
pub fn kernel_build(data: &[u8]) -> Option<Build> {
    if data.len() < 64 || &data[..4] != b"\x7FELF" {
        return None;
    }
    // (Theos's old name: see `stamp::KERNEL_MARK`.)
    let tag = b"SOLON-KERNEL:";
    let at = data.windows(tag.len()).position(|w| w == tag)? + tag.len();
    let end = data[at..].iter().take(80).position(|&b| b == b';')? + at;
    let text = core::str::from_utf8(&data[at..end]).ok()?;
    let (id, time) = text.rsplit_once(':')?;
    Some(Build { id: String::from(id), time: time.parse().ok()? })
}

/// Whether a kernel file runs on this kind of processor (its ELF header's machine: a PC's
/// 64-bit x86 or a Raspberry Pi's 64-bit ARM), so a PC stick never updates a Pi or the other way.
fn for_this_processor(data: &[u8]) -> bool {
    const MACHINE: u16 = if cfg!(target_arch = "aarch64") { 0xB7 } else { 0x3E };
    data.len() > 20 && data[..4] == *b"\x7fELF" && u16::from_le_bytes([data[18], data[19]]) == MACHINE
}

/// Look for Theos kernels on the plugged-in USB drives (not phones).
pub fn find(usb: &mut Usb) -> Vec<(Candidate, Vec<u8>)> {
    let mut out = Vec::new();
    for s in usb.sources().into_iter().filter(|s| !s.phone) {
        let Some(root) = usb.source_root(s.drive, s.vol) else { continue };
        let Ok(top) = usb.list(s.drive, s.vol, &root) else { continue };
        let Some(boot) = top.into_iter().find(|e| e.is_dir && e.name.eq_ignore_ascii_case("boot")) else { continue };
        let Ok(files) = usb.list(s.drive, s.vol, &boot) else { continue };
        let Some(k) = files.into_iter().find(|e| !e.is_dir && e.name.eq_ignore_ascii_case("kernel") && e.size < 64 * 1024 * 1024) else { continue };
        let Ok(data) = usb.read_file(s.drive, s.vol, &k) else { continue };
        if !for_this_processor(&data) {
            kprintln!("update: the Theos on \"{}\" is for another kind of computer (PC or Raspberry Pi); left alone", s.label);
            continue;
        }
        if let Some(build) = kernel_build(&data) {
            kprintln!("update: Theos {} on \"{}\"", build.label(), s.label);
            out.push((Candidate { label: s.label, build }, data));
        }
    }
    out
}

/// Replace the kernel in the boot partition of internal disk `disk` with `data`.
pub fn apply(storage: &mut Storage, disk: usize, data: &[u8]) -> Result<(), String> {
    crate::display::forget_boot_volume();
    if kernel_build(data).is_none() {
        return Err(String::from("That file isn't a Theos kernel"));
    }
    let total = storage.disk_info(disk).ok_or("disk not found")?.1;
    let r = storage.with_disk(disk, |dev| -> Result<(), String> {
        let g = part::read_gpt(dev, total).ok_or("the disk's partition table can't be read")?;
        let (_, first, last) = part::esp(&g).ok_or("the disk has no boot partition")?;
        let mut vol = fs::mount(dev, first, last - first + 1).ok_or("the boot partition can't be read")?;
        vol.enable_writes(dev).map_err(|e| e.message())?;
        let root = vol.root();
        let boot = vol.find(dev, &root, "boot").map_err(|e| e.message())?.filter(|e| e.is_dir).ok_or("the boot partition has no boot folder")?;
        // With Secure Boot on, this disk's boot loader starts only kernels signed with the key
        // it carries: a kernel signed with another would leave the computer unable to start.
        if let Some(key) = loader_key(&mut vol, dev) {
            if !crate::signed::signed_by(data, &key) {
                return Err(String::from("This version of Theos was signed by someone other than the maker of the Theos on this computer, so it might not start with Secure Boot on. Install it instead of updating."));
            }
        }
        // A leftover from an update that stopped part way.
        let _ = vol.fat_delete(dev, &boot, "kernel.new");
        let staged = vol.create_file(dev, &boot, "kernel.new", data).map_err(|e| format!("writing the new version: {}", e.message()))?;
        if vol.read_file(dev, &staged).map_err(|e| e.message())? != data {
            let _ = vol.fat_delete(dev, &boot, "kernel.new");
            return Err(String::from("the new version didn't read back correctly"));
        }
        vol.fat_swap_in(dev, &boot, "kernel", "kernel.new").map_err(|e| format!("switching to the new version: {}", e.message()))?;
        let now = vol.find(dev, &boot, "kernel").map_err(|e| e.message())?.ok_or("the kernel is missing")?;
        if vol.read_file(dev, &now).map_err(|e| e.message())? != data {
            return Err(String::from("the switched kernel doesn't match"));
        }
        Ok(())
    });
    match r {
        Some(Ok(())) => {
            kprintln!("update: kernel replaced on disk {} ({} bytes)", disk, data.len());
            Ok(())
        }
        Some(Err(e)) => Err(e),
        None => Err(String::from("disk not found")),
    }
}

/// The kernel-signing key the boot loader on this boot partition carries (Theos's own loader:
/// EFI/BOOT/grubx64.efi behind shim, or BOOTX64.EFI / BOOTAA64.EFI), if it has one.
fn loader_key(vol: &mut fs::Volume, dev: &mut dyn fs::BlockDev) -> Option<[u8; 32]> {
    let root = vol.root();
    let efi = vol.find(dev, &root, "EFI").ok()??;
    let boot = vol.find(dev, &efi, "BOOT").ok()??;
    for name in ["grubx64.efi", "BOOTX64.EFI", "BOOTAA64.EFI"] {
        let Some(f) = vol.find(dev, &boot, name).ok().flatten() else { continue };
        if f.size > 8 * 1024 * 1024 {
            continue;
        }
        if let Some(k) = vol.read_file(dev, &f).ok().and_then(|d| crate::signed::loader_key(&d)) {
            return Some(k);
        }
    }
    None
}
