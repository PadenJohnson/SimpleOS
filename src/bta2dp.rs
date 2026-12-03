//! Bluetooth sound: playing through headphones and speakers (A2DP, as the "source").
//!
//! Over an L2CAP channel to PSM 25 the two sides talk AVDTP: which stream end points the
//! device has (DISCOVER), what its audio one can take (GET_CAPABILITIES: the SBC format's
//! rates, modes and bit budget), a choice among those (SET_CONFIGURATION), then OPEN, after
//! which a second channel to PSM 25 carries the sound, and START. The sound itself goes as
//! RTP packets: a 12-byte header (a counter and the time in samples), a byte saying how
//! many SBC frames follow, and the frames (sbc.rs makes them).
//!
//! Either side may lead. Solon leads after pairing (it opened the channel). A device that
//! reconnects by itself opens the channel and then either leads (Solon answers its
//! commands: one end point, a source, SBC at 44.1 or 48 kHz) or waits, in which case Solon
//! starts asking after a second.
//!
//! Only the protocol, like bt.rs: bytes in, bytes out, nothing but `alloc`, so
//! `tools/bttest` runs it against a pretend speaker.

use alloc::vec;
use alloc::vec::Vec;

const DISCOVER: u8 = 0x01;
const GET_CAPABILITIES: u8 = 0x02;
const SET_CONFIGURATION: u8 = 0x03;
const GET_CONFIGURATION: u8 = 0x04;
const OPEN: u8 = 0x06;
const START: u8 = 0x07;
const CLOSE: u8 = 0x08;
const SUSPEND: u8 = 0x09;
const ABORT: u8 = 0x0A;
const GET_ALL_CAPABILITIES: u8 = 0x0C;
const DELAY_REPORT: u8 = 0x0D;

/// Our one stream end point's number.
const OUR_SEID: u8 = 1;
/// The most bits a frame's samples share: the usual "high quality" for joint stereo.
const BITPOOL_44: u8 = 53;
const BITPOOL_48: u8 = 51;

/// What the outside does for a sink.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// Send this on the signalling channel.
    Signal(Vec<u8>),
    /// Open the second channel (PSM 25), for the sound.
    OpenMedia,
    /// It's set up: sound can be sent (the user can choose it).
    Ready,
    /// It can't play Solon's sound.
    Failed(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    /// The signalling channel is open; nobody has asked anything yet.
    Idle,
    Discovering,
    GettingCapabilities,
    Configuring,
    Opening,
    /// Configured and opened; the channel for the sound isn't there yet.
    WaitingForMedia,
    /// Everything is in place; not playing.
    Open,
    Starting,
    Streaming,
}

/// One headphone or speaker.
pub struct Sink {
    state: State,
    /// The next command's label (the answer carries it back).
    label: u8,
    /// The device's audio end point.
    seid: u8,
    /// The device led the set-up (so it opens the sound's channel).
    they_led: bool,
    /// Milliseconds since the channel opened with nobody asking.
    idle_ms: u32,
    /// What was agreed: the rate and the bit budget.
    pub rate: u32,
    pub bitpool: u8,
    encoder: Option<crate::sbc::Encoder>,
    sequence: u16,
    time: u32,
    /// The most bytes one packet of sound may be (the sound channel's MTU).
    media_mtu: usize,
}

fn command(label: u8, signal: u8, params: &[u8]) -> Vec<u8> {
    let mut v = vec![label << 4, signal];
    v.extend_from_slice(params);
    v
}

fn accept(label: u8, signal: u8, params: &[u8]) -> Vec<u8> {
    let mut v = vec![label << 4 | 2, signal];
    v.extend_from_slice(params);
    v
}

fn reject(label: u8, signal: u8, params: &[u8]) -> Vec<u8> {
    let mut v = vec![label << 4 | 3, signal];
    v.extend_from_slice(params);
    v
}

/// The SBC part of a list of capabilities (category 7, audio, codec 0): its four bytes.
fn sbc_in(caps: &[u8]) -> Option<[u8; 4]> {
    let mut p = 0;
    while p + 2 <= caps.len() {
        let (category, len) = (caps[p], caps[p + 1] as usize);
        let body = caps.get(p + 2..p + 2 + len)?;
        if category == 7 && len >= 6 && body[0] >> 4 == 0 && body[1] == 0 {
            return Some([body[2], body[3], body[4], body[5]]);
        }
        p += 2 + len;
    }
    None
}

impl Default for Sink {
    fn default() -> Self {
        Self::new()
    }
}

impl Sink {
    pub fn new() -> Sink {
        Sink { state: State::Idle, label: 0, seid: 0, they_led: false, idle_ms: 0, rate: 0, bitpool: 0, encoder: None, sequence: 0, time: 0, media_mtu: 0 }
    }

    fn ask(&mut self, signal: u8, params: &[u8]) -> Out {
        self.label = (self.label + 1) & 15;
        Out::Signal(command(self.label, signal, params))
    }

    /// Start the set-up from our side (we opened the channel, or the device stays quiet).
    pub fn begin(&mut self) -> Vec<Out> {
        if self.state != State::Idle {
            return Vec::new();
        }
        self.state = State::Discovering;
        vec![self.ask(DISCOVER, &[])]
    }

    /// Time passing: a device that opened the channel and then says nothing is asked.
    pub fn tick(&mut self, ms: u32) -> Vec<Out> {
        if self.state != State::Idle {
            return Vec::new();
        }
        self.idle_ms += ms;
        if self.idle_ms >= 1000 {
            return self.begin();
        }
        Vec::new()
    }

    /// Whether sound can be sent now, and whether it is being sent.
    pub fn ready(&self) -> bool {
        matches!(self.state, State::Open | State::Starting | State::Streaming) && self.media_mtu > 0
    }

    pub fn streaming(&self) -> bool {
        self.state == State::Streaming
    }

    /// Our own capabilities, as a list: sound goes over a channel of its own (category 1),
    /// and SBC (category 7): 44.1 and 48 kHz, joint stereo, 16 blocks, 8 bands, by
    /// loudness, a bit budget of 2 to 53.
    fn our_capabilities() -> [u8; 10] {
        [1, 0, 7, 6, 0, 0, 0x31, 0x15, 2, BITPOOL_44]
    }

    /// Take a configuration (ours, as chosen, or the device's choice for us).
    fn configured(&mut self, sbc: [u8; 4]) -> bool {
        let rate = if sbc[0] & 0x10 != 0 { 48_000 } else if sbc[0] & 0x20 != 0 { 44_100 } else { return false };
        // Joint stereo, 16 blocks, 8 bands, loudness: every sink must take them.
        if sbc[0] & 0x01 == 0 || sbc[1] & 0x10 == 0 || sbc[1] & 0x04 == 0 || sbc[1] & 0x01 == 0 {
            return false;
        }
        let best = if rate == 48_000 { BITPOOL_48 } else { BITPOOL_44 };
        self.rate = rate;
        self.bitpool = best.min(sbc[3]).max(sbc[2]).max(2);
        self.encoder = Some(crate::sbc::Encoder::new(rate, self.bitpool));
        true
    }

    /// A message on the signalling channel.
    pub fn on_signal(&mut self, d: &[u8]) -> Vec<Out> {
        let mut out = Vec::new();
        if d.len() < 2 {
            return out;
        }
        let (label, kind, signal) = (d[0] >> 4, d[0] & 3, d[1] & 0x3F);
        // (Messages split over several packets aren't put together: capabilities fit.)
        if (d[0] >> 2) & 3 != 0 {
            return out;
        }
        let p = &d[2..];
        if kind == 0 {
            // The device asks: it leads from here.
            match signal {
                DISCOVER => {
                    let in_use = !matches!(self.state, State::Idle | State::Discovering | State::GettingCapabilities);
                    // One end point: an audio source.
                    out.push(Out::Signal(accept(label, signal, &[OUR_SEID << 2 | (in_use as u8) << 1, 0])));
                }
                GET_CAPABILITIES | GET_ALL_CAPABILITIES => out.push(Out::Signal(accept(label, signal, &Self::our_capabilities()))),
                SET_CONFIGURATION => {
                    let chosen = p.get(2..).and_then(sbc_in);
                    match chosen {
                        Some(sbc) if self.configured(sbc) => {
                            self.seid = p[1] >> 2;
                            self.they_led = true;
                            self.state = State::Opening;
                            out.push(Out::Signal(accept(label, signal, &[])));
                        }
                        // (Category 7, "that codec setting isn't supported".)
                        _ => out.push(Out::Signal(reject(label, signal, &[7, 0x29]))),
                    }
                }
                GET_CONFIGURATION => {
                    let mut caps = Self::our_capabilities();
                    caps[6] = if self.rate == 48_000 { 0x11 } else { 0x21 };
                    caps[8] = self.bitpool;
                    caps[9] = self.bitpool;
                    out.push(Out::Signal(accept(label, signal, &caps)));
                }
                OPEN => {
                    self.state = State::WaitingForMedia;
                    out.push(Out::Signal(accept(label, signal, &[])));
                }
                START => {
                    out.push(Out::Signal(accept(label, signal, &[])));
                    if self.media_mtu > 0 {
                        self.state = State::Streaming;
                    }
                }
                SUSPEND => {
                    out.push(Out::Signal(accept(label, signal, &[])));
                    if self.state == State::Streaming || self.state == State::Starting {
                        self.state = State::Open;
                    }
                }
                CLOSE | ABORT => {
                    out.push(Out::Signal(accept(label, signal, &[])));
                    self.state = State::Idle;
                    self.idle_ms = 0;
                    self.media_mtu = 0;
                }
                DELAY_REPORT => out.push(Out::Signal(accept(label, signal, &[]))),
                // Anything else: "general reject".
                _ => out.push(Out::Signal(vec![label << 4 | 1, signal])),
            }
            return out;
        }
        // An answer to what we asked.
        if label != self.label {
            return out;
        }
        let ok = kind == 2;
        match (self.state, signal) {
            (State::Discovering, DISCOVER) => {
                // The first audio sink that's free.
                let sink = p.chunks_exact(2).find(|e| e[1] >> 4 == 0 && e[1] & 0x08 != 0 && e[0] & 0x02 == 0).or_else(|| p.chunks_exact(2).find(|e| e[1] >> 4 == 0 && e[1] & 0x08 != 0));
                match sink {
                    Some(e) if ok => {
                        self.seid = e[0] >> 2;
                        self.state = State::GettingCapabilities;
                        let seid = self.seid;
                        out.push(self.ask(GET_CAPABILITIES, &[seid << 2]));
                    }
                    _ => {
                        self.state = State::Idle;
                        out.push(Out::Failed("it has nothing to play sound through"));
                    }
                }
            }
            (State::GettingCapabilities, GET_CAPABILITIES) => {
                // Our choice from what it offers: 48 kHz if it has it (Solon's own rate).
                let pick = sbc_in(p).filter(|_| ok).and_then(|c| {
                    let rate = if c[0] & 0x10 != 0 { 0x10 } else if c[0] & 0x20 != 0 { 0x20 } else { return None };
                    let top = if rate == 0x10 { BITPOOL_48 } else { BITPOOL_44 };
                    let pool = top.min(c[3]).max(c[2]);
                    Some([rate | 0x01, 0x15, c[2].min(pool), pool])
                });
                match pick {
                    Some(sbc) if self.configured(sbc) => {
                        self.state = State::Configuring;
                        let seid = self.seid;
                        out.push(self.ask(SET_CONFIGURATION, &[seid << 2, OUR_SEID << 2, 1, 0, 7, 6, 0, 0, sbc[0], sbc[1], sbc[2], sbc[3]]));
                    }
                    _ => {
                        self.state = State::Idle;
                        out.push(Out::Failed("it doesn't take the sound format Solon sends (SBC at 44.1 or 48 kHz)"));
                    }
                }
            }
            (State::Configuring, SET_CONFIGURATION) if ok => {
                self.state = State::Opening;
                let seid = self.seid;
                out.push(self.ask(OPEN, &[seid << 2]));
            }
            (State::Opening, OPEN) if ok => {
                self.state = State::WaitingForMedia;
                out.push(Out::OpenMedia);
            }
            (State::Starting, START) => {
                self.state = if ok { State::Streaming } else { State::Open };
            }
            (State::Configuring | State::Opening, _) => {
                self.state = State::Idle;
                out.push(Out::Failed("it refused the sound settings"));
            }
            _ => {}
        }
        out
    }

    /// The channel for the sound is open (`mtu`: the most bytes it takes at once).
    pub fn media_ready(&mut self, mtu: usize) -> Vec<Out> {
        self.media_mtu = mtu;
        if self.state == State::WaitingForMedia {
            self.state = State::Open;
            return vec![Out::Ready];
        }
        Vec::new()
    }

    /// The sound's channel closed.
    pub fn media_gone(&mut self) {
        self.media_mtu = 0;
        if matches!(self.state, State::Open | State::Starting | State::Streaming) {
            self.state = State::WaitingForMedia;
        }
    }

    /// There's sound to play: ask to start, unless that's done or under way.
    pub fn want_start(&mut self) -> Vec<Out> {
        if self.state != State::Open || self.media_mtu == 0 {
            return Vec::new();
        }
        self.state = State::Starting;
        let seid = self.seid;
        vec![self.ask(START, &[seid << 2])]
    }

    /// Nothing more to play for now.
    pub fn want_stop(&mut self) -> Vec<Out> {
        if self.state != State::Streaming {
            return Vec::new();
        }
        self.state = State::Open;
        let seid = self.seid;
        vec![self.ask(SUSPEND, &[seid << 2])]
    }

    /// How many frames of sound one packet carries (a whole number of SBC frames that fits
    /// the channel and `limit` bytes), at the agreed rate.
    pub fn packet_frames(&self, limit: usize) -> usize {
        let Some(e) = &self.encoder else { return 0 };
        let room = self.media_mtu.min(limit).saturating_sub(13);
        (room / e.frame_bytes()).clamp(1, 15) * crate::sbc::FRAME
    }

    /// One packet of sound from `pcm` (left and right in turn, at the agreed rate, a whole
    /// number of SBC frames long): the RTP header, the count of frames, the frames.
    pub fn packet(&mut self, pcm: &[i16]) -> Vec<u8> {
        let Some(e) = &mut self.encoder else { return Vec::new() };
        let frames = pcm.len() / (crate::sbc::FRAME * 2);
        // Version 2, payload type 96, the packet's number, the time in samples, a source id.
        let mut v = vec![0x80, 0x60];
        v.extend_from_slice(&self.sequence.to_be_bytes());
        v.extend_from_slice(&self.time.to_be_bytes());
        v.extend_from_slice(&[0x53, 0x4F, 0x4C, 0x4E]);
        v.push(frames as u8);
        for f in pcm.chunks_exact(crate::sbc::FRAME * 2) {
            e.encode(f, &mut v);
        }
        self.sequence = self.sequence.wrapping_add(1);
        self.time = self.time.wrapping_add((frames * crate::sbc::FRAME) as u32);
        v
    }
}

/// 48 kHz sound made 44.1 kHz for a device that takes no other: each new sample lies
/// between the two nearest old ones.
#[derive(Default)]
pub struct To44 {
    /// 48 kHz frames taken but not used up yet (the first is where `phase` counts from).
    held: Vec<i16>,
    /// Where the next 44.1 kHz sample lies, in 1/147ths of a 48 kHz sample.
    phase: usize,
}

impl To44 {
    /// `n` frames at 44.1 kHz; `take(k)` gives the next `k` frames at 48 kHz.
    pub fn convert(&mut self, n: usize, take: &mut dyn FnMut(usize) -> Vec<i16>) -> Vec<i16> {
        if n == 0 {
            return Vec::new();
        }
        // The last sample made needs the frames on both sides of it.
        let last = (self.phase + (n - 1) * 160) / 147 + 1;
        if self.held.len() / 2 <= last {
            let more = take(last + 1 - self.held.len() / 2);
            self.held.extend_from_slice(&more);
            self.held.resize((last + 1) * 2, 0);
        }
        let mut out = Vec::with_capacity(n * 2);
        let mut pos = self.phase;
        for _ in 0..n {
            let (k, part) = (pos / 147, (pos % 147) as i32);
            for c in 0..2 {
                let (a, b) = (self.held[k * 2 + c] as i32, self.held[k * 2 + 2 + c] as i32);
                out.push((a + (b - a) * part / 147) as i16);
            }
            pos += 160;
        }
        self.held.drain(..(pos / 147) * 2);
        self.phase = pos % 147;
        out
    }
}
