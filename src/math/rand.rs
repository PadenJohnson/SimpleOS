//! One random-number generator for Solon's own randomness: the games, Music's and the
//! slideshow's shuffles, the spreadsheet's RAND, the screensavers and Experiments, the
//! Encyclopedia's "Surprise me". (Not the codecs', which must follow their specs bit for
//! bit, nor what Bluetooth and Wi-Fi need for security.)
//!
//! SplitMix64 (Steele, Lea and Flood): a 64-bit counter stepped by the golden ratio and
//! mixed, which passes the BigCrush tests. The system's own stream steps its counter with
//! one atomic add, so every core can draw from it at once and no two draws are the same.
//! `Rng` is a stream of its own, the same every time from the same seed (a screensaver, a
//! simulation). A number below n is unbiased (Lemire's multiply, with the rare retry), not
//! the remainder that favours the small numbers; shuffles are Fisher and Yates's.

use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;

/// SplitMix64's mixing of a counter's value.
#[inline]
fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A number below `n` from 64 random bits `draw()` gives (Lemire 2019: the high half of
/// the product, retried in the rare case the low half falls where it would be biased).
#[inline]
fn below_with(n: u64, mut draw: impl FnMut() -> u64) -> u64 {
    if n <= 1 {
        return 0;
    }
    let mut m = draw() as u128 * n as u128;
    if (m as u64) < n {
        let t = n.wrapping_neg() % n;
        while (m as u64) < t {
            m = draw() as u128 * n as u128;
        }
    }
    (m >> 64) as u64
}

/// A stream of random numbers of its own (the same every time from the same seed).
#[derive(Clone, Copy, Debug)]
pub struct Rng(u64);

impl Rng {
    pub const fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(GOLDEN);
        mix(self.0)
    }

    pub fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    /// A number from 0 to n - 1, each as likely.
    pub fn below(&mut self, n: u64) -> u64 {
        below_with(n, || self.next_u64())
    }

    /// From 0 up to (not including) 1, in steps of 2^-53.
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// From `lo` to `hi` inclusive.
    pub fn range(&mut self, lo: i64, hi: i64) -> i64 {
        if hi <= lo {
            return lo;
        }
        lo + self.below((hi - lo) as u64 + 1) as i64
    }

    /// Every order as likely.
    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            v.swap(i, self.below(i as u64 + 1) as usize);
        }
    }
}

/// The system's own stream (seeded at start, `seed`).
static STATE: AtomicU64 = AtomicU64::new(GOLDEN);

/// Mix something unpredictable into the system's stream (the processor's cycle counter at
/// start, the time; the more the better).
pub fn seed(entropy: u64) {
    let s = STATE.load(Relaxed);
    STATE.store(mix(s ^ mix(entropy)), Relaxed);
}

/// 64 random bits from the system's stream (any core, at any time).
pub fn next_u64() -> u64 {
    mix(STATE.fetch_add(GOLDEN, Relaxed).wrapping_add(GOLDEN))
}

pub fn next_u32() -> u32 {
    (next_u64() >> 32) as u32
}

/// A number from 0 to n - 1, each as likely.
pub fn below(n: u64) -> u64 {
    below_with(n, next_u64)
}

/// From 0 up to (not including) 1.
pub fn unit() -> f64 {
    (next_u64() >> 11) as f64 / (1u64 << 53) as f64
}

/// Every order as likely.
pub fn shuffle<T>(v: &mut [T]) {
    for i in (1..v.len()).rev() {
        v.swap(i, below(i as u64 + 1) as usize);
    }
}

/// A seed for a stream of its own, from the system's stream.
pub fn fresh() -> Rng {
    Rng::new(next_u64())
}
