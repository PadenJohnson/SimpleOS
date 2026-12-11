//! The glass tank the water experiments stand in, on a table: a narrow one, as a wave flume
//! is (thin enough that the water moves only along and up and down). What `liquid.rs` (water
//! as drops) and `waves.rs` (water as columns) share: the tank's size, its place and how it
//! tips, the water seen through its front glass from a field over its cells, the water's top
//! as a surface catching the light, the frame, the tap and the glass, and where the pointer
//! is in it.

use alloc::vec;

use super::view::{self, stick};
use crate::g3d::math::{self, Mat4};
use crate::g3d::mesh::{Mesh, Vertex};
use crate::g3d::stage::{self, Batch, Look, Stage};
use crate::g3d::Texture;

/// The tank, in reaches (a drop's reach in `liquid.rs`): this wide and this high; and how big
/// a reach is (metres): 4 m by 2.25 m.
pub const WIDE: f32 = 80.0;
pub const HIGH: f32 = 45.0;
pub const REACH: f32 = 0.05;
/// The tank's depth front to back (metres).
pub const DEEP: f32 = 0.42;
/// The field's cells a reach, and how many across and down that makes.
pub const CELLS: usize = 3;
pub const FW: usize = WIDE as usize * CELLS;
pub const FH: usize = HIGH as usize * CELLS;

/// A place in the tank (x across, y down from its top, in reaches) in the tank's own frame
/// (metres, its bottom middle at the origin, z up).
pub fn local(x: f32, y: f32) -> (f32, f32) {
    ((x - WIDE / 2.0) * REACH, (HIGH - y) * REACH)
}

/// The water seen through the front glass, as a picture (see-through where there's none),
/// from a field over the tank's cells (how much water is at each, 1 where it's full) and how
/// fast it moves there (`fast`: the speed times the field): deeper blue lower down, lighter
/// where the field thins out at its surface, foaming where it's faster than `foam_from`
/// (the more, the faster, by `foam_gain`).
pub fn front_picture(field: &[f32], fast: &[f32], foam_from: f32, foam_gain: f32) -> Texture {
let (fw, fh) = (FW, FH);
    let mut px = vec![0u32; fw * fh];
    for y in 0..fh {
        let depth = y as f32 / fh as f32;
        let water = [70.0 + (20.0 - 70.0) * depth * 0.7, 160.0 + (80.0 - 160.0) * depth * 0.7, 220.0 + (160.0 - 220.0) * depth * 0.7];
        for x in 0..fw {
            let k = y * fw + x;
            let f = field[k];
            if f < 0.2 {
                continue;
            }
            let rim = ((0.9 - f) / 0.55).clamp(0.0, 1.0) * 0.8;
            let speed = fast[k] / f.max(1e-3);
            let foam = ((speed - foam_from) * foam_gain).clamp(0.0, 0.5);
            let c: [f32; 3] = core::array::from_fn(|i| {
                let lit = water[i] + ([190.0, 228.0, 250.0][i] - water[i]) * rim;
                lit + (250.0 - lit) * foam
            });
            let edge = ((f - 0.2) * 5.0).clamp(0.0, 1.0);
            let a = (edge * 235.0) as u32;
            px[k] = a << 24 | view::rgb_f(c[0], c[1], c[2]);
        }
    }
    Texture::new(fw, fh, px)
}


/// The water's top across the tank as a strip of surface: `tops` is, for each column of
/// cells, how far down from the tank's top the water's top is (in cells; None where there's
/// none), smoothed a little.
pub fn surface_mesh(tops: &[Option<f32>]) -> Mesh {
    let fw = tops.len();
    let mut m = Mesh::default();
    let mut x = 0;
    while x < fw {
        if tops[x].is_none() {
            x += 1;
            continue;
        }
        // A run of columns with water: a strip across the tank.
        let start = m.vertices.len() as u32;
        let mut count = 0u32;
        while x < fw && tops[x].is_some() {
            let at = |i: usize| tops[i.min(fw - 1)].or(tops[x]).unwrap_or(0.0);
            let y = (at(x.saturating_sub(1)) + 2.0 * at(x) + at(x + 1)) / 4.0;
            let slope = (at(x + 1) - at(x.saturating_sub(1))) / 2.0;
            let (lx, lz) = local((x as f32 + 0.5) / CELLS as f32, y / CELLS as f32);
            let n = math::normalize([slope, 0.0, 1.0]);
            for side in [-1.0f32, 1.0] {
                m.vertices.push(Vertex { pos: [lx, side * (DEEP / 2.0 - 0.012), lz], normal: n, uv: [0.0, 0.0] });
            }
            count += 1;
            x += 1;
        }
        for k in 0..count.saturating_sub(1) {
            let a = start + 2 * k;
            m.indices.extend_from_slice(&[a, a + 2, a + 1, a + 1, a + 2, a + 3]);
        }
    }
    m
}

/// The tank on its table: the stage it's drawn on, and what it's made of.
pub struct Tank {
    pub stage: Stage,
    wood: Texture,
    drum: Mesh,
}

impl Tank {
    pub fn new() -> Tank {
        Tank { stage: Stage::new(), wood: view::wood(256, 256, 7, 11), drum: stage::drum(1.0, 1.0, 1.0, 12) }
    }

    /// The tank's place: standing on the table, tipped `tilt` about its bottom middle.
    fn pose(tilt: f32) -> Mat4 {
        Mat4::translate([0.0, 0.0, 0.08]).mul(&Mat4::rotate_y(-tilt))
    }

    /// The picture: the table, the tank tipped `tilt` (with its tap, if `tap`), the water
    /// through its glass (`front`, from `front_picture`) and the water's top (`top`, from
    /// `surface_mesh`).
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32, tilt: f32, tap: bool, front: &Texture, top: &Mesh) {
        let pose = Self::pose(tilt);
        let (tw, th) = (WIDE * REACH, HIGH * REACH);
        let st = &mut self.stage;
        st.begin(w, h, 0);
        st.restless();
        st.camera([0.9, -5.2, 2.6], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], 0.72);
        st.backdrop(0xDDE3EA, 0xF3F1EE);
        st.put(&view::floor(9.0, 5.0, 2.0), &Mat4::IDENTITY, &Look::with(&self.wood).tiled().shiny(0.15));
        st.behind();
        // The tank's frame: its base, and posts and rails along its edges.
        let mut frame = Batch::default();
        frame.add(&stage::block(tw + 0.12, DEEP + 0.12, 0.08, 0.02), &Mat4::translate([0.0, 0.0, -0.08]));
        let (x0, x1, y0, y1) = (-tw / 2.0 - 0.02, tw / 2.0 + 0.02, -DEEP / 2.0 - 0.02, DEEP / 2.0 + 0.02);
        for (a, b) in [([x0, y0, 0.0], [x0, y0, th]), ([x1, y0, 0.0], [x1, y0, th]), ([x0, y1, 0.0], [x0, y1, th]), ([x1, y1, 0.0], [x1, y1, th]), ([x0, y0, th], [x1, y0, th]), ([x0, y1, th], [x1, y1, th]), ([x0, y0, th], [x0, y1, th]), ([x1, y0, th], [x1, y1, th])] {
            frame.add(&self.drum, &stick(a, b, 0.018));
        }
        st.put(&frame.mesh, &pose, &Look::plain(0x9AA4AE).chrome(0.4).shiny(0.6));
        // The tap over the left end.
        if tap {
            let mut tap = Batch::default();
            let (sx, sz) = local(3.0, 0.0);
            tap.add(&self.drum, &stick([sx - 0.5, 0.0, sz + 0.35], [sx, 0.0, sz + 0.35], 0.03));
            tap.add(&self.drum, &stick([sx, 0.0, sz + 0.37], [sx, 0.0, sz + 0.18], 0.03));
            st.put(&tap.mesh, &pose, &Look::plain(0xC8CCD4).chrome(0.8).shiny(0.9));
        }
        // The back glass, the water's top, the water through the front, the front glass.
        let pane = |y: f32| -> Mesh {
            let mut m = Mesh::default();
            // (Each faces the camera, which is in front: their insides, for the back one.)
            let n = [0.0, -1.0, 0.0];
            for (x, z, u, v) in [(-tw / 2.0, 0.0, 0.0, 1.0), (tw / 2.0, 0.0, 1.0, 1.0), (tw / 2.0, th, 1.0, 0.0), (-tw / 2.0, th, 0.0, 0.0)] {
                m.vertices.push(Vertex { pos: [x, y, z], normal: n, uv: [u, v] });
            }
            m.indices = vec![0, 1, 2, 0, 2, 3];
            m
        };
        let back = pane(DEEP / 2.0);
        st.put(&back, &pose, &Look::plain(0xD8E8F0).clear(0.12));
        st.put(&pane(DEEP / 2.0 - 0.01), &pose, &Look::with(front).clear(0.55));
        st.put(top, &pose, &Look::plain(0x5AA0DC).clear(0.8).shiny(0.7));
        st.put(&pane(-DEEP / 2.0 + 0.01), &pose, &Look::with(front).clear(0.9));
        st.put(&pane(-DEEP / 2.0), &pose, &Look::plain(0xE8F4FA).clear(0.08).shiny(0.9));
        // The shadows of the frame on the table.
        let mut placed = frame.mesh.clone();
        for v in placed.vertices.iter_mut() {
            v.pos = pose.point(v.pos);
        }
        st.shadows(&[&placed], 0.0, 0.25);
        view::finish(st, out, w, h, mark);
    }

    /// Where the pointer at (x, y) in the picture is on the tank's middle (its own frame,
    /// untipped): across and down from its top, in reaches.
    pub fn pointer(&self, x: f32, y: f32, tilt: f32) -> Option<(f32, f32)> {
        let (o, d) = self.stage.ray(x, y);
        if d[1].abs() < 1e-6 {
            return None;
        }
        let t = -o[1] / d[1];
        let p = math::add(o, math::scale(d, t));
        // (Undo the tank's place: up by its stand, tipped back.)
        let (px, pz) = (p[0], p[2] - 0.08);
        let (s, c) = (libm::sinf(tilt), libm::cosf(tilt));
        let (lx, lz) = (px * c - pz * s, px * s + pz * c);
        Some((lx / REACH + WIDE / 2.0, HIGH - lz / REACH))
    }
}
