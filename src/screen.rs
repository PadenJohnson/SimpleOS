//! 32-bpp linear framebuffer access, and putting the desktop on it: as is, enlarged by whole
//! or half steps (text size), or smoothly scaled into part of the screen (a lower resolution
//! shown the way a monitor would, with black bars if its shape differs).
//!
//! Writing to the graphics card's memory is far slower than to ordinary memory, so `present`
//! remembers the last picture and sends only what changed (typing a letter sends a few rows
//! of a few words, not the whole screen). What it finds is the frame's change map too
//! (`Track::Mark`, `math::diff::TileMap`): worked out here once, the second monitor (showing
//! the same) and the Recording Studio use it rather than look at the whole screen again.

use alloc::vec::Vec;
use core::cell::{Cell, RefCell};
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use crate::intelgt::{can, Can, Engine};
use limine::framebuffer::Framebuffer;

#[derive(Clone, Copy)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// Night light: each channel's gain (of 256) as pixels go to the screen; all 256 is off. (The
/// desktop works out the gains from the light's temperature: `math::colour::screen_gains`.)
static TINT: [AtomicU32; 3] = [AtomicU32::new(256), AtomicU32::new(256), AtomicU32::new(256)];

/// Set the night light's gains; true if they changed (everything on the screen then needs
/// sending again).
pub fn set_tint(g: [u32; 3]) -> bool {
    let mut changed = false;
    for (t, v) in TINT.iter().zip(g) {
        changed |= t.swap(v.min(256), Relaxed) != v.min(256);
    }
    changed
}

/// The display engine does the night light itself (`intel::set_night`): nothing to do here.
static TINT_BY_ENGINE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Whether the display engine does the night light; true if that changed.
pub fn set_tint_by_engine(on: bool) -> bool {
    TINT_BY_ENGINE.swap(on, Relaxed) != on
}

#[inline]
fn tint() -> Option<[u32; 3]> {
    if TINT_BY_ENGINE.load(Relaxed) {
        return None;
    }
    let g = [TINT[0].load(Relaxed), TINT[1].load(Relaxed), TINT[2].load(Relaxed)];
    if g == [256; 3] { None } else { Some(g) }
}

/// A desktop pixel as the night light shows it.
#[inline]
fn tinted(p: u32, g: [u32; 3]) -> u32 {
    ((((p >> 16) & 255) * g[0]) >> 8) << 16 | ((((p >> 8) & 255) * g[1]) >> 8) << 8 | ((p & 255) * g[2]) >> 8
}

/// A row sent through `put` a piece at a time, each piece first warmed by the night light
/// (into a buffer on the stack: nothing allocated for each row).
#[inline]
fn tinted_pieces(src: &[u32], g: [u32; 3], mut put: impl FnMut(usize, &[u32])) {
    let mut buf = [0u32; 256];
    let mut at = 0;
    while at < src.len() {
        let n = (src.len() - at).min(buf.len());
        for (b, &p) in buf[..n].iter_mut().zip(&src[at..at + n]) {
            *b = tinted(p, g);
        }
        put(at, &buf[..n]);
        at += n;
    }
}

/// A colour as the night light shows it (for what's drawn straight to the screen: the pointer).
pub fn shown(c: Rgb) -> Rgb {
    match tint() {
        None => c,
        Some(g) => Rgb(((c.0 as u32 * g[0]) >> 8) as u8, ((c.1 as u32 * g[1]) >> 8) as u8, ((c.2 as u32 * g[2]) >> 8) as u8),
    }
}

/// What was sent last: how it was laid out, and the desktop picture itself.
struct Last {
    part: (usize, usize, usize, usize),
    scale: u32,
    dst: (usize, usize, usize, usize),
    px: Store,
}

/// Where the last picture is kept: ordinary memory, or memory the graphics chip's blitter
/// reads (it then copies what changed to the screen itself: `Screen::set_engine`).
enum Store {
    Heap(Vec<u32>),
    Chip(crate::intelgt::Mem, usize),
}

impl core::ops::Deref for Store {
    type Target = [u32];
    fn deref(&self) -> &[u32] {
        match self {
            Store::Heap(v) => v,
            Store::Chip(m, n) => &m.words()[..*n],
        }
    }
}

impl core::ops::DerefMut for Store {
    fn deref_mut(&mut self) -> &mut [u32] {
        match self {
            Store::Heap(v) => v,
            Store::Chip(m, n) => &mut m.words_mut()[..*n],
        }
    }
}

/// What `present_tracked` does with the frame's change map (canvas coordinates).
pub enum Track<'a> {
    /// Nothing.
    None,
    /// Mark in it what changed (the rows compared and found different, or everything when
    /// it all had to be sent).
    Mark(&'a mut TileMap),
    /// Only its tiles can have changed (another screen showing the same compared already):
    /// look only there, and at areas `forget` asked to send again.
    Hint(&'a TileMap),
}

use crate::math::diff::TileMap;

/// A rectangle of a canvas: what one screen shows of the desktop.
#[derive(Clone, Copy)]
struct Src<'a> {
    px: &'a [u32],
    stride: usize,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

impl<'a> Src<'a> {
    fn row(&self, y: usize) -> &'a [u32] {
        let o = (self.y + y) * self.stride + self.x;
        &self.px[o..o + self.w]
    }
}

pub struct Screen {
    base: Cell<*mut u8>,
    pub width: usize,
    pub height: usize,
    pitch: usize, // bytes per row
    r_shift: u8,
    g_shift: u8,
    b_shift: u8,
    last: RefCell<Option<Last>>,
    /// Two frames shown in turn (`set_flip`), or one.
    flip: RefCell<Option<Flip>>,
    /// Pixels written to the card, and how many a full-screen copy each time would have taken
    /// (for the diagnostics log).
    written: Cell<u64>,
    full: Cell<u64>,
    /// Areas (canvas x, y, w, h) `forget` asked to send again, looked at even with a hint.
    forgotten: RefCell<Vec<(usize, usize, usize, usize)>>,
    /// Pictures sent from a hint; every so often the whole part is compared anyway, to catch
    /// a change the hint missed (said in the log).
    hinted: Cell<u64>,
    /// The graphics chip puts the desktop on this screen (`intelgt`): where, and the last job
    /// that did (finished before the processor writes the screen or the kept picture). The
    /// blitter's when the desktop is shown as it's drawn, the render engine's when at
    /// another size (`intelrender`).
    engine: Cell<Option<crate::intelgt::Target>>,
    pending: Cell<Option<(Engine, u32)>>,
}

/// The real screen and the two frames of "testflip".
static mut TEST_FLIP: (*mut u8, [*mut u8; 2], usize) = (core::ptr::null_mut(), [core::ptr::null_mut(); 2], 0);

/// Two frames the display engine shows in turn: each picture is sent to the one not being
/// shown (`base`), then the engine is told to show it from the next refresh, so a picture is
/// never seen half sent (no tearing). The frame it was showing is then a picture behind: the
/// rows that changed are sent to it too the next time.
struct Flip {
    /// The frame being shown, and which of the engine's two `base` is.
    other: *mut u8,
    which: usize,
    /// Show frame `i` from the next refresh; wait until it is (false: it wasn't, in time).
    show: fn(usize) -> bool,
    wait: fn(usize) -> bool,
    /// Rows (of the canvas part) the frame being drawn hasn't had yet; a flip under way.
    pending: Vec<(usize, usize, usize)>,
    flipping: bool,
}

/// Rows of changes (y, x0, x1) put together: each row once, from the first change to the last.
fn merge_rows(a: &mut Vec<(usize, usize, usize)>, b: &[(usize, usize, usize)]) {
    a.extend_from_slice(b);
    a.sort_unstable();
    let mut out: Vec<(usize, usize, usize)> = Vec::with_capacity(a.len());
    for &(y, x0, x1) in a.iter() {
        match out.last_mut() {
            Some(l) if l.0 == y => {
                l.1 = l.1.min(x0);
                l.2 = l.2.max(x1);
            }
            _ => out.push((y, x0, x1)),
        }
    }
    *a = out;
}

/// Columns x0..x1 of rows y0..y1 (end exclusive).
#[derive(Clone, Copy, Debug)]
struct Area {
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
}

impl Screen {
    pub fn new(fb: &Framebuffer) -> Option<Self> {
        if fb.bpp() != 32 {
            return None;
        }
        Some(Self {
            base: Cell::new(fb.addr() as *mut u8),
            width: fb.width() as usize,
            height: fb.height() as usize,
            pitch: fb.pitch() as usize,
            r_shift: fb.red_mask_shift(),
            g_shift: fb.green_mask_shift(),
            b_shift: fb.blue_mask_shift(),
            last: RefCell::new(None),
            flip: RefCell::new(None),
            written: Cell::new(0),
            full: Cell::new(0),
            forgotten: RefCell::new(Vec::new()),
            hinted: Cell::new(0),
            engine: Cell::new(None),
            pending: Cell::new(None),
        })
    }

    /// A picture in memory a driver set up itself (a second monitor): 32 bits a pixel,
    /// red, green and blue at these bit positions.
    pub fn raw(base: *mut u8, width: usize, height: usize, pitch: usize, shifts: (u8, u8, u8)) -> Self {
        Self {
            base: Cell::new(base),
            width,
            height,
            pitch,
            r_shift: shifts.0,
            g_shift: shifts.1,
            b_shift: shifts.2,
            last: RefCell::new(None),
            flip: RefCell::new(None),
            written: Cell::new(0),
            full: Cell::new(0),
            forgotten: RefCell::new(Vec::new()),
            hinted: Cell::new(0),
            engine: Cell::new(None),
            pending: Cell::new(None),
        }
    }

    /// The graphics chip's blitter puts the desktop on this screen from now on (when it's
    /// shown as it is: no scaling, no night light warming the pixels on the way).
    pub fn set_engine(&self, t: crate::intelgt::Target) {
        self.settle();
        self.engine.set(Some(t));
        self.invalidate();
    }

    /// The processor puts the desktop on this screen itself from now on (the blitter's way
    /// to it didn't check out).
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (after hibernation: PCs only so far)
    pub fn no_engine(&self) {
        self.settle();
        self.engine.set(None);
        self.invalidate();
    }

    /// The chip's last job here finished (before the processor writes the screen or the kept
    /// picture). If it didn't, that engine is stopped and the processor does its part from
    /// now on: everything if it was the blitter, the scaling if it was the render engine.
    #[inline]
    fn settle(&self) {
        if let Some((engine, job)) = self.pending.take() {
            if !engine.wait(job) {
                if engine == Engine::Blit {
                    self.engine.set(None);
                }
                if let Ok(mut l) = self.last.try_borrow_mut() {
                    *l = None;
                }
            }
        }
    }

    /// Where a `w` x `h` picture goes to fill this screen without changing its shape (black
    /// bars at the sides or top and bottom if needed): (x, y, w, h).
    pub fn fit(&self, w: usize, h: usize) -> (usize, usize, usize, usize) {
        if w == 0 || h == 0 {
            return (0, 0, self.width, self.height);
        }
        if self.width * h <= self.height * w {
            let oh = h * self.width / w;
            (0, (self.height - oh) / 2, self.width, oh)
        } else {
            let ow = w * self.height / h;
            ((self.width - ow) / 2, 0, ow, self.height)
        }
    }

    /// The graphics card switched to another mode (Bochs VBE): new address, size and row length.
    pub fn set_mode(&mut self, base: *mut u8, width: usize, height: usize, pitch: usize) {
        self.settle();
        self.engine.set(None);
        self.base.set(base);
        self.width = width;
        self.height = height;
        self.pitch = pitch;
        *self.last.borrow_mut() = None;
    }

    pub fn base_addr(&self) -> u64 {
        self.base.get() as u64
    }

    /// Bytes per row.
    pub fn pitch(&self) -> usize {
        self.pitch
    }

    /// Where red, green and blue are in a pixel (bit positions).
    pub fn shifts(&self) -> (u8, u8, u8) {
        (self.r_shift, self.g_shift, self.b_shift)
    }

    /// Something else drew on the screen: the next `present` sends everything.
    pub fn invalidate(&self) {
        self.settle();
        *self.last.borrow_mut() = None;
    }

    /// (pixels written, pixels a full copy each time would have written) since the start.
    pub fn traffic(&self) -> (u64, u64) {
        (self.written.get(), self.full.get())
    }

    /// Paint the whole screen black (around a scaled desktop).
    pub fn clear(&self) {
        self.settle();
        self.on_both(|| {
            for row in 0..self.height {
                let dst = unsafe { self.base.get().add(row * self.pitch) as *mut u32 };
                for i in 0..self.width {
                    unsafe { ptr::write_volatile(dst.add(i), 0) };
                }
            }
        });
        self.invalidate();
    }

    /// Boot option "testflip": two frames in ordinary memory, "shown" by copying the one to
    /// show onto the real screen, to check that flipping between two frames sends every
    /// change to both (what a display engine that flips needs, tried where there's none).
    pub fn test_flip(&self) {
        self.settle();
        self.engine.set(None);
        let bytes = self.pitch * self.height;
        let a = alloc::vec![0u8; bytes].leak().as_mut_ptr();
        let b = alloc::vec![0u8; bytes].leak().as_mut_ptr();
        unsafe {
            TEST_FLIP = (self.base.get(), [a, b], bytes);
        }
        self.set_flip(a, 0, b, |i| {
            // SAFETY: set once, before any present.
            unsafe {
                let (real, bufs, n) = TEST_FLIP;
                ptr::copy_nonoverlapping(bufs[i], real, n);
            }
            true
        }, |_| true);
        kprintln!("display: testing two frames shown in turn");
    }

    /// Let the crash screen draw here too.
    pub fn register_for_crashes(&self) {
        crate::crash::set_framebuffer(self.base.get(), self.width, self.height, self.pitch, self.r_shift, self.g_shift, self.b_shift);
    }

    /// Convert an RGB colour into the framebuffer's native pixel format.
    pub fn pack(&self, c: Rgb) -> u32 {
        ((c.0 as u32) << self.r_shift) | ((c.1 as u32) << self.g_shift) | ((c.2 as u32) << self.b_shift)
    }

    /// The RGB colour of a pixel in the framebuffer's format.
    pub fn unpack(&self, px: u32) -> Rgb {
        Rgb((px >> self.r_shift) as u8, (px >> self.g_shift) as u8, (px >> self.b_shift) as u8)
    }

    fn native(&self) -> bool {
        self.r_shift == 16 && self.g_shift == 8 && self.b_shift == 0
    }

    #[inline]
    fn conv(&self, p: u32) -> u32 {
        if self.native() {
            p
        } else {
            self.pack(Rgb((p >> 16) as u8, (p >> 8) as u8, p as u8))
        }
    }

    /// Show two frames in turn: `back` (frame `which`) drawn into, `front` the frame being
    /// shown now. Everything is sent again next time.
    pub fn set_flip(&self, back: *mut u8, which: usize, front: *mut u8, show: fn(usize) -> bool, wait: fn(usize) -> bool) {
        self.settle();
        self.engine.set(None);
        self.base.set(back);
        *self.flip.borrow_mut() = Some(Flip { other: front, which, show, wait, pending: Vec::new(), flipping: false });
        self.invalidate();
    }

    /// `f` done on the frame being shown (when there are two), as well as on the other: what's
    /// drawn straight to the screen (the pointer, the magnifier's lens) shows at once and is in
    /// both.
    fn on_both(&self, f: impl Fn()) {
        f();
        let front = self.flip.borrow().as_ref().map(|fl| fl.other);
        if let Some(front) = front {
            let back = self.base.get();
            self.base.set(front);
            f();
            self.base.set(back);
        }
    }

    #[inline]
    pub fn put(&self, x: usize, y: usize, px: u32) {
        if self.flip.borrow().is_some() {
            return self.on_both(|| self.put_one(x, y, px));
        }
        self.put_one(x, y, px);
    }

    #[inline]
    fn put_one(&self, x: usize, y: usize, px: u32) {
        self.settle();
        if x < self.width && y < self.height {
            unsafe {
                ptr::write_volatile(self.base.get().add(y * self.pitch + x * 4) as *mut u32, px);
            }
        }
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize) -> u32 {
        self.settle();
        // (What's shown: the frame being shown, when there are two.)
        let base = self.flip.borrow().as_ref().map_or(self.base.get(), |f| f.other);
        if x < self.width && y < self.height {
            unsafe { ptr::read_volatile(base.add(y * self.pitch + x * 4) as *const u32) }
        } else {
            0
        }
    }

    /// Write converted pixels to row `y` from column `x`.
    /// Write pixels (desktop colours) straight to row `y` from column `x`, past what `present`
    /// keeps track of (the magnifier's lens; `forget` the area afterwards).
    pub fn put_row(&self, y: usize, x: usize, src: &[u32]) {
        self.settle();
        self.on_both(|| self.write_row(y, x, src));
    }

    /// Forget what was sent for `area` (x, y, w, h of the canvas), so the next `present_area`
    /// sends it again (after something was drawn over it straight to the screen).
    pub fn forget(&self, area: (usize, usize, usize, usize)) {
        self.settle();
        let mut last = self.last.borrow_mut();
        let Some(l) = last.as_mut() else { return };
        let (px, py, pw, ph) = l.part;
        let x0 = area.0.saturating_sub(px).min(pw);
        let x1 = (area.0 + area.2).saturating_sub(px).min(pw);
        let y0 = area.1.saturating_sub(py).min(ph);
        let y1 = (area.1 + area.3).saturating_sub(py).min(ph);
        for y in y0..y1 {
            l.px[y * pw + x0..y * pw + x1].fill(0xFFFF_FFFF);
        }
        drop(last);
        self.forgotten.borrow_mut().push(area);
    }

    fn write_row(&self, y: usize, x: usize, src: &[u32]) {
        let n = src.len().min(self.width.saturating_sub(x));
        if y >= self.height || n == 0 {
            return;
        }
        match tint() {
            Some(g) => tinted_pieces(&src[..n], g, |at, piece| self.put_span(y, x + at, piece)),
            None => self.put_span(y, x, &src[..n]),
        }
        self.written.set(self.written.get() + n as u64);
    }

    /// Pixels to row `y` from column `x` (already clipped to the screen).
    #[inline]
    fn put_span(&self, y: usize, x: usize, src: &[u32]) {
        let dst = unsafe { self.base.get().add(y * self.pitch + x * 4) as *mut u32 };
        if self.native() {
            unsafe { ptr::copy_nonoverlapping(src.as_ptr(), dst, src.len()) };
        } else {
            for (i, &p) in src.iter().enumerate() {
                unsafe { ptr::write_volatile(dst.add(i), self.conv(p)) };
            }
        }
    }

    /// Put the desktop canvas on the screen in `dst` (x, y, w, h): directly when it fills the
    /// screen at a whole/half text scale, otherwise smoothly scaled. Only what changed since
    /// the last time is sent.
    pub fn present(&self, c: &crate::gfx::Canvas, scale: u32, dst: (usize, usize, usize, usize)) {
        self.present_part(c, (0, 0, c.w, c.h), scale, dst);
    }

    /// Put part of the canvas (x, y, w, h: this screen's share of an extended desktop) on
    /// the screen in `dst`, as `present` does with all of it.
    pub fn present_part(&self, c: &crate::gfx::Canvas, part: (usize, usize, usize, usize), scale: u32, dst: (usize, usize, usize, usize)) {
        self.present_area(c, part, scale, dst, None);
    }

    /// `present_part`, when only `area` (x, y, w, h in the canvas) can have changed: only
    /// there is compared with what was sent (a playing video doesn't make the whole desktop
    /// be looked at again).
    pub fn present_area(&self, c: &crate::gfx::Canvas, part: (usize, usize, usize, usize), scale: u32, dst: (usize, usize, usize, usize), area: Option<(usize, usize, usize, usize)>) {
        self.present_tracked(c, part, scale, dst, area, Track::None);
    }

    /// `present_area`, with the frame's change map: marked with what this screen found
    /// changed, or used as the hint of where to look.
    pub fn present_tracked(&self, c: &crate::gfx::Canvas, part: (usize, usize, usize, usize), scale: u32, dst: (usize, usize, usize, usize), area: Option<(usize, usize, usize, usize)>, mut track: Track) {
        self.settle();
        let forgotten = core::mem::take(&mut *self.forgotten.borrow_mut());
        let (px_, py_) = (part.0.min(c.w), part.1.min(c.h));
        let part = (px_, py_, part.2.min(c.w - px_), part.3.min(c.h - py_));
        if part.2 == 0 || part.3 == 0 {
            return;
        }
        let src = Src { px: &c.px, stride: c.w, x: part.0, y: part.1, w: part.2, h: part.3 };
        self.full.set(self.full.get() + (dst.2 * dst.3) as u64);
        let direct = dst == (0, 0, self.width, self.height) && src.w * scale as usize / 2 == self.width && src.h * scale as usize / 2 == self.height;
        // Which rows changed, and where in them (in the part).
        // Two frames: the one to draw must not still be shown (the last flip finished).
        if let Some(fl) = self.flip.borrow_mut().as_mut() {
            if fl.flipping {
                fl.flipping = false;
                if !(fl.wait)(fl.which ^ 1) {
                    kprintln!("display: a frame wasn't shown in time; one frame from now on");
                }
            }
        }
        let mut last = self.last.borrow_mut();
        let same_layout = last.as_ref().is_some_and(|l| l.part == part && l.scale == scale && l.dst == dst);
        let mut rows: Vec<(usize, usize, usize)> = Vec::new();
        if same_layout {
            let l = last.as_mut().unwrap();
            // The rows and columns to look at, in the part's own coordinates.
            let (y0, y1, c0, c1) = match area {
                Some((ax, ay, aw, ah)) => (
                    ay.saturating_sub(part.1).min(src.h),
                    (ay + ah).saturating_sub(part.1).min(src.h),
                    ax.saturating_sub(part.0).min(src.w),
                    (ax + aw).saturating_sub(part.0).min(src.w),
                ),
                None => (0, src.h, 0, src.w),
            };
            if c0 >= c1 {
                return;
            }
            // Where to look in each row: all of c0..c1, or with a hint only its tiles' columns
            // (and what `forget` asked for). Every 256th hinted picture is compared whole, to
            // see that the hint held.
            let mut look: Vec<Option<(usize, usize)>> = Vec::new();
            let mut checking = false;
            if let Track::Hint(map) = &track {
                let n = self.hinted.get() + 1;
                self.hinted.set(n);
                checking = n % 256 == 0;
                if !checking {
                    look = alloc::vec![None; src.h];
                    let mut widen = |y: usize, a: usize, b: usize| {
                        if y < src.h && a < b {
                            look[y] = Some(look[y].map_or((a, b), |(p, q)| (p.min(a), q.max(b))));
                        }
                    };
                    for (x, y, w, h) in map.rects().into_iter().chain(forgotten.iter().copied()) {
                        let (a, b) = (x.saturating_sub(part.0).max(c0), (x + w).saturating_sub(part.0).min(c1));
                        for yy in y.saturating_sub(part.1)..(y + h).saturating_sub(part.1).min(src.h) {
                            widen(yy, a, b);
                        }
                    }
                }
            }
            for y in y0..y1 {
                let (r0, r1) = if look.is_empty() {
                    (c0, c1)
                } else {
                    match look[y] {
                        Some(r) => r,
                        None => continue,
                    }
                };
                let (a, b) = (&src.row(y)[r0..r1], &mut l.px[y * src.w + r0..y * src.w + r1]);
                if crate::math::diff::same(a, b) {
                    continue;
                }
                let x0 = a.iter().zip(b.iter()).position(|(p, q)| p != q).unwrap_or(0);
                let x1 = a.len() - a.iter().rev().zip(b.iter().rev()).position(|(p, q)| p != q).unwrap_or(0);
                b[x0..x1].copy_from_slice(&a[x0..x1]);
                rows.push((y, r0 + x0, r0 + x1));
            }
            if checking {
                if let Track::Hint(map) = &track {
                    let t = crate::math::diff::TILE;
                    let missed = rows.iter().filter(|&&(y, a, b)| (a..b).all(|x| !map.get((part.0 + x) / t, (part.1 + y) / t))).count();
                    if missed > 0 && forgotten.is_empty() {
                        kprintln!("display: the change map missed {} row(s) on a screen showing the same (sent now)", missed);
                    }
                }
            }
            if let Track::Mark(map) = &mut track {
                map.resize(c.w, c.h);
                for &(y, a, b) in &rows {
                    map.mark_span(part.1 + y, part.0 + a, part.0 + b);
                }
            }
            if rows.is_empty() {
                return;
            }
        } else {
            let mut px = Vec::with_capacity(src.w * src.h);
            for y in 0..src.h {
                px.extend_from_slice(src.row(y));
            }
            // Kept where the blitter reads it, when the blitter puts this screen on.
            let n = px.len();
            let px = match self.engine.get() {
                Some(_) if (direct && scale == 2) || can(Can::Rects) => match crate::intelgt::Mem::new(n * 4) {
                    Some(mut m) => {
                        m.words_mut()[..n].copy_from_slice(&px);
                        Store::Chip(m, n)
                    }
                    None => Store::Heap(px),
                },
                _ => Store::Heap(px),
            };
            *last = Some(Last { part, scale, dst, px });
            rows = (0..src.h).map(|y| (y, 0, src.w)).collect();
            if let Track::Mark(map) = &mut track {
                map.resize(c.w, c.h);
                map.mark(part.0 as i64, part.1 as i64, part.2 as i64, part.3 as i64);
            }
        }
        // The graphics chip puts it on the screen, when nothing is done to the pixels on the
        // way that only the processor does (the night light's warmth, two frames in turn).
        let by_chip = self.native() && tint().is_none() && self.flip.borrow().is_none();
        if let (true, Some(t), Some(Last { px: Store::Chip(mem, _), .. })) = (by_chip, self.engine.get(), last.as_ref()) {
            if direct && scale == 2 {
                // Shown as it's drawn: the blitter copies the changed rows, in a few
                // rectangles (rows close together make one: what's between is on the screen
                // already).
                let mut rects: Vec<(u32, u32, u32, u32)> = Vec::new();
                let mut cur: Option<Area> = None;
                for &(y, x0, x1) in &rows {
                    match cur.as_mut() {
                        Some(a) if y <= a.y1 + 4 && (a.x1.max(x1) - a.x0.min(x0)) * (y + 1 - a.y0) <= 2 * ((a.x1 - a.x0) * (a.y1 - a.y0) + (x1 - x0)) + 4096 => {
                            a.x0 = a.x0.min(x0);
                            a.x1 = a.x1.max(x1);
                            a.y1 = y + 1;
                        }
                        _ => {
                            if let Some(a) = cur.take() {
                                rects.push((a.x0 as u32, a.y0 as u32, (a.x1 - a.x0) as u32, (a.y1 - a.y0) as u32));
                            }
                            cur = Some(Area { x0, x1, y0: y, y1: y + 1 });
                        }
                    }
                }
                if let Some(a) = cur {
                    rects.push((a.x0 as u32, a.y0 as u32, (a.x1 - a.x0) as u32, (a.y1 - a.y0) as u32));
                }
                match crate::intelgt::to_screen(&t, mem, (src.w * 4) as u32, &rects, (0, 0)) {
                    Some(job) => {
                        self.pending.set(Some((Engine::Blit, job)));
                        self.written.set(self.written.get() + rects.iter().map(|r| (r.2 * r.3) as u64).sum::<u64>());
                        return;
                    }
                    None => {
                        // The blitter stopped: the processor from now on (these rows too).
                        kprintln!("display: the blitter stopped; the processor puts the desktop on the screen");
                        self.engine.set(None);
                    }
                }
            } else if can(Can::Rects) {
                // Shown at another size (bigger text, a lower resolution): the render engine
                // draws the kept picture onto the screen, enlarged as the processor would
                // (each pixel repeated for bigger text, smoothly for a resolution that isn't
                // the screen's).
                use crate::intelrender::{Blend, Filter, Format, Surf};
                let to = Surf { gtt: t.gtt, w: t.w, h: t.h, pitch: t.pitch, format: Format::Bgra };
                let from = Surf { gtt: mem.gtt(), w: src.w as u32, h: src.h as u32, pitch: (src.w * 4) as u32, format: Format::Bgrx };
                let (dx, dy) = (dst.0.min(self.width), dst.1.min(self.height));
                let (dw, dh) = (dst.2.min(self.width - dx), dst.3.min(self.height - dy));
                let place = if direct { [0.0, 0.0, self.width as f32, self.height as f32] } else { [dx as f32, dy as f32, (dx + dw) as f32, (dy + dh) as f32] };
                let rect = [place[0], place[1], place[2], place[3], 0.0, 0.0, src.w as f32, src.h as f32];
                if dw > 0 && dh > 0 && src.w <= 8192 && src.h <= 8192 {
                    if let Some(job) = crate::intelrender::rects(&to, &from, &[rect], if direct { Filter::Nearest } else { Filter::Linear }, Blend::Copy) {
                        self.pending.set(Some((Engine::Render, job)));
                        self.written.set(self.written.get() + (dw * dh) as u64);
                        return;
                    }
                    kprintln!("display: the render engine stopped; the processor scales the desktop");
                }
            }
        }
        drop(last);
        // Two frames: the rows changed a picture ago go to this one too; then it's shown.
        let fresh = rows.clone();
        let flipping = self.flip.borrow().is_some();
        if flipping {
            let pending = core::mem::take(&mut self.flip.borrow_mut().as_mut().unwrap().pending);
            merge_rows(&mut rows, &pending);
        }
        self.send_rows(src, scale, dst, direct, &rows);
        if flipping {
            let mut fb = self.flip.borrow_mut();
            let fl = fb.as_mut().unwrap();
            crate::cpu::write_fence();
            if (fl.show)(fl.which) {
                let shown = self.base.get();
                self.base.set(fl.other);
                fl.other = shown;
                fl.which ^= 1;
                fl.pending = fresh;
                fl.flipping = true;
            } else {
                // The engine wouldn't: one frame from now on (the one just drawn shown by
                // copying it over the other).
                kprintln!("display: the frame couldn't be shown; one frame from now on");
                let (back, front) = (self.base.get(), fl.other);
                unsafe { ptr::copy_nonoverlapping(back, front, self.pitch * self.height) };
                drop(fb);
                *self.flip.borrow_mut() = None;
            }
        }
    }

    /// Changed rows of the part sent: as they are, or scaled.
    fn send_rows(&self, src: Src, scale: u32, dst: (usize, usize, usize, usize), direct: bool, rows: &[(usize, usize, usize)]) {
        if direct && scale <= 2 {
            // Same size: just the changed part of each changed row.
            for &(y, x0, x1) in rows {
                self.write_row(y, x0, &src.row(y)[x0..x1]);
            }
            return;
        }
        // Scaled: the screen area covering the changed rows, a band at a time (a run of
        // changed rows close together makes one band).
        let mut bands: Vec<Area> = Vec::new();
        for &(y, x0, x1) in rows {
            match bands.last_mut() {
                Some(b) if y <= b.y1 + 2 => {
                    b.y1 = y + 1;
                    b.x0 = b.x0.min(x0);
                    b.x1 = b.x1.max(x1);
                }
                _ => bands.push(Area { x0, x1, y0: y, y1: y + 1 }),
            }
        }
        for b in bands {
            if direct {
                self.blit_scaled_area(src, scale, b);
            } else {
                self.blit_fit_area(src, dst, b);
            }
        }
    }

    /// Enlarge part of a canvas (`a`, in canvas pixels) by `scale` halves (3 = 1.5x, 4 = 2x)
    /// with nearest-neighbour sampling.
    fn blit_scaled_area(&self, c: Src, scale: u32, a: Area) {
        let s = scale as usize;
        // Screen columns and rows whose source falls in the area.
        let ox0 = a.x0 * s / 2;
        let ox1 = (a.x1 * s).div_ceil(2).min(self.width);
        let oy0 = a.y0 * s / 2;
        let oy1 = (a.y1 * s).div_ceil(2).min(self.height);
        if ox0 >= ox1 {
            return;
        }
        let xmap: Vec<usize> = (ox0..ox1).map(|x| (x * 2 / s).min(c.w - 1)).collect();
        let mut line = alloc::vec![0u32; ox1 - ox0];
        let mut last_src = usize::MAX;
        for row in oy0..oy1 {
            let sy = (row * 2 / s).min(c.h - 1);
            if sy != last_src {
                let src = c.row(sy);
                for (d, &sx) in line.iter_mut().zip(&xmap) {
                    *d = src[sx];
                }
                last_src = sy;
            }
            self.write_row(row, ox0, &line);
        }
    }

    /// Scale part of a canvas (`a`) into its place in `dst` with bilinear filtering (what a
    /// monitor does with a resolution that isn't its own). Bands of rows go to all the cores.
    fn blit_fit_area(&self, c: Src, dst: (usize, usize, usize, usize), a: Area) {
        let (dx, dy, dw, dh) = dst;
        let (dw, dh) = (dw.min(self.width.saturating_sub(dx)), dh.min(self.height.saturating_sub(dy)));
        if dw == 0 || dh == 0 || c.w == 0 || c.h == 0 {
            return;
        }
        // Output pixels that blend source pixels of the area (one pixel more each side).
        let ox0 = (a.x0.saturating_sub(1) * dw / c.w).min(dw);
        let ox1 = ((a.x1 + 1) * dw).div_ceil(c.w).min(dw);
        let oy0 = (a.y0.saturating_sub(1) * dh / c.h).min(dh);
        let oy1 = ((a.y1 + 1) * dh).div_ceil(c.h).min(dh);
        if ox0 >= ox1 || oy0 >= oy1 {
            return;
        }
        // Source position of each output column: index and weight of the next one (0..256).
        let xmap: Vec<(usize, u32)> = (ox0..ox1)
            .map(|x| {
                let f = (((x as u64 * 2 + 1) * c.w as u64 * 256) / (dw as u64 * 2)).saturating_sub(128);
                (((f >> 8) as usize).min(c.w - 1), (f & 255) as u32)
            })
            .collect();
        let out = Rows { base: self.base.get() as usize, pitch: self.pitch, width: self.width, height: self.height, shifts: (self.r_shift, self.g_shift, self.b_shift) };
        let rows = oy1 - oy0;
        // Bands of at least 32 rows, about two per core.
        let bands = (crate::smp::threads() * 2).min(rows.div_ceil(32)).max(1);
        let per = rows.div_ceil(bands);
        let xmap = &xmap;
        crate::smp::run(bands, &|b| {
            let (r0, r1) = (oy0 + b * per, (oy0 + (b + 1) * per).min(oy1));
            if r0 < r1 {
                fit_rows(c, dh, xmap, r0, r1, |row, line| out.write(dy + row, dx + ox0, line));
                // Write-combined memory: send this core's last writes on now, not whenever it
                // next writes.
                crate::cpu::write_fence();
            }
        });
        self.written.set(self.written.get() + ((ox1 - ox0) * rows) as u64);
    }
}

/// Where rows of a screen go, for writing from any core (the screen's own bookkeeping
/// stays with the first core).
#[derive(Clone, Copy)]
struct Rows {
    base: usize,
    pitch: usize,
    width: usize,
    height: usize,
    shifts: (u8, u8, u8),
}

impl Rows {
    fn write(&self, y: usize, x: usize, src: &[u32]) {
        let n = src.len().min(self.width.saturating_sub(x));
        if y >= self.height || n == 0 {
            return;
        }
        match tint() {
            Some(g) => tinted_pieces(&src[..n], g, |at, piece| self.put_span(y, x + at, piece)),
            None => self.put_span(y, x, &src[..n]),
        }
    }

    #[inline]
    fn put_span(&self, y: usize, x: usize, src: &[u32]) {
        let dst = (self.base + y * self.pitch + x * 4) as *mut u32;
        if self.shifts == (16, 8, 0) {
            unsafe { ptr::copy_nonoverlapping(src.as_ptr(), dst, src.len()) };
        } else {
            let (r, g, b) = self.shifts;
            for (i, &p) in src.iter().enumerate() {
                let v = ((p >> 16) & 0xff) << r | ((p >> 8) & 0xff) << g | (p & 0xff) << b;
                unsafe { ptr::write_volatile(dst.add(i), v) };
            }
        }
    }
}

/// Output rows `r0..r1` of a bilinear scale of a picture to height `dh`, the columns given by
/// `xmap` (source index and weight of the next pixel); each finished row goes to `emit`.
fn fit_rows(src: Src, dh: usize, xmap: &[(usize, u32)], r0: usize, r1: usize, mut emit: impl FnMut(usize, &[u32])) {
    let (cw, ch) = (src.w, src.h);
    let lerp = |a: u32, b: u32, w: u32| -> u32 {
        let rb = ((a & 0xFF00FF) * (256 - w) + (b & 0xFF00FF) * w) >> 8;
        let g = ((a & 0x00FF00) * (256 - w) + (b & 0x00FF00) * w) >> 8;
        (rb & 0xFF00FF) | (g & 0x00FF00)
    };
    let hrow = |sy: usize, out: &mut [u32]| {
        let row = src.row(sy);
        for (o, &(i, w)) in out.iter_mut().zip(xmap) {
            *o = if w == 0 || i + 1 >= cw { row[i] } else { lerp(row[i], row[i + 1], w) };
        }
    };
    let n = xmap.len();
    let (mut ra, mut rb, mut line) = (alloc::vec![0u32; n], alloc::vec![0u32; n], alloc::vec![0u32; n]);
    let mut have = (usize::MAX, usize::MAX);
    for row in r0..r1 {
        let f = (((row as u64 * 2 + 1) * ch as u64 * 256) / (dh as u64 * 2)).saturating_sub(128);
        let (y0, wy) = (((f >> 8) as usize).min(ch - 1), (f & 255) as u32);
        let y1 = (y0 + 1).min(ch - 1);
        if have != (y0, y1) {
            if have.1 == y0 {
                core::mem::swap(&mut ra, &mut rb);
            } else {
                hrow(y0, &mut ra);
            }
            hrow(y1, &mut rb);
            have = (y0, y1);
        }
        for i in 0..n {
            line[i] = if wy == 0 { ra[i] } else { lerp(ra[i], rb[i], wy) };
        }
        emit(row, &line);
    }
}
