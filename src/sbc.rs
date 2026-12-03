//! SBC, the sound format every Bluetooth speaker and headphone must accept (A2DP's
//! mandatory codec): an encoder for 16-bit stereo at 44.1 or 48 kHz.
//!
//! As the A2DP specification's appendix describes it. Sound is taken 128 frames at a time
//! (16 blocks of 8). Each block of each channel goes through a filter bank that splits it
//! into 8 frequency bands (an 80-tap window over the newest samples, folded to 16 sums,
//! then a cosine transform). Per band, a scale factor says how loud the frame's samples
//! get; the frame's fixed number of bits (the "bitpool") is shared among the bands by
//! loudness; each sample is stored with its band's bits. Stereo is "joint": a band is
//! stored as left and right, or as their half-sum and half-difference where that needs
//! smaller numbers.

use alloc::vec::Vec;

/// The filter bank's window (the specification's Proto_8_80).
#[rustfmt::skip]
const PROTO: [f32; 80] = [
    0.00000000E+00, 1.56575398E-04, 3.43256425E-04, 5.54620202E-04, 8.23919506E-04, 1.13992507E-03, 1.47640169E-03, 1.78371725E-03,
    2.01182542E-03, 2.10371989E-03, 1.99454554E-03, 1.61656283E-03, 9.02154502E-04, -1.78805361E-04, -1.64973098E-03, -3.49717454E-03,
    5.65949473E-03, 8.02941163E-03, 1.04584443E-02, 1.27472335E-02, 1.46525263E-02, 1.59045603E-02, 1.62208471E-02, 1.53184106E-02,
    1.29371806E-02, 8.85757540E-03, 2.92408442E-03, -4.91578024E-03, -1.46404076E-02, -2.61098752E-02, -3.90751381E-02, -5.31873032E-02,
    6.79989431E-02, 8.29847578E-02, 9.75753918E-02, 1.11196689E-01, 1.23264548E-01, 1.33264415E-01, 1.40753505E-01, 1.45389847E-01,
    1.46955068E-01, 1.45389847E-01, 1.40753505E-01, 1.33264415E-01, 1.23264548E-01, 1.11196689E-01, 9.75753918E-02, 8.29847578E-02,
    -6.79989431E-02, -5.31873032E-02, -3.90751381E-02, -2.61098752E-02, -1.46404076E-02, -4.91578024E-03, 2.92408442E-03, 8.85757540E-03,
    1.29371806E-02, 1.53184106E-02, 1.62208471E-02, 1.59045603E-02, 1.46525263E-02, 1.27472335E-02, 1.04584443E-02, 8.02941163E-03,
    -5.65949473E-03, -3.49717454E-03, -1.64973098E-03, -1.78805361E-04, 9.02154502E-04, 1.61656283E-03, 1.99454554E-03, 2.10371989E-03,
    2.01182542E-03, 1.78371725E-03, 1.47640169E-03, 1.13992507E-03, 8.23919506E-04, 5.54620202E-04, 3.43256425E-04, 1.56575398E-04,
];

/// How much quieter each band may be before it gets bits, by sampling rate (the
/// specification's loudness offsets for 8 bands; rows: 16, 32, 44.1 and 48 kHz).
const OFFSET: [[i32; 8]; 4] = [[-2, 0, 0, 0, 0, 0, 0, 1], [-3, 0, 0, 0, 0, 0, 1, 2], [-4, 0, 0, 0, 0, 0, 1, 2], [-4, 0, 0, 0, 0, 0, 1, 2]];

pub const BLOCKS: usize = 16;
pub const BANDS: usize = 8;
/// Frames of sound in one SBC frame.
pub const FRAME: usize = BLOCKS * BANDS;

pub struct Encoder {
    /// 2: 44.1 kHz, 3: 48 kHz (as the frame header says it).
    rate: u8,
    bitpool: u8,
    /// The newest 80 samples of each channel (the newest first).
    x: [[f32; 80]; 2],
    /// cos((i + 0.5) (k - 4) pi / 8), the transform's matrix.
    cos: [[f32; 16]; 8],
}

/// The checksum over a frame's header and scale factors (polynomial 0x1D, starting 0x0F).
fn crc8(bytes: &[u8], bits: usize) -> u8 {
    let mut crc = 0x0Fu8;
    for i in 0..bits {
        let bit = bytes[i / 8] >> (7 - i % 8) & 1;
        let top = crc >> 7 ^ bit;
        crc <<= 1;
        if top != 0 {
            crc ^= 0x1D;
        }
    }
    crc
}

/// How many of the frame's bits each band of both channels gets (the specification's
/// allocation for stereo and joint stereo, by loudness).
fn allocate(scale: &[[i32; 8]; 2], rate: u8, bitpool: i32) -> [[u32; 8]; 2] {
    let mut need = [[0i32; 8]; 2];
    let mut max_need = 0;
    for ch in 0..2 {
        for sb in 0..8 {
            need[ch][sb] = if scale[ch][sb] == 0 {
                -5
            } else {
                let loud = scale[ch][sb] - OFFSET[rate as usize][sb];
                if loud > 0 { loud / 2 } else { loud }
            };
            max_need = max_need.max(need[ch][sb]);
        }
    }
    let (mut count, mut slice_count, mut slice) = (0, 0, max_need + 1);
    loop {
        slice -= 1;
        count += slice_count;
        slice_count = 0;
        for n in need.iter().flatten() {
            if *n > slice + 1 && *n < slice + 16 {
                slice_count += 1;
            } else if *n == slice + 1 {
                slice_count += 2;
            }
        }
        if count + slice_count >= bitpool {
            break;
        }
    }
    if count + slice_count == bitpool {
        count += slice_count;
        slice -= 1;
    }
    let mut bits = [[0i32; 8]; 2];
    for ch in 0..2 {
        for sb in 0..8 {
            bits[ch][sb] = if need[ch][sb] < slice + 2 { 0 } else { (need[ch][sb] - slice).min(16) };
        }
    }
    // What's left over: a bit more to bands that have some, then to any.
    let mut order = (0..8).flat_map(|sb| [(0usize, sb), (1usize, sb)]);
    while count < bitpool {
        let Some((ch, sb)) = order.next() else { break };
        if bits[ch][sb] >= 2 && bits[ch][sb] < 16 {
            bits[ch][sb] += 1;
            count += 1;
        } else if need[ch][sb] == slice + 1 && bitpool > count + 1 {
            bits[ch][sb] = 2;
            count += 2;
        }
    }
    let mut order = (0..8).flat_map(|sb| [(0usize, sb), (1usize, sb)]);
    while count < bitpool {
        let Some((ch, sb)) = order.next() else { break };
        if bits[ch][sb] < 16 {
            bits[ch][sb] += 1;
            count += 1;
        }
    }
    let mut out = [[0u32; 8]; 2];
    for ch in 0..2 {
        for sb in 0..8 {
            out[ch][sb] = bits[ch][sb] as u32;
        }
    }
    out
}

/// The scale factor for a band whose loudest sample is `max`: the smallest s with
/// max < 2^(s+1).
fn scale_of(max: f32) -> i32 {
    let m = max as u32;
    (32 - (m >> 1).leading_zeros() as i32).min(15)
}

impl Encoder {
    /// `rate`: 44100 or 48000. `bitpool`: how many bits a frame's samples share (53 is the
    /// usual "high quality" for 44.1 kHz joint stereo, 51 for 48 kHz); a speaker says the
    /// most it takes.
    pub fn new(rate: u32, bitpool: u8) -> Encoder {
        let mut cos = [[0f32; 16]; 8];
        for (i, row) in cos.iter_mut().enumerate() {
            for (k, c) in row.iter_mut().enumerate() {
                *c = libm::cosf((i as f32 + 0.5) * (k as f32 - 4.0) * core::f32::consts::PI / 8.0);
            }
        }
        Encoder { rate: if rate == 44100 { 2 } else { 3 }, bitpool: bitpool.clamp(2, 250), x: [[0.0; 80]; 2], cos }
    }

    /// How many bytes each frame is.
    pub fn frame_bytes(&self) -> usize {
        // Header 4, joint flags 1, scale factors 8, then 16 blocks' samples.
        13 + (BLOCKS * self.bitpool as usize).div_ceil(8)
    }

    /// One frame: 128 frames of sound (256 samples, left and right in turn) in, the SBC
    /// frame's bytes added to `out`.
    pub fn encode(&mut self, pcm: &[i16], out: &mut Vec<u8>) {
        debug_assert!(pcm.len() == FRAME * 2);
        // The filter bank: sb[block][channel][band].
        let mut sb = [[[0f32; BANDS]; 2]; BLOCKS];
        for (blk, bands) in sb.iter_mut().enumerate() {
            for ch in 0..2 {
                let x = &mut self.x[ch];
                x.copy_within(0..72, 8);
                for i in 0..8 {
                    x[7 - i] = pcm[(blk * 8 + i) * 2 + ch] as f32;
                }
                let mut y = [0f32; 16];
                for (i, v) in y.iter_mut().enumerate() {
                    *v = (0..5).map(|k| PROTO[i + k * 16] * x[i + k * 16]).sum();
                }
                for (i, s) in bands[ch].iter_mut().enumerate() {
                    *s = (0..16).map(|k| self.cos[i][k] * y[k]).sum();
                }
            }
        }
        // Scale factors, and for each band but the highest whether sum and difference do
        // better than left and right.
        let mut scale = [[0i32; 8]; 2];
        let mut joint = 0u8;
        for band in 0..BANDS {
            let max = |f: &dyn Fn(&[[f32; BANDS]; 2]) -> f32| sb.iter().map(|b| f(b).abs()).fold(0f32, f32::max);
            let (l, r) = (scale_of(max(&|b| b[0][band])), scale_of(max(&|b| b[1][band])));
            let (m, s) = (scale_of(max(&|b| (b[0][band] + b[1][band]) / 2.0)), scale_of(max(&|b| (b[0][band] - b[1][band]) / 2.0)));
            if band < BANDS - 1 && m + s < l + r {
                joint |= 0x80 >> band;
                for b in sb.iter_mut() {
                    let (a, z) = (b[0][band], b[1][band]);
                    b[0][band] = (a + z) / 2.0;
                    b[1][band] = (a - z) / 2.0;
                }
                scale[0][band] = m;
                scale[1][band] = s;
            } else {
                scale[0][band] = l;
                scale[1][band] = r;
            }
        }
        let bits = allocate(&scale, self.rate, self.bitpool as i32);
        // The frame: sync, (rate, 16 blocks, joint stereo, loudness, 8 bands), bitpool,
        // checksum; the joint flags; the scale factors; the samples.
        let start = out.len();
        out.extend_from_slice(&[0x9C, self.rate << 6 | 3 << 4 | 3 << 2 | 1, self.bitpool, 0, joint]);
        for pair in scale.iter().flatten().collect::<Vec<_>>().chunks(2) {
            out.push((*pair[0] as u8) << 4 | *pair[1] as u8);
        }
        out[start + 3] = crc8(&[&out[start + 1..start + 3], &out[start + 4..]].concat(), 16 + 8 + 64);
        let (mut acc, mut held) = (0u64, 0u32);
        for bands in sb.iter() {
            for ch in 0..2 {
                for band in 0..BANDS {
                    let n = bits[ch][band];
                    if n == 0 {
                        continue;
                    }
                    let levels = ((1u32 << n) - 1) as f32;
                    let full = (1u32 << (scale[ch][band] + 1)) as f32;
                    let q = (((bands[ch][band] / full + 1.0) * levels / 2.0) as i64).clamp(0, levels as i64 - 1) as u64;
                    acc = acc << n | q;
                    held += n;
                    while held >= 8 {
                        held -= 8;
                        out.push((acc >> held) as u8);
                    }
                }
            }
        }
        if held > 0 {
            out.push((acc << (8 - held)) as u8);
        }
    }
}
