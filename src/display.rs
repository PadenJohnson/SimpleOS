//! The screen: the resolutions the PC's firmware offers, what the monitor says about itself
//! (its name, best resolution and refresh rate, from EDID), and changing the resolution.
//!
//! Changes happen at once where possible:
//! - On graphics Theos can drive itself (QEMU, VirtualBox and Bochs: the "Bochs VBE"
//!   registers), the card switches to the new mode.
//! - Otherwise the screen stays in the mode the PC started in (normally the monitor's best)
//!   and a lower resolution is drawn at its size and scaled up to fill the screen, the way a
//!   monitor shows a resolution that isn't its own.
//! - Only a resolution bigger than the start-up mode on other graphics needs a restart: it's
//!   written into the boot loader's settings (boot/theos.conf) with a "# theos-trial" note, and
//!   after the restart Theos asks "Keep this resolution?". If nobody answers, the old one
//!   goes back.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use spin::Mutex;

use crate::fs::{self, part};
use crate::library::Storage;
use crate::usb::Usb;

#[derive(Clone, Default)]
pub struct DisplayInfo {
    /// Resolutions the firmware offers (32-bit colour), biggest first.
    pub modes: Vec<(u32, u32)>,
    pub current: (u32, u32),
    /// Refresh rate in hundredths of a hertz, from the monitor's preferred timing.
    pub refresh: Option<u32>,
    pub monitor: Option<String>,
    /// The monitor's own (best) resolution.
    pub native: Option<(u32, u32)>,
    /// The mode the screen started in, and the one it's in now (can differ from `current`,
    /// the resolution the desktop is drawn at, when that's scaled up).
    pub boot: (u32, u32),
    pub framebuffer: (u32, u32),
    /// The main monitor's EDID as the firmware passed it on.
    pub edid: Vec<u8>,
}

/// Theos can draw a desktop no smaller than this (scaled pixels), so smaller resolutions
/// aren't offered.
pub fn usable(m: (u32, u32)) -> bool {
    m.0 as usize >= crate::settings::MIN_W && m.1 as usize >= crate::settings::MIN_H
}

/// How a resolution can be shown.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    /// The graphics card switches to it.
    Switch,
    /// Drawn at that size and scaled to the screen.
    Scale,
    /// Only after a restart.
    Restart,
}

pub fn change_for(m: (u32, u32)) -> Change {
    let fb = INFO.lock().as_ref().map(|i| i.boot).unwrap_or((0, 0));
    if vbe_present() {
        Change::Switch
    } else if m.0 <= fb.0 && m.1 <= fb.1 {
        Change::Scale
    } else {
        Change::Restart
    }
}

// ---- Bochs VBE (QEMU std VGA, VirtualBox, Bochs) ------------------------------------------

const VBE_INDEX: u16 = 0x01CE;
const VBE_DATA: u16 = 0x01CF;

/// The card's video memory: physical address and size, and where Theos maps it.
struct Vbe {
    phys: u64,
    size: u64,
    virt: u64,
}

static VBE: Mutex<Option<Vbe>> = Mutex::new(None);

fn vbe_reg(i: u16) -> u16 {
    use crate::port::Port;
    unsafe {
        Port::<u16>::new(VBE_INDEX).write(i);
        Port::<u16>::new(VBE_DATA).read()
    }
}

fn vbe_set(i: u16, v: u16) {
    use crate::port::Port;
    unsafe {
        Port::<u16>::new(VBE_INDEX).write(i);
        Port::<u16>::new(VBE_DATA).write(v);
    }
}

pub fn vbe_present() -> bool {
    #[cfg(target_arch = "aarch64")]
    if crate::ramfb::present() {
        return true;
    }
    VBE.lock().is_some()
}

/// Look for graphics Theos can switch modes on itself: QEMU's standard VGA (1234:1111) or
/// VirtualBox's (80EE:BEEF), answering on the Bochs VBE registers.
pub fn init_driver() {
    let Some(dev) = crate::pci::scan().into_iter().find(|d| d.class == 3 && matches!((d.vendor, d.device), (0x1234, 0x1111) | (0x80EE, 0xBEEF))) else { return };
    let id = vbe_reg(0);
    if !(0xB0C0..=0xB0CF).contains(&id) {
        kprintln!("display: graphics {:04x}:{:04x} without Bochs VBE ({:#x})", dev.vendor, dev.device, id);
        return;
    }
    let Some((phys, bar)) = dev.bar(0) else { return };
    // Newer versions tell the memory size (in 64 KiB); otherwise the BAR's size.
    let mem64k = if id >= 0xB0C5 { vbe_reg(0x0A) as u64 } else { 0 };
    let size = if mem64k > 0 { mem64k * 65536 } else { bar }.min(bar.max(16 << 20));
    let virt = crate::memory::map_framebuffer(phys, size);
    kprintln!("display: Bochs VBE {:#x}, {} MiB video memory: resolution changes need no restart", id, size >> 20);
    *VBE.lock() = Some(Vbe { phys, size, virt });
}

/// Switch the card to w x h at 32 bits; returns where the picture now is and its row length.
pub fn vbe_switch(w: u32, h: u32) -> Option<(*mut u8, usize)> {
    // (QEMU's ARM machine: its ramfb, sized by Theos.)
    #[cfg(target_arch = "aarch64")]
    if crate::ramfb::present() {
        let r = crate::ramfb::switch(w, h)?;
        if let Some(i) = INFO.lock().as_mut() {
            i.framebuffer = (w, h);
        }
        return Some(r);
    }
    let g = VBE.lock();
    let v = g.as_ref()?;
    if w as u64 * h as u64 * 4 > v.size || w > 0xFFFF || h > 0xFFFF {
        return None;
    }
    vbe_set(4, 0); // off while changing
    vbe_set(3, 32);
    vbe_set(1, w as u16);
    vbe_set(2, h as u16);
    vbe_set(6, w as u16); // virtual width and height
    vbe_set(7, h as u16);
    vbe_set(8, 0);
    vbe_set(9, 0);
    vbe_set(4, 0x01 | 0x40); // enabled, linear framebuffer
    // Unblank (the VGA attribute controller's "palette address source" bit, as Linux's bochs
    // driver does): after a reset, as after deep sleep, the picture stays dark without it.
    unsafe {
        crate::port::Port::<u8>::new(0x3DA).read();
        crate::port::Port::<u8>::new(0x3C0).write(0x20);
    }
    if vbe_reg(1) != w as u16 || vbe_reg(2) != h as u16 {
        return None;
    }
    let _ = v.phys;
    let mut info = INFO.lock();
    if let Some(i) = info.as_mut() {
        i.framebuffer = (w, h);
    }
    Some((v.virt as *mut u8, w as usize * 4))
}

/// The desktop is now drawn at this resolution.
pub fn set_current(m: (u32, u32)) {
    if let Some(i) = INFO.lock().as_mut() {
        i.current = m;
    }
}

pub static INFO: Mutex<Option<DisplayInfo>> = Mutex::new(None);

/// How many screens (monitors) the firmware switched on.
static SCREENS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(1);

pub fn set_screens(n: usize) {
    SCREENS.store(n.max(1), core::sync::atomic::Ordering::Relaxed);
}

pub fn screens() -> usize {
    SCREENS.load(core::sync::atomic::Ordering::Relaxed)
}

/// The second monitor the desktop is shown on, once there is one: its name and resolution.
static SECOND: Mutex<Option<(String, (u32, u32))>> = Mutex::new(None);

pub fn set_second(name: String, res: (u32, u32)) {
    *SECOND.lock() = Some((name, res));
}

pub fn second() -> Option<(String, (u32, u32))> {
    SECOND.lock().clone()
}

/// A monitor plugged in that nothing shows a picture on yet, which Theos's NVIDIA driver (RTX
/// 30 series) or Intel driver (Sandy and Ivy Bridge) can light: its name and resolution.
pub fn waiting_monitor() -> Option<(String, (u32, u32))> {
    crate::nvidia::light::waiting().or_else(crate::intel::waiting)
}

/// Light the waiting monitor; what happened, for the log.
pub fn light_waiting() -> String {
    if crate::nvidia::light::waiting().is_some() {
        crate::nvidia::light::light_second()
    } else {
        crate::intel::light_second()
    }
}

/// The second monitor a driver lit: (CPU address, width, height, bytes a row) of its picture.
pub fn lit_monitor() -> Option<(u64, u32, u32, u32)> {
    crate::nvidia::light::second_screen().or_else(crate::nvidia::evo::second_screen).or_else(crate::intel::second_screen)
}

/// The refresh rate Settings > Display asks for, in hundredths of a hertz (0: each monitor's
/// own choice): the drivers that light monitors themselves (Intel, NVIDIA) light them at
/// the rate nearest it.
pub static REFRESH: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// The refresh rate asked for changed: the monitor Theos lit changes to it now where its
/// driver can (Intel), else it's used the next time a monitor is lit. What happened.
pub fn set_refresh(hz100: u32) -> Option<String> {
    REFRESH.store(hz100, core::sync::atomic::Ordering::Relaxed);
    crate::nvidia::evo::REFRESH.store(hz100, core::sync::atomic::Ordering::Relaxed);
    if let Some(m) = crate::intel::set_refresh(hz100) {
        return Some(m);
    }
    crate::nvidia::light::second_name().map(|n| format!("\"{}\" changes to the new refresh rate when it's next lit (the next start)", n))
}

/// The refresh rates to choose from (hundredths of a hertz, fastest first): those the
/// monitor Theos lights itself offers at the size it shows (and its socket carries).
pub fn refresh_choices() -> Vec<u32> {
    if let Some((e, w, h, max)) = crate::intel::lit_edid() {
        let mut v: Vec<u32> = crate::edid::timings(&e).iter().filter(|t| (t.hact, t.vact) == (w, h) && crate::intel::fits(t, max)).map(|t| t.hz100()).collect();
        v.sort_unstable_by(|a, b| b.cmp(a));
        v.dedup();
        return v;
    }
    if let Some((e, w, h)) = crate::nvidia::light::second_edid() {
        return crate::edid::rates_at(&e, w, h);
    }
    Vec::new()
}

/// A line under Settings > Display's refresh rate: what it applies to, and the screens' rates.
pub fn refresh_help(want: u32) -> String {
    let info = INFO.lock().clone().unwrap_or_default();
    let main = info.refresh.map(crate::edid::hz_text);
    if let Some(hz) = crate::intel::lit_hz() {
        let name = lit_name().unwrap_or_default();
        return format!("{}: {} Hz now, changes at once{}", name, hz, main.map(|m| format!("; this screen {} (set by the PC)", m)).unwrap_or_default());
    }
    if let Some(n) = crate::nvidia::light::second_name() {
        let _ = want;
        return format!("{}: changes when it's next lit (the next start)", n);
    }
    match main {
        Some(m) => format!("This screen: {}, set by the PC's firmware. A second monitor Theos lights uses this", m),
        None => String::from("Set by the PC's firmware here. A second monitor Theos lights uses this"),
    }
}

pub fn lit_name() -> Option<String> {
    crate::nvidia::light::second_name().or_else(crate::nvidia::evo::second_name).or_else(crate::intel::second_name)
}

pub fn init(modes: &[(u32, u32, u16)], current: (u32, u32), edid: Option<&[u8]>) {
    let mut m: Vec<(u32, u32)> = modes.iter().filter(|x| x.2 == 32 && x.0 >= 640 && x.1 >= 480).map(|x| (x.0, x.1)).collect();
    m.push(current);
    m.sort_by(|a, b| (b.0 * b.1, b.0).cmp(&(a.0 * a.1, a.0)));
    m.dedup();
    let mut info = DisplayInfo { modes: m, current, boot: current, framebuffer: current, ..DisplayInfo::default() };
    if let Some(e) = edid {
        parse_edid(e, &mut info);
        info.edid = e.to_vec();
    }
    kprintln!(
        "display: {}x{}, {} modes, monitor {:?} best {:?} at {}",
        current.0,
        current.1,
        info.modes.len(),
        info.monitor,
        info.native,
        info.refresh.map(|r| format!("{}.{:02} Hz", r / 100, r % 100)).unwrap_or_else(|| String::from("? Hz"))
    );
    *INFO.lock() = Some(info);
}

fn parse_edid(e: &[u8], info: &mut DisplayInfo) {
    if e.len() < 128 || e[0..8] != [0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0] {
        return;
    }
    for k in 0..4 {
        let d = &e[54 + k * 18..54 + k * 18 + 18];
        let clock = u16::from_le_bytes([d[0], d[1]]) as u64 * 10_000; // Hz
        if clock != 0 {
            if k == 0 {
                let ha = d[2] as u64 | ((d[4] as u64 >> 4) << 8);
                let hb = d[3] as u64 | ((d[4] as u64 & 15) << 8);
                let va = d[5] as u64 | ((d[7] as u64 >> 4) << 8);
                let vb = d[6] as u64 | ((d[7] as u64 & 15) << 8);
                let total = (ha + hb) * (va + vb);
                if total > 0 {
                    info.refresh = Some((clock * 100 / total) as u32);
                    info.native = Some((ha as u32, va as u32));
                }
            }
        } else if d[3] == 0xFC {
            let name: String = d[5..18].iter().take_while(|&&b| b != 0x0A).map(|&b| b as char).collect();
            let name = String::from(name.trim());
            if !name.is_empty() {
                info.monitor = Some(name);
            }
        }
    }
}

/// Work on the boot partition Theos started from (internal disk or its USB stick).
fn with_boot_esp<R>(storage: &mut Storage, usb: &mut Usb, f: impl FnOnce(&mut fs::Volume, &mut dyn fs::BlockDev) -> Result<R, String>) -> Result<R, String> {
    let id = usb.boot_disk_id().ok_or("Theos can't tell which disk it started from")?;
    if let Some(i) = storage.boot_internal(id) {
        let total = storage.disk_info(i).map(|d| d.1).unwrap_or(0);
        return storage.with_disk(i, |dev| on_esp(dev, total, f)).unwrap_or_else(|| Err(String::from("disk not found")));
    }
    let drive = usb.boot_drive().ok_or("the Theos USB stick isn't reachable")?;
    let (mut dev, total) = usb.boot_disk(drive).ok_or("the Theos USB stick isn't reachable")?;
    on_esp(&mut dev, total, f)
}

fn on_esp<R>(dev: &mut dyn fs::BlockDev, total: u64, f: impl FnOnce(&mut fs::Volume, &mut dyn fs::BlockDev) -> Result<R, String>) -> Result<R, String> {
    let g = part::read_gpt(dev, total).ok_or("the start-up disk's partition table can't be read")?;
    let (_, first, last) = part::esp(&g).ok_or("the start-up disk has no boot partition")?;
    let mut vol = fs::mount(dev, first, last - first + 1).ok_or("the boot partition can't be read")?;
    f(&mut vol, dev)
}

/// The boot partition, kept mounted for reading songs from it: mounting it again for each
/// read would work out a file's clusters again every time. Forgotten whenever Theos writes
/// there.
static BOOT_VOL: spin::Mutex<Option<fs::Volume>> = spin::Mutex::new(None);

/// Forget the kept boot partition (something was written to it).
pub fn forget_boot_volume() {
    *BOOT_VOL.lock() = None;
}

/// Read from the boot partition through the kept mount (mounting it the first time).
fn with_boot_read<R>(storage: &mut Storage, usb: &mut Usb, f: impl FnOnce(&mut fs::Volume, &mut dyn fs::BlockDev) -> Result<R, String>) -> Result<R, String> {
    let kept = BOOT_VOL.lock().take();
    let run = move |dev: &mut dyn fs::BlockDev, total: u64| -> Result<R, String> {
        let mut vol = match kept {
            Some(v) => v,
            None => {
                let g = part::read_gpt(dev, total).ok_or("the start-up disk's partition table can't be read")?;
                let (_, first, last) = part::esp(&g).ok_or("the start-up disk has no boot partition")?;
                fs::mount(dev, first, last - first + 1).ok_or("the boot partition can't be read")?
            }
        };
        let r = f(&mut vol, dev);
        *BOOT_VOL.lock() = Some(vol);
        r
    };
    let id = usb.boot_disk_id().ok_or("Theos can't tell which disk it started from")?;
    if let Some(i) = storage.boot_internal(id) {
        let total = storage.disk_info(i).map(|d| d.1).unwrap_or(0);
        return storage.with_disk(i, |dev| run(dev, total)).unwrap_or_else(|| Err(String::from("disk not found")));
    }
    let drive = usb.boot_drive().ok_or("the Theos USB stick isn't reachable")?;
    let (mut dev, total) = usb.boot_disk(drive).ok_or("the Theos USB stick isn't reachable")?;
    run(&mut dev, total)
}

/// The files in a folder at the top of the boot partition (the demo songs in "music").
pub fn boot_folder(storage: &mut Storage, usb: &mut Usb, folder: &str) -> Result<Vec<fs::DirEntry>, String> {
    with_boot_read(storage, usb, |vol, dev| {
        let root = vol.root();
        match vol.find(dev, &root, folder).map_err(|e| String::from(e.message()))? {
            Some(d) if d.is_dir => vol.list(dev, &d).map_err(|e| String::from(e.message())),
            _ => Ok(Vec::new()),
        }
    })
}

/// The files and folders in a folder of the boot partition (one from `boot_folder`, or from
/// this).
pub fn boot_list(storage: &mut Storage, usb: &mut Usb, dir: &fs::DirEntry) -> Result<Vec<fs::DirEntry>, String> {
    with_boot_read(storage, usb, |vol, dev| vol.list(dev, dir).map_err(|e| String::from(e.message())))
}

/// Part of a file in the boot partition (from `boot_folder`).
pub fn boot_read_part(storage: &mut Storage, usb: &mut Usb, file: &fs::DirEntry, offset: u64, len: usize) -> Option<Vec<u8>> {
    with_boot_read(storage, usb, |vol, dev| vol.read_part(dev, file, offset, len).map_err(|e| String::from(e.message()))).ok()
}

/// The boot loader settings, and the folder they're in ("boot" or the root).
pub fn read_config(storage: &mut Storage, usb: &mut Usb) -> Result<String, String> {
    with_boot_esp(storage, usb, |vol, dev| {
        let root = vol.root();
        let dir = match vol.find(dev, &root, "boot").map_err(|e| String::from(e.message()))? {
            Some(d) if d.is_dir => d,
            _ => root.clone(),
        };
        let (file, _) = config_file(vol, dev, &dir)?;
        let data = vol.read_file(dev, &file).map_err(|e| String::from(e.message()))?;
        Ok(String::from_utf8_lossy(&data).into_owned())
    })
}

/// The boot loader settings' file and its name: theos.conf (Theos's own boot loader), or
/// limine.conf on a stick or disk set up before it (started by Limine, which reads the same
/// form).
fn config_file(vol: &mut fs::Volume, dev: &mut dyn fs::BlockDev, dir: &fs::DirEntry) -> Result<(fs::DirEntry, &'static str), String> {
    for name in ["theos.conf", "limine.conf"] {
        if let Some(f) = vol.find(dev, dir, name).map_err(|e| String::from(e.message()))? {
            return Ok((f, name));
        }
    }
    Err(String::from("the boot settings (boot/theos.conf) are missing"))
}

/// Keep the boot loader's own words ("Loading executable...") off the screen before the boot
/// screen: add "quiet: yes" to an older install's limine.conf, once (after its global
/// settings' first line, before the boot entry). (Theos's own loader shows nothing.)
pub fn ensure_quiet_boot(storage: &mut Storage, usb: &mut Usb) {
    let Ok(text) = read_config(storage, usb) else { return };
    if !text.lines().any(|l| l.trim() == "protocol: limine") || text.lines().any(|l| l.trim().to_ascii_lowercase().starts_with("quiet:")) {
        return;
    }
    let mut out = String::new();
    let mut added = false;
    for l in text.lines() {
        out.push_str(l);
        out.push('\n');
        if !added && l.trim().to_ascii_lowercase().starts_with("timeout:") {
            out.push_str("quiet: yes\n");
            added = true;
        }
    }
    if !added {
        out.insert_str(0, "quiet: yes\n");
    }
    match write_config(storage, usb, &out) {
        Ok(()) => kprintln!("display: the boot loader now starts quietly (quiet: yes in limine.conf)"),
        Err(e) => kprintln!("display: couldn't make the boot loader quiet: {}", e),
    }
}

/// Replace the boot loader settings safely: write a new file, check it, then switch it in.
pub fn write_config(storage: &mut Storage, usb: &mut Usb, text: &str) -> Result<(), String> {
    forget_boot_volume();
    let data = text.as_bytes();
    with_boot_esp(storage, usb, |vol, dev| {
        vol.enable_writes(dev).map_err(|e| String::from(e.message()))?;
        let root = vol.root();
        let dir = match vol.find(dev, &root, "boot").map_err(|e| String::from(e.message()))? {
            Some(d) if d.is_dir => d,
            _ => root.clone(),
        };
        let (_, name) = config_file(vol, dev, &dir)?;
        let new = if name == "theos.conf" { "theos.new" } else { "limine.new" };
        let _ = vol.fat_delete(dev, &dir, new);
        let staged = vol.create_file(dev, &dir, new, data).map_err(|e| format!("writing the new settings: {}", e.message()))?;
        if vol.read_file(dev, &staged).map_err(|e| String::from(e.message()))? != data {
            let _ = vol.fat_delete(dev, &dir, new);
            return Err(String::from("the new settings didn't read back correctly"));
        }
        vol.fat_swap_in(dev, &dir, name, new).map_err(|e| format!("switching the settings: {}", e.message()))?;
        Ok(())
    })
}

/// Write files to the top of the boot partition (the Theos stick or the installed disk's),
/// replacing ones with the same names: the diagnostics saved with F12, S.
pub fn write_boot_files(storage: &mut Storage, usb: &mut Usb, files: &[(&str, &[u8])]) -> Result<(), String> {
    forget_boot_volume();
    with_boot_esp(storage, usb, |vol, dev| {
        vol.enable_writes(dev).map_err(|e| String::from(e.message()))?;
        let root = vol.root();
        for (name, data) in files {
            let _ = vol.fat_delete(dev, &root, name);
            vol.create_file(dev, &root, name, data).map_err(|e| format!("writing {}: {}", name, e.message()))?;
        }
        Ok(())
    })
}

/// The resolution the boot settings ask for (None = the firmware's choice).
pub fn configured(text: &str) -> Option<(u32, u32)> {
    text.lines().find_map(|l| l.trim().strip_prefix("resolution:")).and_then(parse_res)
}

fn parse_res(s: &str) -> Option<(u32, u32)> {
    let mut it = s.trim().split('x');
    Some((it.next()?.trim().parse().ok()?, it.next()?.trim().parse().ok()?))
}

/// A resolution being tried: the one to go back to (None = the firmware's choice).
pub fn trial(text: &str) -> Option<Option<(u32, u32)>> {
    // (Or the note as Theos wrote it before it was renamed.)
    let p = text.lines().find_map(|l| l.trim().strip_prefix("# theos-trial previous=").or_else(|| l.trim().strip_prefix("# solon-trial previous=")))?;
    Some(parse_res(p))
}

/// The boot settings with a new resolution (None = let the firmware choose), optionally marked as
/// a trial that can go back to `previous`.
pub fn with_resolution(text: &str, res: Option<(u32, u32)>, trial_previous: Option<Option<(u32, u32)>>) -> String {
    let mut out = String::new();
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with("resolution:") || t.starts_with("# theos-trial") || t.starts_with("# solon-trial") {
            continue;
        }
        out.push_str(l);
        out.push('\n');
    }
    while out.ends_with("\n\n") {
        out.pop();
    }
    if let Some((w, h)) = res {
        out.push_str(&format!("    resolution: {}x{}\n", w, h));
    }
    if let Some(prev) = trial_previous {
        match prev {
            Some((w, h)) => out.push_str(&format!("# theos-trial previous={}x{}\n", w, h)),
            None => out.push_str("# theos-trial previous=default\n"),
        }
    }
    out
}
