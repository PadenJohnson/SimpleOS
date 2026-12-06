//! The Mandelbrot set (`math::fractal`), to zoom into: click to go in twice as close there,
//! or let it zoom by itself towards a famous spot deep in Seahorse Valley (to where double
//! precision gives out, a ten-trillionth of the width it starts at, and back). While it
//! moves the picture is worked out at half size; when it stops, at full.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::paint::{mix, rgb};
use super::Scene;
use crate::math::fractal::{depth_for, row};
use crate::math::par::{run, Shared};

/// Where zooming by itself heads.
const DEEP: (f64, f64) = (-0.743_643_887_037_151, 0.131_825_904_205_330);
/// The width it starts at, and the narrowest (where double precision runs out).
const WHOLE: f64 = 3.4;
const NARROWEST: f64 = 2e-13;

pub struct MandelScene {
    /// The middle and the width shown; and where it's going to (middle, width).
    pub centre: (f64, f64),
    pub width: f64,
    target: Option<((f64, f64), f64)>,
    by_itself: bool,
    going_in: bool,
    /// The counts last worked out, for (middle, width, size, half size).
    counts: Vec<f32>,
    made: ((f64, f64), f64, usize, usize, bool),
    palette: Vec<u32>,
    pub last_most: u32,
}

impl MandelScene {
    pub fn new() -> MandelScene {
        // A cyclic palette: deep blue, white, gold, brown, back to blue.
        let stops = [rgb(0, 7, 100), rgb(32, 107, 203), rgb(237, 255, 255), rgb(255, 170, 0), rgb(120, 40, 0), rgb(0, 7, 100)];
        let palette: Vec<u32> = (0..1024)
            .map(|i| {
                let t = i as f32 / 1024.0 * 5.0;
                let k = (t as usize).min(4);
                mix(stops[k], stops[k + 1], ((t - k as f32) * 256.0) as u32)
            })
            .collect();
        MandelScene { centre: (-0.6, 0.0), width: WHOLE, target: None, by_itself: false, going_in: true, counts: Vec::new(), made: ((0.0, 0.0), 0.0, 0, 0, false), palette, last_most: 0 }
    }

    fn moving(&self) -> bool {
        self.target.is_some() || self.by_itself
    }
}

/// A big number as people say it: 60,000; 3.2 million; 1.5 billion.
pub fn big(x: f64) -> String {
    let x = x.max(1.0);
    if x < 1e6 {
        let n = x as u64;
        if n >= 1000 {
            format!("{},{:03}", n / 1000, n % 1000)
        } else {
            format!("{}", n)
        }
    } else {
        let (v, word) = if x < 1e9 { (x / 1e6, "million") } else if x < 1e12 { (x / 1e9, "billion") } else { (x / 1e12, "trillion") };
        format!("{:.1} {}", v, word)
    }
}

impl Default for MandelScene {
    fn default() -> Self {
        Self::new()
    }
}

impl Scene for MandelScene {
    fn step(&mut self, _dt: f32) {
        if self.by_itself {
            // In (or out) by 3% a thirtieth of a second, the middle drifting to the spot.
            let k = if self.going_in { 0.97 } else { 1.0 / 0.94 };
            self.width *= k;
            let pull = 0.06;
            self.centre.0 += (DEEP.0 - self.centre.0) * pull;
            self.centre.1 += (DEEP.1 - self.centre.1) * pull;
            if self.width < NARROWEST {
                self.going_in = false;
            }
            if self.width > WHOLE {
                self.width = WHOLE;
                self.going_in = true;
            }
        } else if let Some((c, wd)) = self.target {
            // A third of the way there each step.
            self.centre.0 += (c.0 - self.centre.0) * 0.33;
            self.centre.1 += (c.1 - self.centre.1) * 0.33;
            self.width *= libm::pow(wd / self.width, 0.33);
            if (self.width / wd - 1.0).abs() < 0.01 {
                self.centre = c;
                self.width = wd;
                self.target = None;
            }
        }
    }

    fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32) {
        let half = self.moving();
        let key = (self.centre, self.width, w, h, half);
        let (cw, ch) = if half { (w.div_ceil(2), h.div_ceil(2)) } else { (w, h) };
        if self.made != key {
            self.counts.resize(cw * ch, 0.0);
            let most = depth_for(self.width);
            self.last_most = most;
            let dx = self.width / cw as f64;
            let (cx, cy) = self.centre;
            let o = Shared(self.counts.as_mut_ptr());
            run(ch, &|y| {
                let o = &o;
                // SAFETY: each row writes its own.
                let r = unsafe { core::slice::from_raw_parts_mut(o.0.add(y * cw), cw) };
                row(r, cx - self.width / 2.0, dx, cy + (y as f64 - ch as f64 / 2.0) * dx, most);
            });
            self.made = key;
        }
        let pal = &self.palette;
        let colour = |n: f32| if n < 0.0 { 0 } else { pal[((libm::sqrtf(n) * 60.0) as usize) % pal.len()] };
        if half {
            for y in 0..h {
                for x in 0..w {
                    out[y * w + x] = colour(self.counts[(y / 2) * cw + x / 2]) | mark;
                }
            }
        } else {
            for (o, &n) in out.iter_mut().zip(&self.counts) {
                *o = colour(n) | mark;
            }
        }
    }

    fn press(&mut self, x: f32, y: f32) {
        // Twice as close, there (the picture's size isn't known here: from the last one).
        let (_, _, w, h, _) = self.made;
        if w == 0 {
            return;
        }
        let dx = self.width / w as f64;
        let c = (self.centre.0 + (x as f64 - w as f64 / 2.0) * dx, self.centre.1 + (y as f64 - h as f64 / 2.0) * dx);
        self.by_itself = false;
        self.target = Some((c, (self.width / 2.0).max(NARROWEST)));
    }

    fn drag(&mut self, _a: (f32, f32), _b: (f32, f32), _dt: f32) {}

    fn buttons(&self) -> Vec<(&'static str, bool)> {
        vec![("Zoom by itself", self.by_itself), ("Back out", false)]
    }

    fn button(&mut self, i: usize) {
        if i == 0 {
            self.by_itself = !self.by_itself;
            self.target = None;
        } else {
            self.by_itself = false;
            self.target = Some(((-0.6, 0.0), WHOLE));
        }
    }

    fn hint(&self) -> &'static str {
        "Click to go in twice as close"
    }

    fn figures(&self) -> String {
        format!("{} times as close, up to {} steps a point", big(WHOLE / self.width), self.last_most)
    }
}
