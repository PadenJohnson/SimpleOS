//! The photo editor screen (inside the Photos window), laid out like Lightroom: the photo on
//! the left, and on the right a histogram, an Auto button and tabs for Light, Color,
//! Effects, Presets, Crop and Fix (spots painted over and covered; an old print's dust and
//! faded colours).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::Ordering::Relaxed;

use crate::edit::{self, Crop, Detail, Edits, Spot, FULL, PRESETS};
use crate::gfx::{rgb, text_width, Canvas, Rect, Size};
use crate::image::Image;
use crate::interrupts::{HZ, TICKS};

const HEADER_H: i32 = 48;
const PANEL_W: i32 = 330;
const TAB_H: i32 = 38;
const HIST_H: i32 = 86;
const SLIDER_STEP: i32 = 58;

const BG: u32 = rgb(24, 26, 30);
const BAR: u32 = rgb(38, 41, 48);
const PANEL: u32 = rgb(32, 35, 41);
const TEXT: u32 = rgb(230, 232, 236);
const TEXT_DIM: u32 = rgb(150, 156, 166);
const BTN: u32 = rgb(60, 64, 74);
const DISABLED: u32 = rgb(44, 47, 54);
const TRACK: u32 = rgb(70, 75, 86);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Light,
    Color,
    Effects,
    Presets,
    Crop,
    Fix,
}

const TABS: [(Tab, &str); 6] = [(Tab::Light, "Light"), (Tab::Color, "Color"), (Tab::Effects, "Effects"), (Tab::Presets, "Presets"), (Tab::Crop, "Crop"), (Tab::Fix, "Fix")];

/// The brush's size to start with (1 to 100).
const BRUSH: i32 = 30;

/// A slider and the edit it changes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Field {
    Exposure,
    Contrast,
    Highlights,
    Shadows,
    Whites,
    Blacks,
    Temperature,
    Tint,
    Vibrance,
    Saturation,
    Clarity,
    Vignette,
    Sharpen,
    Fade,
    Noise,
    Glow,
    Blur,
    Straighten,
    /// Not an edit: how wide the Fix tab's brush is.
    Brush,
}

impl Field {
    fn name(self) -> &'static str {
        match self {
            Field::Exposure => "Exposure",
            Field::Contrast => "Contrast",
            Field::Highlights => "Highlights",
            Field::Shadows => "Shadows",
            Field::Whites => "Whites",
            Field::Blacks => "Blacks",
            Field::Temperature => "Temperature",
            Field::Tint => "Tint",
            Field::Vibrance => "Vibrance",
            Field::Saturation => "Saturation",
            Field::Clarity => "Clarity",
            Field::Vignette => "Vignette",
            Field::Sharpen => "Sharpen",
            Field::Fade => "Fade",
            Field::Noise => "Noise reduction",
            Field::Glow => "Glow",
            Field::Blur => "Background blur",
            Field::Straighten => "Straighten",
            Field::Brush => "Brush size",
        }
    }
    fn range(self) -> (i32, i32) {
        match self {
            Field::Sharpen | Field::Fade | Field::Noise | Field::Glow | Field::Blur => (0, 100),
            Field::Brush => (1, 100),
            Field::Straighten => (-450, 450),
            _ => (-100, 100),
        }
    }
    fn get(self, e: &Edits) -> i32 {
        match self {
            Field::Exposure => e.exposure,
            Field::Contrast => e.contrast,
            Field::Highlights => e.highlights,
            Field::Shadows => e.shadows,
            Field::Whites => e.whites,
            Field::Blacks => e.blacks,
            Field::Temperature => e.temperature,
            Field::Tint => e.tint,
            Field::Vibrance => e.vibrance,
            Field::Saturation => e.saturation,
            Field::Clarity => e.clarity,
            Field::Vignette => e.vignette,
            Field::Sharpen => e.sharpen,
            Field::Fade => e.fade,
            Field::Noise => e.noise,
            Field::Glow => e.glow,
            Field::Blur => e.blur,
            Field::Straighten => e.straighten,
            Field::Brush => 0,
        }
    }
    fn set(self, e: &mut Edits, v: i32) {
        let (lo, hi) = self.range();
        let v = v.clamp(lo, hi);
        match self {
            Field::Exposure => e.exposure = v,
            Field::Contrast => e.contrast = v,
            Field::Highlights => e.highlights = v,
            Field::Shadows => e.shadows = v,
            Field::Whites => e.whites = v,
            Field::Blacks => e.blacks = v,
            Field::Temperature => e.temperature = v,
            Field::Tint => e.tint = v,
            Field::Vibrance => e.vibrance = v,
            Field::Saturation => e.saturation = v,
            Field::Clarity => e.clarity = v,
            Field::Vignette => e.vignette = v,
            Field::Sharpen => e.sharpen = v,
            Field::Fade => e.fade = v,
            Field::Noise => e.noise = v,
            Field::Glow => e.glow = v,
            Field::Blur => e.blur = v,
            Field::Straighten => e.straighten = v,
            Field::Brush => {}
        }
    }
    fn show(self, v: i32) -> String {
        match self {
            // Exposure in stops, like a camera: +0.50
            Field::Exposure => {
                let s = v * 2; // hundredths of a stop
                format!("{}{}.{:02}", if s < 0 { "-" } else if s > 0 { "+" } else { "" }, s.abs() / 100, s.abs() % 100)
            }
            Field::Straighten => format!("{}{}.{} deg", if v < 0 { "-" } else { "" }, v.abs() / 10, v.abs() % 10),
            _ if v > 0 && self.range().0 < 0 => format!("+{}", v),
            _ => format!("{}", v),
        }
    }
}

fn fields(t: Tab) -> &'static [Field] {
    match t {
        Tab::Light => &[Field::Exposure, Field::Contrast, Field::Highlights, Field::Shadows, Field::Whites, Field::Blacks],
        Tab::Color => &[Field::Temperature, Field::Tint, Field::Vibrance, Field::Saturation],
        Tab::Effects => &[Field::Clarity, Field::Vignette, Field::Sharpen, Field::Noise, Field::Fade, Field::Glow, Field::Blur],
        Tab::Crop => &[Field::Straighten],
        Tab::Fix => &[Field::Brush],
        Tab::Presets => &[],
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Aspect {
    Free,
    Original,
    Square,
    R4x6,
    R5x7,
    R8x10,
}

impl Aspect {
    const ALL: [Aspect; 6] = [Aspect::Free, Aspect::Original, Aspect::Square, Aspect::R4x6, Aspect::R5x7, Aspect::R8x10];
    fn name(self) -> &'static str {
        match self {
            Aspect::Free => "Free",
            Aspect::Original => "Original",
            Aspect::Square => "Square",
            Aspect::R4x6 => "4 x 6 print",
            Aspect::R5x7 => "5 x 7 print",
            Aspect::R8x10 => "8 x 10 print",
        }
    }
    /// Long side : short side (x1000), or None for free.
    fn ratio(self) -> Option<u32> {
        match self {
            Aspect::Free | Aspect::Original => None,
            Aspect::Square => Some(1000),
            Aspect::R4x6 => Some(1500),
            Aspect::R5x7 => Some(1400),
            Aspect::R8x10 => Some(1250),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SaveChoice {
    Copy,
    Replace,
}

pub enum EditorAction {
    None,
    Redraw,
    Cancel,
    Save(SaveChoice, Edits, Vec<Spot>),
    Revert,
}

#[derive(Clone, Copy)]
enum Drag {
    Slider(Field),
    CropMove { mx: i32, my: i32, start: Crop },
    CropCorner(u8),
    /// A corner of a page being flattened.
    PageCorner(u8),
    /// Painting over a spot (the points are in `stroke`).
    Paint,
    /// Moving the zoomed photo round: where the drag began, and the middle then.
    Pan { mx: i32, my: i32, start: (f32, f32) },
    /// On the corner map.
    Map,
}

/// The framing of the preview: (turns, flip, straighten, crop, showing (0: the edited
/// picture, 1: the crop box, 2: a page's corners), area, the spots' revision, dust taken out,
/// showing the photo as it was, noise taken out, the page flattened).
type GeomKey = (u8, bool, i32, Crop, u8, i32, i32, u32, bool, bool, i32, Option<[u16; 8]>);

/// Glow and background blur as they were worked out: (glow, blur, focus).
type SoftKey = (i32, i32, (u16, u16));

/// The picture with glow and background blur (kept while they stay the same; clarity's
/// detail is worked out again when they change), or the picture itself without them.
fn softened<'a>(soft: &'a mut Option<(SoftKey, Image)>, detail: &mut Option<Detail>, base: &'a Image, e: &Edits, view: edit::View) -> &'a Image {
    if e.glow == 0 && e.blur == 0 {
        if soft.take().is_some() {
            *detail = None;
        }
        return base;
    }
    let key = (e.glow, e.blur, e.focus);
    if soft.as_ref().map(|s| s.0) != Some(key) {
        let mut img = Image { w: base.w, h: base.h, px: base.px.clone(), opaque: base.opaque };
        edit::soften(&mut img, e, view);
        *soft = Some((key, img));
        *detail = None;
    }
    &soft.as_ref().unwrap().1
}

struct Cache {
    geom: GeomKey,
    /// The framed photo at preview size, before light and color, and its counts.
    base: Image,
    base_hist: [[u32; 256]; 4],
    soft: Option<(SoftKey, Image)>,
    detail: Option<Detail>,
    /// What the preview shows: (edits, before) it was made for.
    out_key: (Edits, bool),
    out: Image,
    hist: [[u32; 256]; 4],
}

/// What the zoomed view was made for: the framing, the zoom, the middle (in 100,000ths),
/// and whether it came from the big copy.
type ZoomKey = (GeomKey, u32, (i32, i32), bool);

/// The zoomed view: the part of the photo in the area, before light and colour, and with.
struct ZoomCache {
    key: ZoomKey,
    base: Image,
    soft: Option<(SoftKey, Image)>,
    detail: Option<Detail>,
    out_key: (Edits, bool),
    out: Image,
    /// The whole photo, small, for the corner map.
    map: Image,
}

/// A copy of the photo as the edits start from it: dust taken out and spots covered (kept;
/// spots added since are covered on top), then the noise taken out (kept for the same noise,
/// spots and dust). One for the small copy the editor works on, one for the big copy loaded
/// when zooming in.
struct Stage {
    base: Image,
    healed: Option<Image>,
    upto: usize,
    dust: bool,
    denoised: Option<((i32, u32, bool), Image)>,
}

impl Stage {
    fn new(base: Image) -> Stage {
        Stage { base, healed: None, upto: 0, dust: false, denoised: None }
    }

    /// Spots were taken back: start again.
    fn reset(&mut self) {
        self.healed = None;
        self.denoised = None;
    }

    fn heal(&mut self, dust: bool, spots: &[Spot]) {
        if !dust && spots.is_empty() {
            self.healed = None;
            return;
        }
        if self.healed.is_none() || self.dust != dust || self.upto > spots.len() {
            let mut img = Image { w: self.base.w, h: self.base.h, px: self.base.px.clone(), opaque: self.base.opaque };
            if dust {
                let n = crate::retouch::dust_counted(&mut img.px, img.w, img.h);
                kprintln!("editor: {} specks of dust or hairs filled in {}x{} (left alone: {} too big, {} in crowds, {} part of something)", n.filled, img.w, img.h, n.too_big, n.crowded, n.joined);
            }
            self.healed = Some(img);
            self.upto = 0;
            self.dust = dust;
        }
        let img = self.healed.as_mut().unwrap();
        crate::retouch::heal_all(&mut img.px, img.w, img.h, &spots[self.upto..]);
        self.upto = spots.len();
    }

    /// Dust out and spots covered (what a spot's cover is found on).
    fn healed(&self) -> &Image {
        self.healed.as_ref().unwrap_or(&self.base)
    }

    /// `heal`, then the noise taken out; while `hold` (its slider being dragged) the noise
    /// last taken out is kept, as working it out takes a while.
    fn prepare(&mut self, e: &Edits, spots: &[Spot], rev: u32, hold: bool) {
        self.heal(e.dust, spots);
        let key = (e.noise, rev, e.dust);
        if e.noise <= 0 {
            self.denoised = None;
        } else if (hold && self.denoised.is_some()) || matches!(&self.denoised, Some((k, _)) if *k == key) {
        } else {
            let t0 = TICKS.load(Relaxed);
            let src = self.healed();
            let mut img = Image { w: src.w, h: src.h, px: src.px.clone(), opaque: src.opaque };
            let s = crate::retouch::denoise(&mut img.px, img.w, img.h, e.noise);
            kprintln!("editor: noise taken out of {}x{} at {} in {} ms (its spread {:.1} in brightness, {:.1} and {:.1} in colour)", img.w, img.h, e.noise, (TICKS.load(Relaxed) - t0) * 1000 / HZ, s[0], s[1], s[2]);
            self.denoised = Some((key, img));
        }
    }

    /// The copy as the edits start from (dust out, spots covered, noise out).
    fn source(&self, noise: i32) -> &Image {
        match &self.denoised {
            Some((_, img)) if noise > 0 => img,
            _ => self.healed(),
        }
    }

    /// The noise taken out of what `source` shows.
    fn noise_shown(&self, noise: i32) -> i32 {
        if noise > 0 {
            self.denoised.as_ref().map_or(0, |(k, _)| k.0)
        } else {
            0
        }
    }
}

/// A picture's colour at (x, y) in its pixels, between the four nearest.
fn sample(img: &Image, x: f32, y: f32) -> u32 {
    let x = x.clamp(0.0, (img.w - 1) as f32);
    let y = y.clamp(0.0, (img.h - 1) as f32);
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(img.w - 1), (y0 + 1).min(img.h - 1));
    let (fx, fy) = (((x - x0 as f32) * 256.0) as u32, ((y - y0 as f32) * 256.0) as u32);
    let (a, b, c, d) = (img.px[y0 * img.w + x0], img.px[y0 * img.w + x1], img.px[y1 * img.w + x0], img.px[y1 * img.w + x1]);
    let mut out = 0xFF00_0000;
    for shift in [0u32, 8, 16] {
        let ch = |v: u32| (v >> shift) & 0xFF;
        let top = ch(a) * (256 - fx) + ch(b) * fx;
        let bottom = ch(c) * (256 - fx) + ch(d) * fx;
        out |= ((top * (256 - fy) + bottom * fy) >> 16).min(255) << shift;
    }
    out
}

/// The biggest copy of the photo loaded for zooming in (pixels along its longer side).
pub const DETAIL: usize = 3072;

pub struct Editor {
    pub index: usize,
    pub name: String,
    /// Original full size, for keeping crop shapes exact.
    src_w: usize,
    src_h: usize,
    pub edits: Edits,
    /// Spots painted over, in order (kept beside the edits: they're not a few numbers).
    spots: Vec<Spot>,
    /// Counts every change to the spots (for the preview's cache).
    spots_rev: u32,
    /// The small photo as the edits start from it; and the big copy, once loaded for
    /// zooming in (asked for while `wants_big`; `big_failed` if it couldn't be).
    stage: Stage,
    big: Option<Stage>,
    big_failed: bool,
    /// How big the photo is shown (per cent of fitting the area; 100 fits), where its middle
    /// is (parts of the edited picture across and down), and the view then.
    zoom: u32,
    centre: (f32, f32),
    zoom_cache: Option<ZoomCache>,
    /// Where the pointer last was over the editor (the wheel zooms round it), and Space held
    /// (dragging then moves the photo, even in the Fix tab).
    mouse: (i32, i32),
    space: bool,
    /// Small photo pixels to a screen pixel, as last shown zoomed (under 1: the big copy's
    /// wanted).
    last_small_per_screen: f32,
    /// The editor's place on the screen when last drawn (for keys and the wheel).
    last_r: Rect,
    /// While painting: screen to edited picture (u = a + x b, v = c + y d).
    paint_map: (f32, f32, f32, f32),
    /// Each undo step: the edits, and how many spots there were.
    history: Vec<(Edits, usize)>,
    /// The brush's size (1 to 100), the points painted so far (on the screen), the preview's
    /// place when painting began, and the pointer over the photo (for the brush's circle).
    brush: i32,
    stroke: Vec<(i32, i32)>,
    paint_rect: Rect,
    pointer: Option<(i32, i32)>,
    /// Covers tried for the last spot (offsets on the small photo).
    tried: Vec<(i32, i32)>,
    tab: Tab,
    aspect: Aspect,
    /// Placing a page's corners (parts of the turned photo), before flattening it.
    page_edit: Option<[(f32, f32); 4]>,
    /// What "Level the horizon" found.
    level_note: Option<String>,
    drag: Option<Drag>,
    /// Edits in effect when the current drag started (one undo step per drag).
    drag_start: Option<Edits>,
    cache: Option<Cache>,
    /// Preset previews, for this framing.
    thumbs: Option<(GeomKey, Vec<Image>)>,
    before: bool,
    last_slider: Option<(Field, u64)>,
    dialog: bool,
    can_replace: bool,
    can_save: bool,
    pub has_original: bool,
    ctrl: bool,
}

fn button(c: &mut Canvas, b: Rect, label: &str, color: u32, text: u32) {
    c.round_rect(b.x, b.y, b.w, b.h, 8, color);
    c.text_centered(b.x + b.w / 2, b.y + b.h / 2 - 9, label, Size::Small, true, text);
}

impl Editor {
    /// `photo` is the screen-sized copy; (src_w, src_h) the original size.
    pub fn new(index: usize, name: String, photo: &Image, src_w: usize, src_h: usize, can_save: bool, can_replace: bool, has_original: bool) -> Editor {
        let small = photo.shrink_to_fit(1400, 1400);
        Editor {
            index,
            name,
            src_w: src_w.max(1),
            src_h: src_h.max(1),
            edits: Edits::default(),
            spots: Vec::new(),
            spots_rev: 0,
            stage: Stage::new(small),
            big: None,
            big_failed: false,
            zoom: 100,
            centre: (0.5, 0.5),
            zoom_cache: None,
            mouse: (0, 0),
            space: false,
            last_small_per_screen: 1.0,
            last_r: Rect::new(0, 0, 0, 0),
            paint_map: (0.0, 0.0, 1.0, 1.0),
            history: Vec::new(),
            brush: BRUSH,
            stroke: Vec::new(),
            paint_rect: Rect::new(0, 0, 0, 0),
            pointer: None,
            tried: Vec::new(),
            tab: Tab::Light,
            aspect: Aspect::Free,
            page_edit: None,
            level_note: None,
            drag: None,
            drag_start: None,
            cache: None,
            thumbs: None,
            before: false,
            last_slider: None,
            dialog: false,
            can_replace,
            can_save,
            has_original,
            ctrl: false,
        }
    }

    // ---- layout ----------------------------------------------------------------

    fn cancel_btn(r: Rect) -> Rect {
        Rect::new(r.x + 12, r.y + 8, 96, 32)
    }
    fn save_btn(r: Rect) -> Rect {
        Rect::new(r.x + r.w - 12 - 100, r.y + 8, 100, 32)
    }
    fn reset_btn(r: Rect) -> Rect {
        Rect::new(r.x + r.w - 12 - 100 - 10 - 84, r.y + 8, 84, 32)
    }
    fn undo_btn(r: Rect) -> Rect {
        Rect::new(r.x + r.w - 12 - 100 - 10 - 84 - 10 - 76, r.y + 8, 76, 32)
    }
    fn before_btn(r: Rect) -> Rect {
        Rect::new(r.x + r.w - 12 - 100 - 10 - 84 - 10 - 76 - 10 - 140, r.y + 8, 140, 32)
    }
    fn panel(r: Rect) -> Rect {
        Rect::new(r.x + r.w - PANEL_W, r.y + HEADER_H, PANEL_W, r.h - HEADER_H)
    }
    fn image_area(r: Rect) -> Rect {
        Rect::new(r.x + 20, r.y + HEADER_H + 20, r.w - PANEL_W - 40, r.h - HEADER_H - 40)
    }
    fn hist_box(r: Rect) -> Rect {
        let p = Self::panel(r);
        Rect::new(p.x + 16, p.y + 12, PANEL_W - 32, HIST_H)
    }
    fn auto_btn(r: Rect) -> Rect {
        let h = Self::hist_box(r);
        Rect::new(h.x, h.y + h.h + 10, h.w, 36)
    }
    /// Tab `i`: as wide as its name, and the room left shared out.
    fn tab_rect(r: Rect, i: usize) -> Rect {
        let a = Self::auto_btn(r);
        let p = Self::panel(r);
        let widths = TABS.map(|(_, name)| text_width(name, Size::Small, true));
        let pad = (PANEL_W - widths.iter().sum::<i32>()) / TABS.len() as i32;
        let x = p.x + widths[..i].iter().sum::<i32>() + pad * i as i32;
        let w = if i + 1 == TABS.len() { p.x + PANEL_W - x } else { widths[i] + pad };
        Rect::new(x, a.y + a.h + 12, w, TAB_H)
    }
    fn content_y(r: Rect) -> i32 {
        let t = Self::tab_rect(r, 0);
        t.y + t.h + 14
    }
    /// Where slider `k` of the current tab is; the Crop tab's slider sits below its buttons.
    fn slider_track(&self, r: Rect, k: usize) -> Rect {
        let p = Self::panel(r);
        let top = Self::content_y(r)
            + match self.tab {
                Tab::Crop => 88,
                Tab::Fix => 96,
                _ => 0,
            };
        Rect::new(p.x + 24, top + 30 + k as i32 * SLIDER_STEP, PANEL_W - 48, 6)
    }
    fn bw_btn(&self, r: Rect) -> Rect {
        let t = self.slider_track(r, fields(Tab::Color).len());
        Rect::new(t.x - 8, t.y - 18, t.w + 16, 36)
    }
    /// White balance worked out from the photo.
    fn wb_btn(&self, r: Rect) -> Rect {
        let b = self.bw_btn(r);
        Rect::new(b.x, b.y + 46, b.w, b.h)
    }
    /// The Fix tab's switches: 0 dust and hairs, 1 faded colours.
    fn fix_btn(r: Rect, i: i32) -> Rect {
        let p = Self::panel(r);
        Rect::new(p.x + 16, Self::content_y(r) + 250 + i * 46, PANEL_W - 32, 36)
    }
    /// "Try another cover" for the last spot.
    fn another_btn(r: Rect) -> Rect {
        let p = Self::panel(r);
        Rect::new(p.x + 16, Self::content_y(r) + 172, PANEL_W - 32, 34)
    }
    /// "Straighten a page" (or, with a page flattened, "Adjust the page" and "Undo the
    /// page"; while placing its corners, "Flatten" and "Cancel"): `half` 0 the whole width,
    /// 1 the left half, 2 the right.
    fn page_btn(r: Rect, half: i32) -> Rect {
        let p = Self::panel(r);
        let y = Self::content_y(r) + 352;
        let w = PANEL_W - 32;
        match half {
            0 => Rect::new(p.x + 16, y, w, 36),
            1 => Rect::new(p.x + 16, y, w / 2 - 4, 36),
            _ => Rect::new(p.x + 16 + w / 2 + 4, y, w / 2 - 4, 36),
        }
    }
    /// A point of the edited picture (parts across and down) on the screen, and back.
    fn parts_to_screen(&mut self, r: Rect, u: f32, v: f32) -> (i32, i32) {
        if self.zoomed() {
            let (a, b, c, d) = self.view_map(r);
            (((u - a) / b.max(1e-9)) as i32, ((v - c) / d.max(1e-9)) as i32)
        } else {
            let p = self.preview_rect(r);
            (p.x + (u * p.w as f32) as i32, p.y + (v * p.h as f32) as i32)
        }
    }
    fn screen_to_parts(&mut self, r: Rect, x: i32, y: i32) -> (f32, f32) {
        if self.zoomed() {
            let (a, b, c, d) = self.view_map(r);
            (a + x as f32 * b, c + y as f32 * d)
        } else {
            let p = self.preview_rect(r);
            ((x - p.x) as f32 / p.w.max(1) as f32, (y - p.y) as f32 / p.h.max(1) as f32)
        }
    }
    /// Start placing a page's corners: where they were, or where a page is found in the
    /// photo (lighter than what it lies on), or a little in from the photo's corners.
    fn start_page(&mut self) {
        let corners = match self.edits.page {
            Some(q) => core::array::from_fn(|k| (q[2 * k] as f32 / FULL as f32, q[2 * k + 1] as f32 / FULL as f32)),
            None => {
                let small = edit::orient(&self.stage.base, self.edits.turns, self.edits.flip).shrink_to_fit(480, 480);
                let lum: Vec<u8> = small.px.iter().map(|&p| ((((p >> 16) & 255) * 54 + ((p >> 8) & 255) * 183 + (p & 255) * 19) >> 8) as u8).collect();
                match crate::math::resize::find_page(&lum, small.w, small.h) {
                    Some(c) => {
                        kprintln!("editor: a page found at ({:.0},{:.0}) ({:.0},{:.0}) ({:.0},{:.0}) ({:.0},{:.0}) of {}x{}", c[0].0, c[0].1, c[1].0, c[1].1, c[2].0, c[2].1, c[3].0, c[3].1, small.w, small.h);
                        c.map(|p| (p.0 / small.w as f32, p.1 / small.h as f32))
                    }
                    None => {
                        kprintln!("editor: no page found; corners start a little in");
                        [(0.1, 0.1), (0.9, 0.1), (0.9, 0.9), (0.1, 0.9)]
                    }
                }
            }
        };
        self.page_edit = Some(corners);
    }
    /// Flatten the page whose corners were placed.
    fn finish_page(&mut self) {
        let Some(c) = self.page_edit.take() else { return };
        let c = crate::math::resize::order_corners(c);
        let q: [u16; 8] = core::array::from_fn(|i| {
            let v = if i % 2 == 0 { c[i / 2].0 } else { c[i / 2].1 };
            (v.clamp(0.0, 1.0) * FULL as f32) as u16
        });
        self.aspect = Aspect::Free;
        self.change(|e| {
            e.page = Some(q);
            e.crop = Crop::ALL;
            e.straighten = 0;
        });
        let (w, h) = self.turned();
        kprintln!("editor: page flattened to {}x{}", w, h);
    }
    /// "Level horizon", beside "Straighten a page".
    fn level_btn(r: Rect) -> Rect {
        Self::page_btn(r, 1)
    }
    /// Turn the photo so its horizon is level or its upright edges upright (`math::hough`),
    /// as Straighten would by hand.
    fn level(&mut self) {
        let small = edit::orient(&self.stage.base, self.edits.turns, self.edits.flip).shrink_to_fit(480, 480);
        let lum: Vec<u8> = small.px.iter().map(|&p| ((((p >> 16) & 255) * 54 + ((p >> 8) & 255) * 183 + (p & 255) * 19) >> 8) as u8).collect();
        match crate::math::hough::tilt(&lum, small.w, small.h, 20.0) {
            Some(t) => {
                let tenths = libm::roundf(t.degrees * 10.0).clamp(-450.0, 450.0) as i32;
                self.change(|e| e.straighten = tenths);
                let by = if t.upright { "an upright edge" } else { "the horizon" };
                kprintln!("editor: levelled by {}: {:.2} degrees", by, t.degrees);
                self.level_note = Some(if tenths == 0 { format!("Already level (by {})", by) } else { format!("Levelled by {}: {}.{} degrees", by, tenths.abs() / 10, tenths.abs() % 10) });
            }
            None => {
                kprintln!("editor: nothing straight to level by");
                self.level_note = Some(String::from("No clear horizon or upright edge to go by"));
            }
        }
    }
    fn rotate_btn(r: Rect, i: i32) -> Rect {
        let p = Self::panel(r);
        Rect::new(p.x + 16 + i * 100, Self::content_y(r) + 24, 92, 34)
    }
    fn aspect_btn(r: Rect, i: i32) -> Rect {
        let p = Self::panel(r);
        Rect::new(p.x + 16 + (i % 2) * 152, Self::content_y(r) + 186 + (i / 2) * 42, 144, 34)
    }
    fn preset_cell(r: Rect, i: usize) -> Rect {
        let p = Self::panel(r);
        let y0 = Self::content_y(r) - 4;
        let rows = PRESETS.len().div_ceil(3) as i32;
        let h = ((p.y + p.h - 12 - y0) / rows).clamp(44, 120);
        Rect::new(p.x + 12 + (i as i32 % 3) * 103, y0 + (i as i32 / 3) * h, 99, h - 6)
    }
    fn revert_btn(r: Rect) -> Rect {
        let p = Self::panel(r);
        Rect::new(p.x + 16, p.y + p.h - 50, PANEL_W - 32, 36)
    }
    fn dialog(r: Rect) -> Rect {
        let w = 520.min(r.w - 40);
        Rect::new(r.x + (r.w - w) / 2, r.y + r.h / 2 - 120, w, 240)
    }
    fn dlg_copy(r: Rect) -> Rect {
        let d = Self::dialog(r);
        Rect::new(d.x + 24, d.y + 108, d.w - 48, 40)
    }
    fn dlg_replace(r: Rect) -> Rect {
        let d = Self::dialog(r);
        Rect::new(d.x + 24, d.y + 156, (d.w - 48) * 2 / 3 - 6, 40)
    }
    fn dlg_cancel(r: Rect) -> Rect {
        let d = Self::dialog(r);
        let w = (d.w - 48) / 3 - 6;
        Rect::new(d.x + d.w - 24 - w, d.y + 156, w, 40)
    }

    // ---- helpers -----------------------------------------------------------------

    fn change(&mut self, f: impl FnOnce(&mut Edits)) {
        let before = self.edits;
        f(&mut self.edits);
        if self.edits != before && self.drag.is_none() {
            self.history.push((before, self.spots.len()));
        }
    }

    /// A slider's value (the brush's size isn't an edit).
    fn value(&self, f: Field) -> i32 {
        if f == Field::Brush {
            self.brush
        } else {
            f.get(&self.edits)
        }
    }

    /// The brush's radius on the screen.
    fn brush_px(&self) -> i32 {
        4 + self.brush * 9 / 10
    }

    /// Dust out and spots covered on the small photo (spots added since covered on top).
    fn heal(&mut self) {
        self.stage.heal(self.edits.dust, &self.spots);
    }

    /// The small photo with dust out and spots covered (what a spot's cover is found on).
    fn healed_img(&self) -> &Image {
        self.stage.healed()
    }

    /// The noise slider is being dragged (the noise last taken out is shown meanwhile).
    fn holding_noise(&self) -> bool {
        matches!(self.drag, Some(Drag::Slider(Field::Noise)))
    }

    /// The small photo made ready: dust out, spots covered, noise out.
    fn prepare(&mut self) {
        let hold = self.holding_noise();
        self.stage.prepare(&self.edits, &self.spots, self.spots_rev, hold);
    }

    /// The small photo as the edits start from.
    fn source(&self) -> &Image {
        self.stage.source(self.edits.noise)
    }

    /// The spots changed in a way that isn't just one more.
    fn spots_reset(&mut self, keep: usize) {
        if keep < self.spots.len() {
            self.spots.truncate(keep);
            self.stage.reset();
            if let Some(b) = &mut self.big {
                b.reset();
            }
            self.spots_rev += 1;
        }
    }

    // ---- zoom ----------------------------------------------------------------------------

    /// Zoomed in (the Crop tab always shows the whole photo).
    fn zoomed(&self) -> bool {
        self.zoom > 100 && self.tab != Tab::Crop
    }

    /// The edited picture's size fitted to the area (the preview's).
    fn fit_size(&mut self, r: Rect) -> (f32, f32) {
        self.update(r);
        let c = self.cache.as_ref().unwrap();
        (c.base.w.max(1) as f32, c.base.h.max(1) as f32)
    }

    /// Kept so the photo fills the area across (or down) when it's bigger than it.
    fn clamp_centre(&mut self, r: Rect) {
        let area = Self::image_area(r);
        let (fw, fh) = self.fit_size(r);
        let z = self.zoom as f32 / 100.0;
        let (hu, hv) = (area.w as f32 / (2.0 * fw * z), area.h as f32 / (2.0 * fh * z));
        self.centre.0 = if hu >= 0.5 { 0.5 } else { self.centre.0.clamp(hu, 1.0 - hu) };
        self.centre.1 = if hv >= 0.5 { 0.5 } else { self.centre.1.clamp(hv, 1.0 - hv) };
    }

    /// Screen to edited picture (parts of its width and height): u = a + x b, v = c + y d.
    fn view_map(&mut self, r: Rect) -> (f32, f32, f32, f32) {
        if !self.zoomed() {
            let p = self.preview_rect(r);
            let (pw, ph) = (p.w.max(1) as f32, p.h.max(1) as f32);
            return ((0.5 - p.x as f32) / pw, 1.0 / pw, (0.5 - p.y as f32) / ph, 1.0 / ph);
        }
        self.clamp_centre(r);
        let area = Self::image_area(r);
        let (fw, fh) = self.fit_size(r);
        let z = self.zoom as f32 / 100.0;
        let (zw, zh) = (fw * z, fh * z);
        let (cx, cy) = (area.x as f32 + area.w as f32 / 2.0, area.y as f32 + area.h as f32 / 2.0);
        (self.centre.0 + (0.5 - cx) / zw, 1.0 / zw, self.centre.1 + (0.5 - cy) / zh, 1.0 / zh)
    }

    /// Where the photo is on the screen (zoomed in: as much of the area as it covers).
    fn shown_rect(&mut self, r: Rect) -> Rect {
        if !self.zoomed() {
            return self.preview_rect(r);
        }
        let area = Self::image_area(r);
        let (a, b, c, d) = self.view_map(r);
        // Where u and v are 0 and 1.
        let (x0, x1) = (libm::ceilf(-a / b) as i32, ((1.0 - a) / b) as i32);
        let (y0, y1) = (libm::ceilf(-c / d) as i32, ((1.0 - c) / d) as i32);
        let (x0, x1) = (x0.max(area.x), x1.min(area.x + area.w));
        let (y0, y1) = (y0.max(area.y), y1.min(area.y + area.h));
        Rect::new(x0, y0, (x1 - x0).max(1), (y1 - y0).max(1))
    }

    /// How many of the small photo's pixels one screen pixel is, shown as now.
    fn small_per_screen(&mut self, r: Rect) -> f32 {
        let (_, b, _, _) = self.view_map(r);
        edit::source_per_shown(&self.edits, self.stage.base.w, self.stage.base.h, (1.0 / b) as usize)
    }

    /// The photo shown as much as its own pixels (per cent): a hundred is one of its pixels
    /// to one of the screen's.
    fn actual(&mut self, r: Rect) -> u32 {
        let (_, b, _, _) = self.view_map(r);
        (100.0 / edit::source_per_shown(&self.edits, self.src_w, self.src_h, (1.0 / b) as usize).max(1e-6)) as u32
    }

    /// The most it can be zoomed: four screen pixels to one of the photo's.
    fn max_zoom(&mut self, r: Rect) -> u32 {
        let (zoom, centre) = (self.zoom, self.centre);
        self.zoom = 100;
        let fit_actual = self.actual(r).max(1);
        self.zoom = zoom;
        self.centre = centre;
        (100 * 400 / fit_actual).max(100)
    }

    /// Zoomed to `z` per cent of fitting, keeping the place under (x, y) where it is.
    fn zoom_to(&mut self, z: u32, x: i32, y: i32, r: Rect) -> bool {
        let z = z.clamp(100, self.max_zoom(r));
        if z == self.zoom {
            return false;
        }
        let area = Self::image_area(r);
        let (x, y) = if area.contains(x, y) { (x, y) } else { (area.x + area.w / 2, area.y + area.h / 2) };
        let (a, b, c, d) = self.view_map(r);
        let (u, v) = (a + x as f32 * b, c + y as f32 * d);
        let (fw, fh) = self.fit_size(r);
        let zf = z as f32 / 100.0;
        let (cx, cy) = (area.x as f32 + area.w as f32 / 2.0, area.y as f32 + area.h as f32 / 2.0);
        self.centre = (u - (x as f32 + 0.5 - cx) / (fw * zf), v - (y as f32 + 0.5 - cy) / (fh * zf));
        self.zoom = z;
        self.clamp_centre(r);
        let actual = self.actual(r);
        kprintln!("editor: zoom {}% of fitting ({}% of the photo's own pixels)", self.zoom, actual);
        true
    }

    /// One step in (x 1.5) or out.
    fn zoom_step(&mut self, inward: bool, x: i32, y: i32, r: Rect) -> bool {
        let z = if inward { self.zoom * 3 / 2 } else { self.zoom * 2 / 3 };
        let z = if !inward && z < 115 { 100 } else { z };
        self.zoom_to(z, x, y, r)
    }

    /// Fit, or the photo's own pixels one to one.
    fn zoom_toggle(&mut self, x: i32, y: i32, r: Rect) -> bool {
        if self.zoom > 100 {
            self.zoom = 100;
            self.centre = (0.5, 0.5);
            return true;
        }
        let (zoom, centre) = (self.zoom, self.centre);
        self.zoom = 100;
        let fit_actual = self.actual(r).max(1);
        self.zoom = zoom;
        self.centre = centre;
        self.zoom_to(100 * 100 / fit_actual, x, y, r)
    }

    /// Zoomed in past the small photo's own pixels, on a photo bigger than it: the big
    /// copy is wanted (the Photos app loads it).
    pub fn wants_big(&self) -> bool {
        self.big.is_none() && !self.big_failed && self.zoom > 100 && self.tab != Tab::Crop && self.src_w.max(self.src_h) > self.stage.base.w.max(self.stage.base.h) + 8 && self.last_small_per_screen < 0.95
    }

    /// The big copy (None: it couldn't be loaded; zooming carries on with the small one).
    pub fn set_big(&mut self, img: Option<Image>) {
        match img {
            Some(img) => {
                kprintln!("editor: big copy {}x{} for zooming in", img.w, img.h);
                self.big = Some(Stage::new(img));
            }
            None => self.big_failed = true,
        }
        self.zoom_cache = None;
    }

    /// The zoomed view brought up to date: the part of the photo in the area, from the big
    /// copy when there is one, each screen pixel looked up through the turn, straightening
    /// and crop (which are a straight-line mapping, so worked out from three corners).
    fn update_zoom(&mut self, r: Rect) {
        self.update(r);
        self.clamp_centre(r);
        self.last_small_per_screen = self.small_per_screen(r);
        let geom = self.geom_key(r);
        let use_big = self.big.is_some();
        let key = (geom, self.zoom, ((self.centre.0 * 1e5) as i32, (self.centre.1 * 1e5) as i32), use_big);
        if !matches!(&self.zoom_cache, Some(z) if z.key == key) {
            let shown = self.shown_rect(r);
            let (a, b, c, d) = self.view_map(r);
            let hold = self.holding_noise();
            let (e, spots, rev, before) = (self.edits, &self.spots, self.spots_rev, self.before);
            let stage = match &mut self.big {
                Some(big) => big,
                None => &mut self.stage,
            };
            if !before {
                stage.prepare(&e, spots, rev, hold);
            }
            let src = if before { &stage.base } else { stage.source(e.noise) };
            let (sw, sh) = (self.src_w, self.src_h);
            let frame = edit::Frame::new(&e, sw, sh);
            let affine = frame.affine();
            let (o, ux, vy) = (frame.to_source(0.0, 0.0), frame.to_source(1.0, 0.0), frame.to_source(0.0, 1.0));
            let mut px = Vec::with_capacity((shown.w * shown.h) as usize);
            for y in shown.y..shown.y + shown.h {
                let v = c + y as f32 * d;
                for x in shown.x..shown.x + shown.w {
                    let u = a + x as f32 * b;
                    // (Turned and straightened, three points give the rest; a page put
                    // into perspective is worked out point by point.)
                    let (su, sv) = if affine { (o.0 + (ux.0 - o.0) * u + (vy.0 - o.0) * v, o.1 + (ux.1 - o.1) * u + (vy.1 - o.1) * v) } else { frame.to_source(u, v) };
                    px.push(sample(src, su * src.w as f32 - 0.5, sv * src.h as f32 - 0.5));
                }
            }
            let base = Image { w: shown.w as usize, h: shown.h as usize, px, opaque: true };
            let none = || Image { w: 0, h: 0, px: Vec::new(), opaque: true };
            self.zoom_cache = Some(ZoomCache { key, base, soft: None, detail: None, out_key: (Edits::default(), true), out: none(), map: none() });
        }
        let want = (self.edits.look(), self.before);
        let (fit_long, z) = {
            let (fw, fh) = self.fit_size(r);
            (fw.max(fh), self.zoom as f32 / 100.0)
        };
        let whole = self.cache.as_ref().map(|c| c.base_hist);
        let fit_out = self.cache.as_ref().map(|c| c.out.shrink_to_fit(180, 120));
        // Where the part shown lies in the whole edited picture (for glow and blur).
        let view = {
            let shown = self.shown_rect(r);
            let (a, b, c, d) = self.view_map(r);
            edit::View { w: 1.0 / b.max(1e-9), h: 1.0 / d.max(1e-9), ox: a / b.max(1e-9) + shown.x as f32, oy: c / d.max(1e-9) + shown.y as f32 }
        };
        let zc = self.zoom_cache.as_mut().unwrap();
        if zc.out_key != want || zc.out.w == 0 {
            let src = if self.before { &zc.base } else { softened(&mut zc.soft, &mut zc.detail, &zc.base, &self.edits, view) };
            let mut out = Image { w: src.w, h: src.h, px: src.px.clone(), opaque: true };
            if !self.before {
                if (self.edits.clarity != 0 || self.edits.sharpen != 0) && zc.detail.is_none() {
                    zc.detail = Some(Detail::with_reach(src, (fit_long / 70.0 * z) as usize));
                }
                edit::render_part(&mut out, &self.edits, zc.detail.as_ref(), whole.as_ref());
            }
            zc.out = out;
            zc.out_key = want;
            if let Some(m) = fit_out {
                zc.map = m;
            }
        }
    }

    /// The corner map (when zoomed in): the whole photo, small, with the part shown marked.
    fn map_rect(&self, r: Rect) -> Rect {
        let area = Self::image_area(r);
        let (w, h) = self.zoom_cache.as_ref().map_or((180, 120), |z| (z.map.w.max(1) as i32, z.map.h.max(1) as i32));
        Rect::new(area.x + area.w - w - 12, area.y + area.h - h - 12, w, h)
    }

    /// The zoom buttons over the photo's bottom left: out, fit / one to one, in.
    fn zoom_btn(r: Rect, i: i32) -> Rect {
        let area = Self::image_area(r);
        let x = area.x + 12 + [0, 40, 130][i as usize];
        Rect::new(x, area.y + area.h - 46, if i == 1 { 84 } else { 34 }, 34)
    }

    /// What was painted, made a spot: where on the photo as it was, how wide, and where
    /// its cover comes from (found on the small photo).
    fn finish_stroke(&mut self) {
        let p = self.paint_rect;
        if self.stroke.is_empty() || p.w < 2 || p.h < 2 {
            return;
        }
        let t0 = TICKS.load(Relaxed);
        let (w, h) = (self.src_w, self.src_h);
        let (a, b, c, d) = self.paint_map;
        let path: Vec<[f32; 2]> = self
            .stroke
            .iter()
            .map(|&(x, y)| {
                let (su, sv) = edit::to_source(&self.edits, w, h, a + x as f32 * b, c + y as f32 * d);
                [su, sv]
            })
            .collect();
        let radius = self.brush_px() as f32 * edit::source_per_shown(&self.edits, w, h, (1.0 / b) as usize) / w.max(h) as f32;
        let mut spot = Spot { path, radius, from: [0.0, 0.0], fill: false, seed: self.spots.len() as u32 + 1 };
        self.heal();
        let img = self.healed_img();
        let (pts, r, _) = spot.at(img.w, img.h);
        // One cover, from the place that matches best; or, for a big spot no one place fits
        // well, built up from patches.
        let (off, rating) = crate::retouch::find_source_rated(&img.px, img.w, img.h, &pts, r, &[]).unwrap_or((((3.0 * r) as i32, 0), f32::MAX));
        spot.from = [off.0 as f32 / img.w as f32, off.1 as f32 / img.h as f32];
        let area = crate::retouch::area(&pts, r);
        spot.fill = area >= crate::retouch::FILL_FROM && rating > crate::retouch::POOR;
        let (iw, ih) = (img.w, img.h);
        // (The covers shown so far: none yet if it's built up from patches.)
        self.tried = if spot.fill { Vec::new() } else { alloc::vec![off] };
        let img = (iw, ih);
        kprintln!("editor: spot {} painted ({} points, {:.1} px wide, {:.0} px, on {}x{}): the best cover from {},{} rated {:.2} ({} ms): {}", self.spots.len() + 1, self.stroke.len(), 2.0 * r, area, img.0, img.1, off.0, off.1, rating, (TICKS.load(Relaxed) - t0) * 1000 / HZ, if spot.fill { "built up from patches" } else { "covered from there" });
        self.history.push((self.edits, self.spots.len()));
        self.spots.push(spot);
        self.spots_rev += 1;
        self.stroke.clear();
    }

    /// The last spot's cover taken from somewhere else (not where it was tried already).
    fn another_cover(&mut self) {
        let Some(mut spot) = self.spots.last().cloned() else { return };
        let keep = self.spots.len() - 1;
        // A big spot goes back and forth between patches (other random guesses each time)
        // and one cover (from another place each time).
        let big = {
            let img = self.healed_img();
            let (pts, r, _) = spot.at(img.w, img.h);
            crate::retouch::area(&pts, r) >= crate::retouch::FILL_FROM
        };
        if big && !spot.fill {
            spot.fill = true;
            spot.seed = spot.seed.wrapping_mul(0x9E37_79B9).wrapping_add(1);
            kprintln!("editor: spot {}: built up from patches instead (seed {})", keep + 1, spot.seed);
            self.spots_reset(keep);
            self.spots.push(spot);
            self.spots_rev += 1;
            return;
        }
        let was_fill = spot.fill;
        spot.fill = false;
        if self.tried.is_empty() && !was_fill {
            self.tried.push(spot.at(self.stage.base.w, self.stage.base.h).2);
        }
        // Found on the photo as it was before this spot.
        self.spots_reset(keep);
        self.heal();
        let img = self.healed_img();
        let (pts, r, _) = spot.at(img.w, img.h);
        match crate::retouch::find_source_avoiding(&img.px, img.w, img.h, &pts, r, &self.tried) {
            Some(off) => {
                kprintln!("editor: spot {}: another cover, from {},{} ({} tried)", keep + 1, off.0, off.1, self.tried.len());
                spot.from = [off.0 as f32 / img.w as f32, off.1 as f32 / img.h as f32];
                self.tried.push(off);
            }
            // (None left: the first again.)
            None => self.tried.truncate(1),
        }
        self.spots.push(spot);
        self.spots_rev += 1;
    }

    /// Size of the photo after rotating and flattening a page (original pixels).
    fn turned(&self) -> (usize, usize) {
        edit::framed_size(&self.edits, self.src_w, self.src_h)
    }

    /// Largest centered crop of the chosen shape (same orientation as the photo).
    fn crop_for(&self, a: Aspect) -> Crop {
        let (w, h) = self.turned();
        let ratio = match a {
            Aspect::Free | Aspect::Original => return Crop::ALL,
            _ => a.ratio().unwrap() as u64,
        };
        let (tw, th) = if w >= h { (ratio, 1000) } else { (1000, ratio) };
        let (cw, ch) = if (w as u64) * th >= (h as u64) * tw {
            ((h as u64 * tw / th) as usize, h)
        } else {
            (w, (w as u64 * th / tw) as usize)
        };
        let nw = (cw as u64 * FULL as u64 / w as u64) as u32;
        let nh = (ch as u64 * FULL as u64 / h as u64) as u32;
        Crop { x: (FULL - nw) / 2, y: (FULL - nh) / 2, w: nw, h: nh }
    }

    fn geom_key(&self, r: Rect) -> GeomKey {
        let a = Self::image_area(r);
        let crop_mode = self.tab == Tab::Crop;
        let e = &self.edits;
        let noise = if self.holding_noise() { self.stage.noise_shown(e.noise) } else { e.noise };
        let mode = if self.page_edit.is_some() { 2 } else { crop_mode as u8 };
        let (straighten, page) = if mode == 2 { (0, None) } else { (e.straighten, e.page) };
        (e.turns, e.flip, straighten, if crop_mode { Crop::ALL } else { e.crop }, mode, a.w, a.h, self.spots_rev, e.dust, self.before, noise, page)
    }

    /// Bring the preview up to date. In the crop tab the picture is shown uncropped so the
    /// crop box can be moved around.
    fn update(&mut self, r: Rect) {
        let area = Self::image_area(r);
        let key = self.geom_key(r);
        if !matches!(&self.cache, Some(c) if c.geom == key) {
            let crop_mode = self.tab == Tab::Crop;
            // (Before: the photo as it was, dust, spots and all.)
            self.prepare();
            let src = if self.before { &self.stage.base } else { self.source() };
            // (Placing a page's corners: the photo only turned, as it was taken.)
            let framed = if self.page_edit.is_some() { edit::orient(src, self.edits.turns, self.edits.flip) } else { edit::geometry(src, &self.edits, !crop_mode) };
            let base = framed.shrink_to_fit(area.w.max(1) as usize, area.h.max(1) as usize);
            let empty = Image { w: 0, h: 0, px: Vec::new(), opaque: true };
            let base_hist = edit::histogram(&base);
            self.cache = Some(Cache { geom: key, base, base_hist, soft: None, detail: None, out_key: (Edits::default(), true), out: empty, hist: [[0; 256]; 4] });
        }
        let want = (self.edits.look(), self.before);
        let c = self.cache.as_mut().unwrap();
        if c.out_key != want || c.out.w == 0 {
            let src = if self.before { &c.base } else { softened(&mut c.soft, &mut c.detail, &c.base, &self.edits, edit::View::whole(&c.base)) };
            let mut out = Image { w: src.w, h: src.h, px: src.px.clone(), opaque: src.opaque };
            if !self.before {
                if (self.edits.clarity != 0 || self.edits.sharpen != 0) && c.detail.is_none() {
                    c.detail = Some(Detail::of(src));
                }
                edit::render_part(&mut out, &self.edits, c.detail.as_ref(), Some(&c.base_hist));
            }
            c.hist = edit::histogram(&out);
            c.out = out;
            c.out_key = want;
        }
    }

    /// Where the preview is drawn, and its size.
    fn preview_rect(&mut self, r: Rect) -> Rect {
        self.update(r);
        let area = Self::image_area(r);
        let img = &self.cache.as_ref().unwrap().out;
        Rect::new(area.x + (area.w - img.w as i32) / 2, area.y + (area.h - img.h as i32) / 2, img.w as i32, img.h as i32)
    }

    fn crop_screen(&mut self, r: Rect) -> Rect {
        let c = self.edits.crop;
        let p = self.preview_rect(r);
        Rect::new(
            p.x + (c.x as i64 * p.w as i64 / FULL as i64) as i32,
            p.y + (c.y as i64 * p.h as i64 / FULL as i64) as i32,
            (c.w as i64 * p.w as i64 / FULL as i64) as i32,
            (c.h as i64 * p.h as i64 / FULL as i64) as i32,
        )
    }

    /// Small previews of every preset on this framing.
    fn preset_thumbs(&mut self, r: Rect) -> &Vec<Image> {
        let key = self.geom_key(r);
        if !matches!(&self.thumbs, Some((k, _)) if *k == key) {
            let base = edit::geometry(&self.stage.base.shrink_to_fit(400, 400), &self.edits, true).shrink_to_fit(91, 64);
            let mut v = Vec::new();
            for i in 0..PRESETS.len() {
                let mut e = self.edits;
                edit::apply_preset(&mut e, i);
                let mut t = Image { w: base.w, h: base.h, px: base.px.clone(), opaque: base.opaque };
                edit::color(&mut t, &e);
                v.push(t);
            }
            self.thumbs = Some((key, v));
        }
        &self.thumbs.as_ref().unwrap().1
    }

    // ---- drawing --------------------------------------------------------------------

    pub fn draw(&mut self, c: &mut Canvas, r: Rect) {
        self.last_r = r;
        c.fill_rect(r.x, r.y, r.w, r.h, BG);
        c.fill_rect(r.x, r.y, r.w, HEADER_H, BAR);
        button(c, Self::cancel_btn(r), "Cancel", BTN, TEXT);
        let title = crate::photos::ellipsize(&self.name, (Self::before_btn(r).x - r.x - 140).max(40), Size::Small, true);
        c.text(r.x + 124, r.y + 15, &title, Size::Small, true, TEXT);
        button(c, Self::before_btn(r), if self.before { "Showing before" } else { "Before / after" }, if self.before { crate::gfx::accent() } else { BTN }, TEXT);
        let undo_ok = !self.history.is_empty();
        button(c, Self::undo_btn(r), "Undo", if undo_ok { BTN } else { DISABLED }, if undo_ok { TEXT } else { TEXT_DIM });
        let reset_ok = !self.edits.is_original() || !self.spots.is_empty();
        button(c, Self::reset_btn(r), "Reset", if reset_ok { BTN } else { DISABLED }, if reset_ok { TEXT } else { TEXT_DIM });
        button(c, Self::save_btn(r), "Save", crate::gfx::accent(), rgb(255, 255, 255));

        // Picture (zoomed in: the part of it in the area)
        let p = if self.zoomed() {
            self.update_zoom(r);
            let p = self.shown_rect(r);
            c.draw_image(&self.zoom_cache.as_ref().unwrap().out, p.x, p.y);
            p
        } else {
            let p = self.preview_rect(r);
            let cache = self.cache.as_ref().unwrap();
            if !cache.out.opaque {
                c.fill_rect(p.x, p.y, p.w, p.h, rgb(200, 200, 204));
            }
            c.draw_image(&cache.out, p.x, p.y);
            p
        };
        if self.before {
            c.round_rect_alpha(p.x + 10, p.y + 10, 86, 28, 6, 0, 150);
            c.text(p.x + 22, p.y + 15, "Before", Size::Small, true, rgb(255, 255, 255));
        }
        if self.tab == Tab::Crop && !self.before && self.page_edit.is_some() {
            // The page's corners and the lines between them, on the photo as taken.
            let pc = self.page_edit.unwrap();
            let mut pts: Vec<(i32, i32)> = pc.iter().map(|&(u, v)| (p.x + (u * p.w as f32) as i32, p.y + (v * p.h as f32) as i32)).collect();
            pts.push(pts[0]);
            c.stroke_alpha(&pts, 2, 0, 140);
            c.stroke_alpha(&pts, 1, rgb(255, 255, 255), 240);
            pts.pop();
            for &(hx, hy) in &pts {
                c.circle(hx, hy, 11, rgb(255, 255, 255));
                c.circle(hx, hy, 7, crate::gfx::accent());
            }
        } else if self.tab == Tab::Crop && !self.before {
            let cr = self.crop_screen(r);
            c.fill_rect_alpha(p.x, p.y, p.w, cr.y - p.y, 0, 140);
            c.fill_rect_alpha(p.x, cr.y + cr.h, p.w, p.y + p.h - cr.y - cr.h, 0, 140);
            c.fill_rect_alpha(p.x, cr.y, cr.x - p.x, cr.h, 0, 140);
            c.fill_rect_alpha(cr.x + cr.w, cr.y, p.x + p.w - cr.x - cr.w, cr.h, 0, 140);
            // While straightening, a fine grid helps line things up.
            let lines = if matches!(self.drag, Some(Drag::Slider(Field::Straighten))) { 8 } else { 3 };
            for k in 1..lines {
                c.fill_rect_alpha(cr.x + cr.w * k / lines, cr.y, 1, cr.h, rgb(255, 255, 255), 90);
                c.fill_rect_alpha(cr.x, cr.y + cr.h * k / lines, cr.w, 1, rgb(255, 255, 255), 90);
            }
            let white = rgb(255, 255, 255);
            c.fill_rect(cr.x, cr.y, cr.w, 2, white);
            c.fill_rect(cr.x, cr.y + cr.h - 2, cr.w, 2, white);
            c.fill_rect(cr.x, cr.y, 2, cr.h, white);
            c.fill_rect(cr.x + cr.w - 2, cr.y, 2, cr.h, white);
            for (hx, hy) in [(cr.x, cr.y), (cr.x + cr.w, cr.y), (cr.x, cr.y + cr.h), (cr.x + cr.w, cr.y + cr.h)] {
                c.fill_rect(hx - 7, hy - 7, 14, 14, white);
                c.fill_rect(hx - 5, hy - 5, 10, 10, crate::gfx::accent());
            }
        }

        if self.tab == Tab::Effects && self.edits.blur > 0 && !self.before {
            let label = "Click where it should stay sharp";
            let lw = crate::gfx::text_width(label, Size::Small, true) + 24;
            c.round_rect_alpha(p.x + 10, p.y + 10, lw, 28, 6, 0, 150);
            c.text(p.x + 22, p.y + 15, label, Size::Small, true, rgb(255, 255, 255));
            let (fx, fy) = (self.edits.focus.0 as f32 / FULL as f32, self.edits.focus.1 as f32 / FULL as f32);
            let (sx, sy) = self.parts_to_screen(r, fx, fy);
            c.ring(sx, sy, 15, 3, rgb(0, 0, 0), 90);
            c.ring(sx, sy, 14, 2, rgb(255, 255, 255), 230);
            c.circle(sx, sy, 3, rgb(255, 255, 255));
        }
        if self.tab == Tab::Fix && !self.before {
            // What's being painted, and the brush.
            let br = self.brush_px();
            c.stroke_alpha(&self.stroke, br, rgb(255, 255, 255), 110);
            if let Some((x, y)) = self.pointer.filter(|&(x, y)| p.contains(x, y)) {
                c.ring(x, y, br + 1, 3, rgb(0, 0, 0), 90);
                c.ring(x, y, br, 1, rgb(255, 255, 255), 230);
            }
        }
        if self.tab != Tab::Crop {
            self.draw_zoom(c, r);
        }
        self.draw_panel(c, r);
        if self.dialog {
            self.draw_dialog(c, r);
        }
    }

    /// The zoom buttons, and when zoomed in the corner map (and a note while the big copy
    /// loads).
    fn draw_zoom(&mut self, c: &mut Canvas, r: Rect) {
        let glass = |c: &mut Canvas, b: Rect| c.round_rect_alpha(b.x, b.y, b.w, b.h, 8, rgb(20, 22, 26), 190);
        for i in 0..3 {
            let b = Self::zoom_btn(r, i);
            glass(c, b);
            let label = match i {
                0 => String::from("-"),
                2 => String::from("+"),
                _ if self.zoom <= 100 => String::from("Fit"),
                _ => format!("{}%", self.actual(r)),
            };
            c.text_centered(b.x + b.w / 2, b.y + 7, &label, Size::Small, true, TEXT);
        }
        if !self.zoomed() {
            return;
        }
        let m = self.map_rect(r);
        let (a, b, cc, d) = self.view_map(r);
        let area = Self::image_area(r);
        let Some(z) = &self.zoom_cache else { return };
        c.round_rect_alpha(m.x - 4, m.y - 4, m.w + 8, m.h + 8, 8, rgb(20, 22, 26), 190);
        c.draw_image(&z.map, m.x, m.y);
        // The part shown.
        let (u0, u1) = ((a + area.x as f32 * b).max(0.0), (a + (area.x + area.w) as f32 * b).min(1.0));
        let (v0, v1) = ((cc + area.y as f32 * d).max(0.0), (cc + (area.y + area.h) as f32 * d).min(1.0));
        let (x0, x1) = (m.x + (u0 * m.w as f32) as i32, m.x + (u1 * m.w as f32) as i32);
        let (y0, y1) = (m.y + (v0 * m.h as f32) as i32, m.y + (v1 * m.h as f32) as i32);
        c.outline_rect(x0, y0, (x1 - x0).max(2), (y1 - y0).max(2), rgb(255, 255, 255));
        c.outline_rect(x0 + 1, y0 + 1, (x1 - x0 - 2).max(1), (y1 - y0 - 2).max(1), rgb(0, 0, 0));
        if self.wants_big() {
            let note = "Loading the photo's detail...";
            let w = text_width(note, Size::Small, false) + 24;
            let b = Rect::new(area.x + (area.w - w) / 2, area.y + 12, w, 32);
            glass(c, b);
            c.text_centered(b.x + b.w / 2, b.y + 7, note, Size::Small, false, TEXT);
        }
    }

    fn draw_histogram(&self, c: &mut Canvas, r: Rect) {
        let b = Self::hist_box(r);
        c.round_rect(b.x, b.y, b.w, b.h, 6, rgb(22, 24, 28));
        let Some(cache) = &self.cache else { return };
        let h = &cache.hist;
        // Scale to the tallest bin, ignoring the two ends (clipped pixels pile up there).
        let peak = (1..255).flat_map(|i| (0..3).map(move |ch| h[ch][i])).max().unwrap_or(1).max(1);
        let cols = [rgb(220, 70, 70), rgb(70, 200, 90), rgb(70, 120, 235)];
        let (ix, iy, iw, ih) = (b.x + 4, b.y + 4, b.w - 8, b.h - 8);
        for px in 0..iw {
            let bin = (px * 256 / iw) as usize;
            for (ch, col) in cols.iter().enumerate() {
                let v = ((h[ch][bin] as u64 * ih as u64 / peak as u64) as i32).min(ih);
                if v > 0 {
                    c.fill_rect_alpha(ix + px, iy + ih - v, 1, v, *col, 110);
                }
            }
            let v = ((h[3][bin] as u64 * ih as u64 / peak as u64) as i32).min(ih);
            if v > 0 {
                c.fill_rect_alpha(ix + px, iy + ih - v, 1, v, rgb(230, 230, 230), 60);
            }
        }
        // Clipping warnings: a lot of pure black or pure white.
        let total: u32 = h[3].iter().sum::<u32>().max(1);
        if h[3][0] * 100 / total >= 2 {
            c.fill_rect(b.x + 6, b.y + 6, 10, 10, rgb(70, 120, 235));
        }
        if h[3][255] * 100 / total >= 2 {
            c.fill_rect(b.x + b.w - 16, b.y + 6, 10, 10, rgb(240, 80, 70));
        }
    }

    fn draw_slider(&self, c: &mut Canvas, r: Rect, k: usize, f: Field) {
        let t = self.slider_track(r, k);
        let v = self.value(f);
        let (lo, hi) = f.range();
        c.text(t.x, t.y - 26, f.name(), Size::Small, true, TEXT);
        let vs = f.show(v);
        c.text(t.x + t.w - text_width(&vs, Size::Small, false), t.y - 26, &vs, Size::Small, false, if v != 0 { TEXT } else { TEXT_DIM });
        // Track: colour ranges for white balance, a plain track otherwise.
        match f {
            Field::Temperature | Field::Tint => {
                let (a, b) = if f == Field::Temperature { (rgb(70, 120, 230), rgb(235, 200, 60)) } else { (rgb(70, 190, 80), rgb(210, 80, 200)) };
                for x in 0..t.w {
                    c.fill_rect(t.x + x, t.y, 1, t.h, crate::gfx::mix(a, b, (x * 255 / t.w.max(1)) as u32));
                }
            }
            _ => c.round_rect(t.x, t.y, t.w, t.h, 3, TRACK),
        }
        let kx = t.x + ((v - lo) as i64 * t.w as i64 / (hi - lo) as i64) as i32;
        if !matches!(f, Field::Temperature | Field::Tint) {
            let zero = t.x + ((0.max(lo) - lo) as i64 * t.w as i64 / (hi - lo) as i64) as i32;
            let (a, b) = if kx < zero { (kx, zero) } else { (zero, kx) };
            c.fill_rect(a, t.y, b - a, t.h, crate::gfx::accent());
        }
        c.circle(kx, t.y + 3, 9, rgb(255, 255, 255));
    }

    fn draw_panel(&mut self, c: &mut Canvas, r: Rect) {
        let p = Self::panel(r);
        c.fill_rect(p.x, p.y, p.w, p.h, PANEL);
        self.draw_histogram(c, r);
        button(c, Self::auto_btn(r), "Auto", crate::gfx::accent(), rgb(255, 255, 255));
        for (i, (t, name)) in TABS.iter().enumerate() {
            let tr = Self::tab_rect(r, i);
            let on = self.tab == *t;
            if on {
                c.fill_rect(tr.x + 4, tr.y + tr.h - 3, tr.w - 8, 3, crate::gfx::accent());
            }
            c.text_centered(tr.x + tr.w / 2, tr.y + 10, name, Size::Small, true, if on { TEXT } else { TEXT_DIM });
        }
        let t0 = Self::tab_rect(r, 0);
        c.fill_rect(p.x, t0.y + t0.h, p.w, 1, rgb(50, 54, 62));
        let y0 = Self::content_y(r);
        for (k, f) in fields(self.tab).iter().enumerate() {
            self.draw_slider(c, r, k, *f);
        }
        match self.tab {
            Tab::Color => {
                let b = self.bw_btn(r);
                button(c, b, if self.edits.bw { "Black & white: on" } else { "Black & white: off" }, if self.edits.bw { crate::gfx::accent() } else { BTN }, TEXT);
                button(c, self.wb_btn(r), "Auto white balance", BTN, TEXT);
            }
            Tab::Crop => {
                c.text(p.x + 16, y0, "Rotate", Size::Small, true, TEXT_DIM);
                for (i, l) in ["Left", "Right", "Mirror"].iter().enumerate() {
                    button(c, Self::rotate_btn(r, i as i32), l, BTN, TEXT);
                }
                c.text(p.x + 16, Self::aspect_btn(r, 0).y - 26, "Shape", Size::Small, true, TEXT_DIM);
                for (i, a) in Aspect::ALL.iter().enumerate() {
                    let on = self.aspect == *a;
                    button(c, Self::aspect_btn(r, i as i32), a.name(), if on { crate::gfx::accent() } else { BTN }, TEXT);
                }
                let hint_y = Self::aspect_btn(r, 5).y + 50;
                if self.page_edit.is_some() {
                    c.text(p.x + 16, hint_y, "Drag the dots onto the page's corners.", Size::Small, false, TEXT_DIM);
                    button(c, Self::page_btn(r, 1), "Flatten", crate::gfx::accent(), rgb(255, 255, 255));
                    button(c, Self::page_btn(r, 2), "Cancel", BTN, TEXT);
                } else {
                    // (What "Level horizon" found, else how to crop.)
                    let hint = self.level_note.as_deref().unwrap_or("Drag the corners or the box to crop.");
                    c.text(p.x + 16, hint_y, hint, Size::Small, false, TEXT_DIM);
                    if self.edits.page.is_some() {
                        button(c, Self::page_btn(r, 1), "Adjust the page", BTN, TEXT);
                        button(c, Self::page_btn(r, 2), "Undo the page", BTN, TEXT);
                    } else {
                        button(c, Self::level_btn(r), "Level horizon", BTN, TEXT);
                        button(c, Self::page_btn(r, 2), "Straighten a page", BTN, TEXT);
                    }
                }
            }
            Tab::Fix => {
                c.text(p.x + 16, y0, "Remove spots", Size::Small, true, TEXT_DIM);
                for (i, l) in ["Paint over a spot, a wire or a stranger:", "it's covered with a matching part of", "the photo, blended in so no edge shows."].iter().enumerate() {
                    c.text(p.x + 16, y0 + 24 + i as i32 * 20, l, Size::Small, false, TEXT_DIM);
                }
                let n = self.spots.len();
                let done = match n {
                    0 => String::from("Nothing painted over yet"),
                    1 => String::from("1 spot covered (Undo takes it back)"),
                    _ => format!("{} spots covered (Undo takes back the last)", n),
                };
                c.text(p.x + 16, self.slider_track(r, 0).y + 22, &done, Size::Small, false, TEXT_DIM);
                let ok = n > 0;
                button(c, Self::another_btn(r), "Try another cover", if ok { BTN } else { DISABLED }, if ok { TEXT } else { TEXT_DIM });
                c.text(p.x + 16, Self::fix_btn(r, 0).y - 26, "Old photos", Size::Small, true, TEXT_DIM);
                let e = self.edits;
                for (i, (label, on)) in [("Dust and hairs", e.dust), ("Faded colours", e.faded)].iter().enumerate() {
                    let text = format!("{}: {}", label, if *on { "taken out" } else { "off" });
                    let text = if i == 1 && *on { format!("{}: brought back", label) } else { text };
                    button(c, Self::fix_btn(r, i as i32), &text, if *on { crate::gfx::accent() } else { BTN }, TEXT);
                }
                let note = Self::fix_btn(r, 1).y + 50;
                c.text(p.x + 16, note, "For scanned prints. A far-off bird can", Size::Small, false, TEXT_DIM);
                c.text(p.x + 16, note + 20, "look like dust: check Before / after.", Size::Small, false, TEXT_DIM);
            }
            Tab::Presets => {
                let chosen = self.edits.preset as usize;
                let original = self.edits.is_original();
                let cells: Vec<Rect> = (0..PRESETS.len()).map(|i| Self::preset_cell(r, i)).collect();
                let thumbs = self.preset_thumbs(r);
                for (i, cell) in cells.iter().enumerate() {
                    if chosen == i && (i != 0 || !original) {
                        c.round_rect(cell.x - 3, cell.y - 3, cell.w + 6, cell.h + 6, 8, crate::gfx::accent());
                    }
                    c.round_rect(cell.x, cell.y, cell.w, cell.h, 6, rgb(44, 48, 56));
                    let t = &thumbs[i];
                    let room = cell.h - 26;
                    if t.h as i32 <= room {
                        c.draw_image(t, cell.x + (cell.w - t.w as i32) / 2, cell.y + 3 + (room - t.h as i32) / 2);
                    }
                    c.text_centered(cell.x + cell.w / 2, cell.y + cell.h - 21, PRESETS[i].name, Size::Small, false, TEXT);
                }
            }
            _ => {}
        }
        if self.has_original && self.tab != Tab::Presets {
            button(c, Self::revert_btn(r), "Revert to original", BTN, TEXT);
        }
    }

    fn draw_dialog(&self, c: &mut Canvas, r: Rect) {
        c.fill_rect_alpha(r.x, r.y, r.w, r.h, 0, 130);
        let d = Self::dialog(r);
        c.round_rect_alpha(d.x + 3, d.y + 6, d.w, d.h, 12, 0, 90);
        c.round_rect(d.x, d.y, d.w, d.h, 12, rgb(255, 255, 255));
        let ink = rgb(40, 44, 52);
        let dim = rgb(110, 116, 126);
        c.text(d.x + 24, d.y + 22, "Save edited photo", Size::Medium, true, ink);
        if !self.can_save {
            c.text(d.x + 24, d.y + 62, "Edited photos are saved in Theos storage.", Size::Small, false, ink);
            c.text(d.x + 24, d.y + 82, "Set it up in Disks (\"Set up Theos storage\") first.", Size::Small, false, ink);
            button(c, Self::dlg_cancel(r), "OK", rgb(226, 230, 236), ink);
            return;
        }
        let why = if self.can_replace {
            "The original can always be restored with \"Revert to original\"."
        } else {
            "This photo isn't in Theos storage, so it can only be saved as a copy."
        };
        c.text(d.x + 24, d.y + 62, why, Size::Small, false, dim);
        button(c, Self::dlg_copy(r), "Save as a new copy", crate::gfx::accent(), rgb(255, 255, 255));
        let (bg, fg) = if self.can_replace { (rgb(226, 230, 236), ink) } else { (rgb(242, 244, 247), rgb(190, 194, 200)) };
        button(c, Self::dlg_replace(r), "Replace original", bg, fg);
        button(c, Self::dlg_cancel(r), "Cancel", rgb(226, 230, 236), ink);
    }

    // ---- input ------------------------------------------------------------------------

    fn undo(&mut self) -> EditorAction {
        match self.history.pop() {
            Some((e, n)) => {
                self.edits = e;
                if n < self.spots.len() {
                    self.tried.clear();
                }
                self.spots_reset(n);
                EditorAction::Redraw
            }
            None => EditorAction::None,
        }
    }

    fn set_aspect(&mut self, a: Aspect) {
        self.aspect = a;
        let c = self.crop_for(a);
        self.change(|e| e.crop = c);
    }

    fn auto(&mut self) {
        self.prepare();
        let framed = edit::geometry(self.source(), &self.edits, true);
        let e = edit::auto(&framed, &self.edits);
        self.change(|x| *x = e);
    }

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect) -> EditorAction {
        if self.dialog {
            if self.can_save && Self::dlg_copy(r).contains(x, y) {
                self.dialog = false;
                return EditorAction::Save(SaveChoice::Copy, self.edits, self.spots.clone());
            }
            if self.can_save && self.can_replace && Self::dlg_replace(r).contains(x, y) {
                self.dialog = false;
                return EditorAction::Save(SaveChoice::Replace, self.edits, self.spots.clone());
            }
            if Self::dlg_cancel(r).contains(x, y) || !Self::dialog(r).contains(x, y) {
                self.dialog = false;
                return EditorAction::Redraw;
            }
            return EditorAction::None;
        }
        if Self::cancel_btn(r).contains(x, y) {
            return EditorAction::Cancel;
        }
        if Self::save_btn(r).contains(x, y) {
            self.dialog = true;
            return EditorAction::Redraw;
        }
        if Self::undo_btn(r).contains(x, y) {
            return self.undo();
        }
        if Self::before_btn(r).contains(x, y) {
            self.before = !self.before;
            return EditorAction::Redraw;
        }
        if Self::reset_btn(r).contains(x, y) {
            self.aspect = Aspect::Free;
            if !self.edits.is_original() || !self.spots.is_empty() {
                self.history.push((self.edits, self.spots.len()));
                self.edits = Edits::default();
                self.spots_reset(0);
            }
            return EditorAction::Redraw;
        }
        if self.tab != Tab::Crop {
            for i in 0..3 {
                if Self::zoom_btn(r, i).contains(x, y) {
                    let area = Self::image_area(r);
                    let (cx, cy) = (area.x + area.w / 2, area.y + area.h / 2);
                    match i {
                        0 => self.zoom_step(false, cx, cy, r),
                        1 => self.zoom_toggle(cx, cy, r),
                        _ => self.zoom_step(true, cx, cy, r),
                    };
                    return EditorAction::Redraw;
                }
            }
            if self.zoomed() && self.map_rect(r).contains(x, y) {
                self.drag = Some(Drag::Map);
                self.on_drag(x, y, r);
                return EditorAction::Redraw;
            }
            // The background blurred: a click on the photo says what stays sharp.
            if self.tab == Tab::Effects && self.edits.blur > 0 && !self.space && Self::image_area(r).contains(x, y) {
                let (u, v) = self.screen_to_parts(r, x, y);
                if (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
                    let f = ((u * FULL as f32) as u16, (v * FULL as f32) as u16);
                    self.change(|e| e.focus = f);
                    kprintln!("editor: focus at {:.2} {:.2}", u, v);
                    return EditorAction::Redraw;
                }
            }
            // Holding Space, or anywhere but the Fix tab: dragging the zoomed photo moves it.
            if self.zoomed() && Self::image_area(r).contains(x, y) && (self.space || self.tab != Tab::Fix) {
                self.drag = Some(Drag::Pan { mx: x, my: y, start: self.centre });
                return EditorAction::None;
            }
        }
        if Self::auto_btn(r).contains(x, y) {
            self.auto();
            return EditorAction::Redraw;
        }
        if self.has_original && self.tab != Tab::Presets && Self::revert_btn(r).contains(x, y) {
            return EditorAction::Revert;
        }
        for (i, (t, _)) in TABS.iter().enumerate() {
            if Self::tab_rect(r, i).contains(x, y) {
                self.tab = *t;
                self.page_edit = None;
                return EditorAction::Redraw;
            }
        }
        // Sliders (double-click puts one back to zero).
        for (k, f) in fields(self.tab).iter().enumerate() {
            let t = self.slider_track(r, k);
            if Rect::new(t.x - 12, t.y - 16, t.w + 24, t.h + 30).contains(x, y) {
                let now = TICKS.load(Relaxed);
                let double = matches!(self.last_slider, Some((g, at)) if g == *f && crate::clicks::double(at, now));
                self.last_slider = Some((*f, now));
                if double {
                    let f = *f;
                    if f == Field::Brush {
                        self.brush = BRUSH;
                    } else {
                        self.change(|e| f.set(e, 0));
                    }
                    return EditorAction::Redraw;
                }
                self.drag_start = Some(self.edits);
                self.drag = Some(Drag::Slider(*f));
                self.on_drag(x, y, r);
                return EditorAction::Redraw;
            }
        }
        match self.tab {
            Tab::Fix => {
                if Self::another_btn(r).contains(x, y) {
                    if !self.spots.is_empty() {
                        self.another_cover();
                    }
                    return EditorAction::Redraw;
                }
                if Self::fix_btn(r, 0).contains(x, y) {
                    self.change(|e| e.dust = !e.dust);
                    return EditorAction::Redraw;
                }
                if Self::fix_btn(r, 1).contains(x, y) {
                    self.change(|e| e.faded = !e.faded);
                    return EditorAction::Redraw;
                }
                let p = self.shown_rect(r);
                if p.contains(x, y) && !self.before && !(self.space && self.zoomed()) {
                    self.paint_rect = p;
                    self.paint_map = self.view_map(r);
                    self.stroke = alloc::vec![(x, y)];
                    self.drag = Some(Drag::Paint);
                    return EditorAction::Redraw;
                }
            }
            Tab::Color => {
                if self.bw_btn(r).contains(x, y) {
                    self.change(|e| e.bw = !e.bw);
                    return EditorAction::Redraw;
                }
                if self.wb_btn(r).contains(x, y) {
                    // From the photo as framed, before any colour is changed.
                    self.update(r);
                    let (t, m) = edit::auto_white(&self.cache.as_ref().unwrap().base);
                    self.change(|e| {
                        e.temperature = t;
                        e.tint = m;
                    });
                    return EditorAction::Redraw;
                }
            }
            Tab::Presets => {
                for i in 0..PRESETS.len() {
                    if Self::preset_cell(r, i).contains(x, y) {
                        self.change(|e| edit::apply_preset(e, i));
                        kprintln!("editor: preset {}", PRESETS[i].name);
                        return EditorAction::Redraw;
                    }
                }
            }
            Tab::Crop if self.page_edit.is_some() => {
                if Self::page_btn(r, 1).contains(x, y) {
                    self.finish_page();
                    return EditorAction::Redraw;
                }
                if Self::page_btn(r, 2).contains(x, y) {
                    self.page_edit = None;
                    return EditorAction::Redraw;
                }
                let p = self.preview_rect(r);
                let c = self.page_edit.unwrap();
                if let Some(k) = c.iter().position(|&(u, v)| (x - (p.x + (u * p.w as f32) as i32)).abs() <= 16 && (y - (p.y + (v * p.h as f32) as i32)).abs() <= 16) {
                    self.drag = Some(Drag::PageCorner(k as u8));
                    return EditorAction::None;
                }
            }
            Tab::Crop => {
                if self.edits.page.is_some() {
                    if Self::page_btn(r, 1).contains(x, y) {
                        self.start_page();
                        return EditorAction::Redraw;
                    }
                    if Self::page_btn(r, 2).contains(x, y) {
                        self.aspect = Aspect::Free;
                        self.change(|e| {
                            e.page = None;
                            e.crop = Crop::ALL;
                        });
                        return EditorAction::Redraw;
                    }
                } else if Self::level_btn(r).contains(x, y) && self.page_edit.is_none() {
                    self.level();
                    return EditorAction::Redraw;
                } else if Self::page_btn(r, 2).contains(x, y) {
                    self.start_page();
                    return EditorAction::Redraw;
                }
                for i in 0..3 {
                    if Self::rotate_btn(r, i).contains(x, y) {
                        match i {
                            0 => self.change(|e| e.rotate(false)),
                            1 => self.change(|e| e.rotate(true)),
                            _ => self.change(|e| e.mirror()),
                        }
                        return EditorAction::Redraw;
                    }
                }
                for (i, a) in Aspect::ALL.iter().enumerate() {
                    if Self::aspect_btn(r, i as i32).contains(x, y) {
                        self.set_aspect(*a);
                        return EditorAction::Redraw;
                    }
                }
                let cr = self.crop_screen(r);
                let corners = [(cr.x, cr.y), (cr.x + cr.w, cr.y), (cr.x, cr.y + cr.h), (cr.x + cr.w, cr.y + cr.h)];
                if let Some(k) = corners.iter().position(|&(hx, hy)| (x - hx).abs() <= 14 && (y - hy).abs() <= 14) {
                    self.drag_start = Some(self.edits);
                    self.drag = Some(Drag::CropCorner(k as u8));
                    return EditorAction::None;
                }
                if cr.contains(x, y) {
                    self.drag_start = Some(self.edits);
                    self.drag = Some(Drag::CropMove { mx: x, my: y, start: self.edits.crop });
                    return EditorAction::None;
                }
            }
            _ => {}
        }
        EditorAction::None
    }

    /// Mouse moved with the button held.
    pub fn on_drag(&mut self, x: i32, y: i32, r: Rect) -> bool {
        let Some(d) = self.drag else { return false };
        match d {
            Drag::PageCorner(k) => {
                let p = self.preview_rect(r);
                if let Some(c) = self.page_edit.as_mut() {
                    c[k as usize] = (((x - p.x) as f32 / p.w.max(1) as f32).clamp(0.0, 1.0), ((y - p.y) as f32 / p.h.max(1) as f32).clamp(0.0, 1.0));
                }
                true
            }
            Drag::Slider(f) => {
                let k = fields(self.tab).iter().position(|g| *g == f).unwrap_or(0);
                let t = self.slider_track(r, k);
                let (lo, hi) = f.range();
                let v = lo + ((x - t.x).clamp(0, t.w) as i64 * (hi - lo) as i64 / t.w.max(1) as i64) as i32;
                if f == Field::Brush {
                    let old = self.brush;
                    self.brush = v.clamp(lo, hi);
                    return old != self.brush;
                }
                // Snap to zero near the middle.
                let v = if v.abs() <= (hi - lo) / 100 { 0 } else { v };
                let old = f.get(&self.edits);
                f.set(&mut self.edits, v);
                old != f.get(&self.edits)
            }
            Drag::Pan { mx, my, start } => {
                let (_, b, _, d) = self.view_map(r);
                let old = self.centre;
                self.centre = (start.0 - (x - mx) as f32 * b, start.1 - (y - my) as f32 * d);
                self.clamp_centre(r);
                old != self.centre
            }
            Drag::Map => {
                let m = self.map_rect(r);
                self.centre = (((x - m.x) as f32 / m.w.max(1) as f32).clamp(0.0, 1.0), ((y - m.y) as f32 / m.h.max(1) as f32).clamp(0.0, 1.0));
                self.clamp_centre(r);
                true
            }
            Drag::Paint => {
                let p = self.paint_rect;
                let (x, y) = (x.clamp(p.x, p.x + p.w - 1), y.clamp(p.y, p.y + p.h - 1));
                self.pointer = Some((x, y));
                match self.stroke.last() {
                    Some(&(lx, ly)) if (x - lx).abs() + (y - ly).abs() < 3 => false,
                    _ => {
                        self.stroke.push((x, y));
                        true
                    }
                }
            }
            Drag::CropMove { mx, my, start } => {
                let p = self.preview_rect(r);
                let (pw, ph) = (p.w.max(1) as i64, p.h.max(1) as i64);
                let dx = ((x - mx) as i64 * FULL as i64 / pw) as i32;
                let dy = ((y - my) as i64 * FULL as i64 / ph) as i32;
                let nx = (start.x as i32 + dx).clamp(0, (FULL - start.w) as i32) as u32;
                let ny = (start.y as i32 + dy).clamp(0, (FULL - start.h) as i32) as u32;
                let old = self.edits.crop;
                self.edits.crop = Crop { x: nx, y: ny, ..start };
                old != self.edits.crop
            }
            Drag::CropCorner(k) => {
                let p = self.preview_rect(r);
                let (pw, ph) = (p.w.max(1) as i64, p.h.max(1) as i64);
                let fx = (((x - p.x) as i64 * FULL as i64 / pw).clamp(0, FULL as i64)) as i32;
                let fy = (((y - p.y) as i64 * FULL as i64 / ph).clamp(0, FULL as i64)) as i32;
                let c = self.edits.crop;
                // The opposite corner stays put.
                let (ox, oy) = match k {
                    0 => (c.x + c.w, c.y + c.h),
                    1 => (c.x, c.y + c.h),
                    2 => (c.x + c.w, c.y),
                    _ => (c.x, c.y),
                };
                let (ox, oy) = (ox as i32, oy as i32);
                let min = 500; // 5%
                let mut w = (fx - ox).abs().max(min);
                let mut h = (fy - oy).abs().max(min);
                // Keep the shape for fixed aspect ratios (ratio is in pixels).
                let shape = match self.aspect {
                    Aspect::Original => {
                        let (tw, th) = self.turned();
                        Some((tw as i64, th as i64))
                    }
                    a => a.ratio().map(|q| {
                        let (tw, th) = self.turned();
                        if tw >= th {
                            (q as i64, 1000)
                        } else {
                            (1000, q as i64)
                        }
                    }),
                };
                if let Some((sw, sh)) = shape {
                    let (tw, th) = self.turned();
                    let h_for_w = (w as i64 * tw as i64 * sh / (sw * th as i64)) as i32;
                    if h_for_w <= h {
                        h = h_for_w.max(1);
                    } else {
                        w = (h as i64 * th as i64 * sw / (sh * tw as i64)) as i32;
                    }
                }
                let dirx = if k == 0 || k == 2 { -1 } else { 1 };
                let diry = if k == 0 || k == 1 { -1 } else { 1 };
                let x0 = if dirx < 0 { ox - w } else { ox };
                let y0 = if diry < 0 { oy - h } else { oy };
                if x0 < 0 || y0 < 0 || x0 + w > FULL as i32 || y0 + h > FULL as i32 {
                    return false; // would leave the photo
                }
                let old = self.edits.crop;
                self.edits.crop = Crop { x: x0 as u32, y: y0 as u32, w: w as u32, h: h as u32 };
                old != self.edits.crop
            }
        }
    }

    pub fn on_release(&mut self) -> bool {
        let was_straighten = matches!(self.drag, Some(Drag::Slider(Field::Straighten)));
        if matches!(self.drag, Some(Drag::Paint)) {
            self.drag = None;
            self.finish_stroke();
            return true;
        }
        if matches!(self.drag, Some(Drag::Pan { .. } | Drag::Map)) {
            self.drag = None;
            return false;
        }
        if matches!(self.drag, Some(Drag::PageCorner(_))) {
            self.drag = None;
            return true;
        }
        if matches!(self.drag, Some(Drag::Slider(Field::Noise))) {
            // The noise held while dragging: worked out now.
            self.cache = None;
            self.zoom_cache = None;
        }
        self.drag = None;
        if let Some(before) = self.drag_start.take() {
            if before != self.edits {
                self.history.push((before, self.spots.len()));
                return true;
            }
        }
        was_straighten // redraw without the fine grid
    }

    /// The wheel: zoom in (rolled away) or out, round the pointer.
    pub fn on_wheel(&mut self, delta: i8, r: Rect) -> bool {
        if self.dialog || self.tab == Tab::Crop || delta == 0 {
            return false;
        }
        let m = self.mouse;
        self.zoom_step(delta < 0, m.0, m.1, r)
    }

    /// The pointer moved with no button held: in the Fix tab, the brush's circle follows it.
    pub fn on_hover(&mut self, x: i32, y: i32, r: Rect) -> bool {
        self.mouse = (x, y);
        let at = if self.tab == Tab::Fix && !self.dialog && !self.before && !(self.space && self.zoomed()) {
            let p = self.shown_rect(r);
            p.contains(x, y).then_some((x, y))
        } else {
            None
        };
        let changed = at != self.pointer;
        self.pointer = at;
        changed
    }

    pub fn on_key(&mut self, sc: u8) -> EditorAction {
        match sc {
            0x1D => {
                self.ctrl = true;
                return EditorAction::None;
            }
            0x9D => {
                self.ctrl = false;
                return EditorAction::None;
            }
            0x39 => {
                self.space = true;
                return EditorAction::None;
            }
            0xB9 => {
                self.space = false;
                return EditorAction::None;
            }
            _ if sc & 0x80 != 0 => return EditorAction::None,
            _ => {}
        }
        if self.dialog {
            return match sc {
                0x01 => {
                    self.dialog = false;
                    EditorAction::Redraw
                }
                0x1C | 0x2E if self.can_save => {
                    // Enter / C: save as copy
                    self.dialog = false;
                    EditorAction::Save(SaveChoice::Copy, self.edits, self.spots.clone())
                }
                _ => EditorAction::None,
            };
        }
        match sc {
            0x01 => EditorAction::Cancel,
            0x2C if self.ctrl => self.undo(), // Ctrl+Z
            0x1F => {
                // S
                self.dialog = true;
                EditorAction::Redraw
            }
            0x2B => {
                // \ : before / after, like Lightroom
                self.before = !self.before;
                EditorAction::Redraw
            }
            0x1E => {
                self.auto(); // A
                EditorAction::Redraw
            }
            0x13 => {
                self.change(|e| e.rotate(true)); // R
                EditorAction::Redraw
            }
            0x26 => {
                self.change(|e| e.rotate(false)); // L
                EditorAction::Redraw
            }
            0x32 => {
                self.change(|e| e.mirror()); // M
                EditorAction::Redraw
            }
            0x0F => {
                // Tab: next tab
                let i = TABS.iter().position(|(t, _)| *t == self.tab).unwrap_or(0);
                self.tab = TABS[(i + 1) % TABS.len()].0;
                EditorAction::Redraw
            }
            0x02..=0x0B if self.tab == Tab::Presets => {
                let i = (sc - 0x02) as usize;
                if i < PRESETS.len() {
                    self.change(|e| edit::apply_preset(e, i));
                }
                EditorAction::Redraw
            }
            // Z: fit, or the photo's own pixels; - and +: zoom out and in; arrows: move round.
            0x2C if !self.ctrl && self.tab != Tab::Crop => {
                let (r, m) = (self.last_r, self.mouse);
                self.zoom_toggle(m.0, m.1, r);
                EditorAction::Redraw
            }
            0x0C | 0x0D if self.tab != Tab::Crop => {
                let (r, m) = (self.last_r, self.mouse);
                self.zoom_step(sc == 0x0D, m.0, m.1, r);
                EditorAction::Redraw
            }
            0x48 | 0x50 | 0x4B | 0x4D if self.zoomed() => {
                let r = self.last_r;
                let (_, b, _, d) = self.view_map(r);
                let step = Self::image_area(r).w.min(Self::image_area(r).h) as f32 / 4.0;
                match sc {
                    0x48 => self.centre.1 -= step * d,
                    0x50 => self.centre.1 += step * d,
                    0x4B => self.centre.0 -= step * b,
                    _ => self.centre.0 += step * b,
                }
                self.clamp_centre(r);
                EditorAction::Redraw
            }
            // [ and ]: the brush smaller or bigger, as in other photo editors.
            0x1A | 0x1B if self.tab == Tab::Fix => {
                self.brush = (self.brush + if sc == 0x1A { -8 } else { 8 }).clamp(1, 100);
                EditorAction::Redraw
            }
            0x02..=0x07 if self.tab == Tab::Crop => {
                self.set_aspect(Aspect::ALL[(sc - 0x02) as usize]);
                EditorAction::Redraw
            }
            _ => EditorAction::None,
        }
    }
}
