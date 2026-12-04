//! 3D Viewer: turn a solid thing round and look at it. Three solids are built in (a cube, a
//! ball and a ring); models in Solon storage are listed beside them: STL files, the kind 3D
//! printers take, and Wavefront OBJ files.
//!
//! It is also the first thing drawn with Solon's 3D graphics core (`g3d`): every picture
//! here goes through its vertex stage, clipping, rasterizer, depth test and fragment stage,
//! spread over the processor's cores. The line under the picture says how long that took.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::fs::DirEntry;
use crate::g3d::math::{self, Mat4};
use crate::g3d::mesh::Mesh;
use crate::g3d::{self, Address, Cull, Filter, Lit, Pipeline, Sampler, Target, Texture, Viewport};
use crate::gfx::{rgb, text_width, Canvas, Rect, Size};
use crate::interrupts::HZ;
use crate::library::Storage;
use crate::usb::Usb;

const LIST_W: i32 = 250;
const ROW_H: i32 = 38;
const BAR_H: i32 = 54;
const SOLIDS: [&str; 3] = ["Cube", "Ball", "Ring"];
const COLOURS: [(u8, u8, u8); 6] = [(232, 140, 50), (210, 70, 70), (70, 150, 230), (90, 190, 110), (200, 200, 210), (250, 205, 70)];
/// Models bigger than this aren't opened (they'd take minutes to read from a slow stick).
const MAX_FILE: u64 = 96 * 1024 * 1024;

pub struct Viewer3d {
    mesh: Mesh,
    middle: math::V3,
    radius: f32,
    /// Model files found in Solon storage: the folder each is in, and the file.
    files: Vec<(DirEntry, DirEntry)>,
    /// Which is shown: 0 to 2 the solids, from 3 the files.
    chosen: usize,
    /// How the model is turned (radians), and how near the eye is (1: it just fits).
    yaw: f32,
    pitch: f32,
    zoom: f32,
    turning: bool,
    checkered: bool,
    colour: usize,
    /// The pointer's place while the model is being turned by hand.
    drag: Option<(i32, i32)>,
    scroll: i32,
    frame: Canvas,
    depth: Vec<f32>,
    checks: Texture,
    /// The last picture: time taken (µs) and triangles left after culling.
    took_us: u64,
    drawn: u32,
    next_turn: u64,
    /// Pictures drawn of this model so far.
    pictures: u32,
    trouble: Option<String>,
    /// Edit was pressed (the desktop opens the 3D Editor with this model).
    want_edit: bool,
}

pub fn is_model(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    !n.starts_with('.') && (n.ends_with(".stl") || n.ends_with(".obj"))
}

impl Viewer3d {
    pub fn new() -> Self {
        // A board of light and dark squares, to show a texture wrapped on a solid.
        let mut px = vec![0u32; 64 * 64];
        for y in 0..64 {
            for x in 0..64 {
                px[y * 64 + x] = if (x / 8 + y / 8) % 2 == 0 { 0xFFFF_FFFF } else { 0xFF8A_8F99 };
            }
        }
        let mesh = Mesh::torus(0.7, 0.3, 96, 48);
        let (middle, radius) = mesh.bounds();
        Viewer3d { mesh, middle, radius, files: Vec::new(), chosen: 2, yaw: 0.6, pitch: 0.5, zoom: 1.0, turning: true, checkered: false, colour: 0, drag: None, scroll: 0, frame: Canvas::new(1, 1), depth: Vec::new(), checks: Texture { w: 64, h: 64, px }, took_us: 0, drawn: 0, next_turn: 0, pictures: 0, trouble: None, want_edit: false }
    }

    /// The window was opened: look for models again.
    pub fn opened(&mut self, storage: &mut Storage, usb: &mut Usb) {
        self.files = if storage.library.is_some() { storage.all_files(usb, &|n| is_model(n)) } else { Vec::new() };
        self.files.sort_by(|a, b| crate::fs::natural_cmp(&a.1.name, &b.1.name));
        if self.chosen >= 3 + self.files.len() {
            self.choose(2, storage, usb);
        }
    }

    fn choose(&mut self, which: usize, storage: &mut Storage, usb: &mut Usb) {
        self.trouble = None;
        let mesh = match which {
            0 => Ok(Mesh::cube()),
            1 => Ok(Mesh::sphere(48, 96)),
            2 => Ok(Mesh::torus(0.7, 0.3, 96, 48)),
            k => match self.files.get(k - 3) {
                Some((_, f)) if f.size > MAX_FILE => Err(String::from("is too big to open here")),
                Some((_, f)) => storage.read_file(usb, f).map_err(|_| String::from("couldn't be read")).and_then(|d| Mesh::load(&d)),
                None => return,
            },
        };
        match mesh {
            Ok(m) => {
                kprintln!("3d: showing {} ({} triangles)", self.name_of(which), m.triangles());
                (self.middle, self.radius) = m.bounds();
                self.mesh = m;
                self.chosen = which;
                self.zoom = 1.0;
                self.pictures = 0;
            }
            Err(e) => {
                let msg = format!("\"{}\": {}", self.name_of(which), e);
                kprintln!("3d: {}", msg);
                self.trouble = Some(msg);
            }
        }
    }

    fn name_of(&self, which: usize) -> String {
        match which {
            0..=2 => String::from(SOLIDS[which]),
            k => self.files.get(k - 3).map(|f| f.1.name.clone()).unwrap_or_default(),
        }
    }

    /// Turning by itself: a step about thirty times a second while it's in view.
    pub fn tick(&mut self, now: u64, visible: bool) -> bool {
        if !visible || !self.turning || self.drag.is_some() || now < self.next_turn {
            return false;
        }
        // At most thirty pictures a second, and never more than half the time spent drawing
        // (a big model on a slow computer turns in fewer steps, at the same speed).
        let step = (HZ / 30).max(self.took_us * 2 * HZ / 1_000_000).clamp(1, HZ);
        self.next_turn = now + step;
        self.yaw += 0.6 * step as f32 / HZ as f32;
        true
    }

    fn view_rect(r: Rect) -> Rect {
        Rect::new(r.x + LIST_W, r.y, (r.w - LIST_W).max(1), (r.h - BAR_H).max(1))
    }

    /// The bar's buttons: turning, checkered, Edit, then the colours.
    fn buttons(r: Rect) -> ([Rect; 3], [Rect; 6]) {
        let y = r.y + r.h - BAR_H + 9;
        let x = r.x + LIST_W + 14;
        let toggles = [Rect::new(x, y, 150, 36), Rect::new(x + 160, y, 130, 36), Rect::new(x + 300, y, 80, 36)];
        let colours = core::array::from_fn(|k| Rect::new(x + 400 + k as i32 * 42, y + 2, 32, 32));
        (toggles, colours)
    }

    /// Edit was pressed: what to hand to the 3D Editor.
    pub fn take_edit(&mut self) -> Option<crate::editor3d::FromViewer> {
        if !core::mem::take(&mut self.want_edit) {
            return None;
        }
        Some(match self.chosen {
            k @ 0..=2 => crate::editor3d::FromViewer::Solid(k),
            k => {
                let (d, f) = self.files.get(k - 3)?.clone();
                crate::editor3d::FromViewer::File(d, f)
            }
        })
    }

    /// Draw the model into the frame (made the view's size).
    fn render(&mut self, w: usize, h: usize) {
        if self.frame.w != w || self.frame.h != h {
            self.frame = Canvas::new(w, h);
            self.depth = vec![1.0; w * h];
        }
        let t0 = crate::cpu::now_us();
        // A dark backdrop, a little lighter towards the bottom.
        for y in 0..h {
            let k = (y * 22 / h.max(1)) as u8;
            self.frame.px[y * w..(y + 1) * w].fill(rgb(20 + k, 24 + k, 32 + k));
        }
        self.depth.fill(1.0);
        let fovy = 0.7f32;
        // Far enough back that the ball around the model fits.
        let dist = 1.12 / libm::sinf(fovy / 2.0) / self.zoom * if w < h { h as f32 / w as f32 } else { 1.0 };
        let eye = [0.0, 0.0, dist];
        let model = Mat4::rotate_x(self.pitch).mul(&Mat4::rotate_y(self.yaw)).mul(&Mat4::scale([1.0 / self.radius; 3])).mul(&Mat4::translate(math::scale(self.middle, -1.0)));
        let view = Mat4::look_at(eye, [0.0; 3], [0.0, 1.0, 0.0]);
        let proj = Mat4::perspective(fovy, w as f32 / h as f32, (dist - 1.05).max(0.05), dist + 1.5);
        let (cr, cg, cb) = COLOURS[self.colour];
        let shader = Lit {
            mvp: proj.mul(&view).mul(&model),
            model,
            normals: model,
            light: math::normalize([0.45, 0.7, 0.55]),
            eye,
            colour: [cr as f32 / 255.0, cg as f32 / 255.0, cb as f32 / 255.0],
            texture: self.checkered.then_some((&self.checks, Sampler { filter: Filter::Linear, address: Address::Repeat })),
            ambient: 0.22,
            shine: 0.45,
        };
        // Model files don't all wind their triangles one way: both sides are drawn (the
        // shader lights whichever faces the eye).
        let pipe = Pipeline { cull: if self.chosen < 3 { Cull::Back } else { Cull::None }, ..Pipeline::SOLID };
        let mut target = Target { w, h, color: &mut self.frame.px, depth: Some(&mut self.depth) };
        let vp = Viewport::whole(&target);
        let stats = g3d::draw(&mut target, &vp, &pipe, &shader, &self.mesh.vertices, Some(&self.mesh.indices));
        self.drawn = stats.drawn;
        self.took_us = crate::cpu::now_us() - t0;
        // For the log, once a model: how long a picture takes here (the third, when
        // everything has been drawn before).
        self.pictures += 1;
        if self.pictures == 3 {
            kprintln!("3d: {} triangles ({} in view) at {}x{}: {}.{} ms a picture on {} core(s)", stats.triangles, stats.drawn, w, h, self.took_us / 1000, self.took_us % 1000 / 100, crate::smp::threads());
        }
    }

    pub fn draw(&mut self, c: &mut Canvas, r: Rect) {
        const PANEL: u32 = rgb(246, 247, 250);
        const INK: u32 = rgb(28, 32, 42);
        const DIM: u32 = rgb(104, 110, 124);
        const PICK: u32 = rgb(214, 228, 255);
        // The list.
        c.fill_rect(r.x, r.y, LIST_W, r.h, PANEL);
        c.fill_rect(r.x + LIST_W - 1, r.y, 1, r.h, rgb(222, 225, 232));
        let mut y = r.y + 14 - self.scroll;
        let row = |c: &mut Canvas, y: i32, label: &str, picked: bool| {
            if picked {
                c.round_rect(r.x + 8, y, LIST_W - 17, ROW_H - 4, 8, PICK);
            }
            c.text(r.x + 20, y + 8, &crate::photos::ellipsize(label, LIST_W - 44, Size::Small, false), Size::Small, picked, INK);
        };
        c.text(r.x + 20, y, "Solids", Size::Small, true, DIM);
        y += 28;
        for (k, name) in SOLIDS.iter().enumerate() {
            row(c, y, name, self.chosen == k);
            y += ROW_H;
        }
        y += 12;
        c.text(r.x + 20, y, "Your models", Size::Small, true, DIM);
        y += 28;
        if self.files.is_empty() {
            for line in ["Models in Solon storage", "show here: STL files (for", "3D printers) and OBJ files."] {
                c.text(r.x + 20, y, line, Size::Small, false, DIM);
                y += 22;
            }
        }
        for k in 0..self.files.len() {
            if y > r.y - ROW_H && y < r.y + r.h {
                let name = self.files[k].1.name.clone();
                row(c, y, &name, self.chosen == k + 3);
            }
            y += ROW_H;
        }
        // The picture.
        let v = Self::view_rect(r);
        self.render(v.w as usize, v.h as usize);
        c.blit(&self.frame, v.x, v.y);
        if let Some(t) = &self.trouble {
            let tw = text_width(t, Size::Small, false);
            c.round_rect_alpha(v.x + (v.w - tw) / 2 - 16, v.y + 18, tw + 32, 36, 10, rgb(60, 20, 20), 220);
            c.text(v.x + (v.w - tw) / 2, v.y + 26, t, Size::Small, false, rgb(255, 225, 220));
        }
        // The bar under it.
        c.fill_rect(v.x, r.y + r.h - BAR_H, v.w, BAR_H, PANEL);
        let (toggles, colours) = Self::buttons(r);
        for (b, label, on) in [(toggles[0], "Turn by itself", self.turning), (toggles[1], "Checkered", self.checkered), (toggles[2], "Edit", false)] {
            c.round_rect(b.x, b.y, b.w, b.h, 10, if on { rgb(52, 120, 246) } else { rgb(226, 229, 236) });
            let tw = text_width(label, Size::Small, on);
            c.text(b.x + (b.w - tw) / 2, b.y + 9, label, Size::Small, on, if on { rgb(255, 255, 255) } else { INK });
        }
        for (k, b) in colours.iter().enumerate() {
            let (cr, cg, cb) = COLOURS[k];
            if k == self.colour {
                c.round_rect(b.x - 3, b.y - 3, b.w + 6, b.h + 6, 19, rgb(52, 120, 246));
                c.round_rect(b.x - 1, b.y - 1, b.w + 2, b.h + 2, 17, PANEL);
            }
            c.round_rect(b.x, b.y, b.w, b.h, 16, rgb(cr, cg, cb));
        }
        let cores = crate::smp::threads();
        let info = format!("{} triangles, {} in view  \u{b7}  {}.{} ms a picture on {} core{}", self.mesh.triangles(), self.drawn, self.took_us / 1000, self.took_us % 1000 / 100, cores, if cores == 1 { "" } else { "s" });
        // (As much of it as there's room for.)
        let short = format!("{}.{} ms a picture", self.took_us / 1000, self.took_us % 1000 / 100);
        let left = colours[5].x + 50;
        for text in [info, short] {
            let tw = text_width(&text, Size::Small, false);
            if v.x + v.w - tw - 16 >= left {
                c.text(v.x + v.w - tw - 16, r.y + r.h - BAR_H + 18, &text, Size::Small, false, DIM);
                break;
            }
        }
    }

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect, storage: &mut Storage, usb: &mut Usb) -> bool {
        let inside = |b: &Rect| x >= b.x && x < b.x + b.w && y >= b.y && y < b.y + b.h;
        if x < r.x + LIST_W {
            // Rows, as `draw` lays them out.
            let top = r.y + 14 - self.scroll + 28;
            let files_top = top + 3 * ROW_H + 12 + 28;
            let which = if y >= top && y < top + 3 * ROW_H {
                Some(((y - top) / ROW_H) as usize)
            } else if y >= files_top && ((y - files_top) / ROW_H) < self.files.len() as i32 {
                Some(3 + ((y - files_top) / ROW_H) as usize)
            } else {
                None
            };
            if let Some(k) = which {
                self.choose(k, storage, usb);
                return true;
            }
            return false;
        }
        let (toggles, colours) = Self::buttons(r);
        if inside(&toggles[0]) {
            self.turning = !self.turning;
        } else if inside(&toggles[1]) {
            self.checkered = !self.checkered;
        } else if inside(&toggles[2]) {
            self.want_edit = true;
            return false;
        } else if let Some(k) = colours.iter().position(inside) {
            self.colour = k;
        } else if inside(&Self::view_rect(r)) {
            self.drag = Some((x, y));
            return false;
        } else {
            return false;
        }
        true
    }

    /// Turning the model by hand: across turns it round, up and down tips it.
    pub fn on_drag(&mut self, x: i32, y: i32, _r: Rect) -> bool {
        let Some((px, py)) = self.drag else { return false };
        if (x, y) == (px, py) {
            return false;
        }
        self.yaw += (x - px) as f32 * 0.01;
        self.pitch = (self.pitch + (y - py) as f32 * 0.01).clamp(-1.55, 1.55);
        self.drag = Some((x, y));
        true
    }

    pub fn on_release(&mut self) -> bool {
        self.drag.take().is_some()
    }

    /// The wheel: nearer and further over the picture, the list up and down over the list.
    pub fn on_wheel(&mut self, wheel: i8, x: i32, r: Rect) -> bool {
        if x < r.x + LIST_W {
            let rows = 14 + 28 + 3 * ROW_H + 12 + 28 + self.files.len() as i32 * ROW_H + 14;
            let old = self.scroll;
            self.scroll = (self.scroll + wheel as i32 * 48).clamp(0, (rows - r.h).max(0));
            return self.scroll != old;
        }
        let old = self.zoom;
        // (A wheel turned up, away from you, is negative: it comes nearer.)
        self.zoom = (self.zoom * if wheel < 0 { 1.12 } else { 1.0 / 1.12 }).clamp(0.4, 6.0);
        self.zoom != old
    }
}
