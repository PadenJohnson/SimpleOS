//! USB devices on top of xHCI: enumeration, hot-plug, hubs, HID boot keyboards/mice,
//! and mass-storage drives with their mounted volumes (read; written only by Copy to USB and Erase).

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::Ordering::Relaxed;

use crate::fs::{self, BlockDev, DirEntry, FsError, Volume};
use crate::interrupts::{sleep_ms, HZ, TICKS};
use crate::memory::Dma;
use crate::msc::MassStorage;
use crate::usbprint::UsbPrinter;
use crate::phone::Phone;
use crate::pci;
use crate::ps2;
use crate::ehci::Ehci;
use crate::hc::Hc;
use crate::ohci::Ohci;
use crate::uhci::Uhci;
use crate::xhci::{dma_buf, EpConfig, EpType, Speed, UsbError, Xhci, CC_SHORT, CC_SUCCESS};

pub struct Drive {
    pub id: u32,
    /// This is the stick Solon booted from (the only USB drive Solon may write to).
    pub is_boot: bool,
    pub name: String,
    pub media: Media,
    pub block_size: usize,
    pub blocks: u64,
    pub volumes: Vec<Volume>,
    /// Its real size is being checked (Disks): nothing else may write to it meanwhile.
    pub checking: bool,
    /// When something was last written to it (ticks).
    pub written_at: u64,
}

/// What a drive is: a USB one, or the disc in a CD/DVD drive inside the PC (an index into
/// `Usb::optical`).
pub enum Media {
    Usb { ctrl: usize, slot: u8, ms: MassStorage },
    Disc(usize),
    /// An SD card in a slot built into the computer (an index into `Usb::cards`).
    Card(usize),
    /// Other partitions of an internal disk (an index into `disk::INTERNAL`): a Windows
    /// that's installed beside Solon, a data partition. Read only.
    Internal(usize),
}

impl Drive {
    /// Part of the computer (not something plugged in), and only ever read.
    pub fn is_internal(&self) -> bool {
        matches!(self.media, Media::Internal(_))
    }
    pub fn size_bytes(&self) -> u64 {
        self.blocks * self.block_size as u64
    }
    pub fn is_disc(&self) -> bool {
        matches!(self.media, Media::Disc(_))
    }
    fn on_usb(&self, ci: usize, gone: &[u8]) -> bool {
        matches!(&self.media, Media::Usb { ctrl, slot, .. } if *ctrl == ci && gone.contains(slot))
    }
}

enum HidKind {
    /// Boot keyboards and mice: the simple fixed report every one of them can send.
    Keyboard,
    Mouse,
    /// Anything else HID, read through its report descriptor (`hid.rs`): tablets, touch
    /// screens, media keys, gamepads, keyboards and mice in their full report format.
    Report(Box<crate::hid::Device>),
    /// An Xbox 360-style controller.
    XInput(Box<crate::hid::XInput>),
}

impl HidKind {
    fn name(&self) -> &'static str {
        match self {
            HidKind::Keyboard => "keyboard",
            HidKind::Mouse => "mouse",
            HidKind::Report(d) => crate::hid::describe(&d.desc),
            HidKind::XInput(_) => "Xbox controller",
        }
    }
}

struct Hid {
    ctrl: usize,
    slot: u8,
    dci: u8,
    len: usize,
    kind: HidKind,
    buf: Dma,
    prev: [u8; 8],
    /// Its first report has come in (logged once, to show the path works).
    seen: bool,
}

/// A Bluetooth adapter (class E0/01/01): commands by control transfer, events on an
/// interrupt endpoint, data (ACL) on two bulk ones. The protocol is `bt.rs`.
struct BtAdapter {
    ctrl: usize,
    slot: u8,
    iface: u8,
    ev_dci: u8,
    ev_mps: usize,
    in_dci: u8,
    out_dci: u8,
    ev_buf: Dma,
    in_buf: Dma,
    out_buf: Dma,
    cmd_buf: Dma,
    /// An event arriving in pieces (the endpoint's packets are small).
    event: Vec<u8>,
    stack: crate::bt::Stack,
    /// Firmware being loaded first (Intel's, Realtek's), and the file it's waiting for.
    fw: Option<crate::btfw::Loader>,
    want_file: Option<String>,
    /// Sound to a Bluetooth speaker: whether it's been asked to play, when its stream
    /// began (microseconds; 0: not yet) and how many frames have gone since, the 48 to
    /// 44.1 kHz converter for speakers that need it, and (when, frames handed out so far)
    /// for knowing what has been heard by now.
    audio_on: bool,
    audio_t0: u64,
    audio_sent: u64,
    to44: crate::bta2dp::To44,
    audio_heard: alloc::collections::VecDeque<(u64, u64)>,
}

/// Where a device sits in the USB tree.
#[derive(Clone, Copy)]
struct Place {
    root_port: u8,
    route: u32,
    /// Number of hubs between the device and the computer.
    depth: u8,
    /// Transaction translator for low/full-speed devices behind a high-speed hub.
    tt: Option<(u8, u8, bool)>,
    /// (hub slot, hub port) or None if plugged straight into the computer.
    parent: Option<(u8, u8)>,
}

struct Dev {
    ctrl: usize,
    slot: u8,
    place: Place,
}

struct Hub {
    ctrl: usize,
    slot: u8,
    ports: u8,
    speed: Speed,
    place: Place,
}

pub struct Usb {
    hcs: Vec<Hc>,
    devs: Vec<Dev>,
    hubs: Vec<Hub>,
    hids: Vec<Hid>,
    pub drives: Vec<Drive>,
    pub printers: Vec<UsbPrinter>,
    /// Phones and cameras (MTP / PTP). Read only.
    pub phones: Vec<Phone>,
    /// USB sound devices (headsets, speakers, headphones).
    audio: Vec<crate::usbaudio::Device>,
    /// USB cameras (on USB 3 controllers).
    cameras: Vec<crate::uvc::Device>,
    bt: Vec<BtAdapter>,
    /// Hub ports whose device couldn't be set up: (controller, hub slot, port, tries). After
    /// three, the port is left alone until something is plugged in there again.
    failed: Vec<(usize, u8, u8, u8)>,
    /// The paired Bluetooth devices, as saved (handed to an adapter when it appears).
    pub bt_saved: Option<String>,
    /// Paired devices changed: the desktop saves this.
    pub bt_save: Option<String>,
    next_id: u32,
    next_hub_poll: u64,
    /// CD/DVD drives inside the PC; the disc in one shows up in `drives` while it's in.
    pub optical: Vec<crate::optical::Optical>,
    /// SD card slots built into the computer; the card in one shows up in `drives`.
    pub cards: Vec<crate::sdhci::Slot>,
    boot_disk: Option<[u8; 16]>,
    /// USB card reader slots (and other removable media) with nothing in yet: asked every
    /// two seconds; a card that goes in becomes a drive, and one taken out comes back here.
    waiting: Vec<Waiting>,
    next_slot_check: u64,
}

/// Boot option "selftest=files": when (ticks) and with what to unlock BitLocker volumes.
pub static FILES_TEST_AT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
pub static FILES_TEST_SECRET: spin::Mutex<String> = spin::Mutex::new(String::new());
/// When (in ticks) "selftest=copyto" with "selftest-delay" runs: for cards put in later.
pub static COPY_TEST_AT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// A USB card reader's empty slot.
struct Waiting {
    ctrl: usize,
    slot: u8,
    ms: MassStorage,
    name: String,
}

/// A drive as a block device for the file system code (read only).
enum Disk<'a> {
    Usb { hc: &'a mut Hc, ms: &'a mut MassStorage },
    Disc(crate::optical::DiscIo<'a>),
    Card(&'a mut crate::sdhci::Slot),
    /// An internal disk (None: Solon storage is using the disks this moment).
    Internal(Option<spin::MutexGuard<'static, Vec<crate::disk::InternalDisk>>>, usize),
}

impl<'a> Disk<'a> {
    fn of(hcs: &'a mut [Hc], optical: &'a mut [crate::optical::Optical], cards: &'a mut [crate::sdhci::Slot], media: &'a mut Media) -> Disk<'a> {
        match media {
            Media::Usb { ctrl, ms, .. } => Disk::Usb { hc: &mut hcs[*ctrl], ms },
            Media::Disc(k) => Disk::Disc(crate::optical::DiscIo { o: &mut optical[*k], hcs }),
            Media::Card(k) => Disk::Card(&mut cards[*k]),
            Media::Internal(k) => Disk::Internal(crate::disk::INTERNAL.try_lock(), *k),
        }
    }
}

/// Another drive as a *writable* block device (Files' "Copy to", Disks' erase): a USB drive
/// (never the boot stick: the callers check) or an SD card.
enum Writable<'a> {
    Usb(BootDisk<'a>),
    Card(&'a mut crate::sdhci::Slot),
}

impl BlockDev for Writable<'_> {
    fn block_size(&self) -> usize {
        match self {
            Writable::Usb(d) => d.block_size(),
            Writable::Card(c) => c.block_size(),
        }
    }
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), FsError> {
        match self {
            Writable::Usb(d) => d.read_blocks(lba, buf),
            Writable::Card(c) => c.read_blocks(lba, buf),
        }
    }
    fn write_blocks(&mut self, lba: u64, buf: &[u8]) -> Result<(), FsError> {
        match self {
            Writable::Usb(d) => d.write_blocks(lba, buf),
            Writable::Card(c) => c.write_blocks(lba, buf),
        }
    }
    fn flush(&mut self) -> Result<(), FsError> {
        match self {
            Writable::Usb(d) => d.flush(),
            Writable::Card(c) => c.flush(),
        }
    }
}

fn writable<'a>(hcs: &'a mut [Hc], cards: &'a mut [crate::sdhci::Slot], media: &'a mut Media) -> Result<Writable<'a>, FsError> {
    match media {
        Media::Usb { ctrl, ms, .. } => Ok(Writable::Usb(BootDisk { hc: &mut hcs[*ctrl], ms })),
        Media::Card(k) => Ok(Writable::Card(&mut cards[*k])),
        // (Never an internal disk's other partitions: those are someone else's.)
        Media::Disc(_) | Media::Internal(_) => Err(FsError::ReadOnly),
    }
}

impl BlockDev for Disk<'_> {
    fn block_size(&self) -> usize {
        match self {
            Disk::Usb { ms, .. } => ms.block_size as usize,
            Disk::Disc(_) => 2048,
            Disk::Card(c) => c.block_size(),
            Disk::Internal(g, k) => g.as_ref().and_then(|g| g.get(*k)).map_or(512, |d| d.block_size),
        }
    }
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), FsError> {
        match self {
            Disk::Usb { hc, ms } => ms.read(hc, lba, buf).map_err(|e| {
                kprintln!("usb: read error at block {}: {:?}", lba, e);
                FsError::Io
            }),
            Disk::Disc(o) => o.read_blocks(lba, buf),
            Disk::Card(c) => c.read_blocks(lba, buf),
            Disk::Internal(g, k) => g.as_mut().and_then(|g| g.get_mut(*k)).ok_or(FsError::Io)?.read_blocks(lba, buf),
        }
    }
    fn read_audio(&mut self, lba: u64, count: usize, buf: &mut [u8]) -> Result<(), FsError> {
        match self {
            Disk::Disc(o) => o.read_audio(lba, count, buf),
            Disk::Usb { .. } | Disk::Card(_) | Disk::Internal(..) => Err(FsError::Io),
        }
    }
}

/// Solon's own boot stick as a *writable* block device. This is the only way to write to
/// any USB drive, and it can only be obtained for the drive Solon booted from.
pub struct BootDisk<'a> {
    hc: &'a mut Hc,
    ms: &'a mut MassStorage,
}

impl BlockDev for BootDisk<'_> {
    fn block_size(&self) -> usize {
        self.ms.block_size as usize
    }
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), FsError> {
        self.ms.read(self.hc, lba, buf).map_err(|e| {
            kprintln!("usb: boot stick read error at block {} ({} bytes): {:?}", lba, buf.len(), e);
            FsError::Io
        })
    }
    fn write_blocks(&mut self, lba: u64, buf: &[u8]) -> Result<(), FsError> {
        if lba + (buf.len() / self.ms.block_size as usize) as u64 > self.ms.blocks {
            return Err(FsError::Io);
        }
        self.ms.write(self.hc, lba, buf).map_err(|e| {
            kprintln!("usb: write error at block {}: {:?}", lba, e);
            FsError::Io
        })
    }
    fn flush(&mut self) -> Result<(), FsError> {
        self.ms.flush(self.hc).map_err(|e| {
            kprintln!("usb: flush (synchronize cache) error: {:?}", e);
            FsError::Io
        })
    }
}

struct Iface {
    num: u8,
    alt: u8,
    class: u8,
    sub: u8,
    proto: u8,
    /// Interface name string index.
    istr: u8,
    /// (address, attributes, max packet, interval, max burst)
    eps: Vec<(u8, u8, u16, u8, u8)>,
}

fn parse_config(d: &[u8]) -> Vec<Iface> {
    let mut out: Vec<Iface> = Vec::new();
    let mut i = 0;
    let mut skip_alt = false;
    while i + 2 <= d.len() {
        let len = d[i] as usize;
        if len < 2 || i + len > d.len() {
            break;
        }
        let b = &d[i..i + len];
        match b[1] {
            4 if len >= 9 => {
                // Only alternate setting 0, except printers (IPP over USB often lives in an alternate).
                skip_alt = b[3] != 0 && b[5] != 7;
                if !skip_alt {
                    out.push(Iface { num: b[2], alt: b[3], class: b[5], sub: b[6], proto: b[7], istr: b[8], eps: Vec::new() });
                }
            }
            5 if len >= 7 && !skip_alt => {
                if let Some(f) = out.last_mut() {
                    f.eps.push((b[2], b[3], u16::from_le_bytes([b[4], b[5]]) & 0x7FF, b[6], 0));
                }
            }
            0x30 if len >= 6 && !skip_alt => {
                // SuperSpeed companion: max burst for the previous endpoint.
                if let Some(e) = out.last_mut().and_then(|f| f.eps.last_mut()) {
                    e.4 = b[2];
                }
            }
            _ => {}
        }
        i += len;
    }
    out
}

use crate::hid::usage_to_set1;

// Hub class requests
const HUB_PORT_STATUS: u8 = 0xA3;
const HUB_SET_PORT_FEATURE: u8 = 0x23;
const PORT_RESET: u16 = 4;
const PORT_POWER: u16 = 8;
const C_PORT_CONNECTION: u16 = 16;
const C_PORT_RESET: u16 = 20;

fn hub_port_status(hc: &mut Hc, slot: u8, port: u8) -> Option<(u16, u16)> {
    let buf = dma_buf(4);
    hc.control(slot, HUB_PORT_STATUS, 0, 0, port as u16, Some((&buf, 4))).ok()?;
    let b = buf.bytes();
    Some((u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]])))
}

fn hub_clear(hc: &mut Hc, slot: u8, port: u8, feature: u16) {
    let _ = hc.control(slot, HUB_SET_PORT_FEATURE, 1, feature, port as u16, None);
}

impl Usb {
    /// `expect_stick`: Solon started from a USB stick (not an internal disk), so wait for it.
    pub fn init(boot_disk: Option<[u8; 16]>, expect_stick: bool) -> Usb {
        let mut hcs = Vec::new();
        let mut ehcis = Vec::new();
        let mut usb1 = Vec::new();
        for d in pci::scan() {
            if d.class == 0x0C && d.subclass == 0x03 {
                match d.prog_if {
                    0x30 => match Xhci::init(&d) {
                        Some(hc) => hcs.push(Hc::X(hc)),
                        None => kprintln!("usb: xHCI {:04x}:{:04x} failed to start", d.vendor, d.device),
                    },
                    0x20 => ehcis.push(d),
                    0x00 | 0x10 => usb1.push(d),
                    _ => {}
                }
            }
        }
        // USB 2 controllers after the USB 3 ones (which may have taken some of their ports).
        for d in ehcis {
            match Ehci::init(&d) {
                Some(hc) => hcs.push(Hc::E(hc)),
                None => kprintln!("usb: EHCI {:04x}:{:04x} failed to start", d.vendor, d.device),
            }
        }
        // USB 1 last: as USB 2's companions they get the slow devices it hands over.
        for d in usb1 {
            let hc = if d.prog_if == 0x00 { Uhci::init(&d).map(Hc::U) } else { Ohci::init(&d).map(Hc::O) };
            match hc {
                Some(hc) => hcs.push(hc),
                None => kprintln!("usb: {} {:04x}:{:04x} failed to start", if d.prog_if == 0 { "UHCI" } else { "OHCI" }, d.vendor, d.device),
            }
        }
        if hcs.is_empty() {
            kprintln!("usb: no USB controller Solon can use");
        }
        let mut usb = Usb {
            hcs,
            devs: Vec::new(),
            hubs: Vec::new(),
            hids: Vec::new(),
            drives: Vec::new(),
            printers: Vec::new(),
            phones: Vec::new(),
            audio: Vec::new(),
            cameras: Vec::new(),
            bt: Vec::new(),
            failed: Vec::new(),
            bt_saved: None,
            bt_save: None,
            next_id: 1,
            next_hub_poll: 0,
            waiting: Vec::new(),
            next_slot_check: 0,
            optical: crate::optical::take(),
            cards: crate::sdhci::take(),
            boot_disk,
        };
        usb.poll();
        // A disc already in: read it now, not a second after the desktop appears.
        usb.poll_discs(true);
        usb.poll_cards(true);
        // Devices behind hubs need a few rounds of hub polling to appear.
        for _ in 0..3 {
            if usb.hubs.is_empty() {
                break;
            }
            usb.next_hub_poll = 0;
            usb.poll();
        }
        if expect_stick {
            usb.find_stick();
        }
        usb.log_ports();
        usb
    }

    /// Handle plug/unplug and input reports. Returns true if the set of drives changed.
    /// Devices `poll` must ask for what they have to say: keyboards, mice and the like, and
    /// Bluetooth adapters (nothing interrupts Solon for them).
    pub fn polled_input(&self) -> bool {
        !self.hids.is_empty() || !self.bt.is_empty()
    }

    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        for ci in 0..self.hcs.len() {
            self.hcs[ci].poll();
            for port in self.hcs[ci].take_port_changes() {
                let present = self.devs.iter().any(|d| d.ctrl == ci && d.place.parent.is_none() && d.place.root_port == port);
                let connected = self.hcs[ci].port_connected(port);
                let replugged = self.hcs[ci].take_connect_change(port);
                if present && (!connected || replugged) {
                    changed |= self.detach_where(ci, |p| p.root_port == port);
                }
                let present = self.devs.iter().any(|d| d.ctrl == ci && d.place.parent.is_none() && d.place.root_port == port);
                if connected && !present {
                    if let Some(speed) = self.hcs[ci].reset_port(port) {
                        let place = Place { root_port: port, route: 0, depth: 0, tt: None, parent: None };
                        changed |= self.attach(ci, place, speed);
                    }
                }
            }
        }
        let now = TICKS.load(Relaxed);
        if !self.hubs.is_empty() && now >= self.next_hub_poll {
            self.next_hub_poll = now + HZ / 4;
            changed |= self.poll_hubs();
        }
        self.poll_hid();
        self.poll_bt();
        changed |= self.poll_discs(false);
        changed |= self.poll_cards(false);
        if now >= self.next_slot_check {
            self.next_slot_check = now + 2 * HZ;
            changed |= self.poll_slots();
        }
        // Sound to USB devices: keep their packets coming.
        for k in 0..self.audio.len() {
            let ci = self.audio[k].ctrl;
            let (audio, hcs) = (&mut self.audio, &mut self.hcs);
            audio[k].pump(&mut hcs[ci]);
        }
        // Cameras: pictures while the Camera app is open.
        for k in 0..self.cameras.len() {
            let ci = self.cameras[k].ctrl;
            let (cams, hcs) = (&mut self.cameras, &mut self.hcs);
            cams[k].pump(&mut hcs[ci]);
        }
        changed
    }

    fn poll_hubs(&mut self) -> bool {
        let mut changed = false;
        let hubs: Vec<(usize, u8, u8, Speed, Place)> =
            self.hubs.iter().map(|h| (h.ctrl, h.slot, h.ports, h.speed, h.place)).collect();
        for (ci, hslot, ports, hspeed, hplace) in hubs {
            if !self.hubs.iter().any(|h| h.ctrl == ci && h.slot == hslot) {
                continue; // removed while we were going round
            }
            for port in 1..=ports {
                let Some((status, change)) = hub_port_status(&mut self.hcs[ci], hslot, port) else { continue };
                let connected = status & 1 != 0;
                let present = self.devs.iter().any(|d| d.ctrl == ci && d.place.parent == Some((hslot, port)));
                if change & 1 != 0 {
                    hub_clear(&mut self.hcs[ci], hslot, port, C_PORT_CONNECTION);
                }
                // A device that couldn't be set up gets tried again only after it's unplugged
                // (or plugged in afresh).
                if !connected || change & 1 != 0 {
                    self.failed.retain(|&(c, h, p, _)| !(c == ci && h == hslot && p == port));
                }
                if present && (!connected || change & 1 != 0) {
                    changed |= self.detach_where(ci, |p| p.parent == Some((hslot, port)));
                }
                let present = self.devs.iter().any(|d| d.ctrl == ci && d.place.parent == Some((hslot, port)));
                let tries = self.failed.iter().find(|&&(c, h, p, _)| c == ci && h == hslot && p == port).map_or(0, |f| f.3);
                if connected && !present && tries < 3 {
                    let Some(speed) = self.reset_hub_port(ci, hslot, port, hspeed) else { continue };
                    let tt = if hspeed == Speed::High && matches!(speed, Speed::Low | Speed::Full) {
                        Some((hslot, port, false))
                    } else {
                        hplace.tt
                    };
                    let place = Place {
                        root_port: hplace.root_port,
                        route: hplace.route | ((port.min(15) as u32) << (4 * hplace.depth as u32)),
                        depth: hplace.depth + 1,
                        tt,
                        parent: Some((hslot, port)),
                    };
                    changed |= self.attach(ci, place, speed);
                    if !self.devs.iter().any(|d| d.ctrl == ci && d.place.parent == Some((hslot, port))) {
                        match self.failed.iter_mut().find(|f| f.0 == ci && f.1 == hslot && f.2 == port) {
                            Some(f) => f.3 += 1,
                            None => self.failed.push((ci, hslot, port, 1)),
                        }
                        if tries + 1 == 3 {
                            kprintln!("usb: hub {} port {}: the device there couldn't be set up; left alone until it's plugged in again", hslot, port);
                        }
                    }
                }
            }
        }
        changed
    }

    fn reset_hub_port(&mut self, ci: usize, hslot: u8, port: u8, hub_speed: Speed) -> Option<Speed> {
        let hc = &mut self.hcs[ci];
        let _ = hc.control(hslot, HUB_SET_PORT_FEATURE, 3, PORT_RESET, port as u16, None);
        let mut status = 0;
        for _ in 0..50 {
            sleep_ms(10);
            let (s, c) = hub_port_status(hc, hslot, port)?;
            status = s;
            if c & (1 << 4) != 0 || (s & (1 << 4) == 0 && s & 2 != 0) {
                break;
            }
        }
        hub_clear(hc, hslot, port, C_PORT_RESET);
        sleep_ms(20); // reset recovery
        if status & 2 == 0 {
            kprintln!("usb: hub {} port {} did not enable", hslot, port);
            return None;
        }
        Some(if hub_speed == Speed::Super {
            Speed::Super
        } else if status & (1 << 9) != 0 {
            Speed::Low
        } else if status & (1 << 10) != 0 {
            Speed::High
        } else {
            Speed::Full
        })
    }

    fn attach(&mut self, ci: usize, place: Place, speed: Speed) -> bool {
        let slot = match self.hcs[ci].enable_slot() {
            Ok(s) => s,
            Err(e) => {
                kprintln!("usb: enable slot failed: {:?}", e);
                return false;
            }
        };
        match self.setup_device(ci, place, slot, speed) {
            Ok(drive_added) => drive_added,
            Err(e) => {
                kprintln!("usb: port {} route {:#x}: device setup failed: {:?}", place.root_port, place.route, e);
                self.devs.retain(|d| !(d.ctrl == ci && d.slot == slot));
                self.hubs.retain(|h| !(h.ctrl == ci && h.slot == slot));
                self.hids.retain(|h| !(h.ctrl == ci && h.slot == slot));
                self.hcs[ci].disable_slot(slot);
                false
            }
        }
    }

    fn setup_device(&mut self, ci: usize, place: Place, slot: u8, speed: Speed) -> Result<bool, UsbError> {
        let hc = &mut self.hcs[ci];
        hc.address_device(slot, place.root_port, place.route, speed, place.tt)?;
        let buf = dma_buf(512);
        // First 8 bytes tell us EP0's real max packet size.
        hc.control(slot, 0x80, 6, 0x0100, 0, Some((&buf, 8)))?;
        let b = buf.bytes();
        let mps = if speed == Speed::Super { 1u16 << b[7].min(9) } else { b[7] as u16 };
        if mps != speed.default_mps0() && mps >= 8 {
            hc.set_ep0_mps(slot, mps)?;
        }
        hc.control(slot, 0x80, 6, 0x0100, 0, Some((&buf, 18)))?;
        let dd: [u8; 18] = buf.bytes()[..18].try_into().unwrap();
        let (vid, pid) = (u16::from_le_bytes([dd[8], dd[9]]), u16::from_le_bytes([dd[10], dd[11]]));
        let product = string_descriptor(hc, slot, dd[15]);

        hc.control(slot, 0x80, 6, 0x0200, 0, Some((&buf, 9)))?;
        let total = (u16::from_le_bytes([buf.bytes()[2], buf.bytes()[3]]) as usize).clamp(9, 4096);
        let cfg_buf = dma_buf(total);
        hc.control(slot, 0x80, 6, 0x0200, 0, Some((&cfg_buf, total)))?;
        let cfg = &cfg_buf.bytes()[..total];
        let config_value = cfg[5];
        let ifaces = parse_config(cfg);
        kprintln!(
            "usb: port {} route {:#x} slot {}: {:04x}:{:04x} {:?} \"{}\" ({} interface(s))",
            place.root_port,
            place.route,
            slot,
            vid,
            pid,
            speed,
            product,
            ifaces.len()
        );
        self.devs.push(Dev { ctrl: ci, slot, place });

        hc.control(slot, 0x00, 9, config_value as u16, 0, None)?; // SET_CONFIGURATION

        // Hubs
        if dd[4] == 9 || ifaces.first().map(|f| f.class) == Some(9) {
            return self.setup_hub(ci, slot, speed, place).map(|_| false);
        }

        // Pick the interfaces we know how to drive.
        let mut eps = Vec::new();
        // USB sound devices (Audio Class 1 and 2), on USB 3 controllers.
        let audio = if self.hcs[ci].is_usb3() { crate::usbaudio::parse(cfg) } else { None };
        let audio_ifaces: Vec<u8> = audio.as_ref().map(|a| a.ifaces.clone()).unwrap_or_default();
        let audio_dev = audio.map(|info| {
            let id = self.next_id;
            self.next_id += 1;
            let name = if product.is_empty() { String::from("USB sound") } else { product.clone() };
            crate::usbaudio::Device::new(id, ci, slot, name, info, matches!(speed, Speed::Full | Speed::Low))
        });
        if let Some(d) = &audio_dev {
            eps.extend(d.endpoints());
        }
        // Cameras (USB Video Class), on USB 3 controllers, or high-speed ones on USB 2 (EHCI).
        let camera_ok = self.hcs[ci].is_usb3() || (self.hcs[ci].is_ehci() && speed == Speed::High);
        let camera = if camera_ok { crate::uvc::parse(cfg) } else { None }.map(|info| {
            let id = self.next_id;
            self.next_id += 1;
            let name = if product.is_empty() { String::from("USB camera") } else { product.clone() };
            crate::uvc::Device::new(id, ci, slot, name, info)
        });
        let camera_ifaces: Vec<u8> = camera.as_ref().map(|c| c.ifaces()).unwrap_or_default();
        if let Some(c) = &camera {
            eps.push(c.endpoint());
        }
        // Printers: prefer IPP over USB (protocol 4), then bidirectional (2), then plain (1).
        let printer_iface = [4u8, 2, 1].iter().find_map(|&p| {
            ifaces.iter().find(|f| f.class == 7 && f.sub == 1 && f.proto == p && f.eps.iter().any(|e| e.0 & 0x80 == 0 && e.1 & 3 == 2))
        });
        let mut printer_plan = None;
        if let Some(f) = printer_iface {
            let o = f.eps.iter().find(|e| e.0 & 0x80 == 0 && e.1 & 3 == 2).unwrap();
            let i = f.eps.iter().find(|e| e.0 & 0x80 != 0 && e.1 & 3 == 2);
            eps.push(EpConfig { dci: (o.0 & 0xF) * 2, kind: EpType::BulkOut, max_packet: o.2, interval: 0, max_burst: o.4 });
            if let Some(i) = i {
                eps.push(EpConfig { dci: (i.0 & 0xF) * 2 + 1, kind: EpType::BulkIn, max_packet: i.2, interval: 0, max_burst: i.4 });
            }
            printer_plan = Some((f.num, f.alt, f.proto, o.0, i.map(|e| e.0)));
        }
        let mut hid_plans = Vec::new();
        let mut msc_plan = None;
        // Bluetooth: the first interface of class E0/01/01 (the second, for sound, is left).
        let mut bt_plan = None;
        // Broadcom-based adapters (Dell's, Foxconn's, Lite-On's...) say "vendor-specific" (FF)
        // instead, as Linux's btusb knows.
        let broadcom = matches!(vid, 0x0A5C | 0x413C | 0x0489 | 0x04CA | 0x13D3 | 0x050D | 0x0930 | 0x0B05 | 0x145F | 0x19FF);
        if let Some(f) = ifaces.iter().find(|f| f.sub == 1 && f.proto == 1 && (f.class == 0xE0 || (f.class == 0xFF && broadcom))) {
            let ev = f.eps.iter().find(|e| e.0 & 0x80 != 0 && e.1 & 3 == 3).copied();
            let bi = f.eps.iter().find(|e| e.0 & 0x80 != 0 && e.1 & 3 == 2).copied();
            let bo = f.eps.iter().find(|e| e.0 & 0x80 == 0 && e.1 & 3 == 2).copied();
            if let (Some(ev), Some(bi), Some(bo)) = (ev, bi, bo) {
                eps.push(EpConfig { dci: (ev.0 & 0xF) * 2 + 1, kind: EpType::InterruptIn, max_packet: ev.2, interval: ev.3, max_burst: ev.4 });
                eps.push(EpConfig { dci: (bi.0 & 0xF) * 2 + 1, kind: EpType::BulkIn, max_packet: bi.2, interval: 0, max_burst: bi.4 });
                eps.push(EpConfig { dci: (bo.0 & 0xF) * 2, kind: EpType::BulkOut, max_packet: bo.2, interval: 0, max_burst: bo.4 });
                bt_plan = Some((f.num, (ev.0 & 0xF) * 2 + 1, ev.2 as usize, (bi.0 & 0xF) * 2 + 1, (bo.0 & 0xF) * 2));
            }
        }
        // Phones and cameras: PTP (still image class 6/1/1: iPhones, cameras, many Android
        // phones), or Android's MTP as a vendor interface named "MTP".
        let mut phone_plan = None;
        for f in &ifaces {
            let bulk_in = f.eps.iter().find(|e| e.0 & 0x80 != 0 && e.1 & 3 == 2);
            let bulk_out = f.eps.iter().find(|e| e.0 & 0x80 == 0 && e.1 & 3 == 2);
            let (Some(i), Some(o)) = (bulk_in, bulk_out) else { continue };
            let ptp = f.class == 6 && f.sub == 1 && f.proto == 1;
            let mtp = f.class == 0xFF && f.istr != 0 && string_descriptor(&mut self.hcs[ci], slot, f.istr).trim().eq_ignore_ascii_case("MTP");
            if (ptp || mtp) && phone_plan.is_none() {
                eps.push(EpConfig { dci: (i.0 & 0xF) * 2 + 1, kind: EpType::BulkIn, max_packet: i.2, interval: 0, max_burst: i.4 });
                eps.push(EpConfig { dci: (o.0 & 0xF) * 2, kind: EpType::BulkOut, max_packet: o.2, interval: 0, max_burst: o.4 });
                phone_plan = Some((f.num, i.0, o.0));
            }
        }
        for f in &ifaces {
            if phone_plan.is_some_and(|(n, _, _)| n == f.num) || audio_ifaces.contains(&f.num) || camera_ifaces.contains(&f.num) {
                continue;
            }
            let int_in = f.eps.iter().find(|e| e.0 & 0x80 != 0 && e.1 & 3 == 3).copied();
            if f.class == 3 && f.sub == 1 && (f.proto == 1 || f.proto == 2) {
                if let Some((addr, _, mps, interval, burst)) = int_in {
                    let dci = (addr & 0xF) * 2 + 1;
                    eps.push(EpConfig { dci, kind: EpType::InterruptIn, max_packet: mps, interval, max_burst: burst });
                    let kind = if f.proto == 1 { HidKind::Keyboard } else { HidKind::Mouse };
                    hid_plans.push((f.num, dci, mps, kind));
                }
            } else if f.class == 3 && int_in.is_some() {
                // Other HID: its report descriptor says what it is.
                let (addr, _, mps, interval, burst) = int_in.unwrap();
                let rd = dma_buf(1024);
                let n = self.hcs[ci].control(slot, 0x81, 6, 0x2200, f.num as u16, Some((&rd, 1024))).unwrap_or(0);
                let desc = crate::hid::parse(&rd.bytes()[..n.min(1024)]);
                if crate::hid::useful(&desc) {
                    let dci = (addr & 0xF) * 2 + 1;
                    eps.push(EpConfig { dci, kind: EpType::InterruptIn, max_packet: mps, interval, max_burst: burst });
                    hid_plans.push((f.num, dci, mps, HidKind::Report(Box::new(crate::hid::Device::new(desc)))));
                } else {
                    kprintln!("usb:   interface {} HID {:02x}/{:02x}: nothing Solon uses ({} fields)", f.num, f.sub, f.proto, desc.fields.len());
                }
            } else if f.class == 0xFF && f.sub == 0x5D && f.proto == 0x01 && int_in.is_some() {
                // Xbox 360 controllers (and the many made like them).
                let (addr, _, mps, interval, burst) = int_in.unwrap();
                let dci = (addr & 0xF) * 2 + 1;
                eps.push(EpConfig { dci, kind: EpType::InterruptIn, max_packet: mps, interval, max_burst: burst });
                hid_plans.push((f.num, dci, mps, HidKind::XInput(Box::default())));
            } else if f.class == 7 || f.class == 0xE0 || bt_plan.is_some_and(|b| b.0 == f.num) || (broadcom && f.class == 0xFF) {
                // printer, Bluetooth: handled above (a Broadcom adapter's other interfaces aren't used)
            } else if f.class == 8 && matches!(f.sub, 2 | 5 | 6) && f.proto == 0x50 && msc_plan.is_none() {
                // (Subclass 6: SCSI; 2 and 5: ATAPI, as many USB CD/DVD drives speak.)
                let ein = f.eps.iter().find(|e| e.0 & 0x80 != 0 && e.1 & 3 == 2);
                let eout = f.eps.iter().find(|e| e.0 & 0x80 == 0 && e.1 & 3 == 2);
                if let (Some(i), Some(o)) = (ein, eout) {
                    eps.push(EpConfig { dci: (i.0 & 0xF) * 2 + 1, kind: EpType::BulkIn, max_packet: i.2, interval: 0, max_burst: i.4 });
                    eps.push(EpConfig { dci: (o.0 & 0xF) * 2, kind: EpType::BulkOut, max_packet: o.2, interval: 0, max_burst: o.4 });
                    msc_plan = Some((f.num, i.0, o.0, f.sub));
                }
            } else {
                kprintln!("usb:   interface {} class {:02x}/{:02x}/{:02x}: no driver", f.num, f.class, f.sub, f.proto);
            }
        }
        if eps.is_empty() {
            return Ok(false);
        }
        let hc = &mut self.hcs[ci];
        hc.configure_endpoints(slot, &eps, None)?;

        if let Some(d) = audio_dev {
            if d.plays() {
                crate::usbaudio::DEVICES.lock().push((d.id, d.name.clone(), d.info_kind()));
            }
            if d.records() {
                crate::usbaudio::INPUTS.lock().push((d.id, d.name.clone()));
            }
            kprintln!("usb:   sound device \"{}\" ready", d.name);
            self.audio.push(d);
        }
        if let Some(c) = camera {
            crate::uvc::CAMERA.lock().cameras.push((c.id, c.name.clone()));
            kprintln!("usb:   camera \"{}\" ready", c.name);
            self.cameras.push(c);
        }

        if let Some((iface, ev_dci, ev_mps, in_dci, out_dci)) = bt_plan {
            let mut a = BtAdapter {
                ctrl: ci,
                slot,
                iface,
                ev_dci,
                ev_mps: ev_mps.clamp(8, 64),
                in_dci,
                out_dci,
                ev_buf: dma_buf(64),
                in_buf: dma_buf(1024),
                out_buf: dma_buf(1024),
                cmd_buf: dma_buf(260),
                event: Vec::new(),
                stack: crate::bt::Stack::new(self.bt_saved.as_deref()),
                fw: crate::btfw::wanted(vid, pid).then(|| crate::btfw::Loader::new(vid)),
                want_file: None,
                audio_on: false,
                audio_t0: 0,
                audio_sent: 0,
                to44: crate::bta2dp::To44::default(),
                audio_heard: alloc::collections::VecDeque::new(),
            };
            a.stack.seed(crate::cpu::timestamp());
            hc.queue(slot, a.ev_dci, a.ev_buf.phys(), a.ev_mps)?;
            hc.queue(slot, a.in_dci, a.in_buf.phys(), 1024)?;
            kprintln!("usb:   Bluetooth adapter \"{}\" {:04x}:{:04x}{}", product, vid, pid, if a.fw.is_some() { " (its firmware is looked at first)" } else { "" });
            let mut adapters = core::mem::take(&mut self.bt);
            match a.fw.as_mut() {
                Some(l) => {
                    let fa = l.start();
                    Self::fw_do(hc, &mut a, fa, &mut self.bt_save);
                }
                None => {
                    let acts = a.stack.start();
                    Self::bt_do(hc, &mut a, acts, &mut self.bt_save);
                }
            }
            adapters.push(a);
            self.bt = adapters;
        }

        for (iface, dci, mps, kind) in hid_plans {
            let len = match &kind {
                HidKind::Keyboard | HidKind::Mouse => {
                    let _ = hc.control(slot, 0x21, 0x0B, 0, iface as u16, None); // SET_PROTOCOL(boot)
                    (mps as usize).clamp(3, 8)
                }
                HidKind::Report(d) => d.report_len().clamp(1, mps.clamp(1, 64) as usize),
                HidKind::XInput(_) => (mps as usize).clamp(1, 64),
            };
            if !matches!(kind, HidKind::XInput(_)) {
                let _ = hc.control(slot, 0x21, 0x0A, 0, iface as u16, None); // SET_IDLE(0)
            }
            let hid = Hid { ctrl: ci, slot, dci, len, kind, buf: dma_buf(64), prev: [0; 8], seen: false };
            hc.queue(slot, dci, hid.buf.phys(), len)?;
            kprintln!("usb:   {} ready", hid.kind.name());
            self.hids.push(hid);
        }

        if let Some((iface, alt, proto, eout, ein)) = printer_plan {
            if alt != 0 {
                let _ = hc.control(slot, 0x01, 0x0B, alt as u16, iface as u16, None); // SET_INTERFACE
            }
            let id = self.next_id;
            self.next_id += 1;
            let mut p = UsbPrinter::new(hc, id, ci, slot, iface, alt, proto, eout, ein, &product);
            p.probe_scanner(hc);
            kprintln!(
                "usb:   printer \"{}\": {}, languages {:?}{}",
                p.name,
                if p.ipp { "IPP over USB" } else { "raw" },
                p.langs,
                if p.usable() { "" } else { " (no language Solon speaks yet)" }
            );
            self.printers.push(p);
            return Ok(true);
        }

        if let Some((iface, ein, eout)) = phone_plan {
            let _ = iface;
            let id = self.next_id;
            self.next_id += 1;
            let mut p = Phone::usb(id, ci, slot, ein, eout, &product, vid);
            p.start(&mut self.hcs);
            kprintln!("usb:   phone \"{}\": {} storage area(s){}", p.name, p.storages.len(), p.problem.map(|m| alloc::format!(" ({})", m)).unwrap_or_default());
            self.phones.push(p);
            return Ok(true);
        }

        if let Some((iface, ein, eout, sub)) = msc_plan {
            let mut first = MassStorage::new(slot, iface, ein, eout);
            first.pad12 = sub != 6;
            // A card reader's slots are logical units of one device.
            let units = first.units(hc);
            if units > 1 {
                kprintln!("usb:   {} slots (logical units)", units);
            }
            let mut used = false;
            for lun in 0..units {
                let mut ms = first.unit(lun);
                let hc = &mut self.hcs[ci];
                // One unit (a stick, or a one-slot reader): waited for as before. Several (a
                // card reader): each asked once; an empty slot is asked again later.
                let started = if units == 1 {
                    ms.start(hc)
                } else {
                    ms.inquire(hc).and_then(|_| if ms.device_type == 5 || ms.ready(hc) || ms.ready(hc) { Ok(()) } else { Err(crate::msc::IoError::NotReady) }).and_then(|_| if ms.device_type == 5 { Ok(()) } else { ms.capacity(hc) })
                };
                let name = drive_name(&product, &ms, units);
                match started {
                    Ok(()) => {}
                    Err(crate::msc::IoError::NotReady) if ms.removable || units > 1 => {
                        kprintln!("usb:   \"{}\" has nothing in yet (watched for a card)", name);
                        ms.watch = true;
                        self.waiting.push(Waiting { ctrl: ci, slot, ms, name });
                        used = true;
                        continue;
                    }
                    Err(e) => {
                        kprintln!("usb:   storage did not start: {:?}", e);
                        continue;
                    }
                }
                // A CD/DVD drive: looked at for a disc like the ones inside the PC (taking the
                // place of one that was unplugged).
                if ms.device_type == 5 {
                    let o = crate::optical::Optical::usb(ci, ms);
                    kprintln!("usb:   CD/DVD drive \"{}\"", o.name);
                    match self.optical.iter().position(|o| o.is_gone()) {
                        Some(k) => self.optical[k] = o,
                        None => self.optical.push(o),
                    }
                    used = true;
                    continue;
                }
                // A card reader's slot is watched for its card coming out (a USB stick isn't:
                // most call themselves removable too).
                ms.watch = ms.removable && (units > 1 || card_reader(&product, &ms));
                self.add_usb_drive(ci, slot, ms, name);
                used = true;
            }
            return Ok(used);
        }
        Ok(false)
    }

    /// A USB drive (or a card reader slot with a card in) that's ready: its volumes found
    /// and the drive listed.
    fn add_usb_drive(&mut self, ci: usize, slot: u8, mut ms: MassStorage, name: String) {
        let boot_id = self.boot_disk;
        let hc = &mut self.hcs[ci];
        let (volumes, is_boot) = {
            let blocks = ms.blocks;
            let mut disk = Disk::Usb { hc, ms: &mut ms };
            let mut lba1 = alloc::vec![0u8; disk.block_size()];
            let is_boot = boot_id.is_some()
                && disk.read_blocks(1, &mut lba1).is_ok()
                && &lba1[0..8] == b"EFI PART"
                && Some(&lba1[56..72]) == boot_id.as_ref().map(|g| &g[..]);
            (fs::probe(&mut disk, blocks), is_boot)
        };
        if is_boot {
            kprintln!("usb:   this is the stick Solon booted from");
        }
        kprintln!(
            "usb:   storage \"{}\": {} MiB, {}-byte blocks, {} volume(s)",
            name,
            ms.size_bytes() >> 20,
            ms.block_size,
            volumes.len()
        );
        for v in &volumes {
            kprintln!("usb:     {} \"{}\" {} MiB", v.kind.name(), v.label, v.size >> 20);
        }
        let id = self.next_id;
        self.next_id += 1;
        let (block_size, blocks) = (ms.block_size as usize, ms.blocks);
        self.drives.push(Drive { id, is_boot, name, media: Media::Usb { ctrl: ci, slot, ms }, block_size, blocks, volumes, checking: false, written_at: 0 });
    }

    /// Card reader slots: a card that went into an empty one becomes a drive; a card that
    /// was taken out (its slot no longer ready) puts the slot back to waiting.
    fn poll_slots(&mut self) -> bool {
        let mut changed = false;
        // Taken out: removable USB media that's no longer ready (not Solon's own stick).
        let mut k = 0;
        while k < self.drives.len() {
            let d = &mut self.drives[k];
            let Media::Usb { ctrl, ms, .. } = &mut d.media else {
                k += 1;
                continue;
            };
            if d.is_boot || !ms.watch {
                k += 1;
                continue;
            }
            let hc = &mut self.hcs[*ctrl];
            if !hc.has_slot(ms.slot) || ms.ready(hc) || ms.ready(hc) {
                k += 1;
                continue;
            }
            let d = self.drives.remove(k);
            kprintln!("usb: the card in \"{}\" was taken out", d.name);
            if let Media::Usb { ctrl, slot, ms } = d.media {
                self.waiting.push(Waiting { ctrl, slot, ms, name: d.name });
            }
            changed = true;
        }
        // Put in.
        let mut k = 0;
        while k < self.waiting.len() {
            let w = &mut self.waiting[k];
            let hc = &mut self.hcs[w.ctrl];
            if !hc.has_slot(w.slot) {
                self.waiting.remove(k);
                continue;
            }
            if !(w.ms.ready(hc) && w.ms.capacity(hc).is_ok()) {
                k += 1;
                continue;
            }
            let w = self.waiting.remove(k);
            kprintln!("usb: a card went into \"{}\"", w.name);
            self.add_usb_drive(w.ctrl, w.slot, w.ms, w.name);
            changed = true;
        }
        changed
    }

    fn setup_hub(&mut self, ci: usize, slot: u8, speed: Speed, place: Place) -> Result<(), UsbError> {
        if place.depth >= 5 {
            kprintln!("usb:   hub nested too deep; ignored");
            return Ok(());
        }
        let hc = &mut self.hcs[ci];
        let buf = dma_buf(64);
        let desc_type = if speed == Speed::Super { 0x2A00 } else { 0x2900 };
        hc.control(slot, 0xA0, 6, desc_type, 0, Some((&buf, 12)))?;
        let ports = buf.bytes()[2].min(15);
        let power_ms = buf.bytes()[5] as u64 * 2;
        hc.configure_endpoints(slot, &[], Some(ports))?;
        if speed == Speed::Super {
            let _ = hc.control(slot, 0x20, 12, place.depth as u16, 0, None); // SET_HUB_DEPTH
        }
        for p in 1..=ports {
            let _ = hc.control(slot, HUB_SET_PORT_FEATURE, 3, PORT_POWER, p as u16, None);
        }
        sleep_ms(power_ms.clamp(20, 500));
        kprintln!("usb:   hub with {} ports ready", ports);
        self.hubs.push(Hub { ctrl: ci, slot, ports, speed, place });
        self.next_hub_poll = 0;
        Ok(())
    }

    /// Remove every device whose place matches, plus everything plugged into those devices.
    fn detach_where(&mut self, ci: usize, matches: impl Fn(&Place) -> bool) -> bool {
        let mut gone: Vec<u8> = self.devs.iter().filter(|d| d.ctrl == ci && matches(&d.place)).map(|d| d.slot).collect();
        // Children of removed hubs.
        let mut i = 0;
        while i < gone.len() {
            let hub = gone[i];
            for d in &self.devs {
                if d.ctrl == ci && matches!(d.place.parent, Some((h, _)) if h == hub) && !gone.contains(&d.slot) {
                    gone.push(d.slot);
                }
            }
            i += 1;
        }
        let before = self.drives.len();
        for &slot in gone.iter().rev() {
            kprintln!("usb: slot {} disconnected", slot);
            self.hcs[ci].disable_slot(slot);
        }
        self.devs.retain(|d| !(d.ctrl == ci && gone.contains(&d.slot)));
        self.hubs.retain(|h| !(h.ctrl == ci && gone.contains(&h.slot)));
        self.hids.retain(|h| !(h.ctrl == ci && gone.contains(&h.slot)));
        self.bt.retain(|b| !(b.ctrl == ci && gone.contains(&b.slot)));
        let printers_before = self.printers.len();
        self.printers.retain(|p| !(p.ctrl == ci && gone.contains(&p.slot)));
        let printer_gone = self.printers.len() != printers_before;
        let phones_before = self.phones.len();
        self.phones.retain(|p| !p.ctrl_slot().is_some_and(|(c, s)| c == ci && gone.contains(&s)));
        let phone_gone = self.phones.len() != phones_before;
        self.drives.retain(|d| !d.on_usb(ci, &gone));
        self.waiting.retain(|w| !(w.ctrl == ci && gone.contains(&w.slot)));
        for k in 0..self.optical.len() {
            if self.optical[k].on_usb(ci, &gone) {
                kprintln!("optical: {} was unplugged", self.optical[k].name);
                self.optical[k].unplugged();
                self.drives.retain(|d| !matches!(d.media, Media::Disc(j) if j == k));
            }
        }
        let audio_before = self.audio.len();
        self.audio.retain(|a| !(a.ctrl == ci && gone.contains(&a.slot)));
        let ids: Vec<u32> = self.audio.iter().map(|a| a.id).collect();
        crate::usbaudio::DEVICES.lock().retain(|d| ids.contains(&d.0) || d.0 == crate::usbaudio::BLUETOOTH);
        crate::usbaudio::INPUTS.lock().retain(|d| ids.contains(&d.0));
        let audio_gone = self.audio.len() != audio_before;
        self.cameras.retain(|c| !(c.ctrl == ci && gone.contains(&c.slot)));
        let cams: Vec<u32> = self.cameras.iter().map(|c| c.id).collect();
        crate::uvc::CAMERA.lock().cameras.retain(|c| cams.contains(&c.0));
        self.drives.len() != before || printer_gone || phone_gone || audio_gone
    }

    fn poll_hid(&mut self) {
        for h in &mut self.hids {
            let hc = &mut self.hcs[h.ctrl];
            let Some(c) = hc.take_completion(h.slot, h.dci) else { continue };
            if c.code == CC_SUCCESS || c.code == CC_SHORT {
                if !h.seen {
                    h.seen = true;
                    kprintln!("usb: {} on {} controller {} working", h.kind.name(), hc.kind(), hc.name());
                }
                let got = h.len.saturating_sub(c.residual as usize).min(64);
                let n = got.min(8);
                let mut r = [0u8; 8];
                r[..n].copy_from_slice(&h.buf.bytes()[..n]);
                let outs = match &mut h.kind {
                    HidKind::Keyboard => {
                        keyboard_report(&h.prev, &r);
                        Vec::new()
                    }
                    HidKind::Mouse if n >= 3 => {
                        let wheel = if n >= 4 { -(r[3] as i8) } else { 0 };
                        ps2::inject_mouse(r[1] as i8 as i32, r[2] as i8 as i32, r[0] & 7, wheel);
                        Vec::new()
                    }
                    HidKind::Mouse => Vec::new(),
                    HidKind::Report(d) => d.report(&h.buf.bytes()[..got]),
                    HidKind::XInput(x) => x.report(&h.buf.bytes()[..got]),
                };
                for o in outs {
                    match o {
                        crate::hid::Out::Key(sc) => ps2::inject(ps2::Event::Key(sc)),
                        crate::hid::Out::Move { dx, dy, buttons, wheel } => ps2::inject_mouse(dx, dy, buttons, wheel),
                        crate::hid::Out::Pad { dx, dy, buttons, wheel } => ps2::inject_pad(dx, dy, buttons, wheel),
                        crate::hid::Out::Point { x, y, buttons } => ps2::inject_point(x, y, buttons),
                        crate::hid::Out::Touch { n, pts } => ps2::inject_touch(n, pts),
                        crate::hid::Out::Media(m) => ps2::inject(ps2::Event::Media(m)),
                    }
                }
                h.prev = r;
            } else {
                let _ = hc.recover_endpoint(h.slot, h.dci);
            }
            let _ = hc.queue(h.slot, h.dci, h.buf.phys(), h.len);
        }
    }

    // ---- file access for the apps -------------------------------------------------

    pub fn list(&mut self, drive: u32, vol: usize, dir: &DirEntry) -> Result<Vec<DirEntry>, FsError> {
        crate::guard::alive();
        if let Some(p) = self.phones.iter_mut().find(|p| p.id == drive) {
            return p.list(&mut self.hcs, vol, dir);
        }
        let Usb { hcs, drives, optical, cards, .. } = self;
        let d = drives.iter_mut().find(|d| d.id == drive).ok_or(FsError::Io)?;
        let v = d.volumes.get_mut(vol).ok_or(FsError::Io)?;
        let mut disk = Disk::of(hcs, optical, cards, &mut d.media);
        v.list(&mut disk, dir)
    }

    pub fn read_file(&mut self, drive: u32, vol: usize, file: &DirEntry) -> Result<Vec<u8>, FsError> {
        crate::guard::alive();
        let data = if let Some(p) = self.phones.iter_mut().find(|p| p.id == drive) {
            p.read_file(&mut self.hcs, file)?
        } else {
            let Usb { hcs, drives, optical, cards, .. } = self;
            let d = drives.iter_mut().find(|d| d.id == drive).ok_or(FsError::Io)?;
            let v = d.volumes.get_mut(vol).ok_or(FsError::Io)?;
            let mut disk = Disk::of(hcs, optical, cards, &mut d.media);
            v.read_file(&mut disk, file)?
        };
        // Checksum in the log lets tests verify every byte came through intact.
        let mut h: u32 = 0x811C_9DC5;
        for &b in &data {
            h = (h ^ b as u32).wrapping_mul(0x0100_0193);
        }
        kprintln!("usb: read \"{}\" {} bytes fnv {:08x}", file.name, data.len(), h);
        Ok(data)
    }

    /// The newest document on a phone (see Phone::latest_document).
    pub fn phone_latest_document(&mut self, id: u32, wanted: &dyn Fn(&str) -> bool) -> Option<(usize, crate::fs::DirEntry)> {
        let Usb { hcs, phones, .. } = self;
        phones.iter_mut().find(|p| p.id == id)?.latest_document(hcs, wanted)
    }

    /// Send a raw print job (PCL) to a printer.
    pub fn printer_send(&mut self, id: u32, data: &[u8]) -> Result<(), &'static str> {
        let Usb { hcs, printers, .. } = self;
        let p = printers.iter_mut().find(|p| p.id == id).ok_or("The printer was disconnected")?;
        p.send(&mut hcs[p.ctrl], data).map_err(|_| "Couldn't send the job to the printer")
    }

    /// Run `f` on a printer-scanner's connection (for scanning).
    pub fn with_scanner<R>(&mut self, id: u32, f: impl FnOnce(&mut dyn crate::scan::Http) -> R) -> Option<R> {
        let Usb { hcs, printers, .. } = self;
        let p = printers.iter_mut().find(|p| p.id == id && p.scanner.is_some())?;
        let ctrl = p.ctrl;
        let mut link = crate::usbprint::ScannerLink { hc: &mut hcs[ctrl], printer: p };
        Some(f(&mut link))
    }

    /// One IPP request/response with a printer (IPP over USB).
    pub fn printer_ipp(&mut self, id: u32, request: &[u8]) -> Result<Vec<u8>, &'static str> {
        let Usb { hcs, printers, .. } = self;
        let p = printers.iter_mut().find(|p| p.id == id).ok_or("The printer was disconnected")?;
        p.ipp_request(&mut hcs[p.ctrl], request)
    }

    /// Add a file (`data` = Some) or folder to another USB drive ("Copy to USB"). Only ever
    /// adds: nothing existing is changed or deleted. Solon's own boot stick is refused.
    pub fn usb_create(&mut self, drive: u32, vol: usize, dir: &DirEntry, name: &str, data: Option<&[u8]>) -> Result<DirEntry, FsError> {
        let Usb { hcs, drives, cards, .. } = self;
        let d = drives.iter_mut().find(|d| d.id == drive).ok_or(FsError::Io)?;
        if d.is_boot || d.checking {
            return Err(FsError::ReadOnly);
        }
        d.written_at = TICKS.load(Relaxed);
        let v = d.volumes.get_mut(vol).ok_or(FsError::Io)?;
        let mut dev = writable(hcs, cards, &mut d.media)?;
        if !v.writes_ready {
            v.enable_writes(&mut dev)?;
        }
        let r = match data {
            Some(bytes) => v.create_file(&mut dev, dir, name, bytes),
            None => v.mkdir(&mut dev, dir, name),
        };
        kprintln!("usb: wrote \"{}\" to drive {}: {}", name, drive, if r.is_ok() { "ok" } else { "failed" });
        r
    }

    /// Run `f` on a writable volume of another USB drive (never the boot stick).
    fn with_writable<R>(&mut self, drive: u32, vol: usize, f: impl FnOnce(&mut Volume, &mut dyn BlockDev) -> Result<R, FsError>) -> Result<R, FsError> {
        let Usb { hcs, drives, cards, .. } = self;
        let d = drives.iter_mut().find(|d| d.id == drive).ok_or(FsError::Io)?;
        if d.is_boot || d.checking {
            return Err(FsError::ReadOnly);
        }
        d.written_at = TICKS.load(Relaxed);
        let v = d.volumes.get_mut(vol).ok_or(FsError::Io)?;
        let mut dev = writable(hcs, cards, &mut d.media)?;
        if !v.writes_ready {
            v.enable_writes(&mut dev)?;
        }
        f(v, &mut dev)
    }

    /// Start adding a big file to another USB drive in pieces (exFAT drives only). Like
    /// `usb_create` it only adds: the name must be new.
    pub fn usb_begin_file(&mut self, drive: u32, vol: usize, dir: &DirEntry, name: &str, len: u64) -> Result<fs::Pending, FsError> {
        self.with_writable(drive, vol, |v, dev| v.begin_file(dev, dir, name, len))
    }
    pub fn usb_write_part(&mut self, drive: u32, vol: usize, p: &fs::Pending, offset: u64, data: &[u8]) -> Result<(), FsError> {
        self.with_writable(drive, vol, |v, dev| v.write_part(dev, p, offset, data))
    }
    pub fn usb_finish_file(&mut self, drive: u32, vol: usize, p: fs::Pending) -> Result<DirEntry, FsError> {
        let r = self.with_writable(drive, vol, |v, dev| v.finish_file(dev, p));
        kprintln!("usb: wrote big file to drive {}: {}", drive, if r.is_ok() { "ok" } else { "failed" });
        r
    }
    pub fn usb_abort_file(&mut self, drive: u32, vol: usize, p: fs::Pending) -> Result<(), FsError> {
        self.with_writable(drive, vol, |v, dev| v.abort_file(dev, p))
    }

    /// Part of a file on a USB drive (exFAT reads just that part).
    pub fn drive_read_part(&mut self, drive: u32, vol: usize, file: &DirEntry, offset: u64, len: usize) -> Result<Vec<u8>, FsError> {
        let Usb { hcs, drives, optical, cards, .. } = self;
        let d = drives.iter_mut().find(|d| d.id == drive).ok_or(FsError::Io)?;
        let v = d.volumes.get_mut(vol).ok_or(FsError::Io)?;
        let mut disk = Disk::of(hcs, optical, cards, &mut d.media);
        v.read_part(&mut disk, file, offset, len)
    }

    /// The kind of file system on a USB drive volume.
    pub fn volume_kind(&self, drive: u32, vol: usize) -> Option<fs::FsKind> {
        self.drives.iter().find(|d| d.id == drive)?.volumes.get(vol).map(|v| v.kind)
    }

    /// Whether Copy to USB and Backup may add files to this volume: a USB drive or memory
    /// card other than Solon's own stick, with a file system Solon writes (FAT, exFAT, or a
    /// Linux drive put away properly). Never discs or internal disks' partitions.
    pub fn can_write(&self, drive: u32, vol: usize) -> bool {
        let Some(d) = self.drives.iter().find(|d| d.id == drive) else { return false };
        !d.is_boot && !d.checking && !d.is_disc() && !d.is_internal() && !self.is_phone(drive) && d.volumes.get(vol).is_some_and(|v| v.read_only_reason().is_none())
    }

    /// Erase a USB drive and format it as one exFAT volume. Never the boot stick.
    pub fn format_drive(&mut self, drive: u32, label: &str) -> Result<(), FsError> {
        self.format_drive_within(drive, label, None)
    }

    /// The same, using only the first `bytes` of the drive: a fake that says it's bigger than
    /// it is, set up at its real size, can be trusted with files again.
    pub fn format_drive_within(&mut self, drive: u32, label: &str, bytes: Option<u64>) -> Result<(), FsError> {
        let Usb { hcs, drives, cards, .. } = self;
        let d = drives.iter_mut().find(|d| d.id == drive).ok_or(FsError::Io)?;
        if d.is_boot || d.checking {
            return Err(FsError::ReadOnly);
        }
        let blocks = d.blocks;
        let used = bytes.map_or(blocks, |b| (b / d.block_size as u64).min(blocks));
        {
            let mut dev = writable(hcs, cards, &mut d.media)?;
            if used < blocks && blocks > 34 {
                // Old tables at the end the drive says it has (wherever that really is).
                let _ = dev.write_blocks(blocks - 33, &alloc::vec![0u8; 33 * d.block_size]);
            }
            let (start, len) = fs::part::write_single_mbr(&mut dev, used, 0x07)?;
            let serial = crate::rtc::fat_timestamp() ^ blocks as u32;
            fs::exfat::format(&mut dev, start, len, label, serial)?;
            d.volumes = fs::probe(&mut dev, blocks);
        }
        kprintln!("usb: drive {} erased and formatted ({} of {} blocks), {} volume(s)", drive, used, blocks, d.volumes.len());
        Ok(())
    }

    /// Where a drive's real size can be checked (Disks, "Check real size"): the first block
    /// of its FAT or exFAT volume (0 if it has none), and how many blocks it says it has. Or
    /// why it can't be checked now. Only USB drives and cards, never Solon's own stick.
    pub fn check_span(&self, drive: u32) -> Result<(u64, u64), &'static str> {
        let d = self.drives.iter().find(|d| d.id == drive).ok_or("That drive isn't plugged in any more.")?;
        if d.is_boot || d.is_disc() || d.is_internal() || self.is_phone(drive) {
            return Err("Only USB drives and memory cards can be checked.");
        }
        if d.written_at != 0 && TICKS.load(Relaxed) < d.written_at + 5 * HZ {
            return Err("Files are being copied to this drive. Check it when that's done.");
        }
        let vol = d.volumes.iter().find(|v| matches!(v.kind, fs::FsKind::Fat12 | fs::FsKind::Fat16 | fs::FsKind::Fat32 | fs::FsKind::ExFat));
        Ok((vol.map_or(0, |v| v.start()), d.blocks))
    }

    /// While a drive's real size is being checked, nothing else may write to it (the check
    /// puts back what it found in the drive's empty space).
    pub fn set_checking(&mut self, drive: u32, on: bool) {
        if let Some(d) = self.drives.iter_mut().find(|d| d.id == drive) {
            d.checking = on;
        }
    }

    /// Run `f` with a drive as a block device that can be written, for checking its real
    /// size. None if it's gone, or isn't a USB drive or card (or is Solon's own stick).
    pub fn with_drive_rw<R>(&mut self, drive: u32, f: impl FnOnce(&mut dyn BlockDev) -> R) -> Option<R> {
        let Usb { hcs, drives, cards, .. } = self;
        let d = drives.iter_mut().find(|d| d.id == drive)?;
        if d.is_boot {
            return None;
        }
        let mut dev = writable(hcs, cards, &mut d.media).ok()?;
        Some(f(&mut dev))
    }

    /// Free space on a USB drive volume.
    pub fn volume_free(&mut self, drive: u32, vol: usize) -> Option<u64> {
        let Usb { hcs, drives, optical, cards, .. } = self;
        let d = drives.iter_mut().find(|d| d.id == drive)?;
        let v = d.volumes.get_mut(vol)?;
        let mut disk = Disk::of(hcs, optical, cards, &mut d.media);
        v.count_free(&mut disk).ok()
    }

    /// The id of Solon's boot stick, if it's plugged in.
    pub fn boot_drive(&self) -> Option<u32> {
        self.drives.iter().find(|d| d.is_boot).map(|d| d.id)
    }

    /// Writable access to Solon's boot stick (and only that drive).
    pub fn boot_disk(&mut self, drive: u32) -> Option<(BootDisk<'_>, u64)> {
        let Usb { hcs, drives, .. } = self;
        let d = drives.iter_mut().find(|d| d.id == drive && d.is_boot)?;
        let blocks = d.blocks;
        let Media::Usb { ctrl, ms, .. } = &mut d.media else { return None };
        Some((BootDisk { hc: &mut hcs[*ctrl], ms }, blocks))
    }

    /// The paired Bluetooth devices from Solon storage (Bluetooth.txt).
    pub fn bt_load(&mut self, saved: &str) {
        self.bt_saved = Some(String::from(saved));
        for a in &mut self.bt {
            a.stack.load(saved);
        }
    }

    /// Bluetooth: events and data from each adapter, and what Settings asks for.
    fn poll_bt(&mut self) {
        let requests = if self.bt.is_empty() { Vec::new() } else { core::mem::take(&mut *crate::bt::REQUESTS.lock()) };
        let Usb { hcs, bt, bt_save, .. } = self;
        for a in bt.iter_mut() {
            let hc = &mut hcs[a.ctrl];
            let mut acts = Vec::new();
            for r in &requests {
                acts.extend(match *r {
                    crate::bt::Request::Search => a.stack.search(),
                    crate::bt::Request::Pair(addr) => a.stack.pair(addr),
                    crate::bt::Request::Forget(addr) => a.stack.forget(addr),
                });
            }
            // Events, a packet at a time, put back together by their length (to the firmware
            // loader while it's at work).
            let mut fw_acts = Vec::new();
            while let Some(c) = hc.take_completion(a.slot, a.ev_dci) {
                if c.code == CC_SUCCESS || c.code == CC_SHORT {
                    let got = a.ev_mps.saturating_sub(c.residual as usize);
                    a.event.extend_from_slice(&a.ev_buf.bytes()[..got]);
                    while a.event.len() >= 2 && a.event.len() >= 2 + a.event[1] as usize {
                        let n = 2 + a.event[1] as usize;
                        let e: Vec<u8> = a.event.drain(..n).collect();
                        match a.fw.as_mut() {
                            Some(l) => fw_acts.extend(l.on_event(&e)),
                            None => acts.extend(a.stack.on_event(&e)),
                        }
                    }
                } else {
                    a.event.clear();
                    let _ = hc.recover_endpoint(a.slot, a.ev_dci);
                }
                let _ = hc.queue(a.slot, a.ev_dci, a.ev_buf.phys(), a.ev_mps);
            }
            while let Some(c) = hc.take_completion(a.slot, a.in_dci) {
                if c.code == CC_SUCCESS || c.code == CC_SHORT {
                    let got = 1024usize.saturating_sub(c.residual as usize);
                    let d = a.in_buf.bytes()[..got].to_vec();
                    // Intel's bootloader sends its events on the bulk endpoint.
                    match a.fw.as_mut() {
                        Some(l) if l.bulk_events() => {
                            let mut p = 0;
                            while p + 2 <= d.len() && p + 2 + d[p + 1] as usize <= d.len() {
                                let n = 2 + d[p + 1] as usize;
                                fw_acts.extend(l.on_event(&d[p..p + n]));
                                p += n;
                            }
                        }
                        Some(_) => {}
                        None => acts.extend(a.stack.on_acl(&d)),
                    }
                } else {
                    let _ = hc.recover_endpoint(a.slot, a.in_dci);
                }
                let _ = hc.queue(a.slot, a.in_dci, a.in_buf.phys(), 1024);
            }
            if let Some(l) = a.fw.as_mut() {
                fw_acts.extend(l.tick(10));
            } else {
                acts.extend(a.stack.tick(10));
                Self::bt_sound(a, &mut acts);
            }
            Self::fw_do(hc, a, fw_acts, bt_save);
            Self::bt_do(hc, a, acts, bt_save);
            *crate::bt::STATUS.lock() = Some(a.stack.status.clone());
        }
        // Firmware files asked for: from the Solon stick (or another drive), "firmware" folder.
        for k in 0..self.bt.len() {
            let Some(name) = self.bt[k].want_file.take() else { continue };
            let data = self.firmware_file(&name);
            kprintln!("bt: firmware file {}: {}", name, data.as_ref().map_or(String::from("not found"), |d| format!("{} bytes", d.len())));
            let Usb { hcs, bt, bt_save, .. } = self;
            let a = &mut bt[k];
            let hc = &mut hcs[a.ctrl];
            if let Some(l) = a.fw.as_mut() {
                let fa = l.on_file(&name, data);
                Self::fw_do(hc, a, fa, bt_save);
            }
        }
    }

    /// The firmware loader's requests: commands (the bootloader's on the bulk endpoint),
    /// files, and when it's finished, the usual start-up.
    fn fw_do(hc: &mut Hc, a: &mut BtAdapter, acts: Vec<crate::btfw::FwAction>, save: &mut Option<String>) {
        use crate::btfw::FwAction;
        for act in acts {
            match act {
                FwAction::Command(c) => {
                    let n = c.len().min(260);
                    a.cmd_buf.bytes_mut()[..n].copy_from_slice(&c[..n]);
                    if let Err(e) = hc.control(a.slot, 0x20, 0, 0, a.iface as u16, Some((&a.cmd_buf, n))) {
                        kprintln!("bt: firmware command {:02x}{:02x} not sent: {:?}", c[1], c[0], e);
                    }
                }
                FwAction::BulkCommand(c) => {
                    let n = c.len().min(1024);
                    a.out_buf.bytes_mut()[..n].copy_from_slice(&c[..n]);
                    if let Err(e) = hc.bulk(a.slot, a.out_dci, a.out_buf.phys(), n, 1000) {
                        kprintln!("bt: firmware piece not sent: {:?}", e);
                    }
                }
                FwAction::NeedFile(name) => a.want_file = Some(name),
                FwAction::Done(_) | FwAction::Failed(_) => {
                    let log = a.fw.take().map(|l| l.log).unwrap_or_default();
                    for l in &log {
                        kprintln!("bt: firmware: {}", l);
                    }
                    // Started either way (an adapter that kept its firmware may still work);
                    // Settings says what went wrong.
                    let acts = a.stack.start();
                    if let FwAction::Failed(why) = &act {
                        a.stack.status.problem = Some(format!("Its firmware couldn't be loaded: {}", why));
                    }
                    Self::bt_do(hc, a, acts, save);
                }
            }
        }
    }

    /// A firmware file by its linux-firmware path ("intel/ibt-17-16-1.sfi"): in the "firmware"
    /// folder of the Solon stick (or of another drive), following links.txt there.
    pub fn firmware_file(&mut self, name: &str) -> Option<Vec<u8>> {
        let ids: Vec<u32> = {
            let mut v: Vec<(bool, u32)> = self.drives.iter().map(|d| (!d.is_boot, d.id)).collect();
            v.sort();
            v.into_iter().map(|x| x.1).collect()
        };
        for id in ids {
            if let Some(d) = self.file_at(id, &format!("firmware/{}", name)) {
                return Some(d);
            }
            // A name that's a link to another file.
            if let Some(links) = self.file_at(id, "firmware/links.txt") {
                let text = String::from_utf8_lossy(&links).into_owned();
                if let Some(target) = text.lines().find_map(|l| l.strip_prefix(name).and_then(|r| r.strip_prefix(' '))) {
                    if let Some(d) = self.file_at(id, &format!("firmware/{}", target.trim())) {
                        return Some(d);
                    }
                }
            }
        }
        None
    }

    /// A file on a drive's first volume by its path.
    fn file_at(&mut self, drive: u32, path: &str) -> Option<Vec<u8>> {
        let root = self.drives.iter().find(|d| d.id == drive)?.volumes.first()?.root();
        let mut dir = root;
        let parts: Vec<&str> = path.split('/').collect();
        for (i, part) in parts.iter().enumerate() {
            let e = self.list(drive, 0, &dir).ok()?.into_iter().find(|e| e.name.eq_ignore_ascii_case(part))?;
            if i + 1 == parts.len() {
                return if e.is_dir { None } else { self.read_file(drive, 0, &e).ok() };
            }
            dir = e;
        }
        None
    }

    /// Sound for a Bluetooth speaker or headphones. One that's set up is listed with the
    /// sound devices (Settings > Sound; it's chosen by itself, like a USB one plugged in).
    /// While it's the output and something plays, sound is taken from the same queue a
    /// USB sound device plays from, at the pace of the clock, and sent a packet at a time.
    fn bt_sound(a: &mut BtAdapter, acts: &mut Vec<crate::bt::Action>) {
        use crate::usbaudio::{BLUETOOTH, DEVICES, STREAM};
        // About how long a packet takes from here to the ear (the speaker's own buffer).
        const DELAY_US: u64 = 150_000;
        let name = a.stack.status.audio.first().map(|d| d.1.clone());
        {
            let mut devs = DEVICES.lock();
            let listed = devs.iter().any(|d| d.0 == BLUETOOTH);
            match &name {
                Some(n) if !listed => {
                    kprintln!("bt: {} is set up for sound", n);
                    devs.insert(0, (BLUETOOTH, n.clone(), "Bluetooth"));
                }
                None if listed => {
                    kprintln!("bt: the speaker or headphones went away");
                    devs.retain(|d| d.0 != BLUETOOTH);
                }
                _ => {}
            }
        }
        let Some((rate, frames)) = a.stack.audio_format().filter(|f| f.1 > 0) else {
            a.audio_on = false;
            a.audio_t0 = 0;
            return;
        };
        let mut st = STREAM.lock();
        let playing = st.chosen == Some(BLUETOOTH) && st.running;
        if playing != a.audio_on {
            a.audio_on = playing;
            a.audio_t0 = 0;
            acts.extend(a.stack.audio_run(playing));
        }
        if !playing || !a.stack.audio_streaming() {
            return;
        }
        let now = crate::cpu::now_us();
        if a.audio_t0 == 0 {
            a.audio_t0 = now;
            a.audio_sent = 0;
            a.audio_heard.clear();
            kprintln!("bt: sound streaming at {} Hz, {} frames a packet", rate, frames);
        }
        // What the clock says should have gone by now, a packet's worth ahead. After a long
        // gap (the desktop was busy) the gap is skipped, not sent in a burst.
        let due = (now - a.audio_t0) * rate as u64 / 1_000_000 + frames as u64;
        if due > a.audio_sent + rate as u64 / 2 {
            a.audio_sent = due - frames as u64;
        }
        let mut sent_now = 0;
        while a.audio_sent + frames as u64 <= due && sent_now < 6 {
            let pcm = if rate == 48_000 { st.take(frames) } else { a.to44.convert(frames, &mut |k| st.take(k)) };
            acts.extend(a.stack.audio_packet(&pcm));
            a.audio_sent += frames as u64;
            sent_now += 1;
        }
        // Heard by now: what had been handed out a moment ago.
        a.audio_heard.push_back((now, st.sent()));
        while a.audio_heard.front().is_some_and(|h| h.0 + DELAY_US <= now) {
            if let Some((_, n)) = a.audio_heard.pop_front() {
                st.played = st.played.max(n);
            }
        }
    }

    fn bt_do(hc: &mut Hc, a: &mut BtAdapter, acts: Vec<crate::bt::Action>, save: &mut Option<String>) {
        use crate::bt::Action;
        for act in acts {
            match act {
                Action::Command(c) => {
                    let n = c.len().min(260);
                    a.cmd_buf.bytes_mut()[..n].copy_from_slice(&c[..n]);
                    if let Err(e) = hc.control(a.slot, 0x20, 0, 0, a.iface as u16, Some((&a.cmd_buf, n))) {
                        kprintln!("bt: command {:02x}{:02x} not sent: {:?}", c[1], c[0], e);
                    }
                }
                Action::Acl(d) => {
                    let n = d.len().min(1024);
                    a.out_buf.bytes_mut()[..n].copy_from_slice(&d[..n]);
                    if let Err(e) = hc.bulk(a.slot, a.out_dci, a.out_buf.phys(), n, 1000) {
                        kprintln!("bt: data not sent: {:?}", e);
                    }
                }
                Action::Keys(k) => {
                    // Boot keyboard report, as a USB keyboard's.
                    keyboard_report(&BT_PREV.lock().clone(), &k);
                    *BT_PREV.lock() = k;
                }
                Action::Mouse(b, dx, dy, w) => ps2::inject_mouse(dx, dy, b, w),
                Action::Save(t) => *save = Some(t),
            }
        }
    }

    /// Look for discs going in and coming out (each drive about once a second). True if
    /// that changed the drives.
    fn poll_discs(&mut self, now_too: bool) -> bool {
        let now = TICKS.load(Relaxed);
        let mut changed = false;
        for k in 0..self.optical.len() {
            if !now_too && now < self.optical[k].next_check {
                continue;
            }
            self.optical[k].next_check = now + HZ * 3 / 2;
            let ready = self.optical[k].ready(&mut self.hcs);
            if ready == self.optical[k].has_disc {
                continue;
            }
            self.optical[k].has_disc = ready;
            changed = true;
            self.drives.retain(|d| !matches!(d.media, Media::Disc(j) if j == k));
            if ready {
                let volumes = self.optical[k].read_disc(&mut self.hcs);
                if volumes.is_empty() {
                    continue; // blank, or nothing Solon can read
                }
                let o = &self.optical[k];
                let name = volumes.first().map(|v| v.label.clone()).filter(|l| !l.is_empty()).unwrap_or_else(|| o.name.clone());
                let id = self.next_id;
                self.next_id += 1;
                let blocks = o.blocks;
                self.drives.push(Drive { id, is_boot: false, name, media: Media::Disc(k), block_size: 2048, blocks, volumes, checking: false, written_at: 0 });
            } else {
                kprintln!("optical: {}: the disc was taken out", self.optical[k].name);
            }
        }
        changed
    }

    /// Look for SD cards going in and coming out of the computer's own slots (about twice a
    /// second). True if that changed the drives.
    fn poll_cards(&mut self, now_too: bool) -> bool {
        let now = TICKS.load(Relaxed);
        let mut changed = false;
        for k in 0..self.cards.len() {
            if !now_too && now < self.cards[k].next_check {
                continue;
            }
            self.cards[k].next_check = now + HZ / 2;
            let present = self.cards[k].present();
            let known = self.drives.iter().any(|d| matches!(d.media, Media::Card(j) if j == k));
            let had = self.cards[k].has_card;
            // Nothing new: a card that's shown, an empty slot, or a card that wouldn't start
            // (tried again when it's put in again).
            if (present && known) || (!present && !known && !had) || (present && !known && had && self.cards[k].card.is_none()) {
                continue;
            }
            self.cards[k].has_card = present;
            changed = true;
            self.drives.retain(|d| !matches!(d.media, Media::Card(j) if j == k));
            if !present {
                kprintln!("sdhci: the card was taken out of {}", self.cards[k].name);
                self.cards[k].forget();
                continue;
            }
            if self.cards[k].card.is_none() {
                if let Err(e) = self.cards[k].start_card() {
                    kprintln!("sdhci: the card didn't start: {}", e);
                    continue;
                }
            }
            let Some(c) = self.cards[k].card.clone() else { continue };
            let volumes = fs::probe(&mut self.cards[k], c.blocks);
            let name = volumes.first().map(|v| v.label.clone()).filter(|l| !l.is_empty()).unwrap_or_else(|| String::from("SD card"));
            kprintln!("sdhci: card \"{}\" ready, {} volume(s)", name, volumes.len());
            let id = self.next_id;
            self.next_id += 1;
            self.drives.push(Drive { id, is_boot: false, name, media: Media::Card(k), block_size: 512, blocks: c.blocks, volumes, checking: false, written_at: 0 });
        }
        changed
    }

    /// Open a CD/DVD drive's tray (the disc's drive id).
    pub fn eject(&mut self, drive: u32) {
        let Some(Media::Disc(k)) = self.drives.iter().find(|d| d.id == drive).map(|d| &d.media) else { return };
        let k = *k;
        self.optical[k].eject(&mut self.hcs);
    }

    /// Boot option "selftest=copyto": on every USB drive and card Solon may add files to, a
    /// folder "Solon copy test" with a few files in it (the way Files' Copy to adds them),
    /// each read back and compared. Drives Solon only reads say why. Returns how many failed.
    pub fn self_test_copy_to(&mut self) -> usize {
        let vols: Vec<(u32, usize, String, &'static str, Option<&'static str>)> = self
            .drives
            .iter()
            .filter(|d| !d.is_boot && !d.is_disc() && !d.is_internal())
            .flat_map(|d| d.volumes.iter().enumerate().map(move |(i, v)| (d.id, i, d.name.clone(), v.kind.name(), v.read_only_reason())))
            .collect();
        let mut bad = 0;
        let mut tried = 0;
        for (id, vol, name, kind, why) in vols {
            if let Some(why) = why {
                kprintln!("selftest: copyto {} ({}): read only: {}", name, kind, why);
                continue;
            }
            tried += 1;
            let Some(root) = self.source_root(id, vol) else { continue };
            let folder = match self.usb_create(id, vol, &root, "Solon copy test", None) {
                Ok(f) => f,
                Err(e) => {
                    kprintln!("selftest: copyto {} ({}): folder FAILED: {:?}", name, kind, e);
                    bad += 1;
                    continue;
                }
            };
            let big: Vec<u8> = (0..300_000u32).map(|k| (k.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
            let files: [(&str, Vec<u8>); 4] = [
                ("Hello.txt", b"Hello from Solon\n".to_vec()),
                ("Empty file", Vec::new()),
                ("Picture data.bin", big),
                ("Caf\u{e9} r\u{e9}sum\u{e9}.txt", b"accents\n".to_vec()),
            ];
            for (fname, data) in &files {
                if let Err(e) = self.usb_create(id, vol, &folder, fname, Some(data)) {
                    kprintln!("selftest: copyto {} ({}): {} FAILED: {:?}", name, kind, fname, e);
                    bad += 1;
                    continue;
                }
                let back = self.list(id, vol, &folder).ok().and_then(|l| l.into_iter().find(|e| e.name == *fname)).and_then(|e| self.read_file(id, vol, &e).ok());
                let ok = back.as_deref() == Some(&data[..]);
                kprintln!("selftest: copyto {} ({}): {} ({} bytes) {}", name, kind, fname, data.len(), if ok { "ok" } else { "FAILED" });
                bad += !ok as usize;
            }
            // A big file a megabyte at a time, as Backup adds one (FAT drives keep files whole).
            if !matches!(self.volume_kind(id, vol), Some(fs::FsKind::Fat12 | fs::FsKind::Fat16 | fs::FsKind::Fat32)) {
                let big: Vec<u8> = (0..3_200_000u32).map(|k| (k.wrapping_mul(40_503) >> 7) as u8).collect();
                let r = (|| -> Result<(), FsError> {
                    let p = self.usb_begin_file(id, vol, &folder, "Big video.bin", big.len() as u64)?;
                    for (k, piece) in big.chunks(1 << 20).enumerate() {
                        self.usb_write_part(id, vol, &p, (k << 20) as u64, piece)?;
                    }
                    self.usb_finish_file(id, vol, p)?;
                    Ok(())
                })();
                let back = self.list(id, vol, &folder).ok().and_then(|l| l.into_iter().find(|e| e.name == "Big video.bin")).and_then(|e| self.read_file(id, vol, &e).ok());
                let ok = r.is_ok() && back.as_deref() == Some(&big[..]);
                kprintln!("selftest: copyto {} ({}): Big video.bin ({} bytes, in pieces) {}{}", name, kind, big.len(), if ok { "ok" } else { "FAILED" }, r.err().map(|e| format!(" {:?}", e)).unwrap_or_default());
                bad += !ok as usize;
            }
        }
        kprintln!("selftest: copyto {} ({} drive(s) written, {} wrong)", if bad == 0 && tried > 0 { "PASSED" } else { "FAILED" }, tried, bad);
        bad
    }

    /// Boot option "selftest=drivecheck": the real size of every USB drive and card but
    /// Solon's own stick checked, as Disks' "Check real size" does, and what's found said.
    pub fn self_test_drive_check(&mut self) {
        let ids: Vec<(u32, String)> = self.drives.iter().filter(|d| !d.is_boot && !d.is_disc() && !d.is_internal()).map(|d| (d.id, d.name.clone())).collect();
        for (id, name) in ids {
            let nonce = (crate::rtc::fat_timestamp() as u64) << 32 | (TICKS.load(Relaxed) + id as u64) & 0xFFFF_FFFF;
            let verdict = match self.check_span(id) {
                Ok((start, blocks)) => self.with_drive_rw(id, |dev| crate::drivecheck::run(dev, start, blocks, nonce)),
                Err(why) => Some(crate::drivecheck::Verdict::CantCheck(why)),
            };
            kprintln!("selftest: drivecheck {}: {:?}", name, verdict);
        }
    }

    /// Boot option "selftest=card": add a file to the SD card in the computer's slot, read it
    /// back and compare.
    pub fn self_test_card(&mut self) -> Result<(), String> {
        let d = self.drives.iter().find(|d| matches!(d.media, Media::Card(_))).ok_or("no SD card")?;
        let (id, root) = (d.id, d.volumes.first().ok_or("no volume on the card")?.root());
        let data: Vec<u8> = (0..300_000u32).map(|k| (k * 7 + k / 513) as u8).collect();
        let e = self.usb_create(id, 0, &root, "Solon card test.bin", Some(&data)).map_err(|e| format!("write: {:?}", e))?;
        let back = self.read_file(id, 0, &e).map_err(|e| format!("read: {:?}", e))?;
        if back != data {
            return Err(String::from("what was read back differs"));
        }
        Ok(())
    }

    /// Boot option "selftest=raid": every file on the internal disks' other partitions (a
    /// RAID volume's among them), with its size and CRC-32, for comparing with the files
    /// they were made from.
    pub fn self_test_raid(&mut self) -> usize {
        self.self_test_files(true)
    }

    /// Boot option "selftest=files": when it's due (ticks; 0: not asked for), and the secret
    /// to unlock BitLocker volumes with first.
    pub fn files_test_tick(&mut self, now: u64) {
        let copy_at = COPY_TEST_AT.load(Relaxed);
        if copy_at != 0 && now >= copy_at {
            COPY_TEST_AT.store(0, Relaxed);
            self.self_test_copy_to();
        }
        let at = FILES_TEST_AT.load(Relaxed);
        if at == 0 || now < at {
            return;
        }
        FILES_TEST_AT.store(0, Relaxed);
        let secret = FILES_TEST_SECRET.lock().clone();
        if !secret.is_empty() {
            let locked: Vec<(u32, usize)> = self.drives.iter().flat_map(|d| (0..d.volumes.len()).filter(|&i| d.volumes[i].locked().is_some()).map(move |i| (d.id, i))).collect();
            for (d, v) in locked {
                let r = self.unlock(d, v, &secret);
                kprintln!("selftest: unlock drive {} volume {}: {}", d, v, if r.is_ok() { "unlocked" } else { "not unlocked" });
            }
        }
        self.self_test_files(false);
    }

    /// Boot option "selftest=files": the same for every drive but Solon's own stick (USB
    /// drives, card readers' slots, discs, internal disks' other partitions).
    pub fn self_test_files(&mut self, internal_only: bool) -> usize {
        let drives: Vec<(u32, String, usize)> = self.drives.iter().filter(|d| !d.is_boot && (d.is_internal() || !internal_only)).map(|d| (d.id, d.name.clone(), d.volumes.len())).collect();
        let mut files = 0;
        for (id, name, vols) in drives {
            for v in 0..vols {
                let Some(root) = self.drives.iter().find(|d| d.id == id).map(|d| d.volumes[v].root()) else { continue };
                let mut todo = alloc::vec![(String::new(), root)];
                while let Some((path, dir)) = todo.pop() {
                    let Ok(list) = self.list(id, v, &dir) else {
                        kprintln!("selftest: raid can't list {}|{}", name, path);
                        continue;
                    };
                    for e in list {
                        let p = format!("{}/{}", path, e.name);
                        if e.is_dir {
                            todo.push((p, e));
                        } else if e.size <= fs::MAX_FILE {
                            match self.read_file(id, v, &e) {
                                Ok(data) => kprintln!("selftest: raid file {}|{}|{}|{:08x}", name, p, data.len(), crate::math::check::crc32(&data)),
                                Err(err) => kprintln!("selftest: raid file {}|{}|error {:?}", name, p, err),
                            }
                            files += 1;
                        }
                    }
                }
            }
        }
        kprintln!("selftest: raid read {} files", files);
        files
    }

    /// Run `f` with a drive as a block device (read only: for finding deleted photos).
    pub fn with_drive<R>(&mut self, drive: u32, f: impl FnOnce(&mut dyn BlockDev) -> R) -> Option<R> {
        let Usb { hcs, drives, optical, cards, .. } = self;
        let d = drives.iter_mut().find(|d| d.id == drive)?;
        let mut disk = Disk::of(hcs, optical, cards, &mut d.media);
        Some(f(&mut disk))
    }

    /// Where to look for deleted photos on a drive: its first FAT or exFAT volume (first
    /// block, blocks), or else the whole drive.
    pub fn recover_span(&self, drive: u32) -> Option<(u64, u64)> {
        let d = self.drives.iter().find(|d| d.id == drive)?;
        // A camera's card (FAT/exFAT) or a Windows drive (NTFS); else the whole drive.
        let vol = d.volumes.iter().find(|v| matches!(v.kind, fs::FsKind::Fat12 | fs::FsKind::Fat16 | fs::FsKind::Fat32 | fs::FsKind::ExFat | fs::FsKind::Ntfs));
        Some(match vol {
            Some(v) => (v.start(), (v.size / d.block_size as u64).min(d.blocks - v.start())),
            None => (0, d.blocks),
        })
    }

    /// A volume locked with BitLocker: (its recovery key's ID, what Windows called it,
    /// what opens it).
    pub fn locked_info(&self, drive: u32, vol: usize) -> Option<(String, String, Vec<&'static str>)> {
        let l = self.drives.iter().find(|d| d.id == drive)?.volumes.get(vol)?.locked()?;
        Some((fs::bitlocker::short_id(&l.id), l.description.clone(), l.needs()))
    }

    /// Unlock a BitLocker volume with what was typed (its recovery key or password).
    pub fn unlock(&mut self, drive: u32, vol: usize, text: &str) -> Result<(), FsError> {
        self.unlock_with(drive, vol, fs::bitlocker::Secret::Typed(text))
    }

    fn unlock_with(&mut self, drive: u32, vol: usize, secret: fs::bitlocker::Secret) -> Result<(), FsError> {
        let Usb { hcs, drives, optical, cards, .. } = self;
        let d = drives.iter_mut().find(|d| d.id == drive).ok_or(FsError::Io)?;
        let v = d.volumes.get_mut(vol).ok_or(FsError::Io)?;
        let mut disk = Disk::of(hcs, optical, cards, &mut d.media);
        v.unlock(&mut disk, secret)
    }

    /// Unlock a BitLocker volume with its startup key file (Windows saves it as
    /// "<number>.BEK" on a USB stick), if one is at the top of another drive.
    pub fn unlock_with_key_file(&mut self, drive: u32, vol: usize) -> bool {
        let names = match self.drives.iter().find(|d| d.id == drive).and_then(|d| d.volumes.get(vol)).and_then(|v| v.locked()) {
            Some(l) => l.bek_names(),
            None => return false,
        };
        if names.is_empty() {
            return false;
        }
        let others: Vec<(u32, usize)> = self.drives.iter().filter(|d| d.id != drive).flat_map(|d| (0..d.volumes.len()).map(move |i| (d.id, i))).collect();
        for (id, i) in others {
            let Some(root) = self.source_root(id, i) else { continue };
            let Ok(list) = self.list(id, i, &root) else { continue };
            for e in list.iter().filter(|e| !e.is_dir && e.size < 4096 && names.iter().any(|n| n.eq_ignore_ascii_case(&e.name))) {
                let Ok(data) = self.read_file(id, i, e) else { continue };
                if self.unlock_with(drive, vol, fs::bitlocker::Secret::File(&data)).is_ok() {
                    kprintln!("bitlocker: unlocked with the key file \"{}\"", e.name);
                    return true;
                }
            }
        }
        false
    }

    /// An SD card in one of the computer's own slots.
    pub fn is_card(&self, drive: u32) -> bool {
        self.drives.iter().any(|d| d.id == drive && matches!(d.media, Media::Card(_)))
    }

    pub fn is_disc(&self, drive: u32) -> bool {
        self.drives.iter().any(|d| d.id == drive && d.is_disc())
    }

    /// A disc that can't be played (CSS copy protection on a DVD film).
    pub fn disc_protected(&self, drive: u32) -> bool {
        matches!(self.drives.iter().find(|d| d.id == drive).map(|d| &d.media), Some(Media::Disc(k)) if self.optical[*k].protected)
    }

    /// The other partitions of internal disk `disk` that hold files, as a drive to read from.
    pub fn add_internal(&mut self, disk: usize, name: &str, block_size: usize, blocks: u64, volumes: Vec<Volume>) {
        let id = self.next_id;
        self.next_id += 1;
        self.drives.push(Drive { id, is_boot: false, name: String::from(name), media: Media::Internal(disk), block_size, blocks, volumes, checking: false, written_at: 0 });
    }

    pub fn has_drive(&self, drive: u32) -> bool {
        self.drives.iter().any(|d| d.id == drive) || self.phones.iter().any(|p| p.id == drive)
    }
}

fn keyboard_report(prev: &[u8; 8], now: &[u8; 8]) {
    // Modifier byte: left/right ctrl, shift, alt, gui.
    const MODS: [u8; 8] = [0x1D, 0x2A, 0x38, 0x5B, 0x1D, 0x36, 0x38, 0x5C];
    for (bit, &sc) in MODS.iter().enumerate() {
        let (was, is) = (prev[0] >> bit & 1, now[0] >> bit & 1);
        if was != is {
            // (The right Alt with the prefix a PS/2 keyboard gives it: it's AltGr on most
            // layouts, which the left one isn't.)
            if bit == 6 {
                ps2::inject(ps2::Event::Key(0xE0));
            }
            ps2::inject(ps2::Event::Key(if is == 1 { sc } else { sc | 0x80 }));
        }
    }
    if now[2] == 1 {
        return; // "phantom" state: too many keys held
    }
    for &u in &prev[2..8] {
        if u > 3 && !now[2..8].contains(&u) {
            let sc = usage_to_set1(u);
            if sc != 0 {
                ps2::inject(ps2::Event::Key(sc | 0x80));
            }
        }
    }
    for &u in &now[2..8] {
        if u > 3 && !prev[2..8].contains(&u) {
            let sc = usage_to_set1(u);
            if sc != 0 {
                ps2::inject(ps2::Event::Key(sc));
            }
        }
    }
}

/// Whether a one-slot device is a card reader, by what it calls itself.
fn card_reader(product: &str, ms: &MassStorage) -> bool {
    let all = format!("{} {} {}", product, ms.vendor, ms.product).to_ascii_uppercase();
    ["SD", "MMC", "CARD", "READER", "CRW", "CF ", "XD"].iter().any(|w| all.split(|c: char| !c.is_ascii_alphanumeric()).any(|t| t == w.trim()) || (w.len() > 3 && all.contains(w)))
}

/// A USB drive's name: the device's own (or what INQUIRY says); a card reader's slots by
/// what each says it takes ("Card Reader (SD/MMC)").
fn drive_name(product: &str, ms: &MassStorage, units: u8) -> String {
    let base = if !product.is_empty() {
        String::from(product)
    } else if !ms.product.is_empty() {
        format!("{} {}", ms.vendor, ms.product)
    } else {
        String::from("USB drive")
    };
    if units > 1 && !ms.product.is_empty() && ms.product != base {
        format!("{} ({})", base, ms.product)
    } else if units > 1 {
        format!("{} (slot {})", base, ms.lun + 1)
    } else {
        base
    }
}

fn string_descriptor(hc: &mut Hc, slot: u8, index: u8) -> String {
    if index == 0 {
        return String::new();
    }
    let buf = dma_buf(256);
    if hc.control(slot, 0x80, 6, 0x0300 | index as u16, 0x0409, Some((&buf, 255))).is_err() {
        return String::new();
    }
    let b = buf.bytes();
    let len = (b[0] as usize).min(255);
    if len < 2 || b[1] != 3 {
        return String::new();
    }
    let units: Vec<u16> = b[2..len].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let s = fs::utf16_name(&units);
    String::from(s.trim())
}

/// Something on USB the apps can browse: a drive's volume or a phone's storage.
/// The last Bluetooth keyboard report (for presses and releases).
static BT_PREV: spin::Mutex<[u8; 8]> = spin::Mutex::new([0; 8]);

pub struct UsbSource {
    pub drive: u32,
    pub vol: usize,
    /// Short name (volume label, or "Pixel 7" / "Pixel 7: SD card").
    pub label: String,
    pub phone: bool,
    /// A CD or DVD (read only, like a phone).
    pub disc: bool,
}

impl Usb {
    /// Every browsable volume and phone storage (not Solon's own stick).
    pub fn sources(&self) -> Vec<UsbSource> {
        let mut v = Vec::new();
        for d in self.drives.iter().filter(|d| !d.is_boot) {
            for (i, vol) in d.volumes.iter().enumerate() {
                let label = if vol.label.is_empty() { d.name.clone() } else { vol.label.clone() };
                v.push(UsbSource { drive: d.id, vol: i, label, phone: false, disc: d.is_disc() });
            }
        }
        for p in &self.phones {
            for (i, s) in p.storages.iter().enumerate() {
                let label = if p.storages.len() == 1 { p.name.clone() } else { alloc::format!("{}: {}", p.name, s.label) };
                v.push(UsbSource { drive: p.id, vol: i, label, phone: true, disc: false });
            }
        }
        v
    }

    /// The top folder of a source.
    pub fn source_root(&self, drive: u32, vol: usize) -> Option<DirEntry> {
        if let Some(p) = self.phones.iter().find(|p| p.id == drive) {
            return p.root(vol);
        }
        self.drives.iter().find(|d| d.id == drive)?.volumes.get(vol).map(|v| v.root())
    }

    pub fn is_phone(&self, drive: u32) -> bool {
        self.phones.iter().any(|p| p.id == drive)
    }

    /// Part of a file on a drive's volume, or on a phone.
    pub fn read_span(&mut self, drive: u32, vol: usize, file: &DirEntry, offset: u64, len: usize) -> Result<Vec<u8>, FsError> {
        crate::guard::alive();
        if self.is_phone(drive) {
            return self.read_part(drive, file, offset, len);
        }
        let Usb { hcs, drives, optical, cards, .. } = self;
        let d = drives.iter_mut().find(|d| d.id == drive).ok_or(FsError::Io)?;
        let v = d.volumes.get_mut(vol).ok_or(FsError::Io)?;
        let mut disk = Disk::of(hcs, optical, cards, &mut d.media);
        v.read_part(&mut disk, file, offset, len)
    }

    /// Part of a file on a phone (big files are copied a piece at a time).
    pub fn read_part(&mut self, drive: u32, file: &DirEntry, offset: u64, len: usize) -> Result<Vec<u8>, FsError> {
        let p = self.phones.iter_mut().find(|p| p.id == drive).ok_or(FsError::Io)?;
        p.read_part(&mut self.hcs, file, offset, len)
    }

    /// Ask phones that weren't sharing files again (after the user unlocked them).
    /// Returns true if something changed.
    pub fn retry_phones(&mut self) -> bool {
        let mut changed = false;
        let Usb { hcs, phones, .. } = self;
        for p in phones.iter_mut().filter(|p| p.storages.is_empty()) {
            changed |= p.retry(hcs);
        }
        changed
    }

    /// The pretend phone (boot option "testphone").
    pub fn add_test_phone(&mut self) {
        let id = self.next_id;
        self.next_id += 1;
        let mut p = Phone::test(id);
        p.start(&mut self.hcs);
        kprintln!("usb: test phone \"{}\": {} storage area(s)", p.name, p.storages.len());
        self.phones.push(p);
    }
}

impl Usb {
    /// Stop the USB controllers before switching the computer off.
    pub fn shutdown(&mut self) {
        for hc in &mut self.hcs {
            hc.shutdown();
        }
    }
}

impl Usb {
    /// The ID of the disk Solon started from (from the bootloader), if it has one.
    pub fn boot_disk_id(&self) -> Option<[u8; 16]> {
        self.boot_disk
    }
}

impl Usb {
    /// Keep polling (devices behind hubs, ports that were just moved) until Solon's own stick
    /// shows up or `secs` pass.
    fn wait_for_stick(&mut self, secs: u64) -> bool {
        let end = TICKS.load(Relaxed) + secs * HZ;
        while self.boot_drive().is_none() && TICKS.load(Relaxed) < end {
            crate::interrupts::sleep_ms(50);
            self.poll();
        }
        self.boot_drive().is_some()
    }

    /// Solon started from a USB stick: find it before Solon storage is looked for.
    fn find_stick(&mut self) {
        if self.wait_for_stick(3) {
            kprintln!("usb: found Solon's stick");
            return;
        }
        // On Intel chipsets the stick may only work through the USB 2 controller: give the
        // moved ports back and look again there.
        if self.hcs.iter().any(|h| h.switched_ports()) {
            for hc in &mut self.hcs {
                hc.unswitch_ports();
            }
            if self.wait_for_stick(4) {
                kprintln!("usb: found Solon's stick after giving ports back to USB 2");
                return;
            }
        }
        kprintln!("usb: Solon's stick wasn't found on any USB controller");
    }

    /// For the diagnostics screen: every controller and what's plugged into its ports.
    fn log_ports(&self) {
        for (i, hc) in self.hcs.iter().enumerate() {
            let used: Vec<u8> = (1..=hc.ports()).filter(|&p| hc.portsc(p) & 1 != 0).collect();
            kprintln!("usb: controller {} ({} {}): {} ports, connected: {:?}", i, hc.kind(), hc.name(), hc.ports(), used);
            for p in used {
                kprintln!("usb:   port {} status {:#010x}", p, hc.portsc(p));
            }
        }
        kprintln!("usb: {} device(s), {} drive(s), {} hub(s)", self.devs.len(), self.drives.len(), self.hubs.len());
    }
}
