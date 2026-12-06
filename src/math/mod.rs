//! Solon's mathematics core: the numerical pieces several parts of Solon share, written once,
//! checked once (`tools/mathtest`), and kept free of the kernel (only `core`, `alloc` and
//! `libm`), so the host tools that check the 3D core, the voice and the rest build them too.
//!
//! - `f4`: four numbers at once in the processor's vector registers (NEON, SSE2, or plain).
//! - `par`: spreading a loop over the processor's cores (the kernel gives `smp::run`).
//! - `trig`: sines and cosines of a fraction of a turn, for the many random angles of
//!   sampling: a polynomial on an eighth of a turn, six times quicker than `libm`'s and
//!   within 2e-7 of it.
//! - `seq`: numbers that spread out (Owen-scrambled Sobol, Burley 2020) and a plain random
//!   hash (PCG), the same on every core and every run.
//! - `sh`: spherical harmonics up to the second band: light from all round in nine numbers,
//!   and what a matt surface facing any way gathers from it (Ramamoorthi and Hanrahan).
//! - `poisson`: Poisson's equation between walls by multigrid: what's left is some thirty
//!   times smaller after each cycle, whatever the grid's size; and inside a region of any
//!   shape whose edge is held (`Fill`), what blends a patch into a photo or fills a hole.
//! - `fluid`: a fluid that can't be squeezed (Stam's Stable Fluids on a staggered grid, the
//!   pressure from `poisson`), carrying three inks.
//! - `fft`: the fast Fourier transform (of a line or a grid), and on it cosine series (waves
//!   between walls).
//! - `wave`: a pond's surface as standing waves, each swinging at water's own rate for its
//!   length and stepped exactly.
//!
//! Not here: what belongs to one part (the codecs' transforms, the 3D core's matrices with
//! Vulkan's conventions).

// (All of each piece is here and `tools/mathtest` checks all of it; the kernel uses part.)
#![allow(dead_code)]

pub mod f4;
pub mod fft;
pub mod fluid;
pub mod par;
pub mod poisson;
pub mod seq;
pub mod sh;
pub mod trig;
pub mod wave;
