//! Ink stirred in water. The water is `math::fluid`'s (it can't be squeezed, and swirls);
//! the ink is what it carries. On paper, ink takes light away: each ink soaks up its share
//! of red, green and blue, and where inks overlap what they soak up adds (Beer and
//! Lambert's law: the light let through is e to the minus that sum), so blue over yellow
//! comes out green, as with real ink. On black, smoke that glows: the light adds instead.

use alloc::vec;
use alloc::vec::Vec;

use crate::math::fluid::Fluid;
use crate::math::seq::Pcg;

/// The inks: a name, the colour shown for choosing it, how much red, green and blue a
/// unit of it soaks up on paper, and what it gives off in the dark.
pub const INKS: [(&str, u32, [f32; 3], [f32; 3]); 7] = [
    ("Blue", 0x1f5fd0, [1.00, 0.55, 0.06], [0.10, 0.45, 1.00]),
    ("Red", 0xd8263c, [0.06, 1.00, 0.75], [1.00, 0.16, 0.20]),
    ("Yellow", 0xf2c81e, [0.03, 0.14, 1.00], [1.00, 0.80, 0.12]),
    ("Green", 0x1f9d55, [0.95, 0.12, 0.70], [0.15, 1.00, 0.40]),
    ("Violet", 0x7a3fc4, [0.55, 0.95, 0.08], [0.60, 0.25, 1.00]),
    ("Orange", 0xf07818, [0.04, 0.55, 1.00], [1.00, 0.45, 0.08]),
    ("Black", 0x202428, [1.00, 1.00, 1.00], [0.85, 0.90, 1.00]),
];

/// The paper's colour, and the dark's.
const PAPER: [f32; 3] = [250.0, 247.0, 240.0];
const NIGHT: [f32; 3] = [7.0, 9.0, 15.0];

/// A squirt of ink into the water (the scene stirring itself).
struct Jet {
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
    ink: usize,
    left: f32,
}

pub struct Ink {
    pub fluid: Fluid,
    /// The picture's size the pointer's places are in.
    view: (usize, usize),
    /// Glowing smoke on black, not ink on paper.
    pub dark: bool,
    /// The cells' colours, for enlarging.
    small: Vec<u32>,
    rng: Pcg,
    jets: Vec<Jet>,
    next_jet: f32,
    last_ink: usize,
}

impl Ink {
    /// For a picture `w` by `h`: about 46,000 cells of the same shape, a multiple of 32
    /// each way (so the pressure's grids halve five times).
    pub fn new(w: usize, h: usize, dark: bool, seed: u32) -> Ink {
        let (w, h) = (w.max(64), h.max(64));
        let cell = libm::sqrtf((w * h) as f32 / 46_000.0).max(3.0);
        let grid = |n: usize| (((n as f32 / cell / 32.0) + 0.5) as usize).max(2) * 32;
        let (gw, gh) = (grid(w), grid(h));
        let mut fluid = Fluid::new(gw, gh);
        // (One V-cycle a step, starting from the last step's pressure, leaves the squeezing a
        // thousandth of the flow; swirls aren't put back: see `fluid.rs`.)
        fluid.cycles = 1;
        Ink { fluid, view: (w, h), dark, small: vec![0; gw * gh], rng: Pcg(seed | 1), jets: Vec::new(), next_jet: 0.3, last_ink: 0 }
    }

    /// What a unit of ink `k` adds to a cell.
    fn amounts(&self, k: usize) -> [f32; 3] {
        let ink = &INKS[k % INKS.len()];
        if self.dark { ink.3 } else { ink.2 }
    }

    /// The pointer dragged from (x0, y0) to (x1, y1) (the picture's pixels) in `dt`
    /// seconds, with ink `k`: the water pushed along, ink left behind.
    pub fn stroke(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, k: usize, dt: f32) {
        let (sx, sy) = (self.fluid.w as f32 / self.view.0 as f32, self.fluid.h as f32 / self.view.1 as f32);
        let (ax, ay, bx, by) = (x0 * sx, y0 * sy, x1 * sx, y1 * sy);
        let (dx, dy) = (bx - ax, by - ay);
        let len = libm::sqrtf(dx * dx + dy * dy);
        // (Cells a second, kept within what a hand does.)
        let speed = (len / dt.max(1e-3)).min(260.0);
        let (ux, uy) = if len > 1e-4 { (dx / len * speed, dy / len * speed) } else { (0.0, 0.0) };
        let steps = (len / 1.5) as usize + 1;
        let amount = self.amounts(k);
        let each = (0.5 / steps as f32).max(0.06);
        for s in 0..steps {
            let t = (s as f32 + 0.5) / steps as f32;
            self.fluid.splat(ax + dx * t, ay + dy * t, 2.6, ux * 0.5 / steps as f32, uy * 0.5 / steps as f32, amount.map(|a| a * each));
        }
    }

    /// A drop of ink where the pointer was pressed.
    pub fn drop(&mut self, x: f32, y: f32, k: usize) {
        let (sx, sy) = (self.fluid.w as f32 / self.view.0 as f32, self.fluid.h as f32 / self.view.1 as f32);
        let amount = self.amounts(k);
        self.fluid.splat(x * sx, y * sy, 3.2, 0.0, 0.0, amount.map(|a| a * 0.9));
    }

    /// `dt` seconds on. `stir`: the scene squirts ink in by itself now and then.
    pub fn step(&mut self, dt: f32, stir: bool) {
        let (gw, gh) = (self.fluid.w as f32, self.fluid.h as f32);
        if stir {
            self.next_jet -= dt;
            if self.next_jet <= 0.0 {
                self.next_jet = 0.5 + 1.3 * self.rng.next();
                // From somewhere near an edge, towards somewhere near the middle.
                let side = (self.rng.next() * 4.0) as u32;
                let along = 0.15 + 0.7 * self.rng.next();
                let (x, y) = match side {
                    0 => (0.06 * gw, along * gh),
                    1 => (0.94 * gw, along * gh),
                    2 => (along * gw, 0.08 * gh),
                    _ => (along * gw, 0.92 * gh),
                };
                let (tx, ty) = ((0.3 + 0.4 * self.rng.next()) * gw, (0.3 + 0.4 * self.rng.next()) * gh);
                let d = libm::sqrtf((tx - x) * (tx - x) + (ty - y) * (ty - y)).max(1.0);
                let speed = 110.0 + 110.0 * self.rng.next();
                // (Never the ink before again; black only on paper, and seldom.)
                let mut ink = (self.rng.next() * 6.0) as usize % 6;
                if ink == self.last_ink {
                    ink = (ink + 1 + (self.rng.next() * 4.0) as usize) % 6;
                }
                self.last_ink = ink;
                self.jets.push(Jet { x, y, dx: (tx - x) / d * speed, dy: (ty - y) / d * speed, ink, left: 0.5 + 0.5 * self.rng.next() });
            }
        }
        let mut jets = core::mem::take(&mut self.jets);
        for j in jets.iter_mut() {
            let amount = self.amounts(j.ink);
            self.fluid.splat(j.x, j.y, 2.8, j.dx * dt * 9.0, j.dy * dt * 9.0, amount.map(|a| a * dt * 9.0));
            j.left -= dt;
        }
        jets.retain(|j| j.left > 0.0);
        self.jets = jets;
        // (The water slows a little by itself; the ink thins slowly, quicker in the dark,
        // where it would otherwise fill the screen with light.)
        self.fluid.step(dt, 0.9, if self.dark { 0.965 } else { 0.992 });
    }

    pub fn clear(&mut self) {
        self.fluid.clear();
        self.jets.clear();
    }

    /// The picture, `w` by `h`, each pixel's top byte `mark`.
    pub fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32) {
        let (gw, gh) = (self.fluid.w, self.fluid.h);
        // Each cell's colour: what the paper's light is left as, or what the smoke gives.
        let dark = self.dark;
        for (o, d) in self.small.iter_mut().zip(&self.fluid.dye) {
            let ch = |c: usize| -> u32 {
                let x = d[c].max(0.0);
                let v = if dark {
                    // (Gentler than the law: thick smoke goes white, not flat.)
                    NIGHT[c] + (255.0 - NIGHT[c]) * (1.0 - fast_exp_neg(x * 2.6))
                } else {
                    PAPER[c] * fast_exp_neg(x * 2.2)
                };
                (v as u32).min(255)
            };
            *o = ch(0) << 16 | ch(1) << 8 | ch(2);
        }
        super::enlarge(&self.small, gw, gh, out, w, h, mark);
    }
}

/// e to the minus `x`, for x from 0 up (within 0.3% of it; 0 beyond 16).
#[inline(always)]
fn fast_exp_neg(x: f32) -> f32 {
    if x >= 16.0 {
        return 0.0;
    }
    // (1 - x/n)^n with n = 256 would be 2% out; halve x eight times less crudely: the
    // series to x³ on x/16, then squared four times.
    let y = x * (1.0 / 16.0);
    let e = 1.0 - y * (1.0 - y * (0.5 - y * (1.0 / 6.0 - y * (1.0 / 24.0))));
    let e2 = e * e;
    let e4 = e2 * e2;
    let e8 = e4 * e4;
    e8 * e8
}
