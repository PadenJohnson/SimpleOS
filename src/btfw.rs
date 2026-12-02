//! Firmware for Bluetooth adapters that need it before they work: Intel's (every Intel
//! adapter since the 8260 in 2015: 8265, 9260, 9560, AX200, AX201, AX210, AX211...) start in a
//! bootloader and need their firmware sent; Realtek's (RTL8723, 8761, 8821, 8822, 8852...) run
//! from ROM but need a patch. Without it they don't answer, or answer wrongly.
//!
//! As Linux's btintel.c and btrtl.c do it:
//! - Intel: "read version" (0xfc05, with 0xff: new adapters answer in TLV form); in the
//!   bootloader (firmware variant 0x06, or image type 1), the firmware's name comes from the
//!   hardware variant and revisions (ibt-17-16-1.sfi; new ones from their CNVi and CNVr ids,
//!   ibt-0041-0041.sfi). It goes in "secure send" fragments (0xfc09, on the bulk endpoint while
//!   in the bootloader): the CSS header, public key and signature (RSA, or ECDSA where the
//!   adapter's secure boot engine says so), then the commands it holds, in pieces ending on
//!   4-byte boundaries. A vendor event says it arrived; "Intel reset" (0xfc01) with the boot
//!   address found among those commands starts it, and another vendor event says it's up. The
//!   device configuration (the .ddc file, 0xfc8b) follows if there is one.
//! - Realtek: "read local version" says which chip (by its LMP subversion and HCI revision)
//!   and "read ROM version" (0xfc6d) which revision of it; the patch for that revision is cut
//!   from the firmware file (the "Realtech" epatch format, or the newer "RTBTCore" one), the
//!   configuration file appended, and it all goes in 252-byte pieces (0xfc20).
//!
//! The files come from linux-firmware (tools/get-bt-firmware.sh puts them on the Solon stick,
//! in a "firmware" folder). This file only works out what to send; `usb.rs` sends it and finds
//! the files. It uses nothing but `alloc`, so `tools/bttest` checks it on the host.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// What the loader asks of the outside.
#[derive(Clone, Debug, PartialEq)]
pub enum FwAction {
    /// An HCI command, the usual way (control transfer).
    Command(Vec<u8>),
    /// An HCI command on the bulk OUT endpoint (Intel's bootloader takes 0xfc09 there).
    BulkCommand(Vec<u8>),
    /// A firmware file, by its path under linux-firmware ("intel/ibt-17-16-1.sfi"); answered
    /// with `on_file`.
    NeedFile(String),
    /// Finished: the adapter is ready for the usual start-up. Says what happened.
    Done(String),
    /// It can't be made to work. Says why.
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// Intel: waiting for the version; for boot parameters (old variants); for the .sfi;
    /// sending it; waiting for "download complete"; for "booted"; for the .ddc; sending it.
    IntelVersion,
    IntelBootParams,
    IntelSfi,
    IntelSending,
    IntelDownloaded,
    IntelBooting,
    IntelDdc,
    IntelDdcSending,
    /// Realtek: waiting for the local version, the ROM version, the files; sending.
    RtkVersion,
    RtkRom,
    RtkFw,
    RtkConfig,
    RtkSending,
    Finished,
}

pub struct Loader {
    step: Step,
    /// Intel: hardware variant, revisions (old form), the base name of its files, which
    /// secure boot engine (0 RSA, 1 ECDSA), the boot address.
    variant: u8,
    hw_rev: u8,
    fw_rev: u8,
    name: String,
    sbe: u8,
    boot_addr: u32,
    /// Realtek: the chip's files, its ROM version, the patch so far.
    rtk_fw: &'static str,
    rtk_cfg: &'static str,
    rom: u8,
    patch: Vec<u8>,
    /// Commands waiting to be sent one at a time (each waits for its Command Complete), with
    /// whether each goes on the bulk endpoint.
    queue: VecDeque<(Vec<u8>, bool)>,
    /// The opcode last sent (its Command Complete sends the next).
    waiting: Option<u16>,
    /// Milliseconds spent in this step (for timeouts).
    elapsed: u32,
    pub log: Vec<String>,
}

fn cmd(opcode: u16, params: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(3 + params.len());
    v.extend_from_slice(&opcode.to_le_bytes());
    v.push(params.len() as u8);
    v.extend_from_slice(params);
    v
}

fn le16(b: &[u8], p: usize) -> u16 {
    u16::from_le_bytes([b[p], b[p + 1]])
}
fn le32(b: &[u8], p: usize) -> u32 {
    u32::from_le_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]])
}

/// Whether an adapter (by its USB ids) needs this loader: Intel's always (its version says
/// whether firmware is needed), any other might be a Realtek chip (its version says).
pub fn wanted(vid: u16, _pid: u16) -> bool {
    vid == 0x8087 || matches!(vid, 0x0bda | 0x13d3 | 0x04ca | 0x0489 | 0x2357 | 0x0b05 | 0x2550 | 0x2c4e | 0x7392 | 0x2b89 | 0x35f5)
}

/// Realtek chips (USB): LMP subversion, HCI revision and version -> firmware and config files.
const RTK: [(u16, u16, u8, &str, &str); 10] = [
    (0x8723, 0xb, 6, "rtl_bt/rtl8723b_fw.bin", ""),
    (0x8723, 0xd, 8, "rtl_bt/rtl8723d_fw.bin", "rtl_bt/rtl8723d_config.bin"),
    (0x8821, 0xa, 6, "rtl_bt/rtl8821a_fw.bin", "rtl_bt/rtl8821a_config.bin"),
    (0x8821, 0xc, 8, "rtl_bt/rtl8821c_fw.bin", "rtl_bt/rtl8821c_config.bin"),
    (0x8761, 0xb, 0xa, "rtl_bt/rtl8761bu_fw.bin", "rtl_bt/rtl8761bu_config.bin"),
    (0x8822, 0xb, 7, "rtl_bt/rtl8822b_fw.bin", "rtl_bt/rtl8822b_config.bin"),
    (0x8822, 0xc, 0xa, "rtl_bt/rtl8822cu_fw.bin", "rtl_bt/rtl8822cu_config.bin"),
    (0x8852, 0xa, 0xb, "rtl_bt/rtl8852au_fw.bin", "rtl_bt/rtl8852au_config.bin"),
    (0x8852, 0xb, 0xb, "rtl_bt/rtl8852bu_fw.bin", "rtl_bt/rtl8852bu_config.bin"),
    (0x8852, 0xc, 0xc, "rtl_bt/rtl8852cu_fw.bin", "rtl_bt/rtl8852cu_config.bin"),
];

impl Loader {
    pub fn new(vid: u16) -> Loader {
        let step = if vid == 0x8087 { Step::IntelVersion } else { Step::RtkVersion };
        Loader { step, variant: 0, hw_rev: 0, fw_rev: 0, name: String::new(), sbe: 0, boot_addr: 0, rtk_fw: "", rtk_cfg: "", rom: 0, patch: Vec::new(), queue: VecDeque::new(), waiting: None, elapsed: 0, log: Vec::new() }
    }

    pub fn start(&mut self) -> Vec<FwAction> {
        match self.step {
            Step::IntelVersion => self.send(cmd(0xfc05, &[0xff]), false),
            _ => self.send(cmd(0x1001, &[]), false),
        }
    }

    /// Intel's bootloader sends its events on the bulk IN endpoint too.
    pub fn bulk_events(&self) -> bool {
        matches!(self.step, Step::IntelSending | Step::IntelDownloaded | Step::IntelBootParams | Step::IntelSfi)
    }

    #[allow(dead_code)] // (tools/bttest)
    pub fn finished(&self) -> bool {
        self.step == Step::Finished
    }

    fn send(&mut self, c: Vec<u8>, bulk: bool) -> Vec<FwAction> {
        self.waiting = Some(le16(&c, 0));
        self.elapsed = 0;
        vec_one(if bulk { FwAction::BulkCommand(c) } else { FwAction::Command(c) })
    }

    /// Send the next queued command, or None if the queue is empty.
    fn next(&mut self) -> Option<Vec<FwAction>> {
        let (c, bulk) = self.queue.pop_front()?;
        Some(self.send(c, bulk))
    }

    fn done(&mut self, why: String) -> Vec<FwAction> {
        self.step = Step::Finished;
        self.log.push(why.clone());
        vec_one(FwAction::Done(why))
    }

    fn fail(&mut self, why: String) -> Vec<FwAction> {
        self.step = Step::Finished;
        self.log.push(why.clone());
        vec_one(FwAction::Failed(why))
    }

    /// About every 10 ms: give up on a step that takes too long.
    pub fn tick(&mut self, ms: u32) -> Vec<FwAction> {
        if self.step == Step::Finished || matches!(self.step, Step::IntelSfi | Step::IntelDdc | Step::RtkFw | Step::RtkConfig) {
            return Vec::new();
        }
        self.elapsed += ms;
        let limit = if matches!(self.step, Step::IntelDownloaded | Step::IntelBooting) { 5000 } else { 3000 };
        if self.elapsed > limit {
            return self.fail(format!("the adapter stopped answering ({:?})", self.step));
        }
        Vec::new()
    }

    /// An HCI event from the adapter.
    pub fn on_event(&mut self, e: &[u8]) -> Vec<FwAction> {
        if e.len() < 2 || self.step == Step::Finished {
            return Vec::new();
        }
        match e[0] {
            0x0e if e.len() >= 6 => {
                let op = le16(e, 3);
                if Some(op) != self.waiting {
                    return Vec::new();
                }
                self.waiting = None;
                self.complete(op, &e[5..])
            }
            0x0f if e.len() >= 6 && e[2] != 0 && Some(le16(e, 4)) == self.waiting => self.fail(format!("command {:04x} refused (status {:#04x})", le16(e, 4), e[2])),
            // Intel's vendor events: 0x06 the firmware arrived, 0x02 it's running.
            0xff if e.len() >= 3 => match (self.step, e[2]) {
                (Step::IntelDownloaded, 0x06) | (Step::IntelSending, 0x06) => {
                    if e.len() >= 4 && e[3] != 0 {
                        return self.fail(format!("the adapter refused the firmware (result {:#04x})", e[3]));
                    }
                    self.queue.clear();
                    self.log.push(String::from("firmware sent"));
                    // Boot it: reset type 0, patch on, no DDC reload, boot option 1, the address.
                    let mut p = alloc::vec![0x00, 0x01, 0x00, 0x01];
                    p.extend_from_slice(&self.boot_addr.to_le_bytes());
                    self.step = Step::IntelBooting;
                    self.elapsed = 0;
                    self.waiting = None;
                    vec_one(FwAction::Command(cmd(0xfc01, &p)))
                }
                (Step::IntelBooting, 0x02) => {
                    self.log.push(String::from("the firmware is running"));
                    self.step = Step::IntelDdc;
                    vec_one(FwAction::NeedFile(format!("{}.ddc", self.name)))
                }
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    fn complete(&mut self, op: u16, r: &[u8]) -> Vec<FwAction> {
        if r.is_empty() {
            return self.fail(format!("command {:04x}: an empty answer", op));
        }
        match (self.step, op) {
            (Step::IntelVersion, 0xfc05) => {
                if r[0] != 0 {
                    return self.fail(format!("Intel read version failed (status {:#04x})", r[0]));
                }
                if r.len() == 10 && r[1] == 0x37 {
                    // The old form: platform, variant, revision, firmware variant, revision...
                    (self.variant, self.hw_rev, self.fw_rev) = (r[2], r[3], r[5]);
                    let fw_variant = r[4];
                    self.log.push(format!("Intel adapter: variant {:#04x}, revision {}, firmware variant {:#04x} revision {}", r[2], r[3], r[4], r[5]));
                    if fw_variant == 0x23 {
                        return self.done(String::from("its firmware is already running"));
                    }
                    if fw_variant != 0x06 {
                        return self.fail(format!("unexpected firmware variant {:#04x}", fw_variant));
                    }
                    match self.variant {
                        0x0b | 0x0c => {
                            self.step = Step::IntelBootParams;
                            self.send(cmd(0xfc0d, &[]), false)
                        }
                        0x11..=0x14 => {
                            self.name = format!("intel/ibt-{}-{}-{}", self.variant, self.hw_rev, self.fw_rev);
                            self.step = Step::IntelSfi;
                            vec_one(FwAction::NeedFile(format!("{}.sfi", self.name)))
                        }
                        v => self.fail(format!("an older Intel adapter (variant {:#04x}) that Solon can't load firmware into yet", v)),
                    }
                } else {
                    // The TLV form: type, length, value.
                    let (mut top_i, mut top_r, mut bt, mut img) = (0u32, 0u32, 0u32, 0u8);
                    let mut p = 1;
                    while p + 2 <= r.len() {
                        let (t, l) = (r[p], r[p + 1] as usize);
                        let v = &r[(p + 2).min(r.len())..(p + 2 + l).min(r.len())];
                        let u = |v: &[u8]| v.iter().take(4).enumerate().fold(0u32, |a, (k, b)| a | (*b as u32) << (8 * k));
                        match t {
                            0x10 => top_i = u(v),
                            0x11 => top_r = u(v),
                            0x12 => bt = u(v),
                            0x1c if l >= 1 => img = v[0],
                            0x2f if l >= 1 => self.sbe = v[0],
                            _ => {}
                        }
                        p += 2 + l;
                    }
                    self.variant = ((bt >> 16) & 0x3f) as u8;
                    self.log.push(format!("Intel adapter: CNVi {:#010x}, CNVr {:#010x}, variant {:#04x}, image type {}, secure boot {}", top_i, top_r, self.variant, img, if self.sbe == 1 { "ECDSA" } else { "RSA" }));
                    if img == 0x03 {
                        return self.done(String::from("its firmware is already running"));
                    }
                    if img != 0x01 {
                        return self.fail(format!("unexpected image type {}", img));
                    }
                    let pack = |top: u32| -> u16 {
                        let (ty, st) = (top & 0xfff, (top >> 24) & 0xf);
                        ((ty << 4 | st) as u16).swap_bytes()
                    };
                    self.name = format!("intel/ibt-{:04x}-{:04x}", pack(top_i), pack(top_r));
                    self.step = Step::IntelSfi;
                    vec_one(FwAction::NeedFile(format!("{}.sfi", self.name)))
                }
            }
            (Step::IntelBootParams, 0xfc0d) => {
                if r.len() < 6 || r[0] != 0 {
                    return self.fail(String::from("Intel boot parameters couldn't be read"));
                }
                self.name = format!("intel/ibt-{}-{}", self.variant, le16(r, 4));
                self.step = Step::IntelSfi;
                vec_one(FwAction::NeedFile(format!("{}.sfi", self.name)))
            }
            (Step::IntelSending, 0xfc09) => {
                if r[0] != 0 {
                    return self.fail(format!("a firmware piece was refused (status {:#04x})", r[0]));
                }
                match self.next() {
                    Some(a) => a,
                    None => {
                        // All sent: the adapter says when it has checked it.
                        self.step = Step::IntelDownloaded;
                        self.elapsed = 0;
                        Vec::new()
                    }
                }
            }
            (Step::IntelDdcSending, 0xfc8b) => match self.next() {
                Some(a) => a,
                None => self.done(String::from("Intel firmware loaded, with its device configuration")),
            },
            (Step::RtkVersion, 0x1001) => {
                if r.len() < 9 || r[0] != 0 {
                    return self.done(String::from("no version (left as it is)"));
                }
                let (hci_ver, hci_rev, manufacturer, subver) = (r[1], le16(r, 2), le16(r, 5), le16(r, 7));
                if manufacturer != 0x005d {
                    return self.done(format!("not a Realtek chip (manufacturer {:#06x})", manufacturer));
                }
                match RTK.iter().find(|c| c.0 == subver && c.1 == hci_rev && c.2 == hci_ver) {
                    Some(c) => {
                        self.log.push(format!("Realtek chip {:04x} (revision {:#x}, HCI version {})", subver, hci_rev, hci_ver));
                        (self.rtk_fw, self.rtk_cfg) = (c.3, c.4);
                        self.step = Step::RtkRom;
                        self.send(cmd(0xfc6d, &[]), false)
                    }
                    None => self.done(format!("Realtek chip {:04x} revision {:#x}: patched already, or one Solon doesn't know", subver, hci_rev)),
                }
            }
            (Step::RtkRom, 0xfc6d) => {
                self.rom = if r.len() >= 2 && r[0] == 0 { r[1] } else { 0 };
                self.step = Step::RtkFw;
                vec_one(FwAction::NeedFile(String::from(self.rtk_fw)))
            }
            (Step::RtkSending, 0xfc20) => {
                if r[0] != 0 {
                    return self.fail(format!("a patch piece was refused (status {:#04x})", r[0]));
                }
                match self.next() {
                    Some(a) => a,
                    None => self.done(String::from("Realtek patch loaded")),
                }
            }
            _ => Vec::new(),
        }
    }

    /// A firmware file asked for with NeedFile (None: not found).
    pub fn on_file(&mut self, name: &str, data: Option<Vec<u8>>) -> Vec<FwAction> {
        match self.step {
            Step::IntelSfi => match data {
                Some(fw) => self.intel_send(&fw),
                None => self.fail(format!("the firmware file {} isn't on the Solon stick", name)),
            },
            Step::IntelDdc => match data {
                Some(d) => {
                    let mut p = 0;
                    while p < d.len() {
                        let n = d[p] as usize + 1;
                        if p + n > d.len() {
                            break;
                        }
                        self.queue.push_back((cmd(0xfc8b, &d[p..p + n]), false));
                        p += n;
                    }
                    self.step = Step::IntelDdcSending;
                    match self.next() {
                        Some(a) => a,
                        None => self.done(String::from("Intel firmware loaded")),
                    }
                }
                None => self.done(String::from("Intel firmware loaded (no device configuration file)")),
            },
            Step::RtkFw => match data {
                Some(fw) => match rtk_patch(&fw, self.rom) {
                    Ok(p) => {
                        self.patch = p;
                        if self.rtk_cfg.is_empty() {
                            self.rtk_send()
                        } else {
                            self.step = Step::RtkConfig;
                            vec_one(FwAction::NeedFile(String::from(self.rtk_cfg)))
                        }
                    }
                    Err(e) => self.fail(format!("{}: {}", name, e)),
                },
                None => self.fail(format!("the patch file {} isn't on the Solon stick", name)),
            },
            Step::RtkConfig => {
                if let Some(c) = data {
                    self.patch.extend_from_slice(&c);
                }
                self.rtk_send()
            }
            _ => Vec::new(),
        }
    }

    /// Intel: the firmware's headers and commands as secure-send fragments.
    fn intel_send(&mut self, fw: &[u8]) -> Vec<FwAction> {
        const RSA: usize = 644;
        const ECDSA: usize = 320;
        if fw.len() < RSA + 4 || le32(fw, 8) != 0x0001_0000 {
            return self.fail(String::from("the firmware file isn't one Solon understands (CSS header)"));
        }
        let mut frags: Vec<(u8, &[u8])> = Vec::new();
        let payload = if self.variant >= 0x17 {
            if fw.len() < RSA + ECDSA || fw[RSA] != 0x06 || le32(fw, RSA + 8) != 0x0002_0000 {
                return self.fail(String::from("the firmware file has no ECDSA header"));
            }
            if self.sbe == 1 {
                frags.extend([(0x00, &fw[RSA..RSA + 128]), (0x03, &fw[RSA + 128..RSA + 224]), (0x02, &fw[RSA + 224..RSA + 320])]);
            } else {
                frags.extend([(0x00, &fw[..128]), (0x03, &fw[128..384]), (0x02, &fw[388..644])]);
            }
            RSA + ECDSA
        } else {
            frags.extend([(0x00, &fw[..128]), (0x03, &fw[128..384]), (0x02, &fw[388..644])]);
            RSA
        };
        // The commands, sent in pieces that end on a 4-byte boundary; Write Boot Params
        // (0xfc0e) among them holds the boot address.
        let mut at = payload;
        let mut len = 0;
        while at + len + 3 <= fw.len() {
            let c = at + len;
            let (op, plen) = (le16(fw, c), fw[c + 2] as usize);
            if op == 0xfc0e && c + 7 <= fw.len() {
                self.boot_addr = le32(fw, c + 3);
            }
            len += 3 + plen;
            if len % 4 == 0 {
                frags.push((0x01, &fw[at..(at + len).min(fw.len())]));
                at += len;
                len = 0;
            }
        }
        // Each fragment in secure-send commands of up to 252 bytes.
        let mut queue = VecDeque::new();
        for (kind, data) in frags {
            for piece in data.chunks(252) {
                let mut p = Vec::with_capacity(piece.len() + 1);
                p.push(kind);
                p.extend_from_slice(piece);
                queue.push_back((cmd(0xfc09, &p), true));
            }
        }
        self.log.push(format!("{}.sfi: {} bytes in {} pieces, boot address {:#010x}", self.name, fw.len(), queue.len(), self.boot_addr));
        self.queue = queue;
        self.step = Step::IntelSending;
        self.next().unwrap_or_default()
    }

    /// Realtek: the patch in 252-byte pieces, numbered (0x80 on the last).
    fn rtk_send(&mut self) -> Vec<FwAction> {
        let n = self.patch.len().div_ceil(252);
        let mut queue = VecDeque::new();
        for (i, piece) in self.patch.chunks(252).enumerate() {
            let mut index = i as u32;
            if index > 0x7f {
                index = (index & 0x7f) + 1;
            }
            if i + 1 == n {
                index |= 0x80;
            }
            let mut p = Vec::with_capacity(piece.len() + 1);
            p.push(index as u8);
            p.extend_from_slice(piece);
            queue.push_back((cmd(0xfc20, &p), false));
        }
        self.log.push(format!("Realtek patch for ROM version {}: {} bytes in {} pieces", self.rom, self.patch.len(), n));
        self.queue = queue;
        self.step = Step::RtkSending;
        self.next().unwrap_or_default()
    }
}

fn vec_one(a: FwAction) -> Vec<FwAction> {
    let mut v = Vec::with_capacity(1);
    v.push(a);
    v
}

/// The patch for ROM version `rom` from a Realtek firmware file (epatch v1 "Realtech" or v2
/// "RTBTCore").
pub fn rtk_patch(fw: &[u8], rom: u8) -> Result<Vec<u8>, &'static str> {
    if fw.len() >= 14 && &fw[..8] == b"Realtech" {
        // Version 1: the extension section at the end must be there.
        if fw.len() < 18 || fw[fw.len() - 4..] != [0x51, 0x04, 0xfd, 0x77] {
            return Err("no extension section");
        }
        let n = le16(fw, 12) as usize;
        let ids = 14;
        let lens = ids + 2 * n;
        let offs = lens + 2 * n;
        if offs + 4 * n > fw.len() {
            return Err("damaged patch table");
        }
        for i in 0..n {
            if le16(fw, ids + 2 * i) as u32 == rom as u32 + 1 {
                let len = le16(fw, lens + 2 * i) as usize;
                let off = le32(fw, offs + 4 * i) as usize;
                if len < 4 || off + len > fw.len() {
                    return Err("damaged patch");
                }
                let mut p = Vec::with_capacity(len);
                p.extend_from_slice(&fw[off..off + len - 4]);
                p.extend_from_slice(&fw[8..12]); // the firmware version last
                return Ok(p);
            }
        }
        return Err("no patch for this chip's ROM version");
    }
    if fw.len() >= 20 && &fw[..8] == b"RTBTCore" {
        // Version 2: sections of subsections; those for this ROM version, by priority.
        let sections = le32(fw, 16) as usize;
        let mut picked: Vec<(u8, &[u8])> = Vec::new();
        let mut p = 20;
        for _ in 0..sections {
            if p + 8 > fw.len() {
                break;
            }
            let (op, len) = (le32(fw, p), le32(fw, p + 4) as usize);
            let data = &fw[(p + 8).min(fw.len())..(p + 8 + len).min(fw.len())];
            if matches!(op, 0x0101_0000 | 0x0202_0000) && data.len() >= 4 {
                let subs = le16(data, 0) as usize;
                let mut q = 4;
                for _ in 0..subs {
                    if q + 8 > data.len() {
                        break;
                    }
                    let (eco, prio, slen) = (data[q], data[q + 1], le32(data, q + 4) as usize);
                    if eco as u32 == rom as u32 + 1 {
                        picked.push((prio, &data[(q + 8).min(data.len())..(q + 8 + slen).min(data.len())]));
                    }
                    q += 8 + slen;
                }
            }
            p += 8 + len;
        }
        if picked.is_empty() {
            return Err("no patch for this chip's ROM version");
        }
        picked.sort_by_key(|s| s.0);
        let mut out = Vec::new();
        for (_, d) in picked {
            out.extend_from_slice(d);
        }
        return Ok(out);
    }
    Err("not a Realtek patch file")
}
