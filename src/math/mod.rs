//! Theos's mathematics core: the numerical pieces several parts of Theos share, written once,
//! checked once (`tools/mathtest`), and kept free of the kernel (only `core`, `alloc` and
//! `libm`), so the host tools that check the 3D core, the voice and the rest build them too.
//!
//! - `f4`: four numbers at once in the processor's vector registers (NEON, SSE2, or plain).
//! - `par`: spreading a loop over the processor's cores (the kernel gives `smp::run`).
//! - `trig`: sines and cosines of a fraction of a turn, for the many random angles of
//!   sampling: a polynomial on an eighth of a turn, six times quicker than `libm`'s and
//!   within 2e-7 of it.
//! - `rand`: one random-number generator for Theos's own randomness (games, shuffles, RAND,
//!   screensavers): SplitMix64, safe on every core at once, unbiased below n, fair shuffles.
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
//! - `dct`: the cosine transform of 8 by 8 blocks (JPEG's), and on it taking the noise out of
//!   a picture while keeping its edges (cosines too faint to be detail dropped).
//! - `patch`: filling a hole from the rest of a picture with patches that fit, found by
//!   PatchMatch on smaller copies first.
//! - `grid`: a point's neighbours found quickly (points sorted into cells).
//! - `pbd`: things made of particles and constraints (cloth, rope, jelly), stepped by
//!   position-based dynamics in many small steps; `pbf`: a liquid of thousands of drops the
//!   same way, each drop's density held at water's.
//! - `rd`: reaction and diffusion (Gray and Scott), the spots and stripes of animals' coats.
//! - `fractal`: the Mandelbrot set, four points at once while it's wide, double precision
//!   deeper.
//! - `orbit`: bodies pulling on each other by gravity, stepped by leapfrog so orbits keep
//!   their energy.
//! - `audio`: sound's filters (the cookbook's), loudness as broadcasters measure it (BS.1770),
//!   a leveller and a limiter, and changing sample rate (windowed sinc).
//! - `spectral`: a sound's spectrum over time (short-time FFT), and steady noise taken out.
//! - `stretch`: slower or faster keeping the pitch (WSOLA), and higher or lower keeping the
//!   pace.
//! - `restore`: an old record's clicks found by prediction and filled in (Burg's method,
//!   least-squares autoregressive interpolation).
//! - `colour`: sRGB and linear light, OKLab (colour as people judge it), the colour of a
//!   light by its temperature and tint (white balance, a warmer screen at night), a
//!   picture's main colours, contrast for text.
//! - `blur`: a Gaussian blur of any size for the same cost per pixel (three box blurs), and
//!   a blurred edge's profile for soft shadows.
//! - `resize`: resizing with linear, cubic or Lanczos filters, sampling between pixels,
//!   perspective (homographies) and warping, and finding a page in a photo.
//! - `curve`: Bézier curves as straight pieces, strokes with mitred, round or bevelled joins
//!   and their ends, dashes, smooth lines through points.
//! - `motion`: easing curves and a critically damped spring, for things that move on screen.
//! - `px`: pixels mixed exactly and quickly: three channels in two multiplies, rows four
//!   pixels at a time in the vector registers.
//! - `sun`: sunrise, sunset, solar noon and twilight for a date and place (NOAA), and the
//!   moon's phase and the next new and full moon (Meeus).
//! - `diff`: what changed between two pictures, in tiles of 16 by 16 (a map of them, read
//!   back as rectangles), and 64-bit fingerprints of areas: worked out once a frame and
//!   shared by the screen, the second monitor and the Recording Studio.
//!
//! - `check`: every checksum and hash, once: CRC-32 and CRC-32C eight bytes at a time,
//!   CRC-16, FNV-1a, XXH64 (a file's bytes, quickly) and SHA-256.
//! - `similar`: photos that look alike: a perceptual hash and groups of copies.
//! - `linalg`: small dense matrices: LU (solving, inverses, determinants), Cholesky, least
//!   squares by QR, and fits with their statistics (the spreadsheet's LINEST).
//! - `solve`: where a function crosses zero (Brent's method, and stepping out from a guess
//!   until the answer is passed): RATE, IRR, the inverse distributions, Goal Seek.
//! - `stats`: the bell curve and its inverse, Student's t, chi-squared, binomial, Poisson,
//!   and the incomplete beta and gamma functions under them.
//! - `aes`: AES once for the whole system, by tables or by the processor's own AES
//!   instructions (checked against FIPS-197 before they're used).
//! - `hough`: how far a photo leans, from its strongest lines near level or upright.
//! - `hyphen`: where a word may be hyphenated (Liang's algorithm, TeX's patterns).
//! - `linebreak`: a paragraph's lines chosen all at once (Knuth and Plass).
//! - `rigid`: solid things in a plane (circles and convex polygons) that fall, slide, stack,
//!   bounce and are joined (pins, rods, ropes), by position-based dynamics in small steps.
//! - `contact`: the rules of touching (not into each other, Coulomb's cone, as near free
//!   motion as those allow) and soft constraints, for whatever simulates solid things.
//! - `laws`: momentum, turning's momentum and energy added up, a watch on them over a run,
//!   and a brake for energy the laws don't allow.
//! - `rigid3`: the same in space: balls and convex solids (boxes, the hull of any points)
//!   that fall, tumble, stack and come to rest; contacts by the separating axis test.
//! - `fuzzy`: what was meant despite a typing slip (edit distance with swaps, against a
//!   word or its start), for every search box.
//! - `smooth`: what's measured as it comes, smoothed: the 1€ filter for fingers, a margin a
//!   resting finger can wobble in, averages over time and a rate with the time left.
//! - `scale`: round numbers for a chart's axis (steps of 1, 2 or 5 times a power of ten),
//!   from zero as spreadsheets do it, the decimals their labels need, how many labels fit.
//!
//! - `shallow`: water as its surface: columns of depth and flow (the shallow-water equations,
//!   Kurganov and Petrova's scheme), waves, sloshing, a dam let go and bores under real
//!   gravity for a few hundred numbers a step, and loose drops for the splashes.
//! - `basin`: the same in both directions, over a flat floor (a pool: ripples, sloshing,
//!   waves off a paddle, water poured in), on a staggered grid that never makes or loses water.
//! - `geom`: Theos's coordinate systems in one place (the screen, layouts, pages, glyphs, the
//!   3D world, clip space, textures: which way each axis points and what its unit is), the
//!   vectors of either precision, 2D transforms, boxes, 4 x 4 matrices, layout and paper units.
//! - `sdf`: shapes as distances (rounded boxes, circles, rings, lines with round ends): exact
//!   edges at any position, size or scale, outlines and soft Gaussian shadows from the same
//!   distance, four pixels at a time.
//!
//! Not here: what belongs to one part (the codecs' transforms).

// (All of each piece is here and `tools/mathtest` checks all of it; the kernel uses part.)
#![allow(dead_code)]

pub mod aes;
pub mod audio;
pub mod basin;
pub mod blur;
pub mod check;
pub mod colour;
pub mod contact;
pub mod curve;
pub mod dct;
pub mod diff;
pub mod f4;
pub mod fft;
pub mod fluid;
pub mod fractal;
pub mod fuzzy;
pub mod geom;
pub mod grid;
pub mod hough;
pub mod hyphen;
pub mod laws;
pub mod linalg;
pub mod linebreak;
pub mod motion;
pub mod orbit;
pub mod par;
pub mod patch;
pub mod pbd;
pub mod pbf;
pub mod poisson;
pub mod px;
pub mod rand;
pub mod rd;
pub mod resize;
pub mod restore;
pub mod rigid;
pub mod rigid3;
pub mod scale;
pub mod sdf;
pub mod seq;
pub mod sh;
pub mod shallow;
pub mod similar;
pub mod smooth;
pub mod solve;
pub mod spectral;
pub mod stats;
pub mod stretch;
pub mod sun;
pub mod trig;
pub mod wave;
