//! Decoders behind one interface: packets in, pictures (YUV or RGB) and stereo sound out.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::{ACodec, AudioInfo, VCodec, VideoInfo};
use crate::image::Image;
use crate::video::aac::Aac;
use crate::video::h264d::{Accel, Decoder as H264, Frame};

/// A decoded picture.
pub enum Pic {
    /// 4:2:0 YUV (most video formats).
    Yuv(Frame),
    /// Already RGB (Motion JPEG).
    Rgb(Image),
}

pub trait VideoDec {
    /// One packet (a frame, or part of the stream).
    fn decode(&mut self, data: &[u8]);
    /// The next finished picture, in display order.
    fn pop(&mut self) -> Option<Pic>;
    /// No more packets: let out the pictures still held back.
    fn flush(&mut self);
    /// Forget everything (after a jump; the next packet is a key frame).
    fn reset(&mut self);
    /// Decoders that find the pictures in the stream themselves (MPEG-1/2 and MPEG-4 streams,
    /// where a packet may hold part of a picture or several) also time them: they keep each
    /// packet's time with the picture that starts in it.
    fn timed(&self) -> bool {
        false
    }
    fn decode_at(&mut self, data: &[u8], _pts: Option<i64>) {
        self.decode(data)
    }
    /// The next picture in display order with its time (microseconds).
    fn pop_at(&mut self) -> Option<(i64, Pic)> {
        None
    }
}

pub trait AudioDec {
    /// One packet; returns interleaved stereo at `rate()` (may be empty).
    fn decode(&mut self, data: &[u8]) -> Vec<i16>;
    fn rate(&self) -> u32;
    fn reset(&mut self);
}

/// Where a whole H.264 decoder comes from instead, if somewhere offers one (an app's player:
/// Solon's own, run with the graphics chip's video engine, when this computer has one).
static H264_ELSEWHERE: spin::Mutex<Option<fn(&[u8], bool) -> Option<Box<dyn VideoDec>>>> = spin::Mutex::new(None);

/// From now on H.264 videos ask `make` for their decoder first (`avcc`, or `annexb`).
pub fn set_h264_elsewhere(make: fn(&[u8], bool) -> Option<Box<dyn VideoDec>>) {
    *H264_ELSEWHERE.lock() = Some(make);
}

/// An H.264 decoder that uses the graphics chip's video engine, if this computer has one
/// that works (for an app's player: `user.rs`).
pub fn engine_h264(avcc: &[u8], annexb: bool) -> Option<Box<dyn VideoDec>> {
    let engine = h264_engine()?;
    if !annexb {
        let mut d = H264::new();
        d.configure(avcc).ok()?;
    }
    Some(Box::new(EngineH264::new(engine, if annexb { &[] } else { avcc }, annexb)))
}

pub fn video(info: &VideoInfo) -> Result<Box<dyn VideoDec>, String> {
    let elsewhere = *H264_ELSEWHERE.lock();
    if let Some(make) = elsewhere {
        let d = match &info.codec {
            VCodec::H264 { avcc } => make(avcc, false),
            VCodec::H264AnnexB => make(&[], true),
            _ => None,
        };
        if let Some(d) = d {
            return Ok(d);
        }
    }
    match &info.codec {
        VCodec::H264 { avcc } => {
            let mut d = H264::new();
            d.configure(avcc).map_err(|e| format!("This video's pictures can't be read ({})", e))?;
            if let Some(engine) = h264_engine() {
                return Ok(Box::new(EngineH264::new(engine, avcc, false)));
            }
            Ok(Box::new(H264Dec { d, annexb: false }))
        }
        VCodec::H264AnnexB => match h264_engine() {
            Some(engine) => Ok(Box::new(EngineH264::new(engine, &[], true))),
            None => Ok(Box::new(H264Dec { d: H264::new(), annexb: true })),
        },
        VCodec::Mjpeg => Ok(Box::new(MjpegDec { pic: None })),
        VCodec::Mpeg2 { config } => Ok(Box::new(super::mpeg2::Mpeg2Dec::new(config))),
        VCodec::Mpeg4 { config } => Ok(Box::new(super::mpeg4::Mpeg4Dec::new(config))),
        VCodec::H263 => Ok(Box::new(super::mpeg4::Mpeg4Dec::new(&[]))),
        VCodec::Hevc { hvcc } => Ok(Box::new(super::hevc::HevcDec::new(hvcc))),
        VCodec::HevcAnnexB => Ok(Box::new(super::hevc::HevcDec::new(&[]))),
        VCodec::Vp9 => Ok(Box::new(super::vp9::Vp9Dec::new())),
        VCodec::Vp8 => Ok(Box::new(super::vp8::Vp8Dec::new())),
        VCodec::Theora { headers } => Ok(Box::new(super::theora::TheoraDec::new(headers))),
        VCodec::Divx3 => Ok(Box::new(super::msmpeg4::Msmpeg4Dec::new(info.width, info.height))),
        other => Err(unsupported_video(other)),
    }
}

pub fn audio(info: &AudioInfo) -> Result<Box<dyn AudioDec>, String> {
    match &info.codec {
        ACodec::Aac { asc } => {
            let d = Aac::new(asc).map_err(|_| String::from("This video's sound can't be read"))?;
            Ok(Box::new(AacDec { rate: d.rate, d: Some(d), asc: asc.clone(), adts: false }))
        }
        ACodec::AacAdts => Ok(Box::new(AacDec { d: None, asc: Vec::new(), rate: 0, adts: true })),
        ACodec::MpegAudio => Ok(Box::new(super::mpa::MpaDec::new())),
        ACodec::Ac3 | ACodec::Eac3 => Ok(Box::new(super::ac3::Ac3Dec::new())),
        ACodec::Vorbis { headers } => Ok(Box::new(super::vorbis::VorbisDec::new(headers))),
        ACodec::Opus { head } => Ok(Box::new(super::opus::OpusDec::new(head))),
        &ACodec::Amr { wide } => Ok(Box::new(super::amr::AmrDec::new(wide))),
        ACodec::Dts => Ok(Box::new(super::dts::DtsDec::new())),
        ACodec::Flac { info } => Ok(Box::new(super::flac::FlacDec::new(info))),
        ACodec::Alac { cookie } => match super::alac::AlacDec::new(cookie, info.rate) {
            Some(d) => Ok(Box::new(d)),
            None => Err(String::from("This Apple Lossless sound's settings can't be read")),
        },
        &ACodec::Pcm { bits, big_endian, float } => Ok(Box::new(PcmDec { bits, big_endian, float, channels: info.channels.max(1), rate: info.rate.max(1) })),
        other => Err(format!("The sound is {}, which Solon can't play yet", other.name())),
    }
}

pub fn unsupported_video(c: &VCodec) -> String {
    let name = c.name();
    if matches!(c, VCodec::Hevc { .. } | VCodec::HevcAnnexB) {
        format!("This video uses {} (\"High Efficiency\"), which Solon can't play yet", name)
    } else {
        format!("This video's pictures are {}, which Solon can't play yet", name)
    }
}

// ---- H.264 ----

struct H264Dec {
    d: H264,
    annexb: bool,
}

impl VideoDec for H264Dec {
    fn decode(&mut self, data: &[u8]) {
        if self.annexb {
            self.d.decode_annexb(data);
        } else {
            let _ = self.d.decode_sample(data);
        }
    }
    fn pop(&mut self) -> Option<Pic> {
        self.d.pop().map(Pic::Yuv)
    }
    fn flush(&mut self) {
        self.d.flush();
    }
    fn reset(&mut self) {
        self.d.reset();
    }
}

// ---- H.264 by the graphics chip's video engine ----

/// Where a decoding engine for H.264 comes from, if this computer has one that works (the
/// graphics chip's video engine: `intelvd` says so once it passed its start-up test).
static H264_ENGINE: spin::Mutex<Option<fn() -> Option<Box<dyn Accel>>>> = spin::Mutex::new(None);

/// From now on H.264 videos ask `make` for a decoding engine (None: it stopped working).
pub fn set_h264_engine(make: fn() -> Option<Box<dyn Accel>>) {
    *H264_ENGINE.lock() = Some(make);
}

fn h264_engine() -> Option<Box<dyn Accel>> {
    let make = *H264_ENGINE.lock();
    make.and_then(|f| f())
}

/// The first difference between two decoders' pictures: (plane, x, y), or None if the same.
pub fn first_difference(a: &Frame, b: &Frame) -> Option<(char, usize, usize)> {
    if a.width != b.width || a.height != b.height || a.stride != b.stride {
        return Some(('s', 0, 0));
    }
    for (name, pa, pb, stride) in [('Y', &a.y, &b.y, a.stride), ('U', &a.u, &b.u, a.stride / 2), ('V', &a.v, &b.v, a.stride / 2)] {
        if pa != pb {
            let k = pa.iter().zip(pb.iter()).position(|(p, q)| p != q).unwrap_or(0);
            return Some((name, k % stride.max(1), k / stride.max(1)));
        }
    }
    None
}

/// How many pictures of each video are decoded twice (by the engine and by Solon's own
/// decoder) and compared, before the engine is trusted with the rest.
const CHECK_PICTURES: u32 = 48;

/// H.264 decoded by the graphics chip's video engine (`intelvd`), checked: for its first
/// pictures Solon's own decoder decodes the same packets alongside and each picture must be
/// the same. If one differs (or the engine fails), Solon's decoder simply carries on from
/// there, with everything it decoded so far. If the engine fails after the check, Solon's
/// decoder starts afresh at the next key frame.
struct EngineH264 {
    hw: Option<H264>,
    sw: Option<H264>,
    avcc: Vec<u8>,
    annexb: bool,
    checked: u32,
    out: alloc::collections::VecDeque<Frame>,
    /// Solon's decoder took over after the check: packets dropped until a key frame.
    wait_key: bool,
}

impl EngineH264 {
    fn new(engine: Box<dyn Accel>, avcc: &[u8], annexb: bool) -> EngineH264 {
        let mut hw = H264::new();
        let mut sw = H264::new();
        if !avcc.is_empty() {
            let _ = hw.configure(avcc);
            let _ = sw.configure(avcc);
        }
        hw.accel = Some(engine);
        EngineH264 { hw: Some(hw), sw: Some(sw), avcc: avcc.to_vec(), annexb, checked: 0, out: alloc::collections::VecDeque::new(), wait_key: false }
    }

    fn feed(d: &mut H264, data: &[u8], annexb: bool) {
        if annexb {
            d.decode_annexb(data);
        } else {
            let _ = d.decode_sample(data);
        }
    }

    /// Whether a packet holds a key frame (an IDR slice).
    fn has_key(&self, data: &[u8]) -> bool {
        if self.annexb {
            return data.windows(4).any(|w| w[0] == 0 && w[1] == 0 && w[2] == 1 && w[3] & 31 == 5);
        }
        let len = self.avcc.get(4).map_or(4, |b| (b & 3) as usize + 1);
        let mut p = 0;
        while p + len < data.len() {
            let n = data[p..p + len].iter().fold(0usize, |a, &b| a << 8 | b as usize);
            if data[p + len] & 31 == 5 {
                return true;
            }
            p += len + n;
        }
        false
    }

    /// Solon's decoder from now on: the checking one (it has everything so far), or a fresh
    /// one that waits for the next key frame.
    fn give_up(&mut self, why: &str) {
        self.hw = None;
        if self.sw.is_some() {
            kprintln!("video: {}: Solon's own decoder carries on from here", why);
        } else {
            kprintln!("video: {}: Solon's own decoder takes over from the next key frame", why);
            let mut d = H264::new();
            if !self.avcc.is_empty() {
                let _ = d.configure(&self.avcc);
            }
            self.sw = Some(d);
            self.wait_key = true;
        }
    }

    /// Pictures out of the engine (checked against Solon's decoder while checking).
    fn collect(&mut self) {
        let Some(hw) = self.hw.as_mut() else {
            if let Some(sw) = self.sw.as_mut() {
                while let Some(f) = sw.pop() {
                    self.out.push_back(f);
                }
            }
            return;
        };
        if hw.accel_failed {
            self.give_up("the graphics chip's video engine failed");
            return self.collect();
        }
        while let Some(f) = hw.pop() {
            if let Some(sw) = self.sw.as_mut() {
                let Some(g) = sw.pop() else {
                    self.give_up("the video engine gave a picture Solon's own decoder didn't");
                    self.out.push_back(f);
                    return self.collect();
                };
                if let Some((plane, x, y)) = first_difference(&f, &g) {
                    self.out.push_back(g);
                    self.give_up(&format!("picture {} from the video engine differs from Solon's own decoder's ({} at {},{})", self.checked + 1, plane, x, y));
                    return self.collect();
                }
                self.checked += 1;
                if self.checked >= CHECK_PICTURES {
                    kprintln!("video: H.264 {}x{} by the graphics chip's video engine (its first {} pictures matched Solon's own decoder's)", f.width, f.height, self.checked);
                    self.sw = None;
                }
            }
            self.out.push_back(f);
        }
    }
}

impl VideoDec for EngineH264 {
    fn decode(&mut self, data: &[u8]) {
        if let Some(hw) = self.hw.as_mut() {
            Self::feed(hw, data, self.annexb);
        }
        if self.wait_key {
            if !self.has_key(data) {
                return;
            }
            self.wait_key = false;
        }
        if let Some(sw) = self.sw.as_mut() {
            Self::feed(sw, data, self.annexb);
        }
        self.collect();
    }
    fn pop(&mut self) -> Option<Pic> {
        self.out.pop_front().map(Pic::Yuv)
    }
    fn flush(&mut self) {
        if let Some(hw) = self.hw.as_mut() {
            hw.flush();
        }
        if let Some(sw) = self.sw.as_mut() {
            sw.flush();
        }
        self.collect();
    }
    fn reset(&mut self) {
        if let Some(hw) = self.hw.as_mut() {
            hw.reset();
        }
        if let Some(sw) = self.sw.as_mut() {
            sw.reset();
        }
        self.out.clear();
    }
}

// ---- Motion JPEG ----

struct MjpegDec {
    pic: Option<Image>,
}

impl VideoDec for MjpegDec {
    fn decode(&mut self, data: &[u8]) {
        let jpeg = crate::video::avi::with_huffman_tables(data.to_vec());
        if let Ok(img) = crate::image::decode(&jpeg) {
            self.pic = Some(img);
        }
    }
    fn pop(&mut self) -> Option<Pic> {
        self.pic.take().map(Pic::Rgb)
    }
    fn flush(&mut self) {}
    fn reset(&mut self) {
        self.pic = None;
    }
}

// ---- AAC ----

struct AacDec {
    d: Option<Aac>,
    asc: Vec<u8>,
    rate: u32,
    adts: bool,
}

impl AudioDec for AacDec {
    fn decode(&mut self, data: &[u8]) -> Vec<i16> {
        if !self.adts {
            return self.d.as_mut().and_then(|d| d.decode(data).ok()).unwrap_or_default();
        }
        // ADTS: each frame has a 7 (or 9) byte header saying its format and length.
        let mut out = Vec::new();
        let mut p = 0;
        while p + 7 <= data.len() {
            if data[p] != 0xFF || data[p + 1] & 0xF0 != 0xF0 {
                p += 1;
                continue;
            }
            let protection_absent = data[p + 1] & 1 != 0;
            let profile = (data[p + 2] >> 6) + 1;
            let sfi = (data[p + 2] >> 2) & 15;
            let ch = ((data[p + 2] & 1) << 2) | (data[p + 3] >> 6);
            let len = ((data[p + 3] as usize & 3) << 11) | (data[p + 4] as usize) << 3 | (data[p + 5] as usize >> 5);
            let hdr = if protection_absent { 7 } else { 9 };
            if len < hdr || p + len > data.len() {
                break;
            }
            let asc = alloc::vec![(profile << 3) | (sfi >> 1), ((sfi & 1) << 7) | (ch << 3)];
            if self.d.is_none() || asc != self.asc {
                if let Ok(d) = Aac::new(&asc) {
                    self.rate = d.rate;
                    self.d = Some(d);
                    self.asc = asc;
                }
            }
            if let Some(d) = self.d.as_mut() {
                if let Ok(pcm) = d.decode(&data[p + hdr..p + len]) {
                    out.extend_from_slice(&pcm);
                }
            }
            p += len;
        }
        out
    }
    fn rate(&self) -> u32 {
        self.rate
    }
    fn reset(&mut self) {
        if !self.asc.is_empty() {
            if let Ok(d) = Aac::new(&self.asc) {
                self.d = Some(d);
            }
        }
    }
}

// ---- PCM ----

struct PcmDec {
    bits: u16,
    big_endian: bool,
    float: bool,
    channels: u16,
    rate: u32,
}

impl AudioDec for PcmDec {
    fn decode(&mut self, data: &[u8]) -> Vec<i16> {
        let bytes = (self.bits as usize / 8).max(1);
        let ch = self.channels as usize;
        let frame = bytes * ch;
        let mut out = Vec::with_capacity(data.len() / frame.max(1) * 2);
        let sample = |s: &[u8]| -> i16 {
            let get = |i: usize| if self.big_endian { s[i] } else { s[bytes - 1 - i] }; // most significant first
            match (bytes, self.float) {
                // 8 bits: unsigned in WAV files, signed in AIFF (the big-endian ones).
                (1, _) if self.big_endian => (s[0] as i8 as i16) << 8,
                (1, _) => ((s[0] as i16) - 128) << 8,
                (4, true) => {
                    let v = if self.big_endian { u32::from_be_bytes([s[0], s[1], s[2], s[3]]) } else { u32::from_le_bytes([s[0], s[1], s[2], s[3]]) };
                    float_to_i16(v)
                }
                _ => i16::from_be_bytes([get(0), get(1)]),
            }
        };
        for f in data.chunks_exact(frame.max(1)) {
            let l = sample(&f[..bytes]);
            let r = if ch > 1 { sample(&f[bytes..2 * bytes]) } else { l };
            out.push(l);
            out.push(r);
        }
        out
    }
    fn rate(&self) -> u32 {
        self.rate
    }
    fn reset(&mut self) {}
}

/// An IEEE float sample (as bits) to 16 bits, without floating point.
fn float_to_i16(bits: u32) -> i16 {
    let neg = bits >> 31 != 0;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let mant = (bits & 0x7F_FFFF) | 0x80_0000;
    // value = mant * 2^(exp - 150); we want value * 32767.
    let shift = exp - 150;
    let v = if exp == 0 {
        0i64
    } else if shift >= 0 {
        i64::MAX
    } else if shift > -40 {
        (mant as i64 * 32767) >> (-shift)
    } else {
        0
    };
    let v = v.min(32767) as i16;
    if neg {
        -v
    } else {
        v
    }
}
