//! Blur: a Gaussian of any size for the same cost per pixel. Three box blurs one after
//! another are as smooth as a Gaussian to the eye (the central limit theorem: within 6% at
//! its peak, nearer elsewhere), and a box blur costs the same whatever its width (a running sum: add what
//! comes in, take away what goes out). The boxes' widths are chosen so the three together
//! spread as far as the Gaussian asked for (Kovesi, 2010). A small blur (under 3 pixels),
//! which whole-pixel boxes can't make, is the Gaussian's own few weights. Rows go to all
//! the cores, then columns (in strips, so each core reads memory in order).
//!
//! On 16-bit planes (a byte's value times 256, so no rounding builds up over the passes),
//! on 32-bit pixels (each channel its own plane), and on floats.
//!
//! And what a blurred edge looks like (`edge`): the share of a Gaussian beyond a line,
//! which is all a soft shadow of a straight-sided shape needs.

use alloc::vec;
use alloc::vec::Vec;

use super::par::{run, Shared};

/// The radii of `passes` box blurs that together spread as a Gaussian of `sigma` does.
pub fn boxes(sigma: f32, passes: usize) -> Vec<usize> {
    let n = passes.max(1) as f32;
    let s2 = sigma.max(0.0) * sigma.max(0.0);
    // The ideal width, then the odd widths either side of it and how many of each.
    let ideal = libm::sqrtf(12.0 * s2 / n + 1.0);
    let mut lo = libm::floorf(ideal) as i32;
    if lo % 2 == 0 {
        lo -= 1;
    }
    let lo = lo.max(1);
    let hi = lo + 2;
    let lo_f = lo as f32;
    let m = libm::roundf((12.0 * s2 - n * lo_f * lo_f - 4.0 * n * lo_f - 3.0 * n) / (-4.0 * lo_f - 4.0)).clamp(0.0, n) as usize;
    (0..passes.max(1)).map(|i| (if i < m { lo } else { hi } as usize - 1) / 2).collect()
}

/// How far the boxes actually spread (their combined standard deviation).
pub fn spread(radii: &[usize]) -> f32 {
    let v: f32 = radii.iter().map(|&r| ((2 * r + 1) * (2 * r + 1) - 1) as f32 / 12.0).sum();
    libm::sqrtf(v)
}

/// One box pass over a line held with `r` copies of its end values either side (`pad`,
/// `n + 2r` long) into `dst` (`n` values `stride` apart).
#[inline]
fn box_line(pad: &[u32], dst: &mut [u16], n: usize, stride: usize, r: usize) {
    let width = (2 * r + 1) as u64;
    // (Divide by the width as a multiply and a shift, rounding.)
    let inv = (1u64 << 32) / width + 1;
    let mut sum: u32 = pad[..2 * r + 1].iter().sum();
    for i in 0..n {
        dst[i * stride] = ((sum as u64 * inv) >> 32) as u16;
        if i + 1 < n {
            sum = sum + pad[i + 2 * r + 1] - pad[i];
        }
    }
}

/// A small Gaussian's weights (radius 3σ), in 15-bit fixed point adding up to 32768.
fn kernel_q15(sigma: f32) -> Vec<u32> {
    let r = libm::ceilf(3.0 * sigma) as i32;
    let w: Vec<f32> = (-r..=r).map(|i| libm::expf(-(i * i) as f32 / (2.0 * sigma * sigma))).collect();
    let total: f32 = w.iter().sum();
    let mut q: Vec<u32> = w.iter().map(|v| (v / total * 32768.0 + 0.5) as u32).collect();
    // Exactly 32768 (the rounding's leftover on the middle), so an even picture stays even.
    let sum: u32 = q.iter().sum();
    let mid = q.len() / 2;
    q[mid] = (q[mid] as i64 + 32768 - sum as i64) as u32;
    q
}

/// How a line is blurred: box passes of these radii, or one small exact kernel.
enum Plan {
    Boxes(Vec<usize>),
    Kernel(Vec<u32>),
}

impl Plan {
    fn of(sigma: f32) -> Plan {
        // Below about 3 the boxes are too coarse (whole pixels wide) to spread as asked; the
        // exact kernel is short there anyway.
        if sigma < 3.0 { Plan::Kernel(kernel_q15(sigma)) } else { Plan::Boxes(boxes(sigma, 3)) }
    }

    fn reach(&self) -> usize {
        match self {
            Plan::Boxes(r) => r.iter().copied().max().unwrap_or(0),
            Plan::Kernel(k) => k.len() / 2,
        }
    }
}

/// One line (`n` values `stride` apart in `buf`) blurred in place, `pad` and `tmp` scratch.
fn blur_line(buf: &mut [u16], n: usize, stride: usize, plan: &Plan, pad: &mut Vec<u32>, tmp: &mut [u16]) {
    let r = plan.reach();
    let fill = |pad: &mut Vec<u32>, src: &[u16], stride: usize| {
        pad.clear();
        let (first, last) = (src[0] as u32, src[(n - 1) * stride] as u32);
        pad.extend(core::iter::repeat_n(first, r));
        pad.extend((0..n).map(|i| src[i * stride] as u32));
        pad.extend(core::iter::repeat_n(last, r));
    };
    match plan {
        Plan::Kernel(k) => {
            fill(pad, buf, stride);
            for i in 0..n {
                let acc: u32 = k.iter().zip(&pad[i..i + k.len()]).map(|(w, v)| w * v).sum();
                buf[i * stride] = ((acc + 16384) >> 15) as u16;
            }
        }
        Plan::Boxes(radii) => {
            for &rr in radii.iter().filter(|&&rr| rr > 0) {
                fill(pad, buf, stride);
                // (The pad holds the largest radius' copies; a smaller box starts further in.)
                let off = r - rr;
                box_line(&pad[off..], tmp, n, 1, rr);
                for i in 0..n {
                    buf[i * stride] = tmp[i];
                }
            }
        }
    }
}

/// A Gaussian blur of a 16-bit plane (`w` by `h`), in place: rows in bands to every core,
/// then columns in strips (each strip's lines read a row of the strip at a time).
pub fn gauss_u16(plane: &mut [u16], w: usize, h: usize, sigma: f32) {
    if sigma < 0.3 || w == 0 || h == 0 {
        return;
    }
    let plan = Plan::of(sigma);
    blur_plane(plane, w, h, &plan);
}

/// Box blurs of the given radii across the rows and down the columns of a plane, in place.
pub fn boxes_u16(plane: &mut [u16], w: usize, h: usize, radii: &[usize]) {
    if w == 0 || h == 0 || radii.iter().all(|&r| r == 0) {
        return;
    }
    blur_plane(plane, w, h, &Plan::Boxes(radii.to_vec()));
}

fn blur_plane(plane: &mut [u16], w: usize, h: usize, plan: &Plan) {
    let len = w * h;
    let p = Shared(plane.as_mut_ptr());
    // (A small plane, a frosted strip of the screen, is quicker on one core than shared out.)
    let small = len < 1 << 16;
    let bands = if small { 1 } else { (super::par::threads() * 4).min(h).max(1) };
    let per = h.div_ceil(bands);
    run(bands, &|b| {
        let p = &p;
        // SAFETY: each band has its own rows.
        let plane = unsafe { core::slice::from_raw_parts_mut(p.0, len) };
        let (mut pad, mut tmp) = (Vec::with_capacity(w + 2 * plan.reach()), vec![0u16; w]);
        for y in b * per..((b + 1) * per).min(h) {
            blur_line(&mut plane[y * w..(y + 1) * w], w, 1, plan, &mut pad, &mut tmp);
        }
    });
    // Columns: a strip of 32 at a time, copied out as lines (each read in order once), blurred,
    // and put back.
    const STRIP: usize = 32;
    let strips = w.div_ceil(STRIP);
    let groups = if small { 1 } else { strips };
    let per_group = strips.div_ceil(groups);
    run(groups, &|g| {
      // (The scratch lines, once for all of this core's strips: big buffers come from the
      // slower of the heap's two halves, so not one a strip.)
      let mut lines = vec![0u16; STRIP * h];
      let (mut pad, mut tmp) = (Vec::with_capacity(h + 2 * plan.reach()), vec![0u16; h]);
      for s in g * per_group..((g + 1) * per_group).min(strips) {
        let p = &p;
        // SAFETY: each strip has its own columns.
        let plane = unsafe { core::slice::from_raw_parts_mut(p.0, len) };
        let (x0, x1) = (s * STRIP, ((s + 1) * STRIP).min(w));
        let cols = x1 - x0;
        for y in 0..h {
            for c in 0..cols {
                lines[c * h + y] = plane[y * w + x0 + c];
            }
        }
        for c in 0..cols {
            blur_line(&mut lines[c * h..(c + 1) * h], h, 1, plan, &mut pad, &mut tmp);
        }
        for y in 0..h {
            for c in 0..cols {
                plane[y * w + x0 + c] = lines[c * h + y];
            }
        }
      }
    });
}

/// A Gaussian blur of a plane of bytes (worked on as 16 bits: no rounding builds up).
pub fn gauss_u8(src: &[u8], w: usize, h: usize, sigma: f32) -> Vec<u8> {
    let mut p: Vec<u16> = src.iter().map(|&v| (v as u16) << 8 | v as u16).collect();
    gauss_u16(&mut p, w, h, sigma);
    p.iter().map(|&v| ((v as u32 + 128) / 257).min(255) as u8).collect()
}

/// A Gaussian blur of 32-bit pixels (0xAARRGGBB), each channel its own plane; colour is
/// weighed by how opaque it is (premultiplied), so a transparent edge doesn't bleed dark.
pub fn gauss_argb(px: &mut [u32], w: usize, h: usize, sigma: f32) {
    if sigma < 0.3 || w == 0 || h == 0 {
        return;
    }
    let n = w * h;
    let opaque = px.iter().all(|&p| p >> 24 == 255);
    let mut planes = vec![0u16; n * if opaque { 3 } else { 4 }];
    for (i, &p) in px.iter().enumerate() {
        let a = p >> 24;
        let pre = |v: u32| if opaque { v * 257 } else { v * a * 257 / 255 };
        planes[i] = pre((p >> 16) & 255) as u16;
        planes[n + i] = pre((p >> 8) & 255) as u16;
        planes[2 * n + i] = pre(p & 255) as u16;
        if !opaque {
            planes[3 * n + i] = (a * 257) as u16;
        }
    }
    let plan = Plan::of(sigma);
    for plane in planes.chunks_mut(n) {
        blur_plane(plane, w, h, &plan);
    }
    for (i, p) in px.iter_mut().enumerate() {
        let (r, g, b) = (planes[i] as u32, planes[n + i] as u32, planes[2 * n + i] as u32);
        *p = if opaque {
            0xFF00_0000 | ((r + 128) / 257) << 16 | ((g + 128) / 257) << 8 | (b + 128) / 257
        } else {
            let a = planes[3 * n + i] as u32;
            if a == 0 {
                0
            } else {
                let un = |v: u32| (v * 255 / a).min(255);
                ((a + 128) / 257) << 24 | un(r) << 16 | un(g) << 8 | un(b)
            }
        };
    }
}

/// A Gaussian blur of a plane of floats, in place.
pub fn gauss_f32(plane: &mut [f32], w: usize, h: usize, sigma: f32) {
    if sigma < 0.3 || w == 0 || h == 0 {
        return;
    }
    let len = w * h;
    let mut tmp = vec![0.0f32; len];
    if sigma < 3.0 {
        // The Gaussian's own weights, across then down.
        let r = libm::ceilf(3.0 * sigma) as isize;
        let k: Vec<f32> = (-r..=r).map(|i| libm::expf(-(i * i) as f32 / (2.0 * sigma * sigma))).collect();
        let total: f32 = k.iter().sum();
        let k: Vec<f32> = k.iter().map(|v| v / total).collect();
        for y in 0..h {
            for x in 0..w {
                tmp[y * w + x] = k.iter().enumerate().map(|(j, &kj)| kj * plane[y * w + (x as isize + j as isize - r).clamp(0, w as isize - 1) as usize]).sum();
            }
        }
        for y in 0..h {
            for x in 0..w {
                plane[y * w + x] = k.iter().enumerate().map(|(j, &kj)| kj * tmp[(y as isize + j as isize - r).clamp(0, h as isize - 1) as usize * w + x]).sum();
            }
        }
        return;
    }
    let radii = boxes(sigma, 3);
    let line = |src: &[f32], dst: &mut [f32], n: usize, stride: usize, r: usize| {
        let at = |i: isize| src[i.clamp(0, n as isize - 1) as usize * stride];
        let k = 1.0 / (2 * r + 1) as f32;
        // (Summed in double precision: a long row's running sum would otherwise drift.)
        let mut sum: f64 = (-(r as isize)..=r as isize).map(|i| at(i) as f64).sum();
        for i in 0..n {
            dst[i * stride] = sum as f32 * k;
            sum += at(i as isize + r as isize + 1) as f64 - at(i as isize - r as isize) as f64;
        }
    };
    let (p, t) = (Shared(plane.as_mut_ptr()), Shared(tmp.as_mut_ptr()));
    for pass in 0..2 {
        // Rows (pass 0) or columns (pass 1), each line to whichever core is free.
        let (lines, n, stride, step) = if pass == 0 { (h, w, 1, w) } else { (w, h, w, 1) };
        let groups = (super::par::threads() * 4).min(lines).max(1);
        let per = lines.div_ceil(groups);
        run(groups, &|g| {
            let (p, t) = (&p, &t);
            // SAFETY: each line is one group's.
            let (plane, tmp) = unsafe { (core::slice::from_raw_parts_mut(p.0, len), core::slice::from_raw_parts_mut(t.0, len)) };
            for l in g * per..((g + 1) * per).min(lines) {
                let base = l * step;
                let mut into_tmp = true;
                for &r in radii.iter().filter(|&&r| r > 0) {
                    if into_tmp {
                        line(&plane[base..], &mut tmp[base..], n, stride, r);
                    } else {
                        line(&tmp[base..], &mut plane[base..], n, stride, r);
                    }
                    into_tmp = !into_tmp;
                }
                if !into_tmp {
                    for i in 0..n {
                        plane[base + i * stride] = tmp[base + i * stride];
                    }
                }
            }
        });
    }
}

/// How much of a blurred edge covers a point `d` outside it (negative: inside): the share of
/// a Gaussian of `sigma` beyond the line, ½ erfc(d / (σ√2)). 1 deep inside, ½ on the edge,
/// 0 far out.
pub fn edge(d: f32, sigma: f32) -> f32 {
    if sigma <= 0.0 {
        return if d <= 0.0 { 1.0 } else { 0.0 };
    }
    0.5 * libm::erfcf(d / (sigma * core::f32::consts::SQRT_2))
}
