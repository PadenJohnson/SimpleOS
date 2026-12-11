//! The local network: Theos talking to the printers and scanners in the same house, and to
//! nothing else.
//!
//! Theos is offline by design, and this doesn't change that. What a network printer needs
//! is only that the computer can exchange packets with it across the cable (or the radio)
//! they share, and that is all this does. It can't reach the internet, not as a setting
//! but by what's here and what isn't:
//!
//! - **No way out is ever learnt.** The address comes from the network's DHCP server (or,
//!   with none, one is taken from the link-local range, as two machines on one cable do).
//!   The router's address and the name servers a DHCP server also offers aren't asked for
//!   and aren't read. There is no routing table: only "is it on this link".
//! - **Nothing is sent further than the link.** `near` is the one test every outgoing
//!   packet passes: the destination is in this network's own range, the link-local range,
//!   or the link's broadcast and multicast addresses. Anything else is refused and counted.
//!   What is sent carries a hop limit of 1, so a router handed such a packet by mistake
//!   would drop it (the printer-finding packets carry 255, which their standard asks for,
//!   to an address routers never forward).
//! - **Nothing from further away is heard.** A packet whose sender isn't on the link is
//!   dropped before anything looks at it.
//! - **No names from outside.** Printers are found by asking the link itself (multicast
//!   DNS, as AirPrint does); there is no DNS client.
//! - **Nothing listens.** Connections are only ever opened from here; a connection attempt
//!   from outside finds no one. Not even pings are answered.
//! - **IPv4 only**, and no IPv6 (whose addresses are global by design).
//!
//! What there is: Ethernet frames through a `Nic` (a wired card, a USB adapter; a Wi-Fi
//! radio later), ARP, IPv4, UDP for DHCP and for finding printers (`mdns`), and TCP
//! connections opened from here (`tcp`). Everything is polled: `poll` takes in what has
//! arrived and sends what's due. None of this needs the kernel (`tools/nettest` runs it
//! against a pretend network on another computer).

use alloc::vec;
use alloc::vec::Vec;

pub mod mdns;
pub mod tcp;

pub type Mac = [u8; 6];
pub type Ip = [u8; 4];

pub const BROADCAST: Ip = [255; 4];
const MDNS_GROUP: Ip = [224, 0, 0, 251];
const MDNS_PORT: u16 = 5353;

/// A network card: frames out and in.
pub trait Nic {
    fn mac(&self) -> Mac;
    /// A cable is in and the other end answers (or the radio is joined).
    fn link(&mut self) -> bool;
    /// Send one Ethernet frame (addresses, type and contents; the card adds the checksum).
    /// False if it couldn't be taken now.
    fn send(&mut self, frame: &[u8]) -> bool;
    /// The next frame that arrived, copied to `buf`: how long it is.
    fn receive(&mut self, buf: &mut [u8]) -> Option<usize>;
}

/// Where the address stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Addressing {
    /// No cable, or switched off.
    Down,
    /// Asking the network's DHCP server (which try this is, when the next is due).
    Asking(u8, u64),
    /// An offer came from this server; it's been asked to confirm.
    Requesting(Ip, Ip, u8, u64),
    /// Given by the DHCP server: until when, and when to ask again.
    Leased { server: Ip, until: u64, renew: u64 },
    /// No DHCP server answered: checking that nobody has the link-local address picked
    /// (how many times asked, when next).
    Probing(u8, u64),
    /// A link-local address of our own (DHCP is tried again from time to time).
    Own { retry: u64 },
}

/// Counts, for the log and for the tests.
#[derive(Clone, Copy, Debug, Default)]
pub struct Counts {
    pub sent: u64,
    pub received: u64,
    /// Packets something tried to send beyond the link (refused).
    pub refused_far: u32,
    /// Packets that arrived from beyond the link (dropped).
    pub dropped_far: u32,
    /// Connection attempts, pings and the like from others (not answered).
    pub ignored: u32,
}

/// The local network as one card sees it.
pub struct Lan {
    pub mac: Mac,
    pub ip: Ip,
    pub mask: Ip,
    pub addressing: Addressing,
    /// Who has which address (and when that was learnt).
    arp: Vec<(Ip, Mac, u64)>,
    /// Addresses asked for and not yet answered (and when).
    asked: Vec<(Ip, u64)>,
    xid: u32,
    ident: u16,
    seed: u32,
    /// Connections opened from here.
    pub conns: Vec<tcp::Conn>,
    next_port: u16,
    /// Printers and scanners heard of.
    pub browser: mdns::Browser,
    pub counts: Counts,
    /// When the link-local address was taken.
    own_since: u64,
    buf: Vec<u8>,
}

fn csum_add(mut sum: u32, data: &[u8]) -> u32 {
    let mut i = 0;
    while i + 1 < data.len() {
        sum += u16::from_be_bytes([data[i], data[i + 1]]) as u32;
        i += 2;
    }
    if i < data.len() {
        sum += (data[i] as u32) << 8;
    }
    sum
}

fn csum_end(mut sum: u32) -> u16 {
    while sum >> 16 != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

/// The Internet checksum of `data`.
pub fn checksum(data: &[u8]) -> u16 {
    csum_end(csum_add(0, data))
}

/// The checksum TCP and UDP use: over a made-up header of the addresses, protocol and
/// length, then the segment.
pub fn transport_checksum(src: Ip, dst: Ip, proto: u8, seg: &[u8]) -> u16 {
    let mut sum = csum_add(0, &src);
    sum = csum_add(sum, &dst);
    sum += proto as u32 + seg.len() as u32;
    csum_end(csum_add(sum, seg))
}

impl Lan {
    pub fn new(mac: Mac, seed: u32) -> Lan {
        let seed = seed ^ u32::from_be_bytes([mac[2], mac[3], mac[4], mac[5]]) ^ 0x9E37_79B9;
        Lan { mac, ip: [0; 4], mask: [0; 4], addressing: Addressing::Down, arp: Vec::new(), asked: Vec::new(), xid: seed, ident: seed as u16, seed, conns: Vec::new(), next_port: 49152 + (seed % 12000) as u16, browser: mdns::Browser::new(), counts: Counts::default(), own_since: 0, buf: vec![0; 2048] }
    }

    fn random(&mut self) -> u32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed
    }

    /// An address has been settled on.
    pub fn ready(&self) -> bool {
        matches!(self.addressing, Addressing::Leased { .. } | Addressing::Own { .. })
    }

    /// THE rule: whether an address is on this link (or is the link's broadcast or one of
    /// its multicast addresses). Nothing is sent anywhere else.
    pub fn near(&self, a: Ip) -> bool {
        if a == BROADCAST || (a[0] == 224 && a[1] == 0 && a[2] == 0) {
            return true;
        }
        // Link-local addresses never leave a link, whatever range the link itself uses.
        if a[0] == 169 && a[1] == 254 {
            return true;
        }
        if !self.ready() || self.mask == [0; 4] {
            return false;
        }
        // The network's own range, but not addresses that mean somewhere else.
        (0..4).all(|k| a[k] & self.mask[k] == self.ip[k] & self.mask[k]) && a[0] != 0 && a[0] != 127 && a[0] < 224
    }

    // ---- frames out -------------------------------------------------------------------

    fn frame(&mut self, nic: &mut dyn Nic, to: Mac, kind: u16, payload: &[u8]) -> bool {
        let mut f = Vec::with_capacity(14 + payload.len().max(46));
        f.extend_from_slice(&to);
        f.extend_from_slice(&self.mac);
        f.extend_from_slice(&kind.to_be_bytes());
        f.extend_from_slice(payload);
        f.resize(f.len().max(60), 0);
        self.counts.sent += 1;
        nic.send(&f)
    }

    fn arp_packet(&self, op: u16, target_mac: Mac, target_ip: Ip, sender_ip: Ip) -> Vec<u8> {
        let mut p = vec![0, 1, 8, 0, 6, 4, 0, op as u8];
        p.extend_from_slice(&self.mac);
        p.extend_from_slice(&sender_ip);
        p.extend_from_slice(&target_mac);
        p.extend_from_slice(&target_ip);
        p
    }

    /// The card address of a neighbour, if known; if not, it's asked for (once a second at
    /// most) and the answer will be there in a moment.
    pub fn neighbour(&mut self, nic: &mut dyn Nic, ip: Ip, now: u64) -> Option<Mac> {
        if let Some(e) = self.arp.iter().find(|e| e.0 == ip) {
            return Some(e.1);
        }
        match self.asked.iter_mut().find(|a| a.0 == ip) {
            Some(a) if now < a.1 + 1000 => return None,
            Some(a) => a.1 = now,
            None => self.asked.push((ip, now)),
        }
        let p = self.arp_packet(1, [0; 6], ip, self.ip);
        self.frame(nic, [0xFF; 6], 0x0806, &p);
        None
    }

    /// Send an IPv4 packet to somewhere on the link. False: refused (it's not on the link),
    /// or the neighbour's card address isn't known yet (it has been asked for).
    pub fn send_ip(&mut self, nic: &mut dyn Nic, dst: Ip, proto: u8, ttl: u8, payload: &[u8], now: u64) -> bool {
        if !self.near(dst) {
            self.counts.refused_far += 1;
            return false;
        }
        let to = if dst == BROADCAST || (0..4).all(|k| dst[k] | self.mask[k] == 255) && self.ready() {
            [0xFF; 6]
        } else if dst[0] == 224 {
            [0x01, 0x00, 0x5E, dst[1] & 0x7F, dst[2], dst[3]]
        } else {
            match self.neighbour(nic, dst, now) {
                Some(m) => m,
                None => return false,
            }
        };
        self.ident = self.ident.wrapping_add(1);
        let total = 20 + payload.len();
        let mut p = Vec::with_capacity(total);
        p.extend_from_slice(&[0x45, 0, (total >> 8) as u8, total as u8, (self.ident >> 8) as u8, self.ident as u8, 0x40, 0, ttl, proto, 0, 0]);
        p.extend_from_slice(&self.ip);
        p.extend_from_slice(&dst);
        let c = checksum(&p);
        p[10..12].copy_from_slice(&c.to_be_bytes());
        p.extend_from_slice(payload);
        self.frame(nic, to, 0x0800, &p)
    }

    fn send_udp(&mut self, nic: &mut dyn Nic, dst: Ip, sport: u16, dport: u16, ttl: u8, data: &[u8], now: u64) -> bool {
        let len = 8 + data.len();
        let mut u = Vec::with_capacity(len);
        u.extend_from_slice(&sport.to_be_bytes());
        u.extend_from_slice(&dport.to_be_bytes());
        u.extend_from_slice(&(len as u16).to_be_bytes());
        u.extend_from_slice(&[0, 0]);
        u.extend_from_slice(data);
        let c = transport_checksum(self.ip, dst, 17, &u);
        u[6..8].copy_from_slice(&(if c == 0 { 0xFFFF } else { c }).to_be_bytes());
        self.send_ip(nic, dst, 17, ttl, &u, now)
    }

    // ---- the address ----------------------------------------------------------------------

    /// The cable went in (or the network was switched on): start again from nothing.
    pub fn up(&mut self, now: u64) {
        self.ip = [0; 4];
        self.mask = [0; 4];
        self.arp.clear();
        self.asked.clear();
        self.conns.clear();
        self.browser = mdns::Browser::new();
        self.xid = self.random();
        self.addressing = Addressing::Asking(0, now);
    }

    pub fn down(&mut self) {
        self.addressing = Addressing::Down;
        self.ip = [0; 4];
        self.mask = [0; 4];
        self.conns.clear();
        self.browser = mdns::Browser::new();
    }

    /// A DHCP message: asking who's there (1) or asking for an address (3).
    fn dhcp(&mut self, nic: &mut dyn Nic, kind: u8, want: Option<(Ip, Ip)>, now: u64) {
        let mut m = vec![0u8; 240];
        m[0] = 1; // a request
        m[1] = 1; // Ethernet
        m[2] = 6;
        m[4..8].copy_from_slice(&self.xid.to_be_bytes());
        // (Answer by broadcast: there's no address to answer to yet.)
        m[10] = 0x80;
        m[28..34].copy_from_slice(&self.mac);
        m[236..240].copy_from_slice(&[99, 130, 83, 99]);
        m.extend_from_slice(&[53, 1, kind]);
        if let Some((ip, server)) = want {
            m.extend_from_slice(&[50, 4]);
            m.extend_from_slice(&ip);
            m.extend_from_slice(&[54, 4]);
            m.extend_from_slice(&server);
        }
        // What's asked for: the range of this network and how long the address is good
        // for. Not the router, not name servers: Theos has no use for a way out.
        m.extend_from_slice(&[55, 3, 1, 51, 58]);
        m.push(255);
        m.resize(m.len().max(300), 0);
        // (From no address, to everyone: sent without the usual checks.)
        let saved = (self.ip, self.addressing);
        self.ip = [0; 4];
        self.send_udp(nic, BROADCAST, 68, 67, 1, &m, now);
        (self.ip, self.addressing) = saved;
    }

    fn dhcp_in(&mut self, nic: &mut dyn Nic, m: &[u8], now: u64) {
        if m.len() < 240 || m[0] != 2 || m[4..8] != self.xid.to_be_bytes() || m[28..34] != self.mac || m[236..240] != [99, 130, 83, 99] {
            return;
        }
        let yours: Ip = [m[16], m[17], m[18], m[19]];
        let (mut kind, mut mask, mut lease, mut renew, mut server) = (0u8, None, 3600u32, None, None);
        let mut i = 240;
        while i < m.len() && m[i] != 255 {
            if m[i] == 0 {
                i += 1;
                continue;
            }
            let Some(&len) = m.get(i + 1) else { break };
            let Some(v) = m.get(i + 2..i + 2 + len as usize) else { break };
            match (m[i], v.len()) {
                (53, 1) => kind = v[0],
                (1, 4) => mask = Some([v[0], v[1], v[2], v[3]]),
                (51, 4) => lease = u32::from_be_bytes([v[0], v[1], v[2], v[3]]),
                (58, 4) => renew = Some(u32::from_be_bytes([v[0], v[1], v[2], v[3]])),
                (54, 4) => server = Some([v[0], v[1], v[2], v[3]]),
                // (The router, the name servers and everything else: not read.)
                _ => {}
            }
            i += 2 + len as usize;
        }
        let Some(server) = server else { return };
        match (self.addressing, kind) {
            // An offer: ask that server for it.
            (Addressing::Asking(..) | Addressing::Probing(..) | Addressing::Own { .. }, 2) if yours != [0; 4] => {
                self.addressing = Addressing::Requesting(yours, server, 0, now + 1000);
                self.dhcp(nic, 3, Some((yours, server)), now);
            }
            // Confirmed: the address is ours for a while.
            (Addressing::Requesting(ip, s, ..), 5) if yours == ip && s == server => self.lease(ip, mask, server, lease, renew, now),
            (Addressing::Leased { server: s, .. }, 5) if yours == self.ip && s == server => self.lease(yours, mask, server, lease, renew, now),
            // Refused: start again.
            (Addressing::Requesting(..) | Addressing::Leased { .. }, 6) => {
                self.ip = [0; 4];
                self.mask = [0; 4];
                self.xid = self.random();
                self.addressing = Addressing::Asking(0, now + 1000);
            }
            _ => {}
        }
    }

    fn lease(&mut self, ip: Ip, mask: Option<Ip>, server: Ip, lease: u32, renew: Option<u32>, now: u64) {
        let fresh = self.ip != ip;
        self.ip = ip;
        // (A server that gives no range: the usual one for its kind of address.)
        self.mask = mask.unwrap_or(if ip[0] < 128 { [255, 0, 0, 0] } else if ip[0] < 192 { [255, 255, 0, 0] } else { [255, 255, 255, 0] });
        let lease = (lease as u64).clamp(60, 30 * 86400) * 1000;
        let renew = renew.map_or(lease / 2, |r| (r as u64 * 1000).clamp(30_000, lease));
        self.addressing = Addressing::Leased { server, until: now + lease, renew: now + renew };
        if fresh {
            self.arp.clear();
            self.browser.restart(now);
        }
    }

    /// The link-local address to try next (169.254.1.0 to 169.254.254.255).
    fn link_local(&mut self) -> Ip {
        let r = self.random();
        [169, 254, 1 + (r >> 8) as u8 % 254, r as u8]
    }

    fn address_tick(&mut self, nic: &mut dyn Nic, now: u64) {
        match self.addressing {
            Addressing::Down => {}
            Addressing::Asking(n, at) if now >= at => {
                // (Half a minute in all: a switch may hold a new cable's traffic back for
                // that long while it works out where the cable goes.)
                if n >= 6 {
                    // Nobody hands out addresses here (a cable straight to a printer, say):
                    // take one from the link-local range, if nobody else has it.
                    self.ip = self.link_local();
                    self.mask = [0; 4];
                    self.addressing = Addressing::Probing(0, now);
                } else {
                    self.dhcp(nic, 1, None, now);
                    self.addressing = Addressing::Asking(n + 1, now + (1000u64 << n).min(8000));
                }
            }
            Addressing::Requesting(ip, server, n, at) if now >= at => {
                if n >= 3 {
                    self.xid = self.random();
                    self.addressing = Addressing::Asking(0, now);
                } else {
                    self.dhcp(nic, 3, Some((ip, server)), now);
                    self.addressing = Addressing::Requesting(ip, server, n + 1, now + 2000);
                }
            }
            Addressing::Probing(n, at) if now >= at => {
                if n >= 3 {
                    self.mask = [255, 255, 0, 0];
                    self.addressing = Addressing::Own { retry: now + 15_000 };
                    self.own_since = now;
                    // Tell the link whose address this is now.
                    let p = self.arp_packet(1, [0; 6], self.ip, self.ip);
                    self.frame(nic, [0xFF; 6], 0x0806, &p);
                    self.browser.restart(now);
                } else {
                    // "Does anyone have this address?", asked as nobody.
                    let p = self.arp_packet(1, [0; 6], self.ip, [0; 4]);
                    self.frame(nic, [0xFF; 6], 0x0806, &p);
                    self.addressing = Addressing::Probing(n + 1, now + 400 + (self.random() % 400) as u64);
                }
            }
            Addressing::Own { retry } if now >= retry => {
                // A DHCP server may have appeared since (often, every 15 seconds for the
                // first two minutes).
                self.dhcp(nic, 1, None, now);
                self.addressing = Addressing::Own { retry: now + if now < self.own_since + 120_000 { 15_000 } else { 60_000 } };
            }
            Addressing::Leased { server, until, renew } => {
                if now >= until {
                    self.up(now);
                } else if now >= renew {
                    self.dhcp(nic, 3, Some((self.ip, server)), now);
                    self.addressing = Addressing::Leased { server, until, renew: now + ((until - now) / 2).max(10_000) };
                }
            }
            _ => {}
        }
    }

    // ---- frames in ------------------------------------------------------------------------

    fn arp_in(&mut self, nic: &mut dyn Nic, p: &[u8], now: u64) {
        if p.len() < 28 || p[..6] != [0, 1, 8, 0, 6, 4] {
            return;
        }
        let op = p[7];
        let sender_mac: Mac = [p[8], p[9], p[10], p[11], p[12], p[13]];
        let sender_ip: Ip = [p[14], p[15], p[16], p[17]];
        let target_ip: Ip = [p[24], p[25], p[26], p[27]];
        if sender_mac == self.mac {
            return;
        }
        // Someone else has (or wants) the link-local address being tried: take another.
        if let Addressing::Probing(..) = self.addressing {
            if sender_ip == self.ip || (sender_ip == [0; 4] && target_ip == self.ip) {
                self.ip = self.link_local();
                self.addressing = Addressing::Probing(0, now + 200);
            }
            return;
        }
        if !self.ready() {
            return;
        }
        if sender_ip != [0; 4] && self.near(sender_ip) && sender_ip != self.ip {
            match self.arp.iter_mut().find(|e| e.0 == sender_ip) {
                Some(e) => (e.1, e.2) = (sender_mac, now),
                None => {
                    if self.arp.len() >= 64 {
                        self.arp.remove(0);
                    }
                    self.arp.push((sender_ip, sender_mac, now));
                }
            }
            self.asked.retain(|a| a.0 != sender_ip);
        }
        if op == 1 && target_ip == self.ip {
            let r = self.arp_packet(2, sender_mac, sender_ip, self.ip);
            self.frame(nic, sender_mac, 0x0806, &r);
        }
    }

    fn ip_in(&mut self, nic: &mut dyn Nic, p: &[u8], now: u64) {
        if p.len() < 20 || p[0] >> 4 != 4 {
            return;
        }
        let ihl = (p[0] & 15) as usize * 4;
        let total = u16::from_be_bytes([p[2], p[3]]) as usize;
        if ihl < 20 || total < ihl || total > p.len() || checksum(&p[..ihl]) != 0 {
            return;
        }
        // (Pieces of a packet cut up on the way: nothing on a link does that to what's used here.)
        if u16::from_be_bytes([p[6], p[7]]) & 0x3FFF != 0 {
            return;
        }
        let src: Ip = [p[12], p[13], p[14], p[15]];
        let dst: Ip = [p[16], p[17], p[18], p[19]];
        let body = &p[ihl..total];
        let proto = p[9];
        // Before there's an address, only a DHCP server's answer is of interest.
        if !self.ready() {
            if proto == 17 && body.len() >= 8 && u16::from_be_bytes([body[2], body[3]]) == 68 {
                self.dhcp_in(nic, &body[8..], now);
            }
            return;
        }
        // A DHCP server's answer while a link-local address is in use (the server is in
        // another range, by the nature of it; the message is checked against what was asked).
        if matches!(self.addressing, Addressing::Own { .. }) && proto == 17 && body.len() >= 8 && u16::from_be_bytes([body[2], body[3]]) == 68 {
            return self.dhcp_in(nic, &body[8..], now);
        }
        // From beyond the link: not heard.
        if !self.near(src) || src == BROADCAST || src[0] >= 224 {
            self.counts.dropped_far += 1;
            return;
        }
        let for_me = dst == self.ip;
        let for_all = dst == BROADCAST || dst == MDNS_GROUP || (0..4).all(|k| dst[k] | self.mask[k] == 255);
        if !for_me && !for_all {
            return;
        }
        match proto {
            17 if body.len() >= 8 => {
                let (sport, dport) = (u16::from_be_bytes([body[0], body[1]]), u16::from_be_bytes([body[2], body[3]]));
                let len = (u16::from_be_bytes([body[4], body[5]]) as usize).clamp(8, body.len());
                let data = &body[8..len];
                if body[6..8] != [0, 0] && transport_checksum(src, dst, 17, &body[..len]) != 0 {
                    return;
                }
                match dport {
                    68 => self.dhcp_in(nic, data, now),
                    MDNS_PORT if sport == MDNS_PORT || for_me => self.browser.heard(data, now),
                    _ => self.counts.ignored += 1,
                }
            }
            6 if for_me && body.len() >= 20 => {
                if transport_checksum(src, dst, 6, body) != 0 {
                    return;
                }
                let (sport, dport) = (u16::from_be_bytes([body[0], body[1]]), u16::from_be_bytes([body[2], body[3]]));
                match self.conns.iter_mut().find(|c| c.remote == (src, sport) && c.port == dport) {
                    Some(c) => c.input(body, now),
                    // Nobody here opened that: not answered at all.
                    None => self.counts.ignored += 1,
                }
            }
            _ => self.counts.ignored += 1,
        }
    }

    /// Take in what has arrived and send what's due. Call it often.
    pub fn poll(&mut self, nic: &mut dyn Nic, now: u64) {
        if self.addressing == Addressing::Down {
            return;
        }
        let mut buf = core::mem::take(&mut self.buf);
        for _ in 0..256 {
            let Some(n) = nic.receive(&mut buf) else { break };
            if n < 14 {
                continue;
            }
            self.counts.received += 1;
            let f = &buf[..n];
            // (Only what's for this card, for everyone, or for a group.)
            if f[..6] != self.mac && f[0] & 1 == 0 {
                continue;
            }
            match u16::from_be_bytes([f[12], f[13]]) {
                0x0806 => self.arp_in(nic, &f[14..], now),
                0x0800 => self.ip_in(nic, &f[14..], now),
                // (IPv6 and everything else: not for Theos.)
                _ => {}
            }
        }
        self.buf = buf;
        self.address_tick(nic, now);
        if !self.ready() {
            return;
        }
        self.arp.retain(|e| now < e.2 + 300_000);
        // Connections: what each has to send.
        for k in 0..self.conns.len() {
            let (remote, mine) = (self.conns[k].remote.0, self.ip);
            for seg in self.conns[k].output(mine, now) {
                if !self.send_ip(nic, remote, 6, 1, &seg, now) {
                    // (Not on the link, or its card address isn't known yet: it'll be sent again.)
                    let near = self.near(remote);
                    self.conns[k].unsent(now, near);
                    break;
                }
            }
        }
        // Finding printers: a question when one is due.
        if let Some(q) = self.browser.question(now) {
            self.send_udp(nic, MDNS_GROUP, MDNS_PORT, MDNS_PORT, 255, &q, now);
        }
    }

    /// Open a connection to a port of something on the link: its place in `conns`. None:
    /// it isn't on the link (refused), or there's no address yet.
    pub fn connect(&mut self, to: Ip, port: u16, now: u64) -> Option<usize> {
        if !self.ready() || !self.near(to) || to == BROADCAST || to[0] >= 224 || to == self.ip {
            if self.ready() {
                self.counts.refused_far += 1;
            }
            return None;
        }
        self.next_port = if self.next_port >= 65000 { 49152 } else { self.next_port + 1 };
        let iss = self.random();
        // (Slots of connections that are over are used again.)
        let c = tcp::Conn::open(self.next_port, (to, port), iss, now);
        match self.conns.iter().position(|c| c.gone()) {
            Some(k) => {
                self.conns[k] = c;
                Some(k)
            }
            None => {
                self.conns.push(c);
                Some(self.conns.len() - 1)
            }
        }
    }
}
