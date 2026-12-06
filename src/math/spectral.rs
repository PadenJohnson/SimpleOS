//! A sound as its spectrum over time: short stretches (windowed by a Hann window) turned into
//! frequencies by the FFT (`fft::Fft`), and back, overlapping, so nothing is lost
//! (a short-time Fourier transform).
//!
//! - `Spectrum`: one stretch's power at each frequency, and that gathered into bands spaced
//!   as the ear spaces notes (for a music player's moving bars).
//! - `reduce_noise`: steady noise (tape hiss, a fan's hum, a room's rush) taken out: its
//!   spectrum learnt from the quietest stretches, then at each frequency of each stretch
//!   only what stands above it kept (a Wiener-like gain), the gains smoothed over time and
//!   frequency so what's left doesn't warble ("musical noise"), and never taken below a
//!   floor (so it stays natural). The gain is Wiener's, ξ/(1 + ξ), with each frequency's
//!   share of signal to noise ξ worked out the decision-directed way (Ephraim and Malah,
//!   1984): mostly what the last stretch was left with, a little what this one has beyond the
//!   noise.

use alloc::vec;
use alloc::vec::Vec;

use super::fft::Fft;

/// The Hann window of `n` points (periodic: overlapping by halves or quarters adds up even).
pub fn hann(n: usize) -> Vec<f32> {
    (0..n).map(|i| 0.5 - 0.5 * libm::cosf(core::f32::consts::TAU * i as f32 / n as f32)).collect()
}

pub struct Spectrum {
    fft: Fft,
    win: Vec<f32>,
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Spectrum {
    /// For stretches of `n` samples (a power of two).
    pub fn new(n: usize) -> Spectrum {
        Spectrum { fft: Fft::new(n), win: hann(n), re: vec![0.0; n], im: vec![0.0; n] }
    }

    pub fn len(&self) -> usize {
        self.win.len()
    }

    /// The power at each of the n/2 + 1 frequencies of a stretch (mono, `n` samples).
    pub fn power(&mut self, x: &[f32], out: &mut [f32]) {
        let n = self.win.len();
        for i in 0..n {
            self.re[i] = x.get(i).copied().unwrap_or(0.0) * self.win[i];
            self.im[i] = 0.0;
        }
        self.fft.run(&mut self.re, &mut self.im, false);
        for k in 0..=n / 2 {
            out[k] = self.re[k] * self.re[k] + self.im[k] * self.im[k];
        }
    }
}

/// The power spectrum (n/2 + 1 values at `rate`) gathered into `bands` from `lo` to `hi` Hz,
/// spaced evenly in pitch; each band's level in dB.
pub fn bands(power: &[f32], rate: f32, bands: usize, lo: f32, hi: f32) -> Vec<f32> {
    let n = (power.len() - 1) * 2;
    let bin = rate / n as f32;
    let ratio = libm::powf(hi / lo, 1.0 / bands as f32);
    (0..bands)
        .map(|b| {
            let (f0, f1) = (lo * libm::powf(ratio, b as f32), lo * libm::powf(ratio, b as f32 + 1.0));
            let (k0, k1) = (((f0 / bin) as usize).max(1), ((f1 / bin) as usize).max(1));
            let k1 = k1.max(k0 + 1).min(power.len());
            let sum: f32 = power[k0.min(power.len() - 1)..k1].iter().sum();
            10.0 * libm::log10f(sum.max(1e-12))
        })
        .collect()
}

/// Steady noise taken out of one channel (`x`, in place), `strength` from 0 to 1 (how far
/// down what's only noise goes: to a tenth of its level at 1). Stretches of 2048 samples
/// overlapping by half, windowed by the Hann window's square root both ways (so the two
/// windows make a Hann, and those add up evenly); worked through once to find the quietest
/// tenth (by their level), once to learn the noise from them, once to take it out, writing
/// each sample back as soon as no stretch still to come covers it (so a long song needs
/// little memory). Returns the noise's level (dB, full scale 0).
pub fn reduce_noise(x: &mut [f32], strength: f32) -> f32 {
    const N: usize = 2048;
    const HOP: usize = N / 2;
    let len = x.len();
    if len < N * 2 {
        return -120.0;
    }
    let fft = Fft::new(N);
    let win: Vec<f32> = hann(N).iter().map(|w| libm::sqrtf(*w)).collect();
    let frames = (len - N) / HOP + 1;
    let bins = N / 2 + 1;
    // The quietest tenth of the stretches, by their level.
    let level: Vec<f32> = (0..frames).map(|f| x[f * HOP..f * HOP + N].iter().map(|v| v * v).sum()).collect();
    let mut order: Vec<usize> = (0..frames).collect();
    order.sort_by(|&a, &b| level[a].partial_cmp(&level[b]).unwrap_or(core::cmp::Ordering::Equal));
    let quiet = &order[..(frames / 10).max(1)];
    let (mut re, mut im) = (vec![0.0f32; N], vec![0.0f32; N]);
    // The noise: each frequency's average power over them.
    let mut noise = vec![0.0f32; bins];
    for &f in quiet {
        for i in 0..N {
            re[i] = x[f * HOP + i] * win[i];
            im[i] = 0.0;
        }
        fft.run(&mut re, &mut im, false);
        for k in 0..bins {
            noise[k] += re[k] * re[k] + im[k] * im[k];
        }
    }
    for v in noise.iter_mut() {
        *v /= quiet.len() as f32;
    }
    // Gains: Wiener's from the decision-directed share of signal to noise, smoothed across
    // neighbouring frequencies, never below the floor.
    let floor = 1.0 - 0.9 * strength.clamp(0.0, 1.0);
    let over = 1.0 + strength;
    // (What the last stretch was left with, over the noise, at each frequency.)
    let mut kept_prev = vec![0.0f32; bins];
    let mut raw = vec![0.0f32; bins];
    let mut gains = vec![0.0f32; bins];
    // What's been added up for the samples not yet written back, and how much window.
    let mut acc = vec![0.0f32; N];
    let mut wacc = vec![0.0f32; N];
    let mut done = 0usize;
    let flush = |x: &mut [f32], acc: &mut [f32], wacc: &mut [f32], upto: usize, done: &mut usize| {
        while *done < upto {
            let k = *done % N;
            if wacc[k] > 0.05 {
                x[*done] = acc[k] / wacc[k];
            }
            acc[k] = 0.0;
            wacc[k] = 0.0;
            *done += 1;
        }
    };
    for f in 0..frames {
        let at = f * HOP;
        flush(x, &mut acc, &mut wacc, at, &mut done);
        for i in 0..N {
            re[i] = x[at + i] * win[i];
            im[i] = 0.0;
        }
        fft.run(&mut re, &mut im, false);
        for k in 0..bins {
            let p = re[k] * re[k] + im[k] * im[k];
            let nk = over * noise[k] + 1e-20;
            let xi = 0.96 * kept_prev[k] + 0.04 * (p / nk - 1.0).max(0.0);
            raw[k] = xi / (1.0 + xi);
            kept_prev[k] = raw[k] * raw[k] * p / nk;
        }
        for k in 0..bins {
            let (l, r) = (raw[k.saturating_sub(1)], raw[(k + 1).min(bins - 1)]);
            gains[k] = (0.25 * l + 0.5 * raw[k] + 0.25 * r).max(floor);
        }
        for k in 0..bins {
            re[k] *= gains[k];
            im[k] *= gains[k];
            if k > 0 && k < N / 2 {
                re[N - k] = re[k];
                im[N - k] = -im[k];
            }
        }
        fft.run(&mut re, &mut im, true);
        for i in 0..N {
            let k = (at + i) % N;
            acc[k] += re[i] / N as f32 * win[i];
            wacc[k] += win[i] * win[i];
        }
    }
    let end = (frames - 1) * HOP + N;
    flush(x, &mut acc, &mut wacc, end, &mut done);
    let total: f32 = noise.iter().sum::<f32>() / (N as f32 * N as f32 * 0.5);
    10.0 * libm::log10f(total.max(1e-12))
}
