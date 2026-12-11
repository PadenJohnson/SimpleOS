//! USB sound devices: USB Audio Class 1.0 and 2.0 (headsets, USB speakers and headphones,
//! headphone DACs, microphones with a headphone socket). Sound goes out through the
//! device's isochronous OUT endpoint on a USB 3 (xHCI) controller, as Linux's snd-usb-audio
//! plays it: a 48 kHz PCM format is chosen (stereo and 16-bit when offered), its interface
//! setting selected, the rate set (Audio Class 1: on the endpoint; 2: on the clock source),
//! the device unmuted, and a few tens of milliseconds of packets kept queued, one per
//! service interval.
//!
//! The player writes sound into `STREAM` (through hda.rs, which also lists these devices in
//! Settings > Sound); usb.rs calls `Device::pump` from its poll, which turns it into packets.
//! The device's own feedback (for "asynchronous" devices) isn't read: the rate is the
//! nominal 48 kHz.

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use spin::Mutex;

use crate::hc::Hc;
use crate::memory::Dma;
use crate::xhci::dma_buf;

/// The sample rate Theos plays at.
const RATE: u32 = 48_000;
/// Sound kept queued: about this many milliseconds (so a busy moment in the main loop doesn't
/// leave the device without sound), in groups of about 4 ms; at most this many packets (the
/// controller's ring holds 1024).
const QUEUED_MS: usize = 160;
const GROUP_MS: usize = 4;
const MAX_PACKETS: usize = 900;

/// A playback format: one alternate setting of a streaming interface.
#[derive(Clone, Debug)]
pub struct Format {
    pub iface: u8,
    pub alt: u8,
    pub channels: u8,
    /// Bytes per sample (2, 3 or 4) and the bits used.
    pub bytes: u8,
    pub bits: u8,
    /// The isochronous OUT endpoint: address, attributes, max packet size, bInterval and
    /// extra packets per interval (high-bandwidth).
    pub ep: u8,
    pub attr: u8,
    pub max_packet: u16,
    pub interval: u8,
    pub burst: u8,
    /// Sample rates offered (Audio Class 1; empty: a range, or Audio Class 2).
    pub rates: Vec<u32>,
    /// A recording format (its endpoint is IN).
    pub input: bool,
}

/// What a USB sound device offers, from its configuration descriptor.
#[derive(Clone, Debug)]
pub struct Info {
    pub ac_iface: u8,
    /// USB Audio Class 2.0 (else 1.0).
    pub v2: bool,
    /// Audio Class 2: the clock source that sets the rate.
    pub clock: Option<u8>,
    /// Feature units with a mute control (unmuted when sound starts).
    pub mute: Vec<u8>,
    /// What plays the sound: "headset", "headphones", "speakers"...
    pub kind: &'static str,
    /// The playback format, and the recording one (a microphone).
    pub format: Option<Format>,
    pub capture: Option<Format>,
    /// Every interface of the audio function (so usb.rs doesn't look for other drivers).
    pub ifaces: Vec<u8>,
}

fn le16(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

/// Find a USB sound device's playback format in a configuration descriptor.
pub fn parse(cfg: &[u8]) -> Option<Info> {
    let (mut ac_iface, mut v2, mut clock, mut mute, mut kind) = (None, false, None, Vec::new(), "sound device");
    let mut ifaces = Vec::new();
    let mut formats: Vec<Format> = Vec::new();
    // The interface being read: (number, alt, subclass), and its format so far.
    let mut cur: Option<(u8, u8, u8)> = None;
    let mut pcm = false;
    let mut fmt: Option<Format> = None;
    let mut i = 0;
    while i + 2 <= cfg.len() {
        let len = cfg[i] as usize;
        if len < 2 || i + len > cfg.len() {
            break;
        }
        let b = &cfg[i..i + len];
        match b[1] {
            4 if len >= 9 => {
                if let Some(f) = fmt.take() {
                    if pcm && f.ep != 0 {
                        formats.push(f);
                    }
                }
                pcm = false;
                cur = (b[5] == 1).then_some((b[2], b[3], b[6]));
                if let Some((num, alt, sub)) = cur {
                    if !ifaces.contains(&num) {
                        ifaces.push(num);
                    }
                    if sub == 1 && ac_iface.is_none() {
                        ac_iface = Some(num);
                    }
                    if sub == 2 && alt != 0 {
                        fmt = Some(Format { iface: num, alt, channels: 0, bytes: 0, bits: 0, ep: 0, attr: 0, max_packet: 0, interval: 1, burst: 0, rates: Vec::new(), input: false });
                    }
                }
            }
            // Class-specific interface descriptors.
            0x24 if len >= 3 => match (cur, b[2]) {
                (Some((_, _, 1)), 1) if len >= 5 => v2 = le16(b, 3) >= 0x0200,
                (Some((_, _, 1)), 3) if len >= 6 => {
                    kind = match le16(b, 4) {
                        0x0301 | 0x0304 | 0x0305 | 0x0306 => "speakers",
                        0x0302 => "headphones",
                        0x0402 | 0x0404 | 0x0405 => "headset",
                        0x0403 => "speakerphone",
                        _ => kind,
                    };
                }
                (Some((_, _, 1)), 6) if len >= 7 => {
                    let has_mute = if v2 { len >= 9 && b[5] & 3 == 3 } else { b[5] >= 1 && b[6] & 1 != 0 };
                    if has_mute {
                        mute.push(b[3]);
                    }
                }
                (Some((_, _, 1)), 0x0A) if v2 && len >= 6 && clock.is_none() => clock = Some(b[3]),
                (Some((_, _, 2)), 1) => {
                    // AS_GENERAL: PCM? (Class 1: wFormatTag 1; class 2: bmFormats bit 0.)
                    if v2 && len >= 11 {
                        pcm = b[6] & 1 != 0;
                        if let Some(f) = fmt.as_mut() {
                            f.channels = b[10];
                        }
                    } else if len >= 7 {
                        pcm = le16(b, 5) == 1;
                    }
                }
                (Some((_, _, 2)), 2) if b.get(3) == Some(&1) => {
                    // FORMAT_TYPE I.
                    if let Some(f) = fmt.as_mut() {
                        if v2 && len >= 6 {
                            (f.bytes, f.bits) = (b[4], b[5]);
                        } else if len >= 8 {
                            (f.channels, f.bytes, f.bits) = (b[4], b[5], b[6]);
                            let n = b[7] as usize;
                            for k in 0..n {
                                let o = 8 + 3 * k;
                                if o + 3 <= len {
                                    f.rates.push(b[o] as u32 | (b[o + 1] as u32) << 8 | (b[o + 2] as u32) << 16);
                                }
                            }
                            if n == 0 && len >= 14 {
                                let lo = b[8] as u32 | (b[9] as u32) << 8 | (b[10] as u32) << 16;
                                let hi = b[11] as u32 | (b[12] as u32) << 8 | (b[13] as u32) << 16;
                                if !(lo..=hi).contains(&RATE) {
                                    pcm = false;
                                }
                            }
                        }
                    }
                }
                _ => {}
            },
            // The streaming endpoint: isochronous, data (not feedback): OUT plays, IN records.
            5 if len >= 7 => {
                if let Some(f) = fmt.as_mut() {
                    let (addr, attr) = (b[2], b[3]);
                    if f.ep == 0 && attr & 3 == 1 && (attr >> 4) & 3 != 1 {
                        let mp = le16(b, 4);
                        (f.ep, f.attr, f.max_packet, f.interval, f.burst) = (addr, attr, mp & 0x7FF, b[6].max(1), ((mp >> 11) & 3) as u8);
                        f.input = addr & 0x80 != 0;
                    }
                }
            }
            _ => {}
        }
        i += len;
    }
    if let Some(f) = fmt.take() {
        if pcm && f.ep != 0 {
            formats.push(f);
        }
    }
    // Usable: 48 kHz (listed, or not listed at all), 1 or more channels, 16, 24 or 32-bit.
    let usable = |f: &&Format| f.channels >= 1 && matches!(f.bytes, 2 | 3 | 4) && (f.rates.is_empty() || f.rates.contains(&RATE));
    let score = |f: &&Format| (f.channels == 2) as u32 * 8 + (f.channels == 1) as u32 * 2 + (f.bytes == 2) as u32 * 4 + (f.bytes == 4) as u32;
    let format = formats.iter().filter(|f| !f.input).filter(usable).max_by_key(score).cloned();
    // Recording: mono or stereo 16-bit is what microphones offer; anything usable will do.
    let capture = formats.iter().filter(|f| f.input).filter(usable).max_by_key(|f| (f.bytes == 2) as u32 * 4 + (f.channels <= 2) as u32 * 2).cloned();
    if format.is_none() && capture.is_none() {
        return None;
    }
    if format.is_none() && kind == "sound device" {
        kind = "microphone";
    }
    Some(Info { ac_iface: ac_iface?, v2, clock, mute, kind, format, capture, ifaces })
}

/// Sound on its way to the chosen USB device: written by the player (via hda.rs), read by
/// `Device::pump`.
pub struct Stream {
    /// The device chosen to play through (its id), and whether something is playing.
    pub chosen: Option<u32>,
    pub running: bool,
    /// Stereo 16-bit frames, a second's worth in a ring.
    ring: Vec<i16>,
    /// Frames written by the player, put into packets, and in packets the device has played
    /// (all counted from the start of playing).
    pub written: u64,
    sent: u64,
    pub played: u64,
}

const RING_FRAMES: usize = RATE as usize;

pub static STREAM: Mutex<Stream> = Mutex::new(Stream { chosen: None, running: false, ring: Vec::new(), written: 0, sent: 0, played: 0 });

/// The id under which the Bluetooth speaker or headphones that are connected are listed
/// among the sound devices (their sound goes out through usb.rs's Bluetooth polling).
pub const BLUETOOTH: u32 = 0x00B7_0000;

/// The USB sound devices plugged in: (id, name, kind), for Settings > Sound.
pub static DEVICES: Mutex<Vec<(u32, String, &'static str)>> = Mutex::new(Vec::new());

impl Stream {
    /// Start counting from `played` frames, with `written` already queued (they're not in the
    /// ring: silence until new sound comes).
    pub fn start_at(&mut self, played: u64, written: u64) {
        if self.ring.len() != RING_FRAMES * 2 {
            self.ring = alloc::vec![0; RING_FRAMES * 2];
        } else {
            self.ring.fill(0);
        }
        self.played = played;
        self.written = written.max(played);
        self.sent = self.written;
        self.running = true;
    }

    /// The next `n` frames to play, for an output that isn't a USB device (Bluetooth):
    /// what's queued, then silence. Counts them as sent; the caller says when they've
    /// been heard (`played`).
    pub fn take(&mut self, n: usize) -> Vec<i16> {
        let mut out = alloc::vec![0i16; n * 2];
        if !self.running || self.ring.len() != RING_FRAMES * 2 {
            return out;
        }
        for f in out.chunks_exact_mut(2) {
            if self.sent >= self.written {
                break;
            }
            let at = (self.sent as usize % RING_FRAMES) * 2;
            f[0] = self.ring[at];
            f[1] = self.ring[at + 1];
            self.sent += 1;
        }
        out
    }

    /// Frames handed out so far (by `take`, or to a USB device).
    pub fn sent(&self) -> u64 {
        self.sent
    }

    /// Add frames after those queued; `vol` 0..=256.
    pub fn queue(&mut self, pcm: &[i16], vol: u32) {
        if self.ring.len() != RING_FRAMES * 2 {
            return;
        }
        for (i, &s) in pcm.iter().enumerate() {
            let at = (self.written as usize * 2 + i) % (RING_FRAMES * 2);
            self.ring[at] = if vol >= 256 { s } else { ((s as i32 * vol as i32) >> 8) as i16 };
        }
        self.written += (pcm.len() / 2) as u64;
    }
}

/// What's been recorded from the chosen USB microphone: written by `Device::pump`, taken by
/// `record_take` (interleaved stereo 16-bit frames, at most about two seconds kept).
pub struct Rec {
    pub chosen: Option<u32>,
    frames: VecDeque<i16>,
}

pub static REC: Mutex<Rec> = Mutex::new(Rec { chosen: None, frames: VecDeque::new() });

/// The USB microphones plugged in: (id, name).
pub static INPUTS: Mutex<Vec<(u32, String)>> = Mutex::new(Vec::new());

pub fn inputs() -> Vec<(u32, String)> {
    INPUTS.lock().clone()
}

/// Record from USB microphone `id` (from usb.rs's next poll on).
pub fn record_start(id: u32) -> bool {
    if !INPUTS.lock().iter().any(|i| i.0 == id) {
        return false;
    }
    let mut r = REC.lock();
    r.chosen = Some(id);
    r.frames.clear();
    true
}

pub fn record_take() -> Vec<i16> {
    REC.lock().frames.drain(..).collect()
}

pub fn record_stop() {
    let mut r = REC.lock();
    r.chosen = None;
    r.frames.clear();
}

/// Recording packets kept queued (each 1 ms or less): about 40 ms.
const CAP_PACKETS: usize = 40;

/// A plugged-in USB sound device (owned by usb.rs): it plays, records, or both.
pub struct Device {
    pub id: u32,
    pub ctrl: usize,
    pub slot: u8,
    pub dci: u8,
    pub name: String,
    info: Info,
    full_speed: bool,
    /// Set up to play (its streaming setting chosen and the rate set).
    on: bool,
    /// Packet buffers, used in turn.
    bufs: Dma,
    slot_bytes: usize,
    slots: usize,
    next: usize,
    /// Groups of packets queued: (address of the last packet's TRB, frames of real sound).
    groups: VecDeque<(u64, u64)>,
    frames_per_packet: usize,
    packets_per_group: usize,
    target_groups: usize,
    /// When a group last finished (ticks): a quiet ring for long means it ran dry.
    last_done: u64,
    /// Recording: its endpoint, set up or not, packet buffers, and packets queued (TRB,
    /// buffer slot).
    cap_dci: u8,
    cap_on: bool,
    cap_bufs: Option<Dma>,
    cap_slot: usize,
    cap_next: usize,
    cap_queue: VecDeque<(u64, usize)>,
    cap_last: u64,
}

impl Device {
    pub fn new(id: u32, ctrl: usize, slot: u8, name: String, info: Info, full_speed: bool) -> Device {
        let mut d = Device {
            id,
            ctrl,
            slot,
            dci: 0,
            name,
            full_speed,
            on: false,
            bufs: Dma::new(64, 64),
            slot_bytes: 0,
            slots: 0,
            next: 0,
            groups: VecDeque::new(),
            frames_per_packet: 0,
            packets_per_group: 1,
            target_groups: 2,
            last_done: 0,
            cap_dci: 0,
            cap_on: false,
            cap_bufs: None,
            cap_slot: 0,
            cap_next: 0,
            cap_queue: VecDeque::new(),
            cap_last: 0,
            info,
        };
        if let Some(f) = d.info.format.clone() {
            // One packet per service interval: 2^(bInterval-1) frames (1 ms) or microframes.
            let period_us = (1usize << (f.interval.clamp(1, 16) - 1)) * if full_speed { 1000 } else { 125 };
            d.frames_per_packet = (RATE as usize * period_us / 1_000_000).max(1);
            d.packets_per_group = (GROUP_MS * 1000 / period_us).max(1);
            d.target_groups = (QUEUED_MS / GROUP_MS).min(MAX_PACKETS / d.packets_per_group).max(2);
            let frame_bytes = f.channels as usize * f.bytes as usize;
            d.slot_bytes = (d.frames_per_packet * frame_bytes).next_multiple_of(64);
            d.slots = d.packets_per_group * (d.target_groups + 2);
            d.bufs = Dma::new(d.slots * d.slot_bytes, 4096);
            d.dci = (f.ep & 0xF) * 2;
            kprintln!(
                "usb audio: \"{}\": Audio Class {}, {} channel(s) of {} bits, endpoint {:#x} every {} us ({} frames a packet, max {} bytes)",
                d.name, if d.info.v2 { 2 } else { 1 }, f.channels, f.bits, f.ep, period_us, d.frames_per_packet, f.max_packet
            );
        }
        if let Some(c) = d.info.capture.clone() {
            d.cap_dci = (c.ep & 0xF) * 2 + 1;
            d.cap_slot = (c.max_packet as usize * (c.burst as usize + 1)).max(64).next_multiple_of(64);
            d.cap_bufs = Some(Dma::new(d.cap_slot * (CAP_PACKETS + 8), 4096));
            kprintln!("usb audio: \"{}\" records: {} channel(s) of {} bits, endpoint {:#x}, max {} bytes", d.name, c.channels, c.bits, c.ep, c.max_packet);
        }
        d
    }

    /// What the device is ("headset", "speakers", "microphone"...).
    pub fn info_kind(&self) -> &'static str {
        self.info.kind
    }

    pub fn plays(&self) -> bool {
        self.info.format.is_some()
    }

    pub fn records(&self) -> bool {
        self.info.capture.is_some()
    }

    /// The endpoints to set up when the device is configured.
    pub fn endpoints(&self) -> Vec<crate::xhci::EpConfig> {
        let mut v = Vec::new();
        if let Some(f) = &self.info.format {
            v.push(crate::xhci::EpConfig { dci: self.dci, kind: crate::xhci::EpType::IsochOut, max_packet: f.max_packet, interval: f.interval, max_burst: f.burst });
        }
        if let Some(c) = &self.info.capture {
            v.push(crate::xhci::EpConfig { dci: self.cap_dci, kind: crate::xhci::EpType::IsochIn, max_packet: c.max_packet, interval: c.interval, max_burst: c.burst });
        }
        v
    }

    /// Set a streaming format's rate (Audio Class 1: on its endpoint; 2: on the clock source).
    fn set_rate(&self, hc: &mut Hc, f: &Format) -> bool {
        let mut buf = dma_buf(4);
        buf.bytes_mut()[..4].copy_from_slice(&RATE.to_le_bytes());
        if self.info.v2 {
            match self.info.clock {
                Some(clk) => hc.control(self.slot, 0x21, 0x01, 0x0100, (clk as u16) << 8 | self.info.ac_iface as u16, Some((&buf, 4))).is_ok(),
                None => false,
            }
        } else {
            hc.control(self.slot, 0x22, 0x01, 0x0100, f.ep as u16, Some((&buf, 3))).is_ok()
        }
    }

    /// Choose the streaming setting, set the rate and unmute (Linux: snd_usb_init_sample_rate,
    /// and the mixer's master mute).
    fn switch_on(&mut self, hc: &mut Hc) {
        let Some(f) = self.info.format.clone() else { return };
        let _ = hc.control(self.slot, 0x01, 0x0B, f.alt as u16, f.iface as u16, None); // SET_INTERFACE
        let rate = self.set_rate(hc, &f);
        let mut off = dma_buf(1);
        off.bytes_mut()[0] = 0;
        for &unit in &self.info.mute.clone() {
            let _ = hc.control(self.slot, 0x21, 0x01, 0x0100, (unit as u16) << 8 | self.info.ac_iface as u16, Some((&off, 1)));
        }
        self.on = true;
        self.groups.clear();
        self.last_done = crate::interrupts::TICKS.load(core::sync::atomic::Ordering::Relaxed);
        kprintln!("usb audio: playing through \"{}\" (setting {}, rate {}{})", self.name, f.alt, RATE, if rate { "" } else { " assumed" });
    }

    fn switch_off(&mut self, hc: &mut Hc) {
        let Some(f) = &self.info.format else { return };
        let _ = hc.control(self.slot, 0x01, 0x0B, 0, f.iface as u16, None);
        self.on = false;
        self.groups.clear();
        kprintln!("usb audio: \"{}\" stopped", self.name);
    }

    /// Called from usb.rs's poll: follow the choice in Settings, count the packets the device
    /// has played, and keep about QUEUED_MS of sound (or silence) queued; and record.
    pub fn pump(&mut self, hc: &mut Hc) {
        self.pump_capture(hc);
        let want = self.info.format.is_some() && STREAM.lock().chosen == Some(self.id);
        if want != self.on {
            if want {
                self.switch_on(hc);
            } else {
                self.switch_off(hc);
            }
        }
        if !self.on {
            return;
        }
        let now = crate::interrupts::TICKS.load(core::sync::atomic::Ordering::Relaxed);
        let mut st = STREAM.lock();
        // Packets played: every group up to the one an event is about.
        for c in hc.take_completions(self.slot, self.dci) {
            if let Some(k) = self.groups.iter().position(|g| g.0 == c.trb) {
                for _ in 0..=k {
                    if let Some((_, real)) = self.groups.pop_front() {
                        st.played += real;
                    }
                }
                self.last_done = now;
            }
        }
        // Nothing back for a fifth of a second: the device ran dry and stopped; start afresh.
        if !self.groups.is_empty() && now > self.last_done + crate::interrupts::HZ / 5 {
            for (_, real) in self.groups.drain(..) {
                st.played += real;
            }
            self.last_done = now;
        }
        let Some(f) = &self.info.format else { return };
        let (ch, bytes) = (f.channels as usize, f.bytes as usize);
        while self.groups.len() < self.target_groups {
            let mut packets = Vec::with_capacity(self.packets_per_group);
            let mut real = 0u64;
            for _ in 0..self.packets_per_group {
                let off = self.next * self.slot_bytes;
                self.next = (self.next + 1) % self.slots;
                let out = &mut self.bufs.bytes_mut()[off..off + self.slot_bytes];
                for k in 0..self.frames_per_packet {
                    // A frame of real sound if there's one waiting, else silence.
                    let (l, r) = if st.running && st.sent < st.written && st.ring.len() == RING_FRAMES * 2 {
                        let at = (st.sent as usize % RING_FRAMES) * 2;
                        st.sent += 1;
                        real += 1;
                        (st.ring[at], st.ring[at + 1])
                    } else {
                        (0, 0)
                    };
                    for c in 0..ch {
                        let s = match (ch, c) {
                            (1, _) => ((l as i32 + r as i32) / 2) as i16,
                            (_, 0) => l,
                            (_, 1) => r,
                            _ => 0,
                        };
                        let o = (k * ch + c) * bytes;
                        match bytes {
                            2 => out[o..o + 2].copy_from_slice(&s.to_le_bytes()),
                            3 => out[o..o + 3].copy_from_slice(&((s as i32) << 8).to_le_bytes()[..3]),
                            _ => out[o..o + 4].copy_from_slice(&((s as i32) << 16).to_le_bytes()),
                        }
                    }
                }
                let len = (self.frames_per_packet * ch * bytes) as u32;
                packets.push((self.bufs.phys() + off as u64, len));
            }
            // The packets are read by the controller: out of the caches first.
            fence_buffers(&self.bufs);
            match hc.isoch(self.slot, self.dci, &packets) {
                Ok(trb) => self.groups.push_back((trb, real)),
                Err(_) => break,
            }
        }
        let _ = self.full_speed;
    }

    /// Recording: switch the microphone's streaming setting on when it's chosen, turn the
    /// packets that came back into frames, and keep packets queued.
    fn pump_capture(&mut self, hc: &mut Hc) {
        let Some(c) = self.info.capture.clone() else { return };
        let want = REC.lock().chosen == Some(self.id);
        if want != self.cap_on {
            if want {
                let _ = hc.control(self.slot, 0x01, 0x0B, c.alt as u16, c.iface as u16, None);
                let rate = self.set_rate(hc, &c);
                self.cap_queue.clear();
                self.cap_on = true;
                self.cap_last = crate::interrupts::TICKS.load(core::sync::atomic::Ordering::Relaxed);
                kprintln!("usb audio: recording from \"{}\" (setting {}, rate {}{})", self.name, c.alt, RATE, if rate { "" } else { " assumed" });
            } else {
                let _ = hc.control(self.slot, 0x01, 0x0B, 0, c.iface as u16, None);
                self.cap_on = false;
                self.cap_queue.clear();
                let _ = hc.take_completions(self.slot, self.cap_dci);
                kprintln!("usb audio: \"{}\" stopped recording", self.name);
            }
        }
        if !self.cap_on {
            return;
        }
        let Some(bufs) = self.cap_bufs.as_ref() else { return };
        let now = crate::interrupts::TICKS.load(core::sync::atomic::Ordering::Relaxed);
        let (ch, bytes) = (c.channels as usize, c.bytes as usize);
        let frame = (ch * bytes).max(1);
        let mut rec = REC.lock();
        for done in hc.take_completions(self.slot, self.cap_dci) {
            let Some(k) = self.cap_queue.iter().position(|q| q.0 == done.trb) else { continue };
            for (i, (_, slot)) in self.cap_queue.drain(..=k).enumerate() {
                if i < k {
                    continue; // (an earlier packet whose event was lost)
                }
                let asked = c.max_packet as usize * (c.burst as usize + 1);
                let len = asked.saturating_sub(done.residual as usize).min(self.cap_slot);
                let off = slot * self.cap_slot;
                let data = &bufs.bytes()[off..off + len];
                for fr in data.chunks_exact(frame) {
                    let sample = |c: usize| -> i16 {
                        let o = c * bytes;
                        match bytes {
                            2 => i16::from_le_bytes([fr[o], fr[o + 1]]),
                            3 => i16::from_le_bytes([fr[o + 1], fr[o + 2]]),
                            _ => i16::from_le_bytes([fr[o + 2], fr[o + 3]]),
                        }
                    };
                    let l = sample(0);
                    let r = if ch > 1 { sample(1) } else { l };
                    rec.frames.push_back(l);
                    rec.frames.push_back(r);
                }
            }
            self.cap_last = now;
        }
        // At most about two seconds waiting (nobody's taking them).
        while rec.frames.len() > RATE as usize * 4 {
            rec.frames.pop_front();
            rec.frames.pop_front();
        }
        drop(rec);
        // Nothing back for a fifth of a second: start the queue afresh.
        if !self.cap_queue.is_empty() && now > self.cap_last + crate::interrupts::HZ / 5 {
            self.cap_queue.clear();
            self.cap_last = now;
        }
        let total = CAP_PACKETS + 8;
        while self.cap_queue.len() < CAP_PACKETS {
            let slot = self.cap_next;
            self.cap_next = (self.cap_next + 1) % total;
            let addr = bufs.phys() + (slot * self.cap_slot) as u64;
            let len = c.max_packet as u32 * (c.burst as u32 + 1);
            match hc.isoch_trbs(self.slot, self.cap_dci, &[(addr, len)], true, c.max_packet) {
                Ok(trbs) => self.cap_queue.push_back((trbs[0], slot)),
                Err(_) => break,
            }
        }
    }
}

/// Write a buffer back from the processor's caches (the controller may not snoop them).
fn fence_buffers(d: &Dma) {
    let base = d.ptr::<u8>() as usize;
    let mut a = base & !63;
    while a < base + d.len() {
        crate::cpu::flush_line(a);
        a += 64;
    }
    crate::cpu::full_fence();
}
