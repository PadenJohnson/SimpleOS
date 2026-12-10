//! A picture, as Solon's drawing code takes one (`gfx::Canvas::draw_image`): only the
//! picture itself; decoding photos stays in Solon.

use alloc::vec;
use alloc::vec::Vec;

#[derive(Clone)]
pub struct Image {
    pub w: usize,
    pub h: usize,
    /// 0xAARRGGBB, row-major.
    pub px: Vec<u32>,
    /// True if every pixel has alpha 255 (lets drawing skip blending).
    pub opaque: bool,
}

/// Size that fits (w, h) inside (max_w, max_h) keeping the aspect ratio. Never enlarges.
pub fn fit(w: usize, h: usize, max_w: usize, max_h: usize) -> (usize, usize) {
    if w <= max_w && h <= max_h {
        return (w, h);
    }
    // Compare w/max_w vs h/max_h without floats.
    if w * max_h >= h * max_w {
        (max_w, (h * max_w / w).max(1))
    } else {
        ((w * max_h / h).max(1), max_h)
    }
}

impl Image {
    /// Shrink to fit inside (max_w, max_h); returns a copy if it already fits.
    pub fn shrink_to_fit(&self, max_w: usize, max_h: usize) -> Image {
        let (dw, dh) = fit(self.w, self.h, max_w.max(1), max_h.max(1));
        if (dw, dh) == (self.w, self.h) {
            return Image { w: self.w, h: self.h, px: self.px.clone(), opaque: self.opaque };
        }
        self.downscale(dw, dh)
    }

    /// Area-average downscale: every destination pixel is the (alpha-weighted)
    /// mean of the source pixels it covers. Smooth, no aliasing.
    fn downscale(&self, dw: usize, dh: usize) -> Image {
        let mut px = vec![0u32; dw * dh];
        // Column ranges are the same for every row; compute once.
        let cols: Vec<(usize, usize)> = (0..dw)
            .map(|dx| {
                let x0 = dx * self.w / dw;
                let x1 = ((dx + 1) * self.w / dw).max(x0 + 1);
                (x0, x1)
            })
            .collect();
        let mut sums = vec![[0u64; 4]; dw];
        for dy in 0..dh {
            let y0 = dy * self.h / dh;
            let y1 = ((dy + 1) * self.h / dh).max(y0 + 1);
            sums.iter_mut().for_each(|s| *s = [0; 4]);
            for sy in y0..y1 {
                let row = &self.px[sy * self.w..(sy + 1) * self.w];
                for (s, &(x0, x1)) in sums.iter_mut().zip(&cols) {
                    for &p in &row[x0..x1] {
                        let a = (p >> 24) as u64;
                        s[0] += ((p >> 16) & 0xFF) as u64 * a;
                        s[1] += ((p >> 8) & 0xFF) as u64 * a;
                        s[2] += (p & 0xFF) as u64 * a;
                        s[3] += a;
                    }
                }
            }
            for (dx, (s, &(x0, x1))) in sums.iter().zip(&cols).enumerate() {
                let n = ((x1 - x0) * (y1 - y0)) as u64;
                let out = if s[3] == 0 {
                    0
                } else {
                    let a = s[3] / n;
                    let (r, g, b) = (s[0] / s[3], s[1] / s[3], s[2] / s[3]);
                    (a << 24 | r << 16 | g << 8 | b) as u32
                };
                px[dy * dw + dx] = out;
            }
        }
        let opaque = self.opaque;
        Image { w: dw, h: dh, px, opaque }
    }
}
