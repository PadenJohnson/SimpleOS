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
//!
//! Only what changed is worked on (`math::diff`): the app sends the tiles of the screen
//! that changed (from the desktop's change map, not a copy of the whole screen); here they
//! are followed through the scene into a map of the recording's picture (with the camera's
//! new pictures, and where the pointer and the clicks were and are), only those parts are
//! drawn again, and the coder looks only at those blocks. Every 60th picture is drawn whole
//! and every block looked at, and anything the map missed is said in the log.

use alloc::collections::VecDeque;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use spin::Mutex;

use crate::gfx::{Canvas, Rect};
use crate::image::Image;
use crate::math::diff::TileMap;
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

/// What changed of the main screen: its size, whether this is all of it, and each changed
/// rectangle with its pixels.
pub struct Patch {
    pub w: usize,
    pub h: usize,
    pub full: bool,
    pub rects: Vec<(Rect, Vec<u32>)>,
}

/// One picture asked for: its number in the recording (None: for the preview only), what
/// changed of the main screen since the last one sent, the pointer and the latest clicks (in
/// the screen's pixels; each click's age in ms), and the scene (with the one being faded
/// from, and how far the fade has gone: 0..=255).
pub struct Capture {
    pub index: Option<u64>,
    pub screen: Option<Patch>,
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
    /// Pixels drawn, of all the pictures' pixels; blocks the change map missed (found by the
    /// whole-picture checks), and how many checks.
    pub drawn: AtomicU64,
    pub all: AtomicU64,
    pub missed: AtomicU64,
    pub checks: AtomicU64,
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
            drawn: AtomicU64::new(0),
            all: AtomicU64::new(0),
            missed: AtomicU64::new(0),
            checks: AtomicU64::new(0),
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
        for a in [&self.coded, &self.repeated, &self.bytes, &self.busy_us, &self.drawn, &self.all, &self.missed, &self.checks] {
            a.store(0, SeqCst);
        }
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
    /// The main screen as the app last sent it (patches applied).
    screen: Vec<u32>,
    sw: usize,
    sh: usize,
    out: Canvas,
    other: Canvas,
    /// The pointer as a picture (premultiplied, 256 wide), its hot spot, and its size.
    arrow: (Vec<u32>, usize, usize, usize),
    /// The camera's picture made the size of its place (which picture, the place,
    /// mirrored), drawn from until a new one comes.
    cam: Option<(usize, Rect, bool, Vec<u32>)>,
    /// What the last picture was made from: the scene's fingerprint, where the pointer and
    /// clicks were drawn, which camera picture; and whether there was one.
    last_sig: u64,
    last_overlays: Vec<Rect>,
    last_camera: usize,
    first: bool,
    /// This picture's change map, and what changed since the last one coded.
    dmg: TileMap,
    pending: TileMap,
    pending_full: bool,
    frames: u64,
    last_preview: u64,
}

impl Worker {
    pub fn new(eng: Arc<Engine>) -> Worker {
        let (w, h) = (eng.w, eng.h);
        Worker {
            eng,
            screen: Vec::new(),
            sw: 0,
            sh: 0,
            out: Canvas::new(w, h),
            other: Canvas::new(0, 0),
            arrow: crate::cursor::recording_arrow(1),
            cam: None,
            last_sig: 0,
            last_overlays: Vec::new(),
            last_camera: 0,
            first: true,
            dmg: TileMap::new(w, h),
            pending: TileMap::new(w, h),
            pending_full: true,
            frames: 0,
            last_preview: 0,
        }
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
        let (w, h) = (eng.w, eng.h);
        // The screen's changes.
        let mut patched = Vec::new();
        let mut screen_full = false;
        if let Some(p) = &c.screen {
            if p.full || (p.w, p.h) != (self.sw, self.sh) {
                self.screen = alloc::vec![0; p.w * p.h];
                (self.sw, self.sh) = (p.w, p.h);
                screen_full = true;
            }
            for (r, px) in &p.rects {
                let r = clip(*r, self.sw, self.sh);
                for y in 0..r.h as usize {
                    let o = (r.y as usize + y) * self.sw + r.x as usize;
                    self.screen[o..o + r.w as usize].copy_from_slice(&px[y * r.w as usize..(y + 1) * r.w as usize]);
                }
                patched.push(r);
            }
        }
        // What can have changed in the picture.
        let camera = eng.camera.lock().clone();
        let cam_id = camera.as_ref().map_or(0, |a| Arc::as_ptr(a) as *const u8 as usize);
        let sig = scene_sig(&c.layers, w, h);
        let overlays = self.overlays(&c);
        let forced = self.first || sig != self.last_sig || c.fade.is_some() || screen_full || self.out.w != w || self.out.h != h;
        self.dmg.resize(w, h);
        self.dmg.clear();
        if forced {
            self.dmg.fill();
        } else {
            for l in &c.layers {
                match l {
                    Layer::Screen { src, dst } => {
                        for r in &patched {
                            if let Some(m) = follow(*r, clip(*src, self.sw, self.sh), *dst) {
                                self.dmg.mark(m.x as i64 - 2, m.y as i64 - 2, m.w as i64 + 4, m.h as i64 + 4);
                            }
                        }
                    }
                    Layer::Camera { dst, .. } if cam_id != self.last_camera => self.dmg.mark(dst.x as i64 - 2, dst.y as i64 - 2, dst.w as i64 + 4, dst.h as i64 + 4),
                    _ => {}
                }
            }
            for r in overlays.iter().chain(&self.last_overlays) {
                self.dmg.mark(r.x as i64, r.y as i64, r.w as i64, r.h as i64);
            }
        }
        self.frames += 1;
        // Every 60th picture (two seconds) drawn whole, every block looked at.
        let check = !forced && self.frames % 60 == 0;
        let whole = Rect::new(0, 0, w as i32, h as i32);
        let regions: Vec<Rect> = if forced || check { alloc::vec![whole] } else { self.dmg.rects().into_iter().map(|(x, y, rw, rh)| Rect::new(x as i32, y as i32, rw as i32, rh as i32)).collect() };
        let mut out = core::mem::replace(&mut self.out, Canvas::new(0, 0));
        if out.w != w || out.h != h {
            out = Canvas::new(w, h);
        }
        self.compose(&mut out, &c.layers, &c, &regions, camera.as_deref(), cam_id);
        if let Some((from, t)) = &c.fade {
            let mut other = core::mem::replace(&mut self.other, Canvas::new(0, 0));
            if other.w != w || other.h != h {
                other = Canvas::new(w, h);
            }
            self.cam = None;
            self.compose(&mut other, from, &c, &[whole], camera.as_deref(), cam_id);
            self.cam = None;
            for (n, &o) in out.px.iter_mut().zip(&other.px) {
                *n = lerp(o, *n, *t);
            }
            self.other = other;
        }
        let drawn: u64 = regions.iter().map(|r| (r.w.max(0) * r.h.max(0)) as u64).sum();
        eng.drawn.fetch_add(drawn, SeqCst);
        eng.all.fetch_add((w * h) as u64, SeqCst);
        // What the coder must look at: all that changed since the last picture it coded.
        if forced {
            self.pending_full = true;
        } else {
            self.pending.resize(w, h);
            self.pending.merge(&self.dmg);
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
                let hint = (!self.pending_full).then_some(&self.pending);
                let mut coded = None;
                match r.last {
                    Some(l) if index <= l => {}
                    Some(l) => {
                        for _ in l + 1..index {
                            add(r.enc.repeat(), false);
                            eng.repeated.fetch_add(1, SeqCst);
                        }
                        let (nals, key, missed) = r.enc.encode(&out.px, false, hint, check, &run);
                        add(nals, key);
                        coded = Some(missed);
                        r.last = Some(index);
                    }
                    None => {
                        // The first picture shows from the start.
                        let (nals, key, missed) = r.enc.encode(&out.px, true, None, false, &run);
                        add(nals, key);
                        for _ in 0..index {
                            add(r.enc.repeat(), false);
                        }
                        coded = Some(missed);
                        r.last = Some(index);
                    }
                }
                if let Some(missed) = coded {
                    eng.coded.fetch_add(1, SeqCst);
                    if check {
                        eng.checks.fetch_add(1, SeqCst);
                        if missed > 0 && eng.missed.fetch_add(missed as u64, SeqCst) == 0 {
                            kprintln!("studio: the change map missed {} block(s) of a picture (drawn and coded whole now)", missed);
                        }
                    }
                    self.pending.clear();
                    self.pending_full = false;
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
                scale(&out.px, w, h, whole, &mut px, pw, ph, Rect::new(0, 0, pw as i32, ph as i32), false, Rect::new(0, 0, pw as i32, ph as i32));
                *eng.preview.lock() = Some(Image { w: pw, h: ph, px, opaque: true });
                eng.previews.fetch_add(1, SeqCst);
            }
        }
        self.out = out;
        self.last_sig = sig;
        self.last_overlays = overlays;
        self.last_camera = cam_id;
        self.first = false;
        eng.busy_us.fetch_add(crate::cpu::now_us() - t0, SeqCst);
        eng.busy.store(false, SeqCst);
        true
    }

    /// Where the pointer and the clicks are drawn in the picture (each with a margin).
    fn overlays(&self, c: &Capture) -> Vec<Rect> {
        let mut v = Vec::new();
        for l in &c.layers {
            let Layer::Screen { src, dst } = l else { continue };
            let s = clip(*src, self.sw, self.sh);
            if s.w <= 0 || s.h <= 0 {
                continue;
            }
            let zoom = dst.w as f32 / s.w as f32;
            let map = |x: i32, y: i32| (dst.x + ((x - s.x) as i64 * dst.w as i64 / s.w as i64) as i32, dst.y + ((y - s.y) as i64 * dst.h as i64 / s.h as i64) as i32);
            for &(x, y, age) in &c.clicks {
                if s.contains(x, y) {
                    let (cx, cy) = map(x, y);
                    let r = ((10.0 + age as f32 / 14.0) * zoom.max(0.6)) as i32 + ((3.0 * zoom) as i32).max(2) + 3;
                    v.push(Rect::new(cx - r, cy - r, 2 * r + 1, 2 * r + 1));
                }
            }
            if let Some((x, y)) = c.pointer {
                if s.contains(x, y) {
                    let (cx, cy) = map(x, y);
                    // (The biggest arrow drawn, 34 pixels, its hot spot inside it.)
                    v.push(Rect::new(cx - 4, cy - 4, 42, 42));
                }
            }
        }
        v
    }

    /// Draw a scene's layers into `out`, only inside `regions`.
    fn compose(&mut self, out: &mut Canvas, layers: &[Layer], c: &Capture, regions: &[Rect], camera: Option<&Image>, cam_id: usize) {
        let (w, h) = (out.w, out.h);
        for &reg in regions {
            let reg = clip(reg, w, h);
            if reg.w <= 0 || reg.h <= 0 {
                continue;
            }
            out.set_clip(reg);
            out.fill_rect(reg.x, reg.y, reg.w, reg.h, 0xFF00_0000);
            for l in layers {
                match l {
                    Layer::Screen { src, dst } => {
                        if self.sw == 0 {
                            continue;
                        }
                        let s = clip(*src, self.sw, self.sh);
                        if s.w <= 0 || s.h <= 0 {
                            continue;
                        }
                        scale(&self.screen, self.sw, self.sh, s, &mut out.px, w, h, *dst, false, reg);
                        // The pointer and the clicks, where they are in this part of the screen.
                        let map = |x: i32, y: i32| (dst.x + ((x - s.x) as i64 * dst.w as i64 / s.w as i64) as i32, dst.y + ((y - s.y) as i64 * dst.h as i64 / s.h as i64) as i32);
                        let zoom = dst.w as f32 / s.w as f32;
                        let area = meet(*dst, reg);
                        for &(x, y, age) in &c.clicks {
                            if s.contains(x, y) && area.w > 0 {
                                let (cx, cy) = map(x, y);
                                let r = ((10.0 + age as f32 / 14.0) * zoom.max(0.6)) as i32;
                                let a = 230u32.saturating_sub(age * 230 / 450);
                                out.set_clip(area);
                                out.ring(cx, cy, r, ((3.0 * zoom) as i32).max(2), crate::gfx::rgb(255, 200, 40), a);
                                out.set_clip(reg);
                            }
                        }
                        if let Some((x, y)) = c.pointer {
                            if s.contains(x, y) && area.w > 0 {
                                let (cx, cy) = map(x, y);
                                self.draw_arrow(out, cx, cy, area, zoom);
                            }
                        }
                    }
                    Layer::Camera { dst, mirror, round } => {
                        let d = *dst;
                        let Some(img) = camera else {
                            out.fill_rect(d.x, d.y, d.w, d.h, crate::gfx::rgb(40, 44, 52));
                            continue;
                        };
                        if d.w <= 0 || d.h <= 0 || img.w == 0 || img.h == 0 {
                            continue;
                        }
                        // The camera's picture made the size of its place, once a picture:
                        // its middle, cut to the place's shape.
                        let fresh = self.cam.as_ref().is_some_and(|(id, r, m, _)| *id == cam_id && *r == d && *m == *mirror);
                        if !fresh {
                            let (iw, ih) = (img.w as i64, img.h as i64);
                            let s = if iw * d.h as i64 > ih * d.w as i64 {
                                let cw = (ih * d.w as i64 / d.h as i64) as i32;
                                Rect::new((img.w as i32 - cw) / 2, 0, cw, img.h as i32)
                            } else {
                                let ch = (iw * d.h as i64 / d.w as i64) as i32;
                                Rect::new(0, (img.h as i32 - ch) / 2, img.w as i32, ch)
                            };
                            let mut px = alloc::vec![0u32; (d.w * d.h) as usize];
                            scale(&img.px, img.w, img.h, s, &mut px, d.w as usize, d.h as usize, Rect::new(0, 0, d.w, d.h), *mirror, Rect::new(0, 0, d.w, d.h));
                            self.cam = Some((cam_id, d, *mirror, px));
                        }
                        let Some((_, _, _, px)) = &self.cam else { continue };
                        // Into the picture: as it is when it fills the picture, else with
                        // smooth round corners (or as a circle) and a thin light rim.
                        let plain = !*round && d.x <= 0 && d.y <= 0 && d.x + d.w >= w as i32 && d.y + d.h >= h as i32;
                        let rad = if *round { d.w.min(d.h) as f32 / 2.0 } else { (d.w.min(d.h) / 14).max(4) as f32 };
                        let (fw, fh) = (d.w as f32, d.h as f32);
                        let a = meet(d, reg);
                        for oy in a.y..a.y + a.h {
                            let yy = oy - d.y;
                            for ox in a.x..a.x + a.w {
                                let xx = ox - d.x;
                                let mut p = px[(yy * d.w + xx) as usize];
                                let i = oy as usize * w + ox as usize;
                                if plain {
                                    out.px[i] = p;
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
                                let rim = (dist + 2.5).clamp(0.0, 1.0);
                                if rim > 0.0 {
                                    p = lerp(p, 0xFFF0_F2F6, (rim * 200.0) as u32);
                                }
                                out.px[i] = lerp(out.px[i], p, (cov * 256.0) as u32);
                            }
                        }
                    }
                    Layer::Picture { img, dst } => out.draw_image(img, dst.x, dst.y),
                    Layer::Fill { color, dst } => out.fill_rect(dst.x, dst.y, dst.w, dst.h, *color),
                }
            }
        }
        out.reset_clip();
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

/// A fingerprint of a scene as laid out (what each layer is and where): a different one
/// means the whole picture is drawn again.
fn scene_sig(layers: &[Layer], w: usize, h: usize) -> u64 {
    let mut v: Vec<u64> = alloc::vec![w as u64, h as u64];
    let r = |v: &mut Vec<u64>, r: &Rect| v.extend([r.x as u64, r.y as u64, r.w as u64, r.h as u64]);
    for l in layers {
        match l {
            Layer::Screen { src, dst } => {
                v.push(1);
                r(&mut v, src);
                r(&mut v, dst);
            }
            Layer::Camera { dst, mirror, round } => {
                v.push(2 | (*mirror as u64) << 8 | (*round as u64) << 9);
                r(&mut v, dst);
            }
            Layer::Picture { img, dst } => {
                v.push(3);
                v.push(Arc::as_ptr(img) as *const u8 as u64);
                r(&mut v, dst);
            }
            Layer::Fill { color, dst } => {
                v.push(4 | (*color as u64) << 8);
                r(&mut v, dst);
            }
        }
    }
    let px: Vec<u32> = v.iter().flat_map(|&x| [x as u32, (x >> 32) as u32]).collect();
    crate::math::diff::signature(&px, px.len(), 0, 0, px.len(), 1)
}

/// Where rectangle `r` of the screen shows in the picture, through a layer showing `src`
/// of the screen in `dst`.
fn follow(r: Rect, src: Rect, dst: Rect) -> Option<Rect> {
    let m = meet(r, src);
    if m.w <= 0 || m.h <= 0 || src.w <= 0 || src.h <= 0 {
        return None;
    }
    let fx = |x: i32| dst.x as i64 + (x - src.x) as i64 * dst.w as i64 / src.w as i64;
    let fy = |y: i32| dst.y as i64 + (y - src.y) as i64 * dst.h as i64 / src.h as i64;
    let (x0, y0) = (fx(m.x), fy(m.y));
    let (x1, y1) = (fx(m.x + m.w) + 1, fy(m.y + m.h) + 1);
    Some(Rect::new(x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32))
}

/// Where two rectangles overlap (empty: zero width or height).
fn meet(a: Rect, b: Rect) -> Rect {
    let (x0, y0) = (a.x.max(b.x), a.y.max(b.y));
    let (x1, y1) = ((a.x + a.w).min(b.x + b.w), (a.y + a.h).min(b.y + b.h));
    Rect::new(x0, y0, (x1 - x0).max(0), (y1 - y0).max(0))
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
/// copied as it is when the sizes match), mirrored left to right if asked; only inside
/// `only` (of the second picture).
#[allow(clippy::too_many_arguments)]
pub fn scale(src: &[u32], sw: usize, sh: usize, s: Rect, dst: &mut [u32], dw: usize, dh: usize, d: Rect, mirror: bool, only: Rect) {
    let dc = clip(meet(d, only), dw, dh);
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
