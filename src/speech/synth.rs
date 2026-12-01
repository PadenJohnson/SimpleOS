//! A formant synthesizer, as talking computers of the 1980s worked (after Dennis Klatt's
//! 1980 design): a buzz at the voice's pitch through a chain of resonators set to the
//! mouth's resonances (formants) for vowels and other voiced sounds, a nasal branch for m, n
//! and ng, and filtered noise for hissing sounds, breath and the bursts of p, t and k. The
//! sounds' targets are smoothed into each other, the pitch rises on stressed syllables and
//! falls (or, for a question, rises) at the end. 16,000 samples a second.

use alloc::vec;
use alloc::vec::Vec;

use super::text::Phone;

pub const RATE: u32 = 16_000;
/// How loud hissing is against the voice.
const HISS: f32 = 0.06;
/// How loud breath is against the voice.
const BREATH: f32 = 0.045;
const FRAME: usize = 80; // 5 ms
const PI: f32 = core::f32::consts::PI;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Vowel,
    Glide,
    Nasal,
    Fric,
    Aspirate,
    Stop,
    Affricate,
}

/// The noise's colour for hissing sounds and bursts.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hiss {
    None,
    S,
    Sh,
    F,
    Th,
    BurstLip,
    BurstTongue,
    BurstFront,
    BurstBack,
}

impl Hiss {
    /// Peaks (frequency, bandwidth, level in dB) and a flat part (dB).
    fn shape(self) -> (&'static [(f32, f32, f32)], f32) {
        match self {
            Hiss::None => (&[], -99.0),
            Hiss::S => (&[(4700.0, 700.0, 0.0), (6500.0, 1000.0, -6.0)], -28.0),
            Hiss::Sh => (&[(2600.0, 400.0, 0.0), (3500.0, 700.0, -4.0), (5000.0, 1200.0, -14.0)], -30.0),
            Hiss::F => (&[(6800.0, 2000.0, -10.0)], -2.0),
            Hiss::Th => (&[(5200.0, 1600.0, -6.0)], -4.0),
            Hiss::BurstLip => (&[(900.0, 600.0, -8.0)], 0.0),
            Hiss::BurstTongue => (&[(4300.0, 1200.0, 0.0), (3000.0, 800.0, -8.0)], -14.0),
            Hiss::BurstFront => (&[(2700.0, 500.0, 0.0), (3600.0, 700.0, -8.0)], -16.0),
            Hiss::BurstBack => (&[(1700.0, 500.0, 0.0), (2500.0, 700.0, -10.0)], -16.0),
        }
    }
}

pub struct Ph {
    pub code: &'static str,
    pub kind: Kind,
    /// Usual length (ms).
    pub dur: u16,
    /// Formants (Hz), and where they end (diphthongs glide; else the same).
    pub f: [u16; 3],
    pub f_end: [u16; 3],
    /// Loudness of the voice and of the hiss (dB; 0 = none), and whether it's voiced.
    pub av: u8,
    pub af: u8,
    pub hiss: Hiss,
}

macro_rules! ph {
    ($c:expr, $k:ident, $d:expr, [$a:expr, $b:expr, $e:expr], [$a2:expr, $b2:expr, $e2:expr], $av:expr, $af:expr, $h:ident) => {
        Ph { code: $c, kind: Kind::$k, dur: $d, f: [$a, $b, $e], f_end: [$a2, $b2, $e2], av: $av, af: $af, hiss: Hiss::$h }
    };
    ($c:expr, $k:ident, $d:expr, [$a:expr, $b:expr, $e:expr], $av:expr, $af:expr, $h:ident) => {
        Ph { code: $c, kind: Kind::$k, dur: $d, f: [$a, $b, $e], f_end: [$a, $b, $e], av: $av, af: $af, hiss: Hiss::$h }
    };
}

pub static PHONES: &[Ph] = &[
    // Vowels.
    ph!("IY", Vowel, 135, [290, 2280, 3000], 60, 0, None),
    ph!("IH", Vowel, 95, [400, 1950, 2550], 60, 0, None),
    ph!("EH", Vowel, 115, [550, 1800, 2500], 60, 0, None),
    ph!("AE", Vowel, 150, [680, 1720, 2420], 61, 0, None),
    ph!("AA", Vowel, 150, [730, 1100, 2450], 62, 0, None),
    ph!("AH", Vowel, 105, [620, 1200, 2450], 61, 0, None),
    ph!("AO", Vowel, 150, [580, 880, 2450], 61, 0, None),
    ph!("UH", Vowel, 95, [450, 1050, 2250], 60, 0, None),
    ph!("UW", Vowel, 145, [330, 950, 2250], [300, 850, 2250], 60, 0, None),
    ph!("ER", Vowel, 140, [480, 1330, 1650], 60, 0, None),
    ph!("AX", Vowel, 65, [520, 1450, 2500], 57, 0, None),
    ph!("EY", Vowel, 170, [500, 1800, 2500], [330, 2200, 2850], 60, 0, None),
    ph!("AY", Vowel, 190, [720, 1200, 2500], [400, 2000, 2650], 62, 0, None),
    ph!("OY", Vowel, 200, [560, 860, 2450], [380, 1900, 2600], 61, 0, None),
    ph!("AW", Vowel, 190, [720, 1250, 2500], [450, 950, 2350], 62, 0, None),
    ph!("OW", Vowel, 165, [560, 1000, 2400], [420, 850, 2300], 61, 0, None),
    // Glides and liquids.
    ph!("w", Glide, 70, [300, 650, 2200], 55, 0, None),
    ph!("WH", Glide, 75, [300, 650, 2200], 52, 0, None),
    ph!("y", Glide, 65, [280, 2150, 3000], 55, 0, None),
    ph!("r", Glide, 70, [330, 1100, 1450], 56, 0, None),
    ph!("l", Glide, 70, [330, 1050, 2800], 56, 0, None),
    // Nasals.
    ph!("m", Nasal, 80, [270, 1100, 2200], 59, 0, None),
    ph!("n", Nasal, 75, [270, 1650, 2600], 59, 0, None),
    ph!("NG", Nasal, 85, [270, 1500, 2400], 59, 0, None),
    // Hissing sounds (voiced ones have a voice too).
    ph!("f", Fric, 100, [340, 1100, 2300], 0, 58, F),
    ph!("v", Fric, 70, [340, 1100, 2300], 47, 48, F),
    ph!("TH", Fric, 100, [340, 1400, 2550], 0, 56, Th),
    ph!("DH", Fric, 55, [340, 1400, 2550], 48, 44, Th),
    ph!("s", Fric, 105, [320, 1650, 2600], 0, 59, S),
    ph!("z", Fric, 80, [320, 1650, 2600], 46, 54, S),
    ph!("SH", Fric, 110, [300, 1850, 2450], 0, 59, Sh),
    ph!("ZH", Fric, 80, [300, 1850, 2450], 46, 54, Sh),
    ph!("h", Aspirate, 70, [500, 1500, 2500], 0, 0, None),
    // Stops: f is where the formants point while the lips or tongue close.
    ph!("p", Stop, 70, [250, 850, 2150], 0, 58, BurstLip),
    ph!("b", Stop, 55, [250, 850, 2150], 40, 52, BurstLip),
    ph!("t", Stop, 65, [250, 1700, 2650], 0, 58, BurstTongue),
    ph!("d", Stop, 50, [250, 1700, 2650], 40, 54, BurstTongue),
    ph!("k", Stop, 70, [250, 1900, 2600], 0, 58, BurstBack),
    ph!("g", Stop, 55, [250, 1900, 2600], 40, 54, BurstBack),
    ph!("CH", Affricate, 140, [300, 1850, 2450], 0, 58, Sh),
    ph!("j", Affricate, 110, [300, 1850, 2450], 44, 54, Sh),
];

pub fn find(code: &str) -> Option<u8> {
    PHONES.iter().position(|p| p.code == code).map(|i| i as u8)
}

pub fn is_vowel(p: u8) -> bool {
    PHONES.get(p as usize).is_some_and(|x| x.kind == Kind::Vowel)
}

/// How the voice sounds: its pitch (Hz), the speed (1 = normal, bigger = slower) and a
/// formant scale (above 1 for a smaller, higher voice).
#[derive(Clone, Copy, Debug)]
pub struct Voice {
    pub pitch: f32,
    pub slow: f32,
    pub size: f32,
}

impl Voice {
    pub const LOWER: Voice = Voice { pitch: 112.0, slow: 1.0, size: 1.0 };
    pub const HIGHER: Voice = Voice { pitch: 195.0, slow: 1.0, size: 1.13 };
}

/// A stretch with steady targets.
#[derive(Clone, Copy)]
struct Seg {
    ms: f32,
    f: [f32; 3],
    av: f32,
    ah: f32,
    af: f32,
    hiss: Hiss,
    nasal: f32,
    /// Pitch above the sentence's line (1 = on it), for stressed vowels.
    accent: f32,
    /// A vowel (pitch is placed on these), and the last stressed one.
    vowel: bool,
    /// Bursts: keep the edges sharp.
    sharp: bool,
}

fn fl(f: [u16; 3]) -> [f32; 3] {
    [f[0] as f32, f[1] as f32, f[2] as f32]
}

fn silence(ms: f32, f: [f32; 3]) -> Seg {
    Seg { ms, f, av: 0.0, ah: 0.0, af: 0.0, hiss: Hiss::None, nasal: 0.0, accent: 0.0, vowel: false, sharp: false }
}

/// The sentence's sounds as stretches with targets and lengths.
fn segments(phones: &[Phone], v: &Voice) -> Vec<Seg> {
    let mut segs = vec![silence(60.0, [500.0, 1500.0, 2500.0])];
    let n = phones.len();
    let last_vowel = (0..n).rev().find(|&i| is_vowel(phones[i].p));
    let last_word = (0..n).rev().find(|&i| phones[i].word_start).unwrap_or(0);
    let next_ph = |i: usize| phones.get(i + 1).map(|p| &PHONES[p.p as usize]);
    for (i, ph) in phones.iter().enumerate() {
        let p = &PHONES[ph.p as usize];
        let mut ms = p.dur as f32 * v.slow;
        if p.kind == Kind::Vowel {
            ms *= if ph.stress { 1.2 } else { 0.72 };
            // Vowels are clipped before voiceless consonants and drawn out before voiced
            // ones (the main cue for "bet" against "bed").
            match next_ph(i) {
                Some(q) if matches!(q.kind, Kind::Stop | Kind::Fric | Kind::Affricate) && q.av == 0 => ms *= 0.78,
                Some(q) if matches!(q.kind, Kind::Stop | Kind::Fric | Kind::Affricate) => ms *= 1.15,
                _ => {}
            }
            if Some(i) == last_vowel {
                ms *= 1.35;
            }
        }
        if i >= last_word {
            ms *= 1.12;
        }
        // Before a pause the sound is drawn out a little.
        if ph.pause > 0 {
            ms *= 1.2;
        }
        let f = fl(p.f);
        let nxt = next_ph(i);
        let before_vowel = nxt.is_some_and(|q| matches!(q.kind, Kind::Vowel | Kind::Glide));
        let accent = if ph.stress { 1.0 } else { 0.0 };
        match p.kind {
            Kind::Vowel => {
                let base = Seg { ms, f, av: p.av as f32, ah: 0.0, af: 0.0, hiss: Hiss::None, nasal: 0.0, accent, vowel: true, sharp: false };
                if p.f_end != p.f {
                    segs.push(Seg { ms: ms * 0.55, ..base });
                    segs.push(Seg { ms: ms * 0.45, f: fl(p.f_end), ..base });
                } else {
                    segs.push(base);
                }
            }
            Kind::Glide => {
                let ah = if p.code == "WH" { 48.0 } else { 0.0 };
                segs.push(Seg { ms, f, av: p.av as f32, ah, af: 0.0, hiss: Hiss::None, nasal: 0.0, accent: 0.0, vowel: false, sharp: false });
            }
            Kind::Nasal => segs.push(Seg { ms, f, av: p.av as f32, ah: 0.0, af: 0.0, hiss: Hiss::None, nasal: 1.0, accent: 0.0, vowel: false, sharp: false }),
            Kind::Fric => segs.push(Seg { ms, f, av: p.av as f32, ah: 0.0, af: p.af as f32, hiss: p.hiss, nasal: 0.0, accent: 0.0, vowel: false, sharp: false }),
            Kind::Aspirate => {
                // h takes the shape of the vowel after it.
                let f = nxt.map(|q| fl(q.f)).unwrap_or(f);
                segs.push(Seg { ms, f, av: 0.0, ah: 56.0, af: 0.0, hiss: Hiss::None, nasal: 0.0, accent: 0.0, vowel: false, sharp: false });
            }
            Kind::Stop | Kind::Affricate => {
                let voiced = p.av > 0;
                // Where the tongue points for k and g depends on the vowel after.
                let mut f = f;
                let mut hiss = p.hiss;
                if matches!(p.code, "k" | "g") {
                    let front = nxt.is_some_and(|q| q.f[1] > 1500);
                    f[1] = if front { 2200.0 } else { 1400.0 };
                    hiss = if front { Hiss::BurstFront } else { Hiss::BurstBack };
                }
                let closure = if p.kind == Kind::Affricate { ms * 0.4 } else { ms };
                let mut c = silence(closure, f);
                if voiced {
                    // The voice goes on quietly behind the closed lips (a "voice bar").
                    c.av = 38.0;
                    c.f = [200.0, f[1], f[2]];
                }
                segs.push(c);
                if p.kind == Kind::Affricate {
                    let fr = Seg { ms: ms * 0.6, f, av: p.av as f32, ah: 0.0, af: p.af as f32, hiss, nasal: 0.0, accent: 0.0, vowel: false, sharp: true };
                    segs.push(Seg { ms: 8.0, af: p.af as f32 - 4.0, hiss: Hiss::BurstTongue, ..fr });
                    segs.push(fr);
                } else {
                    // The release: a short burst, then (for p, t, k before a vowel) breath.
                    let burst = if before_vowel || nxt.is_none() { p.af as f32 } else { p.af as f32 - 8.0 };
                    segs.push(Seg { ms: if voiced { 9.0 } else { 12.0 }, f, av: if voiced { 36.0 } else { 0.0 }, ah: 0.0, af: burst, hiss, nasal: 0.0, accent: 0.0, vowel: false, sharp: true });
                    if !voiced && (before_vowel || nxt.is_none()) {
                        let to = nxt.map(|q| fl(q.f)).unwrap_or(f);
                        let stressed = phones.get(i + 1).is_some_and(|q| q.stress);
                        segs.push(Seg { ms: if before_vowel { if stressed { 65.0 } else { 45.0 } } else { 30.0 } * libm::sqrtf(v.slow), f: [(to[0] + 250.0) / 2.0, (to[1] + f[1]) / 2.0, (to[2] + f[2]) / 2.0], av: 0.0, ah: 58.0, af: 0.0, hiss: Hiss::None, nasal: 0.0, accent: 0.0, vowel: false, sharp: true });
                    }
                }
            }
        }
        if ph.pause > 0 {
            let f = segs.last().map(|s| s.f).unwrap_or(f);
            segs.push(silence(ph.pause as f32 * v.slow, f));
        }
    }
    let f = segs.last().map(|s| s.f).unwrap_or([500.0, 1500.0, 2500.0]);
    segs.push(silence(160.0, f));
    segs
}

/// A two-pole resonator (and, with `anti`, its inverse: a notch).
#[derive(Clone, Copy, Default)]
struct Res {
    a: f32,
    b: f32,
    c: f32,
    z1: f32,
    z2: f32,
}

impl Res {
    fn coef(f: f32, bw: f32) -> (f32, f32, f32) {
        let sr = RATE as f32;
        let r = libm::expf(-PI * bw / sr);
        let c = -r * r;
        let b = 2.0 * r * libm::cosf(2.0 * PI * f / sr);
        (1.0 - b - c, b, c)
    }
    fn set(&mut self, f: f32, bw: f32) {
        (self.a, self.b, self.c) = Res::coef(f, bw);
    }
    /// Set with a gain of 1 at its peak (for the hiss filters).
    fn set_peak(&mut self, f: f32, bw: f32) {
        let (a, b, c) = Res::coef(f, bw);
        let w = 2.0 * PI * f / RATE as f32;
        // |1 - b e^-jw - c e^-2jw|
        let re = 1.0 - b * libm::cosf(w) - c * libm::cosf(2.0 * w);
        let im = b * libm::sinf(w) + c * libm::sinf(2.0 * w);
        let mag = libm::sqrtf(re * re + im * im).max(1e-9);
        self.a = mag;
        let _ = a;
        self.b = b;
        self.c = c;
    }
    fn run(&mut self, x: f32) -> f32 {
        let y = self.a * x + self.b * self.z1 + self.c * self.z2;
        self.z2 = self.z1;
        self.z1 = y;
        y
    }
    /// As a notch: y = (x - b x1 - c x2) / a.
    fn run_anti(&mut self, x: f32) -> f32 {
        let y = (x - self.b * self.z1 - self.c * self.z2) / self.a;
        self.z2 = self.z1;
        self.z1 = x;
        y
    }
}

fn db(v: f32) -> f32 {
    if v <= 0.0 {
        0.0
    } else {
        libm::powf(10.0, (v - 60.0) / 20.0)
    }
}

/// Moving average over `w` frames, `passes` times.
fn smooth(v: &mut [f32], w: usize, passes: usize) {
    let n = v.len();
    if n == 0 || w < 2 {
        return;
    }
    let h = w / 2;
    let mut tmp = vec![0.0f32; n];
    for _ in 0..passes {
        let mut sum = 0.0f32;
        let mut cnt = 0usize;
        // Running window over [i-h, i+h].
        for j in 0..=h.min(n - 1) {
            sum += v[j];
            cnt += 1;
        }
        for i in 0..n {
            tmp[i] = sum / cnt as f32;
            if i + h + 1 < n {
                sum += v[i + h + 1];
                cnt += 1;
            }
            if i >= h {
                sum -= v[i - h];
                cnt -= 1;
            }
        }
        v.copy_from_slice(&tmp);
    }
}

/// A sentence's sounds into samples (16 kHz, mono).
pub fn render(phones: &[Phone], question: bool, v: &Voice) -> Vec<i16> {
    let segs = segments(phones, v);
    // Frame tracks.
    let mut fr: [Vec<f32>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let (mut av, mut ah, mut af, mut nas, mut acc) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut hiss = Vec::new();
    let mut sharp = Vec::new();
    let mut voweled = Vec::new();
    let mut t = 0.0f32;
    let mut frames = 0usize;
    for s in &segs {
        t += s.ms;
        let until = (libm::roundf(t / 5.0) as usize).max(frames + 1);
        while frames < until {
            for k in 0..3 {
                fr[k].push(s.f[k] * v.size);
            }
            av.push(db(s.av));
            ah.push(db(s.ah));
            af.push(db(s.af));
            nas.push(s.nasal);
            acc.push(s.accent);
            hiss.push(s.hiss);
            sharp.push(s.sharp);
            voweled.push(s.vowel);
            frames += 1;
        }
    }
    let n = frames;
    for k in 0..3 {
        smooth(&mut fr[k], 11, 2);
    }
    let af_raw = af.clone();
    smooth(&mut av, 3, 1);
    smooth(&mut ah, 3, 1);
    smooth(&mut af, 3, 1);
    for i in 0..n {
        if sharp[i] {
            af[i] = af_raw[i];
        }
    }
    smooth(&mut nas, 5, 1);
    // Pitch: a line falling through the sentence, a rise on stressed vowels, and the end
    // falling (or rising for a question).
    let last_acc = (0..n).rev().find(|&i| acc[i] > 0.0 && voweled[i]).unwrap_or(n.saturating_sub(1));
    let end_voice = (0..n).rev().find(|&i| av[i] > 0.01).unwrap_or(n.saturating_sub(1));
    let mut f0 = vec![0.0f32; n];
    for i in 0..n {
        let x = i as f32 / n.max(1) as f32;
        let mut m = 1.08 - 0.16 * x + 0.17 * acc[i];
        if i > last_acc && end_voice > last_acc {
            let y = (i - last_acc) as f32 / (end_voice - last_acc).max(1) as f32;
            m = if question { m + 0.4 * y.min(1.0) } else { m - 0.25 * y.min(1.0) };
        }
        f0[i] = v.pitch * m;
    }
    smooth(&mut f0, 9, 3);

    // The synthesizer.
    let mut out = vec![0.0f32; n * FRAME];
    // Tilt: the flow's corners rounded (a gentle low pass).
    let mut rgp = Res::default();
    rgp.set(0.0, 2000.0);
    let mut rgz = Res::default();
    rgz.set(1500.0, 6000.0);
    let (mut np, mut nz) = (Res::default(), Res::default());
    np.set(270.0, 100.0);
    let mut cas = [Res::default(); 5];
    let mut par: Vec<Res> = Vec::new();
    let mut par_gain: Vec<f32> = Vec::new();
    let mut bypass = 0.0f32;
    let mut cur_hiss = Hiss::None;
    let mut phase = 0.0f32;
    let mut seed = 0x1234_5678u32;
    let mut prev_noise = 0.0f32;
    let mut jitter = 1.0f32;
    for i in 0..n {
        // Coefficients for this frame.
        // Nasals: a strong low resonance (the nose) and the mouth's damped.
        cas[0].set(fr[0][i], 60.0 + nas[i] * 40.0);
        cas[1].set(fr[1][i], 90.0 + nas[i] * 250.0);
        cas[2].set(fr[2][i], 150.0 + nas[i] * 250.0);
        cas[3].set(3500.0 * v.size, 250.0);
        cas[4].set(4500.0 * v.size, 300.0);
        // No nasal: the zero sits on the nasal pole and cancels it.
        nz.set(270.0 + 200.0 * nas[i], 100.0);
        if hiss[i] != cur_hiss {
            cur_hiss = hiss[i];
            let (peaks, flat) = cur_hiss.shape();
            par = peaks.iter().map(|&(f, bw, _)| {
                let mut r = Res::default();
                r.set_peak(f * v.size.min(1.08), bw);
                r
            }).collect();
            par_gain = peaks.iter().map(|&(_, _, g)| libm::powf(10.0, g / 20.0)).collect();
            bypass = libm::powf(10.0, flat / 20.0);
        }
        let (a_v, a_h, a_f) = (av[i], ah[i], af[i]);

        for s in 0..FRAME {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let r = (seed >> 9) as f32 / (1u32 << 23) as f32 * 2.0 - 1.0;
            let noise = (r + prev_noise) * 0.5;
            prev_noise = r;
            // The voice: the change in air flow through the vocal folds (Klatt's 1988 model:
            // open for 60% of each period, flow a*t^2 - b*t^3), softened at the top.
            phase += f0[i] * jitter / RATE as f32;
            if phase >= 1.0 {
                phase -= 1.0;
                jitter = 1.0 + 0.012 * r;
            }
            const OQ: f32 = 0.6;
            let dflow = if phase < OQ {
                let t = phase / OQ;
                2.0 * t - 3.0 * t * t
            } else {
                0.0
            };
            let glot = rgz.run_anti(rgp.run(dflow)) * a_v * 3.0;
            // A little breath in the voice, and aspiration.
            let breath = noise * (a_h * BREATH + a_v * 0.01);
            let mut x = glot + breath;
            x = np.run(x);
            x = nz.run_anti(x);
            for r in cas.iter_mut() {
                x = r.run(x);
            }
            // (The flow's change already includes the mouth's radiation.)
            let c = x;
            let mut h = 0.0;
            if a_f > 0.0 {
                let fx = noise * a_f;
                for (r, g) in par.iter_mut().zip(&par_gain) {
                    h += r.run(fx) * g;
                }
                h += fx * bypass;
            } else {
                for r in par.iter_mut() {
                    r.run(0.0);
                }
            }
            out[i * FRAME + s] = c + h * HISS;
        }
    }
    // Loudness: the same for every sentence.
    let rms = libm::sqrtf(out.iter().map(|x| x * x).sum::<f32>() / out.len().max(1) as f32).max(1e-6);
    let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs())).max(1e-6);
    let gain = (0.16 / rms).min(0.9 / peak);
    out.iter().map(|x| (x * gain * 32767.0).clamp(-32767.0, 32767.0) as i16).collect()
}
