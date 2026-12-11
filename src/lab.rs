//! Experiments: things made of mathematics to watch and play with (`sim/`, on the
//! mathematics core's solvers), each a little world drawn in 3D on the 3D core's stage:
//! ink stirred in water in a dish, a garden pond, water poured and sloshed in a glass tank,
//! a flag, ropes and jellies, animals' coats growing on a ball, the Mandelbrot set as a
//! landscape, planets, a sandbox, and blocks and balls (the physics engine). Chosen from a
//! list down the left; each has its own buttons along the top. Ink, the pond, the planets
//! and the Mandelbrot set are also screensavers (`Saver`; the ink flat across the screen).

use alloc::format;
use alloc::string::String;

use alloc::boxed::Box;

use crate::gfx::{rgb, text_width, Canvas, Rect, Size, KEEP};
use crate::interrupts::HZ;
use crate::sim::ink::{Ink, InkDish, INKS};
use crate::sim::pond::PondScene;
use crate::sim::Scene;

/// The strip of buttons along the top, and the list down the left.
const BAR_H: i32 = 58;
const SIDE_W: i32 = 196;
const ROW_H: i32 = 46;
/// A step of a thirtieth of a second, every three hundredths (the timer's ticks).
const DT: f32 = 1.0 / 30.0;
const STEP_TICKS: u64 = HZ * 3 / 100;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Ink,
    Pond,
    Liquid,
    Waves,
    Beach,
    Cloth,
    Patterns,
    Mandel,
    Planets,
    Sand,
    Blocks,
}

/// The list down the left: each experiment and its name there.
const TABS: [(Tab, &str); 11] = [
    (Tab::Ink, "Ink in water"),
    (Tab::Pond, "A pond"),
    (Tab::Liquid, "Pouring water"),
    (Tab::Waves, "Waves in a tank"),
    (Tab::Beach, "A beach"),
    (Tab::Cloth, "Cloth, rope, jelly"),
    (Tab::Patterns, "Spots and stripes"),
    (Tab::Mandel, "Mandelbrot set"),
    (Tab::Planets, "Planets"),
    (Tab::Sand, "Falling sand"),
    (Tab::Blocks, "Blocks and balls"),
];

impl Tab {
    /// The newer ones, made through `sim::Scene`.
    fn scene(self, w: usize, h: usize, seed: u32) -> Option<Box<dyn Scene>> {
        Some(match self {
            Tab::Liquid => Box::new(crate::sim::liquid::LiquidScene::new(w, h)),
            Tab::Waves => Box::new(crate::sim::waves::WaveScene::new(w, h)),
            Tab::Beach => Box::new(crate::sim::beach::BeachScene::new(w, h)),
            Tab::Cloth => Box::new(crate::sim::cloth::ClothScene::new(w, h, seed)),
            Tab::Patterns => Box::new(crate::sim::patterns::PatternScene::new(w, h, seed)),
            Tab::Mandel => Box::new(crate::sim::mandel::MandelScene::new()),
            Tab::Planets => Box::new(crate::sim::planets::PlanetScene::new(w, h, seed)),
            Tab::Sand => Box::new(crate::sim::sand::SandScene::new(w, h, seed)),
            Tab::Blocks => Box::new(crate::sim::blocks::BlocksScene::new(w, h, seed)),
            Tab::Ink | Tab::Pond => return None,
        })
    }

    fn index(self) -> usize {
        TABS.iter().position(|t| t.0 == self).unwrap_or(0)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Btn {
    Tab(Tab),
    Colour(usize),
    Dark,
    Stir,
    Clear,
    Rain,
    Calm,
    /// One of a newer experiment's own buttons.
    Scene(usize),
}

pub struct Lab {
    tab: Tab,
    ink: Option<InkDish>,
    pond: Option<PondScene>,
    /// The newer experiment showing, if one is.
    scene: Option<Box<dyn Scene>>,
    frame: Canvas,
    colour: usize,
    dark: bool,
    stir: bool,
    rain: bool,
    /// The pointer held down in the picture: where it last was, and when.
    drag: Option<(i32, i32, u64)>,
    next: u64,
    /// How long the last step and the last picture took (µs), and whether the log has them.
    step_us: u64,
    draw_us: u64,
    logged: [bool; TABS.len()],
    /// Steps of the experiment showing since it was chosen (its speed is logged once it's
    /// settled).
    steps: u32,
    seed: u32,
}

impl Lab {
    pub fn new() -> Lab {
        Lab { tab: Tab::Ink, ink: None, pond: None, scene: None, frame: Canvas::new(1, 1), colour: 0, dark: false, stir: true, rain: false, drag: None, next: 0, step_us: 0, draw_us: 0, logged: [false; TABS.len()], steps: 0, seed: 1 }
    }

    /// Opened: something different each time.
    pub fn opened(&mut self, now: u64) {
        self.seed = (now as u32).wrapping_mul(0x9e37_79b9) | 1;
        self.next = now;
    }

    /// Closed: the pictures' memory given back.
    pub fn closed(&mut self) {
        self.ink = None;
        self.pond = None;
        self.scene = None;
        self.frame = Canvas::new(1, 1);
        self.drag = None;
    }

    fn view(r: Rect) -> Rect {
        Rect::new(r.x + SIDE_W, r.y + BAR_H, (r.w - SIDE_W).max(1), (r.h - BAR_H).max(1))
    }

    /// The list's row for experiment `i` (closer together when the window is too short for
    /// them all at their full height).
    fn side_row(r: Rect, i: usize) -> Rect {
        let pitch = (ROW_H + 4).min(((r.h - 28) / TABS.len() as i32).max(30));
        Rect::new(r.x + 10, r.y + 14 + i as i32 * pitch, SIDE_W - 20, pitch - 4)
    }

    /// The bar's buttons for the tab showing.
    fn buttons(&self, r: Rect) -> alloc::vec::Vec<(Rect, Btn, &'static str, bool)> {
        let mut v = alloc::vec::Vec::new();
        for (i, &(tab, label)) in TABS.iter().enumerate() {
            v.push((Self::side_row(r, i), Btn::Tab(tab), label, self.tab == tab));
        }
        let y = r.y + 11;
        let mut x = r.x + SIDE_W + 16;
        match self.tab {
            Tab::Ink => {
                for k in 0..INKS.len() {
                    v.push((Rect::new(x, y + 2, 32, 32), Btn::Colour(k), "", self.colour == k));
                    x += 40;
                }
                x += 14;
                for (b, label, on) in [(Btn::Dark, if self.dark { "In the dark" } else { "On paper" }, self.dark), (Btn::Stir, "Stirs by itself", self.stir), (Btn::Clear, "Clear", false)] {
                    let w = text_width(label, Size::Small, on) + 30;
                    v.push((Rect::new(x, y, w, 36), b, label, on));
                    x += w + 8;
                }
            }
            Tab::Pond => {
                for (b, label, on) in [(Btn::Rain, "Rain", self.rain), (Btn::Calm, "Calm", false)] {
                    let w = text_width(label, Size::Small, on) + 36;
                    v.push((Rect::new(x, y, w, 36), b, label, on));
                    x += w + 8;
                }
            }
            _ => {
                if let Some(s) = &self.scene {
                    for (i, (label, on)) in s.buttons().into_iter().enumerate() {
                        let w = text_width(label, Size::Small, on) + 30;
                        v.push((Rect::new(x, y, w, 36), Btn::Scene(i), label, on));
                        x += w + 8;
                    }
                }
            }
        }
        // (A narrow window keeps what fits.)
        v.retain(|b| b.0.x + b.0.w <= r.x + r.w - 8);
        v
    }

    /// A step now and then while the window shows. True: draw again.
    pub fn tick(&mut self, now: u64, visible: bool) -> bool {
        if !visible || now < self.next {
            return false;
        }
        self.next = now + STEP_TICKS;
        self.steps += 1;
        let t0 = crate::cpu::now_us();
        match self.tab {
            Tab::Ink => {
                if let Some(s) = &mut self.ink {
                    s.step(DT, self.stir && self.drag.is_none());
                }
            }
            Tab::Pond => {
                if let Some(s) = &mut self.pond {
                    s.step(DT, if self.rain { 5.0 } else { 0.0 });
                }
            }
            _ => {
                if let Some(s) = &mut self.scene {
                    s.step(DT);
                }
            }
        }
        self.step_us = crate::cpu::now_us() - t0;
        true
    }

    pub fn draw(&mut self, c: &mut Canvas, r: Rect) {
        const PANEL: u32 = rgb(246, 247, 250);
        const INK: u32 = rgb(28, 32, 42);
        c.fill_rect(r.x, r.y, r.w, BAR_H, PANEL);
        c.fill_rect(r.x, r.y + BAR_H - 1, r.w, 1, rgb(222, 225, 232));
        c.fill_rect(r.x, r.y, SIDE_W, r.h, rgb(238, 240, 245));
        c.fill_rect(r.x + SIDE_W - 1, r.y, 1, r.h, rgb(222, 225, 232));
        for (b, what, label, on) in self.buttons(r) {
            match what {
                Btn::Tab(_) => {
                    if on {
                        c.round_rect(b.x, b.y, b.w, b.h, 10, rgb(52, 120, 246));
                    }
                    c.text(b.x + 14, b.y + 13, label, Size::Small, on, if on { rgb(255, 255, 255) } else { INK });
                }
                Btn::Colour(k) => {
                    if on {
                        c.circle(b.x + 16, b.y + 16, 19, rgb(52, 120, 246));
                        c.circle(b.x + 16, b.y + 16, 17, PANEL);
                    }
                    c.circle(b.x + 16, b.y + 16, 14, INKS[k].1);
                }
                _ => {
                    c.round_rect(b.x, b.y, b.w, b.h, 10, if on { rgb(52, 120, 246) } else { rgb(226, 229, 236) });
                    let tw = text_width(label, Size::Small, on);
                    c.text(b.x + (b.w - tw) / 2, b.y + 9, label, Size::Small, on, if on { rgb(255, 255, 255) } else { INK });
                }
            }
        }
        // The picture, made for the room there is.
        let v = Self::view(r);
        let (w, h) = (v.w as usize, v.h as usize);
        if self.frame.w != w || self.frame.h != h {
            self.frame = Canvas::new(w, h);
            self.ink = None;
            self.pond = None;
            self.scene = None;
        }
        let t0 = crate::cpu::now_us();
        match self.tab {
            Tab::Ink => {
                let (dark, seed) = (self.dark, self.seed);
                let s = self.ink.get_or_insert_with(|| InkDish::new(w, h, dark, seed));
                s.render(&mut self.frame.px, w, h, KEEP);
            }
            Tab::Pond => {
                let seed = self.seed;
                let s = self.pond.get_or_insert_with(|| {
                    let mut p = PondScene::new(w, h, seed);
                    // (Something to see at once.)
                    p.pebble(w as f32 * 0.5, h as f32 * 0.5);
                    p
                });
                s.render(&mut self.frame.px, w, h, KEEP);
            }
            tab => {
                let seed = self.seed;
                if self.scene.is_none() {
                    self.scene = tab.scene(w, h, seed);
                }
                if let Some(s) = &mut self.scene {
                    s.render(&mut self.frame.px, w, h, KEEP);
                }
            }
        }
        self.draw_us = crate::cpu::now_us() - t0;
        c.blit(&self.frame, v.x, v.y);
        // What to do, and how long the mathematics takes here.
        let hint = match self.tab {
            Tab::Ink => "Drag to stir ink in",
            Tab::Pond => "Click to drop a pebble in, or draw a finger through the water",
            _ => self.scene.as_ref().map(|s| s.hint()).unwrap_or(""),
        };
        let label = |c: &mut Canvas, x: i32, y: i32, t: &str| {
            let tw = text_width(t, Size::Small, false);
            c.round_rect_alpha(x, y, tw + 24, 30, 10, rgb(20, 24, 32), 150);
            c.text(x + 12, y + 6, t, Size::Small, false, rgb(240, 242, 246));
        };
        if v.w > text_width(hint, Size::Small, false) + 60 {
            label(c, v.x + 12, v.y + v.h - 42, hint);
        }
        let cores = crate::smp::threads();
        let ms = |us: u64| format!("{}.{} ms", us / 1000, us % 1000 / 100);
        let figures: Option<String> = match self.tab {
            Tab::Ink => self.ink.as_ref().map(|s| format!("{} x {} cells of water  \u{b7}  {} a step, {} a picture on {} core{}", s.fluid().w, s.fluid().h, ms(self.step_us), ms(self.draw_us), cores, if cores == 1 { "" } else { "s" })),
            Tab::Pond => self.pond.as_ref().map(|s| format!("{} x {} waves  \u{b7}  {} a step, {} a picture on {} core{}", s.pond.w, s.pond.h, ms(self.step_us), ms(self.draw_us), cores, if cores == 1 { "" } else { "s" })),
            _ => self.scene.as_ref().map(|s| format!("{}  \u{b7}  {} a step, {} a picture on {} core{}", s.figures(), ms(self.step_us), ms(self.draw_us), cores, if cores == 1 { "" } else { "s" })),
        };
        if let Some(f) = figures {
            let tw = text_width(&f, Size::Small, false) + 24;
            if v.w > tw + text_width(hint, Size::Small, false) + 80 {
                label(c, v.x + v.w - tw - 12, v.y + v.h - 42, &f);
            }
            // For the log, once each: how fast it runs here (a few steps in, when it's
            // settled).
            let k = self.tab.index();
            if !self.logged[k] && self.step_us > 0 && self.steps > 40 {
                self.logged[k] = true;
                kprintln!("experiments: {} at {}x{}: {}", TABS[k].1, w, h, f);
            }
        }
    }

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect, now: u64) -> bool {
        for (b, what, _, _) in self.buttons(r) {
            if !b.contains(x, y) {
                continue;
            }
            match what {
                Btn::Tab(t) => {
                    if t != self.tab {
                        self.tab = t;
                        self.steps = 0;
                        self.scene = None;
                        self.ink = None;
                        self.pond = None;
                    }
                }
                Btn::Scene(i) => {
                    if let Some(s) = &mut self.scene {
                        s.button(i);
                    }
                }
                Btn::Colour(k) => self.colour = k,
                Btn::Dark => {
                    // (The other look starts clean: ink on paper and light in the dark add
                    // up differently.)
                    self.dark = !self.dark;
                    self.ink = None;
                }
                Btn::Stir => self.stir = !self.stir,
                Btn::Clear => {
                    if let Some(s) = &mut self.ink {
                        s.clear();
                    }
                }
                Btn::Rain => self.rain = !self.rain,
                Btn::Calm => {
                    if let Some(s) = &mut self.pond {
                        s.calm();
                    }
                }
            }
            return true;
        }
        let v = Self::view(r);
        if !v.contains(x, y) {
            return false;
        }
        let (px, py) = ((x - v.x) as f32, (y - v.y) as f32);
        match self.tab {
            Tab::Ink => {
                if let Some(s) = &mut self.ink {
                    s.drop(px, py, self.colour);
                }
            }
            Tab::Pond => {
                if let Some(s) = &mut self.pond {
                    s.pebble(px, py);
                }
            }
            _ => {
                if let Some(s) = &mut self.scene {
                    s.press(px, py);
                }
            }
        }
        self.drag = Some((x, y, now));
        true
    }

    pub fn on_drag(&mut self, x: i32, y: i32, r: Rect, now: u64) -> bool {
        let Some((lx, ly, then)) = self.drag else { return false };
        if (x, y) == (lx, ly) {
            return false;
        }
        let v = Self::view(r);
        let (ax, ay, bx, by) = ((lx - v.x) as f32, (ly - v.y) as f32, (x - v.x) as f32, (y - v.y) as f32);
        let dt = ((now.saturating_sub(then)) as f32 / HZ as f32).clamp(0.01, 0.25);
        match self.tab {
            Tab::Ink => {
                if let Some(s) = &mut self.ink {
                    s.stroke(ax, ay, bx, by, self.colour, dt);
                }
            }
            Tab::Pond => {
                if let Some(s) = &mut self.pond {
                    s.finger(ax, ay, bx, by);
                }
            }
            _ => {
                if let Some(s) = &mut self.scene {
                    s.drag((ax, ay), (bx, by), dt);
                }
            }
        }
        self.drag = Some((x, y, now));
        // (The next step draws it.)
        false
    }

    pub fn on_release(&mut self) -> bool {
        if let Some(s) = &mut self.scene {
            s.release();
        }
        self.drag.take().is_some()
    }
}

/// Boot option "selftest=experiments": the fluid, the waves and the two pictures, with this
/// processor's own vector instructions (a PC's SSE in QEMU; the host tool checks NEON).
pub fn self_test() -> Result<String, String> {
    use crate::math::fluid::Fluid;
    use crate::math::wave::Pond;
    let check = |ok: bool, what: &str| if ok { Ok(()) } else { Err(String::from(what)) };
    // Ink stirred: none made, little lost, the flow squeezing nothing.
    let mut f = Fluid::new(64, 64);
    f.cycles = 6;
    f.splat(32.0, 32.0, 5.0, 0.0, 0.0, [1.0, 0.5, 0.25]);
    let (had, top) = (f.total(0), f.most_least(0).0);
    let mut left = 0.0;
    for k in 0..40 {
        if k < 10 {
            f.splat(32.0, 40.0, 4.0, 30.0, 0.0, [0.0; 3]);
            f.splat(32.0, 24.0, 4.0, -30.0, 0.0, [0.0; 3]);
        }
        left = f.step(DT, 1.0, 1.0);
    }
    let (most, least) = f.most_least(0);
    let kept = f.total(0) / had;
    check(most <= top + 1e-5 && least >= 0.0, "ink was made from nothing")?;
    check((kept - 1.0).abs() < 0.06, "ink was lost")?;
    check(left < 1e-3 && f.divergence() < 0.05, "the flow squeezes the water")?;
    check((f.total(1) / f.total(0) - 0.5).abs() < 0.01, "the inks went different ways")?;
    // Waves: their energy kept, a pebble's rings even each way.
    let mut p = Pond::new(64, 64, 1.0, 1.0, 0.3, 0.02, 0.0, 0.0);
    p.dip(0.5, 0.5, 0.04, 0.01);
    let e0 = p.energy();
    for _ in 0..60 {
        p.advance();
    }
    let energy = p.energy() / e0;
    let even = (0..20).map(|k| (p.height[32 * 64 + 32 + k] - p.height[(32 + k) * 64 + 32]).abs().max((p.height[32 * 64 + 32 + k] - p.height[32 * 64 + 31 - k]).abs())).fold(0.0f32, f32::max);
    let high = p.height.iter().fold(0.0f32, |m, h| m.max(h.abs()));
    check((energy - 1.0).abs() < 1e-3, "the waves' energy changed")?;
    check(high > 1e-4 && even < high * 1e-3, "a pebble's rings aren't even")?;
    // The pictures: every pixel drawn, and something to see.
    let (w, h) = (320usize, 200usize);
    let mut px = alloc::vec![0u32; w * h];
    let mut ink = Ink::new(w, h, false, 7);
    for _ in 0..12 {
        ink.step(DT, true);
    }
    ink.render(&mut px, w, h, KEEP);
    let shades = |px: &[u32]| { let mut v: alloc::vec::Vec<u32> = px.iter().map(|p| p & 0x00f0_f0f0).collect(); v.sort_unstable(); v.dedup(); v.len() };
    check(px.iter().all(|p| p & KEEP != 0) && shades(&px) > 8, "the ink's picture is blank")?;
    let mut pond = PondScene::new(w, h, 7);
    pond.pebble(160.0, 100.0);
    for _ in 0..6 {
        pond.step(DT, 4.0);
    }
    px.fill(0);
    pond.render(&mut px, w, h, KEEP);
    check(px.iter().all(|p| p & KEEP != 0) && shades(&px) > 30, "the pond's picture is blank")?;
    // A rope swinging keeps its links' length; water let go isn't squeezed; a leopard's
    // spots grow; four Mandelbrot points at once agree with one at a time; the Earth's
    // orbit keeps its energy.
    let mut rope = crate::math::pbd::Body::new([0.0, 9.8, 0.0]);
    let mut last = rope.add([0.0, 0.0, 0.0], 0.0);
    for k in 1..=20 {
        let n = rope.add([k as f32 * 0.05, 0.0, 0.0], 1.0);
        rope.link(last, n, 0.0, 0.0);
        last = n;
    }
    for _ in 0..30 {
        rope.step(1.0 / 30.0, 30, &|_| {});
    }
    let stretch = rope.worst_stretch();
    check(stretch < 0.01, "a rope's links stretched")?;
    let mut jelly = crate::math::pbd::Body::new([0.0, 0.0, -9.8]);
    jelly.friction = 0.6;
    jelly.keep = 0.8;
    crate::math::pbd::jelly(&mut jelly, [0.0, 0.0, 0.5], [4, 4, 4], 0.15, 4e-5, 0.0);
    for _ in 0..45 {
        jelly.step(1.0 / 30.0, 12, &|q| q[2] = q[2].max(0.0));
    }
    let volume = jelly.volume_kept();
    check((volume - 1.0).abs() < 0.03, "a jelly lost its volume")?;
    let mut water = crate::math::pbf::Liquid::new(30.0, 20.0, (0.5, 8.0, 12.0, 19.5), 0.5);
    for _ in 0..45 {
        water.step(1.0 / 30.0, 4);
    }
    let squeezed = water.most_squeezed();
    check(squeezed < 1.25 && water.p.iter().all(|p| p[0] >= 0.0 && p[0] <= 30.0 && p[1] >= 0.0 && p[1] <= 20.0), "water squeezed or out of its box")?;
    let (_, f, k) = crate::math::rd::KINDS[0];
    let mut coat = crate::math::rd::GrayScott::new(64, 64, f, k);
    coat.seed(32.0, 32.0, 4.0);
    let before = coat.total_v();
    coat.step(1500);
    check(coat.total_v() > before * 3.0, "a leopard's spots didn't grow")?;
    let xs = [-0.8f32, 0.2, -1.3, 0.35];
    let ys = [0.2f32, 0.6, 0.05, -0.4];
    let four = crate::math::fractal::escape4(xs, ys, 200);
    let worst = (0..4).map(|i| { let one = crate::math::fractal::escape(xs[i] as f64, ys[i] as f64, 200); if one < 0.0 || one > 30.0 { 0.0 } else { (one - four[i]).abs() } }).fold(0.0f32, f32::max);
    check(worst < 0.02, "Mandelbrot points four at once differ")?;
    let g = 4.0 * core::f64::consts::PI * core::f64::consts::PI;
    let mut sky = crate::math::orbit::Bodies::new(g, 0.0);
    sky.add([0.0; 3], [0.0; 3], 1.0);
    let (p, v) = crate::math::orbit::orbit_start(g, 1.0, 1.0, 0.0167, 0.0);
    sky.add(p, v, 3e-6);
    let e0 = sky.energy();
    for _ in 0..5000 {
        sky.step(1.0 / 1000.0);
    }
    let drift = ((sky.energy() - e0) / e0).abs();
    check(drift < 1e-6, "the Earth's orbit lost energy")?;
    Ok(format!("{:.1}% of the ink kept, squeezing left {:.1e}; waves' energy {:.5} of what it was, rings even within {:.1e} of their height; a rope within {:.2}% of its length, a jelly {:.2}% of its volume, water squeezed {:.3} at most, a leopard's spots grown, Mandelbrot four at once within {:.4}, the Earth's energy within {:.1e} over 5 years", kept * 100.0, left, energy, even / high, stretch * 100.0, volume * 100.0, squeezed, worst, drift))
}

// ---- as screensavers -------------------------------------------------------------------------

/// One of the experiments left to itself, full screen.
pub struct Saver {
    tab: Tab,
    ink: Option<Ink>,
    pond: Option<PondScene>,
    scene: Option<Box<dyn Scene>>,
    frame: Canvas,
    next: u64,
    /// Seconds until a pebble falls among the rain.
    pebble: f32,
    seed: u32,
    logged: bool,
}

impl Saver {
    pub fn new(tab: Tab, now: u64) -> Saver {
        Saver { tab, ink: None, pond: None, scene: None, frame: Canvas::new(1, 1), next: now, pebble: 2.0, seed: (now as u32).wrapping_mul(0x9e37_79b9) | 1, logged: false }
    }

    pub fn tick(&mut self, now: u64) -> bool {
        if now < self.next {
            return false;
        }
        self.next = now + STEP_TICKS;
        if let Some(s) = &mut self.ink {
            s.step(DT, true);
        }
        if let Some(s) = &mut self.pond {
            self.pebble -= DT;
            if self.pebble <= 0.0 {
                // (Somewhere new each time, by the clock.)
                let k = crate::math::seq::hash(now as u32 ^ self.seed);
                let (w, h) = s.size();
                s.pebble(w as f32 * (0.1 + 0.8 * crate::math::seq::unit(k)), h as f32 * (0.1 + 0.8 * crate::math::seq::unit(crate::math::seq::hash(k))));
                self.pebble = 5.0 + 6.0 * crate::math::seq::unit(crate::math::seq::hash(k ^ 0x5555));
            }
            s.step(DT, 2.5);
        }
        if let Some(s) = &mut self.scene {
            s.step(DT);
        }
        true
    }

    pub fn draw(&mut self, c: &mut Canvas) {
        let (w, h) = (c.w, c.h);
        if self.frame.w != w || self.frame.h != h {
            self.frame = Canvas::new(w, h);
            self.ink = None;
            self.pond = None;
            self.scene = None;
        }
        let t0 = crate::cpu::now_us();
        match self.tab {
            Tab::Ink => self.ink.get_or_insert_with(|| Ink::new(w, h, true, self.seed)).render(&mut self.frame.px, w, h, KEEP),
            Tab::Pond => self.pond.get_or_insert_with(|| PondScene::new(w, h, self.seed)).render(&mut self.frame.px, w, h, KEEP),
            tab => {
                if self.scene.is_none() {
                    self.scene = tab.scene(w, h, self.seed);
                    // (The Mandelbrot set zooms in by itself: its first button.)
                    if tab == Tab::Mandel {
                        if let Some(s) = &mut self.scene {
                            s.button(0);
                        }
                    }
                }
                if let Some(s) = &mut self.scene {
                    s.render(&mut self.frame.px, w, h, KEEP);
                }
            }
        }
        c.blit(&self.frame, 0, 0);
        if !self.logged {
            self.logged = true;
            kprintln!("frame: screensaver {:?} at {}x{}: {} ms a picture", self.tab, w, h, (crate::cpu::now_us() - t0) / 1000);
        }
    }
}
