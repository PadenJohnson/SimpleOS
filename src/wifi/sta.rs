//! A Wi-Fi station: finding networks, joining one, proving the password (WPA2's four-way
//! handshake) and encrypting what's sent and received (CCMP), in software, over any radio
//! that can send and receive 802.11 frames (`Radio`).
//!
//! What happens, in order: the radio is tuned to each channel the computer may use and asks
//! "who's there" (or just listens, where only listening is allowed); then, for the network
//! chosen, Open System authentication and association; then, with a password, the access
//! point and the station each prove they know it by deriving the same keys from it and the
//! two random numbers they exchange, and the access point hands over the key for what goes
//! to everyone. From then on every data frame is encrypted with AES (CCMP), each with a
//! number that only goes up, so nothing old can be replayed. The group key is changed by
//! the access point from time to time (a two-message handshake); a station that's thrown
//! out, or stops hearing its access point, joins again by itself.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::crypto::{self, Aes, Sha1};
use super::frame::{self, Bss, Mac, Security};
use super::Radio;

/// How long a channel is listened to while looking for networks (ms).
const DWELL_ACTIVE: u64 = 60;
const DWELL_PASSIVE: u64 = 130;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    /// Not connected, not looking.
    Idle,
    /// Looking for networks: which channel of the list, until when.
    Scanning { k: usize, until: u64 },
    /// Authentication sent (how many times), waiting until.
    Authenticating { tries: u8, until: u64 },
    Associating { tries: u8, until: u64 },
    /// Waiting for the access point's handshake messages; whether the first has come.
    Handshake { until: u64, got_first: bool },
    Connected,
}

/// Why it isn't connected.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Problem {
    /// The network wasn't heard.
    NotFound,
    /// The access point didn't take the password.
    WrongPassword,
    /// It refused the station (status code).
    Refused(u16),
    NoAnswer,
    Unsupported(&'static str),
    /// It said goodbye, or went silent; joining again.
    Lost,
}

impl Problem {
    pub fn text(&self) -> String {
        match self {
            Problem::NotFound => String::from("That network wasn't found. Is the router on, and near enough?"),
            Problem::WrongPassword => String::from("The network didn't accept the password"),
            Problem::Refused(c) => format!("The router turned the computer away (code {})", c),
            Problem::NoAnswer => String::from("The router didn't answer"),
            Problem::Unsupported(why) => format!("That network uses {}", why),
            Problem::Lost => String::from("The connection was lost; joining again..."),
        }
    }
}

struct Ptk {
    kck: [u8; 16],
    kek: [u8; 16],
    tk: Aes,
}

pub struct Station {
    pub mac: Mac,
    pub phase: Phase,
    /// Networks heard in the last look round.
    pub found: Vec<Bss>,
    channels: Vec<(u8, bool)>,
    /// The network asked for: its name and key (None: open).
    target: Option<(Vec<u8>, Option<[u8; 32]>)>,
    pub bss: Option<Bss>,
    pub problem: Option<Problem>,
    seq: u16,
    ptk: Option<Ptk>,
    tx_pn: u64,
    rx_pn: u64,
    /// The group key: its index, the key, the last packet number seen.
    gtk: Option<(u8, Aes, u64)>,
    anonce: [u8; 32],
    snonce: [u8; 32],
    replay: Option<u64>,
    pending_ptk: Option<Ptk>,
    /// Ethernet frames received, for the network above.
    pub inbox: VecDeque<Vec<u8>>,
    rng: [u8; 20],
    counter: u64,
    /// When the access point was last heard (beacons, anything from it).
    heard: u64,
    /// When to try joining again, and how many times it has been tried.
    retry_at: Option<u64>,
    attempts: u8,
    /// Things worth a line in the log.
    pub said: Vec<String>,
    /// The channel the radio is on.
    tuned: u8,
}

fn be16(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([b[at], b[at + 1]])
}

impl Station {
    pub fn new(mac: Mac, seed: &[u8]) -> Station {
        let mut s = Sha1::new();
        s.update(seed);
        s.update(&mac);
        Station { mac, phase: Phase::Idle, found: Vec::new(), channels: Vec::new(), target: None, bss: None, problem: None, seq: 0, ptk: None, tx_pn: 0, rx_pn: 0, gtk: None, anonce: [0; 32], snonce: [0; 32], replay: None, pending_ptk: None, inbox: VecDeque::new(), rng: s.finish(), counter: 0, heard: 0, retry_at: None, attempts: 0, said: Vec::new(), tuned: 0 }
    }

    /// Mix something unpredictable into the random numbers (the kernel gives the processor's
    /// cycle counter now and then).
    pub fn stir(&mut self, x: u64) {
        let mut s = Sha1::new();
        s.update(&self.rng);
        s.update(&x.to_le_bytes());
        self.rng = s.finish();
    }

    fn random32(&mut self) -> [u8; 32] {
        let mut out = [0u8; 32];
        for half in 0..2 {
            self.counter += 1;
            let mut s = Sha1::new();
            s.update(&self.rng);
            s.update(b"solon nonce");
            s.update(&self.counter.to_le_bytes());
            let d = s.finish();
            out[half * 16..half * 16 + 16].copy_from_slice(&d[..16]);
        }
        self.stir(self.counter);
        out
    }

    fn next_seq(&mut self) -> u16 {
        self.seq = (self.seq + 1) & 0x0FFF;
        self.seq
    }

    pub fn connected(&self) -> bool {
        self.phase == Phase::Connected
    }

    /// Look for networks (only when not connected: the radio leaves its channel to look).
    pub fn scan(&mut self, radio: &mut dyn Radio, now: u64) {
        if self.connected() || matches!(self.phase, Phase::Scanning { .. }) {
            return;
        }
        self.channels = radio.channels();
        // The usual channels first.
        self.channels.sort_by_key(|c| match c.0 {
            1 => 0,
            6 => 1,
            11 => 2,
            n if n <= 14 => 3 + n as u32,
            n => 100 + n as u32,
        });
        self.found.clear();
        self.said.push(format!("wifi: looking for networks on {} channels", self.channels.len()));
        self.phase = Phase::Scanning { k: 0, until: 0 };
        self.step_scan(radio, now);
    }

    fn step_scan(&mut self, radio: &mut dyn Radio, now: u64) {
        let Phase::Scanning { k, until } = self.phase else { return };
        if now < until {
            return;
        }
        let k = if until == 0 { 0 } else { k + 1 };
        let Some(&(ch, active)) = self.channels.get(k) else {
            self.found.sort_by_key(|b| core::cmp::Reverse(b.signal));
            self.said.push(format!("wifi: {} network(s) heard", self.found.len()));
            self.phase = Phase::Idle;
            if self.target.is_some() {
                self.try_join(radio, now);
            }
            return;
        };
        self.tuned = ch;
        if !radio.tune(ch) {
            self.said.push(format!("wifi: couldn't listen on channel {}", ch));
        } else if active {
            let ssid = self.target.as_ref().map(|t| t.0.clone()).unwrap_or_default();
            let seq = self.next_seq();
            radio.send(&frame::probe_request(self.mac, &ssid, ch > 14, seq));
            // (A named network too, if one is wanted: hidden networks only answer to their name.)
            if !ssid.is_empty() {
                let seq = self.next_seq();
                radio.send(&frame::probe_request(self.mac, &[], ch > 14, seq));
            }
        }
        self.phase = Phase::Scanning { k, until: now + if active { DWELL_ACTIVE } else { DWELL_PASSIVE } };
    }

    /// Join the network with this name, with this key (from `crypto::wpa_psk`), or open.
    pub fn connect(&mut self, radio: &mut dyn Radio, ssid: &[u8], key: Option<[u8; 32]>, now: u64) {
        self.leave(radio, false);
        self.target = Some((ssid.to_vec(), key));
        self.problem = None;
        self.attempts = 0;
        if self.found.iter().any(|b| b.ssid == ssid) {
            self.try_join(radio, now);
        } else {
            self.scan(radio, now);
        }
    }

    /// Stop: leave the network (saying so, if `polite`) and forget it.
    pub fn disconnect(&mut self, radio: &mut dyn Radio) {
        self.leave(radio, true);
        self.target = None;
        self.retry_at = None;
    }

    fn leave(&mut self, radio: &mut dyn Radio, polite: bool) {
        if let (Some(b), true) = (&self.bss, polite && self.phase != Phase::Idle) {
            let (bssid, seq) = (b.bssid, self.next_seq());
            radio.send(&frame::deauth(self.mac, bssid, 3, seq));
        }
        if self.bss.is_some() {
            radio.leave();
        }
        self.bss = None;
        self.ptk = None;
        self.pending_ptk = None;
        self.gtk = None;
        self.replay = None;
        self.phase = Phase::Idle;
    }

    /// Join the strongest access point of the network asked for.
    fn try_join(&mut self, radio: &mut dyn Radio, now: u64) {
        let Some((ssid, key)) = self.target.clone() else { return };
        let Some(bss) = self.found.iter().filter(|b| b.ssid == ssid).max_by_key(|b| b.signal).cloned() else {
            self.problem = Some(Problem::NotFound);
            self.said.push(format!("wifi: \"{}\" wasn't heard", String::from_utf8_lossy(&ssid)));
            self.retry_at = Some(now + 30_000);
            return;
        };
        match bss.security {
            Security::Unsupported(why) => {
                self.problem = Some(Problem::Unsupported(why));
                self.said.push(format!("wifi: \"{}\" uses {}", bss.name(), why));
                return;
            }
            Security::Wpa2Psk { group_tkip: true } => {
                self.problem = Some(Problem::Unsupported("older mixed WPA/WPA2 security (TKIP for broadcasts): set the router to WPA2 with AES"));
                self.said.push(format!("wifi: \"{}\" sends broadcasts with TKIP, which Solon doesn't have", bss.name()));
                return;
            }
            Security::Wpa2Psk { .. } if key.is_none() => {
                self.problem = Some(Problem::WrongPassword);
                return;
            }
            _ => {}
        }
        self.said.push(format!("wifi: joining \"{}\" ({:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}) on channel {}, signal {} dBm", bss.name(), bss.bssid[0], bss.bssid[1], bss.bssid[2], bss.bssid[3], bss.bssid[4], bss.bssid[5], bss.channel, bss.signal));
        self.tuned = bss.channel;
        if !radio.join(&bss) {
            self.said.push(String::from("wifi: the radio couldn't be set up for that network"));
            self.problem = Some(Problem::NoAnswer);
            return;
        }
        self.attempts = self.attempts.saturating_add(1);
        self.heard = now;
        self.bss = Some(bss);
        self.send_auth(radio, 0, now);
    }

    fn send_auth(&mut self, radio: &mut dyn Radio, tries: u8, now: u64) {
        let Some(b) = &self.bss else { return };
        let (bssid, seq) = (b.bssid, self.next_seq());
        radio.send(&frame::auth(self.mac, bssid, seq));
        self.phase = Phase::Authenticating { tries: tries + 1, until: now + 400 };
    }

    fn send_assoc(&mut self, radio: &mut dyn Radio, tries: u8, now: u64) {
        let Some(b) = self.bss.clone() else { return };
        let seq = self.next_seq();
        radio.send(&frame::assoc_request(self.mac, &b, seq));
        self.phase = Phase::Associating { tries: tries + 1, until: now + 500 };
    }

    /// Something went wrong while joining or connected: start again in a while.
    fn failed(&mut self, radio: &mut dyn Radio, p: Problem, now: u64) {
        self.said.push(format!("wifi: {}", p.text()));
        self.problem = Some(p);
        self.leave(radio, false);
        if self.target.is_some() && p != Problem::WrongPassword && !matches!(p, Problem::Unsupported(_)) {
            // Soon at first, then less often.
            self.retry_at = Some(now + if self.attempts < 3 { 2000 } else { 30_000 });
        }
    }

    /// Keep going: frames in, timeouts, joining again. Call often.
    pub fn tick(&mut self, radio: &mut dyn Radio, now: u64) {
        let mut buf = vec![0u8; 2400];
        for _ in 0..64 {
            let Some((n, signal)) = radio.receive(&mut buf) else { break };
            if n >= 24 {
                let f = buf[..n].to_vec();
                self.frame_in(radio, &f, signal, now);
            }
        }
        match self.phase {
            Phase::Scanning { .. } => self.step_scan(radio, now),
            Phase::Authenticating { tries, until } if now >= until => {
                if tries >= 4 {
                    self.failed(radio, Problem::NoAnswer, now);
                } else {
                    self.send_auth(radio, tries, now);
                }
            }
            Phase::Associating { tries, until } if now >= until => {
                if tries >= 4 {
                    self.failed(radio, Problem::NoAnswer, now);
                } else {
                    self.send_assoc(radio, tries, now);
                }
            }
            Phase::Handshake { until, got_first } if now >= until => {
                // Started but never finished: the access point didn't like our proof of the password.
                self.failed(radio, if got_first { Problem::WrongPassword } else { Problem::NoAnswer }, now);
            }
            Phase::Connected if now > self.heard + 20_000 => {
                self.failed(radio, Problem::Lost, now);
            }
            Phase::Idle => {
                if self.retry_at.is_some_and(|t| now >= t) {
                    self.retry_at = None;
                    // A fresh look round first: the access point may have moved channel.
                    self.scan(radio, now);
                }
            }
            _ => {}
        }
    }

    fn frame_in(&mut self, radio: &mut dyn Radio, f: &[u8], signal: i8, now: u64) {
        let ftype = f[0] & 0x0C;
        let sub = f[0] & 0xFC;
        // Management.
        if ftype == 0 {
            if sub == frame::BEACON || sub == frame::PROBE_RESP {
                if let Some(b) = frame::parse_bss(f, self.tuned, signal, now) {
                    if self.bss.as_ref().is_some_and(|ours| ours.bssid == b.bssid) {
                        self.heard = now;
                    }
                    if b.channel != 0 && !b.ssid.iter().all(|&c| c == 0) {
                        match self.found.iter().position(|x| x.bssid == b.bssid) {
                            Some(k) => self.found[k] = b,
                            None if self.found.len() < 64 => self.found.push(b),
                            None => {}
                        }
                    }
                }
                return;
            }
            let Some(bss) = self.bss.clone() else { return };
            if frame::addr(f, 0) != self.mac || frame::addr(f, 1) != bss.bssid {
                return;
            }
            self.heard = now;
            let body = &f[24..];
            match (sub, self.phase) {
                (frame::AUTH, Phase::Authenticating { .. }) if body.len() >= 6 => {
                    let (alg, seq, status) = (u16::from_le_bytes([body[0], body[1]]), u16::from_le_bytes([body[2], body[3]]), u16::from_le_bytes([body[4], body[5]]));
                    if alg == 0 && seq == 2 {
                        if status == 0 {
                            self.send_assoc(radio, 0, now);
                        } else {
                            self.failed(radio, Problem::Refused(status), now);
                        }
                    }
                }
                (frame::ASSOC_RESP, Phase::Associating { .. }) if body.len() >= 6 => {
                    let status = u16::from_le_bytes([body[2], body[3]]);
                    let aid = u16::from_le_bytes([body[4], body[5]]) & 0x3FFF;
                    if status != 0 {
                        return self.failed(radio, Problem::Refused(status), now);
                    }
                    self.said.push(format!("wifi: associated with \"{}\" (association {})", bss.name(), aid));
                    if !radio.associated(&bss, aid) {
                        return self.failed(radio, Problem::NoAnswer, now);
                    }
                    if bss.security == Security::Open {
                        self.connected_now(now);
                    } else {
                        self.phase = Phase::Handshake { until: now + 6000, got_first: false };
                    }
                }
                (frame::DEAUTH | frame::DISASSOC, _) => {
                    let reason = body.get(..2).map_or(0, |r| u16::from_le_bytes([r[0], r[1]]));
                    self.said.push(format!("wifi: the router ended the connection (reason {})", reason));
                    let p = match (self.phase, reason) {
                        // "The four-way handshake timed out" or "it failed": the password.
                        (Phase::Handshake { got_first: true, .. }, _) | (_, 15) | (_, 23) => Problem::WrongPassword,
                        _ => Problem::Lost,
                    };
                    self.failed(radio, p, now);
                }
                _ => {}
            }
            return;
        }
        if ftype != 0x08 {
            return;
        }
        // Data: only from our access point, to us or to everyone.
        let Some(bss) = self.bss.clone() else { return };
        if f[1] & 0x03 != 0x02 || frame::addr(f, 1) != bss.bssid {
            return;
        }
        let to = frame::addr(f, 0);
        let group = to[0] & 1 != 0;
        if !group && to != self.mac {
            return;
        }
        // What we sent to everyone, coming back from the access point.
        if frame::addr(f, 2) == self.mac {
            return;
        }
        self.heard = now;
        // (Null and QoS-null frames carry nothing.)
        if f[0] & 0x40 != 0 {
            return;
        }
        let hlen = frame::header_len(f);
        if f.len() < hlen {
            return;
        }
        let body = if f[1] & 0x40 != 0 {
            let Some((pn, key_id)) = crypto::ccmp_pn(f, hlen) else { return };
            if group {
                let Some((idx, aes, last)) = &mut self.gtk else { return };
                if *idx != key_id || pn <= *last {
                    return;
                }
                let Some(b) = crypto::ccmp_decrypt(aes, f, hlen) else { return };
                *last = pn;
                b
            } else {
                let Some(ptk) = &self.ptk else { return };
                if pn <= self.rx_pn {
                    return;
                }
                let Some(b) = crypto::ccmp_decrypt(&ptk.tk, f, hlen) else { return };
                self.rx_pn = pn;
                b
            }
        } else {
            f[hlen..].to_vec()
        };
        let Some(eth) = frame::ethernet_of(&f[..hlen], &body) else { return };
        let ethertype = be16(&eth, 12);
        if ethertype == 0x888E {
            return self.eapol_in(radio, &eth[14..], f[1] & 0x40 != 0, now);
        }
        // Until the keys are set, nothing else is taken on a protected network; after, only
        // what was protected.
        if bss.security != Security::Open && (self.phase != Phase::Connected || f[1] & 0x40 == 0) {
            return;
        }
        if self.inbox.len() < 256 {
            self.inbox.push_back(eth);
        }
    }

    fn connected_now(&mut self, now: u64) {
        self.phase = Phase::Connected;
        self.problem = None;
        self.retry_at = None;
        self.attempts = 0;
        self.heard = now;
        let name = self.bss.as_ref().map(|b| b.name()).unwrap_or_default();
        self.said.push(format!("wifi: connected to \"{}\"", name));
    }

    // ---- WPA2's handshakes -----------------------------------------------------------------

    fn eapol_in(&mut self, radio: &mut dyn Radio, e: &[u8], protected: bool, now: u64) {
        // 802.1X header, then the key descriptor (RSN = 2).
        if e.len() < 99 || e[1] != 3 || e[4] != 2 {
            return;
        }
        let len = (be16(e, 2) as usize + 4).min(e.len());
        let e = &e[..len];
        let info = be16(e, 5);
        let replay = u64::from_be_bytes(e[9..17].try_into().unwrap());
        let data_len = be16(e, 97) as usize;
        let Some(key_data) = e.get(99..99 + data_len) else { return };
        // HMAC-SHA-1 and AES key wrap: the only kind Solon speaks (CCMP between station and AP).
        if info & 0x0007 != 2 {
            self.said.push(format!("wifi: handshake of an unknown kind ({:#x})", info));
            return;
        }
        if self.replay.is_some_and(|r| replay <= r) && info & 0x0100 != 0 {
            return;
        }
        let (pairwise, install, ack, mic, secure, encrypted) = (info & 0x08 != 0, info & 0x40 != 0, info & 0x80 != 0, info & 0x100 != 0, info & 0x200 != 0, info & 0x1000 != 0);
        let Some(bss) = self.bss.clone() else { return };
        let Some((_, Some(pmk))) = self.target.clone() else { return };
        if pairwise && ack && !mic {
            // Message 1: the access point's random number. Our own, the keys from both and
            // the password, and message 2 with the proof.
            self.anonce.copy_from_slice(&e[17..49]);
            self.snonce = self.random32();
            let ptk = derive_ptk(&pmk, &bss.bssid, &self.mac, &self.anonce, &self.snonce);
            let rsn = frame::our_rsn(matches!(bss.security, Security::Wpa2Psk { group_tkip: true }));
            let msg = eapol_key(0x010A, replay, &self.snonce, &[0; 8], &rsn, Some(&ptk.kck));
            self.pending_ptk = Some(ptk);
            if let Phase::Handshake { until, .. } = self.phase {
                self.phase = Phase::Handshake { until: until.max(now + 3000), got_first: true };
            }
            self.send_eapol(radio, &msg, false);
            return;
        }
        if pairwise && ack && mic && install {
            // Message 3: checked with the keys worked out from message 1; the group key out
            // of its wrapping; message 4; then the keys are used.
            let Some(ptk) = self.pending_ptk.take() else { return };
            if e[17..49] != self.anonce || !check_mic(e, &ptk.kck) || !encrypted {
                self.said.push(String::from("wifi: the router's third handshake message didn't check out"));
                self.pending_ptk = Some(ptk);
                return;
            }
            self.replay = Some(replay);
            let Some(plain) = crypto::aes_unwrap(&ptk.kek, key_data) else {
                self.said.push(String::from("wifi: the group key couldn't be unwrapped"));
                return;
            };
            if !frame::rsn_in(&plain).is_some_and(|r| frame::rsn_same(r, &bss.rsn)) {
                self.said.push(String::from("wifi: the router described its security differently in the handshake than in its beacons: not joining"));
                self.failed(radio, Problem::Unsupported("security that doesn't match what it announces"), now);
                return;
            }
            let rsc = u64::from_le_bytes([e[65], e[66], e[67], e[68], e[69], e[70], 0, 0]);
            let gtk = parse_gtk(&plain);
            let msg = eapol_key(0x030A, replay, &[0; 32], &[0; 8], &[], Some(&ptk.kck));
            self.send_eapol(radio, &msg, false);
            self.tx_pn = 0;
            self.rx_pn = 0;
            self.ptk = Some(ptk);
            match gtk {
                Some((idx, key)) => self.gtk = Some((idx, Aes::new(&key), rsc.saturating_sub(1))),
                None => self.said.push(String::from("wifi: no group key in the handshake (broadcasts won't be heard)")),
            }
            self.connected_now(now);
            return;
        }
        if !pairwise && ack && mic && secure && encrypted && protected && self.connected() {
            // The group key changed.
            let Some(ptk) = &self.ptk else { return };
            if !check_mic(e, &ptk.kck) {
                return;
            }
            self.replay = Some(replay);
            let Some(plain) = crypto::aes_unwrap(&ptk.kek, key_data) else { return };
            let rsc = u64::from_le_bytes([e[65], e[66], e[67], e[68], e[69], e[70], 0, 0]);
            if let Some((idx, key)) = parse_gtk(&plain) {
                self.gtk = Some((idx, Aes::new(&key), rsc.saturating_sub(1)));
                self.said.push(format!("wifi: new group key ({})", idx));
            }
            let kck = ptk.kck;
            let msg = eapol_key(0x0302, replay, &[0; 32], &[0; 8], &[], Some(&kck));
            self.send_eapol(radio, &msg, true);
        }
    }

    fn send_eapol(&mut self, radio: &mut dyn Radio, msg: &[u8], encrypt: bool) {
        let Some(bss) = self.bss.clone() else { return };
        let mut eth = Vec::with_capacity(14 + msg.len());
        eth.extend_from_slice(&bss.bssid);
        eth.extend_from_slice(&self.mac);
        eth.extend_from_slice(&[0x88, 0x8E]);
        eth.extend_from_slice(msg);
        self.send_ethernet(radio, &eth, encrypt);
    }

    fn send_ethernet(&mut self, radio: &mut dyn Radio, eth: &[u8], encrypt: bool) -> bool {
        let Some(bss) = &self.bss else { return false };
        let bssid = bss.bssid;
        let seq = self.next_seq();
        let Some((hdr, body)) = frame::data_to_ap(self.mac, bssid, eth, seq) else { return false };
        let f = match (&self.ptk, encrypt) {
            (Some(ptk), true) => {
                self.tx_pn += 1;
                crypto::ccmp_encrypt(&ptk.tk, &hdr, &body, self.tx_pn, 0)
            }
            _ => [hdr, body].concat(),
        };
        radio.send(&f)
    }

    /// Send an Ethernet frame over the network joined (encrypted if it's protected).
    pub fn send(&mut self, radio: &mut dyn Radio, eth: &[u8]) -> bool {
        if !self.connected() {
            return false;
        }
        let protected = self.bss.as_ref().is_some_and(|b| b.security != Security::Open);
        self.send_ethernet(radio, eth, protected)
    }
}

fn derive_ptk(pmk: &[u8; 32], aa: &Mac, spa: &Mac, anonce: &[u8; 32], snonce: &[u8; 32]) -> Ptk {
    let mut data = Vec::with_capacity(76);
    let (a1, a2) = if aa < spa { (aa, spa) } else { (spa, aa) };
    data.extend_from_slice(a1);
    data.extend_from_slice(a2);
    let (n1, n2) = if anonce < snonce { (anonce, snonce) } else { (snonce, anonce) };
    data.extend_from_slice(n1);
    data.extend_from_slice(n2);
    let k = crypto::prf(pmk, b"Pairwise key expansion", &data, 48);
    Ptk { kck: k[..16].try_into().unwrap(), kek: k[16..32].try_into().unwrap(), tk: Aes::new(&k[32..48].try_into().unwrap()) }
}

/// An EAPOL-Key frame (802.1X version 1), with its MIC if a key is given.
fn eapol_key(info: u16, replay: u64, nonce: &[u8; 32], rsc: &[u8; 8], data: &[u8], kck: Option<&[u8; 16]>) -> Vec<u8> {
    let body_len = 95 + data.len();
    let mut e = vec![1, 3, (body_len >> 8) as u8, body_len as u8, 2];
    e.extend_from_slice(&info.to_be_bytes());
    e.extend_from_slice(&[0, 0]);
    e.extend_from_slice(&replay.to_be_bytes());
    e.extend_from_slice(nonce);
    e.extend_from_slice(&[0; 16]);
    e.extend_from_slice(rsc);
    e.extend_from_slice(&[0; 8]);
    e.extend_from_slice(&[0; 16]);
    e.extend_from_slice(&(data.len() as u16).to_be_bytes());
    e.extend_from_slice(data);
    if let Some(k) = kck {
        let mic = crypto::hmac_sha1(k, &[&e]);
        e[81..97].copy_from_slice(&mic[..16]);
    }
    e
}

fn check_mic(e: &[u8], kck: &[u8; 16]) -> bool {
    let mut copy = e.to_vec();
    copy[81..97].fill(0);
    let mic = crypto::hmac_sha1(kck, &[&copy]);
    mic[..16].iter().zip(&e[81..97]).fold(0u8, |d, (a, b)| d | (a ^ b)) == 0
}

/// The group key in a handshake's key data: its index and the key (16 bytes for CCMP).
fn parse_gtk(kd: &[u8]) -> Option<(u8, [u8; 16])> {
    let mut i = 0;
    while i + 2 <= kd.len() {
        let (t, l) = (kd[i], kd[i + 1] as usize);
        if t == 0xDD && l == 0 {
            break;
        }
        let v = kd.get(i + 2..i + 2 + l)?;
        if t == 0xDD && l >= 6 + 16 && v[..4] == [0x00, 0x0F, 0xAC, 0x01] {
            return Some((v[4] & 0x03, v[6..22].try_into().ok()?));
        }
        i += 2 + l;
    }
    None
}
