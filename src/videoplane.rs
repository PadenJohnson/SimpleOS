//! A video's picture on the screen: 4:2:0 YUV converted and scaled to the screen's colours on
//! every core. Videos' (its picture handed to Theos: `user.rs`'s video service) and the
//! Video Editor's previews use it; where the display engine's overlay plane can, it does this
//! itself instead (`intel::overlay_frame`).

use alloc::vec;
use alloc::vec::Vec;

use crate::video::h264d::Frame;

/// A raw pointer that may be shared between cores (each writes its own rows).
#[derive(Clone, Copy)]
struct Rows(*mut u32);
unsafe impl Send for Rows {}
unsafe impl Sync for Rows {}

/// A YUV picture at w x h for the screen (0xFFRRGGBB): brightness scaled smoothly (bilinear),
/// colour from the nearest sample, in bands of rows on every core. Each output row: the two
/// source rows it falls between blended once (at the source's width), each column's
/// brightness and colour samples gathered (its place and weight worked out once a picture),
/// then the colour worked out over the whole row at once. Wrapping sums and walking slices
/// side by side: nothing to check inside the loops (Theos keeps overflow checks on, which a
/// plain sum in a pixel loop pays for every time), so the last step runs in the vector
/// registers. (On the Pi's processor: 7.5 ms a picture to 4.5 on one core, 480x360 to
/// 798x598, the same pixels.)
pub fn to_screen(f: &Frame, w: usize, h: usize) -> Vec<u32> {
    let mut out = vec![0u32; w * h];
    if f.width == 0 || f.height == 0 || w == 0 || h == 0 {
        return out;
    }
    let cs = f.stride / 2;
    // Fixed-point YCbCr -> RGB (x1024), as Frame::to_rgb.
    let (cr_r, cb_g, cr_g, cb_b): (i32, i32, i32, i32) = if f.bt709 { (1613, 192, 479, 1900) } else { (1436, 352, 731, 1815) };
    let (ys, yo): (i32, i32) = if f.full_range { (1024, 0) } else { (1192, 16) };
    let (cr_r, cb_g, cr_g, cb_b) = if f.full_range { (cr_r, cb_g, cr_g, cb_b) } else { (cr_r * 1167 / 1024, cb_g * 1167 / 1024, cr_g * 1167 / 1024, cb_b * 1167 / 1024) };
    // Where each output column and row samples the picture: index and weight of the next (0-255).
    let map = |o: usize, n_out: usize, n_in: usize| -> (usize, u32) {
        let pos = (((2 * o + 1) * n_in) << 16) / (2 * n_out);
        let pos = pos.saturating_sub(1 << 15);
        let i = (pos >> 16).min(n_in - 1);
        (i, if i + 1 < n_in { ((pos >> 8) & 0xFF) as u32 } else { 0 })
    };
    // Each column: its sample and the next, the weight, and its colour sample.
    let cols: Vec<(u32, u32, u32, u32)> = (0..w)
        .map(|o| {
            let (sx, wx) = map(o, w, f.width);
            (sx as u32, (sx + 1).min(f.width - 1) as u32, wx, ((f.crop_x + sx) / 2) as u32)
        })
        .collect();
    let yss: Vec<(usize, u32)> = (0..h).map(|o| map(o, h, f.height)).collect();
    let rows = Rows(out.as_mut_ptr());
    let bands = (crate::smp::threads() * 2).min(h.div_ceil(16)).max(1);
    let per = h.div_ceil(bands);
    let (cols, yss) = (&cols, &yss);
    let chroma_w = f.width.div_ceil(2) + f.crop_x / 2 + 1;
    crate::smp::run(bands, &|b| {
        let rows = rows;
        // The two source rows blended (16.8 fixed point), at the source's width; then each
        // output column's brightness and colour samples gathered.
        let mut blend = vec![0u32; f.width];
        let (mut lum, mut cbr, mut crr) = (vec![0i32; w], vec![0i32; w], vec![0i32; w]);
        for oy in b * per..((b + 1) * per).min(h) {
            let (sy, wy) = yss[oy];
            let y0 = (f.crop_y + sy) * f.stride + f.crop_x;
            let y1 = (f.crop_y + (sy + 1).min(f.height - 1)) * f.stride + f.crop_x;
            let (ra, rb) = (&f.y[y0..y0 + f.width], &f.y[y1..y1 + f.width]);
            for ((o, &a), &c) in blend.iter_mut().zip(ra).zip(rb) {
                *o = (a as u32).wrapping_mul(256 - wy).wrapping_add((c as u32).wrapping_mul(wy));
            }
            let c0 = (f.crop_y + sy) / 2 * cs;
            let (cu, cv) = (&f.u[c0..(c0 + chroma_w).min(f.u.len())], &f.v[c0..(c0 + chroma_w).min(f.v.len())]);
            for (((l, cb), cr), &(sx, sx1, wx, cx)) in lum.iter_mut().zip(cbr.iter_mut()).zip(crr.iter_mut()).zip(cols) {
                let (sx, sx1, cx) = (sx as usize, sx1 as usize, (cx as usize).min(cu.len().min(cv.len()) - 1));
                *l = (blend[sx].wrapping_mul(256 - wx).wrapping_add(blend[sx1].wrapping_mul(wx)).wrapping_add(1 << 15) >> 16) as i32;
                *cb = cu[cx] as i32 - 128;
                *cr = cv[cx] as i32 - 128;
            }
            // The colour worked out: plain arithmetic over the three rows, several pixels a
            // step in the vector registers.
            // SAFETY: each band writes its own rows.
            let row = unsafe { core::slice::from_raw_parts_mut(rows.0.add(oy * w), w) };
            for (((o, &l), &cb), &cr) in row.iter_mut().zip(&lum).zip(&cbr).zip(&crr) {
                let yv = (l.wrapping_sub(yo)).wrapping_mul(ys).wrapping_add(512);
                let r = (yv.wrapping_add(cr_r.wrapping_mul(cr)) >> 10).max(0).min(255) as u32;
                let g = (yv.wrapping_sub(cb_g.wrapping_mul(cb)).wrapping_sub(cr_g.wrapping_mul(cr)) >> 10).max(0).min(255) as u32;
                let bl = (yv.wrapping_add(cb_b.wrapping_mul(cb)) >> 10).max(0).min(255) as u32;
                *o = 0xFF00_0000 | r << 16 | g << 8 | bl;
            }
        }
    });
    out
}

