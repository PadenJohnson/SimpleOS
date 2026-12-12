//! mathtest: Theos's mathematics core (src/math) checked on the host PC: the quick sines
//! and cosines against double precision (and timed against libm's), the scrambled Sobol
//! numbers' evenness, spherical harmonics against adding light up direction by direction,
//! the four-at-once numbers against one at a time, and spreading work over threads.
//!
//! Usage: cargo run --release --target <this computer>

extern crate alloc;

#[path = "../../../src/math/mod.rs"]
mod math;
#[path = "../../../src/sim/mod.rs"]
mod sim;
#[path = "../../../src/g3d/mod.rs"]
#[allow(dead_code)]
mod g3d;
#[path = "../../../src/retouch.rs"]
mod retouch;
#[path = "../../../src/holidays.rs"]
mod holidays;

use math::fft::{synth2, Cosines, Fft, Fft2};
use math::fluid::Fluid;
use math::poisson::{Fill, Multigrid};
use math::wave::Pond;
use math::{f4, par, seq, sh, trig};
use std::time::Instant;

static mut BAD: u32 = 0;
static mut CHECKS: u32 = 0;

fn check(name: &str, ok: bool, detail: impl std::fmt::Debug) {
    unsafe { CHECKS += 1 };
    if ok {
        println!("ok    {}", name);
    } else {
        unsafe { BAD += 1 };
        println!("FAIL  {}: {:?}", name, detail);
    }
}

/// Four threads that stay (three waiting, and the caller): work is handed to them as the
/// kernel hands it to its cores, without starting threads each time.
mod pool {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::sync::{Condvar, Mutex, Once};

    struct Job {
        f: *const (dyn Fn(usize) + Sync),
        n: usize,
    }
    unsafe impl Send for Job {}
    static JOB: Mutex<(u64, Option<Job>)> = Mutex::new((0, None));
    static WAKE: Condvar = Condvar::new();
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    static DONE: AtomicUsize = AtomicUsize::new(0);
    static ACTIVE: AtomicUsize = AtomicUsize::new(0);
    static START: Once = Once::new();

    fn work(f: &(dyn Fn(usize) + Sync), n: usize) {
        loop {
            let i = NEXT.fetch_add(1, SeqCst);
            if i >= n {
                break;
            }
            f(i);
            DONE.fetch_add(1, SeqCst);
        }
    }

    pub fn run(n: usize, f: &(dyn Fn(usize) + Sync)) {
        START.call_once(|| {
            for _ in 0..3 {
                std::thread::spawn(|| {
                    let mut seen = 0;
                    loop {
                        let (f, n) = {
                            let mut g = JOB.lock().unwrap();
                            while g.0 == seen || g.1.is_none() {
                                seen = g.0.max(seen);
                                if g.1.is_none() {
                                    seen = g.0;
                                }
                                g = WAKE.wait(g).unwrap();
                            }
                            seen = g.0;
                            ACTIVE.fetch_add(1, SeqCst);
                            let j = g.1.as_ref().unwrap();
                            (j.f, j.n)
                        };
                        work(unsafe { &*f }, n);
                        ACTIVE.fetch_sub(1, SeqCst);
                    }
                });
            }
        });
        let f: &'static (dyn Fn(usize) + Sync) = unsafe { std::mem::transmute(f) };
        NEXT.store(0, SeqCst);
        DONE.store(0, SeqCst);
        {
            let mut g = JOB.lock().unwrap();
            g.0 += 1;
            g.1 = Some(Job { f, n });
        }
        WAKE.notify_all();
        work(f, n);
        while DONE.load(SeqCst) < n {
            std::hint::spin_loop();
        }
        JOB.lock().unwrap().1 = None;
        while ACTIVE.load(SeqCst) != 0 {
            std::hint::spin_loop();
        }
    }
}

fn threads(n: usize, f: &(dyn Fn(usize) + Sync)) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if i >= n {
                    break;
                }
                f(i);
            });
        }
    });
}

fn trig_checks() {
    // Against double precision, over four turns either side, at a million places.
    let mut worst = 0.0f64;
    let n = 1_000_000;
    for k in 0..=n {
        let t = -4.0 + 8.0 * k as f64 / n as f64;
        let (s, c) = trig::sincos_turns(t as f32);
        // (The turn as the function sees it: t rounded to a 32-bit float.)
        let a = (t as f32) as f64 * std::f64::consts::TAU;
        worst = worst.max((s as f64 - a.sin()).abs()).max((c as f64 - a.cos()).abs());
    }
    check("trig: sines and cosines of fractions of a turn within 2e-7 of the true values", worst < 2e-7, worst);
    let mut worst_r = 0.0f64;
    for k in 0..=100_000 {
        let x = -10.0 + 20.0 * k as f64 / 100_000.0;
        let (s, c) = trig::sincos(x as f32);
        let a = (x as f32) as f64;
        worst_r = worst_r.max((s as f64 - a.sin()).abs()).max((c as f64 - a.cos()).abs());
    }
    check("trig: of angles in radians (within a few turns), within 1e-6", worst_r < 1e-6, worst_r);
    check("trig: whole quarter turns exactly", trig::sincos_turns(0.25) == (1.0, 0.0) && trig::sincos_turns(0.5).1 == -1.0 && trig::sincos_turns(0.0) == (0.0, 1.0), trig::sincos_turns(0.25));
    // Timed: a fraction of a turn each, as sampling makes them.
    let us: Vec<f32> = (0..1 << 20).map(|i| seq::unit(seq::hash(i))).collect();
    let mut acc = 0.0f32;
    let t0 = Instant::now();
    for _ in 0..8 {
        for &u in &us {
            let (s, c) = trig::sincos_turns(u);
            acc += s + c;
        }
    }
    let quick = t0.elapsed().as_secs_f64() / (8.0 * us.len() as f64) * 1e9;
    let t0 = Instant::now();
    for _ in 0..8 {
        for &u in &us {
            let a = u * std::f32::consts::TAU;
            acc += libm::sinf(a) + libm::cosf(a);
        }
    }
    let slow = t0.elapsed().as_secs_f64() / (8.0 * us.len() as f64) * 1e9;
    println!("      sine and cosine of a turn: {:.1} ns quick, {:.1} ns libm ({:.1} times quicker) [{}]", quick, slow, slow / quick, acc as i32 & 1);
    check("trig: quicker than libm's sine and cosine", quick < slow, (quick, slow));
}

fn seq_checks() {
    // Taken in order, a seed's first 16 pairs put one in each of 16 cells, for every shape
    // of cell (16 x 1, 8 x 2, 4 x 4, 2 x 8, 1 x 16); the first 256, one in each of 256.
    let mut even = true;
    for seed in [1u32, 77, 123_456] {
        for (n, bits) in [(16u32, 4u32), (256, 8)] {
            for xb in 0..=bits {
                let yb = bits - xb;
                let mut seen = vec![false; n as usize];
                for i in 0..n {
                    let (u, v) = seq::sobol2(i, seed);
                    let cell = ((u * (1u32 << xb) as f32) as u32) << yb | (v * (1u32 << yb) as f32) as u32;
                    if std::mem::replace(&mut seen[cell as usize], true) {
                        even = false;
                    }
                }
            }
        }
    }
    check("seq: a seed's first 16 and 256 pairs fill every shape of cell once", even, ());
    // The next 16 likewise (any power-of-two block of samples, not just the first).
    let mut seen = [false; 16];
    let mut ok = true;
    for i in 16..32 {
        let (u, v) = seq::sobol2(i, 9);
        let c = ((u * 4.0) as usize) * 4 + (v * 4.0) as usize;
        ok &= !std::mem::replace(&mut seen[c], true);
    }
    check("seq: samples 16 to 31 fill the 4 x 4 cells once too", ok, ());
    // The second dimension a byte at a time, as a bit at a time.
    check("seq: Sobol's second dimension from tables, as worked out bit by bit", (0..200_000u32).map(|i| seq::hash(i)).chain([0, 1, u32::MAX]).all(|i| seq::sobol1_reversed(i) == seq::sobol1_reversed_slow(i)), ());
    // Different seeds don't move in step.
    let (a, b) = (seq::sobol2(5, 1), seq::sobol2(5, 2));
    check("seq: two seeds give different numbers", a != b, (a, b));
    let mut p = seq::Pcg(12345);
    let mean = (0..100_000).map(|_| p.next() as f64).sum::<f64>() / 100_000.0;
    check("seq: plain random numbers average a half", (mean - 0.5).abs() < 0.005, mean);
    check("seq: never 1", (0..100_000u32).all(|i| seq::unit(seq::hash(i)) < 1.0) && seq::unit(u32::MAX) < 1.0, ());
}

/// A sky by height: H + (Z - H) √t above the horizon, H + (G - H) min(6|t|, 1) below (as the
/// 3D core's `Sky::dome`).
fn dome(t: f32) -> [f32; 3] {
    let (h, z, g) = ([0.38, 0.43, 0.52], [0.09, 0.17, 0.40], [0.13, 0.12, 0.11]);
    if t >= 0.0 {
        let k = t.sqrt();
        std::array::from_fn(|i| h[i] + (z[i] - h[i]) * k)
    } else {
        let k = (-t * 6.0).min(1.0);
        std::array::from_fn(|i| h[i] + (g[i] - h[i]) * k)
    }
}

fn sh_checks() {
    // Light the same from everywhere: nine numbers give it back, and a matt surface facing
    // any way gathers π times it.
    let flat = sh::Sh9::project(4096, |_| [0.7, 0.7, 0.7]);
    let e = flat.irradiance();
    let worst = [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.6, 0.0, 0.8]].iter().map(|&n| (flat.eval(n)[0] - 0.7).abs().max((e.eval(n)[0] / std::f32::consts::PI - 0.7).abs())).fold(0.0f32, f32::max);
    check("sh: even light comes back as itself, and a surface gathers π times it", worst < 1e-3, worst);
    // The sky by height (up = z): what a matt surface facing each way gathers, added up
    // direction by direction, against nine numbers projected from the sky, and against the
    // three worked out exactly (`zonal_ambient`).
    let legendre = |l: usize| -> [f32; 3] {
        let n = 200_000;
        let mut s = [0.0f64; 3];
        for k in 0..n {
            let t = -1.0 + (2.0 * k as f64 + 1.0) / n as f64;
            let p = match l {
                0 => 1.0,
                1 => t,
                _ => 0.5 * (3.0 * t * t - 1.0),
            };
            let d = dome(t as f32);
            for j in 0..3 {
                s[j] += d[j] as f64 * p * 2.0 / n as f64;
            }
        }
        s.map(|v| v as f32)
    };
    let i = [legendre(0), legendre(1), legendre(2)];
    let projected = sh::Sh9::project(20_000, |d| dome(d[2])).irradiance();
    let mut worst_exact = 0.0f32;
    let mut worst_nine = 0.0f32;
    let mut worst_blend = 0.0f32;
    for c in [-1.0f32, -0.6, -0.2, 0.0, 0.3, 0.7, 1.0] {
        let n = [(1.0 - c * c).max(0.0).sqrt(), 0.0, c];
        // Gathered by a surface facing n, over π: the cosine-weighted average of the sky.
        let m = 400;
        let mut sum = [0.0f64; 3];
        let (t1, t2) = ([n[2], 0.0, -n[0]], [0.0, 1.0, 0.0]);
        for a in 0..m {
            for b in 0..m {
                // (Directions in proportion to the cosine: the square folded onto the disc.)
                let (u1, u2) = ((a as f64 + 0.5) / m as f64, (b as f64 + 0.5) / m as f64);
                let r = u1.sqrt();
                let (x, y, zz) = (r * (std::f64::consts::TAU * u2).cos(), r * (std::f64::consts::TAU * u2).sin(), (1.0 - u1).sqrt());
                let dz = t1[2] as f64 * x + t2[2] as f64 * y + n[2] as f64 * zz;
                let d = dome(dz as f32);
                for j in 0..3 {
                    sum[j] += d[j] as f64;
                }
            }
        }
        let want: [f32; 3] = sum.map(|v| (v / (m * m) as f64) as f32);
        let exact = sh::zonal_ambient(i, c);
        let nine = projected.eval(n).map(|v| v / std::f32::consts::PI);
        // (The blend the rasterizer used before.)
        let t = c * 0.5 + 0.5;
        let (h, z, g) = ([0.38f32, 0.43, 0.52], [0.09f32, 0.17, 0.40], [0.13f32, 0.12, 0.11]);
        let blend: [f32; 3] = std::array::from_fn(|k| {
            let sky = h[k] * 0.45 + z[k] * 0.55;
            let low = h[k] * 0.3 + g[k] * 0.7;
            low + (sky - low) * t
        });
        println!("      facing {:+.1} up: added up {:.4}, exact bands {:.4}, nine numbers {:.4}, old blend {:.4}", c, want[1], exact[1], nine[1], blend[1]);
        for k in 0..3 {
            worst_exact = worst_exact.max((exact[k] - want[k]).abs() / want[k]);
            worst_nine = worst_nine.max((nine[k] - want[k]).abs() / want[k]);
            worst_blend = worst_blend.max((blend[k] - want[k]).abs() / want[k]);
        }
    }
    println!("      the sky gathered by a matt surface: within {:.1}% (exact bands), {:.1}% (nine numbers projected); the old blend {:.1}%", worst_exact * 100.0, worst_nine * 100.0, worst_blend * 100.0);
    check("sh: a sky by height gathered by a matt surface, from three exact numbers, within 6%", worst_exact < 0.06, worst_exact);
    check("sh: and from nine numbers projected from it, within 6%", worst_nine < 0.06, worst_nine);
}

fn f4_checks() {
    let a = [1.5f32, -2.0, 3.25, 0.0];
    let b = [0.5f32, 4.0, -1.0, 2.0];
    let c = [2.0f32, 0.25, 8.0, -3.0];
    let (va, vb, vc) = (f4::load(&a, 0), f4::load(&b, 0), f4::load(&c, 0));
    let got = f4::store(f4::madd(va, vb, vc));
    let want: [f32; 4] = std::array::from_fn(|i| a[i] + b[i] * c[i]);
    check("f4: a + b * c, four at once, as one at a time", got == want, (got, want));
    let mut out = [0.0f32; 6];
    unsafe { f4::store_ptr(out.as_mut_ptr().add(1), f4::load_ptr(a.as_ptr())) };
    check("f4: loaded and stored at any place", out[1..5] == a && out[0] == 0.0 && out[5] == 0.0, out);
    let m = f4::le(va, vb);
    let sel = f4::store(f4::select(m, va, vb));
    check("f4: compared and chosen", f4::bits(m) == 0b1010 && sel == [0.5, -2.0, -1.0, 0.0], (f4::bits(m), sel));
    check("f4: largest, smallest, size", f4::store(f4::max(va, vb)) == [1.5, 4.0, 3.25, 2.0] && f4::store(f4::min(va, vb)) == [0.5, -2.0, -1.0, 0.0] && f4::store(f4::abs(vb)) == [0.5, 4.0, 1.0, 2.0], ());
}

fn par_checks() {
    par::set_runner(threads, 4);
    let sum = std::sync::atomic::AtomicU64::new(0);
    par::run(1000, &|i| {
        sum.fetch_add(i as u64, std::sync::atomic::Ordering::Relaxed);
    });
    check("par: every piece of work done once, spread over the threads", sum.into_inner() == 999 * 1000 / 2 && par::threads() == 4, ());
}

fn fft_checks() {
    let n = 64;
    let mut p = seq::Pcg(7);
    let x: Vec<f32> = (0..n).map(|_| p.next() - 0.5).collect();
    let y: Vec<f32> = (0..n).map(|_| p.next() - 0.5).collect();
    // Against the sum it stands for, worked out term by term in double precision.
    let fft = Fft::new(n);
    let (mut re, mut im) = (x.clone(), y.clone());
    fft.run(&mut re, &mut im, false);
    let mut worst = 0.0f64;
    for k in 0..n {
        let (mut sr, mut si) = (0.0f64, 0.0f64);
        for j in 0..n {
            let a = -std::f64::consts::TAU * (j * k) as f64 / n as f64;
            sr += x[j] as f64 * a.cos() - y[j] as f64 * a.sin();
            si += x[j] as f64 * a.sin() + y[j] as f64 * a.cos();
        }
        worst = worst.max((re[k] as f64 - sr).abs()).max((im[k] as f64 - si).abs());
    }
    check("fft: 64 points, as the sum worked out term by term", worst < 2e-5, worst);
    fft.run(&mut re, &mut im, true);
    let back = (0..n).map(|j| (re[j] / n as f32 - x[j]).abs().max((im[j] / n as f32 - y[j]).abs())).fold(0.0f32, f32::max);
    check("fft: there and back gives the signal again", back < 2e-6, back);
    // Cosine series.
    let cs = Cosines::new(n);
    let mut s = cs.scratch();
    let mut out = vec![0.0f32; n];
    cs.synth(&x, &mut out, 1, &mut s);
    let mut worst = 0.0f64;
    for j in 0..n {
        let want: f64 = (0..n).map(|k| x[k] as f64 * (std::f64::consts::PI * k as f64 * (j as f64 + 0.5) / n as f64).cos()).sum();
        worst = worst.max((out[j] as f64 - want).abs());
    }
    check("cosines: a signal from its amplitudes, as the sum of cosines term by term", worst < 2e-5, worst);
    let mut amps = vec![0.0f32; n];
    cs.analyse(&out, &mut amps, 1, &mut s);
    let back = amps.iter().zip(&x).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    check("cosines: a signal's amplitudes are the ones it was made from", back < 2e-5, back);
    // Both ways at once.
    let (w, h) = (16, 8);
    let (cx, cy) = (Cosines::new(w), Cosines::new(h));
    let a: Vec<f32> = (0..w * h).map(|_| p.next() - 0.5).collect();
    let mut g = a.clone();
    synth2(&cx, &cy, &mut g);
    let mut worst = 0.0f64;
    for j in 0..h {
        for i in 0..w {
            let mut want = 0.0f64;
            for n in 0..h {
                for m in 0..w {
                    want += a[n * w + m] as f64 * (std::f64::consts::PI * m as f64 * (i as f64 + 0.5) / w as f64).cos() * (std::f64::consts::PI * n as f64 * (j as f64 + 0.5) / h as f64).cos();
                }
            }
            worst = worst.max((g[j * w + i] as f64 - want).abs());
        }
    }
    check("cosines: a grid from its amplitudes both ways, as the double sum", worst < 2e-5, worst);
}

/// The Laplacian between walls, as `poisson` has it.
fn laplacian(w: usize, h: usize, x: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0f32; w * h];
    for j in 0..h {
        for i in 0..w {
            let c = x[j * w + i];
            let mut l = 0.0;
            if i > 0 {
                l += x[j * w + i - 1] - c;
            }
            if i + 1 < w {
                l += x[j * w + i + 1] - c;
            }
            if j > 0 {
                l += x[(j - 1) * w + i] - c;
            }
            if j + 1 < h {
                l += x[(j + 1) * w + i] - c;
            }
            out[j * w + i] = l;
        }
    }
    out
}

fn poisson_checks() {
    let mut factors = Vec::new();
    for (w, h) in [(64usize, 48usize), (320, 192), (512, 256)] {
        // An answer to find: bumps of every size, adding up to nothing.
        let mut p = seq::Pcg(11);
        let mut x: Vec<f32> = (0..w * h).map(|k| { let (i, j) = ((k % w) as f32, (k / w) as f32); (i * 0.07).sin() * (j * 0.05).cos() + 0.3 * (p.next() - 0.5) }).collect();
        let mean = x.iter().sum::<f32>() / x.len() as f32;
        x.iter_mut().for_each(|v| *v -= mean);
        let rhs = laplacian(w, h, &x);
        let start = rhs.iter().fold(0.0f32, |m, r| m.max(r.abs()));
        let mut mg = Multigrid::new(w, h);
        let mut got = vec![0.0f32; w * h];
        let mut left = Vec::new();
        for _ in 0..6 {
            left.push(mg.solve(&rhs, &mut got, 1));
        }
        // (How much smaller each cycle makes what's left, on average over the first four.)
        let factor = (left[3] / start).powf(0.25);
        factors.push(factor);
        let mean = got.iter().sum::<f32>() / got.len() as f32;
        let err = got.iter().zip(&x).map(|(a, b)| (a - mean - b).abs()).fold(0.0f32, f32::max);
        println!("      {}x{} ({} grids): what's left after each cycle {:.1e} {:.1e} {:.1e} {:.1e} of {:.1e}: {:.2} times smaller a cycle; the answer within {:.1e}", w, h, mg.levels(), left[0], left[1], left[2], left[3], start, 1.0 / factor, err);
        check(&format!("poisson: {}x{} solved by multigrid (what's left a tenth or less each cycle; the answer found)", w, h), factor < 0.15 && err < 2e-3, (factor, err));
    }
    check("poisson: as quick on a big grid as a small one", factors.iter().all(|f| (f - factors[0]).abs() < 0.06), &factors);
    // Timed: the grid the ink uses.
    let (w, h) = (320, 192);
    let mut p = seq::Pcg(3);
    let rhs: Vec<f32> = (0..w * h).map(|_| p.next() - 0.5).collect();
    let mut mg = Multigrid::new(w, h);
    let mut x = vec![0.0f32; w * h];
    let t0 = Instant::now();
    for _ in 0..50 {
        mg.solve(&rhs, &mut x, 1);
    }
    println!("      a V-cycle on 320x192: {:.2} ms", t0.elapsed().as_secs_f64() * 20.0);
}

/// A hole: a disc, a ring, a hair a cell wide and a blob at the grid's left wall.
fn holes(w: usize, h: usize) -> Vec<bool> {
    let mut free = vec![false; w * h];
    for j in 0..h {
        for i in 0..w {
            let (x, y) = (i as f32, j as f32);
            let disc = (x - w as f32 * 0.3).powi(2) + (y - h as f32 * 0.5).powi(2) < (h as f32 * 0.3).powi(2);
            let r = ((x - w as f32 * 0.72).powi(2) + (y - h as f32 * 0.4).powi(2)).sqrt();
            let ring = r > h as f32 * 0.12 && r < h as f32 * 0.2;
            let hair = (y - (h as f32 * 0.85 + 6.0 * (x * 0.05).sin())).abs() < 0.6 && x > 10.0 && x < w as f32 - 10.0;
            let wall = i < 12 && (y - h as f32 * 0.2).abs() < 8.0;
            free[j * w + i] = disc || ring || hair || wall;
        }
    }
    free
}

fn fill_checks() {
    // A smooth field the five-point Laplacian calls flat (x² - y² and lines are), held
    // round holes of every shape: filling them gives it back. (Flat across the left wall,
    // as the wall asks: the same either side of it.)
    let (w, h) = (300usize, 200usize);
    let truth = |i: usize, j: usize| -> [f32; 4] {
        let (x, y) = (i as f32 + 0.5, j as f32);
        [(x * x - y * y) / 400.0 + 60.0, 120.0 - 0.4 * y, 60.0 + 0.2 * y + (x * x - y * y) / 800.0, 0.0]
    };
    let free = holes(w, h);
    let mut x: Vec<[f32; 4]> = (0..w * h).map(|k| if free[k] { [0.0; 4] } else { truth(k % w, k / w) }).collect();
    let mut fill = Fill::new(w, h, &free);
    let (left, cycles) = fill.solve(&mut x, None, 1e-3, 30);
    let err = (0..w * h).filter(|&k| free[k]).map(|k| { let t = truth(k % w, k / w); (0..3).map(|c| (x[k][c] - t[c]).abs()).fold(0.0f32, f32::max) }).fold(0.0f32, f32::max);
    println!("      holes of {} cells over {} grids filled in {} cycles: what's left {:.1e}, the field within {:.1e}", fill.count(), fill.levels(), cycles, left, err);
    check("fill: holes of any shape (a disc, a ring, a hair, one at a wall) filled with the smooth field round them", err < 0.02 && cycles <= 12, (err, cycles));
    // Poisson's equation asked inside: a bumpy field's own Laplacian, its edge held, gives
    // the field back.
    let bumpy = |i: usize, j: usize| -> [f32; 4] {
        let (x, y) = (i as f32, j as f32);
        [40.0 * (x * 0.21).sin() * (y * 0.13).cos(), 30.0 * (x * 0.05 + y * 0.31).sin(), 10.0 * ((x - y) * 0.4).cos(), 0.0]
    };
    let field: Vec<[f32; 4]> = (0..w * h).map(|k| bumpy(k % w, k / w)).collect();
    let mut rhs = vec![[0.0f32; 4]; w * h];
    for c in 0..3 {
        let one: Vec<f32> = field.iter().map(|v| v[c]).collect();
        let l = laplacian(w, h, &one);
        for k in 0..w * h {
            rhs[k][c] = l[k];
        }
    }
    let mut x: Vec<[f32; 4]> = (0..w * h).map(|k| if free[k] { [0.0; 4] } else { field[k] }).collect();
    let (left, cycles) = Fill::new(w, h, &free).solve(&mut x, Some(&rhs), 1e-3, 30);
    let err = (0..w * h).filter(|&k| free[k]).map(|k| (0..3).map(|c| (x[k][c] - field[k][c]).abs()).fold(0.0f32, f32::max)).fold(0.0f32, f32::max);
    println!("      with its Laplacian asked: {} cycles, what's left {:.1e}, the field within {:.1e}", cycles, left, err);
    check("fill: with Poisson's equation asked inside, a bumpy field comes back from its Laplacian and edge", err < 0.02 && cycles <= 12, (err, cycles));
    // As quick for a big hole as a small one.
    let mut rates = Vec::new();
    for size in [64usize, 256, 1024] {
        let free: Vec<bool> = (0..size * size).map(|k| { let (i, j) = ((k % size) as f32, (k / size) as f32); let c = size as f32 / 2.0; (i - c).powi(2) + (j - c).powi(2) < (c * 0.85).powi(2) }).collect();
        let mut p = seq::Pcg(5);
        let mut x: Vec<[f32; 4]> = (0..size * size).map(|_| [255.0 * p.next(), 255.0 * p.next(), 0.0, 0.0]).collect();
        let mut f = Fill::new(size, size, &free);
        let (start, _) = f.solve(&mut x, None, 0.0, 0);
        let t = Instant::now();
        let (left, _) = f.solve(&mut x, None, 0.0, 4);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let rate = (start / left).powf(0.25);
        println!("      a hole {} wide ({} cells, {} grids): what's left {:.1e} to {:.1e} in 4 cycles, {:.1} times smaller a cycle; {:.1} ms", size, f.count(), f.levels(), start, left, rate, ms);
        rates.push(rate);
    }
    check("fill: each cycle makes what's left at least five times smaller, for small and big holes alike", rates.iter().all(|&r| r > 5.0), &rates);
}

fn fft2_checks() {
    let (w, h) = (16usize, 8usize);
    let mut p = seq::Pcg(9);
    let (re0, im0): (Vec<f32>, Vec<f32>) = (0..w * h).map(|_| (p.next() - 0.5, p.next() - 0.5)).unzip();
    let (mut re, mut im) = (re0.clone(), im0.clone());
    let f = Fft2::new(w, h);
    f.run(&mut re, &mut im, false);
    let mut worst = 0.0f64;
    for v in 0..h {
        for u in 0..w {
            let (mut sr, mut si) = (0.0f64, 0.0f64);
            for y in 0..h {
                for x in 0..w {
                    let a = -2.0 * std::f64::consts::PI * ((u * x) as f64 / w as f64 + (v * y) as f64 / h as f64);
                    let (c, s) = (a.cos(), a.sin());
                    let (xr, xi) = (re0[y * w + x] as f64, im0[y * w + x] as f64);
                    sr += xr * c - xi * s;
                    si += xr * s + xi * c;
                }
            }
            worst = worst.max((sr - re[v * w + u] as f64).abs()).max((si - im[v * w + u] as f64).abs());
        }
    }
    f.run(&mut re, &mut im, true);
    let back = re.iter().zip(&re0).chain(im.iter().zip(&im0)).map(|(a, b)| (a / (w * h) as f32 - b).abs()).fold(0.0f32, f32::max);
    check("fft2: a 16x8 grid, as the double sum worked out term by term, and back", worst < 1e-4 && back < 1e-5, (worst, back));
}

/// A test photo: a pattern (repeating `period` across and down) under light that changes
/// slowly from one side to the other, and a blob on it to take away.
fn patterned(w: usize, h: usize, period: usize, light: bool) -> Vec<u32> {
    (0..w * h)
        .map(|k| {
            let (x, y) = (k % w, k / w);
            let (fx, fy) = ((x % period) as f32 / period as f32, (y % period) as f32 / period as f32);
            let t = (fx * std::f32::consts::TAU).sin() * 0.5 + (fy * std::f32::consts::TAU).cos() * 0.3 + if (x / period + y / period) % 2 == 0 { 0.2 } else { -0.2 };
            let lit = if light { 0.75 + 0.5 * x as f32 / w as f32 } else { 1.0 };
            let c = |base: f32, amp: f32| ((base + amp * t) * lit).clamp(0.0, 255.0) as u32;
            0xFF00_0000 | c(120.0, 60.0) << 16 | c(140.0, 40.0) << 8 | c(90.0, 50.0)
        })
        .collect()
}

fn diff(a: u32, b: u32) -> i32 {
    (0..3).map(|s| (((a >> (s * 8)) & 0xFF) as i32 - ((b >> (s * 8)) & 0xFF) as i32).abs()).max().unwrap()
}

fn retouch_checks() {
    // A blob on a repeating pattern: the cover is found where the pattern lines up, and once
    // blended in the pattern is back.
    let (w, h, period) = (480usize, 320usize, 24usize);
    let clean = patterned(w, h, period, false);
    let mut px = clean.clone();
    let (bx, by, br) = (230.0f32, 150.0f32, 17.0f32);
    for j in 0..h {
        for i in 0..w {
            if (i as f32 + 0.5 - bx).powi(2) + (j as f32 + 0.5 - by).powi(2) < (br - 3.0).powi(2) {
                px[j * w + i] = 0xFF20_1810;
            }
        }
    }
    let pts = [(bx, by)];
    let t = Instant::now();
    let off = retouch::find_source(&px, w, h, &pts, br);
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    println!("      a blob {} wide on a pattern repeating every {}: the cover from {:?}, found in {:.1} ms", 2.0 * br, period, off, ms);
    let ok = matches!(off, Some((dx, dy)) if dx.rem_euclid(period as i32) == 0 && dy.rem_euclid(period as i32) == 0 && (dx.abs() > 2 * br as i32 || dy.abs() > 2 * br as i32));
    check("retouch: a spot's cover found where the pattern round it lines up, away from the spot", ok, off);
    let n = retouch::heal(&mut px, w, h, &pts, br, off.unwrap_or((0, 0)));
    let worst = (0..w * h).map(|k| diff(px[k], clean[k])).max().unwrap();
    check("retouch: covered and blended in, the pattern is back (every pixel within 2 levels) and nothing else changed", worst <= 2 && n > 0, (worst, n));
    // Under light that changes across: a cover from elsewhere is lighter or darker, and the
    // blending makes it meet its surroundings with no edge.
    let clean = patterned(w, h, period, true);
    let mut px = clean.clone();
    let mut pasted = clean.clone();
    let off = (6 * period as i32, 0);
    retouch::heal(&mut px, w, h, &pts, br, off);
    for j in 0..h {
        for i in 0..w {
            if (i as f32 + 0.5 - bx).powi(2) + (j as f32 + 0.5 - by).powi(2) <= br * br {
                pasted[j * w + i] = clean[(j as i32 + off.1) as usize * w + (i as i32 + off.0) as usize];
            }
        }
    }
    let edge = |img: &[u32]| -> f32 {
        let (mut sum, mut n) = (0.0f32, 0.0f32);
        for j in 0..h {
            for i in 0..w {
                let d = ((i as f32 + 0.5 - bx).powi(2) + (j as f32 + 0.5 - by).powi(2)).sqrt();
                if (d - br).abs() < 2.0 {
                    sum += diff(img[j * w + i], clean[j * w + i]) as f32;
                    n += 1.0;
                }
            }
        }
        sum / n
    };
    let (blended, copied) = (edge(&px), edge(&pasted));
    println!("      a cover from 144 pixels to the right, where the light is 15% brighter: at its edge {:.2} levels off blended, {:.2} pasted", blended, copied);
    check("retouch: a cover from brighter light blended in meets its edge (a fifth of the step pasting leaves, or less)", blended < copied * 0.2 && blended < 1.5, (blended, copied));
    // Dust and hairs on a smooth, grainy photo: specks and hairs filled; a lamp post and a
    // wire across the picture, being too big for dust, kept.
    let (w, h) = (900usize, 600usize);
    let mut p = seq::Pcg(21);
    let clean: Vec<u32> = (0..w * h)
        .map(|k| {
            let (x, y) = ((k % w) as f32, (k / w) as f32);
            let g = (p.next() - 0.5) * 6.0;
            let c = |v: f32| v.clamp(0.0, 255.0) as u32;
            0xFF00_0000 | c(90.0 + 80.0 * x / w as f32 + g) << 16 | c(110.0 + 60.0 * y / h as f32 + g) << 8 | c(150.0 - 40.0 * x / w as f32 + g)
        })
        .collect();
    let mut px = clean.clone();
    let mut specks = Vec::new();
    let mut s = 0;
    while specks.len() < 40 {
        let (cx, cy, r) = (30.0 + p.next() * (w as f32 - 60.0), 30.0 + p.next() * (h as f32 - 60.0), 0.8 + p.next() * 1.8);
        // (Not on the lamp post or the wire, below.)
        if (cx > 690.0 && cx < 730.0 && cy > 190.0) || (cy - 80.0 - cx / 30.0).abs() < 8.0 {
            continue;
        }
        s += 1;
        let col = if s % 2 == 0 { 0xFFF0_F0F0 } else { 0xFF14_1414 };
        specks.push((cx, cy, r));
        for j in (cy - r - 1.0) as usize..=(cy + r + 1.0) as usize {
            for i in (cx - r - 1.0) as usize..=(cx + r + 1.0) as usize {
                if (i as f32 + 0.5 - cx).powi(2) + (j as f32 + 0.5 - cy).powi(2) <= r * r {
                    px[j * w + i] = col;
                }
            }
        }
    }
    // Two hairs.
    for (k, (x0, y0)) in [(120.0f32, 420.0f32), (600.0, 120.0)].iter().enumerate() {
        for t in 0..90 {
            let (x, y) = (x0 + t as f32, y0 + 14.0 * (t as f32 * 0.07 + k as f32).sin());
            px[y as usize * w + x as usize] = 0xFF1C_1A18;
        }
    }
    // A lamp post (a dark bar 20 wide) and a wire right across.
    for j in 200..560 {
        for i in 700..720 {
            px[j * w + i] = 0xFF30_3030;
        }
    }
    for i in 0..w {
        let y = 80 + i / 30;
        px[y * w + i] = 0xFF22_2222;
    }
    let before = px.clone();
    let t = Instant::now();
    let n = retouch::dust(&mut px, w, h);
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    let speck_err = specks.iter().map(|&(cx, cy, _)| diff(px[cy as usize * w + cx as usize], clean[cy as usize * w + cx as usize])).max().unwrap();
    let hair_err = (0..90).map(|t| { let (x, y) = (120.0 + t as f32, 420.0 + 14.0 * (t as f32 * 0.07).sin()); let k = y as usize * w + x as usize; diff(px[k], clean[k]) }).max().unwrap();
    let post_kept = (200..560).all(|j| (700..720).all(|i| px[j * w + i] == before[j * w + i]));
    let wire_kept = (0..w).filter(|&i| px[(80 + i / 30) * w + i] == before[(80 + i / 30) * w + i]).count() as f32 / w as f32;
    println!("      dust on a 900x600 photo: {} specks and hairs filled in {:.1} ms; specks within {} levels, hairs {}; the lamp post kept: {}, the wire {:.0}%", n, ms, speck_err, hair_err, post_kept, wire_kept * 100.0);
    check("retouch: dust and hairs found and filled (within 12 levels of the photo under them)", speck_err <= 12 && hair_err <= 12 && n >= 40, (n, speck_err, hair_err));
    check("retouch: what's too big to be dust (a lamp post, a wire across the picture) kept", post_kept && wire_kept > 0.97, (post_kept, wire_kept));
    // A faded print (greys from black to white, a red, a green and a blue patch): each
    // colour's range squeezed and shifted unevenly, brought back.
    let (w, h) = (300usize, 200usize);
    let truth: Vec<[f32; 3]> = (0..w * h)
        .map(|k| {
            let (x, y) = (k % w, k / w);
            let g = 255.0 * x as f32 / (w - 1) as f32;
            match (y * 5 / h, x * 3 / w) {
                (0, 0) => [200.0, 40.0, 40.0],
                (0, 1) => [40.0, 180.0, 60.0],
                (0, 2) => [40.0, 60.0, 200.0],
                _ => [g, g, g],
            }
        })
        .collect();
    let faded: Vec<[u8; 3]> = truth.iter().map(|t| [(70.0 + t[0] * 0.7) as u8, (40.0 + t[1] * 0.6) as u8, (30.0 + t[2] * 0.5) as u8]).collect();
    let mut hist = vec![[0u32; 256]; 3];
    for f in &faded {
        for c in 0..3 {
            hist[c][f[c] as usize] += 1;
        }
    }
    let tables = retouch::faded_tables(&hist);
    let err = |img: &dyn Fn(usize, usize) -> f32| (0..w * h).map(|k| (0..3).map(|c| (img(k, c) - truth[k][c]).abs()).sum::<f32>() / 3.0).sum::<f32>() / (w * h) as f32;
    let (was, now) = (err(&|k, c| faded[k][c] as f32), err(&|k, c| tables[c][faded[k][c] as usize] as f32));
    println!("      a faded print: {:.1} levels off on average, {:.1} brought back", was, now);
    check("retouch: a faded print's colours brought back (a quarter as far off, or less)", now < was * 0.25, (was, now));
    let s = retouch::self_test();
    check("retouch: Theos's own self-test (selftest=retouch) passes here too", s.is_ok(), &s);
}

/// Gaussian noise of spread 1 (Box and Muller).
fn gauss(p: &mut seq::Pcg) -> f32 {
    let (u, v) = (p.next().max(1e-7), p.next());
    (-2.0 * u.ln()).sqrt() * (std::f32::consts::TAU * v).cos()
}

fn psnr(a: &[f32], b: &[f32]) -> f64 {
    let mse = a.iter().zip(b).map(|(x, y)| ((x - y) as f64).powi(2)).sum::<f64>() / a.len() as f64;
    10.0 * (255.0f64 * 255.0 / mse.max(1e-12)).log10()
}

fn dct_checks() {
    use math::dct::{denoise_plane, noise_spread, Dct8};
    let d = Dct8::new();
    let mut p = seq::Pcg(17);
    let x: [f32; 64] = std::array::from_fn(|_| p.next() * 255.0);
    let mut b = x;
    d.forward(&mut b);
    let c = |k: usize, j: usize| (if k == 0 { (1.0f64 / 8.0).sqrt() } else { (2.0f64 / 8.0).sqrt() }) * (std::f64::consts::PI * (2 * j + 1) as f64 * k as f64 / 16.0).cos();
    let mut worst = 0.0f64;
    for u in 0..8 {
        for v in 0..8 {
            let s: f64 = (0..8).flat_map(|r| (0..8).map(move |q| (r, q))).map(|(r, q)| c(u, r) * c(v, q) * x[r * 8 + q] as f64).sum();
            worst = worst.max((s - b[u * 8 + v] as f64).abs());
        }
    }
    let energy = (x.iter().map(|v| v * v).sum::<f32>() / b.iter().map(|v| v * v).sum::<f32>() - 1.0).abs();
    d.inverse(&mut b);
    let back = b.iter().zip(&x).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    check("dct: an 8x8 block's cosines as the double sum, its energy kept, and back", worst < 2e-3 && energy < 1e-5 && back < 1e-3, (worst, energy, back));
    // A picture with smooth light, hard edges and fine stripes, under noise of spread 12.
    let (w, h) = (256usize, 256usize);
    let clean: Vec<f32> = (0..w * h)
        .map(|k| {
            let (x, y) = ((k % w) as f32, (k / w) as f32);
            let mut v = 60.0 + 0.4 * x + 0.2 * y;
            if (x - 80.0).abs() < 30.0 && (y - 90.0).abs() < 40.0 {
                v += 70.0;
            }
            if x > 150.0 && y > 140.0 {
                v += 25.0 * (x * 1.1).sin();
            }
            v
        })
        .collect();
    let noisy: Vec<f32> = clean.iter().map(|&v| v + 12.0 * gauss(&mut p)).collect();
    let sigma = noise_spread(&noisy, w, h);
    let t = Instant::now();
    let out = denoise_plane(&noisy, w, h, 3.0 * sigma);
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    let (before, after) = (psnr(&noisy, &clean), psnr(&out, &clean));
    println!("      noise of spread 12 on a 256x256 picture: found {:.2}; {:.1} dB, {:.1} dB after taking it out ({:.1} ms)", sigma, before, after, ms);
    check("dct: the noise's spread found from the picture (within a tenth)", (sigma - 12.0).abs() < 1.2, sigma);
    check("dct: noise taken out, the picture 5 dB nearer what it was or more", after > before + 5.0, (before, after));
    // The edge kept sharp: the square's side is still a step, not a ramp.
    let rise = out[90 * w + 52] - out[90 * w + 48];
    check("dct: an edge kept sharp (a step of 70 still 60 or more across four cells)", rise > 60.0, rise);
    // Without noise, little changes.
    let calm = denoise_plane(&clean, w, h, 3.0 * noise_spread(&clean, w, h));
    let kept = psnr(&calm, &clean);
    check("dct: a picture without noise is left as it was (40 dB or more)", kept > 40.0, kept);
    let big: Vec<f32> = (0..1024 * 1024).map(|k| (k % 251) as f32).collect();
    let t = Instant::now();
    let _ = denoise_plane(&big, 1024, 1024, 20.0);
    println!("      a 1024x1024 plane: {:.1} ms on four threads", t.elapsed().as_secs_f64() * 1000.0);
}

fn patch_checks() {
    use math::patch::complete;
    // A repeating pattern with a hole in it: filled from patches, the pattern comes back
    // (a smooth fill only blurs it).
    let (w, h) = (240usize, 160usize);
    let tex = |x: usize, y: usize| -> [f32; 4] {
        let t = (((x + 2 * y) % 16) as f32 / 16.0 * std::f32::consts::TAU).sin() * 50.0 + if (x / 8 + y / 8) % 2 == 0 { 30.0 } else { -30.0 };
        [120.0 + t, 110.0 + 0.6 * t, 90.0 - 0.4 * t, 0.0]
    };
    let truth: Vec<[f32; 4]> = (0..w * h).map(|k| tex(k % w, k / w)).collect();
    let hole: Vec<bool> = (0..w * h).map(|k| { let (x, y) = ((k % w) as f32, (k / w) as f32); (x - 120.0).powi(2) + (y - 80.0).powi(2) < 26.0f32.powi(2) }).collect();
    let err = |img: &[[f32; 4]]| -> f32 { let n = hole.iter().filter(|&&h| h).count() as f32; (0..w * h).filter(|&k| hole[k]).map(|k| (0..3).map(|c| (img[k][c] - truth[k][c]).abs()).sum::<f32>() / 3.0).sum::<f32>() / n };
    let mut img: Vec<[f32; 4]> = (0..w * h).map(|k| if hole[k] { [0.0; 4] } else { truth[k] }).collect();
    let mut smooth = img.clone();
    Fill::new(w, h, &hole).solve(&mut smooth, None, 0.05, 30);
    let t = Instant::now();
    let ok = complete(&mut img, w, h, &hole, 1);
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    let (e_patch, e_smooth) = (err(&img), err(&smooth));
    println!("      a hole 52 wide in a repeating pattern: {:.1} levels off on average from patches ({:.0} ms), {:.1} filled smoothly", e_patch, ms, e_smooth);
    check("patch: a hole in a repeating pattern filled from patches, the pattern back (a fifth of a smooth fill's error)", ok && e_patch < e_smooth * 0.2, (e_patch, e_smooth));
    // A straight edge across the hole: dark one side, light the other, with grain. Filled
    // from patches, each side stays its own.
    let mut p = seq::Pcg(4);
    let truth: Vec<[f32; 4]> = (0..w * h).map(|k| { let x = k % w; let base = if x < 120 { 50.0 } else { 190.0 }; let g = 8.0 * gauss(&mut p); [base + g, base + g, base + g, 0.0] }).collect();
    let mut img: Vec<[f32; 4]> = (0..w * h).map(|k| if hole[k] { [0.0; 4] } else { truth[k] }).collect();
    complete(&mut img, w, h, &hole, 3);
    let n = hole.iter().filter(|&&h| h).count();
    let wrong = (0..w * h).filter(|&k| hole[k] && (k % w < 117 || k % w > 123) && ((img[k][0] > 120.0) != (k % w >= 120))).count();
    println!("      a straight edge across the hole: {} of {} cells on the wrong side", wrong, n);
    check("patch: an edge through the hole carried straight across (under 2% of cells on the wrong side)", wrong * 50 < n, (wrong, n));
    // Another seed: the grain filled in another way, the edge as straight.
    let mut img2: Vec<[f32; 4]> = (0..w * h).map(|k| if hole[k] { [0.0; 4] } else { truth[k] }).collect();
    complete(&mut img2, w, h, &hole, 4);
    let differ = (0..w * h).filter(|&k| hole[k] && (img2[k][0] - img[k][0]).abs() > 1.0).count();
    let wrong2 = (0..w * h).filter(|&k| hole[k] && (k % w < 117 || k % w > 123) && ((img2[k][0] > 120.0) != (k % w >= 120))).count();
    check("patch: another seed fills the grain another way, the edge as straight", differ * 2 > n && wrong2 * 50 < n, (differ, wrong2));
    // Timed: a hole 120 by 80 in a 600 by 400 picture.
    let (w, h) = (600usize, 400usize);
    let mut img: Vec<[f32; 4]> = (0..w * h).map(|k| tex(k % w, k / w)).collect();
    let hole: Vec<bool> = (0..w * h).map(|k| { let (x, y) = (k % w, k / w); x >= 240 && x < 360 && y >= 160 && y < 240 }).collect();
    let t = Instant::now();
    complete(&mut img, w, h, &hole, 5);
    println!("      a hole 120 by 80 in 600 by 400: {:.0} ms on four threads", t.elapsed().as_secs_f64() * 1000.0);
}

fn grid_checks() {
    use math::grid::Grid;
    let mut p = seq::Pcg(31);
    let pts: Vec<[f32; 2]> = (0..3000).map(|_| [p.next() * 60.0, p.next() * 40.0]).collect();
    let mut g = Grid::new();
    g.build(&pts, 60.0, 40.0, 1.0);
    let mut worst = 0usize;
    for i in (0..pts.len()).step_by(7) {
        let mut found = Vec::new();
        g.near(pts[i][0], pts[i][1], |j| {
            let (dx, dy) = (pts[i][0] - pts[j][0], pts[i][1] - pts[j][1]);
            if dx * dx + dy * dy < 1.0 {
                found.push(j);
            }
        });
        let all = (0..pts.len()).filter(|&j| { let (dx, dy) = (pts[i][0] - pts[j][0], pts[i][1] - pts[j][1]); dx * dx + dy * dy < 1.0 }).count();
        worst = worst.max(all.abs_diff(found.len()));
    }
    check("grid: every neighbour within reach found, as looking at all of them finds", worst == 0, worst);
}

fn pbd_checks() {
    use math::pbd::{cloth, Body};
    // A rope of 40 links hanging from a pin, swinging: stiff links stay their length.
    let mut b = Body::new([0.0, 9.8, 0.0]);
    let mut last = b.add([0.0, 0.0, 0.0], 0.0);
    for k in 1..=40 {
        let n = b.add([k as f32 * 0.05, 0.0, 0.0], 1.0);
        b.link(last, n, 0.0, 0.0);
        last = n;
    }
    for _ in 0..90 {
        b.step(1.0 / 30.0, 40, &|_| {});
    }
    let stretch = b.worst_stretch();
    let tip = b.p[last as usize];
    println!("      a rope of 40 links swung down for 3 s: its links within {:.2}% of their length; the tip at ({:.2}, {:.2})", stretch * 100.0, tip[0], tip[1]);
    check("pbd: a swinging rope's links keep their length (within 1%)", stretch < 0.01 && tip[1] > 0.5, (stretch, tip));
    // A cloth hung by two corners: it hangs, holds and doesn't tear; pulled hard, it tears.
    let mut c = Body::new([0.0, 9.8, 0.0]);
    let first = cloth(&mut c, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], 24, 18, 0.05, 1e-6, 2.0);
    c.w[first as usize] = 0.0;
    c.w[first as usize + 23] = 0.0;
    let t = Instant::now();
    for _ in 0..60 {
        c.step(1.0 / 30.0, 15, &|_| {});
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0 / 60.0;
    let broken = c.links.iter().filter(|l| l.broken).count();
    let lowest = c.p.iter().map(|q| q[1]).fold(f32::MIN, f32::max);
    println!("      a cloth of 24 by 18 hung by two corners: {:.2} ms a frame; it hangs {:.2} down, {} links broken, stretched {:.1}% at most", ms, lowest, broken, c.worst_stretch() * 100.0);
    check("pbd: a cloth hung by two corners hangs and holds", broken == 0 && lowest > 0.5, (broken, lowest));
    let corner = first as usize + 17 * 24;
    for _ in 0..30 {
        c.w[corner] = 0.0;
        c.p[corner][1] += 0.2;
        c.step(1.0 / 30.0, 15, &|_| {});
    }
    let broken = c.links.iter().filter(|l| l.broken).count();
    check("pbd: pulled hard by a corner, it tears", broken > 0, broken);
    // Jelly: a lattice keeping its triangles' area, dropped on a floor.
    let mut j = Body::new([0.0, 9.8, 0.0]);
    let (nx, ny) = (8usize, 8usize);
    for y in 0..ny {
        for x in 0..nx {
            j.add([x as f32 * 0.1, y as f32 * 0.1, 0.0], 1.0);
        }
    }
    for y in 0..ny - 1 {
        for x in 0..nx - 1 {
            let k = (y * nx + x) as u32;
            let (r, d, rd) = (k + 1, k + nx as u32, k + nx as u32 + 1);
            for (a, b2) in [(k, r), (k, d), (k, rd), (r, d)] {
                j.link(a, b2, 1e-4, 0.0);
            }
            j.keep_area(k, r, rd, 0.0);
            j.keep_area(k, rd, d, 0.0);
        }
    }
    for x in 0..nx - 1 {
        let k = ((ny - 1) * nx + x) as u32;
        j.link(k, k + 1, 1e-4, 0.0);
    }
    for y in 0..ny - 1 {
        let k = (y * nx + nx - 1) as u32;
        j.link(k, k + nx as u32, 1e-4, 0.0);
    }
    for _ in 0..90 {
        j.step(1.0 / 30.0, 20, &|q| q[1] = q[1].min(2.0));
    }
    let kept = j.area_kept();
    let on_floor = j.p.iter().map(|q| q[1]).fold(f32::MIN, f32::max);
    println!("      jelly dropped on a floor: its area {:.4} of what it was; resting at {:.3}", kept, on_floor);
    check("pbd: jelly dropped on a floor keeps its area (within 2%)", (kept - 1.0).abs() < 0.02 && (on_floor - 2.0).abs() < 0.01, (kept, on_floor));
    // Solid jelly: a block of tetrahedra keeping their volume, dropped on a floor it grips.
    let mut jb = Body::new([0.0, 0.0, -9.8]);
    jb.friction = 0.6;
    jb.keep = 0.8;
    math::pbd::jelly(&mut jb, [0.0, 0.0, 1.0], [5, 5, 5], 0.15, 4e-5, 0.0);
    let mut least = 1.0f32;
    for _ in 0..120 {
        jb.step(1.0 / 30.0, 12, &|q| q[2] = q[2].max(0.0));
        least = least.min(jb.volume_kept());
    }
    let (kept, low) = (jb.volume_kept(), jb.p.iter().map(|q| q[2]).fold(f32::MAX, f32::min));
    let fastest = jb.v.iter().map(|v| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()).fold(0.0f32, f32::max);
    println!("      a block of jelly (125 particles, {} tetrahedra) dropped from a metre: its volume {:.4} of what it was at the end, {:.4} at the worst (landing); resting on the floor ({:.4}), moving {:.3} at most", jb.volumes.len(), kept, least, low, fastest);
    check("pbd: solid jelly keeps its volume (within 2% at rest, 6% as it lands) and comes to rest on the floor", (kept - 1.0).abs() < 0.02 && least > 0.94 && low.abs() < 1e-3 && fastest < 0.05, (kept, least, low, fastest));
    // Friction as positions (Coulomb): on a slope a particle holds while the slope's
    // tangent is less than the friction, and slides down at g (sin - friction cos) when
    // it's more.
    let slide = |deg: f32, mu: f32| -> f32 {
        let a = deg.to_radians();
        let n = [-a.sin(), 0.0, a.cos()];
        let mut b = Body::new([0.0, 0.0, -9.8]);
        b.keep = 1.0;
        b.friction = mu;
        b.add([0.0, 0.0, 0.0], 1.0);
        for _ in 0..60 {
            b.step(1.0 / 30.0, 20, &|q| {
                let d = q[0] * n[0] + q[1] * n[1] + q[2] * n[2];
                if d < 0.0 {
                    for k in 0..3 {
                        q[k] -= d * n[k];
                    }
                }
            });
        }
        let p = b.p[0];
        (p[0] * p[0] + p[2] * p[2]).sqrt()
    };
    let (held, slid) = (slide(20.0, 0.5), slide(35.0, 0.5));
    let want = 0.5 * 9.8 * (35f32.to_radians().sin() - 0.5 * 35f32.to_radians().cos()) * 4.0;
    println!("      friction 0.5: on a 20-degree slope it moved {:.4} m in 2 s; on a 35-degree one {:.3} m (Coulomb's law gives {:.3})", held, slid, want);
    check("pbd: friction holds on a slope gentler than it allows, and on a steeper one slides as Coulomb's law says (within 5%)", held < 0.005 && (slid - want).abs() < want * 0.05, (held, slid, want));
}

fn pbf_checks() {
    use math::pbf::Liquid;
    // A dam breaking: a block of water let go in a box. It spreads, splashes and settles
    // without being squeezed, and fills the box's floor to the depth its area makes.
    let (w, h) = (80.0f32, 45.0f32);
    let mut l = Liquid::new(w, h, (0.5, 10.0, 30.0, 44.5), 0.5);
    let n = l.p.len();
    let t = Instant::now();
    let frames = 450;
    let mut most = 0.0f32;
    for k in 0..frames {
        l.step(1.0 / 30.0, 4);
        if k > frames - 30 {
            most = most.max(l.most_squeezed());
        }
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0 / frames as f64;
    let inside = l.p.iter().all(|p| p[0] >= 0.0 && p[0] <= w && p[1] >= 0.0 && p[1] <= h);
    let mut ys: Vec<f32> = l.p.iter().map(|p| p[1]).collect();
    ys.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let top = ys[n / 100];
    let depth = h - top;
    let want = (30.0 - 0.5) * (44.5 - 10.0) / w;
    let speed = (l.p.len() as f32).recip() * l.v.iter().map(|v| (v[0] * v[0] + v[1] * v[1]).sqrt()).sum::<f32>();
    println!("      a dam of {} drops let go: {:.1} ms a frame (four steps) on four threads; 15 s on, squeezed {:.3} at most, {:.1} deep (its area makes {:.1}), moving {:.2} on average", n, ms, most, depth, want, speed);
    check("pbf: water let go spreads and settles unsqueezed (densest drop within 15% of rest), every drop in the box", most < 1.15 && inside && speed < 3.0, (most, inside, speed));
    // (A little deeper than its area makes: the drops are only kept from being squeezed,
    // never pulled together, so the top layer stays loose.)
    check("pbf: settled, it's about as deep as its area makes (within a third: the top layer is loose)", (depth - want).abs() < want / 3.0, (depth, want));
}

fn rd_checks() {
    use math::rd::{GrayScott, KINDS};
    // Spots: from a few seeds, many separate spots grow; stripes: long winding bands.
    let blobs = |g: &GrayScott| -> (usize, f32) {
        let (w, h) = (g.w, g.h);
        let on: Vec<bool> = g.v.iter().map(|&v| v > 0.2).collect();
        let mut seen = vec![false; w * h];
        let (mut count, mut biggest) = (0usize, 0usize);
        for s in 0..w * h {
            if !on[s] || seen[s] {
                continue;
            }
            count += 1;
            let mut stack = vec![s];
            seen[s] = true;
            let mut size = 0;
            while let Some(k) = stack.pop() {
                size += 1;
                let (x, y) = (k % w, k / w);
                for (nx, ny) in [((x + 1) % w, y), ((x + w - 1) % w, y), (x, (y + 1) % h), (x, (y + h - 1) % h)] {
                    let nk = ny * w + nx;
                    if on[nk] && !seen[nk] {
                        seen[nk] = true;
                        stack.push(nk);
                    }
                }
            }
            biggest = biggest.max(size);
        }
        (count, biggest as f32 / (w * h) as f32)
    };
    let mut results = Vec::new();
    for (name, f, k) in [KINDS[0], KINDS[1]] {
        let mut g = GrayScott::new(160, 160, f, k);
        let mut p = seq::Pcg(5);
        for _ in 0..12 {
            g.seed(p.next() * 160.0, p.next() * 160.0, 4.0);
        }
        let t = Instant::now();
        g.step(8000);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let (count, biggest) = blobs(&g);
        let cover = g.v.iter().filter(|&&v| v > 0.2).count() as f32 / (160.0 * 160.0);
        println!("      {} (feed {}, kill {}): 8000 steps of 160x160 in {:.0} ms; {} patches, the biggest {:.1}% of the coat, {:.0}% covered", name, f, k, ms, count, biggest * 100.0, cover * 100.0);
        results.push((count, biggest, cover));
    }
    check("rd: leopard's feed and kill make many separate spots (over 30, none big)", results[0].0 > 30 && results[0].1 < 0.01, results[0]);
    check("rd: zebra's make long bands (a few patches, each far bigger than a spot)", results[1].0 < results[0].0 && results[1].1 > 0.02, results[1]);
    // On a ball (an icosahedron cut five times: 10,242 corners): the cotangent spreading
    // is the ball's Laplacian (height up the ball is one of its own shapes: spread, it comes
    // back as a multiple of itself everywhere), nothing changes where there's nothing to
    // spread, and a leopard's spots grow, separate and round, all over it.
    let ball = g3d::mesh::Mesh::icosphere(5);
    let pts: Vec<[f32; 3]> = ball.vertices.iter().map(|v| v.pos).collect();
    let (_, f, k) = KINDS[0];
    let mut coat = math::rd::OnSurface::new(&pts, &ball.indices, f, k);
    let z: Vec<f32> = pts.iter().map(|p| p[2]).collect();
    let lz = coat.spread(&z);
    let ratios: Vec<f32> = (0..pts.len()).filter(|&i| z[i].abs() > 0.3).map(|i| lz[i] / z[i]).collect();
    let mean = ratios.iter().sum::<f32>() / ratios.len() as f32;
    let off = ratios.iter().map(|r| (r - mean).abs()).fold(0.0f32, f32::max) / mean.abs();
    coat.step(50);
    let still = coat.u.iter().map(|u| (u - 1.0).abs()).fold(0.0f32, f32::max) + coat.v.iter().map(|v| v.abs()).fold(0.0f32, f32::max);
    let mut p = seq::Pcg(5);
    for _ in 0..30 {
        let zz = 2.0 * p.next() - 1.0;
        let a = p.next() * std::f32::consts::TAU;
        let r = (1.0 - zz * zz).sqrt();
        coat.seed(&pts, [r * a.cos(), r * a.sin(), zz], 0.1);
    }
    let t = Instant::now();
    coat.step(4000);
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    // The spots: patches of corners with much of the second chemical, joined by edges.
    let on: Vec<bool> = coat.v.iter().map(|&v| v > 0.2).collect();
    let mut seen = vec![false; pts.len()];
    let (mut count, mut biggest) = (0usize, 0usize);
    for s0 in 0..pts.len() {
        if !on[s0] || seen[s0] {
            continue;
        }
        count += 1;
        let (mut stack, mut size) = (vec![s0], 0);
        seen[s0] = true;
        while let Some(i) = stack.pop() {
            size += 1;
            for &j in coat.neighbours(i) {
                if on[j as usize] && !seen[j as usize] {
                    seen[j as usize] = true;
                    stack.push(j as usize);
                }
            }
        }
        biggest = biggest.max(size);
    }
    println!("      on a ball of {} corners: spreading height gives {:.3} times it, everywhere within {:.1}%; left alone, nothing changed ({:.0e}); a leopard's coat after 4000 steps ({:.0} ms): {} spots, the biggest {} corners", pts.len(), mean, off * 100.0, still, ms, count, biggest);
    check("rd: on a ball, the cotangent spreading is the ball's Laplacian (height comes back as a multiple of itself, within 1%)", off < 0.01 && mean < 0.0, (mean, off));
    check("rd: on a ball, nothing to spread changes nothing", still < 1e-6, still);
    check("rd: a leopard's spots grow all over a ball, separate and small (over 20, none over 1% of it)", count > 20 && biggest < pts.len() / 100, (count, biggest));
}

fn shapes3d_checks() {
    // The icosphere: as many corners and triangles as it should have, every corner on the
    // ball, closed (Euler: corners - edges + triangles = 2), and its edges nearly even.
    for n in [2u32, 4] {
        let m = g3d::mesh::Mesh::icosphere(n);
        let (v, f) = (m.vertices.len(), m.indices.len() / 3);
        let mut edges = std::collections::BTreeSet::new();
        let (mut short, mut long) = (f32::MAX, 0.0f32);
        for t in m.indices.chunks_exact(3) {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                edges.insert((a.min(b), a.max(b)));
                let (p, q) = (m.vertices[a as usize].pos, m.vertices[b as usize].pos);
                let l = ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt();
                short = short.min(l);
                long = long.max(l);
            }
        }
        let round = m.vertices.iter().map(|x| ((x.pos[0].powi(2) + x.pos[1].powi(2) + x.pos[2].powi(2)).sqrt() - 1.0).abs()).fold(0.0f32, f32::max);
        let euler = v as i64 - edges.len() as i64 + f as i64;
        println!("      icosphere {}: {} corners, {} edges, {} triangles (Euler {}), on the ball within {:.0e}, edges from {:.4} to {:.4}", n, v, edges.len(), f, euler, round, short, long);
        check(&format!("g3d: icosphere {} has 10·4^n+2 corners and 20·4^n triangles, is closed, round, and its edges within 1.25 of each other", n), v == 10 * 4usize.pow(n) + 2 && f == 20 * 4usize.pow(n) && euler == 2 && round < 1e-6 && long / short < 1.25, (v, f, euler, round, long / short));
    }
}

fn fractal_checks() {
    use math::fractal::{escape, escape4, inside_known, row};
    let pts = [(0.0, 0.0, true), (-1.0, 0.0, true), (-0.1226, 0.7449, true), (0.3, 0.0, false), (-0.75, 0.1, false), (0.4, 0.4, false), (-1.7549, 0.0, true)];
    let mut wrong = 0;
    for &(x, y, inside) in &pts {
        let e = escape(x, y, 2000);
        if (e < 0.0) != inside {
            wrong += 1;
        }
    }
    check("fractal: points inside and outside the set (0, -1, the top bulb's middle, the little copy on the needle at -1.7549; 0.3, -0.75+0.1i, 0.4+0.4i) told apart", wrong == 0, wrong);
    check("fractal: the heart and the left bulb known at once", inside_known(-0.5, 0.2) && inside_known(-1.0, 0.1) && !inside_known(0.3, 0.0), ());
    // Four at once in single precision agree with one at a time in double.
    let mut p = seq::Pcg(8);
    let mut worst = 0.0f32;
    for _ in 0..400 {
        let xs: [f32; 4] = std::array::from_fn(|_| -2.0 + p.next() * 2.5);
        let ys: [f32; 4] = std::array::from_fn(|_| -1.2 + p.next() * 2.4);
        let r = escape4(xs, ys, 300);
        // (Points that run off soon: near the set's edge, where it takes long, single
        // precision's rounding grows with every step, as it would for any arithmetic.)
        for k in 0..4 {
            let d = escape(xs[k] as f64, ys[k] as f64, 300);
            if d >= 0.0 && d < 30.0 {
                worst = worst.max((d - r[k]).abs());
            }
        }
    }
    check("fractal: four points at once (single) as one at a time (double), smooth counts within 0.02 where they run off soon", worst < 0.02, worst);
    // A frame timed: 640 by 400 of the whole set, and deep in Seahorse Valley.
    par::set_runner(pool::run, 4);
    for (name, cx, cy, wd) in [("the whole set", -0.6f64, 0.0f64, 3.2f64), ("Seahorse Valley at 1e-9", -0.743643887037151, 0.131825904205330, 1e-9)] {
        let (w, h) = (640usize, 400usize);
        let most = math::fractal::depth_for(wd);
        let mut out = vec![0.0f32; w * h];
        let t = Instant::now();
        let o = math::par::Shared(out.as_mut_ptr());
        math::par::run(h, &|y| {
            let o = &o;
            let r = unsafe { std::slice::from_raw_parts_mut(o.0.add(y * w), w) };
            let dx = wd / w as f64;
            row(r, cx - wd / 2.0, dx, cy + (y as f64 - h as f64 / 2.0) * dx, most);
        });
        let inside = out.iter().filter(|&&v| v < 0.0).count();
        println!("      {} ({} times at most): 640x400 in {:.0} ms on four threads, {:.0}% inside", name, most, t.elapsed().as_secs_f64() * 1000.0, inside as f32 * 100.0 / (w * h) as f32);
    }
}

fn orbit_checks() {
    use math::orbit::{figure_eight, orbit_start, tilted, Bodies};
    let g = 4.0 * std::f64::consts::PI * std::f64::consts::PI;
    let dist = |a: [f64; 3], b: [f64; 3]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    // The Earth round the Sun: back where it started after a year, its energy kept.
    let mut b = Bodies::new(g, 0.0);
    b.add([0.0; 3], [0.0; 3], 1.0);
    let (p, v) = orbit_start(g, 1.0, 1.0, 0.0167, 0.0);
    b.add(p, v, 3.0e-6);
    b.centre();
    let start = b.p[1];
    let e0 = b.energy();
    for _ in 0..1000 {
        b.step(1.0 / 1000.0);
    }
    let back = dist(b.p[1], start);
    for _ in 0..99_000 {
        b.step(1.0 / 1000.0);
    }
    let drift = ((b.energy() - e0) / e0).abs();
    println!("      the Earth: after a year {:.1e} AU from where it started; after 100 years its energy within {:.1e}", back, drift);
    check("orbit: the Earth back where it started after a year (within a thousandth of an AU), its energy kept for a century", back < 1e-3 && drift < 1e-6, (back, drift));
    // The same orbit tipped 30 degrees out of the plane: still back after a year, and its
    // plane (the turning's direction) kept.
    let mut t = Bodies::new(g, 0.0);
    t.add([0.0; 3], [0.0; 3], 1.0);
    t.add(tilted(orbit_start(g, 1.0, 1.0, 0.0167, 0.0), 30f64.to_radians(), 0.7).0, tilted(orbit_start(g, 1.0, 1.0, 0.0167, 0.0), 30f64.to_radians(), 0.7).1, 3.0e-6);
    t.centre();
    let (start, l0) = (t.p[1], t.turning());
    for _ in 0..1000 {
        t.step(1.0 / 1000.0);
    }
    let l1 = t.turning();
    let back = dist(t.p[1], start);
    let tip = (l0[2] / dist(l0, [0.0; 3])).acos().to_degrees();
    let swung = dist(l1, l0) / dist(l0, [0.0; 3]);
    println!("      the Earth tipped 30 degrees: back within {:.1e} AU after a year; its plane tipped {:.3} degrees, the turning changed {:.1e}", back, tip, swung);
    check("orbit: an orbit tipped out of the plane comes back after a year, keeps its tilt and its turning", back < 1e-3 && (tip - 30.0).abs() < 1e-6 && swung < 1e-9, (back, tip, swung));
    // The figure of eight: three bodies chasing round it, back after one period.
    let mut f = Bodies::new(1.0, 0.0);
    for (p, v) in figure_eight() {
        f.add(p, v, 1.0);
    }
    let start: Vec<[f64; 3]> = f.p.clone();
    let (e0, l0) = (f.energy(), f.turning());
    let period = 6.325_9;
    let steps = 20_000;
    for _ in 0..steps {
        f.step(period / steps as f64);
    }
    let off = (0..3).map(|i| dist(f.p[i], start[i])).fold(0.0f64, f64::max);
    let turned = dist(f.turning(), l0);
    println!("      the figure of eight: after one period each body within {:.1e} of where it started; energy {:.1e}, turning {:.1e} off", off, ((f.energy() - e0) / e0).abs(), turned);
    check("orbit: three bodies round the figure of eight come back after one period (within 1e-3), energy and turning kept", off < 1e-3 && ((f.energy() - e0) / e0).abs() < 1e-6 && turned < 1e-9, off);
}

/// A test tune: three notes with a slow swell, stereo, `secs` long, full scale 1.
fn tune(secs: f32) -> Vec<f32> {
    let n = (secs * 48_000.0) as usize;
    let mut v = Vec::with_capacity(n * 2);
    for i in 0..n {
        let t = i as f32 / 48_000.0;
        let swell = 0.6 + 0.4 * (t * 0.7).sin();
        let s = swell * (0.25 * (std::f32::consts::TAU * 220.0 * t).sin() + 0.15 * (std::f32::consts::TAU * 330.0 * t).sin() + 0.08 * (std::f32::consts::TAU * 1320.0 * t).sin());
        v.push(s);
        v.push(s * 0.9);
    }
    v
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

/// A test melody: notes of a scale, a few a second, each struck and dying away, with a
/// rest every few seconds (as music has), stereo, `secs` long, full scale 1.
fn melody(secs: f32, seed: u32) -> Vec<f32> {
    let n = (secs * 48_000.0) as usize;
    let mut p = seq::Pcg(seed);
    let scale = [261.6f32, 293.7, 329.6, 349.2, 392.0, 440.0, 493.9, 523.3];
    let mut v = vec![0.0f32; n * 2];
    let mut t = 0usize;
    let mut phrase = 0usize;
    while t < n {
        let len = (48_000.0 * (0.25 + 0.3 * p.next())) as usize;
        phrase += len;
        if phrase > 48_000 * 3 {
            // A rest.
            t += 48_000 * 6 / 10;
            phrase = 0;
            continue;
        }
        let f = scale[(p.next() * 8.0) as usize % 8];
        for i in 0..len.min(n - t) {
            let s = i as f32 / 48_000.0;
            // Struck, dying away, and let go over its last 5 ms (cut off dead, it would click).
            let release = ((len - i) as f32 / 240.0).min(1.0);
            let env = (s * 200.0).min(1.0) * (-s * 4.0).exp() * release;
            let w = std::f32::consts::TAU * f * s;
            let x = 0.3 * env * (w.sin() + 0.4 * (2.0 * w).sin() + 0.2 * (3.0 * w).sin());
            v[(t + i) * 2] += x;
            v[(t + i) * 2 + 1] += x * 0.9;
        }
        t += len;
    }
    // (The faint hiss every recording has, at -66 dB.)
    for s in v.iter_mut() {
        *s += 0.0005 * (p.next() - 0.5) * 3.46;
    }
    v
}

/// The loudest frequency of one channel (every other sample of `x`), by FFT.
fn main_pitch(x: &[f32], ch: usize) -> f32 {
    let n = 1 << 15;
    let mut s = math::spectral::Spectrum::new(n);
    let mono: Vec<f32> = x.iter().skip(ch).step_by(2).skip(4800).take(n).copied().collect();
    let mut p = vec![0.0f32; n / 2 + 1];
    s.power(&mono, &mut p);
    let k = (1..p.len()).max_by(|&a, &b| p[a].partial_cmp(&p[b]).unwrap()).unwrap();
    k as f32 * 48_000.0 / n as f32
}

fn sound_checks() {
    use math::audio::{Biquad, Leveller, Limiter, Loudness};
    let r = 48_000.0;
    // Filters, against their formulas, and a tone through one measured.
    let pk = Biquad::peak(1000.0, 1.0, 6.0, r);
    let ls = Biquad::low_shelf(150.0, 6.0, r);
    let hs = Biquad::high_shelf(6000.0, -6.0, r);
    let lp = Biquad::low_pass(1000.0, 0.707, r);
    let db = |g: f64| 20.0 * g.log10();
    let ok_formula = (db(pk.gain_at(1000.0, r)) - 6.0).abs() < 0.05 && db(pk.gain_at(100.0, r)).abs() < 0.5 && (db(ls.gain_at(20.0, r)) - 6.0).abs() < 0.2 && db(ls.gain_at(5000.0, r)).abs() < 0.2 && (db(hs.gain_at(18000.0, r)) + 6.0).abs() < 0.3 && (db(lp.gain_at(1000.0, r)) + 3.0).abs() < 0.1 && db(lp.gain_at(10000.0, r)) < -35.0;
    let mut f = pk;
    let tone: Vec<f32> = (0..48_000).map(|i| (std::f32::consts::TAU * 1000.0 * i as f32 / 48_000.0).sin() * 0.25).collect();
    let out: Vec<f32> = tone.iter().map(|&x| f.run(x, 0)).collect();
    let measured = db((rms(&out[4800..]) / rms(&tone[4800..])) as f64);
    println!("      a peak of +6 dB at 1 kHz: {:.2} dB by its formula, {:.2} dB measured on a tone; a low shelf +6 at 20 Hz {:.2}; a low pass at 1 kHz {:.2} dB there, {:.1} at 10 kHz", db(pk.gain_at(1000.0, r)), measured, db(ls.gain_at(20.0, r)), db(lp.gain_at(1000.0, r)), db(lp.gain_at(10000.0, r)));
    check("audio: the cookbook's filters (peak, shelves, low pass) as their formulas say, and as measured", ok_formula && (measured - 6.0).abs() < 0.1, measured);
    // Loudness: BS.1770's own check: a 997 Hz tone at full scale in one channel is -3.01.
    let mut m = Loudness::new();
    let one: Vec<f32> = (0..48_000 * 5).flat_map(|i| [(std::f32::consts::TAU * 997.0 * i as f32 / 48_000.0).sin(), 0.0]).collect();
    m.push(&one);
    let ref_lufs = m.integrated();
    // Half silence: left out by the gate, the same.
    let mut g = Loudness::new();
    let mut half = vec![0.0f32; 48_000 * 5 * 2];
    half.extend_from_slice(&one);
    g.push(&half);
    let gated = g.integrated();
    println!("      a 997 Hz tone at full scale in one channel: {:.2} LUFS (the standard: -3.01); after as long a silence {:.2}", ref_lufs, gated);
    // (The blocks that straddle the tone's start count, as the standard has it.)
    check("audio: loudness as BS.1770 measures it (its 997 Hz check within 0.05 LU; silence gated out, within 0.2)", (ref_lufs + 3.01).abs() < 0.05 && (gated - ref_lufs).abs() < 0.2, (ref_lufs, gated));
    // The limiter: a tune turned up four times never goes over.
    let mut lim = Limiter::new(0.95);
    let loud: Vec<f32> = tune(3.0).iter().map(|v| v * 4.0).collect();
    let mut most = 0.0f32;
    for fr in loud.chunks_exact(2) {
        let (a, b) = lim.run(fr[0], fr[1]);
        most = most.max(a.abs()).max(b.abs());
    }
    check("audio: the limiter keeps a tune turned up four times under its ceiling", most <= 0.9501, most);
    // The leveller: a quiet stretch and a loud one both brought near its target.
    let mut lev = Leveller::new(-18.0, 12.0);
    let quiet: Vec<f32> = tune(12.0).iter().map(|v| v * 0.2).collect();
    let loudp: Vec<f32> = tune(12.0).iter().map(|v| v * 0.9).collect();
    let mut level_of = |x: &[f32]| -> f64 {
        let mut y = x.to_vec();
        for c in y.chunks_mut(4800) {
            lev.run(c);
        }
        let mut lm = Loudness::new();
        lm.push(&y[y.len() / 2..]);
        lm.integrated()
    };
    let (q_in, l_in) = ({ let mut a = Loudness::new(); a.push(&quiet); a.integrated() }, { let mut a = Loudness::new(); a.push(&loudp); a.integrated() });
    let (q_out, l_out) = (level_of(&quiet), level_of(&loudp));
    println!("      the leveller (aiming at -18): a quiet passage {:.1} LUFS made {:.1}, a loud one {:.1} made {:.1}", q_in, q_out, l_in, l_out);
    check("audio: the leveller brings a quiet passage and a loud one (13 LU apart) within 3 LU of its aim", (q_out + 18.0).abs() < 3.0 && (l_out + 18.0).abs() < 3.0, (q_out, l_out));
    // Resampling: a 1 kHz tone from 44.1 kHz to 48: the same tone, clean.
    let src: Vec<f32> = (0..44_100).flat_map(|i| { let v = (std::f32::consts::TAU * 1000.0 * i as f32 / 44_100.0).sin() * 0.5; [v, v] }).collect();
    let out = math::audio::resample(&src, 44_100.0 / 48_000.0);
    let mut err = 0.0f64;
    let mut sig = 0.0f64;
    for i in 2000..40_000 {
        let want = ((std::f64::consts::TAU * 1000.0 * i as f64 / 48_000.0).sin() * 0.5) as f32;
        err += ((out[i * 2] - want) as f64).powi(2);
        sig += (want as f64).powi(2);
    }
    let snr = 10.0 * (sig / err.max(1e-30)).log10();
    println!("      a 1 kHz tone from 44.1 kHz to 48: {:.1} dB clean", snr);
    check("audio: changing rate with the windowed sinc keeps a tone clean (70 dB or more)", snr > 70.0, snr);
}

fn spectral_checks() {
    use math::spectral::{bands, reduce_noise, Spectrum};
    let mut s = Spectrum::new(2048);
    let x: Vec<f32> = (0..2048).map(|i| (std::f32::consts::TAU * 3000.0 * i as f32 / 48_000.0).sin()).collect();
    let mut p = vec![0.0f32; 1025];
    s.power(&x, &mut p);
    let k = (1..1025).max_by(|&a, &b| p[a].partial_cmp(&p[b]).unwrap()).unwrap();
    let b = bands(&p, 48_000.0, 24, 40.0, 16_000.0);
    let loudest = (0..24).max_by(|&i, &j| b[i].partial_cmp(&b[j]).unwrap()).unwrap();
    check("spectral: a 3 kHz tone at its frequency, and in the band holding 3 kHz", (k as f32 * 48_000.0 / 2048.0 - 3000.0).abs() < 24.0 && { let lo = 40.0 * (400.0f32).powf(loudest as f32 / 24.0); let hi = 40.0 * (400.0f32).powf((loudest + 1) as f32 / 24.0); lo <= 3000.0 && hi >= 3000.0 }, (k, loudest));
    // Hiss on a melody: taken out, the melody kept.
    let clean = melody(20.0, 3);
    let mut p = seq::Pcg(12);
    let hiss: Vec<f32> = (0..clean.len()).map(|_| 0.03 * gauss(&mut p)).collect();
    let noisy: Vec<f32> = clean.iter().zip(&hiss).map(|(a, b)| a + b).collect();
    let mut ch: [Vec<f32>; 2] = [noisy.iter().step_by(2).copied().collect(), noisy.iter().skip(1).step_by(2).copied().collect()];
    let t = Instant::now();
    let mut lvl = 0.0;
    for c in ch.iter_mut() {
        lvl = reduce_noise(c, 0.8);
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    let back: Vec<f32> = (0..clean.len()).map(|i| ch[i % 2][i / 2]).collect();
    let snr = |x: &[f32]| { let (mut e, mut s) = (0.0f64, 0.0f64); for i in 48_000..x.len() - 48_000 { e += ((x[i] - clean[i]) as f64).powi(2); s += (clean[i] as f64).powi(2); } 10.0 * (s / e).log10() };
    let (before, after) = (snr(&noisy), snr(&back));
    println!("      hiss on a 20 s melody (found at {:.1} dB): {:.1} dB clean before, {:.1} dB after; {:.0} ms for both channels", lvl, before, after, ms);
    check("spectral: hiss taken out of a melody (6 dB nearer clean or more)", after > before + 6.0, (before, after));
}

fn stretch_checks() {
    use math::stretch::{shift_pitch, stretch};
    let tone: Vec<f32> = (0..48_000 * 4).flat_map(|i| { let v = (std::f32::consts::TAU * 440.0 * i as f32 / 48_000.0).sin() * 0.5; [v, v] }).collect();
    let t = Instant::now();
    let slow = stretch(&tone, 0.75);
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    let fast = stretch(&tone, 1.5);
    let (ps, pf) = (main_pitch(&slow, 0), main_pitch(&fast, 0));
    let (ls, lf) = (slow.len() as f32 / tone.len() as f32, fast.len() as f32 / tone.len() as f32);
    let (rs, rf) = (rms(&slow[9600..slow.len() - 96_000]) / rms(&tone), rms(&fast[9600..fast.len() - 48_000]) / rms(&tone));
    println!("      440 Hz played at 0.75: {:.3} as long, {:.1} Hz, level {:.2} ({:.0} ms for 4 s); at 1.5: {:.3} as long, {:.1} Hz, level {:.2}", ls, ps, rs, ms, lf, pf, rf);
    check("stretch: slower and faster, the same pitch (440 Hz within 2 Hz), the same level (within 10%), as long as asked", (ps - 440.0).abs() < 2.0 && (pf - 440.0).abs() < 2.0 && (ls - 1.0 / 0.75).abs() < 0.01 && (lf - 1.0 / 1.5).abs() < 0.01 && (rs - 1.0).abs() < 0.1 && (rf - 1.0).abs() < 0.1, (ps, pf, rs, rf));
    // A whole song's worth (three minutes), timed: no slower for being long.
    let song = melody(180.0, 9);
    let t = Instant::now();
    let long = stretch(&song, 1.25);
    let song_ms = t.elapsed().as_secs_f64() * 1000.0;
    println!("      three minutes of a melody played a quarter faster in {:.0} ms ({} frames)", song_ms, long.len() / 2);
    let up = shift_pitch(&tone, 12.0);
    let pu = main_pitch(&up, 0);
    let down = shift_pitch(&tone, -5.0);
    let pd = main_pitch(&down, 0);
    println!("      an octave up: {:.1} Hz (880 wanted); five semitones down: {:.1} Hz ({:.1} wanted); as long as it was", pu, pd, 440.0 * 2f32.powf(-5.0 / 12.0));
    check("stretch: higher or lower by semitones, as long as before", (pu - 880.0).abs() < 3.0 && (pd - 440.0 * 2f32.powf(-5.0 / 12.0)).abs() < 2.0 && up.len() == tone.len(), (pu, pd));
}

fn restore_checks() {
    use math::restore::declick;
    let clean: Vec<f32> = melody(10.0, 5).iter().step_by(2).copied().collect();
    let mut p = seq::Pcg(77);
    let mut x = clean.clone();
    let mut clicks = Vec::new();
    for _ in 0..60 {
        let at = 2000 + (p.next() * (x.len() - 4000) as f32) as usize;
        let len = 1 + (p.next() * 12.0) as usize;
        let amp = (0.2 + 0.6 * p.next()) * if p.next() < 0.5 { -1.0 } else { 1.0 };
        for k in 0..len {
            x[at + k] += amp * (1.0 - k as f32 / len as f32);
        }
        clicks.push((at, len));
    }
    let err = |y: &[f32]| (clicks.iter().map(|&(a, l)| (a..a + l).map(|i| (y[i] - clean[i]).powi(2)).sum::<f32>()).sum::<f32>() / clicks.iter().map(|c| c.1).sum::<usize>() as f32).sqrt();
    let before = err(&x);
    let t = Instant::now();
    let n = declick(&mut x, 0.5);
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    let after = err(&x);
    // On the clean tune: almost nothing changed.
    let mut c2 = clean.clone();
    let false_found = declick(&mut c2, 0.5);
    let changed = c2.iter().zip(&clean).filter(|(a, b)| (*a - *b).abs() > 1e-3).count();
    println!("      60 clicks on 10 s of a melody: {} mended in {:.0} ms; {:.3} off at the clicks before, {:.4} after; on the clean tune {} found, {} samples changed", n, ms, before, after, false_found, changed);
    check("restore: clicks found and filled in (a tenth as far off or less), a clean melody left alone (under 0.1% changed)", after < before / 10.0 && changed * 1000 < clean.len(), (before, after, changed));
}

fn colour_checks() {
    use math::colour::*;
    // sRGB: there and back, every byte, through the 12-bit tables and the formulas.
    let (to, back) = (linear_table_12(), srgb_table_12());
    let tables_ok = (0..256).all(|v| back[to[v] as usize] as usize == v);
    let worst = (0..=1000).map(|i| { let c = i as f32 / 1000.0; (linear_to_srgb(srgb_to_linear(c)) - c).abs() }).fold(0.0f32, f32::max);
    check("colour: sRGB to linear light and back, every byte through the tables and the formulas within 1e-6", tables_ok && worst < 1e-6, worst);
    // OKLab: white, and Ottosson's own figures for sRGB red; there and back.
    let w = oklab([1.0, 1.0, 1.0]);
    let red = oklab([1.0, 0.0, 0.0]);
    let mut p = seq::Pcg(5);
    let mut rt = 0.0f32;
    for _ in 0..1000 {
        let c = [p.next(), p.next(), p.next()];
        let b = from_oklab(oklab(c));
        rt = rt.max((0..3).map(|i| (b[i] - c[i]).abs()).fold(0.0, f32::max));
    }
    println!("      OKLab: white {:.5} {:.5} {:.5}; red {:.5} {:.5} {:.5} (Ottosson: 0.62796 0.22486 0.12585); there and back within {:.1e}", w[0], w[1], w[2], red[0], red[1], red[2], rt);
    check("colour: OKLab's white and red as Ottosson gives them, there and back within 1e-4", (w[0] - 1.0).abs() < 1e-4 && w[1].abs() < 1e-4 && w[2].abs() < 1e-4 && (red[0] - 0.62796).abs() < 2e-4 && (red[1] - 0.22486).abs() < 2e-4 && (red[2] - 0.12585).abs() < 2e-4 && rt < 1e-4, (w, red, rt));
    // The colour of a light: sRGB's white is D65, whose temperature is 6504 K, 0.0032 above
    // the locus; and temperature_of undoes white() everywhere.
    let (k65, duv65) = temperature_of([1.0, 1.0, 1.0]);
    let mut worst_k = 0.0f32;
    let mut worst_d = 0.0f32;
    for &k in &[2000.0f32, 2700.0, 4000.0, 5000.0, 6504.0, 10_000.0, 20_000.0] {
        for &d in &[-0.01f32, 0.0, 0.01] {
            let (k2, d2) = temperature_of(white(k, d));
            worst_k = worst_k.max((k2 / k - 1.0).abs());
            worst_d = worst_d.max((d2 - d).abs());
        }
    }
    let (x, y) = kelvin_xy(6504.0);
    println!("      sRGB's white: {:.0} K, Duv {:+.4} (D65: 6504 K, +0.0032); the locus at 6504 K x {:.4} y {:.4} (Planck: 0.3135 0.3236); a light's temperature found again within {:.3}%, Duv within {:.1e}", k65, duv65, x, y, worst_k * 100.0, worst_d);
    check("colour: sRGB's white is 6504 K and +0.0032 off the locus (D65), and every light's temperature and tint found again", (k65 - 6504.0).abs() < 25.0 && (duv65 - 0.0032).abs() < 4e-4 && worst_k < 0.002 && worst_d < 2e-4 && (x - 0.3135).abs() < 6e-4 && (y - 0.3236).abs() < 6e-4, (k65, duv65, worst_k, worst_d));
    let same = gains((5000.0, 0.0), (5000.0, 0.0));
    let warm = gains((6504.0, 0.0), (3000.0, 0.0));
    let back_again = gains((3000.0, 0.0), (6504.0, 0.0));
    let sg = screen_gains(6504.0, 3400.0);
    check("colour: white balance gains: none for the same light, warmer is redder, there and back is none, a warmer screen never brighter", same.iter().all(|&v| (v - 1.0).abs() < 1e-5) && warm[0] > warm[1] && warm[1] > warm[2] && (0..3).all(|i| (warm[i] * back_again[i] - warm.iter().zip(back_again.iter()).map(|(a, b)| a * b).sum::<f32>() / 3.0).abs() < 1e-3) && (sg[0] - 1.0).abs() < 1e-6 && sg[2] < sg[1] && sg[1] < 1.0, (warm, sg));
    // A room of coloured things lit by 3200 K: the light found from the picture.
    let lit = white(3200.0, 0.0);
    let base = white(6504.0, 0.0);
    let mut px = Vec::new();
    let mut q = seq::Pcg(9);
    for _ in 0..40_000 {
        let c = [0.05 + 0.6 * q.next(), 0.05 + 0.6 * q.next(), 0.05 + 0.6 * q.next()];
        px.push(pack([c[0] * lit[0] / base[0] * 0.8, c[1] * lit[1] / base[1] * 0.8, c[2] * lit[2] / base[2] * 0.8]));
    }
    let est = light_in(&px);
    let (ke, _) = temperature_of([est[0] * base[0], est[1] * base[1], est[2] * base[2]]);
    println!("      a room lit by 3200 K: its light found at {:.0} K", ke);
    check("colour: the light in a picture of many colours found within 8% of its temperature", (ke / 3200.0 - 1.0).abs() < 0.08, ke);
    // Main colours: a picture half blue, 30% orange, 20% green.
    let cols = [0x2060C0u32, 0xF08020, 0x30A040];
    let px: Vec<u32> = (0..10_000).map(|i| if i < 5000 { cols[0] } else if i < 8000 { cols[1] } else { cols[2] }).collect();
    let pal = palette(&px, 3);
    let ok_pal = pal.len() == 3 && (0..3).all(|k| { let want = oklab(unpack(cols[k])); let d = ((pal[k].0[0] - want[0]).powi(2) + (pal[k].0[1] - want[1]).powi(2) + (pal[k].0[2] - want[2]).powi(2)).sqrt(); d < 0.01 }) && (pal[0].1 - 0.5).abs() < 0.03 && (pal[1].1 - 0.3).abs() < 0.03;
    check("colour: a picture's main colours and their shares found (k-means in OKLab)", ok_pal, pal.iter().map(|c| c.1).collect::<Vec<_>>());
    let lch = [0.6f32, 0.4, 2.0];
    let fitted = fit(lch[0], lch[1], lch[2]);
    let back = oklch(fitted);
    check("colour: contrast black on white 21, a colour too vivid to show brought in keeping its lightness and hue", (contrast([0.0; 3], [1.0; 3]) - 21.0).abs() < 1e-3 && shown(fitted) && (back[0] - 0.6).abs() < 2e-3 && (back[2] - 2.0).abs() < 2e-3 && back[1] < 0.4, back);
}

fn blur_checks() {
    use math::blur::*;
    // The boxes spread as far as asked.
    let worst = [3.0f32, 3.5, 5.0, 10.0, 30.0, 80.0].iter().map(|&s| (spread(&boxes(s, 3)) - s).abs() / s).fold(0.0f32, f32::max);
    check("blur: three boxes spread as far as the Gaussian asked for (within 6% from 3 pixels up, where they're used; nearer as it grows)", worst < 0.06, worst);
    // An impulse: kept in total, spread as the boxes say, shaped like a Gaussian.
    let (w, h) = (201usize, 201usize);
    let sigma = 12.0f32;
    let mut img = vec![0.0f32; w * h];
    img[100 * w + 100] = 1.0;
    gauss_f32(&mut img, w, h, sigma);
    let total: f32 = img.iter().sum();
    let var: f32 = (0..w).map(|x| { let col: f32 = (0..h).map(|y| img[y * w + x]).sum(); col * (x as f32 - 100.0) * (x as f32 - 100.0) }).sum::<f32>() / total;
    let s = spread(&boxes(sigma, 3));
    // Its shape along a line, against a true Gaussian's (as a share of the peak).
    let mut line = vec![0.0f32; 401];
    line[200] = 1.0;
    gauss_f32(&mut line, 401, 1, sigma);
    let peak = line[200];
    let shape = (0..401).map(|x| { let d = x as f32 - 200.0; let g = (-(d * d) / (2.0 * s * s)).exp() / ((2.0 * std::f32::consts::PI).sqrt() * s); (line[x] - g).abs() / peak }).fold(0.0f32, f32::max);
    let mut small = vec![0.0f32; 41];
    small[20] = 1.0;
    gauss_f32(&mut small, 41, 1, 1.0);
    let small_shape = (0..41).map(|x| { let d = x as f32 - 20.0; ((-(d * d) / 2.0).exp() / (2.0 * std::f32::consts::PI).sqrt() - small[x]).abs() }).fold(0.0f32, f32::max) / small[20];
    println!("      a point blurred at {:.0}: total {:.6}, spread {:.2} (the boxes': {:.2}), within {:.1}% of a true Gaussian's shape along a line; blurred at 1 (its own weights): within {:.2}%", sigma, total, var.sqrt(), s, shape * 100.0, small_shape * 100.0);
    check("blur: a point's light all kept, spread as far as the boxes say, shaped like a Gaussian (within 7% of its peak; a small blur exactly)", (total - 1.0).abs() < 1e-4 && (var.sqrt() / s - 1.0).abs() < 0.01 && shape < 0.07 && small_shape < 0.01, (total, var.sqrt(), shape, small_shape));
    // Bytes and floats agree; flat stays flat.
    let (w, h) = (160usize, 120usize);
    let src: Vec<u8> = (0..w * h).map(|i| (((i % w) * 7 + (i / w) * 13) % 256) as u8).collect();
    let b8 = gauss_u8(&src, w, h, 4.0);
    let mut f: Vec<f32> = src.iter().map(|&v| v as f32).collect();
    gauss_f32(&mut f, w, h, 4.0);
    let diff = b8.iter().zip(&f).map(|(&a, &b)| (a as f32 - b).abs()).fold(0.0f32, f32::max);
    let flat = gauss_u8(&vec![77u8; w * h], w, h, 9.0);
    check("blur: bytes blurred as floats are (within 1), and an even picture stays exactly as it was", diff <= 1.0 && flat.iter().all(|&v| v == 77), diff);
    // A red square on nothing: blurred edges stay red, not dark.
    let (w, h) = (64usize, 64usize);
    let mut px: Vec<u32> = (0..w * h).map(|i| { let (x, y) = (i % w, i / w); if (20..44).contains(&x) && (20..44).contains(&y) { 0xFFFF0000 } else { 0 } }).collect();
    gauss_argb(&mut px, w, h, 3.0);
    let fringe = px.iter().filter(|&&p| (p >> 24) > 12).map(|&p| 255 - ((p >> 16) & 255) as i32).max().unwrap_or(0);
    let soft = px.iter().filter(|&&p| { let a = p >> 24; a > 20 && a < 235 }).count();
    check("blur: a coloured shape on nothing blurs soft at its edges with no dark fringe (opacity weighed in)", fringe <= 2 && soft > 200, (fringe, soft));
    // A blurred edge's profile, against a step blurred.
    let mut step = vec![0.0f32; 400];
    for v in step[200..].iter_mut() {
        *v = 1.0;
    }
    gauss_f32(&mut step, 400, 1, 8.0);
    let s = spread(&boxes(8.0, 3));
    let worst = (150..250).map(|x| (step[x] - (1.0 - edge(x as f32 - 199.5, s))).abs()).fold(0.0f32, f32::max);
    check("blur: a blurred edge's profile (half erfc) as a blurred step comes out (within 0.02); ½ on the edge", worst < 0.02 && (edge(0.0, 3.0) - 0.5).abs() < 1e-6 && (edge(3.0, 3.0) - 0.158_655).abs() < 1e-4, worst);
    // How quick: a screen of pixels and a 24-megapixel brightness plane.
    par::set_runner(pool::run, 4);
    let (w, h) = (1920usize, 1080usize);
    let mut px: Vec<u32> = (0..w * h).map(|i| 0xFF000000 | (i as u32 * 2654435761) >> 8).collect();
    let t = Instant::now();
    gauss_argb(&mut px, w, h, 20.0);
    let screen = t.elapsed().as_secs_f64() * 1000.0;
    let big = vec![128u8; 6000 * 4000];
    let t = Instant::now();
    let _ = gauss_u8(&big, 6000, 4000, 40.0);
    let photo = t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    let _ = gauss_u8(&big, 6000, 4000, 4.0);
    let photo_small = t.elapsed().as_secs_f64() * 1000.0;
    println!("      on four threads: 1920x1080 colour blurred at 20 in {:.1} ms; a 24-megapixel brightness plane at 40 in {:.0} ms, at 4 in {:.0} ms (the same cost)", screen, photo, photo_small);
    par::set_runner(pool::run, 1);
}

fn resize_checks() {
    use math::resize::*;
    let (w, h) = (96usize, 64usize);
    let smooth = |x: f32, y: f32| -> f32 { 128.0 + 90.0 * (x * 0.7).sin() * (y * 0.5).cos() };
    let img: Vec<u32> = (0..w * h).map(|i| { let v = smooth((i % w) as f32, (i / w) as f32).clamp(0.0, 255.0) as u32; 0xFF000000 | v << 16 | v << 8 | v }).collect();
    let same = resize(&img, w, h, w, h, Filter::Lanczos);
    check("resize: to the same size, every pixel as it was (each filter is 1 at its centre and 0 a whole pixel away)", same == img && resize(&img, w, h, w, h, Filter::Cubic) == img, 0);
    // Shrinking fine stripes: they average to grey (no moiré), where taking every fourth
    // pixel would keep them.
    let (sw, sh) = (400usize, 300usize);
    let stripes: Vec<u32> = (0..sw * sh).map(|i| { let v = if ((i % sw) * 7 / 3) % 2 == 0 { 255 } else { 0 }; 0xFF000000 | v << 16 | v << 8 | v }).collect();
    let small = resize(&stripes, sw, sh, 100, 75, Filter::Lanczos);
    let vals: Vec<f32> = small.iter().map(|&p| (p & 255) as f32).collect();
    let mean = vals.iter().sum::<f32>() / vals.len() as f32;
    let sd = (vals.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / vals.len() as f32).sqrt();
    let naive: Vec<f32> = (0..100 * 75).map(|i| (stripes[(i / 100) * 4 * sw + (i % 100) * 4] & 255) as f32).collect();
    let nm = naive.iter().sum::<f32>() / naive.len() as f32;
    let nsd = (naive.iter().map(|v| (v - nm) * (v - nm)).sum::<f32>() / naive.len() as f32).sqrt();
    println!("      stripes finer than the new pixels, shrunk 4 times: spread {:.1} levels (every fourth pixel: {:.1})", sd, nsd);
    check("resize: shrinking averages detail too fine to keep, instead of breaking it into stripes (a tenth or less left)", sd < 10.0 && nsd > 60.0, (sd, nsd));
    // Enlarging a smooth picture twice: nearer the true picture with each sharper filter.
    let err = |f: Filter| {
        let big = resize(&img, w, h, w * 2, h * 2, f);
        let mut e = 0.0f64;
        let mut n = 0;
        for y in 8..h * 2 - 8 {
            for x in 8..w * 2 - 8 {
                let want = smooth((x as f32 + 0.5) / 2.0 - 0.5, (y as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, 255.0);
                let d = (big[y * w * 2 + x] & 255) as f64 - want as f64;
                e += d * d;
                n += 1;
            }
        }
        10.0 * (255.0f64 * 255.0 / (e / n as f64)).log10()
    };
    let (el, ec, ela) = (err(Filter::Linear), err(Filter::Cubic), err(Filter::Lanczos));
    println!("      a detailed picture enlarged twice: linear {:.1} dB, cubic {:.1} dB, Lanczos {:.1} dB from the true picture", el, ec, ela);
    check("resize: enlarging, the cubic and Lanczos far nearer the true picture than linear (10 dB or more)", ec > el + 10.0 && ela > el + 10.0, (el, ec, ela));
    // Sampling between pixels: whole places exact, a ramp followed exactly.
    let ramp: Vec<u32> = (0..64 * 8).map(|i| { let v = (i % 64) as u32 * 3; 0xFF000000 | v << 16 | v << 8 | v }).collect();
    let s1 = sample(&ramp, 64, 8, 10.0, 3.0);
    let s2 = sample(&ramp, 64, 8, 20.37, 4.6);
    check("resize: sampling between pixels exact at whole places, and following a ramp exactly between", (s1[0] - 30.0).abs() < 1e-3 && (s2[0] - 61.11).abs() < 1e-2 && (s2[3] - 1.0).abs() < 1e-5, (s1, s2));
    // Perspective: four points to a square and back.
    let from = [(12.0, 30.0), (310.0, 8.0), (290.0, 260.0), (40.0, 240.0)];
    let to = [(0.0, 0.0), (210.0, 0.0), (210.0, 297.0), (0.0, 297.0)];
    let hm = Homography::from_points(from, to).unwrap();
    let inv = hm.inverse().unwrap();
    let worst = (0..4).map(|k| { let (u, v) = hm.map(from[k].0, from[k].1); let (x, y) = inv.map(u, v); ((u - to[k].0).abs() + (v - to[k].1).abs()).max((x - from[k].0).abs() + (y - from[k].1).abs()) }).fold(0.0f64, f64::max);
    check("resize: the homography takes four corners where asked, and its inverse brings them back (within 1e-6)", worst < 1e-6, worst);
    // Turning a photo a little and back: sharper with the cubic than with linear sampling.
    let (pw, ph) = (160usize, 120usize);
    let mut q = seq::Pcg(3);
    let photo: Vec<u32> = { let mut f = vec![0.0f32; pw * ph]; for v in f.iter_mut() { *v = q.next() * 255.0; } math::blur::gauss_f32(&mut f, pw, ph, 1.2); f.iter().map(|&v| { let v = (v.clamp(0.0, 255.0)) as u32; 0xFF000000 | v << 16 | v << 8 | v }).collect() };
    let a = 3.0f32.to_radians();
    let (s, c) = (a.sin(), a.cos());
    let (cx, cy) = (pw as f32 / 2.0, ph as f32 / 2.0);
    let rot = |sign: f32| move |x: f32, y: f32| { let (dx, dy) = (x - cx, y - cy); (c * dx + sign * s * dy + cx, -sign * s * dx + c * dy + cy) };
    let there = warp(&photo, pw, ph, pw, ph, &rot(1.0));
    let back = warp(&there, pw, ph, pw, ph, &rot(-1.0));
    let lin = |img: &[u32], x: f32, y: f32| -> f32 { let (x0, y0) = (x.floor() as usize, y.floor() as usize); let (fx, fy) = (x - x0 as f32, y - y0 as f32); let p = |i: usize, j: usize| (img[j.min(ph - 1) * pw + i.min(pw - 1)] & 255) as f32; (p(x0, y0) * (1.0 - fx) + p(x0 + 1, y0) * fx) * (1.0 - fy) + (p(x0, y0 + 1) * (1.0 - fx) + p(x0 + 1, y0 + 1) * fx) * fy };
    let there_l: Vec<f32> = (0..pw * ph).map(|i| { let (x, y) = rot(1.0)((i % pw) as f32, (i / pw) as f32); lin(&photo, x, y) }).collect();
    let there_lu: Vec<u32> = there_l.iter().map(|&v| 0xFF000000 | (v as u32) << 16 | (v as u32) << 8 | v as u32).collect();
    let back_l: Vec<f32> = (0..pw * ph).map(|i| { let (x, y) = rot(-1.0)((i % pw) as f32, (i / pw) as f32); lin(&there_lu, x, y) }).collect();
    let psnr_of = |get: &dyn Fn(usize) -> f32| { let mut e = 0.0f64; let mut n = 0; for y in 16..ph - 16 { for x in 16..pw - 16 { let d = get(y * pw + x) as f64 - (photo[y * pw + x] & 255) as f64; e += d * d; n += 1; } } 10.0 * (255.0f64 * 255.0 / (e / n as f64)).log10() };
    let pc = psnr_of(&|i| (back[i] & 255) as f32);
    let pl = psnr_of(&|i| back_l[i]);
    println!("      a photo turned 3 degrees and back: {:.1} dB with the cubic, {:.1} dB sampling linearly", pc, pl);
    check("resize: turning a photo and back keeps it sharper with the cubic than with linear sampling", pc > pl + 2.0, (pc, pl));
    // A page photographed at an angle on a dark table: its corners found.
    let (tw, th) = (320usize, 240usize);
    let corners = [(52.0f32, 40.0f32), (268.0, 58.0), (250.0, 210.0), (70.0, 196.0)];
    let inside = |x: f32, y: f32| (0..4).all(|k| { let (a, b) = (corners[k], corners[(k + 1) % 4]); (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0) >= 0.0 });
    let mut q = seq::Pcg(11);
    let lum: Vec<u8> = (0..tw * th).map(|i| { let (x, y) = ((i % tw) as f32 + 0.5, (i / tw) as f32 + 0.5); let n = q.next() * 30.0; if inside(x, y) { if (i / tw) % 12 < 2 && (i % tw) % 40 > 8 { (120.0 + n) as u8 } else { (215.0 + n) as u8 } } else { (50.0 + n) as u8 } }).collect();
    let found = find_page(&lum, tw, th);
    let off = found.map(|f| (0..4).map(|k| ((f[k].0 - corners[k].0).powi(2) + (f[k].1 - corners[k].1).powi(2)).sqrt()).fold(0.0f32, f32::max));
    let none = find_page(&(0..tw * th).map(|_| (q.next() * 255.0) as u8).collect::<Vec<_>>(), tw, th);
    println!("      a page at an angle on a dark table: corners found within {:.1} pixels", off.unwrap_or(-1.0));
    check("resize: a page's four corners found in a photo of it (within 3 pixels), and none in noise", off.is_some_and(|o| o < 3.0) && none.is_none(), (off, none.is_some()));
    // A page's true shape from a camera's photo of it: an A4 page and a letter, tipped back
    // and turned, through a pinhole camera.
    let shoot = |pw: f64, ph: f64, tilt: f64, turn: f64, f: f64| -> [(f32, f32); 4] {
        let (st, ct, sr, cr) = (tilt.to_radians().sin(), tilt.to_radians().cos(), turn.to_radians().sin(), turn.to_radians().cos());
        let pts = [(-pw / 2.0, -ph / 2.0), (pw / 2.0, -ph / 2.0), (pw / 2.0, ph / 2.0), (-pw / 2.0, ph / 2.0)];
        pts.map(|(x, y)| {
            let (x, y) = (x * cr - y * sr, x * sr + y * cr);
            let (y, z) = (y * ct, 600.0 + y * st);
            ((f * x / z + 800.0) as f32, (f * y / z + 600.0) as f32)
        })
    };
    let mut worst = 0.0f32;
    let mut sides_worst = 0.0f32;
    for &(pw, ph) in &[(210.0, 297.0), (215.9, 279.4), (297.0, 210.0)] {
        for &(tilt, turn, f) in &[(35.0, 8.0, 1000.0), (50.0, -12.0, 1400.0), (20.0, 25.0, 900.0)] {
            let c = shoot(pw, ph, tilt, turn, f);
            let want = (pw / ph) as f32;
            if let Some(a) = page_aspect(c, 1600.0, 1200.0) {
                worst = worst.max((a / want - 1.0).abs());
            } else {
                worst = 1.0;
            }
            let (sw, sh) = page_size(c);
            sides_worst = sides_worst.max((sw / sh / want - 1.0).abs());
        }
    }
    println!("      pages photographed at an angle: their shape found within {:.2}% (by their sides' lengths alone: {:.0}% off)", worst * 100.0, sides_worst * 100.0);
    check("resize: a page's true shape from a photo of it (the camera worked out from its corners), within 1%", worst < 0.01, worst);
    // The largest four-cornered shape in a regular octagon is the square (area 2r²).
    let oct: Vec<(f32, f32)> = (0..8).map(|k| { let a = k as f32 * std::f32::consts::TAU / 8.0; (a.cos() * 10.0, a.sin() * 10.0) }).collect();
    let q4 = largest_quad(&oct).unwrap();
    let area = math::curve::area2(&q4).abs() / 2.0;
    check("resize: the four-cornered shape of most area in an octagon is its square (2r²)", (area - 200.0).abs() < 1e-3, area);
    // How quick: a 12-megapixel photo to print size and to a screen.
    par::set_runner(pool::run, 4);
    let big: Vec<u32> = (0..4000 * 3000).map(|i| 0xFF000000 | (i as u32).wrapping_mul(2654435761) >> 8).collect();
    let t = Instant::now();
    let _ = resize(&big, 4000, 3000, 1600, 1200, Filter::Lanczos);
    let down = t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    let _ = resize(&big[..1000 * 750], 1000, 750, 3000, 2250, Filter::Lanczos);
    let up = t.elapsed().as_secs_f64() * 1000.0;
    println!("      on four threads, Lanczos: 12 megapixels to 1600x1200 in {:.0} ms; 1000x750 to 3000x2250 in {:.0} ms", down, up);
    par::set_runner(pool::run, 1);
}

fn curve_checks() {
    use math::curve::*;
    // A quarter circle as a cubic, flattened: within the tolerance everywhere, in few pieces.
    let k = 0.552_284_8f32 * 100.0;
    let (p0, p1, p2, p3) = ((100.0, 0.0), (100.0, k), (k, 100.0), (0.0, 100.0));
    let mut pts = vec![p0];
    flatten_cubic(p0, p1, p2, p3, 0.25, &mut pts);
    let worst = (0..=1000).map(|i| { let c = cubic_at(p0, p1, p2, p3, i as f32 / 1000.0); pts.windows(2).map(|s| seg_dist(c, s[0], s[1])).fold(f32::MAX, f32::min) }).fold(0.0f32, f32::max);
    println!("      a quarter circle of radius 100 within 0.25: {} pieces, at most {:.3} off", pts.len() - 1, worst);
    check("curve: a Bézier flattened stays within its tolerance in few pieces", worst <= 0.26 && pts.len() - 1 <= 12 && pts[pts.len() - 1] == p3, (pts.len(), worst));
    // Strokes, by their area (counting 1/4-pixel cells covered with the nonzero rule).
    let cover = |polys: &[Vec<P>]| -> f32 {
        let mut n = 0u32;
        for j in -120..520 {
            for i in -120..520 {
                let (x, y) = (i as f32 * 0.25 + 0.125, j as f32 * 0.25 + 0.125);
                if polys.iter().map(|p| winding(p, (x, y))).sum::<i32>() != 0 {
                    n += 1;
                }
            }
        }
        n as f32 / 16.0
    };
    let line = [(0.0, 0.0), (100.0, 0.0)];
    let butt = cover(&stroke(&line, false, &Style::new(10.0), 0.05));
    let square = cover(&stroke(&line, false, &Style { cap: Cap::Square, ..Style::new(10.0) }, 0.05));
    let round = cover(&stroke(&line, false, &Style { cap: Cap::Round, ..Style::new(10.0) }, 0.05));
    let ell = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)];
    let mi = cover(&stroke(&ell, false, &Style::new(10.0), 0.05));
    let be = cover(&stroke(&ell, false, &Style { join: Join::Bevel, ..Style::new(10.0) }, 0.05));
    let ro = cover(&stroke(&ell, false, &Style { join: Join::Round, ..Style::new(10.0) }, 0.05));
    println!("      a line 100 long, 10 wide: ends cut {:.1} (1000), square {:.1} (1100), round {:.1} (1078.5); turning a corner, mitred {:.1} (2000), bevelled {:.1} (1987.5), round {:.1} (1994.6)", butt, square, round, mi, be, ro);
    let near = |a: f32, b: f32| (a / b - 1.0).abs() < 0.004;
    check("curve: strokes cover what their ends and joins should (cut, square, round ends; mitred, bevelled, round corners)", near(butt, 1000.0) && near(square, 1100.0) && near(round, 1078.54) && near(mi, 2000.0) && near(be, 1987.5) && near(ro, 1994.63), (butt, square, round, mi, be, ro));
    // A sharp turn's mitre is bevelled past the limit.
    let sharp = [(0.0, 0.0), (100.0, 0.0), (0.0, 8.0)];
    let limited = stroke(&sharp, false, &Style::new(10.0), 0.05);
    let far = limited.iter().flatten().map(|p| p.0).fold(f32::MIN, f32::max);
    check("curve: a mitre on a very sharp turn is cut off at the limit instead of reaching far out", far < 110.0, far);
    // Dashes: 10 on, 5 off along 100; starting 5 in.
    let d = dash(&line, false, &[10.0, 5.0], 0.0);
    let len = |v: &Vec<P>| v.windows(2).map(|s| ((s[1].0 - s[0].0).powi(2) + (s[1].1 - s[0].1).powi(2)).sqrt()).sum::<f32>();
    let total: f32 = d.iter().map(len).sum();
    let d2 = dash(&line, false, &[10.0, 5.0], 5.0);
    check("curve: dashes as long and as many as the pattern says, and its starting place kept", d.len() == 7 && (total - 70.0).abs() < 1e-3 && (len(&d2[0]) - 5.0).abs() < 1e-3, (d.len(), total));
    // A smooth line through points passes through them, without overshoot on a zigzag.
    let zig: Vec<P> = (0..8).map(|i| (i as f32 * 20.0, if i % 2 == 0 { 0.0 } else { 20.0 })).collect();
    let sm = smooth(&zig, 0.2);
    let through = zig.iter().all(|z| sm.iter().any(|s| (s.0 - z.0).abs() < 1e-3 && (s.1 - z.1).abs() < 1e-3));
    let over = sm.iter().map(|s| (-s.1).max(s.1 - 20.0)).fold(0.0f32, f32::max);
    check("curve: a smooth line through points goes through every one and overshoots little (centripetal Catmull-Rom)", through && over < 3.0, over);
}


fn geom_checks() {
    use math::geom::{self, affine, paper, Box2, Mat4, Units};
    // The vectors, either precision, as written out by hand.
    let (a, b) = ([1.5f32, -2.0, 0.25], [0.5f32, 4.0, -3.0]);
    let (ad, bd) = ([1.5f64, -2.0, 0.25], [0.5f64, 4.0, -3.0]);
    let hand = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cr = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let n = geom::normalize(a);
    check("geom: vectors of either precision as written out by hand (dot, cross, one long, in between)", geom::dot(a, b) == hand && geom::cross(a, b) == cr && geom::dot(ad, bd) == ad[0] * bd[0] + ad[1] * bd[1] + ad[2] * bd[2] && (geom::length(n) - 1.0).abs() < 1e-6 && geom::lerp(a, b, 0.5) == [1.0, 1.0, -1.375] && geom::normalize([0.0f32; 3]) == [0.0; 3] && geom::cross2([1.0f64, 0.0], [0.0, 1.0]) == 1.0 && geom::perp([1.0f32, 0.0]) == [0.0, 1.0], (geom::dot(a, b), hand));
    // 2D transforms: there and back, in order, a quarter turn takes x to y.
    let mut worst = 0.0f32;
    let mut r = math::rand::Rng::new(7);
    for _ in 0..1000 {
        let mut f = || r.unit() as f32 * 4.0 - 2.0;
        let m = [f(), f(), f(), f(), f() * 100.0, f() * 100.0];
        // (Ones that squash the plane nearly flat lose precision either way: left out.)
        if (m[0] * m[3] - m[1] * m[2]).abs() < 0.25 {
            continue;
        }
        let Some(inv) = affine::invert(&m) else { continue };
        let p = [f() * 50.0, f() * 50.0];
        let q = affine::point(&inv, affine::point(&m, p));
        worst = worst.max((q[0] - p[0]).abs().max((q[1] - p[1]).abs()));
        let n2 = [f(), f(), f(), f(), f(), f()];
        let both = affine::point(&affine::mul(&m, &n2), p);
        let one = affine::point(&n2, affine::point(&m, p));
        worst = worst.max((both[0] - one[0]).abs().max((both[1] - one[1]).abs()) / 10.0);
    }
    let q = affine::point(&affine::rotate(0.25), [1.0, 0.0]);
    check("geom: 2D transforms there and back to 1e-3 px over 1000 random ones, applied in order, a quarter turn takes x to y", worst < 1e-3 && q[0].abs() < 1e-6 && (q[1] - 1.0).abs() < 1e-6, worst);
    // A page: its top-left corner is the picture's (0, 0); A4 at 300 dpi is 2480 x 3508.
    let (w, h) = (paper::mm_to_points(210.0), paper::mm_to_points(297.0));
    let m = paper::page_to_pixels(h, 300.0);
    let tl = affine::point(&m, [0.0, h]);
    let br = affine::point(&m, [w, 0.0]);
    check("geom: a page's points (y up) to pixels (y down): A4 at 300 dpi is 2480 x 3508", tl[0].abs() < 1e-3 && tl[1].abs() < 1e-2 && (br[0] - 2480.3).abs() < 0.1 && (br[1] - 3507.9).abs() < 0.1, (tl, br));
    // Layout units: the same at size 2; edges laid out to meet still meet at 1.5 and 2 times.
    let u3 = Units { scale: 3 };
    let meet = (0..200).all(|v| u3.px(v + 1) - u3.px(v) >= 1 && u3.px(v + 2) - u3.px(v) == 3 || v % 2 == 1);
    check("geom: layout pixels as device pixels: unchanged at normal size, 1.5 and 2 times, every edge whole and meeting", (0..100).all(|v| Units::NORMAL.px(v) == v && Units { scale: 4 }.px(v) == 2 * v) && meet && u3.px(1) == 2 && u3.px(2) == 3, (u3.px(1), u3.px(2), u3.px(3)));
    // Boxes: one turned is inside the box round it.
    let bx = Box2::new(10.0, 20.0, 30.0, 40.0);
    let t = affine::mul(&affine::rotate(0.1), &affine::translate(5.0, -3.0));
    let tb = bx.transform(&t);
    let inside = [[10.0, 20.0], [40.0, 60.0], [25.0, 40.0]].iter().all(|&p| tb.grow(1e-3).contains(affine::point(&t, p)));
    check("geom: a box turned lies in the box round it; a box's whole pixels", inside && Box2::new(0.5, 0.5, 2.0, 2.0).pixels() == (0, 0, 3, 3), tb);
    // 3D: the view looks down -z, perspective puts near at depth 0 and far at 1 (Vulkan's).
    let p = Mat4::perspective(1.0, 1.5, 0.5, 20.0);
    let d = |z: f32| {
        let v = p.transform([0.0, 0.0, z, 1.0]);
        v[2] / v[3]
    };
    let v = Mat4::look_at([0.0, 0.0, 5.0], [0.0; 3], [0.0, 1.0, 0.0]).point([0.0; 3]);
    let up = Mat4::Z_UP_TO_Y_UP.point([0.0, 0.0, 1.0]);
    check("geom: 3D: the camera looks down -z, depth 0 near and 1 far, y up on the screen is clip's y down; the Editor's Z up is the world's Y up", (d(-0.5)).abs() < 1e-5 && (d(-20.0) - 1.0).abs() < 1e-5 && v == [0.0, 0.0, -5.0] && p.transform([0.0, 1.0, -1.0, 1.0])[1] < 0.0 && up == [0.0, 1.0, 0.0], (d(-0.5), d(-20.0), v, up));
}

/// A shape's true share of each pixel, from 16 x 16 points in it.
fn sdf_truth(s: &math::sdf::Shape, fill: math::sdf::Fill, x: i32, y: i32) -> f32 {
    let mut n = 0;
    for j in 0..16 {
        for i in 0..16 {
            let p = [x as f32 + (i as f32 + 0.5) / 16.0, y as f32 + (j as f32 + 0.5) / 16.0];
            let d = s.distance(p);
            let inside = match fill {
                math::sdf::Fill::Inside => d <= 0.0,
                math::sdf::Fill::Outline(w) => d.abs() <= w * 0.5,
            };
            n += inside as u32;
        }
    }
    n as f32 / 256.0
}

fn shape_unused(_b: math::geom::Box2) {}

fn sdf_checks() {
    use math::sdf::{self, Fill, Shape};
    let mut rng = math::rand::Rng::new(11);
    let mut f = move |lo: f32, hi: f32| lo + (hi - lo) * rng.unit() as f32;
    // Shapes at fractions of a pixel, of every kind, against 256 points a pixel.
    let mut shapes = Vec::new();
    for _ in 0..40 {
        let (w, h) = (f(6.0, 60.0), f(6.0, 40.0));
        shapes.push(Shape::round_box(f(2.0, 10.0), f(2.0, 10.0), w, h, f(0.0, 20.0)));
        shapes.push(Shape::Circle { c: [f(20.0, 40.0), f(20.0, 40.0)], r: f(1.0, 18.0) });
        shapes.push(Shape::Capsule { a: [f(5.0, 60.0), f(5.0, 60.0)], b: [f(5.0, 60.0), f(5.0, 60.0)], r: f(0.5, 6.0) });
    }
    shapes.push(Shape::RoundBox { c: [30.3, 20.7], half: [20.0, 12.0], r: [0.0, 4.0, 9.5, 12.0] });
    let (mut worst, mut sum, mut n, mut worst_smooth, mut worst_simd, mut solid_bad) = (0.0f32, 0.0f64, 0usize, 0.0f32, 0.0f32, 0usize);
    let mut row = vec![0.0f32; 80];
    for s in &shapes {
        let b = s.bounds(1.0).pixels();
        for y in b.1..b.3 {
            sdf::row(s, Fill::Inside, y, b.0, &mut row[..(b.2 - b.0) as usize]);
            for x in b.0..b.2 {
                let got = row[(x - b.0) as usize];
                let p = [x as f32 + 0.5, y as f32 + 0.5];
                // (Boxes also take their product formula: compared without it here.)
                if !matches!(s, Shape::RoundBox { .. }) {
                    worst_simd = worst_simd.max((got - sdf::coverage(s.distance(p))).abs());
                }
                let e = (got - sdf_truth(s, Fill::Inside, x, y)).abs();
                worst = worst.max(e);
                sum += e as f64;
                n += 1;
                // (Outlines with no sharp corner and nothing thinner than two pixels.)
                let smooth = match *s {
                    Shape::RoundBox { half, r, .. } => r.iter().all(|&r| r == 0.0 || r >= 2.0) && half[0] >= 1.0 && half[1] >= 1.0,
                    Shape::Circle { r, .. } => r >= 2.0,
                    Shape::Capsule { r, .. } => r >= 2.0,
                };
                if smooth {
                    worst_smooth = worst_smooth.max(e);
                }
            }
            if let Some((x0, x1)) = s.solid(y) {
                solid_bad += (x0.max(b.0)..x1.min(b.2)).filter(|&x| row[(x - b.0) as usize] < 1.0).count();
            }
        }
    }
    let mean = sum / n as f64;
    println!("      {} shapes, {} pixels: a pixel's share within {:.3} of 256 points in it ({:.4} on average; {:.3} with no corner sharper than two pixels across or line thinner); four at a time as one at a time to {:.1e}", shapes.len(), n, worst, mean, worst_smooth, worst_simd);
    check("sdf: edges at fractions of a pixel (boxes, rounded and square corners, circles, lines at any angle) within 0.07 of a pixel's true share where no curve is tighter than 2 pixels, 0.15 for hairlines and tighter curves, 0.003 on average", worst_smooth < 0.07 && worst < 0.15 && mean < 0.003, (worst_smooth, worst, mean));
    check("sdf: four pixels at once as one at a time, and every pixel said to be wholly inside is", worst_simd < 1e-5 && solid_bad == 0, (worst_simd, solid_bad));
    // Area: a box with round corners moved by quarter pixels covers w·h − (4 − π)r² every time.
    let mut worst_area = 0.0f32;
    for k in 0..8 {
        let off = k as f32 * 0.25;
        let s = Shape::round_box(3.0 + off, 4.0 + off * 0.5, 41.5, 23.25, 7.5);
        let want = 41.5 * 23.25 - (4.0 - std::f32::consts::PI) * 7.5 * 7.5;
        let b = s.bounds(1.0).pixels();
        let mut got = 0.0f32;
        for y in b.1..b.3 {
            sdf::row(&s, Fill::Inside, y, b.0, &mut row[..(b.2 - b.0) as usize]);
            got += row[..(b.2 - b.0) as usize].iter().sum::<f32>();
        }
        worst_area = worst_area.max((got / want - 1.0).abs());
    }
    // An outline: a ring 2.5 wide round a circle of 15 covers 2π·15·2.5.
    let ring = Shape::Circle { c: [24.3, 24.6], r: 15.0 };
    let b = ring.bounds(3.0).pixels();
    let (mut got, mut worst_ring) = (0.0f32, 0.0f32);
    for y in b.1..b.3 {
        sdf::row(&ring, Fill::Outline(2.5), y, b.0, &mut row[..(b.2 - b.0) as usize]);
        got += row[..(b.2 - b.0) as usize].iter().sum::<f32>();
        for x in b.0..b.2 {
            worst_ring = worst_ring.max((row[(x - b.0) as usize] - sdf_truth(&ring, Fill::Outline(2.5), x, y)).abs());
        }
    }
    let ring_area = 2.0 * std::f32::consts::PI * 15.0 * 2.5;
    println!("      a rounded box moved by quarter pixels: its area to {:.4}%; a ring's to {:.3}%, each pixel within {:.3}", worst_area * 100.0, (got / ring_area - 1.0).abs() * 100.0, worst_ring);
    check("sdf: a shape's area the same wherever it lies (to 0.1%), and an outline's (to 0.5%)", worst_area < 0.001 && (got / ring_area - 1.0).abs() < 0.005 && worst_ring < 0.1, (worst_area, got / ring_area));
    // erf, and shadows against the shape blurred point by point.
    let worst_erf = (0..2000).map(|i| (i as f64 / 200.0 - 5.0) as f32).map(|x| (sdf::erf(x) - libm::erf(x as f64) as f32).abs()).fold(0.0f32, f32::max);
    let mut worst_sh = 0.0f32;
    let mut mass_err = 0.0f32;
    for &(w, h, r, sigma) in &[(40.0f32, 24.0f32, 8.0f32, 6.0f32), (60.0, 30.0, 0.0, 4.0), (8.0, 8.0, 4.0, 8.0), (30.0, 30.0, 15.0, 3.0), (100.0, 12.0, 6.0, 10.0)] {
        let bx = math::geom::Box2::new(50.0, 50.0, w, h);
        let ext = (4.5 * sigma) as i32 + 2;
        let (px0, py0, px1, py1) = bx.grow(ext as f32).pixels();
        // The truth: across each row of the shape exactly (its width there, erf in double
        // precision), down in steps of a fiftieth of a pixel.
        let (cx, cy, hx, hy, rr) = (50.0 + w as f64 / 2.0, 50.0 + h as f64 / 2.0, w as f64 / 2.0, h as f64 / 2.0, r as f64);
        let s2 = sigma as f64 * std::f64::consts::SQRT_2;
        let truth = |px: f64, py: f64| -> f64 {
            let mut a = 0.0;
            let dyy = 0.02;
            let mut yy = -hy + dyy / 2.0;
            while yy < hy {
                let delta = (hy - rr - yy.abs()).min(0.0);
                let half = hx - rr + (rr * rr - delta * delta).max(0.0).sqrt();
                let gy = (-(py - cy - yy).powi(2) / (2.0 * (sigma as f64).powi(2))).exp() / (sigma as f64 * (2.0 * std::f64::consts::PI).sqrt());
                a += gy * dyy * 0.5 * (libm::erf((px - cx + half) / s2) - libm::erf((px - cx - half) / s2));
                yy += dyy;
            }
            a
        };
        let (bw, bh) = ((px1 - px0) as usize, (py1 - py0) as usize);
        let mut out = vec![0.0f32; bw * bh];
        sdf::shadow_block(bx, r, sigma, px0, py0, bw, bh, &mut out);
        let (mut total, mut total_true) = (0.0f64, 0.0f64);
        for py in (py0..py1).step_by(3) {
            for px in (px0..px1).step_by(3) {
                let t = truth(px as f64 + 0.5, py as f64 + 0.5);
                let got = out[(py - py0) as usize * bw + (px - px0) as usize];
                worst_sh = worst_sh.max((got as f64 - t).abs() as f32);
                total += got as f64;
                total_true += t;
            }
        }
        let _ = shape_unused(bx);
        mass_err = mass_err.max((total / total_true - 1.0).abs() as f32);
    }
    println!("      erf within {:.1e}; shadows within {:.4} of the shape blurred point by point (a shade is {:.4}), their darkness in all to {:.2}%", worst_erf, worst_sh, 1.0 / 255.0, mass_err * 100.0);
    check("sdf: soft shadows within 1.5 shades of the shape blurred by a true Gaussian (a box smaller than its blur fainter, as it should be), and as dark in all to 1%", worst_sh < 1.5 / 255.0 && mass_err < 0.01 && worst_erf < 6e-4, (worst_sh * 255.0, mass_err));
    sdf_speed();
}

fn sdf_speed() {
    use math::sdf::{self, Fill, Shape};
    // Speed: drawing as the screen will (whole pixels inside filled, only the edges worked
    // out and mixed in): a window's rounded box, and its shadow.
    let draw = |s: &Shape, pic: &mut [u32], w: usize, h: usize| {
        let mut cov = vec![0.0f32; w];
        let same = s.same_rows();
        let mut done_same = false;
        let mut same_span = (0usize, 0usize);
        let bb = s.bounds(1.0).pixels();
        for y in bb.1.max(0)..bb.3.min(h as i32) {
            let row_px = &mut pic[y as usize * w..(y as usize + 1) * w];
            // (Only the shape's own box is touched; inside it, the solid middle is filled.)
            let (l, r) = (bb.0.max(0) as usize, (bb.2.max(0) as usize).min(w));
            // (The straight rows share their edges and their solid middle: worked out once.)
            let is_same = same.is_some_and(|(y0, y1)| y >= y0 && y < y1);
            let (a, b) = if is_same && done_same {
                same_span
            } else {
                s.solid(y).map(|(a, b)| ((a.max(0) as usize).clamp(l, r), (b.max(0) as usize).clamp(l, r))).unwrap_or((l, l))
            };
            same_span = (a, b);
            row_px[a..b].fill(0x00F0_F0F0);
            for (lo, hi) in [(l, a), (b.max(a), r)] {
                if hi > lo {
                    if !(is_same && done_same) {
                        sdf::row(s, Fill::Inside, y, lo as i32, &mut cov[lo..hi]);
                    }
                    for x in lo..hi {
                        let t = (cov[x] * 255.0) as u32;
                        if t > 0 {
                            row_px[x] = math::px::mix(row_px[x], 0x00F0_F0F0, t);
                        }
                    }
                }
            }
            done_same |= is_same;
        }
    };
    let (sw, sh) = (1024usize, 768usize);
    let mut pic = vec![0u32; sw * sh];
    let win = Shape::round_box(100.3, 80.6, 800.0, 600.0, 12.0);
    // (Once first, so neither way pays for the picture's memory being handed over.)
    draw(&win, &mut pic, sw, sh);
    let t = Instant::now();
    for _ in 0..20 {
        draw(&win, &mut pic, sw, sh);
    }
    let ms_box = t.elapsed().as_secs_f64() * 1000.0 / 20.0;
    // (The plain way, for comparison: the same pixels filled, no edges worked out. Where a
    // row starts matters to the processor's stores as much as the edges do: the same start.)
    let t = Instant::now();
    for _ in 0..20 {
        for y in 81..681 {
            pic[y * sw + 101..y * sw + 900].fill(0x00F0_F0F0);
        }
    }
    let ms_fill = t.elapsed().as_secs_f64() * 1000.0 / 20.0;
    let t = Instant::now();
    let mut buf = vec![0.0f32; 920 * 700];
    for _ in 0..5 {
        sdf::shadow_block(math::geom::Box2::new(100.3, 110.6, 800.0, 600.0), 12.0, 14.0, 40, 40, 920, 700, &mut buf);
    }
    let ms_sh = t.elapsed().as_secs_f64() * 1000.0 / 5.0;
    std::hint::black_box((&pic, &buf));
    println!("      an 800 x 600 window's rounded box drawn at a fraction of a pixel: {:.2} ms (its pixels simply filled: {:.2} ms); its soft shadow (sigma 14, 920 x 700) worked out: {:.2} ms; one core of this computer", ms_box, ms_fill, ms_sh);
    check("sdf: quick enough to draw at the screen's own resolution (a window's box with exact edges within 2.5 times a plain fill, its shadow under 7 ms, on one core)", ms_box < 2.5 * ms_fill.max(0.4) && ms_sh < 7.0, (ms_box, ms_fill, ms_sh));
}

/// The water in a basin as its surface, both ways (`math::basin`, the Experiments' pool).
fn basin_checks() {
    use math::basin::Basin;
    let g = 9.81f32;
    // Still water stays still.
    let mut b = Basin::new(128, 72, 0.0125);
    b.fill(0.2);
    for _ in 0..300 {
        b.step(1.0 / 30.0);
    }
    let still = b.h.iter().map(|h| (h - 0.2).abs()).fold(0.0f32, f32::max).max(b.u.iter().chain(b.v.iter()).map(|v| v.abs()).fold(0.0f32, f32::max));
    check("basin: still water stays still", still < 1e-6, still);
    // A dam let go onto a dry floor (the same across the basin), against Ritter's solution.
    let (h0, x0, t_end) = (1.0f32, 10.0f32, 1.0f32);
    let mut b = Basin::new(800, 4, 0.025);
    for j in 0..4 {
        for i in 0..800 {
            b.h[j * 800 + i] = if (i as f32 + 0.5) * 0.025 < x0 { h0 } else { 0.0 };
        }
    }
    let v0 = b.volume();
    let mut lowest = 0.0f32;
    let mut t = 0.0;
    while t < t_end - 1e-6 {
        b.step(1.0 / 120.0);
        t += 1.0 / 120.0;
        lowest = lowest.min(b.h.iter().fold(0.0f32, |a, &h| a.min(h)));
    }
    let c0 = (g * h0).sqrt();
    let ritter = |x: f32| -> f32 {
        let s = (x - x0) / t_end;
        if s <= -c0 { h0 } else if s >= 2.0 * c0 { 0.0 } else { (2.0 * c0 - s).powi(2) / (9.0 * g) }
    };
    let at_dam = b.depth_at(x0, 0.05);
    let mut err = 0.0f32;
    for i in 0..800 {
        let x = (i as f32 + 0.5) * 0.025;
        err += (b.h[800 + i] - ritter(x)).abs();
    }
    let profile = err * 0.025 / (h0 * 3.0 * c0 * t_end);
    let front = (0..800).rev().find(|&i| b.h[800 + i] > 0.01).map(|i| (i as f32 + 0.5) * 0.025).unwrap_or(0.0);
    let want_front = x0 + (2.0 * c0 - 3.0 * (g * 0.01f32).sqrt()) * t_end;
    println!("      a dam 1 m deep let go, after 1 s: {:.4} m deep where it stood (Ritter: {:.4}); the profile within {:.2}% of the lake's depth on average; a centimetre deep {:.2} m out ({:.2})", at_dam, 4.0 / 9.0 * h0, profile * 100.0, front - x0, want_front - x0);
    // (Only the depth where the dam stood is checked: over the dry floor, this way of working
    // the water out, which doesn't keep its momentum, runs well behind Ritter's front; the
    // pool's never dry. `shallow`'s scheme is the one for that.)
    check("basin: a dam let go onto a dry floor: 4/9 of the depth where it stood (to 4%), as Ritter's solution", (at_dam / (4.0 / 9.0 * h0) - 1.0).abs() < 0.04, (at_dam, profile, front));
    check("basin: no water made or lost (to a part in 100,000), none ever below a dry floor", (b.volume() / v0 - 1.0).abs() < 1e-5 && lowest >= 0.0, (b.volume() / v0, lowest));
    // The pool's first sloshing along its length: back and forth in 2L/√(g·h).
    let (len, wid, depth) = (1.6f32, 0.9f32, 0.2f32);
    let mut b = Basin::new(128, 72, len / 128.0);
    for j in 0..72 {
        for i in 0..128 {
            let x = (i as f32 + 0.5) * b.dx;
            b.h[j * 128 + i] = depth + 0.004 * (core::f32::consts::PI * x / len).cos();
        }
    }
    let v0 = b.volume();
    let (mut crossings, mut last, mut first_t, mut last_t) = (0, b.depth_at(0.006, wid / 2.0) - depth, 0.0f32, 0.0f32);
    let dt = 1.0 / 240.0;
    let mut t = 0.0f32;
    while t < 12.0 {
        b.step(dt);
        t += dt;
        let e = b.depth_at(0.006, wid / 2.0) - depth;
        if (e > 0.0) != (last > 0.0) {
            // (The moment it crossed, between the two steps.)
            let at = t - dt * e / (e - last);
            if crossings == 0 {
                first_t = at;
            }
            last_t = at;
            crossings += 1;
        }
        last = e;
    }
    let period = 2.0 * (last_t - first_t) / (crossings - 1) as f32;
    let want = 2.0 * len / (g * depth).sqrt();
    println!("      the pool sloshing end to end: every {:.3} s (2L/√(gh): {:.3} s), {} times across in 12 s", period, want, crossings);
    check("basin: the pool's first slosh in 2L/√(g·h) (to 2%), its water kept", (period / want - 1.0).abs() < 0.02 && (b.volume() / v0 - 1.0).abs() < 1e-5, (period, want));
    // A pebble's rings: as high along x as along y (the same to rounding), and the other way
    // (along the diagonal) close; going out at √(g·h) (measured between two moments: a dent
    // r across starts its ring about r behind).
    let mut b = Basin::new(160, 160, 0.01);
    b.fill(0.2);
    b.splash(0.8, 0.8, 0.04, 0.02);
    let crest = |b: &Basin, dx: f32, dy: f32| -> (f32, f32) {
        // (Where the water's highest going out that way.)
        let (mut best, mut at) = (f32::MIN, 0.0f32);
        for k in 1..700 {
            let r = k as f32 * 0.001;
            let h = b.depth_at(0.8 + dx * r, 0.8 + dy * r);
            if h > best {
                best = h;
                at = r;
            }
        }
        (best - 0.2, at)
    };
    let run = |b: &mut Basin, secs: f32| {
        let mut t = 0.0;
        while t < secs - 1e-6 {
            b.step(1.0 / 240.0);
            t += 1.0 / 240.0;
        }
    };
    let (t1, t2) = (0.2f32, 0.45f32);
    run(&mut b, t1);
    let (_, r1) = crest(&b, 1.0, 0.0);
    run(&mut b, t2 - t1);
    let (ax, rx) = crest(&b, 1.0, 0.0);
    let (ay, ry) = crest(&b, 0.0, 1.0);
    let s = core::f32::consts::FRAC_1_SQRT_2;
    let (ad, rd) = crest(&b, s, s);
    let speed = (rx - r1) / (t2 - t1);
    let want = (g * 0.2f32).sqrt();
    println!("      a pebble's ring after {} s: {:.2} mm high {:.3} m out along x, {:.2} mm {:.3} m along y, {:.2} mm {:.3} m along the diagonal; going out at {:.3} m/s (√(gh): {:.3})", t2, ax * 1000.0, rx, ay * 1000.0, ry, ad * 1000.0, rd, speed, want);
    check("basin: a pebble's rings the same along x and y, within 5% along the diagonal, going out at √(g·h) (to 4%)", (ax - ay).abs() < 1e-6 && rx == ry && (ad / ax - 1.0).abs() < 0.05 && (rd / rx - 1.0).abs() < 0.03 && (speed / want - 1.0).abs() < 0.04, (ax, ay, ad, rx, rd, speed));
}

fn shallow_checks() {
    use math::shallow::{Channel, Spray};
    let g = 9.81f32;
    // Still water stays still, to the last digit.
    let mut c = Channel::new(160, 4.0);
    c.fill(|_| 0.8);
    for _ in 0..300 {
        c.step(1.0 / 30.0);
    }
    let still = c.h.iter().map(|h| (h - 0.8).abs()).fold(0.0f32, f32::max).max(c.q.iter().map(|q| q.abs()).fold(0.0f32, f32::max));
    check("shallow: still water stays still", still < 1e-6, still);
    // A dam let go onto a dry floor, against Ritter's solution (1892), before either end
    // feels it: the depth where the dam stood stays 4/9 of the lake's, the flow there
    // 8/27·h·√(g·h); the profile between is a parabola.
    let (h0, x0, t_end) = (1.0f32, 10.0f32, 1.0f32);
    let mut c = Channel::new(800, 20.0);
    c.fill(|x| if x < x0 { h0 } else { 0.0 });
    let v0 = c.volume();
    let mut t = 0.0;
    while t < t_end - 1e-6 {
        c.step(1.0 / 120.0);
        t += 1.0 / 120.0;
    }
    let c0 = (g * h0).sqrt();
    let ritter = |x: f32| -> f32 {
        let s = (x - x0) / t_end;
        if s <= -c0 { h0 } else if s >= 2.0 * c0 { 0.0 } else { (2.0 * c0 - s).powi(2) / (9.0 * g) }
    };
    let at_dam = c.depth_at(x0);
    let flow = c.q[c.column(x0 - 0.0125)].max(c.q[c.column(x0 + 0.0125)]);
    let want_flow = 8.0 / 27.0 * h0 * c0;
    let (mut err, mut norm) = (0.0f32, 0.0f32);
    for i in 0..c.h.len() {
        let x = (i as f32 + 0.5) * c.dx;
        err += (c.h[i] - ritter(x)).abs();
        norm += ritter(x).min(h0 - ritter(x)).abs().max(0.0);
    }
    let profile = err * c.dx / (h0 * 3.0 * c0 * t_end);
    // The front: where the water is still a centimetre deep (Ritter's tip is thin as paper).
    let front = (0..c.h.len()).rev().find(|&i| c.h[i] > 0.01).map(|i| (i as f32 + 0.5) * c.dx).unwrap_or(0.0);
    let want_front = x0 + (2.0 * c0 - 3.0 * (g * 0.01f32).sqrt()) * t_end;
    let _ = norm;
    println!("      a dam 1 m deep let go, after 1 s: {:.4} m deep where it stood (Ritter: {:.4}), {:.3} m²/s flowing there ({:.3}); the profile within {:.2}% of the lake's depth on average; a centimetre deep {:.2} m out ({:.2})", at_dam, 4.0 / 9.0 * h0, flow, want_flow, profile * 100.0, front - x0, want_front - x0);
    check("shallow: a dam let go onto a dry floor as Ritter's solution: 4/9 of the depth where it stood (to 2%), the flow there (to 3%), the whole profile (to 1% of the depth on average), its front (to 4%)", (at_dam / (4.0 / 9.0 * h0) - 1.0).abs() < 0.02 && (flow / want_flow - 1.0).abs() < 0.03 && profile < 0.01 && ((front - x0) / (want_front - x0) - 1.0).abs() < 0.04, (at_dam, flow, profile, front));
    check("shallow: no water made or lost (to a part in 100,000)", (c.volume() / v0 - 1.0).abs() < 1e-5, c.volume() / v0);
    // A tank's first sloshing: back and forth in 2L/√(g·h).
    let (len, depth) = (4.0f32, 0.5f32);
    let mut c = Channel::new(160, len);
    c.fill(|x| depth + 0.01 * (std::f32::consts::PI * x / len).cos());
    let (mut last, mut crossings, mut t) = (c.h[0] - depth, Vec::new(), 0.0f32);
    while t < 12.0 {
        c.step(1.0 / 240.0);
        t += 1.0 / 240.0;
        let now = c.h[0] - depth;
        if last < 0.0 && now >= 0.0 {
            crossings.push(t - (1.0 / 240.0) * now / (now - last));
        }
        last = now;
    }
    let period = (crossings[crossings.len() - 1] - crossings[0]) / (crossings.len() - 1) as f32;
    let want = 2.0 * len / (g * depth).sqrt();
    // What's left of the wave after three times across and back (the scheme's own damping).
    let left = c.h.iter().map(|h| (h - depth).abs()).fold(0.0f32, f32::max) / 0.01;
    println!("      a 4 m tank half a metre deep sloshes every {:.3} s (2L/√(gh) = {:.3}); after 12 s {:.0}% of the wave is left", period, want, left * 100.0);
    check("shallow: a tank sloshes at 2L/√(g·h) (to 1%), and the wave isn't worn away (over half left after three times across and back)", (period / want - 1.0).abs() < 0.01 && left > 0.5, (period, want, left));
    // A tipped tank: the water comes to rest level (its surface square to gravity).
    let tilt = 0.2f32;
    let mut c = Channel::new(160, 4.0);
    c.fill(|_| 0.6);
    c.gravity = [g * tilt.sin(), g * tilt.cos()];
    c.drag = 0.8;
    for _ in 0..30 * 40 {
        c.step(1.0 / 30.0);
    }
    let slope = (c.h[130] - c.h[30]) / (100.0 * c.dx);
    let moving = c.q.iter().map(|q| q.abs()).fold(0.0f32, f32::max);
    println!("      tipped {:.1} rad, the water settles sloping {:.4} along the tank (tan = {:.4}), still to {:.1e} m²/s", tilt, slope, tilt.tan(), moving);
    check("shallow: in a tipped tank the water comes to rest level (its slope the tilt's tangent to 1%)", (slope / tilt.tan() - 1.0).abs() < 0.01 && moving < 0.01, (slope, moving));
    // Spray: a dam let go in a tank, drops thrown up the far wall and falling back: the water
    // in the columns and in flight is always the same.
    let mut c = Channel::new(160, 4.0);
    c.fill(|x| if x < 1.28 { 1.55 } else { 0.0 });
    c.drag = 0.05;
    c.rough = 0.01;
    let mut spray = Spray::new(0.0012, 500, 7);
    let v0 = c.volume();
    let (mut worst, mut most, mut steps, mut highest) = (0.0f32, 0usize, 0usize, 0.0f32);
    let t0 = Instant::now();
    let frames = 30 * 10;
    for _ in 0..frames {
        steps += c.step(1.0 / 30.0);
        spray.throw(&mut c, 1.0 / 30.0);
        spray.step(&mut c, 1.0 / 30.0);
        worst = worst.max(((c.volume() + spray.volume()) / v0 - 1.0).abs());
        most = most.max(spray.drops.len());
        highest = spray.drops.iter().map(|d| d.p[1]).fold(highest, f32::max);
    }
    let us = t0.elapsed().as_secs_f64() * 1e6 / frames as f64;
    println!("      a dam let go in a 4 m tank, 10 s: up to {} drops in flight, the highest {:.2} m up; water in all the same to {:.1e}; {:.0} µs a frame ({} short steps a frame on average), one core", most, highest, worst, us, steps / frames);
    check("shallow: with spray flying, the water in the columns and in the air together stays the same (to a part in 10,000), and drops do fly", worst < 1e-4 && most > 20 && highest > 1.0, (worst, most, highest));
    check("shallow: a frame's worth of the tank in under a millisecond on one core", us < 1000.0, us);
    // A floor with bumps and a dry hump: the lake on it stays at rest (the floor's push and
    // the water's exactly in balance), to the last few digits.
    let mut c = Channel::new(200, 10.0);
    for i in 0..200 {
        let x = (i as f32 + 0.5) * c.dx;
        // (The hump's top well clear of the water: at the lake's own level it would hold
        // puddles a fraction of a millimetre deep, cut off, that settle into its dips.)
        c.bed[i] = 0.3 * (x * 1.7).sin() + if (x - 6.0).abs() < 0.8 { 1.5 } else { 0.0 } + 0.05 * (x * 9.0).sin();
    }
    c.fill_to(0.9);
    for _ in 0..300 {
        c.step(1.0 / 30.0);
    }
    let rest = (0..200).filter(|&i| c.h[i] > 0.0).map(|i| (c.h[i] + c.bed[i] - 0.9).abs()).fold(0.0f32, f32::max).max(c.q.iter().map(|q| q.abs()).fold(0.0f32, f32::max));
    check("shallow: water at rest over a bumpy floor (and round a dry hump) stays at rest", rest < 1e-5, rest);
    // A solitary wave running up a plane beach (1 in 19.85), against Synolakis's run-up law
    // (1987): R/d = 2.831·√(cot β)·(H/d)^(5/4), which his experiments bore out for waves that
    // don't break.
    let (d, slope, hd) = (1.0f32, 1.0 / 19.85, 0.0185f32);
    let len = 60.0f32;
    let mut c = Channel::new(2400, len);
    let toe = 30.0f32;
    for i in 0..2400 {
        let x = (i as f32 + 0.5) * c.dx;
        c.bed[i] = if x < toe { -d } else { -d + (x - toe) * slope };
    }
    c.fill_to(0.0);
    let hh = hd * d;
    let gamma = (3.0 * hh / (4.0 * d * d * d)).sqrt();
    let x1 = toe - (1.0 / gamma) * (20.0f32).acosh().min(8.0);
    for i in 0..2400 {
        let x = (i as f32 + 0.5) * c.dx;
        if x < toe {
            let eta = hh / ((gamma * (x - x1)).cosh().powi(2));
            c.h[i] = d + eta;
            c.q[i] = eta * (g * d).sqrt() * (1.0 + 0.5 * eta / d);
        }
    }
    let shore = toe + d / slope;
    let mut highest = f32::MIN;
    let mut t = 0.0;
    while t < 25.0 {
        c.step(1.0 / 60.0);
        t += 1.0 / 60.0;
        // (The furthest wet column's water top: as high as the water climbs.)
        if let Some(i) = (0..2400).rev().find(|&i| c.h[i] > 1e-3) {
            highest = highest.max(c.h[i] + c.bed[i]);
        }
    }
    let want = 2.831 * (1.0 / slope).sqrt() * hd.powf(1.25) * d;
    let _ = shore;
    println!("      a solitary wave H/d = {} up a 1:19.85 beach climbs {:.4} m (Synolakis's law: {:.4} m)", hd, highest, want);
    check("shallow: a solitary wave runs up a plane beach as high as Synolakis's run-up law says (to 10%)", (highest / want - 1.0).abs() < 0.10, (highest, want));
}

fn similar_checks() {
    use math::similar::{distance, groups, phash, ALIKE};
    let mut r = math::rand::Rng::new(2026);
    // A made-up photo: soft light and dark patches of a few colours, a horizon, some grain.
    let photo = |r: &mut math::rand::Rng, w: usize, h: usize| -> Vec<u32> {
        let blobs: Vec<(f32, f32, f32, [f32; 3])> = (0..7)
            .map(|_| (r.unit() as f32 * w as f32, r.unit() as f32 * h as f32, (0.08 + 0.25 * r.unit() as f32) * w as f32, [r.unit() as f32 * 255.0, r.unit() as f32 * 255.0, r.unit() as f32 * 255.0]))
            .collect();
        let horizon = (0.3 + 0.4 * r.unit() as f32) * h as f32;
        let sky = [r.unit() as f32 * 120.0 + 100.0, r.unit() as f32 * 120.0 + 100.0, 220.0];
        let ground = [r.unit() as f32 * 120.0, r.unit() as f32 * 100.0 + 40.0, r.unit() as f32 * 60.0];
        let mut px = vec![0u32; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut c = if (y as f32) < horizon { sky } else { ground };
                for &(bx, by, br, col) in &blobs {
                    let d2 = ((x as f32 - bx).powi(2) + (y as f32 - by).powi(2)) / (br * br);
                    let a = (-d2).exp();
                    for k in 0..3 {
                        c[k] = c[k] * (1.0 - a) + col[k] * a;
                    }
                }
                let grain = (r.unit() as f32 - 0.5) * 12.0;
                let v = |f: f32| (f + grain).clamp(0.0, 255.0) as u32;
                px[y * w + x] = 0xFF00_0000 | v(c[0]) << 16 | v(c[1]) << 8 | v(c[2]);
            }
        }
        px
    };
    let map = |px: &[u32], f: &dyn Fn(u32, usize) -> u32| -> Vec<u32> {
        px.iter().enumerate().map(|(i, &p)| (0..3).fold(0xFF00_0000, |acc, k| acc | f((p >> (16 - 8 * k)) & 255, i).min(255) << (16 - 8 * k))).collect()
    };
    let (w, h) = (360usize, 240usize);
    let mut worst_same = 0;
    let mut worst_kind = "";
    let mut photos = Vec::new();
    for _ in 0..12 {
        let a = photo(&mut r, w, h);
        let ha = phash(&a, w, h);
        // Half the size (each pixel the average of four).
        let half: Vec<u32> = (0..h / 2)
            .flat_map(|y| {
                let a = &a;
                (0..w / 2).map(move |x| {
                    let q = [a[2 * y * w + 2 * x], a[2 * y * w + 2 * x + 1], a[(2 * y + 1) * w + 2 * x], a[(2 * y + 1) * w + 2 * x + 1]];
                    (0..3).fold(0xFF00_0000, |acc, k| acc | (q.iter().map(|p| (p >> (16 - 8 * k)) & 255).sum::<u32>() / 4) << (16 - 8 * k))
                })
            })
            .collect();
        // Saved again as a rough JPEG: each 8-by-8 block's cosines rounded to steps of 24.
        let dct = math::dct::Dct8::new();
        let mut jpeg = a.clone();
        for by in (0..h).step_by(8) {
            for bx in (0..w).step_by(8) {
                for k in 0..3 {
                    let sh = 16 - 8 * k;
                    let mut b = [0f32; 64];
                    for j in 0..64 {
                        b[j] = ((a[(by + j / 8) * w + bx + j % 8] >> sh) & 255) as f32;
                    }
                    dct.forward(&mut b);
                    for v in b.iter_mut() {
                        *v = (*v / 24.0).round() * 24.0;
                    }
                    dct.inverse(&mut b);
                    for j in 0..64 {
                        let at = (by + j / 8) * w + bx + j % 8;
                        jpeg[at] = (jpeg[at] & !(255 << sh)) | (b[j].round().clamp(0.0, 255.0) as u32) << sh;
                    }
                }
            }
        }
        let brighter = map(&a, &|v, _| v * 110 / 100);
        let noise: Vec<i32> = {
            let mut nr = math::rand::Rng::new(9);
            (0..a.len()).map(|_| nr.below(13) as i32 - 6).collect()
        };
        let noisy: Vec<u32> = map(&a, &|v, i| (v as i32 + noise[i]).max(0) as u32);
        // A thin border cut off (2% each side), the rest as it was.
        let (cx, cy) = (w / 50, h / 50);
        let cropped: Vec<u32> = (cy..h - cy).flat_map(|y| a[y * w + cx..y * w + w - cx].to_vec()).collect();
        for (kind, d) in [
            ("half the size", distance(ha, phash(&half, w / 2, h / 2))),
            ("saved again as a rough JPEG", distance(ha, phash(&jpeg, w, h))),
            ("10% brighter", distance(ha, phash(&brighter, w, h))),
            ("grainier", distance(ha, phash(&noisy, w, h))),
            ("2% cut off each side", distance(ha, phash(&cropped, w - 2 * cx, h - 2 * cy))),
        ] {
            if d > worst_same {
                worst_same = d;
                worst_kind = kind;
            }
        }
        photos.push(ha);
    }
    let mut closest = 64;
    for i in 0..photos.len() {
        for j in i + 1..photos.len() {
            closest = closest.min(distance(photos[i], photos[j]));
        }
    }
    check(
        &format!("similar: a photo made smaller, re-saved, brighter, grainier or trimmed stays within {} bits ({} at most, {}); different photos at least {} apart", ALIKE, worst_same, worst_kind, closest),
        worst_same <= ALIKE && closest > ALIKE,
        (worst_same, closest),
    );
    // Groups: 0 and 3 are byte-for-byte copies; 1 and 4 look alike; 2 stands alone.
    let exact = [(11, 500), (22, 600), (33, 700), (11, 500), (44, 800)];
    let look = [Some(photos[0]), Some(photos[1]), Some(photos[2]), Some(photos[0] ^ 0xFFFF_FFFF), Some(photos[1] ^ 0b1011)];
    let g = groups(&exact, &look, ALIKE);
    check("similar: copies grouped by their bytes, look-alikes by their hash, the rest left out", g == vec![vec![0, 3], vec![1, 4]], g);
    // Speed: every pair of 10,000 hashes.
    let many: Vec<Option<u64>> = (0..10_000).map(|_| Some(r.next_u64())).collect();
    let ex: Vec<(u64, u64)> = (0..10_000).map(|i| (i as u64, 1)).collect();
    let t = Instant::now();
    let g = groups(&ex, &many, ALIKE);
    check(&format!("similar: every pair of 10,000 photos compared in {:.0} ms", t.elapsed().as_secs_f64() * 1000.0), g.is_empty(), g.len());
}

fn linalg_checks() {
    use math::linalg::{det, fit, inverse, least_squares, line, solve, Lu, Mat};
    let close = |a: &[f64], b: &[f64], tol: f64| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tol * (1.0 + y.abs()));
    // A 3 by 3 with a known inverse and determinant, and one that needs its rows swapped.
    let a = Mat::from_rows(3, 3, vec![2.0, -1.0, 0.0, -1.0, 2.0, -1.0, 0.0, -1.0, 2.0]).unwrap();
    let want: Vec<f64> = [3.0, 2.0, 1.0, 2.0, 4.0, 2.0, 1.0, 2.0, 3.0].iter().map(|v| v / 4.0).collect();
    let swap = Mat::from_rows(2, 2, vec![0.0, 1.0, 1.0, 0.0]).unwrap();
    let ok = det(&a) == Some(4.0) && close(&inverse(&a).unwrap().a, &want, 1e-14) && det(&swap) == Some(-1.0) && inverse(&swap).unwrap() == swap;
    check("linalg: inverse and determinant of exact cases (one needing its rows swapped)", ok, (det(&a), inverse(&a)));
    let flat = Mat::from_rows(3, 3, vec![1.0, 2.0, 3.0, 2.0, 4.0, 6.0, 1.0, 0.0, 1.0]).unwrap();
    check("linalg: a matrix with a row that's twice another has no inverse, determinant 0", inverse(&flat).is_none() && det(&flat) == Some(0.0), det(&flat));
    // Random 8 by 8: A times its inverse is the identity; solving leaves nothing over.
    let mut r = math::rand::Rng::new(31);
    let mut worst: f64 = 0.0;
    for _ in 0..50 {
        let m = Mat::from_rows(8, 8, (0..64).map(|_| r.unit() * 2.0 - 1.0).collect()).unwrap();
        let lu = Lu::new(&m).unwrap();
        let id = m.mul(&lu.inverse().unwrap()).unwrap();
        worst = worst.max(id.a.iter().zip(&Mat::identity(8).a).map(|(x, y)| (x - y).abs()).fold(0.0, f64::max));
        let b: Vec<f64> = (0..8).map(|_| r.unit()).collect();
        let x = solve(&m, &b).unwrap();
        worst = worst.max(m.apply(&x).iter().zip(&b).map(|(x, y)| (x - y).abs()).fold(0.0, f64::max));
    }
    check(&format!("linalg: 50 random 8 by 8 systems solved and inverted (worst error {:.0e})", worst), worst < 1e-10, worst);
    // Least squares keeps precision: a degree-5 polynomial from 60 points between 0 and 10
    // (columns from 1 to 100,000), against the normal equations' squared conditioning.
    let truth = [1.5, -2.0, 0.75, -0.125, 0.01, -0.0003];
    let xs: Vec<f64> = (0..60).map(|i| i as f64 / 6.0).collect();
    let mut v = Mat::zeros(60, 6);
    for (i, &x) in xs.iter().enumerate() {
        for j in 0..6 {
            v.set(i, j, x.powi(j as i32));
        }
    }
    let y: Vec<f64> = xs.iter().map(|&x| truth.iter().enumerate().map(|(j, c)| c * x.powi(j as i32)).sum()).collect();
    let qr = least_squares(&v, &y).unwrap();
    let qr_err = qr.iter().zip(&truth).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
    let vt = v.transpose();
    let normal = solve(&vt.mul(&v).unwrap(), &vt.apply(&y)).unwrap();
    let ne_err = normal.iter().zip(&truth).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
    check(&format!("linalg: a degree-5 polynomial found again from 60 points to {:.0e} (the normal equations: {:.0e})", qr_err, ne_err), qr_err < 1e-9, (qr_err, ne_err));
    // The spreadsheet makers' own examples: SLOPE, INTERCEPT, CORREL, RSQ and LINEST's.
    let (s1, _, r1) = line(&[6.0, 5.0, 11.0, 7.0, 5.0, 4.0, 4.0], &[2.0, 3.0, 9.0, 1.0, 8.0, 7.0, 5.0]).unwrap();
    let (_, b2, _) = line(&[6.0, 5.0, 11.0, 7.0, 5.0], &[2.0, 3.0, 9.0, 1.0, 8.0]).unwrap();
    let (_, _, r3) = line(&[3.0, 2.0, 4.0, 5.0, 6.0], &[9.0, 7.0, 12.0, 15.0, 17.0]).unwrap();
    let (s4, b4, _) = line(&[20.0, 28.0, 31.0, 38.0, 40.0], &[6.0, 7.0, 9.0, 15.0, 21.0]).unwrap();
    let ok = close(&[s1, r1 * r1, b2, r3, b4 + 30.0 * s4], &[0.305556, 0.05795, 0.0483871, 0.997054, 10.607253], 1e-5);
    check("linalg: SLOPE 0.305556, RSQ 0.05795, INTERCEPT 0.0483871, CORREL 0.997054, FORECAST 10.607253 (the examples' answers)", ok, (s1, r1 * r1, b2, r3, b4 + 30.0 * s4));
    let x = Mat::from_rows(
        11,
        4,
        vec![
            2310.0, 2.0, 2.0, 20.0, 2333.0, 2.0, 2.0, 12.0, 2356.0, 3.0, 1.5, 33.0, 2379.0, 3.0, 2.0, 43.0, 2402.0, 2.0, 3.0, 53.0, 2425.0, 4.0, 2.0, 23.0, 2448.0, 2.0, 1.5, 99.0, 2471.0, 2.0, 2.0, 34.0, 2494.0, 3.0, 3.0, 23.0, 2517.0, 4.0, 4.0, 55.0, 2540.0, 2.0, 3.0, 22.0,
        ],
    )
    .unwrap();
    let y = [142000.0, 144000.0, 151000.0, 150000.0, 139000.0, 169000.0, 126000.0, 142900.0, 163000.0, 169000.0, 149000.0];
    let f = fit(&x, &y, true).unwrap();
    let got = [f.coef[0], f.coef[1], f.coef[2], f.coef[3], f.intercept, f.r2, f.se_y, f.f, f.df, f.ss_reg, f.ss_resid, f.se[0], f.se_intercept];
    let want = [27.64138737, 12529.76817, 2553.21066, -234.2371645, 52317.83051, 0.996747993, 970.5784629, 459.7536742, 6.0, 1732393319.0, 5652135.316, 5.429374042, 12237.3616];
    check("linalg: LINEST's office-building example (four x's: every coefficient, R², F, sums of squares, standard errors)", close(&got, &want, 1e-7), got);
}

fn smooth_checks() {
    use math::smooth::{blend, Margin, OneEuro, Rate};
    let mut r = math::rand::Rng::new(77);
    // A finger held still with a pixel or two of jitter (120 readings a second, 2 s): how far
    // the smoothed point wanders against the raw one.
    let mut f = OneEuro::new(1.0, 0.02);
    let (mut raw_path, mut out_path, mut last_raw, mut last_out) = (0.0f32, 0.0f32, (0.0f32, 0.0f32), (0.0f32, 0.0f32));
    for k in 0..240 {
        let p = (100.0 + (r.unit() as f32 - 0.5) * 3.0, 100.0 + (r.unit() as f32 - 0.5) * 3.0);
        let q = f.filter(p.0, p.1, 1.0 / 120.0);
        if k > 0 {
            raw_path += ((p.0 - last_raw.0).powi(2) + (p.1 - last_raw.1).powi(2)).sqrt();
            out_path += ((q.0 - last_out.0).powi(2) + (q.1 - last_out.1).powi(2)).sqrt();
        }
        last_raw = p;
        last_out = q;
    }
    // A quick stroke (1,000 pixels a second): how far behind the finger the point is.
    let mut g = OneEuro::new(1.0, 0.02);
    let mut behind = 0.0f32;
    for k in 0..120 {
        let x = k as f32 * 1000.0 / 120.0;
        let q = g.filter(x, 0.0, 1.0 / 120.0);
        behind = x - q.0;
    }
    let mut plain = OneEuro::new(1.0, 0.0);
    let mut plain_behind = 0.0f32;
    for k in 0..120 {
        let x = k as f32 * 1000.0 / 120.0;
        plain_behind = x - plain.filter(x, 0.0, 1.0 / 120.0).0;
    }
    check(
        &format!("smooth: a still finger's jitter: the point wanders {:.0} pixels in 2 s ({:.0} raw); a quick stroke {:.0} pixels behind (a plain 1 Hz filter: {:.0})", out_path, raw_path, behind, plain_behind),
        out_path * 4.0 < raw_path && behind < 25.0 && plain_behind > 100.0,
        (out_path, raw_path, behind, plain_behind),
    );
    // The margin: wobbling within it moves nothing; a move beyond it loses only the margin.
    let mut m = Margin::new(2.0);
    m.follow(0.0, 0.0);
    let still = (0..100).all(|_| m.follow((r.unit() as f32 - 0.5) * 3.0, (r.unit() as f32 - 0.5) * 3.0) == (0.0, 0.0));
    let moved = m.follow(50.0, 0.0);
    check("smooth: wobbling inside the margin moves nothing; 50 beyond it moves 48", still && (moved.0 - 48.0).abs() < 1e-3, moved);
    // A battery whose draw swings between 8 W and 24 W each minute, 40 Wh left: hours left by
    // the reading of the moment against by the two-minute average.
    let (mut avg, mut lo, mut hi, mut raw_lo, mut raw_hi) = (8.0f64, f64::MAX, 0.0f64, f64::MAX, 0.0f64);
    for minute in 0..60 {
        let w = if minute % 2 == 0 { 8.0 } else { 24.0 };
        for _ in 0..12 {
            avg = blend(avg, w, 5.0, 120.0);
        }
        if minute >= 10 {
            lo = lo.min(40.0 / avg);
            hi = hi.max(40.0 / avg);
            raw_lo = raw_lo.min(40.0 / w);
            raw_hi = raw_hi.max(40.0 / w);
        }
    }
    check(&format!("smooth: a battery drawing 8 W then 24 W in turn: time left {:.1} to {:.1} h (by the moment's rate: {:.1} to {:.1} h)", lo, hi, raw_lo, raw_hi), hi - lo < 1.0 && raw_hi - raw_lo > 3.0, (lo, hi));
    // A copy of 400 files, some big and some small, at a steady 20 MB a second on average:
    // the time left it says, against the time it really took.
    let sizes: Vec<f64> = (0..400).map(|_| if r.below(10) == 0 { 40e6 } else { 0.5e6 + r.unit() * 1e6 }).collect();
    let total: f64 = sizes.iter().sum();
    let mut pace = Rate::new(20.0);
    let (mut t, mut done) = (0.0f64, 0.0f64);
    let mut worst: f64 = 0.0;
    for (i, &sz) in sizes.iter().enumerate() {
        // Each file takes its bytes at 20 MB/s plus 15 ms of its own.
        t += sz / 20e6 + 0.015;
        done += sz;
        pace.add(done, t);
        if i > 40 && i < 360 {
            let rest: f64 = sizes[i + 1..].iter().map(|s| s / 20e6 + 0.015).sum();
            if let Some(eta) = pace.eta(total) {
                worst = worst.max((eta - rest).abs() / rest.max(1.0));
            }
        }
    }
    check(&format!("smooth: a copy of big and small files: \"time left\" within {:.0}% of the truth", worst * 100.0), worst < 0.35, worst);
}

fn fuzzy_checks() {
    use math::fuzzy::{distance, near_all, near_word};
    // The distances people mean: a letter changed, missing, added, or two swapped.
    let cases = [("calender", "calendar", 1), ("exel", "excel", 1), ("jonh", "john", 1), ("wrighter", "writer", 2), ("kitten", "sitting", 3), ("ca", "abc", 3), ("abcdef", "abcdef", 0)];
    let bad: Vec<_> = cases.iter().filter(|(a, b, d)| distance(a, b, 5) != Some(*d)).map(|(a, b, _)| (*a, *b, distance(a, b, 5))).collect();
    check("fuzzy: edit distances with swaps (calender 1, exel 1, jonh 1, wrighter 2, kitten-sitting 3, ca-abc 3 as optimal alignment)", bad.is_empty(), bad);
    // Found: slips in names and words still being typed; not found: short words and others.
    let found = [("calender", "calendar"), ("exel", "spreadsheets excel csv"), ("jonh", "john smith"), ("wrighter", "writer word documents"), ("calan", "calendar"), ("beatels", "the beatles abbey road"), ("encyclopeda", "encyclopedia")];
    let missed = [("cat", "car"), ("dog", "dig"), ("music", "photos"), ("calendar", "clock"), ("xyzw", "writer"), ("calender", "a blender like editor")];
    let ok_found = found.iter().all(|(t, h)| near_word(t, h).is_some());
    let ok_missed = missed.iter().all(|(t, h)| near_word(t, h).is_none());
    check("fuzzy: names with a slip found (calender, exel, Jonh, wrighter, calan..., Beatels, encyclopeda); three letters and other words not", ok_found && ok_missed, (found.iter().map(|(t, h)| near_word(t, h)).collect::<Vec<_>>(), missed.iter().map(|(t, h)| near_word(t, h)).collect::<Vec<_>>()));
    check("fuzzy: every word typed must be near one (\"jonh smiht\" finds John Smith, \"jonh brown\" doesn't)", near_all("john smith", &["jonh", "smiht"]) == Some(2) && near_all("john smith", &["jonh", "brown"]).is_none(), ());
    check("fuzzy: spelled as it sounds: \"fotos\" finds Photos, \"foto album\" a photo album", near_all("photos", &["fotos"]).is_some() && near_all("summer photo album", &["foto", "album"]).is_some(), near_all("photos", &["fotos"]));
    // Speed: a 9-letter word with a slip against 5,000 names of three words each.
    let mut r = math::rand::Rng::new(5);
    let names: Vec<String> = (0..5000)
        .map(|_| {
            (0..3)
                .map(|_| (0..4 + r.below(6)).map(|_| (b'a' + r.below(26) as u8) as char).collect::<String>())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    let t = Instant::now();
    let hits = names.iter().filter(|n| near_all(n, &["holidyas"]).is_some()).count();
    check(&format!("fuzzy: 5,000 names looked through for a word with a slip in {:.1} ms", t.elapsed().as_secs_f64() * 1000.0), t.elapsed().as_secs_f64() < 0.2, hits);
}

fn solve_checks() {
    use math::solve::{brent, seek};
    use math::stats;
    let mut evals = 0;
    let r2 = brent(&mut |x| { evals += 1; x * x - 2.0 }, 0.0, 2.0, 1e-15, 100).unwrap_or(0.0);
    let dottie = seek(&mut |x| x.cos() - x, 0.0, 0.1, 1e-15, 60).unwrap_or(0.0);
    check(&format!("solve: the square root of 2 in {} tries, and where cos x = x (0.739085133215161)", evals), (r2 - 2f64.sqrt()).abs() < 1e-14 && (dottie - 0.739085133215161).abs() < 1e-13 && evals < 15, (r2, dottie, evals));
    check("solve: no crossing between two points of the same sign, none found", brent(&mut |x| x * x + 1.0, -1.0, 1.0, 1e-12, 100).is_none() && seek(&mut |x| x * x + 1.0, 0.0, 0.1, 1e-12, 30).is_none(), ());
    // The bell curve's inverse back where it started, from a billionth to near 1.
    let mut worst: f64 = 0.0;
    for k in 1..2000 {
        let p = libm::pow(10.0, -9.0 + 9.0 * k as f64 / 2000.0) * 0.999_999;
        let z = stats::norm_inv(p).unwrap();
        worst = worst.max((stats::norm_cdf(z) - p).abs() / p);
    }
    let t = stats::t_inv(0.975, 10.0).unwrap();
    check(&format!("stats: NORM.S.INV there and back within {:.0e} of the chance (1e-9 to 1); t at 97.5% with 10 degrees 2.228139", worst), worst < 1e-12 && (t - 2.228_138_851_986_274).abs() < 1e-9, (worst, t));
}

fn aes_checks() {
    use math::aes::{check as fips, set_hardware, Aes};
    check("aes: FIPS-197's examples for 128-, 192- and 256-bit keys, there and back (tables)", fips(false), ());
    let mut r = math::rand::Rng::new(197);
    let mut ok = true;
    for len in [16, 24, 32] {
        let key: Vec<u8> = (0..len).map(|_| r.next_u32() as u8).collect();
        let aes = Aes::new(&key);
        let data: Vec<u8> = (0..16 * 37).map(|_| r.next_u32() as u8).collect();
        let mut many = data.clone();
        aes.encrypt_blocks(&mut many);
        let one: Vec<u8> = data.chunks(16).flat_map(|c| {
            let mut b: [u8; 16] = c.try_into().unwrap();
            aes.encrypt(&mut b);
            b
        }).collect();
        ok &= many == one && many != data;
        aes.decrypt_blocks(&mut many);
        ok &= many == data;
    }
    check("aes: 37 blocks at once the same as one at a time, and back, for random keys of each length", ok, ());
    // The processor's instructions, where this computer has them (the Pi 4 doesn't).
    #[cfg(target_arch = "aarch64")]
    let has = std::arch::is_aarch64_feature_detected!("aes");
    #[cfg(target_arch = "x86_64")]
    let has = std::arch::is_x86_feature_detected!("aes");
    let hw = set_hardware(has);
    let key = [7u8; 16];
    let aes = Aes::new(&key);
    let mut buf = vec![0u8; 16 << 20];
    let t = Instant::now();
    aes.decrypt_blocks(std::hint::black_box(&mut buf));
    let mb = 16.0 * 1.048576 / t.elapsed().as_secs_f64();
    set_hardware(false);
    check(&format!("aes: {} {:.0} MB/s decrypting (AES-128)", if hw { "the processor's instructions" } else if has { "INSTRUCTIONS FAILED; tables" } else { "no AES instructions here; tables" }, mb), !has || hw, mb);
}

/// A made-up photo turned counterclockwise by `deg`: sky over ground (`horizon`), or a wall
/// of upright panels, with grain.
fn leaning(w: usize, h: usize, deg: f32, horizon: bool, seed: u64) -> Vec<u8> {
    let mut r = math::rand::Rng::new(seed);
    let (s, c) = (deg.to_radians().sin(), deg.to_radians().cos());
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let cover = |d: f32| (0.5 + d).clamp(0.0, 1.0);
    (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32 - cx, (i / w) as f32 - cy);
            let (u, v) = (x * c - y * s, x * s + y * c);
            let base = if horizon {
                // Sky above, ground below (a few soft patches on the ground).
                let ground = cover(v);
                200.0 * (1.0 - ground) + (70.0 + 15.0 * (u * 0.05).sin()) * ground
            } else {
                // Panels with edges at fixed places across.
                let edges = [-150.0, -90.0, -20.0, 40.0, 110.0, 170.0];
                let mut val = 90.0;
                for (k, e) in edges.iter().enumerate() {
                    let step = if k % 2 == 0 { 80.0 } else { -60.0 };
                    val += step * cover(u - e);
                }
                val
            };
            (base + (r.unit() as f32 - 0.5) * 20.0).clamp(0.0, 255.0) as u8
        })
        .collect()
}

fn hough_checks() {
    use math::hough::tilt;
    let (w, h) = (480, 320);
    let mut worst: f32 = 0.0;
    let mut seen = Vec::new();
    for (k, &deg) in [-7.3f32, -2.0, 0.4, 3.7, 12.0].iter().enumerate() {
        for horizon in [true, false] {
            let lum = leaning(w, h, deg, horizon, k as u64 + 1);
            match tilt(&lum, w, h, 20.0) {
                Some(t) => {
                    worst = worst.max((t.degrees - deg).abs());
                    seen.push((deg, horizon, t.degrees, t.upright));
                }
                None => {
                    worst = 99.0;
                    seen.push((deg, horizon, f32::NAN, false));
                }
            }
        }
    }
    check(&format!("hough: horizons and upright edges leaning -7.3 to 12 degrees found within {:.2} degrees", worst), worst < 0.15, seen);
    // Nothing straight: grain alone, and soft blobs.
    let mut r = math::rand::Rng::new(9);
    let grain: Vec<u8> = (0..w * h).map(|_| 100 + r.below(40) as u8).collect();
    let blobs: Vec<u8> = (0..w * h).map(|i| {
        let (x, y) = ((i % w) as f32, (i / w) as f32);
        (128.0 + 60.0 * ((x * 0.031).sin() * (y * 0.027).cos())) as u8
    }).collect();
    let none = (tilt(&grain, w, h, 20.0), tilt(&blobs, w, h, 20.0));
    check("hough: grain and soft round shapes have no line to level by", none.0.is_none() && none.1.is_none(), none);
    let t = Instant::now();
    let lum = leaning(w, h, 3.0, true, 77);
    let _ = std::hint::black_box(tilt(&lum, w, h, 20.0));
    check(&format!("hough: a 480 by 320 picture looked through in {:.0} ms", t.elapsed().as_secs_f64() * 1000.0), t.elapsed().as_secs_f64() < 0.5, ());
}

fn typeset_checks() {
    use math::hyphen::points;
    use math::linebreak::{breaks, items, Item};
    let show = |w: &str| {
        let pts = points(w);
        w.chars().enumerate().map(|(k, c)| if pts.contains(&k) { alloc::format!("-{}", c) } else { alloc::format!("{}", c) }).collect::<String>()
    };
    let words = ["hyphenation", "algorithm", "typesetting", "information", "dictionary", "paragraph", "computer", "project", "table", "encyclopedia", "grandmother", "photograph", "beautiful", "remembering"];
    let want = ["hy-phen-ation", "al-go-rithm", "type-set-ting", "in-for-ma-tion", "dic-tio-nary", "para-graph", "com-puter", "project", "ta-ble", "en-cy-clo-pe-dia", "grand-mother", "pho-to-graph", "beau-ti-ful", "re-mem-ber-ing"];
    let got: Vec<String> = words.iter().map(|w| show(w)).collect();
    check("hyphen: TeX's patterns: hy-phen-ation, al-go-rithm, type-set-ting, in-for-ma-tion, project (an exception) and the rest", got.iter().zip(want).all(|(g, w)| g == w), got);
    // Knuth and Plass's own paragraph (the frog king), a letter a unit wide, against filling
    // each line as full as it goes: how far the spaces are stretched or squeezed.
    let text = "In olden times when wishing still helped one, there lived a king whose daughters were all beautiful; and the youngest was so beautiful that the sun itself, which has seen so much, was astonished whenever it shone in her face. Close by the king's castle lay a great dark forest, and under an old lime-tree in the forest was a well, and when the day was very warm, the king's child went out into the forest and sat down by the side of the cool fountain; and when she was bored she took a golden ball, and threw it up on high and caught it; and this ball was her favorite plaything.";
    let ws: Vec<&str> = text.split(' ').collect();
    let measure = |hyph: bool| -> Vec<(f32, Option<f32>, bool)> {
        let mut pieces = Vec::new();
        for w in &ws {
            let core = w.trim_matches(|c: char| !c.is_ascii_alphabetic());
            let pts = if hyph && core.len() == w.len() { points(core) } else { Vec::new() };
            let mut last = 0;
            for &p in &pts {
                pieces.push(((p - last) as f32, Some(1.0), false));
                last = p;
            }
            pieces.push(((w.len() - last) as f32, None, true));
        }
        pieces
    };
    let spread = |its: &[Item], lines: &[math::linebreak::Line]| -> (f32, f32) {
        // The loosest line and the average square stretch (the last line doesn't count).
        let rs: Vec<f32> = lines[..lines.len() - 1].iter().map(|l| l.ratio).collect();
        let _ = its;
        (rs.iter().fold(0.0f32, |m, r| m.max(r.abs())), rs.iter().map(|r| r * r).sum::<f32>() / rs.len() as f32)
    };
    let width = 40.0;
    let plain = items(&measure(false), 1.0);
    let kp = breaks(&plain, &|_| width, 2.0).unwrap();
    // Filling each line in turn, with the same measure of stretch.
    let greedy = {
        let mut lines = Vec::new();
        let (mut w, mut stretch, mut start) = (0.0f32, 0.0f32, true);
        for (i, it) in plain.iter().enumerate() {
            if let Item::Box(bw) = *it {
                let gap = if start { 0.0 } else { 1.0 };
                if w + gap + bw > width {
                    lines.push(math::linebreak::Line { end: i, ratio: (width - w) / stretch.max(1e-6) });
                    w = bw;
                    stretch = 0.0;
                } else {
                    w += gap + bw;
                    if !start {
                        stretch += 0.5;
                    }
                }
                start = false;
            }
        }
        lines.push(math::linebreak::Line { end: plain.len() - 1, ratio: 0.0 });
        lines
    };
    let (kp_max, kp_avg) = spread(&plain, &kp);
    let (gr_max, gr_avg) = spread(&plain, &greedy);
    let hy = items(&measure(true), 1.0);
    let narrow = 24.0;
    let kh = breaks(&hy, &|_| narrow, 2.0).unwrap();
    let kn = breaks(&plain, &|_| narrow, 10.0).unwrap();
    let (_, h_avg) = spread(&hy, &kh);
    let (_, n_avg) = spread(&plain, &kn);
    let hyphens = kh.iter().filter(|l| matches!(hy[l.end], Item::Penalty { flagged: true, w, .. } if w > 0.0)).count();
    check(
        &format!("linebreak: the frog king in lines of 40: loosest line {:.2} (filling each line: {:.2}), mean square stretch {:.2} ({:.2}); in lines of 24, {} hyphens bring the mean square stretch from {:.2} to {:.2}", kp_max, gr_max, kp_avg, gr_avg, hyphens, n_avg, h_avg),
        kp_avg < gr_avg && kp_max <= gr_max && h_avg < n_avg && kp.iter().all(|l| l.ratio >= -1.0),
        (kp.len(), greedy.len()),
    );
}

fn holiday_checks() {
    use holidays::{holiday_in, orthodox_easter, Country::*};
    let cases: &[(holidays::Country, u16, u8, u8, &str)] = &[
        (Us, 2026, 11, 26, "Thanksgiving"),
        (Us, 2026, 5, 25, "Memorial Day"),
        (Gb, 2026, 3, 15, "Mothering Sunday"),
        (Gb, 2026, 4, 6, "Easter Monday"),
        (Gb, 2026, 5, 4, "Early May bank holiday"),
        (Gb, 2026, 5, 25, "Spring bank holiday"),
        (Gb, 2026, 8, 31, "Summer bank holiday"),
        (Gb, 2026, 12, 28, "Boxing Day (day off)"),
        (Gb, 2021, 12, 27, "Christmas Day (day off)"),
        (Gb, 2021, 12, 28, "Boxing Day (day off)"),
        (Gb, 2022, 12, 27, "Christmas Day (day off)"),
        (Gb, 2022, 1, 3, "New Year's Day (day off)"),
        (Ca, 2026, 5, 18, "Victoria Day"),
        (Ca, 2026, 10, 12, "Thanksgiving"),
        (Ca, 2026, 2, 16, "Family Day"),
        (Au, 2026, 1, 26, "Australia Day"),
        (Au, 2026, 6, 8, "King's Birthday"),
        (Au, 2026, 9, 6, "Father's Day"),
        (Nz, 2026, 10, 26, "Labour Day"),
        (Nz, 2026, 6, 1, "King's Birthday"),
        (De, 2026, 5, 14, "Ascension Day and Father's Day"),
        (De, 2026, 5, 25, "Whit Monday"),
        (Fr, 2026, 5, 31, "Mother's Day"),
        (Fr, 2023, 6, 4, "Mother's Day"),
        (Nl, 2025, 4, 26, "King's Day"),
        (Gr, 2026, 2, 23, "Clean Monday"),
        (Gr, 2026, 4, 12, "Easter"),
        (Se, 2026, 6, 19, "Midsummer Eve"),
        (Se, 2026, 10, 31, "All Saints' Day"),
        (Ie, 2026, 2, 2, "St. Brigid's Day"),
        (Ie, 2030, 2, 1, "St. Brigid's Day"),
        (Mx, 2026, 2, 2, "Constitution Day"),
        (Mx, 2026, 11, 16, "Revolution Day"),
    ];
    let bad: Vec<_> = cases.iter().filter(|(c, y, m, d, want)| holiday_in(*c, *y, *m, *d) != Some(*want)).map(|(c, y, m, d, want)| (c, y, m, d, *want, holiday_in(*c, *y, *m, *d))).collect();
    check(&format!("holidays: {} days in 13 countries on their dates (bank holidays, Victoria Day, King's Day, the UK's days off when Christmas falls at a weekend, Orthodox Easter)", cases.len()), bad.is_empty(), bad);
    // Orthodox Easter against its published dates.
    let oe = [(2024, (5, 5)), (2025, (4, 20)), (2026, (4, 12)), (2027, (5, 2)), (2030, (4, 28))];
    check("holidays: Orthodox Easter 2024 to 2030 on its published dates", oe.iter().all(|&(y, d)| orthodox_easter(y) == d), oe.iter().map(|&(y, _)| orthodox_easter(y)).collect::<Vec<_>>());
    // A whole year in each country: never two holidays fighting, no weekday that isn't one.
    let mut per_year = Vec::new();
    for c in [Us, Ca, Mx, Gb, Ie, Fr, De, Nl, Es, It, Pt, Se, Fi, Pl, Gr, Au, Nz] {
        let n = (1..=12u8).map(|m| (1..=31u8).filter(|&d| holiday_in(c, 2026, m, d).is_some() && (m != 2 || d <= 28) && !(matches!(m, 4 | 6 | 9 | 11) && d == 31)).count()).sum::<usize>();
        per_year.push(n);
    }
    check(&format!("holidays: 2026 has {} to {} days marked in each country", per_year.iter().min().unwrap(), per_year.iter().max().unwrap()), per_year.iter().all(|&n| (8..=30).contains(&n)), per_year);
}

fn rigid_checks() {
    use math::rigid::{Body, Joint, Link, World};
    let g = 9.81f64;
    let ground = || Body::rect(40.0, 1.0, 1.0).fixed().at(0.0, -0.5);
    // Falling: 1 s from 10 m high.
    let mut w = World::new([0.0, -g]);
    let ball = w.add(Body::circle(0.25, 1.0).at(0.0, 10.0));
    for _ in 0..60 {
        w.step(1.0 / 60.0);
    }
    let fell = 10.0 - w.bodies[ball].pos[1];
    // Bouncing: dropped from 2 m with a bounce of 0.8, it should come back up to 0.64 x 2.
    let mut w = World::new([0.0, -g]);
    w.add(ground().surface(0.5, 0.8));
    let ball = w.add(Body::circle(0.25, 1.0).at(0.0, 2.25).surface(0.5, 0.8));
    let (mut peak, mut hit) = (0.0f64, false);
    for _ in 0..240 {
        w.step(1.0 / 60.0);
        let y = w.bodies[ball].pos[1] - 0.25;
        if w.bodies[ball].vel[1] > 0.5 {
            hit = true;
        }
        if hit {
            peak = peak.max(y);
        }
        if hit && w.bodies[ball].vel[1] < -0.5 {
            break;
        }
    }
    check(&format!("rigid: a fall of 1 s is {:.3} m (g/2: 4.905); a ball bouncing back by 0.8 rises to {:.2} m of 2 (0.64 x 2 = 1.28)", fell, peak), (fell - 4.905).abs() < 0.05 && (peak - 1.28).abs() < 0.08, (fell, peak));
    // A pendulum: a 2 m rod, swung 5 degrees: its period 2 pi sqrt(L/g) = 2.837 s.
    let mut w = World::new([0.0, -g]);
    let a0 = 5f64.to_radians();
    let bob = w.add(Body::circle(0.1, 1.0).at(2.0 * a0.sin(), 5.0 - 2.0 * a0.cos()));
    w.join(Joint::new(Link::Rod(2.0), bob, [0.0, 0.0], None, [0.0, 5.0]));
    let dt = 1.0 / 240.0;
    let (mut crossings, mut first, mut last, mut prev_x, mut t) = (0, 0.0f64, 0.0f64, w.bodies[bob].pos[0], 0.0f64);
    let mut amp_end = 0.0f64;
    while t < 30.0 {
        w.step(dt);
        t += dt;
        let x = w.bodies[bob].pos[0];
        if prev_x > 0.0 && x <= 0.0 {
            crossings += 1;
            if crossings == 1 {
                first = t;
            }
            last = t;
        }
        if t > 27.0 {
            amp_end = amp_end.max(x.abs());
        }
        prev_x = x;
    }
    let period = (last - first) / (crossings - 1).max(1) as f64;
    let kept = amp_end / (2.0 * a0.sin());
    check(&format!("rigid: a pendulum's period {:.3} s (2.837 by the formula), {:.0}% of its swing kept after 30 s", period, kept * 100.0), (period - 2.837).abs() < 0.03 && kept > 0.9, (period, kept));
    // A box on a 20-degree slope: friction 0.5 holds it (tan 20 = 0.36); with 0.2 it slides
    // with g (sin 20 - 0.2 cos 20) = 1.51 m/s2, 0.755 m in its first second.
    let slope = |mu: f64| -> f64 {
        let th = 20f64.to_radians();
        let mut w = World::new([0.0, -g]);
        w.add(Body::rect(20.0, 1.0, 1.0).fixed().turned(th).surface(mu, 0.0));
        // On the slope's top face, half a box above it.
        let (n, t) = ([-th.sin(), th.cos()], [th.cos(), th.sin()]);
        let at = [n[0] * 1.001 + t[0] * 2.0, n[1] * 1.001 + t[1] * 2.0];
        let b = w.add(Body::rect(1.0, 1.0, 1.0).at(at[0], at[1]).turned(th).surface(mu, 0.0));
        for _ in 0..30 {
            w.step(1.0 / 60.0);
        }
        let start = w.bodies[b].pos;
        for _ in 0..60 {
            w.step(1.0 / 60.0);
        }
        let d = [w.bodies[b].pos[0] - start[0], w.bodies[b].pos[1] - start[1]];
        let v0 = [0.0f64; 2];
        let _ = v0;
        (d[0] * d[0] + d[1] * d[1]).sqrt()
    };
    let held = slope(0.5);
    // (Measured from half a second in: 0.5 s at 1.51 m/s2 already, then a second more.)
    let slid = slope(0.2);
    let want = 1.51 * (1.5f64 * 1.5 - 0.5 * 0.5) / 2.0;
    check(&format!("rigid: on a 20-degree slope, friction 0.5 holds a box ({:.3} m in a second), 0.2 lets it slide {:.2} m (by the formula {:.2})", held, slid, want), held < 0.01 && (slid - want).abs() < 0.08 * want, (held, slid));
    // A tower of 10 boxes and a pyramid of 10 rows: still standing after 10 s, and asleep.
    let stack = |pyramid: bool| -> (f64, usize, usize) {
        let mut w = World::new([0.0, -g]);
        w.add(ground());
        let mut start = Vec::new();
        if pyramid {
            for r in 0..10 {
                for k in 0..10 - r {
                    let x = (k as f64 - (9 - r) as f64 / 2.0) * 1.02;
                    start.push(w.add(Body::rect(1.0, 1.0, 1.0).at(x, 0.5 + r as f64)));
                }
            }
        } else {
            for i in 0..10 {
                start.push(w.add(Body::rect(1.2, 0.6, 1.0).at(0.0, 0.3 + 0.6 * i as f64)));
            }
        }
        let first: Vec<[f64; 2]> = start.iter().map(|&i| w.bodies[i].pos).collect();
        for _ in 0..600 {
            w.step(1.0 / 60.0);
        }
        let drift = start.iter().zip(&first).map(|(&i, p)| {
            let q = w.bodies[i].pos;
            ((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)).sqrt()
        }).fold(0.0f64, f64::max);
        let asleep = start.iter().filter(|&&i| w.bodies[i].asleep).count();
        (drift, asleep, start.len())
    };
    let (td, ta, tn) = stack(false);
    let (pd, pa, pn) = stack(true);
    check(&format!("rigid: after 10 s a tower of 10 boxes has moved {:.1} mm at most ({} of {} asleep), a pyramid of 55 {:.1} mm ({} of {} asleep)", td * 1000.0, ta, tn, pd * 1000.0, pa, pn), td < 0.02 && pd < 0.05 && ta == tn && pa == pn, (td, pd));
    // Two balls meeting head on in empty space, bouncing fully: momentum kept, and the
    // velocities after as for an elastic collision (masses 1 and 2).
    let mut w = World::new([0.0, 0.0]);
    let r2 = (2.0f64).sqrt() * 0.5;
    let a = w.add(Body::circle(0.5, 1.0 / (core::f64::consts::PI * 0.25)).at(-2.0, 0.0).moving([3.0, 0.0], 0.0).surface(0.0, 1.0));
    let b = w.add(Body::circle(r2, 2.0 / (core::f64::consts::PI * r2 * r2)).at(2.0, 0.0).moving([-1.0, 0.0], 0.0).surface(0.0, 1.0));
    let p0 = w.momentum();
    for _ in 0..120 {
        w.step(1.0 / 60.0);
    }
    let p1 = w.momentum();
    let (va, vb) = (w.bodies[a].vel[0], w.bodies[b].vel[0]);
    // 1D elastic: va' = ((m1 - m2) u1 + 2 m2 u2) / (m1 + m2) = (-3 - 4)/3, vb' = (2 m1 u1 + (m2 - m1) u2)/3 = (6 - 1)/3.
    let (wa, wb) = (-7.0 / 3.0, 5.0 / 3.0);
    check(&format!("rigid: balls of 1 and 2 kg meeting at 3 and -1 m/s leave at {:.2} and {:.2} (-2.33 and 1.67), momentum kept to {:.2}%", va, vb, ((p1[0] - p0[0]) / p0[0]).abs() * 100.0), (va - wa).abs() < 0.1 && (vb - wb).abs() < 0.1 && ((p1[0] - p0[0]) / p0[0]).abs() < 0.01, (va, vb));
    // Newton's cradle: the first ball let go, the last swings out and the middle ones stay.
    let mut w = World::new([0.0, -g]);
    let (top, l, r) = (5.0f64, 3.0f64, 0.4f64);
    let mut balls = Vec::new();
    // (2 mm apart, as a real cradle's balls are just apart: each knock goes from one to the
    // next in turn.)
    for i in 0..5 {
        let x = (i as f64 - 2.0) * (2.0 * r + 0.002);
        let (bx, by) = if i == 0 { (x - l * 0.6, top - l * 0.8) } else { (x, top - l) };
        let bb = w.add(Body::circle(r, 1.0).at(bx, by).surface(0.0, 1.0));
        w.join(Joint::new(Link::Rod(l), bb, [0.0, 0.0], None, [x, top]));
        balls.push(bb);
    }
    let mut last_high = 0.0f64;
    let mut middle_moved = 0.0f64;
    let rest: Vec<f64> = balls[1..4].iter().map(|&m| w.bodies[m].pos[0]).collect();
    for k in 0..240 {
        w.step(1.0 / 120.0);
        if k > 60 {
            last_high = last_high.max(w.bodies[balls[4]].pos[1] - (top - l));
            for (j, &m) in balls[1..4].iter().enumerate() {
                middle_moved = middle_moved.max((w.bodies[m].pos[0] - rest[j]).abs());
            }
        }
    }
    let drop = l - l * 0.8;
    check(&format!("rigid: Newton's cradle: the last ball rises {:.2} m of the first's {:.2}, the middle ones move {:.0} mm at most", last_high, drop, middle_moved * 1000.0), last_high > 0.9 * drop && middle_moved < 0.05, (last_high, middle_moved));
    // Dominoes: 20 in a row, the first tipped: all down in 6 s.
    let mut w = World::new([0.0, -g]);
    w.add(ground());
    let mut dom = Vec::new();
    for i in 0..20 {
        let mut d = Body::rect(0.16, 1.2, 1.0).at(i as f64 * 0.6, 0.6);
        if i == 0 {
            d = d.turned(-0.25);
        }
        dom.push(w.add(d));
    }
    for _ in 0..360 {
        w.step(1.0 / 60.0);
    }
    let down = dom.iter().filter(|&&i| w.bodies[i].angle.abs() > 0.6).count();
    check(&format!("rigid: dominoes: {} of 20 down after 6 s", down), down == 20, down);
    // Speed: 200 shapes poured into a box, 16 small steps a step.
    let mut w = World::new([0.0, -g]);
    w.add(Body::rect(12.0, 1.0, 1.0).fixed().at(0.0, -0.5));
    w.add(Body::rect(1.0, 20.0, 1.0).fixed().at(-6.5, 10.0));
    w.add(Body::rect(1.0, 20.0, 1.0).fixed().at(6.5, 10.0));
    let mut rr = math::rand::Rng::new(4);
    for i in 0..200 {
        let x = -4.5 + (i % 10) as f64 + (rr.unit() as f64 - 0.5) * 0.2;
        let y = 1.0 + (i / 10) as f64;
        let b = if i % 2 == 0 { Body::circle(0.3, 1.0) } else { Body::rect(0.6, 0.5, 1.0) };
        w.add(b.at(x, y).turned(rr.unit() as f64));
    }
    let t0 = Instant::now();
    for _ in 0..300 {
        w.step(1.0 / 60.0);
    }
    let ms = t0.elapsed().as_secs_f64() * 1000.0 / 300.0;
    let inside = w.bodies.iter().filter(|b| b.moves() && b.pos[0].abs() < 6.0 && b.pos[1] > -0.1 && b.pos[1] < 20.0).count();
    check(&format!("rigid: 200 shapes poured into a box: {:.1} ms a step of 1/60 s (24 small steps, 2 passes), {} of 200 inside it after 5 s", ms, inside), inside == 200 && ms < 16.0, (ms, inside));
}

fn rigid_more_checks() {
    use math::rigid::{Body, Joint, Link, World};
    let g = 9.81f64;
    // A capsule's mass and inertia against counting (a million random points).
    let cap = Body::capsule(1.0, 0.25, 1.0);
    let mut r = math::rand::Rng::new(11);
    let (mut inside, mut second) = (0u32, 0.0f64);
    let n = 1_000_000;
    for _ in 0..n {
        let p = [(r.unit() - 0.5) * 1.5, (r.unit() - 0.5) * 0.5];
        if cap.contains(p) {
            inside += 1;
            second += p[0] * p[0] + p[1] * p[1];
        }
    }
    let area = inside as f64 / n as f64 * 0.75;
    let inertia = second / n as f64 * 0.75;
    check(&format!("rigid: a capsule's mass {:.4} and inertia {:.5} (counted: {:.4} and {:.5})", cap.mass(), 1.0 / cap.inv_inertia, area, inertia), (cap.mass() - area).abs() < 0.003 && (1.0 / cap.inv_inertia - inertia).abs() < 0.001, ());
    // Three logs stacked between two posts: at rest, each a diameter above the last.
    let mut w = World::new([0.0, -g]);
    w.add(Body::segment([-5.0, 0.0], [5.0, 0.0], 0.0));
    w.add(Body::segment([-1.3, 0.0], [-1.3, 3.0], 0.0));
    w.add(Body::segment([1.3, 0.0], [1.3, 3.0], 0.0));
    let logs: Vec<usize> = (0..3).map(|k| w.add(Body::capsule(2.0, 0.25, 1.0).at(0.0, 0.3 + 0.6 * k as f64))).collect();
    for _ in 0..300 {
        w.step(1.0 / 60.0);
    }
    let ys: Vec<f64> = logs.iter().map(|&i| w.bodies[i].pos[1]).collect();
    let flat = logs.iter().all(|&i| w.bodies[i].angle.abs() < 0.01 && w.bodies[i].asleep);
    check(&format!("rigid: three logs (capsules) stacked on a line come to rest at {:.3}, {:.3}, {:.3} m (0.25, 0.75, 1.25), asleep", ys[0], ys[1], ys[2]), flat && (ys[0] - 0.25).abs() < 0.005 && (ys[1] - 0.75).abs() < 0.01 && (ys[2] - 1.25).abs() < 0.015, ys);
    // A ball against a wall's end: it leaves as off a point (worked out by hand: 4.33, 2.5),
    // within the degree that a small step's 1.7 mm of travel turns the normal.
    let mut w = World::new([0.0, 0.0]);
    w.add(Body::segment([0.0, 0.0], [1.0, 0.0], 0.0).surface(0.0, 1.0));
    let ball = w.add(Body::circle(0.1, 1.0).at(1.05, 1.0).moving([0.0, -5.0], 0.0).surface(0.0, 1.0));
    for _ in 0..60 {
        w.step(1.0 / 120.0);
    }
    let v = w.bodies[ball].vel;
    check(&format!("rigid: a ball glancing off a wall's end leaves at ({:.2}, {:.2}) (off a point: 4.33, 2.50)", v[0], v[1]), (v[0] - 4.33).abs() < 0.1 && (v[1] - 2.5).abs() < 0.1, v);
    // A ball going round inside a ring of 48 walls at 30 m/s for 3 s (14 laps): it never gets
    // out, and keeps its speed (the walls bounce fully).
    let mut w = World::new([0.0, 0.0]);
    let ring = 1.0;
    for k in 0..48 {
        let (a0, a1) = (k as f64 / 48.0 * core::f64::consts::TAU, (k + 1) as f64 / 48.0 * core::f64::consts::TAU);
        w.add(Body::segment([ring * a0.cos(), ring * a0.sin()], [ring * a1.cos(), ring * a1.sin()], 0.0).surface(0.0, 1.0));
    }
    let ball = w.add(Body::circle(0.05, 1.0).at(0.9, 0.0).moving([0.0, 30.0], 0.0).surface(0.0, 1.0));
    let mut furthest = 0.0f64;
    for _ in 0..300 {
        w.step(1.0 / 100.0);
        let p = w.bodies[ball].pos;
        furthest = furthest.max((p[0] * p[0] + p[1] * p[1]).sqrt());
    }
    let sp = w.bodies[ball].vel;
    let sp = (sp[0] * sp[0] + sp[1] * sp[1]).sqrt();
    check(&format!("rigid: a ball at 30 m/s inside a ring of 48 walls for 3 s stays in (furthest {:.3} m of 0.95) at {:.1} m/s", furthest, sp), furthest < 0.951 && (sp - 30.0).abs() < 0.6, (furthest, sp));
    // A flipper (moved by the program) sweeping up at 5 rad/s into a ball at rest 0.6 m out:
    // the ball leaves at (1 + bounce) times the flipper's speed there, the flipper as it was.
    let mut w = World::new([0.0, 0.0]);
    let flip = w.add(Body::segment([0.0, 0.0], [1.0, 0.0], 0.05).kinematic().moving([0.0, 0.0], 5.0).surface(0.0, 0.5));
    let ball = w.add(Body::circle(0.1, 1.0).at(0.6, 0.3).surface(0.0, 0.0));
    let mut hit_speed = 0.0f64;
    for _ in 0..40 {
        w.step(1.0 / 200.0);
        for h in &w.hits {
            hit_speed = hit_speed.max(h.speed);
        }
    }
    let v = w.bodies[ball].vel;
    let out = (v[0] * v[0] + v[1] * v[1]).sqrt();
    // (They meet when the flipper has turned 0.238 rad: the ball is then 0.654 m out along
    // it, where the flipper's side moves at 5 x 0.654 = 3.27 m/s.)
    check(&format!("rigid: a flipper at 5 rad/s sends a resting ball off at {:.2} m/s (1.5 x 3.27 = 4.90), itself still at {:.1} rad/s; the hit reported at {:.2} m/s (3.27)", out, w.bodies[flip].spin, hit_speed), (out - 4.90).abs() < 0.05 && w.bodies[flip].spin == 5.0 && (hit_speed - 3.27).abs() < 0.05, (v, hit_speed));
    // A gate that stops only what comes down: a ball thrown up passes, and lands on it.
    let mut w = World::new([0.0, -g]);
    let mut gate = Body::segment([-1.0, 2.0], [1.0, 2.0], 0.0);
    gate.one_way = Some([0.0, -1.0]);
    w.add(gate);
    w.add(Body::segment([-5.0, 0.0], [5.0, 0.0], 0.0));
    let ball = w.add(Body::circle(0.1, 1.0).at(0.0, 0.5).moving([0.0, 8.0], 0.0));
    let mut top = 0.0f64;
    for _ in 0..300 {
        w.step(1.0 / 100.0);
        top = top.max(w.bodies[ball].pos[1]);
    }
    let rest = w.bodies[ball].pos[1];
    check(&format!("rigid: a ball thrown up through a one-way gate rises to {:.2} m and comes to rest on it at {:.3} m (2.1)", top, rest), top > 3.0 && (rest - 2.1).abs() < 0.005, (top, rest));
    // What a step reports: a 2 kg ball dropped 1.25 m lands at 4.95 m/s; with a bounce of
    // 0.5 the push is m v (1 + 0.5) = 14.9. A sensor reports and doesn't stop; a body
    // switched off does neither.
    let mut w = World::new([0.0, -g]);
    w.add(Body::segment([-5.0, 0.0], [5.0, 0.0], 0.0).surface(0.5, 0.5));
    let sensor = w.add(Body::rect(4.0, 0.2, 1.0).fixed().sensor().at(0.0, 0.8));
    let off = w.add(Body::rect(4.0, 0.2, 1.0).fixed().at(0.0, 0.5));
    w.bodies[off].off = true;
    let rb = (2.0 / core::f64::consts::PI).sqrt() * 0.2;
    let ball = w.add(Body::circle(rb, 2.0 / (core::f64::consts::PI * rb * rb)).at(0.0, 1.25 + rb).surface(0.5, 0.0));
    let (mut landed, mut sensed, mut seen_off) = ((0.0f64, 0.0f64), false, false);
    for _ in 0..80 {
        w.step(1.0 / 100.0);
        for h in &w.hits {
            let other = if h.a == ball { h.b } else { h.a };
            if other == sensor {
                sensed = true;
            } else if other == off {
                seen_off = true;
            } else if h.speed > landed.0 {
                landed = (h.speed, h.push);
            }
        }
    }
    check(&format!("rigid: a 2 kg ball dropped 1.25 m is reported landing at {:.2} m/s with a push of {:.1} (4.95 and 14.9); the sensor on its way reports it, the body switched off doesn't", landed.0, landed.1), (landed.0 - 4.95).abs() < 0.1 && (landed.1 - 14.9).abs() < 0.6 && sensed && !seen_off, (landed, sensed, seen_off));
    // Rolling resistance: a ball of radius 0.25 m rolling at 2 m/s with 1 cm of it stops in
    // v^2 / (2 x roll g / 1.5 r) = 7.65 m.
    let mut w = World::new([0.0, -g]);
    w.add(Body::segment([-5.0, 0.0], [50.0, 0.0], 0.0).surface(0.8, 0.0));
    let ball = w.add(Body::circle(0.25, 1.0).at(0.0, 0.25).moving([2.0, 0.0], -8.0).surface(0.8, 0.0).rolling(0.01));
    for _ in 0..1500 {
        w.step(1.0 / 100.0);
    }
    let x = w.bodies[ball].pos[0];
    check(&format!("rigid: a rolling ball with 1 cm of rolling resistance stops after {:.2} m (7.65 by the formula), asleep", x), (x - 7.65).abs() < 0.3 && w.bodies[ball].asleep, x);
    // A body taken away: the joints that follow it still hold their bodies.
    let mut w = World::new([0.0, -g]);
    let extra = w.add(Body::circle(0.1, 1.0).at(5.0, 5.0));
    let a0 = 5f64.to_radians();
    let bob = w.add(Body::circle(0.1, 1.0).at(2.0 * a0.sin(), 5.0 - 2.0 * a0.cos()));
    w.join(Joint::new(Link::Rod(2.0), bob, [0.0, 0.0], None, [0.0, 5.0]));
    w.remove(extra);
    let mut worst = 0.0f64;
    for _ in 0..300 {
        w.step(1.0 / 100.0);
        let p = w.bodies[0].pos;
        worst = worst.max((((p[0]).powi(2) + (p[1] - 5.0).powi(2)).sqrt() - 2.0).abs());
    }
    check(&format!("rigid: with a body taken away, the pendulum after it keeps its rod ({:.1} mm off at most)", worst * 1000.0), w.bodies.len() == 1 && worst < 0.002, worst);
}

/// Solid things in space (`math::rigid3`): the hulls it builds, the masses it works out, and
/// what its bodies do against the formulas.
fn rigid3_checks() {
    // A ball let go on a slope with friction rolls without slipping: it speeds up at five
    // sevenths of the slope's pull (its turning takes the rest), however fast it gets. (A
    // ball's touching point is found afresh before each pass of the solver; with the point
    // from the small step's start, which turns with the ball, it was held under 700 mm/s.)
    {
        use math::rigid3::{Body, World};
        let along = 1400.0f64;
        let mut w = World::with_unit([0.0, along, -(9810.0f64 * 9810.0 - along * along).sqrt()], 1000.0);
        w.margin = 3.0;
        w.sleeps = false;
        w.substeps = 6;
        w.add(Body::floor([0.0, 0.0, 1.0]).surface(0.3, 0.25));
        let b = w.add(Body::ball(10.0, 7.8).at([0.0, 0.0, 10.0]).surface(0.3, 0.25));
        for _ in 0..800 {
            w.step(0.0025);
        }
        let bd = &w.bodies[b];
        let v = (bd.vel[0].powi(2) + bd.vel[1].powi(2)).sqrt();
        let want = along * 5.0 / 7.0 * 2.0;
        // (The point touching the ground moves at the speed plus the turning times the arm down to it.)
        let slip = (bd.vel[1] + bd.spin[0] * 10.0).abs();
        println!("      a steel ball rolling down an 8-degree slope for 2 s: {:.1} mm/s (rolling without slipping gives {:.1}), slipping {:.2} mm/s", v, want, slip);
        check("rigid3: a ball on a slope rolls without slipping, speeding up at 5/7 of the slope's pull (within 0.5% after 2 s)", (v - want).abs() < want * 0.005 && slip < 1.0, (v, want, slip));
    }
    use math::rigid3::{self as r3, Body, Hull, Joint, Link, Shape, World, V3};
    use std::f64::consts::{PI, TAU};
    let g = 9.81f64;
    let up: V3 = [0.0, 0.0, 1.0];
    let down: V3 = [0.0, 0.0, -g];
    let dt = 1.0 / 60.0;
    let dist = |a: V3, b: V3| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    let len = |a: V3| (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    let dot = |a: V3, b: V3| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mut seed = 0x1234_5678_9ABC_DEF0u64;
    let mut rnd = move || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };

    // ---- hulls
    let count = |h: &Hull| (h.pts.len(), h.faces.len(), h.edges.len());
    let cube = Hull::block([2.0, 2.0, 2.0]);
    let tet = Hull::build(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]).unwrap();
    let cyl_pts: Vec<V3> = (0..32).flat_map(|k| { let a = k as f64 * TAU / 32.0; [[a.cos(), a.sin(), -1.0], [a.cos(), a.sin(), 1.0]] }).collect();
    let cyl = Hull::build(&cyl_pts).unwrap();
    // A box with points inside it, on its faces and along its edges: only its corners stay.
    let mut pts = cube.pts.clone();
    pts.extend([[0.0, 0.0, 0.0], [0.5, 0.2, -0.3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.3, 1.0, 0.4], [-1.0, -1.0, 0.5]]);
    let cube2 = Hull::build(&pts).unwrap();
    // Sixty points on a sphere: all triangles (faces = 2 corners - 4, edges = 3 corners - 6).
    let ball_pts: Vec<V3> = (0..60).map(|_| { let (z, a) = (2.0 * rnd() - 1.0, TAU * rnd()); let r = (1.0 - z * z).sqrt(); [r * a.cos(), r * a.sin(), z] }).collect();
    let rough = Hull::build(&ball_pts).unwrap();
    let flat = Hull::build(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.5, 0.5, 0.0]]);
    let ok = count(&cube) == (8, 6, 12) && count(&tet) == (4, 4, 6) && count(&cyl) == (64, 34, 96) && count(&cube2) == (8, 6, 12) && count(&rough) == (60, 116, 174) && flat.is_none();
    // Every face's corners go anticlockwise seen from outside, and every corner is behind every face.
    let sound = |h: &Hull| {
        (0..h.faces.len()).all(|f| {
            let l = h.corners(f);
            let n = h.faces[f].normal;
            let (a, b, c) = (h.pts[l[0] as usize], h.pts[l[1] as usize], h.pts[l[2] as usize]);
            let (e1, e2) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
            let cr = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
            dot(cr, n) > 0.0 && h.pts.iter().all(|&p| dot(n, p) - h.faces[f].offset < 1e-6)
        })
    };
    check(&format!("rigid3: hulls: a box {:?}, a tetrahedron {:?}, a 32-sided cylinder {:?}, a box with 6 points more {:?}, 60 points on a sphere {:?} (corners, faces, edges); flat points make none", count(&cube), count(&tet), count(&cyl), count(&cube2), count(&rough)), ok && [&cube, &tet, &cyl, &cube2, &rough].iter().all(|h| sound(h)), ());

    // ---- mass
    let brick = Body::block([1.0, 2.0, 3.0], 2.0);
    let bi = brick.inertia();
    let (tv, tc, _) = tet.mass_props();
    // A lopsided hull against counting points inside it (400 000 of them).
    let lop: Vec<V3> = (0..24).map(|_| [3.0 * rnd() + 1.0, 2.0 * rnd() - 0.5, 1.5 * rnd()]).collect();
    let lh = Hull::build(&lop).unwrap();
    let (lv, lc, li) = lh.mass_props();
    let (mut n_in, mut sum, mut sq) = (0u32, [0.0f64; 3], [0.0f64; 3]);
    let total = 400_000;
    let mut inside: Vec<V3> = Vec::new();
    for _ in 0..total {
        let p = [3.0 * rnd() + 1.0, 2.0 * rnd() - 0.5, 1.5 * rnd()];
        if lh.faces.iter().all(|f| dot(f.normal, p) <= f.offset) {
            n_in += 1;
            for k in 0..3 { sum[k] += p[k]; }
            inside.push(p);
        }
    }
    let mv_ = 9.0 * n_in as f64 / total as f64;
    let mc: V3 = core::array::from_fn(|k| sum[k] / n_in as f64);
    for p in &inside {
        let d = [p[0] - mc[0], p[1] - mc[1], p[2] - mc[2]];
        sq[0] += d[1] * d[1] + d[2] * d[2];
        sq[1] += d[0] * d[0] + d[2] * d[2];
        sq[2] += d[0] * d[0] + d[1] * d[1];
    }
    let mi: V3 = core::array::from_fn(|k| sq[k] * 9.0 / total as f64);
    let worst = ((lv - mv_) / mv_).abs().max(dist(lc, mc) / 3.0).max((0..3).map(|k| ((li[k][k] - mi[k]) / mi[k]).abs()).fold(0.0, f64::max));
    check(&format!("rigid3: a 1 x 2 x 3 box of density 2 weighs {:.3} with moments {:.3}, {:.3}, {:.3} (12; 13, 10, 5); a tetrahedron's volume {:.5} (1/6), its middle at {:.3}; a lopsided hull within {:.2}% of counting points", brick.mass(), bi[0][0], bi[1][1], bi[2][2], tv, tc[0], worst * 100.0), (brick.mass() - 12.0).abs() < 1e-9 && (bi[0][0] - 13.0).abs() < 1e-9 && (bi[1][1] - 10.0).abs() < 1e-9 && (bi[2][2] - 5.0).abs() < 1e-9 && bi[0][1].abs() < 1e-9 && (tv - 1.0 / 6.0).abs() < 1e-12 && dist(tc, [0.25; 3]) < 1e-12 && worst < 0.01, (bi, tv, tc, worst));

    // ---- what the 3D Editor's things become
    let uv: Vec<V3> = (1..16).flat_map(|r| (0..32).map(move |s| { let (t, a) = (PI * r as f64 / 16.0, TAU * s as f64 / 32.0); [1.5 * t.sin() * a.cos() + 4.0, 1.5 * t.sin() * a.sin(), 1.5 * t.cos()] })).chain([[4.0, 0.0, 1.5], [4.0, 0.0, -1.5]]).collect();
    let b_uv = Body::solid(&uv, 1.0).unwrap();
    let b_cyl = Body::solid(&cyl_pts, 1.0).unwrap();
    let b_flat = Body::solid(&[[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]], 1.0).unwrap();
    let ring: Vec<V3> = (0..48).flat_map(|i| (0..12).map(move |j| { let (a, b) = (TAU * i as f64 / 48.0, TAU * j as f64 / 12.0); [(1.0 + 0.25 * b.cos()) * a.cos(), (1.0 + 0.25 * b.cos()) * a.sin(), 0.25 * b.sin()] })).collect();
    let t0 = Instant::now();
    let b_ring = Body::solid(&ring, 1.0).unwrap();
    let ring_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let egg: Vec<V3> = uv.iter().map(|p| [p[0] - 4.0, p[1] * 0.5, p[2] * 2.0]).collect();
    let b_egg = Body::solid(&egg, 1.0).unwrap();
    let corners = |b: &Body| match &b.shape { Shape::Hull(h) => h.pts.len(), _ => 0 };
    let is_ball = matches!(b_uv.shape, Shape::Ball(r) if (r - 1.5).abs() < 1e-9);
    let slab_ok = match &b_flat.shape { Shape::Hull(h) => h.pts.len() == 8 && h.faces.len() == 6, _ => false };
    // Its own origin is remembered: put it somewhere, and that's where it says it is.
    let mut moved = Body::solid(&lop, 1.0).unwrap();
    let q = r3::from_euler_xyz([0.3, -0.7, 1.9]);
    moved.put([1.0, 2.0, 3.0], q);
    let (o, _) = moved.frame();
    let was = lop[5];
    let now = moved.world([was[0] + moved.origin[0], was[1] + moved.origin[1], was[2] + moved.origin[2]]);
    let want = { let t = r3::turn(q, was); [t[0] + 1.0, t[1] + 2.0, t[2] + 3.0] };
    check(&format!("rigid3: the 3D Editor's shapes: a UV sphere becomes a ball, a cylinder a hull of {} corners (not a ball), a flat square a slab, an egg a hull of {} corners, a ring (576 points) a hull of {} in {:.1} ms; a body put somewhere says so to {:.0e}", corners(&b_cyl), corners(&b_egg), corners(&b_ring), ring_ms, dist(now, want).max(dist(o, [1.0, 2.0, 3.0]))), is_ball && dist(b_uv.origin, [-4.0, 0.0, 0.0]) < 1e-9 && corners(&b_cyl) == 64 && slab_ok && corners(&b_egg) > 40 && corners(&b_ring) > 40 && corners(&b_ring) <= 134 && dist(now, want) < 1e-9 && dist(o, [1.0, 2.0, 3.0]) < 1e-9, (is_ball, slab_ok));

    // ---- turning: Euler angles there and back, and against the matrices
    let mut worst = 0.0f64;
    for _ in 0..200 {
        let e = [TAU * rnd() - PI, 3.0 * rnd() - 1.5, TAU * rnd() - PI];
        let back = r3::to_euler_xyz(r3::from_euler_xyz(e));
        worst = worst.max(dist(e, back));
        // Rz Ry Rx applied to a vector by hand.
        let v = [0.3, -1.1, 0.7];
        let rx = [v[0], v[1] * e[0].cos() - v[2] * e[0].sin(), v[1] * e[0].sin() + v[2] * e[0].cos()];
        let ry = [rx[0] * e[1].cos() + rx[2] * e[1].sin(), rx[1], -rx[0] * e[1].sin() + rx[2] * e[1].cos()];
        let rz = [ry[0] * e[2].cos() - ry[1] * e[2].sin(), ry[0] * e[2].sin() + ry[1] * e[2].cos(), ry[2]];
        worst = worst.max(dist(rz, r3::turn(r3::from_euler_xyz(e), v)));
    }
    check(&format!("rigid3: turning about x, y, z as the 3D Editor does, there and back and against the matrices: within {:.0e}", worst), worst < 1e-9, worst);

    // ---- falling and bouncing
    let mut w = World::new(down);
    let ball = w.add(Body::ball(0.25, 1.0).at([0.0, 0.0, 10.0]));
    for _ in 0..60 { w.step(dt); }
    let fell = 10.0 - w.bodies[ball].pos[2];
    let mut w = World::new(down);
    w.add(Body::floor(up).surface(0.5, 0.8));
    let ball = w.add(Body::ball(0.25, 1.0).at([0.0, 0.0, 2.25]).surface(0.5, 0.8));
    let (mut peak, mut hit, mut speed) = (0.0f64, false, 0.0f64);
    for _ in 0..240 {
        w.step(dt);
        for h in &w.hits { speed = speed.max(h.speed); }
        let v = w.bodies[ball].vel[2];
        if v > 0.5 { hit = true; }
        if hit { peak = peak.max(w.bodies[ball].pos[2] - 0.25); }
        if hit && v < -0.5 { break; }
    }
    check(&format!("rigid3: a fall of 1 s is {:.3} m (4.905); a ball bouncing back by 0.8 from 2 m rises to {:.2} m (1.28), and is reported to have hit at {:.2} m/s (6.26)", fell, peak, speed), (fell - 4.905).abs() < 0.05 && (peak - 1.28).abs() < 0.08 && (speed - 6.26).abs() < 0.15, (fell, peak, speed));

    // ---- a slope of 20 degrees: friction 0.5 holds a box (tan 20 = 0.36); with 0.2 it
    // slides at g (sin 20 - 0.2 cos 20) = 1.51 m/s2; a ball rolls at 5/7 g sin 20 = 2.40.
    let th = 20f64.to_radians();
    let n: V3 = [th.sin(), 0.0, th.cos()];
    let along: V3 = [th.cos(), 0.0, -th.sin()];
    let slide = |mu: f64, from: usize, to: usize| -> f64 {
        let mut w = World::new(down);
        w.sleeps = false;
        w.add(Body::floor(n).surface(mu, 0.0));
        let at: V3 = core::array::from_fn(|k| n[k] * 0.5);
        let b = w.add(Body::block([1.0, 1.0, 1.0], 1.0).at(at).turned(r3::facing(n)).surface(mu, 0.0));
        let mut start = at;
        for k in 0..to {
            if k == from { start = w.bodies[b].pos; }
            w.step(dt);
        }
        dot([w.bodies[b].pos[0] - start[0], w.bodies[b].pos[1] - start[1], w.bodies[b].pos[2] - start[2]], along)
    };
    // (Held: how far it creeps in ten seconds, never asleep.)
    let (held, slid) = (slide(0.5, 30, 630), slide(0.2, 0, 60));
    let mut w = World::new(down);
    w.add(Body::floor(n).surface(0.6, 0.0));
    let at: V3 = core::array::from_fn(|k| n[k] * 0.25);
    let b = w.add(Body::ball(0.25, 1.0).at(at).surface(0.6, 0.0));
    for _ in 0..60 { w.step(dt); }
    let rolled = dot([w.bodies[b].pos[0] - at[0], w.bodies[b].pos[1] - at[1], w.bodies[b].pos[2] - at[2]], along);
    let (v, spin) = (len(w.bodies[b].vel), len(w.bodies[b].spin));
    check(&format!("rigid3: on a 20-degree slope a box with friction 0.5 creeps {:.4} mm in ten seconds and with 0.2 slides {:.3} m in one (0.755); a ball rolls {:.3} m (1.198) turning at {:.2} rad/s for its {:.2} m/s (v/r: {:.2})", held * 1000.0, slid, rolled, spin, v, v / 0.25), held.abs() < 0.0005 && (slid - 0.755).abs() < 0.03 && (rolled - 1.198).abs() < 0.03 && (spin - v / 0.25).abs() < 0.05 * spin, (held, slid, rolled));

    // ---- sliding to a stop: 3 m/s with friction 0.4 goes v2 / (2 mu g) = 1.147 m.
    let mut w = World::new(down);
    w.add(Body::floor(up).surface(0.4, 0.0));
    let b = w.add(Body::block([1.0, 1.0, 0.4], 1.0).at([0.0, 0.0, 0.2]).moving([3.0, 0.0, 0.0], [0.0; 3]).surface(0.4, 0.0));
    for _ in 0..180 { w.step(dt); }
    let went = w.bodies[b].pos[0];
    check(&format!("rigid3: a box sliding at 3 m/s with friction 0.4 stops after {:.3} m (1.147), flat ({:.2} mm off the floor's height) and asleep", went, (w.bodies[b].pos[2] - 0.2).abs() * 1000.0), (went - 1.147).abs() < 0.04 && (w.bodies[b].pos[2] - 0.2).abs() < 0.001 && w.bodies[b].asleep, went);

    // ---- tumbling free: a 1 x 2 x 3 brick spun about its middle axis flips over and over
    // (the tennis racket theorem), keeping its momentum of turning and its energy; spun
    // about its longest or shortest it stays.
    let tumble = |axis: usize| {
        let mut w = World::new([0.0; 3]);
        let mut spin = [0.02, 0.02, 0.02];
        spin[axis] = 5.0;
        let b = w.add(Body::block([1.0, 2.0, 3.0], 2.0).moving([0.0; 3], spin));
        let (l0, e0) = (w.bodies[b].spin_momentum(), w.energy());
        let (mut flips, mut was, mut least, mut first) = (0, 1.0f64, 1.0f64, 0.0f64);
        for k in 0..1200 {
            w.step(dt);
            let m = w.bodies[b].matrix();
            let ax = [m[0][axis], m[1][axis], m[2][axis]];
            let s = w.bodies[b].spin;
            let along = dot(s, ax) / len(s);
            least = least.min(along);
            if along * was < 0.0 && along.abs() > 0.5 {
                flips += 1;
                was = along;
                if flips == 1 { first = (k + 1) as f64 * dt; }
            }
        }
        let l1 = w.bodies[b].spin_momentum();
        (flips, least, dist(l0, l1) / len(l0), (w.energy() - e0).abs() / e0, first)
    };
    // Euler's equations for the same brick (moments 13, 10, 5), by Runge-Kutta in steps of
    // 0.1 ms: when its spin along the middle axis first turns over, and how often.
    let (ref_first, ref_flips) = {
        let f = |w: V3| -> V3 { [(10.0 - 5.0) / 13.0 * w[1] * w[2], (5.0 - 13.0) / 10.0 * w[2] * w[0], (13.0 - 10.0) / 5.0 * w[0] * w[1]] };
        let mut w: V3 = [0.02, 5.0, 0.02];
        let h = 1e-4;
        let (mut first, mut flips, mut was) = (0.0f64, 0, 1.0f64);
        for k in 0..200_000 {
            let k1 = f(w);
            let k2 = f(core::array::from_fn(|i| w[i] + 0.5 * h * k1[i]));
            let k3 = f(core::array::from_fn(|i| w[i] + 0.5 * h * k2[i]));
            let k4 = f(core::array::from_fn(|i| w[i] + h * k3[i]));
            w = core::array::from_fn(|i| w[i] + h / 6.0 * (k1[i] + 2.0 * k2[i] + 2.0 * k3[i] + k4[i]));
            let along = w[1] / len(w);
            if along * was < 0.0 && along.abs() > 0.5 {
                flips += 1;
                was = along;
                if flips == 1 { first = (k + 1) as f64 * h; }
            }
        }
        (first, flips)
    };
    let (mid, long, short) = (tumble(1), tumble(0), tumble(2));
    check(&format!("rigid3: a brick spun about its middle axis flips {} times in 20 s, first after {:.2} s (Euler's equations: {} times, first after {:.2} s); about the others it stays (never under {:.3} and {:.3} of its spin along them); momentum of turning kept to {:.0e}, energy to {:.3}%", mid.0, mid.4, ref_flips, ref_first, long.1, short.1, mid.2.max(long.2).max(short.2), mid.3.max(long.3).max(short.3) * 100.0), mid.0 == ref_flips && (mid.4 - ref_first).abs() < 0.05 && long.0 == 0 && short.0 == 0 && long.1 > 0.99 && short.1 > 0.99 && mid.2.max(long.2).max(short.2) < 1e-9 && mid.3.max(long.3).max(short.3) < 0.002, (mid, long, short));

    // ---- a box dropped askew lands flat and falls asleep
    let mut w = World::new(down);
    w.add(Body::floor(up));
    let b = w.add(Body::block([1.0, 1.0, 1.0], 1.0).at([0.0, 0.0, 3.0]).turned(r3::about([1.0, 1.0, 0.2], 0.6)));
    let mut steps = 0;
    while steps < 600 && !w.bodies[b].asleep { w.step(dt); steps += 1; }
    let m = w.bodies[b].matrix();
    let level = (0..3).map(|k| m[2][k].abs()).fold(0.0, f64::max);
    check(&format!("rigid3: a box dropped askew from 3 m lies flat ({:.2} mm from resting height, {:.3} degrees from level) and is asleep after {:.1} s", (w.bodies[b].pos[2] - 0.5).abs() * 1000.0, level.min(1.0).acos().to_degrees(), steps as f64 * dt), w.bodies[b].asleep && (w.bodies[b].pos[2] - 0.5).abs() < 0.001 && level > 0.99999, (w.bodies[b].pos, level));

    // ---- a tower of 8 boxes, and a pyramid of 30 (16, 9, 4, 1): they stand, and sleep
    let mut w = World::new(down);
    w.add(Body::floor(up));
    let tower: Vec<usize> = (0..8).map(|k| w.add(Body::block([1.0, 1.0, 1.0], 1.0).at([0.0, 0.0, 0.5 + k as f64 * 1.001]))).collect();
    for _ in 0..600 { w.step(dt); }
    let lean = tower.iter().map(|&i| (w.bodies[i].pos[0].powi(2) + w.bodies[i].pos[1].powi(2)).sqrt()).fold(0.0, f64::max);
    let sunk = (w.bodies[tower[7]].pos[2] - 7.5).abs();
    let tower_asleep = tower.iter().all(|&i| w.bodies[i].asleep);
    let mut w = World::new(down);
    w.add(Body::floor(up));
    let mut pyr: Vec<(usize, V3)> = Vec::new();
    for layer in 0..4 {
        let side = 4 - layer;
        for i in 0..side {
            for j in 0..side {
                let at = [(i as f64 - (side - 1) as f64 / 2.0) * 1.05, (j as f64 - (side - 1) as f64 / 2.0) * 1.05, 0.5 + layer as f64 * 1.0005];
                pyr.push((w.add(Body::block([1.0, 1.0, 1.0], 1.0).at(at)), at));
            }
        }
    }
    let t0 = Instant::now();
    let mut awake_steps = 0;
    for _ in 0..600 {
        w.step(dt);
        if w.stats.awake > 0 { awake_steps += 1; }
    }
    let pyr_ms = t0.elapsed().as_secs_f64() * 1000.0 / awake_steps.max(1) as f64;
    let moved = pyr.iter().map(|&(i, at)| dist(w.bodies[i].pos, [at[0], at[1], at[2] - (at[2] - 0.5) * 0.0005 / 1.0005])).fold(0.0, f64::max);
    let pyr_asleep = pyr.iter().all(|&(i, _)| w.bodies[i].asleep);
    check(&format!("rigid3: a tower of 8 boxes stands 10 s (leaning {:.2} mm, its top {:.2} mm from where it should be) and sleeps; a pyramid of 30 moves {:.2} mm at most and sleeps ({:.2} ms a step while awake)", lean * 1000.0, sunk * 1000.0, moved * 1000.0, pyr_ms), lean < 0.005 && sunk < 0.005 && tower_asleep && moved < 0.01 && pyr_asleep, (lean, sunk, moved, tower_asleep, pyr_asleep));

    // ---- collisions: two balls head on, all bounce: a 1 kg ball at 2 m/s into a 3 kg ball at
    // rest leaves at -1 and 1; two boxes face to face with no bounce go on together.
    let mut w = World::new([0.0; 3]);
    let r1 = (3.0 / (4.0 * PI)).cbrt() * 0.5;
    let a = w.add(Body::ball(r1, 8.0).at([-2.0, 0.0, 0.0]).moving([2.0, 0.0, 0.0], [0.0; 3]).surface(0.0, 1.0));
    let b = w.add(Body::ball(r1, 24.0).at([0.0, 0.0, 0.0]).surface(0.0, 1.0));
    for _ in 0..120 { w.step(dt); }
    let (va, vb) = (w.bodies[a].vel[0], w.bodies[b].vel[0]);
    let mut w = World::new([0.0; 3]);
    let a = w.add(Body::block([1.0, 1.0, 1.0], 1.0).at([-2.0, 0.0, 0.0]).moving([2.0, 0.0, 0.0], [0.0; 3]).surface(0.0, 0.0));
    let b = w.add(Body::block([1.0, 1.0, 1.0], 1.0).at([0.0, 0.0, 0.0]).surface(0.0, 0.0));
    let p0 = w.momentum();
    for _ in 0..120 { w.step(dt); }
    let p1 = w.momentum();
    let (ba, bb) = (w.bodies[a].vel[0], w.bodies[b].vel[0]);
    check(&format!("rigid3: a 1 kg ball at 2 m/s into a 3 kg ball: they leave at {:.3} and {:.3} m/s (-1 and 1); a box into a box with no bounce: both go on at {:.3} and {:.3} (1 and 1), momentum kept to {:.0e}", va, vb, ba, bb, dist(p0, p1)), (va + 1.0).abs() < 0.02 && (vb - 1.0).abs() < 0.02 && (ba - 1.0).abs() < 0.01 && (bb - 1.0).abs() < 0.01 && dist(p0, p1) < 1e-9, (va, vb, ba, bb));

    // ---- a ball against a box's edge and corner: pushed away along the line from the
    // nearest point of the box.
    let poke = |at: V3| -> V3 {
        let mut w = World::new([0.0; 3]);
        w.add(Body::block([2.0, 2.0, 2.0], 1.0).fixed());
        let b = w.add(Body::ball(0.5, 1.0).at(at).moving([-at[0] + at[0].signum(), -at[1] + at[1].signum() * (at[1].abs() > 1.0) as u8 as f64, -at[2] + at[2].signum()], [0.0; 3]).surface(0.0, 1.0));
        for _ in 0..90 { w.step(dt); }
        let v = w.bodies[b].vel;
        let l = len(v);
        [v[0] / l, v[1] / l, v[2] / l]
    };
    let e = poke([2.0, 0.0, 2.0]);
    let c = poke([2.0, 2.0, 2.0]);
    let s2 = 0.5f64.sqrt();
    let s3 = (1.0f64 / 3.0).sqrt();
    check(&format!("rigid3: a ball thrown at a box's edge comes back along ({:.3}, {:.3}, {:.3}) and at its corner along ({:.3}, {:.3}, {:.3}): straight out from them", e[0], e[1], e[2], c[0], c[1], c[2]), dist(e, [s2, 0.0, s2]) < 0.01 && dist(c, [s3, s3, s3]) < 0.01, (e, c));

    // ---- a pendulum on a rod (2 m: 2.837 s), swinging in space
    let mut w = World::new(down);
    let a0 = 5f64.to_radians();
    let bob = w.add(Body::ball(0.1, 1.0).at([2.0 * a0.sin() * 0.6, 2.0 * a0.sin() * 0.8, 5.0 - 2.0 * a0.cos()]));
    w.join(Joint::new(Link::Rod(2.0), bob, [0.0; 3], None, [0.0, 0.0, 5.0]));
    let h = 1.0 / 240.0;
    let (mut crossings, mut first, mut last, mut prev, mut t) = (0, 0.0f64, 0.0f64, w.bodies[bob].pos[0], 0.0f64);
    while t < 30.0 {
        w.step(h);
        t += h;
        let x = w.bodies[bob].pos[0];
        if prev > 0.0 && x <= 0.0 {
            crossings += 1;
            if crossings == 1 { first = t; }
            last = t;
        }
        prev = x;
    }
    let period = (last - first) / (crossings - 1).max(1) as f64;
    check(&format!("rigid3: a pendulum's period {:.3} s (2.837)", period), (period - 2.837).abs() < 0.03, period);

    // ---- a lift (moved by the program) carries a box up 1 m in a second
    let mut w = World::new(down);
    let lift = w.add(Body::block([2.0, 2.0, 0.2], 1.0).kinematic().at([0.0, 0.0, 0.0]).moving([0.0, 0.0, 1.0], [0.0; 3]));
    let b = w.add(Body::block([1.0, 1.0, 1.0], 1.0).at([0.0, 0.0, 0.6]));
    for _ in 0..60 { w.step(dt); }
    let rose = w.bodies[b].pos[2] - 0.6;
    w.bodies[lift].vel = [0.0; 3];
    check(&format!("rigid3: a lift going up at 1 m/s carries a box up {:.3} m in a second (1)", rose), (rose - 1.0).abs() < 0.01 && (w.bodies[lift].pos[2] - 1.0).abs() < 1e-9, rose);

    // ---- a cylinder: on its end it stands; on its side on a slope of 5 degrees it rolls
    let mut w = World::new(down);
    w.add(Body::floor(up));
    let stand = w.add(Body::solid(&cyl_pts, 1.0).unwrap().at([0.0, 0.0, 1.0]));
    for _ in 0..300 { w.step(dt); }
    let stood = dist(w.bodies[stand].pos, [0.0, 0.0, 1.0]);
    let stand_asleep = w.bodies[stand].asleep;
    // (Its sides are flats 11.25 degrees apart: on a slope under half that it stays put, on a
    // steeper one it rolls, slower than a smooth cylinder's 2/3 g sin a, losing a little
    // at each flat.)
    let roll = |deg: f64| -> f64 {
        let th = deg.to_radians();
        let n: V3 = [th.sin(), 0.0, th.cos()];
        let mut w = World::new(down);
        w.sleeps = false;
        w.add(Body::floor(n));
        let apothem = (PI / 32.0).cos();
        let at: V3 = core::array::from_fn(|k| n[k] * apothem);
        // Lying along y, a flat on the slope.
        let turn = r3::q_mul(r3::facing(n), r3::q_mul(r3::about([1.0, 0.0, 0.0], PI / 2.0), r3::about([0.0, 0.0, 1.0], PI / 32.0)));
        let c = w.add(Body::solid(&cyl_pts, 1.0).unwrap().at(at).turned(turn));
        for _ in 0..180 { w.step(dt); }
        let p = w.bodies[c].pos;
        (p[0] - at[0]) * th.cos() - (p[2] - at[2]) * th.sin()
    };
    let (stays, rolls) = (roll(4.0), roll(15.0));
    let smooth = 0.5 * (2.0 / 3.0) * g * 15f64.to_radians().sin() * 9.0;
    check(&format!("rigid3: a 32-sided cylinder stands on its end ({:.2} mm moved, asleep); on its side it stays on a 4-degree slope ({:.2} mm in 3 s) and rolls {:.2} m down a 15-degree one (a smooth one would: {:.2})", stood * 1000.0, stays * 1000.0, rolls, smooth), stood < 0.002 && stand_asleep && stays.abs() < 0.005 && rolls > 0.6 * smooth && rolls < 1.02 * smooth, (stood, stays, rolls));

    // ---- dominoes: twelve in a row; the first is pushed and the last falls
    let mut w = World::new(down);
    w.add(Body::floor(up));
    let row: Vec<usize> = (0..12).map(|k| w.add(Body::block([0.12, 0.5, 1.0], 1.0).at([k as f64 * 0.5, 0.0, 0.5]).surface(0.5, 0.0))).collect();
    for _ in 0..30 { w.step(dt); }
    let slept_first = row.iter().filter(|&&i| w.bodies[i].asleep).count();
    w.bodies[row[0]].spin = [0.0, 2.5, 0.0];
    w.bodies[row[0]].vel = [1.25, 0.0, 0.0];
    w.wake(row[0]);
    for _ in 0..480 { w.step(dt); }
    let fallen = row.iter().filter(|&&i| w.bodies[i].matrix()[2][2] < 0.6).count();
    check(&format!("rigid3: twelve dominoes: {} fall after the first is pushed ({} were asleep before it)", fallen, slept_first), fallen == 12, fallen);

    // ---- 150 things poured into a tray (the last from 17 m up, landing at 18 m/s): none gets
    // out or under, and they come to rest. And 60 started inside each other: they come
    // apart no faster than they're allowed, instead of being shot out.
    let hex: Vec<V3> = (0..6).flat_map(|k| { let a = k as f64 * TAU / 6.0; [[0.3 * a.cos(), 0.3 * a.sin(), -0.25], [0.3 * a.cos(), 0.3 * a.sin(), 0.25]] }).collect();
    let wedge: Vec<V3> = vec![[-0.3, -0.3, -0.2], [0.3, -0.3, -0.2], [0.3, 0.3, -0.2], [-0.3, 0.3, -0.2], [0.0, 0.0, 0.4]];
    let mut pour = |count: usize, crowded: bool| {
        let mut w = World::new(down);
        w.add(Body::floor(up));
        for (x, y, sx, sy) in [(-3.1, 0.0, 0.2, 6.4), (3.1, 0.0, 0.2, 6.4), (0.0, -3.1, 6.4, 0.2), (0.0, 3.1, 6.4, 0.2)] {
            w.add(Body::block([sx, sy, 60.0], 1.0).fixed().at([x, y, 30.0]));
        }
        let mut things = Vec::new();
        for k in 0..count {
            let at = if crowded { [2.0 * rnd() - 1.0, 2.0 * rnd() - 1.0, 0.5 + 1.5 * rnd()] } else { [(k % 3) as f64 * 1.4 - 1.4 + 0.4 * rnd() - 0.2, (k / 3 % 3) as f64 * 1.4 - 1.4 + 0.4 * rnd() - 0.2, 1.0 + (k / 9) as f64] };
            let turn = r3::about([rnd() - 0.5, rnd() - 0.5, rnd() - 0.5], TAU * rnd());
            let b = match k % 4 {
                0 => Body::block([0.5, 0.5, 0.5], 1.0),
                1 => Body::ball(0.28, 1.0).rolling(0.01),
                2 => Body::solid(&hex, 1.0).unwrap(),
                _ => Body::solid(&wedge, 1.0).unwrap(),
            };
            things.push(w.add(b.at(at).turned(turn)));
        }
        let t0 = Instant::now();
        let (mut steps, mut most_contacts, mut fastest) = (0, 0, 0.0f64);
        while steps < 1500 {
            w.step(dt);
            steps += 1;
            most_contacts = most_contacts.max(w.stats.contacts);
            if steps <= 30 {
                fastest = things.iter().map(|&i| len(w.bodies[i].vel)).fold(fastest, f64::max);
            }
            if steps > 300 && w.stats.awake == 0 { break; }
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0 / steps as f64;
        let out = things.iter().filter(|&&i| { let p = w.bodies[i].pos; p[2] < 0.05 || p[0].abs() > 3.0 || p[1].abs() > 3.0 || !p[2].is_finite() }).count();
        let top = things.iter().map(|&i| w.bodies[i].pos[2]).fold(0.0, f64::max);
        (out, top, w.stats.awake, steps as f64 * dt, most_contacts, ms, fastest)
    };
    let p = pour(150, false);
    let c = pour(60, true);
    check(&format!("rigid3: 150 boxes, balls, prisms and pyramids poured into a tray: {} out of it, the heap {:.2} m high, {} still awake after {:.0} s; up to {} contacts, {:.1} ms a step. 60 started inside each other: {} out, the fastest in the first half second {:.1} m/s, {} awake after {:.0} s", p.0, p.1, p.2, p.3, p.4, p.5, c.0, c.6, c.2, c.3), p.0 == 0 && p.1 < 3.0 && p.2 == 0 && c.0 == 0 && c.6 < 8.0 && c.2 == 0, (p, c));
}

/// The laws anything that moves must keep (`math::laws`), asked of the solid bodies in
/// space: nothing from nothing, nothing gained, rest stays rest, and the same thing
/// happening wherever the scene stands, whichever way it faces, in whatever order its
/// bodies are listed and in whatever units it's measured.
fn laws_checks() {
    use math::laws::{self, Watch};
    use math::rigid3::{self as r3, Body, World, V3};
    use std::f64::consts::TAU;
    let dt = 1.0 / 60.0;
    let dist = |a: V3, b: V3| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    let mut seed = 0x0DDB_A11C_0FFE_E123u64;
    let mut rnd = move || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let hex: Vec<V3> = (0..6).flat_map(|k| { let a = k as f64 * TAU / 6.0; [[0.3 * a.cos(), 0.3 * a.sin(), -0.25], [0.3 * a.cos(), 0.3 * a.sin(), 0.25]] }).collect();

    // ---- nothing from nothing: 16 boxes, balls and prisms thrown at each other with nothing
    // outside pushing. Momentum and turning's momentum are kept; bouncing perfectly without
    // friction, so is the energy (as near as bounces worked out a step at a time allow), and
    // with friction and duller bounces it only goes down.
    let mut closed = |friction: f64, bounce: f64| {
        let mut w = World::new([0.0; 3]);
        w.sleeps = false;
        for k in 0..16 {
            let at = [(k % 4) as f64 * 1.6 - 2.4 + 0.3 * rnd(), (k / 4) as f64 * 1.6 - 2.4 + 0.3 * rnd(), 2.0 * rnd() - 1.0];
            let vel = [-at[0] * 0.9 + rnd() - 0.5, -at[1] * 0.9 + rnd() - 0.5, -at[2] * 0.9 + rnd() - 0.5];
            let b = match k % 3 {
                0 => Body::block([0.6, 0.5, 0.4], 1.0),
                1 => Body::ball(0.3, 1.0),
                _ => Body::solid(&hex, 1.0).unwrap(),
            };
            w.add(b.at(at).turned(r3::about([rnd() - 0.5, rnd() - 0.5, rnd() - 0.5], TAU * rnd())).moving(vel, [2.0 * rnd() - 1.0, 2.0 * rnd() - 1.0, 2.0 * rnd() - 1.0]).surface(friction, bounce));
        }
        let mut watch = Watch::new();
        watch.see(w.tally());
        let scale = w.bodies.iter().map(|b| b.mass() * 2.0).sum::<f64>();
        let mut hits = 0;
        for _ in 0..360 {
            w.step(dt);
            hits += w.hits.len();
            watch.see(w.tally());
        }
        (watch.momentum_drift(scale), watch.turning_drift(scale), watch.energy_kept(), watch.worst_gain, hits, w.stats.braked)
    };
    let perfect = closed(0.0, 1.0);
    let dull = closed(0.5, 0.3);
    check(&format!("laws: 16 solids thrown together with nothing outside pushing, 6 s: bouncing perfectly ({} meetings) momentum kept to {:.0e}, turning's to {:.0e}, {:.1}% of the energy left, never a gain over {:.0e}; with friction and duller bounces ({} meetings) momentum to {:.0e}, turning's to {:.0e}, {:.0}% of the energy left, no gain over {:.0e}, and the brake never acted (bouncing perfectly it acted {} times, on gains of under a thousandth, and took nothing from either momentum)", perfect.4, perfect.0, perfect.1, perfect.2 * 100.0, perfect.3, dull.4, dull.0, dull.1, dull.2 * 100.0, dull.3, perfect.5), perfect.0 < 1e-9 && dull.0 < 1e-9 && perfect.1 < 1e-9 && dull.1 < 1e-9 && perfect.2 > 0.9 && perfect.2 < 1.0005 && dull.2 < 1.0 && perfect.3 < 2e-3 && dull.3 < 1e-4 && perfect.5 <= 8 && dull.5 == 0 && perfect.4 > 10, (perfect, dull));

    // ---- nothing gained: 150 shapes poured into a tray (the last land at 18 m/s): from one
    // step to the next the energy (of motion and of height together) never rises.
    let wedge: Vec<V3> = vec![[-0.3, -0.3, -0.2], [0.3, -0.3, -0.2], [0.3, 0.3, -0.2], [-0.3, 0.3, -0.2], [0.0, 0.0, 0.4]];
    let mut w = World::new([0.0, 0.0, -9.81]);
    w.sleeps = false;
    w.add(Body::floor([0.0, 0.0, 1.0]));
    for (x, y, sx, sy) in [(-3.1, 0.0, 0.2, 6.4), (3.1, 0.0, 0.2, 6.4), (0.0, -3.1, 6.4, 0.2), (0.0, 3.1, 6.4, 0.2)] {
        w.add(Body::block([sx, sy, 60.0], 1.0).fixed().at([x, y, 30.0]));
    }
    for k in 0..150 {
        let at = [(k % 3) as f64 * 1.4 - 1.4 + 0.4 * rnd() - 0.2, (k / 3 % 3) as f64 * 1.4 - 1.4 + 0.4 * rnd() - 0.2, 1.0 + (k / 9) as f64];
        let b = match k % 4 {
            0 => Body::block([0.5, 0.5, 0.5], 1.0),
            1 => Body::ball(0.28, 1.0).rolling(0.01),
            2 => Body::solid(&hex, 1.0).unwrap(),
            _ => Body::solid(&wedge, 1.0).unwrap(),
        };
        w.add(b.at(at).turned(r3::about([rnd() - 0.5, rnd() - 0.5, rnd() - 0.5], TAU * rnd())));
    }
    let mut watch = Watch::new();
    watch.see(w.tally());
    for _ in 0..480 {
        w.step(dt);
        watch.see(w.tally());
    }
    check(&format!("laws: 150 shapes poured from up to 17 m, 8 s: the most the energy rose in one step was {:.1e} of what there was to gain from; {:.1}% of it is left (the rest went in rubbing and landing); the brake never acted", watch.worst_gain, watch.energy_kept() * 100.0), watch.worst_gain < 1e-3 && w.stats.braked == 0, (watch.worst_gain, w.stats.braked, w.stats.shed));

    // ---- the same wherever, whichever way, in whatever order and units. Four small scenes
    // side by side whose ends don't hang on a hair (a tumbling pile's do: there the least
    // difference in rounding grows to metres, whatever is done): a box dropped askew, a
    // ball rolled into a resting box, a box set down on another, a box sliding to a stop.
    // Then the same moved 40 m one way and 70 another, turned a radian about the upright,
    // measured in millimetres, listed backwards, and stepped twice as finely. Each time
    // every body should end where it did (moved, turned or measured likewise).
    #[derive(Clone, Copy)]
    struct Thing { ball: bool, at: V3, turn: [f64; 4], vel: V3 }
    let lie = r3::LEVEL;
    let things = [
        Thing { ball: false, at: [-6.0, 0.0, 1.5], turn: r3::about([1.0, 0.4, 0.2], 0.5), vel: [0.0; 3] },
        Thing { ball: true, at: [-2.5, 0.0, 0.3], turn: lie, vel: [2.0, 0.0, 0.0] },
        Thing { ball: false, at: [-0.5, 0.05, 0.2], turn: lie, vel: [0.0; 3] },
        Thing { ball: false, at: [3.0, 0.0, 0.2], turn: lie, vel: [0.0; 3] },
        Thing { ball: false, at: [3.1, 0.05, 0.62], turn: r3::about([0.0, 0.0, 1.0], 0.3), vel: [0.0; 3] },
        Thing { ball: false, at: [6.0, -2.0, 0.2], turn: lie, vel: [1.0, 2.5, 0.0] },
    ];
    // (How a place is changed, how a turning is, the unit, the order, the step.)
    let run = |shift: V3, about_z: f64, unit: f64, backwards: bool, halve: bool| -> Vec<V3> {
        let q = r3::about([0.0, 0.0, 1.0], about_z);
        let place = |p: V3| { let t = r3::turn(q, p); [(t[0] + shift[0]) * unit, (t[1] + shift[1]) * unit, (t[2] + shift[2]) * unit] };
        let mut w = World::with_unit([0.0, 0.0, -9.81 * unit], unit);
        w.sleeps = false;
        w.add(Body::floor([0.0, 0.0, 1.0]).at([0.0, 0.0, shift[2] * unit]));
        let order: Vec<usize> = if backwards { (0..things.len()).rev().collect() } else { (0..things.len()).collect() };
        let mut index = vec![0; things.len()];
        for &k in &order {
            let t = things[k];
            let density = 1.0 / (unit * unit * unit);
            let b = if t.ball { Body::ball(0.3 * unit, density) } else { Body::block([0.6 * unit, 0.5 * unit, 0.4 * unit], density) };
            let v = r3::turn(q, t.vel);
            index[k] = w.add(b.at(place(t.at)).turned(r3::q_mul(q, t.turn)).moving([v[0] * unit, v[1] * unit, v[2] * unit], [0.0; 3]));
        }
        let (steps, step) = if halve { (240, dt / 2.0) } else { (120, dt) };
        for _ in 0..steps {
            w.step(step);
        }
        // Back to the first scene's own places.
        let back = r3::about([0.0, 0.0, 1.0], -about_z);
        (0..things.len()).map(|k| { let p = w.bodies[index[k]].pos; r3::turn(back, [p[0] / unit - shift[0], p[1] / unit - shift[1], p[2] / unit - shift[2]]) }).collect()
    };
    let base = run([0.0; 3], 0.0, 1.0, false, false);
    let apart = |other: &Vec<V3>| base.iter().zip(other).map(|(a, b)| dist(*a, *b)).fold(0.0, f64::max);
    let moved = apart(&run([40.0, -70.0, 25.0], 0.0, 1.0, false, false));
    let turned = apart(&run([0.0; 3], 1.0, 1.0, false, false));
    let millimetres = apart(&run([0.0; 3], 0.0, 1000.0, false, false));
    let backwards = apart(&run([0.0; 3], 0.0, 1.0, true, false));
    let halved = apart(&run([0.0; 3], 0.0, 1.0, false, true));
    let went = base.iter().zip(&things).map(|(p, t)| dist(*p, t.at)).fold(0.0, f64::max);
    check(&format!("laws: four small scenes after 2 s (the thing that went furthest, {:.1} m) end where they did when the whole is moved 85 m (within {:.1e} m), turned a radian ({:.1e} m), measured in millimetres ({:.1e} m) and listed backwards ({:.1e} m); with steps half as long, within {:.1} mm", went, moved, turned, millimetres, backwards, halved * 1000.0), moved < 1e-3 && turned < 1e-3 && millimetres < 1e-3 && backwards < 1e-2 && halved < 0.05 && went > 1.0, (moved, turned, millimetres, backwards, halved));

    // ---- the same laws asked of the engine in the plane (`rigid`, still on its older way:
    // positions nudged, velocities taken from them).
    {
        use math::rigid as r2;
        let part = |b: &r2::Body| {
            let (m, i) = (if b.inv_mass > 0.0 { 1.0 / b.inv_mass } else { 0.0 }, if b.inv_inertia > 0.0 { 1.0 / b.inv_inertia } else { 0.0 });
            laws::Part { mass: m, pos: [b.pos[0], b.pos[1], 0.0], vel: [b.vel[0], b.vel[1], 0.0], turning: [0.0, 0.0, i * b.spin], turning_energy: 0.5 * i * b.spin * b.spin }
        };
        let mut closed2 = |friction: f64, bounce: f64| {
            let mut w = r2::World::new([0.0, 0.0]);
            w.sleeps = false;
            for k in 0..16 {
                let at = [(k % 4) as f64 * 1.6 - 2.4 + 0.3 * rnd(), (k / 4) as f64 * 1.6 - 2.4 + 0.3 * rnd()];
                let vel = [-at[0] * 0.9 + rnd() - 0.5, -at[1] * 0.9 + rnd() - 0.5];
                let b = match k % 3 {
                    0 => r2::Body::rect(0.6, 0.4, 1.0),
                    1 => r2::Body::circle(0.3, 1.0),
                    _ => r2::Body::capsule(0.6, 0.15, 1.0),
                };
                w.add(b.at(at[0], at[1]).turned(TAU * rnd()).moving(vel, 2.0 * rnd() - 1.0).surface(friction, bounce));
            }
            let mut watch = Watch::new();
            let tally = |w: &r2::World| laws::tally(w.bodies.iter().filter(|b| b.inv_mass > 0.0).map(part), [0.0; 3]);
            watch.see(tally(&w));
            let scale = w.bodies.iter().map(|b| 2.0 / b.inv_mass).sum::<f64>();
            let mut hits = 0;
            for _ in 0..360 {
                w.step(dt);
                hits += w.hits.len();
                watch.see(tally(&w));
            }
            (watch.momentum_drift(scale), watch.turning_drift(scale), watch.energy_kept(), watch.worst_gain, hits)
        };
        let perfect = closed2(0.0, 1.0);
        let dull = closed2(0.5, 0.3);
        check(&format!("laws, in the plane: 16 shapes thrown together, 6 s: bouncing perfectly ({} meetings) momentum kept to {:.0e}, turning's to {:.0e}, {:.1}% of the energy left, the worst gain in a step {:.1e}; with friction and duller bounces ({} meetings) momentum to {:.0e}, turning's to {:.0e}, {:.0}% of the energy left, the worst gain {:.1e}", perfect.4, perfect.0, perfect.1, perfect.2 * 100.0, perfect.3, dull.4, dull.0, dull.1, dull.2 * 100.0, dull.3), perfect.0 < 1e-9 && dull.0 < 1e-9 && perfect.2 < 1.02 && dull.2 < 1.0, (perfect, dull));
    }

    // ---- the brake itself: a group that has gained energy gives exactly that much back,
    // and its momentum is untouched.
    let parts = [laws::Part { mass: 2.0, pos: [0.0; 3], vel: [3.0, 0.0, 0.0], turning: [0.0, 0.0, 0.5], turning_energy: 0.25 }, laws::Part { mass: 1.0, pos: [1.0, 0.0, 0.0], vel: [-1.0, 2.0, 0.0], turning: [0.0; 3], turning_energy: 0.0 }];
    let t = laws::tally(parts, [0.0; 3]);
    let k = laws::ease(t.energy() - 1.0, t.energy(), t.inner(), 0.0).unwrap();
    let v = [t.momentum[0] / t.mass, t.momentum[1] / t.mass, 0.0];
    let eased = parts.map(|p| laws::Part { vel: [v[0] + (p.vel[0] - v[0]) * k, v[1] + (p.vel[1] - v[1]) * k, 0.0], turning: [0.0, 0.0, p.turning[2] * k], turning_energy: p.turning_energy * k * k, ..p });
    let t2 = laws::tally(eased, [0.0; 3]);
    check(&format!("laws: the brake takes out what was gained ({:.6} of 1.000000) and leaves the momentum as it was (to {:.0e}); with nothing gained it does nothing", t.energy() - t2.energy(), dist(t.momentum, t2.momentum)), (t.energy() - t2.energy() - 1.0).abs() < 1e-12 && dist(t.momentum, t2.momentum) < 1e-12 && laws::ease(5.0, 5.0, 1.0, 0.0).is_none() && laws::ease(5.0, 4.0, 1.0, 0.0).is_none(), (k, t2.energy()));
}

/// A chart's axis: round steps covering the numbers, from zero when Excel would.
fn scale_checks() {
    use math::scale::*;
    let nice: Vec<f64> = [0.8, 1.2, 2.6, 4.0, 6.9, 7.1, 1300.0].iter().map(|&x| nice_num(x, true)).collect();
    check("scale: nice numbers are 1, 2 or 5 times a power of ten (0.8 1.2 2.6 4 6.9 7.1 1300 -> 1 1 2 5 5 10 1000)", nice == [1.0, 1.0, 2.0, 5.0, 5.0, 10.0, 1000.0], &nice);
    // The sales chart's axis: 800 to 1900 from zero, about ten steps: 0 to 2000 by 200.
    let a = value_axis(800.0, 1900.0, 10);
    let b = value_axis(950.0, 1000.0, 6);
    let c = value_axis(-35.0, 12.0, 6);
    println!("      800-1900 -> {:?}; 950-1000 -> {:?} (not from zero: all near the top); -35 to 12 -> {:?}", a, b, c);
    check("scale: an axis from zero in round steps (800 to 1900: 0 to 2000 by 200)", a == (0.0, 2000.0, 200.0), a);
    check("scale: numbers crowded near the top aren't stretched down to zero (Excel's 5/6 rule)", b.0 > 900.0 && b.0 <= 950.0 && b.1 >= 1000.0 && b.1 < 1050.0, b);
    check("scale: an axis across zero covers both sides in round steps", c.0 <= -35.0 && c.1 >= 12.0 && c.2 == 10.0 && c.0 % c.2 == 0.0, c);
    // Every range from tiny to huge: the ticks cover it, the step is nice, about n of them.
    let mut worst = 0usize;
    let mut ok = true;
    let mut r = 0x1234_5678u64;
    for _ in 0..10_000 {
        r = r.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let lo = ((r >> 11) as f64 / (1u64 << 53) as f64 - 0.5) * 10f64.powi(((r >> 3) % 12) as i32 - 4);
        let span = ((r >> 20) % 1000 + 1) as f64 / 100.0 * 10f64.powi(((r >> 7) % 10) as i32 - 3);
        let (a, b, st) = ticks(lo, lo + span, 8);
        let k = ((b - a) / st).round() as usize;
        let mant = st / 10f64.powf(st.log10().floor());
        ok &= a <= lo + 1e-9 * span && b >= lo + span - 1e-9 * span && [1.0, 2.0, 5.0, 10.0].iter().any(|m| (mant - m).abs() < 1e-6);
        worst = worst.max(k);
    }
    check("scale: 10,000 random ranges: always covered, steps always 1, 2 or 5 times a power of ten, never more than 15 of them", ok && worst <= 15, worst);
    check("scale: decimals for labels (0.25 -> 2, 5 -> 0, 0.1 -> 1) and how many labels fit (40 of 60 px in 900 px: every 4th)", decimals(0.25) == 2 && decimals(5.0) == 0 && decimals(0.1) == 1 && label_every(40, 60.0, 8.0, 900.0) == 4 && label_every(5, 60.0, 8.0, 900.0) == 1, (decimals(0.25), label_every(40, 60.0, 8.0, 900.0)));
}

fn check_checks() {
    use math::check::*;
    let nine = b"123456789";
    check("check: CRC-32 of \"123456789\" is cbf43926", crc32(nine) == 0xCBF4_3926, crc32(nine));
    check("check: CRC-32C of \"123456789\" is e3069283", crc32c(nine) == 0xE306_9283, crc32c(nine));
    check("check: CRC-16/ARC of \"123456789\" is bb3d", crc16(0, nine) == 0xBB3D, crc16(0, nine));
    // Against a bit at a time, for every length up to 300 and every starting place.
    let mut r = math::rand::Rng::new(7);
    let data: Vec<u8> = (0..4096).map(|_| r.next_u32() as u8).collect();
    let bitwise = |poly: u32, mut c: u32, d: &[u8]| {
        for &b in d {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { (c >> 1) ^ poly } else { c >> 1 };
            }
        }
        c
    };
    let mut same = true;
    for start in 0..8 {
        for len in 0..300 {
            let d = &data[start..start + len];
            same &= crc32(d) == !bitwise(0xEDB8_8320, !0, d) && crc32c_raw(0x1234_5678, d) == bitwise(0x82F6_3B78, 0x1234_5678, d);
        }
    }
    check("check: eight bytes at a time give what a bit at a time gives (CRC-32, CRC-32C; 2,400 pieces)", same, ());
    let joined = (0..=data.len()).step_by(37).all(|k| crc32_more(crc32(&data[..k]), &data[k..]) == crc32(&data));
    check("check: a CRC-32 carried on over the rest is the CRC-32 of the whole", joined, ());
    check("check: FNV-1a of \"a\" is af63dc4c8601ec8c", fnv1a(FNV0, b"a") == 0xaf63_dc4c_8601_ec8c, fnv1a(FNV0, b"a"));
    // XXH64 against the xxhash library's answers.
    let long: Vec<u8> = (0..3).flat_map(|_| 0..=255u8).chain(*b"xyz").collect();
    let want = [
        (&b""[..], 0, 0xef46_db37_51d8_e999u64),
        (&b"a"[..], 0, 0xd24e_c4f1_a98c_6e5b),
        (&b"abc"[..], 0, 0x44bc_2cf5_ad77_0999),
        (&b"123456789"[..], 0, 0x8cb8_41db_40e6_ae83),
        (&long[..], 0, 0xe921_a1b4_5bd7_79f8),
        (&b"abc"[..], 2_654_435_761, 0x1318_df30_094a_85fd),
        (&long[..], 2_654_435_761, 0xf4d7_0d6f_815a_5b88),
    ];
    let bad: Vec<_> = want.iter().filter(|(d, seed, h)| xxh64(d, *seed) != *h).map(|(d, _, _)| d.len()).collect();
    check("check: XXH64 gives the xxhash library's answers (7 cases, up to 771 bytes, two seeds)", bad.is_empty(), bad);
    let mut pieces = true;
    for len in [0usize, 1, 31, 32, 33, 64, 100, 1000, 4096] {
        let d = &data[..len];
        let mut x = Xxh64::new(5);
        let mut s = Sha256::new();
        let mut at = 0;
        while at < len {
            let n = (r.below(70) as usize + 1).min(len - at);
            x.update(&d[at..at + n]);
            s.update(&d[at..at + n]);
            at += n;
        }
        pieces &= x.finish() == xxh64(d, 5) && s.finish() == sha256(d);
    }
    check("check: XXH64 and SHA-256 in pieces of 1 to 70 bytes give what all at once gives", pieces, ());
    let hex = |h: [u8; 32]| h.iter().map(|b| format!("{:02x}", b)).collect::<String>();
    let sha = [
        (b"".to_vec(), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
        (b"abc".to_vec(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
        (b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq".to_vec(), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"),
        (vec![b'a'; 1_000_000], "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"),
    ];
    let bad: Vec<_> = sha.iter().filter(|(d, h)| hex(sha256(d)) != *h).map(|(d, _)| d.len()).collect();
    check("check: SHA-256 gives FIPS 180-2's answers (empty, \"abc\", 56 bytes, a million a's)", bad.is_empty(), bad);
    // Speed over 16 MiB.
    let big: Vec<u8> = (0..16 << 20).map(|i: u32| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    let mb = big.len() as f64 / 1e6;
    let time = |f: &dyn Fn(&[u8]) -> u64, d: &[u8]| {
        let t = Instant::now();
        std::hint::black_box(f(std::hint::black_box(d)));
        d.len() as f64 / 1e6 / t.elapsed().as_secs_f64()
    };
    let _ = mb;
    let quarter = &big[..4 << 20];
    let c_fast = time(&|d| crc32(d) as u64, &big);
    let c_slow = time(&|d| !bitwise(0xEDB8_8320, !0, d) as u64, quarter);
    let x_fast = time(&|d| xxh64(d, 0), &big);
    let f_slow = time(&|d| fnv1a(FNV0, d), &big);
    let s_rate = time(&|d| sha256(d)[0] as u64, quarter) * 4.0;
    check(
        &format!("check: CRC-32 {:.0} MB/s ({:.1} times a bit at a time), XXH64 {:.0} MB/s ({:.1} times FNV-1a's {:.0}), SHA-256 {:.0} MB/s", c_fast, c_fast / c_slow, x_fast, x_fast / f_slow, f_slow, s_rate / 4.0),
        c_fast > 3.0 * c_slow && x_fast > 2.0 * f_slow,
        (),
    );
}

fn rand_checks() {
    use math::rand::{below, next_u64, seed, shuffle, unit, Rng};
    seed(12345);
    // A die: 600,000 throws, each face within the chi-squared test's 0.1% bound (5 degrees
    // of freedom: 20.5).
    let mut faces = [0u64; 6];
    for _ in 0..600_000 {
        faces[below(6) as usize] += 1;
    }
    let chi: f64 = faces.iter().map(|&f| (f as f64 - 100_000.0).powi(2) / 100_000.0).sum();
    check(&format!("rand: a die thrown 600,000 times comes up even (chi-squared {:.1} < 20.5)", chi), chi < 20.5, faces);
    // Below 3 x 2^62: a remainder of 64 random bits would give the lowest third twice as often
    // as each of the others (the bias Lemire's method takes away).
    let n = 3u64 << 62;
    let mut thirds = [0u64; 3];
    for _ in 0..300_000 {
        thirds[(below(n) / (1u64 << 62)) as usize] += 1;
    }
    let chi: f64 = thirds.iter().map(|&f| (f as f64 - 100_000.0).powi(2) / 100_000.0).sum();
    check(&format!("rand: below 3 x 2^62, each third as likely (chi-squared {:.1} < 13.8; a remainder would give about 37,500)", chi), chi < 13.8, thirds);
    // Every order of four things as likely: 24 orders, 240,000 shuffles.
    let mut seen = std::collections::HashMap::new();
    for _ in 0..240_000 {
        let mut v = [0u8, 1, 2, 3];
        shuffle(&mut v);
        *seen.entry(v).or_insert(0u64) += 1;
    }
    let chi: f64 = seen.values().map(|&f| (f as f64 - 10_000.0).powi(2) / 10_000.0).sum();
    check(&format!("rand: shuffles of four things give all 24 orders evenly (chi-squared {:.1} < 49.7)", chi), seen.len() == 24 && chi < 49.7, seen.len());
    let mean = (0..100_000).map(|_| unit()).sum::<f64>() / 100_000.0;
    let in_range = (0..100_000).all(|_| (0.0..1.0).contains(&unit()));
    check(&format!("rand: fractions from 0 up to 1, mean {:.4}", mean), in_range && (mean - 0.5).abs() < 0.005, mean);
    let (mut a, mut b) = (Rng::new(7), Rng::new(7));
    let same = (0..1000).all(|_| a.next_u64() == b.next_u64());
    let mut c = Rng::new(8);
    let differ = (0..1000).filter(|_| a.next_u64() == c.next_u64()).count() == 0;
    let range_ok = (0..10_000).all(|_| (-3..=3).contains(&a.range(-3, 3)));
    check("rand: a stream of its own repeats from the same seed, differs from another, and keeps to a range", same && differ && range_ok, ());
    // The system's stream from four threads at once: no number drawn twice.
    let all: Vec<u64> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..4).map(|_| sc.spawn(|| (0..50_000).map(|_| next_u64()).collect::<Vec<u64>>())).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    let uniq: std::collections::HashSet<u64> = all.iter().copied().collect();
    check("rand: four threads drawing from the system's stream at once never get the same number", uniq.len() == all.len(), all.len() - uniq.len());
}

fn sun_checks() {
    use math::sun::{calendar_date, julian_day, moon, next_phase, sun_day};
    // PyEphem's sunrise and sunset (the upper edge, 34' of refraction, no pressure), in
    // minutes after midnight UTC of the day.
    let refs: [(&str, f64, f64, (i32, u32, u32), f64, f64); 7] = [
        ("Washington, midsummer", 38.9072, -77.0369, (2026, 6, 21), 583.05, 1476.97),
        ("Washington, midwinter", 38.9072, -77.0369, (2026, 12, 21), 743.17, 1309.47),
        ("Washington, equinox", 38.9072, -77.0369, (2026, 3, 20), 671.50, 1400.18),
        ("London, midsummer", 51.5074, -0.1278, (2026, 6, 21), 223.13, 1221.52),
        ("London, midwinter", 51.5074, -0.1278, (2026, 12, 21), 483.72, 953.43),
        ("Anchorage, midsummer", 61.2181, -149.9003, (2026, 6, 21), 740.35, 1902.62),
        ("Anchorage, midwinter", 61.2181, -149.9003, (2026, 12, 21), 1154.32, 1481.42),
    ];
    let mut worst = 0.0f64;
    let mut all = true;
    for (_, lat, lon, (y, m, d), rise, set) in refs {
        let s = sun_day(y, m, d, lat, lon);
        match (s.rise, s.set) {
            (Some(r), Some(t)) => worst = worst.max((r - rise).abs()).max((t - set).abs()),
            _ => all = false,
        }
    }
    check(&format!("sun: sunrise and sunset in Washington, London and Anchorage (midsummer, midwinter, equinox) within 2 minutes of PyEphem (worst {:.2} min)", worst), all && worst < 2.0, worst);
    let summer = sun_day(2026, 6, 21, 69.65, 18.96);
    let winter = sun_day(2026, 12, 21, 69.65, 18.96);
    check("sun: Tromso has the midnight sun in June and the polar night in December", summer.rise.is_none() && summer.up_all_day && winter.rise.is_none() && !winter.up_all_day, (summer, winter));
    let w = sun_day(2026, 6, 21, 38.9072, -77.0369);
    check("sun: twilight before sunrise and after sunset, noon between", w.dawn.unwrap() < w.rise.unwrap() && w.dusk.unwrap() > w.set.unwrap() && w.rise.unwrap() < w.noon && w.noon < w.set.unwrap(), w);
    // The moon: PyEphem's part lit at midnight UTC, and its next full and new moons.
    let lit = |y, m, d| moon(julian_day(y, m, d, 0.0)).lit * 100.0;
    let (a, b, c) = (lit(2026, 12, 7), lit(2026, 1, 3), lit(2026, 6, 15));
    check(&format!("moon: part lit within 1.5% of PyEphem (4.0%, 99.6%, 0.2%: {:.1}%, {:.1}%, {:.1}%)", a, b, c), (a - 4.0).abs() < 1.5 && (b - 99.6).abs() < 1.5 && (c - 0.2).abs() < 1.5, (a, b, c));
    let full = calendar_date(next_phase(julian_day(2026, 12, 7, 0.0), 180.0));
    let new = calendar_date(next_phase(julian_day(2026, 5, 10, 0.0), 0.0));
    let full_err = (julian_day(full.0, full.1, full.2, full.3) - julian_day(2026, 12, 24, 88.15)).abs() * 24.0;
    let new_err = (julian_day(new.0, new.1, new.2, new.3) - julian_day(2026, 5, 16, 1200.98)).abs() * 24.0;
    check(&format!("moon: the next full moon (24 Dec 2026 01:28 UTC) and new moon (16 May 2026 20:01) within 2 hours of PyEphem ({:.1} h, {:.1} h)", full_err, new_err), full_err < 2.0 && new_err < 2.0, (full, new));
    let names: Vec<&str> = [0.0, 45.0, 90.0, 135.0, 180.0, 225.0, 270.0, 315.0].iter().map(|&e| math::sun::Moon { elongation: e, lit: 0.0, waxing: e < 180.0 }.name()).collect();
    check("moon: the eight phases named in order", names == ["New moon", "Waxing crescent", "First quarter", "Waxing gibbous", "Full moon", "Waning gibbous", "Last quarter", "Waning crescent"], &names);
    let back = calendar_date(julian_day(2026, 12, 7, 600.0));
    check("sun: Julian days there and back", back.0 == 2026 && back.1 == 12 && back.2 == 7 && (back.3 - 600.0).abs() < 0.01, back);
}

fn diff_checks() {
    use math::diff::{changed_tiles, same, signature, tile_signatures, TileMap, TILE};
    // A pretend desktop (1366 x 770: neither a whole number of tiles), and changes to it.
    let (w, h) = (1366usize, 770usize);
    let mut rng = 0x1234_5678u64;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    let a: Vec<u32> = (0..w * h).map(|i| 0xFF00_0000 | ((i % w) as u32 * 7) ^ ((i / w) as u32 * 13) << 8).collect();
    let naive = |a: &[u32], b: &[u32]| {
        let mut set = std::collections::BTreeSet::new();
        for y in 0..h {
            for x in 0..w {
                if a[y * w + x] != b[y * w + x] {
                    set.insert((x / TILE, y / TILE));
                }
            }
        }
        set
    };
    let mut good = true;
    let mut rects_good = true;
    for round in 0..40 {
        let mut b = a.clone();
        // A few single pixels (corners and edges of tiles, the picture's edges), a few spans.
        for _ in 0..(1 + round % 7) {
            let (x, y) = ((next() as usize) % w, (next() as usize) % h);
            b[y * w + x] ^= 1 << (next() % 24);
        }
        for &(x, y) in &[(w - 1, h - 1), (0, 0), (15, 16), (16, 15), (w - 1, 0)] {
            if round % 5 == 0 {
                b[y * w + x] ^= 0x10;
            }
        }
        let mut map = TileMap::new(w, h);
        changed_tiles(&a, w, &b, w, w, h, &mut map);
        let want = naive(&a, &b);
        let got: std::collections::BTreeSet<(usize, usize)> = (0..map.rows).flat_map(|r| (0..map.cols).map(move |c| (c, r))).filter(|&(c, r)| map.get(c, r)).collect();
        good &= got == want;
        // The rectangles cover exactly the marked tiles.
        let mut again = TileMap::new(w, h);
        for (x, y, rw, rh) in map.rects() {
            again.mark(x as i64, y as i64, rw as i64, rh as i64);
        }
        rects_good &= again == map;
    }
    check("diff: the tile map finds exactly the tiles where two pictures differ (single pixels at tile and picture edges, 1366 x 770)", good, ());
    check("diff: its rectangles cover exactly the changed tiles", rects_good, ());
    // Marking spans and rectangles, merging, bounds.
    let mut m = TileMap::new(100, 50);
    m.mark_span(17, 31, 33);
    m.mark(-5, 40, 10, 100);
    let mut n = TileMap::new(100, 50);
    n.set(6, 0);
    m.merge(&n);
    check("diff: spans, rectangles sticking out, merged maps and bounds", m.get(1, 1) && m.get(2, 1) && !m.get(3, 1) && m.get(0, 2) && m.get(0, 3) && m.get(6, 0) && m.count() == 5 && m.bounds() == Some((0, 0, 100, 50)), (m.count(), m.bounds()));
    let x: Vec<u32> = (0..1000).collect();
    let mut y = x.clone();
    let mut same_ok = same(&x, &y);
    for k in [0, 7, 8, 999, 500] {
        y[k] ^= 1;
        same_ok &= !same(&x, &y);
        y[k] ^= 1;
    }
    check("diff: same() finds a difference anywhere in a run (and none when there's none)", same_ok, ());
    // Fingerprints: any one bit of any pixel of a tile changes it; pixels swapped too.
    let tile: Vec<u32> = (0..256u32).map(|i| i.wrapping_mul(2654435761)).collect();
    let base = signature(&tile, 16, 0, 0, 16, 16);
    let mut all_differ = true;
    let mut t2 = tile.clone();
    for p in 0..256 {
        for bit in [0, 7, 15, 23, 31] {
            t2[p] ^= 1 << bit;
            all_differ &= signature(&t2, 16, 0, 0, 16, 16) != base;
            t2[p] ^= 1 << bit;
        }
    }
    t2.swap(3, 200);
    all_differ &= signature(&t2, 16, 0, 0, 16, 16) != base;
    check("diff: a tile's fingerprint changes with any one bit of any pixel, and with two pixels swapped", all_differ, ());
    let mut seen = std::collections::HashSet::new();
    let mut unique = true;
    let mut t3 = vec![0u32; 256];
    for _ in 0..200_000 {
        for p in t3.iter_mut() {
            *p = next() as u32 & 0xFF0F_0F0F;
        }
        unique &= seen.insert(signature(&t3, 16, 0, 0, 16, 16));
    }
    check("diff: 200,000 random tiles, 200,000 different fingerprints", unique, seen.len());
    // How quick: a 1920 x 1080 screen compared whole, unchanged (the most work) and with one
    // tile changed; fingerprints of all its tiles.
    let (w, h) = (1920usize, 1080usize);
    let a: Vec<u32> = (0..w * h).map(|i| i as u32 * 2654435761).collect();
    let mut b = a.clone();
    let t = Instant::now();
    let mut map = TileMap::new(w, h);
    for _ in 0..20 {
        map.clear();
        changed_tiles(&a, w, &b, w, w, h, &mut map);
    }
    let cmp = t.elapsed().as_secs_f64() * 1000.0 / 20.0;
    b[540 * w + 960] ^= 1;
    map.clear();
    changed_tiles(&a, w, &b, w, w, h, &mut map);
    let one = map.count() == 1 && map.get(60, 33);
    let t = Instant::now();
    let mut acc = 0u64;
    for _ in 0..20 {
        for r in 0..h.div_ceil(TILE) {
            for c in 0..w / TILE {
                acc = acc.wrapping_add(signature(&a, w, c * TILE, r * TILE, TILE, TILE.min(h - r * TILE)));
            }
        }
    }
    let sig = t.elapsed().as_secs_f64() * 1000.0 / 20.0;
    let mut all = Vec::new();
    let t = Instant::now();
    let mut acc2 = 0u64;
    for _ in 0..20 {
        tile_signatures(&a, w, w, h, &mut all);
        acc2 = acc2.wrapping_add(all.iter().fold(0u64, |s, &x| s.wrapping_add(x)));
    }
    let pass = t.elapsed().as_secs_f64() * 1000.0 / 20.0;
    check(&format!("diff: a 1920 x 1080 screen compared tile by tile in {:.2} ms; every tile's fingerprint in {:.2} ms one by one, {:.2} ms in one pass ({:.2} ns a pixel); one changed pixel found in its tile", cmp, sig, pass, pass * 1e6 / (w * h) as f64), one && acc != 0 && acc == acc2, map.count());
    // The one pass gives each tile's own fingerprint, on a picture with cut-short tiles.
    let (w, h) = (1366usize, 770usize);
    let p: Vec<u32> = (0..w * h).map(|i| (i as u32).wrapping_mul(0x9E37_79B9)).collect();
    tile_signatures(&p, w, w, h, &mut all);
    let cols = w.div_ceil(TILE);
    let alike = (0..h.div_ceil(TILE)).all(|r| (0..cols).all(|c| all[r * cols + c] == signature(&p, w, c * TILE, r * TILE, TILE.min(w - c * TILE), TILE.min(h - r * TILE))));
    check("diff: fingerprints in one pass are each tile's own (tiles cut short at the edges too)", alike && all.len() == cols * h.div_ceil(TILE), all.len());
}

fn px_checks() {
    use math::px::{mix, mix_row, mix_row_even, mix_rows, Keep};
    let old = |a: u32, b: u32, t: u32| -> u32 {
        let ch = |s: u32| ((((a >> s) & 0xFF) * (255 - t) + ((b >> s) & 0xFF) * t) / 255) << s;
        ch(16) | ch(8) | ch(0)
    };
    // Every weight, every pair of values in one channel and a spread of whole colours.
    let mut same = true;
    for t in 0..256u32 {
        for x in 0..256u32 {
            for y in (0..256u32).step_by(5) {
                same &= mix(x, y, t) == old(x, y, t) && mix(x << 8, y << 8, t) == old(x << 8, y << 8, t) && mix(x << 16, y << 16, t) == old(x << 16, y << 16, t);
            }
        }
    }
    let mut p = seq::Pcg(21);
    for _ in 0..200_000 {
        let (a, b, t) = (p.next_u32(), p.next_u32(), p.next_u32() & 255);
        same &= mix(a, b, t) == old(a, b, t);
    }
    check("px: three channels mixed side by side exactly as one at a time (every weight)", same, 0);
    // Rows four at a time against one at a time, every length (so the leftovers too).
    let keep = 0x0100_0000u32;
    let mut rows_same = true;
    for n in 0..40 {
        let base: Vec<u32> = (0..n).map(|_| p.next_u32() & 0x01FF_FFFF).collect();
        let src: Vec<u32> = (0..n).map(|_| p.next_u32()).collect();
        let t: Vec<u8> = (0..n).map(|_| (p.next_u32() & 255) as u8).collect();
        let c = p.next_u32() & 0xFF_FFFF;
        for k in [Keep::Always(keep), Keep::BelowHalf(keep)] {
            let mut a = base.clone();
            mix_row(&mut a, c, &t, k);
            let m = |w: u32| match k { Keep::Always(m) => m, Keep::BelowHalf(m) => if w < 128 { m } else { 0 } };
            rows_same &= a.iter().enumerate().all(|(i, &v)| v == old(base[i], c, t[i] as u32) | (base[i] & m(t[i] as u32)));
            let w = (p.next_u32() & 255) as u32;
            let mut b = base.clone();
            mix_row_even(&mut b, c, w, k);
            rows_same &= b.iter().enumerate().all(|(i, &v)| v == old(base[i], c, w) | (base[i] & m(w)));
            let mut d = base.clone();
            mix_rows(&mut d, &src, w, k);
            rows_same &= d.iter().enumerate().all(|(i, &v)| v == old(base[i], src[i], w) | (base[i] & m(w)));
        }
    }
    check("px: rows mixed four at a time (vector registers) exactly as one at a time, the flag kept as asked", rows_same, 0);
    // How quick: a 1920-pixel row of text-like coverage, a million times over.
    let mut row: Vec<u32> = (0..1920).map(|i| i as u32 * 2654435761).collect();
    let cov: Vec<u8> = (0..1920).map(|i| (i * 37 % 256) as u8).collect();
    let t0 = Instant::now();
    for _ in 0..520 {
        mix_row(&mut row, 0x203040, &cov, Keep::Always(keep));
    }
    let fast = t0.elapsed().as_secs_f64();
    let t0 = Instant::now();
    for _ in 0..520 {
        // (The glyph loop as it was: each pixel through the old mix, skipping the blank.)
        for (d, &a) in row.iter_mut().zip(&cov) {
            if a == 255 {
                *d = 0x203040 | (*d & keep);
            } else if a > 0 {
                *d = old(*d, 0x203040, a as u32) | (*d & keep);
            }
        }
    }
    let slow = t0.elapsed().as_secs_f64();
    println!("      a million pixels blended: {:.2} ms four at a time, {:.2} ms one at a time the old way ({:.1} times quicker)", fast * 1000.0, slow * 1000.0, slow / fast);
    check("px: blending four at a time quicker than one at a time", fast < slow, (fast, slow));
}

fn seg_dist(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(1e-12)).clamp(0.0, 1.0);
    ((p.0 - a.0 - t * dx).powi(2) + (p.1 - a.1 - t * dy).powi(2)).sqrt()
}

fn winding(poly: &[(f32, f32)], p: (f32, f32)) -> i32 {
    let mut w = 0;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let side = (b.0 - a.0) * (p.1 - a.1) - (p.0 - a.0) * (b.1 - a.1);
        if a.1 <= p.1 {
            if b.1 > p.1 && side > 0.0 {
                w += 1;
            }
        } else if b.1 <= p.1 && side < 0.0 {
            w -= 1;
        }
    }
    w
}

fn motion_checks() {
    use math::motion::*;
    let ease_half = EASE.at(0.5);
    let mono = (0..100).all(|i| DECELERATE.at(i as f32 / 100.0) <= DECELERATE.at((i + 1) as f32 / 100.0) + 1e-6);
    println!("      CSS's ease halfway: {:.4} (browsers: 0.8024); decelerate a tenth of the way in: {:.3}", ease_half, DECELERATE.at(0.1));
    check("motion: easing curves start at 0, end at 1, never go back, and CSS's ease is where browsers put it", (ease_half - 0.8024).abs() < 1e-3 && mono && EASE.at(0.0) == 0.0 && EASE.at(1.0) == 1.0 && DECELERATE.at(0.1) > 0.3, ease_half);
    // A spring: settles in the time asked, never past its target, the same however it's
    // stepped.
    let mut s = Spring::new(0.0, 0.3);
    let mut most = 0.0f32;
    for _ in 0..18 {
        s.step(1.0, 1.0 / 60.0);
        most = most.max(s.value);
    }
    let mut one = Spring::new(0.0, 0.3);
    one.step(1.0, 0.3);
    let mut moved = Spring::new(0.0, 0.3);
    for _ in 0..6 {
        moved.step(1.0, 1.0 / 60.0);
    }
    for _ in 0..30 {
        moved.step(2.0, 1.0 / 60.0);
    }
    println!("      a spring meant to settle in 0.3 s: {:.4} after 18 frames, {:.4} in one step of 0.3 s; moved on half way, at {:.3} after 0.6 s", s.value, one.value, moved.value);
    check("motion: a spring settles in the time asked, never overshoots, steps the same whatever the frame rate, and carries on when its target moves", (s.value - 1.0).abs() < 2e-3 && most <= 1.0 + 1e-6 && (s.value - one.value).abs() < 1e-4 && (moved.value - 2.0).abs() < 0.01 && one.settled(1.0, 0.002), (s.value, one.value, moved.value));
}

fn read_ppm(path: &str) -> (usize, usize, Vec<u32>) {
    let b = std::fs::read(path).unwrap();
    let mut fields = Vec::new();
    let mut i = 0;
    while fields.len() < 4 {
        while b[i].is_ascii_whitespace() {
            i += 1;
        }
        let s = i;
        while !b[i].is_ascii_whitespace() {
            i += 1;
        }
        fields.push(String::from_utf8_lossy(&b[s..i]).to_string());
    }
    i += 1;
    let (w, h): (usize, usize) = (fields[1].parse().unwrap(), fields[2].parse().unwrap());
    let px = b[i..i + w * h * 3].chunks(3).map(|c| 0xFF00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32).collect();
    (w, h, px)
}

fn write_ppm(path: &str, w: usize, h: usize, px: &[u32]) {
    let mut out = format!("P6\n{} {}\n255\n", w, h).into_bytes();
    for p in px {
        out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
    }
    std::fs::write(path, out).unwrap();
}

fn fluid_checks() {
    let (w, h) = (128usize, 96usize);
    // A flow from nowhere in particular, then made to squeeze nothing.
    let mut f = Fluid::new(w, h);
    let mut p = seq::Pcg(5);
    for j in 0..h {
        for i in 1..w {
            f.u[j * (w + 1) + i] = 20.0 * (p.next() - 0.5);
        }
    }
    for j in 1..h {
        for i in 0..w {
            f.v[j * w + i] = 20.0 * (p.next() - 0.5);
        }
    }
    let before = f.divergence();
    f.cycles = 8;
    f.project();
    let after = f.divergence();
    println!("      squeezing before {:.2}, after {:.1e}", before, after);
    check("fluid: after the pressure step, as much flows into every cell as out", after < before * 1e-4, (before, after));
    // Still water stays still, and its ink where it is.
    let mut f = Fluid::new(w, h);
    f.splat(40.0, 40.0, 5.0, 0.0, 0.0, [1.0, 0.5, 0.0]);
    let had = f.total(0);
    for _ in 0..20 {
        f.step(1.0 / 30.0, 1.0, 1.0);
    }
    check("fluid: still water stays still, its ink where it was", f.u.iter().chain(&f.v).all(|&x| x == 0.0) && (f.total(0) - had).abs() < 1e-3, f.total(0) - had);
    // Stirred: the ink moves, none is made (never more anywhere than the most there was),
    // and nearly all of it is still there.
    let mut f = Fluid::new(w, h);
    f.swirl = 6.0;
    f.splat(64.0, 48.0, 6.0, 0.0, 0.0, [1.0, 0.0, 0.0]);
    let (had, top) = (f.total(0), f.most_least(0).0);
    for k in 0..120 {
        if k < 20 {
            f.splat(64.0, 60.0, 5.0, 40.0, 0.0, [0.0; 3]);
            f.splat(64.0, 36.0, 5.0, -40.0, 0.0, [0.0; 3]);
        }
        f.step(1.0 / 30.0, 1.0, 1.0);
    }
    let (has, (most, least)) = (f.total(0), f.most_least(0));
    let spread = f.dye.iter().filter(|x| x[0] > 0.01).count();
    println!("      stirred for 4 seconds: {:.1}% of the ink still there, spread over {} cells, most {:.3} (was {:.3})", has / had * 100.0, spread, most, top);
    check("fluid: stirring makes no ink (none above what there was, none below nothing) and loses little", most <= top + 1e-5 && least >= 0.0 && (has / had - 1.0).abs() < 0.05 && spread > 300, (has / had, most, least, spread));
    // The same from either side: a mirrored start gives a mirrored flow (with the pressure
    // found closely, since the sweeps themselves go one way across the grid; and without
    // putting swirls back, which by its nature makes much of the smallest difference).
    let run = |mirror: bool| -> Fluid {
        let mut f = Fluid::new(w, h);
        f.cycles = 8;
        let x = if mirror { w as f32 - 30.0 } else { 30.0 };
        let push = if mirror { -50.0 } else { 50.0 };
        for _ in 0..40 {
            f.splat(x, 48.0, 4.0, push, 10.0, [0.2, 0.0, 0.0]);
            f.step(1.0 / 30.0, 0.9, 1.0);
        }
        f
    };
    let (a, b) = (run(false), run(true));
    let worst = (0..h).flat_map(|j| (0..w).map(move |i| (i, j))).map(|(i, j)| (a.dye[j * w + i][0] - b.dye[j * w + w - 1 - i][0]).abs()).fold(0.0f32, f32::max);
    check("fluid: mirrored, it flows the mirror image", worst < 2e-3, worst);
    // Looking back and forward keeps a blob far better than looking back alone: a blob
    // carried round a steady whirl.
    let carried = |sharp: bool| -> f32 {
        let mut f = Fluid::new(w, h);
        f.sharp = sharp;
        f.splat(64.0, 30.0, 3.0, 0.0, 0.0, [1.0, 0.0, 0.0]);
        for _ in 0..90 {
            // (The whirl is set afresh each step, so only the carrying is compared.)
            for j in 0..h {
                for i in 1..w {
                    f.u[j * (w + 1) + i] = -(j as f32 + 0.5 - 48.0) * 0.7;
                }
            }
            for j in 1..h {
                for i in 0..w {
                    f.v[j * w + i] = (i as f32 + 0.5 - 64.0) * 0.7;
                }
            }
            f.step(1.0 / 30.0, 1.0, 1.0);
        }
        f.most_least(0).0
    };
    let (sharp, plain) = (carried(true), carried(false));
    println!("      a blob carried a third of the way round a whirl keeps {:.0}% of its height (looking back only: {:.0}%)", sharp * 100.0, plain * 100.0);
    check("fluid: ink carried by looking back and forward again stays sharper than by looking back only", sharp > plain * 1.3 && sharp <= 1.0, (sharp, plain));
    // Timed: the ink's grid.
    let (w, h) = (320, 192);
    let mut f = Fluid::new(w, h);
    f.swirl = 6.0;
    for k in 0..8 {
        f.splat(40.0 + 30.0 * k as f32, 96.0, 6.0, 30.0, if k % 2 == 0 { 40.0 } else { -40.0 }, [0.5, 0.3, 0.1]);
    }
    let t0 = Instant::now();
    let mut left = 0.0;
    for _ in 0..60 {
        left = f.step(1.0 / 30.0, 0.98, 0.995);
    }
    println!("      a step of 320x192 cells: {:.2} ms on four threads (squeezing left {:.1e})", t0.elapsed().as_secs_f64() * 1000.0 / 60.0, left);
}

fn wave_checks() {
    // One standing wave swings at water's own rate for its length: against the formula.
    let (w, h, lx, ly, d) = (64usize, 32usize, 2.0f32, 1.0f32, 0.3f32);
    let dt = 0.01;
    let mut p = Pond::new(w, h, lx, ly, d, dt, 0.0, 0.0);
    let (m, n) = (5, 3);
    p.set_wave(m, n, 0.01);
    let k = std::f32::consts::PI * ((m as f32 / lx).powi(2) + (n as f32 / ly).powi(2)).sqrt();
    let rate = ((math::wave::GRAVITY * k + math::wave::TENSION * k * k * k) * (k * d).tanh()).sqrt();
    let e0 = p.energy();
    let mut worst = 0.0f32;
    for step in 1..=300 {
        p.advance();
        let t = step as f32 * dt;
        let (i, j) = (9, 7);
        let want = 0.01 * (rate * t).cos() * (std::f32::consts::PI * m as f32 * (i as f32 + 0.5) / w as f32).cos() * (std::f32::consts::PI * n as f32 * (j as f32 + 0.5) / h as f32).cos();
        worst = worst.max((p.height[j * w + i] - want).abs());
    }
    check("waves: a standing wave swings at water's rate for its length (300 steps against the formula)", (p.rate(m, n) - rate).abs() < 1e-4 * rate && worst < 2e-5, (p.rate(m, n), rate, worst));
    check("waves: without friction their energy stays what it was", (p.energy() / e0 - 1.0).abs() < 1e-4, p.energy() / e0);
    // Long waves travel at the square root of g times the depth; short ones by their length.
    let shallow = Pond::new(256, 2, 100.0, 1.0, 0.1, dt, 0.0, 0.0);
    let k1 = std::f32::consts::PI / 100.0;
    let deep = Pond::new(256, 2, 2.0, 1.0, 5.0, dt, 0.0, 0.0);
    let k40 = std::f32::consts::PI * 40.0 / 2.0;
    check("waves: longer than the depth, they travel at the root of g times the depth; in deep water at the root of g over k", (shallow.rate(1, 0) / k1 - (9.81f32 * 0.1).sqrt()).abs() < 0.002 && (deep.rate(40, 0) / k40 - ((9.81 + math::wave::TENSION * k40 * k40) / k40).sqrt()).abs() < 0.002, (shallow.rate(1, 0) / k1, deep.rate(40, 0) / k40));
    // A dip is the bell asked for, the pond's level as a whole unchanged; rings spread from
    // it evenly, long waves ahead, and come back off the walls.
    let (w, h) = (256usize, 256usize);
    let mut p = Pond::new(w, h, 2.0, 2.0, 0.3, 1e-5, 0.0, 0.0);
    p.dip(1.0, 1.0, 0.03, 0.01);
    p.advance();
    let at = |p: &Pond, x: f32, y: f32| p.height[((y / 2.0 * h as f32) as usize).min(h - 1) * w + ((x / 2.0 * w as f32) as usize).min(w - 1)];
    let (mid, off) = (at(&p, 1.0, 1.0), at(&p, 1.06, 1.0));
    let mean = p.height.iter().sum::<f32>() / (w * h) as f32;
    check("waves: a dip is the bell asked for (its depth, its width), the pond's level unchanged", (mid + 0.01).abs() < 1e-3 && (off / mid - (-2.0f32).exp()).abs() < 0.03 && mean.abs() < 1e-6, (mid, off / mid, mean));
    let mut p = Pond::new(w, h, 2.0, 2.0, 0.3, 0.02, 0.0, 0.0);
    p.dip(1.0, 1.0, 0.03, 0.01);
    let e0 = p.energy();
    // (After 0.3 s the longest waves, at 1.7 m/s, have gone half a metre: nothing at the
    // wall 0.95 m away yet. After 0.8 s: rings, the same along x, y and both ways.)
    for _ in 0..15 {
        p.advance();
    }
    let far = at(&p, 1.95, 1.0).abs();
    for _ in 0..25 {
        p.advance();
    }
    let ring = (0..80).map(|k| at(&p, 1.0 + 0.01 * k as f32, 1.0).abs()).fold(0.0f32, f32::max);
    // (The dip's middle is where cells 127 and 128 meet, each way.)
    let cell = |i: usize, j: usize| p.height[j * w + i];
    let even = (0..100).map(|k| (cell(128 + k, 128) - cell(128, 128 + k)).abs().max((cell(128 + k, 128) - cell(127 - k, 128)).abs()).max((cell(128 + k, 128) - cell(128, 127 - k)).abs())).fold(0.0f32, f32::max);
    println!("      0.8 s after a pebble: rings up to {:.2} mm high, the same each way within {:.1e} mm; at the wall after 0.3 s: {:.1e} mm", ring * 1000.0, even * 1000.0, far * 1000.0);
    check("waves: rings spread evenly from a dip, not yet at the wall", ring > 2e-4 && far < ring * 0.02 && even < ring * 0.02, (ring, far, even));
    // The long waves lead: further out the rings are wider apart.
    let crossings = |from: f32, to: f32| -> usize { (0..200).map(|k| from + (to - from) * k as f32 / 200.0).map(|x| at(&p, x, 1.0) > 0.0).fold((0, None), |(n, last): (usize, Option<bool>), up| (n + (last.is_some_and(|l| l != up)) as usize, Some(up))).0 };
    let (near, outer) = (crossings(1.05, 1.25), crossings(1.3, 1.5));
    check("waves: the long waves lead (rings wider apart further out)", near > outer && outer >= 1, (near, outer));
    for _ in 0..400 {
        p.advance();
    }
    check("waves: 8 seconds on, off the walls and back, the energy is what the pebble gave", (p.energy() / e0 - 1.0).abs() < 1e-3, p.energy() / e0);
    // With friction they die away, short ones first.
    let mut p = Pond::new(w, h, 2.0, 2.0, 0.3, 0.02, 4.0, 2e-5);
    p.dip(1.0, 1.0, 0.03, 0.01);
    let e0 = p.energy();
    for _ in 0..200 {
        p.advance();
    }
    check("waves: with friction they die away", p.energy() < e0 * 0.2, p.energy() / e0);
    // Timed: the pond's grid.
    let mut p = Pond::new(512, 256, 2.4, 1.2, 0.3, 1.0 / 30.0, 6.0, 1e-5);
    p.dip(1.0, 0.5, 0.03, 0.01);
    let t0 = Instant::now();
    for k in 0..60 {
        if k % 4 == 0 {
            p.dip(0.3 + 0.03 * k as f32, 0.6, 0.02, 0.004);
        }
        p.advance();
    }
    println!("      a step of the pond's 512x256 waves: {:.2} ms on four threads", t0.elapsed().as_secs_f64() * 1000.0 / 60.0);
}

/// The ink's fluid alone, for timing: `mathtest fluid [w h steps threads]`.
fn bench_fluid(w: usize, h: usize, steps: usize) {
    let mut f = Fluid::new(w, h);
    f.swirl = 6.0;
    for k in 0..8 {
        f.splat(w as f32 * (0.1 + 0.1 * k as f32), h as f32 * 0.5, 6.0, 30.0, if k % 2 == 0 { 40.0 } else { -40.0 }, [0.5, 0.3, 0.1]);
    }
    let t0 = Instant::now();
    let mut left = 0.0;
    for _ in 0..steps {
        left = f.step(1.0 / 30.0, 0.98, 0.995);
    }
    println!("{}x{} cells: {:.2} ms a step on {} thread(s) (squeezing left {:.1e})", w, h, t0.elapsed().as_secs_f64() * 1000.0 / steps as f64, par::threads(), left);
}

fn bench_pond(w: usize, h: usize, steps: usize) {
    let mut p = Pond::new(w, h, 2.4, 1.2, 0.3, 1.0 / 30.0, 6.0, 1e-5);
    let t0 = Instant::now();
    for k in 0..steps {
        if k % 4 == 0 {
            p.dip(0.3 + 0.01 * (k % 180) as f32, 0.6, 0.02, 0.004);
        }
        p.advance();
    }
    println!("{}x{} waves: {:.2} ms a step on {} thread(s)", w, h, t0.elapsed().as_secs_f64() * 1000.0 / steps as f64, par::threads());
}

/// Microseconds since the tool started (the 3D stage's clock).
fn host_us() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_micros() as u64
}

fn main() {
    // `mathtest tilt in.ppm...`: how far each photo leans (math::hough), at the editor's size.
    let args: Vec<String> = std::env::args().collect();
    // `mathtest shapes`: only the coordinate systems and the shapes drawn by their distance.
    // `mathtest shallow`: only the water as columns. `mathtest basin`: only the pool's water.
    if args.get(1).map(|s| s.as_str()) == Some("basin") {
        basin_checks();
        let (bad, n) = unsafe { (BAD, CHECKS) };
        println!("{} checks, {} failed", n, bad);
        std::process::exit(if bad == 0 { 0 } else { 1 });
    }
    if args.get(1).map(|s| s.as_str()) == Some("shallow") {
        shallow_checks();
        let (bad, n) = unsafe { (BAD, CHECKS) };
        println!("{} checks, {} failed", n, bad);
        std::process::exit(if bad == 0 { 0 } else { 1 });
    }
    if args.get(1).map(|s| s.as_str()) == Some("shapespeed") {
        for _ in 0..10 {
            sdf_speed();
        }
        return;
    }
    if args.get(1).map(|s| s.as_str()) == Some("shapes") {
        geom_checks();
        sdf_checks();
        let (bad, n) = unsafe { (BAD, CHECKS) };
        println!("{} checks, {} failed", n, bad);
        std::process::exit(if bad == 0 { 0 } else { 1 });
    }
    // `mathtest solid`: only the solid bodies (the two engines and the laws they must keep).
    if args.get(1).map(|s| s.as_str()) == Some("solid") {
        rigid_checks();
        rigid_more_checks();
        rigid3_checks();
        laws_checks();
        let (bad, n) = unsafe { (BAD, CHECKS) };
        println!("{} checks, {} failed", n, bad);
        std::process::exit(if bad == 0 { 0 } else { 1 });
    }
    // `mathtest experiments`: only the experiments' solvers and shapes.
    if args.get(1).map(|s| s.as_str()) == Some("experiments") {
        par::set_runner(pool::run, 4);
        pbd_checks();
        pbf_checks();
        rd_checks();
        shapes3d_checks();
        fractal_checks();
        orbit_checks();
        let (bad, n) = unsafe { (BAD, CHECKS) };
        println!("{} checks, {} failed", n, bad);
        std::process::exit(if bad == 0 { 0 } else { 1 });
    }
    if args.get(1).map(|s| s.as_str()) == Some("tilt") {
        for f in &args[2..] {
            let (w, h, px) = read_ppm(f);
            let lum: Vec<u8> = px.iter().map(|&p| ((((p >> 16) & 255) * 54 + ((p >> 8) & 255) * 183 + (p & 255) * 19) >> 8) as u8).collect();
            let t0 = Instant::now();
            println!("{}: {:?} ({:.0} ms)", f, math::hough::tilt(&lum, w, h, 20.0), t0.elapsed().as_secs_f64() * 1000.0);
        }
        return;
    }
    let args: Vec<String> = std::env::args().collect();
    let n = |k: usize, d: usize| args.get(k).and_then(|s| s.parse().ok()).unwrap_or(d);
    match args.get(1).map(|s| s.as_str()) {
        // mathtest ink|inkdark|pondpic out.ppm [width height seconds]: the scene after that
        // long by itself, as a picture, with how long a step and a picture take.
        Some(kind @ ("ink" | "inkdark" | "pondpic")) if args.len() >= 3 => {
            par::set_runner(pool::run, 4);
            g3d::stage::set_clock(host_us);
            let (w, h, secs) = (n(3, 1280), n(4, 720), n(5, 8));
            let mut px = vec![0u32; w * h];
            let frames = secs * 30;
            let (mut step, mut draw) = (0.0f64, 0.0f64);
            if kind == "pondpic" {
                let mut s = sim::pond::PondScene::new(w, h, 7);
                for k in 0..frames {
                    let t = Instant::now();
                    if k == 0 {
                        s.pebble(w as f32 * 0.3, h as f32 * 0.45);
                    }
                    if k + 24 == frames {
                        s.pebble(w as f32 * 0.7, h as f32 * 0.6);
                    }
                    s.step(1.0 / 30.0, if args.get(6).is_some() { 6.0 } else { 0.0 });
                    step += t.elapsed().as_secs_f64();
                    let t = Instant::now();
                    s.render(&mut px, w, h, 0);
                    draw += t.elapsed().as_secs_f64();
                }
                println!("pond {}x{} waves for a {}x{} picture: {:.2} ms a step, {:.2} ms a picture, on four threads", s.pond.w, s.pond.h, w, h, step * 1000.0 / frames as f64, draw * 1000.0 / frames as f64);
            } else {
                // (Flat, as the screensaver shows it; in its dish, as the app does, with
                // a seventh argument.)
                let mut flat = sim::ink::Ink::new(w, h, kind == "inkdark", 7);
                let mut dish = sim::ink::InkDish::new(w, h, kind == "inkdark", 7);
                let in_dish = args.get(6).is_some();
                for _ in 0..frames {
                    let t = Instant::now();
                    if in_dish {
                        dish.step(1.0 / 30.0, true);
                    } else {
                        flat.step(1.0 / 30.0, true);
                    }
                    step += t.elapsed().as_secs_f64();
                    let t = Instant::now();
                    if in_dish {
                        dish.render(&mut px, w, h, 0);
                    } else {
                        flat.render(&mut px, w, h, 0);
                    }
                    draw += t.elapsed().as_secs_f64();
                }
                let f = if in_dish { dish.fluid() } else { &flat.fluid };
                println!("ink {}x{} cells for a {}x{} picture: {:.2} ms a step, {:.2} ms a picture, on four threads", f.w, f.h, w, h, step * 1000.0 / frames as f64, draw * 1000.0 / frames as f64);
            }
            let mut out = format!("P6\n{} {}\n255\n", w, h).into_bytes();
            for p in &px {
                out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
            }
            std::fs::write(&args[2], out).unwrap();
            return;
        }
        // mathtest heal in.ppm out.ppm x y radius [x y ...]: the spot along those points
        // covered, its cover found; mathtest dust in.ppm out.ppm: dust and hairs filled.
        // mathtest denoise in.ppm out.ppm [strength]: the noise taken out;
        // mathtest patchfill in.ppm out.ppm x y radius [x y ...]: a spot built up from patches.
        Some(kind @ ("denoise" | "patchfill")) if args.len() >= 4 => {
            par::set_runner(pool::run, 4);
            let (w, h, mut px) = read_ppm(&args[2]);
            let t = Instant::now();
            if kind == "denoise" {
                let s = retouch::denoise(&mut px, w, h, n(4, 70) as i32);
                println!("denoise: {}x{} in {:.0} ms (the noise's spread {:.1} in brightness, {:.1} and {:.1} in colour)", w, h, t.elapsed().as_secs_f64() * 1000.0, s[0], s[1], s[2]);
            } else {
                let f = |k: usize| args.get(k).and_then(|s| s.parse::<f32>().ok());
                let r = f(6).unwrap_or(20.0);
                let mut pts = vec![(f(4).unwrap(), f(5).unwrap())];
                let mut k = 7;
                while let (Some(x), Some(y)) = (f(k), f(k + 1)) {
                    pts.push((x, y));
                    k += 2;
                }
                let cells = retouch::fill(&mut px, w, h, &pts, r, 1);
                println!("patchfill: {} pixels built up from patches in {:.0} ms", cells, t.elapsed().as_secs_f64() * 1000.0);
                for (k, l) in math::patch::LAST.iter().enumerate() {
                    let v: Vec<u32> = l.iter().map(|a| a.load(std::sync::atomic::Ordering::Relaxed)).collect();
                    if v[0] > 0 {
                        println!("  size {}: {}x{}, {} patches filled from {} places, the last vote made {} cells", k, v[0], v[1], v[2], v[3], v[4]);
                    }
                }
            }
            write_ppm(&args[3], w, h, &px);
            return;
        }
        // mathtest rate in.ppm x y radius [x y ...]: how well the best one cover fits.
        Some("rate") if args.len() >= 6 => {
            par::set_runner(pool::run, 4);
            let (w, h, px) = read_ppm(&args[2]);
            let f = |k: usize| args.get(k).and_then(|s| s.parse::<f32>().ok());
            let r = f(5).unwrap_or(20.0);
            let mut pts = vec![(f(3).unwrap(), f(4).unwrap())];
            let mut k = 6;
            while let (Some(x), Some(y)) = (f(k), f(k + 1)) {
                pts.push((x, y));
                k += 2;
            }
            println!("rate: {:?}, area {:.0}", retouch::find_source_rated(&px, w, h, &pts, r, &[]), retouch::area(&pts, r));
            return;
        }
        Some(kind @ ("heal" | "dust")) if args.len() >= 4 => {
            par::set_runner(pool::run, 4);
            let (w, h, mut px) = read_ppm(&args[2]);
            let t = Instant::now();
            if kind == "dust" {
                let n = retouch::dust_counted(&mut px, w, h);
                println!("dust: {} specks and hairs filled in {:.1} ms ({}x{}, squares {} wide); left alone: {} too big, {} in crowds, {} part of something", n.filled, t.elapsed().as_secs_f64() * 1000.0, w, h, 2 * retouch::dust_size(w, h) + 1, n.too_big, n.crowded, n.joined);
            } else {
                let f = |k: usize| args.get(k).and_then(|s| s.parse::<f32>().ok());
                let r = f(6).unwrap_or(20.0);
                let mut pts = vec![(f(4).unwrap(), f(5).unwrap())];
                let mut k = 7;
                while let (Some(x), Some(y)) = (f(k), f(k + 1)) {
                    pts.push((x, y));
                    k += 2;
                }
                let off = retouch::find_source(&px, w, h, &pts, r);
                let found = t.elapsed().as_secs_f64() * 1000.0;
                let t = Instant::now();
                let n = retouch::heal(&mut px, w, h, &pts, r, off.unwrap_or((0, 0)));
                println!("heal: cover from {:?} found in {:.1} ms; {} pixels covered in {:.1} ms", off, found, n, t.elapsed().as_secs_f64() * 1000.0);
            }
            write_ppm(&args[3], w, h, &px);
            return;
        }
        // mathtest birdfill: a dark wing on bright sky, filled (what the membrane gives).
        Some("birdfill") => {
            let (w, h) = (40usize, 30usize);
            let mut free = vec![false; w * h];
            for t in 0..30 {
                let (x, y) = (5 + t, 15 - (t as i32 - 15).abs() / 3);
                for d in 0..3 {
                    free[(y as usize + d) * w + x] = true;
                }
            }
            let mut x: Vec<[f32; 4]> = (0..w * h).map(|k| if free[k] { [0.0; 4] } else { [240.0, 200.0, 170.0, 0.0] }).collect();
            let mut f = Fill::new(w, h, &free);
            for c in 0..8 {
                let (left, done) = f.solve(&mut x, None, 0.0, 1);
                let most = (0..w * h).filter(|&k| free[k]).map(|k| x[k][0]).fold(f32::MIN, f32::max);
                let least = (0..w * h).filter(|&k| free[k]).map(|k| x[k][0]).fold(f32::MAX, f32::min);
                println!("cycle {}: left {:.2e} ({} done), red from {:.2} to {:.2}; {} grids", c, left, done, least, most, f.levels());
            }
            return;
        }
        // mathtest scene pool|poolevening|poolnight|poolpour|poolwaves|poolslosh|poolrain|poolball|cloth|rope|jelly|patterns|zebra|mandel|planets|eight|sand out.ppm
        // [w h seconds]: a scene after that long, timed.
        Some("scene") if args.len() >= 4 => {
            par::set_runner(pool::run, 4);
            g3d::stage::set_clock(host_us);
            let (w, h, secs) = (n(4, 840), n(5, 580), n(6, 4));
            let name = args[2].as_str();
            let mut s: Box<dyn sim::Scene> = match name {
                "pool" | "poolevening" | "poolnight" | "poolpour" | "poolwaves" | "poolslosh" | "poolrain" | "poolball" => Box::new(sim::pool::PoolScene::new(w, h)),
                "beach" | "beachswell" | "beachnoon" | "beachsunset" | "beachnight" | "beachswellsunset" => Box::new(sim::beach::BeachScene::new(w, h)),
                "cloth" | "rope" | "jelly" => Box::new(sim::cloth::ClothScene::new(w, h, 3)),
                "patterns" | "zebra" | "coral" | "maze" | "giraffe" => Box::new(sim::patterns::PatternScene::new(w, h, 3)),
                "mandel" | "deep" => Box::new(sim::mandel::MandelScene::new()),
                "planets" | "eight" | "two" => Box::new(sim::planets::PlanetScene::new(w, h, 3)),
                "tower" | "pyramid" | "dominoes" | "bridge" | "cradle" | "shower" => Box::new(sim::blocks::BlocksScene::new(w, h, 3)),
                "wave" => Box::new(sim::cloth::ClothScene::new(w, h, 3)),
                _ => Box::new(sim::sand::SandScene::new(w, h, 3)),
            };
            match name {
                "beachswell" => s.button(1),
                "beachnoon" => s.button(2),
                "beachsunset" => {
                    s.button(2);
                    s.button(2);
                }
                "beachnight" => {
                    s.button(2);
                    s.button(2);
                    s.button(2);
                }
                "beachswellsunset" => {
                    s.button(1);
                    s.button(2);
                    s.button(2);
                }
                "poolevening" => s.button(6),
                "poolnight" => {
                    s.button(6);
                    s.button(6);
                }
                "poolrain" => s.button(1),
                "poolpour" => s.button(2),
                "poolwaves" => s.button(3),
                "poolslosh" => s.button(4),
                "poolball" => s.button(5),
                "rope" => s.button(1),
                "jelly" => s.button(2),
                "zebra" => s.button(1),
                "coral" => s.button(2),
                "maze" => s.button(3),
                "giraffe" => s.button(4),
                "deep" => s.button(0),
                "eight" => s.button(1),
                "two" => s.button(2),
                "pyramid" => s.button(1),
                "dominoes" => s.button(2),
                "bridge" => s.button(3),
                "cradle" => s.button(4),
                "shower" => s.button(5),
                _ => {}
            }
            let mut px = vec![0u32; w * h];
            s.render(&mut px, w, h, 0);
            // (Some scenes poked: water poured into the sandbox's middle.)
            if name == "sandwater" {
                s.button(1);
                s.button(4);
                s.press(w as f32 * 0.45, h as f32 * 0.55);
            }
            let (mut step, mut draw) = (0.0f64, 0.0f64);
            let frames = secs * 30;
            for k in 0..frames {
                let t = Instant::now();
                s.step(1.0 / 30.0);
                step += t.elapsed().as_secs_f64();
                if k % 10 == 9 || k + 1 == frames {
                    let t = Instant::now();
                    s.render(&mut px, w, h, 0);
                    draw += t.elapsed().as_secs_f64();
                }
            }
            println!("{}: {} ({:.1} ms a step, {:.1} ms a picture)", name, s.figures(), step * 1000.0 / frames as f64, draw * 1000.0 / (frames / 10).max(1) as f64);
            write_ppm(&args[3], w, h, &px);
            return;
        }
        // mathtest roll grip: a steel ball let go on a leaning plane (the pinball's): its speed
        // against the distance it has come, and what rolling (5/7 of g sin a) or sliding (g sin
        // a) without loss would give.
        Some("roll") => {
            use math::rigid3::{Body, World};
            let f = |k: usize, d: f64| args.get(k).and_then(|s| s.parse::<f64>().ok()).unwrap_or(d);
            let (grip, along) = (f(2, 0.3), 1400.0);
            let into = (9810.0f64 * 9810.0 - along * along).sqrt();
            let mut w = World::with_unit([0.0, along, -into], 1000.0);
            w.margin = 3.0;
            w.max_speed = 4500.0;
            w.sleeps = false;
            w.substeps = 6;
            w.add(Body::floor([0.0, 0.0, 1.0]).surface(grip, 0.25));
            // (With a fourth argument, a wall alongside, the ball just touching it.)
            if let Some(gap) = args.get(3).and_then(|s| s.parse::<f64>().ok()) {
                w.add(Body::block([10.0, 2000.0, 40.0], 1.0).fixed().at([300.0 + 10.0 + 5.0 + gap, 0.0, 18.0]).surface(0.1, 0.45));
            }
            let b = w.add(Body::ball(10.0, 7.8).at([300.0, 0.0, 10.0]).surface(grip, 0.25));
            for k in 1..=400 {
                w.step(0.0025);
                if k % 80 == 0 {
                    let bd = &w.bodies[b];
                    let d = bd.pos[1];
                    let v = (bd.vel[0].powi(2) + bd.vel[1].powi(2)).sqrt();
                    println!("{:.2} s: {:.0} mm on at {:.0} mm/s, x {:.2} z {:.2}; rolling would give {:.0}, sliding {:.0}", k as f64 * 0.0025, d, v, bd.pos[0], bd.pos[2], (2.0 * along * 5.0 / 7.0 * d).sqrt(), (2.0 * along * d).sqrt());
                }
            }
            return;
        }
        // mathtest liquid relax apart rounds steps: the dam break with those settings.
        Some("liquid") => {
            par::set_runner(pool::run, 4);
            let f = |k: usize, d: f32| args.get(k).and_then(|s| s.parse::<f32>().ok()).unwrap_or(d);
            let (w, h) = (80.0f32, f(8, 45.0));
            let gap = f(9, 0.5);
            let mut l = math::pbf::Liquid::new(w, h, (0.5, h * 0.3, 80.0 * 0.32, h - 0.5), gap);
            println!("  rest density {:.3} ({} drops)", l.rest, l.p.len());
            l.relax = f(2, 1.0);
            l.apart = f(3, 0.05);
            l.rounds = f(4, 3.0) as usize;
            let steps = f(5, 2.0) as usize;
            l.gravity = [0.0, f(6, 40.0)];
            let t = Instant::now();
            for k in 0..150 {
                l.step(1.0 / 30.0, steps);
                if k % 30 == 29 {
                    let speed = l.v.iter().map(|v| (v[0] * v[0] + v[1] * v[1]).sqrt()).sum::<f32>() / l.p.len() as f32;
                    let mut ys: Vec<f32> = l.p.iter().map(|p| p[1]).collect();
                    ys.sort_by(|a, b| a.partial_cmp(b).unwrap());
                    println!("  {:.0} s: squeezed {:.3}, moving {:.2}, top {:.1}", (k + 1) as f32 / 30.0, l.most_squeezed(), speed, ys[ys.len() / 100]);
                }
            }
            println!("liquid: {} drops, {:.1} ms a frame", l.p.len(), t.elapsed().as_secs_f64() * 1000.0 / 150.0);
            if let Some(path) = args.get(7) {
                // The drops as dots, coloured by speed.
                let (pw, ph) = (800usize, 450usize);
                let mut px = vec![0xFF10_1418u32; pw * ph];
                for (p, v) in l.p.iter().zip(&l.v) {
                    let (x, y) = ((p[0] / w * pw as f32) as usize, (p[1] / h * ph as f32) as usize);
                    let s = ((v[0] * v[0] + v[1] * v[1]).sqrt() * 8.0).min(255.0) as u32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        if x + dx < pw && y + dy < ph {
                            px[(y + dy) * pw + x + dx] = 0xFF00_0000 | s << 16 | (120 + s / 2).min(255) << 8 | 255;
                        }
                    }
                }
                write_ppm(path, pw, ph, &px);
            }
            return;
        }
        // mathtest fill [size cycles threads]: a round hole filled, timed.
        Some("fill") => {
            if n(4, 4) > 1 {
                par::set_runner(pool::run, n(4, 4));
            }
            let (size, cycles) = (n(2, 1024), n(3, 20));
            let free: Vec<bool> = (0..size * size).map(|k| { let (i, j) = ((k % size) as f32, (k / size) as f32); let c = size as f32 / 2.0; (i - c).powi(2) + (j - c).powi(2) < (c * 0.85).powi(2) }).collect();
            let mut p = seq::Pcg(5);
            let mut x: Vec<[f32; 4]> = (0..size * size).map(|_| [255.0 * p.next(), 255.0 * p.next(), 0.0, 0.0]).collect();
            let t = Instant::now();
            let mut f = Fill::new(size, size, &free);
            let made = t.elapsed().as_secs_f64() * 1000.0;
            let t = Instant::now();
            let (left, done) = f.solve(&mut x, None, 0.0, cycles);
            println!("fill: {} cells, {} grids made in {:.1} ms; {} cycles in {:.1} ms ({:.1} ms a cycle), what's left {:.1e}", f.count(), f.levels(), made, done, t.elapsed().as_secs_f64() * 1000.0, t.elapsed().as_secs_f64() * 1000.0 / done as f64, left);
            return;
        }
        Some("fluid") | Some("pond") => {
            if n(5, 4) > 1 {
                par::set_runner(pool::run, 4);
            }
            if args[1] == "fluid" {
                bench_fluid(n(2, 320), n(3, 192), n(4, 300));
            } else {
                bench_pond(n(2, 512), n(3, 256), n(4, 300));
            }
            return;
        }
        _ => {}
    }
    par::set_runner(pool::run, 4);
    fft_checks();
    fft2_checks();
    poisson_checks();
    fill_checks();
    dct_checks();
    patch_checks();
    retouch_checks();
    grid_checks();
    pbd_checks();
    pbf_checks();
    rd_checks();
    shapes3d_checks();
    fractal_checks();
    orbit_checks();
    sound_checks();
    spectral_checks();
    stretch_checks();
    restore_checks();
    colour_checks();
    blur_checks();
    resize_checks();
    curve_checks();
    geom_checks();
    sdf_checks();
    shallow_checks();
    basin_checks();
    motion_checks();
    px_checks();
    diff_checks();
    sun_checks();
    rand_checks();
    check_checks();
    similar_checks();
    linalg_checks();
    smooth_checks();
    fuzzy_checks();
    solve_checks();
    aes_checks();
    hough_checks();
    typeset_checks();
    holiday_checks();
    rigid_checks();
    rigid_more_checks();
    rigid3_checks();
    laws_checks();
    scale_checks();
    fluid_checks();
    wave_checks();
    par::set_runner(|n, f| (0..n).for_each(f), 1);
    trig_checks();
    seq_checks();
    sh_checks();
    f4_checks();
    par_checks();
    let (bad, n) = unsafe { (BAD, CHECKS) };
    println!("{} checks, {} failed", n, bad);
    std::process::exit(if bad == 0 { 0 } else { 1 });
}
