//! USB cameras (USB Video Class): webcams, and the camera built into most laptops, which is a
//! USB device inside. The Camera app shows its picture and takes photos.
//!
//! As the UVC specification and Linux's uvcvideo do it: the configuration descriptor's video
//! streaming interface lists formats (Motion-JPEG preferred, else uncompressed YUY2) with
//! their frame sizes, and alternate settings whose isochronous IN endpoints differ in how much
//! they carry. When the Camera app is open: the stream's "probe" and "commit" controls agree a
//! format, size and frame rate with the camera; the alternate setting with the largest
//! endpoint is chosen (its endpoint was set up when the camera was plugged in); packets are
//! kept queued, one per service interval. Each packet starts with a payload header (frame ID
//! bit, end of frame, error); the payloads make up each picture, and the newest whole one is
//! kept for the app. Motion-JPEG frames usually leave out their Huffman tables, so the
//! standard ones are added before decoding.
//!
//! On USB 3 (xHCI) controllers, and on USB 2 (EHCI) ones for high-speed cameras (built into
//! laptops from about 2010 to 2014, behind the chipset's own hub), through EHCI's isochronous
//! transfer descriptors (`ehci.rs`).

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use spin::Mutex;

use crate::hc::Hc;
use crate::memory::Dma;
use crate::xhci::dma_buf;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Mjpeg,
    Yuy2,
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub index: u8,
    pub w: u16,
    pub h: u16,
    /// 100 ns units.
    pub interval: u32,
}

#[derive(Clone, Debug)]
pub struct VideoFormat {
    pub index: u8,
    pub kind: Kind,
    pub frames: Vec<Frame>,
}

/// What a camera offers, from its configuration descriptor.
#[derive(Clone, Debug)]
pub struct Info {
    pub vc_iface: u8,
    pub vs_iface: u8,
    /// UVC version (0x0100, 0x0110, 0x0150): the probe control's length depends on it.
    pub uvc: u16,
    pub formats: Vec<VideoFormat>,
    /// Alternate settings of the streaming interface with an isochronous IN endpoint:
    /// (setting, endpoint address, max packet (with its extra transactions in bits 12:11),
    /// bInterval).
    pub alts: Vec<(u8, u8, u16, u8)>,
    /// Every interface of the video function.
    pub ifaces: Vec<u8>,
}

fn le16(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}
fn le32(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

const YUY2_GUID: [u8; 16] = [0x59, 0x55, 0x59, 0x32, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71];

/// Find a USB camera in a configuration descriptor.
pub fn parse(cfg: &[u8]) -> Option<Info> {
    let (mut vc, mut vs, mut uvc) = (None, None, 0x0100u16);
    let mut formats: Vec<VideoFormat> = Vec::new();
    let mut alts = Vec::new();
    let mut ifaces = Vec::new();
    // The interface being read: (number, alt, subclass).
    let mut cur: Option<(u8, u8, u8)> = None;
    let mut i = 0;
    while i + 2 <= cfg.len() {
        let len = cfg[i] as usize;
        if len < 2 || i + len > cfg.len() {
            break;
        }
        let b = &cfg[i..i + len];
        match b[1] {
            4 if len >= 9 => {
                cur = (b[5] == 0x0E).then_some((b[2], b[3], b[6]));
                if let Some((num, _, sub)) = cur {
                    if !ifaces.contains(&num) {
                        ifaces.push(num);
                    }
                    if sub == 1 && vc.is_none() {
                        vc = Some(num);
                    }
                    if sub == 2 && vs.is_none() {
                        vs = Some(num);
                    }
                }
            }
            0x24 if len >= 3 => match (cur, b[2]) {
                (Some((_, _, 1)), 1) if len >= 5 => uvc = le16(b, 3),
                (Some((n, _, 2)), 4) if Some(n) == vs && len >= 22 && b[5..21] == YUY2_GUID => {
                    formats.push(VideoFormat { index: b[3], kind: Kind::Yuy2, frames: Vec::new() });
                }
                (Some((n, _, 2)), 6) if Some(n) == vs && len >= 11 => {
                    formats.push(VideoFormat { index: b[3], kind: Kind::Mjpeg, frames: Vec::new() });
                }
                // A frame of the format just before it (MJPEG's or uncompressed's).
                (Some((n, _, 2)), 5 | 7) if Some(n) == vs && len >= 26 => {
                    let want = if b[2] == 7 { Kind::Mjpeg } else { Kind::Yuy2 };
                    if let Some(f) = formats.last_mut().filter(|f| f.kind == want) {
                        f.frames.push(Frame { index: b[3], w: le16(b, 5), h: le16(b, 7), interval: le32(b, 21) });
                    }
                }
                _ => {}
            },
            5 if len >= 7 => {
                if let Some((n, alt, 2)) = cur {
                    let (addr, attr) = (b[2], b[3]);
                    if Some(n) == vs && addr & 0x80 != 0 && attr & 3 == 1 {
                        alts.push((alt, addr, le16(b, 4), b[6].max(1)));
                    }
                }
            }
            _ => {}
        }
        i += len;
    }
    formats.retain(|f| !f.frames.is_empty());
    if formats.is_empty() || alts.is_empty() {
        return None;
    }
    Some(Info { vc_iface: vc?, vs_iface: vs?, uvc, formats, alts, ifaces })
}

/// What a packet carries at most: max packet x (1 + extra transactions).
fn alt_bytes(mp: u16) -> usize {
    (mp & 0x7FF) as usize * (((mp >> 11) & 3) as usize + 1)
}

/// The camera's newest picture, for the Camera app: the camera's name, whether the app wants
/// pictures, and the newest whole one (Motion-JPEG bytes, or YUY2 with its size).
pub struct Shared {
    pub cameras: Vec<(u32, String)>,
    pub want: bool,
    pub frame: Option<(Kind, u16, u16, Vec<u8>)>,
    pub seq: u64,
    pub problem: Option<String>,
}

pub static CAMERA: Mutex<Shared> = Mutex::new(Shared { cameras: Vec::new(), want: false, frame: None, seq: 0, problem: None });

/// Packets kept queued.
const QUEUED: usize = 32;

/// A plugged-in camera (owned by usb.rs).
pub struct Device {
    pub id: u32,
    pub ctrl: usize,
    pub slot: u8,
    pub name: String,
    info: Info,
    /// The streaming setting used (the one with the largest endpoint), and its endpoint.
    alt: (u8, u8, u16, u8),
    pub dci: u8,
    on: bool,
    bufs: Dma,
    slot_bytes: usize,
    next: usize,
    queue: VecDeque<(u64, usize)>,
    /// The picture being put together, its frame ID bit, and whether a packet of it was bad.
    building: Vec<u8>,
    fid: u8,
    bad: bool,
    /// The format and size agreed.
    format: Option<(Kind, u16, u16)>,
    last: u64,
}

impl Device {
    pub fn new(id: u32, ctrl: usize, slot: u8, name: String, info: Info) -> Device {
        let alt = *info.alts.iter().max_by_key(|a| alt_bytes(a.2)).unwrap();
        let slot_bytes = alt_bytes(alt.2).next_multiple_of(64);
        let sizes: Vec<String> = info
            .formats
            .iter()
            .map(|f| alloc::format!("{:?} {}", f.kind, f.frames.iter().map(|fr| alloc::format!("{}x{}", fr.w, fr.h)).collect::<Vec<_>>().join(" ")))
            .collect();
        kprintln!("uvc: \"{}\": UVC {:x}.{:02x} (interfaces {} and {}), {}; streaming setting {} (endpoint {:#x}, {} bytes a packet)", name, info.uvc >> 8, info.uvc & 0xFF, info.vc_iface, info.vs_iface, sizes.join("; "), alt.0, alt.1, alt_bytes(alt.2));
        Device { id, ctrl, slot, name, alt, dci: (alt.1 & 0xF) * 2 + 1, on: false, bufs: Dma::new(slot_bytes * (QUEUED + 8), 4096), slot_bytes, next: 0, queue: VecDeque::new(), building: Vec::new(), fid: 0, bad: false, format: None, last: 0, info }
    }

    /// The endpoint to set up when the camera is configured.
    pub fn endpoint(&self) -> crate::xhci::EpConfig {
        let mp = self.alt.2;
        crate::xhci::EpConfig { dci: self.dci, kind: crate::xhci::EpType::IsochIn, max_packet: mp & 0x7FF, interval: self.alt.3, max_burst: ((mp >> 11) & 3) as u8 }
    }

    pub fn ifaces(&self) -> Vec<u8> {
        self.info.ifaces.clone()
    }

    /// The format and size to ask for: Motion-JPEG if offered, at the size nearest 640 x 480
    /// (no bigger than 1280 x 720 with Motion-JPEG, 640 x 480 uncompressed: the packets must
    /// carry it).
    fn choice(&self) -> Option<(&VideoFormat, &Frame)> {
        let f = self.info.formats.iter().find(|f| f.kind == Kind::Mjpeg).or_else(|| self.info.formats.first())?;
        let limit = if f.kind == Kind::Mjpeg { 1280 * 720 } else { 640 * 480 };
        let fr = f.frames.iter().filter(|fr| (fr.w as u32 * fr.h as u32) <= limit).min_by_key(|fr| (fr.w as i32 - 640).abs() + (fr.h as i32 - 480).abs()).or(f.frames.iter().min_by_key(|fr| fr.w as u32 * fr.h as u32))?;
        Some((f, fr))
    }

    /// Agree the format with the camera (probe, then commit) and start the stream.
    fn start(&mut self, hc: &mut Hc) -> Result<(), String> {
        let (f, fr) = self.choice().ok_or("no picture format Theos can show")?;
        let (fmt_index, kind, frame, w, h, interval) = (f.index, f.kind, fr.index, fr.w, fr.h, fr.interval);
        let len = if self.info.uvc >= 0x0150 { 48 } else if self.info.uvc >= 0x0110 { 34 } else { 26 };
        let mut buf = dma_buf(64);
        {
            let p = buf.bytes_mut();
            p[..64].fill(0);
            p[0] = 1; // keep the frame interval
            p[2] = fmt_index;
            p[3] = frame;
            p[4..8].copy_from_slice(&interval.max(333_333).to_le_bytes());
        }
        let vs = self.info.vs_iface as u16;
        // SET_CUR probe, GET_CUR probe (what the camera can do), SET_CUR commit.
        hc.control(self.slot, 0x21, 0x01, 1 << 8, vs, Some((&buf, len))).map_err(|_| String::from("the camera didn't take the probe"))?;
        hc.control(self.slot, 0xA1, 0x81, 1 << 8, vs, Some((&buf, len))).map_err(|_| String::from("the camera didn't answer the probe"))?;
        let (max_frame, max_payload) = {
            let p = buf.bytes();
            (le32(p, 18), le32(p, 22))
        };
        hc.control(self.slot, 0x21, 0x01, 2 << 8, vs, Some((&buf, len))).map_err(|_| String::from("the camera didn't take the commit"))?;
        hc.control(self.slot, 0x01, 0x0B, self.alt.0 as u16, vs, None).map_err(|_| String::from("the camera's streaming setting didn't switch on"))?;
        self.format = Some((kind, w, h));
        self.queue.clear();
        self.building.clear();
        self.on = true;
        self.last = crate::interrupts::TICKS.load(core::sync::atomic::Ordering::Relaxed);
        kprintln!("uvc: \"{}\" streaming {:?} {}x{} (frames up to {} bytes, packets up to {}, setting {})", self.name, kind, w, h, max_frame, max_payload, self.alt.0);
        Ok(())
    }

    fn stop(&mut self, hc: &mut Hc) {
        let _ = hc.control(self.slot, 0x01, 0x0B, 0, self.info.vs_iface as u16, None);
        self.on = false;
        self.queue.clear();
        let _ = hc.take_completions(self.slot, self.dci);
        kprintln!("uvc: \"{}\" stopped", self.name);
    }

    /// Called from usb.rs's poll: start or stop with the Camera app, collect pictures, and
    /// keep packets queued.
    pub fn pump(&mut self, hc: &mut Hc) {
        let want = CAMERA.lock().want;
        if want != self.on {
            if want {
                if let Err(e) = self.start(hc) {
                    kprintln!("uvc: \"{}\": {}", self.name, e);
                    let mut c = CAMERA.lock();
                    c.problem = Some(e);
                    c.want = false;
                    return;
                }
            } else {
                self.stop(hc);
            }
        }
        if !self.on {
            return;
        }
        let now = crate::interrupts::TICKS.load(core::sync::atomic::Ordering::Relaxed);
        let asked = alt_bytes(self.alt.2);
        for done in hc.take_completions(self.slot, self.dci) {
            let Some(k) = self.queue.iter().position(|q| q.0 == done.trb) else { continue };
            let slot = self.queue[k].1;
            self.queue.drain(..=k);
            self.last = now;
            let len = asked.saturating_sub(done.residual as usize).min(self.slot_bytes);
            let off = slot * self.slot_bytes;
            let p = &self.bufs.bytes()[off..off + len];
            self.payload_owned(p.to_vec());
        }
        if !self.queue.is_empty() && now > self.last + crate::interrupts::HZ / 5 {
            self.queue.clear();
            self.last = now;
        }
        let total = QUEUED + 8;
        while self.queue.len() < QUEUED {
            let slot = self.next;
            self.next = (self.next + 1) % total;
            let addr = self.bufs.phys() + (slot * self.slot_bytes) as u64;
            match hc.isoch_trbs(self.slot, self.dci, &[(addr, asked as u32)], true, self.alt.2 & 0x7FF) {
                Ok(t) => self.queue.push_back((t[0], slot)),
                Err(_) => break,
            }
        }
    }

    fn payload_owned(&mut self, p: Vec<u8>) {
        self.payload(&p);
    }

    /// One packet: its payload header, then a piece of the picture.
    fn payload(&mut self, p: &[u8]) {
        if p.len() < 2 {
            return;
        }
        let hl = p[0] as usize;
        if hl < 2 || hl > p.len() {
            return;
        }
        let flags = p[1];
        let fid = flags & 1;
        // A new frame ID: the picture before it is whole.
        if fid != self.fid && !self.building.is_empty() {
            self.finish();
        }
        self.fid = fid;
        if flags & 0x40 != 0 {
            self.bad = true;
        }
        self.building.extend_from_slice(&p[hl..]);
        if flags & 0x02 != 0 {
            self.finish();
        }
        if self.building.len() > 8 << 20 {
            self.building.clear();
        }
    }

    fn finish(&mut self) {
        let data = core::mem::take(&mut self.building);
        let bad = core::mem::replace(&mut self.bad, false);
        let Some((kind, w, h)) = self.format else { return };
        let whole = match kind {
            Kind::Mjpeg => data.len() > 4 && data[0] == 0xFF && data[1] == 0xD8,
            Kind::Yuy2 => data.len() >= w as usize * h as usize * 2,
        };
        if bad || !whole {
            return;
        }
        let mut c = CAMERA.lock();
        c.frame = Some((kind, w, h, data));
        c.seq += 1;
    }
}

/// A picture from the camera as an image: Motion-JPEG decoded (with the standard Huffman
/// tables added if it left them out), or YUY2 turned into colours.
pub fn decode(kind: Kind, w: u16, h: u16, data: &[u8]) -> Option<crate::image::Image> {
    match kind {
        Kind::Mjpeg => crate::image::decode(&crate::video::avi::with_huffman_tables(data.to_vec())).ok(),
        Kind::Yuy2 => {
            let (w, h) = (w as usize, h as usize);
            let mut px = Vec::with_capacity(w * h);
            for pair in data[..w * h * 2].chunks_exact(4) {
                let (y0, u, y1, v) = (pair[0] as i32, pair[1] as i32 - 128, pair[2] as i32, pair[3] as i32 - 128);
                for y in [y0, y1] {
                    let c = (y - 16).max(0) * 298;
                    let r = ((c + 409 * v + 128) >> 8).clamp(0, 255) as u32;
                    let g = ((c - 100 * u - 208 * v + 128) >> 8).clamp(0, 255) as u32;
                    let b = ((c + 516 * u + 128) >> 8).clamp(0, 255) as u32;
                    px.push(0xFF00_0000 | r << 16 | g << 8 | b);
                }
            }
            Some(crate::image::Image { w, h, px, opaque: true })
        }
    }
}

/// Boot option "testcamera" (QEMU has no camera): a pretend one whose pictures (colour bars
/// with a square moving across, uncompressed YUY2 like a real camera's) go through the same
/// path to the Camera app.
static TEST: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn add_test_camera() {
    TEST.store(true, core::sync::atomic::Ordering::Relaxed);
    CAMERA.lock().cameras.push((u32::MAX, String::from("Test camera")));
    kprintln!("uvc: a pretend camera (boot option testcamera)");
}

/// The pretend camera's next picture, while the Camera app wants pictures.
pub fn test_frame(now: u64) {
    if !TEST.load(core::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mut c = CAMERA.lock();
    if !c.want || now % 5 != 0 {
        return;
    }
    let (w, h) = (320usize, 240usize);
    // Colour bars in Y, U, V, and a white square that moves.
    const BARS: [(u8, u8, u8); 6] = [(235, 128, 128), (210, 16, 146), (170, 166, 16), (145, 54, 34), (106, 202, 222), (81, 90, 240)];
    let sq = (now as usize * 4) % (w - 40);
    let mut data = Vec::with_capacity(w * h * 2);
    for y in 0..h {
        for x in (0..w).step_by(2) {
            let (yy, u, v) = if (sq..sq + 40).contains(&x) && (100..140).contains(&y) { (235, 128, 128) } else { BARS[x * 6 / w] };
            data.extend_from_slice(&[yy, u, yy, v]);
        }
    }
    c.frame = Some((Kind::Yuy2, w as u16, h as u16, data));
    c.seq += 1;
}
