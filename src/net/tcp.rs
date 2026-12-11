//! TCP, the part Theos needs: connections it opens itself to something on the link (a
//! printer's IPP or scanner port), bytes there and back in order, nothing lost.
//!
//! A connection is opened with the three-way handshake, carries data with each side
//! saying how far it has received, sends again what isn't confirmed in time (waiting twice
//! as long each time) or as soon as the other side says three times over that something
//! is missing, respects the room the other side says it has, starts gently and speeds up
//! (so a slow printer isn't swamped), and is closed from either side. What isn't here:
//! accepting connections (nothing listens), windows over 64 KB, selective
//! acknowledgements, keeping data that arrives out of order (it's asked for again).

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use super::Ip;

const FIN: u8 = 1;
const SYN: u8 = 2;
const RST: u8 = 4;
const PSH: u8 = 8;
const ACK: u8 = 16;

/// The most kept waiting to be sent, and the most kept for the reader.
const OUT_MAX: usize = 256 * 1024;
const IN_MAX: usize = 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    /// Our SYN is out.
    Opening,
    Open,
    /// Over, in good order or not (`error` says).
    Closed,
}

fn before(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) < 0
}

pub struct Conn {
    pub port: u16,
    pub remote: (Ip, u16),
    state: State,
    /// The first byte not yet confirmed, the next to send, and the furthest ever sent.
    una: u32,
    nxt: u32,
    max: u32,
    /// The next byte expected from the other side.
    rcv: u32,
    /// The most the other side takes in one segment, the room it says it has, and how
    /// much may be on the way at once (grows as it's confirmed).
    mss: usize,
    window: u32,
    flight: u32,
    /// What's to be sent: its first byte is `una`.
    out: VecDeque<u8>,
    fin_wanted: bool,
    fin_sent: bool,
    fin_acked: bool,
    inbox: Vec<u8>,
    peer_fin: bool,
    ack_due: bool,
    /// Sending again: how long to wait, when it's due, how many times in a row.
    rto: u64,
    timer: Option<u64>,
    tries: u8,
    repeats: u8,
    /// When it was opened (an answer to the opening is waited for only so long).
    since: u64,
    pub error: Option<&'static str>,
}

impl Conn {
    pub fn open(port: u16, remote: (Ip, u16), iss: u32, now: u64) -> Conn {
        Conn { port, remote, state: State::Opening, una: iss, nxt: iss, max: iss, rcv: 0, mss: 536, window: 0, flight: 0, out: VecDeque::new(), fin_wanted: false, fin_sent: false, fin_acked: false, inbox: Vec::new(), peer_fin: false, ack_due: false, rto: 1000, timer: Some(now), tries: 0, repeats: 0, since: now, error: None }
    }

    /// The handshake is done.
    pub fn is_open(&self) -> bool {
        self.state == State::Open
    }

    /// Over (see `error` for whether it went wrong).
    pub fn gone(&self) -> bool {
        self.state == State::Closed
    }

    /// The other side has said it will send no more.
    pub fn ended(&self) -> bool {
        self.peer_fin || self.state == State::Closed
    }

    /// Everything written has been confirmed.
    pub fn all_sent(&self) -> bool {
        self.out.is_empty() && (!self.fin_wanted || self.fin_acked)
    }

    /// Queue bytes to send: how many were taken (the rest when there's room again).
    pub fn write(&mut self, data: &[u8]) -> usize {
        if self.state == State::Closed || self.fin_wanted {
            return 0;
        }
        let n = data.len().min(OUT_MAX.saturating_sub(self.out.len()));
        self.out.extend(&data[..n]);
        n
    }

    /// What has arrived since the last time.
    pub fn take(&mut self) -> Vec<u8> {
        // (Room again: tell the other side.)
        if self.inbox.len() > 32 * 1024 {
            self.ack_due = true;
        }
        core::mem::take(&mut self.inbox)
    }

    /// No more to send after what's queued.
    pub fn close(&mut self) {
        self.fin_wanted = true;
    }

    /// Drop it here and now.
    pub fn abort(&mut self) {
        self.state = State::Closed;
    }

    fn fail(&mut self, why: &'static str) {
        self.state = State::Closed;
        self.error = Some(why);
        self.timer = None;
    }

    /// The link couldn't take what `output` just made (the neighbour's card address isn't
    /// known yet), or `on_link` false: it never will.
    pub fn unsent(&mut self, now: u64, on_link: bool) {
        if !on_link {
            return self.fail("that's not on this network");
        }
        if self.state == State::Open {
            self.nxt = self.una;
            if !self.fin_acked {
                self.fin_sent = false;
            }
        }
        self.tries = self.tries.saturating_sub(1);
        self.timer = Some(now + 50);
    }

    fn segment(&self, me: Ip, seq: u32, flags: u8, data: &[u8]) -> Vec<u8> {
        let syn = flags & SYN != 0;
        let head = if syn { 24 } else { 20 };
        let mut s = Vec::with_capacity(head + data.len());
        s.extend_from_slice(&self.port.to_be_bytes());
        s.extend_from_slice(&self.remote.1.to_be_bytes());
        s.extend_from_slice(&seq.to_be_bytes());
        s.extend_from_slice(&(if flags & ACK != 0 { self.rcv } else { 0 }).to_be_bytes());
        s.push((head as u8 / 4) << 4);
        s.push(flags);
        // The room there is here.
        let room = (IN_MAX.saturating_sub(self.inbox.len())).min(65535) as u16;
        s.extend_from_slice(&room.to_be_bytes());
        s.extend_from_slice(&[0, 0, 0, 0]);
        if syn {
            // The biggest segment that fits an Ethernet frame.
            s.extend_from_slice(&[2, 4, (1460u16 >> 8) as u8, 1460u16 as u8]);
        }
        s.extend_from_slice(data);
        let c = super::transport_checksum(me, self.remote.0, 6, &s);
        s[16..18].copy_from_slice(&c.to_be_bytes());
        s
    }

    /// A segment arrived for this connection (its checksum already found right).
    pub fn input(&mut self, s: &[u8], now: u64) {
        if s.len() < 20 || self.state == State::Closed {
            return;
        }
        let seq = u32::from_be_bytes([s[4], s[5], s[6], s[7]]);
        let ack = u32::from_be_bytes([s[8], s[9], s[10], s[11]]);
        let off = (s[12] >> 4) as usize * 4;
        let flags = s[13];
        let window = u16::from_be_bytes([s[14], s[15]]) as u32;
        if off < 20 || off > s.len() {
            return;
        }
        let data = &s[off..];
        if self.state == State::Opening {
            if flags & ACK != 0 && ack != self.una.wrapping_add(1) {
                return;
            }
            if flags & RST != 0 {
                if flags & ACK != 0 {
                    self.fail("it refused the connection");
                }
                return;
            }
            if flags & (SYN | ACK) != (SYN | ACK) {
                return;
            }
            // The other side's limit on a segment, if it gave one.
            let mut o = 20;
            while o + 1 < off {
                match s[o] {
                    0 => break,
                    1 => o += 1,
                    2 if o + 4 <= off => {
                        self.mss = (u16::from_be_bytes([s[o + 2], s[o + 3]]) as usize).clamp(256, 1460);
                        o += 4;
                    }
                    _ => o += (s[o + 1] as usize).max(2),
                }
            }
            self.rcv = seq.wrapping_add(1);
            self.una = ack;
            self.nxt = ack;
            self.max = ack;
            self.window = window;
            self.flight = (10 * self.mss) as u32;
            self.state = State::Open;
            self.ack_due = true;
            self.timer = None;
            self.tries = 0;
            self.rto = 300;
            return;
        }
        if flags & RST != 0 {
            // (Only one that belongs here: at the place expected.)
            if seq == self.rcv {
                self.fail("the other side dropped the connection");
            }
            return;
        }
        if flags & ACK != 0 {
            let fin_seq = self.una.wrapping_add(self.out.len() as u32);
            if before(self.una, ack) && !before(self.max, ack) {
                // Confirmed up to `ack`: that much needn't be kept.
                let n = ack.wrapping_sub(self.una) as usize;
                let take = n.min(self.out.len());
                self.out.drain(..take);
                if self.fin_sent && ack == fin_seq.wrapping_add(1) {
                    self.fin_acked = true;
                }
                self.una = ack;
                if before(self.nxt, self.una) {
                    self.nxt = self.una;
                }
                self.tries = 0;
                self.repeats = 0;
                self.rto = 300;
                self.flight = (self.flight + self.mss as u32).min(64 * 1024);
                self.timer = if self.una != self.max { Some(now + self.rto) } else { None };
                self.window = window;
            } else if ack == self.una {
                self.window = window;
                if data.is_empty() && flags & (SYN | FIN) == 0 && self.una != self.max {
                    // Said again that this is as far as it got: something went missing.
                    self.repeats += 1;
                    if self.repeats == 3 {
                        self.nxt = self.una;
                        if !self.fin_acked {
                            self.fin_sent = false;
                        }
                        self.flight = (self.flight / 2).max(2 * self.mss as u32);
                    }
                }
            }
        }
        if !data.is_empty() {
            // Only what continues where it left off is taken; anything else is answered
            // with where that is.
            let skip = self.rcv.wrapping_sub(seq) as usize;
            if !before(self.rcv, seq) && skip < data.len() {
                let fresh = &data[skip..];
                let n = fresh.len().min(IN_MAX.saturating_sub(self.inbox.len()));
                self.inbox.extend_from_slice(&fresh[..n]);
                self.rcv = self.rcv.wrapping_add(n as u32);
            }
            self.ack_due = true;
        }
        if flags & FIN != 0 && seq.wrapping_add(data.len() as u32) == self.rcv && !self.peer_fin {
            self.rcv = self.rcv.wrapping_add(1);
            self.peer_fin = true;
            self.ack_due = true;
        }
        if self.peer_fin && self.fin_acked {
            self.state = State::Closed;
        }
    }

    /// The segments to send now.
    pub fn output(&mut self, me: Ip, now: u64) -> Vec<Vec<u8>> {
        let mut segs = Vec::new();
        match self.state {
            State::Closed => return segs,
            State::Opening => {
                if self.timer.is_some_and(|t| now >= t) {
                    // (Also when its card address was never learnt: it isn't there.)
                    if self.tries >= 4 || now > self.since + 9000 {
                        self.fail("it didn't answer");
                        return segs;
                    }
                    segs.push(self.segment(me, self.una, SYN, &[]));
                    self.tries += 1;
                    self.timer = Some(now + self.rto);
                    self.rto = (self.rto * 2).min(4000);
                }
                return segs;
            }
            State::Open => {}
        }
        let mut probe = false;
        if self.timer.is_some_and(|t| now >= t) {
            // Not confirmed in time: again from the first unconfirmed byte, more gently.
            if self.una != self.max || (self.window == 0 && (!self.out.is_empty() || self.fin_wanted && !self.fin_acked)) {
                self.tries += 1;
                if self.tries > 9 {
                    self.fail("it stopped answering");
                    return segs;
                }
                self.nxt = self.una;
                if !self.fin_acked {
                    self.fin_sent = false;
                }
                self.flight = 2 * self.mss as u32;
                self.rto = (self.rto * 2).min(8000);
                self.timer = Some(now + self.rto);
                // (No room there at all: one byte, to hear when there is.)
                probe = self.window == 0;
            } else {
                self.timer = None;
            }
        }
        // As much as the other side has room for and may be on the way at once.
        let limit = self.window.min(self.flight).max(probe as u32);
        for _ in 0..24 {
            let sent = self.nxt.wrapping_sub(self.una) as usize;
            if sent >= self.out.len() || sent as u32 >= limit {
                break;
            }
            let n = self.mss.min(self.out.len() - sent).min(limit as usize - sent);
            let data: Vec<u8> = self.out.range(sent..sent + n).copied().collect();
            let last = sent + n == self.out.len();
            segs.push(self.segment(me, self.nxt, ACK | if last { PSH } else { 0 }, &data));
            self.nxt = self.nxt.wrapping_add(n as u32);
            self.ack_due = false;
        }
        // The end, once everything before it is out.
        let sent = self.nxt.wrapping_sub(self.una) as usize;
        if self.fin_wanted && !self.fin_sent && sent == self.out.len() {
            segs.push(self.segment(me, self.nxt, FIN | ACK, &[]));
            self.nxt = self.nxt.wrapping_add(1);
            self.fin_sent = true;
            self.ack_due = false;
        }
        if before(self.max, self.nxt) {
            self.max = self.nxt;
        }
        if self.una != self.max && self.timer.is_none() {
            self.timer = Some(now + self.rto);
        }
        // Waiting for room: ask again after a while.
        if self.window == 0 && self.timer.is_none() && (!self.out.is_empty() || self.fin_wanted && !self.fin_acked) {
            self.timer = Some(now + self.rto);
        }
        if self.ack_due {
            segs.push(self.segment(me, self.nxt, ACK, &[]));
            self.ack_due = false;
        }
        segs
    }
}
