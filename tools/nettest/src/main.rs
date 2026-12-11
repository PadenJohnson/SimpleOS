//! nettest: Theos's local network (src/net) on a pretend house network: a DHCP server, a
//! printer that answers the printer-finding questions and takes a job over TCP, a cable
//! that loses frames, and strangers from the internet. Checks that addresses are got, the
//! printer is found, a job arrives whole whatever the cable loses, and above all that
//! nothing is ever sent, or listened to, beyond the link.
//!
//! Usage: cargo run --release --target <this computer>

extern crate alloc;

#[path = "../../../src/net/mod.rs"]
#[allow(dead_code)]
mod net;

use net::mdns::Kind;
use net::{Addressing, Ip, Lan, Mac, Nic};
use std::collections::VecDeque;

static mut BAD: u32 = 0;
static mut CHECKS: u32 = 0;

fn check(name: &str, ok: bool, detail: impl std::fmt::Debug) {
    unsafe { CHECKS += 1 };
    if ok {
        println!("ok    {}", name);
    } else {
        unsafe { BAD += 1 };
        println!("FAIL  {}: {:?}", name, detail);
    }
}

const ROUTER: Ip = [192, 168, 1, 1];
const PRINTER: Ip = [192, 168, 1, 50];
const ROUTER_MAC: Mac = [2, 0, 0, 0, 0, 1];
const PRINTER_MAC: Mac = [2, 0, 0, 0, 0, 50];
const THEOS_MAC: Mac = [2, 0x53, 0x4F, 0x4C, 0x4F, 0x4E];

/// The cable: what Theos sent (all of it kept, for looking through afterwards) and what's
/// on its way to Theos. Every `lose`th frame each way is lost, if not 0.
#[derive(Default)]
struct Cable {
    to_house: VecDeque<Vec<u8>>,
    to_theos: VecDeque<Vec<u8>>,
    sent: Vec<Vec<u8>>,
    lose: u32,
    count: (u32, u32),
    plugged: bool,
}

impl Nic for Cable {
    fn mac(&self) -> Mac {
        THEOS_MAC
    }
    fn link(&mut self) -> bool {
        self.plugged
    }
    fn send(&mut self, frame: &[u8]) -> bool {
        self.sent.push(frame.to_vec());
        self.count.0 += 1;
        if self.lose == 0 || self.count.0 % self.lose != 0 {
            self.to_house.push_back(frame.to_vec());
        }
        true
    }
    fn receive(&mut self, buf: &mut [u8]) -> Option<usize> {
        let f = self.to_theos.pop_front()?;
        buf[..f.len()].copy_from_slice(&f);
        Some(f.len())
    }
}

fn ip_packet(src: Ip, dst: Ip, proto: u8, ttl: u8, body: &[u8]) -> Vec<u8> {
    let total = 20 + body.len();
    let mut p = vec![0x45, 0, (total >> 8) as u8, total as u8, 0, 0, 0x40, 0, ttl, proto, 0, 0];
    p.extend_from_slice(&src);
    p.extend_from_slice(&dst);
    let c = net::checksum(&p);
    p[10..12].copy_from_slice(&c.to_be_bytes());
    p.extend_from_slice(body);
    p
}

fn frame(to: Mac, from: Mac, kind: u16, payload: &[u8]) -> Vec<u8> {
    let mut f = Vec::new();
    f.extend_from_slice(&to);
    f.extend_from_slice(&from);
    f.extend_from_slice(&kind.to_be_bytes());
    f.extend_from_slice(payload);
    f
}

fn udp(src: Ip, dst: Ip, sport: u16, dport: u16, data: &[u8]) -> Vec<u8> {
    let mut u = Vec::new();
    u.extend_from_slice(&sport.to_be_bytes());
    u.extend_from_slice(&dport.to_be_bytes());
    u.extend_from_slice(&((8 + data.len()) as u16).to_be_bytes());
    u.extend_from_slice(&[0, 0]);
    u.extend_from_slice(data);
    let c = net::transport_checksum(src, dst, 17, &u);
    u[6..8].copy_from_slice(&c.to_be_bytes());
    ip_packet(src, dst, 17, 64, &u)
}

fn tcp_seg(src: Ip, dst: Ip, sport: u16, dport: u16, seq: u32, ack: u32, flags: u8, window: u16, data: &[u8]) -> Vec<u8> {
    let syn = flags & 2 != 0;
    let mut s = Vec::new();
    s.extend_from_slice(&sport.to_be_bytes());
    s.extend_from_slice(&dport.to_be_bytes());
    s.extend_from_slice(&seq.to_be_bytes());
    s.extend_from_slice(&ack.to_be_bytes());
    s.push(if syn { 0x60 } else { 0x50 });
    s.push(flags);
    s.extend_from_slice(&window.to_be_bytes());
    s.extend_from_slice(&[0, 0, 0, 0]);
    if syn {
        s.extend_from_slice(&[2, 4, 5, 0xB4]);
    }
    s.extend_from_slice(data);
    let c = net::transport_checksum(src, dst, 6, &s);
    s[16..18].copy_from_slice(&c.to_be_bytes());
    ip_packet(src, dst, 6, 64, &s)
}

fn dns_name(out: &mut Vec<u8>, name: &[&str]) {
    for l in name {
        out.push(l.len() as u8);
        out.extend_from_slice(l.as_bytes());
    }
    out.push(0);
}

/// What a printer answers to "who prints here": its service, machine, port, what it says of
/// itself and its address, with names shortened by pointers as real ones are.
fn printer_answer(instance: &str, ttl: u32) -> Vec<u8> {
    let mut m = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 3];
    // PTR _ipp._tcp.local -> <instance>._ipp._tcp.local
    let kind_at = m.len();
    dns_name(&mut m, &["_ipp", "_tcp", "local"]);
    m.extend_from_slice(&[0, 12, 0, 1]);
    m.extend_from_slice(&ttl.to_be_bytes());
    let data = [&[instance.len() as u8][..], instance.as_bytes(), &[0xC0, kind_at as u8]].concat();
    m.extend_from_slice(&(data.len() as u16).to_be_bytes());
    let inst_at = m.len();
    m.extend_from_slice(&data);
    // SRV
    m.extend_from_slice(&[0xC0, inst_at as u8, 0, 33, 0x80, 1, 0, 0, 0, 120]);
    let host = [&[0u8, 0, 0, 0, 2, 0x77][..], &[7], b"Printer", &[0xC0, (kind_at + 10) as u8]].concat();
    m.extend_from_slice(&(host.len() as u16).to_be_bytes());
    let host_at = m.len() + 6;
    m.extend_from_slice(&host);
    // TXT
    m.extend_from_slice(&[0xC0, inst_at as u8, 0, 16, 0x80, 1, 0, 0, 0x11, 0x94]);
    let txt: Vec<u8> = ["txtvers=1", "rp=ipp/print", "ty=Acme Jet 3000", "pdl=application/pdf,image/urf,image/pwg-raster", "Color=T"].iter().flat_map(|t| [&[t.len() as u8][..], t.as_bytes()].concat()).collect();
    m.extend_from_slice(&(txt.len() as u16).to_be_bytes());
    m.extend_from_slice(&txt);
    // A
    m.extend_from_slice(&[0xC0, host_at as u8, 0, 1, 0x80, 1, 0, 0, 0, 120, 0, 4]);
    m.extend_from_slice(&PRINTER);
    m
}

/// One connection of the pretend printer's.
#[derive(Default)]
struct Session {
    port: u16,
    rcv: u32,
    una: u32,
    nxt: u32,
    got: Vec<u8>,
    out: Vec<u8>,
    answered: bool,
    fin_in: bool,
    fin_out: bool,
    last: u64,
    open: bool,
}

/// The house: a router that hands out addresses, and a printer.
struct House {
    dhcp: bool,
    /// What the router's DHCP server hands out.
    lease: u32,
    refuse: bool,
    printer_name: &'static str,
    printer_up: bool,
    /// The printer's room for data (0: its buffer is full).
    window: u16,
    s: Session,
    /// Jobs received whole.
    jobs: Vec<Vec<u8>>,
    reply: Vec<u8>,
    seen_dhcp: Vec<Vec<u8>>,
    questions: Vec<Vec<u8>>,
}

impl House {
    fn new() -> House {
        House { dhcp: true, lease: 3600, refuse: false, printer_name: "Acme Jet 3000 (study)", printer_up: true, window: 65535, s: Session::default(), jobs: Vec::new(), reply: b"HTTP/1.1 200 OK\r\nContent-Type: application/ipp\r\nContent-Length: 5000\r\n\r\n".iter().copied().chain((0..5000).map(|k| (k % 251) as u8)).collect(), seen_dhcp: Vec::new(), questions: Vec::new() }
    }

    fn poll(&mut self, c: &mut Cable, now: u64) {
        while let Some(f) = c.to_house.pop_front() {
            let kind = u16::from_be_bytes([f[12], f[13]]);
            let p = &f[14..];
            if kind == 0x0806 && p[7] == 1 {
                // Who has this address?
                let want: Ip = [p[24], p[25], p[26], p[27]];
                let who = if want == ROUTER { Some(ROUTER_MAC) } else if want == PRINTER && self.printer_up { Some(PRINTER_MAC) } else { None };
                if let Some(mac) = who {
                    let mut r = vec![0, 1, 8, 0, 6, 4, 0, 2];
                    r.extend_from_slice(&mac);
                    r.extend_from_slice(&want);
                    r.extend_from_slice(&p[8..18]);
                    self.send(c, frame(THEOS_MAC, mac, 0x0806, &r));
                }
                continue;
            }
            if kind != 0x0800 {
                continue;
            }
            let (src, dst): (Ip, Ip) = ([p[12], p[13], p[14], p[15]], [p[16], p[17], p[18], p[19]]);
            let body = &p[20..u16::from_be_bytes([p[2], p[3]]) as usize];
            match p[9] {
                17 => {
                    let (dport, data) = (u16::from_be_bytes([body[2], body[3]]), &body[8..]);
                    if dport == 67 && self.dhcp {
                        self.seen_dhcp.push(data.to_vec());
                        let kind = data[240..].windows(3).find(|w| w[0] == 53 && w[1] == 1).map(|w| w[2]).unwrap_or(0);
                        let mut r = vec![0u8; 240];
                        r[0] = 2;
                        r[1] = 1;
                        r[2] = 6;
                        r[4..8].copy_from_slice(&data[4..8]);
                        r[16..20].copy_from_slice(&[192, 168, 1, 37]);
                        r[28..34].copy_from_slice(&data[28..34]);
                        r[236..240].copy_from_slice(&[99, 130, 83, 99]);
                        let answer = match kind {
                            1 => 2,
                            3 if self.refuse => 6,
                            3 => 5,
                            _ => continue,
                        };
                        r.extend_from_slice(&[53, 1, answer, 54, 4, 192, 168, 1, 1, 1, 4, 255, 255, 255, 0]);
                        r.extend_from_slice(&[51, 4]);
                        r.extend_from_slice(&self.lease.to_be_bytes());
                        // The way out and the name servers, offered as every router does.
                        r.extend_from_slice(&[3, 4, 192, 168, 1, 1, 6, 8, 8, 8, 8, 8, 1, 1, 1, 1, 255]);
                        self.send(c, frame([0xFF; 6], ROUTER_MAC, 0x0800, &udp(ROUTER, [255; 4], 67, 68, &r)));
                    } else if dport == 5353 && dst == [224, 0, 0, 251] {
                        self.questions.push(data.to_vec());
                        if self.printer_up {
                            let a = printer_answer(self.printer_name, 4500);
                            self.send(c, frame([1, 0, 0x5E, 0, 0, 0xFB], PRINTER_MAC, 0x0800, &udp(PRINTER, [224, 0, 0, 251], 5353, 5353, &a)));
                        }
                    }
                }
                6 if dst == PRINTER && self.printer_up => self.tcp(c, src, body, now),
                _ => {}
            }
        }
        // The printer sends its reply, and again what isn't confirmed.
        let s = &mut self.s;
        if s.open {
            if s.una != s.nxt && now > s.last + 300 {
                s.nxt = s.una;
            }
            let mut n = 0;
            while ((s.nxt - s.una) as usize) < s.out.len() && n < 8 {
                let at = (s.nxt - s.una) as usize;
                let len = 1460.min(s.out.len() - at);
                let seg = tcp_seg(PRINTER, [192, 168, 1, 37], 631, s.port, s.nxt, s.rcv, 0x10, self.window, &s.out[at..at + len]);
                s.nxt += len as u32;
                s.last = now;
                n += 1;
                Self::send_to(c, frame(THEOS_MAC, PRINTER_MAC, 0x0800, &seg));
            }
            if s.answered && s.out.is_empty() && !s.fin_out {
                s.fin_out = true;
                let seg = tcp_seg(PRINTER, [192, 168, 1, 37], 631, s.port, s.nxt, s.rcv, 0x11, self.window, &[]);
                Self::send_to(c, frame(THEOS_MAC, PRINTER_MAC, 0x0800, &seg));
            }
        }
    }

    fn send(&mut self, c: &mut Cable, f: Vec<u8>) {
        Self::send_to(c, f)
    }

    fn send_to(c: &mut Cable, f: Vec<u8>) {
        c.count.1 += 1;
        if c.lose == 0 || c.count.1 % c.lose != 0 {
            c.to_theos.push_back(f);
        }
    }

    fn tcp(&mut self, c: &mut Cable, from: Ip, seg: &[u8], now: u64) {
        let (sport, dport) = (u16::from_be_bytes([seg[0], seg[1]]), u16::from_be_bytes([seg[2], seg[3]]));
        let seq = u32::from_be_bytes([seg[4], seg[5], seg[6], seg[7]]);
        let ack = u32::from_be_bytes([seg[8], seg[9], seg[10], seg[11]]);
        let flags = seg[13];
        let data = &seg[(seg[12] >> 4) as usize * 4..];
        if dport != 631 {
            // Nothing listens there.
            let r = tcp_seg(PRINTER, from, dport, sport, 0, seq.wrapping_add(1), 0x14, 0, &[]);
            return self.send(c, frame(THEOS_MAC, PRINTER_MAC, 0x0800, &r));
        }
        if flags & 2 != 0 {
            self.s = Session { port: sport, rcv: seq.wrapping_add(1), una: 5000, nxt: 5001, open: true, last: now, ..Session::default() };
            let r = tcp_seg(PRINTER, from, 631, sport, 5000, self.s.rcv, 0x12, self.window, &[]);
            self.s.una = 5001;
            return self.send(c, frame(THEOS_MAC, PRINTER_MAC, 0x0800, &r));
        }
        let s = &mut self.s;
        if !s.open || sport != s.port {
            return;
        }
        if flags & 0x10 != 0 && ack.wrapping_sub(s.una) as i32 > 0 && (ack.wrapping_sub(s.una) as usize) <= s.out.len() + 1 {
            let n = (ack - s.una) as usize;
            s.out.drain(..n.min(s.out.len()));
            s.una = ack;
            if s.nxt.wrapping_sub(s.una) as i32 <= 0 {
                s.nxt = s.una;
            }
            s.last = now;
        }
        let mut say = false;
        if !data.is_empty() {
            if seq == s.rcv && self.window as usize >= data.len() {
                s.got.extend_from_slice(data);
                s.rcv = s.rcv.wrapping_add(data.len() as u32);
            }
            say = true;
        }
        if flags & 1 != 0 && seq.wrapping_add(data.len() as u32) == s.rcv && !s.fin_in {
            s.fin_in = true;
            s.rcv = s.rcv.wrapping_add(1);
            say = true;
        }
        // A whole request (its headers say how long): the job is in, and the reply goes out.
        if !s.answered {
            if let Some(h) = s.got.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&s.got[..h]).to_lowercase();
                let len: usize = head.split("content-length:").nth(1).and_then(|v| v.lines().next()?.trim().parse().ok()).unwrap_or(0);
                if s.got.len() >= h + 4 + len {
                    s.answered = true;
                    self.jobs.push(s.got[h + 4..h + 4 + len].to_vec());
                    s.out = self.reply.clone();
                }
            }
        }
        if say {
            let r = tcp_seg(PRINTER, from, 631, s.port, s.nxt, s.rcv, 0x10, self.window, &[]);
            Self::send_to(c, frame(THEOS_MAC, PRINTER_MAC, 0x0800, &r));
        }
    }
}

struct World {
    lan: Lan,
    cable: Cable,
    house: House,
    now: u64,
}

impl World {
    fn new() -> World {
        let mut w = World { lan: Lan::new(THEOS_MAC, 12345), cable: Cable { plugged: true, ..Cable::default() }, house: House::new(), now: 1000 };
        w.lan.up(w.now);
        w
    }
    /// Let `ms` milliseconds pass.
    fn run(&mut self, ms: u64) {
        for _ in 0..ms {
            self.lan.poll(&mut self.cable, self.now);
            self.house.poll(&mut self.cable, self.now);
            self.now += 1;
        }
    }
    /// Until `done`, or `ms` have passed: whether it was done.
    fn until(&mut self, ms: u64, done: impl Fn(&World) -> bool) -> bool {
        for _ in 0..ms {
            if done(self) {
                return true;
            }
            self.run(1);
        }
        done(self)
    }
    /// A frame arrives for Theos from somewhere.
    fn inject(&mut self, f: Vec<u8>) {
        self.cable.to_theos.push_back(f);
    }
    /// One HTTP exchange with the printer, as printing does it: the reply's bytes.
    fn job(&mut self, body: &[u8]) -> Result<Vec<u8>, &'static str> {
        let k = self.lan.connect(PRINTER, 631, self.now).ok_or("refused here")?;
        let mut data = format!("POST /ipp/print HTTP/1.1\r\nHost: 192.168.1.50\r\nContent-Type: application/ipp\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
        data.extend_from_slice(body);
        let mut at = 0;
        let mut reply = Vec::new();
        for _ in 0..600_000 {
            self.run(1);
            let c = &mut self.lan.conns[k];
            if let Some(e) = c.error {
                return Err(e);
            }
            if c.is_open() && at < data.len() {
                at += c.write(&data[at..]);
            }
            reply.extend(c.take());
            if c.ended() {
                c.close();
                if c.gone() {
                    return Ok(reply);
                }
            }
        }
        Err("it took too long")
    }
}

/// The IPv4 packets among the frames Theos sent: (to, protocol, hop limit).
fn sent_ip(c: &Cable) -> Vec<(Ip, u8, u8)> {
    c.sent.iter().filter(|f| f[12..14] == [8, 0]).map(|f| ([f[30], f[31], f[32], f[33]], f[23], f[22])).collect()
}

fn addresses() {
    let mut w = World::new();
    let got = w.until(5000, |w| w.lan.ready());
    check("an address from the house's DHCP server", got && w.lan.ip == [192, 168, 1, 37] && w.lan.mask == [255, 255, 255, 0] && matches!(w.lan.addressing, Addressing::Leased { server: ROUTER, .. }), (w.lan.ip, w.lan.addressing));
    // What was asked of the server: the network's range and the lease, not the way out.
    let asked: Vec<u8> = w.house.seen_dhcp.iter().flat_map(|m| {
        let mut i = 240;
        let mut list = Vec::new();
        while i + 1 < m.len() && m[i] != 255 {
            if m[i] == 0 {
                i += 1;
                continue;
            }
            if m[i] == 55 {
                list.extend_from_slice(&m[i + 2..i + 2 + m[i + 1] as usize]);
            }
            i += 2 + m[i + 1] as usize;
        }
        list
    }).collect();
    let options: Vec<u8> = w.house.seen_dhcp.iter().flat_map(|m| {
        let mut i = 240;
        let mut list = Vec::new();
        while i + 1 < m.len() && m[i] != 255 {
            if m[i] == 0 {
                i += 1;
                continue;
            }
            list.push(m[i]);
            i += 2 + m[i + 1] as usize;
        }
        list
    }).collect();
    check("the DHCP server isn't asked for a router or name servers, nor told a name", !asked.is_empty() && !asked.contains(&3) && !asked.contains(&6) && !asked.contains(&15) && !options.contains(&12), (&asked, &options));
    // Near and far.
    let l = &w.lan;
    let near = [[192, 168, 1, 50], [192, 168, 1, 1], [169, 254, 7, 7], [224, 0, 0, 251], [255, 255, 255, 255]];
    let far = [[8, 8, 8, 8], [1, 1, 1, 1], [192, 168, 2, 50], [10, 0, 0, 1], [224, 0, 1, 1], [239, 255, 255, 250], [127, 0, 0, 1], [0, 0, 0, 0], [172, 16, 0, 1]];
    check("the rule: this network, link-local, the link's broadcast and group addresses are near; all else is far", near.iter().all(|a| l.near(*a)) && far.iter().all(|a| !l.near(*a)), far.iter().filter(|a| l.near(**a)).collect::<Vec<_>>());
    // The lease is renewed before it runs out.
    w.house.lease = 120;
    w.house.seen_dhcp.clear();
    let mut w2 = World::new();
    w2.house.lease = 120;
    w2.until(5000, |w| w.lan.ready());
    let n = w2.house.seen_dhcp.len();
    w2.run(70_000);
    check("the address is asked for again halfway through its time", w2.house.seen_dhcp.len() == n + 1 && w2.lan.ready() && w2.lan.ip == [192, 168, 1, 37], (n, w2.house.seen_dhcp.len()));
    // No DHCP server at all (a cable straight to a printer): a link-local address.
    let mut w = World::new();
    w.house.dhcp = false;
    let got = w.until(60_000, |w| w.lan.ready());
    let ip = w.lan.ip;
    check("with no DHCP server, a link-local address of its own after asking who has it", got && ip[0] == 169 && ip[1] == 254 && (1..=254).contains(&ip[2]) && w.lan.mask == [255, 255, 0, 0] && matches!(w.lan.addressing, Addressing::Own { .. }), (ip, w.lan.addressing));
    let probes = w.cable.sent.iter().filter(|f| f[12..14] == [8, 6] && f[28..32] == [0, 0, 0, 0] && f[38..42] == ip).count();
    check("the link-local address was asked about three times first", probes == 3, probes);
    // Someone already has the address being tried: another is taken.
    let mut w = World::new();
    w.house.dhcp = false;
    w.until(60_000, |w| matches!(w.lan.addressing, Addressing::Probing(1, _)));
    let first = w.lan.ip;
    let mut claim = vec![0, 1, 8, 0, 6, 4, 0, 2];
    claim.extend_from_slice(&PRINTER_MAC);
    claim.extend_from_slice(&first);
    claim.extend_from_slice(&[0; 6]);
    claim.extend_from_slice(&[0; 4]);
    w.inject(frame([0xFF; 6], PRINTER_MAC, 0x0806, &claim));
    w.until(60_000, |w| w.lan.ready());
    check("an address someone else has is left alone", w.lan.ready() && w.lan.ip != first && w.lan.ip[0] == 169, (first, w.lan.ip));
    // A server appears later: its address replaces the link-local one.
    w.house.dhcp = true;
    let got = w.until(20_000, |w| w.lan.ip == [192, 168, 1, 37]);
    check("a DHCP server that appears later is used", got && matches!(w.lan.addressing, Addressing::Leased { .. }), w.lan.addressing);
    // Refused by the server: start again, no address kept.
    let mut w = World::new();
    w.house.refuse = true;
    w.run(20_000);
    check("an address the server refuses isn't used", !w.lan.ready() && w.lan.ip == [0; 4], w.lan.addressing);
}

fn finding() {
    let mut w = World::new();
    w.until(5000, |w| w.lan.ready());
    let found = w.until(4000, |w| w.lan.browser.services.iter().any(|s| s.complete()));
    let s = w.lan.browser.services.first().cloned();
    check("the printer is found by asking the link", found && s.as_ref().is_some_and(|s| s.kind == Kind::Ipp && s.name == "Acme Jet 3000 (study)" && s.port == 631 && s.ip == Some(PRINTER) && s.host == "printer.local" && s.txt("rp") == Some("ipp/print") && s.txt("ty") == Some("Acme Jet 3000") && s.txt("Color") == Some("T")), &s);
    // The question: three kinds of service, to the group address, hop limit 255.
    let q = w.house.questions.first().cloned().unwrap_or_default();
    let text = String::from_utf8_lossy(&q).to_string();
    check("the question asks for printers, scanners and raw printing, and nothing about Theos", q.len() > 12 && q[2] & 0x80 == 0 && q[4..6] == [0, 3] && q[6..12] == [0; 6] && text.contains("_ipp") && text.contains("_uscan") && text.contains("_pdl-datastream"), text);
    let groups: Vec<(Ip, u8, u8)> = sent_ip(&w.cable).into_iter().filter(|p| p.0 == [224, 0, 0, 251]).collect();
    check("questions go to the link's group address only", !groups.is_empty() && groups.iter().all(|p| p.1 == 17 && p.2 == 255), groups.len());
    // Asked after 1, 2, 4 and 8 seconds, then seldom.
    w.run(20_000);
    let n = w.house.questions.len();
    check("asked a few times at first, then left in peace", (4..=6).contains(&n), n);
    // A name with dots and other letters in it.
    w.house.printer_name = "Küche 2.OG — Drucker";
    w.lan.browser.look_now(w.now);
    w.run(1500);
    check("a name with dots and accents is kept whole", w.lan.browser.services.iter().any(|s| s.name == "Küche 2.OG — Drucker"), w.lan.browser.services.iter().map(|s| s.name.clone()).collect::<Vec<_>>());
    // It says goodbye.
    let bye = printer_answer("Küche 2.OG — Drucker", 0);
    w.inject(frame([1, 0, 0x5E, 0, 0, 0xFB], PRINTER_MAC, 0x0800, &udp(PRINTER, [224, 0, 0, 251], 5353, 5353, &bye)));
    w.house.printer_up = false;
    w.run(50);
    check("a printer that says goodbye is taken off the list", !w.lan.browser.services.iter().any(|s| s.name.starts_with("Küche")), w.lan.browser.services.len());
    // One that just stops answering goes after a while.
    w.lan.browser.watched = true;
    w.run(400_000);
    check("a printer that stops answering goes from the list in time", w.lan.browser.services.is_empty(), w.lan.browser.services.len());
    // Rubbish doesn't upset it.
    let mut dice = 7u32;
    for n in 0..3000 {
        let mut m = printer_answer("Acme", 100);
        for _ in 0..4 {
            dice = dice.wrapping_mul(1103515245).wrapping_add(12345);
            let at = (dice >> 8) as usize % m.len();
            m[at] = (dice >> 20) as u8;
        }
        m.truncate(m.len() - (n % 40));
        w.lan.browser.heard(&m, w.now);
    }
    check("damaged answers are survived", true, ());
}

fn printing() {
    let mut w = World::new();
    w.until(5000, |w| w.lan.ready());
    let job: Vec<u8> = (0..300_000u32).map(|k| (k.wrapping_mul(2654435761) >> 24) as u8).collect();
    let t0 = w.now;
    let reply = w.job(&job);
    check("a 300 KB job arrives whole, and the reply comes back", w.house.jobs.len() == 1 && w.house.jobs[0] == job && reply.as_ref().is_ok_and(|r| *r == w.house.reply), (w.house.jobs.len(), reply.as_ref().map(|r| r.len())));
    println!("      (it took {} ms of the pretend network's time)", w.now - t0);
    // A cable that loses every ninth frame each way.
    let mut w = World::new();
    w.until(5000, |w| w.lan.ready());
    w.cable.lose = 9;
    let t0 = w.now;
    let reply = w.job(&job);
    check("the same through a cable that loses one frame in nine each way", w.house.jobs.len() == 1 && w.house.jobs[0] == job && reply.as_ref().is_ok_and(|r| *r == w.house.reply), (w.house.jobs.len(), reply.as_ref().map(|r| r.len())));
    println!("      (it took {} ms)", w.now - t0);
    // A printer whose buffer is full for a while.
    let mut w = World::new();
    w.until(5000, |w| w.lan.ready());
    w.house.window = 0;
    let k = w.lan.connect(PRINTER, 631, w.now).unwrap();
    w.run(200);
    w.lan.conns[k].write(b"POST / HTTP/1.1\r\nContent-Length: 3\r\n\r\nabc");
    w.run(3000);
    let stalled = w.house.jobs.is_empty() && w.lan.conns[k].error.is_none();
    w.house.window = 65535;
    let done = w.until(20_000, |w| !w.house.jobs.is_empty());
    check("a printer with no room is waited for, and carried on with when it has some", stalled && done && w.house.jobs[0] == b"abc", (stalled, done));
    // A port nothing listens on, and a machine that isn't there.
    let mut w = World::new();
    w.until(5000, |w| w.lan.ready());
    let k = w.lan.connect(PRINTER, 9100, w.now).unwrap();
    w.until(3000, |w| w.lan.conns[k].gone());
    check("a closed port: refused, said so at once", w.lan.conns[k].error == Some("it refused the connection"), w.lan.conns[k].error);
    let k = w.lan.connect([192, 168, 1, 99], 631, w.now).unwrap();
    let t0 = w.now;
    w.until(60_000, |w| w.lan.conns[k].gone());
    check("a machine that isn't there: given up on within half a minute", w.lan.conns[k].error.is_some() && w.now - t0 < 30_000, (w.lan.conns[k].error, w.now - t0));
    // The printer is switched off in the middle of a job.
    let mut w = World::new();
    w.until(5000, |w| w.lan.ready());
    let k = w.lan.connect(PRINTER, 631, w.now).unwrap();
    w.run(100);
    w.lan.conns[k].write(&job[..200_000]);
    w.run(3);
    w.house.printer_up = false;
    let t0 = w.now;
    w.until(200_000, |w| w.lan.conns[k].gone());
    check("a printer switched off mid-job: given up on, with the reason", w.lan.conns[k].error == Some("it stopped answering") && w.now - t0 < 120_000, (w.lan.conns[k].error, w.now - t0));
}

fn never_the_internet() {
    let mut w = World::new();
    w.until(5000, |w| w.lan.ready());
    w.run(3000);
    let before = w.cable.sent.len();
    // Asked to connect far away: refused here, and not one frame goes out.
    let far: [Ip; 5] = [[8, 8, 8, 8], [93, 184, 216, 34], [192, 168, 2, 9], [10, 1, 2, 3], [224, 0, 1, 1]];
    let refused = far.iter().all(|a| w.lan.connect(*a, 443, w.now).is_none());
    let sent = far.iter().any(|a| w.lan.send_ip(&mut w.cable, *a, 17, 64, b"hello", w.now));
    w.run(2000);
    let frames: Vec<&Vec<u8>> = w.cable.sent[before..].iter().filter(|f| f[12..14] == [8, 0] && f[30..34] != [224, 0, 0, 251]).collect();
    check("connecting or sending beyond the link is refused, and nothing goes out", refused && !sent && frames.is_empty() && w.lan.counts.refused_far >= 10, (refused, sent, frames.len(), w.lan.counts.refused_far));
    // Strangers: from the internet (through the router), and from the link itself.
    let before = w.cable.sent.len();
    let me = w.lan.ip;
    let from_far = [8, 8, 8, 8];
    w.inject(frame(THEOS_MAC, ROUTER_MAC, 0x0800, &tcp_seg(from_far, me, 443, 50000, 1, 0, 0x02, 65535, &[])));
    w.inject(frame(THEOS_MAC, ROUTER_MAC, 0x0800, &udp(from_far, me, 53, 5353, &printer_answer("Evil", 100))));
    w.inject(frame(THEOS_MAC, ROUTER_MAC, 0x0800, &ip_packet(from_far, me, 1, 64, &[8, 0, 0xF7, 0xFF, 0, 0, 0, 0])));
    // A neighbour tries every door, and pings.
    for port in [22u16, 80, 139, 445, 631, 5353, 8080] {
        w.inject(frame(THEOS_MAC, PRINTER_MAC, 0x0800, &tcp_seg(PRINTER, me, 40000, port, 77, 0, 0x02, 65535, &[])));
    }
    w.inject(frame(THEOS_MAC, PRINTER_MAC, 0x0800, &ip_packet(PRINTER, me, 1, 64, &[8, 0, 0xF7, 0xFF, 0, 0, 0, 0])));
    w.inject(frame(THEOS_MAC, PRINTER_MAC, 0x0800, &udp(PRINTER, me, 9999, 137, b"anyone?")));
    w.run(500);
    let answers = w.cable.sent[before..].iter().filter(|f| f[12..14] == [8, 0] && f[30..34] != [224, 0, 0, 251]).count();
    check("strangers get no answer: not from the internet, not a neighbour knocking or pinging", answers == 0 && w.lan.counts.dropped_far == 3 && w.lan.counts.ignored >= 9 && !w.lan.browser.services.iter().any(|s| s.name == "Evil"), (answers, w.lan.counts));
    // Print something, then look at every packet Theos ever sent.
    let job = vec![7u8; 50_000];
    let _ = w.job(&job);
    let all = sent_ip(&w.cable);
    let on_link = all.iter().all(|p| p.0 == [255; 4] || p.0 == [224, 0, 0, 251] || (p.0[..3] == [192, 168, 1]));
    let hops = all.iter().all(|p| if p.0 == [224, 0, 0, 251] { p.2 == 255 } else { p.2 == 1 });
    let kinds = all.iter().all(|p| p.1 == 6 || p.1 == 17);
    let v6 = w.cable.sent.iter().any(|f| f[12..14] == [0x86, 0xDD]);
    check("every packet Theos sent stayed on the link, with a hop limit of 1 (255 to the group address)", all.len() > 30 && on_link && hops && kinds && !v6, (all.len(), on_link, hops, kinds, v6));
    // Told to stop: silence.
    w.lan.down();
    let before = w.cable.sent.len();
    w.run(5000);
    check("switched off, it sends nothing at all", w.cable.sent.len() == before, w.cable.sent.len() - before);
}

fn main() {
    addresses();
    finding();
    printing();
    never_the_internet();
    let (bad, checks) = unsafe { (BAD, CHECKS) };
    println!("{} checks, {} failed", checks, bad);
    std::process::exit(if bad > 0 { 1 } else { 0 });
}
