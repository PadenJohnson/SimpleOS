//! Bluetooth keyboards and mice (classic Bluetooth, "BR/EDR"), through the laptop's USB
//! Bluetooth adapter (or a USB dongle).
//!
//! The adapter speaks HCI: commands go to it, events come back. Solon resets it, makes it
//! findable to devices it already knows, and on request looks for new ones (an inquiry), pairs
//! with one (Secure Simple Pairing: the adapter does the cryptography; Solon answers its
//! questions, and shows the number to type on a keyboard), keeps the key the pairing makes, and
//! opens the device's two HID channels over L2CAP (control on PSM 17, reports on PSM 19). The
//! device is put in "boot protocol", the simple fixed reports every Bluetooth keyboard and
//! mouse must support, so nothing more needs asking. Known devices reconnect by themselves
//! when switched on.
//!
//! This file is only the protocol (bytes in, bytes out); `usb.rs` moves the bytes. It uses
//! nothing but `alloc`, so `tools/bttest` runs it against a pretend adapter on the host.
//! Not yet: Bluetooth Low Energy devices (most newer mice), sound, adapters that need
//! firmware loaded first (Intel's since 2017, most Realtek ones).

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

pub type Addr = [u8; 6];

/// What the stack asks of the outside.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// An HCI command packet (opcode, length, parameters).
    Command(Vec<u8>),
    /// An ACL data packet (handle and flags, length, data).
    Acl(Vec<u8>),
    /// Keyboard report (boot format: modifiers, 0, six keys).
    Keys([u8; 8]),
    /// Mouse movement: buttons, x, y, wheel.
    Mouse(u8, i32, i32, i8),
    /// The paired devices changed: save this (Bluetooth.txt).
    Save(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Known {
    pub addr: Addr,
    pub name: String,
    pub key: [u8; 16],
    /// Class of device (keyboard, mouse...).
    pub class: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub addr: Addr,
    pub name: String,
    pub class: u32,
    pub scan_mode: u8,
    pub clock: u16,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Chan {
    /// Our channel ID and the device's.
    ours: u16,
    theirs: u16,
    psm: u16,
    /// Both sides configured.
    we_done: bool,
    they_done: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Conn {
    handle: u16,
    addr: Addr,
    chans: Vec<Chan>,
    /// Reassembling an L2CAP frame split over several ACL packets.
    partial: Vec<u8>,
    booted: bool,
}

/// How things stand, for Settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub ready: bool,
    pub problem: Option<String>,
    pub adapter: String,
    pub searching: bool,
    pub found: Vec<Found>,
    pub known: Vec<(Addr, String, bool)>,
    /// Pairing: with whom, and a number to type on the keyboard (then Enter).
    pub pairing: Option<(Addr, Option<u32>)>,
    pub message: Option<String>,
}

pub struct Stack {
    pub status: Status,
    known: Vec<Known>,
    conns: Vec<Conn>,
    /// Init commands still to send, and the one waiting for its answer.
    init: Vec<Vec<u8>>,
    waiting: Option<u16>,
    next_cid: u16,
    next_id: u8,
    /// Addresses being connected to (so a new connection knows it was asked for).
    pairing_with: Option<Addr>,
}

fn cmd(ogf: u16, ocf: u16, params: &[u8]) -> Vec<u8> {
    let op = ogf << 10 | ocf;
    let mut v = vec![op as u8, (op >> 8) as u8, params.len() as u8];
    v.extend_from_slice(params);
    v
}

fn le16(b: &[u8], p: usize) -> u16 {
    u16::from_le_bytes([b[p], b[p + 1]])
}

pub fn addr_text(a: &Addr) -> String {
    format!("{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}", a[5], a[4], a[3], a[2], a[1], a[0])
}

fn parse_addr(s: &str) -> Option<Addr> {
    let p: Vec<u8> = s.split(':').filter_map(|h| u8::from_str_radix(h, 16).ok()).collect();
    (p.len() == 6).then(|| [p[5], p[4], p[3], p[2], p[1], p[0]])
}

/// "Keyboard", "Mouse"... from a class of device.
pub fn kind(class: u32) -> &'static str {
    match (class >> 8) & 0x1F {
        0x05 => match (class >> 6) & 3 {
            1 => "Keyboard",
            2 => "Mouse",
            3 => "Keyboard and mouse",
            _ => "Input device",
        },
        0x04 => "Headphones or speaker",
        0x02 => "Phone",
        0x01 => "Computer",
        _ => "Device",
    }
}

impl Stack {
    pub fn new(saved: Option<&str>) -> Stack {
        let mut known = Vec::new();
        for l in saved.unwrap_or("").lines() {
            let f: Vec<&str> = l.splitn(4, '|').collect();
            if f.len() < 4 {
                continue;
            }
            let (Some(addr), Ok(class)) = (parse_addr(f[0]), u32::from_str_radix(f[1], 16)) else { continue };
            let k: Vec<u8> = (0..16).filter_map(|i| f[2].get(i * 2..i * 2 + 2).and_then(|h| u8::from_str_radix(h, 16).ok())).collect();
            let Ok(key) = <[u8; 16]>::try_from(k.as_slice()) else { continue };
            known.push(Known { addr, name: String::from(f[3]), key, class });
        }
        let mut s = Stack {
            status: Status::default(),
            known,
            conns: Vec::new(),
            init: Vec::new(),
            waiting: None,
            next_cid: 0x40,
            next_id: 1,
            pairing_with: None,
        };
        s.refresh_known();
        s
    }

    /// The paired devices as saved (read after the adapter started).
    pub fn load(&mut self, saved: &str) {
        self.known = Stack::new(Some(saved)).known;
        self.refresh_known();
    }

    fn save_text(&self) -> String {
        self.known.iter().map(|k| format!("{}|{:06X}|{}|{}\n", addr_text(&k.addr), k.class, k.key.iter().map(|b| format!("{:02X}", b)).collect::<String>(), k.name)).collect()
    }

    fn refresh_known(&mut self) {
        self.status.known = self.known.iter().map(|k| (k.addr, k.name.clone(), self.conns.iter().any(|c| c.addr == k.addr && c.booted))).collect();
    }

    /// Start: reset the adapter and set it up. Returns the first command.
    pub fn start(&mut self) -> Vec<Action> {
        let mut name = [0u8; 248];
        name[..5].copy_from_slice(b"Solon");
        self.init = vec![
            cmd(3, 0x03, &[]),                                     // Reset
            cmd(4, 0x01, &[]),                                     // Read Local Version
            cmd(4, 0x09, &[]),                                     // Read BD_ADDR
            cmd(3, 0x01, &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x3F]), // Set Event Mask: all classic events
            cmd(3, 0x56, &[1]),                                    // Simple Pairing Mode: on
            cmd(3, 0x45, &[2]),                                    // Inquiry Mode: extended
            cmd(3, 0x24, &[0x0C, 0x01, 0x00]),                     // Class: computer, laptop
            cmd(3, 0x13, &name),                                   // Local Name
            cmd(3, 0x1A, &[2]),                                    // Scan Enable: page scan (known devices may connect)
        ];
        self.init.reverse();
        self.next_init()
    }

    fn next_init(&mut self) -> Vec<Action> {
        match self.init.pop() {
            Some(c) => {
                self.waiting = Some(le16(&c, 0));
                vec![Action::Command(c)]
            }
            None => {
                self.waiting = None;
                if !self.status.ready {
                    self.status.ready = true;
                }
                Vec::new()
            }
        }
    }

    /// Look for devices nearby (about 10 seconds).
    pub fn search(&mut self) -> Vec<Action> {
        if !self.status.ready || self.status.searching {
            return Vec::new();
        }
        self.status.searching = true;
        self.status.found.clear();
        self.status.message = None;
        vec![Action::Command(cmd(1, 0x01, &[0x33, 0x8B, 0x9E, 8, 0]))]
    }

    /// Pair with a device found by `search`.
    pub fn pair(&mut self, addr: Addr) -> Vec<Action> {
        let Some(f) = self.status.found.iter().find(|f| f.addr == addr).cloned() else { return Vec::new() };
        let mut out = Vec::new();
        if self.status.searching {
            out.push(Action::Command(cmd(1, 0x02, &[]))); // Inquiry Cancel
            self.status.searching = false;
        }
        self.pairing_with = Some(addr);
        self.status.pairing = Some((addr, None));
        self.status.message = Some(format!("Connecting to {}...", f.name));
        let mut p = addr.to_vec();
        p.extend_from_slice(&0xCC18u16.to_le_bytes()); // DM1..DH5
        p.push(f.scan_mode);
        p.push(0);
        p.extend_from_slice(&(f.clock | 0x8000).to_le_bytes());
        p.push(1); // allow role switch
        out.push(Action::Command(cmd(1, 0x05, &p)));
        out
    }

    /// Forget a paired device (and disconnect it).
    pub fn forget(&mut self, addr: Addr) -> Vec<Action> {
        let mut out = Vec::new();
        if let Some(c) = self.conns.iter().find(|c| c.addr == addr) {
            let h = c.handle.to_le_bytes();
            out.push(Action::Command(cmd(1, 0x06, &[h[0], h[1], 0x13])));
        }
        self.known.retain(|k| k.addr != addr);
        self.refresh_known();
        out.push(Action::Save(self.save_text()));
        out
    }

    fn name_of(&self, addr: &Addr) -> String {
        self.known.iter().find(|k| &k.addr == addr).map(|k| k.name.clone()).or_else(|| self.status.found.iter().find(|f| &f.addr == addr).map(|f| f.name.clone())).unwrap_or_else(|| addr_text(addr))
    }

    fn found(&mut self, addr: Addr, scan_mode: u8, class: u32, clock: u16, name: Option<String>) {
        match self.status.found.iter_mut().find(|f| f.addr == addr) {
            Some(f) => {
                if let Some(n) = name {
                    f.name = n;
                }
            }
            None => self.status.found.push(Found { addr, name: name.unwrap_or_else(|| addr_text(&addr)), class, scan_mode, clock }),
        }
    }

    /// An HCI event from the adapter.
    pub fn on_event(&mut self, e: &[u8]) -> Vec<Action> {
        if e.len() < 2 {
            return Vec::new();
        }
        let (code, p) = (e[0], &e[2..e.len().min(2 + e[1] as usize)]);
        let mut out = Vec::new();
        match code {
            // Command Complete / Command Status.
            0x0E | 0x0F => {
                let (op, status) = if code == 0x0E { (le16(p, 1), p.get(3).copied().unwrap_or(0)) } else { (le16(p, 2), p[0]) };
                if op == 0x1001 && p.len() >= 12 {
                    let maker = le16(p, 8);
                    self.status.adapter = String::from(match maker {
                        2 => "Intel",
                        15 => "Broadcom",
                        29 => "Qualcomm",
                        93 => "Realtek",
                        10 => "CSR",
                        _ => "",
                    });
                }
                if op == 0x0401 && status != 0 {
                    self.status.searching = false;
                    self.status.message = Some(format!("Couldn't search ({:#x})", status));
                }
                if op == 0x0405 && status != 0 {
                    self.status.pairing = None;
                    self.status.message = Some(format!("Couldn't connect ({:#x})", status));
                }
                if Some(op) == self.waiting {
                    if status != 0 && op == 0x0C03 {
                        self.status.problem = Some(format!("The Bluetooth adapter didn't start ({:#x}); it may need firmware Solon doesn't have", status));
                        self.init.clear();
                        self.waiting = None;
                        return out;
                    }
                    out.extend(self.next_init());
                }
            }
            // Inquiry results: plain, with RSSI, extended (with the name).
            0x02 | 0x22 | 0x2F => {
                // (Several devices in one plain result come as arrays per field: rare; the
                // first is taken.)
                let n = (p.first().copied().unwrap_or(0) as usize).min(1);
                for k in 0..n {
                    let at = 1 + k * if code == 0x02 { 14 } else { 14 };
                    let Some(r) = p.get(at..at + 14) else { break };
                    let addr: Addr = r[0..6].try_into().unwrap();
                    let (scan_mode, class, clock) = if code == 0x02 { (r[6], u32::from_le_bytes([r[9], r[10], r[11], 0]), le16(r, 12)) } else { (r[6], u32::from_le_bytes([r[8], r[9], r[10], 0]), le16(r, 11)) };
                    let mut name = None;
                    if code == 0x2F {
                        // Extended inquiry data: length, type, value; 0x08/0x09 = the name.
                        let mut q = 15;
                        while q < p.len() {
                            let l = p[q] as usize;
                            if l == 0 || q + 1 + l > p.len() {
                                break;
                            }
                            if matches!(p[q + 1], 0x08 | 0x09) {
                                name = Some(String::from_utf8_lossy(&p[q + 2..q + 1 + l]).into_owned());
                            }
                            q += 1 + l;
                        }
                    }
                    let had = self.status.found.iter().any(|f| f.addr == addr);
                    self.found(addr, scan_mode, class, clock, name.clone());
                    if name.is_none() && !had {
                        // Ask its name.
                        let mut q = addr.to_vec();
                        q.push(scan_mode);
                        q.push(0);
                        q.extend_from_slice(&(clock | 0x8000).to_le_bytes());
                        out.push(Action::Command(cmd(1, 0x19, &q)));
                    }
                }
            }
            // Inquiry Complete.
            0x01 => {
                self.status.searching = false;
                if self.status.found.is_empty() {
                    self.status.message = Some(String::from("Nothing found: put the keyboard or mouse in pairing mode and search again"));
                }
            }
            // Remote Name Request Complete.
            0x07 if p.len() >= 7 && p[0] == 0 => {
                let addr: Addr = p[1..7].try_into().unwrap();
                let name: Vec<u8> = p[7..].iter().copied().take_while(|&b| b != 0).collect();
                if let Some(f) = self.status.found.iter_mut().find(|f| f.addr == addr) {
                    f.name = String::from_utf8_lossy(&name).into_owned();
                }
            }
            // Connection Request: a known device switching on.
            0x04 if p.len() >= 10 => {
                let addr: Addr = p[0..6].try_into().unwrap();
                let mut q = addr.to_vec();
                if self.known.iter().any(|k| k.addr == addr) || self.pairing_with == Some(addr) {
                    q.push(0x00); // accept, as the central
                    out.push(Action::Command(cmd(1, 0x09, &q)));
                } else {
                    q.push(0x0F); // reject: unknown device
                    out.push(Action::Command(cmd(1, 0x0A, &q)));
                }
            }
            // Connection Complete.
            0x03 if p.len() >= 11 => {
                let addr: Addr = p[3..9].try_into().unwrap();
                if p[0] != 0 {
                    if self.pairing_with == Some(addr) {
                        self.pairing_with = None;
                        self.status.pairing = None;
                        self.status.message = Some(format!("Couldn't connect to {} ({:#x})", self.name_of(&addr), p[0]));
                    }
                    return out;
                }
                let handle = le16(p, 1) & 0xFFF;
                self.conns.retain(|c| c.addr != addr);
                self.conns.push(Conn { handle, addr, chans: Vec::new(), partial: Vec::new(), booted: false });
                // We asked for it: pair (or use the key we have). A device that connected to
                // us does that itself.
                if self.pairing_with == Some(addr) {
                    let h = handle.to_le_bytes();
                    out.push(Action::Command(cmd(1, 0x11, &h))); // Authentication Requested
                }
            }
            // Link Key Request: the key we keep, if any.
            0x17 if p.len() >= 6 => {
                let addr: Addr = p[0..6].try_into().unwrap();
                match self.known.iter().find(|k| k.addr == addr) {
                    Some(k) if self.pairing_with != Some(addr) => {
                        let mut q = addr.to_vec();
                        q.extend_from_slice(&k.key);
                        out.push(Action::Command(cmd(1, 0x0B, &q)));
                    }
                    _ => out.push(Action::Command(cmd(1, 0x0C, &addr))),
                }
            }
            // IO Capability Request: Solon shows a number and can say yes or no.
            0x31 if p.len() >= 6 => {
                let mut q = p[0..6].to_vec();
                q.extend_from_slice(&[0x01, 0x00, 0x04]); // DisplayYesNo, no OOB, general bonding
                out.push(Action::Command(cmd(1, 0x2B, &q)));
            }
            // User Confirmation Request (just works, or a number both show): yes.
            0x33 if p.len() >= 6 => out.push(Action::Command(cmd(1, 0x2C, &p[0..6]))),
            // User Passkey Notification: show the number to type on the keyboard.
            0x3B if p.len() >= 10 => {
                let addr: Addr = p[0..6].try_into().unwrap();
                let n = u32::from_le_bytes([p[6], p[7], p[8], p[9]]);
                self.status.pairing = Some((addr, Some(n)));
                self.status.message = Some(format!("On {}, type {:06} and press Enter", self.name_of(&addr), n));
            }
            // Link Key Notification: the pairing's key, kept.
            0x18 if p.len() >= 22 => {
                let addr: Addr = p[0..6].try_into().unwrap();
                let key: [u8; 16] = p[6..22].try_into().unwrap();
                let name = self.name_of(&addr);
                let class = self.status.found.iter().find(|f| f.addr == addr).map(|f| f.class).or(self.known.iter().find(|k| k.addr == addr).map(|k| k.class)).unwrap_or(0);
                self.known.retain(|k| k.addr != addr);
                self.known.push(Known { addr, name, key, class });
                self.refresh_known();
                out.push(Action::Save(self.save_text()));
            }
            // Authentication Complete: encrypt, then open the HID channels.
            0x06 if p.len() >= 3 => {
                let handle = le16(p, 1) & 0xFFF;
                let Some(c) = self.conns.iter().find(|c| c.handle == handle) else { return out };
                let addr = c.addr;
                if p[0] != 0 {
                    self.status.pairing = None;
                    self.pairing_with = None;
                    self.status.message = Some(format!("Pairing with {} didn't work ({:#x})", self.name_of(&addr), p[0]));
                    return out;
                }
                let h = handle.to_le_bytes();
                out.push(Action::Command(cmd(1, 0x13, &[h[0], h[1], 1])));
            }
            // Encryption Change: on; we asked for the connection, so we open the channels.
            0x08 if p.len() >= 4 => {
                let handle = le16(p, 1) & 0xFFF;
                let Some(c) = self.conns.iter().find(|c| c.handle == handle) else { return out };
                if p[0] == 0 && p[3] != 0 && self.pairing_with == Some(c.addr) {
                    out.extend(self.open_channel(handle, 0x11));
                }
            }
            // Disconnection Complete.
            0x05 if p.len() >= 3 => {
                let handle = le16(p, 1) & 0xFFF;
                if let Some(c) = self.conns.iter().find(|c| c.handle == handle) {
                    if self.pairing_with == Some(c.addr) {
                        self.pairing_with = None;
                        self.status.pairing = None;
                    }
                }
                self.conns.retain(|c| c.handle != handle);
                self.refresh_known();
            }
            _ => {}
        }
        out
    }

    fn sig(&mut self, handle: u16, code: u8, id: u8, data: &[u8]) -> Action {
        let mut l2 = Vec::new();
        l2.extend_from_slice(&((data.len() + 4) as u16).to_le_bytes());
        l2.extend_from_slice(&1u16.to_le_bytes()); // signalling channel
        l2.push(code);
        l2.push(id);
        l2.extend_from_slice(&(data.len() as u16).to_le_bytes());
        l2.extend_from_slice(data);
        acl(handle, &l2)
    }

    fn open_channel(&mut self, handle: u16, psm: u16) -> Vec<Action> {
        let cid = self.next_cid;
        self.next_cid += 1;
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        if let Some(c) = self.conns.iter_mut().find(|c| c.handle == handle) {
            c.chans.push(Chan { ours: cid, theirs: 0, psm, ..Chan::default() });
        }
        let mut d = psm.to_le_bytes().to_vec();
        d.extend_from_slice(&cid.to_le_bytes());
        vec![self.sig(handle, 0x02, id, &d)]
    }

    fn configure(&mut self, handle: u16, theirs: u16) -> Action {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let mut d = theirs.to_le_bytes().to_vec();
        d.extend_from_slice(&[0, 0, 0x01, 0x02, 0xA0, 0x02]); // flags; MTU 672
        self.sig(handle, 0x04, id, &d)
    }

    /// An ACL data packet from the adapter.
    pub fn on_acl(&mut self, a: &[u8]) -> Vec<Action> {
        if a.len() < 4 {
            return Vec::new();
        }
        let handle = le16(a, 0) & 0xFFF;
        let pb = (le16(a, 0) >> 12) & 3;
        let data = &a[4..a.len().min(4 + le16(a, 2) as usize)];
        let Some(c) = self.conns.iter_mut().find(|c| c.handle == handle) else { return Vec::new() };
        if pb == 1 {
            c.partial.extend_from_slice(data);
        } else {
            c.partial = data.to_vec();
        }
        if c.partial.len() < 4 || c.partial.len() < 4 + le16(&c.partial, 0) as usize {
            return Vec::new();
        }
        let frame = core::mem::take(&mut c.partial);
        let cid = le16(&frame, 2);
        let payload = &frame[4..4 + le16(&frame, 0) as usize];
        if cid == 1 {
            return self.on_signal(handle, payload);
        }
        self.on_channel(handle, cid, payload)
    }

    fn on_signal(&mut self, handle: u16, mut s: &[u8]) -> Vec<Action> {
        let mut out = Vec::new();
        while s.len() >= 4 {
            let (code, id, len) = (s[0], s[1], le16(s, 2) as usize);
            let d = &s[4..(4 + len).min(s.len())];
            match code {
                // Connection Request: the device opens a channel to us (it reconnected).
                0x02 if d.len() >= 4 => {
                    let (psm, theirs) = (le16(d, 0), le16(d, 2));
                    let ok = psm == 0x11 || psm == 0x13;
                    let ours = self.next_cid;
                    self.next_cid += 1;
                    if ok {
                        if let Some(c) = self.conns.iter_mut().find(|c| c.handle == handle) {
                            c.chans.retain(|ch| ch.psm != psm);
                            c.chans.push(Chan { ours, theirs, psm, ..Chan::default() });
                        }
                    }
                    let mut r = ours.to_le_bytes().to_vec();
                    r.extend_from_slice(&theirs.to_le_bytes());
                    r.extend_from_slice(&(if ok { 0u16 } else { 2 }).to_le_bytes()); // success / PSM not supported
                    r.extend_from_slice(&0u16.to_le_bytes());
                    out.push(self.sig(handle, 0x03, id, &r));
                    if ok {
                        out.push(self.configure(handle, theirs));
                    }
                }
                // Connection Response to ours.
                0x03 if d.len() >= 8 => {
                    let (theirs, ours, result) = (le16(d, 0), le16(d, 2), le16(d, 4));
                    if result == 0 {
                        if let Some(ch) = self.conns.iter_mut().find(|c| c.handle == handle).and_then(|c| c.chans.iter_mut().find(|ch| ch.ours == ours)) {
                            ch.theirs = theirs;
                        }
                        out.push(self.configure(handle, theirs));
                    } else if result != 1 {
                        self.status.message = Some(format!("The device refused a channel ({:#x})", result));
                    }
                }
                // Configuration Request: accept as asked.
                0x04 if d.len() >= 4 => {
                    let ours = le16(d, 0);
                    let mut theirs = 0;
                    if let Some(ch) = self.conns.iter_mut().find(|c| c.handle == handle).and_then(|c| c.chans.iter_mut().find(|ch| ch.ours == ours)) {
                        ch.they_done = true;
                        theirs = ch.theirs;
                    }
                    let mut r = theirs.to_le_bytes().to_vec();
                    r.extend_from_slice(&[0, 0, 0, 0]); // flags, success
                    out.push(self.sig(handle, 0x05, id, &r));
                    out.extend(self.channel_ready(handle, ours));
                }
                // Configuration Response to ours.
                0x05 if d.len() >= 6 => {
                    let ours = le16(d, 0);
                    if let Some(ch) = self.conns.iter_mut().find(|c| c.handle == handle).and_then(|c| c.chans.iter_mut().find(|ch| ch.ours == ours)) {
                        ch.we_done = true;
                    }
                    out.extend(self.channel_ready(handle, ours));
                }
                // Disconnection Request.
                0x06 if d.len() >= 4 => {
                    let (ours, theirs) = (le16(d, 0), le16(d, 2));
                    if let Some(c) = self.conns.iter_mut().find(|c| c.handle == handle) {
                        c.chans.retain(|ch| ch.ours != ours);
                    }
                    let mut r = ours.to_le_bytes().to_vec();
                    r.extend_from_slice(&theirs.to_le_bytes());
                    out.push(self.sig(handle, 0x07, id, &r));
                }
                // Information Request: nothing extra supported.
                0x0A if d.len() >= 2 => {
                    let mut r = d[0..2].to_vec();
                    r.extend_from_slice(&1u16.to_le_bytes());
                    out.push(self.sig(handle, 0x0B, id, &r));
                }
                _ => {}
            }
            s = &s[(4 + len).min(s.len())..];
        }
        out
    }

    /// A channel finished configuring: after the control channel, open the report channel
    /// (when we're the one connecting); with both, ask for boot reports.
    fn channel_ready(&mut self, handle: u16, ours: u16) -> Vec<Action> {
        let mut out = Vec::new();
        let Some(c) = self.conns.iter().find(|c| c.handle == handle) else { return out };
        let Some(ch) = c.chans.iter().find(|ch| ch.ours == ours) else { return out };
        if !(ch.we_done && ch.they_done) {
            return out;
        }
        let ready = |psm: u16| c.chans.iter().any(|x| x.psm == psm && x.we_done && x.they_done);
        if ch.psm == 0x11 && !c.chans.iter().any(|x| x.psm == 0x13) && self.pairing_with == Some(c.addr) {
            out.extend(self.open_channel(handle, 0x13));
            return out;
        }
        if ready(0x11) && ready(0x13) && !c.booted {
            let ctl = c.chans.iter().find(|x| x.psm == 0x11).map(|x| x.theirs).unwrap_or(0);
            let addr = c.addr;
            // SET_PROTOCOL: boot.
            let mut l2 = 1u16.to_le_bytes().to_vec();
            l2.extend_from_slice(&ctl.to_le_bytes());
            l2.push(0x70);
            out.push(acl(handle, &l2));
            if let Some(c) = self.conns.iter_mut().find(|c| c.handle == handle) {
                c.booted = true;
            }
            if self.pairing_with == Some(addr) {
                self.pairing_with = None;
                self.status.pairing = None;
                self.status.message = Some(format!("{} is connected", self.name_of(&addr)));
            }
            self.refresh_known();
        }
        out
    }

    fn on_channel(&mut self, handle: u16, cid: u16, d: &[u8]) -> Vec<Action> {
        let Some(c) = self.conns.iter().find(|c| c.handle == handle) else { return Vec::new() };
        let Some(ch) = c.chans.iter().find(|ch| ch.ours == cid) else { return Vec::new() };
        // Reports: a DATA (input) header 0xA1, then report ID 1 (keyboard) or 2 (mouse).
        if ch.psm != 0x13 || d.len() < 2 || d[0] != 0xA1 {
            return Vec::new();
        }
        match d[1] {
            1 if d.len() >= 10 => {
                let mut k = [0u8; 8];
                k.copy_from_slice(&d[2..10]);
                vec![Action::Keys(k)]
            }
            2 if d.len() >= 5 => {
                let wheel = d.get(5).map(|&w| -(w as i8)).unwrap_or(0);
                vec![Action::Mouse(d[2] & 7, d[3] as i8 as i32, d[4] as i8 as i32, wheel)]
            }
            _ => Vec::new(),
        }
    }
}

fn acl(handle: u16, l2: &[u8]) -> Action {
    let mut v = (handle | 0x2000).to_le_bytes().to_vec();
    v.extend_from_slice(&(l2.len() as u16).to_le_bytes());
    v.extend_from_slice(l2);
    Action::Acl(v)
}

/// What Settings shows, and what it asks for.
pub static STATUS: spin::Mutex<Option<Status>> = spin::Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    Search,
    Pair(Addr),
    Forget(Addr),
}

pub static REQUESTS: spin::Mutex<Vec<Request>> = spin::Mutex::new(Vec::new());

pub fn request(r: Request) {
    REQUESTS.lock().push(r);
}
