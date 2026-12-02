//! Bluetooth Low Energy keyboards and mice (most new wireless mice and keyboards): the parts
//! bt.rs's stack uses for them.
//! - Advertisements: a device's name, its appearance (keyboard, mouse) and whether it offers
//!   the HID service (0x1812).
//! - Pairing (the Security Manager, L2CAP channel 6), "legacy" pairing as the Bluetooth core
//!   specification (Vol 3, Part H) describes it: Just Works for a mouse, a six-digit passkey
//!   typed on a keyboard; the confirm values (c1) and the short-term key (s1) from AES-128;
//!   then the device hands over its long-term key, kept for reconnecting.
//! - GATT (the Attribute Protocol, channel 4) as "HID over GATT" uses it: the HID service's
//!   characteristics found, Protocol Mode set to boot, and notifications switched on for the
//!   boot keyboard and boot mouse reports (the same simple reports USB and classic Bluetooth
//!   boot devices send).
//!
//! Byte order: everything here is as sent over the air, least significant byte first.

use alloc::vec::Vec;

// ---- AES-128 (FIPS 197) ---------------------------------------------------------------------

const SBOX: [u8; 256] = {
    let mut s = [0u8; 256];
    let mut p: u8 = 1;
    let mut q: u8 = 1;
    loop {
        // p * 3; q / 3 (in GF(2^8)).
        p = p ^ (p << 1) ^ if p & 0x80 != 0 { 0x1B } else { 0 };
        q ^= q << 1;
        q ^= q << 2;
        q ^= q << 4;
        if q & 0x80 != 0 {
            q ^= 0x09;
        }
        let x = q ^ q.rotate_left(1) ^ q.rotate_left(2) ^ q.rotate_left(3) ^ q.rotate_left(4);
        s[p as usize] = x ^ 0x63;
        if p == 1 {
            break;
        }
    }
    s[0] = 0x63;
    s
};

fn xtime(b: u8) -> u8 {
    (b << 1) ^ if b & 0x80 != 0 { 0x1B } else { 0 }
}

/// AES-128 of one block, key and block in FIPS byte order.
pub fn aes128(key: &[u8; 16], block: &[u8; 16]) -> [u8; 16] {
    let mut rk = [0u8; 176];
    rk[..16].copy_from_slice(key);
    let mut rcon = 1u8;
    for i in 4..44 {
        let mut t = [rk[4 * i - 4], rk[4 * i - 3], rk[4 * i - 2], rk[4 * i - 1]];
        if i % 4 == 0 {
            t = [SBOX[t[1] as usize] ^ rcon, SBOX[t[2] as usize], SBOX[t[3] as usize], SBOX[t[0] as usize]];
            rcon = xtime(rcon);
        }
        for k in 0..4 {
            rk[4 * i + k] = rk[4 * i - 16 + k] ^ t[k];
        }
    }
    let mut s = *block;
    for k in 0..16 {
        s[k] ^= rk[k];
    }
    for round in 1..=10 {
        // SubBytes and ShiftRows.
        let mut t = [0u8; 16];
        for c in 0..4 {
            for r in 0..4 {
                t[4 * c + r] = SBOX[s[4 * ((c + r) % 4) + r] as usize];
            }
        }
        // MixColumns (not in the last round).
        if round < 10 {
            for c in 0..4 {
                let a = [t[4 * c], t[4 * c + 1], t[4 * c + 2], t[4 * c + 3]];
                let all = a[0] ^ a[1] ^ a[2] ^ a[3];
                for r in 0..4 {
                    t[4 * c + r] = a[r] ^ all ^ xtime(a[r] ^ a[(r + 1) % 4]);
                }
            }
        }
        for k in 0..16 {
            s[k] = t[k] ^ rk[16 * round + k];
        }
    }
    s
}

fn rev(b: &[u8; 16]) -> [u8; 16] {
    let mut r = *b;
    r.reverse();
    r
}

/// The security function e: AES-128 with values as sent (least significant byte first).
pub fn e(k: &[u8; 16], x: &[u8; 16]) -> [u8; 16] {
    rev(&aes128(&rev(k), &rev(x)))
}

fn xor(a: &[u8; 16], b: &[u8; 16]) -> [u8; 16] {
    let mut r = [0u8; 16];
    for i in 0..16 {
        r[i] = a[i] ^ b[i];
    }
    r
}

/// The confirm value c1 (legacy pairing): `preq` and `pres` the pairing request and response
/// PDUs (7 bytes each, with their code), `iat`/`ia` the initiator's address type and address,
/// `rat`/`ra` the responder's.
pub fn c1(k: &[u8; 16], r: &[u8; 16], preq: &[u8; 7], pres: &[u8; 7], iat: u8, ia: &[u8; 6], rat: u8, ra: &[u8; 6]) -> [u8; 16] {
    let mut p1 = [0u8; 16];
    p1[0] = iat;
    p1[1] = rat;
    p1[2..9].copy_from_slice(preq);
    p1[9..16].copy_from_slice(pres);
    let mut p2 = [0u8; 16];
    p2[..6].copy_from_slice(ra);
    p2[6..12].copy_from_slice(ia);
    e(k, &xor(&e(k, &xor(r, &p1)), &p2))
}

/// The short-term key s1: from the lower halves of the responder's and initiator's randoms.
pub fn s1(k: &[u8; 16], r1: &[u8; 16], r2: &[u8; 16]) -> [u8; 16] {
    let mut r = [0u8; 16];
    r[..8].copy_from_slice(&r2[..8]);
    r[8..].copy_from_slice(&r1[..8]);
    e(k, &r)
}

// ---- advertisements -----------------------------------------------------------------------

/// What an advertisement says: a name, an appearance, whether the HID service is offered.
pub fn parse_adv(d: &[u8]) -> (Option<alloc::string::String>, Option<u16>, bool) {
    let (mut name, mut look, mut hid) = (None, None, false);
    let mut p = 0;
    while p < d.len() {
        let len = d[p] as usize;
        if len == 0 || p + 1 + len > d.len() {
            break;
        }
        let (ty, v) = (d[p + 1], &d[p + 2..p + 1 + len]);
        match ty {
            0x08 | 0x09 => name = Some(alloc::string::String::from_utf8_lossy(v).into_owned()),
            0x19 if v.len() >= 2 => look = Some(u16::from_le_bytes([v[0], v[1]])),
            0x02 | 0x03 => hid |= v.chunks_exact(2).any(|u| u == [0x12, 0x18]),
            _ => {}
        }
        p += 1 + len;
    }
    (name, look, hid)
}

/// "Keyboard", "Mouse"... from an appearance (0x03C1 keyboard, 0x03C2 mouse...).
pub fn kind(appearance: u16) -> &'static str {
    match appearance {
        0x03C1 => "Keyboard",
        0x03C2 => "Mouse",
        0x03C3 => "Joystick",
        0x03C4 => "Gamepad",
        0x03C0..=0x03CF => "Input device",
        _ => "Device",
    }
}

// ---- pairing (Security Manager) -----------------------------------------------------------

/// What pairing asks of the stack.
#[derive(Debug, PartialEq)]
pub enum SmpOut {
    /// An SMP PDU to send (on L2CAP channel 6).
    Send(Vec<u8>),
    /// Show this passkey: type it on the keyboard, then Enter.
    Passkey(u32),
    /// Start encryption with this key (the short-term key; rand and EDIV zero).
    Encrypt([u8; 16]),
    /// The long-term key, EDIV and rand the device gave: keep them.
    Keys([u8; 16], u16, [u8; 8]),
    Failed(u8),
}

pub struct Pairing {
    preq: [u8; 7],
    pres: [u8; 7],
    tk: [u8; 16],
    mrand: [u8; 16],
    sconfirm: [u8; 16],
    ours: [u8; 6],
    peer_type: u8,
    peer: [u8; 6],
    key_size: u8,
    ltk: Option<[u8; 16]>,
}

impl Pairing {
    /// Start pairing (we're the central): the Pairing Request. `rand` gives random numbers.
    pub fn new(ours: [u8; 6], peer_type: u8, peer: [u8; 6], rand: &mut dyn FnMut() -> u64) -> (Pairing, Vec<u8>) {
        // Display only, no out-of-band data, bonding with MITM (so keyboards ask for a passkey),
        // 16-byte keys, the device to give its long-term key.
        let preq = [0x01, 0x00, 0x00, 0x05, 16, 0x00, 0x01];
        let mut mrand = [0u8; 16];
        mrand[..8].copy_from_slice(&rand().to_le_bytes());
        mrand[8..].copy_from_slice(&rand().to_le_bytes());
        let p = Pairing { preq, pres: [0; 7], tk: [0; 16], mrand, sconfirm: [0; 16], ours, peer_type, peer, key_size: 16, ltk: None };
        (p, preq.to_vec())
    }

    fn confirm(&self, r: &[u8; 16]) -> [u8; 16] {
        c1(&self.tk, r, &self.preq, &self.pres, 0, &self.ours, self.peer_type, &self.peer)
    }

    /// An SMP PDU from the device.
    pub fn on_smp(&mut self, d: &[u8], rand: &mut dyn FnMut() -> u64) -> Vec<SmpOut> {
        let mut out = Vec::new();
        match d.first() {
            Some(0x02) if d.len() >= 7 => {
                self.pres.copy_from_slice(&d[..7]);
                self.key_size = d[4].clamp(7, 16);
                // A passkey if either side wants protection against eavesdroppers and the device
                // has a keyboard (keyboard only, or keyboard and display); else Just Works.
                let mitm = (self.preq[3] | d[3]) & 0x04 != 0;
                if mitm && matches!(d[1], 0x02 | 0x04) {
                    let pk = (rand() % 1_000_000) as u32;
                    self.tk[..4].copy_from_slice(&pk.to_le_bytes());
                    out.push(SmpOut::Passkey(pk));
                }
                let mut c = alloc::vec![0x03];
                c.extend_from_slice(&self.confirm(&self.mrand));
                out.push(SmpOut::Send(c));
            }
            Some(0x03) if d.len() >= 17 => {
                self.sconfirm.copy_from_slice(&d[1..17]);
                let mut r = alloc::vec![0x04];
                r.extend_from_slice(&self.mrand);
                out.push(SmpOut::Send(r));
            }
            Some(0x04) if d.len() >= 17 => {
                let mut srand = [0u8; 16];
                srand.copy_from_slice(&d[1..17]);
                if self.confirm(&srand) != self.sconfirm {
                    out.push(SmpOut::Send(alloc::vec![0x05, 0x04])); // confirm value failed
                    out.push(SmpOut::Failed(0x04));
                    return out;
                }
                let mut stk = s1(&self.tk, &srand, &self.mrand);
                for b in stk.iter_mut().skip(self.key_size as usize) {
                    *b = 0;
                }
                out.push(SmpOut::Encrypt(stk));
            }
            Some(0x06) if d.len() >= 17 => {
                let mut k = [0u8; 16];
                k.copy_from_slice(&d[1..17]);
                self.ltk = Some(k);
            }
            Some(0x07) if d.len() >= 11 => {
                if let Some(ltk) = self.ltk {
                    let mut r = [0u8; 8];
                    r.copy_from_slice(&d[3..11]);
                    out.push(SmpOut::Keys(ltk, u16::from_le_bytes([d[1], d[2]]), r));
                }
            }
            Some(0x05) => out.push(SmpOut::Failed(d.get(1).copied().unwrap_or(0))),
            _ => {}
        }
        out
    }
}

// ---- HID over GATT --------------------------------------------------------------------------

#[derive(Debug, PartialEq)]
pub enum GattOut {
    /// An ATT PDU to send (on L2CAP channel 4).
    Send(Vec<u8>),
    /// Set up: boot reports switched on.
    Ready,
    /// Boot keyboard report (modifiers, 0, six keys).
    Keys([u8; 8]),
    /// Boot mouse report: buttons, x, y, wheel.
    Mouse(u8, i32, i32, i8),
    /// The device has no HID service (or it couldn't be set up).
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    Service,
    Chars(u16),
    Cccd(usize),
    Enabling(usize),
    Ready,
}

pub struct Gatt {
    stage: Stage,
    /// The HID service's handles.
    start: u16,
    end: u16,
    /// Characteristics: (declaration handle, value handle, UUID).
    chars: Vec<(u16, u16, u16)>,
    /// The boot reports' value handles and their notification switches (CCCDs).
    inputs: Vec<(u16, u16)>,
}

const PROTOCOL_MODE: u16 = 0x2A4E;
const BOOT_KB_IN: u16 = 0x2A22;
const BOOT_MOUSE_IN: u16 = 0x2A33;

impl Gatt {
    /// Start: look for the HID service (Find By Type Value: primary service 0x1812).
    pub fn new() -> (Gatt, Vec<u8>) {
        let g = Gatt { stage: Stage::Service, start: 0, end: 0, chars: Vec::new(), inputs: Vec::new() };
        (g, alloc::vec![0x06, 0x01, 0x00, 0xFF, 0xFF, 0x00, 0x28, 0x12, 0x18])
    }

    fn read_chars(&mut self, from: u16) -> GattOut {
        self.stage = Stage::Chars(from);
        let mut p = alloc::vec![0x08];
        p.extend_from_slice(&from.to_le_bytes());
        p.extend_from_slice(&self.end.to_le_bytes());
        p.extend_from_slice(&0x2803u16.to_le_bytes());
        GattOut::Send(p)
    }

    /// Find the notification switch of boot input `i` (Find Information after its value).
    fn find_cccd(&mut self, i: usize) -> Vec<GattOut> {
        let Some(&(value, _)) = self.inputs.get(i) else { return self.enable(0) };
        // Up to the next characteristic's declaration, or the service's end.
        let stop = self.chars.iter().map(|c| c.0).filter(|&h| h > value).min().map_or(self.end, |h| h - 1);
        self.stage = Stage::Cccd(i);
        let mut p = alloc::vec![0x04];
        p.extend_from_slice(&(value + 1).to_le_bytes());
        p.extend_from_slice(&stop.max(value + 1).to_le_bytes());
        alloc::vec![GattOut::Send(p)]
    }

    /// Switch notifications on for boot input `i` (writing 1 to its CCCD).
    fn enable(&mut self, i: usize) -> Vec<GattOut> {
        while let Some(&(_, cccd)) = self.inputs.get(i) {
            if cccd != 0 {
                self.stage = Stage::Enabling(i);
                let mut p = alloc::vec![0x12];
                p.extend_from_slice(&cccd.to_le_bytes());
                p.extend_from_slice(&[0x01, 0x00]);
                return alloc::vec![GattOut::Send(p)];
            }
            return self.enable(i + 1);
        }
        self.stage = Stage::Ready;
        alloc::vec![GattOut::Ready]
    }

    /// An ATT PDU from the device.
    pub fn on_att(&mut self, d: &[u8]) -> Vec<GattOut> {
        let Some(&op) = d.first() else { return Vec::new() };
        // Notifications: the boot reports.
        if op == 0x1B && d.len() >= 3 {
            let h = u16::from_le_bytes([d[1], d[2]]);
            let v = &d[3..];
            if let Some(&(_, _, uuid)) = self.chars.iter().find(|c| c.1 == h) {
                if uuid == BOOT_KB_IN && v.len() >= 8 {
                    let mut k = [0u8; 8];
                    k.copy_from_slice(&v[..8]);
                    return alloc::vec![GattOut::Keys(k)];
                }
                if uuid == BOOT_MOUSE_IN && v.len() >= 3 {
                    return alloc::vec![GattOut::Mouse(v[0] & 7, v[1] as i8 as i32, v[2] as i8 as i32, v.get(3).map_or(0, |&w| w as i8))];
                }
            }
            return Vec::new();
        }
        match (self.stage, op) {
            (Stage::Service, 0x07) if d.len() >= 5 => {
                self.start = u16::from_le_bytes([d[1], d[2]]);
                self.end = u16::from_le_bytes([d[3], d[4]]);
                alloc::vec![self.read_chars(self.start)]
            }
            (Stage::Service, 0x01) => alloc::vec![GattOut::Failed],
            (Stage::Chars(_), 0x09) if d.len() >= 2 => {
                // Each: declaration handle, properties, value handle, UUID (16-bit ones only).
                let len = d[1] as usize;
                let mut last = 0;
                if len == 7 {
                    for e in d[2..].chunks_exact(7) {
                        let decl = u16::from_le_bytes([e[0], e[1]]);
                        self.chars.push((decl, u16::from_le_bytes([e[3], e[4]]), u16::from_le_bytes([e[5], e[6]])));
                        last = decl;
                    }
                } else if len >= 2 {
                    for e in d[2..].chunks_exact(len) {
                        last = u16::from_le_bytes([e[0], e[1]]);
                    }
                }
                if last == 0 || last >= self.end {
                    return self.chars_done();
                }
                alloc::vec![self.read_chars(last + 1)]
            }
            // "Attribute not found": the list is complete.
            (Stage::Chars(_), 0x01) => self.chars_done(),
            (Stage::Cccd(i), 0x05) if d.len() >= 2 => {
                if d[1] == 1 {
                    for e in d[2..].chunks_exact(4) {
                        if u16::from_le_bytes([e[2], e[3]]) == 0x2902 {
                            self.inputs[i].1 = u16::from_le_bytes([e[0], e[1]]);
                            break;
                        }
                    }
                }
                if i + 1 < self.inputs.len() { self.find_cccd(i + 1) } else { self.enable(0) }
            }
            (Stage::Cccd(i), 0x01) => {
                if i + 1 < self.inputs.len() { self.find_cccd(i + 1) } else { self.enable(0) }
            }
            (Stage::Enabling(i), 0x13 | 0x01) => self.enable(i + 1),
            _ => Vec::new(),
        }
    }

    /// The characteristics are known: boot protocol (Write Without Response), then each boot
    /// report's notification switch.
    fn chars_done(&mut self) -> Vec<GattOut> {
        self.inputs = self.chars.iter().filter(|c| c.2 == BOOT_KB_IN || c.2 == BOOT_MOUSE_IN).map(|c| (c.1, 0)).collect();
        if self.inputs.is_empty() {
            return alloc::vec![GattOut::Failed];
        }
        let mut out = Vec::new();
        if let Some(pm) = self.chars.iter().find(|c| c.2 == PROTOCOL_MODE) {
            let mut p = alloc::vec![0x52];
            p.extend_from_slice(&pm.1.to_le_bytes());
            p.push(0x00);
            out.push(GattOut::Send(p));
        }
        out.extend(self.find_cccd(0));
        out
    }
}
