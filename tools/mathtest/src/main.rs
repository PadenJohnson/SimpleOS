//! mathtest: Solon's mathematics core (src/math) checked on the host PC: the quick sines
//! and cosines against double precision (and timed against libm's), the scrambled Sobol
//! numbers' evenness, spherical harmonics against adding light up direction by direction,
//! the four-at-once numbers against one at a time, and spreading work over threads.
//!
//! Usage: cargo run --release --target <this computer>

extern crate alloc;

#[path = "../../../src/math/mod.rs"]
mod math;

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

fn main() {
    trig_checks();
    seq_checks();
    sh_checks();
    f4_checks();
    par_checks();
    let (bad, n) = unsafe { (BAD, CHECKS) };
    println!("{} checks, {} failed", n, bad);
    std::process::exit(if bad == 0 { 0 } else { 1 });
}
