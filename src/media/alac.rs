//! Apple Lossless (ALAC) decoding, the format iTunes and Music rip CDs into (.m4a files): each
//! packet is one frame of mono and stereo elements, Rice-like adaptive codes for the
//! residuals, an adaptive predictor that learns as it goes, and stereo stored as a mix of
//! the two channels. 16, 20, 24 and 32 bits per sample, up to 8 channels (mixed down to
//! stereo). It follows Apple's own published decoder (ALACDecoder, ag_dec, dp_dec, matrix_dec)
//! bit for bit, so it comes out exactly as the songs went in.

use alloc::vec;
use alloc::vec::Vec;

use super::dec::AudioDec;

/// What the "magic cookie" (ALACSpecificConfig) says.
#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub frame_len: u32,
    pub bits: u32,
    pub pb: u32,
    pub mb: u32,
    pub kb: u32,
    pub channels: u32,
    pub rate: u32,
}

impl Config {
    /// From the cookie: the 24 bytes of ALACSpecificConfig, or the "alac" box holding them
    /// (size, "alac", version and flags first; in .caf files often after a "frma" box).
    pub fn parse(b: &[u8]) -> Option<Config> {
        let boxed = (4..b.len().saturating_sub(31)).find(|&p| &b[p..p + 4] == b"alac" && (36..=64).contains(&u32::from_be_bytes([b[p - 4], b[p - 3], b[p - 2], b[p - 1]])));
        let b = match boxed {
            Some(p) if b.len() > 24 => &b[p + 8..],
            _ => b,
        };
        if b.len() < 24 {
            return None;
        }
        let be = |o: usize| u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let c = Config { frame_len: be(0), bits: b[5] as u32, pb: b[6] as u32, mb: b[7] as u32, kb: b[8] as u32, channels: b[9] as u32, rate: be(20) };
        let ok = (1..=1 << 18).contains(&c.frame_len) && matches!(c.bits, 16 | 20 | 24 | 32) && (1..=8).contains(&c.channels) && c.kb <= 31;
        ok.then_some(c)
    }
}

/// Reads bits, most significant first; past the end reads zeros.
struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    /// The next 32 bits, without moving.
    fn peek32(&self) -> u32 {
        let i = self.pos >> 3;
        let mut v = 0u64;
        for k in 0..5 {
            v = v << 8 | *self.d.get(i + k).unwrap_or(&0) as u64;
        }
        ((v << (self.pos & 7)) >> 8) as u32
    }
    /// `n` bits (up to 32).
    fn get(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let v = self.peek32() >> (32 - n);
        self.pos += n as usize;
        v
    }
    fn past_end(&self) -> bool {
        self.pos > self.d.len() * 8
    }
}

/// Sign-extends the low `32 - shift` bits.
fn ext(v: i32, shift: u32) -> i32 {
    v.wrapping_shl(shift) >> shift
}

fn sign(i: i32) -> i32 {
    (i > 0) as i32 - (i < 0) as i32
}

// ---- The adaptive Golomb codes (ag_dec) ----

const QBSHIFT: u32 = 9;
const QB: u32 = 1 << QBSHIFT;
const MAX_PREFIX: u32 = 9;

/// A run length: a prefix of ones (9 or more: 16 plain bits follow), then k bits, of which
/// the last isn't sent when the value would be below 2.
fn get_run(b: &mut Bits, m: u32, k: u32) -> u32 {
    let pre = (!b.peek32()).leading_zeros();
    if pre >= MAX_PREFIX {
        b.pos += MAX_PREFIX as usize;
        return b.get(16);
    }
    b.pos += pre as usize + 1;
    let v = b.get(k);
    if v < 2 {
        b.pos -= 1;
        pre * m
    } else {
        pre * m + v - 1
    }
}

/// A residual's code: as `get_run`, but the escape holds `maxbits` plain bits.
fn get_value(b: &mut Bits, m: u32, k: u32, maxbits: u32) -> u32 {
    let pre = (!b.peek32()).leading_zeros();
    if pre >= MAX_PREFIX {
        b.pos += MAX_PREFIX as usize;
        return b.get(maxbits);
    }
    b.pos += pre as usize + 1;
    if k == 1 {
        return pre;
    }
    let v = b.get(k);
    if v >= 2 {
        pre.wrapping_mul(m).wrapping_add(v - 1)
    } else {
        b.pos -= 1;
        pre.wrapping_mul(m)
    }
}

/// One channel's residuals: the code's parameter follows a running mean, and when the mean
/// drops low a run of zeros is sent as one number.
fn residuals(b: &mut Bits, out: &mut [i32], mb0: u32, pb: u32, kb: u32, maxbits: u32) -> Option<()> {
    let wb = (1u32 << kb) - 1;
    let end = b.d.len() * 8;
    let num = out.len();
    let mut mb = mb0;
    let mut zmode = 0u32;
    let mut c = 0;
    while c < num {
        if b.pos >= end {
            return None;
        }
        let k = (31 - (mb >> QBSHIFT).wrapping_add(3).leading_zeros()).min(kb);
        let m = (1u32 << k) - 1;
        let n = get_value(b, m, k, maxbits);
        let nd = n.wrapping_add(zmode);
        // The lowest bit is the sign.
        let mag = (nd.wrapping_add(1) >> 1) as i32;
        out[c] = if nd & 1 != 0 { mag.wrapping_neg() } else { mag };
        c += 1;
        mb = pb.wrapping_mul(nd).wrapping_add(mb).wrapping_sub(pb.wrapping_mul(mb) >> QBSHIFT);
        if n > 0xFFFF {
            mb = 0xFFFF;
        }
        zmode = 0;
        if mb << 2 < QB && c < num {
            zmode = 1;
            let k = mb.leading_zeros().wrapping_sub(24).wrapping_add(mb.wrapping_add(16) >> 6);
            if k >= 32 {
                return None;
            }
            let mz = ((1u32 << k) - 1) & wb;
            let n = get_run(b, mz, k) as usize;
            if c + n > num {
                return None;
            }
            out[c..c + n].fill(0);
            c += n;
            if n >= 65535 {
                zmode = 0;
            }
            mb = 0;
        }
    }
    Some(())
}

// ---- The adaptive predictor (dp_dec) ----

/// Undoes the simple predictor (each sample from the one before), in place.
fn first_order(buf: &mut [i32], chanbits: u32) {
    let sh = 32 - chanbits;
    for j in 1..buf.len() {
        buf[j] = ext(buf[j].wrapping_add(buf[j - 1]), sh);
    }
}

/// Undoes the adaptive predictor: `pc` the residuals, `coefs` its starting coefficients
/// (changed as it learns, as the encoder's were).
fn predict(pc: &[i32], out: &mut [i32], coefs: &mut [i16], chanbits: u32, denshift: u32) {
    let num = pc.len();
    if num == 0 {
        return;
    }
    let sh = 32 - chanbits;
    let na = coefs.len();
    out[0] = pc[0];
    if na == 0 {
        out[1..num].copy_from_slice(&pc[1..num]);
        return;
    }
    let denhalf = if denshift > 0 { 1i32 << (denshift - 1) } else { 0 };
    for j in 1..=na.min(num - 1) {
        out[j] = ext(pc[j].wrapping_add(out[j - 1]), sh);
    }
    let lim = na + 1;
    for j in lim..num {
        let top = out[j - lim];
        let mut sum = 0i32;
        for k in 0..na {
            sum = sum.wrapping_add((coefs[k] as i32).wrapping_mul(out[j - 1 - k].wrapping_sub(top)));
        }
        let mut del0 = pc[j];
        let sg = sign(del0);
        out[j] = ext(pc[j].wrapping_add(top).wrapping_add(sum.wrapping_add(denhalf) >> denshift), sh);
        // Nudge the coefficients towards what would have predicted better, the newest first,
        // until the error is used up.
        if sg > 0 {
            for k in (0..na).rev() {
                let dd = top.wrapping_sub(out[j - 1 - k]);
                let sgn = sign(dd);
                coefs[k] = coefs[k].wrapping_sub(sgn as i16);
                del0 = del0.wrapping_sub(((na - k) as i32).wrapping_mul(sgn.wrapping_mul(dd) >> denshift));
                if del0 <= 0 {
                    break;
                }
            }
        } else if sg < 0 {
            for k in (0..na).rev() {
                let dd = top.wrapping_sub(out[j - 1 - k]);
                let sgn = sign(dd);
                coefs[k] = coefs[k].wrapping_add(sgn as i16);
                del0 = del0.wrapping_sub(((na - k) as i32).wrapping_mul(sgn.wrapping_neg().wrapping_mul(dd) >> denshift));
                if del0 >= 0 {
                    break;
                }
            }
        }
    }
}

// ---- Frames ----

/// One channel's predictor settings from an element's header.
struct Pred {
    mode: u32,
    denshift: u32,
    pb_factor: u32,
    coefs: [i16; 32],
    n: usize,
}

impl Pred {
    fn read(b: &mut Bits) -> Pred {
        let h = b.get(8);
        let (mode, denshift) = (h >> 4, h & 15);
        let h = b.get(8);
        let (pb_factor, n) = (h >> 5, (h & 31) as usize);
        let mut coefs = [0i16; 32];
        for c in coefs.iter_mut().take(n) {
            *c = b.get(16) as u16 as i16;
        }
        Pred { mode, denshift, pb_factor, coefs, n }
    }
}

pub struct AlacDec {
    cfg: Config,
    rate: u32,
    /// Each channel's samples in the last frame, at the stream's bit depth.
    chans: Vec<Vec<i32>>,
    pred: Vec<i32>,
    shift: Vec<u32>,
}

impl AlacDec {
    pub fn new(cookie: &[u8], rate: u32) -> Option<AlacDec> {
        let cfg = Config::parse(cookie)?;
        let rate = if cfg.rate > 0 { cfg.rate } else { rate.max(1) };
        Some(AlacDec { cfg, rate, chans: Vec::new(), pred: Vec::new(), shift: Vec::new() })
    }

    /// One channel: residuals, then the predictor (twice for mode 15), into `out`.
    fn channel(&mut self, b: &mut Bits, p: &mut Pred, num: usize, chanbits: u32, out: &mut [i32]) -> Option<()> {
        let c = self.cfg;
        // (Uncompressed-only streams leave the code's settings at 0.)
        if c.kb == 0 {
            return None;
        }
        self.pred.resize(num, 0);
        residuals(b, &mut self.pred[..num], c.mb, c.pb * p.pb_factor / 4, c.kb, chanbits)?;
        if p.mode != 0 {
            first_order(&mut self.pred[..num], chanbits);
        }
        let n = p.n;
        if n == 31 {
            // 31 means the simple predictor.
            out.copy_from_slice(&self.pred[..num]);
            first_order(out, chanbits);
        } else {
            predict(&self.pred[..num], out, &mut p.coefs[..n], chanbits, p.denshift);
        }
        Some(())
    }

    /// A mono (`pair` false) or stereo element into channels `first` (and `first + 1`).
    fn element(&mut self, b: &mut Bits, pair: bool, first: usize, num: &mut usize) -> Option<()> {
        let c = self.cfg;
        b.get(4); // which element
        if b.get(12) != 0 {
            return None;
        }
        let h = b.get(4);
        let partial = h >> 3 != 0;
        let shifted = (h >> 1) & 3;
        let escape = h & 1 != 0;
        if shifted == 3 {
            return None;
        }
        if partial {
            *num = b.get(32) as usize;
            if *num > c.frame_len as usize {
                return None;
            }
        }
        let n = *num;
        let nch = if pair { 2 } else { 1 };
        let mut u = core::mem::take(&mut self.chans[first]);
        let mut v = if pair { core::mem::take(&mut self.chans[first + 1]) } else { Vec::new() };
        u.resize(n, 0);
        v.resize(if pair { n } else { 0 }, 0);
        let r = (|| {
            let (mut mix_bits, mut mix_res, mut sh) = (0u32, 0i32, 0u32);
            if !escape {
                let chanbits = c.bits.checked_sub(shifted * 8)? + pair as u32;
                if chanbits == 0 || chanbits > 32 {
                    return None;
                }
                mix_bits = b.get(8);
                mix_res = b.get(8) as u8 as i8 as i32;
                let mut pu = Pred::read(b);
                let mut pv = if pair { Some(Pred::read(b)) } else { None };
                // The low bytes, sent plainly before the coded part.
                if shifted > 0 {
                    sh = shifted * 8;
                    let mut sb = Bits { d: b.d, pos: b.pos };
                    b.pos += (sh as usize) * nch * n;
                    self.shift.clear();
                    self.shift.extend((0..nch * n).map(|_| sb.get(sh)));
                }
                self.channel(b, &mut pu, n, chanbits, &mut u)?;
                if let Some(pv) = pv.as_mut() {
                    self.channel(b, pv, n, chanbits, &mut v)?;
                }
            } else {
                // Not compressed: the samples as they are.
                let s = 32 - c.bits;
                for i in 0..n {
                    u[i] = ext(b.get(c.bits) as i32, s);
                    if pair {
                        v[i] = ext(b.get(c.bits) as i32, s);
                    }
                }
            }
            if b.past_end() {
                return None;
            }
            // Unmix the stereo, then put the low bytes back.
            if pair && mix_res != 0 {
                for i in 0..n {
                    let l = u[i].wrapping_add(v[i]).wrapping_sub(mix_res.wrapping_mul(v[i]) >> mix_bits);
                    v[i] = l.wrapping_sub(v[i]);
                    u[i] = l;
                }
            }
            if sh > 0 {
                for i in 0..n {
                    u[i] = (u[i].wrapping_shl(sh)) | self.shift[i * nch] as i32;
                    if pair {
                        v[i] = (v[i].wrapping_shl(sh)) | self.shift[i * 2 + 1] as i32;
                    }
                }
            }
            Some(())
        })();
        self.chans[first] = u;
        if pair {
            self.chans[first + 1] = v;
        }
        r
    }

    /// One frame at full precision: how many samples each channel got (`channels` has them).
    pub fn frame_raw(&mut self, d: &[u8]) -> Option<usize> {
        let c = self.cfg;
        let nch = c.channels as usize;
        self.chans.resize_with(nch, Vec::new);
        let mut b = Bits { d, pos: 0 };
        let mut num = c.frame_len as usize;
        let mut done = 0;
        while done < nch {
            match b.get(3) {
                // Mono, or the low-frequency channel.
                0 | 3 => {
                    self.element(&mut b, false, done, &mut num)?;
                    done += 1;
                }
                // A stereo pair.
                1 => {
                    if done + 2 > nch {
                        break;
                    }
                    self.element(&mut b, true, done, &mut num)?;
                    done += 2;
                }
                // Data: skipped.
                4 => {
                    b.get(4);
                    let align = b.get(1) != 0;
                    let mut n = b.get(8) as usize;
                    if n == 255 {
                        n += b.get(8) as usize;
                    }
                    if align {
                        b.pos = (b.pos + 7) & !7;
                    }
                    b.pos += n * 8;
                }
                // Fill: skipped.
                6 => {
                    let mut n = b.get(4) as usize;
                    if n == 15 {
                        n += b.get(8) as usize;
                        n -= 1;
                    }
                    b.pos += n * 8;
                }
                7 => break,
                _ => return None,
            }
            if b.past_end() {
                return None;
            }
        }
        if done == 0 {
            return None;
        }
        for ch in self.chans.iter_mut() {
            ch.resize(num, 0);
        }
        Some(num)
    }

    /// Each channel's samples from the last frame, at the stream's bit depth.
    pub fn channels(&self) -> &[Vec<i32>] {
        &self.chans
    }

    pub fn bits(&self) -> u32 {
        self.cfg.bits
    }

    fn frame(&mut self, d: &[u8]) -> Option<Vec<i16>> {
        let n = self.frame_raw(d)?;
        Some(to_stereo16(&self.chans, self.cfg.bits, n))
    }
}

/// To 16 bits, mixed down to stereo. The channels come in ALAC's order: mono; left, right;
/// or centre, left, right, then the surround channels (in pairs; for 4 and 7 channels a back
/// centre after them, which goes to both sides) and the low-frequency channel, left out.
fn to_stereo16(c: &[Vec<i32>], bits: u32, n: usize) -> Vec<i16> {
    let shift = bits as i32 - 16;
    let to16 = |v: i32| -> i64 {
        if shift > 0 {
            ((v as i64) + (1 << (shift - 1))) >> shift
        } else {
            v as i64
        }
    };
    let mut out = vec![0i16; n * 2];
    let nch = c.len();
    for i in 0..n {
        let (l, r) = match nch {
            1 => (to16(c[0][i]), to16(c[0][i])),
            2 => (to16(c[0][i]), to16(c[1][i])),
            _ => {
                let ctr = to16(c[0][i]);
                let mut l = to16(c[1][i]) * 2 + ctr;
                let mut r = to16(c[2][i]) * 2 + ctr;
                let (pairs, back): (&[(usize, usize)], Option<usize>) = match nch {
                    4 => (&[], Some(3)),
                    5 | 6 => (&[(3, 4)], None),
                    7 => (&[(3, 4)], Some(5)),
                    _ => (&[(3, 4), (5, 6)], None),
                };
                for &(a, b) in pairs {
                    l += to16(c[a][i]);
                    r += to16(c[b][i]);
                }
                if let Some(k) = back {
                    let s = to16(c[k][i]);
                    l += s;
                    r += s;
                }
                (l / 3, r / 3)
            }
        };
        out[i * 2] = l.clamp(-32768, 32767) as i16;
        out[i * 2 + 1] = r.clamp(-32768, 32767) as i16;
    }
    out
}

impl AudioDec for AlacDec {
    fn decode(&mut self, data: &[u8]) -> Vec<i16> {
        self.frame(data).unwrap_or_default()
    }
    fn rate(&self) -> u32 {
        self.rate
    }
    fn reset(&mut self) {}
}
