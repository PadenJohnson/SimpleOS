//! Numbers for sampling that are the same for the same pixel and sample on every core and
//! every run.
//!
//! - `sobol2`: the pair `index` of a 2D Sobol sequence, Owen-scrambled and shuffled by a
//!   seed (Burley, "Practical Hash-based Owen Scrambling", 2020): taken in order, a seed's
//!   pairs fill the square evenly (the first 4 one in each quarter, the first 16 one in each
//!   sixteenth...), and different seeds don't move in step.
//! - `Pcg`: plain random numbers (PCG's hash), to compare against.

/// A good 32-bit integer hash (Wellons' "lowbias32").
#[inline]
pub fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

/// Laine and Karras's random permutation of a number's bits, as Burley improved it: each
/// bit flipped or not by those below it. On a number's bits reversed (and the result
/// reversed back), it's Owen scrambling: the binary tree of the bits, from the top, shuffled.
#[inline]
pub fn lk(mut v: u32, seed: u32) -> u32 {
    v = v.wrapping_add(seed);
    v ^= v.wrapping_mul(0x6c50_b47c);
    v ^= v.wrapping_mul(0xb82f_1e52);
    v ^= v.wrapping_mul(0xc7af_e638);
    v ^= v.wrapping_mul(0x8d22_f6e6);
    v
}

/// Sobol's second dimension with its bits reversed (its first is the index's bits
/// reversed, so reversed it's the index itself): the direction numbers of x + 1, each the
/// last with itself shifted one place added, read the other way round. A bit at a time.
pub fn sobol1_reversed_slow(mut index: u32) -> u32 {
    let (mut v, mut x) = (1u32, 0u32);
    while index != 0 {
        if index & 1 != 0 {
            x ^= v;
        }
        index >>= 1;
        v ^= v << 1;
    }
    x
}

/// The same a byte at a time: each byte of the index picks the sum (exclusive or) of its
/// eight direction numbers from a table made when Solon is built.
const SOBOL1: [[u32; 256]; 4] = {
    let mut dirs = [0u32; 32];
    let mut v = 1u32;
    let mut k = 0;
    while k < 32 {
        dirs[k] = v;
        v ^= v << 1;
        k += 1;
    }
    let mut t = [[0u32; 256]; 4];
    let mut b = 0;
    while b < 4 {
        let mut byte = 0;
        while byte < 256 {
            let mut x = 0u32;
            let mut j = 0;
            while j < 8 {
                if byte & (1 << j) != 0 {
                    x ^= dirs[b * 8 + j];
                }
                j += 1;
            }
            t[b][byte] = x;
            byte += 1;
        }
        b += 1;
    }
    t
};

#[inline]
pub fn sobol1_reversed(index: u32) -> u32 {
    SOBOL1[0][(index & 255) as usize] ^ SOBOL1[1][((index >> 8) & 255) as usize] ^ SOBOL1[2][((index >> 16) & 255) as usize] ^ SOBOL1[3][(index >> 24) as usize]
}

/// A 32-bit number as a fraction from 0 up to (not reaching) 1 (its top 24 bits: all a
/// 32-bit float holds there).
#[inline]
pub fn unit(v: u32) -> f32 {
    (v >> 8) as f32 / 16_777_216.0
}

/// Pair `index` of the Owen-scrambled, shuffled 2D Sobol sequence of seed `seed`.
#[inline]
pub fn sobol2(index: u32, seed: u32) -> (f32, f32) {
    let s = hash(seed);
    // (The index shuffled, keeping each block of a power of two samples together; then each
    // dimension scrambled with its own seed. The bit reversals that cancel are left out:
    // Owen scrambling of the first dimension, reverse(lk(reverse(reverse(i)))), is
    // reverse(lk(i)).)
    let i = lk(index.reverse_bits(), s).reverse_bits();
    (unit(lk(i, s.wrapping_mul(0xa511_e9b3) ^ 0x68e3_1da4).reverse_bits()), unit(lk(sobol1_reversed(i), s.wrapping_mul(0x63d8_3595) ^ 0xc2b2_ae35).reverse_bits()))
}

/// Pixels share a sequence in tiles of 2^6 = 64 a side.
pub const TILE_BITS: u32 = 6;

/// Where sample `sample` of pixel (`x`, `y`) is in its tile's sequence, and the tile's seed:
/// blue noise across pixels (Ahmed and Wonka, "Screen-Space Blue-Noise Diffusion of Monte
/// Carlo Sampling Error via Hierarchical Ordering of Pixels", 2020). The tile's pixels are
/// taken in Z order (each level's four quarters in an order shuffled by the tile and the
/// quarters above), so any 2 x 2, 4 x 4, ... block of pixels has consecutive places; a
/// scrambled Sobol sequence spreads any such run of places evenly, so neighbouring pixels'
/// samples differ as much as they can and what grain is left is fine and even. The samples
/// come in doubling stages (sample 0; 1; 2 and 3; 4 to 7...), each pixel a block of
/// consecutive places in each, so a pixel's own samples spread evenly too however many are
/// taken.
pub fn tile_sample(x: u32, y: u32, sample: u32) -> (u32, u32) {
    let tile = hash((x >> TILE_BITS) ^ hash((y >> TILE_BITS) ^ 0x2545_f491));
    let (mut m, mut above) = (0u32, 1u32);
    for level in (0..TILE_BITS).rev() {
        let d = ((y >> level) & 1) << 1 | ((x >> level) & 1);
        m = m << 2 | (d ^ (hash(tile ^ above.wrapping_mul(0x9e37_79b9)) & 3));
        above = above << 2 | d;
    }
    let pixels = 1u32 << (2 * TILE_BITS);
    let index = if sample == 0 {
        m
    } else {
        // Stage j holds samples 2^j .. 2^(j+1) - 1; the stages before it, 2^j a pixel.
        let size = 1u32 << (31 - sample.leading_zeros());
        pixels.wrapping_mul(size).wrapping_add(m.wrapping_mul(size)).wrapping_add(sample - size)
    };
    (index, tile)
}

/// Plain random numbers: PCG's hash of a running state.
#[derive(Clone, Copy)]
pub struct Pcg(pub u32);

impl Pcg {
    pub fn next_u32(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
        let w = ((self.0 >> ((self.0 >> 28) + 4)) ^ self.0).wrapping_mul(277_803_737);
        (w >> 22) ^ w
    }
    pub fn next(&mut self) -> f32 {
        unit(self.next_u32())
    }
}
