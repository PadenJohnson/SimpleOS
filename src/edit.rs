//! Photo edits, in the spirit of Lightroom: a small, non-destructive description of what to
//! do to a photo. The same `Edits` are applied to a screen-sized preview while editing and
//! to the full-resolution original when saving.
//!
//! Order: dust and hairs, spots painted over, noise (`retouch.rs`, on the photo as it was) ->
//! rotate/flip -> a page flattened (perspective) -> straighten -> crop -> glow and background
//! blur -> faded colours -> exposure & white balance (in linear light) -> tone curve
//! (contrast, highlights, shadows, whites, blacks, fade) -> clarity and sharpening (local
//! contrast on brightness) -> vibrance & saturation -> black & white -> vignette.

use alloc::vec;
use alloc::vec::Vec;
use spin::Lazy;

use crate::image::Image;
pub use crate::retouch::Spot;

/// Crop rectangle in units of 1/10000 of the (rotated, straightened) image's width/height.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Crop {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

pub const FULL: u32 = 10_000;

impl Crop {
    pub const ALL: Crop = Crop { x: 0, y: 0, w: FULL, h: FULL };
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Edits {
    /// Quarter turns clockwise (0..=3).
    pub turns: u8,
    /// Mirror left-right (applied after rotating).
    pub flip: bool,
    /// Small rotation to level the horizon, in tenths of a degree (-450..=450).
    pub straighten: i32,
    pub crop: Crop,
    // Light, each -100..=100
    pub exposure: i32,
    pub contrast: i32,
    pub highlights: i32,
    pub shadows: i32,
    pub whites: i32,
    pub blacks: i32,
    // Color, each -100..=100
    pub temperature: i32,
    pub tint: i32,
    pub vibrance: i32,
    pub saturation: i32,
    // Effects
    /// Local contrast, -100..=100.
    pub clarity: i32,
    /// Darker (negative) or lighter (positive) corners, -100..=100.
    pub vignette: i32,
    /// 0..=100.
    pub sharpen: i32,
    /// Lifted blacks for a matte, film look, 0..=100.
    pub fade: i32,
    pub bw: bool,
    /// Dust and hairs on a scanned print found and filled.
    pub dust: bool,
    /// A faded print's colours brought back.
    pub faded: bool,
    /// Noise taken out, 0..=100.
    pub noise: i32,
    /// A soft glow from the light parts, 0..=100.
    pub glow: i32,
    /// The background blurred, 0..=100, away from `focus` (parts of FULL across and down the
    /// edited picture), which stays sharp.
    pub blur: i32,
    pub focus: (u16, u16),
    /// A page (or a painting, a sign, a screen) photographed at an angle, flattened: its
    /// corners in the turned picture (parts of FULL: top-left, top-right, bottom-right,
    /// bottom-left, each across then down).
    pub page: Option<[u16; 8]>,
    /// The preset last picked (0 = none), to show it as chosen.
    pub preset: u8,
}

impl Default for Edits {
    fn default() -> Self {
        Edits {
            turns: 0,
            flip: false,
            straighten: 0,
            crop: Crop::ALL,
            exposure: 0,
            contrast: 0,
            highlights: 0,
            shadows: 0,
            whites: 0,
            blacks: 0,
            temperature: 0,
            tint: 0,
            vibrance: 0,
            saturation: 0,
            clarity: 0,
            vignette: 0,
            sharpen: 0,
            fade: 0,
            bw: false,
            dust: false,
            faded: false,
            noise: 0,
            glow: 0,
            blur: 0,
            focus: (FULL as u16 / 2, FULL as u16 / 2),
            page: None,
            preset: 0,
        }
    }
}

impl Edits {
    pub fn is_original(&self) -> bool {
        Edits { preset: 0, ..*self } == Edits::default()
    }

    /// The same look with no rotation, straightening or crop (nor dust or noise taken out,
    /// which is done before them).
    pub fn look(&self) -> Edits {
        Edits { turns: 0, flip: false, straighten: 0, crop: Crop::ALL, page: None, dust: false, noise: 0, ..*self }
    }

    fn has_tone(&self) -> bool {
        self.look() != Edits { preset: self.preset, ..Edits::default() }.look()
    }

    /// Rotate clockwise; the crop turns with the picture.
    pub fn rotate(&mut self, clockwise: bool) {
        let c = self.crop;
        self.crop = if clockwise {
            Crop { x: FULL - c.y - c.h, y: c.x, w: c.h, h: c.w }
        } else {
            Crop { x: c.y, y: FULL - c.x - c.w, w: c.h, h: c.w }
        };
        // Mirroring then rotating clockwise equals rotating counter-clockwise then mirroring.
        let cw = clockwise != self.flip;
        self.turns = (self.turns + if cw { 1 } else { 3 }) % 4;
        // The page's corners turn with the picture.
        self.page = self.page.map(|q| page_moved(q, |x, y| if clockwise { (FULL - y, x) } else { (y, FULL - x) }));
    }

    pub fn mirror(&mut self) {
        self.flip = !self.flip;
        self.crop.x = FULL - self.crop.x - self.crop.w;
        self.straighten = -self.straighten;
        self.page = self.page.map(|q| page_moved(q, |x, y| (FULL - x, y)));
    }
}

/// A page's corners moved (turned or mirrored with the picture), put back in order round it.
fn page_moved(q: [u16; 8], f: impl Fn(u32, u32) -> (u32, u32)) -> [u16; 8] {
    let pts: [(f32, f32); 4] = core::array::from_fn(|k| {
        let (x, y) = f(q[2 * k] as u32, q[2 * k + 1] as u32);
        (x as f32, y as f32)
    });
    let o = crate::math::resize::order_corners(pts);
    core::array::from_fn(|i| if i % 2 == 0 { o[i / 2].0 as u16 } else { o[i / 2].1 as u16 })
}

// ---- presets ---------------------------------------------------------------------------

pub struct Preset {
    pub name: &'static str,
    pub set: fn(&mut Edits),
}

/// Set the look (keeping the framing, and an old print's fixes) to defaults, then the
/// preset's values.
fn base(e: &mut Edits) {
    *e = Edits { turns: e.turns, flip: e.flip, straighten: e.straighten, crop: e.crop, page: e.page, dust: e.dust, faded: e.faded, noise: e.noise, blur: e.blur, focus: e.focus, ..Edits::default() };
}

pub const PRESETS: [Preset; 12] = [
    Preset { name: "Original", set: |e| base(e) },
    Preset { name: "Vivid", set: |e| { base(e); e.contrast = 20; e.vibrance = 45; e.saturation = 8; e.clarity = 15; } },
    Preset { name: "Warm sun", set: |e| { base(e); e.temperature = 32; e.tint = 6; e.vibrance = 18; e.highlights = -15; e.shadows = 10; } },
    Preset { name: "Cool", set: |e| { base(e); e.temperature = -28; e.contrast = 10; e.vibrance = 10; } },
    Preset { name: "Soft portrait", set: |e| { base(e); e.contrast = -10; e.clarity = -25; e.shadows = 20; e.highlights = -10; e.vibrance = 8; e.temperature = 8; } },
    Preset { name: "Dramatic", set: |e| { base(e); e.contrast = 35; e.highlights = -45; e.shadows = 30; e.whites = 15; e.blacks = -20; e.clarity = 45; e.vibrance = 10; e.vignette = -35; } },
    Preset { name: "Matte", set: |e| { base(e); e.fade = 35; e.contrast = -12; e.saturation = -15; e.highlights = -10; } },
    Preset { name: "Vintage", set: |e| { base(e); e.fade = 28; e.temperature = 25; e.tint = 8; e.saturation = -30; e.contrast = -8; e.vignette = -25; } },
    Preset { name: "Faded film", set: |e| { base(e); e.fade = 40; e.saturation = -20; e.temperature = 10; e.shadows = 15; e.highlights = -15; } },
    Preset { name: "Bright & airy", set: |e| { base(e); e.exposure = 18; e.highlights = -25; e.shadows = 35; e.contrast = -15; e.vibrance = 10; e.temperature = -5; } },
    Preset { name: "Black & white", set: |e| { base(e); e.bw = true; e.contrast = 15; e.clarity = 15; } },
    Preset { name: "B&W punchy", set: |e| { base(e); e.bw = true; e.contrast = 45; e.blacks = -25; e.whites = 20; e.clarity = 30; e.vignette = -20; } },
];

pub fn apply_preset(e: &mut Edits, i: usize) {
    (PRESETS[i].set)(e);
    e.preset = i as u8;
}

// ---- geometry ----------------------------------------------------------------------------

/// Size of the image after rotating.
pub fn turned_size(w: usize, h: usize, turns: u8) -> (usize, usize) {
    if turns % 2 == 1 {
        (h, w)
    } else {
        (w, h)
    }
}

/// Rotate + mirror (no crop, no color).
pub fn orient(src: &Image, turns: u8, flip: bool) -> Image {
    if turns == 0 && !flip {
        return Image { w: src.w, h: src.h, px: src.px.clone(), opaque: src.opaque };
    }
    let (w, h) = turned_size(src.w, src.h, turns);
    let mut px = vec![0u32; w * h];
    for y in 0..h {
        for x in 0..w {
            let dx = if flip { w - 1 - x } else { x };
            // (dx, y) in the rotated image -> source coordinates.
            let (sx, sy) = match turns % 4 {
                0 => (dx, y),
                1 => (y, src.h - 1 - dx),
                2 => (src.w - 1 - dx, src.h - 1 - y),
                _ => (src.w - 1 - y, dx),
            };
            px[y * w + x] = src.px[sy * src.w + sx];
        }
    }
    Image { w, h, px, opaque: src.opaque }
}

/// A small turn's sine and cosine, and how far straightening zooms in (the largest
/// same-shaped rectangle inside the turned picture, as a part of it).
fn straighten_parts(tenths: i32, w: usize, h: usize) -> (f32, f32, f32) {
    let a = tenths as f32 / 10.0 * core::f32::consts::PI / 180.0;
    let (s, c) = (libm::sinf(a), libm::cosf(a));
    let (w, h) = (w as f32, h as f32);
    let (sa, ca) = (s.abs(), c.abs());
    (s, c, (w / (w * ca + h * sa)).min(h / (w * sa + h * ca)))
}

/// A page's corners in pixels of a picture `w` by `h`.
fn page_corners(q: [u16; 8], w: usize, h: usize) -> [(f32, f32); 4] {
    core::array::from_fn(|k| (q[2 * k] as f32 / FULL as f32 * w as f32, q[2 * k + 1] as f32 / FULL as f32 * h as f32))
}

/// How big the page with these corners in a picture `w` by `h` is, flattened (pixels): its
/// true shape as the camera saw it (`math::resize::page_aspect`), as big as its longer sides.
fn page_pixels(q: [u16; 8], w: usize, h: usize) -> (usize, usize) {
    use crate::math::resize::{page_aspect, page_size};
    let c = page_corners(q, w, h);
    let (sw, sh) = page_size(c);
    let (pw, ph) = match page_aspect(c, w as f32, h as f32) {
        Some(a) => {
            let ph = sh.max(sw / a);
            (ph * a, ph)
        }
        None => (sw, sh),
    };
    ((libm::roundf(pw) as usize).max(2), (libm::roundf(ph) as usize).max(2))
}

/// The map from the flattened page (parts of it across and down) to the turned picture
/// (parts of it): the homography taking the unit square to the corners.
fn page_map(q: [u16; 8]) -> Option<crate::math::resize::Homography> {
    let c = page_corners(q, 1, 1);
    crate::math::resize::Homography::from_points([(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)], c.map(|p| (p.0 as f64, p.1 as f64)))
}

/// Size of the picture after turning and flattening a page (before straightening and
/// cropping), for a photo `w` by `h`.
pub fn framed_size(e: &Edits, w: usize, h: usize) -> (usize, usize) {
    let (tw, th) = turned_size(w, h, e.turns);
    match e.page {
        Some(q) => page_pixels(q, tw, th),
        None => (tw, th),
    }
}

/// The edits' framing worked out once, to take many points of the edited picture back to
/// the photo as it was.
pub struct Frame {
    crop: Crop,
    straighten: Option<(f32, f32, f32, f32, f32)>,
    page: Option<crate::math::resize::Homography>,
    flip: bool,
    turns: u8,
}

impl Frame {
    pub fn new(e: &Edits, w: usize, h: usize) -> Frame {
        let (fw, fh) = framed_size(e, w, h);
        let straighten = (e.straighten != 0).then(|| {
            let (s, c, scale) = straighten_parts(e.straighten, fw, fh);
            (s, c, scale, fw as f32, fh as f32)
        });
        Frame { crop: e.crop, straighten, page: e.page.and_then(page_map), flip: e.flip, turns: e.turns }
    }

    /// Where a point of the edited picture (parts of its width and height) is in the photo
    /// as it was (parts of its width and height).
    pub fn to_source(&self, u: f32, v: f32) -> (f32, f32) {
        let full = FULL as f32;
        let (u, v) = ((self.crop.x as f32 + u * self.crop.w as f32) / full, (self.crop.y as f32 + v * self.crop.h as f32) / full);
        let (u, v) = match self.straighten {
            Some((s, c, scale, fw, fh)) => {
                let (dx, dy) = ((u - 0.5) * fw * scale, (v - 0.5) * fh * scale);
                ((c * dx + s * dy) / fw + 0.5, (-s * dx + c * dy) / fh + 0.5)
            }
            None => (u, v),
        };
        let (u, v) = match &self.page {
            Some(h) => {
                let (x, y) = h.map(u as f64, v as f64);
                (x as f32, y as f32)
            }
            None => (u, v),
        };
        let u = if self.flip { 1.0 - u } else { u };
        match self.turns % 4 {
            0 => (u, v),
            1 => (v, 1.0 - u),
            2 => (1.0 - u, 1.0 - v),
            _ => (1.0 - v, u),
        }
    }

    /// Whether the map is the same shape everywhere (no perspective): three points then
    /// give every other.
    pub fn affine(&self) -> bool {
        self.page.is_none()
    }
}

/// Where a point of the edited picture (parts of its width and height, after turning,
/// flattening, straightening and cropping) is in the photo as it was, `w` by `h` (parts of
/// those).
pub fn to_source(e: &Edits, w: usize, h: usize, u: f32, v: f32) -> (f32, f32) {
    Frame::new(e, w, h).to_source(u, v)
}

/// How many of the photo's own pixels one pixel of the edited picture is, across, when the
/// edited picture is shown `shown_w` wide.
pub fn source_per_shown(e: &Edits, w: usize, h: usize, shown_w: usize) -> f32 {
    let (fw, fh) = framed_size(e, w, h);
    let scale = if e.straighten != 0 { straighten_parts(e.straighten, fw, fh).2 } else { 1.0 };
    e.crop.w as f32 / FULL as f32 * fw as f32 * scale / shown_w.max(1) as f32
}

/// Rotate by a small angle (tenths of a degree) and zoom in just enough that no empty
/// corners show. The size stays the same. (Sampled with the cubic: sharper than blending
/// the four nearest pixels.)
pub fn straighten(src: &Image, tenths: i32) -> Image {
    if tenths == 0 || src.w < 2 || src.h < 2 {
        return Image { w: src.w, h: src.h, px: src.px.clone(), opaque: src.opaque };
    }
    let (s, c, scale) = straighten_parts(tenths, src.w, src.h);
    let (w, h) = (src.w as f32, src.h as f32);
    let (cx, cy) = ((w - 1.0) / 2.0, (h - 1.0) / 2.0);
    let px = crate::math::resize::warp(&src.px, src.w, src.h, src.w, src.h, &|x, y| {
        let (dx, dy) = ((x - cx) * scale, (y - cy) * scale);
        (c * dx + s * dy + cx, -s * dx + c * dy + cy)
    });
    Image { w: src.w, h: src.h, px, opaque: src.opaque }
}

/// A page photographed at an angle, seen square on: the part of the (turned) picture inside
/// its corners, warped to a rectangle as big as its longer sides.
pub fn flatten(src: &Image, q: [u16; 8]) -> Image {
    let (pw, ph) = page_pixels(q, src.w, src.h);
    let c = page_corners(q, src.w, src.h);
    let rect = [(0.0, 0.0), (pw as f64, 0.0), (pw as f64, ph as f64), (0.0, ph as f64)];
    let Some(h) = crate::math::resize::Homography::from_points(rect, c.map(|p| (p.0 as f64, p.1 as f64))) else {
        return Image { w: src.w, h: src.h, px: src.px.clone(), opaque: src.opaque };
    };
    let px = crate::math::resize::warp(&src.px, src.w, src.h, pw, ph, &|x, y| {
        let (u, v) = h.map(x as f64 + 0.5, y as f64 + 0.5);
        (u as f32 - 0.5, v as f32 - 0.5)
    });
    Image { w: pw, h: ph, px, opaque: src.opaque }
}

/// Crop rectangle in pixels for an image of size (w, h).
pub fn crop_pixels(c: Crop, w: usize, h: usize) -> (usize, usize, usize, usize) {
    let x = (c.x as usize * w / FULL as usize).min(w - 1);
    let y = (c.y as usize * h / FULL as usize).min(h - 1);
    let cw = ((c.w as usize * w + FULL as usize / 2) / FULL as usize).clamp(1, w - x);
    let ch = ((c.h as usize * h + FULL as usize / 2) / FULL as usize).clamp(1, h - y);
    (x, y, cw, ch)
}

pub fn crop(src: Image, c: Crop) -> Image {
    if c == Crop::ALL {
        return src;
    }
    let (x, y, w, h) = crop_pixels(c, src.w, src.h);
    let mut px = Vec::with_capacity(w * h);
    for row in y..y + h {
        px.extend_from_slice(&src.px[row * src.w + x..row * src.w + x + w]);
    }
    Image { w, h, px, opaque: src.opaque }
}

/// Rotate, mirror, flatten a page, straighten and (unless `with_crop` is false) crop.
pub fn geometry(src: &Image, e: &Edits, with_crop: bool) -> Image {
    let turned = orient(src, e.turns, e.flip);
    let flat = match e.page {
        Some(q) => flatten(&turned, q),
        None => turned,
    };
    let img = straighten(&flat, e.straighten);
    if with_crop {
        crop(img, e.crop)
    } else {
        img
    }
}

// ---- light and color ------------------------------------------------------------------------

/// sRGB value -> linear light (0..=4095), and back (`math::colour`'s tables).
static TO_LINEAR: Lazy<[u16; 256]> = Lazy::new(crate::math::colour::linear_table_12);
static TO_SRGB: Lazy<[u8; 4096]> = Lazy::new(crate::math::colour::srgb_table_12);

/// The temperature slider's reach: 160 mireds (even steps of mireds, as the eye judges a
/// light's colour) each way from daylight, 6504 K: a photo made to look lit by 3190 K at
/// +100, and one taken in 3190 K light (a lamp's) put right at -100.
const MIREDS: f32 = 160.0;

/// White balance: each channel's gain (linear light) for the temperature and tint sliders.
/// Warmer makes the photo look lit by a warmer light; cooler takes a warmer light's colour
/// out (the one undoes the other exactly). Positive tint goes towards magenta.
pub fn wb_gains(temperature: i32, tint: i32) -> [f32; 3] {
    use crate::math::colour::{gains, luminance};
    let t = temperature as f32 / 100.0;
    let k = 1e6 / (1e6 / 6504.0 + t.abs() * MIREDS);
    let gt = if t >= 0.0 { gains((6504.0, 0.0), (k, 0.0)) } else { gains((k, 0.0), (6504.0, 0.0)) };
    let gm = gains((6504.0, 0.0), (6504.0, -(tint as f32) / 100.0 * 0.02));
    let g = [gt[0] * gm[0], gt[1] * gm[1], gt[2] * gm[2]];
    let y = luminance(g).max(1e-6);
    g.map(|v| v / y)
}

/// White balance worked out from the photo: the temperature and tint that make the light it
/// was taken in look white (`math::colour::light_in`, the "shades of grey" estimate).
pub fn auto_white(img: &Image) -> (i32, i32) {
    use crate::math::colour::{light_in, temperature_of, white};
    let e = light_in(&img.px);
    // The light's colour, and the sliders that take it out.
    let base = white(6504.0, 0.0);
    let (k, duv) = temperature_of([e[0] * base[0], e[1] * base[1], e[2] * base[2]]);
    let t = libm::roundf((1e6 / 6504.0 - 1e6 / k) / MIREDS * 100.0).clamp(-100.0, 100.0) as i32;
    let m = libm::roundf(duv / 0.02 * 100.0).clamp(-100.0, 100.0) as i32;
    kprintln!("editor: auto white balance: the light looks {:.0} K, Duv {:+.4} -> temperature {} tint {}", k, duv, t, m);
    (t, m)
}

/// Three 256-entry tables (red, green, blue) doing exposure, white balance, the tone curve
/// and fade in one lookup per channel.
fn tone_tables(e: &Edits) -> [[u8; 256]; 3] {
    let ev = e.exposure as f32 / 100.0 * 2.0; // up to ±2 stops
    let gain = libm::powf(2.0, ev);
    // White balance: each channel scaled so the photo looks lit by the sliders' light.
    let wb = wb_gains(e.temperature, e.tint);
    let gains = [gain * wb[0], gain * wb[1], gain * wb[2]];
    // Tone curve on 0..1 values.
    let (c, hi, sh, wh, bl, fade) = (
        e.contrast as f32 / 100.0,
        e.highlights as f32 / 100.0,
        e.shadows as f32 / 100.0,
        e.whites as f32 / 100.0,
        e.blacks as f32 / 100.0,
        e.fade as f32 / 100.0,
    );
    let mut curve = [0u8; 256];
    for (v, o) in curve.iter_mut().enumerate() {
        let x = v as f32 / 255.0;
        let inv = 1.0 - x;
        // Each control works mostly on its own part of the range.
        let mut y = x
            + 0.30 * sh * 6.75 * x * inv * inv
            + 0.30 * hi * 6.75 * x * x * inv
            + 0.18 * bl * inv * inv * inv * inv
            + 0.18 * wh * x * x * x * x;
        y = y.clamp(0.0, 1.0);
        // Contrast: an S-curve around the middle (or a flatter one).
        let s = y * y * (3.0 - 2.0 * y);
        y += c * (s - y) * 1.1;
        y = y.clamp(0.0, 1.0);
        // Fade: lift the blacks.
        y = fade * 0.22 + y * (1.0 - fade * 0.22);
        *o = (y * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
    }
    let lin = &*TO_LINEAR;
    let srgb = &*TO_SRGB;
    let mut out = [[0u8; 256]; 3];
    for ch in 0..3 {
        for v in 0..256 {
            let mut l = lin[v] as f32 * gains[ch];
            // A soft shoulder instead of hard clipping when brightening.
            if l > 3276.0 {
                let over = l - 3276.0;
                l = 3276.0 + over / (1.0 + over / 819.0);
            }
            let s = srgb[(l as usize).min(4095)];
            out[ch][v] = curve[s as usize];
        }
    }
    out
}

#[inline]
fn luma(r: i32, g: i32, b: i32) -> i32 {
    (54 * r + 183 * g + 19 * b) >> 8
}

fn luminance(img: &Image) -> Vec<u8> {
    img.px.iter().map(|&p| luma(((p >> 16) & 0xFF) as i32, ((p >> 8) & 0xFF) as i32, (p & 0xFF) as i32) as u8).collect()
}

/// The Gaussian a box blur of radius `r` done twice each way comes to (what clarity and
/// sharpening were tuned with).
fn twice_box(r: usize) -> f32 {
    let w = (2 * r + 1) as f32;
    libm::sqrtf((w * w - 1.0) / 6.0)
}

/// What clarity and sharpening need from a picture: its brightness, and blurred versions
/// of it (computed once per framing, reused while sliders move).
pub struct Detail {
    lum: Vec<u8>,
    wide: Vec<u8>,
    fine: Vec<u8>,
}

impl Detail {
    pub fn of(img: &Image) -> Detail {
        Self::with_reach(img, img.w.max(img.h) / 70)
    }

    /// With clarity reaching `reach` pixels (a part of a picture zoomed in on reaches as far
    /// as it would on the whole of it).
    pub fn with_reach(img: &Image, reach: usize) -> Detail {
        let lum = luminance(img);
        let r = reach.clamp(3, 120);
        let wide = crate::math::blur::gauss_u8(&lum, img.w, img.h, twice_box(r));
        let fine = crate::math::blur::gauss_u8(&lum, img.w, img.h, twice_box(1));
        Detail { lum, wide, fine }
    }
}

/// Where a picture being edited lies in the whole edited picture: its pixel (x, y) is
/// (x + ox) / w across the whole and (y + oy) / h down (the whole `w` by `h` of its pixels).
/// For a part zoomed in on, effects that spread (glow, background blur) spread as far as on
/// the whole, and the focus stays where it was put.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub w: f32,
    pub h: f32,
    pub ox: f32,
    pub oy: f32,
}

impl View {
    pub fn whole(img: &Image) -> View {
        View { w: img.w as f32, h: img.h as f32, ox: 0.0, oy: 0.0 }
    }
}

/// Glow and background blur, in place (before light and colour: they're light spreading, as
/// in a lens). The background blur grows from nothing a sixth of the picture's length from
/// the focus to all of it at five twelfths; the glow is what's lighter than the middle,
/// blurred and screened over (as light blooms in a soft lens).
pub fn soften(img: &mut Image, e: &Edits, view: View) {
    if (e.glow == 0 && e.blur == 0) || img.w < 2 || img.h < 2 {
        return;
    }
    use crate::math::blur::gauss_argb;
    let long = view.w.max(view.h);
    let (w, h) = (img.w, img.h);
    if e.blur > 0 {
        let mut soft = img.px.clone();
        gauss_argb(&mut soft, w, h, e.blur as f32 / 100.0 * 0.012 * long);
        let (fx, fy) = (e.focus.0 as f32 / FULL as f32 * view.w - view.ox, e.focus.1 as f32 / FULL as f32 * view.h - view.oy);
        let (r0, r1) = (long / 6.0, long * 5.0 / 12.0);
        for y in 0..h {
            let dy = y as f32 + 0.5 - fy;
            for x in 0..w {
                let dx = x as f32 + 0.5 - fx;
                let t = ((libm::sqrtf(dx * dx + dy * dy) - r0) / (r1 - r0)).clamp(0.0, 1.0);
                let m = (t * t * (3.0 - 2.0 * t) * 255.0) as u32;
                if m > 0 {
                    let i = y * w + x;
                    img.px[i] = crate::gfx::mix(img.px[i], soft[i], m) | (img.px[i] & 0xFF00_0000);
                }
            }
        }
    }
    if e.glow > 0 {
        // Only what's lighter than the middle glows: that light, blurred, screened over.
        let bright = |v: u32| (v.saturating_sub(128) * 2).min(255);
        let mut g: Vec<u32> = img.px.iter().map(|&p| 0xFF00_0000 | bright((p >> 16) & 255) << 16 | bright((p >> 8) & 255) << 8 | bright(p & 255)).collect();
        gauss_argb(&mut g, w, h, 0.015 * long);
        let k = (e.glow * 205 / 100) as u32; // up to 0.8 (of 256)
        for (p, &q) in img.px.iter_mut().zip(&g) {
            let mut out = *p & 0xFF00_0000;
            for sh in [16u32, 8, 0] {
                let (a, b) = ((*p >> sh) & 255, (q >> sh) & 255);
                let lift = b * k / 256;
                out |= (a + (255 - a) * lift / 255).min(255) << sh;
            }
            *p = out;
        }
    }
}

/// Light, color and effects, in place. `detail` (from the same image before this call) is
/// needed for clarity and sharpening; without it they're skipped.
pub fn render(img: &mut Image, e: &Edits, detail: Option<&Detail>) {
    render_part(img, e, detail, None);
}

/// The same for part of a picture: faded colours are worked out from the whole picture's
/// counts, `whole` (else zooming in would change them).
pub fn render_part(img: &mut Image, e: &Edits, detail: Option<&Detail>, whole: Option<&[[u32; 256]; 4]>) {
    if !e.has_tone() {
        return;
    }
    let mut lut = tone_tables(e);
    if e.faded {
        // Each colour through its own stretch first.
        let fix = crate::retouch::faded_tables(&whole.copied().unwrap_or_else(|| histogram(img))[..3]);
        for c in 0..3 {
            let t = lut[c];
            for v in 0..256 {
                lut[c][v] = t[fix[c][v] as usize];
            }
        }
    }
    let clarity = e.clarity * 140 / 100; // -140..140 (/100)
    let sharp = e.sharpen * 200 / 100; // 0..200 (/100)
    let local = detail.filter(|d| d.lum.len() == img.px.len() && (clarity != 0 || sharp != 0));
    let sat = e.saturation;
    let vib = e.vibrance;
    // Vignette: per-column and per-row parts of the distance from the middle.
    let vig = e.vignette;
    let (w, h) = (img.w, img.h);
    let dist = |i: usize, n: usize| -> u32 {
        let d = (i as i64 * 2 - (n as i64 - 1)).unsigned_abs() as u64 * 1024 / n.max(1) as u64; // 0..1024
        (d * d / 1024) as u32 // squared, 0..1024
    };
    let col: Vec<u32> = if vig != 0 { (0..w).map(|x| dist(x, w)).collect() } else { Vec::new() };
    for y in 0..h {
        let row_d = if vig != 0 { dist(y, h) } else { 0 };
        for x in 0..w {
            let i = y * w + x;
            let p = img.px[i];
            let a = p & 0xFF00_0000;
            let mut r = lut[0][((p >> 16) & 0xFF) as usize] as i32;
            let mut g = lut[1][((p >> 8) & 0xFF) as usize] as i32;
            let mut b = lut[2][(p & 0xFF) as usize] as i32;
            if let Some(d) = local {
                let l = d.lum[i] as i32;
                let mut delta = 0;
                if clarity != 0 {
                    // Mostly in the mid-tones.
                    let m = 255 - ((l - 128).abs() * 2).min(255);
                    delta += (l - d.wide[i] as i32) * clarity * m / (100 * 255);
                }
                if sharp != 0 {
                    delta += (l - d.fine[i] as i32) * sharp / 100;
                }
                r += delta;
                g += delta;
                b += delta;
            }
            if sat != 0 || vib != 0 {
                let y0 = luma(r, g, b);
                let mx = r.max(g).max(b);
                let mn = r.min(g).min(b);
                let s = (mx - mn).clamp(0, 255);
                // Vibrance boosts dull colors most and leaves strong ones alone.
                let f = 100 + sat + vib * (255 - s) / 255;
                let f = f.max(0);
                r = y0 + (r - y0) * f / 100;
                g = y0 + (g - y0) * f / 100;
                b = y0 + (b - y0) * f / 100;
            }
            if e.bw {
                let y0 = luma(r.clamp(0, 255), g.clamp(0, 255), b.clamp(0, 255));
                r = y0;
                g = y0;
                b = y0;
            }
            if vig != 0 {
                let d2 = (col[x] + row_d) as i32; // 0..2048
                // Smooth: starts a third of the way out, strongest in the corners.
                let m = ((d2 - 500).max(0) * 256 / 1548).min(256);
                let m = m * m / 256;
                let f = 256 + vig * m * 7 / 1000; // ±~180/256
                r = r * f / 256;
                g = g * f / 256;
                b = b * f / 256;
            }
            img.px[i] = a | (r.clamp(0, 255) as u32) << 16 | (g.clamp(0, 255) as u32) << 8 | b.clamp(0, 255) as u32;
        }
    }
}

/// Light and color without clarity or sharpening (small previews, thumbnails).
pub fn color(img: &mut Image, e: &Edits) {
    render(img, e, None);
}

/// Dust taken out and spots covered, on the photo as it was (in place).
pub fn retouch(img: &mut Image, e: &Edits, spots: &[Spot]) {
    if e.dust {
        let n = crate::retouch::dust_counted(&mut img.px, img.w, img.h);
        kprintln!("editor: {} specks of dust or hairs filled in {}x{} (left alone: {} too big, {} in crowds, {} part of something)", n.filled, img.w, img.h, n.too_big, n.crowded, n.joined);
    }
    crate::retouch::heal_all(&mut img.px, img.w, img.h, spots);
    if e.noise > 0 {
        let s = crate::retouch::denoise(&mut img.px, img.w, img.h, e.noise);
        kprintln!("editor: noise taken out of {}x{} at {} (its spread {:.1} in brightness, {:.1} and {:.1} in colour)", img.w, img.h, e.noise, s[0], s[1], s[2]);
    }
}

/// Apply every edit (to the photo given, which is used up).
pub fn apply(mut src: Image, e: &Edits, spots: &[Spot]) -> Image {
    retouch(&mut src, e, spots);
    // (Turned, mirrored or straightened onto a new picture; only cropped, the same one.)
    let mut img = if e.turns == 0 && !e.flip && e.straighten == 0 && e.page.is_none() { crop(src, e.crop) } else { geometry(&src, e, true) };
    let view = View::whole(&img);
    soften(&mut img, e, view);
    let detail = if e.clarity != 0 || e.sharpen != 0 { Some(Detail::of(&img)) } else { None };
    render(&mut img, e, detail.as_ref());
    img
}

// ---- auto and histogram ---------------------------------------------------------------------

/// Brightness and color counts (red, green, blue, brightness), 256 bins each.
pub fn histogram(img: &Image) -> [[u32; 256]; 4] {
    let mut h = [[0u32; 256]; 4];
    let step = (img.px.len() / 300_000).max(1);
    for &p in img.px.iter().step_by(step) {
        let (r, g, b) = (((p >> 16) & 0xFF) as usize, ((p >> 8) & 0xFF) as usize, (p & 0xFF) as usize);
        h[0][r] += 1;
        h[1][g] += 1;
        h[2][b] += 1;
        h[3][luma(r as i32, g as i32, b as i32) as usize] += 1;
    }
    h
}

/// Lightroom-style Auto: settings for exposure, contrast, highlights, shadows, whites,
/// blacks, white balance, vibrance and saturation, worked out from the picture (with its
/// framing applied). Effects and framing are kept.
pub fn auto(img: &Image, e: &Edits) -> Edits {
    let hist = histogram(img);
    let total: u32 = hist[3].iter().sum::<u32>().max(1);
    let pct = |frac: u32| -> i32 {
        let target = (total as u64 * frac as u64 / 1000) as u32;
        let mut acc = 0;
        for (v, &c) in hist[3].iter().enumerate() {
            acc += c;
            if acc >= target {
                return v as i32;
            }
        }
        255
    };
    let (lo, mid, hi) = (pct(5), pct(500), pct(995));
    let bright = hist[3][235..].iter().sum::<u32>() * 100 / total; // % near white
    let lin = &*TO_LINEAR;
    // Exposure: bring the middle brightness to about 46% grey.
    let target = 118usize;
    let ev = libm::log2f(lin[target] as f32 / (lin[mid.clamp(1, 254) as usize] as f32).max(1.0));
    let exposure = ((ev / 2.0 * 100.0) as i32).clamp(-60, 70);
    // Where the darkest/brightest end up after that exposure (roughly).
    let shift = |v: i32| -> i32 {
        let l = lin[v.clamp(0, 255) as usize] as f32 * libm::powf(2.0, exposure as f32 / 50.0);
        TO_SRGB[(l as usize).min(4095)] as i32
    };
    let (lo2, hi2) = (shift(lo), shift(hi));
    let whites = ((248 - hi2) * 100 / 46).clamp(-40, 50);
    let blacks = (-(lo2 - 8) * 100 / 46).clamp(-50, 30);
    let span = hi2 - lo2;
    let contrast = ((210 - span) / 3).clamp(-15, 25);
    let shadows = if mid < 90 { 30 } else if mid < 120 { 15 } else { 5 };
    let highlights = if bright > 8 { -45 } else if bright > 3 { -25 } else { -10 };
    // White balance is left as it is (a sunset should stay warm), like Lightroom's Auto.
    let (temperature, tint) = (e.temperature, e.tint);
    kprintln!("editor: auto: mid {} lo {} hi {} -> exposure {} contrast {} hi {} sh {} wh {} bl {} temp {} tint {}", mid, lo, hi, exposure, contrast, highlights, shadows, whites, blacks, temperature, tint);
    Edits {
        exposure,
        contrast,
        highlights,
        shadows,
        whites,
        blacks,
        temperature,
        tint,
        vibrance: 25,
        saturation: 5,
        preset: 0,
        ..*e
    }
}

/// Encode as JPEG (transparent areas become white).
pub fn encode_jpeg(img: &mut Image, quality: u8) -> Result<Vec<u8>, &'static str> {
    if img.w > 65_535 || img.h > 65_535 {
        return Err("Image too large to save");
    }
    if !img.opaque {
        for p in img.px.iter_mut() {
            let a = *p >> 24;
            if a < 255 {
                *p = crate::gfx::mix(0xFF_FFFF, *p & 0xFF_FFFF, a) | 0xFF00_0000;
            }
        }
        img.opaque = true;
    }
    // Pixels are 0xAARRGGBB in memory = B, G, R, A bytes.
    let bytes = unsafe { core::slice::from_raw_parts(img.px.as_ptr() as *const u8, img.px.len() * 4) };
    let mut out = Vec::new();
    let enc = jpeg_encoder::Encoder::new(&mut out, quality);
    enc.encode(bytes, img.w as u16, img.h as u16, jpeg_encoder::ColorType::Bgra).map_err(|_| "Couldn't encode the photo")?;
    Ok(out)
}
