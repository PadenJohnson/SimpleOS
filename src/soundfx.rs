//! How everything sounds: bass, treble, clearer voices and evening out loud and quiet, for all
//! Solon plays (music, videos, reading aloud, the recorder), on its way to the speakers
//! (`hda::queue`). Made of the mathematics core's filters, leveller and limiter
//! (`math::audio`); the limiter keeps a boost from ever clipping. With everything at
//! normal, the sound goes through untouched.

use alloc::vec::Vec;
use spin::Mutex;

use crate::math::audio::{Biquad, Leveller, Limiter, RATE};

/// The choices (Settings > Sound): bass and treble in dB, a lift where speech is clearest,
/// and the leveller.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Tone {
    pub bass: f32,
    pub treble: f32,
    pub voices: bool,
    pub even: bool,
}

struct Fx {
    tone: Tone,
    filters: Vec<Biquad>,
    level: Leveller,
    limit: Limiter,
}

static FX: Mutex<Option<Fx>> = Mutex::new(None);

impl Fx {
    fn new(tone: Tone) -> Fx {
        let r = RATE as f64;
        let mut filters = Vec::new();
        if tone.bass != 0.0 {
            filters.push(Biquad::low_shelf(120.0, tone.bass as f64, r));
        }
        if tone.treble != 0.0 {
            filters.push(Biquad::high_shelf(6000.0, tone.treble as f64, r));
        }
        if tone.voices {
            // Speech's consonants (2 to 4 kHz) up, the boom below 200 Hz that muddies it down.
            filters.push(Biquad::peak(2800.0, 0.9, 6.0, r));
            filters.push(Biquad::low_shelf(200.0, -4.0, r));
        }
        Fx { tone, filters, level: Leveller::new(-20.0, 12.0), limit: Limiter::new(0.97) }
    }
}

/// Use these choices from now on.
pub fn set(tone: Tone) {
    let mut g = FX.lock();
    if g.as_ref().is_none_or(|f| f.tone != tone) {
        *g = Some(Fx::new(tone));
        kprintln!("sound: bass {:+} dB, treble {:+} dB, clearer voices {}, evening out {}", tone.bass, tone.treble, tone.voices, tone.even);
    }
}

/// A new sound starts: what the filters remember of the last one forgotten (else its tail
/// would click into the new one).
pub fn reset() {
    let mut g = FX.lock();
    if let Some(f) = g.as_mut() {
        let tone = f.tone;
        let gain = f.level.gain_db;
        *f = Fx::new(tone);
        // (The leveller keeps its gain: the next song starts where the last left off.)
        f.level.gain_db = gain;
    }
}

/// The sound changed as chosen (None: nothing to change, play it as it is).
pub fn process(pcm: &[i16]) -> Option<Vec<i16>> {
    let mut g = FX.lock();
    let f = g.as_mut()?;
    if f.filters.is_empty() && !f.tone.even {
        return None;
    }
    let mut x = crate::math::audio::to_f32(pcm);
    for b in f.filters.iter_mut() {
        for s in x.chunks_exact_mut(2) {
            s[0] = b.run(s[0], 0);
            s[1] = b.run(s[1], 1);
        }
    }
    if f.tone.even {
        f.level.run(&mut x);
    }
    for s in x.chunks_exact_mut(2) {
        let (l, r) = f.limit.run(s[0], s[1]);
        s[0] = l;
        s[1] = r;
    }
    Some(crate::math::audio::to_i16(&x))
}

/// Boot option "selftest=sound": the sound mathematics with this processor's own vector
/// instructions: a filter as its formula says, BS.1770's own loudness check, a tone resampled
/// cleanly, slower and faster at the same pitch, a click mended; and the whole stage (bass
/// up, voices clearer, evened out) never past full scale.
pub fn self_test() -> Result<alloc::string::String, alloc::string::String> {
    use alloc::format;
    use crate::math::audio::{resample, Biquad, Loudness};
    let tau = core::f32::consts::TAU;
    let pk = Biquad::peak(1000.0, 1.0, 6.0, 48_000.0);
    let g = 20.0 * libm::log10(pk.gain_at(1000.0, 48_000.0));
    if (g - 6.0).abs() > 0.05 {
        return Err(format!("a +6 dB peak is {:.2} dB", g));
    }
    let mut m = Loudness::new();
    let one: Vec<f32> = (0..48_000 * 3).flat_map(|i| [libm::sinf(tau * 997.0 * i as f32 / 48_000.0), 0.0]).collect();
    m.push(&one);
    let l = m.integrated();
    if (l + 3.01).abs() > 0.05 {
        return Err(format!("BS.1770's check reads {:.2} LUFS", l));
    }
    let src: Vec<f32> = (0..22_050).flat_map(|i| { let v = 0.5 * libm::sinf(tau * 1000.0 * i as f32 / 44_100.0); [v, v] }).collect();
    let out = resample(&src, 44_100.0 / 48_000.0);
    let (mut e, mut s) = (0.0f64, 0.0f64);
    for i in 2000..20_000 {
        let want = 0.5 * libm::sin(core::f64::consts::TAU * 1000.0 * i as f64 / 48_000.0);
        e += (out[i * 2] as f64 - want) * (out[i * 2] as f64 - want);
        s += want * want;
    }
    let snr = 10.0 * libm::log10(s / e.max(1e-30));
    if snr < 70.0 {
        return Err(format!("a resampled tone is {:.1} dB clean", snr));
    }
    // Slower: as long as asked, the same pitch (counted by the zero crossings).
    let tone: Vec<f32> = (0..96_000).flat_map(|i| { let v = 0.5 * libm::sinf(tau * 440.0 * i as f32 / 48_000.0); [v, v] }).collect();
    let slow = crate::math::stretch::stretch(&tone, 0.8);
    let mid = &slow[20_000..slow.len() - 40_000];
    let crossings = mid.chunks_exact(2).zip(mid.chunks_exact(2).skip(1)).filter(|(a, b)| (a[0] < 0.0) != (b[0] < 0.0)).count();
    let hz = crossings as f32 / 2.0 / ((mid.len() / 2) as f32 / 48_000.0);
    if (hz - 440.0).abs() > 3.0 || slow.len() != 240_000 {
        return Err(format!("slower: {:.1} Hz, {} frames", hz, slow.len() / 2));
    }
    // A click on a tone, mended.
    let mut x: Vec<f32> = (0..20_000).map(|i| 0.3 * libm::sinf(tau * 300.0 * i as f32 / 48_000.0) + 0.1 * libm::sinf(tau * 700.0 * i as f32 / 48_000.0)).collect();
    let clean = x.clone();
    for k in 0..5 {
        x[10_000 + k] += 0.5;
    }
    let mended = crate::math::restore::declick(&mut x, 0.5);
    let off = (10_000..10_005).map(|i| (x[i] - clean[i]).abs()).fold(0.0f32, f32::max);
    if mended == 0 || off > 0.05 {
        return Err(format!("a click: {} mended, {:.3} off", mended, off));
    }
    // The stage: everything up at once on a loud tune never clips.
    let tone_was = FX.lock().as_ref().map(|f| f.tone);
    set(Tone { bass: 10.0, treble: 10.0, voices: true, even: true });
    let loud: Vec<i16> = (0..48_000).flat_map(|i| { let v = (30_000.0 * libm::sinf(tau * 80.0 * i as f32 / 48_000.0)) as i16; [v, v] }).collect();
    let out = process(&loud).unwrap_or_default();
    let peak = out.iter().map(|v| (*v as i32).abs()).max().unwrap_or(0);
    set(tone_was.unwrap_or_default());
    if peak > 32_767 * 98 / 100 {
        return Err(format!("the stage reached {} of 32767", peak));
    }
    Ok(format!("a +6 dB peak {:.2} dB; BS.1770's check {:.2} LUFS; 44.1 to 48 kHz {:.1} dB clean; a fifth slower at {:.1} Hz; a click mended within {:.3}; everything turned up, the peak {} of 32767", g, l, snr, hz, off, peak))
}
