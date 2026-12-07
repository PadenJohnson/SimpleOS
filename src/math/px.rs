//! Pixels (0xAARRGGBB) mixed quickly, and exactly as `(a·(255 − t) + b·t) / 255` rounded
//! down gives each channel: one at a time with the three channels side by side in a 64-bit
//! number (two multiplies, not six), or four pixels at a time in the vector registers
//! (SSE2's or NEON's 16-bit lanes). Dividing by 255 is `(x + 1 + (x >> 8)) >> 8`, exact for
//! every value a mix can make (0 to 65025).
//!
//! The top byte isn't mixed: Solon keeps a flag there (what a colour filter must leave
//! alone), so each mixed pixel takes the bits of `keep` from the pixel underneath, and none
//! of the colour's.

/// What a mixed pixel's top byte takes from the pixel underneath: these bits always, or these
/// bits where the weight is under half (a shape's edge mostly over what was there).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Keep {
    Always(u32),
    BelowHalf(u32),
}

impl Keep {
    #[inline(always)]
    fn mask(self, t: u32) -> u32 {
        match self {
            Keep::Always(m) => m,
            Keep::BelowHalf(m) => if t < 128 { m } else { 0 },
        }
    }
}

/// The three colour channels of 0x__RRGGBB in 16-bit lanes of a 64-bit number.
#[inline(always)]
fn spread(p: u32) -> u64 {
    let p = p as u64;
    (p & 0xFF) | (p & 0xFF00) << 8 | (p & 0xFF_0000) << 16
}

/// One pixel's colour mixed towards another: t = 0 gives `a`, 255 gives `b` (the top byte 0).
#[inline]
pub fn mix(a: u32, b: u32, t: u32) -> u32 {
    let t = t.min(255) as u64;
    let v = spread(a) * (255 - t) + spread(b) * t;
    let q = ((v + 0x0001_0001_0001 + ((v >> 8) & 0x00FF_00FF_00FF)) >> 8) & 0x00FF_00FF_00FF;
    (q & 0xFF | (q >> 8) & 0xFF00 | (q >> 16) & 0xFF_0000) as u32
}

/// Each pixel of a row mixed towards the colour `c` by its own weight (a glyph's or a soft
/// edge's coverage, 0 to 255).
pub fn mix_row(dst: &mut [u32], c: u32, t: &[u8], keep: Keep) {
    let n = dst.len().min(t.len());
    let done = imp::mix_row(&mut dst[..n], c, &t[..n], keep);
    for i in done..n {
        dst[i] = mix(dst[i], c, t[i] as u32) | (dst[i] & keep.mask(t[i] as u32));
    }
}

/// Each pixel of a row mixed towards the colour `c` by the same weight (a sheet laid over).
pub fn mix_row_even(dst: &mut [u32], c: u32, t: u32, keep: Keep) {
    let t = t.min(255);
    let done = imp::mix_row_even(dst, c, t, keep.mask(t));
    let m = keep.mask(t);
    for d in &mut dst[done..] {
        *d = mix(*d, c, t) | (*d & m);
    }
}

/// Each pixel of a row mixed towards the matching pixel of `src` by the same weight (one
/// picture fading into another).
pub fn mix_rows(dst: &mut [u32], src: &[u32], t: u32, keep: Keep) {
    let n = dst.len().min(src.len());
    let t = t.min(255);
    let m = keep.mask(t);
    let done = imp::mix_rows(&mut dst[..n], &src[..n], t, m);
    for i in done..n {
        dst[i] = mix(dst[i], src[i], t) | (dst[i] & m);
    }
}

#[cfg(target_arch = "x86_64")]
mod imp {
    use super::Keep;
    use core::arch::x86_64::*;

    /// ⌊x / 255⌋ in each 16-bit lane (x up to 65025).
    #[inline(always)]
    unsafe fn div255(v: __m128i) -> __m128i {
        unsafe { _mm_srli_epi16(_mm_add_epi16(_mm_add_epi16(v, _mm_set1_epi16(1)), _mm_srli_epi16(v, 8)), 8) }
    }

    /// Four pixels `d` mixed towards `c` with each channel's weight in `t` (16-bit lanes:
    /// the low half pixels 0 and 1, the high half 2 and 3).
    #[inline(always)]
    unsafe fn mix4(d: __m128i, c: __m128i, tlo: __m128i, thi: __m128i) -> __m128i {
        unsafe {
            let z = _mm_setzero_si128();
            let k = _mm_set1_epi16(255);
            let (dlo, dhi) = (_mm_unpacklo_epi8(d, z), _mm_unpackhi_epi8(d, z));
            let (clo, chi) = (_mm_unpacklo_epi8(c, z), _mm_unpackhi_epi8(c, z));
            let lo = _mm_add_epi16(_mm_mullo_epi16(dlo, _mm_sub_epi16(k, tlo)), _mm_mullo_epi16(clo, tlo));
            let hi = _mm_add_epi16(_mm_mullo_epi16(dhi, _mm_sub_epi16(k, thi)), _mm_mullo_epi16(chi, thi));
            _mm_packus_epi16(div255(lo), div255(hi))
        }
    }

    #[inline(always)]
    unsafe fn finish(mixed: __m128i, d: __m128i, keep: __m128i) -> __m128i {
        unsafe { _mm_or_si128(_mm_and_si128(mixed, _mm_set1_epi32(0x00FF_FFFF)), _mm_and_si128(d, keep)) }
    }

    pub fn mix_row(dst: &mut [u32], c: u32, t: &[u8], keep: Keep) -> usize {
        let n = dst.len() / 4 * 4;
        // SAFETY: SSE2 is on every 64-bit PC; each step reads and writes dst[i..i + 4] and
        // t[i..i + 4], within both.
        unsafe {
            let cv = _mm_set1_epi32(c as i32);
            let z = _mm_setzero_si128();
            let (bits, half) = match keep {
                Keep::Always(m) => (m, false),
                Keep::BelowHalf(m) => (m, true),
            };
            let km = _mm_set1_epi32(bits as i32);
            let mut i = 0;
            while i < n {
                // The four weights, each spread over its pixel's channels: t0 t1 t2 t3 to
                // t0 t0 t1 t1 ... then t0 t0 t0 t0 t1 t1 t1 t1 (and the same for 2 and 3).
                let w4 = _mm_cvtsi32_si128(core::ptr::read_unaligned(t.as_ptr().add(i) as *const i32));
                let y = _mm_unpacklo_epi16(_mm_unpacklo_epi8(w4, z), _mm_unpacklo_epi8(w4, z));
                let (tlo, thi) = (_mm_unpacklo_epi32(y, y), _mm_unpackhi_epi32(y, y));
                let kv = if half { _mm_and_si128(_mm_cmplt_epi16(y, _mm_set1_epi16(128)), km) } else { km };
                let p = dst.as_mut_ptr().add(i) as *mut __m128i;
                let d = _mm_loadu_si128(p);
                _mm_storeu_si128(p, finish(mix4(d, cv, tlo, thi), d, kv));
                i += 4;
            }
        }
        n
    }

    pub fn mix_row_even(dst: &mut [u32], c: u32, t: u32, keep: u32) -> usize {
        let n = dst.len() / 4 * 4;
        // SAFETY: as above.
        unsafe {
            let cv = _mm_set1_epi32(c as i32);
            let tv = _mm_set1_epi16(t as i16);
            let kv = _mm_set1_epi32(keep as i32);
            let mut i = 0;
            while i < n {
                let p = dst.as_mut_ptr().add(i) as *mut __m128i;
                let d = _mm_loadu_si128(p);
                _mm_storeu_si128(p, finish(mix4(d, cv, tv, tv), d, kv));
                i += 4;
            }
        }
        n
    }

    pub fn mix_rows(dst: &mut [u32], src: &[u32], t: u32, keep: u32) -> usize {
        let n = dst.len().min(src.len()) / 4 * 4;
        // SAFETY: as above, src[i..i + 4] too.
        unsafe {
            let tv = _mm_set1_epi16(t as i16);
            let kv = _mm_set1_epi32(keep as i32);
            let mut i = 0;
            while i < n {
                let p = dst.as_mut_ptr().add(i) as *mut __m128i;
                let d = _mm_loadu_si128(p);
                let s = _mm_loadu_si128(src.as_ptr().add(i) as *const __m128i);
                _mm_storeu_si128(p, finish(mix4(d, s, tv, tv), d, kv));
                i += 4;
            }
        }
        n
    }
}

#[cfg(target_arch = "aarch64")]
mod imp {
    use super::Keep;
    use core::arch::aarch64::*;

    /// Four pixels `d` mixed towards `c`, each byte's weight in `t`.
    #[inline(always)]
    unsafe fn mix4(d: uint8x16_t, c: uint8x16_t, t: uint8x16_t) -> uint8x16_t {
        unsafe {
            let inv = vsubq_u8(vdupq_n_u8(255), t);
            let lo = vmlal_u8(vmull_u8(vget_low_u8(d), vget_low_u8(inv)), vget_low_u8(c), vget_low_u8(t));
            let hi = vmlal_u8(vmull_u8(vget_high_u8(d), vget_high_u8(inv)), vget_high_u8(c), vget_high_u8(t));
            let one = vdupq_n_u16(1);
            let qlo = vshrq_n_u16(vaddq_u16(vaddq_u16(lo, one), vshrq_n_u16(lo, 8)), 8);
            let qhi = vshrq_n_u16(vaddq_u16(vaddq_u16(hi, one), vshrq_n_u16(hi, 8)), 8);
            vcombine_u8(vmovn_u16(qlo), vmovn_u16(qhi))
        }
    }

    #[inline(always)]
    unsafe fn finish(mixed: uint8x16_t, d: uint32x4_t, keep: uint32x4_t) -> uint32x4_t {
        unsafe { vorrq_u32(vandq_u32(vreinterpretq_u32_u8(mixed), vdupq_n_u32(0x00FF_FFFF)), vandq_u32(d, keep)) }
    }

    pub fn mix_row(dst: &mut [u32], c: u32, t: &[u8], keep: Keep) -> usize {
        let n = dst.len() / 4 * 4;
        // SAFETY: NEON is on every 64-bit ARM; each step reads and writes dst[i..i + 4] and
        // t[i..i + 4], within both.
        unsafe {
            let cv = vreinterpretq_u8_u32(vdupq_n_u32(c));
            let (bits, half) = match keep {
                Keep::Always(m) => (m, false),
                Keep::BelowHalf(m) => (m, true),
            };
            let km = vdupq_n_u32(bits);
            // Which weight each byte takes: pixel k's four bytes take weight k.
            let spread: [u8; 16] = [0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3];
            let idx = vld1q_u8(spread.as_ptr());
            let mut i = 0;
            while i < n {
                let w4 = vreinterpretq_u8_u32(vdupq_n_u32(core::ptr::read_unaligned(t.as_ptr().add(i) as *const u32)));
                let tv = vqtbl1q_u8(w4, idx);
                let kv = if half { vandq_u32(vreinterpretq_u32_u8(vcltq_u8(tv, vdupq_n_u8(128))), km) } else { km };
                let p = dst.as_mut_ptr().add(i);
                let d = vld1q_u32(p);
                vst1q_u32(p, finish(mix4(vreinterpretq_u8_u32(d), cv, tv), d, kv));
                i += 4;
            }
        }
        n
    }

    pub fn mix_row_even(dst: &mut [u32], c: u32, t: u32, keep: u32) -> usize {
        let n = dst.len() / 4 * 4;
        // SAFETY: as above.
        unsafe {
            let cv = vreinterpretq_u8_u32(vdupq_n_u32(c));
            let tv = vdupq_n_u8(t as u8);
            let kv = vdupq_n_u32(keep);
            let mut i = 0;
            while i < n {
                let p = dst.as_mut_ptr().add(i);
                let d = vld1q_u32(p);
                vst1q_u32(p, finish(mix4(vreinterpretq_u8_u32(d), cv, tv), d, kv));
                i += 4;
            }
        }
        n
    }

    pub fn mix_rows(dst: &mut [u32], src: &[u32], t: u32, keep: u32) -> usize {
        let n = dst.len().min(src.len()) / 4 * 4;
        // SAFETY: as above, src[i..i + 4] too.
        unsafe {
            let tv = vdupq_n_u8(t as u8);
            let kv = vdupq_n_u32(keep);
            let mut i = 0;
            while i < n {
                let p = dst.as_mut_ptr().add(i);
                let d = vld1q_u32(p);
                let s = vreinterpretq_u8_u32(vld1q_u32(src.as_ptr().add(i)));
                vst1q_u32(p, finish(mix4(vreinterpretq_u8_u32(d), s, tv), d, kv));
                i += 4;
            }
        }
        n
    }
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
mod imp {
    use super::Keep;
    pub fn mix_row(_: &mut [u32], _: u32, _: &[u8], _: Keep) -> usize {
        0
    }
    pub fn mix_row_even(_: &mut [u32], _: u32, _: u32, _: u32) -> usize {
        0
    }
    pub fn mix_rows(_: &mut [u32], _: &[u32], _: u32, _: u32) -> usize {
        0
    }
}
