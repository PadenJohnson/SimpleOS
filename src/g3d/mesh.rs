//! Meshes for `g3d`: a few solids made here, and models read from the two formats nearly
//! every 3D program writes: STL (what 3D printers take; text or binary) and Wavefront OBJ.

use alloc::string::String;
use alloc::vec::Vec;

use super::math::{self, V3};

/// A corner of a triangle: where it is, which way the surface faces there, and its place
/// on a texture.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct Vertex {
    pub pos: V3,
    pub normal: V3,
    pub uv: [f32; 2],
}

/// Triangles: three indices each into the vertices, counter-clockwise seen from outside.
#[derive(Clone, Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

impl Mesh {
    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }

    /// The middle of the mesh and the radius of a ball around it that holds all of it.
    pub fn bounds(&self) -> (V3, f32) {
        if self.vertices.is_empty() {
            return ([0.0; 3], 1.0);
        }
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for v in &self.vertices {
            for k in 0..3 {
                lo[k] = lo[k].min(v.pos[k]);
                hi[k] = hi[k].max(v.pos[k]);
            }
        }
        let mid = math::scale(math::add(lo, hi), 0.5);
        let r = self.vertices.iter().map(|v| math::length(math::sub(v.pos, mid))).fold(0.0f32, f32::max);
        (mid, if r > 0.0 { r } else { 1.0 })
    }

    /// Give every triangle its own three corners with the triangle's flat normal (for
    /// models that come without normals).
    fn flat(positions: &[V3], faces: &[[u32; 3]]) -> Mesh {
        let mut m = Mesh::default();
        for f in faces {
            let p = [positions[f[0] as usize], positions[f[1] as usize], positions[f[2] as usize]];
            let n = math::normalize(math::cross(math::sub(p[1], p[0]), math::sub(p[2], p[0])));
            for q in p {
                m.indices.push(m.vertices.len() as u32);
                m.vertices.push(Vertex { pos: q, normal: n, uv: [0.0, 0.0] });
            }
        }
        m.smooth(0.8);
        m
    }

    /// Round off the facets: each corner's normal becomes the average of the normals of
    /// the triangles meeting at that point, those within the crease angle of its own
    /// (`cos`: that angle's cosine), so curved surfaces look curved and real edges stay.
    fn smooth(&mut self, cos: f32) {
        use alloc::collections::BTreeMap;
        let mut at: BTreeMap<[u32; 3], Vec<u32>> = BTreeMap::new();
        for (i, v) in self.vertices.iter().enumerate() {
            // (-0.0 and 0.0 are the same place.)
            at.entry(v.pos.map(|c| (c + 0.0).to_bits())).or_default().push(i as u32);
        }
        let flat: Vec<V3> = self.vertices.iter().map(|v| v.normal).collect();
        for group in at.values().filter(|g| g.len() > 1 && g.len() <= 64) {
            for &i in group {
                let own = flat[i as usize];
                let sum = group.iter().map(|&j| flat[j as usize]).filter(|n| math::dot(*n, own) >= cos).fold([0.0; 3], math::add);
                self.vertices[i as usize].normal = math::normalize(sum);
            }
        }
    }

    /// The same shape in no more than `target` triangles (`simplify`): flat or gently
    /// curved parts thinned out first, corners and creases kept; normals worked out again
    /// (with the crease angle), texture coordinates from the corners that stayed.
    pub fn simplified(&self, target: usize) -> Mesh {
        let positions: Vec<V3> = self.vertices.iter().map(|v| v.pos).collect();
        let s = super::simplify::simplify(&positions, &self.indices, target);
        let faces: Vec<[u32; 3]> = s.indices.chunks_exact(3).map(|f| [f[0], f[1], f[2]]).collect();
        let mut m = Mesh::flat(&s.positions, &faces);
        // (`flat` gives each triangle its own three corners, in order.)
        for (k, v) in m.vertices.iter_mut().enumerate() {
            v.uv = self.vertices[s.from[s.indices[k] as usize] as usize].uv;
        }
        m
    }

    /// A cube from -1 to 1 each way, each side with the whole texture.
    pub fn cube() -> Mesh {
        let mut m = Mesh::default();
        // Each side: its outward direction and two directions across it (right, up).
        let sides: [(V3, V3, V3); 6] = [
            ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
            ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
            ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
            ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ];
        for (n, r, u) in sides {
            let base = m.vertices.len() as u32;
            for (a, b) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let pos = math::add(n, math::add(math::scale(r, a), math::scale(u, b)));
                m.vertices.push(Vertex { pos, normal: n, uv: [(a + 1.0) / 2.0, (1.0 - b) / 2.0] });
            }
            m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        m
    }

    /// A ball of radius 1: `rings` bands from pole to pole, `segments` around.
    pub fn sphere(rings: u32, segments: u32) -> Mesh {
        let (rings, segments) = (rings.max(2), segments.max(3));
        let mut m = Mesh::default();
        for i in 0..=rings {
            let v = i as f32 / rings as f32;
            let (sp, cp) = (libm::sinf(v * core::f32::consts::PI), libm::cosf(v * core::f32::consts::PI));
            for j in 0..=segments {
                let u = j as f32 / segments as f32;
                let a = u * core::f32::consts::TAU;
                let n = [sp * libm::cosf(a), cp, -sp * libm::sinf(a)];
                m.vertices.push(Vertex { pos: n, normal: n, uv: [u, v] });
            }
        }
        for i in 0..rings {
            for j in 0..segments {
                let (a, b) = (i * (segments + 1) + j, (i + 1) * (segments + 1) + j);
                m.indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
            }
        }
        m
    }

    /// A ball of radius 1 made from an icosahedron's twenty triangles, each cut into four
    /// `n` times and pushed out onto the ball: its corners spread almost evenly, with no
    /// crowding at the poles (10 · 4ⁿ + 2 corners).
    pub fn icosphere(n: u32) -> Mesh {
        let t = (1.0 + libm::sqrtf(5.0)) / 2.0;
        let mut pts: Vec<V3> = [[-1.0, t, 0.0], [1.0, t, 0.0], [-1.0, -t, 0.0], [1.0, -t, 0.0], [0.0, -1.0, t], [0.0, 1.0, t], [0.0, -1.0, -t], [0.0, 1.0, -t], [t, 0.0, -1.0], [t, 0.0, 1.0], [-t, 0.0, -1.0], [-t, 0.0, 1.0]].iter().map(|&p| math::normalize(p)).collect();
        let mut tris: Vec<[u32; 3]> = alloc::vec![[0, 11, 5], [0, 5, 1], [0, 1, 7], [0, 7, 10], [0, 10, 11], [1, 5, 9], [5, 11, 4], [11, 10, 2], [10, 7, 6], [7, 1, 8], [3, 9, 4], [3, 4, 2], [3, 2, 6], [3, 6, 8], [3, 8, 9], [4, 9, 5], [2, 4, 11], [6, 2, 10], [8, 6, 7], [9, 8, 1]];
        for _ in 0..n {
            let mut middles: alloc::collections::BTreeMap<(u32, u32), u32> = alloc::collections::BTreeMap::new();
            let mut middle = |a: u32, b: u32, pts: &mut Vec<V3>| -> u32 {
                let key = (a.min(b), a.max(b));
                *middles.entry(key).or_insert_with(|| {
                    pts.push(math::normalize(math::scale(math::add(pts[a as usize], pts[b as usize]), 0.5)));
                    (pts.len() - 1) as u32
                })
            };
            let mut next = Vec::with_capacity(tris.len() * 4);
            for [a, b, c] in tris {
                let (ab, bc, ca) = (middle(a, b, &mut pts), middle(b, c, &mut pts), middle(c, a, &mut pts));
                next.extend_from_slice(&[[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
            }
            tris = next;
        }
        let mut m = Mesh::default();
        for p in pts {
            let u = 0.5 + libm::atan2f(p[0], -p[2]) / core::f32::consts::TAU;
            let v = 0.5 - libm::asinf(p[1].clamp(-1.0, 1.0)) / core::f32::consts::PI;
            m.vertices.push(Vertex { pos: p, normal: p, uv: [u, v] });
        }
        m.indices = tris.into_iter().flatten().collect();
        m
    }

    /// A ring (torus) lying flat: `major` from its middle to the tube's middle, `minor` the
    /// tube's radius.
    pub fn torus(major: f32, minor: f32, around: u32, tube: u32) -> Mesh {
        let (around, tube) = (around.max(3), tube.max(3));
        let mut m = Mesh::default();
        for i in 0..=around {
            let u = i as f32 / around as f32;
            let (su, cu) = (libm::sinf(u * core::f32::consts::TAU), libm::cosf(u * core::f32::consts::TAU));
            for j in 0..=tube {
                let v = j as f32 / tube as f32;
                let (sv, cv) = (libm::sinf(v * core::f32::consts::TAU), libm::cosf(v * core::f32::consts::TAU));
                let n = [cu * cv, sv, -su * cv];
                let pos = [cu * (major + minor * cv), minor * sv, -su * (major + minor * cv)];
                m.vertices.push(Vertex { pos, normal: n, uv: [u * 4.0, v] });
            }
        }
        for i in 0..around {
            for j in 0..tube {
                let (a, b) = (i * (tube + 1) + j, (i + 1) * (tube + 1) + j);
                m.indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
            }
        }
        m
    }

    /// A model file's triangles: STL (binary or text) or OBJ, told apart by what's in it.
    pub fn load(data: &[u8]) -> Result<Mesh, String> {
        let text_start = core::str::from_utf8(&data[..data.len().min(512)]).unwrap_or("");
        let m = if is_binary_stl(data) {
            stl_binary(data)
        } else if text_start.trim_start().starts_with("solid") {
            stl_text(data)
        } else {
            obj(data)
        }?;
        if m.indices.is_empty() {
            return Err(String::from("there are no triangles in it"));
        }
        if m.vertices.iter().any(|v| v.pos.iter().any(|c| !c.is_finite())) {
            return Err(String::from("it has points that aren't numbers"));
        }
        Ok(m)
    }
}

/// Binary STL: 80 bytes of anything, a count, then 50 bytes a triangle; the size must fit.
pub fn is_binary_stl(d: &[u8]) -> bool {
    d.len() >= 84 && {
        let n = u32::from_le_bytes([d[80], d[81], d[82], d[83]]) as usize;
        n > 0 && d.len() == 84 + n * 50
    }
}

fn stl_binary(d: &[u8]) -> Result<Mesh, String> {
    let n = u32::from_le_bytes([d[80], d[81], d[82], d[83]]) as usize;
    let f = |o: usize| f32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]);
    let mut positions = Vec::with_capacity(n * 3);
    let mut faces = Vec::with_capacity(n);
    for t in 0..n {
        let o = 84 + t * 50 + 12;
        for k in 0..3 {
            positions.push([f(o + k * 12), f(o + k * 12 + 4), f(o + k * 12 + 8)]);
        }
        faces.push([t as u32 * 3, t as u32 * 3 + 1, t as u32 * 3 + 2]);
    }
    Ok(Mesh::flat(&positions, &faces))
}

fn stl_text(d: &[u8]) -> Result<Mesh, String> {
    let text = String::from_utf8_lossy(d);
    let mut positions: Vec<V3> = Vec::new();
    for line in text.lines() {
        let mut w = line.split_whitespace();
        if w.next() == Some("vertex") {
            let mut p = [0.0f32; 3];
            for c in p.iter_mut() {
                *c = w.next().and_then(|s| s.parse().ok()).ok_or("a point in it can't be read")?;
            }
            positions.push(p);
        }
    }
    let faces: Vec<[u32; 3]> = (0..positions.len() as u32 / 3).map(|t| [t * 3, t * 3 + 1, t * 3 + 2]).collect();
    Ok(Mesh::flat(&positions, &faces))
}

/// OBJ: "v x y z" points, optional "vn" normals and "vt" texture coordinates, "f" faces of
/// three or more corners written point/texture/normal, counted from 1 (or back from the
/// end when negative).
fn obj(d: &[u8]) -> Result<Mesh, String> {
    let text = String::from_utf8_lossy(d);
    let (mut pos, mut nor, mut tex): (Vec<V3>, Vec<V3>, Vec<[f32; 2]>) = (Vec::new(), Vec::new(), Vec::new());
    let mut m = Mesh::default();
    let mut flat: Vec<[u32; 3]> = Vec::new();
    let num = |s: Option<&str>| s.and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.0);
    for line in text.lines() {
        let mut w = line.split_whitespace();
        match w.next() {
            Some("v") => pos.push([num(w.next()), num(w.next()), num(w.next())]),
            Some("vn") => nor.push([num(w.next()), num(w.next()), num(w.next())]),
            Some("vt") => tex.push([num(w.next()), 1.0 - num(w.next())]),
            Some("f") => {
                // Each corner: indices into the three lists.
                let at = |s: &str, len: usize| -> Option<usize> {
                    let i: i64 = s.parse().ok()?;
                    let k = if i < 0 { len as i64 + i } else { i - 1 };
                    (k >= 0 && (k as usize) < len).then_some(k as usize)
                };
                let mut corners: Vec<(usize, Option<usize>, Option<usize>)> = Vec::new();
                for c in w {
                    let mut parts = c.split('/');
                    let Some(p) = parts.next().and_then(|s| at(s, pos.len())) else { continue };
                    let t = parts.next().filter(|s| !s.is_empty()).and_then(|s| at(s, tex.len()));
                    let n = parts.next().filter(|s| !s.is_empty()).and_then(|s| at(s, nor.len()));
                    corners.push((p, t, n));
                }
                for k in 1..corners.len().saturating_sub(1) {
                    let tri = [corners[0], corners[k], corners[k + 1]];
                    if tri.iter().all(|c| c.2.is_some()) {
                        for (p, t, n) in tri {
                            m.indices.push(m.vertices.len() as u32);
                            m.vertices.push(Vertex { pos: pos[p], normal: math::normalize(nor[n.unwrap()]), uv: t.map_or([0.0, 0.0], |t| tex[t]) });
                        }
                    } else {
                        flat.push([tri[0].0 as u32, tri[1].0 as u32, tri[2].0 as u32]);
                    }
                }
            }
            _ => {}
        }
    }
    if !flat.is_empty() {
        let f = Mesh::flat(&pos, &flat);
        let base = m.vertices.len() as u32;
        m.vertices.extend_from_slice(&f.vertices);
        m.indices.extend(f.indices.iter().map(|i| i + base));
    }
    if pos.is_empty() {
        return Err(String::from("it isn't a model Theos can read (STL or OBJ)"));
    }
    Ok(m)
}
