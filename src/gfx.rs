//! Off-screen drawing surface (0x00RRGGBB pixels) with shapes and text.
//! Everything is drawn here first, then copied to the real framebuffer in one go.

use alloc::vec;
use alloc::vec::Vec;
use crate::font::Face;

pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) << 16 | (g as u32) << 8 | b as u32
}

/// Linear mix: t = 0 gives `a`, t = 255 gives `b` (each channel rounded down, as always;
/// `math::px` works the three out side by side).
#[inline]
pub fn mix(a: u32, b: u32, t: u32) -> u32 {
    crate::math::px::mix(a, b, t)
}

#[derive(Clone, Copy)]
pub enum Size {
    Small,  // 16 px box
    Medium, // 20 px box
    Large,  // 32 px box
}

impl Size {
    /// The font's pixel size (em).
    pub fn px(self) -> u16 {
        match self {
            Size::Small => 15,
            Size::Medium => 18,
            Size::Large => 29,
        }
    }
    /// Baseline below the top of the text box, so text sits centred where it always has.
    pub fn baseline(self) -> i32 {
        let h = match self {
            Size::Small => 16,
            Size::Medium => 20,
            Size::Large => 32,
        };
        // Centre the capitals (0.714 em tall) in the box.
        h / 2 + (self.px() as i32 * 357 + 500) / 1000
    }
}

/// All the desktop's text in bold (Settings > Appearance > Bold text).
static BOLD_ALL: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn set_bold_all(on: bool) {
    BOLD_ALL.store(on, core::sync::atomic::Ordering::Relaxed);
}

/// Whether all text is bold (for apps that run separately, which draw their own).
pub fn bold_all() -> bool {
    BOLD_ALL.load(core::sync::atomic::Ordering::Relaxed)
}

fn ui_face(bold: bool) -> Face {
    if bold || BOLD_ALL.load(core::sync::atomic::Ordering::Relaxed) {
        Face::SansBold
    } else {
        Face::Sans
    }
}

pub fn text_width(s: &str, size: Size, bold: bool) -> i32 {
    crate::font::width(s, ui_face(bold), size.px())
}

/// Keep the end of a long path: "...DCIM / 100CANON".
pub fn ellipsize_left(s: &str, max_px: i32, size: Size, bold: bool) -> alloc::string::String {
    if text_width(s, size, bold) <= max_px {
        return alloc::string::String::from(s);
    }
    let chars: Vec<char> = s.chars().collect();
    let mut start = 0;
    while start < chars.len() {
        let tail: alloc::string::String = chars[start..].iter().collect();
        if text_width(&tail, size, bold) + text_width("...", size, bold) <= max_px {
            return alloc::string::String::from("...") + &tail;
        }
        start += 1;
    }
    alloc::string::String::from("...")
}

/// Cut a name down to `max_px` wide, ending in "..." if shortened.
pub fn ellipsize(s: &str, max_px: i32, size: Size, bold: bool) -> alloc::string::String {
    if text_width(s, size, bold) <= max_px {
        return alloc::string::String::from(s);
    }
    let mut out = alloc::string::String::new();
    for ch in s.chars() {
        out.push(ch);
        if text_width(&out, size, bold) + text_width("...", size, bold) > max_px {
            out.pop();
            break;
        }
    }
    out + "..."
}

/// A mark in a canvas pixel's top byte: this pixel is part of a picture (a photo, a video's
/// frame, the desktop's background, an icon, a game's scene) and keeps its own colours when
/// the screen's colours are changed (`Canvas::filter`: Dark, Stronger). Pictures set it
/// (`draw_image`, the desktop's background); plain fills clear it; words drawn over a picture
/// keep it, so they stay as they were chosen to show on that picture; see-through shapes keep
/// it where they're faint and clear it where they're mostly themselves.
pub const KEEP: u32 = 0x0100_0000;

// ---- the highlight colour ------------------------------------------------------------------

/// Theos's blue, and the pressed and pale shades of it the desktop has always used.
pub const BLUE: u32 = rgb(46, 134, 222);
const BLUE_DEEP: u32 = rgb(30, 100, 210);
const BLUE_PALE: u32 = rgb(222, 232, 250);

/// The highlight colour for buttons, switches and what's chosen (Settings > Appearance), a
/// deeper shade for what's pressed or open, and a pale one for what's chosen in a list.
static ACCENT: [core::sync::atomic::AtomicU32; 3] = [core::sync::atomic::AtomicU32::new(BLUE), core::sync::atomic::AtomicU32::new(BLUE_DEEP), core::sync::atomic::AtomicU32::new(BLUE_PALE)];

pub fn accent() -> u32 {
    ACCENT[0].load(core::sync::atomic::Ordering::Relaxed)
}

pub fn accent_deep() -> u32 {
    ACCENT[1].load(core::sync::atomic::Ordering::Relaxed)
}

pub fn accent_pale() -> u32 {
    ACCENT[2].load(core::sync::atomic::Ordering::Relaxed)
}

/// Use this highlight colour (None: Theos's blue). True if it changed.
pub fn set_accent(c: Option<u32>) -> bool {
    use crate::math::colour::{fit, oklch, pack, unpack};
    use core::sync::atomic::Ordering::Relaxed;
    let three = match c {
        None => [BLUE, BLUE_DEEP, BLUE_PALE],
        Some(c) => {
            let [l, ch, h] = oklch(unpack(c));
            [c, pack(fit((l - 0.09).max(0.25), ch, h)), pack(fit(0.94, (ch * 0.25).min(0.035), h))]
        }
    };
    let changed = ACCENT[0].load(Relaxed) != three[0];
    for (a, v) in ACCENT.iter().zip(three) {
        a.store(v, Relaxed);
    }
    changed
}

/// A highlight colour picked out of a picture (the background): its most colourful main
/// colour (by OKLab chroma, weighed by how much of the picture it is), made as vivid and
/// as light as a highlight should be, and dark enough for white text on it to read as well
/// as on Theos's blue. None for a picture without a colour to speak of (grey, black, white).
pub fn accent_from(px: &[u32]) -> Option<u32> {
    use crate::math::colour::{contrast, fit, palette, pack, unpack};
    let pal = palette(px, 6);
    let (score, lab) = pal.iter().filter(|c| c.1 >= 0.03).map(|(lab, share)| (libm::sqrtf(lab[1] * lab[1] + lab[2] * lab[2]) * libm::sqrtf(*share), *lab)).max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(core::cmp::Ordering::Equal))?;
    let chroma = libm::sqrtf(lab[1] * lab[1] + lab[2] * lab[2]);
    if chroma < 0.035 || score <= 0.0 {
        return None;
    }
    let hue = libm::atan2f(lab[2], lab[1]);
    let white = [1.0f32; 3];
    let need = contrast(unpack(BLUE), white);
    let mut l = 0.62f32;
    let mut c = fit(l, chroma.clamp(0.10, 0.17), hue);
    while contrast(c, white) < need && l > 0.3 {
        l -= 0.02;
        c = fit(l, chroma.clamp(0.10, 0.17), hue);
    }
    Some(pack(c))
}

/// A see-through shape's colour laid over `dst`: mixed, and still part of the picture
/// underneath only where it's faint.
#[inline]
fn lay(dst: u32, c: u32, alpha: u32) -> u32 {
    mix(dst, c, alpha) | if alpha < 128 { dst & KEEP } else { 0 }
}

/// How the whole picture's colours are shown (Settings > Appearance > Colours).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Filter {
    Normal,
    /// Dark things darker, light ones lighter (colours kept).
    Stronger,
    /// Light and dark swapped (colours kept): light text on dark.
    Dark,
}

/// The lightness map for a filter: new lightness for each old one.
fn filter_lut(f: Filter) -> [u8; 256] {
    let mut t = [0u8; 256];
    for (y, v) in t.iter_mut().enumerate() {
        *v = filter_light(f, y);
    }
    t
}

/// What a lightness (0 to 255) becomes under a filter.
fn filter_light(f: Filter, y: usize) -> u8 {
    match f {
        Filter::Normal => y as u8,
        Filter::Stronger => {
            // A gamma of 1.6 below 248 (grey text towards black, light greys kept apart
            // from white so buttons still show), white above.
            if y >= 248 {
                255
            } else {
                (libm::powf(y as f32 / 248.0, 1.6) * 255.0) as u8
            }
        }
        Filter::Dark => {
            // Swapped, with white becoming a dark grey (easier on the eyes than black)
            // and black text a soft white.
            (24.0 + (255 - y) as f32 * (236.0 - 24.0) / 255.0) as u8
        }
    }
}

/// One colour under a filter (`new`: what its lightness `l` becomes).
#[inline]
fn filter_rgb(f: Filter, p: u32, new: u8) -> u32 {
    let (r, g, b) = ((p >> 16) & 255, (p >> 8) & 255, p & 255);
    let l = (r * 77 + g * 150 + b * 29) >> 8;
    let (r, g, b) = if f == Filter::Dark {
        // Shift all three by the change in lightness (the colour's tint stays).
        let d = new as i32 - l as i32;
        ((r as i32 + d).clamp(0, 255), (g as i32 + d).clamp(0, 255), (b as i32 + d).clamp(0, 255))
    } else if l > 0 {
        // Scale (the colour's hue and saturation stay).
        let k = new as i32;
        ((r as i32 * k / l as i32).min(255), (g as i32 * k / l as i32).min(255), (b as i32 * k / l as i32).min(255))
    } else {
        (r as i32, g as i32, b as i32)
    };
    (r as u32) << 16 | (g as u32) << 8 | b as u32
}

/// The filter the screen is shown through (Settings: Normal, Stronger, Dark), for the few
/// pixels that have to be drawn already filtered (`Canvas::edge`).
static SHOWN: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

pub fn set_filter(f: Filter) {
    SHOWN.store(f as u8, core::sync::atomic::Ordering::Relaxed);
}

/// A colour as the screen's filter will show it.
fn shown(c: u32) -> u32 {
    let f = match SHOWN.load(core::sync::atomic::Ordering::Relaxed) {
        1 => Filter::Stronger,
        2 => Filter::Dark,
        _ => return c,
    };
    let l = (((c >> 16) & 255) * 77 + ((c >> 8) & 255) * 150 + (c & 255) * 29) >> 8;
    filter_rgb(f, c, filter_light(f, l as usize))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }
}

#[derive(Clone)]
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
    /// Drawing is restricted to this rectangle (x0, y0, x1, y1).
    clip_box: (i32, i32, i32, i32),
    /// Costly steps remembered (frosted glass, soft shadows): what each left, for the same
    /// step over the same pixels again (`remembered`).
    memo: Vec<Memo>,
    memo_clock: u64,
    /// Layout pixels to these pixels, in halves (2: one to one; 3 and 4: Settings > Size's
    /// Large and Extra large on a canvas at the screen's own pixels). Everything is drawn in
    /// layout pixels and mapped here: edges land on whole pixels where things meet, rounded
    /// shapes, shadows and words are drawn at the size they show; pictures laid out in
    /// layout pixels are enlarged into their place.
    pub scale: u32,
}

#[derive(Clone)]
/// A drawing step remembered: `key` names the step (what and where), `sig` is a hash of the
/// pixels it read (the areas `src`), and `px` what it left in the areas `out` (x0, y0, x1, y1).
struct Memo {
    key: u64,
    src: Vec<(i32, i32, i32, i32)>,
    sig: u64,
    out: Vec<(i32, i32, i32, i32)>,
    px: Vec<u32>,
    used: u64,
}

/// At most this many steps and this many pixels remembered (the least lately used go).
const MEMO_STEPS: usize = 24;
const MEMO_PIXELS: usize = 6 << 20;

/// A hash of numbers naming a drawing step.
fn step_key(parts: &[i64]) -> u64 {
    let mut h = 0x9E37_79B9_7F4A_7C15u64;
    for &p in parts {
        h = (h ^ p as u64).wrapping_mul(0x0000_0100_0000_01B3).rotate_left(29);
    }
    h
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Self {
        Self { w, h, px: vec![0; w * h], clip_box: (0, 0, w as i32, h as i32), memo: Vec::new(), memo_clock: 0, scale: 2 }
    }

    /// A canvas of `w` by `h` pixels that layouts are drawn on at `scale` halves (see `scale`).
    pub fn with_scale(w: usize, h: usize, scale: u32) -> Self {
        Self { scale: scale.clamp(2, 8), ..Self::new(w, h) }
    }

    /// Whether layout pixels aren't these pixels.
    #[inline]
    fn scaled(&self) -> bool {
        self.scale != 2
    }

    /// A place in layout pixels as a place in these pixels.
    #[inline]
    fn dv(&self, v: i32) -> i32 {
        (v * self.scale as i32 + 1).div_euclid(2)
    }

    /// A length (a radius, a blur, a line's width) in these pixels, at least one if it was.
    #[inline]
    fn dl(&self, v: i32) -> i32 {
        if v <= 0 { v } else { ((v * self.scale as i32 + 1) / 2).max(1) }
    }

    #[inline]
    fn df(&self, v: f32) -> f32 {
        v * self.scale as f32 * 0.5
    }

    /// A rectangle in layout pixels as these pixels: its edges mapped (so things laid out to
    /// meet still meet), but a thin one (three layout pixels or fewer: a line, a border) the
    /// same thickness wherever it lies.
    pub fn device_rect(&self, r: Rect) -> Rect {
        if !self.scaled() {
            return r;
        }
        let side = |a: i32, len: i32| -> (i32, i32) {
            let a0 = self.dv(a);
            if len > 0 && len <= 3 { (a0, self.dl(len)) } else { (a0, self.dv(a + len) - a0) }
        };
        let ((x, w), (y, h)) = (side(r.x, r.w), side(r.y, r.h));
        Rect::new(x, y, w, h)
    }

    /// A point in layout pixels as these pixels.
    pub fn device_point(&self, x: i32, y: i32) -> (i32, i32) {
        if self.scaled() { (self.dv(x), self.dv(y)) } else { (x, y) }
    }


    /// Draw `f` in these pixels (the steps below, given places already mapped).
    #[inline]
    fn flat<R>(&mut self, f: impl FnOnce(&mut Canvas) -> R) -> R {
        let s = self.scale;
        self.scale = 2;
        let r = f(self);
        self.scale = s;
        r
    }

    /// Words' pen (1/64 pixel), baseline and size in layout pixels as these pixels' (the size
    /// rounded down: words never run wider than laid out).
    fn text_place(&self, x64: i32, base: i32, px: u16) -> (i32, i32, u16) {
        let f = self.df(1.0);
        ((x64 as f32 * f) as i32, (base as f32 * f + 0.5) as i32, ((px as f32 * f) as u16).max(1))
    }

    /// A picture `w` by `h` (a row after another), laid out at (x, y) in layout pixels,
    /// enlarged into its place (each of these pixels from the nearest of the picture's, as the
    /// screen enlarged the whole desktop before). `put` gives each pixel's new value.
    fn enlarge(&mut self, w: usize, h: usize, x: i32, y: i32, mut put: impl FnMut(&mut u32, usize)) {
        let d = Rect::new(self.dv(x), self.dv(y), self.dv(x + w as i32) - self.dv(x), self.dv(y + h as i32) - self.dv(y));
        let Some((x0, y0, x1, y1)) = self.clip(d.x, d.y, d.w, d.h) else { return };
        let cols: Vec<usize> = (x0..x1).map(|dx| (((dx as i32 - d.x) as usize * w) / d.w.max(1) as usize).min(w - 1)).collect();
        for row in y0..y1 {
            let sy = (((row as i32 - d.y) as usize * h) / d.h.max(1) as usize).min(h - 1);
            let line = &mut self.px[row * self.w + x0..row * self.w + x1];
            for (p, &sx) in line.iter_mut().zip(&cols) {
                put(p, sy * w + sx);
            }
        }
    }

    /// A rectangle (x, y, w, h) cut to the canvas and the clip, as (x0, y0, x1, y1).
    fn cut(&self, r: (i32, i32, i32, i32), clip: bool) -> (i32, i32, i32, i32) {
        let (cx0, cy0, cx1, cy1) = if clip { self.clip_box } else { (0, 0, self.w as i32, self.h as i32) };
        (r.0.max(cx0), r.1.max(cy0), (r.0 + r.2).min(cx1), (r.1 + r.3).min(cy1))
    }

    /// A hash of the pixels in areas (x0, y0, x1, y1): four chains, each two pixels at a time
    /// through a multiply and a turn (independent, so the processor runs them side by side:
    /// about a third of a nanosecond a pixel, far less than the steps it saves).
    fn area_hash(&self, areas: &[(i32, i32, i32, i32)]) -> u64 {
        // (`math::diff`'s fingerprint, the one the Recording Studio and the screen share.)
        let mut h = crate::math::diff::Hasher::new();
        for &a in areas {
            if a.0 < a.2 && a.1 < a.3 {
                h.area(&self.px, self.w, a.0 as usize, a.1 as usize, a.2 as usize, a.3 as usize);
            }
        }
        h.finish()
    }

    /// Run a costly drawing step that reads the pixels in the areas `src` and changes only
    /// those in the areas `out` (each x, y, w, h); or, if the same step (`key`) ran before over
    /// the very same pixels, put back what it left instead. The frosted glass behind a menu,
    /// the dock and the title bars, and the soft shadows, are drawn again only when what's
    /// behind them changes.
    pub fn remembered(&mut self, key: u64, src: &[(i32, i32, i32, i32)], out: &[(i32, i32, i32, i32)], draw: impl FnOnce(&mut Canvas)) {
        let src: Vec<(i32, i32, i32, i32)> = src.iter().map(|&r| self.cut(r, false)).filter(|a| a.0 < a.2 && a.1 < a.3).collect();
        let out: Vec<(i32, i32, i32, i32)> = out.iter().map(|&r| self.cut(r, true)).filter(|a| a.0 < a.2 && a.1 < a.3).collect();
        if out.is_empty() {
            return;
        }
        let key = key ^ step_key(&[self.clip_box.0 as i64, self.clip_box.1 as i64, self.clip_box.2 as i64, self.clip_box.3 as i64]);
        let sig = self.area_hash(&src);
        self.memo_clock += 1;
        let clock = self.memo_clock;
        if let Some(i) = self.memo.iter().position(|m| m.key == key && m.sig == sig && m.src == src && m.out == out) {
            let m = &mut self.memo[i];
            m.used = clock;
            let mut at = 0;
            for a in &out {
                let w = (a.2 - a.0) as usize;
                for y in a.1..a.3 {
                    let o = y as usize * self.w + a.0 as usize;
                    self.px[o..o + w].copy_from_slice(&m.px[at..at + w]);
                    at += w;
                }
            }
            return;
        }
        draw(self);
        let mut px = Vec::with_capacity(out.iter().map(|a| ((a.2 - a.0) * (a.3 - a.1)) as usize).sum());
        for a in &out {
            for y in a.1..a.3 {
                let o = y as usize * self.w + a.0 as usize;
                px.extend_from_slice(&self.px[o..o + (a.2 - a.0) as usize]);
            }
        }
        // The same step somewhere else, or over other pixels, is replaced; then the least
        // lately used go until there's room.
        self.memo.retain(|m| m.key != key);
        self.memo.push(Memo { key, src, sig, out, px, used: clock });
        while self.memo.len() > MEMO_STEPS || self.memo.iter().map(|m| m.px.len()).sum::<usize>() > MEMO_PIXELS {
            let Some(i) = (0..self.memo.len()).min_by_key(|&i| self.memo[i].used) else { break };
            self.memo.swap_remove(i);
        }
    }

    /// Restrict all drawing to `r` (intersected with the canvas).
    /// Change the colours of `area` (all of it if None) for a filter: each pixel's lightness
    /// mapped, its colour kept.
    pub fn filter(&mut self, f: Filter, area: Option<Rect>) {
        if f == Filter::Normal {
            return;
        }
        let lut = filter_lut(f);
        let area = area.map(|r| self.device_rect(r));
        let (x0, y0, x1, y1) = match area {
            Some(r) => (r.x.max(0) as usize, r.y.max(0) as usize, ((r.x + r.w).max(0) as usize).min(self.w), ((r.y + r.h).max(0) as usize).min(self.h)),
            None => (0, 0, self.w, self.h),
        };
        for y in y0..y1 {
            for p in &mut self.px[y * self.w + x0..y * self.w + x1.max(x0)] {
                // Pictures keep their own colours.
                if *p & KEEP != 0 {
                    continue;
                }
                let (r, g, b) = ((*p >> 16) & 255, (*p >> 8) & 255, *p & 255);
                let l = (r * 77 + g * 150 + b * 29) >> 8;
                *p = (*p & 0xFF00_0000) | filter_rgb(f, *p, lut[l as usize]);
            }
        }
    }

    pub fn set_clip(&mut self, r: Rect) {
        let r = self.device_rect(r);
        self.clip_box = (r.x.max(0), r.y.max(0), (r.x + r.w).min(self.w as i32), (r.y + r.h).min(self.h as i32));
    }

    pub fn reset_clip(&mut self) {
        self.clip_box = (0, 0, self.w as i32, self.h as i32);
    }

    /// The rectangle drawing is kept to now (to put it back after drawing inside a part).
    #[allow(dead_code)] // (the separate apps use it)
    pub fn clip_rect(&self) -> Rect {
        let (x0, y0, x1, y1) = self.clip_box;
        if self.scaled() {
            // (In layout pixels: the ones whose places land inside it.)
            let s = self.scale as i32;
            let (lx0, ly0, lx1, ly1) = ((x0 * 2 + s - 1) / s, (y0 * 2 + s - 1) / s, x1 * 2 / s, y1 * 2 / s);
            return Rect::new(lx0, ly0, lx1 - lx0, ly1 - ly0);
        }
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    /// The rectangle drawing is kept to, in these pixels (for code that writes pixels itself).
    pub fn device_clip(&self) -> Rect {
        let (x0, y0, x1, y1) = self.clip_box;
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    #[inline]
    fn idx(&self, x: i32, y: i32) -> Option<usize> {
        let (x0, y0, x1, y1) = self.clip_box;
        if x >= x0 && y >= y0 && x < x1 && y < y1 {
            Some(y as usize * self.w + x as usize)
        } else {
            None
        }
    }

    /// An image laid out as `img` (its size in layout pixels), shown from `hi`, the same
    /// picture made at this canvas's own pixels, when it's there and the canvas is scaled.
    pub fn draw_image_sharp(&mut self, img: &crate::image::Image, hi: Option<&crate::image::Image>, x: i32, y: i32) {
        match hi {
            Some(hi) if self.scaled() => {
                let (dx, dy) = (self.dv(x), self.dv(y));
                self.flat(|me| me.draw_image(hi, dx, dy));
            }
            _ => self.draw_image(img, x, y),
        }
    }

    /// Draw an image (0xAARRGGBB) with its top-left at (x, y), alpha-blending if it has transparency.
    pub fn draw_image(&mut self, img: &crate::image::Image, x: i32, y: i32) {
        if self.scaled() {
            if img.w == 0 || img.h == 0 || img.px.len() < img.w * img.h {
                return;
            }
            let opaque = img.opaque;
            return self.enlarge(img.w, img.h, x, y, |d, i| {
                let s = img.px[i];
                let a = if opaque { 255 } else { s >> 24 };
                if a == 255 {
                    *d = (s & 0xFF_FFFF) | KEEP;
                } else if a > 0 {
                    *d = mix(*d, s & 0xFF_FFFF, a) | if a >= 128 { KEEP } else { *d & KEEP };
                }
            });
        }
        let Some((x0, y0, x1, y1)) = self.clip(x, y, img.w as i32, img.h as i32) else { return };
        for row in y0..y1 {
            let sy = (row as i32 - y) as usize;
            let sx = (x0 as i32 - x) as usize;
            let src = &img.px[sy * img.w + sx..sy * img.w + sx + (x1 - x0)];
            let dst = &mut self.px[row * self.w + x0..row * self.w + x1];
            if img.opaque {
                for (d, s) in dst.iter_mut().zip(src) {
                    *d = (s & 0xFF_FFFF) | KEEP;
                }
            } else {
                for (d, &s) in dst.iter_mut().zip(src) {
                    let a = s >> 24;
                    if a == 255 {
                        *d = (s & 0xFF_FFFF) | KEEP;
                    } else if a > 0 {
                        // (An edge: the picture's where it's mostly the picture.)
                        *d = mix(*d, s & 0xFF_FFFF, a) | if a >= 128 { KEEP } else { *d & KEEP };
                    }
                }
            }
        }
    }

    #[inline]
    /// A pixel on the smooth edge of a solid shape. Over a picture it's part picture, which
    /// the filter must leave alone, and part shape, which the filter will change: so the
    /// shape's colour goes in as the filter will show it and the pixel stays the picture's.
    /// (Filtered as a whole, the half-white edge of a white panel turned dark came out as a
    /// rim of grey dots.)
    fn edge(&mut self, x: i32, y: i32, c: u32, alpha: u32) {
        if let Some(i) = self.idx(x, y) {
            let d = self.px[i];
            self.px[i] = if alpha >= 255 {
                c
            } else if d & KEEP != 0 {
                mix(d, shown(c), alpha) | KEEP
            } else {
                lay(d, c, alpha)
            };
        }
    }

    pub fn blend(&mut self, x: i32, y: i32, c: u32, alpha: u32) {
        if self.scaled() {
            let d = self.device_rect(Rect::new(x, y, 1, 1));
            return self.flat(|me| {
                for yy in d.y..d.y + d.h {
                    for xx in d.x..d.x + d.w {
                        me.blend(xx, yy, c, alpha);
                    }
                }
            });
        }
        if let Some(i) = self.idx(x, y) {
            self.px[i] = if alpha >= 255 { c } else { lay(self.px[i], c, alpha) };
        }
    }

    /// Clip a rectangle to the canvas. Returns (x0, y0, x1, y1) or None if empty.
    fn clip(&self, x: i32, y: i32, w: i32, h: i32) -> Option<(usize, usize, usize, usize)> {
        let (cx0, cy0, cx1, cy1) = self.clip_box;
        let x0 = x.max(cx0);
        let y0 = y.max(cy0);
        let x1 = (x + w).min(cx1);
        let y1 = (y + h).min(cy1);
        if x0 >= x1 || y0 >= y1 {
            None
        } else {
            Some((x0 as usize, y0 as usize, x1 as usize, y1 as usize))
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        let (x, y, w, h) = if self.scaled() {
            let d = self.device_rect(Rect::new(x, y, w, h));
            (d.x, d.y, d.w, d.h)
        } else {
            (x, y, w, h)
        };
        if let Some((x0, y0, x1, y1)) = self.clip(x, y, w, h) {
            for row in y0..y1 {
                self.px[row * self.w + x0..row * self.w + x1].fill(c);
            }
        }
    }

    pub fn fill_rect_alpha(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32, alpha: u32) {
        let (x, y, w, h) = if self.scaled() {
            let d = self.device_rect(Rect::new(x, y, w, h));
            (d.x, d.y, d.w, d.h)
        } else {
            (x, y, w, h)
        };
        if let Some((x0, y0, x1, y1)) = self.clip(x, y, w, h) {
            let keep = crate::math::px::Keep::BelowHalf(KEEP);
            for row in y0..y1 {
                crate::math::px::mix_row_even(&mut self.px[row * self.w + x0..row * self.w + x1], c, alpha, keep);
            }
        }
    }

    pub fn gradient_v(&mut self, x: i32, y: i32, w: i32, h: i32, top: u32, bottom: u32) {
        if self.scaled() {
            let d = self.device_rect(Rect::new(x, y, w, h));
            return self.flat(|me| me.gradient_v(d.x, d.y, d.w, d.h, top, bottom));
        }
        for row in 0..h {
            let t = (row * 255 / (h - 1).max(1)) as u32;
            self.fill_rect(x, y + row, w, 1, mix(top, bottom, t));
        }
    }

    /// A filled rounded rectangle with smooth (anti-aliased) corners.
    pub fn round_rect_alpha(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, c: u32, alpha: u32) {
        if self.scaled() {
            // (Straight sides on whole pixels, the corners by their distance.)
            let d = self.device_rect(Rect::new(x, y, w, h));
            let rr = self.df(r.min(w / 2).min(h / 2).max(0) as f32);
            let s = Shape::round_box(d.x as f32, d.y as f32, d.w as f32, d.h as f32, rr);
            return self.flat(|me| me.shape(&s, Fill::Inside, c, alpha));
        }
        let r = r.min(w / 2).min(h / 2).max(0);
        if r == 0 {
            self.fill_rect_alpha(x, y, w, h, c, alpha);
            return;
        }
        self.fill_rect_alpha(x, y + r, w, h - 2 * r, c, alpha);
        for j in 0..r {
            self.fill_rect_alpha(x + r, y + j, w - 2 * r, 1, c, alpha);
            self.fill_rect_alpha(x + r, y + h - 1 - j, w - 2 * r, 1, c, alpha);
            for i in 0..r {
                let (dx, dy) = (r * 16 - (i * 16 + 8), r * 16 - (j * 16 + 8));
                let cov = (r * 16 - isqrt(dx * dx + dy * dy) + 8).clamp(0, 16) as u32;
                if cov > 0 {
                    let a = alpha * cov / 16;
                    // (A shape that's mostly itself is filtered with the rest of the screen;
                    // its faint corner pixels over a picture aren't, so they're drawn as
                    // they'll show.)
                    let put = if alpha >= 128 { Canvas::edge } else { Canvas::blend };
                    put(self, x + i, y + j, c, a);
                    put(self, x + w - 1 - i, y + j, c, a);
                    put(self, x + i, y + h - 1 - j, c, a);
                    put(self, x + w - 1 - i, y + h - 1 - j, c, a);
                }
            }
        }
    }

    pub fn round_rect(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, c: u32) {
        self.round_rect_alpha(x, y, w, h, r, c, 255);
    }

    /// A thing standing `level` above what's under it (1: a button, 2: a menu or the dock,
    /// 3: a window, 4: a dialog), as light from above shows it: a soft shadow cast down and
    /// a tighter one where it nearly touches.
    pub fn elevation(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, level: i32) {
        let level = level.clamp(1, 5);
        self.shadow(x, y + 2 * level + 2, w, h, r, 7 * level + 6, (22 + 9 * level) as u32);
        self.shadow(x, y + 1, w, h, r, level + 2, (26 + 4 * level) as u32);
    }

    /// Frosted glass over what's already drawn in a rounded rectangle: what's behind blurred
    /// (at a quarter of the size, three box blurs as smooth as a Gaussian, then stretched
    /// back smoothly: a frost needs no fine detail, and it costs a sixteenth), lifted towards
    /// light (or taken down, for dark glass), its colours a little richer, a sheet of `tint`
    /// over it at `alpha` (of 255), a fine darker edge and a fine light line along its top.
    pub fn glass(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, tint: u32, alpha: u32) {
        if self.scaled() {
            let d = self.device_rect(Rect::new(x, y, w, h));
            let r = self.dl(r);
            return self.flat(|me| me.glass(d.x, d.y, d.w, d.h, r, tint, alpha));
        }
        // (It reads what's behind it and a margin round it; it changes only its rectangle.)
        let pad = 36;
        let key = step_key(&[1, x as i64, y as i64, w as i64, h as i64, r as i64, tint as i64, alpha as i64]);
        self.remembered(key, &[(x - pad, y - pad, w + 2 * pad, h + 2 * pad)], &[(x, y, w, h)], |c| c.glass_now(x, y, w, h, r, tint, alpha));
    }

    fn glass_now(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, tint: u32, alpha: u32) {
        const S: usize = 4;
        const R: usize = 3;
        let pad = (3 * R * S) as i32;
        let (ax0, ay0) = ((x - pad).max(0), (y - pad).max(0));
        let (ax1, ay1) = ((x + w + pad).min(self.w as i32), (y + h + pad).min(self.h as i32));
        if ax0 >= ax1 || ay0 >= ay1 || w <= 0 || h <= 0 {
            return;
        }
        let (aw, ah) = ((ax1 - ax0) as usize, (ay1 - ay0) as usize);
        let (lw, lh) = (aw.div_ceil(S), ah.div_ceil(S));
        // What's behind, a quarter of the size (each the average of the pixels it covers), as
        // 8.6 fixed point, a channel a plane.
        let mut a: Vec<u16> = vec![0; lw * lh * 3];
        for ly in 0..lh {
            for lx in 0..lw {
                // (Red and blue added side by side in one number, green in another: sixteen
                // pixels' worth of each fits in its 16 bits. Wrapping sums: no checks.)
                let (mut rb, mut sg, mut n) = (0u32, 0u32, 0u32);
                for yy in ly * S..((ly + 1) * S).min(ah) {
                    let row = &self.px[(ay0 as usize + yy) * self.w + ax0 as usize..][..aw];
                    for &p in &row[lx * S..((lx + 1) * S).min(aw)] {
                        rb = rb.wrapping_add(p & 0xFF_00FF);
                        sg = sg.wrapping_add((p >> 8) & 255);
                        n += 1;
                    }
                }
                let i = ly * lw + lx;
                a[i] = (((rb >> 16) << 6) / n) as u16;
                a[lw * lh + i] = ((sg << 6) / n) as u16;
                a[2 * lw * lh + i] = (((rb & 0xFFFF) << 6) / n) as u16;
            }
        }
        // Three box blurs each way (`math::blur`), each colour on its own.
        for plane in a.chunks_mut(lw * lh) {
            crate::math::blur::boxes_u16(plane, lw, lh, &[R, R, R]);
        }
        // The glass's own colour at each cell of the small picture: light glass lifts what's
        // behind towards white (dark glass takes it down), a little richer (saturation 1.25),
        // then the tint over it. (Worked out on the small picture, a sixteenth of the pixels;
        // the screen's pixels only blend the finished colours.)
        let (tr, tg, tb) = (((tint >> 16) & 255) as i32, ((tint >> 8) & 255) as i32, (tint & 255) as i32);
        let light_tint = tr * 77 + tg * 150 + tb * 29 > 128 * 256;
        let al = alpha.min(255) as i32;
        let plane = lw * lh;
        for i in 0..plane {
            let mut c3 = [a[i] as i32 >> 6, a[plane + i] as i32 >> 6, a[2 * plane + i] as i32 >> 6];
            for c in c3.iter_mut() {
                *c = if light_tint { *c + (255 - *c) * 52 / 100 } else { *c / 2 };
            }
            let l = (c3[0] * 77 + c3[1] * 150 + c3[2] * 29) >> 8;
            for (j, t) in [tr, tg, tb].into_iter().enumerate() {
                let rich = (l + (c3[j] - l) * 125 / 100).clamp(0, 255);
                a[j * plane + i] = (((rich * (255 - al) + t * al) / 255) << 6) as u16;
            }
        }
        // Laid in the rounded rectangle: smooth corners, a fine darker edge. (The small
        // picture stretched smoothly: each of its columns' place and share worked out once,
        // each screen row's blend of two of its rows once.)
        let r = r.min(w / 2).min(h / 2).max(0);
        let (cx0, cy0, cx1, cy1) = self.clip_box;
        let (rx0, rx1) = (x.max(cx0), (x + w).min(cx1));
        if rx0 >= rx1 {
            return;
        }
        let cols: Vec<(u16, u16, u16)> = (rx0..rx1)
            .map(|px| {
                let fx = (((px - ax0) * 2 + 1) * 128 / S as i32 - 128).max(0);
                let x0 = ((fx >> 8) as usize).min(lw - 1);
                (x0 as u16, (x0 + 1).min(lw - 1) as u16, (fx & 255) as u16)
            })
            .collect();
        // Each row of the small picture stretched across once, as pixels; then each screen row
        // is a blend of two of those (four pixels at a time: `math::px`).
        let cw = (rx1 - rx0) as usize;
        let mut wide = vec![0u32; lh * cw];
        for ly in 0..lh {
            let (pr, pg, pb) = (&a[ly * lw..(ly + 1) * lw], &a[plane + ly * lw..plane + (ly + 1) * lw], &a[2 * plane + ly * lw..2 * plane + (ly + 1) * lw]);
            for (o, &(x0, x1, tx)) in wide[ly * cw..(ly + 1) * cw].iter_mut().zip(&cols) {
                let (x0, x1, tx) = (x0 as usize, x1 as usize, tx as u32);
                // (8.6 fixed point in; wrapping sums: no checks.)
                let ch = |p: &[u16]| ((p[x0] as u32).wrapping_mul(256 - tx).wrapping_add((p[x1] as u32).wrapping_mul(tx)) >> 14).min(255);
                *o = ch(pr) << 16 | ch(pg) << 8 | ch(pb);
            }
        }
        let mut line = vec![0u32; cw];
        for py in y.max(cy0)..(y + h).min(cy1) {
            let iy = py - y;
            let fy = (((py - ay0) * 2 + 1) * 128 / S as i32 - 128).max(0);
            let (y0, ty) = (((fy >> 8) as usize).min(lh - 1), (fy & 255) as u32);
            let y1 = (y0 + 1).min(lh - 1);
            line.copy_from_slice(&wide[y0 * cw..(y0 + 1) * cw]);
            if ty > 0 {
                crate::math::px::mix_rows(&mut line, &wide[y1 * cw..(y1 + 1) * cw], (ty * 255 + 128) / 256, crate::math::px::Keep::Always(0));
            }
            let corner_row = iy < r || iy >= h - r;
            let edge_row = r > 0 && (iy == 0 || iy == h - 1);
            let row = py as usize * self.w;
            if edge_row {
                crate::math::px::mix_row_even(&mut line, 0, 30, crate::math::px::Keep::Always(0));
            }
            if !corner_row {
                // The middle of the panel: the row as it is, a fine darker line at each side.
                self.px[row + rx0 as usize..row + rx1 as usize].copy_from_slice(&line);
                if r > 0 {
                    for ix in [0, w - 1] {
                        let px = x + ix;
                        if px >= rx0 && px < rx1 && !edge_row {
                            self.px[row + px as usize] = mix(line[(px - rx0) as usize], 0, 30);
                        }
                    }
                }
                continue;
            }
            for (ci, px) in (rx0..rx1).enumerate() {
                let ix = px - x;
                let mut cov = 16u32;
                let mut rim = r > 0 && !edge_row && (ix == 0 || ix == w - 1);
                if ix < r || ix >= w - r {
                    let (qx, qy) = (if ix < r { r - 1 - ix } else { ix - (w - r) }, if iy < r { r - 1 - iy } else { iy - (h - r) });
                    let (dx, dy) = (qx * 16 + 8, qy * 16 + 8);
                    let d = isqrt(dx * dx + dy * dy);
                    cov = (r * 16 - d + 8).clamp(0, 16) as u32;
                    if cov == 0 {
                        continue;
                    }
                    rim |= !edge_row && r * 16 - d < 24;
                }
                let col = if rim { mix(line[ci], 0, 30) } else { line[ci] };
                let o = row + px as usize;
                self.px[o] = if cov == 16 { col } else { lay(self.px[o], col, cov * 255 / 16) };
            }
        }
        // A fine light line along the top (of a panel, not a whole screen's backdrop).
        if r > 0 {
            self.fill_rect_alpha(x + r, y, w - 2 * r, 1, rgb(255, 255, 255), 150);
        }
    }

    pub fn outline_rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        self.fill_rect(x, y, w, 1, c);
        self.fill_rect(x, y + h - 1, w, 1, c);
        self.fill_rect(x, y, 1, h, c);
        self.fill_rect(x + w - 1, y, 1, h, c);
    }

    /// A straight line `w` pixels wide, with smooth (anti-aliased) edges.
    pub fn line_thick(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, w: i32, c: u32) {
        if self.scaled() {
            let (a, b, cc, dd, ww) = (self.dv(x0), self.dv(y0), self.dv(x1), self.dv(y1), self.dl(w.max(1)));
            return self.flat(|me| me.line_thick(a, b, cc, dd, ww, c));
        }
        let (dx, dy) = ((x1 - x0) as f32, (y1 - y0) as f32);
        let len = libm::sqrtf(dx * dx + dy * dy).max(0.001);
        let half = w.max(1) as f32 / 2.0;
        let (nx, ny) = (-dy / len * half, dx / len * half);
        let pts = [(x0 as f32 + nx, y0 as f32 + ny), (x1 as f32 + nx, y1 as f32 + ny), (x1 as f32 - nx, y1 as f32 - ny), (x0 as f32 - nx, y0 as f32 - ny)];
        let minx = pts.iter().map(|p| p.0).fold(f32::MAX, f32::min) as i32 - 1;
        let miny = pts.iter().map(|p| p.1).fold(f32::MAX, f32::min) as i32 - 1;
        let maxx = pts.iter().map(|p| p.0).fold(f32::MIN, f32::max) as i32 + 2;
        let maxy = pts.iter().map(|p| p.1).fold(f32::MIN, f32::max) as i32 + 2;
        if maxx <= minx || maxy <= miny {
            return;
        }
        let mut r = crate::raster::Raster::new((maxx - minx) as usize, (maxy - miny) as usize);
        r.move_to(pts[0].0 - minx as f32, pts[0].1 - miny as f32);
        for p in &pts[1..] {
            r.line_to(p.0 - minx as f32, p.1 - miny as f32);
        }
        r.close();
        r.rows(false, |yy, xx, cov| {
            for (k, &a) in cov.iter().enumerate() {
                if a > 0 {
                    self.blend(minx + (xx + k) as i32, miny + yy as i32, c, a as u32);
                }
            }
        });
    }

    pub fn circle(&mut self, cx: i32, cy: i32, r: i32, c: u32) {
        self.circle_alpha(cx, cy, r, c, 255);
    }

    /// A filled circle with a smooth edge.
    pub fn circle_alpha(&mut self, cx: i32, cy: i32, r: i32, c: u32, alpha: u32) {
        if self.scaled() {
            // (Its middle is pixel (cx, cy)'s, its edge half a pixel beyond r, as below.)
            let s = Shape::Circle { c: [self.df(cx as f32 + 0.5), self.df(cy as f32 + 0.5)], r: self.df(r as f32 + 0.5) };
            return self.flat(|me| me.shape(&s, Fill::Inside, c, alpha));
        }
        let inner = (r - 1).max(0) * (r - 1).max(0);
        for dy in -r - 1..=r + 1 {
            for dx in -r - 1..=r + 1 {
                let d2 = dx * dx + dy * dy;
                if d2 <= inner {
                    self.blend(cx + dx, cy + dy, c, alpha);
                } else {
                    let cov = (r * 16 + 8 - isqrt(d2 * 256)).clamp(0, 16) as u32;
                    if cov > 0 {
                        self.blend(cx + dx, cy + dy, c, alpha * cov / 16);
                    }
                }
            }
        }
    }

    /// Every place within `r` of a path through `pts`, shaded once (where the brush went).
    #[allow(dead_code)] // (the separate apps use it)
    pub fn stroke_alpha(&mut self, pts: &[(i32, i32)], r: i32, c: u32, alpha: u32) {
        if self.scaled() {
            let pts: Vec<(i32, i32)> = pts.iter().map(|&(x, y)| (self.dv(x), self.dv(y))).collect();
            let r = self.dl(r);
            return self.flat(|me| me.stroke_alpha(&pts, r, c, alpha));
        }
        if pts.is_empty() {
            return;
        }
        let (x0, y0) = (pts.iter().map(|p| p.0).min().unwrap() - r - 1, pts.iter().map(|p| p.1).min().unwrap() - r - 1);
        let (x1, y1) = (pts.iter().map(|p| p.0).max().unwrap() + r + 1, pts.iter().map(|p| p.1).max().unwrap() + r + 1);
        let (w, h) = ((x1 - x0 + 1) as usize, (y1 - y0 + 1) as usize);
        // How much of each pixel the brush covered (sixteenths), the most over all its places.
        let mut cover = alloc::vec![0u8; w * h];
        let segs: alloc::vec::Vec<((i32, i32), (i32, i32))> = if pts.len() == 1 { alloc::vec![(pts[0], pts[0])] } else { pts.windows(2).map(|s| (s[0], s[1])).collect() };
        for (a, b) in segs {
            let (ex, ey) = ((b.0 - a.0) as i64, (b.1 - a.1) as i64);
            let len2 = ex * ex + ey * ey;
            for y in a.1.min(b.1) - r - 1..=a.1.max(b.1) + r + 1 {
                for x in a.0.min(b.0) - r - 1..=a.0.max(b.0) + r + 1 {
                    let (px, py) = ((x - a.0) as i64, (y - a.1) as i64);
                    let t = if len2 > 0 { ((px * ex + py * ey) * 256 / len2).clamp(0, 256) } else { 0 };
                    let (dx, dy) = (px * 256 - t * ex, py * 256 - t * ey);
                    let d = isqrt(((dx * dx + dy * dy) / 256) as i32);
                    let cov = (r * 16 + 8 - d).clamp(0, 16) as u8;
                    let k = (y - y0) as usize * w + (x - x0) as usize;
                    cover[k] = cover[k].max(cov);
                }
            }
        }
        for j in 0..h {
            for i in 0..w {
                let cov = cover[j * w + i] as u32;
                if cov > 0 {
                    self.blend(x0 + i as i32, y0 + j as i32, c, alpha * cov / 16);
                }
            }
        }
    }

    /// A circle's outline `thick` wide (inside `r`), with smooth edges.
    #[allow(dead_code)] // (the separate apps use it)
    pub fn ring(&mut self, cx: i32, cy: i32, r: i32, thick: i32, c: u32, alpha: u32) {
        if self.scaled() {
            let r_in = (r - thick).max(0);
            let mid = (r + r_in) as f32 * 0.5 + 0.5;
            let s = Shape::Circle { c: [self.df(cx as f32 + 0.5), self.df(cy as f32 + 0.5)], r: self.df(mid) };
            let w = self.df((r - r_in) as f32);
            return self.flat(|me| me.shape(&s, Fill::Outline(w), c, alpha));
        }
        let r_in = (r - thick).max(0);
        for dy in -r - 1..=r + 1 {
            for dx in -r - 1..=r + 1 {
                let d = isqrt((dx * dx + dy * dy) * 256);
                // Inside the outer edge, outside the inner one (in sixteenths of a pixel).
                let cov = (r * 16 + 8 - d).clamp(0, 16).min((d - r_in * 16 + 8).clamp(0, 16)) as u32;
                if cov > 0 {
                    self.blend(cx + dx, cy + dy, c, alpha * cov / 16);
                }
            }
        }
    }

    pub fn triangle(&mut self, p: [(i32, i32); 3], c: u32) {
        if self.scaled() {
            let p = p.map(|(x, y)| (self.dv(x), self.dv(y)));
            return self.flat(|me| me.triangle(p, c));
        }
        let minx = p.iter().map(|q| q.0).min().unwrap();
        let maxx = p.iter().map(|q| q.0).max().unwrap();
        let miny = p.iter().map(|q| q.1).min().unwrap();
        let maxy = p.iter().map(|q| q.1).max().unwrap();
        let edge = |a: (i32, i32), b: (i32, i32), x: i32, y: i32| (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0);
        for y in miny..=maxy {
            for x in minx..=maxx {
                let e0 = edge(p[0], p[1], x, y);
                let e1 = edge(p[1], p[2], x, y);
                let e2 = edge(p[2], p[0], x, y);
                if (e0 >= 0 && e1 >= 0 && e2 >= 0) || (e0 <= 0 && e1 <= 0 && e2 <= 0) {
                    self.blend(x, y, c, 255);
                }
            }
        }
    }

    /// Draw text with its top-left at (x, y) (the box is 16, 20 or 32 px tall for Small,
    /// Medium and Large). Returns the width drawn.
    pub fn text(&mut self, x: i32, y: i32, s: &str, size: Size, bold: bool, c: u32) -> i32 {
        let face = ui_face(bold);
        self.text_face(x * 64, y + size.baseline(), s, face, size.px(), c) / 64
    }

    /// `text_face` for work done on another core (a game's artwork): it waits for the fonts
    /// if the screen is being drawn with them just now, where `text_face` would leave the
    /// words out.
    pub fn text_face_wait(&mut self, x64: i32, base: i32, s: &str, face: Face, px: u16, c: u32) -> i32 {
        if self.scaled() {
            let (x, b, p) = self.text_place(x64, base, px);
            let f = self.df(1.0);
            return (self.flat(|me| me.text_face_wait(x, b, s, face, p, c)) as f32 / f) as i32;
        }
        let mut pen = x64;
        for ch in s.chars() {
            // (The fonts are let go between letters, so the screen's own words aren't kept
            // waiting long.)
            let mut fonts = crate::font::FONTS.lock();
            let g = fonts.glyph(face, ch, px);
            if g.w > 0 {
                let gx = (pen + 32).div_euclid(64) + g.xmin;
                let gy = base - g.ymin - g.h as i32;
                self.coverage(gx, gy, g.w, g.h, &g.cov, c);
            }
            pen += g.adv;
        }
        pen - x64
    }

    /// Draw text in any face and pixel size with its baseline at `base`, starting at x64
    /// (in 1/64 px). Returns the advance in 1/64 px.
    pub fn text_face(&mut self, x64: i32, base: i32, s: &str, face: Face, px: u16, c: u32) -> i32 {
        if self.scaled() {
            let (x, b, p) = self.text_place(x64, base, px);
            let f = self.df(1.0);
            return (self.flat(|me| me.text_face(x, b, s, face, p, c)) as f32 / f) as i32;
        }
        let Some(mut fonts) = crate::font::FONTS.try_lock() else { return 0 };
        let mut pen = x64;
        for ch in s.chars() {
            let g = fonts.glyph(face, ch, px);
            if g.w > 0 {
                let gx = (pen + 32).div_euclid(64) + g.xmin;
                let gy = base - g.ymin - g.h as i32;
                self.coverage(gx, gy, g.w, g.h, &g.cov, c);
            }
            pen += g.adv;
        }
        pen - x64
    }

    /// Blend colour `c` through an 8-bit coverage mask whose top-left is at (x, y).
    pub fn coverage(&mut self, x: i32, y: i32, w: usize, h: usize, cov: &[u8], c: u32) {
        if self.scaled() {
            if w == 0 || h == 0 || cov.len() < w * h {
                return;
            }
            let c = c & 0xFF_FFFF;
            return self.enlarge(w, h, x, y, |d, i| {
                let a = cov[i] as u32;
                if a > 0 {
                    *d = mix(*d, c, a) | (*d & KEEP);
                }
            });
        }
        let Some((x0, y0, x1, y1)) = self.clip(x, y, w as i32, h as i32) else { return };
        for row in y0..y1 {
            let sy = (row as i32 - y) as usize;
            let src = &cov[sy * w + (x0 as i32 - x) as usize..sy * w + (x1 as i32 - x) as usize];
            let dst = &mut self.px[row * self.w + x0..row * self.w + x1];
            // (Words over a picture stay part of it: their colour was chosen for it. Four
            // pixels at a time: `math::px`.)
            crate::math::px::mix_row(dst, c, src, crate::math::px::Keep::Always(KEEP));
        }
    }
    pub fn text_centered(&mut self, cx: i32, y: i32, s: &str, size: Size, bold: bool, c: u32) {
        let w = text_width(s, size, bold);
        self.text(cx - w / 2, y, s, size, bold, c);
    }
}

/// Integer square root (rounded down): the processor's own square root (one instruction, in
/// double precision exact for every i32), not Newton's steps with a division each.
#[inline]
pub fn isqrt(n: i32) -> i32 {
    if n <= 0 {
        return 0;
    }
    libm::sqrt(n as f64) as i32
}

impl Canvas {
    /// A soft drop shadow around the rounded rectangle (x, y, w, h), as the shape blurred by a
    /// Gaussian would be (`math::blur::edge`: half dark at its edge, fading out over about
    /// `blur` pixels as light does round a real thing, never with a visible end). Only the
    /// band round the edge is drawn (the inside will be covered anyway).
    pub fn shadow(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, blur: i32, alpha: u32) {
        if self.scaled() {
            let d = self.device_rect(Rect::new(x, y, w, h));
            let (r, blur) = (self.dl(r), self.dl(blur));
            return self.flat(|me| me.shadow(d.x, d.y, d.w, d.h, r, blur, alpha));
        }
        // (It reads and changes only a band round the shape: the rows at the top and bottom,
        // and the sides between; the middle is left alone.)
        let ext = (blur.max(1) * 5 + 2) / 4;
        let rr = r.min(w / 2).min(h / 2).max(0);
        let (x0, y0, x1, y1) = (x - ext, y - ext, x + w + ext, y + h + ext);
        let (m0, m1) = (y + rr + ext, y + h - rr - ext);
        let band: alloc::vec::Vec<(i32, i32, i32, i32)> = if m0 < m1 {
            alloc::vec![(x0, y0, x1 - x0, m0 - y0), (x0, m1, x1 - x0, y1 - m1), (x0, m0, x + rr + ext + 1 - x0, m1 - m0), (x + w - rr - ext - 1, m0, x1 - (x + w - rr - ext - 1), m1 - m0)]
        } else {
            alloc::vec![(x0, y0, x1 - x0, y1 - y0)]
        };
        let key = step_key(&[2, x as i64, y as i64, w as i64, h as i64, r as i64, blur as i64, alpha as i64]);
        self.remembered(key, &band, &band, |c| c.shadow_now(x, y, w, h, r, blur, alpha));
    }

    fn shadow_now(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, blur: i32, alpha: u32) {
        let r = r.min(w / 2).min(h / 2).max(0);
        let blur = blur.max(1);
        // A blur of `blur` spreads two standard deviations; drawn out to two and a half
        // (beyond, less than a shade is left).
        let sigma = blur as f32 / 2.0;
        let ext = (blur * 5 + 2) / 4;
        // The profile every half pixel from 2·ext inside to 2·ext outside, worked out once.
        let table: Vec<u8> = (-2 * ext..=2 * ext).map(|d| (alpha as f32 * crate::math::blur::edge(d as f32 / 2.0, sigma) + 0.5).min(255.0) as u8).collect();
        let (cx2, cy2) = (2 * x + w, 2 * y + h);
        let (x0, y0, x1, y1) = (x - ext, y - ext, x + w + ext, y + h + ext);
        // The weight for a distance (half pixels, + outside): the profile, nothing far out.
        let weight = |d: i32| -> u8 { if d >= 2 * ext { 0 } else { table[(d.max(-2 * ext) + 2 * ext) as usize] } };
        // Each column's weight from its distance across alone (what the middle rows are), and
        // each row's from its distance down alone: away from the corners a pixel is the
        // smaller of the two, so only the corners need a distance worked out pixel by pixel.
        let qx_of = |px: i32| (2 * px + 1 - cx2).abs() - (w - 2 * r);
        let cols: Vec<u8> = (x0..x1).map(|px| weight(qx_of(px) - 2 * r)).collect();
        let mut weights: Vec<u8> = vec![0; (x1 - x0).max(0) as usize];
        let (cx0, cy0, cx1, cy1) = self.clip_box;
        let keep = crate::math::px::Keep::BelowHalf(KEEP);
        for py in y0.max(cy0)..y1.min(cy1) {
            let qy = (2 * py + 1 - cy2).abs() - (h - 2 * r);
            let middle = py >= y + r + ext && py < y + h - r - ext;
            if qy > 0 {
                // Above or below the shape's straight sides: one weight along the row's middle,
                // the corners by their distance.
                let (l, rr) = ((x + r - x0).clamp(0, x1 - x0) as usize, (x + w - r - x0).clamp(0, x1 - x0) as usize);
                weights[l..rr.max(l)].fill(weight(qy - 2 * r));
                for i in (0..l).chain(rr.max(l)..weights.len()) {
                    let qx = qx_of(x0 + i as i32);
                    weights[i] = weight(isqrt(qx * qx + qy * qy) - 2 * r);
                }
            } else {
                let down = weight(qy - 2 * r);
                for (o, &c) in weights.iter_mut().zip(&cols) {
                    *o = c.min(down);
                }
            }
            let row = py as usize * self.w;
            // (The middle rows only at their sides: the shape covers the rest.)
            let runs: [(i32, i32); 2] = if middle { [(x0, x + r + ext + 1), (x + w - r - ext - 1, x1)] } else { [(x0, x1), (x1, x1)] };
            for (ra, rb) in runs {
                let (ra, rb) = (ra.max(cx0).max(x0), rb.min(cx1).min(x1));
                if ra < rb {
                    let (i0, i1) = ((ra - x0) as usize, (rb - x0) as usize);
                    crate::math::px::mix_row(&mut self.px[row + ra as usize..row + rb as usize], 0, &weights[i0..i1], keep);
                }
            }
        }
    }
}

/// Monospaced text (the built-in Noto Sans Mono bitmaps), for the text editor: 16, 20 or 32 px.
#[allow(dead_code)] // (the separate apps use it)
pub fn mono_raster(px: u8) -> noto_sans_mono_bitmap::RasterHeight {
    use noto_sans_mono_bitmap::RasterHeight;
    match px {
        0..=17 => RasterHeight::Size16,
        18..=25 => RasterHeight::Size20,
        _ => RasterHeight::Size32,
    }
}

/// Width of one monospaced character cell.
#[allow(dead_code)] // (the separate apps use it)
pub fn mono_width(px: u8) -> i32 {
    noto_sans_mono_bitmap::get_raster_width(noto_sans_mono_bitmap::FontWeight::Regular, mono_raster(px)) as i32
}

impl Canvas {
    /// One monospaced character with its cell's top-left at (x, y).
    #[allow(dead_code)] // (the separate apps use it)
    pub fn mono_char(&mut self, x: i32, y: i32, ch: char, px: u8, c: u32) {
        use noto_sans_mono_bitmap::{get_raster, FontWeight};
        let g = get_raster(ch, FontWeight::Regular, mono_raster(px)).or_else(|| get_raster('?', FontWeight::Regular, mono_raster(px)));
        if let (true, Some(g)) = (self.scaled(), &g) {
            // (A bitmap font: its pixels enlarged into place.)
            let (w, h) = (g.width(), g.height());
            return self.coverage(x, y, w, h, g.pixels(), c);
        }
        if let Some(g) = g {
            for (gy, row) in g.rows().enumerate() {
                for (gx, &a) in row.iter().enumerate() {
                    if a > 0 {
                        self.blend(x + gx as i32, y + gy as i32, c, a as u32);
                    }
                }
            }
        }
    }
}

impl Canvas {
    /// A picture's pixels (`w` by `h`, a row after another) copied in with its top-left at
    /// (x, y), clipped: an app's that runs separately. Only the mark a picture's pixels may
    /// carry (`KEEP`) comes with them.
    pub fn put_pixels(&mut self, px: &[u32], w: usize, h: usize, x: i32, y: i32) {
        if px.len() < w * h || w == 0 || h == 0 {
            return;
        }
        if self.scaled() {
            return self.enlarge(w, h, x, y, |d, i| *d = px[i] & (0xFF_FFFF | KEEP));
        }
        let Some((x0, y0, x1, y1)) = self.clip(x, y, w as i32, h as i32) else { return };
        for row in y0..y1 {
            let sy = (row as i32 - y) as usize;
            let sx = (x0 as i32 - x) as usize;
            let s = &px[sy * w + sx..sy * w + sx + (x1 - x0)];
            for (d, &p) in self.px[row * self.w + x0..row * self.w + x1].iter_mut().zip(s) {
                *d = p & (0xFF_FFFF | KEEP);
            }
        }
    }

    /// A picture made at this canvas's own pixels (an app that draws at the screen's), laid
    /// out at (x, y): placed as it is (clipped).
    pub fn put_pixels_sharp(&mut self, px: &[u32], w: usize, h: usize, x: i32, y: i32) {
        if self.scaled() {
            let (dx, dy) = (self.dv(x), self.dv(y));
            return self.flat(|me| me.put_pixels(px, w, h, dx, dy));
        }
        self.put_pixels(px, w, h, x, y)
    }

    /// Copy another canvas in with its top-left at (x, y) (clipped).
    pub fn blit(&mut self, src: &Canvas, x: i32, y: i32) {
        if self.scaled() {
            // (One drawn at this scale already goes in as it is; one laid out in layout pixels
            // is enlarged into place.)
            if src.scale == self.scale {
                let (dx, dy) = (self.dv(x), self.dv(y));
                return self.flat(|me| me.blit(src, dx, dy));
            }
            if src.w == 0 || src.h == 0 {
                return;
            }
            return self.enlarge(src.w, src.h, x, y, |d, i| *d = src.px[i]);
        }
        let Some((x0, y0, x1, y1)) = self.clip(x, y, src.w as i32, src.h as i32) else { return };
        for row in y0..y1 {
            let sy = (row as i32 - y) as usize;
            let sx = (x0 as i32 - x) as usize;
            let s = &src.px[sy * src.w + sx..sy * src.w + sx + (x1 - x0)];
            self.px[row * self.w + x0..row * self.w + x1].copy_from_slice(s);
        }
    }
}

// ---- shapes by their distance: any position, size or scale ----------------------------------------

pub use crate::math::sdf::{Fill, Shape};

// (Drawing by distance and at any size: what `tools/edittest layout` draws with now, and what
// the desktop at the screen's own resolution will: docs/drawing.md.)
#[allow(dead_code)]
impl Canvas {
    /// A shape laid out in fractions of a pixel (`math::sdf`): the whole pixels inside it
    /// filled, only its edges worked out (each pixel by its share inside), `alpha` of 255.
    pub fn shape(&mut self, s: &Shape, fill: Fill, c: u32, alpha: u32) {
        if self.scaled() {
            let f = self.df(1.0);
            let s = match *s {
                Shape::RoundBox { c, half, r } => Shape::RoundBox { c: [c[0] * f, c[1] * f], half: [half[0] * f, half[1] * f], r: r.map(|v| v * f) },
                Shape::Circle { c, r } => Shape::Circle { c: [c[0] * f, c[1] * f], r: r * f },
                Shape::Capsule { a, b, r } => Shape::Capsule { a: [a[0] * f, a[1] * f], b: [b[0] * f, b[1] * f], r: r * f },
            };
            let fill = match fill {
                Fill::Outline(w) => Fill::Outline(w * f),
                inside => inside,
            };
            return self.flat(|me| me.shape(&s, fill, c, alpha));
        }
        let grow = match fill {
            Fill::Inside => 1.0,
            Fill::Outline(w) => w * 0.5 + 1.0,
        };
        let (bx0, by0, bx1, by1) = s.bounds(grow).pixels();
        let (cx0, cy0, cx1, cy1) = self.clip_box;
        let (x0, y0, x1, y1) = (bx0.max(cx0), by0.max(cy0), bx1.min(cx1), by1.min(cy1));
        if x0 >= x1 || y0 >= y1 || alpha == 0 {
            return;
        }
        let mut cov = vec![0.0f32; (x1 - x0) as usize];
        // (A box's straight rows share their edges and their solid middle: worked out once.)
        let same = if fill == Fill::Inside { s.same_rows() } else { None };
        let mut kept: Option<(i32, i32)> = None;
        let put = if alpha >= 128 { Canvas::edge } else { Canvas::blend };
        for y in y0..y1 {
            let is_same = same.is_some_and(|(a, b)| y >= a && y < b);
            let (a, b) = match kept.filter(|_| is_same) {
                Some(span) => span,
                None => {
                    let span = if fill == Fill::Inside { s.solid(y) } else { None }.map(|(a, b)| (a.clamp(x0, x1), b.clamp(x0, x1))).unwrap_or((x0, x0));
                    let (a, b) = (span.0, span.1.max(span.0));
                    for (lo, hi) in [(x0, a), (b, x1)] {
                        if hi > lo {
                            crate::math::sdf::row(s, fill, y, lo, &mut cov[(lo - x0) as usize..(hi - x0) as usize]);
                        }
                    }
                    if is_same {
                        kept = Some((a, b));
                    }
                    (a, b)
                }
            };
            if b > a {
                self.fill_rect_alpha(a, y, b - a, 1, c, alpha);
            }
            for x in (x0..a).chain(b..x1) {
                let t = (cov[(x - x0) as usize] * alpha as f32 + 0.5) as u32;
                if t > 0 {
                    put(self, x, y, c, t.min(255));
                }
            }
        }
    }

    /// A soft shadow under a box with rounded corners (`math::sdf`): the box blurred by a
    /// Gaussian (`sigma` pixels), worked out rather than blurred, at fractions of a pixel;
    /// `alpha` of 255 at its darkest.
    pub fn soft_shadow(&mut self, b: crate::math::geom::Box2, r: f32, sigma: f32, alpha: u32) {
        if self.scaled() {
            let f = self.df(1.0);
            let b = crate::math::geom::Box2 { x0: b.x0 * f, y0: b.y0 * f, x1: b.x1 * f, y1: b.y1 * f };
            return self.flat(|me| me.soft_shadow(b, r * f, sigma * f, alpha));
        }
        let (bx0, by0, bx1, by1) = b.grow(3.5 * sigma + 1.0).pixels();
        let (cx0, cy0, cx1, cy1) = self.clip_box;
        let (x0, y0, x1, y1) = (bx0.max(cx0), by0.max(cy0), bx1.min(cx1), by1.min(cy1));
        if x0 >= x1 || y0 >= y1 || alpha == 0 {
            return;
        }
        let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let mut v = vec![0.0f32; w * h];
        crate::math::sdf::shadow_block(b, r, sigma, x0, y0, w, h, &mut v);
        for j in 0..h {
            let y = y0 + j as i32;
            let row = &mut self.px[y as usize * self.w..(y as usize + 1) * self.w];
            for i in 0..w {
                let x = x0 + i as i32;
                let t = (v[j * w + i] * alpha as f32 + 0.5) as u32;
                if t > 0 {
                    let d = &mut row[x as usize];
                    *d = lay(*d, 0, t.min(255));
                }
            }
        }
    }
}

/// Drawing a layout at another size onto a canvas (`math::geom::Units`): the canvas's own
/// calls with its scale set for the while (`Canvas::scale`), for pictures made apart from the
/// screen (`tools/edittest layout`).
#[allow(dead_code)]
pub struct Scaled<'a> {
    pub c: &'a mut Canvas,
    pub u: crate::math::geom::Units,
}

#[allow(dead_code)]
impl Scaled<'_> {
    fn with<R>(&mut self, f: impl FnOnce(&mut Canvas) -> R) -> R {
        let s = self.c.scale;
        self.c.scale = self.u.scale;
        let r = f(self.c);
        self.c.scale = s;
        r
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, col: u32) {
        self.with(|c| c.fill_rect(x, y, w, h, col));
    }

    pub fn round_rect(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, col: u32) {
        self.with(|c| c.round_rect(x, y, w, h, r, col));
    }

    /// Its outline only, `width` layout pixels wide, inside its edge.
    pub fn outline_rect(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, width: f32, col: u32) {
        let inset = width * 0.5;
        let s = Shape::round_box(x as f32 + inset, y as f32 + inset, w as f32 - width, h as f32 - width, (r as f32 - inset).max(0.0));
        self.with(|c| c.shape(&s, Fill::Outline(width), col, 255));
    }

    pub fn circle(&mut self, cx: i32, cy: i32, r: i32, col: u32) {
        self.with(|c| c.circle(cx, cy, r, col));
    }

    pub fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, width: f32, col: u32) {
        self.with(|c| c.line_thick(x0, y0, x1, y1, width as i32, col));
    }

    pub fn elevation(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, level: i32) {
        self.with(|c| c.elevation(x, y, w, h, r, level));
    }

    pub fn text(&mut self, x: i32, y: i32, s: &str, size: Size, bold: bool, col: u32) -> i32 {
        self.with(|c| c.text(x, y, s, size, bold, col))
    }
}
