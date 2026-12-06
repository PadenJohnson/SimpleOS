//! Animals' coats growing by themselves (`math::rd`, Gray and Scott's reaction and
//! diffusion): a leopard's spots, a zebra's stripes, coral, a maze, a giraffe's patches,
//! each from a few drops of the second chemical, coloured as the animal is. Painting adds
//! more.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::paint::{mix, rgb};
use super::Scene;
use crate::math::rd::{GrayScott, KINDS};

/// How many cells a pixel is (a coat a third of the picture's size, enlarged smoothly).
const CELL: usize = 3;
/// Steps a thirtieth of a second.
const STEPS: usize = 24;

pub struct PatternScene {
    pub coat: GrayScott,
    kind: usize,
    view: (usize, usize),
    seed: u32,
    small: Vec<u32>,
}

/// Each kind's colours: where there's none of the second chemical, and where there's most.
const COLOURS: [(u32, u32); 5] = [
    (rgb(226, 178, 96), rgb(58, 38, 22)),
    (rgb(250, 248, 242), rgb(24, 24, 28)),
    (rgb(22, 60, 110), rgb(250, 130, 120)),
    (rgb(236, 240, 220), rgb(60, 110, 70)),
    (rgb(244, 232, 200), rgb(184, 104, 40)),
];

impl PatternScene {
    pub fn new(w: usize, h: usize, seed: u32) -> PatternScene {
        let mut s = PatternScene { coat: GrayScott::new(1, 1, 0.0, 0.0), kind: 0, view: (w, h), seed, small: Vec::new() };
        s.again();
        s
    }

    fn again(&mut self) {
        let (w, h) = self.view;
        let (_, f, k) = KINDS[self.kind];
        self.coat = GrayScott::new((w / CELL).max(8), (h / CELL).max(8), f, k);
        // A few drops to start from, here and there.
        let mut r = crate::math::seq::Pcg(self.seed);
        for _ in 0..30 {
            let (x, y) = (r.next() * self.coat.w as f32, r.next() * self.coat.h as f32);
            self.coat.seed(x, y, 3.0);
        }
        self.seed = self.seed.wrapping_add(0x9E37_79B9);
    }
}

impl Scene for PatternScene {
    fn step(&mut self, _dt: f32) {
        self.coat.step(STEPS);
    }

    fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32) {
        let (cw, ch) = (self.coat.w, self.coat.h);
        let (none, most) = COLOURS[self.kind];
        self.small.resize(cw * ch, 0);
        for (o, &v) in self.small.iter_mut().zip(&self.coat.v) {
            // A soft edge round each spot or stripe.
            let t = ((v - 0.12) * 1400.0).clamp(0.0, 256.0) as u32;
            *o = mix(none, most, t);
        }
        super::enlarge(&self.small, cw, ch, out, w, h, mark);
    }

    fn press(&mut self, x: f32, y: f32) {
        self.coat.seed(x / CELL as f32, y / CELL as f32, 3.0);
    }

    fn drag(&mut self, _a: (f32, f32), b: (f32, f32), _dt: f32) {
        self.coat.seed(b.0 / CELL as f32, b.1 / CELL as f32, 2.5);
    }

    fn buttons(&self) -> Vec<(&'static str, bool)> {
        let mut v: Vec<(&'static str, bool)> = KINDS.iter().enumerate().map(|(i, k)| (k.0, i == self.kind)).collect();
        v.push(("Again", false));
        v
    }

    fn button(&mut self, i: usize) {
        if i < KINDS.len() {
            self.kind = i;
        }
        self.again();
    }

    fn hint(&self) -> &'static str {
        "Paint to start more"
    }

    fn figures(&self) -> String {
        format!("{} x {} cells, {} steps a picture", self.coat.w, self.coat.h, STEPS)
    }
}
