//! The recording studio's engine (`studio.rs` is the app). Each picture of a recording is
//! made from what the scene holds, bottom first: the desktop as the main screen shows it
//! (with the pointer and clicks drawn in) or one window of it, the camera, titles and plain
//! colours. It's coded as H.264 (`video::h264::Live`: bands of macroblock rows on as many
//! cores as are free, unchanged blocks skipped without being looked at twice) on a core of
//! its own (`smp::spawn`), so the desktop never waits for it; the same core makes the
//! studio's preview. The sound, mixed by the app, is coded as FLAC there; both go into an MP4
//! kept in memory until it's saved.
//!
//! The pictures keep time by their number (from when recording started): when the coder
//! falls behind, the pictures it missed are sent as "the same again" (every block skipped),
//! so the video never runs fast or slow against the sound.

use alloc::collections::VecDeque;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use spin::Mutex;

use crate::gfx::{Canvas, Rect};
use crate::image::Image;
use crate::video::{h264, mp4};

/// One thing in a scene, as drawn into the picture.
#[derive(Clone)]
pub enum Layer {
    /// Part of the main screen (`src`, in its pixels) into `dst` (in the picture's).
    Screen { src: Rect, dst: Rect },
    /// The camera's picture, cut to fill `dst`; mirrored or not; as a circle or not.
    Camera { dst: Rect, mirror: bool, round: bool },
    /// A picture made beforehand (a title), its top-left corner at `dst`'s.
    Picture { img: Arc<Image>, dst: Rect },
    /// A plain colour.
    Fill { color: u32, dst: Rect },
}

/// One picture asked for: its number in the recording (None: for the preview only), the
/// main screen if it changed since the last one sent (its pixels, width, height), the
/// pointer and the latest clicks (in the screen's pixels; each click's age in ms), and the
/// scene (with the one being faded from, and how far the fade has gone: 0..=255).
pub struct Capture {
    pub index: Option<u64>,
    pub screen: Option<(Arc<Vec<u32>>, usize, usize)>,
    pub pointer: Option<(i32, i32)>,
    pub clicks: Vec<(i32, i32, u32)>,
    pub layers: Vec<Layer>,
    pub fade: Option<(Vec<Layer>, u32)>,
}

/// A recording being made: the coder, and the last picture number coded.
pub struct Recording {
    pub enc: h264::Live,
    pub last: Option<u64>,
}

/// What the app and the engine's core share.
pub struct Engine {
    /// The recording's size.
    pub w: usize,
    pub h: usize,
    pub queue: Mutex<VecDeque<Capture>>,
    /// Rung when there's a picture to make (or it should stop).
    pub bell: AtomicU64,
    pub stop: AtomicBool,
    /// Working on a picture now (the app waits for this to clear before finishing a file).
    pub busy: AtomicBool,
    /// The newest picture from the camera.
    pub camera: Mutex<Option<Arc<Image>>>,
    /// The preview: the size wanted, the newest one, and how many have been made.
    pub preview_size: Mutex<(usize, usize)>,
    pub preview: Mutex<Option<Image>>,
    pub previews: AtomicU64,
    pub rec: Mutex<Option<Recording>>,
    pub mux: Mutex<Option<mp4::Muxer>>,
    /// Pictures coded, pictures sent again because the coder was behind, time spent (us).
    pub coded: AtomicU64,
    pub repeated: AtomicU64,
    pub busy_us: AtomicU64,
    /// The file's size so far.
    pub bytes: AtomicU64,
}

impl Engine {
    pub fn new(w: usize, h: usize) -> Engine {
        Engine {
            w,
            h,
            queue: Mutex::new(VecDeque::new()),
            bell: AtomicU64::new(0),
            stop: AtomicBool::new(false),
            busy: AtomicBool::new(false),
            camera: Mutex::new(None),
            preview_size: Mutex::new((320, 180)),
            preview: Mutex::new(None),
            previews: AtomicU64::new(0),
            rec: Mutex::new(None),
            mux: Mutex::new(None),
            coded: AtomicU64::new(0),
            repeated: AtomicU64::new(0),
            busy_us: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
        }
    }

    /// Ask for a picture (false if two are waiting already: the coder is behind).
    pub fn send(&self, c: Capture) -> bool {
        let mut q = self.queue.lock();
        if q.len() >= 2 {
            // (A preview can always wait for the next one; a recorded picture is sent again.)
            return false;
        }
        q.push_back(c);
        drop(q);
        self.bell.fetch_add(1, SeqCst);
        crate::smp::ring();
        true
    }

    /// Nothing waiting and nothing being made.
    pub fn idle(&self) -> bool {
        self.queue.lock().is_empty() && !self.busy.load(SeqCst)
    }

    /// Start recording: a coder for this size, and an empty file. `bands`: slices (about
    /// one per core).
    pub fn begin(&self, fps: u32, qp: i32, bands: usize) {
        let enc = h264::Live::new(self.w, self.h, qp, bands, fps * 5);
        *self.mux.lock() = Some(mp4::Muxer::new(self.w as u32, self.h as u32, fps * 1000, 1000, enc.sps(), enc.pps(), None));
        *self.rec.lock() = Some(Recording { enc, last: None });
        self.coded.store(0, SeqCst);
        self.repeated.store(0, SeqCst);
        self.bytes.store(0, SeqCst);
    }

    /// Stop recording (once `idle`): the file so far, to be finished by the app.
    pub fn end(&self) -> Option<mp4::Muxer> {
        *self.rec.lock() = None;
        self.mux.lock().take()
    }
}

/// The engine's core: what it keeps from picture to picture.
pub struct Worker {
    eng: Arc<Engine>,
    screen: Option<(Arc<Vec<u32>>, usize, usize)>,
    out: Canvas,
    other: Canvas,
    /// The pointer as a picture (premultiplied, 256 wide), its hot spot, and its size.
    arrow: (Vec<u32>, usize, usize, usize),
    scratch: Vec<u32>,
    last_preview: u64,
}

impl Worker {
    pub fn new(eng: Arc<Engine>) -> Worker {
        let (w, h) = (eng.w, eng.h);
        Worker { eng, screen: None, out: Canvas::new(w, h), other: Canvas::new(0, 0), arrow: crate::cursor::recording_arrow(1), scratch: Vec::new(), last_preview: 0 }
    }

    /// Make the next picture asked for. False if none was waiting.
    pub fn step(&mut self) -> bool {
        let eng = self.eng.clone();
        eng.busy.store(true, SeqCst);
        let Some(c) = eng.queue.lock().pop_front() else {
            eng.busy.store(false, SeqCst);
            return false;
        };
        let t0 = crate::cpu::now_us();
        if c.screen.is_some() {
            self.screen = c.screen.clone();
        }
        let (w, h) = (eng.w, eng.h);
        let mut out = core::mem::replace(&mut self.out, Canvas::new(0, 0));
        self.compose(&mut out, &c.layers, &c);
        if let Some((from, t)) = &c.fade {
            let mut other = core::mem::replace(&mut self.other, Canvas::new(0, 0));
            if other.w != w || other.h != h {
                other = Canvas::new(w, h);
            }
            self.compose(&mut other, from, &c);
            for (n, &o) in out.px.iter_mut().zip(&other.px) {
                *n = lerp(o, *n, *t);
            }
            self.other = other;
        }
        // Recorded: the pictures missed sent again first, then this one.
        if let Some(index) = c.index {
            let mut g = eng.rec.lock();
            if let Some(r) = g.as_mut() {
                let run = |n: usize, f: &(dyn Fn(usize) + Sync)| crate::smp::run(n, f);
                let add = |nals: Vec<Vec<u8>>, key: bool| {
                    let refs: Vec<&[u8]> = nals.iter().map(|n| n.as_slice()).collect();
                    if let Some(m) = eng.mux.lock().as_mut() {
                        m.add_video(&refs, key);
                        eng.bytes.store(m.payload().len() as u64, SeqCst);
                    }
                };
                match r.last {
                    Some(l) if index <= l => {}
                    Some(l) => {
                        for _ in l + 1..index {
                            add(r.enc.repeat(), false);
                            eng.repeated.fetch_add(1, SeqCst);
                        }
                        let (nals, key) = r.enc.encode(&out.px, false, &run);
                        add(nals, key);
                        eng.coded.fetch_add(1, SeqCst);
                        r.last = Some(index);
                    }
                    None => {
                        // The first picture shows from the start.
                        let (nals, key) = r.enc.encode(&out.px, true, &run);
                        add(nals, key);
                        for _ in 0..index {
                            add(r.enc.repeat(), false);
                        }
                        eng.coded.fetch_add(1, SeqCst);
                        r.last = Some(index);
                    }
                }
            }
        }
        // The preview, ten times a second at most.
        let now = crate::cpu::now_us();
        if now >= self.last_preview + 100_000 || c.index.is_none() {
            self.last_preview = now;
            let (pw, ph) = *eng.preview_size.lock();
            if pw > 0 && ph > 0 {
                let mut px = alloc::vec![0u32; pw * ph];
                scale(&out.px, w, h, Rect::new(0, 0, w as i32, h as i32), &mut px, pw, ph, Rect::new(0, 0, pw as i32, ph as i32), false);
                *eng.preview.lock() = Some(Image { w: pw, h: ph, px, opaque: true });
                eng.previews.fetch_add(1, SeqCst);
            }
        }
        self.out = out;
        eng.busy_us.fetch_add(crate::cpu::now_us() - t0, SeqCst);
        eng.busy.store(false, SeqCst);
        true
    }

    /// Draw a scene's layers into `out`.
    fn compose(&mut self, out: &mut Canvas, layers: &[Layer], c: &Capture) {
        let (w, h) = (out.w, out.h);
        out.px.iter_mut().for_each(|p| *p = 0xFF00_0000);
        for l in layers {
            match l {
                Layer::Screen { src, dst } => {
                    let Some((px, sw, sh)) = &self.screen else { continue };
                    let s = clip(*src, *sw, *sh);
                    if s.w <= 0 || s.h <= 0 {
                        continue;
                    }
                    scale(px, *sw, *sh, s, &mut out.px, w, h, *dst, false);
                    // The pointer and the clicks, where they are in this part of the screen.
                    let map = |x: i32, y: i32| (dst.x + ((x - s.x) as i64 * dst.w as i64 / s.w as i64) as i32, dst.y + ((y - s.y) as i64 * dst.h as i64 / s.h as i64) as i32);
                    let zoom = dst.w as f32 / s.w as f32;
                    for &(x, y, age) in &c.clicks {
                        if s.contains(x, y) {
                            let (cx, cy) = map(x, y);
                            let r = ((10.0 + age as f32 / 14.0) * zoom.max(0.6)) as i32;
                            let a = 230u32.saturating_sub(age * 230 / 450);
                            out.set_clip(*dst);
                            out.ring(cx, cy, r, ((3.0 * zoom) as i32).max(2), crate::gfx::rgb(255, 200, 40), a);
                            out.reset_clip();
                        }
                    }
                    if let Some((x, y)) = c.pointer {
                        if s.contains(x, y) {
                            let (cx, cy) = map(x, y);
                            self.draw_arrow(out, cx, cy, *dst, zoom);
                        }
                    }
                }
                Layer::Camera { dst, mirror, round } => {
                    let Some(img) = self.eng.camera.lock().clone() else {
                        out.fill_rect(dst.x, dst.y, dst.w, dst.h, crate::gfx::rgb(40, 44, 52));
                        continue;
                    };
                    let d = *dst;
                    if d.w <= 0 || d.h <= 0 || img.w == 0 || img.h == 0 {
                        continue;
                    }
                    // Cut to fill: the middle of the camera's picture, in the shape of `dst`.
                    let (iw, ih) = (img.w as i64, img.h as i64);
                    let s = if iw * d.h as i64 > ih * d.w as i64 {
                        let cw = (ih * d.w as i64 / d.h as i64) as i32;
                        Rect::new((img.w as i32 - cw) / 2, 0, cw, img.h as i32)
                    } else {
                        let ch = (iw * d.h as i64 / d.w as i64) as i32;
                        Rect::new(0, (img.h as i32 - ch) / 2, img.w as i32, ch)
                    };
                    let n = (d.w * d.h) as usize;
                    self.scratch.clear();
                    self.scratch.resize(n, 0);
                    scale(&img.px, img.w, img.h, s, &mut self.scratch, d.w as usize, d.h as usize, Rect::new(0, 0, d.w, d.h), *mirror);
                    // Filling the picture: as it is.
                    if !*round && d.x <= 0 && d.y <= 0 && d.x + d.w >= w as i32 && d.y + d.h >= h as i32 {
                        let tmp = core::mem::take(&mut self.scratch);
                        scale(&tmp, d.w as usize, d.h as usize, Rect::new(0, 0, d.w, d.h), &mut out.px, w, h, d, false);
                        self.scratch = tmp;
                        continue;
                    }
                    // Into the picture, with smooth round corners (or as a circle).
                    let rad = if *round { d.w.min(d.h) as f32 / 2.0 } else { (d.w.min(d.h) / 14).max(4) as f32 };
                    let (fw, fh) = (d.w as f32, d.h as f32);
                    for yy in 0..d.h {
                        let oy = d.y + yy;
                        if oy < 0 || oy >= h as i32 {
                            continue;
                        }
                        for xx in 0..d.w {
                            let ox = d.x + xx;
                            if ox < 0 || ox >= w as i32 {
                                continue;
                            }
                            let (px_, py_) = (xx as f32 + 0.5, yy as f32 + 0.5);
                            let qx = (rad - px_).max(px_ - (fw - rad)).max(0.0);
                            let qy = (rad - py_).max(py_ - (fh - rad)).max(0.0);
                            let dist = libm::sqrtf(qx * qx + qy * qy) - rad;
                            let cov = (0.5 - dist).clamp(0.0, 1.0);
                            if cov <= 0.0 {
                                continue;
                            }
                            let mut p = self.scratch[(yy * d.w + xx) as usize];
                            // A thin light rim.
                            let rim = (dist + 2.5).clamp(0.0, 1.0);
                            if rim > 0.0 {
                                p = lerp(p, 0xFFF0_F2F6, (rim * 200.0) as u32);
                            }
                            let i = oy as usize * w + ox as usize;
                            out.px[i] = lerp(out.px[i], p, (cov * 256.0) as u32);
                        }
                    }
                }
                Layer::Picture { img, dst } => out.draw_image(img, dst.x, dst.y),
                Layer::Fill { color, dst } => out.fill_rect(dst.x, dst.y, dst.w, dst.h, *color),
            }
        }
    }

    /// The pointer at (x, y) in the picture (its tip there), inside `area`.
    fn draw_arrow(&mut self, out: &mut Canvas, x: i32, y: i32, area: Rect, zoom: f32) {
        let z = if zoom >= 1.6 { 2 } else { 1 };
        if self.arrow.3 != if z == 1 { 16 } else { 17 * z } {
            self.arrow = crate::cursor::recording_arrow(z);
        }
        let (img, hx, hy, size) = (&self.arrow.0, self.arrow.1 as i32, self.arrow.2 as i32, self.arrow.3 as i32);
        let (w, h) = (out.w as i32, out.h as i32);
        for row in 0..size {
            let oy = y - hy + row;
            if oy < area.y.max(0) || oy >= (area.y + area.h).min(h) {
                continue;
            }
            for col in 0..size {
                let ox = x - hx + col;
                if ox < area.x.max(0) || ox >= (area.x + area.w).min(w) {
                    continue;
                }
                let s = img[(row * 256 + col) as usize];
                let a = s >> 24;
                if a == 0 {
                    continue;
                }
                let i = (oy * w + ox) as usize;
                let d = out.px[i];
                // (Premultiplied: the picture plus what's under it, by what it leaves.)
                let ch = |sh: u32| (((s >> sh) & 0xFF) + ((d >> sh) & 0xFF) * (255 - a) / 255).min(255) << sh;
                out.px[i] = 0xFF00_0000 | ch(16) | ch(8) | ch(0);
            }
        }
    }
}

/// `r` cut to a w x h picture.
fn clip(r: Rect, w: usize, h: usize) -> Rect {
    let x0 = r.x.max(0);
    let y0 = r.y.max(0);
    let x1 = (r.x + r.w).min(w as i32);
    let y1 = (r.y + r.h).min(h as i32);
    Rect::new(x0, y0, (x1 - x0).max(0), (y1 - y0).max(0))
}

/// `a` to `b` by t/256 (opaque).
#[inline]
fn lerp(a: u32, b: u32, t: u32) -> u32 {
    let t = t.min(256);
    let rb = (((a & 0x00FF_00FF) * (256 - t) + (b & 0x00FF_00FF) * t) >> 8) & 0x00FF_00FF;
    let g = (((a & 0x0000_FF00) * (256 - t) + (b & 0x0000_FF00) * t) >> 8) & 0x0000_FF00;
    0xFF00_0000 | rb | g
}

/// Part `s` of a picture (sw x sh) into part `d` of another (dw x dh), smoothly (bilinear;
/// copied as it is when the sizes match), mirrored left to right if asked.
#[allow(clippy::too_many_arguments)]
pub fn scale(src: &[u32], sw: usize, sh: usize, s: Rect, dst: &mut [u32], dw: usize, dh: usize, d: Rect, mirror: bool) {
    let dc = clip(d, dw, dh);
    let s = clip(s, sw, sh);
    if dc.w <= 0 || dc.h <= 0 || s.w <= 0 || s.h <= 0 || d.w <= 0 || d.h <= 0 {
        return;
    }
    if s.w == d.w && s.h == d.h && !mirror {
        for y in dc.y..dc.y + dc.h {
            let sy = (s.y + y - d.y) as usize;
            let sx = (s.x + dc.x - d.x) as usize;
            let o = y as usize * dw + dc.x as usize;
            dst[o..o + dc.w as usize].copy_from_slice(&src[sy * sw + sx..sy * sw + sx + dc.w as usize]);
        }
        return;
    }
    // Where each column comes from: the pixel to its left, and how far to the next (of 256).
    let cols: Vec<(usize, u32)> = (dc.x..dc.x + dc.w)
        .map(|x| {
            let k = if mirror { d.w - 1 - (x - d.x) } else { x - d.x };
            let f = ((k as i64 * 2 + 1) * s.w as i64 * 128 / d.w as i64 - 128).max(0);
            let (i, t) = ((f >> 8) as i32, (f & 255) as u32);
            let i = i.min(s.w - 1);
            ((s.x + i) as usize, if i + 1 < s.w { t } else { 0 })
        })
        .collect();
    for y in dc.y..dc.y + dc.h {
        let f = (((y - d.y) as i64 * 2 + 1) * s.h as i64 * 128 / d.h as i64 - 128).max(0);
        let (j, ty) = (((f >> 8) as i32).min(s.h - 1), (f & 255) as u32);
        let r0 = (s.y + j) as usize * sw;
        let r1 = (s.y + (j + 1).min(s.h - 1)) as usize * sw;
        let o = y as usize * dw + dc.x as usize;
        for (k, &(sx, tx)) in cols.iter().enumerate() {
            let top = lerp(src[r0 + sx], src[r0 + sx + (tx > 0) as usize], tx);
            let bot = lerp(src[r1 + sx], src[r1 + sx + (tx > 0) as usize], tx);
            dst[o + k] = lerp(top, bot, ty);
        }
    }
}

/// Start the engine's core (`Worker` there until `stop`). If no core is free, the worker is
/// given back: the app then calls `step` itself.
pub fn spawn(eng: Arc<Engine>) -> Result<(), Worker> {
    if !crate::smp::can_spawn() {
        return Err(Worker::new(eng));
    }
    let mut w = Worker::new(eng.clone());
    let e = eng.clone();
    let task = alloc::boxed::Box::new(move || loop {
        let seen = e.bell.load(SeqCst);
        if e.stop.load(SeqCst) {
            break;
        }
        if !w.step() {
            crate::smp::sleep_on(&e.bell, seen);
        }
    });
    // (Taken between asking and spawning: a fresh worker for the app.)
    crate::smp::spawn(task).map_err(|_| Worker::new(eng))
}
