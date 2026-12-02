//! Camera: the picture from a USB webcam or a laptop's built-in camera (`uvc.rs`), shown
//! like a mirror (or not), and photos taken into Photos, in a "Camera" folder, at once or
//! after a 3-second countdown.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::gfx::{rgb, Canvas, Rect, Size};
use crate::image::Image;
use crate::interrupts::HZ;
use crate::uvc::CAMERA;

const BG: u32 = rgb(24, 26, 32);
const LIGHT: u32 = rgb(236, 238, 244);
const DIM: u32 = rgb(160, 166, 178);

#[derive(Clone, Copy, PartialEq)]
enum Btn {
    Take,
    Mirror,
    Timer,
}

pub enum CameraAction {
    None,
    Redraw,
    /// Keep a photo: its file name and JPEG bytes.
    Save(String, Vec<u8>),
}

pub struct Camera {
    /// The newest picture, decoded, and which one it was.
    pic: Option<Image>,
    seq: u64,
    mirror: bool,
    timer: bool,
    /// A countdown to a photo: when it's taken.
    countdown: Option<u64>,
    /// A white flash after a photo, until then.
    flash: u64,
    message: Option<(String, u64)>,
}

impl Camera {
    pub fn new() -> Camera {
        Camera { pic: None, seq: 0, mirror: true, timer: false, countdown: None, flash: 0, message: None }
    }

    pub fn opened(&mut self) {
        let mut c = CAMERA.lock();
        c.want = true;
        c.problem = None;
    }

    pub fn closed(&mut self) {
        CAMERA.lock().want = false;
        self.pic = None;
        self.countdown = None;
    }

    /// Called every tick while the app is open: the newest picture. True to redraw.
    pub fn tick(&mut self, now: u64) -> Option<CameraAction> {
        let mut redraw = false;
        crate::uvc::test_frame(now);
        let frame = {
            let c = CAMERA.lock();
            if c.seq != self.seq { c.frame.clone().map(|f| (c.seq, f)) } else { None }
        };
        if let Some((seq, (kind, w, h, data))) = frame {
            self.seq = seq;
            if let Some(img) = crate::uvc::decode(kind, w, h, &data) {
                self.pic = Some(img);
                redraw = true;
            }
        }
        if let Some(at) = self.countdown {
            if now >= at {
                self.countdown = None;
                return Some(self.take(now));
            }
            redraw = true;
        }
        if self.flash > 0 && now >= self.flash {
            self.flash = 0;
            redraw = true;
        }
        if self.message.as_ref().is_some_and(|m| now >= m.1) {
            self.message = None;
            redraw = true;
        }
        redraw.then_some(CameraAction::Redraw)
    }

    fn take(&mut self, now: u64) -> CameraAction {
        let Some(img) = &self.pic else {
            self.message = Some((String::from("No picture from the camera yet"), now + 4 * HZ));
            return CameraAction::Redraw;
        };
        let mut photo = if self.mirror { mirrored(img) } else { img.clone() };
        let Ok(jpeg) = crate::edit::encode_jpeg(&mut photo, 92) else {
            self.message = Some((String::from("The photo couldn't be made"), now + 4 * HZ));
            return CameraAction::Redraw;
        };
        self.flash = now + HZ / 4;
        let (y, m, d) = crate::rtc::date();
        let (hh, mm, ss) = crate::rtc::time();
        CameraAction::Save(format!("Photo {:04}-{:02}-{:02} {:02}.{:02}.{:02}.jpg", y, m, d, hh, mm, ss), jpeg)
    }

    /// The photo was kept (or couldn't be).
    pub fn saved(&mut self, r: Result<String, String>, now: u64) {
        self.message = Some((
            match r {
                Ok(_) => String::from("Saved in Photos, in the Camera folder"),
                Err(e) => format!("The photo couldn't be saved: {}", e),
            },
            now + 5 * HZ,
        ));
    }

    fn buttons(r: Rect) -> [(Btn, Rect); 3] {
        let y = r.y + r.h - 84;
        let cx = r.x + r.w / 2;
        [(Btn::Take, Rect::new(cx - 34, y, 68, 68)), (Btn::Mirror, Rect::new(cx - 230, y + 14, 150, 40)), (Btn::Timer, Rect::new(cx + 80, y + 14, 150, 40))]
    }

    pub fn draw(&self, c: &mut Canvas, r: Rect) {
        c.fill_rect(r.x, r.y, r.w, r.h, BG);
        let area = Rect::new(r.x + 16, r.y + 16, r.w - 32, r.h - 120);
        let (cams, problem, want) = {
            let s = CAMERA.lock();
            (s.cameras.len(), s.problem.clone(), s.want)
        };
        match &self.pic {
            Some(img) => {
                let fit = scale_to_fit(img, area.w as usize, area.h as usize);
                let shown = if self.mirror { mirrored(&fit) } else { fit };
                let (x, y) = (area.x + (area.w - shown.w as i32) / 2, area.y + (area.h - shown.h as i32) / 2);
                c.draw_image(&shown, x, y);
            }
            None => {
                let (title, help) = if let Some(p) = problem {
                    (String::from("The camera didn't start"), p)
                } else if cams == 0 {
                    (String::from("No camera found"), String::from("Plug in a USB webcam (a laptop's own camera is a USB one inside it)"))
                } else if want {
                    (String::from("Starting the camera..."), String::new())
                } else {
                    (String::from("The camera is off"), String::new())
                };
                c.text_centered(area.x + area.w / 2, area.y + area.h / 2 - 30, &title, Size::Medium, true, LIGHT);
                c.text_centered(area.x + area.w / 2, area.y + area.h / 2 + 6, &help, Size::Small, false, DIM);
            }
        }
        if let Some(at) = self.countdown {
            let left = (at.saturating_sub(Self::now()) + HZ - 1) / HZ;
            let n = format!("{}", left.max(1));
            c.circle(area.x + area.w / 2, area.y + area.h / 2, 60, rgb(0, 0, 0));
            c.text_face((area.x + area.w / 2 - crate::font::width(&n, crate::font::Face::SansBold, 80) / 2) * 64, area.y + area.h / 2 + 28, &n, crate::font::Face::SansBold, 80, LIGHT);
        }
        if self.flash > 0 {
            c.fill_rect_alpha(area.x, area.y, area.w, area.h, 0xFF_FFFF, 200);
        }
        for (b, rr) in Self::buttons(r) {
            match b {
                Btn::Take => {
                    c.circle(rr.x + 34, rr.y + 34, 34, LIGHT);
                    c.circle(rr.x + 34, rr.y + 34, 29, BG);
                    c.circle(rr.x + 34, rr.y + 34, 25, LIGHT);
                }
                Btn::Mirror | Btn::Timer => {
                    let on = if b == Btn::Mirror { self.mirror } else { self.timer };
                    c.round_rect(rr.x, rr.y, rr.w, rr.h, 20, if on { rgb(52, 120, 220) } else { rgb(58, 62, 72) });
                    let label = if b == Btn::Mirror { "Like a mirror" } else { "3 s timer" };
                    c.text_centered(rr.x + rr.w / 2, rr.y + 10, label, Size::Small, true, LIGHT);
                }
            }
        }
        if let Some((m, _)) = &self.message {
            c.text_centered(r.x + r.w / 2, r.y + r.h - 108, m, Size::Small, false, LIGHT);
        }
    }

    fn now() -> u64 {
        crate::interrupts::TICKS.load(core::sync::atomic::Ordering::Relaxed)
    }

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect, now: u64) -> CameraAction {
        let Some((b, _)) = Self::buttons(r).into_iter().find(|(_, rr)| rr.contains(x, y)) else { return CameraAction::None };
        self.press(b, now)
    }

    fn press(&mut self, b: Btn, now: u64) -> CameraAction {
        match b {
            Btn::Take if self.timer => {
                self.countdown = Some(now + 3 * HZ);
                CameraAction::Redraw
            }
            Btn::Take => self.take(now),
            Btn::Mirror => {
                self.mirror = !self.mirror;
                CameraAction::Redraw
            }
            Btn::Timer => {
                self.timer = !self.timer;
                CameraAction::Redraw
            }
        }
    }

    /// Space or Enter takes a photo.
    pub fn on_key(&mut self, sc: u8, now: u64) -> Option<CameraAction> {
        matches!(sc, 0x39 | 0x1C).then(|| self.press(Btn::Take, now))
    }
}

/// The picture as big as fits (bigger or smaller), its shape kept.
fn scale_to_fit(img: &Image, w: usize, h: usize) -> Image {
    if img.w == 0 || img.h == 0 {
        return img.clone();
    }
    let s = (w * 1000 / img.w).min(h * 1000 / img.h).max(1);
    if s <= 1000 {
        return img.shrink_to_fit(w, h);
    }
    let (dw, dh) = (img.w * s / 1000, img.h * s / 1000);
    let mut px = Vec::with_capacity(dw * dh);
    for y in 0..dh {
        let row = &img.px[(y * img.h / dh) * img.w..][..img.w];
        px.extend((0..dw).map(|x| row[x * img.w / dw]));
    }
    Image { w: dw, h: dh, px, opaque: img.opaque }
}

fn mirrored(img: &Image) -> Image {
    let mut px = Vec::with_capacity(img.px.len());
    for row in img.px.chunks(img.w) {
        px.extend(row.iter().rev());
    }
    Image { w: img.w, h: img.h, px, opaque: img.opaque }
}
