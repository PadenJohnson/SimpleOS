//! Things to watch and play with, made of the mathematics core's solvers, each a little
//! world drawn on the 3D core's stage (`g3d::stage`; what they share is in `view.rs`): ink
//! stirred in water in a dish (`ink.rs`, on `math::fluid`), a garden pond (`pond.rs`, on
//! `math::wave`, its water drawn by following the light), water in a glass tank as drops
//! (`liquid.rs`, on `math::pbf`) and as its surface (`waves.rs`, on `math::shallow`; the
//! tank they share is `tank.rs`), a beach with its sea worked out the way games do it or by
//! the shallow-water equations over its sand (`beach.rs`), a flag, ropes and jellies
//! (`cloth.rs`, on `math::pbd`), animals' coats growing on a ball (`patterns.rs`, on
//! `math::rd`), the Mandelbrot set as a landscape (`mandel.rs`, on `math::fractal`), planets
//! (`planets.rs`, on `math::orbit`), a sandbox (`sand.rs`) and blocks and balls
//! (`blocks.rs`, on `math::rigid3`). Each is
//! stepped a thirtieth of a second at a time and drawn into a picture of any size. Free of
//! the kernel (the Experiments app and the screensavers show them; `tools/mathtest` draws
//! them on the host).

pub mod beach;
pub mod blocks;
pub mod cloth;
pub mod ink;
pub mod liquid;
pub mod mandel;
pub mod paint;
pub mod patterns;
pub mod planets;
pub mod pond;
pub mod sand;
pub mod tank;
pub mod view;
pub mod waves;

use alloc::string::String;
use alloc::vec::Vec;

/// One of the experiments, as the Experiments app drives it: stepped, drawn, poked, and
/// with buttons of its own along the top.
pub trait Scene {
    /// Time moves on `dt` seconds.
    fn step(&mut self, dt: f32);
    /// The picture, `w` by `h` (its pixels' top byte set to `mark`).
    fn render(&mut self, out: &mut [u32], w: usize, h: usize, mark: u32);
    /// The pointer pressed at (x, y) in the picture; moved from `a` to `b` while held
    /// (`dt` seconds); let go.
    fn press(&mut self, x: f32, y: f32);
    fn drag(&mut self, a: (f32, f32), b: (f32, f32), dt: f32);
    fn release(&mut self) {}
    /// The buttons: each one's name and whether it shows as on.
    fn buttons(&self) -> Vec<(&'static str, bool)>;
    fn button(&mut self, i: usize);
    /// What to do, in a few words; and what's being worked out, for the figures shown.
    fn hint(&self) -> &'static str;
    fn figures(&self) -> String;
}

/// A small picture enlarged smoothly: `src` (`sw` by `sh`, 0x00RRGGBB) to `out` (`w` by `h`),
/// each pixel between its four nearest, a row at a time on every core. `mark` is set in
/// every pixel's top byte.
pub fn enlarge(src: &[u32], sw: usize, sh: usize, out: &mut [u32], w: usize, h: usize, mark: u32) {
    if sw == 0 || sh == 0 || w == 0 || h == 0 {
        return;
    }
    // Where each column falls among the small picture's (place, and share of the next in
    // 256ths).
    let cols: alloc::vec::Vec<(u32, u32)> = (0..w)
        .map(|x| {
            let fx = (((2 * x + 1) * sw * 128) / w).saturating_sub(128);
            (((fx >> 8).min(sw - 1)) as u32, (fx & 255) as u32)
        })
        .collect();
    let dst = crate::math::par::Shared(out.as_mut_ptr());
    const BAND: usize = 16;
    crate::math::par::run(h.div_ceil(BAND), &|part| {
        let dst = &dst;
        // (Two rows of the small picture mixed, red and blue together, green apart.)
        let mut rb = alloc::vec![0u32; sw];
        let mut g = alloc::vec![0u32; sw];
        for y in part * BAND..((part + 1) * BAND).min(h) {
            let fy = (((2 * y + 1) * sh * 128) / h).saturating_sub(128);
            let (y0, ty) = ((fy >> 8).min(sh - 1), (fy & 255) as u32);
            let y1 = (y0 + 1).min(sh - 1);
            let (a, b) = (&src[y0 * sw..(y0 + 1) * sw], &src[y1 * sw..(y1 + 1) * sw]);
            for x in 0..sw {
                rb[x] = (((a[x] & 0x00ff_00ff) * (256 - ty) + (b[x] & 0x00ff_00ff) * ty) >> 8) & 0x00ff_00ff;
                g[x] = (((a[x] & 0x0000_ff00) * (256 - ty) + (b[x] & 0x0000_ff00) * ty) >> 8) & 0x0000_ff00;
            }
            // SAFETY: each band writes only its own rows.
            let row = unsafe { core::slice::from_raw_parts_mut(dst.0.add(y * w), w) };
            for (o, &(x0, tx)) in row.iter_mut().zip(&cols) {
                let (x0, x1) = (x0 as usize, (x0 as usize + 1).min(sw - 1));
                let c_rb = ((rb[x0] * (256 - tx) + rb[x1] * tx) >> 8) & 0x00ff_00ff;
                let c_g = ((g[x0] * (256 - tx) + g[x1] * tx) >> 8) & 0x0000_ff00;
                *o = mark | c_rb | c_g;
            }
        }
    });
}
