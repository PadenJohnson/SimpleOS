//! Slower or faster without going lower or higher (time stretching by WSOLA: Verhelst and
//! Roelands, 1993). The sound is cut into overlapping pieces 32 ms long (Hann-windowed) and
//! laid down again half a piece apart, but taken from the original further apart (faster)
//! or closer together (slower); each piece is moved, by up to 10 ms either way, to where it
//! carries on most like the last one did (the best match of the two by correlation), so the
//! waves join up and there's no echo or warble. Works as the sound arrives (a music player
//! asks for what it needs), or on a whole sound at once.
//!
//! With `audio::resample` after it, the other way round: higher or lower without going faster
//! or slower (`shift_pitch`).

use alloc::vec;
use alloc::vec::Vec;

/// Piece length, and how far a piece may move (frames at 48 kHz).
const N: usize = 1536;
const HOP: usize = N / 2;
const SEARCH: usize = 480;

pub struct Stretch {
    /// Original seconds to each second played (1.25: a quarter faster).
    pub speed: f32,
    win: Vec<f32>,
    /// What's come in and not yet used (interleaved stereo), from frame `start` of the original.
    inp: Vec<f32>,
    start: u64,
    /// The pieces laid down so far, and where the last one would naturally carry on.
    pieces: u64,
    natural: f64,
    /// Being added up (the half piece not yet finished), and what's finished.
    acc: Vec<f32>,
    ready: Vec<f32>,
}

impl Stretch {
    pub fn new(speed: f32) -> Stretch {
        let win = (0..N).map(|i| 0.5 - 0.5 * libm::cosf(core::f32::consts::TAU * i as f32 / N as f32)).collect();
        Stretch { speed, win, inp: Vec::new(), start: 0, pieces: 0, natural: 0.0, acc: vec![0.0; N * 2], ready: Vec::new() }
    }

    /// More of the original (interleaved stereo, carrying on from the last).
    pub fn push(&mut self, pcm: &[f32]) {
        self.inp.extend_from_slice(pcm);
    }

    /// Frames of the original needed before the next piece can be laid down.
    pub fn wanted(&self) -> usize {
        let nominal = (self.pieces * HOP as u64) as f64 * self.speed as f64;
        let need = nominal as u64 + (SEARCH + N) as u64;
        let have = self.start + (self.inp.len() / 2) as u64;
        need.saturating_sub(have) as usize
    }

    /// The original frames used so far (where in the original the player is).
    pub fn original_at(&self) -> f64 {
        (self.pieces * HOP as u64) as f64 * self.speed as f64
    }

    /// Lay down every piece there's enough of the original for.
    fn work(&mut self) {
        while self.wanted() == 0 {
            let nominal = ((self.pieces * HOP as u64) as f64 * self.speed as f64) as i64;
            let frames = (self.inp.len() / 2) as i64;
            let local = |abs: i64| abs - self.start as i64;
            // Where the piece starts: the place within the search that carries on most like
            // the last piece would have (the first piece just at its place).
            let best = if self.pieces == 0 {
                nominal
            } else {
                // The two channels as one, for the stretch searched and the piece to match.
                let nat = local(self.natural as i64);
                let lo = (nominal - SEARCH as i64).max(self.start as i64);
                let hi = nominal + SEARCH as i64;
                let mono = |i: i64| -> f32 { if i >= 0 && i < frames { self.inp[i as usize * 2] + self.inp[i as usize * 2 + 1] } else { 0.0 } };
                let want: Vec<f32> = (0..HOP as i64).map(|i| mono(nat + i)).collect();
                let (llo, lhi) = (local(lo), local(hi));
                let around: Vec<f32> = (llo..lhi + HOP as i64).map(mono).collect();
                // How alike the piece starting `p` places in is (every `every`th sample).
                let alike = |p: usize, every: usize| -> f32 {
                    let (mut xy, mut yy) = (0.0f32, 0.0f32);
                    let mut i = 0;
                    while i < HOP {
                        let b = around[p + i];
                        xy += want[i] * b;
                        yy += b * b;
                        i += every;
                    }
                    xy / libm::sqrtf(yy + 1e-9)
                };
                // Roughly first (every eighth place, every eighth sample), then closely round
                // the best (every place, every second sample).
                let span = (lhi - llo) as usize;
                let mut best = (f32::MIN, 0usize);
                let mut p = 0;
                while p <= span {
                    let s = alike(p, 8);
                    if s > best.0 {
                        best = (s, p);
                    }
                    p += 8;
                }
                let (from, to) = (best.1.saturating_sub(7), (best.1 + 7).min(span));
                let mut fine = (f32::MIN, best.1);
                for p in from..=to {
                    let s = alike(p, 2);
                    if s > fine.0 {
                        fine = (s, p);
                    }
                }
                lo + fine.1 as i64
            };
            let lb = local(best);
            for i in 0..N {
                let j = lb + i as i64;
                let (l, r) = if j >= 0 && j < frames { (self.inp[j as usize * 2], self.inp[j as usize * 2 + 1]) } else { (0.0, 0.0) };
                self.acc[i * 2] += l * self.win[i];
                self.acc[i * 2 + 1] += r * self.win[i];
            }
            // The first half is finished (the next piece starts half a piece on).
            self.ready.extend_from_slice(&self.acc[..HOP * 2]);
            self.acc.copy_within(HOP * 2.., 0);
            for v in self.acc[(N - HOP) * 2..].iter_mut() {
                *v = 0.0;
            }
            self.natural = (best + HOP as i64) as f64;
            self.pieces += 1;
            // What no later piece can reach is dropped (now and then, in one go: dropping a
            // little each piece would move the rest along each time, which for a whole song
            // takes time as its length squared).
            let keep_from = (((self.pieces * HOP as u64) as f64 * self.speed as f64) as i64 - SEARCH as i64).min(self.natural as i64) - 8;
            let drop = (keep_from - self.start as i64).clamp(0, frames);
            if drop > 48_000 && drop * 2 > frames {
                self.inp.drain(..drop as usize * 2);
                self.start += drop as u64;
            }
        }
    }

    /// Up to `frames` frames of the stretched sound (fewer if more of the original is
    /// needed first: see `wanted`).
    pub fn pull(&mut self, frames: usize) -> Vec<f32> {
        self.work();
        let n = (frames * 2).min(self.ready.len());
        self.ready.drain(..n).collect()
    }

    /// Frames ready to be pulled.
    pub fn ready(&self) -> usize {
        self.ready.len() / 2
    }
}

/// A whole sound (interleaved stereo) played `speed` times as fast, its pitch kept.
pub fn stretch(pcm: &[f32], speed: f32) -> Vec<f32> {
    let mut s = Stretch::new(speed);
    s.push(pcm);
    // (Silence after it, so its end is laid down too.)
    s.push(&vec![0.0; (N + SEARCH) * 2 * 2]);
    let want = libm::round((pcm.len() / 2) as f64 / speed as f64) as usize;
    let mut out = s.pull(want);
    out.resize(want * 2, 0.0);
    out
}

/// A whole sound `semitones` higher (or lower), as long as it was: stretched to last longer
/// by the pitch's ratio, then made that much shorter by resampling (which raises the pitch).
pub fn shift_pitch(pcm: &[f32], semitones: f32) -> Vec<f32> {
    let ratio = libm::powf(2.0, semitones / 12.0);
    let longer = stretch(pcm, 1.0 / ratio);
    let mut out = super::audio::resample(&longer, ratio as f64);
    out.resize(pcm.len(), 0.0);
    out
}
