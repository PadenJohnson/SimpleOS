//! A natural voice: a VITS model, as Piper (the open text-to-speech project) trains and
//! publishes them, run by Solon itself.
//!
//! A voice is two files in Solon storage's Voices folder: `name.onnx` (the model: about 15
//! million numbers) and `name.onnx.json` (its sound rate and the numbers of its phonemes).
//! Solon reads the ONNX file's weights by their names (it doesn't run ONNX's graph: it knows
//! the network) and runs, as Piper's `infer` does:
//!
//! 1. the text encoder: each phoneme's embedding, six transformer layers with relative
//!    position attention (two heads, a window of 4) and convolutional feed-forward parts,
//!    then the mean and log spread of each phoneme's sound;
//! 2. the stochastic duration predictor, backwards: noise through three spline flows and
//!    an affine one gives each phoneme's length in frames;
//! 3. each phoneme's mean and spread repeated over its frames, plus noise;
//! 4. the flow, backwards: four coupling layers with WaveNet-like dilated convolutions;
//! 5. the HiFi-GAN decoder: transposed convolutions up to the sound rate, each followed by
//!    residual blocks of dilated convolutions, then a last convolution and tanh.
//!
//! Piper's "low" voices (16 kHz) and "medium" ones (22 kHz) differ only in sizes and in
//! the decoder's residual blocks, which the weights' names and shapes tell apart.
//! Convolutions are spread over the processor's cores, an output channel a part. Like the
//! rest of `speech` this uses only `alloc` and `libm`: `tools/speechtest` runs it on another
//! computer and compares it with Piper's own engine.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

// ---- spreading work over the cores (as `g3d`) ----------------------------------------------

static RUNNER: AtomicUsize = AtomicUsize::new(0);

/// Give the voice something to spread its work with (in the kernel: `smp::run`).
pub fn set_runner(run: fn(usize, &(dyn Fn(usize) + Sync))) {
    RUNNER.store(run as usize, Relaxed);
}

fn par(n: usize, f: &(dyn Fn(usize) + Sync)) {
    let r = RUNNER.load(Relaxed);
    if r == 0 || n <= 1 {
        (0..n).for_each(f);
    } else {
        let run: fn(usize, &(dyn Fn(usize) + Sync)) = unsafe { core::mem::transmute(r) };
        run(n, f);
    }
}

struct Shared(*mut f32);
unsafe impl Sync for Shared {}
unsafe impl Send for Shared {}

// ---- reading the ONNX file (protocol buffers, the parts needed) -------------------------------

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn varint(&mut self) -> Option<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = *self.b.get(self.at)?;
            self.at += 1;
            v |= ((byte & 0x7f) as u64) << shift;
            if byte & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }

    /// The next field: its number, wire type, and (for length-delimited ones) its bytes, or
    /// its value.
    fn field(&mut self) -> Option<(u32, u8, &'a [u8], u64)> {
        let key = self.varint()?;
        let (num, wt) = ((key >> 3) as u32, (key & 7) as u8);
        match wt {
            0 => Some((num, wt, &[], self.varint()?)),
            1 => {
                let s = self.b.get(self.at..self.at + 8)?;
                self.at += 8;
                Some((num, wt, s, 0))
            }
            2 => {
                let len = self.varint()? as usize;
                let s = self.b.get(self.at..self.at.checked_add(len)?)?;
                self.at += len;
                Some((num, wt, s, 0))
            }
            5 => {
                let s = self.b.get(self.at..self.at + 4)?;
                self.at += 4;
                Some((num, wt, s, 0))
            }
            _ => None,
        }
    }
}

/// A weight: its shape and numbers.
#[derive(Clone)]
pub struct Tensor {
    pub dims: Vec<usize>,
    pub d: Vec<f32>,
}

fn f16_to_f32(h: u16) -> f32 {
    let sign = ((h >> 15) as u32) << 31;
    let exp = ((h >> 10) & 0x1f) as u32;
    let man = (h & 0x3ff) as u32;
    let bits = if exp == 0 {
        if man == 0 {
            sign
        } else {
            // Subnormal: normalise it.
            let mut e = 127 - 15 + 1;
            let mut m = man;
            while m & 0x400 == 0 {
                m <<= 1;
                e -= 1;
            }
            sign | (e << 23) | ((m & 0x3ff) << 13)
        }
    } else if exp == 31 {
        sign | 0x7f80_0000 | (man << 13)
    } else {
        sign | ((exp + 127 - 15) << 23) | (man << 13)
    };
    f32::from_bits(bits)
}

fn tensor(b: &[u8]) -> Option<(String, Tensor)> {
    let mut r = Reader { b, at: 0 };
    let (mut dims, mut dtype, mut name, mut raw, mut floats) = (Vec::new(), 0u64, String::new(), &[][..], Vec::new());
    while r.at < b.len() {
        let (num, wt, s, v) = r.field()?;
        match (num, wt) {
            (1, 0) => dims.push(v as usize),
            (1, 2) => {
                let mut p = Reader { b: s, at: 0 };
                while p.at < s.len() {
                    dims.push(p.varint()? as usize);
                }
            }
            (2, 0) => dtype = v,
            (4, 2) => floats.extend(s.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))),
            (8, 2) => name = String::from_utf8_lossy(s).into_owned(),
            (9, 2) => raw = s,
            _ => {}
        }
    }
    let d: Vec<f32> = match dtype {
        1 if !raw.is_empty() => raw.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect(),
        1 => floats,
        10 => raw.chunks_exact(2).map(|c| f16_to_f32(u16::from_le_bytes([c[0], c[1]]))).collect(),
        _ => return Some((name, Tensor { dims, d: Vec::new() })),
    };
    Some((name, Tensor { dims, d }))
}

/// A node: its kind and the names of its inputs.
fn node(b: &[u8]) -> Option<(String, Vec<String>)> {
    let mut r = Reader { b, at: 0 };
    let (mut op, mut inputs) = (String::new(), Vec::new());
    while r.at < b.len() {
        let (num, wt, s, _) = r.field()?;
        match (num, wt) {
            (1, 2) => inputs.push(String::from_utf8_lossy(s).into_owned()),
            (4, 2) => op = String::from_utf8_lossy(s).into_owned(),
            _ => {}
        }
    }
    Some((op, inputs))
}

/// The weights in an ONNX file, by name. Weights the exporter left unnamed (folded weight
/// norm) are named after the bias their convolution uses; the phoneme embedding after the
/// table the model's input indexes.
pub fn read_onnx(file: &[u8]) -> Result<BTreeMap<String, Tensor>, &'static str> {
    let mut r = Reader { b: file, at: 0 };
    let mut graph = None;
    while r.at < file.len() {
        let (num, wt, s, _) = r.field().ok_or("not an ONNX file")?;
        if num == 7 && wt == 2 {
            graph = Some(s);
        }
    }
    let graph = graph.ok_or("no graph in the ONNX file")?;
    let mut weights = BTreeMap::new();
    let mut nodes = Vec::new();
    let mut g = Reader { b: graph, at: 0 };
    while g.at < graph.len() {
        let (num, wt, s, _) = g.field().ok_or("the ONNX file is damaged")?;
        match (num, wt) {
            (5, 2) => {
                let (name, t) = tensor(s).ok_or("a weight can't be read")?;
                weights.insert(name, t);
            }
            (1, 2) => nodes.push(node(s).ok_or("a node can't be read")?),
            _ => {}
        }
    }
    for (op, inputs) in &nodes {
        if op == "Conv" && inputs.len() >= 3 && inputs[2].ends_with(".bias") {
            let want = alloc::format!("{}weight", inputs[2].trim_end_matches("bias"));
            if !weights.contains_key(&want) {
                if let Some(t) = weights.get(&inputs[1]).cloned() {
                    weights.insert(want, t);
                }
            }
        }
        if op == "Gather" && inputs.len() >= 2 && inputs[1] == "input" && !weights.contains_key("enc_p.emb.weight") {
            if let Some(t) = weights.get(&inputs[0]).cloned() {
                weights.insert(String::from("enc_p.emb.weight"), t);
            }
        }
    }
    Ok(weights)
}

// ---- arithmetic ---------------------------------------------------------------------------------

/// Channels by time, time contiguous (PyTorch's [C, T] for one sentence).
#[derive(Clone)]
struct T2 {
    c: usize,
    t: usize,
    d: Vec<f32>,
}

impl T2 {
    fn zeros(c: usize, t: usize) -> T2 {
        T2 { c, t, d: vec![0.0; c * t] }
    }
    fn row(&self, c: usize) -> &[f32] {
        &self.d[c * self.t..(c + 1) * self.t]
    }
    fn rows(&self, from: usize, n: usize) -> T2 {
        T2 { c: n, t: self.t, d: self.d[from * self.t..(from + n) * self.t].to_vec() }
    }
    fn add(&mut self, o: &T2) {
        for (a, b) in self.d.iter_mut().zip(&o.d) {
            *a += b;
        }
    }
}

fn leaky(x: &T2, slope: f32) -> T2 {
    T2 { c: x.c, t: x.t, d: x.d.iter().map(|&v| if v < 0.0 { v * slope } else { v }).collect() }
}

fn gelu(v: f32) -> f32 {
    0.5 * v * (1.0 + libm::erff(v * core::f32::consts::FRAC_1_SQRT_2))
}

fn sigmoid(v: f32) -> f32 {
    1.0 / (1.0 + libm::expf(-v))
}

fn softplus(v: f32) -> f32 {
    if v > 20.0 { v } else { libm::log1pf(libm::expf(v)) }
}

/// Normalise each time step across the channels (LayerNorm over C), then scale and shift.
fn layer_norm(x: &mut T2, gamma: &[f32], beta: &[f32]) {
    let (c, t) = (x.c, x.t);
    for j in 0..t {
        let mut mean = 0.0f32;
        for i in 0..c {
            mean += x.d[i * t + j];
        }
        mean /= c as f32;
        let mut var = 0.0f32;
        for i in 0..c {
            let d = x.d[i * t + j] - mean;
            var += d * d;
        }
        let inv = 1.0 / libm::sqrtf(var / c as f32 + 1e-5);
        for i in 0..c {
            let v = (x.d[i * t + j] - mean) * inv;
            x.d[i * t + j] = v * gamma[i] + beta[i];
        }
    }
}

/// Time steps worked on at once: four output channels' worth stays in the first-level cache.
const TB: usize = 128;

/// Four numbers at once: SSE2 on PCs, NEON on 64-bit ARM (both always there), else plain.
mod simd {
    #[cfg(target_arch = "x86_64")]
    pub use core::arch::x86_64::__m128 as V;
    #[cfg(target_arch = "aarch64")]
    pub use core::arch::aarch64::float32x4_t as V;
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    #[derive(Clone, Copy)]
    pub struct V([f32; 4]);

    /// Load four numbers (any alignment).
    #[inline(always)]
    pub unsafe fn load(p: *const f32) -> V {
        #[cfg(target_arch = "x86_64")]
        return unsafe { core::arch::x86_64::_mm_loadu_ps(p) };
        #[cfg(target_arch = "aarch64")]
        return unsafe { core::arch::aarch64::vld1q_f32(p) };
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        return V(unsafe { [*p, *p.add(1), *p.add(2), *p.add(3)] });
    }
    #[inline(always)]
    pub unsafe fn store(p: *mut f32, v: V) {
        #[cfg(target_arch = "x86_64")]
        unsafe { core::arch::x86_64::_mm_storeu_ps(p, v) };
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::aarch64::vst1q_f32(p, v) };
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        for k in 0..4 {
            unsafe { *p.add(k) = v.0[k] };
        }
    }
    #[inline(always)]
    pub fn splat(x: f32) -> V {
        #[cfg(target_arch = "x86_64")]
        return unsafe { core::arch::x86_64::_mm_set1_ps(x) };
        #[cfg(target_arch = "aarch64")]
        return unsafe { core::arch::aarch64::vdupq_n_f32(x) };
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        return V([x; 4]);
    }
    /// a + b * c
    #[inline(always)]
    pub fn madd(a: V, b: V, c: V) -> V {
        #[cfg(target_arch = "x86_64")]
        return unsafe { core::arch::x86_64::_mm_add_ps(a, core::arch::x86_64::_mm_mul_ps(b, c)) };
        #[cfg(target_arch = "aarch64")]
        return unsafe { core::arch::aarch64::vfmaq_f32(a, b, c) };
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        return V(core::array::from_fn(|k| a.0[k] + b.0[k] * c.0[k]));
    }
}

/// Output channels worked on at once: 64-bit ARM has 32 vector registers (room for 16
/// sums), the PC's SSE2 16 (room for 8).
#[cfg(target_arch = "aarch64")]
const GW: usize = 8;
#[cfg(not(target_arch = "aarch64"))]
const GW: usize = 4;

/// The heart of `conv`: `GW` output channels by eight time steps, the sums kept in
/// registers through every input channel and tap. `x`: the input block from its first step
/// (rows `xw` apart); `w`: the packed weights [in][tap][GW]; `out`: rows `t` apart, `on` of
/// them, `m` steps each.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
unsafe fn micro(x: *const f32, xw: usize, w: *const f32, cig: usize, k: usize, dil: usize, bias: [f32; GW], out: *mut f32, t: usize, on: usize, m: usize) {
    use simd::*;
    let mut a: [V; 2 * GW] = core::array::from_fn(|i| splat(bias[i / 2]));
    let mut wp = w;
    for ci in 0..cig {
        let xrow = unsafe { x.add(ci * xw) };
        for kk in 0..k {
            let xs = unsafe { xrow.add(kk * dil) };
            let (x0, x1) = unsafe { (load(xs), load(xs.add(4))) };
            for j in 0..GW {
                let wj = unsafe { splat(*wp.add(j)) };
                a[2 * j] = madd(a[2 * j], wj, x0);
                a[2 * j + 1] = madd(a[2 * j + 1], wj, x1);
            }
            wp = unsafe { wp.add(GW) };
        }
    }
    let mut tmp = [0.0f32; 8];
    for j in 0..on {
        unsafe {
            store(tmp.as_mut_ptr(), a[2 * j]);
            store(tmp.as_mut_ptr().add(4), a[2 * j + 1]);
            core::ptr::copy_nonoverlapping(tmp.as_ptr(), out.add(j * t), m);
        }
    }
}

/// The convolutions' common part: `y[o][t] = bias[o] + sum over inputs i and taps m of
/// w[o][i][m] * x[i][t + off + m * dil]` (zero outside `x`), for `t` in `0..out_t`. `wp`: the
/// weights packed four output channels at a time, [quad][in][tap][4]. Each part of the work
/// is a block of time (for some of the output channels): the block of every input channel is
/// copied together first, so the inner loop (`micro`) reads one small, contiguous piece of
/// memory however long the rows are.
#[allow(clippy::too_many_arguments)]
fn conv_core(x: &T2, wp: &[f32], co: usize, taps: usize, dil: usize, off: isize, bias: &[f32], out_t: usize) -> T2 {
    let cig = x.c;
    let halo = (taps - 1) * dil + 8;
    let blocks = out_t.div_ceil(TB).max(1);
    let quads = co.div_ceil(GW);
    // Few blocks (a short input): split the output channels too, so every core has work.
    let groups = (32 / blocks).clamp(1, quads.max(1));
    let per = quads.div_ceil(groups);
    let mut y = T2::zeros(co, out_t);
    let out = Shared(y.d.as_mut_ptr());
    par(blocks * groups, &|part| {
        let out = &out;
        let (blk, g) = (part / groups, part % groups);
        let t0 = blk * TB;
        if t0 >= out_t {
            return;
        }
        let n = TB.min(out_t - t0);
        let bw = n + halo;
        let mut local = vec![0.0f32; cig * bw];
        for i in 0..cig {
            let row = x.row(i);
            for j in 0..bw {
                let src = t0 as isize + j as isize + off;
                if src >= 0 && (src as usize) < x.t {
                    local[i * bw + j] = row[src as usize];
                }
            }
        }
        for q in g * per..((g + 1) * per).min(quads) {
            let o0 = q * GW;
            let on = GW.min(co - o0);
            let b4: [f32; GW] = core::array::from_fn(|j| if j < on { bias[o0 + j] } else { 0.0 });
            let wq = wp[q * cig * taps * GW..].as_ptr();
            for tt in (0..n).step_by(8) {
                let m = 8.min(n - tt);
                unsafe { micro(local.as_ptr().add(tt), bw, wq, cig, taps, dil, b4, out.0.add(o0 * out_t + t0 + tt), out_t, on, m) };
            }
        }
    });
    y
}

/// Weights [out][in][tap] packed for `conv_core`, taking taps in the order `order` lists.
fn pack(co: usize, ci: usize, order: &[usize], get: impl Fn(usize, usize, usize) -> f32) -> Vec<f32> {
    let taps = order.len();
    let mut p = vec![0.0f32; co.div_ceil(GW) * ci * taps * GW];
    for o in 0..co {
        for i in 0..ci {
            for (m, &kk) in order.iter().enumerate() {
                p[(((o / GW) * ci + i) * taps + m) * GW + o % GW] = get(o, i, kk);
            }
        }
    }
    p
}

/// A 1-D convolution keeping the length ("same" padding), weights [out][in / groups][k].
fn conv(x: &T2, w: &Tensor, b: Option<&Tensor>, dil: usize, groups: usize) -> T2 {
    let (co, cig, k) = (w.dims[0], w.dims[1], w.dims[2]);
    let pad = dil * (k - 1) / 2;
    let bias: Vec<f32> = match b {
        Some(b) => b.d.clone(),
        None => vec![0.0; co],
    };
    if groups == 1 {
        let order: Vec<usize> = (0..k).collect();
        let wp = pack(co, cig, &order, |o, i, kk| w.d[(o * cig + i) * k + kk]);
        return conv_core(x, &wp, co, k, dil, -(pad as isize), &bias, x.t);
    }
    // Depthwise or grouped (the duration predictor's): each output channel its own inputs.
    let t = x.t;
    let per_group = (co / groups).max(1);
    let mut y = T2::zeros(co, t);
    let out = Shared(y.d.as_mut_ptr());
    par(co, &|o| {
        let out = &out;
        let row = unsafe { core::slice::from_raw_parts_mut(out.0.add(o * t), t) };
        row.fill(bias[o]);
        for ci in 0..cig {
            let xr = x.row((o / per_group) * cig + ci);
            for kk in 0..k {
                let off = (kk * dil) as isize - pad as isize;
                let wv = w.d[(o * cig + ci) * k + kk];
                for (j, d) in row.iter_mut().enumerate() {
                    let src = j as isize + off;
                    if src >= 0 && (src as usize) < t {
                        *d += wv * xr[src as usize];
                    }
                }
            }
        }
    });
    y
}

/// A transposed convolution (upsampling by `stride`), weights [in][out][k]. Output sample
/// `q * stride + r` takes the kernel taps `kk` with `r + pad - kk` a multiple of the stride,
/// each from input `q + (r + pad - kk) / stride`: so each phase `r` is an ordinary
/// convolution of the input (worked by `conv_core`), and the phases are then interleaved.
fn conv_t(x: &T2, w: &Tensor, b: &Tensor, stride: usize, pad: usize) -> T2 {
    let (ci, co, k) = (w.dims[0], w.dims[1], w.dims[2]);
    let len = (x.t - 1) * stride + k - 2 * pad;
    let mut y = T2::zeros(co, len);
    for r in 0..stride {
        let n = (len + stride - 1 - r) / stride;
        if n == 0 {
            continue;
        }
        // The taps for this phase, largest first (smallest input offset first).
        let mut order: Vec<usize> = (0..k).filter(|&kk| (r as isize + pad as isize - kk as isize).rem_euclid(stride as isize) == 0).collect();
        order.reverse();
        if order.is_empty() {
            for o in 0..co {
                for q in 0..n {
                    y.d[o * len + q * stride + r] = b.d[o];
                }
            }
            continue;
        }
        let off = (r as isize + pad as isize - order[0] as isize).div_euclid(stride as isize);
        let wp = pack(co, ci, &order, |o, i, kk| w.d[(i * co + o) * k + kk]);
        let part = conv_core(x, &wp, co, order.len(), 1, off, &b.d, n);
        for o in 0..co {
            for q in 0..n {
                y.d[o * len + q * stride + r] = part.d[o * n + q];
            }
        }
    }
    y
}

// ---- the voice --------------------------------------------------------------------------------

pub struct Voice {
    w: BTreeMap<String, Tensor>,
    pub rate: u32,
    /// Phoneme (as a character) to its number.
    pub ids: BTreeMap<char, u32>,
    pub noise_scale: f32,
    pub length_scale: f32,
    pub noise_w: f32,
    hidden: usize,
    layers: usize,
    heads: usize,
    window: usize,
    flows: Vec<usize>,
    ups: usize,
    kernels: usize,
    /// ResBlock1 (medium and high voices) or ResBlock2 (low).
    resblock1: bool,
}

/// Tiny JSON reading: the parts of Piper's `.onnx.json` that are needed.
fn json_number(json: &str, key: &str) -> Option<f32> {
    let at = json.find(&alloc::format!("\"{}\"", key))?;
    let rest = &json[at + key.len() + 2..];
    let rest = rest[rest.find(':')? + 1..].trim_start();
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == 'e' || c == 'E' || c == '+')).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// The phoneme map: "phoneme_id_map": {"_": [0], "^": [1], ...}.
fn json_ids(json: &str) -> BTreeMap<char, u32> {
    let mut out = BTreeMap::new();
    let Some(at) = json.find("\"phoneme_id_map\"") else { return out };
    let s = &json[at + 16..];
    let Some(open) = s.find('{') else { return out };
    let s = &s[open + 1..];
    let mut chars = s.char_indices().peekable();
    while let Some((_, c)) = chars.next() {
        match c {
            '}' => break,
            '"' => {
                // The key: one character, maybe escaped.
                let mut key = String::new();
                while let Some((_, c)) = chars.next() {
                    match c {
                        '\\' => {
                            if let Some((_, e)) = chars.next() {
                                match e {
                                    'u' => {
                                        let hex: String = (0..4).filter_map(|_| chars.next().map(|x| x.1)).collect();
                                        if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                                            key.push(ch);
                                        }
                                    }
                                    'n' => key.push('\n'),
                                    't' => key.push('\t'),
                                    other => key.push(other),
                                }
                            }
                        }
                        '"' => break,
                        c => key.push(c),
                    }
                }
                // Then ": [n]".
                let mut num = String::new();
                for (_, c) in chars.by_ref() {
                    if c == ']' {
                        break;
                    }
                    if c.is_ascii_digit() {
                        num.push(c);
                    } else if c == ',' && !num.is_empty() {
                        // (A phoneme with several numbers: the first is used.)
                        break;
                    }
                }
                if let (Some(k), Ok(n)) = (key.chars().next(), num.parse()) {
                    if key.chars().count() == 1 {
                        out.insert(k, n);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

impl Voice {
    pub fn load(onnx: &[u8], json: &str) -> Result<Voice, &'static str> {
        let w = read_onnx(onnx)?;
        let need = |n: &str| w.contains_key(n);
        if !need("enc_p.emb.weight") || !need("enc_p.proj.weight") || !need("dec.conv_pre.weight") || !need("flow.flows.0.pre.weight") {
            return Err("it isn't a Piper voice Solon knows");
        }
        if need("dp.proj.weight") && !need("dp.flows.0.m") {
            return Err("its duration predictor isn't one Solon knows");
        }
        let hidden = w["enc_p.emb.weight"].dims[1];
        let layers = (0..32).take_while(|i| need(&alloc::format!("enc_p.encoder.attn_layers.{}.conv_q.weight", i))).count();
        let heads = hidden / w["enc_p.encoder.attn_layers.0.emb_rel_k"].dims[2];
        let window = (w["enc_p.encoder.attn_layers.0.emb_rel_k"].dims[1] - 1) / 2;
        let flows = (0..16).filter(|i| need(&alloc::format!("flow.flows.{}.pre.weight", i))).collect();
        let ups = (0..8).take_while(|i| need(&alloc::format!("dec.ups.{}.weight", i))).count();
        let resblock1 = need("dec.resblocks.0.convs1.0.weight");
        let nres = (0..64).take_while(|i| need(&alloc::format!("dec.resblocks.{}.{}.0.weight", i, if resblock1 { "convs1" } else { "convs" }))).count();
        let kernels = nres / ups.max(1);
        if layers == 0 || ups == 0 || kernels == 0 {
            return Err("its layers aren't as Solon expects");
        }
        let ids = json_ids(json);
        if ids.is_empty() {
            return Err("its .onnx.json has no phoneme map");
        }
        Ok(Voice {
            rate: json_number(json, "sample_rate").map_or(22050, |r| r as u32),
            noise_scale: json_number(json, "noise_scale").unwrap_or(0.667),
            length_scale: json_number(json, "length_scale").unwrap_or(1.0),
            noise_w: json_number(json, "noise_w").unwrap_or(0.8),
            ids,
            hidden,
            layers,
            heads,
            window,
            flows,
            ups,
            kernels,
            resblock1,
            w,
        })
    }

    fn t(&self, name: &str) -> &Tensor {
        &self.w[name]
    }

    fn tn(&self, name: alloc::string::String) -> &Tensor {
        &self.w[&name]
    }

    /// Phonemes (as written in IPA) to the model's numbers: start, each phoneme then the
    /// pad, end (as Piper does). Phonemes the voice doesn't have are left out.
    pub fn phoneme_ids(&self, ipa: &str) -> Vec<u32> {
        let id = |c: char| self.ids.get(&c).copied();
        let mut out = vec![id('^').unwrap_or(1)];
        let pad = id('_').unwrap_or(0);
        for c in ipa.chars() {
            if let Some(n) = id(c) {
                out.push(n);
                out.push(pad);
            }
        }
        out.push(id('$').unwrap_or(2));
        out
    }

    /// Speak: phoneme numbers to sound (from -1 to 1, at `rate`). `seed` makes the noise.
    #[allow(dead_code)]
    pub fn speak(&self, ids: &[u32], speed: f32, seed: u64) -> Vec<f32> {
        self.speak_with(ids, self.noise_scale, self.length_scale / speed.max(0.25), self.noise_w, seed)
    }

    pub fn speak_with(&self, ids: &[u32], noise_scale: f32, length_scale: f32, noise_w: f32, seed: u64) -> Vec<f32> {
        let mut rng = Rng(seed | 1);
        let (m_p, logs_p, x) = self.encode(ids);
        let logw = self.durations(&x, noise_w, &mut rng);
        // Each phoneme's frames.
        let mut frames: Vec<usize> = logw.iter().map(|&l| libm::ceilf(libm::expf(l) * length_scale).max(0.0) as usize).collect();
        let total: usize = frames.iter().sum();
        if total == 0 {
            frames[0] = 1;
        }
        let total = total.max(1);
        let c = m_p.c;
        let mut z = T2::zeros(c, total);
        let mut f = 0;
        for (p, &n) in frames.iter().enumerate() {
            for _ in 0..n {
                for ch in 0..c {
                    let (m, s) = (m_p.d[ch * m_p.t + p], logs_p.d[ch * m_p.t + p]);
                    z.d[ch * total + f] = m + rng.normal() * libm::expf(s) * noise_scale;
                }
                f += 1;
            }
        }
        let z = self.flow_back(z);
        self.decode(&z)
    }

    // ---- 1. the text encoder ----------------------------------------------------------------

    fn encode(&self, ids: &[u32]) -> (T2, T2, T2) {
        let emb = self.t("enc_p.emb.weight");
        let h = self.hidden;
        let n = ids.len();
        let scale = libm::sqrtf(h as f32);
        let mut x = T2::zeros(h, n);
        for (j, &id) in ids.iter().enumerate() {
            let id = (id as usize).min(emb.dims[0] - 1);
            for c in 0..h {
                x.d[c * n + j] = emb.d[id * h + c] * scale;
            }
        }
        for l in 0..self.layers {
            let p = |s: &str| alloc::format!("enc_p.encoder.{}", s.replace('#', &alloc::format!("{}", l)));
            let y = self.attention(&x, l);
            x.add(&y);
            layer_norm(&mut x, &self.tn(p("norm_layers_1.#.gamma")).d, &self.tn(p("norm_layers_1.#.beta")).d);
            let mut f = conv(&x, self.tn(p("ffn_layers.#.conv_1.weight")), Some(self.tn(p("ffn_layers.#.conv_1.bias"))), 1, 1);
            f.d.iter_mut().for_each(|v| *v = v.max(0.0));
            let f = conv(&f, self.tn(p("ffn_layers.#.conv_2.weight")), Some(self.tn(p("ffn_layers.#.conv_2.bias"))), 1, 1);
            x.add(&f);
            layer_norm(&mut x, &self.tn(p("norm_layers_2.#.gamma")).d, &self.tn(p("norm_layers_2.#.beta")).d);
        }
        let stats = conv(&x, self.t("enc_p.proj.weight"), Some(self.t("enc_p.proj.bias")), 1, 1);
        let half = stats.c / 2;
        (stats.rows(0, half), stats.rows(half, half), x)
    }

    /// Self-attention with relative positions (keys and values get a learned vector for each
    /// distance up to the window).
    fn attention(&self, x: &T2, l: usize) -> T2 {
        let p = |s: &str| alloc::format!("enc_p.encoder.attn_layers.{}.{}", l, s);
        let q = conv(x, self.tn(p("conv_q.weight")), Some(self.tn(p("conv_q.bias"))), 1, 1);
        let k = conv(x, self.tn(p("conv_k.weight")), Some(self.tn(p("conv_k.bias"))), 1, 1);
        let v = conv(x, self.tn(p("conv_v.weight")), Some(self.tn(p("conv_v.bias"))), 1, 1);
        let rel_k = self.tn(p("emb_rel_k"));
        let rel_v = self.tn(p("emb_rel_v"));
        let (n, dk, w) = (x.t, self.hidden / self.heads, self.window as isize);
        let inv = 1.0 / libm::sqrtf(dk as f32);
        let mut out = T2::zeros(self.hidden, n);
        let mut scores = vec![0.0f32; n];
        for hd in 0..self.heads {
            let base = hd * dk;
            for i in 0..n {
                let mut max = f32::MIN;
                for j in 0..n {
                    let mut s = 0.0;
                    for d in 0..dk {
                        s += q.d[(base + d) * n + i] * k.d[(base + d) * n + j];
                    }
                    let r = j as isize - i as isize;
                    if r.abs() <= w {
                        let e = ((r + w) as usize) * dk;
                        for d in 0..dk {
                            s += q.d[(base + d) * n + i] * rel_k.d[e + d];
                        }
                    }
                    scores[j] = s * inv;
                    max = max.max(scores[j]);
                }
                let mut sum = 0.0;
                for s in scores.iter_mut() {
                    *s = libm::expf(*s - max);
                    sum += *s;
                }
                for s in scores.iter_mut() {
                    *s /= sum;
                }
                for d in 0..dk {
                    let mut acc = 0.0;
                    for j in 0..n {
                        acc += scores[j] * v.d[(base + d) * n + j];
                    }
                    for r in -w..=w {
                        let j = i as isize + r;
                        if j >= 0 && (j as usize) < n {
                            acc += scores[j as usize] * rel_v.d[((r + w) as usize) * dk + d];
                        }
                    }
                    out.d[(base + d) * n + i] = acc;
                }
            }
        }
        conv(&out, self.tn(p("conv_o.weight")), Some(self.tn(p("conv_o.bias"))), 1, 1)
    }

    // ---- 2. how long each phoneme lasts -------------------------------------------------------

    /// Dilated depth-separable convolutions (DDSConv) of the duration predictor.
    fn ddsconv(&self, x: &mut T2, prefix: &str) {
        for i in 0..3 {
            let p = |s: &str| alloc::format!("{}.{}.{}", prefix, s, i);
            let dil = [1, 3, 9][i];
            let mut y = conv(x, self.tn(alloc::format!("{}.convs_sep.{}.weight", prefix, i)), Some(self.tn(alloc::format!("{}.convs_sep.{}.bias", prefix, i))), dil, x.c);
            layer_norm(&mut y, &self.tn(p("norms_1") + ".gamma").d, &self.tn(p("norms_1") + ".beta").d);
            y.d.iter_mut().for_each(|v| *v = gelu(*v));
            let mut y = conv(&y, self.tn(alloc::format!("{}.convs_1x1.{}.weight", prefix, i)), Some(self.tn(alloc::format!("{}.convs_1x1.{}.bias", prefix, i))), 1, 1);
            layer_norm(&mut y, &self.tn(p("norms_2") + ".gamma").d, &self.tn(p("norms_2") + ".beta").d);
            y.d.iter_mut().for_each(|v| *v = gelu(*v));
            x.add(&y);
        }
    }

    /// The stochastic duration predictor, run backwards from noise: the log of each
    /// phoneme's length in frames.
    fn durations(&self, x: &T2, noise_w: f32, rng: &mut Rng) -> Vec<f32> {
        let n = x.t;
        let mut h = conv(x, self.t("dp.pre.weight"), Some(self.t("dp.pre.bias")), 1, 1);
        self.ddsconv(&mut h, "dp.convs");
        let h = conv(&h, self.t("dp.proj.weight"), Some(self.t("dp.proj.bias")), 1, 1);
        // z: two channels of noise.
        let mut z0: Vec<f32> = (0..n).map(|_| rng.normal() * noise_w).collect();
        let mut z1: Vec<f32> = (0..n).map(|_| rng.normal() * noise_w).collect();
        // The flows backwards, the first ConvFlow left out (as Piper's infer does): Flip,
        // ConvFlow 7, Flip, 5, Flip, 3, Flip, then the affine flow.
        let conv_flows: Vec<usize> = (1..16).rev().filter(|i| self.w.contains_key(&alloc::format!("dp.flows.{}.pre.weight", i))).collect();
        for &f in &conv_flows {
            core::mem::swap(&mut z0, &mut z1); // Flip
            let x0 = T2 { c: 1, t: n, d: z0.clone() };
            let mut hh = conv(&x0, self.tn(alloc::format!("dp.flows.{}.pre.weight", f)), Some(self.tn(alloc::format!("dp.flows.{}.pre.bias", f))), 1, 1);
            hh.add(&h);
            self.ddsconv(&mut hh, &alloc::format!("dp.flows.{}.convs", f));
            let hh = conv(&hh, self.tn(alloc::format!("dp.flows.{}.proj.weight", f)), Some(self.tn(alloc::format!("dp.flows.{}.proj.bias", f))), 1, 1);
            let filt = libm::sqrtf(h.c as f32);
            for j in 0..n {
                let col: Vec<f32> = (0..hh.c).map(|c| hh.d[c * n + j]).collect();
                z1[j] = spline_inverse(z1[j], &col, filt);
            }
        }
        core::mem::swap(&mut z0, &mut z1); // the last Flip
        // The affine flow, backwards: (z - m) * exp(-logs).
        let m = &self.t("dp.flows.0.m").d;
        let scale: Vec<f32> = match self.w.get("dp.flows.0.logs") {
            Some(l) => l.d.iter().map(|&v| libm::expf(-v)).collect(),
            None => self.w.get("/dp/flows.0/Exp_output_0").map(|t| t.d.clone()).unwrap_or(vec![1.0, 1.0]),
        };
        z0.iter().map(|&v| (v - m[0]) * scale[0]).collect()
    }

    // ---- 4. the flow, backwards ---------------------------------------------------------------

    fn flow_back(&self, mut z: T2) -> T2 {
        let half = z.c / 2;
        for &f in self.flows.iter().rev() {
            // Flip (the channels' order reversed), then the coupling layer backwards.
            let t = z.t;
            let flipped: Vec<f32> = (0..z.c).rev().flat_map(|c| z.d[c * t..(c + 1) * t].to_vec()).collect();
            z.d = flipped;
            let p = |s: &str| alloc::format!("flow.flows.{}.{}", f, s);
            let x0 = z.rows(0, half);
            let mut h = conv(&x0, self.tn(p("pre.weight")), Some(self.tn(p("pre.bias"))), 1, 1);
            let hc = h.c;
            let mut output = T2::zeros(hc, t);
            let n_layers = (0..16).take_while(|i| self.w.contains_key(&p(&alloc::format!("enc.in_layers.{}.weight", i)))).count();
            for i in 0..n_layers {
                let x_in = conv(&h, self.tn(p(&alloc::format!("enc.in_layers.{}.weight", i))), Some(self.tn(p(&alloc::format!("enc.in_layers.{}.bias", i)))), 1, 1);
                let mut acts = T2::zeros(hc, t);
                for k in 0..hc * t {
                    acts.d[k] = libm::tanhf(x_in.d[k]) * sigmoid(x_in.d[hc * t + k]);
                }
                let rs = conv(&acts, self.tn(p(&alloc::format!("enc.res_skip_layers.{}.weight", i))), Some(self.tn(p(&alloc::format!("enc.res_skip_layers.{}.bias", i)))), 1, 1);
                if i + 1 < n_layers {
                    for k in 0..hc * t {
                        h.d[k] += rs.d[k];
                        output.d[k] += rs.d[hc * t + k];
                    }
                } else {
                    output.add(&rs);
                }
            }
            let m = conv(&output, self.tn(p("post.weight")), Some(self.tn(p("post.bias"))), 1, 1);
            for k in 0..half * t {
                z.d[half * t + k] -= m.d[k];
            }
        }
        z
    }

    // ---- 5. the decoder (HiFi-GAN) --------------------------------------------------------------

    fn decode(&self, z: &T2) -> Vec<f32> {
        let mut x = conv(z, self.t("dec.conv_pre.weight"), Some(self.t("dec.conv_pre.bias")), 1, 1);
        // Low voices' residual blocks: dilations (1, 2), (2, 6), (3, 12); the others' (1, 3, 5).
        let dil2: [[usize; 2]; 3] = [[1, 2], [2, 6], [3, 12]];
        for i in 0..self.ups {
            let up = self.tn(alloc::format!("dec.ups.{}.weight", i));
            let k = up.dims[2];
            let stride = k / 2;
            x = conv_t(&leaky(&x, 0.1), up, self.tn(alloc::format!("dec.ups.{}.bias", i)), stride, (k - stride) / 2);
            let mut sum: Option<T2> = None;
            for j in 0..self.kernels {
                let r = i * self.kernels + j;
                let mut y = x.clone();
                if self.resblock1 {
                    for (d, &dil) in [1usize, 3, 5].iter().enumerate() {
                        let a = conv(&leaky(&y, 0.1), self.tn(alloc::format!("dec.resblocks.{}.convs1.{}.weight", r, d)), Some(self.tn(alloc::format!("dec.resblocks.{}.convs1.{}.bias", r, d))), dil, 1);
                        let b = conv(&leaky(&a, 0.1), self.tn(alloc::format!("dec.resblocks.{}.convs2.{}.weight", r, d)), Some(self.tn(alloc::format!("dec.resblocks.{}.convs2.{}.bias", r, d))), 1, 1);
                        y.add(&b);
                    }
                } else {
                    for (d, &dil) in dil2[j % 3].iter().enumerate() {
                        let a = conv(&leaky(&y, 0.1), self.tn(alloc::format!("dec.resblocks.{}.convs.{}.weight", r, d)), Some(self.tn(alloc::format!("dec.resblocks.{}.convs.{}.bias", r, d))), dil, 1);
                        y.add(&a);
                    }
                }
                match sum.as_mut() {
                    Some(s) => s.add(&y),
                    None => sum = Some(y),
                }
            }
            x = sum.unwrap_or(x);
            let inv = 1.0 / self.kernels as f32;
            x.d.iter_mut().for_each(|v| *v *= inv);
        }
        // (The last leaky ReLU has PyTorch's default slope.)
        let x = leaky(&x, 0.01);
        let y = conv(&x, self.t("dec.conv_post.weight"), self.w.get("dec.conv_post.bias"), 1, 1);
        y.d.iter().map(|&v| libm::tanhf(v)).collect()
    }
}

/// The spline flow backwards for one value: the inverse of a monotonic rational-quadratic
/// spline on [-5, 5] with linear tails (Durkan et al., as VITS uses it). `p`: the 29
/// numbers for this value (10 widths, 10 heights, 9 inner derivatives).
fn spline_inverse(y: f32, p: &[f32], filt: f32) -> f32 {
    const BINS: usize = 10;
    const BOUND: f32 = 5.0;
    const MIN_W: f32 = 1e-3;
    const MIN_H: f32 = 1e-3;
    const MIN_D: f32 = 1e-3;
    if !(-BOUND..=BOUND).contains(&y) || p.len() < 3 * BINS - 1 {
        return y;
    }
    let softmax = |v: &[f32]| -> [f32; BINS] {
        let m = v.iter().fold(f32::MIN, |a, &b| a.max(b));
        let mut e = [0.0f32; BINS];
        let mut s = 0.0;
        for k in 0..BINS {
            e[k] = libm::expf(v[k] - m);
            s += e[k];
        }
        e.map(|x| x / s)
    };
    let uw: Vec<f32> = p[..BINS].iter().map(|&v| v / filt).collect();
    let uh: Vec<f32> = p[BINS..2 * BINS].iter().map(|&v| v / filt).collect();
    let cumul = |u: &[f32], min: f32| -> [f32; BINS + 1] {
        let s = softmax(u);
        let mut c = [0.0f32; BINS + 1];
        let mut acc = 0.0;
        for k in 0..BINS {
            acc += min + (1.0 - min * BINS as f32) * s[k];
            c[k + 1] = acc;
        }
        let mut out = c.map(|v| 2.0 * BOUND * v - BOUND);
        out[0] = -BOUND;
        out[BINS] = BOUND;
        out
    };
    let cw = cumul(&uw, MIN_W);
    let ch = cumul(&uh, MIN_H);
    // Derivatives at the knots: the ends fixed so the tails join smoothly (1 there).
    let constant = libm::logf(libm::expf(1.0 - MIN_D) - 1.0);
    let mut d = [0.0f32; BINS + 1];
    for k in 0..=BINS {
        let u = if k == 0 || k == BINS { constant } else { p[2 * BINS + k - 1] };
        d[k] = MIN_D + softplus(u);
    }
    // Which bin (by height, as the inverse searches).
    let mut bin = 0;
    for k in 0..BINS {
        let edge = if k + 1 == BINS { ch[k + 1] + 1e-6 } else { ch[k + 1] };
        if y >= ch[k] && y < edge {
            bin = k;
        }
    }
    if y >= ch[BINS] {
        bin = BINS - 1;
    }
    let (x0, w) = (cw[bin], cw[bin + 1] - cw[bin]);
    let (y0, h) = (ch[bin], ch[bin + 1] - ch[bin]);
    let delta = h / w;
    let (d0, d1) = (d[bin], d[bin + 1]);
    let dy = y - y0;
    let a = dy * (d0 + d1 - 2.0 * delta) + h * (delta - d0);
    let b = h * d0 - dy * (d0 + d1 - 2.0 * delta);
    let c = -delta * dy;
    let disc = (b * b - 4.0 * a * c).max(0.0);
    let root = (2.0 * c) / (-b - libm::sqrtf(disc));
    root * w + x0
}

/// Noise: xorshift and Box and Muller's normal numbers.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 40) as f32 + 0.5) / (1u64 << 24) as f32
    }
    fn normal(&mut self) -> f32 {
        let (a, b) = (self.next(), self.next());
        libm::sqrtf(-2.0 * libm::logf(a)) * libm::cosf(core::f32::consts::TAU * b)
    }
}
