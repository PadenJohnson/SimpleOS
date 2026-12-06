//! Drawing into a plain picture (0x00RRGGBB words, `w` by `h`): discs, thick lines and
//! triangles, smooth at their edges where it matters. What the scenes draw with, free of
//! the kernel.

pub struct Pic<'a> {
    pub px: &'a mut [u32],
    pub w: usize,
    pub h: usize,
}

/// `a` towards `b` by `t` (0..=256).
#[inline]
pub fn mix(a: u32, b: u32, t: u32) -> u32 {
    let t = t.min(256);
    let u = 256 - t;
    let rb = ((a & 0xFF00FF) * u + (b & 0xFF00FF) * t) >> 8 & 0xFF00FF;
    let g = ((a & 0xFF00) * u + (b & 0xFF00) * t) >> 8 & 0xFF00;
    rb | g
}

/// A colour from its parts.
pub const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r << 16 | g << 8 | b
}

impl Pic<'_> {
    #[inline]
    pub fn blend(&mut self, x: i32, y: i32, c: u32, alpha: u32) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            let p = &mut self.px[y as usize * self.w + x as usize];
            *p = mix(*p, c, alpha);
        }
    }

    pub fn fill(&mut self, c: u32) {
        self.px[..self.w * self.h].fill(c);
    }

    /// A disc at (x, y), radius `r`, `alpha` (256: solid), with a smooth edge.
    pub fn disc(&mut self, x: f32, y: f32, r: f32, c: u32, alpha: u32) {
        let (x0, x1) = ((x - r - 1.0) as i32, (x + r + 1.0) as i32 + 1);
        let (y0, y1) = ((y - r - 1.0) as i32, (y + r + 1.0) as i32 + 1);
        for py in y0.max(0)..y1.min(self.h as i32) {
            for px in x0.max(0)..x1.min(self.w as i32) {
                let (dx, dy) = (px as f32 + 0.5 - x, py as f32 + 0.5 - y);
                let d = libm::sqrtf(dx * dx + dy * dy);
                let cover = (r + 0.5 - d).clamp(0.0, 1.0);
                if cover > 0.0 {
                    self.blend(px, py, c, (alpha as f32 * cover) as u32);
                }
            }
        }
    }

    /// A glow: a disc fading from `alpha` in the middle to nothing at `r`.
    pub fn glow(&mut self, x: f32, y: f32, r: f32, c: u32, alpha: u32) {
        let (x0, x1) = ((x - r) as i32, (x + r) as i32 + 1);
        let (y0, y1) = ((y - r) as i32, (y + r) as i32 + 1);
        for py in y0.max(0)..y1.min(self.h as i32) {
            for px in x0.max(0)..x1.min(self.w as i32) {
                let (dx, dy) = (px as f32 + 0.5 - x, py as f32 + 0.5 - y);
                let t = 1.0 - (dx * dx + dy * dy) / (r * r);
                if t > 0.0 {
                    self.blend(px, py, c, (alpha as f32 * t * t) as u32);
                }
            }
        }
    }

    /// A line `width` wide from (x0, y0) to (x1, y1), round at its ends.
    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, c: u32, alpha: u32) {
        let r = width * 0.5;
        let (ex, ey) = (x1 - x0, y1 - y0);
        let len2 = (ex * ex + ey * ey).max(1e-6);
        let (bx0, bx1) = ((x0.min(x1) - r - 1.0) as i32, (x0.max(x1) + r + 1.0) as i32 + 1);
        let (by0, by1) = ((y0.min(y1) - r - 1.0) as i32, (y0.max(y1) + r + 1.0) as i32 + 1);
        for py in by0.max(0)..by1.min(self.h as i32) {
            for px in bx0.max(0)..bx1.min(self.w as i32) {
                let (qx, qy) = (px as f32 + 0.5 - x0, py as f32 + 0.5 - y0);
                let t = ((qx * ex + qy * ey) / len2).clamp(0.0, 1.0);
                let (dx, dy) = (qx - t * ex, qy - t * ey);
                let cover = (r + 0.5 - libm::sqrtf(dx * dx + dy * dy)).clamp(0.0, 1.0);
                if cover > 0.0 {
                    self.blend(px, py, c, (alpha as f32 * cover) as u32);
                }
            }
        }
    }

    /// A filled triangle (its edges not smoothed: neighbouring triangles meet exactly).
    pub fn tri(&mut self, p: [(f32, f32); 3], c: u32, alpha: u32) {
        let minx = p.iter().map(|q| q.0).fold(f32::MAX, f32::min).max(0.0) as i32;
        let maxx = (p.iter().map(|q| q.0).fold(f32::MIN, f32::max) + 1.0).min(self.w as f32) as i32;
        let miny = p.iter().map(|q| q.1).fold(f32::MAX, f32::min).max(0.0) as i32;
        let maxy = (p.iter().map(|q| q.1).fold(f32::MIN, f32::max) + 1.0).min(self.h as f32) as i32;
        let edge = |a: (f32, f32), b: (f32, f32), x: f32, y: f32| (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0);
        let area = edge(p[0], p[1], p[2].0, p[2].1);
        if area.abs() < 1e-6 {
            return;
        }
        for y in miny..maxy {
            for x in minx..maxx {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let (e0, e1, e2) = (edge(p[1], p[2], fx, fy), edge(p[2], p[0], fx, fy), edge(p[0], p[1], fx, fy));
                if (e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0 && area > 0.0) || (e0 <= 0.0 && e1 <= 0.0 && e2 <= 0.0 && area < 0.0) {
                    if alpha >= 256 {
                        self.px[y as usize * self.w + x as usize] = c;
                    } else {
                        self.blend(x, y, c, alpha);
                    }
                }
            }
        }
    }
}
