//! Four numbers worked on at once, in the processor's vector registers: NEON on 64-bit ARM,
//! SSE2 on a PC (every 64-bit PC has it), four plain numbers anywhere else. What the 3D
//! core's grain filter and tree of boxes, and the natural voice's convolutions, need.

#[cfg(target_arch = "aarch64")]
mod imp {
    use core::arch::aarch64::*;
    pub type F4 = float32x4_t;
    pub type M4 = uint32x4_t;
    #[inline(always)]
    pub fn load(p: &[f32], q: usize) -> F4 {
        // SAFETY: the caller keeps q + 4 within p (the filter's taps stay in the picture).
        unsafe { vld1q_f32(p.as_ptr().add(q)) }
    }
    #[inline(always)]
    pub fn splat(v: f32) -> F4 {
        unsafe { vdupq_n_f32(v) }
    }
    #[inline(always)]
    pub fn add(a: F4, b: F4) -> F4 {
        unsafe { vaddq_f32(a, b) }
    }
    #[inline(always)]
    pub fn sub(a: F4, b: F4) -> F4 {
        unsafe { vsubq_f32(a, b) }
    }
    #[inline(always)]
    pub fn mul(a: F4, b: F4) -> F4 {
        unsafe { vmulq_f32(a, b) }
    }
    #[inline(always)]
    pub fn abs(a: F4) -> F4 {
        unsafe { vabsq_f32(a) }
    }
    #[inline(always)]
    pub fn max(a: F4, b: F4) -> F4 {
        unsafe { vmaxnmq_f32(a, b) }
    }
    #[inline(always)]
    pub fn min(a: F4, b: F4) -> F4 {
        unsafe { vminnmq_f32(a, b) }
    }
    #[inline(always)]
    pub fn eq(a: F4, b: F4) -> M4 {
        unsafe { vceqq_f32(a, b) }
    }
    #[inline(always)]
    pub fn le(a: F4, b: F4) -> M4 {
        unsafe { vcleq_f32(a, b) }
    }
    /// Which of the four are set, as bits 0 to 3.
    #[inline(always)]
    pub fn bits(m: M4) -> u32 {
        // (Each lane's top bit, moved to its place: 1, 2, 4, 8.)
        unsafe {
            let w = vshrq_n_u32(m, 31);
            let shifts: [i32; 4] = [0, 1, 2, 3];
            vaddvq_u32(vshlq_u32(w, vld1q_s32(shifts.as_ptr())))
        }
    }
    #[inline(always)]
    pub fn and(a: M4, b: M4) -> M4 {
        unsafe { vandq_u32(a, b) }
    }
    /// `a` where the mask is set, else `b`.
    #[inline(always)]
    pub fn select(m: M4, a: F4, b: F4) -> F4 {
        unsafe { vbslq_f32(m, a, b) }
    }
    #[inline(always)]
    pub fn store(a: F4) -> [f32; 4] {
        let mut out = [0.0f32; 4];
        unsafe { vst1q_f32(out.as_mut_ptr(), a) };
        out
    }
    /// `a + b * c` (fused: one rounding).
    #[inline(always)]
    pub fn madd(a: F4, b: F4, c: F4) -> F4 {
        unsafe { vfmaq_f32(a, b, c) }
    }
    #[inline(always)]
    pub fn div(a: F4, b: F4) -> F4 {
        unsafe { vdivq_f32(a, b) }
    }
    #[inline(always)]
    pub fn sqrt(a: F4) -> F4 {
        unsafe { vsqrtq_f32(a) }
    }
    /// The four numbers, each to the nearest whole number below.
    #[inline(always)]
    pub fn floor(a: F4) -> F4 {
        unsafe { vrndmq_f32(a) }
    }
    /// Four numbers from `p` on (any alignment).
    ///
    /// # Safety
    /// `p` to `p + 3` must be readable.
    #[inline(always)]
    pub unsafe fn load_ptr(p: *const f32) -> F4 {
        unsafe { vld1q_f32(p) }
    }
    /// # Safety
    /// `p` to `p + 3` must be writable.
    #[inline(always)]
    pub unsafe fn store_ptr(p: *mut f32, a: F4) {
        unsafe { vst1q_f32(p, a) }
    }
}

#[cfg(target_arch = "x86_64")]
mod imp {
    use core::arch::x86_64::*;
    pub type F4 = __m128;
    pub type M4 = __m128;
    #[inline(always)]
    pub fn load(p: &[f32], q: usize) -> F4 {
        // SAFETY: the caller keeps q + 4 within p (the filter's taps stay in the picture).
        unsafe { _mm_loadu_ps(p.as_ptr().add(q)) }
    }
    #[inline(always)]
    pub fn splat(v: f32) -> F4 {
        unsafe { _mm_set1_ps(v) }
    }
    #[inline(always)]
    pub fn add(a: F4, b: F4) -> F4 {
        unsafe { _mm_add_ps(a, b) }
    }
    #[inline(always)]
    pub fn sub(a: F4, b: F4) -> F4 {
        unsafe { _mm_sub_ps(a, b) }
    }
    #[inline(always)]
    pub fn mul(a: F4, b: F4) -> F4 {
        unsafe { _mm_mul_ps(a, b) }
    }
    #[inline(always)]
    pub fn abs(a: F4) -> F4 {
        unsafe { _mm_andnot_ps(_mm_set1_ps(-0.0), a) }
    }
    // (SSE's max and min differ from Rust's only when a number is NaN, which the
    // filter's aren't.)
    #[inline(always)]
    pub fn max(a: F4, b: F4) -> F4 {
        unsafe { _mm_max_ps(a, b) }
    }
    #[inline(always)]
    pub fn min(a: F4, b: F4) -> F4 {
        unsafe { _mm_min_ps(a, b) }
    }
    #[inline(always)]
    pub fn eq(a: F4, b: F4) -> M4 {
        unsafe { _mm_cmpeq_ps(a, b) }
    }
    #[inline(always)]
    pub fn le(a: F4, b: F4) -> M4 {
        unsafe { _mm_cmple_ps(a, b) }
    }
    /// Which of the four are set, as bits 0 to 3.
    #[inline(always)]
    pub fn bits(m: M4) -> u32 {
        unsafe { _mm_movemask_ps(m) as u32 }
    }
    #[inline(always)]
    pub fn and(a: M4, b: M4) -> M4 {
        unsafe { _mm_and_ps(a, b) }
    }
    /// `a` where the mask is set, else `b`.
    #[inline(always)]
    pub fn select(m: M4, a: F4, b: F4) -> F4 {
        unsafe { _mm_or_ps(_mm_and_ps(m, a), _mm_andnot_ps(m, b)) }
    }
    #[inline(always)]
    pub fn store(a: F4) -> [f32; 4] {
        let mut out = [0.0f32; 4];
        unsafe { _mm_storeu_ps(out.as_mut_ptr(), a) };
        out
    }
    /// `a + b * c` (SSE2 has no fused form: two roundings).
    #[inline(always)]
    pub fn madd(a: F4, b: F4, c: F4) -> F4 {
        unsafe { _mm_add_ps(a, _mm_mul_ps(b, c)) }
    }
    #[inline(always)]
    pub fn div(a: F4, b: F4) -> F4 {
        unsafe { _mm_div_ps(a, b) }
    }
    #[inline(always)]
    pub fn sqrt(a: F4) -> F4 {
        unsafe { _mm_sqrt_ps(a) }
    }
    /// The four numbers, each to the nearest whole number below (SSE2 has no rounding
    /// instruction: through whole numbers, for |a| < 2^31).
    #[inline(always)]
    pub fn floor(a: F4) -> F4 {
        unsafe {
            let t = _mm_cvtepi32_ps(_mm_cvttps_epi32(a));
            _mm_sub_ps(t, _mm_and_ps(_mm_cmpgt_ps(t, a), _mm_set1_ps(1.0)))
        }
    }
    /// Four numbers from `p` on (any alignment).
    ///
    /// # Safety
    /// `p` to `p + 3` must be readable.
    #[inline(always)]
    pub unsafe fn load_ptr(p: *const f32) -> F4 {
        unsafe { _mm_loadu_ps(p) }
    }
    /// # Safety
    /// `p` to `p + 3` must be writable.
    #[inline(always)]
    pub unsafe fn store_ptr(p: *mut f32, a: F4) {
        unsafe { _mm_storeu_ps(p, a) }
    }
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
mod imp {
    pub type F4 = [f32; 4];
    pub type M4 = [bool; 4];
    fn map(a: F4, b: F4, f: impl Fn(f32, f32) -> f32) -> F4 {
        core::array::from_fn(|i| f(a[i], b[i]))
    }
    pub fn load(p: &[f32], q: usize) -> F4 {
        core::array::from_fn(|i| p[q + i])
    }
    pub fn splat(v: f32) -> F4 {
        [v; 4]
    }
    pub fn add(a: F4, b: F4) -> F4 {
        map(a, b, |x, y| x + y)
    }
    pub fn sub(a: F4, b: F4) -> F4 {
        map(a, b, |x, y| x - y)
    }
    pub fn mul(a: F4, b: F4) -> F4 {
        map(a, b, |x, y| x * y)
    }
    pub fn abs(a: F4) -> F4 {
        a.map(f32::abs)
    }
    pub fn max(a: F4, b: F4) -> F4 {
        map(a, b, f32::max)
    }
    pub fn min(a: F4, b: F4) -> F4 {
        map(a, b, f32::min)
    }
    pub fn eq(a: F4, b: F4) -> M4 {
        core::array::from_fn(|i| a[i] == b[i])
    }
    pub fn le(a: F4, b: F4) -> M4 {
        core::array::from_fn(|i| a[i] <= b[i])
    }
    pub fn bits(m: M4) -> u32 {
        (0..4).map(|i| (m[i] as u32) << i).sum()
    }
    pub fn and(a: M4, b: M4) -> M4 {
        core::array::from_fn(|i| a[i] & b[i])
    }
    pub fn select(m: M4, a: F4, b: F4) -> F4 {
        core::array::from_fn(|i| if m[i] { a[i] } else { b[i] })
    }
    pub fn store(a: F4) -> [f32; 4] {
        a
    }
    pub fn madd(a: F4, b: F4, c: F4) -> F4 {
        core::array::from_fn(|i| a[i] + b[i] * c[i])
    }
    pub fn div(a: F4, b: F4) -> F4 {
        map(a, b, |x, y| x / y)
    }
    pub fn sqrt(a: F4) -> F4 {
        a.map(libm::sqrtf)
    }
    pub fn floor(a: F4) -> F4 {
        a.map(libm::floorf)
    }
    /// # Safety
    /// `p` to `p + 3` must be readable.
    pub unsafe fn load_ptr(p: *const f32) -> F4 {
        core::array::from_fn(|i| unsafe { *p.add(i) })
    }
    /// # Safety
    /// `p` to `p + 3` must be writable.
    pub unsafe fn store_ptr(p: *mut f32, a: F4) {
        for (i, v) in a.iter().enumerate() {
            unsafe { *p.add(i) = *v };
        }
    }
}

pub use imp::*;
