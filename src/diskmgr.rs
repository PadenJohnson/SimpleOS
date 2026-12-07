//! Disks app: what's inside the computer and plugged into it, how each disk is divided
//! up, setting up Solon storage, checking its health, erasing USB drives, finding deleted
//! photos on them, and checking that one is really as big as it says (drivecheck.rs).
//! Internal disks are never erased; Solon's own USB stick is never erased.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::disk::human;
use crate::gfx::{rgb, text_width, Canvas, Rect, Size};
use crate::library::{DiskView, PartView, Storage};
use crate::install::{self, Install};
use crate::update::{self, Build};
use crate::usb::Usb;

const INK: u32 = rgb(40, 44, 52);
const DIM: u32 = rgb(110, 116, 126);
const DANGER: u32 = rgb(210, 70, 60);
const SOLON: u32 = rgb(39, 174, 96);
const FREE: u32 = rgb(226, 229, 234);
const PART_COLORS: [u32; 4] = [rgb(52, 152, 219), rgb(155, 89, 182), rgb(230, 126, 34), rgb(26, 188, 156)];

const PAD: i32 = 16;
const HEAD_H: i32 = 64;
const BAR_H: i32 = 30;
const LINE_H: i32 = 28;
/// How wide a dialog's text may be.
const TEXT_W: i32 = 552;

pub enum DiskAction {
    None,
    Redraw,
    /// Storage or drives changed; show this notice.
    Changed(String),
    /// Restart the computer (after installing).
    Restart,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Setup(usize),
    Check(bool),
    Erase(u32),
    Install(usize),
    FindUpdate(usize),
    Update(usize),
    /// Look for deleted photos on a USB drive or card.
    Recover(u32),
    /// Check that a USB drive or card is really as big as it says.
    Size(u32),
    /// Erase a fake drive and set it up using only this many bytes: what it really holds.
    EraseTo(u32, u64),
}

enum Dialog {
    None,
    /// Create Solon storage on internal disk i.
    Setup { disk: usize, name: String, bytes: u64 },
    Report { lines: Vec<String>, can_repair: bool },
    Erase1 { drive: u32, name: String, bytes: u64 },
    Erase2 { drive: u32, name: String, bytes: u64 },
    Busy(String),
    Message(String),
    Install1 { disk: usize, name: String, bytes: u64 },
    Install2 { disk: usize, name: String, bytes: u64 },
    Progress(String, u32),
    Installed(String),
    UpdateConfirm { disk: usize, label: String, build: Build, older: bool, same: bool },
    Updated(String),
    /// Look for deleted photos on this drive?
    Recover1 { drive: u32, name: String },
    /// Looking: what's been found and saved, how far.
    Recovering { name: String, photos: usize, videos: usize, pct: u32 },
    /// Done: what was found, and where it is.
    Recovered(Vec<String>),
    /// Check this drive's real size?
    Size1 { drive: u32, name: String },
    /// Checking: what's being done, how far.
    Sizing { name: String, stage: &'static str, pct: u32 },
    /// The verdict; and for a fake, the drive and the size it can be set up at.
    Sized { lines: Vec<String>, fix: Option<(u32, String, u64)> },
    /// Erase the fake drive and set it up at its real size?
    Fix1 { drive: u32, name: String, bytes: u64 },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Btn {
    Setup,
    Check,
    Erase,
    Install,
    Update,
    Recover,
    Size,
}

pub struct DiskMgr {
    views: Vec<DiskView>,
    scroll: i32,
    dialog: Dialog,
    pending: Option<Op>,
    /// Running from Solon's USB stick (so it can be installed).
    from_stick: bool,
    install: Option<Install>,
    /// Started from a USB stick Solon can't reach (so it can't install or update).
    stick_unseen: bool,
    /// Internal disk Solon started from (installed).
    pub boot_internal: Option<usize>,
    /// The kernel found for updating (waiting for the user to confirm).
    update_data: Option<Vec<u8>>,
    /// Looking for deleted photos.
    recovery: Option<Recovery>,
    /// Checking a drive's real size.
    sizing: Option<Sizing>,
}

struct Sizing {
    drive: u32,
    name: String,
    check: crate::drivecheck::Check,
}

/// Looking for deleted photos on a drive, and copying what's found into Solon storage.
struct Recovery {
    drive: u32,
    name: String,
    scan: crate::recover::Scan,
    folder: Option<crate::fs::DirEntry>,
    /// A file being copied: what, its piece-by-piece writer, how much is copied.
    copying: Option<(crate::recover::Found, crate::fs::Pending, u64)>,
    saved: (usize, usize),
    failed: usize,
    stop: bool,
}

/// What to tell the user about a drive whose real size was checked (each a paragraph), and
/// for a fake whose real size is known, the size it can safely be set up at.
fn verdict_text(name: &str, v: &crate::drivecheck::Verdict) -> (Vec<String>, Option<u64>) {
    use crate::drivecheck::Verdict;
    let put_back = "Everything was put back as it was.";
    let mut fix = None;
    let text = match v {
        Verdict::Genuine { size, drive, tried } if *size >= *drive / 10 * 9 => Vec::from([
            format!("{} is genuine: it really holds the {} it says.", name, human(*drive)),
            format!("Test marks written in {} places all over it read back right. {}", tried, put_back),
        ]),
        Verdict::Genuine { size, drive, tried } => Vec::from([
            format!("The {} of {} that's set up for files is all really there.", human(*size), name),
            format!("(The drive says it has {} in all; the rest isn't set up, so wasn't tried.)", human(*drive)),
            format!("Test marks written in {} places read back right. {}", tried, put_back),
        ]),
        Verdict::Partly { upto, size, tried } => Vec::from([
            format!("{} kept everything written to it, as far as it could be tried: the first {} of its {}.", name, human(*upto), human(*size)),
            format!("The rest is full of files, where Solon doesn't write. Test marks in {} places read back right. {}", tried, put_back),
        ]),
        Verdict::Fake { says, holds, at_most: false } => {
            // Set up a little short of where it ends, on a whole megabyte.
            let safe = (holds - (holds / 50).max(4 << 20).min(holds / 2)) >> 20 << 20;
            fix = (safe >= 64 << 20).then_some(safe);
            Vec::from([
                format!("{} is not what it says.", name),
                format!("It says it holds {}, but only about {} is really there. Whatever is saved past that is lost, and files already on it may be damaged.", human(*says), human(*holds)),
                String::from("Copy what still opens somewhere safe. Solon can then set the drive up at its real size, so it keeps what's saved on it."),
            ])
        }
        Verdict::Fake { says, holds, .. } => Vec::from([
            format!("{} is not what it says.", name),
            format!("It says it holds {}, but less than {} is really there: how much can't be told while files fill that part. Whatever is saved past it is lost, and files already on it may be damaged.", human(*says), human(*holds)),
            String::from("Copy what still opens somewhere safe, erase the drive, and check it again."),
        ]),
        Verdict::Faulty { bad, tried } if bad == tried => Vec::from([
            format!("{} doesn't keep anything written to it.", name),
            String::from("If it's a memory card, look for a small lock switch on its side. Otherwise it's worn out or broken: don't trust it with files."),
        ]),
        Verdict::Faulty { bad, tried } => Vec::from([
            format!("{} doesn't keep everything written to it.", name),
            format!("{} of {} places tried came back wrong. It's worn or damaged: copy what's on it somewhere safe, and stop using it.", bad, tried),
        ]),
        Verdict::Stopped => Vec::from([format!("The check was stopped. {}", put_back)]),
        Verdict::CantCheck(why) => Vec::from([String::from(*why)]),
    };
    (text, fix)
}

fn card_h(v: &DiskView) -> i32 {
    let raid = v.raid.as_ref().map_or(0, |r| 2 + r.note.is_some() as i32);
    HEAD_H + BAR_H + 14 + LINE_H * (v.parts.len().max(1) as i32 + raid) + PAD
}

fn part_name(p: &PartView, i: usize) -> String {
    if p.active {
        String::from("Solon storage")
    } else if p.solon {
        String::from("Solon storage (not in use)")
    } else if !p.label.is_empty() {
        p.label.clone()
    } else {
        format!("Part {}", i + 1)
    }
}

fn part_color(p: &PartView, i: usize) -> u32 {
    if p.solon {
        SOLON
    } else {
        PART_COLORS[i % PART_COLORS.len()]
    }
}

/// USB drives as disk views (their volumes stand in for partitions).
fn usb_views(storage: &Storage, usb: &mut Usb) -> Vec<DiskView> {
    let lib = storage.on_boot_stick();
    let lib_free = storage.free_bytes();
    // (An internal disk's other partitions are in its own view already.)
    let ids: Vec<u32> = usb.drives.iter().filter(|d| !d.is_internal()).map(|d| d.id).collect();
    let mut out = Vec::new();
    for id in ids {
        let (name, boot, bs, blocks, vols): (String, bool, usize, u64, Vec<(u64, u64, String, String)>) = {
            let d = usb.drives.iter().find(|d| d.id == id).unwrap();
            let bs = d.block_size;
            let vols = d.volumes.iter().map(|v| (v.start(), v.size / bs as u64, String::from(v.kind.name()), v.label.clone())).collect();
            (d.name.clone(), d.is_boot, bs, d.blocks, vols)
        };
        let mut parts = Vec::new();
        for (i, (start, len, format, label)) in vols.into_iter().enumerate() {
            let solon = matches!(lib, Some((lid, ls)) if lid == id && ls == start);
            let free = if solon { Some(lib_free) } else { usb.volume_free(id, i) };
            parts.push(PartView { start, blocks: len, format, label, free, solon, active: solon });
        }
        // Solon storage made on the stick after it was first scanned.
        if let Some((lid, ls)) = lib {
            if lid == id && !parts.iter().any(|p| p.solon) {
                let blocks = storage.size() / bs as u64;
                parts.push(PartView { start: ls, blocks, format: String::from("exFAT"), label: String::new(), free: Some(lib_free), solon: true, active: true });
                parts.sort_by_key(|p| p.start);
            }
        }
        out.push(DiskView { internal: None, usb: Some(id), name, kind: "USB", bytes: blocks * bs as u64, blocks, block: bs, parts, can_setup: None, boot, health: None, raid: None });
    }
    out
}

impl DiskMgr {
    pub fn new() -> DiskMgr {
        DiskMgr { views: Vec::new(), scroll: 0, dialog: Dialog::None, pending: None, from_stick: false, install: None, stick_unseen: false, boot_internal: None, update_data: None, recovery: None, sizing: None }
    }

    /// Re-read every disk (opening the window, plug/unplug, after changes).
    pub fn refresh(&mut self, storage: &mut Storage, usb: &mut Usb) {
        let mut v = storage.disk_views();
        v.extend(usb_views(storage, usb));
        self.views = v;
        self.from_stick = usb.boot_drive().is_some();
        self.boot_internal = usb.boot_disk_id().and_then(|id| storage.boot_internal(id));
        self.stick_unseen = !self.from_stick && usb.boot_disk_id().is_some() && self.boot_internal.is_none();
    }

    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.install.is_some() || self.recovery.is_some() || self.sizing.is_some()
    }

    fn holds_library(v: &DiskView) -> bool {
        v.parts.iter().any(|p| p.active)
    }

    /// Buttons on a disk's card, right to left.
    fn buttons(v: &DiskView, has_library: bool, from_stick: bool, boot_internal: Option<usize>) -> Vec<(Btn, &'static str)> {
        let mut b = Vec::new();
        if v.internal.is_some() && v.internal == boot_internal {
            b.push((Btn::Update, "Update from USB"));
        }
        if from_stick && v.internal.is_some() {
            b.push((Btn::Install, "Install Solon here"));
        }
        if has_library && Self::holds_library(v) {
            b.push((Btn::Check, "Check health"));
        }
        if !has_library && v.internal.is_some() && v.can_setup.is_some() {
            b.push((Btn::Setup, "Set up Solon storage"));
        }
        if v.usb.is_some() && !v.boot {
            b.push((Btn::Erase, "Erase and format..."));
            b.push((Btn::Recover, "Find deleted photos"));
            b.push((Btn::Size, "Check real size"));
        }
        b
    }

    /// Height of the notice above the disks (0 if none).
    fn banner_h(&self) -> i32 {
        if self.stick_unseen { 104 } else { 0 }
    }

    fn card(&self, r: Rect, i: usize) -> Rect {
        let mut y = r.y + PAD - self.scroll + self.banner_h();
        for v in &self.views[..i] {
            y += card_h(v) + 12;
        }
        Rect::new(r.x + PAD, y, r.w - 2 * PAD, card_h(&self.views[i]))
    }

    fn btn_rects(card: Rect, btns: &[(Btn, &'static str)]) -> Vec<Rect> {
        let mut out = Vec::new();
        let mut x = card.x + card.w - PAD;
        for (_, label) in btns {
            let w = text_width(label, Size::Small, true) + 32;
            x -= w;
            out.push(Rect::new(x, card.y + 14, w, 36));
            x -= 10;
        }
        out
    }

    // ---- drawing ----------------------------------------------------------------

    pub fn draw(&self, c: &mut Canvas, r: Rect, storage: &Storage) {
        c.fill_rect(r.x, r.y, r.w, r.h, rgb(240, 242, 246));
        if self.stick_unseen {
            let b = Rect::new(r.x + PAD, r.y + PAD - self.scroll, r.w - 2 * PAD, self.banner_h() - 12);
            c.round_rect(b.x, b.y, b.w, b.h, 12, rgb(255, 243, 205));
            let lines = [
                "Solon started from a USB stick it can't reach, so it can't be installed from here.",
                "Plug the stick into a different USB port (a blue USB 3 port if the PC has one)",
                "and restart. If no port works, press F12 and take a picture for help.",
            ];
            c.text(b.x + 16, b.y + 12, lines[0], Size::Small, true, rgb(120, 90, 0));
            c.text(b.x + 16, b.y + 38, lines[1], Size::Small, false, rgb(120, 90, 0));
            c.text(b.x + 16, b.y + 60, lines[2], Size::Small, false, rgb(120, 90, 0));
        }
        if self.views.is_empty() {
            c.text_centered(r.x + r.w / 2, r.y + 80, "No disks found.", Size::Medium, true, INK);
        }
        let has_lib = storage.library.is_some();
        for (i, v) in self.views.iter().enumerate() {
            let k = self.card(r, i);
            if k.y > r.y + r.h || k.y + k.h < r.y {
                continue;
            }
            c.round_rect(k.x, k.y, k.w, k.h, 12, rgb(255, 255, 255));
            // Heading
            let kind = match (v.usb, v.boot) {
                (Some(_), true) => String::from("Solon's own USB stick (the computer started from it)"),
                (Some(_), false) => String::from("USB drive"),
                (None, _) => format!("Inside this computer ({})", v.kind),
            };
            // What the disk says about its own health, in red if it's a warning.
            let worry = v.health.as_ref().is_some_and(|h| h.worrying());
            let kind = match &v.health {
                Some(h) => format!("{}  \u{b7}  {}", kind, h.line()),
                None => kind,
            };
            let btns = Self::buttons(v, has_lib, self.from_stick, self.boot_internal);
            let rects = Self::btn_rects(k, &btns);
            let text_right = rects.last().map(|b| b.x - 12).unwrap_or(k.x + k.w - PAD);
            let title = format!("{}  -  {}", v.name, human(v.bytes));
            let title = crate::photos::ellipsize(&title, text_right - k.x - PAD, Size::Medium, true);
            c.text(k.x + PAD, k.y + 12, &title, Size::Medium, true, INK);
            let kind = crate::photos::ellipsize(&kind, text_right - k.x - PAD, Size::Small, worry);
            c.text(k.x + PAD, k.y + 38, &kind, Size::Small, worry, if worry { DANGER } else { DIM });
            for ((b, label), br) in btns.iter().zip(rects.iter()) {
                let (bg, fg) = match b {
                    Btn::Setup => (crate::gfx::accent(), rgb(255, 255, 255)),
                    Btn::Check => (rgb(230, 233, 238), INK),
                    Btn::Erase => (rgb(252, 232, 230), DANGER),
                    Btn::Recover | Btn::Size => (rgb(230, 233, 238), INK),
                    Btn::Install => (rgb(39, 174, 96), rgb(255, 255, 255)),
                    Btn::Update => (crate::gfx::accent(), rgb(255, 255, 255)),
                };
                c.round_rect(br.x, br.y, br.w, br.h, 8, bg);
                c.text_centered(br.x + br.w / 2, br.y + 9, label, Size::Small, true, fg);
            }

            // Bar: partitions in place, free space grey.
            let bar = Rect::new(k.x + PAD, k.y + HEAD_H, k.w - 2 * PAD, BAR_H);
            c.round_rect(bar.x, bar.y, bar.w, bar.h, 6, FREE);
            let total = v.blocks.max(1);
            for (j, p) in v.parts.iter().enumerate() {
                let x0 = bar.x + ((p.start as u128 * bar.w as u128) / total as u128) as i32;
                let x1 = bar.x + (((p.start + p.blocks) as u128 * bar.w as u128) / total as u128) as i32;
                let w = (x1 - x0).max(4).min(bar.x + bar.w - x0);
                c.fill_rect(x0, bar.y, w, bar.h, part_color(p, j));
                if let Some(f) = p.free {
                    // Lighter part = free space inside the partition.
                    let size = p.blocks * v.block as u64;
                    if size > 0 && w > 8 {
                        let fw = ((f.min(size) as u128 * (w - 2) as u128) / size as u128) as i32;
                        c.fill_rect_alpha(x0 + w - 1 - fw, bar.y + 3, fw, bar.h - 6, rgb(255, 255, 255), 120);
                    }
                }
            }

            // Legend
            let mut y = bar.y + BAR_H + 12;
            if v.parts.is_empty() {
                let msg = if v.can_setup.is_some() { "Empty - nothing stored on this disk yet." } else { "Nothing Solon can read on this disk." };
                c.text(k.x + PAD, y + 4, msg, Size::Small, false, DIM);
            }
            for (j, p) in v.parts.iter().enumerate() {
                c.round_rect(k.x + PAD, y + 5, 14, 14, 3, part_color(p, j));
                let name = part_name(p, j);
                c.text(k.x + PAD + 24, y + 3, &name, Size::Small, true, INK);
                let fmt = if p.format == "Unknown" { String::from("Can't be read by Solon") } else { p.format.clone() };
                let mut info = format!("{}   {}", fmt, human(p.blocks * v.block as u64));
                if let Some(f) = p.free {
                    info += &format!("   {} free", human(f));
                }
                let x = k.x + PAD + 24 + (text_width(&name, Size::Small, true) + 16).max(170);
                c.text(x, y + 3, &info, Size::Small, false, DIM);
                y += LINE_H;
            }
            // A RAID volume: what it is, its disks, and why Solon only reads it.
            if let Some(raid) = &v.raid {
                if v.parts.is_empty() {
                    y += LINE_H;
                }
                let width = k.w - 2 * PAD;
                c.text(k.x + PAD, y + 3, &crate::photos::ellipsize(&raid.what, width, Size::Small, true), Size::Small, true, INK);
                y += LINE_H;
                let mut x = k.x + PAD;
                c.text(x, y + 3, "Its disks:", Size::Small, false, DIM);
                x += text_width("Its disks:", Size::Small, false) + 10;
                for (name, state) in &raid.disks {
                    let bad = *state != "working";
                    let dot = if bad { DANGER } else { SOLON };
                    c.round_rect(x, y + 8, 9, 9, 4, dot);
                    let label = format!("{} ({})", name, state);
                    let room = k.x + k.w - PAD - x - 14;
                    if room < 60 {
                        break;
                    }
                    let label = crate::photos::ellipsize(&label, room.min(320), Size::Small, false);
                    c.text(x + 14, y + 3, &label, Size::Small, bad, if bad { DANGER } else { DIM });
                    x += 14 + text_width(&label, Size::Small, bad) + 18;
                }
                y += LINE_H;
                if let Some(note) = raid.note {
                    c.text(k.x + PAD, y + 3, &crate::photos::ellipsize(note, width, Size::Small, false), Size::Small, raid.warn, if raid.warn { DANGER } else { DIM });
                }
            }
        }
        self.draw_dialog(c, r);
    }

    fn dialog_rect(r: Rect, lines: usize) -> Rect {
        let w = 600.min(r.w - 40);
        let h = (150 + lines as i32 * 24).min(r.h - 40);
        Rect::new(r.x + (r.w - w) / 2, r.y + (r.h - h) / 2, w, h)
    }

    /// (title, body lines, buttons: (label, danger)) of the open dialog.
    fn dialog_parts(&self) -> Option<(String, Vec<String>, Vec<(&'static str, bool)>)> {
        Some(match &self.dialog {
            Dialog::None => return None,
            Dialog::Setup { name, bytes, .. } => (
                String::from("Set up Solon storage?"),
                Vec::from([
                    format!("Solon will use {} of empty space on {}", human(*bytes), name),
                    String::from("for your photos. Nothing already on the disk is changed."),
                ]),
                Vec::from([("Set up", false), ("Cancel", false)]),
            ),
            Dialog::Report { lines, can_repair } => {
                let mut b = Vec::new();
                if *can_repair {
                    b.push(("Repair", false));
                }
                b.push(("Close", false));
                (String::from("Storage health"), lines.clone(), b)
            }
            Dialog::Erase1 { name, bytes, .. } => (
                format!("Erase {}?", name),
                Vec::from([
                    format!("Everything on this {} USB drive will be deleted,", human(*bytes)),
                    String::from("and it will be set up empty, ready to use."),
                    String::from("Copy anything you want to keep first."),
                ]),
                Vec::from([("Continue", true), ("Cancel", false)]),
            ),
            Dialog::Erase2 { name, bytes, .. } => (
                String::from("Are you completely sure?"),
                Vec::from([format!("All files on {} ({}) will be gone forever.", name, human(*bytes)), String::from("This can't be undone.")]),
                Vec::from([("Erase now", true), ("Cancel", false)]),
            ),
            Dialog::Busy(msg) => (String::from("Please wait"), Vec::from([msg.clone(), String::from("Don't unplug anything.")]), Vec::new()),
            Dialog::Message(msg) => (String::from("Disks"), crate::docshell::wrap_lines(msg, TEXT_W, 6), Vec::from([("OK", false)])),
            Dialog::Install1 { name, .. } => (
                format!("Install Solon on {}?", name),
                Vec::from([
                    String::from("Everything on this disk will be erased: Windows, programs"),
                    String::from("and files. Solon, and everything in Solon storage on the"),
                    String::from("USB stick, will be copied onto it."),
                    String::from("Copy anything you want to keep to a USB drive first."),
                ]),
                Vec::from([("Continue", true), ("Cancel", false)]),
            ),
            Dialog::Install2 { name, bytes, .. } => (
                String::from("Are you completely sure?"),
                Vec::from([format!("All of {} ({}) will be erased.", name, human(*bytes)), String::from("This can't be undone.")]),
                Vec::from([("Erase and install", true), ("Cancel", false)]),
            ),
            Dialog::Progress(msg, _) => (
                String::from("Installing Solon"),
                Vec::from([msg.clone(), String::from("Don't turn off the computer or unplug the USB stick."), String::new()]),
                Vec::new(),
            ),
            Dialog::UpdateConfirm { label, build, older, same, .. } => (
                String::from("Update Solon?"),
                Vec::from([
                    format!("This computer has Solon {}.", Build::current().label()),
                    format!("\"{}\" has Solon {}.", label, build.label()),
                    String::from(if *same { "That's the same version." } else if *older { "That's an OLDER version than the one on this computer." } else { "That's a newer version." }),
                    String::from("Photos, documents and settings aren't changed."),
                ]),
                Vec::from([(if *older { "Install older version" } else { "Update" }, *older), ("Cancel", false)]),
            ),
            Dialog::Updated(build) => (
                String::from("Solon is updated"),
                Vec::from([format!("Solon {} is ready.", build), String::from("Restart the computer to start it.")]),
                Vec::from([("Restart now", false), ("Later", false)]),
            ),
            Dialog::Recover1 { name, .. } => (
                String::from("Find deleted photos?"),
                Vec::from([
                    format!("Solon will look on {} for photos and videos that were", name),
                    String::from("deleted, or left behind when it was formatted. The drive is only"),
                    String::from("read; what's found is copied into Photos. Large cards take a while."),
                ]),
                Vec::from([("Look now", false), ("Cancel", false)]),
            ),
            Dialog::Recovering { name, photos, videos, .. } => (
                String::from("Finding deleted photos"),
                Vec::from([
                    format!("Looking on {}. Found so far: {} photo{} and {} video{}.", name, photos, if *photos == 1 { "" } else { "s" }, videos, if *videos == 1 { "" } else { "s" }),
                    String::from("Don't unplug the drive."),
                    String::new(),
                ]),
                Vec::from([("Stop", false)]),
            ),
            Dialog::Recovered(lines) => (String::from("Finding deleted photos"), lines.clone(), Vec::from([("OK", false)])),
            Dialog::Size1 { name, .. } => (
                String::from("Check this drive's real size?"),
                crate::docshell::wrap_lines(
                    &format!(
                        "Some USB sticks and memory cards say they hold far more than they do, and lose what's saved on them. Solon writes small test marks in the empty space on {}, reads them back, and puts back what was there. Files on it aren't touched. It takes about a minute.",
                        name
                    ),
                    TEXT_W,
                    6,
                ),
                Vec::from([("Check now", false), ("Cancel", false)]),
            ),
            Dialog::Sizing { name, stage, .. } => (
                String::from("Checking the drive's real size"),
                Vec::from([format!("{} on {}.", stage, name), String::from("Don't unplug the drive."), String::new()]),
                Vec::from([("Stop", false)]),
            ),
            Dialog::Sized { lines, fix } => (
                String::from("The drive's real size"),
                lines.clone(),
                if fix.is_some() { Vec::from([("Set it up at its real size...", false), ("Close", false)]) } else { Vec::from([("OK", false)]) },
            ),
            Dialog::Fix1 { name, bytes, .. } => (
                format!("Erase {}?", name),
                crate::docshell::wrap_lines(
                    &format!(
                        "Everything on it will be deleted, and it will be set up empty as a {} drive: the part of it that's really there. After that it keeps what's saved on it. Copy anything you want to keep first.",
                        human(*bytes)
                    ),
                    TEXT_W,
                    6,
                ),
                Vec::from([("Erase now", true), ("Cancel", false)]),
            ),
            Dialog::Installed(name) => (
                String::from("Solon is installed"),
                Vec::from([
                    format!("Solon is now on {}.", name),
                    String::from("Remove the USB stick, then restart the computer."),
                    String::from("If it still starts the old system, choose the disk in"),
                    String::from("the PC's boot menu (often F12, F9 or Esc at power-on)."),
                ]),
                Vec::from([("Restart now", false), ("Later", false)]),
            ),
        })
    }

    fn dialog_buttons(d: Rect, btns: &[(&'static str, bool)]) -> Vec<Rect> {
        let mut x = d.x + d.w - 24;
        let mut out = Vec::new();
        for (label, _) in btns {
            let w = (text_width(label, Size::Small, true) + 40).max(110);
            x -= w;
            out.push(Rect::new(x, d.y + d.h - 58, w, 38));
            x -= 12;
        }
        out
    }

    fn draw_dialog(&self, c: &mut Canvas, r: Rect) {
        let Some((title, lines, btns)) = self.dialog_parts() else { return };
        c.fill_rect_alpha(r.x, r.y, r.w, r.h, 0, 110);
        let d = Self::dialog_rect(r, lines.len());
        c.round_rect_alpha(d.x + 3, d.y + 6, d.w, d.h, 12, 0, 90);
        c.round_rect(d.x, d.y, d.w, d.h, 12, rgb(255, 255, 255));
        c.text(d.x + 24, d.y + 20, &title, Size::Medium, true, INK);
        for (i, l) in lines.iter().enumerate() {
            let l = crate::photos::ellipsize(l, d.w - 48, Size::Small, false);
            c.text(d.x + 24, d.y + 62 + i as i32 * 24, &l, Size::Small, false, DIM);
        }
        let pct = match &self.dialog {
            Dialog::Progress(_, p) | Dialog::Recovering { pct: p, .. } | Dialog::Sizing { pct: p, .. } => Some(*p),
            _ => None,
        };
        if let Some(pct) = pct.as_ref() {
            let bar = Rect::new(d.x + 24, d.y + 62 + 2 * 24 + 6, d.w - 48, 14);
            c.round_rect(bar.x, bar.y, bar.w, bar.h, 7, rgb(228, 231, 236));
            let w = (bar.w * (*pct).min(100) as i32 / 100).max(14);
            c.round_rect(bar.x, bar.y, w, bar.h, 7, rgb(39, 174, 96));
        }
        for (k, ((label, danger), b)) in btns.iter().zip(Self::dialog_buttons(d, &btns)).enumerate() {
            let (bg, fg) = match (k, danger) {
                (_, true) => (DANGER, rgb(255, 255, 255)),
                (0, false) => (crate::gfx::accent(), rgb(255, 255, 255)),
                _ => (rgb(230, 233, 238), INK),
            };
            c.round_rect(b.x, b.y, b.w, b.h, 8, bg);
            c.text_centered(b.x + b.w / 2, b.y + 10, label, Size::Small, true, fg);
        }
    }

    // ---- input ------------------------------------------------------------------

    /// The dialog's button `k` (0 = the main one, drawn rightmost) was chosen.
    fn dialog_choice(&mut self, k: usize) -> DiskAction {
        let dialog = core::mem::replace(&mut self.dialog, Dialog::None);
        match (dialog, k) {
            (Dialog::Setup { disk, .. }, 0) => self.start(Op::Setup(disk), "Setting up Solon storage..."),
            (Dialog::Report { can_repair: true, .. }, 0) => self.start(Op::Check(true), "Repairing Solon storage..."),
            (Dialog::Erase1 { drive, name, bytes }, 0) => {
                self.dialog = Dialog::Erase2 { drive, name, bytes };
                DiskAction::Redraw
            }
            (Dialog::Erase2 { drive, name, .. }, 0) => self.start(Op::Erase(drive), &format!("Erasing {}...", name)),
            (Dialog::Install1 { disk, name, bytes }, 0) => {
                self.dialog = Dialog::Install2 { disk, name, bytes };
                DiskAction::Redraw
            }
            (Dialog::Install2 { disk, .. }, 0) => {
                self.pending = Some(Op::Install(disk));
                self.dialog = Dialog::Progress(String::from("Getting ready..."), 0);
                DiskAction::Redraw
            }
            (Dialog::Installed(_), 0) => DiskAction::Restart,
            (Dialog::Updated(_), 0) => DiskAction::Restart,
            (Dialog::Recover1 { drive, name }, 0) => self.start(Op::Recover(drive), &format!("Looking at {}...", name)),
            (Dialog::Recovering { name, photos, videos, pct }, _) => {
                // Stop: what's been found and copied stays.
                if let Some(r) = &mut self.recovery {
                    r.stop = true;
                }
                self.dialog = Dialog::Recovering { name, photos, videos, pct };
                DiskAction::Redraw
            }
            (Dialog::Size1 { drive, name }, 0) => self.start(Op::Size(drive), &format!("Looking at {}...", name)),
            (Dialog::Sizing { name, stage, pct }, _) => {
                // Stop: what's been written is put back first.
                if let Some(s) = &mut self.sizing {
                    s.check.stop();
                }
                self.dialog = Dialog::Sizing { name, stage, pct };
                DiskAction::Redraw
            }
            (Dialog::Sized { fix: Some((drive, name, bytes)), .. }, 0) => {
                self.dialog = Dialog::Fix1 { drive, name, bytes };
                DiskAction::Redraw
            }
            (Dialog::Fix1 { drive, name, bytes }, 0) => self.start(Op::EraseTo(drive, bytes), &format!("Erasing {}...", name)),
            (Dialog::UpdateConfirm { disk, .. }, 0) => self.start(Op::Update(disk), "Updating Solon..."),
            (Dialog::Progress(m, p), _) => {
                self.dialog = Dialog::Progress(m, p);
                DiskAction::None
            }
            (Dialog::Busy(m), _) => {
                self.dialog = Dialog::Busy(m);
                DiskAction::None
            }
            _ => DiskAction::Redraw,
        }
    }

    /// One step of finding deleted photos: copy a piece of a file that's been found, or
    /// look a little further.
    fn recover_step(&mut self, storage: &mut Storage, usb: &mut Usb) -> DiskAction {
        let Some(r) = self.recovery.as_mut() else { return DiskAction::None };
        const PIECE: u64 = 4 << 20;
        let mut finished = r.stop && r.copying.is_none();
        if !finished {
            if let Some((f, pending, done)) = r.copying.take() {
                let n = PIECE.min(f.len - done);
                let data = usb.with_drive(r.drive, |dev| {
                    let bs = dev.block_size() as u64;
                    let mut out = Vec::new();
                    for (at, len) in f.place(done, n) {
                        let (first, skip) = (at / bs, (at % bs) as usize);
                        let mut b = alloc::vec![0u8; ((skip as u64 + len).div_ceil(bs) * bs) as usize];
                        dev.read_blocks(first, &mut b)?;
                        out.extend_from_slice(&b[skip..skip + len as usize]);
                    }
                    Ok::<Vec<u8>, crate::fs::FsError>(out)
                });
                let wrote = match data {
                    Some(Ok(d)) => storage.write_part(usb, &pending, done, &d),
                    _ => Err(crate::fs::FsError::Io),
                };
                match wrote {
                    Ok(()) if done + n >= f.len => match storage.finish_file(usb, pending) {
                        Ok(e) => {
                            kprintln!("recover: saved \"{}\" ({} bytes, {})", e.name, f.len, if f.deleted { "a deleted file" } else { "found by searching" });
                            if f.video {
                                r.saved.1 += 1;
                            } else {
                                r.saved.0 += 1;
                            }
                        }
                        Err(_) => r.failed += 1,
                    },
                    Ok(()) => r.copying = Some((f, pending, done + n)),
                    Err(e) => {
                        kprintln!("recover: couldn't copy \"{}\": {:?}", f.name, e);
                        let _ = storage.abort_file(usb, pending);
                        r.failed += 1;
                        if e == crate::fs::FsError::Full {
                            r.stop = true;
                        }
                    }
                }
            } else if !r.scan.found.is_empty() {
                let f = r.scan.found.remove(0);
                if r.folder.is_none() {
                    r.folder = storage.import_folder(usb, &format!("Recovered from {}", r.name)).ok();
                }
                let begun = match &r.folder {
                    Some(dir) => {
                        let existing: Vec<(String, u64)> = storage.names_in(usb, dir).unwrap_or_default();
                        let name = crate::library::unique_name(&existing, &f.name, u64::MAX).unwrap_or(f.name.clone());
                        storage.begin_file(usb, dir, &name, f.len)
                    }
                    None => Err(crate::fs::FsError::Io),
                };
                match begun {
                    Ok(p) => r.copying = Some((f, p, 0)),
                    Err(e) => {
                        kprintln!("recover: couldn't start copying \"{}\": {:?}", f.name, e);
                        r.failed += 1;
                        if e == crate::fs::FsError::Full {
                            r.stop = true;
                        }
                    }
                }
            } else if !r.scan.done {
                usb.with_drive(r.drive, |dev| r.scan.step(dev, 16 << 20));
                if usb.with_drive(r.drive, |_| ()).is_none() {
                    // The drive was unplugged.
                    r.stop = true;
                }
            } else {
                finished = true;
            }
        }
        if !finished {
            let (name, pct) = (r.name.clone(), r.scan.percent());
            let (photos, videos) = (r.scan.photos, r.scan.videos);
            let changed = !matches!(&self.dialog, Dialog::Recovering { pct: p, photos: ph, videos: v, .. } if *p == pct && *ph == photos && *v == videos);
            self.dialog = Dialog::Recovering { name, photos, videos, pct };
            return if changed { DiskAction::Redraw } else { DiskAction::None };
        }
        let r = self.recovery.take().unwrap();
        let (photos, videos) = r.saved;
        let mut lines = Vec::new();
        if photos + videos == 0 {
            lines.push(format!("No deleted photos or videos were found on {}.", r.name));
            lines.push(String::from("(Ones written over since can't come back.)"));
        } else {
            lines.push(format!("Found {} photo{} and {} video{} on {}.", photos, if photos == 1 { "" } else { "s" }, videos, if videos == 1 { "" } else { "s" }, r.name));
            if let Some(f) = &r.folder {
                lines.push(format!("They're in Photos, in \"{}\".", f.name));
            }
            lines.push(String::from("Some may be damaged, if part of them was written over."));
        }
        if r.failed > 0 {
            lines.push(format!("{} couldn't be copied (Solon storage may be full).", r.failed));
        }
        if r.stop && !r.scan.done {
            lines.push(String::from("(Stopped before the end of the drive.)"));
        }
        kprintln!("recover: finished: {} photos and {} videos saved, {} failed", photos, videos, r.failed);
        self.dialog = Dialog::Recovered(lines);
        DiskAction::Changed(String::from("Deleted photos looked for"))
    }

    /// One step of checking a drive's real size.
    fn size_step(&mut self, usb: &mut Usb) -> DiskAction {
        let Some(s) = self.sizing.as_mut() else { return DiskAction::None };
        let Some(verdict) = usb.with_drive_rw(s.drive, |dev| s.check.step(dev)) else {
            let s = self.sizing.take().unwrap();
            kprintln!("drivecheck: \"{}\" went away before the end", s.name);
            let text = format!("{} was unplugged, or stopped answering, before the check was over. If nobody unplugged it, that's a bad sign in itself. (Test marks may be left in its empty space: they do no harm.)", s.name);
            self.dialog = Dialog::Sized { lines: crate::docshell::wrap_lines(&text, TEXT_W, 6), fix: None };
            return DiskAction::Redraw;
        };
        let Some(verdict) = verdict else {
            let (stage, pct) = (s.check.stage(), s.check.percent());
            let changed = !matches!(&self.dialog, Dialog::Sizing { stage: st, pct: p, .. } if *st == stage && *p == pct);
            self.dialog = Dialog::Sizing { name: s.name.clone(), stage, pct };
            return if changed { DiskAction::Redraw } else { DiskAction::None };
        };
        let s = self.sizing.take().unwrap();
        usb.set_checking(s.drive, false);
        kprintln!("drivecheck: \"{}\": {:?}", s.name, verdict);
        let (text, fix) = verdict_text(&s.name, &verdict);
        self.dialog = Dialog::Sized { lines: text.iter().flat_map(|t| crate::docshell::wrap_lines(t, TEXT_W, 4)).collect(), fix: fix.map(|bytes| (s.drive, s.name.clone(), bytes)) };
        DiskAction::Redraw
    }

    /// The computer is about to be turned off or put into deep sleep: a check of a drive's
    /// real size ends here, with everything it wrote put back first.
    pub fn wind_up(&mut self, usb: &mut Usb) {
        let Some(mut s) = self.sizing.take() else { return };
        s.check.stop();
        let done = usb.with_drive_rw(s.drive, |dev| while s.check.step(dev).is_none() {});
        usb.set_checking(s.drive, false);
        kprintln!("drivecheck: ended early for \"{}\": {}", s.name, if done.is_some() { "everything put back" } else { "the drive is gone" });
        self.dialog = Dialog::None;
    }

    fn start(&mut self, op: Op, msg: &str) -> DiskAction {
        self.pending = Some(op);
        self.dialog = Dialog::Busy(String::from(msg));
        DiskAction::Redraw
    }

    /// Run the pending operation (called from the desktop's tick, after "Please wait" is shown).
    pub fn step(&mut self, storage: &mut Storage, usb: &mut Usb) -> Option<DiskAction> {
        if self.recovery.is_some() {
            return Some(self.recover_step(storage, usb));
        }
        if self.sizing.is_some() {
            return Some(self.size_step(usb));
        }
        if let Some(job) = &mut self.install {
            return Some(match job.step(storage, usb) {
                Ok(()) if job.finished() => {
                    let name = storage.disk_info(job.disk).map(|i| i.0).unwrap_or_default();
                    let failed = job.files_failed;
                    self.install = None;
                    self.dialog = Dialog::Installed(name);
                    if failed > 0 {
                        kprintln!("disks: {} file(s) couldn't be copied", failed);
                    }
                    self.refresh(storage, usb);
                    DiskAction::Changed(String::from("Solon is installed"))
                }
                Ok(()) => {
                    let (msg, pct) = job.progress();
                    let changed = !matches!(&self.dialog, Dialog::Progress(m, p) if *m == msg && *p == pct);
                    self.dialog = Dialog::Progress(msg, pct);
                    if changed {
                        DiskAction::Redraw
                    } else {
                        DiskAction::None
                    }
                }
                Err(e) => {
                    kprintln!("disks: install stopped: {}", e);
                    self.install = None;
                    self.dialog = Dialog::Message(format!("Installing stopped: {}. The disk needs installing again.", e));
                    self.refresh(storage, usb);
                    DiskAction::Redraw
                }
            });
        }
        let op = self.pending.take()?;
        let action = match op {
            Op::Setup(disk) => match storage.create_library(disk) {
                Ok(()) => {
                    kprintln!("disks: Solon storage created on disk {}", disk);
                    self.dialog = Dialog::Message(String::from("Solon storage is ready."));
                    DiskAction::Changed(String::from("Solon storage is ready"))
                }
                Err(e) => {
                    kprintln!("disks: setup failed: {:?}", e);
                    self.dialog = Dialog::Message(format!("Setup failed: {}", e.message()));
                    DiskAction::Redraw
                }
            },
            Op::Check(repair) => match storage.check(usb, repair) {
                Ok(rep) => {
                    kprintln!(
                        "disks: health check{}: {} files, {} folders, {} leaked bytes, {} unmarked, {} problems",
                        if repair { " + repair" } else { "" },
                        rep.files,
                        rep.folders,
                        rep.leaked_bytes,
                        rep.unmarked,
                        rep.problems.len()
                    );
                    let mut lines = Vec::from([format!(
                        "Checked {} file{} in {} folder{}.",
                        rep.files,
                        if rep.files == 1 { "" } else { "s" },
                        rep.folders,
                        if rep.folders == 1 { "" } else { "s" }
                    )]);
                    let fixable = rep.leaked_bytes > 0 || rep.unmarked > 0;
                    if rep.repaired && fixable {
                        lines.push(String::from("Repaired. Your storage is healthy again."));
                    } else if rep.healthy() {
                        lines.push(String::from("Everything looks good."));
                    }
                    if !rep.repaired {
                        if rep.leaked_bytes > 0 {
                            lines.push(format!("{} is marked as used but no file uses it.", human(rep.leaked_bytes)));
                        }
                        if rep.unmarked > 0 {
                            lines.push(format!("{} piece(s) of files aren't marked as used.", rep.unmarked));
                        }
                        if fixable {
                            lines.push(String::from("Repair fixes this without touching your photos."));
                        }
                    }
                    for p in rep.problems.iter().take(4) {
                        lines.push(p.clone());
                    }
                    self.dialog = Dialog::Report { lines, can_repair: fixable && !rep.repaired };
                    if repair {
                        DiskAction::Changed(String::from("Storage repaired"))
                    } else {
                        DiskAction::Redraw
                    }
                }
                Err(e) => {
                    self.dialog = Dialog::Message(format!("The check couldn't finish: {}", e.message()));
                    DiskAction::Redraw
                }
            },
            Op::Install(disk) => match Install::new(storage, usb, disk) {
                Ok(job) => {
                    self.install = Some(job);
                    return Some(DiskAction::Redraw);
                }
                Err(e) => {
                    self.dialog = Dialog::Message(String::from(e));
                    DiskAction::Redraw
                }
            },
            Op::FindUpdate(disk) => {
                let mut found = update::find(usb);
                // Prefer the newest.
                found.sort_by_key(|(c, _)| core::cmp::Reverse(c.build.time));
                match found.into_iter().next() {
                    Some((c, data)) => {
                        let cur = Build::current();
                        let same = c.build.id.trim_end_matches('+') == cur.id.trim_end_matches('+');
                        let older = !same && c.build.time < cur.time;
                        self.update_data = Some(data);
                        self.dialog = Dialog::UpdateConfirm { disk, label: c.label, build: c.build, older, same };
                    }
                    None => {
                        self.dialog = Dialog::Message(String::from("No Solon update found. Plug in a new Solon stick, or a USB drive with the Solon \"boot\" folder on it, and try again."));
                    }
                }
                DiskAction::Redraw
            }
            Op::Recover(drive) => {
                let name = self.views.iter().find(|v| v.usb == Some(drive)).map(|v| v.name.clone()).unwrap_or_else(|| String::from("the drive"));
                if storage.library.is_none() {
                    self.dialog = Dialog::Message(String::from("Set up Solon storage first: what's found is copied there."));
                    return Some(DiskAction::Redraw);
                }
                let Some((start, blocks)) = usb.recover_span(drive) else {
                    self.dialog = Dialog::Message(String::from("That drive isn't plugged in any more."));
                    return Some(DiskAction::Redraw);
                };
                let Some(scan) = usb.with_drive(drive, |dev| crate::recover::Scan::new(dev, start, blocks)) else { return Some(DiskAction::Redraw) };
                kprintln!("recover: looking on \"{}\"", name);
                self.dialog = Dialog::Recovering { name: name.clone(), photos: scan.photos, videos: scan.videos, pct: 0 };
                self.recovery = Some(Recovery { drive, name, scan, folder: None, copying: None, saved: (0, 0), failed: 0, stop: false });
                DiskAction::Redraw
            }
            Op::Size(drive) => {
                let name = self.views.iter().find(|v| v.usb == Some(drive)).map(|v| v.name.clone()).unwrap_or_else(|| String::from("the drive"));
                // A number no earlier check of this drive used: the date and time, and the clock's ticks.
                let nonce = (crate::rtc::fat_timestamp() as u64) << 32 | crate::interrupts::TICKS.load(core::sync::atomic::Ordering::Relaxed) & 0xFFFF_FFFF;
                let check = usb.check_span(drive).and_then(|(start, blocks)| usb.with_drive_rw(drive, |dev| crate::drivecheck::Check::new(dev, start, blocks, nonce)).unwrap_or(Err("Only USB drives and memory cards can be checked.")));
                match check {
                    Ok(check) => {
                        kprintln!("drivecheck: checking \"{}\"", name);
                        usb.set_checking(drive, true);
                        self.dialog = Dialog::Sizing { name: name.clone(), stage: check.stage(), pct: 0 };
                        self.sizing = Some(Sizing { drive, name, check });
                    }
                    Err(why) => {
                        kprintln!("drivecheck: \"{}\" can't be checked: {}", name, why);
                        self.dialog = Dialog::Message(String::from(why));
                    }
                }
                DiskAction::Redraw
            }
            Op::EraseTo(drive, bytes) => match usb.format_drive_within(drive, "USB DRIVE", Some(bytes)) {
                Ok(()) => {
                    self.dialog = Dialog::Message(format!("The drive is erased and set up at its real size, {}. It can be used like any other now. (Other computers may still show the size it says on its label.)", human(bytes)));
                    DiskAction::Changed(String::from("USB drive set up at its real size"))
                }
                Err(e) => {
                    kprintln!("disks: erase failed: {:?}", e);
                    self.dialog = Dialog::Message(format!("Erasing failed: {}", e.message()));
                    DiskAction::Redraw
                }
            },
            Op::Update(disk) => match self.update_data.take().map(|d| (update::kernel_build(&d), update::apply(storage, disk, &d))) {
                Some((new, Ok(()))) => {
                    self.dialog = Dialog::Updated(new.map(|b| b.label()).unwrap_or_default());
                    DiskAction::Changed(String::from("Solon is updated: restart to use it"))
                }
                Some((_, Err(e))) => {
                    kprintln!("update: failed: {}", e);
                    self.dialog = Dialog::Message(format!("Updating didn't work: {}. The old version is still in place.", e));
                    DiskAction::Redraw
                }
                None => DiskAction::Redraw,
            },
            Op::Erase(drive) => match usb.format_drive(drive, "USB DRIVE") {
                Ok(()) => {
                    self.dialog = Dialog::Message(String::from("The USB drive is erased and ready to use."));
                    DiskAction::Changed(String::from("USB drive erased"))
                }
                Err(e) => {
                    kprintln!("disks: erase failed: {:?}", e);
                    self.dialog = Dialog::Message(format!("Erasing failed: {}", e.message()));
                    DiskAction::Redraw
                }
            },
        };
        self.refresh(storage, usb);
        Some(action)
    }

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect, storage: &Storage, usb: &Usb) -> DiskAction {
        if let Some((_, lines, btns)) = self.dialog_parts() {
            let d = Self::dialog_rect(r, lines.len());
            for (k, b) in Self::dialog_buttons(d, &btns).iter().enumerate() {
                if b.contains(x, y) {
                    return self.dialog_choice(k);
                }
            }
            return DiskAction::None;
        }
        let has_lib = storage.library.is_some();
        for i in 0..self.views.len() {
            let k = self.card(r, i);
            let v = &self.views[i];
            let btns = Self::buttons(v, has_lib, self.from_stick, self.boot_internal);
            for ((b, _), br) in btns.iter().zip(Self::btn_rects(k, &btns)) {
                if !br.contains(x, y) {
                    continue;
                }
                self.dialog = match b {
                    Btn::Setup => Dialog::Setup { disk: v.internal.unwrap(), name: v.name.clone(), bytes: v.can_setup.unwrap_or(0) },
                    Btn::Check => {
                        return self.start(Op::Check(false), "Checking Solon storage...");
                    }
                    Btn::Erase => Dialog::Erase1 { drive: v.usb.unwrap(), name: v.name.clone(), bytes: v.bytes },
                    Btn::Recover => Dialog::Recover1 { drive: v.usb.unwrap(), name: v.name.clone() },
                    Btn::Size => Dialog::Size1 { drive: v.usb.unwrap(), name: v.name.clone() },
                    Btn::Update => {
                        let disk = v.internal.unwrap();
                        return self.start(Op::FindUpdate(disk), "Looking for a Solon update on USB drives...");
                    }
                    Btn::Install => {
                        let disk = v.internal.unwrap();
                        match install::blocker(storage, usb, disk) {
                            Some(why) => Dialog::Message(String::from(why)),
                            None => Dialog::Install1 { disk, name: v.name.clone(), bytes: v.bytes },
                        }
                    }
                };
                return DiskAction::Redraw;
            }
        }
        DiskAction::None
    }

    pub fn scroll_info(&self, r: Rect) -> Option<(Rect, i32, i32)> {
        if !matches!(self.dialog, Dialog::None) {
            return None;
        }
        let total: i32 = self.views.iter().map(|v| card_h(v) + 12).sum::<i32>() + 2 * PAD + self.banner_h();
        Some((r, (total - r.h).max(0), self.scroll))
    }
    pub fn set_scroll(&mut self, v: i32) {
        self.scroll = v.max(0);
    }

    pub fn on_wheel(&mut self, delta: i8, r: Rect) -> bool {
        let total: i32 = self.views.iter().map(|v| card_h(v) + 12).sum::<i32>() + 2 * PAD + self.banner_h();
        let max = (total - r.h).max(0);
        let old = self.scroll;
        self.scroll = (self.scroll + delta as i32 * 60).clamp(0, max);
        old != self.scroll
    }

    /// None = not handled (Esc closes the window when no dialog is open).
    pub fn on_key(&mut self, sc: u8) -> Option<DiskAction> {
        if sc & 0x80 != 0 {
            return Some(DiskAction::None);
        }
        match (&self.dialog, sc) {
            (Dialog::None, _) => None,
            (Dialog::Busy(_) | Dialog::Progress(..) | Dialog::Recovering { .. } | Dialog::Sizing { .. }, _) => Some(DiskAction::None),
            // Erasing needs a click, never just a key.
            (Dialog::Erase1 { .. } | Dialog::Erase2 { .. } | Dialog::Install1 { .. } | Dialog::Install2 { .. } | Dialog::Fix1 { .. } | Dialog::Sized { fix: Some(_), .. }, 0x1C) => Some(DiskAction::None),
            (_, 0x1C) => Some(self.dialog_choice(0)),
            (_, 0x01) => {
                self.dialog = Dialog::None;
                Some(DiskAction::Redraw)
            }
            _ => Some(DiskAction::None),
        }
    }
}
