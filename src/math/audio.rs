//! Sound's everyday mathematics, at 48,000 samples a second, two channels.
//!
//! - `Biquad`: the second-order filter every equaliser is made of, designed by Robert
//!   Bristow-Johnson's "Audio EQ Cookbook" formulas: low and high pass, a peak or dip at
//!   one frequency, more or less below (low shelf) or above (high shelf) one.
//! - `Loudness`: how loud a sound is as people hear it, measured as broadcasters must
//!   (ITU-R BS.1770-4, EBU R128): each channel weighted by the K curve (a shelf for the
//!   head's effect, a high pass for how little we hear the lowest notes), its mean square
//!   over 400 ms blocks, quiet blocks left out (gated) of the whole. In LUFS: a pop song
//!   about -9, the radio about -16, a film's speech about -24.
//! - `Leveller`: loud and quiet evened out, slowly, by short-term loudness (what radio
//!   stations' processors and TVs' "night mode" do): turned up in quiet passages, down in
//!   loud ones, never past a limit, and not in silence.
//! - `Limiter`: never past full scale: the gain drops at once for a peak, and comes back
//!   gently.
//! - `sinc_table`, `resample`: changing a sound's sample rate with a windowed-sinc filter
//!   (a Kaiser window), as the video and music players need for 44.1 kHz songs, and the
//!   Sound Editor for changing pitch.

use alloc::vec;
use alloc::vec::Vec;

pub const RATE: f32 = 48_000.0;

/// A second-order filter, its state kept for two channels (direct form II transposed).
#[derive(Clone, Copy, Debug)]
pub struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [[f32; 2]; 2],
}

impl Biquad {
    /// From the cookbook's six numbers (divided through by a0).
    pub fn new(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Biquad {
        Biquad { b: [(b0 / a0) as f32, (b1 / a0) as f32, (b2 / a0) as f32], a: [(a1 / a0) as f32, (a2 / a0) as f32], z: [[0.0; 2]; 2] }
    }

    /// Lets everything through unchanged.
    pub fn flat() -> Biquad {
        Biquad::new(1.0, 0.0, 0.0, 1.0, 0.0, 0.0)
    }

    fn parts(f: f64, q: f64, rate: f64) -> (f64, f64, f64) {
        let w = core::f64::consts::TAU * f / rate;
        let (s, c) = (libm::sin(w), libm::cos(w));
        (s, c, s / (2.0 * q))
    }

    pub fn low_pass(f: f64, q: f64, rate: f64) -> Biquad {
        let (_, c, al) = Self::parts(f, q, rate);
        Biquad::new((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0, 1.0 + al, -2.0 * c, 1.0 - al)
    }

    pub fn high_pass(f: f64, q: f64, rate: f64) -> Biquad {
        let (_, c, al) = Self::parts(f, q, rate);
        Biquad::new((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0, 1.0 + al, -2.0 * c, 1.0 - al)
    }

    /// `db` more (or less) round `f`, over a width set by `q`.
    pub fn peak(f: f64, q: f64, db: f64, rate: f64) -> Biquad {
        let (_, c, al) = Self::parts(f, q, rate);
        let a = libm::pow(10.0, db / 40.0);
        Biquad::new(1.0 + al * a, -2.0 * c, 1.0 - al * a, 1.0 + al / a, -2.0 * c, 1.0 - al / a)
    }

    /// `db` more (or less) below `f` (the shelf's slope 1, as steep as it can be without a
    /// bump).
    pub fn low_shelf(f: f64, db: f64, rate: f64) -> Biquad {
        let (s, c, _) = Self::parts(f, 1.0, rate);
        let a = libm::pow(10.0, db / 40.0);
        let al = s / 2.0 * libm::sqrt(2.0);
        let r = 2.0 * libm::sqrt(a) * al;
        Biquad::new(a * ((a + 1.0) - (a - 1.0) * c + r), 2.0 * a * ((a - 1.0) - (a + 1.0) * c), a * ((a + 1.0) - (a - 1.0) * c - r), (a + 1.0) + (a - 1.0) * c + r, -2.0 * ((a - 1.0) + (a + 1.0) * c), (a + 1.0) + (a - 1.0) * c - r)
    }

    /// `db` more (or less) above `f`.
    pub fn high_shelf(f: f64, db: f64, rate: f64) -> Biquad {
        let (s, c, _) = Self::parts(f, 1.0, rate);
        let a = libm::pow(10.0, db / 40.0);
        let al = s / 2.0 * libm::sqrt(2.0);
        let r = 2.0 * libm::sqrt(a) * al;
        Biquad::new(a * ((a + 1.0) + (a - 1.0) * c + r), -2.0 * a * ((a - 1.0) + (a + 1.0) * c), a * ((a + 1.0) + (a - 1.0) * c - r), (a + 1.0) - (a - 1.0) * c + r, 2.0 * ((a - 1.0) - (a + 1.0) * c), (a + 1.0) - (a - 1.0) * c - r)
    }

    /// One sample of channel `ch` through.
    #[inline]
    pub fn run(&mut self, x: f32, ch: usize) -> f32 {
        let z = &mut self.z[ch];
        let y = self.b[0] * x + z[0];
        z[0] = self.b[1] * x - self.a[0] * y + z[1];
        z[1] = self.b[2] * x - self.a[1] * y;
        y
    }

    /// How much it changes the level at `f` (1: not at all), from its formula.
    pub fn gain_at(&self, f: f64, rate: f64) -> f64 {
        let w = core::f64::consts::TAU * f / rate;
        // H(z) at z = e^(iw): numerator and denominator as complex numbers.
        let at = |c: [f64; 3]| {
            let re = c[0] + c[1] * libm::cos(w) + c[2] * libm::cos(2.0 * w);
            let im = -c[1] * libm::sin(w) - c[2] * libm::sin(2.0 * w);
            libm::sqrt(re * re + im * im)
        };
        at([self.b[0] as f64, self.b[1] as f64, self.b[2] as f64]) / at([1.0, self.a[0] as f64, self.a[1] as f64])
    }

    /// Forget the sound so far.
    pub fn clear(&mut self) {
        self.z = [[0.0; 2]; 2];
    }
}

/// BS.1770's K weighting at 48 kHz, its two stages as the standard gives them.
pub fn k_weighting() -> [Biquad; 2] {
    [
        Biquad::new(1.535_124_859_586_97, -2.691_696_189_406_38, 1.198_392_810_852_85, 1.0, -1.690_659_293_182_41, 0.732_480_774_215_85),
        Biquad::new(1.0, -2.0, 1.0, 1.0, -1.990_047_454_833_98, 0.990_072_250_366_21),
    ]
}

/// Loudness in LUFS from a mean square (both channels' added).
#[inline]
pub fn lufs(ms: f64) -> f64 {
    -0.691 + 10.0 * libm::log10(ms.max(1e-20))
}

/// Measuring loudness as BS.1770 does: blocks of 400 ms every 100 ms.
pub struct Loudness {
    k: [Biquad; 2],
    /// The 100 ms part being added up (mean square so far, frames in it), and the last
    /// thirty parts' mean squares (three seconds).
    part: (f64, usize),
    parts: Vec<f64>,
    /// Every 400 ms block's mean square, for the whole's loudness.
    blocks: Vec<f64>,
}

impl Loudness {
    pub fn new() -> Loudness {
        Loudness { k: k_weighting(), part: (0.0, 0), parts: Vec::new(), blocks: Vec::new() }
    }

    /// Interleaved stereo frames, full scale 1.
    pub fn push(&mut self, pcm: &[f32]) {
        const PART: usize = 4800;
        for f in pcm.chunks_exact(2) {
            let mut sum = 0.0f64;
            for ch in 0..2 {
                let k0 = self.k[0].run(f[ch], ch);
                let y = self.k[1].run(k0, ch) as f64;
                sum += y * y;
            }
            self.part.0 += sum;
            self.part.1 += 1;
            if self.part.1 == PART {
                self.parts.push(self.part.0 / PART as f64);
                self.part = (0.0, 0);
                let n = self.parts.len();
                if n >= 4 {
                    self.blocks.push(self.parts[n - 4..].iter().sum::<f64>() / 4.0);
                }
                if n > 30 {
                    self.parts.remove(0);
                }
            }
        }
    }

    /// The last 400 ms (momentary loudness).
    pub fn momentary(&self) -> f64 {
        let n = self.parts.len();
        if n < 4 {
            return -70.0;
        }
        lufs(self.parts[n - 4..].iter().sum::<f64>() / 4.0)
    }

    /// The last three seconds (short-term loudness).
    pub fn short_term(&self) -> f64 {
        if self.parts.is_empty() {
            return -70.0;
        }
        lufs(self.parts.iter().sum::<f64>() / self.parts.len() as f64)
    }

    /// The whole so far (integrated loudness): blocks quieter than -70 LUFS left out, then
    /// those more than 10 LU quieter than the rest's average.
    pub fn integrated(&self) -> f64 {
        let loud: Vec<f64> = self.blocks.iter().copied().filter(|&m| lufs(m) > -70.0).collect();
        if loud.is_empty() {
            return -70.0;
        }
        let gate = lufs(loud.iter().sum::<f64>() / loud.len() as f64) - 10.0;
        let kept: Vec<f64> = loud.into_iter().filter(|&m| lufs(m) > gate).collect();
        if kept.is_empty() {
            return -70.0;
        }
        lufs(kept.iter().sum::<f64>() / kept.len() as f64)
    }
}

impl Default for Loudness {
    fn default() -> Self {
        Self::new()
    }
}

/// Never past full scale (or `ceiling` of it): for each sample the gain drops at once to keep
/// the louder channel under, then comes back over about a tenth of a second.
pub struct Limiter {
    pub ceiling: f32,
    env: f32,
    back: f32,
}

impl Limiter {
    pub fn new(ceiling: f32) -> Limiter {
        Limiter { ceiling, env: 0.0, back: libm::expf(-1.0 / (0.1 * RATE)) }
    }

    #[inline]
    pub fn run(&mut self, l: f32, r: f32) -> (f32, f32) {
        let peak = l.abs().max(r.abs());
        self.env = peak.max(self.env * self.back);
        if self.env > self.ceiling {
            let g = self.ceiling / self.env;
            (l * g, r * g)
        } else {
            (l, r)
        }
    }
}

/// Loud and quiet evened out: the gain follows `target` less the loudness of the last second
/// and a half (K-weighted, as `Loudness`), at most `most` dB up or down, quickly down and
/// slowly up, held in near-silence (so a pause isn't turned up into hiss).
pub struct Leveller {
    k: [Biquad; 2],
    /// The mean square, smoothed over about 1.5 s; the gain now (dB).
    ms: f64,
    pub gain_db: f32,
    pub target: f32,
    pub most: f32,
}

impl Leveller {
    pub fn new(target: f32, most: f32) -> Leveller {
        Leveller { k: k_weighting(), ms: 0.0, gain_db: 0.0, target, most }
    }

    /// Interleaved stereo frames (full scale 1), in place.
    pub fn run(&mut self, pcm: &mut [f32]) {
        let frames = pcm.len() / 2;
        if frames == 0 {
            return;
        }
        let mut sum = 0.0f64;
        for f in pcm.chunks_exact(2) {
            for ch in 0..2 {
                let k0 = self.k[0].run(f[ch], ch);
                let y = self.k[1].run(k0, ch) as f64;
                sum += y * y;
            }
        }
        let block = sum / frames as f64;
        let secs = frames as f64 / RATE as f64;
        let keep = libm::exp(-secs / 1.5);
        self.ms = self.ms * keep + block * (1.0 - keep);
        let loud = lufs(self.ms) as f32;
        let from = self.gain_db;
        if loud > -50.0 {
            let want = (self.target - loud).clamp(-self.most, self.most);
            // Down within half a second, up over four.
            let tau = if want < self.gain_db { 0.5 } else { 4.0 };
            let k = 1.0 - libm::expf(-(secs as f32) / tau);
            self.gain_db += (want - self.gain_db) * k;
        }
        // The change spread over the block, so it never clicks.
        let (g0, g1) = (libm::powf(10.0, from / 20.0), libm::powf(10.0, self.gain_db / 20.0));
        for (i, f) in pcm.chunks_exact_mut(2).enumerate() {
            let g = g0 + (g1 - g0) * i as f32 / frames as f32;
            f[0] *= g;
            f[1] *= g;
        }
    }
}

/// A windowed-sinc filter's weights for changing rate: `taps` input samples to each output
/// one, for `phases` + 1 places between two input samples; cut off at `cutoff` cycles per
/// input sample (just under half the lower rate's), a Kaiser window (β 8, about 80 dB), each
/// place's weights adding up to 1 so steady levels pass unchanged.
pub fn sinc_table(cutoff: f64, taps: usize, phases: usize) -> Vec<f32> {
    let beta = 8.0;
    let i0 = |x: f64| {
        // The zeroth-order modified Bessel function, by its series.
        let (mut sum, mut term, mut k) = (1.0f64, 1.0f64, 1.0f64);
        while term > 1e-12 * sum {
            term *= (x / (2.0 * k)) * (x / (2.0 * k));
            sum += term;
            k += 1.0;
        }
        sum
    };
    let norm = i0(beta);
    let mut coef = vec![0f32; (phases + 1) * taps];
    let mut row = vec![0f64; taps];
    for p in 0..=phases {
        let frac = p as f64 / phases as f64;
        let mut sum = 0.0;
        for (t, v) in row.iter_mut().enumerate() {
            let d = (t as f64 - (taps / 2 - 1) as f64) - frac;
            let x = 2.0 * cutoff * d;
            let sinc = if x.abs() < 1e-9 { 1.0 } else { libm::sin(core::f64::consts::PI * x) / (core::f64::consts::PI * x) };
            let w = d / (taps as f64 / 2.0);
            let win = if w.abs() >= 1.0 { 0.0 } else { i0(beta * libm::sqrt(1.0 - w * w)) / norm };
            *v = 2.0 * cutoff * sinc * win;
            sum += *v;
        }
        for t in 0..taps {
            coef[p * taps + t] = (row[t] / sum) as f32;
        }
    }
    coef
}

/// Interleaved stereo `pcm` (full scale 1) with `step` input samples to each output sample
/// (2: half as long, everything an octave up), through `sinc_table`.
pub fn resample(pcm: &[f32], step: f64) -> Vec<f32> {
    const TAPS: usize = 32;
    const PHASES: usize = 128;
    let coef = sinc_table(0.5 * (1.0 / step).min(1.0) * 0.92, TAPS, PHASES);
    let frames = pcm.len() / 2;
    let out_n = (frames as f64 / step) as usize;
    let mut out = Vec::with_capacity(out_n * 2);
    let at = |j: i64, ch: usize| if j >= 0 && (j as usize) < frames { pcm[j as usize * 2 + ch] } else { 0.0 };
    for k in 0..out_n {
        let pos = k as f64 * step;
        let i = pos as i64;
        let pf = (pos - i as f64) * PHASES as f64;
        let p0 = (pf as usize).min(PHASES - 1);
        let a = (pf - p0 as f64) as f32;
        let (c0, c1) = (&coef[p0 * TAPS..(p0 + 1) * TAPS], &coef[(p0 + 1) * TAPS..(p0 + 2) * TAPS]);
        let first = i - (TAPS as i64 / 2 - 1);
        let (mut l, mut r) = (0f32, 0f32);
        for t in 0..TAPS {
            let w = c0[t] + a * (c1[t] - c0[t]);
            l += at(first + t as i64, 0) * w;
            r += at(first + t as i64, 1) * w;
        }
        out.push(l);
        out.push(r);
    }
    out
}

/// i16 samples to full-scale-1 floats, and back (clamped).
pub fn to_f32(pcm: &[i16]) -> Vec<f32> {
    pcm.iter().map(|&s| s as f32 * (1.0 / 32768.0)).collect()
}

pub fn to_i16(pcm: &[f32]) -> Vec<i16> {
    pcm.iter().map(|&s| libm::roundf(s * 32768.0).clamp(-32768.0, 32767.0) as i16).collect()
}
