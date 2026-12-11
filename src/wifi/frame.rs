//! 802.11 frames: reading what access points send (beacons, probe responses, the answers to
//! authentication and association), making what a station sends, and turning data frames
//! into Ethernet frames and back (so the local network runs on Wi-Fi unchanged).

use alloc::string::String;
use alloc::vec::Vec;

pub type Mac = [u8; 6];
pub const BROADCAST: Mac = [0xFF; 6];

/// Frame types and subtypes (the first byte of frame control).
pub const ASSOC_REQ: u8 = 0x00;
pub const ASSOC_RESP: u8 = 0x10;
pub const PROBE_REQ: u8 = 0x40;
pub const PROBE_RESP: u8 = 0x50;
pub const BEACON: u8 = 0x80;
pub const DISASSOC: u8 = 0xA0;
pub const AUTH: u8 = 0xB0;
pub const DEAUTH: u8 = 0xC0;
pub const DATA: u8 = 0x08;
#[allow(dead_code)]
pub const QOS_DATA: u8 = 0x88;

/// The standard's rates in 500 kbit/s units: those a station says it supports.
pub const RATES_24: [u8; 8] = [0x82, 0x84, 0x8B, 0x96, 0x0C, 0x12, 0x18, 0x24];
pub const EXT_RATES_24: [u8; 4] = [0x30, 0x48, 0x60, 0x6C];
pub const RATES_5: [u8; 8] = [0x8C, 0x12, 0x98, 0x24, 0xB0, 0x48, 0x60, 0x6C];

/// How a network is protected.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Security {
    Open,
    /// WPA2 with a password, CCMP between the station and the access point, and this
    /// cipher for what goes to everyone (CCMP, or TKIP on older "mixed" networks).
    Wpa2Psk { group_tkip: bool },
    /// Kinds Theos can't join: WEP, WPA (the first), WPA3 only, and enterprise (a user
    /// name and a server checking it).
    Unsupported(&'static str),
}

/// A network heard.
#[derive(Clone, Debug)]
pub struct Bss {
    pub bssid: Mac,
    pub ssid: Vec<u8>,
    pub channel: u8,
    pub signal: i8,
    pub security: Security,
    pub beacon_interval: u16,
    pub capability: u16,
    pub dtim_period: u8,
    /// The access point's TSF when it was heard (timing for the radio).
    pub tsf: u64,
    /// Its rates IE contents (basic rates have the top bit set).
    #[allow(dead_code)]
    pub rates: Vec<u8>,
    /// Its RSN IE, as it was in the beacon (the handshake checks it's the same).
    pub rsn: Vec<u8>,
    #[allow(dead_code)]
    pub last_seen: u64,
}

impl Bss {
    pub fn name(&self) -> String {
        String::from_utf8_lossy(&self.ssid).into_owned()
    }
}

/// The header's length (with QoS control and the fourth address when they're there).
pub fn header_len(f: &[u8]) -> usize {
    if f.len() < 2 {
        return 0;
    }
    let mut n = 24;
    if f[1] & 0x03 == 0x03 {
        n += 6;
    }
    if f[0] & 0x8C == 0x88 {
        n += 2;
    }
    n
}

pub fn addr(f: &[u8], k: usize) -> Mac {
    let at = 4 + 6 * k;
    f.get(at..at + 6).map(|s| s.try_into().unwrap()).unwrap_or([0; 6])
}

/// The information elements after a management frame's fixed fields.
pub fn ies(body: &[u8]) -> Vec<(u8, &[u8])> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 2 <= body.len() {
        let (id, len) = (body[i], body[i + 1] as usize);
        let Some(v) = body.get(i + 2..i + 2 + len) else { break };
        out.push((id, v));
        i += 2 + len;
    }
    out
}

/// What an RSN IE says (version, group cipher, pairwise ciphers, key managements).
/// An RSN IE's version and cipher and key-management lists (without the capabilities and
/// anything after them, which access points may vary).
fn rsn_core(rsn: &[u8]) -> Option<&[u8]> {
    let count = |at: usize| rsn.get(at..at + 2).map(|c| u16::from_le_bytes([c[0], c[1]]) as usize);
    let at = 6;
    let at = at + 2 + 4 * count(at)?;
    let end = at + 2 + 4 * count(at)?;
    rsn.get(..end)
}

/// Two RSN IEs (contents) say the same about security: the one in the beacon and the one the
/// access point repeats in the handshake. (If they don't, someone may be trying to make the
/// station use weaker security than the network has.)
pub fn rsn_same(a: &[u8], b: &[u8]) -> bool {
    match (rsn_core(a), rsn_core(b)) {
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

/// The RSN IE (contents) in a handshake message's key data, if there is one.
pub fn rsn_in(kd: &[u8]) -> Option<&[u8]> {
    ies(kd).into_iter().find(|(t, _)| *t == 48).map(|(_, v)| v)
}

fn rsn_security(rsn: &[u8]) -> Security {
    let suite = |b: &[u8]| -> Option<[u8; 4]> { b.get(..4).map(|s| s.try_into().unwrap()) };
    if rsn.len() < 2 || u16::from_le_bytes([rsn[0], rsn[1]]) != 1 {
        return Security::Unsupported("an unknown kind of security");
    }
    let group = suite(&rsn[2..]).unwrap_or([0x00, 0x0F, 0xAC, 4]);
    let mut at = 6;
    let count = |at: usize| rsn.get(at..at + 2).map_or(0, |c| u16::from_le_bytes([c[0], c[1]]) as usize);
    let np = count(at);
    at += 2;
    let pairwise: Vec<[u8; 4]> = (0..np).filter_map(|k| suite(rsn.get(at + 4 * k..)?)).collect();
    at += 4 * np;
    let na = count(at);
    at += 2;
    let akm: Vec<[u8; 4]> = (0..na).filter_map(|k| suite(rsn.get(at + 4 * k..)?)).collect();
    let ieee = |s: u8| move |x: &[u8; 4]| *x == [0x00, 0x0F, 0xAC, s];
    if !akm.iter().any(ieee(2)) && !akm.iter().any(ieee(6)) {
        return Security::Unsupported(if akm.iter().any(ieee(8)) {
            "WPA3 only (Theos has WPA2: many routers can be set to \"WPA2/WPA3\")"
        } else if akm.iter().any(ieee(1)) || akm.iter().any(ieee(5)) {
            "enterprise security (a user name and a login server)"
        } else {
            "a kind of security Theos doesn't have"
        });
    }
    if !pairwise.iter().any(ieee(4)) {
        return Security::Unsupported("old TKIP-only security (WPA2 with AES is needed)");
    }
    match group {
        g if g == [0x00, 0x0F, 0xAC, 4] => Security::Wpa2Psk { group_tkip: false },
        g if g == [0x00, 0x0F, 0xAC, 2] => Security::Wpa2Psk { group_tkip: true },
        _ => Security::Unsupported("a kind of security Theos doesn't have"),
    }
}

/// A beacon or probe response: the network it describes.
pub fn parse_bss(f: &[u8], channel_heard: u8, signal: i8, now: u64) -> Option<Bss> {
    if f.len() < 36 || (f[0] != BEACON && f[0] != PROBE_RESP) {
        return None;
    }
    let body = &f[24..];
    let tsf = u64::from_le_bytes(body[..8].try_into().unwrap());
    let beacon_interval = u16::from_le_bytes([body[8], body[9]]);
    let capability = u16::from_le_bytes([body[10], body[11]]);
    // Only access points (not ad hoc networks).
    if capability & 1 == 0 {
        return None;
    }
    let (mut ssid, mut channel, mut rates, mut rsn, mut dtim, mut wpa1) = (Vec::new(), channel_heard, Vec::new(), Vec::new(), 1, false);
    for (id, v) in ies(&body[12..]) {
        match id {
            0 => ssid = v.to_vec(),
            1 | 50 => rates.extend_from_slice(v),
            3 if !v.is_empty() => channel = v[0],
            5 if v.len() >= 2 => dtim = v[1].max(1),
            48 => rsn = v.to_vec(),
            221 if v.len() >= 4 && v[..4] == [0x00, 0x50, 0xF2, 0x01] => wpa1 = true,
            _ => {}
        }
    }
    let security = if !rsn.is_empty() {
        rsn_security(&rsn)
    } else if wpa1 {
        Security::Unsupported("the first WPA (WPA2 is needed)")
    } else if capability & 0x10 != 0 {
        Security::Unsupported("WEP, which is too old to be safe")
    } else {
        Security::Open
    };
    Some(Bss { bssid: addr(f, 2), ssid, channel, signal, security, beacon_interval, capability, dtim_period: dtim, tsf, rates, rsn, last_seen: now })
}

fn header(fc: u8, to: Mac, me: Mac, bssid: Mac, seq: u16) -> Vec<u8> {
    let mut h = Vec::with_capacity(64);
    h.extend_from_slice(&[fc, 0, 0, 0]);
    h.extend_from_slice(&to);
    h.extend_from_slice(&me);
    h.extend_from_slice(&bssid);
    h.extend_from_slice(&(seq << 4).to_le_bytes());
    h
}

fn rates_ies(out: &mut Vec<u8>, five_ghz: bool) {
    if five_ghz {
        out.extend_from_slice(&[1, 8]);
        out.extend_from_slice(&RATES_5);
    } else {
        out.extend_from_slice(&[1, 8]);
        out.extend_from_slice(&RATES_24);
        out.extend_from_slice(&[50, 4]);
        out.extend_from_slice(&EXT_RATES_24);
    }
}

/// "Who's there?" (any network, or the one named).
pub fn probe_request(me: Mac, ssid: &[u8], five_ghz: bool, seq: u16) -> Vec<u8> {
    let mut f = header(PROBE_REQ, BROADCAST, me, BROADCAST, seq);
    f.extend_from_slice(&[0, ssid.len() as u8]);
    f.extend_from_slice(ssid);
    rates_ies(&mut f, five_ghz);
    f
}

/// Open System authentication, first message.
pub fn auth(me: Mac, bssid: Mac, seq: u16) -> Vec<u8> {
    let mut f = header(AUTH, bssid, me, bssid, seq);
    f.extend_from_slice(&[0, 0, 1, 0, 0, 0]);
    f
}

/// The RSN IE Theos sends: CCMP between it and the access point, the access point's group
/// cipher, a password (PSK).
pub fn our_rsn(group_tkip: bool) -> Vec<u8> {
    alloc::vec![48, 20, 1, 0, 0x00, 0x0F, 0xAC, if group_tkip { 2 } else { 4 }, 1, 0, 0x00, 0x0F, 0xAC, 4, 1, 0, 0x00, 0x0F, 0xAC, 2, 0, 0]
}

pub fn assoc_request(me: Mac, bss: &Bss, seq: u16) -> Vec<u8> {
    let mut f = header(ASSOC_REQ, bss.bssid, me, bss.bssid, seq);
    // An ESS station; privacy if the network has it; short preamble and slot time as the
    // access point offers them.
    let cap = 0x0001 | (bss.capability & 0x0010) | (bss.capability & 0x0020) | (bss.capability & 0x0400);
    f.extend_from_slice(&cap.to_le_bytes());
    f.extend_from_slice(&10u16.to_le_bytes());
    f.extend_from_slice(&[0, bss.ssid.len() as u8]);
    f.extend_from_slice(&bss.ssid);
    rates_ies(&mut f, bss.channel > 14);
    if let Security::Wpa2Psk { group_tkip } = bss.security {
        f.extend_from_slice(&our_rsn(group_tkip));
    }
    f
}

pub fn deauth(me: Mac, bssid: Mac, reason: u16, seq: u16) -> Vec<u8> {
    let mut f = header(DEAUTH, bssid, me, bssid, seq);
    f.extend_from_slice(&reason.to_le_bytes());
    f
}

/// An Ethernet frame (destination, source, type, contents) as a data frame to the access
/// point (unprotected: encryption is added after).
pub fn data_to_ap(me: Mac, bssid: Mac, eth: &[u8], seq: u16) -> Option<(Vec<u8>, Vec<u8>)> {
    if eth.len() < 14 {
        return None;
    }
    let mut h = header(DATA, bssid, me, eth[..6].try_into().unwrap(), seq);
    // To the distribution system.
    h[1] = 0x01;
    let mut body = Vec::with_capacity(eth.len() - 6);
    body.extend_from_slice(&[0xAA, 0xAA, 0x03, 0, 0, 0]);
    body.extend_from_slice(&eth[12..]);
    Some((h, body))
}

/// A data frame's body (decrypted) as an Ethernet frame: destination, source, type,
/// contents. None if it isn't the usual LLC/SNAP kind.
pub fn ethernet_of(hdr: &[u8], body: &[u8]) -> Option<Vec<u8>> {
    if body.len() < 8 || body[..6] != [0xAA, 0xAA, 0x03, 0, 0, 0] {
        return None;
    }
    let (to_ds, from_ds) = (hdr[1] & 1 != 0, hdr[1] & 2 != 0);
    let (dst, src) = match (to_ds, from_ds) {
        (false, true) => (addr(hdr, 0), addr(hdr, 2)),
        (false, false) => (addr(hdr, 0), addr(hdr, 1)),
        _ => return None,
    };
    let mut e = Vec::with_capacity(body.len() + 6);
    e.extend_from_slice(&dst);
    e.extend_from_slice(&src);
    e.extend_from_slice(&body[6..]);
    Some(e)
}
