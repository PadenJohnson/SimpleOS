//! Editable meshes for the 3D Editor: points shared between faces, faces of any number of
//! corners (counter-clockwise seen from outside), as Blender keeps them. A `Poly` is
//! turned into triangles for drawing (`to_mesh`); the editing operations work on the
//! points that are chosen: extrude, subdivide, merge, delete, flip.
//!
//! The editor's world has z up, as Blender's and 3D printers' have; OBJ files have y up, so
//! reading and writing them turns the model as Blender does (`load`, `obj_text`).
//!
//! Like the rest of `g3d` this uses only `alloc` and `libm`: `tools/g3dtest` checks it.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::math::{self, Mat4, V3};
use super::mesh::{Mesh, Vertex};

#[derive(Clone, Default, Debug)]
pub struct Poly {
    pub pts: Vec<V3>,
    pub faces: Vec<Vec<u32>>,
}

/// An edge between two points (the smaller first) and the faces on each side of it
/// (`NONE` where there's no face).
#[derive(Clone, Copy, Debug)]
pub struct Edge {
    pub a: u32,
    pub b: u32,
    pub f1: u32,
    pub f2: u32,
}

pub const NONE: u32 = u32::MAX;

impl Poly {
    // ---- solids to start from (Blender's sizes: 2 across) ----------------------------------

    pub fn plane() -> Poly {
        Poly { pts: vec![[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]], faces: vec![vec![0, 1, 2, 3]] }
    }

    pub fn cube() -> Poly {
        let pts = (0..8).map(|i| [if i & 1 != 0 { 1.0 } else { -1.0 }, if i & 2 != 0 { 1.0 } else { -1.0 }, if i & 4 != 0 { 1.0 } else { -1.0 }]).collect();
        let faces = vec![vec![0, 2, 3, 1], vec![4, 5, 7, 6], vec![0, 1, 5, 4], vec![2, 6, 7, 3], vec![0, 4, 6, 2], vec![1, 3, 7, 5]];
        Poly { pts, faces }
    }

    /// A ball of radius 1: `segments` around, `rings` from pole to pole.
    pub fn uv_sphere(segments: u32, rings: u32) -> Poly {
        let (s, r) = (segments.max(3), rings.max(2));
        let mut p = Poly::default();
        p.pts.push([0.0, 0.0, 1.0]);
        for i in 1..r {
            let phi = core::f32::consts::PI * i as f32 / r as f32;
            let (rad, z) = (libm::sinf(phi), libm::cosf(phi));
            for j in 0..s {
                let a = core::f32::consts::TAU * j as f32 / s as f32;
                p.pts.push([rad * libm::cosf(a), rad * libm::sinf(a), z]);
            }
        }
        p.pts.push([0.0, 0.0, -1.0]);
        let south = p.pts.len() as u32 - 1;
        let ring = |i: u32, j: u32| 1 + (i - 1) * s + j % s;
        for j in 0..s {
            p.faces.push(vec![0, ring(1, j), ring(1, j + 1)]);
            p.faces.push(vec![south, ring(r - 1, j + 1), ring(r - 1, j)]);
        }
        for i in 1..r - 1 {
            for j in 0..s {
                p.faces.push(vec![ring(i, j), ring(i + 1, j), ring(i + 1, j + 1), ring(i, j + 1)]);
            }
        }
        p
    }

    /// A cylinder of radius 1, 2 high, with `n` sides.
    pub fn cylinder(n: u32) -> Poly {
        let n = n.max(3);
        let mut p = Poly::default();
        for z in [-1.0f32, 1.0] {
            for j in 0..n {
                let a = core::f32::consts::TAU * j as f32 / n as f32;
                p.pts.push([libm::cosf(a), libm::sinf(a), z]);
            }
        }
        for j in 0..n {
            let k = (j + 1) % n;
            p.faces.push(vec![j, k, n + k, n + j]);
        }
        p.faces.push((n..2 * n).collect());
        p.faces.push((0..n).rev().collect());
        p
    }

    /// A cone of radius 1, 2 high, with `n` sides.
    pub fn cone(n: u32) -> Poly {
        let n = n.max(3);
        let mut p = Poly::default();
        for j in 0..n {
            let a = core::f32::consts::TAU * j as f32 / n as f32;
            p.pts.push([libm::cosf(a), libm::sinf(a), -1.0]);
        }
        p.pts.push([0.0, 0.0, 1.0]);
        for j in 0..n {
            p.faces.push(vec![j, (j + 1) % n, n]);
        }
        p.faces.push((0..n).rev().collect());
        p
    }

    /// A ring lying flat: `major` from its middle to the tube's middle, `minor` the tube's
    /// radius.
    pub fn torus(major: f32, minor: f32, around: u32, tube: u32) -> Poly {
        let (na, nt) = (around.max(3), tube.max(3));
        let mut p = Poly::default();
        for i in 0..na {
            let u = core::f32::consts::TAU * i as f32 / na as f32;
            for j in 0..nt {
                let v = core::f32::consts::TAU * j as f32 / nt as f32;
                let r = major + minor * libm::cosf(v);
                p.pts.push([r * libm::cosf(u), r * libm::sinf(u), minor * libm::sinf(v)]);
            }
        }
        let at = |i: u32, j: u32| (i % na) * nt + j % nt;
        for i in 0..na {
            for j in 0..nt {
                p.faces.push(vec![at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)]);
            }
        }
        p
    }

    // ---- looking at it ----------------------------------------------------------------------

    /// A face's normal, as long as twice its area (Newell's way, right for faces that
    /// aren't quite flat).
    pub fn face_normal(&self, f: usize) -> V3 {
        newell(self.faces[f].iter().map(|&i| self.pts[i as usize]))
    }

    /// The middle of a face.
    pub fn face_centre(&self, f: usize) -> V3 {
        let face = &self.faces[f];
        let sum = face.iter().fold([0.0; 3], |s, &i| math::add(s, self.pts[i as usize]));
        math::scale(sum, 1.0 / face.len().max(1) as f32)
    }

    /// Every edge once, with the faces either side.
    pub fn edges(&self) -> Vec<Edge> {
        let mut map: BTreeMap<(u32, u32), usize> = BTreeMap::new();
        let mut out: Vec<Edge> = Vec::new();
        for (fi, f) in self.faces.iter().enumerate() {
            for k in 0..f.len() {
                let (a, b) = (f[k], f[(k + 1) % f.len()]);
                if a == b {
                    continue;
                }
                let key = (a.min(b), a.max(b));
                match map.get(&key) {
                    Some(&e) => {
                        if out[e].f2 == NONE {
                            out[e].f2 = fi as u32;
                        }
                    }
                    None => {
                        map.insert(key, out.len());
                        out.push(Edge { a: key.0, b: key.1, f1: fi as u32, f2: NONE });
                    }
                }
            }
        }
        out
    }

    pub fn triangles(&self) -> usize {
        self.faces.iter().map(|f| f.len().saturating_sub(2)).sum()
    }

    /// The same shape in no more than `target` triangles (`simplify`: quadric error
    /// metrics), its faces made triangles.
    pub fn simplified(&self, target: usize) -> Poly {
        let mut idx = Vec::with_capacity(self.triangles() * 3);
        for f in self.faces.iter().filter(|f| f.len() >= 3 && f.iter().all(|&i| (i as usize) < self.pts.len())) {
            for k in 1..f.len() - 1 {
                idx.extend_from_slice(&[f[0], f[k], f[k + 1]]);
            }
        }
        let s = super::simplify::simplify(&self.pts, &idx, target);
        Poly { pts: s.positions, faces: s.indices.chunks_exact(3).map(|t| t.to_vec()).collect() }
    }

    /// Triangles to draw: each face a fan from its first corner, each corner a vertex of its
    /// own. `smooth`: a corner's normal is the average of the faces meeting there that bend
    /// less than about 40 degrees from its own (so a ball looks round and a cylinder keeps
    /// its rims); otherwise each face is flat.
    pub fn to_mesh(&self, smooth: bool) -> Mesh {
        let normals: Vec<V3> = (0..self.faces.len()).map(|f| self.face_normal(f)).collect();
        let unit: Vec<V3> = normals.iter().map(|&n| math::normalize(n)).collect();
        let mut around: Vec<Vec<u32>> = Vec::new();
        if smooth {
            around = vec![Vec::new(); self.pts.len()];
            for (fi, f) in self.faces.iter().enumerate() {
                for &i in f {
                    if let Some(a) = around.get_mut(i as usize) {
                        a.push(fi as u32);
                    }
                }
            }
        }
        let mut m = Mesh::default();
        for (fi, f) in self.faces.iter().enumerate() {
            if f.len() < 3 || f.iter().any(|&i| i as usize >= self.pts.len()) {
                continue;
            }
            let base = m.vertices.len() as u32;
            for &i in f {
                let normal = if smooth {
                    let sum = around[i as usize].iter().filter(|&&g| math::dot(unit[g as usize], unit[fi]) > 0.76).fold([0.0; 3], |s, &g| math::add(s, normals[g as usize]));
                    math::normalize(sum)
                } else {
                    unit[fi]
                };
                m.vertices.push(Vertex { pos: self.pts[i as usize], normal, uv: [0.0, 0.0] });
            }
            for k in 1..f.len() as u32 - 1 {
                m.indices.extend_from_slice(&[base, base + k, base + k + 1]);
            }
        }
        m
    }

    /// From drawn triangles (an STL file): points in the same place made one.
    pub fn from_mesh(m: &Mesh) -> Poly {
        let mut p = Poly::default();
        let mut at: BTreeMap<[i32; 3], u32> = BTreeMap::new();
        let mut index = |v: V3, p: &mut Poly| -> u32 {
            let key = v.map(|c| libm::roundf(c * 100_000.0) as i32);
            *at.entry(key).or_insert_with(|| {
                p.pts.push(v);
                p.pts.len() as u32 - 1
            })
        };
        for t in m.indices.chunks(3) {
            if t.len() < 3 {
                break;
            }
            let ids = [index(m.vertices[t[0] as usize].pos, &mut p), index(m.vertices[t[1] as usize].pos, &mut p), index(m.vertices[t[2] as usize].pos, &mut p)];
            if ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2] {
                p.faces.push(ids.to_vec());
            }
        }
        p
    }

    /// The middle of its bounding box.
    pub fn centre(&self) -> V3 {
        if self.pts.is_empty() {
            return [0.0; 3];
        }
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in &self.pts {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        math::scale(math::add(lo, hi), 0.5)
    }

    pub fn translate(&mut self, d: V3) {
        for p in self.pts.iter_mut() {
            *p = math::add(*p, d);
        }
    }

    // ---- editing (on the chosen points: `sel`, one flag a point) ----------------------------

    /// Faces all of whose corners are chosen.
    pub fn chosen_faces(&self, sel: &[bool]) -> Vec<usize> {
        (0..self.faces.len()).filter(|&f| !self.faces[f].is_empty() && self.faces[f].iter().all(|&i| sel.get(i as usize).copied().unwrap_or(false))).collect()
    }

    /// Pull the chosen faces out as a block (Blender's "Extrude Region"): their points are
    /// copied, the faces move to the copies, and the edges round the block are joined to the
    /// copies by new side faces. The copies become the chosen points. Returns the direction
    /// the faces face (to move them along), or None if no whole face is chosen.
    pub fn extrude(&mut self, sel: &mut Vec<bool>) -> Option<V3> {
        let region = self.chosen_faces(sel);
        if region.is_empty() {
            return None;
        }
        let in_region: Vec<bool> = (0..self.faces.len()).map(|f| region.binary_search(&f).is_ok()).collect();
        // Edges of the block, as the block's faces go round: those not also gone round the
        // other way by another face of the block are its rim.
        let mut directed: BTreeMap<(u32, u32), u32> = BTreeMap::new();
        for &f in &region {
            let face = &self.faces[f];
            for k in 0..face.len() {
                *directed.entry((face[k], face[(k + 1) % face.len()])).or_insert(0) += 1;
            }
        }
        let rim: Vec<(u32, u32)> = directed.keys().copied().filter(|&(a, b)| !directed.contains_key(&(b, a))).collect();
        if rim.is_empty() {
            return None; // the whole of a closed solid: nothing to pull it away from
        }
        let normal = math::normalize(region.iter().fold([0.0; 3], |s, &f| math::add(s, self.face_normal(f))));
        // The copies.
        let mut copy: BTreeMap<u32, u32> = BTreeMap::new();
        for &f in &region {
            for &i in &self.faces[f] {
                copy.entry(i).or_insert_with(|| {
                    self.pts.push(self.pts[i as usize]);
                    self.pts.len() as u32 - 1
                });
            }
        }
        for &(a, b) in &rim {
            self.faces.push(vec![a, b, copy[&b], copy[&a]]);
        }
        for (f, inside) in in_region.iter().enumerate() {
            if *inside {
                for i in self.faces[f].iter_mut() {
                    *i = copy[i];
                }
            }
        }
        sel.clear();
        sel.resize(self.pts.len(), false);
        for &c in copy.values() {
            sel[c as usize] = true;
        }
        self.compact(sel);
        Some(normal)
    }

    /// Cut each chosen face into smaller ones through the middles of its edges: triangles
    /// into four triangles, other faces into one four-sided face a corner. Faces beside
    /// them get the new middle points too, so no gap opens. The new points are chosen too.
    pub fn subdivide(&mut self, sel: &mut Vec<bool>) -> bool {
        let chosen = self.chosen_faces(sel);
        if chosen.is_empty() {
            return false;
        }
        let mut mid: BTreeMap<(u32, u32), u32> = BTreeMap::new();
        let mut midpoint = |a: u32, b: u32, p: &mut Poly| -> u32 {
            *mid.entry((a.min(b), a.max(b))).or_insert_with(|| {
                p.pts.push(math::scale(math::add(p.pts[a as usize], p.pts[b as usize]), 0.5));
                p.pts.len() as u32 - 1
            })
        };
        let mut new_faces: Vec<Vec<u32>> = Vec::new();
        let mut keep = vec![true; self.faces.len()];
        for &f in &chosen {
            keep[f] = false;
            let face = self.faces[f].clone();
            let n = face.len();
            let m: Vec<u32> = (0..n).map(|k| midpoint(face[k], face[(k + 1) % n], self)).collect();
            if n == 3 {
                new_faces.push(vec![face[0], m[0], m[2]]);
                new_faces.push(vec![m[0], face[1], m[1]]);
                new_faces.push(vec![m[2], m[1], face[2]]);
                new_faces.push(vec![m[0], m[1], m[2]]);
            } else {
                let c = math::scale(face.iter().fold([0.0; 3], |s, &i| math::add(s, self.pts[i as usize])), 1.0 / n as f32);
                self.pts.push(c);
                let ci = self.pts.len() as u32 - 1;
                for k in 0..n {
                    new_faces.push(vec![face[k], m[k], ci, m[(k + n - 1) % n]]);
                }
            }
        }
        // The neighbours: a middle point on one of their edges goes into them.
        for (f, k) in keep.iter().enumerate() {
            if !*k {
                continue;
            }
            let face = &self.faces[f];
            let mut out = Vec::with_capacity(face.len() + 2);
            for j in 0..face.len() {
                let (a, b) = (face[j], face[(j + 1) % face.len()]);
                out.push(a);
                if let Some(&m) = mid.get(&(a.min(b), a.max(b))) {
                    out.push(m);
                }
            }
            new_faces.push(out);
        }
        // (The neighbours come after the new faces; the order doesn't matter.)
        self.faces = new_faces;
        // The new points are chosen; the old choice stays.
        sel.resize(self.pts.len(), true);
        true
    }

    /// Bring the chosen points together at their middle, as one point (Blender's "Merge
    /// at Center"). Faces left with fewer than three corners go.
    pub fn merge(&mut self, sel: &mut Vec<bool>) -> bool {
        let chosen: Vec<u32> = (0..self.pts.len() as u32).filter(|&i| sel.get(i as usize).copied().unwrap_or(false)).collect();
        if chosen.len() < 2 {
            return false;
        }
        let middle = math::scale(chosen.iter().fold([0.0; 3], |s, &i| math::add(s, self.pts[i as usize])), 1.0 / chosen.len() as f32);
        let keep = chosen[0];
        self.pts[keep as usize] = middle;
        for f in self.faces.iter_mut() {
            for i in f.iter_mut() {
                if sel.get(*i as usize).copied().unwrap_or(false) {
                    *i = keep;
                }
            }
            f.dedup();
            while f.len() > 1 && f.first() == f.last() {
                f.pop();
            }
        }
        self.faces.retain(|f| f.len() >= 3);
        for (i, s) in sel.iter_mut().enumerate() {
            *s = i as u32 == keep;
        }
        self.compact(sel);
        true
    }

    /// Take away the chosen points and every face that uses one of them.
    pub fn delete(&mut self, sel: &mut Vec<bool>) -> bool {
        if !sel.iter().any(|&s| s) {
            return false;
        }
        self.faces.retain(|f| !f.iter().any(|&i| sel.get(i as usize).copied().unwrap_or(false)));
        // The chosen points are used by no face now: `compact` drops them (and any other
        // point left on its own).
        sel.iter_mut().for_each(|s| *s = false);
        self.compact(sel);
        true
    }

    /// Turn the chosen faces (all of them if none is chosen) inside out.
    pub fn flip(&mut self, sel: &[bool]) -> usize {
        let mut chosen = self.chosen_faces(sel);
        if chosen.is_empty() {
            chosen = (0..self.faces.len()).collect();
        }
        for &f in &chosen {
            self.faces[f].reverse();
        }
        chosen.len()
    }

    fn used(&self) -> Vec<bool> {
        let mut used = vec![false; self.pts.len()];
        for f in &self.faces {
            for &i in f {
                if let Some(u) = used.get_mut(i as usize) {
                    *u = true;
                }
            }
        }
        used
    }

    /// Drop points no face uses (the choice follows the points that stay).
    pub fn compact(&mut self, sel: &mut Vec<bool>) {
        let used = self.used();
        if used.iter().all(|&u| u) {
            sel.resize(self.pts.len(), false);
            return;
        }
        let mut map = vec![NONE; self.pts.len()];
        let mut pts = Vec::with_capacity(self.pts.len());
        let mut s = Vec::with_capacity(self.pts.len());
        for (i, &u) in used.iter().enumerate() {
            if u {
                map[i] = pts.len() as u32;
                pts.push(self.pts[i]);
                s.push(sel.get(i).copied().unwrap_or(false));
            }
        }
        for f in self.faces.iter_mut() {
            for i in f.iter_mut() {
                *i = map[*i as usize];
            }
        }
        self.pts = pts;
        *sel = s;
    }
}

/// The normal of a polygon through these points, twice its area long (Newell).
fn newell(pts: impl Iterator<Item = V3> + Clone) -> V3 {
    let v: Vec<V3> = pts.collect();
    let mut n = [0.0f32; 3];
    for k in 0..v.len() {
        let (a, b) = (v[k], v[(k + 1) % v.len()]);
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    n
}

// ---- files ------------------------------------------------------------------------------------

/// One thing read from a file: its name, its shape (moved so its middle is at 0, 0, 0),
/// where its middle was, its colour if the file said, and whether its faces are smooth
/// (OBJ's "s 1").
pub struct Loaded {
    pub name: String,
    pub poly: Poly,
    pub at: V3,
    pub colour: Option<u32>,
    pub smooth: bool,
    /// What it's made of, if the file says ("metal", "glass"...; empty: it doesn't).
    pub finish: String,
}

/// The things in a model file: an STL file is one; an OBJ file has one an "o" (or "g")
/// line, and keeps its faces' corners as they are. OBJ's y-up becomes z-up.
pub fn load(data: &[u8], name: &str) -> Result<Vec<Loaded>, String> {
    let head = core::str::from_utf8(&data[..data.len().min(512)]).unwrap_or("");
    let stl = super::mesh::is_binary_stl(data) || head.trim_start().starts_with("solid");
    let mut out = Vec::new();
    if stl {
        let m = Mesh::load(data)?;
        out.push(Loaded { name: String::from(name), poly: Poly::from_mesh(&m), at: [0.0; 3], colour: None, smooth: false, finish: String::new() });
    } else {
        out = obj(data, name)?;
    }
    out.retain(|l| !l.poly.faces.is_empty());
    if out.is_empty() {
        return Err(String::from("there are no faces in it"));
    }
    for l in out.iter_mut() {
        if l.poly.pts.iter().any(|p| p.iter().any(|c| !c.is_finite())) {
            return Err(String::from("it has points that aren't numbers"));
        }
        let c = l.poly.centre();
        l.poly.translate(math::scale(c, -1.0));
        l.at = c;
    }
    Ok(out)
}

fn obj(data: &[u8], name: &str) -> Result<Vec<Loaded>, String> {
    let text = String::from_utf8_lossy(data);
    let mut pos: Vec<V3> = Vec::new();
    let mut out: Vec<Loaded> = Vec::new();
    // The thing being read, and its own numbers for the file's points.
    let mut cur = Loaded { name: String::from(name), poly: Poly::default(), at: [0.0; 3], colour: None, smooth: false, finish: String::new() };
    let mut local: BTreeMap<usize, u32> = BTreeMap::new();
    let num = |s: Option<&str>| s.and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.0);
    for line in text.lines() {
        let mut w = line.split_whitespace();
        match w.next() {
            Some("v") => {
                let (x, y, z) = (num(w.next()), num(w.next()), num(w.next()));
                pos.push([x, -z, y]);
            }
            Some("o") | Some("g") => {
                let n: Vec<&str> = w.collect();
                let n = if n.is_empty() { String::from(name) } else { n.join(" ") };
                if cur.poly.faces.is_empty() {
                    cur.name = n;
                } else {
                    out.push(core::mem::replace(&mut cur, Loaded { name: n, poly: Poly::default(), at: [0.0; 3], colour: None, smooth: false, finish: String::new() }));
                    local.clear();
                }
            }
            Some("s") => cur.smooth = matches!(w.next(), Some(v) if v != "off" && v != "0"),
            Some("usemtl") => {
                // "colour_rrggbb", or with what it's made of after it: "colour_rrggbb_metal".
                if let Some(m) = w.next().and_then(|m| m.strip_prefix("colour_")) {
                    let (hex, finish) = m.split_once('_').unwrap_or((m, ""));
                    if let Ok(c) = u32::from_str_radix(hex, 16) {
                        if cur.colour.is_none() {
                            cur.colour = Some(c & 0xFF_FFFF);
                            cur.finish = String::from(finish);
                        }
                    }
                }
            }
            Some("f") => {
                let mut face = Vec::new();
                for c in w {
                    let Some(i) = c.split('/').next().and_then(|s| s.parse::<i64>().ok()) else { continue };
                    let k = if i < 0 { pos.len() as i64 + i } else { i - 1 };
                    if k < 0 || k as usize >= pos.len() {
                        continue;
                    }
                    let k = k as usize;
                    let li = *local.entry(k).or_insert_with(|| {
                        cur.poly.pts.push(pos[k]);
                        cur.poly.pts.len() as u32 - 1
                    });
                    if face.last() != Some(&li) {
                        face.push(li);
                    }
                }
                while face.len() > 1 && face.first() == face.last() {
                    face.pop();
                }
                if face.len() >= 3 {
                    cur.poly.faces.push(face);
                }
            }
            _ => {}
        }
    }
    out.push(cur);
    if pos.is_empty() {
        return Err(String::from("it isn't a model Solon can read (STL or OBJ)"));
    }
    Ok(out)
}

/// A thing to write: its name, shape, where it is (model to world), colour and shading.
pub struct ToSave<'a> {
    pub name: &'a str,
    pub poly: &'a Poly,
    pub model: Mat4,
    pub colour: u32,
    pub smooth: bool,
    /// What it's made of ("metal", "glass"...), written after the colour; empty: nothing.
    pub finish: &'a str,
}

/// An OBJ file of these things, each its own "o", with y up again and its colour as the
/// name of its material ("colour_rrggbb", or "colour_rrggbb_metal" with what it's made of;
/// Blender shows the name and Solon reads it back).
pub fn obj_text(things: &[ToSave]) -> String {
    let mut s = String::from("# Made with SimpleOS's 3D Editor\n");
    let mut base = 1usize;
    for t in things {
        let name: String = t.name.chars().map(|c| if c.is_whitespace() { '_' } else { c }).collect();
        let finish = if t.finish.is_empty() { String::new() } else { format!("_{}", t.finish) };
        s.push_str(&format!("o {}\nusemtl colour_{:06x}{}\ns {}\n", name, t.colour & 0xFF_FFFF, finish, if t.smooth { "1" } else { "off" }));
        for p in &t.poly.pts {
            let w = t.model.point(*p);
            s.push_str(&format!("v {:.6} {:.6} {:.6}\n", w[0], w[2], -w[1]));
        }
        for f in &t.poly.faces {
            s.push_str("f");
            for &i in f {
                s.push_str(&format!(" {}", base + i as usize));
            }
            s.push('\n');
        }
        base += t.poly.pts.len();
    }
    s
}

/// A binary STL file of these things (what 3D printers take): every face cut into
/// triangles, z up, in the editor's units (a printer program usually reads them as mm).
pub fn stl_binary(things: &[ToSave]) -> Vec<u8> {
    let mut tris: Vec<[V3; 3]> = Vec::new();
    for t in things {
        let w: Vec<V3> = t.poly.pts.iter().map(|&p| t.model.point(p)).collect();
        for f in &t.poly.faces {
            for k in 1..f.len().saturating_sub(1) {
                tris.push([w[f[0] as usize], w[f[k] as usize], w[f[k + 1] as usize]]);
            }
        }
    }
    let mut out = Vec::with_capacity(84 + tris.len() * 50);
    let mut head = [b' '; 80];
    let label = b"Made with SimpleOS's 3D Editor";
    head[..label.len()].copy_from_slice(label);
    out.extend_from_slice(&head);
    out.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for t in &tris {
        let n = math::normalize(math::cross(math::sub(t[1], t[0]), math::sub(t[2], t[0])));
        for v in [n, t[0], t[1], t[2]] {
            for c in v {
                out.extend_from_slice(&c.to_le_bytes());
            }
        }
        out.extend_from_slice(&[0, 0]);
    }
    out
}
