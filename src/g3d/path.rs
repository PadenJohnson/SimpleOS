//! A path tracer on `g3d`'s ray tracing: Vulkan's ray tracing pipeline
//! (VK_KHR_ray_tracing_pipeline) with its stages filled in the way a film renderer (or
//! Blender's Cycles) fills them.
//!
//! - **Ray generation**: for each pixel a ray from the eye through a random place in the
//!   pixel (which is what smooths edges) and, if the camera has a lens, from a random place
//!   on the lens through the plane that's in focus (which is what blurs the rest).
//! - **Closest hit**: the triangle's corners' normals and texture coordinates are blended
//!   by the hit's weights; the material answers. Light the thing gives off is added. Then
//!   one ray goes towards the sun (somewhere on its disc): if nothing is in the way, the sun
//!   lights the place (clear glass in the way lets it through, tinted). And one ray carries
//!   on: reflected by the shine, scattered by the matt layer or bent through glass, chosen
//!   by how much light each returns.
//! - **Miss**: the sky's colour in that direction.
//!
//! Each pixel's path is followed for up to `bounces` turns (after the third it's ended at
//! random more often the dimmer it has become, and the survivors count for more, which
//! keeps the average right). One such path a pixel is a "sample"; the film adds them up and
//! the picture is their average, grainy at first and clean after some hundreds. Light that
//! bounced from one thing onto another, soft shadows, reflections of reflections and the
//! view through glass all come out of the same few rules, with nothing faked.
//!
//! The paths of a sample are traced on every core, a band of rows each, and every pixel's
//! random numbers depend only on where it is and which sample it is: the picture is the
//! same to the last bit however many cores take part and however the rows are handed out.
//!
//! Beside the light, the film keeps what the first thing each pixel sees looks like
//! (its colour, which way it faces, how far it is): the noise filter in `post` uses those
//! to tell grain from edges.

use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::math::{self, Mat4, V3};
use super::mesh::Mesh;
use super::pbr::{self, Material, Rng, Sky};
use super::rt::{Ray, Tlas};
use super::{Sampler, Shared, Texture};

/// Where the picture is taken from.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub eye: V3,
    /// The screen's right and up and the direction towards the viewer (one long, at right
    /// angles).
    pub right: V3,
    pub up: V3,
    pub back: V3,
    /// The tangent of half the angle from the picture's bottom to its top; or, for a view
    /// without perspective, half the height of what's seen.
    pub tan_half: f32,
    pub ortho: Option<f32>,
    /// A lens: its radius (0: everything sharp) and how far away things are sharp.
    pub lens: f32,
    pub focus: f32,
}

impl Camera {
    /// The ray through (`px`, `py`) of a picture `w` by `h` (pixels, fractions allowed),
    /// from the place (`lu`, `lv`) on the lens (each -1 to 1).
    pub fn ray(&self, w: usize, h: usize, px: f32, py: f32, lu: f32, lv: f32) -> (V3, V3) {
        let (nx, ny) = (px / w as f32 * 2.0 - 1.0, py / h as f32 * 2.0 - 1.0);
        let aspect = w as f32 / h as f32;
        if let Some(half) = self.ortho {
            let o = math::add(self.eye, math::add(math::scale(self.right, nx * half * aspect), math::scale(self.up, -ny * half)));
            return (o, math::scale(self.back, -1.0));
        }
        let d = math::add(math::scale(self.back, -1.0), math::add(math::scale(self.right, nx * self.tan_half * aspect), math::scale(self.up, -ny * self.tan_half)));
        if self.lens <= 0.0 {
            return (self.eye, math::normalize(d));
        }
        // Where this pixel's ray meets the plane in focus; the ray starts on the lens and
        // goes through there.
        let sharp = math::add(self.eye, math::scale(d, self.focus));
        let o = math::add(self.eye, math::add(math::scale(self.right, lu * self.lens), math::scale(self.up, lv * self.lens)));
        (o, math::normalize(math::sub(sharp, o)))
    }
}

/// A thing in the scene: what its instance's own number in the top-level structure leads to.
pub struct Thing<'a> {
    pub mesh: &'a Mesh,
    pub material: Material,
    /// For normals: the inverse transpose of the instance's matrix (the same turning, one
    /// over its stretching).
    pub normals: Mat4,
    /// Multiplies the base colour.
    pub texture: Option<(&'a Texture, Sampler)>,
}

pub struct Scene<'a> {
    pub tlas: &'a Tlas,
    pub things: &'a [Thing<'a>],
    pub sky: Sky,
    /// How many times light may turn on its way (4 is plenty outdoors; glass wants more).
    pub bounces: u32,
}

/// What a pixel's first surface looks like, for the noise filter.
#[derive(Clone, Copy)]
struct Seen {
    albedo: V3,
    normal: V3,
    depth: f32,
}

/// Samples added up, and the guides.
pub struct Film {
    pub w: usize,
    pub h: usize,
    pub sum: Vec<V3>,
    pub albedo: Vec<V3>,
    pub normal: Vec<V3>,
    pub depth: Vec<f32>,
    /// Whole samples done, and how many rows have the next one already.
    pub samples: u32,
    pub row: usize,
    /// Rays traced since it was cleared.
    pub rays: AtomicU64,
    /// Plain random numbers instead of the scrambled Sobol sequence (to compare the two).
    pub white: bool,
}

impl Film {
    pub fn new(w: usize, h: usize) -> Film {
        Film { w, h, sum: vec![[0.0; 3]; w * h], albedo: vec![[1.0; 3]; w * h], normal: vec![[0.0; 3]; w * h], depth: vec![0.0; w * h], samples: 0, row: 0, rays: AtomicU64::new(0), white: false }
    }

    pub fn clear(&mut self) {
        self.sum.fill([0.0; 3]);
        self.samples = 0;
        self.row = 0;
        self.rays.store(0, Relaxed);
    }

    /// How many samples row `y` has.
    pub fn samples_at(&self, y: usize) -> u32 {
        self.samples + (y < self.row) as u32
    }

    /// One more sample for the next `rows` rows, on every core. True when that finished a
    /// sample for the whole picture.
    pub fn render(&mut self, scene: &Scene, cam: &Camera, rows: usize) -> bool {
        let (w, h) = (self.w, self.h);
        if w == 0 || h == 0 {
            return true;
        }
        let (y0, y1) = (self.row, (self.row + rows.max(1)).min(h));
        let sample = self.samples;
        const BAND: usize = 8;
        let bands = (y1 - y0).div_ceil(BAND);
        let sum = Shared(self.sum.as_mut_ptr());
        let guides = (Shared(self.albedo.as_mut_ptr()), Shared(self.normal.as_mut_ptr()), Shared(self.depth.as_mut_ptr()));
        let rays = &self.rays;
        let white = self.white;
        super::run(bands, &|b| {
            let (sum, guides) = (&sum, &guides);
            let mut count = 0u64;
            for y in (y0 + b * BAND)..(y0 + (b + 1) * BAND).min(y1) {
                for x in 0..w {
                    let mut rng = if white { Rng::white(x as u32, y as u32, sample) } else { Rng::new(x as u32, y as u32, sample) };
                    // (The first sample goes through the pixel's middle, so the guides are
                    // what's there.)
                    let jitter = rng.next2();
                    let (jx, jy) = if sample == 0 { (0.5, 0.5) } else { jitter };
                    let (lu, lv) = if cam.lens > 0.0 { let (a, b) = rng.next2(); disc(a, b) } else { (0.0, 0.0) };
                    let (o, d) = cam.ray(w, h, x as f32 + jx, y as f32 + jy, lu, lv);
                    let mut seen = None;
                    let c = radiance(scene, Ray { origin: o, dir: d, tmin: 0.0, tmax: f32::MAX }, &mut rng, &mut count, if sample == 0 { Some(&mut seen) } else { None });
                    let at = y * w + x;
                    unsafe {
                        let p = &mut *sum.0.add(at);
                        *p = math::add(*p, c);
                        if let Some(s) = seen {
                            *guides.0 .0.add(at) = s.albedo;
                            *guides.1 .0.add(at) = s.normal;
                            *guides.2 .0.add(at) = s.depth;
                        }
                    }
                }
            }
            rays.fetch_add(count, Relaxed);
        });
        self.row = y1;
        if y1 >= h {
            self.row = 0;
            self.samples += 1;
            return true;
        }
        false
    }
}

/// A place on a disc of radius 1, evenly.
fn disc(u1: f32, u2: f32) -> (f32, f32) {
    let r = libm::sqrtf(u1);
    (r * libm::cosf(2.0 * pbr::PI * u2), r * libm::sinf(2.0 * pbr::PI * u2))
}

/// A little off a surface, so a ray starting there doesn't hit it again.
fn off(p: V3, n: V3) -> V3 {
    let k = 2e-4 * (1.0 + p[0].abs().max(p[1].abs()).max(p[2].abs()));
    math::add(p, math::scale(n, k))
}

/// The light arriving along a ray, by following it through the scene.
fn radiance(scene: &Scene, mut ray: Ray, rng: &mut Rng, rays: &mut u64, mut seen: Option<&mut Option<Seen>>) -> V3 {
    // Indirect light brighter than this is cut (a rare path to something very bright
    // would otherwise leave a white speck that takes thousands of samples to average away).
    const SPECK: f32 = 12.0;
    let mut through = [1.0f32; 3];
    let mut sum = [0.0f32; 3];
    // The ray left the eye, a mirror or glass: it sees the sun's disc itself.
    let mut sharp = true;
    let mut dist = 0.0;
    let add = |sum: &mut V3, c: V3, bounce: u32| {
        let l = pbr::luminance(c);
        let k = if bounce > 0 && l > SPECK { SPECK / l } else { 1.0 };
        *sum = math::add(*sum, math::scale(c, k));
    };
    for bounce in 0..=scene.bounces {
        rng.group(bounce + 1);
        *rays += 1;
        let Some(hit) = scene.tlas.trace(&ray, 0, 0xFF) else {
            let sky = if sharp { scene.sky.radiance(ray.dir) } else { scene.sky.dome(ray.dir) };
            add(&mut sum, pbr::mul(through, sky), bounce);
            if let Some(s) = seen.take() {
                *s = Some(Seen { albedo: [1.0; 3], normal: [0.0; 3], depth: 1e30 });
            }
            break;
        };
        let Some(thing) = scene.things.get(hit.custom as usize) else { break };
        let f = &thing.mesh.indices[hit.primitive as usize * 3..];
        let (a, b, c) = (&thing.mesh.vertices[f[0] as usize], &thing.mesh.vertices[f[1] as usize], &thing.mesh.vertices[f[2] as usize]);
        let (wb, wc) = (hit.bary[0], hit.bary[1]);
        let wa = 1.0 - wb - wc;
        let blend = |x: V3, y: V3, z: V3| -> V3 { core::array::from_fn(|k| wa * x[k] + wb * y[k] + wc * z[k]) };
        // The triangle's own facing, turned towards where the ray came from, and the
        // blended one kept on the same side.
        let mut ng = math::normalize(thing.normals.direction(math::cross(math::sub(b.pos, a.pos), math::sub(c.pos, a.pos))));
        if !hit.front {
            ng = math::scale(ng, -1.0);
        }
        let mut n = math::normalize(thing.normals.direction(blend(a.normal, b.normal, c.normal)));
        if math::dot(n, n) < 0.5 {
            n = ng;
        }
        if math::dot(n, ng) < 0.0 {
            n = math::scale(n, -1.0);
        }
        let v = math::scale(math::normalize(ray.dir), -1.0);
        if math::dot(n, v) < 0.0 {
            n = ng;
        }
        let p = math::add(ray.origin, math::scale(ray.dir, hit.t));
        dist += hit.t * math::length(ray.dir);
        let mut m = thing.material;
        if let Some((t, s)) = thing.texture {
            let uv = [wa * a.uv[0] + wb * b.uv[0] + wc * c.uv[0], wa * a.uv[1] + wb * b.uv[1] + wc * c.uv[1]];
            let x = t.sample(s, uv[0], uv[1]);
            m.base = pbr::mul(m.base, [pbr::srgb_to_linear(x[0]), pbr::srgb_to_linear(x[1]), pbr::srgb_to_linear(x[2])]);
        }
        add(&mut sum, pbr::mul(through, m.emission), bounce);
        let clear = m.transmission * (1.0 - m.metallic);
        let mirror = m.roughness < 0.1;
        // The guides: the first thing seen that isn't a mirror or glass (what shows in
        // those is what the filter should keep apart).
        if seen.is_some() && (!(mirror && m.metallic > 0.5) && clear < 0.5 || bounce == scene.bounces) {
            let lit = pbr::luminance(m.emission) > 0.0;
            if let Some(s) = seen.take() {
                *s = Some(Seen { albedo: if lit { [1.0; 3] } else { core::array::from_fn(|k| m.base[k].max(0.02)) }, normal: n, depth: dist });
            }
        }
        if clear > 0.0 && rng.next() < clear {
            let (dir, went_through) = pbr::glass(&m, n, v, hit.front, rng);
            if went_through {
                // Tinted on the way in and on the way out: the base colour after both.
                through = pbr::mul(through, m.base.map(libm::sqrtf));
            }
            ray = Ray { origin: off(p, if went_through { math::scale(ng, -1.0) } else { ng }), dir, tmin: 0.0, tmax: f32::MAX };
            sharp = true;
            continue;
        }
        // The sun, if it's above this surface and nothing stands in the way.
        let (u1, u2) = rng.next2();
        let l = scene.sky.to_sun(u1, u2);
        if math::dot(n, l) > 0.0 && math::dot(ng, l) > 0.0 {
            let mut light = pbr::mul(pbr::mul(scene.sky.sun_light, pbr::brdf(&m, n, v, l, !mirror)), [math::dot(n, l); 3]);
            let mut from = off(p, ng);
            // (Through up to eight panes of glass.)
            for _ in 0..8 {
                *rays += 1;
                match scene.tlas.trace(&Ray { origin: from, dir: l, tmin: 0.0, tmax: f32::MAX }, 0, 0xFF) {
                    None => {
                        add(&mut sum, pbr::mul(through, light), bounce);
                        break;
                    }
                    Some(h) => {
                        let Some(t) = scene.things.get(h.custom as usize) else { break };
                        let pane = t.material.transmission * (1.0 - t.material.metallic);
                        if pane <= 0.0 {
                            break;
                        }
                        light = pbr::mul(light, t.material.base.map(|c| libm::sqrtf(c) * pane * 0.92));
                        from = math::add(from, math::scale(l, h.t + 2e-4 * (1.0 + h.t)));
                    }
                }
            }
        }
        if bounce == scene.bounces {
            break;
        }
        let Some(next) = pbr::bounce(&m, n, v, rng) else { break };
        if math::dot(next.dir, ng) <= 0.0 {
            break;
        }
        through = pbr::mul(through, next.weight);
        // A dim path is ended by chance, the brighter the likelier it goes on.
        if bounce >= 2 {
            let keep = through[0].max(through[1]).max(through[2]).clamp(0.05, 1.0);
            if rng.next() > keep {
                break;
            }
            through = math::scale(through, 1.0 / keep);
        }
        sharp = mirror && next.shine;
        ray = Ray { origin: off(p, ng), dir: next.dir, tmin: 0.0, tmax: f32::MAX };
    }
    sum
}

/// A path-traced picture that gets better while it's looked at, a little work at a time, so
/// whatever shows it stays usable: first one sample at a third of the size with its grain
/// filtered out (a clean small picture within a moment of anything changing), then the
/// full-size film a few rows at a go, shown again whenever it has clearly improved.
pub struct Progressive {
    pub film: Film,
    small: Film,
    light: Vec<V3>,
    /// What the picture was started for: when it changes, it starts again.
    key: u64,
    previewed: bool,
    rows: usize,
    /// The samples the picture last shown had (0: the quick first look).
    pub shown: u32,
    /// Time spent on this picture so far (µs): all of it, tracing rays, and taking the grain
    /// out.
    pub spent_us: u64,
    pub trace_us: u64,
    pub filter_us: u64,
    /// The grain being taken out of the picture of this many samples, a pass at a time.
    grain: Option<(super::post::Grain, u32)>,
}

impl Progressive {
    pub fn new() -> Progressive {
        Progressive { film: Film::new(1, 1), small: Film::new(1, 1), light: Vec::new(), key: 0, previewed: false, rows: 16, shown: 0, spent_us: 0, trace_us: 0, filter_us: 0, grain: None }
    }

    /// The size to trace at for a view `w` by `h` with `room` bytes of memory to spare: the
    /// view's own, or a half, a third or a quarter of it (a pixel takes about 64 bytes
    /// while it's refined).
    pub fn fit(w: usize, h: usize, room: usize) -> (usize, usize) {
        let k = (1..=4).find(|k| (w / k) * (h / k) * 64 <= room).unwrap_or(4);
        ((w / k).max(1), (h / k).max(1))
    }

    /// Rays traced for this picture.
    pub fn rays(&self) -> u64 {
        self.film.rays.load(Relaxed) + self.small.rays.load(Relaxed)
    }

    /// How fast rays are traced (the time spent tracing, not taking the grain out), in
    /// words: "4.2 million rays a second".
    pub fn speed(&self) -> alloc::string::String {
        let per_s = self.rays() as f64 * 1e6 / self.trace_us.max(1) as f64;
        if per_s >= 1e6 {
            alloc::format!("{:.1} million rays a second", per_s / 1e6)
        } else {
            alloc::format!("{:.0} thousand rays a second", per_s / 1e3)
        }
    }

    /// How far it has got, in words: "a first look", "12 samples".
    pub fn progress(&self) -> alloc::string::String {
        match self.film.samples {
            0 => alloc::string::String::from("a first look"),
            1 => alloc::string::String::from("1 sample"),
            n => alloc::format!("{} samples", n),
        }
    }

    /// There's more to do (up to `samples` a pixel, and the grain out of the last shown).
    pub fn unfinished(&self, samples: u32) -> bool {
        !self.previewed || self.film.samples < samples || self.grain.is_some()
    }

    /// Do a little more: about `slice_us` of tracing (`now` gives the time in µs) at `size`.
    /// `key` is anything that changes when the scene, the camera or the look does. True
    /// when `out` (`out_size` pixels, stretched to if it differs) got a better picture.
    #[allow(clippy::too_many_arguments)]
    pub fn step(&mut self, scene: &Scene, cam: &Camera, size: (usize, usize), key: u64, samples: u32, develop: &super::post::Develop, out: &mut [u32], out_size: (usize, usize), now: &dyn Fn() -> u64, slice_us: u64) -> bool {
        use super::post;
        let t0 = now();
        let (w, h) = size;
        if key != self.key || self.film.w != w || self.film.h != h {
            self.key = key;
            if self.film.w != w || self.film.h != h {
                self.film = Film::new(w, h);
                self.small = Film::new((w / 3).max(1), (h / 3).max(1));
                self.light = vec![[0.0; 3]; w * h];
            }
            self.film.clear();
            self.small.clear();
            self.previewed = false;
            self.shown = 0;
            self.spent_us = 0;
            self.trace_us = 0;
            self.filter_us = 0;
            self.grain = None;
        }
        let mut better = false;
        if !self.previewed {
            let t = now();
            self.small.render(scene, cam, self.small.h);
            let t1 = now();
            self.trace_us += t1 - t;
            let mut light = self.small.sum.clone();
            post::denoise(self.small.w, self.small.h, &mut light, &self.small.albedo, &self.small.normal, &self.small.depth, 1.0);
            self.filter_us += now() - t1;
            post::enlarge(&light, self.small.w, self.small.h, &mut self.light, w, h);
            self.previewed = true;
            better = true;
        } else if let Some((grain, _)) = &mut self.grain {
            // Taking the grain out of the picture to show, a pass at a time, as many as fit
            // the time there is (at least one).
            let done = loop {
                let t = now();
                let done = grain.pass();
                let t1 = now();
                self.filter_us += t1 - t;
                if done || t1 - t0 + (t1 - t) > slice_us {
                    break done;
                }
            };
            if done {
                let (grain, n) = self.grain.take().unwrap();
                grain.finish(&mut self.light);
                post::bloom(w, h, &mut self.light, 2.0, 0.08, 24);
                self.shown = n;
                better = true;
            }
        } else if self.film.samples < samples {
            let t = now();
            let whole = self.film.render(scene, cam, self.rows);
            // As many rows next time as fit the time there is.
            let took = (now() - t).max(1);
            self.trace_us += took;
            self.rows = ((self.rows as u64 * slice_us / took) as usize).clamp(8, h.max(8));
            let n = self.film.samples;
            // Shown when it has clearly got better: after 1, 2, 4, 8 and 16 samples with
            // less and less of the grain filter (taken out over the next few times), then
            // every sixteen as it is.
            if whole && (n.is_power_of_two() && n <= 16 || n % 16 == 0) {
                let k = 1.0 / n as f32;
                for (l, s) in self.light.iter_mut().zip(&self.film.sum) {
                    *l = [s[0] * k, s[1] * k, s[2] * k];
                }
                let t = now();
                self.grain = if n <= 16 { post::Grain::new(w, h, &self.light, &self.film.albedo, &self.film.normal, &self.film.depth, 1.0 / libm::sqrtf(n as f32)).map(|g| (g, n)) } else { None };
                self.filter_us += now() - t;
                if self.grain.is_none() {
                    post::bloom(w, h, &mut self.light, 2.0, 0.08, 24);
                    self.shown = n;
                    better = true;
                }
            }
        }
        if better {
            let (ow, oh) = out_size;
            if out.len() >= ow * oh {
                for y in 0..oh {
                    let sy = (y * h / oh.max(1)).min(h - 1);
                    for x in 0..ow {
                        out[y * ow + x] = develop.pixel(self.light[sy * w + (x * w / ow.max(1)).min(w - 1)]);
                    }
                }
            }
        }
        self.spent_us += now() - t0;
        better
    }
}
