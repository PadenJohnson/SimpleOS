//! Finding the printers and scanners on the link, the way AirPrint and every "driverless"
//! system does: by asking the link itself. A question for a kind of service goes to a group
//! address every device on the link listens to (multicast DNS, RFC 6762); each printer
//! answers with its name, the machine it's on, the port, a list of what it can do, and its
//! address (DNS service discovery, RFC 6763). No name server is involved, and nothing
//! leaves the link: the group address is one routers never pass on.
//!
//! Theos only asks. It announces nothing about itself and answers no questions.

use alloc::string::String;
use alloc::vec::Vec;

use super::Ip;

/// What a service found is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Printing by IPP ("_ipp._tcp"): what AirPrint and IPP Everywhere printers offer.
    Ipp,
    /// Scanning by eSCL ("_uscan._tcp"): AirScan.
    Scan,
    /// Print data straight to a port ("_pdl-datastream._tcp", usually 9100): older
    /// network printers.
    Raw,
}

const KINDS: [(Kind, &str); 3] = [(Kind::Ipp, "_ipp._tcp.local"), (Kind::Scan, "_uscan._tcp.local"), (Kind::Raw, "_pdl-datastream._tcp.local")];

#[derive(Clone, Debug)]
pub struct Service {
    pub kind: Kind,
    /// The name its owner gave it ("HP LaserJet in the study").
    pub name: String,
    /// Its whole name on the link, lower case (what the records are matched by).
    full: String,
    pub host: String,
    pub port: u16,
    pub ip: Option<Ip>,
    /// What it says about itself ("ty": the model, "rp": where to send jobs, "pdl": the
    /// formats it takes, ...).
    pub txt: Vec<(String, String)>,
    /// When it was last heard from, and how many questions have gone unanswered since.
    pub seen: u64,
    unanswered: u8,
}

impl Service {
    pub fn txt(&self, key: &str) -> Option<&str> {
        self.txt.iter().find(|t| t.0.eq_ignore_ascii_case(key)).map(|t| t.1.as_str())
    }

    /// Enough is known to connect to it.
    pub fn complete(&self) -> bool {
        self.ip.is_some() && self.port != 0
    }
}

pub struct Browser {
    pub services: Vec<Service>,
    hosts: Vec<(String, Ip)>,
    /// Questions asked since the last (re)start, and when the next is due.
    asked: u32,
    next: u64,
    /// Something is looking at the list: ask more often.
    pub watched: bool,
    /// Counts up whenever the list changes.
    pub changes: u32,
}

/// A name from a DNS message at `at` (following the pointers that save repeating names),
/// lower case with dots between its parts (a dot inside a part is kept as it is: only the
/// first part of a service's name can have one). Also where the name ends in the message.
fn name_at(msg: &[u8], mut at: usize) -> Option<(String, Vec<String>, usize)> {
    let mut labels: Vec<String> = Vec::new();
    let mut end = None;
    let mut jumps = 0;
    loop {
        let len = *msg.get(at)? as usize;
        if len == 0 {
            at += 1;
            break;
        }
        if len & 0xC0 == 0xC0 {
            let to = (len & 0x3F) << 8 | *msg.get(at + 1)? as usize;
            end.get_or_insert(at + 2);
            jumps += 1;
            if jumps > 16 || to >= msg.len() {
                return None;
            }
            at = to;
            continue;
        }
        if len > 63 {
            return None;
        }
        let label = msg.get(at + 1..at + 1 + len)?;
        labels.push(String::from_utf8_lossy(label).into_owned());
        at += 1 + len;
        if labels.len() > 32 {
            return None;
        }
    }
    let full = labels.iter().map(|l| l.to_lowercase()).collect::<Vec<_>>().join(".");
    Some((full, labels, end.unwrap_or(at)))
}

fn put_name(out: &mut Vec<u8>, name: &str) {
    for label in name.split('.') {
        out.push(label.len() as u8);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
}

impl Browser {
    pub fn new() -> Browser {
        Browser { services: Vec::new(), hosts: Vec::new(), asked: 0, next: u64::MAX, watched: false, changes: 0 }
    }

    /// The network is (newly) there: forget what was known and start asking.
    pub fn restart(&mut self, now: u64) {
        if !self.services.is_empty() {
            self.changes += 1;
        }
        self.services.clear();
        self.hosts.clear();
        self.asked = 0;
        self.next = now + 300;
    }

    /// Ask again now (someone pressed "Look again", or opened the list).
    pub fn look_now(&mut self, now: u64) {
        if self.next != u64::MAX {
            self.asked = self.asked.min(1);
            self.next = now;
        }
    }

    /// The question to send now, if one is due: who offers printing or scanning, and the
    /// address of any machine that has been named without one.
    pub fn question(&mut self, now: u64) -> Option<Vec<u8>> {
        if now < self.next {
            return None;
        }
        // After 1, 2, 4 and 8 seconds, then every minute while the list is looked at and
        // every five otherwise.
        self.next = now + match self.asked {
            n @ 0..=3 => 1000 << n,
            _ if self.watched => 60_000,
            _ => 300_000,
        };
        self.asked += 1;
        // What hasn't answered several questions running, for some minutes, has gone.
        let before = self.services.len();
        for s in self.services.iter_mut() {
            s.unanswered = s.unanswered.saturating_add(1);
        }
        self.services.retain(|s| s.unanswered < 4 || now < s.seen + 180_000);
        if self.services.len() != before {
            self.changes += 1;
        }
        let lost: Vec<String> = self.services.iter().filter(|s| s.ip.is_none() && !s.host.is_empty()).map(|s| s.host.clone()).collect();
        let mut q = Vec::new();
        q.extend_from_slice(&[0, 0, 0, 0]);
        q.extend_from_slice(&((KINDS.len() + lost.len().min(4)) as u16).to_be_bytes());
        q.extend_from_slice(&[0; 6]);
        // (The first two ask to be answered straight back, which gets through where a
        // switch doesn't pass group traffic on properly.)
        let class: u16 = if self.asked <= 2 { 0x8001 } else { 1 };
        for (_, name) in KINDS {
            put_name(&mut q, name);
            q.extend_from_slice(&[0, 12]);
            q.extend_from_slice(&class.to_be_bytes());
        }
        for host in lost.iter().take(4) {
            put_name(&mut q, host);
            q.extend_from_slice(&[0, 1]);
            q.extend_from_slice(&class.to_be_bytes());
        }
        Some(q)
    }

    fn service(&mut self, full: &str, labels: &[String], now: u64) -> Option<&mut Service> {
        let kind = KINDS.iter().find(|k| full.ends_with(k.1) && full.len() > k.1.len() + 1)?.0;
        if !self.services.iter().any(|s| s.full == full) {
            if self.services.len() >= 64 {
                return None;
            }
            self.services.push(Service { kind, name: labels.first().cloned().unwrap_or_default(), full: String::from(full), host: String::new(), port: 0, ip: None, txt: Vec::new(), seen: now, unanswered: 0 });
            self.changes += 1;
        }
        let s = self.services.iter_mut().find(|s| s.full == full)?;
        s.seen = now;
        s.unanswered = 0;
        Some(s)
    }

    /// A multicast DNS message arrived.
    pub fn heard(&mut self, msg: &[u8], now: u64) {
        // Only answers.
        if msg.len() < 12 || msg[2] & 0x80 == 0 {
            return;
        }
        let questions = u16::from_be_bytes([msg[4], msg[5]]) as usize;
        let records = (6..12).step_by(2).map(|k| u16::from_be_bytes([msg[k], msg[k + 1]]) as usize).sum::<usize>();
        // Services that say in this message that they're leaving.
        let mut leaving: Vec<String> = Vec::new();
        let mut at = 12;
        for _ in 0..questions {
            let Some((_, _, end)) = name_at(msg, at) else { return };
            at = end + 4;
        }
        for _ in 0..records.min(256) {
            let Some((name, labels, end)) = name_at(msg, at) else { return };
            let Some(head) = msg.get(end..end + 10) else { return };
            let kind = u16::from_be_bytes([head[0], head[1]]);
            let ttl = u32::from_be_bytes([head[4], head[5], head[6], head[7]]);
            let len = u16::from_be_bytes([head[8], head[9]]) as usize;
            let data_at = end + 10;
            let Some(data) = msg.get(data_at..data_at + len) else { return };
            at = data_at + len;
            match kind {
                // "This kind of service: that one is here" (or, with no time to live: has gone).
                12 => {
                    let Some((full, labels, _)) = name_at(msg, data_at) else { continue };
                    if ttl == 0 {
                        let before = self.services.len();
                        self.services.retain(|s| s.full != full);
                        if self.services.len() != before {
                            self.changes += 1;
                        }
                        leaving.push(full);
                    } else if KINDS.iter().any(|k| k.1 == name) {
                        self.service(&full, &labels, now);
                    }
                }
                // (Nothing more about one that's leaving.)
                33 | 16 if ttl == 0 || leaving.contains(&name) => {}
                // Which machine and port.
                33 if len >= 7 => {
                    let Some((host, _, _)) = name_at(msg, data_at + 6) else { continue };
                    let port = u16::from_be_bytes([data[4], data[5]]);
                    let ip = self.hosts.iter().find(|h| h.0 == host).map(|h| h.1);
                    if let Some(s) = self.service(&name, &labels, now) {
                        if s.host != host || s.port != port || (s.ip.is_none() && ip.is_some()) {
                            s.host = host;
                            s.port = port;
                            s.ip = ip.or(s.ip);
                            self.changes += 1;
                        }
                    }
                }
                // What it says about itself: "key=value" strings, each with its length before it.
                16 => {
                    let mut txt = Vec::new();
                    let mut i = 0;
                    while i < data.len() {
                        let n = data[i] as usize;
                        let Some(item) = data.get(i + 1..i + 1 + n) else { break };
                        let text = String::from_utf8_lossy(item);
                        if let Some((k, v)) = text.split_once('=') {
                            txt.push((String::from(k), String::from(v)));
                        }
                        i += 1 + n;
                    }
                    if let Some(s) = self.service(&name, &labels, now) {
                        if s.txt != txt {
                            s.txt = txt;
                            self.changes += 1;
                        }
                    }
                }
                // A machine's address.
                1 if len == 4 => {
                    let ip = [data[0], data[1], data[2], data[3]];
                    match self.hosts.iter().position(|h| h.0 == name) {
                        Some(k) => self.hosts[k].1 = ip,
                        None if self.hosts.len() < 64 => self.hosts.push((name.clone(), ip)),
                        None => {}
                    }
                    for s in self.services.iter_mut().filter(|s| s.host == name && s.ip != Some(ip)) {
                        s.ip = Some(ip);
                        self.changes += 1;
                    }
                }
                _ => {}
            }
        }
    }
}
